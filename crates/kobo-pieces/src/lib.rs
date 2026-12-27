//! Playing cards and tiles, drawn once so every game that uses them matches.
//!
//! A game paints its whole table into one [`Canvas`] and hands the grey bytes
//! to the runtime as a single picture. [`Deck`] and [`Tiles`] draw the pieces
//! for that at any size, and keep each finished piece, so after the first
//! table a redraw is only copying.
//!
//! The court cards and the faces of the tiles are engravings under CC0, named
//! in the README and turned into greys by `tools/art.py`. The suits are drawn
//! here, from `assets/shapes.txt`. [`print`] sets type on the same canvas, for
//! the pages a game composes itself.
//!
//! Nothing on a card or a tile depends on colour. Hearts and diamonds are grey
//! inside a dark line and spades and clubs solid black, and the court cards
//! follow their suit, so the two colours are told apart by weight.

mod art;
mod cards;
pub mod draw;
mod kept;
pub mod print;
mod shapes;
mod tiles;

pub use cards::{Card, Deck, Suit};
pub use draw::{Canvas, Mask, INK, PAPER};
pub use tiles::{Kind, Tiles, KINDS};
