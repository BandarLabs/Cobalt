//! Pieces that have been drawn, kept for the next picture they are on.
//!
//! Drawing a court card or a tile from its engraving is far slower than
//! laying it down. A table lays the same few dozen pieces down again after
//! every tap, so each is drawn the first time it is wanted at a size.
use crate::draw::Canvas;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

/// What a piece is, its size, and which of its kind.
pub type Name = (&'static str, (i32, i32), u8);

/// The pixels kept before all are let go and drawing starts again: a pack at
/// two sizes, or the tiles at three.
const MOST: usize = 5_000_000;

thread_local! {
    static PIECES: RefCell<HashMap<Name, Rc<Canvas>>> = RefCell::new(HashMap::new());
}

pub fn kept(name: Name, draw: impl FnOnce() -> Canvas) -> Rc<Canvas> {
    if let Some(piece) = PIECES.with(|pieces| pieces.borrow().get(&name).cloned()) {
        return piece;
    }
    let piece = Rc::new(draw());
    PIECES.with(|pieces| {
        let mut pieces = pieces.borrow_mut();
        let held: usize = pieces.values().map(|piece| piece.pixels()).sum();
        if held + piece.pixels() > MOST {
            pieces.clear();
        }
        pieces.insert(name, Rc::clone(&piece));
    });
    piece
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_piece_is_drawn_once_until_there_are_too_many() {
        let mut drawn = 0;
        let mut ask = |index: u8| {
            kept(("test", (1000, 1000), index), || {
                drawn += 1;
                Canvas::new(1000, 1000)
            });
            drawn
        };
        assert_eq!((ask(0), ask(0), ask(1), ask(0)), (1, 1, 2, 2));
        for index in 2..6 {
            ask(index);
        }
        assert_eq!(ask(0), 7);
    }
}
