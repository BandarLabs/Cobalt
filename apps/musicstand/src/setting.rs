//! Setting a song in type, with every chord over its own syllable.
//!
//! A proportional typeface gives an `m` three times the room of an `i`, so
//! no count of characters says where a syllable falls. Everything here is
//! placed by the width the words have when they are drawn, in the face and at
//! the size they are drawn in. A chord starts at the same pixel as the letter
//! it is played on.
//!
//! Where two chords would run into each other the words give way: the second
//! syllable is moved right, with a hyphen when that splits a word, and the
//! chord moves with it. A line too long for the page goes on below, a little
//! further in, and takes its chords along.

use crate::chord::Shift;
use crate::song::{Line, Mark, Section, Song};
use kobo_ui::{Face, FontSize};

/// How far apart the lines are, against the leading the face asks for. A
/// chord belongs to the words under it, and at the full leading it sits
/// halfway between two lines and could belong to either.
pub const LEADING: u16 = 88;
/// The space above a section, against the height of a line.
const SECTION_SPACE: u16 = 55;
/// The most a page is allowed to draw. The runtime lays out 512 pieces of a
/// screen and drops the rest, and a page of short lines with many chords is
/// the one place this application comes near it.
const MOST_PIECES: usize = 400;

/// Measures text as it will be drawn.
pub trait Ruler {
    /// The width of words and chords, which share a face and a size.
    fn width(&self, text: &str) -> i32;
}

/// The typeface the runtime draws with, at the size in force.
pub struct Typeface;

impl Ruler for Typeface {
    fn width(&self, text: &str) -> i32 {
        kobo_ui::measure_text_in(text, FontSize::Body, Face::Reading).0
    }
}

/// A run of text that starts at a pixel.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Piece {
    pub x: i32,
    pub width: i32,
    pub text: String,
    /// A chord, as against a note to the player.
    pub chord: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Kind {
    Sung,
    Label,
    Remark,
    /// Set in columns, in the face where every letter is as wide.
    Fixed,
}

/// One row of the page: a line of chords, a line of words, or the one over
/// the other.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Row {
    /// Which line of the song this came from, counted through the whole song.
    /// It stays the same at every text size, so it is what a place is kept
    /// by.
    pub line: usize,
    pub kind: Kind,
    pub chords: Vec<Piece>,
    pub words: Vec<Piece>,
}

impl Row {
    fn lines(&self) -> usize {
        match self.kind {
            Kind::Fixed => self.words[0].text.lines().count().max(1),
            _ => usize::from(!self.chords.is_empty()) + usize::from(!self.words.is_empty()),
        }
    }

    fn pieces(&self) -> usize {
        match self.kind {
            Kind::Fixed => self.lines() + 1,
            _ => 1 + 2 * (self.chords.len() + self.words.len()),
        }
    }
}

/// A section set in rows.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Block {
    pub rows: Vec<Row>,
    pub starts_page: bool,
}

/// The room a page has, in pixels.
#[derive(Clone, Copy, Debug)]
pub struct Room {
    pub width: i32,
    pub height: i32,
    /// What the title and the facts under it take from the first page.
    pub header: i32,
    /// What the page number takes from every page once there are two.
    pub foot: i32,
    /// The space the layout leaves between two rows.
    pub gap: i32,
    /// The height of one line at [`LEADING`].
    pub line: i32,
    /// The height of one line at the leading the face asks for.
    pub natural: i32,
    /// How many letters fit across in the face with letters of one width.
    pub columns: usize,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Page {
    /// Each row with the space above it, against the height of a line.
    pub rows: Vec<(Row, u16)>,
}

impl Page {
    pub fn first_line(&self) -> usize {
        self.rows.first().map_or(0, |(row, _)| row.line)
    }
}

/// The page a line of the song is on.
pub fn page_of(pages: &[Page], line: usize) -> usize {
    pages
        .iter()
        .position(|page| page.first_line() == line)
        .or_else(|| pages.iter().rposition(|page| page.first_line() < line))
        .unwrap_or(0)
}

/// Sets a whole song and divides it into pages.
pub fn pages(song: &Song, shift: Shift, room: &Room, ruler: &impl Ruler) -> Vec<Page> {
    let blocks = set_song(song, shift, room, ruler);
    // The page number takes room, and it is only there when the song needs
    // more than one page, so one page is tried first without it.
    let alone = Room { foot: 0, ..*room };
    let pages = paginate(&blocks, &alone);
    if pages.len() <= 1 {
        return pages;
    }
    paginate(&blocks, room)
}

pub fn set_song(song: &Song, shift: Shift, room: &Room, ruler: &impl Ruler) -> Vec<Block> {
    let mut line = 0;
    let mut blocks: Vec<Block> = song
        .sections
        .iter()
        .map(|section| set_section(section, shift, room, ruler, &mut line))
        .collect();
    let mut last = Vec::new();
    if !song.copyright.is_empty() {
        last.push(song.copyright.clone());
    }
    if !song.left_out.is_empty() {
        let parts: Vec<&str> = song.left_out.iter().copied().collect();
        last.push(format!(
            "Not shown from this file: {}.",
            parts.join(" and ")
        ));
    }
    if !last.is_empty() {
        let mut block = Block::default();
        for text in last {
            set_words(&text, &[], Kind::Remark, line, room, ruler, &mut block.rows);
            line += 1;
        }
        blocks.push(block);
    }
    blocks
}

fn set_section(
    section: &Section,
    shift: Shift,
    room: &Room,
    ruler: &impl Ruler,
    line: &mut usize,
) -> Block {
    let mut block = Block {
        rows: Vec::new(),
        starts_page: section.starts_page,
    };
    if !section.label.is_empty() {
        set_words(
            &section.label,
            &[],
            Kind::Label,
            *line,
            room,
            ruler,
            &mut block.rows,
        );
    }
    let cells = grid_width(section, shift);
    let mut index = 0;
    while let Some(next) = section.lines.get(index) {
        match next {
            Line::Sung { words, marks } => {
                let marks: Vec<Mark> = marks
                    .iter()
                    .map(|mark| Mark {
                        at: mark.at,
                        text: if mark.chord {
                            shift.show(&mark.text)
                        } else {
                            mark.text.clone()
                        },
                        chord: mark.chord,
                    })
                    .collect();
                set_words(
                    words,
                    &marks,
                    Kind::Sung,
                    *line,
                    room,
                    ruler,
                    &mut block.rows,
                );
            }
            Line::Remark(text) => {
                set_words(text, &[], Kind::Remark, *line, room, ruler, &mut block.rows);
            }
            Line::Grid(row) => {
                let row: Vec<String> = row.iter().map(|cell| shift.show(cell)).collect();
                block
                    .rows
                    .push(fixed(*line, &fold_grid(&row, cells, room.columns)));
            }
            Line::Tab(_) => {
                let strings: Vec<&str> = section.lines[index..]
                    .iter()
                    .map_while(|line| match line {
                        Line::Tab(text) if !text.is_empty() => Some(text.as_str()),
                        _ => None,
                    })
                    .collect();
                // Six strings are one system. Systems written with no blank
                // line between them are taken apart, so that a page can end
                // between two of them.
                let system = if strings.len() > 8 { 6 } else { 8 };
                for strings in strings.chunks(system) {
                    for part in fold_tab(strings, room.columns) {
                        block.rows.push(fixed(*line, &part));
                    }
                }
                // A blank line between two systems is one line of its own.
                let taken = strings.len().max(1);
                index += taken;
                *line += taken;
                continue;
            }
        }
        index += 1;
        *line += 1;
    }
    block
}

fn fixed(line: usize, lines: &[String]) -> Row {
    let text = kobo_ui::drawable_in(&lines.join("\n"), Face::Mono).into_owned();
    Row {
        line,
        kind: Kind::Fixed,
        chords: Vec::new(),
        words: vec![Piece {
            text,
            ..Piece::default()
        }],
    }
}

/// The widest cell of a section's chord grid, so that its bars line up from
/// row to row.
fn grid_width(section: &Section, shift: Shift) -> usize {
    section
        .lines
        .iter()
        .filter_map(|line| match line {
            Line::Grid(cells) => Some(cells),
            _ => None,
        })
        .flatten()
        .filter(|cell| !cell.contains('|'))
        .map(|cell| shift.show(cell).chars().count())
        .max()
        .unwrap_or(1)
}

/// Writes one row of a grid in equal cells, going on to another line at a
/// bar when it is too long for the page.
fn fold_grid(cells: &[String], width: usize, columns: usize) -> Vec<String> {
    let mut lines = vec![String::new()];
    let mut bar = String::new();
    let mut close = |bar: &mut String| {
        let line = lines.last().map(String::as_str).unwrap_or_default();
        if !line.is_empty() && line.chars().count() + bar.trim_end().chars().count() > columns {
            lines.push(String::new());
        }
        if let Some(line) = lines.last_mut() {
            line.push_str(bar);
        }
        bar.clear();
    };
    for cell in cells {
        if cell.contains('|') {
            bar.push_str(cell);
            bar.push(' ');
            close(&mut bar);
        } else {
            bar.push_str(&format!("{cell:<width$} "));
        }
    }
    close(&mut bar);
    lines
        .iter()
        .map(|line| line.trim_end().to_owned())
        .collect()
}

/// Cuts a system of tab into parts that fit across, all strings at the same
/// column, and at a bar line where there is one to cut at.
fn fold_tab(strings: &[&str], columns: usize) -> Vec<Vec<String>> {
    let rows: Vec<Vec<char>> = strings
        .iter()
        .map(|string| string.chars().collect())
        .collect();
    let longest = rows.iter().map(Vec::len).max().unwrap_or(0);
    let columns = columns.max(8);
    let mut parts = Vec::new();
    let mut from = 0;
    while from < longest {
        let furthest = (from + columns).min(longest);
        let bar_at = |at: usize| {
            rows.iter()
                .all(|row| row.get(at - 1).is_none_or(|character| *character == '|'))
        };
        let to = if furthest == longest {
            longest
        } else {
            (from + columns / 2..=furthest)
                .rev()
                .find(|at| bar_at(*at))
                .unwrap_or(furthest)
        };
        parts.push(
            rows.iter()
                .map(|row| {
                    row.iter()
                        .skip(from)
                        .take(to - from)
                        .collect::<String>()
                        .trim_end()
                        .to_owned()
                })
                .collect(),
        );
        from = to;
    }
    parts
}

/// A word with the space after it, and the chords that stand over it.
#[derive(Clone, Debug)]
struct Word {
    text: String,
    marks: Vec<Mark>,
}

/// Sets one line of words with its chords, over as many rows as it needs.
fn set_words(
    words: &str,
    marks: &[Mark],
    kind: Kind,
    line: usize,
    room: &Room,
    ruler: &impl Ruler,
    rows: &mut Vec<Row>,
) {
    let (words, marks) = clean(words, marks);
    // Chords on their own have the whole line to themselves, so they are set
    // far enough apart to be counted at a glance.
    let apart = if words.trim().is_empty() {
        ruler.width("nnn")
    } else {
        ruler.width("n")
    };
    let indent = ruler.width("nn");
    // Labels and remarks are drawn in italic and measured upright, so they are
    // given a little less than the page to be sure of fitting it.
    let width = if kind == Kind::Sung {
        room.width
    } else {
        room.width * 9 / 10
    };
    let mut waiting: Vec<Word> = divide(&words, &marks);
    waiting.reverse();
    let mut current = Setting::at(0, apart);
    let mut started = false;
    while let Some(word) = waiting.pop() {
        let mut trial = current.clone();
        trial.place(&word, ruler);
        if trial.right(ruler) <= width {
            current = trial;
            started = true;
            continue;
        }
        if started {
            // The word starts the next row instead.
            rows.push(current.row(line, kind, ruler));
            current = Setting::at(indent, apart);
            started = false;
            waiting.push(word);
            continue;
        }
        let (fits, rest) = split_long(&word, &current, width, ruler);
        current.place(&fits, ruler);
        started = true;
        if let Some(rest) = rest {
            waiting.push(rest);
        }
    }
    if started {
        rows.push(current.row(line, kind, ruler));
    }
}

/// Replaces what the reading face cannot draw, and moves the chords to where
/// their letters are afterwards.
fn clean(words: &str, marks: &[Mark]) -> (String, Vec<Mark>) {
    let mut cleaned = String::with_capacity(words.len());
    let mut moved = Vec::with_capacity(marks.len());
    let mut from = 0;
    for mark in marks {
        let at = mark.at.clamp(from, words.len());
        cleaned.push_str(&kobo_ui::drawable_in(&words[from..at], Face::Reading));
        from = at;
        moved.push(Mark {
            at: cleaned.len(),
            text: kobo_ui::drawable_in(&mark.text, Face::Reading).into_owned(),
            chord: mark.chord,
        });
    }
    cleaned.push_str(&kobo_ui::drawable_in(&words[from..], Face::Reading));
    (cleaned, moved)
}

/// Divides a line into words, each with its own chords. Chords after the
/// last word are each a word without letters, so that they can go to the next
/// row one at a time.
fn divide(words: &str, marks: &[Mark]) -> Vec<Word> {
    let mut divided = Vec::new();
    let mut from = 0;
    let end = words.trim_end().len();
    while from < end {
        let rest = &words[from..end];
        let letters = rest.find(' ').unwrap_or(rest.len());
        let spaces = rest[letters..].len() - rest[letters..].trim_start_matches(' ').len();
        let to = from + letters + spaces;
        divided.push(Word {
            text: words[from..to].to_owned(),
            marks: marks
                .iter()
                .filter(|mark| (from..to).contains(&mark.at))
                .map(|mark| Mark {
                    at: mark.at - from,
                    ..mark.clone()
                })
                .collect(),
        });
        from = to;
    }
    divided.extend(marks.iter().filter(|mark| mark.at >= end).map(|mark| Word {
        text: String::new(),
        marks: vec![Mark {
            at: 0,
            ..mark.clone()
        }],
    }));
    divided
}

/// Cuts a word that is wider than a whole row, at the last letter that fits.
fn split_long(
    word: &Word,
    start: &Setting,
    width: i32,
    ruler: &impl Ruler,
) -> (Word, Option<Word>) {
    let part = |to: usize| Word {
        text: word.text[..to].to_owned(),
        marks: word
            .marks
            .iter()
            .filter(|mark| mark.at < to || to == word.text.len())
            .cloned()
            .collect(),
    };
    let mut cut = word.text.len();
    for (at, _) in word.text.char_indices().skip(1) {
        let mut trial = start.clone();
        trial.place(&part(at), ruler);
        if trial.right(ruler) > width {
            break;
        }
        cut = at;
    }
    // Not even one letter fits, or the word is one letter. It is set as it is
    // rather than tried for ever.
    if cut == word.text.len() {
        cut = word
            .text
            .char_indices()
            .nth(1)
            .map_or(word.text.len(), |(at, _)| at);
    }
    if cut == word.text.len() {
        return (part(cut), None);
    }
    let rest = Word {
        text: word.text[cut..].to_owned(),
        marks: word
            .marks
            .iter()
            .filter(|mark| mark.at >= cut)
            .map(|mark| Mark {
                at: mark.at - cut,
                ..mark.clone()
            })
            .collect(),
    };
    (part(cut), Some(rest))
}

/// A row while it is being set.
#[derive(Clone, Debug)]
struct Setting {
    start: i32,
    /// The least space between two chords.
    apart: i32,
    chords: Vec<Piece>,
    words: Vec<Piece>,
}

impl Setting {
    fn at(start: i32, apart: i32) -> Self {
        Self {
            start,
            apart,
            chords: Vec::new(),
            words: Vec::new(),
        }
    }

    /// Where the next letter goes.
    fn pen(&self) -> i32 {
        self.words
            .last()
            .map_or(self.start, |piece| piece.x + piece.width)
    }

    /// Adds letters after the ones already set, and measures the run whole:
    /// adding up the widths of its parts would drift by a rounding at each.
    fn add(&mut self, letters: &str, ruler: &impl Ruler) {
        if letters.is_empty() {
            return;
        }
        if self.words.is_empty() {
            self.words.push(Piece {
                x: self.start,
                ..Piece::default()
            });
        }
        if let Some(piece) = self.words.last_mut() {
            piece.text.push_str(letters);
            piece.width = ruler.width(&piece.text);
        }
    }

    fn place(&mut self, word: &Word, ruler: &impl Ruler) {
        let mut from = 0;
        for mark in &word.marks {
            self.add(&word.text[from..mark.at], ruler);
            from = mark.at;
            let pen = self.pen();
            let free = self
                .chords
                .last()
                .map_or(self.start, |chord| chord.x + chord.width + self.apart);
            let x = pen.max(free);
            if x > pen && !word.text[from..].trim().is_empty() {
                let hyphen = ruler.width("-");
                let splits = word.text[..from]
                    .chars()
                    .next_back()
                    .is_some_and(char::is_alphanumeric);
                if splits && x - pen >= hyphen {
                    self.add("-", ruler);
                }
                self.words.push(Piece {
                    x,
                    ..Piece::default()
                });
            }
            self.chords.push(Piece {
                x,
                width: ruler.width(&mark.text),
                text: mark.text.clone(),
                chord: mark.chord,
            });
        }
        self.add(&word.text[from..], ruler);
    }

    /// The last pixel used, not counting a space at the end.
    fn right(&self, ruler: &impl Ruler) -> i32 {
        let words = self
            .words
            .last()
            .map_or(0, |piece| piece.x + ruler.width(piece.text.trim_end()));
        let chords = self.chords.last().map_or(0, |chord| chord.x + chord.width);
        words.max(chords)
    }

    fn row(mut self, line: usize, kind: Kind, ruler: &impl Ruler) -> Row {
        if let Some(piece) = self.words.last_mut() {
            piece.text.truncate(piece.text.trim_end().len());
            piece.width = ruler.width(&piece.text);
        }
        self.words.retain(|piece| !piece.text.is_empty());
        Row {
            line,
            kind,
            chords: self.chords,
            words: self.words,
        }
    }
}

/// Divides set sections into pages.
///
/// Turning the page costs a player more than anything else a page can do, so
/// a page is not left with much of it empty. A section stays whole where that
/// leaves less than a quarter of the page before it bare. Otherwise it is
/// divided, between two lines of the song, with two of them at least on each
/// side. A chord always stays with its words, and the name of a part or a note
/// to the player with the line that follows it.
pub fn paginate(blocks: &[Block], room: &Room) -> Vec<Page> {
    let mut maker = Maker {
        room,
        done: Vec::new(),
        page: Page::default(),
        used: 0,
        pieces: 0,
    };
    for block in blocks {
        if block.starts_page {
            maker.turn();
        }
        maker.place(&block.rows);
    }
    maker.turn();
    maker.done
}

/// How many lines of the song these rows hold. A line that goes on below is
/// still one line. A tablature is as many as it has strings, and names and
/// notes are none, because nobody plays them.
fn lines_played(rows: &[Row]) -> usize {
    let mut count = 0;
    let mut last = None;
    for row in rows {
        match row.kind {
            // The name of a part has the number of its first line, and must
            // not be taken for a piece of that line.
            Kind::Label | Kind::Remark => {}
            Kind::Fixed => count += row.lines(),
            Kind::Sung if last == Some(row.line) => {}
            Kind::Sung => {
                count += 1;
                last = Some(row.line);
            }
        }
    }
    count
}

/// Whether a page may turn between these rows and the ones after them.
fn divides_well(before: &[Row], after: &[Row]) -> bool {
    let (Some(last), Some(next)) = (before.last(), after.first()) else {
        return false;
    };
    let leads_on = matches!(last.kind, Kind::Label | Kind::Remark);
    let one_line = last.kind == Kind::Sung && last.line == next.line;
    !leads_on && !one_line && lines_played(before) >= 2 && lines_played(after) >= 2
}

struct Maker<'a> {
    room: &'a Room,
    done: Vec<Page>,
    page: Page,
    used: i32,
    pieces: usize,
}

impl Maker<'_> {
    /// The height of this page, which is less when it carries the title.
    fn height(&self) -> i32 {
        let header = if self.done.is_empty() {
            self.room.header
        } else {
            0
        };
        self.room.height - self.room.foot - header
    }

    fn row_height(&self, row: &Row) -> i32 {
        let lines = i32::try_from(row.lines()).unwrap_or(i32::MAX);
        lines.saturating_mul(self.room.line) + self.room.gap
    }

    fn rows_height(&self, rows: &[Row]) -> i32 {
        rows.iter().map(|row| self.row_height(row)).sum()
    }

    fn space(&self) -> i32 {
        self.room.natural * i32::from(SECTION_SPACE) / 100
    }

    fn fits(&self, rows: &[Row]) -> bool {
        let space = if self.page.rows.is_empty() {
            0
        } else {
            self.space()
        };
        self.used + space + self.rows_height(rows) <= self.height()
            && self.pieces + rows.iter().map(Row::pieces).sum::<usize>() <= MOST_PIECES
    }

    /// Whether these rows would fit on a page that carries nothing else.
    fn fits_a_page(&self, rows: &[Row]) -> bool {
        self.rows_height(rows) <= self.room.height - self.room.foot
            && rows.iter().map(Row::pieces).sum::<usize>() <= MOST_PIECES
    }

    /// Whether less than a quarter of this page is still bare.
    fn is_nearly_full(&self) -> bool {
        (self.height() - self.used) * 4 < self.room.height - self.room.foot
    }

    /// How many of `rows` to set on this page, where they do not all fit.
    fn cut(&self, rows: &[Row], well: impl Fn(&[Row], &[Row]) -> bool) -> Option<usize> {
        (1..rows.len())
            .rev()
            .find(|at| self.fits(&rows[..*at]) && well(&rows[..*at], &rows[*at..]))
    }

    /// Sets a section, on this page and as many more as it needs.
    fn place(&mut self, section: &[Row]) {
        let mut rest = section;
        while !rest.is_empty() {
            if self.fits(rest) {
                self.add(rest);
                return;
            }
            let whole =
                !self.page.rows.is_empty() && self.is_nearly_full() && self.fits_a_page(rest);
            let mut at = if whole {
                None
            } else {
                self.cut(rest, divides_well)
            };
            if at.is_none() && self.page.rows.is_empty() {
                // A whole page is too short for two lines. Type this large has
                // to be divided where it can be, and one row is always set.
                at = self
                    .cut(rest, |before, _| {
                        before.last().is_some_and(|row| row.kind != Kind::Label)
                    })
                    .or(Some(1));
            }
            let (now, later) = rest.split_at(at.unwrap_or(0));
            self.add(now);
            self.turn();
            rest = later;
        }
    }

    /// Puts rows on this page, with the space of a new section above them
    /// unless they are at the top of it.
    fn add(&mut self, rows: &[Row]) {
        for (index, row) in rows.iter().enumerate() {
            let before = if index > 0 || self.page.rows.is_empty() {
                0
            } else {
                self.used += self.space();
                SECTION_SPACE
            };
            self.used += self.row_height(row);
            self.pieces += row.pieces();
            self.page.rows.push((row.clone(), before));
        }
    }

    fn turn(&mut self) {
        if self.page.rows.is_empty() {
            // An empty page is never turned. A row taller than the page is
            // set where it is rather than looked for room for ever.
            return;
        }
        self.done.push(std::mem::take(&mut self.page));
        self.used = 0;
        self.pieces = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A face where every letter has a width of its own, so that counting
    /// letters gives the wrong answer everywhere.
    struct Uneven;

    impl Ruler for Uneven {
        fn width(&self, text: &str) -> i32 {
            text.chars()
                .map(|letter| match letter {
                    'i' | 'l' | 't' | ' ' | '-' => 5,
                    'm' | 'w' | 'W' | 'M' => 19,
                    _ => 11,
                })
                .sum()
        }
    }

    fn room(width: i32) -> Room {
        Room {
            width,
            height: 400,
            header: 100,
            foot: 40,
            gap: 4,
            line: 20,
            natural: 22,
            columns: 24,
        }
    }

    fn set(text: &str, width: i32) -> Vec<Row> {
        let song = Song::read(text);
        set_song(&song, Shift::new(None, 0), &room(width), &Uneven)
            .into_iter()
            .flat_map(|block| block.rows)
            .collect()
    }

    /// The letters that start at the pixel a chord starts at.
    fn under(row: &Row, chord: usize) -> String {
        let x = row.chords[chord].x;
        for piece in &row.words {
            for (at, _) in piece.text.char_indices() {
                if piece.x + Uneven.width(&piece.text[..at]) == x {
                    return piece.text[at..].to_owned();
                }
            }
        }
        String::new()
    }

    #[test]
    fn each_chord_starts_at_the_pixel_its_syllable_starts_at() {
        let rows = set("[G]Where the [C]swimming ti[D7]lly will [Em]go", 2000);
        assert_eq!(rows.len(), 1);
        for (chord, letters) in ["Where", "swimm", "lly", "go"].iter().enumerate() {
            assert!(
                under(&rows[0], chord).starts_with(letters),
                "chord {chord} is over {:?}",
                under(&rows[0], chord)
            );
        }
    }

    #[test]
    fn chords_that_would_collide_push_the_next_syllable_along_with_a_hyphen() {
        let rows = set("al[Cmaj7]li[F#m7b5]til[G]to", 2000);
        let row = &rows[0];
        for pair in row.chords.windows(2) {
            assert!(pair[1].x >= pair[0].x + pair[0].width + Uneven.width("n"));
        }
        assert!(under(row, 1).starts_with("til"));
        assert!(under(row, 2).starts_with("to"));
        assert!(row.words.iter().any(|piece| piece.text.ends_with('-')));
        for pair in row.words.windows(2) {
            assert!(pair[1].x >= pair[0].x + pair[0].width, "words overlap");
        }
    }

    #[test]
    fn a_long_line_goes_on_below_and_takes_its_chords_with_it() {
        let text = "[G]one two three [C]four five six [D]seven eight nine [G]ten";
        for width in [90, 130, 200, 333] {
            let rows = set(text, width);
            assert!(rows.len() > 1);
            let chords: usize = rows.iter().map(|row| row.chords.len()).sum();
            assert_eq!(chords, 4, "at {width}");
            for row in &rows {
                for piece in row.chords.iter().chain(&row.words) {
                    assert!(piece.x + piece.width <= width, "{piece:?} at {width}");
                }
                assert_eq!(row.line, 0);
            }
            let words: Vec<String> = rows
                .iter()
                .flat_map(|row| row.words.iter())
                .map(|piece| piece.text.trim().to_owned())
                .collect();
            assert_eq!(
                words.join(" "),
                "one two three four five six seven eight nine ten"
            );
        }
    }

    #[test]
    fn a_word_wider_than_the_page_is_cut_and_no_letter_or_chord_is_lost() {
        let rows = set("[G]Mmmmmmmmm[C]mmmmmmmm", 80);
        let words: String = rows
            .iter()
            .flat_map(|row| row.words.iter())
            .map(|piece| piece.text.as_str())
            .collect();
        assert_eq!(words, "Mmmmmmmmmmmmmmmmm");
        assert_eq!(rows.iter().map(|row| row.chords.len()).sum::<usize>(), 2);
        // A page too narrow for one letter still comes to an end.
        assert!(!set("[G]Mm", 3).is_empty());
    }

    #[test]
    fn chords_without_words_and_chords_after_the_last_word_are_kept_in_order() {
        let rows = set("[G][C][D]", 2000);
        let names: Vec<_> = rows[0].chords.iter().map(|chord| &chord.text).collect();
        assert_eq!(names, ["G", "C", "D"]);
        assert!(rows[0].words.is_empty());
        let rows = set("End[G] [C] [D]", 2000);
        assert_eq!(rows[0].chords.len(), 3);
        assert_eq!(rows[0].words.len(), 1);
    }

    fn verses(count: usize, lines: usize) -> String {
        let mut text = String::new();
        for verse in 0..count {
            for line in 0..lines {
                text.push_str(&format!("[G]verse {verse} line {line}\n"));
            }
            text.push('\n');
        }
        text
    }

    fn divided(text: &str) -> Vec<Page> {
        let song = Song::read(text);
        pages(&song, Shift::new(None, 0), &room(400), &Uneven)
    }

    /// The height of what is on a page.
    fn tall(page: &Page, room: &Room) -> i32 {
        page.rows
            .iter()
            .map(|(row, before)| {
                i32::try_from(row.lines()).expect("few lines") * room.line
                    + room.gap
                    + room.natural * i32::from(*before) / 100
            })
            .sum()
    }

    #[test]
    fn a_section_stays_whole_where_that_leaves_little_of_the_page_empty() {
        // Five lines leave 40 of the 260 pixels the first page has.
        let pages = divided(&verses(3, 5));
        assert_eq!(pages[0].rows.len(), 5);
        assert_eq!(pages[1].rows[0].0.line, 5, "a verse starts the page");
    }

    #[test]
    fn a_section_is_divided_where_the_page_would_be_left_a_quarter_empty() {
        // Three lines take 132 of 260 pixels, so a verse of six is divided.
        let text = format!("{}{}", verses(1, 3), verses(1, 6));
        let pages = divided(&text);
        assert!(pages[0].rows.len() > 3, "the first page is filled");
        assert_eq!(pages.iter().map(|page| page.rows.len()).sum::<usize>(), 9);
    }

    #[test]
    fn a_section_with_a_name_is_divided_like_one_without() {
        // The name goes with the first line and is no line of its own, so two
        // lines after it are enough to stand before a page turn.
        let named = "{start_of_verse: Verse}\n[G]one\n[G]two\n[G]three\n[G]four\n{end_of_verse}\n";
        let pages = divided(&format!("{}{named}", verses(1, 3)));
        assert_eq!(pages.len(), 2);
        let after: Vec<usize> = pages[1].rows.iter().map(|(row, _)| row.line).collect();
        assert_eq!(after, [5, 6], "two of the four lines are on the first page");
    }

    #[test]
    fn no_line_is_ever_alone_beside_a_page_turn_and_little_paper_is_wasted() {
        let room = room(400);
        for (first, lines) in [(1, 3), (3, 4), (4, 4), (2, 5), (3, 6), (5, 7), (1, 30)] {
            let text = format!("{}{}", verses(1, first), verses(5, lines));
            let song = Song::read(&text);
            let sections: Vec<std::ops::Range<usize>> = {
                let mut from = 0;
                std::iter::once(first)
                    .chain([lines; 5])
                    .map(|many| {
                        from += many;
                        from - many..from
                    })
                    .collect()
            };
            let pages = pages(&song, Shift::new(None, 0), &room, &Uneven);
            for (index, page) in pages.iter().enumerate() {
                let on: Vec<usize> = page.rows.iter().map(|(row, _)| row.line).collect();
                for section in sections.iter().filter(|section| section.len() > 1) {
                    let here = on.iter().filter(|line| section.contains(line)).count();
                    assert_ne!(here, 1, "page {index} of {first} and {lines}: {on:?}");
                }
                if index + 1 < pages.len() && lines > 3 {
                    let height = room.height - room.foot - if index == 0 { room.header } else { 0 };
                    // A line that would have been alone may add its own height.
                    let bare = height - tall(page, &room) - 3 * (2 * room.line + room.gap);
                    assert!(
                        bare * 4 < room.height,
                        "page {index} of {first} and {lines}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_line_that_goes_on_below_is_not_divided_by_a_page_turn() {
        let long = "[G]one two three four five six seven eight nine [C]ten\n";
        let song = Song::read(&long.repeat(12));
        let pages = pages(&song, Shift::new(None, 0), &room(200), &Uneven);
        assert!(pages.len() > 2);
        for pair in pages.windows(2) {
            let (last, _) = pair[0].rows.last().expect("no page is empty");
            assert_ne!(last.line, pair[1].first_line());
        }
    }

    #[test]
    fn no_page_is_taller_than_the_room_it_has() {
        for (count, lines) in [(1, 40), (3, 5), (9, 2), (2, 9)] {
            let room = room(400);
            for (index, page) in divided(&verses(count, lines)).iter().enumerate() {
                let header = if index == 0 { room.header } else { 0 };
                assert!(tall(page, &room) <= room.height - room.foot - header);
            }
        }
    }

    #[test]
    fn a_part_name_is_never_left_alone_at_the_foot_of_a_page() {
        for before in 1..9 {
            let mut text = verses(1, before);
            text.push_str("[Chorus]\n");
            text.push_str(&verses(1, 30));
            for page in divided(&text) {
                let (last, _) = page.rows.last().expect("no page is empty");
                assert_ne!(last.kind, Kind::Label, "after {before} lines");
            }
        }
    }

    #[test]
    fn a_place_in_the_song_is_found_again_when_the_pages_change() {
        let song = Song::read(&verses(8, 4));
        let small = pages(&song, Shift::new(None, 0), &room(400), &Uneven);
        let mut large = room(400);
        large.line = 40;
        let large = pages(&song, Shift::new(None, 0), &large, &Uneven);
        assert!(large.len() > small.len());
        for page in &small {
            let line = page.first_line();
            let found = &large[page_of(&large, line)];
            assert!(found.rows.iter().any(|(row, _)| row.line == line));
        }
    }

    #[test]
    fn a_grid_keeps_its_bars_in_line_and_folds_at_one() {
        let song = Song::read("{sog}\n| G . | Cmaj7 . | D7 . | G . |\n| C . | G . |\n{eog}");
        let mut wide = room(400);
        wide.columns = 30;
        let blocks = set_song(&song, Shift::new(None, 0), &wide, &Uneven);
        let text = &blocks[0].rows[0].words[0].text;
        assert_eq!(text.lines().count(), 2, "{text}");
        assert!(text.lines().all(|line| line.chars().count() <= 30));
        assert!(text.lines().next().is_some_and(|line| line.ends_with('|')));
        assert!(blocks[0].rows[1].words[0]
            .text
            .starts_with("| C     .     | G"));
    }

    #[test]
    fn a_tab_too_wide_for_the_page_is_cut_at_the_same_column_on_every_string() {
        let strings = ["e|--0--1--|--3--5--7--|", "B|--1--1--|--3--5--7--|"];
        let parts = fold_tab(&strings, 16);
        assert_eq!(parts.len(), 2);
        assert_eq!(parts[0], ["e|--0--1--|", "B|--1--1--|"]);
        assert_eq!(parts[1], ["--3--5--7--|", "--3--5--7--|"]);
        let joined: String = parts.iter().map(|part| part[0].as_str()).collect();
        assert_eq!(joined, strings[0]);
    }
}
