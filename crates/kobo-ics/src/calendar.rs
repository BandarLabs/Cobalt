//! A calendar that has been read, and the days taken from it.

use crate::clock::{Clock, Shown};
use crate::day::{Day, Moment, DAY_MINUTES};
use crate::rule::Rule;
use crate::value::Time;
use crate::zone::Zone;
use crate::{last_day, Event};

/// The most events one stretch of days is given out with. No month anybody
/// lives through comes near it, and a rule that repeats every minute would
/// otherwise fill the reader's memory.
pub const MAX_EVENTS: usize = 20_000;

/// The clock an event's times are kept on.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Basis {
    /// Whole days, which are the same days everywhere.
    Days,
    Floating,
    Utc,
    Zoned(usize),
}

/// One event of the file. A repeating one is a single entry.
#[derive(Clone, Debug)]
pub(crate) struct Entry {
    pub(crate) uid: String,
    pub(crate) title: String,
    pub(crate) location: String,
    pub(crate) notes: String,
    pub(crate) basis: Basis,
    /// Minutes from 1970 on the clock of `basis`.
    pub(crate) start: i64,
    /// In minutes that pass, so a night shift over a clock change ends an hour
    /// off, as it does.
    pub(crate) length: i64,
    pub(crate) rule: Option<Box<Rule>>,
    pub(crate) more: Vec<(i64, i64)>,
    pub(crate) except_at: Vec<i64>,
    pub(crate) except_days: Vec<i64>,
}

/// A calendar file, read once and asked for as many days as are wanted.
#[derive(Clone, Debug)]
pub struct Calendar {
    pub(crate) name: Option<String>,
    pub(crate) home: Option<usize>,
    pub(crate) zones: Vec<Option<Zone>>,
    pub(crate) entries: Vec<Entry>,
    pub(crate) unreadable: usize,
}

impl Basis {
    pub(crate) fn of(start: Time, zones: &[Option<Zone>]) -> Self {
        match start {
            Time::Day(_) => Self::Days,
            Time::Floating(_) => Self::Floating,
            Time::Utc(_) => Self::Utc,
            // A zone nobody knows is a name and nothing more. The time is
            // most likely right as it stands on the owner's own clock.
            Time::Zoned(_, zone) => match zones.get(zone) {
                Some(Some(_)) => Self::Zoned(zone),
                _ => Self::Floating,
            },
        }
    }

    fn zone(self, zones: &[Option<Zone>]) -> Option<&Zone> {
        match self {
            Self::Zoned(zone) => zones.get(zone)?.as_ref(),
            Self::Days | Self::Floating | Self::Utc => None,
        }
    }

    pub(crate) fn to_utc(self, wall: i64, zones: &[Option<Zone>]) -> i64 {
        self.zone(zones).map_or(wall, |zone| zone.to_utc(wall))
    }

    /// Any time in the file, on this clock.
    pub(crate) fn wall(self, time: Time, zones: &[Option<Zone>]) -> i64 {
        let utc = match time {
            Time::Day(day) => return day * DAY_MINUTES,
            Time::Floating(at) => return at,
            Time::Utc(at) => at,
            Time::Zoned(at, zone) => {
                if self == Self::Zoned(zone) {
                    return at;
                }
                match zones.get(zone) {
                    Some(Some(zone)) => zone.to_utc(at),
                    _ => return at,
                }
            }
        };
        self.zone(zones).map_or(utc, |zone| utc + zone.offset(utc))
    }
}

impl Calendar {
    /// What the calendar calls itself.
    #[must_use]
    pub fn name(&self) -> Option<&str> {
        self.name.as_deref()
    }

    /// How many events it holds, with a repeating one counted once.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// How many events were left out because they could not be read. An owner
    /// who relies on a calendar should be told when it is not all there.
    #[must_use]
    pub const fn unreadable(&self) -> usize {
        self.unreadable
    }

    /// Every event with a part between the two days, both included, in order:
    /// by start, with an all-day event before the others of its day.
    ///
    /// # Errors
    ///
    /// Refuses a stretch with more than [`MAX_EVENTS`] in it.
    pub fn events(&self, from: Day, to: Day, clock: &Clock) -> Result<Vec<Event>, String> {
        let mut found = Vec::new();
        for entry in &self.entries {
            // The event's own clock and the one it is shown on are never more
            // than a day and a bit apart.
            let low = (from.number() - 2) * DAY_MINUTES;
            let high = (to.number() + 3) * DAY_MINUTES;
            let starts = match &entry.rule {
                Some(rule) => rule.starts(entry.start, low - entry.length, high),
                None => vec![entry.start],
            };
            let rows = starts
                .into_iter()
                .map(|start| (start, entry.length))
                .chain(entry.more.iter().copied());
            for (start, length) in rows {
                if start > high || start + length < low || entry.leaves_out(start) {
                    continue;
                }
                let (start, end) = self.shown(entry.basis, start, length, clock);
                if start.day > to || last_day(start, end) < from {
                    continue;
                }
                if found.len() == MAX_EVENTS {
                    return Err("This calendar has too many events to show.".to_owned());
                }
                found.push(Event {
                    uid: entry.uid.clone(),
                    title: entry.title.clone(),
                    location: entry.location.clone(),
                    notes: entry.notes.clone(),
                    start,
                    end,
                    all_day: entry.basis == Basis::Days,
                });
            }
        }
        found.sort_by(|a, b| {
            (a.start, !a.all_day, a.end, &a.title, &a.uid)
                .cmp(&(b.start, !b.all_day, b.end, &b.title, &b.uid))
        });
        // A date added to a repeat that already had it is one event.
        found.dedup();
        Ok(found)
    }

    /// Start and end on the clock asked for.
    fn shown(&self, basis: Basis, start: i64, length: i64, clock: &Clock) -> (Moment, Moment) {
        if basis == Basis::Days {
            let last = start + length.max(DAY_MINUTES) - 1;
            return (Moment::from_stamp(start), Moment::from_stamp(last));
        }
        if basis == Basis::Floating {
            return (
                Moment::from_stamp(start),
                Moment::from_stamp(start + length),
            );
        }
        let start = basis.to_utc(start, &self.zones);
        let on_clock = |utc: i64| {
            let offset = match &clock.0 {
                Shown::Fixed(offset) => *offset,
                Shown::Place(zone) => zone.offset(utc),
                Shown::AsWritten(offset) => basis
                    .zone(&self.zones)
                    .or_else(|| self.zones.get(self.home?)?.as_ref())
                    .map_or(*offset, |zone| zone.offset(utc)),
            };
            Moment::from_stamp(utc + offset)
        };
        (on_clock(start), on_clock(start + length))
    }

    /// The places this calendar is about, and how much it is about each.
    pub(crate) fn places(&self) -> Vec<(&Zone, usize)> {
        // The calendar's own line outweighs the events: a traveller has more
        // events in other places than at home for a while.
        let own = self.home.map(|home| (home, self.entries.len() + 1));
        let used = self.entries.iter().filter_map(|entry| match entry.basis {
            Basis::Zoned(zone) => Some((zone, 1)),
            Basis::Days | Basis::Floating | Basis::Utc => None,
        });
        let mut weights = vec![0; self.zones.len()];
        for (zone, weight) in own.into_iter().chain(used) {
            if let Some(total) = weights.get_mut(zone) {
                *total += weight;
            }
        }
        self.zones
            .iter()
            .zip(weights)
            .filter(|(_, weight)| *weight > 0)
            .filter_map(|(zone, weight)| Some((zone.as_ref()?, weight)))
            .collect()
    }
}

impl Entry {
    fn leaves_out(&self, start: i64) -> bool {
        self.except_at.contains(&start) || self.except_days.contains(&start.div_euclid(DAY_MINUTES))
    }
}
