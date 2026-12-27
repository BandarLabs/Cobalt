//! Which move is worth showing, and whether there is one left.
//!
//! A hint looks one move ahead. It prefers what opens the table: a face-down
//! card turned up, a column emptied, a card sent home. It does not play the
//! game out, so it can point at a move that leads nowhere, and the rules page
//! says so.
use crate::rules::{Place, Step, Table, Variant};

impl Table {
    /// Every legal move of cards, with one empty column standing for all.
    fn moves(&self) -> Vec<Step> {
        let mut moves = Vec::new();
        let sources = (0..self.columns.len())
            .map(Place::Column)
            .chain((0..4).map(Place::Cell))
            .chain([Place::Waste]);
        for from in sources {
            let most = match from {
                Place::Column(at) if !self.columns[at].is_empty() => self.longest(at),
                Place::Column(_) => 0,
                _ => 1,
            };
            for count in 1..=most {
                let mut gap = false;
                for to in self.targets(from, count) {
                    if let Place::Column(at) = to {
                        if self.columns[at].is_empty() && std::mem::replace(&mut gap, true) {
                            continue;
                        }
                    }
                    moves.push(Step::Move { from, to, count });
                }
            }
        }
        moves
    }

    /// How much a move opens the table up. `None` for one that only shuffles
    /// cards about.
    fn worth(&self, step: Step) -> Option<i32> {
        let Step::Move { from, to, count } = step else {
            return None;
        };
        let cards = self.lift(from, count)?;
        let head = cards[0];
        let gap = matches!(to, Place::Column(at) if self.columns[at].is_empty());
        let (left, uncovers) = match from {
            Place::Column(at) => {
                let left = self.columns[at].len() - count;
                (left, left > 0 && self.down[at] == left)
            }
            _ => (1, false),
        };
        // Carrying a whole column to another gap changes nothing.
        if gap && left == 0 {
            return None;
        }
        let mut worth = 0;
        if uncovers {
            let at = if let Place::Column(at) = from { at } else { 0 };
            worth += 60 + 4 * i32::try_from(self.down[at]).unwrap_or(0);
        }
        if left == 0 && matches!(from, Place::Column(_)) {
            worth += 40;
        }
        let under = match from {
            Place::Column(at) if left > self.down[at] => self.columns[at].get(left - 1).copied(),
            _ => None,
        };
        // A card that goes home once this move clears the way to it.
        if under.is_some_and(|card| self.wanted_home(card)) {
            worth += 45;
        }
        match to {
            Place::Home(_) => worth += 70,
            Place::Cell(_) => worth -= 25,
            Place::Waste => return None,
            Place::Column(at) => match self.columns[at].last() {
                None => {
                    worth -= if self.variant.is_klondike() { 5 } else { 20 };
                }
                Some(top) => {
                    let settled = under.is_some_and(|card| {
                        card.rank() == head.rank() + 1
                            && (!self.variant.is_spider() || card.suit() == head.suit())
                    });
                    let matches = top.suit() == head.suit();
                    if settled && worth == 0 {
                        return None;
                    }
                    worth += match (self.variant.is_spider(), matches) {
                        (true, true) => 35,
                        (true, false) => {
                            // From one odd suit to another gains nothing.
                            let level = under.is_some_and(|card| card.rank() == head.rank() + 1);
                            if level && worth == 0 {
                                return None;
                            }
                            8
                        }
                        _ => 20,
                    };
                }
            },
        }
        if matches!(from, Place::Waste | Place::Cell(_)) && !matches!(to, Place::Cell(_)) {
            worth += 25;
        }
        Some(worth)
    }

    fn wanted_home(&self, card: kobo_pieces::Card) -> bool {
        !self.variant.is_spider() && self.home[usize::from(card.index() % 4)] + 1 == card.rank()
    }

    /// The move to point at, or `None` when there is nothing to do.
    pub fn hint(&self) -> Option<Step> {
        let best = self
            .moves()
            .into_iter()
            .filter_map(|step| Some((self.worth(step)?, step)))
            .max_by_key(|&(worth, _)| worth);
        match best {
            Some((worth, step)) if worth > 0 => Some(step),
            _ if self.can(Step::Turn) && self.stock_can_help() => Some(Step::Turn),
            Some((_, step)) => Some(step),
            None => None,
        }
    }

    /// Whether going on through the stock can bring a playable card. Always
    /// so in Spider, where a row changes every column.
    fn stock_can_help(&self) -> bool {
        self.variant.is_spider() || self.reachable().into_iter().any(|at| self.playable(at))
    }

    /// The places in the stock that turning it can bring to the top of the
    /// waste, now or on a later time through.
    fn reachable(&self) -> Vec<usize> {
        let mut at = Vec::new();
        let mut ahead = self.clone();
        for _ in 0..=2 * self.stock.len() + 2 {
            if ahead.turned > 0 && !at.contains(&(ahead.turned - 1)) {
                at.push(ahead.turned - 1);
            }
            if !ahead.step(Step::Turn) {
                break;
            }
        }
        at
    }

    fn playable(&self, at: usize) -> bool {
        let mut ahead = self.clone();
        ahead.turned = at + 1;
        !ahead.targets(Place::Waste, 1).is_empty()
    }

    /// Whether no legal move is left that changes anything.
    pub fn stuck(&self) -> bool {
        if self.won() {
            return false;
        }
        if self.moves().into_iter().any(|step| {
            // From gap to gap is legal for ever and gets nowhere.
            let Step::Move { from, to, count } = step else {
                return false;
            };
            match (from, to) {
                (Place::Column(a), Place::Column(b)) => {
                    self.columns[a].len() > count || !self.columns[b].is_empty()
                }
                _ => true,
            }
        }) {
            return false;
        }
        // In Klondike a card can still come back down from home.
        if (0..4).any(|at| !self.targets(Place::Home(at), 1).is_empty()) {
            return false;
        }
        match self.variant {
            Variant::FreeCell => true,
            Variant::KlondikeOne | Variant::KlondikeThree => !self.stock_can_help(),
            Variant::SpiderOne | Variant::SpiderTwo | Variant::SpiderFour => {
                // A row cannot be dealt over a gap, but if anything could
                // fill the gap it was counted as a move above.
                !self.can(Step::Turn)
            }
        }
    }

    /// The move a tap means when it can mean only one: the cards tapped have
    /// one place to go, or have none and the run they lie in has one. With a
    /// choice to make the cards are picked up instead.
    pub fn only_move(&self, from: Place, count: usize) -> Option<Step> {
        let whole = self.leaves_a_gap(from, count);
        let mut home = None;
        let mut onto = None;
        let mut gap = None;
        let mut cell = None;
        let mut choices = 0;
        for to in self.targets(from, count) {
            let kind = match to {
                Place::Home(_) => &mut home,
                Place::Column(at) if !self.columns[at].is_empty() => {
                    choices += usize::from(onto.is_some());
                    &mut onto
                }
                // Carrying a whole column to another gap changes nothing.
                Place::Column(_) if whole => continue,
                Place::Column(_) => &mut gap,
                Place::Cell(_) => &mut cell,
                Place::Waste => continue,
            };
            kind.get_or_insert(to);
        }
        // A gap or a cell is only of use to a card that fits nowhere else.
        let better = usize::from(home.is_some()) + usize::from(onto.is_some());
        choices += if better > 0 {
            better
        } else {
            usize::from(gap.is_some()) + usize::from(cell.is_some())
        };
        let to = home.or(onto).or(gap).or(cell)?;
        (choices == 1).then_some(Step::Move { from, to, count })
    }

    /// The one other part of a run that can go onto another column, when the
    /// part that was tapped can go nowhere.
    pub fn only_other_part(&self, from: Place) -> Option<Step> {
        let Place::Column(column) = from else {
            return None;
        };
        if self.columns[column].is_empty() {
            return None;
        }
        let mut found = (1..=self.longest(column)).flat_map(|count| {
            self.targets(from, count)
                .into_iter()
                .filter(|to| matches!(to, Place::Column(at) if !self.columns[*at].is_empty()))
                .map(move |to| Step::Move { from, to, count })
        });
        let step = found.next()?;
        found.next().is_none().then_some(step)
    }

    /// Where a card goes when the player has asked for one tap to be enough:
    /// home, then onto the longest column that takes it, then a gap, then a
    /// free cell.
    pub fn best_place(&self, from: Place, count: usize) -> Option<Place> {
        let head = *self.lift(from, count)?.first()?;
        let whole = self.leaves_a_gap(from, count);
        self.targets(from, count)
            .into_iter()
            .filter(|&to| !(whole && self.is_gap(to)))
            .max_by_key(|to| match to {
                Place::Home(_) => (4, 0),
                Place::Column(at) => match self.columns[*at].last() {
                    Some(top) if self.variant.is_spider() && top.suit() != head.suit() => {
                        (2, self.columns[*at].len())
                    }
                    Some(_) => (3, self.columns[*at].len()),
                    None => (1, 0),
                },
                Place::Cell(_) | Place::Waste => (0, 0),
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::Game;
    use kobo_pieces::Card;

    fn cards(text: &str) -> Vec<Card> {
        text.split_whitespace()
            .map(|word| {
                let rank = "A23456789TJQK".find(&word[..1]).unwrap();
                let suit = "CDHS".find(&word[1..]).unwrap();
                Card::from_index(u8::try_from(rank * 4 + suit).unwrap()).unwrap()
            })
            .collect()
    }

    fn table(variant: Variant, columns: &[&str]) -> Table {
        let mut table = Table::deal(variant, 1);
        table.stock.clear();
        table.columns = vec![Vec::new(); variant.columns()];
        table.down = vec![0; variant.columns()];
        for (column, text) in table.columns.iter_mut().zip(columns) {
            *column = cards(text);
        }
        table
    }

    #[test]
    fn a_hint_is_always_a_legal_move() {
        for variant in Variant::ALL {
            for number in 1..=6 {
                let mut game = Game::new(variant, number);
                for _ in 0..150 {
                    let Some(step) = game.table.hint() else {
                        break;
                    };
                    assert!(game.table.can(step), "{variant:?} {number} {step:?}");
                    game.play(step);
                }
            }
        }
    }

    #[test]
    fn a_hint_turns_up_a_card_before_it_tidies() {
        let mut table = table(Variant::KlondikeOne, &["5C 8S", "9H", "3D 2C", "4S"]);
        table.down[0] = 1;
        assert_eq!(
            table.hint(),
            Some(Step::Move {
                from: Place::Column(0),
                to: Place::Column(1),
                count: 1
            })
        );
    }

    #[test]
    fn a_table_with_nothing_left_to_do_is_stuck() {
        let mut table = table(
            Variant::KlondikeOne,
            &["KS", "KH", "9S", "9C", "9H", "9D", "5S"],
        );
        assert!(table.stuck());
        assert_eq!(table.hint(), None);
        table.stock = cards("2S 8H");
        assert!(!table.stuck(), "the eight of hearts can still be reached");
        assert_eq!(table.hint(), Some(Step::Turn));
        table.stock = cards("2S 2H");
        assert!(table.stuck());
    }

    #[test]
    fn a_full_freecell_table_is_stuck_and_an_open_cell_is_not() {
        let mut table = table(
            Variant::FreeCell,
            &["KS", "KH", "9S", "9C", "9H", "9D", "5S", "5C"],
        );
        table.cells = [4, 5, 6, 7].map(Card::from_index);
        assert!(table.stuck());
        table.cells[3] = None;
        assert!(!table.stuck());
    }

    #[test]
    fn a_tap_moves_a_card_only_when_it_has_one_place_to_go() {
        let mut table = table(
            Variant::FreeCell,
            &["2S", "3H", "3D", "KD QS", "6C", "9H 5D"],
        );
        let to = |table: &Table, from| match table.only_move(from, 1) {
            Some(Step::Move { to, .. }) => Some(to),
            _ => None,
        };
        assert_eq!(to(&table, Place::Column(0)), None, "two threes take it");
        assert_eq!(to(&table, Place::Column(5)), Some(Place::Column(4)));
        assert_eq!(to(&table, Place::Column(3)), None, "a gap or a cell");
        for column in 6..8 {
            table.columns[column] = cards("KS");
        }
        assert_eq!(to(&table, Place::Column(3)), Some(Place::Cell(0)));
        table.home[3] = 1;
        assert_eq!(to(&table, Place::Column(0)), None, "home or a three");
        table.columns[1].clear();
        table.columns[2].clear();
        assert_eq!(to(&table, Place::Column(0)), Some(Place::Home(3)));
    }

    #[test]
    fn a_tap_on_a_run_moves_the_part_that_fits() {
        let table = table(Variant::KlondikeOne, &["9C 8H 7S", "9S", "KD"]);
        assert_eq!(table.only_move(Place::Column(0), 1), None);
        assert_eq!(
            table.only_other_part(Place::Column(0)),
            Some(Step::Move {
                from: Place::Column(0),
                to: Place::Column(1),
                count: 2
            })
        );
        assert_eq!(table.only_other_part(Place::Column(2)), None);
        assert_eq!(table.only_other_part(Place::Column(5)), None);
    }

    #[test]
    fn one_tap_sends_a_card_home_first_and_never_from_gap_to_gap() {
        let mut table = table(Variant::FreeCell, &["AS", "2H", "KD"]);
        assert_eq!(table.best_place(Place::Column(0), 1), Some(Place::Home(3)));
        assert_eq!(
            table.best_place(Place::Column(2), 1),
            Some(Place::Cell(0)),
            "a king alone in its column has only a cell to go to"
        );
        table.home[3] = 1;
        table.columns[0].clear();
        assert_eq!(table.best_place(Place::Cell(0), 1), None);
    }
}
