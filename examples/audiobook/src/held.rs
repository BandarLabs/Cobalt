//! What holding a finger on a book brings up, as a phone does: play it,
//! start it again, read about it, or take it off the reader.
//!
//! It goes by the book and never by its place. The list can change while the
//! menu is up, and what is deleted has to be what the menu named.

use super::classics::{classic_action, file_of, Wanted, CLASSICS, FREE};
use super::{
    action_id, play_action, size_on_disk, Audiobook, Context, Glyph, ScreenBuilder, Stage,
    NOW_PLAYING, SAMPLE,
};
use kobo_sdk::{ActionId, PictureLink};

const PLAY: &str = "held-play";
const OVER: &str = "held-over";
const GET: &str = "held-get";
const ABOUT: &str = "held-about";
const DELETE: &str = "held-delete";
const CONFIRM: &str = "held-confirm";
const KEEP: &str = "held-keep";

/// Where this application's own shelf is, as the runtime's listing says it.
pub const SHELF_FOLDER: &str = "0/Audiobooks/";

/// The menu, and the deletion that may come of it.
#[derive(Debug, Default)]
pub struct Held {
    /// Which book it is about: its identifier, or its file for one of ours
    /// that is not on the reader.
    id: Option<String>,
    /// Whether it has got as far as asking about a deletion.
    asking: bool,
    /// The parts of the page that can be held, as they were last drawn.
    pub links: Vec<PictureLink>,
}

/// The name this application's shelf has for a book, if the book is there.
///
/// Only such a book can be deleted here. One in another folder may have the
/// same file name, and its owner put it there with a computer.
fn on_our_shelf(id: &str) -> Option<&str> {
    id.strip_prefix("shelf:")
        .or_else(|| id.strip_prefix(SHELF_FOLDER))
        .filter(|name| kobo_sdk::is_valid_key(name))
}

/// The action holding a book of the laid out library raises.
pub fn holding(index: usize) -> String {
    format!("hold-{index}")
}

impl Audiobook {
    fn held_index(&self) -> Option<usize> {
        let id = self.held.id.as_deref()?;
        self.library.as_ref()?.iter().position(|book| book.id == id)
    }

    /// Which classic is held, if it is one that is not on the reader.
    fn held_classic(&self) -> Option<usize> {
        let id = self.held.id.as_deref()?;
        CLASSICS.iter().position(|classic| classic.file == id)
    }

    /// The screen with the menu over it, if a book is held.
    pub(super) fn under_held(&self, screen: ScreenBuilder) -> ScreenBuilder {
        let Some(id) = self.held.id.as_deref() else {
            return screen;
        };
        let (title, items) = if let Some(index) = self.held_index() {
            let Some(book) = self.library.as_ref().and_then(|books| books.get(index)) else {
                return screen;
            };
            let title = self.title_of(book);
            if self.held.asking {
                return screen.confirm(
                    format!("Delete {title}?"),
                    format!(
                        "This frees {} on this reader. This cannot be undone.",
                        size_on_disk(book.bytes)
                    ),
                    (CONFIRM, "Delete"),
                    (KEEP, "Keep"),
                );
            }
            let mut items = vec![(PLAY, "Play".to_owned(), Glyph::Play)];
            if self.where_in(id).is_some_and(|(at, _)| at > 0) {
                items.push((OVER, "Play from the beginning".to_owned(), Glyph::Refresh));
            }
            if on_our_shelf(id).is_some() {
                items.push((DELETE, "Delete".to_owned(), Glyph::Trash));
            }
            (title, items)
        } else if let Some(nth) = self.held_classic() {
            let classic = &CLASSICS[nth];
            let size = size_on_disk(u64::from(classic.bytes));
            let mut items = vec![(ABOUT, "About this book".to_owned(), Glyph::Book)];
            if self.getting.is_none() {
                items.insert(0, (GET, format!("Download, {size}"), Glyph::Download));
            }
            (classic.title.to_owned(), items)
        } else if id == FREE.file {
            let play = vec![(PLAY, "Play".to_owned(), Glyph::Play)];
            (FREE.title.to_owned(), play)
        } else {
            return screen;
        };
        screen.modal(title, |dialog| {
            dialog.rows(
                items
                    .into_iter()
                    .map(|(name, label, glyph)| (name, label, "", glyph)),
            )
        })
    }

    /// Everything a hold and its menu do. Returns whether `action` was one of
    /// their own.
    pub(super) fn held_action(&mut self, context: &mut Context, action: ActionId) -> bool {
        if self.stage != Stage::Library {
            return false;
        }
        if let Some(id) = self.book_held(action) {
            self.held.id = Some(id);
            self.held.asking = false;
            self.show(context);
            return true;
        }
        let Some(id) = self.held.id.clone() else {
            return false;
        };
        if action == action_id(DELETE) {
            self.held.asking = true;
            self.show(context);
            return true;
        }
        let (index, classic) = (self.held_index(), self.held_classic());
        self.held.id = None;
        self.held.asking = false;
        if action == action_id(PLAY) || action == action_id(OVER) {
            let Some(index) = index else {
                self.play_sample(context);
                self.show(context);
                return true;
            };
            if action == action_id(OVER) {
                self.quiet(context, &id);
                self.move_place(context, &id, 0);
            }
            if self.is_playing(&id) {
                self.stage = Stage::Player;
            } else {
                self.play(context, index);
            }
        } else if let (true, Some(nth)) = (action == action_id(GET), classic) {
            self.remember_way_back();
            self.stage = Stage::Classic(nth);
            self.get(context, Wanted::classic(nth));
        } else if let (true, Some(nth)) = (action == action_id(ABOUT), classic) {
            self.open_classic(context, nth);
            return true;
        } else if let (true, Some(_)) = (action == action_id(CONFIRM), index) {
            if let Some(name) = on_our_shelf(&id) {
                self.quiet(context, &id);
                context.shelf().remove(name);
                context.device().list_audio();
            }
        }
        // Anything else puts the menu away, as a tap beside it does.
        self.show(context);
        true
    }

    /// Lets go of a book that is loaded, so that nothing reads it any more.
    fn quiet(&mut self, context: &mut Context, id: &str) {
        if self.is_playing(id) {
            context.device().stop_audio();
            self.player = None;
            self.playing = None;
        }
    }

    /// The book a finger is held on.
    fn book_held(&self, action: ActionId) -> Option<String> {
        let books = self.library.as_deref().unwrap_or_default();
        let Some((x, y)) = action.picture_hold() else {
            return (0..books.len())
                .find(|index| action == action_id(&holding(*index)))
                .map(|index| books[index].id.clone());
        };
        // What is over another comes after it. A finger on a control of the
        // book across the top is on that book, whose block comes first.
        let on = |link: &&PictureLink| {
            (link.x..link.x + link.width).contains(&x)
                && (link.y..link.y + link.height).contains(&y)
        };
        let action = self.held.links.iter().find(on)?.action;
        books
            .iter()
            .enumerate()
            .find(|(index, book)| {
                action == action_id(&play_action(*index))
                    || (action == action_id(NOW_PLAYING) && self.is_playing(&book.id))
            })
            .map(|(_, book)| book.id.clone())
            .or_else(|| {
                (0..CLASSICS.len())
                    .find(|nth| action == action_id(&classic_action(*nth)))
                    .map(|nth| CLASSICS[nth].file.to_owned())
            })
            .or_else(|| (action == action_id(SAMPLE)).then(|| FREE.file.to_owned()))
    }

    /// Forgets which book was held, for one that is no longer there.
    pub(super) fn let_go_of_missing(&mut self) {
        let gone = self.held.id.as_deref().is_some_and(|id| {
            self.held_index().is_none() && self.held_classic().is_none() && file_of(id) != FREE.file
        });
        if gone {
            self.held.id = None;
            self.held.asking = false;
        }
    }
}

#[cfg(test)]
#[path = "held_tests.rs"]
mod tests;
