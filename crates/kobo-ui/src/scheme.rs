//! Paper on ink: every screen reversed, for a room with the lamp off.
//!
//! The renderer draws ink on paper and nothing else. It has more than two
//! hundred places that name a tone, and a second set of tones chosen place by
//! place would be a second design to keep true to the first for ever. So a dark
//! screen is the light one reversed once it is drawn: text, rules, bars and
//! glyphs all turn together, selected things stay the opposite of what is
//! round them, and the frame planner sees the same two-level changes it saw
//! before, so the panel is driven with the same waveforms.
//!
//! What must not turn is whatever is not ink on paper to begin with. A
//! photograph reversed is a negative, a code a camera reads is specified dark
//! on light, a white piece on a board becomes the black one, and a terminal is
//! already the colour its owner picked. Those say so as they are drawn, with
//! [`keep`], and are left exactly as the light screen has them.

use std::cell::RefCell;

use crate::{luma, CellStyle, LayoutKind, LayoutNode, Paint, PicturePixels, Rect, Surface};

/// Whether a screen is ink on paper or paper on ink.
///
/// Runtime-owned and never on the wire, like the rest of [`crate::Chrome`]:
/// an application draws one screen and the owner decides how the reader shows
/// it.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Scheme {
    /// Ink on paper, as every screen is drawn.
    #[default]
    Light,
    /// The same screen reversed, with pictures left alone.
    Dark,
}

thread_local! {
    /// The rectangles of the frame being painted that stay as drawn. `None`
    /// while a light screen is painted, so keeping costs it nothing.
    static KEPT: RefCell<Option<Vec<Rect>>> = const { RefCell::new(None) };
}

/// Paints with `body` and, for a dark screen, reverses what it drew.
pub(crate) fn painted(
    scheme: Scheme,
    surface: &mut Surface,
    clip: Rect,
    body: impl FnOnce(&mut Surface),
) {
    if scheme == Scheme::Light {
        body(surface);
        return;
    }
    let outer = KEPT.with(|kept| kept.borrow_mut().replace(Vec::new()));
    body(surface);
    let kept = KEPT.with(|kept| std::mem::replace(&mut *kept.borrow_mut(), outer));
    surface.reverse(clip, &kept.unwrap_or_default());
}

/// Says that `rect` of the frame being painted is not ink on paper and stays
/// as it is on a dark screen.
pub(crate) fn keep(rect: Rect) {
    KEPT.with(|kept| {
        if let Some(kept) = kept.borrow_mut().as_mut() {
            kept.push(rect);
        }
    });
}

/// Says that a sheet with corners of `radius` was drawn at `rect`, over
/// whatever the page had there, and turns with the rest of the screen.
///
/// A menu opened over a board or a photograph covers part of something kept
/// as drawn. Without this its half over the board stayed ink on paper and its
/// other half was reversed, with an entry on the seam cut in two. Outside the
/// rounded corners the board still shows, so those pixels stay kept.
pub(crate) fn cover(rect: Rect, radius: i32) {
    KEPT.with(|kept| {
        let mut kept = kept.borrow_mut();
        let Some(kept) = kept.as_mut() else {
            return;
        };
        if !kept.iter().any(|held| held.intersection(rect).is_some()) {
            return;
        }
        let radius = radius.clamp(0, (rect.height / 2).min(rect.width / 2));
        let mut strips = vec![Rect {
            y: rect.y + radius,
            height: rect.height - 2 * radius,
            ..rect
        }];
        for row in 0..radius {
            // How far in from the straight side the corner's arc is here.
            let rise = radius - row;
            let reach = (0..=radius)
                .rev()
                .find(|across| across * across + rise * rise <= radius * radius)
                .unwrap_or(0);
            let inset = radius - reach;
            for y in [rect.y + row, rect.y + rect.height - 1 - row] {
                strips.push(Rect {
                    x: rect.x + inset,
                    y,
                    width: rect.width - 2 * inset,
                    height: 1,
                });
            }
        }
        for strip in strips {
            *kept = kept.iter().flat_map(|held| without(*held, strip)).collect();
        }
    });
}

/// What is left of `whole` once `hole` is cut out of it.
fn without(whole: Rect, hole: Rect) -> Vec<Rect> {
    let Some(hole) = whole.intersection(hole) else {
        return vec![whole];
    };
    let (right, foot) = (whole.x + whole.width, whole.y + whole.height);
    let (hole_right, hole_foot) = (hole.x + hole.width, hole.y + hole.height);
    [
        Rect {
            height: hole.y - whole.y,
            ..whole
        },
        Rect {
            y: hole_foot,
            height: foot - hole_foot,
            ..whole
        },
        Rect {
            width: hole.x - whole.x,
            y: hole.y,
            height: hole.height,
            ..whole
        },
        Rect {
            x: hole_right,
            y: hole.y,
            width: right - hole_right,
            height: hole.height,
        },
    ]
    .into_iter()
    .filter(|part| part.width > 0 && part.height > 0)
    .collect()
}

/// The grey under a highlight on a screen that is about to be reversed.
///
/// Reversed, the surface grey a highlight takes on paper lies a few steps off
/// black, and on an e-ink panel a wash that close to the ground beside it is
/// lost: the words read as unmarked. So a grey highlight is painted darker
/// while a dark screen is drawn, and the reversal turns it into a mid grey that
/// the light type still stands well clear of. A colour wash needs none of
/// this, because its hue carries it.
pub(crate) const REVERSED_WASH: u8 = 187;

/// The paint for a highlight, given the paint a light screen would use.
pub(crate) fn highlight(paint: Paint) -> Paint {
    let reversing = KEPT.with(|kept| kept.borrow().is_some());
    match paint {
        Paint::Grey(_) if reversing => Paint::Grey(REVERSED_WASH),
        other => other,
    }
}

/// Keeps every game board on the screen as it is drawn.
///
/// A board says things with its tones: which squares are the dark ones, which
/// piece is white, which tile was the right letter. Reversed, the white side
/// is playing the black pieces. So a board is treated as a picture of a board
/// and stays light on a dark screen, the whole of it at once: kept square by
/// square, the paper between two squares would turn and rule the board in
/// white. The keys of a word game carry the board's tones and are kept the
/// same way, apart from it, so what lies between the two still turns.
///
/// A keyboard and a row of plain actions are controls, not a board, and turn
/// with the rest of the screen.
pub(crate) fn keep_boards(nodes: &[LayoutNode]) {
    let mut board: Option<Rect> = None;
    let mut keys: Option<Rect> = None;
    for node in nodes {
        let group = match node.kind {
            LayoutKind::Cell(
                _,
                CellStyle::Key | CellStyle::Plain | CellStyle::Pad | CellStyle::EmptyPad,
                _,
            ) => continue,
            LayoutKind::Cell(_, CellStyle::KeyTile(_), _) => &mut keys,
            LayoutKind::Cell(..) | LayoutKind::CheckeredFrame => &mut board,
            _ => continue,
        };
        *group = Some(group.map_or(node.rect, |so_far| around(so_far, node.rect)));
    }
    for rect in [board, keys].into_iter().flatten() {
        keep(rect);
    }
}

/// The smallest rectangle holding both.
fn around(first: Rect, second: Rect) -> Rect {
    let x = first.x.min(second.x);
    let y = first.y.min(second.y);
    Rect {
        x,
        y,
        width: (first.x + first.width).max(second.x + second.width) - x,
        height: (first.y + first.height).max(second.y + second.height) - y,
    }
}

/// The share of a picture, in hundredths, that has to be bare paper before it
/// is taken for a drawing in ink.
///
/// A typeset formula is a few strokes on a white field and measures well over
/// ninety. A photograph, a cover or a page of a comic with any shading falls
/// far short, and a mistake in that direction is the costly one: a negative
/// of somebody's face, where a formula left in its white box is only untidy.
const BARE_PAPER_HUNDREDTHS: usize = 85;

/// The grey from which a pixel counts as bare paper.
const BARE_PAPER: u8 = 224;

/// How much of the panel's height a picture may take, as a divisor, and still
/// be taken for a formula.
///
/// A formula set on its own line is a few lines tall. A scanned page or a page
/// of a comic fills the panel, and a book of those has to look the same from
/// one page to the next, which a test of each page's whiteness alone would not
/// give: a sparse page would turn and the busy one after it would not.
const FORMULA_SHARE_OF_PANEL: i32 = 3;

/// Whether a picture drawn bare is ink on paper, and so turns with the text.
///
/// Formulae reach the renderer as pictures, inside a sentence and on lines of
/// their own, and nothing travelling with one says what it is. Left alone on a
/// dark page each would be a white box in the middle of the words.
pub(crate) fn is_ink_drawing(pixels: PicturePixels<'_>, drawn: Rect, panel_height: usize) -> bool {
    let panel = i32::try_from(panel_height).unwrap_or(i32::MAX);
    if pixels.colour.is_some() || drawn.height > panel / FORMULA_SHARE_OF_PANEL {
        return false;
    }
    if pixels.grey.is_empty() {
        return false;
    }
    let bare = pixels
        .grey
        .iter()
        .filter(|&&grey| grey >= BARE_PAPER)
        .count();
    bare * 100 >= pixels.grey.len() * BARE_PAPER_HUNDREDTHS
}

impl Surface {
    /// Reverses `clip`, leaving every rectangle in `kept` as it is.
    ///
    /// A grey becomes its opposite. A colour keeps its hue and trades its
    /// lightness, so a tint behind a row becomes the deep shade of the same
    /// colour and a warning stays red: reversing the three channels instead
    /// would turn red into cyan, which is a different thing to say. Both are
    /// their own undoing, and every value a sixteen-grey or 4096-colour panel
    /// can show lands on another one it can show.
    pub fn reverse(&mut self, clip: Rect, kept: &[Rect]) {
        let whole = Rect {
            x: 0,
            y: 0,
            width: i32::try_from(self.width).unwrap_or(i32::MAX),
            height: i32::try_from(self.height).unwrap_or(i32::MAX),
        };
        let Some(clip) = clip.intersection(whole) else {
            return;
        };
        let kept: Vec<Rect> = kept
            .iter()
            .filter_map(|rect| rect.intersection(clip))
            .collect();
        let (left, right) = (to_index(clip.x), to_index(clip.x + clip.width));
        for y in clip.y..clip.y + clip.height {
            let row = to_index(y) * self.width;
            // The rectangles kept on this row, as spans of it. A board is a
            // few hundred cells but only one row of them crosses any line of
            // pixels, so each pixel is tested against a handful.
            let mut spans: Vec<(usize, usize)> = kept
                .iter()
                .filter(|rect| y >= rect.y && y < rect.y + rect.height)
                .map(|rect| (to_index(rect.x), to_index(rect.x + rect.width)))
                .collect();
            spans.sort_unstable();
            let mut from = left;
            for (kept_from, kept_to) in spans {
                if kept_from > from {
                    self.reverse_run(row + from, row + kept_from);
                }
                from = from.max(kept_to);
            }
            if from < right {
                self.reverse_run(row + from, row + right);
            }
        }
    }

    /// Reverses the pixels from `from` up to `to`, all of one row. Without a
    /// colour plane that is one subtraction each, done many at a time.
    fn reverse_run(&mut self, from: usize, to: usize) {
        if self.chroma.is_some() {
            for index in from..to {
                self.reverse_at(index);
            }
        } else if let Some(run) = self.pixels.get_mut(from..to) {
            for grey in run {
                *grey = u8::MAX - *grey;
            }
        }
    }

    /// Reverses one pixel of both planes.
    fn reverse_at(&mut self, index: usize) {
        let Some(grey) = self.pixels.get_mut(index) else {
            return;
        };
        *grey = u8::MAX - *grey;
        let Some(colour) = self
            .chroma
            .as_mut()
            .and_then(|chroma| chroma.get_mut(index * 3..index * 3 + 3))
        else {
            return;
        };
        let (high, low) = (
            colour.iter().copied().max().unwrap_or(0),
            colour.iter().copied().min().unwrap_or(0),
        );
        if high == low {
            colour.fill(u8::MAX - high);
            return;
        }
        // The lightness of a colour is the mean of its strongest and weakest
        // channel. Moving every channel by the same amount moves that mean
        // and leaves the differences between the channels, which are the hue
        // and its strength, where they were.
        let shift = i16::from(u8::MAX) - i16::from(high) - i16::from(low);
        for channel in colour.iter_mut() {
            *channel = u8::try_from((i16::from(*channel) + shift).clamp(0, 255)).unwrap_or(0);
        }
        *grey = luma([colour[0], colour[1], colour[2]]);
    }
}

fn to_index(value: i32) -> usize {
    usize::try_from(value).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tone;

    fn whole(surface: &Surface) -> Rect {
        Rect {
            x: 0,
            y: 0,
            width: i32::try_from(surface.width).unwrap(),
            height: i32::try_from(surface.height).unwrap(),
        }
    }

    #[test]
    fn a_reversed_page_is_paper_on_ink_and_reversing_it_again_gives_the_page_back() {
        let mut surface = Surface::new(8, 4);
        surface.pixels[3] = tone::INK;
        surface.pixels[9] = tone::MUTED;
        let before = surface.pixels.clone();

        let area = whole(&surface);
        surface.reverse(area, &[]);
        assert_eq!(surface.pixels[0], tone::INK);
        assert_eq!(surface.pixels[3], tone::PAPER);
        assert_eq!(surface.pixels[9], u8::MAX - tone::MUTED);

        surface.reverse(area, &[]);
        assert_eq!(surface.pixels, before);
    }

    #[test]
    fn what_was_kept_is_left_as_drawn_even_where_two_kept_things_overlap() {
        let mut surface = Surface::new(10, 10);
        let first = Rect {
            x: 2,
            y: 2,
            width: 4,
            height: 4,
        };
        let second = Rect {
            x: 4,
            y: 4,
            width: 4,
            height: 4,
        };
        let area = whole(&surface);
        surface.reverse(area, &[first, second]);

        for y in 0..10 {
            for x in 0..10 {
                let inside = |rect: Rect| {
                    x >= rect.x
                        && x < rect.x + rect.width
                        && y >= rect.y
                        && y < rect.y + rect.height
                };
                let expected = if inside(first) || inside(second) {
                    tone::PAPER
                } else {
                    tone::INK
                };
                let index = usize::try_from(y * 10 + x).unwrap();
                assert_eq!(surface.pixels[index], expected, "at {x},{y}");
            }
        }
    }

    #[test]
    fn a_menu_over_a_board_turns_whole_and_the_board_round_it_stays() {
        let mut surface = Surface::new(40, 40);
        let board = Rect {
            x: 0,
            y: 10,
            width: 40,
            height: 30,
        };
        let menu = Rect {
            x: 10,
            y: 4,
            width: 20,
            height: 24,
        };
        let area = whole(&surface);
        painted(Scheme::Dark, &mut surface, area, |_| {
            keep(board);
            cover(menu, 4);
        });
        let at = |x: usize, y: usize| surface.pixels[y * 40 + x];
        for y in 0..40 {
            assert_eq!(at(20, y), if y < 28 { tone::INK } else { tone::PAPER });
            assert_eq!(at(3, y), if y < 10 { tone::INK } else { tone::PAPER });
        }
        assert_eq!(at(10, 27), tone::PAPER, "outside the menu's round corner");
        assert_eq!(at(14, 27), tone::INK, "inside it");
    }

    #[test]
    fn a_picture_inside_a_menu_is_kept_even_though_the_menu_covers_the_page() {
        let mut surface = Surface::new(20, 20);
        let area = whole(&surface);
        let cover_art = Rect {
            x: 8,
            y: 8,
            width: 4,
            height: 4,
        };
        painted(Scheme::Dark, &mut surface, area, |_| {
            keep(area);
            cover(area, 0);
            keep(cover_art);
        });
        assert_eq!(surface.pixels[9 * 20 + 9], tone::PAPER);
        assert_eq!(surface.pixels[2 * 20 + 2], tone::INK);
    }

    #[test]
    fn nothing_outside_the_clip_is_touched() {
        let mut surface = Surface::new(6, 6);
        surface.reverse(
            Rect {
                x: 1,
                y: 1,
                width: 2,
                height: 2,
            },
            &[],
        );
        let turned: usize = surface
            .pixels
            .iter()
            .map(|&grey| usize::from(grey == tone::INK))
            .sum();
        assert_eq!(turned, 4);
    }

    #[test]
    fn every_grey_the_panel_can_show_reverses_to_another_it_can_show() {
        let mut surface = Surface::new(16, 1);
        for (step, pixel) in surface.pixels.iter_mut().enumerate() {
            *pixel = u8::try_from(step * 17).unwrap();
        }
        let area = whole(&surface);
        surface.reverse(area, &[]);
        assert!(surface.pixels.iter().all(|grey| grey % 17 == 0));
    }

    #[test]
    fn a_colour_keeps_its_hue_and_trades_its_lightness() {
        let mut surface = Surface::new(3, 1);
        // A pale red tint, a full red, and a grey that lives in the colour plane.
        surface.chroma = Some(vec![255, 204, 204, 255, 0, 0, 238, 238, 238]);
        surface.pixels = vec![luma([255, 204, 204]), luma([255, 0, 0]), 238];
        let area = whole(&surface);
        surface.reverse(area, &[]);

        let chroma = surface.chroma.clone().unwrap();
        assert_eq!(
            &chroma[0..3],
            &[51, 0, 0],
            "a tint becomes the deep shade of the same red"
        );
        assert_eq!(
            &chroma[3..6],
            &[255, 0, 0],
            "a full red stays red, not cyan"
        );
        assert_eq!(&chroma[6..9], &[17, 17, 17]);
        assert_eq!(surface.pixels[0], luma([51, 0, 0]));
        assert_eq!(surface.pixels[2], 17);
        assert!(chroma.iter().all(|channel| channel % 17 == 0));

        surface.reverse(area, &[]);
        assert_eq!(
            surface.chroma.unwrap(),
            vec![255, 204, 204, 255, 0, 0, 238, 238, 238]
        );
    }

    #[test]
    fn a_formula_is_ink_on_paper_and_a_photograph_or_a_whole_page_is_not() {
        let line = Rect {
            x: 0,
            y: 0,
            width: 200,
            height: 60,
        };
        let mut formula = vec![tone::PAPER; 200 * 60];
        for pixel in formula.iter_mut().step_by(12) {
            *pixel = tone::INK;
        }
        assert!(is_ink_drawing(pixels(&formula), line, 1448));

        let photograph = vec![120_u8; 200 * 60];
        assert!(!is_ink_drawing(pixels(&photograph), line, 1448));

        let page = Rect {
            x: 0,
            y: 0,
            width: 1000,
            height: 1300,
        };
        assert!(
            !is_ink_drawing(pixels(&formula), page, 1448),
            "a sparse page of a comic must not turn when the busy page after it would not"
        );
    }

    fn pixels(grey: &[u8]) -> PicturePixels<'_> {
        PicturePixels {
            width: 200,
            height: 60,
            grey,
            colour: None,
        }
    }

    /// What is reversed is every pixel in the clip that no kept rectangle
    /// covers, once each, however the rectangles overlap or stick out.
    #[test]
    fn a_row_reversed_in_runs_is_reversed_pixel_by_pixel() {
        let rect = |x, y, width, height| Rect {
            x,
            y,
            width,
            height,
        };
        let clip = rect(3, 2, 60, 30);
        let kept = [
            rect(20, 5, 10, 10),
            rect(25, 8, 12, 4),
            rect(22, 6, 2, 2),
            rect(-5, 4, 12, 3),
            rect(55, 20, 40, 40),
            rect(30, 25, 0, 5),
            rect(3, 28, 60, 1),
        ];
        for colour in [false, true] {
            let mut surface = Surface::new(70, 40);
            for (at, pixel) in surface.pixels.iter_mut().enumerate() {
                *pixel = at.wrapping_mul(37).to_le_bytes()[0];
            }
            surface.chroma = colour.then(|| {
                (0..70 * 40 * 3_usize)
                    .map(|at| at.wrapping_mul(91).to_le_bytes()[0])
                    .collect()
            });
            let mut one_by_one = surface.clone();
            for y in 0..40 {
                for x in 0..70 {
                    let inside = |rect: &Rect| {
                        x >= rect.x
                            && x < rect.x + rect.width
                            && y >= rect.y
                            && y < rect.y + rect.height
                    };
                    if inside(&clip) && !kept.iter().any(inside) {
                        one_by_one.reverse_at(to_index(y) * 70 + to_index(x));
                    }
                }
            }
            surface.reverse(clip, &kept);
            assert!(surface.pixels == one_by_one.pixels);
            assert!(surface.chroma == one_by_one.chroma);
        }
    }
}
