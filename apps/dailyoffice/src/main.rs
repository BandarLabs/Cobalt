//! Daily Office: Morning and Evening Prayer for the day, set in order with
//! its psalms, readings and collects.
//!
//! An office said from the book needs a finger in five places: the order of
//! service, the lectionary at the back, the psalter, the collects, and a
//! Bible. Which page each finger goes to depends on a date that depends on
//! the moon. This works all of that out, and what is left is one text to read
//! from beginning to end.

mod cal;
mod cite;
mod keep;
mod lectionary;
mod names;
mod office;
#[cfg(test)]
mod screen_tests;
mod screens;
#[cfg(test)]
mod tests;
mod texts;

use cal::{Day, FIRST_YEAR, LAST_YEAR};
use keep::{Kept, Place, Settings};
use kobo_bookview::{BookView, Step};
use kobo_read::{Memory, Outcome};
use kobo_sdk::clock::{Clock, SystemClock};
use kobo_sdk::{
    action_id, ActionId, Context, DeviceRequest, DeviceResult, KoboApp, StoreResult, TaskId,
    TaskOutcome,
};
use lectionary::{Office, Sharing};
use std::process::ExitCode;

const APP: &str = "dailyoffice";
const STATE: &str = "office-state";

/// Earlier than this the reader has lost the date and started again from the
/// beginning of its own time.
const EARLIEST_CLOCK: i32 = 2024;

/// The hour from which the evening office is the one offered first.
const AFTERNOON: u8 = 15;

/// Which settings are showing.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum Tab {
    #[default]
    Readings,
    Prayers,
    Sources,
}

impl Tab {
    const ALL: [Self; 3] = [Self::Readings, Self::Prayers, Self::Sources];

    const fn name(self) -> &'static str {
        match self {
            Self::Readings => "tab-readings",
            Self::Prayers => "tab-prayers",
            Self::Sources => "tab-sources",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum View {
    /// Nothing has come back from the store yet.
    Starting,
    Today,
    Office(Office),
    /// A month, by its year and number.
    Calendar(i32, u8),
    Settings(Tab),
}

struct DailyOffice {
    clock: Box<dyn Clock>,
    view: View,
    /// The page of the settings, where the type is too large for one.
    leaf: usize,
    settings: Settings,
    /// The date the clock last gave, or nothing while it is not set.
    today: Option<Day>,
    /// The day being shown.
    day: Day,
    /// The day an office was last read on, and where each of its two was
    /// left, morning first. Kept apart from the day being shown, so that a
    /// look at tomorrow does not lose the place in today.
    read: Day,
    offices: [Option<Memory>; 2],
    /// How the last office was being read, which the next one opens with: its
    /// type size, and whether its bar was pinned.
    manner: Memory,
    book: BookView,
    light: Option<u8>,
    /// The record as last written, so that a tap which changes nothing writes
    /// nothing.
    written: Vec<u8>,
    trouble: Option<&'static str>,
}

const fn index(office: Office) -> usize {
    match office {
        Office::Morning => 0,
        Office::Evening => 1,
    }
}

impl Default for DailyOffice {
    fn default() -> Self {
        Self::with_clock(Box::new(SystemClock::reader()))
    }
}

impl DailyOffice {
    fn with_clock(clock: Box<dyn Clock>) -> Self {
        let mut app = Self {
            clock,
            view: View::Starting,
            leaf: 0,
            settings: Settings::default(),
            today: None,
            day: cal::advent(EARLIEST_CLOCK),
            read: cal::advent(EARLIEST_CLOCK),
            offices: [None, None],
            manner: Memory::default(),
            book: BookView::new(),
            light: None,
            written: Vec::new(),
            trouble: None,
        };
        app.today = app.clock_day();
        if let Some(today) = app.today {
            app.day = today;
        }
        app
    }

    fn clock_day(&self) -> Option<Day> {
        let day = Day::from_number(self.clock.now().ok()?.local_day()?)?;
        (day.year() >= EARLIEST_CLOCK).then_some(day)
    }

    /// The office most likely wanted, on the day it is.
    fn due(&self) -> Option<Office> {
        if self.today != Some(self.day) {
            return None;
        }
        let (hour, _) = self.clock.now().ok()?.hour_minute()?;
        Some(if hour < AFTERNOON {
            Office::Morning
        } else {
            Office::Evening
        })
    }

    fn show(&self, context: &mut Context) {
        let metrics = context.metrics();
        context.set_screen(self.screen(&metrics));
    }

    /// Takes up what was kept, and opens where it was left if that was today.
    fn adopt(&mut self, context: &mut Context, kept: Kept) {
        self.settings = kept.settings;
        if let Some(memory) = kept.offices.iter().flatten().next() {
            self.manner = plain(memory);
        }
        self.view = View::Today;
        if kept.clock != self.today {
            return;
        }
        if let Some(day) = kept.day {
            self.day = day;
        }
        if let Some(read) = kept.read {
            self.read = read;
            self.offices = kept.offices;
        }
        match kept.place {
            Place::Today => {}
            Place::Office(office) => self.open(context, office),
            Place::Calendar => self.open_calendar(),
            Place::Settings => self.view = View::Settings(Tab::default()),
        }
    }

    fn open(&mut self, context: &mut Context, office: Office) {
        let seen = cal::observe(self.day);
        let document = office::compose(&seen, office, self.settings);
        let mut memory = self
            .left_at(office)
            .cloned()
            .unwrap_or_else(|| self.manner.clone());
        // The lamp is the reader's, not this page's, so its level is asked
        // for afresh and an old one is not shown as if it were true.
        memory.light = None;
        self.book.close(context);
        self.book.open_incremental(context, document, memory);
        if let Some(level) = self.light {
            self.book.took_light(level);
        }
        self.view = View::Office(office);
    }

    fn open_calendar(&mut self) {
        let (year, month, _) = self.day.date();
        self.view = View::Calendar(year, month);
    }

    /// Puts the open office away, keeping its place.
    fn leave(&mut self, context: &mut Context) {
        self.note_place();
        self.book.close(context);
        self.view = View::Today;
        self.follow_clock();
    }

    fn note_place(&mut self) {
        if let (View::Office(office), Some(memory)) = (self.view, self.book.memory()) {
            self.manner = plain(memory);
            if self.read != self.day {
                self.read = self.day;
                self.offices = [None, None];
            }
            self.offices[index(office)] = Some(memory.clone());
        }
    }

    /// Where an office of the day being shown was left, if it was opened.
    fn left_at(&self, office: Office) -> Option<&Memory> {
        self.offices[index(office)]
            .as_ref()
            .filter(|_| self.read == self.day)
    }

    /// Writes what is kept, if any of it has changed.
    fn keep(&mut self, context: &mut Context) {
        if self.view == View::Starting {
            return;
        }
        self.note_place();
        let kept = Kept {
            settings: self.settings,
            clock: self.today,
            day: Some(self.day),
            read: Some(self.read),
            place: match self.view {
                View::Starting | View::Today => Place::Today,
                View::Office(office) => Place::Office(office),
                View::Calendar(..) => Place::Calendar,
                View::Settings(_) => Place::Settings,
            },
            offices: self.offices.clone(),
        };
        let bytes = kept.encode();
        if bytes != self.written {
            context.store().save(STATE, bytes.clone());
            self.written = bytes;
        }
    }

    /// Turns to the new day after midnight, unless an office is open or
    /// another day was chosen.
    fn follow_clock(&mut self) {
        let now = self.clock_day();
        if now == self.today || matches!(self.view, View::Office(_)) {
            return;
        }
        if self.today.is_none() || self.today == Some(self.day) {
            if let Some(now) = now {
                self.day = now;
            }
        }
        self.today = now;
    }

    /// Changes how the office is set. The place in an office half read is
    /// given up, because the pages before it are no longer the same pages.
    fn change(&mut self, change: impl FnOnce(&mut Settings)) {
        let before = self.settings;
        change(&mut self.settings);
        if self.settings != before {
            self.offices = [None, None];
        }
    }

    /// Answers a tap while an office is open. Whether it was the page's own.
    fn read_on(&mut self, context: &mut Context, action: ActionId) {
        match self.book.act(context, action) {
            Some(Outcome::Close) => self.leave(context),
            Some(Outcome::Light(level)) => {
                self.light = Some(level);
                context.device().set_frontlight(level);
            }
            Some(Outcome::Save | Outcome::Repaint | Outcome::Elsewhere) => {}
            None if action == ActionId::BACK => self.leave(context),
            None => return,
        }
        self.keep(context);
        self.show(context);
    }

    fn today_tap(&mut self, context: &mut Context, action: ActionId) {
        if let Some(office) = Office::BOTH
            .into_iter()
            .find(|office| action == action_id(office.name()))
        {
            self.open(context, office);
        } else if action == action_id("day-before") {
            self.day = self.day.moved(-1);
        } else if action == action_id("day-after") {
            self.day = self.day.moved(1);
        } else if action == action_id("today") {
            if let Some(today) = self.today {
                self.day = today;
            }
        } else if action == action_id("calendar") {
            self.open_calendar();
        } else if action == action_id("settings") {
            self.leaf = 0;
            self.view = View::Settings(Tab::default());
        }
    }

    fn calendar_tap(&mut self, action: ActionId, year: i32, month: u8) {
        if action == ActionId::BACK {
            self.view = View::Today;
        } else if action == action_id("month-before") {
            self.turn_month(year, month, false);
        } else if action == action_id("month-after") {
            self.turn_month(year, month, true);
        } else if action == action_id("this-month") {
            if let Some(today) = self.today {
                let (year, month, _) = today.date();
                self.view = View::Calendar(year, month);
            }
        } else if let Some(day) = screens::month_days(year, month)
            .into_iter()
            .find(|day| action == action_id(&screens::day_name(*day)))
        {
            self.day = day;
            self.view = View::Today;
        }
    }

    fn turn_month(&mut self, year: i32, month: u8, forward: bool) {
        let (year, month) = match (month, forward) {
            (12, true) => (year + 1, 1),
            (1, false) => (year - 1, 12),
            (month, true) => (year, month + 1),
            (month, false) => (year, month - 1),
        };
        if (FIRST_YEAR..=LAST_YEAR).contains(&year) {
            self.view = View::Calendar(year, month);
        }
    }

    fn settings_tap(&mut self, context: &Context, action: ActionId, tab: Tab) {
        if action == ActionId::BACK {
            self.view = View::Today;
        } else if action == action_id("leaf-before") {
            self.leaf = self.leaf.saturating_sub(1);
        } else if action == action_id("leaf-after") {
            let leaves = self.settings_leaves(tab, &context.metrics()).len();
            self.leaf = (self.leaf + 1).min(leaves.saturating_sub(1));
        } else if let Some(tab) = Tab::ALL
            .into_iter()
            .find(|tab| action == action_id(tab.name()))
        {
            self.leaf = 0;
            self.view = View::Settings(tab);
        } else if let Some(sharing) = Sharing::ALL
            .into_iter()
            .find(|sharing| action == action_id(sharing.name()))
        {
            self.change(|settings| settings.sharing = sharing);
        } else if action == action_id("optional") {
            self.change(|settings| settings.optional = !settings.optional);
        } else if action == action_id("numbers") {
            self.change(|settings| settings.numbers = !settings.numbers);
        } else if action == action_id("confession") {
            self.change(|settings| settings.confession = !settings.confession);
        } else if action == action_id("priest") {
            self.change(|settings| settings.priest = !settings.priest);
        } else if action == action_id("contemporary") {
            self.change(|settings| settings.contemporary = !settings.contemporary);
        } else if action == action_id("suffrages") {
            self.change(|settings| settings.second_suffrages = !settings.second_suffrages);
        }
    }
}

/// How an office was being read, without where in it.
fn plain(memory: &Memory) -> Memory {
    Memory {
        scale: memory.scale,
        full_page: memory.full_page,
        ..Memory::default()
    }
}

impl KoboApp for DailyOffice {
    fn on_start(&mut self, context: &mut Context) {
        context.device().read_frontlight();
        context.store().load(STATE);
        self.show(context);
    }

    fn on_load(&mut self, context: &mut Context, key: &str, result: StoreResult) {
        if key != STATE || self.view != View::Starting {
            return;
        }
        match result {
            StoreResult::Loaded {
                value: Some(bytes), ..
            } => {
                let kept = Kept::decode(&bytes);
                self.written = bytes;
                self.adopt(context, kept);
            }
            StoreResult::Loaded { value: None, .. } => self.view = View::Today,
            _ => {
                self.trouble = Some("Your settings could not be read. The usual ones are in use.");
                self.view = View::Today;
            }
        }
        self.show(context);
    }

    fn on_save(&mut self, context: &mut Context, key: &str, result: StoreResult) {
        if key != STATE {
            return;
        }
        let trouble = matches!(result, StoreResult::Denied(_)).then_some(
            "Your place could not be saved. Free some space on the reader and try again.",
        );
        if trouble.is_some() {
            // So that the next change is written, even if it only puts back
            // what was here before.
            self.written.clear();
        }
        if trouble != self.trouble {
            self.trouble = trouble;
            if self.view == View::Today {
                self.show(context);
            }
        }
    }

    fn on_action(&mut self, context: &mut Context, action: ActionId) {
        match self.view {
            View::Starting => return,
            View::Office(_) => {
                self.read_on(context, action);
                return;
            }
            View::Today => self.today_tap(context, action),
            View::Calendar(year, month) => self.calendar_tap(action, year, month),
            View::Settings(tab) => self.settings_tap(context, action, tab),
        }
        self.keep(context);
        self.show(context);
    }

    fn on_page_turn(&mut self, context: &mut Context, forward: bool) {
        let name = match (self.view, forward) {
            (View::Office(_), true) => kobo_read::action::FORWARD,
            (View::Office(_), false) => kobo_read::action::BACK,
            (View::Today, true) => "day-after",
            (View::Today, false) => "day-before",
            (View::Calendar(..), true) => "month-after",
            (View::Calendar(..), false) => "month-before",
            (View::Settings(_), true) => "leaf-after",
            (View::Settings(_), false) => "leaf-before",
            (View::Starting, _) => return,
        };
        self.on_action(context, action_id(name));
    }

    fn on_task(&mut self, context: &mut Context, task: TaskId, outcome: TaskOutcome) {
        if self.book.woke(context, task, &outcome) == Step::Repaint
            && matches!(self.view, View::Office(_))
        {
            self.show(context);
        }
    }

    fn on_device_result(
        &mut self,
        context: &mut Context,
        _request: DeviceRequest,
        result: DeviceResult,
    ) {
        if let DeviceResult::Frontlight { percent } = result {
            self.light = Some(percent);
            if self.book.took_light(percent) {
                self.show(context);
            }
        }
    }

    fn on_background(&mut self, context: &mut Context) {
        self.keep(context);
    }

    fn on_foreground(&mut self, context: &mut Context) {
        self.follow_clock();
        // The size of the reader's type may have been changed in Settings
        // while this was out of sight.
        let metrics = context.metrics();
        self.book.reflow(&metrics);
        self.show(context);
    }

    /// A reader left asleep overnight wakes on the new day.
    fn on_resume(&mut self, context: &mut Context) {
        self.on_foreground(context);
    }
}

fn main() -> ExitCode {
    match kobo_sdk::run(APP, DailyOffice::default()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("kobo-dailyoffice: {error}");
            ExitCode::FAILURE
        }
    }
}
