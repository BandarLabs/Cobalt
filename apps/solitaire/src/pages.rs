//! The two pages that are set as print: where a game is chosen, and the pack
//! laid out in order once a game has been won.
use crate::rules::Variant;
use crate::saved::{family, FAMILIES};
use crate::table::{link, Area};
use kobo_pieces::print::{self, double_rule, Cut, Scale, Setting};
use kobo_pieces::{Canvas, Card, Deck, Suit, INK, PAPER};
use kobo_sdk::PictureLink;

/// What the page a game is chosen from says about one of the three.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Band {
    /// The version of the game that Start would deal.
    pub chosen: Variant,
    pub line: String,
}

/// The page a game is chosen from. `open` is the band whose game would start.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Choice {
    pub bands: [Band; FAMILIES],
    pub open: usize,
    pub size: (i32, i32),
}

/// Where the words of a band begin, on a page 1072 pixels wide.
const LEFT: i32 = 424;

/// The names the bands are tapped by.
pub const BANDS: [&str; FAMILIES] = ["game-klondike", "game-freecell", "game-spider"];

const fn versions(band: usize) -> &'static [(Variant, &'static str)] {
    match band {
        0 => &[
            (Variant::KlondikeOne, "Turn one"),
            (Variant::KlondikeThree, "Turn three"),
        ],
        1 => &[(Variant::FreeCell, "Four cells")],
        _ => &[
            (Variant::SpiderOne, "One suit"),
            (Variant::SpiderTwo, "Two suits"),
            (Variant::SpiderFour, "Four suits"),
        ],
    }
}

/// The hand beside each name: what a column of that game is built like.
fn hand(band: usize) -> Vec<Card> {
    let cards: &[(u8, Suit)] = match band {
        0 => &[
            (13, Suit::Spades),
            (12, Suit::Hearts),
            (11, Suit::Clubs),
            (10, Suit::Diamonds),
        ],
        1 => &[
            (1, Suit::Clubs),
            (1, Suit::Diamonds),
            (1, Suit::Hearts),
            (1, Suit::Spades),
        ],
        _ => &[
            (4, Suit::Spades),
            (3, Suit::Spades),
            (2, Suit::Spades),
            (1, Suit::Spades),
        ],
    };
    cards
        .iter()
        .filter_map(|&(rank, suit)| card(rank, suit))
        .collect()
}

fn card(rank: u8, suit: Suit) -> Option<Card> {
    let suit = Suit::ALL.iter().position(|&other| other == suit)?;
    Card::from_index((rank - 1) * 4 + u8::try_from(suit).ok()?)
}

impl Choice {
    fn scale(&self) -> Scale {
        Scale::new(self.size, 960)
    }

    fn band(&self, band: usize) -> (i32, i32) {
        let head = self.scale().px(8);
        let tall = (self.size.1 - head) / 3;
        (head + i32::try_from(band).unwrap_or(0) * tall, tall)
    }

    /// Where the versions of a game stand in its band.
    fn chips(&self, band: usize) -> Vec<(Variant, &'static str, Area)> {
        let px = |length| self.scale().px(length);
        let (top, tall) = self.band(band);
        let left = px(LEFT);
        let gap = px(14);
        let width = (self.size.0 - px(44) - left - 2 * gap) / 3;
        versions(band)
            .iter()
            .zip(0..)
            .map(|(&(variant, label), at)| {
                let area = Area {
                    x: left + at * (width + gap),
                    y: top + tall / 2 + px(34),
                    width,
                    height: px(92),
                };
                (variant, label, area)
            })
            .collect()
    }

    pub fn links(&self) -> Vec<PictureLink> {
        let (width, height) = self.size;
        let mut links = Vec::new();
        for (band, name) in BANDS.into_iter().enumerate() {
            let (y, tall) = self.band(band);
            let whole = Area {
                x: 0,
                y,
                width,
                height: tall,
            };
            links.extend(link(name, whole, width, height));
            for (variant, _, area) in self.chips(band) {
                links.extend(link(variant.key(), area, width, height));
            }
        }
        links
    }

    pub fn draw(&self) -> Vec<u8> {
        let scale = self.scale();
        let px = |length| scale.px(length);
        let mut canvas = Canvas::new(self.size.0, self.size.1);
        let deck = Deck::new(px(126));
        for (band, words) in self.bands.iter().enumerate() {
            let (top, tall) = self.band(band);
            // The bar over the page has a line of its own.
            if band > 0 {
                let wide = self.size.0 - 2 * px(44);
                canvas.rule(px(44), top, wide, px(2).max(1), INK);
            }
            let middle = top + tall / 2;
            let pivot = (px(212), middle + px(142));
            deck.fan(&mut canvas, &hand(band), pivot, px(66), (-30.0, 30.0));
            let left = px(LEFT);
            let room = self.size.0 - px(44) - left;
            let name = Setting::new(px(88), Cut::Heading);
            print::write(
                &mut canvas,
                words.chosen.name(),
                left,
                middle - px(48),
                name,
            );
            let line = print::fitted(&words.line, room, Setting::new(px(37), Cut::Text));
            print::write(&mut canvas, &words.line, left, middle + px(8), line);
            for (variant, label, area) in self.chips(band) {
                let on = band == self.open && variant == words.chosen;
                let radius = f32::from(i16::try_from(px(10)).unwrap_or(0));
                let whole = (area.x, area.y, area.width, area.height);
                if on {
                    canvas.block(area.x, area.y, area.width, area.height, radius, INK);
                } else {
                    canvas.ring(whole, radius, px(2).max(1), INK);
                }
                let label_room = area.width - px(16);
                let set = Setting::new(px(33), if on { Cut::Heading } else { Cut::Text });
                let set = print::fitted(label, label_room, set).tone(if on { PAPER } else { INK });
                print::centred(
                    &mut canvas,
                    label,
                    area.x + area.width / 2,
                    area.y + area.height / 2 + set.capital() / 2,
                    set,
                );
            }
        }
        canvas.into_grey()
    }
}

/// The words over the pack when a game has been won.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Won {
    pub title: String,
    pub line: String,
    pub tally: String,
}

impl Won {
    /// Every suit held out as a fan, from its ace to its king, and still.
    pub fn draw(&self, suits: &[Suit], size: (i32, i32)) -> Vec<u8> {
        let scale = Scale::new(size, 980);
        let px = |length| scale.px(length);
        let mut canvas = Canvas::new(size.0, size.1);
        let middle = size.0 / 2;
        // What the page has over the height it was drawn for goes between the
        // words and the cards.
        let spare = (size.1 - px(980)).max(0);
        double_rule(&mut canvas, scale, px(12));
        let room = size.0 - 2 * px(44);
        let set = |text: &str, size, cut| print::fitted(text, room, Setting::new(px(size), cut));
        let title = set(&self.title, 124, Cut::Heading);
        print::centred(&mut canvas, &self.title, middle, spare / 6 + px(150), title);
        let line = set(&self.line, 44, Cut::Italic);
        print::centred(&mut canvas, &self.line, middle, spare / 6 + px(218), line);

        let pairs = suits.len() <= 4;
        let rows: &[usize] = if pairs { &[2, 2] } else { &[3, 2, 3] };
        let deck = Deck::new(px(if pairs { 134 } else { 88 }));
        let reach = deck.width() / 2;
        let tall = deck.height() + reach;
        let top = px(262) + spare / 2;
        let foot = size.1 - px(78) - spare / 6;
        let count = i32::try_from(rows.len()).unwrap_or(1);
        let step = (foot - top) / count;
        let mut suits = suits.iter();
        for (&across, row) in rows.iter().zip(0..) {
            let wide = size.0 / i32::try_from(across.max(1)).unwrap_or(1);
            // A row of two stands under the gaps of a row of three.
            let wide = if across == 2 && !pairs {
                size.0 / 3
            } else {
                wide
            };
            let across = i32::try_from(across).unwrap_or(1);
            let left = middle - wide * (across - 1) / 2;
            for column in 0..across {
                let Some(&suit) = suits.next() else {
                    break;
                };
                let hand: Vec<Card> = (1..=13).filter_map(|rank| card(rank, suit)).collect();
                let pivot = (left + column * wide, top + row * step + (step + tall) / 2);
                deck.fan(&mut canvas, &hand, pivot, reach, (-54.0, 54.0));
            }
        }
        let tally = set(&self.tally, 37, Cut::Text);
        let foot = size.1 - px(28);
        print::centred(&mut canvas, &self.tally, middle, foot, tally);
        canvas.into_grey()
    }
}

/// The suits in the order the table keeps them, or a Spider game's runs.
pub fn suits(variant: Variant, runs: &[Suit]) -> Vec<Suit> {
    if family(variant) == 2 {
        runs.to_vec()
    } else {
        crate::rules::HOMES.to_vec()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn choice(size: (i32, i32)) -> Choice {
        let band = |chosen| Band {
            chosen,
            line: "Deal 15,401 under way, 1,134 moves. Starting another replaces it.".to_owned(),
        };
        Choice {
            bands: [
                band(Variant::KlondikeThree),
                band(Variant::FreeCell),
                band(Variant::SpiderOne),
            ],
            open: 0,
            size,
        }
    }

    #[test]
    fn every_version_of_every_game_has_a_tap_area_a_finger_wide() {
        for (size, least) in [((1072, 1010), 83), ((758, 700), 58), ((1072, 880), 80)] {
            let links = choice(size).links();
            assert_eq!(links.len(), 9);
            let bounds = (size.0.unsigned_abs(), size.1.unsigned_abs());
            for link in links {
                assert!(link.fits(bounds), "{size:?} {link:?}");
                assert!(link.height >= least && link.width >= least, "{link:?}");
            }
        }
    }

    #[test]
    fn the_chosen_game_is_the_only_one_that_changes_when_another_is_tapped() {
        let mut page = choice((758, 700));
        let first = page.draw();
        page.open = 1;
        let second = page.draw();
        let (last_band, _) = page.band(2);
        let start = usize::try_from(last_band * 758).unwrap();
        assert_ne!(first[..start], second[..start]);
        assert_eq!(first[start..], second[start..]);
    }

    #[test]
    fn a_won_page_holds_every_suit_at_both_sizes_of_panel() {
        let words = Won {
            title: "Klondike 2,113".to_owned(),
            line: "Every card is home in 1,134 moves".to_owned(),
            tally: "2,113 of 2,113 deals won".to_owned(),
        };
        for size in [(1072, 1040), (758, 720)] {
            for suits in [Suit::ALL.to_vec(), vec![Suit::Spades; 8]] {
                let page = words.draw(&suits, size);
                assert_eq!(i32::try_from(page.len()).unwrap(), size.0 * size.1);
                let ink = page.iter().filter(|&&grey| grey < 128).count();
                assert!(ink * 12 > page.len(), "{size:?} {ink}");
            }
        }
    }
}
