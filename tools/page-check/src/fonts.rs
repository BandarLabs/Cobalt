//! What text measures here. Many tests of where things are ask for a font
//! whose letters are plain squares, so that everybody comes to the same
//! numbers; anything else is as wide as letters are on average.

use kobo_flow::style::Font;
use kobo_flow::sums::Shares;
use kobo_flow::text::Grown;
use kobo_flow::{Average, Fonts, Metrics};
use kobo_paint::FontBook;
use std::rc::Rc;

pub struct Squares {
    /// Dots of the screen to a pixel, which letters are rounded to.
    pub scale: f32,
    /// Where text asks for the files of the fonts that a page brings along.
    pub book: Option<Rc<FontBook>>,
    /// The page speaks of fonts of its own: what is written in one of those
    /// measures what it does there.
    pub is_own: bool,
}
impl std::fmt::Debug for Squares {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Squares at {}", self.scale)
    }
}
impl Squares {
    /// The book, if a font of the page is asked for.
    fn own(&self, font: &Font, text: &str) -> Option<&FontBook> {
        let book = self.book.as_deref().filter(|_| self.is_own)?;
        (!book.rules_for(font, text).is_empty()).then_some(book)
    }
}
/// The fonts for a page. Its text is only measured with real ones where it
/// speaks of any of its own.
pub fn of(page: &str) -> (Squares, Rc<FontBook>) {
    let book = Rc::new(FontBook::new());
    let speaks = ["@font-face", "FontFace", "document.fonts"];
    let is_own = speaks.iter().any(|s| page.contains(s));
    if is_own {
        book.set_density(1.0);
    }
    let squares = Squares {
        scale: 1.0,
        book: Some(book.clone()),
        is_own,
    };
    (squares, book)
}
fn is_squares(font: &Font) -> bool {
    let first = font.family.split(',').next().unwrap_or_default();
    first.trim_matches(|c: char| c == '"' || c == '\'' || c == ' ') == "ahem"
}
impl Fonts for Squares {
    fn metrics(&self, font: &Font) -> Metrics {
        if !is_squares(font) {
            return match self.own(font, "x") {
                Some(book) => book.metrics(font),
                None => Average.metrics(font),
            };
        }
        let round = |part: f32| (font.size * part * self.scale).round() / self.scale;
        Metrics {
            ascent: round(0.8),
            descent: round(0.2),
            line: round(0.8) + round(0.2),
            x_height: font.size * 0.8,
        }
    }
    fn letters(&self, font: &Font) -> Option<[f32; 3]> {
        match self.own(font, "x").filter(|_| !is_squares(font)) {
            Some(book) => book.letters(font),
            None => is_squares(font).then_some([0.8, 1.0, 0.8]),
        }
    }
    fn width(&self, font: &Font, text: &str) -> f32 {
        if let Some(book) = self.book.as_ref().filter(|b| b.has_rules()) {
            book.width(font, text);
        }
        if !is_squares(font) {
            return match self.own(font, text) {
                Some(book) => book.width(font, text),
                None => Average.width(font, text),
            };
        }
        // Two of its letters have no width, whatever they are asked for.
        let all = text
            .chars()
            .filter(|c| !matches!(c, '\u{200b}' | '\u{feff}'));
        all.count() as f32 * font.size
    }
    // What grows in a formula is drawn from files in every font, as nobody else
    // knows how large it comes out.
    fn grown(
        &self,
        font: &Font,
        sign: char,
        upright: bool,
        back: bool,
        size: f32,
    ) -> Option<Grown> {
        self.book.as_ref()?.grown(font, sign, upright, back, size)
    }
    fn formula(&self, font: &Font) -> Option<Shares> {
        // The squares say how letters are raised and lowered, and no more.
        if is_squares(font) {
            return Some(Shares::of_text(0.8, 0.02, [0.143, 0.453]));
        }
        self.own(font, "x")?.formula(font)
    }
    fn ink(&self, font: &Font, text: &str) -> Option<[f32; 2]> {
        Fonts::ink(self.own(font, text)?, font, text)
    }
}
