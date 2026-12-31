//! What this leaves for Home: the book to go back to, in words, and its
//! cover.
//!
//! Home shows it and cannot ask for it, so it is written down here whenever
//! it changes and nothing is in the middle of happening: at a pause, on the
//! way out of a book, and once the reader has said what books it has. Never
//! while a book plays, or the card would be written to all evening for a page
//! nobody is looking at.

use super::classics::FREE;
use super::shelf::{cover_of_ours, thousandths};
use super::{action_id, same_book, span, Audiobook, Context, Stage, NO_TABS, TABS_KEY};
use kobo_sdk::on_home::{self, OnHome};
use kobo_sdk::places::{LibraryTabs, AUDIOBOOKS};
use kobo_sdk::{Place, StoreResult};

/// What Home calls the first of the things left for it.
const LEFT_AT_HOME: &str = "home-0";

/// Whose cover is in the store.
#[derive(Debug, Default, Eq, PartialEq)]
enum Whose {
    /// It has not been read yet.
    #[default]
    Unread,
    Nobodys,
    Book(String),
}

/// What is known of what was left last.
#[derive(Debug, Default)]
pub struct Left {
    /// Whether the places of the books have been read, without which every
    /// book looks as if it was never opened.
    places: bool,
    /// The words as they are in the store, once that has been read.
    words: Option<Vec<u8>>,
    cover: Whose,
    /// Whether Home asked for what was left, until the store says what that
    /// is.
    asked: bool,
}

impl Left {
    pub fn places_read(&mut self) {
        self.places = true;
    }
}

impl Audiobook {
    pub(super) fn load_left(context: &mut Context) {
        context.store().load(on_home::WORDS);
        context.store().load(on_home::cover_key(0));
    }

    /// The tabs Library had when it last led here.
    pub(super) fn tabs_read(&mut self, context: &mut Context, value: Option<&[u8]>) {
        let kept = value
            .and_then(|value| std::str::from_utf8(value).ok())
            .and_then(LibraryTabs::of);
        // What Library has said since is newer than what was kept.
        if let Some(tabs) = kept.filter(|_| self.tabs == NO_TABS) {
            self.tabs = tabs;
            self.came_in(context);
        }
    }

    /// The book to go back to: the last one heard that has an end still to
    /// come, or the one that comes with the application where nothing was
    /// heard yet. None once everything heard is finished.
    fn to_go_back_to(&self) -> Option<OnHome> {
        let books = self.library.as_ref()?;
        let listed = |id: &str| books.iter().find(|book| same_book(&book.id, id));
        let heard = self
            .places
            .iter()
            .filter(|place| !place.finished && place.last_played > 0 && place.duration_ms > 0)
            .filter_map(|place| Some((place, listed(&place.id)?)))
            .max_by_key(|(place, _)| place.last_played);
        if let Some((place, book)) = heard {
            let left = place.duration_ms.saturating_sub(place.position_ms);
            return Some(OnHome {
                id: book.id.clone(),
                title: self.title_of(book),
                author: self.author_of(&book.id),
                state: format!("{} left", span(left)),
                read: Some(thousandths(place.position_ms, place.duration_ms)),
                opened: place.last_played,
            });
        }
        if self.places.iter().any(|place| place.last_played > 0) {
            return None;
        }
        let here = books
            .iter()
            .find(|book| super::classics::file_of(&book.id) == FREE.file);
        Some(OnHome {
            id: here.map_or_else(|| FREE.file.to_owned(), |book| book.id.clone()),
            title: FREE.title.to_owned(),
            author: FREE.author.to_owned(),
            state: FREE.length.to_owned(),
            read: None,
            opened: 0,
        })
    }

    /// Leaves what there is to go back to, as far as it is not there already.
    pub(super) fn leave_for_home(&mut self, context: &mut Context) {
        let known =
            self.left.places && self.left.words.is_some() && self.left.cover != Whose::Unread;
        if !known || self.library.is_none() || self.shelf_unreadable {
            return;
        }
        let back = self.to_go_back_to();
        let words = OnHome::encode_all(back.as_slice());
        if self.left.words.as_ref() != Some(&words) {
            context.store().save(on_home::WORDS, words.clone());
            self.left.words = Some(words);
        }
        let Some(book) = back else { return };
        if matches!(&self.left.cover, Whose::Book(id) if *id == book.id) {
            return;
        }
        let ours = if self.art_kept(&book.id).is_none() {
            cover_of_ours(&book.id, context.panel_shows_colour())
        } else {
            None
        };
        let bytes = self.art_kept(&book.id).or(ours.as_ref()).and_then(|cover| {
            on_home::encode_cover(
                &book.id,
                (cover.width, cover.height),
                &cover.grey,
                cover.colour.as_deref(),
            )
        });
        // One with no cover yet may have one as soon as it is opened.
        if let Some(bytes) = bytes {
            context.store().save(on_home::cover_key(0), bytes);
            self.left.cover = Whose::Book(book.id);
        }
    }

    /// Takes back what was left. Says whether that is what it was.
    pub(super) fn left_loaded(&mut self, context: &mut Context, result: &StoreResult) -> bool {
        let StoreResult::Loaded { key, value } = result else {
            return false;
        };
        if key == TABS_KEY {
            self.tabs_read(context, value.as_deref());
            return true;
        }
        let value = value.as_deref().unwrap_or_default();
        let named = |words: &[u8]| OnHome::decode_all(words).into_iter().next();
        if *key == on_home::cover_key(0) {
            let whose = self.left.words.as_deref().and_then(named);
            self.left.cover = whose
                .map(|book| book.id)
                .filter(|id| on_home::decode_cover(id, value).is_some())
                .map_or(Whose::Nobodys, Whose::Book);
            self.leave_for_home(context);
            return true;
        }
        if key != on_home::WORDS {
            return false;
        }
        if self.left.words.is_none() {
            self.left.words = Some(value.to_vec());
        }
        if std::mem::take(&mut self.left.asked) {
            if let Some(book) = named(value) {
                self.pending_open = Some(book.id);
                context.device().list_audio();
            }
        }
        true
    }

    /// Goes where Home, or another place on the bar, sent somebody.
    pub(super) fn go_to(&mut self, context: &mut Context, place: &str) {
        if let Some(tabs) = LibraryTabs::of(place) {
            // Kept for when the books are come to from Home, which cannot say.
            if self.tabs != tabs {
                self.tabs = tabs;
                context.store().save(TABS_KEY, tabs.page().into_bytes());
                self.show(context);
            }
        }
        if self.go_to_the_books(context) && place == LEFT_AT_HOME {
            self.left.asked = true;
            self.sent = true;
            context.store().load(on_home::WORDS);
        }
    }

    /// The first page of the library, from wherever this is. Says whether it
    /// went: a book being made is paid for as it goes, and is not put down
    /// for a tap somewhere else.
    fn go_to_the_books(&mut self, context: &mut Context) -> bool {
        match self.stage {
            Stage::Setup
            | Stage::Research
            | Stage::Write
            | Stage::Narrate
            | Stage::Restore
            | Stage::Package
            | Stage::Save => return false,
            Stage::Player => self.leave_player(context),
            // What was typed is still there on the way back to it.
            Stage::Compose | Stage::Keys | Stage::Confirm => {
                self.entry.close();
                self.open_library(context);
            }
            Stage::Library
            | Stage::Classic(_)
            | Stage::Add
            | Stage::Results
            | Stage::Found
            | Stage::Failed => {
                self.reset();
                self.open_library(context);
            }
        }
        if self.page > 0 {
            self.page = 0;
            self.show(context);
        }
        true
    }

    /// A tap on the bar along the foot. Says whether it was one.
    pub(super) fn on_place(&mut self, context: &mut Context, action: kobo_sdk::ActionId) -> bool {
        match Place::tapped(action) {
            Some(place) => place.open(context),
            None if action == action_id(AUDIOBOOKS) => {
                self.go_to_the_books(context);
            }
            None => return self.tabs.open_books(context, action),
        }
        true
    }

    /// The same for the book that is waited for, which is then waited for no
    /// longer.
    pub(super) fn open_pending(&mut self, context: &mut Context) -> bool {
        self.pending_open
            .take()
            .is_some_and(|id| self.open_asked(context, &id))
    }

    /// Something the library says has come in from the store.
    pub(super) fn came_in(&mut self, context: &mut Context) {
        self.leave_for_home(context);
        if self.stage.lists_books() {
            self.show(context);
        }
    }

    /// Opens the book that was asked for before the reader had said what is
    /// on it. Says whether there is such a book.
    pub(super) fn open_asked(&mut self, context: &mut Context, id: &str) -> bool {
        let index = self
            .library
            .as_ref()
            .and_then(|books| books.iter().position(|book| same_book(&book.id, id)));
        if let Some(index) = index {
            if self.is_playing(id) {
                self.stage = Stage::Player;
            } else {
                self.play(context, index);
            }
        } else if id == FREE.file {
            self.play_sample(context);
        } else {
            return false;
        }
        self.show(context);
        true
    }
}

#[cfg(test)]
#[path = "home_tests.rs"]
mod tests;
