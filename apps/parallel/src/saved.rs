//! What is kept between one opening of the app and the next: the place in
//! each book, how the page is set, and the books the owner sent.
//!
//! One line for each thing, with tabs between its fields. A line that is not
//! understood is passed over and a field that is missing has its ordinary
//! value, so a file written by an earlier version reads as far as it goes and
//! one from a later version loses only what this one cannot use.

use crate::page::{Layout, Place};
use kobo_ui::TextScale;

pub const KEY: &str = "parallel";

const MAX_BOOKS: usize = 200;

/// Where the owner is in one book.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Reading {
    pub id: String,
    /// How many pairs the book had when this was written. A new edition of a
    /// bundled book moves every place in it.
    pub size: usize,
    pub place: Place,
    /// Whether the two languages have changed places.
    pub swapped: bool,
    /// Whether the last page is the one that was open.
    pub ended: bool,
}

impl Reading {
    /// Fits the place to the book as it is now.
    pub fn fit(&mut self, size: usize) {
        if self.size != size && self.size > 0 {
            self.place = Place::at(self.place.pair.saturating_mul(size) / self.size);
        }
        self.size = size;
        self.place.pair = self.place.pair.min(size.saturating_sub(1));
    }

    /// How far through the book the page is, in hundredths.
    pub fn percent(&self) -> usize {
        if self.ended {
            return 100;
        }
        self.place.pair.saturating_mul(100) / self.size.max(1)
    }
}

/// A book the owner sent, kept on the shelf under `id`.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Own {
    pub id: String,
    /// The digest of the file it came from, so the same file is not added
    /// twice.
    pub source: String,
    pub title: String,
    pub about: String,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Saved {
    pub scale: TextScale,
    pub layout: Layout,
    /// The book that was open.
    pub open: Option<String>,
    pub readings: Vec<Reading>,
    pub shelf: Vec<Own>,
}

fn clean(text: &str) -> String {
    text.replace(['\t', '\n', '\r'], " ")
}

impl Saved {
    pub fn encode(&self) -> Vec<u8> {
        use std::fmt::Write as _;
        let mut out = String::from("parallel\t1\n");
        let _ = writeln!(out, "size\t{}", self.scale.percent());
        let _ = writeln!(out, "layout\t{}", self.layout.name());
        if let Some(open) = &self.open {
            let _ = writeln!(out, "open\t{open}");
        }
        for own in &self.shelf {
            let _ = writeln!(
                out,
                "own\t{}\t{}\t{}\t{}",
                own.id,
                own.source,
                clean(&own.title),
                clean(&own.about)
            );
        }
        for reading in &self.readings {
            let _ = writeln!(
                out,
                "place\t{}\t{}\t{}\t{}\t{}\t{}",
                reading.id,
                reading.size,
                reading.place.pair,
                reading.place.line,
                if reading.swapped { "swapped" } else { "-" },
                if reading.ended { "end" } else { "-" }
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
                    if let Some(scale) = TextScale::from_name(&next()) {
                        saved.scale = scale;
                    }
                }
                "layout" => {
                    let name = next();
                    if let Some(layout) = Layout::ALL.into_iter().find(|one| one.name() == name) {
                        saved.layout = layout;
                    }
                }
                "open" => saved.open = Some(next()).filter(|id| !id.is_empty()),
                "own" if saved.shelf.len() < MAX_BOOKS => {
                    let own = Own {
                        id: next(),
                        source: next(),
                        title: next(),
                        about: next(),
                    };
                    if !own.id.is_empty() && !own.title.is_empty() {
                        saved.shelf.push(own);
                    }
                }
                "place" if saved.readings.len() < MAX_BOOKS => {
                    let reading = Reading {
                        id: next(),
                        size: next().parse().unwrap_or(0),
                        place: Place {
                            pair: next().parse().unwrap_or(0),
                            line: next().parse().unwrap_or(0),
                        },
                        swapped: next() == "swapped",
                        ended: next() == "end",
                    };
                    if !reading.id.is_empty() {
                        saved.readings.push(reading);
                    }
                }
                _ => {}
            }
        }
        saved
    }

    pub fn reading(&self, id: &str) -> Option<&Reading> {
        self.readings.iter().find(|reading| reading.id == id)
    }

    /// The place kept for a book, made if it is new.
    pub fn reading_mut(&mut self, id: &str) -> &mut Reading {
        let known = self.readings.iter().position(|reading| reading.id == id);
        let index = known.unwrap_or_else(|| {
            self.readings.push(Reading {
                id: id.to_owned(),
                ..Reading::default()
            });
            self.readings.len() - 1
        });
        &mut self.readings[index]
    }

    pub fn forget(&mut self, id: &str) {
        self.readings.retain(|reading| reading.id != id);
        self.shelf.retain(|own| own.id != id);
        if self.open.as_deref() == Some(id) {
            self.open = None;
        }
    }
}
