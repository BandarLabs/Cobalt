//! Large and hostile files, which must cost a bounded amount of work.
//!
//! The times allowed are far above what these take. They are here to fail
//! when work begins to grow with the size of the calendar times the years it
//! covers, which on the reader is the difference between a page and a reader
//! that has stopped answering.

use crate::repeat_tests::day;
use crate::{Calendar, Clock, MAX_TEXT};
use std::fmt::Write as _;
use std::time::{Duration, Instant};

fn filled(count: usize, event: impl Fn(usize) -> String) -> String {
    let mut text = "BEGIN:VCALENDAR\r\n".to_owned();
    for index in 0..count {
        write!(
            text,
            "BEGIN:VEVENT\r\nUID:{index}@example\r\nSUMMARY:Event {index}\r\n{}END:VEVENT\r\n",
            event(index)
        )
        .expect("writing to a string");
    }
    text.push_str("END:VCALENDAR\r\n");
    text
}

#[test]
fn five_thousand_repeating_events_are_read_and_shown_in_bounded_time() {
    // Eleven years of a busy family, all of it still repeating, with the
    // guests and notes a real invitation has.
    let guests =
        "ATTENDEE;CN=\"Guest, A\";PARTSTAT=ACCEPTED:mailto:guest@example.com\r\n".repeat(4);
    let text = filled(5_000, |index| {
        let rule = [
            "FREQ=WEEKLY;BYDAY=MO,WE",
            "FREQ=DAILY;COUNT=9000",
            "FREQ=MONTHLY;BYDAY=-1FR",
            "FREQ=YEARLY",
            "FREQ=WEEKLY;INTERVAL=2;UNTIL=20151231T000000Z",
        ][index % 5];
        format!(
            "DTSTART;TZID=Europe/London:2015{:02}{:02}T090000\r\nDURATION:PT1H\r\nRRULE:{rule}\r\n\
             DESCRIPTION:{}\r\n{guests}",
            index % 12 + 1,
            index % 28 + 1,
            "A line of notes\\nand another. ".repeat(12),
        )
    });
    assert!(text.len() > 3_000_000, "as large as a reply can be");
    let began = Instant::now();
    let calendar = Calendar::read(&text).expect("a large calendar");
    assert_eq!((calendar.len(), calendar.unreadable()), (5_000, 0));
    let month = calendar
        .events(day(20_260_601), day(20_260_607), &Clock::fixed(60))
        .expect("a week of it");
    // Every weekly event twice, every daily one seven times, and nothing that
    // stopped in 2015.
    assert!(month.len() >= 2_000 + 7_000, "{}", month.len());
    assert!(began.elapsed() < Duration::from_secs(20));
}

#[test]
fn a_rule_that_never_ends_or_never_happens_does_not_hold_the_reader_up() {
    let rules = [
        // No day is the 30th of February.
        "FREQ=YEARLY;BYMONTH=2;BYMONTHDAY=30",
        "FREQ=DAILY;BYMONTH=2;BYMONTHDAY=30;COUNT=5",
        "FREQ=MONTHLY;BYDAY=5MO;BYSETPOS=40",
        "FREQ=DAILY;BYDAY=MO;COUNT=9999999",
        "FREQ=WEEKLY;INTERVAL=100000",
        "FREQ=YEARLY;INTERVAL=100000",
    ];
    let text = filled(rules.len(), |index| {
        format!("DTSTART:00010101T090000\r\nRRULE:{}\r\n", rules[index])
    });
    let began = Instant::now();
    let calendar = Calendar::read(&text).expect("a calendar");
    let found = calendar
        .events(day(20_261_201), day(20_261_231), &Clock::fixed(0))
        .expect("very little");
    assert!(found.len() <= 5);
    assert!(began.elapsed() < Duration::from_secs(20));
}

#[test]
fn more_events_than_a_page_could_hold_are_refused() {
    let text = filled(10, |_| {
        "DTSTART:20261201T000000\r\nRRULE:FREQ=MINUTELY\r\n".to_owned()
    });
    let calendar = Calendar::read(&text).expect("a calendar");
    assert!(calendar
        .events(day(20_261_201), day(20_261_231), &Clock::fixed(0))
        .is_err());
    // One of them for one day is a page nobody wants, but it is a page.
    let one = calendar
        .events(day(20_261_202), day(20_261_202), &Clock::fixed(0))
        .expect("a day of minutes");
    assert_eq!(one.len(), 10 * 1_440);
}

#[test]
fn a_file_too_large_for_the_reader_is_refused_before_it_is_read() {
    let text = "X".repeat(MAX_TEXT + 1);
    assert!(Calendar::read(&text).is_err());
}
