//! Lines along very many points, as maps have them.
//!
//! The painter makes the outline of a line and fills that. A road with twelve
//! thousand bends has an outline with ten times as many edges, which it sorts
//! again for each quarter of a row. Here each piece is laid on by itself, by
//! how far each pixel around it is away from it, and the pixels that were
//! touched are painted in one go afterwards.

use crate::canvas::{Line, LineCap, LineJoin};
use std::cell::RefCell;
use tiny_skia::{ColorU8, Mask, Path, PathSegment, PixmapMut};

/// With fewer parts than this the outline is quick enough.
const MANY: usize = 100;
/// Pixels are looked through by squares of this size.
const TILE: usize = 16;
/// The most pixels that are painted on this way.
const LARGEST: usize = if cfg!(feature = "large") {
    40_000_000
} else {
    2_000_000
};
/// How often one line may look at a pixel, all in all. That is a hundred times
/// what a map needs and takes a slow device some seconds. The rest of such a
/// line is left out, or a page could hold it up for as long as it likes.
const LOOKS: usize = 100_000_000;
/// Bends that are nearer to each other than this are one.
const SAME: f32 = 0.02;

thread_local! {
    /// How much of each pixel is covered. It is all 0 between two lines, so
    /// that it need not be made and cleared for each.
    static COVER: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

/// Where a line that is cut off ends: a point, and the way into the line.
type End = Option<([f32; 2], [f32; 2])>;

struct Cover<'a> {
    size: [usize; 2],
    all: &'a mut [u8],
    /// The squares that something is in.
    tiles: Vec<bool>,
    /// Half the width of the line.
    half: f32,
    /// How many pixels may still be looked at.
    left: usize,
}
impl Cover<'_> {
    /// One straight piece with round ends, and nothing beyond where the line
    /// ends.
    fn piece(&mut self, a: [f32; 2], b: [f32; 2], ends: [End; 2]) {
        let [w, h] = self.size;
        let d = [b[0] - a[0], b[1] - a[1]];
        let square = d[0] * d[0] + d[1] * d[1];
        let long = square.sqrt();
        let by = if square > 0.0 { 1.0 / square } else { 0.0 };
        // From here on a pixel is not covered at all, or all of it is.
        let (none, whole) = (self.half + 0.5, self.half - 0.5);
        let (far, near) = (none * none, whole.max(0.0) * whole.max(0.0));
        let reach = |i: usize| [a[i].min(b[i]) - none, a[i].max(b[i]) + none];
        let ([left, right], [top, bottom]) = (reach(0), reach(1));
        let across = self.size[0].div_ceil(TILE);
        for y in top.floor().max(0.0) as usize..(bottom.ceil().max(0.0) as usize).min(h) {
            let down = y as f32 + 0.5 - a[1];
            let (mut from, mut to) = (left, right);
            if d[1].abs() > long * 1e-3 {
                let middle = a[0] + down * d[0] / d[1];
                let reach = none * long / d[1].abs();
                (from, to) = (from.max(middle - reach), to.min(middle + reach));
            }
            let first = from.floor().max(0.0) as usize;
            let last = (to.ceil().max(0.0) as usize).min(w);
            if first >= last {
                continue;
            }
            if self.left < last - first {
                return;
            }
            self.left -= last - first;
            let tiles = y / TILE * across;
            self.tiles[tiles + first / TILE..=tiles + (last - 1) / TILE].fill(true);
            let row = &mut self.all[y * w..][first..last];
            for (i, cover) in row.iter_mut().enumerate() {
                let side = (first + i) as f32 + 0.5 - a[0];
                let at = ((side * d[0] + down * d[1]) * by).clamp(0.0, 1.0);
                let off = [side - at * d[0], down - at * d[1]];
                let off = off[0] * off[0] + off[1] * off[1];
                if off >= far {
                    continue;
                }
                let mut part = match off <= near {
                    true => 1.0,
                    false => (none - off.sqrt()).min(1.0),
                };
                for (end, way) in ends.iter().flatten() {
                    let off = [side + a[0] - end[0], down + a[1] - end[1]];
                    part *= (off[0] * way[0] + off[1] * way[1] + 0.5).clamp(0.0, 1.0);
                }
                *cover = (*cover).max((part * 255.0 + 0.5) as u8);
            }
        }
    }
    /// The pieces between so many bends.
    fn pieces(&mut self, points: &[[f32; 2]], is_ring: bool, cap: LineCap) {
        let Some(&first) = points.first() else { return };
        if is_ring || cap == LineCap::Round {
            if points.len() == 1 {
                self.piece(first, first, [None; 2]);
            }
            for w in points.windows(2) {
                self.piece(w[0], w[1], [None; 2]);
            }
            if is_ring && points.len() > 2 {
                self.piece(points[points.len() - 1], first, [None; 2]);
            }
            return;
        }
        let further = if cap == LineCap::Square {
            self.half
        } else {
            0.0
        };
        let end = |at: usize, next: usize| {
            let (a, b) = (points[at], points[next]);
            let d = [b[0] - a[0], b[1] - a[1]];
            let long = d[0].hypot(d[1]).max(SAME);
            let way = d.map(|x| x / long);
            ([0, 1].map(|i| a[i] - way[i] * further), way)
        };
        let last = points.len() - 1;
        if last == 0 {
            return;
        }
        let ends = [end(0, 1), end(last, last - 1)];
        // The round bends next to an end would reach over it.
        let distance = |a: [f32; 2], b: [f32; 2]| (a[0] - b[0]).hypot(a[1] - b[1]);
        let mut near = [last; 2];
        let mut gone = 0.0;
        for (i, w) in points.windows(2).enumerate() {
            gone += distance(w[0], w[1]);
            if gone > self.half + 1.0 {
                near[0] = i;
                break;
            }
        }
        gone = 0.0;
        for (i, w) in points.windows(2).rev().enumerate() {
            gone += distance(w[0], w[1]);
            if gone > self.half + 1.0 {
                near[1] = i;
                break;
            }
        }
        for (i, w) in points.windows(2).enumerate() {
            let a = if i == 0 { ends[0].0 } else { w[0] };
            let b = if i + 1 == last { ends[1].0 } else { w[1] };
            let is_near = [i <= near[0], last - 1 - i <= near[1]];
            self.piece(a, b, [0, 1].map(|k| is_near[k].then_some(ends[k])));
        }
    }
    /// Paints what is covered and leaves nothing of it behind.
    fn paint(self, on: &mut PixmapMut, ink: [u8; 4], cut: Option<&[u8]>) {
        let [w, h] = self.size;
        let across = w.div_ceil(TILE);
        let times = |a: u8, b: u8| ((u32::from(a) * u32::from(b) + 127) / 255) as u8;
        let pixels = on.data_mut();
        for (i, _) in self.tiles.iter().enumerate().filter(|t| *t.1) {
            let (left, top) = (i % across * TILE, i / across * TILE);
            for y in top..(top + TILE).min(h) {
                for at in y * w + left..y * w + (left + TILE).min(w) {
                    let mut part = std::mem::take(&mut self.all[at]);
                    if let Some(cut) = cut {
                        part = times(part, cut[at]);
                    }
                    if part == 0 {
                        continue;
                    }
                    let to = &mut pixels[at * 4..at * 4 + 4];
                    let ink = ink.map(|c| times(c, part));
                    let rest = 255 - ink[3];
                    for (to, ink) in to.iter_mut().zip(ink) {
                        *to = ink + times(*to, rest);
                    }
                }
            }
        }
    }
}

/// Draws a line along a path that is where it is on the pixels. False if it is
/// not one of those that this is for, and then nothing was drawn.
pub fn draw(
    on: &mut PixmapMut,
    path: &Path,
    line: &Line,
    wide: f32,
    ink: ColorU8,
    cut: Option<&Mask>,
) -> bool {
    let size = [on.width(), on.height()].map(|x| x as usize);
    let near = |x: f32| x.abs() < 1e5;
    if path.len() < MANY
        || line.stroke.line_join != LineJoin::Round
        || !line.dashes.is_empty()
        || !(1.0..=64.0).contains(&wide)
        || size[0] * size[1] > LARGEST
        || !path.points().iter().all(|p| near(p.x) && near(p.y))
        || cut.is_some_and(|c| c.data().len() != size[0] * size[1])
    {
        return false;
    }
    let ink = ink.premultiply();
    let ink = [ink.red(), ink.green(), ink.blue(), ink.alpha()];
    COVER.with_borrow_mut(|all| {
        if all.len() < size[0] * size[1] {
            all.resize(size[0] * size[1], 0);
        }
        let mut cover = Cover {
            size,
            all: all.as_mut_slice(),
            tiles: vec![false; size[0].div_ceil(TILE) * size[1].div_ceil(TILE)],
            half: wide / 2.0,
            left: LOOKS,
        };
        let cap = line.stroke.line_cap;
        let mut points: Vec<[f32; 2]> = Vec::new();
        // Whether anything was drawn since it was moved to where it is.
        let mut drawn = false;
        for part in path.segments() {
            let from = points.last().copied().unwrap_or_default();
            let mut go = |p: [f32; 2]| {
                let last = points.last().copied().unwrap_or(p);
                let is_new = (p[0] - last[0]).abs() + (p[1] - last[1]).abs() > SAME;
                if is_new || points.is_empty() {
                    points.push(p);
                }
            };
            match part {
                PathSegment::MoveTo(p) => {
                    if drawn {
                        cover.pieces(&points, false, cap);
                    }
                    points.clear();
                    points.push([p.x, p.y]);
                    drawn = false;
                    continue;
                }
                PathSegment::LineTo(p) => go([p.x, p.y]),
                PathSegment::QuadTo(p, q) => {
                    let all = [from, [p.x, p.y], [q.x, q.y], [q.x, q.y]];
                    let steps = steps(&all[..3], 2.5);
                    for i in 1..=steps {
                        let t = i as f32 / steps as f32;
                        go([0, 1].map(|k| {
                            let (a, b) =
                                (mix(all[0][k], all[1][k], t), mix(all[1][k], all[2][k], t));
                            mix(a, b, t)
                        }));
                    }
                }
                PathSegment::CubicTo(p, q, r) => {
                    let all = [from, [p.x, p.y], [q.x, q.y], [r.x, r.y]];
                    let steps = steps(&all, 7.5);
                    for i in 1..=steps {
                        let t = i as f32 / steps as f32;
                        go([0, 1].map(|k| {
                            let [a, b, c] = [0, 1, 2].map(|i| mix(all[i][k], all[i + 1][k], t));
                            mix(mix(a, b, t), mix(b, c, t), t)
                        }));
                    }
                }
                PathSegment::Close => {
                    cover.pieces(&points, true, cap);
                    points.truncate(1);
                    drawn = false;
                    continue;
                }
            }
            drawn = true;
        }
        if drawn {
            cover.pieces(&points, false, cap);
        }
        cover.paint(on, ink, cut.map(|c| c.data()));
    });
    true
}
fn mix(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}
/// How many straight pieces a bow is made of, for one that nobody can tell
/// from it.
pub(crate) fn steps(points: &[[f32; 2]], by: f32) -> u32 {
    let bent = points.windows(3).map(|p| {
        let d = [0, 1].map(|k| p[0][k] - 2.0 * p[1][k] + p[2][k]);
        d[0].hypot(d[1])
    });
    (bent.fold(0.0, f32::max) * by)
        .sqrt()
        .ceil()
        .clamp(1.0, 200.0) as u32
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas::{FillRule, PathBuilder, Stroke, Transform};
    use tiny_skia::{Paint, PathStroker, Pixmap};

    /// The same line as the painter draws it.
    fn outline(on: &mut Pixmap, path: &Path, line: &Line, ink: ColorU8, cut: Option<&Mask>) {
        let mut paint = Paint::default();
        paint.set_color_rgba8(ink.red(), ink.green(), ink.blue(), ink.alpha());
        let all = PathStroker::new().stroke(path, &line.stroke, 1.0);
        let all = all.expect("it has an outline");
        on.fill_path(&all, &paint, FillRule::Winding, Transform::identity(), cut);
    }

    #[test]
    fn lines_with_many_bends_look_as_if_their_outline_was_filled() {
        let mut dice = 7u32;
        let mut throw = |n: u32| {
            dice ^= dice << 13;
            dice ^= dice >> 17;
            dice ^= dice << 5;
            (dice % (n * 16)) as f32 / 16.0
        };
        let (mut worst, mut sum) = (0.0f64, 0.0);
        for round in 0..60 {
            let mut b = PathBuilder::new();
            for _ in 0..6 {
                let mut at = [throw(220) - 10.0, throw(180) - 10.0];
                b.move_to(at[0], at[1]);
                for _ in 0..40 {
                    let mut next = || {
                        at = [at[0] + throw(12) - 6.0, at[1] + throw(12) - 6.0];
                        at
                    };
                    let (p, q, r) = (next(), next(), next());
                    match throw(8) as u32 {
                        0 => b.quad_to(p[0], p[1], q[0], q[1]),
                        1 => b.cubic_to(p[0], p[1], q[0], q[1], r[0], r[1]),
                        _ => b.line_to(p[0], p[1]),
                    }
                    if throw(8) < 6.0 {
                        continue;
                    }
                    at = [throw(200), throw(160)];
                    b.line_to(at[0], at[1]);
                }
                if throw(2) < 1.0 {
                    b.close();
                }
            }
            let path = b.finish().expect("a path");
            let caps = [LineCap::Butt, LineCap::Round, LineCap::Square];
            let line = Line {
                stroke: Stroke {
                    width: [1.0, 1.5, 2.0, 3.7, 9.0][round % 5],
                    line_cap: caps[round % 3],
                    line_join: LineJoin::Round,
                    ..Stroke::default()
                },
                ..Line::default()
            };
            let ink = ColorU8::from_rgba(200, 40, 10, if round % 4 == 0 { 120 } else { 255 });
            let mut cut = Mask::new(200, 160).expect("it has a size");
            let half = PathBuilder::from_circle(100.0, 80.0, 70.0).expect("a circle");
            cut.fill_path(&half, FillRule::Winding, true, Transform::identity());
            let cut = (round % 2 == 0).then_some(&cut);
            let [mut own, mut other] = [0, 1].map(|_| Pixmap::new(200, 160).expect("a size"));
            for map in [&mut own, &mut other] {
                map.fill(tiny_skia::Color::from_rgba8(230, 230, 250, 255));
            }
            let wide = line.stroke.width;
            assert!(draw(&mut own.as_mut(), &path, &line, wide, ink, cut));
            outline(&mut other, &path, &line, ink, cut);
            let far = own.data().iter().zip(other.data());
            let far = far.map(|(a, b)| f64::from(a.abs_diff(*b)));
            let off = far.sum::<f64>() / own.data().len() as f64;
            worst = worst.max(off);
            sum += off;
        }
        // The painter counts sixteen points of a pixel, which is as far off.
        assert!(worst < 4.0 && sum / 60.0 < 2.0, "{worst} {sum}");
        // Nothing stays behind for the next one.
        COVER.with_borrow(|c| assert!(c.iter().all(|x| *x == 0)));
    }
    #[test]
    fn a_line_without_end_is_given_up_after_a_while() {
        let mut b = PathBuilder::new();
        b.move_to(0.0, 0.0);
        let turns = 60_000;
        (0..turns).for_each(|i| b.line_to([900.0, 0.0][i % 2], (i % 900) as f32));
        let path = b.finish().expect("a path");
        let mut map = Pixmap::new(900, 900).expect("it has a size");
        let line = Line {
            stroke: Stroke {
                line_join: LineJoin::Round,
                ..Stroke::default()
            },
            ..Line::default()
        };
        let mut all = vec![0; 900 * 900];
        let mut cover = Cover {
            size: [900, 900],
            all: &mut all,
            tiles: vec![false; 57 * 57],
            half: 30.0,
            left: 1000,
        };
        cover.piece([0.0, 0.0], [900.0, 900.0], [None; 2]);
        assert!(cover.left < 1000 && cover.all[899 * 900 + 899] == 0);
        let black = ColorU8::from_rgba(0, 0, 0, 255);
        assert!(draw(&mut map.as_mut(), &path, &line, 60.0, black, None));
        assert_eq!(map.pixel(450, 450).expect("a pixel").alpha(), 255);
        COVER.with_borrow(|c| assert!(c.iter().all(|x| *x == 0)));
    }
    #[test]
    fn an_end_is_where_the_line_ends_and_not_further() {
        let mut b = PathBuilder::new();
        b.move_to(10.0, 10.0);
        (0..100).for_each(|i| b.line_to(10.4 + i as f32 * 0.4, 10.0));
        let path = b.finish().expect("a path");
        for (cap, wanted) in [
            (LineCap::Butt, [0, 255, 255, 0]),
            (LineCap::Square, [255, 255, 255, 255]),
        ] {
            let mut map = Pixmap::new(70, 20).expect("it has a size");
            let line = Line {
                stroke: Stroke {
                    line_cap: cap,
                    line_join: LineJoin::Round,
                    ..Stroke::default()
                },
                ..Line::default()
            };
            let black = ColorU8::from_rgba(0, 0, 0, 255);
            assert!(draw(&mut map.as_mut(), &path, &line, 6.0, black, None));
            let got = [8, 10, 49, 51].map(|x| map.pixel(x, 9).expect("a pixel").alpha());
            assert_eq!(got, wanted, "{cap:?}");
        }
    }
}
