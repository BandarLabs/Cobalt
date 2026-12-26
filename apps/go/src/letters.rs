//! Type for the pictures the app draws: the reading serif at any size.
//!
//! The runtime sets ordinary pages. What stands on the board, beside it and on
//! the first page is part of a picture, and has to be drawn into it.

use kobo_text::page_font_session::{PageFontSession, PageGlyph};
use std::collections::HashMap;
use std::rc::Rc;

/// Which cut of the typeface.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Cut {
    Text,
    Strong,
}

impl Cut {
    const fn is_bold(self) -> bool {
        matches!(self, Self::Strong)
    }
}

/// Where the words stand from the place they are given.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum From {
    Left,
    Middle,
    Right,
}

/// The typeface, with the letters already drawn. Drawing one takes longer than
/// anything else done with it, so it is done once.
pub struct Letters {
    faces: Option<PageFontSession>,
    drawn: HashMap<(char, u32, Cut), Option<Rc<PageGlyph>>>,
}

impl std::fmt::Debug for Letters {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("Letters").finish_non_exhaustive()
    }
}

/// Grey pixels, row by row.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Canvas {
    pub width: i32,
    pub height: i32,
    pub grey: Vec<u8>,
}

impl Canvas {
    #[must_use]
    pub fn new(width: i32, height: i32, tone: u8) -> Self {
        let (width, height) = (width.max(1), height.max(1));
        let size = usize::try_from(width * height).unwrap_or(1);
        Self {
            width,
            height,
            grey: vec![tone; size],
        }
    }

    /// The part of a row that is on the canvas, for writing to it whole.
    pub fn row(&mut self, y: i32, from: i32, to: i32) -> &mut [u8] {
        let (from, to) = (from.clamp(0, self.width), to.clamp(0, self.width));
        if y < 0 || y >= self.height || from >= to {
            return &mut [];
        }
        let start = usize::try_from(y * self.width).unwrap_or(0);
        let at = |x: i32| start + usize::try_from(x).unwrap_or(0);
        &mut self.grey[at(from)..at(to)]
    }

    pub fn fill(&mut self, x: i32, y: i32, width: i32, height: i32, tone: u8) {
        for row in y..y + height {
            self.row(row, x, x + width).fill(tone);
        }
    }

    /// Lays a tone over a pixel, `share` parts of 255 of it.
    pub fn lay(&mut self, x: i32, y: i32, tone: u8, share: u8) {
        if let [pixel] = self.row(y, x, x + 1) {
            *pixel = mixed(*pixel, tone, share);
        }
    }

    /// A filled circle with a soft edge. The middle and the radius are in
    /// tenths of a pixel.
    pub fn disc(&mut self, x: i32, y: i32, radius: i32, tone: u8) {
        let reach = radius / 10 + 2;
        let (left, top) = (x.div_euclid(10), y.div_euclid(10));
        #[allow(clippy::cast_precision_loss, reason = "a few hundred at most")]
        for row in top - reach..=top + reach {
            for column in left - reach..=left + reach {
                let (across, down) = ((column * 10 + 5 - x) as f32, (row * 10 + 5 - y) as f32);
                let share = (radius as f32 - across.hypot(down)) / 10.0 + 0.5;
                self.lay(column, row, tone, portion(share));
            }
        }
    }
}

/// A share from nought to one, as a byte.
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "clamped to what a byte holds"
)]
pub fn portion(share: f32) -> u8 {
    (share.clamp(0.0, 1.0) * 255.0) as u8
}

pub fn mixed(under: u8, tone: u8, share: u8) -> u8 {
    let (under, tone, share) = (u32::from(under), u32::from(tone), u32::from(share));
    u8::try_from((tone * share + under * (255 - share) + 127) / 255).unwrap_or(0xff)
}

impl Letters {
    #[must_use]
    pub fn new() -> Self {
        // The fonts are part of the program, so they can always be read; if
        // they could not, the pictures would come without their words.
        let faces =
            PageFontSession::from_bytes(kobo_text::SERIF_FONT, kobo_text::SERIF_HEADING_FONT).ok();
        Self {
            faces,
            drawn: HashMap::new(),
        }
    }

    fn letter(&mut self, letter: char, size: u32, cut: Cut) -> Option<Rc<PageGlyph>> {
        let bold = cut.is_bold();
        let faces = self.faces.as_ref()?;
        self.drawn
            .entry((letter, size, cut))
            .or_insert_with(|| faces.raster(letter, size, bold, false).map(Rc::new))
            .clone()
    }

    #[must_use]
    pub fn width(&self, text: &str, size: u32, cut: Cut) -> i32 {
        let bold = cut.is_bold();
        let Some(faces) = &self.faces else { return 0 };
        text.chars()
            .filter_map(|letter| faces.advance(letter, size, bold, false))
            .map(|advance| i32::try_from(advance).unwrap_or(0))
            .sum()
    }

    /// Writes with the feet of the letters on `y`.
    #[allow(clippy::too_many_arguments, reason = "all of it says where and how")]
    pub fn write(
        &mut self,
        canvas: &mut Canvas,
        text: &str,
        (x, y): (i32, i32),
        from: From,
        size: u32,
        cut: Cut,
        tone: u8,
    ) {
        let mut pen = match from {
            From::Left => x,
            From::Middle => x - self.width(text, size, cut) / 2,
            From::Right => x - self.width(text, size, cut),
        };
        for letter in text.chars() {
            let Some(glyph) = self.letter(letter, size, cut) else {
                continue;
            };
            let across = usize::try_from(glyph.width).unwrap_or(0);
            if across > 0 {
                for (row, inks) in (0..).zip(glyph.coverage.chunks(across)) {
                    for (column, &ink) in (0..).zip(inks) {
                        if ink > 0 {
                            canvas.lay(pen + glyph.left + column, y + glyph.top + row, tone, ink);
                        }
                    }
                }
            }
            pen += i32::try_from(glyph.advance).unwrap_or(0);
        }
    }

    /// Writes figures or capitals with their middle on `y`.
    pub fn centre(
        &mut self,
        canvas: &mut Canvas,
        text: &str,
        (x, y): (i32, i32),
        size: u32,
        cut: Cut,
        tone: u8,
    ) {
        // Capitals and figures stand about seven tenths of the size tall.
        let foot = y + i32::try_from(size * 34 / 100).unwrap_or(0);
        self.write(canvas, text, (x, foot), From::Middle, size, cut, tone);
    }

    /// Breaks words into lines no wider than `width`.
    #[must_use]
    pub fn lines(&self, text: &str, width: i32, size: u32, cut: Cut) -> Vec<String> {
        let mut lines: Vec<String> = Vec::new();
        for word in text.split_whitespace() {
            if let Some(line) = lines.last_mut() {
                let longer = format!("{line} {word}");
                if self.width(&longer, size, cut) <= width {
                    *line = longer;
                    continue;
                }
            }
            lines.push(word.to_owned());
        }
        lines
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_drawn_past_the_edge_of_a_canvas_reaches_it() {
        let mut canvas = Canvas::new(20, 10, 0xff);
        canvas.fill(-5, -5, 100, 6, 0);
        assert_eq!(canvas.grey[..20], [0; 20]);
        assert_eq!(canvas.grey[20..], [0xff; 180]);
        canvas.disc(-40, -40, 30, 0);
        canvas.lay(20, 3, 0, 255);
        canvas.lay(-1, 3, 0, 255);
        assert_eq!(canvas.grey[20..], [0xff; 180]);
    }

    #[test]
    fn words_are_as_wide_as_they_are_measured_and_break_between_words() {
        let mut letters = Letters::new();
        let wide = letters.width("Handicap", 40, Cut::Strong);
        assert!(wide > 100);
        let mut canvas = Canvas::new(wide + 40, 60, 0xff);
        letters.write(
            &mut canvas,
            "Handicap",
            (20, 45),
            From::Left,
            40,
            Cut::Strong,
            0,
        );
        let inked = canvas.grey.iter().filter(|&&grey| grey < 0x80).count();
        assert!(inked > 500, "{inked}");
        let lines = letters.lines("one two three four", wide, 40, Cut::Strong);
        assert!(lines.len() > 1);
        assert_eq!(lines.join(" "), "one two three four");
    }
}
