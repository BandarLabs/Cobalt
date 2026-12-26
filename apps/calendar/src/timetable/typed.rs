//! An entry typed on the reader as one line: "8:50-9:40 Maths, Room 12".
//!
//! A week is thirty entries, and a form with four fields for each of them
//! would mean the keyboard opening and closing a hundred and twenty times.

use super::csv::Found;
use super::table::{Entry, Turn};
use super::times;

/// What a typed line says.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Line {
    pub times: (u16, u16),
    pub title: String,
    pub place: String,
    pub turn: Turn,
}

/// Why a line cannot be used, as a sentence for the page.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Trouble {
    NoTimes,
    NoTitle,
}

impl Trouble {
    pub const fn said(self) -> &'static str {
        match self {
            Self::NoTimes => "Write a start and an end, such as 8:50-9:40.",
            Self::NoTitle => "Write what it is after the times.",
        }
    }
}

pub fn read(text: &str) -> Result<Line, Trouble> {
    let ((from, to), before, after) = times::find_range(text).ok_or(Trouble::NoTimes)?;
    let words = [before, after]
        .map(|part| part.trim_matches([' ', ',', ';', ':', '(', ')']))
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(", ");
    let (words, turn) = take_turn(&words);
    let (title, place) = split(&words);
    if title.is_empty() {
        return Err(Trouble::NoTitle);
    }
    Ok(Line {
        times: (from, to),
        title: title.to_owned(),
        place: place.to_owned(),
        turn,
    })
}

/// Reads a week written as plain text: a day on a line of its own with its
/// entries under it, or the day in front of each entry.
pub fn read_week(text: &str) -> Found {
    let mut found = Found::default();
    let mut under: Vec<u8> = Vec::new();
    for (index, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(days) = named_days(line) {
            under = days;
            continue;
        }
        let first_figure = line.find(|letter: char| letter.is_ascii_digit());
        let (before, rest) = line.split_at(first_figure.unwrap_or(0));
        let own = named_days(before);
        let (days, said) = match &own {
            Some(own) => (own, rest),
            None => (&under, line),
        };
        match read(said) {
            Ok(_) if days.is_empty() => found.skip(index + 1, "does not say which day"),
            Ok(line) => {
                for day in days {
                    found.entries.push(Entry::new(
                        *day,
                        line.times,
                        &line.title,
                        &line.place,
                        line.turn,
                    ));
                }
            }
            Err(Trouble::NoTimes) => {
                found.skip(index + 1, "has no start and end that go together");
            }
            Err(Trouble::NoTitle) => found.skip(index + 1, "does not say what it is"),
        }
    }
    found
}

/// The days a heading names. A number alone is no heading.
fn named_days(text: &str) -> Option<Vec<u8>> {
    let text = text.trim_end().trim_end_matches([':', ',']);
    let is_named = text.contains(char::is_alphabetic);
    is_named.then(|| times::read_days(text)).flatten()
}

/// What is before the last comma is the title and what is after it the place.
pub fn split(words: &str) -> (&str, &str) {
    match words.rsplit_once(',') {
        Some((title, place)) if !title.trim().is_empty() => (title.trim(), place.trim()),
        _ => (words.trim_matches([' ', ',']), ""),
    }
}

/// Takes "week A" or "week B" off the end of a line.
fn take_turn(words: &str) -> (String, Turn) {
    let lower = words.to_ascii_lowercase();
    for (ending, turn) in [("week a", Turn::A), ("week b", Turn::B)] {
        if let Some(rest) = lower.strip_suffix(ending) {
            if !rest.ends_with(char::is_alphanumeric) {
                let rest = words[..rest.len()].trim_end_matches([' ', ',', '(']);
                return (rest.to_owned(), turn);
            }
        }
    }
    (words.to_owned(), Turn::Every)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(text: &str) -> (u16, u16, String, String, Turn) {
        let line = read(text).expect("a usable line");
        (
            line.times.0,
            line.times.1,
            line.title,
            line.place,
            line.turn,
        )
    }

    #[test]
    fn the_times_can_stand_before_or_after_the_title() {
        let wanted = (
            530,
            580,
            "Maths".to_owned(),
            "Room 12".to_owned(),
            Turn::Every,
        );
        for text in [
            "8:50-9:40 Maths, Room 12",
            "8:50 - 9:40, Maths, Room 12",
            "Maths 8:50-9:40, Room 12",
            "Maths, Room 12 (8:50-9:40)",
        ] {
            assert_eq!(line(text), wanted, "{text}");
        }
    }

    #[test]
    fn only_the_last_comma_parts_the_title_from_the_place() {
        let (_, _, title, place, _) = line("9-10 Food, health and care, B4");
        assert_eq!(
            (title.as_str(), place.as_str()),
            ("Food, health and care", "B4")
        );
        assert_eq!(line("9-10 Early shift").3, "");
    }

    #[test]
    fn a_week_named_at_the_end_is_not_part_of_the_place() {
        let (_, _, title, place, turn) = line("9-10 Art, Studio, week B");
        assert_eq!(
            (title.as_str(), place.as_str(), turn),
            ("Art", "Studio", Turn::B)
        );
        assert_eq!(line("9-10 Art week a").4, Turn::A);
        assert_eq!(line("9-10 Midweek b").4, Turn::Every);
    }

    #[test]
    fn a_line_without_times_or_without_words_says_what_is_missing() {
        assert_eq!(read("Maths, Room 12"), Err(Trouble::NoTimes));
        assert_eq!(read("10:40-09:30 Maths"), Err(Trouble::NoTimes));
        assert_eq!(read("8:50-9:40"), Err(Trouble::NoTitle));
        assert_eq!(read(""), Err(Trouble::NoTimes));
    }

    #[test]
    fn a_week_is_read_with_the_days_over_their_lines_or_in_front_of_them() {
        let week = read_week(
            "# Maya\nMonday\n8:50-9:40 Maths, Room 12\nArt 1:20-2:10, week B\n\n\
             Tue & Thu:\n9-10 French\nMon-Fri 15:00-16:00 Homework club\nFri, 9-10 PE\n",
        );
        assert!(week.problems.is_empty());
        let days: Vec<(u8, &str)> = week
            .entries
            .iter()
            .map(|entry| (entry.day, entry.title.as_str()))
            .collect();
        assert_eq!(
            days[..4],
            [(0, "Maths"), (0, "Art"), (1, "French"), (3, "French")]
        );
        assert_eq!(days.len(), 10);
        assert_eq!(days[9], (4, "PE"));
        assert_eq!(week.entries[1].turn, Turn::B);
    }

    #[test]
    fn a_letter_is_not_taken_for_a_week() {
        let week = read_week("Dear parents,\nthe trip is on Monday from 9-10.\n");
        assert!(week.entries.is_empty());
        assert_eq!(
            week.problems,
            [
                "Line 1 is left out. It has no start and end that go together.",
                "Line 2 is left out. It does not say which day."
            ]
        );
    }
}
