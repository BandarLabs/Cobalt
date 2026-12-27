//! Days and moments, and the arithmetic between them.
//!
//! Inside the crate a day is a count from 1 January 1970 and a moment is a
//! count of minutes from its midnight, because that is what repeats and time
//! zones are worked out on. These types are what the count is shown as.

pub(crate) const DAY_MINUTES: i64 = 24 * 60;
/// 1 January of the year 1 and 31 December 9999. Nothing a calendar can write
/// is outside them, so a sum that would leave them stops at the edge.
const FIRST: i64 = -719_162;
const LAST: i64 = 2_932_896;

/// A day in the ordinary calendar.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct Day {
    pub year: i32,
    pub month: u8,
    pub day: u8,
}

/// A moment on the reader's own clock.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct Moment {
    pub day: Day,
    /// Minutes after midnight, 0 to 1439.
    pub minute: u16,
}

impl Day {
    /// The day with this date, if there is one.
    #[must_use]
    pub fn new(year: i32, month: u8, day: u8) -> Option<Self> {
        ((1..=9999).contains(&year)
            && (1..=12).contains(&month)
            && day >= 1
            && day <= month_length(year, month))
        .then_some(Self { year, month, day })
    }

    /// Days since 1 January 1970, negative before it.
    #[must_use]
    pub fn number(self) -> i64 {
        let month = i64::from(self.month);
        // The year is counted from March, which puts the leap day last and
        // makes the lengths of the months before it a straight line.
        let year = i64::from(self.year) - i64::from(month <= 2);
        let era = year.div_euclid(400);
        let year_of_era = year.rem_euclid(400);
        let day_of_year = (153 * ((month + 9) % 12) + 2) / 5 + i64::from(self.day) - 1;
        let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
        era * 146_097 + day_of_era - 719_468
    }

    /// The day this many days after 1 January 1970.
    #[must_use]
    pub fn from_number(number: i64) -> Self {
        let shifted = number.clamp(FIRST, LAST) + 719_468;
        let era = shifted.div_euclid(146_097);
        let day_of_era = shifted.rem_euclid(146_097);
        let year_of_era =
            (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
        let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
        let from_march = (5 * day_of_year + 2) / 153;
        let day = day_of_year - (153 * from_march + 2) / 5 + 1;
        let month = if from_march < 10 {
            from_march + 3
        } else {
            from_march - 9
        };
        let year = year_of_era + era * 400 + i64::from(month <= 2);
        Self {
            year: i32::try_from(year).unwrap_or(1970),
            month: u8::try_from(month).unwrap_or(1),
            day: u8::try_from(day).unwrap_or(1),
        }
    }

    /// The day this many days later, or earlier for a negative number.
    #[must_use]
    // Every app names this step, and a day plus a day means nothing, so the
    // `Add` operator would promise more than there is.
    #[allow(clippy::should_implement_trait)]
    pub fn add(self, days: i64) -> Self {
        Self::from_number(self.number().saturating_add(days))
    }

    /// The day of the week. 0 is Monday.
    #[must_use]
    pub fn weekday(self) -> u8 {
        weekday(self.number())
    }

    /// The day it is at a moment in milliseconds since 1970, on a clock this
    /// many minutes ahead of UTC.
    #[must_use]
    pub fn from_millis(unix_ms: u64, offset_minutes: i16) -> Self {
        Moment::from_millis(unix_ms, offset_minutes).day
    }

    /// How many days `later` is after this one, negative when it is before.
    #[must_use]
    pub fn days_until(self, later: Self) -> i64 {
        later.number() - self.number()
    }

    /// The first day of this day's month.
    #[must_use]
    pub fn month_start(self) -> Self {
        Self { day: 1, ..self }
    }

    /// How many days this day's month has.
    #[must_use]
    pub fn month_length(self) -> u8 {
        month_length(self.year, self.month)
    }

    /// The same date in another month, or that month's last day where it has
    /// no such date.
    #[must_use]
    pub fn add_months(self, months: i32) -> Self {
        let count = i64::from(self.year) * 12 + i64::from(self.month) - 1 + i64::from(months);
        let count = count.clamp(12, 9999 * 12 + 11);
        let year = i32::try_from(count.div_euclid(12)).unwrap_or(self.year);
        let month = u8::try_from(count.rem_euclid(12) + 1).unwrap_or(self.month);
        Self {
            year,
            month,
            day: self.day.min(month_length(year, month)),
        }
    }

    /// The first day of this day's week, for a week beginning on `first`,
    /// where 0 is Monday and 6 is Sunday.
    #[must_use]
    pub fn week_start(self, first: u8) -> Self {
        Self::from_number(week_start(self.number(), first))
    }

    /// The number printed diaries give this day's week: the week with the
    /// year's first Thursday in it is week 1, and weeks begin on Monday.
    #[must_use]
    pub fn week_number(self) -> u8 {
        let thursday = self.week_start(0).add(3);
        let first = Self {
            year: thursday.year,
            month: 1,
            day: 1,
        };
        u8::try_from(first.days_until(thursday) / 7 + 1).unwrap_or(1)
    }
}

impl Moment {
    /// The moment this many milliseconds after 1970 began, on a clock this
    /// many minutes ahead of UTC.
    #[must_use]
    pub fn from_millis(unix_ms: u64, offset_minutes: i16) -> Self {
        let minutes = i64::try_from(unix_ms / 60_000).unwrap_or(i64::MAX / 2);
        Self::from_stamp(minutes + i64::from(offset_minutes))
    }

    /// Minutes from midnight on 1 January 1970, on the same clock.
    #[must_use]
    pub fn stamp(self) -> i64 {
        self.day.number() * DAY_MINUTES + i64::from(self.minute)
    }

    #[must_use]
    pub fn from_stamp(stamp: i64) -> Self {
        Self {
            day: Day::from_number(stamp.div_euclid(DAY_MINUTES)),
            minute: u16::try_from(stamp.rem_euclid(DAY_MINUTES)).unwrap_or(0),
        }
    }

    /// The hour and the minute, as a clock shows them.
    #[must_use]
    pub fn hour_minute(self) -> (u8, u8) {
        (
            u8::try_from(self.minute / 60).unwrap_or(0),
            u8::try_from(self.minute % 60).unwrap_or(0),
        )
    }
}

const fn leap(year: i32) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

pub(crate) const fn month_length(year: i32, month: u8) -> u8 {
    match month {
        2 if leap(year) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

pub(crate) const fn year_length(year: i32) -> i64 {
    if leap(year) {
        366
    } else {
        365
    }
}

/// The day of the week of a day number. 0 is Monday.
pub(crate) fn weekday(number: i64) -> u8 {
    // 1 January 1970 was a Thursday.
    u8::try_from((number + 3).rem_euclid(7)).unwrap_or(0)
}

/// The first day of the week a day number falls in.
pub(crate) fn week_start(number: i64, first: u8) -> i64 {
    number - i64::from((weekday(number) + 7 - first % 7) % 7)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(year: i32, month: u8, day: u8) -> Day {
        Day::new(year, month, day).expect("a day on the calendar")
    }

    #[test]
    fn every_day_of_eight_centuries_survives_being_counted() {
        let mut number = day(1600, 1, 1).number();
        let mut expected = day(1600, 1, 1);
        while expected.year < 2400 {
            assert_eq!(Day::from_number(number), expected);
            assert_eq!(expected.number(), number);
            expected = if expected.day < expected.month_length() {
                Day {
                    day: expected.day + 1,
                    ..expected
                }
            } else if expected.month < 12 {
                day(expected.year, expected.month + 1, 1)
            } else {
                day(expected.year + 1, 1, 1)
            };
            number += 1;
        }
    }

    #[test]
    fn days_are_named_from_monday() {
        // 25 December 2026 is a Friday, and 1 January 1970 was a Thursday.
        assert_eq!(day(2026, 12, 25).weekday(), 4);
        assert_eq!(day(1970, 1, 1).weekday(), 3);
        assert_eq!(day(1969, 12, 29).weekday(), 0);
    }

    #[test]
    fn a_date_that_does_not_exist_is_not_a_day() {
        assert_eq!(Day::new(2026, 2, 29), None);
        assert!(Day::new(2028, 2, 29).is_some());
        assert_eq!(Day::new(2100, 2, 29), None);
        assert_eq!(Day::new(2026, 13, 1), None);
        assert_eq!(Day::new(2026, 4, 0), None);
    }

    #[test]
    fn midnight_is_the_readers_own() {
        // 25 December 2026, 23:30 UTC.
        let late = 1_798_241_400_000;
        assert_eq!(Day::from_millis(late, 0), day(2026, 12, 25));
        assert_eq!(Day::from_millis(late, 60), day(2026, 12, 26));
        assert_eq!(
            Moment::from_millis(late, 330),
            Moment {
                day: day(2026, 12, 26),
                minute: 5 * 60
            }
        );
        assert_eq!(
            Moment::from_millis(late, -300).hour_minute(),
            (18, 30),
            "New York is five hours behind in December"
        );
    }

    #[test]
    fn stepping_by_months_stops_at_the_end_of_a_short_one() {
        assert_eq!(day(2026, 1, 31).add_months(1), day(2026, 2, 28));
        assert_eq!(day(2026, 1, 31).add_months(-2), day(2025, 11, 30));
        assert_eq!(day(2026, 12, 1).add_months(1), day(2027, 1, 1));
        assert_eq!(day(2026, 3, 1).add_months(-3), day(2025, 12, 1));
    }

    #[test]
    fn weeks_begin_where_they_are_asked_to() {
        assert_eq!(day(2026, 12, 25).week_start(0), day(2026, 12, 21));
        assert_eq!(day(2026, 12, 25).week_start(6), day(2026, 12, 20));
        assert_eq!(day(2026, 12, 20).week_start(6), day(2026, 12, 20));
        assert_eq!(day(2026, 12, 20).week_start(0), day(2026, 12, 14));
    }

    #[test]
    fn weeks_are_numbered_as_a_printed_diary_numbers_them() {
        // The years either side of a 53-week year are where this goes wrong.
        assert_eq!(day(2026, 12, 31).week_number(), 53);
        assert_eq!(day(2027, 1, 3).week_number(), 53);
        assert_eq!(day(2027, 1, 4).week_number(), 1);
        assert_eq!(day(2024, 12, 30).week_number(), 1);
        assert_eq!(day(2026, 1, 1).week_number(), 1);
    }

    #[test]
    fn a_sum_that_leaves_the_calendar_stops_at_its_edge() {
        assert_eq!(day(9999, 12, 31).add(400), day(9999, 12, 31));
        assert_eq!(day(1, 1, 1).add(-1), day(1, 1, 1));
        assert_eq!(day(2026, 1, 1).add(i64::MAX), day(9999, 12, 31));
        assert_eq!(day(9999, 6, 1).add_months(400).year, 9999);
    }
}
