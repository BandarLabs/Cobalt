//! The board and the small boards of the list, as they are printed on the
//! panel.
//!
//! Every measure is a share of the square, so the board looks the same at any
//! size. The regions are divided by black lines and coloured like a map in
//! four light greys, which say at a glance where one ends and need no line to
//! be followed. The shading can be turned off, and an explanation goes without
//! it, because there grey means something else.
use crate::canvas::{Area, Canvas, FINE, INK, PAPER};
use crate::game::{cells_of, holds, Puzzle, Squares};
use crate::lettering::Lettering;
use crate::sheet::{Entry, SheetPlan};
use crate::tint;
use kobo_sdk::{action_id, PictureLink};

/// Squares a step rests on.
const SHADE: u8 = 204;
/// The hairline between two squares of a region.
const HAIR: u8 = 153;
/// The mark of an empty square, and the lighter half of every point of a star.
const SOFT: u8 = 119;

pub fn cell_name(cell: usize) -> String {
    format!("cell-{cell}")
}

pub fn puzzle_name(puzzle: usize) -> String {
    format!("puzzle-{puzzle}")
}

/// The region each square is in, for the test of [`tint::map`].
#[cfg(test)]
pub fn regions(puzzle: &Puzzle) -> &[usize] {
    &puzzle.regions
}

/// How many squares a board has along each side, for [`tint::map`].
#[cfg(test)]
pub const fn squares(puzzle: &Puzzle) -> usize {
    puzzle.side
}

/// What to draw on a puzzle's grid. It is kept beside the picture it made, so
/// that a tap which changes nothing on the board sends no picture.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct BoardArt {
    pub puzzle: usize,
    /// How wide a square is.
    pub cell: i32,
    /// Whether the regions are coloured.
    pub shaded: bool,
    pub stars: Squares,
    pub dots: Squares,
    /// Stars that break a rule together, shown on black.
    pub clash: Squares,
    /// Marks to strike through, once the player has asked for mistakes.
    pub wrong: Squares,
    /// For a step: the squares it rests on and the ones it settles.
    pub because: Squares,
    pub target: Squares,
}

fn pixels(value: i32) -> u32 {
    u32::try_from(value).unwrap_or(0)
}

fn int(value: usize) -> i32 {
    i32::try_from(value).unwrap_or(0)
}

/// How thick the lines round regions are. A share of the whole board and not
/// of the square, or six squares a side would be drawn with bars.
fn heavy(squares: usize, cell: i32) -> i32 {
    (int(squares) * cell / 190).max(3)
}

/// The width and height of a board, frame included.
pub fn side(squares: usize, cell: i32) -> i32 {
    int(squares) * cell + heavy(squares, cell) * 2
}

/// The largest square whose board fits a space this wide.
pub fn largest(squares: usize, space: i32) -> i32 {
    (1..=space / int(squares).max(1))
        .rev()
        .find(|&cell| side(squares, cell) <= space)
        .unwrap_or(1)
}

fn area(squares: usize, square: usize, cell: i32) -> Area {
    let margin = heavy(squares, cell);
    Area::new(
        margin + int(square % squares) * cell,
        margin + int(square / squares) * cell,
        cell,
        cell,
    )
}

/// Where a finger lands for each square, in the picture's own pixels.
pub fn links(squares: usize, cell: i32) -> Vec<PictureLink> {
    (0..squares * squares)
        .map(|square| {
            let at = area(squares, square, cell);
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

/// The ten corners of a star whose points reach 1000 from its middle, with the
/// inner ones drawn in to 420.
const STAR: [(i32, i32); 10] = [
    (0, -1000),
    (247, -340),
    (951, -309),
    (399, 130),
    (588, 809),
    (0, 420),
    (-588, 809),
    (-399, 130),
    (-951, -309),
    (-247, -340),
];

/// A star cut like the one on a compass: each point has a dark side and a
/// lighter one, meeting in a ridge that runs to the middle.
fn star(canvas: &mut Canvas, square: Area, clash: bool) {
    let reach = square.width * FINE * 37 / 100;
    let middle = (
        square.x * FINE + square.width * FINE / 2,
        // A star's points sit further from its middle at the top than at the
        // foot, so it is let down a little to look centred.
        square.y * FINE + square.height * FINE * 53 / 100,
    );
    let corners = STAR.map(|(x, y)| (middle.0 + x * reach / 1000, middle.1 + y * reach / 1000));
    let (dark, light) = if clash { (PAPER, 170) } else { (INK, SOFT) };
    canvas.polygon(&corners, dark);
    for point in 0..5 {
        let side = [
            corners[point * 2 + 1],
            corners[(point * 2 + 2) % 10],
            middle,
        ];
        canvas.polygon(&side, light);
    }
    // An edge all round keeps the lighter sides from fading into the grey of
    // a region.
    for (index, &corner) in corners.iter().enumerate() {
        let edge = (square.width * FINE / 70).max(FINE);
        canvas.stroke(corner, corners[(index + 1) % 10], edge, dark);
    }
}

impl BoardArt {
    pub fn draw(&self, puzzle: &Puzzle) -> Canvas {
        let (squares, cell) = (puzzle.side, self.cell);
        let whole = side(squares, cell);
        let mut canvas = Canvas::new(whole, whole);
        let tones = tint::map(&puzzle.regions, squares);
        for square in 0..puzzle.squares() {
            let tone = if holds(self.clash, square) {
                INK
            } else if holds(self.because, square) {
                SHADE
            } else if self.shaded {
                tint::TONES[tones[puzzle.regions[square]]]
            } else {
                PAPER
            };
            canvas.fill(area(squares, square, cell), tone);
        }
        lines(&mut canvas, puzzle, cell);
        for square in 0..puzzle.squares() {
            let at = area(squares, square, cell);
            if holds(self.stars, square) {
                star(&mut canvas, at, holds(self.clash, square));
            } else if holds(self.dots, square) {
                let middle = (at.x * FINE + cell * FINE / 2, at.y * FINE + cell * FINE / 2);
                canvas.disc(middle, (cell * FINE / 20).max(FINE * 3), SOFT);
            }
            if holds(self.wrong, square) {
                let reach = cell * FINE * 3 / 10;
                let (x, y) = (at.x * FINE + cell * FINE / 2, at.y * FINE + cell * FINE / 2);
                let weight = (cell * FINE / 26).max(FINE * 2);
                // Ink over a dark star would not be seen, so the stroke is cut
                // through it in paper first.
                for (thick, tone) in [(weight * 3, PAPER), (weight, INK)] {
                    canvas.stroke((x - reach, y + reach), (x + reach, y - reach), thick, tone);
                }
            }
        }
        for square in cells_of(self.target) {
            // Inside the region's own line, with a gap, so the two are not
            // taken for one thicker line.
            let gap = heavy(squares, cell) / 2 + (cell / 20).max(3);
            let frame = area(squares, square, cell).inset(gap);
            canvas.frame(frame, (cell / 24).max(3), INK);
        }
        canvas
    }
}

/// Hairlines between squares and black lines round the regions.
fn lines(canvas: &mut Canvas, puzzle: &Puzzle, cell: i32) {
    let squares = puzzle.side;
    let whole = side(squares, cell);
    let line = heavy(squares, cell);
    let thin = (whole / 900).max(1);
    for at in 1..int(squares) {
        let at = line + at * cell - thin / 2;
        canvas.fill(Area::new(at, line, thin, whole - line * 2), HAIR);
        canvas.fill(Area::new(line, at, whole - line * 2, thin), HAIR);
    }
    let half = line / 2;
    for square in 0..puzzle.squares() {
        let at = area(squares, square, cell);
        let differs = |other: usize| puzzle.regions[square] != puzzle.regions[other];
        if square % squares + 1 < squares && differs(square + 1) {
            let edge = Area::new(at.x + cell - half, at.y - half, line, cell + line);
            canvas.fill(edge, INK);
        }
        if square + squares < puzzle.squares() && differs(square + squares) {
            let edge = Area::new(at.x - half, at.y + cell - half, cell + line, line);
            canvas.fill(edge, INK);
        }
    }
    canvas.frame(Area::new(0, 0, whole, whole), line, INK);
}

/// One small board of the list, with the stars put on it so far.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Small {
    pub puzzle: usize,
    pub stars: Squares,
}

fn draw_small(canvas: &mut Canvas, slot: Area, puzzle: &Puzzle, stars: Squares) {
    let squares = puzzle.side;
    let cell = largest(squares, slot.width);
    let whole = side(squares, cell);
    let small = BoardArt {
        cell,
        shaded: true,
        ..BoardArt::default()
    };
    let mut board = small.draw(puzzle);
    for square in cells_of(stars) {
        let at = area(squares, square, cell);
        // Too small for its cut to be seen, so it is a plain black star.
        let middle = (at.x * FINE + cell * FINE / 2, at.y * FINE + cell * FINE / 2);
        let reach = cell * FINE * 45 / 100;
        let corners = STAR.map(|(x, y)| (middle.0 + x * reach / 1000, middle.1 + y * reach / 1000));
        board.polygon(&corners, INK);
    }
    canvas.lay(&board, slot.x + (slot.width - whole) / 2, slot.y);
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
            draw_small(&mut canvas, self.plan.board(at), puzzle, small.stars);
            words.label(&mut canvas, letters, at, entry);
        }
        canvas
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::{one, pack, SIDES};

    fn art(puzzle: usize, cell: i32) -> BoardArt {
        BoardArt {
            puzzle,
            cell,
            ..BoardArt::default()
        }
    }

    /// The tone of a square near its corner, which no mark reaches.
    fn ground(art: &BoardArt, square: usize) -> u8 {
        let puzzle = &pack()[art.puzzle];
        let at = area(puzzle.side, square, art.cell);
        art.draw(puzzle)
            .at(at.x + art.cell / 8, at.y + art.cell / 8)
    }

    #[test]
    fn a_board_of_every_size_fills_the_space_it_is_given() {
        for squares in SIDES {
            for space in [692, 978] {
                let cell = largest(squares, space);
                assert!(side(squares, cell) <= space, "{squares} in {space}");
                assert!(side(squares, cell + 1) > space, "{squares} in {space}");
            }
        }
    }

    #[test]
    fn every_square_can_be_tapped_and_no_two_share_a_pixel() {
        for squares in SIDES {
            let cell = largest(squares, 978);
            let whole = pixels(side(squares, cell));
            let links = links(squares, cell);
            assert_eq!(links.len(), squares * squares);
            for (index, link) in links.iter().enumerate() {
                assert!(link.fits((whole, whole)));
                for other in &links[index + 1..] {
                    assert!(
                        link.x + link.width <= other.x
                            || other.x + other.width <= link.x
                            || link.y + link.height <= other.y
                            || other.y + other.height <= link.y
                    );
                }
            }
        }
    }

    #[test]
    fn stars_dots_and_struck_marks_all_look_different() {
        for (puzzle, cell) in [(0, 160), (159, 60), (159, 97)] {
            let mut looks = vec![art(puzzle, cell); 5];
            looks[1].stars = one(8);
            looks[2].dots = one(8);
            looks[3].stars = one(8);
            looks[3].wrong = one(8);
            looks[4].stars = one(8);
            looks[4].clash = one(8);
            let puzzle = &pack()[puzzle];
            let drawn: Vec<_> = looks
                .iter()
                .map(|look| look.draw(puzzle).into_picture())
                .collect();
            for (index, look) in drawn.iter().enumerate() {
                assert!(drawn[index + 1..].iter().all(|other| other != look));
            }
        }
    }

    #[test]
    fn the_regions_are_shaded_only_when_asked_and_a_step_has_its_own_grey() {
        let puzzles = pack();
        let mut shaded = art(0, 96);
        shaded.shaded = true;
        let tones: Vec<u8> = (0..36).map(|square| ground(&shaded, square)).collect();
        assert!(tones.iter().any(|&tone| tone != PAPER));
        for square in 0..35 {
            if puzzles[0].regions[square] == puzzles[0].regions[square + 1] {
                assert_eq!(tones[square], tones[square + 1]);
            }
        }
        let mut step = art(0, 96);
        step.because = one(8);
        assert_eq!(ground(&step, 8), SHADE);
        assert_eq!(ground(&step, 9), PAPER);
    }
}
