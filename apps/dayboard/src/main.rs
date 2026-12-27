//! Day Board: the day, the part of the day and what is on, in letters that can
//! be read from an armchair.
//!
//! It is made for somebody with memory loss and set up by somebody else. The
//! board never shows a fault, never needs the network to name the day, and has
//! nothing on it that a stray tap could change. Everything the family sets is
//! behind the bar at the top edge, on screens that put the board back by
//! themselves.

mod big;
mod board;
mod incoming;
mod notes;
mod pages;
mod settings;
mod setup;
mod time;

#[cfg(test)]
mod notes_tests;
#[cfg(test)]
mod tests;

use big::{Block, Faces};
use board::Room;
use incoming::{Arrival, Incoming};
use kobo_ics::{Day, Moment};
use kobo_sdk::clock::{Clock, Snapshot, SystemClock};
use kobo_sdk::keyboard::{TextEntry, Typing};
use kobo_sdk::prelude::*;
use kobo_sdk::{Orientation, PictureHandle, Task, TaskError, TaskId, TaskOutcome, TilePicture};
use notes::{Entry, Note, Unread};
use settings::{Settings, WhiteLetters};
use std::process::ExitCode;
use std::time::Duration;
use time::{Local, Part};

const SETTINGS: &str = "settings-v1";
/// The calendar behind the link, written out as notes.
const CALENDAR: &str = "calendar-v1";
/// The last sent list, as it was written.
const LIST: &str = "list-v1";
/// The last sent calendar file, on the shelf.
const CALENDAR_FILE: &str = "calendar.ics";
/// The largest calendar the reader takes. Reading one is a single step, and a
/// larger one would hold the clock up while it was read.
const LARGEST: usize = 1024 * 1024;
/// The largest list that fits in the reader's small store.
const LARGEST_LIST: usize = 64 * 1024;

const MINUTE_MS: u64 = 60_000;
const READ_EVERY_MS: u64 = 30 * MINUTE_MS;
const RETRY_AFTER_MS: u64 = 10 * MINUTE_MS;
/// Each request to stay awake outlasts the next one by a few minutes.
const AWAKE_ASK_MS: u64 = 10 * MINUTE_MS;
const AWAKE_FOR: Duration = Duration::from_secs(15 * 60);

/// How long the settings stay up with nobody touching them.
const HOME_STAYS_MS: u64 = MINUTE_MS;
const SETTINGS_STAY_MS: u64 = 5 * MINUTE_MS;
const KEYBOARD_STAYS_MS: u64 = 15 * MINUTE_MS;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum View {
    #[default]
    Board,
    Home,
    Notes,
    Sending,
    Link,
    Looks,
    Parts,
    Change,
}

/// How the last reading of the linked calendar went.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
enum Reading {
    /// Not since the app was opened. The kept notes are in use.
    #[default]
    NotYet,
    Read(Moment),
    Failed(String),
}

/// The copy of a sent file that has to be safe before the file is deleted.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Keeping {
    Link,
    List,
}

/// The board as it was last drawn, to tell whether it has to be drawn again.
struct Drawn {
    blocks: Vec<Block>,
    white: bool,
    size: (u32, u32),
    picture: TilePicture,
}

struct DayBoard {
    time: Box<dyn Clock>,
    opened: Option<Snapshot>,
    settings: Settings,
    /// Saved records still to come. Nothing is drawn before the last one, so
    /// the board never appears first without its notes.
    waiting: u8,
    view: View,
    page: usize,
    asking: bool,

    linked: Vec<Note>,
    reading: Reading,
    fetch: Option<TaskId>,
    fetch_after: u64,

    file: Option<String>,
    file_notes: Vec<Note>,
    file_load: Option<ShelfDownload>,
    file_save: Option<ShelfUpload>,
    list: Vec<Entry>,
    list_notes: Vec<Note>,
    unread: Vec<Unread>,
    /// The day the sent notes were last written out from.
    written_out: Option<Day>,

    incoming: Incoming,
    keeping: Option<Keeping>,
    trouble: Option<String>,

    entry: TextEntry,
    link_error: Option<&'static str>,

    faces: Option<Faces>,
    drawn: Option<Drawn>,
    tick: Option<TaskId>,
    away: bool,
    touched: u64,
    awake_asked: Option<u64>,
    awake_refused: Option<DenyReason>,
}

impl DayBoard {
    fn new(time: Box<dyn Clock>) -> Self {
        Self {
            time,
            opened: None,
            settings: Settings::default(),
            waiting: 0,
            view: View::Board,
            page: 0,
            asking: false,
            linked: Vec::new(),
            reading: Reading::NotYet,
            fetch: None,
            fetch_after: 0,
            file: None,
            file_notes: Vec::new(),
            file_load: None,
            file_save: None,
            list: Vec::new(),
            list_notes: Vec::new(),
            unread: Vec::new(),
            written_out: None,
            incoming: Incoming::new(LARGEST),
            keeping: None,
            trouble: None,
            entry: TextEntry::new().address(),
            link_error: None,
            faces: None,
            drawn: None,
            tick: None,
            away: false,
            touched: 0,
            awake_asked: None,
            awake_refused: None,
        }
    }

    fn snapshot(&self) -> Option<Snapshot> {
        self.time.now().ok()
    }

    /// Milliseconds that only ever go forward, for measuring waits.
    fn elapsed(&self) -> u64 {
        self.snapshot().map_or(0, |now| now.monotonic_millis)
    }

    fn local(&self) -> Local {
        Local {
            opened_ms: self.opened.map_or(0, |opened| opened.unix_millis),
            opened_offset: self.opened.map_or(0, |opened| opened.utc_offset_minutes),
            change: self.settings.change,
        }
    }

    fn now(&self) -> Option<Moment> {
        self.snapshot().map(|now| self.local().moment(now))
    }

    const fn orientation(&self) -> Orientation {
        if self.settings.sideways {
            Orientation::Landscape
        } else {
            Orientation::Portrait
        }
    }

    fn notes(&self) -> Vec<Note> {
        let mut notes = self.linked.clone();
        notes.extend_from_slice(&self.file_notes);
        notes.extend_from_slice(&self.list_notes);
        notes
    }

    // ---- The clock ----

    /// Sleeps until just after the next minute begins.
    fn arm(&mut self, context: &mut Context) {
        if let Some(tick) = self.tick.take() {
            context.cancel(tick);
        }
        let into = self
            .snapshot()
            .map_or(0, |now| now.unix_millis % MINUTE_MS / 1000);
        let seconds = u32::try_from(60 - into).unwrap_or(60).max(1);
        self.tick = context.spawn(Task::Sleep { seconds });
    }

    fn minute(&mut self, context: &mut Context) {
        self.arm(context);
        if self.away || self.waiting > 0 {
            return;
        }
        let today = self.now().map(|now| now.day);
        if today != self.written_out {
            self.write_out();
        }
        self.put_board_back(context);
        self.fetch_if_due(context);
        self.stay_awake(context);
        self.draw(context);
    }

    /// Returns to the board from settings nobody is using, so that a tap at
    /// the top edge by the person watching it does no lasting harm.
    fn put_board_back(&mut self, context: &mut Context) {
        let stays = if self.entry.is_open() {
            KEYBOARD_STAYS_MS
        } else if self.view == View::Home {
            HOME_STAYS_MS
        } else {
            SETTINGS_STAY_MS
        };
        let untouched = self.elapsed().saturating_sub(self.touched);
        if self.settings.ready && self.view != View::Board && untouched >= stays {
            self.entry.close();
            self.go(context, View::Board);
        }
    }

    fn stay_awake(&mut self, context: &mut Context) {
        if !self.settings.ready {
            return;
        }
        let now = self.elapsed();
        let due = self
            .awake_asked
            .is_none_or(|asked| now.saturating_sub(asked) >= AWAKE_ASK_MS);
        if due {
            self.awake_asked = Some(now);
            context.device().keep_awake(AWAKE_FOR);
        }
    }

    // ---- The linked calendar ----

    fn fetch_if_due(&mut self, context: &mut Context) {
        if self.fetch.is_some() || self.elapsed() < self.fetch_after {
            return;
        }
        if let Some(link) = self.settings.link.clone() {
            self.fetch = context.spawn_retrying(Task::Fetch {
                url: link,
                offset: 0,
                max_bytes: u32::try_from(LARGEST).unwrap_or(u32::MAX),
                credential: None,
                headers: Vec::new(),
            });
        }
    }

    fn fetched(&mut self, context: &mut Context, outcome: TaskOutcome) {
        let result = match outcome {
            TaskOutcome::Completed(bytes) => match self.snapshot() {
                Some(now) => notes::from_calendar(&kobo_ics::text(&bytes), self.local(), now),
                None => return,
            },
            TaskOutcome::Failed(error) => Err(said_of(error)),
            TaskOutcome::Cancelled => return,
        };
        let after = if result.is_ok() {
            READ_EVERY_MS
        } else {
            RETRY_AFTER_MS
        };
        self.fetch_after = self.elapsed() + after;
        match result {
            Ok(notes) => {
                self.reading = self.now().map_or(Reading::NotYet, Reading::Read);
                // Most readings find nothing new. Writing only a change spares
                // the reader's storage some fifty writes a day.
                if notes != self.linked {
                    self.linked = notes;
                    context.store().save(CALENDAR, notes::encode(&self.linked));
                }
            }
            // The board goes on with the notes it has.
            Err(why) => self.reading = Reading::Failed(why),
        }
    }

    fn set_link(&mut self, context: &mut Context, link: Option<String>) {
        if let Some(fetch) = self.fetch.take() {
            context.cancel(fetch);
        }
        if self.settings.link != link {
            self.linked.clear();
            context.store().forget(CALENDAR);
        }
        self.settings.link = link;
        self.reading = Reading::NotYet;
        self.fetch_after = 0;
        self.save_settings(context);
        self.fetch_if_due(context);
    }

    // ---- Sent files ----

    /// Writes the sent notes out from yesterday on, which is far enough back
    /// for a night that began before midnight.
    fn write_out(&mut self) {
        let Some(now) = self.snapshot() else {
            return;
        };
        let today = self.local().moment(now).day;
        self.written_out = Some(today);
        self.list_notes =
            notes::from_entries(&self.list, today.add(-1), today.add(notes::DAYS_AHEAD));
        self.file_notes = self
            .file
            .as_deref()
            .and_then(|text| notes::from_calendar(text, self.local(), now).ok())
            .unwrap_or_default();
    }

    fn take_list(&mut self, text: &str) {
        (self.list, self.unread) = notes::read_list(text);
        self.write_out();
    }

    fn arrived(&mut self, context: &mut Context, arrival: Option<Arrival>) {
        let mut next = arrival;
        while let Some(arrival) = next {
            match arrival {
                Arrival::TooLarge(sent) => {
                    self.trouble = Some(format!(
                        "{} is larger than 1 MB, so it was not used.",
                        kobo_sdk::drawable(&sent.title)
                    ));
                }
                Arrival::File(sent, bytes) => {
                    match self.take_in(context, &sent.kind, bytes) {
                        // The rest waits for the copy to be safe.
                        Ok(()) => return,
                        Err(why) => {
                            self.trouble =
                                Some(format!("{}: {why}", kobo_sdk::drawable(&sent.title)));
                        }
                    }
                }
            }
            next = self.incoming.settle(context, true);
        }
    }

    fn take_in(&mut self, context: &mut Context, kind: &str, bytes: Vec<u8>) -> Result<(), String> {
        if kind == "ics" {
            let text = kobo_ics::text(&bytes);
            let now = self
                .snapshot()
                .ok_or("the reader does not know the time yet.")?;
            self.file_notes = notes::from_calendar(&text, self.local(), now)?;
            self.file = Some(text);
            self.file_load = None;
            let mut save = ShelfUpload::new(CALENDAR_FILE, bytes);
            save.start(context);
            self.file_save = Some(save);
            self.trouble = None;
            return Ok(());
        }
        let text = String::from_utf8_lossy(&bytes).into_owned();
        if let Some(link) = settings::only_a_link(&text) {
            self.keeping = Some(Keeping::Link);
            self.set_link(context, Some(link));
        } else if text.len() > LARGEST_LIST {
            return Err("the list is too long.".to_owned());
        } else {
            let (entries, _) = notes::read_list(&text);
            if entries.is_empty() {
                return Err("no line in it begins with a date.".to_owned());
            }
            self.take_list(&text);
            self.keeping = Some(Keeping::List);
            context.store().save(LIST, text);
        }
        self.trouble = None;
        Ok(())
    }

    fn forget_sent(&mut self, context: &mut Context) {
        self.file = None;
        self.list.clear();
        self.unread.clear();
        self.write_out();
        context.store().forget(LIST);
        context.shelf().remove(CALENDAR_FILE);
    }

    // ---- Settings ----

    fn save_settings(&mut self, context: &mut Context) {
        context.store().save(SETTINGS, self.settings.encode());
    }

    fn go(&mut self, context: &mut Context, view: View) {
        self.view = view;
        self.page = 0;
        self.asking = false;
        if view == View::Board && !self.settings.ready {
            self.settings.ready = true;
            self.save_settings(context);
        }
    }

    fn set(&mut self, context: &mut Context, change: impl FnOnce(&mut Settings)) {
        let (sideways, clocks) = (self.settings.sideways, self.settings.change);
        change(&mut self.settings);
        if sideways != self.settings.sideways {
            context.set_orientation(self.orientation());
        }
        if clocks != self.settings.change {
            // The kept notes were written out by the other rule.
            self.fetch_after = 0;
        }
        self.write_out();
        self.save_settings(context);
    }

    fn typed_link(&mut self, context: &mut Context, typed: &str) {
        match settings::secure_link(typed) {
            Ok(link) => {
                self.link_error = None;
                self.set_link(context, Some(link));
            }
            Err(why) => {
                // Back to the same field with the same words, so one wrong
                // letter in a long address is one letter to put right.
                self.link_error = Some(why);
                self.entry.open_with(typed);
            }
        }
    }

    // ---- Drawing ----

    fn draw(&mut self, context: &mut Context) {
        if self.away || self.waiting > 0 {
            return;
        }
        let screen = if self.view == View::Board {
            self.board(context)
        } else {
            self.setup(context)
        };
        context.set_screen(screen);
    }

    fn board(&mut self, context: &mut Context) -> Screen {
        let metrics = context.metrics().oriented(self.orientation());
        let size = (
            u32::try_from(metrics.width).unwrap_or(1),
            u32::try_from(metrics.height).unwrap_or(1),
        );
        let now = self.now();
        let face = now.and_then(|now| board::face(now, &self.notes(), &self.settings));
        if self.faces.is_none() {
            self.faces = Faces::open().ok();
        }
        let Some(faces) = &self.faces else {
            return plain(face.as_ref());
        };
        let room = Room {
            width: measure(metrics.width),
            height: measure(metrics.height),
        };
        let blocks = face.as_ref().map_or_else(
            || board::unknown(faces, room),
            |face| board::blocks(faces, room, face),
        );
        let night = now.is_some_and(|now| self.settings.parts.at(now.minute) == Part::Night);
        let white = match self.settings.white {
            WhiteLetters::Never => false,
            WhiteLetters::AtNight => night,
            WhiteLetters::Always => true,
        };
        let same = self.drawn.as_ref().is_some_and(|drawn| {
            drawn.blocks == blocks && drawn.white == white && drawn.size == size
        });
        if !same {
            let mut grey = faces.page(&blocks, size, room.margin());
            if white {
                for level in &mut grey {
                    *level = 255 - *level;
                }
            }
            // A screen that names the same picture as the one before it is not
            // drawn again, so the board goes back and forth between two.
            let handle = match &self.drawn {
                Some(drawn) if drawn.picture.handle == PictureHandle(1) => PictureHandle(2),
                _ => PictureHandle(1),
            };
            self.drawn = context
                .put_picture(handle, size.0, size.1, grey)
                .map(|picture| Drawn {
                    blocks,
                    white,
                    size,
                    picture,
                });
        }
        let Some(drawn) = &self.drawn else {
            return plain(face.as_ref());
        };
        ScreenBuilder::new("board")
            .top_bar("Day Board")
            .owns_back(true)
            .full_bleed_picture(drawn.picture, 1000)
            .build()
            .with_reading(true)
            .with_auto_hidden_top_bar(true)
    }
}

/// The day in the interface's own type, for a reader with no memory left for
/// a picture. It is smaller than it should be, and it is still the right day.
fn plain(face: Option<&board::Face>) -> Screen {
    let screen = ScreenBuilder::new("board-plain")
        .top_bar("Day Board")
        .owns_back(true);
    match face {
        Some(face) => {
            let mut screen = screen
                .heading(format!("{} {}", face.day, face.part))
                .text(face.date.clone());
            if let Some(clock) = &face.clock {
                screen = screen.text(clock.clone());
            }
            for note in &face.notes {
                screen = screen
                    .section(note.when.clone())
                    .text(kobo_sdk::drawable(&note.what).into_owned());
            }
            screen.build()
        }
        None => screen
            .heading("This reader does not know the day.")
            .text("Join Wi-Fi to set its clock.")
            .build(),
    }
}

/// Why a calendar could not be read, for the person who set it up.
fn said_of(error: TaskError) -> String {
    match error {
        TaskError::NotFound => {
            "There is no calendar at that link. Copy the link from the calendar again."
        }
        TaskError::Unauthorized => {
            "The calendar is not open to this link. Copy its private link again."
        }
        TaskError::TooLarge => {
            "The calendar is larger than 1 MB. Make a calendar just for this board."
        }
        TaskError::Denied => "Day Board is not allowed to use the network on this reader.",
        other => Failure::of(other).advice,
    }
    .to_owned()
}

/// A panel's side as a measure. No panel comes near the size at which this
/// would lose a pixel.
#[allow(clippy::cast_precision_loss)]
fn measure(pixels: i32) -> f32 {
    pixels as f32
}

impl KoboApp for DayBoard {
    fn on_start(&mut self, context: &mut Context) {
        self.opened = self.snapshot();
        self.touched = self.elapsed();
        self.waiting = 3;
        context.store().load(SETTINGS);
        context.store().load(LIST);
        context.store().load(CALENDAR);
        let mut load = ShelfDownload::new(CALENDAR_FILE).at_most(LARGEST);
        load.start(context);
        self.file_load = Some(load);
        self.arm(context);
    }

    fn on_load(&mut self, context: &mut Context, key: &str, result: StoreResult) {
        let text = match result {
            StoreResult::Loaded {
                value: Some(value), ..
            } => String::from_utf8(value).ok(),
            _ => None,
        };
        match key {
            SETTINGS => {
                self.settings = text
                    .and_then(|text| Settings::decode(&text))
                    .unwrap_or_default();
                if self.settings.sideways {
                    context.set_orientation(self.orientation());
                }
                self.view = if self.settings.ready {
                    View::Board
                } else {
                    View::Home
                };
            }
            LIST => {
                if let Some(text) = text {
                    self.take_list(&text);
                }
            }
            CALENDAR => self.linked = text.map(|text| notes::decode(&text)).unwrap_or_default(),
            _ => return,
        }
        self.waiting = self.waiting.saturating_sub(1);
        if self.waiting == 0 {
            self.write_out();
            self.draw(context);
            self.incoming.look(context);
            self.fetch_if_due(context);
            self.stay_awake(context);
        }
    }

    fn on_save(&mut self, context: &mut Context, key: &str, result: StoreResult) {
        let saved = matches!(result, StoreResult::Saved { .. });
        let kept = match (self.keeping, key) {
            (Some(Keeping::Link), SETTINGS) | (Some(Keeping::List), LIST) => {
                self.keeping = None;
                true
            }
            _ => false,
        };
        if !saved && (kept || key == SETTINGS) {
            self.trouble = Some(
                "The reader has no room left to save this. Remove something and try again."
                    .to_owned(),
            );
        }
        if kept {
            let next = self.incoming.settle(context, saved);
            self.arrived(context, next);
        }
        if kept || !saved {
            self.draw(context);
        }
    }

    fn on_shelf(&mut self, context: &mut Context, name: &str, result: StoreResult) {
        if name == CALENDAR_FILE {
            if let Some(load) = &mut self.file_load {
                match load.advance(context, &result) {
                    ShelfProgress::Done => {
                        let bytes = self.file_load.take().map(ShelfDownload::take);
                        self.file = bytes.map(|bytes| kobo_ics::text(&bytes));
                        self.write_out();
                        self.draw(context);
                    }
                    ShelfProgress::Failed(_) => self.file_load = None,
                    ShelfProgress::Moving { .. } | ShelfProgress::Elsewhere => {}
                }
            } else if let Some(save) = &mut self.file_save {
                let done = match save.advance(context, &result) {
                    ShelfProgress::Done => true,
                    ShelfProgress::Failed(_) => {
                        self.trouble = Some(
                            "The reader has no room left for the calendar that was sent."
                                .to_owned(),
                        );
                        false
                    }
                    ShelfProgress::Moving { .. } | ShelfProgress::Elsewhere => return,
                };
                self.file_save = None;
                let next = self.incoming.settle(context, done);
                self.arrived(context, next);
                self.draw(context);
            }
            return;
        }
        if let Some(arrival) = self.incoming.on_shelf(context, name, &result) {
            self.arrived(context, Some(arrival));
            self.draw(context);
        }
    }

    fn on_task(&mut self, context: &mut Context, task: TaskId, outcome: TaskOutcome) {
        if self.tick == Some(task) {
            self.tick = None;
            // A clock running behind another app, or while the reader goes to
            // sleep, has nothing to draw. Coming back starts it again.
            if !self.away {
                self.minute(context);
            }
        } else if self.fetch == Some(task) {
            self.fetch = None;
            self.fetched(context, outcome);
            self.draw(context);
        }
    }

    fn on_action(&mut self, context: &mut Context, action: ActionId) {
        self.touched = self.elapsed();
        match self.entry.handle(action) {
            Some(Typing::Submitted(typed)) => self.typed_link(context, &typed),
            Some(Typing::Cancelled) => self.link_error = None,
            Some(_) => {}
            None => self.chosen(context, action),
        }
        self.draw(context);
    }

    fn on_device_result(
        &mut self,
        context: &mut Context,
        request: DeviceRequest,
        result: DeviceResult,
    ) {
        if matches!(request, DeviceRequest::KeepAwake { .. }) {
            self.awake_refused = match result {
                DeviceResult::Denied(reason) => Some(reason),
                _ => None,
            };
            if self.view != View::Board {
                self.draw(context);
            }
        }
    }

    fn on_background(&mut self, context: &mut Context) {
        self.away = true;
        self.awake_asked = None;
        context.device().allow_sleep();
    }

    fn on_foreground(&mut self, context: &mut Context) {
        self.away = false;
        self.touched = self.elapsed();
        // Another app has had the panel, and the picture may be gone with it.
        self.drawn = None;
        self.incoming.look(context);
        self.minute(context);
    }

    fn on_resume(&mut self, context: &mut Context) {
        self.on_foreground(context);
    }
}

fn main() -> ExitCode {
    match kobo_sdk::run("dayboard", DayBoard::new(Box::new(SystemClock::reader()))) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("kobo-dayboard: {error}");
            ExitCode::FAILURE
        }
    }
}
