//! One game: the level on the floor, how it got there, and what is solved.
use super::levels::Level;
use super::yard::{pushes_in, Yard};
use std::collections::BTreeMap;

/// How many unfinished levels keep their place beside the one being played.
pub const PARKED: usize = 24;
/// The most steps one level can hold. The longest solution here is a few
/// hundred, so this only keeps a saved record within its bound.
pub const LONGEST: usize = 60_000;

/// A level part way through. Each turn is what one tap did, and Undo can take
/// back every one of them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Play {
    pub turns: Vec<String>,
    /// Whether the solution was looked at before this was finished.
    pub shown: bool,
}

impl Play {
    pub fn pushes(&self) -> usize {
        self.turns.iter().map(|turn| pushes_in(turn)).sum()
    }

    fn steps(&self) -> usize {
        self.turns.iter().map(String::len).sum()
    }

    /// Plays recorded turns from a level's start, refusing a record that
    /// breaks the rules.
    pub fn replay(level: &Level, turns: Vec<String>, shown: bool) -> Option<(Yard, Self)> {
        let mut yard = Yard::new(level);
        turns
            .iter()
            .all(|turn| !turn.is_empty() && yard.follow(level, turn))
            .then_some((yard, Self { turns, shown }))
    }
}

/// The fewest pushes a level has been solved in. `None` when it has only been
/// solved after looking at the solution.
pub type Best = Option<usize>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Game {
    /// The level's place in the pack.
    pub level: usize,
    pub yard: Yard,
    pub play: Play,
    /// Results by the level's own key.
    pub solved: BTreeMap<String, Best>,
    /// Unfinished levels, oldest first.
    pub parked: Vec<(usize, Play)>,
    /// The game a restart took off the floor. It is kept until the level is
    /// left, so that Undo takes back a restart like anything else and a
    /// restart needs no question first.
    pub before: Option<(Yard, Play)>,
}

impl Game {
    pub fn new(level: usize, levels: &[Level]) -> Self {
        Self {
            level,
            yard: Yard::new(&levels[level]),
            play: Play::default(),
            solved: BTreeMap::new(),
            parked: Vec::new(),
            before: None,
        }
    }

    pub fn is_done(&self, levels: &[Level]) -> bool {
        self.yard.is_done(&levels[self.level])
    }

    pub fn is_full(&self) -> bool {
        self.play.steps() >= LONGEST
    }

    /// Walks to a square. A walk straight after a walk replaces it, so that
    /// Undo goes back over pushes and not over strolling about.
    pub fn walk(&mut self, to: usize, levels: &[Level]) -> bool {
        let level = &levels[self.level];
        if self.yard.walk(level, to).is_none() {
            return false;
        }
        if self
            .play
            .turns
            .last()
            .is_some_and(|turn| pushes_in(turn) == 0)
        {
            self.undo(levels);
        }
        match self.yard.walk(level, to) {
            Some(steps) if !steps.is_empty() => self.take(steps, levels),
            _ => true,
        }
    }

    /// Makes a turn, and notes the level as solved if that was the last crate.
    pub fn take(&mut self, steps: String, levels: &[Level]) -> bool {
        let level = &levels[self.level];
        if self.is_full() || !self.yard.follow(level, &steps) {
            return false;
        }
        self.play.turns.push(steps);
        if self.yard.is_done(level) {
            let now = (!self.play.shown).then(|| self.play.pushes());
            let best = self.solved.entry(level.key.to_owned()).or_insert(now);
            *best = match (*best, now) {
                (Some(before), Some(after)) => Some(before.min(after)),
                (before, after) => before.or(after),
            };
        }
        true
    }

    pub fn undo(&mut self, levels: &[Level]) -> bool {
        let Some(turn) = self.play.turns.pop() else {
            let Some((yard, play)) = self.before.take() else {
                return false;
            };
            (self.yard, self.play) = (yard, play);
            return true;
        };
        self.yard.unfollow(&levels[self.level], &turn);
        true
    }

    /// Puts every crate back. Undo brings the game back until the level is
    /// left.
    pub fn restart(&mut self, levels: &[Level]) {
        let yard = std::mem::replace(&mut self.yard, Yard::new(&levels[self.level]));
        let play = std::mem::take(&mut self.play);
        if !play.turns.is_empty() {
            self.before = Some((yard, play));
        }
    }

    /// How a level stands: the one on the floor, one left part way, or as it
    /// starts. The second value is whether it has been begun.
    pub fn standing(&self, level: usize, levels: &[Level]) -> (Yard, bool) {
        let fresh = || (Yard::new(&levels[level]), false);
        if level == self.level {
            let begun = !self.play.turns.is_empty() && !self.is_done(levels);
            return if begun {
                (self.yard.clone(), true)
            } else {
                fresh()
            };
        }
        let parked = self.parked.iter().find(|(parked, _)| *parked == level);
        parked
            .filter(|(_, play)| !play.turns.is_empty())
            .and_then(|(_, play)| Play::replay(&levels[level], play.turns.clone(), play.shown))
            .map_or_else(fresh, |(yard, _)| (yard, true))
    }

    /// Opens another level, keeping the place in this one and going back to
    /// the place in that one if it was left part way.
    pub fn open(&mut self, level: usize, levels: &[Level]) {
        if level == self.level {
            // Chosen from the list again after finishing, it is a fresh go.
            if self.is_done(levels) {
                self.restart(levels);
            }
            return;
        }
        let done = self.is_done(levels);
        let left = std::mem::take(&mut self.play);
        if !done && left != Play::default() {
            self.parked.push((self.level, left));
        }
        let kept = self
            .parked
            .iter()
            .position(|(parked, _)| *parked == level)
            .map(|at| self.parked.remove(at).1);
        if self.parked.len() > PARKED {
            self.parked.remove(0);
        }
        self.level = level;
        self.restart(levels);
        self.before = None;
        if let Some(kept) = kept {
            if let Some((yard, play)) = Play::replay(&levels[level], kept.turns, kept.shown) {
                self.yard = yard;
                self.play = play;
            }
        }
    }

    /// The level New game goes on to: the next one not solved yet, looking
    /// past the last to the first, or simply the next once all are solved.
    pub fn next(&self, levels: &[Level]) -> usize {
        let after = |step: usize| (self.level + step) % levels.len();
        (1..levels.len())
            .map(after)
            .find(|&level| !self.solved.contains_key(levels[level].key))
            .unwrap_or_else(|| after(1))
    }
}
