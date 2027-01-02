//! One cryptogram's progress: what each code letter is taken to mean.

use crate::quotes::Quote;

/// How many steps Undo goes back.
const HISTORY: usize = 100;

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Progress {
    /// The letter each code letter is taken for, by the code letter's number.
    pub guesses: [Option<usize>; 26],
    /// The place in the quotation being worked on, counted in letters.
    pub at: usize,
    /// How many letters were given on request.
    pub shown: u32,
    /// How often the mistakes were asked for.
    pub checked: u32,
    /// Whether it was solved once, which clearing the letters does not undo.
    pub solved_once: bool,
}

/// What putting in a letter did.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Entered {
    Set,
    /// The letter stood for another code letter and has been taken from it.
    Moved {
        from: usize,
    },
    /// Nothing is left to fill, and something is wrong.
    FilledWithMistakes,
    Solved,
}

impl Progress {
    /// The code letter being worked on.
    pub fn code(&self, quote: &Quote) -> usize {
        let coded = quote.coded();
        coded
            .get(self.at)
            .or_else(|| coded.first())
            .copied()
            .unwrap_or(0)
    }

    pub fn started(&self) -> bool {
        self.shown > 0 || self.guesses.iter().any(Option::is_some)
    }

    pub fn solved(&self, quote: &Quote) -> bool {
        quote
            .coded()
            .iter()
            .all(|code| self.guesses[*code] == Some(quote.meaning(*code)))
    }

    fn filled(&self, quote: &Quote) -> bool {
        quote
            .coded()
            .iter()
            .all(|code| self.guesses[*code].is_some())
    }

    /// The code letters whose guess is wrong.
    pub fn mistakes(&self, quote: &Quote) -> Vec<usize> {
        (0..26)
            .filter(|code| self.guesses[*code].is_some_and(|guess| guess != quote.meaning(*code)))
            .collect()
    }

    /// Takes the current code letter for `letter`, everywhere it appears.
    pub fn enter(&mut self, quote: &Quote, letter: usize) -> Entered {
        let code = self.code(quote);
        // Two code letters never mean the same letter, so the old place gives
        // it up. Leaving both would hide which of them was meant.
        let from = (0..26).find(|other| *other != code && self.guesses[*other] == Some(letter));
        if let Some(from) = from {
            self.guesses[from] = None;
        }
        self.guesses[code] = Some(letter);
        self.settle(quote, from)
    }

    fn settle(&mut self, quote: &Quote, from: Option<usize>) -> Entered {
        if self.solved(quote) {
            self.solved_once = true;
            return Entered::Solved;
        }
        self.step_on(quote);
        if self.filled(quote) {
            return Entered::FilledWithMistakes;
        }
        from.map_or(Entered::Set, |from| Entered::Moved { from })
    }

    /// Moves to the next place with nothing over it, going round to the start.
    fn step_on(&mut self, quote: &Quote) {
        let coded = quote.coded();
        let count = coded.len();
        if let Some(next) = (1..count)
            .map(|step| (self.at + step) % count)
            .find(|place| self.guesses[coded[*place]].is_none())
        {
            self.at = next;
        }
    }

    pub fn clear(&mut self, quote: &Quote) {
        self.guesses[self.code(quote)] = None;
    }

    /// Puts in the right letter for the current code letter, or for the next
    /// one still open when this one is right already. Returns the code letter.
    pub fn show_letter(&mut self, quote: &Quote) -> (usize, Entered) {
        let coded = quote.coded();
        let right = |place: usize| self.guesses[coded[place]] == Some(quote.meaning(coded[place]));
        let place = (0..coded.len())
            .map(|step| (self.at + step) % coded.len())
            .find(|place| !right(*place))
            .unwrap_or(self.at);
        self.at = place;
        self.shown = self.shown.saturating_add(1);
        let code = coded[place];
        (code, self.enter(quote, quote.meaning(code)))
    }

    pub fn restart(&mut self) {
        *self = Self {
            solved_once: self.solved_once,
            ..Self::default()
        };
    }
}

/// The letters as they stood before each change, for Undo.
#[derive(Debug, Default)]
pub struct History(Vec<([Option<usize>; 26], usize)>);

impl History {
    pub fn remember(&mut self, game: &Progress) {
        if self.0.len() == HISTORY {
            self.0.remove(0);
        }
        self.0.push((game.guesses, game.at));
    }

    /// Puts the last remembered letters back, or says there are none.
    pub fn undo(&mut self, game: &mut Progress) -> bool {
        let Some((guesses, at)) = self.0.pop() else {
            return false;
        };
        game.guesses = guesses;
        game.at = at;
        true
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::quotes::all;

    /// Fills in the right letters, all but the last `leave` code letters.
    fn fill(game: &mut Progress, quote: &Quote, leave: usize) {
        let mut codes: Vec<usize> = quote.coded();
        codes.sort_unstable();
        codes.dedup();
        for code in &codes[..codes.len() - leave] {
            game.at = quote.coded().iter().position(|c| c == code).unwrap();
            game.enter(quote, quote.meaning(*code));
        }
    }

    #[test]
    fn a_letter_goes_in_everywhere_and_the_next_empty_place_is_chosen() {
        let quote = &all()[0];
        let mut game = Progress::default();
        let first = game.code(quote);
        assert_eq!(game.enter(quote, 4), Entered::Set);
        assert_eq!(game.guesses[first], Some(4));
        assert_ne!(game.code(quote), first);
        assert!(game.guesses[game.code(quote)].is_none());
    }

    #[test]
    fn a_letter_used_twice_is_taken_from_where_it_was() {
        let quote = &all()[0];
        let mut game = Progress::default();
        let first = game.code(quote);
        game.enter(quote, 4);
        let second = game.code(quote);
        assert_eq!(game.enter(quote, 4), Entered::Moved { from: first });
        assert_eq!(game.guesses[first], None);
        assert_eq!(game.guesses[second], Some(4));
    }

    #[test]
    fn the_right_letters_solve_it_and_it_stays_solved_after_a_restart() {
        for quote in all() {
            let mut game = Progress::default();
            fill(&mut game, quote, 1);
            assert!(!game.solved(quote));
            assert_eq!(game.show_letter(quote).1, Entered::Solved);
            assert!(game.solved(quote) && game.solved_once);
            game.restart();
            assert!(game.solved_once && !game.started());
        }
    }

    #[test]
    fn a_full_grid_with_a_mistake_in_it_is_not_called_solved() {
        let quote = &all()[0];
        let mut game = Progress::default();
        fill(&mut game, quote, 1);
        let code = (0..26)
            .find(|code| quote.counts()[*code] > 0 && game.guesses[*code].is_none())
            .unwrap();
        game.at = quote.coded().iter().position(|c| *c == code).unwrap();
        // A letter the quotation does not use, so that nothing else moves.
        let spare = (0..26)
            .find(|letter| !quote.letters().any(|used| used == *letter))
            .unwrap();
        assert_eq!(game.enter(quote, spare), Entered::FilledWithMistakes);
        assert_eq!(game.mistakes(quote), [code]);
        assert_eq!(game.show_letter(quote), (code, Entered::Solved));
    }

    #[test]
    fn undo_goes_back_one_change_at_a_time_and_then_says_there_is_nothing() {
        let quote = &all()[0];
        let mut game = Progress::default();
        let mut history = History::default();
        history.remember(&game);
        game.enter(quote, 4);
        assert!(history.undo(&mut game));
        assert_eq!(game, Progress::default());
        assert!(!history.undo(&mut game));
    }
}
