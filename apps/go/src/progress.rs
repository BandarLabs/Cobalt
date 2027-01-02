//! Where the owner is, which problems are solved, and how stones are placed:
//! everything that is kept besides the game itself.

use std::collections::BTreeSet;
use std::fmt::Write as _;

use crate::rules::{from_letters, letters, MAX_LINES};

pub const KEY: &str = "go-place-v1";
const HEADER: &str = "go-place-v1";

/// The page to come back to.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Place {
    #[default]
    Home,
    Game,
    Problem,
    Record,
    Lesson,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Progress {
    pub place: Place,
    /// The ids of the problems solved.
    pub solved: BTreeSet<String>,
    /// The problem last worked on, and Black's right moves in it so far.
    pub problem: Option<(String, Vec<usize>)>,
    /// The record last read: its file, which game in it, and the node.
    pub record: Option<(String, usize, usize)>,
    /// Whether a stone waits to be confirmed on boards that do not need it.
    pub confirm: bool,
    /// Whether the letters and numbers round the board are left off.
    pub bare: bool,
    /// The lesson last open, and the ones finished, counted from nought.
    pub lesson: usize,
    pub learned: BTreeSet<usize>,
}

impl Progress {
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let mut text = format!(
            "{HEADER}\nplace {}\nconfirm {}\n",
            match self.place {
                Place::Home => "home",
                Place::Game => "game",
                Place::Problem => "problem",
                Place::Record => "record",
                Place::Lesson => "lesson",
            },
            if self.confirm { "yes" } else { "no" }
        );
        if let Some((id, trail)) = &self.problem {
            let _ = write!(text, "problem {id} ");
            for &point in trail {
                text.push_str(&letters(point, MAX_LINES));
            }
            text.push('\n');
        }
        if let Some((file, game, node)) = &self.record {
            let _ = writeln!(text, "record {file} {game} {node}");
        }
        if self.bare {
            text.push_str("letters no\n");
        }
        if self.lesson > 0 || !self.learned.is_empty() {
            let _ = write!(text, "lesson {}", self.lesson);
            for index in &self.learned {
                let _ = write!(text, " {index}");
            }
            text.push('\n');
        }
        text.push_str("solved");
        for id in &self.solved {
            let _ = write!(text, " {id}");
        }
        text.push('\n');
        text.into_bytes()
    }

    /// Reads it back, passing over anything this version does not know.
    #[must_use]
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let text = std::str::from_utf8(bytes).ok()?;
        let mut lines = text.lines();
        if lines.next()? != HEADER {
            return None;
        }
        let mut progress = Self::default();
        for line in lines {
            let mut words = line.split(' ');
            match words.next() {
                Some("place") => {
                    progress.place = match words.next() {
                        Some("game") => Place::Game,
                        Some("problem") => Place::Problem,
                        Some("record") => Place::Record,
                        Some("lesson") => Place::Lesson,
                        _ => Place::Home,
                    };
                }
                Some("confirm") => progress.confirm = words.next() == Some("yes"),
                Some("letters") => progress.bare = words.next() == Some("no"),
                Some("lesson") => {
                    let mut numbers = words.filter_map(|word| word.parse().ok());
                    progress.lesson = numbers.next().unwrap_or(0);
                    progress.learned = numbers.collect();
                }
                Some("solved") => {
                    progress.solved = words
                        .filter(|id| !id.is_empty())
                        .map(str::to_owned)
                        .collect();
                }
                Some("problem") => {
                    if let Some(id) = words.next().filter(|id| !id.is_empty()) {
                        let trail = words.next().unwrap_or_default().as_bytes();
                        let trail = trail
                            .chunks(2)
                            .map_while(|pair| {
                                from_letters(std::str::from_utf8(pair).ok()?, MAX_LINES)
                            })
                            .collect();
                        progress.problem = Some((id.to_owned(), trail));
                    }
                }
                Some("record") => {
                    let mut next = || words.next();
                    if let (Some(file), Some(game), Some(node)) = (next(), next(), next()) {
                        if let (Ok(game), Ok(node)) = (game.parse(), node.parse()) {
                            progress.record = Some((file.to_owned(), game, node));
                        }
                    }
                }
                _ => {}
            }
        }
        Some(progress)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_kept_comes_back() {
        let progress = Progress {
            place: Place::Problem,
            solved: ["s1", "s14"].into_iter().map(str::to_owned).collect(),
            problem: Some(("s14".to_owned(), vec![0, 20])),
            record: Some(("record-1.sgf".to_owned(), 2, 45)),
            confirm: true,
            bare: true,
            lesson: 4,
            learned: [0, 1, 4].into_iter().collect(),
        };
        assert_eq!(Progress::decode(&progress.encode()), Some(progress));
        let empty = Progress::default();
        assert_eq!(Progress::decode(&empty.encode()), Some(empty));
    }

    #[test]
    fn an_older_or_damaged_file_gives_what_it_has() {
        let old = Progress::decode(b"go-place-v1\nsolved s1 s2").expect("the oldest shape");
        assert_eq!(old.solved.len(), 2);
        assert_eq!(old.place, Place::Home);
        let strange =
            b"go-place-v1\nplace moon\nrecord x y z\nproblem\nproblem s1 aaz\nnew thing\n";
        let strange = Progress::decode(strange).expect("odd lines are passed over");
        assert_eq!(strange.record, None);
        assert_eq!(strange.problem, Some(("s1".to_owned(), vec![0])));
        assert_eq!(Progress::decode(b"other"), None);
        assert_eq!(Progress::decode(b"\xff"), None);
    }
}
