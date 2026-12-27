//! Tells the sentences of a memo from its drawings.
//!
//! A memo is cut into the pages it was printed on, the running lines at the
//! head and foot of each are taken off, and what is left is taken a run of
//! lines at a time: whatever stood between two blank lines. Each run is then
//! one thing. It is a paragraph when its lines end where the next word would
//! not have fitted, and a figure when it has rules, columns or a program in
//! it. A paragraph is set again to the width of the reader; a figure keeps
//! every space it had.
//!
//! When it cannot tell, a run is kept as it was. A sentence left in the
//! typewriter face is a little ugly. A diagram run together as a sentence is
//! gone.
//!
//! The longest memos are a megabyte and a half and the reader is slow, so all
//! of it is done in [`Setting::step`]s that the application takes one at a
//! time, between answering taps.

use crate::line::{
    at_column, bullet, code, drawn, filled, folio, gap, indent, inky, is_title, leader, letters,
    names, numbered, page_mark, sentence, squeezed, strict, turned, width, wordy,
};
use std::collections::BTreeMap;
use std::collections::VecDeque;

/// The most lines one figure holds. A longer listing is carried on in a second
/// one, because a figure has to fit on a page.
pub const FIGURE_LINES: usize = 46;

/// How much text one step cleans, and how many runs of lines one step sets.
const CLEAN_BYTES: usize = 192 * 1024;
const RUNS_A_STEP: usize = 160;

/// One thing on the page.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Piece {
    /// The two columns at the top: who wrote it, when, and what it replaces.
    Masthead(Vec<String>),
    Title(String),
    Heading {
        level: u8,
        text: String,
    },
    Caption(String),
    /// A note the authors set beside the text, with a bar down its side.
    Quote(String),
    Item {
        depth: u8,
        mark: String,
        text: String,
    },
    /// What a definition defines.
    Term {
        depth: u8,
        text: String,
    },
    Paragraph {
        depth: u8,
        text: String,
    },
    /// Short lines that are not a drawing, such as an address.
    Lines {
        depth: u8,
        rows: Vec<String>,
    },
    Figure(Vec<String>),
}

/// How this memo was typed: where its text begins and ends, and whether it
/// was padded to an even right edge.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Shape {
    pub margin: usize,
    pub body: usize,
    pub justified: bool,
}

impl Shape {
    /// How wide a space inside a line has to be before it is a column.
    const fn column_gap(self) -> usize {
        if self.justified {
            6
        } else {
            3
        }
    }

    /// How many steps in from the text a line is set.
    fn depth(self, indent: usize) -> u8 {
        let inset = indent.saturating_sub(self.body);
        if inset < 2 {
            0
        } else {
            u8::try_from((1 + (inset - 1) / 4).min(4)).unwrap_or(4)
        }
    }
}

type Run = Vec<String>;

enum Stage {
    Cleaning { text: String, from: usize },
    Trimming,
    Measuring,
    Classing,
    Done,
}

/// A memo part way through being set.
pub struct Setting {
    number: u32,
    stage: Stage,
    pages: Vec<Run>,
    runs: VecDeque<Run>,
    total: usize,
    shape: Shape,
    pieces: Vec<Piece>,
    /// Whether the runs being read are the memo's index.
    in_index: bool,
}

impl Setting {
    pub fn new(number: u32, bytes: &[u8]) -> Self {
        let text = String::from_utf8_lossy(bytes);
        Self {
            number,
            stage: Stage::Cleaning {
                text: text.trim_start_matches('\u{feff}').to_owned(),
                from: 0,
            },
            pages: vec![Vec::new()],
            runs: VecDeque::new(),
            total: 0,
            shape: Shape {
                margin: 72,
                body: 3,
                justified: false,
            },
            pieces: Vec::new(),
            in_index: false,
        }
    }

    /// Does a little more, and says whether there is nothing left to do.
    pub fn step(&mut self) -> bool {
        match std::mem::replace(&mut self.stage, Stage::Done) {
            Stage::Cleaning { text, from } => {
                let to = slice_end(&text, from);
                clean(&text[from..to], &mut self.pages);
                self.stage = if to < text.len() {
                    Stage::Cleaning { text, from: to }
                } else {
                    Stage::Trimming
                };
            }
            Stage::Trimming => {
                let pages = std::mem::take(&mut self.pages);
                self.runs = runs(&joined(trimmed(pages, self.number)));
                self.total = self.runs.len();
                self.stage = Stage::Measuring;
            }
            Stage::Measuring => {
                self.shape = measured(&self.runs);
                self.front();
                self.stage = Stage::Classing;
            }
            Stage::Classing => {
                for _ in 0..RUNS_A_STEP {
                    if !self.class_next() {
                        return true;
                    }
                }
                self.stage = Stage::Classing;
            }
            Stage::Done => return true,
        }
        false
    }

    /// How far along it is, in hundredths.
    pub fn progress(&self) -> u8 {
        let done = match &self.stage {
            Stage::Cleaning { text, from } => from * 20 / text.len().max(1),
            Stage::Trimming => 20,
            Stage::Measuring => 30,
            Stage::Classing => {
                40 + self.total.saturating_sub(self.runs.len()) * 60 / self.total.max(1)
            }
            Stage::Done => 100,
        };
        u8::try_from(done.min(100)).unwrap_or(100)
    }

    pub fn finish(self) -> Vec<Piece> {
        self.pieces
    }

    /// Takes the block of names and dates off the top, and the title under it.
    fn front(&mut self) {
        let mut masthead = Vec::new();
        let mut taken = 0;
        while taken < 8 {
            let Some(run) = self.runs.front() else {
                break;
            };
            if !masthead_run(run, !masthead.is_empty()) {
                break;
            }
            masthead.extend(self.runs.pop_front().unwrap_or_default());
            taken += 1;
        }
        let mut title: Vec<String> = Vec::new();
        while taken < 30 {
            let Some(run) = self.runs.front() else {
                break;
            };
            let centred = run.len() <= 6
                && run
                    .iter()
                    .all(|line| indent(line) >= (self.shape.body + 4).max(8))
                && !run.iter().any(|line| {
                    drawn(line)
                        && !line
                            .chars()
                            .all(|c| matches!(c, ' ' | '-' | '=' | '_' | '*'))
                })
                && heading(run, self.shape) == 0;
            if !centred {
                break;
            }
            // Only the first few lines are the name. An old cover page goes on
            // to the date, the sponsor and their address.
            if title.len() < 4 {
                title.extend(run.iter().map(|line| squeezed(line)));
            }
            self.runs.pop_front();
            taken += 1;
        }
        if !masthead.is_empty() {
            self.pieces.push(Piece::Masthead(masthead));
        }
        title.retain(|line| line.chars().any(char::is_alphanumeric));
        if !title.is_empty() {
            self.pieces.push(Piece::Title(title.join(" ")));
        }
    }

    /// Sets the next run of lines, and says whether there was one.
    fn class_next(&mut self) -> bool {
        let Some(run) = self.runs.pop_front() else {
            return false;
        };
        let first = letters(&run[0]);
        if first == "tableofcontents" || (run.len() == 1 && first == "contents") {
            let rest: Run = run[1..].to_vec();
            if !rest.is_empty() {
                self.runs.push_front(rest);
            }
            let skip = contents_runs(&self.runs);
            self.runs.drain(..skip);
            return true;
        }
        if self.in_index && heading(&run, self.shape) == 0 {
            index_entries(&run, self.shape, &mut self.pieces);
            return true;
        }
        for piece in classed(&run, self.shape) {
            if let Piece::Heading { text, .. } = &piece {
                self.in_index = letters(text) == "index";
            }
            settle(&mut self.pieces, piece);
        }
        true
    }
}

fn slice_end(text: &str, from: usize) -> usize {
    let mut to = (from + CLEAN_BYTES).min(text.len());
    while !text.is_char_boundary(to) {
        to += 1;
    }
    // Only ever cut after a line, so that a tab stop is counted from its start.
    text[to..].find('\n').map_or(text.len(), |at| to + at + 1)
}

/// Undoes what the files kept from the printers they were made for: tabs,
/// letters struck twice for bold, and the character that starts a new page.
fn clean(text: &str, pages: &mut Vec<Run>) {
    for raw in text.split_inclusive('\n') {
        let ended = raw.ends_with('\n');
        let mut line = String::with_capacity(raw.len());
        let mut column = 0;
        for c in raw.chars() {
            match c {
                '\t' => {
                    let stop = 8 - column % 8;
                    line.extend(std::iter::repeat_n(' ', stop));
                    column += stop;
                }
                '\u{8}' => {
                    if line.pop().is_some() {
                        column -= 1;
                    }
                }
                '\u{c}' => {
                    push_line(pages, &line);
                    pages.push(Vec::new());
                    line.clear();
                    column = 0;
                }
                '\u{a0}' => {
                    line.push(' ');
                    column += 1;
                }
                '\u{200b}' | '\u{feff}' => {}
                c if c.is_control() => {}
                c => {
                    line.push(c);
                    column += 1;
                }
            }
        }
        if ended || !line.is_empty() {
            push_line(pages, &line);
        }
    }
}

fn push_line(pages: &mut [Run], line: &str) {
    if let Some(page) = pages.last_mut() {
        page.push(line.trim_end_matches(' ').to_owned());
    }
}

/// The run of lines at the very top of a page, at most four of them.
fn head_of(page: &[String]) -> (usize, usize) {
    let from = page
        .iter()
        .position(|line| !line.is_empty())
        .unwrap_or(page.len());
    let lines = page[from..]
        .iter()
        .take(4)
        .take_while(|line| !line.is_empty())
        .count();
    (from, from + lines)
}

/// The run of lines at the very foot of a page, at most three of them.
fn foot_of(page: &[String]) -> (usize, usize) {
    let to = page
        .iter()
        .rposition(|line| !line.is_empty())
        .map_or(0, |at| at + 1);
    let lines = page[..to]
        .iter()
        .rev()
        .take(3)
        .take_while(|line| !line.is_empty())
        .count();
    (to - lines, to)
}

/// Takes the running header and footer off every page.
///
/// What they say changed over fifty years and so did how many lines they take,
/// but they repeat, and most of them name the memo or its page. A line is only
/// taken for one when it is at the very edge of a page.
fn trimmed(pages: Vec<Run>, number: u32) -> Vec<Run> {
    const OFTEN: usize = 3;
    let mut heads: BTreeMap<String, usize> = BTreeMap::new();
    let mut feet: BTreeMap<String, usize> = BTreeMap::new();
    for page in &pages {
        let (from, to) = head_of(page);
        for line in &page[from..to] {
            *heads.entry(letters(line)).or_default() += 1;
        }
        let (from, to) = foot_of(page);
        for line in &page[from..to] {
            *feet.entry(letters(line)).or_default() += 1;
        }
    }
    let often = |counts: &BTreeMap<String, usize>, line: &str| {
        let key = letters(line);
        key.len() >= 3 && counts.get(&key).copied().unwrap_or(0) >= OFTEN
    };
    let printed = pages.len() > 1;
    let mut out = Vec::with_capacity(pages.len());
    for (at, mut page) in pages.into_iter().enumerate() {
        for _ in 0..3 {
            let (from, to) = foot_of(&page);
            if from == to || !printed {
                break;
            }
            let line = &page[to - 1];
            let named = names(line, number)
                && width(line) > 60
                && line.ends_with(|c: char| c.is_ascii_digit());
            if !(page_mark(line) || folio(line) || named || often(&feet, line)) {
                break;
            }
            page.truncate(to - 1);
        }
        if at > 0 {
            let (from, to) = head_of(&page);
            let named = page[from..to.min(from + 3)]
                .iter()
                .any(|line| names(line, number));
            let mut keep = from;
            while keep < to {
                let line = &page[keep];
                if names(line, number)
                    || page_mark(line)
                    || (named && keep == from)
                    || often(&heads, line)
                {
                    keep += 1;
                } else {
                    break;
                }
            }
            // The last line of an old header is the title of the part the page
            // belongs to, and it changes from page to page.
            if named && keep > from && keep + 1 == to {
                let line = &page[keep];
                if width(line.trim_matches(' ')) < 40
                    && !line.ends_with(['.', ':', ',', ';'])
                    && bullet(line).is_none()
                    && numbered(line.trim_matches(' ')) == 0
                {
                    keep += 1;
                }
            }
            page.drain(..keep);
        }
        while page.last().is_some_and(String::is_empty) {
            page.pop();
        }
        out.push(page);
    }
    out
}

/// Whether the paragraph at the foot of one page runs on to the next.
fn goes_on(above: &str, below: &str) -> bool {
    let set_in = bullet(above).map_or_else(|| indent(above), |mark| mark.column);
    if indent(below) != set_in || bullet(below).is_some() {
        return false;
    }
    if drawn(above) && drawn(below) {
        return true;
    }
    if above.ends_with(['.', ':', '?', '!']) {
        return false;
    }
    below
        .trim_start_matches(' ')
        .starts_with(char::is_lowercase)
        || turned(above, below, 66)
}

/// The pages as one text, with a blank line where one page did not run on.
fn joined(pages: Vec<Run>) -> Run {
    let mut lines: Run = Vec::new();
    for page in pages {
        let Some(first) = page.iter().position(|line| !line.is_empty()) else {
            continue;
        };
        if lines
            .last()
            .is_some_and(|above| !goes_on(above, &page[first]))
        {
            lines.push(String::new());
        }
        lines.extend(page.into_iter().skip(first));
    }
    lines
}

fn runs(lines: &[String]) -> VecDeque<Run> {
    lines
        .split(String::is_empty)
        .filter(|run| !run.is_empty())
        .map(<[String]>::to_vec)
        .collect()
}

/// Reads off how the memo was typed from the runs that are plainly paragraphs.
fn measured(runs: &VecDeque<Run>) -> Shape {
    let mut indents: BTreeMap<usize, usize> = BTreeMap::new();
    let mut lengths: Vec<usize> = Vec::new();
    let (mut padded, mut full) = (0_usize, 0_usize);
    for run in runs {
        if run.len() < 3 {
            continue;
        }
        let set_in = indent(&run[1]);
        let long: Vec<&String> = run.iter().filter(|line| line.len() >= 50).collect();
        if long.len() * 2 < run.len()
            || run[2..].iter().any(|line| indent(line) != set_in)
            || run.iter().any(|line| drawn(line))
        {
            continue;
        }
        *indents.entry(set_in).or_default() += run.len() - 1;
        lengths.extend(long.iter().map(|line| width(line)));
        let body: Vec<&String> = run[..run.len() - 1]
            .iter()
            .filter(|line| line.len() >= 50)
            .collect();
        if body.len() < 2 {
            continue;
        }
        full += 1;
        let even = body.iter().all(|line| width(line) == width(body[0]));
        padded += usize::from(even && body.iter().any(|line| gap(line, 2)));
    }
    lengths.sort_unstable();
    let margin = lengths.get(lengths.len() * 9 / 10).copied().unwrap_or(72);
    // The text's own edge is the leftmost of the common ones: a memo that is
    // nearly all definitions has more lines set in than not.
    let most = indents.values().copied().max().unwrap_or(0);
    let body = indents
        .iter()
        .find(|(_, count)| **count * 4 >= most)
        .map_or(0, |(indent, _)| *indent);
    Shape {
        margin,
        body,
        justified: padded * 2 > full,
    }
}

fn masthead_run(run: &[String], begun: bool) -> bool {
    const OPENINGS: [&str; 18] = [
        "network working group",
        "request for comments",
        "rfc:",
        "rfc ",
        "internet engineering",
        "category:",
        "obsoletes:",
        "updates:",
        "issn",
        "nic",
        "std:",
        "bcp:",
        "fyi:",
        "independent submission",
        "internet architecture board",
        "internet research task force",
        "internet-draft",
        "stream:",
    ];
    let known = run.iter().any(|line| {
        let low = line.trim_matches(' ').to_lowercase();
        OPENINGS.iter().any(|opening| low.starts_with(opening))
    });
    if known && run.len() <= 16 && (run.len() <= 3 || run.iter().any(|line| gap(line, 3))) {
        return true;
    }
    begun && run.iter().all(|line| gap(line, 6) || indent(line) > 40)
}

/// How many of the coming runs are the table of contents.
///
/// The table ends where its first line is said again, this time as a heading.
/// The reader makes its own contents out of the headings, with page numbers
/// that are true.
fn contents_runs(runs: &VecDeque<Run>) -> usize {
    let Some(first) = runs.front() else {
        return 0;
    };
    let wanted = entry_words(&first[0]);
    if wanted.is_empty() {
        return 0;
    }
    runs.iter()
        .enumerate()
        .skip(1)
        .take(400)
        .find(|(_, run)| {
            !leader(&run[0])
                && indent(&run[0]) <= indent(&first[0])
                && entry_words(&run[0]) == wanted
        })
        .map_or(0, |(at, _)| at)
}

/// The words of a contents line, without its dots and page number.
fn entry_words(line: &str) -> String {
    letters(line.trim_end_matches(|c: char| c.is_ascii_digit() || c == ' ' || c == '.'))
}

/// Headings that are never numbered.
const NAMED: [&str; 36] = [
    "abstract",
    "introduction",
    "contents",
    "statusofthismemo",
    "statusofmemo",
    "copyrightnotice",
    "acknowledgements",
    "acknowledgments",
    "acknowledgement",
    "acknowledgment",
    "references",
    "normativereferences",
    "informativereferences",
    "authorsaddress",
    "authorsaddresses",
    "authoraddress",
    "authoraddresses",
    "editorsaddress",
    "contributors",
    "index",
    "securityconsiderations",
    "ianaconsiderations",
    "fullcopyrightstatement",
    "intellectualproperty",
    "intellectualpropertystatement",
    "overview",
    "summary",
    "preface",
    "foreword",
    "background",
    "conclusion",
    "conclusions",
    "bibliography",
    "appendix",
    "glossary",
    "iesgnote",
];

fn underline(line: &str) -> bool {
    let text = line.trim_matches(' ');
    text.len() >= 3 && text.bytes().all(|b| matches!(b, b'-' | b'=' | b'~'))
}

/// The level of a run that is a heading, or nought.
pub fn heading(run: &[String], shape: Shape) -> u8 {
    let level = |parts: usize| u8::try_from(parts.min(3)).unwrap_or(3);
    let first = &run[0];
    let set_in = indent(first);
    let text = first.trim_matches(' ');
    if text.ends_with([',', ';', ':']) {
        return 0;
    }
    let parts = numbered(text);
    if run.len() == 2 && underline(&run[1]) {
        return if parts == 0 { 2 } else { level(parts) };
    }
    if run.len() > 2
        || run.iter().any(|line| drawn(line))
        || (run.len() == 2 && indent(&run[1]) < set_in)
    {
        return 0;
    }
    let alone = run.len() == 1;
    // A chapter of an old memo opens in the middle of the line.
    let centred = parts > 0
        && set_in >= 15
        && alone
        && text
            .split_once(' ')
            .is_some_and(|(_, title)| !title.trim_matches(' ').contains("  "));
    if set_in > shape.body + 2 && !centred {
        return 0;
    }
    let length: usize = run
        .iter()
        .map(|line| width(line.trim_matches(' ')) + 1)
        .sum();
    if text.to_lowercase().starts_with("appendix") && length < 100 && !text.ends_with('.') {
        return 1;
    }
    if leader(first) {
        return 0;
    }
    let ends = run.last().is_some_and(|line| line.ends_with('.'));
    if parts == 0 {
        let words: String = run.iter().map(|line| letters(line)).collect();
        if NAMED.contains(&words.as_str()) {
            return 1;
        }
    } else if (alone || indent(&run[1]) > set_in) && length < 140 && !gap(first, 6) {
        let sentence_long = length > 60;
        return if sentence_long && (ends || set_in > shape.body) {
            0
        } else {
            level(parts)
        };
    }
    if !alone || ends || gap(text, 3) {
        return 0;
    }
    let titled = shape.body == 0
        && set_in == 0
        && width(text) <= 50
        && !code(text)
        && (!text.chars().any(char::is_lowercase) || is_title(text));
    if (set_in < shape.body && width(text) <= 70) || titled {
        2
    } else {
        0
    }
}

fn caption(run: &[String]) -> bool {
    if run.len() > 3 {
        return false;
    }
    let text = run[0].trim_matches(' ');
    let low = text.to_lowercase();
    let Some(rest) = ["figure", "table", "fig.", "fig", "exhibit"]
        .iter()
        .find_map(|word| low.strip_prefix(word))
    else {
        return false;
    };
    // The same place in the text as written, where a letter keeps its case.
    let rest = text
        .get(text.len().saturating_sub(rest.len())..)
        .unwrap_or("")
        .trim_start_matches(' ');
    let mut marks = rest.chars();
    let counted = match marks.next() {
        Some(c) if c.is_ascii_digit() => true,
        Some(c) if c.is_ascii_uppercase() => marks
            .next()
            .is_some_and(|c| matches!(c, '-' | '.' | ':') || c.is_ascii_digit()),
        _ => false,
    };
    counted && (indent(&run[0]) >= 6 || (run.len() == 1 && width(text) < 60))
}

/// A note set beside the text: every line begins with a bar and none ends in
/// one, which is what tells it from a box.
fn aside(run: &[String]) -> Option<Vec<&str>> {
    if run.len() < 2 {
        return None;
    }
    let mut inside = Vec::with_capacity(run.len());
    let mut spaced = 0;
    for line in run {
        let rest = line.trim_start_matches(' ').strip_prefix('|')?;
        if rest.ends_with('|') || drawn(rest) {
            return None;
        }
        spaced += usize::from(rest.starts_with("  "));
        inside.push(rest);
    }
    (spaced * 2 > run.len() && wordy(inside.iter().copied()) > 70).then_some(inside)
}

/// Whether a run reads as a paragraph: full lines, one edge, mostly letters.
fn prose(run: &[&str], shape: Shape) -> bool {
    let several = run.len() > 1;
    if inky(run) {
        return false;
    }
    if several {
        let machine = run.iter().filter(|line| strict(line)).count();
        let words: usize = run.iter().map(|line| line.split_whitespace().count()).sum();
        if machine * 2 >= run.len()
            || run.iter().all(|line| line.contains(" - "))
            || words < 3 * run.len()
        {
            return false;
        }
    }
    let gaps = run
        .iter()
        .filter(|line| gap(line, shape.column_gap()))
        .count();
    if gaps * 4 > run.len() {
        return false;
    }
    if several && run[2..].iter().any(|line| indent(line) != indent(run[1])) {
        return false;
    }
    filled(run, shape.margin) >= 60 && wordy(run.iter().copied()) >= 60
}

/// The lines of a paragraph as one line. A word broken after a hyphen of its
/// own is closed up, and so is an address broken after a stroke.
fn flowed(lines: &[&str]) -> String {
    let mut out = String::new();
    for line in lines {
        let words = squeezed(line);
        let mut last = out.chars().rev();
        let closes = match (last.next(), last.next()) {
            (Some('-'), Some(before)) => {
                before.is_alphanumeric() && words.starts_with(char::is_alphanumeric)
            }
            (Some('/'), Some(before)) => before != ' ',
            _ => false,
        };
        if !closes && !out.is_empty() && !words.is_empty() {
            out.push(' ');
        }
        out.push_str(&words);
    }
    out
}

/// Works out what one run of lines is.
pub fn classed(run: &[String], shape: Shape) -> Vec<Piece> {
    let lines: Vec<&str> = run.iter().map(String::as_str).collect();
    let level = heading(run, shape);
    if level > 0 {
        let words: Vec<&str> = lines
            .iter()
            .copied()
            .filter(|line| !underline(line))
            .collect();
        return vec![Piece::Heading {
            level,
            text: flowed(&words),
        }];
    }
    if caption(run) {
        return vec![Piece::Caption(flowed(&lines))];
    }
    if let Some(inside) = aside(run) {
        return vec![Piece::Quote(flowed(&inside))];
    }
    if let Some(items) = items(&lines, shape) {
        return items;
    }
    if run.len() > 1 {
        // A page of contents the memo printed without calling it one.
        if lines.iter().filter(|line| leader(line)).count() * 2 > run.len() {
            return Vec::new();
        }
        if centred(&lines, shape) {
            return lines
                .iter()
                .map(|line| Piece::Caption(squeezed(line)))
                .collect();
        }
        if let Some(pieces) = definition(&lines, shape) {
            return pieces;
        }
        let edge = indent(lines[0]).min(indent(lines[1]));
        if prose(&lines, shape)
            && indent(lines[0]).abs_diff(indent(lines[1])) <= 6
            && !lines.iter().all(|line| code(line))
        {
            return vec![Piece::Paragraph {
                depth: shape.depth(edge),
                text: flowed(&lines),
            }];
        }
        return vec![as_typed(run, &lines, shape)];
    }
    lone(run, shape)
}

/// Lines set in the middle, one under another, as on an old cover page.
fn centred(lines: &[&str], shape: Shape) -> bool {
    lines.iter().all(|line| indent(line) >= shape.body + 13)
        && lines.iter().any(|line| indent(line) != indent(lines[0]))
        && !lines.iter().any(|line| drawn(line) || gap(line, 3))
}

/// A run that is neither a list nor a paragraph: a figure, or short lines
/// whose ends mean something and whose spaces do not.
fn as_typed(run: &[String], lines: &[&str], shape: Shape) -> Piece {
    let aligned = lines
        .iter()
        .any(|line| drawn(line) || code(line) || gap(line, shape.column_gap()));
    let mut edges: Vec<usize> = lines.iter().map(|line| indent(line)).collect();
    edges.sort_unstable();
    edges.dedup();
    if aligned || edges.len() > 2 || wordy(lines.iter().copied()) < 75 {
        Piece::Figure(run.to_vec())
    } else {
        Piece::Lines {
            depth: shape.depth(edges[0]),
            rows: lines.iter().map(|line| squeezed(line)).collect(),
        }
    }
}

fn lone(run: &[String], shape: Shape) -> Vec<Piece> {
    let line = run[0].as_str();
    let set_in = indent(line);
    let text = line.trim_matches(' ');
    if leader(line) {
        return Vec::new();
    }
    let quoted = code(line) && !(text.ends_with(['.', ':']) && width(text) > 40);
    let words = sentence(line);
    if drawn(line) || gap(line, 3) || quoted || !words {
        return vec![Piece::Figure(run.to_vec())];
    }
    if set_in >= 20 && set_in > shape.body + 12 {
        return vec![Piece::Caption(squeezed(line))];
    }
    vec![Piece::Paragraph {
        depth: shape.depth(set_in),
        text: squeezed(line),
    }]
}

/// One list item, or several with no space between them.
fn items(lines: &[&str], shape: Shape) -> Option<Vec<Piece>> {
    bullet(lines[0])?;
    let edge = indent(lines[0]);
    let mut items: Vec<(&str, usize, Vec<&str>)> = Vec::new();
    for line in lines {
        match bullet(line) {
            Some(mark) if indent(line).abs_diff(edge) <= 1 => {
                items.push((mark.text, mark.column, vec![&line[mark.byte..]]));
            }
            _ if indent(line) > edge => items.last_mut()?.2.push(line),
            _ => return None,
        }
    }
    if items.len() > 1 && items.iter().all(|(_, _, body)| code(body[0])) {
        return None;
    }
    let mut pieces = Vec::with_capacity(items.len());
    for (mark, column, body) in items {
        if inky(&body) || body.iter().any(|line| gap(line, shape.column_gap())) {
            return None;
        }
        if body.len() > 1 {
            let first = format!("{}{}", " ".repeat(column), body[0]);
            let mut whole: Vec<&str> = vec![first.as_str()];
            whole.extend(&body[1..]);
            if body[2..].iter().any(|line| indent(line) != indent(body[1]))
                || filled(&whole, shape.margin) < 50
            {
                return None;
            }
        }
        pieces.push(Piece::Item {
            depth: shape.depth(edge).max(1),
            mark: mark.to_owned(),
            text: flowed(&body),
        });
    }
    Some(pieces)
}

/// A term with what it means set in beside it or under it, and a reference
/// with its label in the margin, which is the same thing.
fn definition(lines: &[&str], shape: Shape) -> Option<Vec<Piece>> {
    let edge = indent(lines[0]);
    let inner = indent(lines[1]);
    if inner <= edge || inner - edge > 30 || lines[2..].iter().any(|line| indent(line) != inner) {
        return None;
    }
    let first = lines[0];
    let text = first.trim_matches(' ');
    let across = inner - edge;
    let cut = at_column(first, inner);
    let beside = cut < first.len()
        && !first[cut..].starts_with(' ')
        && first[..cut].ends_with(if across < 4 { " " } else { "  " });
    let defined = |term: &str, body: &[&str]| {
        vec![
            Piece::Term {
                depth: shape.depth(edge),
                text: squeezed(term),
            },
            Piece::Paragraph {
                depth: shape.depth(inner).max(1),
                text: flowed(body),
            },
        ]
    };
    if beside && across >= 3 {
        let term = first[..cut].trim_matches(' ');
        let padded = format!("{}{}", " ".repeat(inner), &first[cut..]);
        let mut body: Vec<&str> = vec![padded.as_str()];
        body.extend(&lines[1..]);
        let labelled = term.starts_with('[') && term.ends_with(']') && !inky(&body);
        if !term.contains("  ") && !drawn(term) && (labelled || prose(&body, shape)) {
            return Some(defined(term, &body));
        }
    } else if text.starts_with('[') {
        // A label too long for its column pushes the first line along.
        let end = text.find("] ").filter(|end| *end < across.max(40));
        if let Some(end) = end {
            if filled(lines, shape.margin) >= 50 {
                let mut body: Vec<&str> = vec![&text[end + 1..]];
                body.extend(&lines[1..]);
                return Some(defined(&text[..=end], &body));
            }
        }
    }
    let body = &lines[1..];
    let explained = lines.len() > 2
        || (wordy(body.iter().copied()) > 80
            && !code(body[0])
            && body[0].trim_matches(' ').contains(' '));
    if code(first) || drawn(first) || gap(first, 3) || !explained || !prose(body, shape) {
        return None;
    }
    if turned(first, lines[1], shape.margin.saturating_sub(6)) {
        // The first line is full, so this is a paragraph that hangs.
        return Some(vec![Piece::Paragraph {
            depth: shape.depth(edge),
            text: flowed(lines),
        }]);
    }
    Some(defined(text, body))
}

/// The memo's own index: an entry a line, with its turned lines joined on.
fn index_entries(run: &[String], shape: Shape, pieces: &mut Vec<Piece>) {
    let mut open: Option<(usize, String)> = None;
    let depth = |edge: usize| u8::try_from((1 + edge.saturating_sub(shape.body) / 3).min(4));
    for line in run {
        let edge = indent(line);
        if let Some((from, text)) = &mut open {
            if edge > *from + 2 {
                text.push(' ');
                text.push_str(&squeezed(line));
                continue;
            }
        }
        if let Some((from, text)) = open.replace((edge, squeezed(line))) {
            pieces.push(Piece::Paragraph {
                depth: depth(from).unwrap_or(4),
                text,
            });
        }
    }
    if let Some((from, text)) = open {
        pieces.push(Piece::Paragraph {
            depth: depth(from).unwrap_or(4),
            text,
        });
    }
}

/// Adds a piece, putting back together a drawing whose parts stood apart.
fn settle(pieces: &mut Vec<Piece>, piece: Piece) {
    let headed = pieces
        .iter()
        .rev()
        .find(|piece| matches!(piece, Piece::Heading { .. }));
    // A page header that names the part it is in says a heading twice.
    if matches!(piece, Piece::Heading { .. }) && headed == Some(&piece) {
        return;
    }
    match piece {
        Piece::Figure(mut rows) => {
            if let Some(Piece::Figure(above)) = pieces.last_mut() {
                if above.len() + 1 + rows.len() <= FIGURE_LINES {
                    above.push(String::new());
                    above.append(&mut rows);
                    return;
                }
            }
            while rows.len() > FIGURE_LINES {
                let rest = rows.split_off(FIGURE_LINES - 1);
                pieces.push(Piece::Figure(std::mem::replace(&mut rows, rest)));
            }
            pieces.push(Piece::Figure(rows));
        }
        other => pieces.push(other),
    }
}
