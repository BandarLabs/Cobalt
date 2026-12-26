//! Draws the pack and the tiles at the sizes the games use, for looking at.
//!
//! `cargo run -p kobo-pieces --example sheet OUT.png cards 142`
use kobo_pieces::{Canvas, Card, Deck, Kind, Tiles, KINDS};
use std::error::Error;

fn cards(width: i32) -> Canvas {
    let deck = Deck::new(width);
    let (across, down) = (deck.width() + 12, deck.height() + 16);
    let mut canvas = Canvas::new(across * 13 + 12, down * 5 + 16);
    for index in 0..52u8 {
        let place = |n: u8| i32::from(n);
        if let Some(card) = Card::from_index(index) {
            let (x, y) = (12 + place(index / 4) * across, 16 + place(index % 4) * down);
            deck.face(&mut canvas, card, x, y);
        }
    }
    let y = 16 + 4 * down;
    deck.back(&mut canvas, 12, y);
    for (suit, x) in kobo_pieces::Suit::ALL.into_iter().zip(1..) {
        deck.space(&mut canvas, Some(suit), 12 + x * across, y);
    }
    let x = 12 + 6 * across;
    deck.shadow(&mut canvas, x, y, deck.height());
    let (left, up) = deck.lift();
    if let Some(card) = Card::from_index(26) {
        deck.face(&mut canvas, card, x - left, y - up);
        deck.outline(&mut canvas, x - left, y - up, deck.height());
        deck.face(&mut canvas, card, x + across, y);
        deck.target(&mut canvas, x + across, y, 6);
    }
    canvas
}

fn tiles(width: i32) -> Canvas {
    let tiles = Tiles::new(width, width * 136 / 100, 9);
    let (across, down) = (tiles.width() + 18, tiles.height() + 22);
    let mut canvas = Canvas::new(across * 9 + 18, down * 5 + 22);
    for index in 0..KINDS {
        if let Some(kind) = Kind::from_index(index) {
            let (row, column) = (i32::from(index / 9), i32::from(index % 9));
            tiles.tile(
                &mut canvas,
                kind,
                18 + column * across,
                22 + row * down,
                false,
            );
            if index < 7 {
                tiles.tile(&mut canvas, kind, 18 + column * across, 22 + 4 * down, true);
            } else if index < 9 {
                tiles.held(&mut canvas, kind, 18 + column * across, 22 + 4 * down);
            }
        }
    }
    canvas
}

fn main() -> Result<(), Box<dyn Error>> {
    let words: Vec<String> = std::env::args().skip(1).collect();
    let [out, what, width] = words.as_slice() else {
        return Err("sheet OUT.png cards|tiles WIDTH".into());
    };
    let width = width.parse()?;
    let canvas = if what == "cards" {
        cards(width)
    } else {
        tiles(width)
    };
    let size = (
        u32::try_from(canvas.width())?,
        u32::try_from(canvas.height())?,
    );
    let png = kobo_image::encode_png_grey(size.0, size.1, &canvas.into_grey())?;
    std::fs::write(out, png)?;
    Ok(())
}
