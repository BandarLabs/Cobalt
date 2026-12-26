//! The words on the child's page, which are larger than an interface sets
//! anything and so are set here, in the faces the platform compiles in.

use crate::canvas::{mix, Page};
use kobo_text::BookFont;
use kobo_ui::{DisplayMetrics, Face, FontSize, TextScale, Typesetter};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Size {
    /// Under the large picture: 7 mm on a six inch panel.
    Words,
    /// Over both pictures, beside the small one and on the control.
    Label,
    /// The line for the adult.
    Small,
}

impl Size {
    /// The interface sizes whose measure never changes between editions of
    /// the platform's type scale.
    const fn step(self) -> FontSize {
        match self {
            Self::Label => FontSize::Caption,
            Self::Words | Self::Small => FontSize::Body,
        }
    }
}

pub struct Lettering {
    size: (usize, usize),
    /// The serif's heading cut, and its ordinary one for the small line.
    strong: Option<BookFont>,
    regular: Option<BookFont>,
    /// For words in letters the serif lacks. It knows many more alphabets.
    wide: Option<BookFont>,
}

/// Runs `body` with the platform's own scaling of book type set aside.
///
/// The platform calls an application with the owner's text size in force, and
/// every face obeys it. These words are measured in parts of the
/// page and are far larger than an interface's already, and the pictures
/// have the rest of the page.
fn at_own_size<T>(body: impl FnOnce() -> T) -> T {
    kobo_ui::with_reading_scale(TextScale::Default, body)
}

fn load(bytes: &[u8], density: f32) -> Option<BookFont> {
    let metrics = DisplayMetrics {
        width: 1072,
        height: 1448,
        pixels_per_inch: density.round() as i32,
        text_scale: TextScale::Default,
    };
    BookFont::from_bytes(bytes, "board", metrics).ok()
}

impl Lettering {
    /// For a page of `size`. Faces are measured by the platform in
    /// millimetres and this page is measured in parts of itself, so the
    /// density is what brings the two together.
    pub fn new(size: (usize, usize)) -> Self {
        let scale = (size.0 as f32 / 1072.0).min(size.1 as f32 / 1448.0);
        Self {
            size,
            strong: load(kobo_text::SERIF_HEADING_FONT, 690.0 * scale),
            regular: load(kobo_text::SERIF_FONT, 280.0 * scale),
            wide: load(kobo_text::MONO_BOLD_FONT, 560.0 * scale),
        }
    }

    pub const fn is_for(&self, size: (usize, usize)) -> bool {
        self.size.0 == size.0 && self.size.1 == size.1
    }

    fn face(&self, text: &str, size: Size) -> Option<&BookFont> {
        if size == Size::Small {
            return self.regular.as_ref();
        }
        let covers = |face: &&BookFont| {
            text.chars()
                .all(|letter| letter == ' ' || face.has_glyph(letter, Face::Reading))
        };
        self.strong.as_ref().filter(covers).or(self.wide.as_ref())
    }

    pub fn width(&self, text: &str, size: Size) -> f32 {
        self.face(text, size).map_or(0.0, |face| {
            at_own_size(|| face.measure(text, size.step(), Face::Reading)).0 as f32
        })
    }

    /// Cuts `text` to a width, ending it with an ellipsis when it was longer.
    pub fn fitted(&self, text: &str, size: Size, width: f32) -> String {
        if self.width(text, size) <= width {
            return text.to_owned();
        }
        let mut kept: Vec<char> = text.chars().collect();
        while kept.pop().is_some() {
            let short = kept.iter().collect::<String>().trim_end().to_owned() + "\u{2026}";
            if self.width(&short, size) <= width {
                return short;
            }
        }
        String::new()
    }

    /// Breaks `text` between words into at most `most` lines. What is left
    /// over goes on the last line and is cut there.
    pub fn wrapped(&self, text: &str, size: Size, width: f32, most: usize) -> Vec<String> {
        let mut lines: Vec<String> = Vec::new();
        for word in text.split_whitespace() {
            match lines.last_mut() {
                Some(line) if self.width(&format!("{line} {word}"), size) <= width => {
                    line.push(' ');
                    line.push_str(word);
                }
                _ => lines.push(word.to_owned()),
            }
        }
        if lines.len() > most {
            let rest = lines.split_off(most.max(1) - 1).join(" ");
            lines.push(rest);
        }
        lines
            .iter()
            .map(|line| self.fitted(line, size, width))
            .collect()
    }

    /// Sets `text` from `at`, with the foot of its letters on `at.1`.
    pub fn left(&self, page: &mut Page, text: &str, at: (f32, f32), size: Size, ink: u8) {
        let Some(face) = self.face(text, size) else {
            return;
        };
        let share = if size != Size::Small && self.is_wide(text) {
            0.928
        } else {
            1.177
        };
        let ascent = at_own_size(|| face.em(size.step(), Face::Reading)) as f32 * share;
        let (left, top) = (at.0.round() as i32, (at.1 - ascent).round() as i32);
        let (width, height) = (page.width, page.height);
        let grey = &mut page.grey;
        at_own_size(|| {
            face.draw(
                text,
                left,
                top,
                size.step(),
                Face::Reading,
                &mut |x, y, cover| {
                    let (Ok(x), Ok(y)) = (usize::try_from(x), usize::try_from(y)) else {
                        return;
                    };
                    if x < width && y < height {
                        let pixel = &mut grey[y * width + x];
                        *pixel = mix(*pixel, ink, cover);
                    }
                },
            );
        });
    }

    /// The same, with `at` under the middle of the words.
    pub fn middle(&self, page: &mut Page, text: &str, at: (f32, f32), size: Size, ink: u8) {
        let left = at.0 - self.width(text, size) / 2.0;
        self.left(page, text, (left, at.1), size, ink);
    }

    /// Whether `text` is set in the face with more alphabets.
    fn is_wide(&self, text: &str) -> bool {
        match (self.face(text, Size::Words), &self.strong) {
            (Some(face), Some(strong)) => !std::ptr::eq(face, strong),
            _ => true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: (usize, usize) = (1072, 1448);

    #[test]
    fn the_owners_text_size_is_not_counted_twice() {
        let width = || Lettering::new(PAGE).width("Breakfast", Size::Words);
        let plain = width();
        let larger = kobo_ui::with_reading_scale(TextScale::Largest, width);
        assert!((plain - larger).abs() < 0.01, "{plain} became {larger}");
    }

    #[test]
    fn words_stand_on_the_line_they_are_given_in_either_face() {
        let letters = Lettering::new(PAGE);
        for text in ["HE", "ДН", "ΗΕ"] {
            let mut page = Page::new(400, 200);
            letters.left(&mut page, text, (20.0, 140.0), Size::Words, 0);
            let foot = (0..200)
                .rev()
                .find(|y| {
                    page.grey[y * 400..(y + 1) * 400]
                        .iter()
                        .any(|grey| *grey < 100)
                })
                .expect("some ink");
            // The Cyrillic letter that comes first reaches below the line.
            assert!((135..=160).contains(&foot), "{text} stands on {foot}");
        }
    }

    #[test]
    fn long_words_go_on_a_second_line_and_no_further_than_asked() {
        let letters = Lettering::new(PAGE);
        let one = letters.wrapped("Brush teeth", Size::Words, 960.0, 2);
        assert_eq!(one, ["Brush teeth"]);
        let two = letters.wrapped("Go to the dentist with Grandmother", Size::Words, 960.0, 2);
        assert_eq!(two.len(), 2);
        assert_eq!(two.join(" "), "Go to the dentist with Grandmother");
        let long = "Every other word there is and then a great many more of them";
        let cut = letters.wrapped(long, Size::Words, 500.0, 2);
        assert_eq!(cut.len(), 2);
        assert!(cut[1].ends_with('\u{2026}'));
        for line in &cut {
            assert!(letters.width(line, Size::Words) <= 500.0);
        }
        let solid = letters.wrapped(&"m".repeat(40), Size::Words, 500.0, 2);
        assert_eq!(solid.len(), 1);
        assert!(letters.width(&solid[0], Size::Words) <= 500.0);
    }

    #[test]
    fn the_words_are_as_large_on_a_page_of_any_size() {
        let share = |size: (usize, usize)| {
            Lettering::new(size).width("Breakfast", Size::Words) / size.0 as f32
        };
        assert!((share(PAGE) - share((758, 1024))).abs() < 0.02);
    }
}
