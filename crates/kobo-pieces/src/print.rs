//! Setting type on a canvas, for the pages a game composes for itself.
//!
//! A title page or the end of a game is one picture, so that a heading, the
//! rules round it and the pieces under it are placed against each other to
//! the pixel. The face is the one the reader sets books in.
use crate::draw::{Canvas, Mask, INK};
use kobo_text::page_font_session::{PageFontSession, PageGlyph};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Cut {
    Text,
    Heading,
    Italic,
}

/// How a run of words is set.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Setting {
    /// The size of the type in pixels.
    pub size: i32,
    pub cut: Cut,
    pub tone: u8,
    /// Extra space after each letter, as titles in capitals need.
    pub spaced: i32,
}

impl Setting {
    #[must_use]
    pub const fn new(size: i32, cut: Cut) -> Self {
        Self {
            size,
            cut,
            tone: INK,
            spaced: 0,
        }
    }

    #[must_use]
    pub const fn spaced(self, spaced: i32) -> Self {
        Self { spaced, ..self }
    }

    #[must_use]
    pub const fn tone(self, tone: u8) -> Self {
        Self { tone, ..self }
    }

    /// The height of a capital, near enough to space lines by.
    #[must_use]
    pub const fn capital(self) -> i32 {
        self.size * 70 / 100
    }
}

struct Case {
    faces: PageFontSession,
    /// A page uses each letter many times and drawing one is the slow part.
    letters: HashMap<(char, i32, Cut), Option<Rc<PageGlyph>>>,
}

impl Case {
    fn open() -> Option<Self> {
        let mut faces =
            PageFontSession::from_bytes(kobo_text::SERIF_FONT, kobo_text::SERIF_HEADING_FONT)
                .ok()?;
        faces
            .set_italic(kobo_text::SERIF_ITALIC_FONT, kobo_text::SERIF_ITALIC_FONT)
            .ok()?;
        Some(Self {
            faces,
            letters: HashMap::new(),
        })
    }

    fn letter(&mut self, letter: char, size: i32, cut: Cut) -> Option<Rc<PageGlyph>> {
        let faces = &self.faces;
        self.letters
            .entry((letter, size, cut))
            .or_insert_with(|| {
                let size = u32::try_from(size).ok().filter(|&size| size > 0)?;
                let (bold, italic) = (cut == Cut::Heading, cut == Cut::Italic);
                faces.raster(letter, size, bold, italic).map(Rc::new)
            })
            .clone()
    }
}

thread_local! {
    /// Reading the faces takes longer than setting a page in them, so it is
    /// done once. Applications have one thread.
    static CASE: RefCell<Option<Case>> = RefCell::new(Case::open());
}

/// Goes through a run of words letter by letter, giving each its place.
fn along(text: &str, setting: Setting, mut each: impl FnMut(&PageGlyph, i32)) -> i32 {
    CASE.with(|case| {
        let mut case = case.borrow_mut();
        let Some(case) = case.as_mut() else { return 0 };
        let mut pen = 0;
        for letter in text.chars() {
            if let Some(glyph) = case.letter(letter, setting.size, setting.cut) {
                each(&glyph, pen);
                pen += i32::try_from(glyph.advance).unwrap_or(0) + setting.spaced;
            }
        }
        pen - if pen > 0 { setting.spaced } else { 0 }
    })
}

#[must_use]
pub fn width(text: &str, setting: Setting) -> i32 {
    along(text, setting, |_, _| {})
}

fn mask(glyph: &PageGlyph) -> Mask {
    let side = |length: u32| i32::try_from(length).unwrap_or(0);
    let mut mask = Mask::empty(side(glyph.width), side(glyph.height));
    let mut ink = glyph.coverage.iter();
    for y in 0..mask.height() {
        for x in 0..mask.width() {
            mask.set(x, y, ink.next().copied().unwrap_or(0));
        }
    }
    mask
}

/// Sets words from `x`, standing on the line `foot`.
pub fn write(canvas: &mut Canvas, text: &str, x: i32, foot: i32, setting: Setting) {
    along(text, setting, |glyph, pen| {
        canvas.paint(
            &mask(glyph),
            x + pen + glyph.left,
            foot + glyph.top,
            setting.tone,
        );
    });
}

pub fn centred(canvas: &mut Canvas, text: &str, middle: i32, foot: i32, setting: Setting) {
    write(
        canvas,
        text,
        middle - width(text, setting) / 2,
        foot,
        setting,
    );
}

/// Sets words so that they end at `right`.
pub fn ended(canvas: &mut Canvas, text: &str, right: i32, foot: i32, setting: Setting) {
    write(canvas, text, right - width(text, setting), foot, setting);
}

/// The largest size, no larger than the setting's own, at which the words are
/// no wider than `room`.
#[must_use]
pub fn fitted(text: &str, room: i32, setting: Setting) -> Setting {
    let mut setting = setting;
    while setting.size > 12 && width(text, setting) > room {
        setting.size -= (setting.size / 24).max(1);
    }
    setting
}

/// Breaks words into lines no wider than `room`. The slack is shared out
/// between the lines, so a title has no single word left over.
#[must_use]
pub fn lines(text: &str, room: i32, setting: Setting) -> Vec<String> {
    let filled = filled(text, room, setting);
    let mut narrow = room;
    // The narrowest measure that takes no more lines gives the evenest ones.
    let mut step = room / 4;
    while step > 2 {
        while narrow - step > room / 3 {
            let tried = self::filled(text, narrow - step, setting);
            let whole = tried
                .iter()
                .all(|line| width(line, setting) <= narrow - step);
            if tried.len() > filled.len() || !whole {
                break;
            }
            narrow -= step;
        }
        step /= 2;
    }
    self::filled(text, narrow, setting)
}

fn filled(text: &str, room: i32, setting: Setting) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for word in text.split_whitespace() {
        if let Some(line) = lines.last_mut() {
            let longer = format!("{line} {word}");
            if width(&longer, setting) <= room {
                *line = longer;
                continue;
            }
        }
        lines.push(word.to_owned());
    }
    lines
}

/// Lengths as they are on a page 1072 pixels wide, brought to this one.
#[derive(Clone, Copy, Debug)]
pub struct Scale {
    size: i32,
    of: i32,
}

impl Scale {
    /// `tall` is the height the page is drawn for.
    #[must_use]
    pub fn new((width, height): (i32, i32), tall: i32) -> Self {
        if width * tall <= height * 1072 {
            Self {
                size: width,
                of: 1072,
            }
        } else {
            Self {
                size: height,
                of: tall,
            }
        }
    }

    #[must_use]
    pub const fn px(self, length: i32) -> i32 {
        (length * self.size + self.of / 2) / self.of
    }
}

/// A thick rule with a thin one under it, right across the page.
pub fn double_rule(canvas: &mut Canvas, scale: Scale, y: i32) {
    let side = scale.px(44);
    let wide = canvas.width() - 2 * side;
    canvas.rule(side, y, wide, scale.px(6).max(3), INK);
    canvas.rule(side, y + scale.px(10), wide, scale.px(2).max(1), INK);
}

/// The rank of a card cut close round its ink, with capitals `cap` pixels
/// tall. It is a fifth narrower than the face it comes from, as the figures
/// in the corners of cards are, to leave room for the suit beside it.
#[must_use]
pub fn letters(word: &str, cap: i32) -> Mask {
    // The face's capitals are this many hundredths of its size.
    let setting = Setting::new((cap * 100 + 35) / 70, Cut::Heading);
    let mut drawn: Vec<(Mask, i32, i32)> = Vec::new();
    along(word, setting, |glyph, pen| {
        if glyph.width > 0 && !glyph.missing {
            drawn.push((mask(glyph), pen + glyph.left, glyph.top));
        }
    });
    // The two figures of a ten stand closer than two figures in a line do,
    // or the corner of a ten would be wider than any other.
    for (at, (_, x, _)) in drawn.iter_mut().enumerate() {
        *x -= i32::try_from(at).unwrap_or(0) * (cap / 9);
    }
    let left = drawn.iter().map(|(_, x, _)| *x).min().unwrap_or(0);
    let top = drawn.iter().map(|(_, _, y)| *y).min().unwrap_or(0);
    let right = drawn.iter().map(|(m, x, _)| x + m.width()).max();
    let foot = drawn.iter().map(|(m, _, y)| y + m.height()).max();
    let mut whole = Mask::empty(right.unwrap_or(left) - left, foot.unwrap_or(top) - top);
    for (letter, x, y) in &drawn {
        for row in 0..letter.height() {
            for column in 0..letter.width() {
                let ink = letter.at(column, row);
                if ink > 0 {
                    let place = (x - left + column, y - top + row);
                    whole.set(place.0, place.1, ink.max(whole.at(place.0, place.1)));
                }
            }
        }
    }
    narrowed(&whole)
}

/// Four pixels for every five, each the mean of the part it covers.
fn narrowed(whole: &Mask) -> Mask {
    let width = (whole.width() * 4 + 4) / 5;
    let mut out = Mask::empty(width, whole.height());
    for y in 0..whole.height() {
        for x in 0..width {
            // In quarters of a pixel: five to each one that comes out.
            let ink: u32 = (0..5)
                .map(|part| u32::from(whole.at((x * 5 + part) / 4, y)))
                .sum();
            out.set(x, y, u8::try_from(ink / 5).unwrap_or(u8::MAX));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_are_cut_close_and_stand_as_tall_as_asked() {
        for word in [
            "A", "2", "3", "4", "5", "6", "7", "8", "9", "10", "J", "Q", "K", "E", "S", "W", "N",
        ] {
            let mask = letters(word, 30);
            assert!(
                (27..=42).contains(&mask.height()),
                "{word} {}",
                mask.height()
            );
            let inked = |x: i32| (0..mask.height()).any(|y| mask.at(x, y) != 0);
            let last = mask.width() - 1;
            assert!(inked(0) || inked(1), "{word}");
            assert!(inked(last) || inked(last - 1), "{word}");
        }
        assert!(letters("10", 30).width() > letters("9", 30).width());
        assert_eq!(letters("", 30).width(), 0);
        assert_eq!(letters("A", 0).width(), 0);
    }

    #[test]
    fn lines_keep_every_word_and_the_room_they_were_given() {
        let setting = Setting::new(40, Cut::Heading);
        let text = "The haberdasher's puzzle and other cutting-out problems";
        for room in [260, 400, 700, 3000] {
            let lines = lines(text, room, setting);
            assert_eq!(lines.join(" "), text);
            for line in &lines {
                assert!(
                    width(line, setting) <= room || !line.contains(' '),
                    "{line}"
                );
            }
        }
        assert!(lines("", 300, setting).is_empty());
    }

    #[test]
    fn words_end_and_centre_where_they_are_told_to() {
        let setting = Setting::new(60, Cut::Heading).spaced(4);
        let ink = |draw: &dyn Fn(&mut Canvas)| {
            let mut canvas = Canvas::new(600, 100);
            draw(&mut canvas);
            let inked = |x: i32| (0..100).any(|y| canvas.at(x, y) < 128);
            let first = (0..600).find(|&x| inked(x)).unwrap();
            let last = (0..600).rfind(|&x| inked(x)).unwrap();
            (first, last)
        };
        let (_, last) = ink(&|canvas| ended(canvas, "HIM", 500, 80, setting));
        assert!((490..=500).contains(&last), "{last}");
        let (first, last) = ink(&|canvas| centred(canvas, "HIM", 300, 80, setting));
        assert!(((first + last) / 2 - 300).abs() <= 3);
        let small = fitted("A long line of words", 200, setting);
        assert!(width("A long line of words", small) <= 200);
    }
}
