//! Files put on the shelf by `kobo send`, handed over one at a time.
//!
//! A sent list of links is a secret lying in the open, so it is deleted as
//! soon as the app has its own copy, and also when it turns out to be no use.

use kobo_inbox::{Sent, MANIFEST, MAX_MANIFEST};
use kobo_sdk::prelude::*;
use std::collections::VecDeque;

#[derive(Default)]
enum Step {
    #[default]
    Idle,
    List(ShelfDownload),
    File(Sent, ShelfDownload),
    /// Handed to the app, which has not said yet that its own copy is safe.
    Handed(Sent),
}

#[derive(Default)]
pub struct Incoming {
    step: Step,
    waiting: VecDeque<Sent>,
}

/// A file that has come in.
pub struct Arrived {
    pub title: String,
    pub kind: String,
    /// The file, or nothing if it is larger than the reader takes.
    pub bytes: Option<Vec<u8>>,
}

/// The largest file the app takes, which is also what its manifest says.
pub const LARGEST: usize = 4 * 1024 * 1024;

impl Incoming {
    /// Whether a shelf answer about `name` is one for this module.
    pub fn owns(name: &str) -> bool {
        name == MANIFEST || name.starts_with("sent-")
    }

    pub const fn is_idle(&self) -> bool {
        matches!(self.step, Step::Idle)
    }

    /// Reads the list of sent files, unless files are already being taken in.
    pub fn look(&mut self, context: &mut Context) {
        if self.is_idle() {
            let mut list = ShelfDownload::new(MANIFEST).at_most(MAX_MANIFEST);
            list.start(context);
            self.step = Step::List(list);
        }
    }

    /// Takes the shelf's answer about the file called `name`.
    pub fn on_shelf(
        &mut self,
        context: &mut Context,
        name: &str,
        result: &StoreResult,
    ) -> Option<Arrived> {
        // The answer to a deletion can come while the next file is read, and
        // a refusal does not say by itself which of the two it is about.
        let expected = match &self.step {
            Step::List(_) => MANIFEST,
            Step::File(sent, _) => sent.file.as_str(),
            Step::Idle | Step::Handed(_) => return None,
        };
        if name != expected {
            return None;
        }
        match std::mem::take(&mut self.step) {
            Step::List(mut list) => match list.advance(context, result) {
                ShelfProgress::Done => {
                    // A damaged list is left for the next send to write again.
                    self.waiting = kobo_inbox::decode(&list.take()).unwrap_or_default().into();
                    return self.next(context);
                }
                // There is no list until the first file is sent.
                ShelfProgress::Failed(_) => {}
                ShelfProgress::Moving { .. } | ShelfProgress::Elsewhere => {
                    self.step = Step::List(list);
                }
            },
            Step::File(sent, mut file) => match file.advance(context, result) {
                ShelfProgress::Done => {
                    let arrived = Arrived {
                        title: sent.title.clone(),
                        kind: sent.kind.clone(),
                        bytes: Some(file.take()),
                    };
                    self.step = Step::Handed(sent);
                    return Some(arrived);
                }
                // Already taken in on an earlier day, though still listed.
                ShelfProgress::Failed(_) => return self.next(context),
                ShelfProgress::Moving { .. } | ShelfProgress::Elsewhere => {
                    self.step = Step::File(sent, file);
                }
            },
            other => self.step = other,
        }
        None
    }

    /// Finishes with the last file and starts on the next one.
    ///
    /// Without `done` the file stays where it is and is tried again when the
    /// app is next opened.
    pub fn settle(&mut self, context: &mut Context, done: bool) -> Option<Arrived> {
        if let Step::Handed(sent) = std::mem::take(&mut self.step) {
            if done {
                context.shelf().remove(sent.file);
            }
        }
        self.next(context)
    }

    fn next(&mut self, context: &mut Context) -> Option<Arrived> {
        let sent = self.waiting.pop_front()?;
        if usize::try_from(sent.bytes).map_or(true, |bytes| bytes > LARGEST) {
            let arrived = Arrived {
                title: sent.title.clone(),
                kind: sent.kind.clone(),
                bytes: None,
            };
            self.step = Step::Handed(sent);
            return Some(arrived);
        }
        let mut file = ShelfDownload::new(sent.file.clone()).at_most(LARGEST);
        file.start(context);
        self.step = Step::File(sent, file);
        None
    }
}
