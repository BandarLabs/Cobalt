//! Guess the move: the game is played through, and at each turn of the side
//! the owner chose the board waits for the move that was really played.

use crate::chess;
use crate::library::Tally;
use crate::table::Table;
use crate::tree::{Game, START};
use kobo_sdk::Context;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Stage {
    /// The board waits for a move.
    #[default]
    Asking,
    /// The notes to the move on the board are being read.
    Reading,
    /// There are no more moves to ask for.
    Over,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Guess {
    pub tally: Tally,
    pub stage: Stage,
    /// The square of the man that was picked up.
    pub lifted: Option<u8>,
    /// What the last try came to.
    pub said: String,
}

/// Whether there is a move to ask that side for, from `node` on.
pub fn possible(game: &Game, node: usize, black: bool) -> bool {
    let mut at = node;
    while let Some(next) = game.nodes[at].next {
        if game.to_move(at).is_black() == black && game.nodes[next].squares.is_some() {
            return true;
        }
        at = next;
    }
    false
}

impl Table {
    /// Starts guessing one side's moves from the move on the board.
    pub fn start_guessing(&mut self, context: &Context, black: bool) {
        let node = self.main_node();
        self.guess = Some(Guess {
            tally: Tally {
                black,
                ..Tally::default()
            },
            ..Guess::default()
        });
        self.go(context, node, None);
        self.go_on(context);
    }

    /// Goes back to reading, at the move the round had reached.
    pub fn stop_guessing(&mut self, context: &Context) {
        self.guess = None;
        self.measure_again(context);
    }

    /// Takes up a round that was left.
    pub fn resume_guessing(&mut self, context: &Context, tally: Tally) {
        let entry = &self.game.nodes[self.node];
        // A note that may not have been read to its end is shown once more
        // rather than lost.
        let noted = self.node != START && !entry.notes.is_empty() && tally.tries == 0;
        let asking = !noted && self.game.to_move(self.node).is_black() == tally.black;
        let more = possible(&self.game, self.node, tally.black);
        self.guess = Some(Guess {
            tally,
            stage: match (more, asking) {
                (false, _) => Stage::Over,
                (true, true) => Stage::Asking,
                (true, false) => Stage::Reading,
            },
            ..Guess::default()
        });
        self.settle(context);
    }

    /// Plays the other side's moves until there is a note to read, a move to
    /// ask for, or nothing left.
    fn go_on(&mut self, context: &Context) {
        loop {
            let Some(guess) = &self.guess else {
                return;
            };
            let black = guess.tally.black;
            let next = self.game.nodes[self.node].next;
            let stage = match next {
                None => Stage::Over,
                Some(next)
                    if self.game.to_move(self.node).is_black() == black
                        && self.game.nodes[next].squares.is_some() =>
                {
                    Stage::Asking
                }
                Some(next) => {
                    self.go(context, next, None);
                    if self.game.nodes[self.node].notes.is_empty() {
                        continue;
                    }
                    Stage::Reading
                }
            };
            if let Some(guess) = &mut self.guess {
                guess.stage = stage;
                guess.lifted = None;
            }
            return;
        }
    }

    /// Goes on from the notes being read. Says whether anything changed.
    pub fn read_on(&mut self, context: &Context, forward: bool) -> bool {
        if self.guess.as_ref().map(|guess| guess.stage) != Some(Stage::Reading) {
            return false;
        }
        if !forward {
            let moved = self.page > 0;
            self.page = self.page.saturating_sub(1);
            return moved;
        }
        if self.page + 1 < self.pages.len() {
            self.page += 1;
            return true;
        }
        if let Some(guess) = &mut self.guess {
            guess.said.clear();
        }
        self.go_on(context);
        true
    }

    /// A tap on a square while the board waits for a move. Says whether
    /// anything on the screen changed.
    pub fn touch(&mut self, context: &Context, square: u8) -> bool {
        let Some(next) = self.game.nodes[self.node].next else {
            return false;
        };
        let Some(position) = self.game.nodes[self.node].position.clone() else {
            return false;
        };
        let Some(guess) = &mut self.guess else {
            return false;
        };
        if guess.stage != Stage::Asking {
            return false;
        }
        let men = chess::men_of(&position);
        let there = men[usize::from(square.min(63))];
        let own = there != b' ' && there.is_ascii_lowercase() == guess.tally.black;
        let Some(from) = guess.lifted else {
            if own {
                guess.lifted = Some(square);
            }
            return own;
        };
        if own && !chess::destinations(&position, from).contains(&square) {
            // The same man put down again, or another one instead.
            guess.lifted = (from != square).then_some(square);
            return true;
        }
        guess.lifted = None;
        let Some(tried) = chess::play_squares(&position, from, square) else {
            return true;
        };
        if self.game.nodes[next].squares == Some((from, square)) {
            if guess.tally.tries == 0 {
                guess.tally.first += 1;
            }
            guess.said = format!("{} is right.", self.game.label(next));
            self.found(context, next);
            return true;
        }
        guess.tally.tries += 1;
        let noted = [self.node, next]
            .into_iter()
            .flat_map(|node| self.game.lines_at(node))
            .any(|first| {
                self.game.nodes[first].parent == self.node
                    && self.game.nodes[first].squares == Some((from, square))
            });
        guess.said = if noted {
            format!("{} is in the notes, not in the game.", tried.san)
        } else {
            format!("{} was not played.", tried.san)
        };
        true
    }

    /// Plays the move for an owner who gives it up.
    pub fn show_move(&mut self, context: &Context) {
        let Some(next) = self.game.nodes[self.node].next else {
            return;
        };
        let Some(guess) = &mut self.guess else {
            return;
        };
        if guess.stage != Stage::Asking {
            return;
        }
        guess.said = format!("The move was {}.", self.game.label(next));
        self.found(context, next);
    }

    fn found(&mut self, context: &Context, next: usize) {
        if let Some(guess) = &mut self.guess {
            guess.tally.asked += 1;
            guess.tally.tries = 0;
        }
        self.go(context, next, None);
        if self.game.nodes[next].notes.is_empty() {
            self.go_on(context);
        } else if let Some(guess) = &mut self.guess {
            guess.stage = Stage::Reading;
            guess.lifted = None;
        }
    }

    /// The line at the top while guessing: what the last try came to while its
    /// note is being read, and otherwise how the round is going.
    pub fn standing(&self) -> String {
        let Some(guess) = &self.guess else {
            return self.label.name.clone();
        };
        if guess.stage == Stage::Reading && !guess.said.is_empty() {
            return guess.said.clone();
        }
        if guess.tally.asked == 0 {
            let side = if guess.tally.black { "Black" } else { "White" };
            return format!("Guess {side}\u{2019}s moves");
        }
        format!(
            "{} of {} at the first try",
            guess.tally.first, guess.tally.asked
        )
    }

    /// The words under the board while a move is being asked for. A page
    /// with little room under the board gets the brief ones.
    pub fn question(&self, brief: bool) -> String {
        let Some(guess) = &self.guess else {
            return String::new();
        };
        let mut words = Vec::new();
        let tried = guess.stage == Stage::Asking && guess.tally.tries > 0;
        if !guess.said.is_empty() && (tried || !brief) {
            words.push(guess.said.clone());
        }
        if guess.stage == Stage::Over {
            words.push(score(&guess.tally));
        } else if !tried && self.node != START {
            words.push(format!(
                "{} played {}.",
                self.game.to_move(self.node).other().name(),
                self.game.label(self.node)
            ));
        } else if words.is_empty() {
            words.push(format!("{} to move.", self.game.to_move(self.node).name()));
        }
        if guess.stage == Stage::Asking && guess.tally.tries > 1 && !brief {
            if let Some(next) = self.game.nodes[self.node].next {
                words.push(hint(&self.game.nodes[next].san).to_owned());
            }
        }
        words.join(" ")
    }
}

/// Which kind of man moves, said after the second wrong try.
fn hint(san: &str) -> &'static str {
    match san.as_bytes().first() {
        Some(b'K') => "The king moves.",
        Some(b'Q') => "The queen moves.",
        Some(b'R') => "A rook moves.",
        Some(b'B') => "A bishop moves.",
        Some(b'N') => "A knight moves.",
        Some(b'O') => "The king castles.",
        _ => "A pawn moves.",
    }
}

pub fn score(tally: &Tally) -> String {
    match (tally.first, tally.asked) {
        (_, 0) => "There are no more moves to guess.".to_owned(),
        (first, asked) => {
            format!("The game ends here. {first} of {asked} found at the first try.")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moves_can_be_guessed_only_while_that_side_has_some_left() {
        let game = crate::pgn::read(b"1. e4 e5 2. Nf3 *");
        let moves = game.moves();
        assert!(possible(&game, START, false));
        assert!(possible(&game, START, true));
        assert!(possible(&game, moves[0], true));
        assert!(!possible(&game, moves[1], true));
        assert!(possible(&game, moves[1], false));
        assert!(!possible(&game, moves[2], false));
    }

    #[test]
    fn a_hint_names_the_kind_of_man_and_not_the_move() {
        assert_eq!(hint("Nf3"), "A knight moves.");
        assert_eq!(hint("exd5"), "A pawn moves.");
        assert_eq!(hint("O-O-O"), "The king castles.");
    }

    #[test]
    fn the_score_is_said_in_words() {
        let tally = Tally {
            asked: 9,
            first: 4,
            ..Tally::default()
        };
        assert!(score(&tally).contains("4 of 9"));
        assert!(!score(&Tally::default()).contains("0 of 0"));
    }
}
