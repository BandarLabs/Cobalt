//! Files sent from a computer with `kobo send`, taken in one at a time.

use kobo_inbox::{Sent, MANIFEST, MAX_MANIFEST};
use kobo_sdk::prelude::*;
use std::collections::VecDeque;

/// The files waiting on the shelf, and how far this app is through them.
///
/// The computer's copy of a file is deleted only by [`Self::settle`], which the
/// app calls once its own copy is safe. A reader that loses power in between
/// finds the file still waiting.
#[derive(Default)]
pub struct Incoming {
    list: Option<ShelfDownload>,
    queue: VecDeque<Sent>,
    reading: Option<(Sent, ShelfDownload)>,
    held: Option<Sent>,
    largest: usize,
}

/// What became of the next file.
pub enum Arrival {
    /// The whole file. Nothing more is read until [`Incoming::settle`].
    File(Sent, Vec<u8>),
    /// A file larger than the app can use, also to be settled.
    TooLarge(Sent),
}

impl Incoming {
    pub fn new(largest: usize) -> Self {
        Self {
            largest,
            ..Self::default()
        }
    }

    /// Reads the list of waiting files, unless that is already going on.
    pub fn look(&mut self, context: &mut Context) {
        let busy = self.list.is_some()
            || self.reading.is_some()
            || self.held.is_some()
            || !self.queue.is_empty();
        if busy {
            return;
        }
        let mut list = ShelfDownload::new(MANIFEST).at_most(MAX_MANIFEST);
        list.start(context);
        self.list = Some(list);
    }

    /// Takes an answer from the shelf if it belongs to a file being read.
    pub fn on_shelf(
        &mut self,
        context: &mut Context,
        name: &str,
        result: &StoreResult,
    ) -> Option<Arrival> {
        if let Some(list) = self.list.as_mut().filter(|_| name == MANIFEST) {
            match list.advance(context, result) {
                ShelfProgress::Elsewhere | ShelfProgress::Moving { .. } => return None,
                ShelfProgress::Done => {
                    let bytes = self.list.take().map(ShelfDownload::take);
                    // A damaged list is left alone. The next send writes a
                    // whole one.
                    self.queue = bytes
                        .and_then(|bytes| kobo_inbox::decode(&bytes).ok())
                        .unwrap_or_default()
                        .into();
                    return self.next(context);
                }
                // No list means nothing was ever sent.
                ShelfProgress::Failed(_) => {
                    self.list = None;
                    return None;
                }
            }
        }
        // A refusal names no file, so the answer is matched by the name asked
        // for. The answer to a deletion must not end the reading after it.
        let (_, file) = self
            .reading
            .as_mut()
            .filter(|(sent, _)| sent.file == name)?;
        match file.advance(context, result) {
            ShelfProgress::Elsewhere | ShelfProgress::Moving { .. } => None,
            ShelfProgress::Done => {
                let (sent, file) = self.reading.take()?;
                self.held = Some(sent.clone());
                Some(Arrival::File(sent, file.take()))
            }
            // Listed but taken in before, or not readable now. A file that is
            // still there is found again the next time the app looks.
            ShelfProgress::Failed(_) => {
                self.reading = None;
                self.next(context)
            }
        }
    }

    /// Finishes with the file last handed over and starts on the next.
    ///
    /// `done` deletes the computer's copy. Without it the file stays for
    /// another try when the app is next opened.
    pub fn settle(&mut self, context: &mut Context, done: bool) -> Option<Arrival> {
        if let Some(sent) = self.held.take() {
            if done {
                context.shelf().remove(sent.file);
            }
        }
        self.next(context)
    }

    fn next(&mut self, context: &mut Context) -> Option<Arrival> {
        let sent = self.queue.pop_front()?;
        let fits = usize::try_from(sent.bytes).is_ok_and(|bytes| bytes <= self.largest);
        if !fits {
            self.held = Some(sent.clone());
            return Some(Arrival::TooLarge(sent));
        }
        let mut file = ShelfDownload::new(sent.file.clone()).at_most(self.largest);
        file.start(context);
        self.reading = Some((sent, file));
        None
    }
}
