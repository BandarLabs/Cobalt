//! The steps a person takes, one at a time and each with its reason.
//!
//! This is what grades the puzzles and what stands behind Show a step. It is
//! the same list, in the same order, as `tools/generate.py`, and a test here
//! solves all the bundled puzzles with it, so a step the app can explain is
//! always enough to go on with and no puzzle ever needs a guess.
use crate::game::{cells_of, count, one, Level, Puzzle, Squares};

/// One line of reasoning, ready to be shown on the board.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Step {
    /// The rows, columns or regions the reason rests on.
    pub because: Squares,
    /// The squares it settles: all stars, or all empty.
    pub target: Squares,
    pub star: bool,
    /// Squares already out of the running, whether or not they are dotted.
    pub out: Squares,
    pub text: String,
}

/// Every square that touches a star, or that is in a row, column or region
/// with all its stars.
pub fn ruled_out(puzzle: &Puzzle, stars: Squares) -> Squares {
    let near = cells_of(stars).fold(0, |set, cell| set | puzzle.near(cell));
    puzzle
        .units()
        .into_iter()
        .filter(|&unit| count(unit & stars) >= puzzle.stars)
        .fold(near, |set, unit| set | unit)
}

fn all(count: usize) -> Squares {
    (1_u128 << count) - 1
}

fn plural(count: usize, one: &str) -> String {
    if count == 1 {
        format!("1 {one}")
    } else {
        format!("{count} {one}s")
    }
}

fn starting(text: &str) -> String {
    let mut letters = text.chars();
    letters.next().map_or_else(String::new, |first| {
        first.to_uppercase().collect::<String>() + letters.as_str()
    })
}

fn framed(squares: Squares) -> &'static str {
    if count(squares) == 1 {
        "framed square"
    } else {
        "framed squares"
    }
}

struct Solver<'a> {
    puzzle: &'a Puzzle,
    units: Vec<Squares>,
    near: Vec<Squares>,
    stars: Squares,
    open: Squares,
}

impl<'a> Solver<'a> {
    fn new(puzzle: &'a Puzzle, stars: Squares, dots: Squares) -> Self {
        Self {
            puzzle,
            units: puzzle.units(),
            near: (0..puzzle.squares())
                .map(|cell| puzzle.near(cell))
                .collect(),
            stars,
            open: all(puzzle.squares()) & !stars & !dots,
        }
    }

    /// How many stars a row, column or region still has to get.
    fn need(&self, unit: usize) -> usize {
        self.puzzle
            .stars
            .saturating_sub(count(self.units[unit] & self.stars))
    }

    /// The units that still need stars, each with how many.
    fn wanting(&self) -> impl Iterator<Item = (usize, usize)> + '_ {
        (0..self.units.len())
            .map(move |unit| (unit, self.need(unit)))
            .filter(|&(_, need)| need > 0)
    }

    fn name(&self, unit: usize) -> String {
        let side = self.puzzle.side;
        match unit / side {
            0 => format!("row {}", unit + 1),
            1 => format!("column {}", unit - side + 1),
            _ => "the shaded region".into(),
        }
    }

    fn step(&self, because: Squares, target: Squares, star: bool, text: String) -> Step {
        Step {
            because,
            target,
            star,
            out: all(self.puzzle.squares()) & !self.open & !self.stars,
            text,
        }
    }

    #[cfg(test)]
    fn take(&mut self, step: &Step) {
        self.open &= !step.target;
        if step.star {
            self.stars |= step.target;
        }
    }

    /// Takes out the squares nobody needs telling about.
    fn settle(&mut self) {
        self.open &= !ruled_out(self.puzzle, self.stars);
    }

    /// Every set of squares the stars still owed to a unit could take.
    ///
    /// With `lines`, two stars may not share another row, column or region
    /// that only has room for one more.
    fn ways(&self, unit: usize, lines: bool) -> Vec<Squares> {
        let cells: Vec<usize> = cells_of(self.units[unit] & self.open).collect();
        if self.need(unit) == 1 {
            return cells.into_iter().map(one).collect();
        }
        let mut out = Vec::new();
        for (index, &first) in cells.iter().enumerate() {
            for &second in &cells[index + 1..] {
                if self.near[first] & one(second) != 0 {
                    continue;
                }
                let theirs = self.puzzle.through(second);
                let crowded = |other: &usize| {
                    *other != unit && theirs.contains(other) && self.need(*other) < 2
                };
                if lines && self.puzzle.through(first).iter().any(crowded) {
                    continue;
                }
                out.push(one(first) | one(second));
            }
        }
        out
    }

    /// Squares in every way are stars, and squares in none are empty.
    fn places(&self, lines: bool) -> Option<Step> {
        for (unit, need) in self.wanting() {
            let ways = self.ways(unit, lines);
            // No way at all means a mistake upstream, and saying that every
            // square is in all of no ways would only add to it.
            if ways.is_empty() {
                continue;
            }
            let every = ways.iter().fold(Squares::MAX, |set, way| set & way);
            let some = ways.iter().fold(0, |set, way| set | way);
            let mask = self.units[unit];
            let name = self.name(unit);
            let counting = if lines {
                " That counts rows, columns and regions with room for only 1 more star."
            } else {
                ""
            };
            if every != 0 {
                let text = if need == 1 {
                    let which = if self.puzzle.stars == 1 {
                        "star"
                    } else {
                        "second star"
                    };
                    format!("{} has one square left for its {which}.", starting(&name))
                } else if ways.len() == 1 {
                    format!(
                        "There is only one way to fit 2 stars in {name} without touching.{counting}"
                    )
                } else {
                    format!(
                        "Every way to fit 2 stars in {name} uses the {}.{counting}",
                        framed(every)
                    )
                };
                return Some(self.step(mask, every, true, text));
            }
            let empty = mask & self.open & !some;
            if empty != 0 {
                let text = format!(
                    "{} needs 2 stars, and a star in {} {} would leave no place for the other.{counting}",
                    starting(&name),
                    if count(empty) == 1 { "the" } else { "one of the" },
                    framed(empty)
                );
                return Some(self.step(mask, empty, false, text));
            }
        }
        None
    }

    /// A square is empty when a star on it leaves another unit no way.
    fn no_room(&self, lines: bool) -> Option<Step> {
        for (unit, need) in self.wanting() {
            let mask = self.units[unit];
            let ways = self.ways(unit, lines);
            if ways.is_empty() {
                continue;
            }
            for cell in cells_of(self.open & !mask) {
                let mut killed = self.near[cell];
                if lines {
                    for other in self.puzzle.through(cell) {
                        if self.need(other) == 1 {
                            killed |= self.units[other];
                        }
                    }
                }
                if !ways.iter().all(|way| way & killed != 0) {
                    continue;
                }
                let name = self.name(unit);
                let text = match (lines, need) {
                    (false, 1) => format!(
                        "A star in the framed square would touch every square left in {name}."
                    ),
                    (false, _) => format!(
                        "A star in the framed square would touch too much of {name} for 2 stars to fit."
                    ),
                    (true, _) => format!(
                        "With a star in the framed square, {name} could not get its {}. The squares left there touch the framed one, or share a row, column or region that it fills.",
                        plural(need, "star")
                    ),
                };
                return Some(self.step(mask, one(cell), false, text));
            }
        }
        None
    }

    /// Some lines and the regions that fall inside them owe the same stars.
    fn shared(&self, together: usize) -> Option<Step> {
        let side = self.puzzle.side;
        for (first, line) in [(0, "row"), (side, "column")] {
            for lines in strips(side, together) {
                let strip = lines.iter().fold(0, |set, &i| set | self.units[first + i]);
                let owed: usize = lines.iter().map(|&i| self.need(first + i)).sum();
                if owed == 0 {
                    continue;
                }
                let regions: Vec<(usize, usize)> = self
                    .wanting()
                    .filter(|&(unit, _)| {
                        unit >= side * 2 && self.units[unit] & self.open & strip != 0
                    })
                    .collect();
                let inside: Vec<(usize, usize)> = regions
                    .iter()
                    .copied()
                    .filter(|&(unit, _)| self.units[unit] & self.open & !strip == 0)
                    .collect();
                let stars =
                    |set: &[(usize, usize)]| set.iter().map(|(_, need)| need).sum::<usize>();
                let cover = |set: &[(usize, usize)]| {
                    set.iter()
                        .fold(0, |mask, &(unit, _)| mask | self.units[unit])
                };
                let name = strip_name(line, &lines);
                let (has, them) = if together == 1 {
                    ("has", "it")
                } else {
                    ("have", "them")
                };
                let inside_stars: usize = stars(&inside);
                let within = cover(&inside);
                let empty = strip & self.open & !within;
                if inside_stars == owed && empty != 0 {
                    let (these, need) = if inside.len() == 1 {
                        ("The squares left in the shaded region are", "It needs")
                    } else {
                        ("The squares left in the shaded regions are", "They need")
                    };
                    let text = format!(
                        "{these} all in {name}. {need} {}, which is all {name} {has} left, so the {} cannot hold one.",
                        plural(owed, "star"),
                        framed(empty)
                    );
                    return Some(self.step(within, empty, false, text));
                }
                let crossing: usize = stars(&regions);
                let reached = cover(&regions);
                let empty = reached & self.open & !strip;
                if crossing == owed && empty != 0 {
                    let (only, theirs) = if regions.len() == 1 {
                        ("only the shaded region reaches", "its")
                    } else {
                        ("only the shaded regions reach", "their")
                    };
                    let verb = if together == 1 { "needs" } else { "need" };
                    let text = format!(
                        "{} {verb} {}, and {only} {them}. That takes all {theirs} stars, so the {} cannot hold one.",
                        starting(&name),
                        plural(owed, "star"),
                        framed(empty)
                    );
                    return Some(self.step(reached, empty, false, text));
                }
            }
        }
        None
    }

    /// The easiest step there is, once the ruled out squares are gone.
    fn find(&self) -> Option<(Level, Step)> {
        let easy = || {
            self.places(false)
                .or_else(|| self.shared(1))
                .or_else(|| self.no_room(false))
        };
        let medium = || {
            self.places(true)
                .or_else(|| self.no_room(true))
                .or_else(|| self.shared(2))
        };
        let hard = || {
            self.shared(3).or_else(|| {
                // On seven squares or fewer, four lines are most of the board
                // and the same thing is seen in the three that are left.
                (self.puzzle.side > 7).then(|| self.shared(4)).flatten()
            })
        };
        easy()
            .map(|step| (Level::Easy, step))
            .or_else(|| medium().map(|step| (Level::Medium, step)))
            .or_else(|| hard().map(|step| (Level::Hard, step)))
    }
}

/// The lines to look at together: any one or any two, but three or four only
/// side by side, because that is as much as a person can take in.
fn strips(side: usize, together: usize) -> Vec<Vec<usize>> {
    if together == 2 {
        return (0..side)
            .flat_map(|a| (a + 1..side).map(move |b| vec![a, b]))
            .collect();
    }
    (0..=side - together)
        .map(|start| (start..start + together).collect())
        .collect()
}

/// "row 3", "rows 3 and 5" or "rows 3 to 5".
fn strip_name(line: &str, lines: &[usize]) -> String {
    match lines {
        [] => String::new(),
        [only] => format!("{line} {}", only + 1),
        [first, second] => format!("{line}s {} and {}", first + 1, second + 1),
        [first, .., last] => format!("{line}s {} to {}", first + 1, last + 1),
    }
}

/// The next step from the marks on the board, which have to be right.
pub fn next_step(puzzle: &Puzzle, stars: Squares, dots: Squares) -> Option<Step> {
    let mut solver = Solver::new(puzzle, stars, dots);
    solver.settle();
    solver.find().map(|(_, step)| step)
}

/// Works the whole puzzle, for the tests: the hardest step it took and the
/// stars it placed, or `None` where the steps ran out.
#[cfg(test)]
pub fn finish(puzzle: &Puzzle) -> Option<(Level, Squares)> {
    let mut solver = Solver::new(puzzle, 0, 0);
    let mut hardest = Level::Easy;
    while count(solver.stars) < puzzle.total() {
        solver.settle();
        let (level, step) = solver.find()?;
        hardest = hardest.max(level);
        solver.take(&step);
    }
    Some((hardest, solver.stars))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::pack;

    #[test]
    fn every_puzzle_is_solved_by_named_steps_and_graded_by_the_hardest_one() {
        for (line, puzzle) in pack().iter().enumerate() {
            let line = line + 1;
            let (level, stars) =
                finish(puzzle).unwrap_or_else(|| panic!("line {line}: the steps run out"));
            assert_eq!(stars, puzzle.solution, "line {line}");
            assert_eq!(level, puzzle.level, "line {line}");
        }
    }

    #[test]
    fn every_step_shown_is_right_and_moves_the_board_on() {
        for puzzle in pack().iter().step_by(5) {
            let (mut stars, mut dots) = (0, 0);
            while stars != puzzle.solution {
                let step = next_step(puzzle, stars, dots).expect("a step");
                assert_ne!(step.target, 0, "{}", step.text);
                assert_eq!(step.target & (stars | dots), 0, "{}", step.text);
                assert_eq!(step.out & puzzle.solution, 0, "{}", step.text);
                if step.star {
                    assert_eq!(step.target & !puzzle.solution, 0, "{}", step.text);
                    stars |= step.target;
                } else {
                    assert_eq!(step.target & puzzle.solution, 0, "{}", step.text);
                    dots |= step.target;
                }
            }
        }
    }

    #[test]
    fn a_star_rules_out_the_squares_round_it_and_its_full_lines() {
        let puzzle = &pack()[0];
        let star = cells_of(puzzle.solution).next().unwrap();
        let out = ruled_out(puzzle, one(star));
        assert_eq!(out & puzzle.near(star), puzzle.near(star));
        assert_eq!(out & puzzle.solution & !one(star), 0);
        assert_eq!(ruled_out(puzzle, 0), 0);
        let double = pack().into_iter().find(|puzzle| puzzle.stars == 2).unwrap();
        let star = cells_of(double.solution).next().unwrap();
        assert_eq!(ruled_out(&double, one(star)), double.near(star));
    }

    #[test]
    fn lines_are_named_as_a_person_would_say_them() {
        assert_eq!(strip_name("row", &[2]), "row 3");
        assert_eq!(strip_name("column", &[2, 4]), "columns 3 and 5");
        assert_eq!(strip_name("row", &[2, 3, 4]), "rows 3 to 5");
        assert_eq!(strips(6, 2).len(), 15);
        assert_eq!(strips(6, 3).len(), 4);
        assert_eq!(strips(6, 1).len(), 6);
    }
}
