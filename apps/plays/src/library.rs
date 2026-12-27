//! The plays that can be opened: six that are on the reader from the start
//! and the rest, which are fetched when they are first opened.
//!
//! What is said about a play here, from who is in it to how long it takes,
//! was counted by `make/check.rs`, which reads each one with the same rules
//! the app uses. A play is on the list only if it came through whole.
//!
//! `library.txt` is one line for each thing, with tabs between its fields:
//!
//! ```text
//! play     id file title author translator kind verse acts words size from to
//! bytes    first-byte length          where the play is in its file
//! same     name name-to-keep
//! who      name speeches words sex about
//! pair     first-byte last-byte who who words scene
//! long     first-byte last-byte who words scene opening-words
//! ```

use crate::finds::minutes;
use std::sync::OnceLock;

/// What sort of play it is, by the word on its own title page or, where that
/// has none, by how it is always spoken of.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Kind {
    Tragedy,
    Comedy,
    History,
    Drama,
}

/// Who a part was written for, where the list of persons or the words of the
/// play say so.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Sex {
    Man,
    Woman,
    /// A messenger, a voice, a spirit: anybody can play it.
    Any,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Person {
    pub name: &'static str,
    pub about: &'static str,
    pub sex: Sex,
    pub speeches: u32,
    pub words: u32,
}

/// A stretch where only two people speak.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Scene {
    pub start: u32,
    pub end: u32,
    pub who: [usize; 2],
    pub words: u32,
    pub place: &'static str,
}

/// A long speech.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Speech {
    pub start: u32,
    pub end: u32,
    pub who: usize,
    pub words: u32,
    pub place: &'static str,
    pub opening: &'static str,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Play {
    pub id: &'static str,
    /// Its number at Project Gutenberg.
    pub file: u32,
    pub title: &'static str,
    pub author: &'static str,
    pub translator: &'static str,
    pub kind: Kind,
    pub in_verse: bool,
    pub acts: u32,
    /// The words said aloud.
    pub words: u32,
    /// The length of the text the rules make, which is what places in it are
    /// counted in.
    pub size: u32,
    pub from: &'static str,
    pub to: &'static str,
    /// Where the play begins in its file, and how much there is of it.
    pub first_byte: u32,
    pub bytes: u32,
    pub same: Vec<(&'static str, &'static str)>,
    pub persons: Vec<Person>,
    pub scenes: Vec<Scene>,
    pub speeches: Vec<Speech>,
}

impl Play {
    pub fn minutes(&self) -> u32 {
        minutes(self.words)
    }

    /// Men, women, and parts anybody can play. Somebody with one speech in
    /// the whole play is not counted: another of the company says it.
    pub fn company(&self) -> [usize; 3] {
        let of = |sex: Sex| {
            self.persons
                .iter()
                .filter(|person| person.sex == sex && person.speeches > 1)
                .count()
        };
        [of(Sex::Man), of(Sex::Woman), of(Sex::Any)]
    }

    /// The name the text is kept under on the shelf.
    pub fn shelf_name(&self) -> String {
        format!("play-{}", self.id)
    }
}

/// Every play, in the order of the file: by author and then by title.
pub fn all() -> &'static [Play] {
    static ALL: OnceLock<Vec<Play>> = OnceLock::new();
    ALL.get_or_init(|| decode(include_str!("library.txt")))
}

pub fn find(id: &str) -> Option<&'static Play> {
    all().iter().find(|play| play.id == id)
}

/// The part of a name a list is ordered by: Shaw, Chekhov, von Goethe.
pub fn surname(author: &str) -> &str {
    let first = author.split(" and ").next().unwrap_or(author);
    // "Serafín and Joaquín Álvarez Quintero" have their name at the end.
    let first = if first.contains(' ') { first } else { author };
    // A Spanish name goes by the first of its two family names.
    for family in ["Calderón de la Barca", "Álvarez Quintero"] {
        if let Some(at) = first.find(family) {
            return &first[at..];
        }
    }
    for particle in [" von ", " de la ", " Le "] {
        if let Some(at) = first.find(particle) {
            return first[at..].trim_start_matches(particle).trim();
        }
    }
    first.rsplit(' ').next().unwrap_or(first)
}

fn decode(text: &'static str) -> Vec<Play> {
    let mut plays: Vec<Play> = Vec::new();
    for line in text.lines() {
        let mut fields = line.split('\t');
        let kind = fields.next().unwrap_or_default();
        let mut next = || fields.next().unwrap_or_default();
        if kind == "play" {
            plays.push(Play {
                id: next(),
                file: number(next()),
                title: next(),
                author: next(),
                translator: next(),
                kind: match next() {
                    "T" => Kind::Tragedy,
                    "C" => Kind::Comedy,
                    "H" => Kind::History,
                    _ => Kind::Drama,
                },
                in_verse: next() == "verse",
                acts: number(next()),
                words: number(next()),
                size: number(next()),
                from: next(),
                to: next(),
                first_byte: 0,
                bytes: 0,
                same: Vec::new(),
                persons: Vec::new(),
                scenes: Vec::new(),
                speeches: Vec::new(),
            });
            continue;
        }
        let Some(play) = plays.last_mut() else {
            continue;
        };
        match kind {
            "bytes" => {
                play.first_byte = number(next());
                play.bytes = number(next());
            }
            "same" => play.same.push((next(), next())),
            "who" => play.persons.push(Person {
                name: next(),
                speeches: number(next()),
                words: number(next()),
                sex: match next() {
                    "m" => Sex::Man,
                    "w" => Sex::Woman,
                    _ => Sex::Any,
                },
                about: next(),
            }),
            "pair" => play.scenes.push(Scene {
                start: number(next()),
                end: number(next()),
                who: [index(next()), index(next())],
                words: number(next()),
                place: next(),
            }),
            "long" => play.speeches.push(Speech {
                start: number(next()),
                end: number(next()),
                who: index(next()),
                words: number(next()),
                place: next(),
                opening: next(),
            }),
            _ => {}
        }
    }
    plays
}

fn number(field: &str) -> u32 {
    field.parse().unwrap_or(0)
}

fn index(field: &str) -> usize {
    field.parse().unwrap_or(0)
}
