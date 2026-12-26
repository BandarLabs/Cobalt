//! Book Clock: the time, told by a line from a novel that names it.
//!
//! The page holds one passage with its time in heavier type, and the book it
//! is from. It changes when the minute does. Some minutes are named by no book
//! in the set, and then the passage for the last minute before is shown under
//! the time in figures, so the clock is never wrong.
//!
//! The clock can be read only while it is open. The app cannot wake a reader
//! that has gone to sleep and cannot draw on its sleep screen, so it asks the
//! reader to stay awake, and says so when the reader will not.

mod lines;
mod screens;

use kobo_json::{ObjectBuilder, Value};
use kobo_sdk::clock::{Clock, SystemClock};
use kobo_sdk::{
    action_id, ActionId, Context, DenyReason, DeviceRequest, DeviceResult, KoboApp, StoreResult,
    Task, TaskId, TaskOutcome,
};
use kobo_state::record::{Error, Schema};
use lines::{half_of, Half, Lines, Told, DAY, FACE};
use std::process::ExitCode;
use std::time::Duration;

const APP: &str = "bookclock";
const SETTINGS_KEY: &str = "settings";

/// How long each request to stay awake lasts. Longer than the minute between
/// two of them, so the reader does not doze between one and the next, and
/// short enough to end by itself soon after the clock stops asking.
const AWAKE_SECONDS: u64 = 150;

const MENU: &str = "menu";
const BACK_PAGE: &str = "page-back";
const NEXT_PAGE: &str = "page-next";
const ANOTHER: &str = "another";
const HOURS: &str = "hours";
const BOOKS: &str = "books";
const SETTINGS: &str = "settings";
const TWELVE: &str = "twelve-hours";
const TWENTY_FOUR: &str = "twenty-four-hours";
const FIGURES: &str = "figures";
const SAVE_AGAIN: &str = "save-again";
const TRY_AGAIN: &str = "try-again";

/// What a list of lines is a list of.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Of {
    /// An hour of the day.
    Hour(u16),
    /// A book, by its place in the set.
    Book(usize),
}

/// Which screen is on the panel. Each knows what Back returns to.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum View {
    #[default]
    Clock,
    Menu,
    Settings,
    Hours,
    /// The letters the books are under.
    Books,
    /// The books under one letter.
    Shelf(char),
    Lines(Of),
    /// One line out of a list, by its place in the list.
    Line(Of, usize),
}

struct BookClock {
    clock: Box<dyn Clock>,
    lines: Lines,
    view: View,
    /// The page of whichever list is showing, and of the shelf behind a
    /// book.
    page: usize,
    shelf_page: usize,
    /// How many times another line was asked for in this minute.
    turned: usize,
    minute: Option<u16>,
    tick: Option<TaskId>,
    twenty_four: bool,
    figures: bool,
    unsaved: bool,
    awake_refused: Option<DenyReason>,
}

impl Default for BookClock {
    fn default() -> Self {
        Self::with_clock(Box::new(SystemClock::reader()))
    }
}

fn settings_schema() -> Schema {
    Schema::new("bookclock.settings", 1, 1024).expect("fixed settings schema")
}

fn encode_settings(twenty_four: bool, figures: bool) -> Vec<u8> {
    let settings = ObjectBuilder::new()
        .set("twenty_four", twenty_four)
        .set("figures", figures)
        .build();
    settings_schema().encode(&settings).unwrap_or_default()
}

/// The settings as `(twenty_four, figures)`. A record that cannot be read
/// gives the ones a new clock has.
fn decode_settings(bytes: Option<&[u8]>) -> (bool, bool) {
    let settings = settings_schema()
        .restore(bytes, |_, _| Err(Error::MigrationUnavailable))
        .ok()
        .flatten();
    let on = |key: &str| {
        settings
            .as_ref()
            .and_then(|settings| settings.payload.get(key))
            .and_then(Value::as_bool)
            .unwrap_or(false)
    };
    (on("twenty_four"), on("figures"))
}

impl BookClock {
    fn with_clock(clock: Box<dyn Clock>) -> Self {
        Self {
            clock,
            lines: Lines::default(),
            view: View::default(),
            page: 0,
            shelf_page: 0,
            turned: 0,
            minute: None,
            tick: None,
            twenty_four: false,
            figures: false,
            unsaved: false,
            awake_refused: None,
        }
    }

    /// The minute of the day, or `None` when the reader will not say.
    fn now(&self) -> Option<u16> {
        let (hour, minute) = self.clock.now().ok()?.hour_minute()?;
        Some(u16::from(hour) * 60 + u16::from(minute))
    }

    /// The line for now. The day turns it, and so does asking for another.
    fn told(&self, minute: u16) -> Option<Told> {
        let day = self
            .clock
            .now()
            .ok()
            .and_then(kobo_sdk::clock::Snapshot::local_day)
            .and_then(|day| usize::try_from(day).ok())
            .unwrap_or(0);
        self.lines.tell(minute, day.wrapping_add(self.turned))
    }

    /// `minute` of the day in figures, as the settings have it.
    fn figures_for(&self, minute: u16) -> String {
        let (hour, past) = (minute / 60 % 24, minute % 60);
        if self.twenty_four {
            return format!("{hour:02}:{past:02}");
        }
        let half = if minute % DAY < FACE { "am" } else { "pm" };
        format!("{}:{past:02} {half}", (hour + 11) % 12 + 1)
    }

    /// The lines in a list.
    fn listed(&self, of: Of) -> Vec<usize> {
        match of {
            Of::Hour(hour) => self.lines.hour(hour),
            Of::Book(book) => self.lines.lines_of(book),
        }
    }

    /// The minute of the day a listed line is shown as.
    fn listed_minute(&self, of: Of, line: usize) -> u16 {
        let half = match of {
            Of::Hour(hour) => half_of(hour * 60),
            Of::Book(_) => Half::Either,
        };
        self.lines.all()[line].minute(half)
    }

    fn stay_awake(context: &mut Context) {
        context
            .device()
            .keep_awake(Duration::from_secs(AWAKE_SECONDS));
    }

    /// Waits for the minute to end.
    ///
    /// A wait begun before the reader slept ends at the wrong moment, so each
    /// new one takes the place of the one before.
    fn wait_for_the_minute(&mut self, context: &mut Context) {
        if let Some(tick) = self.tick.take() {
            context.cancel(tick);
        }
        let into = self
            .clock
            .now()
            .map_or(0, |now| now.unix_millis / 1000 % 60);
        self.tick = context.spawn(Task::Sleep {
            seconds: u32::try_from(60 - into).unwrap_or(60),
        });
    }

    /// Draws the clock again if the minute has changed since it was drawn.
    fn keep_time(&mut self, context: &mut Context) {
        let now = self.now();
        if now != self.minute {
            self.minute = now;
            self.turned = 0;
            if matches!(self.view, View::Clock | View::Menu) {
                self.show(context);
            }
        }
        Self::stay_awake(context);
        self.wait_for_the_minute(context);
    }

    fn save(&mut self, context: &mut Context) {
        context.store().save(
            SETTINGS_KEY,
            encode_settings(self.twenty_four, self.figures),
        );
    }

    fn go(&mut self, context: &mut Context, view: View) {
        self.view = view;
        self.show(context);
    }

    fn back(&mut self, context: &mut Context) {
        self.view = match self.view {
            View::Clock | View::Menu => View::Clock,
            View::Settings | View::Hours | View::Books => View::Menu,
            View::Lines(Of::Hour(_)) => View::Hours,
            View::Shelf(_) => View::Books,
            View::Lines(Of::Book(book)) => {
                self.page = self.shelf_page;
                View::Shelf(self.lines.books()[book].letter)
            }
            View::Line(of, _) => View::Lines(of),
        };
        self.show(context);
    }

    /// Turns the page of a list, or goes to the next line of one being read,
    /// or on the clock to another line for the same minute.
    fn turn(&mut self, context: &mut Context, forward: bool) {
        let step = |at: usize| {
            if forward {
                at.saturating_add(1)
            } else {
                at.saturating_sub(1)
            }
        };
        match self.view {
            View::Clock => self.another(context),
            View::Shelf(_) | View::Lines(_) => {
                self.page = step(self.page);
                self.show(context);
            }
            View::Line(of, at) => {
                let to = step(at);
                if to != at && to < self.listed(of).len() {
                    self.go(context, View::Line(of, to));
                }
            }
            _ => {}
        }
    }

    fn another(&mut self, context: &mut Context) {
        let more = self
            .minute
            .and_then(|minute| self.told(minute))
            .is_some_and(|told| told.of > 1);
        if more {
            self.turned += 1;
        }
        if more || self.view != View::Clock {
            self.go(context, View::Clock);
        }
    }

    fn open_listed(&mut self, context: &mut Context, action: ActionId) {
        match self.view {
            View::Hours => {
                if let Some(hour) =
                    (0..24).find(|hour| action == action_id(&format!("hour-{hour}")))
                {
                    self.page = 0;
                    self.go(context, View::Lines(Of::Hour(hour)));
                }
            }
            View::Books => {
                if let Some(letter) = self.lines.letters().into_iter().find(|letter| {
                    action == action_id(&format!("letter-{}", letter.to_ascii_lowercase()))
                }) {
                    self.page = 0;
                    self.go(context, View::Shelf(letter));
                }
            }
            View::Shelf(letter) => {
                let books = self.lines.shelf(letter);
                if let Some(at) =
                    (0..books.len()).find(|at| action == action_id(&format!("book-{at}")))
                {
                    self.shelf_page = self.page;
                    self.page = 0;
                    self.go(context, View::Lines(Of::Book(books[at])));
                }
            }
            View::Lines(of) => {
                if let Some(at) =
                    (0..self.listed(of).len()).find(|at| action == action_id(&format!("line-{at}")))
                {
                    self.go(context, View::Line(of, at));
                }
            }
            _ => {}
        }
    }
}

impl KoboApp for BookClock {
    fn on_start(&mut self, context: &mut Context) {
        context.store().load(SETTINGS_KEY);
        self.minute = self.now();
        self.show(context);
        Self::stay_awake(context);
        self.wait_for_the_minute(context);
    }

    fn on_action(&mut self, context: &mut Context, action: ActionId) {
        if action == ActionId::BACK {
            self.back(context);
        } else if action == action_id(MENU) {
            // Reading one line of a list, the middle of the page does what
            // Back does: the list is what there is to go to.
            if matches!(self.view, View::Line(..)) {
                self.back(context);
            } else {
                self.go(context, View::Menu);
            }
        } else if action == action_id(BACK_PAGE) {
            self.turn(context, false);
        } else if action == action_id(NEXT_PAGE) {
            self.turn(context, true);
        } else if action == action_id(ANOTHER) {
            self.another(context);
        } else if action == action_id(HOURS) {
            self.go(context, View::Hours);
        } else if action == action_id(BOOKS) {
            self.go(context, View::Books);
        } else if action == action_id(SETTINGS) {
            self.go(context, View::Settings);
        } else if action == action_id(TWELVE) || action == action_id(TWENTY_FOUR) {
            self.twenty_four = action == action_id(TWENTY_FOUR);
            self.save(context);
            self.show(context);
        } else if action == action_id(FIGURES) {
            self.figures = !self.figures;
            self.save(context);
            self.show(context);
        } else if action == action_id(SAVE_AGAIN) {
            self.save(context);
        } else if action == action_id(TRY_AGAIN) {
            self.minute = self.now();
            self.show(context);
        } else {
            self.open_listed(context, action);
        }
    }

    fn on_page_turn(&mut self, context: &mut Context, forward: bool) {
        self.turn(context, forward);
    }

    fn on_load(&mut self, context: &mut Context, key: &str, result: StoreResult) {
        if key != SETTINGS_KEY {
            return;
        }
        if let StoreResult::Loaded { value, .. } = result {
            let before = (self.twenty_four, self.figures);
            (self.twenty_four, self.figures) = decode_settings(value.as_deref());
            if before != (self.twenty_four, self.figures) {
                self.show(context);
            }
        }
    }

    fn on_save(&mut self, context: &mut Context, key: &str, result: StoreResult) {
        if key != SETTINGS_KEY {
            return;
        }
        let unsaved = matches!(result, StoreResult::Denied(_));
        if unsaved != self.unsaved {
            self.unsaved = unsaved;
            if self.view == View::Settings {
                self.show(context);
            }
        }
    }

    fn on_task(&mut self, context: &mut Context, task: TaskId, outcome: TaskOutcome) {
        if self.tick != Some(task) {
            return;
        }
        self.tick = None;
        // The reader cancels every wait when it sleeps, and would cancel a
        // new one as well. Waking starts the next, in `on_resume`.
        if !matches!(outcome, TaskOutcome::Cancelled) {
            self.keep_time(context);
        }
    }

    fn on_resume(&mut self, context: &mut Context) {
        self.keep_time(context);
    }

    fn on_foreground(&mut self, context: &mut Context) {
        // Another app has had the panel, so the page is drawn even if the
        // minute is the same one.
        self.minute = self.now();
        self.show(context);
        self.keep_time(context);
    }

    /// Lets the reader sleep again. The runtime keeps the application alive
    /// off the panel, so what it last asked for would otherwise still hold.
    fn on_background(&mut self, context: &mut Context) {
        context.device().allow_sleep();
        if let Some(tick) = self.tick.take() {
            context.cancel(tick);
        }
    }

    fn on_device_result(
        &mut self,
        context: &mut Context,
        request: DeviceRequest,
        result: DeviceResult,
    ) {
        if let DeviceRequest::KeepAwake { .. } = request {
            let refused = match result {
                DeviceResult::Denied(reason) => Some(reason),
                _ => None,
            };
            if refused != self.awake_refused {
                self.awake_refused = refused;
                if self.view == View::Menu {
                    self.show(context);
                }
            }
        }
    }
}

fn main() -> ExitCode {
    match kobo_sdk::run(APP, BookClock::default()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("kobo-bookclock: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests;
