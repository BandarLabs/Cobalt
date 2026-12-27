//! A timetable: what is on, on which day of the week and at what times.

use super::times::DAY;
use kobo_ics::{Day, Moment};

/// More than this in one timetable cannot be read on one page.
pub const MOST_ENTRIES: usize = 120;
/// How many timetables the reader keeps.
pub const MOST_TABLES: usize = 6;
const LONGEST_TITLE: usize = 60;
const LONGEST_PLACE: usize = 40;

/// Which of two alternating weeks something is in.
#[derive(Clone, Copy, Debug, Default, Eq, Ord, PartialEq, PartialOrd)]
pub enum Turn {
    #[default]
    Every,
    A,
    B,
}

impl Turn {
    pub const ALL: [Self; 3] = [Self::Every, Self::A, Self::B];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Every => "Every week",
            Self::A => "Week A",
            Self::B => "Week B",
        }
    }

    pub const fn other(self) -> Self {
        match self {
            Self::Every => Self::Every,
            Self::A => Self::B,
            Self::B => Self::A,
        }
    }

    /// Whether something with this turn is on in a week called `week`.
    pub fn is_in(self, week: Self) -> bool {
        self == Self::Every || week == Self::Every || self == week
    }
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct Entry {
    /// The day of the week, 0 for Monday.
    pub day: u8,
    /// Minutes from midnight. The end is past a whole day for a night shift.
    pub start: u16,
    pub end: u16,
    pub title: String,
    pub place: String,
    pub turn: Turn,
}

impl Entry {
    /// An entry with its words tidied and cut to a length the page can show.
    pub fn new(day: u8, (start, end): (u16, u16), title: &str, place: &str, turn: Turn) -> Self {
        Self {
            day: day.min(6),
            start,
            end,
            title: tidy(title, LONGEST_TITLE),
            place: tidy(place, LONGEST_PLACE),
            turn,
        }
    }
}

/// One line of words, without the spaces around it.
fn tidy(text: &str, longest: usize) -> String {
    let words: Vec<&str> = text
        .split(|letter: char| letter.is_whitespace() || letter.is_control())
        .filter(|word| !word.is_empty())
        .collect();
    let line = words.join(" ");
    match line.char_indices().nth(longest) {
        Some((end, _)) => line[..end].trim_end().to_owned(),
        None => line,
    }
}

pub fn title(text: &str) -> String {
    tidy(text, LONGEST_TITLE)
}

pub fn place(text: &str) -> String {
    tidy(text, LONGEST_PLACE)
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Table {
    pub id: u32,
    pub name: String,
    /// In the order of the week.
    pub entries: Vec<Entry>,
    /// A day in one of the weeks called A, if two weeks take turns.
    pub rota: Option<Day>,
    /// Left out of the page of a day.
    pub apart: bool,
    /// The number of the calendar it was made from.
    pub made_from: Option<u32>,
}

/// What is going on, and what comes after it.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Present {
    /// Entries going on now, with the day each began on.
    pub now: Vec<(usize, Day)>,
    pub next: Option<(usize, Day)>,
}

impl Table {
    /// Keeps the entries in the order of the week, each of them once.
    pub fn sort(&mut self) {
        self.entries.sort();
        self.entries.dedup();
        self.entries.truncate(MOST_ENTRIES);
    }

    pub fn is_full(&self) -> bool {
        self.entries.len() >= MOST_ENTRIES
    }

    /// The name of the week `day` is in. Without a rota every week is alike.
    pub fn turn(&self, day: Day, first: u8) -> Turn {
        let Some(anchor) = self.rota else {
            return Turn::Every;
        };
        let weeks = anchor
            .week_start(first)
            .days_until(day.week_start(first))
            .div_euclid(7);
        if weeks.rem_euclid(2) == 0 {
            Turn::A
        } else {
            Turn::B
        }
    }

    /// The entries of one date, by their place in the list.
    pub fn on(&self, day: Day, first: u8) -> Vec<(usize, &Entry)> {
        let week = self.turn(day, first);
        self.entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| entry.day == day.weekday() && entry.turn.is_in(week))
            .collect()
    }

    pub fn present(&self, at: Moment, first: u8) -> Present {
        let today = self.on(at.day, first);
        let yesterday = at.day.add(-1);
        // Last night's shift is still on until it ends this morning.
        let mut now: Vec<(usize, Day)> = self
            .on(yesterday, first)
            .into_iter()
            .filter(|(_, entry)| at.minute + DAY < entry.end)
            .map(|(index, _)| (index, yesterday))
            .collect();
        now.extend(
            today
                .iter()
                .filter(|(_, entry)| entry.start <= at.minute && at.minute < entry.end)
                .map(|(index, _)| (*index, at.day)),
        );
        let next = today
            .iter()
            .find(|(_, entry)| entry.start > at.minute)
            .map(|(index, _)| (*index, at.day))
            .or_else(|| {
                // A rota comes round again after a fortnight at the latest.
                (1..=14).map(|ahead| at.day.add(ahead)).find_map(|day| {
                    let (index, _) = self.on(day, first).into_iter().next()?;
                    Some((index, day))
                })
            });
        Present { now, next }
    }

    /// How many pages it has: one, or one for each of two weeks.
    pub const fn pages(&self) -> usize {
        1 + self.rota.is_some() as usize
    }

    /// The first day of the week to show: this one, or the next one once the
    /// last day of this one with anything on it is over.
    pub fn week_shown(&self, today: Day, first: u8) -> Day {
        let start = today.week_start(first);
        let is_over = (0..7)
            .map(|index| start.add(index))
            .filter(|day| *day >= today)
            .all(|day| self.on(day, first).is_empty());
        if is_over && !self.entries.is_empty() {
            start.add(7)
        } else {
            start
        }
    }

    /// The days of a week that get a column: Monday to Friday, and the days of
    /// the weekend if there is anything on them. A week that uses the weekend
    /// may not use Monday, and gives up the unused days at its ends.
    pub fn columns(&self, start: Day) -> Vec<Day> {
        let is_used = |day: &Day| self.entries.iter().any(|entry| entry.day == day.weekday());
        let is_weekend = |day: &Day| day.weekday() >= 5;
        let mut days: Vec<Day> = (0..7).map(|index| start.add(index)).collect();
        let weekend = days.iter().any(|day| is_weekend(day) && is_used(day));
        if !weekend {
            days.retain(|day| !is_weekend(day));
            return days;
        }
        while days.last().is_some_and(|day| !is_used(day)) {
            days.pop();
        }
        while days.first().is_some_and(|day| !is_used(day)) {
            days.remove(0);
        }
        days
    }

    /// The times to offer for the next entry on a day: the first times used on
    /// another day that come after everything on this one.
    pub fn next_times(&self, day: u8) -> Option<(u16, u16)> {
        let after = self
            .entries
            .iter()
            .filter(|entry| entry.day == day)
            .map(|entry| entry.end)
            .max()
            .unwrap_or(0);
        self.entries
            .iter()
            .filter(|entry| entry.day != day && entry.start >= after)
            .map(|entry| (entry.start, entry.end))
            .min()
    }
}

/// The timetables the reader keeps.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Tables {
    pub tables: Vec<Table>,
    /// The one on show, by its number.
    pub current: u32,
}

impl Tables {
    pub fn find(&self, id: u32) -> Option<&Table> {
        self.tables.iter().find(|table| table.id == id)
    }

    pub fn find_mut(&mut self, id: u32) -> Option<&mut Table> {
        self.tables.iter_mut().find(|table| table.id == id)
    }

    /// The timetable on show. If its number is lost it is the first one.
    pub fn shown(&self) -> Option<&Table> {
        self.find(self.current).or_else(|| self.tables.first())
    }

    pub fn shown_mut(&mut self) -> Option<&mut Table> {
        let id = self.shown()?.id;
        self.find_mut(id)
    }

    /// Adds a timetable and shows it, unless there are too many already.
    pub fn add(&mut self, mut table: Table) -> Option<u32> {
        if self.tables.len() >= MOST_TABLES {
            return None;
        }
        let id = 1 + self.tables.iter().map(|table| table.id).max().unwrap_or(0);
        table.id = id;
        table.sort();
        self.tables.push(table);
        self.current = id;
        Some(id)
    }

    pub fn remove(&mut self, id: u32) {
        self.tables.retain(|table| table.id != id);
        if self.current == id {
            self.current = self.tables.first().map_or(0, |table| table.id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(month: u8, day: u8) -> Day {
        Day::new(2026, month, day).expect("a real day")
    }

    fn entry(day: u8, start: u16, end: u16, title: &str, turn: Turn) -> Entry {
        Entry::new(day, (start * 60, end * 60), title, "", turn)
    }

    fn table(entries: Vec<Entry>, rota: Option<Day>) -> Table {
        let mut table = Table {
            entries,
            rota,
            ..Table::default()
        };
        table.sort();
        table
    }

    fn titles(table: &Table, found: &[(usize, Day)]) -> Vec<String> {
        found
            .iter()
            .map(|(index, _)| table.entries[*index].title.clone())
            .collect()
    }

    #[test]
    fn weeks_take_turns_from_the_week_called_a() {
        // Wednesday 16 December 2026.
        let table = table(
            vec![
                entry(2, 9, 10, "Art", Turn::A),
                entry(2, 9, 10, "Music", Turn::B),
                entry(2, 11, 12, "Maths", Turn::Every),
            ],
            Some(day(12, 16)),
        );
        let on = |day| -> Vec<&str> {
            table
                .on(day, 0)
                .into_iter()
                .map(|(_, entry)| entry.title.as_str())
                .collect()
        };
        assert_eq!(on(day(12, 16)), ["Art", "Maths"]);
        assert_eq!(on(day(12, 23)), ["Music", "Maths"]);
        assert_eq!(on(day(12, 9)), ["Music", "Maths"]);
        assert_eq!(on(day(12, 2)), ["Art", "Maths"]);
        // The Sunday belongs to the week before it or after it.
        assert_eq!(table.turn(day(12, 20), 0), Turn::A);
        assert_eq!(table.turn(day(12, 20), 6), Turn::B);
    }

    #[test]
    fn without_a_rota_nothing_is_hidden() {
        let table = table(
            vec![
                entry(0, 9, 10, "Art", Turn::A),
                entry(0, 9, 10, "Music", Turn::B),
            ],
            None,
        );
        assert_eq!(table.on(day(12, 14), 0).len(), 2);
    }

    #[test]
    fn now_and_next_are_found_across_the_day_the_night_and_the_weekend() {
        let table = table(
            vec![
                entry(2, 9, 10, "Maths", Turn::Every),
                entry(2, 10, 11, "French", Turn::Every),
                entry(4, 22, 30, "Night shift", Turn::Every),
            ],
            None,
        );
        let at = |on, hour: u16| {
            table.present(
                Moment {
                    day: on,
                    minute: hour * 60,
                },
                0,
            )
        };
        let morning = at(day(12, 16), 9);
        assert_eq!(titles(&table, &morning.now), ["Maths"]);
        assert_eq!(morning.next, Some((1, day(12, 16))));
        let evening = at(day(12, 16), 20);
        assert!(evening.now.is_empty());
        assert_eq!(evening.next, Some((2, day(12, 18))));
        let saturday = at(day(12, 19), 5);
        assert_eq!(saturday.now, [(2, day(12, 18))]);
        assert_eq!(saturday.next, Some((0, day(12, 23))));
        assert!(at(day(12, 19), 6).now.is_empty());
        assert_eq!(
            Table::default().present(
                Moment {
                    day: day(12, 1),
                    minute: 0
                },
                0
            ),
            Present::default()
        );
    }

    #[test]
    fn the_next_week_is_shown_once_this_one_has_nothing_left() {
        let table = table(vec![entry(4, 9, 10, "Maths", Turn::Every)], None);
        assert_eq!(table.week_shown(day(12, 18), 0), day(12, 14));
        assert_eq!(table.week_shown(day(12, 19), 0), day(12, 21));
        assert_eq!(Table::default().week_shown(day(12, 19), 0), day(12, 14));
    }

    #[test]
    fn a_weekend_gets_columns_only_when_it_is_used() {
        let days = |table: &Table, start| -> Vec<u8> {
            table.columns(start).into_iter().map(Day::weekday).collect()
        };
        let school = table(vec![entry(1, 9, 10, "Maths", Turn::Every)], None);
        assert_eq!(days(&school, day(12, 14)), [0, 1, 2, 3, 4]);
        let sunday_school = table(
            vec![
                entry(6, 9, 10, "Maths", Turn::Every),
                entry(3, 9, 10, "Art", Turn::Every),
            ],
            None,
        );
        assert_eq!(days(&sunday_school, day(12, 13)), [6, 0, 1, 2, 3]);
        let shop = table(
            vec![
                entry(1, 9, 10, "Shop", Turn::Every),
                entry(5, 9, 10, "Shop", Turn::Every),
            ],
            None,
        );
        assert_eq!(days(&shop, day(12, 14)), [1, 2, 3, 4, 5]);
    }

    #[test]
    fn the_times_of_another_day_are_offered_in_turn() {
        let mut table = table(
            vec![
                entry(0, 9, 10, "Maths", Turn::Every),
                entry(0, 10, 11, "Art", Turn::Every),
            ],
            None,
        );
        assert_eq!(table.next_times(1), Some((540, 600)));
        table.entries.push(entry(1, 9, 10, "French", Turn::Every));
        assert_eq!(table.next_times(1), Some((600, 660)));
        assert_eq!(table.next_times(0), None);
    }

    #[test]
    fn words_are_tidied_and_cut_at_a_letter() {
        let entry = Entry::new(
            0,
            (0, 60),
            "  Double\n maths\t",
            &"\u{e9}".repeat(99),
            Turn::Every,
        );
        assert_eq!(entry.title, "Double maths");
        assert_eq!(entry.place.chars().count(), LONGEST_PLACE);
    }

    #[test]
    fn the_first_timetable_is_shown_when_the_one_on_show_is_removed() {
        let mut book = Tables::default();
        for _ in 0..MOST_TABLES {
            assert!(book.add(Table::default()).is_some());
        }
        assert_eq!(book.add(Table::default()), None);
        assert_eq!(book.current, 6);
        book.remove(6);
        assert_eq!(book.shown().map(|table| table.id), Some(1));
    }
}
