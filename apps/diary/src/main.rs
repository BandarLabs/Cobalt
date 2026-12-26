//! Five-Year Diary: one day of the year to a page, with five years on it.
//!
//! A page holds a date and every year's entry for it, so what is written
//! today is written under what was written on the same day before. There is
//! nothing else to it. An entry is a few lines long, it is kept as it is
//! typed, and it is typed on the keys drawn on the panel or on a keyboard
//! connected over Bluetooth, which is paired in Settings and not here.
//!
//! The years on a page are this year and the ones before it. In the first
//! years of a diary the ones to come are there as well, empty, as they are in
//! a printed one.

mod book;
mod dates;
mod markdown;
mod page;
mod saver;
mod screens;
mod sent;

use book::{Answer, Book, Month};
use dates::{month_name, next_month, previous_month, Leaf};
use kobo_json::{ObjectBuilder, Value};
use kobo_sdk::clock::{Clock, SystemClock};
use kobo_sdk::exports::{Export, Format};
use kobo_sdk::keyboard::{Keyboard, Pressed, TextEntry, Typing};
use kobo_sdk::{action_id, options_pages, ActionId, Context, Key, KeyPress, KoboApp, StoreResult};
use kobo_state::record::{Error, Schema};
use page::Piece;
use saver::Saver;
use sent::Inbox;
use std::process::ExitCode;

const APP: &str = "diary";
const PLACE_KEY: &str = "place";

/// How many years share a page.
const YEARS: u16 = 5;

/// The most characters typed for one day: about the lines a printed five
/// year diary gives it, so that five years of them are read together.
const MAX_TYPED: usize = 500;

/// A reader whose battery ran flat wakes up in 1970. Entries written then
/// would be filed under a year nobody lived, so a clock before this one is
/// taken for wrong.
const EARLIEST_YEAR: u16 = 2024;

/// The most months asked of the store at once.
const LOADS_AT_ONCE: usize = 8;

/// The mark where the next letter goes. A character of the text rather than a
/// drawing over it, so it is set with the words and never blinks.
const CARET: char = '\u{258e}';

const DAY_BEFORE: &str = "day-before";
const DAY_AFTER: &str = "day-after";
const TURN_BACK: &str = "turn-back";
const TURN_ON: &str = "turn-on";
const TODAY: &str = "today";
const WRITE: &str = "write";
const TOUCHED: &str = "page-touched";
const DATES: &str = "dates";
const MORE: &str = "more";
const OTHER_YEAR: &str = "other-year";
const DELETE: &str = "delete";
const DELETE_YES: &str = "delete-yes";
const DELETE_NO: &str = "delete-no";
const FIND: &str = "find";
const COPY: &str = "copy";
const EARLIER_YEARS: &str = "earlier-years";
const LATER_YEARS: &str = "later-years";
const YEARS_BACK: &str = "years-back";
const YEARS_ON: &str = "years-on";
const DONE: &str = "done";
const KEYS: &str = "keys";
const SAVE_AGAIN: &str = "save-again";
const TRY_AGAIN: &str = "try-again";
const MONTH_BEFORE: &str = "month-before";
const MONTH_AFTER: &str = "month-after";
const COPY_CONFIRM: &str = "export-confirm";
const COPY_RETRY: &str = "export-retry";

/// Which screen is on the panel.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum View {
    /// Waiting for the store to say what it holds.
    #[default]
    Starting,
    /// The store would not say what it holds.
    Closed,
    Day,
    Writing,
    /// Choosing a year of the day on the page, to write in or to delete.
    Years(Choosing),
    /// The dates of one month.
    Dates(u8),
    /// The word to look for is being typed.
    Asking,
    /// Reading the whole diary, to search it or to copy it.
    Reading,
    Found,
    Copy,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Choosing {
    Write,
    Delete,
}

/// What the whole diary is being read for.
#[derive(Clone, Debug, Eq, PartialEq)]
enum Wanted {
    Word(String),
    Copy,
}

/// An entry being written.
#[derive(Clone, Debug, Eq, PartialEq)]
struct Writing {
    year: u16,
    leaf: Leaf,
    text: String,
    /// Whether the keys are drawn. A key from a real keyboard puts them away.
    keys: bool,
}

/// The entries a word was found in, newest first.
#[derive(Clone, Debug, Eq, PartialEq)]
struct Found {
    word: String,
    hits: Vec<(u16, Leaf, String)>,
    page: usize,
}

struct Diary {
    view: View,
    clock: Box<dyn Clock>,
    book: Book,
    saver: Saver,
    inbox: Inbox,
    /// The day on the page.
    leaf: Leaf,
    /// Which page of that day, when its entries need more than one.
    page: usize,
    /// How many times five years the page has been turned back.
    back: u16,
    /// The page the diary was left on and the day it was left: from the
    /// store until it opens, and after that while it is in the background.
    place: Option<(Leaf, i64)>,
    place_read: bool,
    listed: bool,
    menu: bool,
    deleting: Option<u16>,
    years_page: u16,
    writing: Option<Writing>,
    keyboard: Keyboard,
    wanted: Option<Wanted>,
    asked: usize,
    finder: TextEntry,
    found: Option<Found>,
    copy: Option<Export>,
    notice: Option<String>,
}

impl Default for Diary {
    fn default() -> Self {
        Self::with_clock(Box::new(SystemClock::reader()))
    }
}

fn place_schema() -> Schema {
    Schema::new("diary.place", 1, 1024).expect("fixed place schema")
}

fn encode_place(leaf: Leaf, seen: i64) -> Vec<u8> {
    let place = ObjectBuilder::new()
        .set("month", u32::from(leaf.month))
        .set("day", u32::from(leaf.day))
        .set("seen", seen.to_string())
        .build();
    place_schema().encode(&place).unwrap_or_default()
}

/// Where the diary was left. A record that cannot be read is no place, and
/// the diary opens on today.
fn decode_place(bytes: Option<&[u8]>) -> Option<(Leaf, i64)> {
    let place = place_schema()
        .restore(bytes, |_, _| Err(Error::MigrationUnavailable))
        .ok()??
        .payload;
    let number = |key: &str| {
        place
            .get(key)
            .and_then(Value::as_i64)
            .and_then(|number| u8::try_from(number).ok())
    };
    let seen = place.get("seen")?.as_str()?.parse().ok()?;
    Some((Leaf::new(number("month")?, number("day")?)?, seen))
}

/// `text` cut to `limit` characters at the end of a word.
fn opening(text: &str, limit: usize) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let Some((cut, _)) = line.char_indices().nth(limit) else {
        return line;
    };
    let whole = line[..cut].rfind(' ').filter(|at| *at > 0).unwrap_or(cut);
    format!("{}…", &line[..whole])
}

/// The words round the first place `word` stands in `text`, whatever the case
/// of either, or `None` when it is not there.
fn around(text: &str, word: &str) -> Option<String> {
    const BEFORE: usize = 24;
    const LENGTH: usize = 90;
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let low = |text: &str| {
        text.chars()
            .map(|character| character.to_lowercase().next().unwrap_or(character))
            .collect::<Vec<_>>()
    };
    let (letters, wanted) = (low(&line), low(word));
    if wanted.is_empty() || wanted.len() > letters.len() {
        return None;
    }
    let at = letters
        .windows(wanted.len())
        .position(|window| window == wanted)?;
    let letters = line.chars().collect::<Vec<_>>();
    // Back to the start of a word, so the line does not open with half of
    // one.
    let mut start = at.saturating_sub(BEFORE);
    while start > 0 && start < at && letters[start - 1] != ' ' {
        start += 1;
    }
    let shown = letters[start..].iter().collect::<String>();
    let shown = opening(&shown, LENGTH);
    Some(if start > 0 {
        format!("…{shown}")
    } else {
        shown
    })
}

impl Diary {
    fn with_clock(clock: Box<dyn Clock>) -> Self {
        Self {
            view: View::default(),
            clock,
            book: Book::default(),
            saver: Saver::default(),
            inbox: Inbox::default(),
            leaf: Leaf { month: 1, day: 1 },
            page: 0,
            back: 0,
            place: None,
            place_read: false,
            listed: false,
            menu: false,
            deleting: None,
            years_page: 0,
            writing: None,
            keyboard: Keyboard::new(),
            wanted: None,
            asked: 0,
            finder: TextEntry::new(),
            found: None,
            copy: None,
            notice: None,
        }
    }

    /// The date the reader has, right or wrong.
    fn clock_date(&self) -> Option<(u16, Leaf)> {
        let date = self.clock.now().ok()?.date()?;
        Some((date.year, Leaf::new(date.month, date.day)?))
    }

    /// Today, unless the reader plainly does not know.
    fn today(&self) -> Option<(u16, Leaf)> {
        self.clock_date().filter(|(year, _)| *year >= EARLIEST_YEAR)
    }

    fn day_number(&self) -> Option<i64> {
        self.clock.now().ok()?.local_day()
    }

    /// The five years on the page, first to last, as `(first, start, newest)`:
    /// where the diary begins, and the first year of the page now and of the
    /// page with this year on it.
    fn span(&self) -> (u16, u16, u16) {
        let last_written = self.book.all().last().map(|month| month.year);
        let now = self
            .today()
            .map(|(year, _)| year)
            .or(last_written)
            .unwrap_or(EARLIEST_YEAR);
        let first = self.book.first_year().unwrap_or(now).min(now);
        let newest = first.max(now.saturating_sub(YEARS - 1));
        let start = newest
            .saturating_sub(self.back.saturating_mul(YEARS))
            .max(first);
        (first, start, newest)
    }

    /// The years on the page that have this day in them.
    fn years(&self, leaf: Leaf) -> Vec<u16> {
        let (_, start, _) = self.span();
        (start..start + YEARS)
            .filter(|year| leaf.is_in(*year))
            .collect()
    }

    /// The months the page needs, for the whole month round it.
    fn months(&self, month: u8) -> Vec<Month> {
        let (_, start, _) = self.span();
        (start..start + YEARS)
            .map(|year| Month { year, month })
            .collect()
    }

    /// Whether `months` have all been read, asking the store for those that
    /// have not.
    fn ready(&mut self, context: &mut Context, months: &[Month]) -> bool {
        for month in months {
            if self.asked >= LOADS_AT_ONCE {
                break;
            }
            if self.book.ask(*month) {
                self.asked += 1;
                context.store().load(month.key());
            }
        }
        months.iter().all(|month| self.book.settled(*month))
    }

    /// Whether anything can be written for `year` on this day.
    fn open_to(&self, year: u16, leaf: Leaf) -> bool {
        self.today().is_some_and(|today| (year, leaf) <= today)
            && leaf.is_in(year)
            && self.book.writable(Month::of(year, leaf))
    }

    /// Whether the page on show is today's, with this year on it.
    fn on_today(&self) -> bool {
        self.today()
            .is_some_and(|(year, leaf)| leaf == self.leaf && self.years(leaf).contains(&year))
    }

    /// Turns to `leaf`, and remembers it.
    fn turn_to(&mut self, context: &mut Context, leaf: Leaf) {
        self.leaf = leaf;
        self.page = 0;
        if let Some(seen) = self.day_number() {
            self.saver.put(PLACE_KEY, encode_place(leaf, seen), context);
        }
    }

    fn turn_to_today(&mut self, context: &mut Context) {
        let leaf = self.clock_date().map_or(self.leaf, |(_, leaf)| leaf);
        self.back = 0;
        self.turn_to(context, leaf);
    }

    /// Puts a month in the store as it now is.
    fn store(&mut self, context: &mut Context, month: Month) {
        if let Some(bytes) = self.book.record(month) {
            self.saver.put(&month.key(), bytes, context);
        } else if !self.book.all().any(|kept| kept == month) {
            self.saver.forget(&month.key(), context);
        }
    }

    /// Opens on today, or on the page that was open if it is still the same
    /// day, once the store has said what there is.
    fn begin(&mut self, context: &mut Context) {
        if self.view != View::Starting || !self.place_read || !self.listed {
            return;
        }
        self.leaf = self.clock_date().map_or(self.leaf, |(_, leaf)| leaf);
        if let Some((leaf, seen)) = self.place.take() {
            if Some(seen) == self.day_number() {
                self.leaf = leaf;
            }
        }
        self.view = View::Day;
        self.look_for_sent(context);
        self.show(context);
    }

    fn look_for_sent(&mut self, context: &mut Context) {
        // An entry with tomorrow's date is refused, so nothing is brought in
        // while the reader does not know what day it is.
        if self.listed && self.today().is_some() {
            self.inbox.look(context);
        }
    }

    /// Puts a sent diary in once every month it touches has been read.
    fn bring_in(&mut self, context: &mut Context) {
        let months = self.inbox.needs().into_iter().collect::<Vec<_>>();
        let Some(today) = self.today() else { return };
        if !self.ready(context, &months) {
            return;
        }
        let Some(added) = self.inbox.put_in(&mut self.book, today) else {
            return;
        };
        for month in &added.changed {
            self.store(context, *month);
        }
        self.notice = Some(added.words());
        if self.saver.settled() {
            self.inbox.saved(context);
        }
        if self.view == View::Day {
            self.show(context);
        }
    }

    // Writing.

    fn begin_writing(&mut self, context: &mut Context, year: u16, leaf: Leaf, keys: bool) {
        if !self.open_to(year, leaf) {
            return;
        }
        self.writing = Some(Writing {
            year,
            leaf,
            text: self.book.entry(year, leaf).unwrap_or_default().to_owned(),
            keys,
        });
        self.keyboard = Keyboard::new();
        self.notice = None;
        self.menu = false;
        self.view = View::Writing;
        self.show(context);
    }

    /// Puts what has been typed so far in the diary.
    fn keep(&mut self, context: &mut Context) {
        let Some(writing) = &self.writing else { return };
        let (year, leaf) = (writing.year, writing.leaf);
        if self.book.write(year, leaf, writing.text.trim_end()) {
            self.store(context, Month::of(year, leaf));
        }
    }

    fn type_text(&mut self, context: &mut Context, typed: &str) {
        let Some(writing) = &mut self.writing else {
            return;
        };
        let mut room = MAX_TYPED.saturating_sub(writing.text.chars().count());
        let mut changed = false;
        for character in typed.chars() {
            // An entry does not open with a space, which would be drawn as
            // nothing and kept as something.
            let nothing_to_space = character.is_whitespace() && writing.text.is_empty();
            if room == 0 || character.is_control() || nothing_to_space {
                continue;
            }
            writing.text.push(character);
            room -= 1;
            changed = true;
        }
        if !changed {
            return;
        }
        // Kept at the end of a word rather than at each letter.
        if typed.ends_with(char::is_whitespace) || room == 0 {
            self.keep(context);
        }
        self.show(context);
    }

    fn erase(&mut self, context: &mut Context, word: bool) {
        let Some(writing) = &mut self.writing else {
            return;
        };
        if writing.text.is_empty() {
            return;
        }
        if word {
            let kept = writing.text.trim_end();
            let kept = kept
                .char_indices()
                .rev()
                .find(|(_, character)| character.is_whitespace())
                .map_or(0, |(at, space)| at + space.len_utf8());
            writing.text.truncate(kept);
        } else {
            writing.text.pop();
        }
        if writing.text.is_empty() || writing.text.ends_with(char::is_whitespace) {
            self.keep(context);
        }
        self.show(context);
    }

    fn finish_writing(&mut self, context: &mut Context) {
        self.keep(context);
        self.writing = None;
        self.page = 0;
        self.view = View::Day;
        self.show(context);
    }

    // Searching and copying, which need the whole diary read.

    fn want(&mut self, context: &mut Context, wanted: Wanted) {
        self.wanted = Some(wanted);
        self.view = View::Reading;
        if !self.read_on(context) {
            self.show(context);
        }
    }

    /// Reads more of the diary, and does what it was read for at the end.
    /// Returns whether that was now.
    fn read_on(&mut self, context: &mut Context) -> bool {
        if self.view != View::Reading {
            return false;
        }
        let months = self.book.all().collect::<Vec<_>>();
        if !self.ready(context, &months) {
            return false;
        }
        match self.wanted.take() {
            Some(Wanted::Word(word)) => {
                let hits = self
                    .book
                    .entries()
                    .rev()
                    .filter_map(|(year, leaf, text)| {
                        around(text, &word).map(|words| (year, leaf, words))
                    })
                    .collect();
                self.found = Some(Found {
                    word,
                    hits,
                    page: 0,
                });
                self.view = View::Found;
            }
            Some(Wanted::Copy) => self.make_copy(),
            None => self.view = View::Day,
        }
        self.show(context);
        true
    }

    fn make_copy(&mut self) {
        let text = markdown::write(self.book.entries());
        match Export::new("Diary", Format::Markdown, text.into_bytes()) {
            Ok(copy) => {
                self.copy = Some(copy);
                self.view = View::Copy;
            }
            Err(problem) => {
                self.notice = Some(problem);
                self.view = View::Day;
            }
        }
    }

    /// The months that are on the reader and cannot be read, in words.
    fn unreadable(&self, months: &[Month]) -> Option<String> {
        let damaged = months
            .iter()
            .filter(|month| self.book.unreadable(**month))
            .collect::<Vec<_>>();
        let first = damaged.first()?;
        let name = format!("{} {}", month_name(first.month), first.year);
        Some(match damaged.len() {
            1 => format!("{name} could not be read. It has been left as it is."),
            count => format!(
                "{name} and {} other month{} could not be read. They have been left as they are.",
                count - 1,
                if count == 2 { "" } else { "s" }
            ),
        })
    }

    // What taps do.

    /// Turns a page: to the rest of this day if there is more of it, and
    /// otherwise to the day beside it.
    fn turn(&mut self, context: &mut Context, forward: bool) {
        let pages = self.day_pages(context).0.len();
        self.notice = None;
        if forward && self.page + 1 < pages {
            self.page += 1;
        } else if !forward && self.page > 0 {
            self.page -= 1;
        } else if forward {
            self.turn_to(context, self.leaf.after());
        } else {
            self.turn_to(context, self.leaf.before());
        }
        self.show(context);
    }

    fn day_action(&mut self, context: &mut Context, action: ActionId) {
        if let Some(year) = self.deleting {
            if action == action_id(DELETE_YES) {
                self.deleting = None;
                if self.book.write(year, self.leaf, "") {
                    self.store(context, Month::of(year, self.leaf));
                }
            } else if action == action_id(DELETE_NO) || action == ActionId::BACK {
                self.deleting = None;
            }
            self.show(context);
            return;
        }
        if action == action_id(MORE) {
            self.menu = !self.menu;
            self.show(context);
            return;
        }
        if action == ActionId::BACK {
            if self.menu {
                self.menu = false;
            } else if self.found.is_some() {
                self.view = View::Found;
            }
            self.show(context);
            return;
        }
        self.menu = false;
        if action == action_id(SAVE_AGAIN) {
            self.saver.retry(context);
        } else if action == action_id(DAY_BEFORE) {
            self.notice = None;
            self.turn_to(context, self.leaf.before());
        } else if action == action_id(DAY_AFTER) {
            self.notice = None;
            self.turn_to(context, self.leaf.after());
        } else if action == action_id(TURN_BACK) {
            self.turn(context, false);
            return;
        } else if action == action_id(TURN_ON) {
            self.turn(context, true);
            return;
        } else if action == action_id(TODAY) {
            self.notice = None;
            self.turn_to_today(context);
        } else if action == action_id(WRITE) || action == action_id(TOUCHED) {
            self.write_here(context);
            return;
        } else if action == action_id(DATES) {
            self.view = View::Dates(self.leaf.month);
        } else if action == action_id(OTHER_YEAR) {
            self.years_page = 0;
            self.view = View::Years(Choosing::Write);
        } else if action == action_id(DELETE) {
            self.years_page = 0;
            self.view = View::Years(Choosing::Delete);
        } else if action == action_id(FIND) {
            self.finder.open();
            self.view = View::Asking;
        } else if action == action_id(COPY) {
            self.want(context, Wanted::Copy);
            return;
        } else if action == action_id(EARLIER_YEARS) {
            self.back = self.back.saturating_add(1);
            self.page = 0;
        } else if action == action_id(LATER_YEARS) {
            self.back = self.back.saturating_sub(1);
            self.page = 0;
        } else {
            return;
        }
        self.show(context);
    }

    /// Opens today's entry from today's page, and asks which year from any
    /// other.
    fn write_here(&mut self, context: &mut Context) {
        match self.today().filter(|_| self.on_today()) {
            Some((year, leaf)) => self.begin_writing(context, year, leaf, true),
            None if !self.choices(Choosing::Write).is_empty() => {
                self.years_page = 0;
                self.view = View::Years(Choosing::Write);
                self.show(context);
            }
            None => {}
        }
    }

    fn writing_action(&mut self, context: &mut Context, action: ActionId) {
        if action == ActionId::BACK || action == action_id(DONE) {
            self.finish_writing(context);
        } else if action == action_id(SAVE_AGAIN) {
            self.saver.retry(context);
            self.show(context);
        } else if action == action_id(KEYS) {
            if let Some(writing) = &mut self.writing {
                writing.keys = true;
            }
            self.show(context);
        } else {
            match self.keyboard.press(action) {
                Some(Pressed::Submitted) => self.finish_writing(context),
                Some(Pressed::Edited) => {
                    // The keyboard gathers what is typed on it, and this page
                    // takes each key as it comes. A key that changed it and
                    // left nothing to take was the one that rubs out.
                    let typed = self.keyboard.take();
                    if typed.is_empty() {
                        self.erase(context, false);
                    } else {
                        self.type_text(context, &typed);
                    }
                }
                Some(Pressed::Shifted) => self.show(context),
                None => {}
            }
        }
    }

    fn years_action(&mut self, context: &mut Context, choosing: Choosing, action: ActionId) {
        if action == ActionId::BACK {
            self.view = View::Day;
        } else if action == action_id(YEARS_BACK) {
            self.years_page = self.years_page.saturating_sub(1);
        } else if action == action_id(YEARS_ON) {
            let pages = options_pages(self.choices(choosing).len(), &context.metrics(), true);
            let last = u16::try_from(pages.saturating_sub(1)).unwrap_or(0);
            self.years_page = (self.years_page + 1).min(last);
        } else {
            let Some(year) = self
                .choices(choosing)
                .into_iter()
                .find(|year| action == action_id(&format!("year-{year}")))
            else {
                return;
            };
            match choosing {
                Choosing::Write => {
                    self.begin_writing(context, year, self.leaf, true);
                    return;
                }
                Choosing::Delete => {
                    self.deleting = Some(year);
                    self.view = View::Day;
                }
            }
        }
        self.show(context);
    }

    fn dates_action(&mut self, context: &mut Context, month: u8, action: ActionId) {
        if action == ActionId::BACK {
            self.view = View::Day;
        } else if action == action_id(MONTH_BEFORE) {
            self.view = View::Dates(previous_month(month));
        } else if action == action_id(MONTH_AFTER) {
            self.view = View::Dates(next_month(month));
        } else if action == action_id(TODAY) {
            self.notice = None;
            self.turn_to_today(context);
            self.view = View::Day;
        } else {
            let Some(leaf) = (1..=dates::longest(month))
                .find(|day| action == action_id(&format!("date-{day}")))
                .and_then(|day| Leaf::new(month, day))
            else {
                return;
            };
            self.notice = None;
            self.turn_to(context, leaf);
            self.view = View::Day;
        }
        self.show(context);
    }

    fn asking_action(&mut self, context: &mut Context, action: ActionId) {
        if action == ActionId::BACK {
            self.finder.close();
            self.view = View::Day;
        } else {
            match self.finder.handle(action) {
                Some(Typing::Submitted(word)) => {
                    self.want(context, Wanted::Word(word));
                    return;
                }
                Some(Typing::Changed) => {}
                Some(_) => self.view = View::Day,
                None => return,
            }
        }
        self.show(context);
    }

    fn found_action(&mut self, context: &mut Context, action: ActionId) {
        let Some(found) = &mut self.found else { return };
        if action == ActionId::BACK {
            self.found = None;
            self.view = View::Day;
        } else if action == action_id(TURN_BACK) {
            found.page = found.page.saturating_sub(1);
        } else if action == action_id(TURN_ON) {
            found.page = found.page.saturating_add(1);
        } else {
            let Some((year, leaf)) = found
                .hits
                .iter()
                .enumerate()
                .find(|(index, _)| action == action_id(&format!("hit-{index}")))
                .map(|(_, (year, leaf, _))| (*year, *leaf))
            else {
                return;
            };
            self.notice = None;
            self.turn_to(context, leaf);
            // Back as far as the page with that year on it.
            self.back = 0;
            while self.span().1 > year {
                self.back += 1;
            }
            self.view = View::Day;
        }
        self.show(context);
    }
}

impl KoboApp for Diary {
    fn on_start(&mut self, context: &mut Context) {
        context.listen_for_keys(true);
        context.store().load(PLACE_KEY);
        context.store().list();
        self.show(context);
    }

    fn on_action(&mut self, context: &mut Context, action: ActionId) {
        match self.view {
            View::Starting => {}
            View::Closed => {
                if action == action_id(TRY_AGAIN) {
                    self.view = View::Starting;
                    context.store().list();
                    self.show(context);
                }
            }
            View::Day => self.day_action(context, action),
            View::Writing => self.writing_action(context, action),
            View::Years(choosing) => self.years_action(context, choosing, action),
            View::Dates(month) => self.dates_action(context, month, action),
            View::Asking => self.asking_action(context, action),
            View::Reading => {
                if action == ActionId::BACK {
                    self.wanted = None;
                    self.view = View::Day;
                    self.show(context);
                }
            }
            View::Found => self.found_action(context, action),
            View::Copy => {
                if action == ActionId::BACK {
                    self.copy = None;
                    self.view = View::Day;
                } else if action == action_id(COPY_CONFIRM) || action == action_id(COPY_RETRY) {
                    if let Some(copy) = &mut self.copy {
                        copy.begin(context);
                    }
                } else {
                    return;
                }
                self.show(context);
            }
        }
    }

    fn on_key(&mut self, context: &mut Context, press: KeyPress) {
        // Only the key that rubs out may repeat. A held letter is an elbow.
        if press.repeat && press.key != Key::Backspace {
            return;
        }
        match self.view {
            View::Day if self.deleting.is_none() && !self.menu => {
                if let Some(character) = press.typed() {
                    // Typing on today's page is writing on it.
                    if let Some((year, leaf)) = self.today().filter(|_| self.on_today()) {
                        self.begin_writing(context, year, leaf, false);
                        self.type_text(context, character.encode_utf8(&mut [0; 4]));
                    }
                    return;
                }
                if press.modifiers.is_shortcut() {
                    return;
                }
                match press.key {
                    Key::Left | Key::Up | Key::PageUp => self.turn(context, false),
                    Key::Right | Key::Down | Key::PageDown => self.turn(context, true),
                    Key::Enter => self.write_here(context),
                    _ => {}
                }
            }
            View::Writing => {
                if let Some(character) = press.typed() {
                    // A real keyboard is here, so the drawn keys give their
                    // room back to the page.
                    if let Some(writing) = &mut self.writing {
                        writing.keys = false;
                    }
                    self.type_text(context, character.encode_utf8(&mut [0; 4]));
                    return;
                }
                match press.key {
                    Key::Backspace => self.erase(context, press.modifiers.is_shortcut()),
                    Key::Enter | Key::Escape => self.finish_writing(context),
                    _ => {}
                }
            }
            _ => {}
        }
    }

    fn on_page_turn(&mut self, context: &mut Context, forward: bool) {
        match self.view {
            View::Day if self.deleting.is_none() && !self.menu => self.turn(context, forward),
            View::Dates(month) => {
                let turn = if forward { MONTH_AFTER } else { MONTH_BEFORE };
                self.dates_action(context, month, action_id(turn));
            }
            View::Found => {
                let turn = if forward { TURN_ON } else { TURN_BACK };
                self.found_action(context, action_id(turn));
            }
            _ => {}
        }
    }

    fn on_load(&mut self, context: &mut Context, key: &str, result: StoreResult) {
        if key == PLACE_KEY {
            if let StoreResult::Loaded { value, .. } = &result {
                self.place = decode_place(value.as_deref());
            }
            self.place_read = true;
            self.begin(context);
            return;
        }
        let Some(month) = Month::from_key(key) else {
            return;
        };
        self.asked = self.asked.saturating_sub(1);
        self.book.arrived(
            month,
            match &result {
                StoreResult::Loaded {
                    value: Some(bytes), ..
                } => Answer::Record(bytes),
                StoreResult::Loaded { value: None, .. } => Answer::Nothing,
                _ => Answer::Refused,
            },
        );
        if self.view == View::Reading {
            self.read_on(context);
        } else if self.asked == 0 && matches!(self.view, View::Day | View::Dates(_)) {
            self.show(context);
        }
        self.bring_in(context);
    }

    fn on_save(&mut self, context: &mut Context, key: &str, result: StoreResult) {
        if let Some(copy) = &mut self.copy {
            if copy.on_save(context, key, &result) {
                if self.view == View::Copy {
                    self.show(context);
                }
                return;
            }
        }
        let failed = self.saver.failed();
        let outcome = match &result {
            StoreResult::Saved { .. } => Ok(()),
            StoreResult::Denied(error) => Err(error.to_string()),
            _ => Err("the store gave an answer that was not about a write".to_owned()),
        };
        if !self.saver.answered(key, outcome, context) {
            return;
        }
        if self.saver.settled() {
            self.inbox.saved(context);
        }
        if failed != self.saver.failed() && matches!(self.view, View::Day | View::Writing) {
            self.show(context);
        }
    }

    fn on_shelf(&mut self, context: &mut Context, name: &str, result: StoreResult) {
        if let Some(copy) = &mut self.copy {
            if copy.on_shelf(context, name, &result) {
                if self.view == View::Copy {
                    self.show(context);
                }
                return;
            }
        }
        if self.inbox.on_shelf(context, name, &result) {
            self.bring_in(context);
        }
    }

    fn on_store(&mut self, context: &mut Context, result: StoreResult) {
        if self.listed {
            return;
        }
        match result {
            StoreResult::Keys(keys) => {
                self.book.listed(&keys);
                self.listed = true;
                self.begin(context);
            }
            // Without the list there is no telling an empty month from one
            // that would be written over, so nothing is opened.
            StoreResult::Denied(_) => {
                self.view = View::Closed;
                self.show(context);
            }
            _ => {}
        }
    }

    fn on_foreground(&mut self, context: &mut Context) {
        self.on_resume(context);
    }

    /// A diary left open overnight wakes on the new day, unless something is
    /// being written.
    fn on_resume(&mut self, context: &mut Context) {
        self.look_for_sent(context);
        if self.view == View::Day {
            let seen = self.day_number();
            let left = self.place.take().map(|(_, day)| day);
            if left.is_some() && left != seen {
                self.turn_to_today(context);
            }
            self.show(context);
        }
    }

    fn on_background(&mut self, context: &mut Context) {
        self.keep(context);
        self.place = self.day_number().map(|number| (self.leaf, number));
    }

    fn can_suspend(&self) -> bool {
        self.saver.settled() || self.saver.failed()
    }

    fn on_exit(&mut self, context: &mut Context) {
        self.keep(context);
    }
}

fn main() -> ExitCode {
    match kobo_sdk::run(APP, Diary::default()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("kobo-diary: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests;
