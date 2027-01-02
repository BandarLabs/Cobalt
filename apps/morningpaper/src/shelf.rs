//! Moving whole papers on and off the shelf.
//!
//! A paper is a handful of files: its words, then one for each photograph. It
//! counts as kept only when every one of them has been written, and only then
//! does the list of papers name it.

use crate::paper::{Listed, Paper};
use crate::press::Made;
use kobo_sdk::{Context, ShelfDownload, ShelfProgress, ShelfUpload, StoreError, StoreResult};
use std::collections::VecDeque;

/// The largest file of words read back. The longest paper a reader can ask
/// for is a small part of this.
const MOST_WORDS: usize = 8 * 1024 * 1024;
const MOST_PHOTO: usize = 4 * 1024 * 1024;

/// A finished paper on its way to the shelf.
pub struct Filing {
    pub made: Made,
    waiting: VecDeque<ShelfUpload>,
    now: Option<ShelfUpload>,
}

/// How a paper's move is going.
#[derive(Debug)]
pub enum Moved {
    /// The answer was for something else.
    Elsewhere,
    Moving,
    Done,
    Failed(StoreError),
}

impl Filing {
    #[must_use]
    pub fn new(made: Made) -> Self {
        let mut waiting: VecDeque<ShelfUpload> = made
            .photos
            .iter()
            .map(|(name, bytes)| ShelfUpload::new(name.clone(), bytes.clone()))
            .collect();
        waiting.push_back(ShelfUpload::new(
            made.paper.listed().file(),
            made.paper.encode(),
        ));
        Self {
            made,
            waiting,
            now: None,
        }
    }

    pub fn start(&mut self, context: &mut Context) {
        self.now = self.waiting.pop_front();
        if let Some(upload) = &mut self.now {
            upload.start(context);
        }
    }

    pub fn shelf(&mut self, context: &mut Context, name: &str, result: &StoreResult) -> Moved {
        let Some(upload) = self.now.as_mut().filter(|upload| upload.name() == name) else {
            return Moved::Elsewhere;
        };
        match upload.advance(context, result) {
            ShelfProgress::Elsewhere => Moved::Elsewhere,
            ShelfProgress::Moving { .. } => Moved::Moving,
            ShelfProgress::Failed(error) => Moved::Failed(error),
            ShelfProgress::Done => {
                self.start(context);
                if self.now.is_some() {
                    Moved::Moving
                } else {
                    Moved::Done
                }
            }
        }
    }
}

/// A kept paper on its way back.
pub struct Fetching {
    pub listed: Listed,
    name: String,
    now: ShelfDownload,
    paper: Option<Paper>,
    waiting: VecDeque<String>,
    photos: Vec<(String, Vec<u8>)>,
}

/// What a kept paper turned out to be.
#[derive(Debug)]
pub enum Fetched {
    Elsewhere,
    Moving,
    Paper(Box<Paper>, Vec<(String, Vec<u8>)>),
    /// The file is gone or cannot be read.
    Lost,
}

impl Fetching {
    #[must_use]
    pub fn start(context: &mut Context, listed: Listed) -> Self {
        let name = listed.file();
        let mut now = ShelfDownload::new(name.clone()).at_most(MOST_WORDS);
        now.start(context);
        Self {
            waiting: listed.photos.iter().cloned().collect(),
            listed,
            name,
            now,
            paper: None,
            photos: Vec::new(),
        }
    }

    pub fn shelf(&mut self, context: &mut Context, name: &str, result: &StoreResult) -> Fetched {
        if self.name != name {
            return Fetched::Elsewhere;
        }
        match self.now.advance(context, result) {
            ShelfProgress::Elsewhere => return Fetched::Elsewhere,
            ShelfProgress::Moving { .. } => return Fetched::Moving,
            ShelfProgress::Done => {
                let bytes =
                    std::mem::replace(&mut self.now, ShelfDownload::new(String::new())).take();
                if self.paper.is_some() {
                    self.photos.push((self.name.clone(), bytes));
                } else {
                    self.paper = Paper::decode(&bytes);
                    if self.paper.is_none() {
                        return Fetched::Lost;
                    }
                }
            }
            // A photograph that has gone missing is a story printed without
            // one. Words that have gone missing are a paper that is.
            ShelfProgress::Failed(_) => {
                if self.paper.is_none() {
                    return Fetched::Lost;
                }
            }
        }
        if let Some(next) = self.waiting.pop_front() {
            self.now = ShelfDownload::new(next.clone()).at_most(MOST_PHOTO);
            self.name = next;
            self.now.start(context);
            return Fetched::Moving;
        }
        match self.paper.take() {
            Some(paper) => Fetched::Paper(Box::new(paper), std::mem::take(&mut self.photos)),
            None => Fetched::Lost,
        }
    }
}
