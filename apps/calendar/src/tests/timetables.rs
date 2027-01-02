use super::*;
use timetable::{grid, pages};

const MAYA: &str = include_str!("../../fixtures/maya.csv");
const ROSTER: &str = include_str!("../../fixtures/roster.csv");
const SCHOOL: &str = include_str!("../../fixtures/school.ics");
const PLAIN: &str =
    "Monday\n8:50-9:40 Maths, Room 12\n9:40-10:30 French\n\nWed\n9-10 Swimming, Pool\n";

/// A reader at nine in the morning of the same Wednesday.
fn at_nine(metrics: DisplayMetrics) -> Reader {
    let reader = Reader::new(metrics);
    let earlier = WEDNESDAY - (2 * 60 + 20) * MINUTE_MS;
    reader.clock.set_wall(earlier, 0).expect("a real time");
    reader
}

fn with(files: &[(&str, &str, &str)]) -> Reader {
    let mut reader = at_nine(clara(TextScale::Default));
    for (title, kind, text) in files {
        reader.send(title, kind, text);
    }
    reader.start()
}

fn wednesday() -> Day {
    Day::new(2026, 12, 16).expect("a real day")
}

#[test]
fn a_week_can_be_typed_without_any_file() {
    let mut reader = at_nine(clara(TextScale::Default)).start();
    reader.tap("add-table");
    assert_eq!(reader.title(), "Add a timetable");
    reader.tap("type-one");
    assert_eq!(reader.title(), "Monday 14 December");
    reader.tap("add-entry");
    reader.type_text("8:50-9:40 Maths, Room 12");
    reader.tap("add-entry");
    reader.type_text("Art 1:20-2:10");
    let entries = &reader.table().entries;
    assert_eq!(entries.len(), 2);
    assert_eq!((entries[0].start, entries[0].end), (530, 580));
    assert_eq!(entries[0].place, "Room 12");
    assert_eq!(entries[1].start, 800);
    // The next day is offered the times of the first.
    reader.tap("later");
    assert_eq!(reader.title(), "Tuesday 15 December");
    reader.tap("add-entry");
    assert_eq!(reader.app().timetable.keyboard.text(), "08:50-09:40 ");
}

#[test]
fn a_line_that_cannot_be_used_stays_in_the_field_with_the_reason() {
    let mut reader = at_nine(clara(TextScale::Default)).start();
    reader.tap("timetable");
    reader.tap("type-one");
    reader.tap("add-entry");
    reader.type_text("Maths, Room 12");
    assert_eq!(reader.app().timetable.keyboard.text(), "Maths, Room 12");
    assert!(reader.says("Write a start and an end, such as 8:50-9:40."));
    assert!(reader.table().entries.is_empty());
}

#[test]
fn a_sent_spreadsheet_is_shown_at_once_and_deleted() {
    let reader = with(&[("Maya", "csv", MAYA)]);
    assert_eq!(reader.title(), "Maya");
    assert_eq!(reader.table().entries.len(), 29);
    assert!(reader.says("Now Science until 09:40, Lab 2. Next Science at 09:40, Lab 2."));
    let left: Vec<&String> = reader.shelf.keys().collect();
    assert_eq!(left, [kobo_inbox::MANIFEST]);
    let reader = reader.reopened();
    assert_eq!(reader.table().entries.len(), 29);
}

#[test]
fn a_file_is_kept_when_the_timetable_cannot_be_saved() {
    let mut reader = at_nine(clara(TextScale::Default));
    reader.full = true;
    reader.send("Maya", "csv", MAYA);
    let reader = reader.start();
    assert_eq!(reader.shelf.len(), 2);
    assert!(reader.says("no room to save this"));
}

#[test]
fn a_rota_asks_which_week_this_is_and_shows_the_other_one() {
    let mut reader = with(&[("Roster", "csv", ROSTER)]);
    assert!(reader.says("This week is taken as week A."));
    assert!(reader.says("Two weeks"));
    reader.tap("this-b");
    reader.tap_action(ActionId::BACK);
    assert_eq!(reader.title(), "Roster, week B");
    assert!(reader.says("Next Training at 10:00, Seminar room."));
    reader.tap("other");
    assert_eq!(reader.title(), "Roster, week A");
    reader.tap(screens::PAGE_PREVIOUS);
    assert_eq!(reader.title(), "Roster, week B");
}

#[test]
fn the_same_file_sent_again_keeps_the_owners_name_for_the_week() {
    let mut reader = with(&[("Roster", "csv", ROSTER)]);
    reader.tap("this-b");
    reader.send("roster", "csv", &ROSTER.replace("Clinic", "Surgery"));
    reader.tap("calendars");
    reader.tap("add-table");
    reader.tap("look");
    assert_eq!(reader.tables().len(), 1);
    assert_eq!(reader.table().turn(wednesday(), 0), Turn::B);
    assert!(reader
        .table()
        .entries
        .iter()
        .any(|entry| entry.title == "Surgery"));
}

#[test]
fn an_entry_can_be_corrected_moved_and_removed() {
    let mut reader = with(&[("Maya", "csv", MAYA)]);
    reader.tap(&grid::day_name(0));
    assert_eq!(reader.title(), "Monday 14 December");
    reader.tap(&pages::entry_name(0));
    reader.tap("what");
    reader.type_text("Further maths");
    assert_eq!(reader.title(), "Further maths");
    reader.tap("when");
    assert_eq!(reader.app().timetable.keyboard.text(), "08:50-09:40");
    reader.type_text("7:50-8:40");
    reader.tap(&pages::weekday_name(4));
    let entry = reader.app().timetable.open_entry().expect("the same entry");
    assert_eq!(
        (entry.day, entry.start, entry.title.as_str()),
        (4, 470, "Further maths")
    );
    reader.tap("remove");
    assert!(reader.says("Remove Further maths?"));
    reader.tap("remove-now");
    assert_eq!(reader.table().entries.len(), 28);
    assert_eq!(reader.title(), "Monday 14 December");
    reader.tap_action(ActionId::BACK);
    assert_eq!(reader.title(), "Maya");
}

#[test]
fn the_page_is_drawn_again_only_when_something_begins_or_ends() {
    let mut reader = with(&[("Maya", "csv", MAYA)]);
    let before = reader.screens;
    reader.wait(39);
    assert_eq!(reader.screens, before);
    reader.wait(1);
    assert_eq!(reader.screens, before + 1);
    // Break is on from half past ten.
    reader.wait(50);
    assert_eq!(reader.screens, before + 2);
    assert!(reader.says("Next English at 10:50, Room 7."));
}

#[test]
fn the_page_of_a_day_has_the_timetable_under_its_events() {
    let mut reader = with(&[("family", "ics", FAMILY)]);
    let events = reader.pictures();
    let today = |reader: &Reader| {
        let nodes = reader.screen().nodes.iter();
        nodes
            .filter_map(|node| match node {
                Node::Picture { links, .. } => Some(links.iter().map(|link| link.action)),
                _ => None,
            })
            .flatten()
            .collect::<Vec<ActionId>>()
    };
    let lessons = diary::lessons_action(1);
    assert!(events > 2 && !today(&reader).contains(&lessons));
    reader.send("Maya", "csv", MAYA);
    reader.tap("calendars");
    reader.tap("add");
    reader.tap("look");
    assert_eq!(reader.title(), "Maya");
    reader.tap("today");
    let actions = today(&reader);
    let at = |action| actions.iter().position(|one| *one == action);
    let last_event = at(diary::event_action(3)).expect("the last event");
    assert_eq!(at(lessons), Some(last_event + 1));
    // A tap goes to that day of the timetable, and back comes back here.
    reader.tap_action(lessons);
    assert_eq!(reader.title(), "Wednesday 16 December");
    assert!(reader.says("Now, 08:50 to 09:40, Lab 2"));
    let mut reader = reader.reopened();
    assert!(reader.says("Now, 08:50 to 09:40, Lab 2"));
    reader.tap_action(ActionId::BACK);
    assert!(today(&reader).contains(&lessons));
    // It can be kept off the page.
    reader.tap("timetable");
    reader.tap("this-table");
    reader.tap("with-day");
    reader.tap("today");
    assert!(!today(&reader).contains(&lessons));
}

#[test]
fn a_reader_with_only_a_timetable_has_a_page_for_today() {
    let mut reader = with(&[("Maya", "csv", MAYA)]);
    reader.tap("today");
    assert_eq!(reader.title(), "Wednesday 16 December");
    assert!(reader.pictures() > 1);
    assert!(!reader.says("No calendars yet"));
    // A lesson that ends is marked no longer.
    let before = reader.screens;
    reader.wait(39);
    assert_eq!(reader.screens, before);
    reader.wait(1);
    assert_eq!(reader.screens, before + 1);
    reader.tap("month");
    assert!(reader.says("No calendars yet."));
}

#[test]
fn a_text_file_is_told_apart_by_what_is_in_it() {
    let reader = with(&[("Maya", "txt", PLAIN)]);
    assert_eq!(reader.title(), "Maya");
    assert_eq!(reader.table().entries.len(), 3);
    assert!(reader.says("Now Swimming until 10:00, Pool."));

    let reader = with(&[("Roster", "txt", ROSTER)]);
    assert_eq!(reader.table().entries.len(), 9);

    let reader = with(&[("links", "txt", LINKS)]);
    assert_eq!(reader.app().book.sources.len(), 2);
    assert!(reader.tables().is_empty());

    let reader = with(&[("letter", "txt", "Dear parents,\nthe trip is on Monday.\n")]);
    assert!(reader.says("letter has no calendar links and no timetable in it."));
    assert!(reader.tables().is_empty() && reader.app().book.sources.is_empty());
    assert_eq!(reader.shelf.len(), 1);

    let reader = with(&[("letter", "csv", "Dear parents,\nthe trip is on Monday.\n")]);
    assert!(reader.says("letter: The first line has to name the columns"));
}

#[test]
fn a_link_with_times_in_it_never_becomes_a_line_of_a_timetable() {
    let text = "Monday\nTerm https://calendar.example/private-9-10/hush.ics\n9-10 Maths\n";
    let mut reader = with(&[("calendars", "txt", text)]);
    assert!(reader.tables().is_empty());
    assert_eq!(reader.app().book.sources.len(), 1);
    reader.tap("week");
    reader.tap("calendars");
    assert!(!reader.said.contains("hush"));
}

#[test]
fn a_timetable_file_does_not_hide_what_was_wrong_with_the_one_before() {
    let reader = with(&[("holiday", "ics", "A letter."), ("Maya", "csv", MAYA)]);
    assert_eq!(reader.title(), "Calendars and timetables");
    assert!(reader.says("holiday: This is not a calendar file. Maya: 29 entries."));
}

#[test]
fn a_calendar_that_repeats_a_week_offers_a_timetable_of_it() {
    let mut reader = with(&[("Year 8", "ics", SCHOOL)]);
    reader.tap("calendars");
    reader.tap("calendar-1");
    assert!(reader.says("Make a timetable of its week"));
    reader.tap("make-table");
    assert_eq!(reader.title(), "Year 8");
    assert!(reader.says("Two weeks take turns in it."));
    let entries = reader.table().entries.len();
    assert!(entries > 10);
    // Its events are on the page of a day already.
    assert!(reader.table().apart);
    reader.tap("name");
    reader.type_text("Maya");
    reader.tap("calendars");
    reader.tap("calendar-1");
    assert!(reader.says("Bring its timetable up to date"));
    reader.tap("make-table");
    assert_eq!(reader.tables().len(), 1);
    assert_eq!(reader.table().name, "Maya");
    assert_eq!(reader.table().entries.len(), entries);
}

#[test]
fn a_calendar_of_single_events_offers_no_timetable() {
    let one = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:1\r\nDTSTART:20261218T090000\r\nDTEND:20261218T100000\r\nSUMMARY:Trip\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
    let mut reader = with(&[("trips", "ics", one)]);
    reader.tap("calendars");
    reader.tap("calendar-1");
    assert!(reader.says("Show in Calendar"));
    assert!(!reader.says("timetable of its week"));
}

#[test]
fn the_page_keys_turn_through_every_week_of_every_timetable() {
    let mut reader = with(&[("Maya", "csv", MAYA), ("Roster", "csv", ROSTER)]);
    reader.tap("timetable");
    assert_eq!(reader.title(), "Roster, week A");
    for title in ["Maya", "Maya"] {
        reader.tap(screens::PAGE_PREVIOUS);
        assert_eq!(reader.title(), title);
    }
    for title in ["Roster, week A", "Roster, week B", "Roster, week B"] {
        reader.tap(screens::PAGE_NEXT);
        assert_eq!(reader.title(), title);
    }
}

#[test]
fn the_next_morning_opens_on_the_week_and_not_on_yesterdays_day() {
    let mut reader = with(&[("Maya", "csv", MAYA)]);
    reader.tap(&grid::day_name(2));
    reader.tap("later");
    assert_eq!(reader.title(), "Thursday 17 December");
    let reader = reader.reopened();
    assert_eq!(reader.title(), "Thursday 17 December");
    reader
        .clock
        .advance(Duration::from_secs(24 * 3600))
        .expect("a later time");
    let reader = reader.reopened();
    assert_eq!(reader.title(), "Maya");
}

#[test]
fn a_timetable_is_named_shown_and_removed() {
    let mut reader = with(&[("Maya", "csv", MAYA), ("Roster", "csv", ROSTER)]);
    reader.tap("calendars");
    assert!(reader.says("Timetable, 9 entries, two weeks, on show"));
    reader.tap(&pages::table_name(1));
    reader.tap("name");
    reader.type_text("Year 8");
    reader.tap("show");
    assert_eq!(reader.title(), "Year 8");
    reader.tap("calendars");
    reader.tap(&pages::table_name(2));
    reader.tap("remove");
    assert!(reader.says("Remove Roster?"));
    reader.tap("remove-now");
    assert_eq!(reader.tables().len(), 1);
    // A second one typed here is asked for its name first.
    reader.tap("add-table");
    reader.tap("type-one");
    reader.type_text("Work");
    assert_eq!(reader.title(), "Work, Monday 14 December");
}

#[test]
fn every_timetable_screen_fits_at_every_text_size() {
    for scale in TextScale::STEPS {
        let mut reader = at_nine(clara(scale)).start();
        reader.tap("timetable");
        for _ in 0..5 {
            reader.assert_fits();
            reader.tap(screens::PAGE_NEXT);
        }
        reader.tap("timetable");
        reader.tap("type-one");
        reader.assert_fits();
        reader.tap("timetable");
        reader.assert_fits();

        let mut reader = at_nine(clara(scale));
        reader.send("family", "ics", FAMILY);
        reader.send("Maya", "csv", MAYA);
        reader.send("Roster", "csv", ROSTER);
        let mut reader = reader.start();
        reader.assert_fits();
        for name in [
            "today",
            "later",
            "calendars",
            "table-1",
            "remove",
            "keep",
            "timetable",
            "other",
            "column-2",
            "later",
            "entry-3",
            "remove",
            "keep",
            "timetable",
            "this-table",
            "calendars",
            "calendar-1",
            "make-table",
        ] {
            reader.tap(name);
            reader.assert_fits();
            for _ in 0..2 {
                if name != "remove" && name != "timetable" {
                    reader.tap(screens::PAGE_NEXT);
                    reader.assert_fits();
                }
            }
        }
    }
}

#[test]
fn the_names_at_the_foot_all_fit_at_every_text_size() {
    let _ = Reader::new(clara(TextScale::Default)).start();
    for scale in TextScale::STEPS {
        let labels = Tab::ALL.map(Tab::label);
        assert!(clara(scale).nav_labels_fit(&labels), "{scale:?}");
    }
}
