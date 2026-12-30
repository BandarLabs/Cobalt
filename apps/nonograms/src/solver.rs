//! The bounded row/column solver used for both bundled and photo puzzles.
//!
//! It is deliberately a line solver: a cell is deduced only when every
//! arrangement that fits the line's clues and the marks already on the board
//! agrees about it. This is the ordinary nonogram technique, never a search
//! over whole boards.
//!
//! The arrangements are never written out. A line of twenty-five cells can
//! have thousands, a photo is tried at seven thresholds, and a reader opens
//! two dozen photos at a time. Whether a cell can be filled or left empty
//! depends only on whether the clues before it fit on one side and the clues
//! after it on the other, and those two answers are worked out once for the
//! whole line.

#[derive(Clone, Copy, Debug, Default, Eq, Ord, PartialEq, PartialOrd)]
pub enum Cell {
    #[default]
    Unknown,
    Filled,
    Empty,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum LineState {
    Contradiction,
    Possible(Vec<Cell>),
}

/// Consecutive filled runs in one line, represented as usable clues.
#[must_use]
pub fn runs(line: impl IntoIterator<Item = bool>) -> Vec<u8> {
    let mut runs = Vec::new();
    let mut count = 0_u8;
    for filled in line {
        if filled {
            count = count.saturating_add(1);
        } else if count != 0 {
            runs.push(count);
            count = 0;
        }
    }
    if count != 0 {
        runs.push(count);
    }
    runs
}

/// Which leading clues fit in which leading cells of a line.
///
/// Kept as one flat table, a row of cell counts for each count of clues.
struct Fits {
    cells: usize,
    table: Vec<bool>,
}

impl Fits {
    /// Reads the line from one end. The other end is the same question asked
    /// of the clues and the cells both turned round.
    fn new(clues: &[usize], known: &[Cell]) -> Self {
        let mut fits = Self {
            cells: known.len() + 1,
            table: vec![false; (clues.len() + 1) * (known.len() + 1)],
        };
        for placed in 0..=clues.len() {
            for end in 0..=known.len() {
                let possible = if end == 0 {
                    placed == 0
                } else {
                    // The last of these cells is either empty or the end of
                    // the last clue placed.
                    (known[end - 1] != Cell::Filled && fits.holds(placed, end - 1))
                        || (placed > 0
                            && end >= clues[placed - 1]
                            && open(&known[end - clues[placed - 1]..end])
                            && fits.leaves_room(placed - 1, end - clues[placed - 1], known))
                };
                fits.table[placed * fits.cells + end] = possible;
            }
        }
        fits
    }

    /// Whether exactly the first `placed` clues fit in the first `end` cells.
    fn holds(&self, placed: usize, end: usize) -> bool {
        self.table[placed * self.cells + end]
    }

    /// Whether a run may start at `start` with `placed` clues before it. Two
    /// runs never touch, so all but the first need an empty cell ahead.
    fn leaves_room(&self, placed: usize, start: usize, known: &[Cell]) -> bool {
        if placed == 0 {
            return self.holds(0, start);
        }
        start > 0 && known[start - 1] != Cell::Filled && self.holds(placed, start - 1)
    }
}

/// Whether a run may lie over these cells.
fn open(cells: &[Cell]) -> bool {
    cells.iter().all(|cell| *cell != Cell::Empty)
}

/// Detects an impossible marked line and otherwise returns only forced cells.
#[must_use]
pub fn solve_line(clues: &[u8], known: &[Cell]) -> LineState {
    if clues.contains(&0) {
        return LineState::Contradiction;
    }
    let length = known.len();
    let clues: Vec<usize> = clues.iter().map(|run| usize::from(*run)).collect();
    let before = Fits::new(&clues, known);
    if !before.holds(clues.len(), length) {
        return LineState::Contradiction;
    }
    let turned_clues: Vec<usize> = clues.iter().rev().copied().collect();
    let turned: Vec<Cell> = known.iter().rev().copied().collect();
    let after = Fits::new(&turned_clues, &turned);

    let mut filled = vec![false; length];
    for (index, run) in clues.iter().enumerate() {
        for start in 0..=length.saturating_sub(*run) {
            let end = start + run;
            if end <= length
                && open(&known[start..end])
                && before.leaves_room(index, start, known)
                && after.leaves_room(clues.len() - index - 1, length - end, &turned)
            {
                filled[start..end].fill(true);
            }
        }
    }
    LineState::Possible(
        (0..length)
            .map(|cell| {
                let empty = known[cell] != Cell::Filled
                    && (0..=clues.len()).any(|placed| {
                        before.holds(placed, cell)
                            && after.holds(clues.len() - placed, length - cell - 1)
                    });
                match (filled[cell], empty) {
                    (true, false) => Cell::Filled,
                    (false, true) => Cell::Empty,
                    _ => Cell::Unknown,
                }
            })
            .collect(),
    )
}

/// Applies lines until they stop changing. `None` means a contradiction.
#[must_use]
pub fn solve_board(
    side: usize,
    row_clues: &[Vec<u8>],
    column_clues: &[Vec<u8>],
) -> Option<Vec<Cell>> {
    solve_board_rated(side, row_clues, column_clues).map(|(board, _)| board)
}

/// Number of productive row/column passes is a repeatable difficulty guide.
#[must_use]
pub fn solve_board_rated(
    side: usize,
    row_clues: &[Vec<u8>],
    column_clues: &[Vec<u8>],
) -> Option<(Vec<Cell>, usize)> {
    if side == 0 || row_clues.len() != side || column_clues.len() != side {
        return None;
    }
    let mut board = vec![Cell::Unknown; side * side];
    let mut rounds = 0;
    loop {
        let mut changed = false;
        for row in 0..side {
            let cells = (0..side)
                .map(|column| board[row * side + column])
                .collect::<Vec<_>>();
            let LineState::Possible(forced) = solve_line(&row_clues[row], &cells) else {
                return None;
            };
            for (column, cell) in forced.into_iter().enumerate() {
                let at = row * side + column;
                if board[at] == Cell::Unknown && cell != Cell::Unknown {
                    board[at] = cell;
                    changed = true;
                }
            }
        }
        for column in 0..side {
            let cells = (0..side)
                .map(|row| board[row * side + column])
                .collect::<Vec<_>>();
            let LineState::Possible(forced) = solve_line(&column_clues[column], &cells) else {
                return None;
            };
            for (row, cell) in forced.into_iter().enumerate() {
                let at = row * side + column;
                if board[at] == Cell::Unknown && cell != Cell::Unknown {
                    board[at] = cell;
                    changed = true;
                }
            }
        }
        if !changed {
            return Some((board, rounds));
        }
        rounds += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::{runs, solve_line, Cell, LineState};

    /// All line arrangements that satisfy `clues` and are compatible with `known`.
    fn candidates(length: usize, clues: &[u8], known: &[Cell]) -> Vec<Vec<Cell>> {
        if length != known.len() || clues.contains(&0) {
            return Vec::new();
        }
        let required = clues.iter().map(|run| usize::from(*run)).sum::<usize>()
            + clues.len().saturating_sub(1);
        if required > length {
            return Vec::new();
        }
        let mut output = Vec::new();
        let mut line = vec![Cell::Empty; length];
        place(0, 0, length, clues, known, &mut line, &mut output);
        output
    }

    fn place(
        clue: usize,
        cursor: usize,
        length: usize,
        clues: &[u8],
        known: &[Cell],
        line: &mut [Cell],
        output: &mut Vec<Vec<Cell>>,
    ) {
        if clue == clues.len() {
            if line[cursor..].iter().all(|cell| *cell != Cell::Filled) && compatible(line, known) {
                output.push(line.to_vec());
            }
            return;
        }
        let run = usize::from(clues[clue]);
        let later = clues[clue + 1..]
            .iter()
            .map(|value| usize::from(*value))
            .sum::<usize>()
            + clues.len().saturating_sub(clue + 2);
        let last_start = length.saturating_sub(run + later);
        for start in cursor..=last_start {
            let saved = line.to_vec();
            for cell in &mut line[cursor..start] {
                *cell = Cell::Empty;
            }
            for cell in &mut line[start..start + run] {
                *cell = Cell::Filled;
            }
            let next = start + run;
            if clue + 1 < clues.len() {
                line[next] = Cell::Empty;
                place(clue + 1, next + 1, length, clues, known, line, output);
            } else {
                place(clue + 1, next, length, clues, known, line, output);
            }
            line.copy_from_slice(&saved);
        }
    }

    fn compatible(candidate: &[Cell], known: &[Cell]) -> bool {
        candidate
            .iter()
            .zip(known)
            .all(|(candidate, known)| *known == Cell::Unknown || candidate == known)
    }

    /// The same deduction made the plain way: write every arrangement out and
    /// keep what they all agree on.
    fn solve_line_by_writing_out(clues: &[u8], known: &[Cell]) -> LineState {
        let candidates = candidates(known.len(), clues, known);
        let Some(first) = candidates.first() else {
            return LineState::Contradiction;
        };
        let mut forced = first.clone();
        for candidate in &candidates[1..] {
            for (forced, value) in forced.iter_mut().zip(candidate) {
                if *forced != *value {
                    *forced = Cell::Unknown;
                }
            }
        }
        LineState::Possible(forced)
    }

    fn brute(length: usize, clues: &[u8], known: &[Cell]) -> Vec<Vec<Cell>> {
        (0..(1_usize << length))
            .map(|bits| {
                (0..length)
                    .map(|index| {
                        if bits & (1 << index) == 0 {
                            Cell::Empty
                        } else {
                            Cell::Filled
                        }
                    })
                    .collect::<Vec<_>>()
            })
            .filter(|line| {
                runs(line.iter().map(|cell| *cell == Cell::Filled)) == clues
                    && line
                        .iter()
                        .zip(known)
                        .all(|(cell, known)| *known == Cell::Unknown || cell == known)
            })
            .collect()
    }

    #[test]
    fn candidate_generation_agrees_with_brute_force_for_a_thousand_deterministic_lines() {
        let mut seed = 0x9e37_79b9_u64;
        for _ in 0..1_000 {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            let length = 1 + usize::try_from(seed % 15).expect("line length fits usize");
            let line = (0..length)
                .map(|index| {
                    seed.rotate_left(u32::try_from(index).expect("line index fits u32")) & 1 == 1
                })
                .collect::<Vec<_>>();
            let clues = runs(line.iter().copied());
            let known = (0..length)
                .map(|index| {
                    match seed
                        .rotate_right(u32::try_from(index * 3).expect("line rotation fits u32"))
                        % 3
                    {
                        1 if line[index] => Cell::Filled,
                        1 => Cell::Empty,
                        _ => Cell::Unknown,
                    }
                })
                .collect::<Vec<_>>();
            let mut actual = candidates(length, &clues, &known);
            let mut expected = brute(length, &clues, &known);
            actual.sort();
            expected.sort();
            assert_eq!(actual, expected, "length {length}, clues {clues:?}");
        }
    }

    /// Every line of up to six cells, marked every way it can be marked,
    /// under every set of clues that could be asked of it and some that
    /// could not.
    #[test]
    fn short_lines_are_solved_the_same_as_with_every_arrangement_written_out() {
        let mut clue_sets: Vec<Vec<u8>> = (0..1_usize << 7)
            .map(|bits| runs((0..7).map(|cell| bits & (1 << cell) != 0)))
            .collect();
        clue_sets.extend([
            vec![0],
            vec![2, 0],
            vec![0, 1],
            vec![1, 0, 1],
            vec![200, 200],
        ]);
        clue_sets.sort();
        clue_sets.dedup();
        for length in 0..=6_u32 {
            for marks in 0..3_usize.pow(length) {
                let known: Vec<Cell> = (0..length)
                    .map(|cell| match marks / 3_usize.pow(cell) % 3 {
                        0 => Cell::Unknown,
                        1 => Cell::Filled,
                        _ => Cell::Empty,
                    })
                    .collect();
                for clues in &clue_sets {
                    assert_eq!(
                        solve_line(clues, &known),
                        solve_line_by_writing_out(clues, &known),
                        "{clues:?} on {known:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn random_lines_are_solved_the_same_as_with_every_arrangement_written_out() {
        let mut seed = 0x51f1_5e3d_u64;
        let mut next = |limit: u64| {
            // The high bits: the low ones of this generator repeat quickly.
            seed = seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (seed >> 33) % limit
        };
        let (mut forced, mut contradictions) = (0, 0);
        for round in 0..4_000 {
            let length = 1 + next(25);
            // Mostly full lines keep the written-out arrangements countable.
            let density = 4 + next(5);
            let line: Vec<bool> = (0..length).map(|_| next(10) < density).collect();
            let clues = runs(line.iter().copied());
            let known: Vec<Cell> = line
                .iter()
                .map(|filled| match next(8) {
                    0 | 1 if *filled => Cell::Filled,
                    0 | 1 => Cell::Empty,
                    // Now and then a mark the solution does not have, which
                    // is what a mistaken player leaves behind.
                    2 if round % 4 == 0 && *filled => Cell::Empty,
                    2 if round % 4 == 0 => Cell::Filled,
                    _ => Cell::Unknown,
                })
                .collect();
            let solved = solve_line(&clues, &known);
            assert_eq!(
                solved,
                solve_line_by_writing_out(&clues, &known),
                "{clues:?} on {known:?}"
            );
            match solved {
                LineState::Contradiction => contradictions += 1,
                LineState::Possible(cells) if cells != known => forced += 1,
                LineState::Possible(_) => {}
            }
        }
        assert!(
            forced > 200 && contradictions > 200,
            "{forced} lines moved on, {contradictions} were impossible"
        );
    }

    /// Whole boards take the solver through the half-solved lines a player
    /// or a photo really meets.
    #[test]
    fn every_bundled_puzzle_is_solved_through_the_same_lines() {
        for puzzle in crate::corpus::catalog() {
            let side = puzzle.side;
            let (rows, columns) = (puzzle.row_clues(), puzzle.column_clues());
            let mut board = vec![Cell::Unknown; side * side];
            loop {
                let before = board.clone();
                for (line, clues) in rows.iter().chain(&columns).enumerate() {
                    let cells: Vec<usize> = if line < side {
                        (0..side).map(|at| line * side + at).collect()
                    } else {
                        (0..side).map(|at| at * side + line - side).collect()
                    };
                    let known: Vec<Cell> = cells.iter().map(|at| board[*at]).collect();
                    let solved = solve_line(clues, &known);
                    assert_eq!(
                        solved,
                        solve_line_by_writing_out(clues, &known),
                        "{} line {line}",
                        puzzle.title
                    );
                    let LineState::Possible(forced) = solved else {
                        panic!("{} line {line} is impossible", puzzle.title);
                    };
                    for (at, cell) in cells.into_iter().zip(forced) {
                        board[at] = cell;
                    }
                }
                if board == before {
                    break;
                }
            }
            assert!(!board.contains(&Cell::Unknown), "{}", puzzle.title);
        }
    }

    #[test]
    fn impossible_mark_is_a_contradiction() {
        assert_eq!(
            solve_line(&[2], &[Cell::Empty, Cell::Empty, Cell::Unknown]),
            LineState::Contradiction
        );
    }
}
