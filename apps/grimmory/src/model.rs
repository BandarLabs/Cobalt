//! What the app holds about a Grimmory library: books, libraries, shelves.
//!
//! Everything the server sends is bounded and tidied on the way in (one line,
//! no pictographs the panel's typeface cannot draw), so a title never breaks a
//! screen. Nothing here is kept across a restart except through `books.rs`.

use kobo_json::Value;

/// The most books one list may grow to, and the page the server is asked for.
pub const MAX_ENTRIES: usize = 400;
pub const PAGE_SIZE: u32 = 20;
pub const MAX_SHELVES: usize = 100;
const MAX_TITLE: usize = 200;
const MAX_AUTHORS: usize = 160;
const MAX_DESCRIPTION: usize = 700;

/// What kind of file a book's primary file is. Only an EPUB has a reader here.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Format {
    Epub,
    Pdf,
    Comic,
    Audio,
    #[default]
    Other,
}

impl Format {
    fn from_type(name: &str) -> Self {
        match name {
            "EPUB" => Self::Epub,
            "PDF" => Self::Pdf,
            "CBX" => Self::Comic,
            "AUDIOBOOK" => Self::Audio,
            _ => Self::Other,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Epub => "EPUB",
            Self::Pdf => "PDF",
            Self::Comic => "Comic",
            Self::Audio => "Audiobook",
            Self::Other => "Other format",
        }
    }

    pub const fn readable(self) -> bool {
        matches!(self, Self::Epub | Self::Comic)
    }
}

/// How far the owner has got, in the three words the app lets them set.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Status {
    #[default]
    Unread,
    Reading,
    Read,
    /// Paused, abandoned and the rest: shown, never offered.
    Other,
}

impl Status {
    fn from_server(text: &str) -> Self {
        match text {
            "READING" | "RE_READING" => Self::Reading,
            "READ" => Self::Read,
            "PAUSED" | "PARTIALLY_READ" | "WONT_READ" | "ABANDONED" => Self::Other,
            _ => Self::Unread,
        }
    }

    /// The word the server is sent. `Other` is never sent.
    pub const fn wire(self) -> &'static str {
        match self {
            Self::Reading => "READING",
            Self::Read => "READ",
            Self::Unread | Self::Other => "UNREAD",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Unread => "Unread",
            Self::Reading => "Reading",
            Self::Read => "Read",
            Self::Other => "Set aside",
        }
    }
}

/// One book as a list shows it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Entry {
    pub id: u64,
    pub title: String,
    pub authors: String,
    pub series: String,
    pub description: String,
    pub format: Format,
    /// The primary file's id, which progress is reported against.
    pub file_id: u64,
    pub size_kb: u64,
    pub status: Status,
    /// How far in, in tenths of a percent.
    pub tenths: Option<u16>,
}

impl Entry {
    pub fn from_json(value: &Value) -> Option<Self> {
        let id = positive(value.get("id")?)?;
        let metadata = value.get("metadata");
        let meta_text = |key: &str, limit| {
            metadata
                .and_then(|m| m.get(key))
                .and_then(Value::as_str)
                .map(|text| tidy(&strip_tags(text), limit))
                .unwrap_or_default()
        };
        let title = Some(meta_text("title", MAX_TITLE))
            .filter(|title| !title.is_empty())
            .or_else(|| {
                value
                    .get("title")
                    .and_then(Value::as_str)
                    .map(|title| tidy(title, MAX_TITLE))
            })
            .filter(|title| !title.is_empty())?;
        let authors = metadata
            .and_then(|m| m.get("authors"))
            .and_then(Value::as_array)
            .map(|names| {
                names
                    .iter()
                    .filter_map(Value::as_str)
                    .take(3)
                    .map(|name| tidy(name, 60))
                    .filter(|name| !name.is_empty())
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .map(|joined| tidy(&joined, MAX_AUTHORS))
            .unwrap_or_default();
        let mut series = meta_text("seriesName", 80);
        if let Some(number) = metadata
            .and_then(|m| m.get("seriesNumber"))
            .and_then(Value::as_f64)
            .filter(|n| n.is_finite() && *n > 0.0 && *n < 10_000.0)
        {
            if !series.is_empty() {
                series.push_str(&format!(" #{number}"));
            }
        }
        let file = value.get("primaryFile");
        let file_id = file
            .and_then(|f| f.get("id"))
            .and_then(positive)
            .unwrap_or(0);
        let format = file
            .and_then(|f| f.get("bookType"))
            .and_then(Value::as_str)
            .map_or(Format::Other, Format::from_type);
        let size_kb = file
            .and_then(|f| f.get("fileSizeKb"))
            .and_then(positive)
            .unwrap_or(0);
        let status = value
            .get("readStatus")
            .and_then(Value::as_str)
            .map_or(Status::Unread, Status::from_server);
        let tenths = [
            "epubProgress",
            "pdfProgress",
            "cbxProgress",
            "audiobookProgress",
        ]
        .into_iter()
        .filter_map(|key| value.get(key)?.get("percentage")?.as_f64())
        .find(|p| p.is_finite() && (0.0..=100.0).contains(p))
        // Rounded to a tenth: the server keeps one decimal.
        .map(tenths_of);
        Some(Self {
            id,
            title,
            authors,
            series,
            description: meta_text("description", MAX_DESCRIPTION),
            format,
            file_id,
            size_kb,
            status,
            tenths,
        })
    }

    /// A book as the home lists give it: flat, with the title, authors and
    /// progress at the top level.
    pub fn from_summary(value: &Value) -> Option<Self> {
        let id = positive(value.get("id")?)?;
        let title = value
            .get("title")
            .and_then(Value::as_str)
            .map(|title| tidy(title, MAX_TITLE))
            .filter(|title| !title.is_empty())?;
        let authors = value
            .get("authors")
            .and_then(Value::as_array)
            .map(|names| {
                names
                    .iter()
                    .filter_map(Value::as_str)
                    .take(3)
                    .map(|name| tidy(name, 60))
                    .filter(|name| !name.is_empty())
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .map(|joined| tidy(&joined, MAX_AUTHORS))
            .unwrap_or_default();
        let status = value
            .get("readStatus")
            .and_then(Value::as_str)
            .map_or(Status::Unread, Status::from_server);
        let tenths = value
            .get("readProgress")
            .and_then(Value::as_f64)
            .filter(|p| p.is_finite() && (0.0..=100.0).contains(p))
            .map(tenths_of);
        Some(Self {
            id,
            title,
            authors,
            series: String::new(),
            description: String::new(),
            format: value
                .get("primaryFileType")
                .and_then(Value::as_str)
                .map_or(Format::Other, Format::from_type),
            file_id: value.get("primaryFileId").and_then(positive).unwrap_or(0),
            size_kb: value.get("fileSizeKb").and_then(positive).unwrap_or(0),
            status,
            tenths,
        })
    }

    /// `12%`, `12.5%` or nothing.
    pub fn progress_words(&self) -> Option<String> {
        self.tenths.filter(|t| *t > 0).map(|t| {
            if t % 10 == 0 {
                format!("{}%", t / 10)
            } else {
                format!("{}.{}%", t / 10, t % 10)
            }
        })
    }

    /// The line a list says under the title.
    pub fn summary(&self) -> String {
        let mut parts = Vec::new();
        if !self.authors.is_empty() {
            parts.push(self.authors.clone());
        }
        match (self.status, self.progress_words()) {
            (Status::Read, _) => parts.push("Read".into()),
            (_, Some(words)) => parts.push(words),
            (Status::Other, None) => parts.push(Status::Other.label().into()),
            _ => {}
        }
        if !self.format.readable() {
            parts.push(self.format.label().into());
        }
        parts.join(" - ")
    }
}

/// A library the owner may narrow the list to.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct LibraryInfo {
    pub id: u64,
    pub name: String,
}

impl LibraryInfo {
    pub fn from_json(value: &Value) -> Option<Self> {
        Some(Self {
            id: positive(value.get("id")?)?,
            name: Some(tidy(value.get("name")?.as_str()?, 80)).filter(|n| !n.is_empty())?,
        })
    }
}

/// A shelf, and how many books the server says it holds.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ShelfInfo {
    pub id: u64,
    pub name: String,
    pub count: u32,
}

impl ShelfInfo {
    pub fn from_json(value: &Value) -> Option<Self> {
        Some(Self {
            id: positive(value.get("id")?)?,
            name: Some(tidy(value.get("name")?.as_str()?, 80)).filter(|n| !n.is_empty())?,
            count: value
                .get("bookCount")
                .and_then(Value::as_i64)
                .and_then(|n| u32::try_from(n).ok())
                .unwrap_or(0),
        })
    }
}

/// A server id: a positive whole number.
fn positive(value: &Value) -> Option<u64> {
    value
        .as_i64()
        .and_then(|n| u64::try_from(n).ok())
        .filter(|n| *n > 0 && *n < 1_000_000_000_000)
}

/// Descriptions come as HTML; the tags go and the words stay.
fn strip_tags(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut inside = false;
    for c in text.chars() {
        match c {
            '<' => {
                inside = true;
                out.push(' ');
            }
            '>' if inside => inside = false,
            _ if !inside => out.push(c),
            _ => {}
        }
    }
    out
}

/// One line of plain text no longer than `limit` characters.
///
/// Whitespace runs collapse, controls and the pictographs the reader's face
/// has no glyph for are dropped, and a cut ends in an ellipsis.
#[must_use]
pub fn tidy(text: &str, limit: usize) -> String {
    let mut out = String::new();
    let mut count = 0;
    let mut gap = false;
    for c in text.chars() {
        if c.is_whitespace() || c == '\u{200b}' {
            gap = !out.is_empty();
            continue;
        }
        if c.is_control() || !drawable(c) {
            continue;
        }
        if count >= limit {
            out.push('\u{2026}');
            return out;
        }
        if gap {
            out.push(' ');
            count += 1;
            gap = false;
        }
        out.push(c);
        count += 1;
    }
    out
}

/// Pictographs and joiners are drawn as empty boxes by the reader's typeface.
const fn drawable(c: char) -> bool {
    !matches!(
        c as u32,
        0x200d | 0xfe00..=0xfe0f | 0x2600..=0x27bf | 0x1f000..=0x1faff | 0xe0000..=0xe007f
    )
}

/// Bytes in the words a person says: `4.2 MB`.
pub fn size_words(kb: u64) -> String {
    if kb >= 1024 {
        format!("{}.{} MB", kb / 1024, (kb % 1024) * 10 / 1024)
    } else {
        format!("{kb} KB")
    }
}

/// A percentage already known to be between 0 and 100, in tenths.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn tenths_of(percent: f64) -> u16 {
    (percent * 10.0).round() as u16
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(json: &str) -> Option<Entry> {
        Entry::from_json(&kobo_json::parse(json).unwrap())
    }

    #[test]
    fn a_book_is_read_from_what_the_server_sends() {
        let book = entry(
            r#"{"id":42,"readStatus":"READING","primaryFile":{"id":7,"bookType":"EPUB","fileSizeKb":2048},
            "epubProgress":{"percentage":12.5,"cfi":"x"},
            "metadata":{"title":"Dune <b>Messiah</b>","authors":["Frank Herbert"],"seriesName":"Dune","seriesNumber":2.0,
            "description":"<p>The   sequel.</p>"},"unknown":[1,2,3]}"#,
        )
        .unwrap();
        assert_eq!(book.id, 42);
        assert_eq!(book.title, "Dune Messiah");
        assert_eq!(book.authors, "Frank Herbert");
        assert_eq!(book.series, "Dune #2");
        assert_eq!(book.description, "The sequel.");
        assert_eq!((book.file_id, book.size_kb), (7, 2048));
        assert!(book.format.readable());
        assert_eq!(book.status, Status::Reading);
        assert_eq!(book.tenths, Some(125));
        assert_eq!(book.summary(), "Frank Herbert - 12.5%");
    }

    #[test]
    fn a_sparse_book_still_lists_and_a_book_without_an_id_does_not() {
        let book = entry(r#"{"id":1,"title":"Bare"}"#).unwrap();
        assert_eq!((book.title.as_str(), book.file_id), ("Bare", 0));
        assert_eq!(book.status, Status::Unread);
        assert!(entry(r#"{"title":"No id"}"#).is_none());
        assert!(entry(r#"{"id":-3,"title":"Negative"}"#).is_none());
        assert!(entry(r#"{"id":3}"#).is_none());
    }

    #[test]
    fn other_formats_are_named_in_the_list() {
        let book =
            entry(r#"{"id":5,"title":"Scan","primaryFile":{"id":1,"bookType":"PDF"}}"#).unwrap();
        assert!(!book.format.readable());
        assert_eq!(book.summary(), "PDF");
        assert_eq!(size_words(2048), "2.0 MB");
        assert_eq!(size_words(300), "300 KB");
    }

    #[test]
    fn tidy_makes_one_short_drawable_line() {
        assert_eq!(tidy("  A\n\tlong   title  ", 50), "A long title");
        assert_eq!(tidy("Fire \u{1f525} news", 50), "Fire news");
        assert_eq!(tidy("abcdefghij", 5), "abcde\u{2026}");
    }
}
