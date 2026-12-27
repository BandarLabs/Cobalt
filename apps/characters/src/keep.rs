//! What is written to the reader, and when.
//!
//! One write is out at a time and the next waits for its answer, so a book is
//! never overtaken by an older copy of itself. A write that fails stops the
//! queue and stays in it until the owner tries again.

use crate::cast::MAX_CHAPTER;
use kobo_json::{ObjectBuilder, Value};
use kobo_state::record::{Error, Schema};
use std::collections::BTreeMap;

/// The record with everything that is not a cast.
pub const PLACE_KEY: &str = "characters.v1";
/// More books than there can be, so a damaged list cannot grow without end.
const MAX_BOOKS: usize = 300;

/// How far the owner is in each book, and what they were looking at.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Place {
    /// The last chapter finished in each book. A book that is not here has
    /// not been started, which is the safe thing to think of one whose place
    /// has been lost.
    pub read: BTreeMap<String, u16>,
    /// The books opened, latest first.
    pub recent: Vec<String>,
    /// Whether people are listed by when they were met.
    pub by_meeting: bool,
    /// The page of the cast on screen.
    pub page: usize,
    pub open: Open,
}

/// The screen standing over the books, when it is one worth returning to.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub enum Open {
    #[default]
    Nothing,
    Book(String),
    Person {
        book: String,
        own: bool,
        key: String,
    },
    Find {
        book: String,
        words: String,
    },
}

fn schema() -> Schema {
    Schema::new("characters", 1, 32 * 1024).expect("a valid record name and limit")
}

impl Place {
    pub fn chapter(&self, book: &str) -> u16 {
        self.read.get(book).copied().unwrap_or(0)
    }

    pub fn opened(&mut self, book: &str) {
        self.recent.retain(|kept| kept != book);
        self.recent.insert(0, book.to_owned());
        self.recent.truncate(MAX_BOOKS);
    }

    pub fn forget(&mut self, book: &str) {
        self.recent.retain(|kept| kept != book);
        self.read.remove(book);
    }

    /// # Errors
    ///
    /// Refuses a record over its limit, which the number of books keeps out
    /// of reach.
    pub fn encode(&self) -> Result<Vec<u8>, Error> {
        let read: Vec<Value> = self
            .read
            .iter()
            .map(|(book, chapter)| {
                Value::Array(vec![
                    Value::from(book.as_str()),
                    Value::from(u32::from(*chapter)),
                ])
            })
            .collect();
        let recent: Vec<Value> = self
            .recent
            .iter()
            .map(|book| Value::from(book.as_str()))
            .collect();
        let mut value = ObjectBuilder::new()
            .set("read", read)
            .set("recent", recent)
            .set("by-meeting", self.by_meeting)
            .set("page", u32::try_from(self.page).unwrap_or(u32::MAX));
        value = match &self.open {
            Open::Nothing => value,
            Open::Book(book) => value.set("book", book.as_str()),
            Open::Person { book, own, key } => value
                .set("book", book.as_str())
                .set("own", *own)
                .set("person", key.as_str()),
            Open::Find { book, words } => value
                .set("book", book.as_str())
                .set("words", words.as_str()),
        };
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
        let text = |key: &str| payload.get(key).and_then(Value::as_str).map(str::to_owned);
        let truth = |key: &str| payload.get(key).and_then(Value::as_bool).unwrap_or(false);
        let list = |key: &str| {
            payload
                .get(key)
                .and_then(Value::as_array)
                .unwrap_or_default()
        };
        let mut place = Self {
            by_meeting: truth("by-meeting"),
            page: payload
                .get("page")
                .and_then(Value::as_i64)
                .and_then(|page| usize::try_from(page).ok())
                .unwrap_or(0),
            ..Self::default()
        };
        for pair in list("read").iter().take(MAX_BOOKS) {
            let book = pair.index(0).and_then(Value::as_str);
            let chapter = pair
                .index(1)
                .and_then(Value::as_i64)
                .and_then(|chapter| u16::try_from(chapter).ok())
                .filter(|chapter| *chapter <= MAX_CHAPTER);
            if let (Some(book), Some(chapter)) = (book, chapter) {
                place.read.insert(book.to_owned(), chapter);
            }
        }
        place.recent = list("recent")
            .iter()
            .filter_map(Value::as_str)
            .take(MAX_BOOKS)
            .map(str::to_owned)
            .collect();
        place.open = match (text("book"), text("person"), text("words")) {
            (Some(book), Some(key), _) => Open::Person {
                book,
                own: truth("own"),
                key,
            },
            (Some(book), None, Some(words)) => Open::Find { book, words },
            (Some(book), None, None) => Open::Book(book),
            (None, _, _) => Open::Nothing,
        };
        Ok(place)
    }
}

/// A key and what to put there, or nothing to take it away.
pub type Write = (String, Option<Vec<u8>>);

/// Records waiting to be written.
#[derive(Debug, Default)]
pub struct Keeper {
    waiting: BTreeMap<String, Option<Vec<u8>>>,
    kept_place: Vec<u8>,
    writing: Option<Write>,
    failure: Option<String>,
}

impl Keeper {
    pub fn put(&mut self, key: String, bytes: Option<Vec<u8>>) {
        self.waiting.insert(key, bytes);
    }

    /// Notes where the owner is now, if that is not what is already kept.
    pub fn set_place(&mut self, place: Vec<u8>) {
        let latest = match (self.waiting.get(PLACE_KEY), &self.writing) {
            (Some(Some(waiting)), _) => waiting,
            (_, Some((key, Some(writing)))) if key == PLACE_KEY => writing,
            _ => &self.kept_place,
        };
        if *latest != place {
            self.waiting.insert(PLACE_KEY.to_owned(), Some(place));
        }
    }

    /// What was read when the app opened, which needs no writing back.
    pub fn found_place(&mut self, place: Vec<u8>) {
        self.kept_place = place;
    }

    pub fn is_settled(&self) -> bool {
        self.waiting.is_empty() && self.writing.is_none()
    }

    pub fn failure(&self) -> Option<&str> {
        self.failure.as_deref()
    }

    pub fn retry(&mut self) {
        self.failure = None;
    }

    /// The key being taken away, whose answer does not come with its name
    /// when it is refused.
    pub fn removing(&self) -> Option<&str> {
        match &self.writing {
            Some((key, None)) => Some(key),
            _ => None,
        }
    }

    pub fn next(&mut self) -> Option<Write> {
        if self.writing.is_some() || self.failure.is_some() {
            return None;
        }
        self.writing = self.waiting.pop_first();
        self.writing.clone()
    }

    /// Takes the answer to the write that was out. Returns whether it was
    /// one of these.
    pub fn answer(&mut self, key: &str, result: Result<(), String>) -> bool {
        let Some((key, bytes)) = self.writing.take_if(|(writing, _)| writing == key) else {
            return false;
        };
        match result {
            Ok(()) => {
                if key == PLACE_KEY {
                    self.kept_place = bytes.unwrap_or_default();
                }
            }
            Err(why) => {
                self.failure = Some(why);
                // Something newer may already be waiting under this name, and
                // is the one to write.
                self.waiting.entry(key).or_insert(bytes);
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_place_comes_back_as_it_was_left() {
        let mut place = Place {
            read: BTreeMap::from([("war-and-peace".into(), 31), ("own-002".into(), 4)]),
            recent: vec!["own-002".into(), "war-and-peace".into()],
            by_meeting: true,
            page: 2,
            open: Open::Nothing,
        };
        for open in [
            Open::Nothing,
            Open::Book("own-002".into()),
            Open::Person {
                book: "war-and-peace".into(),
                own: true,
                key: "Pierre".into(),
            },
            Open::Find {
                book: "own-002".into(),
                words: "mary".into(),
            },
        ] {
            place.open = open;
            let bytes = place.encode().expect("a small record");
            assert_eq!(Place::decode(&bytes), Ok(place.clone()));
        }
    }

    #[test]
    fn a_place_from_before_a_field_existed_still_opens() {
        let old = br#"{"schema":"characters","version":1,"payload":{"read":[["the-idiot",9],["bad",70000],[3]]}}"#;
        let place = Place::decode(old).expect("a record with one field");
        assert_eq!(place.chapter("the-idiot"), 9);
        assert_eq!(place.read.len(), 1);
        assert_eq!(place.open, Open::Nothing);
        for damaged in [
            &b"{"[..],
            b"",
            br#"{"schema":"characters","version":2,"payload":{}}"#,
        ] {
            assert!(Place::decode(damaged).is_err());
        }
    }

    #[test]
    fn a_book_opened_again_moves_to_the_front() {
        let mut place = Place::default();
        for book in ["a", "b", "a"] {
            place.opened(book);
        }
        assert_eq!(place.recent, ["a", "b"]);
        place.forget("a");
        assert_eq!(place.recent, ["b"]);
    }

    #[test]
    fn one_write_is_out_at_a_time_and_the_latest_copy_wins() {
        let mut keeper = Keeper::default();
        keeper.put("book-a".into(), Some(b"1".to_vec()));
        assert_eq!(keeper.next().expect("the book").1, Some(b"1".to_vec()));
        keeper.put("book-a".into(), Some(b"2".to_vec()));
        keeper.put("book-a".into(), Some(b"3".to_vec()));
        assert_eq!(keeper.next(), None);
        assert!(!keeper.answer("book-b", Ok(())));
        assert!(keeper.answer("book-a", Ok(())));
        assert_eq!(keeper.next().expect("the newer").1, Some(b"3".to_vec()));
        assert!(keeper.answer("book-a", Ok(())));
        assert!(keeper.is_settled());
    }

    #[test]
    fn a_write_that_fails_waits_until_the_owner_tries_again() {
        let mut keeper = Keeper::default();
        keeper.put("book-a".into(), None);
        assert!(keeper.next().is_some());
        assert_eq!(keeper.removing(), Some("book-a"));
        assert!(keeper.answer("book-a", Err("no room".into())));
        assert_eq!(keeper.failure(), Some("no room"));
        assert_eq!(keeper.next(), None);
        assert!(!keeper.is_settled());
        keeper.retry();
        assert_eq!(keeper.next(), Some(("book-a".into(), None)));
    }

    #[test]
    fn a_place_that_has_not_changed_is_not_written_again() {
        let mut keeper = Keeper::default();
        keeper.found_place(b"here".to_vec());
        keeper.set_place(b"here".to_vec());
        assert!(keeper.is_settled());
        keeper.set_place(b"there".to_vec());
        keeper.next();
        keeper.set_place(b"there".to_vec());
        assert!(keeper.waiting.is_empty());
        keeper.set_place(b"here".to_vec());
        assert_eq!(
            keeper.waiting.len(),
            1,
            "back before the write was answered"
        );
    }
}
