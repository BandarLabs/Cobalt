//! The timetable: a week that repeats, beside the calendars' dated ones.
//!
//! The week comes from a spreadsheet or a text file sent from the computer, is
//! typed here a line at a time, or is made from a calendar that repeats
//! itself. Two weeks can take turns. What is on now and what comes next are
//! marked, and the page is drawn again only when one of them changes.

pub mod arrive;
mod axis;
pub mod csv;
mod from_ics;
pub mod grid;
pub mod keep;
pub mod pages;
pub mod table;
mod times;
pub mod typed;

use crate::state::Tab;
use crate::words::{clock, drawable};
use crate::{CalendarApp, Sheet};
use keep::Spot;
use kobo_ics::{Clock, Day, Moment};
use kobo_sdk::keyboard::{TextEntry, Typing};
use kobo_sdk::prelude::*;
use table::{Entry, Present, Table, Tables, Turn, MOST_ENTRIES};

/// What the open keyboard is for.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Asked {
    #[default]
    NewEntry,
    What,
    Where,
    When,
    NewTable,
    TableName(u32),
}

/// What the app knows of the timetables.
pub struct State {
    pub tables: Tables,
    pub spot: Spot,
    /// Whether the question before a removal is open.
    pub removing: bool,
    pub keyboard: TextEntry,
    pub asked: Asked,
    /// Why the last typed line could not be used.
    pub refusal: Option<&'static str>,
    /// The calendar last opened, if its week repeats and a timetable can be
    /// made of it.
    pub repeats: Option<u32>,
}

impl State {
    pub fn new() -> Self {
        Self {
            tables: Tables::default(),
            spot: Spot::default(),
            removing: false,
            keyboard: TextEntry::new(),
            asked: Asked::NewEntry,
            refusal: None,
            repeats: None,
        }
    }

    pub fn is_typing(&self) -> bool {
        self.keyboard.is_open()
    }

    /// Goes back to the week of the present.
    pub fn leave(&mut self) {
        self.spot = Spot::default();
        self.removing = false;
    }

    /// The timetables with something on a day, for the page of that day.
    pub fn beside(&self) -> impl Iterator<Item = &Table> {
        self.tables.tables.iter().filter(|table| !table.apart)
    }

    /// The entry open for changing.
    pub fn open_entry(&self) -> Option<&Entry> {
        self.tables.shown()?.entries.get(self.spot.entry?)
    }

    fn has_rota(&self) -> bool {
        self.tables
            .shown()
            .is_some_and(|table| table.rota.is_some())
    }

    /// Which page of all the timetables' weeks is on show, counted from
    /// nought, and how many there are.
    pub fn leaf(&self) -> (usize, usize) {
        let shown = self.tables.shown().map(|table| table.id);
        let before: usize = self
            .tables
            .tables
            .iter()
            .take_while(|table| Some(table.id) != shown)
            .map(Table::pages)
            .sum();
        let all = self.tables.tables.iter().map(Table::pages).sum();
        let own = usize::from(self.spot.other && self.has_rota());
        (before + own, all)
    }

    /// Turns to another of those pages. Returns whether another timetable is
    /// on show because of it.
    fn turn_leaf(&mut self, forward: bool) -> bool {
        let (at, all) = self.leaf();
        let wanted = if forward {
            (at + 1).min(all.saturating_sub(1))
        } else {
            at.saturating_sub(1)
        };
        let mut left = wanted;
        for table in &self.tables.tables {
            if left < table.pages() {
                self.spot.other = left > 0;
                let is_another = self.tables.shown().map(|shown| shown.id) != Some(table.id);
                self.tables.current = table.id;
                return is_another;
            }
            left -= table.pages();
        }
        false
    }
}

impl CalendarApp {
    /// What is on now and comes next in the timetable on show.
    pub fn timetable_present(&self, now: Moment) -> Present {
        self.timetable
            .tables
            .shown()
            .map(|table| table.present(now, self.settings.first_weekday()))
            .unwrap_or_default()
    }

    /// The day the page of a timetable's day is about.
    pub fn lesson_day(&self, today: Day) -> Day {
        self.timetable.spot.day.unwrap_or(today)
    }

    /// The first day of the week on show.
    pub fn lesson_week(&self, today: Day) -> Day {
        let first = self.settings.first_weekday();
        let shown = self.timetable.tables.shown();
        let start = shown.map_or(today.week_start(first), |table| {
            table.week_shown(today, first)
        });
        if self.timetable.spot.other && self.timetable.has_rota() {
            start.add(7)
        } else {
            start
        }
    }

    /// Shows the timetable's page of a day, and remembers which page of the
    /// calendar to go back to.
    pub fn open_lessons(&mut self, context: &mut Context, id: u32, day: Day) {
        let from = self.place.tab;
        self.timetable.leave();
        self.timetable.spot.day = Some(day);
        self.timetable.spot.from = Some(from);
        self.place.tab = Tab::Timetable;
        self.place.page = 0;
        self.sheet = Sheet::List;
        self.show_table(context, id);
    }

    fn show_table(&mut self, context: &mut Context, id: u32) {
        if self.timetable.tables.shown().map(|table| table.id) != Some(id) {
            self.timetable.tables.current = id;
            self.save_tables(context);
        }
    }

    /// One step back in the timetable's own pages.
    pub fn timetable_back(&mut self) {
        let timetable = &mut self.timetable;
        if std::mem::take(&mut timetable.removing) {
            return;
        }
        self.place.page = 0;
        if self.sheet != Sheet::List {
            self.sheet = Sheet::List;
        } else if timetable.spot.entry.take().is_none() {
            if let Some(tab) = timetable.spot.from {
                self.place.tab = tab;
            }
            timetable.leave();
        }
    }

    /// Goes on or back where the page itself has no more pages.
    pub fn timetable_turn(&mut self, context: &mut Context, today: Day, forward: bool) {
        // An entry and a timetable's own page have no neighbour to turn to.
        if self.timetable.spot.entry.is_some() || self.sheet != Sheet::List {
            return;
        }
        if self.timetable.spot.day.is_some() {
            self.lesson_step(today, if forward { 1 } else { -1 });
        } else if self.timetable.turn_leaf(forward) {
            self.save_tables(context);
        }
    }

    pub fn lesson_step(&mut self, today: Day, days: i64) {
        self.timetable.spot.day = Some(self.lesson_day(today).add(days));
        self.place.page = 0;
    }

    // ---- Changes ----

    pub fn save_tables(&mut self, context: &mut Context) {
        self.saves += 1;
        context
            .store()
            .save(keep::TABLES, keep::encode(&self.timetable.tables));
    }

    /// Changes the open entry and keeps it open, wherever the change has moved
    /// it to in the order of the week.
    fn change_entry(&mut self, context: &mut Context, change: impl FnOnce(&mut Entry)) {
        let Some(at) = self.timetable.spot.entry else {
            return;
        };
        let Some(table) = self.timetable.tables.shown_mut() else {
            return;
        };
        let Some(entry) = table.entries.get_mut(at) else {
            return;
        };
        change(entry);
        let changed = entry.clone();
        table.sort();
        self.timetable.spot.entry = table.entries.iter().position(|entry| *entry == changed);
        self.save_tables(context);
    }

    fn ask(&mut self, asked: Asked, text: String) {
        self.timetable.asked = asked;
        self.timetable.refusal = None;
        self.timetable.keyboard.open_with(text);
    }

    /// Opens the keyboard for a new entry, with the times that are most likely
    /// wanted already in it.
    fn ask_for_entry(&mut self, today: Day) {
        let day = self.lesson_day(today).weekday();
        let Some(table) = self.timetable.tables.shown() else {
            return;
        };
        if table.is_full() {
            self.tell_trouble(format!(
                "A timetable holds up to {MOST_ENTRIES} entries. Remove one first."
            ));
            return;
        }
        let times = table
            .next_times(day)
            .map_or_else(String::new, |(from, to)| {
                let time = |minute| clock(minute, self.settings.twelve);
                format!("{}-{} ", time(from), time(to))
            });
        self.ask(Asked::NewEntry, times);
    }

    /// Takes a key or the end of a line. Returns false if no keyboard is open.
    pub fn typed(&mut self, context: &mut Context, today: Day, action: ActionId) -> bool {
        match self.timetable.keyboard.handle(action) {
            Some(Typing::Submitted(text)) => self.use_line(context, today, text),
            Some(_) => self.timetable.refusal = None,
            None => return false,
        }
        true
    }

    fn refuse(&mut self, text: String, trouble: typed::Trouble) {
        self.timetable.keyboard.open_with(text);
        self.timetable.refusal = Some(trouble.said());
    }

    fn use_line(&mut self, context: &mut Context, today: Day, text: String) {
        match self.timetable.asked {
            Asked::NewEntry => {
                let line = match typed::read(&text) {
                    Ok(line) => line,
                    Err(trouble) => return self.refuse(text, trouble),
                };
                let day = self.lesson_day(today).weekday();
                let entry = Entry::new(day, line.times, &line.title, &line.place, line.turn);
                if let Some(table) = self.timetable.tables.shown_mut() {
                    if entry.turn != Turn::Every && table.rota.is_none() {
                        table.rota = Some(today);
                    }
                    table.entries.push(entry);
                    table.sort();
                }
                self.save_tables(context);
            }
            Asked::What => {
                let title = table::title(&text);
                self.change_entry(context, |entry| entry.title = title);
            }
            Asked::Where => {
                let place = table::place(&text);
                self.change_entry(context, |entry| entry.place = place);
            }
            Asked::When => match times::read_range(&text) {
                Some((start, end)) => self.change_entry(context, |entry| {
                    entry.start = start;
                    entry.end = end;
                }),
                None => self.refuse(text, typed::Trouble::NoTimes),
            },
            Asked::NewTable => self.add_table(context, table::title(&text), today),
            Asked::TableName(id) => {
                if let Some(table) = self.timetable.tables.find_mut(id) {
                    table.name = table::title(&text);
                }
                self.save_tables(context);
            }
        }
    }

    /// Begins a timetable to be typed. The first one needs no name to be told
    /// from another.
    pub fn type_table(&mut self, context: &mut Context, today: Day) {
        if self.timetable.tables.tables.is_empty() {
            self.add_table(context, String::new(), today);
        } else {
            self.ask(Asked::NewTable, String::new());
        }
    }

    /// Adds an empty timetable and opens the first day of its week.
    fn add_table(&mut self, context: &mut Context, name: String, today: Day) {
        let table = Table {
            name,
            ..Table::default()
        };
        if self.timetable.tables.add(table).is_none() {
            self.tell_trouble(arrive::too_many());
            return;
        }
        self.save_tables(context);
        self.go(Tab::Timetable);
        self.timetable.spot.day = Some(today.week_start(0));
    }

    // ---- What the controls do ----

    pub fn on_timetable(&mut self, context: &mut Context, today: Day, action: ActionId) {
        let is = |name: &str| action == action_id(name);
        if let Sheet::Table(id) = self.sheet {
            self.on_table(context, today, id, action);
        } else if is("dismiss") {
            self.notice = None;
        } else if is("type-one") {
            self.type_table(context, today);
        } else if is("look") {
            self.look(context);
        } else if is("earlier") {
            self.lesson_step(today, -1);
        } else if is("later") {
            self.lesson_step(today, 1);
        } else if is("other") {
            self.timetable.spot.other = !self.timetable.spot.other;
        } else if is("this-table") {
            if let Some(table) = self.timetable.tables.shown() {
                self.sheet = Sheet::Table(table.id);
                self.place.page = 0;
            }
        } else if is("add-entry") {
            self.timetable.spot.day = Some(self.lesson_day(today));
            self.ask_for_entry(today);
        } else if self.timetable.spot.entry.is_some() {
            self.on_entry(context, action);
        } else if self.timetable.spot.day.is_some() {
            let shown = self.timetable.tables.shown();
            let count = shown.map_or(0, |table| table.entries.len());
            if let Some(at) = (0..count).find(|at| is(&pages::entry_name(*at))) {
                self.timetable.spot.entry = Some(at);
                self.place.page = 0;
            }
        } else {
            let start = self.lesson_week(today);
            self.timetable.spot.day = (0..7)
                .map(|index| start.add(index))
                .find(|day| action == grid::day_action(*day));
        }
    }

    fn on_entry(&mut self, context: &mut Context, action: ActionId) {
        let is = |name: &str| action == action_id(name);
        let Some(entry) = self.timetable.open_entry().cloned() else {
            self.timetable.spot.entry = None;
            return;
        };
        if is("what") {
            self.ask(Asked::What, entry.title);
        } else if is("where") {
            self.ask(Asked::Where, entry.place);
        } else if is("no-place") {
            self.change_entry(context, |entry| entry.place.clear());
        } else if is("when") {
            let time = |minute| clock(minute, self.settings.twelve);
            let times = format!("{}-{}", time(entry.start), time(entry.end));
            self.ask(Asked::When, times);
        } else if is("remove") {
            self.timetable.removing = true;
        } else if is("keep") {
            self.timetable.removing = false;
        } else if is("remove-now") && self.timetable.removing {
            self.timetable.removing = false;
            if let Some(table) = self.timetable.tables.shown_mut() {
                table.entries.retain(|one| *one != entry);
            }
            self.timetable.spot.entry = None;
            self.save_tables(context);
        } else if let Some(day) = (0..7).find(|day| is(&pages::weekday_name(*day))) {
            self.change_entry(context, |entry| entry.day = day);
        } else if let Some(turn) = Turn::ALL
            .into_iter()
            .find(|turn| is(pages::turn_name(*turn)))
        {
            self.change_entry(context, |entry| entry.turn = turn);
        }
    }

    /// The controls on a timetable's own page.
    pub fn on_table(&mut self, context: &mut Context, today: Day, id: u32, action: ActionId) {
        let is = |name: &str| action == action_id(name);
        let Some(table) = self.timetable.tables.find_mut(id) else {
            self.sheet = Sheet::List;
            return;
        };
        if is("dismiss") {
            self.notice = None;
            return;
        }
        if is("name") {
            let name = table.name.clone();
            self.ask(Asked::TableName(id), name);
            return;
        }
        if is("remove") {
            self.timetable.removing = true;
            return;
        }
        if is("keep") {
            self.timetable.removing = false;
            return;
        }
        if is("rota") {
            table.rota = if table.rota.is_some() {
                None
            } else {
                Some(today)
            };
        } else if is("this-a") {
            table.rota = Some(today);
        } else if is("this-b") {
            table.rota = Some(today.add(-7));
        } else if is("with-day") {
            table.apart = !table.apart;
        } else if is("show") {
            self.timetable.tables.current = id;
            self.go(Tab::Timetable);
        } else if is("remove-now") && self.timetable.removing {
            self.timetable.removing = false;
            self.timetable.tables.remove(id);
            self.sheet = Sheet::List;
        } else {
            return;
        }
        self.save_tables(context);
    }

    // ---- From a calendar ----

    fn repeated_week(&self, id: u32) -> Option<Table> {
        let offset = self.snapshot()?.utc_offset_minutes;
        let clock = Clock::as_written(offset);
        from_ics::read(self.calendars.get(&id)?, self.now()?.day, &clock)
    }

    /// Looks whether a calendar repeats a week. It means going through half a
    /// year of the calendar, so it is done once, when its page is opened.
    pub fn look_for_repeats(&mut self, id: u32) {
        self.timetable.repeats = self.repeated_week(id).map(|_| id);
    }

    /// Makes a timetable of the week a calendar repeats, or brings the one
    /// made before up to date.
    pub fn make_table(&mut self, context: &mut Context, id: u32) {
        let Some(mut table) = self.repeated_week(id) else {
            self.timetable.repeats = None;
            return;
        };
        let name = self.book.find(id).map(crate::state::Source::title);
        table.name = table::title(&name.unwrap_or_default());
        table.made_from = Some(id);
        // Its events are on the page of the day already.
        table.apart = true;
        let is_same = |known: &Table| known.made_from == Some(id);
        self.import(context, table, true, Vec::new(), is_same);
    }
}

/// The name of a timetable, or what stands for it.
pub fn name(table: &Table) -> String {
    if table.name.is_empty() {
        "Timetable".to_owned()
    } else {
        drawable(&table.name)
    }
}
