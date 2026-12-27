//! The bundled puzzles, and the blocks they are made of.
use std::collections::HashSet;

/// Squares along each side of the board.
pub const SIDE: usize = 6;
pub const CELLS: usize = SIDE * SIDE;
/// The row the black block leaves by, counted from the top.
pub const EXIT_ROW: usize = 2;
/// What the letters of a board name, in the order the pack uses them. The
/// first is the block that has to leave.
const LETTERS: &[u8] = b"ABCDEFGHIJKLMNOPQRST";
const PACK: &str = include_str!("../assets/puzzles.txt");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Grade {
    Easy,
    Medium,
    Hard,
    Expert,
}

impl Grade {
    pub const ALL: [Self; 4] = [Self::Easy, Self::Medium, Self::Hard, Self::Expert];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Easy => "Easy",
            Self::Medium => "Medium",
            Self::Hard => "Hard",
            Self::Expert => "Expert",
        }
    }

    /// The word the pack and the controls use for it.
    pub const fn key(self) -> &'static str {
        match self {
            Self::Easy => "easy",
            Self::Medium => "medium",
            Self::Hard => "hard",
            Self::Expert => "expert",
        }
    }
}

/// One straight block. It keeps its line for ever, so `start` is the only
/// thing about it a move can change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Block {
    pub across: bool,
    pub line: usize,
    pub length: usize,
    pub start: usize,
}

impl Block {
    const fn at(self, start: usize) -> Self {
        Self { start, ..self }
    }

    /// The square `step` places along the block from its left or top end.
    const fn cell(self, step: usize) -> usize {
        if self.across {
            self.line * SIDE + self.start + step
        } else {
            (self.start + step) * SIDE + self.line
        }
    }

    pub fn cells(self) -> impl Iterator<Item = usize> {
        (0..self.length).map(move |step| self.cell(step))
    }

    fn mask(self) -> u64 {
        self.cells().map(|cell| 1_u64 << cell).sum()
    }

    /// How many places the block has along its line.
    const fn places(self) -> usize {
        SIDE - self.length + 1
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Board {
    pub blocks: Vec<Block>,
}

impl Board {
    /// Reads 36 letters. `None` for anything that is not straight blocks of
    /// two or three with the first of them in the row of the opening.
    pub fn parse(text: &str) -> Option<Self> {
        let marks = text.as_bytes();
        if marks.len() != CELLS {
            return None;
        }
        let mut blocks = Vec::new();
        let mut covered = text.matches('.').count();
        for letter in LETTERS {
            let mut cells = (0..CELLS).filter(|&cell| marks[cell] == *letter);
            let (Some(first), Some(second)) = (cells.next(), cells.next()) else {
                break;
            };
            let across = second == first + 1;
            let (row, column) = (first / SIDE, first % SIDE);
            let block = Block {
                across,
                line: if across { row } else { column },
                length: 2 + cells.count(),
                start: if across { column } else { row },
            };
            if block.length > 3
                || block.start >= block.places()
                || block.cells().any(|cell| marks[cell] != *letter)
            {
                return None;
            }
            covered += block.length;
            blocks.push(block);
        }
        let leaver = blocks.first()?;
        (covered == CELLS && leaver.across && leaver.line == EXIT_ROW && leaver.length == 2)
            .then_some(Self { blocks })
    }

    fn filled(&self) -> u64 {
        self.blocks.iter().map(|block| block.mask()).sum()
    }

    /// The block lying on a square.
    pub fn occupant(&self, cell: usize) -> Option<usize> {
        self.blocks
            .iter()
            .position(|block| block.cells().any(|covered| covered == cell))
    }

    /// Every other place a block can slide to from where it is, nearest
    /// first on each side.
    pub fn places(&self, index: usize) -> Vec<usize> {
        let Some(block) = self.blocks.get(index).copied() else {
            return Vec::new();
        };
        let others = self.filled() & !block.mask();
        let free = |start: &usize| block.at(*start).mask() & others == 0;
        let mut places: Vec<usize> = (0..block.start).rev().take_while(free).collect();
        places.extend((block.start + 1..block.places()).take_while(free));
        places
    }

    /// The square the leading end of a block arrives on when it slides to
    /// `start`: the one a player points at to send it there.
    pub fn landing(&self, index: usize, start: usize) -> usize {
        let block = self.blocks[index];
        if start > block.start {
            block.at(start).cell(block.length - 1)
        } else {
            block.at(start).cell(0)
        }
    }

    /// Where a block has to slide for its leading end to arrive on `cell`.
    pub fn target(&self, index: usize, cell: usize) -> Option<usize> {
        self.places(index)
            .into_iter()
            .find(|&start| self.landing(index, start) == cell)
    }

    /// Every block that could arrive on an empty square, and how.
    pub fn reaching(&self, cell: usize) -> Vec<(usize, usize)> {
        (0..self.blocks.len())
            .filter_map(|index| Some((index, self.target(index, cell)?)))
            .collect()
    }

    /// Slides a block, refusing a place it cannot reach.
    pub fn slide(&mut self, index: usize, start: usize) -> bool {
        if !self.places(index).contains(&start) {
            return false;
        }
        self.blocks[index].start = start;
        true
    }

    /// Whether the black block has reached the opening.
    pub fn is_out(&self) -> bool {
        self.blocks[0].start + self.blocks[0].length == SIDE
    }

    /// A shortest way out from here, as blocks and their new places.
    ///
    /// A plain breadth first search. No shipped board has more than 8,000
    /// positions, which is what lets this run between two taps.
    pub fn way_out(&self) -> Option<Vec<(usize, usize)>> {
        /// A position on the search's list: the starts packed three bits to a
        /// block, the squares that are filled, and how it was reached.
        struct Step {
            key: u64,
            filled: u64,
            from: usize,
            slide: (usize, usize),
        }
        // Every place of every block, worked out once.
        let masks: Vec<Vec<u64>> = self
            .blocks
            .iter()
            .map(|block| (0..block.places()).map(|at| block.at(at).mask()).collect())
            .collect();
        let key: u64 = self
            .blocks
            .iter()
            .enumerate()
            .map(|(index, block)| start_bits(block.start) << (3 * index))
            .sum();
        let out = SIDE - self.blocks[0].length;
        let mut seen = HashSet::from([key]);
        let mut steps = vec![Step {
            key,
            filled: self.filled(),
            from: 0,
            slide: (0, 0),
        }];
        let mut next = 0;
        while next < steps.len() {
            let (key, filled) = (steps[next].key, steps[next].filled);
            if start_of(key, 0) == out {
                let mut way = Vec::new();
                while next != 0 {
                    way.push(steps[next].slide);
                    next = steps[next].from;
                }
                way.reverse();
                return Some(way);
            }
            for (index, places) in masks.iter().enumerate() {
                let start = start_of(key, index);
                let others = filled & !places[start];
                let free = |at: &usize| places[*at] & others == 0;
                let before = (0..start).rev().take_while(free);
                let after = (start + 1..places.len()).take_while(free);
                for at in before.chain(after) {
                    let moved = (key & !(7_u64 << (3 * index))) | (start_bits(at) << (3 * index));
                    if seen.insert(moved) {
                        steps.push(Step {
                            key: moved,
                            filled: others | places[at],
                            from: next,
                            slide: (index, at),
                        });
                    }
                }
            }
            next += 1;
        }
        None
    }
}

/// A place along a line is at most four, so three bits hold it.
fn start_bits(start: usize) -> u64 {
    u64::try_from(start & 7).unwrap_or(0)
}

fn start_of(key: u64, index: usize) -> usize {
    usize::try_from((key >> (3 * index)) & 7).unwrap_or(0)
}

/// Slides as the pack and the saved game write them: a letter for the block
/// and a digit for its new place.
pub fn slides_text(slides: impl IntoIterator<Item = (usize, usize)>) -> String {
    slides
        .into_iter()
        .flat_map(|(block, start)| {
            let digit = u32::try_from(start)
                .ok()
                .and_then(|n| char::from_digit(n, 10));
            [char::from(LETTERS[block]), digit.unwrap_or('0')]
        })
        .collect()
}

pub fn slides_read(text: &str) -> Option<Vec<(usize, usize)>> {
    let bytes = text.as_bytes();
    if bytes.len() % 2 != 0 {
        return None;
    }
    bytes
        .chunks_exact(2)
        .map(|pair| {
            let block = LETTERS.iter().position(|letter| *letter == pair[0])?;
            let start = char::from(pair[1]).to_digit(10)?;
            Some((block, usize::try_from(start).ok()?))
        })
        .collect()
}

#[derive(Clone, Debug)]
pub struct Puzzle {
    pub grade: Grade,
    /// Counted from one within its grade.
    pub number: usize,
    /// The 36 letters the board was read from, which is how a saved game
    /// makes sure it still belongs to this puzzle.
    pub text: &'static str,
    pub board: Board,
    /// The fewest moves there are, proved by the generator's search.
    pub fewest: usize,
    /// One way out in that many moves.
    #[cfg_attr(not(test), allow(dead_code))]
    pub way: Vec<(usize, usize)>,
}

impl Puzzle {
    pub fn name(&self) -> String {
        format!("{} {}", self.grade.name(), self.number)
    }
}

/// Every puzzle, in the order saved games number them by.
pub fn pack() -> Vec<Puzzle> {
    let mut puzzles: Vec<Puzzle> = Vec::new();
    for line in PACK.lines().filter(|line| !line.starts_with('#')) {
        let mut fields = line.split('|');
        let mut field = || fields.next().expect("a puzzle has four fields");
        let key = field();
        let grade = Grade::ALL
            .into_iter()
            .find(|grade| grade.key() == key)
            .expect("the pack names a known grade");
        let text = field();
        let number = 1 + puzzles.iter().filter(|other| other.grade == grade).count();
        puzzles.push(Puzzle {
            grade,
            number,
            text,
            board: Board::parse(text).expect("the pack holds whole boards"),
            fewest: field().parse().expect("the pack counts moves"),
            way: slides_read(field()).expect("the pack writes its way out"),
        });
    }
    puzzles
}
