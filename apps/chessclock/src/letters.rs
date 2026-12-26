//! Names and notes, set larger than the interface sets words.

#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    reason = "a letter is a few hundred pixels across at the most"
)]

use crate::ink::{Canvas, Frame, Point};
use fontdue::{Font, FontSettings};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Style {
    Heavy,
    Slanted,
}

/// Where a line of words is measured from.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Anchor {
    Left,
    Middle,
    Right,
}

pub struct Letters {
    heavy: Font,
    slanted: Font,
    /// Greek, Cyrillic and the rarer Latin letters, which the other two lack.
    wide: Font,
}

impl Letters {
    /// Opens the faces every reader has. The error is only possible in a
    /// build with damaged fonts.
    pub fn open() -> Result<Self, &'static str> {
        let open = |data: &'static [u8]| {
            Font::from_static_lazy(
                data,
                FontSettings {
                    scale: 80.0,
                    ..FontSettings::default()
                },
            )
        };
        Ok(Self {
            heavy: open(kobo_text::SERIF_HEADING_FONT)?,
            slanted: open(kobo_text::SERIF_ITALIC_FONT)?,
            wide: open(kobo_text::MONO_BOLD_FONT)?,
        })
    }

    fn face(&self, letter: char, style: Style) -> &Font {
        let wanted = match style {
            Style::Heavy => &self.heavy,
            Style::Slanted => &self.slanted,
        };
        if !wanted.has_glyph(letter) && self.wide.has_glyph(letter) {
            &self.wide
        } else {
            wanted
        }
    }

    pub fn width(&self, words: &str, size: f32, style: Style) -> f32 {
        let mut total = 0.0;
        let mut before = None;
        for letter in words.chars() {
            let font = self.face(letter, style);
            if let Some(before) = before {
                total += font.horizontal_kern(before, letter, size).unwrap_or(0.0);
            }
            total += font.metrics(letter, size).advance_width;
            before = Some(letter);
        }
        total
    }

    /// `words`, or as much of them as `room` holds with an ellipsis.
    fn cut(&self, words: &str, size: f32, style: Style, room: f32) -> String {
        if self.width(words, size, style) <= room {
            return words.to_owned();
        }
        let mut kept: String = words.to_owned();
        while kept.pop().is_some() {
            let shown = format!("{}\u{2026}", kept.trim_end());
            if self.width(&shown, size, style) <= room {
                return shown;
            }
        }
        String::new()
    }

    /// Sets one line with its foot at `y`, shortened to fit `room`. Answers
    /// how wide it came out.
    #[allow(clippy::too_many_arguments, reason = "a place, a size and a tone")]
    pub fn set(
        &self,
        canvas: &mut Canvas,
        frame: &Frame,
        words: &str,
        (size, style): (f32, Style),
        anchor: Anchor,
        (x, y): Point,
        room: f32,
        tone: u8,
    ) -> f32 {
        let words = self.cut(words, size, style, room);
        let width = self.width(&words, size, style);
        let mut x = match anchor {
            Anchor::Left => x,
            Anchor::Middle => x - width / 2.0,
            Anchor::Right => x - width,
        };
        let mut before = None;
        for letter in words.chars() {
            let font = self.face(letter, style);
            if let Some(before) = before {
                x += font.horizontal_kern(before, letter, size).unwrap_or(0.0);
            }
            let (metrics, coverage) = font.rasterize(letter, size);
            canvas.stamp(
                frame,
                (
                    x.round() as i32 + metrics.xmin,
                    y.round() as i32 - metrics.ymin - metrics.height as i32,
                ),
                metrics.width,
                &coverage,
                tone,
            );
            x += metrics.advance_width;
            before = Some(letter);
        }
        width
    }
}
