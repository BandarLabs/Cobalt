//! Calendar files read into dated events.
//!
//! Every app that shows a calendar reads it here, so a repeating event or a
//! time zone comes out the same on each of them. Nothing in this crate knows
//! about the network: an app fetches the text and hands it over.
//!
//! [`events`] is the short way: text in, one stretch of days out. An app that
//! turns pages keeps a [`Calendar`] instead, so that the text is read once and
//! only the repeats are worked out again for each page.
//!
//! No error from this crate repeats any part of the text it was given. A
//! calendar holds names, places and links that open other things, and an error
//! ends up on screens and in logs.

mod calendar;
mod clock;
mod day;
mod line;
mod read;
mod rule;
mod value;
mod zone;

#[cfg(test)]
mod large_tests;
#[cfg(test)]
mod repeat_tests;
#[cfg(test)]
mod zone_tests;

pub use calendar::{Calendar, MAX_EVENTS};
pub use clock::Clock;
pub use day::{Day, Moment};
pub use line::text;
pub use read::MAX_TEXT;

/// One happening: a single event, or one showing of an event that repeats.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Event {
    pub uid: String,
    /// On one line. "No title" where the file gives none.
    pub title: String,
    pub location: String,
    /// Plain text, with any markup taken out. Lines are kept.
    pub notes: String,
    pub start: Moment,
    /// When it is over. For an all-day event this is the last day, not the
    /// day after it, at its last minute, so that comparing an end with the
    /// present moment is right for both kinds.
    pub end: Moment,
    pub all_day: bool,
}

impl Event {
    /// The last day this event is on.
    ///
    /// A party that ends at midnight is not on the day after, although that is
    /// the day its end belongs to.
    #[must_use]
    pub fn last_day(&self) -> Day {
        last_day(self.start, self.end)
    }

    /// Whether any part of this event is on `day`.
    #[must_use]
    pub fn is_on(&self, day: Day) -> bool {
        self.start.day <= day && day <= self.last_day()
    }
}

fn last_day(start: Moment, end: Moment) -> Day {
    if end.minute == 0 && end > start {
        end.day.add(-1)
    } else {
        end.day
    }
}

/// Every event with a part between the two days, both included, in order.
///
/// Repeats are written out one by one, exceptions to them are honoured, and
/// times are given on a clock `offset_minutes` ahead of UTC, which is what the
/// reader reports about its own.
///
/// # Errors
///
/// Refuses text that is not a calendar, that stops part of the way through or
/// that is too large. The message is fit for a screen and never repeats any of
/// the text.
pub fn events(text: &str, from: Day, to: Day, offset_minutes: i16) -> Result<Vec<Event>, String> {
    Calendar::read(text)?.events(from, to, &Clock::fixed(offset_minutes))
}
