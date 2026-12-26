//! What is kept between one opening of the app and the next: the place in
//! each play, the part, and the lines to go over again.
//!
//! One line for each thing, with tabs between its fields. A line that is not
//! understood is passed over and a field that is missing has its ordinary
//! value, so a file written by an earlier version reads as far as it goes and
//! one from a later version loses only what this one cannot use.

use crate::hall::{Company, Span, MOST_ACTORS};
use crate::page::View;
use kobo_ui::TextScale;
use std::collections::BTreeSet;

pub const KEY: &str = "plays";

/// The most lines kept to go over again in one play. The longest part here
/// has some eight hundred.
const MAX_AGAIN: usize = 2_000;
const MAX_PLAYS: usize = 400;

/// Where the owner is in one play.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Place {
    pub id: String,
    /// The length of the play's text when this was written. A new edition of
    /// a bundled play moves every place in it.
    pub size: u32,
    pub at: u32,
    pub view: View,
    pub part: String,
    /// The line being learned, when that is what was open.
    pub learning: Option<u32>,
    pub again: BTreeSet<u32>,
    /// The bytes it is from, when one scene for two or one speech is being
    /// learned and not a whole scene.
    pub range: Option<(u32, u32)>,
}

impl Place {
    /// Fits the place to the play as it is now.
    pub fn fit(&mut self, size: u32) {
        if self.size != size && self.size > 0 {
            let moved = u64::from(self.at) * u64::from(size) / u64::from(self.size);
            self.at = u32::try_from(moved).unwrap_or(0);
            // A line is marked by the byte it starts at, and there is no
            // telling which line that byte is in now.
            self.again.clear();
            self.learning = None;
            self.range = None;
        }
        self.size = size;
        self.at = self.at.min(size);
    }
}

/// A play the owner sent, kept on the shelf under `id`.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Own {
    pub id: String,
    /// The digest of the file it came from, so the same file is not added
    /// twice.
    pub source: String,
    pub title: String,
    pub author: String,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Saved {
    pub scale: TextScale,
    /// The play that was open.
    pub open: Option<String>,
    pub places: Vec<Place>,
    pub shelf: Vec<Own>,
    /// The play that was read last, open or not.
    pub last: Option<String>,
    /// The plays that were fetched and are on the shelf, the newest first.
    pub kept: Vec<String>,
    /// The company that plays were last looked for.
    pub company: Company,
}

fn clean(text: &str) -> String {
    text.replace(['\t', '\n', '\r'], " ")
}

impl Saved {
    pub fn encode(&self) -> Vec<u8> {
        use std::fmt::Write as _;
        let mut out = String::from("plays\t1\n");
        let _ = writeln!(out, "size\t{}", self.scale.percent());
        if let Some(open) = &self.open {
            let _ = writeln!(out, "open\t{open}");
        }
        if let Some(last) = &self.last {
            let _ = writeln!(out, "last\t{last}");
        }
        let company = self.company;
        let _ = writeln!(
            out,
            "company\t{}\t{}\t{}\t{}",
            company.men, company.women, company.span.0, company.kind
        );
        for kept in &self.kept {
            let _ = writeln!(out, "kept\t{kept}");
        }
        for own in &self.shelf {
            let _ = writeln!(
                out,
                "own\t{}\t{}\t{}\t{}",
                own.id,
                own.source,
                clean(&own.title),
                clean(&own.author)
            );
        }
        for place in &self.places {
            let view = match place.view {
                View::Whole => "whole",
                View::Mine => "mine",
            };
            let learning = place
                .learning
                .map_or_else(|| "-".to_owned(), |at| at.to_string());
            let range = place
                .range
                .map_or_else(|| "-".to_owned(), |(from, to)| format!("{from}-{to}"));
            let again: Vec<String> = place.again.iter().map(u32::to_string).collect();
            let _ = writeln!(
                out,
                "place\t{}\t{}\t{}\t{view}\t{}\t{learning}\t{}\t{range}",
                place.id,
                place.size,
                place.at,
                clean(&place.part),
                again.join(",")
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
                "open" => saved.open = Some(next()).filter(|id| !id.is_empty()),
                "last" => saved.last = Some(next()).filter(|id| !id.is_empty()),
                "kept" if saved.kept.len() < MAX_PLAYS => {
                    let id = next();
                    if !id.is_empty() {
                        saved.kept.push(id);
                    }
                }
                "company" => {
                    let mut number =
                        |most: usize| next().parse::<usize>().map_or(0, |number| number.min(most));
                    saved.company = Company {
                        men: number(MOST_ACTORS),
                        women: number(MOST_ACTORS),
                        span: Span(number(4)),
                        kind: number(4),
                    };
                }
                "own" if saved.shelf.len() < MAX_PLAYS => {
                    let own = Own {
                        id: next(),
                        source: next(),
                        title: next(),
                        author: next(),
                    };
                    if !own.id.is_empty() && !own.title.is_empty() {
                        saved.shelf.push(own);
                    }
                }
                "place" if saved.places.len() < MAX_PLAYS => {
                    let place = Place {
                        id: next(),
                        size: next().parse().unwrap_or(0),
                        at: next().parse().unwrap_or(0),
                        view: if next() == "mine" {
                            View::Mine
                        } else {
                            View::Whole
                        },
                        part: next(),
                        learning: next().parse().ok(),
                        again: next()
                            .split(',')
                            .filter_map(|at| at.parse().ok())
                            .take(MAX_AGAIN)
                            .collect(),
                        range: next()
                            .split_once('-')
                            .and_then(|(from, to)| Some((from.parse().ok()?, to.parse().ok()?))),
                    };
                    if !place.id.is_empty() {
                        saved.places.push(place);
                    }
                }
                _ => {}
            }
        }
        // Earlier versions kept no more than the play that was open.
        if saved.last.is_none() {
            saved.last = saved
                .open
                .clone()
                .or_else(|| saved.places.last().map(|place| place.id.clone()));
        }
        saved
    }

    /// Notes that a play is on the shelf.
    pub fn keep(&mut self, id: &str) {
        self.kept.retain(|kept| kept != id);
        self.kept.insert(0, id.to_owned());
    }

    pub fn place(&self, id: &str) -> Option<&Place> {
        self.places.iter().find(|place| place.id == id)
    }

    /// The place kept for a play, made if it is new.
    pub fn place_mut(&mut self, id: &str) -> &mut Place {
        let known = self.places.iter().position(|place| place.id == id);
        let index = known.unwrap_or_else(|| {
            self.places.push(Place {
                id: id.to_owned(),
                ..Place::default()
            });
            self.places.len() - 1
        });
        &mut self.places[index]
    }

    pub fn forget(&mut self, id: &str) {
        self.places.retain(|place| place.id != id);
        self.shelf.retain(|own| own.id != id);
        self.kept.retain(|kept| kept != id);
        if self.last.as_deref() == Some(id) {
            self.last = None;
        }
        if self.open.as_deref() == Some(id) {
            self.open = None;
        }
    }
}
