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

fn opened(metrics: DisplayMetrics, value: Option<Vec<u8>>) -> AppRunner<Solitaire> {
    let mut r = AppRunner::with_metrics(Solitaire::default(), metrics);
    r.start();
    r.store_result(load(value));
    r
}

fn ready() -> AppRunner<Solitaire> {
    opened(CLARA_BW_METRICS, None)
}

fn tap(r: &mut AppRunner<Solitaire>, name: &str) -> Vec<Command> {
    let commands = r.action(action_id(name));
    r.store_result(ack());
    commands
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

fn game(r: &AppRunner<Solitaire>) -> &Game {
    r.app().shelf.game().expect("a game")
}

fn position(r: &AppRunner<Solitaire>) -> &Position {
    match &r.app().shown.as_ref().expect("a picture").look {
        Look::Table(position) => position,
        Look::Choice(_) => panic!("the table is not shown"),
    }
}

/// Every variant, by the taps that reach it from the New game page.
const ROUTES: [(Variant, &[&str]); 6] = [
    (Variant::KlondikeOne, &["game-klondike", "klondike-one"]),
    (Variant::KlondikeThree, &["game-klondike", "klondike-three"]),
    (Variant::FreeCell, &["game-freecell"]),
    (Variant::SpiderOne, &["game-spider", "spider-one"]),
    (Variant::SpiderTwo, &["game-spider", "spider-two"]),
    (Variant::SpiderFour, &["game-spider", "spider-four"]),
];

fn begin(r: &mut AppRunner<Solitaire>, variant: Variant) -> Vec<Command> {
    let (_, route) = ROUTES.iter().find(|(v, _)| *v == variant).unwrap();
    for name in *route {
        tap(r, name);
    }
    tap(r, "start")
}

#[test]
fn the_first_screen_offers_the_first_deal_of_each_game() {
    for (variant, _) in ROUTES {
        let mut r = ready();
        let commands = begin(&mut r, variant);
        assert_eq!(game(&r).variant(), variant);
        assert_eq!(game(&r).number, 1);
        assert_eq!(r.app().view, View::Play);
        assert!(words(&screen(&commands)).contains(&format!("{} 1", variant.name())));
    }
}

#[test]
fn every_page_fits_every_panel_at_every_text_size() {
    for (width, height, pixels_per_inch) in [(1072, 1448, 300), (758, 1024, 212)] {
        for text_scale in TextScale::STEPS {
            let metrics = DisplayMetrics {
                width,
                height,
                pixels_per_inch,
                text_scale,
            };
            for (variant, _) in ROUTES {
                let mut r = opened(metrics, None);
                begin(&mut r, variant);
                for route in [
                    &["hint"][..],
                    &["card-0-0"],
                    &["game-more"],
                    &["game-rules"],
                    &["game-new"],
                    &["game-new", "number"],
                    &["game-new", "number", "key-9"],
                    &["restart"],
                ] {
                    let mut last = Vec::new();
                    for name in route {
                        last = tap(&mut r, name);
                    }
                    let shown = screen(&last);
                    let issues = shown.diagnostics(&metrics, &Chrome::measuring(true)).issues;
                    assert!(
                        issues.is_empty(),
                        "{variant:?} {route:?} {width} {text_scale:?}: {issues:?}"
                    );
                    while r.app().view != View::Play || r.app().menu.is_open() {
                        r.action(ActionId::BACK);
                    }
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
        for (variant, _) in ROUTES {
            let mut r = opened(metrics, None);
            let shown = screen(&begin(&mut r, variant));
            let made = position(&r).size;
            let layout = shown.layout_with(&metrics, &Chrome::measuring(true));
            let rect = layout
                .nodes
                .iter()
                .find(|node| node.kind == LayoutKind::Picture(TABLE))
                .unwrap()
                .rect;
            assert_eq!((rect.width, rect.height), made, "{variant:?}");
            // Most of the panel is table, not bars.
            assert_eq!(made.0, width, "{made:?}");
            assert!(made.1 * 10 > height * 6, "{made:?}");
        }
    }
}

#[test]
fn a_tap_picks_a_card_up_when_it_has_a_choice_of_places() {
    let mut r = ready();
    begin(&mut r, Variant::FreeCell);
    // An empty column beside the free cells makes two places to choose from.
    let table = &mut r.app_mut().shelf.game_mut().unwrap().table;
    table.columns[7].clear();
    let commands = tap(&mut r, "card-0-6");
    assert_eq!(r.app().held, Some((Place::Column(0), 1)));
    assert!(words(&screen(&commands)).contains("in hand"));
    let marked = position(&r).marked.clone();
    assert!(marked.contains(&Place::Cell(0)) && marked.contains(&Place::Column(7)));
    tap(&mut r, "column-7");
    assert_eq!(r.app().held, None);
    assert_eq!(game(&r).table.columns[7].len(), 1);
    assert_eq!(game(&r).moves(), 1);
}

#[test]
fn a_tap_moves_a_card_that_has_one_place_to_go_and_undo_brings_it_back() {
    let mut r = ready();
    begin(&mut r, Variant::FreeCell);
    tap(&mut r, "card-0-6");
    assert_eq!(r.app().held, None);
    assert!(game(&r).table.cells[0].is_some());
    assert_eq!(game(&r).moves(), 1);
    tap(&mut r, "game-undo");
    assert_eq!(game(&r), &Game::new(Variant::FreeCell, 1));
}

#[test]
fn a_card_with_nowhere_to_go_is_named_and_stays() {
    let mut r = ready();
    begin(&mut r, Variant::KlondikeOne);
    let table = &mut r.app_mut().shelf.game_mut().unwrap().table;
    for column in &mut table.columns {
        *column = kobo_pieces::Card::from_index(50).into_iter().collect();
    }
    table.down = vec![0; 7];
    let shown = screen(&tap(&mut r, "card-3-0"));
    assert_eq!(r.app().held, None);
    let words = words(&shown);
    assert!(words.contains("King of hearts") && words.contains("has nowhere to go"));
}

#[test]
fn tapping_the_card_in_hand_again_puts_it_back() {
    let mut r = ready();
    begin(&mut r, Variant::FreeCell);
    let table = &mut r.app_mut().shelf.game_mut().unwrap().table;
    table.columns[7].clear();
    let start = table.clone();
    tap(&mut r, "card-0-6");
    assert!(r.app().held.is_some());
    tap(&mut r, "card-0-6");
    assert_eq!(r.app().held, None);
    if start.home_for(Place::Column(0)).is_none() {
        assert_eq!(game(&r).table, start);
    }
}

#[test]
fn a_hint_puts_the_cards_in_hand_and_one_tap_carries_it_out() {
    for (variant, _) in ROUTES {
        let mut r = ready();
        begin(&mut r, variant);
        for _ in 0..40 {
            let before = game(&r).moves();
            tap(&mut r, "hint");
            assert!(r.app().notice.is_some());
            let Some((from, count)) = r.app().held else {
                // The stock is what was pointed at, or there is nothing left.
                if game(&r).table.hint().is_none() {
                    break;
                }
                tap(&mut r, "stock");
                continue;
            };
            let to = r.app().hinted.expect("a place");
            assert!(game(&r).table.can(Step::Move { from, to, count }));
            tap(&mut r, &Touch::Place(to).name());
            assert_eq!(game(&r).moves(), before + 1, "{variant:?}");
        }
    }
}

#[test]
fn a_player_can_ask_never_to_be_asked() {
    let mut r = ready();
    begin(&mut r, Variant::FreeCell);
    let table = &mut r.app_mut().shelf.game_mut().unwrap().table;
    table.columns[7].clear();
    tap(&mut r, "one-tap");
    assert!(r.app().shelf.one_tap);
    tap(&mut r, "card-0-6");
    assert_eq!(r.app().held, None);
    assert_eq!(game(&r).moves(), 1);
}

#[test]
fn a_closed_up_column_spreads_out_and_gives_the_card_back() {
    let mut r = ready();
    begin(&mut r, Variant::SpiderOne);
    // Three runs from queen to two over the deal, longer than most columns
    // get. On this panel no Klondike or FreeCell column can close up so far.
    let run = || {
        (1..12u8)
            .rev()
            .filter_map(|rank| kobo_pieces::Card::from_index(rank * 4 + 3))
    };
    let table = &mut r.app_mut().shelf.game_mut().unwrap().table;
    table.columns[0].extend(run().chain(run()).chain(run()));
    let cards = table.columns[0].len();
    tap(&mut r, "column-1");
    tap(&mut r, "column-1");
    assert!(r.app().layout.as_ref().unwrap().is_tight(0));
    let last = format!("card-0-{}", cards - 1);
    tap(&mut r, &last);
    let shown = screen(&tap(&mut r, &last));
    assert_eq!(r.app().view, View::Spread(0));
    assert!(shown
        .diagnostics(&CLARA_BW_METRICS, &Chrome::measuring(true))
        .issues
        .is_empty());
    tap(&mut r, &format!("spread-{}", cards - 3));
    assert_eq!(r.app().view, View::Play);
    assert_eq!(r.app().held, Some((Place::Column(0), 3)));
}

#[test]
fn a_finished_game_offers_the_next_deal_and_counts_the_win() {
    let mut r = ready();
    begin(&mut r, Variant::KlondikeOne);
    let table = &mut r.app_mut().shelf.game_mut().unwrap().table;
    table.columns.iter_mut().for_each(Vec::clear);
    table.down = vec![0; 7];
    table.stock.clear();
    table.home = [12, 13, 13, 13];
    table.columns[2].extend(kobo_pieces::Card::from_index(48));
    let shown = screen(&tap(&mut r, "send-home"));
    assert!(r.app().won());
    assert_eq!(r.app().shelf.wins(Variant::KlondikeOne), 1);
    let words = words(&shown);
    assert!(words.contains("Deal 2") && words.contains("New game"));
    assert_eq!(
        r.app().won_words(),
        Won {
            title: "Klondike 1".to_owned(),
            line: "Every card is home in 1 move".to_owned(),
            tally: "1 deal won, one card at a time".to_owned(),
        }
    );
    assert!(!words.contains("Undo"));
    tap(&mut r, "next");
    assert_eq!(game(&r).number, 2);
}

#[test]
fn a_deal_can_be_chosen_by_number_and_a_missing_one_says_why() {
    let mut r = ready();
    tap(&mut r, "game-freecell");
    tap(&mut r, "number");
    for key in ["key-6", "key-1", "key-7"] {
        tap(&mut r, key);
    }
    tap(&mut r, "start-typed");
    assert_eq!(game(&r).number, 617);
    tap(&mut r, "game-new");
    tap(&mut r, "number");
    let mut last = Vec::new();
    for _ in 0..5 {
        last = tap(&mut r, "key-9");
    }
    let words = words(&screen(&last));
    assert!(words.contains("The last deal is"), "{words}");
    assert!(!words.contains("Start deal 99999"));
}

#[test]
fn each_game_waits_where_it_was_left_while_another_is_played() {
    let mut r = ready();
    begin(&mut r, Variant::KlondikeThree);
    tap(&mut r, "stock");
    let klondike = game(&r).clone();
    tap(&mut r, "game-new");
    begin(&mut r, Variant::SpiderOne);
    tap(&mut r, "game-new");
    let shown = screen(&tap(&mut r, "game-klondike"));
    assert!(words(&shown).contains("Continue"));
    tap(&mut r, "continue");
    assert_eq!(game(&r), &klondike);
}

#[test]
fn reopening_shows_the_same_table_and_undo_still_goes_back() {
    let mut r = ready();
    begin(&mut r, Variant::KlondikeThree);
    for _ in 0..3 {
        tap(&mut r, "stock");
    }
    let bytes = saved::encode(&r.app().shelf).unwrap();
    let mut again = opened(CLARA_BW_METRICS, Some(bytes));
    assert_eq!(again.app().view, View::Play);
    assert_eq!(game(&again), game(&r));
    for _ in 0..3 {
        tap(&mut again, "game-undo");
    }
    assert_eq!(game(&again), &Game::new(Variant::KlondikeThree, 1));
    let shown = screen(&tap(&mut again, "game-undo"));
    assert!(words(&shown).contains(chrome::NOTHING_TO_UNDO));
}

#[test]
fn a_save_that_fails_says_so_and_can_be_tried_again() {
    let mut r = ready();
    begin(&mut r, Variant::FreeCell);
    r.action(action_id("card-0-6"));
    r.action(action_id("cell-0"));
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
    begin(&mut r, Variant::KlondikeOne);
    for (line, value) in [
        ("Queen of diamonds and 11 more", "to the king of spades"),
        ("Queen of diamonds and 11 more", "cannot be picked up yet"),
        ("No moves left. Undo, or start a new game.", ""),
        ("This game is too long to save. Start a new one.", ""),
        ("Tap the stock to go through it again", "134 moves"),
        ("Each suit is built up here from its ace.", ""),
    ] {
        r.app_mut().notice = Some((line.to_owned(), value.to_owned()));
        let picture = TilePicture::new(PROBE, 900, 900);
        let screen = r.app().table_screen(picture, Vec::new());
        let words = words(&screen);
        assert!(words.contains(line) && words.contains(value), "{words}");
    }
}

/// The card at the foot of a column, by the name it is tapped by.
fn last_card(table: &Table, column: usize) -> String {
    format!("card-{column}-{}", table.columns[column].len() - 1)
}

#[test]
fn a_second_tap_on_a_card_that_moved_gives_the_choice_of_place_back() {
    let mut r = ready();
    begin(&mut r, Variant::FreeCell);
    // The first deal in which a card has one column to go to.
    let (number, from, to) = (1..200)
        .find_map(|number| {
            let table = Table::deal(Variant::FreeCell, number);
            (0..8).find_map(|a| match table.only_move(Place::Column(a), 1)? {
                Step::Move {
                    to: Place::Column(b),
                    ..
                } => Some((number, a, b)),
                _ => None,
            })
        })
        .expect("a deal");
    *r.app_mut().shelf.game_mut().unwrap() = Game::new(Variant::FreeCell, number);
    let name = last_card(&game(&r).table, from);
    tap(&mut r, &name);
    assert_eq!(game(&r).moves(), 1);
    let name = last_card(&game(&r).table, to);
    tap(&mut r, &name);
    assert_eq!(game(&r), &Game::new(Variant::FreeCell, number));
    assert_eq!(r.app().held, Some((Place::Column(from), 1)));
    let marked = position(&r).marked.clone();
    assert!(marked.contains(&Place::Column(to)) && marked.contains(&Place::Cell(0)));
    tap(&mut r, "cell-2");
    assert!(game(&r).table.cells[2].is_some());
}

/// Writes the routes that play a deal through to its win, tap by tap, from
/// the games the solver won. The routes are kept beside the app.
#[test]
#[ignore = "writes files: run it after the way a tap is read has changed"]
fn a_won_game_can_be_written_out_as_the_taps_that_win_it() {
    let tapped = |r: &mut AppRunner<Solitaire>, out: &mut String, name: &str| {
        out.push_str(&format!("tap-id {name}\n"));
        tap(r, name);
    };
    let solved = include_str!("../assets/solved.txt");
    for (key, number, route, file) in [
        ("freecell", "1", "game-freecell", "freecell"),
        ("klondike-three", "1", "klondike-three", "klondike"),
        ("spider-one", "1", "spider-one", "spider"),
    ] {
        let line = solved
            .lines()
            .find(|line| line.starts_with(&format!("{key} {number} ")))
            .unwrap();
        let mut steps = line.rsplit(' ').next().unwrap();
        let mut r = ready();
        let mut out = format!(
            "# Plays {key} deal {number} to its win, by the taps a player would make.\n# Written by the ignored test in src/tests.rs.\nwait-for Start deal {number}\n"
        );
        tapped(&mut r, &mut out, route);
        tapped(&mut r, &mut out, "start");
        out.push_str("tap-id game-more\n");
        r.action(action_id("game-more"));
        tapped(&mut r, &mut out, "send-safe");
        let total = steps.len() / 3;
        for at in 0..total {
            if at == total * 6 / 10 {
                out.push_str(&format!("shot won-{file}-under-way\n"));
            }
            let step = Step::read(&steps[..3]).unwrap();
            steps = &steps[3..];
            let mut wanted = game(&r).clone();
            assert!(wanted.play(step));
            let Step::Move { from, to, count } = step else {
                tapped(&mut r, &mut out, "stock");
                assert_eq!(game(&r).table, wanted.table);
                continue;
            };
            let name = |table: &Table, place, count: usize| match place {
                Place::Column(at) if !table.columns[at].is_empty() => {
                    format!("card-{at}-{}", table.columns[at].len() - count)
                }
                place => Touch::Place(place).name(),
            };
            let first = name(&game(&r).table, from, count);
            let onto = name(&game(&r).table, to, 1);
            tapped(&mut r, &mut out, &first);
            if let Some((_, count, to)) = r.app().sent.filter(|_| game(&r).table != wanted.table) {
                let again = name(&game(&r).table, to, count);
                tapped(&mut r, &mut out, &again);
            }
            if game(&r).table != wanted.table {
                tapped(&mut r, &mut out, &onto);
            }
            assert_eq!(game(&r).table, wanted.table, "{key} {at} {step:?}");
        }
        assert!(r.app().won(), "{key}");
        out.push_str(&format!("wait-idle\nshot won-{file}\nexpect Deal 2\n"));
        let path = format!("{}/drive-win-{file}.kobo", env!("CARGO_MANIFEST_DIR"));
        std::fs::write(path, out).unwrap();
    }
}
