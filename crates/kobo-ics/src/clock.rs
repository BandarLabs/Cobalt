//! Which clock an event's time is shown on.

use crate::calendar::Calendar;
use crate::zone::Zone;

/// The clock times are shown on.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Clock(pub(crate) Shown);

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum Shown {
    Fixed(i64),
    Place(Zone),
    AsWritten(i64),
}

impl Clock {
    /// A clock that is always this many minutes ahead of UTC.
    #[must_use]
    pub fn fixed(offset_minutes: i16) -> Self {
        Self(Shown::Fixed(i64::from(offset_minutes)))
    }

    /// The reader's clock all year round, as far as its calendars give it away.
    ///
    /// The reader says how far ahead of UTC it is today and nothing about the
    /// rest of the year. In December that would put every meeting after the
    /// clocks change an hour out. The calendars name the place they belong to,
    /// so if that place's clock agrees with the reader's now, its changes are
    /// followed too. If none agrees the owner is somewhere else, and today's
    /// offset is all there is to go on.
    #[must_use]
    pub fn for_reader<'a>(
        calendars: impl IntoIterator<Item = &'a Calendar>,
        offset_minutes: i16,
        now_unix_ms: u64,
    ) -> Self {
        let offset = i64::from(offset_minutes);
        let now = i64::try_from(now_unix_ms / 60_000).unwrap_or(0);
        let mut places: Vec<(&Zone, usize)> = Vec::new();
        for (zone, weight) in calendars.into_iter().flat_map(Calendar::places) {
            if zone.offset(now) != offset || !zone.changes_after(now) {
                continue;
            }
            match places.iter_mut().find(|(known, _)| *known == zone) {
                Some((_, total)) => *total += weight,
                None => places.push((zone, weight)),
            }
        }
        places
            .into_iter()
            .max_by_key(|&(_, weight)| weight)
            .map_or_else(
                || Self::fixed(offset_minutes),
                |(zone, _)| Self(Shown::Place(zone.clone())),
            )
    }

    /// Each time as the file gives it, on the clock of the place it is
    /// written for. A school's timetable is about the school's clock, and a
    /// departure is about the station's.
    ///
    /// Times written in UTC are for no place. They go on the clock the
    /// calendar says it belongs to, or this many minutes ahead of UTC.
    #[must_use]
    pub fn as_written(offset_minutes: i16) -> Self {
        Self(Shown::AsWritten(i64::from(offset_minutes)))
    }
}
