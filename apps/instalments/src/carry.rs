//! Getting a novel onto the reader: over the network, or out of a file its
//! owner sent, then cut into the places a part may stop and kept.

use crate::fetch::Files;
use crate::inbox::Coming;
use crate::novels::{self, Novel};
use crate::whole::{self, Refused, Whole};
use crate::{App, Course, Place};
use kobo_classics::fetch::changed;
use kobo_classics::{Cleaner, Download, Map, Progress};
use kobo_sdk::failure::Problem;
use kobo_sdk::prelude::*;
use kobo_sdk::{Task, TaskId, TaskOutcome};

/// A novel on its way to the shelf.
pub(crate) enum Carry {
    /// One found by its first and last words, cleaned as it comes.
    Known(Download),
    /// One that has to be seen whole.
    Files(Files),
    /// All of it is here and the screen that says so is on its way out. The
    /// work starts when this task comes back, so the screen is seen first.
    Cutting(Vec<String>, Option<TaskId>),
    /// The text is being written, and the map of it comes after.
    Text(ShelfUpload, Map),
    Map(ShelfUpload, Map),
}

impl Carry {
    /// How many bytes have come over the network, while they still do.
    pub(crate) fn received(&self) -> Option<u32> {
        match self {
            Self::Known(download) => Some(download.received()),
            Self::Files(files) => Some(files.received()),
            Self::Cutting(..) | Self::Text(..) | Self::Map(..) => None,
        }
    }
}

/// Why a novel is not on the reader.
pub(crate) enum Trouble {
    /// The network or the file, in the wording every app shares.
    Fetch(Problem),
    /// The reader could not keep it.
    Keep(&'static str),
}

impl App {
    /// Goes to get a novel, or straight to it when it is here already.
    pub(crate) fn start_novel(&mut self, context: &mut Context, id: u32) {
        let kept = self.saved.course(id).is_some() || self.novel(id).is_some_and(Novel::is_sent);
        if kept && self.missing != Some(id) {
            self.begin(id);
            self.save(context);
            self.go_home();
            if self.map_of(id).is_some() {
                self.open_if_due(context);
            } else {
                self.chosen = true;
                self.look_for_map(context);
            }
            return;
        }
        if self.here() != Place::Fetching(id) {
            self.go(Place::Fetching(id));
        }
        self.fetch(context, id);
    }

    /// Makes a novel the one being read, with a course if it has none.
    fn begin(&mut self, id: u32) {
        if self.saved.course(id).is_none() {
            let (minutes, days) = self.draft;
            self.saved.courses.push(Course::new(id, minutes, days));
        }
        self.saved.current = Some(id);
        self.saved.open = None;
    }

    pub(crate) fn fetch(&mut self, context: &mut Context, id: u32) {
        let Some(novel) = self.novel(id).cloned() else {
            return;
        };
        self.trouble = None;
        // A download that stopped goes on from where it had got to.
        let same = self.getting.as_ref().is_some_and(|known| known.id == id);
        let mut carry = match (self.carry.take(), novel.marks) {
            (Some(carry @ (Carry::Known(_) | Carry::Files(_))), _) if same => carry,
            (_, Some((opening, closing))) => {
                Carry::Known(Download::new(id, vec![Cleaner::new(opening, closing)]))
            }
            (_, None) => Carry::Files(Files::new(novel.files.clone())),
        };
        let started = match &mut carry {
            Carry::Known(download) => download.start(context),
            Carry::Files(files) => files.start(context),
            _ => Ok(()),
        };
        if let Err(problem) = started {
            self.trouble = Some(Trouble::Fetch(problem));
        }
        self.getting = Some(novel);
        self.carry = Some(carry);
    }

    pub(crate) fn stop_carrying(&mut self, context: &mut Context) {
        match self.carry.take() {
            Some(Carry::Known(mut download)) => download.cancel(context),
            Some(Carry::Files(mut files)) => files.cancel(context),
            Some(Carry::Text(..) | Carry::Map(..)) => {
                let id = self.getting_id();
                context.shelf().remove(novels::map_name(id));
                context.shelf().remove(novels::text_name(id));
            }
            Some(Carry::Cutting(..)) | None => {}
        }
        self.getting = None;
        self.trouble = None;
    }

    /// Takes a task for the download, and says whether it was one.
    pub(crate) fn piece_arrived(
        &mut self,
        context: &mut Context,
        task: TaskId,
        outcome: &TaskOutcome,
    ) -> bool {
        let progress = match &mut self.carry {
            Some(Carry::Known(download)) => download.advance(context, task, outcome),
            Some(Carry::Files(files)) => files.advance(context, task, outcome),
            Some(Carry::Cutting(_, waiting)) if *waiting == Some(task) => {
                self.cut(context);
                self.show(context);
                return true;
            }
            _ => return false,
        };
        match progress {
            Progress::Elsewhere => return false,
            Progress::Moving => {}
            Progress::Failed(problem) => self.trouble = Some(Trouble::Fetch(problem)),
            Progress::Done => self.arrived(context),
        }
        self.show(context);
        true
    }

    /// The last piece is here.
    fn arrived(&mut self, context: &mut Context) {
        match self.carry.take() {
            Some(Carry::Known(download)) => {
                if let Some(Ok(work)) = download.finish().pop() {
                    self.keep_text(context, work.text, work.map);
                } else {
                    let title = self
                        .getting
                        .as_ref()
                        .map_or("this novel", |novel| novel.title.as_str());
                    self.trouble = Some(Trouble::Fetch(changed(title)));
                }
            }
            Some(Carry::Files(files)) => {
                // Cutting a long novel takes a second or two, so the screen
                // that says it is being done has to come first.
                let files = files.finish();
                let task = context.spawn(Task::Sleep { seconds: 0 });
                self.carry = Some(Carry::Cutting(files, task));
                if task.is_none() {
                    self.cut(context);
                }
            }
            other => self.carry = other,
        }
    }

    /// Finds the book in its files and the places in it where a part may end.
    fn cut(&mut self, context: &mut Context) {
        let Some(Carry::Cutting(files, _)) = self.carry.take() else {
            return;
        };
        let title = self
            .getting
            .as_ref()
            .map_or_else(String::new, |novel| novel.title.clone());
        match whole::clean(&files, &title) {
            Ok(whole) => self.keep_whole(context, whole),
            Err(refused) => {
                let message = match refused {
                    Refused::Copyright => format!(
                        "The file for {title} says it is under copyright, so it is not kept."
                    ),
                    Refused::TooShort => format!(
                        "The file for {title} at Project Gutenberg has no novel in it that can \
                         be read in parts. Choose another."
                    ),
                };
                self.trouble = Some(Trouble::Fetch(Problem {
                    retryable: false,
                    message,
                    ..changed(&title)
                }));
            }
        }
    }

    /// Keeps a novel whose length is now known and not guessed.
    pub(crate) fn keep_whole(&mut self, context: &mut Context, whole: Whole) {
        if let Some(novel) = &mut self.getting {
            novel.words = whole.map.words();
            novel.counted = true;
            if novel.opening.is_empty() {
                novel.opening = whole::opening(&whole.text);
            }
        }
        self.keep_text(context, whole.text, whole.map);
    }

    /// Puts a novel that has come over onto the shelf.
    ///
    /// The map goes last. A reader switched off half way through is left with
    /// a text and no map, which is a novel that has to be fetched again and
    /// never one that opens in the wrong place.
    fn keep_text(&mut self, context: &mut Context, text: String, map: Map) {
        let id = self.getting_id();
        context.shelf().remove(novels::map_name(id));
        let mut upload = ShelfUpload::new(novels::text_name(id), text.into_bytes());
        upload.start(context);
        self.carry = Some(Carry::Text(upload, map));
    }

    /// Takes an answer about a file being written, and says whether it was
    /// about one.
    pub(crate) fn written(
        &mut self,
        context: &mut Context,
        name: &str,
        result: &StoreResult,
    ) -> bool {
        match self.carry.take() {
            Some(Carry::Text(mut upload, map)) if upload.name() == name => {
                match upload.advance(context, result) {
                    ShelfProgress::Done => {
                        let name = novels::map_name(self.getting_id());
                        let mut next = ShelfUpload::new(name, map.encode());
                        next.start(context);
                        self.carry = Some(Carry::Map(next, map));
                    }
                    ShelfProgress::Failed(error) => self.not_kept(context, error),
                    ShelfProgress::Moving { .. } | ShelfProgress::Elsewhere => {
                        self.carry = Some(Carry::Text(upload, map));
                    }
                }
                self.show(context);
                true
            }
            Some(Carry::Map(mut upload, map)) if upload.name() == name => {
                match upload.advance(context, result) {
                    ShelfProgress::Done => {
                        self.novel_kept(context, map);
                        return true;
                    }
                    ShelfProgress::Failed(error) => self.not_kept(context, error),
                    ShelfProgress::Moving { .. } | ShelfProgress::Elsewhere => {
                        self.carry = Some(Carry::Map(upload, map));
                    }
                }
                self.show(context);
                true
            }
            other => {
                self.carry = other;
                false
            }
        }
    }

    pub(crate) fn getting_id(&self) -> u32 {
        self.getting.as_ref().map_or(0, |novel| novel.id)
    }

    fn not_kept(&mut self, context: &mut Context, error: StoreError) {
        let id = self.getting_id();
        context.shelf().remove(novels::text_name(id));
        context.shelf().remove(novels::map_name(id));
        let advice = Failure::storing(error).advice;
        if self.getting.as_ref().is_some_and(Novel::is_sent) {
            self.sent_not_kept(context, advice);
        } else {
            self.trouble = Some(Trouble::Keep(advice));
        }
    }

    /// The novel is on the reader, so the first part can be read.
    fn novel_kept(&mut self, context: &mut Context, map: Map) {
        let Some(novel) = self.getting.take() else {
            return;
        };
        let id = novel.id;
        self.missing = self.missing.filter(|missing| *missing != id);
        let sent = novel.is_sent();
        if novels::find(id).is_none() {
            self.saved.keep_book(novel);
        }
        if sent {
            // Sent while something else may be being read, so it waits on
            // the list and does not take that one's place.
            self.save(context);
            self.sent_kept(context, id);
            return;
        }
        self.begin(id);
        self.go_home();
        self.chosen = true;
        self.map_found(context, id, map);
        self.save(context);
        if self.coming.is_none() {
            self.show(context);
        }
    }

    /// Whether a book may be taken from the inbox now.
    pub(crate) fn can_take(&self) -> bool {
        self.carry.is_none()
            && self.awaited.is_empty()
            && self.keeps
            && matches!(self.inbox.coming, Coming::Nothing)
            && self.here() != Place::Reading
    }
}
