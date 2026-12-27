use super::*;
use crate::grid::HISTORY;
use crate::tests::{killer, opened, saves};
use crate::{recover, App, Kind, KoboApp};
use game::{bit, Position};
use kobo_sdk::{
    AppRunner, Chrome, Command, Node, Screen, StoreError, StoreResult, TextScale, CLARA_BW_METRICS,
};

fn load(value: Option<Vec<u8>>) -> StoreResult {
    StoreResult::Loaded {
        key: saved::KEY.into(),
        value,
    }
}
fn ack() -> StoreResult {
    StoreResult::Saved {
        key: saved::KEY.into(),
    }
}
fn ready() -> AppRunner<App> {
    ready_on(CLARA_BW_METRICS)
}
fn ready_on(metrics: DisplayMetrics) -> AppRunner<App> {
    opened(Kind::Killer, metrics)
}
fn tap(runner: &mut AppRunner<App>, name: &str) -> Vec<Command> {
    let commands = runner.action(action_id(name));
    runner.store_result(ack());
    commands
}
fn shown(runner: &AppRunner<App>) -> Screen {
    runner.app().screen(&runner.context())
}
fn menu_labels(screen: &Screen) -> Vec<String> {
    screen
        .overlay
        .iter()
        .flat_map(|overlay| &overlay.nodes)
        .filter_map(|node| match node {
            Node::Button { label, .. } => Some(label.clone()),
            _ => None,
        })
        .collect()
}
/// Fills in the whole board but for `leave` squares, the last in reading
/// order.
fn nearly_done(puzzle: usize, leave: usize) -> Game {
    let puzzles = game::pack();
    let mut game = Game {
        puzzle,
        ..Game::default()
    };
    for cell in 0..CELLS - leave {
        game.position.board[cell] = puzzles[puzzle].solution[cell];
    }
    game
}
/// Every panel and text size the app is drawn for.
fn panels() -> Vec<DisplayMetrics> {
    let nia = DisplayMetrics {
        width: 758,
        height: 1024,
        pixels_per_inch: 212,
        ..CLARA_BW_METRICS
    };
    let mut panels = Vec::new();
    for metrics in [CLARA_BW_METRICS, nia] {
        for text_scale in TextScale::STEPS {
            panels.push(DisplayMetrics {
                text_scale,
                ..metrics
            });
        }
    }
    panels
}
/// Checks that everything on a screen fits, and that the picture is drawn at
/// the size it was painted.
fn assert_fits(runner: &AppRunner<App>, metrics: DisplayMetrics, what: &str) {
    let screen = shown(runner);
    let chrome = Chrome::measuring(true);
    let report = screen.diagnostics(&metrics, &chrome);
    assert!(
        !report.has_errors(),
        "{what} on {metrics:?}: {:?}",
        report.issues
    );
    let layout = screen.layout_with(&metrics, &chrome);
    for line in layout.nodes.iter().flat_map(|node| &node.text_lines) {
        assert!(!line.ends_with('…'), "{what} on {metrics:?}: {line}");
    }
    for node in &screen.nodes {
        if let Node::Picture { id, source, .. } = node {
            let layout = screen.layout_with(&metrics, &chrome);
            let rect = layout
                .nodes
                .iter()
                .find(|node| node.id == *id)
                .map(|node| (node.rect.width, node.rect.height));
            let painted = (
                i32::try_from(source.0).unwrap(),
                i32::try_from(source.1).unwrap(),
            );
            assert_eq!(rect, Some(painted), "{what} on {metrics:?}");
        }
    }
}

#[test]
fn there_are_forty_puzzles_at_each_grade_and_no_two_are_the_same() {
    let puzzles = game::pack();
    assert_eq!(puzzles.len(), 120);
    for level in Level::ALL {
        let numbers: Vec<_> = puzzles
            .iter()
            .filter(|puzzle| puzzle.level == level)
            .map(|puzzle| puzzle.number)
            .collect();
        assert_eq!(numbers, (1..=40).collect::<Vec<_>>(), "{level:?}");
    }
    for (index, puzzle) in puzzles.iter().enumerate() {
        for other in &puzzles[index + 1..] {
            assert_ne!(puzzle.cage_of, other.cage_of);
            assert_ne!(puzzle.solution, other.solution);
        }
    }
}

#[test]
fn every_cage_is_in_one_piece_and_repeats_no_digit() {
    for (line, puzzle) in game::pack().iter().enumerate() {
        for cage in &puzzle.cages {
            assert!((2..=5).contains(&cage.cells.len()), "line {}", line + 1);
            let digits = cage
                .cells
                .iter()
                .fold(0, |bits, &cell| bits | bit(puzzle.solution[cell]));
            assert_eq!(digits.count_ones() as usize, cage.cells.len());
            let mut reached = vec![cage.cells[0]];
            let mut next = 0;
            while let Some(&cell) = reached.get(next) {
                next += 1;
                for &other in &cage.cells {
                    let beside = (cell / 9 == other / 9 && cell.abs_diff(other) == 1)
                        || cell.abs_diff(other) == 9;
                    if beside && !reached.contains(&other) {
                        reached.push(other);
                    }
                }
            }
            assert_eq!(reached.len(), cage.cells.len(), "line {}", line + 1);
        }
        assert_eq!(
            puzzle
                .cages
                .iter()
                .map(|cage| u32::from(cage.sum))
                .sum::<u32>(),
            405
        );
    }
}

#[test]
fn the_puzzles_keep_their_lines_because_saved_games_name_them_by_line() {
    let fingerprint = include_str!("../../assets/killer.txt")
        .bytes()
        .fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
        });
    assert_eq!(fingerprint, 0x94bf_02ab_7432_fabd);
}
#[test]
fn a_digit_goes_in_and_out_of_the_notes_it_rules_out_and_undo_brings_them_back() {
    let puzzles = game::pack();
    let mut game = Game::default();
    assert!(game.fill_notes(&puzzles));
    assert!(!game.fill_notes(&puzzles), "a second time changes nothing");
    let noted = game.position.clone();
    let digit = puzzles[0].solution[0];
    game.position.selected = Some(0);
    assert!(game.enter(digit, &puzzles));
    assert_eq!(game.position.notes[0], 0);
    for cell in 1..CELLS {
        if puzzles[0].sees(0, cell) {
            assert_eq!(game.position.notes[cell] & bit(digit), 0, "{cell}");
        } else {
            assert_eq!(game.position.notes[cell], noted.notes[cell], "{cell}");
        }
    }
    assert!(game.undo());
    assert_eq!(game.position.notes, noted.notes);
}

#[test]
fn a_note_is_refused_over_a_digit_until_the_digit_is_erased() {
    let mut runner = ready();
    tap(&mut runner, "cell-4");
    tap(&mut runner, "digit-5");
    tap(&mut runner, "pencil");
    tap(&mut runner, "digit-6");
    assert_eq!(
        killer(&runner).status(false),
        "Erase this answer to add notes."
    );
    tap(&mut runner, "erase");
    tap(&mut runner, "digit-6");
    assert_eq!(killer(&runner).game.position.notes[4], bit(6));
    assert_eq!(killer(&runner).game.left(), CELLS);
}

#[test]
fn the_line_over_the_board_says_what_the_cage_still_needs() {
    let mut runner = ready();
    assert_eq!(killer(&runner).status(false), "Choose a square");
    let puzzles = game::pack();
    let cage = puzzles[0]
        .cages
        .iter()
        .find(|cage| cage.cells.len() == 3)
        .unwrap();
    let sum = cage.sum;
    tap(&mut runner, &cell_name(cage.cells[0]));
    assert_eq!(
        killer(&runner).status(false),
        format!("Cage of {sum} in 3 squares")
    );
    let digit = puzzles[0].solution[cage.cells[0]];
    tap(&mut runner, &digit_name(digit));
    assert_eq!(
        killer(&runner).status(false),
        format!("Cage {sum} needs {} in 2 squares", sum - digit)
    );
    for &cell in &cage.cells[1..] {
        tap(&mut runner, &cell_name(cell));
        tap(&mut runner, &digit_name(puzzles[0].solution[cell]));
    }
    assert_eq!(killer(&runner).status(false), format!("Cage {sum} is full"));
}

#[test]
fn a_step_is_shown_a_page_at_a_time_and_then_fills_in_a_right_digit() {
    let mut runner = ready();
    tap(&mut runner, chrome::MORE);
    assert!(menu_labels(&shown(&runner)).contains(&"Show a step".to_owned()));
    tap(&mut runner, "step");
    assert_eq!(killer(&runner).view, View::Step);
    assert_eq!(killer(&runner).game.position.shown, 1);
    let count = killer(&runner).lesson.as_ref().unwrap().plan.last() + 1;
    for _ in 1..count {
        tap(&mut runner, "step-next");
    }
    tap(&mut runner, "step-fill");
    assert_eq!(killer(&runner).view, View::Play);
    assert!(killer(&runner).lesson.is_none());
    let app = killer(&runner);
    assert_eq!(app.game.left(), CELLS - 1);
    assert!(!app.game.any_wrong(&app.puzzles));
    tap(&mut runner, chrome::UNDO);
    assert_eq!(killer(&runner).game.left(), CELLS);
    assert_eq!(
        killer(&runner).game.position.shown,
        1,
        "having seen a step is not undone"
    );
}

#[test]
fn a_step_is_not_worked_out_from_a_wrong_digit() {
    let mut runner = ready();
    let wrong = killer(&runner).puzzles[0].solution[0] % 9 + 1;
    tap(&mut runner, "cell-0");
    tap(&mut runner, &digit_name(wrong));
    tap(&mut runner, "step");
    assert_eq!(killer(&runner).view, View::Play);
    assert_eq!(killer(&runner).status(false), "A digit is wrong. See More.");
    assert_eq!(killer(&runner).game.position.shown, 0);
}

#[test]
fn cage_sums_open_over_the_board_and_close_again() {
    let mut runner = ready();
    tap(&mut runner, "sums");
    assert_eq!(killer(&runner).view, View::Play);
    assert_eq!(
        killer(&runner).status(false),
        "Choose a square in the cage."
    );
    tap(&mut runner, "cell-0");
    tap(&mut runner, "sums");
    assert_eq!(menu_labels(&shown(&runner)), ["Close"]);
    runner.action(ActionId::BACK);
    assert_eq!(killer(&runner).view, View::Play);
    tap(&mut runner, "cell-1");
    assert_eq!(killer(&runner).view, View::Play);
    tap(&mut runner, "cell-1");
    assert_eq!(killer(&runner).view, View::Sums, "the chosen square again");
}

#[test]
fn restarting_asks_first_clears_the_board_and_can_be_undone() {
    let mut runner = ready();
    tap(&mut runner, "restart");
    assert_eq!(killer(&runner).status(false), "The board is already empty.");
    tap(&mut runner, "cell-0");
    tap(&mut runner, "digit-1");
    tap(&mut runner, "restart");
    assert_eq!(killer(&runner).view, View::Restart);
    runner.action(ActionId::BACK);
    assert_eq!(
        killer(&runner).game.left(),
        CELLS - 1,
        "Back clears nothing"
    );
    tap(&mut runner, "restart");
    tap(&mut runner, "confirm-restart");
    assert_eq!(killer(&runner).view, View::Play);
    assert_eq!(killer(&runner).game.left(), CELLS);
    tap(&mut runner, chrome::UNDO);
    assert_eq!(killer(&runner).game.left(), CELLS - 1);
}

#[test]
fn every_puzzle_keeps_its_own_place() {
    let mut runner = ready();
    tap(&mut runner, "cell-0");
    tap(&mut runner, "digit-1");
    tap(&mut runner, chrome::NEW_GAME);
    assert_eq!(killer(&runner).view, View::Puzzles);
    tap(&mut runner, "hard");
    tap(&mut runner, &draw::puzzle_name(85));
    assert_eq!(killer(&runner).game.puzzle, 85);
    assert_eq!(killer(&runner).title(false), "Killer · Hard 6");
    assert_eq!(killer(&runner).game.left(), CELLS);
    assert!(killer(&runner).game.undo.is_empty());
    tap(&mut runner, chrome::NEW_GAME);
    assert_eq!(killer(&runner).level, Level::Hard);
    tap(&mut runner, "easy");
    tap(&mut runner, &draw::puzzle_name(0));
    assert_eq!(killer(&runner).game.position.board[0], 1);
    assert!(
        killer(&runner).game.kept.is_empty(),
        "a puzzle with nothing in it is not kept"
    );
}

#[test]
fn the_last_digit_solves_the_puzzle_and_offers_the_next_one() {
    let mut runner = ready();
    runner.app_mut().killer.as_mut().unwrap().game = nearly_done(0, 1);
    let digit = killer(&runner).puzzles[0].solution[80];
    tap(&mut runner, "cell-80");
    let before = killer(&runner).fit(CLARA_BW_METRICS);
    tap(&mut runner, &digit_name(digit % 9 + 1));
    assert!(killer(&runner)
        .status(false)
        .starts_with("Some digits are wrong"));
    tap(&mut runner, &digit_name(digit));
    assert!(killer(&runner).finished());
    assert_eq!(killer(&runner).solved_line(), "No step was shown.");
    let after = killer(&runner).fit(CLARA_BW_METRICS);
    assert!(after.cell * 10 >= before.cell * 9, "{before:?} {after:?}");
    tap(&mut runner, "erase");
    tap(&mut runner, "digit-1");
    assert!(killer(&runner).finished(), "a stray tap does not reopen it");
    tap(&mut runner, "next-puzzle");
    assert_eq!(killer(&runner).game.puzzle, 1);
    assert!(killer(&runner).game.solved.contains(&0));
    tap(&mut runner, "puzzles");
    tap(&mut runner, &draw::puzzle_name(0));
    assert_eq!(killer(&runner).game.left(), CELLS, "solved ones open empty");
    assert!(killer(&runner).game.solved.contains(&0));
}

#[test]
fn the_next_puzzle_is_an_unsolved_one_of_the_same_grade_while_there_is_one() {
    let puzzles = game::pack();
    let mut game = Game {
        puzzle: 39,
        solved: (3..40).collect(),
        ..Game::default()
    };
    assert_eq!(game.next(&puzzles), 0);
    game.solved = (0..40).collect();
    assert_eq!(game.next(&puzzles), 40);
    game.solved = (0..120).collect();
    assert_eq!(game.next(&puzzles), 40);
}

#[test]
fn a_saved_game_comes_back_whole_and_always_fits_its_record() {
    let puzzles = game::pack();
    let full = Position {
        board: puzzles[0].solution,
        notes: [0; CELLS],
        selected: Some(80),
        shown: u16::MAX,
    };
    let noted = Position {
        board: [0; CELLS],
        notes: [game::FULL; CELLS],
        ..full.clone()
    };
    let game = Game {
        puzzle: 119,
        position: full,
        undo: std::iter::repeat_n(noted.clone(), HISTORY).collect(),
        pencil: true,
        checking: true,
        solved: (0..120).collect(),
        kept: (0..119).map(|index| (index, noted.clone())).collect(),
    };
    let bytes = saved::encode(&game).unwrap();
    assert!(bytes.len() < saved::LIMIT, "{}", bytes.len());
    assert_eq!(saved::decode(&bytes, &puzzles).unwrap(), game);
}

#[test]
fn a_record_from_before_solved_and_kept_puzzles_still_opens() {
    let game = Game::default();
    let text = String::from_utf8(saved::encode(&game).unwrap()).unwrap();
    let older = text
        .replace("\"solved\":\"\",", "")
        .replace("\"kept\":[],", "");
    assert!(!older.contains("solved") && !older.contains("kept"));
    assert_eq!(
        saved::decode(older.as_bytes(), &game::pack()).unwrap(),
        game
    );
}

#[test]
fn a_damaged_or_newer_record_is_left_alone_until_the_owner_starts_over() {
    let text = String::from_utf8(saved::encode(&Game::default()).unwrap()).unwrap();
    for bytes in [
        Vec::new(),
        b"{}".to_vec(),
        text.replace("\"version\":1", "\"version\":2").into_bytes(),
        text.replace("\"puzzle\":\"0\"", "\"puzzle\":\"120\"")
            .into_bytes(),
        text.replace("\"selected\":\"none\"", "\"selected\":\"81\"")
            .into_bytes(),
        text.replace("\"solved\":\"\"", "\"solved\":\"4,200\"")
            .into_bytes(),
    ] {
        let mut runner = crate::tests::asked(Kind::Killer, CLARA_BW_METRICS);
        let commands = runner.store_result(load(Some(bytes)));
        runner.store_result(ack());
        assert!(!killer(&runner).keep.loaded && killer(&runner).keep.load_error.is_some());
        assert!(saves(&commands).is_empty());
        assert!(saves(&runner.action(action_id("cell-0"))).is_empty());
        runner.action(action_id(recover::START_OVER));
        assert!(saves(&runner.action(action_id(recover::CONFIRM))).is_empty());
        let copied = runner.store_result(StoreResult::Keys(vec![saved::KEY.into()]));
        assert_eq!(saves(&copied).len(), 1);
        runner.store_result(StoreResult::Saved {
            key: "killer-unreadable-1".into(),
        });
        assert!(killer(&runner).keep.loaded);
    }
}

#[test]
fn a_refused_save_is_said_over_the_board_and_retried_from_more() {
    let mut runner = ready();
    runner.action(action_id("cell-0"));
    runner.store_result(StoreResult::Denied(StoreError::NoRoom));
    assert!(killer(&runner).status(false).starts_with("Not saved"));
    assert!(!runner.app().can_suspend());
    runner.action(action_id("digit-3"));
    runner.action(action_id(chrome::MORE));
    assert_eq!(
        menu_labels(&shown(&runner))[..2],
        [chrome::NEW_GAME_LABEL, "Retry saving"]
    );
    let written = saves(&runner.action(action_id("retry-save")));
    let puzzles = game::pack();
    assert_eq!(
        saved::decode(&written[0], &puzzles).unwrap(),
        killer(&runner).game
    );
    runner.store_result(ack());
    assert!(runner.app().can_suspend());
}

#[test]
fn with_no_square_chosen_a_digit_key_shades_its_digit_and_writes_nothing() {
    let mut runner = ready();
    tap(&mut runner, "digit-4");
    assert_eq!(killer(&runner).lit, Some(4));
    assert_eq!(killer(&runner).status(false), "Every 4 is shaded");
    assert_eq!(killer(&runner).game.left(), CELLS);
    tap(&mut runner, "digit-4");
    assert_eq!(killer(&runner).status(false), "Choose a square");
    tap(&mut runner, "digit-4");
    tap(&mut runner, "cell-3");
    assert_eq!(killer(&runner).lit, None);
}

#[test]
fn the_list_turns_its_pages_and_opens_where_the_puzzle_on_the_board_is() {
    let mut runner = ready();
    tap(&mut runner, chrome::NEW_GAME);
    assert_eq!(killer(&runner).page, 0);
    let mut turned = 0;
    loop {
        tap(&mut runner, "page-next");
        if killer(&runner).page == turned {
            break;
        }
        turned = killer(&runner).page;
    }
    assert!(turned > 0, "forty puzzles take more than one page");
    tap(&mut runner, &draw::puzzle_name(39));
    assert_eq!(killer(&runner).game.puzzle, 39);
    tap(&mut runner, chrome::NEW_GAME);
    assert_eq!(killer(&runner).page, turned);
}

#[test]
fn the_digit_keys_are_a_thumb_tall_at_the_usual_text_size() {
    let fit = killer(&ready()).fit(CLARA_BW_METRICS);
    assert!(fit.keys >= CLARA_BW_METRICS.tenth_mm(90), "{fit:?}");
}

#[test]
fn a_save_that_goes_through_does_not_draw_the_screen_again() {
    let mut runner = ready();
    runner.action(action_id("cell-0"));
    assert!(!runner
        .store_result(ack())
        .iter()
        .any(|command| matches!(command, Command::SetScreen(_))));
}

#[test]
fn one_tap_sends_one_picture_and_one_screen() {
    let mut runner = ready();
    let commands = runner.action(action_id("cell-40"));
    let count = |test: fn(&Command) -> bool| commands.iter().filter(|c| test(c)).count();
    assert_eq!(count(|c| matches!(c, Command::SetScreen(_))), 1);
    assert_eq!(count(|c| matches!(c, Command::PutPicture { .. })), 1);
}

#[test]
fn every_screen_fits_every_panel_at_every_text_size() {
    for metrics in panels() {
        let mut runner = ready_on(metrics);
        assert_fits(&runner, metrics, "a new puzzle");
        tap(&mut runner, "fill-notes");
        tap(&mut runner, "cell-40");
        tap(&mut runner, "pencil");
        assert_fits(&runner, metrics, "a chosen square");
        tap(&mut runner, "erase");
        tap(&mut runner, "erase");
        assert_fits(&runner, metrics, "an empty square erased");
        tap(&mut runner, chrome::MORE);
        assert_fits(&runner, metrics, "More");
        tap(&mut runner, "sums");
        assert_fits(&runner, metrics, "cage sums");
        tap(&mut runner, "play");
        tap(&mut runner, chrome::NEW_GAME);
        assert_fits(&runner, metrics, "the list of puzzles");
        tap(&mut runner, "page-next");
        assert_fits(&runner, metrics, "the next page of the list");
        tap(&mut runner, "play");
        tap(&mut runner, chrome::RULES);
        for page in 0..killer(&runner).help_pages(&runner.context()).len() {
            assert_fits(&runner, metrics, &format!("rules page {page}"));
            tap(&mut runner, pages::HELP_NEXT);
        }
        runner.action(ActionId::BACK);
        tap(&mut runner, "cell-0");
        tap(&mut runner, "digit-1");
        tap(&mut runner, "restart");
        assert_fits(&runner, metrics, "asking before a restart");
        tap(&mut runner, "play");
        runner.app_mut().killer.as_mut().unwrap().game = nearly_done(0, 0);
        assert_fits(&runner, metrics, "a solved puzzle");
    }
}

#[test]
fn the_board_fills_the_width_of_the_panel_at_the_usual_text_size() {
    let side = draw::side(killer(&ready()).fit(CLARA_BW_METRICS).cell);
    assert!(
        side * 100 >= CLARA_BW_METRICS.content_width() * 88,
        "{side}"
    );
}

#[test]
fn the_steps_of_a_hard_puzzle_fit_beside_the_board_on_every_panel() {
    let hard = 80;
    for metrics in panels() {
        let mut runner = ready_on(metrics);
        tap(&mut runner, "puzzles");
        tap(&mut runner, "hard");
        tap(&mut runner, &draw::puzzle_name(hard));
        for _ in 0..6 {
            tap(&mut runner, "step");
            let count = killer(&runner).lesson.as_ref().unwrap().plan.last() + 1;
            for page in 0..count {
                assert_fits(&runner, metrics, &format!("step {page} of {count}"));
                if page + 1 < count {
                    tap(&mut runner, "step-next");
                }
            }
            tap(&mut runner, "step-fill");
        }
    }
}
