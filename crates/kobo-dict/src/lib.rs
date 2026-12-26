#![forbid(unsafe_code)]

//! Offline dictionaries owned by the platform.
//!
//! Dictionaries are UTF-8 TSV files. Comment metadata may precede entries:
//! `# name=Oxford`, `# language=en`, `# priority=10`. Every remaining line is
//! `headword<TAB>definition`. A malformed line costs that line, never the
//! other dictionaries or the reading session.
//!
//! # What is held, and what stays on the card
//!
//! A dictionary used to be parsed into a map of every headword and every
//! definition, each a string of its own, and a file of seven and a half
//! megabytes became about thirty-seven of memory on a reader that has under
//! five hundred for everything. Somebody who looks up a word reads one
//! definition. So what is held for each entry is where its line begins and a
//! short number worked out from its headword, eight bytes in all, sorted by
//! that number. The text stays in the file, and a lookup reads back the few
//! lines whose number matches.
//!
//! Two headwords can share a number, so every line read back is parsed and
//! its headword compared before it is an answer. That check is also what
//! keeps a file somebody wrote over in the middle of a session from
//! answering with the wrong word.

use std::fs;
use std::io::{BufRead as _, BufReader, Seek as _, SeekFrom};
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use unicode_normalization::UnicodeNormalization;

#[cfg(test)]
mod whole_map;

pub const MAX_DICTIONARIES: usize = 32;
pub const MAX_DICTIONARY_BYTES: usize = 8 * 1024 * 1024;
pub const MAX_TOTAL_BYTES: usize = 64 * 1024 * 1024;
pub const MAX_ENTRIES_PER_LOOKUP: usize = 8;
pub const MAX_HEADWORD_BYTES: usize = 128;
pub const MAX_DEFINITION_BYTES: usize = 4_096;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Entry {
    pub dictionary: String,
    pub language: String,
    pub headword: String,
    pub definition: String,
}

/// Where one entry is, and enough of its headword to find it by.
///
/// Ordered by the number first and then by position, so the senses of one
/// headword stay in the order the file gives them.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
struct Place {
    mark: u32,
    /// Where the line begins, in bytes from the start of the file.
    line: u32,
}

/// What reading a dictionary's lines, in order, comes to.
struct Reading {
    name: String,
    language: String,
    priority: i16,
    places: Vec<Place>,
    rejected_lines: usize,
}

impl Reading {
    fn new(fallback_name: &str) -> Self {
        Self {
            name: bounded_label(fallback_name, "Dictionary"),
            language: "und".to_owned(),
            priority: 0,
            places: Vec::new(),
            rejected_lines: 0,
        }
    }

    /// Takes one line, with or without its ending, that begins at `offset`.
    fn take(&mut self, line: &str, offset: usize) {
        let line = without_ending(line);
        if let Some(metadata) = line.strip_prefix('#') {
            self.apply_metadata(metadata.trim());
            return;
        }
        if line.trim().is_empty() {
            return;
        }
        let place = entry_in(line).and_then(|(headword, _)| {
            let key = normalize(headword);
            (!key.is_empty()).then_some(Place {
                mark: mark_of(&key),
                line: u32::try_from(offset).ok()?,
            })
        });
        match place {
            Some(place) => self.places.push(place),
            None => self.rejected_lines += 1,
        }
    }

    fn apply_metadata(&mut self, metadata: &str) {
        let Some((key, value)) = metadata.split_once('=') else {
            return;
        };
        match key.trim() {
            "name" => self.name = bounded_label(value.trim(), &self.name),
            "language" if valid_language(value.trim()) => {
                value.trim().clone_into(&mut self.language);
            }
            "priority" => {
                if let Ok(priority) = value.trim().parse() {
                    self.priority = priority;
                }
            }
            _ => {}
        }
    }

    fn finish(mut self) -> Self {
        self.places.sort_unstable();
        self.places.shrink_to_fit();
        self
    }
}

/// A dictionary read from text that is already in memory, which is how a
/// tool on a computer checks one before it is copied to a reader.
#[derive(Clone, Debug)]
pub struct Dictionary {
    pub name: String,
    pub language: String,
    pub priority: i16,
    places: Vec<Place>,
    text: Arc<str>,
    pub rejected_lines: usize,
}

impl Dictionary {
    #[must_use]
    pub fn from_tsv(fallback_name: &str, source: &str) -> Self {
        let mut reading = Reading::new(fallback_name);
        let mut offset = 0;
        for line in source.split_inclusive('\n') {
            reading.take(line, offset);
            offset += line.len();
        }
        let reading = reading.finish();
        Self {
            name: reading.name,
            language: reading.language,
            priority: reading.priority,
            places: reading.places,
            text: Arc::from(source),
            rejected_lines: reading.rejected_lines,
        }
    }
}

/// What a tool that prepares a dictionary on a computer needs to say about
/// it before it is copied to a reader.
///
/// The reader only ever looks words up, so the entries stay private to the
/// lookup. A command that converts or installs a dictionary has a different
/// question: how much of the file this reader kept. Answering it from here
/// means the count an owner is shown is the count the reader will load, not
/// a second parser's opinion of the same file.
impl Dictionary {
    /// How many entries were kept, counting every sense of a headword.
    #[must_use]
    pub fn len(&self) -> usize {
        self.places.len()
    }

    /// Whether no line of the source was an entry, which is the one thing
    /// [`Index::install`] refuses a dictionary for.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.places.is_empty()
    }

    /// The headwords as they were written, in the order lookups compare them.
    pub fn headwords(&self) -> impl Iterator<Item = &str> {
        let mut words = self
            .places
            .iter()
            .filter_map(|place| {
                let (headword, _) = entry_in(line_at(&self.text, place.line)?)?;
                Some((normalize(headword), place.line, headword))
            })
            .collect::<Vec<_>>();
        words.sort_unstable();
        words.into_iter().map(|(_, _, headword)| headword)
    }
}

/// Where an installed dictionary's lines are read back from.
#[derive(Clone, Debug)]
enum Lines {
    Held(Arc<str>),
    /// The file itself, kept open. A dictionary replaced or removed during a
    /// session goes on answering from the one the session began with, as it
    /// did when all of it was in memory.
    Filed(Arc<Mutex<fs::File>>),
}

#[derive(Clone, Debug)]
struct Installed {
    name: String,
    language: String,
    priority: i16,
    places: Vec<Place>,
    lines: Lines,
}

impl Installed {
    /// Reads the dictionary in `file` a line at a time, so that no more than
    /// its longest line is ever in memory. `None` when any of it is not
    /// UTF-8 or will not be read, which costs the whole dictionary.
    fn from_file(fallback_name: &str, file: fs::File) -> Option<Self> {
        let mut reader = BufReader::with_capacity(64 * 1024, file);
        let mut reading = Reading::new(fallback_name);
        let mut offset = 0;
        let mut line = Vec::new();
        loop {
            line.clear();
            let read = reader.read_until(b'\n', &mut line).ok()?;
            if read == 0 {
                break;
            }
            // A line break is never part of a longer character, so the lines
            // are all UTF-8 exactly when the file is.
            reading.take(std::str::from_utf8(&line).ok()?, offset);
            offset += read;
        }
        let reading = reading.finish();
        Some(Self {
            name: reading.name,
            language: reading.language,
            priority: reading.priority,
            places: reading.places,
            lines: Lines::Filed(Arc::new(Mutex::new(reader.into_inner()))),
        })
    }

    /// The entries whose headword normalizes to `key`, in the order the file
    /// gives them, and no more than `most` of them.
    fn entries(&self, key: &str, most: usize) -> Vec<Entry> {
        let mark = mark_of(key);
        let first = self.places.partition_point(|place| place.mark < mark);
        self.places[first..]
            .iter()
            .take_while(|place| place.mark == mark)
            .filter_map(|place| self.entry(place.line, key))
            .take(most)
            .collect()
    }

    /// The entry on the line that begins at `line`, if it is one for `key`.
    fn entry(&self, line: u32, key: &str) -> Option<Entry> {
        let read;
        let line = match &self.lines {
            Lines::Held(text) => line_at(text, line)?,
            Lines::Filed(file) => {
                read = line_of(&file.lock().unwrap_or_else(PoisonError::into_inner), line)?;
                &read
            }
        };
        let (headword, definition) = entry_in(without_ending(line))?;
        (normalize(headword) == key).then(|| Entry {
            dictionary: self.name.clone(),
            language: self.language.clone(),
            headword: headword.to_owned(),
            definition: definition.to_owned(),
        })
    }
}

/// The line of `text` that begins at `start`, without its ending.
fn line_at(text: &str, start: u32) -> Option<&str> {
    let rest = text.get(usize::try_from(start).ok()?..)?;
    Some(without_ending(rest.split_inclusive('\n').next()?))
}

/// The line of `file` that begins at `start`, with its ending.
fn line_of(mut file: &fs::File, start: u32) -> Option<String> {
    file.seek(SeekFrom::Start(u64::from(start))).ok()?;
    let mut line = Vec::new();
    BufReader::new(file).read_until(b'\n', &mut line).ok()?;
    String::from_utf8(line).ok()
}

fn without_ending(line: &str) -> &str {
    line.strip_suffix('\n')
        .unwrap_or(line)
        .trim_end_matches('\r')
}

/// The headword and definition a line holds, if it is an entry at all.
fn entry_in(line: &str) -> Option<(&str, &str)> {
    let (headword, definition) = line.split_once('\t')?;
    let headword = headword.trim();
    let definition = definition.trim();
    (!headword.is_empty()
        && !definition.is_empty()
        && headword.len() <= MAX_HEADWORD_BYTES
        && definition.len() <= MAX_DEFINITION_BYTES)
        .then_some((headword, definition))
}

/// The number a normalized headword is filed under: FNV-1a, which is short,
/// the same on every machine, and spreads words well enough that two sharing
/// a number are rare. When two do, the headword itself decides.
fn mark_of(key: &str) -> u32 {
    key.bytes().fold(0x811c_9dc5, |mark, byte| {
        (mark ^ u32::from(byte)).wrapping_mul(0x0100_0193)
    })
}

#[derive(Clone, Debug, Default)]
pub struct Index {
    dictionaries: Vec<Installed>,
}

impl Index {
    pub fn install(&mut self, dictionary: Dictionary) -> bool {
        self.add(Installed {
            name: dictionary.name,
            language: dictionary.language,
            priority: dictionary.priority,
            places: dictionary.places,
            lines: Lines::Held(dictionary.text),
        })
    }

    fn add(&mut self, dictionary: Installed) -> bool {
        if self.dictionaries.len() >= MAX_DICTIONARIES || dictionary.places.is_empty() {
            return false;
        }
        self.dictionaries.push(dictionary);
        self.dictionaries.sort_by(|left, right| {
            right
                .priority
                .cmp(&left.priority)
                .then_with(|| left.name.cmp(&right.name))
                .then_with(|| left.language.cmp(&right.language))
        });
        true
    }

    #[must_use]
    pub fn load_directory(path: &Path) -> Self {
        let mut index = Self::default();
        let Ok(entries) = fs::read_dir(path) else {
            return index;
        };
        let mut paths = entries
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|extension| extension == "tsv"))
            .collect::<Vec<_>>();
        paths.sort();
        let mut total = 0usize;
        for path in paths.into_iter().take(MAX_DICTIONARIES) {
            let Ok(metadata) = fs::symlink_metadata(&path) else {
                continue;
            };
            if !metadata.file_type().is_file() {
                continue;
            }
            let Ok(length) = usize::try_from(metadata.len()) else {
                continue;
            };
            if length > MAX_DICTIONARY_BYTES || total.saturating_add(length) > MAX_TOTAL_BYTES {
                continue;
            }
            let name = path
                .file_stem()
                .and_then(|name| name.to_str())
                .unwrap_or("Dictionary");
            let Some(dictionary) = fs::File::open(&path)
                .ok()
                .and_then(|file| Installed::from_file(name, file))
            else {
                continue;
            };
            total += length;
            let _ = index.add(dictionary);
        }
        index
    }

    #[must_use]
    pub fn lookup(&self, word: &str, language: Option<&str>) -> Vec<Entry> {
        let keys = lookup_keys(word);
        let mut found = Vec::new();
        for dictionary in &self.dictionaries {
            if language.is_some_and(|wanted| {
                dictionary.language != "und"
                    && !dictionary.language.eq_ignore_ascii_case(wanted)
                    && !dictionary.language.starts_with(&format!("{wanted}-"))
            }) {
                continue;
            }
            for key in &keys {
                let entries = dictionary.entries(key, MAX_ENTRIES_PER_LOOKUP - found.len());
                if entries.is_empty() {
                    continue;
                }
                found.extend(entries);
                if found.len() >= MAX_ENTRIES_PER_LOOKUP {
                    return found;
                }
                break;
            }
        }
        found
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.dictionaries.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.dictionaries.is_empty()
    }
}

#[must_use]
pub fn normalize(value: &str) -> String {
    let value = value.trim_matches(|character: char| !character.is_alphanumeric());
    // Plain letters are already in the form the long way round would put
    // them in, and nearly every headword of most dictionaries is plain.
    if value.is_ascii() {
        return value.to_ascii_lowercase();
    }
    value.nfkc().flat_map(char::to_lowercase).collect()
}

/// The headwords `word` is looked for under, itself first.
///
/// These are guesses to be tried in turn, and a guess that is not a word is
/// simply not found. The order matters where two of them are: "notes" is
/// from "note" and not from "not", and "hoped" from "hope" and not from
/// "hop", which would have doubled its letter.
fn lookup_keys(word: &str) -> Vec<String> {
    let exact = normalize(word);
    let mut keys = vec![exact.clone()];
    let mut add = |candidate: String| {
        if !candidate.is_empty() && !keys.contains(&candidate) {
            keys.push(candidate);
        }
    };
    let stem = |ending: &str| {
        exact
            .strip_suffix(ending)
            .filter(|stem| stem.chars().count() >= 3)
    };
    for possessive in ["'s", "\u{2019}s"] {
        if let Some(stem) = exact.strip_suffix(possessive) {
            add(stem.to_owned());
        }
    }
    for ending in ["ies", "ied", "ier", "iest"] {
        if let Some(stem) = exact.strip_suffix(ending) {
            add(format!("{stem}y"));
        }
    }
    for ending in ["ing", "ed", "er", "est"] {
        let Some(stem) = stem(ending) else {
            continue;
        };
        let with_e = format!("{stem}e");
        if lost_an_e(stem) {
            add(with_e.clone());
        }
        add(stem.to_owned());
        if let Some(single) = undoubled(stem) {
            add(single.to_owned());
        }
        add(with_e);
    }
    for ending in ["s", "es"] {
        if let Some(stem) = stem(ending) {
            add(stem.to_owned());
        }
    }
    // "goes" and "does", whose words are too short for the rule above.
    if let Some(stem) = exact.strip_suffix("es").filter(|stem| stem.ends_with('o')) {
        add(stem.to_owned());
    }
    keys
}

const fn is_vowel(letter: char) -> bool {
    matches!(letter, 'a' | 'e' | 'i' | 'o' | 'u')
}

/// Whether a stem ends in one vowel and one consonant, as "hop" does. Its
/// last letter would have been doubled before the ending had there been no
/// "e" to lose. The letters that are never doubled say nothing either way.
fn lost_an_e(stem: &str) -> bool {
    let mut letters = stem.chars().rev();
    let (Some(last), Some(vowel)) = (letters.next(), letters.next()) else {
        return false;
    };
    !is_vowel(last)
        && !matches!(last, 'w' | 'x' | 'y')
        && is_vowel(vowel)
        && !letters.next().is_some_and(is_vowel)
}

/// "stop" for "stopp".
fn undoubled(stem: &str) -> Option<&str> {
    let mut letters = stem.char_indices().rev();
    let (at, last) = letters.next()?;
    let (_, before) = letters.next()?;
    (last == before && last.is_alphabetic() && !is_vowel(last)).then(|| &stem[..at])
}

fn bounded_label(value: &str, fallback: &str) -> String {
    let value = value.trim();
    if value.is_empty() || value.len() > 96 {
        fallback.to_owned()
    } else {
        value.to_owned()
    }
}

fn valid_language(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 16
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_normalized_and_inflected_words_are_found_without_a_network() {
        let source = "# name=Pocket English\n# language=en\nCafé\tA small coffee house.\nstory\tAn account of events.\nmake\tTo create.\n";
        let mut index = Index::default();
        assert!(index.install(Dictionary::from_tsv("fallback", source)));
        assert_eq!(index.lookup("CAFÉ!", Some("en"))[0].headword, "Café");
        assert_eq!(index.lookup("stories", Some("en"))[0].headword, "story");
        assert_eq!(index.lookup("making", Some("en"))[0].headword, "make");
    }

    #[test]
    fn a_form_of_a_word_is_found_under_that_word_and_not_under_a_shorter_one() {
        let words = [
            "not", "note", "hop", "hope", "plan", "plane", "stop", "carry", "heron", "box", "sing",
            "happy", "large", "big", "visit", "bus", "go",
        ];
        let source = words.map(|word| word.to_owned() + "\t-\n").concat();
        let mut index = Index::default();
        assert!(index.install(Dictionary::from_tsv("Words", &source)));
        for (form, word) in [
            ("notes", "note"),
            ("planes", "plane"),
            ("plans", "plan"),
            ("hoped", "hope"),
            ("hoping", "hope"),
            ("hopped", "hop"),
            ("stopping", "stop"),
            ("carried", "carry"),
            ("carries", "carry"),
            ("boxes", "box"),
            ("singing", "sing"),
            ("visited", "visit"),
            ("happiest", "happy"),
            ("larger", "large"),
            ("biggest", "big"),
            ("bus", "bus"),
            ("goes", "go"),
            ("heron's", "heron"),
            ("heron\u{2019}s", "heron"),
        ] {
            let found = index.lookup(form, None);
            assert_eq!(
                found.first().map(|entry| entry.headword.as_str()),
                Some(word),
                "{form}"
            );
        }
    }

    #[test]
    fn dictionary_order_is_priority_then_name_and_results_are_bounded() {
        let mut index = Index::default();
        for number in 0..12 {
            let source =
                format!("# name=D{number:02}\n# priority={number}\nword\tDefinition {number}\n");
            assert!(index.install(Dictionary::from_tsv("fallback", &source)));
        }
        let found = index.lookup("word", None);
        assert_eq!(found.len(), MAX_ENTRIES_PER_LOOKUP);
        assert_eq!(found[0].dictionary, "D11");
    }

    #[test]
    fn a_dictionary_says_how_many_entries_it_kept_and_which() {
        let dictionary = Dictionary::from_tsv(
            "Pocket",
            "# name=Pocket\nreader\tOne who reads.\nReader\tA device for reading.\nbroken\nink\tA coloured fluid.\n",
        );
        assert_eq!(dictionary.len(), 3, "both senses of one headword count");
        assert!(!dictionary.is_empty());
        assert_eq!(dictionary.rejected_lines, 1);
        assert_eq!(
            dictionary.headwords().collect::<Vec<_>>(),
            ["ink", "reader", "Reader"]
        );
        assert!(Dictionary::from_tsv("Empty", "# name=Empty\n").is_empty());
    }

    #[test]
    fn malformed_and_oversized_lines_are_isolated() {
        let long = "x".repeat(MAX_DEFINITION_BYTES + 1);
        let dictionary =
            Dictionary::from_tsv("Safe", &format!("broken\ngood\tUseful.\nlarge\t{long}\n"));
        assert_eq!(dictionary.rejected_lines, 2);
        let mut index = Index::default();
        assert!(index.install(dictionary));
        assert_eq!(index.lookup("good", None)[0].definition, "Useful.");
    }

    /// A small generator, so every run asks the same questions and a failure
    /// can be looked at twice.
    struct Dice(u64);

    impl Dice {
        fn roll(&mut self, sides: usize) -> usize {
            self.0 = self
                .0
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            usize::try_from(self.0 >> 33).unwrap_or(0) % sides
        }

        fn pick<'a>(&mut self, from: &[&'a str]) -> &'a str {
            from[self.roll(from.len())]
        }
    }

    const STEMS: [&str; 16] = [
        "read",
        "story",
        "stories",
        "make",
        "caf\u{e9}",
        "cafe\u{301}",
        "CAF\u{c9}",
        "bird's",
        "bird",
        "\u{17f}hip",
        "\u{fb01}re",
        "\u{6f22}\u{5b57}",
        "\u{3a3}\u{3af}\u{3c3}\u{3c5}\u{3c6}\u{3bf}\u{3c2}",
        "12",
        "stra\u{df}e",
        "I\u{307}",
    ];
    const ENDINGS: [&str; 9] = ["", "s", "es", "ed", "ing", "ies", "'s", "y", "e"];

    /// A dictionary with everything a file somebody made can have in it:
    /// several senses, comments between entries, both line endings, blank and
    /// broken lines, padding, and entries over the limits.
    fn written(dice: &mut Dice, lines: usize) -> String {
        let mut text = String::new();
        for number in 0..lines {
            let ending = dice.pick(&["\n", "\n", "\n", "\r\n", "\r\r\n"]);
            let word = format!("{}{}", dice.pick(&STEMS), dice.pick(&ENDINGS));
            let word = match dice.roll(6) {
                0 => word.to_uppercase(),
                1 => format!("({word})"),
                2 => format!("  {word} "),
                _ => word,
            };
            let line = match dice.roll(40) {
                0 => format!("# name=Named {}", dice.roll(4)),
                1 => format!("# priority={}", dice.roll(3)),
                2 => format!(
                    "#language = {}",
                    dice.pick(&["en", "en-GB", "fr", "not a language"])
                ),
                3 => "no tab at all".to_owned(),
                4 => "\tno word".to_owned(),
                5 => format!("{word}\t  "),
                6 => "  \t ".to_owned(),
                7 => "!?\tnothing but marks".to_owned(),
                8 => format!("{}\ttoo long a word", "w".repeat(MAX_HEADWORD_BYTES + 1)),
                9 => format!("{word}\t{}", "d".repeat(MAX_DEFINITION_BYTES + 1)),
                10 => format!(
                    "{word}\t{}{}",
                    " ".repeat(9_000),
                    "d".repeat(MAX_DEFINITION_BYTES)
                ),
                11 => format!("{word}\tsense {number}\twith a tab in it"),
                _ => format!("{word}\tsense {number} \u{2014} \u{e9}"),
            };
            text.push_str(&line);
            text.push_str(ending);
        }
        if dice.roll(2) == 0 {
            // A last line nobody ended.
            text.push_str("bird\tthe last one");
        }
        text
    }

    fn questions() -> Vec<String> {
        let mut words = vec![String::new(), "  ".to_owned(), "nowhere".to_owned()];
        for stem in STEMS {
            for ending in ENDINGS {
                words.push(format!("{stem}{ending}"));
                words.push(format!("\u{201c}{}!\u{201d}", stem.to_uppercase()));
            }
        }
        words
    }

    fn assert_the_same(new: &Index, old: &whole_map::Index, case: &str) {
        for word in questions() {
            for language in [None, Some("en"), Some("EN"), Some("fr"), Some("de")] {
                assert_eq!(
                    new.lookup(&word, language),
                    old.lookup(&word, language),
                    "{case}: {word:?} in {language:?}"
                );
            }
        }
    }

    #[test]
    fn a_lookup_answers_exactly_what_it_did_when_every_definition_was_in_memory() {
        let mut dice = Dice(20_261_223);
        for round in 0..12 {
            let folder =
                std::env::temp_dir().join(format!("kobo-dict-same-{}-{round}", std::process::id()));
            let _ = fs::remove_dir_all(&folder);
            fs::create_dir_all(&folder).expect("a folder");
            let mut held = Index::default();
            let mut old = whole_map::Index::default();
            for number in 0..=dice.roll(5) {
                let lines = [0, 1, 30, 400][dice.roll(4)];
                let text = written(&mut dice, lines);
                fs::write(folder.join(format!("d{number}.tsv")), &text).expect("a dictionary");
                let new = Dictionary::from_tsv("Fallback", &text);
                let map = whole_map::Dictionary::from_tsv("Fallback", &text);
                assert_eq!(new.name, map.name);
                assert_eq!(new.language, map.language);
                assert_eq!(new.priority, map.priority);
                assert_eq!(new.rejected_lines, map.rejected_lines);
                assert_eq!(new.len(), map.len());
                assert!(new.headwords().eq(map.headwords()), "the headwords moved");
                assert_eq!(held.install(new), old.install(map));
            }
            assert_the_same(&held, &old, "held");
            assert_the_same(
                &Index::load_directory(&folder),
                &whole_map::Index::load_directory(&folder),
                "from files",
            );
            let _ = fs::remove_dir_all(&folder);
        }
    }

    #[test]
    fn a_file_that_is_not_all_text_costs_that_dictionary_and_no_other() {
        let folder = std::env::temp_dir().join(format!("kobo-dict-bytes-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).expect("a folder");
        fs::write(folder.join("a.tsv"), b"word\tgood\nother\tbad \xff\n").expect("a file");
        fs::write(folder.join("b.tsv"), "word\tfrom the second\n").expect("a file");
        let index = Index::load_directory(&folder);
        assert_eq!(index.len(), 1);
        assert_eq!(index.lookup("word", None)[0].definition, "from the second");
        let _ = fs::remove_dir_all(&folder);
    }

    #[test]
    fn a_dictionary_written_over_during_a_session_never_answers_with_the_wrong_word() {
        let folder = std::env::temp_dir().join(format!("kobo-dict-over-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).expect("a folder");
        let file = folder.join("a.tsv");
        fs::write(&file, "bird\tIt flies.\nfish\tIt swims.\n").expect("a file");
        let index = Index::load_directory(&folder);
        fs::write(&file, "x\ty\nmoss\tIt sits.\nfishes\tThey swim.\n").expect("over it");
        assert!(index.lookup("bird", None).is_empty());
        assert!(index.lookup("fish", None).is_empty());
        let _ = fs::remove_dir_all(&folder);
    }

    /// Two headwords that share the number they are filed under, found by
    /// search: the case the comparison on every line read back is there for.
    #[test]
    fn two_words_filed_under_one_number_are_still_two_words() {
        let mut seen = std::collections::HashMap::new();
        let (one, two) = (0_u32..)
            .find_map(|number| {
                let word = format!("w{number}");
                seen.insert(mark_of(&word), word.clone())
                    .map(|earlier| (earlier, word))
            })
            .expect("two words with one number");
        let mut index = Index::default();
        assert!(index.install(Dictionary::from_tsv(
            "Same",
            &format!("{one}\tthe first\n{two}\tthe second\n{one}\tthe first again\n"),
        )));
        let said = |word: &str| {
            index
                .lookup(word, None)
                .into_iter()
                .map(|entry| entry.definition)
                .collect::<Vec<_>>()
        };
        assert_eq!(said(&one), ["the first", "the first again"]);
        assert_eq!(said(&two), ["the second"]);
    }
}
