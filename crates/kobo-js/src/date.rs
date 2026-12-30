//! Dates: the calendar arithmetic of the language, time zones, and dates as
//! text.
//!
//! A time value is milliseconds since 1970 in UTC, as a double, and NaN for an
//! invalid date. A local time is the same number with the zone's offset added.
//! Days and the time within a day are split off once, after which everything
//! fits 32 bits.

use crate::atom::View;
use crate::number::{is_space, push_number};
use std::cell::Cell;

pub const MS_PER_DAY: f64 = 86_400_000.0;
/// The furthest a time value may lie from 1970, in either direction.
pub const MAX_TIME: f64 = 8.64e15;

const DAY_NAMES: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const MONTH_NAMES: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

// ---------------------------------------------------------------------------
// The calendar
// ---------------------------------------------------------------------------

/// The day a time falls on, counted from 1970.
pub fn day(t: f64) -> f64 {
    let day = (t / MS_PER_DAY).floor();
    // Just before midnight, far from 1970, the division can round up to the
    // next day.
    if day * MS_PER_DAY > t {
        day - 1.0
    } else {
        day
    }
}

/// Milliseconds since midnight.
pub fn time_within_day(t: f64) -> f64 {
    t - day(t) * MS_PER_DAY
}

/// The number of a date, counted from 1970. `month` is 0 for January.
pub fn days_from_civil(year: i32, month: u32, date: i32) -> i32 {
    // Years are counted from March, which puts the leap day last.
    let year = year - i32::from(month < 2);
    let era = year.div_euclid(400);
    let of_era = year.rem_euclid(400);
    let from_march = (month as i32 + 10) % 12;
    let of_year = (153 * from_march + 2) / 5 + date - 1;
    era * 146_097 + of_era * 365 + of_era / 4 - of_era / 100 + of_year - 719_468
}

/// Year, month from 0, and day of the month of a day counted from 1970.
pub fn civil_from_days(days: i32) -> (i32, u32, u32) {
    let days = days + 719_468;
    let era = days.div_euclid(146_097);
    let of_era = days.rem_euclid(146_097) as u32;
    let year = (of_era - of_era / 1460 + of_era / 36_524 - of_era / 146_096) / 365;
    let of_year = of_era - (365 * year + year / 4 - year / 100);
    let from_march = (5 * of_year + 2) / 153;
    let date = of_year - (153 * from_march + 2) / 5 + 1;
    let month = (from_march + 2) % 12;
    (year as i32 + era * 400 + i32::from(month < 2), month, date)
}

/// A time taken apart.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Fields {
    pub year: i32,
    /// 0 for January.
    pub month: u32,
    pub date: u32,
    /// 0 for Sunday.
    pub week_day: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
    pub ms: u32,
}

/// Takes a finite time apart. For local fields pass the local time.
pub fn fields(t: f64) -> Fields {
    let days = day(t);
    let ms = (t - days * MS_PER_DAY) as u32;
    let days = days as i32;
    let (year, month, date) = civil_from_days(days);
    let seconds = ms / 1000;
    Fields {
        year,
        month,
        date,
        week_day: (days + 4).rem_euclid(7) as u32,
        hour: seconds / 3600,
        minute: seconds / 60 % 60,
        second: seconds % 60,
        ms: ms % 1000,
    }
}

pub fn year_from_time(t: f64) -> i32 {
    civil_from_days(day(t) as i32).0
}

pub fn month_from_time(t: f64) -> u32 {
    civil_from_days(day(t) as i32).1
}

pub fn date_from_time(t: f64) -> u32 {
    civil_from_days(day(t) as i32).2
}

pub fn week_day(t: f64) -> u32 {
    (day(t) as i32 + 4).rem_euclid(7) as u32
}

/// MakeTime.
pub fn make_time(hour: f64, minute: f64, second: f64, ms: f64) -> f64 {
    if !(hour.is_finite() && minute.is_finite() && second.is_finite() && ms.is_finite()) {
        return f64::NAN;
    }
    hour.trunc() * 3_600_000.0 + minute.trunc() * 60_000.0 + second.trunc() * 1000.0 + ms.trunc()
}

/// MakeDay. Months and dates outside their range carry over; a year so far off
/// that no valid time lies in it gives NaN.
pub fn make_day(year: f64, month: f64, date: f64) -> f64 {
    if !(year.is_finite() && month.is_finite() && date.is_finite()) {
        return f64::NAN;
    }
    let (year, month) = (year.trunc(), month.trunc());
    if year.abs() > 1e6 || month.abs() > 1e7 {
        return f64::NAN;
    }
    let month = month as i32;
    let first = days_from_civil(
        year as i32 + month.div_euclid(12),
        month.rem_euclid(12) as u32,
        1,
    );
    f64::from(first) + date.trunc() - 1.0
}

/// MakeDate.
pub fn make_date(day: f64, time: f64) -> f64 {
    let t = day * MS_PER_DAY + time;
    if t.is_finite() {
        t
    } else {
        f64::NAN
    }
}

/// TimeClip.
pub fn time_clip(t: f64) -> f64 {
    if t.abs() <= MAX_TIME {
        // Adding zero turns -0 into 0.
        t.trunc() + 0.0
    } else {
        f64::NAN
    }
}

/// MakeFullYear: years 0 to 99 mean the twentieth century.
pub fn full_year(year: f64) -> f64 {
    let whole = year.trunc();
    if (0.0..=99.0).contains(&whole) {
        1900.0 + whole
    } else {
        whole
    }
}

// ---------------------------------------------------------------------------
// Time zones
// ---------------------------------------------------------------------------

/// One offset a zone has used, with the letters it went by.
#[derive(Clone, PartialEq, Debug)]
struct Period {
    /// Seconds east of Greenwich.
    offset: i32,
    summer: bool,
    letters: String,
}

/// A stretch of time with one offset, from `from` up to but not including `to`.
#[derive(Clone, Copy, Debug)]
struct Span {
    from: f64,
    to: f64,
    period: usize,
}

/// The day a yearly change falls on.
#[derive(Clone, Copy, Debug)]
enum RuleDay {
    /// 1 to 365; February 29 is never counted.
    Julian(i32),
    /// 0 to 365, leap days counted.
    Ordinal(i32),
    /// Week 1 to 5 of a month from 0, the fifth being the last.
    Weekday { month: u32, week: i32, day: i32 },
}

/// A change that comes every year. The time of day may be negative or run past
/// midnight.
#[derive(Clone, Copy, Debug)]
struct RuleChange {
    day: RuleDay,
    seconds: i32,
}

/// What holds after the last change on record, for good.
#[derive(Clone, Copy, Debug)]
struct Rule {
    winter: usize,
    /// The summer period, when it starts and when it ends.
    summer: Option<(usize, RuleChange, RuleChange)>,
}

/// A time zone: every change of its offset, past and foreseen.
#[derive(Clone, Debug)]
pub struct Zone {
    /// The name in the time zone database, when known.
    id: String,
    periods: Vec<Period>,
    /// When each change happened, in milliseconds, and the period it began.
    changes: Vec<(f64, u8)>,
    rule: Option<Rule>,
    /// The last answer. Dates in one script tend to lie close together.
    last: Cell<Option<Span>>,
}

/// Longer than any offset from UTC.
const OFFSET_LIMIT: f64 = 26.0 * 3_600_000.0;

impl Zone {
    pub fn utc() -> Zone {
        Zone::fixed("UTC", 0, "UTC")
    }

    pub(crate) fn fixed(id: &str, offset: i32, letters: &str) -> Zone {
        Zone {
            id: id.to_owned(),
            periods: vec![Period {
                offset,
                summer: false,
                letters: letters.to_owned(),
            }],
            changes: Vec::new(),
            rule: None,
            last: Cell::new(None),
        }
    }

    /// The zone the device is set to: the `TZ` variable, then `/etc/localtime`,
    /// then UTC.
    pub fn system() -> Zone {
        if let Ok(setting) = std::env::var("TZ") {
            let setting = setting.strip_prefix(':').unwrap_or(&setting);
            return if setting.starts_with('/') {
                Zone::from_file(setting)
            } else {
                Zone::named(setting).or_else(|| Zone::parse_posix(setting))
            }
            .unwrap_or_else(Zone::utc);
        }
        Zone::from_file("/etc/localtime").unwrap_or_else(Zone::utc)
    }

    /// Looks a name such as `Europe/Paris` up in the system's database.
    pub fn named(id: &str) -> Option<Zone> {
        const PLACES: [&str; 4] = [
            "/usr/share/zoneinfo",
            "/usr/lib/zoneinfo",
            "/usr/share/lib/zoneinfo",
            "/etc/zoneinfo",
        ];
        // The name becomes part of a path, so it may only be a plain one.
        let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '/' | '_' | '-' | '+');
        if id.is_empty() || id.starts_with('/') || !id.chars().all(plain) {
            return None;
        }
        if matches!(id, "UTC" | "Etc/UTC") {
            return Some(Zone::utc());
        }
        PLACES.iter().find_map(|place| {
            let mut zone = Zone::parse_tzif(&std::fs::read(format!("{place}/{id}")).ok()?)?;
            zone.id = id.to_owned();
            Some(zone)
        })
    }

    fn from_file(path: &str) -> Option<Zone> {
        let mut zone = Zone::parse_tzif(&std::fs::read(path).ok()?)?;
        // The file does not say which zone it is, but usually it is a link to
        // one that does.
        let real = std::fs::canonicalize(path).unwrap_or_default();
        let real = real.to_string_lossy();
        if let Some((_, id)) = real.rsplit_once("/zoneinfo/") {
            zone.id = id.to_owned();
        } else if let Some((_, id)) = real.split_once("/zoneinfo.default/") {
            zone.id = id.to_owned();
        } else if let Ok(id) = std::fs::read_to_string("/etc/timezone") {
            zone.id = id.trim().to_owned();
        }
        Some(zone)
    }

    /// The same zone under a name.
    pub(crate) fn with_id(mut self, id: &str) -> Zone {
        id.clone_into(&mut self.id);
        self
    }

    /// The database name, or nothing when the system does not tell.
    pub fn id(&self) -> &str {
        &self.id
    }

    /// Reads a compiled zone file, of any version so far. Files of version 2 on
    /// hold everything twice, the second time with 64-bit times.
    pub fn parse_tzif(data: &[u8]) -> Option<Zone> {
        let first = Header::read(data)?;
        if first.version == 0 {
            return Zone::parse_block(&data[Header::LEN..], &first, 4).map(|(zone, _)| zone);
        }
        let second = data.get(first.body_len(4)?.checked_add(Header::LEN)?..)?;
        let header = Header::read(second)?;
        let (mut zone, footer) = Zone::parse_block(&second[Header::LEN..], &header, 8)?;
        // The rule for later years stands between two line ends.
        let rule = footer
            .strip_prefix(b"\n")
            .and_then(|rest| rest.split(|&b| b == b'\n').next());
        if let Some(rule) = rule.and_then(|r| std::str::from_utf8(r).ok()) {
            zone.rule = parse_rule(rule, &mut zone.periods);
        }
        Some(zone)
    }

    fn parse_block<'a>(data: &'a [u8], head: &Header, width: usize) -> Option<(Zone, &'a [u8])> {
        let (body, rest) = data.split_at_checked(head.body_len(width)?)?;
        let (times, body) = body.split_at(head.changes * width);
        let (kinds, body) = body.split_at(head.changes);
        let (periods, body) = body.split_at(head.periods * 6);
        let letters = &body[..head.letters];
        let mut zone = Zone {
            id: String::new(),
            ..Zone::fixed("", 0, "")
        };
        zone.periods = periods
            .chunks_exact(6)
            .map(|p| {
                let name = letters
                    .get(usize::from(p[5])..)?
                    .split(|&b| b == 0)
                    .next()?;
                Some(Period {
                    offset: i32::from_be_bytes([p[0], p[1], p[2], p[3]]),
                    summer: p[4] != 0,
                    letters: String::from_utf8_lossy(name).into_owned(),
                })
            })
            .collect::<Option<_>>()?;
        if zone
            .periods
            .iter()
            .any(|p| f64::from(p.offset).abs() * 1000.0 > OFFSET_LIMIT)
        {
            return None;
        }
        for (time, &kind) in times.chunks_exact(width).zip(kinds) {
            let seconds = if let &[a, b, c, d] = time {
                i64::from(i32::from_be_bytes([a, b, c, d]))
            } else {
                i64::from_be_bytes(time.try_into().ok()?)
            };
            if usize::from(kind) >= zone.periods.len() {
                return None;
            }
            zone.changes.push((seconds as f64 * 1000.0, kind));
        }
        let sorted = zone.changes.windows(2).all(|pair| pair[0].0 <= pair[1].0);
        (sorted && !zone.periods.is_empty()).then_some((zone, rest))
    }

    /// The form `CET-1CEST,M3.5.0,M10.5.0/3` some small systems use for `TZ`.
    pub(crate) fn parse_posix(text: &str) -> Option<Zone> {
        let mut zone = Zone::fixed("", 0, "");
        zone.periods.clear();
        zone.rule = Some(parse_rule(text, &mut zone.periods)?);
        Some(zone)
    }

    /// The stretch of time around `t` with one offset.
    fn span(&self, t: f64) -> Span {
        if let Some(span) = self.last.get() {
            if span.from <= t && t < span.to {
                return span;
            }
        }
        let after = self.changes.partition_point(|&(at, _)| at <= t);
        let from = if after == 0 {
            f64::NEG_INFINITY
        } else {
            self.changes[after - 1].0
        };
        let span = if let Some(&(to, _)) = self.changes.get(after) {
            let period = if after == 0 {
                0
            } else {
                usize::from(self.changes[after - 1].1)
            };
            Span { from, to, period }
        } else if let Some(rule) = &self.rule {
            let mut span = rule.span(t, &self.periods);
            span.from = span.from.max(from);
            span
        } else {
            let period = self
                .changes
                .last()
                .map_or(0, |&(_, kind)| usize::from(kind));
            Span {
                from,
                to: f64::INFINITY,
                period,
            }
        };
        self.last.set(Some(span));
        span
    }

    fn offset_of(&self, span: Span) -> f64 {
        f64::from(self.periods[span.period].offset) * 1000.0
    }

    /// Milliseconds to add to a UTC time to get the local one.
    pub fn offset_utc(&self, t: f64) -> f64 {
        if t.is_finite() {
            self.offset_of(self.span(t))
        } else {
            0.0
        }
    }

    /// The next time after `t` at which the offset changes.
    pub(crate) fn change_after(&self, t: f64) -> Option<f64> {
        let mut span = self.span(t);
        while span.to < 8.64e15 {
            let next = self.span(span.to);
            if self.offset_of(next) != self.offset_of(span) {
                return Some(next.from);
            }
            span = next;
        }
        None
    }
    /// The last time before `t` at which the offset changed.
    pub(crate) fn change_before(&self, t: f64) -> Option<f64> {
        let mut span = self.span(t - 1.0);
        while span.from > -8.64e15 {
            let last = self.span(span.from - 1.0);
            if self.offset_of(last) != self.offset_of(span) {
                return Some(span.from);
            }
            span = last;
        }
        None
    }

    /// LocalTime.
    pub fn to_local(&self, t: f64) -> f64 {
        t + self.offset_utc(t)
    }

    /// UTC(t). Where clocks went back, a local time that came twice means the
    /// first; where they went forward, a time that was skipped is read with
    /// the offset from before the change.
    pub fn local_to_utc(&self, t: f64) -> f64 {
        if !t.is_finite() {
            return f64::NAN;
        }
        // Walk forward from a moment surely before the one wanted.
        let mut span = self.span(t - OFFSET_LIMIT);
        loop {
            let utc = t - self.offset_of(span);
            if utc < span.to {
                return utc;
            }
            let next = self.span(span.to);
            if t - self.offset_of(next) < span.to {
                return utc;
            }
            span = next;
        }
    }

    /// The letters the zone goes by at a time: `CEST`.
    pub(crate) fn letters(&self, t: f64) -> String {
        self.periods[self.span(t).period].letters.clone()
    }

    /// The zone's English name at a time, if it has one in general use:
    /// `Central European Summer Time`.
    pub(crate) fn known_name(&self, t: f64) -> Option<String> {
        let period = &self.periods[self.span(t).period];
        if let Some(name) = long_name(&self.id, period) {
            return Some(name);
        }
        // Letters from long ago: go by what the zone calls itself now, in the
        // same half of the year.
        [MAX_TIME, MAX_TIME - 182.0 * MS_PER_DAY]
            .into_iter()
            .map(|later| &self.periods[self.span(later).period])
            .filter(|now| now.summer == period.summer)
            .find_map(|now| long_name(&self.id, now))
    }

    /// The zone's English name at a time. A zone without one is written as
    /// its offset, `GMT+03:00`.
    pub fn name(&self, t: f64) -> String {
        if !t.is_finite() {
            return String::new();
        }
        if let Some(name) = self.known_name(t) {
            return name;
        }
        let period = &self.periods[self.span(t).period];
        let minutes = period.offset / 60;
        if minutes == 0 {
            return "GMT".to_owned();
        }
        let mut out = String::from("GMT");
        out.push(if minutes < 0 { '-' } else { '+' });
        push_padded(&mut out, minutes.unsigned_abs() / 60, 2);
        out.push(':');
        push_padded(&mut out, minutes.unsigned_abs() % 60, 2);
        out
    }
}

/// The counts at the start of each half of a zone file.
struct Header {
    version: u8,
    utc_flags: usize,
    standard_flags: usize,
    leaps: usize,
    changes: usize,
    periods: usize,
    letters: usize,
}

impl Header {
    const LEN: usize = 44;

    fn read(data: &[u8]) -> Option<Header> {
        let head = data.get(..Header::LEN)?;
        if &head[..4] != b"TZif" {
            return None;
        }
        let count = |i: usize| {
            let at = 20 + i * 4;
            u32::from_be_bytes([head[at], head[at + 1], head[at + 2], head[at + 3]]) as usize
        };
        Some(Header {
            version: head[4],
            utc_flags: count(0),
            standard_flags: count(1),
            leaps: count(2),
            changes: count(3),
            periods: count(4),
            letters: count(5),
        })
    }

    /// `None` when the counts make no sense at all.
    fn body_len(&self, width: usize) -> Option<usize> {
        self.changes
            .checked_mul(width + 1)?
            .checked_add(self.periods.checked_mul(6)?)?
            .checked_add(self.leaps.checked_mul(width + 4)?)?
            .checked_add(self.letters)?
            .checked_add(self.standard_flags)?
            .checked_add(self.utc_flags)
    }
}

impl RuleDay {
    /// The day counted from 1970.
    fn in_year(self, year: i32) -> i32 {
        let first = days_from_civil(year, 0, 1);
        match self {
            RuleDay::Ordinal(n) => first + n,
            RuleDay::Julian(n) => {
                let leap = days_from_civil(year, 2, 1) - first == 60;
                first + n - 1 + i32::from(leap && n >= 60)
            }
            RuleDay::Weekday { month, week, day } => {
                let start = days_from_civil(year, month, 1);
                let date = start + (day - (start + 4)).rem_euclid(7) + (week - 1) * 7;
                let next = if month == 11 {
                    days_from_civil(year + 1, 0, 1)
                } else {
                    days_from_civil(year, month + 1, 1)
                };
                // There may be no fifth one, and then the fourth is the last.
                if date >= next {
                    date - 7
                } else {
                    date
                }
            }
        }
    }
}

impl Rule {
    fn span(&self, t: f64, periods: &[Period]) -> Span {
        let Some((summer, start, end)) = self.summer else {
            return Span {
                from: f64::NEG_INFINITY,
                to: f64::INFINITY,
                period: self.winter,
            };
        };
        // Each change is given in the clock time in use before it.
        let at = |year: i32, change: RuleChange, before: usize| {
            let seconds = f64::from(change.seconds) - f64::from(periods[before].offset);
            f64::from(change.day.in_year(year)) * MS_PER_DAY + seconds * 1000.0
        };
        let year = year_from_time(t);
        // Where summer time never ends, one ends in the moment the next starts,
        // so at equal times the start of summer counts last.
        let mut changes = [(0.0, 0, false); 6];
        for (i, pair) in changes.chunks_exact_mut(2).enumerate() {
            let year = year - 1 + i as i32;
            pair[0] = (at(year, start, self.winter), summer, true);
            pair[1] = (at(year, end, summer), self.winter, false);
        }
        changes.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.2.cmp(&b.2)));
        let after = changes.partition_point(|c| c.0 <= t).clamp(1, 5);
        let (from, period, _) = changes[after - 1];
        Span {
            from,
            to: changes[after].0,
            period,
        }
    }
}

/// Reads the text form of a rule and adds its periods, or finds them.
fn parse_rule(text: &str, periods: &mut Vec<Period>) -> Option<Rule> {
    let mut rest = text.as_bytes();
    let letters = rule_letters(&mut rest)?;
    let offset = -rule_time(&mut rest, 24)?;
    let mut add = |period: Period| {
        periods
            .iter()
            .position(|p| *p == period)
            .unwrap_or_else(|| {
                periods.push(period);
                periods.len() - 1
            })
    };
    let winter = add(Period {
        offset,
        summer: false,
        letters,
    });
    if rest.is_empty() {
        return Some(Rule {
            winter,
            summer: None,
        });
    }
    let letters = rule_letters(&mut rest)?;
    let offset = match rest.first() {
        None | Some(b',') => offset + 3600,
        Some(_) => -rule_time(&mut rest, 24)?,
    };
    // Without dates, those of the United States are meant.
    let (start, end) = if rest.is_empty() {
        let second = |month, week| RuleChange {
            day: RuleDay::Weekday {
                month,
                week,
                day: 0,
            },
            seconds: 7200,
        };
        (second(2, 2), second(10, 1))
    } else {
        (rule_change(&mut rest)?, rule_change(&mut rest)?)
    };
    if !rest.is_empty() {
        return None;
    }
    let summer = add(Period {
        offset,
        summer: true,
        letters,
    });
    Some(Rule {
        winter,
        summer: Some((summer, start, end)),
    })
}

fn eat(rest: &mut &[u8], byte: u8) -> bool {
    let found = rest.first() == Some(&byte);
    if found {
        *rest = &rest[1..];
    }
    found
}

fn take_while<'a>(rest: &mut &'a [u8], fits: impl Fn(u8) -> bool) -> &'a [u8] {
    let len = rest.iter().take_while(|&&b| fits(b)).count();
    let (taken, left) = rest.split_at(len);
    *rest = left;
    taken
}

/// `CET`, or `<+0330>` when the letters are not letters.
fn rule_letters(rest: &mut &[u8]) -> Option<String> {
    let letters = if eat(rest, b'<') {
        let inside = take_while(rest, |b| b != b'>');
        eat(rest, b'>').then_some(inside)?
    } else {
        take_while(rest, |b| b.is_ascii_alphabetic())
    };
    (letters.len() >= 3).then(|| String::from_utf8_lossy(letters).into_owned())
}

fn rule_number(rest: &mut &[u8], max: i32) -> Option<i32> {
    let digits = take_while(rest, |b| b.is_ascii_digit());
    let n = std::str::from_utf8(digits).ok()?.parse().ok()?;
    (n <= max).then_some(n)
}

/// `[+-]hh[:mm[:ss]]` in seconds.
fn rule_time(rest: &mut &[u8], max_hours: i32) -> Option<i32> {
    let negative = eat(rest, b'-');
    if !negative {
        eat(rest, b'+');
    }
    let mut seconds = rule_number(rest, max_hours)? * 3600;
    if eat(rest, b':') {
        seconds += rule_number(rest, 59)? * 60;
        if eat(rest, b':') {
            seconds += rule_number(rest, 59)?;
        }
    }
    Some(if negative { -seconds } else { seconds })
}

fn rule_change(rest: &mut &[u8]) -> Option<RuleChange> {
    if !eat(rest, b',') {
        return None;
    }
    let day = if eat(rest, b'J') {
        RuleDay::Julian(rule_number(rest, 365).filter(|&n| n > 0)?)
    } else if eat(rest, b'M') {
        let month = rule_number(rest, 12).filter(|&n| n > 0)? as u32 - 1;
        let week = eat(rest, b'.')
            .then(|| rule_number(rest, 5))?
            .filter(|&n| n > 0)?;
        let day = eat(rest, b'.').then(|| rule_number(rest, 6))??;
        RuleDay::Weekday { month, week, day }
    } else {
        RuleDay::Ordinal(rule_number(rest, 365)?)
    };
    let seconds = if eat(rest, b'/') {
        rule_time(rest, 167)?
    } else {
        7200
    };
    Some(RuleChange { day, seconds })
}

/// Names by the letters of the zone file. The same letters mean different
/// things around the world, so the offset in minutes is part of the key.
const NAMES_BY_LETTERS: &[(&str, i32, &str)] = &[
    ("UTC", 0, "Coordinated Universal"),
    ("GMT", 0, "Greenwich Mean"),
    ("WET", 0, "Western European Standard"),
    ("WEST", 60, "Western European Summer"),
    ("BST", 60, "British Summer"),
    ("IST", 60, "Irish Standard"),
    ("CET", 60, "Central European Standard"),
    ("CEST", 120, "Central European Summer"),
    ("EET", 120, "Eastern European Standard"),
    ("EEST", 180, "Eastern European Summer"),
    ("MSK", 180, "Moscow Standard"),
    ("WAT", 60, "West Africa Standard"),
    ("CAT", 120, "Central Africa"),
    ("SAST", 120, "South Africa Standard"),
    ("EAT", 180, "East Africa"),
    ("IST", 120, "Israel Standard"),
    ("IDT", 180, "Israel Daylight"),
    ("PKT", 300, "Pakistan Standard"),
    ("IST", 330, "India Standard"),
    ("WIB", 420, "Western Indonesia"),
    ("WITA", 480, "Central Indonesia"),
    ("WIT", 540, "Eastern Indonesia"),
    ("CST", 480, "China Standard"),
    ("HKT", 480, "Hong Kong Standard"),
    ("PST", 480, "Philippine Standard"),
    ("JST", 540, "Japan Standard"),
    ("KST", 540, "Korean Standard"),
    ("AWST", 480, "Australian Western Standard"),
    ("ACST", 570, "Australian Central Standard"),
    ("ACDT", 630, "Australian Central Daylight"),
    ("AEST", 600, "Australian Eastern Standard"),
    ("AEDT", 660, "Australian Eastern Daylight"),
    ("ChST", 600, "Chamorro Standard"),
    ("NZST", 720, "New Zealand Standard"),
    ("NZDT", 780, "New Zealand Daylight"),
    ("SST", -660, "American Samoa Standard"),
    ("HST", -600, "Hawaii-Aleutian Standard"),
    ("HDT", -540, "Hawaii-Aleutian Daylight"),
    ("AKST", -540, "Alaska Standard"),
    ("AKDT", -480, "Alaska Daylight"),
    ("PST", -480, "Pacific Standard"),
    ("PDT", -420, "Pacific Daylight"),
    ("MST", -420, "Mountain Standard"),
    ("MDT", -360, "Mountain Daylight"),
    ("CST", -360, "Central Standard"),
    ("CDT", -300, "Central Daylight"),
    ("EST", -300, "Eastern Standard"),
    ("EDT", -240, "Eastern Daylight"),
    ("CST", -300, "Cuba Standard"),
    ("CDT", -240, "Cuba Daylight"),
    ("AST", -240, "Atlantic Standard"),
    ("ADT", -180, "Atlantic Daylight"),
    ("NST", -210, "Newfoundland Standard"),
    ("NDT", -150, "Newfoundland Daylight"),
];

/// Names by place, for zones whose file has a bare number for letters or shares
/// its letters with a neighbour. Each place is the last part of a zone's id.
const NAMES_BY_PLACE: &[(&str, &[&str])] = &[
    ("Acre Standard", &["Eirunepe", "Rio_Branco"]),
    ("Afghanistan", &["Kabul"]),
    (
        "Amazon Standard",
        &[
            "Boa_Vista",
            "Campo_Grande",
            "Cuiaba",
            "Manaus",
            "Porto_Velho",
        ],
    ),
    ("Anadyr Standard", &["Anadyr"]),
    (
        "Arabian Standard",
        &["Aden", "Baghdad", "Bahrain", "Kuwait", "Qatar", "Riyadh"],
    ),
    (
        "Argentina Standard",
        &["Buenos_Aires", "Catamarca", "Cordoba", "Jujuy", "Mendoza"],
    ),
    ("Armenia Standard", &["Yerevan"]),
    ("Australian Central Western Standard", &["Eucla"]),
    ("Azerbaijan Standard", &["Baku"]),
    ("Azores Standard", &["Azores"]),
    ("Bangladesh Standard", &["Dhaka"]),
    ("Bhutan", &["Thimphu"]),
    ("Bolivia", &["La_Paz"]),
    (
        "Brasilia Standard",
        &[
            "Araguaina",
            "Bahia",
            "Belem",
            "Fortaleza",
            "Maceio",
            "Recife",
            "Santarem",
            "Sao_Paulo",
        ],
    ),
    ("Brunei", &["Brunei"]),
    ("Cape Verde Standard", &["Cape_Verde"]),
    ("Chatham Standard", &["Chatham"]),
    ("Chile Standard", &["Santiago"]),
    ("Christmas Island", &["Christmas"]),
    ("Chuuk", &["Chuuk", "Truk"]),
    ("Cocos Islands", &["Cocos"]),
    ("Colombia Standard", &["Bogota"]),
    ("Cook Islands Standard", &["Rarotonga"]),
    ("Easter Island Standard", &["Easter"]),
    ("Ecuador", &["Guayaquil"]),
    ("Falkland Islands Standard", &["Stanley"]),
    ("Fernando de Noronha Standard", &["Noronha"]),
    ("Fiji Standard", &["Fiji"]),
    ("French Guiana", &["Cayenne"]),
    ("Galapagos", &["Galapagos"]),
    ("Gambier", &["Gambier"]),
    ("Georgia Standard", &["Tbilisi"]),
    ("Gilbert Islands", &["Tarawa"]),
    ("Greenland Standard", &["Godthab", "Nuuk", "Scoresbysund"]),
    ("Gulf Standard", &["Dubai", "Muscat"]),
    ("Guyana", &["Guyana"]),
    ("Hovd Standard", &["Hovd"]),
    ("India Standard", &["Colombo"]),
    ("Indian Ocean", &["Chagos"]),
    (
        "Indochina",
        &[
            "Bangkok",
            "Ho_Chi_Minh",
            "Phnom_Penh",
            "Saigon",
            "Vientiane",
        ],
    ),
    ("Iran Standard", &["Tehran"]),
    ("Irkutsk Standard", &["Irkutsk"]),
    ("Kamchatka Standard", &["Kamchatka"]),
    (
        "Kazakhstan",
        &[
            "Almaty",
            "Aqtau",
            "Aqtobe",
            "Atyrau",
            "Oral",
            "Qostanay",
            "Qyzylorda",
        ],
    ),
    ("Kosrae", &["Kosrae"]),
    ("Krasnoyarsk Standard", &["Krasnoyarsk", "Novokuznetsk"]),
    ("Kyrgyzstan", &["Bishkek"]),
    ("Line Islands", &["Kiritimati"]),
    ("Lord Howe Standard", &["Lord_Howe"]),
    ("Magadan Standard", &["Magadan"]),
    ("Malaysia", &["Kuala_Lumpur", "Kuching"]),
    ("Maldives", &["Maldives"]),
    ("Marquesas", &["Marquesas"]),
    ("Marshall Islands", &["Kwajalein", "Majuro"]),
    ("Mauritius Standard", &["Mauritius"]),
    ("Mexican Pacific Standard", &["Hermosillo", "Mazatlan"]),
    ("Moscow Standard", &["Minsk"]),
    ("Myanmar", &["Rangoon", "Yangon"]),
    ("Nauru", &["Nauru"]),
    ("Nepal", &["Kathmandu", "Katmandu"]),
    ("New Caledonia Standard", &["Noumea"]),
    ("Niue", &["Niue"]),
    ("Norfolk Island Standard", &["Norfolk"]),
    ("Novosibirsk Standard", &["Novosibirsk"]),
    ("Omsk Standard", &["Omsk"]),
    ("Palau", &["Palau"]),
    ("Papua New Guinea", &["Port_Moresby"]),
    ("Paraguay Standard", &["Asuncion"]),
    ("Peru Standard", &["Lima"]),
    ("Phoenix Islands", &["Enderbury", "Kanton"]),
    ("Pitcairn", &["Pitcairn"]),
    ("Pohnpei", &["Pohnpei", "Ponape"]),
    ("Réunion", &["Reunion"]),
    ("Sakhalin Standard", &["Sakhalin"]),
    ("Samara Standard", &["Samara"]),
    ("Samoa Standard", &["Apia"]),
    ("Seychelles", &["Mahe"]),
    ("Singapore Standard", &["Singapore"]),
    ("Solomon Islands", &["Guadalcanal"]),
    ("South Georgia", &["South_Georgia"]),
    ("St. Pierre & Miquelon Standard", &["Miquelon"]),
    ("Suriname", &["Paramaribo"]),
    ("Tahiti", &["Tahiti"]),
    ("Taiwan Standard", &["Taipei"]),
    ("Tajikistan", &["Dushanbe"]),
    ("Timor-Leste", &["Dili"]),
    ("Tokelau", &["Fakaofo"]),
    ("Tonga Standard", &["Tongatapu"]),
    ("Turkmenistan Standard", &["Ashgabat"]),
    ("Tuvalu", &["Funafuti"]),
    ("Ulaanbaatar Standard", &["Ulaanbaatar"]),
    ("Uruguay Standard", &["Montevideo"]),
    ("Uzbekistan Standard", &["Samarkand", "Tashkent"]),
    ("Vanuatu Standard", &["Efate"]),
    ("Venezuela", &["Caracas"]),
    ("Vladivostok Standard", &["Ust-Nera", "Vladivostok"]),
    ("Volgograd Standard", &["Volgograd"]),
    ("Wake Island", &["Wake"]),
    ("Wallis & Futuna", &["Wallis"]),
    ("Yakutsk Standard", &["Chita", "Khandyga", "Yakutsk"]),
    ("Yekaterinburg Standard", &["Yekaterinburg"]),
    ("Yukon", &["Dawson", "Whitehorse"]),
];

/// The full name of a period, or `None` when it has no name in general use.
fn long_name(id: &str, period: &Period) -> Option<String> {
    let place = id.rsplit('/').next().unwrap_or(id);
    let mut name = if id.starts_with("America/Argentina/") {
        "Argentina Standard".to_owned()
    } else if let Some((name, _)) = NAMES_BY_PLACE
        .iter()
        .find(|(_, places)| places.contains(&place))
    {
        (*name).to_owned()
    } else {
        // The letters name the season already.
        let by_letters = |&&(letters, minutes, _): &&(&str, i32, &str)| {
            letters == period.letters && minutes * 60 == period.offset
        };
        let (_, _, name) = NAMES_BY_LETTERS.iter().find(by_letters)?;
        return Some(format!("{name} Time"));
    };
    if period.summer {
        // English differs: these four have a summer, the others daylight.
        let summer =
            matches!(place, "Azores" | "Santiago" | "Easter") || name.starts_with("Greenland");
        name = name.replace("Standard", if summer { "Summer" } else { "Daylight" });
    }
    name.push_str(" Time");
    Some(name)
}

// ---------------------------------------------------------------------------
// Reading dates
// ---------------------------------------------------------------------------

/// `Date.parse`: the format of the specification, and failing that the looser
/// ones scripts rely on. NaN when the text is neither.
///
/// The loose form is what the first browsers did and every one since has kept:
/// numbers and words are taken in turn and sorted by what follows them. A
/// number before a colon belongs to the time, others to the date; words count
/// by their first three letters; anything in parentheses is a remark.
pub fn parse(s: View<'_>, zone: &Zone) -> f64 {
    let mut reader = Reader { text: s, at: 0 };
    let mut found = Found::default();
    match read_standard(&mut reader, &mut found) {
        Standard::Whole => {}
        Standard::Wrong => return f64::NAN,
        Standard::Other => {
            if read_loose(&mut reader, &mut found).is_none() {
                return f64::NAN;
            }
        }
    }
    found.time_value(zone).unwrap_or(f64::NAN)
}

/// The pieces dates are made of.
#[derive(Clone, Copy, PartialEq)]
enum Piece {
    End,
    /// The value, as far as nine digits go, and how many digits there were.
    Number(i32, usize),
    /// The first three letters in lower case, and the full length.
    Word([u8; 3], usize),
    Space,
    Mark(u8),
    /// A remark in parentheses, or a character with no meaning here.
    Other,
}

#[derive(Clone, Copy)]
struct Reader<'a> {
    text: View<'a>,
    at: usize,
}

impl Reader<'_> {
    fn unit(&self) -> Option<u16> {
        (self.at < self.text.len()).then(|| self.text.at(self.at))
    }

    fn next(&mut self) -> Piece {
        let start = self.at;
        let Some(first) = self.unit() else {
            return Piece::End;
        };
        let digit = |u: u16| (0x30..0x3A).contains(&u);
        // Everything above the capital letters makes words, accents included.
        let letter = |u: u16| u >= 0x41 && !is_space(u);
        if digit(first) {
            while self.unit() == Some(0x30) {
                self.at += 1;
            }
            let (mut value, mut count) = (0, 0);
            while let Some(u) = self.unit().filter(|&u| digit(u)) {
                if count < 9 {
                    value = value * 10 + i32::from(u - 0x30);
                    count += 1;
                }
                self.at += 1;
            }
            return Piece::Number(value, self.at - start);
        }
        if letter(first) {
            let mut head = [0; 3];
            while let Some(u) = self.unit().filter(|&u| letter(u)) {
                if let Some(slot) = head.get_mut(self.at - start) {
                    *slot = u8::try_from(u).unwrap_or(0xFF).to_ascii_lowercase();
                }
                self.at += 1;
            }
            return Piece::Word(head, self.at - start);
        }
        self.at += 1;
        match first as u8 {
            _ if is_space(first) => {
                while self.unit().is_some_and(is_space) {
                    self.at += 1;
                }
                Piece::Space
            }
            b'(' => {
                let mut depth = 1;
                while depth > 0 {
                    match self.unit() {
                        None => break,
                        Some(0x28) => depth += 1,
                        Some(0x29) => depth -= 1,
                        Some(_) => {}
                    }
                    self.at += 1;
                }
                Piece::Other
            }
            mark @ (b':' | b'-' | b'+' | b'.' | b')') => Piece::Mark(mark),
            _ => Piece::Other,
        }
    }

    fn peek(&self) -> Piece {
        self.clone().next()
    }

    fn skip(&mut self, mark: u8) -> bool {
        let found = self.unit() == Some(u16::from(mark));
        self.at += usize::from(found);
        found
    }

    /// A number of exactly `len` digits and at most `max`, or nothing taken.
    fn exact(&mut self, len: usize, min: i32, max: i32) -> Option<i32> {
        match self.peek() {
            Piece::Number(n, digits) if digits == len && (min..=max).contains(&n) => {
                self.at += digits;
                Some(n)
            }
            _ => None,
        }
    }

    /// The digits after the point of a second, as milliseconds; those past the
    /// third are dropped.
    fn fraction(&mut self) -> Option<i32> {
        let start = self.at;
        let Piece::Number(..) = self.next() else {
            return None;
        };
        let digit = |i: usize| {
            if i < self.at {
                i32::from(self.text.at(i)) - 0x30
            } else {
                0
            }
        };
        Some(digit(start) * 100 + digit(start + 1) * 10 + digit(start + 2))
    }
}

/// What has been read so far, not yet checked as a whole.
#[derive(Default)]
struct Found {
    /// Numbers of the date in the order they came.
    date: [i32; 3],
    dates: usize,
    /// 1 for January.
    named_month: Option<i32>,
    /// In the order of the specification: year first, and years below 100 mean
    /// themselves.
    standard: bool,
    /// Hour, minute, second, millisecond.
    time: [i32; 4],
    times: usize,
    /// Hours to add for AM or PM.
    half_day: Option<i32>,
    zone_sign: Option<i32>,
    zone_hour: Option<i32>,
    zone_minute: Option<i32>,
}

impl Found {
    fn add_date(&mut self, n: i32) -> Option<()> {
        *self.date.get_mut(self.dates)? = n;
        self.dates += 1;
        Some(())
    }

    fn add_time(&mut self, n: i32) -> Option<()> {
        *self.time.get_mut(self.times)? = n;
        self.times += 1;
        Some(())
    }

    /// Whether `n` can be the next part of a time already begun.
    fn wants_time(&self, n: i32) -> bool {
        match self.times {
            1 | 2 => (0..60).contains(&n),
            3 => (0..1000).contains(&n),
            _ => false,
        }
    }

    fn set_zone(&mut self, hours: i32) {
        self.zone_sign = Some(if hours < 0 { -1 } else { 1 });
        self.zone_hour = Some(hours.abs());
        self.zone_minute = Some(0);
    }

    fn is_utc(&self) -> bool {
        self.zone_hour == Some(0) && self.zone_minute == Some(0)
    }

    fn time_value(mut self, zone: &Zone) -> Option<f64> {
        let day = self.day()?;
        if let Some(add) = self.half_day {
            if !(0..=12).contains(&self.time[0]) {
                return None;
            }
            self.time[0] = self.time[0] % 12 + add;
        }
        let [hour, minute, second, ms] = self.time;
        let fits = (0..24).contains(&hour)
            && (0..60).contains(&minute)
            && (0..60).contains(&second)
            && (0..1000).contains(&ms);
        // Midnight may also be written as the end of the day.
        if !fits && self.time != [24, 0, 0, 0] {
            return None;
        }
        let within = (hour * 3600 + minute * 60 + second) * 1000 + ms;
        let t = make_date(day, f64::from(within));
        let t = if let Some(sign) = self.zone_sign {
            let hours = i64::from(self.zone_hour.unwrap_or(0));
            let seconds = hours * 3600 + i64::from(self.zone_minute.unwrap_or(0)) * 60;
            let seconds = i32::try_from(seconds).ok()?;
            t - f64::from(sign) * f64::from(seconds) * 1000.0
        } else if t.abs() > MAX_TIME + MS_PER_DAY * 2.0 {
            // Out of reach, and the zone's tables need not hear of it.
            return None;
        } else {
            zone.local_to_utc(t)
        };
        Some(time_clip(t))
    }

    /// Settles which number is the year, the month and the day.
    fn day(&self) -> Option<f64> {
        if self.dates == 0 {
            return None;
        }
        // What was left out is the first.
        let mut date = self.date;
        date[self.dates..].fill(1);
        let [a, b, c] = date;
        let is_day = |n: i32| (1..=31).contains(&n);
        let (mut year, month, day) = match self.named_month {
            None if self.standard || !is_day(a) => (a, b, c),
            None => (c, a, b),
            // With the month named, the first number is the day if it can be.
            Some(month) if is_day(a) => (b, month, a),
            Some(month) => (a, month, b),
        };
        if !self.standard {
            year += match year {
                0..=49 => 2000,
                50..=99 => 1900,
                _ => 0,
            };
        }
        if !(1..=12).contains(&month) || !is_day(day) {
            return None;
        }
        Some(make_day(
            f64::from(year),
            f64::from(month - 1),
            f64::from(day),
        ))
    }
}

enum Standard {
    /// All of the text was a date in the standard format.
    Whole,
    /// It began as one, up to the time, and then was not.
    Wrong,
    /// The rest is for the loose reading to make sense of.
    Other,
}

/// `YYYY-MM-DDTHH:mm:ss.sssZ`, any part after the year left out, and years with
/// a sign and six digits.
fn read_standard(reader: &mut Reader<'_>, found: &mut Found) -> Standard {
    let sign = match reader.peek() {
        Piece::Mark(b'-') => -1,
        Piece::Mark(b'+') => 1,
        _ => 0,
    };
    let year = if sign == 0 {
        reader.exact(4, 0, 9999)
    } else {
        reader.at += 1;
        match reader.exact(6, 0, 999_999) {
            // There is one year zero and it is positive.
            Some(0) if sign < 0 => return Standard::Wrong,
            year => year.map(|y| y * sign),
        }
    };
    let Some(year) = year else {
        return Standard::Other;
    };
    found.date[0] = year;
    found.dates = 1;
    for max in [12, 31] {
        if !reader.skip(b'-') {
            break;
        }
        let Some(n) = reader.exact(2, 1, max) else {
            return Standard::Other;
        };
        found.date[found.dates] = n;
        found.dates += 1;
    }
    match reader.peek() {
        Piece::End => found.set_zone(0),
        Piece::Word([b't', ..], 1) => {
            reader.at += 1;
            if read_standard_time(reader, found).is_none() || reader.peek() != Piece::End {
                return Standard::Wrong;
            }
        }
        _ => return Standard::Other,
    }
    found.standard = true;
    Standard::Whole
}

fn read_standard_time(reader: &mut Reader<'_>, found: &mut Found) -> Option<()> {
    found.time[0] = reader.exact(2, 0, 24)?;
    // Nothing but zeros may follow the hour 24.
    let whole = |max| if found.time[0] == 24 { 0 } else { max };
    let colon = |reader: &mut Reader<'_>| reader.skip(b':').then_some(());
    colon(reader)?;
    let minute = reader.exact(2, 0, whole(59))?;
    let (mut second, mut ms) = (0, 0);
    if reader.skip(b':') {
        second = reader.exact(2, 0, whole(59))?;
        if reader.skip(b'.') {
            let start = reader.at;
            ms = reader.fraction()?;
            // Digits too small to keep still make it later than midnight.
            let zeros = reader
                .text
                .slice(start, reader.at)
                .units()
                .all(|u| u == 0x30);
            if found.time[0] == 24 && !zeros {
                return None;
            }
        }
    }
    found.time = [found.time[0], minute, second, ms];
    found.times = 4;
    match reader.peek() {
        Piece::Word([b'z', ..], 1) => {
            reader.at += 1;
            found.set_zone(0);
        }
        Piece::Mark(sign @ (b'+' | b'-')) => {
            reader.at += 1;
            let (hour, minute) = if let Some(both) = reader.exact(4, 0, 2359) {
                (both / 100, both % 100)
            } else {
                let hour = reader.exact(2, 0, 23)?;
                colon(reader)?;
                (hour, reader.exact(2, 0, 59)?)
            };
            if minute > 59 {
                return None;
            }
            found.zone_sign = Some(if sign == b'-' { -1 } else { 1 });
            found.zone_hour = Some(hour);
            found.zone_minute = Some(minute);
        }
        _ => {}
    }
    Some(())
}

/// What a word means in a date.
enum Meaning {
    Month(i32),
    /// Hours to add to one of the first twelve.
    HalfDay(i32),
    /// Hours east of Greenwich.
    Zone(i32),
    Nothing,
}

fn meaning(head: [u8; 3], len: usize) -> Meaning {
    let month = MONTH_NAMES
        .iter()
        .position(|m| m.as_bytes().eq_ignore_ascii_case(&head));
    if let Some(month) = month {
        return Meaning::Month(month as i32 + 1);
    }
    match &head[..len.min(3)] {
        _ if len > 3 => Meaning::Nothing,
        b"am" => Meaning::HalfDay(0),
        b"pm" => Meaning::HalfDay(12),
        b"z" | b"ut" | b"utc" | b"gmt" => Meaning::Zone(0),
        b"edt" => Meaning::Zone(-4),
        b"est" | b"cdt" => Meaning::Zone(-5),
        b"cst" | b"mdt" => Meaning::Zone(-6),
        b"mst" | b"pdt" => Meaning::Zone(-7),
        b"pst" => Meaning::Zone(-8),
        _ => Meaning::Nothing,
    }
}

fn read_loose(reader: &mut Reader<'_>, found: &mut Found) -> Option<()> {
    let mut seen_number = found.dates > 0;
    loop {
        match reader.next() {
            Piece::End => return Some(()),
            Piece::Number(n, _) => {
                seen_number = true;
                read_loose_number(reader, found, n)?;
            }
            Piece::Word(head, len) => match meaning(head, len) {
                Meaning::HalfDay(add) if found.times > 0 => found.half_day = Some(add),
                Meaning::Month(month) => {
                    found.named_month = Some(month);
                    reader.skip(b'-');
                }
                Meaning::Zone(hours) if seen_number => found.set_zone(hours),
                // Unknown words may only come first, and not touching a number.
                _ if seen_number || matches!(reader.peek(), Piece::Number(..)) => return None,
                _ => {}
            },
            Piece::Mark(sign @ (b'+' | b'-')) if found.is_utc() || found.times > 0 => {
                seen_number = true;
                read_loose_zone(reader, found, if sign == b'-' { -1 } else { 1 })?;
            }
            Piece::Mark(b'+' | b'-' | b')') if seen_number => return None,
            _ => {}
        }
    }
}

fn read_loose_number(reader: &mut Reader<'_>, found: &mut Found, n: i32) -> Option<()> {
    if reader.skip(b':') {
        if reader.skip(b':') {
            // `5::` is an hour with the minutes left out.
            if found.times > 0 {
                return None;
            }
            found.add_time(n)?;
            return found.add_time(0);
        }
        found.add_time(n)?;
        reader.skip(b'.');
        return Some(());
    }
    if reader.unit() == Some(u16::from(b'.')) {
        reader.at += 1;
        if found.wants_time(n) {
            found.add_time(n)?;
            let ms = reader.fraction()?;
            found.add_time(ms);
            found.times = 4;
            return Some(());
        }
    }
    if found.zone_hour.is_some() && found.zone_minute.is_none() && (0..60).contains(&n) {
        found.zone_minute = Some(n);
        return Some(());
    }
    if found.wants_time(n) {
        // The last part of a time has to stand clear of what follows.
        found.add_time(n)?;
        found.times = 4;
        return match reader.peek() {
            Piece::End | Piece::Space | Piece::Mark(b'+' | b'-') | Piece::Word([b'z', ..], 1) => {
                Some(())
            }
            _ => None,
        };
    }
    found.add_date(n)?;
    reader.skip(b'-');
    Some(())
}

/// The offset after a sign: `5`, `05`, `530`, `0530` or `05:30`.
fn read_loose_zone(reader: &mut Reader<'_>, found: &mut Found, sign: i32) -> Option<()> {
    found.zone_sign = Some(sign);
    let (mut n, mut digits) = (0, 0);
    if let Piece::Number(value, len) = reader.peek() {
        reader.at += len;
        (n, digits) = (value, len);
    }
    (found.zone_hour, found.zone_minute) = if reader.unit() == Some(u16::from(b':')) {
        // The minutes come as a number of their own.
        (Some(n), None)
    } else {
        match digits {
            1 | 2 => (Some(n), Some(0)),
            3 | 4 => (Some(n / 100), Some(n % 100)),
            _ => return None,
        }
    };
    Some(())
}

// ---------------------------------------------------------------------------
// Writing dates
// ---------------------------------------------------------------------------

const INVALID: &str = "Invalid Date";

fn push_padded(out: &mut String, n: u32, width: usize) {
    let mut digits = [b'0'; 10];
    let mut rest = n;
    let mut at = digits.len();
    while rest > 0 {
        at -= 1;
        digits[at] = b'0' + (rest % 10) as u8;
        rest /= 10;
    }
    let from = at.min(digits.len() - width);
    out.extend(digits[from..].iter().map(|&b| char::from(b)));
}

/// At least four digits, with a minus before the common era.
fn push_year(out: &mut String, year: i32) {
    if year < 0 {
        out.push('-');
    }
    push_padded(out, year.unsigned_abs(), 4);
}

/// `YYYY-MM-DDTHH:mm:ss.sssZ`. The caller throws for an invalid date.
pub fn to_iso_string(t: f64) -> String {
    if !t.is_finite() {
        return INVALID.to_owned();
    }
    let f = fields(t);
    let mut out = String::with_capacity(27);
    if (0..=9999).contains(&f.year) {
        push_padded(&mut out, f.year as u32, 4);
    } else {
        out.push(if f.year < 0 { '-' } else { '+' });
        push_padded(&mut out, f.year.unsigned_abs(), 6);
    }
    for (mark, n) in [
        ('-', f.month + 1),
        ('-', f.date),
        ('T', f.hour),
        (':', f.minute),
        (':', f.second),
    ] {
        out.push(mark);
        push_padded(&mut out, n, 2);
    }
    out.push('.');
    push_padded(&mut out, f.ms, 3);
    out.push('Z');
    out
}

fn push_clock(out: &mut String, f: &Fields) {
    push_padded(out, f.hour, 2);
    out.push(':');
    push_padded(out, f.minute, 2);
    out.push(':');
    push_padded(out, f.second, 2);
}

/// `Fri Dec 25 2026`
fn push_date(out: &mut String, f: &Fields) {
    out.push_str(DAY_NAMES[f.week_day as usize]);
    out.push(' ');
    out.push_str(MONTH_NAMES[f.month as usize]);
    out.push(' ');
    push_padded(out, f.date, 2);
    out.push(' ');
    push_year(out, f.year);
}

/// `15:04:05 GMT+0530 (India Standard Time)`
fn push_time(out: &mut String, f: &Fields, t: f64, zone: &Zone) {
    push_clock(out, f);
    let minutes = (zone.offset_utc(t) / 60_000.0) as i32;
    out.push_str(" GMT");
    out.push(if minutes < 0 { '-' } else { '+' });
    push_padded(out, minutes.unsigned_abs() / 60, 2);
    push_padded(out, minutes.unsigned_abs() % 60, 2);
    out.push_str(" (");
    out.push_str(&zone.name(t));
    out.push(')');
}

/// Runs `write` with the local fields, unless there is no date.
fn local_text(t: f64, zone: &Zone, write: impl FnOnce(&mut String, &Fields)) -> String {
    if !t.is_finite() {
        return INVALID.to_owned();
    }
    let mut out = String::with_capacity(64);
    write(&mut out, &fields(zone.to_local(t)));
    out
}

/// `Date.prototype.toString`.
pub fn to_string(t: f64, zone: &Zone) -> String {
    local_text(t, zone, |out, f| {
        push_date(out, f);
        out.push(' ');
        push_time(out, f, t, zone);
    })
}

pub fn to_date_string(t: f64, zone: &Zone) -> String {
    local_text(t, zone, push_date)
}

pub fn to_time_string(t: f64, zone: &Zone) -> String {
    local_text(t, zone, |out, f| push_time(out, f, t, zone))
}

/// `Fri, 25 Dec 2026 09:34:05 GMT`
pub fn to_utc_string(t: f64) -> String {
    if !t.is_finite() {
        return INVALID.to_owned();
    }
    let f = fields(t);
    let mut out = String::with_capacity(32);
    out.push_str(DAY_NAMES[f.week_day as usize]);
    out.push_str(", ");
    push_padded(&mut out, f.date, 2);
    out.push(' ');
    out.push_str(MONTH_NAMES[f.month as usize]);
    out.push(' ');
    push_year(&mut out, f.year);
    out.push(' ');
    push_clock(&mut out, &f);
    out.push_str(" GMT");
    out
}

/// `12/25/2026`. Years before the first count backwards from 1 with no sign,
/// as American dates write them.
fn push_locale_date(out: &mut String, f: &Fields) {
    let year = if f.year > 0 { f.year } else { 1 - f.year };
    push_number(out, f64::from(f.month + 1));
    out.push('/');
    push_number(out, f64::from(f.date));
    out.push('/');
    push_number(out, f64::from(year));
}

/// `3:04:05 PM`
fn push_locale_time(out: &mut String, f: &Fields) {
    push_number(out, f64::from((f.hour + 11) % 12 + 1));
    out.push(':');
    push_padded(out, f.minute, 2);
    out.push(':');
    push_padded(out, f.second, 2);
    out.push_str(if f.hour < 12 { " AM" } else { " PM" });
}

/// `Date.prototype.toLocaleString` without options, in American English.
pub fn to_locale_string(t: f64, zone: &Zone) -> String {
    local_text(t, zone, |out, f| {
        push_locale_date(out, f);
        out.push_str(", ");
        push_locale_time(out, f);
    })
}

pub fn to_locale_date_string(t: f64, zone: &Zone) -> String {
    local_text(t, zone, push_locale_date)
}

pub fn to_locale_time_string(t: f64, zone: &Zone) -> String {
    local_text(t, zone, push_locale_time)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(s: &str, zone: &Zone) -> f64 {
        parse(View::Latin1(s.as_bytes()), zone)
    }
    fn posix(rule: &str) -> Zone {
        Zone::parse_posix(rule).expect(rule)
    }

    /// A version 2 file: one change in 1970, then the rule.
    fn small_file() -> Vec<u8> {
        let head = |counts: [u32; 6]| {
            let mut out = b"TZif2".to_vec();
            out.resize(20, 0);
            out.extend(counts.iter().flat_map(|c| c.to_be_bytes()));
            out
        };
        let mut file = head([0, 0, 0, 0, 1, 4]);
        file.extend([0, 0, 0, 0, 0, 0]);
        file.extend(b"UTC\0");
        file.extend(head([0, 0, 0, 1, 2, 8]));
        file.extend(86_400_i64.to_be_bytes());
        file.push(1);
        file.extend((-17_762_i32).to_be_bytes());
        file.extend([0, 0]);
        file.extend((-18_000_i32).to_be_bytes());
        file.extend([0, 4]);
        file.extend(b"LMT\0EST\0\nEST5EDT,M3.2.0,M11.1.0\n");
        file
    }

    #[test]
    fn days_and_dates_agree_across_the_whole_range() {
        for days in (-100_000_000..=100_000_000).step_by(9_973) {
            let (year, month, date) = civil_from_days(days);
            assert_eq!(days_from_civil(year, month, date as i32), days);
        }
        assert_eq!(days_from_civil(1970, 0, 1), 0);
        assert_eq!(civil_from_days(-1), (1969, 11, 31));
        assert_eq!(week_day(0.0), 4);
        assert_eq!(day(8.64e15 - 1.0), 99_999_999.0);
        assert_eq!(make_day(2020.0, 25.0, 0.0), make_day(2022.0, 0.0, 31.0));
        assert!(make_day(f64::NAN, 0.0, 1.0).is_nan() && make_day(1e9, 0.0, 1.0).is_nan());
        assert!(time_clip(8.64e15 + 1.0).is_nan());
        assert!(time_clip(-0.0).is_sign_positive());
    }

    #[test]
    fn a_zone_file_gives_history_and_its_rule_the_future() {
        let file = small_file();
        let zone = Zone::parse_tzif(&file).expect("a valid file");
        assert_eq!(zone.offset_utc(0.0), -17_762_000.0);
        assert_eq!(zone.offset_utc(1e8), -18_000_000.0);
        assert_eq!(zone.offset_utc(read("2525-07-01", &zone)), -14_400_000.0);
        assert_eq!(
            zone.name(read("2525-01-01", &zone)),
            "Eastern Standard Time"
        );
        for len in 0..file.len() - 24 {
            assert!(
                Zone::parse_tzif(&file[..len]).is_none(),
                "cut to {len} bytes"
            );
        }
    }

    #[test]
    fn skipped_and_repeated_times_use_the_offset_from_before_the_change() {
        for (rule, text, utc) in [
            (
                "EST5EDT,M3.2.0,M11.1.0",
                "2025-03-09T02:30",
                "2025-03-09T07:30:00.000Z",
            ),
            (
                "EST5EDT,M3.2.0,M11.1.0",
                "2025-11-02T01:30",
                "2025-11-02T05:30:00.000Z",
            ),
            ("EST5EDT", "2025-11-02T02:00", "2025-11-02T07:00:00.000Z"),
            (
                "AEST-10AEDT,M10.1.0,M4.1.0/3",
                "2025-01-01T00:00",
                "2024-12-31T13:00:00.000Z",
            ),
            (
                "AEST-10AEDT,M10.1.0,M4.1.0/3",
                "2025-04-06T02:30",
                "2025-04-05T15:30:00.000Z",
            ),
            (
                "<+0330>-3:30",
                "2025-01-01T00:00",
                "2024-12-31T20:30:00.000Z",
            ),
            // Summer all year long.
            (
                "XXX3EDT4,0/0,J365/23",
                "2025-01-01T00:30",
                "2025-01-01T04:30:00.000Z",
            ),
        ] {
            let zone = posix(rule);
            assert_eq!(to_iso_string(read(text, &zone)), utc, "{rule} {text}");
        }
        for rule in [
            "",
            "E5",
            "EST",
            "EST5EDT,M13.1.0,M1.1.0",
            "EST5EDT,M3.2.0",
            "EST5x,,",
        ] {
            assert!(Zone::parse_posix(rule).is_none(), "{rule}");
        }
    }

    #[test]
    fn dates_read_in_the_standard_and_the_loose_forms() {
        let zone = posix("CET-1CEST,M3.5.0,M10.5.0/3");
        for (text, utc) in [
            ("2020-01-02", "2020-01-02T00:00:00.000Z"),
            ("2020-01-02T00:00", "2020-01-01T23:00:00.000Z"),
            ("2020-07-02T24:00Z", "2020-07-03T00:00:00.000Z"),
            (
                "-000001-01-01T00:00:00.12345Z",
                "-000001-01-01T00:00:00.123Z",
            ),
            ("+275760-09-13", "+275760-09-13T00:00:00.000Z"),
            ("Jan 1 2020 10:00 PM GMT+0530", "2020-01-01T16:30:00.000Z"),
            ("1/2/2020", "2020-01-01T23:00:00.000Z"),
            ("2020/01/02 3:04:05.6", "2020-01-02T02:04:05.600Z"),
            (
                "Tue, 07 Jan 2020 08:09:10 -0800",
                "2020-01-07T16:09:10.000Z",
            ),
            (
                "Thu Jul 02 2020 00:00:00 GMT+0200 (Central (European) Summer Time)",
                "2020-07-01T22:00:00.000Z",
            ),
            ("12/25/2026, 3:04:05 PM", "2026-12-25T14:04:05.000Z"),
            ("1 Feb 49 EST", "2049-02-01T05:00:00.000Z"),
        ] {
            assert_eq!(to_iso_string(read(text, &zone)), utc, "{text}");
        }
        for text in [
            "",
            "-000000",
            "-000000-01-01T00:00:00Z",
            "2020-13-01",
            "2020-01-01T25:00",
            "2020-01-01T24:01",
            "2020-01-01T24:00:00.0001",
            "2020-01-01T00",
            "+275760-09-13T00:00:00.001Z",
            "hello",
            "2020-01-01T00:00+1:00",
            "12 foo 2020",
            "Jan 32 2020",
        ] {
            assert!(read(text, &zone).is_nan(), "{text}");
        }
    }

    #[test]
    fn dates_print_in_every_form() {
        let zone = posix("IST-5:30");
        let t = 1_798_191_245_006.0;
        assert_eq!(to_iso_string(t), "2026-12-25T09:34:05.006Z");
        assert_eq!(
            to_string(t, &zone),
            "Fri Dec 25 2026 15:04:05 GMT+0530 (India Standard Time)"
        );
        assert_eq!(to_utc_string(t), "Fri, 25 Dec 2026 09:34:05 GMT");
        assert_eq!(to_locale_string(t, &zone), "12/25/2026, 3:04:05 PM");
        assert_eq!(
            to_locale_time_string(1_798_137_000_000.0, &zone),
            "12:00:00 AM"
        );
        assert_eq!(to_date_string(-6.3e13, &Zone::utc()), "Sat Aug 11 -0027");
        assert_eq!(to_iso_string(-6.3e14), "-017994-02-04T08:00:00.000Z");
        assert_eq!(to_string(f64::NAN, &zone), "Invalid Date");
        assert_eq!(posix("<-03>3").name(0.0), "GMT-03:00");
    }
}
