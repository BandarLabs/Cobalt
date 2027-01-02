//! The app as its owner meets it: taps in, screens and saves out.

use super::*;
use kobo_sdk::{Chrome, DisplayMetrics, PictureHandle, TextScale};
use kobo_ui::Node;

fn painted(commands: &[Command]) -> Option<Screen> {
    commands.iter().rev().find_map(|command| match command {
        Command::SetScreen(screen) => Some(screen.clone()),
        _ => None,
    })
}

fn saved(commands: &[Command], wanted: &str) -> Option<Vec<u8>> {
    commands.iter().rev().find_map(|command| match command {
        Command::Store(StoreRequest::Save { key, value }) if key == wanted => Some(value.clone()),
        _ => None,
    })
}

fn loaded(key: &str, value: Option<&[u8]>) -> StoreResult {
    StoreResult::Loaded {
        key: key.to_owned(),
        value: value.map(<[u8]>::to_vec),
    }
}

/// An app that has read back whatever was kept, with nothing sent to it.
fn opened(game: Option<&[u8]>, progress: Option<&[u8]>) -> AppRunner<App> {
    opened_on(kobo_sdk::CLARA_BW_METRICS, game, progress)
}

fn opened_on(
    metrics: DisplayMetrics,
    game: Option<&[u8]>,
    progress: Option<&[u8]>,
) -> AppRunner<App> {
    let mut runner = AppRunner::with_metrics(App::new(), metrics);
    runner.start();
    runner.store_result(loaded(GAME, game));
    runner.store_result(loaded(progress::KEY, progress));
    runner
}

/// The tap that lands on a point of the board being shown.
fn on_point(app: &App, point: usize) -> ActionId {
    let sheet = app.drawn.as_ref().expect("a board is showing").sheet;
    let (x, y) = sheet.centre(point).expect("the point is on the picture");
    let whole = |at: i32| u32::try_from(at).expect("inside the picture");
    ActionId(0x6d00_0000 | (whole(x) << 12) | whole(y))
}

fn tap(runner: &mut AppRunner<App>, point: usize) -> Vec<Command> {
    let action = on_point(runner.app(), point);
    runner.action(action)
}

fn press(runner: &mut AppRunner<App>, name: &str) -> Vec<Command> {
    runner.action(action_id(name))
}

/// Starts a game for two people.
fn two_people(runner: &mut AppRunner<App>, lines: usize) {
    press(runner, "new");
    press(runner, "person");
    press(runner, &format!("lines-{lines}"));
    press(runner, "start");
    assert_eq!(runner.app().page, Page::Game);
}

fn moves(app: &App) -> usize {
    app.table
        .as_ref()
        .map_or(0, |table| table.game.moves().len())
}

/// Lets the computer, or the count, think to the end.
fn think(runner: &mut AppRunner<App>) {
    for _ in 0..1_000 {
        let Some(task) = runner.app().slice else {
            return;
        };
        runner.task_outcome(task, TaskOutcome::Completed(Vec::new()));
    }
    panic!("the thinking never ended");
}

#[test]
fn nineteen_lines_offer_a_stone_first_and_play_it_on_the_second_tap() {
    let mut runner = opened(None, None);
    two_people(&mut runner, 19);
    tap(&mut runner, 60);
    assert_eq!(runner.app().ghost, Some(60));
    assert_eq!(moves(runner.app()), 0);
    // Tapping elsewhere moves it, and the arrows move it one point.
    tap(&mut runner, 80);
    press(&mut runner, "nudge-right");
    press(&mut runner, "nudge-down");
    assert_eq!(runner.app().ghost, Some(100));
    let commands = press(&mut runner, "play-here");
    assert_eq!(moves(runner.app()), 1);
    assert_eq!(runner.app().ghost, None);
    assert!(saved(&commands, GAME).is_some(), "every move is saved");
    tap(&mut runner, 200);
    tap(&mut runner, 200);
    assert_eq!(moves(runner.app()), 2);
}

#[test]
fn an_arrow_steps_over_stones_and_stops_at_the_edge() {
    let mut runner = opened(None, None);
    two_people(&mut runner, 19);
    for point in [1, 1, 2] {
        tap(&mut runner, point);
    }
    press(&mut runner, "play-here");
    tap(&mut runner, 3);
    press(&mut runner, "nudge-left");
    assert_eq!(runner.app().ghost, Some(0), "over the stones at 1 and 2");
    press(&mut runner, "nudge-left");
    press(&mut runner, "nudge-up");
    assert_eq!(runner.app().ghost, Some(0));
}

#[test]
fn nine_lines_play_at_once_unless_asked_to_confirm() {
    let mut runner = opened(None, None);
    two_people(&mut runner, 9);
    tap(&mut runner, 40);
    assert_eq!(moves(runner.app()), 1);
    let commands = press(&mut runner, "confirm");
    assert!(saved(&commands, progress::KEY).is_some());
    tap(&mut runner, 41);
    assert_eq!(moves(runner.app()), 1);
    assert_eq!(runner.app().ghost, Some(41));
    // Back puts the offered stone away before it leaves the page.
    runner.action(ActionId::BACK);
    assert_eq!(runner.app().ghost, None);
    assert_eq!(runner.app().page, Page::Game);
}

#[test]
fn a_move_the_rules_refuse_says_why_and_changes_nothing() {
    let mut runner = opened(None, None);
    two_people(&mut runner, 9);
    tap(&mut runner, 40);
    tap(&mut runner, 40);
    assert_eq!(moves(runner.app()), 1);
    assert_eq!(runner.app().note.as_deref(), Some("There is a stone there"));
}

#[test]
fn the_computer_answers_and_its_answer_is_undone_with_the_move() {
    let mut runner = opened(None, None);
    press(&mut runner, "new");
    press(&mut runner, "start");
    tap(&mut runner, 40);
    assert!(runner.app().thinker.is_some());
    // The board does not take a move while it is thinking.
    tap(&mut runner, 20);
    assert_eq!(moves(runner.app()), 1);
    // Long enough to stand for a slow reader reaching its limit.
    runner.app_mut().thought = Duration::from_secs(60);
    think(&mut runner);
    assert_eq!(moves(runner.app()), 2);
    press(&mut runner, kobo_sdk::game::UNDO);
    assert_eq!(moves(runner.app()), 0);
    assert!(runner.app().thinker.is_none());
}

#[test]
fn leaving_while_the_computer_thinks_stops_it_and_coming_back_starts_it_again() {
    let mut runner = opened(None, None);
    press(&mut runner, "new");
    press(&mut runner, "white");
    press(&mut runner, "start");
    assert!(runner.app().thinker.is_some(), "Black is the computer");
    runner.action(ActionId::BACK);
    assert_eq!(runner.app().page, Page::Home);
    assert!(runner.app().thinker.is_none());
    press(&mut runner, "continue");
    assert!(runner.app().thinker.is_some());
}

#[test]
fn two_passes_start_the_count_and_a_dead_group_can_be_tapped() {
    let mut runner = opened(None, None);
    two_people(&mut runner, 9);
    tap(&mut runner, 40);
    press(&mut runner, "pass");
    press(&mut runner, "pass");
    think(&mut runner);
    let score = |runner: &AppRunner<App>| runner.app().table.as_ref().expect("a table").score();
    let table = runner.app_mut().table.as_mut().expect("a table");
    assert_eq!(table.stage, Stage::Counting);
    table.dead = vec![false; 81];
    assert_eq!(score(&runner).black, 81);
    tap(&mut runner, 40);
    assert_eq!(score(&runner).black, 0);
    tap(&mut runner, 40);
    press(&mut runner, "done");
    let table = runner.app().table.as_ref().expect("a table");
    assert_eq!(table.stage, Stage::Over(Ending::Counted));
    assert_eq!(table.result(), "Black wins by 73.5 points");
}

#[test]
fn giving_up_asks_first_and_cancel_keeps_the_game() {
    let mut runner = opened(None, None);
    two_people(&mut runner, 9);
    tap(&mut runner, 40);
    press(&mut runner, "give-up");
    press(&mut runner, "no");
    let stage = |runner: &AppRunner<App>| runner.app().table.as_ref().expect("a table").stage;
    assert_eq!(stage(&runner), Stage::Playing);
    press(&mut runner, "give-up");
    press(&mut runner, "yes");
    assert_eq!(stage(&runner), Stage::Over(Ending::Resigned(Stone::White)));
}

#[test]
fn the_app_reopens_on_the_game_that_was_left() {
    let mut runner = opened(None, None);
    two_people(&mut runner, 13);
    tap(&mut runner, 40);
    let game = saved(&press(&mut runner, "play-here"), GAME).expect("saved");
    let place = runner.app().progress.encode();
    let again = opened(Some(&game), Some(&place));
    assert_eq!(again.app().page, Page::Game);
    assert_eq!(moves(again.app()), 1);
}

#[test]
fn a_problem_solved_is_remembered_and_the_app_reopens_on_it() {
    let mut runner = opened(None, None);
    press(&mut runner, "problems");
    press(&mut runner, "live");
    let id = runner.app().due(Set::Live).expect("a problem");
    let first = runner
        .app()
        .problems
        .iter()
        .position(|problem| problem.id == id);
    let first = first.expect("the problem");
    press(&mut runner, &format!("problem-{id}"));
    assert_eq!(runner.app().page, Page::Problem);
    for _ in 0..12 {
        let app = runner.app();
        let attempt = app.attempt.clone().expect("an attempt");
        if attempt.solved() {
            break;
        }
        let problem = app.problems[first].clone();
        let right = (0..rules::MAX_LINES * rules::MAX_LINES).find(|&point| {
            let mut tried = attempt.clone();
            tried.play(&problem, point) && (tried.solved() || tried.playing())
        });
        let right = right.expect("a right move");
        tap(&mut runner, right);
        if runner.app().ghost.is_some() {
            press(&mut runner, "play-here");
        }
    }
    assert!(runner.app().progress.solved.contains(id));
    let place = runner.app().progress.encode();
    let again = opened(None, Some(&place));
    assert_eq!(again.app().page, Page::Problem);
    assert!(again.app().attempt.as_ref().is_some_and(Attempt::solved));
}

#[test]
fn progress_that_could_not_be_read_is_never_written_over() {
    let mut runner = AppRunner::new(App::new());
    runner.start();
    runner.store_result(loaded(GAME, None));
    runner.store_result(StoreResult::Denied(StoreError::Unwritable));
    assert!(runner.app().unread);
    press(&mut runner, "problems");
    let commands = press(&mut runner, "live");
    assert_eq!(saved(&commands, progress::KEY), None);
}

/// Everything the shelf and the store hold, answering the app the way the
/// reader does.
#[derive(Default)]
struct Shelf {
    files: std::collections::BTreeMap<String, Vec<u8>>,
    refuse_list: bool,
}

impl Shelf {
    fn answer(&mut self, request: &StoreRequest) -> StoreResult {
        match request {
            StoreRequest::Save { key, .. } if self.refuse_list && key == library::LIST => {
                StoreResult::Denied(StoreError::TooFull)
            }
            StoreRequest::Save { key, value } => {
                self.files.insert(format!("store/{key}"), value.clone());
                StoreResult::Saved { key: key.clone() }
            }
            StoreRequest::Load { key } => StoreResult::Loaded {
                key: key.clone(),
                value: self.files.get(&format!("store/{key}")).cloned(),
            },
            StoreRequest::ShelfRead {
                name,
                offset,
                length,
            } => match self.files.get(name) {
                None => StoreResult::Denied(StoreError::Missing),
                Some(bytes) => {
                    let whole = |at: u32| usize::try_from(at).expect("small");
                    let from = whole(*offset).min(bytes.len());
                    let to = (from + whole(*length)).min(bytes.len());
                    StoreResult::ShelfRead {
                        name: name.clone(),
                        offset: *offset,
                        bytes: bytes[from..to].to_vec(),
                        size: u32::try_from(bytes.len()).expect("small"),
                    }
                }
            },
            StoreRequest::ShelfWrite {
                name,
                offset,
                bytes,
                ..
            } => {
                let file = self.files.entry(name.clone()).or_default();
                file.truncate(usize::try_from(*offset).expect("small"));
                file.extend_from_slice(bytes);
                StoreResult::ShelfWritten {
                    name: name.clone(),
                    size: u32::try_from(file.len()).expect("small"),
                }
            }
            StoreRequest::ShelfRemove { name } => {
                self.files.remove(name);
                StoreResult::ShelfRemoved { name: name.clone() }
            }
            other => panic!("the app never asks this: {other:?}"),
        }
    }

    /// Answers everything the app asks until it asks nothing more.
    fn settle(&mut self, runner: &mut AppRunner<App>, commands: Vec<Command>) {
        let mut waiting: std::collections::VecDeque<Command> = commands.into();
        while let Some(command) = waiting.pop_front() {
            if let Command::Store(request) = command {
                let answer = self.answer(&request);
                waiting.extend(runner.store_result(answer));
            }
        }
    }

    fn send(&mut self, title: &str, text: &str) -> String {
        let sha256 = kobo_net::sha256::hex_digest(text.as_bytes());
        let sent = kobo_inbox::Sent {
            file: kobo_inbox::file_name(&sha256, "sgf"),
            title: title.to_owned(),
            kind: "sgf".to_owned(),
            bytes: text.len() as u64,
            sha256,
        };
        let list = self.files.get(kobo_inbox::MANIFEST);
        let mut files = list.map_or_else(Vec::new, |list| {
            kobo_inbox::decode(list).expect("this test wrote it")
        });
        files.push(sent.clone());
        self.files
            .insert(kobo_inbox::MANIFEST.to_owned(), kobo_inbox::encode(&files));
        self.files.insert(sent.file.clone(), text.into());
        sent.file
    }

    fn open(&mut self) -> AppRunner<App> {
        let mut runner = AppRunner::new(App::new());
        let commands = runner.start();
        self.settle(&mut runner, commands);
        runner
    }
}

const RECORD: &str = "(;GM[1]SZ[19]PB[One]PW[Two]RE[B+2];B[pd]C[A comment];W[dp](;B[pp])(;B[dd]))";

#[test]
fn a_sent_record_is_copied_listed_and_then_taken_away() {
    let mut shelf = Shelf::default();
    let good = shelf.send("My game", RECORD);
    let bad = shelf.send("Not a game", "hello");
    let runner = shelf.open();
    let library = &runner.app().library;
    assert_eq!(library.kept.len(), 1);
    assert_eq!(library.kept[0].title, "One and Two");
    assert!(!shelf.files.contains_key(&good));
    assert!(!shelf.files.contains_key(&bad));
    assert_eq!(shelf.files[&library.kept[0].file], RECORD.as_bytes());
    // The list of sent files still names them, which must do no harm.
    let again = shelf.open();
    assert_eq!(again.app().library.kept.len(), 1);
    assert_eq!(again.app().library.notice, None);
}

#[test]
fn a_sent_record_stays_when_the_list_cannot_be_saved() {
    let mut shelf = Shelf {
        refuse_list: true,
        ..Shelf::default()
    };
    let sent = shelf.send("My game", RECORD);
    let runner = shelf.open();
    assert!(runner.app().library.kept.is_empty());
    assert!(runner.app().library.notice.is_some());
    assert!(shelf.files.contains_key(&sent), "to be tried again");
    shelf.refuse_list = false;
    assert_eq!(shelf.open().app().library.kept.len(), 1);
}

#[test]
fn a_record_opens_steps_and_reopens_where_it_was_left() {
    let mut shelf = Shelf::default();
    shelf.send("My game", RECORD);
    let mut runner = shelf.open();
    for name in ["records", "record-0", "next-move", "next-move"] {
        let commands = press(&mut runner, name);
        shelf.settle(&mut runner, commands);
    }
    assert_eq!(runner.app().page, Page::Record);
    let viewer = runner.app().viewer.clone().expect("a record");
    assert_eq!(viewer.number(), 2);
    // The second way on, at D16.
    let commands = tap(&mut runner, 60);
    shelf.settle(&mut runner, commands);
    let runner = shelf.open();
    assert_eq!(runner.app().page, Page::Record);
    let viewer = runner.app().viewer.as_ref().expect("a record");
    assert_eq!(viewer.number(), 3);
    assert_eq!(viewer.shown().0.last, Some(60));
}

#[test]
fn a_finished_game_is_kept_once_and_can_be_removed() {
    let mut shelf = Shelf::default();
    let mut runner = shelf.open();
    for name in ["new", "person", "start", "give-up", "yes", "keep"] {
        let commands = press(&mut runner, name);
        shelf.settle(&mut runner, commands);
    }
    assert_eq!(runner.app().library.kept.len(), 1);
    assert!(runner.app().table.as_ref().is_some_and(|table| table.kept));
    // Every request has to be answered, this one too, or the answers after it
    // are given to the wrong ones.
    let commands = runner.action(ActionId::BACK);
    shelf.settle(&mut runner, commands);
    for name in ["records", "record-0", "remove", "yes"] {
        let commands = press(&mut runner, name);
        shelf.settle(&mut runner, commands);
    }
    assert!(runner.app().library.kept.is_empty());
    assert!(!shelf.files.keys().any(|name| name.starts_with("record-")));
}

#[test]
fn a_place_kept_in_the_first_versions_only_old_game_still_opens() {
    // The first version came with one record, under this name.
    let place = b"go-place-v1\nplace record\nconfirm no\nrecord ear-reddening-1846 0 34\nsolved s1";
    let mut runner = opened(None, Some(place));
    assert_eq!(runner.app().page, Page::Record);
    let viewer = runner.app().viewer.as_ref().expect("a record");
    assert_eq!(viewer.number(), 34);
    assert_eq!(viewer.record().length(0), 325);
    press(&mut runner, "remove");
    assert_eq!(runner.app().asking, None, "it is part of the app");
    runner.action(ActionId::BACK);
    assert_eq!(runner.app().page, Page::Masters);
}

#[test]
fn a_reader_can_try_moves_in_an_old_game_and_go_back_to_it() {
    let mut runner = opened(None, None);
    press(&mut runner, "masters");
    press(&mut runner, "master-0");
    press(&mut runner, "next-move");
    let trial = |runner: &AppRunner<App>| {
        let viewer = runner.app().viewer.as_ref().expect("a record");
        viewer.trial.as_ref().map_or(0, |trial| trial.moves().len())
    };
    for point in [180, 181] {
        tap(&mut runner, point);
        assert_eq!(runner.app().ghost, Some(point));
        press(&mut runner, "play-here");
    }
    assert_eq!(trial(&runner), 2);
    press(&mut runner, "last-move");
    assert_eq!(trial(&runner), 1);
    press(&mut runner, "to-game");
    assert_eq!(trial(&runner), 0);
    let viewer = runner.app().viewer.as_ref().expect("a record");
    assert_eq!(viewer.number(), 1);
}

#[test]
fn a_finished_game_can_be_gone_through_and_shows_who_led() {
    let mut runner = opened(None, None);
    two_people(&mut runner, 9);
    for point in [40, 30, 31, 39, 48] {
        tap(&mut runner, point);
    }
    press(&mut runner, "give-up");
    press(&mut runner, "yes");
    press(&mut runner, "review");
    assert_eq!(runner.app().page, Page::Record);
    let place = runner.app().progress.encode();
    press(&mut runner, "graph");
    think(&mut runner);
    let survey = runner.app().survey.as_ref().expect("a survey");
    assert!(survey.done());
    assert_eq!(survey.stops, [0, 1, 2, 3, 4, 5]);
    // A tap at the left end of the graph goes to the start.
    runner.action(ActionId(0x6d00_0000 | (60 << 12) | 100));
    let viewer = runner.app().viewer.as_ref().expect("a record");
    assert_eq!(viewer.number(), 0);
    press(&mut runner, "open-move");
    assert_eq!(runner.app().page, Page::Record);
    runner.action(ActionId::BACK);
    assert_eq!(runner.app().page, Page::Game);
    // It opens again where it was left, out of the game that is still kept.
    let game = runner.app().table.as_ref().expect("a table").encode();
    let again = opened(Some(&game), Some(&place));
    assert_eq!(again.app().page, Page::Record);
}

#[test]
fn a_rematch_keeps_every_choice() {
    let mut runner = opened(None, None);
    press(&mut runner, "new");
    for name in [
        "lines-13",
        "hard",
        "white",
        "territory",
        "komi-less",
        "start",
    ] {
        press(&mut runner, name);
    }
    let setup = runner.app().table.as_ref().expect("a table").setup();
    assert_eq!((setup.lines, setup.komi_halves), (13, 11));
    press(&mut runner, "give-up");
    press(&mut runner, "yes");
    press(&mut runner, "again");
    let table = runner.app().table.as_ref().expect("a table");
    assert_eq!(table.stage, Stage::Playing);
    assert_eq!(table.setup(), setup);
}

#[test]
fn a_move_can_be_shown_and_the_score_guessed_without_changing_the_game() {
    let mut runner = opened(None, None);
    two_people(&mut runner, 9);
    tap(&mut runner, 40);
    press(&mut runner, "advice");
    assert!(runner.app().advising);
    tap(&mut runner, 41);
    assert_eq!(moves(runner.app()), 1, "the board waits while it looks");
    runner.app_mut().thought = Duration::from_secs(60);
    think(&mut runner);
    let shown = runner.app().advice.expect("a move");
    assert_eq!(moves(runner.app()), 1);
    press(&mut runner, "guess");
    think(&mut runner);
    assert!(runner.app().guess.is_some() && runner.app().advice.is_none());
    tap(&mut runner, shown);
    assert_eq!(moves(runner.app()), 2);
    assert!(runner.app().guess.is_none());
}

#[test]
fn the_lessons_lead_from_one_to_the_next_and_are_remembered() {
    let mut runner = opened(None, None);
    press(&mut runner, "learn");
    press(&mut runner, "lesson-0");
    tap(&mut runner, 12);
    assert!(runner.app().progress.learned.contains(&0));
    press(&mut runner, "lesson-next");
    assert_eq!(
        runner.app().pupil.as_ref().map(|pupil| pupil.index),
        Some(1)
    );
    let place = runner.app().progress.encode();
    let again = opened(None, Some(&place));
    assert_eq!(again.app().page, Page::Lesson);
    assert_eq!(again.app().pupil.as_ref().map(|pupil| pupil.index), Some(1));
    assert_eq!(again.app().due_lesson(), 1);
}

#[test]
fn a_problem_from_an_old_book_is_played_for_both_sides_and_marked_by_hand() {
    let mut runner = opened(None, None);
    press(&mut runner, "problems");
    press(&mut runner, "gokyo");
    press(&mut runner, "problem-g1-1");
    assert_eq!(runner.app().page, Page::Old);
    let open = (0..361).find(|&point| runner.app().may_try(point));
    let point = open.expect("somewhere to play");
    tap(&mut runner, point);
    if runner.app().ghost.is_some() {
        press(&mut runner, "play-here");
    }
    let place = runner.app().progress.encode();
    let again = opened(None, Some(&place));
    assert_eq!(again.app().page, Page::Old);
    let trying = again.app().trying.as_ref().expect("a problem");
    assert_eq!(trying.trail(), [point]);
    assert!(!runner.app().is_solved("g1-1"));
    press(&mut runner, "solved");
    assert!(runner.app().is_solved("g1-1"));
    press(&mut runner, "next");
    assert_eq!(runner.app().at_problem(), Some((Set::Gokyo, "g1-2")));
}

/// A tap on the board and the name of a button are both plain numbers, and
/// the two must never be taken for each other on a page that has both.
#[test]
fn no_button_beside_a_board_is_taken_for_a_tap_on_it() {
    let beside = [
        "pass",
        "play-here",
        "confirm",
        "give-up",
        "play-on",
        "done",
        "keep",
        "again",
        "answer",
        "next",
        "next-move",
        "last-move",
        "comment",
        "go-to",
        "remove",
        "yes",
        "no",
        "advice",
        "guess",
        "letters",
        "review",
        "graph",
        "open-move",
        "to-game",
        "solved",
        "lesson-again",
        "lesson-next",
        "new",
    ];
    for name in beside.into_iter().chain(screens::NUDGES) {
        assert_eq!(action_id(name).picture_point(), None, "{name}");
    }
}

#[test]
fn every_problem_opens_from_its_list() {
    let mut runner = opened(None, None);
    for set in Set::ALL {
        for id in runner.app().listed(set) {
            runner.app_mut().page = Page::List(set);
            press(&mut runner, &format!("problem-{id}"));
            assert_eq!(runner.app().at_problem(), Some((set, id)));
        }
    }
}

// Every page on every panel.

fn panels() -> Vec<DisplayMetrics> {
    kobo_profile::SUPPORTED_PROFILES
        .iter()
        .flat_map(|profile| {
            [TextScale::Default, TextScale::Largest].map(|text_scale| DisplayMetrics {
                width: i32::try_from(profile.width).expect("width"),
                height: i32::try_from(profile.height).expect("height"),
                pixels_per_inch: i32::from(profile.pixels_per_inch),
                text_scale,
            })
        })
        .collect()
}

fn fits(screen: &Screen, metrics: DisplayMetrics, what: &str) {
    let chrome = Chrome::measuring(true);
    let found = screen.diagnostics(&metrics, &chrome);
    assert!(
        !found.has_errors(),
        "{what} on {metrics:?}: {:#?}",
        found.issues
    );
    let layout = screen.layout_with(&metrics, &chrome);
    assert!(
        layout.content_used() <= layout.content.height,
        "{what} runs past the foot on {metrics:?}"
    );
}

/// The board must be drawn pixel for pixel, or its lines blur and a tap lands
/// beside the point it was meant for.
fn board_is_whole(screen: &Screen, metrics: DisplayMetrics, what: &str) {
    let source = screen.nodes.iter().find_map(|node| match node {
        Node::Picture { handle, source, .. } if *handle == PictureHandle(1) => Some(*source),
        _ => None,
    });
    let source = source.expect("a board");
    let layout = screen.layout_with(&metrics, &Chrome::measuring(true));
    let rect = layout
        .rect_of_action(ActionId::PICTURE_POINT)
        .expect("the board answers a tap");
    let whole = |side: i32| u32::try_from(side).expect("a size");
    assert_eq!(
        (whole(rect.width), whole(rect.height)),
        source,
        "{what} on {metrics:?}"
    );
}

#[test]
fn every_board_page_fits_every_panel_and_keeps_the_board_in_place() {
    for metrics in panels() {
        for lines in SIZES {
            let mut runner = opened_on(metrics, None, None);
            two_people(&mut runner, lines);
            press(&mut runner, "confirm");
            let place = |screen: &Screen| {
                screen
                    .layout_with(&metrics, &Chrome::measuring(true))
                    .rect_of_action(ActionId::PICTURE_POINT)
            };
            let plain = painted(&press(&mut runner, "pass")).expect("a page");
            fits(&plain, metrics, "a game");
            board_is_whole(&plain, metrics, "a game");
            let offered = painted(&tap(&mut runner, 0)).expect("a page");
            fits(&offered, metrics, "a stone on offer");
            board_is_whole(&offered, metrics, "a stone on offer");
            assert_eq!(place(&plain), place(&offered), "the board moved");
            runner.action(ActionId::BACK);
            press(&mut runner, "pass");
            press(&mut runner, "pass");
            think(&mut runner);
            let counted = painted(&press(&mut runner, "done")).expect("a page");
            fits(&counted, metrics, "a finished game");
            assert_eq!(place(&plain), place(&counted), "the board moved");
        }
    }
}

#[test]
fn every_other_page_fits_every_panel() {
    for metrics in panels() {
        let mut runner = opened_on(metrics, None, None);
        let check = |runner: &mut AppRunner<App>, names: &[&str]| {
            for name in names {
                let page = painted(&press(runner, name));
                let page = page.unwrap_or_else(|| panic!("{name} drew nothing on {metrics:?}"));
                fits(&page, metrics, name);
            }
        };
        check(&mut runner, &["rules"]);
        // On to the last page, where a tap changes nothing.
        while let Some(page) = painted(&press(&mut runner, "page-on")) {
            fits(&page, metrics, "the rules");
        }
        runner.action(ActionId::BACK);
        check(
            &mut runner,
            &[
                "new", "hard", "white", "person", "more", "more", "lines-19", "start", "pass",
            ],
        );
        runner.action(ActionId::BACK);
        // With a game to replace, which the page says.
        check(&mut runner, &["new", "computer"]);
        runner.action(ActionId::BACK);
        runner.action(ActionId::BACK);
        check(&mut runner, &["records"]);
        runner.action(ActionId::BACK);
        check(&mut runner, &["masters", "page-on"]);
        runner.action(ActionId::BACK);
        check(&mut runner, &["problems", "live"]);
        runner.action(ActionId::BACK);
        check(&mut runner, &["gokyo"]);
        runner.action(ActionId::BACK);
        let home = painted(&runner.action(ActionId::BACK)).expect("a page");
        fits(&home, metrics, "home with a game in it");
        check(&mut runner, &["learn", "page-on"]);
    }
}

#[test]
fn every_problem_fits_the_smallest_and_the_largest_panel() {
    let all = panels();
    let small = all.iter().min_by_key(|panel| panel.width * panel.height);
    let large = all.iter().max_by_key(|panel| panel.width * panel.height);
    for metrics in [small, large].into_iter().flatten() {
        let mut runner = opened_on(*metrics, None, None);
        for set in Set::ALL {
            // The old books have hundreds, of the same few shapes.
            let step = if set.is_book() { 23 } else { 3 };
            for id in runner.app().listed(set).into_iter().step_by(step) {
                runner.app_mut().page = Page::List(set);
                let screen = painted(&press(&mut runner, &format!("problem-{id}")));
                let screen = screen.expect("a problem");
                fits(&screen, *metrics, id);
                board_is_whole(&screen, *metrics, id);
            }
        }
    }
}

#[test]
fn every_lesson_fits_every_panel_and_its_board_stays_where_it_is() {
    for metrics in panels() {
        let mut runner = opened_on(metrics, None, None);
        for index in 0..lessons::ALL.len() {
            let what = lessons::ALL[index].title;
            runner.app_mut().page = Page::Lessons;
            let asked = painted(&press(&mut runner, &format!("lesson-{index}")));
            let asked = asked.expect("a page");
            let place = |screen: &Screen| {
                screen
                    .layout_with(&metrics, &Chrome::measuring(true))
                    .rect_of_action(ActionId::PICTURE_POINT)
            };
            fits(&asked, metrics, what);
            board_is_whole(&asked, metrics, what);
            for done in [false, true] {
                let pupil = runner.app_mut().pupil.as_mut().expect("a lesson");
                (pupil.done, pupil.missed) = (done, !done);
                // Nothing is drawn when there is nothing to say.
                let Some(said) = painted(&runner.resume()) else {
                    continue;
                };
                fits(&said, metrics, what);
                assert_eq!(place(&asked), place(&said), "{what} on {metrics:?}");
            }
        }
    }
}

#[test]
fn a_record_and_its_other_pages_fit_every_panel() {
    for metrics in panels() {
        let mut runner = opened_on(metrics, None, None);
        let records = sgf::read(RECORD.as_bytes()).expect("a record");
        let app = runner.app_mut();
        app.viewer = Some(Viewer::new("record-1.sgf".to_owned(), records, 0, 0));
        app.page = Page::Record;
        for (name, what) in [
            ("next-move", "a record"),
            ("comment", "a comment"),
            ("back", "a record"),
            ("go-to", "going to a move"),
            ("back", "a record"),
            ("graph", "who led"),
        ] {
            let commands = if name == "back" {
                runner.action(ActionId::BACK)
            } else {
                press(&mut runner, name)
            };
            let screen = painted(&commands).expect("a page");
            fits(&screen, metrics, what);
            if what == "a record" {
                board_is_whole(&screen, metrics, what);
            }
        }
    }
}
