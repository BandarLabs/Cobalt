//! The composing stick, for the puzzles in which each letter is used once: the
//! seven pieces of type, the stick they are set in and the squares each word
//! goes in.

// Distances are worked out in small numbers, a panel's pixels at most.
#![allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)]

use super::art::Entry;
use super::game::{Game, Puzzle, LETTERS};
use super::ink::{Canvas, Place, Style, Type, HAIR, INK, PAPER, QUIET};
use kobo_sdk::DisplayMetrics;

/// Words stand in three columns, which start in the same places all the way
/// down.
const COLUMNS: usize = 3;
/// The largest a letter's square is drawn, and the least one is worth
/// drawing, in tenths of a millimetre.
const SQUARE_MOST: i32 = 52;
const SQUARE_LEAST: i32 = 26;
/// Behind the word that has just gone in.
const FRESH: u8 = 218;
/// Where a letter was taken from.
const TAKEN: u8 = 196;

/// How the playing page is shared out between the squares and the letters.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Plan {
    pub width: i32,
    pub words_height: i32,
    pub play_height: i32,
    square: i32,
    /// Where each word to find is written, in the order of the puzzle's list.
    words: Vec<Place>,
    tile: (i32, i32),
    gap: i32,
    rack: i32,
}

impl Plan {
    /// Shares `room` between the words and the letters. The letters come
    /// first: they are what is tapped.
    pub fn new(metrics: &DisplayMetrics, width: i32, room: i32, puzzle: &Puzzle) -> Self {
        let mm = |tenths: i32| metrics.tenth_mm(tenths);
        let count = LETTERS as i32;
        let gap = mm(10);
        let wide = ((width - gap * (count - 1)) / count).min(mm(130));
        let groups: Vec<(i32, usize)> = puzzle
            .lengths()
            .into_iter()
            .map(|group| (puzzle.needed[group.start].len() as i32, group.len()))
            .collect();
        let column = (width - mm(26) * (COLUMNS as i32 - 1)) / COLUMNS as i32;
        let across = groups
            .iter()
            // A word alone in its row may run on under the next column.
            .map(|(length, words)| (if *words == 1 { width } else { column } - 2) / length)
            .min()
            .unwrap_or(1)
            .min(mm(SQUARE_MOST));
        let rows: i32 = groups
            .iter()
            .map(|(_, words)| words.div_ceil(COLUMNS) as i32)
            .sum();
        let breaks = groups.len() as i32 - 1;
        // A long list has the letters a little less tall.
        let tall = if rows > 8 { wide } else { wide * 11 / 10 }.min(room * 14 / 100);
        let rack = tall + mm(9) + mm(if rows > 8 { 16 } else { 24 });
        let play_height = rack + tall;
        let grid_room = room - play_height - mm(4);
        // Between two rows there is one part of clear paper, and between two
        // lengths there are two and a half.
        let parts = (rows - 1 - breaks) * 2 + breaks * 5;
        let mut square = across;
        while square > mm(SQUARE_LEAST) && rows * square + parts * mm(3).max(3) > grid_room {
            square -= 1;
        }
        let part = ((grid_room - rows * square) / parts.max(1)).clamp(2, mm(10));

        let mut words = Vec::with_capacity(puzzle.needed.len());
        let mut top = 0;
        for (length, many) in groups {
            let deep = many.div_ceil(COLUMNS);
            for index in 0..many {
                words.push(Place::new(
                    (index / deep) as i32 * (column + mm(26)),
                    top + (index % deep) as i32 * (square + part * 2),
                    square * length + 2,
                    square,
                ));
            }
            top += deep as i32 * (square + part * 2) + part * 3;
        }
        Self {
            width,
            words_height: words.iter().map(|word| word.foot()).max().unwrap_or(1),
            play_height,
            square,
            words,
            tile: (wide, tall),
            gap: (width - wide * count) / (count - 1),
            rack,
        }
    }

    /// The place of a sort in the stick, or on the rack under it.
    fn sort(&self, place: usize, top: i32) -> Place {
        let (wide, tall) = self.tile;
        Place::new(place as i32 * (wide + self.gap), top, wide, tall)
    }

    /// Where the words are written, for the tests that nothing overlaps.
    #[cfg(test)]
    pub fn squares(&self) -> &[Place] {
        &self.words
    }

    pub fn tile(&self, place: usize) -> Place {
        self.sort(place, self.rack)
    }

    pub fn letter(&self, position: usize) -> Place {
        self.sort(position, 0)
    }

    /// The words in their squares, which `entries` has in the order of the
    /// puzzle's list.
    pub fn words(&self, entries: &[Entry]) -> Canvas {
        let mut canvas = Canvas::new(self.width, self.words_height);
        let capital = self.square * 52 / 100;
        let mut book = Type::new(Style::Book, capital);
        let mut heavy = Type::new(Style::BookHeavy, capital);
        let mut italic = Type::new(Style::BookItalic, capital);
        for (place, entry) in self.words.iter().zip(entries) {
            if matches!(entry, Entry::New(_)) {
                canvas.bar(*place, FRESH);
            }
            let ink = match entry {
                Entry::Found(_) | Entry::New(_) => INK,
                _ => HAIR,
            };
            canvas.frame(*place, 2, ink);
            let square = |at: usize| {
                let left = place.left + at as i32 * self.square;
                Place::new(left, place.top, self.square + 2, self.square)
            };
            let many = usize::try_from(place.width / self.square).unwrap_or(0);
            for at in 1..many {
                let square = square(at);
                canvas.bar(Place::new(square.left, square.top, 2, square.height), ink);
            }
            let (word, face, ink) = match entry {
                Entry::Line => continue,
                Entry::Hint(first, _) => (first.to_string(), &mut book, QUIET),
                Entry::Found(word) | Entry::New(word) => (word.clone(), &mut heavy, INK),
                Entry::Shown(word) => (word.clone(), &mut italic, INK),
            };
            for (at, letter) in word.to_ascii_uppercase().chars().enumerate() {
                face.centred(&mut canvas, letter, square(at), ink);
            }
        }
        canvas
    }

    /// The stick the word is set in, and the rack its letters come from. A
    /// letter in the word leaves its place empty. A word that was refused is
    /// grey, and struck out where it is no word at all, with every letter back
    /// on the rack for the next one.
    pub fn hand(&self, game: &Game) -> Canvas {
        let mut canvas = Canvas::new(self.width, self.play_height);
        let (_, tall) = self.tile;
        let capital = tall * 46 / 100;
        let mut heavy = Type::new(Style::BookHeavy, capital);
        canvas.bar(Place::new(0, tall + 3, self.width, 5), INK);
        let letters: Vec<char> = game
            .order
            .chars()
            .map(|letter| letter.to_ascii_uppercase())
            .collect();
        let ink = if game.entered { HAIR } else { INK };
        for (position, place) in game.typed.iter().enumerate() {
            sort(
                &mut canvas,
                &mut heavy,
                letters[*place],
                self.letter(position),
                ink,
            );
        }
        if game.struck {
            let width = self.letter(game.typed.len().max(1) - 1).right();
            canvas.bar(Place::new(0, tall / 2 - 2, width, (tall / 28).max(3)), INK);
        }
        for (place, letter) in letters.iter().enumerate() {
            let at = self.tile(place);
            if !game.entered && game.typed.contains(&place) {
                canvas.block(at, at.width / 14, 2, TAKEN, PAPER);
            } else {
                sort(&mut canvas, &mut heavy, *letter, at, INK);
            }
        }
        canvas
    }
}

/// One piece of type, seen from the side its letter is on.
fn sort(canvas: &mut Canvas, letters: &mut Type, letter: char, place: Place, ink: u8) {
    let pen = (place.width / 42).max(2);
    canvas.block(place, place.width / 14, pen, ink, PAPER);
    // The step below the letter that every sort has at its foot.
    let foot = place.height / 9;
    canvas.bar(
        Place::new(place.left, place.foot() - foot, place.width, pen),
        ink,
    );
    let face = Place::new(place.left, place.top, place.width, place.height - foot);
    letters.centred(canvas, letter, face, ink);
}

/// A word that uses every letter, set in type over a finished puzzle. Returns
/// where the page goes on.
pub fn heading(canvas: &mut Canvas, metrics: &DisplayMetrics, puzzle: &Puzzle) -> i32 {
    let mm = |tenths: i32| metrics.tenth_mm(tenths);
    let whole = puzzle
        .needed
        .iter()
        .find(|word| puzzle.whole(word))
        .copied()
        .unwrap_or(puzzle.letters);
    let wide = mm(94);
    let tall = wide * 11 / 10;
    let step = wide + mm(5);
    let left = (canvas.width as i32 - step * LETTERS as i32 + mm(5)) / 2;
    let mut heavy = Type::new(Style::BookHeavy, wide / 2);
    for (at, letter) in whole.to_ascii_uppercase().chars().enumerate() {
        let place = Place::new(left + at as i32 * step, mm(26), wide, tall);
        sort(canvas, &mut heavy, letter, place, INK);
    }
    mm(26) + tall + mm(44)
}

/// The letters of a puzzle in a strip of squares.
pub fn strip(canvas: &mut Canvas, heavy: &mut Type, letters: &str, place: Place) {
    let square = place.height;
    canvas.frame(place, 2, INK);
    for (at, letter) in letters.to_ascii_uppercase().chars().enumerate() {
        let left = place.left + at as i32 * square;
        canvas.bar(Place::new(left, place.top, 2, square), INK);
        let around = Place::new(left, place.top, square + 2, square);
        heavy.centred(canvas, letter, around, INK);
    }
}
