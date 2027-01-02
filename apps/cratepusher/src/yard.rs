//! Where the crates and the keeper stand, and what one tap can do about it.
use super::levels::{Level, Way};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Yard {
    pub crates: Vec<bool>,
    pub keeper: usize,
}

/// The shortest walks from one square to all the others.
struct Walks {
    from: usize,
    /// The way last stepped to reach each square.
    came: Vec<Option<Way>>,
}

impl Walks {
    fn reaches(&self, cell: usize) -> bool {
        cell == self.from || self.came[cell].is_some()
    }

    fn to(&self, level: &Level, cell: usize) -> Option<String> {
        let mut steps = Vec::new();
        let mut at = cell;
        while at != self.from {
            let way = self.came[at]?;
            steps.push(way.letter(false));
            at = level.step(at, way.back())?;
        }
        Some(steps.into_iter().rev().collect())
    }
}

fn walks(level: &Level, crates: &[bool], from: usize) -> Walks {
    let mut came = vec![None; crates.len()];
    let mut queue = vec![from];
    let mut next = 0;
    while next < queue.len() {
        let cell = queue[next];
        next += 1;
        for way in Way::ALL {
            let Some(there) = level.step(cell, way) else {
                continue;
            };
            if there != from && came[there].is_none() && level.floor[there] && !crates[there] {
                came[there] = Some(way);
                queue.push(there);
            }
        }
    }
    Walks { from, came }
}

impl Yard {
    pub fn new(level: &Level) -> Self {
        Self {
            crates: level.crates.clone(),
            keeper: level.keeper,
        }
    }

    pub fn is_done(&self, level: &Level) -> bool {
        self.crates == level.marks
    }

    /// The crates off their marks that can never reach one. A crate is stuck
    /// where it could not be pushed to a mark even with the rest of the floor
    /// empty, and so is any crate in a square of four with no floor in it,
    /// because none of the four can be pushed again.
    ///
    /// Both hold whatever is done next, so this is never a false alarm. There
    /// are other ways to be stuck, and it does not find them.
    pub fn stuck(&self, level: &Level) -> Vec<usize> {
        let wedged = |cell: usize| {
            [Way::Left, Way::Right].into_iter().any(|across| {
                [Way::Up, Way::Down].into_iter().any(|down| {
                    let beside = level.step(cell, across);
                    let over = level.step(cell, down);
                    let corner = over.and_then(|over| level.step(over, across));
                    [beside, over, corner]
                        .into_iter()
                        .flatten()
                        .all(|cell| self.crates[cell] || !level.floor[cell])
                })
            })
        };
        (0..self.crates.len())
            .filter(|&cell| self.crates[cell] && !level.marks[cell])
            .filter(|&cell| !level.live[cell] || wedged(cell))
            .collect()
    }

    /// The shortest walk to a square, or `None` when crates are in the way.
    pub fn walk(&self, level: &Level, to: usize) -> Option<String> {
        walks(level, &self.crates, self.keeper).to(level, to)
    }

    /// Every square this one crate can be pushed to with the others left
    /// where they are, each with the steps that take it there in the fewest
    /// pushes.
    pub fn pushes(&self, level: &Level, crated: usize) -> Vec<(usize, String)> {
        let mut found: Vec<(usize, String)> = Vec::new();
        // The same square is worth reaching again only with the keeper on
        // another side of the crate, so there are four looks at each.
        let mut seen = vec![[false; 4]; self.crates.len()];
        let mut queue = vec![(crated, self.keeper, String::new())];
        let mut others = self.crates.clone();
        others[crated] = false;
        let mut next = 0;
        while next < queue.len() {
            let (at, keeper, steps) = queue[next].clone();
            next += 1;
            others[at] = true;
            let walks = walks(level, &others, keeper);
            others[at] = false;
            for (side, way) in Way::ALL.into_iter().enumerate() {
                let (Some(ahead), Some(stand)) = (level.step(at, way), level.step(at, way.back()))
                else {
                    continue;
                };
                if !level.floor[ahead]
                    || others[ahead]
                    || seen[ahead][side]
                    || !walks.reaches(stand)
                {
                    continue;
                }
                seen[ahead][side] = true;
                let walked = walks.to(level, stand).unwrap_or_default();
                let steps = format!("{steps}{walked}{}", way.letter(true));
                if ahead != crated && found.iter().all(|(cell, _)| *cell != ahead) {
                    found.push((ahead, steps.clone()));
                }
                queue.push((ahead, at, steps));
            }
        }
        found
    }

    /// Makes one step, refusing one the rules do not allow. A capital letter
    /// must push a crate and a small one must not, so a damaged record cannot
    /// be read as a different game.
    fn step(&mut self, level: &Level, letter: char) -> Option<()> {
        let way = Way::read(letter)?;
        let there = level.step(self.keeper, way)?;
        if !level.floor[there] || self.crates[there] != letter.is_ascii_uppercase() {
            return None;
        }
        if self.crates[there] {
            let beyond = level.step(there, way)?;
            if !level.floor[beyond] || self.crates[beyond] {
                return None;
            }
            self.crates[there] = false;
            self.crates[beyond] = true;
        }
        self.keeper = there;
        Some(())
    }

    /// Makes every step in `steps`, or none of them.
    pub fn follow(&mut self, level: &Level, steps: &str) -> bool {
        let mut after = self.clone();
        if steps
            .chars()
            .all(|letter| after.step(level, letter).is_some())
        {
            *self = after;
            true
        } else {
            false
        }
    }

    /// Takes steps back, last first, pulling every crate that was pushed.
    pub fn unfollow(&mut self, level: &Level, steps: &str) {
        for letter in steps.chars().rev() {
            let Some(way) = Way::read(letter) else {
                continue;
            };
            let Some(before) = level.step(self.keeper, way.back()) else {
                continue;
            };
            if letter.is_ascii_uppercase() {
                if let Some(pushed) = level.step(self.keeper, way) {
                    self.crates[pushed] = false;
                    self.crates[self.keeper] = true;
                }
            }
            self.keeper = before;
        }
    }
}

/// How many of these steps push a crate.
pub fn pushes_in(steps: &str) -> usize {
    steps.chars().filter(char::is_ascii_uppercase).count()
}

/// A solution cut into what the eye can follow at once: a walk, and then one
/// crate pushed in one straight line.
pub fn legs(solution: &str) -> Vec<&str> {
    let mut legs = Vec::new();
    let mut start = 0;
    let letters = solution.as_bytes();
    for end in 1..=letters.len() {
        let pushing = letters[end - 1].is_ascii_uppercase();
        if end == letters.len() || (pushing && letters[end] != letters[end - 1]) {
            legs.push(&solution[start..end]);
            start = end;
        }
    }
    legs
}
