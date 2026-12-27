//! The steps a person takes, one at a time and each with its reason.
//!
//! This is what grades the puzzles and what stands behind Show a step. It is
//! the same list, in the same order, as `tools/generate_killer.py`, and a test here
//! solves all the bundled puzzles with it, so a step the app can explain is
//! always enough to go on with and no puzzle ever needs a guess.
use super::game::{bit, digits_in, Puzzle, FULL};
use crate::grid::{Level, CELLS};
use std::cmp::Reverse;

/// One line of reasoning, ready to be shown on the board.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Step {
    /// The squares the reason rests on.
    pub because: Vec<usize>,
    /// The squares it says something about.
    pub target: Vec<usize>,
    /// What each open square in either could hold before the step.
    pub notes: Vec<(usize, u16)>,
    /// The digits the step rules out.
    pub struck: Vec<(usize, u16)>,
    /// The digit it settles, when it settles one.
    pub answer: Option<(usize, u8)>,
    pub text: String,
}

/// A step before it is taken: what it does, and what it had to know.
struct Found {
    because: Vec<usize>,
    does: Does,
    /// The digits that had to be out of each square for the step to hold. A
    /// digit that was still possible needs no earlier step to explain it.
    needs: Vec<(usize, u16)>,
    text: String,
}

enum Does {
    Place(usize, u8),
    Strike(Vec<(usize, u16)>),
}

const HOUSES: usize = 27;

fn house(which: usize) -> [usize; 9] {
    std::array::from_fn(|i| match which / 9 {
        0 => which * 9 + i,
        1 => i * 9 + which - 9,
        _ => {
            let corner = (which - 18) / 3 * 27 + (which - 18) % 3 * 3;
            corner + i / 3 * 9 + i % 3
        }
    })
}

const fn houses_of(cell: usize) -> [usize; 3] {
    [cell / 9, 9 + cell % 9, 18 + cell / 27 * 3 + cell % 9 / 3]
}

fn in_house(cell: usize, which: usize) -> bool {
    houses_of(cell).contains(&which)
}

const BOXES: [&str; 9] = [
    "top left",
    "top middle",
    "top right",
    "middle left",
    "centre",
    "middle right",
    "bottom left",
    "bottom middle",
    "bottom right",
];

fn house_name(which: usize) -> String {
    match which / 9 {
        0 => format!("row {}", which + 1),
        1 => format!("column {}", which - 8),
        _ => format!("the {} box", BOXES[which - 18]),
    }
}

fn starting(text: &str) -> String {
    let mut letters = text.chars();
    letters.next().map_or_else(String::new, |first| {
        first.to_uppercase().collect::<String>() + letters.as_str()
    })
}

/// "3", "3 and 5", "3, 5 and 8".
fn listed(items: &[String], joint: &str) -> String {
    match items.split_last() {
        None => String::new(),
        Some((only, [])) => only.clone(),
        Some((last, rest)) => format!("{} {joint} {last}", rest.join(", ")),
    }
}

fn digit_list(bits: u16, joint: &str) -> String {
    listed(
        &digits_in(bits)
            .map(|digit| digit.to_string())
            .collect::<Vec<_>>(),
        joint,
    )
}

/// The ways some squares can add up.
#[derive(Debug, Default)]
struct Ways {
    /// What each square holds in at least one way.
    allowed: Vec<u16>,
    /// The digits that every way uses.
    shared: u16,
    /// The different sets of digits, for squares that cannot repeat one.
    sets: Vec<u16>,
}

struct Search<'a> {
    masks: &'a [u16],
    /// Whether two of the squares may hold the same digit.
    repeats: bool,
    picked: Vec<u16>,
    ways: Ways,
}

impl Search<'_> {
    fn place(&mut self, at: usize, used: u16, left: i32) {
        if at == self.masks.len() {
            if left == 0 {
                self.ways.shared &= used;
                for (allowed, picked) in self.ways.allowed.iter_mut().zip(&self.picked) {
                    *allowed |= picked;
                }
                if !self.ways.sets.contains(&used) {
                    self.ways.sets.push(used);
                }
            }
            return;
        }
        let rest = i32::try_from(self.masks.len() - at - 1).unwrap_or(0);
        let (least, most) = if self.repeats {
            (rest, rest * 9)
        } else {
            (rest * (rest + 1) / 2, rest * 9 - rest * (rest - 1) / 2)
        };
        let open = if self.repeats {
            self.masks[at]
        } else {
            self.masks[at] & !used
        };
        for digit in digits_in(open) {
            let after = left - i32::from(digit);
            if after < least || after > most {
                continue;
            }
            self.picked[at] = bit(digit);
            self.place(at + 1, used | bit(digit), after);
        }
    }
}

fn ways(masks: &[u16], total: i32, repeats: bool) -> Ways {
    let mut search = Search {
        masks,
        repeats,
        picked: vec![0; masks.len()],
        ways: Ways {
            allowed: vec![0; masks.len()],
            shared: FULL,
            sets: Vec::new(),
        },
    };
    search.place(0, 0, total);
    if search.ways.sets.is_empty() {
        search.ways.shared = 0;
    }
    // Lowest digits first: read from the other end, 1 is the largest bit.
    search
        .ways
        .sets
        .sort_unstable_by_key(|set| Reverse(set.reverse_bits()));
    search.ways
}

/// Every set of `count` different digits that makes `sum`, lowest digits
/// first, each with whether the digits on the board still leave room for it.
pub fn cage_sets(puzzle: &Puzzle, board: &[u8; CELLS], cell: usize) -> Vec<(u16, bool)> {
    let cage = puzzle.cage(cell);
    let all = ways(&vec![FULL; cage.cells.len()], i32::from(cage.sum), false);
    let open = ways(
        &cage
            .cells
            .iter()
            .map(|&cell| around(puzzle, board, cell))
            .collect::<Vec<_>>(),
        i32::from(cage.sum),
        false,
    );
    all.sets
        .into_iter()
        .map(|set| (set, open.sets.contains(&set)))
        .collect()
}

/// What a square could hold, looking only at the digits already written.
fn around(puzzle: &Puzzle, board: &[u8; CELLS], cell: usize) -> u16 {
    if board[cell] != 0 {
        return bit(board[cell]);
    }
    (0..CELLS)
        .filter(|&other| board[other] != 0 && puzzle.sees(cell, other))
        .fold(FULL, |mask, other| mask & !bit(board[other]))
}

/// The notes to start from: what each empty square could hold by the digits
/// round it and by the sums its cage can still make.
pub fn first_notes(puzzle: &Puzzle, board: &[u8; CELLS]) -> [u16; CELLS] {
    let mut notes = [0; CELLS];
    for cage in &puzzle.cages {
        let masks: Vec<u16> = cage
            .cells
            .iter()
            .map(|&cell| around(puzzle, board, cell))
            .collect();
        let found = ways(&masks, i32::from(cage.sum), false);
        for ((&cell, mask), allowed) in cage.cells.iter().zip(masks).zip(found.allowed) {
            if board[cell] == 0 {
                // A cage that a wrong digit has made impossible would lose
                // every note, which says nothing about where the mistake is.
                notes[cell] = if allowed == 0 { mask } else { allowed };
            }
        }
    }
    notes
}

/// Some rows, columns or boxes taken together, and what they add up to.
struct Group {
    first: usize,
    count: usize,
    /// From one house of the group to the next in the numbering of houses.
    apart: usize,
}

impl Group {
    fn houses(&self) -> impl Iterator<Item = usize> + '_ {
        (0..self.count).map(move |i| self.first + i * self.apart)
    }
    fn holds(&self, cell: usize) -> bool {
        self.houses().any(|which| in_house(cell, which))
    }
    fn total(&self) -> i32 {
        i32::try_from(self.count).unwrap_or(0) * 45
    }
    fn name(&self) -> String {
        if self.count == 1 {
            return house_name(self.first);
        }
        let last = self.first + (self.count - 1) * self.apart;
        let joint = if self.count == 2 { "and" } else { "to" };
        match self.first / 9 {
            0 => format!("rows {} {joint} {}", self.first + 1, last + 1),
            1 => format!("columns {} {joint} {}", self.first - 8, last - 8),
            _ => format!(
                "the {} and {} boxes",
                BOXES[self.first - 18],
                BOXES[last - 18]
            ),
        }
    }
    /// "Row 3 adds up to 45." or "Rows 2 and 3 add up to 90."
    fn adds_up(&self) -> String {
        let verb = if self.count == 1 { "adds" } else { "add" };
        format!("{} {verb} up to {}.", starting(&self.name()), self.total())
    }
}

fn single_houses() -> Vec<Group> {
    (0..HOUSES)
        .map(|first| Group {
            first,
            count: 1,
            apart: 1,
        })
        .collect()
}

fn wide_groups() -> Vec<Group> {
    let mut groups = Vec::new();
    for start in [0, 9] {
        for count in [2, 3] {
            groups.extend((0..=9 - count).map(|i| Group {
                first: start + i,
                count,
                apart: 1,
            }));
        }
    }
    let pair = |first, apart| Group {
        first,
        count: 2,
        apart,
    };
    groups.extend((0..9).filter(|b| b % 3 < 2).map(|b| pair(18 + b, 1)));
    groups.extend((0..6).map(|b| pair(18 + b, 3)));
    groups
}

/// What a group leaves over once whole cages are taken away.
struct Leftover {
    cells: Vec<usize>,
    sum: i32,
    because: Vec<usize>,
    text: String,
}

pub struct Solver<'a> {
    puzzle: &'a Puzzle,
    grid: [u8; CELLS],
    mask: [u16; CELLS],
    /// Which step took each digit out of each square, counting from one. Zero
    /// is the board as it was given, which needs no explaining.
    by: [[usize; 9]; CELLS],
    steps: Vec<(Step, Vec<usize>)>,
}

impl<'a> Solver<'a> {
    /// Starts from the digits on the board, which have to be right.
    pub fn new(puzzle: &'a Puzzle, board: &[u8; CELLS]) -> Self {
        Self {
            puzzle,
            grid: *board,
            mask: std::array::from_fn(|cell| around(puzzle, board, cell)),
            by: [[0; 9]; CELLS],
            steps: Vec::new(),
        }
    }

    fn open(&self, cells: &[usize]) -> Vec<usize> {
        cells
            .iter()
            .copied()
            .filter(|&cell| self.grid[cell] == 0)
            .collect()
    }

    fn masks(&self, cells: &[usize]) -> Vec<u16> {
        cells.iter().map(|&cell| self.mask[cell]).collect()
    }

    /// The part of `bits` each of these squares could still lose.
    fn losing(&self, cells: impl IntoIterator<Item = usize>, bits: u16) -> Vec<(usize, u16)> {
        cells
            .into_iter()
            .filter_map(|cell| {
                let lost = self.mask[cell] & bits;
                (lost != 0).then_some((cell, lost))
            })
            .collect()
    }

    /// Everything known about these squares, for a step that used all of it.
    fn everything(cells: &[usize]) -> Vec<(usize, u16)> {
        cells.iter().map(|&cell| (cell, FULL)).collect()
    }

    fn one_digit(&self) -> Option<Found> {
        let cell =
            (0..CELLS).find(|&cell| self.grid[cell] == 0 && self.mask[cell].is_power_of_two())?;
        let digit = digits_in(self.mask[cell]).next()?;
        Some(Found {
            because: (0..CELLS)
                .filter(|&other| self.grid[other] != 0 && self.puzzle.sees(cell, other))
                .collect(),
            does: Does::Place(cell, digit),
            needs: Self::everything(&[cell]),
            text: format!("{digit} is the only digit left for this square."),
        })
    }

    fn one_place(&self) -> Option<Found> {
        for which in 0..HOUSES {
            let cells = house(which);
            for digit in 1..=9 {
                let mut places = cells
                    .into_iter()
                    .filter(|&cell| self.mask[cell] & bit(digit) != 0);
                let (Some(only), None) = (places.next(), places.next()) else {
                    continue;
                };
                if self.grid[only] != 0 {
                    continue;
                }
                return Some(Found {
                    because: cells.to_vec(),
                    does: Does::Place(only, digit),
                    needs: cells
                        .into_iter()
                        .filter(|&cell| cell != only)
                        .map(|cell| (cell, bit(digit)))
                        .collect(),
                    text: format!("In {}, {digit} can only go here.", house_name(which)),
                });
            }
        }
        None
    }

    /// "This cage makes 17 in 3 squares", or what is left of it.
    fn cage_owes(&self, cage: usize) -> (String, i32) {
        let cage = &self.puzzle.cages[cage];
        let filled: i32 = cage.cells.iter().map(|&c| i32::from(self.grid[c])).sum();
        let left = i32::from(cage.sum) - filled;
        let open = self.open(&cage.cells).len();
        let text = match (filled, open) {
            (0, _) => format!("This cage makes {left} in {open} squares"),
            (_, 1) => format!("This cage still needs {left} in its last square"),
            _ => format!("This cage still needs {left} in {open} squares"),
        };
        (text, left)
    }

    fn cage_sum(&self) -> Option<Found> {
        for (index, cage) in self.puzzle.cages.iter().enumerate() {
            let cells = self.open(&cage.cells);
            if cells.is_empty() {
                continue;
            }
            let (lead, left) = self.cage_owes(index);
            let found = ways(&self.masks(&cells), left, false);
            let struck: Vec<_> = cells
                .iter()
                .zip(&found.allowed)
                .flat_map(|(&cell, allowed)| self.losing([cell], FULL & !allowed))
                .collect();
            if struck.is_empty() || found.sets.is_empty() {
                continue;
            }
            let sets: Vec<String> = found
                .sets
                .iter()
                .map(|&set| {
                    // With plus signs, because "15 or 24" reads as two numbers.
                    let digits = digits_in(set).map(|digit| digit.to_string());
                    digits.collect::<Vec<_>>().join("+")
                })
                .collect();
            let text = match sets.as_slice() {
                [_] if cells.len() == 1 => format!("{lead}."),
                [_] => format!("{lead}, which takes {}.", digit_list(found.sets[0], "and")),
                [_, _] | [_, _, _] | [_, _, _, _] => format!(
                    "{lead}: {}. The digits crossed out do not fit.",
                    listed(&sets, "or")
                ),
                _ => format!("{lead}. No way to do that uses the digits crossed out."),
            };
            return Some(Found {
                because: cage.cells.clone(),
                needs: Self::everything(&cells),
                does: Does::Strike(struck),
                text,
            });
        }
        None
    }

    /// The squares a group's cages leave over, first the ones inside it and
    /// then the ones its cages reach outside it.
    fn leftovers(&self, group: &Group) -> [Leftover; 2] {
        let mut within = 0;
        let mut touching = 0;
        let mut innies = Vec::new();
        let mut outies = Vec::new();
        let mut inside: Vec<usize> = Vec::new();
        let mut reached: Vec<usize> = Vec::new();
        for cage in &self.puzzle.cages {
            let (here, outside): (Vec<usize>, Vec<usize>) =
                cage.cells.iter().partition(|&&cell| group.holds(cell));
            if here.is_empty() {
                continue;
            }
            touching += i32::from(cage.sum);
            reached.extend(&cage.cells);
            inside.extend(&here);
            if outside.is_empty() {
                within += i32::from(cage.sum);
            } else {
                innies.extend(here);
                outies.extend(outside);
            }
        }
        let filled =
            |cells: &[usize]| -> i32 { cells.iter().map(|&cell| i32::from(self.grid[cell])).sum() };
        let it = if group.count == 1 { "it" } else { "them" };
        let taken = match filled(&outies) {
            0 => String::new(),
            sum => format!(", and digits outside {it} take {sum}"),
        };
        let own = group.total() - within - filled(&innies);
        let far = touching - group.total() - filled(&outies);
        [
            Leftover {
                cells: self.open(&innies),
                sum: own,
                because: inside,
                text: format!(
                    "{} The rest of {it} makes {}.",
                    group.adds_up(),
                    group.total() - own
                ),
            },
            Leftover {
                cells: self.open(&outies),
                sum: far,
                because: reached,
                text: format!(
                    "{} The cages that touch {it} make {touching}{taken}.",
                    group.adds_up()
                ),
            },
        ]
    }

    /// The rule of 45 with one square left over.
    fn one_over(&self, groups: &[Group]) -> Option<Found> {
        for group in groups {
            for left in self.leftovers(group) {
                let [cell] = left.cells.as_slice() else {
                    continue;
                };
                let digit = u8::try_from(left.sum)
                    .ok()
                    .filter(|digit| (1..=9).contains(digit))?;
                return Some(Found {
                    because: left.because,
                    does: Does::Place(*cell, digit),
                    needs: Vec::new(),
                    text: format!("{} That leaves {digit} for this square.", left.text),
                });
            }
        }
        None
    }

    /// The same with two or three left over, which make a cage of their own.
    fn some_over(&self, groups: &[Group]) -> Option<Found> {
        for group in groups {
            for left in self.leftovers(group) {
                if !(2..=3).contains(&left.cells.len()) {
                    continue;
                }
                let apart = left
                    .cells
                    .iter()
                    .all(|&a| left.cells.iter().all(|&b| a == b || self.puzzle.sees(a, b)));
                let found = ways(&self.masks(&left.cells), left.sum, !apart);
                let struck: Vec<_> = left
                    .cells
                    .iter()
                    .zip(&found.allowed)
                    .flat_map(|(&cell, allowed)| self.losing([cell], FULL & !allowed))
                    .collect();
                if struck.is_empty() || found.sets.is_empty() {
                    continue;
                }
                let count = if left.cells.len() == 2 {
                    "two"
                } else {
                    "three"
                };
                return Some(Found {
                    needs: Self::everything(&left.cells),
                    because: left.because,
                    does: Does::Strike(struck),
                    text: format!(
                        "{} So the {count} squares left over make {}, which rules out the digits crossed out.",
                        left.text, left.sum
                    ),
                });
            }
        }
        None
    }

    fn cage_digit(&self) -> Option<Found> {
        for (index, cage) in self.puzzle.cages.iter().enumerate() {
            let cells = self.open(&cage.cells);
            if cells.is_empty() {
                continue;
            }
            let (_, left) = self.cage_owes(index);
            let found = ways(&self.masks(&cells), left, false);
            for digit in digits_in(found.shared) {
                let places: Vec<usize> = cells
                    .iter()
                    .copied()
                    .filter(|&cell| self.mask[cell] & bit(digit) != 0)
                    .collect();
                let Some(&first) = places.first() else {
                    continue;
                };
                for which in houses_of(first) {
                    if !places.iter().all(|&cell| in_house(cell, which)) {
                        continue;
                    }
                    let others = house(which)
                        .into_iter()
                        .filter(|cell| !cage.cells.contains(cell));
                    let struck = self.losing(others, bit(digit));
                    if struck.is_empty() {
                        continue;
                    }
                    let name = house_name(which);
                    return Some(Found {
                        because: cage.cells.clone(),
                        needs: Self::everything(&cells),
                        does: Does::Strike(struck),
                        text: format!(
                            "Every way to make {} in this cage uses {digit}, always in {name}. \
                             No other square of {name} can be {digit}.",
                            cage.sum
                        ),
                    });
                }
            }
        }
        None
    }

    fn one_line(&self) -> Option<Found> {
        for which in 0..HOUSES {
            let cells = house(which);
            for digit in 1..=9 {
                let places: Vec<usize> = cells
                    .into_iter()
                    .filter(|&cell| self.mask[cell] & bit(digit) != 0)
                    .collect();
                if !(2..=3).contains(&places.len()) {
                    continue;
                }
                for other in houses_of(places[0]) {
                    if other == which || !places.iter().all(|&cell| in_house(cell, other)) {
                        continue;
                    }
                    let outside = house(other)
                        .into_iter()
                        .filter(|&cell| !in_house(cell, which));
                    let struck = self.losing(outside, bit(digit));
                    if struck.is_empty() {
                        continue;
                    }
                    let (name, line) = (house_name(which), house_name(other));
                    return Some(Found {
                        because: cells.to_vec(),
                        needs: cells
                            .into_iter()
                            .filter(|cell| !places.contains(cell))
                            .map(|cell| (cell, bit(digit)))
                            .collect(),
                        does: Does::Strike(struck),
                        text: format!(
                            "In {name}, {digit} can only go in {line}. \
                             No other square of {line} can be {digit}."
                        ),
                    });
                }
            }
        }
        None
    }

    /// `size` squares that hold only `size` digits between them, or `size`
    /// digits that fit only `size` squares.
    fn together(&self, size: usize) -> Option<Found> {
        let count = if size == 2 { "two" } else { "three" };
        for which in 0..HOUSES {
            let open = self.open(&house(which));
            if open.len() <= size {
                continue;
            }
            let name = house_name(which);
            for chosen in choices(open.len(), size) {
                let cells: Vec<usize> = chosen.iter().map(|&i| open[i]).collect();
                let bits = cells.iter().fold(0, |bits, &cell| bits | self.mask[cell]);
                if usize::try_from(bits.count_ones()).ok() != Some(size) {
                    continue;
                }
                let others = open.iter().copied().filter(|cell| !cells.contains(cell));
                let struck = self.losing(others, bits);
                if struck.is_empty() {
                    continue;
                }
                return Some(Found {
                    needs: Self::everything(&cells),
                    does: Does::Strike(struck),
                    text: format!(
                        "These {count} squares hold {} between them. \
                         No other square of {name} can be {}.",
                        digit_list(bits, "and"),
                        digit_list(bits, "or")
                    ),
                    because: cells,
                });
            }
            let left: Vec<u8> = (1..=9)
                .filter(|&digit| open.iter().any(|&cell| self.mask[cell] & bit(digit) != 0))
                .collect();
            for chosen in choices(left.len(), size) {
                let bits = chosen.iter().fold(0, |bits, &i| bits | bit(left[i]));
                let cells: Vec<usize> = open
                    .iter()
                    .copied()
                    .filter(|&cell| self.mask[cell] & bits != 0)
                    .collect();
                if cells.len() != size {
                    continue;
                }
                let struck = self.losing(cells.iter().copied(), FULL & !bits);
                if struck.is_empty() {
                    continue;
                }
                return Some(Found {
                    needs: open
                        .iter()
                        .filter(|cell| !cells.contains(cell))
                        .map(|&cell| (cell, bits))
                        .collect(),
                    because: cells,
                    does: Does::Strike(struck),
                    text: format!(
                        "In {name}, {} can only go in these {count} squares, \
                         so nothing else can.",
                        digit_list(bits, "and")
                    ),
                });
            }
        }
        None
    }

    fn two_lines(&self) -> Option<Found> {
        for (rows, first, second) in [(true, 0, 9), (false, 9, 0)] {
            for digit in 1..=9 {
                let places: Vec<Vec<usize>> = (0..9)
                    .map(|line| {
                        let cells = house(first + line);
                        (0..9)
                            .filter(|&i| self.mask[cells[i]] & bit(digit) != 0)
                            .collect()
                    })
                    .collect();
                for pair in choices(9, 2) {
                    let [a, b] = [pair[0], pair[1]];
                    if places[a].len() != 2 || places[a] != places[b] {
                        continue;
                    }
                    let lines = [house(first + a), house(first + b)];
                    let crossing = places[a].iter().flat_map(|&i| house(second + i));
                    let others = crossing.filter(|cell| !lines.iter().any(|l| l.contains(cell)));
                    let struck = self.losing(others, bit(digit));
                    if struck.is_empty() {
                        continue;
                    }
                    let (held, crossed) = if rows {
                        ("rows", "columns")
                    } else {
                        ("columns", "rows")
                    };
                    let corners: Vec<usize> = lines
                        .iter()
                        .flat_map(|line| places[a].iter().map(|&i| line[i]))
                        .collect();
                    return Some(Found {
                        needs: lines
                            .iter()
                            .flatten()
                            .filter(|cell| !corners.contains(cell))
                            .map(|&cell| (cell, bit(digit)))
                            .collect(),
                        because: corners,
                        does: Does::Strike(struck),
                        text: format!(
                            "In {held} {} and {}, {digit} can only go in {crossed} {} and {}. \
                             No other square of those {crossed} can be {digit}.",
                            a + 1,
                            b + 1,
                            places[a][0] + 1,
                            places[a][1] + 1
                        ),
                    });
                }
            }
        }
        None
    }

    /// The easiest step there is.
    fn find(&self) -> Option<(Level, Found)> {
        let easy = || {
            self.one_digit()
                .or_else(|| self.one_place())
                .or_else(|| self.cage_sum())
                .or_else(|| self.one_over(&single_houses()))
        };
        let medium = || {
            self.cage_digit()
                .or_else(|| self.one_line())
                .or_else(|| self.together(2))
                .or_else(|| self.one_over(&wide_groups()))
        };
        let hard = || {
            self.some_over(&single_houses())
                .or_else(|| self.together(3))
                .or_else(|| self.two_lines())
                .or_else(|| self.some_over(&wide_groups()))
        };
        easy()
            .map(|found| (Level::Easy, found))
            .or_else(|| medium().map(|found| (Level::Medium, found)))
            .or_else(|| hard().map(|found| (Level::Hard, found)))
    }

    fn strike(&mut self, cell: usize, bits: u16) {
        for digit in digits_in(self.mask[cell] & bits) {
            self.by[cell][usize::from(digit - 1)] = self.steps.len();
        }
        self.mask[cell] &= !bits;
    }

    /// Takes a step, noting which earlier ones it leaned on.
    fn take(&mut self, found: Found) -> Option<(usize, u8)> {
        let mut leans: Vec<usize> = found
            .needs
            .iter()
            .flat_map(|&(cell, bits)| {
                let by = &self.by[cell];
                digits_in(bits & !self.mask[cell]).map(move |digit| by[usize::from(digit - 1)])
            })
            .filter(|&step| step != 0)
            .collect();
        leans.sort_unstable();
        leans.dedup();
        let (struck, answer) = match found.does {
            Does::Place(cell, digit) => {
                let other = self.mask[cell] & !bit(digit);
                (vec![(cell, other)], Some((cell, digit)))
            }
            Does::Strike(struck) => (struck, None),
        };
        let target: Vec<usize> = struck.iter().map(|&(cell, _)| cell).collect();
        let mut seen: Vec<usize> = found.because.iter().chain(&target).copied().collect();
        seen.sort_unstable();
        seen.dedup();
        let step = Step {
            notes: self
                .open(&seen)
                .into_iter()
                .map(|cell| (cell, self.mask[cell]))
                .collect(),
            because: found.because,
            target,
            struck: struck.clone(),
            answer,
            text: found.text,
        };
        self.steps.push((step, leans));
        for (cell, bits) in struck {
            self.strike(cell, bits);
        }
        if let Some((cell, digit)) = answer {
            self.grid[cell] = digit;
            for other in 0..CELLS {
                if self.puzzle.sees(cell, other) {
                    self.strike(other, bit(digit));
                }
            }
        }
        answer
    }

    /// The steps that lead to the next digit, and only those. Steps found on
    /// the way that turned out not to matter are left out, so the reader is
    /// not walked through a cage at the other end of the board first.
    pub fn next_digit(mut self) -> Option<Vec<Step>> {
        loop {
            let (_, found) = self.find()?;
            if self.take(found).is_some() {
                break;
            }
        }
        let mut wanted = vec![false; self.steps.len()];
        *wanted.last_mut()? = true;
        for index in (0..self.steps.len()).rev() {
            if wanted[index] {
                for &lean in &self.steps[index].1 {
                    wanted[lean - 1] = true;
                }
            }
        }
        Some(
            self.steps
                .into_iter()
                .zip(wanted)
                .filter_map(|((step, _), wanted)| wanted.then_some(step))
                .collect(),
        )
    }

    /// Works the whole puzzle, for the tests: the hardest step it took and
    /// the grid it reached, or `None` where the steps ran out.
    #[cfg(test)]
    pub fn finish(mut self) -> Option<(Level, [u8; CELLS])> {
        let mut hardest = Level::Easy;
        while self.grid.contains(&0) {
            let (level, found) = self.find()?;
            hardest = hardest.max(level);
            self.take(found);
            if self.mask.contains(&0) {
                return None;
            }
        }
        Some((hardest, self.grid))
    }
}

/// Every way to choose `size` of `count` things, by their places.
fn choices(count: usize, size: usize) -> Vec<Vec<usize>> {
    let mut out = Vec::new();
    let mut picked: Vec<usize> = (0..size).collect();
    if size > count {
        return out;
    }
    loop {
        out.push(picked.clone());
        let Some(at) = (0..size).rev().find(|&i| picked[i] < count - size + i) else {
            return out;
        };
        picked[at] += 1;
        for i in at + 1..size {
            picked[i] = picked[i - 1] + 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::killer::game::pack;

    #[test]
    fn a_cage_of_three_in_two_squares_is_one_and_two() {
        let found = ways(&[FULL, FULL], 3, false);
        assert_eq!(found.allowed, [0b11, 0b11]);
        assert_eq!(found.shared, 0b11);
        assert_eq!(found.sets, [0b11]);
        assert_eq!(ways(&[FULL, FULL], 18, false).sets.len(), 0);
        assert_eq!(ways(&[FULL, FULL], 18, true).allowed, [bit(9), bit(9)]);
    }

    #[test]
    fn sets_are_listed_with_the_lowest_digits_first() {
        let sets: Vec<String> = ways(&[FULL; 3], 10, false)
            .sets
            .iter()
            .map(|&set| digit_list(set, "and"))
            .collect();
        assert_eq!(
            sets,
            ["1, 2 and 7", "1, 3 and 6", "1, 4 and 5", "2, 3 and 5"]
        );
    }

    #[test]
    fn choices_are_every_way_to_pick_and_none_twice() {
        assert_eq!(choices(3, 2), [[0, 1], [0, 2], [1, 2]]);
        assert_eq!(choices(9, 3).len(), 84);
        assert_eq!(choices(2, 3).len(), 0);
    }

    #[test]
    fn houses_and_squares_agree_about_each_other() {
        for which in 0..HOUSES {
            let cells = house(which);
            assert!(cells.iter().all(|&cell| in_house(cell, which)), "{which}");
            let inside = (0..CELLS).filter(|&cell| in_house(cell, which)).count();
            assert_eq!(inside, 9, "{which}");
        }
        assert_eq!(house_name(0), "row 1");
        assert_eq!(house_name(17), "column 9");
        assert_eq!(house_name(22), "the centre box");
    }

    #[test]
    fn every_puzzle_is_solved_by_named_steps_and_graded_by_the_hardest_one() {
        for (line, puzzle) in pack().iter().enumerate() {
            let line = line + 1;
            let (level, grid) = Solver::new(puzzle, &[0; CELLS])
                .finish()
                .unwrap_or_else(|| panic!("line {line}: the steps run out"));
            assert_eq!(grid, puzzle.solution, "line {line}");
            assert_eq!(level, puzzle.level, "line {line}");
        }
    }

    #[test]
    fn the_steps_shown_lead_to_a_right_digit_and_leave_out_the_ones_that_do_not_matter() {
        for puzzle in pack().iter().step_by(29) {
            let mut board = [0; CELLS];
            while board.contains(&0) {
                let steps = Solver::new(puzzle, &board).next_digit().expect("a step");
                let (last, before) = steps.split_last().expect("at least one");
                assert!(before.iter().all(|step| step.answer.is_none()));
                for step in &steps {
                    assert!(!step.text.is_empty() && !step.target.is_empty());
                    for &(cell, bits) in &step.struck {
                        assert_eq!(bits & bit(puzzle.solution[cell]), 0, "{}", step.text);
                    }
                }
                let (cell, digit) = last.answer.expect("the last step settles a digit");
                assert_eq!(digit, puzzle.solution[cell], "{}", last.text);
                assert_eq!(board[cell], 0);
                board[cell] = digit;
            }
        }
    }

    #[test]
    fn first_notes_always_include_the_answer() {
        for puzzle in &pack() {
            let notes = first_notes(puzzle, &[0; CELLS]);
            for (note, &digit) in notes.iter().zip(&puzzle.solution) {
                assert_ne!(note & bit(digit), 0);
            }
        }
    }

    #[test]
    fn cage_sets_say_which_ways_the_digits_round_a_cage_have_ruled_out() {
        let puzzles = pack();
        let puzzle = &puzzles[0];
        let cell = puzzle.cages[0].cells[0];
        let fresh = cage_sets(puzzle, &[0; CELLS], cell);
        assert!(fresh.iter().all(|&(_, open)| open));
        let mut board = [0; CELLS];
        board[cell] = puzzle.solution[cell];
        let later = cage_sets(puzzle, &board, cell);
        assert_eq!(fresh.len(), later.len());
        for (set, open) in later {
            assert!(!open || set & bit(puzzle.solution[cell]) != 0);
        }
    }
}
