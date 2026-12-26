//! The papers on this reader, what was looked for, and the way back.
//!
//! The last dozen papers read stay by themselves, as text. The ones asked for
//! stay with their pictures until they are removed.
//!
//! All three records are plain lines. A line this version does not know is
//! left out and the rest is read, so a record written by an older or a newer
//! version costs at most what it said that this one does not understand.

use crate::search::{Paper, Query, SUBJECTS};
use std::fmt::Write as _;

/// How many papers stay without having been asked to.
pub const LATELY: usize = 12;
/// How many are kept. The record has to fit one stored value.
pub const MOST: usize = 300;
/// How many searches are remembered.
const SEARCHES: usize = 4;

const HEADER: &str = "openpapers-1";

/// A paper whose text is on the reader.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Held {
    pub paper: Paper,
    /// Whether its owner asked for it to stay.
    pub kept: bool,
}

/// Every paper on the reader, the last one opened first.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Library {
    held: Vec<Held>,
}

impl Library {
    pub fn decode(bytes: &[u8]) -> Self {
        let mut held: Vec<Held> = Vec::new();
        for line in String::from_utf8_lossy(bytes).lines() {
            let (kept, paper) = match line.split_once('\t') {
                Some(("kept", paper)) => (true, paper),
                Some(("read", paper)) => (false, paper),
                _ => continue,
            };
            let Some(paper) = Paper::decode(paper) else {
                continue;
            };
            if held.iter().all(|known| known.paper.number != paper.number) {
                held.push(Held { paper, kept });
            }
        }
        Self { held }
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut out = format!("{HEADER}\n");
        for held in &self.held {
            out.push_str(if held.kept { "kept\t" } else { "read\t" });
            held.paper.encode(&mut out);
        }
        out.into_bytes()
    }

    pub fn get(&self, number: u32) -> Option<&Held> {
        self.held.iter().find(|held| held.paper.number == number)
    }

    pub fn iter(&self) -> impl Iterator<Item = &Held> {
        self.held.iter()
    }

    pub fn is_empty(&self) -> bool {
        self.held.is_empty()
    }

    /// Puts a paper that has just been opened first, and names the ones whose
    /// text is to be taken off the reader to make room for it.
    pub fn opened(&mut self, paper: Paper) -> Vec<u32> {
        let kept = match self.position(paper.number) {
            Some(at) => self.held.remove(at).kept,
            None => false,
        };
        self.held.insert(0, Held { paper, kept });
        let mut unasked = 0;
        let mut dropped = Vec::new();
        self.held.retain(|held| {
            unasked += usize::from(!held.kept);
            let stays = held.kept || unasked <= LATELY;
            if !stays {
                dropped.push(held.paper.number);
            }
            stays
        });
        dropped
    }

    /// Marks a paper to stay or not, and says whether it could be.
    pub fn keep(&mut self, number: u32, kept: bool) -> bool {
        let full = self.held.iter().filter(|held| held.kept).count() >= MOST;
        match self.position(number) {
            Some(at) if !(kept && full && !self.held[at].kept) => {
                self.held[at].kept = kept;
                true
            }
            _ => false,
        }
    }

    pub fn remove(&mut self, number: u32) {
        self.held.retain(|held| held.paper.number != number);
    }

    fn position(&self, number: u32) -> Option<usize> {
        self.held
            .iter()
            .position(|held| held.paper.number == number)
    }
}

/// The last words looked for, the newest first.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Searches(Vec<String>);

impl Searches {
    pub fn decode(bytes: &[u8]) -> Self {
        let text = String::from_utf8_lossy(bytes);
        let mut lines = text.lines();
        if lines.next() != Some(HEADER) {
            return Self::default();
        }
        Self(
            lines
                .filter(|line| !line.trim().is_empty())
                .take(SEARCHES)
                .map(str::to_owned)
                .collect(),
        )
    }

    pub fn encode(&self) -> Vec<u8> {
        format!("{HEADER}\n{}\n", self.0.join("\n")).into_bytes()
    }

    pub fn iter(&self) -> impl Iterator<Item = &str> {
        self.0.iter().map(String::as_str)
    }

    pub fn note(&mut self, query: &Query) -> bool {
        let Query::Words(words) = query else {
            return false;
        };
        if self.0.first() == Some(words) {
            return false;
        }
        self.forget(words);
        self.0.insert(0, words.clone());
        self.0.truncate(SEARCHES);
        true
    }

    pub fn forget(&mut self, words: &str) {
        self.0.retain(|known| known != words);
    }
}

/// One of the places in the application.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Place {
    Home,
    Search,
    Found,
    Library,
    /// What is known about a paper.
    Paper(u32),
    Reading(u32),
}

/// The places Back goes through, with the one on the panel last.
///
/// Following a reference from one paper to another and back again is much of
/// what reading a paper is, so the way back is kept across restarts. Each
/// place remembers the page of its list.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Trail(Vec<(Place, usize)>);

impl Default for Trail {
    fn default() -> Self {
        Self(vec![(Place::Home, 0)])
    }
}

impl Trail {
    /// The most steps back. Past this the oldest are forgotten.
    const LONGEST: usize = 40;

    pub fn here(&self) -> Place {
        self.0.last().map_or(Place::Home, |(place, _)| *place)
    }

    pub fn go(&mut self, place: Place) {
        if self.here() == place {
            return;
        }
        if self.0.len() >= Self::LONGEST {
            // The first is Home, which stays.
            self.0.remove(1);
        }
        self.0.push((place, 0));
    }

    /// The page of the list on the panel.
    pub fn page(&self) -> usize {
        self.0.last().map_or(0, |(_, page)| *page)
    }

    pub fn turn(&mut self, forward: bool) {
        if let Some((_, page)) = self.0.last_mut() {
            *page = if forward {
                page.saturating_add(1)
            } else {
                page.saturating_sub(1)
            };
        }
    }

    /// Goes back to the start of a list whose rows have changed.
    pub fn rewind(&mut self) {
        if let Some((_, page)) = self.0.last_mut() {
            *page = 0;
        }
    }

    /// Goes to a place instead of the one on the panel.
    pub fn swap(&mut self, place: Place) {
        if self.0.len() > 1 {
            self.0.pop();
        }
        self.go(place);
    }

    pub fn back(&mut self) {
        if self.0.len() > 1 {
            self.0.pop();
        }
    }

    /// The places that mean the same thing tomorrow. A list of results is
    /// not kept, because the search is one tap away on the first screen.
    pub fn encode(&self) -> Vec<u8> {
        let mut out = String::new();
        for (place, _) in &self.0 {
            let _ = match place {
                Place::Library => writeln!(out, "library"),
                Place::Paper(number) => writeln!(out, "paper {number}"),
                Place::Reading(number) => writeln!(out, "reading {number}"),
                Place::Home | Place::Search | Place::Found => Ok(()),
            };
        }
        out.into_bytes()
    }

    pub fn decode(bytes: &[u8]) -> Self {
        let mut trail = Self::default();
        for line in String::from_utf8_lossy(bytes).lines() {
            let (kind, number) = line.split_once(' ').unwrap_or((line, ""));
            match (kind, number.parse::<u32>()) {
                ("library", _) => trail.go(Place::Library),
                ("paper", Ok(number)) => trail.go(Place::Paper(number)),
                ("reading", Ok(number)) => trail.go(Place::Reading(number)),
                _ => {}
            }
        }
        trail
    }
}

/// The text of a paper as it is kept on the shelf: a line saying how long it
/// is and where its pictures are, and then the page.
///
/// The length is there because a reader can lose its power halfway through
/// writing one, and half a paper looks like a whole one that ends oddly.
pub struct Text {
    pub origin: String,
    pub html: String,
}

impl Text {
    pub fn encode(&self) -> Vec<u8> {
        format!(
            "{HEADER} {} {}\n{}",
            self.html.len(),
            self.origin,
            self.html
        )
        .into_bytes()
    }

    pub fn decode(bytes: Vec<u8>) -> Option<Self> {
        let text = String::from_utf8(bytes).ok()?;
        let (head, html) = text.split_once('\n')?;
        let mut head = head.strip_prefix(HEADER)?.split_whitespace();
        let length: usize = head.next()?.parse().ok()?;
        let origin = head
            .next()
            .filter(|origin| origin.starts_with("https://"))?;
        (html.len() == length).then(|| Self {
            origin: origin.to_owned(),
            html: html.to_owned(),
        })
    }
}

/// The subjects as rows of the first screen.
pub fn subjects() -> impl Iterator<Item = (usize, &'static str)> {
    SUBJECTS.iter().map(|(name, _)| *name).enumerate()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paper(number: u32) -> Paper {
        Paper {
            number,
            title: format!("Paper {number}"),
            ..Paper::default()
        }
    }

    #[test]
    fn the_last_dozen_stay_and_a_kept_one_is_not_counted_among_them() {
        let mut library = Library::default();
        library.opened(paper(1));
        assert!(library.keep(1, true));
        let mut dropped = Vec::new();
        for number in 2..=15 {
            dropped.extend(library.opened(paper(number)));
        }
        assert_eq!(dropped, [2, 3]);
        assert!(library.get(1).is_some_and(|held| held.kept));
        assert_eq!(
            library.iter().next().map(|held| held.paper.number),
            Some(15)
        );
    }

    #[test]
    fn only_so_many_are_kept_and_one_already_kept_is_not_refused() {
        let mut library = Library::default();
        let most = u32::try_from(MOST).unwrap();
        for number in 1..=most + 1 {
            library.opened(paper(number));
            assert_eq!(library.keep(number, true), number <= most);
        }
        assert!(library.keep(1, true));
        assert!(library.keep(1, false));
        assert!(library.keep(most + 1, true));
        assert!(!library.keep(9_999, true));
    }

    #[test]
    fn records_read_back_as_they_were_written() {
        let mut library = Library::default();
        library.opened(paper(7));
        library.opened(paper(8));
        library.keep(7, true);
        assert_eq!(Library::decode(&library.encode()), library);
        let mut trail = Trail::default();
        for place in [Place::Library, Place::Paper(7), Place::Reading(7)] {
            trail.go(place);
        }
        assert_eq!(Trail::decode(&trail.encode()), trail);
        let mut searches = Searches::default();
        for words in ["one", "two", "three", "four", "five", "two"] {
            searches.note(&Query::Words(words.to_owned()));
        }
        assert_eq!(
            searches.iter().collect::<Vec<_>>(),
            ["two", "five", "four", "three"]
        );
        assert_eq!(Searches::decode(&searches.encode()), searches);
    }

    #[test]
    fn a_record_with_lines_nobody_knows_gives_the_rest() {
        let library = Library::decode(b"openpapers-9\nkept\t7\tA\nlent\t8\tB\nread\tx\n\xff\n");
        assert_eq!(library.iter().count(), 1);
        let trail = Trail::decode(b"paper 7\nshelf 3\nreading many\nreading 7\n");
        assert_eq!(trail.here(), Place::Reading(7));
        assert_eq!(Searches::decode(b"something else"), Searches::default());
        assert_eq!(Searches::decode(b""), Searches::default());
    }

    #[test]
    fn a_text_cut_short_is_not_taken_for_a_whole_one() {
        let text = Text {
            origin: "https://example.org/a/".to_owned(),
            html: "<h1>T\u{e9}</h1>\n<p>One</p>".to_owned(),
        };
        let bytes = text.encode();
        let back = Text::decode(bytes.clone()).unwrap();
        assert_eq!((back.origin, back.html), (text.origin, text.html));
        for end in [0, 5, 20, bytes.len() - 1] {
            assert!(Text::decode(bytes[..end].to_vec()).is_none(), "{end}");
        }
    }

    #[test]
    fn a_long_way_back_forgets_its_oldest_steps_and_keeps_the_first_screen() {
        let mut trail = Trail::default();
        for number in 1..=100 {
            trail.go(Place::Paper(number));
        }
        for _ in 0..100 {
            trail.back();
        }
        assert_eq!(trail.here(), Place::Home);
    }
}
