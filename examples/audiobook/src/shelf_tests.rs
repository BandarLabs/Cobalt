//! The controls of the book across the top of the drawn library, and the
//! covers it keeps.
use super::super::classics::GETTING_KEY;
use super::super::{Place, LIBRARY_BACK};
use super::*;
use kobo_sdk::{AppRunner, AudioEntry, DisplayMetrics, KoboApp, StoreResult, CLARA_BW_METRICS};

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

/// Every reader's panel, as its interface is measured.
fn panels() -> Vec<DisplayMetrics> {
    [
        (1072, 1448, 300),
        (758, 1024, 212),
        (1264, 1680, 300),
        (1440, 1920, 300),
        (1404, 1872, 227),
    ]
    .into_iter()
    .map(|(width, height, dots)| {
        DisplayMetrics::for_panel(width, height, dots, CLARA_BW_METRICS.text_scale)
    })
    .collect()
}

/// A library of `count` books with long names, the first of them on the go,
/// ready to be drawn.
fn library(metrics: DisplayMetrics, count: usize) -> (Context, Audiobook) {
    let runner = AppRunner::with_metrics(Audiobook::default(), metrics);
    let context = runner.context();
    let entries: Vec<AudioEntry> = (0..count)
        .map(|nth| AudioEntry {
            id: format!("0/Audiobooks/{nth}.m4b"),
            title: format!("{nth} Twenty Thousand Leagues Under the Seas, an Underwater Tour"),
            kind: 2,
            parts: 1,
            bytes: 90_000_000,
        })
        .collect();
    let mut app = Audiobook::default();
    app.shelf.drawn_in_tests = true;
    if count > 0 {
        app.places.push(Place {
            id: "0/Audiobooks/0.m4b".to_owned(),
            position_ms: 1_200_000,
            duration_ms: 3_600_000,
            last_played: 9,
            ..Place::default()
        });
    }
    app.listed(&context, &entries, false);
    (context, app)
}

/// What a tap in the middle of each thing on the screen does, but for the
/// bar.
fn answers(screen: &Screen, context: &Context) -> Vec<ActionId> {
    let layout = screen.layout_with(&context.metrics(), &kobo_sdk::Chrome::measuring(true));
    layout
        .nodes
        .iter()
        .filter_map(|node| {
            let at = node.rect;
            layout.hit_test(at.x + at.width / 2, at.y + at.height / 2)
        })
        .collect()
}

#[test]
fn a_book_never_opened_leaves_the_room_of_its_line_to_the_next_ones() {
    let (mut context, mut app) = library(CLARA_BW_METRICS, 12);
    let heard = app.pages[0].len();
    app.places.clear();
    app.repage(&context);
    assert!(app.pages[0].len() > heard, "{} {heard}", app.pages[0].len());

    // Opened from there, it has the line again and nothing is pushed off.
    app.places.push(Place {
        id: app.library.as_ref().unwrap()[app.pages[0][0]].id.clone(),
        position_ms: 1_200_000,
        duration_ms: 3_600_000,
        last_played: 9,
        ..Place::default()
    });
    let screen = app.drawn_library(&mut context).expect("a drawn page");
    assert_eq!(app.pages[0].len(), heard);
    let found = answers(&screen, &context);
    for index in &app.pages[0] {
        assert!(found.contains(&action_id(&play_action(*index))), "{index}");
    }
}

#[test]
fn every_book_and_every_free_one_can_be_tapped_on_the_page_it_is_drawn_on() {
    for metrics in panels() {
        for count in [0, 1, 3, 40] {
            let (mut context, mut app) = library(metrics, count);
            let mut found = Vec::new();
            for page in 0..app.pages.len() {
                app.page = page;
                let screen = app.drawn_library(&mut context).expect("a drawn page");
                found.extend(answers(&screen, &context));
                assert!(found.contains(&action_id(NEW)), "{metrics:?}");
            }
            for index in 0..count {
                let play = action_id(&play_action(index));
                assert!(found.contains(&play), "{index} of {count} on {metrics:?}");
            }
            for nth in 0..CLASSICS.len() {
                assert!(found.contains(&action_id(&classic_action(nth))), "{nth}");
                assert!(found.contains(&action_id(&get_action(nth))), "{nth}");
            }
            assert!(found.contains(&action_id(SAMPLE)));
            let lead = if count > 0 { TOGGLE } else { SAMPLE };
            assert!(found.contains(&action_id(lead)));
            assert_eq!(found.contains(&action_id(BACK)), count > 0);
        }
    }
}

#[test]
fn a_page_of_the_library_leads_only_to_the_pages_there_are() {
    // Not by what a tap does: the margins of a page turn it, whichever it is.
    let ways = |app: &mut Audiobook, context: &mut Context| {
        let screen = app.drawn_library(context).expect("a drawn page");
        let shown = format!("{screen:?}");
        [LIBRARY_BACK, LIBRARY_NEXT].map(|way| {
            let link = format!("PictureLink {{ action: {:?}", action_id(way));
            shown.contains(&link)
        })
    };
    let (mut context, mut app) = library(CLARA_BW_METRICS, 40);
    assert_eq!(ways(&mut app, &mut context), [false, true]);
    app.page = 1;
    assert_eq!(ways(&mut app, &mut context), [true, true]);
    app.page = app.pages.len() - 1;
    assert_eq!(ways(&mut app, &mut context), [true, false]);
    app.pages.truncate(1);
    app.page = 0;
    assert_eq!(ways(&mut app, &mut context), [false, false]);
}

#[test]
fn a_book_on_the_reader_is_not_listed_with_its_size_and_a_free_one_is() {
    let (_, mut app) = library(CLARA_BW_METRICS, 3);
    app.places[0].finished = true;
    let books = app.library.clone().expect("a library");
    let said: Vec<String> = (0..3)
        .map(|nth| app.entry(nth, &books[nth]).state)
        .collect();
    assert_eq!(said, ["Finished", "", ""]);
    app.places[0].finished = false;
    assert_eq!(app.entry(0, &books[0]).state, "40 min left");
    let free = app.offer_entry(Offer::Classic(0));
    assert!(free.author.ends_with(" MB"), "{}", free.author);
    assert!(matches!(free.get, Get::Button { .. }));
}

#[test]
fn get_goes_to_the_page_of_the_book_and_starts_it_coming() {
    let (mut context, mut app) = library(CLARA_BW_METRICS, 0);
    app.on_action(&mut context, action_id(&get_action(4)));
    assert_eq!(app.stage, Stage::Classic(4));
    let getting = app.getting.as_ref().expect("a download");
    assert!(getting.is_for(CLASSICS[4].file) && getting.is_running());
    let screen = app.drawn_classic(&mut context).expect("a drawn page");
    let found = answers(&screen, &context);
    assert!(found.contains(&action_id(STOP)) && !found.contains(&action_id(GET)));
    // On another, the first is not let go of for it.
    app.on_action(&mut context, action_id(&get_action(2)));
    assert_eq!(app.stage, Stage::Classic(2));
    assert!(app
        .getting
        .as_ref()
        .is_some_and(|getting| getting.is_for(CLASSICS[4].file)));
}

#[test]
fn a_download_that_stopped_is_carried_on_from_its_row() {
    let (mut context, mut app) = library(CLARA_BW_METRICS, 0);
    app.on_store(
        &mut context,
        StoreResult::Loaded {
            key: GETTING_KEY.into(),
            value: Some(format!("{}\t{}", CLASSICS[1].file, 3 << 20).into_bytes()),
        },
    );
    let row = app.offer_entry(Offer::Classic(1));
    assert!(
        matches!(&row.get, Get::Resume(action) if *action == get_action(1)),
        "{row:?}"
    );
    assert_eq!(row.state, "Paused, 3%");
    app.on_action(&mut context, action_id(&get_action(1)));
    assert!(app.getting.as_ref().is_some_and(Getting::is_running));
    let row = app.offer_entry(Offer::Classic(1));
    assert!(matches!(row.get, Get::Coming), "{row:?}");
}

#[test]
fn the_page_of_a_free_book_has_one_button_and_others_to_choose_from() {
    for metrics in panels() {
        let (mut context, mut app) = library(metrics, 0);
        for nth in 0..CLASSICS.len() {
            app.stage = Stage::Classic(nth);
            let screen = app.drawn_classic(&mut context).expect("a drawn page");
            let found = answers(&screen, &context);
            assert!(found.contains(&action_id(GET)), "{metrics:?}");
            assert!(!found.contains(&action_id(&classic_action(nth))));
            let others = (0..CLASSICS.len())
                .filter(|other| found.contains(&action_id(&classic_action(*other))))
                .count();
            assert!(others >= 3, "{others} on {metrics:?}");
        }
    }
}

#[test]
fn a_page_that_says_the_same_as_before_is_not_drawn_again() {
    let (mut context, mut app) = library(CLARA_BW_METRICS, 3);
    let mut pictures = |app: &mut Audiobook| {
        app.show(&mut context);
        let commands = context.take_commands();
        let put =
            |command: &&kobo_sdk::Command| matches!(command, kobo_sdk::Command::PutPicture { .. });
        commands.iter().filter(put).count()
    };
    assert_eq!(pictures(&mut app), 1);
    assert_eq!(pictures(&mut app), 0);
    app.places[0].position_ms += 60_000;
    assert_eq!(pictures(&mut app), 1);
}
