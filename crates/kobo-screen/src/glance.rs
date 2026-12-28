//! What shows of a page at this moment, as shares of the part of the window it
//! has.
//!
//! A site's first page can have an essay at the foot of it that nobody has
//! ever scrolled to. What is on the page says yes to reading, and what is on
//! the screen is a slogan, a map or a game.

use crate::piece::{count, Kind, Piece, Rect, Role};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Glance {
    pub prose: f64,
    pub pictures: f64,
    pub controls: usize,
    /// Paragraphs that show, whole or in part.
    pub paragraphs: usize,
}

impl Glance {
    /// `page` is one that has been cleared, and `view` the part that shows.
    #[must_use]
    pub fn of(page: &Piece, view: Rect) -> Self {
        let mut glance = Self::default();
        if !view.is_empty() {
            glance.look(page, view);
        }
        glance
    }

    fn look(&mut self, piece: &Piece, view: Rect) {
        let share = piece
            .frame
            .shared(&view)
            .map_or(0.0, |shows| shows.area() / view.area());
        if piece.role.is_control() {
            self.controls += usize::from(share > 0.0);
        } else if matches!(piece.role, Role::Image | Role::Canvas) || piece.kind == Kind::Video {
            // An icon says nothing either way.
            if piece.frame.width > 60.0 {
                self.pictures += share;
            }
        } else if matches!(piece.role, Role::Heading | Role::Link) {
        } else if is_paragraph(piece) {
            self.prose += share;
            self.paragraphs += usize::from(share > 0.0);
        } else {
            for child in &piece.children {
                self.look(child, view);
            }
        }
    }
}

/// A box whose own words are most of what is in it, with whatever links there
/// are among them. A box with a table or headings in it has paragraphs in it
/// at most, and is not one.
fn is_paragraph(piece: &Piece) -> bool {
    if piece.role != Role::Group {
        return false;
    }
    let bare = || {
        piece
            .children
            .iter()
            .filter(|child| child.role == Role::Text)
            .map(|child| count(&child.value))
    };
    let words: usize = bare().sum();
    words >= 60
        && bare().any(|letters| letters >= 30)
        && !holds_block(piece)
        && words * 2 >= letters(piece)
}

fn holds_block(piece: &Piece) -> bool {
    piece.children.iter().any(|child| {
        matches!(
            child.role,
            Role::Heading | Role::List | Role::Table | Role::Image | Role::TextArea | Role::Page
        ) || holds_block(child)
    })
}

fn letters(piece: &Piece) -> usize {
    if piece.role == Role::Text {
        count(&piece.value)
    } else {
        piece.children.iter().map(letters).sum()
    }
}

/// Whether a point is on the words of the page, and not on a picture, a button
/// or a headline that leads somewhere.
#[must_use]
pub fn is_text(x: f64, y: f64, page: &Piece) -> bool {
    if page.role == Role::Text {
        return count(&page.value) > 20 && page.frame.holds(x, y);
    }
    page.role != Role::Link
        && !page.role.is_control()
        && page.children.iter().any(|child| is_text(x, y, child))
}
