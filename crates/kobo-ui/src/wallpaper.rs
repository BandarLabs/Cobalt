//! The picture a reader shows while it sleeps without leaving Cobalt.
//!
//! An E Ink panel keeps its last image with no power at all, so whatever is on
//! it when the kernel suspends stays there for as long as the reader sleeps.
//! Left as it was, a sleeping reader looked exactly like an awake one that had
//! stopped answering, and its owner had no way to tell the difference without
//! pressing something. This is what goes up instead.
//!
//! It is the logo, the element tile with cobalt's symbol and atomic number and
//! the rest of the name beside it in the same pixel lettering, laid over the
//! metal itself: atoms packed the way
//! cobalt packs them at room temperature, in hexagonal close packing, seen
//! down the stacking axis so two layers show, the lower one sitting in the
//! hollows of the upper. The whole name is spelt out rather than the tile
//! alone, because a sleeping reader is also what people photograph, and a
//! picture of one should say what it is running. One small word under it says
//! what the reader is doing.
//!
//! Everything is computed rather than shipped as an image, because readers
//! range from about a thousand to nearly two thousand pixels across and one
//! picture would be resampled on all but one of them. The atoms are a fixed
//! fraction of the width and the lettering an integer multiple of the logo's
//! own grid, so it is the same picture on every panel and the letters stay
//! square-edged.

use super::{draw_text_in, measure_text_in, Face, FontSize, Rect, Surface};

/// The word under the logo.
pub const SLEEPING: &str = "Sleeping";

/// The logo's blue, which is the platform's own accent. Each channel is
/// already one of the sixteen levels a colour panel shows (6, 9 and 13
/// seventeenths), so it is drawn exactly rather than approximated.
const COBALT_BLUE: [u8; 3] = super::Accent::Cobalt.shades().tint;

/// The dark around the logo and between the atoms. Not pure black, which on a
/// panel full of sixteen-level grey reads as a hole rather than a shadow.
const SHADOW: u8 = 17;

/// The word's grey: light enough to read on the dark at the foot, short of
/// white so it stays a caption rather than a second headline.
const CAPTION: u8 = 238;

/// The band of a grey panel, which carries the rest of the name. The logo's
/// blue shows as a middle grey that sits flat among the lit atoms; a dark
/// band keeps the white letters on it as crisp as the ink ones on the tile,
/// and is still light enough to stand clear of the shadow around it.
const GREY_BAND: u8 = 68;

/// The whole logo in its own units, 264 across and 111 down.
const LOGO: (usize, usize) = (264, 111);

/// How far the white tile reaches across the logo.
const TILE_WIDTH: usize = 112;

/// The frame the logo draws around itself in the band's colour, so the tile
/// sits inside the band rather than beside it.
const FRAME: usize = 4;

/// The lettering of the tile, in the logo's units: left, top, width, height.
///
/// The atomic number sits small at the top left as it does on a printed
/// periodic table, and the symbol fills the rest.
const LETTERING: [(usize, usize, usize, usize); 27] = [
    // 2
    (16, 16, 9, 3),
    (22, 19, 3, 3),
    (16, 22, 9, 3),
    (16, 25, 3, 3),
    (16, 28, 9, 3),
    // 7
    (28, 16, 9, 3),
    (34, 19, 3, 3),
    (34, 22, 3, 3),
    (34, 25, 3, 3),
    (34, 28, 3, 3),
    // C
    (24, 39, 24, 8),
    (16, 47, 8, 8),
    (48, 47, 8, 8),
    (16, 55, 8, 8),
    (16, 63, 8, 8),
    (16, 71, 8, 8),
    (16, 79, 8, 8),
    (48, 79, 8, 8),
    (24, 87, 24, 8),
    // o
    (72, 55, 16, 8),
    (64, 63, 8, 8),
    (88, 63, 8, 8),
    (64, 71, 8, 8),
    (88, 71, 8, 8),
    (64, 79, 8, 8),
    (88, 79, 8, 8),
    (72, 87, 16, 8),
];

/// The rest of the name, white on the band, in the logo's units.
const BALT: [(usize, usize, usize, usize); 30] = [
    // b
    (128, 39, 8, 8),
    (128, 47, 8, 8),
    (128, 55, 24, 8),
    (128, 63, 8, 8),
    (152, 63, 8, 8),
    (128, 71, 8, 8),
    (152, 71, 8, 8),
    (128, 79, 8, 8),
    (152, 79, 8, 8),
    (128, 87, 24, 8),
    // a
    (168, 55, 24, 8),
    (192, 63, 8, 8),
    (168, 71, 32, 8),
    (168, 79, 8, 8),
    (192, 79, 8, 8),
    (168, 87, 32, 8),
    // l
    (208, 39, 8, 8),
    (208, 47, 8, 8),
    (208, 55, 8, 8),
    (208, 63, 8, 8),
    (208, 71, 8, 8),
    (208, 79, 8, 8),
    (208, 87, 8, 8),
    // t
    (232, 39, 8, 8),
    (232, 47, 8, 8),
    (224, 55, 24, 8),
    (232, 63, 8, 8),
    (232, 71, 8, 8),
    (232, 79, 8, 8),
    (232, 87, 16, 8),
];

/// An ordered dither, so the shading of each atom comes out as a smooth
/// gradient across the sixteen levels instead of as rings where one level
/// gives way to the next.
const BAYER: [[u8; 4]; 4] = [[0, 8, 2, 10], [12, 4, 14, 6], [3, 11, 1, 9], [15, 7, 13, 5]];

/// Draws the sleeping picture over the whole of `surface`.
///
/// `colour` is whether the panel shows colour. On one that does the atoms are
/// the logo's blue and so are the band and the symbol; on a grey panel they
/// are grey, the band dark and the symbol ink.
pub fn draw_sleeping(surface: &mut Surface, colour: bool) {
    let (width, height) = (surface.width, surface.height);
    if width == 0 || height == 0 {
        return;
    }
    surface.clear(SHADOW);
    let mut chroma = colour.then(|| vec![0_u8; width * height * 3]);
    let field = Field::new(width, height);
    for y in 0..height {
        for x in 0..width {
            let light = field.light(x, y);
            let threshold = f32::from(BAYER[y % 4][x % 4]) / 16.0;
            let index = y * width + x;
            match &mut chroma {
                Some(plane) => {
                    let rgb = tint(light).map(|channel| level(channel, threshold));
                    surface.pixels[index] = luminance(rgb);
                    plane[index * 3..index * 3 + 3].copy_from_slice(&rgb);
                }
                None => surface.pixels[index] = level(light, threshold),
            }
        }
    }
    surface.chroma = chroma;
    draw_logo(surface, colour);
    draw_caption(surface);
}

/// The lit atoms, and where the light falls on them.
struct Field {
    /// An atom's radius in pixels.
    radius: f32,
    /// The centre of the light, which sits a little above the middle so the
    /// logo is lit and the word at the foot is on the dark.
    centre: (f32, f32),
    /// How far the light reaches before it has fallen to nothing.
    reach: (f32, f32),
}

impl Field {
    fn new(width: usize, height: usize) -> Self {
        let (width, height) = (pixels(width), pixels(height));
        Self {
            // Twelve atoms across. Fewer and each one is a ball rather than
            // part of a metal; more and at 212 pixels to the inch the
            // highlights merge into a texture with no depth.
            radius: width / 24.0,
            centre: (width / 2.0, height * 0.42),
            reach: (width * 0.62, height * 0.62),
        }
    }

    /// How much light leaves one pixel, from 0 to 1.
    fn light(&self, x: usize, y: usize) -> f32 {
        let (x, y) = (pixels(x), pixels(y));
        let radius = self.radius;
        // The upper layer, then the lower layer in its hollows: offset by one
        // radius across and by a third of a row's height down, smaller because
        // it is further away and dimmer because the upper layer shades it.
        let lower = sphere(
            x - radius,
            y - radius / 3.0_f32.sqrt(),
            radius,
            radius * 0.92,
        )
        .map(|lit| lit * 0.55);
        let upper = sphere(x, y, radius, radius);
        let shade = upper.or(lower).unwrap_or(0.06);
        let distance = (((x - self.centre.0) / self.reach.0).powi(2)
            + ((y - self.centre.1) / self.reach.1).powi(2))
        .sqrt();
        let spot = (1.15 - 0.95 * distance).clamp(0.0, 1.0).powf(1.3);
        (shade * spot).clamp(0.0, 1.0)
    }
}

/// The light leaving one pixel of the nearest atom in a close-packed layer, or
/// `None` when the pixel falls between atoms.
///
/// `x` and `y` are measured from the layer's first centre. Rows are a radius
/// times the square root of three apart and every other row is shifted by one
/// radius, which is what packs each atom against six neighbours.
fn sphere(x: f32, y: f32, spacing: f32, radius: f32) -> Option<f32> {
    let row_height = spacing * 3.0_f32.sqrt();
    let row = (y / row_height).round();
    let shift = if row.rem_euclid(2.0) == 0.0 {
        0.0
    } else {
        spacing
    };
    let column = ((x - shift) / (spacing * 2.0)).round();
    let across = (x - shift - column * spacing * 2.0) / radius;
    let down = (y - row * row_height) / radius;
    let reach = across * across + down * down;
    if reach >= 1.0 {
        return None;
    }
    let toward = (1.0 - reach).sqrt();
    // Light from the upper left and in front, as a page is lit from a window.
    let (lx, ly, lz) = (-0.45_f32, -0.55_f32, 0.70_f32);
    let length = (lx * lx + ly * ly + lz * lz).sqrt();
    let facing = ((across * lx + down * ly + toward * lz) / length).clamp(0.0, 1.0);
    let shine = facing.powi(24) * 0.55;
    // The edge of each atom darkens so neighbours separate without a drawn
    // outline.
    let rim = ((reach - 0.86) / 0.14).clamp(0.0, 1.0);
    Some((0.10 + 0.62 * facing + shine) * (1.0 - 0.6 * rim))
}

/// One shade of the field in the logo's blue: dark shades run from black up
/// to the blue, light ones from the blue up to white, so the highlights stay
/// highlights on a colour panel.
fn tint(light: f32) -> [f32; 3] {
    COBALT_BLUE.map(|channel| {
        let blue = f32::from(channel) / 255.0;
        if light < 0.5 {
            light * 2.0 * blue
        } else {
            blue + (light - 0.5) * 2.0 * (1.0 - blue)
        }
    })
}

/// One of the panel's sixteen levels for a light between 0 and 1, dithered by
/// `threshold`.
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the value is floored and clamped to 0..=15 first"
)]
fn level(light: f32, threshold: f32) -> u8 {
    let step = (light * 15.0 + threshold).floor().clamp(0.0, 15.0) as u8;
    step * 17
}

/// The grey a colour shows as, for the grey plane every frame carries.
fn luminance([red, green, blue]: [u8; 3]) -> u8 {
    let weighted = 299 * u32::from(red) + 587 * u32::from(green) + 114 * u32::from(blue);
    u8::try_from(weighted / 1000).unwrap_or(u8::MAX)
}

/// A pixel count as a coordinate. Panels are a few thousand pixels at most,
/// far inside what a float holds exactly.
fn pixels(count: usize) -> f32 {
    f32::from(u16::try_from(count).unwrap_or(u16::MAX))
}

/// Where the logo goes: its left and top, and the size of one logo unit.
fn logo_place(width: usize, height: usize) -> (usize, usize, usize) {
    // At most four fifths of the width, in whole logo units so every letter's
    // edge falls on a pixel boundary. That is three quarters or more of every
    // panel Cobalt runs on.
    let unit = (width * 4 / 5 / LOGO.0).max(1);
    let left = width.saturating_sub(LOGO.0 * unit) / 2;
    let top = (height * 42 / 100).saturating_sub(LOGO.1 * unit / 2);
    (left, top, unit)
}

fn draw_logo(surface: &mut Surface, colour: bool) {
    let (left, top, unit) = logo_place(surface.width, surface.height);
    let border = unit * 2;
    fill(
        surface,
        (left.saturating_sub(border), top.saturating_sub(border)),
        (LOGO.0 * unit + border * 2, LOGO.1 * unit + border * 2),
        [SHADOW; 3],
    );
    let band = if colour { COBALT_BLUE } else { [GREY_BAND; 3] };
    let ink = if colour { COBALT_BLUE } else { [0; 3] };
    let paper = [u8::MAX; 3];
    let mut put = |(x, y, across, down): (usize, usize, usize, usize), rgb| {
        fill(
            surface,
            (left + x * unit, top + y * unit),
            (across * unit, down * unit),
            rgb,
        );
    };
    put((0, 0, LOGO.0, LOGO.1), band);
    put(
        (FRAME, FRAME, TILE_WIDTH - FRAME, LOGO.1 - FRAME * 2),
        paper,
    );
    for letter in LETTERING {
        put(letter, ink);
    }
    for letter in BALT {
        put(letter, paper);
    }
}

fn fill(
    surface: &mut Surface,
    (left, top): (usize, usize),
    (across, down): (usize, usize),
    rgb: [u8; 3],
) {
    let right = (left + across).min(surface.width);
    let bottom = (top + down).min(surface.height);
    let grey = luminance(rgb);
    for y in top..bottom {
        for x in left..right {
            let index = y * surface.width + x;
            surface.pixels[index] = grey;
            if let Some(plane) = &mut surface.chroma {
                plane[index * 3..index * 3 + 3].copy_from_slice(&rgb);
            }
        }
    }
}

fn draw_caption(surface: &mut Surface) {
    let width = i32::try_from(surface.width).unwrap_or(i32::MAX);
    let height = i32::try_from(surface.height).unwrap_or(i32::MAX);
    let (across, _) = measure_text_in(SLEEPING, FontSize::Body, Face::Text);
    let whole = Rect {
        x: 0,
        y: 0,
        width,
        height,
    };
    draw_text_in(
        surface,
        SLEEPING,
        (width - across) / 2,
        height - height * 9 / 100,
        FontSize::Body,
        Face::Text,
        CAPTION,
        whole,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLARA: (usize, usize) = (1072, 1448);

    fn drawn(colour: bool) -> Surface {
        let mut surface = Surface::new(CLARA.0, CLARA.1);
        draw_sleeping(&mut surface, colour);
        surface
    }

    fn grey_at(surface: &Surface, x: usize, y: usize) -> u8 {
        surface.pixels[y * surface.width + x]
    }

    #[test]
    fn the_light_falls_on_the_logo_and_leaves_the_corners_dark() {
        let surface = drawn(false);
        let mean = |left: usize, top: usize| {
            let mut sum = 0_u32;
            for y in top..top + 60 {
                for x in left..left + 60 {
                    sum += u32::from(grey_at(&surface, x, y));
                }
            }
            sum / 3600
        };
        let (left, top, _) = logo_place(CLARA.0, CLARA.1);
        let beside_the_logo = mean(left.saturating_sub(80), top + 60);
        assert!(
            mean(0, 0) < beside_the_logo / 2,
            "the corners are not darker"
        );
        assert!(mean(CLARA.0 - 60, CLARA.1 - 60) < beside_the_logo / 2);
    }

    #[test]
    fn every_pixel_of_the_field_is_one_of_the_panels_sixteen_greys() {
        let surface = drawn(false);
        // Above the caption, which is antialiased type like any other text.
        let field_end = CLARA.1 * 88 / 100;
        assert!(surface.pixels[..field_end * CLARA.0]
            .iter()
            .all(|grey| grey % 17 == 0));
    }

    #[test]
    fn the_lettering_is_ink_on_white_with_square_edges() {
        let surface = drawn(false);
        let (left, top, unit) = logo_place(CLARA.0, CLARA.1);
        // Inside the top stroke of the C, and just above it on the tile.
        let stroke = (left + 30 * unit, top + 40 * unit);
        assert_eq!(grey_at(&surface, stroke.0, stroke.1), 0);
        assert_eq!(grey_at(&surface, stroke.0, top + 39 * unit - 1), u8::MAX);
        assert_eq!(grey_at(&surface, stroke.0, top + 39 * unit), 0);
    }

    #[test]
    fn a_colour_panel_gets_the_logos_blue_exactly_and_a_matching_grey_plane() {
        let surface = drawn(true);
        let (left, top, unit) = logo_place(CLARA.0, CLARA.1);
        let index = (top + 40 * unit) * CLARA.0 + left + 30 * unit;
        let chroma = surface.chroma.as_ref().expect("a colour plane");
        assert_eq!(&chroma[index * 3..index * 3 + 3], &COBALT_BLUE);
        assert_eq!(surface.pixels[index], luminance(COBALT_BLUE));
        assert!(surface.has_colour());
    }

    #[test]
    fn a_grey_panel_is_given_no_colour_plane() {
        assert!(drawn(false).chroma.is_none());
    }

    #[test]
    fn the_word_is_written_on_the_dark_under_the_logo() {
        let surface = drawn(false);
        let from = CLARA.1 - CLARA.1 * 9 / 100;
        let lit = surface.pixels[from * CLARA.0..(from + 40) * CLARA.0]
            .iter()
            .filter(|grey| **grey > 200)
            .count();
        assert!(lit > 50, "no caption found at the foot");
    }

    #[test]
    fn the_logo_keeps_whole_units_and_fills_most_of_every_panel() {
        for (width, height) in [(1072, 1448), (1264, 1680), (1404, 1872), (758, 1024)] {
            let (left, top, unit) = logo_place(width, height);
            assert!(unit >= 1);
            assert!(left + LOGO.0 * unit <= width);
            assert!(top + LOGO.1 * unit <= height);
            assert!(LOGO.0 * unit * 10 >= width * 6, "too small on {width}");
        }
    }

    #[test]
    fn the_rest_of_the_name_is_white_on_the_band() {
        for colour in [false, true] {
            let surface = drawn(colour);
            let (left, top, unit) = logo_place(CLARA.0, CLARA.1);
            // Inside the stem of the l, and in the band just left of it.
            let stem = grey_at(&surface, left + 210 * unit, top + 60 * unit);
            let band = grey_at(&surface, left + 204 * unit, top + 60 * unit);
            assert_eq!(stem, u8::MAX);
            let expected = if colour {
                luminance(COBALT_BLUE)
            } else {
                GREY_BAND
            };
            assert_eq!(band, expected);
        }
    }

    #[test]
    fn an_empty_surface_is_left_alone() {
        let mut surface = Surface::new(0, 0);
        draw_sleeping(&mut surface, true);
        assert!(surface.pixels.is_empty());
    }
}
