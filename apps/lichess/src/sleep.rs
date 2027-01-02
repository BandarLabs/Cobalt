//! The puzzles left for the reader to show while it sleeps, one a day.
//!
//! The record is written when a batch of puzzles is downloaded and then left
//! alone. Solving a puzzle here moves its position on, so a record written
//! later would show a board halfway through its own answer.
use super::{chess, Puzzle};
use kobo_sdk::sleep_page::{SleepEntry, SleepPage, MOST_ENTRIES};
use kobo_sdk::SleepScene;
use std::fmt::Write as _;

/// A puzzle a day out of a fresh batch, carrying on from the `last` record.
///
/// Yesterday's and today's boards stay where they were: one may be on the
/// panel this evening, and the answer printed tomorrow has to be to the board
/// its owner saw today. The batch is taken from its end, since the app offers
/// it from the start and a puzzle solved an hour ago is a poor one to leave
/// on the panel.
pub(super) fn page(batch: &[Puzzle], last: Option<&SleepPage>, today: i64) -> SleepPage {
    let mut page = SleepPage::new(SleepScene::Chess);
    let mut from = today;
    if let Some(last) = last {
        for day in [today - 1, today] {
            if let Some(entry) = last.on(day) {
                page.add(day, entry.clone());
                from = today + 1;
            }
        }
    }
    let untouched = batch
        .iter()
        .rev()
        .filter(|puzzle| puzzle.cursor == 0)
        .filter_map(|puzzle| {
            let title = format!("Lichess puzzle {}", puzzle.id);
            answer(puzzle).map(|answer| SleepEntry::chess(&title, &puzzle.fen, &answer))
        });
    for (day, entry) in (from..).zip(untouched).take(MOST_ENTRIES) {
        if !page.add(day, entry) {
            break;
        }
    }
    page
}

/// The whole solution as a chess column prints it: "1. Be6+ Kd8 2. Qf8#",
/// or from Black's side "1... Qh3+ 2. Rg3".
fn answer(puzzle: &Puzzle) -> Option<String> {
    let mut fen = puzzle.fen.clone();
    let mut black = chess::side_to_move(&fen)? == 'b';
    let mut number = 1;
    let mut answer = String::new();
    for (at, movement) in puzzle.solution.iter().enumerate() {
        let (next, san) = chess::play(&fen, movement)?;
        if at > 0 {
            answer.push(' ');
        }
        if !black {
            let _ = write!(answer, "{number}. ");
        } else if at == 0 {
            let _ = write!(answer, "{number}... ");
        }
        answer.push_str(&san);
        if matches!(chess::terminal(&next), Some((_, Some(_)))) {
            answer.push('#');
        } else if chess::in_check(&next) {
            answer.push('+');
        }
        number += i32::from(black);
        black = !black;
        fen = next;
    }
    (!answer.is_empty()).then_some(answer)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kobo_sdk::{DeskData, SleepMoment};

    const FEN: &str = "q5nr/1ppknQpp/3p4/1P2p3/4P3/B1PP1b2/B5PP/5K2 w - - 1 1";

    fn puzzle(id: &str, fen: &str, solution: &[&str]) -> Puzzle {
        Puzzle {
            id: id.to_owned(),
            fen: fen.to_owned(),
            solution: solution.iter().map(|&movement| movement.into()).collect(),
            cursor: 0,
        }
    }

    fn batch(names: std::ops::Range<u32>) -> Vec<Puzzle> {
        names
            .map(|n| puzzle(&n.to_string(), FEN, &["a2e6", "d7d8", "f7f8"]))
            .collect()
    }

    #[test]
    fn an_answer_is_numbered_from_the_side_to_move_with_its_checks_and_mate() {
        assert_eq!(
            answer(&puzzle("00sHx", FEN, &["a2e6", "d7d8", "f7f8"])).as_deref(),
            Some("1. Be6+ Kd8 2. Qf8#")
        );
        let black = "6k1/6b1/pp4R1/3Pp2p/1P2N2q/P2QBK2/7r/4R3 b - - 0 1";
        assert_eq!(
            answer(&puzzle(
                "uy83z",
                black,
                &["h4h3", "e3g3", "h3f5", "g3f4", "f5f4"]
            )),
            None,
            "a move that is not legal leaves the puzzle out"
        );
        assert_eq!(
            answer(&puzzle(
                "uy83z",
                black,
                &["h4h3", "g6g3", "h3f5", "e3f4", "f5f4"]
            ))
            .as_deref(),
            Some("1... Qh3+ 2. Rg3 Qf5+ 3. Bf4 Qxf4#")
        );
    }

    #[test]
    fn a_puzzle_already_begun_is_not_shown_from_the_middle() {
        let mut puzzles = batch(0..3);
        puzzles[1].cursor = 2;
        let record = String::from_utf8(page(&puzzles, None, 20_812).encode().unwrap()).unwrap();
        assert!(record.contains("puzzle 2\n") && record.contains("puzzle 0\n"));
        assert!(!record.contains("puzzle 1\n"));
        for puzzle in &mut puzzles {
            puzzle.cursor = 1;
        }
        assert!(page(&puzzles, None, 20_812).encode().is_none());
    }

    #[test]
    fn a_new_batch_changes_neither_todays_board_nor_the_answer_to_yesterdays() {
        let first = page(&batch(0..32), None, 20_812);
        let second = page(&batch(100..132), Some(&first), 20_820);
        for day in [20_819, 20_820] {
            assert_eq!(first.on(day), second.on(day));
        }
        assert_ne!(first.on(20_821), second.on(20_821));
        // Two batches in one day: no board was up yesterday to answer for.
        let again = page(&batch(100..132), Some(&first), 20_812);
        assert_eq!(again.on(20_812), first.on(20_812));
        assert_eq!(again.on(20_811), None);
        let record = String::from_utf8(second.encode().unwrap()).unwrap();
        assert_eq!(record.matches("\nday\t").count(), MOST_ENTRIES);
        assert!(DeskData::default().take_page(
            SleepScene::Chess,
            &record,
            SleepMoment {
                unix: 20_820 * 86_400,
                offset_minutes: 0,
                time_format: kobo_sdk::clock::TimeFormat::Hours24,
            }
        ));
    }
}
