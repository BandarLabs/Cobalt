//! The type on the charts.
//!
//! The runtime sets the words of an ordinary screen, but these words share a
//! drawing with stars and have to be placed against them, so the chart sets
//! them itself from the faces the platform already compiles in: its serif for
//! names, its semibold for what matters most, its italic for stars, as
//! printed atlases do, and its fixed face for the Greek the serif lacks.

use crate::canvas::Canvas;
use kobo_text::BookFont;
use kobo_ui::{DisplayMetrics, Face, FontSize, TextScale, Typesetter};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Cut {
    Regular,
    Strong,
    Italic,
    Greek,
}

/// Three sizes and no more. Each cut has its own three, chosen so that a
/// label and the figure beside it stand at the heights a printed chart gives
/// them.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Size {
    Small,
    Normal,
    Large,
}

impl Size {
    /// The interface sizes whose measure never changes between editions of
    /// the platform's type scale.
    const fn step(self) -> FontSize {
        match self {
            Self::Small => FontSize::Terminal,
            Self::Normal => FontSize::Caption,
            Self::Large => FontSize::Body,
        }
    }
}

/// How a run of words sits on the point it is given.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Hold {
    Left,
    Middle,
    Right,
}

struct Set {
    face: BookFont,
    /// From the top of a line to the foot of its letters, for each size.
    ascents: [f32; 3],
}

pub struct Lettering {
    regular: Option<Set>,
    strong: Option<Set>,
    italic: Option<Set>,
    greek: Option<Set>,
}

/// The density each cut is set at on a page 1072 pixels wide. A face is
/// measured in millimetres by the platform and these charts are measured in
/// parts of the page, so the density is what brings the two together.
const fn density(cut: Cut) -> f32 {
    match cut {
        Cut::Regular => 325.0,
        Cut::Strong => 390.0,
        Cut::Italic => 368.0,
        Cut::Greek => 340.0,
    }
}

/// The height of the letters above their foot, as a share of the em.
const fn ascent(cut: Cut) -> f32 {
    match cut {
        Cut::Greek => 0.928,
        _ => 1.177,
    }
}

/// Runs `body` with the platform's own scaling of book type set aside.
///
/// The platform calls an application with the owner's text size in force, and
/// every face obeys it. The size of these words already has the
/// owner's choice in it, so obeying it here would count it twice.
fn at_own_size<T>(body: impl FnOnce() -> T) -> T {
    kobo_ui::with_reading_scale(TextScale::Default, body)
}

fn load(cut: Cut, scale: f32) -> Option<Set> {
    let bytes = match cut {
        Cut::Regular => kobo_text::SERIF_FONT,
        Cut::Strong => kobo_text::SERIF_HEADING_FONT,
        Cut::Italic => kobo_text::SERIF_ITALIC_FONT,
        Cut::Greek => kobo_text::MONO_FONT,
    };
    let metrics = DisplayMetrics {
        width: 1072,
        height: 1448,
        pixels_per_inch: (density(cut) * scale).round() as i32,
        text_scale: TextScale::Default,
    };
    let face = BookFont::from_bytes(bytes, "chart", metrics).ok()?;
    let ascents = at_own_size(|| {
        [Size::Small, Size::Normal, Size::Large]
            .map(|size| (face.em(size.step(), Face::Reading) as f32 * ascent(cut)).round())
    });
    Some(Set { face, ascents })
}

impl Lettering {
    /// `scale` is the page's width over 1072, with the owner's text size.
    pub fn new(scale: f32) -> Self {
        Self {
            regular: load(Cut::Regular, scale),
            strong: load(Cut::Strong, scale),
            italic: load(Cut::Italic, scale),
            greek: load(Cut::Greek, scale),
        }
    }

    const fn set(&self, cut: Cut) -> Option<&Set> {
        match cut {
            Cut::Regular => self.regular.as_ref(),
            Cut::Strong => self.strong.as_ref(),
            Cut::Italic => self.italic.as_ref(),
            Cut::Greek => self.greek.as_ref(),
        }
    }

    pub fn width(&self, text: &str, cut: Cut, size: Size) -> f32 {
        self.set(cut).map_or(0.0, |set| {
            at_own_size(|| set.face.measure(text, size.step(), Face::Reading)).0 as f32
        })
    }

    /// The width of `text` with `gap` between its letters.
    pub fn spaced_width(&self, text: &str, gap: f32, cut: Cut, size: Size) -> f32 {
        let letters: f32 = text
            .chars()
            .map(|letter| self.width(letter.encode_utf8(&mut [0; 4]), cut, size) + gap)
            .sum();
        (letters - gap).max(0.0)
    }

    /// Cuts `text` to a width, ending it with an ellipsis when it was longer.
    pub fn fitted(&self, text: &str, cut: Cut, size: Size, width: f32) -> String {
        if self.width(text, cut, size) <= width {
            return text.to_owned();
        }
        let mut kept: Vec<char> = text.chars().collect();
        while kept.pop().is_some() {
            let short: String = kept.iter().collect::<String>().trim_end().to_owned() + "\u{2026}";
            if self.width(&short, cut, size) <= width {
                return short;
            }
        }
        String::new()
    }

    /// Sets `text` with the foot of its letters on `y`.
    pub fn write(
        &self,
        page: &mut Canvas,
        text: &str,
        at: (f32, f32),
        look: (Cut, Size, u8),
        hold: Hold,
    ) {
        let (cut, size, ink) = look;
        let left = match hold {
            Hold::Left => at.0,
            Hold::Middle => at.0 - self.width(text, cut, size) / 2.0,
            Hold::Right => at.0 - self.width(text, cut, size),
        };
        self.press(page, text, (left, at.1), look, |old, cover| {
            mix(old, ink, cover)
        });
    }

    /// Sets a name on the chart, with the ground cleared around its letters so
    /// that a line passing behind stays a line and the letters stay letters.
    pub fn name(&self, page: &mut Canvas, text: &str, at: (f32, f32), look: (Cut, Size, u8)) {
        self.spaced_name(page, text, 0.0, at, look);
    }

    /// [`Self::name`] with `gap` between the letters.
    pub fn spaced_name(
        &self,
        page: &mut Canvas,
        text: &str,
        gap: f32,
        at: (f32, f32),
        look: (Cut, Size, u8),
    ) {
        let (cut, size, ink) = look;
        let mut place = Vec::new();
        if gap > 0.0 {
            let mut pen = at.0;
            for letter in text.chars() {
                let letter = letter.to_string();
                let wide = self.width(&letter, cut, size);
                place.push((letter, pen));
                pen += wide + gap;
            }
        } else {
            place.push((text.to_owned(), at.0));
        }
        let halo = (page.width as f32 / 1072.0 * 3.0).max(2.0);
        let slant = halo * 0.7;
        for (across, down) in [
            (-halo, 0.0),
            (halo, 0.0),
            (0.0, -halo),
            (0.0, halo),
            (-slant, -slant),
            (slant, slant),
            (-slant, slant),
            (slant, -slant),
        ] {
            for (piece, left) in &place {
                self.press(
                    page,
                    piece,
                    (left + across, at.1 + down),
                    look,
                    |old, cover| mix(old, 0, cover),
                );
            }
        }
        for (piece, left) in &place {
            self.press(page, piece, (*left, at.1), look, |old, cover| {
                mix(old, ink, cover)
            });
        }
    }

    fn press(
        &self,
        page: &mut Canvas,
        text: &str,
        at: (f32, f32),
        look: (Cut, Size, u8),
        ink: impl Fn(u8, u8) -> u8,
    ) {
        let (cut, size, _) = look;
        let Some(set) = self.set(cut) else { return };
        let ascent = set.ascents[match size {
            Size::Small => 0,
            Size::Normal => 1,
            Size::Large => 2,
        }];
        let (left, top) = (at.0.round() as i32, (at.1 - ascent).round() as i32);
        let (width, height) = (page.width, page.height);
        let pixels = &mut page.ink;
        at_own_size(|| {
            set.face.draw(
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
                        let pixel = &mut pixels[y * width + x];
                        *pixel = ink(*pixel, cover);
                    }
                },
            );
        });
    }
}

fn mix(old: u8, new: u8, cover: u8) -> u8 {
    let (old, new, cover) = (u32::from(old), u32::from(new), u32::from(cover));
    u8::try_from((old * (255 - cover) + new * cover + 127) / 255).unwrap_or(u8::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_owners_text_size_is_not_counted_twice() {
        let width = || Lettering::new(1.0).width("Tonight", Cut::Strong, Size::Large);
        let plain = width();
        let larger = kobo_ui::with_reading_scale(TextScale::Largest, width);
        assert!((plain - larger).abs() < 0.01, "{plain} became {larger}");
    }

    #[test]
    fn every_cut_loads_and_the_greek_one_has_greek() {
        let letters = Lettering::new(1.0);
        for cut in [Cut::Regular, Cut::Strong, Cut::Italic, Cut::Greek] {
            assert!(letters.width("Mm", cut, Size::Normal) > 20.0, "{cut:?}");
        }
        let greek = letters.set(Cut::Greek).expect("the Greek face");
        assert!("αβγδεζηθικλμνξοπρστυφχψω"
            .chars()
            .all(|letter| greek.face.has_glyph(letter, Face::Reading)));
    }

    #[test]
    fn words_stand_on_the_line_they_are_given() {
        let letters = Lettering::new(1.0);
        for cut in [Cut::Regular, Cut::Strong, Cut::Italic, Cut::Greek] {
            let mut page = Canvas::new(200, 100);
            letters.write(
                &mut page,
                "HE",
                (20.0, 60.0),
                (cut, Size::Large, 255),
                Hold::Left,
            );
            let inked = |y: usize| page.ink[y * 200..(y + 1) * 200].iter().any(|ink| *ink > 90);
            let foot = (0..100).rev().find(|y| inked(*y)).expect("some ink");
            assert!((57..=61).contains(&foot), "{cut:?} stands on {foot}");
        }
    }

    #[test]
    fn a_long_name_is_cut_to_its_room() {
        let letters = Lettering::new(1.0);
        let long = "Llanfairpwllgwyngyll by the water";
        let short = letters.fitted(long, Cut::Regular, Size::Normal, 200.0);
        assert!(short.ends_with('\u{2026}'));
        assert!(letters.width(&short, Cut::Regular, Size::Normal) <= 200.0);
        assert_eq!(
            letters.fitted("York", Cut::Regular, Size::Normal, 200.0),
            "York"
        );
    }

    #[test]
    fn a_name_clears_the_ground_around_its_letters() {
        let letters = Lettering::new(1.0);
        let mut page = Canvas::new(200, 60);
        page.ink.fill(120);
        letters.name(
            &mut page,
            "Vega",
            (40.0, 40.0),
            (Cut::Italic, Size::Small, 255),
        );
        assert!(page.ink.iter().any(|ink| *ink < 10));
        assert!(page.ink.iter().any(|ink| *ink > 240));
        assert_eq!(page.ink[0], 120);
    }
}
