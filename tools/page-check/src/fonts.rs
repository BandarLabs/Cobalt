//! What text measures here. Many tests of where things are ask for a font
//! whose letters are plain squares, so that everybody comes to the same
//! numbers; anything else is as wide as letters are on average.

use kobo_flow::style::Font;
use kobo_flow::{Average, Fonts, Metrics};
use kobo_paint::FontBook;
use std::rc::Rc;

#[derive(Debug)]
pub struct Squares {
    /// Dots of the screen to a pixel, which letters are rounded to.
    pub scale: f32,
    /// Where text asks for the files of the fonts that a page brings along. It
    /// measures the same with them.
    pub book: Option<Rc<FontBook>>,
}
fn is_squares(font: &Font) -> bool {
    let first = font.family.split(',').next().unwrap_or_default();
    first.trim_matches(|c: char| c == '"' || c == '\'' || c == ' ') == "ahem"
}
impl Fonts for Squares {
    fn metrics(&self, font: &Font) -> Metrics {
        if !is_squares(font) {
            return Average.metrics(font);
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
        is_squares(font).then_some([0.8, 1.0, 0.8])
    }
    fn width(&self, font: &Font, text: &str) -> f32 {
        if let Some(book) = self.book.as_ref().filter(|b| b.has_rules()) {
            book.width(font, text);
        }
        if !is_squares(font) {
            return Average.width(font, text);
        }
        // Two of its letters have no width, whatever they are asked for.
        let all = text
            .chars()
            .filter(|c| !matches!(c, '\u{200b}' | '\u{feff}'));
        all.count() as f32 * font.size
    }
}
