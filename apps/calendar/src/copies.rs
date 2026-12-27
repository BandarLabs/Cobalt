//! The calendars' files on the shelf, and the network they come over.
//!
//! A new copy is written beside the old one, the record is changed to name the
//! new one, and only then does the old one go. Whatever moment the reader
//! loses power at, one whole copy is left. Calendars are read and asked for one
//! after another, so that a dozen of them never stand in memory as text at once.

use crate::link;
use crate::state::{self, file_name, Origin};
use crate::{CalendarApp, HOUR_MS, MINUTE_MS};
use kobo_ics::Calendar;
use kobo_sdk::prelude::*;
use kobo_sdk::{Task, TaskError, TaskOutcome, MAX_TASK_BYTES};

/// A copy on its way to the shelf.
pub struct Writing {
    id: u32,
    slot: u8,
    upload: ShelfUpload,
    mark: u64,
    copied: u64,
    /// Whether a sent file may be deleted once this is safe.
    sent: bool,
}

const REFRESH_AFTER_MS: u64 = HOUR_MS;
const RETRY_AFTER_MS: u64 = 10 * MINUTE_MS;

impl CalendarApp {
    // ---- Reading the copies kept from last time ----

    pub fn read_copies(&mut self, context: &mut Context) {
        self.to_read = self
            .book
            .sources
            .iter()
            .filter(|source| source.slot.is_some())
            .map(|source| source.id)
            .collect();
        self.read_next(context);
    }

    fn read_next(&mut self, context: &mut Context) {
        while let Some(id) = self.to_read.pop_front() {
            let file = self
                .book
                .find(id)
                .and_then(|source| source.slot.map(|slot| source.file(slot)));
            if let Some(file) = file {
                let mut load = ShelfDownload::new(file.clone()).at_most(kobo_ics::MAX_TEXT);
                load.start(context);
                self.reading = Some((id, file, load));
                return;
            }
        }
        self.opened(context);
    }

    pub fn is_reading(&self) -> bool {
        self.reading.is_some()
    }

    /// Takes the shelf's answer about one of the calendars' own files.
    pub fn copy_moved(&mut self, context: &mut Context, name: &str, result: &StoreResult) {
        if self
            .reading
            .as_ref()
            .is_some_and(|(_, file, _)| file == name)
        {
            self.copy_read(context, result);
        } else if self
            .writing
            .front()
            .is_some_and(|writing| file_name(writing.id, writing.slot) == name)
        {
            self.copy_written(context, result);
        }
        // Anything else is the answer to a deletion.
    }

    fn copy_read(&mut self, context: &mut Context, result: &StoreResult) {
        let Some((id, file, mut load)) = self.reading.take() else {
            return;
        };
        let bytes = match load.advance(context, result) {
            ShelfProgress::Done => Some(load.take()),
            ShelfProgress::Failed(_) => None,
            ShelfProgress::Moving { .. } | ShelfProgress::Elsewhere => {
                self.reading = Some((id, file, load));
                return;
            }
        };
        let calendar = bytes.and_then(|bytes| Calendar::read(&kobo_ics::text(&bytes)).ok());
        if let Some(calendar) = calendar {
            self.calendars.insert(id, calendar);
        } else {
            if let Some(source) = self.book.find_mut(id) {
                source.mark = 0;
                source.copied = None;
            }
            self.failures
                .insert(id, "The copy on the reader could not be read.".to_owned());
        }
        self.read_next(context);
    }

    // ---- Keeping a new copy ----

    /// Uses a calendar that has just come in, and writes it to the shelf if it
    /// says anything new. Returns whether there is a write to wait for.
    pub fn keep(
        &mut self,
        context: &mut Context,
        id: u32,
        calendar: Calendar,
        bytes: Vec<u8>,
        sent: bool,
    ) -> bool {
        let copied = self.unix_millis();
        let mark = state::mark(&bytes);
        let Some(source) = self.book.find_mut(id) else {
            return false;
        };
        source.own_name = calendar.name().map(link::name).unwrap_or_default();
        self.failures.remove(&id);
        if source.slot.is_some() && source.mark == mark && self.calendars.contains_key(&id) {
            source.copied = Some(copied);
            self.save_book(context);
            return false;
        }
        let slot = u8::from(source.slot == Some(0));
        self.calendars.insert(id, calendar);
        self.agenda = None;
        self.writing.push_back(Writing {
            id,
            slot,
            upload: ShelfUpload::new(file_name(id, slot), bytes),
            mark,
            copied,
            sent,
        });
        if self.writing.len() == 1 {
            self.write_next(context);
        }
        true
    }

    fn write_next(&mut self, context: &mut Context) {
        if let Some(writing) = self.writing.front_mut() {
            writing.upload.start(context);
        }
    }

    fn copy_written(&mut self, context: &mut Context, result: &StoreResult) {
        let Some(writing) = self.writing.front_mut() else {
            return;
        };
        let done = match writing.upload.advance(context, result) {
            ShelfProgress::Done => true,
            ShelfProgress::Failed(_) => false,
            ShelfProgress::Moving { .. } | ShelfProgress::Elsewhere => return,
        };
        let Some(writing) = self.writing.pop_front() else {
            return;
        };
        let written = file_name(writing.id, writing.slot);
        match self.book.find_mut(writing.id) {
            // The calendar was removed while it was being written.
            None => context.shelf().remove(written),
            Some(source) if done => {
                let old = source.slot.replace(writing.slot);
                source.mark = writing.mark;
                source.copied = Some(writing.copied);
                let old = old
                    .filter(|slot| *slot != writing.slot)
                    .map(|slot| source.file(slot));
                self.save_book(context);
                if let Some(old) = old {
                    context.shelf().remove(old);
                }
            }
            Some(source) => {
                let title = source.title();
                self.tell_trouble(format!(
                    "The reader has no room to keep a copy of {title}. Remove something from the reader."
                ));
            }
        }
        self.write_next(context);
        if writing.sent {
            self.settle(context, done);
        }
        self.draw_unless_typing(context);
    }

    pub fn save_book(&mut self, context: &mut Context) {
        self.saves += 1;
        context.store().save(state::CALENDARS, self.book.encode());
    }

    // ---- The network ----

    /// Asks for every linked calendar whose copy is getting old.
    pub fn refresh_if_due(&mut self, context: &mut Context) {
        if self.elapsed() < self.next_refresh || self.is_refreshing() {
            return;
        }
        let now = self.unix_millis();
        let old: Vec<u32> = self
            .book
            .sources
            .iter()
            .filter(|source| source.is_linked())
            .filter(|source| {
                source.copied.is_none_or(|copied| {
                    // A copy from the future means the clock was put right.
                    copied > now || now - copied >= REFRESH_AFTER_MS
                })
            })
            .map(|source| source.id)
            .collect();
        self.ask_for(context, &old);
    }

    /// Asks for all of them because the owner said so.
    pub fn refresh_all(&mut self, context: &mut Context) {
        let linked: Vec<u32> = self
            .book
            .sources
            .iter()
            .filter(|source| source.is_linked())
            .map(|source| source.id)
            .collect();
        self.ask_for(context, &linked);
    }

    pub fn ask_for(&mut self, context: &mut Context, ids: &[u32]) {
        for id in ids {
            let asked = self.asking.is_some_and(|(_, asking)| asking == *id);
            if !asked && !self.to_ask.contains(id) {
                self.to_ask.push_back(*id);
            }
        }
        self.ask_next(context);
    }

    pub fn is_refreshing(&self) -> bool {
        self.asking.is_some() || !self.to_ask.is_empty()
    }

    fn ask_next(&mut self, context: &mut Context) {
        if self.asking.is_some() {
            return;
        }
        while let Some(id) = self.to_ask.pop_front() {
            let Some(Origin::Link(link)) = self.book.find(id).map(|source| &source.origin) else {
                continue;
            };
            let task = context.spawn_retrying(Task::Fetch {
                url: link.expose().to_owned(),
                offset: 0,
                max_bytes: u32::try_from(MAX_TASK_BYTES).unwrap_or(u32::MAX),
                credential: None,
                headers: Vec::new(),
            });
            if let Some(task) = task {
                self.asking = Some((task, id));
                return;
            }
            self.failures.insert(id, why(TaskError::Unreachable));
        }
    }

    /// Takes the answer to a request for a calendar.
    pub fn answered(&mut self, context: &mut Context, id: u32, outcome: TaskOutcome) {
        let failed = match outcome {
            TaskOutcome::Completed(bytes) => {
                let text = kobo_ics::text(&bytes);
                match Calendar::read(&text) {
                    Ok(calendar) => {
                        drop(text);
                        self.keep(context, id, calendar, bytes, false);
                        None
                    }
                    // A link that has been withdrawn often answers with a page
                    // for signing in, which is no fault of the network's.
                    Err(_) if !text.contains("BEGIN:VCALENDAR") => Some(
                        "Its link opens a page that is not a calendar. Send its private link again."
                            .to_owned(),
                    ),
                    Err(error) => Some(error),
                }
            }
            TaskOutcome::Failed(TaskError::Offline) => {
                // The others would each find the same thing out for themselves.
                for id in std::mem::take(&mut self.to_ask) {
                    self.failures.insert(id, why(TaskError::Offline));
                }
                Some(why(TaskError::Offline))
            }
            TaskOutcome::Failed(error) => Some(why(error)),
            TaskOutcome::Cancelled => None,
        };
        if let Some(why) = failed {
            if self.book.find(id).is_some() {
                self.failures.insert(id, why);
            }
        }
        let wait = if self.failures.is_empty() {
            MINUTE_MS
        } else {
            RETRY_AFTER_MS
        };
        self.next_refresh = self.elapsed() + wait;
        self.ask_next(context);
    }

    // ---- Removing ----

    pub fn remove(&mut self, context: &mut Context, id: u32) {
        self.book.sources.retain(|source| source.id != id);
        self.calendars.remove(&id);
        self.failures.remove(&id);
        self.to_ask.retain(|waiting| *waiting != id);
        if let Some((task, _)) = self.asking.filter(|(_, asking)| *asking == id) {
            context.cancel(task);
        }
        self.agenda = None;
        self.save_book(context);
        for slot in 0..2 {
            context.shelf().remove(file_name(id, slot));
        }
    }
}

/// Why a calendar did not come, and what can be done about it.
///
/// None of these can hold the link, because the runtime's reasons do not.
fn why(error: TaskError) -> String {
    match error {
        TaskError::Offline => "The reader is not on a network.",
        TaskError::NotFound | TaskError::Unauthorized | TaskError::NoCredential => {
            "Its link no longer opens the calendar. Send its private link again."
        }
        TaskError::TooLarge => "It is larger than 4 MB, which is more than the reader takes.",
        TaskError::Denied => "Calendar may not use the network on this reader.",
        TaskError::RateLimited(_) => "The calendar's server asked the reader to wait.",
        TaskError::Unreachable | TaskError::TimedOut => "The calendar's server did not answer.",
    }
    .to_owned()
}
