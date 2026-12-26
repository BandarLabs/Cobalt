//! Reading a game record, one move at a time.

use crate::draw::{column_letter, Marks};
use crate::library::moves;
use crate::rules::{Game, Move, Refusal, Stone};
use crate::sgf::{Node, Record, Seen};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Viewer {
    /// The file it came from, for coming back to it.
    pub file: String,
    pub records: Vec<Record>,
    pub game: usize,
    pub node: usize,
    /// The reader's own moves from here, tried out on the board. They are not
    /// part of the record and are gone once it moves on.
    pub trial: Option<Game>,
}

impl Viewer {
    /// Opens a file at a place. A place that is no longer there becomes the
    /// start.
    #[must_use]
    pub fn new(file: String, records: Vec<Record>, game: usize, node: usize) -> Self {
        let mut viewer = Self {
            file,
            records,
            game: 0,
            node: 0,
            trial: None,
        };
        if let Some(record) = viewer.records.get(game) {
            if node < record.nodes.len() {
                viewer.game = game;
                viewer.node = node;
            }
        }
        viewer
    }

    pub fn record(&self) -> &Record {
        &self.records[self.game]
    }

    fn at(&self) -> &Node {
        &self.record().nodes[self.node]
    }

    #[must_use]
    pub fn comment(&self) -> &str {
        &self.at().comment
    }

    /// Whose move it is after the one being shown.
    #[must_use]
    pub fn turn(&self) -> Stone {
        if let Some(trial) = &self.trial {
            return trial.turn();
        }
        // The next move of the record knows best; at its end the colours
        // simply take turns.
        let next = self.at().children.first();
        let next = next.and_then(|&next| self.record().nodes[next].play);
        next.map_or_else(
            || {
                self.at()
                    .play
                    .map_or(Stone::Black, |(last, _)| last.other())
            },
            |(stone, _)| stone,
        )
    }

    /// Puts a stone of the reader's own on the board.
    ///
    /// # Errors
    ///
    /// Says why the move is against the rules.
    pub fn try_move(&mut self, point: usize) -> Result<(), Refusal> {
        let mut trial = self.trial.clone().unwrap_or_else(|| {
            Game::from_position(self.record().seen(self.node).board, self.turn())
        });
        trial.play(Move::Play(point))?;
        self.trial = Some(trial);
        Ok(())
    }

    /// Whether a stone of the reader's own could go here.
    #[must_use]
    pub fn allows(&self, point: usize) -> bool {
        self.clone().try_move(point).is_ok()
    }

    /// Takes back the last of the reader's own moves.
    pub fn untry(&mut self) {
        if let Some(trial) = &mut self.trial {
            trial.take_back(1);
            if trial.moves().is_empty() {
                self.trial = None;
            }
        }
    }

    pub fn forward(&mut self) -> bool {
        match self.at().children.first() {
            Some(&next) => {
                self.node = next;
                true
            }
            None => false,
        }
    }

    pub fn back(&mut self) -> bool {
        match self.at().parent {
            Some(before) => {
                self.node = before;
                true
            }
            None => false,
        }
    }

    pub fn choose_game(&mut self, game: usize) {
        if game < self.records.len() {
            self.game = game;
            self.node = 0;
        }
    }

    pub fn go_to(&mut self, number: usize) {
        self.node = self.record().at_move(self.node, number);
    }

    /// The ways on from here when there is more than one, each with the point
    /// it starts at.
    fn ways(&self) -> Vec<(usize, usize)> {
        let children = &self.at().children;
        if children.len() < 2 {
            return Vec::new();
        }
        children
            .iter()
            .filter_map(|&child| match self.record().nodes[child].play {
                Some((_, Move::Play(point))) => Some((child, point)),
                _ => None,
            })
            .collect()
    }

    /// Follows the way on that starts at a point.
    pub fn follow(&mut self, point: usize) -> bool {
        match self.ways().into_iter().find(|(_, at)| *at == point) {
            Some((child, _)) => {
                self.node = child;
                true
            }
            None => false,
        }
    }

    /// The board, with whatever the record marks on it and a letter on each
    /// way on.
    #[must_use]
    pub fn shown(&self) -> (Seen, Marks) {
        if let Some(trial) = &self.trial {
            let mut labels: Vec<(usize, String)> = Vec::new();
            for (number, choice) in (1..).zip(trial.moves()) {
                if let Move::Play(point) = *choice {
                    labels.retain(|(at, _)| *at != point);
                    labels.push((point, i32::to_string(&number)));
                }
            }
            labels.retain(|(at, _)| trial.board().at(*at).is_some());
            let seen = Seen {
                board: trial.board().clone(),
                last: trial.last_stone(),
                number: self.number() + trial.moves().len(),
                taken: {
                    let before = self.record().seen(self.node).taken;
                    let since = trial.taken();
                    [before[0] + since[0], before[1] + since[1]]
                },
            };
            let marks = Marks {
                last: seen.last,
                ko: trial.ko(),
                labels,
                ..Marks::default()
            };
            return (seen, marks);
        }
        let seen = self.record().seen(self.node);
        let node = self.at();
        let mut labels = node.labels.clone();
        for (index, (_, point)) in self.ways().into_iter().enumerate() {
            labels.retain(|(at, _)| *at != point);
            labels.push((point, column_letter(index).to_string()));
        }
        let marks = Marks {
            last: seen.last,
            shapes: node.marks.clone(),
            labels,
            ..Marks::default()
        };
        (seen, marks)
    }

    /// "Move 34 of 211", with what else there is to know about it.
    #[must_use]
    pub fn status(&self) -> String {
        if self.trial.is_some() {
            return format!("Your moves, {} next", self.turn().name());
        }
        let record = self.record();
        let node = self.at();
        if node.children.is_empty() {
            let outcome = record.outcome();
            if !outcome.is_empty() {
                return outcome;
            }
        }
        let number = self.number();
        let length = record.length(self.node);
        if number == 0 && node.play.is_none() {
            return format!("Start of {}", moves(length));
        }
        let passed = matches!(node.play, Some((_, Move::Pass)));
        match node.children.len() {
            _ if passed => format!("Move {number}, a pass"),
            0 | 1 => format!("Move {number} of {length}"),
            ways => format!("Move {number}, {ways} ways on"),
        }
    }

    /// The numbers offered for going to a move: every tenth, or further apart
    /// in a very long game, so that they fit one page.
    #[must_use]
    pub fn stops(&self) -> Vec<usize> {
        let length = self.record().length(self.node);
        let step = (length / 300 + 1) * 10;
        let mut stops: Vec<usize> = (0..length).step_by(step).collect();
        stops.push(length);
        stops
    }

    #[must_use]
    pub fn number(&self) -> usize {
        self.record().seen(self.node).number
    }

    /// Who has which stones, for the head of the comments page.
    #[must_use]
    pub fn players(&self) -> String {
        let named = |stone: Stone, name: &str| {
            if name.is_empty() {
                stone.name().to_owned()
            } else {
                format!("{name} ({})", stone.name())
            }
        };
        let record = self.record();
        format!(
            "{}, {}",
            named(Stone::Black, &record.black),
            named(Stone::White, &record.white)
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sgf::read;

    fn viewer(text: &str) -> Viewer {
        let records = read(text.as_bytes()).expect("a record");
        Viewer::new("record-1.sgf".to_owned(), records, 0, 0)
    }

    #[test]
    fn a_reader_can_step_through_a_game_and_back() {
        let mut viewer = viewer("(;SZ[9]RE[B+R];B[ee];W[cc];B[tt])");
        assert_eq!(viewer.status(), "Start of 3 moves");
        assert!(!viewer.back());
        assert!(viewer.forward());
        assert_eq!(viewer.status(), "Move 1 of 3");
        assert!(viewer.forward() && viewer.forward());
        assert_eq!(viewer.status(), "Black won by resignation");
        assert!(!viewer.forward());
        assert!(viewer.back());
        assert_eq!(viewer.number(), 2);
    }

    #[test]
    fn variations_are_lettered_on_the_board_and_followed_by_a_tap() {
        let mut viewer = viewer("(;SZ[9];B[ee](;W[cc];B[aa])(;W[gg]))");
        viewer.forward();
        assert_eq!(viewer.status(), "Move 1, 2 ways on");
        let (_, marks) = viewer.shown();
        assert_eq!(marks.labels, [(20, "A".to_owned()), (60, "B".to_owned())]);
        assert!(!viewer.follow(0));
        assert!(viewer.follow(60));
        assert_eq!(viewer.status(), "Move 2 of 2");
        assert_eq!(viewer.turn(), Stone::Black);
    }

    #[test]
    fn the_stops_always_include_the_start_and_the_end() {
        let mut text = "(;SZ[19]".to_owned();
        for index in 0..700 {
            text.push_str(if index % 2 == 0 { ";B[]" } else { ";W[]" });
        }
        text.push(')');
        let viewer = viewer(&text);
        let stops = viewer.stops();
        assert_eq!((stops[0], *stops.last().expect("stops")), (0, 700));
        assert!(stops.len() <= 32, "{}", stops.len());
    }

    #[test]
    fn a_readers_own_moves_are_numbered_and_leave_the_record_alone() {
        let mut viewer = viewer("(;SZ[9];B[ee];W[cc];B[gg])");
        viewer.forward();
        assert_eq!(viewer.turn(), Stone::White);
        assert_eq!(viewer.try_move(40), Err(Refusal::Taken));
        assert!(viewer.trial.is_none());
        viewer.try_move(39).expect("an empty point");
        viewer.try_move(41).expect("an empty point");
        assert_eq!(viewer.status(), "Your moves, White next");
        let (seen, marks) = viewer.shown();
        assert_eq!((seen.board.at(39), seen.number), (Some(Stone::White), 3));
        assert_eq!(marks.labels, [(39, "1".to_owned()), (41, "2".to_owned())]);
        viewer.untry();
        viewer.untry();
        assert!(viewer.trial.is_none());
        assert_eq!(viewer.status(), "Move 1 of 3");
    }

    #[test]
    fn a_saved_place_that_is_gone_opens_at_the_start() {
        let records = read(b"(;SZ[9];B[ee])").expect("a record");
        let viewer = Viewer::new("x".to_owned(), records.clone(), 3, 0);
        assert_eq!((viewer.game, viewer.node), (0, 0));
        let viewer = Viewer::new("x".to_owned(), records, 0, 50);
        assert_eq!(viewer.node, 0);
    }
}
