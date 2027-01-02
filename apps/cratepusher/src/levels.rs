//! The bundled levels, each with a solution in the fewest pushes there are.

const PACK: &str = include_str!("../assets/levels.txt");

/// The largest level the pack may hold. Wider, and a square on a six inch
/// panel would be smaller than a fingertip.
#[cfg(test)]
pub const WIDEST: usize = 11;
#[cfg(test)]
pub const TALLEST: usize = 11;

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

    pub const fn key(self) -> &'static str {
        match self {
            Self::Easy => "easy",
            Self::Medium => "medium",
            Self::Hard => "hard",
            Self::Expert => "expert",
        }
    }

    /// The grade of a level that takes this many pushes at the fewest. The
    /// steps are placed so that the grades are near enough the same size.
    pub const fn of(fewest: usize) -> Self {
        if fewest <= EASY_TO {
            Self::Easy
        } else if fewest <= MEDIUM_TO {
            Self::Medium
        } else if fewest <= HARD_TO {
            Self::Hard
        } else {
            Self::Expert
        }
    }
}

pub const EASY_TO: usize = 12;
pub const MEDIUM_TO: usize = 20;
pub const HARD_TO: usize = 35;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    Left,
    Right,
    Up,
    Down,
}

impl Way {
    pub const ALL: [Self; 4] = [Self::Left, Self::Right, Self::Up, Self::Down];

    pub const fn letter(self, pushing: bool) -> char {
        match (self, pushing) {
            (Self::Left, false) => 'l',
            (Self::Left, true) => 'L',
            (Self::Right, false) => 'r',
            (Self::Right, true) => 'R',
            (Self::Up, false) => 'u',
            (Self::Up, true) => 'U',
            (Self::Down, false) => 'd',
            (Self::Down, true) => 'D',
        }
    }

    pub fn read(letter: char) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|way| way.letter(false) == letter.to_ascii_lowercase())
    }

    pub const fn back(self) -> Self {
        match self {
            Self::Left => Self::Right,
            Self::Right => Self::Left,
            Self::Up => Self::Down,
            Self::Down => Self::Up,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Level {
    /// The author's set and number, such as `2-37`. Saved games and results
    /// use it, so levels can be added or moved without losing either.
    pub key: &'static str,
    pub grade: Grade,
    /// Counted from one within the grade.
    pub number: usize,
    pub width: usize,
    pub height: usize,
    pub walls: Vec<bool>,
    pub marks: Vec<bool>,
    /// The squares the keeper could ever stand on.
    pub floor: Vec<bool>,
    /// The squares from which a crate alone could still reach some mark.
    pub live: Vec<bool>,
    pub crates: Vec<bool>,
    pub keeper: usize,
    /// The fewest pushes there are, proved by the search that chose it.
    pub fewest: usize,
    /// A solution in that many pushes: small letters walk, capitals push.
    pub solution: &'static str,
}

impl Level {
    /// Reads one level. `None` unless it is closed in by walls, with one
    /// keeper and a mark for every crate.
    pub fn parse(head: &'static str, rows: &[&str]) -> Option<Self> {
        let mut fields = head.split('|');
        let (key, fewest, solution) = (fields.next()?, fields.next()?, fields.next()?);
        let fewest = fewest.parse().ok()?;
        let width = rows.iter().map(|row| row.len()).max()?;
        let squares: Vec<char> = rows
            .iter()
            .flat_map(|row| row.chars().chain(std::iter::repeat(' ')).take(width))
            .collect();
        let whichever = |marks: &str| -> Vec<bool> {
            squares
                .iter()
                .map(|&square| marks.contains(square))
                .collect()
        };
        let mut level = Self {
            key,
            grade: Grade::of(fewest),
            number: 0,
            width,
            height: rows.len(),
            walls: whichever("#"),
            marks: whichever(".*+"),
            floor: Vec::new(),
            live: Vec::new(),
            crates: whichever("$*"),
            keeper: squares.iter().position(|square| "@+".contains(*square))?,
            fewest,
            solution,
        };
        level.floor = level.flood()?;
        level.live = level.live_squares();
        let count = |squares: &[bool]| squares.iter().filter(|&&is| is).count();
        (count(&level.crates) == count(&level.marks)).then_some(level)
    }

    /// The square one step away, or `None` over the edge of the grid.
    pub fn step(&self, cell: usize, way: Way) -> Option<usize> {
        let (column, row) = (cell % self.width, cell / self.width);
        match way {
            Way::Left => (column > 0).then(|| cell - 1),
            Way::Right => (column + 1 < self.width).then(|| cell + 1),
            Way::Up => (row > 0).then(|| cell - self.width),
            Way::Down => (row + 1 < self.height).then(|| cell + self.width),
        }
    }

    /// Everywhere inside the walls. `None` if the keeper could walk off the
    /// grid.
    fn flood(&self) -> Option<Vec<bool>> {
        let mut inside = vec![false; self.walls.len()];
        inside[self.keeper] = true;
        let mut edge = vec![self.keeper];
        while let Some(cell) = edge.pop() {
            for way in Way::ALL {
                let next = self.step(cell, way)?;
                if !self.walls[next] && !inside[next] {
                    inside[next] = true;
                    edge.push(next);
                }
            }
        }
        Some(inside)
    }

    /// Works back from every mark, pulling a crate where a push would have
    /// brought it.
    fn live_squares(&self) -> Vec<bool> {
        let mut live = self.marks.clone();
        let mut edge: Vec<usize> = (0..live.len()).filter(|&cell| live[cell]).collect();
        while let Some(cell) = edge.pop() {
            for way in Way::ALL {
                let Some(from) = self.step(cell, way) else {
                    continue;
                };
                let stand = self.step(from, way);
                if self.floor[from] && !live[from] && stand.is_some_and(|at| self.floor[at]) {
                    live[from] = true;
                    edge.push(from);
                }
            }
        }
        live
    }

    pub fn name(&self) -> String {
        format!("{} {}", self.grade.name(), self.number)
    }

    /// Where the level comes from, as its author numbered it.
    pub fn source(&self) -> String {
        let (set, number) = self.collection();
        format!("{set}, level {number}")
    }

    /// The same in as few words as the list has room for.
    pub fn collection_name(&self) -> String {
        let (set, number) = self.collection();
        format!("{set} {number}")
    }

    /// The author's own collection, and the level's number in it.
    fn collection(&self) -> (&'static str, &str) {
        let (set, number) = self.key.split_once('-').unwrap_or(("1", self.key));
        let set = match set {
            "2" => "Microban II",
            "3" => "Microban III",
            "4" => "Microban IV",
            _ => "Microban",
        };
        (set, number)
    }
}

/// Every level, from the fewest pushes to the most.
pub fn pack() -> Vec<Level> {
    let mut levels: Vec<Level> = Vec::new();
    for block in PACK.split("\n\n") {
        let mut lines = block
            .lines()
            .filter(|line| !line.is_empty() && !line.starts_with(';'));
        let Some(head) = lines.next() else {
            continue;
        };
        let rows: Vec<&str> = lines.collect();
        let mut level = Level::parse(head, &rows).expect("the pack holds whole levels");
        level.number = 1 + levels
            .iter()
            .filter(|other| other.grade == level.grade)
            .count();
        levels.push(level);
    }
    levels
}
