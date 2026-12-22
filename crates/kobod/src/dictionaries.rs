//! Dictionaries the owner downloads on the reader itself, from reader.dict.
//!
//! reader.dict publishes free dictionaries made from Wiktionary, one per
//! language, as `StarDict` files. The runtime downloads one in pieces, turns
//! it into a sorted `.cdict` file that is looked up on disk, and lists and
//! removes what is installed. Converting holds the dictionary in memory for a
//! moment, about 350 MB for English, the largest, so a download much larger
//! than English is refused rather than converted.

use std::fs;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;

use kobo_protocol::{DeviceError, InstalledDictionary, MAX_INSTALLED_DICTIONARIES};

/// The languages reader.dict publishes a dictionary of, each in its own
/// language.
pub const LANGUAGES: [&str; 26] = [
    "bg", "ca", "cs", "da", "de", "el", "en", "eo", "es", "fi", "fr", "it", "ja", "jbo", "ko",
    "lt", "nl", "pl", "pt", "ro", "ru", "sv", "th", "tr", "uk", "zh",
];

/// How much is asked for at once.
const PIECE: u32 = 4 * 1024 * 1024;

/// The largest download converted. English, the largest offered, is 51 MB.
const MOST: u64 = 96 * 1024 * 1024;

/// The most read of a dictionary to find its name and language.
const HEAD: u64 = 4096;

fn address(language: &str) -> String {
    format!("https://www.reader-dict.com/file/{language}/dict-{language}-{language}-noetym.zip")
}

/// The dictionaries in `directory`, by file name.
pub fn installed(directory: &Path) -> Vec<InstalledDictionary> {
    let Ok(entries) = fs::read_dir(directory) else {
        return Vec::new();
    };
    let mut found: Vec<InstalledDictionary> = entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let file = entry.file_name().into_string().ok()?;
            if !kobo_protocol::valid_dictionary_file(&file) {
                return None;
            }
            let bytes = entry.metadata().ok().filter(fs::Metadata::is_file)?.len();
            let (name, language) = described(&entry.path());
            let stem = file
                .rsplit_once('.')
                .map_or(file.as_str(), |(stem, _)| stem);
            let name = name.unwrap_or_else(|| stem.to_owned());
            Some(InstalledDictionary {
                name: within(&name, 96),
                language,
                file,
                bytes,
            })
        })
        .collect();
    found.sort_by(|left, right| left.file.cmp(&right.file));
    found.truncate(MAX_INSTALLED_DICTIONARIES);
    found
}

/// The dictionary files in `directory` and their sizes, cheap enough to
/// read before every lookup.
pub fn listing(directory: &Path) -> Vec<(String, u64)> {
    let Ok(entries) = fs::read_dir(directory) else {
        return Vec::new();
    };
    let mut found: Vec<(String, u64)> = entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let file = entry.file_name().into_string().ok()?;
            let bytes = entry.metadata().ok()?.len();
            kobo_protocol::valid_dictionary_file(&file).then_some((file, bytes))
        })
        .collect();
    found.sort_unstable();
    found
}

/// The name and language a dictionary's opening `#` lines give it.
fn described(path: &Path) -> (Option<String>, String) {
    let mut head = String::new();
    if let Ok(file) = fs::File::open(path) {
        let _ = file.take(HEAD).read_to_string(&mut head);
    }
    let mut name = None;
    let mut language = "und".to_owned();
    for line in head.lines().map_while(|line| line.strip_prefix('#')) {
        match line.trim().split_once('=') {
            Some(("name", said)) if !said.trim().is_empty() => name = Some(said.trim().to_owned()),
            Some(("language", said)) if kobo_protocol::valid_dictionary_language(said.trim()) => {
                said.trim().clone_into(&mut language);
            }
            _ => {}
        }
    }
    (name, language)
}

fn within(text: &str, bytes: usize) -> String {
    let mut end = text.len().min(bytes);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_owned()
}

/// Downloads and installs reader.dict's dictionary of `language`,
/// replacing an earlier one. Blocks for as long as that takes.
///
/// # Errors
///
/// `NotFound` for a language reader.dict does not publish, `Unreachable`
/// when it cannot be downloaded, `InvalidInput` when what came is not a
/// dictionary this converts, and `Backend` when it cannot be written.
pub fn install(directory: &Path, language: &str) -> Result<(), DeviceError> {
    if !LANGUAGES.contains(&language) {
        return Err(DeviceError::NotFound);
    }
    fs::create_dir_all(directory).map_err(|error| said("folder", &error, DeviceError::Backend))?;
    let download = directory.join(format!(".reader-dict-{language}.zip"));
    let made = directory.join(format!(".reader-dict-{language}.cdict"));
    let result = fetch(&address(language), &download)
        .and_then(|()| convert(&download, &made, language))
        .and_then(|()| {
            fs::rename(
                &made,
                directory.join(format!("reader-dict-{language}.cdict")),
            )
            .map_err(|error| said("rename", &error, DeviceError::Backend))
        });
    let _ = fs::remove_file(&download);
    let _ = fs::remove_file(&made);
    result
}

/// Downloads `url` to `to`, a piece at a time.
fn fetch(url: &str, to: &Path) -> Result<(), DeviceError> {
    let mut file = fs::File::create(to)
        .map_err(|error| said("download file", &error, DeviceError::Backend))?;
    let mut offset = 0_u64;
    loop {
        let from = u32::try_from(offset).map_err(|_| DeviceError::InvalidInput)?;
        let piece = match kobo_net::fetch_from(url, from, PIECE, None, &[]) {
            Ok(piece) => piece,
            // A file a whole number of pieces long ends with a request for
            // a piece past its end, which the server refuses.
            Err(_) if offset > 0 && whole_zip(&mut file) => break,
            Err(error) => {
                eprintln!("dictionary download failed at {offset} bytes: {error:?}");
                return Err(match error {
                    kobo_protocol::TaskError::NotFound => DeviceError::NotFound,
                    kobo_protocol::TaskError::TimedOut => DeviceError::TimedOut,
                    _ => DeviceError::Unreachable,
                });
            }
        };
        file.write_all(&piece)
            .map_err(|error| said("download", &error, DeviceError::Backend))?;
        offset += piece.len() as u64;
        if piece.len() < PIECE as usize {
            break;
        }
        if offset > MOST {
            eprintln!("dictionary download refused past {MOST} bytes");
            return Err(DeviceError::InvalidInput);
        }
    }
    file.sync_all()
        .map_err(|error| said("download", &error, DeviceError::Backend))
}

/// Whether the file ends with a zip's closing record, so nothing is missing.
fn whole_zip(file: &mut fs::File) -> bool {
    let mut tail = Vec::new();
    file.seek(SeekFrom::End(-512)).is_ok()
        && file.read_to_end(&mut tail).is_ok()
        && tail.windows(4).any(|four| four == b"PK\x05\x06")
}

fn convert(zip: &Path, to: &Path, language: &str) -> Result<(), DeviceError> {
    let source = kobo_dict::stardict::open(zip).map_err(|reason| {
        eprintln!("dictionary not read: {reason}");
        DeviceError::InvalidInput
    })?;
    let written =
        kobo_dict::stardict::write_sorted(&source, to, language, kobo_dict::MAX_DEFINITION_BYTES)
            .map_err(|reason| {
            eprintln!("dictionary not written: {reason}");
            DeviceError::InvalidInput
        })?;
    println!(
        "dictionary {language}: {} entries, {} forms",
        written.entries, written.forms
    );
    Ok(())
}

/// Removes the dictionary kept in `file`.
///
/// # Errors
///
/// `InvalidInput` for a name that is not a dictionary's, `NotFound` when
/// there is none by that name.
pub fn remove(directory: &Path, file: &str) -> Result<(), DeviceError> {
    if !kobo_protocol::valid_dictionary_file(file) {
        return Err(DeviceError::InvalidInput);
    }
    fs::remove_file(directory.join(file)).map_err(|_| DeviceError::NotFound)
}

fn said(what: &str, error: &std::io::Error, answer: DeviceError) -> DeviceError {
    eprintln!("dictionary {what}: {error}");
    answer
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn installed_dictionaries_are_listed_by_their_own_names_and_removed_by_file() {
        let folder =
            std::env::temp_dir().join(format!("kobod-dictionaries-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).expect("a scratch folder");
        fs::write(
            folder.join("pocket.tsv"),
            "# name=Pocket English\n# language=en\nink\tA coloured fluid.\n",
        )
        .expect("written");
        fs::write(folder.join("plain.tsv"), "ink\tA coloured fluid.\n").expect("written");
        fs::write(folder.join(".reader-dict-es.zip"), "half").expect("written");
        fs::write(folder.join("notes.txt"), "not one").expect("written");
        let found = installed(&folder);
        let names: Vec<_> = found
            .iter()
            .map(|entry| {
                (
                    entry.file.as_str(),
                    entry.name.as_str(),
                    entry.language.as_str(),
                )
            })
            .collect();
        assert_eq!(
            names,
            [
                ("plain.tsv", "plain", "und"),
                ("pocket.tsv", "Pocket English", "en")
            ]
        );
        assert_eq!(
            remove(&folder, "../notes.txt"),
            Err(DeviceError::InvalidInput)
        );
        assert_eq!(remove(&folder, "pocket.tsv"), Ok(()));
        assert_eq!(remove(&folder, "pocket.tsv"), Err(DeviceError::NotFound));
        assert_eq!(installed(&folder).len(), 1);
        assert_eq!(listing(&folder), [("plain.tsv".to_owned(), 22)]);
        assert_eq!(install(&folder, "xx"), Err(DeviceError::NotFound));
        let _ = fs::remove_dir_all(&folder);
    }

    /// The whole path on a real reader: download, convert, install.
    #[test]
    #[ignore = "downloads from reader.dict into KOBO_DICTIONARY_DIR"]
    fn a_language_downloads_converts_and_is_listed() {
        let (Ok(directory), Ok(language)) = (
            std::env::var("KOBO_DICTIONARY_DIR"),
            std::env::var("KOBO_DICTIONARY_LANGUAGE"),
        ) else {
            return;
        };
        let started = std::time::Instant::now();
        assert_eq!(install(Path::new(&directory), &language), Ok(()));
        eprintln!("{language} in {:?}", started.elapsed());
        let file = format!("reader-dict-{language}.cdict");
        let found = installed(Path::new(&directory));
        assert!(found
            .iter()
            .any(|entry| entry.file == file && entry.language == language));
    }
}
