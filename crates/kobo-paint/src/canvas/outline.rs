//! What is true of an outline before anything is painted: which of its parts
//! have a length, and which points are in it.

use std::borrow::Cow;
use tiny_skia::{FillRule, Path, PathBuilder, PathSegment, Point};

/// A path without the parts that go nowhere. A line of a canvas has no dot
/// where a shape would be if it had a size, whatever its ends look like.
/// `None` if nothing is left.
pub fn pruned(p: &Path) -> Option<Cow<'_, Path>> {
    let mut last = Point::zero();
    let mut is_bare = false;
    let goes_nowhere = |s: PathSegment| {
        let was_bare = is_bare;
        is_bare = matches!(s, PathSegment::MoveTo(_));
        let from = last;
        match s {
            PathSegment::MoveTo(p) => {
                last = p;
                false
            }
            PathSegment::Close => was_bare,
            s => {
                last = end_of(s).unwrap_or(last);
                is_point(s, from)
            }
        }
    };
    if !p.segments().any(goes_nowhere) {
        return Some(Cow::Borrowed(p));
    }
    let mut out = PathBuilder::new();
    let (mut first, mut last, mut is_open) = (Point::zero(), Point::zero(), false);
    for s in p.segments() {
        match s {
            PathSegment::MoveTo(p) => (first, last, is_open) = (p, p, false),
            PathSegment::Close => {
                if is_open {
                    out.close();
                }
                (last, is_open) = (first, false);
            }
            s if is_point(s, last) => {}
            s => {
                if !std::mem::replace(&mut is_open, true) {
                    out.move_to(last.x, last.y);
                }
                match s {
                    PathSegment::QuadTo(a, b) => out.quad_to(a.x, a.y, b.x, b.y),
                    PathSegment::CubicTo(a, b, c) => out.cubic_to(a.x, a.y, b.x, b.y, c.x, c.y),
                    PathSegment::LineTo(a) | PathSegment::MoveTo(a) => out.line_to(a.x, a.y),
                    PathSegment::Close => {}
                }
                last = end_of(s).unwrap_or(last);
            }
        }
    }
    out.finish().map(Cow::Owned)
}
fn end_of(s: PathSegment) -> Option<Point> {
    match s {
        PathSegment::MoveTo(p)
        | PathSegment::LineTo(p)
        | PathSegment::QuadTo(_, p)
        | PathSegment::CubicTo(_, _, p) => Some(p),
        PathSegment::Close => None,
    }
}
fn is_point(s: PathSegment, from: Point) -> bool {
    match s {
        PathSegment::LineTo(a) => a == from,
        PathSegment::QuadTo(a, b) => a == from && b == from,
        PathSegment::CubicTo(a, b, c) => a == from && b == from && c == from,
        PathSegment::MoveTo(_) | PathSegment::Close => false,
    }
}

/// What is this near to an edge is on it, in pixels.
const NEAR: f64 = 5e-3;
/// The straight parts of one curve are no more than this.
const PARTS: f64 = 256.0;

/// Whether a point is in a path. One that is on an edge is in it.
pub fn holds(path: &Path, rule: FillRule, p: [f32; 2]) -> bool {
    let p = p.map(f64::from);
    let mut turns = 0i64;
    let mut is_on = false;
    each_side(path, |a, b| {
        is_on |= is_between(a, b, p);
        let side = (b[0] - a[0]) * (p[1] - a[1]) - (p[0] - a[0]) * (b[1] - a[1]);
        if a[1] <= p[1] && b[1] > p[1] && side > 0.0 {
            turns += 1;
        } else if a[1] > p[1] && b[1] <= p[1] && side < 0.0 {
            turns -= 1;
        }
    });
    is_on
        || match rule {
            FillRule::Winding => turns != 0,
            FillRule::EvenOdd => turns % 2 != 0,
        }
}
fn is_between(a: [f64; 2], b: [f64; 2], p: [f64; 2]) -> bool {
    let along = [b[0] - a[0], b[1] - a[1]];
    let to = [p[0] - a[0], p[1] - a[1]];
    let long = along[0] * along[0] + along[1] * along[1];
    let t = match long > 0.0 {
        true => ((to[0] * along[0] + to[1] * along[1]) / long).clamp(0.0, 1.0),
        false => 0.0,
    };
    (to[0] - along[0] * t).hypot(to[1] - along[1] * t) <= NEAR
}
/// Goes around a path in straight lines, and closes what is open.
fn each_side(path: &Path, mut side: impl FnMut([f64; 2], [f64; 2])) {
    let at = |p: Point| [f64::from(p.x), f64::from(p.y)];
    let (mut first, mut last) = ([0.0; 2], [0.0; 2]);
    let mut curve = |all: &[[f64; 2]], last: [f64; 2]| {
        let long: f64 = all.windows(2).map(|w| far(w[0], w[1])).sum();
        // A curve as long as an arm of a clock has as many parts as it needs to
        // look round, and none has more than can be seen.
        let parts = match all.len() {
            2 => 1.0,
            _ => (long.sqrt() * 4.0).clamp(4.0, PARTS).ceil(),
        };
        let mut from = last;
        for i in 1..=parts as u32 {
            let to = on_curve(all, f64::from(i) / parts);
            side(from, to);
            from = to;
        }
    };
    for s in path.segments() {
        match s {
            PathSegment::MoveTo(p) => {
                // One that is closed, or none yet, has no side to add. The
                // corner of everything would be on it.
                if last != first {
                    curve(&[last, first], last);
                }
                first = at(p);
                last = first;
                continue;
            }
            PathSegment::LineTo(p) => curve(&[last, at(p)], last),
            PathSegment::QuadTo(a, b) => curve(&[last, at(a), at(b)], last),
            PathSegment::CubicTo(a, b, c) => curve(&[last, at(a), at(b), at(c)], last),
            PathSegment::Close => {
                curve(&[last, first], last);
                last = first;
                continue;
            }
        }
        last = end_of(s).map_or(last, at);
    }
    if last != first {
        curve(&[last, first], last);
    }
}
fn far(a: [f64; 2], b: [f64; 2]) -> f64 {
    (b[0] - a[0]).hypot(b[1] - a[1])
}
/// A point of a curve by its hinges, of which there are four at most.
fn on_curve(all: &[[f64; 2]], t: f64) -> [f64; 2] {
    let mut now = [[0.0; 2]; 4];
    let many = all.len().min(4);
    now[..many].copy_from_slice(&all[..many]);
    for left in (1..many).rev() {
        for i in 0..left {
            now[i] = std::array::from_fn(|k| now[i][k] + (now[i + 1][k] - now[i][k]) * t);
        }
    }
    now[0]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_that_goes_nowhere_is_no_part_of_a_path() {
        let mut b = PathBuilder::new();
        b.move_to(5.0, 5.0);
        b.line_to(5.0, 5.0);
        b.quad_to(5.0, 5.0, 5.0, 5.0);
        b.close();
        assert!(pruned(&b.finish().expect("a path")).is_none());
        let mut b = PathBuilder::new();
        b.move_to(1.0, 1.0);
        b.line_to(1.0, 1.0);
        b.line_to(4.0, 1.0);
        b.close();
        let p = b.finish().expect("a path");
        let left = pruned(&p).expect("one line is left");
        assert_eq!(left.len(), 3);
        assert!(matches!(pruned(&left), Some(Cow::Borrowed(_))));
    }
    #[test]
    fn a_point_on_an_edge_is_in_a_path_and_one_beside_it_is_not() {
        let mut b = PathBuilder::new();
        b.move_to(0.0, 0.0);
        b.line_to(20.0, 0.0);
        b.line_to(20.0, 20.0);
        b.line_to(0.0, 20.0);
        let p = b.finish().expect("a path");
        for inside in [
            [0.0, 0.0],
            [20.0, 20.0],
            [10.0, 20.0],
            [0.0, 10.0],
            [3.0, 3.0],
        ] {
            assert!(holds(&p, FillRule::Winding, inside), "{inside:?}");
        }
        for outside in [[10.0, -0.01], [20.01, 10.0], [-3.0, 0.0]] {
            assert!(!holds(&p, FillRule::EvenOdd, outside), "{outside:?}");
        }
        let round = PathBuilder::from_circle(50.0, 50.0, 40.0).expect("a circle");
        assert!(!holds(&round, FillRule::Winding, [0.0, 0.0]));
        assert!(holds(&round, FillRule::Winding, [50.0, 10.05]));
        assert!(!holds(&round, FillRule::Winding, [50.0, 9.95]));
    }
}
