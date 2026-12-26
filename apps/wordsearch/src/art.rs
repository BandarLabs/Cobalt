//! The puzzle drawn: the grid with a ring round each word that has been found,
//! the words under it, the finished page, and the contents the puzzles are
//! chosen from.
//!
//! The runtime's own board stops at eighty-one squares and cannot run a ring
//! round a slanting word, which is the mark everybody makes on a printed one.

// Distances are worked out in small positive numbers, a panel's pixels at
// most.
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_precision_loss
)]

use crate::game::Progress;
use crate::ink::{Canvas, Place, Style, Type, HAIR, INK, PAPER, QUIET};
use crate::puzzles::{Puzzle, SIDE};
use crate::sheet::space;
use kobo_sdk::DisplayMetrics;

/// A pen's line beside the black of the letters it goes round.
const RING: u8 = 80;
/// Letters and rings that have done their work once the puzzle is finished.
const SPENT: u8 = 165;
const SPENT_RING: u8 = 205;
/// A word on the list that has been found, still easy to read.
const STRUCK: u8 = 112;

/// The least a square may be while there is any other room to take, in tenths
/// of a millimetre: a finger's width.
const SQUARE_LEAST: i32 = 70;
/// The most, so that a large reader does not set letters like a poster.
const SQUARE_MOST: i32 = 105;
/// How tall the capitals of the list are at the ordinary text size.
const LIST_CAPITAL: i32 = 21;
/// From one line of the list to the next, at the ordinary text size.
const LIST_LINE: i32 = 43;
/// Clear paper between the grid and the list.
const GAP: i32 = 24;

/// Where everything on the page goes. The grid is one picture and the list
/// under it another.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Plan {
    pub width: i32,
    /// The side of one square.
    pub square: i32,
    pub list_height: i32,
    columns: i32,
    capital: i32,
    line: i32,
}

impl Plan {
    /// Shares a space between the grid and the list.
    ///
    /// The list takes the owner's text size where a square can stay as wide
    /// as a finger, and comes down a step at a time where it cannot. The Word
    /// list page has the same words at their full size.
    pub fn new(metrics: &DisplayMetrics, width: i32, height: i32, puzzle: &Puzzle) -> Self {
        let widest = (width / SIDE as i32).min(metrics.tenth_mm(SQUARE_MOST));
        let least = metrics.tenth_mm(SQUARE_LEAST).min(widest);
        let count = puzzle.words.len() as i32;
        let asked = metrics.text_scale.percent();
        let mut best: Option<Self> = None;
        for scale in (80..=asked.max(80)).rev().step_by(10) {
            let capital = metrics.tenth_mm(LIST_CAPITAL * scale / 100).max(8);
            let line = metrics.tenth_mm(LIST_LINE * scale / 100);
            let letters = Type::new(Style::Book, capital);
            let longest = puzzle
                .words
                .iter()
                .map(|word| letters.width(&word.text))
                .max()
                .unwrap_or(0);
            // Between two columns there is at least the width of a letter.
            let columns = (width / (longest + capital).max(1)).clamp(1, 4);
            let rows = (count + columns - 1) / columns;
            let list_height = rows * line + metrics.tenth_mm(GAP) - space(metrics);
            let square = ((height - list_height - space(metrics)) / SIDE as i32).min(widest);
            let plan = Self {
                width,
                square,
                list_height,
                columns,
                capital,
                line,
            };
            if square >= least {
                return plan;
            }
            if best.as_ref().is_none_or(|best| square > best.square) {
                best = Some(plan);
            }
        }
        best.unwrap_or_else(|| Self::grid_only(height.min(width)))
    }

    /// The grid by itself, for the finished puzzle.
    pub const fn grid_only(side: i32) -> Self {
        Self {
            width: side,
            square: side / SIDE as i32,
            list_height: 0,
            columns: 1,
            capital: 0,
            line: 0,
        }
    }

    /// The square of one letter in the picture of the grid.
    pub fn place(&self, cell: usize) -> Place {
        Place::new(
            (cell % SIDE) as i32 * self.square,
            (cell / SIDE) as i32 * self.square,
            self.square,
            self.square,
        )
    }

    fn centre(&self, cell: usize) -> (f32, f32) {
        let half = self.square as f32 / 2.0;
        let place = self.place(cell);
        (place.left as f32 + half, place.top as f32 + half)
    }
}

/// What the page has to show.
pub struct Page<'a> {
    pub puzzle: &'a Puzzle,
    pub found: &'a [bool],
    /// The first letter chosen, or shown.
    pub mark: Option<usize>,
    /// Everything is found, so the letters left over are what is read.
    pub finished: bool,
}

pub fn grid(plan: &Plan, page: &Page<'_>) -> Canvas {
    let square = plan.square;
    let side = square * SIDE as i32;
    let mut canvas = Canvas::new(side, side);
    let pen = if page.finished {
        (square as f32 / 26.0).max(1.5)
    } else {
        (square as f32 / 17.0).max(2.0)
    };
    for (word, _) in page
        .puzzle
        .words
        .iter()
        .zip(page.found)
        .filter(|(_, f)| **f)
    {
        if let (Some(first), Some(last)) = (word.cells.first(), word.cells.last()) {
            canvas.capsule(
                plan.centre(*first),
                plan.centre(*last),
                square as f32 * 0.42,
                pen,
                if page.finished { SPENT_RING } else { RING },
            );
        }
    }
    if let Some(mark) = page.mark {
        let centre = plan.centre(mark);
        canvas.capsule(centre, centre, square as f32 * 0.45, 0.0, INK);
    }
    let used = page.puzzle.used();
    let capital = square * 48 / 100;
    let mut light = Type::new(Style::Book, capital);
    let mut heavy = Type::new(Style::BookHeavy, capital);
    for (cell, letter) in page.puzzle.grid.iter().enumerate() {
        let (letters, ink) = if page.mark == Some(cell) {
            (&mut heavy, PAPER)
        } else if !page.finished {
            (&mut light, INK)
        } else if used[cell] {
            (&mut light, SPENT)
        } else {
            (&mut heavy, INK)
        };
        letters.centred(&mut canvas, *letter, plan.place(cell), ink);
    }
    canvas
}

/// The words in columns, read down and then across as an index is. The line
/// through a found word runs at the middle of its small letters.
pub fn list(metrics: &DisplayMetrics, plan: &Plan, page: &Page<'_>) -> Canvas {
    let mut canvas = Canvas::new(plan.width, plan.list_height);
    let head = metrics.tenth_mm(GAP) - space(metrics);
    let mut letters = Type::new(Style::Book, plan.capital);
    let count = page.puzzle.words.len() as i32;
    let rows = (count + plan.columns - 1) / plan.columns;
    let column = plan.width / plan.columns;
    for (index, word) in page.puzzle.words.iter().enumerate() {
        let index_in_list = index as i32;
        let left = index_in_list / rows * column;
        let top = head + index_in_list % rows * plan.line;
        if page.found.get(index).copied().unwrap_or(false) {
            letters.write(&mut canvas, &word.text, left, top, STRUCK);
            let weight = (plan.capital / 9).max(2);
            let line = Place::new(
                left - weight,
                top + (plan.capital * 5 / 4 - weight) / 2,
                letters.width(&word.text) + weight * 2,
                weight,
            );
            canvas.bar(line, INK);
        } else {
            letters.write(&mut canvas, &word.text, left, top, INK);
        }
    }
    canvas
}

/// The least room the sentence takes under a finished grid.
pub fn sentence_room(metrics: &DisplayMetrics) -> i32 {
    metrics.tenth_mm(300)
}

/// The sentence the letters left over spell, set as what the puzzle was for.
pub fn sentence(metrics: &DisplayMetrics, (width, height): (i32, i32), puzzle: &Puzzle) -> Canvas {
    let mm = |tenths: i32| metrics.tenth_mm(tenths);
    let mut canvas = Canvas::new(width, height);
    let mut top = mm(16);
    canvas.bar(Place::new(0, top, width, 5), INK);
    canvas.bar(Place::new(0, top + 9, width, 1), INK);
    top += mm(12);

    let source = format!("Checked against Wikipedia, {}", puzzle.source);
    let most = mm(17 * metrics.text_scale.percent().min(130) / 100);
    let mut small = Type::fitted(Style::BookItalic, most, &source, width);
    let foot = small.capital + mm(28);
    let text = puzzle.sentence.replace('\'', "\u{2019}");
    let room = height - top - foot;
    let mut tenths = 40;
    let (mut letters, lines) = loop {
        let letters = Type::new(Style::BookHeavy, mm(tenths));
        let lines = even(&letters, &text, width);
        let tall = lines.len() as i32 * letters.capital * 2;
        if tall + letters.capital <= room || tenths <= 15 {
            break (letters, lines);
        }
        tenths -= 1;
    };
    let line = letters.capital * 2;
    top += (room - lines.len() as i32 * line + line - letters.capital) / 2;
    for words in &lines {
        letters.write_mid(&mut canvas, words, (0, width), top, INK);
        top += line;
    }
    let last = height - foot + mm(6);
    small.write_mid(&mut canvas, &source, (0, width), last, QUIET);
    canvas
}

/// Text in as few lines as it takes, and those as nearly of one length as
/// they come, so that no word is left on a line alone.
fn even(letters: &Type, text: &str, width: i32) -> Vec<String> {
    let whole = letters.wrapped(text, width);
    let mut narrow = width;
    let mut best = whole;
    while narrow > width / 2 {
        narrow -= (width / 40).max(1);
        let lines = letters.wrapped(text, narrow);
        if lines.len() > best.len() {
            break;
        }
        best = lines;
    }
    best
}

/// One line of the contents.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Line {
    /// The puzzle a section opens with, for its name.
    Section(usize),
    Puzzle(usize),
}

/// The list of puzzles set as the contents of a book.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Contents {
    pub width: i32,
    pub height: i32,
    line: i32,
    capital: i32,
    gap: i32,
    /// How many columns stand side by side.
    across: usize,
    /// The columns, each a run of lines from the top.
    columns: Vec<Vec<Line>>,
}

/// The size of what is said at the end of a line of the contents.
const fn end_size(capital: i32) -> i32 {
    capital * 8 / 10
}

/// The longest thing said at the end of a line.
const FULLEST: &str = "10 of 16";

impl Contents {
    pub fn new(metrics: &DisplayMetrics, width: i32, room: i32, puzzles: &[Puzzle]) -> Self {
        let gap = metrics.tenth_mm(50);
        let longest = puzzles
            .iter()
            .map(|puzzle| puzzle.title.as_str())
            .max_by_key(|title| Type::new(Style::Book, 100).width(title))
            .unwrap_or_default();
        // What is said at the end of a line is set a size smaller.
        let widest = |capital: i32| {
            Type::new(Style::Book, capital).width(longest)
                + Type::new(Style::Book, end_size(capital)).width(FULLEST)
                + capital
        };
        let fitted = |most: i32, column: i32| {
            (8..=most)
                .rev()
                .find(|capital| widest(*capital) <= column)
                .unwrap_or(8)
        };
        let scale = metrics.text_scale.percent().min(140);
        let most = metrics.tenth_mm(22 * scale / 100);
        // Two columns to a page, unless the owner's text size would have to
        // come down by more than a quarter for it.
        let half = fitted(most, (width - gap) / 2);
        let (across, capital) = if half * 4 >= most * 3 {
            (2, half)
        } else {
            (1, fitted(most, width))
        };
        let rows = (room / metrics.tenth_mm(86)).max(4);

        let mut columns: Vec<Vec<Line>> = vec![Vec::new()];
        let mut section = "";
        for (index, puzzle) in puzzles.iter().enumerate() {
            let used = columns.last().map_or(0, Vec::len) as i32;
            let opens = puzzle.section != section;
            section = &puzzle.section;
            // A heading is not left at the foot with nothing under it.
            if used + if opens { 3 } else { 1 } > rows && used > 0 {
                columns.push(Vec::new());
            }
            if let Some(column) = columns.last_mut() {
                if opens {
                    column.push(Line::Section(index));
                }
                column.push(Line::Puzzle(index));
            }
        }
        Self {
            width,
            height: room,
            line: room / rows,
            capital,
            gap,
            across,
            columns,
        }
    }

    pub fn pages(&self) -> usize {
        self.columns.len().div_ceil(self.across)
    }

    /// The page one puzzle is on.
    pub fn page_of(&self, puzzle: usize) -> usize {
        self.columns
            .iter()
            .position(|column| column.contains(&Line::Puzzle(puzzle)))
            .unwrap_or(0)
            / self.across
    }

    /// The lines of a page and where they stand.
    pub fn lines(&self, page: usize) -> Vec<(Line, Place)> {
        let across = self.across as i32;
        let column = (self.width - self.gap * (across - 1)) / across;
        self.columns
            .iter()
            .skip(page * self.across)
            .take(self.across)
            .enumerate()
            .flat_map(|(across, lines)| {
                lines.iter().enumerate().map(move |(down, line)| {
                    let left = across as i32 * (column + self.gap);
                    let top = down as i32 * self.line;
                    (*line, Place::new(left, top, column, self.line))
                })
            })
            .collect()
    }

    pub fn draw(&self, puzzles: &[Puzzle], games: &[Progress], page: usize) -> Canvas {
        let mut canvas = Canvas::new(self.width, self.height);
        let mut book = Type::new(Style::Book, self.capital);
        let mut heavy = Type::new(Style::BookHeavy, self.capital);
        let mut small = Type::new(Style::Book, end_size(self.capital));
        for (line, place) in self.lines(page) {
            let rule = place.foot() - 4;
            let top = rule - self.capital * 17 / 10;
            match line {
                Line::Section(index) => {
                    let section = &puzzles[index].section;
                    heavy.write(&mut canvas, section, place.left, top, INK);
                    canvas.bar(Place::new(place.left, rule - 1, place.width, 3), INK);
                }
                Line::Puzzle(index) => {
                    let (puzzle, game) = (&puzzles[index], &games[index]);
                    let count = puzzle.words.len();
                    let solved = game.solved() || game.solved_once;
                    let had = if solved { count } else { game.count() };
                    let title = puzzle.title.replace('\'', "\u{2019}");
                    book.write(&mut canvas, &title, place.left, top, INK);
                    let words = if solved {
                        format!("All {count}")
                    } else if had > 0 {
                        format!("{had} of {count}")
                    } else {
                        count.to_string()
                    };
                    let level = top + self.capital - small.capital;
                    small.write_to(&mut canvas, &words, place.right(), level, QUIET);
                    canvas.bar(Place::new(place.left, rule, place.width, 1), HAIR);
                    let done = place.width * had as i32 / count.max(1) as i32;
                    canvas.bar(Place::new(place.left, rule - 2, done, 5), INK);
                }
            }
        }
        canvas
    }
}

#[cfg(test)]
#[allow(clippy::cast_sign_loss)]
mod tests {
    use super::*;
    use crate::puzzles::all;
    use kobo_sdk::{TextScale, CLARA_BW_METRICS};

    fn metrics(scale: TextScale) -> DisplayMetrics {
        DisplayMetrics {
            text_scale: scale,
            ..CLARA_BW_METRICS
        }
    }

    #[test]
    fn every_list_fits_its_picture_and_no_word_runs_into_the_next() {
        for scale in TextScale::STEPS {
            let metrics = metrics(scale);
            let width = metrics.content_width();
            for puzzle in all() {
                let plan = Plan::new(&metrics, width, metrics.tenth_mm(970), puzzle);
                let rows = (puzzle.words.len() as i32 + plan.columns - 1) / plan.columns;
                assert!(
                    plan.square * SIDE as i32 + space(&metrics) + plan.list_height
                        <= metrics.tenth_mm(970),
                    "{}",
                    puzzle.id
                );
                assert!(rows * plan.line <= plan.list_height);
                let letters = Type::new(Style::Book, plan.capital);
                for word in &puzzle.words {
                    let width = letters.width(&word.text);
                    assert!(
                        width + plan.capital / 2 <= plan.width / plan.columns,
                        "{}: {} at {scale:?}",
                        puzzle.id,
                        word.text
                    );
                }
            }
        }
    }

    #[test]
    fn a_square_is_as_wide_as_a_finger_at_the_ordinary_text_size() {
        let metrics = metrics(TextScale::Default);
        for puzzle in all() {
            let plan = Plan::new(
                &metrics,
                metrics.content_width(),
                metrics.tenth_mm(970),
                puzzle,
            );
            assert!(
                plan.square >= metrics.touch_target_minimum(),
                "{}: {}",
                puzzle.id,
                plan.square
            );
        }
    }

    #[test]
    fn a_ring_goes_round_a_word_and_leaves_its_letters_alone() {
        let puzzle = &all()[0];
        let metrics = metrics(TextScale::Default);
        let plan = Plan::new(
            &metrics,
            metrics.content_width(),
            metrics.tenth_mm(970),
            puzzle,
        );
        let mut found = vec![false; puzzle.words.len()];
        let page = |found: &[bool]| {
            grid(
                &plan,
                &Page {
                    puzzle,
                    found,
                    mark: None,
                    finished: false,
                },
            )
        };
        let before = page(&found);
        found[0] = true;
        let after = page(&found);
        assert_eq!(before.pixels.len(), before.width * before.height);
        let darker = before
            .pixels
            .iter()
            .zip(&after.pixels)
            .filter(|(before, after)| after < before)
            .count();
        assert!(darker > 500, "the ring is not drawn: {darker}");
        let centre = plan.centre(puzzle.words[0].cells[0]);
        let at = centre.1 as usize * before.width + centre.0 as usize;
        assert_eq!(before.pixels[at], after.pixels[at]);
    }

    #[test]
    fn a_finished_grid_leaves_only_the_spare_letters_dark() {
        let puzzle = &all()[0];
        let plan = Plan::grid_only(990);
        let found = vec![true; puzzle.words.len()];
        let canvas = grid(
            &plan,
            &Page {
                puzzle,
                found: &found,
                mark: None,
                finished: true,
            },
        );
        let used = puzzle.used();
        let darkest = |cell: usize| {
            let square = plan.square as usize;
            let (left, top) = (cell % SIDE * square, cell / SIDE * square);
            (top + square / 5..top + square * 4 / 5)
                .flat_map(|y| (left + square / 5..left + square * 4 / 5).map(move |x| (x, y)))
                .map(|(x, y)| canvas.pixels[y * canvas.width + x])
                .min()
                .unwrap()
        };
        for (cell, used) in used.iter().enumerate() {
            assert_eq!(darkest(cell) < 40, !used, "square {cell}");
        }
    }

    #[test]
    fn the_contents_have_every_puzzle_once_and_no_heading_at_a_foot() {
        for scale in TextScale::STEPS {
            let metrics = metrics(scale);
            let width = metrics.content_width();
            let contents = Contents::new(&metrics, width, metrics.tenth_mm(940), all());
            let mut next = 0;
            for column in &contents.columns {
                assert!(matches!(column.last(), Some(Line::Puzzle(_))));
                for line in column {
                    if let Line::Puzzle(index) = line {
                        assert_eq!(*index, next);
                        next += 1;
                    }
                }
            }
            assert_eq!(next, all().len());
            for (_, place) in contents.lines(0) {
                assert!(place.foot() <= contents.height);
                assert!(place.height >= metrics.tenth_mm(80));
            }
        }
    }

    #[test]
    fn the_sentence_is_set_in_lines_of_nearly_one_length() {
        let letters = Type::new(Style::BookHeavy, 40);
        for puzzle in all() {
            let lines = even(&letters, &puzzle.sentence, 960);
            assert_eq!(lines.join(" "), puzzle.sentence);
            assert_eq!(lines.len(), letters.wrapped(&puzzle.sentence, 960).len());
        }
    }
}
