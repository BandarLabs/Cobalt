//! Days and times as people write them.

use crate::words;

/// Minutes in a day.
pub const DAY: u16 = 24 * 60;
/// The longest an entry may last. A longer one is nearly always a slip in one
/// of its two times.
const LONGEST: u16 = 14 * 60;

/// Whether a written time says which half of the day it is in.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Half {
    /// "8:50" can be either.
    Open,
    /// "8:50 am" says so.
    Named,
    /// "08:50" and "14:10" are on a 24-hour clock.
    Counted,
}

/// A time somebody wrote, with what it leaves open.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Written {
    minute: u16,
    half: Half,
}

/// Takes a time off the front of a text and returns what follows it.
fn take_time(text: &str) -> Option<(Written, &str)> {
    let digits = text.bytes().take_while(u8::is_ascii_digit).count();
    if !(1..=4).contains(&digits) {
        return None;
    }
    let (figures, mut rest) = text.split_at(digits);
    let number: u16 = figures.parse().ok()?;
    let (mut hour, mut minute) = if digits > 2 {
        (number / 100, number % 100)
    } else {
        (number, 0)
    };
    if digits <= 2 {
        let after = rest.strip_prefix([':', '.', 'h', 'H']);
        if let Some(after) = after {
            if let Some(two) = two_digits(after) {
                minute = two;
                rest = &after[2..];
                // Spreadsheets write out the seconds.
                if let Some(seconds) = rest.strip_prefix(':') {
                    if two_digits(seconds).is_some() {
                        rest = &seconds[2..];
                    }
                }
            }
        }
    }
    let mut half = if (1..=12).contains(&hour) && !figures.starts_with('0') {
        Half::Open
    } else {
        Half::Counted
    };
    if let Some((afternoon, after)) = take_half(rest) {
        if !(1..=12).contains(&hour) {
            return None;
        }
        hour = hour % 12 + if afternoon { 12 } else { 0 };
        half = Half::Named;
        rest = after;
    }
    if rest.starts_with(|next: char| next.is_ascii_digit()) {
        return None;
    }
    let all = hour * 60 + minute;
    (minute < 60 && all <= DAY).then_some((Written { minute: all, half }, rest))
}

fn two_digits(text: &str) -> Option<u16> {
    let two = text.get(..2)?;
    if !two.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    two.parse().ok()
}

/// "am" or "pm" at the front of a text: whether it is after noon, and what
/// follows.
fn take_half(text: &str) -> Option<(bool, &str)> {
    let text = text.trim_start();
    let letter = text.chars().next()?;
    let afternoon = match letter {
        'a' | 'A' => false,
        'p' | 'P' => true,
        _ => return None,
    };
    let rest = text[1..].strip_prefix('.').unwrap_or(&text[1..]);
    let rest = rest.strip_prefix(['m', 'M'])?;
    let rest = rest.strip_prefix('.').unwrap_or(rest);
    (!rest.starts_with(char::is_alphanumeric)).then_some((afternoon, rest))
}

/// Reads a text that is a time and nothing else.
pub fn read_time(text: &str) -> Option<Written> {
    let (time, rest) = take_time(text.trim())?;
    rest.trim().is_empty().then_some(time)
}

/// Settles two times into a start and an end, in minutes from the midnight
/// before the start.
///
/// School timetables are full of "1:20 to 2:10", which nobody reads as the
/// middle of the night. A time that leaves it open is taken to be in the part
/// of the day that makes the two of them an ordinary day's work.
pub fn settle(start: Written, end: Written) -> Option<(u16, u16)> {
    let noon = DAY / 2;
    let mut from = start.minute;
    let mut to = end.minute;
    if start.half == Half::Open {
        if end.half == Half::Open {
            if (60..6 * 60).contains(&from) {
                from += noon;
            }
        } else if end.half == Half::Named {
            // "2 to 3:30 pm" is one afternoon and "9 to 5 pm" is a day.
            let morning = from % noon;
            if morning + noon < to || (morning >= to && to < noon) {
                from = morning + noon;
            } else {
                from = morning;
            }
        }
    }
    if end.half == Half::Open && to <= from {
        to %= noon;
        while to <= from {
            to += noon;
        }
    }
    if to <= from {
        to += DAY;
    }
    (from < DAY && to - from <= LONGEST).then_some((from, to))
}

/// Takes a start and an end off the front of a text.
fn take_range(text: &str) -> Option<((u16, u16), &str)> {
    let (start, rest) = take_time(text)?;
    let rest = rest.trim_start();
    let rest = rest
        .strip_prefix([
            '-', '\u{2010}', '\u{2011}', '\u{2012}', '\u{2013}', '\u{2014}',
        ])
        .or_else(|| rest.strip_prefix("to "))
        .or_else(|| rest.strip_prefix("until "))?;
    let (end, rest) = take_time(rest.trim_start())?;
    Some((settle(start, end)?, rest))
}

/// Reads a text that is a start and an end and nothing else.
pub fn read_range(text: &str) -> Option<(u16, u16)> {
    let (range, rest) = take_range(text.trim())?;
    rest.trim().is_empty().then_some(range)
}

/// Finds a start and an end anywhere in a text, and returns them with the
/// text before and after them.
pub fn find_range(text: &str) -> Option<((u16, u16), &str, &str)> {
    let mut begins = true;
    for (at, letter) in text.char_indices() {
        if begins && letter.is_ascii_digit() {
            if let Some((range, rest)) = take_range(&text[at..]) {
                if !rest.starts_with(char::is_alphanumeric) {
                    return Some((range, &text[..at], rest));
                }
            }
        }
        begins = !letter.is_alphanumeric() && !matches!(letter, ':' | '.' | '-');
    }
    None
}

/// The day a word names: "Monday", "Mon", "mo", or 1 for Monday to 7.
pub fn read_day(word: &str) -> Option<u8> {
    let word = word.trim().trim_end_matches('.').to_lowercase();
    if let Ok(number) = word.parse::<u8>() {
        return (1..=7).contains(&number).then(|| number - 1);
    }
    let word = word
        .strip_suffix('s')
        .filter(|word| word.ends_with("day"))
        .unwrap_or(&word);
    if word.chars().count() < 2 {
        return None;
    }
    (0..7).find(|day| words::day_name(*day).to_lowercase().starts_with(word))
}

/// The days a cell names: "Mon", "Mon, Wed" or "Mon-Fri".
pub fn read_days(text: &str) -> Option<Vec<u8>> {
    let mut days = Vec::new();
    let spaced = text.replace(" - ", "-").replace(" to ", "-");
    for word in spaced.split([',', ';', '/', '&', '+', ' ']) {
        if word.is_empty() || word == "and" {
            continue;
        }
        match word.split_once(['-', '\u{2013}']) {
            Some((first, last)) => {
                let (first, last) = (read_day(first)?, read_day(last)?);
                let length = (last + 7 - first) % 7;
                days.extend((0..=length).map(|on| (first + on) % 7));
            }
            None => days.push(read_day(word)?),
        }
    }
    days.sort_unstable();
    days.dedup();
    (!days.is_empty()).then_some(days)
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn at(hour: u16, minute: u16) -> u16 {
        hour * 60 + minute
    }

    #[test]
    fn a_time_is_read_however_it_is_written() {
        for (text, minute) in [
            ("08:50", at(8, 50)),
            ("8.50", at(8, 50)),
            ("850", at(8, 50)),
            ("0850", at(8, 50)),
            ("8h50", at(8, 50)),
            ("08:50:00", at(8, 50)),
            ("9", at(9, 0)),
            ("2:30 pm", at(14, 30)),
            ("2.30p.m.", at(14, 30)),
            ("12 am", 0),
            ("12:15pm", at(12, 15)),
            ("24:00", DAY),
        ] {
            let read = read_time(text).map(|time| time.minute);
            assert_eq!(read, Some(minute), "{text}");
        }
        for text in [
            "", "8:5", "8:75", "25:00", "24:01", "13 pm", "12345", "Room 4", "8:50x",
        ] {
            assert_eq!(read_time(text), None, "{text}");
        }
    }

    #[test]
    fn two_times_settle_into_an_ordinary_day() {
        for (text, range) in [
            ("08:50-09:40", (at(8, 50), at(9, 40))),
            ("8:50 - 9:40", (at(8, 50), at(9, 40))),
            ("1:20-2:10", (at(13, 20), at(14, 10))),
            ("12:30\u{2013}1:20", (at(12, 30), at(13, 20))),
            ("11:50 to 12:40", (at(11, 50), at(12, 40))),
            ("9-5", (at(9, 0), at(17, 0))),
            ("9-5pm", (at(9, 0), at(17, 0))),
            ("2-3:30 pm", (at(14, 0), at(15, 30))),
            ("9-11 am", (at(9, 0), at(11, 0))),
            ("10 am-6", (at(10, 0), at(18, 0))),
            ("5-13", (at(5, 0), at(13, 0))),
            ("06:00-14:00", (at(6, 0), at(14, 0))),
        ] {
            assert_eq!(read_range(text), Some(range), "{text}");
        }
    }

    #[test]
    fn a_night_shift_ends_after_it_starts() {
        assert_eq!(read_range("22:00-06:00"), Some((at(22, 0), at(30, 0))));
        assert_eq!(read_range("10pm-6"), Some((at(22, 0), at(30, 0))));
        assert_eq!(read_range("8pm-12"), Some((at(20, 0), at(24, 0))));
    }

    #[test]
    fn an_end_before_the_start_is_refused_and_not_taken_for_the_next_day() {
        assert_eq!(read_range("10:40-09:30"), None);
        assert_eq!(read_range("09:00-09:00"), None);
        assert_eq!(read_range("24:00-02:00"), None);
    }

    #[test]
    fn a_range_is_found_among_other_words() {
        assert_eq!(
            find_range("Maths 8:50-9:40, Room 12"),
            Some(((at(8, 50), at(9, 40)), "Maths ", ", Room 12"))
        );
        assert_eq!(
            find_range("Year 12 maths 8:50-9:40").map(|found| found.1),
            Some("Year 12 maths ")
        );
        assert_eq!(find_range("Maths, Room 12"), None);
        assert_eq!(find_range("Room B2-14 maths"), None);
    }

    #[test]
    fn days_are_read_as_names_numbers_lists_and_spans() {
        assert_eq!(read_day("Wed."), Some(2));
        assert_eq!(read_day("thursdays"), Some(3));
        assert_eq!(read_day("7"), Some(6));
        assert_eq!(read_day("m"), None);
        assert_eq!(read_day("Maths"), None);
        assert_eq!(read_days("Mon, Wed & Fri"), Some(vec![0, 2, 4]));
        assert_eq!(read_days("Mon-Fri"), Some(vec![0, 1, 2, 3, 4]));
        assert_eq!(read_days("Sat to Mon"), Some(vec![0, 5, 6]));
        assert_eq!(read_days("Mon and lunch"), None);
    }

    #[test]
    fn times_written_either_way_are_read_back_as_they_were() {
        use crate::words::clock;
        use kobo_sdk::clock::{learn_time_format, TimeFormat};
        for format in [TimeFormat::Hours12, TimeFormat::Hours24] {
            learn_time_format(format);
            for (from, to) in [
                (at(8, 50), at(9, 40)),
                (at(11, 30), at(12, 15)),
                (at(0, 5), at(13, 0)),
            ] {
                let typed = format!("{}-{}", clock(from), clock(to));
                assert_eq!(read_range(&typed), Some((from, to)), "{typed}");
            }
        }
        learn_time_format(TimeFormat::Hours24);
    }
}
