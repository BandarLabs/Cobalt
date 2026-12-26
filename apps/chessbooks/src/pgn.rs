//! Reading one game out of a file.
//!
//! Game files come from sixty years of programs and typists. The rule here is
//! that nothing the file says is lost: a move that cannot be understood ends
//! its line on the board, and whatever follows it is kept as words, so the
//! owner still has every character the file had.
//!
//! Lines inside lines are followed with a list rather than by a function
//! calling itself, so a file nested a thousand deep costs a little memory
//! instead of the stack.

use crate::chess::{self, Side};
use crate::tree::{Game, Node, Note, Outcome, START};

/// More moves than any annotated game has, counting every line. A file that
/// goes past it is kept as words from there on.
const MAX_NODES: usize = 8_000;
const MAX_DEPTH: usize = 48;
const MAX_TAGS: usize = 64;
const MAX_TAG: usize = 400;

/// The bytes of a file as text. Files are written in UTF-8 now and were
/// written in the Windows alphabet for twenty years before that.
pub fn decode(bytes: &[u8]) -> String {
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    if let Ok(text) = std::str::from_utf8(bytes) {
        return text.to_owned();
    }
    bytes
        .iter()
        .map(|byte| match byte {
            0x85 => '\u{2026}',
            0x91 => '\u{2018}',
            0x92 => '\u{2019}',
            0x93 => '\u{201c}',
            0x94 => '\u{201d}',
            0x96 => '\u{2013}',
            0x97 => '\u{2014}',
            0x8a => '\u{160}',
            0x8e => '\u{17d}',
            0x9a => '\u{161}',
            0x9e => '\u{17e}',
            0x80..=0x9f => ' ',
            other => char::from(*other),
        })
        .collect()
}

/// The name and value on a header line, such as `[White "Morphy, Paul"]`.
///
/// Quotes and brackets go missing in real files, and a value may hold quotes
/// of its own with or without the backslash the format asks for.
pub fn tag(line: &str) -> Option<(String, String)> {
    let line = line.trim().strip_prefix('[')?.trim_start();
    let end = line
        .find(|letter: char| letter.is_whitespace() || letter == '"' || letter == ']')
        .unwrap_or(line.len());
    let (name, rest) = line.split_at(end);
    if name.is_empty() || !name.starts_with(|letter: char| letter.is_ascii_alphabetic()) {
        return None;
    }
    let rest = rest.trim();
    let rest = rest.strip_suffix(']').unwrap_or(rest).trim_end();
    let rest = rest.strip_prefix('"').unwrap_or(rest);
    let rest = rest.strip_suffix('"').unwrap_or(rest);
    let value = rest
        .replace("\\\"", "\"")
        .replace("\\\\", "\\")
        .chars()
        .map(|letter| if letter.is_control() { ' ' } else { letter })
        .take(MAX_TAG)
        .collect::<String>();
    Some((name.to_owned(), value.trim().to_owned()))
}

/// Reads one game. Always gives something to look at: a text with no chess
/// in it comes back as words.
pub fn read(bytes: &[u8]) -> Game {
    let text = decode(bytes);
    let (tags, moves) = headers(&text);
    let find = |name: &str| {
        tags.iter()
            .find(|(tag, _)| tag.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.clone())
            .filter(|value| !value.is_empty() && value != "?")
    };
    let fen = find("FEN");
    let variant = find("Variant").unwrap_or_default();
    let shuffled = matches!(
        variant
            .to_ascii_lowercase()
            .replace([' ', '-'], "")
            .as_str(),
        "chess960" | "fischerandom" | "fischerrandom" | "freestyle"
    );
    let known = shuffled
        || matches!(
            variant.to_ascii_lowercase().as_str(),
            "" | "standard" | "chess" | "normal" | "from position"
        );
    let mut problem = None;
    let mut setup = chess::setup(fen.as_deref().unwrap_or(chess::START), shuffled);
    if !known {
        problem = Some(format!(
            "This game is played by the rules of {variant}, which cannot be shown on the board. Its moves are given as they are in the file."
        ));
        if let Some(setup) = &mut setup {
            setup.position = None;
        }
    }
    let setup = setup.unwrap_or_else(|| {
        problem = Some(
            "The starting position in the file cannot be read, so the moves are given as they are in the file."
                .to_owned(),
        );
        chess::Setup {
            men: [b' '; 64],
            turn: Side::White,
            number: 1,
            position: None,
        }
    });
    let outcome = find("Result").and_then(|result| Outcome::read(&result));
    let mut game = Game::new(tags, setup, fen.is_some());
    game.outcome = outcome.unwrap_or_default();
    game.problem = problem;
    Reader::new(game).read(moves)
}

/// Takes the first header off the front of `text`. Some programs put every
/// header on one line, and some put the moves straight after the last one.
pub fn first_tag(text: &str) -> Option<(&str, &str)> {
    if !text.starts_with('[') {
        return None;
    }
    let line = text.find('\n').unwrap_or(text.len());
    let end = text[..line].find("\"]").map_or(line, |end| end + 2);
    Some(text.split_at(end))
}

fn headers(text: &str) -> (Vec<(String, String)>, &str) {
    let mut tags = Vec::new();
    let mut rest = text.trim_start();
    loop {
        if let Some((written, after)) = first_tag(rest) {
            if tags.len() < MAX_TAGS {
                tags.extend(tag(written));
            }
            rest = after.trim_start();
        } else if rest.starts_with('%') {
            let end = rest.find('\n').unwrap_or(rest.len());
            rest = rest[end..].trim_start();
        } else {
            return (tags, rest);
        }
    }
}

/// One line of play while it is being read.
#[derive(Debug, Default)]
struct Frame {
    /// The move the next one follows, or the move whose notes are being added
    /// to.
    at: usize,
    /// The bracket has been opened and no move read yet.
    opening: bool,
    /// The half move named by the number in front of the first move.
    wanted: Option<u32>,
    lead: String,
    /// What the file says after a move that could not be played.
    raw: String,
    broken: bool,
    /// How many brackets are open inside the part kept as words.
    inner: usize,
}

impl Frame {
    /// Whether what comes next is kept as words rather than played.
    const fn wordy(&self) -> bool {
        self.broken || self.inner > 0
    }
}

struct Reader {
    game: Game,
    frames: Vec<Frame>,
    finished: bool,
}

impl Reader {
    fn new(game: Game) -> Self {
        let broken = game.setup.position.is_none();
        Self {
            frames: vec![Frame {
                broken,
                ..Frame::default()
            }],
            game,
            finished: false,
        }
    }

    fn frame(&mut self) -> &mut Frame {
        if self.frames.is_empty() {
            self.frames.push(Frame::default());
        }
        let last = self.frames.len() - 1;
        &mut self.frames[last]
    }

    fn read(mut self, text: &str) -> Game {
        let mut rest = text;
        let mut fresh_line = true;
        while let Some(letter) = rest.chars().next() {
            let after = &rest[letter.len_utf8()..];
            match letter {
                '{' => {
                    let end = after.find('}').unwrap_or(after.len());
                    self.comment(&after[..end]);
                    rest = after.get(end + 1..).unwrap_or_default();
                }
                ';' => {
                    let end = after.find('\n').unwrap_or(after.len());
                    self.comment(&after[..end]);
                    rest = &after[end..];
                }
                '%' if fresh_line => {
                    let end = after.find('\n').unwrap_or(after.len());
                    rest = &after[end..];
                }
                // A header in the middle of the moves is a damaged file
                // rather than something anybody wrote.
                '[' | '<' => {
                    let close = if letter == '[' { ']' } else { '>' };
                    let end = after.find([close, '\n']).map_or(after.len(), |end| end + 1);
                    rest = &after[end..];
                }
                '(' => {
                    self.open();
                    rest = after;
                }
                ')' => {
                    self.close();
                    rest = after;
                }
                '}' | ']' | '>' => rest = after,
                space if space.is_whitespace() => {
                    fresh_line |= space == '\n';
                    rest = after;
                    continue;
                }
                _ => {
                    let end = word_end(rest);
                    self.word(&rest[..end]);
                    rest = &rest[end..];
                }
            }
            fresh_line = false;
        }
        // Brackets left open at the end of a cut-off file close themselves.
        while self.frames.len() > 1 {
            self.close();
        }
        if let Some(main) = self.frames.pop() {
            if !main.raw.trim().is_empty() {
                self.game.say(main.at, &main.raw);
            }
        }
        self.game
    }

    fn comment(&mut self, text: &str) {
        let words = plain(text);
        if words.is_empty() {
            return;
        }
        let frame = self.frame();
        if frame.wordy() && !frame.raw.is_empty() {
            add_word(&mut frame.raw, &words);
        } else if frame.opening {
            add_word(&mut frame.lead, &words);
        } else {
            let at = frame.at;
            self.game.say(at, &words);
        }
    }

    fn open(&mut self) {
        let depth = self.frames.len();
        let frame = self.frame();
        if frame.wordy() || depth >= MAX_DEPTH {
            frame.inner += 1;
            add_word(&mut frame.raw, "(");
            return;
        }
        // A bracket straight after a bracket belongs to the same move.
        let at = frame.at;
        self.frames.push(Frame {
            at,
            opening: true,
            ..Frame::default()
        });
    }

    fn close(&mut self) {
        let depth = self.frames.len();
        let frame = self.frame();
        if frame.inner > 0 {
            frame.inner -= 1;
            frame.raw.push(')');
            if !frame.wordy() {
                let (at, words) = (frame.at, std::mem::take(&mut frame.raw));
                self.game.say(at, &words);
            }
            return;
        }
        if depth <= 1 {
            // A bracket closed that was never opened.
            return;
        }
        let Some(done) = self.frames.pop() else {
            return;
        };
        let mut words = done.lead;
        add_word(&mut words, &done.raw);
        if done.opening {
            // No move was understood, so the bracket is only words.
            if !words.trim().is_empty() {
                let host = self.frame().at;
                self.game.say(host, &format!("({})", words.trim()));
            }
        } else if !done.raw.trim().is_empty() {
            self.game.say(done.at, &done.raw);
        }
    }

    fn word(&mut self, word: &str) {
        let main = self.frames.len() == 1;
        if main && self.finished {
            return;
        }
        let outcome = Outcome::read(word);
        if let Some(outcome) = outcome.filter(|_| main) {
            if outcome != Outcome::Unknown {
                self.game.outcome = outcome;
            }
            self.finished = true;
            return;
        }
        let frame = self.frame();
        if frame.wordy() {
            add_word(&mut frame.raw, word);
            return;
        }
        if outcome.is_some() {
            // The result a line would have led to.
            if word != "*" && !frame.opening {
                let at = frame.at;
                self.game.say(at, word);
            }
            return;
        }
        if let Some(sign) = word.strip_prefix('$') {
            let sign = sign.parse::<u32>().unwrap_or(0);
            self.sign(sign);
            return;
        }
        let (number, rest) = move_number(word);
        if let Some((number, black)) = number {
            let side = if black { Side::Black } else { Side::White };
            let wanted = self.game.ply_of(number, side);
            self.frame().wanted = wanted;
        } else if word
            .chars()
            .all(|letter| matches!(letter, '.' | '\u{2026}'))
        {
            // "14. ... Nf6", with the dots standing on their own.
            let frame = self.frame();
            frame.wanted = frame.wanted.map(|ply| ply + 1);
            return;
        }
        if rest.is_empty() {
            return;
        }
        if let Some(sign) = spoken_sign(rest) {
            self.sign(sign);
            return;
        }
        if matches!(rest, "e.p." | "ep" | "e.p" | "ch" | "dbl" | "mate") {
            return;
        }
        if rest.chars().all(|letter| "!?+#\u{2020}".contains(letter)) {
            let marks = rest
                .chars()
                .filter(|letter| matches!(letter, '!' | '?'))
                .collect::<String>();
            self.mark(&marks);
            return;
        }
        self.play(rest);
    }

    /// Marks the last move, unless it already carries a mark.
    fn mark(&mut self, marks: &str) {
        let frame = self.frame();
        let (at, opening) = (frame.at, frame.opening);
        if at != START && !opening && self.game.nodes[at].marks.is_empty() {
            marks.clone_into(&mut self.game.nodes[at].marks);
        }
    }

    fn sign(&mut self, sign: u32) {
        let marks = match sign {
            1 => "!",
            2 => "?",
            3 => "!!",
            4 => "??",
            5 => "!?",
            6 => "?!",
            _ => "",
        };
        if marks.is_empty() {
            if let Some(words) = sign_words(sign) {
                let frame = self.frame();
                if !frame.opening {
                    let at = frame.at;
                    self.game.say(at, words);
                }
            }
        } else {
            self.mark(marks);
        }
    }

    fn play(&mut self, written: &str) {
        let mark_start = written
            .find(['!', '?'])
            .filter(|start| *start > 0)
            .unwrap_or(written.len());
        let marks = written[mark_start..]
            .chars()
            .filter(|letter| matches!(letter, '!' | '?'))
            .take(2)
            .collect::<String>();
        let frame = self.frame();
        let (at, opening, wanted) = (frame.at, frame.opening, frame.wanted.take());
        // A line may follow any earlier move, or the last one: the number in
        // front of it says which, and the format's own rule is that it
        // replaces the move just made.
        let mut parents = Vec::with_capacity(3);
        if opening {
            parents.extend(wanted.and_then(|ply| self.before(at, ply)));
            let usual = self.game.nodes[at].parent;
            for parent in [usual, at] {
                if !parents.contains(&parent) {
                    parents.push(parent);
                }
            }
        } else {
            parents.push(at);
        }
        let full = self.game.nodes.len() >= MAX_NODES;
        let played = parents.into_iter().filter(|_| !full).find_map(|parent| {
            let position = self.game.nodes[parent].position.as_ref()?;
            Some((parent, chess::play(position, written)?))
        });
        let Some((parent, played)) = played else {
            self.give_up(written, wanted, full);
            return;
        };
        let frame = self.frame();
        let lead = std::mem::take(&mut frame.lead);
        let index = self.game.add(
            Node {
                parent,
                next: None,
                ply: self.game.nodes[parent].ply + 1,
                san: played.san,
                marks,
                squares: played.squares,
                position: Some(played.position),
                lead,
                notes: Vec::new(),
                host: opening.then_some(at),
            },
            !opening,
        );
        if opening {
            self.game.nodes[at].notes.push(Note::Line(index));
        }
        let frame = self.frame();
        frame.opening = false;
        frame.at = index;
    }

    /// The move, on the way to `at`, that comes just before half move `ply`.
    fn before(&self, at: usize, ply: u32) -> Option<usize> {
        let target = ply.checked_sub(1)?;
        let mut node = at;
        loop {
            let entry = &self.game.nodes[node];
            if entry.ply == target {
                return Some(node);
            }
            if entry.ply < target || node == START {
                return None;
            }
            node = entry.parent;
        }
    }

    /// Ends this line here and keeps the rest of it as words.
    fn give_up(&mut self, written: &str, wanted: Option<u32>, full: bool) {
        let main = self.frames.len() == 1;
        let (at, opening) = {
            let frame = self.frame();
            (frame.at, frame.opening)
        };
        let ply = match wanted {
            Some(ply) if opening => ply,
            _ => self.game.nodes[at].ply + 1,
        };
        let (number, side) = self.game.number(ply);
        let dots = if side.is_black() { "..." } else { "." };
        let words = if opening && wanted.is_none() {
            written.to_owned()
        } else {
            format!("{number}{dots} {written}")
        };
        if main && self.game.problem.is_none() {
            self.game.problem = Some(if full {
                "This game is too long to show on the board to its end. The rest is given as it is in the file."
                    .to_owned()
            } else {
                format!(
                    "The file has {words} here, which is not a move in this position. The rest is given as it is in the file."
                )
            });
        }
        let frame = self.frame();
        frame.broken = true;
        frame.raw = words;
    }
}

/// Where the word at the start of `text` ends.
fn word_end(text: &str) -> usize {
    let mut letters = text.char_indices().peekable();
    while let Some((index, letter)) = letters.next() {
        match letter {
            // "a8(Q)" is one move, not a move and a line of play.
            '(' if is_promotion(&text[index..]) => {
                letters.next();
                letters.next();
            }
            '(' | ')' | '{' | '}' | ';' | '<' | '>' | '[' | ']' => return index.max(1),
            '$' if index > 0 => return index,
            space if space.is_whitespace() => return index,
            _ => {}
        }
    }
    text.len()
}

fn is_promotion(text: &str) -> bool {
    matches!(text.as_bytes(), [b'(', b'Q' | b'R' | b'B' | b'N', b')', ..])
}

/// The number at the front of "14.Nf3", "14..." or "14", whether dots say it
/// is Black's, and what is left.
fn move_number(word: &str) -> (Option<(u32, bool)>, &str) {
    let digits = word
        .find(|letter: char| !letter.is_ascii_digit())
        .unwrap_or(word.len());
    if digits == 0 || digits > 4 {
        return (None, word);
    }
    let (number, rest) = word.split_at(digits);
    if !rest.is_empty() && !rest.starts_with(['.', '\u{2026}']) {
        // "0-0" and "1-0" begin with a digit and are not numbers.
        return (None, word);
    }
    let after = rest.trim_start_matches(['.', '\u{2026}']);
    let dots = &rest[..rest.len() - after.len()];
    let black = dots.len() > 1;
    (
        number.parse().ok().map(|number: u32| (number, black)),
        after,
    )
}

/// Signs some programs write out in place of their numbers.
fn spoken_sign(word: &str) -> Option<u32> {
    Some(match word {
        "=" => 10,
        "\u{221e}" => 13,
        "+=" | "+/=" | "\u{2a72}" => 14,
        "=+" | "=/+" | "\u{2a71}" => 15,
        "+/-" | "\u{b1}" => 16,
        "-/+" | "\u{2213}" => 17,
        "+-" => 18,
        "-+" => 19,
        "N" => 146,
        _ => return None,
    })
}

/// What the numbered signs of the format mean, for those that say something
/// about the position. The rest are printers' marks.
fn sign_words(sign: u32) -> Option<&'static str> {
    Some(match sign {
        7 | 8 => "The only move.",
        9 => "The worst move.",
        10..=12 => "The position is equal.",
        13 => "The position is unclear.",
        14 => "White is slightly better.",
        15 => "Black is slightly better.",
        16 => "White is better.",
        17 => "Black is better.",
        18 | 20 => "White is winning.",
        19 | 21 => "Black is winning.",
        22 | 23 => "Whoever moves loses by it.",
        32 | 33 => "This side is ahead in development.",
        36 | 37 => "This side has the initiative.",
        40 | 41 => "This side has the attack.",
        44 | 45 => "There is compensation for the material.",
        132 | 133 => "There is counterplay.",
        138 | 139 => "This side is short of time.",
        146 => "A new move.",
        _ => return None,
    })
}

/// A comment without the instructions some programs hide in it, such as the
/// clock and coloured arrows, with its lines joined and its paragraphs kept.
fn plain(text: &str) -> String {
    let mut visible = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("[%") {
        visible.push_str(&rest[..start]);
        rest = rest[start..]
            .find(']')
            .map_or("", |end| &rest[start + end + 1..]);
    }
    visible.push_str(rest);
    let mut words = String::with_capacity(visible.len());
    let mut blank = false;
    for line in visible.lines() {
        let mut any = false;
        for word in line.split_whitespace() {
            any = true;
            if !words.is_empty() {
                words.push_str(if blank { "\n\n" } else { " " });
            }
            blank = false;
            words.extend(word.chars().filter(|letter| !letter.is_control()));
        }
        blank |= !any;
    }
    words
}

fn add_word(text: &mut String, word: &str) {
    if word.is_empty() {
        return;
    }
    if !text.is_empty() && !text.ends_with('(') && !text.ends_with(char::is_whitespace) {
        text.push(' ');
    }
    text.push_str(word);
}

#[cfg(test)]
#[path = "pgn_tests.rs"]
mod tests;
