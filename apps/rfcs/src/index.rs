//! The list of every memo, as its editor publishes it.
//!
//! The list comes as plain text, two megabytes of it, which fits in one reply.
//! The marked-up version is fourteen and does not. Each entry is a paragraph:
//! the number, the title, who wrote it, the month, and then what it replaced
//! or was replaced by, in brackets.
//!
//! It is read once, a slice at a time, and written back out as one line an
//! entry. That is what is kept on the reader and what is searched: ten
//! thousand entries as separate records would take more memory than the text.

use crate::line::squeezed;
use std::fmt::Write as _;
use std::ops::Range;

/// How much of the list one step reads.
const STEP_BYTES: usize = 160 * 1024;

/// The most results a search gives.
pub const MOST_FOUND: usize = 200;

/// The first line of the kept list, which says what the rest is.
const HEADER: &str = "rfc-list-1";

/// One memo's entry.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Entry {
    pub number: u32,
    pub title: String,
    pub authors: String,
    pub date: String,
    pub status: String,
    pub replaces: Vec<u32>,
    pub replaced_by: Vec<u32>,
    pub changes: Vec<u32>,
    pub changed_by: Vec<u32>,
    /// Whether there is a plain text copy. A handful of the oldest were only
    /// ever scanned.
    pub has_text: bool,
}

impl Entry {
    /// What the memo's standing is, in the editor's words but not in capitals.
    pub fn standing(&self) -> &'static str {
        match self.status.as_str() {
            "INTERNET STANDARD" => "Internet standard",
            "DRAFT STANDARD" => "Draft standard",
            "PROPOSED STANDARD" => "Proposed standard",
            "BEST CURRENT PRACTICE" => "Best current practice",
            "INFORMATIONAL" => "Informational",
            "EXPERIMENTAL" => "Experimental",
            "HISTORIC" => "Historic",
            _ => "No status given",
        }
    }

    /// Writes the entry as one line of the kept list.
    pub fn encode(&self, out: &mut String) {
        let list = |numbers: &[u32]| {
            numbers
                .iter()
                .map(u32::to_string)
                .collect::<Vec<_>>()
                .join(",")
        };
        let clean = |text: &str| text.replace(['\t', '\n'], " ");
        // Writing to a string cannot fail.
        let _ = writeln!(
            out,
            "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
            self.number,
            clean(&self.title),
            clean(&self.authors),
            clean(&self.date),
            clean(&self.status),
            list(&self.replaces),
            list(&self.replaced_by),
            list(&self.changes),
            list(&self.changed_by),
            if self.has_text { "t" } else { "" },
        );
    }

    /// Reads such a line back.
    pub fn decode(line: &str) -> Option<Self> {
        let mut fields = line.split('\t');
        let mut next = || fields.next();
        let list = |text: &str| -> Vec<u32> {
            text.split(',')
                .filter_map(|part| part.parse().ok())
                .collect()
        };
        Some(Self {
            number: next()?.parse().ok()?,
            title: next()?.to_owned(),
            authors: next()?.to_owned(),
            date: next()?.to_owned(),
            status: next()?.to_owned(),
            replaces: list(next()?),
            replaced_by: list(next()?),
            changes: list(next()?),
            changed_by: list(next()?),
            has_text: next()? == "t",
        })
    }
}

/// Reads one paragraph of the published list.
fn read_entry(paragraph: &str) -> Option<Entry> {
    if paragraph.starts_with(' ') {
        return None;
    }
    // A word broken after its hyphen is closed up again.
    let mut whole = String::with_capacity(paragraph.len());
    for line in paragraph.lines() {
        if !whole.is_empty() && !whole.ends_with('-') {
            whole.push(' ');
        }
        whole.push_str(&squeezed(line));
    }
    let (number, rest) = whole.split_once(' ')?;
    if number.len() > 5 {
        return None;
    }
    let number: u32 = number.parse().ok()?;
    let tail_at = rest.find(" (Format:").or_else(|| rest.find(" (Status:"))?;
    let (body, tail) = rest.split_at(tail_at);
    let (body, date) = body.trim_end_matches(['.', ' ']).rsplit_once(". ")?;
    let (title, authors) = names_apart(body);
    let memos = |name: &str| -> Vec<u32> {
        field(tail, name)
            .split(',')
            .filter_map(|word| word.trim().strip_prefix("RFC")?.parse().ok())
            .collect()
    };
    let formats = field(tail, "Format:");
    Some(Entry {
        number,
        title: title.to_owned(),
        authors: authors.to_owned(),
        date: date.to_owned(),
        status: field(tail, "Status: ").to_owned(),
        replaces: memos("Obsoletes "),
        replaced_by: memos("Obsoleted by "),
        changes: memos("Updates "),
        changed_by: memos("Updated by "),
        has_text: formats.contains("TXT") || formats.contains("ASCII"),
    })
}

/// What one of the brackets after an entry holds.
fn field<'a>(tail: &'a str, name: &str) -> &'a str {
    let Some(at) = tail.find(&format!("({name}")) else {
        return "";
    };
    let rest = &tail[at + 1 + name.len()..];
    &rest[..rest.find(')').unwrap_or(rest.len())]
}

/// Parts the title from the names after it.
///
/// Both are full of full stops. Read from the end, a stop after an initial or
/// after "Ed" belongs to a name, and the first one that does not is the end of
/// the title.
fn names_apart(body: &str) -> (&str, &str) {
    let mut end = body.len();
    while let Some(at) = body[..end].rfind(". ") {
        end = at;
        let before = &body[..at];
        let word = before.rsplit(' ').next().unwrap_or("");
        let initial = word
            .split(['.', '-'])
            .all(|part| part.len() == 1 && part.bytes().all(|b| b.is_ascii_uppercase()));
        let run = word.len() <= 3
            && !word.is_empty()
            && word.bytes().all(|b| b.is_ascii_uppercase())
            && before[..before.len() - word.len()].ends_with(", ");
        if initial || run || matches!(word, "Ed" | "Jr" | "Sr" | "St") {
            continue;
        }
        return (before, &body[at + 2..]);
    }
    (body, "")
}

/// The published list part way through being read.
pub struct Reading {
    text: String,
    at: usize,
    out: String,
    count: usize,
}

impl Reading {
    pub fn new(bytes: &[u8]) -> Self {
        let text = String::from_utf8_lossy(bytes)
            .replace("\r\n", "\n")
            .replace('\r', "\n");
        let made = text
            .find("CREATED ON:")
            .and_then(|at| text[at + 11..].split(')').next())
            .and_then(spoken_date)
            .unwrap_or_default();
        Self {
            out: format!("{HEADER}\t{made}\n"),
            text,
            at: 0,
            count: 0,
        }
    }

    /// Reads a little more, and says whether the end has been reached.
    pub fn step(&mut self) -> bool {
        let stop = self.at + STEP_BYTES;
        while self.at < self.text.len() && self.at < stop {
            let rest = &self.text[self.at..];
            let end = rest.find("\n\n").unwrap_or(rest.len());
            if let Some(entry) = read_entry(&rest[..end]) {
                entry.encode(&mut self.out);
                self.count += 1;
            }
            let after = &rest[end..];
            self.at += end + (after.len() - after.trim_start_matches('\n').len());
        }
        self.at >= self.text.len()
    }

    pub fn progress(&self) -> u8 {
        u8::try_from(self.at * 100 / self.text.len().max(1)).unwrap_or(100)
    }

    /// The list as it is kept, unless what came was not the list.
    ///
    /// A page put in the way by a hotel's network is also text, and replacing
    /// a good list with it would lose the search until the next time online.
    pub fn finish(self) -> Option<Vec<u8>> {
        (self.count >= 100).then(|| self.out.into_bytes())
    }
}

/// "12/24/2026." as "24 December 2026".
fn spoken_date(text: &str) -> Option<String> {
    const MONTHS: [&str; 12] = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    let mut parts = text.trim().trim_end_matches('.').split('/');
    let month: usize = parts.next()?.parse().ok()?;
    let day: u8 = parts.next()?.parse().ok()?;
    let year: u16 = parts.next()?.parse().ok()?;
    let month = MONTHS.get(month.checked_sub(1)?)?;
    Some(format!("{day} {month} {year}"))
}

/// The list as it is searched: its text, and where each line of it is.
#[derive(Debug, Default)]
pub struct Index {
    text: String,
    lines: Vec<Range<u32>>,
    made: String,
}

impl Index {
    /// Takes a kept list, or nothing when it is not one.
    pub fn from_bytes(bytes: Vec<u8>) -> Option<Self> {
        let text = String::from_utf8(bytes).ok()?;
        let header = text.lines().next()?;
        let made = header.strip_prefix(HEADER)?.trim().to_owned();
        let mut lines = Vec::with_capacity(10_000);
        let mut at = header.len() + 1;
        while let Some(rest) = text.get(at..).filter(|rest| !rest.is_empty()) {
            let length = rest.find('\n').unwrap_or(rest.len());
            lines.push(u32::try_from(at).ok()?..u32::try_from(at + length).ok()?);
            at += length + 1;
        }
        Some(Self { text, lines, made })
    }

    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    pub fn len(&self) -> usize {
        self.lines.len()
    }

    /// The day the editor made this list.
    pub fn made(&self) -> &str {
        &self.made
    }

    fn line(&self, at: usize) -> Option<&str> {
        let range = self.lines.get(at)?;
        self.text.get(range.start as usize..range.end as usize)
    }

    fn number_at(&self, at: usize) -> Option<u32> {
        self.line(at)?.split('\t').next()?.parse().ok()
    }

    /// One memo's entry. The list is in order of number.
    pub fn entry(&self, number: u32) -> Option<Entry> {
        let at = self.lines.partition_point(|range| {
            self.text
                .get(range.start as usize..range.end as usize)
                .and_then(|line| line.split('\t').next()?.parse::<u32>().ok())
                .is_some_and(|found| found < number)
        });
        (self.number_at(at)? == number)
            .then(|| self.line(at).and_then(Entry::decode))
            .flatten()
    }

    /// The memos whose title or authors have every word asked for, newest
    /// first, but those with all the words in the title before the rest.
    pub fn search(&self, words: &str) -> Vec<Entry> {
        let words: Vec<String> = words.split_whitespace().map(str::to_lowercase).collect();
        if words.is_empty() {
            return Vec::new();
        }
        let (mut titled, mut other) = (Vec::new(), Vec::new());
        for at in (0..self.lines.len()).rev() {
            let Some(line) = self.line(at) else {
                continue;
            };
            let mut fields = line.splitn(4, '\t').skip(1);
            let (title, authors) = (fields.next().unwrap_or(""), fields.next().unwrap_or(""));
            if words.iter().all(|word| holds(title, word)) {
                titled.push(at);
            } else if words
                .iter()
                .all(|word| holds(title, word) || holds(authors, word))
            {
                other.push(at);
            }
        }
        titled
            .into_iter()
            .chain(other)
            .take(MOST_FOUND)
            .filter_map(|at| Entry::decode(self.line(at)?))
            .collect()
    }
}

/// Whether `text` has `word`, which is in lower case, at the start of one of
/// its words. "tls" finds "TLS 1.3" and not "Battles".
fn holds(text: &str, word: &str) -> bool {
    let (text, word) = (text.as_bytes(), word.as_bytes());
    let Some(first) = word.first() else {
        return true;
    };
    text.windows(word.len()).enumerate().any(|(at, window)| {
        window[0].eq_ignore_ascii_case(first)
            && (at == 0 || !text[at - 1].is_ascii_alphanumeric())
            && window.eq_ignore_ascii_case(word)
    })
}
