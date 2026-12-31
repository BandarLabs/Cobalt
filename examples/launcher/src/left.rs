//! What Books and Audiobooks left for Home to show, and what stands in its
//! place on a reader where there is nothing yet.

use crate::landing::{Covers, Stands, Thing};
use crate::{opening, Cover};
use kobo_sdk::on_home::{self, OnHome};
use kobo_sdk::{Context, Glyph, StoreResult};
use kobo_ui::cover_ground;
use std::collections::{BTreeMap, BTreeSet};

const BOOKS: &str = "books";
const AUDIO: &str = "audiobook";
/// Opens Gutenbird's own page in the Store where it is not installed.
pub const CLASSICS: &str = "home-classics";
/// The same for the browser, which is where an article is saved from.
pub const SAVING: &str = "home-saving";
/// Opens the audiobooks, at the one that comes with them.
pub const AUDIOBOOKS: &str = "home-audiobooks";
/// The audiobook that comes with Cobalt, and its picture.
const SAMPLE: &str = "sample";
const SAMPLE_COVER: &[u8] = include_bytes!("../../audiobook/assets/the-gift-of-the-magi.jpg");

#[derive(Debug, Default)]
pub struct Left {
    things: BTreeMap<&'static str, Vec<OnHome>>,
    pub covers: Covers,
    /// Whose cover each one is.
    of: BTreeMap<String, String>,
    /// What was asked and has not been answered.
    waiting: BTreeSet<String>,
}

impl Left {
    /// Asks for what was left, which may be other than it was.
    pub fn ask(&mut self, context: &mut Context) {
        for app in [BOOKS, AUDIO] {
            if let Some(key) = on_home::asked(app) {
                context.store().load(key.clone());
                self.waiting.insert(key);
            }
        }
    }

    /// With one book, `read` of it out of a thousand.
    #[cfg(test)]
    pub fn with_book(read: Option<u16>) -> Self {
        let book = OnHome {
            id: "0/emma.epub".to_owned(),
            title: "Emma".to_owned(),
            author: "Jane Austen".to_owned(),
            state: "Page 12 of 400".to_owned(),
            read,
            opened: 0,
        };
        Self {
            things: BTreeMap::from([(BOOKS, vec![book])]),
            ..Self::default()
        }
    }

    pub fn is_here(&self) -> bool {
        self.waiting.is_empty()
    }

    /// Takes in an answer. Returns whether it was one to something asked here.
    pub fn answered(&mut self, context: &mut Context, key: &str, result: &StoreResult) -> bool {
        if !self.waiting.remove(key) {
            return false;
        }
        let value = match result {
            StoreResult::Loaded { value, .. } => value.as_deref(),
            _ => None,
        };
        if let Some(app) = [BOOKS, AUDIO]
            .into_iter()
            .find(|app| on_home::asked(app).as_deref() == Some(key))
        {
            let things = value.map(OnHome::decode_all).unwrap_or_default();
            for (nth, thing) in things.iter().enumerate() {
                let Some(cover) = on_home::asked_cover(app, nth) else {
                    continue;
                };
                if self.of.get(&cover) != Some(&thing.id) || !self.covers.contains_key(&cover) {
                    self.covers.remove(&cover);
                    self.of.insert(cover.clone(), thing.id.clone());
                    context.store().load(cover.clone());
                    self.waiting.insert(cover);
                }
            }
            self.things.insert(app, things);
        } else if let Some(cover) = self
            .of
            .get(key)
            .zip(value)
            .and_then(|(id, bytes)| on_home::decode_cover(id, bytes))
        {
            self.covers.insert(key.to_owned(), Cover::from(cover));
        }
        true
    }

    fn thing(&self, app: &'static str, nth: usize) -> Option<Thing> {
        let left = self.things.get(app)?.get(nth)?;
        let cover = on_home::asked_cover(app, nth).filter(|cover| self.covers.contains_key(cover));
        let going = left.read.is_some_and(|read| (1..1000).contains(&read));
        Some(Thing {
            cover,
            stands: match (app, nth) {
                (AUDIO, _) => Stands::Glyph(Glyph::Headphones),
                (_, 0) => {
                    Stands::Jacket(cover_ground(&left.id, false), cover_ground(&left.id, true))
                }
                _ => Stands::Glyph(Glyph::News),
            },
            why: match (app, going) {
                (AUDIO, true) => "Continue listening",
                (AUDIO, false) => "Already on your Kobo",
                (_, true) => "Continue reading",
                (_, false) => "In your library",
            },
            title: on_home::readable_title(&left.title),
            author: left.author.clone(),
            state: left.state.clone(),
            read: left.read,
            action: action(app, nth),
        })
    }

    /// The book somebody is in the middle of.
    pub fn going(&self) -> Option<Thing> {
        self.thing(BOOKS, 0)
            .filter(|book| book.read.is_some_and(|read| read < 1000))
    }

    /// Everything else there is to open, what matters most first. `here` says
    /// whether an app is on this reader.
    pub fn others(
        &mut self,
        colour: bool,
        plays_audio: bool,
        here: impl Fn(&str) -> bool,
    ) -> Vec<Thing> {
        let mut others: Vec<Thing> = (0..on_home::MOST)
            .filter_map(|nth| self.thing(BOOKS, nth))
            .filter(|book| book.read.is_none_or(|read| read == 1000))
            .collect();
        if plays_audio {
            others.extend(
                self.thing(AUDIO, 0)
                    .or_else(|| self.sample(colour, here(AUDIO))),
            );
        }
        let start = |title: &str, state: &str, glyph, app: &str, away: &str| Thing {
            cover: None,
            stands: Stands::Glyph(glyph),
            why: "",
            title: title.to_owned(),
            author: String::new(),
            state: state.to_owned(),
            read: None,
            action: if here(app) {
                opening(app)
            } else {
                away.to_owned()
            },
        };
        others.push(start(
            "Free classics to download",
            "Project Gutenberg",
            Glyph::Books,
            "gutenbird",
            CLASSICS,
        ));
        others.push(start(
            "Save articles to read later",
            "In Browse",
            Glyph::News,
            "browser",
            SAVING,
        ));
        others
    }

    fn sample(&mut self, colour: bool, here: bool) -> Option<Thing> {
        if !self.covers.contains_key(SAMPLE) {
            let picture = if colour {
                kobo_image::decode_colour(SAMPLE_COVER)
            } else {
                kobo_image::decode(SAMPLE_COVER)
            }
            .ok()?;
            self.covers.insert(SAMPLE.to_owned(), Cover::from(picture));
        }
        Some(Thing {
            cover: Some(SAMPLE.to_owned()),
            stands: Stands::Glyph(Glyph::Headphones),
            why: if here {
                "Already on your Kobo"
            } else {
                "Comes with Audiobooks"
            },
            title: "The Gift of the Magi".to_owned(),
            author: "O. Henry".to_owned(),
            state: "Audiobook, 13 min".to_owned(),
            read: None,
            action: AUDIOBOOKS.to_owned(),
        })
    }
}

fn action(app: &str, nth: usize) -> String {
    format!("left-{app}-{nth}")
}

/// The application a tap goes back to, and which of its things.
pub fn tapped(tap: kobo_sdk::ActionId) -> Option<(&'static str, String)> {
    [BOOKS, AUDIO].into_iter().find_map(|app| {
        (0..on_home::MOST)
            .find(|nth| tap == kobo_sdk::action_id(&action(app, *nth)))
            .map(|nth| (app, format!("home-{nth}")))
    })
}
