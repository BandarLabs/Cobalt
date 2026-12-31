//! The controls of the book across the top of the drawn library, and the
//! covers it keeps.
use super::super::{Place, LIBRARY_BACK};
use super::*;

const ID: &str = "0/Audiobooks/Dracula.m4b";

/// A library with one book on the go: twenty minutes into an hour, heard at
/// `heard`, and not loaded.
fn listening(heard: u64) -> Audiobook {
    Audiobook {
        library: Some(vec![Book {
            id: ID.to_owned(),
            title: "Dracula".to_owned(),
            ..Book::default()
        }]),
        pages: vec![vec![0]],
        places: vec![Place {
            id: ID.to_owned(),
            position_ms: 1_200_000,
            duration_ms: 3_600_000,
            last_played: heard,
            ..Place::default()
        }],
        ..Audiobook::default()
    }
}

fn png(side: u32) -> Vec<u8> {
    let grey: Vec<u8> = (0..side * side)
        .map(|nth| (nth.wrapping_mul(2_654_435_761) >> 24) as u8)
        .collect();
    kobo_image::encode_png_grey(side, side, &grey).expect("a picture")
}

#[test]
fn a_book_that_is_not_loaded_carries_on_from_where_the_line_was_tapped() {
    let runner = kobo_sdk::AppRunner::new(Audiobook::default());
    let mut context = runner.context();
    let mut app = listening(1);
    assert!(app.on_lead_action(&mut context, action_id(FORWARD)));
    assert_eq!(app.where_in(ID), Some((1_230_000, 3_600_000)));
    assert!(app.on_lead_action(&mut context, action_id(BACK)));
    assert_eq!(app.where_in(ID), Some((1_200_000, 3_600_000)));
    // The middle of the first and of the last step, and so never the end.
    assert!(app.on_lead_action(&mut context, action_id(&seek_action(0))));
    assert_eq!(app.where_in(ID), Some((37_500, 3_600_000)));
    assert!(app.on_lead_action(&mut context, action_id(BACK)));
    assert!(app.on_lead_action(&mut context, action_id(BACK)));
    assert_eq!(app.where_in(ID), Some((0, 3_600_000)));
    let last = seek_action(SEEK_STEPS - 1);
    assert!(app.on_lead_action(&mut context, action_id(&last)));
    assert_eq!(app.where_in(ID), Some((3_562_500, 3_600_000)));
    assert!(app.on_lead_action(&mut context, action_id(FORWARD)));
    assert!(app.on_lead_action(&mut context, action_id(FORWARD)));
    assert_eq!(app.where_in(ID), Some((3_599_999, 3_600_000)));
    assert_eq!(app.stage, Stage::Library, "nothing was opened by it");
}

#[test]
fn play_on_the_page_opens_the_book_and_other_taps_are_left_alone() {
    let runner = kobo_sdk::AppRunner::new(Audiobook::default());
    let mut context = runner.context();
    let mut app = listening(1);
    assert!(!app.on_lead_action(&mut context, action_id(LIBRARY_BACK)));
    assert!(!app.on_lead_action(&mut context, action_id(&play_action(0))));
    assert!(app.on_lead_action(&mut context, action_id(TOGGLE)));
    assert_eq!(app.stage, Stage::Player);
    assert!(app.is_playing(ID));
}

#[test]
fn a_control_with_no_book_behind_it_does_nothing() {
    let runner = kobo_sdk::AppRunner::new(Audiobook::default());
    let mut context = runner.context();
    let mut app = Audiobook {
        library: Some(Vec::new()),
        ..Audiobook::default()
    };
    assert!(app.on_lead_action(&mut context, action_id(TOGGLE)));
    assert_eq!(app.stage, Stage::Library);
    assert!(app.player.is_none());
}

#[test]
fn a_cover_is_still_there_after_the_player_and_after_a_restart() {
    let runner = kobo_sdk::AppRunner::new(Audiobook::default());
    let mut context = runner.context();
    let mut app = listening(1);
    app.keep_art(&mut context, ID, &png(200));
    app.reset();
    assert_eq!(app.shelf.art[ID].width, 200);

    let mut again = listening(1);
    assert!(again.art_loaded(&context, &art_key(ID), Some(&png(200))));
    assert_eq!(again.shelf.art[ID].width, 200);
    // One for a book that has gone is taken and dropped.
    assert!(again.art_loaded(&context, "art-00000000", Some(&png(200))));
    assert_eq!(again.shelf.art.len(), 1);
    assert!(!again.art_loaded(&context, "places", None));
}

#[test]
fn a_cover_too_large_for_the_store_is_kept_smaller() {
    let large = png(900);
    assert!(large.len() > kobo_sdk::MAX_STORE_VALUE);
    let (shown, picture) = cover(&large, false).expect("a cover");
    assert_eq!((shown.width, shown.height), (ART_SIDE, ART_SIDE));
    let kept = to_keep(&large, &picture).expect("one that fits");
    assert!(kept.len() <= kobo_sdk::MAX_STORE_VALUE);
    let (width, _) = kobo_image::size(&kept).expect("a picture");
    assert!(width >= 240, "{width}");
    assert!(cover(b"not a picture", false).is_none());
}

#[test]
fn only_the_covers_of_the_books_heard_last_are_kept() {
    let runner = kobo_sdk::AppRunner::new(Audiobook::default());
    let mut context = runner.context();
    let mut app = Audiobook::default();
    for nth in 0..=MOST_ART {
        let id = format!("0/Audiobooks/{nth}.m4b");
        app.places.push(Place {
            id: id.clone(),
            last_played: 100 + nth as u64,
            ..Place::default()
        });
        app.keep_art(&mut context, &id, &png(100));
    }
    assert_eq!(app.shelf.art.len(), MOST_ART);
    assert!(!app.shelf.art.contains_key("0/Audiobooks/0.m4b"));
}
