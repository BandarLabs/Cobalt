//! Novels and cast lists sent from the computer with
//! `kobo send FILE --to characters`.
//!
//! A list is read off the shelf, or made by reading the novel, then shown as
//! the book it is for and kept only when the owner says so. The file is deleted after the list has been
//! written, never before.

use super::{App, View};
use crate::books::{self, Book};
use crate::cast::{self, folded, parse, Cast};
use crate::novel::{Work, MAX_FILE};
use kobo_inbox::Sent;
use kobo_sdk::{
    action_id, drawable, ActionId, Context, ShelfDownload, ShelfProgress, StoreError, StoreResult,
    Task, TaskId, TaskOutcome,
};
use std::collections::{BTreeSet, VecDeque};

#[derive(Debug, Default)]
pub enum Stage {
    #[default]
    Nothing,
    /// Reading the list of what was sent.
    List(ShelfDownload),
    File {
        sent: Sent,
        load: ShelfDownload,
    },
    /// A novel that is here and not opened yet. Opening one takes a moment,
    /// and the screen says so first.
    Opening {
        sent: Sent,
        bytes: Vec<u8>,
    },
    /// A novel being read for the people in it.
    Reading {
        sent: Sent,
        work: Box<Work>,
    },
    /// Read, and waiting for the owner to say what to do with it.
    Ready {
        sent: Sent,
        cast: Box<Cast>,
    },
    /// Not a list this app can read.
    Broken {
        sent: Sent,
        why: String,
    },
    /// Taken, and waiting for the book to be written.
    Saving(Sent),
}

#[derive(Debug, Default)]
pub struct Inbox {
    pub stage: Stage,
    waiting: VecDeque<Sent>,
    /// Files the owner put off, which are not brought up again until they
    /// ask or the app is opened again.
    later: BTreeSet<String>,
    /// The next turn at reading a novel.
    turn: Option<TaskId>,
}

/// A plain text shorter than this is not a novel, and what is the matter with
/// it as a list is worth saying.
const SHORTEST_NOVEL: usize = 20_000;

/// What a whole file is.
fn stage_of(sent: Sent, bytes: Vec<u8>) -> Stage {
    let list = if sent.kind == "txt" {
        parse(&bytes[..bytes.len().min(cast::MAX_FILE + 1)])
    } else {
        return Stage::Opening { sent, bytes };
    };
    match list {
        Ok(cast) => Stage::Ready {
            sent,
            cast: Box::new(cast),
        },
        Err(_) if bytes.len() >= SHORTEST_NOVEL => Stage::Opening { sent, bytes },
        Err(fault) => Stage::Broken {
            sent,
            why: fault.to_string(),
        },
    }
}

impl Inbox {
    /// Whether there is something here for the owner to decide.
    pub const fn wants_an_answer(&self) -> bool {
        matches!(self.stage, Stage::Ready { .. } | Stage::Broken { .. })
    }
}

impl App {
    /// Looks for files sent since the last time.
    pub(super) fn look_for_sent(&mut self, context: &mut Context) {
        // Work left when the app went to sleep goes on.
        self.take_turn(context);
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
            self.sent.stage = Stage::File { sent, load };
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
            Stage::File { sent, mut load } if load.name() == name => {
                match load.advance(context, result) {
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
                        self.sent.stage = Stage::File { sent, load };
                        false
                    }
                    ShelfProgress::Done => {
                        self.sent.stage = stage_of(sent, load.take());
                        self.take_turn(context);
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

    /// Asks to be called back at once, so that a novel is read between the
    /// owner's taps and not in front of them.
    fn take_turn(&mut self, context: &mut Context) {
        let is_at_work = matches!(
            self.sent.stage,
            Stage::Opening { .. } | Stage::Reading { .. }
        );
        if is_at_work && self.sent.turn.is_none() {
            self.sent.turn = context.spawn(Task::Sleep { seconds: 0 });
        }
    }

    /// Does the next piece of work on a novel. Returns whether the screen has
    /// something new to show.
    pub(super) fn read_on(
        &mut self,
        context: &mut Context,
        task: TaskId,
        outcome: &TaskOutcome,
    ) -> bool {
        if self.sent.turn != Some(task) {
            return false;
        }
        self.sent.turn = None;
        if !matches!(outcome, TaskOutcome::Completed(_)) {
            // It is taken up again when the app comes back.
            return false;
        }
        let mut is_news = true;
        self.sent.stage = match std::mem::take(&mut self.sent.stage) {
            Stage::Opening { sent, bytes } => match Work::open(&sent.title, &sent.kind, &bytes) {
                Ok(work) => Stage::Reading {
                    sent,
                    work: Box::new(work),
                },
                Err(why) => Stage::Broken { sent, why },
            },
            Stage::Reading { sent, mut work } => {
                let before = work.done() / 10;
                match work.read_on() {
                    None => {
                        // The panel takes longer to draw than a piece of the
                        // novel takes to read.
                        is_news = work.done() / 10 != before;
                        Stage::Reading { sent, work }
                    }
                    Some(Ok(cast)) => Stage::Ready {
                        sent,
                        cast: Box::new(cast),
                    },
                    Some(Err(why)) => Stage::Broken { sent, why },
                }
            }
            other => other,
        };
        self.take_turn(context);
        is_news && matches!(self.view(), View::Shelf | View::Sent)
    }

    /// Shows the file at once when the owner is at their books. They have
    /// just sent it, and an unchanged list would look as if it had not come.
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

    /// Deletes a file whose list is written.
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

    /// The owner's own list this one is a newer copy of, if there is one.
    pub(super) fn older_copy(&self, cast: &Cast) -> Option<&Book> {
        self.books.iter().find(|book| {
            book.is_own() && !book.closed && folded(&book.own.title) == folded(&cast.title)
        })
    }

    fn keep_sent(&mut self) {
        let Stage::Ready { sent, cast } = std::mem::take(&mut self.sent.stage) else {
            return;
        };
        let id = self.older_copy(&cast).map(|book| book.id.clone());
        let kept = if let Some(id) = id {
            let mut new = (*cast).clone();
            self.change(&id, |book| {
                new.take_over(std::mem::take(&mut book.own));
                book.own = new;
            })
            .then_some(id)
        } else if let Some(id) = books::new_id(&self.books) {
            self.books
                .push(Book::of_their_own(id.clone(), Cast::default()));
            if self.change(&id, |book| book.own = (*cast).clone()) {
                Some(id)
            } else {
                self.books.retain(|book| book.id != id);
                None
            }
        } else {
            self.done = Some(super::too_many_books());
            None
        };
        if let Some(id) = kept {
            self.sent.stage = Stage::Saving(sent);
            // A shorter list may end before the chapter the owner was in.
            let last = self.book(&id).map_or(0, |book| book.cast().last_chapter());
            let read = self.place.chapter(&id).min(last);
            self.set_read(&id, read);
            self.home();
            self.open_book(&id);
        } else {
            self.sent.stage = Stage::Ready { sent, cast };
        }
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
        let sent = match &self.sent.stage {
            Stage::Ready { sent, .. } | Stage::Broken { sent, .. } => sent.clone(),
            _ => return false,
        };
        if action == action_id("sent-keep") {
            self.keep_sent();
        } else if action == action_id("sent-later") {
            self.sent.later.insert(sent.file);
            self.open_next_sent(context);
            self.home();
        } else if action == action_id("sent-remove") {
            self.done = Some(format!("{} is off this reader.", drawable(&sent.title)));
            self.drop_sent_file(context, &sent);
            self.home();
        } else {
            return false;
        }
        true
    }
}
