//! The story for tonight, and the date it stands under.

use crate::stories::{self, Story};
use kobo_sdk::clock::{Date, Snapshot};
use std::sync::LazyLock;

const NAMES: [&str; 7] = [
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
    "Sunday",
];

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

const DAY_MILLIS: u64 = 86_400_000;

/// The longest a story for one evening takes, in minutes, and the shortest
/// that is still an evening's reading.
const EVENING: std::ops::RangeInclusive<u32> = 8..=35;

/// The kind of story that suits the end of December.
const CHRISTMAS: &str = "H";

fn date(day: i64) -> Option<Date> {
    Snapshot {
        unix_millis: u64::try_from(day).ok()?.checked_mul(DAY_MILLIS)?,
        monotonic_millis: 0,
        utc_offset_minutes: 0,
    }
    .date()
}

/// A day counted from the first of January 1970, as "Friday 25 December
/// 2026".
pub fn spoken(day: i64) -> String {
    let Some(date) = date(day) else {
        return String::new();
    };
    // The first of January 1970 was a Thursday.
    let weekday = usize::try_from((day + 3).rem_euclid(7)).unwrap_or(0);
    let month = MONTHS[usize::from(date.month.clamp(1, 12)) - 1];
    format!("{} {} {month} {}", NAMES[weekday], date.day, date.year)
}

/// The stories an evening is made of, in the order of their short names, so
/// one author does not come up for a week.
fn evenings(is_christmas: bool) -> Vec<&'static Story> {
    let mut good: Vec<&Story> = stories::all()
        .iter()
        .filter(|story| EVENING.contains(&story.minutes()) && !story.start.is_empty())
        .filter(|story| !is_christmas || story.is(CHRISTMAS))
        .collect();
    good.sort_by_key(|story| story.key);
    good
}

static ANY: LazyLock<Vec<&'static Story>> = LazyLock::new(|| evenings(false));
static WINTER: LazyLock<Vec<&'static Story>> = LazyLock::new(|| evenings(true));

/// The story for a day. Every reader has the same one, and all of them come
/// round before one does again. The last two weeks of December have stories
/// of their own.
pub fn tonight(today: Option<i64>) -> Option<&'static Story> {
    let day = today.unwrap_or(0);
    let is_christmas = date(day).is_some_and(|date| date.month == 12 && date.day >= 18);
    let good: &[&Story] = if is_christmas && WINTER.len() >= 14 {
        &WINTER
    } else {
        &ANY
    };
    let night = usize::try_from(day.max(0)).unwrap_or(0);
    good.get(night * step(good.len()) % good.len().max(1))
        .copied()
        .or_else(|| stories::all().first())
}

/// How far to go down the list each night: about three eighths of it, and
/// with no factor in common with its length.
fn step(count: usize) -> usize {
    let common = |a: usize, b: usize| {
        let (mut a, mut b) = (a, b);
        while b > 0 {
            (a, b) = (b, a % b);
        }
        a
    };
    (count * 3 / 8 + 1..count.max(2))
        .find(|step| common(*step, count) == 1)
        .unwrap_or(1)
}

#[cfg(test)]
mod tests {
    use super::{spoken, tonight, ANY, WINTER};
    use std::collections::BTreeSet;

    /// Friday 25 December 2026.
    const CHRISTMAS_DAY: i64 = 20_812;

    #[test]
    fn a_day_is_written_out_in_words() {
        assert_eq!(spoken(CHRISTMAS_DAY), "Friday 25 December 2026");
        assert_eq!(spoken(0), "Thursday 1 January 1970");
        assert_eq!(spoken(-1), "");
    }

    #[test]
    fn every_night_has_its_own_story_until_all_of_them_have_been_told() {
        assert!(ANY.len() > 300, "{}", ANY.len());
        assert!(WINTER.len() >= 14, "{}", WINTER.len());
        // The first of January 2027 and the eleven months after it.
        let nights: Vec<&str> = (0..340)
            .filter_map(|night| tonight(Some(CHRISTMAS_DAY + 7 + night)))
            .map(|story| story.key)
            .collect();
        let different: BTreeSet<&str> = nights.iter().copied().collect();
        assert_eq!(different.len(), nights.len().min(ANY.len()));
    }

    #[test]
    fn the_end_of_december_has_stories_of_its_own() {
        let eves: BTreeSet<&str> = (-7..=6)
            .filter_map(|night| tonight(Some(CHRISTMAS_DAY + night)))
            .map(|story| {
                assert!(story.is("H"), "{}", story.key);
                story.key
            })
            .collect();
        assert_eq!(eves.len(), 14);
    }

    #[test]
    fn a_reader_that_does_not_know_the_date_still_has_a_story() {
        assert!(tonight(None).is_some());
        assert!(tonight(Some(-5)).is_some());
        assert!(tonight(Some(i64::from(u32::MAX))).is_some());
    }
}
