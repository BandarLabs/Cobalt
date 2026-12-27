//! A pack of cards at one size.
use crate::art::COURTS;
use crate::draw::{hollow, Canvas, Mask, INK, PAPER};
use crate::kept::kept;
use crate::print::letters;
use crate::shapes::shape;
use std::rc::Rc;

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum Suit {
    Clubs,
    Diamonds,
    Hearts,
    Spades,
}

impl Suit {
    pub const ALL: [Self; 4] = [Self::Clubs, Self::Diamonds, Self::Hearts, Self::Spades];

    #[must_use]
    pub const fn is_red(self) -> bool {
        matches!(self, Self::Diamonds | Self::Hearts)
    }

    /// The suit as a sentence says it: "nine of spades".
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Clubs => "clubs",
            Self::Diamonds => "diamonds",
            Self::Hearts => "hearts",
            Self::Spades => "spades",
        }
    }

    const fn outline(self) -> &'static str {
        match self {
            Self::Clubs => "club",
            Self::Diamonds => "diamond",
            Self::Hearts => "heart",
            Self::Spades => "spade",
        }
    }
}

/// One card, numbered 0 to 51: the four aces first, then the twos, with clubs,
/// diamonds, hearts and spades in that order inside each rank.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct Card(u8);

impl Card {
    /// `None` for a number that is not a card.
    #[must_use]
    pub const fn from_index(index: u8) -> Option<Self> {
        if index < 52 {
            Some(Self(index))
        } else {
            None
        }
    }

    #[must_use]
    pub const fn index(self) -> u8 {
        self.0
    }

    /// 1 for an ace to 13 for a king.
    #[must_use]
    pub const fn rank(self) -> u8 {
        self.0 / 4 + 1
    }

    #[must_use]
    pub const fn suit(self) -> Suit {
        Suit::ALL[(self.0 % 4) as usize]
    }

    /// The rank as a sentence says it.
    #[must_use]
    pub const fn rank_name(self) -> &'static str {
        [
            "ace", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten", "jack",
            "queen", "king",
        ][(self.0 / 4) as usize]
    }

    const fn corner(self) -> &'static str {
        [
            "A", "2", "3", "4", "5", "6", "7", "8", "9", "10", "J", "Q", "K",
        ][(self.0 / 4) as usize]
    }
}

/// Where the pips of a card sit, across and down, in twelfths of the space
/// they share. The lower ones are printed upside down.
fn pips(rank: u8) -> &'static [(i32, i32)] {
    match rank {
        2 => &[(6, 0), (6, 12)],
        3 => &[(6, 0), (6, 6), (6, 12)],
        4 => &[(0, 0), (12, 0), (0, 12), (12, 12)],
        5 => &[(0, 0), (12, 0), (6, 6), (0, 12), (12, 12)],
        6 => &[(0, 0), (12, 0), (0, 6), (12, 6), (0, 12), (12, 12)],
        7 => &[(0, 0), (12, 0), (6, 3), (0, 6), (12, 6), (0, 12), (12, 12)],
        8 => &[
            (0, 0),
            (12, 0),
            (6, 3),
            (0, 6),
            (12, 6),
            (6, 9),
            (0, 12),
            (12, 12),
        ],
        9 => &[
            (0, 0),
            (12, 0),
            (0, 4),
            (12, 4),
            (6, 6),
            (0, 8),
            (12, 8),
            (0, 12),
            (12, 12),
        ],
        10 => &[
            (0, 0),
            (12, 0),
            (6, 2),
            (0, 4),
            (12, 4),
            (0, 8),
            (12, 8),
            (6, 10),
            (0, 12),
            (12, 12),
        ],
        _ => &[(6, 6)],
    }
}

/// `part` hundredths of `whole`, to the nearest pixel.
const fn share(whole: i32, part: i32) -> i32 {
    (whole * part + 50) / 100
}

fn real(size: i32) -> f32 {
    // Nothing on a card is more than a few hundred pixels.
    f32::from(i16::try_from(size).unwrap_or(0))
}

/// The grey inside a heart or a diamond, and the line round it. A line alone
/// is thin and a grey alone is weak; together they print as a colour does.
const RED: u8 = 153;
const RED_LINE: u8 = 34;

/// Cards of one width.
#[derive(Clone, Debug)]
pub struct Deck {
    width: i32,
    height: i32,
    cut: Mask,
}

impl Deck {
    /// A pack `width` pixels wide, in the tall shape of a bridge card.
    #[must_use]
    pub fn new(width: i32) -> Self {
        let width = width.max(24);
        let height = Self::height_for(width);
        let mut deck = Self {
            width,
            height,
            cut: Mask::empty(0, 0),
        };
        deck.cut = Mask::rounded(width, height, deck.radius());
        deck
    }

    #[must_use]
    pub const fn height_for(width: i32) -> i32 {
        share(width, 150)
    }

    #[must_use]
    pub const fn width(&self) -> i32 {
        self.width
    }

    #[must_use]
    pub const fn height(&self) -> i32 {
        self.height
    }

    /// How much of a covered card has to show for its rank and suit to be
    /// read: the corner, and nothing of the pips below it.
    #[must_use]
    pub const fn strip(&self) -> i32 {
        self.edge() + 2 * self.pad() + self.cap() - 1
    }

    const fn edge(&self) -> i32 {
        let edge = share(self.width, 1);
        if edge < 2 {
            2
        } else {
            edge
        }
    }

    const fn pad(&self) -> i32 {
        (self.width * 45 + 500) / 1000
    }

    const fn cap(&self) -> i32 {
        share(self.width, 25)
    }

    fn radius(&self) -> f32 {
        real(self.width) * 0.065
    }

    fn face_of(&self, card: Card) -> Rc<Canvas> {
        let size = (self.width, self.height);
        kept(("card", size, card.index()), || self.draw_face(card))
    }

    /// Lays a card face up with its corner at `x`, `y`.
    pub fn face(&self, canvas: &mut Canvas, card: Card, x: i32, y: i32) {
        canvas.place(&self.face_of(card), &self.cut, x, y);
    }

    /// Lays a card face down.
    pub fn back(&self, canvas: &mut Canvas, x: i32, y: i32) {
        let back = kept(("back", (self.width, self.height), 0), || self.draw_back());
        canvas.place(&back, &self.cut, x, y);
    }

    /// Lays cards out as a hand holds them, turning about `pivot`. Their feet
    /// are `reach` pixels from it, and the first and last lean to the two
    /// angles, in degrees clockwise from upright.
    pub fn fan(
        &self,
        canvas: &mut Canvas,
        cards: &[Card],
        pivot: (i32, i32),
        reach: i32,
        (first, last): (f32, f32),
    ) {
        let steps = real(i32::try_from(cards.len()).unwrap_or(1) - 1).max(1.0);
        let from = (real(self.width) / 2.0, real(self.height + reach));
        let to = (real(pivot.0), real(pivot.1));
        for (&card, step) in cards.iter().zip(0..) {
            let angle = (first + (last - first) * real(step) / steps).to_radians();
            canvas.place_turned(&self.face_of(card), &self.cut, from, to, angle);
        }
    }

    /// An empty place, with the suit that belongs there if there is one.
    pub fn space(&self, canvas: &mut Canvas, suit: Option<Suit>, x: i32, y: i32) {
        const FAINT: u8 = 170;
        canvas.ring((x, y, self.width, self.height), self.radius(), 2, FAINT);
        if let Some(suit) = suit {
            let size = share(self.width, 46);
            let (x, y) = (x + (self.width - size) / 2, y + (self.height - size) / 2);
            let mark = shape(suit.outline(), size, size);
            if suit.is_red() {
                canvas.paint(&hollow(&mark, real(size) * 0.07), x, y, FAINT);
            } else {
                canvas.paint(&mark, x, y, FAINT);
            }
        }
    }

    /// How far cards in hand are lifted, up and to the left.
    #[must_use]
    pub const fn lift(&self) -> (i32, i32) {
        (share(self.width, 4), share(self.width, 6))
    }

    /// The shadow under a run of cards `height` pixels tall that has been
    /// lifted off `x`, `y`. Drawn first; then the cards, lifted; then
    /// [`Self::outline`].
    pub fn shadow(&self, canvas: &mut Canvas, x: i32, y: i32, height: i32) {
        const SHADOW: u8 = 136;
        let cut = Mask::rounded(self.width, height, self.radius());
        let drop = share(self.width, 2);
        canvas.paint(&cut, x + drop, y + drop, SHADOW);
    }

    /// A heavy line round cards in hand with their corner at `x`, `y`.
    pub fn outline(&self, canvas: &mut Canvas, x: i32, y: i32, height: i32) {
        let thick = share(self.width, 4).max(4);
        canvas.ring((x, y, self.width, height), self.radius(), thick, INK);
    }

    /// A grey band round a place the cards in hand can go. `room` is how far
    /// it may stand outside the card before it touches the next one.
    pub fn target(&self, canvas: &mut Canvas, x: i32, y: i32, room: i32) {
        const BAND: u8 = 119;
        let out = room.clamp(0, share(self.width, 5));
        let thick = share(self.width, 6).max(6);
        let side = 2 * out;
        canvas.ring(
            (x - out, y - out, self.width + side, self.height + side),
            self.radius() + real(out),
            thick,
            BAND,
        );
    }

    fn blank(&self) -> Canvas {
        let mut face = Canvas::new(self.width, self.height);
        let line = (0, 0, self.width, self.height);
        face.ring(line, self.radius(), self.edge(), INK);
        face
    }

    /// The rank and suit, side by side in the upper left corner, so that a
    /// covered card shows both in one strip.
    fn mark_corner(&self, face: &mut Canvas, card: Card, halo: i32) {
        let rank = letters(card.corner(), self.cap());
        let gap = share(self.width, 3);
        let at = self.edge() + self.pad();
        let small = share(self.width, if halo > 0 { 20 } else { 23 });
        let across = at + rank.width() + gap;
        let down = at + (self.cap() - small) / 2;
        let mark = shape(card.suit().outline(), small, small);
        if halo > 0 {
            // Paper round the figures, so that a crown behind them does not
            // run into the letter.
            for y in -halo..=halo {
                for x in -halo..=halo {
                    if x * x + y * y <= halo * halo {
                        face.paint(&rank, at + x, at + y, PAPER);
                        face.paint(&mark, across + x, down + y, PAPER);
                    }
                }
            }
        }
        let tone = if card.suit().is_red() {
            RED_LINE + 51
        } else {
            INK
        };
        face.paint(&rank, at, at, tone);
        Self::pip(face, card.suit(), small, (across, down), false);
    }

    fn pip(face: &mut Canvas, suit: Suit, size: i32, (x, y): (i32, i32), turned: bool) {
        let mut mark = shape(suit.outline(), size, size);
        if turned {
            mark = mark.turned();
        }
        if suit.is_red() {
            face.paint(&mark, x, y, RED);
            let wall = (real(size) * 0.055).max(1.7);
            face.paint(&hollow(&mark, wall), x, y, RED_LINE);
        } else {
            face.paint(&mark, x, y, INK);
        }
    }

    fn draw_face(&self, card: Card) -> Canvas {
        let mut face = self.blank();
        match card.rank() {
            1 => self.draw_ace(&mut face, card.suit()),
            rank @ 2..=10 => self.draw_pips(&mut face, card.suit(), rank),
            _ => {
                self.draw_court(&mut face, card);
                self.mark_corner(&mut face, card, share(self.width, 3).max(3));
                return face;
            }
        }
        self.mark_corner(&mut face, card, 0);
        face
    }

    /// The space under the corner: its top and its height.
    const fn middle(&self) -> (i32, i32) {
        let top = self.strip() + share(self.width, 3);
        (top, self.height - self.edge() - self.pad() - top)
    }

    fn draw_pips(&self, face: &mut Canvas, suit: Suit, rank: u8) {
        let (top, tall) = self.middle();
        let size = share(self.width, if rank < 9 { 25 } else { 23 });
        let reach = share(self.width, 27);
        for &(x, y) in pips(rank) {
            let at = (
                self.width / 2 + (x - 6) * reach / 6 - size / 2,
                top + 1 + y * (tall - size - 2) / 12,
            );
            Self::pip(face, suit, size, at, y > 6);
        }
    }

    /// One large pip with a line cut into it, as aces have always been
    /// engraved, and the ace of spades larger than the others.
    fn draw_ace(&self, face: &mut Canvas, suit: Suit) {
        let (top, tall) = self.middle();
        let size = share(self.width, if suit == Suit::Spades { 84 } else { 66 });
        let size = size.min(tall);
        let at = ((self.width - size) / 2, top + (tall - size) * 45 / 100);
        Self::pip(face, suit, size, at, false);
        let whole = shape(suit.outline(), size, size);
        let mut inner = whole.clone();
        inner.combine(&hollow(&whole, real(size) * 0.09), false);
        let line = hollow(&inner, (real(size) * 0.028).max(1.5));
        face.paint(&line, at.0, at.1, PAPER);
        if suit == Suit::Spades {
            let small = size * 30 / 100;
            let place = (at.0 + (size - small) / 2, at.1 + share(size, 36));
            face.paint(&shape("spade", small, small), place.0, place.1, PAPER);
            let tiny = small * 52 / 100;
            let place = (place.0 + (small - tiny) / 2, place.1 + share(small, 26));
            face.paint(&shape("spade", tiny, tiny), place.0, place.1, INK);
        }
    }

    /// A figure with two heads. The upper half is drawn and then turned
    /// round, so the two are the same to the pixel.
    ///
    /// The heads of the drawing stand a little left of where the corner of a
    /// card this small ends, so the upper half is closed up from the left by
    /// a few pixels. That eases off towards the waist, where the halves meet.
    fn draw_court(&self, face: &mut Canvas, card: Card) {
        let rank = card.rank_name();
        let Some(art) = COURTS.open(&format!("{rank}-{}", card.suit().name())) else {
            return;
        };
        let wide = share(self.width, 93);
        // As even or odd as the card, so that no row is left in the middle.
        let tall = wide * 2 * art.height / art.width;
        let tall = tall + (self.height - tall) % 2;
        let (left, top) = ((self.width - wide) / 2, (self.height - tall) / 2);
        let scale = real(art.height) / (real(tall) / 2.0);
        let most = real(wide) * 0.10;
        let half = (self.height + 1) / 2;
        let frame = self.edge();
        for y in top.max(frame)..half {
            let down = real(y - top) / (real(tall) / 2.0);
            // Whole down to the shoulders, and nothing from the elbows on.
            let ease = ((down - 0.42) / 0.40).clamp(0.0, 1.0);
            let shut = most * (1.0 - ease * ease * (3.0 - 2.0 * ease));
            let stretch = real(art.width) / (real(wide) - shut);
            let from = real(y - top) * scale;
            for x in left.max(frame)..left + wide {
                let across = (real(x - left) - shut) * stretch;
                let tone = art.mean(
                    (across, across + stretch),
                    // The middle row of an odd card lies half in each half.
                    (from, (from + scale).min(real(art.height))),
                );
                if tone < PAPER && x < self.width - frame {
                    face.set(x, y, tone);
                    face.set(self.width - 1 - x, self.height - 1 - y, tone);
                }
            }
        }
    }

    /// A net of fine lines with a point in every mesh and a rose in the
    /// middle, white on dark, so a covered card is never taken for a face.
    fn draw_back(&self) -> Canvas {
        const GROUND: u8 = 68;
        let mut face = self.blank();
        let margin = self.edge() + share(self.width, 4).max(3);
        let (wide, tall) = (self.width - 2 * margin, self.height - 2 * margin);
        let radius = self.radius() * 0.6;
        face.block(margin, margin, wide, tall, radius, GROUND);
        // An odd number of meshes each way puts one in the middle.
        let mesh = real(wide) / (real(wide) / (real(self.width) * 0.105)).round();
        let line = (real(self.width) * 0.011).max(1.0);
        let mut net = Mask::empty(wide, tall);
        for y in 0..tall {
            for x in 0..wide {
                let (u, v) = (
                    real(x) - real(wide - 1) / 2.0,
                    real(y) - real(tall - 1) / 2.0,
                );
                let near = |at: f32| {
                    let part = (at / mesh).rem_euclid(1.0);
                    part.min(1.0 - part) * mesh * std::f32::consts::FRAC_1_SQRT_2
                };
                let lines = near(u + v + mesh / 2.0).min(near(u - v + mesh / 2.0));
                let point = near(u + v).hypot(near(u - v));
                let cover = (line - lines + 0.5).max(line * 1.6 - point + 0.5);
                // Bare ground all round keeps the net inside its line.
                let edge = x.min(y).min(wide - 1 - x).min(tall - 1 - y);
                if edge >= share(self.width, 4) {
                    net.set(x, y, part_of(cover));
                }
            }
        }
        face.paint(&net, margin, margin, PAPER);
        // The rose: rings and petals round the middle.
        let rose = real(self.width) * 0.20;
        let mut disc = Mask::empty(wide, tall);
        let mut lines = Mask::empty(wide, tall);
        for y in 0..tall {
            for x in 0..wide {
                let (u, v) = (
                    real(x) - real(wide - 1) / 2.0,
                    real(y) - real(tall - 1) / 2.0,
                );
                let away = u.hypot(v);
                disc.set(x, y, part_of(rose - away));
                let turn = (v.atan2(u) * 4.0).cos().abs();
                let petal = rose * (0.34 + 0.44 * turn);
                let ring = line * 0.9 - (away - rose * 0.90).abs() + 0.5;
                let flower = (petal - away).min(away - rose * 0.20).min(1.0);
                let heart = rose * 0.11 - away;
                lines.set(x, y, part_of(ring.max(flower).max(heart)));
            }
        }
        face.paint(&disc, margin, margin, GROUND);
        face.paint(&lines, margin, margin, PAPER);
        let ring = (margin + 2, margin + 2, wide - 4, tall - 4);
        let thick = if self.width > 120 { 2 } else { 1 };
        face.ring(ring, radius - 2.0, thick, PAPER);
        face
    }
}

/// A part from nothing to one as coverage.
fn part_of(cover: f32) -> u8 {
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let cover = (cover.clamp(0.0, 1.0) * 255.0).round() as u8;
    cover
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(rank: u8, suit: Suit) -> Card {
        let place = Suit::ALL.iter().position(|&s| s == suit).unwrap();
        Card::from_index((rank - 1) * 4 + u8::try_from(place).unwrap()).unwrap()
    }

    fn ink(canvas: &Canvas) -> usize {
        (0..canvas.height())
            .flat_map(|y| (0..canvas.width()).map(move |x| (x, y)))
            .filter(|&(x, y)| canvas.at(x, y) < 128)
            .count()
    }

    #[test]
    fn a_number_is_a_card_only_below_fifty_two() {
        assert_eq!(Card::from_index(52), None);
        let last = Card::from_index(51).unwrap();
        assert_eq!((last.rank(), last.suit()), (13, Suit::Spades));
        assert_eq!(last.rank_name(), "king");
        assert_eq!(card(1, Suit::Clubs).index(), 0);
    }

    #[test]
    fn a_pip_card_prints_as_many_pips_as_its_rank() {
        for rank in 1..=10 {
            assert_eq!(pips(rank).len(), usize::from(rank));
        }
    }

    #[test]
    fn no_two_cards_look_the_same_at_any_size_a_game_uses() {
        for width in [58, 92, 113, 129, 190] {
            let deck = Deck::new(width);
            let faces: Vec<_> = (0..52)
                .map(|index| {
                    let mut canvas = Canvas::new(deck.width(), deck.height());
                    deck.face(&mut canvas, Card::from_index(index).unwrap(), 0, 0);
                    canvas.into_grey()
                })
                .collect();
            for (index, face) in faces.iter().enumerate() {
                assert!(!faces[..index].contains(face), "{index} at {width}");
            }
        }
    }

    #[test]
    fn a_covered_card_shows_its_whole_corner_and_no_pips() {
        for width in [58, 92, 113, 129, 190] {
            let deck = Deck::new(width);
            for index in 0..52 {
                let card = Card::from_index(index).unwrap();
                let mut canvas = Canvas::new(deck.width(), deck.height());
                deck.face(&mut canvas, card, 0, 0);
                // The last line of the strip is bare paper between the edges.
                let y = deck.strip();
                for x in deck.edge() + 1..deck.width() - deck.edge() - 1 {
                    // A court card has its figure there.
                    if card.rank() < 11 {
                        assert_eq!(canvas.at(x, y), PAPER, "{card:?} {width} {x}");
                    }
                }
            }
        }
    }

    #[test]
    fn red_suits_are_lighter_than_black_ones_on_the_same_rank() {
        let deck = Deck::new(129);
        for rank in 1..=13 {
            let weigh = |suit| {
                let mut canvas = Canvas::new(deck.width(), deck.height());
                deck.face(&mut canvas, card(rank, suit), 0, 0);
                ink(&canvas)
            };
            assert!(weigh(Suit::Hearts) < weigh(Suit::Spades), "{rank}");
            assert!(weigh(Suit::Diamonds) < weigh(Suit::Clubs), "{rank}");
        }
    }

    #[test]
    fn a_lifted_card_and_a_target_both_keep_their_faces() {
        let deck = Deck::new(129);
        let mut canvas = Canvas::new(200, 260);
        deck.face(&mut canvas, card(9, Suit::Spades), 30, 30);
        let mut framed = canvas.clone();
        deck.target(&mut framed, 30, 30, 8);
        let mut lifted = Canvas::new(200, 260);
        deck.shadow(&mut lifted, 30, 30, deck.height());
        let shade = lifted.at(100, 100);
        deck.face(&mut lifted, card(9, Suit::Spades), 30, 30);
        deck.outline(&mut lifted, 30, 30, deck.height());
        assert!(shade < PAPER && shade > INK);
        for (x, y) in [(94, 130), (70, 90), (110, 170)] {
            assert_eq!(framed.at(x, y), canvas.at(x, y));
            assert_eq!(lifted.at(x, y), canvas.at(x, y));
        }
        assert!(ink(&lifted) > ink(&canvas));
        assert_ne!(framed, canvas);
    }

    #[test]
    fn a_fan_that_leans_nowhere_is_a_card_lying_straight() {
        let deck = Deck::new(100);
        let mut flat = Canvas::new(200, 260);
        deck.face(&mut flat, card(10, Suit::Hearts), 50, 40);
        let mut fan = Canvas::new(200, 260);
        let foot = 40 + deck.height();
        deck.fan(
            &mut fan,
            &[card(10, Suit::Hearts)],
            (100, foot + 30),
            30,
            (0.0, 0.0),
        );
        assert!(flat == fan);
        let hand = [card(1, Suit::Spades), card(13, Suit::Spades)];
        deck.fan(&mut fan, &hand, (100, 240), 10, (-40.0, 40.0));
        assert!(flat != fan);
    }

    #[test]
    fn a_court_card_is_the_same_either_way_up_but_for_its_corner() {
        let deck = Deck::new(142);
        for index in 40..52 {
            let mut face = deck.blank();
            deck.draw_court(&mut face, Card::from_index(index).unwrap());
            let turned = |x, y| face.at(face.width() - 1 - x, face.height() - 1 - y);
            assert!(ink(&face) > 2500, "{index}");
            for y in 0..face.height() {
                for x in 0..face.width() {
                    assert!(face.at(x, y).abs_diff(turned(x, y)) < 40, "{index} {x} {y}");
                }
            }
        }
    }

    #[test]
    fn backs_and_empty_places_are_not_faces() {
        let deck = Deck::new(92);
        let mut back = Canvas::new(92, deck.height());
        deck.back(&mut back, 0, 0);
        let mut space = Canvas::new(92, deck.height());
        deck.space(&mut space, Some(Suit::Hearts), 0, 0);
        assert!(ink(&back) > 1000);
        assert_eq!(ink(&space), 0, "an empty place is grey, never black");
    }
}
