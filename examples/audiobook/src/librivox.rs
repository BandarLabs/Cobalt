//! Asking the Internet Archive what `LibriVox` has: how a search is put to
//! it, and what is read out of its answers.
//!
//! `LibriVox` has a search of its own. It finds a title only by how it begins
//! and an author only by the surname, knows nothing of which recording most
//! people listen to, and does not say where the file is. The archive that
//! keeps the recordings looks for any word in either, puts the most
//! downloaded first and names the item the file is in, so it is asked
//! instead, and only for what is in the `LibriVox` collection.
//!
//! Nothing here knows of the application. What was typed goes in and an
//! address comes out; bytes go in and a list comes out, with whatever cannot
//! be made sense of left out of it.

use kobo_json::Value;

/// How many of what is found are asked for. More would be forty pages to
/// turn, and another word finds a book sooner.
pub const MOST: usize = 60;
/// The longest answer to a search that is taken, several times what sixty
/// books come to.
pub const SEARCH_BYTES: u32 = 256 * 1024;
/// The longest list of an item's files that is taken. The longest of the
/// hundred most downloaded, with a thousand files, is a third of this.
pub const FILES_BYTES: u32 = 1024 * 1024;
/// The longest description that is taken. Who reads a book is said at the
/// top of it.
pub const ABOUT_BYTES: u32 = 64 * 1024;
/// The largest cover that is taken, as a file. They are about 100 KB.
pub const COVER_BYTES: u32 = 1024 * 1024;
/// How many words of what was typed are looked for.
const MOST_WORDS: usize = 8;
/// A shorter word is close to too many others to look for what is near it.
const NEAR_LEAST: usize = 4;

/// One recording a search found.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Hit {
    /// What the archive calls the item it is in.
    pub item: String,
    pub title: String,
    pub author: String,
    /// How long it is, or 0 where that is not known.
    pub minutes: u32,
}

/// What a search found, the most downloaded first.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Found {
    pub hits: Vec<Hit>,
    /// How many there are in all, of which the hits are the first.
    pub all: u32,
}

/// One file with a whole book in it, or a large part of one.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Part {
    pub name: String,
    pub bytes: u32,
}

/// What is in an item that is of any use here.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Files {
    /// In the order they are heard. None at all when the item has only its
    /// chapters, a file each.
    pub parts: Vec<Part>,
    pub cover: Option<String>,
}

/// The words of what was typed, in lower case, so that none of them can be
/// one of the archive's own `AND`, `OR` and `NOT`.
fn words(typed: &str) -> Vec<String> {
    typed
        .split(|letter: char| !letter.is_alphanumeric() && !matches!(letter, '\'' | '\u{2019}'))
        .map(|word| {
            word.trim_matches(['\'', '\u{2019}'])
                .replace('\u{2019}', "'")
                .to_lowercase()
        })
        .filter(|word| !word.is_empty())
        .take(MOST_WORDS)
        .collect()
}

/// Where the answer to a search is, or `None` when what was typed has no
/// word in it.
///
/// Every word has to be in the title or the author, in any order, so "austen
/// emma" finds the book. With `near`, a word a letter away from the one typed
/// will do: a keyboard on this panel makes mistakes, and "sherlok" finds
/// nothing without it.
///
/// Only letters, digits and apostrophes get this far, and those in quotation
/// marks, so nothing that was typed is ever read as a query of its own.
pub fn search_url(typed: &str, near: bool) -> Option<String> {
    let words = words(typed);
    if words.is_empty() {
        return None;
    }
    let mut query = "collection:librivoxaudio AND mediatype:audio".to_owned();
    for word in &words {
        let bare: String = word.chars().filter(|letter| *letter != '\'').collect();
        let asked = if near && bare.chars().count() >= NEAR_LEAST {
            format!("{bare}~1")
        } else {
            format!("\"{word}\"")
        };
        query.push_str(&format!(" AND (title:{asked} OR creator:{asked})"));
    }
    Some(format!(
        "https://archive.org/advancedsearch.php?q={}&fl%5B%5D=identifier&fl%5B%5D=title\
         &fl%5B%5D=creator&fl%5B%5D=runtime&sort%5B%5D=downloads+desc&rows={MOST}&page=1\
         &output=json",
        escaped(&query)
    ))
}

/// Where the list of an item's files is.
pub fn files_url(item: &str) -> String {
    format!("https://archive.org/metadata/{}/files", escaped(item))
}

/// Where the words about an item are, which say who reads it.
pub fn about_url(item: &str) -> String {
    format!(
        "https://archive.org/metadata/{}/metadata/description",
        escaped(item)
    )
}

/// Where a file is, by its item and its name in it.
pub fn file_url(from: &str) -> String {
    format!("https://archive.org/download/{}", escaped(from))
}

/// `text` as part of an address, with the slashes between its parts kept.
fn escaped(text: &str) -> String {
    let mut made = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~/".contains(&byte) {
            made.push(char::from(byte));
        } else {
            made.push_str(&format!("%{byte:02X}"));
        }
    }
    made
}

/// A field that is words, or a list of them of which the first is meant.
fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    let field = value.get(key);
    field
        .and_then(Value::as_str)
        .or_else(|| field?.index(0)?.as_str())
        .unwrap_or_default()
}

/// One line of it, as short as a title or a name is.
fn line(text: &str) -> String {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    text.chars().take(200).collect()
}

/// Whether the archive could have given an item this name. It is put into
/// addresses and written down, so one that could not is left out.
pub fn is_item(name: &str) -> bool {
    (1..=100).contains(&name.len())
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-._".contains(&byte))
}

/// Reads the answer to a search. `None` when it is not one: the archive says
/// that it is busy with a page of words where the list would be.
pub fn read_found(bytes: &[u8]) -> Option<Found> {
    let answer = kobo_json::parse(std::str::from_utf8(bytes).ok()?).ok()?;
    let response = answer.get("response")?;
    let hits: Vec<Hit> = response
        .get("docs")?
        .as_array()?
        .iter()
        .take(MOST)
        .filter_map(|book| {
            let hit = Hit {
                item: text(book, "identifier").to_owned(),
                title: line(text(book, "title")),
                author: line(text(book, "creator")),
                minutes: minutes(text(book, "runtime")),
            };
            (is_item(&hit.item) && !hit.title.is_empty()).then_some(hit)
        })
        .collect();
    let all = response.get("numFound").and_then(Value::as_i64);
    let least = u32::try_from(hits.len()).unwrap_or(u32::MAX);
    Some(Found {
        hits,
        all: all
            .and_then(|all| u32::try_from(all).ok())
            .unwrap_or(0)
            .max(least),
    })
}

/// How long "10:17:59", "22:44" and "16:31.09" are, all of which are written
/// by hand. 0 for anything else.
pub fn minutes(runtime: &str) -> u32 {
    let parts: Option<Vec<u32>> = runtime
        .trim()
        .split([':', '.'])
        .map(|part| part.parse().ok().filter(|part| *part < 1000))
        .collect();
    match parts.as_deref() {
        Some([hours, minutes, _]) => hours * 60 + minutes,
        // Never none, which would be the same as not knowing.
        Some([minutes, _]) => (*minutes).max(1),
        _ => 0,
    }
}

/// Reads the list of an item's files.
pub fn read_files(bytes: &[u8]) -> Option<Files> {
    let answer = kobo_json::parse(std::str::from_utf8(bytes).ok()?).ok()?;
    let files = answer.get("result")?.as_array()?;
    let named = |file: &Value| {
        let name = text(file, "name").to_owned();
        let plain = !name.is_empty()
            && name.len() <= 200
            && !name.contains(char::is_control)
            && !name.split('/').any(|part| part.is_empty() || part == "..");
        plain.then_some(name)
    };
    let size = |file: &Value| text(file, "size").parse::<u32>().ok().filter(|n| *n > 0);
    let whole: Vec<Part> = files
        .iter()
        .filter_map(|file| {
            let name = named(file).filter(|name| name.to_lowercase().ends_with(".m4b"))?;
            // One too long to count in four bytes is too long for a shelf.
            Some(Part {
                name,
                bytes: size(file)?,
            })
        })
        .collect();
    let cover = |format: &str| {
        files
            .iter()
            .filter(|file| text(file, "format") == format)
            .filter(|file| size(file).is_some_and(|size| size <= COVER_BYTES))
            .find_map(named)
    };
    Some(Files {
        parts: one_of_each(whole),
        // The small one is there where nobody made a cover.
        cover: cover("JPEG").or_else(|| cover("Item Tile")),
    })
}

/// How good the sound of a file is, by the number in its name: the best
/// there is to have first. At 48 a voice is as clear as at 64 in three
/// quarters of the room. At 32 it is not.
const RATES: [&str; 6] = ["48kb", "64kb", "128kb", "", "32kb", "24kb"];

/// The rate a file's name says it has, and the rest of its name, by which
/// the same part at another rate is known.
fn rate(name: &str) -> (usize, String) {
    let name = name.to_lowercase();
    let mut stem = name.trim_end_matches(".m4b").replace("librivox", "");
    let mut rate = "";
    for each in RATES.iter().filter(|each| !each.is_empty()) {
        if stem.contains(each) {
            stem = stem.replace(each, "");
            rate = each;
            break;
        }
    }
    stem.retain(char::is_alphanumeric);
    let nth = RATES.iter().position(|each| *each == rate);
    (nth.unwrap_or(RATES.len()), stem)
}

/// The parts of one book out of all an item has, in order.
///
/// A long book comes in parts, and some come twice over, at one rate and at
/// another: all of one are taken and none of the other.
fn one_of_each(files: Vec<Part>) -> Vec<Part> {
    let mut sets: Vec<(usize, Vec<(String, Part)>)> = Vec::new();
    for file in files {
        let (rate, stem) = rate(&file.name);
        let at = sets.iter().position(|(each, _)| *each == rate);
        let set = if let Some(at) = at {
            &mut sets[at].1
        } else {
            sets.push((rate, Vec::new()));
            &mut sets.last_mut().expect("one was just put there").1
        };
        // The same file under two names is one part.
        if !set.iter().any(|(other, _)| *other == stem) {
            set.push((stem, file));
        }
    }
    let Some((_, mut best)) = sets.into_iter().min_by_key(|(rate, _)| *rate) else {
        return Vec::new();
    };
    best.sort_by_key(|(stem, _)| in_order(stem));
    best.into_iter().map(|(_, part)| part).collect()
}

/// A name to sort by, in which the tenth part is after the second.
fn in_order(name: &str) -> Vec<(u64, String)> {
    let mut made: Vec<(u64, String)> = vec![(0, String::new())];
    let mut in_number = false;
    for letter in name.chars() {
        let digit = letter.to_digit(10).map(u64::from);
        if let Some(digit) = digit {
            if !in_number {
                made.push((0, String::new()));
            }
            let number = &mut made.last_mut().expect("there is one").0;
            *number = number.saturating_mul(10).saturating_add(digit);
        } else {
            made.last_mut().expect("there is one").1.push(letter);
        }
        in_number = digit.is_some();
    }
    made
}

/// Who reads a book, out of the words about it, where they say.
///
/// They are written by hand, with "Read by Marlo Dianne" on a line near the
/// top or as a sentence among others. A book with many readers names them
/// all, or says that they are volunteers.
pub fn reader(bytes: &[u8]) -> Option<String> {
    let answer = kobo_json::parse(std::str::from_utf8(bytes).ok()?).ok()?;
    let about = plain(text(&answer, "result"));
    let low = about.to_ascii_lowercase();
    let from = low.find("read by ").map(|at| at + 8).or_else(|| {
        let at = low.find("read in ")?;
        let by = low[at..].find(" by ").filter(|by| *by < 40)?;
        Some(at + by + 4)
    })?;
    let mut name = about[from..].split(['\n', '(', ';', ':']).next()?.trim();
    // To the end of the sentence, which the full stop of "Mark F. Smith" and
    // of "Dr. Watson" is not.
    let mut at = 0;
    while let Some(stop) = name[at..].find(". ") {
        let word = name[..at + stop].rsplit(' ').next().unwrap_or_default();
        if word.chars().count() > 2 {
            name = &name[..at + stop];
            break;
        }
        at += stop + 2;
    }
    let name = name.trim_end_matches(['.', ',', ' ']);
    if name.is_empty() || name.contains("http") {
        return None;
    }
    if name.contains(',') || name.to_lowercase().contains("volunteer") {
        return Some("several readers".to_owned());
    }
    (name.chars().count() <= 48).then(|| name.to_owned())
}

/// Words with their markup taken out.
fn plain(html: &str) -> String {
    let mut made = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(at) = rest.find('<') {
        made.push_str(&rest[..at]);
        let Some(end) = rest[at..].find('>') else {
            return made;
        };
        let tag = rest[at..at + end].to_ascii_lowercase();
        // These begin a line, and the rest are inside one.
        if ["<br", "<div", "</div", "<p", "</p"]
            .iter()
            .any(|each| tag.starts_with(each))
        {
            made.push('\n');
        }
        rest = &rest[at + end + 1..];
    }
    made.push_str(rest);
    made.replace("&amp;", "&")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace(['\u{a0}', '\t'], " ")
        .replace("&nbsp;", " ")
}

#[cfg(test)]
#[path = "librivox_tests.rs"]
mod tests;
