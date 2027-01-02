//! Taking in the files the owner sent from a computer.
//!
//! A sent file is read, divided into songs, written to files of this
//! application's own and read back. Only when the copy matches and the
//! library that lists it is saved does the sent file go. At any moment before
//! that the reader can be switched off and the next start begins again with
//! nothing lost.

use crate::library::{file_name, tidy, Library, MAX_SONGS};
use crate::{chordpro, song};
use kobo_inbox::{Sent, MANIFEST, MAX_MANIFEST};
use kobo_sdk::{Context, ShelfDownload, ShelfProgress, ShelfUpload, StoreError, StoreResult};
use std::collections::VecDeque;

/// One song on its way into the library.
#[derive(Debug)]
struct Song {
    title: String,
    artist: String,
    text: Vec<u8>,
    file: u32,
}

#[derive(Debug, Default)]
enum Step {
    #[default]
    Idle,
    List(ShelfDownload),
    Reading {
        sent: Sent,
        load: ShelfDownload,
    },
    Writing {
        batch: Batch,
        upload: ShelfUpload,
    },
    Checking {
        batch: Batch,
        load: ShelfDownload,
    },
    /// The library has been handed to the store and the answer is awaited.
    Saving {
        sent: Sent,
        /// Older copies of songs that were sent again.
        replaced: Vec<u32>,
    },
}

/// The songs of one sent file.
#[derive(Debug)]
struct Batch {
    sent: Sent,
    /// The next one to write is at the front.
    waiting: VecDeque<Song>,
    written: Vec<Song>,
}

/// What the caller has to do after an answer.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum News {
    /// Not about a sent file, or nothing to show yet.
    Nothing,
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
        self.step = Step::List(load);
    }

    /// The name of the file being taken in, for the screen.
    pub fn busy_with(&self) -> Option<&str> {
        match &self.step {
            Step::Idle | Step::List(_) => None,
            Step::Reading { sent, .. } | Step::Saving { sent, .. } => Some(&sent.title),
            Step::Writing { batch, .. } | Step::Checking { batch, .. } => Some(&batch.sent.title),
        }
    }

    /// Whether an answer about the shelf file `name` belongs here.
    pub fn is_for(&self, name: &str) -> bool {
        match &self.step {
            Step::Idle | Step::Saving { .. } => false,
            Step::List(load) | Step::Reading { load, .. } | Step::Checking { load, .. } => {
                load.name() == name
            }
            Step::Writing { upload, .. } => upload.name() == name,
        }
    }

    pub fn on_shelf(
        &mut self,
        context: &mut Context,
        library: &mut Library,
        result: &StoreResult,
    ) -> News {
        match std::mem::take(&mut self.step) {
            Step::List(mut load) => match load.advance(context, result) {
                ShelfProgress::Done => {
                    match kobo_inbox::decode(load.bytes()) {
                        Ok(files) => self.waiting = files.into(),
                        Err(message) => self.problems.push(message),
                    }
                    self.next(context)
                }
                ShelfProgress::Failed(error) => {
                    // No list means nothing was ever sent.
                    if error != StoreError::Missing {
                        self.problems.push(
                            "The files you sent could not be looked for. Open Music Stand again."
                                .to_owned(),
                        );
                    }
                    self.next(context)
                }
                ShelfProgress::Moving { .. } | ShelfProgress::Elsewhere => {
                    self.step = Step::List(load);
                    News::Nothing
                }
            },
            Step::Reading { sent, mut load } => match load.advance(context, result) {
                ShelfProgress::Done => self.read(context, library, sent, load.bytes()),
                // The list still names files that were taken in earlier.
                ShelfProgress::Failed(StoreError::Missing) => self.next(context),
                ShelfProgress::Failed(StoreError::TooFull) => {
                    self.refuse(context, &sent, "is too large for a song file")
                }
                ShelfProgress::Failed(_) => {
                    self.problems.push(format!(
                        "\u{201c}{}\u{201d} could not be read. Open Music Stand again to try once more.",
                        tidy(&sent.title)
                    ));
                    self.next(context)
                }
                ShelfProgress::Moving { .. } | ShelfProgress::Elsewhere => {
                    self.step = Step::Reading { sent, load };
                    News::Nothing
                }
            },
            Step::Writing { batch, mut upload } => match upload.advance(context, result) {
                ShelfProgress::Done => {
                    let mut load = ShelfDownload::new(upload.name());
                    load.start(context);
                    self.step = Step::Checking { batch, load };
                    News::Nothing
                }
                ShelfProgress::Failed(_) => self.no_room(context, &batch),
                ShelfProgress::Moving { .. } | ShelfProgress::Elsewhere => {
                    self.step = Step::Writing { batch, upload };
                    News::Nothing
                }
            },
            Step::Checking {
                mut batch,
                mut load,
            } => match load.advance(context, result) {
                ShelfProgress::Done => {
                    let same = batch
                        .waiting
                        .front()
                        .is_some_and(|song| song.text == load.bytes());
                    if !same {
                        return self.no_room(context, &batch);
                    }
                    batch.written.extend(batch.waiting.pop_front());
                    self.write(context, library, batch)
                }
                ShelfProgress::Failed(_) => self.no_room(context, &batch),
                ShelfProgress::Moving { .. } | ShelfProgress::Elsewhere => {
                    self.step = Step::Checking { batch, load };
                    News::Nothing
                }
            },
            step @ (Step::Idle | Step::Saving { .. }) => {
                self.step = step;
                News::Nothing
            }
        }
    }

    /// The library has been saved, or could not be.
    pub fn saved(&mut self, context: &mut Context, kept: bool) -> News {
        let Step::Saving { sent, replaced } = std::mem::take(&mut self.step) else {
            return News::Nothing;
        };
        if kept {
            for file in replaced {
                context.shelf().remove(file_name(file));
            }
            context.shelf().remove(sent.file);
        } else {
            self.problems.push(format!(
                "\u{201c}{}\u{201d} could not be kept. Remove some songs, then open Music Stand again.",
                tidy(&sent.title)
            ));
        }
        self.next(context)
    }

    /// Whether sent files are still being looked for or taken in.
    pub const fn is_looking(&self) -> bool {
        !matches!(self.step, Step::Idle)
    }

    pub fn is_saving(&self) -> bool {
        matches!(self.step, Step::Saving { .. })
    }

    /// Goes on to the next sent file.
    fn next(&mut self, context: &mut Context) -> News {
        let Some(sent) = self.waiting.pop_front() else {
            self.step = Step::Idle;
            return News::Finished;
        };
        let mut load = ShelfDownload::new(sent.file.clone()).at_most(song::MAX_FILE);
        load.start(context);
        self.step = Step::Reading { sent, load };
        News::Nothing
    }

    /// Reports a file that can never be read, and lets it go so that it is
    /// not reported again at every start.
    fn refuse(&mut self, context: &mut Context, sent: &Sent, why: &str) -> News {
        self.problems
            .push(format!("\u{201c}{}\u{201d} {why}.", tidy(&sent.title)));
        context.shelf().remove(sent.file.clone());
        self.next(context)
    }

    /// Reports a copy that could not be written. The sent file stays, so the
    /// next start can try again once there is room.
    fn no_room(&mut self, context: &mut Context, batch: &Batch) -> News {
        for song in batch.written.iter().chain(batch.waiting.front()) {
            context.shelf().remove(file_name(song.file));
        }
        self.problems.push(format!(
            "There was no room for \u{201c}{}\u{201d}. Remove some songs, then open Music Stand again.",
            tidy(&batch.sent.title)
        ));
        self.next(context)
    }

    fn read(
        &mut self,
        context: &mut Context,
        library: &mut Library,
        sent: Sent,
        bytes: &[u8],
    ) -> News {
        let text = song::decode(bytes);
        if !song::is_text(&text) {
            return self.refuse(context, &sent, "is not a text file");
        }
        if sent.kind == "setlist" {
            if library.read_setlist(&sent.title, &text) == 0 {
                return self.refuse(context, &sent, "has no song titles in it");
            }
            self.added.push(tidy(&sent.title));
            self.step = Step::Saving {
                sent,
                replaced: Vec::new(),
            };
            return News::Save;
        }
        let texts = chordpro::split_songs(&text);
        let several = texts.len() > 1;
        let mut waiting = VecDeque::new();
        for (index, text) in texts.into_iter().enumerate() {
            let song = song::Song::read(&text);
            if song.is_empty() {
                continue;
            }
            // A song without a title takes the name of its file, which is
            // what its owner knows it by.
            let title = if !song.title.trim().is_empty() {
                song.title
            } else if several {
                format!("{} {}", sent.title, index + 1)
            } else {
                sent.title.clone()
            };
            waiting.push_back(Song {
                title: tidy(&title),
                artist: tidy(&song.artist),
                text: text.into_bytes(),
                file: library.new_file(),
            });
        }
        if waiting.is_empty() {
            return self.refuse(context, &sent, "has no words or chords in it");
        }
        if library.songs.len() + waiting.len() > MAX_SONGS {
            self.problems.push(format!(
                "\u{201c}{}\u{201d} was not added. This reader holds {MAX_SONGS} songs.",
                tidy(&sent.title)
            ));
            return self.next(context);
        }
        self.write(
            context,
            library,
            Batch {
                sent,
                waiting,
                written: Vec::new(),
            },
        )
    }

    /// Writes the next song of a file, or lists them all once every copy has
    /// been checked.
    fn write(&mut self, context: &mut Context, library: &mut Library, batch: Batch) -> News {
        if let Some(song) = batch.waiting.front() {
            let mut upload = ShelfUpload::new(file_name(song.file), song.text.clone());
            upload.start(context);
            self.step = Step::Writing { batch, upload };
            return News::Nothing;
        }
        let mut replaced = Vec::new();
        for song in batch.written {
            replaced.extend(library.put(&song.title, &song.artist, song.file));
            self.added.push(song.title);
        }
        self.step = Step::Saving {
            sent: batch.sent,
            replaced,
        };
        News::Save
    }
}
