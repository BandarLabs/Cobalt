//! What is written to the reader, and when.
//!
//! One write is out at a time and the next waits for its answer, so a record
//! is never overtaken by an older copy of itself. A write that fails stops
//! the queue and stays in it until the owner tries again.

use crate::day::Day;
use crate::log::{rating_words, Book, Log, Shelf, MAX_RECORDS};
use crate::reviews;
use kobo_json::{ObjectBuilder, Value};
use kobo_state::record::{Error, Schema};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt::Write as _;

/// The record with everything that is not a book.
pub const PLACE_KEY: &str = "log.v1";
const BOOKS_PREFIX: &str = "books-";
const REVIEWS_PREFIX: &str = "reviews-";
/// The last answer from Open Library, so results that were being looked
/// through are still there after the app has been closed.
pub const FOUND_KEY: &str = "found.v1";
const MAX_FOUND: usize = 128 * 1024;

/// An answer with the words it answers on the line above it.
pub fn found(words: &str, answer: &[u8]) -> Option<Vec<u8>> {
    if words.contains('\n') || answer.len() > MAX_FOUND {
        return None;
    }
    Some([words.as_bytes(), b"\n", answer].concat())
}

/// The answer in a kept record, if it is to these words.
pub fn found_for<'a>(words: &str, kept: &'a [u8]) -> Option<&'a [u8]> {
    kept.strip_prefix(words.as_bytes())?.strip_prefix(b"\n")
}

/// One of the records the log is kept in.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Record {
    Books(u32),
    Reviews(u32),
}

impl Record {
    pub fn key(self) -> String {
        match self {
            Self::Books(number) => format!("{BOOKS_PREFIX}{number:03}"),
            Self::Reviews(number) => format!("{REVIEWS_PREFIX}{number:03}"),
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        if let Some(number) = key.strip_prefix(BOOKS_PREFIX) {
            let number = number.parse().ok()?;
            (number < MAX_RECORDS).then_some(Self::Books(number))
        } else {
            let number = key.strip_prefix(REVIEWS_PREFIX)?.parse().ok()?;
            (number < reviews::MAX_RECORDS).then_some(Self::Reviews(number))
        }
    }

    /// Every record of a log this size, in the order they are read.
    pub fn all(books: u32, reviews: u32) -> VecDeque<Self> {
        (0..books)
            .map(Self::Books)
            .chain((0..reviews).map(Self::Reviews))
            .collect()
    }
}

/// Where the owner is, so the app opens there again.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Place {
    /// How many records of books there are.
    pub records: u32,
    /// How many records of reviews there are.
    pub reviews: u32,
    pub tab: usize,
    pub by_title: bool,
    /// The page of each tab's list.
    pub pages: [usize; 4],
    pub open: Open,
    /// How many books the owner set out to read in a year, for the years
    /// they gave a number for.
    pub goals: BTreeMap<u16, u32>,
}

/// The screen standing over the shelf, when it is one worth returning to.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub enum Open {
    #[default]
    Nothing,
    Book(u32),
    Year(u16),
    /// The words last looked for.
    Looking(String),
}

fn schema() -> Schema {
    Schema::new("reading-log", 1, 32 * 1024).expect("a valid record name and limit")
}

impl Place {
    /// # Errors
    ///
    /// Refuses a record over its limit, which the length of a search and the
    /// number of years keep out of reach.
    pub fn encode(&self) -> Result<Vec<u8>, Error> {
        let count = |number: usize| u32::try_from(number).unwrap_or(u32::MAX);
        let mut value = ObjectBuilder::new()
            .set("records", self.records)
            .set("reviews", self.reviews)
            .set("tab", count(self.tab))
            .set("by-title", self.by_title)
            .set(
                "pages",
                self.pages
                    .iter()
                    .map(|page| Value::from(count(*page)))
                    .collect::<Vec<Value>>(),
            );
        value = match &self.open {
            Open::Nothing => value,
            Open::Book(id) => value.set("book", *id),
            Open::Year(year) => value.set("year", u32::from(*year)),
            Open::Looking(words) => value.set("words", words.as_str()),
        };
        if !self.goals.is_empty() {
            value = value.set(
                "goals",
                self.goals
                    .iter()
                    .map(|(year, books)| {
                        Value::Array(vec![Value::from(u32::from(*year)), Value::from(*books)])
                    })
                    .collect::<Vec<Value>>(),
            );
        }
        schema().encode(&value.build())
    }

    /// # Errors
    ///
    /// Says why the record could not be read.
    pub fn decode(bytes: &[u8]) -> Result<Self, Error> {
        let restored = schema()
            .restore(Some(bytes), |_, _| Err(Error::MigrationUnavailable))?
            .ok_or(Error::Corrupt)?;
        let payload = &restored.payload;
        let number = |value: Option<&Value>| {
            value
                .and_then(Value::as_i64)
                .and_then(|number| u32::try_from(number).ok())
        };
        let small = |value: Option<&Value>| number(value).and_then(|n| usize::try_from(n).ok());
        let year = |value: Option<&Value>| number(value).and_then(|n| u16::try_from(n).ok());
        let mut place = Self {
            // The one figure that cannot be guessed: with it wrong, books
            // would be missing and nothing would say so.
            records: number(payload.get("records"))
                .filter(|records| *records <= MAX_RECORDS)
                .ok_or(Error::Corrupt)?,
            reviews: number(payload.get("reviews"))
                .unwrap_or(0)
                .min(reviews::MAX_RECORDS),
            tab: small(payload.get("tab")).unwrap_or(0).min(3),
            by_title: payload
                .get("by-title")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            ..Self::default()
        };
        for (index, page) in place.pages.iter_mut().enumerate() {
            *page = small(payload.get("pages").and_then(|pages| pages.index(index))).unwrap_or(0);
        }
        place.open = if let Some(id) = number(payload.get("book")) {
            Open::Book(id)
        } else if let Some(year) = year(payload.get("year")) {
            Open::Year(year)
        } else if let Some(words) = payload.get("words").and_then(Value::as_str) {
            Open::Looking(words.to_owned())
        } else {
            Open::Nothing
        };
        for goal in payload
            .get("goals")
            .and_then(Value::as_array)
            .unwrap_or_default()
        {
            if let (Some(year), Some(books)) = (year(goal.index(0)), number(goal.index(1))) {
                place.goals.insert(year, books);
            }
        }
        Ok(place)
    }
}

/// Records waiting to be written.
#[derive(Debug, Default)]
pub struct Keeper {
    waiting: BTreeSet<Record>,
    place: Option<Vec<u8>>,
    kept_place: Vec<u8>,
    writing: Option<Writing>,
    failure: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum Writing {
    Place(Vec<u8>),
    Record(Record),
}

impl Keeper {
    pub fn change(&mut self, record: Record) {
        self.waiting.insert(record);
    }

    /// Notes where the owner is now, if that is not what is already kept.
    pub fn set_place(&mut self, place: Vec<u8>) {
        let same = match (&self.place, &self.writing) {
            (Some(waiting), _) => *waiting == place,
            (None, Some(Writing::Place(writing))) => *writing == place,
            (None, _) => self.kept_place == place,
        };
        if !same {
            self.place = Some(place);
        }
    }

    /// What was read when the app opened, which needs no writing back.
    pub fn found_place(&mut self, place: Vec<u8>) {
        self.kept_place = place;
    }

    pub fn is_settled(&self) -> bool {
        self.waiting.is_empty() && self.place.is_none() && self.writing.is_none()
    }

    pub fn failure(&self) -> Option<&str> {
        self.failure.as_deref()
    }

    pub fn retry(&mut self) {
        self.failure = None;
    }

    /// The next write, as a key and its bytes.
    ///
    /// The place goes first. It says how many records there are, and a
    /// record nobody knows of is fifty books lost if the battery goes in
    /// between; a record that is not there yet is only an empty one.
    pub fn next(&mut self, log: &Log) -> Option<(String, Vec<u8>)> {
        if self.writing.is_some() || self.failure.is_some() {
            return None;
        }
        if let Some(place) = self.place.take() {
            self.writing = Some(Writing::Place(place.clone()));
            return Some((PLACE_KEY.to_owned(), place));
        }
        let record = self.waiting.pop_first()?;
        let bytes = match record {
            Record::Books(number) => log.encode_record(number),
            Record::Reviews(number) => log.reviews.encode(number),
        };
        if let Ok(bytes) = bytes {
            self.writing = Some(Writing::Record(record));
            Some((record.key(), bytes))
        } else {
            self.waiting.insert(record);
            self.failure = Some("there is too much written about these books".to_owned());
            None
        }
    }

    /// Takes the answer to the write that was out. Returns whether it was
    /// one of these.
    pub fn answer(&mut self, key: &str, result: Result<(), String>) -> bool {
        let ours = match &self.writing {
            Some(Writing::Place(_)) => key == PLACE_KEY,
            Some(Writing::Record(record)) => key == record.key(),
            None => false,
        };
        if !ours {
            return false;
        }
        let writing = self.writing.take();
        match (result, writing) {
            (Ok(()), Some(Writing::Place(place))) => self.kept_place = place,
            (Ok(()), _) => {}
            (Err(why), writing) => {
                self.failure = Some(why);
                match writing {
                    // A newer place may already be waiting, and is the one
                    // to write.
                    Some(Writing::Place(place)) => {
                        self.place.get_or_insert(place);
                    }
                    Some(Writing::Record(record)) => {
                        self.waiting.insert(record);
                    }
                    None => {}
                }
            }
        }
        true
    }
}

/// Titles are other people's words, and a star or a bracket in one would
/// otherwise change how the line reads.
fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for character in text.chars() {
        if matches!(
            character,
            '\\' | '`' | '*' | '_' | '[' | ']' | '<' | '>' | '#'
        ) {
            out.push('\\');
        }
        out.push(character);
    }
    out
}

fn line(out: &mut String, log: &Log, book: &Book, facts: Vec<String>) {
    let _ = write!(out, "- *{}*", plain(&book.title));
    if !book.author.is_empty() {
        let _ = write!(out, ", {}", plain(&book.author));
    }
    let mut facts = facts;
    facts.extend(rating_words(book.rating));
    if let Some(pages) = book.pages {
        facts.push(crate::log::counted(u32::from(pages), "page"));
    }
    if !book.any_isbn().is_empty() {
        facts.push(format!("ISBN {}", book.any_isbn()));
    }
    if !facts.is_empty() {
        let _ = write!(out, " ({})", facts.join("; "));
    }
    out.push('\n');
    if !book.note.is_empty() {
        let _ = writeln!(out, "  {}", plain(&book.note));
    }
    if let Some(review) = log.reviews.get(book.id) {
        // Indented, so a review of several paragraphs stays with its book.
        for paragraph in reviews::readable(review)
            .lines()
            .map(str::trim)
            .filter(|paragraph| !paragraph.is_empty())
        {
            let _ = writeln!(out, "\n  {}", plain(paragraph));
        }
    }
}

/// The whole log as Markdown, for the owner's computer.
pub fn markdown(log: &Log, today: Option<Day>) -> String {
    let mut out = String::from("# Reading log\n");
    if let Some(today) = today {
        let _ = write!(out, "\nSaved {}.\n", today.said(None));
    }
    for (shelf, heading) in [(Shelf::Reading, "Reading"), (Shelf::Aside, "Set aside")] {
        let books = log.on(shelf);
        if books.is_empty() {
            continue;
        }
        let _ = write!(out, "\n## {heading}\n\n");
        for book in books {
            let started = book.latest().and_then(|reading| reading.started);
            let facts = started
                .map(|day| format!("started {}", day.said(None)))
                .into_iter()
                .collect();
            line(&mut out, log, book, facts);
        }
    }
    for year in log.years() {
        let _ = write!(
            out,
            "\n## Finished in {}\n\n{}.\n\n",
            year.year,
            year.words()
        );
        for book in log.finished_in(year.year) {
            let facts = book
                .readings
                .iter()
                .filter(|reading| {
                    reading
                        .finished
                        .is_some_and(|finished| finished.year == year.year)
                })
                .map(|reading| {
                    let finished = reading
                        .finished
                        .map(|day| day.said(None))
                        .unwrap_or_default();
                    reading.started.map_or_else(
                        || format!("finished {finished}"),
                        |started| format!("{} to {finished}", started.said(None)),
                    )
                })
                .collect();
            line(&mut out, log, book, facts);
        }
    }
    let undated: Vec<&Book> = log
        .on(Shelf::Finished)
        .into_iter()
        .filter(|book| book.last_finished().is_none())
        .collect();
    for (books, heading) in [
        (undated, "Finished, date not known"),
        (log.on(Shelf::ToRead), "To read"),
    ] {
        if !books.is_empty() {
            let _ = write!(out, "\n## {heading}\n\n");
            for book in books {
                line(&mut out, log, book, Vec::new());
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::log::Reading;

    #[test]
    fn a_place_comes_back_as_it_was_left() {
        let mut place = Place {
            records: 3,
            reviews: 1,
            tab: 2,
            by_title: true,
            pages: [0, 4, 11, 0],
            open: Open::Looking("le guin".into()),
            goals: BTreeMap::from([(2026, 30)]),
        };
        for open in [
            Open::Looking("le guin".into()),
            Open::Book(12),
            Open::Year(2024),
            Open::Nothing,
        ] {
            place.open = open;
            let bytes = place.encode().expect("a small record");
            assert_eq!(Place::decode(&bytes), Ok(place.clone()));
        }
        let old = br#"{"schema":"reading-log","version":1,"payload":{"records":2}}"#;
        assert_eq!(Place::decode(old).expect("fewer fields").records, 2);
        for damaged in [
            &b"nonsense"[..],
            br#"{"schema":"reading-log","version":1,"payload":{}}"#,
            br#"{"schema":"reading-log","version":2,"payload":{"records":2}}"#,
        ] {
            assert!(Place::decode(damaged).is_err());
        }
    }

    #[test]
    fn one_write_is_out_at_a_time_and_the_place_goes_first() {
        let mut log = Log::default();
        log.add(Book::new("Emma", ""));
        let mut keeper = Keeper::default();
        keeper.change(Record::Books(0));
        keeper.set_place(b"here".to_vec());
        assert_eq!(keeper.next(&log).expect("the place").0, PLACE_KEY);
        assert!(keeper.next(&log).is_none());
        keeper.set_place(b"here".to_vec());
        assert!(!keeper.answer("books-000", Ok(())), "not the one asked for");
        assert!(keeper.answer(PLACE_KEY, Ok(())));
        assert_eq!(keeper.next(&log).expect("the books").0, "books-000");
        assert!(keeper.answer("books-000", Ok(())));
        assert!(keeper.is_settled());
    }

    #[test]
    fn a_write_that_fails_is_kept_until_the_owner_tries_again() {
        let mut log = Log::default();
        log.add(Book::new("Emma", ""));
        let mut keeper = Keeper::default();
        keeper.change(Record::Books(0));
        assert!(keeper.next(&log).is_some());
        assert!(keeper.answer("books-000", Err("no room".into())));
        assert!(keeper.next(&log).is_none());
        assert_eq!(keeper.failure(), Some("no room"));
        assert!(!keeper.is_settled());
        keeper.retry();
        assert_eq!(keeper.next(&log).expect("the same books").0, "books-000");
    }

    #[test]
    fn a_kept_answer_is_only_given_back_for_the_words_it_answers() {
        let kept = found("le guin", b"{}").expect("a short answer");
        assert_eq!(found_for("le guin", &kept), Some(&b"{}"[..]));
        assert_eq!(found_for("le", &kept), None);
        assert_eq!(found_for("dune", &kept), None);
        assert_eq!(found("long", &vec![b' '; MAX_FOUND + 1]), None);
    }

    #[test]
    fn record_names_are_read_back_and_others_are_ignored() {
        for record in [Record::Books(7), Record::Reviews(12)] {
            assert_eq!(Record::from_key(&record.key()), Some(record));
            assert!(kobo_sdk::is_valid_key(&record.key()));
        }
        for other in ["books-999", "reviews-999", "log.v1", "books-", "found.v1"] {
            assert_eq!(Record::from_key(other), None);
        }
    }

    #[test]
    fn the_copy_for_the_computer_lists_every_book_once_a_reading() {
        let mut log = Log::default();
        let mut twice = Book::new("Emma [annotated]", "Jane Austen");
        twice.shelf = Shelf::Finished;
        twice.pages = Some(474);
        twice.rating = 18;
        twice.readings = vec![
            Reading {
                started: Day::parse("2023/12/01"),
                finished: Day::parse("2024/01/02"),
            },
            Reading {
                started: None,
                finished: Day::parse("2025"),
            },
        ];
        twice.set_note("Read aloud");
        log.add(twice);
        log.add(Book::new("Dune", "Frank Herbert"));
        let text = markdown(&log, Day::parse("2026/12/25"));
        assert_eq!(
            text,
            "# Reading log\n\nSaved 25 Dec 2026.\n\n## Finished in 2025\n\n1 book, 474 pages.\n\n- *Emma \\[annotated\\]*, Jane Austen (finished 2025; 4.5 of 5; 474 pages)\n  Read aloud\n\n## Finished in 2024\n\n1 book, 474 pages.\n\n- *Emma \\[annotated\\]*, Jane Austen (1 Dec 2023 to 2 Jan 2024; 4.5 of 5; 474 pages)\n  Read aloud\n\n## To read\n\n- *Dune*, Frank Herbert\n"
        );
    }
}
