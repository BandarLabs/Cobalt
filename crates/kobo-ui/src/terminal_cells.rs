//! What a terminal cell can carry beyond its character, and how the cells
//! that are pictures rather than letters are drawn.
//!
//! A program in a terminal colours its output, marks the line it means with
//! inverse, and draws its frames and banners out of box and block characters
//! laid edge to edge. Set from a font, those characters leave a gap at the
//! top and bottom of every cell, because a font's line is taller than its
//! glyphs, and a banner made of them comes out striped. So the shapes are
//! drawn here, to the edges of the cell, and only letters come from the font.

use crate::{luma, tone, Paint, Rect, Surface, PANEL_LEVEL};

/// A colour as the program running in the terminal asked for it.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum TerminalColour {
    /// The terminal's own ink or field, whichever this colour stands for.
    #[default]
    Default,
    /// One of the 256 numbered colours terminals share.
    Indexed(u8),
    /// A colour given by its channels.
    Rgb([u8; 3]),
}

/// How a run of cells is drawn.
///
/// The flags are those the panel can show: bold, dim, italic, underline and
/// inverse. A blinking cell is drawn steady, because a panel that blinked
/// would refresh twice a second for as long as it showed.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub struct TerminalStyle {
    pub foreground: TerminalColour,
    pub background: TerminalColour,
    pub flags: u8,
}

impl TerminalStyle {
    pub const BOLD: u8 = 1;
    pub const DIM: u8 = 2;
    pub const ITALIC: u8 = 4;
    pub const UNDERLINE: u8 = 8;
    pub const INVERSE: u8 = 16;
    /// Every flag this build knows. A wire byte with others set is refused.
    pub const ALL_FLAGS: u8 = 31;

    /// Whether the run looks the same as the terminal's plain text, so it
    /// needs no drawing of its own.
    #[must_use]
    pub const fn is_plain(self) -> bool {
        matches!(self.foreground, TerminalColour::Default)
            && matches!(self.background, TerminalColour::Default)
            && self.flags & !Self::ITALIC == 0
    }

    #[must_use]
    pub const fn has(self, flag: u8) -> bool {
        self.flags & flag != 0
    }
}

/// A run of cells in one row drawn in one style, counted in columns.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub struct TerminalRun {
    pub start: u16,
    pub length: u16,
    pub style: TerminalStyle,
}

/// The channels of a numbered terminal colour.
///
/// The first sixteen are the long-standing defaults terminals ship with; the
/// rest are the six-level colour cube and the twenty-four step grey ramp that
/// every 256-colour terminal computes the same way.
#[must_use]
pub const fn indexed_rgb(index: u8) -> [u8; 3] {
    const BASIC: [[u8; 3]; 16] = [
        [0, 0, 0],
        [205, 0, 0],
        [0, 205, 0],
        [205, 205, 0],
        [0, 0, 238],
        [205, 0, 205],
        [0, 205, 205],
        [229, 229, 229],
        [127, 127, 127],
        [255, 0, 0],
        [0, 255, 0],
        [255, 255, 0],
        [92, 92, 255],
        [255, 0, 255],
        [0, 255, 255],
        [255, 255, 255],
    ];
    const CUBE: [u8; 6] = [0, 95, 135, 175, 215, 255];
    if index < 16 {
        BASIC[index as usize]
    } else if index < 232 {
        let cube = index - 16;
        [
            CUBE[(cube / 36) as usize],
            CUBE[((cube / 6) % 6) as usize],
            CUBE[(cube % 6) as usize],
        ]
    } else {
        let grey = 8 + (index - 232) * 10;
        [grey, grey, grey]
    }
}

const fn rgb_of(colour: TerminalColour) -> Option<[u8; 3]> {
    match colour {
        TerminalColour::Default => None,
        TerminalColour::Indexed(index) => Some(indexed_rgb(index)),
        TerminalColour::Rgb(rgb) => Some(rgb),
    }
}

/// The nearest of the panel's sixteen levels.
const fn snap(value: u8) -> u8 {
    let level = (value as u16 + PANEL_LEVEL as u16 / 2) / PANEL_LEVEL as u16;
    (level * PANEL_LEVEL as u16) as u8
}

const fn snap_rgb([red, green, blue]: [u8; 3]) -> [u8; 3] {
    [snap(red), snap(green), snap(blue)]
}

fn scale_toward(colour: [u8; 3], target: u8, percent: u16) -> [u8; 3] {
    colour.map(|channel| {
        let channel = u16::from(channel);
        let target = u16::from(target);
        let moved = if channel > target {
            channel - (channel - target) * percent / 100
        } else {
            channel + (target - channel) * percent / 100
        };
        u8::try_from(moved).unwrap_or(u8::MAX)
    })
}

/// Text darker than this on a light field, or lighter than its opposite on a
/// dark one, stays readable at the size a terminal is set in. Colour on a
/// Kaleido panel is half the resolution of its black, so coloured strokes
/// that thin are paler than they were asked for, and the shade is pushed
/// further from the field than a screen would need.
const DARKEST_LIGHT_TEXT: u8 = 0x70;
const LIGHTEST_DARK_TEXT: u8 = 0xA8;

/// Pushes a text colour away from its field until it can be read on it.
fn readable(colour: [u8; 3], on_dark: bool) -> [u8; 3] {
    let mut colour = colour;
    for _ in 0..12 {
        let lightness = luma(colour);
        if on_dark && lightness >= LIGHTEST_DARK_TEXT || !on_dark && lightness <= DARKEST_LIGHT_TEXT
        {
            break;
        }
        colour = scale_toward(colour, if on_dark { u8::MAX } else { 0 }, 20);
    }
    snap_rgb(colour)
}

/// What a run is painted with: its letters, the blocks and lines among them,
/// and its field when it has one.
///
/// Blocks keep a colour that letters give up. A pale colour is darkened for
/// letters because thin strokes vanish on paper, but a block is a solid area
/// and reads in its own colour, so a logo stays the colour it was drawn in.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct CellPaint {
    pub ink: Paint,
    pub solid: Paint,
    pub field: Option<Paint>,
}

/// Resolves a run's style against the terminal it is drawn in.
///
/// On a colour panel the colours are the program's, snapped to the panel's
/// 4096 and with text pushed far enough from its field to be read. On a grey
/// one a field becomes the nearest grey and text stays ink or paper,
/// whichever its field needs: a band, a selection or a highlighted line is
/// still there to see, and no letter is left grey on grey.
pub(crate) fn resolve(
    style: TerminalStyle,
    colour_panel: bool,
    plain_ink: Paint,
    plain_field: Paint,
) -> CellPaint {
    let plain_ink_rgb = paint_rgb(plain_ink);
    let plain_field_rgb = paint_rgb(plain_field);
    let (mut foreground, mut background) = (rgb_of(style.foreground), rgb_of(style.background));
    if style.has(TerminalStyle::INVERSE) {
        let ink = foreground.unwrap_or(plain_ink_rgb);
        let field = background.unwrap_or(plain_field_rgb);
        foreground = Some(field);
        background = Some(ink);
    }
    let field = background.map(|rgb| {
        if colour_panel {
            Paint::Colour(snap_rgb(rgb))
        } else {
            Paint::Grey(snap(luma(rgb)))
        }
    });
    let under = field.map_or(plain_field.luma(), Paint::luma);
    let on_dark = under < 0x80;
    let dim = style.has(TerminalStyle::DIM);
    let ink = match (colour_panel, foreground) {
        (true, Some(rgb)) if !dim => Paint::Colour(readable(rgb, on_dark)),
        (true, Some(rgb)) => Paint::Colour(snap_rgb(scale_toward(
            readable(rgb, on_dark),
            if on_dark { 0 } else { u8::MAX },
            35,
        ))),
        _ if dim => Paint::Grey(if on_dark {
            PANEL_LEVEL * 9
        } else {
            PANEL_LEVEL * 6
        }),
        _ if field.is_none() && foreground.is_none() => plain_ink,
        _ => Paint::Grey(if on_dark { tone::PAPER } else { tone::INK }),
    };
    let solid = match (colour_panel, foreground) {
        (true, Some(rgb)) if !dim => Paint::Colour(snap_rgb(rgb)),
        (true, Some(rgb)) => Paint::Colour(snap_rgb(scale_toward(
            rgb,
            if on_dark { 0 } else { u8::MAX },
            35,
        ))),
        _ => ink,
    };
    CellPaint { ink, solid, field }
}

const fn paint_rgb(paint: Paint) -> [u8; 3] {
    match paint {
        Paint::Grey(value) => [value, value, value],
        Paint::Colour(rgb) => rgb,
    }
}

/// The arms of each box drawing character, two bits each: up, right, down,
/// left from the high bits, as none, light, heavy or double. Zero for the
/// dashed lines, the arcs and the diagonals, which are drawn by name.
const BOX_ARMS: [u8; 128] = [
    0x11, 0x22, 0x44, 0x88, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x14, 0x24, 0x18, 0x28,
    0x05, 0x06, 0x09, 0x0A, 0x50, 0x60, 0x90, 0xA0, 0x41, 0x42, 0x81, 0x82, 0x54, 0x64, 0x94, 0x58,
    0x98, 0xA4, 0x68, 0xA8, 0x45, 0x46, 0x85, 0x49, 0x89, 0x86, 0x4A, 0x8A, 0x15, 0x16, 0x25, 0x26,
    0x19, 0x1A, 0x29, 0x2A, 0x51, 0x52, 0x61, 0x62, 0x91, 0x92, 0xA1, 0xA2, 0x55, 0x56, 0x65, 0x66,
    0x95, 0x59, 0x99, 0x96, 0xA5, 0x5A, 0x69, 0xA6, 0x6A, 0x9A, 0xA9, 0xAA, 0x00, 0x00, 0x00, 0x00,
    0x33, 0xCC, 0x34, 0x1C, 0x3C, 0x07, 0x0D, 0x0F, 0x70, 0xD0, 0xF0, 0x43, 0xC1, 0xC3, 0x74, 0xDC,
    0xFC, 0x47, 0xCD, 0xCF, 0x37, 0x1D, 0x3F, 0x73, 0xD1, 0xF3, 0x77, 0xDD, 0xFF, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x01, 0x40, 0x10, 0x04, 0x02, 0x80, 0x20, 0x08, 0x21, 0x48, 0x12, 0x84,
];

/// Whether `character` is drawn as a shape rather than set from the font.
#[must_use]
pub fn is_shape(character: char) -> bool {
    matches!(character, '\u{2500}'..='\u{259F}' | '\u{2800}'..='\u{28FF}')
}

/// A character the font has no glyph for, as the nearest one it has.
///
/// The circles and corner a coding assistant draws its replies with are
/// newer than the face, and a missing glyph would be drawn as nothing, which
/// loses the mark that says where an answer starts.
#[must_use]
pub fn stand_in(character: char) -> char {
    match character {
        '\u{23FA}' | '\u{2B24}' | '\u{25CF}' => '\u{25CF}',
        '\u{23BF}' => '\u{2514}',
        '\u{2B58}' => '\u{25CB}',
        _ => '\u{00B7}',
    }
}

/// Draws a shape character into its cell. Returns false for a character
/// that is not one, which the caller sets from the font.
pub(crate) fn draw_shape(
    surface: &mut Surface,
    character: char,
    cell: Rect,
    paint: Paint,
    clip: Rect,
) -> bool {
    let code = u32::from(character);
    match code {
        0x2500..=0x257F => draw_box(surface, code, cell, paint, clip),
        0x2580..=0x259F => draw_block(surface, code, cell, paint, clip),
        0x2800..=0x28FF => draw_braille(surface, code - 0x2800, cell, paint, clip),
        _ => return false,
    }
    true
}

fn fill(surface: &mut Surface, rect: Rect, paint: Paint, clip: Rect) {
    if let Some(rect) = rect.intersection(clip) {
        surface.fill_rect_paint(rect, paint);
    }
}

fn fill_coverage(surface: &mut Surface, rect: Rect, paint: Paint, coverage: u8, clip: Rect) {
    let Some(rect) = rect.intersection(clip) else {
        return;
    };
    for y in rect.y..rect.y.saturating_add(rect.height) {
        for x in rect.x..rect.x.saturating_add(rect.width) {
            match paint {
                Paint::Grey(value) => surface.blend(x, y, value, coverage),
                Paint::Colour(rgb) => surface.blend_colour(x, y, rgb, coverage),
            }
        }
    }
}

const fn span(from: i32, to: i32) -> (i32, i32) {
    if to > from {
        (from, to - from)
    } else {
        (to, from - to)
    }
}

fn vertical(
    surface: &mut Surface,
    x: i32,
    from: i32,
    to: i32,
    width: i32,
    paint: Paint,
    clip: Rect,
) {
    let (y, height) = span(from, to);
    fill(
        surface,
        Rect {
            x,
            y,
            width,
            height,
        },
        paint,
        clip,
    );
}

fn horizontal(
    surface: &mut Surface,
    y: i32,
    from: i32,
    to: i32,
    height: i32,
    paint: Paint,
    clip: Rect,
) {
    let (x, width) = span(from, to);
    fill(
        surface,
        Rect {
            x,
            y,
            width,
            height,
        },
        paint,
        clip,
    );
}

/// The stroke of a light line: a twelfth of the cell's height, at least a
/// pixel, which at the terminal's size is the weight of the letters beside it.
fn light_stroke(cell: Rect) -> i32 {
    (cell.height / 12).max(1)
}

#[allow(clippy::too_many_lines)]
fn draw_box(surface: &mut Surface, code: u32, cell: Rect, paint: Paint, clip: Rect) {
    let thin = light_stroke(cell);
    let thick = thin * 2;
    let (left, top) = (cell.x, cell.y);
    let (right, bottom) = (cell.x + cell.width, cell.y + cell.height);
    let cx = cell.x + cell.width / 2;
    let cy = cell.y + cell.height / 2;
    let index = (code - 0x2500) as usize;
    match code {
        // Dashed lines: the line, broken into two, three or four.
        0x2504..=0x250B | 0x254C..=0x254F => {
            let (pieces, heavy, upright) = match code {
                0x2504 => (3, false, false),
                0x2505 => (3, true, false),
                0x2506 => (3, false, true),
                0x2507 => (3, true, true),
                0x2508 => (4, false, false),
                0x2509 => (4, true, false),
                0x250A => (4, false, true),
                0x250B => (4, true, true),
                0x254C => (2, false, false),
                0x254D => (2, true, false),
                0x254E => (2, false, true),
                _ => (2, true, true),
            };
            let stroke = if heavy { thick } else { thin };
            let length = if upright { cell.height } else { cell.width };
            let step = length / pieces;
            for piece in 0..pieces {
                let start = piece * step;
                let end = start + step * 2 / 3;
                if upright {
                    vertical(
                        surface,
                        cx - stroke / 2,
                        top + start,
                        top + end,
                        stroke,
                        paint,
                        clip,
                    );
                } else {
                    horizontal(
                        surface,
                        cy - stroke / 2,
                        left + start,
                        left + end,
                        stroke,
                        paint,
                        clip,
                    );
                }
            }
        }
        // Rounded corners, drawn as a quarter circle that meets the middle
        // of the two edges it joins.
        0x256D..=0x2570 => {
            let (toward_right, toward_down) = match code {
                0x256D => (true, true),
                0x256E => (false, true),
                0x256F => (false, false),
                _ => (true, false),
            };
            let radius = (cell.width / 2).min(cell.height / 2).max(1);
            // The arm along the long side runs straight to where the curve starts.
            if toward_down {
                vertical(
                    surface,
                    cx - thin / 2,
                    cy + radius,
                    bottom,
                    thin,
                    paint,
                    clip,
                );
            } else {
                vertical(surface, cx - thin / 2, top, cy - radius, thin, paint, clip);
            }
            if toward_right {
                horizontal(
                    surface,
                    cy - thin / 2,
                    cx + radius,
                    right,
                    thin,
                    paint,
                    clip,
                );
            } else {
                horizontal(surface, cy - thin / 2, left, cx - radius, thin, paint, clip);
            }
            let centre_x = if toward_right {
                cx + radius
            } else {
                cx - radius
            };
            let centre_y = if toward_down {
                cy + radius
            } else {
                cy - radius
            };
            let r = f64::from(radius);
            let half = f64::from(thin) / 2.0;
            for y in (cy - radius - thin)..=(cy + radius + thin) {
                for x in (cx - radius - thin)..=(cx + radius + thin) {
                    let on_side_x = if toward_right {
                        x >= cx - thin
                    } else {
                        x <= cx + thin
                    };
                    let on_side_y = if toward_down {
                        y >= cy - thin
                    } else {
                        y <= cy + thin
                    };
                    let inside_x = if toward_right {
                        x <= centre_x
                    } else {
                        x >= centre_x
                    };
                    let inside_y = if toward_down {
                        y <= centre_y
                    } else {
                        y >= centre_y
                    };
                    if !(on_side_x && on_side_y && inside_x && inside_y) {
                        continue;
                    }
                    let dx = f64::from(x) + 0.5 - f64::from(centre_x);
                    let dy = f64::from(y) + 0.5 - f64::from(centre_y);
                    let off = ((dx * dx + dy * dy).sqrt() - r).abs();
                    let coverage = ((half + 0.5 - off).clamp(0.0, 1.0) * 255.0) as u8;
                    if coverage > 0 && clip.contains(x, y) && cell.contains(x, y) {
                        match paint {
                            Paint::Grey(value) => surface.blend(x, y, value, coverage),
                            Paint::Colour(rgb) => surface.blend_colour(x, y, rgb, coverage),
                        }
                    }
                }
            }
        }
        // Diagonals, corner to corner.
        0x2571..=0x2573 => {
            let rising = code != 0x2572;
            let falling = code != 0x2571;
            for row in 0..cell.height {
                let along = row * cell.width / cell.height.max(1);
                let y = top + row;
                if falling {
                    horizontal(
                        surface,
                        y,
                        left + along - thin / 2,
                        left + along + thin - thin / 2,
                        1,
                        paint,
                        clip,
                    );
                }
                if rising {
                    let x = right - 1 - along;
                    horizontal(
                        surface,
                        y,
                        x - thin / 2,
                        x + thin - thin / 2,
                        1,
                        paint,
                        clip,
                    );
                }
            }
        }
        _ => {
            let arms = BOX_ARMS[index];
            let weight = |shift: u8| (arms >> shift) & 3;
            let (up, east, down, west) = (weight(6), weight(4), weight(2), weight(0));
            let gap = thin;
            // A single or heavy arm runs from the edge to past the middle, so
            // arms of any weight meet without a notch.
            let solo = |surface: &mut Surface, arm: u8, which: u8| {
                let stroke = if arm == 2 { thick } else { thin };
                let overlap = thick / 2 + 1;
                match which {
                    0 => vertical(
                        surface,
                        cx - stroke / 2,
                        top,
                        cy + overlap,
                        stroke,
                        paint,
                        clip,
                    ),
                    1 => horizontal(
                        surface,
                        cy - stroke / 2,
                        cx - overlap,
                        right,
                        stroke,
                        paint,
                        clip,
                    ),
                    2 => vertical(
                        surface,
                        cx - stroke / 2,
                        cy - overlap,
                        bottom,
                        stroke,
                        paint,
                        clip,
                    ),
                    _ => horizontal(
                        surface,
                        cy - stroke / 2,
                        left,
                        cx + overlap,
                        stroke,
                        paint,
                        clip,
                    ),
                }
            };
            // A double arm is two thin lines a stroke apart. Toward the
            // middle each line stops where the arm across it says: at that
            // arm's near line when it is double too, so a corner has an inner
            // and an outer edge and nothing crossing inside it; at its middle
            // when it is single; and past the middle when there is none, to
            // meet the arm opposite.
            let stop = |across: u8| match across {
                3 => -gap,
                0 => gap,
                _ => 0,
            };
            let reach = thin - thin / 2;
            for (arm, which) in [(up, 0_u8), (east, 1), (down, 2), (west, 3)] {
                if arm == 0 {
                    continue;
                }
                if arm != 3 {
                    solo(surface, arm, which);
                    continue;
                }
                let (near, far) = (-gap - thin / 2, gap - thin / 2);
                match which {
                    0 => {
                        vertical(
                            surface,
                            cx + near,
                            top,
                            cy + stop(west) + reach,
                            thin,
                            paint,
                            clip,
                        );
                        vertical(
                            surface,
                            cx + far,
                            top,
                            cy + stop(east) + reach,
                            thin,
                            paint,
                            clip,
                        );
                    }
                    2 => {
                        vertical(
                            surface,
                            cx + near,
                            cy - stop(west) - thin / 2,
                            bottom,
                            thin,
                            paint,
                            clip,
                        );
                        vertical(
                            surface,
                            cx + far,
                            cy - stop(east) - thin / 2,
                            bottom,
                            thin,
                            paint,
                            clip,
                        );
                    }
                    1 => {
                        horizontal(
                            surface,
                            cy + near,
                            cx - stop(up) - thin / 2,
                            right,
                            thin,
                            paint,
                            clip,
                        );
                        horizontal(
                            surface,
                            cy + far,
                            cx - stop(down) - thin / 2,
                            right,
                            thin,
                            paint,
                            clip,
                        );
                    }
                    _ => {
                        horizontal(
                            surface,
                            cy + near,
                            left,
                            cx + stop(up) + reach,
                            thin,
                            paint,
                            clip,
                        );
                        horizontal(
                            surface,
                            cy + far,
                            left,
                            cx + stop(down) + reach,
                            thin,
                            paint,
                            clip,
                        );
                    }
                }
            }
        }
    }
}

fn draw_block(surface: &mut Surface, code: u32, cell: Rect, paint: Paint, clip: Rect) {
    let Rect {
        x,
        y,
        width,
        height,
    } = cell;
    let eighth_down = |n: i32| height * n / 8;
    let eighth_across = |n: i32| width * n / 8;
    let (half_w, half_h) = (width / 2, height / 2);
    let part = |dx: i32, dy: i32, w: i32, h: i32| Rect {
        x: x + dx,
        y: y + dy,
        width: w,
        height: h,
    };
    let quadrant = |which: u8| match which {
        0 => part(0, 0, half_w, half_h),
        1 => part(half_w, 0, width - half_w, half_h),
        2 => part(0, half_h, half_w, height - half_h),
        _ => part(half_w, half_h, width - half_w, height - half_h),
    };
    // Quadrants as upper left, upper right, lower left, lower right.
    let quadrants: &[u8] = match code {
        0x2596 => &[2],
        0x2597 => &[3],
        0x2598 => &[0],
        0x2599 => &[0, 2, 3],
        0x259A => &[0, 3],
        0x259B => &[0, 1, 2],
        0x259C => &[0, 1, 3],
        0x259D => &[1],
        0x259E => &[1, 2],
        0x259F => &[1, 2, 3],
        _ => &[],
    };
    if !quadrants.is_empty() {
        for which in quadrants {
            fill(surface, quadrant(*which), paint, clip);
        }
        return;
    }
    match code {
        0x2580 => fill(surface, part(0, 0, width, half_h), paint, clip),
        0x2581..=0x2588 => {
            let n = (code - 0x2580) as i32;
            let h = eighth_down(n);
            fill(surface, part(0, height - h, width, h), paint, clip);
        }
        0x2589..=0x258F => {
            let n = (0x2590 - code) as i32;
            fill(surface, part(0, 0, eighth_across(n), height), paint, clip);
        }
        0x2590 => fill(
            surface,
            part(half_w, 0, width - half_w, height),
            paint,
            clip,
        ),
        0x2591..=0x2593 => {
            let coverage = [64_u8, 128, 192][(code - 0x2591) as usize];
            fill_coverage(surface, cell, paint, coverage, clip);
        }
        0x2594 => fill(
            surface,
            part(0, 0, width, eighth_down(1).max(1)),
            paint,
            clip,
        ),
        _ => {
            let w = eighth_across(1).max(1);
            fill(surface, part(width - w, 0, w, height), paint, clip);
        }
    }
}

/// Braille cells are two columns of four dots; bit order is the standard's,
/// the left column's three dots, the right's three, then the bottom pair.
fn draw_braille(surface: &mut Surface, pattern: u32, cell: Rect, paint: Paint, clip: Rect) {
    const DOTS: [(i32, i32); 8] = [
        (0, 0),
        (0, 1),
        (0, 2),
        (1, 0),
        (1, 1),
        (1, 2),
        (0, 3),
        (1, 3),
    ];
    let side = (cell.width / 4).max(1);
    for (bit, (column, row)) in DOTS.iter().enumerate() {
        if pattern & (1 << bit) == 0 {
            continue;
        }
        let centre_x = cell.x + cell.width * (2 * column + 1) / 4;
        let centre_y = cell.y + cell.height * (2 * row + 1) / 8;
        fill(
            surface,
            Rect {
                x: centre_x - side / 2,
                y: centre_y - side / 2,
                width: side,
                height: side,
            },
            paint,
            clip,
        );
    }
}
