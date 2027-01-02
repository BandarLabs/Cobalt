use crate::notes::*;
use crate::time::{self, ClocksChange, Local, Parts};
use kobo_ics::{Day, Moment};
use kobo_sdk::clock::{Snapshot, TimeFormat};

/// Friday 25 December 2026, midnight UTC.
const CHRISTMAS: u64 = 1_798_156_800_000;

fn day(text: &str) -> Day {
    time::read_day(text).expect("a real day")
}

fn at(text: &str, hour: u16, minute: u16) -> Moment {
    Moment {
        day: day(text),
        minute: hour * 60 + minute,
    }
}

fn manner() -> Manner {
    Manner {
        parts: Parts::default(),
        clock: TimeFormat::Hours12,
        tomorrow: false,
    }
}

fn from_list(text: &str, now: Moment) -> Vec<Note> {
    let (entries, unread) = read_list(text);
    assert_eq!(unread, Vec::new());
    from_entries(&entries, now.day.add(-1), now.day.add(DAYS_AHEAD))
}

fn board(text: &str, now: Moment) -> Vec<(String, String)> {
    board_with(text, now, manner())
}

fn board_with(text: &str, now: Moment, manner: Manner) -> Vec<(String, String)> {
    on_board(&from_list(text, now), now, now.day, manner, 3)
        .into_iter()
        .map(|note| (note.when, note.what))
        .collect()
}

fn line(when: &str, what: &str) -> (String, String) {
    (when.to_owned(), what.to_owned())
}

fn nothing() -> Vec<(String, String)> {
    Vec::new()
}

#[test]
fn a_visit_is_named_before_during_and_not_after() {
    let list = "2026-12-25 14:00-16:00 Sarah is coming for tea";
    let tea = "Sarah is coming for tea";
    assert_eq!(
        board(list, at("2026-12-25", 9, 0)),
        [line("This afternoon at 2:00", tea)]
    );
    assert_eq!(
        board(list, at("2026-12-25", 14, 0)),
        [line("Now, until 4:00", tea)]
    );
    assert_eq!(board(list, at("2026-12-25", 16, 0)), nothing());
    assert_eq!(board(list, at("2026-12-24", 23, 0)), nothing());
}

#[test]
fn a_time_with_no_end_stays_up_for_an_hour() {
    let list = "2026-12-25 10:30 The nurse is coming";
    let nurse = [line("This morning at 10:30", "The nurse is coming")];
    assert_eq!(board(list, at("2026-12-25", 11, 29)), nurse);
    assert_eq!(board(list, at("2026-12-25", 11, 30)), nothing());
}

#[test]
fn what_is_on_now_comes_first_and_what_has_no_time_last() {
    let list = "2026-12-25 The boiler will be mended\n\
                2026-12-25 18:30 Phone call with Tom\n\
                2026-12-24 to 2026-12-30 Tom is in Spain\n\
                every day 09:00-12:00 Anna is here to help\n\
                2026-12-25 14:00 Sarah is coming";
    assert_eq!(
        board(list, at("2026-12-25", 10, 0)),
        [
            line("Now, until 12:00", "Anna is here to help"),
            line("This afternoon at 2:00", "Sarah is coming"),
            line("This evening at 6:30", "Phone call with Tom"),
        ]
    );
    // As the day goes on the rest find their place.
    assert_eq!(
        board(list, at("2026-12-25", 20, 0)),
        [
            line("Until Wednesday", "Tom is in Spain"),
            line("Today", "The boiler will be mended"),
        ]
    );
}

#[test]
fn a_day_a_week_or_more_away_is_given_by_its_date() {
    let list = "2026-12-20 to 2027-01-01 Tom is in Spain";
    assert_eq!(
        board(list, at("2026-12-25", 10, 0)),
        [line("Until 1 January", "Tom is in Spain")]
    );
    assert_eq!(
        board(list, at("2026-12-26", 10, 0)),
        [line("Until Friday", "Tom is in Spain")]
    );
    assert_eq!(
        board(list, at("2027-01-01", 10, 0)),
        [line("Today", "Tom is in Spain")]
    );
}

#[test]
fn before_the_morning_only_what_is_going_on_is_shown() {
    let now = at("2026-12-26", 2, 0);
    let notes = from_list(
        "every day 22:00-07:00 Maria is here for the night\n\
         2026-12-26 It is Peter's birthday\n\
         2026-12-26 10:00 Sarah is coming",
        now,
    );
    // The board still says Friday at two in the morning.
    let shown = on_board(&notes, now, day("2026-12-25"), manner(), 3);
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0].what, "Maria is here for the night");
    assert_eq!(shown[0].when, "Now, until 7:00");
}

#[test]
fn the_evening_names_the_first_thing_tomorrow_only_when_asked() {
    let list = "2026-12-26 10:00 Sarah is coming\n2026-12-26 It is Peter's birthday";
    let asked = Manner {
        tomorrow: true,
        ..manner()
    };
    let evening = at("2026-12-25", 19, 0);
    assert_eq!(board(list, evening), nothing());
    assert_eq!(
        board_with(list, evening, asked),
        [line("Tomorrow morning at 10:00", "Sarah is coming")]
    );
    assert_eq!(board_with(list, at("2026-12-25", 12, 0), asked), nothing());
}

#[test]
fn an_end_half_a_day_away_says_which_half() {
    let list = "2026-12-25 08:00-21:00 Anna is here to help";
    let help = "Anna is here to help";
    assert_eq!(
        board(list, at("2026-12-25", 8, 30)),
        [line("Now, until 9:00 this evening", help)]
    );
    assert_eq!(
        board(list, at("2026-12-25", 10, 0)),
        [line("Now, until 9:00", help)]
    );
    assert_eq!(
        board(
            "2026-12-25 20:00-09:00 Maria is here",
            at("2026-12-25", 21, 0)
        ),
        [line("Now, until 9:00 tomorrow morning", "Maria is here")]
    );
}

#[test]
fn a_day_a_year_or_more_away_has_its_year() {
    assert_eq!(
        board(
            "2026-12-01 to 2028-12-01 Tom is in Spain",
            at("2026-12-25", 10, 0)
        ),
        [line("Until 1 December 2028", "Tom is in Spain")]
    );
}

#[test]
fn an_end_at_midnight_is_called_midnight() {
    assert_eq!(
        board(
            "2026-12-25 20:00-00:00 Family supper",
            at("2026-12-25", 21, 0)
        ),
        [line("Now, until midnight", "Family supper")]
    );
}

#[test]
fn dates_and_times_can_be_written_the_usual_ways() {
    let now = at("2026-12-26", 8, 0);
    for list in [
        "2026-12-26 14:00-16:00 Tea",
        "- 2026-12-26: 14:00 to 16:00, Tea",
        "26 December 2026 2pm-4pm Tea",
        "Saturday 26 Dec 2026 2 pm to 4:00 PM Tea",
        "26th December 2026, 2:00pm until 4 pm: Tea",
        "every Saturday 14:00\u{2013}16:00 Tea",
        "every Monday, Wednesday and Saturday 14:00-16:00 Tea",
    ] {
        let notes = from_list(list, now);
        let today: Vec<&Note> = notes
            .iter()
            .filter(|note| note.start.day == now.day)
            .collect();
        assert_eq!(today.len(), 1, "{list}");
        assert_eq!(today[0].title, "Tea", "{list}");
        assert_eq!(today[0].start, at("2026-12-26", 14, 0), "{list}");
        assert_eq!(today[0].end, Some(at("2026-12-26", 16, 0)), "{list}");
    }
}

#[test]
fn a_number_or_a_name_in_a_note_is_not_taken_for_a_time_or_a_day() {
    let now = at("2026-12-25", 8, 0);
    let notes = from_list(
        "2026-12-25 3 boys are coming\n\
         2026-12-25 10:00 to Ted's house\n\
         every Friday Sunday lunch is cooked early",
        now,
    );
    let today: Vec<&str> = notes
        .iter()
        .filter(|note| note.start.day == now.day)
        .map(|note| note.title.as_str())
        .collect();
    assert_eq!(
        today,
        [
            "3 boys are coming",
            "to Ted's house",
            "Sunday lunch is cooked early"
        ]
    );
}

#[test]
fn a_line_that_cannot_be_placed_is_reported_by_its_number() {
    let (entries, unread) = read_list(
        "# For Mum\n\n2026-12-25 Tea\nSarah is coming\n25 December Lunch\n2026-02-30 Bath\n\
         2026-12-25\n2026-12-30 to 2026-12-28 Tom is in Spain",
    );
    assert_eq!(entries.len(), 1);
    let lines: Vec<usize> = unread.iter().map(|unread| unread.line).collect();
    assert_eq!(lines, [4, 5, 6, 7, 8]);
    assert_eq!(unread[1].why, "has no year in its date");
    assert_eq!(unread[3].why, "has a date but no words");
}

#[test]
fn hostile_text_is_read_without_harm() {
    for text in [
        "\u{0}\u{feff}2026-12-25",
        "every",
        "every and and",
        "2026-12-25 99:99 x",
        "2026-12-25 1:2:3:4",
        "9999-12-31 to 9999-12-31 End",
        "2026-12-25 12:\u{e9}",
        "\u{e9}2026-12-25 \u{f1}",
        "\u{ff12}\u{ff10}26-12-25 x",
        "2026-12-25 12pm-\u{e9}",
    ] {
        let (entries, _) = read_list(text);
        from_entries(&entries, day("2026-12-24"), day("2027-03-01"));
    }
    let long = format!("2026-12-25 {}", "word ".repeat(10_000));
    let (entries, _) = read_list(&long);
    let notes = from_entries(&entries, day("2026-12-25"), day("2026-12-25"));
    assert!(notes[0].title.chars().count() <= 160);
}

#[test]
fn kept_notes_come_back_and_a_damaged_row_is_left_out() {
    let notes = from_list(
        "2026-12-25 14:00-16:00 Tea \"with\" Zo\u{eb}\n2026-12-26 10:00 Nurse\n\
         2026-12-27 Birthday",
        at("2026-12-25", 0, 0),
    );
    assert_eq!(notes.len(), 3);
    assert_eq!(decode(&encode(&notes)), notes);
    let damaged = r#"[["Tea",false,"2026-12-25",840],["No day",false,"2026-13-01",1],7,["Late",false,"2026-12-25",2000]]"#;
    let read = decode(damaged);
    assert_eq!(read.len(), 1);
    assert_eq!(read[0].title, "Tea");
    assert_eq!(decode("{"), Vec::new());
}

fn calendar(events: &str) -> String {
    format!("BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//Test//EN\r\n{events}END:VCALENDAR\r\n")
}

fn local(offset: i16, change: ClocksChange) -> (Local, Snapshot) {
    (
        Local {
            opened_ms: CHRISTMAS,
            opened_offset: offset,
            change,
        },
        Snapshot {
            unix_millis: CHRISTMAS,
            monotonic_millis: 0,
            utc_offset_minutes: offset,
        },
    )
}

#[test]
fn a_calendar_becomes_notes_on_the_readers_clock() {
    let text = calendar(
        "BEGIN:VEVENT\r\nUID:1\r\nDTSTAMP:20261201T000000Z\r\nDTSTART:20261225T140000Z\r\n\
         DTEND:20261225T160000Z\r\nSUMMARY:Sarah is coming\r\nEND:VEVENT\r\n\
         BEGIN:VEVENT\r\nUID:2\r\nDTSTAMP:20261201T000000Z\r\nDTSTART;VALUE=DATE:20261226\r\n\
         DTEND;VALUE=DATE:20261228\r\nSUMMARY:Tom is here\r\nEND:VEVENT\r\n",
    );
    let (local, now) = local(60, ClocksChange::Never);
    let notes = from_calendar(&text, local, now).expect("a sound calendar");
    assert_eq!(notes.len(), 2);
    assert_eq!(notes[0].start, at("2026-12-25", 15, 0));
    assert_eq!(notes[0].end, Some(at("2026-12-25", 17, 0)));
    assert!(notes[1].all_day);
    assert_eq!(
        notes[1].end.map(|end| end.day),
        Some(day("2026-12-27")),
        "the last day, not the day after it"
    );
}

#[test]
fn an_event_after_the_clocks_change_is_right_before_they_do() {
    // 14:00 UTC is 15:00 in Paris in winter and 16:00 after 28 March.
    let event = |uid: &str, date: &str| {
        format!(
            "BEGIN:VEVENT\r\nUID:{uid}\r\nDTSTAMP:20261201T000000Z\r\nDTSTART:{date}T140000Z\r\n\
             DTEND:{date}T150000Z\r\nSUMMARY:Call\r\nEND:VEVENT\r\n"
        )
    };
    let text = calendar(&(event("a", "20270327") + &event("b", "20270329")));
    let (local, _) = local(60, ClocksChange::Europe);
    let march = Snapshot {
        unix_millis: CHRISTMAS + 80 * 86_400_000,
        monotonic_millis: 0,
        utc_offset_minutes: 60,
    };
    let notes = from_calendar(&text, local, march).expect("a sound calendar");
    assert_eq!(notes.len(), 2, "neither lost nor read twice");
    assert_eq!(notes[0].start, at("2027-03-27", 15, 0));
    assert_eq!(notes[1].start, at("2027-03-29", 16, 0));
}

#[test]
fn a_whole_family_calendar_is_read_with_its_repeats() {
    let text = include_str!("../fixtures/family.ics");
    let (local, now) = local(0, ClocksChange::Never);
    let notes = from_calendar(text, local, now).expect("a sound calendar");
    assert_eq!(notes[0].title, "Sarah is coming for tea");
    let centre = notes
        .iter()
        .filter(|note| note.title == "Day centre")
        .count();
    // Every Tuesday from 29 December 2026 to 23 March 2027.
    assert_eq!(centre, 13);
    let away = notes
        .iter()
        .find(|note| note.title == "Tom is in Spain")
        .expect("the trip");
    assert_eq!(away.end.map(|end| end.day), Some(day("2027-01-01")));
}

#[test]
fn text_that_is_not_a_calendar_is_refused() {
    let (local, now) = local(0, ClocksChange::Never);
    assert!(from_calendar("<html>Sign in</html>", local, now).is_err());
    assert!(from_calendar("", local, now).is_err());
}
