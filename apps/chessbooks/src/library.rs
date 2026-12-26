//! What the owner has sent, and where they are in it.
//!
//! One record holds everything, because it stays small: a line for each file,
//! never one for each game. Fields that an older or a newer version does not
//! know are passed over, so changing the record cannot cost anybody their
//! files.

use kobo_json::{ObjectBuilder, Value};

/// More files than anybody sends. The record has to fit in one saved value.
pub const MAX_FILES: usize = 200;
const LONGEST_NAME: usize = 120;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct File {
    /// Never used for another file, so a remembered place cannot come to point
    /// at the wrong one.
    pub id: u32,
    pub title: String,
    pub games: u32,
    /// The digest of the file as it was sent, to know it when it is sent
    /// again.
    pub digest: String,
}

/// The shelf name of a file of games.
pub fn games_name(id: u32) -> String {
    format!("games-{id}.pgn")
}

/// The shelf name of the list of what is in it.
pub fn list_name(id: u32) -> String {
    format!("games-{id}.list")
}

/// Which of the two kinds of thing to read a game comes from.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Source {
    Book(String),
    File(u32),
}

impl Source {
    fn key(&self) -> String {
        match self {
            Self::Book(key) => key.clone(),
            Self::File(id) => format!("file-{id}"),
        }
    }

    fn from_key(key: &str) -> Option<Self> {
        if let Some(id) = key.strip_prefix("file-") {
            return id.parse().ok().map(Self::File);
        }
        key.starts_with("book-").then(|| Self::Book(key.to_owned()))
    }
}

/// How far a round of guessing the moves has got.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Tally {
    pub black: bool,
    /// Moves asked for so far, and how many were found at the first try.
    pub asked: u32,
    pub first: u32,
    /// Wrong tries at the move being asked for.
    pub tries: u32,
}

/// Where the owner is in one book or file.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Place {
    pub source: Source,
    pub game: u32,
    pub node: u32,
    /// The page of the notes at that move.
    pub page: u32,
    /// The name of the game and of the place in it, for the row that leads
    /// back there before the game has been read.
    pub name: String,
    pub guessing: Option<Tally>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Library {
    next: u32,
    pub files: Vec<File>,
    /// One for each book and file that has been opened, the last one used
    /// first.
    pub places: Vec<Place>,
    /// The game on the board when the application was left.
    pub open: bool,
    /// Whether the board is seen from Black's side.
    pub turned: bool,
}

/// A name without the control characters and doubled spaces a file name can
/// have.
pub fn tidy(name: &str) -> String {
    let spaced = name
        .chars()
        .map(|letter| if letter.is_control() { ' ' } else { letter })
        .collect::<String>();
    let joined = spaced.split_whitespace().collect::<Vec<_>>().join(" ");
    joined.chars().take(LONGEST_NAME).collect()
}

impl Library {
    /// A number for a file that is about to be written.
    pub fn new_id(&mut self) -> u32 {
        self.next = self.next.saturating_add(1);
        self.next
    }

    pub fn file(&self, id: u32) -> Option<&File> {
        self.files.iter().find(|file| file.id == id)
    }

    pub fn has(&self, digest: &str) -> bool {
        self.files.iter().any(|file| file.digest == digest)
    }

    pub fn add(&mut self, file: File) {
        self.files.insert(0, file);
    }

    pub fn remove(&mut self, id: u32) {
        self.files.retain(|file| file.id != id);
        self.places.retain(|place| place.source != Source::File(id));
    }

    pub fn place(&self, source: &Source) -> Option<&Place> {
        self.places.iter().find(|place| place.source == *source)
    }

    /// Remembers where the owner is, as the last place they were.
    pub fn remember(&mut self, place: Place) {
        self.places.retain(|known| known.source != place.source);
        self.places.insert(0, place);
    }

    /// The last place, if what it is in is still here.
    pub fn last(&self) -> Option<&Place> {
        self.places.first().filter(|place| match &place.source {
            Source::Book(key) => crate::books::Book::named(key).is_some(),
            Source::File(id) => self.file(*id).is_some(),
        })
    }

    /// Whether a shelf file belongs to nothing in the library, such as one
    /// half written when the battery ran out.
    pub fn is_stray(&self, name: &str) -> bool {
        name.strip_prefix("games-")
            .and_then(|rest| rest.split('.').next())
            .and_then(|id| id.parse::<u32>().ok())
            .is_some_and(|id| self.file(id).is_none())
    }

    pub fn encode(&self) -> Vec<u8> {
        let files = self
            .files
            .iter()
            .map(|file| {
                ObjectBuilder::new()
                    .set("id", file.id)
                    .set("title", file.title.as_str())
                    .set("games", file.games)
                    .set("digest", file.digest.as_str())
                    .build()
            })
            .collect::<Vec<Value>>();
        let places = self
            .places
            .iter()
            .map(|place| {
                let mut entry = ObjectBuilder::new()
                    .set("in", place.source.key())
                    .set("game", place.game)
                    .set("move", place.node)
                    .set("page", place.page)
                    .set("name", place.name.as_str());
                if let Some(tally) = place.guessing {
                    entry = entry
                        .set("guessing", if tally.black { "black" } else { "white" })
                        .set("asked", tally.asked)
                        .set("first", tally.first)
                        .set("tries", tally.tries);
                }
                entry.build()
            })
            .collect::<Vec<Value>>();
        ObjectBuilder::new()
            .set("version", 1_u32)
            .set("next", self.next)
            .set("files", files)
            .set("places", places)
            .set("open", self.open)
            .set("turned", self.turned)
            .build()
            .to_json()
            .into_bytes()
    }

    /// Reads the record back. `None` means it is damaged, which is not the
    /// same as there being none.
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let root = kobo_json::parse(std::str::from_utf8(bytes).ok()?).ok()?;
        root.get("version")?;
        let list = |name: &str| root.get(name).and_then(Value::as_array).unwrap_or_default();
        let flag = |name: &str| root.get(name).and_then(Value::as_bool).unwrap_or(false);
        let files = list("files")
            .iter()
            .filter_map(|entry| {
                Some(File {
                    id: number(entry, "id")?,
                    title: tidy(words(entry, "title")),
                    games: number(entry, "games").unwrap_or(0),
                    digest: words(entry, "digest").to_owned(),
                })
            })
            .take(MAX_FILES)
            .collect::<Vec<_>>();
        let places = list("places")
            .iter()
            .filter_map(|entry| {
                let guessing = match words(entry, "guessing") {
                    side @ ("white" | "black") => Some(Tally {
                        black: side == "black",
                        asked: number(entry, "asked").unwrap_or(0),
                        first: number(entry, "first").unwrap_or(0),
                        tries: number(entry, "tries").unwrap_or(0),
                    }),
                    _ => None,
                };
                Some(Place {
                    source: Source::from_key(words(entry, "in"))?,
                    game: number(entry, "game")?,
                    node: number(entry, "move").unwrap_or(0),
                    page: number(entry, "page").unwrap_or(0),
                    name: tidy(words(entry, "name")),
                    guessing,
                })
            })
            .collect();
        // A number must never be given twice, whatever the record says.
        let highest = files.iter().map(|file| file.id).max().unwrap_or(0);
        Some(Self {
            next: number(&root, "next").unwrap_or(0).max(highest),
            files,
            places,
            open: flag("open"),
            turned: flag("turned"),
        })
    }
}

fn number(entry: &Value, name: &str) -> Option<u32> {
    entry
        .get(name)
        .and_then(Value::as_i64)
        .and_then(|number| u32::try_from(number).ok())
}

fn words<'a>(entry: &'a Value, name: &str) -> &'a str {
    entry.get(name).and_then(Value::as_str).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn library() -> Library {
        let mut library = Library::default();
        let id = library.new_id();
        library.add(File {
            id,
            title: "Hastings 1895".to_owned(),
            games: 230,
            digest: "ab".repeat(32),
        });
        library.remember(Place {
            source: Source::File(id),
            game: 12,
            node: 40,
            page: 1,
            name: "Pillsbury \u{2013} Tarrasch".to_owned(),
            guessing: Some(Tally {
                black: true,
                asked: 9,
                first: 4,
                tries: 1,
            }),
        });
        library.open = true;
        library
    }

    #[test]
    fn the_library_comes_back_as_it_was_saved() {
        let library = library();
        assert_eq!(Library::decode(&library.encode()), Some(library));
    }

    #[test]
    fn a_record_from_a_version_that_kept_less_is_read_for_what_it_has() {
        let old = br#"{"version":1,"files":[{"id":7,"title":"Old file"}],"places":[{"in":"book-fundamentals","game":3},{"in":"somewhere else","game":1}]}"#;
        let mut library = Library::decode(old).expect("an older record");
        assert_eq!(library.files[0].title, "Old file");
        assert_eq!(library.places.len(), 1);
        assert_eq!(library.places[0].node, 0);
        assert!(!library.open && !library.turned);
        assert_eq!(library.new_id(), 8);
    }

    #[test]
    fn a_record_from_a_newer_version_keeps_what_this_one_knows() {
        let newer = br#"{"version":9,"next":4,"files":[{"id":4,"title":"A","games":2,"digest":"d","shape":"round"}],"mood":"fine"}"#;
        let library = Library::decode(newer).expect("a newer record");
        assert_eq!(library.files.len(), 1);
    }

    #[test]
    fn damage_is_told_apart_from_an_empty_library() {
        assert_eq!(Library::decode(b"not json"), None);
        assert_eq!(Library::decode(b"{}"), None);
        assert_eq!(
            Library::decode(b"{\"version\":1}"),
            Some(Library::default())
        );
    }

    #[test]
    fn removing_a_file_forgets_the_place_in_it() {
        let mut library = library();
        assert!(library.last().is_some());
        library.remove(1);
        assert!(library.places.is_empty() && library.last().is_none());
    }

    #[test]
    fn the_last_place_used_comes_first_and_is_kept_once() {
        let mut library = library();
        let book = Place {
            source: Source::Book("book-fundamentals".to_owned()),
            game: 0,
            node: 0,
            page: 0,
            name: String::new(),
            guessing: None,
        };
        library.remember(book.clone());
        library.remember(book.clone());
        assert_eq!(library.places.len(), 2);
        assert_eq!(library.last(), Some(&book));
    }

    #[test]
    fn only_files_nothing_points_at_are_strays() {
        let library = library();
        assert!(!library.is_stray("games-1.pgn"));
        assert!(!library.is_stray("games-1.list"));
        assert!(library.is_stray("games-2.pgn"));
        assert!(!library.is_stray("inbox.v1"));
        assert!(!library.is_stray("sent-0123.pgn"));
    }
}
