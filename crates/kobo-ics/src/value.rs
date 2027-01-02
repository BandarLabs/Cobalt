//! Dates, times and lengths as a calendar file writes them.

use crate::day::{Day, DAY_MINUTES};

/// A date or a time, with what it needs to become a moment.
///
/// The minutes count from 1 January 1970 on the clock the variant names.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(crate) enum Time {
    /// A whole day, by its number.
    Day(i64),
    /// The same time wherever the reader is.
    Floating(i64),
    Utc(i64),
    /// On the clock of a place, which is an index into the file's zones.
    Zoned(i64, usize),
}

/// A whole number from plain digits. `parse` alone would take a sign.
fn digits(text: &str) -> Option<i64> {
    (!text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit()))
        .then(|| text.parse().ok())
        .flatten()
}

/// `20261224`, as a day number.
pub(crate) fn date(text: &str) -> Option<i64> {
    if text.len() != 8 || !text.is_ascii() {
        return None;
    }
    let year = i32::try_from(digits(&text[..4])?).ok()?;
    let month = u8::try_from(digits(&text[4..6])?).ok()?;
    let day = u8::try_from(digits(&text[6..])?).ok()?;
    Day::new(year, month, day).map(Day::number)
}

/// `20261224`, `20261224T090000` or `20261224T090000Z`. `zone` is the place a
/// time without a `Z` belongs to, if the file names one.
pub(crate) fn time(text: &str, zone: Option<usize>) -> Option<Time> {
    let text = text.trim();
    let Some((day, clock)) = text.split_once(['T', 't']) else {
        return date(text).map(Time::Day);
    };
    let day = date(day)?;
    let (clock, utc) = match clock.strip_suffix(['Z', 'z']) {
        Some(clock) => (clock, true),
        None => (clock, false),
    };
    if !clock.is_ascii() || !matches!(clock.len(), 4 | 6) {
        return None;
    }
    let (hour, minute) = (digits(&clock[..2])?, digits(&clock[2..4])?);
    if clock.len() == 6 {
        digits(&clock[4..]).filter(|second| *second <= 60)?;
    }
    // Some programs end a day at 24:00, which is the next day's midnight.
    if hour > 24 || minute > 59 || (hour == 24 && minute != 0) {
        return None;
    }
    let stamp = day * DAY_MINUTES + hour * 60 + minute;
    Some(if utc {
        Time::Utc(stamp)
    } else {
        zone.map_or(Time::Floating(stamp), |zone| Time::Zoned(stamp, zone))
    })
}

/// `P1D`, `PT1H30M` or `P2W`, in minutes.
pub(crate) fn duration(text: &str) -> Option<i64> {
    let text = text.trim();
    let (negative, text) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text.strip_prefix('+').unwrap_or(text)),
    };
    let mut rest = text.strip_prefix(['P', 'p'])?;
    let mut minutes = 0_i64;
    let mut clock = false;
    let mut found = false;
    while !rest.is_empty() {
        if let Some(after) = rest.strip_prefix(['T', 't']) {
            rest = after;
            clock = true;
            continue;
        }
        let end = rest.find(|letter: char| !letter.is_ascii_digit())?;
        // Six digits of minutes is already most of a year.
        let count = digits(&rest[..end]).filter(|count| *count < 10_000_000)?;
        minutes += match rest.as_bytes()[end].to_ascii_uppercase() {
            b'W' => count * 7 * DAY_MINUTES,
            b'D' => count * DAY_MINUTES,
            b'H' if clock => count * 60,
            b'M' if clock => count,
            b'S' if clock => count / 60,
            _ => return None,
        };
        found = true;
        rest = &rest[end + 1..];
    }
    found.then_some(if negative { -minutes } else { minutes })
}

/// `+0100` or `-0330`, in minutes ahead of UTC.
pub(crate) fn offset(text: &str) -> Option<i64> {
    let text = text.trim();
    let (sign, rest) = match text.as_bytes().first()? {
        b'-' => (-1, &text[1..]),
        b'+' => (1, &text[1..]),
        _ => (1, text),
    };
    if !rest.is_ascii() || !matches!(rest.len(), 4 | 6) {
        return None;
    }
    let (hours, minutes) = (digits(&rest[..2])?, digits(&rest[2..4])?);
    (hours <= 15 && minutes <= 59).then_some(sign * (hours * 60 + minutes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_and_times_are_read_on_the_clock_they_name() {
        let christmas = Day::new(2026, 12, 25).expect("a day").number();
        assert_eq!(time("20261225", Some(3)), Some(Time::Day(christmas)));
        let nine = christmas * DAY_MINUTES + 540;
        assert_eq!(time("20261225T090000", None), Some(Time::Floating(nine)));
        assert_eq!(time("20261225T090000", Some(3)), Some(Time::Zoned(nine, 3)));
        assert_eq!(time("20261225T090000Z", Some(3)), Some(Time::Utc(nine)));
        assert_eq!(time("20261225T0900", None), Some(Time::Floating(nine)));
        assert_eq!(
            time("20261225T240000", None),
            Some(Time::Floating((christmas + 1) * DAY_MINUTES))
        );
    }

    #[test]
    fn a_time_that_is_not_one_is_refused_rather_than_guessed_at() {
        for text in [
            "",
            "T",
            "2026",
            "20260229",
            "20261225T",
            "20261225T250000",
            "20261225T096100",
            "20261225T0900+1",
            "+0261225",
            "2026\u{e9}\u{e9}",
            "20261225T\u{e9}\u{e9}\u{e9}",
        ] {
            assert_eq!(time(text, None), None, "{text:?}");
        }
    }

    #[test]
    fn lengths_add_up_their_parts() {
        assert_eq!(duration("PT1H30M"), Some(90));
        assert_eq!(duration("P1DT2H"), Some(26 * 60));
        assert_eq!(duration("+P2W"), Some(14 * DAY_MINUTES));
        assert_eq!(duration("-PT15M"), Some(-15));
        assert_eq!(duration("PT3600S"), Some(60));
        for text in [
            "",
            "P",
            "PT",
            "1H",
            "P1H",
            "PT1",
            "P1X",
            "PT99999999999999999999H",
        ] {
            assert_eq!(duration(text), None, "{text:?}");
        }
    }

    #[test]
    fn offsets_from_utc_are_signed() {
        assert_eq!(offset("+0100"), Some(60));
        assert_eq!(offset("-0330"), Some(-210));
        assert_eq!(offset("+054500"), Some(345));
        assert_eq!(offset("0000"), Some(0));
        for text in ["", "+", "+1", "+2500", "+01:00", "\u{e9}\u{e9}"] {
            assert_eq!(offset(text), None, "{text:?}");
        }
    }
}
