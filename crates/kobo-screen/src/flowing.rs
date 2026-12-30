//! Makes paragraphs of a PDF that is only known as a browser shows it.
//!
//! Where nothing here can read the file itself, the browser that shows it
//! still says what its words are. A PDF is made of lines, though, and has no
//! paragraphs. One browser ends every line where the paper did, another
//! begins a new paragraph wherever it was unsure, and both have the number of
//! the page in the middle of a sentence that runs over it. On the reader,
//! where a line is a different length, that is a ragged column of halves.

use crate::pdf::layout::{halves, Hyphens};
use crate::piece::{count, is_line_end, Flow, Piece, Rect, Role};
use crate::viewer::document;

/// Letters in the longest line of something that was wrapped. A list of names
/// and addresses has no line as long, and keeps the lines it was given.
const WRAPPED: usize = 40;

/// Letters in the least that can be the first half of a sentence. A label in
/// a drawing is shorter.
const HALF: usize = 30;

/// Letters in the longest heading. Anything over it was taken for one because
/// of the size it is set in.
const TITLE: usize = 120;

/// Letters in the least that is surely part of the text, and not a label.
const PROSE: usize = 80;

/// More lines than this with fewer letters to each are single words.
const STREWN: usize = 9;

/// How many things can stand between the halves of a sentence: a drawing with
/// its labels and what is said of it, or a note at the foot of the page.
const BETWEEN: usize = 3;

/// Some of a document's words, with nothing between them but lines.
#[derive(Clone, Debug, Default)]
struct Block {
    /// How deep a heading it is, for one that is.
    level: Option<u8>,
    lines: Vec<Vec<Piece>>,
}

impl Block {
    fn said(line: &[Piece]) -> String {
        line.iter().map(plain).collect()
    }

    fn letters(&self) -> usize {
        self.lines.iter().flatten().map(Piece::letters).sum()
    }

    fn end(&self) -> Option<char> {
        self.lines.last().and_then(|line| last(line))
    }

    fn start(&self) -> Option<char> {
        let words = Self::said(self.lines.first()?);
        words.trim_start().chars().next()
    }

    /// The number of a page, alone on its line.
    fn is_number(&self) -> bool {
        let words: String = self.lines.iter().map(|line| Self::said(line)).collect();
        let words = words.trim();
        (1..=4).contains(&words.len()) && words.bytes().all(|byte| byte.is_ascii_digit())
    }

    /// Set up the side of the page, as an archive stamps what it holds.
    fn is_sideways(&self) -> bool {
        let frame = Rect::around(self.lines.iter().flatten().map(|piece| &piece.frame));
        frame.is_some_and(|frame| frame.width > 0.0 && frame.height > frame.width * 4.0)
            && self.lines.len() == 1
    }

    /// The name of a part of a part, "3.2 Attention", which is set no larger
    /// than the text and is taken for some of it.
    fn is_numbered(&self) -> bool {
        let words: String = self.lines.iter().map(|line| Self::said(line)).collect();
        let Some((number, name)) = words.trim().split_once(' ') else {
            return false;
        };
        let is_deep = number.contains('.')
            && number
                .split('.')
                .all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()));
        is_deep
            && self.lines.len() == 1
            && count(name) <= PROSE
            && name.trim_start().starts_with(char::is_uppercase)
            && !name.trim_end().ends_with(['.', ',', ':', ';'])
    }

    /// Whether the next one is the rest of a sentence that this one began.
    fn runs_on(&self, next: &Self) -> bool {
        // A sentence can go on with the number of a reference as well, which
        // a formula's own number is not, nor the next in a list of them.
        let is_list = self.start() == next.start();
        let is_long = !is_list && self.letters() >= PROSE && next.letters() >= HALF;
        let goes_on = |start: char| start.is_lowercase() || is_long && matches!(start, '[' | '(');
        self.level == next.level
            && self.letters() >= HALF
            && !self.end().is_some_and(ends)
            && next.start().is_some_and(goes_on)
    }
}

/// The same page with its lines closed up into paragraphs.
#[must_use]
pub fn flowing(page: &Piece) -> Piece {
    let mut blocks = Vec::new();
    gather(document(page), &mut blocks);
    blocks.retain(|block| !block.is_sideways());
    let words = blocks.iter().flat_map(|block| &block.lines);
    let hyphens = Hyphens::among(words.map(|line| Block::said(line)), &|_| false);
    let blocks = whole(blocks.into_iter().flat_map(parted).collect());
    Piece {
        role: Role::Page,
        flow: Flow::Alone,
        title: page.title.clone(),
        address: page.address.clone(),
        frame: page.frame,
        children: blocks
            .into_iter()
            .map(|one| closed(one, &hyphens))
            .collect(),
        ..Piece::default()
    }
}

/// Everything there is to read, in boxes that are only words.
fn gather(piece: &Piece, blocks: &mut Vec<Block>) {
    let mut loose = Block::default();
    for child in &piece.children {
        if is_words(child) {
            add(child, &mut loose.lines);
            continue;
        }
        close(&mut loose, blocks);
        if child.role == Role::Heading {
            let mut own = Block {
                level: Some(child.level),
                ..Block::default()
            };
            leaves(child, &mut own.lines);
            close(&mut own, blocks);
        } else if !child.role.is_operated() && child.role != Role::Furniture {
            gather(child, blocks);
        }
    }
    close(&mut loose, blocks);
}

fn leaves(piece: &Piece, lines: &mut Vec<Vec<Piece>>) {
    for child in &piece.children {
        if is_words(child) {
            add(child, lines);
        } else {
            leaves(child, lines);
        }
    }
}

fn is_words(piece: &Piece) -> bool {
    matches!(piece.role, Role::Text | Role::Link | Role::Marker)
}

fn close(block: &mut Block, blocks: &mut Vec<Block>) {
    let mut done = std::mem::take(block);
    done.lines.retain(|line| line.iter().any(Piece::says));
    if !done.lines.is_empty() {
        blocks.push(done);
    }
}

/// Adds some words, and begins a line after any that end one.
fn add(piece: &Piece, lines: &mut Vec<Vec<Piece>>) {
    if lines.is_empty() {
        lines.push(Vec::new());
    }
    let mut put = |piece: Piece| {
        if let Some(line) = lines.last_mut() {
            line.push(piece);
        }
    };
    if piece.role == Role::Link {
        // An address straight after a name has nothing between them here.
        let words = plain(piece);
        if words.contains('@') || words.starts_with("http") {
            put(Piece {
                value: " ".to_owned(),
                ..Piece::new(Role::Text)
            });
        }
        put(Piece {
            children: vec![Piece {
                value: words.trim_end().replace(is_line_end, " "),
                frame: piece.frame,
                ..Piece::new(Role::Text)
            }],
            ..piece.clone()
        });
        if words.ends_with(is_line_end) {
            lines.push(Vec::new());
        }
        return;
    }
    let value = piece.value.replace("\r\n", "\n");
    for (index, part) in value.split(is_line_end).enumerate() {
        if index > 0 {
            lines.push(Vec::new());
        }
        if let Some(line) = lines.last_mut().filter(|_| !part.is_empty()) {
            line.push(Piece {
                value: part.to_owned(),
                frame: piece.frame,
                ..Piece::new(Role::Text)
            });
        }
    }
}

/// Every letter in it, line ends as well.
fn plain(piece: &Piece) -> String {
    let own = std::iter::once(piece.value.clone());
    own.chain(piece.children.iter().map(plain)).collect()
}

fn last(line: &[Piece]) -> Option<char> {
    Block::said(line).trim_end().chars().next_back()
}

/// Whether a sentence can end in it.
fn ends(letter: char) -> bool {
    matches!(
        letter,
        '.' | '!' | '?' | ':' | ';' | '\u{201d}' | '"' | '\u{2026}'
    )
}

/// The paragraphs in one box: a sentence that ends well before the others do
/// is the end of one.
fn parted(block: Block) -> Vec<Block> {
    let is_heading = block.level.is_some() && block.letters() <= TITLE;
    let level = block.level.filter(|_| is_heading);
    let long = |line: &Vec<Piece>| count(Block::said(line).trim());
    let longest = block.lines.iter().map(long).max().unwrap_or(0);
    let mut out: Vec<Block> = Vec::new();
    let mut is_short = false;
    for line in block.lines {
        let is_next = is_short && longest >= WRAPPED && level.is_none();
        is_short = long(&line) * 10 < longest * 7 && last(&line).is_some_and(ends);
        match out.last_mut().filter(|_| !is_next) {
            Some(before) => before.lines.push(line),
            None => out.push(Block {
                level,
                lines: vec![line],
            }),
        }
    }
    out
}

/// Puts together what a page's end, or a browser that was unsure, took apart.
fn whole(blocks: Vec<Block>) -> Vec<Block> {
    let mut out: Vec<Block> = Vec::new();
    let mut number: Option<Block> = None;
    for block in blocks {
        if number.is_none() && block.is_number() {
            number = Some(block);
            continue;
        }
        if let Some(before) = begun(&out, &block).and_then(|at| out.get_mut(at)) {
            // The number between them was the page's.
            number = None;
            before.lines.extend(block.lines);
            continue;
        }
        out.extend(number.take());
        out.push(block);
    }
    out.extend(number);
    for block in &mut out {
        if block.is_numbered() {
            block.level = block.level.or(Some(3));
        }
        // A heading that turned out to be a sentence, now that all of it is
        // here.
        let is_sentence = block.letters() > TITLE;
        block.level = block.level.filter(|_| !is_sentence);
    }
    out
}

/// Which of the paragraphs so far has the first half of a sentence that this
/// is the rest of.
fn begun(out: &[Block], block: &Block) -> Option<usize> {
    let last = out.len().checked_sub(1)?;
    if out[last].runs_on(block) {
        return Some(last);
    }
    if block.letters() < HALF {
        return None;
    }
    (last.saturating_sub(BETWEEN)..last)
        .rev()
        .find(|at| out[*at].letters() >= PROSE && out[*at].runs_on(block))
}

/// One paragraph, its lines run together where they were wrapped.
fn closed(block: Block, hyphens: &Hyphens) -> Piece {
    let long = |line: &Vec<Piece>| count(Block::said(line).trim());
    let longest = block.lines.iter().map(long).max().unwrap_or(0);
    // The words of a drawing can each stand on a line of their own, a page of
    // them for one sentence.
    let is_strewn = block.lines.len() > STREWN && block.letters() < block.lines.len() * STREWN;
    let is_wrapped = block.level.is_some() || longest >= WRAPPED || is_strewn;
    let mut children: Vec<Piece> = Vec::new();
    for line in block.lines {
        let words = Block::said(&line);
        if let Some(piece) = children.last_mut() {
            let gap = if is_wrapped { " " } else { "\n" };
            let is_link = piece.role == Role::Link;
            let end = text(piece);
            end.truncate(end.trim_end().len());
            if is_broken(end, &words) {
                let (head, tail) = halves(end, words.trim_start());
                if !hyphens.keeps(head, tail) {
                    end.pop();
                }
            } else if end.ends_with('\u{ad}') {
                end.pop();
            } else if is_link {
                // A line under the space after a link is seen.
                children.push(Piece {
                    value: gap.to_owned(),
                    ..Piece::new(Role::Text)
                });
            } else {
                end.push_str(gap);
            }
        }
        let mut line = line;
        if let Some(first) = line.first_mut() {
            let first = text(first);
            *first = first.trim_start().to_owned();
        }
        children.extend(line);
    }
    let frame = Rect::around(children.iter().map(|child| &child.frame));
    Piece {
        role: if block.level.is_some() {
            Role::Heading
        } else {
            Role::Group
        },
        level: block.level.unwrap_or(0),
        flow: Flow::Alone,
        frame: frame.unwrap_or_default(),
        children,
        ..Piece::default()
    }
}

/// The letters of a run, or of the run in a link.
fn text(piece: &mut Piece) -> &mut String {
    if piece.children.is_empty() {
        &mut piece.value
    } else {
        &mut piece.children[0].value
    }
}

fn is_broken(end: &str, next: &str) -> bool {
    end.ends_with('-')
        && end.chars().nth_back(1).is_some_and(char::is_alphabetic)
        && next.trim_start().starts_with(char::is_lowercase)
}
