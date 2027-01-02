//! One grid's progress, and what two taps on it mean.

use crate::puzzles::{Puzzle, SIDE};

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Progress {
    /// Which words have been found, in the puzzle's own order.
    pub found: Vec<bool>,
    /// How many first letters were asked for.
    pub shown: u32,
    /// Whether it was finished once, which a restart does not take back.
    pub solved_once: bool,
}

/// What a tap on the grid did.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Tapped {
    /// The square is now the marked first letter.
    Marked,
    /// The mark was tapped again and is gone.
    Unmarked,
    /// A word was found, by its place in the list.
    Found(usize),
    /// The two squares are the ends of a word that was already ringed.
    Already(usize),
    /// The two squares are in line, and no listed word lies between them.
    Nothing,
}

impl Progress {
    pub fn new(puzzle: &Puzzle) -> Self {
        Self {
            found: vec![false; puzzle.words.len()],
            shown: 0,
            solved_once: false,
        }
    }

    pub fn count(&self) -> usize {
        self.found.iter().filter(|found| **found).count()
    }

    pub fn solved(&self) -> bool {
        self.found.iter().all(|found| *found)
    }

    /// Whether anything has been done that a list should mention.
    pub fn started(&self) -> bool {
        self.shown > 0 || self.count() > 0
    }

    pub fn restart(&mut self) {
        self.found.fill(false);
        self.shown = 0;
    }

    /// The first word on the list still to be found, and its first square.
    pub fn show_first_letter(&mut self, puzzle: &Puzzle) -> Option<(usize, usize)> {
        let index = self.found.iter().position(|found| !found)?;
        self.shown = self.shown.saturating_add(1);
        Some((index, *puzzle.words.get(index)?.cells.first()?))
    }

    /// Reads a tap. `mark` is the first letter chosen before it, if any.
    pub fn tap(&mut self, puzzle: &Puzzle, mark: &mut Option<usize>, cell: usize) -> Tapped {
        let Some(first) = mark.take() else {
            *mark = Some(cell);
            return Tapped::Marked;
        };
        if first == cell {
            return Tapped::Unmarked;
        }
        let word = word_between(puzzle, first, cell).or_else(|| self.nearly(puzzle, first, cell));
        if let Some(index) = word {
            if self.found[index] {
                return Tapped::Already(index);
            }
            self.found[index] = true;
            self.solved_once |= self.solved();
            return Tapped::Found(index);
        }
        if in_line(first, cell) {
            Tapped::Nothing
        } else {
            // No word runs between these two, so the second is somebody
            // starting again from another letter.
            *mark = Some(cell);
            Tapped::Marked
        }
    }

    /// An unfound word with one end tapped exactly and the other missed by a
    /// single square. A square is seven millimetres and a fingertip is more,
    /// and nobody lands one end of a listed word by luck.
    fn nearly(&self, puzzle: &Puzzle, first: usize, last: usize) -> Option<usize> {
        let mut near = puzzle.words.iter().enumerate().filter(|(index, word)| {
            let (Some(start), Some(end)) = (word.cells.first(), word.cells.last()) else {
                return false;
            };
            !self.found[*index]
                && [(*start, *end), (*end, *start)].iter().any(|(start, end)| {
                    (*start == first && touching(*end, last))
                        || (*end == last && touching(*start, first))
                })
        });
        let (index, _) = near.next()?;
        // Two words that near each other are for the player to tell apart.
        near.next().is_none().then_some(index)
    }
}

/// The word whose first and last letters are these squares, either way round.
fn word_between(puzzle: &Puzzle, one: usize, other: usize) -> Option<usize> {
    puzzle.words.iter().position(|word| {
        let ends = (word.cells.first().copied(), word.cells.last().copied());
        ends == (Some(one), Some(other)) || ends == (Some(other), Some(one))
    })
}

fn apart(one: usize, other: usize) -> (usize, usize) {
    (
        (one % SIDE).abs_diff(other % SIDE),
        (one / SIDE).abs_diff(other / SIDE),
    )
}

fn touching(one: usize, other: usize) -> bool {
    let (across, down) = apart(one, other);
    across <= 1 && down <= 1
}

fn in_line(one: usize, other: usize) -> bool {
    let (across, down) = apart(one, other);
    across == 0 || down == 0 || across == down
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::puzzles::{all, Word};

    /// A grid with two words in it, laid out by hand.
    fn small() -> Puzzle {
        let mut puzzle = all()[0].clone();
        puzzle.words = vec![
            Word {
                text: "Oak".into(),
                cells: vec![0, 1, 2],
            },
            Word {
                text: "Elm".into(),
                cells: vec![60, 48, 36],
            },
        ];
        puzzle
    }

    #[test]
    fn a_word_is_found_from_either_end() {
        let puzzle = small();
        for (first, last) in [(0, 2), (2, 0)] {
            let mut game = Progress::new(&puzzle);
            let mut mark = None;
            assert_eq!(game.tap(&puzzle, &mut mark, first), Tapped::Marked);
            assert_eq!(mark, Some(first));
            assert_eq!(game.tap(&puzzle, &mut mark, last), Tapped::Found(0));
            assert_eq!(mark, None);
            assert_eq!(game.count(), 1);
        }
    }

    #[test]
    fn a_tap_one_square_off_still_finds_the_word_when_only_one_word_is_near() {
        let puzzle = small();
        let mut game = Progress::new(&puzzle);
        assert_eq!(game.tap(&puzzle, &mut Some(0), 3), Tapped::Found(0));
        assert_eq!(game.tap(&puzzle, &mut Some(60), 14), Tapped::Marked);
        assert_eq!(game.tap(&puzzle, &mut Some(60), 62), Tapped::Nothing);
        assert_eq!(game.tap(&puzzle, &mut Some(60), 35), Tapped::Found(1));
        assert!(game.solved() && game.solved_once);
    }

    #[test]
    fn a_pair_with_no_word_is_refused_in_line_and_starts_again_out_of_line() {
        let puzzle = small();
        let mut game = Progress::new(&puzzle);
        let mut mark = Some(110);
        assert_eq!(game.tap(&puzzle, &mut mark, 114), Tapped::Nothing);
        assert_eq!(mark, None);
        mark = Some(110);
        assert_eq!(game.tap(&puzzle, &mut mark, 91), Tapped::Marked);
        assert_eq!(mark, Some(91));
        assert_eq!(game.tap(&puzzle, &mut mark, 91), Tapped::Unmarked);
        assert_eq!(game.count(), 0);
    }

    #[test]
    fn a_ringed_word_is_named_again_and_not_counted_twice() {
        let puzzle = small();
        let mut game = Progress::new(&puzzle);
        game.tap(&puzzle, &mut Some(0), 2);
        assert_eq!(game.tap(&puzzle, &mut Some(2), 0), Tapped::Already(0));
        assert_eq!(game.count(), 1);
    }

    #[test]
    fn a_first_letter_is_shown_for_the_next_word_not_found() {
        let puzzle = small();
        let mut game = Progress::new(&puzzle);
        game.tap(&puzzle, &mut Some(0), 2);
        assert_eq!(game.show_first_letter(&puzzle), Some((1, 60)));
        assert_eq!(game.shown, 1);
        game.restart();
        assert!(!game.started());
    }
}
