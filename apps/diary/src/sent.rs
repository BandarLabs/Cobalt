//! A diary sent from a computer with `kobo send`, brought into this one.
//!
//! Days that are empty here take what the file has for them. Days that
//! already have something written keep it: a diary is not a thing to be
//! written over by a file, and which of two entries is the better one is not
//! for the reader to guess.

use crate::book::{Book, Month, MAX_ENTRY};
use crate::dates::Leaf;
use crate::markdown;
use kobo_inbox::{Sent, MANIFEST, MAX_MANIFEST};
use kobo_sdk::{Context, ShelfDownload, ShelfProgress, StoreResult};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

/// The most a sent file may hold. Twenty years of long entries is under it.
pub const MAX_FILE: usize = 2 * 1024 * 1024;

type Entries = BTreeMap<(u16, Leaf), String>;

/// What bringing in one file did.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Added {
    pub title: String,
    /// Entries that were not here before.
    pub fresh: usize,
    /// Entries that are here already, word for word.
    pub same: usize,
    /// Days that have something else written already.
    pub kept: usize,
    /// Entries longer than the diary holds.
    pub long: usize,
    /// Entries with nowhere to go: a date still to come, a month that cannot
    /// be read, or a diary that is full.
    pub refused: usize,
    /// The months that changed, to be saved.
    pub changed: BTreeSet<Month>,
}

fn count(number: usize, one: &str, many: &str) -> String {
    if number == 1 {
        format!("1 {one}")
    } else {
        format!("{number} {many}")
    }
}

impl Added {
    /// What is said about it over the page.
    #[must_use]
    pub fn words(&self) -> String {
        let found = self.fresh + self.kept + self.long + self.refused;
        if found == 0 && self.same > 0 {
            return format!("Everything in {} is in your diary already.", self.title);
        }
        if found == 0 {
            return format!(
                "No entries found in {}. Each entry needs a line above it with its date, such as 25 December 2026.",
                self.title
            );
        }
        let mut words = format!(
            "Added {} from {}.",
            count(self.fresh, "entry", "entries"),
            self.title
        );
        if self.kept > 0 {
            words.push_str(&format!(
                " {} already had something else written and {} left alone.",
                count(self.kept, "day", "days"),
                if self.kept == 1 { "was" } else { "were" }
            ));
        }
        if self.long > 0 {
            words.push_str(&format!(
                " Left out {} longer than 1,500 characters.",
                count(self.long, "entry", "entries")
            ));
        }
        if self.refused > 0 {
            words.push_str(&format!(
                " Left out {} the diary has no place for.",
                count(self.refused, "entry", "entries")
            ));
        }
        words
    }
}

/// Puts `entries` into `book`, which has to have read every month they are in.
///
/// `last` is today: the diary has no place for a day that has not come.
pub fn merge(book: &mut Book, title: &str, entries: Entries, last: (u16, Leaf)) -> Added {
    let mut added = Added {
        title: title.to_owned(),
        ..Added::default()
    };
    for ((year, leaf), words) in entries {
        if words.chars().count() > MAX_ENTRY {
            added.long += 1;
        } else if (year, leaf) > last || !book.writable(Month::of(year, leaf)) {
            added.refused += 1;
        } else {
            match book.entry(year, leaf) {
                Some(there) if there == words => added.same += 1,
                Some(_) => added.kept += 1,
                None => {
                    if book.write(year, leaf, &words) {
                        added.fresh += 1;
                        added.changed.insert(Month::of(year, leaf));
                    }
                }
            }
        }
    }
    added
}

/// Where the file being brought in has got to.
#[derive(Debug, Default)]
enum Stage {
    #[default]
    Idle,
    List(ShelfDownload),
    File(Sent, ShelfDownload),
    /// Read, and waiting for the months it touches.
    Waiting(Sent, Entries),
    /// In the book, and waiting for the book to be saved.
    Saving(Sent),
}

#[derive(Debug, Default)]
pub struct Inbox {
    stage: Stage,
    files: VecDeque<Sent>,
}

impl Inbox {
    /// Reads the list of sent files again, unless one is being worked on.
    pub fn look(&mut self, context: &mut Context) {
        if matches!(self.stage, Stage::Idle) {
            let mut load = ShelfDownload::new(MANIFEST).at_most(MAX_MANIFEST);
            load.start(context);
            self.stage = Stage::List(load);
        }
    }

    fn next(&mut self, context: &mut Context) {
        self.stage = match self.files.pop_front() {
            Some(sent) => {
                let mut load = ShelfDownload::new(&sent.file).at_most(MAX_FILE);
                load.start(context);
                Stage::File(sent, load)
            }
            None => Stage::Idle,
        };
    }

    /// Feeds it one answer about the shelf. Returns whether the answer was
    /// for it.
    pub fn on_shelf(&mut self, context: &mut Context, name: &str, result: &StoreResult) -> bool {
        match std::mem::take(&mut self.stage) {
            Stage::List(mut load) if name == MANIFEST => match load.advance(context, result) {
                ShelfProgress::Moving { .. } | ShelfProgress::Elsewhere => {
                    self.stage = Stage::List(load);
                }
                ShelfProgress::Done => {
                    // A damaged list is set aside without a word: the next
                    // send writes a whole one.
                    self.files = kobo_inbox::decode(load.bytes()).unwrap_or_default().into();
                    self.next(context);
                }
                ShelfProgress::Failed(_) => {}
            },
            Stage::File(sent, mut load) if name == sent.file => {
                match load.advance(context, result) {
                    ShelfProgress::Moving { .. } | ShelfProgress::Elsewhere => {
                        self.stage = Stage::File(sent, load);
                    }
                    ShelfProgress::Done => {
                        let text = String::from_utf8_lossy(load.bytes());
                        let entries = markdown::read(text.trim_start_matches('\u{feff}'));
                        self.stage = Stage::Waiting(sent, entries);
                    }
                    // The list goes on naming a file after it has been taken
                    // in and removed, so a file that is not there is one
                    // that was finished with.
                    ShelfProgress::Failed(_) => self.next(context),
                }
            }
            other => {
                self.stage = other;
                return false;
            }
        }
        true
    }

    /// The months a file waiting to go in needs read first.
    pub fn needs(&self) -> BTreeSet<Month> {
        match &self.stage {
            Stage::Waiting(_, entries) => entries
                .keys()
                .map(|(year, leaf)| Month::of(*year, *leaf))
                .collect(),
            _ => BTreeSet::new(),
        }
    }

    /// Puts the waiting file into `book`, once its months have been read.
    pub fn put_in(&mut self, book: &mut Book, last: (u16, Leaf)) -> Option<Added> {
        if !matches!(self.stage, Stage::Waiting(..))
            || self.needs().into_iter().any(|month| !book.settled(month))
        {
            return None;
        }
        let Stage::Waiting(sent, entries) = std::mem::take(&mut self.stage) else {
            return None;
        };
        let added = merge(book, &sent.title, entries, last);
        self.stage = Stage::Saving(sent);
        Some(added)
    }

    /// Removes the file that was brought in, now that what it held is safe,
    /// and goes on to the next.
    pub fn saved(&mut self, context: &mut Context) {
        if let Stage::Saving(sent) = &self.stage {
            context.shelf().remove(&sent.file);
            self.next(context);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn leaf(month: u8, day: u8) -> Leaf {
        Leaf::new(month, day).expect("a day of the year")
    }

    const TODAY: (u16, Leaf) = (2026, Leaf { month: 12, day: 25 });

    #[test]
    fn a_sent_diary_fills_empty_days_and_leaves_written_ones() {
        let mut book = Book::default();
        book.write(2026, leaf(12, 24), "Mine");
        book.write(2026, leaf(12, 23), "Same");
        let entries = Entries::from([
            ((2025, leaf(12, 24)), "Last year".to_owned()),
            ((2026, leaf(12, 23)), "Same".to_owned()),
            ((2026, leaf(12, 24)), "Theirs".to_owned()),
            ((2026, leaf(12, 26)), "Tomorrow".to_owned()),
            ((2026, leaf(12, 1)), "x".repeat(MAX_ENTRY + 1)),
        ]);
        let added = merge(&mut book, "Old diary", entries, TODAY);
        assert_eq!(
            (added.fresh, added.kept, added.long, added.refused),
            (1, 1, 1, 1)
        );
        assert_eq!(book.entry(2026, leaf(12, 24)), Some("Mine"));
        assert_eq!(book.entry(2025, leaf(12, 24)), Some("Last year"));
        assert_eq!(book.entry(2026, leaf(12, 26)), None);
        assert_eq!(
            added.words(),
            "Added 1 entry from Old diary. 1 day already had something else written and was left alone. Left out 1 entry longer than 1,500 characters. Left out 1 entry the diary has no place for."
        );
        let again = Entries::from([((2025, leaf(12, 24)), "Last year".to_owned())]);
        assert_eq!(
            merge(&mut book, "Old diary", again, TODAY).words(),
            "Everything in Old diary is in your diary already."
        );
    }

    #[test]
    fn a_file_without_dates_says_what_it_lacks() {
        let added = merge(&mut Book::default(), "Notes", Entries::new(), TODAY);
        assert_eq!(
            added.words(),
            "No entries found in Notes. Each entry needs a line above it with its date, such as 25 December 2026."
        );
    }
}
