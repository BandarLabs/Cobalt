//! What is remembered of the timetables between openings.
//!
//! There are two records: the timetables, and where in them the owner is. Each
//! is lines of text. A line that cannot be read is left out and the rest is
//! kept, and a field missing from the end of a line, as from an older version,
//! gets its usual value.

use super::table::{self, Entry, Table, Tables, Turn, MOST_TABLES};
use super::times::DAY;
use crate::state::Tab;
use kobo_ics::Day;
use std::fmt::Write as _;

pub const TABLES: &str = "timetables-v1";
pub const SPOT: &str = "timetable-place-v1";

/// A damaged number must not send anyone to the year 9000.
const LAST_DAY: i64 = 80_000;

const fn letter(turn: Turn) -> char {
    match turn {
        Turn::Every => '-',
        Turn::A => 'a',
        Turn::B => 'b',
    }
}

pub fn encode(book: &Tables) -> Vec<u8> {
    // Writing to a string cannot fail.
    let mut text = format!("timetables\t{}\n", book.current);
    for table in &book.tables {
        let rota = table
            .rota
            .map_or_else(String::new, |day| day.number().to_string());
        let made_from = table
            .made_from
            .map_or_else(String::new, |id| id.to_string());
        let _ = writeln!(
            text,
            "table\t{}\t{}\t{rota}\t{}\t{made_from}",
            table.id,
            table.name,
            u8::from(table.apart),
        );
        for entry in &table.entries {
            let _ = writeln!(
                text,
                "entry\t{}\t{}\t{}\t{}\t{}\t{}",
                entry.day,
                entry.start,
                entry.end,
                entry.title,
                entry.place,
                letter(entry.turn),
            );
        }
    }
    text.into_bytes()
}

pub fn decode(bytes: &[u8]) -> Tables {
    let text = String::from_utf8_lossy(bytes);
    let mut book = Tables::default();
    let mut lines = text.lines();
    let Some(current) = lines
        .next()
        .and_then(|line| line.strip_prefix("timetables\t"))
    else {
        return book;
    };
    book.current = current.trim().parse().unwrap_or(0);
    for line in lines {
        let fields: Vec<&str> = line.split('\t').collect();
        match fields.first() {
            Some(&"table") => {
                if book.tables.len() == MOST_TABLES {
                    break;
                }
                let known = |id: u32| book.find(id).is_some();
                let id = field(&fields, 1)
                    .parse::<u32>()
                    .ok()
                    .filter(|id| !known(*id));
                let next = 1 + book.tables.iter().map(|table| table.id).max().unwrap_or(0);
                book.tables.push(Table {
                    id: id.unwrap_or(next),
                    name: table::title(field(&fields, 2)),
                    entries: Vec::new(),
                    rota: day(field(&fields, 3)),
                    apart: field(&fields, 4) == "1",
                    made_from: field(&fields, 5).parse().ok(),
                });
            }
            Some(&"entry") => {
                if let (Some(table), Some(entry)) = (book.tables.last_mut(), entry(&fields)) {
                    table.entries.push(entry);
                }
            }
            _ => {}
        }
    }
    for table in &mut book.tables {
        table.sort();
    }
    book
}

fn field<'a>(fields: &[&'a str], at: usize) -> &'a str {
    fields.get(at).copied().unwrap_or_default()
}

fn day(field: &str) -> Option<Day> {
    let number: i64 = field.parse().ok()?;
    (0..=LAST_DAY)
        .contains(&number)
        .then(|| Day::from_number(number))
}

fn entry(fields: &[&str]) -> Option<Entry> {
    let day = field(fields, 1).parse::<u8>().ok().filter(|day| *day < 7)?;
    let start: u16 = field(fields, 2).parse().ok()?;
    let end: u16 = field(fields, 3).parse().ok()?;
    let turn = match field(fields, 6) {
        "a" => Turn::A,
        "b" => Turn::B,
        _ => Turn::Every,
    };
    let entry = Entry::new(day, (start, end), field(fields, 4), field(fields, 5), turn);
    (start < DAY && start < end && end <= 2 * DAY && !entry.title.is_empty()).then_some(entry)
}

/// Where in the timetable the owner is.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Spot {
    /// The day opened from the week.
    pub day: Option<Day>,
    /// The other week of the two is on show.
    pub other: bool,
    /// The entry open, by its place in the timetable.
    pub entry: Option<usize>,
    /// The page of the calendar the day was opened from, to go back to.
    pub from: Option<Tab>,
}

impl Spot {
    /// The record says on which day it was made. A timetable opened the next
    /// morning is wanted for that morning, so nothing here outlives the day.
    pub fn encode(self, today: Day) -> Vec<u8> {
        let day = self
            .day
            .map_or_else(String::new, |day| day.number().to_string());
        let entry = self.entry.map_or_else(String::new, |at| at.to_string());
        format!(
            "{}\t{day}\t{}\t{entry}\t{}",
            today.number(),
            u8::from(self.other),
            self.from.map_or("", Tab::name),
        )
        .into_bytes()
    }

    pub fn decode(bytes: &[u8], today: Option<Day>) -> Self {
        let text = String::from_utf8_lossy(bytes);
        let fields: Vec<&str> = text.trim_end_matches('\n').split('\t').collect();
        let made = day(field(&fields, 0));
        if made.is_none() || made != today {
            return Self::default();
        }
        let from = field(&fields, 4);
        Self {
            day: day(field(&fields, 1)),
            other: field(&fields, 2) == "1",
            entry: field(&fields, 3).parse().ok(),
            from: Tab::ALL.into_iter().find(|tab| tab.name() == from),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn book() -> Tables {
        let mut book = Tables::default();
        book.add(Table {
            name: "Maya".to_owned(),
            entries: vec![
                Entry::new(0, (530, 580), "Maths", "Room 12", Turn::Every),
                Entry::new(4, (1320, 1800), "Night shift", "", Turn::B),
            ],
            rota: Day::new(2026, 12, 14),
            made_from: Some(3),
            ..Table::default()
        });
        book.add(Table {
            name: "Work".to_owned(),
            apart: true,
            ..Table::default()
        });
        book
    }

    #[test]
    fn the_timetables_come_back_as_they_were() {
        assert_eq!(decode(&encode(&book())), book());
        assert_eq!(decode(b""), Tables::default());
    }

    #[test]
    fn a_damaged_line_takes_nothing_else_with_it() {
        let text = String::from_utf8(encode(&book())).expect("text");
        let damaged = text.replace("entry\t0\t530", "entry\t9\tx");
        let read = decode(damaged.as_bytes());
        assert_eq!(read.tables.len(), 2);
        assert_eq!(read.tables[0].entries.len(), 1);
        for cut in 0..text.len() {
            let _ = decode(&text.as_bytes()[..cut]);
        }
    }

    #[test]
    fn a_record_without_the_later_fields_is_read_with_the_usual_values() {
        let read = decode(b"timetables\t1\ntable\t1\tMaya\nentry\t0\t530\t580\tMaths\n");
        let table = read.shown().expect("the timetable");
        assert_eq!(table.rota, None);
        assert!(!table.apart);
        assert_eq!(table.made_from, None);
        assert_eq!(table.entries[0].turn, Turn::Every);
        assert_eq!(table.entries[0].place, "");
    }

    #[test]
    fn times_that_cannot_be_are_left_out() {
        let read =
            decode(b"timetables\t1\ntable\t1\tM\nentry\t0\t600\t540\tA\nentry\t0\t0\t9000\tB\n");
        assert!(read.tables[0].entries.is_empty());
    }

    #[test]
    fn the_place_is_kept_for_the_day_it_was_left_on() {
        let today = Day::new(2026, 12, 16).expect("a real day");
        let spot = Spot {
            day: Some(today.add(2)),
            other: true,
            entry: Some(3),
            from: Some(Tab::Month),
        };
        let kept = spot.encode(today);
        assert_eq!(Spot::decode(&kept, Some(today)), spot);
        assert_eq!(Spot::decode(&kept, Some(today.add(1))), Spot::default());
        assert_eq!(Spot::decode(b"\xff\t\t", Some(today)), Spot::default());
        assert_eq!(Spot::decode(b"", None), Spot::default());
    }
}
