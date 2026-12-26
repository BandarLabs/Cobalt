//! The days of the week a novel is read on, and dates as people write them.
//!
//! A day is a number counted from the first of January 1970, on the reader's
//! own calendar.

use kobo_sdk::clock::{Date, Snapshot};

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

/// Which days of the week a part is for, Monday in the lowest bit.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Days(u8);

impl Default for Days {
    fn default() -> Self {
        Self::EVERY
    }
}

impl Days {
    pub const EVERY: Self = Self(0b111_1111);
    const WEEKDAYS: Self = Self(0b001_1111);
    const WEEKEND: Self = Self(0b110_0000);

    /// The days a saved number stands for. One with no days in it would never
    /// come round, so it is refused.
    pub fn from_bits(bits: u8) -> Option<Self> {
        (bits != 0 && bits <= Self::EVERY.0).then_some(Self(bits))
    }

    pub const fn bits(self) -> u8 {
        self.0
    }

    /// Whether this weekday is one of them, counted from Monday.
    pub const fn has(self, weekday: usize) -> bool {
        (self.0 >> weekday) & 1 == 1
    }

    /// Whether a part may be read on this day.
    pub fn has_day(self, day: i64) -> bool {
        self.has(weekday(day))
    }

    /// Adds a weekday or takes it out. The last one stays.
    pub fn toggle(&mut self, weekday: usize) {
        if let Some(next) = Self::from_bits(self.0 ^ (1 << weekday)) {
            *self = next;
        }
    }

    /// The first of these days that is `day` or later.
    pub fn on_or_after(self, day: i64) -> i64 {
        (day..day + 7).find(|day| self.has_day(*day)).unwrap_or(day)
    }

    /// The days in words.
    pub fn words(self) -> String {
        match self {
            Self::EVERY => "every day".to_owned(),
            Self::WEEKDAYS => "Monday to Friday".to_owned(),
            Self::WEEKEND => "Saturday and Sunday".to_owned(),
            _ => {
                let days: Vec<usize> = (0..7).filter(|day| self.has(*day)).collect();
                let (first, last) = (days[0], days[days.len() - 1]);
                if days.len() > 2 && last - first + 1 == days.len() {
                    return format!("{} to {}", name(first), name(last));
                }
                let days: Vec<&str> = days.into_iter().map(short).collect();
                days.join(", ")
            }
        }
    }
}

/// The three letters a weekday is shortened to, counted from Monday.
fn short(weekday: usize) -> &'static str {
    &NAMES[weekday % 7][..3]
}

/// The name of a weekday, counted from Monday.
pub fn name(weekday: usize) -> &'static str {
    NAMES[weekday % 7]
}

fn weekday(day: i64) -> usize {
    // The first of January 1970 was a Thursday.
    usize::try_from((day + 3).rem_euclid(7)).unwrap_or(0)
}

fn date(day: i64) -> Option<Date> {
    Snapshot {
        unix_millis: u64::try_from(day).ok()?.checked_mul(DAY_MILLIS)?,
        monotonic_millis: 0,
        utc_offset_minutes: 0,
    }
    .date()
}

/// A day as "Friday 25 December", with the year when it is not this one.
pub fn spoken(day: i64, today: Option<i64>) -> String {
    let Some(date_of) = date(day) else {
        return String::new();
    };
    let month = MONTHS[usize::from(date_of.month.clamp(1, 12)) - 1];
    let year = match today.and_then(date) {
        Some(now) if now.year == date_of.year => String::new(),
        _ => format!(" {}", date_of.year),
    };
    format!("{} {} {month}{year}", NAMES[weekday(day)], date_of.day)
}

#[cfg(test)]
mod tests {
    use super::{name, short, spoken, Days};

    /// Friday 25 December 2026.
    const CHRISTMAS: i64 = 20_812;

    #[test]
    fn a_day_is_written_with_its_year_only_when_the_year_differs() {
        assert_eq!(spoken(CHRISTMAS, Some(CHRISTMAS)), "Friday 25 December");
        assert_eq!(
            spoken(CHRISTMAS + 7, Some(CHRISTMAS)),
            "Friday 1 January 2027"
        );
        assert_eq!(spoken(0, None), "Thursday 1 January 1970");
        assert_eq!(spoken(-1, None), "");
    }

    #[test]
    fn the_next_reading_day_is_found_from_any_day() {
        let weekdays = Days::from_bits(0b001_1111).unwrap();
        assert_eq!(weekdays.on_or_after(CHRISTMAS), CHRISTMAS);
        // Saturday goes on to Monday.
        assert_eq!(weekdays.on_or_after(CHRISTMAS + 1), CHRISTMAS + 3);
        let thursdays = Days::from_bits(0b000_1000).unwrap();
        assert_eq!(thursdays.on_or_after(CHRISTMAS), CHRISTMAS + 6);
    }

    #[test]
    fn the_last_day_cannot_be_taken_away() {
        let mut days = Days::from_bits(0b000_0101).unwrap();
        days.toggle(0);
        assert_eq!(days.words(), "Wed");
        days.toggle(2);
        assert_eq!(days.words(), "Wed");
        days.toggle(6);
        assert_eq!(days.words(), "Wed, Sun");
        assert!(Days::from_bits(0).is_none());
        assert!(Days::from_bits(128).is_none());
    }

    #[test]
    fn common_sets_of_days_have_names() {
        assert_eq!(Days::EVERY.words(), "every day");
        assert_eq!(
            Days::from_bits(0b001_1111).unwrap().words(),
            "Monday to Friday"
        );
        assert_eq!(
            Days::from_bits(0b110_0000).unwrap().words(),
            "Saturday and Sunday"
        );
        assert_eq!(
            Days::from_bits(0b011_1111).unwrap().words(),
            "Monday to Saturday"
        );
        assert_eq!((name(6), short(6)), ("Sunday", "Sun"));
    }
}
