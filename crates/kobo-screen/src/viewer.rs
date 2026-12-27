//! A browser's own PDF viewer, found in the page it is shown as.
//!
//! The address does not always say: a paper's can end in its number, and a
//! bank's in a question. The viewer is a page of the browser's own inside the
//! page, and that is the same wherever the document came from.

use crate::piece::{Piece, Role};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Viewer {
    /// The page it is at, counted from nothing, when it says.
    pub page: Option<usize>,
}

/// The one in Chrome and everything built on it, by the name it has there.
const CHROMES: &str = "chrome-extension://mhjfbmdgcfjbbpaeojofohoefgiehjai";

impl Viewer {
    #[must_use]
    pub fn in_page(tree: &Piece) -> Option<Self> {
        find(tree, 0).map(|viewer| Self {
            page: number(viewer),
        })
    }
}

/// The document itself, without the bar over it and the small pages beside it.
///
/// A viewer has the document in a page of its own, inside the one that is the
/// viewer's, or in a box with a name.
#[must_use]
pub fn document(tree: &Piece) -> &Piece {
    let most = tree.letters() / 2;
    let mut here = tree;
    while let Some(inner) = within(here, 0).filter(|inner| inner.letters() > most) {
        here = inner;
    }
    here
}

/// The nearest page in a page, or the box a viewer without one has instead.
fn within(piece: &Piece, depth: usize) -> Option<&Piece> {
    let is_it = |child: &&Piece| child.role == Role::Page || child.id == "viewerContainer";
    if depth >= 12 {
        return None;
    }
    piece.children.iter().find(is_it).or_else(|| {
        piece
            .children
            .iter()
            .find_map(|child| within(child, depth + 1))
    })
}

fn find(piece: &Piece, depth: usize) -> Option<&Piece> {
    // It is at the top of its page, so a long article is not searched.
    if depth >= 8 {
        return None;
    }
    let is_chromes = piece.role == Role::Page && piece.address.starts_with(CHROMES);
    // Firefox draws its own out of ordinary boxes and names them. Those built
    // on Chrome are known by their names as well, where they do not say whose
    // page it is.
    let is_named = match piece.id.as_str() {
        "outerContainer" => holds("viewerContainer", piece, 0),
        "viewer" => holds("pageSelector", piece, 0),
        "document-container" => holds("plugin", piece, 0),
        _ => false,
    };
    if is_chromes || is_named {
        return Some(piece);
    }
    piece
        .children
        .iter()
        .find_map(|child| find(child, depth + 1))
}

fn holds(name: &str, piece: &Piece, depth: usize) -> bool {
    depth < 5
        && (piece.id == name
            || piece
                .children
                .iter()
                .any(|child| holds(name, child, depth + 1)))
}

fn number(piece: &Piece) -> Option<usize> {
    if piece.role == Role::Field && matches!(piece.id.as_str(), "pageSelector" | "pageNumber") {
        return piece.value.trim().parse::<usize>().ok()?.checked_sub(1);
    }
    // The pages themselves come after the bar, and have no such field.
    piece.children.iter().find_map(number)
}
