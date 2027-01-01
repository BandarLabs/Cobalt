pub const MAX_HABIT_NAME_CHARS: usize = 48;

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Schedule {
    Daily,
    Weekdays,
    Every(u8),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Habit {
    pub name: String,
    pub schedule: Schedule,
    pub archived: bool,
    pub done: Vec<u32>,
    pub skipped: Vec<u32>,
}

impl Habit {
    pub fn new(name: String) -> Self {
        Self {
            name,
            schedule: Schedule::Daily,
            archived: false,
            done: Vec::new(),
            skipped: Vec::new(),
        }
    }
    pub fn due(&self, day: u32) -> bool {
        match self.schedule {
            Schedule::Daily => true,
            Schedule::Weekdays => weekday(day) < 5,
            Schedule::Every(n) => day % u32::from(n.max(1)) == 0,
        }
    }
    pub fn toggle_complete(&mut self, day: u32) -> bool {
        // A day that is down as done can always be taken back, although the
        // schedule may have changed since and no longer asks for it.
        if let Ok(index) = self.done.binary_search(&day) {
            self.done.remove(index);
            remove_day(&mut self.skipped, day);
            return true;
        }
        if !self.due(day) {
            return false;
        }
        remove_day(&mut self.skipped, day);
        insert_day(&mut self.done, day);
        true
    }
    pub fn skip(&mut self, day: u32) -> bool {
        if !self.due(day) || self.skipped.binary_search(&day).is_ok() {
            return false;
        }
        remove_day(&mut self.done, day);
        insert_day(&mut self.skipped, day);
        true
    }
    /// Takes back a skip, leaving the day simply not done. Completing is a
    /// separate tap, so a mistaken skip costs one tap to undo, never a
    /// completion the person did not mean.
    pub fn unskip(&mut self, day: u32) -> bool {
        if let Ok(index) = self.skipped.binary_search(&day) {
            self.skipped.remove(index);
            return true;
        }
        false
    }
    pub fn current_streak(&self, today: u32) -> u32 {
        let mut day = today;
        let mut count = 0;
        loop {
            if self.due(day) {
                if has_day(&self.done, day) {
                    count += 1;
                } else if !has_day(&self.skipped, day) && day != today {
                    break;
                }
            }
            if day == 0 {
                break;
            }
            day -= 1;
        }
        count
    }
    pub fn best_streak(&self, through: u32) -> u32 {
        let mut best = 0;
        let mut run = 0;
        for day in 0..=through {
            if !self.due(day) {
                continue;
            }
            if has_day(&self.done, day) {
                run += 1;
                best = best.max(run);
            } else if !has_day(&self.skipped, day) {
                run = 0;
            }
        }
        best
    }
    pub fn schedule_label(&self) -> String {
        match self.schedule {
            Schedule::Daily => "daily".into(),
            Schedule::Weekdays => "weekdays".into(),
            Schedule::Every(days) => format!("every {days} days"),
        }
    }
}

/// A day of the calendar, from the count of days since 1970.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Date {
    pub year: u32,
    /// From one.
    pub month: u32,
    /// From one.
    pub day: u32,
}

const WEEKDAYS: [&str; 7] = [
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

impl Date {
    /// The usual reckoning in years that begin in March, so that a leap day
    /// is the last day of one.
    pub const fn of(day: u32) -> Self {
        let shifted = day + 719_468;
        let era = shifted / 146_097;
        let of_era = shifted % 146_097;
        let year = (of_era - of_era / 1460 + of_era / 36_524 - of_era / 146_096) / 365;
        let of_year = of_era - (365 * year + year / 4 - year / 100);
        let march = (5 * of_year + 2) / 153;
        let month = if march < 10 { march + 3 } else { march - 9 };
        Self {
            year: year + era * 400 + if month <= 2 { 1 } else { 0 },
            month,
            day: of_year - (153 * march + 2) / 5 + 1,
        }
    }
    pub fn month_name(self) -> &'static str {
        MONTHS[self.month as usize - 1]
    }
}

/// Monday is nought. Unix day zero was a Thursday.
pub const fn weekday(day: u32) -> usize {
    ((day + 3) % 7) as usize
}

pub fn weekday_name(day: u32) -> &'static str {
    WEEKDAYS[weekday(day)]
}

/// The first day of the month that `day` is in, and how many it has.
pub fn month_of(day: u32) -> (u32, u32) {
    let first = day.saturating_sub(Date::of(day).day - 1);
    let mut last = first + 27;
    while Date::of(last + 1).day != 1 {
        last += 1;
    }
    (first, last - first + 1)
}

/// How many of the active habits were due on `day`, and how many were done.
pub fn day_summary(habits: &[Habit], day: u32) -> (usize, usize) {
    let due = habits.iter().filter(|h| !h.archived && h.due(day));
    (
        due.clone().count(),
        due.filter(|h| has_day(&h.done, day)).count(),
    )
}

/// The last seven days across the active habits: due days, how many of
/// them were completed, and how many were skipped. Today counts.
///
/// A habit's days are counted from the first day it was marked, done or
/// skipped, or from today if it has not been marked yet. The record keeps
/// no day a habit was added, and counting the whole week for each one made
/// three habits added this morning a week of twenty-one due days, twenty of
/// them missed before the habits existed.
pub fn week_summary(habits: &[Habit], today: u32) -> (u32, u32, u32) {
    let mut due = 0;
    let mut done = 0;
    let mut skipped = 0;
    for habit in habits.iter().filter(|habit| !habit.archived) {
        let first = habit
            .done
            .first()
            .into_iter()
            .chain(habit.skipped.first())
            .min()
            .copied()
            .unwrap_or(today)
            .min(today);
        for day in today.saturating_sub(6).max(first)..=today {
            if habit.due(day) {
                due += 1;
                if has_day(&habit.done, day) {
                    done += 1;
                } else if has_day(&habit.skipped, day) {
                    skipped += 1;
                }
            }
        }
    }
    (due, done, skipped)
}

pub fn canonical_name(name: &str) -> Option<String> {
    (!name.trim().is_empty() && name == name.trim() && name.chars().count() <= MAX_HABIT_NAME_CHARS)
        .then(|| name.to_owned())
}

fn has_day(days: &[u32], day: u32) -> bool {
    days.binary_search(&day).is_ok()
}

fn insert_day(days: &mut Vec<u32>, day: u32) {
    if let Err(index) = days.binary_search(&day) {
        days.insert(index, day);
    }
}

fn remove_day(days: &mut Vec<u32>, day: u32) {
    if let Ok(index) = days.binary_search(&day) {
        days.remove(index);
    }
}

pub fn encode(habits: &[Habit]) -> Vec<u8> {
    use std::fmt::Write as _;

    let mut encoded = String::new();
    for habit in habits {
        let schedule = match habit.schedule {
            Schedule::Daily => "d".to_owned(),
            Schedule::Weekdays => "w".to_owned(),
            Schedule::Every(n) => format!("e{n}"),
        };
        writeln!(
            encoded,
            "{}\t{}\t{}\t{}\t{}",
            u8::from(habit.archived),
            schedule,
            habit.name.replace(['\t', '\n'], " "),
            days(&habit.done),
            days(&habit.skipped)
        )
        .expect("writing to a string cannot fail");
    }
    encoded.into_bytes()
}
fn days(days: &[u32]) -> String {
    days.iter()
        .map(u32::to_string)
        .collect::<Vec<_>>()
        .join(",")
}
fn decode_days(text: &str) -> Vec<u32> {
    let mut days: Vec<_> = text
        .split(',')
        .filter_map(|value| value.parse().ok())
        .collect();
    days.sort_unstable();
    days.dedup();
    days
}
pub fn decode_with_blank_names(bytes: &[u8]) -> (Vec<Habit>, usize) {
    let mut blank_names = 0;
    let habits = std::str::from_utf8(bytes)
        .unwrap_or("")
        .lines()
        .filter_map(|line| {
            // A fixed-size array rather than a length check and indexing, so a
            // short line is rejected by the conversion instead of by a rule a
            // later reader has to notice before adding a field.
            let fields: [&str; 5] = line.split('\t').collect::<Vec<_>>().try_into().ok()?;
            if fields[2].trim().is_empty() {
                blank_names += 1;
                return None;
            }
            let archived = match fields[0] {
                "0" => false,
                "1" => true,
                _ => return None,
            };
            let schedule = match fields[1] {
                "d" => Schedule::Daily,
                "w" => Schedule::Weekdays,
                value => Schedule::Every(
                    value
                        .strip_prefix('e')?
                        .parse::<u8>()
                        .ok()
                        .filter(|days| *days > 0)?,
                ),
            };
            let done = decode_days(fields[3]);
            let mut skipped = decode_days(fields[4]);
            skipped.retain(|day| done.binary_search(day).is_err());
            Some(Habit {
                name: fields[2].to_owned(),
                schedule,
                archived,
                done,
                skipped,
            })
        })
        .collect();
    (habits, blank_names)
}

/// Adds habits from a backup. A habit with the same name keeps the schedule
/// already on the reader and gains any days the backup recorded.
pub fn merge(existing: &mut Vec<Habit>, incoming: Vec<Habit>) {
    for habit in incoming {
        if let Some(found) = existing.iter_mut().find(|item| item.name == habit.name) {
            for day in habit.done {
                remove_day(&mut found.skipped, day);
                insert_day(&mut found.done, day);
            }
            for day in habit.skipped {
                if found.done.binary_search(&day).is_err() {
                    insert_day(&mut found.skipped, day);
                }
            }
        } else {
            existing.push(habit);
        }
    }
}

#[cfg(test)]
pub fn decode(bytes: &[u8]) -> Vec<Habit> {
    decode_with_blank_names(bytes).0
}
