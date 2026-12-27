//! The rules pages, and how numbers and cards are put into words.
use kobo_pieces::Card;

/// A number with commas, as a printed count has them.
pub fn grouped(number: u32) -> String {
    let digits = number.to_string();
    let mut out = String::with_capacity(digits.len() + 2);
    for (at, digit) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at) % 3 == 0 {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

pub fn counted(number: usize, one: &str, many: &str) -> String {
    if number == 1 {
        format!("1 {one}")
    } else {
        format!("{number} {many}")
    }
}

pub fn capital(text: &str) -> String {
    let mut letters = text.chars();
    letters.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(letters).collect()
    })
}

pub fn card_name(card: Card) -> String {
    format!("{} of {}", card.rank_name(), card.suit().name())
}

pub const KLONDIKE_RULES: &str = "Build each suit up from its ace to its king in the four places at the top right. The game is won when all four suits are there.

In the columns, cards go down in rank and take turns in colour: a black seven on a red eight. A run of cards moves together. Only a king, or a run that starts with one, goes into an empty column.

Tap the stock to turn cards over. Only the top card of those turned can be played. When the stock runs out, tap its empty place to go through it again, as often as you like. A card already home can come back down to a column.";

pub const FREECELL_RULES: &str = "Build each suit up from its ace to its king in the four places at the top right. The game is won when all four suits are there.

In the columns, cards go down in rank and take turns in colour: a black seven on a red eight. Any card can go into an empty column. The four cells at the top left each hold one card.

A run moves together when there are enough free cells and empty columns to move it one card at a time: one card more than the free cells, and twice as many for each empty column.

The numbers are the ones FreeCell deals have long been known by, so a number from a book deals the same cards here. A number that has not been won is left out.";

pub const SPIDER_RULES: &str = "Build runs of one suit from king down to ace in the columns. A finished run is taken off the table. The game is won when all eight are gone.

A card goes on any card one rank higher, whatever its suit, but only cards of one suit move together. Any card or run can go into an empty column.

Deal a row puts one more card on every column. All ten columns need a card in them first. There are five rows to deal.";

pub const SHARED_RULES: &str = "A tap on a card moves it, with everything below it, when there is only one place it can go. When there are more, the cards are lifted out with a heavy outline, and every place they can go gets a heavy line. Tap one of those, or tap the cards again to put them back. A single card tapped twice goes home if it can.

Tap a card again after it has moved to be asked for another place instead, if there is one.

Always move at once, under the three dots, sends cards to the best place without asking.

A long column closes up to fit the page. Tap the cards in hand again to spread the column out and choose from it.

Spades and clubs are solid black. Hearts and diamonds are grey, with a dark edge, so the two colours can be told apart.

Cards that nothing on the table needs any more go home by themselves. Stop sending cards home, under the three dots, turns that off.

Hint points at one legal move. It looks one move ahead and does not promise that the game can still be won. Undo goes back to the first move, even after closing the app.

Every deal has a number, and New game goes on to the next one. A computer has won each deal at least once. Klondike, FreeCell and Spider each keep a game of their own.";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_and_cards_read_as_a_person_would_write_them() {
        assert_eq!(grouped(7), "7");
        assert_eq!(grouped(32_000), "32,000");
        assert_eq!(counted(1, "move", "moves"), "1 move");
        assert_eq!(counted(0, "move", "moves"), "0 moves");
        let queen = Card::from_index(45).unwrap();
        assert_eq!(capital(&card_name(queen)), "Queen of diamonds");
    }
}
