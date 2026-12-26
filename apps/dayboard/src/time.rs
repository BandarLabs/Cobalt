//! Days, parts of the day and the words for them.

use kobo_ics::{Day, Moment};
use kobo_sdk::clock::Snapshot;
use kobo_sdk::permissions::zones;

pub const NOON: u16 = 12 * 60;
const DAY: i64 = 24 * 60;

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

pub fn weekday(day: Day) -> &'static str {
    WEEKDAYS[usize::from(day.weekday()) % 7]
}

pub fn month(day: Day) -> &'static str {
    MONTHS[usize::from(day.month.clamp(1, 12)) - 1]
}

/// The month a word names, in full or by its first three letters.
pub fn month_named(word: &str) -> Option<u8> {
    named(word, &MONTHS).map(|at| at + 1)
}

/// The day of the week a word names, with 0 for Monday. "Tuesdays" counts.
pub fn weekday_named(word: &str) -> Option<u8> {
    let word = word.trim_end_matches(['.', ',']).to_ascii_lowercase();
    let singular = word.strip_suffix('s').filter(|word| word.ends_with("day"));
    named(singular.unwrap_or(&word), &WEEKDAYS)
}

fn named(word: &str, names: &[&str]) -> Option<u8> {
    let word = word.trim_end_matches(['.', ',']).to_ascii_lowercase();
    names
        .iter()
        .position(|name| {
            let name = name.to_ascii_lowercase();
            word == name || word == name[..3]
        })
        .and_then(|at| u8::try_from(at).ok())
}

/// A day that exists, or nothing.
pub fn day(year: i32, month: u8, day: u8) -> Option<Day> {
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let length = match month {
        2 if leap => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        1..=12 => 31,
        _ => return None,
    };
    ((1970..=9999).contains(&year) && (1..=length).contains(&day)).then_some(Day {
        year,
        month,
        day,
    })
}

/// `2026-12-27`, as files and saved state write a day.
pub fn written(day: Day) -> String {
    format!("{:04}-{:02}-{:02}", day.year, day.month, day.day)
}

pub fn read_day(text: &str) -> Option<Day> {
    let mut parts = text.split('-');
    let (year, month, number) = (parts.next()?, parts.next()?, parts.next()?);
    if parts.next().is_some() || year.len() != 4 {
        return None;
    }
    day(
        year.parse().ok()?,
        month.parse().ok()?,
        number.parse().ok()?,
    )
}

/// Minutes from midnight on the reader's clock, or nothing for a bad time.
pub fn minutes(hour: u16, minute: u16) -> Option<u16> {
    (hour < 24 && minute < 60).then_some(hour * 60 + minute)
}

/// The same moment this many minutes later.
pub fn later(from: Moment, by: i64) -> Moment {
    let total = i64::from(from.minute) + by;
    Moment {
        day: from.day.add(total.div_euclid(DAY)),
        minute: u16::try_from(total.rem_euclid(DAY)).unwrap_or(0),
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ClockFace {
    Off,
    #[default]
    Twelve,
    TwentyFour,
}

/// A time as the clock on the board shows it.
///
/// Twelve hour time carries no "am" or "pm": the part of the day is on the
/// board in words, and two more letters are two more things to work out.
pub fn time(minute: u16, face: ClockFace) -> String {
    let (hour, minute) = (minute / 60, minute % 60);
    if face == ClockFace::TwentyFour {
        format!("{hour:02}:{minute:02}")
    } else {
        format!("{}:{minute:02}", (hour + 11) % 12 + 1)
    }
}

/// A time that has to stand alone in the settings.
pub fn exact_time(minute: u16, face: ClockFace) -> String {
    if face == ClockFace::TwentyFour {
        time(minute, face)
    } else {
        let half = if minute < NOON { "am" } else { "pm" };
        format!("{} {half}", time(minute, face))
    }
}

/// When the morning, the evening and the night begin. The afternoon always
/// begins at noon.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Parts {
    pub morning: u16,
    pub evening: u16,
    pub night: u16,
}

impl Default for Parts {
    fn default() -> Self {
        Self {
            morning: 6 * 60,
            evening: 18 * 60,
            night: 22 * 60,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Part {
    Morning,
    Afternoon,
    Evening,
    Night,
}

impl Part {
    pub const fn word(self) -> &'static str {
        match self {
            Self::Morning => "morning",
            Self::Afternoon => "afternoon",
            Self::Evening => "evening",
            Self::Night => "night",
        }
    }

    /// How a time in this part of today is led into.
    pub const fn today(self) -> &'static str {
        match self {
            Self::Morning => "This morning",
            Self::Afternoon => "This afternoon",
            Self::Evening => "This evening",
            Self::Night => "Tonight",
        }
    }
}

impl Parts {
    /// The limits each beginning can be moved between, in half hours. They
    /// never meet, so no part of the day can be squeezed out.
    pub const MORNING: (u16, u16) = (4 * 60, 10 * 60);
    pub const EVENING: (u16, u16) = (16 * 60, 20 * 60);
    pub const NIGHT: (u16, u16) = (20 * 60 + 30, 23 * 60 + 30);

    pub fn at(self, minute: u16) -> Part {
        if minute < self.morning || minute >= self.night {
            Part::Night
        } else if minute < NOON {
            Part::Morning
        } else if minute < self.evening {
            Part::Afternoon
        } else {
            Part::Evening
        }
    }
}

/// When the clocks change where the reader lives.
///
/// Cobalt tells an app how far the reader's clock is from UTC once, when the
/// app opens. A board stays open for months, so without this it would be an
/// hour wrong from the last Sunday of March until somebody noticed.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ClocksChange {
    #[default]
    Never,
    Europe,
    NorthAmerica,
    Australia,
    NewZealand,
}

impl ClocksChange {
    pub const ALL: [Self; 5] = [
        Self::Never,
        Self::Europe,
        Self::NorthAmerica,
        Self::Australia,
        Self::NewZealand,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Never => "They do not change",
            Self::Europe => "Europe",
            Self::NorthAmerica => "United States and Canada",
            Self::Australia => "Southeast Australia",
            Self::NewZealand => "New Zealand",
        }
    }

    /// The offset from UTC at `unix_ms`, given what it was at `opened_ms`.
    pub fn offset(self, opened_ms: u64, opened_offset: i16, unix_ms: u64) -> i16 {
        let seconds = |millis: u64| i64::try_from(millis / 1000).unwrap_or(i64::MAX);
        // The offset at opening is either the standard one or the summer one.
        // Whichever makes the rule agree with the reader is the right reading.
        [opened_offset, opened_offset - 60]
            .into_iter()
            .find_map(|standard| {
                let rule = self.rule(standard)?;
                (zones::offset_at(&rule, seconds(opened_ms)) == Some(opened_offset))
                    .then(|| zones::offset_at(&rule, seconds(unix_ms)))
                    .flatten()
            })
            .unwrap_or(opened_offset)
    }

    /// The rule for a place whose winter time is `standard` minutes from UTC,
    /// in the form the zone table writes them.
    fn rule(self, standard: i16) -> Option<String> {
        // The hour of the change is the same everywhere in Europe by UTC, and
        // the same everywhere else by the local clock.
        let (begins, begin, ends, end) = match self {
            Self::Never => return None,
            Self::Europe => (
                "M3.5.0",
                i32::from(standard) + 60,
                "M10.5.0",
                i32::from(standard) + 120,
            ),
            Self::NorthAmerica => ("M3.2.0", 120, "M11.1.0", 120),
            Self::Australia => ("M10.1.0", 120, "M4.1.0", 180),
            Self::NewZealand => ("M9.5.0", 120, "M4.1.0", 180),
        };
        // These rules count west of Greenwich as positive.
        let west = -i32::from(standard);
        Some(format!(
            "STD{}DST,{begins}/{},{ends}/{}",
            hours(west),
            hours(begin),
            hours(end)
        ))
    }
}

fn hours(minutes: i32) -> String {
    let sign = if minutes < 0 { "-" } else { "" };
    let minutes = minutes.abs();
    if minutes % 60 == 0 {
        format!("{sign}{}", minutes / 60)
    } else {
        format!("{sign}{}:{:02}", minutes / 60, minutes % 60)
    }
}

/// Turns the system clock into the reader's own day and time.
#[derive(Clone, Copy, Debug)]
pub struct Local {
    pub opened_ms: u64,
    pub opened_offset: i16,
    pub change: ClocksChange,
}

impl Local {
    pub fn offset(self, unix_ms: u64) -> i16 {
        self.change
            .offset(self.opened_ms, self.opened_offset, unix_ms)
    }

    pub fn moment(self, now: Snapshot) -> Moment {
        Moment::from_millis(now.unix_millis, self.offset(now.unix_millis))
    }

    /// The offset in force in the middle of a day `ahead` days from `now`.
    pub fn offset_ahead(self, now: Snapshot, ahead: i64) -> i16 {
        const DAY_MS: i64 = 86_400_000;
        let shifted = i64::try_from(now.unix_millis)
            .unwrap_or(i64::MAX / 2)
            .saturating_add(ahead * DAY_MS);
        self.offset(u64::try_from(shifted).unwrap_or(0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOUR: u64 = 3_600_000;

    fn date(year: i32, month: u8, number: u8) -> Day {
        day(year, month, number).expect("a real day")
    }

    #[test]
    fn the_four_parts_of_the_day_meet_without_a_gap() {
        let parts = Parts::default();
        assert_eq!(parts.at(0), Part::Night);
        assert_eq!(parts.at(5 * 60 + 59), Part::Night);
        assert_eq!(parts.at(6 * 60), Part::Morning);
        assert_eq!(parts.at(NOON - 1), Part::Morning);
        assert_eq!(parts.at(NOON), Part::Afternoon);
        assert_eq!(parts.at(18 * 60), Part::Evening);
        assert_eq!(parts.at(22 * 60), Part::Night);
        assert_eq!(parts.at(24 * 60 - 1), Part::Night);
    }

    #[test]
    fn the_limits_never_let_two_parts_cross() {
        let latest_morning = Parts::MORNING.1;
        assert!(latest_morning < NOON);
        assert!(NOON < Parts::EVENING.0);
        assert!(Parts::EVENING.1 < Parts::NIGHT.0);
        assert!(Parts::NIGHT.1 < 24 * 60);
    }

    #[test]
    fn times_are_written_for_each_kind_of_clock() {
        assert_eq!(time(0, ClockFace::Twelve), "12:00");
        assert_eq!(time(14 * 60 + 5, ClockFace::Twelve), "2:05");
        assert_eq!(time(14 * 60 + 5, ClockFace::TwentyFour), "14:05");
        assert_eq!(exact_time(NOON, ClockFace::Twelve), "12:00 pm");
        assert_eq!(exact_time(30, ClockFace::Twelve), "12:30 am");
    }

    #[test]
    fn days_and_months_are_known_by_their_names() {
        assert_eq!(weekday(date(2026, 12, 25)), "Friday");
        assert_eq!(weekday_named("Tuesdays"), Some(1));
        assert_eq!(weekday_named("sun"), Some(6));
        assert_eq!(weekday_named("days"), None);
        assert_eq!(month_named("Dec"), Some(12));
        assert_eq!(month_named("december,"), Some(12));
        assert_eq!(month_named("de"), None);
        assert_eq!(read_day("2026-02-29"), None);
        assert_eq!(read_day("2028-02-29"), Some(date(2028, 2, 29)));
        assert_eq!(written(date(2026, 1, 5)), "2026-01-05");
    }

    #[test]
    fn a_board_opened_in_winter_moves_to_summer_time_in_europe() {
        // Opened on 1 December 2026 in Paris. The clocks change on 28 March
        // 2027 at 01:00 UTC.
        let opened = 1_796_083_200_000;
        let change = 1_806_195_600_000;
        let europe = ClocksChange::Europe;
        assert_eq!(europe.offset(opened, 60, change - HOUR), 60);
        assert_eq!(europe.offset(opened, 60, change), 120);
        assert_eq!(ClocksChange::Never.offset(opened, 60, change), 60);
        // London is an hour behind Paris and changes at the same moment.
        assert_eq!(europe.offset(opened, 0, change - 1), 0);
        assert_eq!(europe.offset(opened, 0, change), 60);
    }

    #[test]
    fn a_board_opened_in_summer_moves_back_in_new_york() {
        // Opened on 1 July 2026. The clocks change on 1 November at 06:00 UTC.
        let opened = 1_782_864_000_000;
        let change = 1_793_512_800_000;
        let america = ClocksChange::NorthAmerica;
        assert_eq!(america.offset(opened, -240, change - 1), -240);
        assert_eq!(america.offset(opened, -240, change), -300);
        // Half an hour from the hour, as Newfoundland is.
        assert_eq!(america.offset(opened, -150, change + 24 * HOUR), -210);
    }

    #[test]
    fn a_southern_summer_runs_across_new_year() {
        // Opened on 25 December 2026 in Sydney, when it is already summer.
        let opened = 1_798_156_800_000;
        let june = opened + 170 * 24 * HOUR;
        assert_eq!(ClocksChange::Australia.offset(opened, 660, june), 600);
        assert_eq!(ClocksChange::NewZealand.offset(opened, 780, june), 720);
    }

    #[test]
    fn stepping_past_midnight_moves_to_the_next_day() {
        let night = Moment {
            day: date(2026, 12, 31),
            minute: 23 * 60 + 30,
        };
        let after = later(night, 60);
        assert_eq!(after.day, date(2027, 1, 1));
        assert_eq!(after.minute, 30);
        assert_eq!(later(after, -60), night);
    }
}
