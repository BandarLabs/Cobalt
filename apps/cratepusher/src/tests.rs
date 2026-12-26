use super::*;
use crate::levels::{TALLEST, WIDEST};
use crate::yard::pushes_in;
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

fn on_panel(width: i32, height: i32, ppi: i32, scale: TextScale) -> AppRunner<CratePusher> {
    let metrics = DisplayMetrics::for_panel(width, height, ppi, scale);
    let mut runner = AppRunner::with_metrics(CratePusher::default(), metrics);
    runner.start();
    runner.store_result(loaded(None));
    runner
}

fn ready() -> AppRunner<CratePusher> {
    on_panel(1072, 1448, 300, TextScale::Default)
}

fn tap(runner: &mut AppRunner<CratePusher>, name: &str) -> Vec<Command> {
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

fn tap_cell(runner: &mut AppRunner<CratePusher>, cell: usize) -> Vec<Command> {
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

/// The first crate of the level being played that can be pushed, with where
/// it can go.
fn a_push(runner: &AppRunner<CratePusher>) -> (usize, Vec<(usize, String)>) {
    let app = runner.app();
    (0..app.level().floor.len())
        .filter(|&cell| app.game.yard.crates[cell])
        .map(|cell| (cell, app.game.yard.pushes(app.level(), cell)))
        .find(|(_, routes)| !routes.is_empty())
        .expect("every level starts with a crate that can move")
}

/// Pushes the last crates of a level along its stored solution.
fn solve(runner: &mut AppRunner<CratePusher>) {
    let app = runner.app_mut();
    for leg in yard::legs(app.levels[app.game.level].solution) {
        assert!(app.game.take(leg.to_owned(), &app.levels));
    }
}

/// A room with one crate in the open, one square from the wall above it.
fn small() -> Level {
    let text = "9-1|1|R\n#######\n#     #\n# @$. #\n#     #\n#######";
    let mut lines = text.lines();
    let head = lines.next().unwrap();
    Level::parse(head, &lines.collect::<Vec<_>>()).unwrap()
}

#[test]
fn every_level_is_solved_by_its_stored_solution_in_the_stored_number_of_pushes() {
    let levels = levels::pack();
    assert!(levels.len() == 314, "{}", levels.len());
    for level in &levels {
        let mut yard = Yard::new(level);
        assert!(!yard.is_done(level), "{}", level.key);
        assert!(yard.follow(level, level.solution), "{}", level.key);
        assert!(yard.is_done(level), "{}", level.key);
        assert_eq!(pushes_in(level.solution), level.fewest, "{}", level.key);
    }
}

#[test]
fn every_level_is_small_enough_to_tap_and_none_comes_twice() {
    let levels = levels::pack();
    let keys: std::collections::BTreeSet<_> = levels.iter().map(|level| level.key).collect();
    assert_eq!(keys.len(), levels.len());
    for level in &levels {
        assert!(
            level.width <= WIDEST && level.height <= TALLEST,
            "{}",
            level.key
        );
        let squares = level.floor.iter().filter(|&&floor| floor).count();
        assert!(squares <= 128, "{} has a tap area for each", level.key);
    }
}

#[test]
fn levels_run_from_the_fewest_pushes_to_the_most_with_every_grade_filled() {
    let levels = levels::pack();
    assert!(levels
        .windows(2)
        .all(|pair| pair[0].fewest <= pair[1].fewest));
    for grade in Grade::ALL {
        let graded: Vec<_> = levels.iter().filter(|l| l.grade == grade).collect();
        assert!(graded.len() >= 30, "{} has {}", grade.name(), graded.len());
        for (index, level) in graded.iter().enumerate() {
            assert_eq!(level.number, index + 1);
        }
    }
}

#[test]
fn damaged_levels_are_refused() {
    let parse = |rows: &[&str]| Level::parse("9-1|1|R", rows);
    assert!(parse(&["#####", "#@$.#", "#####"]).is_some());
    assert!(parse(&["#####", "# $.#", "#####"]).is_none(), "no keeper");
    assert!(parse(&["#####", "#@$ #", "#####"]).is_none(), "no mark");
    assert!(
        parse(&["#####", "#@$. ", "#####"]).is_none(),
        "a gap in the wall"
    );
    assert!(parse(&[]).is_none());
    assert!(Level::parse("9-1|one|R", &["#####", "#@$.#", "#####"]).is_none());
    assert!(Level::parse("9-1", &["#####", "#@$.#", "#####"]).is_none());
}

#[test]
fn the_rules_allow_one_crate_to_be_pushed_and_none_to_be_pulled() {
    let level = Level::parse("9-1|1|R", &["#######", "#@$$..#", "#######"]).unwrap();
    let mut yard = Yard::new(&level);
    assert!(!yard.follow(&level, "R"), "two crates in a row do not move");
    assert!(
        !yard.follow(&level, "r"),
        "a walk does not go through a crate"
    );
    assert!(!yard.follow(&level, "l"), "nor through a wall");
    assert!(!yard.follow(&level, "x"));
    assert_eq!(
        yard,
        Yard::new(&level),
        "a refused step leaves nothing moved"
    );
    let level = small();
    let mut yard = Yard::new(&level);
    assert!(yard.follow(&level, "Rl"));
    assert!(yard.is_done(&level), "walking away leaves the crate behind");
}

#[test]
fn taking_steps_back_ends_at_the_start() {
    for level in levels::pack().iter().step_by(10) {
        let mut yard = Yard::new(level);
        let legs = yard::legs(level.solution);
        assert_eq!(legs.concat(), level.solution);
        for leg in &legs {
            assert!(yard.follow(level, leg));
        }
        for leg in legs.iter().rev() {
            yard.unfollow(level, leg);
        }
        assert_eq!(yard, Yard::new(level), "{}", level.key);
    }
}

#[test]
fn every_dot_is_where_its_steps_really_leave_the_crate() {
    for level in levels::pack().iter().step_by(10) {
        let yard = Yard::new(level);
        for cell in (0..level.floor.len()).filter(|&cell| yard.crates[cell]) {
            for (to, steps) in yard.pushes(level, cell) {
                let mut after = yard.clone();
                assert!(after.follow(level, &steps), "{}", level.key);
                assert!(!after.crates[cell] && after.crates[to], "{}", level.key);
            }
        }
    }
}

#[test]
fn a_crate_in_a_corner_is_said_to_be_stuck_and_one_by_the_wall_of_a_mark_is_not() {
    let level = small();
    let mut yard = Yard::new(&level);
    assert!(yard.stuck(&level).is_empty());
    // Round under the crate and up: it is against the top wall, with no mark
    // along it.
    assert!(yard.follow(&level, "drU"));
    assert_eq!(yard.stuck(&level).len(), 1);
}

#[test]
fn two_crates_wedged_along_a_wall_are_stuck_unless_they_are_on_their_marks() {
    let rows = [
        "########", "#      #", "# $@$  #", "# .. . #", "#  $   #", "########",
    ];
    let level = Level::parse("9-1|1|R", &rows).unwrap();
    let mut yard = Yard::new(&level);
    let at = |x: usize, y: usize| y * level.width + x;
    yard.crates.fill(false);
    // Side by side against the wall above, where neither moves again.
    yard.crates[at(3, 1)] = true;
    yard.crates[at(4, 1)] = true;
    assert_eq!(yard.stuck(&level), [at(3, 1), at(4, 1)]);
    // Four in a square, two of them home.
    yard.crates.fill(false);
    for cell in [at(2, 3), at(3, 3), at(2, 2), at(3, 2)] {
        yard.crates[cell] = true;
    }
    assert_eq!(yard.stuck(&level), [at(2, 2), at(3, 2)]);
}

#[test]
fn no_stored_solution_passes_through_a_floor_said_to_be_stuck() {
    for level in &levels::pack() {
        let mut yard = Yard::new(level);
        for leg in yard::legs(level.solution) {
            yard.follow(level, leg);
            assert!(yard.stuck(level).is_empty(), "{}", level.key);
        }
    }
}

#[test]
fn undo_takes_back_a_restart_and_leaving_the_level_forgets_it() {
    let mut runner = ready();
    let (cell, routes) = a_push(&runner);
    tap_cell(&mut runner, cell);
    tap_cell(&mut runner, routes[0].0);
    let before = runner.app().game.clone();
    tap(&mut runner, "restart");
    assert!(runner.app().game.play.turns.is_empty());
    assert_eq!(runner.app().line(), RESTARTED);
    tap(&mut runner, chrome::UNDO);
    assert_eq!(runner.app().game, before);
    tap(&mut runner, "restart");
    tap(&mut runner, "levels");
    tap(&mut runner, &level_name(1));
    tap(&mut runner, "levels");
    tap(&mut runner, &level_name(0));
    tap(&mut runner, chrome::UNDO);
    assert_eq!(runner.app().line(), chrome::NOTHING_TO_UNDO);
}

#[test]
fn the_solution_opens_where_the_crates_already_are() {
    let mut runner = ready();
    let legs = yard::legs(runner.app().level().solution);
    let app = runner.app_mut();
    assert!(app.game.take(legs[0].to_owned(), &app.levels));
    tap(&mut runner, "solution");
    assert_eq!(runner.app().view, View::Solution(1));
}

#[test]
fn the_list_shows_a_level_left_part_way_as_it_was_left() {
    let mut runner = ready();
    let (cell, routes) = a_push(&runner);
    tap_cell(&mut runner, cell);
    tap_cell(&mut runner, routes[0].0);
    let left = runner.app().game.yard.clone();
    let (_, yard, entry) = runner.app().entry(0);
    assert_eq!((yard, entry.progress), (left.clone(), Progress::Started));
    runner.app_mut().open_level(1);
    let (_, yard, entry) = runner.app().entry(0);
    assert_eq!((yard, entry.progress), (left, Progress::Started));
    solve(&mut runner);
    let (_, yard, entry) = runner.app().entry(1);
    assert_eq!(yard, Yard::new(runner.app().level()));
    assert_eq!(entry.progress, Progress::Solved);
    assert!(entry
        .facts
        .contains(&runner.app().level().collection_name()));
}

#[test]
fn one_tap_is_one_picture_and_one_screen() {
    let mut runner = ready();
    let (cell, routes) = a_push(&runner);
    let picked = tap_cell(&mut runner, cell);
    assert_eq!((pictures(&picked), screens(&picked)), (1, 1));
    assert_eq!(runner.app().chosen, Some(cell));
    let (to, steps) = &routes[routes.len() - 1];
    let pushed = tap_cell(&mut runner, *to);
    assert_eq!((pictures(&pushed), screens(&pushed)), (1, 1));
    assert!(runner.app().game.yard.crates[*to]);
    assert_eq!(runner.app().game.play.pushes(), pushes_in(steps));
    let menu = tap(&mut runner, chrome::MORE);
    assert_eq!((pictures(&menu), screens(&menu)), (0, 1));
}

#[test]
fn letting_go_of_a_crate_leaves_it_where_it_was() {
    let mut runner = ready();
    let before = runner.app().game.clone();
    let (cell, _) = a_push(&runner);
    tap_cell(&mut runner, cell);
    tap_cell(&mut runner, cell);
    assert_eq!(runner.app().chosen, None);
    assert_eq!(runner.app().game, before);
}

#[test]
fn walks_between_pushes_are_one_step_to_take_back() {
    let mut runner = ready();
    let app = runner.app();
    let start = app.game.yard.keeper;
    let near: Vec<usize> = (0..app.level().floor.len())
        .filter(|&cell| cell != start && app.level().floor[cell] && !app.game.yard.crates[cell])
        .filter(|&cell| app.game.yard.walk(app.level(), cell).is_some())
        .collect();
    tap_cell(&mut runner, near[0]);
    tap_cell(&mut runner, near[1]);
    assert_eq!(runner.app().game.yard.keeper, near[1]);
    assert_eq!(runner.app().game.play.turns.len(), 1);
    assert_eq!(runner.app().game.play.pushes(), 0);
    tap(&mut runner, chrome::UNDO);
    assert_eq!(runner.app().game.yard.keeper, start);
    tap(&mut runner, chrome::UNDO);
    assert_eq!(runner.app().line(), chrome::NOTHING_TO_UNDO);
}

#[test]
fn a_solved_level_says_so_and_leads_to_the_next() {
    let mut runner = ready();
    let fewest = runner.app().level().fewest;
    let key = runner.app().level().key;
    solve(&mut runner);
    assert_eq!(
        runner.app().line(),
        "That is the fewest there is.",
        "{fewest}"
    );
    assert_eq!(runner.app().game.solved.get(key), Some(&Some(fewest)));
    let before = runner.app().game.clone();
    let cell = runner.app().level().keeper;
    tap_cell(&mut runner, cell);
    assert_eq!(runner.app().game, before, "a finished level takes no taps");
    tap(&mut runner, "next");
    assert_eq!(runner.app().game.level, 1);
    assert!(runner.app().game.parked.is_empty());
}

#[test]
fn the_solution_leaves_the_game_alone_and_withholds_the_best() {
    let mut runner = ready();
    let yard = runner.app().game.yard.clone();
    let key = runner.app().level().key;
    tap(&mut runner, "solution");
    let legs = yard::legs(runner.app().level().solution).len();
    for leg in 1..=legs {
        let commands = tap(&mut runner, "page-next");
        assert_eq!(runner.app().view, View::Solution(leg));
        assert_eq!((pictures(&commands), screens(&commands)), (1, 1));
    }
    let art = runner.app().solution_art(&runner.context(), legs);
    assert!(art.yard.is_done(runner.app().level()));
    assert!(art.chosen.is_some_and(|cell| art.yard.crates[cell]));
    tap(&mut runner, "page-next");
    assert_eq!(runner.app().view, View::Solution(legs));
    runner.action(ActionId::BACK);
    assert_eq!(runner.app().view, View::Play);
    assert_eq!(runner.app().game.yard, yard);
    solve(&mut runner);
    assert_eq!(runner.app().game.solved.get(key), Some(&None));
}

#[test]
fn leaving_a_level_part_way_keeps_the_place_in_it() {
    let mut runner = ready();
    let (cell, routes) = a_push(&runner);
    tap_cell(&mut runner, cell);
    tap_cell(&mut runner, routes[0].0);
    let left = runner.app().game.yard.clone();
    tap(&mut runner, "levels");
    tap(&mut runner, "grade-expert");
    let other = runner.app().graded()[0];
    tap(&mut runner, &level_name(other));
    assert_eq!(runner.app().game.level, other);
    assert_eq!(runner.app().game.parked.len(), 1);
    tap(&mut runner, "levels");
    tap(&mut runner, &level_name(0));
    assert_eq!(runner.app().game.yard, left);
    assert!(runner.app().game.parked.is_empty());
    tap(&mut runner, chrome::UNDO);
    assert!(runner.app().game.play.turns.is_empty());
}

/// A game with a level under way, one set aside and two results.
fn a_game(levels: &[Level]) -> Game {
    let mut game = Game::new(2, levels);
    assert!(game.take(levels[2].solution.to_owned(), levels));
    for level in [90, 7] {
        game.open(level, levels);
        let leg = yard::legs(levels[level].solution)[0];
        assert!(game.take(leg.to_owned(), levels));
    }
    game.play.shown = true;
    game.solved.insert(levels[9].key.to_owned(), None);
    game
}

#[test]
fn a_record_brings_back_the_floor_the_history_and_the_results() {
    let levels = levels::pack();
    let game = a_game(&levels);
    let bytes = saved::encode(&game, &levels).unwrap();
    assert_eq!(saved::decode(&bytes, &levels).unwrap(), game);
}

#[test]
fn a_record_from_another_version_keeps_results_for_levels_not_here() {
    let levels = levels::pack();
    let bytes = format!(
        r#"{{"schema":"cratepusher.game","version":1,"payload":{{"level":"{}","turns":"","shown":false,"solved":"8-1=30 8-2=shown"}}}}"#,
        levels[4].key
    );
    let game = saved::decode(bytes.as_bytes(), &levels).unwrap();
    assert_eq!(game.level, 4);
    assert_eq!(game.solved.get("8-1"), Some(&Some(30)));
    assert_eq!(game.solved.get("8-2"), Some(&None));
    assert!(game.parked.is_empty());
}

#[test]
fn damaged_and_newer_records_are_refused_and_damaged_set_aside_levels_dropped() {
    let levels = levels::pack();
    let game = a_game(&levels);
    let good = String::from_utf8(saved::encode(&game, &levels).unwrap()).unwrap();
    let level = format!("\"level\":\"{}\"", levels[7].key);
    let turns = format!("\"turns\":\"{}\"", game.play.turns.join(" "));
    for (from, to) in [
        ("\"version\":1", "\"version\":2"),
        (level.as_str(), "\"level\":\"9-9\""),
        (turns.as_str(), "\"turns\":\"lrudLRUDL\""),
        ("\"solved\":\"", "\"solved\":\"nonsense "),
    ] {
        let bad = good.replacen(from, to, 1);
        assert_ne!(bad, good, "{from}");
        assert!(saved::decode(bad.as_bytes(), &levels).is_err(), "{to}");
    }
    assert!(saved::decode(b"", &levels).is_err());
    assert_eq!(game.parked.len(), 1);
    let parked = format!("\"level\":\"{}\"", levels[90].key);
    let bad = good.replacen(&parked, "\"level\":\"9-9\"", 1);
    assert_ne!(bad, good);
    let read = saved::decode(bad.as_bytes(), &levels).unwrap();
    assert!(read.parked.is_empty());
    assert_eq!(read.yard, game.yard);
}

#[test]
fn an_unreadable_record_is_never_written_over() {
    let mut runner = AppRunner::new(CratePusher::default());
    runner.start();
    let commands = runner.store_result(loaded(Some(b"damaged".to_vec())));
    assert!(!commands
        .iter()
        .any(|command| matches!(command, Command::Store(StoreRequest::Save { .. }))));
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
fn a_failed_save_keeps_the_pushes_and_offers_to_try_again() {
    let mut runner = ready();
    let (cell, routes) = a_push(&runner);
    runner.action(action_id(&art::cell_name(cell)));
    runner.action(action_id(&art::cell_name(routes[0].0)));
    runner.store_result(StoreResult::Denied(StoreError::Unwritable));
    assert!(runner.app().save_failed());
    assert_eq!(runner.app().game.play.turns.len(), 1);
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
    let levels = levels::pack();
    // The widest and the tallest levels leave a square the least room.
    let widest = (0..levels.len())
        .max_by_key(|&at| levels[at].width)
        .unwrap();
    let tallest = (0..levels.len())
        .max_by_key(|&at| levels[at].height)
        .unwrap();
    for (width, height, ppi) in [(1072, 1448, 300), (758, 1024, 212), (1404, 1872, 227)] {
        for scale in TextScale::STEPS {
            let mut runner = on_panel(width, height, ppi, scale);
            let metrics = runner.context().metrics();
            let check = |runner: &AppRunner<CratePusher>, what: &str| {
                let screen = runner.app().screen(&runner.context());
                let found = screen.diagnostics(&metrics, &Chrome::measuring(true));
                assert!(
                    found.issues.is_empty(),
                    "{width}x{height} {scale:?} {what}: {:?}",
                    found.issues
                );
                found.layout
            };
            let picture_of = |layout: &kobo_ui::Layout| {
                let node = layout
                    .nodes
                    .iter()
                    .find(|node| matches!(node.kind, LayoutKind::Picture(_)));
                node.unwrap().rect
            };
            for level in [widest, tallest] {
                runner.app_mut().game.open(level, &levels);
                let plan = runner.app().floor_plan(&runner.context());
                if scale == TextScale::Default {
                    assert!(plan.cell() >= metrics.touch_target_minimum(), "{level}");
                }
                for notice in [
                    None,
                    Some(STUCK),
                    Some(ALL_STUCK),
                    Some(RESTARTED),
                    Some(TOO_LONG),
                    Some(CHOSEN),
                ] {
                    runner.app_mut().notice = notice;
                    let layout = check(&runner, "floor");
                    let line = runner.app().line();
                    assert!(layout
                        .nodes
                        .iter()
                        .any(|node| node.text_lines.join(" ") == line));
                    let picture = picture_of(&layout);
                    assert_eq!(
                        (picture.width, picture.height),
                        plan.size(),
                        "drawn as sent"
                    );
                }
                runner.app_mut().menu.read(action_id(chrome::MORE));
                check(&runner, "menu");
                runner.app_mut().menu.close();
                for leg in [0, 1] {
                    runner.app_mut().view = View::Solution(leg);
                    let layout = check(&runner, "solution");
                    let plan = runner.app().floor_plan(&runner.context());
                    let picture = picture_of(&layout);
                    assert_eq!(
                        (picture.width, picture.height),
                        plan.size(),
                        "drawn as sent"
                    );
                }
                runner.app_mut().view = View::Play;
            }
            runner.app_mut().notice = None;
            solve(&mut runner);
            runner.app_mut().game.play.shown = true;
            check(&runner, "solved");
            for grade in Grade::ALL {
                runner.app_mut().grade = grade;
                runner.app_mut().view = View::List;
                let layout = check(&runner, "list");
                let context = runner.context();
                let plan = runner.app().sheet_plan(&context);
                let (listed, _) = runner.app().listed(plan);
                assert!(!listed.is_empty());
                let last = level_name(listed[listed.len() - 1]);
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
fn the_author_is_named_in_the_rules() {
    let runner = ready();
    let pages = runner.app().rules_pages(&runner.context());
    let text = pages.concat().join(" ");
    assert!(text.contains("David W. Skinner"));
}
