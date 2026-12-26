//! Charts sent from the computer with `kobo send`, brought in one at a time.
//!
//! Nothing sent is deleted until this app's own copy has been written, read
//! back and found the same, and the list that names it has been saved.

use crate::chart::Chart;
use crate::oxs::{Imported, Reader, Step};
use kobo_inbox::Sent;
use kobo_sdk::{Context, ShelfDownload, ShelfProgress, ShelfUpload, StoreError, StoreResult};
use std::collections::VecDeque;

/// Matches `max_kb` in the manifest.
const MAX_FILE: usize = 16 * 1024 * 1024;

enum Phase {
    Idle,
    Listing(ShelfDownload),
    Fetching(Sent, ShelfDownload),
    Reading(Sent, Box<Reader>),
    Writing(Sent, Box<Imported>, ShelfUpload),
    /// Reading the copy back, beside the bytes it should hold.
    Checking(Sent, Box<Imported>, Vec<u8>, ShelfDownload),
    /// Waiting for the app to say the list is saved.
    Settling(Sent),
}

pub struct Arrivals {
    phase: Phase,
    waiting: VecDeque<Sent>,
}

pub enum News {
    /// A chart is being read, with how far it has got out of a hundred.
    Reading(String, u8),
    /// A chart is on the shelf. The app saves its list and then calls
    /// [`Arrivals::settled`].
    Arrived(Sent, Box<Imported>),
    /// A chart that will not be added, and why.
    Refused(String, String),
}

impl Default for Arrivals {
    fn default() -> Self {
        Self {
            phase: Phase::Idle,
            waiting: VecDeque::new(),
        }
    }
}

pub fn id(sent: &Sent) -> String {
    sent.sha256.chars().take(16).collect()
}

pub fn file(id: &str) -> String {
    format!("chart-{id}")
}

impl Arrivals {
    pub fn is_idle(&self) -> bool {
        matches!(self.phase, Phase::Idle)
    }

    /// Reads the list of sent files, unless files are being brought in.
    pub fn look(&mut self, context: &mut Context) {
        if self.is_idle() {
            let mut list =
                ShelfDownload::new(kobo_inbox::MANIFEST).at_most(kobo_inbox::MAX_MANIFEST);
            list.start(context);
            self.phase = Phase::Listing(list);
        }
    }

    /// The list naming the last arrival is saved, so the sent file can go.
    pub fn settled(&mut self, context: &mut Context) {
        if let Phase::Settling(sent) = &self.phase {
            context.shelf().remove(&sent.file);
            self.next(context);
        }
    }

    /// The list could not be saved. The sent file stays for another day.
    pub fn unsettled(&mut self, context: &mut Context) {
        if matches!(self.phase, Phase::Settling(_)) {
            self.next(context);
        }
    }

    fn next(&mut self, context: &mut Context) {
        self.phase = match self.waiting.pop_front() {
            Some(sent) => {
                let mut fetch = ShelfDownload::new(&sent.file).at_most(MAX_FILE);
                fetch.start(context);
                Phase::Fetching(sent, fetch)
            }
            None => Phase::Idle,
        };
    }

    /// Whether an answer about this shelf file is for here.
    pub fn owns(&self, name: &str) -> bool {
        match &self.phase {
            Phase::Idle | Phase::Settling(_) => false,
            Phase::Listing(_) => name == kobo_inbox::MANIFEST,
            Phase::Fetching(sent, _) | Phase::Reading(sent, _) => name == sent.file,
            Phase::Writing(sent, ..) | Phase::Checking(sent, ..) => name == file(&id(sent)),
        }
    }

    /// Takes one answer from the shelf. `known` says whether a chart with
    /// this id is on the list already.
    pub fn advance(
        &mut self,
        context: &mut Context,
        result: &StoreResult,
        known: impl Fn(&str) -> bool,
    ) -> Option<News> {
        match std::mem::replace(&mut self.phase, Phase::Idle) {
            Phase::Idle => None,
            Phase::Settling(sent) => {
                self.phase = Phase::Settling(sent);
                None
            }
            Phase::Listing(mut list) => {
                match list.advance(context, result) {
                    ShelfProgress::Done => {
                        // A damaged list is written whole again by the next
                        // send, so there is nothing for the owner to do.
                        let sent = kobo_inbox::decode(&list.take()).unwrap_or_default();
                        for sent in sent {
                            if known(&id(&sent)) {
                                context.shelf().remove(&sent.file);
                            } else {
                                self.waiting.push_back(sent);
                            }
                        }
                        self.next(context);
                    }
                    ShelfProgress::Failed(_) => {}
                    _ => self.phase = Phase::Listing(list),
                }
                None
            }
            Phase::Fetching(sent, mut fetch) => match fetch.advance(context, result) {
                ShelfProgress::Done => {
                    let reader = Box::new(Reader::new(fetch.take()));
                    let title = sent.title.clone();
                    turn(context, &sent);
                    self.phase = Phase::Reading(sent, reader);
                    Some(News::Reading(title, 0))
                }
                // The list outlives the files it names: this one was brought
                // in before, or taken off the list since.
                ShelfProgress::Failed(StoreError::Missing) => {
                    self.next(context);
                    None
                }
                ShelfProgress::Failed(_) => {
                    self.next(context);
                    Some(News::Refused(
                        sent.title,
                        "It could not be read. Send it again.".to_owned(),
                    ))
                }
                _ => {
                    self.phase = Phase::Fetching(sent, fetch);
                    None
                }
            },
            Phase::Reading(sent, reader) => self.read(context, sent, reader),
            Phase::Writing(sent, imported, mut upload) => match upload.advance(context, result) {
                ShelfProgress::Done => {
                    let bytes = upload.take();
                    let mut copy = ShelfDownload::new(file(&id(&sent))).at_most(bytes.len());
                    copy.start(context);
                    self.phase = Phase::Checking(sent, imported, bytes, copy);
                    None
                }
                ShelfProgress::Failed(error) => Some(self.unwritten(context, sent, error)),
                _ => {
                    self.phase = Phase::Writing(sent, imported, upload);
                    None
                }
            },
            Phase::Checking(sent, imported, bytes, mut copy) => {
                match copy.advance(context, result) {
                    ShelfProgress::Done if copy.bytes() == bytes => {
                        self.phase = Phase::Settling(sent.clone());
                        Some(News::Arrived(sent, imported))
                    }
                    ShelfProgress::Done => {
                        Some(self.unwritten(context, sent, StoreError::Unwritable))
                    }
                    ShelfProgress::Failed(error) => Some(self.unwritten(context, sent, error)),
                    _ => {
                        self.phase = Phase::Checking(sent, imported, bytes, copy);
                        None
                    }
                }
            }
        }
    }

    fn read(&mut self, context: &mut Context, sent: Sent, mut reader: Box<Reader>) -> Option<News> {
        match reader.step() {
            Step::More(percent) => {
                let title = sent.title.clone();
                turn(context, &sent);
                self.phase = Phase::Reading(sent, reader);
                Some(News::Reading(title, percent))
            }
            Step::Finished(mut imported) => {
                if imported.chart.title.is_empty() {
                    imported.chart.title.clone_from(&sent.title);
                }
                let mut upload = ShelfUpload::new(file(&id(&sent)), imported.chart.encode());
                upload.start(context);
                self.phase = Phase::Writing(sent, imported, upload);
                None
            }
            Step::Refused(why) => {
                // It will not read any better tomorrow, and the owner has
                // the original. Kept, it would take up the reader unseen.
                context.shelf().remove(&sent.file);
                self.next(context);
                Some(News::Refused(sent.title, why))
            }
        }
    }

    /// The copy was not written. The sent file stays, and is tried again the
    /// next time the app opens.
    fn unwritten(&mut self, context: &mut Context, sent: Sent, error: StoreError) -> News {
        context.shelf().remove(file(&id(&sent)));
        // Whatever stopped this one will stop the ones behind it too.
        self.waiting.clear();
        self.phase = Phase::Idle;
        let why = match error {
            StoreError::NoRoom | StoreError::TooFull => {
                "There is no room left. Remove a chart and open Cross Stitch again."
            }
            _ => "It could not be saved. Open Cross Stitch again to try once more.",
        };
        News::Refused(sent.title, why.to_owned())
    }
}

/// Asks for one byte of the sent file, only to be called again once the
/// reader has dealt with any tap that came in the meantime.
fn turn(context: &mut Context, sent: &Sent) {
    context.shelf().read(&sent.file, 0, 1);
}

/// Reads a chart that is known to be whole, all at once.
pub fn read_whole(bytes: &[u8]) -> Option<Chart> {
    let mut reader = Reader::new(bytes.to_vec());
    loop {
        match reader.step() {
            Step::More(_) => {}
            Step::Finished(imported) => return Some(imported.chart),
            Step::Refused(_) => return None,
        }
    }
}
