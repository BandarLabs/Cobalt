//! What is on and who is coming, from a calendar or from a sent list.

use crate::time::{self, Local, Parts};
use kobo_ics::{Day, Event, Moment};
use kobo_json::Value;
use kobo_sdk::clock::{Snapshot, TimeFormat};

/// How far ahead a calendar is written out. A reader that loses its network
/// goes on knowing about this many days.
pub const DAYS_AHEAD: i64 = 90;
/// The most notes kept from a calendar.
const MOST: usize = 400;
const LONGEST_TITLE: usize = 160;
/// How long a note with no end stays up after its time.
const LINGERS: i64 = 60;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Note {
    pub title: String,
    pub start: Moment,
    /// When it is over, or the last day for a note that lasts all day.
    /// Nothing for a time with no end, such as "14:00 Sarah is coming".
    pub end: Option<Moment>,
    pub all_day: bool,
}

impl Note {
    fn begun(&self, now: Moment) -> bool {
        if self.all_day {
            self.start.day <= now.day
        } else {
            self.start <= now
        }
    }

    fn over(&self, now: Moment) -> bool {
        match self.end {
            Some(end) if self.all_day => now.day > end.day,
            None if self.all_day => now.day > self.start.day,
            Some(end) => now >= end,
            None => now >= time::later(self.start, LINGERS),
        }
    }
}

/// A note as the board shows it: when, and then what.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Shown {
    pub when: String,
    pub what: String,
}

/// How the board words and picks its notes.
#[derive(Clone, Copy, Debug)]
pub struct Manner {
    pub parts: Parts,
    pub clock: TimeFormat,
    /// Whether the evening also says what comes first tomorrow.
    pub tomorrow: bool,
}

/// The notes for the board, at most `most` of them, soonest first.
///
/// `board_day` is the day the board names. Before the morning begins that is
/// still yesterday, and then only what is going on at this moment is shown:
/// "Today" under the name of yesterday would be wrong either way it is read.
pub fn on_board(
    notes: &[Note],
    now: Moment,
    board_day: Day,
    manner: Manner,
    most: usize,
) -> Vec<Shown> {
    let small_hours = now.day != board_day;
    let mut today: Vec<&Note> = notes
        .iter()
        .filter(|note| !note.over(now))
        .filter(|note| {
            if small_hours {
                !note.all_day && note.end.is_some() && note.begun(now)
            } else {
                note.start.day <= now.day
            }
        })
        .collect();
    // What has a time comes before what lasts all day, because a time is what
    // somebody waiting wants to know.
    today.sort_by_key(|note| (note.all_day, !note.begun(now), note.start));
    let mut shown: Vec<Shown> = Vec::new();
    let mut add = |note: &Note, when: String| {
        let line = Shown {
            when,
            what: note.title.clone(),
        };
        if shown.len() < most && !shown.contains(&line) {
            shown.push(line);
        }
    };
    for note in today {
        add(note, when(note, now, manner));
    }
    let evening = now.minute >= manner.parts.evening;
    if manner.tomorrow && evening && !small_hours {
        let next = now.day.add(1);
        let first = notes
            .iter()
            .filter(|note| note.start.day == next)
            .min_by_key(|note| (note.all_day, note.start));
        if let Some(note) = first {
            add(note, when_tomorrow(note, manner));
        }
    }
    shown
}

fn when(note: &Note, now: Moment, manner: Manner) -> String {
    if note.all_day {
        return match note.end {
            Some(end) if end.day > now.day => format!("Until {}", day_near(end.day, now.day)),
            _ => "Today".to_owned(),
        };
    }
    match note.end {
        Some(end) if note.begun(now) => {
            if end.day == now.day {
                let time = time::time(end.minute, manner.clock);
                // The board's 12 hour clock has no AM or PM, so a time half a
                // day off needs its part of the day to be told from the one
                // that comes first.
                let twice =
                    manner.clock == TimeFormat::Hours12 && end.minute - now.minute >= 12 * 60;
                if twice {
                    let part = manner.parts.at(end.minute).today().to_lowercase();
                    format!("Now, until {time} {part}")
                } else {
                    format!("Now, until {time}")
                }
            } else if end.day == now.day.add(1) && end.minute == 0 {
                "Now, until midnight".to_owned()
            } else if end.day == now.day.add(1) {
                format!(
                    "Now, until {} tomorrow {}",
                    time::time(end.minute, manner.clock),
                    manner.parts.at(end.minute).word()
                )
            } else {
                format!("Now, until {}", day_near(end.day, now.day))
            }
        }
        _ => format!(
            "{} at {}",
            manner.parts.at(note.start.minute).today(),
            time::time(note.start.minute, manner.clock)
        ),
    }
}

fn when_tomorrow(note: &Note, manner: Manner) -> String {
    if note.all_day {
        "Tomorrow".to_owned()
    } else {
        format!(
            "Tomorrow {} at {}",
            manner.parts.at(note.start.minute).word(),
            time::time(note.start.minute, manner.clock)
        )
    }
}

/// A day by its name while that can only mean one day, and by its date after.
fn day_near(day: Day, today: Day) -> String {
    if (1..7).any(|ahead| today.add(ahead) == day) {
        time::weekday(day).to_owned()
    } else {
        dated(day, today)
    }
}

/// A day by its date, with the year once the same date comes round before it.
pub fn dated(day: Day, today: Day) -> String {
    /// Far enough off to be taken for the one this year.
    const FAR: i64 = 330;
    let date = format!("{} {}", day.day, time::month(day));
    if day > today.add(FAR) {
        format!("{date} {}", day.year)
    } else {
        date
    }
}

/// The days a line in a sent list stands for.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Days {
    Between(Day, Day),
    /// One bit for each day of the week, Monday first.
    Every(u8),
}

/// One line of a sent list.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Entry {
    days: Days,
    start: Option<u16>,
    end: Option<u16>,
    title: String,
}

impl Entry {
    fn note(&self, first: Day, last: Day) -> Note {
        match self.start {
            None => Note {
                title: self.title.clone(),
                start: Moment {
                    day: first,
                    minute: 0,
                },
                end: Some(Moment {
                    day: last,
                    minute: 24 * 60 - 1,
                }),
                all_day: true,
            },
            Some(minute) => Note {
                title: self.title.clone(),
                start: Moment { day: first, minute },
                end: self.end.map(|end| Moment {
                    // "22:00-07:00" ends on the morning after.
                    day: if end <= minute { first.add(1) } else { first },
                    minute: end,
                }),
                all_day: false,
            },
        }
    }

    /// The notes this line makes between two days, both included.
    fn notes(&self, from: Day, to: Day, into: &mut Vec<Note>) {
        match self.days {
            Days::Between(first, last) if self.start.is_none() => {
                if first <= to && last >= from {
                    into.push(self.note(first, last));
                }
            }
            Days::Between(first, last) => {
                let mut day = first.max(from);
                while day <= last.min(to) {
                    into.push(self.note(day, day));
                    day = day.add(1);
                }
            }
            Days::Every(weekdays) => {
                let mut day = from;
                while day <= to {
                    if weekdays & (1 << day.weekday()) != 0 {
                        into.push(self.note(day, day));
                    }
                    day = day.add(1);
                }
            }
        }
    }
}

/// Every note the lines make between two days, both included.
pub fn from_entries(entries: &[Entry], from: Day, to: Day) -> Vec<Note> {
    let mut notes = Vec::new();
    for entry in entries {
        entry.notes(from, to, &mut notes);
    }
    notes
}

/// A line of a sent list that could not be used, and why.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Unread {
    pub line: usize,
    pub why: &'static str,
}

/// Reads a sent list, one note on each line.
pub fn read_list(text: &str) -> (Vec<Entry>, Vec<Unread>) {
    let mut entries = Vec::new();
    let mut unread = Vec::new();
    for (at, line) in text.lines().enumerate() {
        let line = line.trim().trim_start_matches(['\u{feff}', '*', '•']);
        let line = line.strip_prefix("- ").unwrap_or(line).trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        match read_line(line) {
            Ok(entry) => entries.push(entry),
            Err(why) => unread.push(Unread { line: at + 1, why }),
        }
    }
    entries.truncate(MOST);
    (entries, unread)
}

const NO_DAY: &str = "has no date";
const NO_YEAR: &str = "has no year in its date";
const NO_WORDS: &str = "has a date but no words";
const BACKWARDS: &str = "ends before it begins";

fn read_line(line: &str) -> Result<Entry, &'static str> {
    let (days, rest) = read_days(line)?;
    let (start, rest) = match take_time(rest) {
        Some((minute, rest)) => (Some(minute), rest),
        None => (None, rest),
    };
    let (end, rest) = match (start, past_joiner(rest).and_then(take_time)) {
        (Some(_), Some((minute, rest))) => (Some(minute), rest),
        _ => (None, rest),
    };
    let title = tidy(rest.trim_start_matches([' ', '\t', ',', ':', '-', '–', '—']));
    if title.is_empty() {
        return Err(NO_WORDS);
    }
    Ok(Entry {
        days,
        start,
        end,
        title,
    })
}

fn read_days(line: &str) -> Result<(Days, &str), &'static str> {
    if let Some(rest) = after_word(line, "every") {
        return read_weekdays(rest).ok_or(NO_DAY);
    }
    let (first, rest) = take_date(line)?;
    if let Some((last, rest)) = past_joiner(rest).and_then(|rest| take_date(rest).ok()) {
        return if last < first {
            Err(BACKWARDS)
        } else {
            Ok((Days::Between(first, last), rest))
        };
    }
    Ok((Days::Between(first, first), rest))
}

/// The days after "every": "day", "weekday", or names joined by commas or
/// "and".
fn read_weekdays(line: &str) -> Option<(Days, &str)> {
    if let Some(rest) = after_word(line, "day") {
        return Some((Days::Every(0b111_1111), rest));
    }
    if let Some(rest) = after_word(line, "weekday") {
        return Some((Days::Every(0b001_1111), rest));
    }
    let (word, mut rest) = split_word(line);
    let mut days = 1 << time::weekday_named(word)?;
    let mut more = word.ends_with(',');
    loop {
        let joined = after_word(rest, "and");
        let (word, after) = split_word(joined.unwrap_or(rest));
        // Without a comma or an "and" the next word is the note itself, even
        // when it is a name such as Sunday or May.
        let Some(day) = time::weekday_named(word).filter(|_| more || joined.is_some()) else {
            break;
        };
        days |= 1 << day;
        more = word.ends_with(',');
        rest = after;
    }
    Some((Days::Every(days), rest))
}

/// `2026-12-27`, `27 December 2026` or `Sunday 27 December 2026`.
fn take_date(text: &str) -> Result<(Day, &str), &'static str> {
    let text = text.trim_start();
    let (word, rest) = split_word(text);
    if let Some(day) = time::read_day(word.trim_end_matches([':', ','])) {
        return Ok((day, rest));
    }
    let (word, rest) = if time::weekday_named(word).is_some() {
        split_word(rest)
    } else {
        (word, rest)
    };
    let number = word.trim_end_matches(|letter: char| letter.is_ascii_alphabetic());
    let number: u8 = number.parse().map_err(|_| NO_DAY)?;
    let (word, rest) = split_word(rest);
    let month = time::month_named(word).ok_or(NO_DAY)?;
    let (word, rest) = split_word(rest);
    let year: i32 = word
        .trim_end_matches([':', ','])
        .parse()
        .ok()
        .filter(|year| (1970..=9999).contains(year))
        .ok_or(NO_YEAR)?;
    time::day(year, month, number)
        .map(|day| (day, rest))
        .ok_or(NO_DAY)
}

/// `14:00`, `2pm` or `2:30 pm` at the start of `text`.
///
/// A bare number is not a time, so that "3 boys are coming" stays whole.
fn take_time(text: &str) -> Option<(u16, &str)> {
    let text = text.trim_start_matches([' ', '\t', ',']);
    let digits = |text: &str| text.bytes().take_while(u8::is_ascii_digit).count().min(3);
    let count = digits(text);
    if !(1..=2).contains(&count) {
        return None;
    }
    let hour: u16 = text[..count].parse().ok()?;
    let mut rest = &text[count..];
    let mut minute = None;
    if let Some(after) = rest.strip_prefix(':') {
        if digits(after) != 2 {
            return None;
        }
        minute = Some(after[..2].parse::<u16>().ok()?);
        rest = &after[2..];
    }
    let (word, after) = split_word(rest.trim_start());
    // The half may have the end of a range written straight on to it.
    let (half, joined) = match word.find(['-', '–']) {
        Some(at) => (&word[..at], true),
        None => (word, false),
    };
    let half = half.trim_end_matches([',', ':']).to_ascii_lowercase();
    let hour = match half.as_str() {
        "am" | "a.m." if (1..=12).contains(&hour) => hour % 12,
        "pm" | "p.m." if (1..=12).contains(&hour) => hour % 12 + 12,
        _ => return Some((time::minutes(hour, minute?)?, rest)),
    };
    if joined {
        let word = rest.trim_start();
        rest = &word[word.find(['-', '–']).unwrap_or(0)..];
    } else {
        rest = after;
    }
    Some((time::minutes(hour, minute.unwrap_or(0))?, rest))
}

/// What follows a dash or "to", for the second half of a range.
fn past_joiner(text: &str) -> Option<&str> {
    let text = text.trim_start();
    text.strip_prefix(['-', '–', '—'])
        .or_else(|| after_word(text, "to"))
        .or_else(|| after_word(text, "until"))
}

fn after_word<'a>(text: &'a str, word: &str) -> Option<&'a str> {
    let (first, rest) = split_word(text.trim_start());
    first.eq_ignore_ascii_case(word).then_some(rest)
}

fn split_word(text: &str) -> (&str, &str) {
    let text = text.trim_start();
    let end = text.find(char::is_whitespace).unwrap_or(text.len());
    text.split_at(end)
}

/// Words on one line, without control characters and not endless.
fn tidy(text: &str) -> String {
    let words = text
        .split(|letter: char| letter.is_whitespace() || letter.is_control())
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    words.chars().take(LONGEST_TITLE).collect()
}

/// Writes a calendar out as notes, from yesterday to [`DAYS_AHEAD`].
///
/// The days are read in stretches that share one offset from UTC, so an
/// event in April is right on a calendar read in March.
pub fn from_calendar(text: &str, local: Local, now: Snapshot) -> Result<Vec<Note>, String> {
    let today = local.moment(now).day;
    let mut notes: Vec<Note> = Vec::new();
    let mut from = -1;
    while from <= DAYS_AHEAD {
        let offset = local.offset_ahead(now, from);
        let mut to = from;
        while to < DAYS_AHEAD && local.offset_ahead(now, to + 1) == offset {
            to += 1;
        }
        let first = today.add(from);
        for event in kobo_ics::events(text, first, today.add(to), offset)? {
            // An event that runs across the change is in both stretches. The
            // first one has the right start for it.
            let running = event.start.day < first;
            if let Some(note) = from_event(&event) {
                if !(running && from > -1) {
                    notes.push(note);
                }
            }
        }
        from = to + 1;
    }
    notes.sort_by_key(|note| note.start);
    notes.truncate(MOST);
    Ok(notes)
}

fn from_event(event: &Event) -> Option<Note> {
    let title = tidy(&event.title);
    if title.is_empty() {
        return None;
    }
    Some(Note {
        title,
        start: event.start,
        end: (event.all_day || event.end > event.start).then_some(event.end),
        all_day: event.all_day,
    })
}

/// Notes as they are kept between openings.
pub fn encode(notes: &[Note]) -> String {
    let moment = |moment: Moment| {
        vec![
            Value::from(time::written(moment.day)),
            Value::from(u32::from(moment.minute)),
        ]
    };
    let rows: Vec<Value> = notes
        .iter()
        .map(|note| {
            let mut row = vec![Value::from(note.title.as_str()), Value::from(note.all_day)];
            row.extend(moment(note.start));
            row.extend(note.end.into_iter().flat_map(moment));
            Value::from(row)
        })
        .collect();
    Value::from(rows).to_json()
}

/// Reads kept notes back. A damaged row is left out rather than shown wrong.
pub fn decode(text: &str) -> Vec<Note> {
    let Ok(rows) = kobo_json::parse(text) else {
        return Vec::new();
    };
    let moment = |day: Option<&Value>, minute: Option<&Value>| {
        Some(Moment {
            day: time::read_day(day?.as_str()?)?,
            minute: u16::try_from(minute?.as_i64()?)
                .ok()
                .filter(|minute| *minute < 24 * 60)?,
        })
    };
    rows.as_array()
        .unwrap_or_default()
        .iter()
        .filter_map(|row| {
            Some(Note {
                title: tidy(row.index(0)?.as_str()?),
                all_day: row.index(1)?.as_bool()?,
                start: moment(row.index(2), row.index(3))?,
                end: moment(row.index(4), row.index(5)),
            })
        })
        .take(MOST)
        .collect()
}
