//! Reading a manual: its contents, its headings, its code, and staying awake.

use super::*;
use kobo_sdk::{DenyReason, Lifecycle};

/// Reference with the manual that comes with it open.
fn with_sdk() -> Bench {
    let mut bench = new();
    bench.tap_row("The Kobo application SDK");
    bench
}

#[test]
fn a_manual_opens_on_its_contents_and_a_chapter_lists_its_sections() {
    let mut bench = with_sdk();
    assert_eq!(bench.titles()[0], "The Kobo application SDK");
    bench.tap_row("1. The shape of an application");
    assert_eq!(
        bench.titles(),
        [
            "1. The shape of an application",
            "Declarative, not retained",
            "Portrait and landscape",
            "Actions are names",
        ]
    );
    bench.tap_row("Actions are names");
    assert_eq!(bench.reading(), Some("1. The shape of an application"));
    assert_ne!(bench.at(), Some(0), "it opens at the section");
    bench.back();
    assert_eq!(bench.titles().len(), 4, "Back returns to the chapter");
    bench.back();
    assert_eq!(bench.titles()[0], "The Kobo application SDK");
}

#[test]
fn a_heading_is_found_and_says_which_page_it_is_in() {
    let mut bench = with_sdk();
    bench.look_up("cover sensor");
    assert_eq!(bench.titles(), ["The cover sensor"]);
    assert!(bench.says("10. Hardware"));
    bench.tap_row("The cover sensor");
    assert_eq!(bench.reading(), Some("10. Hardware"));
    assert_ne!(bench.at(), Some(0));
}

#[test]
fn turning_past_the_end_of_a_page_goes_to_the_next_and_back_again() {
    let mut bench = with_sdk();
    bench.tap_row("The Kobo application SDK");
    let first = bench.reading().map(str::to_owned);
    assert_eq!(first.as_deref(), Some("The Kobo application SDK"));
    let mut turns = 0;
    while bench.reading().map(str::to_owned) == first {
        bench.turn(true);
        turns += 1;
        assert!(turns < 20, "the page never ends");
    }
    assert_eq!(bench.reading(), Some("0. Your own application, end to end"));
    assert_eq!(bench.at(), Some(0));
    bench.turn(false);
    assert_eq!(bench.reading().map(str::to_owned), first);
    assert!(
        turns == 1 || bench.at() != Some(0),
        "turning back arrives at the end of the page before"
    );
}

#[test]
fn the_page_beside_the_keyboard_is_there_after_the_reader_was_switched_off() {
    let mut bench = with_sdk();
    bench.look_up("5. work");
    bench.tap_row("5. Work that takes time");
    for _ in 0..3 {
        bench.turn(true);
    }
    let at = bench.at();
    let mut bench = bench.reopened(&WORDS);
    assert_eq!(bench.reading(), Some("5. Work that takes time"));
    assert_eq!(bench.at(), at);
    bench.back();
    bench.tap("tab-recent");
    assert_eq!(bench.titles(), ["5. Work that takes time"]);
}

#[test]
fn an_open_page_keeps_the_reader_awake_and_a_list_does_not() {
    let mut bench = with_sdk();
    assert!(bench.awake.is_empty(), "the contents are not a page");
    bench.tap_row("The Kobo application SDK");
    assert_eq!(bench.awake, [900]);
    bench.turn(true);
    assert_eq!(bench.awake, [900], "a turn is covered by what was asked");
    assert!(bench.wait());
    assert_eq!(bench.awake, [900, 900], "and it is asked again in time");
    bench.awake.clear();
    bench.back();
    // A second, and not a release, which would have the owner asked again
    // for the next page.
    assert_eq!(bench.awake, [1]);
    assert!(!bench.wait(), "nothing more is asked from a list");
    bench.tap_row("The Kobo application SDK");
    bench.awake.clear();
    bench.put(Lifecycle::Background);
    assert_eq!(bench.awake, [0]);
    assert!(!bench.wait());
    bench.put(Lifecycle::Foreground);
    assert_eq!(bench.awake, [0, 900]);
}

#[test]
fn a_page_nobody_has_touched_for_ten_hours_lets_the_reader_sleep() {
    let mut bench = with_sdk();
    bench.tap_row("The Kobo application SDK");
    let mut waits = 0;
    while bench.wait() {
        waits += 1;
        assert!(waits < 1000, "it never stops asking");
    }
    assert_eq!(bench.awake.len(), 121, "five minutes apart for ten hours");
    bench.turn(true);
    assert_eq!(bench.awake.len(), 122, "a touch begins again");
}

#[test]
fn keeping_the_reader_awake_can_be_turned_off_and_stays_off() {
    let mut bench = with_sdk();
    bench.tap("about");
    assert!(bench.says("This uses more battery."));
    bench.tap("awake");
    assert!(!bench.says("This uses more battery."));
    bench.assert_fits();
    bench.back();
    bench.awake.clear();
    bench.tap_row("The Kobo application SDK");
    bench.turn(true);
    assert!(bench.awake.is_empty());
    let mut bench = bench.reopened(&WORDS);
    assert!(bench.reading().is_some() && bench.awake.is_empty());
    bench.back();
    bench.tap("about");
    bench.tap("awake");
    bench.back();
    bench.awake.clear();
    bench.tap_row("The Kobo application SDK");
    assert_eq!(bench.awake, [900]);
}

#[test]
fn a_reader_that_may_not_stay_awake_says_why() {
    for (reason, words) in [
        (DenyReason::WithheldForBattery, "The battery is low"),
        (DenyReason::PolicyRejected, "Auto-sleep stays on"),
        (DenyReason::Unsupported, "cannot be kept awake"),
    ] {
        let mut bench = with_sdk();
        bench.refuses = Some(reason);
        bench.tap_row("The Kobo application SDK");
        assert!(bench.reading().is_some(), "the page opens all the same");
        bench.back();
        bench.tap("about");
        assert!(bench.says(words), "{words}");
        bench.assert_fits();
    }
}

#[test]
fn a_long_line_of_code_shows_where_it_was_broken() {
    let mut bench = with_sdk();
    bench.look_up("0. your");
    bench.tap_row("0. Your own application, end to end");
    let mut marked = false;
    for _ in 0..12 {
        marked |= bench.says("\u{21b3} ");
        bench.turn(true);
    }
    assert!(marked, "one of its listings is wider than the page");
    // A size up moves the words, and the page is still there.
    let mut bench = with_sdk();
    bench.look_up("0. your");
    bench.tap_row("0. Your own application, end to end");
    bench.turn(true);
    bench.tap("reader-larger");
    assert_eq!(bench.reading(), Some("0. Your own application, end to end"));
    bench.assert_fits();
}

#[test]
fn every_page_of_the_sample_can_be_turned_through() {
    let mut bench = with_sdk();
    bench.tap_row("The Kobo application SDK");
    let mut pages = vec![bench.reading().map(str::to_owned)];
    for _ in 0..600 {
        bench.turn(true);
        let now = bench.reading().map(str::to_owned);
        if pages.last() != Some(&now) {
            pages.push(now);
        }
    }
    assert_eq!(pages.len(), 16, "{pages:?}");
}
