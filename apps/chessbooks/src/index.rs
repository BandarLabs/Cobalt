//! Finding the games in a file without reading them.
//!
//! A file of games can hold thousands, and the reader has little memory, so a
//! file is gone through once, a piece at a time, and what is kept is where
//! each game starts and who played it. A list of games is then read a page at
//! a time from that, and one game at a time from the file.

use crate::pgn::{decode, first_tag, tag};
use crate::tree::Outcome;

/// How long one game's entry is on the shelf. Fixed, so that the page of a
/// list can be read from the middle.
pub const RECORD: usize = 192;
const NAME: usize = 44;
const TITLE: usize = 56;
const EVENT: usize = 36;

/// A header line longer than this is cut, because nobody needs the rest of it
/// in a list.
const MAX_LINE: usize = 600;

/// How much of the end of such a line is kept: the longest result and the
/// space before it.
const TAIL: usize = 8;

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Entry {
    pub offset: u32,
    pub length: u32,
    pub white: String,
    pub black: String,
    pub title: String,
    pub event: String,
    /// The parts of a book the game stands in. Only the books that come with
    /// the application have them, and they are not kept on the shelf.
    pub chapter: String,
    pub section: String,
    pub year: u16,
    pub outcome: Outcome,
}

impl Entry {
    /// What the game is called: its title, or who played it.
    pub fn name(&self) -> String {
        if !self.title.is_empty() {
            return self.title.clone();
        }
        match self.players() {
            Some(players) => players,
            None if !self.event.is_empty() => self.event.clone(),
            None => "Untitled game".to_owned(),
        }
    }

    pub fn players(&self) -> Option<String> {
        match (self.white.as_str(), self.black.as_str()) {
            ("", "") => None,
            (white, "") => Some(format!("{white} and an unnamed player")),
            ("", black) => Some(format!("An unnamed player and {black}")),
            (white, black) => Some(format!("{white} \u{2013} {black}")),
        }
    }

    /// The facts under the name: where, when and who won.
    pub fn facts(&self) -> String {
        let mut place = self.event.clone();
        if self.year > 0 && !place.contains(&self.year.to_string()) {
            if !place.is_empty() {
                place.push_str(", ");
            }
            place.push_str(&self.year.to_string());
        }
        let mut facts = Vec::new();
        if !self.title.is_empty() {
            facts.extend(self.players());
        }
        if !place.is_empty() {
            facts.push(place);
        }
        let outcome = self.outcome.sentence();
        if !outcome.is_empty() {
            facts.push(outcome.to_owned());
        }
        facts.join(" \u{b7} ")
    }

    pub fn mentions(&self, words: &str) -> bool {
        let words = words.to_lowercase();
        let everything = format!(
            "{} {} {} {} {}",
            self.white, self.black, self.title, self.event, self.year
        )
        .to_lowercase();
        words
            .split_whitespace()
            .all(|word| everything.contains(word))
    }

    fn note(&mut self, name: &str, value: String) {
        let value = if matches!(value.as_str(), "?" | "-" | "??") {
            String::new()
        } else {
            value
        };
        match name.to_ascii_lowercase().as_str() {
            "white" => self.white = value,
            "black" => self.black = value,
            "title" => self.title = value,
            "event" => self.event = value,
            "chapter" => self.chapter = value,
            "section" => self.section = value,
            "date" | "utcdate" if self.year == 0 => {
                self.year = value
                    .get(..4)
                    .and_then(|year| year.parse().ok())
                    .unwrap_or(0);
            }
            "result" => self.outcome = Outcome::read(&value).unwrap_or_default(),
            _ => {}
        }
    }

    pub fn encode(&self) -> [u8; RECORD] {
        let mut record = [0; RECORD];
        let mut at = 0;
        let mut put = |bytes: &[u8], room: usize| {
            let length = bytes.len().min(room);
            record[at..at + length].copy_from_slice(&bytes[..length]);
            at += room;
        };
        put(&self.offset.to_le_bytes(), 4);
        put(&self.length.to_le_bytes(), 4);
        put(&self.year.to_le_bytes(), 2);
        put(&[self.outcome.code(), 0], 2);
        put(cut(&self.white, NAME).as_bytes(), NAME);
        put(cut(&self.black, NAME).as_bytes(), NAME);
        put(cut(&self.title, TITLE).as_bytes(), TITLE);
        put(cut(&self.event, EVENT).as_bytes(), EVENT);
        record
    }

    pub fn decode(record: &[u8]) -> Option<Self> {
        let record: &[u8; RECORD] = record.try_into().ok()?;
        let number = |at: usize| {
            u32::from_le_bytes([record[at], record[at + 1], record[at + 2], record[at + 3]])
        };
        let words = |at: usize, room: usize| {
            let bytes = &record[at..at + room];
            let end = bytes.iter().position(|byte| *byte == 0).unwrap_or(room);
            String::from_utf8_lossy(&bytes[..end]).into_owned()
        };
        Some(Self {
            offset: number(0),
            length: number(4),
            year: u16::from_le_bytes([record[8], record[9]]),
            outcome: Outcome::from_code(record[10]),
            white: words(12, NAME),
            black: words(12 + NAME, NAME),
            title: words(12 + 2 * NAME, TITLE),
            event: words(12 + 2 * NAME + TITLE, EVENT),
            chapter: String::new(),
            section: String::new(),
        })
    }
}

/// `text` in at most `room` bytes, ending at a whole letter and saying with
/// dots that it was cut.
fn cut(text: &str, room: usize) -> String {
    if text.len() <= room {
        return text.to_owned();
    }
    let mut end = room - '\u{2026}'.len_utf8();
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}\u{2026}", text[..end].trim_end())
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum Part {
    /// Before anything that looks like chess.
    #[default]
    Nothing,
    Headers,
    Moves,
}

/// Finds games in a file handed over in pieces of any size.
#[derive(Debug, Default)]
#[allow(clippy::struct_excessive_bools)] // One bool for each thing a line can end inside.
pub struct Splitter {
    /// How much of the file has gone past.
    at: u32,
    line_start: u32,
    line: Vec<u8>,
    tail: [u8; TAIL],
    part: Part,
    /// Inside a comment in curly brackets, now and when the line began.
    comment: bool,
    comment_before: bool,
    rest_of_line: bool,
    /// The last line of moves ended with a result.
    ended: bool,
    game: Option<Entry>,
    found: Vec<Entry>,
}

impl Splitter {
    pub fn feed(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.at = self.at.saturating_add(1);
            match byte {
                b'\n' => {
                    self.end_line();
                    self.line_start = self.at;
                    continue;
                }
                b'{' if !self.rest_of_line => self.comment = true,
                b'}' => self.comment = false,
                b';' if !self.comment => self.rest_of_line = true,
                _ => {}
            }
            if self.line.len() < MAX_LINE {
                self.line.push(byte);
            } else {
                // A game written as one long line still has to be known by its
                // end.
                self.tail.rotate_left(1);
                self.tail[TAIL - 1] = byte;
            }
        }
    }

    /// The games found since the last time this was asked.
    pub fn take(&mut self) -> Vec<Entry> {
        std::mem::take(&mut self.found)
    }

    /// Ends the file and gives the games not taken yet.
    pub fn finish(mut self) -> Vec<Entry> {
        self.end_line();
        self.end_game(self.at);
        self.found
    }

    fn end_game(&mut self, end: u32) {
        if let Some(mut game) = self.game.take() {
            game.length = end.saturating_sub(game.offset);
            self.found.push(game);
        }
    }

    fn begin(&mut self) {
        let start = self.line_start;
        self.end_game(start);
        self.game = Some(Entry {
            offset: start,
            ..Entry::default()
        });
        self.ended = false;
    }

    fn end_line(&mut self) {
        let bytes = std::mem::take(&mut self.line);
        let commented = std::mem::replace(&mut self.comment_before, self.comment);
        self.rest_of_line = false;
        let tail = std::mem::take(&mut self.tail);
        let text = decode(&bytes);
        let line = text.trim();
        if line.is_empty() || line.starts_with('%') {
            return;
        }
        // A comment somebody forgot to close must not swallow every game
        // after it, and nothing but a new game starts with an event.
        let event = line.starts_with("[Event ");
        let header = first_tag(line).is_some_and(|(first, _)| tag(first).is_some());
        if header && (!commented || event) {
            // Two events in a row are two games, the first without moves.
            let named = self
                .game
                .as_ref()
                .is_some_and(|game| !game.event.is_empty());
            if self.part != Part::Headers || (event && named) {
                self.begin();
            }
            self.part = Part::Headers;
            self.comment = false;
            self.comment_before = false;
            self.headers(line);
            return;
        }
        let opens = line.starts_with("1.") || line.starts_with("1 ");
        if !commented && opens && (self.part == Part::Nothing || self.ended) {
            // Games copied out of a mail or a page often have no headers.
            self.begin();
        }
        if self.game.is_some() {
            self.part = Part::Moves;
            self.ended = !self.comment
                && if bytes.len() < MAX_LINE {
                    ends_with_result(line)
                } else {
                    ends_with_result(decode(&tail).trim())
                };
        }
    }

    /// Notes every header on a line, and any moves put after the last one.
    fn headers(&mut self, line: &str) {
        let mut rest = line;
        while let Some((written, after)) = first_tag(rest) {
            if let (Some((name, value)), Some(game)) = (tag(written), &mut self.game) {
                game.note(&name, value);
            }
            rest = after.trim_start();
        }
        if !rest.is_empty() {
            self.part = Part::Moves;
            self.ended = ends_with_result(rest);
        }
    }
}

fn ends_with_result(line: &str) -> bool {
    line.rsplit(char::is_whitespace)
        .next()
        .is_some_and(|word| Outcome::read(word).is_some())
}

/// Every game in a file that is already in memory.
pub fn whole(bytes: &[u8]) -> Vec<Entry> {
    let mut splitter = Splitter::default();
    splitter.feed(bytes);
    splitter.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    const TWO: &[u8] = b"[Event \"First\"]\n[White \"A\"]\n[Black \"B\"]\n[Date \"1851.06.21\"]\n[Result \"1-0\"]\n\n1. e4 {[White \"C\"]\n[Black \"D\"]\n} e5 1-0\n\n[Event \"Second\"]\n[White \"C\"]\n\n1. d4 *\n";

    #[test]
    fn games_are_found_with_their_players_and_their_place_in_the_file() {
        let games = whole(TWO);
        assert_eq!(games.len(), 2);
        assert_eq!(games[0].white, "A");
        assert_eq!(games[0].year, 1851);
        assert_eq!(games[0].outcome, Outcome::White);
        assert_eq!(games[1].event, "Second");
        let start = usize::try_from(games[1].offset).expect("a small file");
        assert!(TWO[start..].starts_with(b"[Event \"Second\"]"));
        assert_eq!(games[0].offset + games[0].length, games[1].offset);
        assert_eq!(
            usize::try_from(games[1].offset + games[1].length),
            Ok(TWO.len())
        );
    }

    #[test]
    fn the_size_of_the_pieces_does_not_change_what_is_found() {
        for size in [1, 2, 7, 64, 4096] {
            let mut splitter = Splitter::default();
            let mut games = Vec::new();
            for piece in TWO.chunks(size) {
                splitter.feed(piece);
                games.extend(splitter.take());
            }
            games.extend(splitter.finish());
            assert_eq!(games, whole(TWO), "pieces of {size}");
        }
    }

    #[test]
    fn a_comment_left_open_costs_one_game_and_not_the_rest() {
        let games = whole(
            b"[Event \"A\"]\n\n1. e4 {never closed\n1-0\n\n[Event \"B\"]\n\n1. d4 1-0\n\n[Event \"C\"]\n",
        );
        assert_eq!(
            games
                .iter()
                .map(|game| game.event.as_str())
                .collect::<Vec<_>>(),
            ["A", "B", "C"]
        );
    }

    #[test]
    fn games_without_headers_are_told_apart_by_their_results() {
        let games = whole(b"Some letter\n\n1. e4 e5 1-0\n\n1. d4 d5\n2. c4 *\n1. c4 e5 1/2-1/2");
        assert_eq!(games.len(), 3);
        assert!(whole(b"Dear all,\nthere is no chess here.\n").is_empty());
        assert!(whole(b"").is_empty());
    }

    #[test]
    fn a_game_on_one_very_long_line_still_ends_where_it_ends() {
        let mut text = String::from("1. e4 ");
        text.push_str(&"e5 ".repeat(1_000));
        text.push_str("1-0\n1. d4 *\n");
        assert_eq!(whole(text.as_bytes()).len(), 2);
    }

    #[test]
    fn a_mark_at_the_front_of_the_file_does_not_hide_its_first_header() {
        let games = whole(b"\xef\xbb\xbf[Event \"A\"]\n[White \"B\"]\n\n1. e4 *");
        assert_eq!(games.len(), 1);
        assert_eq!(games[0].event, "A");
    }

    #[test]
    fn an_entry_comes_back_from_the_shelf_as_it_went() {
        let mut games = whole(TWO);
        for game in &games {
            assert_eq!(Entry::decode(&game.encode()).as_ref(), Some(game));
        }
        games[0].white = "\u{160}".repeat(60);
        let back = Entry::decode(&games[0].encode()).expect("an entry");
        assert!(back.white.ends_with('\u{2026}'));
        assert!(back.white.len() <= NAME);
        assert_eq!(Entry::decode(b"short"), None);
    }

    #[test]
    fn lists_say_who_played_and_where() {
        let games = whole(TWO);
        assert_eq!(games[0].name(), "A \u{2013} B");
        assert_eq!(games[0].facts(), "First, 1851 \u{b7} White won");
        assert_eq!(games[1].name(), "C and an unnamed player");
        assert!(games[0].mentions("first 1851"));
        assert!(!games[0].mentions("second"));
    }
}
