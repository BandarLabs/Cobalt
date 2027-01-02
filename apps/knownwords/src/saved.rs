//! What is kept between one opening of the app and the next, except the words
//! themselves: the place in each text, the texts the owner sent, and how many
//! words there are in each language.
//!
//! One line for each thing, with tabs between its fields. A line that is not
//! understood is passed over and a field that is missing has its ordinary
//! value, so a file written by an earlier version reads as far as it goes and
//! one from a later version loses only what this one cannot use.

use crate::words::Counts;

pub const KEY: &str = "knownwords";

/// The sizes of the text, in hundredths of the usual one.
pub const SIZES: [i32; 7] = [80, 90, 100, 110, 125, 140, 160];

const MAX_TEXTS: usize = 200;

/// Where the owner is in one text: the part of it, the paragraph of the part
/// and the byte of the paragraph the page begins with.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Place {
    pub id: String,
    pub part: usize,
    pub paragraph: usize,
    pub byte: usize,
    /// How much of the text is behind it, in hundredths.
    pub read: u32,
}

/// A text the owner sent, kept on the shelf under `id`.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Own {
    pub id: String,
    /// The digest of the file it came from, so the same file is not added
    /// twice.
    pub source: String,
    pub language: String,
    pub title: String,
    pub author: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Saved {
    pub size: i32,
    /// Whether the marks under the words have been explained.
    pub told: bool,
    /// The text that was open.
    pub open: Option<String>,
    pub places: Vec<Place>,
    pub shelf: Vec<Own>,
    /// The languages that have words, with how many of each.
    pub languages: Vec<(String, Counts)>,
}

impl Default for Saved {
    fn default() -> Self {
        Self {
            size: 100,
            told: false,
            open: None,
            places: Vec::new(),
            shelf: Vec::new(),
            languages: Vec::new(),
        }
    }
}

fn clean(text: &str) -> String {
    text.replace(['\t', '\n', '\r'], " ")
}

impl Saved {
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

    /// Takes a text of the owner's off the list, and its place with it.
    pub fn forget(&mut self, id: &str) {
        self.shelf.retain(|own| own.id != id);
        self.places.retain(|place| place.id != id);
        self.open = self.open.take().filter(|open| open != id);
    }

    pub fn count(&mut self, language: &str, counts: Counts) {
        self.languages.retain(|(tag, _)| tag != language);
        if counts.learning + counts.known > 0 {
            self.languages.push((language.to_owned(), counts));
            self.languages.sort_by(|left, right| left.0.cmp(&right.0));
        }
    }

    /// The next size of the text up or down, if there is one.
    pub fn resized(&self, larger: bool) -> Option<i32> {
        if larger {
            SIZES.iter().find(|size| **size > self.size).copied()
        } else {
            SIZES.iter().rev().find(|size| **size < self.size).copied()
        }
    }

    pub fn encode(&self) -> Vec<u8> {
        use std::fmt::Write as _;
        let mut out = format!("knownwords\t1\nsize\t{}\n", self.size);
        if self.told {
            out.push_str("told\n");
        }
        if let Some(open) = &self.open {
            let _ = writeln!(out, "open\t{open}");
        }
        for own in &self.shelf {
            let _ = writeln!(
                out,
                "own\t{}\t{}\t{}\t{}\t{}",
                own.id,
                own.source,
                own.language,
                clean(&own.title),
                clean(&own.author)
            );
        }
        for place in &self.places {
            let _ = writeln!(
                out,
                "place\t{}\t{}\t{}\t{}\t{}",
                place.id, place.part, place.paragraph, place.byte, place.read
            );
        }
        for (language, counts) in &self.languages {
            let _ = writeln!(
                out,
                "words\t{language}\t{}\t{}",
                counts.learning, counts.known
            );
        }
        out.into_bytes()
    }

    pub fn decode(bytes: &[u8]) -> Self {
        let text = String::from_utf8_lossy(bytes);
        let mut saved = Self::default();
        for line in text.lines() {
            let mut fields = line.split('\t');
            let mut next = || fields.next().unwrap_or_default().to_owned();
            match next().as_str() {
                "size" => {
                    if let Some(size) = next().parse().ok().filter(|size| SIZES.contains(size)) {
                        saved.size = size;
                    }
                }
                "told" => saved.told = true,
                "open" => saved.open = Some(next()).filter(|id| !id.is_empty()),
                "own" if saved.shelf.len() < MAX_TEXTS => {
                    let own = Own {
                        id: next(),
                        source: next(),
                        language: next(),
                        title: next(),
                        author: next(),
                    };
                    if !own.id.is_empty() && !own.title.is_empty() {
                        saved.shelf.push(own);
                    }
                }
                "place" if saved.places.len() < MAX_TEXTS * 2 => {
                    let place = Place {
                        id: next(),
                        part: next().parse().unwrap_or(0),
                        paragraph: next().parse().unwrap_or(0),
                        byte: next().parse().unwrap_or(0),
                        read: next().parse().unwrap_or(0).min(100),
                    };
                    if !place.id.is_empty() && saved.place(&place.id).is_none() {
                        saved.places.push(place);
                    }
                }
                "words" => {
                    let language = next();
                    let counts = Counts {
                        new: 0,
                        learning: next().parse().unwrap_or(0),
                        known: next().parse().unwrap_or(0),
                    };
                    if !language.is_empty() {
                        saved.count(&language, counts);
                    }
                }
                _ => {}
            }
        }
        saved
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn saved() -> Saved {
        let mut saved = Saved {
            size: 125,
            told: true,
            open: Some("fr".to_owned()),
            shelf: vec![Own {
                id: "abc".to_owned(),
                source: "def".to_owned(),
                language: "sv".to_owned(),
                title: "Gösta Berlings saga".to_owned(),
                author: "Selma Lagerlöf".to_owned(),
            }],
            ..Saved::default()
        };
        *saved.place_mut("fr") = Place {
            id: "fr".to_owned(),
            part: 1,
            paragraph: 12,
            byte: 340,
            read: 41,
        };
        saved.count(
            "fr",
            Counts {
                new: 0,
                learning: 3,
                known: 140,
            },
        );
        saved
    }

    #[test]
    fn everything_kept_is_read_back() {
        let saved = saved();
        assert_eq!(Saved::decode(&saved.encode()), saved);
        assert_eq!(Saved::decode(&[]), Saved::default());
    }

    #[test]
    fn a_line_that_is_damaged_or_from_a_later_version_costs_only_itself() {
        let mut bytes = saved().encode();
        bytes.extend_from_slice(b"size\t999\nfuture\t1\nplace\tde\tx\n\xff\xfe\t\n");
        let read = Saved::decode(&bytes);
        assert_eq!(read.size, 125);
        assert_eq!(read.shelf.len(), 1);
        assert_eq!(read.place("de").map(|place| place.part), Some(0));
    }

    #[test]
    fn a_file_with_fewer_fields_reads_as_far_as_it_goes() {
        let read = Saved::decode(b"knownwords\t1\nopen\tes\nplace\tes\t0\t7\n");
        assert_eq!(read.open.as_deref(), Some("es"));
        assert_eq!(read.place("es").map(|place| place.paragraph), Some(7));
        assert_eq!(read.size, 100);
        assert!(!read.told);
    }

    #[test]
    fn removing_a_text_removes_its_place_and_closes_it() {
        let mut saved = saved();
        saved.open = Some("abc".to_owned());
        saved.place_mut("abc").part = 3;
        saved.forget("abc");
        assert!(saved.shelf.is_empty() && saved.open.is_none());
        assert!(saved.place("abc").is_none() && saved.place("fr").is_some());
    }

    #[test]
    fn the_size_of_the_text_stops_at_both_ends() {
        let mut saved = Saved {
            size: SIZES[0],
            ..Saved::default()
        };
        assert_eq!(saved.resized(false), None);
        assert_eq!(saved.resized(true), Some(SIZES[1]));
        saved.size = SIZES[SIZES.len() - 1];
        assert_eq!(saved.resized(true), None);
    }
}
