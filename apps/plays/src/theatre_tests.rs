//! The library, the lists and the title pages, as they are tapped.

use crate::library::{self, Sex};
use crate::rehearse::Shown;
use crate::script::Script;
use crate::theatre::{Line, Tap};
use crate::{edition, finds, hall, saved, Plays, Route, BUNDLED};
use kobo_sdk::prelude::*;
use kobo_sdk::{TaskError, TaskOutcome, CLARA_BW_METRICS};
use std::collections::BTreeSet;

fn opened(value: Option<Vec<u8>>) -> AppRunner<Plays> {
    let mut runner = AppRunner::with_metrics(Plays::default(), CLARA_BW_METRICS);
    runner.start();
    runner.store_result(StoreResult::Loaded {
        key: saved::KEY.to_owned(),
        value,
    });
    runner
}

/// Taps the first place on the page that does what is wanted.
fn tap(runner: &mut AppRunner<Plays>, wanted: impl Fn(&Tap) -> bool) {
    let found = runner
        .app()
        .taps
        .iter()
        .find(|(_, tap)| wanted(tap))
        .map(|(action, _)| *action);
    runner.action(found.expect("it is on the page"));
}

#[test]
fn every_play_in_the_library_has_what_its_title_page_needs() {
    let mut ids = BTreeSet::new();
    for play in library::all() {
        assert!(ids.insert(play.id), "{} is there twice", play.id);
        assert!(play.file > 0, "{}", play.id);
        assert!(!play.title.is_empty() && !play.author.is_empty());
        assert!(play.persons.len() >= 2, "{}", play.id);
        assert!(play.words > 500, "{}", play.id);
        let is_bundled = BUNDLED.iter().any(|bundled| bundled.id == play.id);
        let is_small = (1..4 * 1024 * 1024).contains(&play.bytes);
        assert!(is_bundled || is_small, "{}", play.id);
        for scene in &play.scenes {
            assert!(scene.start < scene.end && scene.end <= play.size);
            assert_ne!(scene.who[0], scene.who[1], "{}", play.id);
            assert!(scene.who.iter().all(|who| *who < play.persons.len()));
        }
        for speech in &play.speeches {
            assert!(speech.start < speech.end && speech.end <= play.size);
            assert!(!speech.opening.is_empty(), "{}", play.id);
        }
    }
    for play in &BUNDLED {
        assert!(ids.contains(play.id), "{}", play.id);
    }
}

#[test]
fn the_scenes_and_speeches_listed_for_a_play_are_where_the_app_finds_them() {
    let _runner = opened(None);
    for bundled in &BUNDLED {
        let script = Script::parse(bundled.text).expect("a play that reads");
        let play = library::find(bundled.id).expect("listed");
        let pairs = finds::pairs(&script);
        for scene in &play.scenes {
            let found = pairs
                .iter()
                .find(|pair| (pair.start, pair.end) == (scene.start, scene.end))
                .expect("the app finds the same scene");
            assert_eq!(found.words, scene.words, "{}", play.id);
        }
        let speeches = finds::long_speeches(&script);
        for speech in &play.speeches {
            assert!(speeches
                .iter()
                .any(|found| (found.start, found.end, found.words)
                    == (speech.start, speech.end, speech.words)));
        }
    }
}

#[test]
fn only_plays_that_two_men_and_two_women_can_cast_are_offered_to_them() {
    let company = hall::Company {
        men: 2,
        women: 2,
        ..hall::Company::default()
    };
    let plays = company.plays();
    assert!(!plays.is_empty());
    for play in plays {
        let of = |sex| {
            play.persons
                .iter()
                .filter(|person| person.sex == sex && person.speeches > 1)
                .count()
        };
        assert!(of(Sex::Man) <= 2 && of(Sex::Woman) <= 2, "{}", play.id);
        let all = of(Sex::Man) + of(Sex::Woman) + of(Sex::Any);
        assert!(all <= 4, "{}", play.id);
    }
}

#[test]
fn a_smaller_company_is_offered_fewer_plays_and_is_there_after_closing() {
    let mut runner = opened(None);
    runner.action(action_id("company"));
    let before = runner.app().asked.company.plays().len();
    tap(&mut runner, |tap| *tap == Tap::Men(false));
    tap(&mut runner, |tap| *tap == Tap::Choose(Line::CompanySpan, 1));
    let asked = runner.app().asked.company;
    assert_eq!(asked.men, 1);
    assert!(asked.plays().len() <= before);
    let runner = opened(Some(runner.app().saved.encode()));
    assert_eq!(runner.app().asked.company, asked);
}

#[test]
fn back_leads_through_the_lists_to_the_page_each_one_was_left_at() {
    let mut runner = opened(None);
    runner.action(action_id("comedies"));
    runner.action(action_id("list-next"));
    assert_eq!(runner.app().list_page, 1);
    tap(&mut runner, |tap| matches!(tap, Tap::Bill(_)));
    assert_eq!(runner.app().route, Route::Bill);
    runner.action(ActionId::BACK);
    assert!(matches!(runner.app().route, Route::Shelf(_)));
    assert_eq!(runner.app().list_page, 1);
    runner.action(ActionId::BACK);
    assert_eq!(runner.app().route, Route::Library);
}

#[test]
fn a_scene_for_two_is_learned_from_its_first_line_and_back_leads_to_its_page() {
    let mut runner = opened(None);
    runner.action(action_id("bill-earnest"));
    runner.action(action_id("duets"));
    tap(&mut runner, |tap| matches!(tap, Tap::Found(_)));
    let piece = runner.app().piece.clone().expect("a scene");
    assert_eq!(piece.names.len(), 2);
    runner.action(action_id("learn-1"));
    assert_eq!(runner.app().route, Route::Learn);
    let session = runner.app().session.as_ref().expect("lines to learn");
    assert_eq!(session.range, Some((piece.start, piece.end)));
    for step in &session.steps {
        assert!(step.start >= piece.start && step.end <= piece.end);
    }
    let again = opened(Some(runner.app().saved.encode()));
    let kept = again.app().session.as_ref().expect("still learning");
    assert_eq!(kept.range, Some((piece.start, piece.end)));
    runner.action(ActionId::BACK);
    assert_eq!(runner.app().route, Route::Piece);
}

#[test]
fn a_line_is_uncovered_a_word_or_its_first_letters_at_a_time() {
    let mut runner = opened(None);
    runner.action(action_id("bill-earnest"));
    tap(&mut runner, |tap| *tap == Tap::Part("Lane".to_owned()));
    runner.action(action_id("menu"));
    runner.action(action_id("learn"));
    runner.action(action_id("word-1"));
    let session = runner.app().session.as_ref().expect("lines");
    assert_eq!(session.uncovered, BTreeSet::from([1]));
    assert_eq!(session.shown, Shown::Covered);
    runner.action(action_id("letters"));
    let session = runner.app().session.as_ref().expect("lines");
    assert_eq!(session.shown, Shown::Letters);
    runner.action(action_id("show"));
    runner.action(action_id("knew"));
    let session = runner.app().session.as_ref().expect("lines");
    assert_eq!(session.index, 1);
    assert!(session.uncovered.is_empty());
    assert_eq!(session.shown, Shown::Covered);
}

#[test]
fn a_play_that_is_not_on_the_reader_is_fetched_and_a_failure_can_be_tried_again() {
    let away = library::all()
        .iter()
        .find(|play| BUNDLED.iter().all(|bundled| bundled.id != play.id))
        .expect("a play to fetch");
    let mut runner = opened(None);
    runner.action(action_id("authors"));
    let author = hall::Shelf::Author(away.author);
    tap(&mut runner, |tap| *tap == Tap::Shelf(author));
    tap(&mut runner, |tap| *tap == Tap::Bill(away.id.to_owned()));
    let mut commands = runner.action(action_id("read"));
    assert_eq!(runner.app().route, Route::Opening);
    // Both of the places it can be fetched from are asked.
    for _ in 0..2 {
        let task = commands
            .iter()
            .find_map(|command| match command {
                Command::Spawn { task, .. } => Some(*task),
                _ => None,
            })
            .expect("the play is asked for");
        commands = runner.task_outcome(task, TaskOutcome::Failed(TaskError::NotFound));
    }
    let fetch = runner.app().coming.as_ref().expect("still wanted");
    assert!(fetch.trouble.is_some());
    runner.action(action_id("retry"));
    let fetch = runner.app().coming.as_ref().expect("still wanted");
    assert!(fetch.trouble.is_none());
    runner.action(ActionId::BACK);
    assert_eq!(runner.app().route, Route::Bill);
    assert!(runner.app().coming.is_none());
}

#[test]
fn a_reading_of_a_play_is_a_script_the_app_can_open() {
    let file = "ACT I\n\n".to_owned()
        + &"ANNA. The boat is late.\n\nPETER. It was late then.\n\n".repeat(5);
    let reading = edition::read(&edition::Edition::default(), &file).expect("a play");
    let script = Script::parse(reading.text).expect("a script");
    assert_eq!(script.parts.len(), 2);
}

#[test]
fn everything_on_the_front_can_be_tapped() {
    let mut runner = opened(None);
    let mut context = runner.context();
    let screen = runner.app_mut().screen(&mut context);
    let layout = screen.layout_with(
        &CLARA_BW_METRICS,
        &kobo_sdk::Chrome::for_screen(&screen, false, None),
    );
    let places: Vec<_> = layout
        .nodes
        .iter()
        .filter_map(|node| match node.kind {
            kobo_ui::LayoutKind::QuietLink(action) => Some((action, node.rect)),
            _ => None,
        })
        .collect();
    for name in [
        "bill-hamlet",
        "duets",
        "company",
        "histories",
        "dramas",
        "add",
    ] {
        let action = action_id(name);
        // A strip may end inside a place, which then answers on both.
        let height: i32 = places
            .iter()
            .filter(|(place, _)| *place == action)
            .map(|(_, rect)| rect.height)
            .sum();
        assert!(height >= 50, "{name}: {height} of {places:?}");
    }
}
