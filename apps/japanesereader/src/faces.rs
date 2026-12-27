//! The typefaces both halves of the app draw with.

use kobo_gloss::{CardFaces, Faces};

/// The Japanese letters of the stories, of the dictionary and of the kanji,
/// with the forms that stand upright in a column. The runtime's own face has
/// the Chinese shapes of the kanji and none of those forms.
pub static MINCHO: &[u8] = include_bytes!("../data/CobaltMincho.ttf");

pub struct Type {
    pub japanese: Faces,
    pub roman: Faces,
    pub italic: Faces,
}

impl Type {
    pub fn new() -> Option<Self> {
        Some(Self {
            japanese: Faces::new(&[MINCHO, kobo_text::SERIF_FONT])?,
            roman: Faces::new(&[kobo_text::SERIF_FONT])?,
            italic: Faces::new(&[kobo_text::SERIF_ITALIC_FONT])?,
        })
    }

    pub fn card(&mut self) -> CardFaces<'_> {
        CardFaces {
            head: &mut self.japanese,
            text: &mut self.roman,
            kind: &mut self.italic,
        }
    }
}
