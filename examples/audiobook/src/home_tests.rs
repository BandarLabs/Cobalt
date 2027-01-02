//! What Home is left to show, when it is written down, and where a tap there
//! or on the bar comes out.
use super::super::shelf::Cover;
use super::super::{action_id, Book, Place as Kept, NOW_PLAYING, SHELF};
use super::*;
use kobo_sdk::{
    AppRunner, AudioPlaybackState, AudioSource, Command, DeviceRequest, DeviceResult, KoboApp,
    StoreRequest,
};

const NIGHT: &str = "0/Audiobooks/night.m4b";
const DAY: &str = "0/Audiobooks/day.m4b";

fn heard(id: &str, position_ms: u32, last_played: u64) -> Kept {
    Kept {
        id: id.to_owned(),
        position_ms,
        duration_ms: 7_200_000,
        author: "Ada Example".to_owned(),
        last_played,
        ..Kept::default()
    }
}

/// Two books on the reader, the store read and nothing left for Home yet.
fn reader(places: Vec<Kept>) -> Audiobook {
    let book = |id: &str, title: &str| Book {
        id: id.to_owned(),
        title: title.to_owned(),
        ..Book::default()
    };
    Audiobook {
        library: Some(vec![book(DAY, "Day"), book(NIGHT, "Night")]),
        pages: vec![vec![0, 1]],
        places,
        left: Left {
            places: true,
            words: Some(Vec::new()),
            cover: Whose::Nobodys,
            asked: false,
        },
        ..Audiobook::default()
    }
}

fn covered(app: &mut Audiobook, id: &str) {
    let cover = Cover {
        width: 60,
        height: 60,
        grey: vec![120; 3600],
        colour: None,
    };
    app.shelf.art.insert(id.to_owned(), cover);
}

/// What was saved for Home, by its key.
fn saved(context: &mut Context) -> Vec<(String, Vec<u8>)> {
    context
        .take_commands()
        .into_iter()
        .filter_map(|command| match command {
            Command::Store(StoreRequest::Save { key, value }) if key.starts_with("on-home") => {
                Some((key, value))
            }
            _ => None,
        })
        .collect()
}

fn keys(saved: &[(String, Vec<u8>)]) -> Vec<&str> {
    saved.iter().map(|(key, _)| key.as_str()).collect()
}

fn launched(context: &mut Context) -> Vec<String> {
    context
        .take_commands()
        .into_iter()
        .filter_map(|command| match command {
            Command::Launch(name) => Some(name),
            _ => None,
        })
        .collect()
}

#[test]
fn home_is_left_the_unfinished_book_heard_last_with_its_cover() {
    let runner = AppRunner::new(Audiobook::default());
    let mut context = runner.context();
    let mut done = heard("0/Audiobooks/day.m4b", 0, 900);
    done.finished = true;
    let mut app = reader(vec![done, heard(NIGHT, 2_880_000, 500)]);
    covered(&mut app, NIGHT);
    app.leave_for_home(&mut context);
    let saved = saved(&mut context);
    assert_eq!(keys(&saved), [on_home::WORDS, "on-home-cover-0"]);
    let left = OnHome::decode_all(&saved[0].1);
    assert_eq!(left.len(), 1);
    assert_eq!((left[0].id.as_str(), left[0].opened), (NIGHT, 500));
    assert_eq!(left[0].author, "Ada Example");
    assert_eq!(left[0].state, "1 h 12 min left");
    assert_eq!(left[0].read, Some(400));
    assert!(on_home::decode_cover(NIGHT, &saved[1].1).is_some());
}

#[test]
fn home_is_left_the_story_that_comes_along_until_something_has_been_heard() {
    let runner = AppRunner::new(Audiobook::default());
    let mut context = runner.context();
    let mut app = reader(Vec::new());
    app.leave_for_home(&mut context);
    let saved = saved(&mut context);
    assert_eq!(keys(&saved), [on_home::WORDS, "on-home-cover-0"]);
    let left = OnHome::decode_all(&saved[0].1);
    assert_eq!((left[0].title.as_str(), left[0].opened), (FREE.title, 0));
    assert_eq!(left[0].read, None);
}

#[test]
fn home_is_left_nothing_once_everything_heard_is_finished() {
    let runner = AppRunner::new(Audiobook::default());
    let mut context = runner.context();
    let mut done = heard(NIGHT, 0, 900);
    done.finished = true;
    let mut app = reader(vec![done]);
    app.left.words = Some(b"something".to_vec());
    app.leave_for_home(&mut context);
    assert_eq!(
        saved(&mut context),
        [(on_home::WORDS.to_owned(), Vec::new())]
    );
}

#[test]
fn what_is_left_is_written_again_only_when_it_is_something_else() {
    let runner = AppRunner::new(Audiobook::default());
    let mut context = runner.context();
    let mut app = reader(vec![heard(NIGHT, 2_880_000, 500)]);
    covered(&mut app, NIGHT);
    covered(&mut app, DAY);
    app.leave_for_home(&mut context);
    assert_eq!(saved(&mut context).len(), 2);
    app.leave_for_home(&mut context);
    assert_eq!(saved(&mut context), []);
    // Further on in the same book, whose cover is there.
    app.places[0].position_ms = 3_600_000;
    app.leave_for_home(&mut context);
    assert_eq!(keys(&saved(&mut context)), [on_home::WORDS]);
    app.places.push(heard(DAY, 1_000, 900));
    app.leave_for_home(&mut context);
    assert_eq!(saved(&mut context).len(), 2);
}

#[test]
fn nothing_is_written_before_it_is_known_what_was_heard_and_what_is_there() {
    let runner = AppRunner::new(Audiobook::default());
    let mut context = runner.context();
    let mut app = reader(vec![heard(NIGHT, 2_880_000, 500)]);
    app.left = Left::default();
    app.leave_for_home(&mut context);
    app.left.places_read();
    app.leave_for_home(&mut context);
    assert_eq!(saved(&mut context), []);
}

#[test]
fn a_book_playing_is_left_for_home_at_a_pause_and_not_as_it_goes_along() {
    let runner = AppRunner::new(Audiobook::default());
    let mut context = runner.context();
    let mut app = reader(vec![heard(NIGHT, 0, 500)]);
    app.play(&mut context, 1);
    let reading = |state, position_ms| DeviceResult::Audio {
        available: true,
        state,
        position_ms,
        duration_ms: 7_200_000,
        volume: 70,
    };
    let source = AudioSource::Library(NIGHT.to_owned());
    app.on_device_result(
        &mut context,
        DeviceRequest::LoadAudio { source },
        reading(AudioPlaybackState::Ready, 0),
    );
    drop(context.take_commands());
    for minute in 1..5 {
        app.on_device_result(
            &mut context,
            DeviceRequest::ReadAudio,
            reading(AudioPlaybackState::Playing, minute * 61_000),
        );
    }
    assert_eq!(saved(&mut context), [], "nobody is looking at Home");
    app.on_device_result(
        &mut context,
        DeviceRequest::PauseAudio,
        reading(AudioPlaybackState::Paused, 3_600_000),
    );
    let saved = saved(&mut context);
    assert!(keys(&saved).contains(&on_home::WORDS), "{:?}", keys(&saved));
    assert_eq!(OnHome::decode_all(&saved[0].1)[0].state, "1 h 00 min left");
}

/// The answer of the store to what Home left the way to.
fn answered(app: &mut Audiobook, context: &mut Context, id: &str) {
    let left = OnHome {
        id: id.to_owned(),
        title: "Night".to_owned(),
        ..OnHome::default()
    };
    app.on_store(
        context,
        StoreResult::Loaded {
            key: on_home::WORDS.to_owned(),
            value: Some(OnHome::encode_all(&[left])),
        },
    );
}

fn listing(ids: &[&str]) -> DeviceResult {
    DeviceResult::AudioLibrary {
        entries: ids
            .iter()
            .map(|id| kobo_sdk::AudioEntry {
                id: (*id).to_owned(),
                title: "night".to_owned(),
                kind: 2,
                parts: 1,
                bytes: 10,
            })
            .collect(),
        truncated: false,
    }
}

#[test]
fn a_tap_on_the_book_at_home_opens_that_book() {
    let runner = AppRunner::new(Audiobook::default());
    let mut context = runner.context();
    let mut app = Audiobook::default();
    app.on_open_place(&mut context, "home-0");
    answered(&mut app, &mut context, NIGHT);
    app.on_device_result(
        &mut context,
        DeviceRequest::ListAudio,
        listing(&[DAY, NIGHT]),
    );
    assert_eq!(app.stage, Stage::Player);
    assert_eq!(app.playing.as_deref(), Some(NIGHT));
}

#[test]
fn back_from_a_book_home_opened_leaves_and_from_one_the_library_opened_does_not() {
    let runner = AppRunner::new(Audiobook::default());
    let mut context = runner.context();
    let mut app = Audiobook::default();
    let owns = |context: &mut Context| {
        context
            .take_commands()
            .iter()
            .rev()
            .find_map(|command| match command {
                Command::SetScreen(screen) => Some(screen.owns_back),
                _ => None,
            })
    };
    app.on_open_place(&mut context, "home-0");
    answered(&mut app, &mut context, NIGHT);
    app.on_device_result(
        &mut context,
        DeviceRequest::ListAudio,
        listing(&[DAY, NIGHT]),
    );
    assert_eq!(app.stage, Stage::Player);
    app.show(&mut context);
    assert_eq!(
        owns(&mut context),
        Some(false),
        "Home is where it came from"
    );

    app.on_action(&mut context, action_id(SHELF));
    assert_eq!(app.stage, Stage::Library);
    app.on_action(&mut context, action_id(NOW_PLAYING));
    assert_eq!(app.stage, Stage::Player);
    app.show(&mut context);
    assert_eq!(owns(&mut context), Some(true), "the library is, this time");
}

#[test]
fn a_book_whose_file_says_no_more_than_its_own_name_is_still_called_by_words() {
    let mut place = heard(NIGHT, 2_880_000, 500);
    let mut app = reader(Vec::new());
    let mut book = app.library.as_ref().expect("books")[0].clone();
    book.id = NIGHT.to_owned();
    book.title = "a-string-into-the-sky".to_owned();
    place.title.clone_from(&book.title);
    app.places = vec![place.clone()];
    assert_eq!(app.title_of(&book), "A string into the sky");

    place.title = "Catch-22".to_owned();
    app.places = vec![place];
    assert_eq!(app.title_of(&book), "Catch-22", "a title it has is kept");
}

#[test]
fn a_book_that_is_gone_and_any_other_place_come_out_at_the_library() {
    let runner = AppRunner::new(Audiobook::default());
    for (place, id) in [("home-0", NIGHT), ("home-1", DAY), ("somewhere", DAY)] {
        let mut context = runner.context();
        let mut app = Audiobook::default();
        app.on_open_place(&mut context, place);
        answered(&mut app, &mut context, id);
        app.on_device_result(&mut context, DeviceRequest::ListAudio, listing(&[DAY]));
        assert_eq!(app.stage, Stage::Library, "{place}");
        assert!(app.player.is_none(), "{place}");
    }
}

#[test]
fn the_bar_goes_to_the_other_places_and_back_to_the_first_page_of_this_one() {
    let runner = AppRunner::new(Audiobook::default());
    let mut context = runner.context();
    let mut app = reader(vec![heard(NIGHT, 2_880_000, 500)]);
    for (place, app_name) in [
        (Place::Home, "launcher"),
        (Place::Library, "books#shelf-library"),
        (Place::Articles, "books#shelf-articles"),
        (Place::Settings, "settings"),
    ] {
        app.on_action(&mut context, action_id(place.action()));
        assert_eq!(launched(&mut context), [app_name]);
    }
    app.page = 1;
    app.stage = Stage::Classic(3);
    // The tabs over the page are the Library's, and this one is its own.
    app.on_action(&mut context, action_id("shelf-audio"));
    assert_eq!((app.stage, app.page), (Stage::Library, 0));
    assert_eq!(launched(&mut context), Vec::<String>::new());
    app.on_action(&mut context, action_id("shelf-library"));
    assert_eq!(launched(&mut context), ["books#shelf-library"]);
}

#[test]
fn the_tabs_library_named_stay_over_the_books_and_are_kept() {
    let runner = AppRunner::new(Audiobook::default());
    let mut context = runner.context();
    let mut app = reader(vec![heard(NIGHT, 2_880_000, 500)]);
    app.on_open_place(&mut context, "shelf-audio-r-p");
    let names = |app: &Audiobook| -> Vec<_> {
        let tabs = app.tabs.all();
        tabs.into_iter().map(|(_, label)| label).collect()
    };
    let expected = ["Books", "Recent", "Articles", "Audiobooks", "Printed"];
    assert_eq!(names(&app), expected);
    // From a book of the shelf back to it, as Back goes.
    app.stage = Stage::Classic(3);
    app.on_action(&mut context, action_id("shelf-audio"));
    assert_eq!(names(&app), expected);
}

#[test]
fn a_book_being_made_is_not_put_down_for_a_tap_at_home() {
    let runner = AppRunner::new(Audiobook::default());
    let mut context = runner.context();
    let mut app = reader(Vec::new());
    app.stage = Stage::Narrate;
    app.on_open_place(&mut context, "home-0");
    assert_eq!(app.stage, Stage::Narrate);
    assert!(!app.left.asked);
}

#[test]
fn what_was_left_is_remembered_when_the_application_starts_afresh() {
    let mut app = reader(Vec::new());
    app.left.cover = Whose::Book(NIGHT.to_owned());
    app.reset();
    assert!(app.left.places);
    assert_eq!(app.left.cover, Whose::Book(NIGHT.to_owned()));
}
