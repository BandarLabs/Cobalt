#![forbid(unsafe_code)]

//! Offline dictionaries owned by the platform.
//!
//! Dictionaries are UTF-8 TSV files. Comment metadata may precede entries:
//! `# name=Oxford`, `# language=en`, `# priority=10`. Every remaining line is
//! `headword<TAB>definition`. A malformed line costs that line, never the
//! other dictionaries or the reading session.
//!
//! A dictionary too large to hold in memory is a sorted `.cdict` file,
//! looked up where it lies; see [`sorted`].

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use unicode_normalization::UnicodeNormalization;

pub mod sorted;
#[cfg(feature = "stardict")]
pub mod stardict;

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

#[derive(Clone, Debug, Eq, PartialEq)]
struct StoredEntry {
    headword: String,
    definition: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Dictionary {
    pub name: String,
    pub language: String,
    pub priority: i16,
    entries: Entries,
    pub rejected_lines: usize,
}

/// Where a dictionary's entries are: read into memory, or on disk.
#[derive(Clone, Debug, Eq, PartialEq)]
enum Entries {
    Memory(BTreeMap<String, Vec<StoredEntry>>),
    Disk(sorted::Sorted),
}

impl Dictionary {
    #[must_use]
    pub fn from_tsv(fallback_name: &str, source: &str) -> Self {
        let mut dictionary = Self {
            name: bounded_label(fallback_name, "Dictionary"),
            language: "und".to_owned(),
            priority: 0,
            entries: Entries::Memory(BTreeMap::new()),
            rejected_lines: 0,
        };
        let mut entries = BTreeMap::<String, Vec<StoredEntry>>::new();
        for line in source.lines() {
            let line = line.trim_end_matches('\r');
            if let Some(metadata) = line.strip_prefix('#') {
                dictionary.apply_metadata(metadata.trim());
                continue;
            }
            if line.trim().is_empty() {
                continue;
            }
            let Some((headword, definition)) = line.split_once('\t') else {
                dictionary.rejected_lines += 1;
                continue;
            };
            let headword = headword.trim();
            let definition = definition.trim();
            if headword.is_empty()
                || definition.is_empty()
                || headword.len() > MAX_HEADWORD_BYTES
                || definition.len() > MAX_DEFINITION_BYTES
            {
                dictionary.rejected_lines += 1;
                continue;
            }
            let key = normalize(headword);
            if key.is_empty() {
                dictionary.rejected_lines += 1;
                continue;
            }
            entries.entry(key).or_default().push(StoredEntry {
                headword: headword.to_owned(),
                definition: definition.to_owned(),
            });
        }
        dictionary.entries = Entries::Memory(entries);
        dictionary
    }

    /// A `.cdict` file, looked up on disk. `None` when it is not one.
    #[must_use]
    pub fn open_sorted(path: &Path) -> Option<Self> {
        let (found, metadata) = sorted::Sorted::open(path)?;
        let fallback = path
            .file_stem()
            .and_then(|name| name.to_str())
            .unwrap_or("Dictionary");
        let mut dictionary = Self {
            name: bounded_label(fallback, "Dictionary"),
            language: "und".to_owned(),
            priority: 0,
            entries: Entries::Disk(found),
            rejected_lines: 0,
        };
        for said in &metadata {
            dictionary.apply_metadata(said);
        }
        Some(dictionary)
    }

    /// The headwords and definitions under one normalized key.
    fn find(&self, key: &str) -> Vec<(String, String)> {
        match &self.entries {
            Entries::Memory(entries) => entries
                .get(key)
                .into_iter()
                .flatten()
                .map(|entry| (entry.headword.clone(), entry.definition.clone()))
                .collect(),
            Entries::Disk(found) => found.find(key, MAX_ENTRIES_PER_LOOKUP),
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
        match &self.entries {
            Entries::Memory(entries) => entries.values().map(Vec::len).sum(),
            Entries::Disk(found) => found.entries,
        }
    }

    /// Whether no line of the source was an entry, which is the one thing
    /// [`Index::install`] refuses a dictionary for.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The headwords as they were written, in the order lookups compare them.
    /// None for one on disk, which is never read whole.
    pub fn headwords(&self) -> impl Iterator<Item = &str> {
        let entries = match &self.entries {
            Entries::Memory(entries) => Some(entries),
            Entries::Disk(_) => None,
        };
        entries
            .into_iter()
            .flat_map(BTreeMap::values)
            .flatten()
            .map(|entry| entry.headword.as_str())
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Index {
    dictionaries: Vec<Dictionary>,
}

impl Index {
    pub fn install(&mut self, dictionary: Dictionary) -> bool {
        if self.dictionaries.len() >= MAX_DICTIONARIES || dictionary.is_empty() {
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
            // A file being written beside them is hidden until it is whole.
            .filter(|path| {
                !path
                    .file_name()
                    .is_some_and(|name| name.to_string_lossy().starts_with('.'))
            })
            .filter(|path| {
                path.extension()
                    .is_some_and(|extension| extension == "tsv" || extension == sorted::EXTENSION)
            })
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
            // One on disk costs no memory, so the limits on what is read
            // into it do not apply.
            if path
                .extension()
                .is_some_and(|extension| extension == sorted::EXTENSION)
            {
                if let Some(dictionary) = Dictionary::open_sorted(&path) {
                    let _ = index.install(dictionary);
                }
                continue;
            }
            let Ok(length) = usize::try_from(metadata.len()) else {
                continue;
            };
            if length > MAX_DICTIONARY_BYTES || total.saturating_add(length) > MAX_TOTAL_BYTES {
                continue;
            }
            let Ok(source) = fs::read_to_string(&path) else {
                continue;
            };
            total += length;
            let name = path
                .file_stem()
                .and_then(|name| name.to_str())
                .unwrap_or("Dictionary");
            let _ = index.install(Dictionary::from_tsv(name, &source));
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
                let entries = dictionary.find(key);
                if entries.is_empty() {
                    continue;
                }
                for (headword, definition) in entries {
                    found.push(Entry {
                        dictionary: dictionary.name.clone(),
                        language: dictionary.language.clone(),
                        headword,
                        definition,
                    });
                    if found.len() >= MAX_ENTRIES_PER_LOOKUP {
                        return found;
                    }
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
    value
        .trim_matches(|character: char| !character.is_alphanumeric())
        .nfkc()
        .flat_map(char::to_lowercase)
        .collect()
}

fn lookup_keys(word: &str) -> Vec<String> {
    let exact = normalize(word);
    let mut keys = vec![exact.clone()];
    let mut add = |candidate: String| {
        if !candidate.is_empty() && !keys.contains(&candidate) {
            keys.push(candidate);
        }
    };
    // An elided article or preposition, as in `l'home`, `d'aigua` or
    // `qu'il`: the word is what follows it.
    if let Some((before, after)) = exact.split_once(['\'', '\u{2019}']) {
        if (1..=3).contains(&before.chars().count()) && after.chars().count() >= 2 {
            add(after.to_owned());
        }
    }
    if let Some(stem) = exact.strip_suffix("'s") {
        add(stem.to_owned());
    }
    if let Some(stem) = exact.strip_suffix("ies") {
        add(format!("{stem}y"));
    }
    for suffix in ["ing", "ed", "es", "s"] {
        if let Some(stem) = exact
            .strip_suffix(suffix)
            .filter(|stem| stem.chars().count() >= 3)
        {
            add(stem.to_owned());
            if matches!(suffix, "ing" | "ed") {
                add(format!("{stem}e"));
            }
        }
    }
    keys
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
        let mut index = Index::default();
        assert!(index.install(Dictionary::from_tsv("Català", "home\tÉsser humà.\n")));
        assert_eq!(index.lookup("l\u{2019}home", None)[0].headword, "home");
        assert_eq!(index.lookup("L'home,", None)[0].headword, "home");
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
}
