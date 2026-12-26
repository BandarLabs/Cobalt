//! The diary as a file: a heading with the date, and the words under it.
//!
//! The same format goes both ways, so a copy sent to a computer can be sent
//! back to another reader, and a diary kept somewhere else can be brought in
//! by putting a date above each entry.

use crate::dates::{read_date, Leaf};
use std::collections::BTreeMap;

/// The entries as Markdown, oldest first, in years.
#[must_use]
pub fn write<'a>(entries: impl Iterator<Item = (u16, Leaf, &'a str)>) -> String {
    let mut text = String::from("# Diary\n");
    let mut in_year = None;
    for (year, leaf, words) in entries {
        if in_year != Some(year) {
            text.push_str(&format!("\n## {year}\n"));
            in_year = Some(year);
        }
        text.push_str(&format!("\n### {}\n\n", leaf.in_full(year)));
        for line in words.lines() {
            // A line of an entry that is only a date would come back as a
            // heading, so it is marked as the ordinary line it is.
            if read_date(line).is_some() {
                text.push('\\');
            }
            text.push_str(line);
            text.push('\n');
        }
    }
    text
}

/// The entries in a file: whatever stands between one date and the next.
///
/// Words before the first date belong to no day and are left out, as are the
/// headings of years. Two entries under one date are put together in the
/// order they were written.
#[must_use]
pub fn read(text: &str) -> BTreeMap<(u16, Leaf), String> {
    let mut entries: BTreeMap<(u16, Leaf), String> = BTreeMap::new();
    let mut at = None;
    for line in text.lines() {
        if let Some(date) = read_date(line) {
            at = Some(date);
            continue;
        }
        let Some(date) = at else { continue };
        let line = line.trim();
        if line.is_empty() || is_year_heading(line) {
            continue;
        }
        let line = line
            .strip_prefix('\\')
            .filter(|rest| read_date(rest).is_some())
            .unwrap_or(line);
        let line = line
            .chars()
            .map(|character| if character == '\t' { ' ' } else { character })
            .filter(|character| !character.is_control());
        let entry = entries.entry(date).or_default();
        if !entry.is_empty() {
            entry.push('\n');
        }
        entry.extend(line);
    }
    entries.retain(|_, words| !words.trim().is_empty());
    entries
}

fn is_year_heading(line: &str) -> bool {
    line.strip_prefix('#').is_some_and(|rest| {
        let rest = rest.trim_start_matches('#').trim();
        rest.len() == 4 && rest.bytes().all(|byte| byte.is_ascii_digit())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn leaf(month: u8, day: u8) -> Leaf {
        Leaf::new(month, day).expect("a day of the year")
    }

    #[test]
    fn a_copy_of_the_diary_reads_back_as_the_same_diary() {
        let entries = [
            (2025, leaf(12, 31), "Fireworks over the river."),
            (2026, leaf(1, 1), "Slept late.\nSoup."),
            (
                2026,
                leaf(1, 2),
                "2026-01-02\n# not a heading, just how I write",
            ),
            (2026, leaf(1, 3), "On 25 December 2025 it snowed."),
        ];
        let text = write(entries.into_iter());
        assert!(text.contains("## 2026\n\n### Thursday 1 January 2026\n\nSlept late.\nSoup.\n"));
        let back = read(&text);
        assert_eq!(back.len(), entries.len());
        for (year, leaf, words) in entries {
            assert_eq!(back.get(&(year, leaf)).map(String::as_str), Some(words));
        }
    }

    #[test]
    fn a_diary_kept_elsewhere_is_read_by_its_dates() {
        let text = "My notes\r\n\r\n2024-02-29\r\nA leap day.\r\n\r\nWalked.\r\n\r\nMarch 1, 2024\r\n\tRain.\r\n2024-03-02\r\n\r\n2024-02-29\r\nAnd again at night.\r\n";
        let back = read(text);
        assert_eq!(back.len(), 2);
        assert_eq!(
            back.get(&(2024, leaf(2, 29))).map(String::as_str),
            Some("A leap day.\nWalked.\nAnd again at night.")
        );
        assert_eq!(
            back.get(&(2024, leaf(3, 1))).map(String::as_str),
            Some("Rain.")
        );
    }

    #[test]
    fn a_file_with_no_dates_has_no_entries() {
        assert!(read("").is_empty());
        assert!(read("Dear diary,\nnothing here is dated.\n").is_empty());
        assert!(read("# Diary\n\n## 2026\n").is_empty());
    }
}
