//! A song as this application holds it once a file has been read: its name,
//! what the file says about it, and its sections line by line.

use crate::chord::{Chord, Key, Shift};
use crate::{chordpro, plain};
use std::collections::BTreeSet;

/// The longest file taken as one song or one book of songs. A chord sheet is
/// a few thousand bytes, so this is several hundred songs in one file.
pub const MAX_FILE: usize = 2 * 1024 * 1024;

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Song {
    pub title: String,
    pub subtitle: String,
    pub artist: String,
    pub key: Option<Key>,
    /// The fret the file puts the capo at. The chords in the file are the
    /// shapes played above it.
    pub capo: i32,
    pub tempo: String,
    pub time: String,
    pub copyright: String,
    pub sections: Vec<Section>,
    /// Parts of the file this application cannot show, by name.
    pub left_out: BTreeSet<&'static str>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Section {
    /// `Verse 1`, `Chorus`. Empty when the file does not name it.
    pub label: String,
    pub lines: Vec<Line>,
    /// The file asks for this section to start a page.
    pub starts_page: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Line {
    /// Words with chords over them. The words are empty for an instrumental
    /// line.
    Sung { words: String, marks: Vec<Mark> },
    /// A remark to the player.
    Remark(String),
    /// One string of a tab, column for column.
    Tab(String),
    /// One row of a chord grid, cell by cell.
    Grid(Vec<String>),
}

/// A chord or a note standing over one place in the words.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Mark {
    /// Where in the words, as a byte offset. The end of the words for a
    /// chord played after the last of them.
    pub at: usize,
    pub text: String,
    /// False for a note to the player, which is never transposed.
    pub chord: bool,
}

impl Song {
    /// Reads one song.
    ///
    /// The format is decided from what is in the file and not from its name,
    /// because `.txt` is used for both and so, now and then, is `.pro`.
    pub fn read(text: &str) -> Self {
        let mut song = if chordpro::looks_like(text) {
            chordpro::read(text)
        } else {
            plain::read(text)
        };
        song.sections.retain(|section| !section.lines.is_empty());
        song
    }

    /// Whether there is anything here to put on the stand.
    pub fn is_empty(&self) -> bool {
        self.sections.iter().all(|section| {
            section.lines.iter().all(|line| match line {
                Line::Sung { words, marks } => words.trim().is_empty() && marks.is_empty(),
                Line::Remark(_) => true,
                Line::Tab(_) | Line::Grid(_) => false,
            })
        })
    }

    /// The key the written chords are in: the one the file names, or the
    /// first chord as a guide to spelling when it names none.
    pub fn spelling_key(&self) -> Option<Key> {
        self.key.or_else(|| {
            self.chords()
                .find_map(Chord::read)
                .map(|chord| chord.as_key())
        })
    }

    fn chords(&self) -> impl Iterator<Item = &str> {
        self.sections
            .iter()
            .flat_map(|section| section.lines.iter())
            .flat_map(|line| match line {
                Line::Sung { marks, .. } => marks
                    .iter()
                    .filter(|mark| mark.chord)
                    .map(|mark| mark.text.as_str())
                    .collect::<Vec<_>>(),
                Line::Grid(cells) => cells
                    .iter()
                    .map(String::as_str)
                    .filter(|cell| crate::chord::is_chord(cell))
                    .collect(),
                Line::Remark(_) | Line::Tab(_) => Vec::new(),
            })
    }

    pub fn has_chords(&self) -> bool {
        self.chords().next().is_some()
    }

    /// Chord names that could not be read, each once and in order, so the
    /// player can be told which of them did not move with the rest.
    pub fn unread_chords(&self) -> Vec<String> {
        let mut unread = Vec::new();
        for name in self.chords() {
            if !crate::chord::is_chord(name)
                && !crate::chord::is_filler(name)
                && !unread.iter().any(|known| known == name)
            {
                unread.push(name.to_owned());
            }
        }
        unread
    }

    /// The move from the chords in the file to the shapes to show, for a song
    /// raised by `transpose` and played with a capo at `capo`.
    ///
    /// The written shapes sound `self.capo` frets higher than they are named.
    /// What is shown has to sound `transpose` higher than that while the new
    /// capo adds its own frets.
    pub fn shapes(&self, transpose: i32, capo: i32) -> Shift {
        Shift::new(self.spelling_key(), transpose + self.capo - capo)
    }

    /// The key the song is heard in, when the file names one.
    pub fn sounding_key(&self, transpose: i32) -> Option<Key> {
        self.key
            .map(|key| Shift::new(Some(key), transpose + self.capo).key(key))
    }
}

/// Turns the bytes of a sent file into text.
///
/// Song files are as old as the web, so three encodings turn up: UTF-8,
/// UTF-16 with a mark at the front from a word processor, and Latin-1 from
/// everything before either.
pub fn decode(bytes: &[u8]) -> String {
    if let Some(rest) = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]) {
        return String::from_utf8_lossy(rest).into_owned();
    }
    let wide = |rest: &[u8], order: fn([u8; 2]) -> u16| {
        let units: Vec<u16> = rest
            .chunks_exact(2)
            .map(|pair| order([pair[0], pair[1]]))
            .collect();
        String::from_utf16_lossy(&units)
    };
    if let Some(rest) = bytes.strip_prefix(&[0xff, 0xfe]) {
        return wide(rest, u16::from_le_bytes);
    }
    if let Some(rest) = bytes.strip_prefix(&[0xfe, 0xff]) {
        return wide(rest, u16::from_be_bytes);
    }
    match std::str::from_utf8(bytes) {
        Ok(text) => text.to_owned(),
        Err(_) => bytes.iter().map(|byte| char::from(*byte)).collect(),
    }
}

/// Whether decoded text is prose rather than the bytes of a picture or a
/// document with a text file's name.
pub fn is_text(text: &str) -> bool {
    let sample: Vec<char> = text.chars().take(4096).collect();
    let odd = sample
        .iter()
        .filter(|character| character.is_control() && !character.is_whitespace())
        .count();
    !sample.is_empty() && odd * 100 <= sample.len()
}

/// A heading for a part of a song, such as `[Chorus]`, `Verse 2:` or
/// `Bridge`, and the words of it to print.
pub fn heading(line: &str) -> Option<String> {
    const PARTS: [&str; 22] = [
        "intro",
        "verse",
        "chorus",
        "refrain",
        "bridge",
        "pre-chorus",
        "prechorus",
        "pre chorus",
        "post-chorus",
        "outro",
        "ending",
        "end",
        "coda",
        "interlude",
        "instrumental",
        "solo",
        "break",
        "tag",
        "hook",
        "vamp",
        "turnaround",
        "riff",
    ];
    let trimmed = line.trim();
    let bracketed = trimmed
        .strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'));
    let bare = bracketed
        .unwrap_or(trimmed)
        .trim()
        .trim_end_matches(':')
        .trim_end();
    let lower = bare.to_lowercase();
    let part = PARTS
        .iter()
        .filter(|part| lower.starts_with(**part))
        .max_by_key(|part| part.len())?;
    let after = lower[part.len()..].trim();
    // `Verse 2`, `Chorus x2`, `Solo (guitar)`. A line that goes on in words
    // is a lyric that happens to open with one of these.
    let numbered = after.is_empty()
        || after.starts_with('(')
        || after
            .trim_start_matches(['x', '#'])
            .starts_with(|first: char| first.is_ascii_digit())
        || matches!(after, "a" | "b" | "c" | "i" | "ii" | "iii" | "iv" | "v");
    let marked = bracketed.is_some() || trimmed.ends_with(':');
    (numbered && (marked || after.len() <= 4) && bare.chars().count() <= 40)
        .then(|| bare.to_owned())
}

/// Whether a line is one string of a guitar or bass tab.
pub fn is_tab(line: &str) -> bool {
    let trimmed = line.trim();
    let dashes = trimmed.matches('-').count();
    let marks = trimmed.contains('|') || trimmed.contains("----");
    marks && dashes >= 4 && dashes * 3 >= trimmed.chars().count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_is_read_in_each_encoding_song_files_come_in() {
        assert_eq!(decode("caf\u{e9}".as_bytes()), "caf\u{e9}");
        assert_eq!(decode(b"\xef\xbb\xbfsong"), "song");
        assert_eq!(decode(b"caf\xe9"), "caf\u{e9}");
        assert_eq!(decode(b"\xff\xfeG\x00o\x00"), "Go");
        assert_eq!(decode(b"\xfe\xff\x00G\x00o"), "Go");
    }

    #[test]
    fn the_bytes_of_a_picture_are_not_taken_for_text() {
        assert!(is_text("Words and [G]chords\n"));
        assert!(!is_text(""));
        let picture: Vec<u8> = (0..=255).collect();
        assert!(!is_text(&decode(&picture)));
    }

    #[test]
    fn part_names_are_headings_and_lyrics_that_open_with_one_are_not() {
        assert_eq!(heading("[Chorus]").as_deref(), Some("Chorus"));
        assert_eq!(heading("Verse 2:").as_deref(), Some("Verse 2"));
        assert_eq!(heading("  [Verse 1]").as_deref(), Some("Verse 1"));
        assert_eq!(heading("Bridge").as_deref(), Some("Bridge"));
        assert_eq!(heading("[Chorus x2]").as_deref(), Some("Chorus x2"));
        assert_eq!(heading("End of the road I saw her"), None);
        assert_eq!(heading("Break my heart"), None);
        assert_eq!(heading("[G]Tag along"), None);
        assert_eq!(heading(""), None);
    }

    #[test]
    fn tab_strings_are_told_from_words_with_dashes() {
        assert!(is_tab("e|---0---2---3---|"));
        assert!(is_tab("B|--------1h3----| x2"));
        assert!(!is_tab("Oh - my - dar - ling"));
        assert!(!is_tab("| G | C |"));
    }

    #[test]
    fn a_capo_keeps_the_sound_and_changes_the_shapes() {
        let mut song = Song::read("{key: G}\n[G]One [C]two");
        // Written for no capo. At the second fret the same sound is played
        // with shapes a tone lower.
        assert_eq!(song.shapes(0, 2).show("G"), "F");
        assert_eq!(song.sounding_key(0).map(Key::name).as_deref(), Some("G"));
        // Written with a capo at the second fret, the G shape sounds as A.
        song.capo = 2;
        assert_eq!(song.shapes(0, 2).show("G"), "G");
        assert_eq!(song.shapes(0, 0).show("G"), "A");
        assert_eq!(song.sounding_key(0).map(Key::name).as_deref(), Some("A"));
    }
}
