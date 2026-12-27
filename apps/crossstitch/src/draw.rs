//! The chart as pictures: ten stitches square to sew from, a part of the
//! chart to find a place in, and the whole of it.

use crate::chart::{Chart, Thread};
use crate::progress::Progress;
use crate::signs::Signs;

const PAPER: u8 = 255;
const INK: u8 = 0;
/// The square of a stitch that is sewn. Dark enough to stand out from paper
/// across a room, light enough that its sign still reads in white.
const SEWN: u8 = 130;
/// Signs of the other threads while one is chosen. They are there to count
/// from and not to be read.
const BEHIND: u8 = 196;
const RULE: u8 = 160;

pub struct Canvas {
    pub width: u16,
    pub height: u16,
    pub grey: Vec<u8>,
}

impl Canvas {
    fn new(width: u16, height: u16) -> Self {
        Self {
            width,
            height,
            grey: vec![PAPER; usize::from(width) * usize::from(height)],
        }
    }

    fn fill(&mut self, x: i32, y: i32, width: i32, height: i32, tone: u8) {
        let across = |at: i32| usize::try_from(at.clamp(0, i32::from(self.width))).unwrap_or(0);
        let down = |at: i32| usize::try_from(at.clamp(0, i32::from(self.height))).unwrap_or(0);
        let (left, right) = (across(x), across(x + width));
        if right <= left {
            return;
        }
        for row in down(y)..down(y + height) {
            let start = row * usize::from(self.width);
            self.grey[start + left..start + right].fill(tone);
        }
    }

    fn outline(&mut self, x: i32, y: i32, width: i32, height: i32, pen: i32, tone: u8) {
        self.fill(x, y, width, pen, tone);
        self.fill(x, y + height - pen, width, pen, tone);
        self.fill(x, y, pen, height, tone);
        self.fill(x + width - pen, y, pen, height, tone);
    }

    /// Lays `tone` over one pixel, as strongly as `cover` says.
    fn blend(&mut self, x: i32, y: i32, tone: u8, cover: u8) {
        if x < 0 || y < 0 || x >= i32::from(self.width) || y >= i32::from(self.height) {
            return;
        }
        let at = usize::try_from(y * i32::from(self.width) + x).unwrap_or(0);
        let (under, cover) = (u32::from(self.grey[at]), u32::from(cover));
        let mixed = (under * (255 - cover) + u32::from(tone) * cover + 127) / 255;
        self.grey[at] = u8::try_from(mixed).unwrap_or(PAPER);
    }

    fn stamp(&mut self, x: i32, y: i32, size: u16, ink: &[u8], tone: u8) {
        for (at, cover) in ink.iter().enumerate() {
            if *cover > 0 {
                let across = i32::try_from(at % usize::from(size)).unwrap_or(0);
                let down = i32::try_from(at / usize::from(size)).unwrap_or(0);
                self.blend(x + across, y + down, tone, *cover);
            }
        }
    }

    /// A line from point to point with a rounded end, and a rim of paper so
    /// it shows over whatever it crosses.
    fn stroke(&mut self, from: (i32, i32), to: (i32, i32), pen: f32, tone: u8, clip: [i32; 4]) {
        let reach = pen / 2.0 + 2.0;
        #[allow(clippy::cast_possible_truncation)]
        let margin = reach.ceil() as i32;
        let [left, top, right, bottom] = clip;
        let (x1, y1) = (real(from.0), real(from.1));
        let (across, down) = (real(to.0) - x1, real(to.1) - y1);
        let long = (across * across + down * down).max(1.0);
        for y in (from.1.min(to.1) - margin).max(top)..(from.1.max(to.1) + margin).min(bottom) {
            for x in (from.0.min(to.0) - margin).max(left)..(from.0.max(to.0) + margin).min(right) {
                let (px, py) = (real(x) + 0.5 - x1, real(y) + 0.5 - y1);
                let along = ((px * across + py * down) / long).clamp(0.0, 1.0);
                let away = (px - along * across).hypot(py - along * down);
                if away < pen / 2.0 {
                    self.blend(x, y, tone, 255);
                } else if away < reach {
                    self.blend(x, y, PAPER, 255);
                }
            }
        }
    }

    /// Digits with their feet at `foot`, centred on `middle`.
    fn number(&mut self, number: usize, middle: i32, foot: i32, cap: u16) {
        let (digits, wide) = figures(number, cap);
        // The last column can be narrower than its number, which then moves in
        // from the edge instead of losing part of a digit.
        let left = (middle - wide / 2)
            .min(i32::from(self.width) - wide - 3)
            .max(3);
        self.figures(digits, left, foot, cap);
    }

    /// Digits with their feet at `foot`, the last of them ending at `right`.
    fn number_before(&mut self, number: usize, right: i32, foot: i32, cap: u16) {
        let (digits, wide) = figures(number, cap);
        self.figures(digits, (right - wide).max(0), foot, cap);
    }

    fn figures(&mut self, digits: Vec<Digit>, left: i32, foot: i32, cap: u16) {
        let gap = between(cap);
        let mut x = left;
        for digit in digits {
            let top = foot - digit.height;
            for (at, ink) in digit.ink.iter().enumerate() {
                let at = i32::try_from(at).unwrap_or(0);
                self.blend(x + at % digit.width, top + at / digit.width, INK, *ink);
            }
            x += digit.width + gap;
        }
    }
}

fn real(number: i32) -> f32 {
    // Pixel places on a panel, a few thousand at most.
    #[allow(clippy::cast_precision_loss)]
    let number = number as f32;
    number
}

struct Digit {
    width: i32,
    height: i32,
    ink: Vec<u8>,
}

/// One digit cut down to its ink, since the box it is drawn in is wide
/// enough for any capital.
fn digit(character: char, cap: u16) -> Option<Digit> {
    let (width, height, grey) = kobo_text::display_letter(character, u32::from(cap))?;
    let (width, height) = (usize::try_from(width).ok()?, usize::try_from(height).ok()?);
    let inked = |at: usize| grey[at] < 200;
    let columns: Vec<usize> = (0..width)
        .filter(|column| (0..height).any(|row| inked(row * width + column)))
        .collect();
    let rows: Vec<usize> = (0..height)
        .filter(|row| (0..width).any(|column| inked(row * width + column)))
        .collect();
    let (left, right) = (*columns.first()?, *columns.last()?);
    let (top, foot) = (*rows.first()?, *rows.last()?);
    let mut ink = Vec::with_capacity((right - left + 1) * (foot - top + 1));
    for row in top..=foot {
        ink.extend(
            grey[row * width + left..=row * width + right]
                .iter()
                .map(|grey| 255 - grey),
        );
    }
    Some(Digit {
        width: i32::try_from(right - left + 1).ok()?,
        height: i32::try_from(foot - top + 1).ok()?,
        ink,
    })
}

/// Which squares a picture shows and where they are in it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Grid {
    /// The square at the top left.
    pub column: u16,
    pub row: u16,
    pub across: u16,
    pub down: u16,
    /// Pixels a square.
    pub cell: u16,
    /// Room for the numbers, above and to the left.
    pub gutter: u16,
}

/// Where a tap on a chart landed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Hit {
    Square(u16, u16),
    /// The number beside a row, by the row's place in the chart.
    Row(u16),
    /// The number above a column.
    Column(u16),
    /// A sign in the strip under the chart, by its place in the strip.
    Sign(usize),
}

impl Grid {
    pub fn width(&self) -> u16 {
        self.gutter + self.across * self.cell + 3
    }

    pub fn height(&self) -> u16 {
        self.gutter + self.down * self.cell + 3
    }

    pub fn hit(&self, x: u32, y: u32) -> Option<Hit> {
        let place = |at: u32, count: u16| {
            let at = u16::try_from(at).ok()?.checked_sub(self.gutter)? / self.cell;
            (at < count).then_some(at)
        };
        match (place(x, self.across), place(y, self.down)) {
            (Some(across), Some(down)) => Some(Hit::Square(self.column + across, self.row + down)),
            (None, Some(down)) if x < u32::from(self.gutter) => Some(Hit::Row(self.row + down)),
            (Some(across), None) if y < u32::from(self.gutter) => {
                Some(Hit::Column(self.column + across))
            }
            _ => None,
        }
    }
}

/// The strip under a block: the threads in it, each a sign to tap with the
/// number still to sew beneath.
pub struct Strip {
    pub threads: Vec<(u8, usize)>,
}

impl Strip {
    /// How much taller a strip makes a picture.
    pub fn height(grid: &Grid) -> u16 {
        grid.cell / 3 + grid.cell + grid.cell / 2
    }

    fn top(grid: &Grid) -> u16 {
        grid.height() + grid.cell / 3
    }

    pub fn hit(&self, grid: &Grid, x: u32, y: u32) -> Option<Hit> {
        if y < u32::from(Self::top(grid)) {
            return None;
        }
        let slot = u16::try_from(x).ok()?.checked_sub(grid.gutter)? / grid.cell;
        let slot = usize::from(slot);
        (slot < self.threads.len()).then_some(Hit::Sign(slot))
    }
}

pub struct Look<'a> {
    pub chart: &'a Chart,
    pub progress: &'a Progress,
    /// The one thread being sewn, counted from 1.
    pub chosen: Option<u8>,
}

/// Draws the squares in `grid`, numbered along the top and the side.
///
/// `numbers` is how tall the numbers stand, and `every` how many squares
/// apart they are.
pub fn squares(
    look: &Look<'_>,
    signs: &mut Signs,
    grid: &Grid,
    numbers: u16,
    every: u16,
    strip: Option<&Strip>,
) -> Canvas {
    let chart = look.chart;
    let taller = strip.map_or(0, |_| Strip::height(grid));
    let mut canvas = Canvas::new(grid.width(), grid.height() + taller);
    let (cell, gutter) = (i32::from(grid.cell), i32::from(grid.gutter));
    let across = grid.across.min(chart.width.saturating_sub(grid.column));
    let down = grid.down.min(chart.height.saturating_sub(grid.row));
    for row in 0..down {
        for column in 0..across {
            let at = (grid.column + column, grid.row + row);
            let corner = (
                gutter + i32::from(column) * cell,
                gutter + i32::from(row) * cell,
            );
            square(&mut canvas, look, signs, at, corner, grid.cell);
        }
    }

    let (right, foot) = (
        gutter + i32::from(across) * cell,
        gutter + i32::from(down) * cell,
    );
    // Light lines first, so that a heavy one is never cut by one.
    for heavy in [false, true] {
        for column in 0..=across {
            let ten = (grid.column + column) % 10 == 0 || column == across;
            if ten == heavy {
                let (pen, tone) = if heavy { (3, INK) } else { (1, RULE) };
                let x = gutter + i32::from(column) * cell;
                canvas.fill(x, gutter, pen, foot - gutter + 3 * i32::from(heavy), tone);
            }
        }
        for row in 0..=down {
            let ten = (grid.row + row) % 10 == 0 || row == down;
            if ten == heavy {
                let (pen, tone) = if heavy { (3, INK) } else { (1, RULE) };
                let y = gutter + i32::from(row) * cell;
                canvas.fill(gutter, y, right - gutter + 3 * i32::from(heavy), pen, tone);
            }
        }
    }
    extras(&mut canvas, look, grid, [gutter, gutter, right, foot]);

    // Numbers keep clear of the marks for the middle of the chart, which stand
    // between them and the squares.
    let clear = gutter - mark_size(gutter) - 4;
    for column in 0..across {
        let shown = grid.column + column + 1;
        if shown % every == 0 {
            let middle = gutter + i32::from(column) * cell + cell / 2;
            canvas.number(usize::from(shown), middle, clear, numbers);
        }
    }
    for row in 0..down {
        let shown = grid.row + row + 1;
        if shown % every == 0 {
            let foot = gutter + i32::from(row) * cell + (cell + i32::from(numbers)) / 2;
            canvas.number_before(usize::from(shown), clear, foot, numbers);
        }
    }
    centre(&mut canvas, look, grid);
    if let Some(strip) = strip {
        draw_strip(&mut canvas, look, signs, grid, strip);
    }
    canvas
}

/// One square of the chart, with its sign and whether it is sewn.
fn square(
    canvas: &mut Canvas,
    look: &Look<'_>,
    signs: &mut Signs,
    at: (u16, u16),
    corner: (i32, i32),
    cell: u16,
) {
    let place = look.chart.place(at.0, at.1);
    let thread = look.chart.squares[place];
    if thread == 0 {
        return;
    }
    let sewn = look.progress.is_done(place);
    let behind = look.chosen.is_some_and(|chosen| chosen != thread);
    let part = u32::try_from(place).ok().and_then(|place| {
        let parts = &look.chart.parts;
        let at = parts.binary_search_by_key(&place, |part| part.at).ok()?;
        parts.get(at)
    });
    let side = i32::from(cell);
    let ground = match (sewn, behind) {
        (true, false) => SEWN,
        (true, true) => 226,
        (false, _) => PAPER,
    };
    canvas.fill(corner.0, corner.1, side, side, ground);
    let sign = signs.sign(thread, cell);
    let ink = match (sewn, behind) {
        (true, _) if sign.reversed && !behind => INK,
        (true, _) => PAPER,
        (false, true) => BEHIND,
        (false, false) => INK,
    };
    let Some(part) = part else {
        if sign.reversed && !sewn {
            canvas.fill(corner.0, corner.1, side, side, ink);
            canvas.stamp(corner.0, corner.1, cell, &sign.ink, PAPER);
        } else {
            canvas.stamp(corner.0, corner.1, cell, &sign.ink, ink);
        }
        return;
    };
    // Two halves, each with its sign small in its own corner. A half whose
    // thread was put on a dark square elsewhere is drawn plain here, since
    // half a dark square would hide the line between them.
    let small = cell / 2;
    let far = side - i32::from(small);
    let corners = if part.falling {
        [(far, 0), (0, far)]
    } else {
        [(0, 0), (far, far)]
    };
    for (thread, (across, down)) in [part.first, part.second].into_iter().zip(corners) {
        if thread != 0 {
            let ink = if look.chosen.is_some_and(|chosen| chosen != thread) {
                BEHIND
            } else {
                ink
            };
            let sign = signs.sign(thread, small);
            canvas.stamp(corner.0 + across, corner.1 + down, small, &sign.ink, ink);
        }
    }
    let ends = if part.falling {
        ((0, 0), (side, side))
    } else {
        ((side, 0), (0, side))
    };
    let on = |(x, y): (i32, i32)| (corner.0 + x, corner.1 + y);
    let clip = [corner.0, corner.1, corner.0 + side, corner.1 + side];
    canvas.stroke(on(ends.0), on(ends.1), 2.0, INK, clip);
}

/// Backstitches and knots, over the squares they lie on.
fn extras(canvas: &mut Canvas, look: &Look<'_>, grid: &Grid, clip: [i32; 4]) {
    let on = |(across, down): (u16, u16)| {
        let place = |at: u16, start: u16| {
            i32::from(grid.gutter)
                + (i32::from(at) - i32::from(start) * 10) * i32::from(grid.cell) / 10
        };
        (place(across, grid.column), place(down, grid.row))
    };
    let tone = |thread: u8| match look.chosen {
        Some(chosen) if chosen != thread => BEHIND,
        _ => INK,
    };
    let pen = (f32::from(grid.cell) / 10.0).max(3.0);
    let shown = |(x, y): (i32, i32)| {
        let near = i32::from(grid.cell);
        x > clip[0] - near && x < clip[2] + near && y > clip[1] - near && y < clip[3] + near
    };
    for line in &look.chart.lines {
        let (from, to) = (on(line.from), on(line.to));
        // Either end near the grid, or a line long enough to cross it.
        let long = from.0.abs_diff(to.0).max(from.1.abs_diff(to.1)) > u32::from(grid.cell) * 2;
        if shown(from) || shown(to) || long {
            canvas.stroke(from, to, pen, tone(line.thread), clip);
        }
    }
    for knot in &look.chart.knots {
        let at = on(knot.at);
        if shown(at) {
            canvas.stroke(at, at, f32::from(grid.cell) / 2.6, tone(knot.thread), clip);
        }
    }
}

/// The digits of a number, and how wide they stand side by side.
fn figures(number: usize, cap: u16) -> (Vec<Digit>, i32) {
    let digits: Vec<Digit> = number
        .to_string()
        .chars()
        .filter_map(|c| digit(c, cap))
        .collect();
    let gap = between(cap);
    let wide = digits.iter().map(|digit| digit.width + gap).sum::<i32>() - gap;
    (digits, wide)
}

/// The space between two digits.
fn between(cap: u16) -> i32 {
    (i32::from(cap) / 8).max(1)
}

/// How far a mark for the middle of the chart reaches out from the squares.
fn mark_size(gutter: i32) -> i32 {
    (gutter / 7).max(5)
}

/// Arrowheads in the margins at the middle of the chart, where a printed
/// chart has them and where most people start.
fn centre(canvas: &mut Canvas, look: &Look<'_>, grid: &Grid) {
    let gutter = i32::from(grid.gutter);
    let size = mark_size(gutter);
    let middle = |length: u16, start: u16, shown: u16| {
        // Twice the place, so an odd chart's middle can fall within a square.
        let at = i32::from(length) - 2 * i32::from(start);
        // A middle on the edge between two parts is marked on the later one,
        // where the whole mark has room.
        (at >= 0 && at < 2 * i32::from(shown)).then(|| gutter + at * i32::from(grid.cell) / 2)
    };
    if let Some(x) = middle(look.chart.width, grid.column, grid.across) {
        for step in 0..size {
            let half = size - step;
            canvas.fill(x - half, gutter - size + step - 1, 2 * half + 1, 1, INK);
        }
    }
    if let Some(y) = middle(look.chart.height, grid.row, grid.down) {
        for step in 0..size {
            let half = size - step;
            canvas.fill(gutter - size + step - 1, y - half, 1, 2 * half + 1, INK);
        }
    }
}

fn draw_strip(canvas: &mut Canvas, look: &Look<'_>, signs: &mut Signs, grid: &Grid, strip: &Strip) {
    let cell = i32::from(grid.cell);
    let top = i32::from(Strip::top(grid));
    for (slot, (thread, left)) in strip.threads.iter().enumerate() {
        let x = i32::from(grid.gutter) + i32::try_from(slot).unwrap_or(0) * cell;
        let sign = signs.sign(*thread, grid.cell);
        if sign.reversed {
            canvas.fill(x + 3, top + 3, cell - 6, cell - 6, INK);
            canvas.stamp(x, top, grid.cell, &sign.ink, PAPER);
        } else {
            canvas.stamp(x, top, grid.cell, &sign.ink, INK);
        }
        if look.chosen == Some(*thread) {
            canvas.outline(x, top, cell, cell, (cell / 18).max(3), INK);
        }
        let cap = grid.cell / 4;
        let foot = top + cell + cell / 8 + i32::from(cap);
        canvas.number(*left, x + cell / 2, foot, cap);
    }
}

/// The grey of every square as if the whole chart were sewn.
pub fn shades(look: &Look<'_>) -> Vec<u8> {
    let greys: Vec<u8> = look.chart.threads.iter().map(finished).collect();
    look.chart
        .squares
        .iter()
        .map(|thread| {
            usize::from(*thread)
                .checked_sub(1)
                .and_then(|thread| greys.get(thread).copied())
                .unwrap_or(PAPER)
        })
        .collect()
}

/// A white thread on white cloth still needs to show that there is something
/// to sew.
fn finished(thread: &Thread) -> u8 {
    thread.grey().min(225)
}

/// The whole chart, `scale` pixels a square, with a frame round the block
/// last open.
pub fn whole(look: &Look<'_>, scale: u16, last: (u16, u16)) -> Canvas {
    let chart = look.chart;
    let mut canvas = Canvas::new(chart.width * scale + 3, chart.height * scale + 3);
    let side = i32::from(scale);
    let started = look.progress.count() > 0;
    // A shade between the thread's and paper, `strength` hundredths of it.
    let shade = |grey: u8, strength: u32| {
        u8::try_from(255 - (255 - u32::from(grey)) * strength / 100).unwrap_or(PAPER)
    };
    let greys = shades(look);
    for row in 0..chart.height {
        for column in 0..chart.width {
            let place = chart.place(column, row);
            let thread = chart.squares[place];
            if thread == 0 {
                continue;
            }
            let grey = greys[place];
            let sewn = look.progress.is_done(place);
            let tone = match look.chosen {
                Some(chosen) if chosen == thread && !sewn => INK,
                Some(_) => shade(grey, 14),
                None if sewn || !started => grey,
                None => shade(grey, 38),
            };
            let (x, y) = (i32::from(column) * side, i32::from(row) * side);
            canvas.fill(x, y, side, side, tone);
        }
    }
    let every = if scale >= 4 { 10 } else { 50 };
    let (width, height) = (i32::from(canvas.width), i32::from(canvas.height));
    for column in (every..chart.width).step_by(usize::from(every)) {
        canvas.fill(i32::from(column) * side, 0, 1, height, RULE);
    }
    for row in (every..chart.height).step_by(usize::from(every)) {
        canvas.fill(0, i32::from(row) * side, width, 1, RULE);
    }
    canvas.outline(0, 0, width, height, 2, INK);
    let (x, y) = (i32::from(last.0) * 10 * side, i32::from(last.1) * 10 * side);
    let (wide, tall) = (
        (10 * side + 1).min(width - x),
        (10 * side + 1).min(height - y),
    );
    canvas.outline(x - 2, y - 2, wide + 4, tall + 4, 2, PAPER);
    canvas.outline(x, y, wide, tall, 4, INK);
    canvas
}

/// One sign alone, for a row of the key.
pub fn sign(signs: &mut Signs, thread: u8, size: u16) -> Canvas {
    let mut canvas = Canvas::new(size, size);
    let edge = i32::from(size);
    let sign = signs.sign(thread, size);
    if sign.reversed {
        canvas.fill(0, 0, edge, edge, INK);
        canvas.stamp(0, 0, size, &sign.ink, PAPER);
    } else {
        canvas.stamp(0, 0, size, &sign.ink, INK);
        canvas.outline(0, 0, edge, edge, 2, INK);
    }
    canvas
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chart::tests::sample;

    const GRID: Grid = Grid {
        column: 0,
        row: 0,
        across: 10,
        down: 10,
        cell: 60,
        gutter: 50,
    };

    fn drawn(progress: &Progress, chosen: Option<u8>) -> Canvas {
        let chart = sample();
        let look = Look {
            chart: &chart,
            progress,
            chosen,
        };
        squares(&look, &mut Signs::default(), &GRID, 20, 1, None)
    }

    #[test]
    fn a_number_wider_than_the_last_column_is_drawn_whole() {
        let ink = |middle: i32| {
            let mut canvas = Canvas::new(200, 60);
            canvas.number(30, middle, 40, 30);
            canvas.grey.iter().filter(|grey| **grey < 128).count()
        };
        assert!(ink(100) > 0);
        assert_eq!(ink(195), ink(100));
        assert_eq!(ink(2), ink(100));
    }

    #[test]
    fn three_digits_beside_a_row_keep_clear_of_the_mark_for_the_middle() {
        // The heights and margins of the two panels, 300 and 212 to an inch.
        for (cap, gutter) in [(22, 80), (15, 55)] {
            for number in [100, 288, 400, 888] {
                let (_, wide) = figures(number, cap);
                assert!(wide <= gutter - mark_size(gutter) - 4, "{number} at {cap}");
            }
        }
    }

    /// The darkest and the average tone inside one square.
    fn tones(canvas: &Canvas, column: u16, row: u16) -> (u8, u32) {
        let mut darkest = 255;
        let mut sum = 0;
        for y in 4..GRID.cell - 2 {
            for x in 4..GRID.cell - 2 {
                let at = usize::from(GRID.gutter + row * GRID.cell + y) * usize::from(canvas.width)
                    + usize::from(GRID.gutter + column * GRID.cell + x);
                darkest = darkest.min(canvas.grey[at]);
                sum += u32::from(canvas.grey[at]);
            }
        }
        (
            darkest,
            sum / u32::from(GRID.cell - 6) / u32::from(GRID.cell - 6),
        )
    }

    #[test]
    fn a_tap_finds_the_square_the_row_the_column_or_nothing() {
        assert_eq!(GRID.hit(50, 50), Some(Hit::Square(0, 0)));
        assert_eq!(GRID.hit(649, 649), Some(Hit::Square(9, 9)));
        assert_eq!(GRID.hit(20, 180), Some(Hit::Row(2)));
        assert_eq!(GRID.hit(180, 20), Some(Hit::Column(2)));
        assert_eq!(GRID.hit(10, 10), None);
        assert_eq!(GRID.hit(300, 660), None);
        let second = Grid {
            column: 20,
            row: 10,
            ..GRID
        };
        assert_eq!(second.hit(111, 50), Some(Hit::Square(21, 10)));
        let strip = Strip {
            threads: vec![(1, 4), (2, 1)],
        };
        assert_eq!(strip.hit(&GRID, 115, 700), Some(Hit::Sign(1)));
        assert_eq!(strip.hit(&GRID, 400, 700), None);
        assert_eq!(strip.hit(&GRID, 115, 300), None);
    }

    #[test]
    fn a_sewn_square_is_dark_with_a_light_sign_and_an_open_one_the_other_way_round() {
        let chart = sample();
        let mut progress = Progress::new(&chart);
        let open = drawn(&progress, None);
        progress.set(0, true);
        let sewn = drawn(&progress, None);
        assert_eq!(tones(&open, 0, 0).0, INK);
        assert_eq!(tones(&sewn, 0, 0).0, SEWN);
        assert!(tones(&sewn, 0, 0).1 < tones(&open, 0, 0).1);
        assert_eq!(tones(&open, 5, 5), (PAPER, 255), "bare cloth is bare");
    }

    #[test]
    fn choosing_a_thread_leaves_the_others_faint() {
        let chart = sample();
        let progress = Progress::new(&chart);
        let canvas = drawn(&progress, Some(2));
        assert_eq!(tones(&canvas, 0, 0).0, BEHIND);
    }

    #[test]
    fn every_block_and_the_whole_chart_draw_without_leaving_the_picture() {
        let chart = sample();
        let progress = Progress::new(&chart);
        let look = Look {
            chart: &chart,
            progress: &progress,
            chosen: None,
        };
        let strip = Strip {
            threads: vec![(1, 2), (2, 1)],
        };
        for row in [0, 10] {
            for column in [0, 10, 20] {
                let grid = Grid {
                    column,
                    row,
                    ..GRID
                };
                let canvas = squares(&look, &mut Signs::default(), &grid, 20, 1, Some(&strip));
                assert_eq!(
                    canvas.grey.len(),
                    usize::from(canvas.width) * usize::from(canvas.height)
                );
            }
        }
        for scale in [1, 2, 9] {
            let canvas = whole(&look, scale, (2, 1));
            assert_eq!(canvas.width, 23 * scale + 3);
        }
        assert!(sign(&mut Signs::default(), 90, 118).grey.contains(&PAPER));
    }
}
