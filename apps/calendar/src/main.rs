//! Calendar: the owner's calendars as the pages of a printed diary.
//!
//! The calendars come from private links, sent once from the computer in a
//! text file. The reader keeps a copy of each, so every page is there without
//! a network and says how old it is. Nothing in them can be changed from here.
//! A timetable, the week that repeats, is one more page of the diary and is
//! typed on the reader or sent as a file; see `timetable`.
//!
//! A link opens the calendar to whoever has it. It is never drawn, never put
//! in a message and never logged; see `link`.

mod agenda;
mod copies;
mod diary;
mod fit;
mod incoming;
mod link;
mod pen;
mod screens;
mod sent;
mod state;
mod timetable;
mod words;

#[cfg(test)]
mod tests;

use agenda::Agenda;
use copies::Writing;
use incoming::Incoming;
use kobo_ics::{Calendar, Clock, Day, Moment};
use kobo_sdk::clock::{Clock as Watch, Snapshot, SystemClock};
use kobo_sdk::prelude::*;
use kobo_sdk::{PictureHandle, Task, TaskId, TaskOutcome};
use sent::Notice;
use state::{Book, Place, Settings, Tab};
use std::collections::{BTreeMap, VecDeque};
use std::process::ExitCode;
use std::time::Duration;
use timetable::keep::{self, Spot};
use timetable::table::Present;

const MINUTE_MS: u64 = 60_000;
const HOUR_MS: u64 = 60 * MINUTE_MS;
/// Each request to stay awake outlasts the next one by a few minutes.
const AWAKE_ASK_MS: u64 = 10 * MINUTE_MS;
const AWAKE_FOR: Duration = Duration::from_secs(15 * 60);

/// The page shown under the last name in the bar.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum Sheet {
    #[default]
    List,
    Add,
    Settings,
    One(u32),
    Remove(u32),
    AddTable,
    /// A timetable's own page: its name and how its weeks go.
    Table(u32),
}

/// What on the page on show changes by itself as time goes by.
#[derive(Clone, Debug, Eq, PartialEq)]
struct Showing {
    today: Day,
    /// The events going on now, by their place in today.
    events: Vec<usize>,
    /// What is on in each timetable on the page, by its number.
    lessons: Vec<(u32, Present)>,
}

struct CalendarApp {
    watch: Box<dyn Watch>,
    /// Records still to come from the store.
    loading: u8,
    book: Book,
    settings: Settings,
    place: Place,
    sheet: Sheet,
    /// The page of a long event. It is not worth remembering.
    event_page: usize,
    timetable: timetable::State,

    /// The calendars themselves, by number.
    calendars: BTreeMap<u32, Calendar>,
    failures: BTreeMap<u32, String>,
    to_read: VecDeque<u32>,
    reading: Option<(u32, String, ShelfDownload)>,
    writing: VecDeque<Writing>,
    to_ask: VecDeque<u32>,
    asking: Option<(TaskId, u32)>,
    next_refresh: u64,

    incoming: Incoming,
    /// Whether the owner asked just now if a file has come.
    looking: bool,
    /// Whether a sent file waits for the record of calendars or timetables to
    /// be written, and how many writings of them are under way.
    handing: bool,
    saves: u32,
    notice: Option<Notice>,

    /// The events of the days last looked at.
    agenda: Option<Agenda>,
    pictures: Vec<PictureHandle>,
    next_picture: u32,
    /// How many pages the day or list on show has.
    pages: usize,
    /// What on the page changes by itself, as it was last drawn.
    present: Option<Showing>,

    tick: Option<TaskId>,
    away: bool,
    awake_asked: Option<u64>,
    awake_refused: Option<DenyReason>,
}

impl CalendarApp {
    fn new(watch: Box<dyn Watch>) -> Self {
        Self {
            watch,
            loading: 5,
            book: Book::default(),
            settings: Settings::default(),
            place: Place::default(),
            sheet: Sheet::List,
            event_page: 0,
            timetable: timetable::State::new(),
            calendars: BTreeMap::new(),
            failures: BTreeMap::new(),
            to_read: VecDeque::new(),
            reading: None,
            writing: VecDeque::new(),
            to_ask: VecDeque::new(),
            asking: None,
            next_refresh: 0,
            incoming: Incoming::default(),
            looking: false,
            handing: false,
            saves: 0,
            notice: None,
            agenda: None,
            pictures: Vec::new(),
            next_picture: 0,
            pages: 1,
            present: None,
            tick: None,
            away: false,
            awake_asked: None,
            awake_refused: None,
        }
    }

    // ---- Time ----

    fn snapshot(&self) -> Option<Snapshot> {
        self.watch.now().ok()
    }

    fn unix_millis(&self) -> u64 {
        self.snapshot().map_or(0, |now| now.unix_millis)
    }

    /// Milliseconds that only go forward, for measuring waits.
    fn elapsed(&self) -> u64 {
        self.snapshot().map_or(0, |now| now.monotonic_millis)
    }

    fn now(&self) -> Option<Moment> {
        self.snapshot()
            .map(|now| Moment::from_millis(now.unix_millis, now.utc_offset_minutes))
            // A reader whose battery ran out counts from its beginning again.
            .filter(|now| now.day.year >= 2020)
    }

    /// The clock events are shown on.
    fn clock(&self) -> Clock {
        self.snapshot().map_or_else(
            || Clock::fixed(0),
            |now| {
                Clock::for_reader(
                    self.calendars.values(),
                    now.utc_offset_minutes,
                    now.unix_millis,
                )
            },
        )
    }

    /// Gathers the events between two days unless they are at hand.
    fn prepare(&mut self, from: Day, to: Day) {
        if self
            .agenda
            .as_ref()
            .is_some_and(|agenda| agenda.covers(from, to))
        {
            return;
        }
        let clock = self.clock();
        let shown = self
            .book
            .sources
            .iter()
            .filter(|source| source.shown)
            .filter_map(|source| Some((source.id, self.calendars.get(&source.id)?)));
        self.agenda = Some(Agenda::gather(shown, (from, to), &clock));
    }

    /// Sleeps until just after the next minute begins.
    fn arm(&mut self, context: &mut Context) {
        if let Some(tick) = self.tick.take() {
            context.cancel(tick);
        }
        let into = self.unix_millis() % MINUTE_MS / 1000;
        let seconds = u32::try_from(60 - into).unwrap_or(60).max(1);
        self.tick = context.spawn(Task::Sleep { seconds });
    }

    fn minute(&mut self, context: &mut Context) {
        self.arm(context);
        if self.loading > 0 || self.is_reading() {
            return;
        }
        self.refresh_if_due(context);
        self.stay_awake(context);
        // The panel is touched only when the day or what is going on now has
        // changed, not once a minute, and never under a finger that is typing.
        if !self.timetable.is_typing() && self.present != self.present_now() {
            self.draw(context);
        }
    }

    fn stay_awake(&mut self, context: &mut Context) {
        if !self.settings.stay || self.away {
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

    // ---- Moving about ----

    fn save_place(&self, context: &mut Context) {
        context.store().save(state::PLACE, self.place.encode());
        if let Some(now) = self.now() {
            let spot = self.timetable.spot.encode(now.day);
            context.store().save(keep::SPOT, spot);
        }
    }

    /// Everything kept from last time is read.
    fn opened(&mut self, context: &mut Context) {
        self.agenda = None;
        self.draw(context);
        self.incoming.look(context);
        if self.incoming.is_idle() {
            self.refresh_if_due(context);
        }
        self.stay_awake(context);
    }

    fn go(&mut self, tab: Tab) {
        // The name of the page already on show leads back to the present, or
        // to the front of the page's own sheets.
        if self.place.tab == tab && self.place.opened.is_none() && self.place.event.is_none() {
            self.place.anchor = None;
        }
        self.place.tab = tab;
        self.place.opened = None;
        self.place.event = None;
        self.place.page = 0;
        self.sheet = Sheet::List;
        self.timetable.leave();
        if tab == Tab::Day {
            self.place.anchor = None;
        }
    }

    /// The day the page is about.
    fn day(&self, today: Day) -> Day {
        self.place.opened.or(self.place.anchor).unwrap_or(today)
    }

    /// Goes back or on by a day, a week or a month.
    fn step(&mut self, today: Day, by: i32) {
        let days = i64::from(by);
        self.place.page = 0;
        if self.place.opened.is_some() || self.place.tab == Tab::Day {
            let day = self.day(today).add(days);
            if self.place.opened.is_some() {
                self.place.opened = Some(day);
            } else {
                self.place.anchor = Some(day).filter(|day| *day != today);
            }
            return;
        }
        let shown = self.day(today);
        let first = self.settings.first_weekday();
        let (day, is_present) = if self.place.tab == Tab::Week {
            let day = shown.add(7 * days);
            (day, day.week_start(first) == today.week_start(first))
        } else {
            let day = shown.month_start().add_months(by);
            (day, day.month_start() == today.month_start())
        };
        self.place.anchor = Some(day).filter(|_| !is_present);
    }

    fn turn(&mut self, context: &mut Context, today: Day, forward: bool) {
        if self.place.event.is_some() {
            self.event_page = if forward {
                (self.event_page + 1).min(self.pages.saturating_sub(1))
            } else {
                self.event_page.saturating_sub(1)
            };
        } else if forward && self.place.page + 1 < self.pages {
            self.place.page += 1;
        } else if !forward && self.place.page > 0 {
            self.place.page -= 1;
        } else if self.place.tab == Tab::Timetable {
            self.timetable_turn(context, today, forward);
        } else if self.place.tab != Tab::Calendars {
            self.step(today, if forward { 1 } else { -1 });
        }
    }

    fn back(&mut self) {
        if self.place.tab == Tab::Timetable {
            self.timetable_back();
            return;
        }
        if std::mem::take(&mut self.timetable.removing) {
            return;
        }
        if self.place.event.take().is_some() {
            return;
        }
        if self.place.opened.take().is_some() {
            self.place.page = 0;
            return;
        }
        self.place.page = 0;
        self.sheet = match self.sheet {
            Sheet::Remove(id) => Sheet::One(id),
            _ => Sheet::List,
        };
    }

    fn change_settings(&mut self, context: &mut Context, change: impl FnOnce(&mut Settings)) {
        change(&mut self.settings);
        context
            .store()
            .save(state::SETTINGS, self.settings.encode());
        if self.settings.stay {
            self.awake_asked = None;
            self.stay_awake(context);
        } else {
            self.awake_refused = None;
            context.device().allow_sleep();
        }
    }

    /// Does what a control on the page of calendars says.
    fn on_sheet(&mut self, context: &mut Context, today: Day, action: ActionId) {
        let before = self.sheet;
        if let Sheet::Table(id) = self.sheet {
            self.on_table(context, today, id, action);
        } else {
            self.on_sheet_control(context, today, action);
        }
        if self.sheet != before && !matches!(self.sheet, Sheet::Remove(_)) {
            self.place.page = 0;
        }
    }

    fn on_sheet_control(&mut self, context: &mut Context, today: Day, action: ActionId) {
        let is = |name: &str| action == action_id(name);
        if is("add") {
            self.sheet = Sheet::Add;
            self.place.tab = Tab::Calendars;
            self.notice = None;
        } else if is("add-table") {
            self.sheet = Sheet::AddTable;
            self.notice = None;
        } else if is("type-one") {
            self.type_table(context, today);
        } else if is("settings") {
            self.sheet = Sheet::Settings;
        } else if is("look") {
            self.look(context);
        } else if is("refresh") {
            self.notice = None;
            if let Sheet::One(id) = self.sheet {
                self.ask_for(context, &[id]);
            } else {
                self.refresh_all(context);
            }
        } else if is("sunday") {
            self.change_settings(context, |settings| settings.sunday = !settings.sunday);
        } else if is("twelve") {
            self.change_settings(context, |settings| settings.twelve = !settings.twelve);
        } else if is("stay") {
            self.change_settings(context, |settings| settings.stay = !settings.stay);
        } else if is("dismiss") {
            self.notice = None;
        } else if let Sheet::One(id) = self.sheet {
            if is("show") {
                if let Some(source) = self.book.find_mut(id) {
                    source.shown = !source.shown;
                }
                self.agenda = None;
                self.save_book(context);
            } else if is("make-table") {
                self.make_table(context, id);
            } else if is("remove") {
                self.sheet = Sheet::Remove(id);
            }
        } else if let Sheet::Remove(id) = self.sheet {
            if is("remove-now") {
                self.remove(context, id);
                self.sheet = Sheet::List;
            } else if is("keep") {
                self.sheet = Sheet::One(id);
            }
        } else if let Some(source) = self
            .book
            .sources
            .iter()
            .find(|source| action == screens::source_action(source.id))
        {
            let id = source.id;
            self.sheet = Sheet::One(id);
            self.look_for_repeats(id);
        } else if let Some(table) = self
            .timetable
            .tables
            .tables
            .iter()
            .find(|table| is(&timetable::pages::table_name(table.id)))
        {
            self.sheet = Sheet::Table(table.id);
        }
    }

    /// Opens the day or the event a tap on a diary page was for.
    fn open_tapped(&mut self, context: &mut Context, today: Day, action: ActionId) {
        let shown = self.day(today);
        let lessons = self
            .timetable
            .beside()
            .map(|table| table.id)
            .find(|id| action == diary::lessons_action(*id));
        if let Some(id) = lessons {
            self.open_lessons(context, id, shown);
            return;
        }
        let count = self
            .agenda
            .as_ref()
            .map_or(0, |agenda| agenda.on(shown).len());
        if let Some(at) = (0..count).find(|at| action == diary::event_action(*at)) {
            self.place.event = Some(at);
            self.event_page = 0;
            return;
        }
        let (from, days) = match self.place.tab {
            Tab::Day => (shown, diary::AHEAD + 1),
            _ if self.place.opened.is_some() => (shown, diary::AHEAD + 1),
            Tab::Week => (shown.week_start(self.settings.first_weekday()), 7),
            Tab::Month => (
                diary::month_grid(shown, self.settings.first_weekday()).0,
                42,
            ),
            Tab::Timetable | Tab::Calendars => return,
        };
        let day = (0..days)
            .map(|index| from.add(index))
            .find(|day| action == diary::day_action(*day));
        if let Some(day) = day {
            self.place.page = 0;
            if self.place.tab == Tab::Day {
                self.place.anchor = Some(day).filter(|day| *day != today);
            } else {
                self.place.opened = Some(day);
            }
        }
    }
}

impl KoboApp for CalendarApp {
    fn on_start(&mut self, context: &mut Context) {
        context.store().load(state::CALENDARS);
        context.store().load(state::SETTINGS);
        context.store().load(state::PLACE);
        context.store().load(keep::TABLES);
        context.store().load(keep::SPOT);
        self.arm(context);
    }

    fn on_load(&mut self, context: &mut Context, key: &str, result: StoreResult) {
        let value = match result {
            StoreResult::Loaded { value, .. } => value.unwrap_or_default(),
            _ => Vec::new(),
        };
        match key {
            state::CALENDARS => self.book = Book::decode(&value),
            state::SETTINGS => self.settings = Settings::decode(&value),
            state::PLACE => self.place = Place::decode(&value),
            keep::TABLES => self.timetable.tables = keep::decode(&value),
            keep::SPOT => {
                let today = self.now().map(|now| now.day);
                self.timetable.spot = Spot::decode(&value, today);
            }
            _ => return,
        }
        self.loading = self.loading.saturating_sub(1);
        if self.loading == 0 {
            self.read_copies(context);
            if self.is_reading() {
                self.draw(context);
            }
        }
    }

    fn on_save(&mut self, context: &mut Context, key: &str, result: StoreResult) {
        let saved = matches!(result, StoreResult::Saved { .. });
        if key == state::CALENDARS || key == keep::TABLES {
            self.saves = self.saves.saturating_sub(1);
            if self.handing && (self.saves == 0 || !saved) {
                self.handing = false;
                self.settle(context, saved);
                self.draw(context);
            }
        }
        if !saved && key != state::PLACE && key != keep::SPOT {
            self.tell_trouble(
                "The reader has no room to save this. Remove something from the reader and try again.",
            );
            self.draw(context);
        }
    }

    fn on_shelf(&mut self, context: &mut Context, name: &str, result: StoreResult) {
        if !Incoming::owns(name) {
            self.copy_moved(context, name, &result);
            return;
        }
        let arrived = self.incoming.on_shelf(context, name, &result);
        let was_looking = self.looking;
        let came = arrived.is_some();
        if came || self.incoming.is_idle() {
            self.take(context, arrived);
        }
        if came || was_looking != self.looking {
            self.draw(context);
        }
    }

    fn on_task(&mut self, context: &mut Context, task: TaskId, outcome: TaskOutcome) {
        if self.tick == Some(task) {
            self.tick = None;
            // Behind another app there is nothing to draw. Coming back starts
            // the clock again.
            if !self.away {
                self.minute(context);
            }
        } else if let Some((_, id)) = self.asking.filter(|(asking, _)| *asking == task) {
            self.asking = None;
            self.answered(context, id, outcome);
            self.draw_unless_typing(context);
        }
    }

    fn on_action(&mut self, context: &mut Context, action: ActionId) {
        if self.loading > 0 || self.is_reading() {
            return;
        }
        let Some(now) = self.now() else {
            self.draw(context);
            return;
        };
        let today = now.day;
        let before = (self.place, self.timetable.spot);
        if self.typed(context, today, action) {
            // The keyboard has the page to itself.
        } else if action == ActionId::BACK {
            self.back();
        } else if let Some(tab) = Tab::ALL
            .into_iter()
            .find(|tab| action == action_id(tab.name()))
        {
            self.go(tab);
        } else if self.place.tab == Tab::Day && action == action_id("add-table") {
            self.go(Tab::Timetable);
        } else if action == action_id(screens::PAGE_PREVIOUS) {
            self.turn(context, today, false);
        } else if action == action_id(screens::PAGE_NEXT) {
            self.turn(context, today, true);
        } else if self.place.tab == Tab::Timetable {
            self.on_timetable(context, today, action);
        } else if action == action_id("earlier") {
            self.step(today, -1);
        } else if action == action_id("later") {
            self.step(today, 1);
        } else if self.place.tab == Tab::Calendars || action == action_id("add") {
            self.on_sheet(context, today, action);
        } else {
            self.open_tapped(context, today, action);
        }
        if (self.place, self.timetable.spot) != before {
            self.save_place(context);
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
            let refused = match result {
                DeviceResult::Denied(reason) => Some(reason),
                _ => None,
            };
            if refused != self.awake_refused {
                self.awake_refused = refused;
                if self.sheet == Sheet::Settings {
                    self.draw(context);
                }
            }
        }
    }

    fn on_background(&mut self, context: &mut Context) {
        self.away = true;
        self.awake_asked = None;
        if self.settings.stay {
            context.device().allow_sleep();
        }
    }

    fn on_foreground(&mut self, context: &mut Context) {
        self.away = false;
        self.arm(context);
        if self.loading > 0 || self.is_reading() {
            return;
        }
        // The offset may be another one after a journey.
        self.agenda = None;
        self.draw(context);
        self.incoming.look(context);
        self.refresh_if_due(context);
        self.stay_awake(context);
    }

    fn on_resume(&mut self, context: &mut Context) {
        self.on_foreground(context);
    }
}

fn main() -> ExitCode {
    let watch = Box::new(SystemClock::reader());
    match kobo_sdk::run("calendar", CalendarApp::new(watch)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("kobo-calendar: {error}");
            ExitCode::FAILURE
        }
    }
}
