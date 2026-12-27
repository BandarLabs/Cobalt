//! Finds the notices a page puts in front of what it says: the question about
//! cookies, and the invitation to sign up.
//!
//! They are answered on the computer and are nothing to read, and there are
//! often more words in one than in the page behind it.

use crate::piece::{count, Kind, Piece, Role};

/// What somebody is asked to press, by how it begins in the languages the
/// question is most often put in.
const ANSWERS: &[&str] = &[
    "accept",
    "agree",
    "allow",
    "reject",
    "decline",
    "manage",
    "got it",
    "ok",
    "consent",
    "akzept",
    "zustimm",
    "ablehn",
    "einverstanden",
    "accetta",
    "rifiut",
    "acept",
    "rechaz",
    "aceit",
    "rejeit",
    "tout accepter",
    "refus",
    "continuer sans",
    "accepter",
    "akkoord",
    "weiger",
    "godta",
    "godk",
    "同意",
    "拒否",
    "接受",
    "동의",
];

/// The page without them.
#[must_use]
pub fn removed(mut page: Piece) -> Piece {
    let mut path = Vec::new();
    if let Some(found) = look(&page, &mut path).notice {
        take_out(&found, &mut page);
    }
    page
}

#[derive(Default)]
struct Found {
    letters: usize,
    asks: bool,
    answers: bool,
    title: bool,
    /// The smallest box that holds both the question and its answers.
    notice: Option<Vec<usize>>,
}

fn look(piece: &Piece, path: &mut Vec<usize>) -> Found {
    let mut found = Found {
        letters: count(&piece.value),
        ..Found::default()
    };
    if piece.role == Role::Text {
        found.asks = asks_about_cookies(&piece.value);
        return found;
    }
    found.title = piece.role == Role::Heading && piece.level == 1;
    let is_pressed = matches!(piece.role, Role::Button | Role::Link);
    let mut words = if is_pressed {
        format!("{}{}", piece.title, piece.label)
    } else {
        String::new()
    };
    for (index, child) in piece.children.iter().enumerate() {
        path.push(index);
        let inside = look(child, path);
        path.pop();
        if found.notice.is_none() {
            found.notice = inside.notice;
        }
        found.letters += inside.letters;
        found.asks |= inside.asks;
        found.answers |= inside.answers;
        found.title |= inside.title;
        if is_pressed && count(&words) < 40 {
            words.push_str(&child.value);
        }
    }
    if is_pressed {
        let said = words.trim().to_lowercase();
        found.answers = count(&said) < 40 && ANSWERS.iter().any(|answer| said.starts_with(answer));
    }
    let is_dialog = piece.kind == Kind::Dialog;
    if found.asks
        && found.answers
        && (piece.role == Role::Group || is_dialog)
        && !path.is_empty()
        && (is_dialog || found.notice.is_none() && !found.title && found.letters < 5000)
    {
        found.notice = Some(path.clone());
    }
    found
}

fn asks_about_cookies(words: &str) -> bool {
    words
        .as_bytes()
        .windows(6)
        .any(|part| part.eq_ignore_ascii_case(b"cookie"))
}

fn take_out(path: &[usize], piece: &mut Piece) {
    match path {
        [] => {}
        [last] => {
            piece.children.remove(*last);
        }
        [next, rest @ ..] => take_out(rest, &mut piece.children[*next]),
    }
}
