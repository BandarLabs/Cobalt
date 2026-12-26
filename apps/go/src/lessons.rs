//! The rules, taught by playing them: a short page and one thing to do on a
//! real board for each.
//!
//! A lesson is only data. A test plays every one of them by the rules in
//! [`crate::rules`], so that nothing here can say what the board does not do.

use crate::draw::name;
use crate::rules::{Board, Refusal, Stone};
use crate::sgf::Mark;

const LINES: usize = 9;

/// What the learner has to do.
#[derive(Clone, Copy, Debug)]
pub enum Task {
    /// Play a stone for Black anywhere at all but on one point.
    Anywhere { except: Option<&'static str> },
    /// Play these stones in turn, each at any of its points, and see White's
    /// answer to each.
    Play(&'static [(&'static [&'static str], Option<&'static str>)]),
    /// Tap every one of these points, or the whole of the group a stone on
    /// them belongs to.
    Tap(&'static [&'static str]),
}

#[derive(Clone, Copy, Debug)]
pub struct Lesson {
    pub title: &'static str,
    /// What there is to know.
    pub text: &'static str,
    /// What to do about it, over the board.
    pub ask: &'static str,
    /// Nine rows from the top: `x` Black and `o` White.
    rows: [&'static str; LINES],
    /// Letters on points the words talk about.
    pub labels: &'static [(&'static str, &'static str)],
    pub ko: Option<&'static str>,
    /// Shows whose each point is.
    pub counted: bool,
    pub task: Task,
    /// Said after a wrong tap, and once it is done.
    pub wrong: &'static str,
    pub done: &'static str,
}

const EMPTY: [&str; LINES] = ["........."; LINES];

const PLAIN: Lesson = Lesson {
    title: "",
    text: "",
    ask: "",
    rows: EMPTY,
    labels: &[],
    ko: None,
    counted: false,
    task: Task::Anywhere { except: None },
    wrong: "",
    done: "",
};

const FINISHED: [&str; LINES] = [
    "...xo....",
    "...xo....",
    ".o.xo....",
    "...xo....",
    "...xo..x.",
    "..xxo....",
    "..xoo....",
    "..xo.....",
    "..xo.....",
];

pub const ALL: [Lesson; 14] = [
    Lesson {
        title: "A stone",
        text: "Black and White take turns to put a stone where two lines cross, at the edge too. \
               A stone never moves again.",
        ask: "Put a black stone anywhere",
        done: "It stays there unless it is captured.",
        ..PLAIN
    },
    Lesson {
        title: "Liberties",
        text: "The empty points next to a stone along the lines are its liberties. A stone out \
               in the open has four.",
        ask: "Tap the four liberties",
        rows: [
            ".........",
            ".........",
            ".........",
            ".........",
            "....x....",
            ".........",
            ".........",
            ".........",
            ".........",
        ],
        task: Task::Tap(&["E6", "E4", "D5", "F5"]),
        wrong: "No line joins that point to the stone.",
        done: "At the edge a stone has three, and in the corner only two.",
        ..PLAIN
    },
    Lesson {
        title: "Capture",
        text: "A stone with no liberty left is captured and comes off the board. This white \
               stone has one left.",
        ask: "Take the white stone",
        rows: [
            ".........",
            ".........",
            ".........",
            "....x....",
            "...xox...",
            ".........",
            ".........",
            ".........",
            ".........",
        ],
        task: Task::Play(&[(&["E4"], None)]),
        wrong: "The stone still has its last liberty, below it.",
        done: "It is off the board, and Black keeps it as a prisoner.",
        ..PLAIN
    },
    Lesson {
        title: "Chains",
        text: "Stones of one colour joined along the lines are a chain. They share their \
               liberties and are captured together.",
        ask: "Take all three",
        rows: [
            ".........",
            ".........",
            ".........",
            "...xxx...",
            "..xooox..",
            "...x.x...",
            ".........",
            ".........",
            ".........",
        ],
        task: Task::Play(&[(&["E4"], None)]),
        wrong: "The liberty they share is still open.",
        done: "Three prisoners with one stone.",
        ..PLAIN
    },
    Lesson {
        title: "Getting away",
        text: "Now it is your stone that has one liberty left, and White is about to take it. A \
               stone added to it brings its own liberties.",
        ask: "Save the black stone",
        rows: [
            ".........",
            ".........",
            ".........",
            "....o....",
            "...oxo...",
            ".........",
            ".........",
            ".........",
            ".........",
        ],
        task: Task::Play(&[(&["E4"], None)]),
        wrong: "White would take the stone on the next move.",
        done: "The two stones have three liberties between them.",
        ..PLAIN
    },
    Lesson {
        title: "Where you may not play",
        text: "A stone may not go where it would have no liberty, unless it captures something \
               and so makes room for itself.",
        ask: "Play at A or at B, where you may",
        rows: [
            ".o.......",
            "o........",
            ".........",
            ".........",
            ".........",
            ".........",
            "........x",
            ".......xo",
            "......xo.",
        ],
        labels: &[("A9", "A"), ("J1", "B")],
        task: Task::Play(&[(&["J1"], None)]),
        wrong: "At A it would have no liberty and take nothing.",
        done: "It took both stones, which gave it liberties.",
        ..PLAIN
    },
    Lesson {
        title: "Ko",
        text: "White has just taken a stone at the small square. Taking back at once could go \
               on for ever, so it is not allowed.",
        ask: "Play somewhere else",
        rows: [
            ".........",
            ".........",
            ".........",
            "...xo....",
            "..xo.o...",
            "...xo....",
            ".........",
            ".........",
            ".........",
        ],
        ko: Some("E5"),
        task: Task::Anywhere { except: Some("E5") },
        wrong: "That is the ko. It may be taken back one turn later.",
        done: "Now White may fill the ko, or let you take it back.",
        ..PLAIN
    },
    Lesson {
        title: "One eye",
        text: "An empty point inside a chain is an eye. This white chain has one, and Black is \
               all round it.",
        ask: "Take the white chain",
        rows: [
            ".ox......",
            "oox......",
            "xx.......",
            ".........",
            ".........",
            ".........",
            ".........",
            ".........",
            ".........",
        ],
        task: Task::Play(&[(&["A9"], None)]),
        wrong: "Its eye is the last liberty. Fill that.",
        done: "One eye does not keep a chain alive.",
        ..PLAIN
    },
    Lesson {
        title: "Two eyes",
        text: "A chain with two eyes can never be taken. White may not fill either of them: the \
               stone would have no liberty.",
        ask: "Give the black stones two eyes",
        rows: [
            "...xo....",
            "xxxxo....",
            "ooooo....",
            ".........",
            ".........",
            ".........",
            ".........",
            ".........",
            ".........",
        ],
        task: Task::Play(&[(&["B9"], None)]),
        wrong: "White plays in the middle, and there is one eye.",
        done: "White may not play on either side of it. Black lives.",
        ..PLAIN
    },
    Lesson {
        title: "Living and dead",
        text: "A group closed in without room for two eyes is dead. It may stay on the board: \
               nobody needs to take it.",
        ask: "Tap the black group that is dead",
        rows: [
            ".x.xo....",
            "xxxxo....",
            "ooooo....",
            ".........",
            ".........",
            ".........",
            "......ooo",
            "......oxx",
            "......ox.",
        ],
        task: Task::Tap(&["J2"]),
        wrong: "That group has two eyes and can never be taken.",
        done: "It has one eye. White can fill that whenever it matters.",
        ..PLAIN
    },
    Lesson {
        title: "A ladder",
        text: "A running stone can be headed off at every step, all the way across the board. \
               That is a ladder.",
        ask: "Chase the white stone",
        rows: [
            ".........",
            "...x.....",
            "..xo.....",
            "..x......",
            ".........",
            ".........",
            ".........",
            ".........",
            ".........",
        ],
        task: Task::Play(&[
            (&["E7"], Some("D6")),
            (&["D5"], Some("E6")),
            (&["F6"], Some("E5")),
            (&["E4"], Some("F5")),
            (&["G5"], None),
        ]),
        wrong: "It gets away with three liberties. Block the other side.",
        done: "It ends at the edge, unless a white stone is in the way.",
        ..PLAIN
    },
    Lesson {
        title: "The end of a game",
        text: "When neither side can gain more, both pass. Stones that could not avoid \
               capture are dead and come off.",
        ask: "Tap the two dead stones",
        rows: FINISHED,
        task: Task::Tap(&["B7", "H5"]),
        wrong: "Those stones hold their side of the board.",
        done: "Each is alone inside the other side, with no room for eyes.",
        ..PLAIN
    },
    Lesson {
        title: "Counting",
        text: "Each side counts its stones and the points it surrounds, marked with squares. \
               White adds 7.5 for playing second.",
        ask: "Tap a stone of the side that wins",
        rows: [
            "...xo....",
            "...xo....",
            "...xo....",
            "...xo....",
            "...xo....",
            "..xxo....",
            "..xoo....",
            "..xo.....",
            "..xo.....",
        ],
        counted: true,
        task: Task::Tap(&["E5"]),
        wrong: "Black has 33 points. Count the other side.",
        done: "White has 48 and 7.5, Black 33. White wins by 22.5.",
        ..PLAIN
    },
    Lesson {
        title: "Where to begin",
        text: "Points are easiest to surround in a corner, then along the sides, and hardest \
               in the middle.",
        ask: "Play three or four lines in from two edges",
        task: Task::Play(&[(
            &[
                "C7", "D7", "F7", "G7", "C6", "D6", "F6", "G6", "C4", "D4", "F4", "G4", "C3", "D3",
                "F3", "G3",
            ],
            None,
        )]),
        wrong: "It is hard to make points from there. Try a corner.",
        done: "Those are the rules. Start with 9 lines.",
        ..PLAIN
    },
];

/// A point from the way it is written.
fn at(text: &str) -> usize {
    (0..LINES * LINES)
        .find(|&point| name(point, LINES) == text)
        .unwrap_or(0)
}

/// Somebody at work on a lesson.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Pupil {
    pub index: usize,
    pub board: Board,
    pub last: Option<usize>,
    /// The points tapped so far, in a lesson about tapping.
    tapped: Vec<usize>,
    step: usize,
    pub done: bool,
    /// Whether the last tap was wrong.
    pub missed: bool,
}

impl Pupil {
    #[must_use]
    pub fn new(index: usize) -> Self {
        let index = index.min(ALL.len() - 1);
        let mut board = Board::new(LINES);
        for (row, line) in ALL[index].rows.iter().enumerate() {
            for (column, mark) in line.chars().enumerate() {
                let stone = match mark {
                    'x' => Some(Stone::Black),
                    'o' => Some(Stone::White),
                    _ => None,
                };
                board.set(row * LINES + column, stone);
            }
        }
        Self {
            index,
            board,
            last: None,
            tapped: Vec::new(),
            step: 0,
            done: false,
            missed: false,
        }
    }

    #[must_use]
    pub fn lesson(&self) -> &'static Lesson {
        &ALL[self.index]
    }

    /// What is said under the board.
    #[must_use]
    pub fn said(&self) -> &'static str {
        if self.done {
            self.lesson().done
        } else if self.missed {
            self.lesson().wrong
        } else {
            ""
        }
    }

    fn put(&mut self, point: usize, stone: Stone) -> Result<(), Refusal> {
        self.board.place(point, stone)?;
        self.last = Some(point);
        Ok(())
    }

    /// Takes a tap on the board, and says whether it changed anything.
    pub fn tap(&mut self, point: usize) -> bool {
        if self.done {
            return false;
        }
        self.missed = false;
        match self.lesson().task {
            Task::Anywhere { except } => {
                if except.map(at) == Some(point) {
                    self.missed = true;
                } else {
                    self.done = self.put(point, Stone::Black).is_ok();
                }
            }
            Task::Play(steps) => {
                let Some((right, answer)) = steps.get(self.step) else {
                    return false;
                };
                if !right.iter().any(|&right| at(right) == point) {
                    self.missed = self.board.at(point).is_none();
                } else if self.put(point, Stone::Black).is_ok() {
                    if let Some(answer) = answer {
                        let _ = self.put(at(answer), Stone::White);
                    }
                    self.step += 1;
                    self.done = self.step == steps.len();
                }
            }
            Task::Tap(points) => {
                let group = |of: usize| {
                    let (stones, _) = self.board.chain(of);
                    if stones.is_empty() {
                        vec![of]
                    } else {
                        stones
                    }
                };
                let hit = points.iter().map(|&text| group(at(text)));
                match hit.into_iter().find(|group| group.contains(&point)) {
                    Some(group) if !self.tapped.contains(&group[0]) => {
                        self.tapped.extend(group);
                        self.done = points.iter().all(|&text| self.tapped.contains(&at(text)));
                    }
                    Some(_) => {}
                    None => self.missed = true,
                }
            }
        }
        true
    }

    #[must_use]
    pub fn ko(&self) -> Option<usize> {
        self.lesson().ko.filter(|_| !self.done).map(at)
    }

    #[must_use]
    pub fn labels(&self) -> Vec<(usize, String)> {
        let labels = self.lesson().labels.iter();
        labels
            .map(|&(point, label)| (at(point), label.to_owned()))
            .filter(|(point, _)| self.board.at(*point).is_none())
            .collect()
    }

    /// The points tapped, each with a mark that can be read on it.
    #[must_use]
    pub fn shapes(&self) -> Vec<(usize, Mark)> {
        let mark = |&point: &usize| {
            let shape = if self.board.at(point).is_some() {
                Mark::Cross
            } else {
                Mark::Circle
            };
            (point, shape)
        };
        self.tapped.iter().map(mark).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::{Counting, Game, Score};

    #[test]
    fn every_lesson_is_finished_by_doing_what_it_asks_and_by_the_rules() {
        for (index, lesson) in ALL.iter().enumerate() {
            let mut pupil = Pupil::new(index);
            for point in 0..81 {
                if pupil.board.at(point).is_some() {
                    assert!(pupil.board.chain(point).1 > 0, "{}", lesson.title);
                }
            }
            match lesson.task {
                Task::Anywhere { .. } => assert!(pupil.tap(0)),
                Task::Play(steps) => {
                    for (step, (right, answer)) in steps.iter().enumerate() {
                        let mut game = Game::from_position(pupil.board.clone(), Stone::Black);
                        for text in *right {
                            assert_eq!(name(at(text), LINES), *text);
                            assert_eq!(game.allows(at(text)), Ok(()), "{text}");
                        }
                        game.play(crate::rules::Move::Play(at(right[0])))
                            .expect("legal");
                        if let Some(answer) = answer {
                            assert_eq!(game.allows(at(answer)), Ok(()), "{answer}");
                        }
                        assert!(!pupil.done, "{} step {step}", lesson.title);
                        assert!(pupil.tap(at(right[0])));
                    }
                }
                Task::Tap(points) => {
                    for text in points {
                        assert!(!pupil.done);
                        assert!(pupil.tap(at(text)));
                    }
                }
            }
            assert!(pupil.done, "{}", lesson.title);
            assert_eq!(pupil.said(), lesson.done);
        }
    }

    #[test]
    fn a_wrong_tap_says_why_and_leaves_the_lesson_open() {
        for (index, wrong) in [
            (1, "D6"),
            (2, "A1"),
            (5, "A9"),
            (6, "E5"),
            (9, "D8"),
            (10, "D6"),
        ] {
            let mut pupil = Pupil::new(index);
            let before = pupil.board.clone();
            assert!(pupil.tap(at(wrong)));
            assert!(pupil.missed && !pupil.done, "{}", ALL[index].title);
            assert_eq!(pupil.said(), ALL[index].wrong);
            assert_eq!(pupil.board, before);
        }
    }

    #[test]
    fn captures_take_the_stones_the_words_say() {
        for (index, gone) in [(2, 1), (3, 3), (5, 2), (7, 3)] {
            let mut pupil = Pupil::new(index);
            let before = pupil.board.stones(Stone::White);
            let Task::Play([(right, _)]) = ALL[index].task else {
                panic!("a single stone");
            };
            pupil.tap(at(right[0]));
            assert_eq!(before - pupil.board.stones(Stone::White), gone);
        }
        // The point the lesson on ko closes would take one stone back.
        let mut board = Pupil::new(6).board;
        assert_eq!(
            board.place(at("E5"), Stone::Black).map(|taken| taken.len()),
            Ok(1)
        );
    }

    #[test]
    fn the_count_in_the_lesson_is_right() {
        let index = ALL.iter().position(|lesson| lesson.counted).expect("one");
        let board = Pupil::new(index).board;
        let score = Score::of(&board.owners(&[]), Counting::Area.komi_halves(0));
        assert_eq!((score.black, score.white), (33, 48));
        assert_eq!(score.words(), "White wins by 22.5 points");
    }
}
