//! The clocks of places, and when they are put forward and back.
//!
//! A calendar file should carry the rules of every zone it names, and those
//! are used where it does. Many files only give the name. For those this holds
//! the rule each named zone follows now, from the public time zone database.
//! It does not hold what a zone did in earlier years, so an event from before
//! a country last changed its rule can be shown an hour out.

use crate::day::{month_length, weekday, Day, DAY_MINUTES};
use crate::rule::{End, Rule};
use crate::value::Time;

/// The years clock changes are written out for. Outside them a zone keeps the
/// offset it had at the nearer end.
const FIRST_YEAR: i32 = 1970;
const LAST_YEAR: i32 = 2100;

const RULES: &str = include_str!("zones.txt");

/// The names some calendar programs use for zones, beside the ones everybody
/// else does. A file from one of them almost always carries its rules as well.
const OTHER_NAMES: [(&str, &str); 34] = [
    ("AUS Eastern Standard Time", "Australia/Sydney"),
    ("Alaskan Standard Time", "America/Anchorage"),
    ("Arab Standard Time", "Asia/Riyadh"),
    ("Arabian Standard Time", "Asia/Dubai"),
    ("Atlantic Standard Time", "America/Halifax"),
    ("Cen. Australia Standard Time", "Australia/Adelaide"),
    ("Central Europe Standard Time", "Europe/Budapest"),
    ("Central European Standard Time", "Europe/Warsaw"),
    ("Central Standard Time", "America/Chicago"),
    ("China Standard Time", "Asia/Shanghai"),
    ("E. Australia Standard Time", "Australia/Brisbane"),
    ("E. South America Standard Time", "America/Sao_Paulo"),
    ("Eastern Standard Time", "America/New_York"),
    ("Egypt Standard Time", "Africa/Cairo"),
    ("FLE Standard Time", "Europe/Kiev"),
    ("GMT Standard Time", "Europe/London"),
    ("GTB Standard Time", "Europe/Bucharest"),
    ("Greenwich Standard Time", "Atlantic/Reykjavik"),
    ("Hawaiian Standard Time", "Pacific/Honolulu"),
    ("India Standard Time", "Asia/Calcutta"),
    ("Israel Standard Time", "Asia/Jerusalem"),
    ("Korea Standard Time", "Asia/Seoul"),
    ("Mountain Standard Time", "America/Denver"),
    ("New Zealand Standard Time", "Pacific/Auckland"),
    ("Pacific Standard Time", "America/Los_Angeles"),
    ("Romance Standard Time", "Europe/Paris"),
    ("Russian Standard Time", "Europe/Moscow"),
    ("SE Asia Standard Time", "Asia/Bangkok"),
    ("Singapore Standard Time", "Asia/Singapore"),
    ("South Africa Standard Time", "Africa/Johannesburg"),
    ("Tokyo Standard Time", "Asia/Tokyo"),
    ("Turkey Standard Time", "Europe/Istanbul"),
    ("US Mountain Standard Time", "America/Phoenix"),
    ("W. Europe Standard Time", "Europe/Berlin"),
];

/// One place's clock.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Zone {
    /// Minutes ahead of UTC before the first change.
    first: i64,
    /// Each change: the minute it happens, in UTC, and the offset after it.
    changes: Vec<(i64, i64)>,
}

/// One `STANDARD` or `DAYLIGHT` part of a zone as a file writes it.
#[derive(Clone, Debug, Default)]
pub(crate) struct Observance {
    /// The first time it began, on the clock as it stood just before.
    pub(crate) start: Option<i64>,
    pub(crate) from: Option<i64>,
    pub(crate) to: Option<i64>,
    pub(crate) rule: Option<Rule>,
    pub(crate) more: Vec<i64>,
}

impl Zone {
    /// A zone from the parts a file gives, or `None` if they say nothing.
    pub(crate) fn from_file(parts: Vec<Observance>) -> Option<Self> {
        let first = midnight(FIRST_YEAR - 1);
        let last = midnight(LAST_YEAR + 1);
        // The offset before a change is kept beside it only until the earliest
        // change is known, which is the one that says where the zone began.
        let mut changes = Vec::new();
        for part in parts {
            let (Some(start), Some(to)) = (part.start, part.to) else {
                continue;
            };
            let from = part.from.unwrap_or(to);
            let mut starts = match part.rule {
                Some(mut rule) => {
                    if let End::Until(Time::Utc(at)) = rule.end {
                        rule.end = End::Until(Time::Floating(at + from));
                    }
                    let mut starts = vec![start];
                    starts.extend(rule.starts(start, first, last));
                    starts
                }
                None => vec![start],
            };
            starts.extend(part.more);
            changes.extend(starts.into_iter().map(|at| (at - from, to, from)));
        }
        changes.sort_unstable();
        changes.dedup();
        let first = changes.first()?.2;
        Some(Self {
            first,
            changes: changes.into_iter().map(|(at, to, _)| (at, to)).collect(),
        })
    }

    /// A zone known by its name alone.
    pub(crate) fn named(name: &str) -> Option<Self> {
        let name = name.trim();
        if let Some((_, place)) = OTHER_NAMES
            .iter()
            .find(|(known, _)| known.eq_ignore_ascii_case(name))
        {
            return Self::listed(place);
        }
        // Some programs put their own name and a version in front, as in
        // `/example.org/20250101/Europe/Berlin`.
        let mut rest = name;
        loop {
            if let Some(zone) = Self::listed(rest) {
                return Some(zone);
            }
            rest = rest.split_once('/')?.1;
        }
    }

    fn listed(name: &str) -> Option<Self> {
        RULES
            .lines()
            .filter(|line| !line.starts_with('#'))
            .find_map(|line| {
                let mut words = line.split(' ');
                let rule = words.next()?;
                words
                    .any(|known| known.eq_ignore_ascii_case(name))
                    .then_some(rule)
            })
            .and_then(Self::from_rule)
    }

    /// Reads the short form a zone's present rule is written in, such as
    /// `CET-1CEST,M3.5.0,M10.5.0/3`: a name and how far *behind* UTC it is,
    /// then the same for summer, then the two changes.
    fn from_rule(rule: &str) -> Option<Self> {
        let mut parts = rule.split(',');
        let names = parts.next()?;
        let (standard, rest) = named_offset(names)?;
        let standard = standard?;
        if rest.is_empty() {
            return Some(Self {
                first: standard,
                changes: Vec::new(),
            });
        }
        let summer = named_offset(rest)?.0.unwrap_or(standard + 60);
        let (forward, back) = (Change::read(parts.next()?)?, Change::read(parts.next()?)?);
        let mut changes = Vec::new();
        for year in FIRST_YEAR..=LAST_YEAR {
            changes.push((forward.at(year) - standard, summer));
            changes.push((back.at(year) - summer, standard));
        }
        changes.sort_unstable();
        // South of the equator a year begins in summer.
        let first = if changes.first()?.1 == summer {
            standard
        } else {
            summer
        };
        Some(Self { first, changes })
    }

    /// Minutes ahead of UTC at a moment in UTC.
    pub(crate) fn offset(&self, utc: i64) -> i64 {
        let next = self.changes.partition_point(|&(at, _)| at <= utc);
        next.checked_sub(1)
            .map_or(self.first, |latest| self.changes[latest].1)
    }

    /// The moment in UTC when this clock shows `local`.
    ///
    /// An hour that happens twice means the first one. An hour skipped in
    /// spring is read as if the clock had not yet been put forward, which
    /// shows the event an hour later rather than not at all.
    pub(crate) fn to_utc(&self, local: i64) -> i64 {
        let before = self.offset(local - DAY_MINUTES);
        let after = self.offset(local + DAY_MINUTES);
        if before == after || self.offset(local - before) == before {
            return local - before;
        }
        if self.offset(local - after) == after {
            return local - after;
        }
        local - before
    }

    /// Whether this clock changes in the year after a moment.
    pub(crate) fn changes_after(&self, utc: i64) -> bool {
        let now = self.offset(utc);
        self.changes
            .iter()
            .skip(self.changes.partition_point(|&(at, _)| at <= utc))
            .take_while(|&&(at, _)| at <= utc + 366 * DAY_MINUTES)
            .any(|&(_, offset)| offset != now)
    }
}

#[cfg(test)]
pub(crate) fn other_names() -> impl Iterator<Item = &'static str> {
    OTHER_NAMES.iter().map(|(_, place)| *place)
}

fn midnight(year: i32) -> i64 {
    Day {
        year,
        month: 1,
        day: 1,
    }
    .number()
        * DAY_MINUTES
}

/// A zone's name and the offset after it, and what follows them. The offset
/// can be missing for summer, which then is an hour ahead.
fn named_offset(text: &str) -> Option<(Option<i64>, &str)> {
    let rest = match text.strip_prefix('<') {
        Some(quoted) => quoted.split_once('>')?.1,
        None => text.trim_start_matches(|letter: char| letter.is_ascii_alphabetic()),
    };
    let end = rest
        .find(|letter: char| !(letter.is_ascii_digit() || matches!(letter, '+' | '-' | ':')))
        .unwrap_or(rest.len());
    let (offset, rest) = rest.split_at(end);
    if offset.is_empty() {
        return Some((None, rest));
    }
    Some((Some(-clock(offset)?), rest))
}

/// `3`, `-3:30` or `26`, in minutes.
fn clock(text: &str) -> Option<i64> {
    let (sign, text) = match text.strip_prefix('-') {
        Some(rest) => (-1, rest),
        None => (1, text.strip_prefix('+').unwrap_or(text)),
    };
    let (hours, minutes) = text.split_once(':').unwrap_or((text, "0"));
    Some(sign * (hours.parse::<i64>().ok()? * 60 + minutes.parse::<i64>().ok()?))
}

/// `M10.5.0/3`: a month, which week of it, a day from Sunday, and a time.
struct Change {
    month: u8,
    week: i64,
    weekday: u8,
    minute: i64,
}

impl Change {
    fn read(text: &str) -> Option<Self> {
        let (day, time) = text.split_once('/').unwrap_or((text, "2"));
        let mut numbers = day.strip_prefix('M')?.split('.');
        let month: u8 = numbers.next()?.parse().ok()?;
        let week: i64 = numbers.next()?.parse().ok()?;
        let from_sunday: u8 = numbers.next()?.parse().ok()?;
        if !(1..=12).contains(&month) || from_sunday > 6 {
            return None;
        }
        Some(Self {
            month,
            week,
            weekday: (from_sunday + 6) % 7,
            minute: clock(time)?,
        })
    }

    /// When it happens in one year, on the clock as it stands just before.
    fn at(&self, year: i32) -> i64 {
        let first = Day {
            year,
            month: self.month,
            day: 1,
        }
        .number();
        let mut day =
            first + i64::from((self.weekday + 7 - weekday(first)) % 7) + (self.week - 1) * 7;
        // The fifth week means the last one, which can be the fourth.
        while day >= first + i64::from(month_length(year, self.month)) {
            day -= 7;
        }
        day * DAY_MINUTES + self.minute
    }
}
