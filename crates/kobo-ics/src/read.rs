//! Reading a calendar file, line by line.
//!
//! One damaged event does not take the rest of the calendar with it: it is
//! left out and counted. A file that is not a calendar, or that stops part of
//! the way through, is refused whole, because half a calendar looks exactly
//! like a free afternoon.

use crate::calendar::{Basis, Calendar, Entry};
use crate::day::DAY_MINUTES;
use crate::line::{label, notes, Lines, Property};
use crate::rule::{End, Rule};
use crate::value::{duration, offset, time, Time};
use crate::zone::{Observance, Zone};
use std::collections::HashMap;

/// The largest file that is read. The reader has little memory to spare, and
/// several calendars can be open at once.
pub const MAX_TEXT: usize = 8 * 1024 * 1024;
/// One event may be moved or left out this many times.
const MAX_EXCEPTIONS: usize = 4_000;

const NOT_ONE: &str = "This is not a calendar file.";
const CUT_SHORT: &str = "This calendar stops part of the way through. Get it again.";
const TOO_LARGE: &str = "This calendar is too large for the reader.";

/// What a `BEGIN` line opened.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Part {
    Calendar,
    Event,
    Zone,
    Observance,
    /// Tasks, reminders and anything else whose lines are not wanted. A
    /// reminder has a description of its own that is not the event's.
    Other,
}

impl Part {
    fn named(name: &str) -> Self {
        match name.trim().to_ascii_uppercase().as_str() {
            "VCALENDAR" => Self::Calendar,
            "VEVENT" => Self::Event,
            "VTIMEZONE" => Self::Zone,
            "STANDARD" | "DAYLIGHT" => Self::Observance,
            _ => Self::Other,
        }
    }
}

/// One event as its lines give it, before the zones in the file are all known.
#[derive(Default)]
struct Draft {
    uid: String,
    title: String,
    location: String,
    notes: String,
    start: Option<Time>,
    end: Option<Time>,
    lasts: Option<i64>,
    rule: Option<Rule>,
    /// Extra showings, and how long each is where it says.
    more: Vec<(Time, Option<Length>)>,
    except: Vec<Time>,
    /// Set when this is one showing of a repeating event, changed.
    instance: Option<Time>,
    sequence: i64,
    cancelled: bool,
    whole_days: bool,
    unreadable: bool,
}

#[derive(Clone, Copy)]
enum Length {
    Until(Time),
    Minutes(i64),
}

#[derive(Default)]
struct Reader {
    name: Option<String>,
    home: Option<usize>,
    /// Every zone named so far. A time holds the place of its zone in here.
    zone_names: Vec<String>,
    file_zones: HashMap<String, Zone>,
    drafts: Vec<Draft>,
    zone_name: String,
    observances: Vec<Observance>,
}

impl Calendar {
    /// Reads a whole calendar.
    ///
    /// # Errors
    ///
    /// Refuses text that is not a calendar, that stops part of the way through
    /// or that is too large. The message never repeats any of the text.
    pub fn read(text: &str) -> Result<Self, String> {
        if text.len() > MAX_TEXT {
            return Err(TOO_LARGE.to_owned());
        }
        let mut reader = Reader::default();
        let mut open: Vec<Part> = Vec::new();
        let mut found = false;
        for line in Lines::new(text) {
            let Some(property) = Property::read(&line) else {
                continue;
            };
            if property.name.eq_ignore_ascii_case("BEGIN") {
                let part = Part::named(property.value);
                found |= matches!(part, Part::Calendar | Part::Event);
                reader.begin(part);
                open.push(part);
            } else if property.name.eq_ignore_ascii_case("END") {
                if open.pop() != Some(Part::named(property.value)) {
                    return Err(if found { CUT_SHORT } else { NOT_ONE }.to_owned());
                }
                if Part::named(property.value) == Part::Zone {
                    reader.finish_zone();
                }
            } else {
                match open.last() {
                    Some(Part::Calendar) => reader.calendar(&property),
                    Some(Part::Event) => reader.event(&property),
                    Some(Part::Zone) => reader.zone(&property),
                    Some(Part::Observance) => reader.observance(&property),
                    Some(Part::Other) | None => {}
                }
            }
        }
        if !found {
            return Err(NOT_ONE.to_owned());
        }
        if !open.is_empty() {
            return Err(CUT_SHORT.to_owned());
        }
        Ok(reader.finish())
    }
}

impl Reader {
    fn begin(&mut self, part: Part) {
        match part {
            Part::Event => self.drafts.push(Draft::default()),
            Part::Zone => {
                self.zone_name.clear();
                self.observances.clear();
            }
            Part::Observance => self.observances.push(Observance::default()),
            Part::Calendar | Part::Other => {}
        }
    }

    fn place(&mut self, name: &str) -> usize {
        if let Some(known) = self.zone_names.iter().position(|known| known == name) {
            return known;
        }
        self.zone_names.push(name.to_owned());
        self.zone_names.len() - 1
    }

    fn calendar(&mut self, property: &Property<'_>) {
        match property.name.to_ascii_uppercase().as_str() {
            "X-WR-CALNAME" | "NAME" => {
                let name = label(property.value);
                if !name.is_empty() {
                    self.name = Some(name);
                }
            }
            "X-WR-TIMEZONE" => self.home = Some(self.place(property.value.trim())),
            _ => {}
        }
    }

    fn zone(&mut self, property: &Property<'_>) {
        if property.name.eq_ignore_ascii_case("TZID") {
            property.value.trim().clone_into(&mut self.zone_name);
        }
    }

    fn observance(&mut self, property: &Property<'_>) {
        let Some(part) = self.observances.last_mut() else {
            return;
        };
        let local = |text: &str| match time(text, None) {
            Some(Time::Day(day)) => Some(day * DAY_MINUTES),
            Some(Time::Floating(at) | Time::Utc(at) | Time::Zoned(at, _)) => Some(at),
            None => None,
        };
        match property.name.to_ascii_uppercase().as_str() {
            "DTSTART" => part.start = local(property.value),
            "TZOFFSETFROM" => part.from = offset(property.value),
            "TZOFFSETTO" => part.to = offset(property.value),
            "RRULE" => part.rule = Rule::read(property.value),
            "RDATE" => part
                .more
                .extend(property.value.split(',').filter_map(local)),
            _ => {}
        }
    }

    fn finish_zone(&mut self) {
        if let Some(zone) = Zone::from_file(std::mem::take(&mut self.observances)) {
            self.file_zones.insert(self.zone_name.clone(), zone);
        }
    }

    fn event(&mut self, property: &Property<'_>) {
        let name = property.name.to_ascii_uppercase();
        let zone = match name.as_str() {
            "DTSTART" | "DTEND" | "RDATE" | "EXDATE" | "RECURRENCE-ID" => {
                property.parameter("TZID").map(|zone| self.place(zone))
            }
            _ => None,
        };
        let Some(draft) = self.drafts.last_mut() else {
            return;
        };
        let value = property.value;
        match name.as_str() {
            "UID" => draft.uid = label(value),
            "SUMMARY" => draft.title = label(value),
            "LOCATION" => draft.location = label(value),
            "DESCRIPTION" => draft.notes = notes(value),
            "DTSTART" => draft.start = time(value, zone),
            "DTEND" => {
                draft.end = time(value, zone);
                draft.unreadable |= draft.end.is_none();
            }
            "DURATION" => {
                draft.lasts = duration(value);
                draft.unreadable |= draft.lasts.is_none();
            }
            "RRULE" => {
                draft.rule = Rule::read(value);
                draft.unreadable |= draft.rule.is_none();
            }
            "RDATE" => draft.extra(value, zone),
            "EXDATE" => {
                let room = MAX_EXCEPTIONS.saturating_sub(draft.except.len());
                draft
                    .except
                    .extend(value.split(',').filter_map(|at| time(at, zone)).take(room));
            }
            "RECURRENCE-ID" => {
                draft.instance = time(value, zone);
                draft.unreadable |= draft.instance.is_none();
            }
            "SEQUENCE" => draft.sequence = value.trim().parse().unwrap_or(0),
            "STATUS" => draft.cancelled = value.trim().eq_ignore_ascii_case("CANCELLED"),
            "X-MICROSOFT-CDO-ALLDAYEVENT" => {
                draft.whole_days = value.trim().eq_ignore_ascii_case("TRUE");
            }
            _ => {}
        }
    }

    fn finish(self) -> Calendar {
        let zones: Vec<Option<Zone>> = self
            .zone_names
            .iter()
            .map(|name| {
                self.file_zones
                    .get(name)
                    .cloned()
                    .or_else(|| Zone::named(name))
            })
            .collect();
        let mut calendar = Calendar {
            name: self.name,
            home: self.home,
            zones,
            entries: Vec::with_capacity(self.drafts.len()),
            unreadable: 0,
        };
        // A changed showing of a repeating event is an event of its own, and
        // the repeat leaves out the showing it stands for. If a file holds
        // two changes to one showing, the later edit is the true one.
        let mut changed: HashMap<(String, Time), usize> = HashMap::new();
        let mut left_out: HashMap<String, Vec<Time>> = HashMap::new();
        let mut kept: Vec<Option<Draft>> = Vec::with_capacity(self.drafts.len());
        for draft in self.drafts {
            if draft.unreadable || draft.start.is_none() {
                calendar.unreadable += usize::from(!draft.cancelled);
                continue;
            }
            if let Some(instance) = draft.instance {
                match changed.get(&(draft.uid.clone(), instance)) {
                    Some(earlier) => {
                        if kept[*earlier]
                            .as_ref()
                            .is_some_and(|earlier| earlier.sequence > draft.sequence)
                        {
                            continue;
                        }
                        kept[*earlier] = None;
                    }
                    None => left_out
                        .entry(draft.uid.clone())
                        .or_default()
                        .push(instance),
                }
                changed.insert((draft.uid.clone(), instance), kept.len());
            }
            kept.push(Some(draft));
        }
        for draft in kept.into_iter().flatten() {
            if draft.cancelled {
                continue;
            }
            let moved = if draft.instance.is_none() {
                left_out.get(&draft.uid).map_or(&[][..], Vec::as_slice)
            } else {
                &[]
            };
            if let Some(entry) = draft.entry(&calendar.zones, moved) {
                calendar.entries.push(entry);
            }
        }
        calendar
    }
}

impl Draft {
    fn extra(&mut self, value: &str, zone: Option<usize>) {
        for part in value.split(',').take(MAX_EXCEPTIONS) {
            let (start, length) = match part.split_once('/') {
                Some((start, end)) => (
                    start,
                    duration(end)
                        .map(Length::Minutes)
                        .or_else(|| time(end, zone).map(Length::Until)),
                ),
                None => (part, None),
            };
            match time(start, zone) {
                Some(start) if self.more.len() < MAX_EXCEPTIONS => self.more.push((start, length)),
                _ => {}
            }
        }
    }

    /// Puts the whole event on one clock: the one its start is written on.
    fn entry(self, zones: &[Option<Zone>], moved: &[Time]) -> Option<Entry> {
        let start = self.start?;
        let mut basis = Basis::of(start, zones);
        let wall = basis.wall(start, zones);
        let measure = |length: Length, from: i64| match length {
            Length::Minutes(minutes) => minutes,
            Length::Until(end) => {
                basis.to_utc(basis.wall(end, zones), zones) - basis.to_utc(from, zones)
            }
        };
        let day_long = i64::from(basis == Basis::Days) * DAY_MINUTES;
        let given = self
            .end
            .map(Length::Until)
            .or(self.lasts.map(Length::Minutes));
        // An end before its start is a mistake in the file. The start is still
        // worth showing.
        let length = given
            .map_or(day_long, |given| measure(given, wall))
            .max(day_long);
        let more = self
            .more
            .iter()
            .map(|(at, lasts)| {
                let at = basis.wall(*at, zones);
                (
                    at,
                    lasts.map_or(length, |lasts| measure(lasts, at).max(day_long)),
                )
            })
            .collect();
        let mut except_days = Vec::new();
        let mut except_at = Vec::new();
        for except in self.except.iter().chain(moved) {
            match except {
                Time::Day(day) => except_days.push(*day),
                other => except_at.push(basis.wall(*other, zones)),
            }
        }
        let rule = self.rule.map(|mut rule| {
            if let End::Until(until @ (Time::Utc(_) | Time::Zoned(..))) = rule.end {
                rule.end = End::Until(Time::Floating(basis.wall(until, zones)));
            }
            Box::new(rule)
        });
        // One family of programs writes an all-day event as midnight to
        // midnight and says so in a line of its own.
        if self.whole_days
            && basis != Basis::Days
            && length > 0
            && wall % DAY_MINUTES == 0
            && length % DAY_MINUTES == 0
        {
            basis = Basis::Days;
        }
        if basis == Basis::Days {
            except_days.extend(except_at.drain(..).map(|at| at.div_euclid(DAY_MINUTES)));
        }
        Some(Entry {
            uid: self.uid,
            title: if self.title.is_empty() {
                "No title".to_owned()
            } else {
                self.title
            },
            location: self.location,
            notes: self.notes,
            basis,
            start: wall,
            length,
            rule,
            more,
            except_at,
            except_days,
        })
    }
}
