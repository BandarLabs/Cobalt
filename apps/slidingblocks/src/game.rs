//! One game: where the blocks are, how they got there, and what is solved.
use crate::puzzles::{Board, Puzzle};
use std::collections::BTreeMap;

/// How many unfinished puzzles keep their place beside the one being played.
pub const PARKED: usize = 40;
/// Far beyond any puzzle here, whose longest way out is under a hundred. It
/// keeps one saved record within its bound whatever is done to a board.
pub const LONGEST: usize = 20_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Slide {
    pub block: usize,
    pub from: usize,
    pub to: usize,
}

/// A puzzle part way through: every slide since the start, all of which Undo
/// can take back.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Play {
    pub slides: Vec<Slide>,
    pub hints: usize,
}

impl Play {
    /// Moves as the pack counts them: one block sliding any distance.
    ///
    /// A block that slides twice in a row has made one move, and one put back
    /// where it came from has made none. The fewest possible is counted that
    /// way too, so feeling for a square costs nothing.
    pub fn moves(&self) -> usize {
        let mut runs: Vec<Slide> = Vec::new();
        for slide in &self.slides {
            match runs.last_mut() {
                Some(run) if run.block == slide.block => {
                    run.to = slide.to;
                    if run.from == run.to {
                        runs.pop();
                    }
                }
                _ => runs.push(*slide),
            }
        }
        runs.len()
    }

    /// Plays recorded slides from a puzzle's start, refusing a record that
    /// breaks the rules.
    pub fn replay(
        puzzle: &Puzzle,
        slides: &[(usize, usize)],
        hints: usize,
    ) -> Option<(Board, Self)> {
        let mut board = puzzle.board.clone();
        let mut play = Self {
            hints,
            ..Self::default()
        };
        for &(block, to) in slides {
            let from = board.blocks.get(block)?.start;
            if !board.slide(block, to) {
                return None;
            }
            play.slides.push(Slide { block, from, to });
        }
        Some((board, play))
    }
}

/// The best a puzzle has been solved in. `None` when it has only been solved
/// with a move shown.
pub type Best = Option<usize>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Game {
    /// The puzzle's place in the pack.
    pub puzzle: usize,
    pub board: Board,
    pub play: Play,
    pub solved: BTreeMap<usize, Best>,
    /// Unfinished puzzles, oldest first.
    pub parked: Vec<(usize, Play)>,
    /// The game a restart took off the board. It is kept until the puzzle is
    /// left, so that Undo takes back a restart like anything else and a
    /// restart needs no question first.
    pub before: Option<(Board, Play)>,
}

impl Game {
    pub fn new(puzzle: usize, puzzles: &[Puzzle]) -> Self {
        Self {
            puzzle,
            board: puzzles[puzzle].board.clone(),
            play: Play::default(),
            solved: BTreeMap::new(),
            parked: Vec::new(),
            before: None,
        }
    }

    /// Slides a block and notes the puzzle as solved if that let the black
    /// block out. Returns false for a slide that cannot be made.
    pub fn slide(&mut self, block: usize, to: usize) -> bool {
        if self.board.is_out() || self.play.slides.len() >= LONGEST {
            return false;
        }
        let from = self.board.blocks[block].start;
        if !self.board.slide(block, to) {
            return false;
        }
        self.play.slides.push(Slide { block, from, to });
        if self.board.is_out() {
            let now = (self.play.hints == 0).then(|| self.play.moves());
            let best = self.solved.entry(self.puzzle).or_insert(now);
            *best = match (*best, now) {
                (Some(before), Some(after)) => Some(before.min(after)),
                (before, after) => before.or(after),
            };
        }
        true
    }

    pub fn undo(&mut self) -> bool {
        let Some(last) = self.play.slides.pop() else {
            let Some((board, play)) = self.before.take() else {
                return false;
            };
            (self.board, self.play) = (board, play);
            return true;
        };
        self.board.blocks[last.block].start = last.from;
        true
    }

    /// Puts every block back. Undo brings the game back until the puzzle is
    /// left.
    pub fn restart(&mut self, puzzles: &[Puzzle]) {
        let start = puzzles[self.puzzle].board.clone();
        let board = std::mem::replace(&mut self.board, start);
        let play = std::mem::take(&mut self.play);
        if !play.slides.is_empty() {
            self.before = Some((board, play));
        }
    }

    /// How a puzzle stands: the one on the board, one left part way, or as it
    /// starts. The second value is whether it has been begun.
    pub fn standing(&self, puzzle: usize, puzzles: &[Puzzle]) -> (Board, bool) {
        let fresh = || (puzzles[puzzle].board.clone(), false);
        if puzzle == self.puzzle {
            let begun = !self.play.slides.is_empty() && !self.board.is_out();
            return if begun {
                (self.board.clone(), true)
            } else {
                fresh()
            };
        }
        let parked = self.parked.iter().find(|(parked, _)| *parked == puzzle);
        parked
            .filter(|(_, play)| !play.slides.is_empty())
            .and_then(|(_, play)| {
                let slides: Vec<_> = play.slides.iter().map(|s| (s.block, s.to)).collect();
                Play::replay(&puzzles[puzzle], &slides, play.hints)
            })
            .map_or_else(fresh, |(board, _)| (board, true))
    }

    /// Opens another puzzle, keeping the place in this one and going back to
    /// the place in that one if it was left part way.
    pub fn open(&mut self, puzzle: usize, puzzles: &[Puzzle]) {
        if puzzle == self.puzzle {
            // Chosen from the list again after finishing, it is a fresh go.
            if self.board.is_out() {
                self.restart(puzzles);
            }
            return;
        }
        let left = std::mem::take(&mut self.play);
        if !self.board.is_out() && left != Play::default() {
            self.parked.push((self.puzzle, left));
        }
        let kept = self
            .parked
            .iter()
            .position(|(parked, _)| *parked == puzzle)
            .map(|at| self.parked.remove(at).1);
        if self.parked.len() > PARKED {
            self.parked.remove(0);
        }
        self.puzzle = puzzle;
        self.restart(puzzles);
        self.before = None;
        if let Some(kept) = kept {
            let slides: Vec<_> = kept.slides.iter().map(|s| (s.block, s.to)).collect();
            if let Some((board, play)) = Play::replay(&puzzles[puzzle], &slides, kept.hints) {
                self.board = board;
                self.play = play;
            }
        }
    }

    /// The puzzle New game goes on to: the next one not solved yet, looking
    /// past the last to the first, or simply the next once all are solved.
    pub fn next(&self, puzzles: &[Puzzle]) -> usize {
        let after = |step: usize| (self.puzzle + step) % puzzles.len();
        (1..puzzles.len())
            .map(after)
            .find(|puzzle| !self.solved.contains_key(puzzle))
            .unwrap_or_else(|| after(1))
    }
}
