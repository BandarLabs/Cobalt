//! Words and figures set into a drawing, in the reader's own faces.
//!
//! The runtime sets the text round a board. What is printed on the board
//! itself has to be drawn with it, at a size that is a share of a square
//! rather than one of the interface's sizes.
//!
//! The board puzzles share this file word for word. None of them uses all of
//! it.
#![allow(
    dead_code,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_precision_loss
)]
use super::canvas::Canvas;
use fontdue::{Font, FontSettings};
use std::collections::BTreeMap;
use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Face {
    /// The interface's face, for labels.
    Plain,
    /// The same, heavy.
    Bold,
    /// The face books are set in, for the figures a board is about.
    Book,
}

/// Read once however often a board is drawn. The outlines are taken from the
/// program itself as they are wanted, because most of the letters never are.
fn font(face: Face) -> Option<&'static Font> {
    static FONTS: OnceLock<[Option<Font>; 3]> = OnceLock::new();
    FONTS
        .get_or_init(|| {
            [
                kobo_text::TEXT_FONT,
                kobo_text::DISPLAY_FONT,
                kobo_text::SERIF_FONT,
            ]
            .map(|bytes| Font::from_static_lazy(bytes, FontSettings::default()).ok())
        })
        .get(face as usize)?
        .as_ref()
}

/// One letter's ink, and where it stands beside its neighbours.
struct Shape {
    width: i32,
    /// From the pen to the first column of ink.
    bearing: i32,
    /// From the baseline up to the first line of ink.
    rise: i32,
    advance: f32,
    ink: Vec<u8>,
}

/// Which side of the point it is given a run of text stands on.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Stand {
    Left,
    Middle,
    Right,
}

/// The letters already drawn, kept because a board of notes sets the same nine
/// figures several hundred times.
#[derive(Default)]
pub struct Lettering {
    shapes: BTreeMap<(Face, i32, char), Shape>,
    sizes: BTreeMap<(Face, i32), f32>,
}

impl Lettering {
    /// The size whose capitals are `cap` pixels tall.
    fn size(&mut self, face: Face, cap: i32) -> f32 {
        *self.sizes.entry((face, cap)).or_insert_with(|| {
            let tall = font(face).map_or(1000, |font| font.metrics('H', 1000.0).height.max(1));
            cap as f32 * 1000.0 / tall as f32
        })
    }

    fn shape(&mut self, face: Face, cap: i32, letter: char) -> Option<&Shape> {
        let size = self.size(face, cap);
        let font = font(face)?;
        Some(self.shapes.entry((face, cap, letter)).or_insert_with(|| {
            let (metrics, ink) = font.rasterize(letter, size);
            Shape {
                width: metrics.width as i32,
                bearing: metrics.xmin,
                rise: metrics.ymin + metrics.height as i32,
                advance: metrics.advance_width,
                ink,
            }
        }))
    }

    /// How wide a run of text is with its capitals `cap` pixels tall.
    pub fn width(&mut self, face: Face, cap: i32, text: &str) -> i32 {
        text.chars()
            .filter_map(|letter| Some(self.shape(face, cap, letter)?.advance))
            .sum::<f32>()
            .round() as i32
    }

    /// Sets a run of text standing on the baseline at `y`.
    pub fn set(
        &mut self,
        canvas: &mut Canvas,
        (face, cap): (Face, i32),
        text: &str,
        (x, y, stand): (i32, i32, Stand),
        tone: u8,
    ) {
        let width = self.width(face, cap, text);
        let mut pen = match stand {
            Stand::Left => x,
            Stand::Middle => x - width / 2,
            Stand::Right => x - width,
        } as f32;
        for letter in text.chars() {
            let Some(shape) = self.shape(face, cap, letter) else {
                continue;
            };
            let left = pen.round() as i32 + shape.bearing;
            for (place, &cover) in shape.ink.iter().enumerate() {
                let place = place as i32;
                let (across, down) = (place % shape.width, place / shape.width);
                canvas.ink(left + across, y - shape.rise + down, tone, cover);
            }
            pen += shape.advance;
        }
    }

    /// Sets one figure with its ink, rather than its advance, in the middle,
    /// which is what makes a 1 stand straight under an 8.
    pub fn figure(
        &mut self,
        canvas: &mut Canvas,
        (face, cap): (Face, i32),
        figure: char,
        (x, y): (i32, i32),
        tone: u8,
    ) {
        let Some(shape) = self.shape(face, cap, figure) else {
            return;
        };
        let (width, bearing) = (shape.width, shape.bearing);
        let pen = x - width / 2 - bearing;
        self.set(
            canvas,
            (face, cap),
            &figure.to_string(),
            (pen, y, Stand::Left),
            tone,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::killer::canvas::{INK, PAPER};

    #[test]
    fn a_capital_stands_on_its_baseline_as_tall_as_it_was_asked_to_be() {
        for face in [Face::Plain, Face::Bold, Face::Book] {
            let mut canvas = Canvas::new(80, 80);
            Lettering::default().set(&mut canvas, (face, 40), "H", (10, 60, Stand::Left), INK);
            let inked = |row: i32| (0..80).any(|x| canvas.at(x, row) < 128);
            assert!(inked(58) && inked(22), "{face:?}");
            assert!(!inked(62) && !inked(17), "{face:?}");
        }
    }

    #[test]
    fn a_figure_is_set_by_its_ink_and_a_run_by_its_side() {
        let columns = |draw: &dyn Fn(&mut Lettering, &mut Canvas)| {
            let mut canvas = Canvas::new(200, 60);
            draw(&mut Lettering::default(), &mut canvas);
            let inked: Vec<i32> = (0..200)
                .filter(|&x| (0..60).any(|y| canvas.at(x, y) < 128))
                .collect();
            (inked[0], inked[inked.len() - 1])
        };
        let (left, right) = columns(&|letters, canvas| {
            letters.figure(canvas, (Face::Book, 30), '1', (100, 50), INK);
        });
        assert!((left + right - 200).abs() <= 3, "{left} to {right}");
        let (_, right) = columns(&|letters, canvas| {
            let at = (150, 50, Stand::Right);
            letters.set(canvas, (Face::Plain, 20), "44 left", at, INK);
        });
        assert!((140..=151).contains(&right), "{right}");
        let mut canvas = Canvas::new(5, 5);
        Lettering::default().figure(&mut canvas, (Face::Bold, 40), '8', (0, 0), INK);
        assert_eq!(canvas.at(4, 4), PAPER);
    }
}
