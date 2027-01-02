//! The puzzles, and the marks a player makes on one. Nothing here knows about
//! screens or about saving.
use std::collections::{BTreeMap, BTreeSet, VecDeque};

pub const HISTORY: usize = 64;
/// The sizes there are, smallest first.
pub const SIDES: [usize; 5] = [6, 7, 8, 9, 10];

/// A set of squares, one bit for each. The largest board has a hundred.
pub type Squares = u128;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Level {
    Easy,
    Medium,
    Hard,
}
impl Level {
    pub const ALL: [Self; 3] = [Self::Easy, Self::Medium, Self::Hard];
    pub const fn name(self) -> &'static str {
        match self {
            Self::Easy => "Easy",
            Self::Medium => "Medium",
            Self::Hard => "Hard",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Puzzle {
    pub side: usize,
    /// Stars in every row, column and region.
    pub stars: usize,
    pub level: Level,
    /// Where this puzzle falls among those of its size and grade, from one.
    pub number: usize,
    /// Which region each square is in, counting from zero.
    pub regions: Vec<usize>,
    pub solution: Squares,
}

/// The bundled puzzles in the order of their file. A saved game names its
/// puzzle by its place in this list, so the order never changes.
pub fn pack() -> Vec<Puzzle> {
    let mut seen: BTreeMap<(usize, Level), usize> = BTreeMap::new();
    include_str!("../assets/puzzles.txt")
        .lines()
        .map(|line| {
            let mut parts = line.split('|');
            let mut part = || parts.next().expect("validated bundled line");
            let side: usize = part().parse().expect("validated bundled size");
            let stars = part().parse().expect("validated bundled star count");
            let name = part();
            let level = Level::ALL
                .into_iter()
                .find(|level| level.name().eq_ignore_ascii_case(name))
                .expect("validated bundled grade");
            let regions = part().bytes().map(|b| usize::from(b - b'A')).collect();
            let solution = part()
                .bytes()
                .enumerate()
                .filter(|(_, mark)| *mark == b'*')
                .fold(0, |set, (cell, _)| set | one(cell));
            let number = seen.entry((side, level)).or_default();
            *number += 1;
            Puzzle {
                side,
                stars,
                level,
                number: *number,
                regions,
                solution,
            }
        })
        .collect()
}

pub const fn one(cell: usize) -> Squares {
    1 << cell
}

pub const fn holds(set: Squares, cell: usize) -> bool {
    (set >> cell) & 1 == 1
}

/// The squares in a set, in reading order.
pub fn cells_of(set: Squares) -> impl Iterator<Item = usize> {
    (0..128).filter(move |&cell| holds(set, cell))
}

pub fn count(set: Squares) -> usize {
    usize::try_from(set.count_ones()).unwrap_or(0)
}

impl Puzzle {
    pub const fn squares(&self) -> usize {
        self.side * self.side
    }
    /// How many stars the whole board takes.
    pub const fn total(&self) -> usize {
        self.side * self.stars
    }
    /// The rows, then the columns, then the regions, each as its squares.
    pub fn units(&self) -> Vec<Squares> {
        let mut units = vec![0; self.side * 3];
        for cell in 0..self.squares() {
            for unit in self.through(cell) {
                units[unit] |= one(cell);
            }
        }
        units
    }
    /// The three units a square is in.
    pub fn through(&self, cell: usize) -> [usize; 3] {
        [
            cell / self.side,
            self.side + cell % self.side,
            self.side * 2 + self.regions[cell],
        ]
    }
    /// The squares round one, corners included.
    pub fn near(&self, cell: usize) -> Squares {
        let (row, column) = (cell / self.side, cell % self.side);
        (0..self.squares())
            .filter(|&other| {
                other != cell
                    && row.abs_diff(other / self.side) <= 1
                    && column.abs_diff(other % self.side) <= 1
            })
            .fold(0, |set, other| set | one(other))
    }
}

/// What is wrong with the stars on the board by the rules alone, which gives
/// nothing away about where they should be.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Broken {
    Touching,
    Row(usize),
    Column(usize),
    Region,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Tool {
    #[default]
    Star,
    Dot,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Position {
    pub stars: Squares,
    /// Squares the player has marked as empty.
    pub dots: Squares,
    /// How many times a step was asked for on this puzzle.
    pub shown: u16,
}
impl Position {
    /// Whether there is any work here worth keeping.
    pub const fn started(&self) -> bool {
        self.stars | self.dots != 0
    }
}

/// The puzzle on the board, and what is kept about all the others.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Game {
    pub puzzle: usize,
    pub position: Position,
    pub undo: VecDeque<Position>,
    pub tool: Tool,
    pub checking: bool,
    /// Whether every square the stars rule out is dotted without being asked.
    pub dotting: bool,
    /// Whether the regions are drawn without their greys.
    pub plain: bool,
    pub solved: BTreeSet<usize>,
    /// Puzzles left part way through, so choosing another one loses nothing.
    pub kept: BTreeMap<usize, Position>,
}

impl Game {
    pub fn finished(&self, puzzles: &[Puzzle]) -> bool {
        self.position.stars == puzzles[self.puzzle].solution
    }
    /// The stars that are in the wrong place and the dots on a star's square.
    pub fn wrong(&self, puzzles: &[Puzzle]) -> Squares {
        let solution = puzzles[self.puzzle].solution;
        (self.position.stars & !solution) | (self.position.dots & solution)
    }
    pub fn broken(&self, puzzles: &[Puzzle]) -> Option<Broken> {
        let puzzle = &puzzles[self.puzzle];
        let stars = self.position.stars;
        if self.touching(puzzle) != 0 {
            return Some(Broken::Touching);
        }
        let over = puzzle
            .units()
            .iter()
            .position(|&unit| count(unit & stars) > puzzle.stars)?;
        Some(match over / puzzle.side {
            0 => Broken::Row(over + 1),
            1 => Broken::Column(over - puzzle.side + 1),
            _ => Broken::Region,
        })
    }
    /// The stars with another one beside them.
    fn touching(&self, puzzle: &Puzzle) -> Squares {
        let stars = self.position.stars;
        cells_of(stars)
            .filter(|&cell| puzzle.near(cell) & stars != 0)
            .fold(0, |set, cell| set | one(cell))
    }
    /// The stars that break a rule together. They are all shown, because the
    /// rules do not say which of them is the wrong one.
    pub fn clash(&self, puzzles: &[Puzzle]) -> Squares {
        let puzzle = &puzzles[self.puzzle];
        let stars = self.position.stars;
        puzzle
            .units()
            .into_iter()
            .map(|unit| unit & stars)
            .filter(|&held| count(held) > puzzle.stars)
            .fold(self.touching(puzzle), |set, held| set | held)
    }
    /// The squares shown with a dot: the player's own, and with automatic dots
    /// on, every one that touches a star or whose row, column or region has
    /// all its stars. By hand that is one slow screen update for each square,
    /// for a thing that takes no thought.
    pub fn dotted(&self, puzzles: &[Puzzle]) -> Squares {
        let out = if self.dotting {
            crate::steps::ruled_out(&puzzles[self.puzzle], self.position.stars)
        } else {
            0
        };
        (self.position.dots | out) & !self.position.stars
    }
    fn remember(&mut self) {
        self.undo.push_back(self.position.clone());
        if self.undo.len() > HISTORY {
            self.undo.pop_front();
        }
    }
    fn after_stars(&mut self, puzzles: &[Puzzle]) {
        if self.finished(puzzles) {
            self.solved.insert(self.puzzle);
        }
    }
    /// Puts the chosen mark on a square, or takes it off again.
    pub fn mark(&mut self, cell: usize, puzzles: &[Puzzle]) -> bool {
        if self.finished(puzzles) || cell >= puzzles[self.puzzle].squares() {
            return false;
        }
        self.remember();
        let square = one(cell);
        let position = &mut self.position;
        let (put, other) = match self.tool {
            Tool::Star => (&mut position.stars, &mut position.dots),
            Tool::Dot => (&mut position.dots, &mut position.stars),
        };
        *put ^= square;
        *other &= !square;
        self.after_stars(puzzles);
        true
    }
    /// Puts down what a shown step led to.
    pub fn apply(&mut self, stars: Squares, dots: Squares, puzzles: &[Puzzle]) {
        self.remember();
        self.position.stars |= stars;
        self.position.dots = (self.position.dots | dots) & !self.position.stars;
        self.after_stars(puzzles);
    }
    pub fn undo(&mut self) -> bool {
        let Some(earlier) = self.undo.pop_back() else {
            return false;
        };
        // A step that was looked at stays counted: taking back the star does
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
        let finished = self.finished(puzzles);
        if puzzle == self.puzzle && !finished {
            return;
        }
        let leaving = std::mem::take(&mut self.position);
        if leaving.started() && !finished {
            self.kept.insert(self.puzzle, leaving);
        }
        self.undo.clear();
        self.tool = Tool::Star;
        self.position = self.kept.remove(&puzzle).unwrap_or_default();
        self.puzzle = puzzle;
    }
    /// The next puzzle not solved yet, of the same size first and then of the
    /// ones after it. With every puzzle solved it is simply the next one.
    pub fn next(&self, puzzles: &[Puzzle]) -> usize {
        let after = (1..puzzles.len()).map(|step| (self.puzzle + step) % puzzles.len());
        let same = puzzles[self.puzzle].side;
        let open = |i: &usize| !self.solved.contains(i);
        after
            .clone()
            .filter(|&i| puzzles[i].side == same)
            .find(open)
            .or_else(|| after.clone().find(open))
            .unwrap_or((self.puzzle + 1) % puzzles.len())
    }
}
