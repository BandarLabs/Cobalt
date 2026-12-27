//! The scores, songs and setlists on this reader, and how each was left.
//!
//! Scores are listed by the manifest their computer writes. Songs are listed
//! in a record of this application's own. The third record holds the setlists
//! and the place in every piece. It is the one Music Stand has always kept,
//! so its first lines are still written the way they were before there were
//! any songs, and a record from then is read as it is.

use crate::shelf::Score;
use kobo_sdk::TextScale;
use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::fmt::Write as _;

/// The song that comes with the application, which is not on the shelf.
pub const SAMPLE: u32 = 0;
pub const SAMPLE_TEXT: &str = include_str!("sample.cho");
/// A shelf holds four thousand files. This leaves room for the pages of the
/// scores and for sent files still waiting to be taken in.
pub const MAX_SONGS: usize = 2_000;
pub const MAX_SETLISTS: usize = 200;
pub const MAX_ENTRIES: usize = 200;
const LONGEST_NAME: usize = 120;
const SONG: &str = "song-";
const WANTED: &str = "wanted:";

/// One piece of music, as a page picture or as words and chords.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Piece {
    Score(String),
    Song(u32),
}

impl Piece {
    /// The name a piece goes by in a record and in the action of a tap.
    /// Scores were named by their computer long before there were songs, and
    /// every one of those names begins with `score-`.
    pub fn key(&self) -> String {
        match self {
            Self::Score(id) => id.clone(),
            Self::Song(id) => format!("{SONG}{id}"),
        }
    }

    fn read(key: &str) -> Self {
        key.strip_prefix(SONG)
            .and_then(|id| id.parse().ok())
            .map_or_else(|| Self::Score(key.to_owned()), Self::Song)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Entry {
    /// Never given to another song, so a place or a setlist cannot come to
    /// point at the wrong one.
    pub id: u32,
    /// Which shelf file holds the words. A song sent again is written beside
    /// the old copy first, so this changes while the id does not.
    pub file: u32,
    pub title: String,
    pub artist: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Item {
    Piece(Piece),
    /// A title from a sent setlist that nothing here has yet.
    Wanted(String),
}

impl Item {
    /// A setlist is one line with commas between its entries, so a comma in
    /// a title that is waiting has to be written as something else.
    fn write(&self) -> String {
        match self {
            Self::Piece(piece) => piece.key(),
            Self::Wanted(title) => {
                format!("{WANTED}{}", title.replace('%', "%25").replace(',', "%2C"))
            }
        }
    }

    fn read(text: &str) -> Self {
        text.strip_prefix(WANTED).map_or_else(
            || Self::Piece(Piece::read(text)),
            |title| Self::Wanted(title.replace("%2C", ",").replace("%25", "%")),
        )
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Setlist {
    pub name: String,
    pub items: Vec<Item>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Library {
    next: u32,
    pub songs: Vec<Entry>,
    pub scores: Vec<Score>,
    /// The scores that come with the application.
    included: Vec<Score>,
    pub setlists: Vec<Setlist>,
}

impl Default for Library {
    fn default() -> Self {
        Self {
            next: SAMPLE + 1,
            songs: vec![sample_entry()],
            scores: Vec::new(),
            included: crate::included::scores(),
            setlists: Vec::new(),
        }
    }
}

fn sample_entry() -> Entry {
    let song = crate::song::Song::read(SAMPLE_TEXT);
    Entry {
        id: SAMPLE,
        file: SAMPLE,
        title: song.title,
        artist: song.artist,
    }
}

/// The shelf name of a song file.
pub fn file_name(file: u32) -> String {
    format!("{SONG}{file}.cho")
}

/// Makes a name safe for a record of tabs and lines, and for a row.
pub fn tidy(name: &str) -> String {
    let spaced: String = name
        .chars()
        .map(|letter| if letter.is_control() { ' ' } else { letter })
        .collect();
    let joined = spaced.split_whitespace().collect::<Vec<_>>().join(" ");
    joined.chars().take(LONGEST_NAME).collect()
}

/// The letters and digits of a name in small letters, which is what two
/// people typing the same title agree on.
fn folded(name: &str) -> String {
    name.chars()
        .filter(|letter| letter.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// Puts titles in the order a shelf of music is in: letter case does not
/// count, and a number is read as one, so that the second suite stands
/// before the tenth.
fn by_title(one: &str, other: &str) -> Ordering {
    let (mut one, mut other) = (one.chars().peekable(), other.chars().peekable());
    let number = |letters: &mut std::iter::Peekable<std::str::Chars<'_>>| {
        let mut value: u64 = 0;
        while let Some(digit) = letters.peek().and_then(|letter| letter.to_digit(10)) {
            value = value.saturating_mul(10).saturating_add(u64::from(digit));
            letters.next();
        }
        value
    };
    loop {
        let order = match (one.peek().copied(), other.peek().copied()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(a), Some(b)) if a.is_ascii_digit() && b.is_ascii_digit() => {
                number(&mut one).cmp(&number(&mut other))
            }
            (Some(a), Some(b)) => {
                one.next();
                other.next();
                a.to_lowercase().cmp(b.to_lowercase())
            }
        };
        if order.is_ne() {
            return order;
        }
    }
}

impl Library {
    pub fn song(&self, id: u32) -> Option<&Entry> {
        self.songs.iter().find(|song| song.id == id)
    }

    pub fn score(&self, id: &str) -> Option<&Score> {
        self.scores
            .iter()
            .chain(&self.included)
            .find(|score| score.id == id)
    }

    /// The title of a piece, while it is on this reader.
    pub fn title(&self, piece: &Piece) -> Option<&str> {
        match piece {
            Piece::Score(id) => self.score(id).map(|score| score.title.as_str()),
            Piece::Song(id) => self.song(*id).map(|song| song.title.as_str()),
        }
    }

    pub fn has(&self, piece: &Piece) -> bool {
        self.title(piece).is_some()
    }

    /// Whether anything here was sent by the owner.
    pub fn has_own(&self) -> bool {
        !self.scores.is_empty() || self.songs.iter().any(|song| song.id != SAMPLE)
    }

    /// Everything there is to play, by title. The music that comes with the
    /// application steps aside for the owner's own.
    pub fn pieces(&self) -> Vec<Piece> {
        let own = self.has_own();
        let songs = self
            .songs
            .iter()
            .filter(|song| song.id != SAMPLE || !own)
            .map(|song| (song.title.as_str(), Piece::Song(song.id)));
        let included: &[Score] = if own { &[] } else { &self.included };
        let mut pieces: Vec<(&str, Piece)> = self
            .scores
            .iter()
            .chain(included)
            .map(|score| (score.title.as_str(), Piece::Score(score.id.clone())))
            .chain(songs)
            .collect();
        pieces.sort_by(|one, other| by_title(one.0, other.0));
        pieces.into_iter().map(|(_, piece)| piece).collect()
    }

    fn number(&mut self) -> u32 {
        let number = self.next;
        self.next = self.next.saturating_add(1);
        number
    }

    /// A number for a shelf file that is about to be written.
    pub fn new_file(&mut self) -> u32 {
        self.number()
    }

    /// Lists a song whose words are safely in `file`. A song with the same
    /// title and artist is a newer copy of the one already here: it keeps its
    /// place, its key and its setlists. Returns the file the old copy was in.
    pub fn put(&mut self, title: &str, artist: &str, file: u32) -> Option<u32> {
        let (title, artist) = (tidy(title), tidy(artist));
        let (name, by) = (folded(&title), folded(&artist));
        let known = self.songs.iter_mut().find(|song| {
            song.id != SAMPLE && folded(&song.title) == name && folded(&song.artist) == by
        });
        if let Some(song) = known {
            let old = std::mem::replace(&mut song.file, file);
            song.title = title;
            song.artist = artist;
            return Some(old);
        }
        let id = self.number();
        self.songs.push(Entry {
            id,
            file,
            title,
            artist,
        });
        self.find_wanted();
        None
    }

    /// The piece a line of a setlist names, by title or by title and artist.
    /// The music that comes with the application is asked last.
    fn named(&self, line: &str) -> Option<Piece> {
        let wanted = folded(line);
        if wanted.is_empty() {
            return None;
        }
        let song = |song: &&Entry| {
            folded(&song.title) == wanted
                || (!song.artist.is_empty()
                    && folded(&format!("{} {}", song.title, song.artist)) == wanted)
        };
        self.songs
            .iter()
            .filter(|song| song.id != SAMPLE)
            .find(song)
            .map(|song| Piece::Song(song.id))
            .or_else(|| {
                self.scores
                    .iter()
                    .find(|score| folded(&score.title) == wanted)
                    .map(|score| Piece::Score(score.id.clone()))
            })
            .or_else(|| {
                self.songs
                    .iter()
                    .find(song)
                    .map(|song| Piece::Song(song.id))
            })
            .or_else(|| {
                self.included
                    .iter()
                    .find(|score| folded(&score.title) == wanted)
                    .map(|score| Piece::Score(score.id.clone()))
            })
    }

    /// Fills in setlist lines that were waiting for a piece to arrive. Says
    /// whether there were any.
    pub fn find_wanted(&mut self) -> bool {
        let mut found = false;
        let mut lists = std::mem::take(&mut self.setlists);
        for item in lists.iter_mut().flat_map(|list| list.items.iter_mut()) {
            if let Item::Wanted(title) = item {
                if let Some(piece) = self.named(title) {
                    *item = Item::Piece(piece);
                    found = true;
                }
            }
        }
        self.setlists = lists;
        found
    }

    /// Takes a song out of the library and out of every setlist. Returns the
    /// shelf file to delete.
    pub fn remove(&mut self, id: u32) -> Option<u32> {
        let at = self.songs.iter().position(|song| song.id == id)?;
        let song = self.songs.remove(at);
        let gone = Item::Piece(Piece::Song(id));
        for list in &mut self.setlists {
            list.items.retain(|item| *item != gone);
        }
        (id != SAMPLE).then_some(song.file)
    }

    /// The first name of the form `Setlist 3` that is not taken. One more
    /// number than there are setlists always holds one.
    pub fn free_name(&self) -> String {
        (1..=self.setlists.len() + 1)
            .map(|number| format!("Setlist {number}"))
            .find(|name| !self.setlists.iter().any(|list| list.name == *name))
            .unwrap_or_default()
    }

    /// Adds an empty setlist and returns its place among them.
    pub fn new_setlist(&mut self, name: &str) -> usize {
        let name = tidy(name);
        self.setlists.push(Setlist {
            name: if name.is_empty() {
                self.free_name()
            } else {
                name
            },
            items: Vec::new(),
        });
        self.setlists.len() - 1
    }

    /// Reads a sent setlist: one title on a line. A list with the same name
    /// is replaced, because sending it again is how it is corrected.
    pub fn read_setlist(&mut self, name: &str, text: &str) -> usize {
        let items: Vec<Item> = text
            .lines()
            .map(without_number)
            .map(tidy)
            .filter(|line| !line.is_empty() && !line.starts_with('#'))
            .take(MAX_ENTRIES)
            .map(|line| self.named(&line).map_or(Item::Wanted(line), Item::Piece))
            .collect();
        let count = items.len();
        if count == 0 {
            return 0;
        }
        let wanted = folded(&tidy(name));
        let at = self
            .setlists
            .iter()
            .position(|list| folded(&list.name) == wanted)
            .unwrap_or_else(|| self.new_setlist(name));
        self.setlists[at].items = items;
        count
    }

    /// The entries of a setlist that can be shown, with the place each has
    /// in the list. A score its computer has taken off the reader keeps its
    /// place, in case it is sent again, and is not shown meanwhile.
    pub fn shown<'a>(&'a self, list: &'a Setlist) -> impl Iterator<Item = (usize, &'a Item)> {
        list.items
            .iter()
            .enumerate()
            .filter(|(_, item)| match item {
                Item::Piece(piece) => self.has(piece),
                Item::Wanted(_) => true,
            })
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut text = format!("songs 1\nnext\t{}\n", self.next);
        for song in &self.songs {
            let _ = writeln!(
                text,
                "song\t{}\t{}\t{}\t{}",
                song.id, song.file, song.title, song.artist
            );
        }
        text.into_bytes()
    }

    /// Reads the list of songs back. Says whether it was one, so that the
    /// caller can tell the owner instead of starting over without a word.
    pub fn read_songs(&mut self, bytes: &[u8]) -> bool {
        let Some(rest) = std::str::from_utf8(bytes)
            .ok()
            .and_then(|text| text.strip_prefix("songs "))
        else {
            return false;
        };
        self.next = SAMPLE + 1;
        self.songs.clear();
        for line in rest.lines().skip(1) {
            let fields: Vec<&str> = line.split('\t').collect();
            // A field a later version adds at the end of a line is ignored
            // and never makes the line unreadable.
            match fields.as_slice() {
                ["next", next, ..] => self.next = next.parse().unwrap_or(self.next),
                ["song", id, file, title, artist, ..] => {
                    if let (Ok(id), Ok(file)) = (id.parse(), file.parse()) {
                        self.songs.push(Entry {
                            id,
                            file,
                            title: (*title).to_owned(),
                            artist: (*artist).to_owned(),
                        });
                    }
                }
                _ => {}
            }
        }
        // A number is never handed out twice, even when the line that counts
        // them was lost.
        let highest = self
            .songs
            .iter()
            .map(|song| song.id.max(song.file))
            .max()
            .unwrap_or(SAMPLE);
        self.next = self.next.max(highest.saturating_add(1));
        true
    }
}

/// Takes the number or the bullet off the front of a line of a list.
fn without_number(line: &str) -> &str {
    let line = line.trim();
    let digits = line.len() - line.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    let rest = &line[digits..];
    if digits > 0 {
        // `99 Bottles` is a title. `99. Bottles` is the ninety-ninth song.
        return rest.strip_prefix(['.', ')']).map_or(line, str::trim_start);
    }
    line.strip_prefix(['-', '*', '\u{2022}'])
        .filter(|rest| rest.starts_with(' '))
        .map_or(line, str::trim_start)
}

/// How the owner left one score.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ScoreLeft {
    pub page: u32,
    pub bottom_half: bool,
    pub zoomed: bool,
    pub marked: bool,
}

/// How the owner left one song.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct SongLeft {
    /// Semitones above the key in the file.
    pub transpose: i32,
    /// The fret of the capo, once the owner has chosen one.
    pub capo: Option<i32>,
    /// The size of the words, once the owner has chosen one.
    pub size: Option<TextScale>,
    /// The line of the song at the top of the page.
    pub line: usize,
    /// Whether that page is the last one. A song opened again after it was
    /// played through starts at the top.
    pub ended: bool,
    pub marked: bool,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Tab {
    #[default]
    Library,
    Setlists,
}

/// Where the owner was, in the lists and in every piece.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Place {
    pub tab: Tab,
    /// The setlist that is open, by its place among them.
    pub setlist: Option<usize>,
    /// The piece on the stand, and its place in the open setlist.
    pub open: Option<(Piece, Option<usize>)>,
    pub scores: BTreeMap<String, ScoreLeft>,
    pub songs: BTreeMap<u32, SongLeft>,
}

impl Place {
    pub fn score(&self, id: &str) -> ScoreLeft {
        self.scores.get(id).copied().unwrap_or_default()
    }

    pub fn score_mut(&mut self, id: &str) -> &mut ScoreLeft {
        self.scores.entry(id.to_owned()).or_default()
    }

    pub fn song(&self, id: u32) -> SongLeft {
        self.songs.get(&id).copied().unwrap_or_default()
    }

    pub fn song_mut(&mut self, id: u32) -> &mut SongLeft {
        self.songs.entry(id).or_default()
    }

    pub fn marked(&self, piece: &Piece) -> bool {
        match piece {
            Piece::Score(id) => self.score(id).marked,
            Piece::Song(id) => self.song(*id).marked,
        }
    }

    pub fn encode(&self, setlists: &[Setlist]) -> Vec<u8> {
        let mut text = String::from("v1\n");
        if self.tab == Tab::Setlists {
            text.push_str("tab\tsetlists\n");
        }
        if let Some(at) = self.setlist {
            let _ = writeln!(text, "list\t{at}");
        }
        if let Some((piece, position)) = &self.open {
            let position = position.map_or_else(String::new, |at| at.to_string());
            let _ = writeln!(text, "open\t{}\t{position}", piece.key());
        }
        for (id, left) in &self.scores {
            let _ = writeln!(
                text,
                "score\t{id}\t{}\t{}\t{}\t{}",
                left.page,
                u8::from(left.bottom_half),
                u8::from(left.zoomed),
                u8::from(left.marked)
            );
        }
        for (id, left) in &self.songs {
            if *left == SongLeft::default() {
                continue;
            }
            let capo = left.capo.map_or_else(String::new, |fret| fret.to_string());
            let size = left
                .size
                .map_or_else(String::new, |size| size.percent().to_string());
            let _ = writeln!(
                text,
                "song\t{id}\t{}\t{capo}\t{size}\t{}\t{}\t{}",
                left.transpose,
                left.line,
                u8::from(left.ended),
                u8::from(left.marked)
            );
        }
        for list in setlists {
            let items: Vec<String> = list.items.iter().map(Item::write).collect();
            let _ = writeln!(text, "setlist\t{}\t{}", list.name, items.join(","));
        }
        text.into_bytes()
    }

    /// Reads the record back, or `None` when it is not one.
    pub fn decode(bytes: &[u8]) -> Option<(Self, Vec<Setlist>)> {
        let text = std::str::from_utf8(bytes).ok()?;
        let mut lines = text.lines();
        if !lines.next().is_some_and(|first| first.starts_with('v')) {
            return None;
        }
        let mut place = Self::default();
        let mut setlists = Vec::new();
        for line in lines {
            let fields: Vec<&str> = line.split('\t').collect();
            match fields.as_slice() {
                ["tab", "setlists", ..] => place.tab = Tab::Setlists,
                ["list", at, ..] => place.setlist = at.parse().ok(),
                ["open", key, position, ..] => {
                    place.open = Some((Piece::read(key), position.parse().ok()));
                }
                ["score", id, page, bottom, zoomed, marked, ..] => {
                    place.scores.insert(
                        (*id).to_owned(),
                        ScoreLeft {
                            page: page.parse().unwrap_or(0),
                            bottom_half: *bottom == "1",
                            zoomed: *zoomed == "1",
                            marked: *marked == "1",
                        },
                    );
                }
                ["song", id, transpose, capo, size, line, ended, marked, ..] => {
                    if let Ok(id) = id.parse() {
                        let size: Option<i32> = size.parse().ok();
                        place.songs.insert(
                            id,
                            SongLeft {
                                transpose: transpose.parse().unwrap_or(0).clamp(-11, 11),
                                capo: capo.parse().ok().map(|fret: i32| fret.clamp(0, 11)),
                                size: TextScale::STEPS
                                    .into_iter()
                                    .find(|step| Some(step.percent()) == size),
                                line: line.parse().unwrap_or(0),
                                ended: *ended == "1",
                                marked: *marked == "1",
                            },
                        );
                    }
                }
                ["setlist", name, items, ..] => setlists.push(Setlist {
                    name: (*name).to_owned(),
                    items: items
                        .split(',')
                        .filter(|item| !item.is_empty())
                        .map(Item::read)
                        .collect(),
                }),
                _ => {}
            }
        }
        Some((place, setlists))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn score(id: &str, title: &str) -> Score {
        Score {
            id: id.to_owned(),
            title: title.to_owned(),
            pages: 3,
            pdf: false,
        }
    }

    /// Written by version 0.1.18, the last one without songs, for two scores
    /// and two setlists. Nothing in it may be read differently.
    const RELEASED: &[u8] = b"v1\nlast\tscore-5e1f\nscore\tscore-5e1f\t2\t1\t1\t0\nscore\tscore-9a00\t0\t0\t0\t1\nsetlist\tSetlist 1\tscore-9a00,score-5e1f,score-9a00\nsetlist\tSetlist 2\t\n";

    #[test]
    fn the_record_of_the_released_version_opens_with_every_place_mark_and_setlist() {
        let (place, setlists) = Place::decode(RELEASED).expect("a record");
        assert_eq!(
            place.score("score-5e1f"),
            ScoreLeft {
                page: 2,
                bottom_half: true,
                zoomed: true,
                marked: false,
            }
        );
        assert!(place.score("score-9a00").marked);
        assert_eq!(place.open, None, "that version always opened its library");
        let named = |id: &str| Item::Piece(Piece::Score(id.to_owned()));
        assert_eq!(setlists[0].name, "Setlist 1");
        assert_eq!(
            setlists[0].items,
            [
                named("score-9a00"),
                named("score-5e1f"),
                named("score-9a00")
            ]
        );
        assert!(setlists[1].items.is_empty());
        // Written again, the lines that version knows are the same lines.
        let again = String::from_utf8(place.encode(&setlists)).expect("text");
        for line in std::str::from_utf8(RELEASED).expect("text").lines() {
            assert!(
                line.starts_with("last") || again.lines().any(|other| other == line),
                "{line} is not in {again}"
            );
        }
    }

    #[test]
    fn a_song_sent_again_replaces_the_old_copy_and_keeps_its_place() {
        let mut library = Library::default();
        let first = library.new_file();
        assert_eq!(library.put("Old Song", "Anon", first), None);
        let id = library.songs.iter().find(|s| s.id != SAMPLE).unwrap().id;
        let second = library.new_file();
        assert_eq!(library.put("Old song", "ANON", second), Some(first));
        assert_eq!(library.songs.len(), 2);
        assert_eq!(library.song(id).unwrap().file, second);
        assert!(library.put("Old Song", "Someone else", 90).is_none());
    }

    #[test]
    fn a_setlist_names_scores_and_songs_and_finds_the_missing_ones_later() {
        let mut library = Library {
            scores: vec![score("score-a", "Prelude")],
            ..Library::default()
        };
        library.put("First", "", 10);
        let sent = "1. First\nprelude\n\n# break\n2) Second, too - Ann\n3. Gavotte\n";
        assert_eq!(library.read_setlist("Friday", sent), 4);
        let items = &library.setlists[0].items;
        assert!(matches!(items[0], Item::Piece(Piece::Song(_))));
        assert_eq!(items[1], Item::Piece(Piece::Score("score-a".to_owned())));
        assert_eq!(items[2], Item::Wanted("Second, too - Ann".to_owned()));
        library.put("Second Too", "Ann", 11);
        assert!(matches!(
            library.setlists[0].items[2],
            Item::Piece(Piece::Song(_))
        ));
        assert!(!library.find_wanted());
        library.scores.push(score("score-g", "Gavotte"));
        assert!(library.find_wanted());
        assert_eq!(
            library.setlists[0].items[3],
            Item::Piece(Piece::Score("score-g".to_owned()))
        );
        library.read_setlist("friday", "Second too\n");
        assert_eq!(library.setlists.len(), 1, "sent again, so replaced");
        assert_eq!(library.setlists[0].items.len(), 1);
    }

    #[test]
    fn numbers_and_bullets_are_dropped_and_titles_that_start_with_one_are_kept() {
        assert_eq!(without_number("12. Song"), "Song");
        assert_eq!(without_number("3) Song"), "Song");
        assert_eq!(without_number("- Song"), "Song");
        assert_eq!(without_number("99 Bottles"), "99 Bottles");
        assert_eq!(without_number("-Dash"), "-Dash");
    }

    #[test]
    fn scores_and_songs_stand_in_one_order_with_numbers_read_as_numbers() {
        let mut library = Library {
            scores: vec![
                score("score-a", "Suite No. 10"),
                score("score-b", "suite No. 2"),
            ],
            ..Library::default()
        };
        assert_eq!(library.pieces().len(), 2, "the sample steps aside");
        library.put("Suite for Guitar", "", 4);
        library.put("Early Train", "", 5);
        let titles: Vec<_> = library
            .pieces()
            .iter()
            .map(|piece| library.title(piece).unwrap().to_owned())
            .collect();
        assert_eq!(
            titles,
            [
                "Early Train",
                "Suite for Guitar",
                "suite No. 2",
                "Suite No. 10"
            ]
        );
        assert_eq!(by_title("007", "7"), Ordering::Equal);
        assert_eq!(by_title("7", "7a"), Ordering::Less);
        assert_eq!(
            Library::default().pieces(),
            [
                Piece::Song(SAMPLE),
                Piece::Score("score-included-minuet".to_owned()),
                Piece::Score("score-included-prelude".to_owned()),
            ]
        );
    }

    #[test]
    fn both_records_read_back_as_they_were_written() {
        let mut library = Library::default();
        let file = library.new_file();
        library.put("One\ttwo", "By\nme", file);
        library.read_setlist("List", "One two\nMissing, 100%2C sure");
        let mut back = Library::default();
        assert!(back.read_songs(&library.encode()));
        assert_eq!(back.songs, library.songs);
        assert_eq!(back.next, library.next);
        let mut place = Place {
            tab: Tab::Setlists,
            setlist: Some(3),
            open: Some((Piece::Song(4), Some(2))),
            ..Place::default()
        };
        *place.song_mut(4) = SongLeft {
            transpose: -3,
            capo: Some(2),
            size: Some(TextScale::Large),
            line: 17,
            ended: true,
            marked: true,
        };
        place.score_mut("score-a").page = 5;
        assert_eq!(
            Place::decode(&place.encode(&library.setlists)),
            Some((place, library.setlists))
        );
    }

    #[test]
    fn a_record_with_unknown_lines_and_fields_is_still_read() {
        let mut library = Library::default();
        assert!(library.read_songs(b"songs 2\nnext\t9\nsong\t4\t5\tA\tB\tnew\nstars\t4\nsong\tx\n"));
        assert_eq!(library.songs.len(), 1);
        assert_eq!(library.next, 9);
        let (place, lists) =
            Place::decode(b"v2\nmood\tgood\nsetlist\tL\tsong-4,\tred\nopen\tsong-4\t0\tnew\n")
                .expect("a record");
        assert_eq!(lists[0].items, [Item::Piece(Piece::Song(4))]);
        assert_eq!(place.open, Some((Piece::Song(4), Some(0))));
    }

    #[test]
    fn a_damaged_record_is_reported_and_never_reuses_a_number() {
        let mut library = Library::default();
        assert!(!library.read_songs(b"\xff\xfe"));
        assert!(!library.read_songs(b""));
        assert_eq!(library, Library::default(), "and nothing was lost over it");
        assert!(library.read_songs(b"songs 1\nsong\t41\t42\tA\tB\n"));
        assert_eq!(library.new_file(), 43);
        assert_eq!(Place::decode(b"nonsense"), None);
        assert_eq!(Place::decode(b"\xff"), None);
    }

    #[test]
    fn a_song_taken_out_leaves_every_setlist() {
        let mut library = Library::default();
        library.put("One", "", 5);
        library.read_setlist("L", "One\nTwo");
        let Item::Piece(Piece::Song(id)) = library.setlists[0].items[0] else {
            panic!("a song");
        };
        assert_eq!(library.remove(id), Some(5));
        assert_eq!(library.setlists[0].items.len(), 1);
        assert_eq!(library.remove(SAMPLE), None, "nothing is on the shelf");
        assert!(library.songs.is_empty());
    }

    #[test]
    fn a_score_taken_off_the_reader_keeps_its_place_on_a_setlist_unseen() {
        let library = Library {
            scores: vec![score("score-a", "Prelude")],
            ..Library::default()
        };
        let (_, lists) =
            Place::decode(b"v1\nsetlist\tGig\tscore-gone,score-a\n").expect("a record");
        let shown: Vec<usize> = library.shown(&lists[0]).map(|(at, _)| at).collect();
        assert_eq!(shown, [1]);
        assert_eq!(lists[0].items.len(), 2);
    }
}
