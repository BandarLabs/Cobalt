//! Events that repeat: reading the rule, and writing out what it means.
//!
//! Everything here is worked out on the clock the event was written for, as
//! minutes from 1970. A class at nine is at nine all year, whatever its place
//! does to its clocks, so a repeat is found first and becomes a moment after.

use crate::day::{month_length, week_start, weekday, year_length, Day, DAY_MINUTES};
use crate::value::{self, Time};
use crate::MAX_EVENTS;

/// How many days, weeks or months one rule may be followed through. A daily
/// event with a condition on it gets here after more than two centuries, so
/// only a file made to waste time ever does.
const MAX_PERIODS: i64 = 100_000;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Frequency {
    Minutely,
    Hourly,
    Daily,
    Weekly,
    Monthly,
    Yearly,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum End {
    Never,
    Count(i64),
    /// As the file wrote it. The calendar turns it into the event's own clock.
    Until(Time),
}

/// A day of the week, and which one of the month or year where the rule says:
/// `2TU` is the second Tuesday and `-1FR` the last Friday. 0 is every one.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct WeekdayOf {
    which: i64,
    weekday: u8,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Rule {
    frequency: Frequency,
    interval: i64,
    pub(crate) end: End,
    months: Vec<i64>,
    weeks: Vec<i64>,
    year_days: Vec<i64>,
    month_days: Vec<i64>,
    weekdays: Vec<WeekdayOf>,
    hours: Vec<i64>,
    minutes: Vec<i64>,
    positions: Vec<i64>,
    week_start: u8,
}

fn weekday_named(name: &str) -> Option<u8> {
    const NAMES: [&str; 7] = ["MO", "TU", "WE", "TH", "FR", "SA", "SU"];
    NAMES
        .iter()
        .position(|known| known.eq_ignore_ascii_case(name))
        .and_then(|at| u8::try_from(at).ok())
}

/// A list of numbers, each between the two ends. Below zero counts from the
/// end of the month or year, and 0 is only allowed where the range starts there.
fn numbers(text: &str, low: i64, high: i64) -> Option<Vec<i64>> {
    let mut found = Vec::new();
    for part in text.split(',') {
        let number: i64 = part.trim().parse().ok()?;
        if !(low..=high).contains(&number) || (number == 0 && low < 0) {
            return None;
        }
        found.push(number);
    }
    found.sort_unstable();
    found.dedup();
    Some(found)
}

fn weekdays(text: &str) -> Option<Vec<WeekdayOf>> {
    let mut found = Vec::new();
    for part in text.split(',') {
        let part = part.trim();
        if !part.is_ascii() || part.len() < 2 {
            return None;
        }
        let (which, name) = part.split_at(part.len() - 2);
        let which = if which.is_empty() {
            0
        } else {
            which
                .parse::<i64>()
                .ok()
                .filter(|which| (-53..=53).contains(which) && *which != 0)?
        };
        let day = WeekdayOf {
            which,
            weekday: weekday_named(name)?,
        };
        if !found.contains(&day) {
            found.push(day);
        }
    }
    Some(found)
}

impl Rule {
    /// Reads `FREQ=WEEKLY;BYDAY=TU,TH;UNTIL=20261231`.
    ///
    /// `None` for a rule with a part that cannot be read. Following the rest
    /// of it would put the event on days nobody asked for.
    pub(crate) fn read(text: &str) -> Option<Self> {
        let mut frequency = None;
        let mut rule = Self {
            frequency: Frequency::Daily,
            interval: 1,
            end: End::Never,
            months: Vec::new(),
            weeks: Vec::new(),
            year_days: Vec::new(),
            month_days: Vec::new(),
            weekdays: Vec::new(),
            hours: Vec::new(),
            minutes: Vec::new(),
            positions: Vec::new(),
            week_start: 0,
        };
        for part in text.trim().split(';').filter(|part| !part.is_empty()) {
            let (name, value) = part.split_once('=')?;
            match name.trim().to_ascii_uppercase().as_str() {
                "FREQ" => {
                    frequency = Some(match value.trim().to_ascii_uppercase().as_str() {
                        "MINUTELY" => Frequency::Minutely,
                        "HOURLY" => Frequency::Hourly,
                        "DAILY" => Frequency::Daily,
                        "WEEKLY" => Frequency::Weekly,
                        "MONTHLY" => Frequency::Monthly,
                        "YEARLY" => Frequency::Yearly,
                        _ => return None,
                    });
                }
                "INTERVAL" => {
                    rule.interval = value
                        .trim()
                        .parse::<i64>()
                        .ok()
                        .filter(|interval| (1..=100_000).contains(interval))?;
                }
                "COUNT" => {
                    let count = value
                        .trim()
                        .parse::<i64>()
                        .ok()
                        .filter(|count| *count >= 1)?;
                    rule.end = End::Count(count);
                }
                "UNTIL" => rule.end = End::Until(value::time(value, None)?),
                "BYMONTH" => rule.months = numbers(value, 1, 12)?,
                "BYWEEKNO" => rule.weeks = numbers(value, -53, 53)?,
                "BYYEARDAY" => rule.year_days = numbers(value, -366, 366)?,
                "BYMONTHDAY" => rule.month_days = numbers(value, -31, 31)?,
                "BYDAY" => rule.weekdays = weekdays(value)?,
                "BYHOUR" => rule.hours = numbers(value, 0, 23)?,
                "BYMINUTE" => rule.minutes = numbers(value, 0, 59)?,
                "BYSETPOS" => rule.positions = numbers(value, -366, 366)?,
                "WKST" => rule.week_start = weekday_named(value.trim())?,
                // Seconds are not shown anywhere, and a name nobody has
                // standardised cannot change which days are meant.
                _ => {}
            }
        }
        rule.frequency = frequency?;
        Some(rule)
    }

    /// The starts between `low` and `high`, in order, with the first start
    /// always among them if it is in range.
    ///
    /// `start`, `low` and `high` are minutes on the event's own clock, and so
    /// is a time in [`End::Until`] by now. A calendar shows the start of an
    /// event even when the rule beside it would not have picked that day, and
    /// counts it, so this does too.
    pub(crate) fn starts(&self, start: i64, low: i64, high: i64) -> Vec<i64> {
        let mut out = Vec::new();
        let last = match self.end {
            End::Until(Time::Day(day)) => high.min(day * DAY_MINUTES + DAY_MINUTES - 1),
            End::Until(Time::Floating(at) | Time::Utc(at) | Time::Zoned(at, _)) => high.min(at),
            End::Never | End::Count(_) => high,
        };
        let mut left = match self.end {
            End::Count(count) => count,
            End::Never | End::Until(_) => i64::MAX,
        };
        if start >= low && start <= high {
            out.push(start);
        }
        left -= 1;
        let walk = Walk::new(self, start);
        let mut period = 0;
        let ahead = walk.period_before(low);
        let mut steps = 0;
        while steps < MAX_PERIODS && left > 0 {
            steps += 1;
            if walk.first_day(period) * DAY_MINUTES > last {
                break;
            }
            for at in walk.period(period) {
                if at <= start {
                    continue;
                }
                if at > last || left == 0 || out.len() > MAX_EVENTS {
                    return out;
                }
                left -= 1;
                if at >= low {
                    out.push(at);
                }
            }
            period += 1;
            // The periods between the first and the page being shown can be
            // stepped over at once, if it is known how many starts each has.
            if period == 1 && ahead > 1 {
                if let Some(each) = self.starts_a_period() {
                    let skipped = ahead - 1;
                    left = left.saturating_sub(each.saturating_mul(skipped));
                    period += skipped;
                } else if !matches!(self.end, End::Count(_)) {
                    period = ahead;
                }
            }
        }
        out
    }

    /// How many starts every period after the first one has, for the rules
    /// where that never changes.
    fn starts_a_period(&self) -> Option<i64> {
        let plain = self.months.is_empty()
            && self.weeks.is_empty()
            && self.year_days.is_empty()
            && self.month_days.is_empty()
            && self.hours.is_empty()
            && self.minutes.is_empty()
            && self.positions.is_empty();
        if !plain {
            return None;
        }
        match self.frequency {
            Frequency::Minutely | Frequency::Hourly | Frequency::Daily => {
                self.weekdays.is_empty().then_some(1)
            }
            Frequency::Weekly => {
                let mut days = self.weekday_set();
                days.dedup();
                i64::try_from(days.len().max(1)).ok()
            }
            Frequency::Monthly | Frequency::Yearly => None,
        }
    }

    /// The days of the week named, in the order a week of this rule has them.
    fn weekday_set(&self) -> Vec<u8> {
        let mut days: Vec<u8> = self.weekdays.iter().map(|day| day.weekday).collect();
        days.sort_unstable_by_key(|day| (*day + 7 - self.week_start) % 7);
        days
    }
}

/// One rule being followed from one start.
struct Walk<'a> {
    rule: &'a Rule,
    day: i64,
    date: Day,
    minute: i64,
}

impl<'a> Walk<'a> {
    fn new(rule: &'a Rule, start: i64) -> Self {
        let day = start.div_euclid(DAY_MINUTES);
        Self {
            rule,
            day,
            date: Day::from_number(day),
            minute: start.rem_euclid(DAY_MINUTES),
        }
    }

    /// Minutes between two starts of a rule that repeats within a day.
    fn stride(&self) -> i64 {
        match self.rule.frequency {
            Frequency::Minutely => self.rule.interval,
            _ => self.rule.interval * 60,
        }
    }

    /// The year and month, from 1, that a period of a monthly rule is.
    fn month(&self, period: i64) -> (i32, u8) {
        let count = i64::from(self.date.year) * 12 + i64::from(self.date.month) - 1
            + period * self.rule.interval;
        // Past the last year there is nothing to find, and the caller stops
        // when a period begins after the days it wants.
        let count = count.min(9999 * 12 + 11);
        (
            i32::try_from(count.div_euclid(12)).unwrap_or(9999),
            u8::try_from(count.rem_euclid(12) + 1).unwrap_or(12),
        )
    }

    fn year(&self, period: i64) -> i32 {
        i32::try_from((i64::from(self.date.year) + period * self.rule.interval).min(9999))
            .unwrap_or(9999)
    }

    /// A day no start of this period can come before.
    fn first_day(&self, period: i64) -> i64 {
        match self.rule.frequency {
            Frequency::Minutely | Frequency::Hourly => {
                self.day + (self.minute + period * self.stride()).div_euclid(DAY_MINUTES)
            }
            Frequency::Daily => self.day + period * self.rule.interval,
            Frequency::Weekly => {
                week_start(self.day, self.rule.week_start) + period * self.rule.interval * 7
            }
            Frequency::Monthly => {
                let (year, month) = self.month(period);
                first_of(year, month)
            }
            // The first week of a year can begin in December.
            Frequency::Yearly => first_of(self.year(period), 1) - 6,
        }
    }

    /// A period that begins before `low`, as late as is certain.
    fn period_before(&self, low: i64) -> i64 {
        let day = low.div_euclid(DAY_MINUTES);
        let date = Day::from_number(day);
        let interval = self.rule.interval;
        let period = match self.rule.frequency {
            Frequency::Minutely | Frequency::Hourly => {
                (low - self.day * DAY_MINUTES - self.minute).div_euclid(self.stride())
            }
            Frequency::Daily => (day - self.day).div_euclid(interval),
            Frequency::Weekly => (day - self.day).div_euclid(7 * interval),
            Frequency::Monthly => (i64::from(date.year - self.date.year) * 12
                + i64::from(date.month)
                - i64::from(self.date.month))
            .div_euclid(interval),
            Frequency::Yearly => i64::from(date.year - self.date.year).div_euclid(interval),
        };
        (period - 1).max(0)
    }

    /// Every start in one period, in order, whether or not it is wanted.
    fn period(&self, period: i64) -> Vec<i64> {
        let mut starts = Vec::new();
        if matches!(self.rule.frequency, Frequency::Minutely | Frequency::Hourly) {
            self.within_a_day(period, &mut starts);
        } else {
            for day in self.days(period) {
                self.times(day, &mut starts);
            }
        }
        if self.rule.positions.is_empty() {
            return starts;
        }
        let count = i64::try_from(starts.len()).unwrap_or(0);
        let mut chosen: Vec<i64> = self
            .rule
            .positions
            .iter()
            .map(|position| {
                if *position > 0 {
                    position - 1
                } else {
                    count + position
                }
            })
            .filter_map(|at| starts.get(usize::try_from(at).ok()?).copied())
            .collect();
        chosen.sort_unstable();
        chosen.dedup();
        chosen
    }

    fn within_a_day(&self, period: i64, starts: &mut Vec<i64>) {
        let rule = self.rule;
        let at = self.day * DAY_MINUTES + self.minute + period * self.stride();
        let (day, minute) = (at.div_euclid(DAY_MINUTES), at.rem_euclid(DAY_MINUTES));
        if !self.allowed(day) || !(rule.hours.is_empty() || rule.hours.contains(&(minute / 60))) {
            return;
        }
        if rule.minutes.is_empty() || rule.frequency == Frequency::Minutely {
            if rule.minutes.is_empty() || rule.minutes.contains(&(minute % 60)) {
                starts.push(at);
            }
            return;
        }
        starts.extend(rule.minutes.iter().map(|chosen| at - minute % 60 + chosen));
    }

    /// The times of day the rule names, on one day.
    fn times(&self, day: i64, starts: &mut Vec<i64>) {
        let midnight = day * DAY_MINUTES;
        if self.rule.hours.is_empty() && self.rule.minutes.is_empty() {
            starts.push(midnight + self.minute);
            return;
        }
        let own_hour = [self.minute / 60];
        let own_minute = [self.minute % 60];
        for hour in or_own(&self.rule.hours, &own_hour) {
            for minute in or_own(&self.rule.minutes, &own_minute) {
                starts.push(midnight + hour * 60 + minute);
            }
        }
    }

    /// Whether the parts of the rule that narrow a day down let this one by.
    fn allowed(&self, day: i64) -> bool {
        let rule = self.rule;
        let date = Day::from_number(day);
        let from_end = |at: i64, length: i64| at - length - 1;
        (rule.months.is_empty() || rule.months.contains(&i64::from(date.month)))
            && (rule.month_days.is_empty() || {
                let at = i64::from(date.day);
                let length = i64::from(date.month_length());
                rule.month_days.contains(&at) || rule.month_days.contains(&from_end(at, length))
            })
            && (rule.year_days.is_empty() || {
                let at = day - first_of(date.year, 1) + 1;
                rule.year_days.contains(&at)
                    || rule
                        .year_days
                        .contains(&from_end(at, year_length(date.year)))
            })
            && self.on_a_named_weekday(day)
    }

    fn on_a_named_weekday(&self, day: i64) -> bool {
        self.rule.weekdays.is_empty()
            || self
                .rule
                .weekdays
                .iter()
                .any(|named| named.weekday == weekday(day))
    }

    /// The days of one period, in order.
    fn days(&self, period: i64) -> Vec<i64> {
        let mut days = match self.rule.frequency {
            Frequency::Weekly => self.days_of_week(period),
            Frequency::Monthly => {
                let (year, month) = self.month(period);
                if self.rule.months.is_empty() || self.rule.months.contains(&i64::from(month)) {
                    self.days_of_month(year, month)
                } else {
                    Vec::new()
                }
            }
            Frequency::Yearly => self.days_of_year(self.year(period)),
            Frequency::Daily | Frequency::Hourly | Frequency::Minutely => {
                let day = self.first_day(period);
                if self.allowed(day) {
                    vec![day]
                } else {
                    Vec::new()
                }
            }
        };
        days.sort_unstable();
        days.dedup();
        days
    }

    fn days_of_week(&self, period: i64) -> Vec<i64> {
        let first = self.first_day(period);
        let mut named = self.rule.weekday_set();
        if named.is_empty() {
            named.push(weekday(self.day));
        }
        named
            .into_iter()
            .map(|day| first + i64::from((day + 7 - self.rule.week_start) % 7))
            .filter(|day| {
                self.rule.months.is_empty()
                    || self
                        .rule
                        .months
                        .contains(&i64::from(Day::from_number(*day).month))
            })
            .collect()
    }

    fn days_of_month(&self, year: i32, month: u8) -> Vec<i64> {
        let first = first_of(year, month);
        let length = i64::from(month_length(year, month));
        if !self.rule.month_days.is_empty() {
            return self
                .rule
                .month_days
                .iter()
                .map(|day| if *day > 0 { *day } else { length + day + 1 })
                .filter(|day| (1..=length).contains(day))
                .map(|day| first + day - 1)
                .filter(|day| self.on_a_named_weekday(*day))
                .collect();
        }
        if !self.rule.weekdays.is_empty() {
            return self.named_weekdays(first, length);
        }
        let own = i64::from(self.date.day);
        // The 31st does not happen in June. A month without the day has no
        // showing, which is what every calendar does with one.
        if own <= length {
            vec![first + own - 1]
        } else {
            Vec::new()
        }
    }

    /// The named weekdays in a stretch of days, which is a month or a year.
    fn named_weekdays(&self, first: i64, length: i64) -> Vec<i64> {
        let mut days = Vec::new();
        for named in &self.rule.weekdays {
            let earliest = first + i64::from((named.weekday + 7 - weekday(first)) % 7);
            let count = (first + length - earliest + 6).div_euclid(7);
            if named.which == 0 {
                days.extend((0..count).map(|week| earliest + week * 7));
                continue;
            }
            let week = if named.which > 0 {
                named.which - 1
            } else {
                count + named.which
            };
            if (0..count).contains(&week) {
                days.push(earliest + week * 7);
            }
        }
        days
    }

    fn days_of_year(&self, year: i32) -> Vec<i64> {
        let rule = self.rule;
        let first = first_of(year, 1);
        let length = year_length(year);
        if !rule.year_days.is_empty() {
            return rule
                .year_days
                .iter()
                .map(|day| if *day > 0 { *day } else { length + day + 1 })
                .filter(|day| (1..=length).contains(day))
                .map(|day| first + day - 1)
                .filter(|day| self.allowed(*day))
                .collect();
        }
        if !rule.weeks.is_empty() {
            return self.days_of_weeks(year);
        }
        if rule.months.is_empty() {
            if rule.month_days.is_empty() && !rule.weekdays.is_empty() {
                return self.named_weekdays(first, length);
            }
            if rule.month_days.is_empty() {
                return if self.date.day <= month_length(year, self.date.month) {
                    vec![first_of(year, self.date.month) + i64::from(self.date.day) - 1]
                } else {
                    Vec::new()
                };
            }
            return (1..=12)
                .flat_map(|month| self.days_of_month(year, month))
                .collect();
        }
        rule.months
            .iter()
            .filter_map(|month| u8::try_from(*month).ok())
            .flat_map(|month| self.days_of_month(year, month))
            .collect()
    }

    /// The days of the numbered weeks of a year. Week 1 is the first with four
    /// days or more in the year, whichever day the rule begins its weeks on.
    fn days_of_weeks(&self, year: i32) -> Vec<i64> {
        let rule = self.rule;
        let first_week = |year| week_start(first_of(year, 1) + 3, rule.week_start);
        let one = first_week(year);
        // 9999 has no next year to measure against, and no events either.
        let count = if year < 9999 {
            (first_week(year + 1) - one) / 7
        } else {
            52
        };
        rule.weeks
            .iter()
            .map(|week| if *week > 0 { week - 1 } else { count + week })
            .filter(|week| (0..count).contains(week))
            .flat_map(|week| (0..7).map(move |day| one + week * 7 + day))
            .filter(|day| {
                if rule.weekdays.is_empty() {
                    weekday(*day) == weekday(self.day)
                } else {
                    self.on_a_named_weekday(*day)
                }
            })
            .filter(|day| {
                rule.months.is_empty()
                    || rule
                        .months
                        .contains(&i64::from(Day::from_number(*day).month))
            })
            .collect()
    }
}

fn first_of(year: i32, month: u8) -> i64 {
    Day {
        year,
        month,
        day: 1,
    }
    .number()
}

fn or_own<'a>(named: &'a [i64], own: &'a [i64]) -> &'a [i64] {
    if named.is_empty() {
        own
    } else {
        named
    }
}
