//! Typefaces, and the letters already drawn with them.

use crate::Sheet;
use fontdue::{Font, FontSettings};
use std::collections::HashMap;
use std::rc::Rc;

/// The most drawn letters kept, in bytes. A page of Japanese has two hundred
/// different characters of about two kilobytes, so this holds the pages on
/// either side of the one being read and is still a small part of what an
/// application may use.
const HELD: usize = 3 * 1024 * 1024;

struct Drawn {
    left: i32,
    /// From the baseline up to the top row.
    top: i32,
    width: i32,
    height: i32,
    coverage: Vec<u8>,
}

/// Where a character is: which typeface, and which glyph of it.
#[derive(Clone, Copy)]
struct Found {
    font: usize,
    glyph: u16,
    /// The advance at a size of one pixel.
    advance: f32,
}

/// Typefaces in the order they are asked for a letter.
pub struct Faces {
    fonts: Vec<Font>,
    found: HashMap<char, Found>,
    drawn: HashMap<(usize, u16, i32), Rc<Drawn>>,
    held: usize,
}

impl Faces {
    /// Opens the typefaces. `None` if one of them cannot be read, which for
    /// a typeface built into an application is a fault in the application.
    #[must_use]
    pub fn new(files: &[&'static [u8]]) -> Option<Self> {
        let fonts = files
            .iter()
            .map(|bytes| Font::from_static_lazy(bytes, FontSettings::default()).ok())
            .collect::<Option<Vec<_>>>()?;
        (!fonts.is_empty()).then(|| Self {
            fonts,
            found: HashMap::new(),
            drawn: HashMap::new(),
            held: 0,
        })
    }

    /// Whether any of the typefaces has this character.
    #[must_use]
    pub fn holds(&self, character: char) -> bool {
        self.fonts
            .iter()
            .any(|font| font.lookup_glyph_index(character) != 0)
    }

    fn find(&mut self, character: char) -> Found {
        // A typeface that lacks one of the many spaces would show a box.
        let character = if character.is_whitespace() && !self.holds(character) {
            ' '
        } else {
            character
        };
        if let Some(found) = self.found.get(&character) {
            return *found;
        }
        let font = self
            .fonts
            .iter()
            .position(|font| font.lookup_glyph_index(character) != 0)
            .unwrap_or(0);
        let glyph = self.fonts[font].lookup_glyph_index(character);
        let found = Found {
            font,
            glyph,
            advance: self.fonts[font].metrics_indexed(glyph, 100.0).advance_width / 100.0,
        };
        self.found.insert(character, found);
        found
    }

    /// How far one character moves the pen.
    pub fn advance(&mut self, character: char, size: i32) -> f32 {
        self.find(character).advance * as_f32(size)
    }

    /// The width of a run of text on one line.
    pub fn width(&mut self, text: &str, size: i32) -> f32 {
        text.chars()
            .map(|character| self.advance(character, size))
            .sum()
    }

    /// The size at which a run of text fits on one line of `room` pixels: the
    /// one asked for, or less for a run that is too long, down to half of it.
    pub fn fitting(&mut self, text: &str, size: i32, room: f32) -> i32 {
        let wanted = self.width(text, size);
        if wanted <= room {
            return size;
        }
        // The next whole pixel down, so that rounding never leaves it over.
        let less = (as_f32(size) * room.max(0.0) / wanted).floor();
        round(less).clamp(size / 2, size)
    }

    fn draw(&mut self, character: char, size: i32) -> Rc<Drawn> {
        let found = self.find(character);
        let key = (found.font, found.glyph, size);
        if let Some(drawn) = self.drawn.get(&key) {
            return Rc::clone(drawn);
        }
        let (metrics, coverage) =
            self.fonts[found.font].rasterize_indexed(found.glyph, as_f32(size));
        let height = i32::try_from(metrics.height).unwrap_or(0);
        let drawn = Rc::new(Drawn {
            left: metrics.xmin,
            top: metrics.ymin + height,
            width: i32::try_from(metrics.width).unwrap_or(0),
            height,
            coverage,
        });
        // Emptied rather than trimmed: the letters of the page being drawn
        // are drawn again at once, which costs one page and no bookkeeping.
        if self.held > HELD {
            self.drawn.clear();
            self.held = 0;
        }
        self.held += drawn.coverage.len();
        self.drawn.insert(key, Rc::clone(&drawn));
        drawn
    }

    /// Draws one character with its left edge at `x` on `baseline`.
    pub fn letter(&mut self, sheet: &mut Sheet, character: char, x: i32, baseline: i32, size: i32) {
        let drawn = self.draw(character, size);
        for row in 0..drawn.height {
            for column in 0..drawn.width {
                let at = usize::try_from(row * drawn.width + column).unwrap_or(0);
                let coverage = drawn.coverage[at];
                if coverage > 0 {
                    sheet.ink(
                        x + drawn.left + column,
                        baseline - drawn.top + row,
                        coverage,
                    );
                }
            }
        }
    }

    /// Draws one character turned a quarter to the right, for the Latin words
    /// in a column that runs down the page. `y` is where the pen is on its way
    /// down and `baseline` is the upright line the letters stand on.
    pub fn letter_turned(
        &mut self,
        sheet: &mut Sheet,
        character: char,
        baseline: i32,
        y: i32,
        size: i32,
    ) {
        let drawn = self.draw(character, size);
        for row in 0..drawn.height {
            for column in 0..drawn.width {
                let at = usize::try_from(row * drawn.width + column).unwrap_or(0);
                let coverage = drawn.coverage[at];
                if coverage > 0 {
                    sheet.ink(
                        baseline + drawn.top - row - 1,
                        y + drawn.left + column,
                        coverage,
                    );
                }
            }
        }
    }

    /// Draws a run of text and returns where the pen stopped.
    pub fn text(&mut self, sheet: &mut Sheet, text: &str, x: f32, baseline: i32, size: i32) -> f32 {
        let mut pen = x;
        for character in text.chars() {
            self.letter(sheet, character, round(pen), baseline, size);
            pen += self.advance(character, size);
        }
        pen
    }

    /// Breaks text into lines at spaces, for the meanings in an entry. A word
    /// wider than the line stands on one of its own and runs past it: the
    /// dictionary has none, and a cut word would be a wrong word.
    pub fn wrapped<'a>(
        &mut self,
        text: &'a str,
        size: i32,
        first: f32,
        width: f32,
    ) -> Vec<&'a str> {
        let mut lines = Vec::new();
        let (mut start, mut end) = (0, 0);
        let mut room = width - first;
        for word in text.split_inclusive(' ') {
            let next = end + word.len();
            if self.width(text[start..next].trim_end(), size) > room && end > start {
                lines.push(text[start..end].trim_end());
                start = end;
                room = width;
            }
            end = next;
        }
        if start < text.len() {
            lines.push(text[start..].trim_end());
        }
        lines
    }
}

/// Sizes and places are small whole numbers of pixels, which an `f32` holds
/// exactly.
#[allow(clippy::cast_precision_loss)]
pub(crate) const fn as_f32(value: i32) -> f32 {
    value as f32
}

#[allow(clippy::cast_possible_truncation)]
pub(crate) fn round(value: f32) -> i32 {
    value.round() as i32
}

#[cfg(test)]
mod tests {
    use super::*;

    fn faces() -> Faces {
        Faces::new(&[kobo_text::SERIF_FONT, kobo_text::HAN_FONT]).expect("bundled faces")
    }

    #[test]
    fn a_letter_the_first_face_lacks_comes_from_the_next() {
        let mut faces = faces();
        assert!(faces.holds('a') && faces.holds('狐') && !faces.holds('\u{10ffff}'));
        let mut sheet = Sheet::new(60, 60);
        faces.letter(&mut sheet, '狐', 5, 48, 40);
        assert!(sheet.bare() < 90, "nothing was drawn");
        assert!((faces.advance('狐', 40) - 40.0).abs() < 0.5);
    }

    #[test]
    fn meanings_break_at_spaces_and_lose_no_word() {
        let mut faces = faces();
        let text = "to leave; to exit; to go out; to come out; to get out";
        let lines = faces.wrapped(text, 30, 60.0, 300.0);
        assert!(lines.len() > 1);
        assert_eq!(lines.join(" "), text);
        assert!(faces.width(lines[0], 30) <= 240.0);
        for line in &lines[1..] {
            assert!(faces.width(line, 30) <= 300.0);
        }
    }

    #[test]
    fn a_turned_letter_covers_as_much_paper_as_an_upright_one() {
        let mut faces = faces();
        let (mut upright, mut turned) = (Sheet::new(80, 80), Sheet::new(80, 80));
        faces.letter(&mut upright, 'R', 20, 50, 40);
        faces.letter_turned(&mut turned, 'R', 20, 20, 40);
        let ink = |sheet: &Sheet| {
            sheet
                .grey
                .iter()
                .map(|grey| 255 - u64::from(*grey))
                .sum::<u64>()
        };
        assert!(ink(&upright) > 0);
        assert_eq!(ink(&upright), ink(&turned));
    }
}
