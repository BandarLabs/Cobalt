//! Repeats, exceptions to them and spans of days, from the file to the page.
//!
//! The dates expected here were worked out by another implementation of the
//! same standard, `dateutil`, rather than by the code under test.

use crate::{events, Clock, Day, Event, Moment};

/// A calendar around some events, with the line ends the format asks for.
pub(crate) fn calendar(body: &str) -> String {
    let body: String = body
        .lines()
        .map(str::trim_start)
        .filter(|line| !line.is_empty())
        .flat_map(|line| [line, "\r\n"])
        .collect();
    format!("BEGIN:VCALENDAR\r\nVERSION:2.0\r\n{body}END:VCALENDAR\r\n")
}

/// `20261225`, for writing days the way the files do.
pub(crate) fn day(date: i32) -> Day {
    Day::new(
        date / 10_000,
        u8::try_from(date / 100 % 100).expect("a month"),
        u8::try_from(date % 100).expect("a day"),
    )
    .expect("a day on the calendar")
}

pub(crate) fn stamp(moment: Moment) -> String {
    let (hour, minute) = moment.hour_minute();
    let Day { year, month, day } = moment.day;
    format!("{year}{month:02}{day:02} {hour:02}{minute:02}")
}

fn starts(found: &[Event]) -> Vec<String> {
    found.iter().map(|event| stamp(event.start)).collect()
}

fn read(body: &str, from: i32, to: i32) -> Vec<Event> {
    events(&calendar(body), day(from), day(to), 0).expect("a calendar")
}

fn repeat(start: &str, rule: &str, from: i32, to: i32) -> Vec<String> {
    let body =
        format!("BEGIN:VEVENT\nUID:one\nDTSTART:{start}\nDURATION:PT30M\nRRULE:{rule}\nEND:VEVENT");
    starts(&read(&body, from, to))
}

/// The same with the time of day left out, for rules that only pick days.
fn days(start: &str, rule: &str, from: i32, to: i32) -> Vec<String> {
    repeat(&format!("{start}T090000"), rule, from, to)
        .into_iter()
        .map(|start| {
            start
                .strip_suffix(" 0900")
                .expect("every showing at nine")
                .to_owned()
        })
        .collect()
}

#[test]
fn a_weekly_event_is_on_its_days_long_after_it_began() {
    assert_eq!(
        days(
            "20260106",
            "FREQ=WEEKLY;BYDAY=TU,TH",
            20_261_220,
            20_270_103
        ),
        ["20261222", "20261224", "20261229", "20261231"]
    );
    assert_eq!(
        days("20260105", "FREQ=WEEKLY", 20_261_220, 20_270_103),
        ["20261221", "20261228"]
    );
}

#[test]
fn every_other_week_depends_on_the_day_a_week_begins() {
    assert_eq!(
        days(
            "20260105",
            "FREQ=WEEKLY;INTERVAL=2;BYDAY=MO,SU;WKST=SU",
            20_261_125,
            20_261_231
        ),
        ["20261206", "20261207", "20261220", "20261221"]
    );
    assert_eq!(
        days(
            "20260105",
            "FREQ=WEEKLY;INTERVAL=2;BYDAY=MO,SU;WKST=MO",
            20_261_125,
            20_261_231
        ),
        ["20261129", "20261207", "20261213", "20261221", "20261227"]
    );
}

#[test]
fn a_counted_repeat_ends_after_its_last_one() {
    assert_eq!(
        days(
            "20260107",
            "FREQ=WEEKLY;BYDAY=MO,WE,FR;COUNT=150",
            20_261_214,
            20_270_301
        ),
        ["20261214", "20261216", "20261218", "20261221"]
    );
    assert_eq!(
        days(
            "20260101",
            "FREQ=DAILY;COUNT=100;INTERVAL=3",
            20_261_015,
            20_270_301
        ),
        ["20261016", "20261019", "20261022", "20261025"]
    );
    assert_eq!(
        days("20261225", "FREQ=DAILY;COUNT=1", 20_261_201, 20_270_301),
        ["20261225"]
    );
}

#[test]
fn a_repeat_with_a_last_day_includes_it_and_stops() {
    for until in ["20261222T090000", "20261222T090000Z", "20261222"] {
        assert_eq!(
            days(
                "20050101",
                &format!("FREQ=DAILY;UNTIL={until}"),
                20_261_219,
                20_270_301
            ),
            ["20261219", "20261220", "20261221", "20261222"],
            "{until}"
        );
    }
    assert_eq!(
        days(
            "20261220",
            "FREQ=DAILY;UNTIL=20261222T085900",
            20_261_219,
            20_270_301
        ),
        ["20261220", "20261221"]
    );
}

#[test]
fn a_monthly_event_can_be_on_a_weekday_of_the_month() {
    assert_eq!(
        days("20260113", "FREQ=MONTHLY;BYDAY=2TU", 20_261_001, 20_270_131),
        ["20261013", "20261110", "20261208", "20270112"]
    );
    assert_eq!(
        days(
            "20260130",
            "FREQ=MONTHLY;BYDAY=-1FR",
            20_261_001,
            20_270_131
        ),
        ["20261030", "20261127", "20261225", "20270129"]
    );
    assert_eq!(
        days(
            "20260130",
            "FREQ=MONTHLY;BYDAY=MO,TU,WE,TH,FR;BYSETPOS=-1",
            20_260_101,
            20_260_630
        ),
        ["20260130", "20260227", "20260331", "20260430", "20260529", "20260630"]
    );
    assert_eq!(
        days(
            "20260213",
            "FREQ=MONTHLY;BYDAY=FR;BYMONTHDAY=13",
            20_260_101,
            20_271_231
        ),
        ["20260213", "20260313", "20261113", "20270813"]
    );
}

#[test]
fn a_month_without_the_day_is_skipped() {
    assert_eq!(
        days("20260131", "FREQ=MONTHLY", 20_260_101, 20_261_130),
        ["20260131", "20260331", "20260531", "20260731", "20260831", "20261031"]
    );
    assert_eq!(
        days(
            "20260131",
            "FREQ=MONTHLY;INTERVAL=3;BYMONTHDAY=-1",
            20_260_101,
            20_270_130
        ),
        ["20260131", "20260430", "20260731", "20261031"]
    );
}

#[test]
fn a_yearly_event_keeps_its_date_or_its_weekday() {
    assert_eq!(
        days("20240229", "FREQ=YEARLY", 20_240_101, 20_361_231),
        ["20240229", "20280229", "20320229", "20360229"]
    );
    assert_eq!(
        days(
            "20201126",
            "FREQ=YEARLY;BYMONTH=11;BYDAY=4TH",
            20_250_101,
            20_281_231
        ),
        ["20251127", "20261126", "20271125", "20281123"]
    );
    assert_eq!(
        days(
            "20250101",
            "FREQ=YEARLY;BYMONTH=1,6;BYMONTHDAY=1,15",
            20_260_101,
            20_261_231
        ),
        ["20260101", "20260115", "20260601", "20260615"]
    );
    assert_eq!(
        days("19970519", "FREQ=YEARLY;BYDAY=20MO", 19_970_101, 19_991_231),
        ["19970519", "19980518", "19990517"]
    );
    assert_eq!(
        days(
            "20240101",
            "FREQ=YEARLY;BYYEARDAY=1,100,-1",
            20_240_101,
            20_250_601
        ),
        ["20240101", "20240409", "20241231", "20250101", "20250410"]
    );
}

#[test]
fn numbered_weeks_can_begin_in_the_year_before() {
    assert_eq!(
        days(
            "20240103",
            "FREQ=YEARLY;BYWEEKNO=1,-1;BYDAY=WE",
            20_240_101,
            20_271_231
        ),
        [
            "20240103", "20241225", "20250101", "20251224", "20251231", "20261230", "20270106",
            "20271229"
        ]
    );
}

#[test]
fn an_event_can_repeat_within_a_day() {
    assert_eq!(
        repeat(
            "20261224T080000",
            "FREQ=DAILY;BYHOUR=8,16;BYMINUTE=0,30",
            20_261_225,
            20_261_225
        ),
        [
            "20261225 0800",
            "20261225 0830",
            "20261225 1600",
            "20261225 1630"
        ]
    );
    assert_eq!(
        repeat(
            "20260101T060000",
            "FREQ=HOURLY;INTERVAL=8",
            20_261_225,
            20_261_225
        ),
        ["20261225 0600", "20261225 1400", "20261225 2200"]
    );
    assert_eq!(
        repeat(
            "20261224T060000",
            "FREQ=HOURLY;INTERVAL=8;COUNT=7",
            20_261_225,
            20_261_230
        ),
        [
            "20261225 0600",
            "20261225 1400",
            "20261225 2200",
            "20261226 0600"
        ]
    );
}

#[test]
fn a_repeat_shows_its_first_day_even_when_its_rule_would_not() {
    // Written on a Monday, to repeat on Tuesdays. Two calendar programs in
    // common use both keep the Monday, and count it.
    assert_eq!(
        days(
            "20261221",
            "FREQ=WEEKLY;BYDAY=TU;COUNT=3",
            20_261_201,
            20_270_201
        ),
        ["20261221", "20261222", "20261229"]
    );
}

#[test]
fn days_left_out_of_a_repeat_stay_out() {
    let body = "
        BEGIN:VEVENT
        UID:swim
        SUMMARY:Swimming
        DTSTART:20261201T180000Z
        DTEND:20261201T190000Z
        RRULE:FREQ=WEEKLY
        EXDATE:20261208T180000Z,20261215T180000Z
        EXDATE;VALUE=DATE:20261222
        EXDATE:20261229T170000Z
        END:VEVENT";
    // The last one names an hour nothing begins at, so it leaves nothing out.
    assert_eq!(
        starts(&read(body, 20_261_201, 20_270_110)),
        ["20261201 1800", "20261229 1800", "20270105 1800"]
    );
}

#[test]
fn one_showing_can_be_moved_renamed_or_called_off() {
    let body = "
        BEGIN:VEVENT
        UID:team
        SUMMARY:Team
        DTSTART:20261207T100000Z
        DTEND:20261207T110000Z
        RRULE:FREQ=WEEKLY
        END:VEVENT
        BEGIN:VEVENT
        UID:team
        RECURRENCE-ID:20261214T100000Z
        SUMMARY:Team at Anna's
        DTSTART:20261216T150000Z
        DTEND:20261216T170000Z
        END:VEVENT
        BEGIN:VEVENT
        UID:team
        RECURRENCE-ID:20261221T100000Z
        STATUS:CANCELLED
        SUMMARY:Team
        DTSTART:20261221T100000Z
        END:VEVENT
        BEGIN:VEVENT
        UID:other
        RECURRENCE-ID:20261228T100000Z
        SUMMARY:Invited to one
        DTSTART:20261228T120000Z
        END:VEVENT";
    let found = read(body, 20_261_201, 20_261_231);
    assert_eq!(
        starts(&found),
        [
            "20261207 1000",
            "20261216 1500",
            "20261228 1000",
            "20261228 1200"
        ]
    );
    assert_eq!(found[1].title, "Team at Anna's");
    assert_eq!(stamp(found[1].end), "20261216 1700");
    assert_eq!(found[3].title, "Invited to one");
}

#[test]
fn the_later_of_two_edits_to_one_showing_is_kept() {
    let edit = |sequence: i32, hour: i32| {
        format!(
            "BEGIN:VEVENT\nUID:a\nRECURRENCE-ID:20261214T100000Z\nSEQUENCE:{sequence}\n\
             DTSTART:20261214T{hour}0000Z\nEND:VEVENT\n"
        )
    };
    let series =
        "BEGIN:VEVENT\nUID:a\nDTSTART:20261207T100000Z\nRRULE:FREQ=WEEKLY;COUNT=2\nEND:VEVENT\n";
    for edits in [
        [edit(2, 14), edit(1, 12)].concat(),
        [edit(1, 12), edit(2, 14)].concat(),
    ] {
        assert_eq!(
            starts(&read(&format!("{edits}{series}"), 20_261_201, 20_261_231)),
            ["20261207 1000", "20261214 1400"]
        );
    }
}

#[test]
fn extra_days_are_added_to_a_repeat_once() {
    let body = "
        BEGIN:VEVENT
        UID:choir
        DTSTART:20261201T190000Z
        DTEND:20261201T200000Z
        RRULE:FREQ=WEEKLY;COUNT=2
        RDATE:20261208T190000Z,20261220T150000Z
        RDATE;VALUE=PERIOD:20261221T150000Z/PT3H,20261222T150000Z/20261222T153000Z
        END:VEVENT";
    let found = read(body, 20_261_201, 20_261_231);
    assert_eq!(
        starts(&found),
        [
            "20261201 1900",
            "20261208 1900",
            "20261220 1500",
            "20261221 1500",
            "20261222 1500"
        ]
    );
    let ends: Vec<String> = found.iter().map(|event| stamp(event.end)).collect();
    assert_eq!(
        ends[2..],
        ["20261220 1600", "20261221 1800", "20261222 1530"]
    );
}

#[test]
fn an_all_day_event_ends_on_its_last_day() {
    let body = "
        BEGIN:VEVENT
        UID:trip
        SUMMARY:Lisbon
        DTSTART;VALUE=DATE:20261230
        DTEND;VALUE=DATE:20270103
        END:VEVENT
        BEGIN:VEVENT
        UID:birthday
        SUMMARY:Ben
        DTSTART;VALUE=DATE:20200101
        RRULE:FREQ=YEARLY
        END:VEVENT";
    let found = read(body, 20_270_101, 20_270_101);
    assert_eq!(found.len(), 2);
    assert!(found.iter().all(|event| event.all_day));
    assert_eq!(found[0].title, "Lisbon");
    assert_eq!(found[0].start.day, day(20_261_230));
    assert_eq!(found[0].last_day(), day(20_270_102));
    assert_eq!(found[1].start.day, day(20_270_101));
    assert_eq!(found[1].last_day(), day(20_270_101));
    assert!(read(body, 20_270_103, 20_270_110).is_empty());
    assert_eq!(read(body, 20_261_201, 20_261_230).len(), 1);
}

#[test]
fn an_all_day_event_is_the_same_day_everywhere() {
    let text = calendar(
        "BEGIN:VEVENT\nUID:a\nDTSTART;VALUE=DATE:20261225\nDTEND;VALUE=DATE:20261226\nEND:VEVENT",
    );
    for offset in [-720, -300, 0, 330, 840] {
        let found = events(&text, day(20_261_201), day(20_261_231), offset).expect("a calendar");
        assert_eq!(found[0].start.day, day(20_261_225));
        assert_eq!(found[0].last_day(), day(20_261_225));
    }
}

#[test]
fn midnight_to_midnight_is_a_whole_day_when_the_file_says_so() {
    let body = "
        BEGIN:VEVENT
        UID:leave
        SUMMARY:Leave
        DTSTART:20261224T000000
        DTEND:20261226T000000
        X-MICROSOFT-CDO-ALLDAYEVENT:TRUE
        END:VEVENT
        BEGIN:VEVENT
        UID:watch
        SUMMARY:Watch
        DTSTART:20261224T000000
        DTEND:20261225T000000
        END:VEVENT";
    let found = read(body, 20_261_224, 20_261_224);
    assert_eq!(
        (
            found[0].title.as_str(),
            found[0].all_day,
            found[0].last_day()
        ),
        ("Leave", true, day(20_261_225))
    );
    assert_eq!(
        (
            found[1].title.as_str(),
            found[1].all_day,
            found[1].last_day()
        ),
        ("Watch", false, day(20_261_224))
    );
}

#[test]
fn a_party_past_midnight_is_on_both_days_and_one_that_ends_then_is_not() {
    let body = "
        BEGIN:VEVENT
        UID:a
        DTSTART:20261231T200000
        DTEND:20270101T020000
        END:VEVENT
        BEGIN:VEVENT
        UID:b
        DTSTART:20261231T200000
        DTEND:20270101T000000
        END:VEVENT
        BEGIN:VEVENT
        UID:c
        DTSTART:20270101T000000
        END:VEVENT";
    let uids = |on| -> Vec<String> {
        read(body, on, on)
            .into_iter()
            .map(|event| event.uid)
            .collect()
    };
    assert_eq!(uids(20_261_231), ["b", "a"]);
    assert_eq!(uids(20_270_101), ["a", "c"]);
}

#[test]
fn an_end_before_its_start_is_an_event_with_no_length() {
    let body = "BEGIN:VEVENT\nUID:a\nDTSTART:20261225T100000\nDTEND:20261225T090000\nEND:VEVENT";
    let found = read(body, 20_261_225, 20_261_225);
    assert_eq!(found[0].start, found[0].end);
}

#[test]
fn events_come_in_the_order_a_page_lists_them() {
    let body = "
        BEGIN:VEVENT
        UID:1
        SUMMARY:Late
        DTSTART:20261225T200000
        END:VEVENT
        BEGIN:VEVENT
        UID:2
        SUMMARY:Midnight
        DTSTART:20261225T000000
        END:VEVENT
        BEGIN:VEVENT
        UID:3
        SUMMARY:Holiday
        DTSTART;VALUE=DATE:20261225
        END:VEVENT
        BEGIN:VEVENT
        UID:4
        DTSTART:20261225T080000
        END:VEVENT";
    let titles: Vec<String> = read(body, 20_261_225, 20_261_225)
        .into_iter()
        .map(|event| event.title)
        .collect();
    assert_eq!(titles, ["Holiday", "Midnight", "No title", "Late"]);
}

#[test]
fn a_reminders_words_are_not_taken_for_the_events() {
    let body = "
        BEGIN:VEVENT
        UID:a
        SUMMARY;LANGUAGE=en:Dentist\\, Dr Hale
        LOCATION:12 High St
        DESCRIPTION:Bring the form.
        DTSTART:20261225T080000
        BEGIN:VALARM
        ACTION:DISPLAY
        DESCRIPTION:This is a reminder
        DURATION:PT5M
        END:VALARM
        END:VEVENT
        BEGIN:VTODO
        UID:b
        SUMMARY:Not an event
        DTSTART:20261225T090000
        END:VTODO";
    let found = read(body, 20_261_225, 20_261_225);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].title, "Dentist, Dr Hale");
    assert_eq!(found[0].location, "12 High St");
    assert_eq!(found[0].notes, "Bring the form.");
    assert_eq!(found[0].start, found[0].end);
}

#[test]
fn a_damaged_event_is_left_out_and_counted() {
    let text = calendar(
        "
        X-WR-CALNAME:Home\\, shared
        BEGIN:VEVENT
        UID:good
        DTSTART:20261225T080000
        END:VEVENT
        BEGIN:VEVENT
        UID:no start
        SUMMARY:Lost
        END:VEVENT
        BEGIN:VEVENT
        UID:rule
        DTSTART:20261225T080000
        RRULE:FREQ=FORTNIGHTLY
        END:VEVENT
        BEGIN:VEVENT
        UID:called off
        DTSTART:20261225T080000
        STATUS:CANCELLED
        END:VEVENT",
    );
    let calendar = crate::Calendar::read(&text).expect("a calendar");
    assert_eq!(calendar.name(), Some("Home, shared"));
    assert_eq!((calendar.len(), calendar.unreadable()), (1, 2));
    let found = calendar
        .events(day(20_261_225), day(20_261_225), &Clock::fixed(0))
        .expect("the day's events");
    assert_eq!(found.len(), 1);
}

#[test]
fn text_that_is_not_a_whole_calendar_is_refused_without_repeating_it() {
    let secret = "https://calendar.example/private-9f8e7d6c/basic.ics";
    let whole = calendar(&format!(
        "BEGIN:VEVENT\nUID:a\nDESCRIPTION:{secret}\nDTSTART:20261225\nEND:VEVENT"
    ));
    let day = day(20_261_225);
    for text in [
        String::new(),
        secret.to_owned(),
        format!("<html><a href=\"{secret}\">Sign in</a></html>"),
        whole[..whole.len() - 20].to_owned(),
        whole[..whole.len() / 2].to_owned(),
        whole.replace("END:VEVENT\r\n", ""),
    ] {
        let error = events(&text, day, day, 0).expect_err("not a whole calendar");
        assert!(!error.contains("9f8e7d6c") && !error.contains("example"));
        assert!(error.ends_with('.'));
    }
    assert_eq!(events(&whole, day, day, 0).map(|found| found.len()), Ok(1));
}
