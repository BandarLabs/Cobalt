//! Where everything lies on the picture of the table, and drawing it.
//!
//! The picture and the places that can be tapped come from one layout, so a
//! card is always tapped where it is seen.
use crate::rules::{Place, Table, Variant, HOMES};
use kobo_pieces::{Canvas, Card, Deck, Suit};
use kobo_sdk::{action_id, ActionId, PictureLink, MAX_PICTURE_LINKS};

/// What a tap on the table landed on.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Touch {
    Stock,
    Place(Place),
    /// A card in a column, counted from its top.
    Card {
        column: usize,
        at: usize,
    },
}

impl Touch {
    pub fn name(self) -> String {
        match self {
            Self::Stock => "stock".to_owned(),
            Self::Place(Place::Waste) => "waste".to_owned(),
            Self::Place(Place::Column(at)) => format!("column-{at}"),
            Self::Place(Place::Cell(at)) => format!("cell-{at}"),
            Self::Place(Place::Home(at)) => format!("home-{at}"),
            Self::Card { column, at } => format!("card-{column}-{at}"),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Area {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

/// The layout of one position.
#[derive(Clone, Debug)]
pub struct Layout {
    width: i32,
    height: i32,
    card: i32,
    tall: i32,
    gap: i32,
    left: i32,
    top: i32,
    /// Where the columns start.
    down: i32,
    /// Whether small cards leave room to fan the columns further open.
    spread_wide: bool,
    /// The top of every card in every column.
    tops: Vec<Vec<i32>>,
    /// Columns whose covered cards no longer show their whole corner.
    tight: Vec<bool>,
}

/// How much of the paper under a corner a column can lose and still be read.
const HIDDEN: i32 = 6;

/// The smallest step that still shows that a face-down card is there.
fn least_back(width: i32) -> i32 {
    scaled(width, 6)
}

/// A length as it is on a table 1072 pixels wide, brought to this one.
fn scaled(width: i32, length: i32) -> i32 {
    ((length * width + 536) / 1072).max(3)
}

impl Layout {
    pub fn new(table: &Table, deck: &Deck, width: i32, height: i32) -> Self {
        let variant = table.variant;
        let (left, _) = margins(variant, width);
        let count = columns(variant);
        let card = deck.width();
        let gap = (width - 2 * left - count * card) / (count - 1).max(1);
        let tall = deck.height();
        // A card in hand is lifted, and a band goes round a place it can go.
        let top = scaled(width, 10);
        let down = top + tall + scaled(width, 20);
        let mut layout = Self {
            width,
            height,
            card,
            tall,
            gap,
            left,
            top,
            down,
            spread_wide: variant.is_spider(),
            tops: Vec::new(),
            tight: Vec::new(),
        };
        for (column, &hidden) in table.columns.iter().zip(&table.down) {
            let (tops, tight) = layout.strips(column.len(), hidden, deck.strip());
            layout.tops.push(tops);
            layout.tight.push(tight);
        }
        layout
    }

    /// The width of card for a table of this size: as wide as the columns
    /// allow, unless the longest column of a Klondike would then close up so
    /// far that its corners could not be read.
    pub fn card_width(variant: Variant, width: i32, height: i32) -> i32 {
        let (left, gap) = margins(variant, width);
        let count = columns(variant);
        let mut card = (width - 2 * left - gap * (count - 1)) / count;
        let fits = |card: i32| {
            let deck = Deck::new(card);
            let room = height - 2 * deck.height() - scaled(width, 30) - scaled(width, 8);
            // Six backs, and a suit from its king to its ace.
            room >= 6 * least_back(width) + 12 * (deck.strip() - HIDDEN)
        };
        while card > 40 && !fits(card) {
            card -= 1;
        }
        card
    }

    /// The tops of a column's cards. While there is room the column is fanned
    /// open, so that a covered card can be hit with a finger. When there is
    /// not, that extra goes first, then the backs, then the corners.
    fn strips(&self, cards: usize, hidden: usize, strip: i32) -> (Vec<i32>, bool) {
        let count = |n: usize| i32::try_from(n).unwrap_or(0);
        let room = self.height - scaled(self.width, 8) - self.down - self.tall;
        let backs = count(hidden);
        // The last card is not covered, so it takes no strip.
        let faces = count(cards.saturating_sub(hidden + 1));
        let least = least_back(self.width);
        // Spider's cards are the smallest, and leave the most room to fill.
        let open = if self.spread_wide { 12 } else { 0 };
        let mut back = (self.tall * (28 + open) / 100).max(least);
        let mut face = (self.tall * (40 + open) / 100).max(strip);
        if backs * back + faces * face > room {
            // Both close together, and the backs, which say nothing, further.
            let wide = back * 100 / face;
            let shared = room * 100 / (backs * wide + faces * 100).max(1);
            face = shared.clamp(strip, face);
            back = (shared * wide / 100).clamp(least, back);
        }
        if backs > 0 && backs * back + faces * face > room {
            back = ((room - faces * face) / backs).clamp(least, back);
        }
        if faces > 0 && backs * back + faces * face > room {
            face = ((room - backs * back) / faces).max(4);
        }
        let mut y = self.down;
        let tops = (0..cards)
            .map(|at| {
                let here = y;
                y += if at < hidden { back } else { face };
                here
            })
            .collect();
        (tops, face + HIDDEN < strip)
    }

    pub fn is_tight(&self, column: usize) -> bool {
        self.tight.get(column).copied().unwrap_or(false)
    }

    fn across(&self, column: usize) -> i32 {
        self.left + i32::try_from(column).unwrap_or(0) * (self.card + self.gap)
    }

    /// Where a card at a place in the top row lies.
    fn corner(&self, variant: Variant, place: Place) -> (i32, i32) {
        let column = match place {
            Place::Column(at) => {
                let top = self.tops.get(at).and_then(|tops| tops.last());
                return (self.across(at), top.copied().unwrap_or(self.down));
            }
            Place::Cell(at) => at,
            Place::Waste => 1,
            Place::Home(at) => {
                let order = HOMES
                    .iter()
                    .position(|&suit| suit == Suit::ALL[at])
                    .unwrap_or(0);
                order + columns_before_homes(variant)
            }
        };
        (self.across(column), self.top)
    }

    /// The step between cards that lie side by side in the top row.
    fn fan(&self) -> i32 {
        (self.card + self.gap) / 2
    }

    /// The step between the backs of the rows still to deal in Spider.
    fn stack(&self) -> i32 {
        (self.card / 6).max(6)
    }

    fn touches(&self, table: &Table) -> Vec<(Touch, Area)> {
        let mut out = Vec::new();
        let slot = |(x, y): (i32, i32)| Area {
            x: x - self.gap / 2,
            y,
            width: self.card + self.gap,
            height: self.tall,
        };
        let variant = table.variant;
        // A whole column first, so that anything under its last card counts
        // as the column. The cards go over it, the lowest last.
        for (column, tops) in self.tops.iter().enumerate() {
            let x = self.across(column) - self.gap / 2;
            let width = self.card + self.gap;
            out.push((
                Touch::Place(Place::Column(column)),
                Area {
                    x,
                    y: self.down,
                    width,
                    height: self.height - self.down,
                },
            ));
            for (at, &y) in tops.iter().enumerate().skip(table.down[column]) {
                let next = tops.get(at + 1).copied().unwrap_or(y + self.tall);
                out.push((
                    Touch::Card { column, at },
                    Area {
                        x,
                        y,
                        width,
                        height: next - y,
                    },
                ));
            }
        }
        if variant == Variant::FreeCell {
            for at in 0..4 {
                let place = Place::Cell(at);
                out.push((Touch::Place(place), slot(self.corner(variant, place))));
            }
        } else {
            let mut stock = slot((self.across(0), self.top));
            if variant.is_spider() {
                stock.width += 4 * self.stack();
            }
            out.push((Touch::Stock, stock));
        }
        if variant.is_klondike() {
            let mut waste = slot((self.across(1), self.top));
            waste.width += 2 * self.fan();
            out.push((Touch::Place(Place::Waste), waste));
        }
        if !variant.is_spider() {
            for at in 0..4 {
                let place = Place::Home(at);
                out.push((Touch::Place(place), slot(self.corner(variant, place))));
            }
        }
        out
    }

    /// The places that can be tapped, in the picture's own pixels.
    pub fn links(&self, table: &Table) -> Vec<PictureLink> {
        self.touches(table)
            .into_iter()
            .filter_map(|(touch, area)| link(&touch.name(), area, self.width, self.height))
            .take(MAX_PICTURE_LINKS)
            .collect()
    }

    /// What a tap on the table meant.
    pub fn read(&self, table: &Table, action: ActionId) -> Option<Touch> {
        self.touches(table)
            .into_iter()
            .map(|(touch, _)| touch)
            .find(|touch| action == action_id(&touch.name()))
    }

    /// Draws the table. `held` is the place and number of the cards in hand,
    /// `marked` the places they can go.
    pub fn draw(
        &self,
        table: &Table,
        deck: &Deck,
        held: Option<(Place, usize)>,
        marked: &[Place],
    ) -> Vec<u8> {
        let mut canvas = Canvas::new(self.width, self.height);
        let variant = table.variant;
        self.draw_top(&mut canvas, table, deck);
        for (at, column) in table.columns.iter().enumerate() {
            let x = self.across(at);
            if column.is_empty() {
                deck.space(&mut canvas, None, x, self.down);
            }
            for (row, (&card, &y)) in column.iter().zip(&self.tops[at]).enumerate() {
                if row < table.down[at] {
                    deck.back(&mut canvas, x, y);
                } else {
                    deck.face(&mut canvas, card, x, y);
                }
            }
        }
        if let Some((from, count)) = held {
            self.draw_held(&mut canvas, table, deck, from, count);
        }
        let room = self.gap - 2;
        for &place in marked {
            let (x, y) = self.corner(variant, place);
            deck.target(&mut canvas, x, y, room);
        }
        canvas.into_grey()
    }

    /// Draws the cards in hand again, lifted off the ones they lay on.
    fn draw_held(
        &self,
        canvas: &mut Canvas,
        table: &Table,
        deck: &Deck,
        from: Place,
        count: usize,
    ) {
        let Some(cards) = table.lift(from, count) else {
            return;
        };
        let (mut x, y) = self.corner(table.variant, from);
        let mut places = vec![y];
        if let Place::Column(at) = from {
            let tops = &self.tops[at];
            places = tops[tops.len().saturating_sub(count)..].to_vec();
        }
        if from == Place::Waste {
            x += self.fan() * (shown_waste(table) - 1).max(0);
        }
        let Some(&first) = places.first() else {
            return;
        };
        let whole = y - first + self.tall;
        let (left, up) = deck.lift();
        deck.shadow(canvas, x, first, whole);
        for (&card, top) in cards.iter().zip(places) {
            deck.face(canvas, card, x - left, top - up);
        }
        deck.outline(canvas, x - left, first - up, whole);
    }

    fn draw_top(&self, canvas: &mut Canvas, table: &Table, deck: &Deck) {
        let variant = table.variant;
        let stock = (self.across(0), self.top);
        if variant == Variant::FreeCell {
            for (at, cell) in table.cells.iter().enumerate() {
                let (x, y) = self.corner(variant, Place::Cell(at));
                match cell {
                    Some(card) => deck.face(canvas, *card, x, y),
                    None => deck.space(canvas, None, x, y),
                }
            }
        } else if variant.is_spider() {
            if table.stock.is_empty() {
                deck.space(canvas, None, stock.0, stock.1);
            }
            for (_, step) in (0..table.rows_left()).zip(0..) {
                deck.back(canvas, stock.0 + step * self.stack(), stock.1);
            }
            // Finished runs show their king, from the right, the last on top.
            let right = self.across(self.tops.len() - 1);
            for (&suit, step) in table.runs.iter().zip(0..) {
                if let Some(king) = king(suit) {
                    deck.face(canvas, king, right - step * self.fan(), self.top);
                }
            }
        } else {
            if table.turned < table.stock.len() {
                deck.back(canvas, stock.0, stock.1);
            } else {
                deck.space(canvas, None, stock.0, stock.1);
            }
            let (x, y) = self.corner(variant, Place::Waste);
            let shown = usize::try_from(shown_waste(table)).unwrap_or(0);
            if shown == 0 {
                deck.space(canvas, None, x, y);
            }
            let cards = &table.stock[table.turned - shown..table.turned];
            for (&card, step) in cards.iter().zip(0..) {
                deck.face(canvas, card, x + step * self.fan(), y);
            }
        }
        if !variant.is_spider() {
            for (at, &count) in table.home.iter().enumerate() {
                let (x, y) = self.corner(variant, Place::Home(at));
                let top = count
                    .checked_sub(1)
                    .and_then(|rank| Card::from_index(rank * 4 + u8::try_from(at).ok()?));
                match top {
                    Some(card) => deck.face(canvas, card, x, y),
                    None => deck.space(canvas, Some(Suit::ALL[at]), x, y),
                }
            }
        }
    }
}

fn king(suit: Suit) -> Option<Card> {
    (48..52)
        .filter_map(Card::from_index)
        .find(|card| card.suit() == suit)
}

/// How many cards of the waste show: the last turn's, when three turn at
/// once, and one otherwise.
fn shown_waste(table: &Table) -> i32 {
    let most = if table.variant == Variant::KlondikeThree {
        3
    } else {
        1
    };
    i32::try_from(table.turned.min(most)).unwrap_or(0)
}

const fn columns_before_homes(variant: Variant) -> usize {
    if matches!(variant, Variant::FreeCell) {
        4
    } else {
        3
    }
}

fn columns(variant: Variant) -> i32 {
    i32::try_from(variant.columns()).unwrap_or(1)
}

/// The edge of the table and the gap between columns. Ten columns need every
/// millimetre, so Spider gets the smallest of both.
fn margins(variant: Variant, width: i32) -> (i32, i32) {
    let (edge, gap) = match variant.columns() {
        7 => (12, 11),
        8 => (11, 9),
        _ => (8, 7),
    };
    (scaled(width, edge), scaled(width, gap))
}

pub fn link(name: &str, area: Area, width: i32, height: i32) -> Option<PictureLink> {
    let (left, top) = (area.x.max(0), area.y.max(0));
    let right = (area.x + area.width).min(width);
    let foot = (area.y + area.height).min(height);
    let size = |value: i32| u32::try_from(value).ok();
    Some(PictureLink {
        action: action_id(name),
        x: size(left)?,
        y: size(top)?,
        width: size(right - left).filter(|&size| size > 0)?,
        height: size(foot - top).filter(|&size| size > 0)?,
    })
}

/// One long column spread over the whole page, five cards to a row, so any of
/// them can be reached with a finger.
#[derive(Clone, Debug)]
pub struct Spread {
    pub width: i32,
    pub height: i32,
    card: i32,
    places: Vec<(i32, i32, i32, i32)>,
    first: usize,
}

impl Spread {
    const ACROSS: usize = 5;

    /// `cards` is how many are in the column and `hidden` how many of them
    /// are face down, which are left out.
    pub fn new(cards: usize, hidden: usize, width: i32, height: i32) -> Self {
        let shown = cards.saturating_sub(hidden);
        let rows = i32::try_from(shown.div_ceil(Self::ACROSS))
            .unwrap_or(1)
            .max(1);
        let gap = (width / 80).max(6);
        let across = i32::try_from(Self::ACROSS).unwrap_or(5);
        let widest = (width - gap * (across + 1)) / across;
        // Rows close up over each other once they no longer fit whole.
        let card = widest.min(height * 10 / 45);
        let tall = Deck::height_for(card);
        let step = if rows > 1 {
            ((height - 2 * gap - tall) / (rows - 1)).min(tall + gap)
        } else {
            0
        };
        let places = (0..shown)
            .map(|at| {
                let count = |n: usize| i32::try_from(n).unwrap_or(0);
                let (row, column) = (count(at / Self::ACROSS), count(at % Self::ACROSS));
                let covered = at + Self::ACROSS < shown;
                (
                    gap + column * (card + gap),
                    gap + row * step,
                    card,
                    if covered { step.min(tall) } else { tall },
                )
            })
            .collect();
        Self {
            width,
            height,
            card,
            places,
            first: hidden,
        }
    }

    pub const fn card_width(&self) -> i32 {
        self.card
    }

    fn name(at: usize) -> String {
        format!("spread-{at}")
    }

    pub fn links(&self) -> Vec<PictureLink> {
        self.places
            .iter()
            .enumerate()
            .filter_map(|(at, &(x, y, width, height))| {
                let area = Area {
                    x,
                    y,
                    width,
                    height,
                };
                link(&Self::name(at + self.first), area, self.width, self.height)
            })
            .collect()
    }

    /// Which card of the column was tapped, counted from its top.
    pub fn read(&self, action: ActionId) -> Option<usize> {
        (self.first..self.first + self.places.len())
            .find(|&at| action == action_id(&Self::name(at)))
    }

    pub fn draw(&self, column: &[Card], deck: &Deck, held: usize) -> Vec<u8> {
        let mut canvas = Canvas::new(self.width, self.height);
        let shown = &column[self.first.min(column.len())..];
        let first_held = shown.len().saturating_sub(held);
        for (at, (&card, &(x, y, _, _))) in shown.iter().zip(&self.places).enumerate() {
            deck.face(&mut canvas, card, x, y);
            if at >= first_held {
                deck.outline(&mut canvas, x, y, deck.height());
            }
        }
        canvas.into_grey()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::{Game, Step};

    const SIZES: [(i32, i32); 4] = [(1072, 1010), (758, 714), (1072, 860), (1400, 1500)];

    fn laid(table: &Table, width: i32, height: i32) -> (Layout, Deck) {
        let deck = Deck::new(Layout::card_width(table.variant, width, height));
        (Layout::new(table, &deck, width, height), deck)
    }

    /// The longest column a game can make: every face-down card still there
    /// and a whole suit on top.
    fn longest(variant: Variant) -> Table {
        let mut table = Table::deal(variant, 1);
        let run = (0..13u8)
            .rev()
            .filter_map(|rank| Card::from_index(rank * 4 + (rank % 2) * 2 + 1));
        table.columns[0] = (0..6).filter_map(Card::from_index).chain(run).collect();
        table.down[0] = if variant == Variant::FreeCell { 0 } else { 6 };
        table
    }

    #[test]
    fn cards_are_wide_enough_to_tap_and_stay_on_the_table() {
        for variant in Variant::ALL {
            for (width, height) in SIZES {
                let table = Table::deal(variant, 1);
                let (layout, deck) = laid(&table, width, height);
                // Seven millimetres on these panels, with half a gap a side.
                let seven = if width < 800 { 58 } else { 82 };
                assert!(
                    deck.width() + layout.gap >= seven,
                    "{variant:?} {width} {}",
                    deck.width()
                );
                let last = layout.across(variant.columns() - 1) + deck.width();
                assert!(last <= width - layout.left, "{variant:?} {width}");
                assert!(layout.gap >= 3);
            }
        }
    }

    #[test]
    fn the_longest_klondike_column_shows_every_corner_on_a_clara() {
        let table = longest(Variant::KlondikeThree);
        let (layout, deck) = laid(&table, 1072, 1010);
        assert!(!layout.is_tight(0));
        let last = layout.tops[0].last().unwrap() + deck.height();
        assert!(last <= 1010);
    }

    #[test]
    fn a_fresh_table_fills_the_page_with_cards_and_not_with_paper() {
        for variant in Variant::ALL {
            let table = Table::deal(variant, 1);
            let (layout, deck) = laid(&table, 1072, 1010);
            let foot = layout.tops.iter().filter_map(|tops| tops.last()).max();
            let foot = foot.unwrap() + deck.height();
            let least = if variant.is_spider() { 6 } else { 7 };
            assert!(foot * 10 > 1010 * least, "{variant:?} {foot}");
        }
    }

    #[test]
    fn a_covered_card_can_be_hit_with_a_finger_while_there_is_room() {
        for variant in Variant::ALL {
            for (width, height, least) in [(1072, 1010, 44), (758, 714, 31)] {
                let mut table = Table::deal(variant, 1);
                let cards: Vec<Card> = (0..5).filter_map(Card::from_index).collect();
                table.columns[0].extend(cards);
                let (layout, _) = laid(&table, width, height);
                for step in layout.tops[0][table.down[0]..].windows(2) {
                    assert!(step[1] - step[0] >= least, "{variant:?} {width}");
                }
            }
        }
    }

    #[test]
    fn no_column_ever_runs_off_the_foot_of_the_table() {
        for variant in Variant::ALL {
            for (width, height) in SIZES {
                let mut table = longest(variant);
                for _ in 0..3 {
                    let (layout, deck) = laid(&table, width, height);
                    for tops in &layout.tops {
                        let foot = tops.last().map_or(0, |top| top + deck.height());
                        assert!(foot <= height, "{variant:?} {width}x{height} {foot}");
                    }
                    let more = table.columns[0].clone();
                    table.columns[0].extend(more.into_iter().take(9));
                }
            }
        }
    }

    #[test]
    fn every_place_has_its_own_tap_area_inside_the_picture() {
        for variant in Variant::ALL {
            let mut game = Game::new(variant, 1);
            for _ in 0..5 {
                game.play(Step::Turn);
            }
            let (layout, _) = laid(&game.table, 1072, 1010);
            let links = layout.links(&game.table);
            assert!(links.len() <= MAX_PICTURE_LINKS);
            assert_eq!(links.len(), layout.touches(&game.table).len());
            for link in &links {
                assert!(link.fits((1072, 1010)), "{variant:?} {link:?}");
                assert!(layout.read(&game.table, link.action).is_some());
            }
            let mut ids: Vec<_> = links.iter().map(|link| link.action.0).collect();
            ids.sort_unstable();
            ids.dedup();
            assert_eq!(ids.len(), links.len(), "{variant:?}");
        }
    }

    #[test]
    fn a_full_spider_table_still_has_a_tap_area_for_every_card() {
        let mut table = Table::deal(Variant::SpiderFour, 1);
        let rest: Vec<_> = table.stock.drain(..).collect();
        for (at, card) in rest.into_iter().enumerate() {
            table.columns[at % 10].push(card);
        }
        table.down = vec![0; 10];
        let (layout, _) = laid(&table, 1072, 1010);
        assert!(layout.touches(&table).len() <= MAX_PICTURE_LINKS);
    }

    #[test]
    fn the_picture_is_the_size_asked_for_and_shows_what_is_in_hand() {
        for variant in Variant::ALL {
            let table = Table::deal(variant, 1);
            let (layout, deck) = laid(&table, 758, 714);
            let plain = layout.draw(&table, &deck, None, &[]);
            assert_eq!(plain.len(), 758 * 714);
            let held = layout.draw(&table, &deck, Some((Place::Column(0), 1)), &[]);
            assert_ne!(plain, held);
            let marked = layout.draw(&table, &deck, None, &[Place::Column(1)]);
            assert_ne!(plain, marked);
        }
    }

    #[test]
    fn a_spread_column_gives_every_card_a_finger_of_room() {
        for cards in [1, 6, 13, 24] {
            let spread = Spread::new(cards + 3, 3, 1072, 1010);
            let links = spread.links();
            assert_eq!(links.len(), cards);
            for link in &links {
                assert!(link.fits((1072, 1010)));
                assert!(link.width >= 83 && link.height >= 83, "{cards} {link:?}");
            }
            assert_eq!(spread.read(links[0].action), Some(3));
            assert_eq!(spread.read(action_id("card-0-1")), None);
        }
    }
}
