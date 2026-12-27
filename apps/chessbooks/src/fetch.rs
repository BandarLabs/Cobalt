//! Reading a file of games from the shelf: a page of its list, one game, or
//! the whole list a piece at a time to look for something.
//!
//! Only one of these is ever wanted at once. An answer to a question that has
//! been dropped since is told by where it starts and is passed over.

use crate::index::{Entry, RECORD};
use crate::library::{games_name, list_name, Tally};
use crate::lists::{Search, MAX_HITS};
use kobo_sdk::{Context, StoreResult, MAX_SHELF_CHUNK};

/// The longest game that is read. Books of analysis kept as one game are much
/// shorter than this, and all of it is in memory while it is open.
const MAX_GAME: u32 = 1024 * 1024;
/// How many games of the list are gone through between two taps.
const SLICE: u32 = 512;

/// The game being opened and the place in it to open at.
#[derive(Clone, Debug, Default)]
pub struct Opening {
    pub index: u32,
    pub node: usize,
    pub page: usize,
    pub guessing: Option<Tally>,
    pub entry: Entry,
    pub following: Option<Entry>,
    pub bytes: Vec<u8>,
    /// Whether the game is longer than what is read of it.
    pub cut: bool,
}

#[derive(Debug)]
pub enum Wanted {
    Page { first: u32 },
    Entry(Box<Opening>),
    Game(Box<Opening>),
    Search(Search),
}

#[derive(Debug)]
pub struct Fetch {
    id: u32,
    name: String,
    offset: u32,
    length: u32,
    wanted: Wanted,
}

/// What has come of an answer.
#[derive(Debug)]
pub enum Fetched {
    /// More has been asked for, or the answer was to an older question.
    Waiting(Fetch),
    Page {
        first: u32,
        rows: Vec<Entry>,
    },
    Game(Box<Opening>),
    Search(Search),
    /// The shelf does not have what it should, while this was wanted.
    Failed(Wanted),
}

fn records(count: u32) -> u32 {
    count.saturating_mul(u32::try_from(RECORD).unwrap_or(u32::MAX))
}

fn entries(bytes: &[u8]) -> Vec<Entry> {
    bytes.chunks(RECORD).filter_map(Entry::decode).collect()
}

fn piece() -> u32 {
    u32::try_from(MAX_SHELF_CHUNK).unwrap_or(u32::MAX)
}

impl Fetch {
    fn new(context: &mut Context, id: u32, first: u32, count: u32, wanted: Wanted) -> Self {
        let mut fetch = Self {
            id,
            name: String::new(),
            offset: 0,
            length: 0,
            wanted,
        };
        fetch.ask(context, list_name(id), records(first), records(count));
        fetch
    }

    pub fn page(context: &mut Context, id: u32, first: u32, count: u32) -> Self {
        Self::new(context, id, first, count, Wanted::Page { first })
    }

    /// The game and the one after it are read from the list together, because
    /// the end of a game names what follows.
    pub fn game(context: &mut Context, id: u32, opening: Opening) -> Self {
        let first = opening.index;
        Self::new(context, id, first, 2, Wanted::Entry(Box::new(opening)))
    }

    pub fn search(context: &mut Context, id: u32, words: String) -> Self {
        let search = Search {
            words,
            ..Search::default()
        };
        Self::new(context, id, 0, SLICE, Wanted::Search(search))
    }

    pub fn is_for(&self, name: &str) -> bool {
        self.name == name
    }

    pub fn is_game(&self) -> bool {
        matches!(self.wanted, Wanted::Entry(_) | Wanted::Game(_))
    }

    fn ask(&mut self, context: &mut Context, name: String, offset: u32, length: u32) {
        context.shelf().read(name.clone(), offset, length);
        self.name = name;
        self.offset = offset;
        self.length = length;
    }

    pub fn answered(mut self, context: &mut Context, result: StoreResult) -> Fetched {
        let StoreResult::ShelfRead {
            offset,
            bytes,
            size,
            ..
        } = result
        else {
            return Fetched::Failed(self.wanted);
        };
        let expected = size.saturating_sub(self.offset).min(self.length);
        if offset != self.offset || u32::try_from(bytes.len()) != Ok(expected) {
            return Fetched::Waiting(self);
        }
        match self.wanted {
            Wanted::Page { first } => {
                let rows = entries(&bytes);
                if rows.is_empty() {
                    return Fetched::Failed(Wanted::Page { first });
                }
                Fetched::Page { first, rows }
            }
            Wanted::Entry(mut opening) => {
                let mut found = entries(&bytes).into_iter();
                let Some(entry) = found.next().filter(|entry| entry.length > 0) else {
                    return Fetched::Failed(Wanted::Entry(opening));
                };
                opening.following = found.next();
                opening.cut = entry.length > MAX_GAME;
                let start = entry.offset;
                let length = entry.length.min(MAX_GAME).min(piece());
                opening.entry = entry;
                self.wanted = Wanted::Game(opening);
                let name = games_name(self.id);
                self.ask(context, name, start, length);
                Fetched::Waiting(self)
            }
            Wanted::Game(mut opening) => {
                if bytes.is_empty() {
                    return Fetched::Failed(Wanted::Game(opening));
                }
                opening.bytes.extend_from_slice(&bytes);
                let read = u32::try_from(opening.bytes.len()).unwrap_or(u32::MAX);
                let left = opening.entry.length.min(MAX_GAME).saturating_sub(read);
                if left == 0 {
                    return Fetched::Game(opening);
                }
                let start = opening.entry.offset.saturating_add(read);
                self.wanted = Wanted::Game(opening);
                let name = games_name(self.id);
                self.ask(context, name, start, left.min(piece()));
                Fetched::Waiting(self)
            }
            Wanted::Search(mut search) => {
                for entry in entries(&bytes) {
                    if search.hits.len() < MAX_HITS && entry.mentions(&search.words) {
                        search.hits.push((search.seen, entry));
                    }
                    search.seen = search.seen.saturating_add(1);
                }
                let end = self.offset.saturating_add(expected);
                if end >= size || search.hits.len() >= MAX_HITS {
                    return Fetched::Search(search);
                }
                self.wanted = Wanted::Search(search);
                let name = list_name(self.id);
                self.ask(context, name, end, records(SLICE));
                Fetched::Waiting(self)
            }
        }
    }
}
