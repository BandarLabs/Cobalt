//! Taking in the files of games the owner sent from a computer.
//!
//! A sent file is copied a piece at a time to a file of this application's
//! own, and the copy is then read back. While it is read back its games are
//! found and listed in a second file. Only when the copy matches and the
//! library that names it is saved does the sent file go, so the reader can be
//! switched off at any moment and the next start begins again with nothing
//! lost. At no point is more than one piece in memory.

use crate::index::{Entry, Splitter};
use crate::library::{games_name, list_name, tidy, File, Library, MAX_FILES};
use kobo_inbox::{Sent, MANIFEST, MAX_MANIFEST};
use kobo_sdk::{Context, ShelfDownload, ShelfProgress, StoreError, StoreResult, MAX_SHELF_CHUNK};
use std::collections::VecDeque;

/// Small enough to be gone through between two taps.
const PIECE: u32 = 64 * 1024;
/// The list of a file longer than this would be larger than the file.
const MAX_GAMES: u32 = 30_000;

/// A running check of the bytes that went past. The question is only whether
/// the copy reads back as it was written, not who wrote it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Check(u64);

impl Default for Check {
    fn default() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }
}

impl Check {
    fn add(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.0 = (self.0 ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
        }
    }
}

/// One file on its way in.
#[derive(Debug)]
struct Job {
    sent: Sent,
    id: u32,
    /// How far the copy, and then the reading back, has got.
    at: u32,
    size: u32,
    written: Check,
    read: Check,
    splitter: Splitter,
    /// The part of the list that has not been written yet.
    list: Vec<u8>,
    listed: u32,
    games: u32,
}

impl Job {
    fn new(sent: Sent, id: u32) -> Self {
        Self {
            sent,
            id,
            at: 0,
            size: 0,
            written: Check::default(),
            read: Check::default(),
            splitter: Splitter::default(),
            list: Vec::new(),
            listed: 0,
            games: 0,
        }
    }

    fn note(&mut self, games: &[Entry]) {
        for game in games {
            if self.games < MAX_GAMES {
                self.games += 1;
                self.list.extend_from_slice(&game.encode());
            }
        }
    }

    fn title(&self) -> String {
        tidy(&self.sent.title)
    }
}

#[derive(Debug, Default)]
enum Step {
    #[default]
    Idle,
    Manifest(ShelfDownload),
    /// Waiting for a piece of the sent file.
    Reading(Box<Job>),
    /// Waiting for that piece to be written to the copy.
    Writing(Box<Job>),
    /// Waiting for a piece of the copy.
    Checking(Box<Job>),
    /// Waiting for a piece of the list to be written.
    Listing(Box<Job>),
    /// The library has been handed to the store and the answer is awaited.
    Saving(Box<Job>),
}

/// What the caller has to do after an answer.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum News {
    /// Nothing to show yet.
    Nothing,
    /// Another file is being taken in.
    Started,
    /// The library changed and has to be saved, with the outcome handed to
    /// [`Arrivals::saved`].
    Save,
    /// Every file has been dealt with.
    Finished,
}

#[derive(Debug, Default)]
pub struct Arrivals {
    step: Step,
    waiting: VecDeque<Sent>,
    /// What was taken in, by title.
    pub added: Vec<String>,
    /// What could not be, and why, as sentences for the owner.
    pub problems: Vec<String>,
}

impl Arrivals {
    /// Looks for sent files, unless that is already happening.
    pub fn look(&mut self, context: &mut Context) {
        if !matches!(self.step, Step::Idle) {
            return;
        }
        let mut load = ShelfDownload::new(MANIFEST).at_most(MAX_MANIFEST);
        load.start(context);
        self.step = Step::Manifest(load);
    }

    fn job(&self) -> Option<&Job> {
        match &self.step {
            Step::Idle | Step::Manifest(_) => None,
            Step::Reading(job)
            | Step::Writing(job)
            | Step::Checking(job)
            | Step::Listing(job)
            | Step::Saving(job) => Some(job),
        }
    }

    /// The name of the file being taken in, for the screen.
    pub fn busy_with(&self) -> Option<String> {
        self.job().map(Job::title)
    }

    pub fn is_saving(&self) -> bool {
        matches!(self.step, Step::Saving(_))
    }

    /// Whether an answer about the shelf file `name` belongs here.
    pub fn is_for(&self, name: &str) -> bool {
        match &self.step {
            Step::Idle | Step::Saving(_) => false,
            Step::Manifest(load) => load.name() == name,
            Step::Reading(job) => job.sent.file == name,
            Step::Writing(job) | Step::Checking(job) => games_name(job.id) == name,
            Step::Listing(job) => list_name(job.id) == name,
        }
    }

    /// Whether a shelf file is one this is still writing.
    pub fn is_writing(&self, name: &str) -> bool {
        self.job()
            .is_some_and(|job| games_name(job.id) == name || list_name(job.id) == name)
    }

    pub fn on_shelf(
        &mut self,
        context: &mut Context,
        library: &mut Library,
        result: &StoreResult,
    ) -> News {
        match std::mem::take(&mut self.step) {
            Step::Idle => News::Nothing,
            Step::Saving(job) => {
                self.step = Step::Saving(job);
                News::Nothing
            }
            Step::Manifest(load) => self.manifest(context, library, load, result),
            Step::Reading(job) => self.copy(context, library, job, result),
            Step::Writing(job) => self.copied(context, library, job, result),
            Step::Checking(job) => self.check(context, library, job, result),
            Step::Listing(job) => match result {
                StoreResult::ShelfWritten { .. } => self.go_on(context, library, job),
                _ => self.no_room(context, library, &job),
            },
        }
    }

    fn manifest(
        &mut self,
        context: &mut Context,
        library: &mut Library,
        mut load: ShelfDownload,
        result: &StoreResult,
    ) -> News {
        match load.advance(context, result) {
            ShelfProgress::Done => {
                match kobo_inbox::decode(load.bytes()) {
                    Ok(files) => self.waiting = files.into(),
                    Err(message) => self.problems.push(message),
                }
                self.next(context, library)
            }
            ShelfProgress::Failed(error) => {
                // No list means that nothing was ever sent.
                if error != StoreError::Missing {
                    self.problems.push(
                        "The files you sent could not be looked for. Open Chess Books again."
                            .to_owned(),
                    );
                }
                self.next(context, library)
            }
            ShelfProgress::Moving { .. } | ShelfProgress::Elsewhere => {
                self.step = Step::Manifest(load);
                News::Nothing
            }
        }
    }

    /// Writes the piece that was read to the copy.
    fn copy(
        &mut self,
        context: &mut Context,
        library: &mut Library,
        mut job: Box<Job>,
        result: &StoreResult,
    ) -> News {
        match result {
            StoreResult::ShelfRead {
                offset,
                bytes,
                size,
                ..
            } if *offset == job.at && (!bytes.is_empty() || *size == 0) => {
                let end = job
                    .at
                    .saturating_add(u32::try_from(bytes.len()).unwrap_or(u32::MAX));
                if bytes.is_empty() {
                    return self.refuse(context, library, &job, "is empty");
                }
                job.size = *size;
                job.written.add(bytes);
                context
                    .shelf()
                    .write(games_name(job.id), job.at, bytes.clone(), end >= *size);
                job.at = end;
                self.step = Step::Writing(job);
                News::Nothing
            }
            // The list still names files that were taken in earlier.
            StoreResult::Denied(StoreError::Missing) if job.at == 0 => self.next(context, library),
            _ => {
                self.problems.push(format!(
                    "\u{201c}{}\u{201d} could not be read. Open Chess Books again to try once more.",
                    job.title()
                ));
                context.shelf().remove(games_name(job.id));
                self.next(context, library)
            }
        }
    }

    fn copied(
        &mut self,
        context: &mut Context,
        library: &mut Library,
        mut job: Box<Job>,
        result: &StoreResult,
    ) -> News {
        if !matches!(result, StoreResult::ShelfWritten { .. }) {
            return self.no_room(context, library, &job);
        }
        if job.at < job.size {
            context.shelf().read(job.sent.file.clone(), job.at, PIECE);
            self.step = Step::Reading(job);
        } else {
            job.at = 0;
            context.shelf().read(games_name(job.id), 0, PIECE);
            self.step = Step::Checking(job);
        }
        News::Nothing
    }

    /// Finds the games in a piece of the copy.
    fn check(
        &mut self,
        context: &mut Context,
        library: &mut Library,
        mut job: Box<Job>,
        result: &StoreResult,
    ) -> News {
        match result {
            StoreResult::ShelfRead {
                offset,
                bytes,
                size,
                ..
            } if *offset == job.at && !bytes.is_empty() && *size == job.size => {
                job.read.add(bytes);
                job.at = job
                    .at
                    .saturating_add(u32::try_from(bytes.len()).unwrap_or(u32::MAX));
                job.splitter.feed(bytes);
                let games = if job.at < job.size {
                    job.splitter.take()
                } else {
                    std::mem::take(&mut job.splitter).finish()
                };
                job.note(&games);
                if job.at >= job.size {
                    if job.read != job.written {
                        return self.no_room(context, library, &job);
                    }
                    if job.games == 0 {
                        return self.refuse(context, library, &job, "has no chess games in it");
                    }
                }
                self.go_on(context, library, job)
            }
            _ => self.no_room(context, library, &job),
        }
    }

    /// Writes what is waiting for the list, then reads the next piece, then
    /// hands the library over to be saved.
    fn go_on(&mut self, context: &mut Context, library: &mut Library, mut job: Box<Job>) -> News {
        let ended = job.at >= job.size;
        if !job.list.is_empty() {
            let length = job.list.len().min(MAX_SHELF_CHUNK);
            let rest = job.list.split_off(length);
            let piece = std::mem::replace(&mut job.list, rest);
            // The last game is only known when the file ends, so there is
            // always something left to finish the list with.
            let last = ended && job.list.is_empty();
            context
                .shelf()
                .write(list_name(job.id), job.listed, piece, last);
            job.listed = job
                .listed
                .saturating_add(u32::try_from(length).unwrap_or(u32::MAX));
            self.step = Step::Listing(job);
            return News::Nothing;
        }
        if !ended {
            context.shelf().read(games_name(job.id), job.at, PIECE);
            self.step = Step::Checking(job);
            return News::Nothing;
        }
        library.add(File {
            id: job.id,
            title: job.title(),
            games: job.games,
            digest: job.sent.sha256.clone(),
        });
        self.step = Step::Saving(job);
        News::Save
    }

    /// The library has been saved, or could not be.
    pub fn saved(&mut self, context: &mut Context, library: &mut Library, kept: bool) -> News {
        let Step::Saving(job) = std::mem::take(&mut self.step) else {
            return News::Nothing;
        };
        if kept {
            self.added.push(job.title());
            context.shelf().remove(job.sent.file);
            return self.next(context, library);
        }
        library.remove(job.id);
        self.no_room(context, library, &job)
    }

    /// Goes on to the next sent file.
    fn next(&mut self, context: &mut Context, library: &mut Library) -> News {
        while let Some(sent) = self.waiting.pop_front() {
            if library.has(&sent.sha256) {
                context.shelf().remove(sent.file);
                continue;
            }
            if library.files.len() >= MAX_FILES {
                self.problems.push(format!(
                    "This reader holds {MAX_FILES} files of games. Remove one to make room for \u{201c}{}\u{201d}.",
                    tidy(&sent.title)
                ));
                continue;
            }
            context.shelf().read(sent.file.clone(), 0, PIECE);
            self.step = Step::Reading(Box::new(Job::new(sent, library.new_id())));
            return News::Started;
        }
        self.step = Step::Idle;
        News::Finished
    }

    /// The file is not something this application can use, so it goes.
    fn refuse(
        &mut self,
        context: &mut Context,
        library: &mut Library,
        job: &Job,
        why: &str,
    ) -> News {
        self.problems
            .push(format!("\u{201c}{}\u{201d} {why}.", job.title()));
        clear(context, job);
        context.shelf().remove(job.sent.file.clone());
        self.next(context, library)
    }

    /// The copy could not be kept. The sent file stays for another try.
    fn no_room(&mut self, context: &mut Context, library: &mut Library, job: &Job) -> News {
        self.problems.push(format!(
            "\u{201c}{}\u{201d} could not be kept. Remove a file you have read, then open Chess Books again.",
            job.title()
        ));
        clear(context, job);
        self.next(context, library)
    }
}

fn clear(context: &mut Context, job: &Job) {
    context.shelf().remove(games_name(job.id));
    context.shelf().remove(list_name(job.id));
}
