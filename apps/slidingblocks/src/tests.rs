use super::*;
use crate::game::Play;
use crate::puzzles::{Board, EXIT_ROW};
use kobo_sdk::{AppRunner, Command, StoreError, StoreRequest};
use kobo_ui::{Chrome, LayoutKind, TextScale};

fn loaded(value: Option<Vec<u8>>) -> StoreResult {
    StoreResult::Loaded {
        key: saved::KEY.into(),
        value,
    }
}

fn kept() -> StoreResult {
    StoreResult::Saved {
        key: saved::KEY.into(),
    }
}

fn on_panel(width: i32, height: i32, ppi: i32, scale: TextScale) -> AppRunner<Blocks> {
    let metrics = DisplayMetrics::for_panel(width, height, ppi, scale);
    let mut runner = AppRunner::with_metrics(Blocks::default(), metrics);
    runner.start();
    runner.store_result(loaded(None));
    runner
}

fn ready() -> AppRunner<Blocks> {
    on_panel(1072, 1448, 300, TextScale::Default)
}

fn tap(runner: &mut AppRunner<Blocks>, name: &str) -> Vec<Command> {
    let commands = runner.action(action_id(name));
    let saving = commands
        .iter()
        .any(|command| matches!(command, Command::Store(StoreRequest::Save { .. })));
    if saving {
        assert!(
            screens(&runner.store_result(kept())) == 0,
            "a save that worked changes nothing on the panel"
        );
    }
    commands
}

fn tap_cell(runner: &mut AppRunner<Blocks>, cell: usize) -> Vec<Command> {
    tap(runner, &art::cell_name(cell))
}

fn screens(commands: &[Command]) -> usize {
    commands
        .iter()
        .filter(|command| matches!(command, Command::SetScreen(_)))
        .count()
}

fn pictures(commands: &[Command]) -> usize {
    commands
        .iter()
        .filter(|command| matches!(command, Command::PutPicture { .. }))
        .count()
}

/// Makes one slide of a known way out, with the taps a player would use.
fn make(runner: &mut AppRunner<Blocks>, block: usize, place: usize) {
    let board = runner.app().game.board.clone();
    let landing = board.landing(block, place);
    if board.places(block).len() > 1 {
        tap_cell(runner, board.blocks[block].cells().next().unwrap());
        assert_eq!(runner.app().chosen, Some(block));
        tap_cell(runner, landing);
    } else {
        tap_cell(runner, board.blocks[block].cells().next().unwrap());
    }
    assert_eq!(runner.app().game.board.blocks[block].start, place);
}

fn solve(runner: &mut AppRunner<Blocks>) {
    let way = runner.app().puzzle().way.clone();
    for (block, place) in way {
        make(runner, block, place);
    }
}

const SMALL: &str = "BBB..C.....CAA...C..................";

#[test]
fn every_puzzle_is_let_out_by_its_stored_way_in_the_stored_number_of_moves() {
    let puzzles = puzzles::pack();
    assert_eq!(puzzles.len(), 300);
    for puzzle in &puzzles {
        let slides = puzzle.way.as_slice();
        let (board, play) = Play::replay(puzzle, slides, 0).expect("the stored way is legal");
        assert!(board.is_out(), "{}", puzzle.name());
        assert_eq!(slides.len(), puzzle.fewest, "{}", puzzle.name());
        assert_eq!(play.moves(), puzzle.fewest, "{}", puzzle.name());
    }
}

/// The generator proved every number. This proves a spread of them again with
/// the search the app itself uses, which has to agree with it.
#[test]
fn the_apps_own_search_finds_the_same_fewest_moves() {
    for puzzle in puzzles::pack().iter().step_by(12) {
        let way = puzzle.board.way_out().expect("every puzzle has a way out");
        assert_eq!(way.len(), puzzle.fewest, "{}", puzzle.name());
        let (board, _) = Play::replay(puzzle, &way, 0).expect("the way found is legal");
        assert!(board.is_out());
    }
}

#[test]
fn each_grade_has_75_different_puzzles_and_climbs() {
    let puzzles = puzzles::pack();
    let boards: std::collections::BTreeSet<_> = puzzles.iter().map(|p| p.text).collect();
    assert_eq!(boards.len(), puzzles.len());
    for grade in Grade::ALL {
        let graded: Vec<_> = puzzles.iter().filter(|p| p.grade == grade).collect();
        assert_eq!(graded.len(), 75);
        assert!(graded
            .windows(2)
            .all(|pair| pair[0].fewest <= pair[1].fewest));
        assert_eq!((graded[0].number, graded[74].number), (1, 75));
    }
}

#[test]
fn damaged_boards_are_refused() {
    assert!(Board::parse(SMALL).is_some());
    for bad in [
        "",
        "BBB..C",
        // No black block, one of three squares, and one in the wrong row.
        "BBB..C.....C.....C..................",
        "BBB..C.....CAAA..C..................",
        "AA..................................",
        // A bent block, and a block of one square.
        "BB....B.....AA......................",
        "B...........AA......................",
        // A letter with a gap before it.
        "............AA..DD..................",
    ] {
        assert!(Board::parse(bad).is_none(), "{bad:?}");
    }
}

#[test]
fn a_block_slides_along_its_own_line_until_something_is_in_the_way() {
    let mut board = Board::parse(SMALL).unwrap();
    assert_eq!(
        board.places(0),
        [1, 2, 3],
        "stopped by the block at the edge"
    );
    assert_eq!(board.places(1), [1, 2]);
    assert_eq!(board.places(2), [1, 2, 3]);
    assert!(!board.slide(0, 4));
    assert!(!board.slide(0, 0), "staying put is not a slide");
    assert!(board.slide(2, 3));
    assert!(board.slide(0, 4));
    assert!(board.is_out());
    assert_eq!(board.blocks[0].line, EXIT_ROW);
}

#[test]
fn feeling_for_a_square_with_one_block_counts_as_one_move_or_none() {
    let puzzles = puzzles::pack();
    let mut game = Game::new(0, &puzzles);
    game.board = Board::parse(SMALL).unwrap();
    assert!(game.slide(1, 1) && game.slide(1, 2));
    assert_eq!(game.play.moves(), 1);
    assert!(game.slide(1, 0));
    assert_eq!(game.play.moves(), 0);
    assert!(game.slide(1, 1) && game.slide(2, 1) && game.slide(1, 2));
    assert_eq!(game.play.moves(), 3);
    assert!(game.undo() && game.undo());
    assert_eq!(game.play.moves(), 1);
}

#[test]
fn one_tap_is_one_picture_and_one_screen() {
    let mut runner = ready();
    let block = (0..runner.app().game.board.blocks.len())
        .find(|&block| runner.app().game.board.places(block).len() > 1)
        .expect("some block has a choice");
    let board = runner.app().game.board.clone();
    let on_block = board.blocks[block].cells().next().unwrap();
    let picked = tap_cell(&mut runner, on_block);
    assert_eq!((pictures(&picked), screens(&picked)), (1, 1));
    let landing = board.landing(block, board.places(block)[0]);
    let moved = tap_cell(&mut runner, landing);
    assert_eq!((pictures(&moved), screens(&moved)), (1, 1));
    let menu = tap(&mut runner, chrome::MORE);
    assert_eq!((pictures(&menu), screens(&menu)), (0, 1));
}

#[test]
fn letting_go_of_a_block_leaves_the_board_alone() {
    let mut runner = ready();
    let board = runner.app().game.board.clone();
    let block = (0..board.blocks.len())
        .find(|&block| board.places(block).len() > 1)
        .unwrap();
    let on_block = board.blocks[block].cells().next().unwrap();
    tap_cell(&mut runner, on_block);
    tap_cell(&mut runner, on_block);
    assert_eq!(runner.app().chosen, None);
    assert_eq!(runner.app().game.board, board);
    assert!(runner.app().game.play.slides.is_empty());
}

#[test]
fn an_empty_square_brings_the_only_block_that_can_reach_it() {
    let mut runner = ready();
    runner.app_mut().game.board = Board::parse(SMALL).unwrap();
    // Square 35 is the foot of the last column, where only one block goes.
    tap_cell(&mut runner, 35);
    assert_eq!(runner.app().game.board.blocks[2].start, 3);
    // Two blocks could come to square 5 now, so both are put forward and the
    // one tapped goes there.
    let before = runner.app().game.board.clone();
    let asked = tap_cell(&mut runner, 5);
    assert_eq!((pictures(&asked), screens(&asked)), (1, 1));
    assert_eq!(runner.app().game.board, before);
    assert_eq!(runner.app().line(), TWO_REACH);
    let art = runner.app().board_art(&runner.context());
    assert_eq!((art.held, art.dots), (vec![1, 2], vec![5]));
    tap_cell(&mut runner, 0);
    assert_eq!(runner.app().game.board.blocks[1].start, 3);
    tap_cell(&mut runner, 24);
    assert_eq!(runner.app().line(), NO_REACH);
}

#[test]
fn a_solved_puzzle_says_so_and_leads_to_the_next() {
    let mut runner = ready();
    let fewest = runner.app().puzzle().fewest;
    solve(&mut runner);
    assert_eq!(runner.app().line(), "That is the fewest there is.");
    assert_eq!(runner.app().game.solved.get(&0), Some(&Some(fewest)));
    let after = tap_cell(&mut runner, 0);
    assert_eq!(screens(&after), 0, "a finished board does not answer taps");
    tap(&mut runner, "next");
    assert_eq!(runner.app().game.puzzle, 1);
    assert!(runner.app().game.parked.is_empty());
}

#[test]
fn a_puzzle_solved_with_a_move_shown_is_ticked_without_a_best() {
    let mut runner = ready();
    let mut moves = 0;
    while !runner.app().game.board.is_out() {
        tap(&mut runner, "show-move");
        let app = runner.app();
        let (block, place) = (app.chosen.unwrap(), app.shown.unwrap());
        let left = app.puzzle().fewest - moves;
        assert!(app.line().starts_with(&counted(left, "move", "moves")));
        assert_eq!(app.gain(block, place) == Gain::Leaves, block == 0);
        let landing = app.game.board.landing(block, place);
        tap_cell(&mut runner, landing);
        moves += 1;
    }
    assert_eq!(moves, runner.app().puzzle().fewest);
    assert_eq!(runner.app().game.solved.get(&0), Some(&None));
    // Solving it again unaided does count.
    runner.app_mut().game.restart(&puzzles::pack());
    solve(&mut runner);
    assert_eq!(runner.app().game.solved.get(&0), Some(&Some(moves)));
}

#[test]
fn a_shown_move_says_what_it_is_for() {
    let mut runner = ready();
    runner.app_mut().game.board = Board::parse(SMALL).unwrap();
    // The upright block at the right is all that stands in the way.
    tap(&mut runner, "show-move");
    assert_eq!(runner.app().chosen, Some(2));
    assert_eq!(runner.app().line(), Gain::Clears.line(2));
    let app = runner.app();
    let landing = app.game.board.landing(2, app.shown.unwrap());
    tap_cell(&mut runner, landing);
    tap(&mut runner, "show-move");
    assert_eq!(runner.app().line(), Gain::Leaves.line(1));
}

#[test]
fn every_block_and_every_empty_square_has_one_tap_area_and_none_overlap() {
    for puzzle in puzzles::pack().iter().step_by(20) {
        let plan = Plan::within(978);
        let links = plan.links(&puzzle.board);
        let covered: u32 = links.iter().map(|link| link.width * link.height).sum();
        let inside = plan.side() - (978 / 19) * 2;
        assert_eq!(i32::try_from(covered).unwrap(), inside * inside);
    }
}

#[test]
fn undo_takes_back_a_restart_and_leaving_the_puzzle_forgets_it() {
    let mut runner = ready();
    let (block, place) = runner.app().puzzle().way[0];
    make(&mut runner, block, place);
    let before = runner.app().game.clone();
    tap(&mut runner, "restart");
    assert!(runner.app().game.play.slides.is_empty());
    assert_eq!(runner.app().line(), RESTARTED);
    tap(&mut runner, chrome::UNDO);
    assert_eq!(runner.app().game, before);
    tap(&mut runner, "restart");
    runner.app_mut().open_puzzle(1);
    runner.app_mut().open_puzzle(0);
    tap(&mut runner, chrome::UNDO);
    assert_eq!(runner.app().line(), chrome::NOTHING_TO_UNDO);
}

#[test]
fn the_list_shows_a_puzzle_left_part_way_as_it_was_left() {
    let mut runner = ready();
    let (block, place) = runner.app().puzzle().way[0];
    make(&mut runner, block, place);
    let left = runner.app().game.board.clone();
    runner.app_mut().open_puzzle(1);
    let (board, entry) = runner.app().entry(0);
    assert_eq!((board, entry.progress), (left, Progress::Started));
    solve(&mut runner);
    let (board, entry) = runner.app().entry(1);
    assert_eq!(board, runner.app().puzzle().board);
    assert_eq!(entry.progress, Progress::Solved);
}

#[test]
fn undo_goes_back_to_the_start_and_then_says_there_is_nothing_left() {
    let mut runner = ready();
    let start = runner.app().game.board.clone();
    solve(&mut runner);
    while !runner.app().game.play.slides.is_empty() {
        tap(&mut runner, chrome::UNDO);
    }
    assert_eq!(runner.app().game.board, start);
    tap(&mut runner, chrome::UNDO);
    assert_eq!(runner.app().line(), chrome::NOTHING_TO_UNDO);
}

#[test]
fn leaving_a_puzzle_part_way_keeps_the_place_in_it() {
    let mut runner = ready();
    let (block, place) = runner.app().puzzle().way[0];
    make(&mut runner, block, place);
    let left = runner.app().game.board.clone();
    tap(&mut runner, "puzzles");
    tap(&mut runner, "grade-hard");
    let hard = runner.app().graded()[0];
    tap(&mut runner, &puzzle_name(hard));
    assert_eq!(runner.app().game.puzzle, hard);
    assert_eq!(runner.app().game.parked.len(), 1);
    tap(&mut runner, "puzzles");
    tap(&mut runner, "grade-easy");
    tap(&mut runner, &puzzle_name(0));
    assert_eq!(runner.app().game.board, left);
    assert!(runner.app().game.parked.is_empty());
    assert!(tap(&mut runner, chrome::UNDO).len() > 1);
    assert!(runner.app().game.play.slides.is_empty());
}

#[test]
fn a_record_brings_back_the_board_the_history_and_the_results() {
    let puzzles = puzzles::pack();
    let mut game = Game::new(3, &puzzles);
    for &(block, place) in &puzzles[3].way {
        assert!(game.slide(block, place));
    }
    game.open(120, &puzzles);
    let (block, place) = puzzles[120].way[0];
    assert!(game.slide(block, place));
    game.open(7, &puzzles);
    let (block, place) = puzzles[7].way[0];
    assert!(game.slide(block, place));
    game.play.hints = 2;
    game.solved.insert(9, None);
    let bytes = saved::encode(&game, &puzzles).unwrap();
    assert_eq!(saved::decode(&bytes, &puzzles).unwrap(), game);
}

#[test]
fn a_record_without_set_aside_puzzles_still_opens() {
    let puzzles = puzzles::pack();
    let bytes = format!(
        r#"{{"schema":"slidingblocks.game","version":1,"payload":{{"puzzle":"0","slides":"","hints":"0","board":"{}","solved":"0=99 1=shown"}}}}"#,
        puzzles[0].text
    );
    let game = saved::decode(bytes.as_bytes(), &puzzles).unwrap();
    assert_eq!(game.solved.get(&0), Some(&Some(99)));
    assert_eq!(game.solved.get(&1), Some(&None));
    assert!(game.parked.is_empty());
}

#[test]
fn damaged_and_newer_records_are_refused_and_damaged_set_aside_puzzles_dropped() {
    let puzzles = puzzles::pack();
    let mut game = Game::new(0, &puzzles);
    let (block, place) = puzzles[0].way[0];
    assert!(game.slide(block, place));
    game.open(1, &puzzles);
    let good = String::from_utf8(saved::encode(&game, &puzzles).unwrap()).unwrap();
    assert_eq!(saved::decode(good.as_bytes(), &puzzles).unwrap(), game);
    for (from, to) in [
        ("\"version\":1", "\"version\":2"),
        ("\"puzzle\":\"1\"", "\"puzzle\":\"300\""),
        ("\"puzzle\":\"1\"", "\"puzzle\":\"2\""),
        ("\"slides\":\"\"", "\"slides\":\"A\""),
        ("\"slides\":\"\"", "\"slides\":\"T9\""),
        ("\"solved\":\"\"", "\"solved\":\"0=1\""),
        ("\"solved\":\"\"", "\"solved\":\"nonsense\""),
    ] {
        let bad = good.replacen(from, to, 1);
        assert_ne!(bad, good, "{from}");
        assert!(saved::decode(bad.as_bytes(), &puzzles).is_err(), "{to}");
    }
    assert!(saved::decode(b"", &puzzles).is_err());
    let slides = format!("\"slides\":\"{}\"", puzzles::slides_text([(block, place)]));
    let bad = good.replacen(&slides, "\"slides\":\"A9\"", 1);
    assert_ne!(bad, good);
    assert!(saved::decode(bad.as_bytes(), &puzzles)
        .unwrap()
        .parked
        .is_empty());
}

#[test]
fn an_unreadable_record_is_never_written_over() {
    let mut runner = AppRunner::new(Blocks::default());
    runner.start();
    let commands = runner.store_result(loaded(Some(b"damaged".to_vec())));
    assert!(!commands
        .iter()
        .any(|command| matches!(command, Command::Store(StoreRequest::Save { .. }))));
    tap_cell(&mut runner, 0);
    assert!(!runner.app().loaded);
    runner.action(action_id(recover::START_OVER));
    runner.action(action_id(recover::CONFIRM));
    let commands = runner.store_result(StoreResult::Keys(vec![saved::KEY.into()]));
    assert!(commands.iter().any(|command| matches!(
        command,
        Command::Store(StoreRequest::Save { key, value })
            if key == "game-unreadable-1" && value == b"damaged"
    )));
    runner.store_result(StoreResult::Saved {
        key: "game-unreadable-1".into(),
    });
    assert!(runner.app().loaded);
}

#[test]
fn a_failed_save_keeps_the_moves_and_offers_to_try_again() {
    let mut runner = ready();
    let (block, place) = runner.app().puzzle().way[0];
    let board = runner.app().game.board.clone();
    let on_block = board.blocks[block].cells().next().unwrap();
    runner.action(action_id(&art::cell_name(on_block)));
    if runner.app().chosen.is_some() {
        runner.action(action_id(&art::cell_name(board.landing(block, place))));
    }
    runner.store_result(StoreResult::Denied(StoreError::Unwritable));
    assert!(runner.app().save_failed());
    assert_eq!(runner.app().game.play.slides.len(), 1);
    let screen = runner.app().screen(&runner.context());
    let layout = screen.layout_with(&runner.context().metrics(), &Chrome::measuring(true));
    assert!(layout.rect_of_action(action_id("retry-save")).is_some());
    let retried = runner.action(action_id("retry-save"));
    assert!(retried
        .iter()
        .any(|command| matches!(command, Command::Store(StoreRequest::Save { .. }))));
    runner.store_result(kept());
    assert!(!runner.app().save_failed());
}

#[test]
fn every_screen_fits_every_panel_at_every_text_size() {
    for (width, height, ppi) in [(1072, 1448, 300), (758, 1024, 212), (1404, 1872, 227)] {
        for scale in TextScale::STEPS {
            let mut runner = on_panel(width, height, ppi, scale);
            let metrics = runner.context().metrics();
            let check = |runner: &AppRunner<Blocks>, what: &str| {
                let screen = runner.app().screen(&runner.context());
                let found = screen.diagnostics(&metrics, &Chrome::measuring(true));
                assert!(
                    found.issues.is_empty(),
                    "{width}x{height} {scale:?} {what}: {:?}",
                    found.issues
                );
                found.layout
            };
            let line_shown = |layout: &kobo_ui::Layout, line: &str| {
                layout
                    .nodes
                    .iter()
                    .any(|node| node.text_lines.join(" ") == line)
            };
            // The last Expert puzzle has the longest name and number.
            runner.app_mut().game.puzzle = 299;
            let puzzles = puzzles::pack();
            runner.app_mut().game.restart(&puzzles);
            let mut place = None;
            for notice in [None, Some(TWO_REACH), Some(TOO_LONG), Some(RESTARTED)] {
                runner.app_mut().notice = notice.map(str::to_owned);
                let layout = check(&runner, "board");
                assert!(line_shown(&layout, &runner.app().line()));
                let picture = layout
                    .nodes
                    .iter()
                    .find(|node| matches!(node.kind, LayoutKind::Picture(_)))
                    .unwrap()
                    .rect;
                assert_eq!(
                    *place.get_or_insert(picture),
                    picture,
                    "the board stays put"
                );
                let plan = runner.app().board_plan(&runner.context());
                let side = plan.side();
                assert_eq!(
                    (picture.width, picture.height),
                    (side, side),
                    "drawn as sent"
                );
                let links = plan.links(&runner.app().game.board);
                assert!(links.iter().all(|link| {
                    let square = layout.rect_of_action(link.action).unwrap();
                    square.width.min(square.height) >= metrics.touch_target_minimum()
                }));
            }
            runner.app_mut().menu.read(action_id(chrome::MORE));
            check(&runner, "menu");
            runner.app_mut().menu.close();
            runner.app_mut().game.board.blocks[0].start = 4;
            runner.app_mut().game.play.hints = 12;
            check(&runner, "out");
            for grade in Grade::ALL {
                runner.app_mut().grade = grade;
                runner.app_mut().view = View::List;
                let layout = check(&runner, "list");
                let context = runner.context();
                let plan = runner.app().sheet_plan(&context);
                let (listed, _) = runner.app().listed(plan);
                assert!(!listed.is_empty());
                let last = puzzle_name(listed[listed.len() - 1]);
                let rect = layout.rect_of_action(action_id(&last)).unwrap();
                assert!(rect.width >= metrics.touch_target_minimum());
                assert!(rect.height >= metrics.touch_target_minimum());
            }
            runner.app_mut().view = View::Rules;
            for page in 0..runner.app().rules_pages(&runner.context()).len() {
                runner.app_mut().rules_page = page;
                check(&runner, "rules");
            }
        }
    }
}

#[test]
fn every_puzzle_can_be_reached_by_turning_the_pages_of_its_grade() {
    let mut runner = ready();
    tap(&mut runner, "puzzles");
    let mut met = std::collections::BTreeSet::new();
    for grade in Grade::ALL {
        tap(&mut runner, &grade_name(grade));
        loop {
            let context = runner.context();
            let plan = runner.app().sheet_plan(&context);
            let (listed, (page, pages)) = runner.app().listed(plan);
            met.extend(listed);
            if page + 1 == pages {
                break;
            }
            tap(&mut runner, "page-next");
        }
    }
    assert_eq!(met.len(), 300);
}
