//! The ten stories, in the order they are listed: shorter and plainer ones
//! first.

use crate::dictionary::Dictionary;
use kobo_gloss::Paragraph;

pub struct Bundled {
    pub id: &'static str,
    file: &'static str,
}

macro_rules! story {
    ($id:literal) => {
        Bundled {
            id: $id,
            file: include_str!(concat!("../data/stories/", $id, ".txt")),
        }
    };
}

pub static STORIES: [Bundled; 10] = [
    story!("tebukuro"),
    story!("yamanashi"),
    story!("gon"),
    story!("ryoriten"),
    story!("budo"),
    story!("kumo"),
    story!("torokko"),
    story!("yume"),
    story!("lemon"),
    story!("takasebune"),
];

/// What is known of a story before it is opened.
#[derive(Clone, Debug, Default)]
pub struct Card {
    pub title: Paragraph,
    pub english: &'static str,
    pub author: &'static str,
    pub years: &'static str,
    pub printed: &'static str,
    /// In characters, readings and spaces not counted.
    pub length: u32,
    /// What the library it is from says of the printed book and of the people
    /// who typed and checked it.
    pub sources: Vec<&'static str>,
}

/// Where a kanji is met in a story.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Met {
    /// The place of the story in the list.
    pub story: usize,
    pub count: usize,
    /// The first place it stands at: a paragraph, a byte of it, and the word
    /// there if that word can be looked up.
    pub paragraph: usize,
    pub byte: usize,
    pub word: Option<usize>,
    /// That word, as the dictionary has it where it has it with this kanji,
    /// and otherwise as printed.
    pub written: String,
}

/// Every story a kanji is in. The files are searched as they stand: a story
/// has one line for each paragraph, and only the line that is wanted is read.
pub fn met(letter: char, dictionary: &Dictionary) -> Vec<Met> {
    STORIES
        .iter()
        .enumerate()
        .filter_map(|(at, story)| story.met(at, letter, dictionary))
        .collect()
}

impl Bundled {
    /// The paragraphs as they are stored, after the lines about the story.
    fn told(&self) -> &'static str {
        self.file.split_once("\n---\n").map_or("", |(_, told)| told)
    }

    fn met(&self, story: usize, letter: char, dictionary: &Dictionary) -> Option<Met> {
        // Readings are in kana, so a kanji is found only where it is printed.
        let count = self.told().matches(letter).count();
        let mut first = None;
        for (at, line) in self.told().lines().enumerate() {
            if !line.contains(letter) {
                continue;
            }
            let Some(paragraph) = Paragraph::read(line) else {
                continue;
            };
            let found = paragraph
                .words
                .iter()
                .position(|word| paragraph.word(word).contains(letter));
            if let Some(at_word) = found {
                let word = &paragraph.words[at_word];
                let written = word
                    .entries
                    .iter()
                    .filter_map(|number| dictionary.entry(*number))
                    .find(|entry| entry.head.contains(letter))
                    .map_or(paragraph.word(word), |entry| entry.head)
                    .to_owned();
                return Some(Met {
                    story,
                    count,
                    paragraph: at,
                    byte: word.start,
                    word: Some(at_word),
                    written,
                });
            }
            // In a name the dictionary does not have, which stands until it
            // is found in a word.
            if first.is_none() {
                first = paragraph.text.find(letter).map(|byte| Met {
                    story,
                    count,
                    paragraph: at,
                    byte,
                    word: None,
                    written: letter.to_string(),
                });
            }
        }
        first
    }

    pub fn card(&self) -> Card {
        let mut card = Card::default();
        for line in self.file.lines().take_while(|line| *line != "---") {
            let Some((name, value)) = line.split_once(' ') else {
                continue;
            };
            match name {
                // The title is stored as a line of the text is, without the
                // mark in front that says what kind of paragraph it is.
                "title" => card.title = Paragraph::read(&format!("0{value}")).unwrap_or_default(),
                "english" => card.english = value,
                "author" => card.author = value,
                "years" => card.years = value,
                "printed" => card.printed = value,
                "length" => card.length = value.parse().unwrap_or(0),
                "source" => card.sources.push(value),
                _ => {}
            }
        }
        card
    }

    pub fn paragraphs(&self) -> Vec<Paragraph> {
        self.told().lines().filter_map(Paragraph::read).collect()
    }
}

/// The place of a story in the list.
pub fn find(id: &str) -> Option<usize> {
    STORIES.iter().position(|story| story.id == id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kobo_gloss::Kind;

    #[test]
    fn every_story_has_a_title_an_author_and_its_source() {
        for story in &STORIES {
            let card = story.card();
            assert!(!card.title.text.is_empty(), "{}", story.id);
            assert!(!card.english.is_empty() && !card.author.is_empty());
            assert!(card.printed.parse::<u32>().is_ok_and(|year| year < 1950));
            assert!(card.length > 2_000, "{}", story.id);
            assert!(
                card.sources.iter().any(|line| line.contains("青空文庫")),
                "{}",
                story.id
            );
        }
    }

    #[test]
    fn no_line_of_a_story_is_lost_and_every_word_has_its_entry() {
        let dictionary = Dictionary::default();
        for story in &STORIES {
            let stored = story
                .file
                .lines()
                .skip_while(|line| *line != "---")
                .skip(1)
                .count();
            let paragraphs = story.paragraphs();
            assert_eq!(paragraphs.len(), stored, "{}", story.id);
            assert!(paragraphs
                .iter()
                .any(|paragraph| paragraph.kind == Kind::Body));
            for word in paragraphs.iter().flat_map(|paragraph| &paragraph.words) {
                assert!(!word.entries.is_empty());
                for number in &word.entries {
                    assert!(dictionary.entry(*number).is_some(), "{} {number}", story.id);
                }
            }
        }
    }

    #[test]
    fn a_kanji_is_found_where_it_first_stands_and_counted() {
        let dictionary = Dictionary::default();
        let found = met('狐', &dictionary);
        let gon = found
            .iter()
            .find(|met| STORIES[met.story].id == "gon")
            .expect("a fox in the story of a fox");
        let paragraphs = STORIES[gon.story].paragraphs();
        let count: usize = paragraphs
            .iter()
            .map(|paragraph| paragraph.text.matches('狐').count())
            .sum();
        assert_eq!(gon.count, count);
        let word = &paragraphs[gon.paragraph].words[gon.word.expect("a word")];
        assert_eq!(word.start, gon.byte);
        assert!(paragraphs[gon.paragraph].word(word).contains('狐'));
        assert!(gon.written.contains('狐'));
        assert!(met('鼈', &dictionary).is_empty());
    }

    #[test]
    fn what_is_said_of_every_kanji_taught_is_so() {
        let dictionary = Dictionary::default();
        let told: Vec<Vec<Paragraph>> = STORIES.iter().map(Bundled::paragraphs).collect();
        let book = crate::kanji::data::Book::default();
        let mut found_at_all = 0;
        for kanji in &book.kanji {
            let found = met(kanji.letter, &dictionary);
            found_at_all += usize::from(!found.is_empty());
            for met in found {
                let paragraph = &told[met.story][met.paragraph];
                assert!(paragraph.text[met.byte..].contains(kanji.letter));
                assert!(met.count > 0 && met.written.contains(kanji.letter));
            }
        }
        // The README says so.
        assert_eq!(found_at_all, 769);
    }
}
