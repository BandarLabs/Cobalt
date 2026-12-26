//! Lists sent from the computer with `kobo send FILE --to readinglog`.
//!
//! A file is read as it comes off the shelf, shown as a count of what it
//! holds, and added only when the owner says so. It is deleted after every
//! record it changed has been written, never before.

use super::{App, View};
use crate::import::{Count, Import, Source};
use crate::keep::Record;
use crate::log::counted;
use kobo_inbox::Sent;
use kobo_sdk::{
    action_id, ActionId, Context, ShelfDownload, ShelfProgress, StoreError, StoreResult,
};
use std::collections::{BTreeSet, VecDeque};

/// The largest export the app takes, which the manifest promises the
/// computer.
const MAX_FILE: usize = 4 * 1024 * 1024;

#[derive(Debug, Default)]
pub enum Stage {
    #[default]
    Nothing,
    /// Reading the list of what was sent.
    List(ShelfDownload),
    /// Reading a file, of which the import has had the first `fed` bytes.
    File {
        sent: Sent,
        load: ShelfDownload,
        import: Box<Import>,
        fed: usize,
    },
    /// Read, and waiting for the owner to say what to do with it.
    Ready {
        sent: Sent,
        import: Box<Import>,
        paper_only: bool,
        count: Count,
    },
    /// Not a list this app can read.
    Broken { sent: Sent, why: String },
    /// In the log, and waiting for the last record to be written.
    Saving(Sent),
}

#[derive(Debug, Default)]
pub struct Inbox {
    pub stage: Stage,
    waiting: VecDeque<Sent>,
    /// Files the owner put off, which are not brought up again until they
    /// ask or the app is opened again.
    later: BTreeSet<String>,
}

impl Inbox {
    /// Whether there is something here for the owner to decide.
    pub const fn wants_an_answer(&self) -> bool {
        matches!(self.stage, Stage::Ready { .. } | Stage::Broken { .. })
    }
}

fn plural(count: usize, one: &str) -> String {
    counted(u32::try_from(count).unwrap_or(u32::MAX), one)
}

impl App {
    /// Looks for files sent since the last time.
    ///
    /// Only once the log is whole, because what a file would add depends on
    /// what is already there.
    pub(super) fn look_for_sent(&mut self, context: &mut Context) {
        if !self.is_ready() || !matches!(self.sent.stage, Stage::Nothing) {
            return;
        }
        let mut load = ShelfDownload::new(kobo_inbox::MANIFEST).at_most(kobo_inbox::MAX_MANIFEST);
        load.start(context);
        self.sent.stage = Stage::List(load);
    }

    fn open_next_sent(&mut self, context: &mut Context) {
        self.sent.stage = Stage::Nothing;
        while let Some(sent) = self.sent.waiting.pop_front() {
            if self.sent.later.contains(&sent.file) {
                continue;
            }
            let mut load = ShelfDownload::new(&sent.file).at_most(MAX_FILE);
            load.start(context);
            self.sent.stage = Stage::File {
                sent,
                load,
                import: Box::default(),
                fed: 0,
            };
            return;
        }
    }

    /// Takes a piece of the list or of a file. Returns whether the screen
    /// has something new to show.
    pub(super) fn advance_sent(
        &mut self,
        context: &mut Context,
        name: &str,
        result: &StoreResult,
    ) -> bool {
        match std::mem::take(&mut self.sent.stage) {
            Stage::List(mut load) if load.name() == name => match load.advance(context, result) {
                ShelfProgress::Done => {
                    // A damaged list says nothing the owner could act on, and
                    // the next send writes a whole one.
                    self.sent.waiting = kobo_inbox::decode(&load.take()).unwrap_or_default().into();
                    self.open_next_sent(context);
                    *self.view() == View::Sent
                }
                ShelfProgress::Failed(_) => *self.view() == View::Sent,
                ShelfProgress::Moving { .. } | ShelfProgress::Elsewhere => {
                    self.sent.stage = Stage::List(load);
                    false
                }
            },
            Stage::File {
                sent,
                mut load,
                mut import,
                fed,
            } if load.name() == name => {
                let progress = load.advance(context, result);
                match progress {
                    // Already taken by an earlier visit. The list still names
                    // it because only the computer writes the list.
                    ShelfProgress::Failed(StoreError::Missing) => {
                        self.open_next_sent(context);
                        *self.view() == View::Sent
                    }
                    ShelfProgress::Failed(why) => {
                        self.sent.stage = Stage::Broken {
                            sent,
                            why: format!("The file could not be read off this reader: {why}."),
                        };
                        self.bring_up_sent()
                    }
                    ShelfProgress::Moving { .. } | ShelfProgress::Elsewhere => {
                        import.feed(&load.bytes()[fed..]);
                        let fed = load.bytes().len();
                        self.sent.stage = Stage::File {
                            sent,
                            load,
                            import,
                            fed,
                        };
                        false
                    }
                    ShelfProgress::Done => {
                        import.feed(&load.bytes()[fed..]);
                        import.finish();
                        self.sent.stage = if import.is_refused() {
                            Stage::Broken {
                                sent,
                                why: "It is not a list exported from Goodreads or StoryGraph. \
                                      Send the CSV file as it was downloaded."
                                    .to_owned(),
                            }
                        } else if import.lines.is_empty() {
                            Stage::Broken {
                                sent,
                                why: "The list has no books in it.".to_owned(),
                            }
                        } else {
                            // Books read on a screen stay where they were
                            // read, so the log starts with the paper ones. A
                            // list with no paper in it is taken whole.
                            let paper_only = import.lines.iter().any(|line| line.paper);
                            Stage::Ready {
                                sent,
                                count: import.count(&self.log, paper_only),
                                import,
                                paper_only,
                            }
                        };
                        self.bring_up_sent()
                    }
                }
            }
            other => {
                self.sent.stage = other;
                false
            }
        }
    }

    /// Counts again what a file would do, after a choice about it changes.
    fn recount_sent(&mut self) {
        if let Stage::Ready {
            import,
            paper_only,
            count,
            ..
        } = &mut self.sent.stage
        {
            *count = import.count(&self.log, *paper_only);
        }
    }

    /// Shows the file at once when the owner is on the shelf. They have just
    /// sent it, and an unchanged shelf would look as if it had not come.
    fn bring_up_sent(&mut self) -> bool {
        if *self.view() == View::Shelf && !self.entry.is_open() && self.export.is_none() {
            self.open(View::Sent);
        }
        matches!(self.view(), View::Shelf | View::Sent)
    }

    fn drop_sent_file(&mut self, context: &mut Context, sent: &Sent) {
        context.shelf().remove(sent.file.clone());
        self.open_next_sent(context);
    }

    /// Deletes a file whose books are all written.
    pub(super) fn tidy_sent(&mut self, context: &mut Context) -> bool {
        if !self.keeper.is_settled() {
            return false;
        }
        let Stage::Saving(sent) = &self.sent.stage else {
            return false;
        };
        let sent = sent.clone();
        self.drop_sent_file(context, &sent);
        true
    }

    fn add_sent(&mut self, context: &mut Context) {
        let Stage::Ready {
            sent,
            import,
            paper_only,
            count,
        } = std::mem::take(&mut self.sent.stage)
        else {
            return;
        };
        let before = self.log.len();
        let applied = import.apply(&mut self.log, paper_only);
        let left_out = applied.left_out;
        self.revision += 1;
        for record in applied.changed {
            self.keeper.change(Record::Books(record));
        }
        let added = self.log.len() - before;
        let mut said = format!("{} added", plural(added, "book"));
        if count.known > 0 {
            said.push_str(&format!(
                ", {} already in the log filled in",
                counted(
                    u32::try_from(count.total - added - left_out).unwrap_or(0),
                    "book"
                )
            ));
        }
        if left_out > 0 {
            said.push_str(&format!(
                ". The log is full, so {} had no room",
                plural(left_out, "book")
            ));
        }
        if applied.reviews_left_out > 0 {
            said.push_str(&format!(
                ". There was no room for {}",
                plural(applied.reviews_left_out, "review")
            ));
        }
        said.push('.');
        self.done = Some(said);
        self.sent.stage = Stage::Saving(sent);
        self.home();
        // The reviews are only counted as changed once this has been told, and
        // the file must not be deleted while they are waiting.
        self.flush(context);
        self.tidy_sent(context);
    }

    /// The controls of the sent list. Returns whether this was one.
    pub(super) fn act_on_sent(&mut self, context: &mut Context, action: ActionId) -> bool {
        if action == action_id("bring") {
            self.sent.later.clear();
            self.open(View::Sent);
            self.look_for_sent(context);
            return true;
        }
        if action == action_id("look-at-sent") {
            self.open(View::Sent);
            return true;
        }
        if *self.view() != View::Sent {
            return false;
        }
        if action == action_id("paper-only") {
            if let Stage::Ready { paper_only, .. } = &mut self.sent.stage {
                *paper_only = !*paper_only;
            }
            self.recount_sent();
        } else if action == action_id("sent-add") {
            self.add_sent(context);
        } else if action == action_id("sent-later") {
            if let Stage::Ready { sent, .. } | Stage::Broken { sent, .. } = &self.sent.stage {
                self.sent.later.insert(sent.file.clone());
                self.open_next_sent(context);
            }
            self.home();
        } else if action == action_id("sent-remove") {
            if let Stage::Ready { sent, .. } | Stage::Broken { sent, .. } = &self.sent.stage {
                let sent = sent.clone();
                self.done = Some("The file is off this reader. The log is unchanged.".to_owned());
                self.drop_sent_file(context, &sent);
            }
            self.home();
        } else {
            return false;
        }
        true
    }
}

/// What the ready screen says about a file, as pairs for its table.
pub fn facts(count: &Count, skipped: usize) -> Vec<(&'static str, String)> {
    [
        ("Finished", count.finished),
        ("Reading", count.reading),
        ("To read", count.to_read),
        ("Set aside", count.aside),
        ("With a review", count.reviews),
        ("Already in your log", count.known),
        ("Lines with no title", skipped),
    ]
    .into_iter()
    .filter(|(_, count)| *count > 0)
    .map(|(name, count)| (name, count.to_string()))
    .collect()
}

pub const fn heading(source: Option<Source>) -> &'static str {
    match source {
        Some(Source::Goodreads) => "From Goodreads",
        Some(Source::StoryGraph) => "From StoryGraph",
        None => "From your computer",
    }
}
