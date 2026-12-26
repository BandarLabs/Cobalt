//! What is kept of the reading: the way the text is set, the place in each
//! story, and the tab that was open. What is learned is kept apart from it, in
//! `kanji/learned.rs`, so that neither can spoil the other.
//!
//! One line for each thing, with tabs between its fields. A line that is not
//! understood is passed over, so a file from an earlier version reads as far
//! as it goes and one from a later version loses only what this one cannot
//! use.

use std::fmt::Write as _;

pub const KEY: &str = "reading";

/// The sizes the text can be set at, in hundredths of the usual one.
pub const SIZES: [i32; 6] = [80, 90, 100, 115, 130, 150];

/// The furthest a saved place is believed. No story has a thousandth of this
/// in it, and a page is found from any place at all.
const FAR: usize = 1_000_000;

/// The four places at the foot of the first screens.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Tab {
    #[default]
    Stories,
    Learn,
    Kanji,
    Parts,
}

impl Tab {
    /// Each with its name in the saved file and on the bar.
    pub const ALL: [(Self, &'static str, &'static str); 4] = [
        (Self::Stories, "stories", "Stories"),
        (Self::Learn, "learn", "Learn"),
        (Self::Kanji, "kanji", "All kanji"),
        (Self::Parts, "parts", "Parts"),
    ];

    /// Where it stands on the bar.
    pub fn at(self) -> usize {
        Self::ALL
            .iter()
            .position(|(tab, ..)| *tab == self)
            .unwrap_or(0)
    }

    fn named(name: &str) -> Self {
        Self::ALL
            .iter()
            .find(|(_, known, _)| *known == name)
            .map_or(Self::Stories, |(tab, ..)| *tab)
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Place {
    pub id: String,
    /// A paragraph and a byte of it, because the pages change with the size
    /// of the text.
    pub paragraph: usize,
    pub byte: usize,
    /// How much of the story is behind the end of the page, in hundredths.
    pub read: u32,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Saved {
    pub down: bool,
    pub ruby: bool,
    pub size: i32,
    pub tab: Tab,
    pub open: Option<String>,
    pub places: Vec<Place>,
}

impl Default for Saved {
    fn default() -> Self {
        Self {
            down: false,
            ruby: true,
            size: 100,
            tab: Tab::Stories,
            open: None,
            places: Vec::new(),
        }
    }
}

impl Saved {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = String::from("japanesereader\t1\n");
        let word = |on: bool| if on { "yes" } else { "no" };
        let _ = writeln!(out, "down\t{}", word(self.down));
        let _ = writeln!(out, "readings\t{}", word(self.ruby));
        let _ = writeln!(out, "size\t{}", self.size);
        let _ = writeln!(out, "tab\t{}", Tab::ALL[self.tab.at()].1);
        if let Some(open) = &self.open {
            let _ = writeln!(out, "open\t{open}");
        }
        for place in &self.places {
            let _ = writeln!(
                out,
                "place\t{}\t{}\t{}\t{}",
                place.id, place.paragraph, place.byte, place.read
            );
        }
        out.into_bytes()
    }

    pub fn decode(bytes: &[u8]) -> Self {
        let mut saved = Self::default();
        for line in String::from_utf8_lossy(bytes).lines() {
            let mut fields = line.split('\t');
            let name = fields.next().unwrap_or_default();
            let Some(value) = fields.next().filter(|value| !value.is_empty()) else {
                continue;
            };
            let mut number = || fields.next().and_then(|field| field.parse::<usize>().ok());
            match name {
                "down" => saved.down = value == "yes",
                "readings" => saved.ruby = value != "no",
                "size" => {
                    let size = value.parse().unwrap_or(100);
                    if SIZES.contains(&size) {
                        saved.size = size;
                    }
                }
                "tab" => saved.tab = Tab::named(value),
                "open" => saved.open = Some(value.to_owned()),
                "place" => {
                    let place = Place {
                        id: value.to_owned(),
                        paragraph: number().unwrap_or(0).min(FAR),
                        byte: number().unwrap_or(0).min(FAR),
                        read: number()
                            .and_then(|read| u32::try_from(read).ok())
                            .unwrap_or(0)
                            .min(100),
                    };
                    *saved.place_mut(value) = place;
                }
                _ => {}
            }
        }
        saved
    }

    pub fn place(&self, id: &str) -> Option<&Place> {
        self.places.iter().find(|place| place.id == id)
    }

    pub fn place_mut(&mut self, id: &str) -> &mut Place {
        let at = self
            .places
            .iter()
            .position(|place| place.id == id)
            .unwrap_or_else(|| {
                self.places.push(Place {
                    id: id.to_owned(),
                    ..Place::default()
                });
                self.places.len() - 1
            });
        &mut self.places[at]
    }

    /// The next size up or down, if there is one.
    pub fn resized(&self, larger: bool) -> Option<i32> {
        let at = SIZES.iter().position(|size| *size == self.size)?;
        let to = if larger { at + 1 } else { at.checked_sub(1)? };
        SIZES.get(to).copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_saved_comes_back() {
        let mut saved = Saved {
            down: true,
            ruby: false,
            size: 130,
            tab: Tab::Kanji,
            open: Some("gon".to_owned()),
            places: Vec::new(),
        };
        saved.place_mut("gon").paragraph = 12;
        saved.place_mut("gon").byte = 30;
        saved.place_mut("kumo").read = 100;
        assert_eq!(Saved::decode(&saved.encode()), saved);
    }

    #[test]
    fn a_damaged_file_loses_only_what_is_damaged() {
        let saved =
            Saved::decode(b"\xff\xfe\nsize\t9999\ntab\tx\nplace\tgon\t7\tx\nplace\nopen\t\n");
        assert_eq!(saved.size, 100);
        assert_eq!(saved.open, None);
        assert_eq!(saved.tab, Tab::Stories);
        assert_eq!(saved.place("gon").map(|place| place.paragraph), Some(7));
        assert_eq!(saved.places.len(), 1);
    }

    #[test]
    fn a_file_from_before_a_setting_existed_reads_with_its_usual_value() {
        let saved = Saved::decode(b"japanesereader\t1\nplace\tkumo\t3\t9\n");
        assert!(saved.ruby);
        assert!(!saved.down);
        let place = saved.place("kumo").expect("the place");
        assert_eq!((place.paragraph, place.byte, place.read), (3, 9, 0));
    }

    #[test]
    fn the_text_stops_growing_and_shrinking_at_the_last_sizes() {
        let at = |size: i32| Saved {
            size,
            ..Saved::default()
        };
        assert_eq!(at(150).resized(true), None);
        assert_eq!(at(80).resized(false), None);
        assert_eq!(at(100).resized(true), Some(115));
    }
}
