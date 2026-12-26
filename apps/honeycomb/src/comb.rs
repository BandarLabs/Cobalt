//! The comb, for the puzzles in which every word uses the middle letter: the
//! seven cells, the word over them and the ruled lines the words are written
//! on.

// Distances are worked out in small numbers, a panel's pixels at most.
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_precision_loss
)]

use super::art::{Entry, Ruled};
use super::game::{Game, Puzzle, LETTERS, MIDDLE};
use super::ink::{Canvas, Place, Style, Type, HAIR, INK, PAPER};
use kobo_sdk::DisplayMetrics;

/// The shortest a wall of the comb is drawn. A cell is then 11 mm across, and
/// answers a finger over 9.6 mm of its height.
const SIDE_LEAST: i32 = 64;
/// The word being spelled, with the rule it stands on.
const WORD_BLOCK: i32 = 100;
const WORD_CAPITAL: i32 = 54;
/// The words found: how tall their capitals are, and from line to line.
const LIST_CAPITAL: i32 = 20;
const LINE_MOST: i32 = 62;
const COLUMNS: i32 = 4;

/// Seven cells sharing their walls, in rows of two, three and two, so that
/// the middle one is fourth, as it is in the row of letters.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Comb {
    pub centre: (f32, f32),
    /// The length of a wall.
    pub side: f32,
}

impl Comb {
    /// From one cell to the next in its row.
    fn across(self) -> f32 {
        self.side * 3.0_f32.sqrt()
    }

    pub fn cells(self) -> [(f32, f32); LETTERS] {
        let (x, y) = self.centre;
        let (across, down) = (self.across(), self.side * 1.5);
        let half = across / 2.0;
        [
            (x - half, y - down),
            (x + half, y - down),
            (x - across, y),
            (x, y),
            (x + across, y),
            (x - half, y + down),
            (x + half, y + down),
        ]
    }

    /// The part of a cell that answers a finger: its whole width, and down to
    /// half way along the slants it shares with the next row, so that no two
    /// overlap.
    pub fn keys(self) -> [Place; LETTERS] {
        self.cells().map(|(x, y)| {
            let left = (x - self.across() / 2.0).round() as i32;
            let right = (x + self.across() / 2.0).round() as i32;
            let top = (y - self.side * 0.75).round() as i32;
            let foot = (y + self.side * 0.75).round() as i32;
            Place::new(left, top, right - left, foot - top)
        })
    }

    /// One cell's walls and what is inside them. How far a pixel is inside the
    /// nearest wall settles all of it at once.
    fn cell(self, canvas: &mut Canvas, (x, y): (f32, f32), solid: bool) {
        let pen = (self.side / 24.0).max(1.6);
        let (inset, fine) = (self.side * 0.11, (self.side / 80.0).max(1.0));
        let half = self.across() / 2.0;
        let reach = self.side + pen;
        for row in (y - reach).floor() as i32..=(y + reach).ceil() as i32 {
            for column in (x - half - pen).floor() as i32..=(x + half + pen).ceil() as i32 {
                let (east, south) = (
                    (column as f32 + 0.5 - x).abs(),
                    (row as f32 + 0.5 - y).abs(),
                );
                // The upright wall, or the slanting one, whichever is nearer.
                let slant = east * 0.5 + south * 0.866_025_4;
                let deep = half - east.max(slant);
                if solid {
                    canvas.touch(column, row, INK, deep + pen / 2.0 + 0.5);
                } else {
                    canvas.touch(column, row, INK, pen / 2.0 - deep.abs() + 0.5);
                }
                // A fine line follows the wall inside, as an engraver would
                // cut it. It is left out where the cell is too small for it.
                if self.side > 60.0 {
                    let ink = if solid { PAPER } else { HAIR };
                    canvas.touch(column, row, ink, fine / 2.0 - (deep - inset).abs() + 0.5);
                }
            }
        }
    }

    /// How tall the capitals in it are.
    pub fn capital(self) -> i32 {
        (self.side * 0.6) as i32
    }

    /// `heavy` is the face at [`Self::capital`], which a page of many small
    /// combs reads once for all of them.
    pub fn draw(self, canvas: &mut Canvas, heavy: &mut Type, letters: &str) {
        for (place, centre) in self.cells().into_iter().enumerate() {
            self.cell(canvas, centre, place == MIDDLE);
        }
        self.broken_walls(canvas);
        for ((place, letter), (x, y)) in letters.chars().enumerate().zip(self.cells()) {
            let side = self.side as i32;
            heavy.centred(
                canvas,
                letter.to_ascii_uppercase(),
                Place::new(x as i32 - side, y as i32 - side, side * 2, side * 2),
                if place == MIDDLE { PAPER } else { INK },
            );
        }
    }

    /// The walls of the cells that are not there, fading out from the corners
    /// they would start at: this is a piece of comb and not seven tiles.
    fn broken_walls(self, canvas: &mut Canvas) {
        if self.side < 60.0 {
            return;
        }
        let pen = self.side / 24.0;
        let cells = self.cells();
        for (index, (x, y)) in cells.iter().enumerate() {
            if index == MIDDLE {
                continue;
            }
            for corner in 0..6 {
                let turn = (corner as f32 * 60.0 + 30.0).to_radians();
                let (east, south) = (turn.cos(), turn.sin());
                let at = (x + east * self.side, y + south * self.side);
                // A corner another cell also has is a corner inside the comb.
                let shared = cells.iter().enumerate().any(|(other, (x, y))| {
                    other != index && (at.0 - x).hypot(at.1 - y) < self.side * 1.1
                });
                if shared {
                    continue;
                }
                let steps = 12;
                // Up and down they are shorter, to leave the height to the
                // cells.
                let long = self.side * if east.abs() < 0.1 { 0.22 } else { 0.38 };
                for step in 0..steps {
                    let part = |step: i32| step as f32 / steps as f32 * long;
                    let (near, far) = (part(step), part(step + 1));
                    let ink = 255 * (step + 1) / (steps + 1);
                    canvas.stroke(
                        (at.0 + east * near, at.1 + south * near),
                        (at.0 + east * far, at.1 + south * far),
                        pen * (1.0 - step as f32 / (steps as f32 * 1.6)),
                        u8::try_from(ink).unwrap_or(PAPER),
                    );
                }
            }
        }
    }
}

/// How the playing page is shared out between the ruled lines and the comb.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Plan {
    pub width: i32,
    pub words_height: i32,
    pub play_height: i32,
    rows: i32,
    capital: i32,
    word_capital: i32,
    rule: i32,
    pub comb: Comb,
}

impl Plan {
    /// Shares `room` between the list and the comb. The list takes the owner's
    /// text size as long as the comb stays large enough to tap.
    pub fn new(metrics: &DisplayMetrics, width: i32, room: i32, puzzle: &Puzzle) -> Self {
        let count = puzzle.needed.len() as i32;
        let rows = (count + COLUMNS - 1) / COLUMNS;
        let longest = puzzle
            .needed
            .iter()
            .max_by_key(|word| Type::new(Style::BookHeavy, 100).width(word))
            .copied()
            .unwrap_or_default();
        let word_block = metrics.tenth_mm(WORD_BLOCK);
        let least = metrics.tenth_mm(SIDE_LEAST);
        let asked = metrics.tenth_mm(LIST_CAPITAL * metrics.text_scale.percent() / 100);
        // A line is never less than this many tenths of its capitals.
        let tight = 17;
        let spare = room - word_block - least * 55 / 10;
        let capital = asked
            .min(spare * 10 / (rows * tight))
            .max(metrics.tenth_mm(14));
        let column = width / COLUMNS - capital;
        let capital = Type::fitted(Style::BookHeavy, capital, longest, column).capital;
        let line_most = metrics
            .tenth_mm(LINE_MOST)
            .max(capital * tight / 10)
            .min(capital * 26 / 10);
        // A third of the panel is the tallest a picture can be and still turn
        // with a dark screen.
        let side = ((room - word_block - rows * line_most) * 10 / 55)
            .min(metrics.height * 10 / (3 * 56))
            .max(least)
            .min(width * 100 / 580);
        // The ends of the broken walls stand over and under the cells.
        let comb_height = side * 55 / 10;
        let play_height = word_block + comb_height;
        let line = ((room - play_height) / rows).min(line_most.max(capital * 34 / 10));
        let word_capital = metrics.tenth_mm(WORD_CAPITAL);
        Self {
            width,
            words_height: rows * line,
            play_height,
            rows,
            capital,
            word_capital,
            rule: word_block * 86 / 100,
            comb: Comb {
                centre: (width as f32 / 2.0, (word_block + comb_height / 2) as f32),
                side: side as f32,
            },
        }
    }

    /// The height of a line and of the capitals on it, for the test that no two
    /// lines run together.
    #[cfg(test)]
    pub fn line(&self) -> (i32, i32) {
        (self.words_height / self.rows, self.capital)
    }

    pub fn words(&self, entries: &[Entry]) -> Canvas {
        let mut canvas = Canvas::new(self.width, self.words_height);
        Ruled {
            place: Place::new(0, 0, self.width, self.words_height),
            columns: COLUMNS,
            rows: self.rows,
            line: self.words_height / self.rows,
            capital: self.capital,
        }
        .draw(&mut canvas, entries, |_| false);
        canvas
    }

    /// The word in hand on its rule, and the comb under it. A word that was
    /// refused is grey, and struck out where it is no word at all.
    pub fn hand(&self, game: &Game) -> Canvas {
        let mut canvas = Canvas::new(self.width, self.play_height);
        let word = game.word().to_ascii_uppercase();
        let mut letters = Type::fitted(Style::BookHeavy, self.word_capital, &word, self.width);
        let top = self.rule - self.word_capital / 4 - letters.capital;
        let ink = if game.entered { HAIR } else { INK };
        letters.write_mid(&mut canvas, &word, (0, self.width), top, ink);
        if game.struck {
            let width = letters.width(&word) + letters.capital / 2;
            canvas.bar(
                Place::new(
                    (self.width - width) / 2,
                    top + letters.capital / 2 - 1,
                    width,
                    (letters.capital / 14).max(2),
                ),
                INK,
            );
        }
        let long = (self.comb.across() * 3.0) as i32;
        canvas.bar(Place::new((self.width - long) / 2, self.rule, long, 3), INK);
        let mut heavy = Type::new(Style::BookHeavy, self.comb.capital());
        self.comb.draw(&mut canvas, &mut heavy, &game.order);
        canvas
    }
}

/// The comb over a finished puzzle. Returns where the page goes on.
pub fn heading(canvas: &mut Canvas, metrics: &DisplayMetrics, puzzle: &Puzzle) -> i32 {
    let mm = |tenths: i32| metrics.tenth_mm(tenths);
    let side = mm(38);
    let comb = Comb {
        centre: (canvas.width as f32 / 2.0, (side * 5 / 2 + mm(20)) as f32),
        side: side as f32,
    };
    let mut heavy = Type::new(Style::BookHeavy, comb.capital());
    comb.draw(canvas, &mut heavy, puzzle.letters);
    side * 5 + mm(50)
}
