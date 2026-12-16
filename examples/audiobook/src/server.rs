//! An Audiobookshelf server's shelf, read over the runtime's own network and
//! copied onto the reader a piece at a time.
//!
//! The app never holds the account key: it names `audiobookshelf` in a request
//! and the runtime attaches it, having checked the address against the server
//! the owner entered. Everything here is either a request to build or the
//! answer to one, so the screens in `main` can stay about what is on the panel.
//!
//! A book is saved as its own parts rather than as one archive. An archive is
//! read into memory whole, and a book is hundreds of megabytes; a part is
//! played from its own file as it goes, so the size of a book is the card's
//! business rather than the reader's memory.

use kobo_json::Value;
use kobo_sdk::{Credential, Task};

/// The name the runtime knows the server key by.
pub const SECRET: &str = "audiobookshelf";
/// The largest answer asked for at once, which is also the largest piece the
/// shelf will take in one write.
///
/// The runtime caps a shelf write at [`kobo_protocol::MAX_SHELF_CHUNK`] and
/// refuses a larger one, so a bigger request is not a faster copy: it is a
/// copy whose every piece is refused, and the failure only shows up on a real
/// file, because the fixtures a check runs against are smaller than the cap.
pub const CHUNK: u32 = 256 * 1024;
/// The most a listing or a book's detail may be. A page of twenty-five books
/// is a few kilobytes; this is the ceiling that says so.
pub const MAX_JSON: u32 = 1024 * 1024;
/// How many books one page of the server's shelf holds.
pub const PAGE: u32 = 25;
/// The most pages one listing will ask for, which is what the policy allows
/// a page number to reach. A library longer than this is read as far as it
/// goes rather than paged for ever.
pub const MAX_PAGES: u32 = 200;

/// One audio file of a book, as the server names it and as it is saved here.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Part {
    /// The server's identifier for the file inside the book.
    pub ino: String,
    /// The shelf key this part is saved under.
    pub name: String,
    /// How many bytes the server says it is.
    pub bytes: u64,
}

/// One book on the server, as much of it as a row needs.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Book {
    pub id: String,
    pub title: String,
    pub author: String,
    pub duration_s: u64,
    /// The parts, once the book's detail has been read.
    pub parts: Vec<Part>,
}

impl Book {
    /// How long the book is, as a row says it.
    #[must_use]
    pub fn length(&self) -> String {
        if self.duration_s == 0 {
            return String::new();
        }
        let milliseconds = u32::try_from(self.duration_s.saturating_mul(1_000)).unwrap_or(u32::MAX);
        kobo_sdk::audio::span(milliseconds)
    }

    /// What the book weighs, as a row says it.
    #[must_use]
    pub fn weight(&self) -> u64 {
        self.parts.iter().map(|part| part.bytes).sum()
    }
}

/// The shelf key a book's part is saved under.
///
/// A shelf key is a file name: lowercase letters, digits, dot, dash and
/// underscore. The book's identifier is hashed into it so two books whose
/// titles match never share a part, and the index keeps the order the server
/// gave, which is the order the book is heard in.
#[must_use]
pub fn part_name(item: &str, index: usize, extension: &str) -> String {
    let digest = item.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x100_0000_01b3)
    });
    let extension = extension
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .collect::<String>()
        .to_ascii_lowercase();
    let extension = if extension.is_empty() {
        "mp3".to_owned()
    } else {
        extension
    };
    format!("abs-{digest:016x}-{index:03}.{extension}")
}

/// A request for one page of a library, numbered from zero.
#[must_use]
pub fn items_url(server: &str, library: &str, page: u32) -> String {
    format!(
        "{server}/api/libraries/{library}/items?limit={PAGE}&page={page}&sort=addedAt&desc=1&minified=1"
    )
}

/// A request for one book's detail, which carries its files and their sizes.
#[must_use]
pub fn item_url(server: &str, item: &str) -> String {
    format!("{server}/api/items/{item}")
}

/// A request for part of one audio file. The runtime turns the offset into a
/// range request, so a book is read in pieces rather than in one answer too
/// large to carry.
#[must_use]
pub fn file_url(server: &str, item: &str, ino: &str) -> String {
    format!("{server}/api/items/{item}/file/{ino}")
}

/// A read of the server, with the account key the runtime keeps.
#[must_use]
pub fn get(url: String, offset: u32, max_bytes: u32) -> Task {
    Task::Fetch {
        url,
        offset,
        max_bytes,
        credential: Some(Credential::bearer(SECRET)),
        headers: Vec::new(),
    }
}

/// The library to read from the account's libraries.
///
/// A server can hold a books library and a podcasts library; this reads the
/// first books library. The identifier is what every later request is made
/// against, so a server with neither answers `None` rather than a guess.
#[must_use]
pub fn parse_library(answer: &str) -> Option<String> {
    let value = kobo_json::parse(answer).ok()?;
    value
        .get("libraries")?
        .as_array()?
        .iter()
        .find(|library| library.get("mediaType").and_then(Value::as_str) == Some("book"))
        .and_then(|library| library.get("id").and_then(Value::as_str))
        .map(str::to_owned)
}

/// A page of a library, and how many books the library holds in all.
#[must_use]
pub fn parse_items(answer: &str) -> Option<(Vec<Book>, u64)> {
    let value = kobo_json::parse(answer).ok()?;
    let total = value
        .get("total")
        .and_then(Value::as_i64)
        .and_then(|total| u64::try_from(total).ok())
        .unwrap_or(0);
    let books = value
        .get("results")?
        .as_array()?
        .iter()
        .filter_map(|item| {
            let id = item.get("id").and_then(Value::as_str)?.to_owned();
            let media = item.get("media")?;
            let metadata = media.get("metadata")?;
            let title = metadata
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .trim()
                .to_owned();
            if title.is_empty() {
                return None;
            }
            let author = metadata
                .get("authorName")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .trim()
                .to_owned();
            let duration_s = media
                .get("duration")
                .and_then(Value::as_f64)
                .filter(|seconds| *seconds > 0.0)
                .map_or(0, whole_seconds);
            Some(Book {
                id,
                title,
                author,
                duration_s,
                parts: Vec::new(),
            })
        })
        .collect();
    Some((books, total))
}

/// A duration as the shelf counts it: whole seconds, never negative, and
/// never more than a `u64` can hold. The server reports it as a float, which
/// is why the conversion is here rather than at each call.
fn whole_seconds(value: f64) -> u64 {
    let rounded = value.round().clamp(0.0, 1e18);
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "rounded into 0..=1e18 above, so the cast is exact and signed the right way"
    )]
    let seconds = rounded as u64;
    seconds
}

/// A file's inode as the server wrote it. Audiobookshelf sends it as a
/// string in its current releases and as a number in older ones, so both are
/// read rather than one silently making every book unreadable.
fn ino_of(value: &Value) -> Option<u64> {
    if let Some(text) = value.as_str() {
        return text.parse().ok();
    }
    value.as_i64().and_then(|number| u64::try_from(number).ok())
}

/// One book's detail: the same facts a row shows, and the audio files it is
/// made of, in the order the server keeps them.
#[must_use]
pub fn parse_item(answer: &str) -> Option<Book> {
    let value = kobo_json::parse(answer).ok()?;
    let id = value.get("id").and_then(Value::as_str)?.to_owned();
    let media = value.get("media")?;
    let metadata = media.get("metadata")?;
    let title = metadata
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_owned();
    if title.is_empty() {
        return None;
    }
    let author = metadata
        .get("authorName")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_owned();
    let duration_s = media
        .get("duration")
        .and_then(Value::as_f64)
        .filter(|seconds| *seconds > 0.0)
        .map_or(0, whole_seconds);
    let mut parts = Vec::new();
    for file in value.get("libraryFiles")?.as_array()? {
        // A book can carry an ebook beside its audio; only the audio is a
        // part of the book this application plays.
        if file.get("fileType").and_then(Value::as_str) != Some("audio") {
            continue;
        }
        let Some(ino) = file.get("ino").and_then(ino_of) else {
            continue;
        };
        let ino = ino.to_string();
        let file_metadata = file.get("metadata");
        let extension = file_metadata
            .and_then(|metadata| metadata.get("ext"))
            .and_then(Value::as_str)
            .unwrap_or_default();
        let bytes = file_metadata
            .and_then(|metadata| metadata.get("size"))
            .and_then(Value::as_i64)
            .and_then(|size| u64::try_from(size).ok())
            .unwrap_or(0);
        parts.push(Part {
            name: part_name(&id, parts.len(), extension),
            ino,
            bytes,
        });
    }
    if parts.is_empty() {
        return None;
    }
    Some(Book {
        id,
        title,
        author,
        duration_s,
        parts,
    })
}

/// What a book that has been copied onto the reader is called there.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Saved {
    pub id: String,
    pub title: String,
    pub author: String,
    /// The shelf keys its parts were saved under, in playing order.
    pub names: Vec<String>,
}

/// The saved books, as the store keeps them: one line a book, fields
/// separated by a unit separator so a title may hold anything.
#[must_use]
pub fn write_saved(saved: &[Saved]) -> Vec<u8> {
    saved
        .iter()
        .filter(|book| !book.id.is_empty() && !breaks_record(&book.id))
        .map(|book| {
            format!(
                "{}\u{1f}{}\u{1f}{}\u{1f}{}",
                book.id,
                stored(&book.title),
                stored(&book.author),
                book.names
                    .iter()
                    .map(|name| stored(name))
                    .collect::<Vec<_>>()
                    .join("\u{1e}")
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
        .into_bytes()
}

/// Whether text would break the one-line-per-book record it is written into.
fn breaks_record(text: &str) -> bool {
    text.chars()
        .any(|character| matches!(character, '\n' | '\r' | '\u{1f}' | '\u{1e}'))
}

/// Text as it is written into a record. A book's title can hold anything,
/// this format's own separators included, so the characters that would break
/// the record become spaces: the shelf still names the book.
fn stored(text: &str) -> String {
    text.chars()
        .map(|character| {
            if breaks_record(&character.to_string()) {
                ' '
            } else {
                character
            }
        })
        .collect()
}

/// Reads the saved books back. A line that cannot be read is skipped rather
/// than failing the record: the cost is one book that has to be downloaded
/// again, and the alternative is every book forgotten over one bad line.
#[must_use]
pub fn parse_saved(saved: &[u8]) -> Vec<Saved> {
    String::from_utf8_lossy(saved)
        .lines()
        .filter_map(|line| {
            let mut fields = line.split('\u{1f}');
            let id = fields.next()?.to_owned();
            let title = fields.next()?.to_owned();
            let author = fields.next().unwrap_or_default().to_owned();
            let names = fields
                .next()
                .unwrap_or_default()
                .split('\u{1e}')
                .filter(|name| !name.is_empty())
                .map(str::to_owned)
                .collect::<Vec<_>>();
            if id.is_empty() || names.is_empty() {
                return None;
            }
            Some(Saved {
                id,
                title,
                author,
                names,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIBRARIES: &str = r#"{"libraries":[
        {"id":"pod-1","name":"Podcasts","mediaType":"podcast"},
        {"id":"book-1","name":"Audiobooks","mediaType":"book"}]}"#;

    const ITEMS: &str = r#"{"results":[
        {"id":"i-1","media":{"metadata":{"title":"The Quiet Shelf","authorName":"A. Reader"},"duration":3600.4}},
        {"id":"i-2","media":{"metadata":{"title":"  ","authorName":"Nobody"},"duration":10}},
        {"id":"i-3","media":{"metadata":{"title":"No Duration"}}}],
        "total":31,"limit":25,"page":0}"#;

    const ITEM: &str = r#"{"id":"i-1","media":{"metadata":{"title":"The Quiet Shelf","authorName":"A. Reader"},"duration":3600},
        "libraryFiles":[
        {"ino":"2","fileType":"audio","metadata":{"filename":"02.mp3","ext":"mp3","size":2048}},
        {"ino":"1","fileType":"audio","metadata":{"filename":"01.MP3","ext":"MP3","size":1024}},
        {"ino":"3","fileType":"ebook","metadata":{"filename":"book.epub","ext":"epub","size":9999}}]}"#;

    #[test]
    fn the_books_library_is_the_one_read() {
        assert_eq!(parse_library(LIBRARIES).as_deref(), Some("book-1"));
        assert_eq!(parse_library(r#"{"libraries":[]}"#), None);
        assert_eq!(parse_library("not json"), None);
        assert_eq!(
            parse_library(r#"{"libraries":[{"id":"p","mediaType":"podcast"}]}"#),
            None
        );
    }

    #[test]
    fn a_page_of_books_keeps_what_a_row_shows() {
        let (books, total) = parse_items(ITEMS).unwrap();
        assert_eq!(total, 31);
        assert_eq!(books.len(), 2, "a book with no title is not a row");
        assert_eq!(books[0].id, "i-1");
        assert_eq!(books[0].title, "The Quiet Shelf");
        assert_eq!(books[0].author, "A. Reader");
        assert_eq!(books[0].duration_s, 3600);
        assert_eq!(books[0].length(), "1 h 00 min");
        assert_eq!(books[1].length(), "", "no duration says nothing");
        assert!(parse_items(r#"{"results":[]}"#).unwrap().0.is_empty());
        assert_eq!(parse_items("[]"), None);
    }

    #[test]
    fn a_books_parts_are_its_audio_files_in_the_order_the_server_keeps() {
        let book = parse_item(ITEM).unwrap();
        assert_eq!(book.title, "The Quiet Shelf");
        assert_eq!(book.parts.len(), 2, "the ebook is not a part");
        assert_eq!(book.parts[0].ino, "2");
        assert_eq!(book.parts[1].ino, "1");
        assert_eq!(book.weight(), 3072);
        assert!(book.parts[0].name.ends_with("-000.mp3"));
        assert!(book.parts[1].name.ends_with("-001.mp3"));
        assert_ne!(book.parts[0].name, book.parts[1].name);
    }

    #[test]
    fn a_book_with_no_audio_is_not_a_book_this_app_can_play() {
        let answer = r#"{"id":"i-9","media":{"metadata":{"title":"Words"}},
            "libraryFiles":[{"ino":"1","fileType":"ebook","metadata":{"ext":"epub"}}]}"#;
        assert_eq!(parse_item(answer), None);
    }

    #[test]
    fn a_shelf_name_is_a_key_the_runtime_accepts() {
        for (index, extension) in [(0, "mp3"), (7, "M4B"), (12, ""), (63, "weird ext")] {
            let name = part_name("i-1", index, extension);
            assert!(kobo_protocol::is_valid_key(&name), "{name}");
            assert!(name.len() <= kobo_protocol::MAX_STORE_KEY_LEN, "{name}");
        }
        // A name is derived from the book and the part, so it is the same
        // name in a later run and a different one for the next part.
        let first = part_name("i-1", 0, "mp3");
        assert_eq!(first, part_name("i-1", 0, "mp3"), "a name is stable");
        assert!(
            first.starts_with("abs-") && first.ends_with("mp3"),
            "{first}"
        );
        assert_ne!(first, part_name("i-1", 1, "mp3"));
        assert_ne!(part_name("i-1", 0, "mp3"), part_name("i-2", 0, "mp3"));
        assert_eq!(part_name("i-1", 0, ""), part_name("i-1", 0, "mp3"));
    }

    #[test]
    fn a_piece_is_what_the_shelf_will_take() {
        assert_eq!(
            CHUNK as usize,
            kobo_protocol::MAX_SHELF_CHUNK,
            "a piece larger than the shelf takes is a copy that cannot be written"
        );
    }

    #[test]
    fn the_urls_are_the_ones_the_server_answers() {
        let server = "https://shelf.example";
        assert_eq!(
            items_url(server, "lib-1", 0),
            "https://shelf.example/api/libraries/lib-1/items?limit=25&page=0&sort=addedAt&desc=1&minified=1"
        );
        assert_eq!(
            items_url(server, "lib-1", 3),
            "https://shelf.example/api/libraries/lib-1/items?limit=25&page=3&sort=addedAt&desc=1&minified=1"
        );
        assert_eq!(
            item_url(server, "i-1"),
            "https://shelf.example/api/items/i-1"
        );
        assert_eq!(
            file_url(server, "i-1", "4"),
            "https://shelf.example/api/items/i-1/file/4"
        );
    }

    #[test]
    fn saved_books_survive_a_title_with_anything_in_it() {
        let saved = vec![
            Saved {
                id: "i-1".into(),
                title: "The Quiet\tShelf\nTwo".into(),
                author: "A. Reader".into(),
                names: vec!["abs-1-000.mp3".into(), "abs-1-001.mp3".into()],
            },
            Saved {
                id: "i-2".into(),
                title: "Another".into(),
                author: String::new(),
                names: vec!["abs-2-000.m4b".into()],
            },
        ];
        let bytes = write_saved(&saved);
        // The title's newline would break a one-line record, so it is stored
        // as a space and the book is still named on the shelf; a tab is
        // harmless and survives.
        let mut flattened = saved.clone();
        flattened[0].title = "The Quiet\tShelf Two".into();
        assert_eq!(parse_saved(&bytes), flattened);
        assert!(parse_saved(b"").is_empty());
        assert!(
            parse_saved(b"no fields at all\n\nbroken\x1fbook").is_empty(),
            "a line without parts is not a saved book"
        );
    }
}
