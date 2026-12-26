//! The events of a stretch of days, from every calendar shown.

use kobo_ics::{Calendar, Clock, Day, Event, Moment};
use std::collections::BTreeSet;

/// One event and the calendar it comes from.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Item {
    pub event: Event,
    /// The calendar's number.
    pub source: u32,
}

/// Every event with a part between two days, in the order a day lists them.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Agenda {
    pub from: Day,
    pub to: Day,
    pub items: Vec<Item>,
    /// Calendars that had more in these days than the reader can lay out.
    pub too_many: Vec<u32>,
}

impl Agenda {
    pub fn gather<'a>(
        calendars: impl IntoIterator<Item = (u32, &'a Calendar)>,
        (from, to): (Day, Day),
        clock: &Clock,
    ) -> Self {
        let mut items: Vec<Item> = Vec::new();
        let mut too_many = Vec::new();
        for (source, calendar) in calendars {
            match calendar.events(from, to, clock) {
                Ok(events) => {
                    items.extend(events.into_iter().map(|event| Item { event, source }));
                }
                Err(_) => too_many.push(source),
            }
        }
        // An all-day event stands first in its day, and a longer one before a
        // shorter one so that its bar runs along the top of the week.
        items.sort_by_cached_key(|item| order(&item.event));
        // An invitation lands in the calendar of everyone invited, and a home
        // that shows all of them wants to read it once.
        let mut seen: BTreeSet<(String, Moment)> = BTreeSet::new();
        items.retain(|item| {
            item.event.uid.is_empty() || seen.insert((item.event.uid.clone(), item.event.start))
        });
        Self {
            from,
            to,
            items,
            too_many,
        }
    }

    pub fn covers(&self, from: Day, to: Day) -> bool {
        self.from <= from && to <= self.to
    }

    /// The events with a part on one day: all-day ones first, then by time.
    pub fn on(&self, day: Day) -> Vec<&Item> {
        let (mut whole, mut timed) = (Vec::new(), Vec::new());
        for item in &self.items {
            if item.event.is_on(day) {
                if fills(&item.event, day) {
                    whole.push(item);
                } else {
                    timed.push(item);
                }
            }
        }
        // What is left over from last night comes before this morning.
        timed.sort_by_key(|item| {
            if item.event.start.day < day {
                0
            } else {
                item.event.start.minute
            }
        });
        whole.append(&mut timed);
        whole
    }
}

/// Whether an event takes up the whole of a day.
pub fn fills(event: &Event, day: Day) -> bool {
    event.all_day || (event.start.day < day && day < event.last_day())
}

/// Whether an event with a time is going on now.
pub fn is_on_now(event: &Event, now: Moment) -> bool {
    !event.all_day && event.start <= now && now < event.end
}

fn order(event: &Event) -> (Day, bool, i64, u16, String) {
    (
        event.start.day,
        !event.all_day,
        if event.all_day {
            -event.start.day.days_until(event.last_day())
        } else {
            0
        },
        event.start.minute,
        event.title.clone(),
    )
}

/// A bar for an event that runs over several days of a week.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Bar<'a> {
    pub item: &'a Item,
    /// Which line under the numbers it is on.
    pub lane: usize,
    /// The first and last of the week's seven columns it covers.
    pub first: usize,
    pub last: usize,
}

/// Lays the long events of a week out so that none crosses another.
///
/// Only an event over several days gets a bar. A birthday is one day's
/// business and stands in that day like any other line.
pub fn bars(agenda: &Agenda, week: Day) -> Vec<Bar<'_>> {
    let end = week.add(6);
    let mut free: Vec<usize> = Vec::new();
    let mut bars = Vec::new();
    for item in &agenda.items {
        let (start, last) = (item.event.start.day, item.event.last_day());
        if start == last || last < week || start > end {
            continue;
        }
        // A party that runs past midnight is not a journey.
        if !item.event.all_day && start.days_until(last) < 2 {
            continue;
        }
        let first = column(week, start);
        let last = column(week, last);
        let lane = free
            .iter()
            .position(|taken| *taken <= first)
            .unwrap_or_else(|| {
                free.push(0);
                free.len() - 1
            });
        free[lane] = last + 1;
        bars.push(Bar {
            item,
            lane,
            first,
            last,
        });
    }
    bars
}

fn column(week: Day, day: Day) -> usize {
    usize::try_from(week.days_until(day).clamp(0, 6)).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    const WORK: &str = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\n\
BEGIN:VEVENT\r\nUID:a\r\nDTSTART:20261214T090000\r\nDTEND:20261214T093000\r\nSUMMARY:Standup\r\nEND:VEVENT\r\n\
BEGIN:VEVENT\r\nUID:b\r\nDTSTART;VALUE=DATE:20261214\r\nDTEND;VALUE=DATE:20261217\r\nSUMMARY:Fair\r\nEND:VEVENT\r\n\
BEGIN:VEVENT\r\nUID:c\r\nDTSTART;VALUE=DATE:20261216\r\nDTEND;VALUE=DATE:20261224\r\nSUMMARY:Holiday\r\nEND:VEVENT\r\n\
BEGIN:VEVENT\r\nUID:d\r\nDTSTART:20261213T220000\r\nDTEND:20261214T013000\r\nSUMMARY:Late shift\r\nEND:VEVENT\r\n\
BEGIN:VEVENT\r\nUID:e\r\nDTSTART;VALUE=DATE:20261217\r\nDTEND;VALUE=DATE:20261219\r\nSUMMARY:Course\r\nEND:VEVENT\r\n\
END:VCALENDAR\r\n";

    fn day(number: u8) -> Day {
        Day::new(2026, 12, number).expect("a real day")
    }

    fn agenda(calendars: &[Calendar]) -> Agenda {
        Agenda::gather((1..).zip(calendars), (day(1), day(31)), &Clock::fixed(0))
    }

    fn titles(items: &[&Item]) -> Vec<String> {
        items.iter().map(|item| item.event.title.clone()).collect()
    }

    #[test]
    fn a_day_lists_all_day_events_then_last_nights_then_its_own() {
        let agenda = agenda(&[Calendar::read(WORK).expect("a calendar")]);
        assert_eq!(
            titles(&agenda.on(day(14))),
            ["Fair", "Late shift", "Standup"]
        );
        assert_eq!(titles(&agenda.on(day(16))), ["Fair", "Holiday"]);
        assert_eq!(titles(&agenda.on(day(24))), Vec::<String>::new());
    }

    #[test]
    fn an_event_in_two_calendars_is_listed_once() {
        let calendar = Calendar::read(WORK).expect("a calendar");
        let agenda = agenda(&[calendar.clone(), calendar]);
        assert_eq!(agenda.items.len(), 5);
        assert!(agenda.items.iter().all(|item| item.source == 1));
    }

    #[test]
    fn long_events_get_a_line_each_where_they_overlap_and_share_one_where_not() {
        let agenda = agenda(&[Calendar::read(WORK).expect("a calendar")]);
        let bars = bars(&agenda, day(14));
        let laid: Vec<_> = bars
            .iter()
            .map(|bar| (bar.item.event.title.as_str(), bar.lane, bar.first, bar.last))
            .collect();
        assert_eq!(
            laid,
            [("Fair", 0, 0, 2), ("Holiday", 1, 2, 6), ("Course", 0, 3, 4)]
        );
    }

    #[test]
    fn a_long_event_goes_on_into_the_next_week() {
        let agenda = agenda(&[Calendar::read(WORK).expect("a calendar")]);
        let bars = super::bars(&agenda, day(21));
        assert_eq!(bars.len(), 1);
        assert_eq!((bars[0].first, bars[0].last), (0, 2));
    }

    #[test]
    fn only_an_event_with_a_time_is_on_now() {
        let agenda = agenda(&[Calendar::read(WORK).expect("a calendar")]);
        let now = Moment {
            day: day(14),
            minute: 9 * 60,
        };
        let on: Vec<_> = agenda
            .items
            .iter()
            .filter(|item| is_on_now(&item.event, now))
            .map(|item| item.event.title.as_str())
            .collect();
        assert_eq!(on, ["Standup"]);
    }
}
