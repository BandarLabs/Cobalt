//! The two kinds together: which one opens, the way across, and that neither
//! ever touches what the other has kept.
use super::*;
use crate::grid::{cell_name, digit_name, Level, CELLS};
use kobo_sdk::game as chrome;
use kobo_sdk::{AppRunner, Command, DisplayMetrics, StoreRequest, TextScale, CLARA_BW_METRICS};

/// A game as version 1.0.25, the last one before there were two kinds, wrote
/// it: part way through Medium 2, with notes, a wrong answer, a hint and a
/// board turned on its side.
const RELEASED: &[u8] = include_bytes!("../fixtures/released-1.0.25/cobalt-sim-state/sudoku/game");

fn found(key: &str, value: Option<&[u8]>) -> StoreResult {
    StoreResult::Loaded {
        key: key.into(),
        value: value.map(<[u8]>::to_vec),
    }
}
fn kept(key: &str) -> StoreResult {
    StoreResult::Saved { key: key.into() }
}
/// The app as it is while the classic game is still on its way, for somebody
/// who has never had a second kind.
pub(crate) fn starting(metrics: DisplayMetrics) -> AppRunner<App> {
    asked(Kind::Classic, metrics)
}
/// The app with every answer in but the one about the game of `kind`.
pub(crate) fn asked(kind: Kind, metrics: DisplayMetrics) -> AppRunner<App> {
    let mut runner = AppRunner::with_metrics(App::default(), metrics);
    runner.start();
    match kind {
        Kind::Classic => {
            runner.store_result(found(KIND_KEY, None));
        }
        Kind::Killer => {
            runner.store_result(found(KIND_KEY, Some(b"killer")));
            runner.store_result(found(classic::saved::KEY, None));
        }
    }
    runner
}
/// The app with nothing on the shelf, open at the first puzzle of `kind`.
pub(crate) fn opened(kind: Kind, metrics: DisplayMetrics) -> AppRunner<App> {
    let mut runner = asked(kind, metrics);
    runner.store_result(found("", None));
    runner.store_result(kept(""));
    if kind == Kind::Killer {
        runner.store_result(kept(""));
    }
    runner
}
pub(crate) fn killer(runner: &AppRunner<App>) -> &Killer {
    runner
        .app()
        .killer
        .as_ref()
        .expect("the killer kind was opened")
}
pub(crate) fn saves(commands: &[Command]) -> Vec<Vec<u8>> {
    named_saves(commands)
        .into_iter()
        .map(|(_, value)| value)
        .collect()
}
fn named_saves(commands: &[Command]) -> Vec<(String, Vec<u8>)> {
    commands
        .iter()
        .filter_map(|command| match command {
            Command::Store(StoreRequest::Save { key, value }) => Some((key.clone(), value.clone())),
            _ => None,
        })
        .collect()
}
fn tap(runner: &mut AppRunner<App>, name: &str) -> Vec<Command> {
    runner.action(action_id(name))
}
fn screens(commands: &[Command]) -> usize {
    commands
        .iter()
        .filter(|command| matches!(command, Command::SetScreen(_)))
        .count()
}
fn title(runner: &AppRunner<App>) -> String {
    let screen = runner.app().screen(&runner.context());
    screen.top_bar.expect("a top bar").title
}
/// Whether the page itself, with More shut, has something to tap that raises
/// this action.
fn on_the_page(runner: &AppRunner<App>, metrics: DisplayMetrics, name: &str) -> bool {
    runner
        .app()
        .screen(&runner.context())
        .layout_with(&metrics, &kobo_sdk::Chrome::measuring(true))
        .rect_of_action(action_id(name))
        .is_some()
}

#[test]
fn a_game_saved_by_the_released_version_opens_unchanged_and_is_not_written_again() {
    let mut runner = starting(CLARA_BW_METRICS);
    let commands = runner.store_result(found(classic::saved::KEY, Some(RELEASED)));
    let game = runner.app().classic.game().clone();
    assert!(named_saves(&commands).is_empty());
    assert_eq!(title(&runner), "Sudoku · Medium 2");
    assert_eq!(game.position.selected, Some(7));
    assert_eq!(game.position.hints, 1);
    assert!(game.checking && game.landscape && !game.pencil);
    assert_eq!(game.undo.len(), 8);
    assert_eq!(game.recent[Level::Hard.index()], Some(24));
    // Written again it is the same record to the letter, so going back to the
    // released version would find its own game too.
    assert_eq!(
        String::from_utf8(runner.app().classic.record()).unwrap(),
        String::from_utf8(RELEASED.to_vec()).unwrap()
    );
}

#[test]
fn somebody_who_only_plays_the_classic_kind_never_reads_or_writes_the_other() {
    let mut runner = AppRunner::new(App::default());
    let mut commands = runner.start();
    commands.extend(runner.store_result(found(KIND_KEY, None)));
    commands.extend(runner.store_result(found(classic::saved::KEY, None)));
    commands.extend(runner.store_result(kept(classic::saved::KEY)));
    for name in ["cell-0", "digit-1", chrome::UNDO, "pencil", chrome::MORE] {
        commands.extend(tap(&mut runner, name));
        commands.extend(runner.store_result(kept(classic::saved::KEY)));
    }
    assert!(runner.app().killer.is_none());
    for command in &commands {
        if let Command::Store(StoreRequest::Load { key }) = command {
            assert_ne!(key, killer::saved::KEY);
        }
    }
    for (key, _) in named_saves(&commands) {
        assert_eq!(key, classic::saved::KEY);
    }
}

#[test]
fn one_tap_opens_the_other_kind_and_one_tap_comes_back_to_the_same_game() {
    let mut runner = opened(Kind::Classic, CLARA_BW_METRICS);
    assert!(on_the_page(&runner, CLARA_BW_METRICS, pages::KILLER.0));
    tap(&mut runner, "cell-0");
    tap(&mut runner, "digit-1");
    runner.store_result(kept(classic::saved::KEY));
    runner.store_result(kept(classic::saved::KEY));
    let before = runner.app().classic.record();

    let commands = tap(&mut runner, pages::KILLER.0);
    assert_eq!(
        named_saves(&commands),
        [(KIND_KEY.to_owned(), b"killer".to_vec())]
    );
    assert_eq!(screens(&commands), 0, "nothing is drawn until it is read");
    let commands: Vec<Command> = [
        found(killer::saved::KEY, None),
        kept(KIND_KEY),
        kept(killer::saved::KEY),
    ]
    .into_iter()
    .flat_map(|answer| runner.store_result(answer))
    .collect();
    assert_eq!(screens(&commands), 1);
    assert_eq!(title(&runner), "Killer · Easy 1");
    // A second tap from a finger that landed twice goes nowhere.
    tap(&mut runner, pages::KILLER.0);
    assert_eq!(runner.app().kind, Kind::Killer);
    tap(&mut runner, "cell-4");
    tap(&mut runner, "digit-5");
    assert_eq!(runner.app().classic.record(), before);

    assert!(on_the_page(&runner, CLARA_BW_METRICS, pages::CLASSIC.0));
    let commands = tap(&mut runner, pages::CLASSIC.0);
    assert_eq!(screens(&commands), 1);
    assert_eq!(title(&runner), "Sudoku · Easy 1");
    assert_eq!(runner.app().classic.record(), before);
    let commands = tap(&mut runner, pages::KILLER.0);
    assert_eq!(screens(&commands), 1, "the second time it is at hand");
    assert_eq!(killer(&runner).game().left(), CELLS - 1);
}

#[test]
fn the_app_opens_on_the_kind_played_last_with_the_other_ones_game_at_hand() {
    let mut runner = AppRunner::new(App::default());
    runner.start();
    let mut commands = runner.store_result(found(KIND_KEY, Some(b"killer")));
    commands.extend(runner.store_result(found(classic::saved::KEY, Some(RELEASED))));
    assert_eq!(screens(&commands), 0, "the classic board never flashes by");
    runner.store_result(found(killer::saved::KEY, None));
    assert_eq!(title(&runner), "Killer · Easy 1");
    runner.store_result(kept(killer::saved::KEY));
    let commands = tap(&mut runner, pages::CLASSIC.0);
    assert_eq!(title(&runner), "Sudoku · Medium 2");
    assert!(commands
        .iter()
        .any(|command| matches!(command, Command::SetOrientation(Orientation::Landscape))));
    let commands = tap(&mut runner, pages::KILLER.0);
    assert!(commands
        .iter()
        .any(|command| matches!(command, Command::SetOrientation(Orientation::Portrait))));
}

#[test]
fn a_kind_that_makes_no_sense_or_cannot_be_read_opens_the_classic_game() {
    for answer in [
        found(KIND_KEY, Some(b"")),
        found(KIND_KEY, Some(b"\xff\x00chess")),
        StoreResult::Denied(kobo_sdk::StoreError::NoRoom),
    ] {
        let mut runner = AppRunner::new(App::default());
        runner.start();
        runner.store_result(answer);
        runner.store_result(found(classic::saved::KEY, Some(RELEASED)));
        assert_eq!(title(&runner), "Sudoku · Medium 2");
    }
}

#[test]
fn a_record_of_one_kind_that_cannot_be_read_leaves_the_other_kind_open() {
    for (kind, other, expected) in [
        (Kind::Classic, pages::KILLER.0, "Killer · Easy 1"),
        (Kind::Killer, pages::CLASSIC.0, "Sudoku · Easy 1"),
    ] {
        let mut runner = asked(kind, CLARA_BW_METRICS);
        runner.store_result(found("", Some(b"not a saved game")));
        if kind == Kind::Killer {
            runner.store_result(kept(classic::saved::KEY));
        }
        assert!(on_the_page(&runner, CLARA_BW_METRICS, recover::START_OVER));
        assert!(on_the_page(&runner, CLARA_BW_METRICS, other));
        tap(&mut runner, other);
        for _ in 0..3 {
            runner.store_result(found("", None));
        }
        assert_eq!(title(&runner), expected);
        // The record that could not be read is still waiting where it was.
        let back = if kind == Kind::Classic {
            pages::CLASSIC.0
        } else {
            pages::KILLER.0
        };
        let commands = tap(&mut runner, back);
        assert!(named_saves(&commands)
            .iter()
            .all(|(key, _)| key == KIND_KEY));
        assert!(on_the_page(&runner, CLARA_BW_METRICS, recover::START_OVER));
    }
}

#[test]
fn the_way_across_is_not_offered_or_taken_while_a_copy_is_being_made() {
    let mut runner = starting(CLARA_BW_METRICS);
    runner.store_result(found(classic::saved::KEY, Some(b"not a saved game")));
    tap(&mut runner, recover::START_OVER);
    tap(&mut runner, recover::CONFIRM);
    tap(&mut runner, pages::KILLER.0);
    assert_eq!(runner.app().kind, Kind::Classic);
}

#[test]
fn a_save_of_either_kind_that_was_refused_holds_back_sleep() {
    let mut runner = opened(Kind::Killer, CLARA_BW_METRICS);
    tap(&mut runner, "cell-0");
    runner.store_result(StoreResult::Denied(kobo_sdk::StoreError::NoRoom));
    assert!(!runner.app().can_suspend());
    tap(&mut runner, pages::CLASSIC.0);
    runner.store_result(kept(KIND_KEY));
    assert!(!runner.app().can_suspend(), "the killer game is not saved");
    tap(&mut runner, pages::KILLER.0);
    runner.store_result(kept(KIND_KEY));
    tap(&mut runner, "retry-save");
    runner.store_result(kept(killer::saved::KEY));
    assert!(runner.app().can_suspend());
}

/// The board stays where the hand expects it when the kind changes, and the
/// three verbs at the foot are in the same places.
#[test]
fn the_two_boards_and_their_controls_stand_in_the_same_places() {
    let places = |kind| {
        let runner = opened(kind, CLARA_BW_METRICS);
        let layout = runner
            .app()
            .screen(&runner.context())
            .layout_with(&CLARA_BW_METRICS, &kobo_sdk::Chrome::measuring(true));
        let at = move |name: &str| layout.rect_of_action(action_id(name)).expect("on the page");
        let foot: Vec<_> = [chrome::UNDO, "pencil", "erase", chrome::RULES, chrome::MORE]
            .into_iter()
            .map(&at)
            .collect();
        (foot, at(&cell_name(0)).y, at(&digit_name(1)).width)
    };
    let (classic, killer) = (places(Kind::Classic), places(Kind::Killer));
    assert_eq!(classic.0, killer.0);
    assert!((classic.1 - killer.1).abs() <= 8, "{classic:?} {killer:?}");
}

/// Prints what is where on every panel, for `-- --nocapture`.
#[test]
fn each_kind_leads_to_the_other_on_every_panel_at_every_text_size() {
    let nia = DisplayMetrics {
        width: 758,
        height: 1024,
        pixels_per_inch: 212,
        ..CLARA_BW_METRICS
    };
    for metrics in [CLARA_BW_METRICS, nia] {
        for text_scale in TextScale::STEPS {
            let metrics = DisplayMetrics {
                text_scale,
                ..metrics
            };
            for (kind, other) in [
                (Kind::Classic, pages::KILLER.0),
                (Kind::Killer, pages::CLASSIC.0),
            ] {
                let mut runner = opened(kind, metrics);
                let there = on_the_page(&runner, metrics, other);
                println!("{} {text_scale:?} {kind:?}: {there}", metrics.width);
                if !there {
                    tap(&mut runner, chrome::MORE);
                    assert!(on_the_page(&runner, metrics, other), "{metrics:?} {kind:?}");
                }
            }
        }
    }
}
