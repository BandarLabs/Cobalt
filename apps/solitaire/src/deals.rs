//! The numbered deals, and the shuffle behind the numbers.
//!
//! A shuffle comes from a small number, so a deal can be named, repeated and
//! passed on. `tools/solve.mjs` played the deals out before the app was built,
//! and `assets/deals.txt` keeps the ones it won, so no deal in the app is
//! known to be hopeless and nobody is left guessing whether it was the cards.
use crate::rules::Variant;
use kobo_pieces::{Card, Suit};
use std::sync::OnceLock;

const LIST: &str = include_str!("../assets/deals.txt");

#[derive(Debug, Default)]
struct List {
    /// Which `FreeCell` numbers there are, and the few that cannot be won.
    last: u32,
    left_out: Vec<u32>,
    /// For the other games deal n is the nth seed that was won.
    seeds: [Vec<u32>; 4],
}

fn list() -> &'static List {
    static LIST_READ: OnceLock<List> = OnceLock::new();
    LIST_READ.get_or_init(|| read(LIST).unwrap_or_default())
}

/// Seeds are kept as the steps between them, which are small.
fn read(text: &str) -> Option<List> {
    let mut list = List::default();
    for line in text.lines().filter(|line| !line.starts_with('#')) {
        let Some((name, numbers)) = line.split_once(':') else {
            continue;
        };
        let numbers = numbers
            .split_whitespace()
            .map(str::parse::<u32>)
            .collect::<Result<Vec<_>, _>>()
            .ok()?;
        let slot = match name {
            "freecell" => {
                list.last = *numbers.first()?;
                list.left_out = numbers[1..].to_vec();
                continue;
            }
            "klondike" => 0,
            "spider-one" => 1,
            "spider-two" => 2,
            "spider-four" => 3,
            _ => return None,
        };
        let mut seed = 0;
        list.seeds[slot] = numbers
            .into_iter()
            .map(|step| {
                seed += step;
                seed
            })
            .collect();
    }
    Some(list)
}

impl Variant {
    fn seeds(self) -> Option<&'static [u32]> {
        let slot = match self {
            // Every deal won three cards at a time can be won one at a time:
            // turning singly reaches the same cards in the same order.
            Self::KlondikeOne | Self::KlondikeThree => 0,
            Self::FreeCell => return None,
            Self::SpiderOne => 1,
            Self::SpiderTwo => 2,
            Self::SpiderFour => 3,
        };
        Some(&list().seeds[slot])
    }

    /// The highest deal number.
    pub fn deals(self) -> u32 {
        self.seeds().map_or(list().last, |seeds| {
            u32::try_from(seeds.len()).unwrap_or(u32::MAX)
        })
    }

    /// Whether there is a deal with this number.
    pub fn has(self, number: u32) -> bool {
        (1..=self.deals()).contains(&number)
            && (self != Self::FreeCell || !list().left_out.contains(&number))
    }

    /// The deal after this one, going back to the first after the last.
    pub fn after(self, number: u32) -> u32 {
        let last = self.deals().max(1);
        let mut next = number % last + 1;
        while !self.has(next) && next != number {
            next = next % last + 1;
        }
        next
    }

    /// The cards of a deal, in the order they are dealt.
    pub fn cards(self, number: u32) -> Vec<Card> {
        let seed = self
            .seeds()
            .and_then(|seeds| seeds.get(number.checked_sub(1)? as usize).copied())
            .unwrap_or(number);
        shuffled(self.pack(), seed)
    }

    fn pack(self) -> Vec<Card> {
        let suits: &[Suit] = match self {
            Self::KlondikeOne | Self::KlondikeThree | Self::FreeCell => {
                return (0..52).filter_map(Card::from_index).collect();
            }
            Self::SpiderOne => &[Suit::Spades],
            Self::SpiderTwo => &[Suit::Spades, Suit::Hearts],
            Self::SpiderFour => &[Suit::Spades, Suit::Hearts, Suit::Diamonds, Suit::Clubs],
        };
        // Always eight suits' worth: two packs, however few suits are used.
        std::iter::repeat_n(suits, 8 / suits.len())
            .flatten()
            .flat_map(|suit| {
                let place = Suit::ALL.iter().position(|other| other == suit);
                let place = place.and_then(|place| u8::try_from(place).ok());
                (0..13).filter_map(move |rank| Card::from_index(rank * 4 + place?))
            })
            .collect()
    }
}

/// The shuffle `FreeCell` deals have been numbered by for decades, so a number
/// from a book or a friend deals the same cards here.
fn shuffled(mut pack: Vec<Card>, seed: u32) -> Vec<Card> {
    let mut state = seed;
    let mut out = Vec::with_capacity(pack.len());
    while let Some(left) = u32::try_from(pack.len()).ok().filter(|&left| left > 0) {
        state = state.wrapping_mul(214_013).wrapping_add(2_531_011);
        out.push(pack.swap_remove((((state >> 16) & 0x7fff) % left) as usize));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn short(card: Card) -> String {
        let rank = b"A23456789TJQK"[usize::from(card.rank()) - 1] as char;
        let suit = b"CDHS"[usize::from(card.index() % 4)] as char;
        format!("{rank}{suit}")
    }

    #[test]
    fn freecell_deal_one_is_the_deal_everybody_knows_as_number_one() {
        let cards = Variant::FreeCell.cards(1);
        let first: Vec<_> = cards[..16].iter().map(|&card| short(card)).collect();
        assert_eq!(
            first.join(" "),
            "JD 2D 9H JC 5D 7H 7C 5H KD KC 9S 5S AD QC KH 3H"
        );
    }

    #[test]
    fn the_list_of_deals_reads_and_holds_enough_of_every_game() {
        read(LIST).expect("the list can be read");
        for variant in Variant::ALL {
            assert!(
                variant.deals() >= 100,
                "{variant:?} has {}",
                variant.deals()
            );
            assert!(variant.has(1) && variant.has(variant.deals()));
            assert!(!variant.has(0) && !variant.has(variant.deals() + 1));
        }
        assert!(!Variant::FreeCell.has(11_982));
    }

    #[test]
    fn the_deal_after_the_last_is_the_first_and_none_left_out_is_dealt() {
        for variant in Variant::ALL {
            assert_eq!(variant.after(0), 1);
            assert_eq!(variant.after(variant.deals()), 1);
        }
        for &gone in &list().left_out {
            let next = Variant::FreeCell.after(gone - 1);
            assert!(next > gone && Variant::FreeCell.has(next));
        }
    }

    #[test]
    fn every_pack_has_the_right_cards_and_no_others() {
        for variant in Variant::ALL {
            let mut cards = variant.cards(1);
            let size = if variant.is_spider() { 104 } else { 52 };
            assert_eq!(cards.len(), size, "{variant:?}");
            cards.sort_unstable();
            cards.dedup();
            let kinds = match variant {
                Variant::SpiderOne => 13,
                Variant::SpiderTwo => 26,
                _ => 52,
            };
            assert_eq!(cards.len(), kinds, "{variant:?}");
        }
    }

    #[test]
    fn a_damaged_list_is_refused() {
        assert!(read("klondike: 1 two").is_none());
        assert!(read("whist: 1 2").is_none());
        assert!(read("freecell:").is_none());
    }
}
