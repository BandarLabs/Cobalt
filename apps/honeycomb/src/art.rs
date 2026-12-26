//! What the pages of both ways to play share: how a word stands on the page,
//! the finished puzzle, and the page the puzzles are chosen from.

// Distances are worked out in small numbers, a panel's pixels at most.
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_precision_loss
)]

use super::comb::{self, Comb};
use super::game::{Game, Progress, Puzzle, Way, LETTERS};
use super::ink::{Canvas, Place, Style, Type, HAIR, INK, QUIET};
use super::stick;
use kobo_sdk::DisplayMetrics;

/// A word to find, as the playing page has it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Entry {
    /// Still to be found, with nothing said about it.
    Line,
    /// Still to be found: its first letter and how long it is.
    Hint(char, usize),
    Found(String),
    /// The one that has just gone in.
    New(String),
    /// Filled in for the player.
    Shown(String),
}

/// Every word of a puzzle as the page has it. Squares show how long each word
/// is, so there every word has its own from the start, by length and then
/// alphabet. On ruled lines the ones found stand together in alphabetical
/// order, until first letters are asked for: then each waits in its own place,
/// which says a little more.
pub fn entries(
    puzzle: &Puzzle,
    progress: &Progress,
    hints: bool,
    newest: Option<usize>,
) -> Vec<Entry> {
    let mut order: Vec<usize> = (0..puzzle.needed.len()).collect();
    if puzzle.way == Way::Middle {
        order.sort_unstable_by_key(|&index| {
            let waiting = !hints && !progress.has(index);
            (waiting, puzzle.needed[index])
        });
    }
    order
        .into_iter()
        .map(|index| {
            let word = puzzle.needed[index];
            if progress.shown.contains(&index) {
                Entry::Shown(word.to_owned())
            } else if newest == Some(index) {
                Entry::New(word.to_owned())
            } else if progress.has(index) {
                Entry::Found(word.to_owned())
            } else if hints {
                Entry::Hint(word.chars().next().unwrap_or('?'), word.len())
            } else {
                Entry::Line
            }
        })
        .collect()
}

/// Columns of ruled lines, read down and then across as an index is.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Ruled {
    pub place: Place,
    pub columns: i32,
    pub rows: i32,
    pub line: i32,
    pub capital: i32,
}

impl Ruled {
    pub fn draw(self, canvas: &mut Canvas, entries: &[Entry], whole: impl Fn(&str) -> bool) {
        let mut book = Type::new(Style::Book, self.capital);
        let mut heavy = Type::new(Style::BookHeavy, self.capital);
        let mut italic = Type::new(Style::BookItalic, self.capital);
        let gap = self.capital;
        let column = (self.place.width + gap) / self.columns;
        for (index, entry) in entries.iter().enumerate() {
            let index = index as i32;
            let left = self.place.left + index / self.rows * column;
            let top =
                self.place.top + index % self.rows * self.line + (self.line - self.capital) / 2;
            let right = left + column - gap;
            canvas.bar(
                Place::new(left, top + self.capital * 3 / 2, right - left, 1),
                HAIR,
            );
            match entry {
                Entry::Line => {}
                Entry::Hint(first, count) => {
                    book.write(canvas, &first.to_string(), left, top, QUIET);
                    book.write_to(canvas, &count.to_string(), right, top, QUIET);
                }
                Entry::Found(word) if !whole(word) => book.write(canvas, word, left, top, INK),
                Entry::Found(word) | Entry::New(word) => heavy.write(canvas, word, left, top, INK),
                Entry::Shown(word) => italic.write(canvas, word, left, top, INK),
            }
        }
    }
}

/// How the playing page is shared out, which is settled once for a puzzle, a
/// panel and a text size: nothing moves when a word is found.
#[derive(Clone, Debug, PartialEq)]
pub enum Plan {
    Middle(comb::Plan),
    Once(stick::Plan),
}

impl Plan {
    pub fn new(metrics: &DisplayMetrics, width: i32, room: i32, puzzle: &Puzzle) -> Self {
        match puzzle.way {
            Way::Middle => Self::Middle(comb::Plan::new(metrics, width, room, puzzle)),
            Way::Once => Self::Once(stick::Plan::new(metrics, width, room, puzzle)),
        }
    }

    /// The words to find, found or not.
    pub fn words(&self, entries: &[Entry]) -> Canvas {
        match self {
            Self::Middle(plan) => plan.words(entries),
            Self::Once(plan) => plan.words(entries),
        }
    }

    /// The word in hand and the letters it is made from.
    pub fn hand(&self, game: &Game) -> Canvas {
        match self {
            Self::Middle(plan) => plan.hand(game),
            Self::Once(plan) => plan.hand(game),
        }
    }

    /// Where each letter is tapped, by its place in the row.
    pub fn letters(&self) -> [Place; LETTERS] {
        match self {
            Self::Middle(plan) => plan.comb.keys(),
            Self::Once(plan) => std::array::from_fn(|place| plan.tile(place)),
        }
    }

    /// Where the letters of the word are tapped to take them out of it. Over
    /// the comb the word is written as a word, too close to tap apart.
    pub fn set(&self, game: &Game) -> Vec<Place> {
        match self {
            Self::Middle(_) => Vec::new(),
            Self::Once(plan) => (0..game.typed.len())
                .map(|position| plan.letter(position))
                .collect(),
        }
    }
}

/// The finished puzzle: what it was, how it went, and every word.
pub fn finished(
    metrics: &DisplayMetrics,
    (width, height): (i32, i32),
    puzzle: &Puzzle,
    progress: &Progress,
) -> Canvas {
    let mut canvas = Canvas::new(width, height);
    let mm = |tenths: i32| metrics.tenth_mm(tenths);
    let mut top = match puzzle.way {
        Way::Middle => comb::heading(&mut canvas, metrics, puzzle),
        Way::Once => stick::heading(&mut canvas, metrics, puzzle),
    };
    let head = if progress.shown.is_empty() {
        format!("All {} words", puzzle.needed.len())
    } else {
        format!("{} words", puzzle.needed.len())
    };
    let mut display = Type::new(Style::BookHeavy, mm(48));
    display.write_mid(&mut canvas, &head, (0, width), top, INK);
    top += display.capital + mm(36);
    let mut parts = Vec::new();
    if !progress.shown.is_empty() {
        parts.push(format!("{} found", progress.found.len()));
        parts.push(format!("{} shown", progress.shown.len()));
    }
    if progress.extra() > 0 {
        parts.push(format!("{} extra", progress.extra()));
    }
    let scale = metrics.text_scale.percent().min(130);
    if !parts.is_empty() {
        let mut italic = Type::new(Style::BookItalic, mm(22 * scale / 100));
        italic.write_mid(&mut canvas, &parts.join(", "), (0, width), top, INK);
        top += italic.capital + mm(30);
    }
    canvas.bar(Place::new(0, top, width, 5), INK);
    canvas.bar(Place::new(0, top + 9, width, 1), INK);
    top += mm(22);

    // What was found over and above stands at the foot.
    let small = Type::new(Style::Book, mm(19 * scale / 100));
    let mut others: Vec<&str> = progress
        .others
        .iter()
        .map(|&at| puzzle.others[at])
        .collect();
    others.sort_unstable();
    let mut notes = Vec::new();
    if !others.is_empty() {
        notes = small.wrapped(&format!("Extra words: {}.", others.join(", ")), width);
        if notes.len() > 3 {
            notes.truncate(3);
            let kept = notes[2].trim_end_matches(',').to_owned();
            notes[2] = small.clipped(&format!("{kept} and more and more"), width);
        }
    }
    let leading = small.capital * 9 / 4;
    let foot = if notes.is_empty() {
        0
    } else {
        notes.len() as i32 * leading + mm(24)
    };
    let entries = entries(puzzle, progress, false, None);
    let count = entries.len() as i32;
    let columns = 3;
    let rows = (count + columns - 1) / columns;
    let line = ((height - top - foot) / rows).min(mm(84));
    let longest = puzzle.needed.iter().max_by_key(|word| small.width(word));
    let capital = Type::fitted(
        Style::BookHeavy,
        mm(23 * scale / 100).min((line - mm(12)) * 10 / 17),
        longest.copied().unwrap_or_default(),
        width / columns - mm(24),
    )
    .capital;
    Ruled {
        place: Place::new(0, top, width, rows * line),
        columns,
        rows,
        line,
        capital,
    }
    .draw(&mut canvas, &entries, |word| puzzle.whole(word));
    let mut small = small;
    for (row, note) in notes.iter().enumerate() {
        let top = height - foot + mm(24) + row as i32 * leading;
        small.write(&mut canvas, note, 0, top, INK);
    }
    canvas
}

/// The page puzzles are chosen from: the letters of each, laid as they are in
/// its game, with a line under them that fills as its words are found.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Shelf {
    way: Way,
    pub width: i32,
    pub height: i32,
    columns: i32,
    rows: i32,
    pub count: usize,
}

impl Shelf {
    pub fn new(metrics: &DisplayMetrics, width: i32, room: i32, way: Way) -> Self {
        // How wide a puzzle is, and the least and the most it takes down the
        // page.
        let (wide, least, most) = match way {
            Way::Middle => (190, 180, 210),
            Way::Once => (250, 106, 130),
        };
        let columns = (width / metrics.tenth_mm(wide)).max(1);
        let rows = (room / metrics.tenth_mm(least)).max(1);
        Self {
            way,
            width,
            height: room.min(rows * metrics.tenth_mm(most)),
            columns,
            rows,
            count: usize::try_from(columns * rows).unwrap_or(1),
        }
    }

    pub fn place(&self, slot: usize) -> Place {
        let slot = slot as i32;
        let (wide, tall) = (self.width / self.columns, self.height / self.rows);
        Place::new(
            slot % self.columns * wide,
            slot / self.columns * tall,
            wide,
            tall,
        )
    }

    pub fn draw(
        &self,
        metrics: &DisplayMetrics,
        game: &Game,
        puzzles: &[Puzzle],
        first: usize,
    ) -> Canvas {
        let mm = |tenths: i32| metrics.tenth_mm(tenths);
        let mut canvas = Canvas::new(self.width, self.height);
        let capital = mm(17);
        let mut number = Type::new(Style::BookHeavy, capital);
        let mut quiet = Type::new(Style::Book, capital);
        // The outer columns stand on the margins, so the clear paper is
        // between them.
        let gap = mm(match self.way {
            Way::Middle => 26,
            Way::Once => 30,
        });
        let column = (self.width + gap) / self.columns;
        let tall = self.height / self.rows;
        let count = LETTERS as i32;
        let square = ((column - gap - 2) / count).min(tall - mm(66));
        // The line under the letters: how far down it is and how long.
        let (line, long) = match self.way {
            Way::Middle => (tall - capital - mm(37), column - gap),
            Way::Once => (square + mm(19), square * count + 2),
        };
        let side =
            ((line - mm(14)) as f32 / 5.0).min((self.width / self.columns) as f32 * 0.84 / 5.2);
        let small = |left: i32, top: i32| Comb {
            centre: (
                left as f32 + long as f32 / 2.0,
                (top + line - mm(14)) as f32 - side * 2.5,
            ),
            side,
        };
        let mut letters = Type::new(
            Style::BookHeavy,
            match self.way {
                Way::Middle => small(0, 0).capital(),
                Way::Once => square * 52 / 100,
            },
        );
        for (slot, index) in (first..puzzles.len().min(first + self.count)).enumerate() {
            let top = self.place(slot).top;
            let left = slot as i32 % self.columns * column;
            let (puzzle, progress) = (&puzzles[index], &game.progress[index]);
            let order = if index == game.puzzle {
                game.order.as_str()
            } else {
                puzzle.letters
            };
            match self.way {
                Way::Middle => small(left, top).draw(&mut canvas, &mut letters, order),
                Way::Once => {
                    let place = Place::new(left, top + mm(8), long, square);
                    stick::strip(&mut canvas, &mut letters, order, place);
                }
            }
            let (line, label) = (top + line, top + line + mm(13));
            let (had, count) = (
                (progress.found.len() + progress.shown.len()) as i32,
                puzzle.needed.len() as i32,
            );
            canvas.bar(Place::new(left, line, long, 1), HAIR);
            canvas.bar(
                Place::new(left, line - 2, long * had / count.max(1), 5),
                INK,
            );
            number.write(&mut canvas, &(index + 1).to_string(), left, label, INK);
            let words = if had == 0 {
                format!("{count} words")
            } else if had == count {
                format!("All {count}")
            } else {
                format!("{had} of {count}")
            };
            quiet.write_to(&mut canvas, &words, left + long, label, QUIET);
        }
        canvas
    }
}
