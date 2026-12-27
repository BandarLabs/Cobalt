//! Puts a document's sheets back together as something that flows.
//!
//! A PDF is where every line went and nothing about why. The why comes back
//! from how pages are set: a line that stops short ends a paragraph, a line
//! in larger type opens a section, words in the same place on every page
//! belong to the page and not to the text.

use crate::piece::Rect;
use std::collections::{HashMap, HashSet};

/// Words set in one way, one after another on a line.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Run {
    pub text: String,
    pub is_bold: bool,
    pub is_italic: bool,
    pub is_maths: bool,
    /// Raised above the line, below it, or neither.
    pub raised: i8,
    /// Where on the web it goes when it is pressed.
    pub link: String,
}

/// A line of a page as it was set, from the page's top left.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Line {
    pub runs: Vec<Run>,
    pub size: f64,
    pub frame: Rect,
    /// Has formulas in it stacked in a way a line of text cannot be, such as
    /// a fraction or a sum with its limits.
    pub is_stacked: bool,
    /// Where its letters stand, when that is not where they usually do.
    pub standing: Option<f64>,
}

impl Line {
    fn base(&self) -> f64 {
        self.standing
            .unwrap_or_else(|| self.frame.bottom() - self.size * 0.22)
    }

    pub(super) fn text(&self) -> String {
        text(&self.runs)
    }

    fn count(&self) -> usize {
        self.runs.iter().map(|run| run.text.chars().count()).sum()
    }

    fn is_bold(&self) -> bool {
        let has_letters = |run: &Run| run.text.chars().any(char::is_alphabetic);
        self.runs.iter().all(|run| run.is_bold || !has_letters(run))
            && self.runs.iter().any(|run| run.is_bold)
    }

    /// How much of the line is formula.
    fn maths(&self) -> f64 {
        let count = |run: &Run| {
            run.text
                .chars()
                .filter(|letter| !letter.is_whitespace())
                .count()
        };
        let all: usize = self.runs.iter().map(count).sum();
        let set = self
            .runs
            .iter()
            .filter(|run| run.is_maths || run.raised != 0);
        share(set.map(count).sum(), all)
    }

    fn last(&self) -> Option<char> {
        self.runs.last().and_then(|run| run.text.chars().last())
    }
}

#[allow(clippy::cast_precision_loss)]
fn share(part: usize, whole: usize) -> f64 {
    if whole == 0 {
        0.0
    } else {
        part as f64 / whole as f64
    }
}

pub(crate) fn text(runs: &[Run]) -> String {
    runs.iter().map(|run| run.text.as_str()).collect()
}

/// A page's lines, and the boxes something other than words is drawn in.
#[derive(Clone, Debug, Default)]
pub struct Sheet {
    pub lines: Vec<Line>,
    pub pictures: Vec<Rect>,
    pub strokes: Vec<Rect>,
    pub width: f64,
    pub height: f64,
    /// The whole page is one photograph, and the first of its pictures is
    /// where on it there is anything, when that is known.
    pub is_scanned: bool,
}

/// A line of a paragraph that is kept in the type it was set in.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SetLine {
    pub frame: Rect,
    /// Where its letters stand.
    pub base: f64,
    /// Ends in the middle of a word.
    pub is_broken: bool,
}

/// A part of a document that is read as one thing.
#[derive(Clone, Debug, PartialEq)]
pub enum Block {
    Heading(usize, Vec<Run>),
    Paragraph(Vec<Run>),
    Item(Vec<Run>),
    /// Something shown as it was drawn: a figure, a table, a formula.
    Picture {
        page: usize,
        area: Rect,
        is_formula: bool,
    },
    /// A paragraph kept in the type it was set in, line by line, to be
    /// wrapped again at the reader's size.
    Typeset {
        page: usize,
        lines: Vec<SetLine>,
    },
    Caption(Vec<Run>),
    /// A note from the foot of a page.
    Note(Vec<Run>),
}

/// Whether two boxes have ground in common.
fn meet(one: &Rect, other: &Rect) -> bool {
    one.shared(other).is_some()
}

fn wider(area: &Rect, by: f64) -> Rect {
    Rect::new(
        area.x - by,
        area.y - by,
        area.width + by * 2.0,
        area.height + by * 2.0,
    )
}

#[must_use]
pub fn blocks(sheets: &[Sheet], knows: &dyn Fn(&str) -> bool) -> Vec<Block> {
    let body = body_size(sheets);
    let furniture = repeated(sheets);
    let hyphens = Hyphens::new(sheets, knows);
    let mut out = Vec::new();
    let mut notes = Vec::new();
    for (number, sheet) in sheets.iter().enumerate() {
        let mut page = Page {
            sheet,
            number,
            body,
            furniture: &furniture,
            hyphens: &hyphens,
            blocks: Vec::new(),
            notes: Vec::new(),
            columns: Vec::new(),
        };
        page.read();
        let Page {
            blocks,
            notes: more,
            ..
        } = page;
        join(&mut out, blocks, &hyphens);
        notes.extend(more);
    }
    if !notes.is_empty() {
        let title = Run {
            text: "Notes".to_owned(),
            ..Run::default()
        };
        out.push(Block::Heading(2, vec![title]));
        out.append(&mut notes);
    }
    out
}

/// Adds a page's blocks, closing up a sentence the page break cut, past any
/// figure set at the top of the page.
fn join(out: &mut Vec<Block>, mut more: Vec<Block>, hyphens: &Hyphens) {
    let is_float = |block: &Block| {
        matches!(
            block,
            Block::Picture {
                is_formula: false,
                ..
            } | Block::Caption(_)
        )
    };
    let next = more.iter().position(|block| !is_float(block));
    let last = out.iter().rposition(|block| !is_float(block));
    if let (Some(next), Some(last)) = (next, last) {
        if let (Block::Paragraph(before), Block::Paragraph(after)) = (&out[last], &more[next]) {
            if runs_on(before, after) {
                out[last] = Block::Paragraph(joined(before.clone(), after.clone(), hyphens));
                more.remove(next);
            }
        }
    }
    out.append(&mut more);
}

fn runs_on(before: &[Run], next: &[Run]) -> bool {
    let end = text(before).trim().chars().last();
    let start = text(next).trim().chars().next();
    match (end, start) {
        (Some(end), Some(start)) => {
            start.is_lowercase() || !matches!(end, '.' | '!' | '?' | ':' | '\u{201d}' | '"')
        }
        _ => false,
    }
}

/// Whether a word broken at the end of a line keeps its hyphen when it is
/// mended.
///
/// The setting breaks "encoding" and "self-attention" with the same mark.
/// The rest of the document usually has the word somewhere in the middle of a
/// line, one way or the other, and where it does not a dictionary knows
/// whether the two halves make a word.
pub struct Hyphens<'a> {
    words: HashSet<String>,
    knows: &'a dyn Fn(&str) -> bool,
}

impl<'a> Hyphens<'a> {
    pub(crate) fn new(sheets: &[Sheet], knows: &'a dyn Fn(&str) -> bool) -> Self {
        let lines = sheets.iter().flat_map(|sheet| &sheet.lines);
        Self::among(lines.map(Line::text), knows)
    }

    /// The same, from the words of a document whose pages are not here.
    pub(crate) fn among(
        lines: impl IntoIterator<Item = String>,
        knows: &'a dyn Fn(&str) -> bool,
    ) -> Self {
        let mut words = HashSet::new();
        for line in lines {
            let text = line.to_lowercase();
            let own = text
                .split(|letter: char| !letter.is_alphabetic() && letter != '-')
                .filter(|word| !word.is_empty() && !word.ends_with('-'));
            words.extend(own.map(str::to_owned));
        }
        Self { words, knows }
    }

    pub(crate) fn keeps(&self, head: &str, tail: &str) -> bool {
        let (head, tail) = (head.to_lowercase(), tail.to_lowercase());
        let whole = format!("{head}{tail}");
        // A trade's own words are in what is written about it and in no
        // dictionary.
        let is_word = |word: &str| (self.knows)(word) || self.words.contains(word);
        head.contains('-')
            || !self.words.contains(&whole)
                && (self.words.contains(&format!("{head}-{tail}"))
                    || is_word(&head) && is_word(&tail) && !(self.knows)(&whole))
    }
}

/// The part of a word at the end of some text, without the mark it ends in,
/// and the part at the start of what follows.
pub(crate) fn halves<'t>(end: &'t str, start: &'t str) -> (&'t str, &'t str) {
    let mut letters = end.char_indices();
    letters.next_back();
    let head = letters.as_str();
    let head = head
        .rsplit(|letter: char| !letter.is_alphabetic() && letter != '-')
        .next()
        .unwrap_or_default();
    let tail = start
        .split(|letter: char| !letter.is_alphabetic())
        .next()
        .unwrap_or_default();
    (head, tail)
}

/// Two lines of one paragraph, with a word broken between them mended.
fn joined(mut before: Vec<Run>, mut next: Vec<Run>, hyphens: &Hyphens) -> Vec<Run> {
    if let (Some(last), Some(first)) = (before.last_mut(), next.first_mut()) {
        last.text.truncate(last.text.trim_end().len());
        first.text = first.text.trim_start().to_owned();
        let is_broken = last.text.ends_with('-')
            && first.text.starts_with(char::is_lowercase)
            && last
                .text
                .chars()
                .nth_back(1)
                .is_some_and(char::is_alphabetic);
        if last.text.ends_with('\u{ad}') {
            last.text.pop();
        } else if is_broken {
            let (head, tail) = halves(&last.text, &first.text);
            if !hyphens.keeps(head, tail) {
                last.text.pop();
            }
        } else if !last.text.is_empty() {
            last.text.push(' ');
        }
    }
    before.append(&mut next);
    before
}

/// The size most of a document is set in.
#[allow(clippy::cast_possible_truncation)]
pub(super) fn body_size(sheets: &[Sheet]) -> f64 {
    let mut letters: HashMap<i32, usize> = HashMap::new();
    for line in sheets.iter().flat_map(|sheet| &sheet.lines) {
        *letters.entry((line.size * 2.0).round() as i32).or_default() += line.count();
    }
    let most = letters
        .into_iter()
        .max_by_key(|(size, count)| (*count, *size));
    f64::from(most.map_or(20, |(size, _)| size)) / 2.0
}

/// Lines at the head and foot of pages that say the same on page after page
/// once their numbers are taken out.
fn repeated(sheets: &[Sheet]) -> HashSet<String> {
    let mut seen: HashMap<String, usize> = HashMap::new();
    for sheet in sheets {
        let lines = sheet
            .lines
            .iter()
            .filter(|line| is_edge(line, sheet.height));
        for name in lines.map(plain).collect::<HashSet<_>>() {
            *seen.entry(name).or_default() += 1;
        }
    }
    let enough = if sheets.len() > 5 { 3 } else { 2 };
    seen.into_iter()
        .filter(|(_, count)| *count >= enough)
        .map(|(name, _)| name)
        .collect()
}

fn is_edge(line: &Line, height: f64) -> bool {
    line.frame.bottom() < height * 0.1 || line.frame.y > height * 0.91
}

fn plain(line: &Line) -> String {
    let words: String = line
        .text()
        .chars()
        .filter(|letter| !letter.is_numeric())
        .collect();
    words.trim().to_lowercase()
}

// MARK: One page

/// The left and the right of a column.
type Column = (f64, f64);

struct Page<'a> {
    sheet: &'a Sheet,
    number: usize,
    body: f64,
    furniture: &'a HashSet<String>,
    hyphens: &'a Hyphens<'a>,
    blocks: Vec<Block>,
    notes: Vec<Block>,
    /// The columns the page is set in.
    columns: Vec<Column>,
}

/// What has been read of a page and is not yet a block of it.
#[derive(Default)]
struct Open {
    paragraph: Vec<Line>,
    formula: Option<Rect>,
    /// Plates set between two halves of a sentence, waiting for its end.
    waiting: Vec<Block>,
    /// Which plates have been given a place.
    shown: HashSet<usize>,
}

impl Page<'_> {
    fn read(&mut self) {
        if self.sheet.is_scanned {
            let whole = Rect::new(0.0, 0.0, self.sheet.width, self.sheet.height);
            let own = self.sheet.pictures.first();
            self.blocks.push(self.plate(own.copied().unwrap_or(whole)));
            return;
        }
        let kept = numbered(self.sheet.lines.clone())
            .into_iter()
            .filter(|line| self.is_text_of_page(line));
        let mut lines = self.rows(kept.collect());
        self.columns = columns(&lines, self.body);
        let mut plates = self.pictures(&lines);
        plates.extend(self.tables(&lines));
        let plates = self.labelled(self.captioned(plates, &lines), &lines);
        lines.retain(|line| {
            let (x, y) = (line.frame.centre(), line.frame.middle());
            !plates.iter().any(|plate| plate.holds(x, y))
        });
        let (foot, lines): (Vec<Line>, Vec<Line>) =
            lines.into_iter().partition(|line| self.is_note(line));
        let mut open = Open::default();
        for line in lines {
            self.add(line, &mut open, &plates);
        }
        self.close(&mut open);
        self.close_formula(&mut open);
        self.blocks.append(&mut open.waiting);
        for (index, plate) in plates.iter().enumerate() {
            if !open.shown.contains(&index) {
                self.blocks.push(self.plate(*plate));
            }
        }
        self.read_notes(foot);
    }

    /// Whether a line is the text's and not the page's own.
    fn is_text_of_page(&self, line: &Line) -> bool {
        // Words set up the side of the page are a stamp on it.
        let is_stamp = line.frame.height > line.frame.width * 2.0 && line.count() > 3;
        if is_stamp || self.is_page_number(line) {
            return false;
        }
        let words = plain(line);
        !is_edge(line, self.sheet.height) || !words.is_empty() && !self.furniture.contains(&words)
    }

    fn plate(&self, area: Rect) -> Block {
        Block::Picture {
            page: self.number,
            area,
            is_formula: false,
        }
    }

    /// Puts a line where it belongs: at the end of the one before it, in the
    /// paragraph or the formula that is being read, or in a new one.
    fn add(&mut self, line: Line, open: &mut Open, plates: &[Rect]) {
        let column = self.column_of(&line);
        // A piece standing on the line already being read belongs to it,
        // however far along: a formula's middle, or the words after one.
        let beside = open.paragraph.last().is_some_and(|last| {
            open.formula.is_none()
                && (line.base() - last.base()).abs() < self.body * 0.45
                && self.column_of(last) == column
                && line.frame.x > last.frame.x
        });
        if beside {
            if let Some(last) = open.paragraph.last_mut() {
                last.standing = Some(last.base());
                last.is_stacked |= line.maths() > 0.2 || last.maths() > 0.2;
                last.size = last.size.max(line.size);
                last.frame = last.frame.with(&line.frame);
                last.runs.push(Run {
                    text: " ".to_owned(),
                    ..Run::default()
                });
                last.runs.extend(line.runs);
            }
            return;
        }
        let mut order: Vec<(usize, &Rect)> = plates.iter().enumerate().collect();
        order.sort_by(|(_, one), (_, other)| one.y.total_cmp(&other.y));
        for (index, plate) in order {
            let is_above = plate.middle() < line.frame.y;
            let is_in = plate.right() > column.0 && plate.x < column.1;
            if is_above && is_in && open.shown.insert(index) {
                open.waiting.push(self.plate(*plate));
            }
        }
        // The last words of a paragraph start at the margin, and may be a
        // formula and nothing else.
        let ends = open.paragraph.last().is_some_and(|last| {
            line.frame.x - column.0 < self.body * 0.5
                && line.base() - last.base() < self.body * 1.8
                && last.frame.right() > column.1 - self.body * 3.0
        });
        let touches = open
            .formula
            .is_some_and(|area| self.touches(&area, &line, column));
        if !ends && self.is_formula(&line, column) || touches {
            self.close(open);
            let area = open.formula.map(|area| area.with(&line.frame));
            open.formula = Some(area.unwrap_or(line.frame));
            return;
        }
        self.close_formula(open);
        if self.starts(&line, &open.paragraph, column) {
            self.close(open);
        }
        if open.paragraph.is_empty() {
            self.blocks.append(&mut open.waiting);
        }
        open.paragraph.push(line);
    }

    fn close(&mut self, open: &mut Open) {
        let lines = std::mem::take(&mut open.paragraph);
        let Some(first) = lines.first() else {
            return;
        };
        let runs = self.joined_lines(&lines);
        let made = self.block(first, &lines, runs);
        let is_kept = lines.iter().any(|line| line.is_stacked) || strays(&lines);
        self.blocks
            .push(if matches!(made, Block::Paragraph(_)) && is_kept {
                Block::Typeset {
                    page: self.number,
                    lines: self.set(&lines),
                }
            } else {
                made
            });
    }

    fn joined_lines(&self, lines: &[Line]) -> Vec<Run> {
        let mut lines = lines.iter().map(|line| line.runs.clone());
        let first = lines.next().unwrap_or_default();
        lines.fold(first, |all, next| joined(all, next, self.hyphens))
    }

    fn close_formula(&mut self, open: &mut Open) {
        if let Some(area) = open.formula.take() {
            self.blocks.push(Block::Picture {
                page: self.number,
                area,
                is_formula: true,
            });
        }
    }

    /// A number alone at the head or foot of the page is the page's.
    fn is_page_number(&self, line: &Line) -> bool {
        let words = line.text();
        let words = words.trim();
        let is_number = words.chars().count() <= 4 && words.chars().all(char::is_numeric);
        let lines = &self.sheet.lines;
        is_number
            && (!lines
                .iter()
                .any(|other| other.frame.y > line.frame.bottom() + 2.0)
                || !lines
                    .iter()
                    .any(|other| other.frame.bottom() < line.frame.y - 2.0))
    }

    fn set(&self, lines: &[Line]) -> Vec<SetLine> {
        let next = lines.iter().skip(1).map(Some).chain([None]);
        lines
            .iter()
            .zip(next)
            .map(|(line, next)| {
                let (end, start) = (line.text(), next.map(Line::text).unwrap_or_default());
                let (head, tail) = halves(&end, &start);
                SetLine {
                    frame: line.frame,
                    base: line.base(),
                    is_broken: end.ends_with('-')
                        && start.starts_with(char::is_lowercase)
                        && !self.hyphens.keeps(head, tail),
                }
            })
            .collect()
    }

    fn read_notes(&mut self, lines: Vec<Line>) {
        let mut note: Vec<Line> = Vec::new();
        for line in lines {
            let is_marked = line.runs.first().is_some_and(|run| {
                run.raised > 0 || run.text.starts_with(['∗', '*', '†', '‡', '§', '¶'])
            });
            if is_marked && !note.is_empty() {
                self.notes.push(Block::Note(self.joined_lines(&note)));
                note.clear();
            }
            note.push(line);
        }
        if !note.is_empty() {
            self.notes.push(Block::Note(self.joined_lines(&note)));
        }
    }

    /// Small type at the foot of a column, under all of its text.
    fn is_note(&self, line: &Line) -> bool {
        if line.size >= self.body * 0.93 || line.frame.y <= self.sheet.height * 0.55 {
            return false;
        }
        let column = self.column_of(line);
        let is_over = |other: &Line| {
            other.size > self.body * 0.95
                && other.frame.y > line.frame.bottom()
                && other.frame.centre() > column.0
                && other.frame.centre() < column.1
                && other.count() > 12
        };
        !self.sheet.lines.iter().any(is_over) && !is_caption(line) && !self.is_near_caption(line)
    }

    fn is_near_caption(&self, line: &Line) -> bool {
        self.sheet.lines.iter().any(|other| {
            is_caption(other)
                && other.frame.y <= line.frame.y
                && line.frame.y - other.frame.bottom() < self.body * 6.0
                && (other.frame.x - line.frame.x).abs() < self.body * 2.0
        })
    }

    // MARK: Lines

    /// Puts back together lines that were read in pieces, as happens at every
    /// root and fraction.
    fn rows(&self, lines: Vec<Line>) -> Vec<Line> {
        let mut out: Vec<Line> = Vec::new();
        for line in lines {
            let Some(last) = out.last_mut() else {
                out.push(line);
                continue;
            };
            let shared =
                last.frame.bottom().min(line.frame.bottom()) - last.frame.y.max(line.frame.y);
            let gap = line.frame.x - last.frame.right();
            // The bottom of a fraction starts under its top, and the limits of
            // a sum under the sum.
            let is_under = gap > -self.body * 1.8
                && line.frame.x > last.frame.x
                && last.count().min(line.count()) > 0
                && last.maths() + line.maths() > 0.0;
            let is_one = shared > last.frame.height.min(line.frame.height) * 0.35
                && (gap > -self.body * 0.4 || is_under)
                && gap < self.body * 1.3;
            if is_one {
                self.put_beside(last, line, gap);
            } else {
                out.push(line);
            }
        }
        out
    }

    fn put_beside(&self, last: &mut Line, line: Line, gap: f64) {
        let mut more = line.runs;
        let ends_in_space = last.last().is_some_and(char::is_whitespace);
        if let Some(end) = last.runs.last_mut() {
            if gap < 0.0 && end.raised > 0 && end.text.chars().count() < 4 {
                end.raised = 0;
                end.text.push('/');
                if let Some(first) = more.first_mut() {
                    first.raised = 0;
                }
            } else if !ends_in_space && gap > self.body * 0.12 {
                end.text.push(' ');
            }
        }
        let is_small = line.size < last.size * 0.85;
        if is_small {
            let up = last.frame.middle() - line.frame.middle();
            for run in more.iter_mut().filter(|run| run.raised == 0) {
                run.raised = i8::from(up > self.body * 0.1) - i8::from(up < -self.body * 0.1);
            }
        }
        let standing = if last.size >= line.size * 0.95 {
            last.base()
        } else {
            line.standing
                .unwrap_or_else(|| line.frame.bottom() - line.size * 0.22)
        };
        last.runs.append(&mut more);
        last.is_stacked |= line.is_stacked || gap < -self.body * 0.1 || is_small;
        last.size = last.size.max(line.size);
        last.frame = last.frame.with(&line.frame);
        last.standing = Some(standing);
    }

    fn column_of(&self, line: &Line) -> Column {
        let middle = line.frame.centre();
        self.columns
            .iter()
            .filter(|(left, right)| (*left..=*right).contains(&middle))
            .min_by(|one, other| (one.1 - one.0).total_cmp(&(other.1 - other.0)))
            .copied()
            .unwrap_or((line.frame.x, line.frame.right().max(line.frame.x + 1.0)))
    }

    /// Whether a line begins something new after the ones that are being read.
    fn starts(&self, line: &Line, paragraph: &[Line], column: Column) -> bool {
        let (Some(first), Some(last)) = (paragraph.first(), paragraph.last()) else {
            return false;
        };
        let body = self.body;
        if (line.size - last.size).abs() > body * 0.12 {
            return true;
        }
        let before = self.column_of(last);
        // A name in bold that opens a paragraph may take more than a line.
        let runs_in = line.runs.first().is_some_and(|run| run.is_bold)
            && last.frame.right() > before.1 - body * 5.0;
        let is_all_bold = paragraph.iter().all(Line::is_bold);
        if line.is_bold() != last.is_bold() && (line.is_bold() || is_all_bold && !runs_in) {
            return true;
        }
        if is_caption(line) || opens_item(line) || opens_reference(line) {
            return true;
        }
        let step = line.frame.middle() - last.frame.middle();
        if before != column || step < 0.0 {
            return !runs_on(&last.runs, &line.runs);
        }
        if step > line.frame.height.max(line.size) * 1.75 {
            return true;
        }
        let indent = line.frame.x - last.frame.x;
        // Hanging: the first line stands out and the rest are set in.
        let is_hanging = paragraph.len() > 1
            && indent < -body * 0.6
            && (line.frame.x - first.frame.x).abs() < body * 0.4
            && paragraph[1].frame.x - first.frame.x > body * 0.6;
        let is_set_in = indent > body * 0.8
            && line.frame.x - column.0 < body * 4.0
            && !opens_item(first)
            && !opens_reference(first);
        // Names and addresses under a title, each a line of its own.
        let width = column.1 - column.0;
        let is_centred = line.frame.x.min(last.frame.x) - column.0 > body * 2.0
            && line.frame.width.max(last.frame.width) < width * 0.6;
        if is_hanging || is_set_in {
            return true;
        }
        // A caption's sentences may be set each on a line of its own, and are
        // all of it.
        if is_caption(first) {
            return false;
        }
        if is_centred {
            return true;
        }
        let is_short = last.frame.right() < column.1 - body * 2.5;
        let end = last.text().trim().chars().last().unwrap_or(' ');
        let start = line.text().trim().chars().next().unwrap_or(' ');
        // Setting that would not break a name leaves a line a little short.
        let is_shorter = last.frame.width < width * 0.75;
        is_short && (matches!(end, '.' | '!' | '?' | ':') || is_shorter && start.is_uppercase())
    }

    fn block(&self, first: &Line, lines: &[Line], runs: Vec<Run>) -> Block {
        if is_caption(first) {
            return Block::Caption(runs);
        }
        if opens_item(first) {
            return Block::Item(without_bullet(runs));
        }
        let text = text(&runs);
        let text = text.trim();
        let count = text.chars().count();
        let letters: Vec<char> = text
            .chars()
            .filter(|letter| letter.is_alphabetic())
            .collect();
        if count > 180 || letters.len() < 3 || lines.len() > 4 {
            return Block::Paragraph(runs);
        }
        if first.size > self.body * 1.45 {
            return Block::Heading(1, runs);
        }
        let depth = heading_depth(text);
        let level = depth.unwrap_or(2).min(4);
        let is_loud = letters.iter().all(|letter| letter.is_uppercase())
            && depth.is_some()
            && letters.len() >= 4
            && lines.len() <= 2;
        if first.size > self.body * 1.1 || is_loud {
            return Block::Heading(level, runs);
        }
        if first.is_bold() && lines.len() <= 2 && count <= 120 && !text.ends_with('.') {
            return Block::Heading(depth.map_or(3, |_| level), runs);
        }
        Block::Paragraph(runs)
    }

    // MARK: Formulas

    fn is_formula(&self, line: &Line, column: Column) -> bool {
        const SIGNS: &str = "=≤≥≈∈→←∑∏∫≜∝";
        let maths = line.maths();
        if (line.size - self.body).abs() >= self.body * 0.35 && maths <= 0.5 {
            return false;
        }
        let is_set_in = line.frame.x - column.0 > self.body * 1.2
            || line.frame.width < (column.1 - column.0) * 0.25;
        if !is_set_in || opens_item(line) || opens_reference(line) {
            return false;
        }
        let words = long_words(line);
        let text = line.text();
        let all = text.split_whitespace();
        let short = all.filter(|word| word.len() > 1 && word.chars().all(char::is_alphabetic));
        maths > 0.3 && words < 6
            || maths > 0.55 && words < 3
            || maths > 0.08
                && words < 4
                && short.count() < 5
                && text.chars().any(|letter| SIGNS.contains(letter))
    }

    /// The rest of a formula: its number, or the bottom of a fraction.
    fn touches(&self, area: &Rect, line: &Line, column: Column) -> bool {
        if long_words(line) >= 4 {
            return false;
        }
        let beside = area.bottom().min(line.frame.bottom()) - area.y.max(line.frame.y);
        beside > area.height.min(line.frame.height) * 0.3
            || line.frame.y - area.bottom() < self.body * 0.5
                && line.frame.y > area.y
                && line.maths() > 0.3
                && line.frame.x - column.0 > self.body
    }

    // MARK: Pictures

    fn pictures(&self, lines: &[Line]) -> Vec<Rect> {
        let whole = self.sheet.width * self.sheet.height;
        let drawn = self.sheet.strokes.iter().filter(|stroke| {
            stroke.height > 1.5 && stroke.width > 1.5 && stroke.area() < whole * 0.7
        });
        let drawn: Vec<Rect> = drawn.copied().collect();
        let pictures = self.sheet.pictures.iter().copied();
        let mut boxes: Vec<Rect> = pictures.filter(|area| area.area() < whole * 0.9).collect();
        if drawn.len() > 3 {
            boxes.extend(drawn);
        }
        let mut areas = merged(boxes, 7.0);
        // A tinted box round a paragraph is a paragraph.
        areas
            .retain(|area| area.width >= 24.0 && area.height >= 24.0 && !self.is_text(area, lines));
        // Labels stand round the edge of what they label.
        for area in &mut areas {
            for _ in 0..2 {
                let reach = wider(area, 6.0);
                for line in lines {
                    let is_label = line.size < self.body * 0.95 || line.count() < 24;
                    if is_label
                        && meet(&line.frame, &reach)
                        && !is_caption(line)
                        && line.frame.width < area.width
                    {
                        *area = area.with(&line.frame);
                    }
                }
            }
        }
        merged(areas, 2.0)
    }

    /// Whether what is in an area is mostly there to be read as text: lines of
    /// the document's own size, long enough to be parts of sentences.
    fn is_text(&self, area: &Rect, lines: &[Line]) -> bool {
        let inside = lines
            .iter()
            .filter(|line| area.holds(line.frame.centre(), line.frame.middle()));
        let (mut letters, mut running, mut count) = (0, 0, 0);
        for line in inside {
            letters += line.count();
            let is_running = (line.size - self.body).abs() < self.body * 0.12
                && line.count() > 26
                && line
                    .text()
                    .split(' ')
                    .filter(|word| !word.is_empty())
                    .count()
                    > 4;
            if is_running {
                running += line.count();
                count += 1;
            }
        }
        count >= 3 && running * 2 > letters
    }

    /// A table is the ground between its rules.
    fn tables(&self, lines: &[Line]) -> Vec<Rect> {
        let strokes = self.sheet.strokes.iter();
        let mut rules: Vec<Rect> = strokes
            .filter(|stroke| stroke.height <= 1.5 && stroke.width > 50.0)
            .copied()
            .collect();
        rules.sort_by(|one, other| one.y.total_cmp(&other.y));
        let mut groups: Vec<Vec<Rect>> = Vec::new();
        for rule in rules {
            let own = groups.iter_mut().rev().find(|group| {
                let (first, last) = (group[0], group[group.len() - 1]);
                (last.x - rule.x).abs() < 12.0 && (last.right() - rule.right()).abs() < 12.0
                    || rule.x >= first.x - 3.0
                        && rule.right() <= first.right() + 3.0
                        && rule.y - last.y < self.body * 8.0
            });
            match own {
                Some(group) => group.push(rule),
                None => groups.push(vec![rule]),
            }
        }
        groups
            .into_iter()
            .filter(|group| group.len() >= 3)
            .filter_map(|group| {
                let area = group.into_iter().reduce(|one, other| one.with(&other))?;
                let reach = Rect::new(area.x - 4.0, area.y, area.width + 8.0, area.height);
                let is_in = |line: &&Line| reach.holds(line.frame.centre(), line.frame.middle());
                let inside: Vec<&Line> = lines.iter().filter(is_in).collect();
                let is_table = area.height > self.body * 2.0
                    && inside.len() >= 2
                    && !self.is_text(&area, lines);
                let whole = inside
                    .iter()
                    .fold(area, |area, line| area.with(&line.frame));
                is_table.then(|| wider(&whole, 2.0))
            })
            .collect()
    }

    /// Joins the panels of one figure, which are drawn apart and share a
    /// caption.
    fn captioned(&self, plates: Vec<Rect>, lines: &[Line]) -> Vec<Rect> {
        let mut plates = merged(plates, 1.0);
        // Boxes in a row with no words between them are one drawing.
        for index in (0..plates.len()).rev() {
            let one = plates[index];
            let other = plates[..index].iter().position(|two| {
                let shared = one.bottom().min(two.bottom()) - one.y.max(two.y);
                let gap = one.x.max(two.x) - one.right().min(two.right());
                shared > one.height.max(two.height) * 0.7
                    && gap < self.body * 6.0
                    && self.is_one_column(&one, two, 0.0)
            });
            if let Some(other) = other {
                plates[other] = plates[other].with(&one);
                plates.remove(index);
            }
        }
        for caption in lines.iter().filter(|line| is_caption(line)) {
            let is_over = |plate: &Rect| plate.bottom() <= caption.frame.y + 4.0;
            let lowest = plates
                .iter()
                .filter(|plate| {
                    is_over(plate) && caption.frame.y - plate.bottom() < self.body * 4.0
                })
                .max_by(|one, other| one.bottom().total_cmp(&other.bottom()))
                .copied();
            let Some(lowest) = lowest else { continue };
            let (row, rest): (Vec<Rect>, Vec<Rect>) = plates.iter().partition(|plate| {
                is_over(plate)
                    && plate.bottom().min(lowest.bottom()) - plate.y.max(lowest.y) > 0.0
                    && self.is_one_column(plate, &lowest, caption.frame.width)
            });
            if row.len() > 1 {
                plates = rest;
                plates.extend(row.into_iter().reduce(|one, other| one.with(&other)));
            }
        }
        plates
    }

    /// Takes in the names of the panels, set over or under them in from the
    /// edge.
    fn labelled(&self, plates: Vec<Rect>, lines: &[Line]) -> Vec<Rect> {
        let body = self.body;
        let take = |mut plate: Rect| {
            // Twice, as a name under a box may be set on two lines.
            for line in lines.iter().chain(lines) {
                let over = plate.y - line.frame.bottom();
                let under = line.frame.y - plate.bottom();
                let column = self.column_of(line);
                let is_near = over > -2.0 && over < body * 2.8
                    || under > -2.0 && under < body * 2.8 && line.count() < 40;
                // One that is partly in it would be cut off at its edge.
                if (is_near || meet(&line.frame, &plate))
                    && !is_caption(line)
                    && line.maths() < 0.3
                    && line.frame.x > column.0 + body * 1.5
                    && line.frame.right() < column.1 - body * 1.5
                    && line.frame.x > plate.x - body * 3.0
                    && line.frame.right() < plate.right() + body * 3.0
                {
                    plate = plate.with(&line.frame);
                }
            }
            plate
        };
        plates.into_iter().map(take).collect()
    }

    /// Whether two plates may be one figure: both in one column, or under one
    /// caption that is wider than any.
    fn is_one_column(&self, one: &Rect, other: &Rect, caption: f64) -> bool {
        let widest = self.columns.iter().map(|(left, right)| right - left);
        let at = |plate: &Rect| {
            let middle = plate.centre();
            let mut columns = self.columns.iter();
            columns.position(|(left, right)| (*left..=*right).contains(&middle))
        };
        self.columns.len() <= 1
            || caption > widest.fold(0.0, f64::max) * 1.1
            || at(one) == at(other)
    }
}

/// Whether pieces of a formula were left lying between the lines.
fn strays(lines: &[Line]) -> bool {
    lines.len() > 1
        && lines
            .iter()
            .any(|line| line.count() <= 6 && line.maths() > 0.4)
}

fn long_words(line: &Line) -> usize {
    line.text()
        .split_whitespace()
        .filter(|word| word.chars().count() > 3 && word.chars().all(char::is_alphabetic))
        .count()
}

/// Puts the numbers of a list back in front of their items. Some programs
/// write all the numbers first and the items after.
fn numbered(mut lines: Vec<Line>) -> Vec<Line> {
    for index in (0..lines.len()).rev() {
        if !is_mark(&lines[index].text()) {
            continue;
        }
        let mark = &lines[index];
        let item = lines.iter().enumerate().position(|(at, line)| {
            at != index
                && (line.base() - mark.base()).abs() < mark.size * 0.3
                && line.frame.x > mark.frame.x
                && line.frame.x - mark.frame.right() < mark.size * 4.0
        });
        let Some(item) = item else { continue };
        let mut mark = lines[index].clone();
        if !mark.last().is_some_and(char::is_whitespace) {
            if let Some(run) = mark.runs.last_mut() {
                run.text.push(' ');
            }
        }
        let line = &mut lines[item];
        mark.runs.append(&mut line.runs);
        line.runs = mark.runs;
        line.frame = line.frame.with(&mark.frame);
        lines.remove(index);
    }
    lines
}

/// Finds the columns from the left edges most of the text starts at.
fn columns(lines: &[Line], body: f64) -> Vec<Column> {
    let mut found: Vec<(f64, f64, usize)> = Vec::new();
    let is_wide = |line: &&Line| line.count() > 24 && (line.size - body).abs() < body * 0.12;
    for line in lines.iter().filter(is_wide) {
        let (left, right) = (line.frame.x, line.frame.right());
        let own = found
            .iter_mut()
            .find(|one| (one.0 - left).abs() < body * 2.2);
        if let Some(own) = own {
            *own = (own.0.min(left), own.1.max(right), own.2 + line.count());
        } else {
            found.push((left, right, line.count()));
        }
    }
    // An edge inside a column that has far more is an indent of it.
    let is_indent = |one: &(f64, f64, usize)| {
        let mut others = found.iter();
        others.any(|other| other.2 > one.2 * 2 && other.0 < one.0 && other.1 > one.0 + body * 2.0)
    };
    found
        .iter()
        .filter(|one| !is_indent(one))
        .map(|(left, right, _)| (*left, right.max(left + 1.0)))
        .collect()
}

fn without_bullet(mut runs: Vec<Run>) -> Vec<Run> {
    const MARKS: &[char] = &['•', '◦', '▪', '‣', '·', '–', '∙', ' ', '\t'];
    while let Some(first) = runs.first_mut() {
        first.text = first.text.trim_start_matches(MARKS).to_owned();
        if !first.text.is_empty() {
            break;
        }
        runs.remove(0);
    }
    runs
}

fn merged(boxes: Vec<Rect>, gap: f64) -> Vec<Rect> {
    let mut out: Vec<Rect> = Vec::new();
    for mut area in boxes {
        while let Some(at) = out.iter().position(|other| meet(&wider(other, gap), &area)) {
            area = area.with(&out.remove(at));
        }
        out.push(area);
    }
    out
}

// MARK: What a line opens with

fn opens_item(line: &Line) -> bool {
    line.text()
        .trim_start()
        .starts_with(['•', '◦', '▪', '‣', '∙'])
}

/// What is left after a number of no more than `most` figures.
fn after_number(text: &str, most: usize) -> Option<&str> {
    let rest = text.trim_start_matches(|letter: char| letter.is_ascii_digit());
    let figures = text.len() - rest.len();
    (1..=most).contains(&figures).then_some(rest)
}

/// An entry in a list of works, or an item of a numbered list: `[12] ` or
/// `3) `.
fn opens_reference(line: &Line) -> bool {
    let text = line.text();
    let text = text.trim_start();
    let rest = match text.strip_prefix('[') {
        Some(inside) => after_number(inside, 3).and_then(|rest| rest.strip_prefix(']')),
        None => after_number(text, 2).and_then(|rest| rest.strip_prefix(')')),
    };
    rest.is_some_and(|rest| rest.starts_with(char::is_whitespace))
}

/// Whether there is nothing in some text but the mark of an item: `2.`,
/// `(3)`, `a)` or a dot.
fn is_mark(text: &str) -> bool {
    let text = text.trim();
    if matches!(text, "•" | "◦" | "▪" | "‣" | "∙") {
        return true;
    }
    let numbered = after_number(text.strip_prefix('(').unwrap_or(text), 3);
    let lettered = text.strip_prefix(|letter: char| letter.is_ascii_lowercase());
    [numbered, lettered]
        .into_iter()
        .flatten()
        .any(|rest| matches!(rest, "." | ")"))
}

/// `Figure 3:`, `TABLE 2.` or `Fig. A.1:`, and not a sentence about one.
fn is_caption(line: &Line) -> bool {
    const NAMES: &[&str] = &[
        "Figure",
        "Fig.",
        "Table",
        "Algorithm",
        "FIGURE",
        "TABLE",
        "FIG.",
    ];
    let text = line.text();
    let text = text.trim_start();
    let Some(rest) = NAMES.iter().find_map(|name| text.strip_prefix(name)) else {
        return false;
    };
    let rest = rest.trim_start();
    let lettered = rest.strip_prefix(|letter: char| letter.is_ascii_uppercase());
    let rest = lettered.map_or(rest, |rest| rest.strip_prefix('.').unwrap_or(rest));
    after_number(rest, 9).is_some_and(|rest| rest.trim_start().starts_with(['.', ':', '|']))
}

/// How deep the section a heading opens is, by its number: 2 for `3 Method`,
/// 3 for `3.2 Where` and for `A.1 More`.
fn heading_depth(text: &str) -> Option<usize> {
    let end = text.find(char::is_whitespace)?;
    let (number, rest) = text.split_at(end);
    let number = number.strip_suffix('.').unwrap_or(number);
    let mut parts = number.split('.');
    let first = parts.next()?;
    let is_number = |part: &str| after_number(part, 9) == Some("");
    let is_letter =
        first.len() == 1 && first.starts_with(|letter: char| letter.is_ascii_uppercase());
    let is_whole = (is_number(first) || is_letter) && parts.all(is_number);
    let is_name = rest.trim_start().starts_with(char::is_uppercase);
    (is_whole && is_name).then(|| number.matches('.').count() + 2)
}
