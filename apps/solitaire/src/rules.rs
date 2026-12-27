//! The table and the rules of the three games.
//!
//! A game is its deal and the steps played on it, and nothing else. Undo and
//! reopening both deal the cards again and play the steps back, so there is
//! one way to reach a position and no limit on how far back a player can go.
use kobo_pieces::{Card, Suit};

/// The steps one game may take. Far beyond any real game; it keeps a saved
/// game inside the room a record has.
pub const MOST_STEPS: usize = 20_000;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Variant {
    KlondikeOne,
    KlondikeThree,
    FreeCell,
    SpiderOne,
    SpiderTwo,
    SpiderFour,
}

impl Variant {
    pub const ALL: [Self; 6] = [
        Self::KlondikeOne,
        Self::KlondikeThree,
        Self::FreeCell,
        Self::SpiderOne,
        Self::SpiderTwo,
        Self::SpiderFour,
    ];

    pub const fn is_spider(self) -> bool {
        matches!(self, Self::SpiderOne | Self::SpiderTwo | Self::SpiderFour)
    }

    pub const fn is_klondike(self) -> bool {
        matches!(self, Self::KlondikeOne | Self::KlondikeThree)
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::KlondikeOne | Self::KlondikeThree => "Klondike",
            Self::FreeCell => "FreeCell",
            Self::SpiderOne | Self::SpiderTwo | Self::SpiderFour => "Spider",
        }
    }

    /// What tells this version of the game from the others, if there are any.
    pub const fn detail(self) -> &'static str {
        match self {
            Self::KlondikeOne => "one card at a time",
            Self::KlondikeThree => "three cards at a time",
            Self::FreeCell => "",
            Self::SpiderOne => "one suit",
            Self::SpiderTwo => "two suits",
            Self::SpiderFour => "four suits",
        }
    }

    /// The name it is saved under.
    pub const fn key(self) -> &'static str {
        match self {
            Self::KlondikeOne => "klondike-one",
            Self::KlondikeThree => "klondike-three",
            Self::FreeCell => "freecell",
            Self::SpiderOne => "spider-one",
            Self::SpiderTwo => "spider-two",
            Self::SpiderFour => "spider-four",
        }
    }

    pub const fn columns(self) -> usize {
        match self {
            Self::KlondikeOne | Self::KlondikeThree => 7,
            Self::FreeCell => 8,
            Self::SpiderOne | Self::SpiderTwo | Self::SpiderFour => 10,
        }
    }

    const fn turns(self) -> usize {
        if matches!(self, Self::KlondikeThree) {
            3
        } else {
            1
        }
    }
}

/// A place on the table.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Place {
    Column(usize),
    Cell(usize),
    Waste,
    /// Where a suit is built up from its ace, by the suit's place in the pack.
    Home(usize),
}

impl Place {
    fn letter(self) -> char {
        let from = |first: u8, at: usize| char::from(first + u8::try_from(at).unwrap_or(0));
        match self {
            Self::Column(at) => from(b'a', at),
            Self::Cell(at) => from(b'w', at),
            Self::Waste => 'W',
            Self::Home(at) => from(b'A', at),
        }
    }

    fn read(letter: char) -> Option<Self> {
        let at = |first: char| (letter as usize) - (first as usize);
        Some(match letter {
            'a'..='j' => Self::Column(at('a')),
            'w'..='z' => Self::Cell(at('w')),
            'W' => Self::Waste,
            'A'..='D' => Self::Home(at('A')),
            _ => return None,
        })
    }
}

/// One thing done to the table.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Step {
    /// Turns cards from the stock, or deals a row in Spider, or picks the
    /// waste up to go through it again.
    Turn,
    Move {
        from: Place,
        to: Place,
        count: usize,
    },
}

impl Step {
    /// Three characters: from, to, and how many in base 36.
    pub fn write(self, out: &mut String) {
        match self {
            Self::Turn => out.push_str("ss1"),
            Self::Move { from, to, count } => {
                out.push(from.letter());
                out.push(to.letter());
                let count = u32::try_from(count).unwrap_or(0);
                out.push(char::from_digit(count, 36).unwrap_or('0'));
            }
        }
    }

    pub fn read(text: &str) -> Option<Self> {
        if text == "ss1" {
            return Some(Self::Turn);
        }
        let mut letters = text.chars();
        let from = Place::read(letters.next()?)?;
        let to = Place::read(letters.next()?)?;
        let count = letters.next()?.to_digit(36)? as usize;
        (letters.next().is_none() && count > 0).then_some(Self::Move { from, to, count })
    }
}

/// The order the home places are laid out in, black and red by turns.
pub const HOMES: [Suit; 4] = [Suit::Spades, Suit::Hearts, Suit::Clubs, Suit::Diamonds];

fn suit_place(suit: Suit) -> usize {
    Suit::ALL
        .iter()
        .position(|&other| other == suit)
        .unwrap_or(0)
}

/// Whether `below` may lie on `above` where colours take turns.
fn alternates(above: Card, below: Card) -> bool {
    above.rank() == below.rank() + 1 && above.suit().is_red() != below.suit().is_red()
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Table {
    pub variant: Variant,
    pub columns: Vec<Vec<Card>>,
    /// How many cards at the top of each column are still face down.
    pub down: Vec<usize>,
    pub cells: [Option<Card>; 4],
    /// The stock and the waste in one row: the first `turned` have been
    /// turned over, and the last of those is the one that can be played.
    pub stock: Vec<Card>,
    pub turned: usize,
    /// How many of each suit are home.
    pub home: [u8; 4],
    /// The suits of the runs completed in Spider.
    pub runs: Vec<Suit>,
}

impl Table {
    pub fn deal(variant: Variant, number: u32) -> Self {
        let cards = variant.cards(number);
        let count = variant.columns();
        let mut columns = vec![Vec::new(); count];
        let mut cards = cards.into_iter();
        let mut stock = Vec::new();
        match variant {
            Variant::KlondikeOne | Variant::KlondikeThree => {
                for row in 0..count {
                    for column in &mut columns[row..] {
                        column.extend(cards.next());
                    }
                }
                stock.extend(cards);
            }
            Variant::FreeCell => {
                for (at, card) in cards.enumerate() {
                    columns[at % count].push(card);
                }
            }
            Variant::SpiderOne | Variant::SpiderTwo | Variant::SpiderFour => {
                for at in 0..54 {
                    columns[at % count].extend(cards.next());
                }
                stock.extend(cards);
            }
        }
        let down = columns
            .iter()
            .map(|column| {
                if variant == Variant::FreeCell {
                    0
                } else {
                    column.len().saturating_sub(1)
                }
            })
            .collect();
        Self {
            variant,
            columns,
            down,
            cells: [None; 4],
            stock,
            turned: 0,
            home: [0; 4],
            runs: Vec::new(),
        }
    }

    pub fn won(&self) -> bool {
        self.runs.len() == 8 || self.home == [13; 4]
    }

    /// Rows still to deal in Spider.
    pub fn rows_left(&self) -> usize {
        self.stock.len() / 10
    }

    pub fn free_cells(&self) -> usize {
        self.cells.iter().filter(|cell| cell.is_none()).count()
    }

    /// The cards that would be picked up, or `None` when they cannot be.
    pub fn lift(&self, from: Place, count: usize) -> Option<&[Card]> {
        let cards = match from {
            Place::Column(at) => {
                let column = self.columns.get(at)?;
                let up = column.len() - self.down[at];
                if count > up {
                    return None;
                }
                &column[column.len() - count..]
            }
            Place::Cell(at) => self.cells.get(at)?.as_slice(),
            Place::Waste => self.stock.get(self.turned.checked_sub(1)?..self.turned)?,
            // A card may come back down in Klondike, to catch another one.
            Place::Home(at) => {
                let rank = self.home.get(at)?.checked_sub(1)?;
                if !self.variant.is_klondike() {
                    return None;
                }
                return (count == 1).then(|| home_card(at, rank)).flatten();
            }
        };
        let joined = cards.windows(2).all(|pair| self.joins(pair[0], pair[1]));
        (count > 0 && cards.len() == count && joined).then_some(cards)
    }

    /// Whether two cards may be moved together.
    fn joins(&self, above: Card, below: Card) -> bool {
        if self.variant.is_spider() {
            above.rank() == below.rank() + 1 && above.suit() == below.suit()
        } else {
            alternates(above, below)
        }
    }

    /// The longest run at the foot of a column that can be picked up.
    pub fn longest(&self, column: usize) -> usize {
        let up = self.columns[column].len() - self.down[column];
        (1..=up)
            .take_while(|&count| self.lift(Place::Column(column), count).is_some())
            .last()
            .unwrap_or(0)
    }

    /// How many cards the free cells and columns let through at once. The
    /// rule book moves one card at a time; this is what that comes to.
    pub fn carries(&self, to: Place) -> usize {
        if self.variant != Variant::FreeCell {
            return usize::MAX;
        }
        let empty = self
            .columns
            .iter()
            .enumerate()
            .filter(|(at, column)| column.is_empty() && to != Place::Column(*at))
            .count();
        (self.free_cells() + 1) << empty
    }

    pub fn can(&self, step: Step) -> bool {
        match step {
            Step::Turn => {
                !self.stock.is_empty()
                    && (!self.variant.is_spider() || self.columns.iter().all(|c| !c.is_empty()))
            }
            Step::Move { from, to, count } => {
                from != to
                    && self
                        .lift(from, count)
                        .is_some_and(|cards| self.takes(to, cards))
            }
        }
    }

    fn takes(&self, to: Place, cards: &[Card]) -> bool {
        let first = cards[0];
        match to {
            Place::Home(at) => {
                !self.variant.is_spider()
                    && cards.len() == 1
                    && suit_place(first.suit()) == at
                    && self.home[at] + 1 == first.rank()
            }
            Place::Cell(at) => {
                self.variant == Variant::FreeCell
                    && cards.len() == 1
                    && self.cells.get(at).is_some_and(Option::is_none)
            }
            Place::Waste => false,
            Place::Column(at) => {
                let Some(column) = self.columns.get(at) else {
                    return false;
                };
                cards.len() <= self.carries(to)
                    && match column.last() {
                        None => !self.variant.is_klondike() || first.rank() == 13,
                        Some(top) if self.variant.is_spider() => top.rank() == first.rank() + 1,
                        Some(&top) => alternates(top, first),
                    }
            }
        }
    }

    /// Does a step, or nothing when it is against the rules.
    pub fn step(&mut self, step: Step) -> bool {
        if !self.can(step) {
            return false;
        }
        match step {
            Step::Turn if self.variant.is_spider() => {
                let row: Vec<Card> = self.stock.drain(..self.columns.len()).collect();
                for (column, card) in self.columns.iter_mut().zip(row) {
                    column.push(card);
                }
                for column in 0..self.columns.len() {
                    self.settle(column);
                }
            }
            Step::Turn => {
                self.turned = if self.turned == self.stock.len() {
                    0
                } else {
                    (self.turned + self.variant.turns()).min(self.stock.len())
                };
            }
            Step::Move { from, to, count } => {
                let cards = match from {
                    Place::Column(at) => {
                        let column = &mut self.columns[at];
                        column.split_off(column.len() - count)
                    }
                    Place::Cell(at) => self.cells[at].take().into_iter().collect(),
                    Place::Waste => {
                        self.turned -= 1;
                        vec![self.stock.remove(self.turned)]
                    }
                    Place::Home(at) => {
                        self.home[at] -= 1;
                        home_card(at, self.home[at]).unwrap_or_default().to_vec()
                    }
                };
                match to {
                    Place::Column(at) => {
                        self.columns[at].extend(cards);
                        self.settle(at);
                    }
                    Place::Cell(at) => self.cells[at] = cards.first().copied(),
                    Place::Home(at) => self.home[at] += 1,
                    Place::Waste => {}
                }
                if let Place::Column(at) = from {
                    self.settle(at);
                }
            }
        }
        true
    }

    /// Takes a finished run off a column in Spider, then turns up the card
    /// left at its foot if that was face down.
    fn settle(&mut self, at: usize) {
        if self.variant.is_spider()
            && self.columns[at].len() - self.down[at] >= 13
            && self
                .lift(Place::Column(at), 13)
                .is_some_and(|run| run[0].rank() == 13)
        {
            let column = &mut self.columns[at];
            let run = column.split_off(column.len() - 13);
            self.runs.push(run[0].suit());
        }
        let left = self.columns[at].len();
        if left > 0 && self.down[at] == left {
            self.down[at] -= 1;
        }
    }

    pub fn is_gap(&self, place: Place) -> bool {
        matches!(place, Place::Column(at) if self.columns[at].is_empty())
    }

    /// Whether these are all the cards of a column, so that carrying them to
    /// a gap would change nothing.
    pub fn leaves_a_gap(&self, from: Place, count: usize) -> bool {
        matches!(from, Place::Column(at) if self.columns[at].len() == count)
    }

    /// Every place the cards in hand can go. One free cell stands for all of
    /// them, and one empty column does not, since a player may mind which.
    pub fn targets(&self, from: Place, count: usize) -> Vec<Place> {
        let cell = self.cells.iter().position(Option::is_none);
        let cell = cell.filter(|_| !matches!(from, Place::Cell(_)));
        (0..self.columns.len())
            .map(Place::Column)
            .chain((0..4).map(Place::Home))
            .chain(cell.map(Place::Cell))
            .filter(|&to| self.can(Step::Move { from, to, count }))
            .collect()
    }

    /// The home place a single card can go to now.
    pub fn home_for(&self, from: Place) -> Option<Place> {
        let card = self.lift(from, 1)?[0];
        let to = Place::Home(suit_place(card.suit()));
        (from != to && self.can(Step::Move { from, to, count: 1 })).then_some(to)
    }

    /// Whether no card left in play could still need this one under it.
    fn safe(&self, card: Card) -> bool {
        card.rank() <= 2
            || Suit::ALL
                .iter()
                .enumerate()
                .filter(|(_, suit)| suit.is_red() != card.suit().is_red())
                .all(|(at, _)| self.home[at] + 1 >= card.rank())
    }

    /// The next card that can be sent home. With `safe`, only one that is of
    /// no more use on the table, and never from the waste, because taking a
    /// card there changes which ones turn up next.
    pub fn next_home(&self, safe: bool) -> Option<Step> {
        let waste = (!safe).then_some(Place::Waste);
        (0..self.columns.len())
            .map(Place::Column)
            .chain((0..4).map(Place::Cell))
            .chain(waste)
            .find_map(|from| {
                let to = self.home_for(from)?;
                let card = self.lift(from, 1)?[0];
                (!safe || self.safe(card)).then_some(Step::Move { from, to, count: 1 })
            })
    }
}

/// The card on top of a home place, as a slice, so it can be lifted like any
/// other. The faces are fixed, so one table of them serves every game.
fn home_card(suit: usize, rank: u8) -> Option<&'static [Card]> {
    static CARDS: std::sync::OnceLock<Vec<Card>> = std::sync::OnceLock::new();
    let cards = CARDS.get_or_init(|| (0..52).filter_map(Card::from_index).collect());
    let at = usize::from(rank) * 4 + suit;
    cards.get(at..=at)
}

/// A deal and what has been played on it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Game {
    pub number: u32,
    pub table: Table,
    /// Each step, and whether it followed by itself from the one before.
    steps: Vec<(Step, bool)>,
}

impl Game {
    pub fn new(variant: Variant, number: u32) -> Self {
        Self {
            number,
            table: Table::deal(variant, number),
            steps: Vec::new(),
        }
    }

    pub const fn variant(&self) -> Variant {
        self.table.variant
    }

    /// How many moves the player has made.
    pub fn moves(&self) -> usize {
        self.steps.iter().filter(|(_, follows)| !follows).count()
    }

    pub fn full(&self) -> bool {
        self.steps.len() >= MOST_STEPS
    }

    pub fn play(&mut self, step: Step) -> bool {
        self.add(step, false)
    }

    fn add(&mut self, step: Step, follows: bool) -> bool {
        let done = !self.full() && self.table.step(step);
        if done {
            self.steps.push((step, follows));
        }
        done
    }

    /// Sends home what the last step set free.
    pub fn follow(&mut self) {
        while let Some(step) = self.table.next_home(true) {
            if !self.add(step, true) {
                break;
            }
        }
    }

    /// Sends home every card that can go, as one move. Once every card is
    /// face up it also goes through the stock, if that finishes the game.
    pub fn send_home(&mut self) -> bool {
        let before = self.steps.len();
        while let Some(step) = self.table.next_home(false) {
            if !self.add(step, self.steps.len() > before) {
                break;
            }
        }
        if self.variant().is_klondike() && self.table.down.iter().all(|&down| down == 0) {
            let mut ahead = self.clone();
            let mut idle = 0;
            while !ahead.table.won() && idle <= 2 * ahead.table.stock.len() {
                let step = ahead.table.next_home(false).unwrap_or(Step::Turn);
                idle = if step == Step::Turn { idle + 1 } else { 0 };
                if !ahead.add(step, ahead.steps.len() > before) {
                    break;
                }
            }
            if ahead.table.won() {
                *self = ahead;
            }
        }
        self.steps.len() > before
    }

    /// Takes back the last move and whatever followed from it.
    pub fn undo(&mut self) -> bool {
        let Some(last) = self.steps.iter().rposition(|(_, follows)| !follows) else {
            return false;
        };
        let steps: Vec<_> = self.steps.drain(..).take(last).collect();
        *self = Self::new(self.variant(), self.number);
        for (step, follows) in steps {
            self.add(step, follows);
        }
        true
    }

    /// The steps as text: three characters each, with a `+` before those
    /// that followed by themselves.
    pub fn write_steps(&self) -> String {
        let mut out = String::with_capacity(self.steps.len() * 3);
        for (step, follows) in &self.steps {
            if *follows {
                out.push('+');
            }
            step.write(&mut out);
        }
        out
    }

    /// Plays saved steps on a fresh deal. `None` when one is not a legal
    /// step, which means the record is damaged or belongs to another deal.
    pub fn read(variant: Variant, number: u32, steps: &str) -> Option<Self> {
        let mut game = Self::new(variant, number);
        let mut rest = steps;
        while !rest.is_empty() {
            let after = rest.strip_prefix('+');
            let from = after.unwrap_or(rest);
            let step = Step::read(from.get(..3)?)?;
            if !game.add(step, after.is_some()) {
                return None;
            }
            rest = &from[3..];
        }
        Some(game)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SOLVED: &str = include_str!("../assets/solved.txt");

    fn card(text: &str) -> Card {
        let (rank, suit) = text.split_at(text.len() - 1);
        let rank = "A23456789TJQK".find(rank).unwrap();
        let suit = "CDHS".find(suit).unwrap();
        Card::from_index(u8::try_from(rank * 4 + suit).unwrap()).unwrap()
    }

    fn cards(text: &str) -> Vec<Card> {
        text.split_whitespace().map(card).collect()
    }

    fn empty(variant: Variant) -> Table {
        let mut table = Table::deal(variant, 1);
        table.columns = vec![Vec::new(); variant.columns()];
        table.down = vec![0; variant.columns()];
        table.stock.clear();
        table
    }

    const fn to_column(from: usize, to: usize, count: usize) -> Step {
        Step::Move {
            from: Place::Column(from),
            to: Place::Column(to),
            count,
        }
    }

    #[test]
    fn deals_the_solver_won_are_won_by_the_same_moves_here() {
        let mut games = 0;
        for line in SOLVED.lines().filter(|line| !line.starts_with('#')) {
            let mut words = line.split(' ');
            let mut word = || words.next().unwrap();
            let key = word();
            let variant = *Variant::ALL.iter().find(|v| v.key() == key).unwrap();
            let number = word().parse().unwrap();
            let game = Game::read(variant, number, word())
                .unwrap_or_else(|| panic!("{key} {number} has an illegal move"));
            assert!(game.table.won(), "{key} {number}");
            games += 1;
        }
        assert!(games >= 12, "{games}");
    }

    #[test]
    fn each_game_starts_with_the_right_columns() {
        let shape = |variant| {
            let table = Table::deal(variant, 1);
            let sizes: Vec<_> = table.columns.iter().map(Vec::len).collect();
            (sizes, table.down.clone(), table.stock.len())
        };
        assert_eq!(
            shape(Variant::KlondikeThree),
            (vec![1, 2, 3, 4, 5, 6, 7], vec![0, 1, 2, 3, 4, 5, 6], 24)
        );
        assert_eq!(
            shape(Variant::FreeCell),
            (vec![7, 7, 7, 7, 6, 6, 6, 6], vec![0; 8], 0)
        );
        assert_eq!(
            shape(Variant::SpiderTwo),
            (
                vec![6, 6, 6, 6, 5, 5, 5, 5, 5, 5],
                vec![5, 5, 5, 5, 4, 4, 4, 4, 4, 4],
                50
            )
        );
    }

    #[test]
    fn klondike_builds_down_in_alternate_colours_and_keeps_gaps_for_kings() {
        let mut table = empty(Variant::KlondikeOne);
        table.columns[0] = cards("KS QH");
        table.columns[1] = cards("QS JD");
        table.columns[2] = cards("JC");
        assert!(table.can(to_column(2, 0, 1)), "black jack on red queen");
        assert!(!table.can(to_column(1, 0, 1)), "red jack on red queen");
        assert!(!table.can(to_column(2, 3, 1)), "a jack into a gap");
        assert!(table.can(to_column(0, 3, 2)), "a king into a gap");
        assert!(table.step(to_column(2, 0, 1)));
        assert_eq!(table.columns[0], cards("KS QH JC"));
    }

    #[test]
    fn a_face_down_card_turns_up_when_it_is_uncovered_and_not_before() {
        let mut table = empty(Variant::KlondikeOne);
        table.columns[0] = cards("5C 9D 8S");
        table.down[0] = 1;
        table.columns[1] = cards("9H");
        table.columns[2] = cards("TC");
        assert!(table.lift(Place::Column(0), 3).is_none());
        assert!(table.step(to_column(0, 1, 1)));
        assert_eq!(table.down[0], 1);
        assert!(table.step(to_column(0, 2, 1)));
        assert_eq!((table.down[0], table.columns[0].len()), (0, 1));
    }

    #[test]
    fn three_cards_turn_at_a_time_and_the_waste_goes_round_for_ever() {
        let mut table = Table::deal(Variant::KlondikeThree, 1);
        for expected in [3, 6, 9, 12, 15, 18, 21, 24, 0, 3] {
            assert!(table.step(Step::Turn));
            assert_eq!(table.turned, expected);
        }
        let top = table.stock[2];
        assert_eq!(table.lift(Place::Waste, 1), Some([top].as_slice()));
        table.stock.truncate(4);
        assert!(table.step(Step::Turn));
        assert_eq!(table.turned, 4, "the last turn takes what is left");
    }

    #[test]
    fn a_suit_goes_home_in_order_and_comes_back_only_in_klondike() {
        for variant in [Variant::KlondikeOne, Variant::FreeCell] {
            let mut table = empty(variant);
            table.columns[0] = cards("2S AS");
            table.columns[1] = cards("3H");
            let home = Place::Home(3);
            let up = Step::Move {
                from: Place::Column(0),
                to: home,
                count: 1,
            };
            assert!(table.step(up));
            assert!(table.step(up));
            assert!(!table.can(up));
            assert_eq!(table.home, [0, 0, 0, 2]);
            let back = Step::Move {
                from: home,
                to: Place::Column(1),
                count: 1,
            };
            assert_eq!(table.step(back), variant.is_klondike());
            if variant.is_klondike() {
                assert_eq!(table.columns[1], cards("3H 2S"));
            }
        }
    }

    #[test]
    fn freecell_moves_only_as_many_cards_as_the_gaps_would_let_through() {
        let mut table = empty(Variant::FreeCell);
        for column in 2..8 {
            table.columns[column] = cards("2C");
        }
        table.columns[0] = cards("9S 8H 7S 6H 5S");
        table.columns[1] = cards("TH");
        assert!(table.can(to_column(0, 1, 5)), "four cells carry five");
        table.cells = [Some(card("AC")), None, None, None];
        assert!(!table.can(to_column(0, 1, 5)), "three carry four");
        table.columns[7].clear();
        assert!(table.can(to_column(0, 1, 5)), "a gap doubles it");
        assert!(!table.can(to_column(0, 7, 5)), "but not when it is filled");
        assert!(table.can(to_column(0, 7, 4)));
    }

    #[test]
    fn spider_moves_one_suit_together_and_takes_a_finished_run_away() {
        let mut table = empty(Variant::SpiderTwo);
        table.columns[0] = cards("3H KS QS JS TS 9S 8S 7S 6S 5S 4S 3S 2S");
        table.down[0] = 1;
        table.columns[1] = cards("2H AS");
        table.columns[2] = cards("9H 8S");
        table.columns[3] = cards("TH");
        assert!(
            table.lift(Place::Column(2), 2).is_none(),
            "two suits together"
        );
        assert!(!table.can(to_column(2, 0, 1)));
        assert!(
            table.can(to_column(1, 0, 1)),
            "any suit may lie on any other"
        );
        assert!(table.step(to_column(1, 0, 1)));
        assert_eq!(table.runs, [Suit::Spades]);
        assert_eq!(table.columns[0], cards("3H"));
        assert_eq!(table.down[0], 0);
    }

    #[test]
    fn spider_deals_a_row_only_onto_full_columns() {
        let mut table = Table::deal(Variant::SpiderOne, 1);
        assert_eq!(table.rows_left(), 5);
        assert!(table.step(Step::Turn));
        assert_eq!((table.rows_left(), table.columns[9].len()), (4, 6));
        table.columns[4].clear();
        table.down[4] = 0;
        assert!(!table.step(Step::Turn));
    }

    #[test]
    fn undo_goes_all_the_way_back_and_takes_followers_with_it() {
        for variant in Variant::ALL {
            let fresh = Game::new(variant, 3);
            let mut game = fresh.clone();
            let mut seen = Vec::new();
            for _ in 0..60 {
                let from = (0..game.table.columns.len()).map(Place::Column);
                let step = from
                    .chain([Place::Waste])
                    .find_map(|from| {
                        let to = *game.table.targets(from, 1).first()?;
                        Some(Step::Move { from, to, count: 1 })
                    })
                    .unwrap_or(Step::Turn);
                seen.push(game.clone());
                if !game.play(step) {
                    seen.pop();
                    break;
                }
                game.follow();
                assert_eq!(game.moves(), seen.len());
            }
            assert!(seen.len() > 3, "{variant:?}");
            while let Some(before) = seen.pop() {
                assert!(game.undo());
                assert_eq!(game, before);
            }
            assert_eq!(game, fresh);
            assert!(!game.undo());
        }
    }

    #[test]
    fn steps_survive_being_written_and_read() {
        let mut game = Game::new(Variant::KlondikeThree, 2);
        for _ in 0..12 {
            assert!(game.play(Step::Turn));
        }
        let text = game.write_steps();
        assert_eq!(
            Game::read(Variant::KlondikeThree, 2, &text),
            Some(game.clone())
        );
        for bad in ["ss", "ss2", "zz1", "aa1", "ab0", "+", "ss1é", "qq1"] {
            assert!(
                Game::read(Variant::KlondikeThree, 2, bad).is_none(),
                "{bad}"
            );
        }
    }

    #[test]
    fn only_a_card_nothing_needs_is_sent_home_by_itself() {
        let mut table = empty(Variant::FreeCell);
        table.home = [2, 2, 2, 2];
        table.columns[0] = cards("3S");
        assert!(table.next_home(true).is_some(), "both red twos are home");
        table.home = [2, 1, 2, 2];
        assert!(table.next_home(true).is_none(), "the two of diamonds waits");
        assert!(table.next_home(false).is_some());
    }

    #[test]
    fn a_table_with_every_card_face_up_finishes_in_one_move() {
        let mut game = Game::new(Variant::KlondikeThree, 1);
        let mut table = empty(Variant::KlondikeThree);
        table.home = [11, 11, 11, 11];
        table.columns[0] = cards("KS QH");
        table.columns[1] = cards("KH QS");
        table.stock = cards("KC QC KD QD");
        game.table = table;
        assert!(game.send_home());
        assert!(game.table.won());
        assert_eq!(game.moves(), 1);
    }
}
