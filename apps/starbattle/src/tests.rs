use super::*;
use game::{cells_of, count, one, Level, Position, HISTORY};
use kobo_sdk::{
    AppRunner, Chrome, Command, Node, Screen, StoreError, StoreRequest, TextScale, CLARA_BW_METRICS,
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
    let mut runner = AppRunner::with_metrics(App::default(), metrics);
    runner.start();
    runner.store_result(load(None));
    runner.store_result(ack());
    runner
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
fn saves(commands: &[Command]) -> Vec<Vec<u8>> {
    commands
        .iter()
        .filter_map(|command| match command {
            Command::Store(StoreRequest::Save { value, .. }) => Some(value.clone()),
            _ => None,
        })
        .collect()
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

/// The first puzzle whose rows take `stars` stars.
fn first_with(stars: usize) -> usize {
    game::pack()
        .iter()
        .position(|puzzle| puzzle.stars == stars)
        .unwrap()
}
fn star_names(puzzle: usize) -> Vec<String> {
    cells_of(game::pack()[puzzle].solution)
        .map(draw::cell_name)
        .collect()
}

#[test]
fn there_are_160_puzzles_in_five_sizes_and_no_two_are_the_same() {
    let puzzles = game::pack();
    assert_eq!(puzzles.len(), 160);
    for side in SIDES {
        let of_size = puzzles.iter().filter(|puzzle| puzzle.side == side);
        assert_eq!(of_size.count(), 32, "{side}");
        for level in Level::ALL {
            let numbers: Vec<_> = puzzles
                .iter()
                .filter(|puzzle| puzzle.side == side && puzzle.level == level)
                .map(|puzzle| puzzle.number)
                .collect();
            assert_eq!(numbers, (1..=numbers.len()).collect::<Vec<_>>());
        }
    }
    for (index, puzzle) in puzzles.iter().enumerate() {
        for other in &puzzles[index + 1..] {
            assert!(puzzle.regions != other.regions, "puzzle {index} twice");
        }
    }
}

#[test]
fn every_region_is_in_one_piece_and_every_solution_keeps_the_rules() {
    for (index, puzzle) in game::pack().into_iter().enumerate() {
        let line = index + 1;
        assert_eq!(puzzle.regions.len(), puzzle.squares(), "line {line}");
        assert_eq!(count(puzzle.solution), puzzle.total(), "line {line}");
        for (unit, squares) in puzzle.units().into_iter().enumerate() {
            assert_eq!(
                count(squares & puzzle.solution),
                puzzle.stars,
                "line {line}, unit {unit}"
            );
        }
        for region in puzzle.units().split_off(puzzle.side * 2) {
            let mut reached = one(cells_of(region).next().unwrap());
            loop {
                let more = cells_of(region)
                    .filter(|&cell| {
                        cells_of(reached).any(|other| {
                            cell.abs_diff(other) == puzzle.side
                                || (cell / puzzle.side == other / puzzle.side
                                    && cell.abs_diff(other) == 1)
                        })
                    })
                    .fold(reached, |set, cell| set | one(cell));
                if more == reached {
                    break;
                }
                reached = more;
            }
            assert_eq!(reached, region, "line {line}");
        }
        let game = Game {
            puzzle: index,
            position: Position {
                stars: puzzle.solution,
                ..Position::default()
            },
            ..Game::default()
        };
        assert_eq!(game.broken(&game::pack()), None, "line {line}");
    }
}

#[test]
fn the_puzzles_keep_their_lines_because_saved_games_name_them_by_line() {
    let fingerprint = include_str!("../assets/puzzles.txt")
        .bytes()
        .fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
        });
    assert_eq!(fingerprint, 0x5512_bbff_4fd1_3e36);
}

#[test]
fn a_tap_puts_the_chosen_mark_on_a_square_and_a_second_tap_takes_it_off() {
    let mut runner = ready();
    tap(&mut runner, "cell-3");
    assert_eq!(runner.app().game.position.stars, one(3));
    tap(&mut runner, "tool-dot");
    tap(&mut runner, "cell-3");
    assert_eq!(runner.app().game.position.stars, 0);
    assert_eq!(runner.app().game.position.dots, one(3));
    tap(&mut runner, "cell-3");
    assert!(!runner.app().game.position.started());
    tap(&mut runner, chrome::UNDO);
    assert_eq!(runner.app().game.position.dots, one(3));
    tap(&mut runner, chrome::UNDO);
    assert_eq!(runner.app().game.position.stars, one(3));
    tap(&mut runner, chrome::UNDO);
    tap(&mut runner, chrome::UNDO);
    assert_eq!(runner.app().status(false), chrome::NOTHING_TO_UNDO);
}

#[test]
fn the_line_under_the_board_says_which_rule_the_stars_break() {
    let mut runner = ready();
    assert_eq!(
        runner.app().status(false),
        "1 in each row, column and region"
    );
    tap(&mut runner, "cell-0");
    tap(&mut runner, "cell-7");
    assert_eq!(runner.app().status(false), "Two stars touch");
    tap(&mut runner, "cell-7");
    tap(&mut runner, "cell-4");
    assert_eq!(runner.app().status(false), "Too many stars in row 1");
    tap(&mut runner, "cell-4");
    tap(&mut runner, "cell-30");
    assert_eq!(runner.app().status(false), "Too many stars in column 1");
}

#[test]
fn automatic_dots_leave_alone_every_square_that_can_still_hold_a_star() {
    let puzzles = game::pack();
    let index = first_with(2);
    let solution = puzzles[index].solution;
    let mut game = Game {
        puzzle: index,
        dotting: true,
        ..Game::default()
    };
    assert_eq!(game.dotted(&puzzles), 0, "with no star nothing is out");
    let mut before = 0;
    for cell in cells_of(solution).take(5) {
        game.mark(cell, &puzzles);
        let dotted = game.dotted(&puzzles);
        assert_eq!(dotted & solution, 0);
        assert!(count(dotted) > count(before));
        before = dotted;
    }
    assert_eq!(game.position.dots, 0, "they are worked out and not kept");
    game.undo();
    assert!(count(game.dotted(&puzzles)) < count(before));
}

#[test]
fn a_dot_put_where_there_already_seems_to_be_one_is_answered() {
    let mut runner = ready();
    tap(&mut runner, "auto-dots");
    tap(&mut runner, "cell-0");
    tap(&mut runner, "tool-dot");
    tap(&mut runner, "cell-1");
    assert_eq!(runner.app().status(false), "A star rules this square out.");
    assert_eq!(runner.app().game.position.dots, 0);
    tap(&mut runner, "auto-dots");
    tap(&mut runner, "cell-1");
    assert_eq!(runner.app().game.position.dots, one(1));
}

#[test]
fn every_star_of_a_broken_rule_is_shown_and_no_other() {
    let puzzles = game::pack();
    let mut game = Game::default();
    for cell in [0, 7, 17] {
        game.mark(cell, &puzzles);
    }
    assert_eq!(game.clash(&puzzles), one(0) | one(7));
    game.undo();
    game.undo();
    assert_eq!(game.clash(&puzzles), 0);
}

#[test]
fn steps_alone_solve_a_puzzle_from_empty() {
    let mut runner = ready();
    let mut asked = 0;
    while !runner.app().finished() {
        tap(&mut runner, "step");
        asked += 1;
        assert_eq!(runner.app().view, View::Step, "after {asked} steps");
        tap(&mut runner, "step-apply");
        assert_eq!(runner.app().view, View::Play);
        assert!(asked < 200);
    }
    assert_eq!(
        runner.app().solved_line(),
        format!("{asked} steps were shown.")
    );
}

#[test]
fn a_step_is_not_worked_out_from_a_wrong_mark() {
    let mut runner = ready();
    let star = star_names(0).remove(0);
    tap(&mut runner, "tool-dot");
    tap(&mut runner, &star);
    tap(&mut runner, "step");
    assert_eq!(runner.app().view, View::Play);
    assert_eq!(runner.app().status(false), "A mark is wrong. See More.");
    tap(&mut runner, chrome::MORE);
    assert!(menu_labels(&shown(&runner)).contains(&"Show mistakes".to_owned()));
    tap(&mut runner, "checking");
    assert!(runner.app().game.checking);
    tap(&mut runner, "step");
    assert_eq!(runner.app().status(false), "Fix the wrong mark first.");
}

#[test]
fn restarting_clears_the_board_and_can_be_undone() {
    let mut runner = ready();
    tap(&mut runner, "restart");
    assert_eq!(runner.app().status(false), "The board is already empty.");
    tap(&mut runner, "cell-0");
    tap(&mut runner, "restart");
    assert!(!runner.app().game.position.started());
    tap(&mut runner, chrome::UNDO);
    assert_eq!(runner.app().game.position.stars, one(0));
}

#[test]
fn every_puzzle_keeps_its_own_place() {
    let mut runner = ready();
    tap(&mut runner, "cell-0");
    tap(&mut runner, chrome::NEW_GAME);
    assert_eq!(runner.app().view, View::Puzzles);
    tap(&mut runner, "side-10");
    tap(&mut runner, &draw::puzzle_name(159));
    assert_eq!(runner.app().title(false), "10×10 · Hard 12");
    assert!(!runner.app().game.position.started());
    assert!(runner.app().game.undo.is_empty());
    tap(&mut runner, chrome::NEW_GAME);
    assert_eq!(runner.app().side, 10);
    tap(&mut runner, "side-6");
    tap(&mut runner, &draw::puzzle_name(0));
    assert_eq!(runner.app().game.position.stars, one(0));
    assert!(
        runner.app().game.kept.is_empty(),
        "a puzzle with nothing in it is not kept"
    );
}

#[test]
fn the_last_star_solves_the_puzzle_and_offers_the_next_one() {
    let mut runner = ready();
    let before = runner.app().cell(CLARA_BW_METRICS);
    for name in star_names(0) {
        assert!(!runner.app().finished());
        tap(&mut runner, &name);
    }
    assert!(runner.app().finished());
    assert_eq!(runner.app().solved_line(), "No step was shown.");
    let after = runner.app().cell(CLARA_BW_METRICS);
    assert!(after * 10 >= before * 9, "{before} {after}");
    tap(&mut runner, &star_names(0)[0]);
    assert!(runner.app().finished(), "a stray tap does not reopen it");
    tap(&mut runner, "next-puzzle");
    assert_eq!(runner.app().game.puzzle, 1);
    assert!(runner.app().game.solved.contains(&0));
    tap(&mut runner, "puzzles");
    tap(&mut runner, &draw::puzzle_name(0));
    assert!(!runner.app().game.position.started(), "it opens empty");
    assert!(runner.app().game.solved.contains(&0));
}

#[test]
fn the_next_puzzle_is_an_unsolved_one_of_the_same_size_while_there_is_one() {
    let puzzles = game::pack();
    let mut game = Game {
        puzzle: 31,
        solved: (3..32).collect(),
        ..Game::default()
    };
    assert_eq!(game.next(&puzzles), 0);
    game.solved = (0..32).collect();
    assert_eq!(game.next(&puzzles), 32);
    game.solved = (0..160).collect();
    assert_eq!(game.next(&puzzles), 32);
}

#[test]
fn a_saved_game_comes_back_whole_and_always_fits_its_record() {
    let puzzles = game::pack();
    let begun = |index: usize| Position {
        stars: one(0),
        dots: one(puzzles[index].squares() - 1),
        shown: u16::MAX,
    };
    let game = Game {
        puzzle: 159,
        position: begun(159),
        undo: std::iter::repeat_n(begun(159), HISTORY).collect(),
        tool: Tool::Dot,
        checking: true,
        dotting: true,
        plain: true,
        solved: (0..160).collect(),
        kept: (0..159).map(|index| (index, begun(index))).collect(),
    };
    let bytes = saved::encode(&game, &puzzles).unwrap();
    assert!(bytes.len() < saved::LIMIT, "{}", bytes.len());
    assert_eq!(saved::decode(&bytes, &puzzles).unwrap(), game);
}

#[test]
fn a_record_from_before_the_lists_and_the_settings_were_kept_still_opens() {
    let puzzles = game::pack();
    let game = Game::default();
    let text = String::from_utf8(saved::encode(&game, &puzzles).unwrap()).unwrap();
    let older = text
        .replace("\"solved\":\"\",", "")
        .replace("\"kept\":[],", "")
        .replace("\"auto\":false,", "")
        .replace("\"plain\":false,", "");
    for key in ["solved", "kept", "auto", "plain"] {
        assert!(!older.contains(key), "{key}");
    }
    assert_eq!(saved::decode(older.as_bytes(), &puzzles).unwrap(), game);
}

#[test]
fn a_damaged_or_newer_record_is_left_alone_until_the_owner_starts_over() {
    let puzzles = game::pack();
    let text = String::from_utf8(saved::encode(&Game::default(), &puzzles).unwrap()).unwrap();
    for bytes in [
        Vec::new(),
        b"{}".to_vec(),
        text.replace("\"version\":1", "\"version\":2").into_bytes(),
        // A size the marks do not match, and a puzzle there is not.
        text.replace("\"puzzle\":\"0\"", "\"puzzle\":\"159\"")
            .into_bytes(),
        text.replace("\"puzzle\":\"0\"", "\"puzzle\":\"160\"")
            .into_bytes(),
        text.replace("\"marks\":\"-", "\"marks\":\"x").into_bytes(),
    ] {
        let mut runner = AppRunner::new(App::default());
        runner.start();
        let commands = runner.store_result(load(Some(bytes)));
        assert!(!runner.app().loaded && runner.app().load_error.is_some());
        assert!(saves(&commands).is_empty());
        assert!(saves(&runner.action(action_id("cell-0"))).is_empty());
        runner.action(action_id(recover::START_OVER));
        assert!(saves(&runner.action(action_id(recover::CONFIRM))).is_empty());
        let copied = runner.store_result(StoreResult::Keys(vec![saved::KEY.into()]));
        assert_eq!(saves(&copied).len(), 1);
        runner.store_result(StoreResult::Saved {
            key: "game-unreadable-1".into(),
        });
        assert!(runner.app().loaded);
    }
}

#[test]
fn a_refused_save_is_said_under_the_board_and_retried_from_more() {
    let mut runner = ready();
    runner.action(action_id("cell-0"));
    runner.store_result(StoreResult::Denied(StoreError::NoRoom));
    assert!(runner.app().status(false).starts_with("Not saved"));
    assert!(!runner.app().can_suspend());
    runner.action(action_id("cell-1"));
    runner.action(action_id(chrome::MORE));
    assert_eq!(
        menu_labels(&shown(&runner))[..2],
        [chrome::NEW_GAME_LABEL, "Retry saving"]
    );
    let written = saves(&runner.action(action_id("retry-save")));
    let puzzles = game::pack();
    assert_eq!(
        saved::decode(&written[0], &puzzles).unwrap(),
        runner.app().game
    );
    runner.store_result(ack());
    assert!(runner.app().can_suspend());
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
    let commands = runner.action(action_id("cell-20"));
    let count = |test: fn(&Command) -> bool| commands.iter().filter(|c| test(c)).count();
    assert_eq!(count(|c| matches!(c, Command::SetScreen(_))), 1);
    assert_eq!(count(|c| matches!(c, Command::PutPicture { .. })), 1);
}

#[test]
fn every_screen_fits_every_panel_at_every_text_size() {
    for metrics in panels() {
        for index in [0, first_with(2), 159] {
            let mut runner = ready_on(metrics);
            runner.app_mut().game.puzzle = index;
            assert_fits(&runner, metrics, "a new puzzle");
            tap(&mut runner, "cell-0");
            tap(&mut runner, "auto-dots");
            tap(&mut runner, chrome::MORE);
            assert_fits(&runner, metrics, "More");
            tap(&mut runner, chrome::NEW_GAME);
            assert_fits(&runner, metrics, "the list of puzzles");
            tap(&mut runner, "play");
            runner.app_mut().game.position = Position {
                stars: game::pack()[index].solution,
                ..Position::default()
            };
            assert_fits(&runner, metrics, "a solved puzzle");
            runner.app_mut().game.position = Position::default();
            tap(&mut runner, "tool-dot");
            tap(&mut runner, "cell-0");
            tap(&mut runner, "tool-star");
            tap(&mut runner, "cell-3");
            tap(&mut runner, "tool-dot");
            tap(&mut runner, "cell-4");
            assert_fits(&runner, metrics, "a dot that is there already");
        }
        let mut runner = ready_on(metrics);
        tap(&mut runner, chrome::RULES);
        for page in 0..runner.app().help_pages(&runner.context()).len() {
            assert_fits(&runner, metrics, &format!("rules page {page}"));
            tap(&mut runner, "page-next");
        }
        for side in SIDES {
            runner.action(ActionId::BACK);
            tap(&mut runner, chrome::NEW_GAME);
            tap(&mut runner, &view::side_name(side));
            assert_fits(&runner, metrics, &format!("the list of size {side}"));
            tap(&mut runner, "page-next");
            assert_fits(&runner, metrics, "the next page of the list");
        }
    }
}

#[test]
fn a_board_of_every_size_fills_the_width_of_the_panel_at_the_usual_text_size() {
    for index in (0..160).step_by(32) {
        let mut runner = ready();
        runner.app_mut().game.puzzle = index;
        let app = runner.app();
        let side = draw::side(app.puzzle().side, app.cell(CLARA_BW_METRICS));
        assert!(
            side * 100 >= CLARA_BW_METRICS.content_width() * 90,
            "{side} for puzzle {index}"
        );
    }
}

#[test]
fn the_steps_of_the_largest_puzzles_fit_beside_the_board_on_every_panel() {
    for metrics in panels() {
        let mut runner = ready_on(metrics);
        runner.app_mut().game.puzzle = 159;
        for asked in 0..15 {
            tap(&mut runner, "step");
            assert_eq!(runner.app().view, View::Step);
            let count = runner.app().lesson.as_ref().unwrap().plan.last() + 1;
            for page in 0..count {
                assert_fits(&runner, metrics, &format!("step {asked}, page {page}"));
                if page + 1 < count {
                    tap(&mut runner, "step-next");
                }
            }
            tap(&mut runner, "step-apply");
        }
    }
}
