//! A drawing in panel pixels, made of filled outlines.
//!
//! The clock itself is drawn in pure black and white. A change between those
//! two is the quickest update the panel has, and at three hundred dots to the
//! inch an edge without grey in it is as sharp as print. Pages that stay
//! still ask for soft edges instead.

#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_precision_loss,
    clippy::similar_names,
    clippy::cast_sign_loss,
    reason = "places on a panel a few thousand pixels wide, across and down"
)]

use std::f32::consts::PI;

pub const PAPER: u8 = 255;
pub const INK: u8 = 0;

pub type Point = (f32, f32);
/// A closed outline. A hole goes round the other way from what it is in.
pub type Outline = Vec<Point>;

/// Which way up a part of the picture is drawn.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Turn {
    #[default]
    Upright,
    /// Its foot is at the left edge of the picture.
    FootLeft,
    /// Its foot is at the right edge of the picture.
    FootRight,
}

/// A part of the picture with its own top left corner and its own way up.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Frame {
    /// The top left corner in the picture, as the picture is held.
    pub x: i32,
    pub y: i32,
    /// The size as the part itself is read.
    pub width: i32,
    pub height: i32,
    pub turn: Turn,
}

impl Frame {
    pub const fn upright(x: i32, y: i32, width: i32, height: i32) -> Self {
        Self {
            x,
            y,
            width,
            height,
            turn: Turn::Upright,
        }
    }

    fn place(&self, (u, v): Point) -> Point {
        let (x, y) = (self.x as f32, self.y as f32);
        match self.turn {
            Turn::Upright => (x + u, y + v),
            Turn::FootLeft => (x + self.height as f32 - v, y + u),
            Turn::FootRight => (x + v, y + self.width as f32 - u),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Canvas {
    pub width: i32,
    pub height: i32,
    pixels: Vec<u8>,
    /// Lines measured inside one row of pixels: one for hard edges.
    fine: i32,
}

impl Canvas {
    /// A sheet of paper. `soft` asks for grey at the edges of what is drawn.
    pub fn new(width: i32, height: i32, soft: bool) -> Self {
        let (width, height) = (width.max(1), height.max(1));
        Self {
            width,
            height,
            pixels: vec![PAPER; width as usize * height as usize],
            fine: if soft { 4 } else { 1 },
        }
    }

    pub fn pixels(&self) -> &[u8] {
        &self.pixels
    }

    #[cfg(test)]
    pub fn at(&self, x: i32, y: i32) -> u8 {
        self.pixels[(y * self.width + x) as usize]
    }

    fn lay(&mut self, index: usize, tone: u8, share: f32) {
        let pixel = &mut self.pixels[index];
        let under = f32::from(*pixel);
        *pixel = (under + (f32::from(tone) - under) * share.min(1.0)).round() as u8;
    }

    /// Fills outlines given in the frame's own pixels.
    pub fn fill(&mut self, frame: &Frame, outlines: &[Outline], tone: u8) {
        let mut sides = Vec::new();
        let (mut top, mut foot) = (f32::MAX, f32::MIN);
        for outline in outlines {
            let Some(last) = outline.last() else { continue };
            let mut from = frame.place(*last);
            for point in outline {
                let to = frame.place(*point);
                top = top.min(to.1);
                foot = foot.max(to.1);
                if (from.1 - to.1).abs() > f32::EPSILON {
                    sides.push((from, to));
                }
                from = to;
            }
        }
        let first = (top.floor() as i32).max(0);
        let past = (foot.ceil() as i32).min(self.height);
        if sides.is_empty() || first >= past {
            return;
        }
        // Sides are looked at row by row only while they cross the row.
        sides.sort_by(|a, b| a.0 .1.min(a.1 .1).total_cmp(&b.0 .1.min(b.1 .1)));
        let mut waiting = sides.into_iter().peekable();
        let mut live: Vec<(Point, Point)> = Vec::new();
        let mut crossings: Vec<(f32, i32)> = Vec::new();
        // How much of each pixel is inked by the ends of the runs, and where
        // the runs of wholly inked pixels between them begin and end.
        let mut shares = vec![0.0_f32; self.width as usize];
        let mut runs = vec![0_i32; self.width as usize + 1];
        for row in first..past {
            let (above, below) = (row as f32, row as f32 + 1.0);
            while waiting.peek().is_some_and(|(a, b)| a.1.min(b.1) < below) {
                live.extend(waiting.next());
            }
            live.retain(|(a, b)| a.1.max(b.1) > above);
            if live.is_empty() {
                continue;
            }
            let start = row as usize * self.width as usize;
            let mut touched = (self.width as usize, 0_usize);
            for line in 0..self.fine {
                let y = above + (line as f32 + 0.5) / self.fine as f32;
                crossings.clear();
                for (a, b) in &live {
                    let (low, high, way) = if a.1 < b.1 { (a, b, 1) } else { (b, a, -1) };
                    if low.1 <= y && y < high.1 {
                        let x = low.0 + (y - low.1) * (high.0 - low.0) / (high.1 - low.1);
                        crossings.push((x, way));
                    }
                }
                crossings.sort_by(|a, b| a.0.total_cmp(&b.0));
                let mut winding = 0;
                for pair in crossings.windows(2) {
                    winding += pair[0].1;
                    if winding == 0 {
                        continue;
                    }
                    let (left, right) = (
                        pair[0].0.clamp(0.0, self.width as f32),
                        pair[1].0.clamp(0.0, self.width as f32),
                    );
                    if self.fine == 1 {
                        // A pixel is inked when its middle is inside.
                        let from = (left - 0.5).ceil().max(0.0) as usize;
                        let to = ((right - 0.5).ceil().max(0.0) as usize).min(self.width as usize);
                        if from < to {
                            self.pixels[start + from..start + to].fill(tone);
                        }
                        continue;
                    }
                    let (from, to) = (left as usize, (right.ceil() as usize).min(shares.len()));
                    let part = 1.0 / self.fine as f32;
                    let mut end = |x: usize| {
                        if let Some(share) = shares.get_mut(x) {
                            let inside = right.min(x as f32 + 1.0) - left.max(x as f32);
                            *share += inside.max(0.0) * part;
                        }
                    };
                    end(from);
                    if to > from + 1 {
                        end(to - 1);
                        runs[from + 1] += 1;
                        runs[to - 1] -= 1;
                    }
                    touched = (touched.0.min(from), touched.1.max(to));
                }
            }
            if self.fine > 1 {
                let mut whole = 0;
                for x in touched.0..touched.1 {
                    whole += std::mem::take(&mut runs[x]);
                    let share = std::mem::take(&mut shares[x]) + whole as f32 / self.fine as f32;
                    if share >= 1.0 {
                        self.pixels[start + x] = tone;
                    } else if share > 0.0 {
                        self.lay(start + x, tone, share);
                    }
                }
                // The last run may end on the pixel after the last one.
                if let Some(rest) = runs.get_mut(touched.1) {
                    *rest = 0;
                }
            }
        }
    }

    pub fn rect(&mut self, frame: &Frame, (x, y): Point, (width, height): Point, tone: u8) {
        self.fill(
            frame,
            &[vec![
                (x, y),
                (x + width, y),
                (x + width, y + height),
                (x, y + height),
            ]],
            tone,
        );
    }

    pub fn disc(&mut self, frame: &Frame, centre: Point, radius: f32, tone: u8) {
        self.fill(frame, &[circle(centre, radius)], tone);
    }

    /// A ring of this thickness, inside `radius`.
    pub fn ring(&mut self, frame: &Frame, centre: Point, radius: f32, thick: f32, tone: u8) {
        let mut inner = circle(centre, radius - thick);
        inner.reverse();
        self.fill(frame, &[circle(centre, radius), inner], tone);
    }

    /// Puts a letter's picture down with its top left corner at a place in
    /// the frame. `coverage` is how much of each pixel the letter takes.
    pub fn stamp(
        &mut self,
        frame: &Frame,
        (left, top): (i32, i32),
        width: usize,
        coverage: &[u8],
        tone: u8,
    ) {
        if width == 0 {
            return;
        }
        for (at, &amount) in coverage.iter().enumerate() {
            if amount == 0 || (self.fine == 1 && amount < 128) {
                continue;
            }
            let (u, v) = (left + (at % width) as i32, top + (at / width) as i32);
            let (x, y) = match frame.turn {
                Turn::Upright => (frame.x + u, frame.y + v),
                Turn::FootLeft => (frame.x + frame.height - 1 - v, frame.y + u),
                Turn::FootRight => (frame.x + v, frame.y + frame.width - 1 - u),
            };
            if (0..self.width).contains(&x) && (0..self.height).contains(&y) {
                let index = (y * self.width + x) as usize;
                if self.fine == 1 {
                    self.pixels[index] = tone;
                } else {
                    self.lay(index, tone, f32::from(amount) / 255.0);
                }
            }
        }
    }
}

/// Points along a curve after its first one.
pub fn curve(from: Point, a: Point, b: Point, to: Point, steps: u8) -> impl Iterator<Item = Point> {
    (1..=steps).map(move |step| bezier(from, a, b, to, f32::from(step) / f32::from(steps)))
}

pub fn bezier(from: Point, a: Point, b: Point, to: Point, t: f32) -> Point {
    let s = 1.0 - t;
    let mix = |p: f32, q: f32, r: f32, w: f32| {
        s * s * s * p + 3.0 * s * s * t * q + 3.0 * s * t * t * r + t * t * t * w
    };
    (mix(from.0, a.0, b.0, to.0), mix(from.1, a.1, b.1, to.1))
}

pub fn circle((x, y): Point, radius: f32) -> Outline {
    let steps = (radius.max(1.0) * 1.6).clamp(12.0, 220.0) as u16;
    (0..steps)
        .map(|step| {
            let angle = f32::from(step) / f32::from(steps) * 2.0 * PI;
            (x + angle.sin() * radius, y - angle.cos() * radius)
        })
        .collect()
}

/// A rectangle with rounded corners.
pub fn rounded((x, y): Point, (width, height): Point, radius: f32) -> Outline {
    let radius = radius.min(width / 2.0).min(height / 2.0).max(0.0);
    let mut outline = Vec::with_capacity(52);
    for (cx, cy, from) in [
        (x + width - radius, y + radius, 0.0),
        (x + width - radius, y + height - radius, 0.5),
        (x + radius, y + height - radius, 1.0),
        (x + radius, y + radius, 1.5),
    ] {
        for step in 0..=12_u8 {
            let angle = (from + f32::from(step) / 24.0) * PI;
            outline.push((cx + angle.sin() * radius, cy - angle.cos() * radius));
        }
    }
    outline
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hole_stays_paper_and_a_shape_is_solid() {
        for soft in [false, true] {
            let mut canvas = Canvas::new(60, 60, soft);
            let whole = Frame::upright(0, 0, 60, 60);
            canvas.ring(&whole, (30.0, 30.0), 25.0, 8.0, INK);
            assert_eq!(canvas.at(30, 30), PAPER);
            assert_eq!(canvas.at(30, 9), INK);
            assert_eq!(canvas.at(1, 1), PAPER);
        }
    }

    #[test]
    fn the_clock_is_drawn_in_black_and_white_alone() {
        let mut canvas = Canvas::new(80, 80, false);
        let whole = Frame::upright(0, 0, 80, 80);
        canvas.disc(&whole, (40.3, 39.7), 31.4, INK);
        assert!(canvas
            .pixels()
            .iter()
            .all(|&tone| tone == INK || tone == PAPER));
    }

    #[test]
    fn a_turned_frame_puts_its_foot_at_the_edge_it_names() {
        for (turn, x) in [(Turn::FootLeft, 0), (Turn::FootRight, 39)] {
            let mut canvas = Canvas::new(40, 60, false);
            let frame = Frame {
                x: 0,
                y: 0,
                width: 60,
                height: 40,
                turn,
            };
            canvas.rect(&frame, (0.0, 38.0), (60.0, 2.0), INK);
            assert_eq!(canvas.at(x, 30), INK, "{turn:?}");
            assert_eq!(canvas.at(39 - x, 30), PAPER, "{turn:?}");
            canvas.stamp(&frame, (0, 0), 1, &[255], INK);
        }
    }

    #[test]
    fn a_letter_and_an_outline_turn_the_same_way() {
        for turn in [Turn::Upright, Turn::FootLeft, Turn::FootRight] {
            let (width, height) = if turn == Turn::Upright {
                (30, 20)
            } else {
                (20, 30)
            };
            let frame = Frame {
                x: 0,
                y: 0,
                width: 30,
                height: 20,
                turn,
            };
            let mut drawn = Canvas::new(width, height, false);
            drawn.rect(&frame, (4.0, 6.0), (1.0, 1.0), INK);
            let mut stamped = Canvas::new(width, height, false);
            stamped.stamp(&frame, (4, 6), 1, &[255], INK);
            assert_eq!(drawn.pixels(), stamped.pixels(), "{turn:?}");
        }
    }

    #[test]
    fn drawing_past_the_edge_is_cut_off() {
        let mut canvas = Canvas::new(20, 20, true);
        let whole = Frame::upright(0, 0, 20, 20);
        canvas.rect(&whole, (-10.0, -10.0), (200.0, 15.0), INK);
        canvas.disc(&whole, (0.0, 19.0), 6.0, INK);
        assert_eq!(canvas.at(19, 4), INK);
        assert_eq!(canvas.at(19, 5), PAPER);
    }

    /// Solid pixels are laid in runs. What comes out is what measuring every
    /// pixel of every line would give.
    #[test]
    fn a_soft_shape_inks_each_pixel_by_how_much_of_it_is_covered() {
        let (left, top, width, height) = (3.25_f32, 2.5_f32, 31.5_f32, 12.75_f32);
        let mut canvas = Canvas::new(40, 20, true);
        canvas.rect(
            &Frame::upright(0, 0, 40, 20),
            (left, top),
            (width, height),
            INK,
        );
        for y in 0..20_i32 {
            for x in 0..40_i32 {
                let across = (left + width).min(x as f32 + 1.0) - left.max(x as f32);
                let lines = (0..4)
                    .filter(|line| {
                        let at = y as f32 + (*line as f32 + 0.5) / 4.0;
                        (top..top + height).contains(&at)
                    })
                    .count() as f32;
                let share = across.max(0.0) * lines / 4.0;
                let paper = f32::from(PAPER);
                let ink = (paper + (f32::from(INK) - paper) * share).round() as u8;
                assert_eq!(canvas.at(x, y), ink, "{x}, {y}");
            }
        }
    }
}
