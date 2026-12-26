//! The entries of the words in the stories, as `make/make.py` wrote them.

use kobo_gloss::Sense;

static FILE: &str = include_str!("../data/entries.txt");

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Entry {
    pub head: &'static str,
    /// In kana. Empty where the headword is in kana already.
    pub reading: &'static str,
    /// The kanji of a word that is usually written in kana.
    pub kanji: &'static str,
    pub senses: Vec<Sense<'static>>,
}

impl Entry {
    fn read(line: &'static str) -> Option<Self> {
        let mut fields = line.split('\t');
        let head = fields.next().filter(|head| !head.is_empty())?;
        let (reading, kanji) = (fields.next()?, fields.next()?);
        let senses = fields
            .map(|sense| {
                let (kind, meaning) = sense.split_once('|')?;
                Some(Sense { kind, meaning })
            })
            .collect::<Option<Vec<_>>>()?;
        Some(Self {
            head,
            reading,
            kanji,
            senses,
        })
    }

    /// What stands beside the headword: its reading, or its kanji in the
    /// brackets a Japanese dictionary puts them in.
    pub fn beside(&self) -> String {
        if self.kanji.is_empty() {
            self.reading.to_owned()
        } else {
            format!("\u{3010}{}\u{3011}", self.kanji)
        }
    }

    /// The first meaning, for a line of a list.
    pub fn gist(&self) -> &'static str {
        self.senses.first().map_or("", |sense| sense.meaning)
    }
}

/// The dictionary. Only where each line starts is kept: a page of a story
/// opens one entry of four thousand.
#[derive(Clone, Debug)]
pub struct Dictionary {
    lines: Vec<&'static str>,
}

impl Default for Dictionary {
    fn default() -> Self {
        Self {
            lines: FILE.lines().skip(1).collect(),
        }
    }
}

impl Dictionary {
    pub fn entry(&self, number: u32) -> Option<Entry> {
        self.lines
            .get(usize::try_from(number).ok()?)
            .and_then(|line| Entry::read(line))
    }

    #[cfg(test)]
    pub fn count(&self) -> usize {
        self.lines.len()
    }
}

/// The day the dictionary was made, as a person writes it.
pub fn date() -> String {
    crate::say::date_of(FILE)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_entry_reads_and_has_a_meaning() {
        let dictionary = Dictionary::default();
        assert!(dictionary.count() > 4_000);
        for number in 0..dictionary.count() {
            let entry = dictionary
                .entry(u32::try_from(number).expect("a small number"))
                .unwrap_or_else(|| panic!("line {number} does not read"));
            assert!(!entry.gist().is_empty(), "{}", entry.head);
        }
        assert_eq!(dictionary.entry(u32::MAX), None);
    }

    #[test]
    fn a_word_in_kana_shows_its_kanji_in_brackets() {
        let entry = Entry::read("わかる\t\t分かる\tgodan verb|to understand").expect("an entry");
        assert_eq!(entry.beside(), "【分かる】");
        let entry = Entry::read("狐\tきつね\t\tnoun|fox").expect("an entry");
        assert_eq!(entry.beside(), "きつね");
    }

    #[test]
    fn a_damaged_entry_is_no_entry() {
        for line in ["", "狐", "狐\tきつね", "狐\tきつね\t\tfox"] {
            assert_eq!(Entry::read(line), None, "{line}");
        }
    }

    #[test]
    fn the_date_of_the_dictionary_is_written_out() {
        assert!(date().chars().next().is_some_and(|c| c.is_ascii_digit()));
        assert!(!date().contains('-'));
    }
}
