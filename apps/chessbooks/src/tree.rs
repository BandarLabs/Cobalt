//! A game as it is read: the moves played, what was said about them, and the
//! lines that were not played, each hanging from the place in the notes that
//! mentions it.

use crate::chess::{men_of, Men, Setup, Side};
use shakmaty::Chess;

/// The place before the first move.
pub const START: usize = 0;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Outcome {
    #[default]
    Unknown,
    White,
    Black,
    Drawn,
}

impl Outcome {
    pub fn read(text: &str) -> Option<Self> {
        match text.trim() {
            "1-0" | "1\u{2013}0" => Some(Self::White),
            "0-1" | "0\u{2013}1" => Some(Self::Black),
            "1/2-1/2" | "1/2" | "\u{bd}-\u{bd}" | "1/2\u{2013}1/2" => Some(Self::Drawn),
            "*" => Some(Self::Unknown),
            _ => None,
        }
    }

    /// As a sentence under the last move, or in a list. Nothing for a game
    /// whose result the file does not give.
    pub const fn sentence(self) -> &'static str {
        match self {
            Self::Unknown => "",
            Self::White => "White won",
            Self::Black => "Black won",
            Self::Drawn => "Drawn",
        }
    }

    pub const fn code(self) -> u8 {
        match self {
            Self::Unknown => 0,
            Self::White => 1,
            Self::Black => 2,
            Self::Drawn => 3,
        }
    }

    pub const fn from_code(code: u8) -> Self {
        match code {
            1 => Self::White,
            2 => Self::Black,
            3 => Self::Drawn,
            _ => Self::Unknown,
        }
    }
}

/// Something said after a move, in the order the file says it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Note {
    /// Words. A blank line in them starts a new paragraph.
    Words(String),
    /// Another line of play, named by its first move.
    Line(usize),
}

#[derive(Clone, Debug)]
pub struct Node {
    /// The move before this one, or [`START`].
    pub parent: usize,
    /// The next move of the same line.
    pub next: Option<usize>,
    /// How many half moves have been made since the start.
    pub ply: u32,
    pub san: String,
    /// The exclamation and question marks printed after the move.
    pub marks: String,
    pub squares: Option<(u8, u8)>,
    pub position: Option<Chess>,
    /// Words between the bracket that opens a line and its first move.
    pub lead: String,
    pub notes: Vec<Note>,
    /// For the first move of another line, the move whose notes mention it.
    pub host: Option<usize>,
}

#[derive(Clone, Debug)]
pub struct Game {
    pub tags: Vec<(String, String)>,
    pub setup: Setup,
    /// Whether the file gave a position of its own to start from.
    pub placed: bool,
    pub nodes: Vec<Node>,
    pub outcome: Outcome,
    /// What is wrong with the file here, as a sentence for the owner.
    pub problem: Option<String>,
}

impl Game {
    pub fn new(tags: Vec<(String, String)>, setup: Setup, placed: bool) -> Self {
        let start = Node {
            parent: START,
            next: None,
            ply: 0,
            san: String::new(),
            marks: String::new(),
            squares: None,
            position: setup.position.clone(),
            lead: String::new(),
            notes: Vec::new(),
            host: None,
        };
        Self {
            tags,
            setup,
            placed,
            nodes: vec![start],
            outcome: Outcome::Unknown,
            problem: None,
        }
    }

    /// A header of the game, without the marks a file puts for "not known".
    pub fn tag(&self, name: &str) -> Option<&str> {
        self.tags
            .iter()
            .find(|(tag, _)| tag.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.trim())
            .filter(|value| !matches!(*value, "" | "?" | "-" | "??" | "????.??.??"))
    }

    /// The move's number and whose move it is.
    pub fn number(&self, ply: u32) -> (u32, Side) {
        let halves = ply.saturating_sub(1) + u32::from(self.setup.turn.is_black());
        let side = if halves % 2 == 0 {
            Side::White
        } else {
            Side::Black
        };
        (self.setup.number + halves / 2, side)
    }

    /// Which half move carries this number, if it can come from this start.
    pub fn ply_of(&self, number: u32, side: Side) -> Option<u32> {
        let halves = number.checked_sub(self.setup.number)? * 2 + u32::from(side.is_black());
        halves
            .checked_sub(u32::from(self.setup.turn.is_black()))
            .map(|ply| ply + 1)
    }

    /// "14. Nf3!" or "14... Bb4".
    pub fn label(&self, node: usize) -> String {
        let entry = &self.nodes[node];
        let (number, side) = self.number(entry.ply);
        let dots = if side.is_black() { "..." } else { "." };
        format!("{number}{dots} {}{}", entry.san, entry.marks)
    }

    /// Whose move it is after `node`.
    pub fn to_move(&self, node: usize) -> Side {
        self.number(self.nodes[node].ply + 1).1
    }

    pub fn men(&self, node: usize) -> Men {
        match &self.nodes[node].position {
            Some(position) => men_of(position),
            None => self.setup.men,
        }
    }

    /// Whether there is a board to look at, rather than only words.
    pub fn has_board(&self) -> bool {
        (self.placed || self.nodes.len() > 1) && self.setup.men.iter().any(|man| *man != b' ')
    }

    /// The first move of the line `node` belongs to, or [`START`] for the
    /// game itself.
    pub fn line_start(&self, node: usize) -> usize {
        let mut at = node;
        while at != START {
            let parent = self.nodes[at].parent;
            if self.nodes[parent].next != Some(at) {
                return at;
            }
            at = parent;
        }
        START
    }

    /// The moves of the line that begins at `first`, in order. The game
    /// itself includes the place before its first move.
    pub fn line(&self, first: usize) -> Vec<usize> {
        let mut line = vec![first];
        let mut at = first;
        while let Some(next) = self.nodes[at].next {
            line.push(next);
            at = next;
        }
        line
    }

    /// The moves actually played, without the place before them.
    pub fn moves(&self) -> Vec<usize> {
        self.line(START).split_off(1)
    }

    /// The other lines mentioned in the notes to `node`.
    pub fn lines_at(&self, node: usize) -> Vec<usize> {
        self.nodes[node]
            .notes
            .iter()
            .filter_map(|note| match note {
                Note::Line(first) => Some(*first),
                Note::Words(_) => None,
            })
            .collect()
    }

    /// Adds a move after `parent`. `carries_on` makes it the next move of the
    /// same line rather than the first of another.
    pub fn add(&mut self, node: Node, carries_on: bool) -> usize {
        let index = self.nodes.len();
        if carries_on {
            self.nodes[node.parent].next = Some(index);
        }
        self.nodes.push(node);
        index
    }

    /// Adds words to the notes of `node`, joining them to words already there.
    pub fn say(&mut self, node: usize, words: &str) {
        let words = words.trim();
        if words.is_empty() {
            return;
        }
        let notes = &mut self.nodes[node].notes;
        if let Some(Note::Words(said)) = notes.last_mut() {
            if !said.ends_with('\n') {
                said.push(' ');
            }
            said.push_str(words);
        } else {
            notes.push(Note::Words(words.to_owned()));
        }
    }
}
