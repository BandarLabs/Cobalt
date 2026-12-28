//! Small shapes of one color, which charts are made of by the thousand.
//!
//! The painter sorts the edges of a shape for each quarter of a row and then
//! sets out anew for each run of pixels. That pays for a large shape and takes
//! many times as long as the pixels themselves for a dot. Here each edge adds
//! what it covers to the pixels it goes through, and one walk along each row
//! sums that up.

use std::cell::RefCell;
use tiny_skia::{FillRule, Mask, Path, PathSegment, PixmapMut, PremultipliedColorU8, Rect};

/// The most pixels that a shape may have around it. For larger ones the
/// painter is quick enough, and most of what is here would be empty.
const LARGEST: usize = 1 << 16;
/// So many points that the painter had better sort them.
const POINTS: usize = 4000;

thread_local! {
    /// What the edges have added so far. It is all 0 between two shapes.
    static SUMS: RefCell<Vec<f32>> = const { RefCell::new(Vec::new()) };
}

struct Sums<'a> {
    /// Without the two at the end of each row that nobody sees.
    wide: usize,
    high: usize,
    all: &'a mut [f32],
}
impl Sums<'_> {
    /// Adds an edge: to each pixel how much of it lies right of the edge, as
    /// the difference to the pixel before.
    fn edge(&mut self, a: [f32; 2], b: [f32; 2]) {
        if a[1] == b[1] {
            return;
        }
        let (way, from, to) = match a[1] < b[1] {
            true => (1.0, a, b),
            false => (-1.0, b, a),
        };
        let slope = (to[0] - from[0]) / (to[1] - from[1]);
        let first = from[1].max(0.0) as usize;
        let last = (to[1].ceil().max(0.0) as usize).min(self.high);
        let end = self.wide as f32;
        let at = |y: f32| (from[0] + (y - from[1]) * slope).clamp(0.0, end);
        for y in first..last {
            let (top, bottom) = ((y as f32).max(from[1]), (y as f32 + 1.0).min(to[1]));
            let part = (bottom - top) * way;
            let (p, q) = (at(top), at(bottom));
            let (left, right) = (p.min(q), p.max(q));
            let (start, stop) = (left as usize, right.ceil() as usize);
            let row = &mut self.all[y * (self.wide + 2)..][..self.wide + 2];
            if stop <= start + 1 {
                let beside = (left + right) * 0.5 - start as f32;
                row[start] += part - part * beside;
                row[start + 1] += part * beside;
                continue;
            }
            // The edge is as long above each of these pixels. One that it has
            // passed is covered whole there, and one that it is in as far as
            // from the middle of the piece to the end of the pixel.
            let per = 1.0 / (right - left);
            let mut before = 0.0;
            for (x, sum) in (start..).zip(&mut row[start..stop]) {
                let x = x as f32;
                let (l, r) = (x.max(left), (x + 1.0).min(right));
                let within = (r - l) * (x + 1.0 - (l + r) * 0.5);
                let covered = ((x - left).max(0.0) + within) * per;
                *sum += part * (covered - before);
                before = covered;
            }
            row[stop] += part * (1.0 - before);
        }
    }
}

/// Lays one color over a pixel, as far as it is covered.
fn lay(to: &mut [u8; 4], ink: [u8; 4], part: u8) {
    let times = |a: u8, b: u8| ((u32::from(a) * u32::from(b) + 127) / 255) as u8;
    let ink = ink.map(|c| times(c, part));
    let rest = 255 - ink[3];
    for (to, ink) in to.iter_mut().zip(ink) {
        *to = ink + times(*to, rest);
    }
}
fn bytes(ink: PremultipliedColorU8) -> [u8; 4] {
    [ink.red(), ink.green(), ink.blue(), ink.alpha()]
}

/// Fills a small shape. False if it is not one that this is for, and then
/// nothing was drawn.
pub fn fill(
    on: &mut PixmapMut,
    path: &Path,
    rule: FillRule,
    ink: PremultipliedColorU8,
    cut: Option<&Mask>,
) -> bool {
    let size = [on.width(), on.height()].map(|x| x as usize);
    let r = path.bounds();
    let far = |x: f32| x.abs() > 1e5;
    if path.len() > POINTS
        || [r.left(), r.top(), r.right(), r.bottom()]
            .into_iter()
            .any(far)
        || cut.is_some_and(|c| c.data().len() != size[0] * size[1])
    {
        return false;
    }
    let within = |x: f32, size: usize| (x.max(0.0) as usize).min(size);
    let (left, top) = (within(r.left(), size[0]), within(r.top(), size[1]));
    let (right, bottom) = (
        within(r.right().ceil(), size[0]),
        within(r.bottom().ceil(), size[1]),
    );
    if left >= right || top >= bottom {
        // All of it is beside the picture.
        return true;
    }
    let (wide, high) = (right - left, bottom - top);
    if wide * high > LARGEST {
        return false;
    }
    let ink = bytes(ink);
    let corner = [left as f32, top as f32];
    SUMS.with_borrow_mut(|all| {
        let room = (wide + 2) * high;
        if all.len() < room {
            all.resize(room, 0.0);
        }
        let mut sums = Sums {
            wide,
            high,
            all: &mut all[..room],
        };
        let (mut first, mut last) = ([0.0; 2], [0.0; 2]);
        for part in path.segments() {
            let here = |p: tiny_skia::Point| [p.x - corner[0], p.y - corner[1]];
            let mut bow = |points: &[[f32; 2]], by: f32| {
                let steps = crate::lines::steps(points, by);
                let mut last = points[0];
                for i in 1..=steps {
                    let t = i as f32 / steps as f32;
                    let mut all = [[0.0; 2]; 4];
                    all[..points.len()].copy_from_slice(points);
                    for left in (1..points.len()).rev() {
                        for k in 0..left {
                            all[k] = [0, 1].map(|d| all[k][d] + (all[k + 1][d] - all[k][d]) * t);
                        }
                    }
                    sums.edge(last, all[0]);
                    last = all[0];
                }
                last
            };
            match part {
                PathSegment::MoveTo(p) => {
                    sums.edge(last, first);
                    first = here(p);
                    last = first;
                }
                PathSegment::LineTo(p) => {
                    let p = here(p);
                    sums.edge(last, p);
                    last = p;
                }
                PathSegment::QuadTo(p, q) => {
                    last = bow(&[last, here(p), here(q)], 2.5);
                }
                PathSegment::CubicTo(p, q, r) => {
                    last = bow(&[last, here(p), here(q), here(r)], 7.5);
                }
                PathSegment::Close => {
                    sums.edge(last, first);
                    last = first;
                }
            }
        }
        // What is filled is closed, whether or not whoever drew it did so.
        sums.edge(last, first);
        let pixels = on.data_mut();
        for y in 0..high {
            let row = &mut sums.all[y * (wide + 2)..][..wide + 2];
            let at = (top + y) * size[0] + left;
            let to = pixels[at * 4..(at + wide) * 4].as_chunks_of_four();
            let mut sum = 0.0;
            for (x, (to, own)) in to.zip(&*row).enumerate() {
                sum += own;
                let covered = match rule {
                    FillRule::Winding => sum.abs().min(1.0),
                    FillRule::EvenOdd => {
                        let turns = sum.abs() % 2.0;
                        turns.min(2.0 - turns)
                    }
                };
                let mut part = (covered * 255.0 + 0.5) as u8;
                if let Some(cut) = cut {
                    part = ((u32::from(part) * u32::from(cut.data()[at + x]) + 127) / 255) as u8;
                }
                match part {
                    0 => {}
                    255 if ink[3] == 255 => *to = ink,
                    _ => lay(to, ink, part),
                }
            }
            row.fill(0.0);
        }
    });
    true
}

/// Fills whole pixels: with one color, or with nothing for `None`.
pub fn fill_whole(on: &mut PixmapMut, r: Rect, ink: Option<PremultipliedColorU8>) {
    let size = [on.width(), on.height()].map(|x| x as usize);
    let within = |x: f32, size: usize| (x.max(0.0) as usize).min(size);
    let (left, right) = (within(r.left(), size[0]), within(r.right(), size[0]));
    let (top, bottom) = (within(r.top(), size[1]), within(r.bottom(), size[1]));
    if left >= right {
        return;
    }
    let pixels = on.data_mut();
    for y in top..bottom {
        let row = &mut pixels[(y * size[0] + left) * 4..(y * size[0] + right) * 4];
        match ink.map(bytes) {
            None => row.fill(0),
            Some(ink) if ink[3] == 255 => row.as_chunks_of_four().for_each(|to| *to = ink),
            Some(ink) => row.as_chunks_of_four().for_each(|to| lay(to, ink, 255)),
        }
    }
}

trait Fours {
    fn as_chunks_of_four(&mut self) -> impl Iterator<Item = &mut [u8; 4]>;
}
impl Fours for [u8] {
    fn as_chunks_of_four(&mut self) -> impl Iterator<Item = &mut [u8; 4]> {
        self.chunks_exact_mut(4)
            .filter_map(|c| <&mut [u8; 4]>::try_from(c).ok())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tiny_skia::{Color, ColorU8, Paint, PathBuilder, Pixmap, Transform};

    #[test]
    fn small_shapes_look_as_the_painter_would_have_them() {
        let mut dice = 11u32;
        let mut throw = |n: u32| {
            dice ^= dice << 13;
            dice ^= dice >> 17;
            dice ^= dice << 5;
            (dice % (n * 16)) as f32 / 16.0
        };
        for round in 0..200 {
            let mut b = PathBuilder::new();
            // Some of it is beside the picture, on each side.
            let at = [throw(130) - 15.0, throw(130) - 15.0];
            match round % 4 {
                0 => b.push_circle(at[0], at[1], 0.5 + throw(12)),
                1 => {
                    b.push_circle(at[0], at[1], 8.0 + throw(12));
                    b.push_circle(at[0], at[1], throw(8) + 0.2);
                }
                _ => {
                    b.move_to(at[0], at[1]);
                    for _ in 0..3 {
                        let [a, b_, c, d] = [0; 4].map(|_| throw(40) - 20.0);
                        match round % 4 {
                            2 => b.line_to(at[0] + a, at[1] + b_),
                            _ => b.quad_to(at[0] + a, at[1] + b_, at[0] + c, at[1] + d),
                        }
                    }
                }
            }
            let Some(path) = b.finish() else { continue };
            let rule = [FillRule::Winding, FillRule::EvenOdd][round % 2];
            let ink = ColorU8::from_rgba(200, 40, 10, if round % 3 == 0 { 120 } else { 255 });
            let mut cut = Mask::new(100, 100).expect("it has a size");
            let half = PathBuilder::from_circle(50.0, 50.0, 40.0).expect("a circle");
            cut.fill_path(&half, FillRule::Winding, true, Transform::identity());
            let cut = (round % 5 == 0).then_some(&cut);
            let [mut own, mut other] = [0, 1].map(|_| Pixmap::new(100, 100).expect("a size"));
            for map in [&mut own, &mut other] {
                map.fill(Color::from_rgba8(230, 230, 250, 255));
            }
            assert!(fill(&mut own.as_mut(), &path, rule, ink.premultiply(), cut));
            let mut paint = Paint::default();
            paint.set_color_rgba8(ink.red(), ink.green(), ink.blue(), ink.alpha());
            other.fill_path(&path, &paint, rule, Transform::identity(), cut);
            let far = own
                .data()
                .iter()
                .zip(other.data())
                .map(|(a, b)| a.abs_diff(*b));
            let painted = other.pixels().iter().filter(|p| p.red() != 230).count();
            let sum: f64 = far.map(f64::from).sum();
            // The painter counts sixteen points of a pixel, which is as far
            // off, and only along the edges.
            let edge = 40.0 + painted as f64;
            assert!(sum / edge < 24.0, "round {round}: {sum} over {painted}");
        }
        // Nothing stays behind for the next one.
        SUMS.with_borrow(|s| assert!(s.iter().all(|x| *x == 0.0)));
    }
    #[test]
    fn a_pixel_is_covered_by_as_much_of_it_as_is_inside() {
        let mut b = PathBuilder::new();
        b.move_to(1.25, 1.0);
        b.line_to(5.5, 1.0);
        b.line_to(5.5, 2.5);
        b.line_to(1.25, 2.5);
        let path = b.finish().expect("a path");
        let mut map = Pixmap::new(8, 4).expect("it has a size");
        let black = ColorU8::from_rgba(0, 0, 0, 255).premultiply();
        assert!(fill(
            &mut map.as_mut(),
            &path,
            FillRule::Winding,
            black,
            None
        ));
        let row =
            |y: u32| [0, 1, 2, 4, 5, 6].map(|x| map.pixel(x, y).expect("it is there").alpha());
        assert_eq!(row(0), [0; 6]);
        assert_eq!(row(1), [0, 191, 255, 255, 128, 0]);
        assert_eq!(row(2), [0, 96, 128, 128, 64, 0]);
    }
}
