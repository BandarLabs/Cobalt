//! Reads and writes game records in SGF, the text format nearly every record
//! is kept in.
//!
//! A record is a tree: a main line, with variations hanging off it. Files
//! come from many programs over thirty years, so the reader keeps going past
//! what it does not know and stops only at what it cannot make sense of.
//! Nothing here calls itself: a file of a hundred thousand open brackets is
//! refused by a count, not by running out of stack.

use std::fmt::Write as _;

use crate::rules::{Board, Move, Stone, MAX_LINES};

/// The longest file read. The largest archives of one game with every
/// comment are a tenth of this.
pub const MAX_FILE: usize = 1024 * 1024;
const MAX_NODES: usize = 20_000;
const MAX_GAMES: usize = 200;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Mark {
    Triangle,
    Square,
    Circle,
    Cross,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Node {
    pub parent: Option<usize>,
    /// The first is the main line.
    pub children: Vec<usize>,
    /// Whose move, and where. A point is always on the board.
    pub play: Option<(Stone, Move)>,
    /// Stones added or taken off by hand.
    pub setup: Vec<(usize, Option<Stone>)>,
    pub comment: String,
    pub marks: Vec<(usize, Mark)>,
    pub labels: Vec<(usize, String)>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Record {
    pub lines: usize,
    pub nodes: Vec<Node>,
    pub black: String,
    pub white: String,
    pub result: String,
    /// White's points for playing second, in half points, when it says.
    pub komi_halves: Option<i32>,
    pub date: String,
    pub event: String,
    pub name: String,
}

/// Why a file could not be shown, in words for the person who sent it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Trouble {
    NotARecord,
    CutShort,
    TooLarge,
    BoardSize,
    AnotherGame,
}

impl Trouble {
    #[must_use]
    pub const fn words(self) -> &'static str {
        match self {
            Self::NotARecord => "It is not an SGF file.",
            Self::CutShort => "The file ends in the middle of the record.",
            Self::TooLarge => "It holds more moves than this app can open.",
            Self::BoardSize => "Its board is not between 2 and 19 lines square.",
            Self::AnotherGame => "It is a record of a different game.",
        }
    }
}

type Property = (String, Vec<Vec<u8>>);

/// Reads every game in a file.
///
/// # Errors
///
/// Says what is wrong when not one game can be read.
pub fn read(bytes: &[u8]) -> Result<Vec<Record>, Trouble> {
    if bytes.len() > MAX_FILE {
        return Err(Trouble::TooLarge);
    }
    let mut trees = Vec::new();
    let mut reader = Reader { bytes, at: 0 };
    while trees.len() < MAX_GAMES && reader.find_tree() {
        match reader.tree() {
            Ok(tree) => trees.push(tree),
            // A damaged game after good ones does not take them with it.
            Err(trouble) if trees.is_empty() => return Err(trouble),
            Err(_) => break,
        }
    }
    if trees.is_empty() {
        return Err(Trouble::NotARecord);
    }
    let mut records = Vec::new();
    let mut trouble = Trouble::NotARecord;
    for tree in trees {
        match record(&tree) {
            Ok(record) => records.push(record),
            Err(problem) => trouble = problem,
        }
    }
    if records.is_empty() {
        Err(trouble)
    } else {
        Ok(records)
    }
}

struct RawNode {
    parent: Option<usize>,
    properties: Vec<Property>,
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.at).copied()
    }

    /// Moves to the next bracket that opens a game, which is one followed by
    /// a node. Mail headers and prose before it are passed over.
    fn find_tree(&mut self) -> bool {
        while let Some(byte) = self.peek() {
            if byte == b'(' {
                let next = self.bytes[self.at + 1..]
                    .iter()
                    .find(|byte| !byte.is_ascii_whitespace());
                if next == Some(&b';') {
                    return true;
                }
            }
            self.at += 1;
        }
        false
    }

    fn tree(&mut self) -> Result<Vec<RawNode>, Trouble> {
        let mut nodes: Vec<RawNode> = Vec::new();
        // Where to go back to when a bracket closes.
        let mut open: Vec<Option<usize>> = Vec::new();
        let mut current: Option<usize> = None;
        while let Some(byte) = self.peek() {
            match byte {
                b'(' => {
                    if open.len() > MAX_NODES {
                        return Err(Trouble::TooLarge);
                    }
                    open.push(current);
                    self.at += 1;
                }
                b')' => {
                    self.at += 1;
                    current = open.pop().ok_or(Trouble::NotARecord)?;
                    if open.is_empty() {
                        return if nodes.is_empty() {
                            Err(Trouble::NotARecord)
                        } else {
                            Ok(nodes)
                        };
                    }
                }
                b';' => {
                    self.at += 1;
                    if nodes.len() >= MAX_NODES {
                        return Err(Trouble::TooLarge);
                    }
                    let properties = self.properties()?;
                    nodes.push(RawNode {
                        parent: current,
                        properties,
                    });
                    current = Some(nodes.len() - 1);
                }
                // Stray text between nodes means nothing in the format.
                _ => self.at += 1,
            }
        }
        // Many old files lost their last bracket and nothing else. A file cut
        // off inside a value is caught in `value`.
        if nodes.len() > 1 {
            Ok(nodes)
        } else {
            Err(Trouble::CutShort)
        }
    }

    fn properties(&mut self) -> Result<Vec<Property>, Trouble> {
        let mut properties: Vec<Property> = Vec::new();
        loop {
            let mut name = String::new();
            loop {
                match self.peek() {
                    // The oldest files write AddBlack for AB: the small
                    // letters are there to be read, not to be kept.
                    Some(byte) if byte.is_ascii_uppercase() => name.push(char::from(byte)),
                    Some(byte) if byte.is_ascii_lowercase() || byte.is_ascii_whitespace() => {}
                    Some(b'[') if !name.is_empty() => break,
                    _ => return Ok(properties),
                }
                self.at += 1;
            }
            let mut values = Vec::new();
            loop {
                while self.peek().is_some_and(|byte| byte.is_ascii_whitespace()) {
                    self.at += 1;
                }
                if self.peek() != Some(b'[') {
                    break;
                }
                self.at += 1;
                values.push(self.value()?);
            }
            properties.push((name, values));
        }
    }

    /// The text up to the closing bracket. A backslash keeps the character
    /// after it, whatever it is, and joins two lines when that is a new line.
    fn value(&mut self) -> Result<Vec<u8>, Trouble> {
        let mut value = Vec::new();
        while let Some(byte) = self.peek() {
            self.at += 1;
            match byte {
                b']' => return Ok(value),
                b'\\' => {
                    let Some(kept) = self.peek() else { break };
                    self.at += 1;
                    if kept == b'\r' && self.peek() == Some(b'\n') {
                        self.at += 1;
                    } else if kept != b'\n' && kept != b'\r' {
                        value.push(kept);
                    }
                }
                _ => value.push(byte),
            }
        }
        Err(Trouble::CutShort)
    }
}

/// Text as the file meant it. Old records are in Latin-1 without saying so,
/// and every byte is a character there, so it is what is left when the bytes
/// are not UTF-8. A character set of two bytes to a letter would come out as
/// nonsense that way, so its letters are left out instead.
fn words(value: &[u8], many_byte: bool) -> String {
    let text = match std::str::from_utf8(value) {
        Ok(text) => text.to_owned(),
        Err(_) if many_byte => value
            .iter()
            .filter(|byte| byte.is_ascii())
            .map(|&byte| char::from(byte))
            .collect(),
        Err(_) => value.iter().map(|&byte| char::from(byte)).collect(),
    };
    let text = text.replace("\r\n", "\n").replace(['\r', '\t'], " ");
    text.chars()
        .filter(|letter| *letter == '\n' || !letter.is_control())
        .collect::<String>()
        .trim()
        .to_owned()
}

fn record(tree: &[RawNode]) -> Result<Record, Trouble> {
    let first = |name: &str| {
        tree.first()
            .and_then(|root| root.properties.iter().find(|(key, _)| key == name))
            .and_then(|(_, values)| values.first())
    };
    let many_byte = first("CA").is_some_and(|name| {
        let name = String::from_utf8_lossy(name).to_ascii_lowercase();
        ["gb", "big5", "jis", "euc", "2022", "949"]
            .iter()
            .any(|part| name.contains(part))
    });
    let text = |name: &str| first(name).map(|value| words(value, many_byte));
    if text("GM").is_some_and(|game| !matches!(game.as_str(), "1" | "")) {
        return Err(Trouble::AnotherGame);
    }
    let lines = match text("SZ") {
        None => MAX_LINES,
        Some(size) => {
            let (across, down) = size.split_once(':').unwrap_or((&size, &size));
            match (across.trim().parse::<usize>(), down.trim().parse::<usize>()) {
                (Ok(across), Ok(down)) if across == down => across,
                _ => return Err(Trouble::BoardSize),
            }
        }
    };
    if !(2..=MAX_LINES).contains(&lines) {
        return Err(Trouble::BoardSize);
    }
    let one_line = |name: &str| {
        text(name)
            .unwrap_or_default()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    };
    let mut record = Record {
        lines,
        nodes: Vec::with_capacity(tree.len()),
        black: one_line("PB"),
        white: one_line("PW"),
        result: one_line("RE"),
        komi_halves: halves_in(&one_line("KM")),
        date: one_line("DT"),
        event: one_line("EV"),
        name: one_line("GN"),
    };
    for raw in tree {
        let index = record.nodes.len();
        if let Some(parent) = raw.parent {
            if let Some(parent) = record.nodes.get_mut(parent) {
                parent.children.push(index);
            }
        }
        let mut node = node(&raw.properties, lines, many_byte);
        node.parent = raw.parent;
        record.nodes.push(node);
    }
    Ok(record)
}

fn node(properties: &[Property], lines: usize, many_byte: bool) -> Node {
    let mut node = Node::default();
    for (name, values) in properties {
        let points = || values.iter().flat_map(move |value| stretch(value, lines));
        match name.as_str() {
            "B" | "W" if node.play.is_none() => {
                let stone = if name == "B" {
                    Stone::Black
                } else {
                    Stone::White
                };
                if let Some(value) = values.first() {
                    node.play = Some((stone, played(value, lines)));
                }
            }
            "AB" => node
                .setup
                .extend(points().map(|point| (point, Some(Stone::Black)))),
            "AW" => node
                .setup
                .extend(points().map(|point| (point, Some(Stone::White)))),
            "AE" => node.setup.extend(points().map(|point| (point, None))),
            "TR" => node.marks.extend(points().map(|p| (p, Mark::Triangle))),
            "SQ" => node.marks.extend(points().map(|p| (p, Mark::Square))),
            "CR" => node.marks.extend(points().map(|p| (p, Mark::Circle))),
            "MA" => node.marks.extend(points().map(|p| (p, Mark::Cross))),
            "LB" => {
                for value in values {
                    if let Some(split) = value.iter().position(|byte| *byte == b':') {
                        let label = words(&value[split + 1..], many_byte);
                        if let (Some(point), false) =
                            (place(&value[..split], lines), label.is_empty())
                        {
                            node.labels.push((point, label.chars().take(3).collect()));
                        }
                    }
                }
            }
            "C" => {
                node.comment = values
                    .iter()
                    .map(|value| words(value, many_byte))
                    .collect::<Vec<_>>()
                    .join("\n");
            }
            _ => {}
        }
    }
    node
}

/// A move. An empty value is a pass, and so is `tt` on every board it does
/// not fit, which is how the format wrote a pass in its third version.
fn played(value: &[u8], lines: usize) -> Move {
    place(value, lines).map_or(Move::Pass, Move::Play)
}

fn place(value: &[u8], lines: usize) -> Option<usize> {
    let text: Vec<u8> = value
        .iter()
        .copied()
        .filter(|byte| !byte.is_ascii_whitespace())
        .collect();
    crate::rules::from_letters(std::str::from_utf8(&text).ok()?, lines)
}

/// One point, or every point of a rectangle written as two corners.
fn stretch(value: &[u8], lines: usize) -> Vec<usize> {
    let Some(split) = value.iter().position(|byte| *byte == b':') else {
        return place(value, lines).into_iter().collect();
    };
    let (Some(from), Some(to)) = (
        place(&value[..split], lines),
        place(&value[split + 1..], lines),
    ) else {
        return Vec::new();
    };
    let (left, right) = (
        (from % lines).min(to % lines),
        (from % lines).max(to % lines),
    );
    let (top, foot) = (
        (from / lines).min(to / lines),
        (from / lines).max(to / lines),
    );
    (top..=foot)
        .flat_map(|row| (left..=right).map(move |column| row * lines + column))
        .collect()
}

/// Where a reader has got to in a record.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Seen {
    pub board: Board,
    pub last: Option<usize>,
    /// How many moves have been played on the way here.
    pub number: usize,
    /// How many stones each side has captured: Black first.
    pub taken: [usize; 2],
}

impl Record {
    /// The way from the start to a node, both included.
    #[must_use]
    pub fn path(&self, node: usize) -> Vec<usize> {
        let mut path = Vec::new();
        let mut at = (node < self.nodes.len()).then_some(node);
        while let Some(index) = at {
            path.push(index);
            at = self.nodes[index].parent;
        }
        path.reverse();
        path
    }

    /// The board as it is after a node.
    #[must_use]
    pub fn seen(&self, node: usize) -> Seen {
        let mut seen = Seen {
            board: Board::new(self.lines),
            last: None,
            number: 0,
            taken: [0; 2],
        };
        for index in self.path(node) {
            let node = &self.nodes[index];
            for &(point, stone) in &node.setup {
                seen.board.set(point, stone);
            }
            if let Some((stone, choice)) = node.play {
                seen.number += 1;
                seen.last = None;
                if let Move::Play(point) = choice {
                    seen.taken[stone.index()] += seen.board.place_as_recorded(point, stone);
                    seen.last = Some(point);
                }
            }
        }
        seen
    }

    /// The last node reached by always taking the first way on.
    #[must_use]
    pub fn end_of(&self, node: usize) -> usize {
        let mut at = node;
        while let Some(&next) = self.nodes.get(at).and_then(|node| node.children.first()) {
            at = next;
        }
        at
    }

    /// The node after a number of moves on the line that runs through `node`
    /// and then takes the first way on.
    #[must_use]
    pub fn at_move(&self, node: usize, number: usize) -> usize {
        let mut played = 0;
        let mut found = 0;
        for index in self.path(self.end_of(node)) {
            played += usize::from(self.nodes[index].play.is_some());
            if played > number {
                break;
            }
            found = index;
        }
        found
    }

    /// How many moves the line through `node` has in all.
    #[must_use]
    pub fn length(&self, node: usize) -> usize {
        self.path(self.end_of(node))
            .into_iter()
            .filter(|&index| self.nodes[index].play.is_some())
            .count()
    }

    /// What to call the game in a list.
    #[must_use]
    pub fn title(&self) -> String {
        match (self.black.as_str(), self.white.as_str()) {
            ("", "") if !self.name.is_empty() => self.name.clone(),
            ("", "") if !self.event.is_empty() => self.event.clone(),
            ("", "") => "Players not named".to_owned(),
            (black, "") => format!("{black}, Black"),
            ("", white) => format!("{white}, White"),
            (black, white) => format!("{black} and {white}"),
        }
    }

    /// The result in words, or nothing when the record has none or writes it
    /// some way of its own.
    #[must_use]
    pub fn outcome(&self) -> String {
        let text = self.result.trim();
        let (side, how) = match text.split_once('+') {
            Some((side, how)) => (side.trim(), how.trim()),
            None => {
                return if matches!(text, "0" | "Draw" | "draw") {
                    "A draw".to_owned()
                } else {
                    String::new()
                }
            }
        };
        let winner = match side {
            "B" | "b" => "Black",
            "W" | "w" => "White",
            _ => return String::new(),
        };
        match how {
            "" => format!("{winner} won"),
            "R" | "r" | "Resign" | "resign" => format!("{winner} won by resignation"),
            "T" | "t" | "Time" | "time" => format!("{winner} won on time"),
            "F" | "f" | "Forfeit" | "forfeit" => format!("{winner} won by forfeit"),
            points if points.parse::<f32>().is_ok() => {
                let unit = if points == "1" { "point" } else { "points" };
                format!("{winner} won by {points} {unit}")
            }
            _ => format!("{winner} won"),
        }
    }
}

/// A finished game of one's own, ready to be written.
pub struct Own<'a> {
    pub lines: usize,
    pub handicap: &'a [usize],
    pub komi: String,
    pub black: &'a str,
    pub white: &'a str,
    pub result: String,
    pub first: Stone,
    pub moves: &'a [Move],
}

/// Writes a game in the same format it reads.
#[must_use]
pub fn write(own: &Own) -> String {
    let mut text = format!(
        "(;GM[1]FF[4]CA[UTF-8]SZ[{}]KM[{}]PB[{}]PW[{}]RE[{}]",
        own.lines, own.komi, own.black, own.white, own.result
    );
    if !own.handicap.is_empty() {
        let _ = write!(text, "HA[{}]AB", own.handicap.len());
        for &point in own.handicap {
            let _ = write!(text, "[{}]", crate::rules::letters(point, own.lines));
        }
    }
    let mut side = own.first;
    for (index, choice) in own.moves.iter().enumerate() {
        if index % 10 == 0 {
            text.push('\n');
        }
        let key = match side {
            Stone::Black => 'B',
            Stone::White => 'W',
        };
        let at = match choice {
            Move::Play(point) => crate::rules::letters(*point, own.lines),
            Move::Pass => String::new(),
        };
        let _ = write!(text, ";{key}[{at}]");
        side = side.other();
    }
    text.push_str(")\n");
    text
}

/// "6.5" as thirteen halves. Some programs write 5.50 or 650 for 6.5 points,
/// and anything past what a game could have is taken for no answer.
fn halves_in(text: &str) -> Option<i32> {
    let points: f32 = text.trim().parse().ok()?;
    #[allow(
        clippy::cast_possible_truncation,
        reason = "checked against the range first"
    )]
    (points.abs() <= 200.0).then(|| (points * 2.0).round() as i32)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(text: &str) -> Record {
        read(text.as_bytes()).expect("a record").remove(0)
    }

    #[test]
    fn a_record_with_variations_keeps_the_main_line_first() {
        let record = one("(;GM[1]SZ[9]PB[A]PW[B];B[ee];W[cc](;B[dd];W[aa])(;B[ff]C[Other]))");
        assert_eq!(record.lines, 9);
        assert_eq!(record.title(), "A and B");
        assert_eq!(record.length(0), 4);
        assert_eq!(record.nodes[2].children.len(), 2);
        let end = record.seen(record.end_of(0));
        assert_eq!(end.number, 4);
        assert_eq!(end.last, Some(0));
        let other = record.nodes[2].children[1];
        assert_eq!(record.nodes[other].comment, "Other");
        assert_eq!(record.seen(other).number, 3);
        assert_eq!(record.length(other), 3);
    }

    #[test]
    fn going_to_a_move_follows_the_line_being_read() {
        let record = one("(;SZ[9];B[ee](;W[cc];B[dd])(;W[ff];B[gg];W[hh]))");
        let other = record.nodes[1].children[1];
        assert_eq!(record.at_move(other, 0), 0);
        assert_eq!(record.at_move(other, 2), other);
        assert_eq!(record.seen(record.at_move(other, 3)).last, Some(60));
        assert_eq!(record.at_move(other, 99), record.end_of(other));
    }

    #[test]
    fn setup_marks_labels_and_rectangles_are_read() {
        let record = one("(;SZ[9]AB[aa:bb][ee]AW[ii]AE[bb]TR[ee]SQ[aa]LB[cc:A][dd:12345]MA[zz])");
        let seen = record.seen(0);
        assert_eq!(seen.board.stones(Stone::Black), 4);
        assert_eq!(seen.board.stones(Stone::White), 1);
        assert_eq!(
            record.nodes[0].marks,
            [(40, Mark::Triangle), (0, Mark::Square)]
        );
        assert_eq!(
            record.nodes[0].labels,
            [(20, "A".to_owned()), (30, "123".to_owned())]
        );
    }

    #[test]
    fn captures_happen_in_a_record_as_they_do_in_a_game() {
        let record = one("(;SZ[9];B[ba];W[aa];B[ab])");
        let seen = record.seen(record.end_of(0));
        assert_eq!(seen.board.stones(Stone::White), 0);
    }

    #[test]
    fn an_escaped_bracket_and_a_split_line_are_part_of_the_comment() {
        let record = one("(;SZ[9]C[one \\] two\\\n three\\: four])");
        assert_eq!(record.nodes[0].comment, "one ] two three: four");
    }

    #[test]
    fn passes_are_read_in_both_ways_of_writing_them() {
        let record = one("(;SZ[19];B[];W[tt];B[aa])");
        assert_eq!(record.nodes[1].play, Some((Stone::Black, Move::Pass)));
        assert_eq!(record.nodes[2].play, Some((Stone::White, Move::Pass)));
        assert_eq!(record.seen(3).number, 3);
    }

    #[test]
    fn text_before_the_record_and_long_property_names_are_passed_over() {
        let record = one("From: a friend (hello)\n\n(;GaMe[1]SiZe[9]\n;Black[ee]\n;White[cc])");
        assert_eq!(record.lines, 9);
        assert_eq!(record.length(0), 2);
    }

    #[test]
    fn old_text_in_latin_letters_and_double_byte_text_do_not_stop_a_record() {
        let mut bytes = b"(;SZ[9]PB[Andr".to_vec();
        bytes.push(0xe9);
        bytes.extend(b"];B[ee])");
        assert_eq!(read(&bytes).expect("a record")[0].black, "Andr\u{e9}");
        let mut bytes = b"(;CA[GB2312]SZ[9]PB[".to_vec();
        bytes.extend([0xce, 0xe2]);
        bytes.extend(b" 9p];B[ee])");
        assert_eq!(read(&bytes).expect("a record")[0].black, "9p");
    }

    #[test]
    fn several_games_in_one_file_are_all_read() {
        let games = read(b"(;SZ[9]PB[One];B[aa])\n(;SZ[13]PB[Two];B[bb])").expect("two");
        assert_eq!(games.len(), 2);
        assert_eq!(games[1].lines, 13);
    }

    #[test]
    fn damaged_files_are_refused_with_a_reason_and_never_panic() {
        for (text, trouble) in [
            ("", Trouble::NotARecord),
            ("hello", Trouble::NotARecord),
            ("()", Trouble::NotARecord),
            ("(;SZ[9];B[ee];C[cut off here", Trouble::CutShort),
            ("(;", Trouble::CutShort),
            ("(;GM[2];B[ee])", Trouble::AnotherGame),
            ("(;SZ[25];B[ee])", Trouble::BoardSize),
            ("(;SZ[0];B[ee])", Trouble::BoardSize),
            ("(;SZ[9:13];B[ee])", Trouble::BoardSize),
            ("(;SZ[x];B[ee])", Trouble::BoardSize),
        ] {
            assert_eq!(read(text.as_bytes()), Err(trouble), "{text}");
        }
        let deep = "(;".repeat(MAX_NODES + 5);
        assert_eq!(read(deep.as_bytes()), Err(Trouble::TooLarge));
        // Every way of cutting a good file short.
        let good = "(;GM[1]SZ[9]AB[aa:cc]LB[dd:x];B[ee]C[a \\] b](;W[ff])(;W[gg]TR[aa]))";
        for end in 0..good.len() {
            let _ = read(&good.as_bytes()[..end]);
        }
    }

    #[test]
    fn a_file_that_lost_only_its_last_bracket_still_opens() {
        assert_eq!(one("(;SZ[9];B[ee];W[cc]").length(0), 2);
    }

    #[test]
    fn a_game_written_out_reads_back_the_same() {
        let moves = [Move::Play(40), Move::Pass, Move::Play(0)];
        let text = write(&Own {
            lines: 9,
            handicap: &[20, 60],
            komi: "2.5".to_owned(),
            black: "Black",
            white: "Computer",
            result: "W+3.5".to_owned(),
            first: Stone::White,
            moves: &moves,
        });
        let record = one(&text);
        assert_eq!(record.outcome(), "White won by 3.5 points");
        assert_eq!(record.length(0), 3);
        assert_eq!(record.nodes[1].play, Some((Stone::White, Move::Play(40))));
        assert_eq!(record.seen(0).board.stones(Stone::Black), 2);
    }

    #[test]
    fn results_are_put_into_words_and_unknown_ones_are_left_out() {
        let mut record = one("(;SZ[9];B[ee])");
        for (written, words) in [
            ("B+R", "Black won by resignation"),
            ("W+1", "White won by 1 point"),
            ("0", "A draw"),
            ("?", ""),
            ("X+3", ""),
        ] {
            record.result = written.to_owned();
            assert_eq!(record.outcome(), words, "{written}");
        }
    }
}
