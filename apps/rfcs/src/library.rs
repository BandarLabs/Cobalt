//! The memos on this reader, and where their owner is among them.
//!
//! A memo that has been opened stays on the reader, because the one thing
//! certain about a standard being read is that it will be opened again. The
//! last dozen stay by themselves and the ones asked for stay until they are
//! removed.
//!
//! Both records are plain lines. A line this version does not know is left
//! out and the rest is read, so a record written by an older or a newer
//! version costs at most what it said that this one does not understand.

use crate::index::Entry;

/// How many memos stay without having been asked to.
const LATELY: usize = 12;
/// How many are remembered at all. The record has to fit one stored value.
const MOST: usize = 400;

const HEADER: &str = "rfcs-1";

/// A memo whose text is on the reader.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Held {
    pub entry: Entry,
    /// Whether its owner asked for it to stay.
    pub kept: bool,
}

/// Every memo on the reader, the last one opened first.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Library {
    held: Vec<Held>,
}

impl Library {
    pub fn decode(bytes: &[u8]) -> Self {
        let text = String::from_utf8_lossy(bytes);
        let mut held: Vec<Held> = Vec::new();
        for line in text.lines() {
            let (kept, entry) = match line.split_once('\t') {
                Some(("kept", entry)) => (true, entry),
                Some(("read", entry)) => (false, entry),
                _ => continue,
            };
            let Some(entry) = Entry::decode(entry) else {
                continue;
            };
            if held.iter().all(|known| known.entry.number != entry.number) {
                held.push(Held { entry, kept });
            }
        }
        Self { held }
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut out = format!("{HEADER}\n");
        for held in &self.held {
            out.push_str(if held.kept { "kept\t" } else { "read\t" });
            held.entry.encode(&mut out);
        }
        out.into_bytes()
    }

    pub fn get(&self, number: u32) -> Option<&Held> {
        self.held.iter().find(|held| held.entry.number == number)
    }

    pub fn iter(&self) -> impl Iterator<Item = &Held> {
        self.held.iter()
    }

    pub fn is_empty(&self) -> bool {
        self.held.is_empty()
    }

    /// Puts a memo that has just been opened first, and names the ones whose
    /// text is to be taken off the reader to make room for it.
    pub fn opened(&mut self, entry: Entry) -> Vec<u32> {
        let kept = match self.position(entry.number) {
            Some(at) => self.held.remove(at).kept,
            None => false,
        };
        self.held.insert(0, Held { entry, kept });
        let mut unasked = 0;
        let mut dropped = Vec::new();
        self.held.retain(|held| {
            unasked += usize::from(!held.kept);
            let stays = held.kept || unasked <= LATELY;
            if !stays {
                dropped.push(held.entry.number);
            }
            stays
        });
        dropped
    }

    /// Marks a memo to stay, and says whether it could be.
    pub fn keep(&mut self, number: u32) -> bool {
        let full = self.held.iter().filter(|held| held.kept).count() >= MOST;
        match self.position(number) {
            Some(at) if !full => {
                self.held[at].kept = true;
                true
            }
            _ => false,
        }
    }

    pub fn remove(&mut self, number: u32) {
        self.held.retain(|held| held.entry.number != number);
    }

    /// Learns what the published list says about a memo that was opened
    /// before the list was here.
    pub fn learn(&mut self, entry: &Entry) -> bool {
        match self.position(entry.number) {
            Some(at) if self.held[at].entry != *entry => {
                self.held[at].entry = entry.clone();
                true
            }
            _ => false,
        }
    }

    fn position(&self, number: u32) -> Option<usize> {
        self.held
            .iter()
            .position(|held| held.entry.number == number)
    }
}

/// One of the places in the application.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Place {
    Home,
    /// The memos of one subject.
    Subject(usize),
    Search,
    Found,
    Library,
    /// What is known about a memo.
    Memo(u32),
    /// The memos it replaces, changes, or is replaced or changed by.
    Related(u32),
    Reading(u32),
    /// One figure of the memo being read, by itself.
    Figure(usize),
}

/// The places Back goes through, with the one on the panel last.
///
/// Following a reference from one memo to another and back again is most of
/// what reading a standard is, so the way back is kept across restarts.
///
/// Each remembers the page of its list, so coming back to a long one is
/// coming back to the row that was tapped.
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

    /// Goes to a place instead of the one on the panel.
    pub fn swap(&mut self, place: Place) {
        if self.0.len() > 1 {
            self.0.pop();
        }
        self.go(place);
    }

    pub fn back(&mut self) -> Place {
        if self.0.len() > 1 {
            self.0.pop();
        }
        self.here()
    }

    /// The places that mean the same thing tomorrow. A search is not kept,
    /// and neither is a figure turned on its side.
    pub fn encode(&self) -> Vec<u8> {
        let mut out = String::new();
        for (place, _) in &self.0 {
            let line = match place {
                Place::Subject(at) => format!("subject {at}\n"),
                Place::Library => "library\n".to_owned(),
                Place::Memo(number) => format!("memo {number}\n"),
                Place::Related(number) => format!("related {number}\n"),
                Place::Reading(number) => format!("reading {number}\n"),
                Place::Home | Place::Search | Place::Found | Place::Figure(_) => continue,
            };
            out.push_str(&line);
        }
        out.into_bytes()
    }

    /// `subjects` is how many there are now, which may be fewer than when
    /// this was written.
    pub fn decode(bytes: &[u8], subjects: usize) -> Self {
        let mut trail = Self::default();
        for line in String::from_utf8_lossy(bytes).lines() {
            let (kind, value) = line.split_once(' ').unwrap_or((line, ""));
            let number = value.parse::<u32>();
            match (kind, number) {
                ("library", _) => trail.go(Place::Library),
                ("subject", Ok(at)) => {
                    let at = usize::try_from(at).unwrap_or(usize::MAX);
                    if at < subjects {
                        trail.go(Place::Subject(at));
                    }
                }
                ("memo", Ok(number)) => trail.go(Place::Memo(number)),
                ("related", Ok(number)) => trail.go(Place::Related(number)),
                ("reading", Ok(number)) => trail.go(Place::Reading(number)),
                _ => {}
            }
        }
        trail
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(number: u32) -> Entry {
        Entry {
            number,
            title: format!("Memo {number}"),
            has_text: true,
            ..Entry::default()
        }
    }

    #[test]
    fn the_last_dozen_stay_and_a_kept_one_is_not_counted_among_them() {
        let mut library = Library::default();
        assert!(library.opened(entry(1)).is_empty());
        assert!(library.keep(1));
        for number in 2..=13 {
            assert!(library.opened(entry(number)).is_empty(), "{number}");
        }
        assert_eq!(library.opened(entry(14)), [2]);
        assert!(library.get(1).is_some_and(|held| held.kept));
        assert!(library.get(2).is_none());
        // Opening a kept one again leaves it kept.
        assert!(library.opened(entry(1)).is_empty());
        assert!(library.get(1).is_some_and(|held| held.kept));
    }

    #[test]
    fn a_library_reads_back_as_it_was_written() {
        let mut library = Library::default();
        library.opened(entry(2119));
        library.opened(entry(9110));
        library.keep(2119);
        assert_eq!(Library::decode(&library.encode()), library);
    }

    #[test]
    fn a_damaged_line_costs_only_that_memo() {
        let mut library = Library::default();
        library.opened(entry(2119));
        let mut bytes = b"kept\tnot a number\tx\nunknown\t9\nread\n\xff\xfe\n".to_vec();
        bytes.extend(library.encode());
        assert_eq!(Library::decode(&bytes), library);
        assert!(Library::decode(b"").is_empty());
    }

    #[test]
    fn the_way_back_survives_a_restart_without_the_search_in_it() {
        let mut trail = Trail::default();
        for place in [
            Place::Subject(3),
            Place::Memo(9110),
            Place::Reading(9110),
            Place::Found,
            Place::Memo(9112),
        ] {
            trail.go(place);
        }
        let mut again = Trail::decode(&trail.encode(), 8);
        assert_eq!(again.here(), Place::Memo(9112));
        assert_eq!(again.back(), Place::Reading(9110));
        assert_eq!(again.back(), Place::Memo(9110));
        assert_eq!(again.back(), Place::Subject(3));
        assert_eq!(again.back(), Place::Home);
        assert_eq!(again.back(), Place::Home);
    }

    #[test]
    fn going_back_to_a_list_goes_back_to_its_page() {
        let mut trail = Trail::default();
        trail.go(Place::Found);
        trail.turn(true);
        trail.turn(true);
        trail.go(Place::Memo(9110));
        assert_eq!(trail.page(), 0);
        trail.back();
        assert_eq!(trail.page(), 2);
        trail.turn(false);
        assert_eq!(trail.page(), 1);
    }

    #[test]
    fn a_trail_from_another_version_keeps_what_is_understood() {
        let trail = Trail::decode(b"subject 99\nmargin 4\nmemo x\nreading 791\n", 8);
        assert_eq!(trail.here(), Place::Reading(791));
        assert_eq!(Trail::decode(b"", 8), Trail::default());
        assert_eq!(Trail::decode(b"\xff\n", 8).here(), Place::Home);
    }

    #[test]
    fn a_long_trail_forgets_its_oldest_steps_and_not_the_first_screen() {
        let mut trail = Trail::default();
        for number in 1..=200 {
            trail.go(Place::Memo(number));
        }
        let mut steps = 0;
        while trail.here() != Place::Home {
            trail.back();
            steps += 1;
        }
        assert_eq!(steps, Trail::LONGEST - 1);
    }
}
