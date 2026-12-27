use super::*;
use art::{entries, Entry, Plan};
use game::{fingerprint, Game, Progress, Puzzle, Verdict, MIDDLE, SHORTEST};
use kobo_sdk::game as chrome;
use kobo_sdk::{AppRunner, Chrome, Command, DisplayMetrics, StoreError, StoreRequest};
use kobo_ui::{Node, TextScale};
use std::collections::BTreeSet;

type Runner = AppRunner<SevenLetters>;

fn loaded(key: &str, value: Option<Vec<u8>>) -> StoreResult {
    StoreResult::Loaded {
        key: key.into(),
        value,
    }
}

/// Opens the app as it finds its shelf: the way played last, and the record of
/// each way.
fn opened(
    metrics: DisplayMetrics,
    last: Option<Way>,
    middle: Option<Vec<u8>>,
    once: Option<Vec<u8>>,
) -> Runner {
    let mut runner = AppRunner::with_metrics(SevenLetters::default(), metrics);
    runner.start();
    let last = last.map(|way| saved::key(way).into());
    runner.store_result(loaded(saved::LAST, last));
    runner.store_result(loaded(saved::key(Way::Middle), middle));
    runner.store_result(loaded(saved::key(Way::Once), once));
    runner
}

fn ready_on(metrics: DisplayMetrics, way: Way) -> Runner {
    opened(metrics, Some(way), None, None)
}

fn ready(way: Way) -> Runner {
    ready_on(kobo_ui::CLARA_BW_METRICS, way)
}

fn tap(runner: &mut Runner, name: &str) -> Vec<Command> {
    runner.action(action_id(name))
}

fn shown(runner: &mut Runner) -> Screen {
    let mut context = runner.context();
    // The app measures names itself, at the owner's text size as it is run.
    kobo_ui::with_text_scale(context.metrics().text_scale, || {
        runner.app_mut().screen(&mut context)
    })
}

fn game(runner: &Runner) -> &Game {
    &runner.app().half().game
}

fn notice(runner: &Runner) -> &str {
    &runner.app().half().notice
}

/// The first puzzle's words to find.
fn needed(runner: &Runner) -> Vec<&'static str> {
    runner.app().half().puzzles[0].needed.clone()
}

/// Taps the letters that spell a word, as a player would.
fn spell(runner: &mut Runner, word: &str) {
    for letter in word.chars() {
        let game = game(runner);
        let place = game
            .order
            .chars()
            .enumerate()
            .position(|(place, known)| known == letter && (game.entered || game.free(place)))
            .expect("the letter can be taken");
        tap(runner, &format!("tile-{place}"));
    }
}

fn play(runner: &mut Runner, word: &str) -> Vec<Command> {
    spell(runner, word);
    tap(runner, "enter")
}

fn written(commands: &[Command]) -> Option<Vec<u8>> {
    saves(commands).into_iter().next().map(|(_, value)| value)
}

fn saves(commands: &[Command]) -> Vec<(String, Vec<u8>)> {
    commands
        .iter()
        .filter_map(|command| match command {
            Command::Store(StoreRequest::Save { key, value }) => Some((key.clone(), value.clone())),
            _ => None,
        })
        .collect()
}

fn read_back(runner: &Runner, bytes: &[u8]) -> Game {
    saved::decode(bytes, &runner.app().half().puzzles).expect("readable")
}

/// Whether a puzzle's letters can spell a word by the rule of its way.
fn spelled(puzzle: &Puzzle, word: &str) -> bool {
    match puzzle.way {
        Way::Middle => {
            word.contains(puzzle.middle())
                && word.chars().all(|letter| puzzle.letters.contains(letter))
        }
        Way::Once => {
            let mut letters: Vec<char> = puzzle.letters.chars().collect();
            word.chars().all(|letter| {
                letters
                    .iter()
                    .position(|known| *known == letter)
                    .map(|place| letters.remove(place))
                    .is_some()
            })
        }
    }
}

#[test]
fn every_puzzle_can_be_finished_with_its_own_letters() {
    for way in Way::ALL {
        let puzzles = way.pack();
        assert_eq!(puzzles.len(), 245);
        let mut keys = BTreeSet::new();
        for puzzle in &puzzles {
            let letters = puzzle.letters;
            assert_eq!(letters.len(), LETTERS);
            assert!(keys.insert(puzzle.key()), "{letters} appears twice");
            let counts = match way {
                Way::Middle => 15..=32,
                Way::Once => 11..=24,
            };
            let count = puzzle.needed.len();
            assert!(counts.contains(&count), "{letters}: {count} words");
            assert!(
                puzzle.needed.iter().any(|word| puzzle.whole(word)),
                "{letters}: no word uses every letter"
            );
            for word in puzzle.needed.iter().chain(&puzzle.others) {
                assert!((SHORTEST..=way.longest()).contains(&word.len()), "{word}");
                assert!(spelled(puzzle, word), "{letters}: {word}");
                assert!(!puzzle.is_unlisted(fingerprint(word)), "{word}");
            }
            let all: BTreeSet<_> = puzzle.needed.iter().chain(&puzzle.others).collect();
            assert_eq!(all.len(), puzzle.needed.len() + puzzle.others.len());
        }
    }
}

#[test]
fn the_seven_letters_round_a_middle_one_are_all_different() {
    for puzzle in Way::Middle.pack() {
        let different: BTreeSet<char> = puzzle.letters.chars().collect();
        assert_eq!(different.len(), LETTERS, "{}", puzzle.letters);
        assert_eq!(puzzle.letters.chars().nth(MIDDLE), Some(puzzle.middle()));
    }
}

#[test]
fn the_words_of_each_length_are_together_and_in_alphabetical_order() {
    for puzzle in Way::ALL.into_iter().flat_map(Way::pack) {
        let groups = puzzle.lengths();
        assert_eq!(groups.first().map(|group| group.start), Some(0));
        assert_eq!(
            groups.last().map(|group| group.end),
            Some(puzzle.needed.len())
        );
        for group in groups {
            let words = &puzzle.needed[group];
            assert!(words.windows(2).all(|pair| pair[0] < pair[1]));
            assert!(words.iter().all(|word| word.len() == words[0].len()));
        }
    }
}

#[test]
fn a_word_is_needed_or_other_or_refused_for_a_reason_that_is_named() {
    for way in Way::ALL {
        let puzzle = &way.pack()[0];
        assert_eq!(puzzle.judge(puzzle.needed[2]), Verdict::Needed(2));
        assert_eq!(puzzle.judge(puzzle.others[1]), Verdict::Other(1));
        let (middle, outer) = (puzzle.middle().to_string(), &puzzle.letters[..1]);
        assert_eq!(puzzle.judge(&middle.repeat(3)), Verdict::Short);
        assert_eq!(puzzle.judge(&middle.repeat(4)), Verdict::Unknown);
        let without = match way {
            Way::Middle => Verdict::NoMiddle,
            Way::Once => Verdict::Unknown,
        };
        assert_eq!(puzzle.judge(&outer.repeat(4)), without);
    }
}

#[test]
fn the_sum_of_a_word_is_the_one_the_script_writes() {
    // The published test values for 32-bit FNV-1a.
    assert_eq!(fingerprint(""), 0x811c_9dc5);
    assert_eq!(fingerprint("a"), 0xe40c_292c);
    assert_eq!(fingerprint("foobar"), 0xbf9c_f968);
}

/// The words the page has written on its lines or in its squares.
fn on_the_page(runner: &Runner) -> Vec<Entry> {
    let half = runner.app().half();
    entries(
        half.puzzle(),
        half.game.progress(),
        half.game.hints,
        half.newest,
    )
}

#[test]
fn a_found_word_is_written_on_the_page_and_leaves_no_word_in_hand() {
    for way in Way::ALL {
        let mut runner = ready(way);
        let count = needed(&runner).len();
        let word = needed(&runner)[0];
        assert_eq!(on_the_page(&runner), vec![Entry::Line; count]);
        let plan = runner.app_mut().half_mut().plan(kobo_ui::CLARA_BW_METRICS);
        let empty = plan.words(&on_the_page(&runner)).pixels;
        let commands = play(&mut runner, word);
        assert!(
            written(&commands).is_some(),
            "a found word is saved at once"
        );
        assert!(game(&runner).typed.is_empty());
        assert_eq!(notice(&runner), format!("Found: {word}"));
        assert_eq!(game(&runner).progress().found, [0]);
        let page = on_the_page(&runner);
        assert_eq!(page[0], Entry::New(word.to_owned()));
        assert_eq!(page.len(), count, "the page never changes in length");
        assert_ne!(plan.words(&page).pixels, empty);
    }
}

#[test]
fn a_refused_word_stays_to_be_read_and_the_next_letter_starts_another() {
    for way in Way::ALL {
        let mut runner = ready(way);
        let word = needed(&runner)[0];
        play(&mut runner, word);
        play(&mut runner, word);
        assert_eq!(notice(&runner), "Already found.");
        assert_eq!(game(&runner).word(), word);
        assert!(game(&runner).entered && !game(&runner).struck);
        tap(&mut runner, "tile-0");
        assert_eq!(game(&runner).typed, [0]);
        assert_eq!(notice(&runner), "");
        assert_eq!(game(&runner).progress().found.len(), 1);
    }
}

#[test]
fn erasing_goes_on_from_a_word_that_is_not_in_the_list() {
    let mut runner = ready(Way::Middle);
    let word = needed(&runner)[0];
    spell(&mut runner, word);
    tap(&mut runner, "tile-3");
    tap(&mut runner, "tile-3");
    tap(&mut runner, "enter");
    assert_eq!(notice(&runner), "Not in the word list.");
    assert!(game(&runner).struck);
    tap(&mut runner, "erase");
    tap(&mut runner, "erase");
    assert!(!game(&runner).entered && !game(&runner).struck);
    assert_eq!(game(&runner).word(), word);
}

#[test]
fn a_letter_tapped_in_the_stick_is_taken_out_of_the_word() {
    let mut runner = ready(Way::Once);
    let whole = game(&runner).order.clone();
    play(&mut runner, &whole);
    assert_eq!(notice(&runner), "Not in the word list.");
    assert!(game(&runner).struck);
    tap(&mut runner, "erase");
    assert_eq!(game(&runner).word(), whole[..LETTERS - 1]);
    tap(&mut runner, "enter");
    tap(&mut runner, "word-0");
    assert_eq!(game(&runner).word(), whole[1..LETTERS - 1]);
    assert!(!game(&runner).entered && !game(&runner).struck);
}

#[test]
fn a_word_too_short_is_gone_on_with_and_not_begun_again() {
    for way in Way::ALL {
        let mut runner = ready(way);
        let word = needed(&runner)[0];
        assert_eq!(word.len(), SHORTEST);
        play(&mut runner, &word[..SHORTEST - 1]);
        assert_eq!(notice(&runner), "Words have four letters or more.");
        play(&mut runner, &word[SHORTEST - 1..]);
        assert_eq!(game(&runner).progress().found, [0]);
    }
}

#[test]
fn a_refused_word_is_not_there_after_closing_the_app() {
    for way in Way::ALL {
        let mut runner = ready(way);
        for place in 1..=SHORTEST {
            tap(&mut runner, &format!("tile-{place}"));
        }
        let bytes = written(&tap(&mut runner, "enter")).expect("a record");
        assert!(game(&runner).struck);
        assert_eq!(read_back(&runner, &bytes).word(), "");
    }
}

#[test]
fn first_letters_stand_on_the_page_only_when_they_are_asked_for() {
    for way in Way::ALL {
        let mut runner = ready(way);
        let mut words = needed(&runner);
        if way == Way::Middle {
            words.sort_unstable();
        }
        let commands = tap(&mut runner, "hints");
        for (entry, word) in on_the_page(&runner).iter().zip(&words) {
            let first = word.chars().next().expect("a letter");
            assert_eq!(*entry, Entry::Hint(first, word.len()));
        }
        // The choice is the owner's until it is changed, and is kept.
        let bytes = written(&commands).expect("a record");
        assert!(read_back(&runner, &bytes).hints);
        tap(&mut runner, "hints");
        assert!(on_the_page(&runner).iter().all(|e| *e == Entry::Line));
    }
}

#[test]
fn how_to_begin_is_said_until_the_first_word_of_each_way_and_never_again() {
    let mut runner = ready(Way::Middle);
    for (way, name) in view::WAYS {
        tap(&mut runner, name);
        assert_eq!(runner.app().way, way);
        assert_eq!(notice(&runner), view::START);
        tap(&mut runner, "tile-3");
        assert_eq!(notice(&runner), view::START);
        let word = needed(&runner)[0];
        tap(&mut runner, "erase");
        play(&mut runner, word);
        tap(&mut runner, "tile-3");
        assert_eq!(notice(&runner), "");
        runner.app_mut().open(1);
        assert_eq!(notice(&runner), "");
    }
}

#[test]
fn a_rare_word_is_taken_and_never_needed() {
    for way in Way::ALL {
        let mut runner = ready(way);
        let word = runner.app().half().puzzles[0].others[0];
        play(&mut runner, word);
        assert_eq!(notice(&runner), format!("An extra word: {word}"));
        let half = runner.app().half();
        assert_eq!(half.game.progress().others, [0]);
        assert_eq!(half.game.progress().found, [0_usize; 0]);
        assert!(view::tally(half.puzzle(), half.game.progress()).ends_with("1 extra"));
    }
}

#[test]
fn a_rude_word_is_counted_and_never_printed() {
    // No rude word is written here either. Any sum will do for one, since a
    // sum is all the app has.
    let puzzle = &Way::Middle.pack()[0];
    let progress = Progress {
        unlisted: vec![7],
        ..Progress::default()
    };
    assert!(view::tally(puzzle, &progress).ends_with("1 extra"));
    let list = WordList::new(puzzle, &progress, &kobo_ui::CLARA_BW_METRICS);
    let text: String = list.screens().iter().map(text_of).collect();
    assert!(text.contains("1 word is not shown."));
}

#[test]
fn finding_every_word_ends_the_puzzle_and_offers_the_next_one() {
    for way in Way::ALL {
        let mut runner = ready(way);
        let needed = needed(&runner);
        for word in &needed {
            play(&mut runner, word);
        }
        assert!(runner.app().half().finished());
        let screen = shown(&mut runner);
        let foot = screen.bottom_action.as_ref().expect("a way on");
        assert_eq!(foot.action.label, "Next puzzle");
        let half = runner.app().half();
        assert_eq!(
            view::tally(half.puzzle(), half.game.progress()),
            format!("{0} of {0} words", needed.len())
        );
        tap(&mut runner, "next");
        assert_eq!(game(&runner).puzzle, 1);
        assert!(!runner.app().half().finished());
    }
}

#[test]
fn a_shown_word_is_told_apart_from_a_found_one() {
    for way in Way::ALL {
        let mut runner = ready(way);
        tap(&mut runner, "show-word");
        let half = runner.app().half();
        assert_eq!(half.game.progress().shown, [0]);
        assert!(view::tally(half.puzzle(), half.game.progress()).contains("1 shown"));
        let italic = on_the_page(&runner)
            .iter()
            .filter(|entry| matches!(entry, Entry::Shown(_)))
            .count();
        assert_eq!(italic, 1);
    }
}

#[test]
fn showing_all_words_asks_first_and_can_be_declined() {
    let mut runner = ready(Way::Middle);
    tap(&mut runner, "show-all");
    assert_eq!(runner.app().view, View::ShowAll);
    tap(&mut runner, "play");
    assert!(!game(&runner).progress().started());
    tap(&mut runner, "show-all");
    tap(&mut runner, "confirm-show-all");
    assert!(runner.app().half().finished());
    assert!(game(&runner).progress().found.is_empty());
}

#[test]
fn a_word_without_the_middle_letter_is_told_which_letter_it_needs() {
    let mut runner = ready(Way::Middle);
    for _ in 0..SHORTEST {
        tap(&mut runner, "tile-0");
    }
    tap(&mut runner, "enter");
    let middle = runner.app().half().puzzle().middle().to_ascii_uppercase();
    assert_eq!(
        notice(&runner),
        format!("Every word uses the middle letter, {middle}.")
    );
}

#[test]
fn a_letter_is_used_again_or_only_once_as_the_way_has_it() {
    for (way, count) in [(Way::Middle, Way::Middle.longest()), (Way::Once, 1)] {
        let mut runner = ready(way);
        for _ in 0..way.longest() + 5 {
            tap(&mut runner, "tile-3");
        }
        assert_eq!(game(&runner).typed.len(), count);
    }
}

#[test]
fn a_shuffle_keeps_the_word_and_the_middle_letter_and_never_spells_an_answer() {
    for way in Way::ALL {
        let puzzles = way.pack();
        for index in (0..puzzles.len()).step_by(7) {
            let puzzle = &puzzles[index];
            let mut game = Game::new(&puzzles);
            game.open(index, &puzzles);
            game.take(2);
            game.take(5);
            let word = game.word();
            for _ in 0..20 {
                let before = game.order.clone();
                game.shuffle(&puzzles);
                assert_ne!(game.order, before, "puzzle {}", index + 1);
                assert_eq!(way.key(&game.order), puzzle.key());
                assert_eq!(game.word(), word);
                for known in puzzle.needed.iter().chain(&puzzle.others) {
                    assert!(!game.order.contains(known), "{} spells {known}", game.order);
                }
            }
        }
    }
}

#[test]
fn a_new_game_opens_the_next_puzzle_not_started_and_keeps_the_last() {
    for way in Way::ALL {
        let mut runner = ready(way);
        let word = needed(&runner)[0];
        play(&mut runner, word);
        runner.app_mut().half_mut().game.progress[1].found.push(0);
        tap(&mut runner, chrome::MORE);
        tap(&mut runner, chrome::NEW_GAME);
        assert_eq!(game(&runner).puzzle, 2);
        tap(&mut runner, "puzzles");
        tap(&mut runner, "puzzle-0");
        assert_eq!(runner.app().view, View::Play);
        assert_eq!(game(&runner).progress().found, [0]);
    }
}

#[test]
fn clearing_a_puzzle_asks_first_and_leaves_the_others_alone() {
    let mut runner = ready(Way::Once);
    let word = needed(&runner)[0];
    tap(&mut runner, "list");
    tap(&mut runner, "clear");
    assert_eq!(runner.app().view, View::List, "nothing to clear yet");
    runner.action(ActionId::BACK);
    play(&mut runner, word);
    runner.app_mut().half_mut().game.progress[4].found.push(1);
    runner.app_mut().halves[Way::Middle as usize].game.progress[0]
        .found
        .push(1);
    tap(&mut runner, "list");
    tap(&mut runner, "clear");
    tap(&mut runner, "confirm-clear");
    assert!(!game(&runner).progress[0].started());
    assert!(game(&runner).progress[4].started());
    let middle = &runner.app().halves[Way::Middle as usize];
    assert!(middle.game.progress[0].started());
}

#[test]
fn going_to_the_other_way_and_back_finds_the_page_as_it_was_left() {
    let mut runner = ready(Way::Middle);
    let word = needed(&runner)[0];
    play(&mut runner, word);
    tap(&mut runner, "tile-3");
    let commands = tap(&mut runner, "way-once");
    assert_eq!(
        saves(&commands),
        [(saved::LAST.to_owned(), b"once".to_vec())],
        "only the way is written"
    );
    assert_eq!(runner.app().way, Way::Once);
    assert!(!game(&runner).progress().started());
    let other = needed(&runner)[0];
    let commands = play(&mut runner, other);
    assert_eq!(saves(&commands)[0].0, saved::key(Way::Once));
    tap(&mut runner, "way-middle");
    assert_eq!(game(&runner).word(), game(&runner).order[MIDDLE..=MIDDLE]);
    assert_eq!(game(&runner).progress().found, [0]);
    assert!(tap(&mut runner, "way-middle")
        .iter()
        .all(|command| { !matches!(command, Command::Store(StoreRequest::Save { .. })) }));
}

#[test]
fn the_app_opens_with_the_last_puzzle_of_the_way_played_last() {
    let record = |way: Way, puzzle: usize| {
        let puzzles = way.pack();
        let mut game = Game::new(&puzzles);
        game.open(puzzle, &puzzles);
        Some(saved::encode(&game, &puzzles).expect("a record"))
    };
    for (last, way, puzzle) in [
        (Some(Way::Once), Way::Once, 7),
        (Some(Way::Middle), Way::Middle, 3),
        (None, Way::Middle, 3),
    ] {
        let mut runner = opened(
            kobo_ui::CLARA_BW_METRICS,
            last,
            record(Way::Middle, 3),
            record(Way::Once, 7),
        );
        assert_eq!((runner.app().way, game(&runner).puzzle), (way, puzzle));
        let bar = shown(&mut runner).top_bar.expect("a bar");
        assert_eq!(bar.title, format!("Seven Letters {}", puzzle + 1));
    }
}

#[test]
fn a_record_brings_back_the_puzzle_the_letters_and_every_word() {
    for way in Way::ALL {
        let puzzles = way.pack();
        let mut game = Game::new(&puzzles);
        game.open(30, &puzzles);
        game.shuffle(&puzzles);
        game.take(6);
        game.take(1);
        game.progress[30] = Progress {
            found: vec![3, 1],
            shown: vec![0],
            others: vec![2],
            unlisted: Vec::new(),
        };
        game.progress[200].found.push(5);
        let bytes = saved::encode(&game, &puzzles).expect("a small record");
        let back = saved::decode(&bytes, &puzzles).expect("the same record");
        assert_eq!(back.puzzle, 30);
        assert_eq!(back.order, game.order);
        assert_eq!(back.word(), game.word());
        assert_eq!(back.progress, game.progress);
    }
}

#[test]
fn a_word_with_a_letter_twice_comes_back_with_two_letters_taken() {
    let puzzles = Way::Once.pack();
    // The first puzzle has two of the letter I.
    let mut game = Game::new(&puzzles);
    assert_eq!(&game.order[..2], "ii");
    game.take(1);
    game.take(0);
    let bytes = saved::encode(&game, &puzzles).expect("a record");
    let back = saved::decode(&bytes, &puzzles).expect("the same record");
    assert_eq!(back.word(), "ii");
    assert!(!back.free(0) && !back.free(1));
}

/// A record as an earlier build wrote it, with one puzzle in it.
fn record(way: Way, puzzle: &str, words: &str) -> Vec<u8> {
    let schema = match way {
        Way::Middle => "honeycomb.game",
        Way::Once => "honeycomb.once",
    };
    format!(
        r#"{{"schema":"{schema}","version":1,"payload":{{"puzzle":"{puzzle}","progress":[{{"letters":"{puzzle}",{words}}},{{"letters":"qqqqqqq","found":"gone"}}]}}}}"#
    )
    .into_bytes()
}

#[test]
fn a_record_from_before_the_newer_fields_still_opens() {
    for way in Way::ALL {
        let puzzles = way.pack();
        let word = puzzles[3].needed[1];
        let words = format!(r#""found":"{word} notaword""#);
        let bytes = record(way, &puzzles[3].key(), &words);
        let game = saved::decode(&bytes, &puzzles).expect("older record");
        assert_eq!(game.puzzle, 3);
        assert_eq!(game.order, puzzles[3].letters);
        assert_eq!(game.progress[3].found, [1]);
        assert_eq!(game.progress.iter().filter(|p| p.started()).count(), 1);
    }
}

#[test]
fn a_game_saved_before_there_were_two_ways_opens_where_it_was() {
    // Written by the build that had only the middle letter.
    let bytes = br#"{"schema":"honeycomb.game","version":1,"payload":{"puzzle":"tadegru","order":"dgutrea","typed":"trade","hints":true,"progress":[{"letters":"tadegru","found":"date","shown":"","others":"","unlisted":""}]}}"#;
    let runner = opened(kobo_ui::CLARA_BW_METRICS, None, Some(bytes.to_vec()), None);
    assert_eq!(runner.app().way, Way::Middle);
    let game = game(&runner);
    assert_eq!((game.puzzle, game.hints), (1, true));
    assert_eq!(game.word(), "trade");
    assert_eq!(game.progress().found.len(), 1);
}

#[test]
fn a_word_that_has_changed_lists_since_it_was_saved_is_still_found() {
    for way in Way::ALL {
        let puzzles = way.pack();
        let (needed, other) = (puzzles[3].needed[1], puzzles[3].others[2]);
        let words = format!(r#""found":"{other}","others":"{needed}""#);
        let bytes = record(way, &puzzles[3].key(), &words);
        let game = saved::decode(&bytes, &puzzles).expect("older record");
        assert_eq!(game.progress[3].found, [1]);
        assert_eq!(game.progress[3].others, [2]);
    }
}

#[test]
fn a_damaged_or_later_record_is_kept_and_never_written_over() {
    for way in Way::ALL {
        let puzzles = way.pack();
        let good = saved::encode(&Game::new(&puzzles), &puzzles).expect("record");
        let good = String::from_utf8(good).expect("json");
        let typed = |word: &str| {
            good.replace("\"typed\":\"\"", &format!("\"typed\":\"{word}\""))
                .into_bytes()
        };
        for bytes in [
            Vec::new(),
            b"{}".to_vec(),
            vec![0xff; 40],
            good.replace("\"version\":1", "\"version\":2").into_bytes(),
            typed("zzzz"),
            typed(&puzzles[0].letters.repeat(3)),
            good.replace(
                &format!("\"order\":\"{}\"", puzzles[0].letters),
                "\"order\":\"abcdefg\"",
            )
            .into_bytes(),
        ] {
            let mut records = [None, None];
            records[way as usize] = Some(bytes);
            let [middle, once] = records;
            let mut runner = opened(kobo_ui::CLARA_BW_METRICS, Some(way), middle, once);
            let half = runner.app().half();
            assert!(!half.loaded && half.load_error.is_some());
            assert!(written(&tap(&mut runner, "tile-0")).is_none());
            // The other way has its own record and is there to be played.
            let (_, name) = view::WAYS[1 - way as usize];
            tap(&mut runner, name);
            assert!(runner.app().half().loaded);
            let mut context = runner.context();
            runner.app_mut().on_background(&mut context);
            assert!(runner.app().halves[way as usize].draft.bytes().is_empty());
        }
    }
}

#[test]
fn starting_over_copies_the_unreadable_record_aside_before_writing_a_new_one() {
    for way in Way::ALL {
        let unreadable = b"not a saved game".to_vec();
        let mut records = [None, None];
        records[way as usize] = Some(unreadable.clone());
        let [middle, once] = records;
        let mut runner = opened(kobo_ui::CLARA_BW_METRICS, Some(way), middle, once);
        tap(&mut runner, recover::START_OVER);
        tap(&mut runner, recover::CONFIRM);
        let key = saved::key(way);
        let commands = runner.store_result(StoreResult::Keys(vec![key.into()]));
        let copy = recover::free_key(key, &[]);
        assert_eq!(saves(&commands), [(copy.clone(), unreadable)]);
        assert!(!runner.app().half().loaded);
        let commands = runner.store_result(StoreResult::Saved { key: copy });
        assert!(runner.app().half().loaded);
        let fresh = saves(&commands);
        assert_eq!(fresh[0].0, key);
        read_back(&runner, &fresh[0].1);
    }
}

#[test]
fn even_a_finished_collection_fits_the_record() {
    for way in Way::ALL {
        let puzzles = way.pack();
        let mut game = Game::new(&puzzles);
        for (progress, puzzle) in game.progress.iter_mut().zip(&puzzles) {
            progress.found = (0..puzzle.needed.len()).collect();
            progress.others = (0..puzzle.others.len()).collect();
        }
        let bytes = saved::encode(&game, &puzzles).expect("in bounds");
        let back = saved::decode(&bytes, &puzzles).expect("readable");
        for (before, after) in game.progress.iter().zip(&back.progress) {
            assert_eq!(before.found, after.found);
        }
    }
}

#[test]
fn a_failed_save_offers_the_retry_on_the_page_and_keeps_every_word() {
    let mut runner = ready(Way::Once);
    let word = needed(&runner)[0];
    play(&mut runner, word);
    runner.store_result(StoreResult::Denied(StoreError::NoRoom));
    assert!(runner.app().half().unsaved() && !runner.app().can_suspend());
    let screen = shown(&mut runner);
    assert!(text_of(&screen).contains("Your last words are not saved."));
    let bytes = written(&tap(&mut runner, "retry-save")).expect("written again");
    assert_eq!(read_back(&runner, &bytes).progress[0].found, [0]);
    runner.store_result(StoreResult::Saved {
        key: saved::key(Way::Once).into(),
    });
    assert!(runner.app().can_suspend());
}

#[test]
fn the_words_in_hand_are_saved_when_the_owner_leaves() {
    let mut runner = ready(Way::Middle);
    for (_, name) in view::WAYS {
        tap(&mut runner, name);
        let commands = tap(&mut runner, "tile-3");
        assert!(
            written(&commands).is_none(),
            "a letter alone writes nothing"
        );
    }
    let mut context = runner.context();
    runner.app_mut().on_background(&mut context);
    for half in &runner.app().halves {
        let back = saved::decode(half.draft.bytes(), &half.puzzles).expect("readable");
        assert_eq!(back.word(), back.order[MIDDLE..=MIDDLE]);
    }
}

/// Every panel the Store lists, at every text size.
fn panels() -> Vec<DisplayMetrics> {
    let mut panels = Vec::new();
    for (width, height, pixels_per_inch) in [(1072, 1448, 300), (758, 1024, 212), (1264, 1680, 300)]
    {
        for text_scale in TextScale::STEPS {
            panels.push(DisplayMetrics {
                width,
                height,
                pixels_per_inch,
                text_scale,
            });
        }
    }
    panels
}

/// Checks that nothing is cut off, and that each picture is shown at the size
/// it was drawn, since a shrunk one has smaller letters than were measured.
fn assert_fits(screen: &Screen, metrics: &DisplayMetrics, name: &str) {
    let report = screen.diagnostics(metrics, &Chrome::measuring(true));
    assert!(
        report.issues.is_empty(),
        "{name} on {metrics:?}: {:?}",
        report.issues
    );
    for node in &screen.nodes {
        if let Node::Picture { id, source, .. } = node {
            let rect = report
                .layout
                .nodes
                .iter()
                .find(|node| node.id == *id)
                .map(|node| (node.rect.width, node.rect.height));
            let drawn = (
                i32::try_from(source.0).unwrap(),
                i32::try_from(source.1).unwrap(),
            );
            assert_eq!(rect, Some(drawn), "{name} on {metrics:?}");
            // Any taller and it would stay white on a dark screen.
            assert!(
                drawn.1 * 3 <= metrics.height,
                "{name} on {metrics:?}: {drawn:?}"
            );
        }
    }
}

#[test]
fn every_page_fits_every_panel_at_every_text_size() {
    for way in Way::ALL {
        // The puzzles with the most and the fewest words, and one in between.
        let puzzles = way.pack();
        let mut order: Vec<usize> = (0..puzzles.len()).collect();
        order.sort_by_key(|&index| puzzles[index].needed.len());
        let picked = [order[0], order[order.len() / 2], order[order.len() - 1]];
        for metrics in panels() {
            for index in picked {
                pages_fit(&metrics, &puzzles[index], index);
            }
        }
    }
}

fn pages_fit(metrics: &DisplayMetrics, puzzle: &Puzzle, index: usize) {
    let mut runner = ready_on(*metrics, puzzle.way);
    let runner = &mut runner;
    runner.app_mut().open(index);
    assert_fits(&shown(runner), metrics, "blanks");
    let plan = runner.app_mut().half_mut().plan(*metrics);
    if let Plan::Middle(plan) = plan {
        let (line, capital) = plan.line();
        assert!(
            line * 10 >= capital * 14,
            "{metrics:?}: {line} for {capital}"
        );
    }
    let half = runner.app_mut().half_mut();
    half.game.typed = match puzzle.way {
        Way::Middle => vec![MIDDLE; puzzle.way.longest()],
        Way::Once => (0..LETTERS).collect(),
    };
    assert_fits(&shown(runner), metrics, "a full line");
    let mut longest = puzzle.others.clone();
    longest.sort_by_key(|word| kobo_ui::measure_text(word, kobo_ui::FontSize::Body).0);
    for word in longest.iter().rev().take(3) {
        let answer = Outcome::Other((*word).to_owned());
        runner.app_mut().half_mut().notice = view::answer(&answer, puzzle);
        assert_fits(&shown(runner), metrics, "an extra word");
    }
    runner.app_mut().half_mut().game.typed.clear();
    play(runner, puzzle.needed[puzzle.needed.len() - 1]);
    assert_fits(&shown(runner), metrics, "one found");
    tap(runner, chrome::MORE);
    assert_fits(&shown(runner), metrics, "the menu");
    tap(runner, chrome::MORE);
    tap(runner, "hints");
    assert_fits(&shown(runner), metrics, "first letters");
    for route in ["puzzles", "show-all", chrome::RULES] {
        tap(runner, route);
        assert_fits(&shown(runner), metrics, route);
        runner.action(ActionId::BACK);
    }
    runner.app_mut().half_mut().game.progress[index].others = (0..puzzle.others.len()).collect();
    tap(runner, "list");
    for screen in runner.app().list.screens() {
        assert_fits(&screen, metrics, "the word list");
    }
    runner.action(ActionId::BACK);
    tap(runner, "show-all");
    tap(runner, "confirm-show-all");
    assert_fits(&shown(runner), metrics, "finished");
}

#[test]
fn an_unreadable_record_and_its_question_fit_with_the_way_to_the_other() {
    for metrics in panels() {
        let mut runner = opened(metrics, None, Some(b"damaged".to_vec()), None);
        assert_fits(&shown(&mut runner), &metrics, "unreadable");
        tap(&mut runner, recover::START_OVER);
        assert_fits(&shown(&mut runner), &metrics, "start over");
    }
}

#[test]
fn the_two_ways_are_named_by_their_rules_and_never_cut_off() {
    for metrics in panels() {
        let screen = shown(&mut ready_on(metrics, Way::Middle));
        let layout = screen.layout_with(&metrics, &Chrome::measuring(true));
        let there = |name: &str| layout.nodes.iter().any(|node| node.text_lines == [name]);
        let [rules, short] = view::NAMES;
        let whole = |names: [&str; 2]| names.into_iter().all(there);
        assert!(whole(rules) || whole(short), "{metrics:?}");
        // Only the smallest panel at the largest sizes has the short ones.
        assert!(whole(rules) || metrics.width == 758, "{metrics:?}");
    }
}

#[test]
fn every_puzzle_has_its_words_on_the_page_and_letters_to_tap() {
    let metrics = kobo_ui::CLARA_BW_METRICS;
    for way in Way::ALL {
        let mut runner = ready(way);
        for index in 0..runner.app().half().puzzles.len() {
            runner.app_mut().open(index);
            let plan = runner.app_mut().half_mut().plan(metrics);
            for place in plan.letters() {
                assert!(
                    place.width >= metrics.tenth_mm(90) && place.height >= metrics.tenth_mm(90),
                    "puzzle {}: {place:?}",
                    index + 1
                );
            }
            if let Plan::Once(plan) = &plan {
                let squares = plan.squares();
                for (at, one) in squares.iter().enumerate() {
                    assert!(one.right() <= plan.width && one.foot() <= plan.words_height);
                    let least = metrics.tenth_mm(30);
                    assert!(one.height >= least, "puzzle {}: {one:?}", index + 1);
                    for other in &squares[at + 1..] {
                        let beside = one.right() <= other.left || other.right() <= one.left;
                        assert!(beside || one.foot() < other.top, "puzzle {}", index + 1);
                    }
                }
            }
            assert_fits(&shown(&mut runner), &metrics, "a puzzle");
        }
    }
}

#[test]
fn the_letters_are_tapped_apart_and_stay_where_they_are() {
    let metrics = kobo_ui::CLARA_BW_METRICS;
    let place = |runner: &mut Runner, tile: usize| {
        shown(runner)
            .layout_with(&metrics, &Chrome::measuring(true))
            .rect_of_action(action_id(&format!("tile-{tile}")))
            .expect("a letter")
    };
    for way in Way::ALL {
        let mut runner = ready(way);
        let before: Vec<_> = (0..LETTERS).map(|t| place(&mut runner, t)).collect();
        for (index, one) in before.iter().enumerate() {
            for other in &before[index + 1..] {
                let beside = one.x + one.width <= other.x + 1 || other.x + other.width <= one.x + 1;
                assert!(beside || one.y + one.height <= other.y + 1);
            }
        }
        let words = needed(&runner);
        for word in &words[..words.len() - 1] {
            play(&mut runner, word);
            assert_eq!(place(&mut runner, 0), before[0]);
        }
    }
}

#[test]
fn the_rules_are_those_of_the_way_on_the_page() {
    let mut runner = ready(Way::Middle);
    for (name, rule) in [
        ("way-middle", "Every word uses the middle letter"),
        ("way-once", "Each letter can be used once"),
    ] {
        tap(&mut runner, name);
        let text = runner.app().rules_text();
        assert!(text.contains("any of the 245.") && text.contains(rule));
    }
}

fn walk(nodes: &[Node], visit: &mut impl FnMut(&Node)) {
    for node in nodes {
        visit(node);
        if let Node::Band { slots, .. } = node {
            for slot in slots {
                walk(&slot.nodes, visit);
            }
        }
    }
}

/// The words on a screen, for looking for one.
fn text_of(screen: &Screen) -> String {
    let mut text = String::new();
    walk(&screen.nodes, &mut |node| match node {
        Node::Text { text: words, .. }
        | Node::RichText { text: words, .. }
        | Node::Secondary { text: words, .. }
        | Node::Banner { text: words, .. } => {
            text.push_str(words);
            text.push('\n');
        }
        _ => {}
    });
    text
}
