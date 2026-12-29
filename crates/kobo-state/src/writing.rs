//! Draft's on-disk index and piece names, shared with the read-only computer sync.
//! The text remains in its original keys. Book membership is optional metadata.
use crate::record::{self, Schema};
use kobo_json::{ObjectBuilder, Value};

/// The key the list of drafts is kept under.
pub const LIST_KEY: &str = "drafts";

/// The most keys this application spends on the pieces of drafts.
///
/// The store holds a fixed number of keys for an application, and the list,
/// the settings and a copy being offered to a computer need theirs. At this
/// many pieces the reader holds several million characters of writing.
pub const MAX_PIECES: usize = 200;

/// One draft, as the list of drafts shows it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Entry {
    pub id: u32,
    /// What the draft's first line calls it.
    pub title: String,
    /// The name the writer gave it, which it goes by instead of its first
    /// line.
    pub name: Option<String>,
    pub words: usize,
    /// When it was last written in, in milliseconds since 1970. Zero when
    /// that is not known.
    pub updated: u64,
    /// A lower bound when restoring. Older records only have the word count.
    pub pieces: usize,
}

impl Entry {
    /// What the draft is called on the list, on its page and on a copy.
    #[must_use]
    pub fn shown(&self) -> &str {
        self.name.as_deref().unwrap_or(&self.title)
    }
}

/// The drafts on the reader.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Shelf {
    entries: Vec<Entry>,
    /// The number the next new draft takes. Never reused, so the pieces of
    /// a deleted draft can never be read as part of a later one.
    next: u32,
}

fn schema() -> Schema {
    Schema::new("draft.list", 1, record::MAX_RECORD_BYTES).expect("fixed list schema")
}

impl Shelf {
    /// Reads the saved list.
    ///
    /// # Errors
    ///
    /// When the record is damaged or was written by a newer release. The
    /// caller makes the list again from the keys rather than starting empty.
    pub fn restore(bytes: Option<&[u8]>) -> Result<Self, record::Error> {
        let Some(restored) =
            schema().restore(bytes, |_, _| Err(record::Error::MigrationUnavailable))?
        else {
            return Ok(Self::default());
        };
        let number = |value: &Value, key: &str| {
            value
                .get(key)
                .and_then(Value::as_str)
                .and_then(|text| text.parse::<u64>().ok())
        };
        let payload = &restored.payload;
        let mut shelf = Self {
            entries: Vec::new(),
            next: number(payload, "next")
                .and_then(|next| u32::try_from(next).ok())
                .ok_or(record::Error::Corrupt)?,
        };
        for entry in payload
            .get("drafts")
            .and_then(Value::as_array)
            .ok_or(record::Error::Corrupt)?
        {
            let id = number(entry, "id")
                .and_then(|id| u32::try_from(id).ok())
                .ok_or(record::Error::Corrupt)?;
            if shelf.entries.iter().any(|known| known.id == id) {
                return Err(record::Error::Corrupt);
            }
            shelf.entries.push(Entry {
                id,
                title: entry
                    .get("title")
                    .and_then(Value::as_str)
                    .ok_or(record::Error::Corrupt)?
                    .to_owned(),
                // Absent from a list saved before drafts could be renamed,
                // which a release from then reads past.
                name: entry.get("name").and_then(Value::as_str).map(str::to_owned),
                words: number(entry, "words")
                    .and_then(|words| usize::try_from(words).ok())
                    .ok_or(record::Error::Corrupt)?,
                updated: number(entry, "updated").ok_or(record::Error::Corrupt)?,
                pieces: if entry.get("pieces").is_some() {
                    number(entry, "pieces")
                        .and_then(|n| usize::try_from(n).ok())
                        .ok_or(record::Error::Corrupt)?
                } else {
                    0
                },
            });
            shelf.next = shelf.next.max(id.saturating_add(1));
        }
        Ok(shelf)
    }

    /// The list as it is saved.
    ///
    /// # Errors
    /// An oversized list must leave the last saved record intact.
    pub fn encode(&self) -> Result<Vec<u8>, record::Error> {
        let drafts = self
            .entries
            .iter()
            .map(|entry| {
                let mut record = ObjectBuilder::new()
                    .set("id", entry.id.to_string())
                    .set("title", entry.title.as_str())
                    .set("words", entry.words.to_string())
                    .set("updated", entry.updated.to_string());
                if entry.pieces > 0 {
                    record = record.set("pieces", entry.pieces.to_string());
                }
                if let Some(name) = &entry.name {
                    record = record.set("name", name.as_str());
                }
                record.build()
            })
            .collect::<Vec<_>>();
        schema().encode(
            &ObjectBuilder::new()
                .set("next", self.next.to_string())
                .set("drafts", Value::Array(drafts))
                .build(),
        )
    }

    /// Every draft, the one written in most recently first.
    #[must_use]
    pub fn newest_first(&self) -> Vec<&Entry> {
        let mut entries = self.entries.iter().collect::<Vec<_>>();
        entries.sort_by(|a, b| b.updated.cmp(&a.updated).then(b.id.cmp(&a.id)));
        entries
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    #[must_use]
    pub fn get(&self, id: u32) -> Option<&Entry> {
        self.entries.iter().find(|entry| entry.id == id)
    }

    /// Reject missing tails as well as gaps. A damaged draft must never
    /// be opened for writing as a shorter, apparently healthy draft.
    #[must_use]
    pub fn complete(&self, id: u32, count: usize) -> bool {
        self.get(id)
            .is_some_and(|entry| count >= entry.pieces && (entry.words == 0 || count > 0))
    }

    pub fn note_pieces(&mut self, id: u32, pieces: usize) -> bool {
        let Some(entry) = self.entries.iter_mut().find(|entry| entry.id == id) else {
            return false;
        };
        let changed = entry.pieces != pieces;
        entry.pieces = pieces;
        changed
    }

    pub fn reserve(&mut self, id: u32) {
        self.next = self.next.max(id.saturating_add(1));
    }

    #[must_use]
    pub fn can_add(&self) -> bool {
        self.next < u32::MAX && self.entries.len() < MAX_PIECES
    }

    /// Makes room in the list for a new, empty draft and returns its number.
    pub fn add(&mut self, now: u64) -> u32 {
        let id = self.next;
        self.next = self.next.saturating_add(1);
        self.entries.push(Entry {
            id,
            title: "Untitled".to_owned(),
            name: None,
            words: 0,
            updated: now,
            pieces: 0,
        });
        id
    }

    /// Records what a draft is now called and how long it is. Returns
    /// whether anything the list shows changed.
    pub fn describe(&mut self, id: u32, title: String, words: usize, now: u64) -> bool {
        let Some(entry) = self.entries.iter_mut().find(|entry| entry.id == id) else {
            return false;
        };
        let changed = entry.title != title || entry.words != words;
        if changed {
            entry.title = title;
            entry.words = words;
            entry.updated = now;
        }
        changed
    }

    /// Gives a draft a name of the writer's, or takes it away so the draft
    /// goes by its first line again. Returns whether the name changed.
    pub fn rename(&mut self, id: u32, name: Option<String>) -> bool {
        let Some(entry) = self.entries.iter_mut().find(|entry| entry.id == id) else {
            return false;
        };
        let changed = entry.name != name;
        entry.name = name;
        changed
    }

    pub fn remove(&mut self, id: u32) {
        self.entries.retain(|entry| entry.id != id);
    }

    /// Brings the list into line with the keys actually in the store.
    ///
    /// A draft whose pieces are there and whose entry is not is listed
    /// again, unnamed until it is opened. An entry with no pieces is left
    /// alone: it is a draft with nothing written in it yet. Returns whether
    /// the list changed.
    pub fn reconcile(&mut self, keys: &[String]) -> bool {
        let mut changed = false;
        for id in keys
            .iter()
            .filter_map(|key| piece_of(key))
            .map(|(id, _)| id)
        {
            self.next = self.next.max(id.saturating_add(1));
            if self.get(id).is_none() {
                self.entries.push(Entry {
                    id,
                    title: "Untitled".to_owned(),
                    name: None,
                    words: 0,
                    updated: 0,
                    pieces: 0,
                });
                changed = true;
            }
        }
        changed
    }
}

/// The key one piece of one draft is kept under.
#[must_use]
pub fn piece_key(id: u32, piece: usize) -> String {
    format!("d{id}.{piece}")
}

/// The draft and the piece a key holds, if it holds one.
#[must_use]
pub fn piece_of(key: &str) -> Option<(u32, usize)> {
    let (id, piece) = key.strip_prefix('d')?.split_once('.')?;
    let plain = |text: &str| !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
    if !plain(id) || !plain(piece) {
        return None;
    }
    Some((id.parse().ok()?, piece.parse().ok()?))
}

/// How many pieces `id` runs to, going by the last piece of it in the store.
///
/// Not how many are there. A draft whose second piece has gone missing and
/// whose third has not is still three pieces long, and counting up to the
/// gap would open its first piece as though it were the whole draft, ready
/// to be written on over what survives after it. Asked for by its true
/// length, the missing piece comes back as missing and the draft is left
/// alone.
#[must_use]
pub fn pieces_of(id: u32, keys: &[String]) -> usize {
    keys.iter()
        .filter_map(|key| piece_of(key))
        .filter(|(draft, _)| *draft == id)
        .map(|(_, piece)| piece.saturating_add(1))
        .max()
        .unwrap_or(0)
}

/// Stored separately so that even a reader with the old app still sees
/// every chapter as an ordinary draft.
pub const BOOKS_KEY: &str = "books";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Book {
    pub title: String,
    /// Stable draft numbers in manuscript order, independent of edit time.
    pub chapters: Vec<u32>,
}

impl Book {
    #[must_use]
    pub fn chapter_title(&self, index: usize, entry: &Entry) -> String {
        let number = index + 1;
        entry.name.as_ref().map_or_else(
            || format!("Chapter {number}"),
            |name| format!("{number}. {name}"),
        )
    }
}

#[derive(Default, Debug, Clone, PartialEq, Eq)]
pub struct Books(pub Vec<Book>);

impl Books {
    fn schema() -> Schema {
        Schema::new("draft.books", 1, record::MAX_RECORD_BYTES).expect("fixed books schema")
    }

    /// # Errors
    /// Refuse unknown versions, ambiguous membership and malformed records.
    pub fn restore(bytes: Option<&[u8]>) -> Result<Self, record::Error> {
        let Some(record) =
            Self::schema().restore(bytes, |_, _| Err(record::Error::MigrationUnavailable))?
        else {
            return Ok(Self::default());
        };
        let mut used = std::collections::BTreeSet::new();
        let mut books = Self::default();
        for value in record.payload.as_array().ok_or(record::Error::Corrupt)? {
            let title = value
                .get("title")
                .and_then(Value::as_str)
                .filter(|t| !t.trim().is_empty() && t.len() <= 512)
                .ok_or(record::Error::Corrupt)?;
            let mut chapters = Vec::new();
            for id in value
                .get("chapters")
                .and_then(Value::as_array)
                .ok_or(record::Error::Corrupt)?
            {
                let n = id
                    .as_str()
                    .and_then(|v| v.parse::<u32>().ok())
                    .ok_or(record::Error::Corrupt)?;
                if !used.insert(n) {
                    return Err(record::Error::Corrupt);
                }
                chapters.push(n);
            }
            if chapters.is_empty() {
                return Err(record::Error::Corrupt);
            }
            books.0.push(Book {
                title: title.to_owned(),
                chapters,
            });
        }
        Ok(books)
    }

    /// # Errors
    /// A full record must never become a successful empty save.
    pub fn encode(&self) -> Result<Vec<u8>, record::Error> {
        Self::schema().encode(&Value::Array(
            self.0
                .iter()
                .map(|book| {
                    ObjectBuilder::new()
                        .set("title", book.title.as_str())
                        .set(
                            "chapters",
                            Value::Array(
                                book.chapters
                                    .iter()
                                    .map(|n| Value::from(n.to_string()))
                                    .collect(),
                            ),
                        )
                        .build()
                })
                .collect(),
        ))
    }

    #[must_use]
    pub fn containing(&self, id: u32) -> Option<usize> {
        self.0.iter().position(|book| book.chapters.contains(&id))
    }

    /// A crash between writing the two indices or deleting a chapter on
    /// an older release can leave stale references. Never recycle their IDs.
    pub fn reconcile(&mut self, drafts: &mut Shelf) {
        for book in &mut self.0 {
            book.chapters.retain(|&id| {
                drafts.reserve(id);
                drafts.get(id).is_some()
            });
        }
        self.0.retain(|b| !b.chapters.is_empty());
    }
}
