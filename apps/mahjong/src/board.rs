//! A deal and the pairs taken from it.
//!
//! A deal is built backwards. Starting from the bare layout, two free places
//! at a time are given the same face and taken away, until none are left.
//! Taking the pairs in that order wins, so every deal can be won.
use crate::shapes::{self, Shape};
use kobo_pieces::{Kind, KINDS};

/// The highest deal number. The numbers only have to be easy to type.
pub const DEALS: u32 = 9_999;
/// A layout has at most 68 pairs, and taking them ends the game, so only
/// shuffling can make one longer than that.
pub const MOST_STEPS: usize = 2_000;
/// How often to start a deal again after shutting the last tiles in. About
/// one try in ten ends that way, so this is never reached with a full layout.
const TRIES: u32 = 400;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Step {
    Pair(usize, usize),
    Shuffle,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Game {
    /// Which of the six layouts.
    pub layout: usize,
    pub number: u32,
    /// Which tiles are still there, and the face of each.
    pub on: Vec<bool>,
    pub kinds: Vec<Kind>,
    /// The pairs in the order this deal, or the last shuffle, was built in.
    /// Taking them in that order clears what was there at the time.
    pub order: Vec<(usize, usize)>,
    steps: Vec<Step>,
}

/// A small generator with a fixed rule, so a deal number means the same
/// tiles on every reader and in every version.
struct Chance(u32);

impl Chance {
    fn new(layout: usize, number: u32, round: usize) -> Self {
        let part = |value: usize| u32::try_from(value).unwrap_or(0);
        let mut chance = Self(
            number
                .wrapping_mul(0x9e37_79b1)
                .wrapping_add(part(layout + 1).wrapping_mul(0x85eb_ca6b))
                .wrapping_add(part(round).wrapping_mul(0xc2b2_ae35)),
        );
        for _ in 0..4 {
            chance.below(2);
        }
        chance
    }

    fn below(&mut self, count: usize) -> usize {
        self.0 = self.0.wrapping_mul(214_013).wrapping_add(2_531_011);
        ((self.0 >> 16) as usize * count) >> 16
    }

    fn mix<T>(&mut self, list: &mut [T]) {
        for last in (1..list.len()).rev() {
            list.swap(last, self.below(last + 1));
        }
    }
}

/// Gives every place still in play a face, by taking pairs of free places
/// away, and says in which order. `None` when the places left could not all
/// be taken in any order tried.
fn fill(
    shape: &Shape,
    on: &[bool],
    pairs: &mut [Kind],
    chance: &mut Chance,
    kinds: &mut [Kind],
) -> Option<Vec<(usize, usize)>> {
    'tries: for _ in 0..TRIES {
        chance.mix(pairs);
        let mut left = on.to_vec();
        let mut order = Vec::with_capacity(pairs.len());
        for &kind in &*pairs {
            let mut free = shape.free(&left);
            if free.len() < 2 {
                continue 'tries;
            }
            let mut take = || free.swap_remove(chance.below(free.len()));
            let (a, b) = (take(), take());
            for tile in [a, b] {
                kinds[tile] = kind;
                left[tile] = false;
            }
            order.push((a, b));
        }
        return Some(order);
    }
    None
}

impl Game {
    pub fn new(layout: usize, number: u32) -> Self {
        let layout = layout.min(shapes::all().len() - 1);
        let shape = &shapes::all()[layout];
        let count = shape.spots.len();
        let mut chance = Chance::new(layout, number, 0);
        // Two pairs of every face, of which a small layout uses some.
        let mut pairs: Vec<Kind> = (0..KINDS)
            .chain(0..KINDS)
            .filter_map(Kind::from_index)
            .collect();
        chance.mix(&mut pairs);
        pairs.truncate(count / 2);
        let on = vec![true; count];
        let mut kinds = vec![pairs[0]; count];
        // A test deals every layout many times over; none has failed.
        let order = fill(shape, &on, &mut pairs, &mut chance, &mut kinds).unwrap_or_default();
        Self {
            layout,
            number,
            on,
            kinds,
            order,
            steps: Vec::new(),
        }
    }

    pub fn shape(&self) -> &'static Shape {
        &shapes::all()[self.layout]
    }

    pub fn left(&self) -> usize {
        self.on.iter().filter(|&&on| on).count()
    }

    pub fn won(&self) -> bool {
        self.left() == 0
    }

    pub fn started(&self) -> bool {
        !self.steps.is_empty()
    }

    /// The kind of the pair last taken off the table.
    pub fn last_pair(&self) -> Option<Kind> {
        self.steps.iter().rev().find_map(|step| match *step {
            Step::Pair(a, _) => Some(self.kinds[a]),
            Step::Shuffle => None,
        })
    }

    pub fn free(&self) -> Vec<usize> {
        self.shape().free(&self.on)
    }

    /// How many pairs could be taken now without uncovering anything.
    pub fn pairs(&self) -> usize {
        let mut count = [0_usize; KINDS as usize];
        for tile in self.free() {
            count[usize::from(self.kinds[tile].index())] += 1;
        }
        count.iter().map(|free| free / 2).sum()
    }

    pub fn can(&self, a: usize, b: usize) -> bool {
        a != b
            && a < self.on.len()
            && b < self.on.len()
            && self.kinds[a] == self.kinds[b]
            && self.shape().is_free(&self.on, a)
            && self.shape().is_free(&self.on, b)
    }

    /// Does a step, or nothing when it is against the rules or, for a
    /// shuffle, when no arrangement of what is left can be won.
    pub fn play(&mut self, step: Step) -> bool {
        if self.steps.len() >= MOST_STEPS {
            return false;
        }
        match step {
            Step::Pair(a, b) => {
                if !self.can(a, b) {
                    return false;
                }
                self.on[a] = false;
                self.on[b] = false;
            }
            Step::Shuffle => {
                let mut faces: Vec<Kind> = (0..self.on.len())
                    .filter(|&tile| self.on[tile])
                    .map(|tile| self.kinds[tile])
                    .collect();
                if faces.is_empty() {
                    return false;
                }
                // Tiles go in pairs, so every face left is there twice over.
                faces.sort_unstable();
                let mut pairs: Vec<Kind> = faces.into_iter().step_by(2).collect();
                let mut chance = Chance::new(self.layout, self.number, self.steps.len() + 1);
                let mut kinds = self.kinds.clone();
                let Some(order) = fill(self.shape(), &self.on, &mut pairs, &mut chance, &mut kinds)
                else {
                    return false;
                };
                self.kinds = kinds;
                self.order = order;
            }
        }
        self.steps.push(step);
        true
    }

    /// Goes back one step, by dealing again and playing all but the last.
    pub fn undo(&mut self) -> bool {
        if self.steps.pop().is_none() {
            return false;
        }
        let steps = std::mem::take(&mut self.steps);
        *self = Self::new(self.layout, self.number);
        for step in steps {
            self.play(step);
        }
        true
    }

    /// The steps as text: four figures for the places of a pair, or `----`.
    pub fn write_steps(&self) -> String {
        const FIGURES: &[u8; 36] = b"0123456789abcdefghijklmnopqrstuvwxyz";
        let mut out = String::with_capacity(self.steps.len() * 4);
        for step in &self.steps {
            match step {
                Step::Pair(a, b) => {
                    for tile in [a, b] {
                        out.push(char::from(FIGURES[tile / 36 % 36]));
                        out.push(char::from(FIGURES[tile % 36]));
                    }
                }
                Step::Shuffle => out.push_str("----"),
            }
        }
        out
    }

    /// Plays saved steps on a fresh deal. `None` when one is not allowed,
    /// which means the record is damaged.
    pub fn read(layout: usize, number: u32, steps: &str) -> Option<Self> {
        let mut game = Self::new(layout, number);
        let mut rest = steps;
        while !rest.is_empty() {
            let step = rest.get(..4)?;
            if !step.bytes().all(|b| b == b'-' || b.is_ascii_alphanumeric()) {
                return None;
            }
            rest = &rest[4..];
            let step = if step == "----" {
                Step::Shuffle
            } else {
                let tile = |text: Option<&str>| usize::from_str_radix(text?, 36).ok();
                Step::Pair(tile(step.get(..2))?, tile(step.get(2..))?)
            };
            if !game.play(step) {
                return None;
            }
        }
        Some(game)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn any_pair(game: &Game) -> Option<Step> {
        let free = game.free();
        free.iter().enumerate().find_map(|(at, &a)| {
            let b = free[at + 1..].iter().find(|&&b| game.can(a, b))?;
            Some(Step::Pair(a, *b))
        })
    }

    #[test]
    fn every_deal_can_be_built_and_holds_whole_pairs() {
        for (layout, shape) in shapes::all().iter().enumerate() {
            for number in 1..=60 {
                let mut chance = Chance::new(layout, number, 0);
                let mut pairs = vec![Kind::from_index(0).unwrap(); shape.spots.len() / 2];
                let mut kinds = vec![pairs[0]; shape.spots.len()];
                let on = vec![true; shape.spots.len()];
                assert!(
                    fill(shape, &on, &mut pairs, &mut chance, &mut kinds).is_some(),
                    "{} {number}",
                    shape.name
                );
                let game = Game::new(layout, number);
                let mut count = [0; KINDS as usize];
                for kind in &game.kinds {
                    count[usize::from(kind.index())] += 1;
                }
                assert!(count.iter().all(|&n| n % 2 == 0 && n <= 4));
                assert!(game.pairs() > 0);
            }
        }
    }

    #[test]
    fn the_same_number_deals_the_same_tiles_and_the_next_does_not() {
        assert_eq!(Game::new(2, 7), Game::new(2, 7));
        assert_ne!(Game::new(2, 7).kinds, Game::new(2, 8).kinds);
    }

    #[test]
    fn only_two_free_tiles_with_the_same_face_can_be_taken() {
        let mut game = Game::new(0, 1);
        let free = game.free();
        let shut = (0..game.on.len())
            .find(|tile| !free.contains(tile))
            .unwrap();
        for &tile in &free {
            assert!(!game.can(tile, tile));
            assert!(!game.can(tile, shut));
        }
        let Some(Step::Pair(a, b)) = any_pair(&game) else {
            panic!("a fresh deal has a pair");
        };
        assert!(game.play(Step::Pair(a, b)));
        assert!(!game.on[a] && !game.on[b]);
        assert!(!game.play(Step::Pair(a, b)));
        assert!(!game.can(500, a));
    }

    #[test]
    fn a_shuffle_keeps_the_faces_and_the_places_and_undo_puts_them_back() {
        let mut game = Game::new(3, 5);
        for _ in 0..10 {
            if let Some(step) = any_pair(&game) {
                assert!(game.play(step));
            }
        }
        let before = game.clone();
        assert!(game.play(Step::Shuffle));
        assert_eq!(game.on, before.on);
        assert_ne!(game.kinds, before.kinds);
        let faces = |game: &Game| {
            let mut faces: Vec<_> = (0..game.on.len())
                .filter(|&tile| game.on[tile])
                .map(|tile| game.kinds[tile])
                .collect();
            faces.sort_unstable();
            faces
        };
        assert_eq!(faces(&game), faces(&before));
        assert!(game.pairs() > 0);
        assert!(game.undo());
        assert_eq!(game, before);
        while game.undo() {}
        assert_eq!(game, Game::new(3, 5));
    }

    #[test]
    fn steps_survive_being_written_and_read() {
        let mut game = Game::new(5, 3);
        for round in 0..12 {
            let step = any_pair(&game).filter(|_| round != 6);
            assert!(game.play(step.unwrap_or(Step::Shuffle)));
        }
        let text = game.write_steps();
        assert_eq!(text.len(), 48);
        assert_eq!(Game::read(5, 3, &text), Some(game));
        for bad in ["0", "0000", "zzzz", "00é", "+1+2", "---"] {
            assert!(Game::read(5, 3, bad).is_none(), "{bad}");
        }
    }
}
