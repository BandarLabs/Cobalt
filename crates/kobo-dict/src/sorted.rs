//! Dictionaries looked up on disk, for those too large to hold in memory.
//!
//! A whole language from Wiktionary is hundreds of megabytes, more than the
//! reader could keep in memory beside everything else. A `.cdict` file is
//! read where it lies instead: metadata lines beginning with `#`, then one
//! line per entry, `key<TAB>headword<TAB>definition`, sorted by key byte for
//! byte. The key is the headword as [`crate::normalize`] makes it, so a
//! lookup finds its lines by binary search over the file, a dozen short reads
//! however large it is.
//!
//! A line with no headword sends its key to another one: `key<TAB><TAB>to`.
//! That is how a form of a word (`cantaba`, `went`) finds the entry it is a
//! form of, without the definition written out again for every form.

use std::fs::File;
use std::io::{self, BufRead, BufReader, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

/// What a dictionary of this kind is named with.
pub const EXTENSION: &str = "cdict";

/// The first line of every file, so one is never mistaken for another.
const MAGIC: &str = "# cobalt-dictionary=1";

/// Below this many bytes between the bounds, the lines are read one by one.
const WINDOW: u64 = 64 * 1024;

/// Room for the entry count, which is written once the entries are.
const COUNT_DIGITS: usize = 10;

/// The most lines one key gives back: more than one lookup shows.
const MOST_LINES: usize = 16;

/// A `.cdict` file found to be one, and where its entries begin.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Sorted {
    path: PathBuf,
    start: u64,
    length: u64,
    pub(crate) entries: usize,
}

impl Sorted {
    /// The file at `path` and its metadata lines, without the `#`. `None`
    /// when it cannot be read or is not a `.cdict` file.
    #[must_use]
    pub fn open(path: &Path) -> Option<(Self, Vec<String>)> {
        let mut reader = BufReader::new(File::open(path).ok()?);
        let length = reader.get_ref().metadata().ok()?.len();
        let mut line = String::new();
        reader.read_line(&mut line).ok()?;
        if line.trim_end() != MAGIC {
            return None;
        }
        let mut start = u64::try_from(line.len()).ok()?;
        let mut metadata = Vec::new();
        loop {
            line.clear();
            let read = reader.read_line(&mut line).ok()?;
            let Some(said) = line.strip_prefix('#').filter(|_| read > 0) else {
                break;
            };
            metadata.push(said.trim().to_owned());
            start += u64::try_from(read).ok()?;
        }
        let entries = metadata
            .iter()
            .find_map(|said| said.strip_prefix("entries="))
            .and_then(|count| count.trim().parse().ok())
            .unwrap_or_default();
        Some((
            Self {
                path: path.to_owned(),
                start,
                length,
                entries,
            },
            metadata,
        ))
    }

    /// The headwords and definitions under `key`, then those of the words
    /// it is a form of, at most `most`.
    ///
    /// Within a key, the word as written in lower case comes before names
    /// and affixes that share its letters (`go` before `Go` and `-go-`), and
    /// of the words a form belongs to, the shortest first (`ir` before
    /// `ir a la yugular`), because that is the word most often meant.
    #[must_use]
    pub fn find(&self, key: &str, most: usize) -> Vec<(String, String)> {
        let Ok(file) = File::open(&self.path) else {
            return Vec::new();
        };
        let mut reader = BufReader::new(file);
        let (mut found, mut words): (Vec<_>, Vec<_>) = self
            .lines(&mut reader, key)
            .into_iter()
            .partition(|(headword, _)| !headword.is_empty());
        found.sort_by_key(|(headword, _)| rank(headword, key));
        let mut words: Vec<String> = words.drain(..).map(|(_, to)| to).collect();
        words.sort_by_key(String::len);
        words.dedup();
        // A word's form sends to the phrases built on its word too, and a
        // held word is never one of those.
        let phrase = |word: &String| word.contains(' ') && !key.contains(' ');
        for word in words
            .into_iter()
            .filter(|word| word != key && !phrase(word))
        {
            if found.len() >= most {
                break;
            }
            let mut entries: Vec<_> = self
                .lines(&mut reader, &word)
                .into_iter()
                .filter(|(headword, _)| !headword.is_empty())
                .collect();
            entries.sort_by_key(|(headword, _)| rank(headword, &word));
            found.extend(entries);
        }
        found.truncate(most);
        found
    }

    /// Every line whose key is `key`, as headword and definition.
    fn lines(&self, reader: &mut BufReader<File>, key: &str) -> Vec<(String, String)> {
        // `low` is always the start of a line whose key sorts before `key`,
        // or the first line; the first line with `key` begins after `low`
        // and no later than `high`.
        let mut low = self.start;
        let mut high = self.length;
        while high - low > WINDOW {
            let middle = low + (high - low) / 2;
            let Some((at, line)) = line_after(reader, middle) else {
                break;
            };
            if at >= high {
                break;
            }
            if line_key(&line) < key {
                low = at;
            } else {
                high = at;
            }
        }
        let mut found = Vec::new();
        if reader.seek(SeekFrom::Start(low)).is_err() {
            return found;
        }
        let mut bytes = Vec::new();
        loop {
            bytes.clear();
            match reader.read_until(b'\n', &mut bytes) {
                Ok(0) | Err(_) => break,
                Ok(_) => {}
            }
            let line = String::from_utf8_lossy(&bytes);
            let line = line.trim_end_matches(['\n', '\r']);
            let here = line_key(line);
            if here > key {
                break;
            }
            if here == key {
                let mut fields = line.splitn(3, '\t').skip(1);
                let headword = fields.next().unwrap_or_default();
                let definition = fields.next().unwrap_or_default();
                found.push((headword.to_owned(), definition.to_owned()));
                if found.len() >= MOST_LINES {
                    break;
                }
            }
        }
        found
    }
}

/// The start of the first whole line at or after `position`, and that line.
fn line_after(reader: &mut BufReader<File>, position: u64) -> Option<(u64, String)> {
    // Reading from the byte before `position` to the end of its line lands
    // on the next line's start, and on `position` itself when that byte ends
    // a line.
    reader
        .seek(SeekFrom::Start(position.checked_sub(1)?))
        .ok()?;
    let mut bytes = Vec::new();
    let skipped = reader.read_until(b'\n', &mut bytes).ok()?;
    bytes.clear();
    if reader.read_until(b'\n', &mut bytes).ok()? == 0 {
        return None;
    }
    let at = position - 1 + u64::try_from(skipped).ok()?;
    Some((at, String::from_utf8_lossy(&bytes).into_owned()))
}

/// How far down its key a headword goes: the key itself first, then the
/// same letters written otherwise, then affixes.
fn rank(headword: &str, key: &str) -> u8 {
    u8::from(headword != key) + 2 * u8::from(headword.starts_with('-') || headword.ends_with('-'))
}

fn line_key(line: &str) -> &str {
    line.split_once('\t').map_or(line, |(key, _)| key)
}

/// Writes a `.cdict` file. Lines must be given in key order: the caller
/// sorts, because only it knows how much it can hold to do so.
pub struct Writer {
    out: io::BufWriter<File>,
    count_at: u64,
    entries: usize,
}

impl Writer {
    /// Starts the file at `path` with its name and language.
    ///
    /// # Errors
    ///
    /// When the file cannot be created or written.
    pub fn create(path: &Path, name: &str, language: &str) -> io::Result<Self> {
        let mut out = io::BufWriter::new(File::create(path)?);
        let head = format!(
            "{MAGIC}\n# name={}\n# language={language}\n",
            one_line(name)
        );
        out.write_all(head.as_bytes())?;
        out.write_all(b"# entries=")?;
        let count_at = u64::try_from(head.len() + "# entries=".len()).unwrap_or(u64::MAX);
        out.write_all(format!("{:0COUNT_DIGITS$}\n", 0).as_bytes())?;
        Ok(Self {
            out,
            count_at,
            entries: 0,
        })
    }

    /// One entry: its key, the headword as written, and its definition, both
    /// already on one line without tabs.
    ///
    /// # Errors
    ///
    /// When the file cannot be written.
    pub fn entry(&mut self, key: &str, headword: &str, definition: &str) -> io::Result<()> {
        self.entries += 1;
        writeln!(self.out, "{key}\t{headword}\t{definition}")
    }

    /// A form of a word: `key` finds the entries under `to`.
    ///
    /// # Errors
    ///
    /// When the file cannot be written.
    pub fn form(&mut self, key: &str, to: &str) -> io::Result<()> {
        writeln!(self.out, "{key}\t\t{to}")
    }

    /// Writes the count of entries and closes the file, answering it.
    ///
    /// # Errors
    ///
    /// When the file cannot be written.
    pub fn finish(self) -> io::Result<usize> {
        let mut file = self
            .out
            .into_inner()
            .map_err(io::IntoInnerError::into_error)?;
        file.seek(SeekFrom::Start(self.count_at))?;
        file.write_all(format!("{:0COUNT_DIGITS$}", self.entries).as_bytes())?;
        file.sync_all()?;
        Ok(self.entries)
    }
}

fn one_line(text: &str) -> String {
    text.split(char::is_whitespace)
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{normalize, Dictionary, Index};

    #[test]
    fn a_large_sorted_file_is_searched_on_disk_and_forms_find_their_word() {
        let folder = std::env::temp_dir().join(format!("kobo-cdict-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).expect("a scratch folder");
        let path = folder.join("big.cdict");
        let mut lines: Vec<(String, String, String)> = (0..20_000)
            .map(|number| {
                let word = format!("w{number:05}");
                (
                    normalize(&word),
                    word,
                    format!("Sense of {number}. {}", "x".repeat(40)),
                )
            })
            .collect();
        lines.push((normalize("Cantar"), "cantar".into(), "To sing.".into()));
        lines.push((normalize("Cantar"), "Cantar".into(), "A song.".into()));
        lines.sort();
        let mut writer = Writer::create(&path, "Big test", "es").expect("created");
        let mut forms = vec![("cantaba", "cantar"), ("cantamos", "cantar")];
        forms.sort_unstable();
        let mut lines = lines.into_iter().peekable();
        for (form, to) in forms {
            while lines.peek().is_some_and(|(key, _, _)| key.as_str() < form) {
                let (key, headword, definition) = lines.next().expect("peeked");
                writer.entry(&key, &headword, &definition).expect("written");
            }
            writer.form(form, to).expect("written");
        }
        for (key, headword, definition) in lines {
            writer.entry(&key, &headword, &definition).expect("written");
        }
        assert_eq!(writer.finish().expect("finished"), 20_002);
        assert!(std::fs::metadata(&path).expect("there").len() > 2 * WINDOW);

        let dictionary = Dictionary::open_sorted(&path).expect("opened");
        assert_eq!(
            (dictionary.name.as_str(), dictionary.language.as_str()),
            ("Big test", "es")
        );
        assert_eq!(dictionary.len(), 20_002);
        let mut index = Index::default();
        assert!(index.install(dictionary));
        for number in [0, 1, 9_999, 12_345, 19_999] {
            let found = index.lookup(&format!("W{number:05}"), Some("es"));
            assert_eq!(found.len(), 1, "w{number:05}");
            assert!(found[0]
                .definition
                .starts_with(&format!("Sense of {number}.")));
        }
        assert!(index.lookup("w20000", None).is_empty());
        assert!(index.lookup("aaaa", None).is_empty());
        assert!(index.lookup("zzzz", None).is_empty());
        let sung = index.lookup("Cantaba", None);
        assert_eq!(sung.len(), 2, "a form shows every entry of its word");
        assert!(sung
            .iter()
            .all(|entry| entry.headword.eq_ignore_ascii_case("cantar")));
        assert!(
            index.lookup("cantar", Some("en")).is_empty(),
            "another language's book"
        );
        let _ = std::fs::remove_dir_all(&folder);
    }
}
