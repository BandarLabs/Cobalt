//! Days, counted and written out.
//!
//! Every newspaper here is found by the month and day it was printed, so a day
//! is a count that can be compared and stepped, turned into a year, month and
//! day only where a screen or an address needs one.

/// A day, counted from the first of January 1970.
#[derive(Clone, Copy, Debug, Default, Eq, Ord, PartialEq, PartialOrd)]
pub struct Day(pub i32);

pub const MONTHS: [&str; 12] = [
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

const WEEKDAYS: [&str; 7] = [
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
    "Sunday",
];

impl Day {
    /// The day with this name, or nothing when there was no such day.
    pub fn new(year: i32, month: u8, day: u8) -> Option<Self> {
        if !(1..=9999).contains(&year)
            || !(1..=12).contains(&month)
            || !(1..=month_length(year, month)).contains(&day)
        {
            return None;
        }
        // Years are counted from March so that the leap day falls at the end
        // of one, which leaves every other day of the year in a fixed place.
        // This is the published civil calendar arithmetic of Howard Hinnant.
        let year = if month <= 2 { year - 1 } else { year };
        let era = year.div_euclid(400);
        let of_era = year.rem_euclid(400);
        let month = i32::from(month);
        let from_march = if month > 2 { month - 3 } else { month + 9 };
        let of_year = (153 * from_march + 2) / 5 + i32::from(day) - 1;
        let days = of_era * 365 + of_era / 4 - of_era / 100 + of_year;
        Some(Self(era * 146_097 + days - 719_468))
    }

    /// Reads the eight digits the newspaper lists are written with.
    pub fn from_digits(text: &str) -> Option<Self> {
        if text.len() != 8 || !text.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        Self::new(
            text[..4].parse().ok()?,
            text[4..6].parse().ok()?,
            text[6..].parse().ok()?,
        )
    }

    pub fn digits(self) -> String {
        let (year, month, day) = self.date();
        format!("{year:04}{month:02}{day:02}")
    }

    /// The year, month and day.
    pub fn date(self) -> (i32, u8, u8) {
        let shifted = self.0 + 719_468;
        let era = shifted.div_euclid(146_097);
        let of_era = shifted.rem_euclid(146_097);
        let year_of_era = (of_era - of_era / 1460 + of_era / 36_524 - of_era / 146_096) / 365;
        let of_year = of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
        let from_march = (5 * of_year + 2) / 153;
        let day = of_year - (153 * from_march + 2) / 5 + 1;
        let month = if from_march < 10 {
            from_march + 3
        } else {
            from_march - 9
        };
        let year = year_of_era + era * 400 + i32::from(month <= 2);
        (
            year,
            u8::try_from(month).unwrap_or(1),
            u8::try_from(day).unwrap_or(1),
        )
    }

    pub fn weekday(self) -> &'static str {
        // The first of January 1970 was a Thursday.
        let index = (self.0 + 3).rem_euclid(7);
        WEEKDAYS[usize::try_from(index).unwrap_or(0)]
    }

    /// The day in words, as "10 December 1919".
    pub fn words(self) -> String {
        let (year, month, day) = self.date();
        format!("{} {year}", MonthDay { month, day }.words())
    }
}

fn is_leap(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

pub fn month_length(year: i32, month: u8) -> u8 {
    match month {
        4 | 6 | 9 | 11 => 30,
        2 if is_leap(year) => 29,
        2 => 28,
        _ => 31,
    }
}

/// A day of the year with no year to it: the day whose papers are listed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MonthDay {
    pub month: u8,
    pub day: u8,
}

impl MonthDay {
    pub fn new(month: u8, day: u8) -> Option<Self> {
        // 1904 stands for any leap year, because the leap day has papers too.
        Day::new(1904, month, day).map(|_| Self { month, day })
    }

    pub fn words(self) -> String {
        let month = usize::from(self.month.clamp(1, 12)) - 1;
        format!("{} {}", self.day, MONTHS[month])
    }

    /// The day after, or before, going round the end of the year.
    pub fn stepped(self, forward: bool) -> Self {
        let Some(day) = Day::new(1904, self.month, self.day) else {
            return self;
        };
        let (_, month, day) = Day(if forward { day.0 + 1 } else { day.0 - 1 }).date();
        Self { month, day }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_day_survives_being_counted_and_named_again() {
        for (year, month, day) in [(1797, 3, 1), (1900, 2, 28), (1919, 12, 10), (1970, 1, 1)] {
            let counted = Day::new(year, month, day).unwrap();
            assert_eq!(counted.date(), (year, month, day));
        }
        assert_eq!(Day::new(1970, 1, 1), Some(Day(0)));
    }

    #[test]
    fn a_day_that_never_was_is_refused() {
        assert_eq!(Day::new(1900, 2, 29), None);
        assert_eq!(Day::new(1919, 13, 1), None);
        assert_eq!(Day::from_digits("1919121"), None);
        assert_eq!(Day::from_digits("19191x10"), None);
    }

    #[test]
    fn the_weekday_printed_on_the_paper_is_the_weekday_named() {
        let day = Day::from_digits("19191210").unwrap();
        assert_eq!(day.weekday(), "Wednesday");
        assert_eq!(day.words(), "10 December 1919");
        assert_eq!(day.digits(), "19191210");
        // The Colored American of this day is headed Saturday.
        assert_eq!(Day::from_digits("19000616").unwrap().weekday(), "Saturday");
    }

    #[test]
    fn stepping_through_the_days_goes_round_the_year_and_through_the_leap_day() {
        let last = MonthDay::new(12, 31).unwrap();
        assert_eq!(last.stepped(true), MonthDay { month: 1, day: 1 });
        assert_eq!(last.stepped(true).stepped(false), last);
        let february = MonthDay::new(2, 28).unwrap();
        assert_eq!(february.stepped(true), MonthDay { month: 2, day: 29 });
        assert_eq!(MonthDay::new(2, 30), None);
    }
}
