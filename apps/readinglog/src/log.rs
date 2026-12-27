//! The log itself: books, when they were read, and the records they are kept
//! in.
//!
//! Books are kept fifty to a record, so finishing one book writes one
//! small record rather than a whole library, and a record that is damaged
//! costs the books in it and no others. Nothing here writes: `keep.rs` asks
//! for each record's bytes and holds them until the store has answered.

use crate::day::Day;
use crate::reviews::Reviews;
use kobo_json::{ObjectBuilder, Value};
use kobo_state::record::{Error, Schema};
use std::collections::{BTreeMap, BTreeSet};

/// How many books share one record.
pub const BOOKS_PER_RECORD: u32 = 50;
/// Records the store will hold for one application, less room for the rest of
/// what this one keeps.
pub const MAX_RECORDS: u32 = 180;
pub const MAX_BOOKS: usize = (BOOKS_PER_RECORD * MAX_RECORDS) as usize;
const RECORD_LIMIT: usize = 250 * 1024;
/// Limits in bytes, set so that fifty of the longest books in any script
/// still fit in one record.
const MAX_TITLE: usize = 400;
const MAX_AUTHOR: usize = 240;
const MAX_NOTE: usize = 1000;
const MAX_READINGS: usize = 24;
const MAX_SHELVES: usize = 24;
const MAX_SHELF: usize = 60;
const MAX_BINDING: usize = 60;
const MAX_OUTSIDE: usize = 6;
const MAX_OUTSIDE_NAME: usize = 24;
const MAX_OUTSIDE_ID: usize = 64;
/// Ratings are kept in quarters of a star, the finest any export uses.
pub const FULL_RATING: u8 = 20;

#[derive(Clone, Copy, Debug, Default, Eq, Ord, PartialEq, PartialOrd)]
pub enum Shelf {
    #[default]
    ToRead,
    Aside,
    Reading,
    Finished,
}

impl Shelf {
    pub const ALL: [Self; 4] = [Self::ToRead, Self::Reading, Self::Finished, Self::Aside];

    pub const fn label(self) -> &'static str {
        match self {
            Self::ToRead => "To read",
            Self::Aside => "Set aside",
            Self::Reading => "Reading",
            Self::Finished => "Finished",
        }
    }

    const fn kept(self) -> &'static str {
        match self {
            Self::ToRead => "to-read",
            Self::Aside => "aside",
            Self::Reading => "reading",
            Self::Finished => "finished",
        }
    }

    fn restored(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|shelf| shelf.kept() == text)
    }
}

/// One time through a book. Either date may be missing: an export often has
/// only the finish, and a book in hand has only the start.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Reading {
    pub started: Option<Day>,
    pub finished: Option<Day>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Book {
    pub id: u32,
    pub title: String,
    pub author: String,
    /// Translators, editors and other authors an export lists apart.
    pub others: String,
    pub shelf: Shelf,
    pub added: Option<Day>,
    pub pages: Option<u16>,
    pub year: Option<u16>,
    /// The thirteen figure number of the edition.
    pub isbn: String,
    /// The ten figure one, for an export that gives it.
    pub isbn10: String,
    /// The work on Open Library, such as `OL20893680W`.
    pub work: String,
    /// What other services call this book, by the service's name. The log
    /// needs none of them: they are here so a list can go back to where it
    /// came from.
    pub outside: BTreeMap<String, String>,
    /// Hardcover, Paperback and so on, in the words of the export.
    pub binding: String,
    /// The shelves or tags of the owner's own naming.
    pub shelves: Vec<String>,
    /// How often it has been read, where an export knows of more times than
    /// it has dates for.
    pub times: u16,
    /// In quarters of a star. Nought is no rating.
    pub rating: u8,
    pub note: String,
    /// Oldest first.
    pub readings: Vec<Reading>,
}

fn cut(text: &str, most: usize) -> String {
    let clean: String = text
        .chars()
        .map(|character| {
            if character.is_control() {
                ' '
            } else {
                character
            }
        })
        .collect();
    let mut words = clean.split_whitespace().collect::<Vec<_>>().join(" ");
    if words.len() > most {
        let mut end = most;
        while !words.is_char_boundary(end) {
            end -= 1;
        }
        words.truncate(end);
    }
    words
}

impl Book {
    pub fn new(title: &str, author: &str) -> Self {
        Self {
            title: cut(title, MAX_TITLE),
            author: cut(author, MAX_AUTHOR),
            ..Self::default()
        }
    }

    pub fn set_title(&mut self, title: &str) {
        let title = cut(title, MAX_TITLE);
        if !title.is_empty() {
            self.title = title;
        }
    }

    pub fn set_author(&mut self, author: &str) {
        self.author = cut(author, MAX_AUTHOR);
    }

    pub fn set_note(&mut self, note: &str) {
        self.note = cut(note, MAX_NOTE);
    }

    pub fn set_others(&mut self, others: &str) {
        self.others = cut(others, MAX_AUTHOR);
    }

    pub fn set_binding(&mut self, binding: &str) {
        self.binding = cut(binding, MAX_BINDING);
    }

    /// Notes what another service calls this book.
    pub fn set_outside(&mut self, service: &str, id: &str) {
        let id = id.trim();
        if id.is_empty()
            || id.len() > MAX_OUTSIDE_ID
            || service.len() > MAX_OUTSIDE_NAME
            || self.outside.len() >= MAX_OUTSIDE
        {
            return;
        }
        self.outside.insert(service.to_owned(), id.to_owned());
    }

    /// Puts the book on a shelf of the owner's own naming as well.
    pub fn put_on(&mut self, name: &str) {
        let name = cut(name, MAX_SHELF);
        if !name.is_empty() && self.shelves.len() < MAX_SHELVES && !self.shelves.contains(&name) {
            self.shelves.push(name);
        }
    }

    /// The number on the cover, whichever length of it is known.
    pub fn any_isbn(&self) -> &str {
        if self.isbn.is_empty() {
            &self.isbn10
        } else {
            &self.isbn
        }
    }

    /// How often the book has been finished, as far as anybody knows.
    pub fn times_read(&self) -> u16 {
        let dated = self
            .readings
            .iter()
            .filter(|reading| reading.finished.is_some())
            .count();
        let dated = u16::try_from(dated).unwrap_or(u16::MAX);
        let least = u16::from(self.shelf == Shelf::Finished);
        self.times.max(dated).max(least)
    }

    /// Everything two entries can be known as the same book by, the surest
    /// first. Services do not share numbers, so the title and author are
    /// always among them.
    pub fn identities(&self) -> Vec<String> {
        let mut known = Vec::new();
        if !self.isbn.is_empty() {
            known.push(format!("isbn:{}", self.isbn));
        } else if let Some(isbn) = thirteen(&self.isbn10) {
            known.push(format!("isbn:{isbn}"));
        }
        if !self.work.is_empty() {
            known.push(format!("work:{}", self.work));
        }
        known.extend(
            self.outside
                .iter()
                .map(|(service, id)| format!("{service}:{id}")),
        );
        known.push(format!("name:{}", self.key()));
        known
    }

    /// What makes two entries the same book: the words of the title without
    /// a series in brackets after it, and the first author named. An export
    /// says "Dune (Dune, #1)" where a catalogue says "Dune".
    pub fn key(&self) -> String {
        let title = match self.title.rfind(" (") {
            Some(at) if at > 0 && self.title.contains('#') && self.title.ends_with(')') => {
                &self.title[..at]
            }
            _ => &self.title,
        };
        let author = self.author.split([',', '&', ';']).next().unwrap_or("");
        format!("{}|{}", folded(title), folded(author))
    }

    /// The reading that has begun and not ended.
    fn open(&self) -> Option<usize> {
        let last = self.readings.len().checked_sub(1)?;
        self.readings[last].finished.is_none().then_some(last)
    }

    /// The reading the book's page shows, which is the latest one.
    pub fn latest(&self) -> Option<Reading> {
        self.readings.last().copied()
    }

    pub fn last_finished(&self) -> Option<Day> {
        self.readings
            .iter()
            .filter_map(|reading| reading.finished)
            .max()
    }

    /// Moves the book to another shelf and dates the move.
    ///
    /// A wrong tap is put right by the next one on the same day: a book
    /// marked finished today and then reading again is the same reading, not
    /// a second one.
    pub fn move_to(&mut self, to: Shelf, today: Option<Day>) {
        if to == self.shelf {
            return;
        }
        match to {
            Shelf::Reading => {
                if self.shelf == Shelf::Finished
                    && today.is_some()
                    && self.latest().is_some_and(|last| last.finished == today)
                {
                    if let Some(last) = self.readings.last_mut() {
                        last.finished = None;
                    }
                } else if self.open().is_none() {
                    self.begin(Reading {
                        started: today,
                        finished: None,
                    });
                }
            }
            Shelf::Finished => match self.open() {
                Some(open) => self.readings[open].finished = today,
                None => self.begin(Reading {
                    started: None,
                    finished: today,
                }),
            },
            Shelf::ToRead => {
                if let Some(open) = self.open() {
                    if self.readings[open].started == today {
                        self.readings.remove(open);
                    }
                }
            }
            Shelf::Aside => {}
        }
        self.shelf = to;
    }

    fn begin(&mut self, reading: Reading) {
        if reading == Reading::default() {
            return;
        }
        if self.readings.len() >= MAX_READINGS {
            self.readings.remove(0);
        }
        self.readings.push(reading);
    }

    /// Takes what `other` knows and this entry does not. Nothing the owner
    /// has already written here is replaced.
    pub fn fill_from(&mut self, other: &Self) {
        if other.shelf > self.shelf {
            self.shelf = other.shelf;
        }
        for (ours, theirs) in [
            (&mut self.isbn, &other.isbn),
            (&mut self.isbn10, &other.isbn10),
            (&mut self.work, &other.work),
            (&mut self.others, &other.others),
            (&mut self.binding, &other.binding),
            (&mut self.note, &other.note),
        ] {
            if ours.is_empty() {
                ours.clone_from(theirs);
            }
        }
        for (service, id) in &other.outside {
            if !self.outside.contains_key(service) {
                self.set_outside(service, id);
            }
        }
        for shelf in &other.shelves {
            self.put_on(shelf);
        }
        self.times = self.times.max(other.times);
        if self.rating == 0 {
            self.rating = other.rating;
        }
        self.pages = self.pages.or(other.pages);
        self.year = self.year.or(other.year);
        self.added = match (self.added, other.added) {
            (Some(here), Some(there)) => Some(here.min(there)),
            (here, there) => here.or(there),
        };
        for reading in &other.readings {
            let room = self.readings.len() < MAX_READINGS;
            let known = self.readings.iter_mut().find(|kept| {
                (kept.finished.is_some() && kept.finished == reading.finished)
                    || (kept.started.is_some() && kept.started == reading.started)
            });
            match known {
                Some(kept) => {
                    kept.started = kept.started.or(reading.started);
                    kept.finished = kept.finished.or(reading.finished);
                }
                None if room => self.readings.push(*reading),
                None => {}
            }
        }
        // An open reading stays last, because the last is the one in hand.
        self.readings.sort_by_key(|reading| {
            (
                reading.finished.is_none(),
                reading.finished,
                reading.started,
            )
        });
    }

    fn encode(&self) -> Value {
        let mut value = ObjectBuilder::new()
            .set("id", self.id)
            .set("title", self.title.as_str())
            .set("author", self.author.as_str())
            .set("shelf", self.shelf.kept());
        // Left out rather than written empty, so a long to-read list stays
        // small.
        if let Some(added) = self.added {
            value = value.set("added", added.kept());
        }
        if let Some(pages) = self.pages {
            value = value.set("pages", u32::from(pages));
        }
        if let Some(year) = self.year {
            value = value.set("year", u32::from(year));
        }
        for (key, text) in [
            ("isbn", &self.isbn),
            ("isbn10", &self.isbn10),
            ("work", &self.work),
            ("others", &self.others),
            ("binding", &self.binding),
        ] {
            if !text.is_empty() {
                value = value.set(key, text.as_str());
            }
        }
        if !self.outside.is_empty() {
            value = value.set(
                "outside",
                self.outside
                    .iter()
                    .map(|(service, id)| {
                        Value::Array(vec![
                            Value::from(service.as_str()),
                            Value::from(id.as_str()),
                        ])
                    })
                    .collect::<Vec<Value>>(),
            );
        }
        if !self.shelves.is_empty() {
            value = value.set(
                "shelves",
                self.shelves
                    .iter()
                    .map(|shelf| Value::from(shelf.as_str()))
                    .collect::<Vec<Value>>(),
            );
        }
        if self.times > 0 {
            value = value.set("times", u32::from(self.times));
        }
        if self.rating > 0 {
            value = value.set("rating", u32::from(self.rating));
        }
        if !self.note.is_empty() {
            value = value.set("note", self.note.as_str());
        }
        if !self.readings.is_empty() {
            let kept = |day: Option<Day>| day.map(Day::kept).unwrap_or_default();
            value = value.set(
                "readings",
                self.readings
                    .iter()
                    .map(|reading| {
                        Value::Array(vec![
                            Value::String(kept(reading.started)),
                            Value::String(kept(reading.finished)),
                        ])
                    })
                    .collect::<Vec<Value>>(),
            );
        }
        value.build()
    }

    fn decode(value: &Value) -> Option<Self> {
        let text = |key: &str| value.get(key).and_then(Value::as_str).unwrap_or_default();
        let number = |key: &str| {
            value
                .get(key)
                .and_then(Value::as_i64)
                .and_then(|number| u16::try_from(number).ok())
        };
        let mut book = Self::new(text("title"), text("author"));
        if book.title.is_empty() {
            return None;
        }
        book.id = u32::try_from(value.get("id").and_then(Value::as_i64)?).ok()?;
        book.shelf = Shelf::restored(text("shelf"))?;
        book.added = Day::parse(text("added"));
        book.pages = number("pages").filter(|pages| *pages > 0);
        book.year = number("year");
        text("isbn").clone_into(&mut book.isbn);
        text("isbn10").clone_into(&mut book.isbn10);
        text("work").clone_into(&mut book.work);
        book.set_others(text("others"));
        book.set_binding(text("binding"));
        book.times = number("times").unwrap_or(0);
        let list = |key: &str| value.get(key).and_then(Value::as_array).unwrap_or_default();
        for pair in list("outside") {
            let part = |index| pair.index(index).and_then(Value::as_str);
            if let (Some(service), Some(id)) = (part(0), part(1)) {
                book.set_outside(service, id);
            }
        }
        for shelf in list("shelves").iter().filter_map(Value::as_str) {
            book.put_on(shelf);
        }
        book.rating = number("rating")
            .and_then(|rating| u8::try_from(rating).ok())
            .unwrap_or(0)
            .min(FULL_RATING);
        book.set_note(text("note"));
        book.readings = value
            .get("readings")
            .and_then(Value::as_array)
            .unwrap_or_default()
            .iter()
            .take(MAX_READINGS)
            .map(|reading| {
                let day = |index| {
                    reading
                        .index(index)
                        .and_then(Value::as_str)
                        .and_then(Day::parse)
                };
                Reading {
                    started: day(0),
                    finished: day(1),
                }
            })
            .collect();
        Some(book)
    }
}

/// The thirteen figures of a book given by its ten, so the two lengths of
/// one number are not taken for two books.
fn thirteen(isbn10: &str) -> Option<String> {
    let figures = isbn10.get(..9).filter(|_| isbn10.len() == 10)?;
    let start = format!("978{figures}");
    let mut sum = 0;
    for (index, figure) in start.chars().enumerate() {
        sum += figure.to_digit(10)? * if index % 2 == 0 { 1 } else { 3 };
    }
    Some(format!("{start}{}", (10 - sum % 10) % 10))
}

/// Letters and digits only, in lower case, for comparing what two sources
/// punctuate differently.
pub fn folded(text: &str) -> String {
    text.chars()
        .filter(|character| character.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// "4.5 of 5", or nothing for a book with no rating.
pub fn rating_words(rating: u8) -> Option<String> {
    if rating == 0 {
        return None;
    }
    let whole = rating / 4;
    Some(match rating % 4 {
        0 => format!("{whole} of 5"),
        1 => format!("{whole}.25 of 5"),
        2 => format!("{whole}.5 of 5"),
        _ => format!("{whole}.75 of 5"),
    })
}

fn schema() -> Schema {
    Schema::new("reading-log.books", 1, RECORD_LIMIT).expect("a valid record name and limit")
}

/// The books of one record.
///
/// # Errors
///
/// Says why the record could not be read. The caller keeps the bytes where
/// they are and writes nothing over them.
pub fn decode_record(bytes: &[u8]) -> Result<Vec<Book>, Error> {
    let Some(restored) = schema().restore(Some(bytes), |_, _| Err(Error::MigrationUnavailable))?
    else {
        return Ok(Vec::new());
    };
    restored
        .payload
        .as_array()
        .ok_or(Error::Corrupt)?
        .iter()
        .map(|book| Book::decode(book).ok_or(Error::Corrupt))
        .collect()
}

pub const fn record_of(id: u32) -> u32 {
    id / BOOKS_PER_RECORD
}

/// Everything in the log, in the order it was added.
#[derive(Debug, Default)]
pub struct Log {
    books: Vec<Book>,
    next: u32,
    /// Records that could not be read. No book is given a number in one, so
    /// nothing is ever written over what is still there.
    closed: BTreeSet<u32>,
    pub reviews: Reviews,
}

/// The figures a year is headed with.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct YearTotal {
    pub year: u16,
    pub books: u32,
    pub pages: u32,
    pub without_pages: u32,
}

impl YearTotal {
    /// "23 books, 7,412 pages", naming the books the pages leave out.
    pub fn words(&self) -> String {
        let books = counted(self.books, "book");
        if self.books == self.without_pages {
            return books;
        }
        let pages = counted(self.pages, "page");
        match self.without_pages {
            0 => format!("{books}, {pages}"),
            some => format!(
                "{books}, {pages} in the {} with a page count",
                self.books - some
            ),
        }
    }
}

/// "1 book", "2 books", "7,412 pages".
pub fn counted(count: u32, one: &str) -> String {
    let digits = count.to_string();
    let mut said = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index) % 3 == 0 {
            said.push(',');
        }
        said.push(digit);
    }
    format!("{said} {one}{}", if count == 1 { "" } else { "s" })
}

impl Log {
    pub fn books(&self) -> &[Book] {
        &self.books
    }

    pub fn len(&self) -> usize {
        self.books.len()
    }

    /// Whether any record could not be read.
    pub fn is_missing_books(&self) -> bool {
        !self.closed.is_empty() || self.reviews.is_missing_some()
    }

    pub fn get(&self, id: u32) -> Option<&Book> {
        self.books
            .binary_search_by_key(&id, |book| book.id)
            .ok()
            .map(|index| &self.books[index])
    }

    pub fn get_mut(&mut self, id: u32) -> Option<&mut Book> {
        self.books
            .binary_search_by_key(&id, |book| book.id)
            .ok()
            .map(|index| &mut self.books[index])
    }

    /// Takes the books of one record that has just been read.
    pub fn restore(&mut self, books: Vec<Book>) {
        for book in books {
            self.next = self.next.max(book.id + 1);
            match self.books.binary_search_by_key(&book.id, |kept| kept.id) {
                Ok(at) => self.books[at] = book,
                Err(at) => self.books.insert(at, book),
            }
        }
    }

    /// Marks a record as one that is there and cannot be read.
    pub fn close(&mut self, record: u32) {
        self.closed.insert(record);
    }

    /// How many records there are to load next time.
    pub fn records(&self) -> u32 {
        let used = self.books.last().map_or(0, |book| record_of(book.id) + 1);
        let closed = self.closed.last().map_or(0, |record| record + 1);
        used.max(closed)
    }

    /// Adds a book and returns its number, or `None` when the log is full.
    pub fn add(&mut self, mut book: Book) -> Option<u32> {
        while self.closed.contains(&record_of(self.next)) {
            self.next = (record_of(self.next) + 1) * BOOKS_PER_RECORD;
        }
        if record_of(self.next) >= MAX_RECORDS || book.title.is_empty() {
            return None;
        }
        let id = self.next;
        book.id = id;
        self.next += 1;
        self.books.push(book);
        Some(id)
    }

    pub fn remove(&mut self, id: u32) -> bool {
        match self.books.binary_search_by_key(&id, |book| book.id) {
            Ok(at) => {
                self.books.remove(at);
                self.reviews.remove(id);
                true
            }
            Err(_) => false,
        }
    }

    /// The bytes one record should hold now.
    ///
    /// # Errors
    ///
    /// Refuses a record larger than the store takes, which the limits on a
    /// title and a note keep out of reach.
    pub fn encode_record(&self, record: u32) -> Result<Vec<u8>, Error> {
        let first = record * BOOKS_PER_RECORD;
        let from = self.books.partition_point(|book| book.id < first);
        let to = self
            .books
            .partition_point(|book| book.id < first + BOOKS_PER_RECORD);
        schema().encode(&Value::Array(
            self.books[from..to].iter().map(Book::encode).collect(),
        ))
    }

    /// Books on a shelf, by their place in the log.
    pub fn on(&self, wanted: Shelf) -> Vec<&Book> {
        self.books
            .iter()
            .filter(|book| book.shelf == wanted)
            .collect()
    }

    /// The years with a finished book in them, latest first.
    ///
    /// A book read twice counts in both years, and one whose finish has no
    /// date counts in none.
    pub fn years(&self) -> Vec<YearTotal> {
        let mut totals = BTreeMap::<u16, YearTotal>::new();
        for book in &self.books {
            for finished in book.readings.iter().filter_map(|reading| reading.finished) {
                let total = totals.entry(finished.year).or_insert(YearTotal {
                    year: finished.year,
                    ..YearTotal::default()
                });
                total.books += 1;
                match book.pages {
                    Some(pages) => total.pages += u32::from(pages),
                    None => total.without_pages += 1,
                }
            }
        }
        totals.into_values().rev().collect()
    }

    /// The books finished in a year, in the order they were finished.
    pub fn finished_in(&self, year: u16) -> Vec<&Book> {
        let mut read: Vec<(Day, &Book)> = self
            .books
            .iter()
            .flat_map(|book| {
                book.readings
                    .iter()
                    .filter_map(|reading| reading.finished)
                    .filter(|finished| finished.year == year)
                    .map(move |finished| (finished, book))
            })
            .collect();
        // A finish with no month goes after the dated ones: it is only known
        // to be some time that year.
        read.sort_by_key(|(finished, book)| {
            (
                finished.month == 0,
                finished.month,
                finished.day == 0,
                finished.day,
                book.id,
            )
        });
        read.into_iter().map(|(_, book)| book).collect()
    }

    /// Finished books that no year can claim.
    pub fn finished_without_a_date(&self) -> usize {
        self.books
            .iter()
            .filter(|book| book.shelf == Shelf::Finished && book.last_finished().is_none())
            .count()
    }

    /// Books whose title or author has every word of `words`.
    pub fn matching(&self, words: &str) -> Vec<&Book> {
        let words: Vec<String> = words
            .split_whitespace()
            .map(folded)
            .filter(|word| !word.is_empty())
            .collect();
        if words.is_empty() {
            return Vec::new();
        }
        self.books
            .iter()
            .filter(|book| {
                let both = format!("{} {}", folded(&book.title), folded(&book.author));
                words.iter().all(|word| both.contains(word.as_str()))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(text: &str) -> Day {
        Day::parse(text).expect("a date")
    }

    fn read(title: &str, pages: Option<u16>, finishes: &[&str]) -> Book {
        Book {
            shelf: Shelf::Finished,
            pages,
            readings: finishes
                .iter()
                .map(|finish| Reading {
                    started: None,
                    finished: Some(day(finish)),
                })
                .collect(),
            ..Book::new(title, "Somebody")
        }
    }

    #[test]
    fn a_book_comes_back_from_its_record_as_it_went_in() {
        let mut log = Log::default();
        let mut book = read("Middlemarch", Some(904), &["2019", "2024/02/29"]);
        book.author = "George Eliot".into();
        book.added = Some(day("2018/07"));
        book.year = Some(1871);
        book.isbn = "9780141439549".into();
        book.isbn10 = "0141439548".into();
        book.work = "OL20938W".into();
        book.set_others("Rosemary Ashton");
        book.set_binding("Paperback");
        book.set_outside("goodreads", "19089");
        book.set_outside("elsewhere", "m/7");
        book.put_on("victorian");
        book.times = 3;
        book.rating = 19;
        book.set_note("Lent to Ana.\nBring it back.");
        log.add(book);
        log.add(Book::new("Plain", ""));
        let bytes = log.encode_record(0).expect("a small record");
        let mut back = Log::default();
        back.restore(decode_record(&bytes).expect("the same record"));
        assert_eq!(back.books(), log.books());
        assert_eq!(back.books()[0].note, "Lent to Ana. Bring it back.");
        assert_eq!(back.add(Book::new("Third", "")), Some(2));
    }

    #[test]
    fn a_record_from_before_a_field_existed_still_opens() {
        let old = br#"{"schema":"reading-log.books","version":1,"payload":[{"id":7,"title":"Emma","author":"Jane Austen","shelf":"to-read"}]}"#;
        let books = decode_record(old).expect("a record with only the first fields");
        assert_eq!(books[0].id, 7);
        assert!(books[0].readings.is_empty());
        assert_eq!(books[0].rating, 0);
    }

    #[test]
    fn a_record_that_cannot_be_read_is_never_written_over() {
        for damaged in [
            &b""[..],
            b"{",
            br#"{"schema":"reading-log.books","version":9,"payload":[]}"#,
            br#"{"schema":"other","version":1,"payload":[]}"#,
            br#"{"schema":"reading-log.books","version":1,"payload":[{"id":1}]}"#,
        ] {
            assert!(decode_record(damaged).is_err());
        }
        let mut log = Log::default();
        log.add(Book::new("First", ""));
        log.close(0);
        log.close(1);
        let id = log.add(Book::new("After", "")).expect("room elsewhere");
        assert_eq!(record_of(id), 2);
        assert_eq!(log.records(), 3);
    }

    #[test]
    fn a_record_of_the_longest_books_is_not_too_long() {
        let mut log = Log::default();
        for _ in 0..BOOKS_PER_RECORD {
            let mut book = read(&"漢".repeat(400), Some(300), &[]);
            book.set_author(&"漢".repeat(400));
            book.set_note(&"漢".repeat(900));
            book.set_others(&"漢".repeat(400));
            book.set_binding(&"漢".repeat(400));
            for number in 0..MAX_SHELVES {
                book.put_on(&format!("{number}{}", "漢".repeat(40)));
            }
            for number in 0..MAX_OUTSIDE {
                book.set_outside(&format!("service-{number}"), &"9".repeat(MAX_OUTSIDE_ID));
            }
            book.readings = vec![
                Reading {
                    started: Some(day("2020/01/01")),
                    finished: Some(day("2020/02/01")),
                };
                MAX_READINGS
            ];
            log.add(book);
        }
        assert!(log.encode_record(0).is_ok());
        assert_eq!(log.records(), 1);
    }

    #[test]
    fn moving_a_book_dates_the_move_and_a_wrong_tap_leaves_no_trace() {
        let (monday, tuesday) = (Some(day("2026/12/21")), Some(day("2026/12/22")));
        let mut book = Book::new("Emma", "Jane Austen");
        book.move_to(Shelf::Reading, monday);
        book.move_to(Shelf::ToRead, monday);
        assert!(
            book.readings.is_empty(),
            "started and put back the same day"
        );
        book.move_to(Shelf::Reading, monday);
        book.move_to(Shelf::Aside, monday);
        book.move_to(Shelf::Reading, tuesday);
        book.move_to(Shelf::Finished, tuesday);
        assert_eq!(
            book.readings,
            [Reading {
                started: monday,
                finished: tuesday
            }],
            "putting a book aside does not start it again"
        );
        book.move_to(Shelf::Reading, tuesday);
        assert_eq!(book.readings.len(), 1, "finished by a wrong tap");
        assert_eq!(book.readings[0].finished, None);
        book.move_to(Shelf::Finished, tuesday);
        book.move_to(Shelf::Reading, Some(day("2027/05/01")));
        assert_eq!(book.readings.len(), 2, "read again months later");
    }

    #[test]
    fn the_same_book_from_two_places_is_one_book() {
        let ours = Book::new("Dune", "Frank Herbert");
        let theirs = Book::new("Dune (Dune, #1)", "Frank Herbert, Someone Else");
        assert_eq!(ours.key(), theirs.key());
        assert_ne!(ours.key(), Book::new("Dune Messiah", "Frank Herbert").key());
        assert_ne!(
            Book::new("Stories (Collected)", "A").key(),
            Book::new("Stories", "A").key(),
            "words in brackets that are not a series are part of the title"
        );
    }

    #[test]
    fn a_book_is_known_by_its_number_whatever_it_is_called() {
        let mut ours = Book::new("Nineteen Eighty-Four", "George Orwell");
        ours.isbn = "9781595406446".into();
        let mut theirs = Book::new("1984", "Orwell");
        theirs.isbn10 = "1595406441".into();
        assert_eq!(ours.identities()[0], theirs.identities()[0]);
        theirs.isbn10 = "no number".into();
        assert_eq!(theirs.identities().len(), 1, "the name is always there");
    }

    #[test]
    fn filling_in_from_an_export_keeps_what_the_owner_wrote() {
        let mut ours = Book::new("Dune", "Frank Herbert");
        ours.rating = 12;
        ours.shelf = Shelf::Reading;
        ours.readings = vec![Reading {
            started: Some(day("2026/12/01")),
            finished: None,
        }];
        let mut theirs = read("Dune", Some(612), &["2015/03/02"]);
        theirs.rating = 20;
        ours.fill_from(&theirs);
        assert_eq!(ours.rating, 12);
        assert_eq!(ours.pages, Some(612));
        assert_eq!(ours.readings.len(), 2);
        assert_eq!(ours.readings[1].finished, None, "the open reading is last");
        let once = ours.clone();
        ours.fill_from(&theirs);
        assert_eq!(ours, once, "the same export twice adds nothing");
    }

    #[test]
    fn a_year_counts_each_finish_and_says_which_books_had_no_page_count() {
        let mut log = Log::default();
        log.add(read("B", Some(1200), &["2024/05/02"]));
        log.add(read("A", Some(200), &["2024/01/09", "2023/12/31"]));
        log.add(read("C", None, &["2024"]));
        log.add(Book {
            shelf: Shelf::Finished,
            ..Book::new("Undated", "")
        });
        let years = log.years();
        assert_eq!(
            years.iter().map(|y| y.year).collect::<Vec<_>>(),
            [2024, 2023]
        );
        assert_eq!(
            years[0].words(),
            "3 books, 1,400 pages in the 2 with a page count"
        );
        assert_eq!(years[1].words(), "1 book, 200 pages");
        let order: Vec<_> = log
            .finished_in(2024)
            .iter()
            .map(|book| book.title.as_str())
            .collect();
        assert_eq!(order, ["A", "B", "C"]);
        assert_eq!(log.finished_without_a_date(), 1);
    }

    #[test]
    fn a_search_finds_words_in_any_order_across_title_and_author() {
        let mut log = Log::default();
        log.add(Book::new("The Left Hand of Darkness", "Ursula K. Le Guin"));
        log.add(Book::new("Emma", "Jane Austen"));
        assert_eq!(log.matching("le guin left").len(), 1);
        assert_eq!(log.matching("EMMA").len(), 1);
        assert_eq!(log.matching("  ").len(), 0);
        assert_eq!(log.matching("emma guin").len(), 0);
    }

    #[test]
    fn ratings_and_counts_are_said_in_words() {
        assert_eq!(rating_words(0), None);
        assert_eq!(rating_words(18).as_deref(), Some("4.5 of 5"));
        assert_eq!(rating_words(20).as_deref(), Some("5 of 5"));
        assert_eq!(counted(1, "book"), "1 book");
        assert_eq!(counted(1_234_567, "page"), "1,234,567 pages");
    }
}
