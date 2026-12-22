//! Durable metadata for verified shelf files; a record is published only after
//! the file it names has been acknowledged by the shelf.
//!
//! The library is keyed by Grimmory's own book id, so downloading a book twice
//! replaces the first copy and keeps the reading position when the bytes are
//! the same.
use crate::settings::Quality;
use kobo_json::{ObjectBuilder, Value};
use kobo_state::record::{Error, Schema};

pub const KEY: &str = "books-v1";
/// The most one shelf file may weigh (the most Cobalt will fetch in one go),
/// and the most books the reader holds. A comic is kept as several files, so
/// it is not held to one file's weight.
pub const MAX_BYTES: usize = kobo_sdk::MAX_SHELF_DOWNLOAD;
pub const MAX_BOOKS: usize = 64;
/// The most parts one comic may be cut into.
pub const MAX_PARTS: usize = 400;
pub const RECORD_LIMIT: usize = 192 * 1024;

/// One part of a comic kept on the shelf: a small CBZ, named by its digest.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Part {
    pub digest: String,
    pub size: usize,
}

impl Part {
    pub fn from_bytes(bytes: &[u8]) -> Self {
        Self {
            digest: kobo_net::sha256::hex_digest(bytes),
            size: bytes.len(),
        }
    }

    #[must_use]
    pub fn file(&self) -> String {
        format!("{}.cbz", self.digest.get(..56).unwrap_or_default())
    }

    #[must_use]
    pub fn verifies(&self, bytes: &[u8]) -> bool {
        bytes.len() == self.size && kobo_net::sha256::hex_digest(bytes) == self.digest
    }

    fn valid(&self) -> bool {
        self.size > 0
            && self.size <= MAX_BYTES
            && self.digest.len() == 64
            && self
                .digest
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    }
}

/// What makes a kept book a comic: how it was cut and where the owner is.
/// The book's own `file`, `digest` and `size` name its first part.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ComicCopy {
    pub pages: u32,
    pub per_part: u32,
    pub rtl: bool,
    pub quality: Quality,
    /// The page the owner was on, counted from 0 over the whole comic.
    pub page: u32,
    /// Every part after the first.
    pub rest: Vec<Part>,
}

impl ComicCopy {
    fn parts(&self) -> usize {
        1 + self.rest.len()
    }

    fn valid(&self) -> bool {
        self.pages >= 1
            && self.per_part >= 1
            && self.page < self.pages
            && self.parts() <= MAX_PARTS
            && self.parts() == self.pages.div_ceil(self.per_part) as usize
            && self.rest.iter().all(Part::valid)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Book {
    /// The server's id for the book.
    pub id: u64,
    /// The id of the EPUB file, which progress is reported against.
    pub file_id: u64,
    pub title: String,
    pub authors: String,
    /// The shelf file's name: the digest's first 56 hex digits and `.epub`.
    pub file: String,
    pub digest: String,
    pub size: usize,
    /// Where the reader had got to, as the reader writes it.
    pub memory: String,
    /// How far in, in tenths of a percent, as last read here.
    pub tenths: u16,
    /// Present when this is a comic, kept in parts.
    pub comic: Option<ComicCopy>,
}

impl Book {
    pub fn from_bytes(
        id: u64,
        file_id: u64,
        title: &str,
        authors: &str,
        bytes: &[u8],
    ) -> Result<Self, Error> {
        let digest = kobo_net::sha256::hex_digest(bytes);
        let book = Self {
            id,
            file_id,
            title: title.into(),
            authors: authors.into(),
            file: format!("{}.epub", &digest[..56]),
            digest,
            size: bytes.len(),
            memory: String::new(),
            tenths: 0,
            comic: None,
        };
        book.validate()?;
        Ok(book)
    }

    /// What the book takes on the shelf: for a comic, all of its parts.
    #[must_use]
    pub fn weight(&self) -> usize {
        self.size
            + self
                .comic
                .as_ref()
                .map_or(0, |copy| copy.rest.iter().map(|part| part.size).sum())
    }

    /// A comic whose parts are all on the shelf. `parts` is every part in order.
    pub fn for_comic(
        id: u64,
        file_id: u64,
        title: &str,
        authors: &str,
        mut copy: ComicCopy,
        parts: Vec<Part>,
    ) -> Result<Self, Error> {
        let mut parts = parts.into_iter();
        let first = parts.next().ok_or(Error::Corrupt)?;
        copy.rest = parts.collect();
        let book = Self {
            id,
            file_id,
            title: title.into(),
            authors: authors.into(),
            file: first.file(),
            digest: first.digest,
            size: first.size,
            memory: String::new(),
            tenths: 0,
            comic: Some(copy),
        };
        book.validate()?;
        Ok(book)
    }

    /// Every file this book keeps on the shelf, in reading order.
    #[must_use]
    pub fn files(&self) -> Vec<String> {
        let mut files = vec![self.file.clone()];
        if let Some(copy) = &self.comic {
            files.extend(copy.rest.iter().map(Part::file));
        }
        files
    }

    /// Every part's digest and size, in reading order. An EPUB is one part.
    #[must_use]
    pub fn parts(&self) -> Vec<Part> {
        let mut parts = vec![Part {
            digest: self.digest.clone(),
            size: self.size,
        }];
        if let Some(copy) = &self.comic {
            parts.extend(copy.rest.iter().cloned());
        }
        parts
    }

    fn validate(&self) -> Result<(), Error> {
        let extension = if self.comic.is_some() { "cbz" } else { "epub" };
        let named = self
            .file
            .strip_prefix(&format!("{}.", self.digest.get(..56).unwrap_or_default()))
            == Some(extension);
        if !kobo_sdk::is_valid_key(&self.file)
            || self.id == 0
            || self.title.trim().is_empty()
            || self.title.len() > 1024
            || self.authors.len() > 1024
            || self.size == 0
            || self.size > MAX_BYTES
            || self.memory.len() > 16 * 1024
            || self.tenths > 1000
            || self.digest.len() != 64
            || !self
                .digest
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            || !named
            || self.comic.as_ref().is_some_and(|copy| !copy.valid())
        {
            return Err(Error::Corrupt);
        }
        Ok(())
    }

    pub fn verifies(&self, bytes: &[u8]) -> bool {
        bytes.len() == self.size && kobo_net::sha256::hex_digest(bytes) == self.digest
    }
}

fn decode_comic(value: &Value) -> Result<ComicCopy, Error> {
    let text = |key| value.get(key).and_then(Value::as_str).ok_or(Error::Corrupt);
    let number = |key| text(key)?.parse::<u32>().map_err(|_| Error::Corrupt);
    let mut rest = Vec::new();
    for entry in value
        .get("rest")
        .and_then(Value::as_array)
        .ok_or(Error::Corrupt)?
    {
        let (digest, size) = entry
            .as_str()
            .and_then(|text| text.split_once(':'))
            .ok_or(Error::Corrupt)?;
        rest.push(Part {
            digest: digest.into(),
            size: size.parse().map_err(|_| Error::Corrupt)?,
        });
    }
    Ok(ComicCopy {
        pages: number("pages")?,
        per_part: number("perPart")?,
        rtl: text("rtl")? == "1",
        quality: Quality::from_param(text("quality")?).ok_or(Error::Corrupt)?,
        page: number("page")?,
        rest,
    })
}

fn encode_comic(copy: &ComicCopy) -> Value {
    ObjectBuilder::new()
        .set("pages", copy.pages.to_string())
        .set("perPart", copy.per_part.to_string())
        .set("rtl", if copy.rtl { "1" } else { "0" })
        .set("quality", copy.quality.param())
        .set("page", copy.page.to_string())
        .set(
            "rest",
            Value::Array(
                copy.rest
                    .iter()
                    .map(|part| Value::from(format!("{}:{}", part.digest, part.size)))
                    .collect(),
            ),
        )
        .build()
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Library {
    pub books: Vec<Book>,
}

impl Library {
    pub fn restore(bytes: Option<&[u8]>) -> Result<Self, Error> {
        let Some(record) = Schema::new("grimmory.books", 1, RECORD_LIMIT)?
            .restore(bytes, |_, _| Err(Error::MigrationUnavailable))?
        else {
            return Ok(Self::default());
        };
        let values = record
            .payload
            .get("books")
            .and_then(Value::as_array)
            .ok_or(Error::Corrupt)?;
        if values.len() > MAX_BOOKS {
            return Err(Error::Corrupt);
        }
        let mut books = Vec::new();
        for value in values {
            let text = |key| value.get(key).and_then(Value::as_str).ok_or(Error::Corrupt);
            let number = |key| text(key)?.parse::<u64>().map_err(|_| Error::Corrupt);
            let book = Book {
                id: number("id")?,
                file_id: number("fileId")?,
                title: text("title")?.into(),
                authors: text("authors")?.into(),
                file: text("file")?.into(),
                digest: text("digest")?.into(),
                size: text("size")?.parse().map_err(|_| Error::Corrupt)?,
                memory: text("memory")?.into(),
                tenths: text("tenths")?.parse().map_err(|_| Error::Corrupt)?,
                comic: value.get("comic").map(decode_comic).transpose()?,
            };
            book.validate()?;
            if books.iter().any(|other: &Book| other.id == book.id) {
                return Err(Error::Corrupt);
            }
            books.push(book);
        }
        Ok(Self { books })
    }

    pub fn encode(&self) -> Result<Vec<u8>, Error> {
        if self.books.len() > MAX_BOOKS {
            return Err(Error::Corrupt);
        }
        let mut values = Vec::new();
        for book in &self.books {
            book.validate()?;
            let mut object = ObjectBuilder::new();
            if let Some(copy) = &book.comic {
                object = object.set("comic", encode_comic(copy));
            }
            values.push(
                object
                    .set("id", book.id.to_string())
                    .set("fileId", book.file_id.to_string())
                    .set("title", book.title.as_str())
                    .set("authors", book.authors.as_str())
                    .set("file", book.file.as_str())
                    .set("digest", book.digest.as_str())
                    .set("size", book.size.to_string())
                    .set("memory", book.memory.as_str())
                    .set("tenths", book.tenths.to_string())
                    .build(),
            );
        }
        Schema::new("grimmory.books", 1, RECORD_LIMIT)?.encode(
            &ObjectBuilder::new()
                .set("books", Value::Array(values))
                .build(),
        )
    }

    #[must_use]
    pub fn find(&self, id: u64) -> Option<&Book> {
        self.books.iter().find(|book| book.id == id)
    }

    /// Whether a book of this id could be added or replaced without passing
    /// the limit.
    #[must_use]
    pub fn has_room_for(&self, id: u64) -> bool {
        self.books.len() < MAX_BOOKS || self.find(id).is_some()
    }

    /// Adds a book, or replaces the copy of the same id. The place in the
    /// book is kept when the new copy is the same file as the old. Returns the
    /// files the replaced copy had that nothing uses now, to come off the shelf.
    pub fn insert(&mut self, mut book: Book) -> Result<Vec<String>, Error> {
        book.validate()?;
        let mut candidate = self.clone();
        let mut dropped = Vec::new();
        if let Some(old) = candidate.books.iter_mut().find(|old| old.id == book.id) {
            if book.file == old.file {
                book.memory.clone_from(&old.memory);
                book.tenths = old.tenths;
                if let (Some(new), Some(was)) = (&mut book.comic, &old.comic) {
                    if new.pages == was.pages && new.per_part == was.per_part {
                        new.page = was.page;
                    }
                }
            }
            dropped = old.files();
            *old = book;
        } else {
            if candidate.books.len() == MAX_BOOKS {
                return Err(Error::TooLarge);
            }
            candidate.books.push(book);
        }
        candidate.encode()?;
        dropped.retain(|file| !candidate.books.iter().any(|b| b.files().contains(file)));
        *self = candidate;
        Ok(dropped)
    }

    /// Whether any record other than `id`'s names this file.
    #[cfg(test)]
    #[must_use]
    pub fn shares(&self, file: &str, id: u64) -> bool {
        self.books
            .iter()
            .any(|other| other.id != id && other.files().iter().any(|f| f == file))
    }

    /// Takes a book out of the library, and says which of its files are now
    /// used by no other record, so they may be removed from the shelf.
    pub fn remove(&mut self, id: u64) -> Option<(Book, Vec<String>)> {
        let index = self.books.iter().position(|book| book.id == id)?;
        let book = self.books.remove(index);
        let orphaned = book
            .files()
            .into_iter()
            .filter(|file| !self.books.iter().any(|other| other.files().contains(file)))
            .collect();
        Some((book, orphaned))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn book(id: u64, bytes: &[u8]) -> Book {
        Book::from_bytes(id, id * 10, "River", "Sample", bytes).unwrap()
    }

    #[test]
    fn the_same_book_again_replaces_the_copy_and_keeps_the_place() {
        let mut library = Library::default();
        let mut first = book(1, b"A short book.");
        first.memory = "at 2\n".into();
        first.tenths = 125;
        library.insert(first.clone()).unwrap();
        library.insert(book(1, b"A short book.")).unwrap();
        assert_eq!(library.books.len(), 1);
        assert_eq!(library.books[0].memory, "at 2\n");
        assert_eq!(library.books[0].tenths, 125);
        // Changed bytes are a different file, and the place does not carry over.
        library.insert(book(1, b"A revised book.")).unwrap();
        assert_eq!(library.books.len(), 1);
        assert_eq!(library.books[0].memory, "");
        assert!(first.verifies(b"A short book."));
        assert!(!first.verifies(b"Another."));
    }

    #[test]
    fn the_library_survives_a_round_trip_and_refuses_a_future_version() {
        let mut library = Library::default();
        library.insert(book(1, b"One")).unwrap();
        library.insert(book(2, b"Two")).unwrap();
        let encoded = library.encode().unwrap();
        assert_eq!(Library::restore(Some(&encoded)).unwrap(), library);
        assert_eq!(Library::restore(None).unwrap(), Library::default());
        let future = String::from_utf8(encoded)
            .unwrap()
            .replace("\"version\":1", "\"version\":99");
        assert!(Library::restore(Some(future.as_bytes())).is_err());
    }

    #[test]
    fn an_invalid_record_cannot_enter_the_library() {
        let mut library = Library::default();
        let mut bad = book(1, b"Text");
        bad.file = "../other.epub".into();
        assert!(library.insert(bad).is_err());
        let mut bad = book(1, b"Text");
        bad.id = 0;
        assert!(library.insert(bad).is_err());
        assert!(library.books.is_empty());
    }

    #[test]
    fn the_library_holds_at_most_sixty_four_books() {
        let mut library = Library::default();
        for id in 1..=MAX_BOOKS as u64 {
            library
                .insert(book(id, format!("Book {id}").as_bytes()))
                .unwrap();
        }
        assert!(!library.has_room_for(999));
        assert!(library.has_room_for(3));
        assert!(library.insert(book(999, b"One too many")).is_err());
        assert_eq!(library.books.len(), MAX_BOOKS);
    }

    fn comic(id: u64, parts: &[&[u8]]) -> Book {
        let copy = ComicCopy {
            pages: 7,
            per_part: 3,
            rtl: true,
            quality: Quality::Small,
            page: 4,
            rest: Vec::new(),
        };
        Book::for_comic(
            id,
            id * 10,
            "Manga",
            "Someone",
            copy,
            parts.iter().map(|bytes| Part::from_bytes(bytes)).collect(),
        )
        .unwrap()
    }

    #[test]
    fn a_comic_is_kept_in_parts_and_survives_a_round_trip() {
        let mut library = Library::default();
        let kept = comic(5, &[b"one", b"two", b"three"]);
        assert_eq!(kept.files().len(), 3);
        assert!(std::path::Path::new(&kept.files()[0])
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("cbz")));
        assert!(kept.parts()[2].verifies(b"three"));
        library.insert(kept.clone()).unwrap();
        let encoded = library.encode().unwrap();
        assert_eq!(Library::restore(Some(&encoded)).unwrap(), library);
    }

    #[test]
    fn a_comic_whose_parts_do_not_add_up_is_refused() {
        // Seven pages, three to a part, is three parts.
        let copy = |per_part| ComicCopy {
            pages: 7,
            per_part,
            rtl: false,
            quality: Quality::Tiny,
            page: 0,
            rest: Vec::new(),
        };
        let parts = || vec![Part::from_bytes(b"a"), Part::from_bytes(b"b")];
        assert!(Book::for_comic(1, 1, "T", "", copy(3), parts()).is_err());
        let mut late = copy(3);
        late.page = 7;
        let three = vec![
            Part::from_bytes(b"a"),
            Part::from_bytes(b"b"),
            Part::from_bytes(b"c"),
        ];
        assert!(Book::for_comic(1, 1, "T", "", late, three).is_err());
    }

    #[test]
    fn removing_a_comic_frees_every_part_and_the_place_survives_a_redownload() {
        let mut library = Library::default();
        library
            .insert(comic(5, &[b"one", b"two", b"three"]))
            .unwrap();
        // Another comic sharing a part keeps that file on the shelf.
        library.insert(comic(6, &[b"one", b"x", b"y"])).unwrap();
        library.books[0].comic.as_mut().unwrap().page = 5;
        let again = library
            .insert(comic(5, &[b"one", b"two", b"three"]))
            .unwrap();
        assert!(again.is_empty());
        assert_eq!(library.books[0].comic.as_ref().unwrap().page, 5);
        let (_, orphaned) = library.remove(5).unwrap();
        assert_eq!(orphaned.len(), 2);
    }

    #[test]
    fn a_file_is_removed_from_the_shelf_only_when_no_other_book_uses_it() {
        let mut library = Library::default();
        library.insert(book(1, b"Twins")).unwrap();
        library.insert(book(2, b"Twins")).unwrap();
        library.insert(book(3, b"Alone")).unwrap();
        assert!(library.shares(&library.books[0].file, 1));
        let (_, orphaned) = library.remove(1).unwrap();
        assert!(orphaned.is_empty());
        let (_, orphaned) = library.remove(2).unwrap();
        assert_eq!(orphaned.len(), 1);
        assert!(library.remove(2).is_none());
    }
}
