//! The books an owner can keep a cast for: the ten whose lists somebody
//! wrote, the ones that were made by reading the novel, and their own.

use crate::cast::{clean, folded, read, write, Cast, Known, Person, MAX_NOTE, MAX_PEOPLE};
use kobo_json::{ObjectBuilder, Value};
use kobo_state::record::{Error, Schema};
use std::collections::BTreeMap;

/// By title, leaving out the article, which is the order they are listed in.
pub const SHIPPED: [(&str, &str); 10] = [
    ("anna-karenina", include_str!("../data/anna-karenina.txt")),
    ("bleak-house", include_str!("../data/bleak-house.txt")),
    (
        "brothers-karamazov",
        include_str!("../data/brothers-karamazov.txt"),
    ),
    ("monte-cristo", include_str!("../data/monte-cristo.txt")),
    (
        "crime-and-punishment",
        include_str!("../data/crime-and-punishment.txt"),
    ),
    ("the-idiot", include_str!("../data/the-idiot.txt")),
    ("middlemarch", include_str!("../data/middlemarch.txt")),
    ("les-miserables", include_str!("../data/les-miserables.txt")),
    ("vanity-fair", include_str!("../data/vanity-fair.txt")),
    ("war-and-peace", include_str!("../data/war-and-peace.txt")),
];

const RECORD: &str = "book-";
const OWN: &str = "own-";
/// How many books of their own an owner can keep a cast for.
pub const MAX_OWN: usize = 60;

pub fn record_key(id: &str) -> String {
    format!("{RECORD}{id}")
}

/// The book a record belongs to, for the keys that are records of books.
pub fn id_from_key(key: &str) -> Option<&str> {
    key.strip_prefix(RECORD).filter(|id| !id.is_empty())
}

pub fn is_own_id(id: &str) -> bool {
    id.starts_with(OWN)
}

/// Which person of a book, among the ones the app came with or the ones the
/// owner put there.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Who {
    pub own: bool,
    pub index: usize,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Book {
    pub id: String,
    /// The list the app came with. It is never changed.
    shipped: Option<Cast>,
    told: bool,
    /// The owner's own list, or the people they added to a shipped one.
    pub own: Cast,
    /// What the owner wrote about people in the shipped list, by the name
    /// each is filed under, so a corrected list keeps its notes.
    notes: BTreeMap<String, String>,
    /// Whether the owner's part could not be read. What is left of it is
    /// still on the reader, so nothing new may be written over it.
    pub closed: bool,
}

fn schema() -> Schema {
    Schema::new("cast-list", 1, 256 * 1024).expect("a valid record name and limit")
}

/// The books that come with the app.
pub fn shipped() -> Vec<Book> {
    SHIPPED
        .iter()
        .filter_map(|(id, text)| {
            Some(Book {
                id: (*id).to_owned(),
                shipped: Some(read(text).ok()?),
                ..Book::default()
            })
        })
        .collect()
}

impl Book {
    pub fn of_their_own(id: String, cast: Cast) -> Self {
        Self {
            id,
            own: cast,
            ..Self::default()
        }
    }

    /// A novel from the library, or for one of the ten what reading it adds.
    pub fn from_library(id: String, cast: Cast) -> Self {
        Self {
            id,
            shipped: Some(cast),
            told: true,
            ..Self::default()
        }
    }

    /// Whether the novel's own words are in the list yet.
    pub const fn is_told(&self) -> bool {
        self.told
    }

    pub fn add_told(&mut self, told: Cast) {
        if let Some(cast) = &mut self.shipped {
            cast.add_told(told);
        }
        self.told = true;
    }

    pub fn is_own(&self) -> bool {
        self.shipped.is_none()
    }

    /// The list that says what the book is and how it is divided.
    pub fn cast(&self) -> &Cast {
        self.shipped.as_ref().unwrap_or(&self.own)
    }

    fn all(&self) -> impl Iterator<Item = (Who, &Person)> {
        let shipped = self
            .shipped
            .iter()
            .flat_map(|cast| cast.people.iter())
            .enumerate()
            .map(|(index, person)| (Who { own: false, index }, person));
        let own = self
            .own
            .people
            .iter()
            .enumerate()
            .map(|(index, person)| (Who { own: true, index }, person));
        shipped.chain(own)
    }

    fn person(&self, who: Who) -> Option<&Person> {
        if who.own {
            self.own.people.get(who.index)
        } else {
            self.shipped.as_ref()?.people.get(who.index)
        }
    }

    /// Everybody that somebody who has read this far has met.
    pub fn known(&self, read: u16) -> Vec<(Who, Known<'_>)> {
        self.all()
            .filter_map(|(who, person)| Some((who, person.known(read)?)))
            .collect()
    }

    pub fn known_person(&self, who: Who, read: u16) -> Option<Known<'_>> {
        self.person(who)?.known(read)
    }

    /// The people met so far who are called something like this.
    ///
    /// A name met later and a name that is nowhere in the book both find
    /// nobody, and nothing here can tell the two apart.
    pub fn called(&self, words: &str, read: u16) -> Vec<(Who, Known<'_>)> {
        let words = folded(words.trim());
        if words.is_empty() {
            return Vec::new();
        }
        self.known(read)
            .into_iter()
            .filter(|(_, known)| {
                std::iter::once(known.name)
                    .chain(known.others.iter().copied())
                    .any(|name| folded(name).contains(&words))
            })
            .collect()
    }

    pub fn note(&self, who: Who) -> &str {
        self.person(who).map_or("", |person| {
            if who.own {
                person.note()
            } else {
                self.notes.get(person.key()).map_or("", String::as_str)
            }
        })
    }

    pub fn set_note(&mut self, who: Who, note: &str) {
        if who.own {
            if let Some(person) = self.own.people.get_mut(who.index) {
                person.set_note(note);
            }
            return;
        }
        let Some(key) = self.person(who).map(|person| person.key().to_owned()) else {
            return;
        };
        let note = clean(note, MAX_NOTE);
        if note.is_empty() {
            self.notes.remove(&key);
        } else {
            self.notes.insert(key, note);
        }
    }

    /// Adds somebody the owner has met. Returns nobody when the list is full.
    pub fn add(&mut self, person: Person) -> Option<Who> {
        if self.own.people.len() >= MAX_PEOPLE {
            return None;
        }
        self.own.people.push(person);
        Some(Who {
            own: true,
            index: self.own.people.len() - 1,
        })
    }

    /// The name a person is filed under, to find them again after the app has
    /// been closed. It may be one the owner has not read yet, so it is for
    /// the reader's store and never for a screen.
    pub fn key(&self, who: Who) -> &str {
        self.person(who).map_or("", Person::key)
    }

    pub fn find(&self, own: bool, key: &str) -> Option<Who> {
        self.all()
            .find(|(who, person)| who.own == own && person.key() == key)
            .map(|(who, _)| who)
    }

    /// The owner's part of the book, for the reader's store. A book with
    /// nothing of theirs in it has none.
    ///
    /// # Errors
    ///
    /// Refuses a list larger than the store takes.
    pub fn record(&self) -> Result<Option<Vec<u8>>, Error> {
        if !self.is_own() && self.own.people.is_empty() && self.notes.is_empty() {
            return Ok(None);
        }
        let notes: Vec<Value> = self
            .notes
            .iter()
            .map(|(name, note)| {
                Value::Array(vec![Value::from(name.as_str()), Value::from(note.as_str())])
            })
            .collect();
        let payload = ObjectBuilder::new()
            .set("cast", write(&self.own))
            .set("notes", notes)
            .build();
        schema().encode(&payload).map(Some)
    }

    /// Takes back what [`Self::record`] wrote.
    ///
    /// # Errors
    ///
    /// Says why the record could not be read, leaving the book as it was.
    pub fn restore(&mut self, bytes: &[u8]) -> Result<(), Error> {
        let restored = schema()
            .restore(Some(bytes), |_, _| Err(Error::MigrationUnavailable))?
            .ok_or(Error::Corrupt)?;
        let payload = &restored.payload;
        let text = payload
            .get("cast")
            .and_then(Value::as_str)
            .ok_or(Error::Corrupt)?;
        let own = read(text).map_err(|_| Error::Corrupt)?;
        if self.is_own() && own.title.is_empty() {
            return Err(Error::Corrupt);
        }
        let mut notes = BTreeMap::new();
        for pair in payload
            .get("notes")
            .and_then(Value::as_array)
            .unwrap_or_default()
        {
            let text = |index| pair.index(index).and_then(Value::as_str);
            if let (Some(name), Some(note)) = (text(0), text(1)) {
                notes.insert(name.to_owned(), note.to_owned());
            }
        }
        self.own = own;
        self.notes = notes;
        Ok(())
    }
}

/// An unused name for a new book of the owner's.
pub fn new_id(books: &[Book]) -> Option<String> {
    if books.iter().filter(|book| book.is_own()).count() >= MAX_OWN {
        return None;
    }
    (0..MAX_OWN)
        .map(|number| format!("{OWN}{number:03}"))
        .find(|id| books.iter().all(|book| book.id != *id))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn book(id: &str) -> Book {
        shipped()
            .into_iter()
            .find(|book| book.id == id)
            .expect("a book that comes with the app")
    }

    #[test]
    fn all_ten_lists_can_be_read_and_say_how_their_books_are_divided() {
        let books = shipped();
        assert_eq!(books.len(), SHIPPED.len());
        for book in &books {
            let cast = book.cast();
            assert!(!cast.title.is_empty() && !cast.author.is_empty());
            assert!(!cast.parts.is_empty(), "{}", cast.title);
            assert!(cast.people.len() >= 30, "{}", cast.title);
        }
        for (id, chapters) in [
            ("war-and-peace", 365),
            ("middlemarch", 87),
            ("the-idiot", 50),
        ] {
            assert_eq!(book(id).cast().last_chapter(), chapters);
        }
    }

    #[test]
    fn nobody_is_known_before_the_first_chapter_and_everybody_is_by_the_last() {
        for book in shipped() {
            assert!(book.known(0).is_empty(), "{}", book.id);
            let last = book.cast().last_chapter();
            assert_eq!(book.known(last).len(), book.cast().people.len());
        }
    }

    #[test]
    fn people_come_in_the_chapters_the_novels_give_them() {
        // Looked up by hand in the texts, beside the script's own check.
        for (id, chapter, name) in [
            ("war-and-peace", 1, "Anna Pavlovna Scherer"),
            ("bleak-house", 11, "Jo"),
            ("vanity-fair", 5, "William Dobbin"),
            ("monte-cristo", 33, "Count of Monte Cristo"),
            ("les-miserables", 159, "Gavroche"),
        ] {
            let book = book(id);
            let met = |read| book.known(read).iter().any(|(_, known)| known.name == name);
            assert!(!met(chapter - 1), "{name} is there too soon");
            assert!(met(chapter), "{name} is not there by chapter {chapter}");
        }
    }

    #[test]
    fn a_search_says_the_same_of_a_later_name_as_of_one_that_is_nowhere() {
        let book = book("monte-cristo");
        assert_eq!(book.called("Haydée", 44), book.called("Zebedee", 44));
        assert_eq!(book.called("haydee", 45).len(), 1);
        assert!(book.called("  ", 45).is_empty());
    }

    #[test]
    fn notes_and_added_people_come_back_and_the_shipped_list_is_not_copied() {
        let mut novel = book("bleak-house");
        assert_eq!(novel.record(), Ok(None));
        let krook = novel.called("krook", 5)[0].0;
        novel.set_note(krook, "The bottle shop");
        let added = novel
            .add(Person::new(5, "The man on the stairs", ""))
            .expect("room");
        let bytes = novel.record().expect("small").expect("something to keep");
        assert!(bytes.len() < 400, "{} bytes", bytes.len());
        let mut again = book("bleak-house");
        again.restore(&bytes).expect("a whole record");
        assert_eq!(again, novel);
        assert_eq!(again.note(krook), "The bottle shop");
        assert_eq!(again.find(true, "The man on the stairs"), Some(added));
        assert_eq!(again.find(false, "The man on the stairs"), None);
        again.set_note(krook, "");
        assert_eq!(again.note(krook), "");
    }

    #[test]
    fn a_damaged_record_is_refused_and_changes_nothing() {
        let mut novel = book("middlemarch");
        for damaged in [
            &b"nonsense"[..],
            br#"{"schema":"cast-list","version":1,"payload":{}}"#,
            br#"{"schema":"cast-list","version":2,"payload":{"cast":""}}"#,
            br#"{"schema":"cast-list","version":1,"payload":{"cast":"1 = nobody"}}"#,
        ] {
            assert!(novel.restore(damaged).is_err());
        }
        assert_eq!(novel.record(), Ok(None));
        let old = br#"{"schema":"cast-list","version":1,"payload":{"cast":"3 Anna"}}"#;
        novel.restore(old).expect("a record with no notes in it");
        assert_eq!(novel.own.people.len(), 1);
        let mut own = Book::of_their_own("own-000".into(), Cast::default());
        assert!(own.restore(old).is_err(), "an own list names its book");
    }

    #[test]
    fn new_books_take_the_first_free_name_until_there_are_too_many() {
        let mut books = shipped();
        for _ in 0..MAX_OWN {
            let id = new_id(&books).expect("a free name");
            assert!(is_own_id(&id));
            assert!(kobo_sdk::is_valid_key(&record_key(&id)));
            books.push(Book::of_their_own(id, Cast::default()));
        }
        assert_eq!(new_id(&books), None);
        books.retain(|book| book.id != "own-007");
        assert_eq!(new_id(&books).as_deref(), Some("own-007"));
        assert_eq!(id_from_key("book-own-007"), Some("own-007"));
        assert_eq!(id_from_key("characters.v1"), None);
    }
}
