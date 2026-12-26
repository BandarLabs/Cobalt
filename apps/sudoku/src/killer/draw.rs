//! The board, its digit keys and the small boards of the list, as they are
//! printed on the panel.
//!
//! Every measure is a share of the square, so the board looks the same at any
//! size. The three kinds of line are kept apart by weight and tone: the boxes
//! are the only black ones, the cages are fine dark dashes, and the grid is a
//! grey hairline that gives way to both.
use super::canvas::{Area, Canvas, INK, PAPER};
use super::game::{bit, digits_in, same_box, Puzzle};
use super::lettering::{Face, Lettering, Stand};
use super::sheet::{Entry, SheetPlan};
use super::tint;
use crate::grid::{cell_name, digit_name, CELLS};
use kobo_sdk::{action_id, PictureLink};

/// Squares in the row, column and box of the chosen one.
const NEAR: u8 = 238;
/// Squares in its cage, and the squares a step rests on.
const CAGE: u8 = 221;
/// Squares that hold the digit being looked at.
const SAME: u8 = 187;
/// The ground of a key, the same as the runtime's own under the classic board.
const KEY: u8 = 232;
/// The hairline between two squares.
const HAIR: u8 = 170;
/// The dashes round a cage.
const DASH: u8 = 85;
/// A key whose nine digits are all on the board.
const SPENT: u8 = 160;

pub fn puzzle_name(puzzle: usize) -> String {
    format!("puzzle-{puzzle}")
}

/// The cage each square is in, for [`tint::map`].
pub fn regions(puzzle: &Puzzle) -> &[usize] {
    &puzzle.cage_of
}

/// How many squares a board has along each side, for [`tint::map`].
#[cfg(test)]
pub const fn squares(_puzzle: &Puzzle) -> usize {
    9
}

/// What to draw on a puzzle's grid. It is kept beside the picture it made, so
/// that a tap which changes nothing on the board sends no picture.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct BoardArt {
    pub puzzle: usize,
    /// How wide a square is.
    pub cell: i32,
    pub digits: Vec<u8>,
    pub notes: Vec<u16>,
    pub selected: Option<usize>,
    /// The digit to pick out wherever it stands.
    pub same: Option<u8>,
    /// Digits to strike through, once the player has asked for mistakes.
    pub wrong: Vec<usize>,
    /// For a step: the squares it rests on, the squares it is about, and the
    /// digits it takes out of them.
    pub because: Vec<usize>,
    pub target: Vec<usize>,
    pub struck: Vec<(usize, u16)>,
}

fn heavy(cell: i32) -> i32 {
    (cell / 22).max(3)
}

/// The width and height of a board with squares this size, frame included.
pub fn side(cell: i32) -> i32 {
    cell * 9 + heavy(cell) * 2
}

/// The largest square whose board fits a space this wide and this tall.
pub fn largest(space: i32) -> i32 {
    (1..=space / 9)
        .rev()
        .find(|&cell| side(cell) <= space)
        .unwrap_or(1)
}

/// The column and row of a square.
fn place(cell: usize) -> (i32, i32) {
    (
        i32::try_from(cell % 9).unwrap_or(0),
        i32::try_from(cell / 9).unwrap_or(0),
    )
}

fn area(square: usize, cell: i32) -> Area {
    let (column, row) = place(square);
    let margin = heavy(cell);
    Area::new(margin + column * cell, margin + row * cell, cell, cell)
}

fn pixels(value: i32) -> u32 {
    u32::try_from(value).unwrap_or(0)
}

/// Where a finger lands for each square, in the picture's own pixels.
pub fn links(cell: i32) -> Vec<PictureLink> {
    (0..CELLS)
        .map(|square| {
            let at = area(square, cell);
            PictureLink {
                action: action_id(&cell_name(square)),
                x: pixels(at.x),
                y: pixels(at.y),
                width: pixels(cell),
                height: pixels(cell),
            }
        })
        .collect()
}

impl BoardArt {
    /// Whether this is a page of an explanation, which has its own shading.
    fn explains(&self) -> bool {
        !self.target.is_empty()
    }

    fn tone(&self, puzzle: &Puzzle, square: usize) -> u8 {
        if self.explains() {
            return if self.because.contains(&square) {
                CAGE
            } else {
                PAPER
            };
        }
        if self.selected == Some(square) {
            return INK;
        }
        if self.same.is_some_and(|digit| self.digits[square] == digit) {
            return SAME;
        }
        let Some(chosen) = self.selected else {
            return PAPER;
        };
        if puzzle.cage_of[chosen] == puzzle.cage_of[square] {
            CAGE
        } else if chosen / 9 == square / 9 || chosen % 9 == square % 9 || same_box(chosen, square) {
            NEAR
        } else {
            PAPER
        }
    }

    /// What a square is written in: paper on the chosen one, ink on the rest.
    fn ink(&self, square: usize) -> u8 {
        if !self.explains() && self.selected == Some(square) {
            PAPER
        } else {
            INK
        }
    }

    pub fn draw(&self, puzzle: &Puzzle, letters: &mut Lettering) -> Canvas {
        let cell = self.cell;
        let whole = side(cell);
        let mut canvas = Canvas::new(whole, whole);
        for square in 0..CELLS {
            canvas.fill(area(square, cell), self.tone(puzzle, square));
        }
        rule(&mut canvas, cell);
        for square in 0..CELLS {
            self.cage_lines(&mut canvas, puzzle, square, letters);
            self.contents(&mut canvas, square, letters);
        }
        for &square in &self.target {
            canvas.frame(area(square, cell), heavy(cell), INK);
        }
        canvas
    }

    /// This square's part of its cage's outline, and the sum in the first
    /// square of the cage.
    fn cage_lines(
        &self,
        canvas: &mut Canvas,
        puzzle: &Puzzle,
        square: usize,
        letters: &mut Lettering,
    ) {
        let cell = self.cell;
        let at = area(square, cell);
        let ink = self.ink(square);
        let tone = if ink == INK { DASH } else { PAPER };
        let cage = puzzle.cage(square);
        // Whether the square this many steps away is in the same cage.
        let joins = |across: i32, down: i32| {
            let (column, row) = place(square);
            let (column, row) = (column + across, row + down);
            (0..9).contains(&column)
                && (0..9).contains(&row)
                && usize::try_from(row * 9 + column).is_ok_and(|other| cage.cells.contains(&other))
        };
        let (up, down) = (joins(0, -1), joins(0, 1));
        let (left, right) = (joins(-1, 0), joins(1, 0));
        let inset = cell * 3 / 40 + 1;
        let weight = (cell / 50).max(1);
        let dashes = Dashes::new(cell);
        let end = |joined: bool, open: i32, closed: i32| if joined { open } else { closed };
        let (west, east) = (end(left, 0, inset), end(right, cell, cell - inset));
        let (north, south) = (end(up, 0, inset), end(down, cell, cell - inset));

        let first = cage.cells.first() == Some(&square);
        let (mut top_from, mut left_from) = (west, north);
        if first {
            // The sum stands where the corner would be, with the outline kept
            // clear of it on both sides.
            let sum = cage.sum.to_string();
            let cap = cell / 5;
            let clear = (cell / 18).max(3);
            let written = (at.x + inset - 1, at.y + inset + cap - 1, Stand::Left);
            letters.set(canvas, (Face::Plain, cap), &sum, written, ink);
            top_from = inset + letters.width(Face::Plain, cap, &sum) + clear;
            left_from = inset + cap + clear;
        }
        let far = cell - inset - weight;
        for step in 0..cell {
            if !up && dashes.inked(step, top_from, east, (!left && !first, !right)) {
                canvas.fill(Area::new(at.x + step, at.y + inset, 1, weight), tone);
            }
            if !down && dashes.inked(step, west, east, (!left, !right)) {
                canvas.fill(Area::new(at.x + step, at.y + far, 1, weight), tone);
            }
            if !left && dashes.inked(step, left_from, south, (!up && !first, !down)) {
                canvas.fill(Area::new(at.x + inset, at.y + step, weight, 1), tone);
            }
            if !right && dashes.inked(step, north, south, (!up, !down)) {
                canvas.fill(Area::new(at.x + far, at.y + step, weight, 1), tone);
            }
        }
        // Where a cage bends round a square that is not in it, two of its
        // squares end their lines at this one, and a small corner here joins
        // them.
        for (across, below, joined) in [
            (-1, -1, up && left),
            (1, -1, up && right),
            (-1, 1, down && left),
            (1, 1, down && right),
        ] {
            if joined && !joins(across, below) {
                let size = inset + weight;
                let (from_x, line_x) = if across < 0 { (0, inset) } else { (far, far) };
                let (from_y, line_y) = if below < 0 { (0, inset) } else { (far, far) };
                canvas.fill(Area::new(at.x + from_x, at.y + line_y, size, weight), tone);
                canvas.fill(Area::new(at.x + line_x, at.y + from_y, weight, size), tone);
            }
        }
    }

    /// The digit or the notes in a square.
    fn contents(&self, canvas: &mut Canvas, square: usize, letters: &mut Lettering) {
        let cell = self.cell;
        let at = area(square, cell);
        let ink = self.ink(square);
        let digit = self.digits[square];
        // A slanting stroke through whatever stands on a baseline.
        let slash = |canvas: &mut Canvas, (x, baseline): (i32, i32), cap: i32, weight: i32| {
            let (reach, over) = (cap * 5 / 8, cap / 5);
            canvas.stroke(
                ((x - reach) * 8, (baseline + over) * 8),
                ((x + reach) * 8, (baseline - cap - over) * 8),
                weight * 8,
                ink,
            );
        };
        if digit != 0 {
            let cap = cell * 46 / 100;
            // Left of the middle is the sum, so a digit stands a little right.
            let foot = (at.x + cell * 52 / 100, at.y + cell * 80 / 100);
            letters.figure(canvas, (Face::Book, cap), figure(digit), foot, ink);
            if self.wrong.contains(&square) {
                slash(canvas, foot, cap, (cell / 32).max(2));
            }
            return;
        }
        let struck = self
            .struck
            .iter()
            .find(|(at, _)| *at == square)
            .map_or(0, |&(_, bits)| bits);
        let cap = cell * 31 / 200;
        for note in digits_in(self.notes[square] | struck) {
            // Each note keeps its own place in the square whatever else is
            // there, so a digit is found by where it is before it is read.
            let across = i32::from((note - 1) % 3);
            let down = i32::from((note - 1) / 3);
            let foot = (
                at.x + cell * (27 + 23 * across) / 100,
                at.y + cell * (95 + 39 * down) / 200,
            );
            let face = if self.same == Some(note) {
                Face::Bold
            } else {
                Face::Plain
            };
            letters.figure(canvas, (face, cap), figure(note), foot, ink);
            if struck & bit(note) != 0 {
                slash(canvas, foot, cap, 1);
            }
        }
    }
}

fn figure(digit: u8) -> char {
    char::from(b'0' + digit.min(9))
}

/// The grid itself: hairlines between squares, black lines round the boxes.
fn rule(canvas: &mut Canvas, cell: i32) {
    let margin = heavy(cell);
    let whole = side(cell);
    let thin = (cell / 90).max(1);
    for line in (1..9).filter(|line| line % 3 != 0) {
        let at = margin + line * cell - thin / 2;
        canvas.fill(Area::new(at, margin, thin, cell * 9), HAIR);
        canvas.fill(Area::new(margin, at, cell * 9, thin), HAIR);
    }
    for line in [3, 6] {
        let at = margin + line * cell - margin / 2;
        canvas.fill(Area::new(at, 0, margin, whole), INK);
        canvas.fill(Area::new(0, at, whole, margin), INK);
    }
    canvas.frame(Area::new(0, 0, whole, whole), margin, INK);
}

/// Dashes that run on from one square to the next.
///
/// The square is divided into whole dashes and gaps, with half a gap at each
/// end, so two squares of a cage meet in an ordinary gap. A run that ends in
/// a corner is solid there, because a corner that falls in a gap leaves the
/// eye to guess which way the cage turns.
struct Dashes {
    cell: i32,
    count: i32,
    reach: i32,
}

impl Dashes {
    const fn new(cell: i32) -> Self {
        Self {
            cell,
            count: 7,
            reach: cell / 14,
        }
    }
    fn inked(&self, at: i32, from: i32, to: i32, corners: (bool, bool)) -> bool {
        if at < from || at >= to {
            return false;
        }
        if (corners.0 && at < from + self.reach) || (corners.1 && at >= to - self.reach) {
            return true;
        }
        matches!(at * self.count * 4 / self.cell % 4, 1 | 2)
    }
}

/// The nine digits to write with, each over how many of it are still to come.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct KeysArt {
    pub size: (i32, i32),
    /// The room between two keys, and how round their corners are.
    pub gap: i32,
    pub corner: i32,
    /// How tall a digit is at the most.
    pub cap: i32,
    /// How tall the small count under a digit is.
    pub small: i32,
    pub left: [usize; 9],
    /// Whether the keys write notes, which they show by being drawn as notes.
    pub pencil: bool,
    /// The digits noted in the chosen square, or the one being looked at.
    pub marked: u16,
}

/// The share of the strip each key has, room beside it included, so a finger
/// that lands between two keys still writes a digit.
fn key_slot((width, height): (i32, i32), key: usize) -> Area {
    let edge = |at: usize| i32::try_from(at).unwrap_or(0) * width / 9;
    Area::new(edge(key), 0, edge(key + 1) - edge(key), height)
}

pub fn key_links(size: (i32, i32)) -> Vec<PictureLink> {
    (1..=9)
        .zip(0..)
        .map(|(digit, key)| {
            let slot = key_slot(size, key);
            PictureLink {
                action: action_id(&digit_name(digit)),
                x: pixels(slot.x),
                y: 0,
                width: pixels(slot.width),
                height: pixels(slot.height),
            }
        })
        .collect()
}

impl KeysArt {
    /// The keys look like the ones under the classic board, which the runtime
    /// draws, with the count of what is left added under each digit.
    pub fn draw(&self, letters: &mut Lettering) -> Canvas {
        let (width, height) = self.size;
        let mut canvas = Canvas::new(width, height);
        let small = self.small.min(height / 6);
        // The digit and its count stand together in the middle of the key.
        let cap = self.cap.min(height * 40 / 100).min(width / 18);
        let apart = height * 13 / 100;
        let head = (height - cap - apart - small) / 2;
        for (digit, key) in (1..=9).zip(0..) {
            let slot = key_slot(self.size, key);
            // The first and last keys reach the edges of the board.
            let left_in = if key == 0 { 0 } else { self.gap / 2 };
            let right_in = if key == 8 { 0 } else { self.gap - self.gap / 2 };
            let face = Area::new(
                slot.x + left_in,
                0,
                slot.width - left_in - right_in,
                slot.height,
            );
            let middle = face.x + face.width / 2;
            if self.marked & bit(digit) == 0 {
                canvas.rounded(face, self.corner, KEY);
            } else {
                let line = (self.corner / 4).max(2);
                canvas.rounded(face, self.corner, INK);
                canvas.rounded(face.inset(line), self.corner - line, KEY);
            }
            let left = self.left[key];
            let tone = if left == 0 { SPENT } else { INK };
            // Keys that write notes are drawn as notes.
            let size = if self.pencil { cap * 7 / 10 } else { cap };
            let foot = head + cap - (cap - size) / 2;
            letters.figure(
                &mut canvas,
                (Face::Plain, size),
                figure(digit),
                (middle, foot),
                tone,
            );
            if left > 0 {
                let at = (middle, head + cap + apart + small, Stand::Middle);
                letters.set(
                    &mut canvas,
                    (Face::Plain, small),
                    &left.to_string(),
                    at,
                    DASH,
                );
            }
        }
        canvas
    }
}

/// One small board of the list: its cages as a map, and the squares filled in
/// so far.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Small {
    pub puzzle: usize,
    pub filled: Vec<bool>,
}

fn draw_small(canvas: &mut Canvas, slot: Area, puzzle: &Puzzle, filled: &[bool]) {
    let cell = (slot.width - 4) / 9;
    let whole = cell * 9 + 4;
    let (left, top) = (slot.x + (slot.width - whole) / 2, slot.y);
    let tones = tint::map(regions(puzzle), 9);
    for square in 0..CELLS {
        let (column, row) = place(square);
        let at = Area::new(left + 2 + column * cell, top + 2 + row * cell, cell, cell);
        canvas.fill(at, tint::TONES[tones[puzzle.cage_of[square]]]);
        if filled[square] {
            canvas.disc(
                (at.x * 8 + cell * 4, at.y * 8 + cell * 4),
                cell * 9 / 4,
                DASH,
            );
        }
    }
    for line in [3, 6] {
        let at = 1 + line * cell;
        canvas.fill(Area::new(left + at, top, 2, whole), INK);
        canvas.fill(Area::new(left, top + at, whole, 2), INK);
    }
    canvas.frame(Area::new(left, top, whole, whole), 2, INK);
}

/// The page of small boards, each as it was left.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SheetArt {
    pub plan: SheetPlan,
    pub entries: Vec<(Small, Entry)>,
}

impl SheetArt {
    pub fn draw(&self, puzzles: &[Puzzle], letters: &mut Lettering) -> Canvas {
        let (width, height) = self.plan.size();
        let mut canvas = Canvas::new(width, height);
        let entries = self.entries.iter().map(|(_, entry)| entry);
        let words = self.plan.fitted(letters, &entries);
        for (at, (small, entry)) in self.entries.iter().enumerate() {
            let puzzle = &puzzles[small.puzzle];
            draw_small(&mut canvas, self.plan.board(at), puzzle, &small.filled);
            words.label(&mut canvas, letters, at, entry);
        }
        canvas
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::killer::game::pack;

    const CELL: i32 = 107;

    fn blank() -> BoardArt {
        BoardArt {
            cell: CELL,
            digits: vec![0; CELLS],
            notes: vec![0; CELLS],
            ..BoardArt::default()
        }
    }

    fn drawn(art: &BoardArt) -> Canvas {
        art.draw(&pack()[art.puzzle], &mut Lettering::default())
    }

    /// The ground of a square, taken above the digit and clear of the sum.
    fn ground(canvas: &Canvas, square: usize) -> u8 {
        let at = area(square, CELL);
        canvas.at(at.x + CELL * 9 / 10 + 3, at.y + CELL / 2)
    }

    #[test]
    fn a_board_fills_the_space_it_is_given_and_every_square_can_be_tapped() {
        for space in [692, 978, 1240] {
            let cell = largest(space);
            assert!(side(cell) <= space && side(cell + 1) > space);
            let links = links(cell);
            assert_eq!(links.len(), CELLS);
            let whole = pixels(side(cell));
            assert!(links.iter().all(|link| link.fits((whole, whole))));
        }
    }

    #[test]
    fn the_chosen_square_its_cage_its_row_and_the_same_digit_each_have_a_ground() {
        let puzzles = pack();
        let mut art = blank();
        art.selected = Some(40);
        art.digits[40] = 8;
        art.digits[0] = 8;
        art.same = Some(8);
        let canvas = drawn(&art);
        assert_eq!(ground(&canvas, 40), INK);
        assert_eq!(ground(&canvas, 0), SAME);
        let cage = &puzzles[0].cage(40).cells;
        let mate = *cage.iter().find(|&&cell| cell != 40).unwrap();
        assert_eq!(ground(&canvas, mate), CAGE);
        let row = (36..45).find(|cell| !cage.contains(cell)).unwrap();
        assert_eq!(ground(&canvas, row), NEAR);
        assert_eq!(ground(&canvas, 8), PAPER);
    }

    #[test]
    fn a_wrong_digit_and_a_struck_note_look_different_from_right_ones() {
        let mut right = blank();
        right.digits[8] = 3;
        let mut wrong = right.clone();
        wrong.wrong = vec![8];
        assert_ne!(drawn(&right).into_picture(), drawn(&wrong).into_picture());
        let mut noted = blank();
        noted.notes[8] = bit(4);
        noted.target = vec![8];
        let mut struck = noted.clone();
        struck.struck = vec![(8, bit(4))];
        assert_ne!(drawn(&noted).into_picture(), drawn(&struck).into_picture());
    }

    #[test]
    fn every_sum_is_clear_of_the_digit_under_it() {
        for cell in [60, 72, 107, 140] {
            let sum_foot = cell * 3 / 40 + cell / 5;
            let digit_head = cell * 80 / 100 - cell * 46 / 100;
            assert!(sum_foot < digit_head, "{cell}");
        }
    }

    #[test]
    fn the_nine_keys_cover_their_strip_and_show_how_many_are_left() {
        let keys = |left| KeysArt {
            size: (971, 120),
            gap: 12,
            corner: 12,
            cap: 30,
            small: 14,
            left: [left; 9],
            pencil: false,
            marked: 0,
        };
        let links = key_links((971, 120));
        assert_eq!(links.len(), 9);
        assert_eq!(links.iter().map(|link| link.width).sum::<u32>(), 971);
        assert!(links.iter().all(|link| link.fits((971, 120))));
        let pictures: Vec<_> = [9, 1, 0]
            .into_iter()
            .map(|left| keys(left).draw(&mut Lettering::default()).into_picture())
            .collect();
        assert_ne!(pictures[0], pictures[1]);
        assert_ne!(pictures[1], pictures[2]);
        let mut pencil = keys(9);
        pencil.pencil = true;
        assert_ne!(
            pictures[0],
            pencil.draw(&mut Lettering::default()).into_picture()
        );
    }
}
