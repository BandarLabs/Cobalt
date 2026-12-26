//! The days there is an article for.

use kobo_sdk::clock::Date;

/// The first day the encyclopedia's feed answers for.
pub const FIRST: Date = Date {
    year: 2016,
    month: 1,
    day: 1,
};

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

const DAYS: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];

/// Earlier dates come first.
#[must_use]
pub const fn order(date: Date) -> (u16, u8, u8) {
    (date.year, date.month, date.day)
}

#[must_use]
pub fn month_name(month: u8) -> &'static str {
    MONTHS[usize::from(month.clamp(1, 12)) - 1]
}

#[must_use]
pub const fn days_in(year: u16, month: u8) -> u8 {
    match month {
        2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

fn weekday(date: Date) -> &'static str {
    // Sakamoto's rule, with January and February counted as the end of the
    // year before.
    const SHIFT: [u32; 12] = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
    let month = usize::from(date.month.clamp(1, 12)) - 1;
    let year = u32::from(date.year) - u32::from(month < 2);
    let day = (year + year / 4 - year / 100 + year / 400 + SHIFT[month] + u32::from(date.day)) % 7;
    DAYS[day as usize]
}

/// "Friday 25 December 2026".
#[must_use]
pub fn spoken(date: Date) -> String {
    format!("{} {}", without_year(date), date.year)
}

/// "Friday 25 December", for a bar, where the year says nothing.
#[must_use]
pub fn without_year(date: Date) -> String {
    format!("{} {} {}", weekday(date), date.day, month_name(date.month))
}

/// A date as it is saved, `2026-12-25`.
#[must_use]
pub fn read_date(text: &str) -> Option<Date> {
    let mut parts = text.splitn(3, '-');
    let date = Date {
        year: parts.next()?.parse().ok()?,
        month: parts.next()?.parse().ok()?,
        day: parts.next()?.parse().ok()?,
    };
    ((1..=12).contains(&date.month) && (1..=days_in(date.year, date.month)).contains(&date.day))
        .then_some(date)
}

/// The month being looked at in the page of days.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Month {
    pub year: u16,
    pub month: u8,
}

impl Month {
    #[must_use]
    pub const fn of(date: Date) -> Self {
        Self {
            year: date.year,
            month: date.month,
        }
    }

    const fn index(self) -> i32 {
        self.year as i32 * 12 + self.month as i32 - 1
    }

    /// The month `by` months away, kept between the first there is an article
    /// for and the one `today` is in.
    #[must_use]
    pub fn moved(self, by: i32, today: Date) -> Self {
        let index = (self.index() + by).clamp(
            Self::of(FIRST).index(),
            Self::of(today).index().max(Self::of(FIRST).index()),
        );
        Self {
            year: u16::try_from(index / 12).unwrap_or(FIRST.year),
            month: u8::try_from(index % 12 + 1).unwrap_or(1),
        }
    }

    /// The last day in it that has come.
    #[must_use]
    pub fn last_day(self, today: Date) -> u8 {
        if self == Self::of(today) {
            today.day
        } else {
            days_in(self.year, self.month)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CHRISTMAS: Date = Date {
        year: 2026,
        month: 12,
        day: 25,
    };

    #[test]
    fn a_date_is_written_out_with_its_day_of_the_week() {
        assert_eq!(spoken(CHRISTMAS), "Friday 25 December 2026");
        assert_eq!(
            spoken(Date {
                year: 2020,
                month: 2,
                day: 29
            }),
            "Saturday 29 February 2020"
        );
    }

    #[test]
    fn a_date_that_is_not_on_the_calendar_is_not_read() {
        assert_eq!(read_date("2026-12-25"), Some(CHRISTMAS));
        for wrong in ["2026-02-29", "2026-13-01", "2026-00-10", "today", ""] {
            assert_eq!(read_date(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn months_stop_at_the_first_article_and_at_today() {
        let now = Month::of(CHRISTMAS);
        assert_eq!(now.moved(1, CHRISTMAS), now);
        assert_eq!(
            now.moved(-12, CHRISTMAS),
            Month {
                year: 2025,
                month: 12
            }
        );
        assert_eq!(now.moved(-2_000, CHRISTMAS), Month::of(FIRST));
        assert_eq!(now.last_day(CHRISTMAS), 25);
        assert_eq!(now.moved(-1, CHRISTMAS).last_day(CHRISTMAS), 30);
    }
}
