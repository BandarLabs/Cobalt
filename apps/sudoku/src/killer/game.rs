//! The puzzles, and the marks a player makes on one. Nothing here knows about
//! screens or about saving.
use crate::grid::{digits, Level, CELLS, HISTORY};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

/// All nine digits, as bits 0 to 8.
pub const FULL: u16 = 0x1ff;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Cage {
    /// In reading order, so the first is the one that carries the sum.
    pub cells: Vec<usize>,
    pub sum: u8,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Puzzle {
    pub level: Level,
    /// Where this puzzle falls within its own grade, counting from one.
    pub number: usize,
    pub cages: Vec<Cage>,
    pub cage_of: [usize; CELLS],
    pub solution: [u8; CELLS],
}

/// The bundled puzzles in the order of their file. A saved game names its
/// puzzle by its place in this list, so the order never changes.
pub fn pack() -> Vec<Puzzle> {
    let mut seen = [0; Level::ALL.len()];
    include_str!("../../assets/killer.txt")
        .lines()
        .map(|line| {
            let mut parts = line.split('|');
            let mut part = || parts.next().expect("validated bundled line");
            let level = Level::parse(part()).expect("validated bundled grade");
            let letters = part().as_bytes();
            let solution = digits(part()).expect("validated bundled solution");
            seen[level.index()] += 1;
            let mut names: Vec<u8> = Vec::new();
            let mut cages: Vec<Cage> = Vec::new();
            let mut cage_of = [0; CELLS];
            for (cell, letter) in letters.iter().enumerate() {
                let cage = names.iter().position(|name| name == letter);
                let cage = cage.unwrap_or_else(|| {
                    names.push(*letter);
                    cages.push(Cage {
                        cells: Vec::new(),
                        sum: 0,
                    });
                    names.len() - 1
                });
                cages[cage].cells.push(cell);
                cages[cage].sum += solution[cell];
                cage_of[cell] = cage;
            }
            Puzzle {
                level,
                number: seen[level.index()],
                cages,
                cage_of,
                solution,
            }
        })
        .collect()
}

/// The digits in a set of bits, smallest first.
pub fn digits_in(bits: u16) -> impl Iterator<Item = u8> {
    (1..=9).filter(move |digit| bits & bit(*digit) != 0)
}

pub const fn bit(digit: u8) -> u16 {
    1 << (digit - 1)
}

pub const fn same_box(a: usize, b: usize) -> bool {
    a / 27 == b / 27 && a % 9 / 3 == b % 9 / 3
}

impl Puzzle {
    pub fn cage(&self, cell: usize) -> &Cage {
        &self.cages[self.cage_of[cell]]
    }
    /// Whether two squares may not hold the same digit.
    pub fn sees(&self, a: usize, b: usize) -> bool {
        a != b
            && (a / 9 == b / 9
                || a % 9 == b % 9
                || same_box(a, b)
                || self.cage_of[a] == self.cage_of[b])
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Position {
    pub board: [u8; CELLS],
    pub notes: [u16; CELLS],
    pub selected: Option<usize>,
    /// How many times a step was asked for on this puzzle.
    pub shown: u16,
}
impl Default for Position {
    fn default() -> Self {
        Self {
            board: [0; CELLS],
            notes: [0; CELLS],
            selected: None,
            shown: 0,
        }
    }
}
impl Position {
    /// Whether there is any work here worth keeping.
    pub fn started(&self) -> bool {
        self.board.iter().any(|&n| n != 0) || self.notes.iter().any(|&n| n != 0)
    }
}

/// The puzzle on the board, and what is kept about all the others.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Game {
    pub puzzle: usize,
    pub position: Position,
    pub undo: VecDeque<Position>,
    pub pencil: bool,
    pub checking: bool,
    pub solved: BTreeSet<usize>,
    /// Puzzles left part way through, so choosing another one loses nothing.
    pub kept: BTreeMap<usize, Position>,
}

impl Game {
    pub fn finished(&self, puzzles: &[Puzzle]) -> bool {
        self.position.board == puzzles[self.puzzle].solution
    }
    pub fn left(&self) -> usize {
        (0..CELLS)
            .filter(|&cell| self.position.board[cell] == 0)
            .count()
    }
    pub fn wrong(&self, cell: usize, puzzles: &[Puzzle]) -> bool {
        let digit = self.position.board[cell];
        digit != 0 && digit != puzzles[self.puzzle].solution[cell]
    }
    pub fn any_wrong(&self, puzzles: &[Puzzle]) -> bool {
        (0..CELLS).any(|cell| self.wrong(cell, puzzles))
    }
    fn remember(&mut self) {
        self.undo.push_back(self.position.clone());
        if self.undo.len() > HISTORY {
            self.undo.pop_front();
        }
    }
    /// Writes a digit, or adds or removes a note, in the chosen square.
    pub fn enter(&mut self, digit: u8, puzzles: &[Puzzle]) -> bool {
        let Some(cell) = self.position.selected else {
            return false;
        };
        if !(1..=9).contains(&digit) || self.finished(puzzles) {
            return false;
        }
        if self.pencil {
            // An answer stays an answer until it is erased on purpose.
            if self.position.board[cell] != 0 {
                return false;
            }
            self.remember();
            self.position.notes[cell] ^= bit(digit);
            return true;
        }
        if self.position.board[cell] == digit {
            return false;
        }
        self.remember();
        self.write(cell, digit, &puzzles[self.puzzle]);
        if self.finished(puzzles) {
            self.solved.insert(self.puzzle);
        }
        true
    }
    /// The digit goes in, and out of the notes of every square that can no
    /// longer hold it. Done by hand that is up to two dozen taps, each one a
    /// redraw of a slow screen, for a thing that takes no thought.
    fn write(&mut self, cell: usize, digit: u8, puzzle: &Puzzle) {
        self.position.board[cell] = digit;
        self.position.notes[cell] = 0;
        for other in 0..CELLS {
            if puzzle.sees(cell, other) {
                self.position.notes[other] &= !bit(digit);
            }
        }
    }
    /// Writes a digit that a shown step led to.
    pub fn fill(&mut self, cell: usize, digit: u8, puzzles: &[Puzzle]) {
        self.remember();
        self.position.selected = Some(cell);
        self.write(cell, digit, &puzzles[self.puzzle]);
        if self.finished(puzzles) {
            self.solved.insert(self.puzzle);
        }
    }
    pub fn erase(&mut self, puzzles: &[Puzzle]) -> bool {
        let Some(cell) = self.position.selected else {
            return false;
        };
        // A finished grid stays finished: a stray tap on Erase should not
        // reopen it one square short.
        if self.finished(puzzles)
            || (self.position.board[cell] == 0 && self.position.notes[cell] == 0)
        {
            return false;
        }
        self.remember();
        self.position.board[cell] = 0;
        self.position.notes[cell] = 0;
        true
    }
    /// Puts notes in every empty square: the digits not yet used around it
    /// that its cage can still make its sum with.
    pub fn fill_notes(&mut self, puzzles: &[Puzzle]) -> bool {
        let notes = crate::killer::steps::first_notes(&puzzles[self.puzzle], &self.position.board);
        if notes == self.position.notes {
            return false;
        }
        self.remember();
        self.position.notes = notes;
        true
    }
    pub fn undo(&mut self) -> bool {
        let Some(earlier) = self.undo.pop_back() else {
            return false;
        };
        // A step that was looked at stays counted: taking back the digit does
        // not take back having seen it.
        let shown = self.position.shown;
        self.position = Position { shown, ..earlier };
        true
    }
    pub fn restart(&mut self) {
        self.remember();
        self.position = Position::default();
    }
    /// Opens another puzzle, keeping this one as it was left. A puzzle that
    /// was solved opens empty, to be solved again.
    pub fn open(&mut self, puzzle: usize, puzzles: &[Puzzle]) {
        if puzzle == self.puzzle && !self.finished(puzzles) {
            return;
        }
        let finished = self.finished(puzzles);
        let leaving = std::mem::take(&mut self.position);
        if leaving.started() && !finished {
            self.kept.insert(self.puzzle, leaving);
        }
        self.undo.clear();
        self.pencil = false;
        self.position = self.kept.remove(&puzzle).unwrap_or_default();
        self.puzzle = puzzle;
    }
    /// The next puzzle not solved yet, in the same grade first and then in the
    /// ones after it. With every puzzle solved it is simply the next one.
    pub fn next(&self, puzzles: &[Puzzle]) -> usize {
        let after = (1..puzzles.len()).map(|step| (self.puzzle + step) % puzzles.len());
        let same = puzzles[self.puzzle].level;
        let open = |i: &usize| !self.solved.contains(i);
        after
            .clone()
            .filter(|&i| puzzles[i].level == same)
            .find(open)
            .or_else(|| after.clone().find(open))
            .unwrap_or((self.puzzle + 1) % puzzles.len())
    }
}
