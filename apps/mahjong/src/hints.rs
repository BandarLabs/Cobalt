//! Finding a pair to point at, and whether the game can still be won.
use crate::board::Game;
use crate::shapes::Shape;
use kobo_pieces::Kind;
use std::collections::HashSet;

/// How many positions to look at before answering without being certain. A
/// reader gets through these in the time it takes to draw the answer.
const BUDGET: usize = 1_200;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Outlook {
    /// A way to clear the table was found, and it starts with this pair.
    Open,
    /// Every way was tried and none clears the table.
    Lost,
    /// The search was too long to finish.
    Unsure,
}

struct Search<'a> {
    shape: &'a Shape,
    kinds: &'a [Kind],
    seen: HashSet<Vec<bool>>,
    looked: usize,
    /// The way that was found, last pair first.
    line: Vec<Pair>,
}

type Pair = (usize, usize);

impl Search<'_> {
    /// The pairs that can be taken, best first. When every tile left with
    /// one face is free they can only go together and taking them blocks
    /// nothing, so that is the one answer and nothing else need be tried.
    fn pairs(&self, on: &[bool]) -> Vec<Pair> {
        let free = self.shape.free(on);
        let mut pairs = Vec::new();
        for (at, &a) in free.iter().enumerate() {
            let same = |tile: &usize| self.kinds[*tile] == self.kinds[a];
            if free[..at].iter().any(same) {
                continue;
            }
            let alike: Vec<usize> = free[at..].iter().copied().filter(same).collect();
            if alike.len() < 2 {
                continue;
            }
            let left = (0..on.len()).filter(|tile| on[*tile] && same(tile)).count();
            if left == alike.len() {
                return vec![(alike[0], alike[1])];
            }
            for (at, &a) in alike.iter().enumerate() {
                for &b in &alike[at + 1..] {
                    let mut next = on.to_vec();
                    next[a] = false;
                    next[b] = false;
                    pairs.push((self.shape.free(&next).len(), (a, b)));
                }
            }
        }
        // What frees the most tiles is tried first.
        pairs.sort_by_key(|&(freed, pair)| (std::cmp::Reverse(freed), pair));
        pairs.into_iter().map(|(_, pair)| pair).collect()
    }

    /// Whether the table can be cleared from here. `None` is out of budget.
    fn clears(&mut self, on: &[bool]) -> Option<bool> {
        if !on.contains(&true) {
            return Some(true);
        }
        if !self.seen.insert(on.to_vec()) {
            return Some(false);
        }
        self.looked += 1;
        if self.looked > BUDGET {
            return None;
        }
        for (a, b) in self.pairs(on) {
            let mut next = on.to_vec();
            next[a] = false;
            next[b] = false;
            if self.clears(&next)? {
                self.line.push((a, b));
                return Some(true);
            }
        }
        Some(false)
    }
}

impl Game {
    /// What is left of a way to clear the table, or `None` when it no longer
    /// does. It is played out here, so what comes back is certain to work,
    /// even when the line was found for another game.
    fn rest_of(&self, line: &[Pair]) -> Option<Vec<Pair>> {
        let mut ahead = self.on.clone();
        let tiles = ahead.len();
        if line.iter().any(|&(a, b)| a.max(b) >= tiles) {
            return None;
        }
        let mut rest = Vec::new();
        for &(a, b) in line {
            if !ahead[a] && !ahead[b] {
                continue;
            }
            let free = |tile| self.shape().is_free(&ahead, tile);
            if self.kinds[a] != self.kinds[b] || !free(a) || !free(b) {
                return None;
            }
            ahead[a] = false;
            ahead[b] = false;
            rest.push((a, b));
        }
        (!ahead.contains(&true) && !rest.is_empty()).then_some(rest)
    }

    /// A pair to take and what is known about where it leads, or `None` when
    /// there is no pair.
    ///
    /// `line` is the way to win the last hint found. It is followed for as
    /// long as it holds, because a fresh search from the next position could
    /// run out before finding it again and send the player astray. Before
    /// anything has been found there is the order the deal was built in,
    /// which still holds if every pair so far was one of its own. The line
    /// keeps the pairs already taken, so that it also holds after Undo.
    pub fn hint(&self, line: &mut Vec<Pair>) -> Option<(Pair, Outlook)> {
        let known = self.rest_of(line).or_else(|| self.rest_of(&self.order));
        if let Some(rest) = known {
            return Some((rest[0], Outlook::Open));
        }
        let mut search = Search {
            shape: self.shape(),
            kinds: &self.kinds,
            seen: HashSet::new(),
            looked: 0,
            line: Vec::new(),
        };
        let first = *search.pairs(&self.on).first()?;
        let outlook = match search.clears(&self.on) {
            Some(true) => {
                search.line.reverse();
                *line = search.line;
                return Some((line[0], Outlook::Open));
            }
            Some(false) => Outlook::Lost,
            None => Outlook::Unsure,
        };
        Some((first, outlook))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::Step;

    /// Follows the hints to the end and says whether that cleared the table.
    /// A promise once made has to be kept at every step after it.
    fn follow(mut game: Game) -> bool {
        let mut line = Vec::new();
        let mut promised = false;
        while let Some(((a, b), outlook)) = game.hint(&mut line) {
            assert!(!promised || outlook == Outlook::Open);
            promised |= outlook == Outlook::Open;
            assert!(game.play(Step::Pair(a, b)));
        }
        assert!(!promised || game.won());
        promised
    }

    /// Plays without thinking, a different way for every deal.
    fn careless(layout: usize, number: u32, pairs: usize) -> Game {
        let mut game = Game::new(layout, number);
        for turn in 0..pairs {
            let free = game.free();
            let from = (number as usize * 7 + turn * 5) % free.len();
            let pair = (0..free.len()).find_map(|step| {
                let a = free[(from + step) % free.len()];
                let b = free.iter().find(|&&b| game.can(a, b))?;
                Some(Step::Pair(a, *b))
            });
            let Some(pair) = pair else {
                break;
            };
            assert!(game.play(pair));
        }
        game
    }

    #[test]
    fn following_the_hints_clears_every_fresh_deal() {
        for layout in 0..6 {
            for number in 1..=20 {
                assert!(follow(Game::new(layout, number)), "{layout} {number}");
            }
        }
    }

    #[test]
    fn a_win_said_to_be_open_after_careless_play_is_there_to_the_end() {
        let mut open = 0;
        for layout in 0..6 {
            for number in 1..=6 {
                let pairs = 4 + number as usize * 4;
                open += usize::from(follow(careless(layout, number, pairs)));
            }
        }
        assert!(open >= 12, "{open} of 36 were still open");
    }

    #[test]
    fn a_hint_still_leads_to_a_win_after_undo_and_in_another_game() {
        let mut line = Vec::new();
        let mut found = 0;
        for number in 1..=6 {
            // A line of our own finding, not the order of the deal.
            let mut game = careless(5, number, 24);
            game.order.clear();
            let Some(((a, b), Outlook::Open)) = game.hint(&mut line) else {
                continue;
            };
            found += 1;
            assert!(game.play(Step::Pair(a, b)));
            assert!(game.undo());
            assert_eq!(game.hint(&mut line), Some(((a, b), Outlook::Open)));
            // The smallest layout has fewer tiles than the line speaks of.
            let mut other = Game::new(0, number);
            while let Some(((a, b), outlook)) = other.hint(&mut line) {
                assert_eq!(outlook, Outlook::Open);
                assert!(other.play(Step::Pair(a, b)));
            }
            assert!(other.won());
        }
        assert!(found > 0);
    }

    #[test]
    fn a_shuffled_table_can_be_cleared_by_the_hints() {
        for layout in 0..6 {
            let mut game = careless(layout, 3, 30);
            if game.left() > 8 && game.play(Step::Shuffle) {
                assert!(follow(game), "{layout}");
            }
        }
    }

    #[test]
    fn a_table_with_nothing_to_take_has_no_hint() {
        let mut game = Game::new(0, 1);
        game.on.fill(false);
        assert_eq!(game.hint(&mut Vec::new()), None);
    }

    #[test]
    fn a_game_that_is_lost_is_said_to_be_lost() {
        // Taking any two of four needed in another order loses many games.
        // Play badly from many deals until one is lost with pairs still left.
        let mut found = false;
        for number in 1..=40 {
            let mut game = Game::new(4, number);
            while let Some((pair, outlook)) = game.hint(&mut Vec::new()) {
                if outlook == Outlook::Lost {
                    found = true;
                    break;
                }
                let free = game.free();
                let bad = free.iter().rev().find_map(|&a| {
                    let b = free.iter().find(|&&b| game.can(a, b))?;
                    Some((a, *b))
                });
                let (a, b) = bad.unwrap_or(pair);
                assert!(game.play(Step::Pair(a, b)));
            }
            if found {
                break;
            }
        }
        assert!(found);
    }
}
