//! Reference from the first screen to the last, on a shelf held in memory.

use super::*;
use kobo_library_host::reader::bench::{assert_every_screen_fits, Bench, Kept};
use kobo_sdk::{DisplayMetrics, TextScale, CLARA_BW_METRICS};

mod libraries;
mod manuals;

fn new() -> Bench {
    Bench::open(&WORDS, Kept::default(), CLARA_BW_METRICS)
}

#[test]
fn with_nothing_sent_it_says_what_to_send_and_has_something_of_each_to_read() {
    let bench = new();
    // The hyphens of a command are drawn as the kind no line is broken at.
    assert!(bench.says("kobo send FILE \u{2011}\u{2011}to reference"));
    assert!(bench.says("kobo send FOLDER \u{2011}\u{2011}to reference"));
    assert_eq!(bench.titles(), ["Knots", "The Kobo application SDK"]);
}

#[test]
fn libraries_and_manuals_stand_on_one_shelf_and_open_each_in_its_own_way() {
    let kept = Kept::sent(&[
        ("Handbook", SDK.bytes),
        ("Rope work", KNOTS.bytes),
        ("Damaged", b"COBLIB1\n"),
    ]);
    let mut bench = Bench::open(&WORDS, kept, CLARA_BW_METRICS);
    assert_eq!(
        bench.titles(),
        [
            "Handbook",
            "Rope work",
            "Damaged",
            "Knots",
            "The Kobo application SDK"
        ],
        "what was sent comes before what was there"
    );
    assert!(bench.says("Manual, 51 KB") && bench.says("Library, 92 KB"));
    bench.assert_fits();
    bench.tap_row("Handbook");
    assert!(bench.says("Contents") && bench.titles().len() > 3);
    bench.back();
    bench.tap_row("Rope work");
    assert!(bench.says("Find an article") && !bench.says("Contents"));
    bench.back();
    bench.tap_row("Damaged");
    assert!(bench.says("could not be opened"));
}

#[test]
fn a_library_and_a_manual_of_one_title_keep_their_places_apart() {
    let title = SDK.title;
    let kept = Kept::sent(&[(title, KNOTS.bytes), (title, SDK.bytes)]);
    let mut bench = Bench::open(&WORDS, kept, CLARA_BW_METRICS);
    bench.tap("pack-1");
    bench.look_up("cover sensor");
    bench.tap_row("The cover sensor");
    // Both are sent again, and every file has another name.
    let mut kept = Kept::sent(&[("Other", &[0]), (title, KNOTS.bytes), (title, SDK.bytes)]);
    kept.store = bench.kept.store;
    let bench = Bench::open(&WORDS, kept, CLARA_BW_METRICS);
    assert_eq!(bench.reading(), Some("10. Hardware"));
}

#[test]
fn the_sample_that_was_open_is_the_one_opened_again() {
    for (title, page) in [
        ("Knots", "Bowline"),
        ("The Kobo application SDK", "10. Hardware"),
    ] {
        let mut bench = new();
        bench.tap_row(title);
        bench.look_up(page);
        bench.tap_row(page);
        let mut bench = bench.reopened(&WORDS);
        assert_eq!(bench.reading(), Some(page));
        bench.back();
        bench.back();
        assert_eq!(bench.titles().len(), 2, "Back leads to the shelf");
    }
}

#[test]
fn going_from_a_manual_to_a_library_lets_the_reader_sleep() {
    let mut bench = new();
    bench.tap_row("The Kobo application SDK");
    bench.tap_row("The Kobo application SDK");
    assert_eq!(bench.awake, [900]);
    bench.back();
    bench.back();
    bench.tap_row("Knots");
    assert!(!bench.says("Keep the reader awake"));
    bench.tap("about");
    assert!(!bench.says("Keep the reader awake"));
    bench.back();
    bench.tap("front");
    bench.turn(true);
    assert_eq!(bench.awake, [900, 1], "an article asks for nothing");
    assert!(!bench.wait());
}

/// The panels of every supported reader, at the ordinary text size and at the
/// largest.
fn panels() -> Vec<DisplayMetrics> {
    let mut panels: Vec<(i32, i32, i32)> = kobo_profile::SUPPORTED_PROFILES
        .iter()
        .map(|profile| {
            (
                i32::try_from(profile.width).expect("a width"),
                i32::try_from(profile.height).expect("a height"),
                i32::from(profile.pixels_per_inch),
            )
        })
        .collect();
    panels.sort_unstable();
    panels.dedup();
    panels
        .into_iter()
        .flat_map(|(width, height, density)| {
            [TextScale::Default, TextScale::Largest]
                .map(|scale| DisplayMetrics::for_panel(width, height, density, scale))
        })
        .collect()
}

#[test]
fn every_screen_of_a_library_fits_the_supported_panels() {
    for metrics in panels() {
        assert_every_screen_fits(&WORDS, metrics, &KNOTS, "knot");
    }
}

#[test]
fn every_screen_of_a_manual_fits_the_supported_panels() {
    for metrics in panels() {
        assert_every_screen_fits(&WORDS, metrics, &SDK, "the");
    }
}
