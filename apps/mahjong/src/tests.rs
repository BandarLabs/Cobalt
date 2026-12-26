use super::*;
use kobo_sdk::{AppRunner, Command, StoreError};
use kobo_ui::{LayoutKind, TextScale, CLARA_BW_METRICS};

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

fn opened(metrics: DisplayMetrics, value: Option<Vec<u8>>) -> AppRunner<Mahjong> {
    let mut r = AppRunner::with_metrics(Mahjong::default(), metrics);
    r.start();
    r.store_result(load(value));
    r
}

fn ready() -> AppRunner<Mahjong> {
    opened(CLARA_BW_METRICS, None)
}

fn tap(r: &mut AppRunner<Mahjong>, name: &str) -> Vec<Command> {
    let commands = r.action(action_id(name));
    r.store_result(ack());
    commands
}

fn begin(r: &mut AppRunner<Mahjong>, layout: usize) -> Vec<Command> {
    tap(r, &format!("layout-{layout}"));
    tap(r, "start")
}

fn screen(commands: &[Command]) -> Screen {
    commands
        .iter()
        .rev()
        .find_map(|command| match command {
            Command::SetScreen(screen) => Some(screen.clone()),
            _ => None,
        })
        .expect("a screen")
}

fn words(screen: &Screen) -> String {
    screen
        .layout_with(&CLARA_BW_METRICS, &Chrome::measuring(true))
        .nodes
        .iter()
        .flat_map(|node| node.text_lines.clone())
        .collect::<Vec<_>>()
        .join("\n")
}

fn game(r: &AppRunner<Mahjong>) -> &Game {
    r.app().shelf.game.as_ref().expect("a game")
}

/// The steps of a shortest path to a cleared table, found by the hints.
fn clear(r: &mut AppRunner<Mahjong>) -> Vec<Command> {
    let mut last = Vec::new();
    for _ in 0..200 {
        if game(r).won() {
            return last;
        }
        tap(r, "hint");
        match r.app().hinted {
            Some((a, _)) => last = tap(r, &table::tile_name(a)),
            None => {
                tap(r, "shuffle");
            }
        }
    }
    panic!("the table was not cleared");
}

#[test]
fn every_page_fits_every_panel_at_every_text_size() {
    for (width, height, pixels_per_inch) in [(1072, 1448, 300), (758, 1024, 212)] {
        for (at, text_scale) in TextScale::STEPS.into_iter().enumerate() {
            let metrics = DisplayMetrics {
                width,
                height,
                pixels_per_inch,
                text_scale,
            };
            // One layout at each size: between them the sizes cover all six.
            let mut r = opened(metrics, None);
            begin(&mut r, at % 6);
            let ((a, _), _) = game(&r).hint(&mut Vec::new()).expect("a pair");
            let tile = table::tile_name(a);
            for route in [
                &["hint"][..],
                &[tile.as_str()],
                &["game-more"],
                &["game-rules"],
                &["game-rules", "rules-next"],
                &["game-new"],
                &["game-new", "number"],
                &["game-new", "number", "key-9"],
                &["restart"],
            ] {
                let mut last = Vec::new();
                for name in route {
                    last = tap(&mut r, name);
                }
                let issues = screen(&last)
                    .diagnostics(&metrics, &Chrome::measuring(true))
                    .issues;
                assert!(
                    issues.is_empty(),
                    "{route:?} {width} {text_scale:?}: {issues:?}"
                );
                while r.app().view != View::Play || r.app().menu.is_open() {
                    r.action(ActionId::BACK);
                }
            }
        }
    }
}

#[test]
fn the_table_is_drawn_dot_for_dot_at_the_size_it_was_made() {
    for (width, height, pixels_per_inch) in [(1072, 1448, 300), (758, 1024, 212)] {
        let metrics = DisplayMetrics {
            width,
            height,
            pixels_per_inch,
            text_scale: TextScale::default(),
        };
        let mut r = opened(metrics, None);
        let shown = screen(&begin(&mut r, 5));
        let (look, ..) = r.app().pictures.shown.as_ref().unwrap();
        let Look::Table { size, .. } = look else {
            panic!("the table is not shown");
        };
        let rect = shown
            .layout_with(&metrics, &Chrome::measuring(true))
            .nodes
            .iter()
            .find(|node| node.kind == LayoutKind::Picture(BOARD))
            .unwrap()
            .rect;
        assert_eq!((rect.width, rect.height), *size);
        assert!(size.0 == width && size.1 * 10 > height * 6);
    }
}

#[test]
fn a_layout_is_chosen_by_a_tap_and_a_game_under_way_is_not_lost_unsaid() {
    let mut r = ready();
    tap(&mut r, "layout-4");
    let choice = r.app().choice((1072, 1000));
    assert_eq!(choice.chosen, 4);
    assert!(choice.line.is_empty());
    begin(&mut r, 1);
    tap(&mut r, "hint");
    let (a, _) = r.app().hinted.unwrap();
    tap(&mut r, &table::tile_name(a));
    let shown = screen(&tap(&mut r, "game-new"));
    assert!(words(&shown).contains("Continue"));
    assert_eq!(
        r.app().choice((1072, 1000)).line,
        "Courtyard 1 has 92 tiles left. Starting another deal replaces it."
    );
}

#[test]
fn shading_can_be_turned_off_and_stays_off() {
    let mut r = ready();
    begin(&mut r, 0);
    assert!(r.app().shelf.shade);
    let shown = screen(&tap(&mut r, "game-more"));
    assert!(words(&shown).contains("Do not shade blocked tiles"));
    tap(&mut r, "shade");
    let bytes = saved::encode(&r.app().shelf).unwrap();
    assert!(!opened(CLARA_BW_METRICS, Some(bytes)).app().shelf.shade);
}

#[test]
fn two_taps_take_a_matching_pair_and_undo_brings_it_back() {
    let mut r = ready();
    begin(&mut r, 0);
    let fresh = game(&r).clone();
    let ((a, b), _) = fresh.hint(&mut Vec::new()).unwrap();
    let shown = screen(&tap(&mut r, &table::tile_name(a)));
    assert_eq!(r.app().held, Some(a));
    assert!(words(&shown).contains("in hand"));
    // The same tile again puts it back.
    tap(&mut r, &table::tile_name(a));
    assert_eq!(r.app().held, None);
    tap(&mut r, &table::tile_name(a));
    tap(&mut r, &table::tile_name(b));
    assert_eq!(game(&r).left(), fresh.left() - 2);
    tap(&mut r, "game-undo");
    assert_eq!(game(&r), &fresh);
    let shown = screen(&tap(&mut r, "game-undo"));
    assert!(words(&shown).contains(chrome::NOTHING_TO_UNDO));
}

#[test]
fn a_tile_that_does_not_match_becomes_the_one_in_hand() {
    let mut r = ready();
    begin(&mut r, 0);
    let free = game(&r).free();
    let first = free[0];
    let other = *free[1..]
        .iter()
        .find(|&&tile| !game(&r).can(first, tile))
        .unwrap();
    tap(&mut r, &table::tile_name(first));
    tap(&mut r, &table::tile_name(other));
    assert_eq!(r.app().held, Some(other));
    assert!(!game(&r).started());
}

#[test]
fn a_tap_on_a_blocked_tile_says_so_and_changes_nothing() {
    let mut r = ready();
    begin(&mut r, 3);
    let before = game(&r).clone();
    let shown = screen(&tap(&mut r, TABLE));
    assert!(words(&shown).contains("not a free tile"));
    assert_eq!(game(&r), &before);
}

#[test]
fn clearing_the_table_counts_a_win_and_offers_the_next_deal() {
    let mut r = ready();
    begin(&mut r, 0);
    let shown = screen(&clear(&mut r));
    let words = words(&shown);
    assert!(words.contains("Deal 2") && words.contains("New game"));
    let won = r.app().won_words(game(&r));
    assert_eq!(won.title, "Diamond 1");
    assert_eq!(won.line, "All 82 tiles taken");
    assert_eq!(won.tally, "1 win on this layout");
    assert!(shown
        .diagnostics(&CLARA_BW_METRICS, &Chrome::measuring(true))
        .issues
        .is_empty());
    tap(&mut r, "next");
    assert_eq!((game(&r).layout, game(&r).number), (0, 2));
}

#[test]
fn a_deal_can_be_chosen_by_number() {
    let mut r = ready();
    tap(&mut r, "layout-2");
    tap(&mut r, "number");
    // A leading nought and a fifth figure are left out.
    for key in ["key-0", "key-4", "key-2", "key-0", "key-7", "key-7"] {
        tap(&mut r, key);
    }
    assert_eq!(r.app().entry, "4207");
    tap(&mut r, "key-delete");
    tap(&mut r, "start-typed");
    assert_eq!((game(&r).layout, game(&r).number), (2, 420));
}

#[test]
fn reopening_shows_the_same_table_and_undo_still_goes_back() {
    let mut r = ready();
    begin(&mut r, 1);
    for _ in 0..3 {
        tap(&mut r, "hint");
        let (a, _) = r.app().hinted.unwrap();
        tap(&mut r, &table::tile_name(a));
    }
    tap(&mut r, "shuffle");
    let bytes = saved::encode(&r.app().shelf).unwrap();
    let mut again = opened(CLARA_BW_METRICS, Some(bytes));
    assert_eq!(again.app().view, View::Play);
    assert_eq!(game(&again), game(&r));
    for _ in 0..4 {
        tap(&mut again, "game-undo");
    }
    assert_eq!(game(&again), &Game::new(1, 1));
}

#[test]
fn a_save_that_fails_says_so_and_can_be_tried_again() {
    let mut r = ready();
    tap(&mut r, "layout-0");
    r.action(action_id("start"));
    let commands = r.store_result(StoreResult::Denied(StoreError::NoRoom));
    assert!(r.app().save_failed());
    assert!(words(&screen(&commands)).contains("This game is not saved."));
    assert!(!r.app().can_suspend());
    let commands = r.action(action_id("retry-save"));
    assert!(commands
        .iter()
        .any(|command| matches!(command, Command::Store(_))));
    r.store_result(ack());
    assert!(r.app().can_suspend());
}

#[test]
fn a_record_that_cannot_be_read_is_kept_and_nothing_is_written_over_it() {
    let r = opened(CLARA_BW_METRICS, Some(b"not a game".to_vec()));
    assert!(!r.app().loaded);
    assert!(r.app().load_error.is_some());
}

#[test]
fn the_longest_lines_over_the_table_are_not_cut_short() {
    let mut r = ready();
    begin(&mut r, 0);
    let game = game(&r).clone();
    for (line, value) in [
        ("Seven of characters", "a win is still open"),
        ("No pairs left. Undo or shuffle.", ""),
        ("No shuffle of these can be won. Undo.", ""),
        ("This game is too long to save. Start a new one.", ""),
        ("That is not a free tile. See Rules.", ""),
        ("12 pairs free", "120 tiles left"),
        ("Last pair: seven of characters", "12 pairs free, 120 left"),
    ] {
        r.app_mut().notice = Some((line.to_owned(), value.to_owned()));
        let picture = TilePicture::new(PROBE, 900, 900);
        let words = words(&r.app().table_screen(&game, picture, Vec::new()));
        assert!(words.contains(line) && words.contains(value), "{words}");
    }
}

/// Writes the route that clears a table, tap by tap, by following the hints.
#[test]
#[ignore = "writes a file: run it after the deals or the hints have changed"]
fn a_cleared_table_can_be_written_out_as_the_taps_that_clear_it() {
    let mut r = ready();
    begin(&mut r, 0);
    let mut out = String::from(
        "# Clears Diamond deal 1 with the hints, by the taps a player would make.\n# Written by the ignored test in src/tests.rs.\nwait-for Start deal 1\ntap-id layout-0\ntap-id start\n",
    );
    while !game(&r).won() {
        if game(&r).left() == 40 {
            out.push_str("shot cleared-under-way\n");
        }
        tap(&mut r, "hint");
        let (a, _) = r.app().hinted.expect("a pair");
        let name = table::tile_name(a);
        out.push_str(&format!("tap-id hint\ntap-id {name}\n"));
        tap(&mut r, &name);
    }
    out.push_str("wait-idle\nshot cleared\nexpect Deal 2\n");
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/drive-win.kobo");
    std::fs::write(path, out).unwrap();
}
