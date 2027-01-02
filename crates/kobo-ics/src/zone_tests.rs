//! Times in other places, across the days their clocks change.
//!
//! The offsets expected here are the ones the system's own copy of the time
//! zone database gives.

use crate::repeat_tests::{calendar, day, stamp};
use crate::{events, Calendar, Clock};

/// Central Europe as a calendar program writes it into a file.
const BERLIN: &str = "
    BEGIN:VTIMEZONE
    TZID:Europe/Berlin
    X-LIC-LOCATION:Europe/Berlin
    BEGIN:DAYLIGHT
    TZOFFSETFROM:+0100
    TZOFFSETTO:+0200
    TZNAME:CEST
    DTSTART:19700329T020000
    RRULE:FREQ=YEARLY;BYMONTH=3;BYDAY=-1SU
    END:DAYLIGHT
    BEGIN:STANDARD
    TZOFFSETFROM:+0200
    TZOFFSETTO:+0100
    TZNAME:CET
    DTSTART:19701025T030000
    RRULE:FREQ=YEARLY;BYMONTH=10;BYDAY=-1SU
    END:STANDARD
    END:VTIMEZONE";

/// The same, but its clock stopped changing after 2026 and it stayed on
/// summer time. No zone has this rule, so only a reader of the file gets it.
const OWN_RULE: &str = "
    BEGIN:VTIMEZONE
    TZID:Somewhere new
    BEGIN:STANDARD
    TZOFFSETFROM:+0200
    TZOFFSETTO:+0100
    DTSTART:16011028T030000
    RRULE:FREQ=YEARLY;BYMONTH=10;BYDAY=-1SU;UNTIL=20251026T010000Z
    END:STANDARD
    BEGIN:DAYLIGHT
    TZOFFSETFROM:+0100
    TZOFFSETTO:+0200
    DTSTART:16010325T020000
    RRULE:FREQ=YEARLY;BYMONTH=3;BYDAY=-1SU;UNTIL=20260329T010000Z
    END:DAYLIGHT
    END:VTIMEZONE";

fn event(start: &str, more: &str) -> String {
    format!("\nBEGIN:VEVENT\nUID:a\nSUMMARY:Class\nDTSTART{start}\n{more}\nEND:VEVENT\n")
}

fn starts(body: &str, from: i32, to: i32, offset: i16) -> Vec<String> {
    events(&calendar(body), day(from), day(to), offset)
        .expect("a calendar")
        .iter()
        .map(|event| stamp(event.start))
        .collect()
}

#[test]
fn a_class_at_nine_stays_at_nine_when_its_place_changes_its_clocks() {
    // Clocks go forward in Berlin on 29 March 2026 and back on 25 October. A
    // reader that is always on UTC sees the class an hour earlier in summer.
    let series = event(
        ";TZID=Europe/Berlin:20260112T090000",
        "DTEND;TZID=Europe/Berlin:20260112T100000\nRRULE:FREQ=WEEKLY",
    );
    // With the rules in the file, and with nothing but the name.
    for body in [[BERLIN, &series].concat(), series.clone()] {
        assert_eq!(
            starts(&body, 20_260_322, 20_260_406, 0),
            ["20260323 0800", "20260330 0700", "20260406 0700"]
        );
        assert_eq!(
            starts(&body, 20_261_018, 20_261_102, 0),
            ["20261019 0700", "20261026 0800", "20261102 0800"]
        );
        assert_eq!(
            starts(&body, 20_260_330, 20_260_330, 120),
            ["20260330 0900"]
        );
    }
}

#[test]
fn the_rules_in_the_file_are_followed_before_the_ones_known_here() {
    let series = event(
        ";TZID=\"Somewhere new\":20250106T090000",
        "RRULE:FREQ=WEEKLY",
    );
    let body = [OWN_RULE, &series].concat();
    assert_eq!(starts(&body, 20_250_106, 20_250_106, 0), ["20250106 0800"]);
    assert_eq!(starts(&body, 20_250_707, 20_250_707, 0), ["20250707 0700"]);
    assert_eq!(starts(&body, 20_260_105, 20_260_105, 0), ["20260105 0800"]);
    assert_eq!(starts(&body, 20_261_221, 20_261_221, 0), ["20261221 0700"]);
}

#[test]
fn common_places_are_known_by_name() {
    for (place, winter, summer) in [
        ("Europe/London", "0900", "0800"),
        ("America/New_York", "1400", "1300"),
        ("America/Los_Angeles", "1700", "1600"),
        ("America/Phoenix", "1600", "1600"),
        ("Asia/Kolkata", "0330", "0330"),
        ("Asia/Tokyo", "0000", "0000"),
        ("UTC", "0900", "0900"),
        ("Etc/GMT-3", "0600", "0600"),
        ("america/new_york", "1400", "1300"),
        ("/example.org/20250101_1/Europe/Paris", "0800", "0700"),
        ("W. Europe Standard Time", "0800", "0700"),
        ("Pacific Standard Time", "1700", "1600"),
    ] {
        let at = |date: i32| {
            starts(
                &event(&format!(";TZID={place}:{date}T090000"), ""),
                date - 1,
                date + 1,
                0,
            )
        };
        assert_eq!(at(20_270_113), [format!("20270113 {winter}")], "{place}");
        assert_eq!(at(20_270_714), [format!("20270714 {summer}")], "{place}");
    }
}

#[test]
fn south_of_the_equator_summer_is_in_january() {
    let at = |date: i32| {
        starts(
            &event(&format!(";TZID=Australia/Sydney:{date}T090000"), ""),
            date - 1,
            date,
            0,
        )
    };
    assert_eq!(at(20_270_113), ["20270112 2200"]);
    assert_eq!(at(20_270_714), ["20270713 2300"]);
}

#[test]
fn every_name_the_other_list_points_at_is_in_the_first() {
    // A name that led nowhere would quietly put its events on the reader's
    // own clock.
    for name in crate::zone::other_names() {
        assert!(crate::zone::Zone::named(name).is_some(), "{name}");
    }
}

#[test]
fn an_unknown_place_leaves_the_time_as_written() {
    let body = event(";TZID=Atlantis:20270113T090000", "");
    assert_eq!(
        starts(&body, 20_270_113, 20_270_113, 330),
        ["20270113 0900"]
    );
}

#[test]
fn an_hour_that_is_skipped_or_happens_twice_has_one_answer() {
    // 02:30 on 28 March 2027 does not happen in Berlin, and 02:30 on 31
    // October happens twice.
    let at = |date: i32| {
        starts(
            &event(&format!(";TZID=Europe/Berlin:{date}T023000"), ""),
            date,
            date,
            0,
        )
    };
    assert_eq!(at(20_270_328), ["20270328 0130"]);
    assert_eq!(at(20_271_031), ["20271031 0030"]);
}

#[test]
fn a_moved_showing_is_found_whichever_way_its_time_is_written() {
    let series = event(
        ";TZID=Europe/Berlin:20260706T090000",
        "RRULE:FREQ=DAILY;COUNT=4\nEXDATE:20260707T070000Z",
    );
    let moved = "
        BEGIN:VEVENT
        UID:a
        RECURRENCE-ID:20260708T070000Z
        DTSTART;TZID=America/New_York:20260708T090000
        END:VEVENT";
    assert_eq!(
        starts(&[&series, moved].concat(), 20_260_701, 20_260_731, 120),
        ["20260706 0900", "20260708 1500", "20260709 0900"]
    );
}

#[test]
fn a_last_moment_in_utc_is_compared_on_the_events_own_clock() {
    // The rule ends at the very start of the last class: nine in New York.
    let series = event(
        ";TZID=America/New_York:20260706T090000",
        "RRULE:FREQ=DAILY;UNTIL=20260708T130000Z",
    );
    assert_eq!(starts(&series, 20_260_701, 20_260_731, -240).len(), 3);
}

/// Midday in UTC on Christmas Day 2026.
const CHRISTMAS: u64 = 1_798_200_000_000;

#[test]
fn a_reader_at_home_is_shown_the_hour_its_clock_will_show_in_summer() {
    let body = format!(
        "X-WR-TIMEZONE:Europe/Berlin{BERLIN}{}",
        event(";TZID=Europe/Berlin:20270705T090000", "")
    );
    let calendar = Calendar::read(&calendar(&body)).expect("a calendar");
    let start = |clock: &Clock| {
        let found = calendar
            .events(day(20_270_704), day(20_270_706), clock)
            .expect("one event");
        stamp(found[0].start)
    };
    // In December the reader says it is an hour ahead of UTC.
    let home = Clock::for_reader([&calendar], 60, CHRISTMAS);
    assert_eq!(start(&home), "20270705 0900");
    assert_eq!(start(&Clock::fixed(60)), "20270705 0800");
    // A reader somewhere else has only the offset it gives.
    let away = Clock::for_reader([&calendar], -300, CHRISTMAS);
    assert_eq!(away, Clock::fixed(-300));
    let none: [&Calendar; 0] = [];
    assert_eq!(Clock::for_reader(none, 60, CHRISTMAS), Clock::fixed(60));
}

#[test]
fn a_timetable_can_be_read_on_its_own_clock() {
    let body = format!(
        "X-WR-TIMEZONE:Europe/Berlin{}{}",
        event(";TZID=America/New_York:20270705T090000", ""),
        event(":20270705T120000Z", "")
    );
    let found = Calendar::read(&calendar(&body))
        .and_then(|calendar| {
            calendar.events(day(20_270_705), day(20_270_705), &Clock::as_written(330))
        })
        .expect("two events");
    assert_eq!(stamp(found[0].start), "20270705 0900");
    // Noon UTC on the calendar's own clock, which is Berlin's.
    assert_eq!(stamp(found[1].start), "20270705 1400");
}

#[test]
fn a_night_shift_is_as_long_as_it_is() {
    // Ten at night until six, over the night the clocks go forward.
    let body = event(
        ";TZID=Europe/Berlin:20270326T220000",
        "DTEND;TZID=Europe/Berlin:20270327T060000\nRRULE:FREQ=DAILY;COUNT=2",
    );
    let found = events(&calendar(&body), day(20_270_326), day(20_270_328), 60).expect("shifts");
    assert_eq!(stamp(found[0].end), "20270327 0600");
    assert_eq!(found[1].end.stamp() - found[1].start.stamp(), 8 * 60);
}
