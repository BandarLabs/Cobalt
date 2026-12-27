//! The examples the Mac app's rules are held to, held to by these.

mod documents;
mod flowing;
mod following;
mod judging;
mod lightening;
mod standing;
mod writing;

use crate::piece::{Kind, Piece, Rect, Role};
use crate::writer::Written;

const SENTENCE: &str =
    "The kingfisher sits by the water and waits for a fish to come near enough to be caught.";

fn at(x: f64, y: f64, width: f64, height: f64) -> Rect {
    Rect::new(x, y, width, height)
}

fn words(text: &str) -> Piece {
    Piece {
        value: text.to_owned(),
        frame: at(0.0, 0.0, 100.0, 20.0),
        ..Piece::new(Role::Text)
    }
}

fn boxed(children: impl IntoIterator<Item = Piece>) -> Piece {
    Piece {
        children: children.into_iter().collect(),
        ..Piece::new(Role::Group)
    }
}

fn link(address: &str, children: impl IntoIterator<Item = Piece>) -> Piece {
    Piece {
        role: Role::Link,
        address: address.to_owned(),
        ..boxed(children)
    }
}

fn heading(level: u8, children: impl IntoIterator<Item = Piece>) -> Piece {
    Piece {
        role: Role::Heading,
        level,
        ..boxed(children)
    }
}

fn picture(address: &str, frame: Rect) -> Piece {
    Piece {
        address: address.to_owned(),
        frame,
        ..Piece::new(Role::Image)
    }
}

impl Piece {
    fn framed(mut self, x: f64, y: f64, width: f64, height: f64) -> Self {
        self.frame = at(x, y, width, height);
        self
    }

    fn kind(mut self, kind: Kind) -> Self {
        self.kind = kind;
        self
    }

    fn role(mut self, role: Role) -> Self {
        self.role = role;
        self
    }

    fn named(mut self, id: &str, class: &str) -> Self {
        self.id = id.to_owned();
        self.class = class.to_owned();
        self
    }
}

fn written(page: Piece) -> Written {
    crate::writer::write(&page.cleared(), Rect::default())
}

fn html(pieces: impl IntoIterator<Item = Piece>) -> String {
    written(boxed(pieces)).html
}
