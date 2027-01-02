//! Filled outlines, and the canvas they are painted on.
//!
//! Edges are soft, because the panel draws text the same way and a card with
//! stepped corners beside smooth letters looks broken. Every coordinate is in
//! pixels of the canvas, and anything outside it is dropped, so a caller can
//! hang a card over an edge without checking.

// Pixels and fractions of them. Nothing here is larger than a panel, so no
// conversion can lose anything that would show.
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss
)]

/// The panel's paper and ink.
pub const PAPER: u8 = 255;
pub const INK: u8 = 0;

/// Lines looked at in each row of pixels. More stops showing at sixteen greys.
const LINES: i32 = 4;

pub(crate) type Point = (f32, f32);

/// How much of each pixel in a box is covered, from 0 to 255.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Mask {
    width: i32,
    height: i32,
    cover: Vec<u8>,
}

fn area(width: i32, height: i32) -> usize {
    usize::try_from(width).unwrap_or(0) * usize::try_from(height).unwrap_or(0)
}

impl Mask {
    #[must_use]
    pub fn empty(width: i32, height: i32) -> Self {
        let (width, height) = (width.max(0), height.max(0));
        Self {
            width,
            height,
            cover: vec![0; area(width, height)],
        }
    }

    #[must_use]
    pub const fn width(&self) -> i32 {
        self.width
    }

    #[must_use]
    pub const fn height(&self) -> i32 {
        self.height
    }

    #[must_use]
    pub fn at(&self, x: i32, y: i32) -> u8 {
        if x < 0 || y < 0 || x >= self.width || y >= self.height {
            return 0;
        }
        self.cover[(y * self.width + x) as usize]
    }

    pub(crate) fn set(&mut self, x: i32, y: i32, value: u8) {
        if x >= 0 && y >= 0 && x < self.width && y < self.height {
            self.cover[(y * self.width + x) as usize] = value;
        }
    }

    /// The ink in it, in whole pixels.
    #[must_use]
    pub fn ink(&self) -> f32 {
        self.cover.iter().map(|&c| f32::from(c)).sum::<f32>() / 255.0
    }

    /// The same drawing upside down, as the lower pips of a card are.
    #[must_use]
    pub fn turned(mut self) -> Self {
        self.cover.reverse();
        self
    }

    /// Adds another mask of the same size, or takes it away.
    pub(crate) fn combine(&mut self, other: &Self, add: bool) {
        for (mine, &theirs) in self.cover.iter_mut().zip(&other.cover) {
            let kept = blend(*mine, 0, theirs);
            *mine = if add {
                kept.saturating_add(theirs)
            } else {
                kept
            };
        }
    }

    /// Fills outlines, counting overlaps once whichever way each was drawn.
    #[must_use]
    pub fn filled(width: i32, height: i32, polygons: &[Vec<Point>]) -> Self {
        let mut mask = Self::empty(width, height);
        if mask.cover.is_empty() {
            return mask;
        }
        let crossings = crossings(polygons, height * LINES);
        let mut row = vec![0.0_f32; width as usize];
        let mut next = 0;
        for y in 0..height {
            row.fill(0.0);
            for line in y * LINES..(y + 1) * LINES {
                let mut winding = 0;
                let mut start = 0.0;
                while let Some(&(_, x, way)) = crossings.get(next).filter(|c| c.0 == line) {
                    next += 1;
                    if winding == 0 {
                        start = x;
                    }
                    winding += way;
                    if winding == 0 {
                        span(&mut row, start, x);
                    }
                }
            }
            let from = (y * width) as usize;
            for (cover, amount) in mask.cover[from..from + width as usize].iter_mut().zip(&row) {
                *cover = (amount * 255.0 / LINES as f32).round().clamp(0.0, 255.0) as u8;
            }
        }
        mask
    }

    /// A rectangle with round corners, as large as the box.
    #[must_use]
    pub fn rounded(width: i32, height: i32, radius: f32) -> Self {
        Self::filled(
            width,
            height,
            &[corners(0.0, 0.0, width as f32, height as f32, radius)],
        )
    }
}

/// Every place an edge crosses one of the lines looked at, in reading order.
fn crossings(polygons: &[Vec<Point>], lines: i32) -> Vec<(i32, f32, i32)> {
    let per = LINES as f32;
    let mut found = Vec::new();
    for polygon in polygons {
        let around = || {
            polygon
                .iter()
                .zip(polygon.iter().cycle().skip(1))
                .map(|(&a, &b)| (a, b))
        };
        // All outlines are walked the same way round, or two that overlap
        // could cancel out and leave a hole.
        let turn: f32 = around().map(|(a, b)| a.0 * b.1 - b.0 * a.1).sum();
        for (a, b) in around() {
            let (a, b) = if turn < 0.0 { (b, a) } else { (a, b) };
            if (a.1 - b.1).abs() < f32::EPSILON {
                continue;
            }
            let way = if b.1 > a.1 { 1 } else { -1 };
            let (top, foot) = (a.1.min(b.1), a.1.max(b.1));
            let mut line = ((top * per - 0.5).ceil() as i32).max(0);
            while line < lines {
                let y = (line as f32 + 0.5) / per;
                if y >= foot {
                    break;
                }
                found.push((line, a.0 + (b.0 - a.0) * (y - a.1) / (b.1 - a.1), way));
                line += 1;
            }
        }
    }
    found.sort_unstable_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
    found
}

/// Adds the part of each pixel between two places on one line.
fn span(row: &mut [f32], from: f32, to: f32) {
    let (from, to) = (from.max(0.0), to.min(row.len() as f32));
    if to <= from {
        return;
    }
    let first = from as usize;
    let last = (to as usize).min(row.len() - 1);
    if first == last {
        row[first] += to - from;
        return;
    }
    row[first] += (first + 1) as f32 - from;
    for pixel in &mut row[first + 1..last] {
        *pixel += 1.0;
    }
    row[last] += to - last as f32;
}

/// Outlines in units of a thousand, brought to a box of pixels.
pub(crate) fn scaled(polygons: &[Vec<Point>], width: i32, height: i32) -> Vec<Vec<Point>> {
    let (across, down) = (width as f32 / 1000.0, height as f32 / 1000.0);
    polygons
        .iter()
        .map(|polygon| {
            polygon
                .iter()
                .map(|&(x, y)| (x * across, y * down))
                .collect()
        })
        .collect()
}

/// The pieces that cover a line whose width changes along it: a four-sided
/// piece for each stretch and a disc at each joint.
pub(crate) fn polygons(line: &[(f32, f32, f32)]) -> Vec<Vec<Point>> {
    let mut pieces = Vec::new();
    for pair in line.windows(2) {
        let ((x0, y0, w0), (x1, y1, w1)) = (pair[0], pair[1]);
        let (dx, dy) = (x1 - x0, y1 - y0);
        let length = dx.hypot(dy);
        if length < 0.5 {
            continue;
        }
        let (nx, ny) = (-dy / length / 2.0, dx / length / 2.0);
        pieces.push(vec![
            (x0 + nx * w0, y0 + ny * w0),
            (x1 + nx * w1, y1 + ny * w1),
            (x1 - nx * w1, y1 - ny * w1),
            (x0 - nx * w0, y0 - ny * w0),
        ]);
    }
    for &(x, y, width) in line {
        pieces.push(arc(x, y, width / 2.0, 0.0, 360.0, 16));
    }
    pieces
}

fn arc(x: f32, y: f32, radius: f32, from: f32, sweep: f32, steps: u8) -> Vec<Point> {
    (0..=steps)
        .map(|step| {
            let angle = (from + sweep * f32::from(step) / f32::from(steps)).to_radians();
            (x + radius * angle.cos(), y + radius * angle.sin())
        })
        .collect()
}

fn corners(x: f32, y: f32, width: f32, height: f32, radius: f32) -> Vec<Point> {
    let r = radius.min(width / 2.0).min(height / 2.0).max(0.0);
    let (right, foot) = (x + width - r, y + height - r);
    [
        (right, y + r, -90.0),
        (right, foot, 0.0),
        (x + r, foot, 90.0),
        (x + r, y + r, 180.0),
    ]
    .into_iter()
    .flat_map(|(cx, cy, from)| arc(cx, cy, r, from, 90.0, 8))
    .collect()
}

/// Leaves an edge `wall` pixels thick and empties the middle.
pub(crate) fn hollow(mask: &Mask, wall: f32) -> Mask {
    let reach = wall.ceil() as i32;
    // How little a pixel this far off counts: nothing inside the wall's
    // reach, a part of it on the boundary.
    let near: Vec<(i32, i32, u8)> = (-reach..=reach)
        .flat_map(|dy| (-reach..=reach).map(move |dx| (dx, dy)))
        .filter_map(|(dx, dy)| {
            let beyond = ((dx as f32).hypot(dy as f32) - wall + 0.5).clamp(0.0, 1.0);
            (beyond < 1.0).then_some((dx, dy, (beyond * 255.0).round() as u8))
        })
        .collect();
    let mut out = mask.clone();
    for y in 0..mask.height {
        for x in 0..mask.width {
            let cover = mask.at(x, y);
            if cover == 0 {
                continue;
            }
            let mut inner = 255;
            for &(dx, dy, beyond) in &near {
                inner = inner.min(mask.at(x + dx, y + dy).max(beyond));
                if inner == 0 {
                    break;
                }
            }
            out.set(x, y, blend(cover, 0, inner));
        }
    }
    out
}

/// The value at a point between four pixels.
fn between((x, y): (f32, f32), at: impl Fn(i32, i32) -> f32) -> f32 {
    let (left, top) = (x.floor(), y.floor());
    let (right, down) = (x - left, y - top);
    let (left, top) = (left as i32, top as i32);
    let row = |y| at(left, y) * (1.0 - right) + at(left + 1, y) * right;
    row(top) * (1.0 - down) + row(top + 1) * down
}

/// `under`, with `tone` over it as thick as `cover` says.
fn blend(under: u8, tone: u8, cover: u8) -> u8 {
    let (under, tone, cover) = (u32::from(under), u32::from(tone), u32::from(cover));
    ((under * (255 - cover) + tone * cover + 127) / 255) as u8
}

/// A page of greys, ready to hand over as a picture.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Canvas {
    width: i32,
    height: i32,
    grey: Vec<u8>,
}

impl Canvas {
    #[must_use]
    pub fn new(width: i32, height: i32) -> Self {
        let (width, height) = (width.max(0), height.max(0));
        Self {
            width,
            height,
            grey: vec![PAPER; area(width, height)],
        }
    }

    /// A picture drawn elsewhere, a grey for each pixel. `None` when there are
    /// not that many greys.
    #[must_use]
    pub fn from_grey(width: i32, height: i32, grey: Vec<u8>) -> Option<Self> {
        let whole = width > 0 && height > 0 && grey.len() == area(width, height);
        whole.then_some(Self {
            width,
            height,
            grey,
        })
    }

    #[must_use]
    pub const fn width(&self) -> i32 {
        self.width
    }

    #[must_use]
    pub const fn height(&self) -> i32 {
        self.height
    }

    /// The pixels, a row at a time from the top.
    #[must_use]
    pub fn into_grey(self) -> Vec<u8> {
        self.grey
    }

    #[must_use]
    pub fn at(&self, x: i32, y: i32) -> u8 {
        if x < 0 || y < 0 || x >= self.width || y >= self.height {
            return PAPER;
        }
        self.grey[(y * self.width + x) as usize]
    }

    /// Runs `change` on every pixel of the canvas that a mask at `x`, `y`
    /// covers, with how much it covers.
    fn under(&mut self, mask: &Mask, x: i32, y: i32, change: impl Fn(&mut u8, u8)) {
        let (left, right) = (x.max(0), (x + mask.width).min(self.width));
        let (top, foot) = (y.max(0), (y + mask.height).min(self.height));
        if left >= right {
            return;
        }
        let wide = (right - left) as usize;
        for row in top..foot {
            let from = ((row - y) * mask.width + left - x) as usize;
            let to = (row * self.width + left) as usize;
            let pixels = &mut self.grey[to..to + wide];
            for (pixel, &cover) in pixels.iter_mut().zip(&mask.cover[from..from + wide]) {
                if cover != 0 {
                    change(pixel, cover);
                }
            }
        }
    }

    pub fn paint(&mut self, mask: &Mask, x: i32, y: i32, tone: u8) {
        self.under(mask, x, y, |pixel, cover| {
            *pixel = blend(*pixel, tone, cover);
        });
    }

    /// Darkens what is under a mask as a wash of ink does: paper takes the
    /// tone, and ink stays ink.
    pub fn wash(&mut self, mask: &Mask, x: i32, y: i32, tone: u8) {
        self.under(mask, x, y, |pixel, cover| {
            *pixel = blend(*pixel, blend(0, tone, *pixel), cover);
        });
    }

    pub(crate) fn set(&mut self, x: i32, y: i32, tone: u8) {
        if x >= 0 && y >= 0 && x < self.width && y < self.height {
            self.grey[(y * self.width + x) as usize] = tone;
        }
    }

    pub(crate) fn pixels(&self) -> usize {
        self.grey.len()
    }

    /// A straight line with its corner at `x`, `y`: a printer's rule.
    pub fn rule(&mut self, x: i32, y: i32, width: i32, height: i32, tone: u8) {
        for row in y..y + height {
            for column in x..x + width {
                self.set(column, row, tone);
            }
        }
    }

    /// Lays another canvas down whole, with its corner at `x`, `y`.
    pub fn lay(&mut self, picture: &Self, x: i32, y: i32) {
        for row in 0..picture.height {
            for column in 0..picture.width {
                self.set(x + column, y + row, picture.at(column, row));
            }
        }
    }

    /// Lays a finished piece down turned by `angle`, in radians clockwise, so
    /// that `pivot`, a point given in the piece's own pixels, lands on `to`.
    pub(crate) fn place_turned(
        &mut self,
        piece: &Self,
        cut: &Mask,
        pivot: (f32, f32),
        to: (f32, f32),
        angle: f32,
    ) {
        let (sin, cos) = angle.sin_cos();
        let (wide, tall) = (piece.width as f32, piece.height as f32);
        let corners = [(0.0, 0.0), (wide, 0.0), (0.0, tall), (wide, tall)].map(|(x, y)| {
            let (x, y) = (x - pivot.0, y - pivot.1);
            (to.0 + x * cos - y * sin, to.1 + x * sin + y * cos)
        });
        let ends = |pick: fn(&(f32, f32)) -> f32, most: i32| {
            let of = corners.iter().map(pick);
            let least = of.clone().fold(f32::MAX, f32::min).floor() as i32;
            let end = of.fold(f32::MIN, f32::max).ceil() as i32;
            least.max(0)..end.min(most)
        };
        let across = ends(|corner| corner.0, self.width);
        for y in ends(|corner| corner.1, self.height) {
            for x in across.clone() {
                let (u, v) = (x as f32 + 0.5 - to.0, y as f32 + 0.5 - to.1);
                let from = (
                    u * cos + v * sin + pivot.0 - 0.5,
                    v * cos - u * sin + pivot.1 - 0.5,
                );
                let cover = between(from, |x, y| f32::from(cut.at(x, y)));
                if cover < 1.0 {
                    continue;
                }
                let tone = between(from, |x, y| {
                    // Past its edge a piece goes on as it ends, so that the
                    // line round it does not fade.
                    let x = x.clamp(0, piece.width - 1);
                    let y = y.clamp(0, piece.height - 1);
                    f32::from(piece.at(x, y))
                });
                let pixel = &mut self.grey[(y * self.width + x) as usize];
                *pixel = blend(*pixel, tone.round() as u8, cover.round() as u8);
            }
        }
    }

    /// Lays a finished piece down, cut to its outline.
    ///
    /// The outline is a round-cornered box, so in every row the pixels it
    /// covers whole lie together in the middle. They are copied in one go and
    /// only the few at the ends are blended: a table is a hundred pieces and
    /// is drawn at every tap.
    pub(crate) fn place(&mut self, piece: &Self, cut: &Mask, x: i32, y: i32) {
        let (left, right) = (x.max(0), (x + cut.width).min(self.width));
        let (top, foot) = (y.max(0), (y + cut.height).min(self.height));
        if left >= right {
            return;
        }
        let wide = (right - left) as usize;
        for row in top..foot {
            let from = ((row - y) * cut.width + left - x) as usize;
            let to = (row * self.width + left) as usize;
            let under = &mut self.grey[to..to + wide];
            let over = &piece.grey[from..from + wide];
            let cover = &cut.cover[from..from + wide];
            let start = cover.iter().position(|&c| c == 255).unwrap_or(wide);
            let end = cover
                .iter()
                .rposition(|&c| c == 255)
                .map_or(start, |at| at + 1);
            under[start..end].copy_from_slice(&over[start..end]);
            for at in (0..start).chain(end..wide) {
                under[at] = blend(under[at], over[at], cover[at]);
            }
        }
    }

    /// A round-cornered box, filled.
    pub fn block(&mut self, x: i32, y: i32, width: i32, height: i32, radius: f32, tone: u8) {
        self.paint(&Mask::rounded(width, height, radius), x, y, tone);
    }

    /// A round-cornered line, `thick` pixels wide, inside the box given.
    pub fn ring(
        &mut self,
        (x, y, width, height): (i32, i32, i32, i32),
        radius: f32,
        thick: i32,
        tone: u8,
    ) {
        let mut line = Mask::rounded(width, height, radius);
        let inner = Mask::filled(
            width,
            height,
            &[corners(
                thick as f32,
                thick as f32,
                (width - 2 * thick) as f32,
                (height - 2 * thick) as f32,
                radius - thick as f32,
            )],
        );
        line.combine(&inner, false);
        self.paint(&line, x, y, tone);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_box_covers_exactly_its_own_pixels() {
        let mask = Mask::filled(
            10,
            10,
            &[vec![(2.0, 3.0), (6.0, 3.0), (6.0, 5.0), (2.0, 5.0)]],
        );
        for y in 0..10 {
            for x in 0..10 {
                let inside = (2..6).contains(&x) && (3..5).contains(&y);
                assert_eq!(mask.at(x, y), if inside { 255 } else { 0 }, "{x},{y}");
            }
        }
    }

    #[test]
    fn outlines_that_overlap_and_run_opposite_ways_leave_no_hole() {
        let one = vec![(0.0, 0.0), (6.0, 0.0), (6.0, 6.0), (0.0, 6.0)];
        let mut other: Vec<Point> = one.iter().map(|&(x, y)| (x + 2.0, y)).collect();
        other.reverse();
        let mask = Mask::filled(8, 6, &[one, other]);
        assert!((0..6).all(|y| (0..8).all(|x| mask.at(x, y) == 255)));
    }

    #[test]
    fn half_a_pixel_is_half_grey() {
        let mask = Mask::filled(
            2,
            1,
            &[vec![(0.0, 0.0), (0.5, 0.0), (0.5, 1.0), (0.0, 1.0)]],
        );
        assert!((126..=129).contains(&mask.at(0, 0)));
        assert_eq!(mask.at(1, 0), 0);
    }

    #[test]
    fn painting_over_every_edge_changes_only_what_is_on_the_canvas() {
        let mask = Mask::rounded(20, 20, 4.0);
        for (x, y) in [(-15, -15), (25, 25), (-30, 0), (0, 40), (12, -3)] {
            let mut canvas = Canvas::new(30, 30);
            canvas.paint(&mask, x, y, INK);
            canvas.wash(&mask, x, y, 200);
            assert_eq!(canvas.into_grey().len(), 900);
        }
    }

    #[test]
    fn a_wash_takes_paper_down_and_leaves_ink_alone() {
        let mut canvas = Canvas::new(40, 40);
        canvas.block(0, 0, 20, 40, 0.0, INK);
        canvas.wash(&Mask::rounded(40, 40, 0.0), 0, 0, 200);
        assert_eq!(canvas.at(5, 20), INK);
        assert_eq!(canvas.at(30, 20), 200);
    }

    #[test]
    fn a_canvas_laid_over_an_edge_loses_only_what_hangs_over() {
        let mut canvas = Canvas::new(20, 20);
        let mut small = Canvas::new(8, 8);
        small.rule(0, 0, 8, 8, INK);
        canvas.lay(&small, 16, -4);
        assert_eq!(canvas.at(16, 3), INK);
        assert_eq!(canvas.at(15, 3), PAPER);
        assert_eq!(canvas.at(16, 4), PAPER);
    }

    #[test]
    fn a_ring_is_open_in_the_middle() {
        let mut canvas = Canvas::new(40, 40);
        canvas.ring((4, 4, 30, 30), 5.0, 4, INK);
        assert_eq!(canvas.at(19, 5), INK);
        assert_eq!(canvas.at(19, 19), PAPER);
    }

    #[test]
    fn an_empty_size_is_an_empty_picture() {
        assert!(Canvas::new(0, 40).into_grey().is_empty());
        assert_eq!(Mask::rounded(-3, 5, 1.0), Mask::empty(0, 5));
    }
}
