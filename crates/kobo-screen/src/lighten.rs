//! Draws the dark windows of a picture as light ones.
//!
//! A window set white on black is easy on the eyes on a screen that glows. On
//! paper it is a black slab, slow to draw and hard to read at the size of a
//! picture of the desktop. Its greys are turned over, and whatever in it is a
//! photograph, or was light already, stays as it was: a face turned over is a
//! negative.

use crate::piece::Rect;
use std::collections::HashSet;
use std::ops::Range;

/// A picture in greys, a byte each, a row after a row.
#[derive(Clone, Debug, PartialEq)]
pub struct Greys {
    pub bytes: Vec<u8>,
    pub width: usize,
    pub height: usize,
}

/// Whole points of a picture.
#[derive(Clone, Debug, Eq, PartialEq)]
struct Area {
    across: Range<usize>,
    down: Range<usize>,
}

impl Area {
    fn width(&self) -> usize {
        self.across.len()
    }

    fn height(&self) -> usize {
        self.down.len()
    }

    fn holds(&self, x: usize, y: usize) -> bool {
        self.across.contains(&x) && self.down.contains(&y)
    }
}

/// The side of a square looked at as one thing.
const STEP: usize = 8;
/// The least of a photograph, in squares either way. Smaller than this are
/// icons, and letters of a heading.
const LEAST_SIDE: usize = 5;
/// How far a corner of a window may be rounded.
const CORNER: usize = 24;
/// A grey no darker than this is light.
const LIGHT: u8 = 140;
/// Whose a point is that is in no window.
const NOBODY: u8 = 255;

/// `windows` are where they are in the picture, front to back.
pub fn windows(picture: &mut Greys, windows: &[Rect]) {
    let areas: Vec<Area> = windows
        .iter()
        .map(|frame| Area {
            across: points(frame.x, frame.right(), picture.width),
            down: points(frame.y, frame.bottom(), picture.height),
        })
        .collect();
    // Whose every point is, by how far back the window is.
    let mut owner = vec![NOBODY; picture.width * picture.height];
    let numbered = || (0..NOBODY).zip(&areas);
    for (index, area) in numbered().collect::<Vec<_>>().into_iter().rev() {
        for y in area.down.clone() {
            let row = y * picture.width;
            owner[row + area.across.start..row + area.across.end].fill(index);
        }
    }
    for (index, area) in numbered() {
        if area.width() > 40 && area.height() > 40 {
            lighten(picture, area, &owner, index);
        }
    }
}

/// The whole points between two places, inside a picture `most` points long.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn points(from: f64, to: f64, most: usize) -> Range<usize> {
    let to = (to.round().max(0.0) as usize).min(most);
    (from.round().max(0.0) as usize).min(to)..to
}

fn lighten(picture: &mut Greys, area: &Area, owner: &[u8], mine: u8) {
    let mut counts = [0_usize; 256];
    for y in area.down.clone() {
        let row = y * picture.width;
        for at in row + area.across.start..row + area.across.end {
            if owner[at] == mine {
                counts[usize::from(picture.bytes[at])] += 1;
            }
        }
    }
    let all: usize = counts.iter().sum();
    let mut seen = 0;
    let half = counts.iter().position(|count| {
        seen += count;
        seen * 2 >= all
    });
    if all == 0 || half.is_none_or(|grey| grey >= 100) {
        return;
    }
    let area = inside(picture, area);
    let photographs = photographs(picture, &area, owner, mine);
    // The grey there is most of becomes the paper, clean and white, and the
    // lightest words become the ink. A panel darker than the rest is told from
    // it by the line round it, as it is on paper.
    let paper = most_of(&counts[..=100]);
    let turned: Vec<u8> = (0..=255_usize)
        .map(|grey| {
            let above = grey.saturating_sub(paper);
            u8::try_from(255 - above * 255 / (255 - paper)).unwrap_or(0)
        })
        .collect();
    let outside = corners(picture, &area);
    for y in area.down.clone() {
        let row = y * picture.width;
        let mut x = area.across.start;
        while x < area.across.end {
            if let Some(photograph) = photographs.iter().find(|photograph| photograph.holds(x, y)) {
                x = photograph.across.end;
                continue;
            }
            if owner[row + x] == mine && !outside.contains(&(row + x)) {
                let grey = &mut picture.bytes[row + x];
                *grey = turned[usize::from(*grey)];
            }
            x += 1;
        }
    }
}

/// The first of the greys there is most of.
fn most_of(counts: &[usize]) -> usize {
    counts
        .iter()
        .enumerate()
        .rev()
        .max_by_key(|(_, count)| **count)
        .map_or(0, |(grey, _)| grey)
}

// MARK: Photographs

/// The parts of a window that are left as they are.
///
/// Words are on something flat, and most of any small square of them is that
/// one grey. A photograph has no such grey. It may have a flat sky, so what is
/// found is made into the whole of the rectangle it nearly fills.
fn photographs(picture: &Greys, area: &Area, owner: &[u8], mine: u8) -> Vec<Area> {
    let across = area.width() / STEP;
    let down = area.height() / STEP;
    if across < LEAST_SIDE || down < LEAST_SIDE {
        return Vec::new();
    }
    let around = |from: usize, at: usize, end: usize| {
        (from + at * STEP).saturating_sub(STEP / 2).max(from)
            ..(from + (at + 1) * STEP + STEP / 2).min(end)
    };
    let mut kept: Vec<bool> = (0..across * down)
        .map(|square| {
            let square = Area {
                across: around(area.across.start, square % across, area.across.end),
                down: around(area.down.start, square / across, area.down.end),
            };
            is_left(picture, owner, mine, &square)
        })
        .collect();
    let mut found = Vec::new();
    for start in 0..kept.len() {
        if !std::mem::take(&mut kept[start]) {
            continue;
        }
        let (part, size) = joined(&mut kept, start, across, down);
        if part.width() < LEAST_SIDE
            || part.height() < LEAST_SIDE
            || size * 10 < part.width() * part.height() * 6
        {
            continue;
        }
        let whole = Area {
            across: area.across.start + part.across.start * STEP
                ..area.across.start + part.across.end * STEP,
            down: area.down.start + part.down.start * STEP..area.down.start + part.down.end * STEP,
        };
        found.push(edges(&whole, picture, area));
    }
    found
}

/// The rectangle round the squares that are kept and touch one another, from
/// `start` on, and how many of them there are.
fn joined(kept: &mut [bool], start: usize, across: usize, down: usize) -> (Area, usize) {
    let mut part = Area {
        across: across..0,
        down: down..0,
    };
    let mut size = 0;
    let mut waiting = vec![start];
    while let Some(square) = waiting.pop() {
        let (row, column) = (square / across, square % across);
        size += 1;
        part.across = part.across.start.min(column)..part.across.end.max(column + 1);
        part.down = part.down.start.min(row)..part.down.end.max(row + 1);
        let next = [
            row.checked_sub(1).map(|row| (row, column)),
            Some((row + 1, column)).filter(|(row, _)| *row < down),
            column.checked_sub(1).map(|column| (row, column)),
            Some((row, column + 1)).filter(|(_, column)| *column < across),
        ];
        for (row, column) in next.into_iter().flatten() {
            if std::mem::take(&mut kept[row * across + column]) {
                waiting.push(row * across + column);
            }
        }
    }
    (part, size)
}

/// Whether a small square is of a photograph, or light already.
fn is_left(picture: &Greys, owner: &[u8], mine: u8, square: &Area) -> bool {
    let mut counts = [0_usize; 32];
    let mut all = 0;
    for y in square.down.clone() {
        let row = y * picture.width;
        for at in row + square.across.start..row + square.across.end {
            if owner[at] == mine {
                counts[usize::from(picture.bytes[at] / 8)] += 1;
                all += 1;
            }
        }
    }
    if all * 2 <= square.width() * square.height() {
        return false;
    }
    // Two greys side by side count as one, since a flat grey can fall on the
    // line between them.
    let most = counts
        .windows(2)
        .map(|pair| pair[0] + pair[1])
        .max()
        .unwrap_or(0);
    // Words, however close they are set, leave most of a square dark.
    let lit: usize = counts[usize::from(LIGHT / 8)..].iter().sum();
    most * 5 < all * 2 || lit * 2 > all
}

/// Moves the sides of a rectangle found in squares to where the picture in it
/// ends, which is where the dark round it begins.
fn edges(found: &Area, picture: &Greys, within: &Area) -> Area {
    let wider = |inner: &Range<usize>, outer: &Range<usize>| {
        inner.start.saturating_sub(2 * STEP).max(outer.start)..(inner.end + 2 * STEP).min(outer.end)
    };
    let wide = Area {
        across: wider(&found.across, &within.across),
        down: wider(&found.down, &within.down),
    };
    let mut counts = [0_usize; 256];
    for y in wide.down.clone() {
        for x in wide.across.clone() {
            if !found.holds(x, y) {
                counts[usize::from(picture.bytes[y * picture.width + x])] += 1;
            }
        }
    }
    let round = most_of(&counts);
    if counts[round] == 0 {
        return found.clone();
    }
    // Panels next to each other in a dark window are nearly alike.
    let alike = if round < 100 {
        0..=round + 24
    } else {
        round - 6..=round + 6
    };
    // Whether a line of points is of the dark round the picture.
    let is_round = |x: Range<usize>, y: Range<usize>| {
        let all = x.len() * y.len();
        let near = y
            .flat_map(|y| x.clone().map(move |x| y * picture.width + x))
            .filter(|at| alike.contains(&usize::from(picture.bytes[*at])))
            .count();
        near * 10 >= all * 8
    };
    let is_column = |x: usize| is_round(only(x), found.down.clone());
    let is_row = |y: usize| is_round(found.across.clone(), only(y));
    Area {
        across: moved(&found.across, &wide.across, is_column),
        down: moved(&found.down, &wide.down, is_row),
    }
}

/// A span with its ends moved out to the first line that is of what is round
/// it, or in past the ones that are.
fn moved(
    found: &Range<usize>,
    wide: &Range<usize>,
    is_round: impl Fn(usize) -> bool,
) -> Range<usize> {
    let (mut start, mut end) = (found.start, found.end);
    while start > wide.start && !is_round(start - 1) {
        start -= 1;
    }
    while start < found.start + STEP && is_round(start) {
        start += 1;
    }
    while end < wide.end && !is_round(end) {
        end += 1;
    }
    while end > found.end - STEP && is_round(end - 1) {
        end -= 1;
    }
    start..end
}

// MARK: Edges and corners

/// A dark window's frame without the desktop at its sides. The window seldom
/// begins on a whole point of the picture, and the light one left inside its
/// frame would be a black line down the side of it.
fn inside(picture: &Greys, area: &Area) -> Area {
    let is_desktop = |x: Range<usize>, y: Range<usize>| {
        let all = x.len() * y.len();
        let lit = y
            .flat_map(|y| x.clone().map(move |x| y * picture.width + x))
            .filter(|at| picture.bytes[*at] >= LIGHT)
            .count();
        lit * 10 > all * 6
    };
    let mut made = area.clone();
    for _ in 0..2 {
        let (x, y) = (made.across.clone(), made.down.clone());
        if is_desktop(only(x.start), area.down.clone()) {
            made.across.start += 1;
        }
        if is_desktop(x.end - 1..x.end, area.down.clone()) {
            made.across.end -= 1;
        }
        if is_desktop(area.across.clone(), only(y.start)) {
            made.down.start += 1;
        }
        if is_desktop(area.across.clone(), y.end - 1..y.end) {
            made.down.end -= 1;
        }
    }
    made
}

/// The points inside a window's frame that are outside its rounded corners.
/// The light desktop shows there, and turned over it would be four black
/// specks.
fn corners(picture: &Greys, area: &Area) -> HashSet<usize> {
    let mut found = HashSet::new();
    let (wide, high) = (area.width().min(CORNER), area.height().min(CORNER));
    for (is_right, is_low) in [(false, false), (true, false), (false, true), (true, true)] {
        // Each row runs on from the corner until the window begins, and the
        // first that is window from its start ends it.
        for away in 0..high {
            let y = if is_low {
                area.down.end - 1 - away
            } else {
                area.down.start + away
            };
            let lit = (0..wide)
                .map(|along| {
                    let x = if is_right {
                        area.across.end - 1 - along
                    } else {
                        area.across.start + along
                    };
                    y * picture.width + x
                })
                .take_while(|at| picture.bytes[*at] >= LIGHT)
                .collect::<Vec<_>>();
            if lit.is_empty() {
                break;
            }
            found.extend(lit);
        }
    }
    found
}

/// A single row or column.
#[allow(clippy::range_plus_one)]
fn only(place: usize) -> Range<usize> {
    place..place + 1
}

/// The same picture made to be `width` across, each dot of it the middle of
/// all those it stands for. One already as small is left as it is.
#[must_use]
pub fn smaller(picture: &Greys, width: usize) -> Greys {
    if picture.width <= width || width == 0 {
        return picture.clone();
    }
    let height = (picture.height * width / picture.width).max(1);
    // How much of each dot of the small picture every dot of the large one is
    // worth, in whole numbers, first across and then down.
    let rows = |from: &[u8], across: usize, down: usize, to: usize| {
        let mut out = vec![0_u8; to * down];
        for column in 0..to {
            let (start, end) = (column * across, (column + 1) * across);
            for row in 0..down {
                let mut sum = 0;
                for at in start / to..end.div_ceil(to) {
                    let shares = end.min((at + 1) * to) - start.max(at * to);
                    sum += usize::from(from[row * across + at]) * shares;
                }
                out[row * to + column] = u8::try_from(sum / across).unwrap_or(255);
            }
        }
        out
    };
    let turned = |from: &[u8], across: usize, down: usize| {
        let mut out = vec![0; from.len()];
        for y in 0..down {
            for x in 0..across {
                out[x * down + y] = from[y * across + x];
            }
        }
        out
    };
    let narrow = rows(&picture.bytes, picture.width, picture.height, width);
    let turned_once = turned(&narrow, width, picture.height);
    let short = rows(&turned_once, picture.height, width, height);
    Greys {
        bytes: turned(&short, height, width),
        width,
        height,
    }
}
