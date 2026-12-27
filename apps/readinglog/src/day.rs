//! Dates as people remember them: a day, a month or only a year.
//!
//! Exports leave a finish date at "2021/07" when that is all the owner knew,
//! and an owner filling in an old book by hand often knows only the year. The
//! parts that are not known are nought and are never guessed.

use kobo_sdk::clock::{Clock, Snapshot, SystemClock};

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

/// The earliest year a date can be stepped back to.
const FIRST_YEAR: u16 = 1900;

// A day of a month of a year has no better name than day.
#[allow(clippy::struct_field_names)]
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct Day {
    pub year: u16,
    /// Nought when only the year is known.
    pub month: u8,
    /// Nought when only the month is known.
    pub day: u8,
}

const fn leap(year: u16) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

const fn month_length(year: u16, month: u8) -> u8 {
    match month {
        2 if leap(year) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

impl Day {
    pub fn new(year: u16, month: u8, day: u8) -> Option<Self> {
        let real = (1000..=9999).contains(&year)
            && month <= 12
            && (month > 0 || day == 0)
            && (day == 0 || day <= month_length(year, month));
        real.then_some(Self { year, month, day })
    }

    /// Reads `2021/07/04`, `2021-07-04`, `2021/07` or `2021`.
    pub fn parse(text: &str) -> Option<Self> {
        let mut parts = text.trim().split(['/', '-']);
        let year = parts.next()?;
        if year.len() != 4 {
            return None;
        }
        let mut part = || match parts.next() {
            None => Some(0),
            Some(part) => part.parse::<u8>().ok().filter(|number| *number > 0),
        };
        let (month, day) = (part()?, part()?);
        if parts.next().is_some() {
            return None;
        }
        Self::new(year.parse().ok()?, month, day)
    }

    /// The form the log keeps, which [`Self::parse`] reads back.
    pub fn kept(self) -> String {
        match (self.month, self.day) {
            (0, _) => format!("{:04}", self.year),
            (month, 0) => format!("{:04}-{month:02}", self.year),
            (month, day) => format!("{:04}-{month:02}-{day:02}", self.year),
        }
    }

    /// The date as it is said: "4 Jul 2021", "Jul 2021", "2021", and
    /// "4 Jul" for a day in the year it is now.
    pub fn said(self, today: Option<Self>) -> String {
        let Some(month) = usize::from(self.month)
            .checked_sub(1)
            .and_then(|index| MONTHS.get(index))
            .map(|name| &name[..3])
        else {
            return self.year.to_string();
        };
        if self.day == 0 {
            return format!("{month} {}", self.year);
        }
        if today.is_some_and(|today| today.year == self.year) {
            return format!("{} {month}", self.day);
        }
        format!("{} {month} {}", self.day, self.year)
    }

    pub fn from_snapshot(now: Snapshot) -> Option<Self> {
        let date = now.date()?;
        Self::new(date.year, date.month, date.day)
    }

    /// Today on the reader's own calendar.
    pub fn today() -> Option<Self> {
        Self::from_snapshot(SystemClock::reader().now().ok()?)
    }

    /// The day before a whole date.
    pub fn yesterday(self) -> Self {
        if self.day > 1 {
            return Self {
                day: self.day - 1,
                ..self
            };
        }
        if self.month > 1 {
            let month = self.month - 1;
            return Self {
                month,
                day: month_length(self.year, month),
                ..self
            };
        }
        Self {
            year: self.year - 1,
            month: 12,
            day: 31,
        }
    }

    /// Whether `self` is certainly before `other`. A date with a part
    /// missing is compared only as far as both are known, so "2021" is not
    /// called earlier than "4 Jul 2021".
    pub fn surely_before(self, other: Self) -> bool {
        if self.year != other.year {
            return self.year < other.year;
        }
        if self.month == 0 || other.month == 0 {
            return false;
        }
        if self.month != other.month {
            return self.month < other.month;
        }
        self.day != 0 && other.day != 0 && self.day < other.day
    }

    /// Steps one part of the date for the date screen. Months and days go
    /// down to "not known", and nothing steps past `latest`.
    pub fn stepped(self, part: Part, up: bool, latest: Self) -> Self {
        let mut next = self;
        match part {
            Part::Year => {
                next.year = if up {
                    self.year.saturating_add(1)
                } else {
                    self.year.saturating_sub(1).max(FIRST_YEAR.min(self.year))
                };
            }
            Part::Month => {
                next.month = if up {
                    (self.month + 1).min(12)
                } else {
                    self.month.saturating_sub(1)
                };
            }
            Part::Day => {
                next.day = if up {
                    self.day.saturating_add(1)
                } else {
                    self.day.saturating_sub(1)
                };
            }
        }
        if next.month == 0 {
            next.day = 0;
        } else {
            next.day = next.day.min(month_length(next.year, next.month));
        }
        if latest.surely_before(next) {
            // A step into the future stops at the last date there is.
            if part == Part::Year {
                return latest;
            }
            return self;
        }
        next
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Part {
    Year,
    Month,
    Day,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(text: &str) -> Day {
        Day::parse(text).expect("a date")
    }

    #[test]
    fn dates_are_read_as_exactly_as_they_were_written() {
        for (text, kept, said) in [
            ("2021/07/04", "2021-07-04", "4 Jul 2021"),
            ("2021-07-04", "2021-07-04", "4 Jul 2021"),
            ("2021/07", "2021-07", "Jul 2021"),
            ("2021", "2021", "2021"),
        ] {
            assert_eq!(day(text).kept(), kept);
            assert_eq!(day(text).said(None), said);
            assert_eq!(day(&day(text).kept()), day(text));
        }
        assert_eq!(day("2021/07/04").said(Some(day("2021/12/25"))), "4 Jul");
    }

    #[test]
    fn a_date_that_is_not_on_the_calendar_is_refused() {
        for text in [
            "",
            "soon",
            "21/07/04",
            "2021/13/01",
            "2021/02/29",
            "2021/00/04",
            "2021/07/04/01",
            "2021/07/",
        ] {
            assert_eq!(Day::parse(text), None, "{text}");
        }
        assert!(Day::parse("2024/02/29").is_some());
    }

    #[test]
    fn a_date_with_a_part_missing_is_never_called_earlier_than_one_inside_it() {
        assert!(!day("2021").surely_before(day("2021/07/04")));
        assert!(!day("2021/07").surely_before(day("2021/07/04")));
        assert!(day("2020").surely_before(day("2021/07/04")));
        assert!(day("2021/07/03").surely_before(day("2021/07/04")));
    }

    #[test]
    fn stepping_a_date_keeps_it_on_the_calendar_and_out_of_the_future() {
        let latest = day("2026/12/25");
        assert_eq!(
            day("2024/03/31").stepped(Part::Month, false, latest),
            day("2024/02/29")
        );
        assert_eq!(
            day("2024/01/31").stepped(Part::Month, false, latest),
            day("2024")
        );
        assert_eq!(
            day("2024/01/01").stepped(Part::Day, false, latest),
            day("2024/01")
        );
        assert_eq!(latest.stepped(Part::Day, true, latest), latest);
        assert_eq!(latest.stepped(Part::Year, true, latest), latest);
        assert_eq!(
            day("2026/03/01").stepped(Part::Year, true, latest),
            latest,
            "a year too far lands on the last day there is"
        );
        assert_eq!(day("2024/03/01").yesterday(), day("2024/02/29"));
        assert_eq!(day("2024/01/01").yesterday(), day("2023/12/31"));
    }
}
