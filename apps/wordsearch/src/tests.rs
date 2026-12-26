use super::*;
use kobo_sdk::{AppRunner, Command, StoreError, StoreRequest, TextScale, CLARA_BW_METRICS};
use kobo_sdk::{Chrome, Node};
use puzzles::SIDE;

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

fn ready_on(metrics: DisplayMetrics, record: Option<Vec<u8>>) -> AppRunner<WordSearch> {
    let mut runner = AppRunner::with_metrics(WordSearch::default(), metrics);
    runner.start();
    runner.store_result(load(record));
    runner
}

fn ready() -> AppRunner<WordSearch> {
    ready_on(CLARA_BW_METRICS, None)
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

/// Taps something and answers the save it causes, if it causes one.
fn tap(runner: &mut AppRunner<WordSearch>, name: &str) -> Vec<Vec<u8>> {
    let written = saves(&runner.action(action_id(name)));
    if !written.is_empty() {
        runner.store_result(ack());
    }
    written
}

/// Finds a word of the open puzzle by tapping its two ends.
fn find(runner: &mut AppRunner<WordSearch>, index: usize) {
    let cells = runner.app().puzzle().words[index].cells.clone();
    tap(runner, &format!("cell-{}", cells[0]));
    tap(runner, &format!("cell-{}", cells[cells.len() - 1]));
}

fn finish(runner: &mut AppRunner<WordSearch>) {
    for index in 0..runner.app().puzzle().words.len() {
        find(runner, index);
    }
}

fn shown(runner: &AppRunner<WordSearch>) -> Screen {
    runner.app().screen(&mut runner.context())
}

/// Every panel and text size the app is drawn for.
fn panels() -> Vec<DisplayMetrics> {
    let small = DisplayMetrics {
        width: 758,
        height: 1024,
        pixels_per_inch: 212,
        ..CLARA_BW_METRICS
    };
    [CLARA_BW_METRICS, small]
        .into_iter()
        .flat_map(|panel| {
            TextScale::STEPS
                .into_iter()
                .map(move |text_scale| DisplayMetrics {
                    text_scale,
                    ..panel
                })
        })
        .collect()
}

/// Checks that nothing is cut off, and that the picture is shown at the size
/// it was drawn, since a shrunk one has smaller squares than were measured.
fn assert_fits(runner: &AppRunner<WordSearch>, metrics: DisplayMetrics, what: &str) {
    let screen = shown(runner);
    let chrome = Chrome::measuring(true);
    let report = screen.diagnostics(&metrics, &chrome);
    assert!(
        !report.has_errors(),
        "{what} on {metrics:?}: {:?}",
        report.issues
    );
    let layout = screen.layout_with(&metrics, &chrome);
    for node in &screen.nodes {
        if let Node::Picture { id, source, .. } = node {
            let rect = layout
                .nodes
                .iter()
                .find(|node| node.id == *id)
                .map(|node| (node.rect.width, node.rect.height));
            let drawn = (
                i32::try_from(source.0).unwrap(),
                i32::try_from(source.1).unwrap(),
            );
            assert_eq!(rect, Some(drawn), "{what} on {metrics:?}");
        }
    }
}

#[test]
fn the_first_page_is_the_list_and_a_puzzle_opens_from_it() {
    let mut runner = ready();
    assert_eq!(runner.app().view, View::Shelf);
    tap(&mut runner, "puzzle-1");
    assert_eq!(runner.app().view, View::Board);
    assert_eq!(runner.app().current, 1);
    runner.action(ActionId::BACK);
    assert_eq!(runner.app().view, View::Shelf);
}

#[test]
fn two_taps_find_a_word_and_what_was_found_is_saved() {
    let mut runner = ready();
    tap(&mut runner, "puzzle-0");
    let cells = runner.app().puzzle().words[0].cells.clone();
    assert!(tap(&mut runner, &format!("cell-{}", cells[0])).is_empty());
    let written = tap(&mut runner, &format!("cell-{}", cells[cells.len() - 1]));
    assert_eq!(written.len(), 1, "the word found is saved at once");
    assert_eq!(runner.app().game().count(), 1);

    let reopened = ready_on(CLARA_BW_METRICS, Some(written[0].clone()));
    assert_eq!(reopened.app().view, View::Board);
    assert_eq!(reopened.app().current, 0);
    assert_eq!(reopened.app().game().count(), 1);
}

#[test]
fn a_wrong_pair_says_so_and_changes_nothing() {
    let mut runner = ready();
    tap(&mut runner, "puzzle-0");
    let puzzle = runner.app().puzzle();
    let ends = |cell: usize| {
        puzzle
            .words
            .iter()
            .any(|word| word.cells[0] == cell || word.cells[word.cells.len() - 1] == cell)
    };
    // Two squares in one row that no word starts or ends on.
    let (one, other) = (0..SQUARES)
        .flat_map(|one| (one + 1..SQUARES).map(move |other| (one, other)))
        .find(|(one, other)| one / SIDE == other / SIDE && !ends(*one) && !ends(*other))
        .unwrap();
    tap(&mut runner, &format!("cell-{one}"));
    let written = tap(&mut runner, &format!("cell-{other}"));
    assert!(written.is_empty());
    assert_eq!(runner.app().line(), "No listed word there.");
    assert_eq!(runner.app().game().count(), 0);
}

#[test]
fn a_first_letter_can_be_asked_for_and_the_word_found_from_it() {
    let mut runner = ready();
    tap(&mut runner, "puzzle-0");
    tap(&mut runner, "show");
    let word = &runner.app().puzzle().words[0];
    assert_eq!(runner.app().line(), marked_line(&word.text));
    assert_eq!(runner.app().mark, Some(word.cells[0]));
    let last = word.cells[word.cells.len() - 1];
    tap(&mut runner, &format!("cell-{last}"));
    assert_eq!(runner.app().game().count(), 1);
}

#[test]
fn the_last_word_brings_the_sentence_and_the_next_puzzle() {
    let mut runner = ready();
    tap(&mut runner, "puzzle-0");
    finish(&mut runner);
    assert!(runner.app().game().solved());
    let screen = shown(&runner);
    let layout = screen.layout_with(&CLARA_BW_METRICS, &Chrome::measuring(true));
    assert!(layout.rect_of_action(action_id("next")).is_some());
    assert!(
        layout.rect_of_action(action_id("cell-0")).is_none(),
        "the grid is read now, not tapped"
    );
    let pictures = |node: &&Node| matches!(node, Node::Picture { .. });
    assert!(
        screen.nodes.iter().filter(pictures).count() >= 2,
        "the grid, and the sentence under it"
    );
    tap(&mut runner, "next");
    assert_eq!(runner.app().current, 1);
    assert_eq!(runner.app().view, View::Board);
    assert_eq!(runner.app().game().count(), 0);
}

#[test]
fn restarting_asks_first_and_keeps_the_tick() {
    let mut runner = ready();
    tap(&mut runner, "puzzle-0");
    tap(&mut runner, "restart");
    assert_eq!(runner.app().view, View::Board, "there is nothing to clear");
    finish(&mut runner);
    tap(&mut runner, "restart");
    assert_eq!(runner.app().view, View::Restart);
    tap(&mut runner, "board");
    assert!(runner.app().game().solved());
    tap(&mut runner, "restart");
    tap(&mut runner, "confirm-restart");
    assert_eq!(runner.app().game().count(), 0);
    assert!(runner.app().game().solved_once);
}

#[test]
fn a_failed_save_keeps_the_puzzle_open_and_can_be_tried_again() {
    let mut runner = ready();
    tap(&mut runner, "puzzle-0");
    let cells = runner.app().puzzle().words[0].cells.clone();
    runner.action(action_id(&format!("cell-{}", cells[0])));
    let last = format!("cell-{}", cells[cells.len() - 1]);
    assert_eq!(saves(&runner.action(action_id(&last))).len(), 1);
    runner.store_result(StoreResult::Denied(StoreError::NoRoom));
    assert!(!runner.app().can_suspend());
    assert_fits(&runner, CLARA_BW_METRICS, "the board with a failed save");
    find(&mut runner, 1);
    assert_eq!(runner.app().game().count(), 2, "play goes on");
    let written = saves(&runner.action(action_id("retry-save")));
    assert_eq!(written.len(), 1);
    runner.store_result(ack());
    assert!(runner.app().can_suspend());
    let record = saved::decode(puzzles::all(), &written[0]).unwrap();
    assert_eq!(record.games[0].count(), 2);
}

#[test]
fn an_unreadable_record_is_kept_and_starting_over_is_offered() {
    let mut runner = ready_on(CLARA_BW_METRICS, Some(b"not a record".to_vec()));
    assert!(!runner.app().loaded);
    runner.action(action_id(recover::START_OVER));
    runner.action(action_id(recover::CONFIRM));
    let commands = runner.store_result(StoreResult::Keys(vec![saved::KEY.into()]));
    assert_eq!(saves(&commands), [b"not a record".to_vec()]);
    runner.store_result(StoreResult::Saved {
        key: format!("{}-unreadable-1", saved::KEY),
    });
    assert!(runner.app().loaded);
    assert_eq!(runner.app().view, View::Shelf);
}

#[test]
fn every_main_screen_fits_every_panel_at_every_text_size() {
    for metrics in panels() {
        let mut runner = ready_on(metrics, None);
        assert_fits(&runner, metrics, "the list");
        tap(&mut runner, "puzzle-0");
        assert_fits(&runner, metrics, "a new puzzle");
        tap(&mut runner, "show");
        assert_fits(&runner, metrics, "a shown letter");
        tap(&mut runner, "words");
        assert_fits(&runner, metrics, "the word list");
        runner.action(ActionId::BACK);
        tap(&mut runner, chrome::RULES);
        let pages = runner.context().paginate(RULES, true).len();
        for _ in 0..pages {
            assert_fits(&runner, metrics, "the rules");
            tap(&mut runner, "rules-next");
        }
        runner.action(ActionId::BACK);
        finish(&mut runner);
        assert_fits(&runner, metrics, "a finished puzzle");
        tap(&mut runner, "restart");
        assert_fits(&runner, metrics, "the question before a restart");
    }
}

#[test]
fn every_puzzle_fits_the_page_new_and_finished() {
    let mut runner = ready();
    for (index, puzzle) in puzzles::all().iter().enumerate() {
        runner.app_mut().open(index);
        assert_fits(&runner, CLARA_BW_METRICS, &puzzle.title);
        runner.app_mut().games[index].found.fill(true);
        assert_fits(&runner, CLARA_BW_METRICS, &puzzle.title);
    }
}

#[test]
fn every_title_fits_its_bar_beside_rules_and_more() {
    let mut runner = ready();
    let chrome = Chrome::measuring(true);
    for index in 0..puzzles::all().len() {
        runner.app_mut().open(index);
        let layout = shown(&runner).layout_with(&CLARA_BW_METRICS, &chrome);
        for line in layout.nodes.iter().flat_map(|node| &node.text_lines) {
            assert!(!line.ends_with('…'), "{line}");
        }
    }
}

#[test]
fn every_square_of_the_grid_can_be_tapped() {
    let mut runner = ready();
    tap(&mut runner, "puzzle-0");
    let layout = shown(&runner).layout_with(&CLARA_BW_METRICS, &Chrome::measuring(true));
    for cell in 0..SQUARES {
        let rect = layout.rect_of_action(action_id(&format!("cell-{cell}")));
        let least = CLARA_BW_METRICS.tenth_mm(65);
        assert!(
            rect.is_some_and(|rect| rect.width >= least && rect.height >= least),
            "square {cell}: {rect:?}"
        );
    }
}
