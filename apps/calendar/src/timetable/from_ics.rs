//! A timetable worked out from a calendar.
//!
//! A school or a roster program gives out a term of dated events, holidays
//! and all, and what a timetable wants is the week they come from. The weeks
//! are laid over each other, and what is in most of them is the timetable. Odd
//! and even weeks are kept apart, so a rota of two weeks shows itself.

use super::table::{Entry, Table, Turn};
use super::times::DAY;
use kobo_ics::{Calendar, Clock, Day};
use std::collections::BTreeMap;

/// The weeks looked at, counted from this one: a term either way.
const FROM: i64 = -8;
const TO: i64 = 26;
/// How many weeks with anything in them are laid over each other.
const WEEKS: usize = 12;
/// How many it takes to tell a rota from a lesson that was cancelled once.
const FEWEST: usize = 6;
/// Two weeks that differ are a rota only if each of them has come back.
const FEWEST_FOR_ROTA: usize = 4;

/// Something that comes back on the same day at the same time.
type Slot = (u8, u16, u16, String, String);

/// Weeks by their number, each with what is in it.
type Weeks = BTreeMap<i64, Vec<Slot>>;

/// The week a calendar keeps repeating, or nothing if it repeats none.
pub fn read(calendar: &Calendar, today: Day, clock: &Clock) -> Option<Table> {
    let monday = today.week_start(0);
    let (first, last) = (monday.add(7 * FROM), monday.add(7 * TO - 1));
    let mut weeks = Weeks::new();
    for event in calendar.events(first, last, clock).ok()? {
        let length = event.end.stamp() - event.start.stamp();
        let Ok(length) = u16::try_from(length) else {
            continue;
        };
        if event.all_day || length == 0 || length > DAY {
            continue;
        }
        let entry = Entry::new(
            event.start.day.weekday(),
            (event.start.minute, event.start.minute + length),
            &event.title,
            &event.location,
            Turn::Every,
        );
        if entry.title.is_empty() {
            continue;
        }
        weeks.entry(week(event.start.day)).or_default().push((
            entry.day,
            entry.start,
            entry.end,
            entry.title,
            entry.place,
        ));
    }
    lay_over(weeks, week(monday))
}

/// The number of a week that begins on a Monday. Day 0 was a Thursday.
fn week(day: Day) -> i64 {
    (day.number() + 3).div_euclid(7)
}

fn monday(week: i64) -> Day {
    Day::from_number(7 * week - 3)
}

fn lay_over(mut weeks: Weeks, present: i64) -> Option<Table> {
    // What is coming counts for more than what has been, because a timetable
    // that changed at half term is wanted as it is now.
    // At the end of a term too little of it is left to show a rota, so the
    // last weeks before make up the number.
    let coming = weeks.split_off(&present);
    let mut used: Weeks = coming.into_iter().take(WEEKS).collect();
    let missing = FEWEST.saturating_sub(used.len());
    used.extend(weeks.into_iter().rev().take(missing));
    let first = used.keys().next().copied()?;
    let is_first = |week: i64| (week - first).rem_euclid(2) == 0;
    // A lesson that a holiday has cancelled now and then is still in more
    // weeks than one that is only in every other week.
    let always = usual(used.values(), (2, 3));
    let half = |a: bool| {
        let weeks = used.iter().filter(|(week, _)| is_first(**week) == a);
        let mut slots = usual(weeks.map(|(_, slots)| slots), (1, 2));
        slots.retain(|slot| !always.contains(slot));
        slots
    };
    let takes_turns = used.len() >= FEWEST_FOR_ROTA;
    let (only_a, only_b) = if takes_turns {
        (half(true), half(false))
    } else {
        (Vec::new(), Vec::new())
    };
    let rota = !(only_a.is_empty() && only_b.is_empty());
    if used.len() < 2 || (always.is_empty() && !rota) {
        return None;
    }
    let mut table = Table {
        rota: rota.then(|| monday(first)),
        ..Table::default()
    };
    for (slots, turn) in [(always, Turn::Every), (only_a, Turn::A), (only_b, Turn::B)] {
        for (day, start, end, title, place) in slots {
            table
                .entries
                .push(Entry::new(day, (start, end), &title, &place, turn));
        }
    }
    table.sort();
    Some(table)
}

/// What is in more than a share of some weeks, in order.
fn usual<'a>(weeks: impl Iterator<Item = &'a Vec<Slot>>, (part, of): (usize, usize)) -> Vec<Slot> {
    let mut counts: BTreeMap<&Slot, usize> = BTreeMap::new();
    let mut total = 0;
    for slots in weeks {
        total += 1;
        let mut slots: Vec<&Slot> = slots.iter().collect();
        slots.sort();
        slots.dedup();
        for slot in slots {
            *counts.entry(slot).or_default() += 1;
        }
    }
    counts
        .into_iter()
        .filter(|(_, count)| of * count > part * total)
        .map(|(slot, _)| slot.clone())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCHOOL: &str = include_str!("../../fixtures/school.ics");

    fn day(month: u8, day: u8) -> Day {
        Day::new(2026, month, day).expect("a real day")
    }

    fn made(text: &str, today: Day) -> Option<Table> {
        let calendar = Calendar::read(text).expect("a calendar");
        read(&calendar, today, &Clock::fixed(0))
    }

    fn calendar(events: &[(&str, &str, &str)]) -> String {
        let mut text = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\n".to_owned();
        for (number, (title, start, end)) in events.iter().enumerate() {
            text.push_str(&format!(
                "BEGIN:VEVENT\r\nUID:{number}\r\nDTSTART:{start}\r\nDTEND:{end}\r\n\
                 SUMMARY:{title}\r\nEND:VEVENT\r\n"
            ));
        }
        text + "END:VCALENDAR\r\n"
    }

    #[test]
    fn a_term_of_two_alternating_weeks_becomes_a_rota() {
        let table = made(SCHOOL, day(11, 18)).expect("a timetable");
        assert!(table.rota.is_some());
        let art: Vec<Turn> = table
            .entries
            .iter()
            .filter(|entry| entry.title == "Art")
            .map(|entry| entry.turn)
            .collect();
        assert_eq!(art, [Turn::B]);
        // Monday's is missing from one week, which was a holiday.
        let maths = table
            .entries
            .iter()
            .filter(|entry| entry.title == "Maths" && entry.turn == Turn::Every);
        assert_eq!(maths.count(), 5);
        // A trip on one day of the term is not part of the week.
        assert!(table
            .entries
            .iter()
            .all(|entry| entry.title != "Museum trip"));
    }

    #[test]
    fn a_rota_is_still_found_in_the_last_week_of_a_term() {
        let table = made(SCHOOL, day(12, 16)).expect("a timetable");
        let on = |date: Day| -> Vec<&str> {
            let entries = table.on(date, 0).into_iter();
            entries.map(|(_, entry)| entry.title.as_str()).collect()
        };
        assert_eq!(on(day(12, 16)), ["Maths", "Science", "Music"]);
        assert_eq!(on(day(12, 23)), ["Maths", "Science", "Art"]);
    }

    #[test]
    fn a_night_shift_keeps_its_end_on_the_next_morning() {
        let text = calendar(&[
            ("Night", "20261218T220000", "20261219T060000"),
            ("Night", "20261225T220000", "20261226T060000"),
        ]);
        let table = made(&text, day(12, 16)).expect("a timetable");
        let night = &table.entries[0];
        assert_eq!((night.day, night.start, night.end), (4, 1320, 1800));
        assert_eq!(table.rota, None);
    }

    #[test]
    fn a_calendar_that_repeats_no_week_gives_no_timetable() {
        let never_alike = calendar(&[
            ("Early", "20261214T060000", "20261214T140000"),
            ("Late", "20261222T140000", "20261222T220000"),
            ("Early", "20261230T060000", "20261230T140000"),
            ("Late", "20270107T140000", "20270107T220000"),
        ]);
        assert_eq!(made(&never_alike, day(12, 16)), None);
        // One week alone, or two that differ, have not come back yet.
        let one = calendar(&[("Trip", "20261218T090000", "20261218T150000")]);
        assert_eq!(made(&one, day(12, 16)), None);
        let two = calendar(&[
            ("Trip", "20261218T090000", "20261218T150000"),
            ("Fair", "20261222T090000", "20261222T150000"),
        ]);
        assert_eq!(made(&two, day(12, 16)), None);
        // A term that ended last year is not this one's timetable.
        assert_eq!(made(SCHOOL, day(12, 16).add(365)), None);
        assert_eq!(made(&calendar(&[]), day(12, 16)), None);
    }

    #[test]
    fn whole_days_are_not_part_of_a_week() {
        let mut text = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\n".to_owned();
        text += "BEGIN:VEVENT\r\nUID:1\r\nDTSTART;VALUE=DATE:20261214\r\n";
        text += "RRULE:FREQ=WEEKLY\r\nSUMMARY:Bins\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
        assert_eq!(made(&text, day(12, 16)), None);
    }
}
