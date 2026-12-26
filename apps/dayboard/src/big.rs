//! Words drawn far larger than the interface sets them.
//!
//! The interface's largest type is a heading, which is right for a screen held
//! in the hand and much too small for one read from an armchair. These words
//! are drawn into grey pictures instead, in the same two faces the interface
//! uses, so the board and the settings behind it look like one thing.

use fontdue::{Font, FontSettings};

/// Distance between the feet of two lines, against the size of the type.
const LINE: f32 = 1.12;
/// How far below the top of its line a letter stands, against the size.
const RISE: f32 = 0.86;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Weight {
    Bold,
    Regular,
}

/// One line of words, the size it is set at and its weight.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub words: String,
    pub size: f32,
    pub weight: Weight,
}

/// Lines set one under another, with white kept over the first.
#[derive(Clone, Debug, PartialEq)]
pub struct Block {
    pub lines: Vec<Line>,
    pub above: f32,
}

impl Block {
    pub fn height(&self) -> f32 {
        let lines: f32 = self.lines.iter().map(|line| line_height(line.size)).sum();
        self.above + lines
    }
}

pub struct Faces {
    bold: Font,
    regular: Font,
    /// Greek, Cyrillic and the rarer Latin letters, which the other two lack.
    wide: Font,
}

impl Faces {
    /// Opens the faces built into the app.
    ///
    /// The outlines are read as they are needed, so opening them costs little
    /// memory. The error is only possible in a build with damaged fonts.
    pub fn open() -> Result<Self, &'static str> {
        let open = |data: &'static [u8]| {
            Font::from_static_lazy(
                data,
                FontSettings {
                    scale: 200.0,
                    ..FontSettings::default()
                },
            )
        };
        Ok(Self {
            bold: open(kobo_text::DISPLAY_FONT)?,
            regular: open(kobo_text::TEXT_FONT)?,
            wide: open(kobo_text::MONO_BOLD_FONT)?,
        })
    }

    fn face(&self, letter: char, weight: Weight) -> &Font {
        let wanted = match weight {
            Weight::Bold => &self.bold,
            Weight::Regular => &self.regular,
        };
        if !wanted.has_glyph(letter) && self.wide.has_glyph(letter) {
            &self.wide
        } else {
            wanted
        }
    }

    /// How wide `words` come out on one line.
    pub fn width(&self, words: &str, size: f32, weight: Weight) -> f32 {
        let mut total = 0.0;
        let mut before = None;
        for letter in words.chars() {
            let font = self.face(letter, weight);
            if let Some(before) = before {
                total += font.horizontal_kern(before, letter, size).unwrap_or(0.0);
            }
            total += font.metrics(letter, size).advance_width;
            before = Some(letter);
        }
        total
    }

    /// Breaks `words` into lines no wider than `room`.
    ///
    /// Lines past `most` are dropped and the last one kept ends in an ellipsis.
    /// The second answer says whether that happened, so a caller can try a
    /// smaller size first.
    pub fn wrap(
        &self,
        words: &str,
        size: f32,
        weight: Weight,
        room: f32,
        most: usize,
    ) -> (Vec<String>, bool) {
        let mut lines: Vec<String> = Vec::new();
        let mut line = String::new();
        for word in words.split_whitespace() {
            let longer = if line.is_empty() {
                word.to_owned()
            } else {
                format!("{line} {word}")
            };
            if self.width(&longer, size, weight) <= room {
                line = longer;
                continue;
            }
            if !line.is_empty() {
                lines.push(std::mem::take(&mut line));
            }
            // A word longer than a whole line is broken where it runs out.
            let mut rest = word.to_owned();
            while self.width(&rest, size, weight) > room && rest.chars().count() > 1 {
                let mut head: String = rest.clone();
                while head.chars().count() > 1 && self.width(&head, size, weight) > room {
                    head.pop();
                }
                rest = rest.split_off(head.len());
                lines.push(head);
            }
            line = rest;
        }
        if !line.is_empty() {
            lines.push(line);
        }
        let cut = lines.len() > most;
        lines.truncate(most);
        if cut {
            if let Some(last) = lines.last_mut() {
                while !last.is_empty() && self.width(&format!("{last}…"), size, weight) > room {
                    last.pop();
                }
                let kept = last.trim_end().len();
                last.truncate(kept);
                last.push('…');
            }
        }
        (lines, cut)
    }

    /// Draws blocks down a page of `width` by `height`, ranged left `margin`
    /// in from the edge. One grey byte for each pixel, black on white.
    pub fn page(&self, blocks: &[Block], (width, height): (u32, u32), margin: f32) -> Vec<u8> {
        let mut paper = Paper {
            width,
            height,
            grey: vec![255; width as usize * height as usize],
        };
        let mut top = 0.0;
        for block in blocks {
            top += block.above;
            for line in &block.lines {
                self.print(&mut paper, line, margin, top + line.size * RISE);
                top += line_height(line.size);
            }
        }
        paper.grey
    }

    fn print(&self, paper: &mut Paper, line: &Line, margin: f32, baseline: f32) {
        let mut x = margin;
        let mut before = None;
        for letter in line.words.chars() {
            let font = self.face(letter, line.weight);
            if let Some(before) = before {
                x += font
                    .horizontal_kern(before, letter, line.size)
                    .unwrap_or(0.0);
            }
            let (metrics, ink) = font.rasterize(letter, line.size);
            paper.stamp(
                &ink,
                metrics.width,
                pixel(x) + metrics.xmin,
                pixel(baseline) - metrics.ymin - i32::try_from(metrics.height).unwrap_or(0),
            );
            x += metrics.advance_width;
            before = Some(letter);
        }
    }
}

pub fn line_height(size: f32) -> f32 {
    size * LINE
}

struct Paper {
    width: u32,
    height: u32,
    grey: Vec<u8>,
}

impl Paper {
    /// Puts one letter on the page, leaving out any part that falls off it.
    fn stamp(&mut self, ink: &[u8], width: usize, left: i32, top: i32) {
        if width == 0 {
            return;
        }
        for (row, coverage) in ink.chunks(width).enumerate() {
            let Some(y) = i32::try_from(row)
                .ok()
                .and_then(|row| u32::try_from(top + row).ok())
                .filter(|y| *y < self.height)
            else {
                continue;
            };
            for (column, amount) in coverage.iter().enumerate() {
                let Some(x) = i32::try_from(column)
                    .ok()
                    .and_then(|column| u32::try_from(left + column).ok())
                    .filter(|x| *x < self.width)
                else {
                    continue;
                };
                let at = y as usize * self.width as usize + x as usize;
                // Two letters can share a pixel, and the darker one stays.
                self.grey[at] = self.grey[at].min(255 - amount);
            }
        }
    }
}

#[allow(clippy::cast_possible_truncation)]
fn pixel(at: f32) -> i32 {
    at.round() as i32
}
