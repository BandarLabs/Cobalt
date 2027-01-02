//! A board for playing thousands of random games on.
//!
//! [`crate::rules::Board`] works a chain out from scratch each time it is
//! asked, which is right for a game somebody plays and far too slow for one
//! the computer plays out in its head. This board keeps every chain and its
//! liberties up to date as stones go down. It knows the simple ko and nothing
//! about longer repeats, which random games end long before they matter.
#![allow(
    clippy::cast_possible_truncation,
    reason = "every index here is below 441, so it fits sixteen bits"
)]

use crate::patterns;
use crate::rules::{Board, Stone, MAX_LINES};

/// The board has a rim one point wide, so a neighbour never needs a check.
const STRIDE: usize = MAX_LINES + 2;
const POINTS: usize = STRIDE * STRIDE;

const EMPTY: u8 = 0;
const RIM: u8 = 3;

/// Which colour a number stands for: 1 is Black and 2 is White.
pub const fn number(stone: Stone) -> u8 {
    match stone {
        Stone::Black => 1,
        Stone::White => 2,
    }
}

const fn against(colour: u8) -> u8 {
    3 - colour
}

/// A small, quick source of numbers for playing at random. Nobody's secret
/// depends on it.
#[derive(Clone, Debug)]
pub struct Chance(u64);

impl Chance {
    pub const fn new(seed: u64) -> Self {
        // The generator stays at zero for ever if it starts there.
        Self(seed | 1)
    }

    pub fn number(&mut self) -> u32 {
        let mut state = self.0;
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        self.0 = state;
        (state.wrapping_mul(0x2545_f491_4f6c_dd1d) >> 32) as u32
    }

    pub fn below(&mut self, limit: usize) -> usize {
        ((u64::from(self.number()) * limit as u64) >> 32) as usize
    }
}

/// How the moves of a random game are chosen.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Manner {
    /// Anywhere at all, but for a stone in danger beside the last move.
    Plain,
    /// Answers the last move the way a player would: saves and takes stones
    /// when that works, looks for the usual shapes round it, and does not
    /// leave its own stones to be taken.
    Careful,
}

#[derive(Clone)]
pub struct Playout {
    lines: usize,
    colour: [u8; POINTS],
    /// The first stone of the chain a stone belongs to.
    head: [u16; POINTS],
    /// The next stone of the same chain, round in a ring.
    next: [u16; POINTS],
    /// For a chain's head: its liberties, counted once for each stone beside
    /// them, with the sum of their numbers and of the squares. A chain has
    /// one liberty left exactly when the square of the sum is the count times
    /// the sum of squares, which is quicker to keep than a list.
    count: [u16; POINTS],
    sum: [u32; POINTS],
    squares: [u32; POINTS],
    empty: [u16; POINTS],
    place: [u16; POINTS],
    empties: usize,
    /// The point a ko forbids for the next move, or zero.
    ko: u16,
    last: u16,
}

const fn beside(point: usize) -> [usize; 4] {
    [point - STRIDE, point - 1, point + 1, point + STRIDE]
}

const fn corners(point: usize) -> [usize; 4] {
    [
        point - STRIDE - 1,
        point - STRIDE + 1,
        point + STRIDE - 1,
        point + STRIDE + 1,
    ]
}

impl Playout {
    pub fn new(board: &Board) -> Self {
        let mut playout = Self {
            lines: board.lines(),
            colour: [RIM; POINTS],
            head: [0; POINTS],
            next: [0; POINTS],
            count: [0; POINTS],
            sum: [0; POINTS],
            squares: [0; POINTS],
            empty: [0; POINTS],
            place: [0; POINTS],
            empties: 0,
            ko: 0,
            last: 0,
        };
        for point in 0..board.size() {
            let at = playout.inside(point);
            playout.colour[at] = EMPTY;
            playout.add_empty(at);
        }
        for point in 0..board.size() {
            if let Some(stone) = board.at(point) {
                let at = playout.inside(point);
                playout.put(at, number(stone));
            }
        }
        playout
    }

    /// Where a point of the ordinary board is on this one.
    pub const fn inside(&self, point: usize) -> usize {
        (point / self.lines + 1) * STRIDE + point % self.lines + 1
    }

    pub const fn outside(&self, at: usize) -> usize {
        (at / STRIDE - 1) * self.lines + at % STRIDE - 1
    }

    pub const fn empties(&self) -> usize {
        self.empties
    }

    pub const fn empty_at(&self, index: usize) -> usize {
        self.empty[index] as usize
    }

    pub fn set_last(&mut self, at: usize) {
        self.last = at as u16;
    }

    pub const fn last(&self) -> usize {
        self.last as usize
    }

    fn add_empty(&mut self, at: usize) {
        self.place[at] = self.empties as u16;
        self.empty[self.empties] = at as u16;
        self.empties += 1;
    }

    fn drop_empty(&mut self, at: usize) {
        let slot = self.place[at] as usize;
        self.empties -= 1;
        let moved = self.empty[self.empties];
        self.empty[slot] = moved;
        self.place[moved as usize] = slot as u16;
    }

    fn gain(&mut self, head: usize, liberty: usize) {
        self.count[head] += 1;
        self.sum[head] += liberty as u32;
        self.squares[head] += (liberty * liberty) as u32;
    }

    fn lose(&mut self, head: usize, liberty: usize) {
        self.count[head] -= 1;
        self.sum[head] -= liberty as u32;
        self.squares[head] -= (liberty * liberty) as u32;
    }

    /// The only liberty a stone's chain has, when it has only one.
    pub fn last_liberty(&self, at: usize) -> Option<usize> {
        let head = self.head[at] as usize;
        let (count, sum) = (u64::from(self.count[head]), u64::from(self.sum[head]));
        (count > 0 && sum * sum == count * u64::from(self.squares[head]))
            .then(|| (sum / count) as usize)
    }

    /// Whether a move is legal, a longer repeat than the simple ko aside.
    pub fn legal(&self, at: usize, colour: u8) -> bool {
        if self.colour[at] != EMPTY || at == self.ko as usize {
            return false;
        }
        beside(at).into_iter().any(|near| {
            let there = self.colour[near];
            there == EMPTY
                || (there == colour && self.last_liberty(near).is_none())
                || (there == against(colour) && self.last_liberty(near).is_some())
        })
    }

    /// Whether filling this point would throw away one of your own eyes.
    pub fn own_eye(&self, at: usize, colour: u8) -> bool {
        if beside(at)
            .into_iter()
            .any(|near| self.colour[near] != colour && self.colour[near] != RIM)
        {
            return false;
        }
        let mut enemies = 0;
        let mut edge = false;
        for corner in corners(at) {
            enemies += usize::from(self.colour[corner] == against(colour));
            edge |= self.colour[corner] == RIM;
        }
        enemies + usize::from(edge) < 2
    }

    /// Whether there is no stone on any of the eight points around.
    pub fn alone(&self, at: usize) -> bool {
        beside(at)
            .into_iter()
            .chain(corners(at))
            .all(|near| matches!(self.colour[near], EMPTY | RIM))
    }

    /// Plays a move already known to be legal.
    pub fn play(&mut self, at: usize, colour: u8) {
        let surrounded = beside(at)
            .into_iter()
            .all(|near| self.colour[near] == RIM || self.colour[near] == against(colour));
        let taken = self.put(at, colour);
        // One stone taken by a stone with nowhere else to breathe: the point
        // it left is the ko.
        self.ko = match taken {
            Some((1, point)) if surrounded => point as u16,
            _ => 0,
        };
        self.last = at as u16;
    }

    pub fn pass(&mut self) {
        self.ko = 0;
        self.last = 0;
    }

    /// Sets a stone down, takes off what it captures, and returns how many
    /// stones that was and where the last of them stood.
    fn put(&mut self, at: usize, colour: u8) -> Option<(usize, usize)> {
        self.drop_empty(at);
        self.colour[at] = colour;
        self.head[at] = at as u16;
        self.next[at] = at as u16;
        self.count[at] = 0;
        self.sum[at] = 0;
        self.squares[at] = 0;
        for near in beside(at) {
            match self.colour[near] {
                EMPTY => self.gain(at, near),
                RIM => {}
                _ => self.lose(self.head[near] as usize, at),
            }
        }
        let mut taken = None;
        for near in beside(at) {
            if self.colour[near] == colour {
                self.join(at, near);
            } else if self.colour[near] == against(colour) {
                let head = self.head[near] as usize;
                if self.count[head] == 0 {
                    let (more, point) = self.lift(head);
                    let before = taken.map_or(0, |(count, _)| count);
                    taken = Some((before + more, point));
                }
            }
        }
        taken
    }

    fn join(&mut self, one: usize, other: usize) {
        let (kept, gone) = (self.head[one] as usize, self.head[other] as usize);
        if kept == gone {
            return;
        }
        let mut stone = gone;
        loop {
            self.head[stone] = kept as u16;
            stone = self.next[stone] as usize;
            if stone == gone {
                break;
            }
        }
        self.next.swap(kept, gone);
        self.count[kept] += self.count[gone];
        self.sum[kept] += self.sum[gone];
        self.squares[kept] += self.squares[gone];
    }

    fn lift(&mut self, head: usize) -> (usize, usize) {
        let mut count = 0;
        let mut stone = head;
        loop {
            let following = self.next[stone] as usize;
            self.colour[stone] = EMPTY;
            self.add_empty(stone);
            for near in beside(stone) {
                if !matches!(self.colour[near], EMPTY | RIM) {
                    self.gain(self.head[near] as usize, stone);
                }
            }
            count += 1;
            if following == head {
                return (count, stone);
            }
            stone = following;
        }
    }

    /// Takes or saves a chain the last move left with one liberty, if there
    /// is one: the first thing a player learns to look for.
    fn urgent(&self, colour: u8, chance: &mut Chance) -> Option<usize> {
        let last = self.last as usize;
        if last == 0 || self.colour[last] == EMPTY {
            return None;
        }
        let mut found = [0_usize; 5];
        let mut count = 0;
        if let Some(liberty) = self.last_liberty(last) {
            found[count] = liberty;
            count += 1;
        }
        for near in beside(last) {
            if self.colour[near] == colour {
                if let Some(liberty) = self.last_liberty(near) {
                    found[count] = liberty;
                    count += 1;
                }
            }
        }
        if count == 0 {
            return None;
        }
        let choice = found[chance.below(count)];
        self.legal(choice, colour).then_some(choice)
    }

    /// The eight points round a place, two bits each.
    fn around(&self, at: usize) -> usize {
        let here = |point: usize| usize::from(self.colour[point]);
        here(at - STRIDE - 1)
            | (here(at - STRIDE) << 2)
            | (here(at - STRIDE + 1) << 4)
            | (here(at - 1) << 6)
            | (here(at + 1) << 8)
            | (here(at + STRIDE - 1) << 10)
            | (here(at + STRIDE) << 12)
            | (here(at + STRIDE + 1) << 14)
    }

    /// Whether the points round a place make a shape worth playing in.
    pub fn shaped(&self, at: usize) -> bool {
        patterns::matches(self.around(at))
    }

    pub const fn colour_at(&self, at: usize) -> u8 {
        self.colour[at]
    }

    /// Looks at each stone of a chain until `stop` is true for one.
    fn any_stone(&self, at: usize, mut stop: impl FnMut(usize) -> bool) -> bool {
        let mut stone = at;
        loop {
            if stop(stone) {
                return true;
            }
            stone = self.next[stone] as usize;
            if stone == at {
                return false;
            }
        }
    }

    /// The stone a chain goes by.
    pub const fn head_of(&self, at: usize) -> usize {
        self.head[at] as usize
    }

    pub fn length(&self, at: usize) -> usize {
        let mut count = 0;
        self.any_stone(at, |_| {
            count += 1;
            false
        });
        count
    }

    /// Up to `N` of a chain's liberties, and how many were found.
    pub fn liberties<const N: usize>(&self, at: usize) -> ([usize; N], usize) {
        let mut found = [0; N];
        let mut count = 0;
        self.any_stone(at, |stone| {
            for near in beside(stone) {
                if self.colour[near] == EMPTY && !found[..count].contains(&near) {
                    found[count] = near;
                    count += 1;
                    if count == N {
                        return true;
                    }
                }
            }
            false
        });
        (found, count)
    }

    /// Whether a stone put here would leave its chain a single liberty, and
    /// how many stones that chain would have. Nothing when it is safe.
    pub fn exposed(&self, at: usize, colour: u8) -> Option<usize> {
        let mut found = 0;
        let mut stones = 1;
        // A second liberty that is not the first makes it safe.
        let mut safe = |point: usize| {
            if found == 0 || found == point {
                found = point;
                false
            } else {
                true
            }
        };
        for near in beside(at) {
            let there = self.colour[near];
            if there == EMPTY {
                if safe(near) {
                    return None;
                }
            } else if there == against(colour) {
                // What it takes gives it room.
                if self.last_liberty(near).is_some() && safe(near) {
                    return None;
                }
            } else if there == colour {
                let open = self.any_stone(near, |stone| {
                    stones += 1;
                    beside(stone)
                        .into_iter()
                        .any(|point| point != at && self.colour[point] == EMPTY && safe(point))
                });
                if open {
                    return None;
                }
            }
        }
        Some(stones)
    }

    /// A move that takes a chain touching this one, when one can be taken.
    pub fn rescue(&self, at: usize) -> Option<usize> {
        let enemy = against(self.colour[at]);
        let mut found = None;
        self.any_stone(at, |stone| {
            for near in beside(stone) {
                if self.colour[near] == enemy {
                    if let Some(liberty) = self.last_liberty(near) {
                        found = Some(liberty);
                        return true;
                    }
                }
            }
            false
        });
        found
    }

    /// Answers the last move: takes it, or gets a chain out of the danger it
    /// made, when that works.
    fn answer(&self, colour: u8, chance: &mut Chance) -> Option<usize> {
        let last = self.last as usize;
        if last == 0 || self.colour[last] == EMPTY {
            return None;
        }
        let mut found = [0_usize; 9];
        let mut count = 0;
        let mut add = |at: usize| {
            found[count] = at;
            count += 1;
        };
        if let Some(liberty) = self.last_liberty(last) {
            add(liberty);
        }
        for near in beside(last) {
            if self.colour[near] == colour {
                if let Some(liberty) = self.last_liberty(near) {
                    if let Some(taking) = self.rescue(near) {
                        add(taking);
                    }
                    if self.exposed(liberty, colour).is_none() {
                        add(liberty);
                    }
                }
            }
        }
        if count == 0 {
            return None;
        }
        let choice = found[chance.below(count)];
        self.legal(choice, colour).then_some(choice)
    }

    /// A shape to complete beside the last move.
    fn shape(&self, colour: u8, chance: &mut Chance) -> Option<usize> {
        let last = self.last as usize;
        if last == 0 {
            return None;
        }
        let mut found = [0_usize; 8];
        let mut count = 0;
        for near in beside(last).into_iter().chain(corners(last)) {
            if self.colour[near] == EMPTY
                && self.shaped(near)
                && self.legal(near, colour)
                && self.exposed(near, colour).is_none()
            {
                found[count] = near;
                count += 1;
            }
        }
        (count > 0).then(|| found[chance.below(count)])
    }

    fn careful_move(&self, colour: u8, chance: &mut Chance) -> Option<usize> {
        let luck = chance.number();
        if luck % 16 != 0 {
            if let Some(at) = self.answer(colour, chance) {
                return Some(at);
            }
        }
        if luck / 16 % 16 != 0 {
            if let Some(at) = self.shape(colour, chance) {
                return Some(at);
            }
        }
        if self.empties == 0 {
            return None;
        }
        let start = chance.below(self.empties);
        let mut poor = None;
        for step in 0..self.empties {
            let at = self.empty[(start + step) % self.empties] as usize;
            if !self.legal(at, colour) || self.own_eye(at, colour) {
                continue;
            }
            match self.exposed(at, colour) {
                None => return Some(at),
                // A few stones thrown into an eye can be what kills it, so
                // they are kept back rather than ruled out.
                Some(stones) if stones <= 5 => {
                    if poor.is_none() {
                        poor = Some(at);
                    }
                    if chance.number() % 4 == 0 {
                        return Some(at);
                    }
                }
                Some(_) => {}
            }
        }
        poor
    }

    /// Whether the side to move can take a chain that has two liberties by
    /// leaving it one at every step, and where it starts. `budget` is how many
    /// boards may still be looked at.
    pub fn ladder(&self, chain: usize, budget: &mut usize) -> Option<usize> {
        let defender = self.colour[chain];
        let attacker = against(defender);
        let (liberties, count) = self.liberties::<3>(chain);
        if count == 1 {
            return self.legal(liberties[0], attacker).then_some(liberties[0]);
        }
        if count != 2 {
            return None;
        }
        for at in [liberties[0], liberties[1]] {
            if *budget == 0 {
                return None;
            }
            *budget -= 1;
            if !self.legal(at, attacker) || self.exposed(at, attacker).is_some() {
                continue;
            }
            let mut next = self.clone();
            next.play(at, attacker);
            if !next.gets_away(chain, budget) {
                return Some(at);
            }
        }
        None
    }

    /// Whether a chain with one liberty left can get out of a ladder.
    pub fn gets_away(&self, chain: usize, budget: &mut usize) -> bool {
        let colour = self.colour[chain];
        let Some(liberty) = self.last_liberty(chain) else {
            return true;
        };
        for at in [self.rescue(chain), Some(liberty)].into_iter().flatten() {
            if *budget == 0 {
                return true;
            }
            *budget -= 1;
            if !self.legal(at, colour) {
                continue;
            }
            let mut next = self.clone();
            next.play(at, colour);
            match next.liberties::<3>(chain).1 {
                0 | 1 => {}
                2 => {
                    if next.ladder(chain, budget).is_none() {
                        return true;
                    }
                }
                _ => return true,
            }
        }
        false
    }

    /// Plays to the end at random and reports each move to `played`. Neither
    /// side fills its own eyes, so what is left on the board is settled.
    pub fn finish(
        &mut self,
        mut colour: u8,
        manner: Manner,
        chance: &mut Chance,
        mut played: impl FnMut(usize, u8),
    ) {
        let mut passes = 0;
        // Long enough for every game but one going round a triple ko.
        for _ in 0..self.lines * self.lines * 3 {
            let choice = match manner {
                Manner::Careful => self.careful_move(colour, chance),
                // Three times in four, so that a random game is not always
                // the same game.
                Manner::Plain if chance.number() % 4 != 0 => self
                    .urgent(colour, chance)
                    .or_else(|| self.any_move(colour, chance)),
                Manner::Plain => self.any_move(colour, chance),
            };
            if let Some(at) = choice {
                self.play(at, colour);
                played(at, colour);
                passes = 0;
            } else {
                self.pass();
                passes += 1;
                if passes == 2 {
                    break;
                }
            }
            colour = against(colour);
        }
    }

    fn any_move(&self, colour: u8, chance: &mut Chance) -> Option<usize> {
        if self.empties == 0 {
            return None;
        }
        let start = chance.below(self.empties);
        (0..self.empties)
            .map(|step| self.empty[(start + step) % self.empties] as usize)
            .find(|&at| self.legal(at, colour) && !self.own_eye(at, colour))
    }

    /// Who holds a point at the end of a random game, where every empty point
    /// left is an eye.
    pub fn holder(&self, at: usize) -> u8 {
        match self.colour[at] {
            EMPTY => beside(at)
                .into_iter()
                .map(|near| self.colour[near])
                .find(|colour| !matches!(*colour, EMPTY | RIM))
                .unwrap_or(EMPTY),
            colour => colour,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::{Game, Move};

    /// Plays random games on both boards at once and compares them after
    /// every move. The quick board is only worth having if it is the same game.
    #[test]
    fn the_quick_board_agrees_with_the_careful_one_through_random_games() {
        for (seed, lines) in [(1, 5), (2, 7), (3, 9), (4, 9), (5, 13)] {
            let mut chance = Chance::new(seed);
            let mut careful = Game::new(lines, 0);
            let mut quick = Playout::new(careful.board());
            for _ in 0..lines * lines * 2 {
                let colour = number(careful.turn());
                let legal: Vec<usize> = (0..careful.board().size())
                    .filter(|&point| quick.legal(quick.inside(point), colour))
                    .collect();
                for point in 0..careful.board().size() {
                    let allowed = careful.board().clone().place(point, careful.turn()).is_ok();
                    let known = legal.contains(&point);
                    let ko = careful.board().at(point).is_none()
                        && quick.inside(point) == quick.ko as usize;
                    assert_eq!(known, allowed && !ko, "point {point}");
                }
                let open: Vec<usize> = legal
                    .into_iter()
                    .filter(|&point| careful.allows(point).is_ok())
                    .collect();
                if open.is_empty() {
                    break;
                }
                let point = open[chance.below(open.len())];
                careful.play(Move::Play(point)).expect("legal on both");
                quick.play(quick.inside(point), colour);
                for point in 0..careful.board().size() {
                    let there = quick.colour[quick.inside(point)];
                    assert_eq!(careful.board().at(point).map_or(0, number), there);
                    if careful.board().at(point).is_some() {
                        let (_, liberties) = careful.board().chain(point);
                        let one = quick.last_liberty(quick.inside(point)).is_some();
                        assert_eq!(one, liberties == 1, "liberties at {point}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_finished_random_game_leaves_every_point_held() {
        let mut chance = Chance::new(9);
        for manner in [Manner::Plain, Manner::Careful] {
            for _ in 0..20 {
                let mut quick = Playout::new(&Board::new(9));
                quick.finish(1, manner, &mut chance, |_, _| {});
                let open = (0..81)
                    .filter(|&point| quick.holder(quick.inside(point)) == EMPTY)
                    .count();
                assert_eq!(open, 0);
            }
        }
    }

    fn drawn(rows: &[&str]) -> Playout {
        let mut board = Board::new(rows.len());
        for (row, line) in rows.iter().enumerate() {
            for (column, mark) in line.chars().enumerate() {
                let stone = match mark {
                    'x' => Some(Stone::Black),
                    'o' => Some(Stone::White),
                    _ => None,
                };
                board.set(row * rows.len() + column, stone);
            }
        }
        Playout::new(&board)
    }

    #[test]
    fn a_ladder_runs_to_the_edge_and_stops_at_a_stone_in_its_way() {
        let open = [
            ".........",
            "...x.....",
            "..xo.....",
            "..x......",
            ".........",
            ".........",
            ".........",
            ".........",
            ".........",
        ];
        let quick = drawn(&open);
        let caught = quick.ladder(quick.inside(21), &mut 400);
        assert_eq!(caught.map(|at| quick.outside(at)), Some(22));
        let mut broken = open;
        broken[6] = "......oo.";
        let quick = drawn(&broken);
        assert_eq!(quick.ladder(quick.inside(21), &mut 400), None);
    }

    #[test]
    fn a_stone_that_would_be_taken_at_once_is_seen_to_be() {
        let quick = drawn(&[".o.x.", "o..x.", "...x.", "xxxx.", "....."]);
        assert_eq!(
            quick.exposed(quick.inside(0), 1),
            Some(1),
            "no liberty at all"
        );
        assert_eq!(
            quick.exposed(quick.inside(0), 2),
            None,
            "a safe place for White"
        );
        let quick = drawn(&["..o..", "xxo..", "ooo..", ".....", "....."]);
        assert_eq!(quick.exposed(quick.inside(0), 1), Some(3));
        assert_eq!(quick.exposed(quick.inside(1), 1), Some(3));
    }

    #[test]
    fn a_point_number_survives_the_trip_to_the_quick_board() {
        for lines in [9, 13, 19] {
            let quick = Playout::new(&Board::new(lines));
            for point in 0..lines * lines {
                assert_eq!(quick.outside(quick.inside(point)), point);
            }
        }
    }
}
