//! Ink on paper: a grey picture, a pen, and the reader's own faces.
//!
//! The letter games set their pages themselves, because a honeycomb, a strip
//! of letter squares or a ring round a slanting word is nothing the runtime
//! has a control for. They share this file, each in its own folder, so that
//! a line and a letter look the same in all of them.

// Distances are worked out in small numbers, a panel's pixels at most, and
// turned into a pixel's grey by rounding.
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss
)]
// No one game draws with all of it.
#![allow(dead_code)]

use fontdue::{Font, FontSettings};
use std::collections::BTreeMap;
use std::sync::OnceLock;

pub const INK: u8 = 0;
pub const PAPER: u8 = 255;
/// Words that are there to be read once and then looked past. Dark enough to
/// read in poor light.
pub const QUIET: u8 = 85;
/// The thin lines a page is ruled with.
pub const HAIR: u8 = 150;

/// A rectangle in the picture.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Place {
    pub left: i32,
    pub top: i32,
    pub width: i32,
    pub height: i32,
}

impl Place {
    pub const fn new(left: i32, top: i32, width: i32, height: i32) -> Self {
        Self {
            left,
            top,
            width,
            height,
        }
    }

    pub const fn right(self) -> i32 {
        self.left + self.width
    }

    pub const fn foot(self) -> i32 {
        self.top + self.height
    }

    pub const fn within(self, inset: i32) -> Self {
        Self {
            left: self.left + inset,
            top: self.top + inset,
            width: self.width - inset * 2,
            height: self.height - inset * 2,
        }
    }
}

/// A grey picture under construction.
pub struct Canvas {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<u8>,
}

impl Canvas {
    pub fn new(width: i32, height: i32) -> Self {
        let width = usize::try_from(width).unwrap_or(0);
        let height = usize::try_from(height).unwrap_or(0);
        Self {
            width,
            height,
            pixels: vec![PAPER; width * height],
        }
    }

    /// Lays `ink` over what is there, in proportion to `cover`.
    pub fn blend(&mut self, x: i32, y: i32, ink: u8, cover: u8) {
        let (Ok(x), Ok(y)) = (usize::try_from(x), usize::try_from(y)) else {
            return;
        };
        if cover == 0 || x >= self.width || y >= self.height {
            return;
        }
        let pixel = &mut self.pixels[y * self.width + x];
        let mixed =
            u32::from(*pixel) * u32::from(255 - cover) + u32::from(ink) * u32::from(cover) + 127;
        *pixel = (mixed / 255) as u8;
    }

    /// [`Self::blend`], with how much of the pixel is covered as a part of one.
    pub fn touch(&mut self, x: i32, y: i32, ink: u8, part: f32) {
        self.blend(x, y, ink, (part.clamp(0.0, 1.0) * 255.0) as u8);
    }

    pub fn bar(&mut self, place: Place, ink: u8) {
        let left = place.left.clamp(0, self.width as i32) as usize;
        let right = place.right().clamp(0, self.width as i32) as usize;
        for y in place.top.max(0)..place.foot().min(self.height as i32) {
            let row = y as usize * self.width;
            self.pixels[row + left..row + right.max(left)].fill(ink);
        }
    }

    /// The four sides of a rectangle, drawn inside it.
    pub fn frame(&mut self, place: Place, pen: i32, ink: u8) {
        let Place {
            left,
            top,
            width,
            height,
        } = place;
        self.bar(Place::new(left, top, width, pen), ink);
        self.bar(Place::new(left, place.foot() - pen, width, pen), ink);
        self.bar(Place::new(left, top, pen, height), ink);
        self.bar(Place::new(place.right() - pen, top, pen, height), ink);
    }

    /// A rectangle with its corners rounded, filled with one grey and edged
    /// with another.
    pub fn block(&mut self, place: Place, radius: i32, pen: i32, edge: u8, fill: u8) {
        let corner = radius as f32;
        for y in place.top..place.foot() {
            for x in place.left..place.right() {
                let from_side = (x - place.left).min(place.right() - 1 - x);
                let from_end = (y - place.top).min(place.foot() - 1 - y);
                // How far inside the edge this pixel's middle is.
                let deep = if from_side < radius && from_end < radius {
                    corner - (corner - from_side as f32 - 0.5).hypot(corner - from_end as f32 - 0.5)
                } else {
                    from_side.min(from_end) as f32 + 0.5
                };
                self.touch(x, y, edge, deep + 0.5);
                self.touch(x, y, fill, deep - pen as f32 + 0.5);
            }
        }
    }

    /// A pen line round everything within `radius` of the line from one point
    /// to another, or the whole of it filled where `pen` is zero. The pen has a
    /// broad nib held at a slant, so the line swells and thins as it turns.
    pub fn capsule(&mut self, from: (f32, f32), to: (f32, f32), radius: f32, pen: f32, ink: u8) {
        let (across, down) = (to.0 - from.0, to.1 - from.1);
        let length = across.hypot(down);
        let (east, south) = if length > 0.0 {
            (across / length, down / length)
        } else {
            (1.0, 0.0)
        };
        let reach = radius + pen + 1.0;
        let top = (from.1.min(to.1) - reach).floor() as i32;
        let bottom = (from.1.max(to.1) + reach).ceil() as i32;
        for y in top..=bottom {
            let height = y as f32 + 0.5 - from.1;
            // Only the stretch of this line of pixels the shape can touch, or
            // a long slanting word would visit half the page.
            let (left, right) = if south.abs() < 0.01 {
                (from.0.min(to.0) - reach, from.0.max(to.0) + reach)
            } else {
                let near = |end: f32| ((height + end) / south).clamp(0.0, length) * east;
                let (one, other) = (near(-reach), near(reach));
                (
                    from.0 + one.min(other) - reach,
                    from.0 + one.max(other) + reach,
                )
            };
            for x in left.floor() as i32..=right.ceil() as i32 {
                let width = x as f32 + 0.5 - from.0;
                let along = (width * east + height * south).clamp(0.0, length);
                let distance = (width - along * east).hypot(height - along * south);
                let edge = if pen > 0.0 {
                    let (out, up) = (width - along * east, height - along * south);
                    let slant = (out * 0.5 + up * 0.866).abs() / distance.max(1.0);
                    pen * (0.37 + slant * 0.24) - (distance - radius).abs()
                } else {
                    radius - distance
                };
                self.touch(x, y, ink, edge + 0.5);
            }
        }
    }

    /// A straight stroke with round ends.
    pub fn stroke(&mut self, from: (f32, f32), to: (f32, f32), pen: f32, ink: u8) {
        self.capsule(from, to, pen / 2.0, 0.0, ink);
    }
}

/// The faces the reader's own pages are set in.
#[derive(Clone, Copy)]
pub enum Style {
    Plain,
    Heavy,
    Book,
    BookHeavy,
    BookItalic,
}

/// Read once each, and only when something is set in it.
fn face(style: Style) -> Option<&'static Font> {
    static FACES: [OnceLock<Option<Font>>; 5] = [const { OnceLock::new() }; 5];
    let bytes = match style {
        Style::Plain => kobo_text::TEXT_FONT,
        Style::Heavy => kobo_text::DISPLAY_FONT,
        Style::Book => kobo_text::SERIF_FONT,
        Style::BookHeavy => kobo_text::SERIF_HEADING_FONT,
        Style::BookItalic => kobo_text::SERIF_ITALIC_FONT,
    };
    FACES[style as usize]
        .get_or_init(|| Font::from_bytes(bytes, FontSettings::default()).ok())
        .as_ref()
}

/// One letter's ink, and where it stands beside its neighbours.
struct Shape {
    width: i32,
    /// From the pen to the first column of ink.
    bearing: i32,
    /// From the top of the capitals down to the first line of ink, which is
    /// below zero for a letter that rises over them.
    drop: i32,
    advance: f32,
    ink: Vec<u8>,
}

/// The letters of one face and size, drawn once each however often they are
/// used. Everything is placed by the top of its capitals.
pub struct Type {
    font: Option<&'static Font>,
    size: f32,
    /// How tall a capital is, in pixels.
    pub capital: i32,
    shapes: BTreeMap<char, Shape>,
}

impl Type {
    pub fn new(style: Style, capital: i32) -> Self {
        let capital = capital.max(6);
        let font = face(style);
        // H stands on the baseline and reaches the height of the capitals, so
        // how tall it is at one size gives the size to ask for.
        let tall = font.map_or(1.0, |font| font.metrics('H', 1000.0).height.max(1) as f32);
        Self {
            font,
            size: capital as f32 * 1000.0 / tall,
            capital,
            shapes: BTreeMap::new(),
        }
    }

    /// The largest size up to `most` at which `text` is no wider than `room`.
    pub fn fitted(style: Style, most: i32, text: &str, room: i32) -> Self {
        let mut letters = Self::new(style, most);
        while letters.capital > 8 && letters.width(text) > room {
            let next = (letters.capital * room / letters.width(text).max(1)).max(8);
            letters = Self::new(style, next.min(letters.capital - 1));
        }
        letters
    }

    fn shape(&mut self, letter: char) -> Option<&Shape> {
        let font = self.font?;
        let (size, capital) = (self.size, self.capital);
        Some(self.shapes.entry(letter).or_insert_with(|| {
            let (metrics, ink) = font.rasterize(letter, size);
            Shape {
                width: metrics.width as i32,
                bearing: metrics.xmin,
                drop: capital - metrics.ymin - metrics.height as i32,
                advance: metrics.advance_width,
                ink,
            }
        }))
    }

    /// The width of a run of text, which needs no ink to work out.
    pub fn width(&self, text: &str) -> i32 {
        let Some(font) = self.font else { return 0 };
        text.chars()
            .map(|letter| font.metrics(letter, self.size).advance_width)
            .sum::<f32>()
            .ceil() as i32
    }

    fn stamp(canvas: &mut Canvas, shape: &Shape, left: i32, top: i32, ink: u8) {
        for (index, cover) in shape.ink.iter().enumerate() {
            let index = index as i32;
            canvas.blend(
                left + index % shape.width,
                top + shape.drop + index / shape.width,
                ink,
                *cover,
            );
        }
    }

    /// One letter with its ink in the middle of a place, by its capitals.
    pub fn centred(&mut self, canvas: &mut Canvas, letter: char, place: Place, ink: u8) {
        let top = place.top + (place.height - self.capital) / 2;
        if let Some(shape) = self.shape(letter) {
            let left = place.left + (place.width - shape.width) / 2;
            Self::stamp(canvas, shape, left, top, ink);
        }
    }

    pub fn write(&mut self, canvas: &mut Canvas, text: &str, left: i32, top: i32, ink: u8) {
        let mut pen = left as f32;
        for letter in text.chars() {
            if let Some(shape) = self.shape(letter) {
                let left = pen.round() as i32 + shape.bearing;
                Self::stamp(canvas, shape, left, top, ink);
                pen += shape.advance;
            }
        }
    }

    /// Text that ends at `right`.
    pub fn write_to(&mut self, canvas: &mut Canvas, text: &str, right: i32, top: i32, ink: u8) {
        let left = right - self.width(text);
        self.write(canvas, text, left, top, ink);
    }

    /// Text in the middle of a width.
    pub fn write_mid(
        &mut self,
        canvas: &mut Canvas,
        text: &str,
        (left, width): (i32, i32),
        top: i32,
        ink: u8,
    ) {
        let left = left + (width - self.width(text)) / 2;
        self.write(canvas, text, left, top, ink);
    }

    /// Breaks text between words into lines that fit a width. A word wider
    /// than that keeps a line to itself.
    pub fn wrapped(&self, text: &str, width: i32) -> Vec<String> {
        let space = self.width(" ");
        let mut lines: Vec<String> = Vec::new();
        let mut used = 0;
        for word in text.split(' ') {
            let long = self.width(word);
            match lines.last_mut() {
                Some(line) if used + space + long <= width => {
                    line.push(' ');
                    line.push_str(word);
                    used += space + long;
                }
                _ => {
                    lines.push(word.to_owned());
                    used = long;
                }
            }
        }
        lines
    }

    /// Text cut at a word with three points, where it is wider than a width.
    pub fn clipped(&self, text: &str, width: i32) -> String {
        if self.width(text) <= width {
            return text.to_owned();
        }
        let mut kept = text;
        while let Some((before, _)) = kept.rsplit_once(' ') {
            kept = before.trim_end_matches([',', ';', ':', '.', '-']);
            let cut = format!("{kept}\u{2026}");
            if self.width(&cut) <= width {
                return cut;
            }
        }
        text.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_letter_is_drawn_where_it_is_put_and_nothing_leaves_the_page() {
        let mut canvas = Canvas::new(100, 60);
        let mut letters = Type::new(Style::BookHeavy, 30);
        letters.centred(&mut canvas, 'H', Place::new(0, 0, 100, 60), INK);
        let inked: Vec<usize> = (0..canvas.pixels.len())
            .filter(|at| canvas.pixels[*at] < 128)
            .collect();
        let rows = (inked[0] / 100, inked[inked.len() - 1] / 100);
        assert!((14..=16).contains(&rows.0), "{rows:?}");
        assert!((43..=46).contains(&rows.1), "{rows:?}");
        letters.write(&mut canvas, "wide", 80, 50, INK);
        canvas.stroke((-20.0, -20.0), (300.0, 200.0), 4.0, INK);
        canvas.block(Place::new(-5, 40, 400, 90), 8, 2, INK, PAPER);
        canvas.bar(Place::new(90, -4, 40, 400), INK);
        assert_eq!(canvas.pixels.len(), 6000);
    }

    #[test]
    fn text_too_wide_is_set_smaller_or_cut_at_a_word() {
        let text = "Pride and Prejudice";
        let letters = Type::fitted(Style::Book, 60, text, 200);
        assert!(letters.width(text) <= 200 && letters.capital < 60);
        let letters = Type::new(Style::Book, 24);
        let cut = letters.clipped(text, letters.width(text) - 1);
        assert_eq!(cut, "Pride and\u{2026}");
        assert_eq!(letters.clipped(text, 2000), text);
        assert_eq!(letters.wrapped(text, 1).len(), 3);
    }
}
