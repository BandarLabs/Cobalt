//! What has been written, held a month at a time.
//!
//! The store gives an application 256 keys, too few for a key to each day, so
//! a month of one year is one record. A page of the diary is then five small
//! reads, one for each of its years, and writing a line rewrites a month of
//! that year and nothing else. At that rate the store holds about twenty
//! years.

use crate::dates::Leaf;
use kobo_json::{ObjectBuilder, Value};
use kobo_state::record::{Error, Schema, MAX_RECORD_BYTES};
use std::collections::BTreeMap;

/// The most months the diary holds, leaving the store room for its own
/// records and for the offer of a copy.
pub const MAX_MONTHS: usize = 240;

/// The longest entry the diary will hold, in characters.
///
/// Thirty-one of these in any script fit one record. What is typed on the
/// reader stops well short of it; see [`crate::MAX_TYPED`].
pub const MAX_ENTRY: usize = 1500;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct Month {
    pub year: u16,
    pub month: u8,
}

impl Month {
    #[must_use]
    pub const fn of(year: u16, leaf: Leaf) -> Self {
        Self {
            year,
            month: leaf.month,
        }
    }

    #[must_use]
    pub fn key(self) -> String {
        format!("m{:04}-{:02}", self.year, self.month)
    }

    #[must_use]
    pub fn from_key(key: &str) -> Option<Self> {
        let (year, month) = key.strip_prefix('m')?.split_once('-')?;
        let found = Self {
            year: year.parse().ok()?,
            month: month.parse().ok()?,
        };
        ((1..=12).contains(&found.month) && found.key() == key).then_some(found)
    }
}

/// How much of a month is known.
#[derive(Clone, Debug, Eq, PartialEq)]
enum Held {
    /// The store has it and has not been asked.
    Kept,
    /// The store has been asked.
    Asked,
    Read(BTreeMap<u8, String>),
    /// The store has something under this name that cannot be read. It is
    /// never written over.
    Unreadable,
}

/// What the store said when it was asked for a month.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Answer<'a> {
    Record(&'a [u8]),
    /// It has nothing under that name.
    Nothing,
    /// It would not say.
    Refused,
}

/// Every entry in the diary, as far as it has been read.
#[derive(Debug, Default)]
pub struct Book {
    months: BTreeMap<Month, Held>,
}

fn schema() -> Schema {
    Schema::new("diary.month", 1, MAX_RECORD_BYTES).expect("fixed month schema")
}

fn encode(days: &BTreeMap<u8, String>) -> Result<Vec<u8>, Error> {
    let days = days
        .iter()
        .map(|(day, text)| {
            ObjectBuilder::new()
                .set("day", u32::from(*day))
                .set("text", text.as_str())
                .build()
        })
        .collect::<Vec<Value>>();
    schema().encode(&ObjectBuilder::new().set("days", days).build())
}

fn decode(bytes: &[u8]) -> Result<BTreeMap<u8, String>, Error> {
    let restored = schema()
        .restore(Some(bytes), |_, _| Err(Error::MigrationUnavailable))?
        .ok_or(Error::Corrupt)?;
    restored
        .payload
        .get("days")
        .and_then(Value::as_array)
        .ok_or(Error::Corrupt)?
        .iter()
        .map(|entry| {
            let day = entry
                .get("day")
                .and_then(Value::as_i64)
                .and_then(|day| u8::try_from(day).ok())
                .filter(|day| (1..=31).contains(day));
            let text = entry.get("text").and_then(Value::as_str);
            match (day, text) {
                (Some(day), Some(text)) => Ok((day, text.to_owned())),
                _ => Err(Error::Corrupt),
            }
        })
        .collect()
}

impl Book {
    /// Takes the store's list of keys as what there is to be read.
    pub fn listed(&mut self, keys: &[String]) {
        for month in keys.iter().filter_map(|key| Month::from_key(key)) {
            self.months.entry(month).or_insert(Held::Kept);
        }
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.months.is_empty()
    }

    /// The first year anything is written in.
    #[must_use]
    pub fn first_year(&self) -> Option<u16> {
        self.months.keys().next().map(|month| month.year)
    }

    /// Every month there is something of.
    pub fn all(&self) -> impl Iterator<Item = Month> + '_ {
        self.months.keys().copied()
    }

    /// Whether `month` has still to be asked for, noting that it now is.
    pub fn ask(&mut self, month: Month) -> bool {
        match self.months.get_mut(&month) {
            Some(held @ Held::Kept) => {
                *held = Held::Asked;
                true
            }
            _ => false,
        }
    }

    /// Whether what is in `month` is known: read, empty or past reading.
    #[must_use]
    pub fn settled(&self, month: Month) -> bool {
        !matches!(self.months.get(&month), Some(Held::Kept | Held::Asked))
    }

    #[must_use]
    pub fn unreadable(&self, month: Month) -> bool {
        matches!(self.months.get(&month), Some(Held::Unreadable))
    }

    /// Whether an entry can be written in `month`.
    #[must_use]
    pub fn writable(&self, month: Month) -> bool {
        match self.months.get(&month) {
            Some(Held::Read(_)) => true,
            Some(_) => false,
            None => self.months.len() < MAX_MONTHS,
        }
    }

    /// Takes the store's answer for `month`.
    pub fn arrived(&mut self, month: Month, answer: Answer<'_>) {
        // Only an answer still being waited for. A month written on since is
        // newer than anything the store sends back.
        if !matches!(self.months.get(&month), Some(Held::Asked)) {
            return;
        }
        match answer {
            Answer::Record(bytes) => {
                let held = decode(bytes).map_or(Held::Unreadable, Held::Read);
                self.months.insert(month, held);
            }
            // Listed and then gone: there is nothing there to protect.
            Answer::Nothing => {
                self.months.remove(&month);
            }
            Answer::Refused => {
                self.months.insert(month, Held::Unreadable);
            }
        }
    }

    #[must_use]
    pub fn entry(&self, year: u16, leaf: Leaf) -> Option<&str> {
        match self.months.get(&Month::of(year, leaf)) {
            Some(Held::Read(days)) => days.get(&leaf.day).map(String::as_str),
            _ => None,
        }
    }

    /// Writes an entry, or takes it out when `text` is blank.
    ///
    /// Returns whether anything changed. A month that cannot be written is
    /// left as it is.
    pub fn write(&mut self, year: u16, leaf: Leaf, text: &str) -> bool {
        let month = Month::of(year, leaf);
        if !self.writable(month) || self.entry(year, leaf).unwrap_or_default() == text {
            return false;
        }
        let Held::Read(days) = self
            .months
            .entry(month)
            .or_insert_with(|| Held::Read(BTreeMap::new()))
        else {
            return false;
        };
        if text.trim().is_empty() {
            days.remove(&leaf.day);
        } else {
            days.insert(leaf.day, text.to_owned());
        }
        if days.is_empty() {
            self.months.remove(&month);
        }
        true
    }

    /// What the store should hold for `month`: its record, or `None` when
    /// nothing is left of it.
    #[must_use]
    pub fn record(&self, month: Month) -> Option<Vec<u8>> {
        match self.months.get(&month) {
            Some(Held::Read(days)) => encode(days).ok(),
            _ => None,
        }
    }

    /// Every entry that has been read, oldest first.
    pub fn entries(&self) -> impl DoubleEndedIterator<Item = (u16, Leaf, &str)> + '_ {
        self.months
            .iter()
            .filter_map(|(month, held)| match held {
                Held::Read(days) => Some((month, days)),
                _ => None,
            })
            .flat_map(|(month, days)| {
                days.iter().filter_map(move |(day, text)| {
                    Leaf::new(month.month, *day).map(|leaf| (month.year, leaf, text.as_str()))
                })
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn leaf(month: u8, day: u8) -> Leaf {
        Leaf::new(month, day).expect("a day of the year")
    }

    const DECEMBER: Month = Month {
        year: 2026,
        month: 12,
    };

    #[test]
    fn an_entry_survives_being_saved_and_read_back() {
        let mut book = Book::default();
        assert!(book.write(
            2026,
            leaf(12, 25),
            "Snow, \"at last\".\nWalked to the mill."
        ));
        assert!(!book.write(
            2026,
            leaf(12, 25),
            "Snow, \"at last\".\nWalked to the mill."
        ));
        let bytes = book.record(DECEMBER).expect("a month with a day in it");
        let mut again = Book::default();
        again.listed(&[DECEMBER.key(), "settings".to_owned()]);
        assert!(!again.settled(DECEMBER));
        assert!(!again.writable(DECEMBER));
        assert!(again.ask(DECEMBER));
        assert!(!again.ask(DECEMBER));
        again.arrived(DECEMBER, Answer::Record(&bytes));
        assert_eq!(
            again.entry(2026, leaf(12, 25)),
            Some("Snow, \"at last\".\nWalked to the mill.")
        );
        assert_eq!(again.first_year(), Some(2026));
    }

    #[test]
    fn a_month_that_cannot_be_read_is_never_written_over() {
        for bytes in [
            &b""[..],
            b"{}",
            b"not a record",
            b"{\"schema\":\"diary.month\"}",
        ] {
            let mut book = Book::default();
            book.listed(&[DECEMBER.key()]);
            book.ask(DECEMBER);
            book.arrived(DECEMBER, Answer::Record(bytes));
            assert!(book.unreadable(DECEMBER));
            assert!(!book.write(2026, leaf(12, 1), "over the top"));
            assert_eq!(book.record(DECEMBER), None);
        }
    }

    #[test]
    fn a_month_written_by_a_later_release_is_left_alone() {
        let mut book = Book::default();
        book.write(2026, leaf(12, 25), "Snow");
        let newer = String::from_utf8(book.record(DECEMBER).expect("a record"))
            .expect("json")
            .replace("\"version\":1", "\"version\":2");
        let mut again = Book::default();
        again.listed(&[DECEMBER.key()]);
        again.ask(DECEMBER);
        again.arrived(DECEMBER, Answer::Record(newer.as_bytes()));
        assert!(again.unreadable(DECEMBER));
    }

    #[test]
    fn taking_out_the_last_entry_leaves_no_month_behind() {
        let mut book = Book::default();
        book.write(2026, leaf(12, 25), "Snow");
        assert!(book.write(2026, leaf(12, 25), "  "));
        assert!(book.is_empty());
        assert_eq!(book.record(DECEMBER), None);
    }

    #[test]
    fn a_month_of_the_longest_entries_still_fits_one_record() {
        let mut book = Book::default();
        for day in 1..=31 {
            assert!(book.write(2026, leaf(12, day), &"\u{1f4d6}".repeat(MAX_ENTRY)));
        }
        assert!(book.record(DECEMBER).is_some());
    }

    #[test]
    fn only_the_names_the_diary_writes_are_taken_for_months() {
        assert_eq!(Month::from_key("m2026-12"), Some(DECEMBER));
        for key in [
            "m2026-13",
            "m2026-1",
            "2026-12",
            "m26-12",
            "settings",
            "m2026-12-1",
        ] {
            assert_eq!(Month::from_key(key), None, "{key}");
        }
    }

    #[test]
    fn the_diary_stops_at_the_number_of_months_the_store_can_hold() {
        let mut book = Book::default();
        for index in 0..MAX_MONTHS {
            let year = 2000 + u16::try_from(index / 12).expect("a year");
            let month = u8::try_from(index % 12 + 1).expect("a month");
            assert!(book.write(year, leaf(month, 1), "x"));
        }
        assert!(!book.write(2100, leaf(1, 1), "one too many"));
        assert!(book.write(2000, leaf(1, 2), "room in a month already there"));
    }

    #[test]
    fn a_late_answer_does_not_undo_what_was_written_since() {
        let mut book = Book::default();
        book.write(2026, leaf(12, 25), "new");
        book.arrived(DECEMBER, Answer::Nothing);
        assert_eq!(book.entry(2026, leaf(12, 25)), Some("new"));
    }
}
