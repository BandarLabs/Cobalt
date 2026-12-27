//! Reading a library: looking titles up, following links, coming back.

use super::*;

/// Reference with the library that comes with it open.
fn with_knots() -> Bench {
    let mut bench = new();
    bench.tap_row("Knots");
    bench
}

#[test]
fn an_article_is_found_by_the_beginning_of_its_title() {
    let mut bench = with_knots();
    bench.look_up("bowl");
    assert_eq!(
        bench.titles(),
        ["Bowline", "Bowline hitch", "Bowline knot"],
        "other names of an article are listed as well"
    );
    bench.tap_row("Bowline knot");
    assert_eq!(bench.reading(), Some("Bowline"));
}

#[test]
fn a_word_inside_a_title_is_found_when_nothing_begins_with_it() {
    let mut bench = with_knots();
    bench.look_up("half-hitches");
    let titles = bench.titles();
    assert!(
        titles.iter().any(|title| title == "Two half-hitches"),
        "{titles:?}"
    );
    bench.tap_row("Two half-hitches");
    assert_eq!(bench.reading(), Some("Two half-hitches"));
    bench.back();
    assert!(!bench.titles().is_empty(), "Back returns to what was found");
}

#[test]
fn back_retraces_the_links_and_then_returns_to_the_list() {
    let mut bench = with_knots();
    bench.look_up("anchor bend");
    bench.tap_row("Anchor bend");
    assert_eq!(bench.reading(), Some("Anchor bend"));
    bench.follow();
    let second = bench.reading().map(str::to_owned);
    assert_eq!(second.as_deref(), Some("Fisherman's knot"));
    bench.follow();
    assert_ne!(bench.reading().map(str::to_owned), second);
    bench.back();
    assert_eq!(bench.reading().map(str::to_owned), second);
    bench.back();
    assert_eq!(bench.reading(), Some("Anchor bend"));
    assert!(bench.awake.is_empty(), "Reference lets the reader sleep");
    bench.back();
    assert_eq!(bench.reading(), None);
    assert!(bench.titles().iter().any(|title| title == "Anchor bend"));
}

#[test]
fn an_article_is_open_at_the_same_page_after_the_reader_is_switched_off() {
    let mut bench = with_knots();
    bench.tap("front");
    assert_eq!(bench.reading(), Some("Knot"));
    for _ in 0..4 {
        bench.turn(true);
    }
    let at = bench.at();
    assert_ne!(at, Some(0));
    let mut bench = bench.reopened(&WORDS);
    assert_eq!(bench.reading(), Some("Knot"));
    assert_eq!(bench.at(), at);
    bench.back();
    bench.tap("tab-recent");
    assert_eq!(bench.titles(), ["Knot"]);
    bench.tap_row("Knot");
    assert_eq!(bench.at(), at, "and from the list of articles read lately");
}

#[test]
fn a_library_is_read_a_part_at_a_time_and_stays_where_it_was_put() {
    let kept = Kept::sent(&[("Knots", KNOTS.bytes)]);
    let before = kept.shelf.clone();
    let mut bench = Bench::open(&WORDS, kept, CLARA_BW_METRICS);
    assert_eq!(
        bench.titles(),
        ["Knots", "Knots", "The Kobo application SDK"],
        "the file, then the samples"
    );
    bench.tap("pack-0");
    bench.tap("front");
    assert_eq!(bench.reading(), Some("Knot"));
    bench.back();
    bench.look_up("prusik");
    bench.tap_row("Prusik");
    assert_eq!(bench.reading(), Some("Prusik"));
    assert!(
        (bench.longest_read as usize) < KNOTS.bytes.len() / 2,
        "{} bytes were asked for at once",
        bench.longest_read
    );
    assert_eq!(bench.kept.shelf, before);
}

#[test]
fn a_library_that_is_sent_again_opens_at_the_same_article() {
    let mut bench = Bench::open(
        &WORDS,
        Kept::sent(&[("Knots", KNOTS.bytes)]),
        CLARA_BW_METRICS,
    );
    bench.tap("pack-0");
    bench.look_up("reef");
    bench.tap_row("Reef knot");
    let mut kept = Kept::sent(&[("Another", &[0]), ("Knots", KNOTS.bytes)]);
    kept.store = bench.kept.store;
    let bench = Bench::open(&WORDS, kept, CLARA_BW_METRICS);
    assert_eq!(bench.reading(), Some("Reef knot"));
}

#[test]
fn a_damaged_file_is_named_and_the_others_still_open() {
    let mut cut = KNOTS.bytes.to_vec();
    cut.truncate(KNOTS.bytes.len() - 500);
    let mut flipped = KNOTS.bytes.to_vec();
    flipped[20] ^= 0xff;
    let kept = Kept::sent(&[
        ("Cut short", &cut),
        ("Changed", &flipped),
        ("Empty", &[]),
        ("Whole", KNOTS.bytes),
    ]);
    let mut bench = Bench::open(&WORDS, kept, CLARA_BW_METRICS);
    for (row, title) in [
        ("pack-0", "Cut short"),
        ("pack-1", "Changed"),
        ("pack-2", "Empty"),
    ] {
        bench.tap(row);
        assert!(
            bench.says(title) && bench.says("could not be opened"),
            "{title}"
        );
        assert_eq!(bench.reading(), None);
    }
    bench.tap("pack-3");
    bench.tap("front");
    assert_eq!(bench.reading(), Some("Knot"));
}

#[test]
fn damage_in_the_middle_of_a_file_costs_only_what_was_there() {
    // The first articles come straight after the header.
    let mut holed = KNOTS.bytes.to_vec();
    for byte in &mut holed[200..400] {
        *byte = 0;
    }
    let mut bench = Bench::open(&WORDS, Kept::sent(&[("Knots", &holed)]), CLARA_BW_METRICS);
    bench.tap("pack-0");
    bench.look_up("anchor bend");
    bench.tap_row("Anchor bend");
    assert_eq!(bench.reading(), None);
    assert!(bench.says("could not be read"));
    bench.look_up("zeppelin bend");
    bench.tap_row("Zeppelin bend");
    assert_eq!(bench.reading(), Some("Zeppelin bend"));
}

#[test]
fn what_an_earlier_version_saved_is_read_as_far_as_it_goes() {
    let mut kept = Kept::default();
    kept.store.insert(
        "here.v1".to_owned(),
        b"file\t\nlibrary\tKnots\ntab\t1\nreading\t4\tBowline\n".to_vec(),
    );
    kept.store
        .insert("places.v1".to_owned(), b"\xff\xfe not a record".to_vec());
    let bench = Bench::open(&WORDS, kept, CLARA_BW_METRICS);
    assert_eq!(bench.reading(), Some("Bowline"));
    assert_eq!(bench.at(), Some(0));
}

#[test]
fn a_library_is_removed_only_after_being_asked() {
    let kept = Kept::sent(&[("Knots", KNOTS.bytes)]);
    let mut bench = Bench::open(&WORDS, kept, CLARA_BW_METRICS);
    bench.tap("pack-0");
    bench.tap("about");
    assert!(bench.says("CC BY-SA 4.0"), "the licence is on the reader");
    bench.tap("remove");
    bench.tap("keep");
    assert_eq!(bench.kept.shelf.len(), 2);
    bench.tap("remove");
    bench.tap("really-remove");
    assert_eq!(bench.kept.shelf.len(), 1, "only the list is left");
    assert_eq!(bench.titles().len(), 2, "and the samples");
}

#[test]
fn the_list_of_every_title_is_turned_from_its_first_to_its_last() {
    let mut bench = with_knots();
    bench.tap("tab-letters");
    bench.tap("letter-0");
    let mut seen = 0;
    loop {
        let titles = bench.titles();
        let place = format!("Titles {} to {} of 279.", seen + 1, seen + titles.len());
        assert!(bench.says(&place), "{place}");
        seen += titles.len();
        bench.tap_row(&titles[0]);
        assert!(bench.reading().is_some(), "{}", titles[0]);
        bench.back();
        assert_eq!(bench.titles(), titles, "Back returns to the same page");
        bench.turn(true);
        if bench.titles() == titles {
            break;
        }
    }
    assert_eq!(seen, 279);
}

#[test]
fn a_search_with_more_titles_than_a_page_holds_says_that_more_follow() {
    let mut bench = with_knots();
    bench.look_up("s");
    let first = bench.titles().len();
    assert!(bench.says(&format!("Titles 1 to {first}. More on the next page.")));
    bench.turn(true);
    assert!(bench.says(&format!("Titles {} to ", first + 1)));
    bench.turn(false);
    assert!(bench.says("Titles 1 to "));
    bench.back();
    bench.look_up("bowl");
    assert!(!bench.says("Titles 1 to "), "all of them are on the page");
}
