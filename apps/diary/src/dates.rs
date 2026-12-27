//! Pages of the diary, and the years written on them.
//!
//! A page is a day of the year without its year, because that is what a five
//! year diary puts together: 25 December holds every 25 December. There are
//! 366 of them, turned round and round, and 29 February is a page like any
//! other that some years have nothing to write on.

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

const WEEKDAYS: [&str; 7] = [
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
    "Sunday",
];

const fn leap(year: u16) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

/// How many days a month has in the longest year it can have.
#[must_use]
pub const fn longest(month: u8) -> u8 {
    match month {
        2 => 29,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// A day of the year, whichever year.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct Leaf {
    pub month: u8,
    pub day: u8,
}

impl Leaf {
    /// `None` for a day no year has.
    #[must_use]
    pub const fn new(month: u8, day: u8) -> Option<Self> {
        if month >= 1 && month <= 12 && day >= 1 && day <= longest(month) {
            Some(Self { month, day })
        } else {
            None
        }
    }

    #[must_use]
    pub const fn after(self) -> Self {
        if self.day < longest(self.month) {
            Self {
                month: self.month,
                day: self.day + 1,
            }
        } else {
            Self {
                month: next_month(self.month),
                day: 1,
            }
        }
    }

    #[must_use]
    pub const fn before(self) -> Self {
        if self.day > 1 {
            Self {
                month: self.month,
                day: self.day - 1,
            }
        } else {
            let month = previous_month(self.month);
            Self {
                month,
                day: longest(month),
            }
        }
    }

    /// Whether `year` has this day. Only 29 February is ever missing.
    #[must_use]
    pub const fn is_in(self, year: u16) -> bool {
        self.month != 2 || self.day != 29 || leap(year)
    }

    /// "25 December".
    #[must_use]
    pub fn name(self) -> String {
        format!("{} {}", self.day, month_name(self.month))
    }

    /// "25 Dec", for a button a third of the panel wide.
    #[must_use]
    pub fn short_name(self) -> String {
        format!("{} {}", self.day, &month_name(self.month)[..3])
    }

    /// The day of the week it falls on in `year`.
    #[must_use]
    pub fn weekday(self, year: u16) -> &'static str {
        // Zeller's rule, counting January and February as the end of the
        // year before so that a leap day always falls last.
        let (year, month) = if self.month < 3 {
            (i32::from(year) - 1, i32::from(self.month) + 12)
        } else {
            (i32::from(year), i32::from(self.month))
        };
        let day = i32::from(self.day) + (13 * (month + 1)) / 5 + year + year / 4 - year / 100
            + year / 400;
        // The rule counts from Saturday, and the names here from Monday.
        let index = usize::try_from((day + 5).rem_euclid(7)).unwrap_or(0);
        WEEKDAYS[index]
    }

    /// "Friday 25 December 2026".
    #[must_use]
    pub fn in_full(self, year: u16) -> String {
        format!("{} {} {year}", self.weekday(year), self.name())
    }
}

#[must_use]
pub const fn next_month(month: u8) -> u8 {
    if month >= 12 {
        1
    } else {
        month + 1
    }
}

#[must_use]
pub const fn previous_month(month: u8) -> u8 {
    if month <= 1 {
        12
    } else {
        month - 1
    }
}

#[must_use]
pub fn month_name(month: u8) -> &'static str {
    MONTHS
        .get(usize::from(month).saturating_sub(1))
        .copied()
        .unwrap_or("January")
}

/// The date a heading gives, when a date is all the heading says.
///
/// Reads the way this diary writes them, "Friday 25 December 2026", and the
/// other ways another diary is likely to have: "2026-12-25", "25 Dec 2026"
/// and "December 25, 2026". A date in figures with strokes is left alone,
/// because 3/4 is a different day on each side of an ocean.
#[must_use]
pub fn read_date(line: &str) -> Option<(u16, Leaf)> {
    let line = line.trim_matches(|character: char| {
        character.is_whitespace() || matches!(character, '#' | '*' | '_' | ':')
    });
    if let Some(found) = read_figures(line) {
        return Some(found);
    }
    let mut words = line
        .split(|character: char| character.is_whitespace() || character == ',')
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>();
    if words
        .first()
        .is_some_and(|word| WEEKDAYS.iter().any(|name| named(word, name)))
    {
        words.remove(0);
    }
    let [first, second, year] = words[..] else {
        return None;
    };
    let (day, month) = match (read_month(second), read_month(first)) {
        (Some(month), _) => (first, month),
        (None, Some(month)) => (second, month),
        _ => return None,
    };
    let day = day
        .trim_end_matches(|character: char| character.is_ascii_alphabetic())
        .parse()
        .ok()?;
    dated(year, month, day)
}

fn read_figures(line: &str) -> Option<(u16, Leaf)> {
    let mut parts = line.split('-');
    let (year, month, day) = (parts.next()?, parts.next()?, parts.next()?);
    if parts.next().is_some() {
        return None;
    }
    dated(year, month.parse().ok()?, day.parse().ok()?)
}

fn dated(year: &str, month: u8, day: u8) -> Option<(u16, Leaf)> {
    if year.len() != 4 {
        return None;
    }
    let year = year.parse::<u16>().ok().filter(|year| *year >= 1000)?;
    let leaf = Leaf::new(month, day)?;
    leaf.is_in(year).then_some((year, leaf))
}

/// Whether `word` is `name` or the first three or more letters of it.
fn named(word: &str, name: &str) -> bool {
    let word = word.trim_end_matches('.');
    word.len() >= 3
        && name
            .get(..word.len())
            .is_some_and(|start| start.eq_ignore_ascii_case(word))
}

fn read_month(word: &str) -> Option<u8> {
    MONTHS
        .iter()
        .position(|name| named(word, name))
        .and_then(|index| u8::try_from(index + 1).ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn leaf(month: u8, day: u8) -> Leaf {
        Leaf::new(month, day).expect("a day of the year")
    }

    #[test]
    fn turning_every_page_comes_back_to_the_first_after_366() {
        let start = leaf(1, 1);
        let mut at = start;
        for count in 1..=366 {
            let next = at.after();
            assert_eq!(next.before(), at);
            at = next;
            assert_eq!(at == start, count == 366, "page {count} was {at:?}");
        }
    }

    #[test]
    fn weekdays_match_the_calendar() {
        assert_eq!(leaf(12, 25).weekday(2026), "Friday");
        assert_eq!(leaf(1, 1).weekday(1970), "Thursday");
        assert_eq!(leaf(2, 29).weekday(2024), "Thursday");
        assert_eq!(leaf(3, 1).weekday(2000), "Wednesday");
        assert_eq!(leaf(12, 31).weekday(1999), "Friday");
        assert_eq!(leaf(12, 25).in_full(2026), "Friday 25 December 2026");
    }

    #[test]
    fn the_leap_day_is_in_leap_years_only() {
        assert!(leaf(2, 29).is_in(2028));
        assert!(!leaf(2, 29).is_in(2027));
        assert!(!leaf(2, 29).is_in(2100));
        assert!(leaf(2, 28).is_in(2027));
        assert_eq!(Leaf::new(2, 30), None);
        assert_eq!(Leaf::new(13, 1), None);
        assert_eq!(Leaf::new(4, 0), None);
    }

    #[test]
    fn dates_are_read_the_ways_diaries_write_them() {
        let christmas = Some((2026, leaf(12, 25)));
        for line in [
            "### Friday 25 December 2026",
            "Friday, 25 December 2026",
            "2026-12-25",
            "25 Dec 2026:",
            "December 25, 2026",
            "**Fri 25th December 2026**",
        ] {
            assert_eq!(read_date(line), christmas, "{line}");
        }
    }

    #[test]
    fn a_line_that_is_not_only_a_date_is_not_a_heading() {
        for line in [
            "",
            "2026",
            "## 2026",
            "Went home on 25 December 2026",
            "25/12/2026",
            "29 February 2026",
            "31 April 2026",
            "25 December",
            "25 Ma 2026",
            "2026-13-01",
            "3 blind mice 2026",
        ] {
            assert_eq!(read_date(line), None, "{line}");
        }
    }
}
