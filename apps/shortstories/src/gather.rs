//! Stories on their way from the network to the shelf.
//!
//! A collection is one file, so asking for one story brings the others of the
//! list that stand before it in the same collection. Files come one after another and
//! never side by side: the reader has one core to clean them with, and
//! Project Gutenberg asks programs to be gentle.

use crate::stories::{self, Story};
use kobo_classics::{fetch, Cleaner, Download};
use kobo_sdk::failure::Problem;
use kobo_sdk::prelude::*;
use kobo_sdk::{TaskId, TaskOutcome};
use std::collections::VecDeque;

/// Why the stories stopped coming.
#[derive(Debug)]
pub enum Trouble {
    /// The network or the file, in the wording every app shares.
    Fetch(Problem),
    /// The reader could not keep one.
    Keep(&'static str),
}

/// What an answer meant to the stories on their way.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Step {
    /// It was about something else.
    Elsewhere,
    Moving,
    /// A story is on the shelf.
    Kept(&'static Story),
    /// Every file has been fetched and every story in them kept.
    Finished,
    /// See [`Gather::trouble`].
    Stopped,
}

/// Files being fetched, and the stories found in them.
#[derive(Debug)]
pub struct Gather {
    /// The story to open when all is done, when only one was asked for.
    pub wanted: Option<&'static Story>,
    pub trouble: Option<Trouble>,
    /// How many files there are in all, and which this is, counted from one.
    pub files: usize,
    pub at: usize,
    /// How many stories were not in the file they were looked for in.
    pub lost: usize,
    waiting: VecDeque<Vec<&'static Story>>,
    /// The stories looked for in the file on its way.
    looked_for: Vec<&'static Story>,
    download: Option<Download>,
    uploads: VecDeque<(&'static Story, ShelfUpload)>,
}

impl Gather {
    /// The file one story is in, to be opened when it is here.
    pub fn one(story: &'static Story) -> Self {
        Self::new(vec![stories::with(story)], Some(story))
    }

    /// The files of many stories.
    pub fn many(stories: &[&'static Story]) -> Self {
        Self::new(by_file(stories), None)
    }

    fn new(files: Vec<Vec<&'static Story>>, wanted: Option<&'static Story>) -> Self {
        Self {
            wanted,
            trouble: None,
            files: files.len(),
            at: 0,
            lost: 0,
            waiting: files.into(),
            looked_for: Vec::new(),
            download: None,
            uploads: VecDeque::new(),
        }
    }

    /// How much of the file on its way has come, and how much of it there is.
    pub fn received(&self) -> Option<(u32, u32)> {
        let download = self.download.as_ref()?;
        let thousands = thousands_of(&self.looked_for);
        let received = download.received();
        Some((received, (thousands * 1_000).max(received)))
    }

    /// Starts, or goes on after a failure from where it had got to.
    pub fn start(&mut self, context: &mut Context) {
        self.trouble = None;
        if let Some((_, upload)) = self.uploads.front_mut() {
            upload.start(context);
            return;
        }
        if self.download.is_none() {
            let Some(stories) = self.waiting.pop_front() else {
                return;
            };
            let Some(first) = stories.first() else {
                return;
            };
            self.at += 1;
            let cleaners = stories
                .iter()
                .map(|story| Cleaner::new(story.opening, story.closing))
                .collect();
            self.download = Some(Download::new(first.file, cleaners));
            self.looked_for = stories;
        }
        if let Some(download) = &mut self.download {
            if let Err(problem) = download.start(context) {
                self.trouble = Some(Trouble::Fetch(problem));
            }
        }
    }

    pub fn stop(mut self, context: &mut Context) {
        if let Some(download) = &mut self.download {
            download.cancel(context);
        }
        // A story half written is no use, and its name would be in the way.
        if let Some((story, _)) = self.uploads.front() {
            context.shelf().remove(story.text_name());
        }
    }

    /// Takes a finished task, if it was a piece of a file.
    pub fn on_task(&mut self, context: &mut Context, task: TaskId, outcome: &TaskOutcome) -> Step {
        let Some(download) = &mut self.download else {
            return Step::Elsewhere;
        };
        match download.advance(context, task, outcome) {
            kobo_classics::Progress::Elsewhere => Step::Elsewhere,
            kobo_classics::Progress::Moving => Step::Moving,
            kobo_classics::Progress::Failed(problem) => {
                self.trouble = Some(Trouble::Fetch(problem));
                Step::Stopped
            }
            kobo_classics::Progress::Done => self.file_arrived(context),
        }
    }

    /// Every piece of a file is here, so the stories in it can be kept.
    fn file_arrived(&mut self, context: &mut Context) -> Step {
        let Some(download) = self.download.take() else {
            return Step::Elsewhere;
        };
        let stories = std::mem::take(&mut self.looked_for);
        for (story, work) in stories.into_iter().zip(download.finish()) {
            if let Ok(work) = work {
                let upload = ShelfUpload::new(story.text_name(), work.text.into_bytes());
                self.uploads.push_back((story, upload));
            } else if self.wanted == Some(story) {
                self.trouble = Some(Trouble::Fetch(fetch::changed(story.title)));
            } else {
                self.lost += 1;
            }
        }
        if self.trouble.is_some() {
            // The others in the file are left too: nobody asked for them.
            self.uploads.clear();
            return Step::Stopped;
        }
        self.go_on(context)
    }

    /// Writes the next story, or fetches the next file.
    fn go_on(&mut self, context: &mut Context) -> Step {
        if self.uploads.is_empty() && self.waiting.is_empty() {
            return Step::Finished;
        }
        self.start(context);
        if self.trouble.is_some() {
            Step::Stopped
        } else {
            Step::Moving
        }
    }

    /// Takes an answer from the shelf, if it was about a story being kept.
    ///
    /// [`Step::Kept`] is followed by a call to [`Self::after_kept`], once the
    /// application has written the story down.
    pub fn on_shelf(&mut self, context: &mut Context, name: &str, result: &StoreResult) -> Step {
        let Some((story, upload)) = self.uploads.front_mut() else {
            return Step::Elsewhere;
        };
        if upload.name() != name || matches!(result, StoreResult::ShelfRemoved { .. }) {
            return Step::Elsewhere;
        }
        let story = *story;
        match upload.advance(context, result) {
            ShelfProgress::Elsewhere => Step::Elsewhere,
            ShelfProgress::Moving { .. } => Step::Moving,
            ShelfProgress::Failed(error) => {
                self.trouble = Some(Trouble::Keep(Failure::storing(error).advice));
                Step::Stopped
            }
            ShelfProgress::Done => {
                self.uploads.pop_front();
                Step::Kept(story)
            }
        }
    }

    /// Goes on once a story has been kept.
    pub fn after_kept(&mut self, context: &mut Context) -> Step {
        self.go_on(context)
    }
}

/// Some stories, put together by the file they are in, in the order the files
/// are needed.
pub fn by_file(stories: &[&'static Story]) -> Vec<Vec<&'static Story>> {
    let mut files: Vec<Vec<&'static Story>> = Vec::new();
    for story in stories {
        if let Some(file) = files.iter_mut().find(|file| file[0].file == story.file) {
            file.push(story);
        } else {
            files.push(vec![story]);
        }
    }
    files
}

/// How many thousands of bytes come over for some stories of one file.
pub fn thousands_of(stories: &[&'static Story]) -> u32 {
    stories
        .iter()
        .map(|story| story.thousands)
        .max()
        .unwrap_or(0)
}
