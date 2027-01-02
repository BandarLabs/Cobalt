//! One game at the table: who is playing, how far it has got, and how it is
//! kept between visits.

use std::fmt::Write as _;

use crate::rules::{
    from_letters, halves, handicap_points, letters, most_handicap, Counting, Game, Move, Refusal,
    Score, Stone,
};
use crate::sgf::{self, Own};
use crate::thinker::Level;

pub const SIZES: [usize; 3] = [9, 13, 19];
/// The computer plays on these two boards. On the full board it would need
/// minutes a move to play worse than it does here.
#[must_use]
pub const fn computer_plays(lines: usize) -> bool {
    lines <= 13
}

/// The largest komi that can be chosen, in half points.
const MOST_KOMI: i32 = 19;

const HEADER: &str = "go-game-v1";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Opponent {
    Computer,
    /// Two people passing the reader across the table.
    Person,
}

/// What the setup page has chosen so far.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Setup {
    pub lines: usize,
    pub opponent: Opponent,
    /// The owner's side against the computer.
    pub side: Stone,
    pub handicap: usize,
    pub level: Level,
    pub counting: Counting,
    /// White's points for playing second, in half points.
    pub komi_halves: i32,
}

impl Default for Setup {
    fn default() -> Self {
        Self {
            lines: 9,
            opponent: Opponent::Computer,
            side: Stone::Black,
            handicap: 0,
            level: Level::Easy,
            counting: Counting::Area,
            komi_halves: Counting::Area.komi_halves(0),
        }
    }
}

impl Setup {
    /// The full board leaves the computer behind, and choosing the computer
    /// goes back to one of its own.
    pub fn choose_lines(&mut self, lines: usize) {
        self.lines = lines;
        if !computer_plays(lines) {
            self.opponent = Opponent::Person;
        }
        self.give(self.handicap.min(most_handicap(lines)));
    }

    /// Changes the handicap, and the komi with it to what is usual for both.
    fn give(&mut self, handicap: usize) {
        if self.handicap != handicap {
            self.handicap = handicap;
            self.komi_halves = self.counting.komi_halves(handicap);
        }
    }

    pub fn choose_counting(&mut self, counting: Counting) {
        self.counting = counting;
        self.komi_halves = counting.komi_halves(self.handicap);
    }

    /// Moves the komi a whole point at a time, so that the half that settles
    /// a draw stays.
    pub fn change_komi(&mut self, up: bool) {
        let next = self.komi_halves + if up { 2 } else { -2 };
        if (0..=MOST_KOMI).contains(&next) {
            self.komi_halves = next;
        }
    }

    #[must_use]
    pub const fn komi_ends(&self) -> (bool, bool) {
        (self.komi_halves >= 2, self.komi_halves + 2 <= MOST_KOMI)
    }

    pub fn choose_opponent(&mut self, opponent: Opponent) {
        self.opponent = opponent;
        if opponent == Opponent::Computer && !computer_plays(self.lines) {
            self.choose_lines(13);
        }
    }

    /// One stone is no handicap: it is Black's first move. So the count goes
    /// from none straight to two.
    pub fn more_handicap(&mut self) {
        self.give(match self.handicap {
            0 => 2,
            stones => (stones + 1).min(most_handicap(self.lines)),
        });
    }

    pub fn less_handicap(&mut self) {
        self.give(match self.handicap {
            0..=2 => 0,
            stones => stones - 1,
        });
    }
}

/// How a game ended.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Ending {
    Counted,
    Resigned(Stone),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Stage {
    Playing,
    /// Both sides have passed and the dead stones are being agreed.
    Counting,
    Over(Ending),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Table {
    pub game: Game,
    pub opponent: Opponent,
    pub side: Stone,
    pub level: Level,
    pub counting: Counting,
    pub komi_halves: i32,
    pub stage: Stage,
    /// Stones both sides take to be dead. Empty until counting starts.
    pub dead: Vec<bool>,
    /// Whether the finished game has been kept among the records.
    pub kept: bool,
}

impl Table {
    #[must_use]
    pub fn new(setup: Setup) -> Self {
        Self {
            game: Game::new(setup.lines, setup.handicap),
            opponent: setup.opponent,
            side: setup.side,
            level: setup.level,
            counting: setup.counting,
            komi_halves: setup.komi_halves,
            stage: Stage::Playing,
            dead: Vec::new(),
            kept: false,
        }
    }

    /// The choices this game was started with, for another like it.
    #[must_use]
    pub fn setup(&self) -> Setup {
        Setup {
            lines: self.game.board().lines(),
            opponent: self.opponent,
            side: self.side,
            handicap: self.game.handicap(),
            level: self.level,
            counting: self.counting,
            komi_halves: self.komi_halves,
        }
    }

    #[must_use]
    pub fn computers_turn(&self) -> bool {
        self.stage == Stage::Playing
            && self.opponent == Opponent::Computer
            && self.game.turn() != self.side
    }

    /// # Errors
    ///
    /// Says why the move is against the rules.
    pub fn play(&mut self, choice: Move) -> Result<(), Refusal> {
        self.game.play(choice)?;
        if self.game.stopped() {
            self.stage = Stage::Counting;
            self.dead = vec![false; self.game.board().size()];
        }
        Ok(())
    }

    /// Takes back the last move, and with it the computer's answer, so that
    /// it is the owner's turn again.
    pub fn undo(&mut self) -> bool {
        if self.stage != Stage::Playing {
            return false;
        }
        let count = match self.opponent {
            Opponent::Person => 1,
            Opponent::Computer if self.computers_turn() => 1,
            Opponent::Computer => 2,
        };
        // The computer opens when the owner has White, or gives a handicap,
        // and there is no move of the owner's before that one.
        if count > self.game.moves().len() {
            return false;
        }
        self.game.take_back(count)
    }

    /// Changes whether a group is taken to be dead.
    pub fn toggle_dead(&mut self, point: usize) -> bool {
        if self.stage != Stage::Counting {
            return false;
        }
        let (stones, _) = self.game.board().chain(point);
        let now = !self.dead.get(point).copied().unwrap_or(false);
        for &stone in &stones {
            self.dead[stone] = now;
        }
        !stones.is_empty()
    }

    /// Goes back to playing when the two sides do not agree on the count:
    /// both passes come off.
    pub fn play_on(&mut self) {
        if self.stage == Stage::Counting {
            self.game.take_back(2);
            self.dead.clear();
            self.stage = Stage::Playing;
        }
    }

    #[must_use]
    pub fn score(&self) -> Score {
        self.game.score(&self.dead, self.counting, self.komi_halves)
    }

    /// The result in words, once there is one.
    #[must_use]
    pub fn result(&self) -> String {
        match self.stage {
            Stage::Playing => String::new(),
            Stage::Over(Ending::Resigned(loser)) => {
                format!("{} wins. {} gave up", loser.other().name(), loser.name())
            }
            Stage::Counting | Stage::Over(Ending::Counted) => self.score().words(),
        }
    }

    #[must_use]
    pub fn player(&self, side: Stone) -> &'static str {
        match self.opponent {
            Opponent::Computer if side != self.side => "Computer",
            Opponent::Computer => "Me",
            Opponent::Person => side.name(),
        }
    }

    /// The game in the format other programs read.
    #[must_use]
    pub fn record(&self) -> String {
        let result = match self.stage {
            Stage::Over(Ending::Resigned(Stone::Black)) => "W+R".to_owned(),
            Stage::Over(Ending::Resigned(Stone::White)) => "B+R".to_owned(),
            _ => match self.score().lead() {
                0 => "0".to_owned(),
                lead if lead > 0 => format!("B+{}", halves(lead)),
                lead => format!("W+{}", halves(-lead)),
            },
        };
        let lines = self.game.board().lines();
        let places = handicap_points(lines, self.game.handicap());
        sgf::write(&Own {
            lines,
            handicap: &places,
            komi: halves(self.komi_halves),
            black: self.player(Stone::Black),
            white: self.player(Stone::White),
            result,
            first: if places.is_empty() {
                Stone::Black
            } else {
                Stone::White
            },
            moves: self.game.moves(),
        })
    }

    /// The whole table as text, one fact to a line.
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let lines = self.game.board().lines();
        let side = |stone: Stone| match stone {
            Stone::Black => "black",
            Stone::White => "white",
        };
        let mut text = format!(
            "{HEADER}\nlines {lines}\nhandicap {}\nopponent {}\nside {}\n",
            self.game.handicap(),
            match self.opponent {
                Opponent::Computer => "computer",
                Opponent::Person => "person",
            },
            side(self.side),
        );
        let level = match self.level {
            Level::Easy => "easy",
            Level::Medium => "medium",
            Level::Hard => "hard",
        };
        let counting = match self.counting {
            Counting::Area => "area",
            Counting::Territory => "territory",
        };
        let komi = self.komi_halves;
        let _ = write!(
            text,
            "level {level}\ncounting {counting}\nkomi {komi}\nmoves "
        );
        for choice in self.game.moves() {
            match choice {
                Move::Play(point) => text.push_str(&letters(*point, lines)),
                Move::Pass => text.push_str("--"),
            }
        }
        text.push('\n');
        let stage = match self.stage {
            Stage::Playing => "playing",
            Stage::Counting => "counting",
            Stage::Over(Ending::Counted) => "counted",
            Stage::Over(Ending::Resigned(Stone::Black)) => "black-resigned",
            Stage::Over(Ending::Resigned(Stone::White)) => "white-resigned",
        };
        let _ = writeln!(text, "stage {stage}");
        text.push_str("dead ");
        for (point, _) in self.dead.iter().enumerate().filter(|(_, dead)| **dead) {
            text.push_str(&letters(point, lines));
        }
        let _ = write!(text, "\nkept {}\n", if self.kept { "yes" } else { "no" });
        text.into_bytes()
    }

    /// Reads a table back. A line this version does not know is passed over
    /// and one that is missing takes its usual value, so a game kept by an
    /// earlier or a later version still opens. A move that makes no sense
    /// ends the game there, with everything before it kept.
    #[must_use]
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let text = std::str::from_utf8(bytes).ok()?;
        let mut rows = text.lines();
        if rows.next()? != HEADER {
            return None;
        }
        let rows: Vec<(&str, &str)> = rows
            .map(|row| row.split_once(' ').unwrap_or((row, "")))
            .collect();
        let find = |name: &str| {
            rows.iter()
                .find(|(key, _)| *key == name)
                .map_or("", |(_, value)| value.trim())
        };
        let lines = find("lines").parse().ok()?;
        if !SIZES.contains(&lines) {
            return None;
        }
        let side = |name: &str| match name {
            "white" => Stone::White,
            _ => Stone::Black,
        };
        let handicap = find("handicap").parse().unwrap_or(0);
        let counting = match find("counting") {
            "territory" => Counting::Territory,
            _ => Counting::Area,
        };
        let komi = find("komi").parse().ok();
        let mut table = Self::new(Setup {
            lines,
            opponent: match find("opponent") {
                "computer" if computer_plays(lines) => Opponent::Computer,
                _ => Opponent::Person,
            },
            side: side(find("side")),
            handicap,
            level: match find("level") {
                "medium" => Level::Medium,
                "hard" => Level::Hard,
                _ => Level::Easy,
            },
            counting,
            komi_halves: komi
                .filter(|komi| (0..=MOST_KOMI).contains(komi))
                .unwrap_or_else(|| counting.komi_halves(handicap)),
        });
        let mut whole = true;
        for pair in find("moves").as_bytes().chunks(2) {
            let choice = match std::str::from_utf8(pair) {
                Ok("--") => Some(Move::Pass),
                Ok(at) => from_letters(at, lines).map(Move::Play),
                Err(_) => None,
            };
            // A count that was called off leaves two passes nowhere, so a
            // move after two passes can only be damage.
            if table.stage != Stage::Playing
                || choice.is_none_or(|choice| table.play(choice).is_err())
            {
                whole = false;
                break;
            }
        }
        if !whole {
            return Some(table);
        }
        match find("stage") {
            "black-resigned" => table.stage = Stage::Over(Ending::Resigned(Stone::Black)),
            "white-resigned" => table.stage = Stage::Over(Ending::Resigned(Stone::White)),
            "counted" if table.stage == Stage::Counting => {
                table.stage = Stage::Over(Ending::Counted);
            }
            _ => {}
        }
        if !table.dead.is_empty() {
            for pair in find("dead").as_bytes().chunks(2) {
                let at = std::str::from_utf8(pair).ok();
                if let Some(point) = at.and_then(|at| from_letters(at, lines)) {
                    table.dead[point] = table.game.board().at(point).is_some();
                }
            }
        }
        table.kept = find("kept") == "yes";
        Some(table)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn two_people(lines: usize) -> Table {
        let mut setup = Setup::default();
        setup.choose_opponent(Opponent::Person);
        setup.choose_lines(lines);
        setup.choose_counting(Counting::Territory);
        setup.change_komi(false);
        setup.level = Level::Hard;
        Table::new(setup)
    }

    #[test]
    fn a_game_comes_back_from_what_was_saved_at_every_stage() {
        let mut table = two_people(13);
        for point in [0, 14, 30] {
            table.play(Move::Play(point)).expect("legal");
            assert_eq!(Table::decode(&table.encode()), Some(table.clone()));
        }
        table.play(Move::Pass).expect("pass");
        table.play(Move::Pass).expect("pass");
        assert_eq!(table.stage, Stage::Counting);
        assert!(table.toggle_dead(14));
        assert!(!table.toggle_dead(1), "nothing stands there");
        assert_eq!(Table::decode(&table.encode()), Some(table.clone()));
        table.stage = Stage::Over(Ending::Counted);
        table.kept = true;
        assert_eq!(Table::decode(&table.encode()), Some(table));
    }

    #[test]
    fn a_game_saved_by_an_older_or_newer_version_still_opens() {
        let old = b"go-game-v1\nlines 9\nmoves aabbcc";
        let table = Table::decode(old).expect("the oldest shape");
        assert_eq!(table.game.moves().len(), 3);
        assert_eq!(table.opponent, Opponent::Person);
        assert_eq!((table.counting, table.komi_halves), (Counting::Area, 15));
        let given = b"go-game-v1\nlines 9\nhandicap 3\nmoves aabbcc";
        let table = Table::decode(given).expect("the first version's shape");
        assert_eq!(table.komi_halves, 7);
        let new = b"go-game-v1\nlines 9\nclock 30\nopponent robot\nmoves aa\nstage paused\n";
        let table = Table::decode(new).expect("lines this version does not know");
        assert_eq!(table.game.moves().len(), 1);
        assert_eq!(table.stage, Stage::Playing);
    }

    #[test]
    fn a_damaged_game_keeps_the_moves_before_the_damage() {
        let table = Table::decode(b"go-game-v1\nlines 9\nmoves aabbaacc\nstage counted\n");
        let table = table.expect("the start is good");
        assert_eq!(table.game.moves().len(), 2);
        assert_eq!(table.stage, Stage::Playing);
        for wrong in [
            &b""[..],
            b"\xff\xfe",
            b"something else",
            b"go-game-v1\nlines 11\nmoves aa",
            b"go-game-v1\nmoves aa",
        ] {
            assert_eq!(Table::decode(wrong), None);
        }
        let good = two_people(9).encode();
        for end in 0..good.len() {
            let _ = Table::decode(&good[..end]);
        }
    }

    #[test]
    fn undo_against_the_computer_takes_back_its_answer_too() {
        let mut table = Table::new(Setup::default());
        assert!(!table.undo(), "nothing has been played");
        table.play(Move::Play(40)).expect("the owner");
        assert!(table.computers_turn());
        table.play(Move::Play(41)).expect("the computer");
        assert!(table.undo());
        assert!(table.game.moves().is_empty());
        // While it is still thinking only the owner's move is there to undo.
        table.play(Move::Play(40)).expect("the owner");
        assert!(table.undo());
        assert!(!table.computers_turn());
    }

    #[test]
    fn undo_leaves_the_computers_first_move_alone() {
        let mut table = Table::new(Setup {
            side: Stone::White,
            ..Setup::default()
        });
        assert!(table.computers_turn());
        table.play(Move::Play(40)).expect("the computer opens");
        assert!(!table.undo());
        assert_eq!(table.game.moves().len(), 1);
    }

    #[test]
    fn calling_off_the_count_takes_both_passes_back() {
        let mut table = two_people(9);
        table.play(Move::Play(3)).expect("legal");
        table.play(Move::Pass).expect("pass");
        table.play(Move::Pass).expect("pass");
        table.play_on();
        assert_eq!(table.stage, Stage::Playing);
        assert_eq!(table.game.moves().len(), 1);
        assert_eq!(table.game.turn(), Stone::White);
    }

    #[test]
    fn choices_that_do_not_go_together_change_each_other() {
        let mut setup = Setup::default();
        setup.choose_lines(19);
        assert_eq!(setup.opponent, Opponent::Person);
        for _ in 0..12 {
            setup.more_handicap();
        }
        assert_eq!(setup.handicap, 9);
        setup.choose_opponent(Opponent::Computer);
        assert_eq!((setup.lines, setup.handicap), (13, 9));
        setup.choose_lines(9);
        assert_eq!((setup.opponent, setup.handicap), (Opponent::Computer, 5));
        assert_eq!(setup.komi_halves, 11);
        for _ in 0..6 {
            setup.less_handicap();
        }
        assert_eq!((setup.handicap, setup.komi_halves), (0, 15));
        setup.choose_counting(Counting::Territory);
        assert_eq!(setup.komi_halves, 13);
        setup.change_komi(true);
        assert_eq!(setup.komi_halves, 15);
        setup.more_handicap();
        assert_eq!(setup.handicap, 2);
    }

    #[test]
    fn a_finished_game_is_written_as_a_record_that_reads_back() {
        let mut table = Table::new(Setup {
            handicap: 2,
            ..Setup::default()
        });
        table.play(Move::Play(40)).expect("legal");
        table.stage = Stage::Over(Ending::Resigned(Stone::White));
        let record = sgf::read(table.record().as_bytes())
            .expect("a record")
            .remove(0);
        assert_eq!(record.outcome(), "Black won by resignation");
        assert_eq!(record.title(), "Me and Computer");
        assert_eq!(record.seen(1).board, *table.game.board());
    }
}
