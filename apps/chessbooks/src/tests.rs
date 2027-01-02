//! The application driven as the runtime drives it, with a shelf and a store
//! held in memory and the typeface the reader draws with.

use super::*;
use kobo_inbox::Sent;
use kobo_sdk::{Chrome, Command, DisplayMetrics, StoreError, TextScale, CLARA_BW_METRICS};
use std::collections::{BTreeMap, VecDeque};

const TWO_GAMES: &[u8] = include_bytes!("../fixtures/two-games.pgn");

/// A reader small enough to hold in a test.
struct Reader {
    runner: AppRunner<App>,
    metrics: DisplayMetrics,
    store: BTreeMap<String, Vec<u8>>,
    shelf: BTreeMap<String, Vec<u8>>,
    screen: Option<Screen>,
    /// How many times the page was drawn.
    drawn: usize,
    full: bool,
}

fn length(bytes: &[u8]) -> u32 {
    u32::try_from(bytes.len()).expect("a small file")
}

impl Reader {
    fn new(metrics: DisplayMetrics) -> Self {
        Self {
            runner: AppRunner::with_metrics(App::default(), metrics),
            metrics,
            store: BTreeMap::new(),
            shelf: BTreeMap::new(),
            screen: None,
            drawn: 0,
            full: false,
        }
    }

    fn started(metrics: DisplayMetrics) -> Self {
        let mut reader = Self::new(metrics);
        reader.start();
        reader
    }

    /// Puts files where the computer puts them, with the list that names
    /// them.
    fn send(&mut self, files: &[(&str, &[u8])]) {
        let sent = files
            .iter()
            .enumerate()
            .map(|(index, (title, bytes))| {
                let sha256 = format!("{:02x}", index + 1).repeat(32);
                Sent {
                    file: kobo_inbox::file_name(&sha256, "pgn"),
                    title: (*title).to_owned(),
                    kind: "pgn".to_owned(),
                    bytes: bytes.len() as u64,
                    sha256,
                }
            })
            .collect::<Vec<_>>();
        for (sent, (_, bytes)) in sent.iter().zip(files) {
            self.shelf.insert(sent.file.clone(), bytes.to_vec());
        }
        self.shelf
            .insert(kobo_inbox::MANIFEST.to_owned(), kobo_inbox::encode(&sent));
    }

    fn answer(&mut self, request: StoreRequest) -> StoreResult {
        match request {
            StoreRequest::Save { key, value } => {
                self.store.insert(key.clone(), value);
                StoreResult::Saved { key }
            }
            StoreRequest::Load { key } => StoreResult::Loaded {
                value: self.store.get(&key).cloned(),
                key,
            },
            StoreRequest::ShelfWrite {
                name,
                offset,
                bytes,
                ..
            } => {
                if self.full {
                    return StoreResult::Denied(StoreError::TooFull);
                }
                let file = self.shelf.entry(name.clone()).or_default();
                file.truncate(offset as usize);
                file.extend(bytes);
                StoreResult::ShelfWritten {
                    size: length(file),
                    name,
                }
            }
            StoreRequest::ShelfRead {
                name,
                offset,
                length: wanted,
            } => {
                let Some(file) = self.shelf.get(&name) else {
                    return StoreResult::Denied(StoreError::Missing);
                };
                let from = (offset as usize).min(file.len());
                let to = (from + wanted as usize).min(file.len());
                StoreResult::ShelfRead {
                    offset,
                    bytes: file[from..to].to_vec(),
                    size: length(file),
                    name,
                }
            }
            StoreRequest::ShelfRemove { name } => {
                self.shelf.remove(&name);
                StoreResult::ShelfRemoved { name }
            }
            StoreRequest::ShelfList => StoreResult::Shelf(
                self.shelf
                    .iter()
                    .map(|(name, bytes)| (name.clone(), length(bytes)))
                    .collect(),
            ),
            other => panic!("nothing here asks for {other:?}"),
        }
    }

    fn run(&mut self, commands: Vec<Command>) {
        let mut waiting: VecDeque<Command> = commands.into();
        while let Some(command) = waiting.pop_front() {
            match command {
                Command::Store(request) => {
                    let result = self.answer(request);
                    waiting.extend(self.runner.store_result(result));
                }
                Command::SetScreen(screen) => {
                    self.screen = Some(screen);
                    self.drawn += 1;
                }
                _ => {}
            }
        }
    }

    fn start(&mut self) {
        let commands = self.runner.start();
        self.run(commands);
    }

    /// Closes the application and opens it again with what it kept.
    fn restart(&mut self) {
        self.runner = AppRunner::with_metrics(App::default(), self.metrics);
        self.start();
    }

    fn come_back(&mut self) {
        let commands = self.runner.lifecycle(Lifecycle::Foreground);
        self.run(commands);
    }

    fn act(&mut self, action: ActionId) {
        let commands = self.runner.action(action);
        self.run(commands);
    }

    fn tap(&mut self, name: &str) {
        let layout = self
            .screen()
            .layout_with(&self.metrics, &Chrome::with_back(true));
        assert!(
            layout.rect_of_action(action_id(name)).is_some(),
            "{name} is not on the screen: {}",
            self.text()
        );
        self.act(action_id(name));
    }

    fn turn(&mut self, forward: bool) {
        self.act(action_id(if forward {
            reading::NEXT
        } else {
            reading::PREVIOUS
        }));
    }

    fn back(&mut self) {
        self.act(ActionId::BACK);
    }

    fn write(&mut self, text: &str) {
        let commands = self.runner.type_text(text);
        self.run(commands);
    }

    fn screen(&self) -> &Screen {
        self.screen.as_ref().expect("a screen")
    }

    /// Every word on the screen, with a space wherever a line was broken.
    fn text(&self) -> String {
        self.screen()
            .layout_with(&self.metrics, &Chrome::with_back(true))
            .nodes
            .iter()
            .flat_map(|node| node.text_lines.iter())
            .flat_map(|line| line.split_whitespace())
            .collect::<Vec<_>>()
            .join(" ")
            .replace('\u{2011}', "-")
    }

    fn assert_fits(&self, what: &str) {
        let found = self
            .screen()
            .diagnostics(&self.metrics, &Chrome::with_back(true));
        assert!(
            !found.has_errors(),
            "{what} at {:?}: {:#?}\n{}",
            self.metrics,
            found.issues,
            self.text()
        );
    }

    fn app(&self) -> &App {
        self.runner.app()
    }

    fn table(&self) -> &Table {
        self.app().table.as_ref().expect("an open game")
    }

    /// Opens the book of games and the game with this title in it.
    fn open_game(&mut self, title: &str) {
        self.tap("open-book-fundamentals");
        let at = match &self.app().open.as_ref().expect("the book").kind {
            Kind::Book { entries, .. } => entries
                .iter()
                .position(|entry| entry.title == title)
                .expect("the game"),
            Kind::File { .. } => unreachable!("a book was opened"),
        };
        self.act(action_id(&format!("game-{at}")));
    }

    fn with_two_games() -> Self {
        let mut reader = Self::new(CLARA_BW_METRICS);
        reader.send(&[("Two games", TWO_GAMES)]);
        reader.start();
        reader
    }
}

#[test]
fn before_anything_is_sent_there_are_two_books_and_the_command_to_type() {
    let reader = Reader::started(CLARA_BW_METRICS);
    let text = reader.text();
    assert!(text.contains("Chess Fundamentals"), "{text}");
    assert!(text.contains("Common Sense in Chess"), "{text}");
    assert!(text.contains(lists::SEND), "{text}");
    assert!(!text.contains("Continue"), "{text}");
}

#[test]
fn the_board_is_as_wide_as_the_page_and_stays_where_it_is() {
    let mut reader = Reader::started(CLARA_BW_METRICS);
    reader.open_game("Game 1");
    let board = |reader: &Reader| {
        let layout = reader
            .screen()
            .layout_with(&reader.metrics, &Chrome::with_back(true));
        let corner = |name| {
            layout
                .rect_of_action(action_id(name))
                .expect("a corner of the board")
        };
        (corner("square-a8"), corner("square-h1"))
    };
    let before = board(&reader);
    let width = before.1.x + before.1.width - before.0.x;
    let page = reader.metrics.width - 2 * reader.metrics.screen_margin();
    assert!(width > page - 16, "{width} of {page}");
    for _ in 0..12 {
        reader.turn(true);
        assert_eq!(board(&reader), before);
    }
}

#[test]
fn turning_to_the_end_and_back_visits_every_move_once() {
    let mut reader = Reader::started(CLARA_BW_METRICS);
    reader.open_game("Game 1");
    let last = reader.table().last();
    let mut forward = vec![(reader.table().node, reader.table().page)];
    while reader.table().node != last || reader.table().page + 1 < reader.table().pages.len() {
        reader.turn(true);
        forward.push((reader.table().node, reader.table().page));
        assert!(forward.len() < 1000, "the game does not end");
    }
    let mut back = vec![(reader.table().node, reader.table().page)];
    while back.len() < forward.len() {
        reader.turn(false);
        back.push((reader.table().node, reader.table().page));
    }
    back.reverse();
    assert_eq!(back, forward);
}

#[test]
fn the_end_of_a_game_leads_to_the_next_one_and_back() {
    let mut reader = Reader::started(CLARA_BW_METRICS);
    reader.open_game("Game 1");
    reader.act(action_id(reading::MENU));
    reader.tap(reading::TO_END);
    while reader.table().label.name == "Game 1" {
        reader.turn(true);
    }
    assert_eq!(reader.table().label.name, "Game 2");
    assert_eq!(reader.table().node, tree::START);
    reader.turn(false);
    assert_eq!(reader.table().label.name, "Game 1");
    assert_eq!(reader.table().node, reader.table().last());
}

#[test]
fn a_turn_is_one_change_of_the_screen_and_no_turn_is_none() {
    let mut reader = Reader::started(CLARA_BW_METRICS);
    reader.tap("open-book-fundamentals");
    reader.act(action_id("game-0"));
    let drawn = reader.drawn;
    reader.turn(true);
    assert_eq!(reader.drawn, drawn + 1);
    // Back to the first page of the book, where there is nothing before.
    let first = (0..50).any(|_| {
        let drawn = reader.drawn;
        reader.turn(false);
        reader.drawn == drawn
    });
    assert!(first);
    assert_eq!(reader.table().label.index, 0);
}

#[test]
fn closing_in_the_middle_of_a_game_comes_back_to_the_same_move() {
    let mut reader = Reader::started(CLARA_BW_METRICS);
    reader.open_game("Game 3");
    for _ in 0..9 {
        reader.turn(true);
    }
    let there = (reader.table().node, reader.table().page);
    reader.restart();
    assert_eq!(reader.table().label.name, "Game 3");
    assert_eq!((reader.table().node, reader.table().page), there);
    reader.back();
    reader.back();
    let text = reader.text();
    assert!(text.contains("Continue"), "{text}");
    reader.tap(lists::CONTINUE);
    assert_eq!((reader.table().node, reader.table().page), there);
}

#[test]
fn the_sides_of_the_board_turn_and_the_middle_opens_the_menu() {
    let mut reader = Reader::started(CLARA_BW_METRICS);
    reader.open_game("Game 1");
    let start = (reader.table().node, reader.table().page);
    reader.tap("square-h4");
    assert_ne!((reader.table().node, reader.table().page), start);
    reader.tap("square-a4");
    assert_eq!((reader.table().node, reader.table().page), start);
    reader.tap("square-d4");
    assert!(reader.app().menu.is_some());
    reader.tap(reading::TURN_BOARD);
    assert!(reader.app().menu.is_none());
    // The board is turned round, so the h file is on the left now.
    reader.tap("square-a4");
    assert_ne!((reader.table().node, reader.table().page), start);
}

#[test]
fn a_menu_too_long_for_the_page_has_all_its_rows_on_two() {
    let mut reader = Reader::started(DisplayMetrics::for_panel(
        1072,
        1448,
        300,
        TextScale::Largest,
    ));
    reader.open_game("Game 1");
    reader.act(action_id(reading::MENU));
    let mut seen = Vec::new();
    for _ in 0..4 {
        reader.assert_fits("the menu");
        let layout = reader
            .screen()
            .layout_with(&reader.metrics, &Chrome::with_back(true));
        for name in [reading::WHOLE, reading::GUESS_WHITE, reading::TO_END] {
            if layout.rect_of_action(action_id(name)).is_some() && !seen.contains(&name) {
                seen.push(name);
            }
        }
        reader.act(action_id(reading::MORE));
    }
    assert_eq!(seen.len(), 3, "{seen:?}");
}

#[test]
fn the_whole_game_can_be_read_as_text_and_a_move_in_it_leads_to_the_board() {
    let mut reader = Reader::with_two_games();
    reader.tap("file-1");
    reader.tap("game-1");
    reader.act(action_id(reading::MENU));
    reader.tap(reading::WHOLE);
    let text = reader.text();
    assert!(text.contains("is the usual reply"), "{text}");
    assert!(text.contains("White won."), "{text}");
    let first = reader.table().game.moves()[0];
    reader.tap(&reading::link_name(first));
    assert_eq!(reader.table().node, first);
    assert!(reader.table().text.is_none());
}

#[test]
fn a_line_in_the_notes_is_played_on_the_board_and_leads_back() {
    let mut reader = Reader::with_two_games();
    reader.tap("file-1");
    reader.tap("game-1");
    let node = reader
        .table()
        .game
        .nodes
        .iter()
        .position(|node| node.host.is_some())
        .expect("the line in brackets");
    let host = reader.table().game.nodes[node].host.expect("its place");
    while reader.table().node != host {
        reader.turn(true);
    }
    reader.tap(&reading::link_name(node));
    assert_eq!(reader.table().aside(), Some(node));
    reader.turn(true);
    assert_eq!(reader.table().aside(), Some(node));
    reader.turn(true);
    if reader.table().aside().is_some() {
        reader.turn(true);
    }
    assert_eq!(reader.table().node, host);
}

#[test]
fn a_sent_file_is_copied_listed_and_only_then_removed() {
    let reader = Reader::with_two_games();
    assert_eq!(reader.app().library.files.len(), 1);
    assert_eq!(reader.app().library.files[0].games, 2);
    assert_eq!(
        reader.shelf.get("games-1.pgn").map(Vec::as_slice),
        Some(TWO_GAMES)
    );
    assert!(!reader.shelf.keys().any(|name| name.starts_with("sent-")));
    let text = reader.text();
    assert!(
        text.contains("Two games") && text.contains("2 games"),
        "{text}"
    );
}

#[test]
fn a_file_that_does_not_fit_stays_where_it_was_sent() {
    let mut reader = Reader::new(CLARA_BW_METRICS);
    reader.send(&[("Two games", TWO_GAMES)]);
    reader.full = true;
    reader.start();
    assert!(reader.app().library.files.is_empty());
    assert!(reader.shelf.keys().any(|name| name.starts_with("sent-")));
    assert!(reader.text().contains("could not be kept"));
    reader.full = false;
    reader.come_back();
    assert_eq!(reader.app().library.files.len(), 1);
}

#[test]
fn a_file_without_any_chess_in_it_is_refused_by_name() {
    let mut reader = Reader::new(CLARA_BW_METRICS);
    reader.send(&[("Shopping", b"milk\neggs\n")]);
    reader.start();
    let text = reader.text();
    assert!(text.contains("Shopping"), "{text}");
    assert!(text.contains("has no chess games in it"), "{text}");
    assert!(!reader.shelf.keys().any(|name| name.starts_with("games-")));
}

/// A file with this many short games by numbered players.
fn many(games: usize) -> Vec<u8> {
    let one = |game: usize| {
        format!(
            "[Event \"Match\"]\n[White \"Player{game}\"]\n[Black \"Other\"]\n[Result \"*\"]\n\n1. e4 e5 2. Nf3 *\n\n"
        )
    };
    (0..games).flat_map(|game| one(game).into_bytes()).collect()
}

#[test]
fn a_file_of_thousands_of_games_is_read_a_page_at_a_time() {
    let mut reader = Reader::new(CLARA_BW_METRICS);
    reader.send(&[("Big", &many(3000))]);
    reader.start();
    assert_eq!(reader.app().library.files[0].games, 3000);
    reader.tap("file-1");
    let rows = |reader: &Reader| match &reader.app().open.as_ref().expect("the file").kind {
        Kind::File { first, rows, .. } => (*first, rows.len()),
        Kind::Book { .. } => unreachable!("a file was opened"),
    };
    let (first, each) = rows(&reader);
    assert_eq!(first, 0);
    assert!((4..=32).contains(&each), "{each}");
    let drawn = reader.drawn;
    reader.act(action_id(lists::NEXT));
    assert_eq!(reader.drawn, drawn + 1);
    assert_eq!(rows(&reader).0 as usize, each);
    reader.assert_fits("the list of a large file");
    reader.tap(lists::FIND);
    reader.write("player2999");
    let text = reader.text();
    assert!(text.contains("1 game with"), "{text}");
    reader.tap("game-2999");
    assert_eq!(reader.table().game.moves().len(), 3);
    reader.back();
    assert!(reader.text().contains("1 game with"));
    reader.back();
    // The list opens at the game that was found.
    assert!(reader.text().contains("Player2999"), "{}", reader.text());
}

#[test]
fn a_search_that_finds_nothing_says_what_was_looked_for() {
    let mut reader = Reader::with_two_games();
    reader.tap("file-1");
    reader.tap(lists::FIND);
    reader.write("zebra");
    let text = reader.text();
    assert!(text.contains("No player, event or year here has"), "{text}");
    assert!(text.contains("zebra"), "{text}");
}

#[test]
fn a_removed_file_takes_its_place_and_its_copies_with_it() {
    let mut reader = Reader::with_two_games();
    reader.tap("file-1");
    reader.tap(lists::REMOVE);
    reader.tap(lists::KEEP);
    assert_eq!(reader.app().library.files.len(), 1);
    reader.tap(lists::REMOVE);
    reader.tap(lists::REMOVE_NOW);
    assert!(reader.app().library.files.is_empty());
    assert!(!reader.shelf.keys().any(|name| name.starts_with("games-")));
    reader.restart();
    assert!(reader.app().library.files.is_empty());
}

#[test]
fn a_game_whose_file_has_gone_says_what_to_do() {
    let mut reader = Reader::with_two_games();
    reader.tap("file-1");
    reader.shelf.remove("games-1.pgn");
    reader.tap("game-0");
    let text = reader.text();
    assert!(text.contains("could not be read"), "{text}");
    assert!(text.contains("Remove"), "{text}");
}

#[test]
fn half_written_files_are_cleared_at_the_next_start() {
    let mut reader = Reader::with_two_games();
    reader.shelf.insert("games-9.pgn".to_owned(), vec![1, 2, 3]);
    reader.restart();
    assert!(!reader.shelf.contains_key("games-9.pgn"));
    assert!(reader.shelf.contains_key("games-1.pgn"));
}

#[test]
fn a_damaged_library_is_put_aside_and_said_so() {
    let mut reader = Reader::new(CLARA_BW_METRICS);
    reader.store.insert(LIBRARY.to_owned(), b"torn".to_vec());
    reader.start();
    assert!(reader.text().contains("was damaged"));
    assert_eq!(
        reader.store.get(DAMAGED).map(Vec::as_slice),
        Some(&b"torn"[..])
    );
}

#[test]
fn guessing_counts_first_tries_and_answers_with_the_moves_played() {
    let mut reader = Reader::with_two_games();
    reader.tap("file-1");
    reader.tap("game-0");
    reader.act(action_id(reading::MENU));
    reader.tap(reading::GUESS_WHITE);
    // The first move is wrong once, so it does not count as found.
    reader.tap("square-d2");
    reader.tap("square-d4");
    assert!(
        reader.text().contains("d4 was not played"),
        "{}",
        reader.text()
    );
    reader.tap("square-e2");
    reader.tap("square-e4");
    // Black's reply has been made and the second move is asked for.
    let text = reader.text();
    assert!(text.contains("Black played 1... e5"), "{text}");
    reader.tap("square-f2");
    reader.tap("square-f4");
    let tally = reader.table().guess.as_ref().expect("a round").tally;
    assert_eq!((tally.asked, tally.first), (2, 1));
    // The round is still there after closing.
    reader.restart();
    let tally = reader.table().guess.as_ref().expect("a round").tally;
    assert_eq!((tally.asked, tally.first), (2, 1));
    reader.tap(reading::SHOW_MOVE);
    let tally = reader.table().guess.as_ref().expect("a round").tally;
    assert_eq!((tally.asked, tally.first), (3, 1));
    reader.back();
    assert!(reader.table().guess.is_none());
}

#[test]
fn a_round_of_guessing_ends_with_the_count() {
    let mut reader = Reader::with_two_games();
    reader.tap("file-1");
    reader.tap("game-0");
    reader.act(action_id(reading::MENU));
    reader.tap(reading::GUESS_WHITE);
    let over = |reader: &Reader| {
        reader.table().guess.as_ref().expect("a round").stage == guess::Stage::Over
    };
    for _ in 0..60 {
        if over(&reader) {
            break;
        }
        reader.tap(reading::SHOW_MOVE);
    }
    assert!(over(&reader));
    let text = reader.text();
    assert!(text.contains("0 of 23 found at the first try"), "{text}");
}

#[test]
fn every_screen_fits_at_the_ordinary_and_the_larger_sizes() {
    every_screen_fits(&[
        CLARA_BW_METRICS,
        DisplayMetrics::for_panel(1072, 1448, 300, TextScale::ExtraLarge),
        DisplayMetrics::for_panel(1072, 1448, 300, TextScale::Largest),
    ]);
}

/// The typeface is made for the first panel a process measures with, and stays
/// at that panel's pixels. The smaller panel is therefore tested in a process
/// of its own, where the type is as large on it as it is on the reader.
#[test]
fn the_small_panel_passes_in_a_process_of_its_own() {
    let this = std::env::current_exe().expect("the test program");
    let run = std::process::Command::new(this)
        .args(["--exact", "--ignored", "tests::on_the_small_panel"])
        .output()
        .expect("a second run of the test program");
    let said = String::from_utf8_lossy(&run.stdout);
    assert!(
        run.status.success() && said.contains("1 passed"),
        "{said}\n{}",
        String::from_utf8_lossy(&run.stderr)
    );
}

#[test]
#[ignore = "run by the test before it, in a process of its own"]
fn on_the_small_panel() {
    let small = |scale| DisplayMetrics::for_panel(758, 1024, 212, scale);
    every_screen_fits(&[
        small(TextScale::Default),
        small(TextScale::ExtraLarge),
        small(TextScale::Largest),
    ]);
}

fn every_screen_fits(panels: &[DisplayMetrics]) {
    for metrics in panels {
        let mut reader = Reader::started(*metrics);
        reader.assert_fits("the shelf");
        reader.tap(lists::HELP);
        reader.assert_fits("how to use");
        reader.act(action_id(lists::NEXT));
        reader.assert_fits("how to use, further on");
        reader.back();
        reader.tap("open-book-fundamentals");
        reader.assert_fits("the contents");
        reader.act(action_id(lists::NEXT));
        reader.assert_fits("the contents, further on");
        reader.back();
        reader.open_game("Game 1");
        for turn in 0..40 {
            reader.assert_fits(&format!("the board after {turn} turns"));
            reader.turn(true);
        }
        reader.act(action_id(reading::MENU));
        reader.assert_fits("the menu");
        reader.act(action_id(reading::WHOLE));
        reader.assert_fits("the game as text");
        reader.turn(true);
        reader.assert_fits("the game as text, further on");
        reader.back();
        reader.act(action_id(reading::MENU));
        reader.act(action_id(reading::GUESS_BLACK));
        for turn in 0..12 {
            reader.assert_fits(&format!("the guess after {turn} turns"));
            if reader.table().guess.as_ref().expect("a round").stage == guess::Stage::Asking {
                reader.act(action_id(reading::SHOW_MOVE));
            } else {
                reader.turn(true);
            }
        }
        reader.send(&[
            (
                "A file with a rather long name about the games of a whole tournament",
                TWO_GAMES,
            ),
            ("Big", &many(60)),
        ]);
        reader.back();
        reader.back();
        reader.back();
        reader.come_back();
        reader.assert_fits("the shelf with files");
        assert_eq!(reader.app().library.files.len(), 2);
        let commands = reader.runner.action(action_id("file-1"));
        reader.run(commands);
        reader.assert_fits("the games in a file");
        reader.tap(lists::REMOVE);
        reader.assert_fits("the question before removing");
        reader.tap(lists::KEEP);
        reader.tap(lists::FIND);
        reader.write("anderssen");
        reader.assert_fits("what was found");
    }
}
