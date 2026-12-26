use super::*;
use kobo_sdk::{AppRunner, Command, StoreError, StoreRequest, TextScale, CLARA_BW_METRICS};
use kobo_sdk::{Chrome, Node};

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

fn ready_on(metrics: DisplayMetrics, record: Option<Vec<u8>>) -> AppRunner<Cryptograms> {
    let mut runner = AppRunner::with_metrics(Cryptograms::default(), metrics);
    runner.start();
    runner.store_result(load(record));
    runner
}

/// The app with one cryptogram open.
fn playing(index: usize) -> AppRunner<Cryptograms> {
    let mut runner = ready_on(CLARA_BW_METRICS, None);
    tap(&mut runner, &format!("quote-{index}"));
    runner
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
fn tap(runner: &mut AppRunner<Cryptograms>, name: &str) -> Vec<Vec<u8>> {
    let written = saves(&runner.action(action_id(name)));
    if !written.is_empty() {
        runner.store_result(ack());
    }
    written
}

/// Types the right letters for the first `count` code letters still open.
fn work_out(runner: &mut AppRunner<Cryptograms>, count: usize) {
    for _ in 0..count {
        if runner.app().game().solved(runner.app().quote()) {
            return;
        }
        let quote = runner.app().quote();
        let place = quote
            .coded()
            .iter()
            .position(|code| runner.app().game().guesses[*code] != Some(quote.meaning(*code)))
            .unwrap();
        tap(runner, &format!("place-{place}"));
        let right = quote.meaning(quote.coded()[place]);
        tap(runner, &format!("key-{}", small(right)));
    }
}

fn shown(runner: &AppRunner<Cryptograms>) -> Screen {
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
/// it was drawn, since a shrunk one has smaller letters than were measured.
fn assert_fits(runner: &AppRunner<Cryptograms>, metrics: DisplayMetrics, what: &str) {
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
            // Any taller and it would stay white on a dark screen.
            assert!(
                drawn.1 * 3 <= metrics.height,
                "{what} on {metrics:?}: {drawn:?}"
            );
        }
    }
}

#[test]
fn a_letter_goes_in_and_is_saved_and_reopening_comes_back_to_it() {
    let mut runner = playing(2);
    let code = runner.app().game().code(runner.app().quote());
    let written = tap(&mut runner, "key-e");
    assert_eq!(written.len(), 1);
    assert_eq!(runner.app().game().guesses[code], Some(4));

    let reopened = ready_on(CLARA_BW_METRICS, Some(written[0].clone()));
    assert_eq!(reopened.app().view, View::Board);
    assert_eq!(reopened.app().current, 2);
    assert_eq!(reopened.app().game(), runner.app().game());
}

#[test]
fn the_line_says_how_often_the_chosen_code_letter_appears() {
    let mut runner = playing(0);
    let quote = runner.app().quote();
    let place = quote.coded().len() - 1;
    tap(&mut runner, &format!("place-{place}"));
    let code = quote.coded()[place];
    let line = runner.app().line();
    assert!(line.starts_with(&format!("{} appears ", capital(code))));
    assert!(line.contains(&times(quote.counts()[code])));
}

#[test]
fn a_letter_taken_from_another_place_is_said_and_undo_gives_it_back() {
    let mut runner = playing(0);
    let first = runner.app().game().code(runner.app().quote());
    tap(&mut runner, "key-e");
    tap(&mut runner, "key-e");
    assert_eq!(runner.app().game().guesses[first], None);
    assert!(runner.app().line().starts_with("Taken from "));
    tap(&mut runner, chrome::UNDO);
    assert_eq!(runner.app().game().guesses[first], Some(4));
    tap(&mut runner, chrome::UNDO);
    tap(&mut runner, chrome::UNDO);
    assert_eq!(runner.app().line(), chrome::NOTHING_TO_UNDO);
}

#[test]
fn mistakes_are_shown_only_when_they_are_asked_for() {
    let mut runner = playing(0);
    let quote = runner.app().quote();
    let code = runner.app().game().code(quote);
    let wrong = (0..26)
        .find(|letter| *letter != quote.meaning(code))
        .unwrap();
    tap(&mut runner, &format!("key-{}", small(wrong)));
    assert_eq!(runner.app().struck, [false; 26]);
    tap(&mut runner, "mistakes");
    assert!(runner.app().struck[code]);
    assert_eq!(runner.app().game().checked, 1);
    // Another letter in that place takes the line away again.
    let place = quote.coded().iter().position(|c| *c == code).unwrap();
    tap(&mut runner, &format!("place-{place}"));
    tap(&mut runner, &format!("key-{}", small(quote.meaning(code))));
    assert!(!runner.app().struck[code]);
}

#[test]
fn a_letter_can_be_asked_for_and_is_counted() {
    let mut runner = playing(0);
    let quote = runner.app().quote();
    let code = runner.app().game().code(quote);
    tap(&mut runner, "show");
    assert_eq!(runner.app().game().guesses[code], Some(quote.meaning(code)));
    assert_eq!(runner.app().game().shown, 1);
}

#[test]
fn solving_it_gives_the_author_and_the_work_and_the_next_one() {
    let mut runner = playing(0);
    let quote = runner.app().quote();
    work_out(&mut runner, 25);
    work_out(&mut runner, 26);
    assert!(runner.app().game().solved(quote));
    assert_eq!(runner.app().help_line(), "Solved with nothing shown.");
    tap(&mut runner, "next");
    assert_eq!(runner.app().current, 1);
    assert!(!runner.app().game().started());
    runner.action(ActionId::BACK);
    assert_eq!(runner.app().view, View::List);
}

#[test]
fn a_line_of_the_counts_leads_to_that_letter_in_the_code() {
    let mut runner = playing(0);
    let quote = runner.app().quote();
    let code = quote.coded()[quote.coded().len() - 1];
    tap(&mut runner, "counts");
    assert_eq!(runner.app().view, View::Counts);
    tap(&mut runner, &format!("code-{}", small(code)));
    assert_eq!(runner.app().view, View::Board);
    assert_eq!(runner.app().game().code(quote), code);
}

#[test]
fn clearing_everything_asks_first() {
    let mut runner = playing(0);
    tap(&mut runner, "restart");
    assert_eq!(runner.app().view, View::Board, "there is nothing to clear");
    tap(&mut runner, "key-e");
    tap(&mut runner, "restart");
    assert_eq!(runner.app().view, View::Restart);
    tap(&mut runner, "board");
    assert!(runner.app().game().started());
    tap(&mut runner, "restart");
    tap(&mut runner, "confirm-restart");
    assert!(!runner.app().game().started());
}

#[test]
fn a_failed_save_keeps_the_letters_and_can_be_tried_again() {
    let mut runner = playing(0);
    assert_eq!(saves(&runner.action(action_id("key-e"))).len(), 1);
    runner.store_result(StoreResult::Denied(StoreError::NoRoom));
    assert!(!runner.app().can_suspend());
    let report = shown(&runner).diagnostics(&CLARA_BW_METRICS, &Chrome::measuring(true));
    assert!(!report.has_errors(), "{:?}", report.issues);
    tap(&mut runner, "key-t");
    let written = saves(&runner.action(action_id("retry-save")));
    assert_eq!(written.len(), 1);
    runner.store_result(ack());
    assert!(runner.app().can_suspend());
    let record = saved::decode(quotes::all(), &written[0]).unwrap();
    assert_eq!(&record.games[0], runner.app().game());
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
    assert_eq!(runner.app().view, View::List);
}

#[test]
fn every_main_screen_fits_every_panel_at_every_text_size() {
    // The longest quotation, which leaves the least room for everything else.
    let longest = (0..quotes::all().len())
        .max_by_key(|index| quotes::all()[*index].text.len())
        .unwrap();
    for metrics in panels() {
        let mut runner = ready_on(metrics, None);
        runner.app_mut().list_at = longest;
        assert_fits(&runner, metrics, "the list");
        tap(&mut runner, &format!("quote-{longest}"));
        assert_fits(&runner, metrics, "a new cryptogram");
        tap(&mut runner, "counts");
        assert_fits(&runner, metrics, "the counts");
        runner.action(ActionId::BACK);
        tap(&mut runner, chrome::RULES);
        let pages = runner.context().paginate(RULES, true).len();
        for _ in 0..pages {
            assert_fits(&runner, metrics, "the rules");
            tap(&mut runner, "rules-next");
        }
        runner.action(ActionId::BACK);
        work_out(&mut runner, 26);
        assert_fits(&runner, metrics, "a solved cryptogram");
        tap(&mut runner, "restart");
        assert_fits(&runner, metrics, "the question before clearing");
    }
}

#[test]
fn every_quotation_fits_new_and_solved() {
    let mut runner = playing(0);
    for index in 0..quotes::all().len() {
        runner.app_mut().open(index);
        assert_fits(&runner, CLARA_BW_METRICS, &quotes::all()[index].text);
        let quote = &quotes::all()[index];
        for letter in 0..26 {
            runner.app_mut().games[index].guesses[quote.code_for(letter)] = Some(letter);
        }
        assert_fits(&runner, CLARA_BW_METRICS, &quote.text);
    }
}

#[test]
fn the_alphabet_keeps_its_full_size_under_the_longest_quotation() {
    let longest = (0..quotes::all().len())
        .max_by_key(|index| quotes::all()[*index].text.len())
        .unwrap();
    let runner = playing(longest);
    let layout = shown(&runner).layout_with(&CLARA_BW_METRICS, &Chrome::measuring(true));
    for letter in 0..26 {
        let rect = layout.rect_of_action(action_id(&format!("key-{}", small(letter))));
        let least = CLARA_BW_METRICS.tenth_mm(80);
        assert!(
            rect.is_some_and(|rect| rect.width >= least && rect.height >= least),
            "{}: {rect:?}",
            capital(letter)
        );
    }
}

#[test]
fn every_cryptogram_is_on_one_page_of_the_list_and_can_be_tapped() {
    let mut runner = ready_on(CLARA_BW_METRICS, None);
    let contents = runner.app().contents(&CLARA_BW_METRICS);
    let starts = runner.app().page_starts(&contents);
    let mut seen = Vec::new();
    for start in &starts {
        let layout = shown(&runner).layout_with(&CLARA_BW_METRICS, &Chrome::measuring(true));
        let next = seen.len();
        assert_eq!(*start, next);
        for index in next..runner.app().quotes.len() {
            let action = action_id(&format!("quote-{index}"));
            let Some(rect) = layout.rect_of_action(action) else {
                break;
            };
            // A line of the list can be shared by two pictures.
            let across = rect.x + rect.width / 2;
            let tall = (0..CLARA_BW_METRICS.height)
                .filter(|y| layout.hit_test(across, *y) == Some(action))
                .count();
            let least = usize::try_from(CLARA_BW_METRICS.tenth_mm(80)).unwrap();
            assert!(tall >= least, "{index}: {tall}");
            seen.push(index);
        }
        tap(&mut runner, "list-next");
    }
    assert_eq!(seen.len(), runner.app().quotes.len());
}

#[test]
fn a_part_of_the_list_opens_at_its_start_and_the_list_at_the_last_one_played() {
    let mut runner = ready_on(CLARA_BW_METRICS, None);
    let count = runner.app().quotes.len();
    for index in [2, 0, 1] {
        tap(&mut runner, &format!("part-{index}"));
        assert_eq!(runner.app().list_at, Part::at(index, count).start);
    }
    let start = runner.app().list_at;
    tap(&mut runner, &format!("quote-{start}"));
    assert_eq!(runner.app().current, start);
    tap(&mut runner, chrome::NEW_GAME);
    runner.action(ActionId::BACK);
    let layout = shown(&runner).layout_with(&CLARA_BW_METRICS, &Chrome::measuring(true));
    let current = runner.app().current;
    assert!(layout
        .rect_of_action(action_id(&format!("quote-{current}")))
        .is_some());
}
