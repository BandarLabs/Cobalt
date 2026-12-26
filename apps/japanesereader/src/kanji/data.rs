//! The kanji, their parts and their words, as `make/kanji.py` wrote them.

use crate::say;
use std::collections::HashMap;

static KANJI: &str = include_str!("../../data/kanji.txt");
static WORDS: &str = include_str!("../../data/words.txt");
static PARTS: &str = include_str!("../../data/parts.txt");

/// A point of a stroke, in tenths of a unit on a square of 1,090.
pub type Point = (f32, f32);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Kanji {
    pub letter: char,
    /// How often it is met: 1 for the commonest.
    pub rank: u32,
    pub meanings: &'static str,
    /// The reading that came from Chinese, in katakana.
    pub on: &'static str,
    /// The Japanese reading, in hiragana.
    pub kun: &'static str,
    /// The parts it is made of, as they are drawn in it.
    pub parts: &'static str,
    /// Every part inside it, each by the kanji it is a form of.
    inside: &'static str,
    strokes: &'static str,
}

impl Kanji {
    fn read(line: &'static str) -> Option<Self> {
        let mut fields = line.split('\t');
        let mut next = || fields.next();
        Some(Self {
            letter: next()?.chars().next()?,
            rank: next()?.parse().ok()?,
            meanings: next()?,
            on: next()?,
            kun: next()?,
            parts: next()?,
            inside: next()?,
            strokes: next().filter(|strokes| !strokes.is_empty())?,
        })
    }

    /// The first meaning, for a title or a tile.
    pub fn name(&self) -> &'static str {
        first(self.meanings)
    }

    pub fn stroke_count(&self) -> usize {
        self.strokes.split(';').count()
    }

    /// The strokes in the order they are written, each as cubic curves: a
    /// start and then three points for each curve.
    pub fn strokes(&self) -> Vec<Vec<Point>> {
        self.strokes
            .split(';')
            .map(|stroke| {
                let numbers: Vec<f32> = stroke
                    .split(' ')
                    .filter_map(|number| number.parse().ok())
                    .collect();
                numbers
                    .chunks_exact(2)
                    .map(|pair| (pair[0], pair[1]))
                    .collect()
            })
            .collect()
    }
}

fn first(meanings: &'static str) -> &'static str {
    meanings.split(';').next().unwrap_or(meanings)
}

/// A part of a kanji: the shape drawn, the kanji it stands for, its meaning.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Part {
    pub shape: char,
    pub form: char,
    meaning: &'static str,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Word {
    pub written: &'static str,
    pub read: &'static str,
    pub meaning: &'static str,
}

#[derive(Clone, Debug)]
pub struct Book {
    pub kanji: Vec<Kanji>,
    places: HashMap<char, usize>,
    parts: HashMap<char, Part>,
    words: Vec<&'static str>,
}

impl Default for Book {
    fn default() -> Self {
        let kanji: Vec<Kanji> = KANJI.lines().skip(1).filter_map(Kanji::read).collect();
        let places = kanji
            .iter()
            .enumerate()
            .map(|(at, kanji)| (kanji.letter, at))
            .collect();
        let parts = PARTS
            .lines()
            .filter_map(|line| {
                let mut fields = line.split('\t');
                let shape = fields.next()?.chars().next()?;
                let form = fields.next()?.chars().next()?;
                Some((
                    shape,
                    Part {
                        shape,
                        form,
                        meaning: fields.next()?,
                    },
                ))
            })
            .collect();
        Self {
            kanji,
            places,
            parts,
            words: WORDS.lines().skip(1).collect(),
        }
    }
}

impl Book {
    /// The place of a kanji in the order they are learned.
    pub fn place(&self, letter: char) -> Option<usize> {
        self.places.get(&letter).copied()
    }

    /// The words that use a kanji.
    pub fn words(&self, at: usize) -> Vec<Word> {
        self.words
            .get(at)
            .into_iter()
            .flat_map(|line| line.split('\t'))
            .filter_map(|word| {
                let mut fields = word.split('|');
                Some(Word {
                    written: fields.next().filter(|word| !word.is_empty())?,
                    read: fields.next()?,
                    meaning: fields.next()?,
                })
            })
            .collect()
    }

    /// The kanji a part is looked up by, which is the part itself unless it
    /// is a form of one: the left of 体 is 人.
    pub fn form(&self, shape: char) -> char {
        self.parts.get(&shape).map_or(shape, |part| part.form)
    }

    pub fn part_meaning(&self, shape: char) -> &'static str {
        if let Some(part) = self.parts.get(&shape) {
            return first(part.meaning);
        }
        self.place(shape)
            .map_or("", |place| self.kanji[place].name())
    }

    /// The kanji that have a part in them, in the order they are learned.
    pub fn with_part(&self, form: char) -> Vec<usize> {
        self.kanji
            .iter()
            .enumerate()
            .filter(|(_, kanji)| kanji.inside.contains(form))
            .map(|(at, _)| at)
            .collect()
    }

    /// The parts met in at least three of the kanji, the most used first.
    pub fn common_parts(&self) -> Vec<char> {
        let mut counts: HashMap<char, usize> = HashMap::new();
        for part in self.kanji.iter().flat_map(|kanji| kanji.inside.chars()) {
            *counts.entry(part).or_default() += 1;
        }
        let mut parts: Vec<(usize, char)> = counts
            .into_iter()
            .filter(|(_, count)| *count >= 3)
            .map(|(part, count)| (count, part))
            .collect();
        parts.sort_by(|one, other| other.0.cmp(&one.0).then(one.1.cmp(&other.1)));
        parts.into_iter().map(|(_, part)| part).collect()
    }
}

/// The days the two dictionaries were made, as a person writes them: first
/// the one of kanji, then the one of words.
pub fn dates() -> (String, String) {
    (say::date_of(KANJI), say::date_of(WORDS))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_stories_and_the_kanji_have_their_words_from_one_dictionary() {
        assert_eq!(dates().1, crate::dictionary::date());
    }

    #[test]
    fn every_kanji_reads_and_has_strokes_a_meaning_and_a_word() {
        let book = Book::default();
        assert_eq!(book.kanji.len(), 1_000);
        assert_eq!(KANJI.lines().count(), 1_001);
        for (at, kanji) in book.kanji.iter().enumerate() {
            assert!(!kanji.meanings.is_empty(), "{}", kanji.letter);
            assert!(!kanji.on.is_empty() || !kanji.kun.is_empty());
            assert!(!book.words(at).is_empty(), "{}", kanji.letter);
            let strokes = kanji.strokes();
            assert_eq!(strokes.len(), kanji.stroke_count());
            for stroke in strokes {
                assert!(stroke.len() >= 4 && stroke.len() % 3 == 1);
                assert!(stroke
                    .iter()
                    .all(|(x, y)| (0.0..=1_090.0).contains(x) && (0.0..=1_090.0).contains(y)));
            }
        }
    }

    #[test]
    fn the_kanji_are_the_thousand_commonest() {
        let book = Book::default();
        let mut ranks: Vec<u32> = book.kanji.iter().map(|kanji| kanji.rank).collect();
        ranks.sort_unstable();
        assert!(ranks.iter().copied().eq(1..=1_000));
    }

    #[test]
    fn every_part_comes_before_the_kanji_made_of_it() {
        let book = Book::default();
        for (at, kanji) in book.kanji.iter().enumerate() {
            for part in kanji.inside.chars() {
                if let Some(place) = book.place(part) {
                    assert!(place < at, "{part} in {}", kanji.letter);
                }
            }
        }
    }

    #[test]
    fn every_part_has_a_meaning() {
        let book = Book::default();
        for kanji in &book.kanji {
            for part in kanji.parts.chars().chain(kanji.inside.chars()) {
                assert!(!book.part_meaning(part).is_empty(), "{part}");
            }
        }
    }

    #[test]
    fn a_form_of_a_kanji_leads_to_the_kanji() {
        let book = Book::default();
        assert_eq!(book.form('亻'), '人');
        assert_eq!(book.form('口'), '口');
        assert!(book.with_part('人').len() > 100);
        let parts = book.common_parts();
        assert_eq!(parts[0], '口');
        assert!(parts.len() > 150);
    }

    #[test]
    fn the_strokes_of_a_common_kanji_are_as_many_as_a_school_counts() {
        let book = Book::default();
        for (letter, count) in [('日', 4), ('人', 2), ('国', 8), ('語', 14), ('四', 5)] {
            let at = book.place(letter).expect("a common kanji");
            assert_eq!(book.kanji[at].stroke_count(), count, "{letter}");
        }
    }

    #[test]
    fn a_damaged_line_is_no_kanji() {
        for line in [
            "",
            "日",
            "日\tone\tday\t\t\t\t\t0 0",
            "日\t1\tday\tニチ\tひ\t\t\t",
        ] {
            assert_eq!(Kanji::read(line), None, "{line}");
        }
    }
}
