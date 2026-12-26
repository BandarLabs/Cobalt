//! Problems from two old books, to be worked out without an answer.
//!
//! The books are from 1347 and 1822 and the positions in them are nobody's
//! any more. The copies they were typed from give no answers, and few of them
//! are small enough to prove one by search, so the app does not pretend to
//! know: both sides are played on the board, as they would be over a book, and
//! the reader decides when a problem is solved.

use crate::draw::Window;
use crate::problems::Set;
use crate::rules::{from_letters, Board, Game, Move, Refusal, Stone, MAX_LINES};

const FILE: &str = include_str!("../assets/oldbooks.txt");

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Old {
    pub id: &'static str,
    pub first: Stone,
    pub window: Window,
    pub board: Board,
}

impl Old {
    #[must_use]
    pub fn set(&self) -> Set {
        if self.id.starts_with('x') {
            Set::Xuanxuan
        } else {
            Set::Gokyo
        }
    }

    /// What is asked for, as far as the book says. The first number of the
    /// second book's problems is the chapter.
    #[must_use]
    pub fn words(&self) -> String {
        let goal = match self.id.split_once('-').map(|(chapter, _)| chapter) {
            Some("g1") => " and live",
            Some("g2") => " and kill",
            Some("g3") => " and make a ko",
            Some("g4") => " and win the race",
            Some("g5") => " and catch stones too short to connect",
            Some("g6") => " and connect",
            _ => "",
        };
        format!("{} to play{goal}", self.first.name())
    }
}

#[must_use]
pub fn all() -> Vec<Old> {
    // A test reads every line, so none is ever left out here.
    FILE.lines().filter_map(old).collect()
}

fn old(line: &'static str) -> Option<Old> {
    let mut words = line.split(' ');
    let id = words.next().filter(|id| !id.starts_with('#'))?;
    let first = match words.next()? {
        "b" => Stone::Black,
        "w" => Stone::White,
        _ => return None,
    };
    let mut view = || words.next()?.parse().ok();
    let window = Window {
        lines: MAX_LINES,
        left: view()?,
        top: view()?,
        columns: view()?,
        rows: view()?,
    };
    let mut board = Board::new(MAX_LINES);
    for stone in [Stone::Black, Stone::White] {
        let places = words.next()?;
        for index in 0..places.len() / 2 {
            let at = places.get(index * 2..index * 2 + 2)?;
            board.set(from_letters(at, MAX_LINES)?, Some(stone));
        }
    }
    Some(Old {
        id,
        first,
        window,
        board,
    })
}

/// A problem from a book, with whatever has been played on it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Trying {
    pub index: usize,
    pub game: Game,
}

impl Trying {
    #[must_use]
    pub fn new(index: usize, old: &Old, played: &[usize]) -> Self {
        let mut game = Game::from_position(old.board.clone(), old.first);
        for &point in played {
            if game.play(Move::Play(point)).is_err() {
                break;
            }
        }
        Self { index, game }
    }

    /// # Errors
    ///
    /// Says why the move is against the rules.
    pub fn play(&mut self, point: usize) -> Result<(), Refusal> {
        self.game.play(Move::Play(point))
    }

    /// The moves so far, for keeping.
    #[must_use]
    pub fn trail(&self) -> Vec<usize> {
        let played = self.game.moves().iter();
        played
            .filter_map(|choice| match choice {
                Move::Play(point) => Some(*point),
                Move::Pass => None,
            })
            .collect()
    }

    /// A number on each stone played that is still there.
    #[must_use]
    pub fn labels(&self) -> Vec<(usize, String)> {
        let mut labels: Vec<(usize, String)> = Vec::new();
        for (index, point) in self.trail().into_iter().enumerate() {
            labels.retain(|(at, _)| *at != point);
            labels.push((point, (index + 1).to_string()));
        }
        labels.retain(|(at, _)| self.game.board().at(*at).is_some());
        labels
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_line_of_the_books_is_a_whole_position() {
        let all = all();
        assert_eq!(all.len(), FILE.lines().count() - 1);
        assert_eq!(
            all.iter().filter(|old| old.set() == Set::Gokyo).count(),
            520
        );
        for old in &all {
            for point in 0..old.board.size() {
                if old.board.at(point).is_some() {
                    assert!(old.window.holds(point), "{}", old.id);
                    assert!(old.board.chain(point).1 > 0, "{}", old.id);
                }
            }
        }
        let mut ids: Vec<_> = all.iter().map(|old| old.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), all.len());
    }

    #[test]
    fn both_sides_are_played_and_the_moves_come_back() {
        let all = all();
        let old = &all[0];
        let mut trying = Trying::new(0, old, &[]);
        let open: Vec<usize> = (0..361)
            .filter(|&point| old.window.holds(point) && old.board.at(point).is_none())
            .take(2)
            .collect();
        for &point in &open {
            trying.play(point).expect("an open point");
        }
        assert_eq!(trying.game.turn(), old.first);
        assert_eq!(trying.labels().len(), 2);
        assert_eq!(Trying::new(0, old, &trying.trail()), trying);
    }
}
