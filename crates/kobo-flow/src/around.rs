//! What lines go around at the side of a float that has a shape of its own.
//!
//! A shape is worked out once the size of the float is known. Boxes with round
//! corners and ellipses stay what they are, as a line that touches one is to
//! begin exactly where it does, and one made of many short sides would have it
//! begin a little further in.

use crate::style::{round_with, Around, AroundShape, Mode, Radius};

/// A shape along lines, from the corner of the float where the first of them
/// begins: along them first, and then across.
#[derive(Clone, Debug)]
pub(crate) enum Form {
    /// Its sides from the left one on, and how round its corners are from the
    /// upper left one on and how they are bent, see [`Around::bends`].
    Round([f32; 4], [[f32; 2]; 4], [f32; 4]),
    /// The corners, one after another, and how far lines stay away.
    Corners(Vec<[f32; 2]>, f32),
    /// From where to where something is in each step of so much, and how far
    /// lines stay away. They begin so far along the lines and across them.
    Rows {
        rows: Vec<Option<[f32; 2]>>,
        at: [f32; 2],
        each: f32,
        margin: f32,
    },
}
impl Form {
    /// The same so far along the lines and across them.
    pub fn moved(mut self, [x, y]: [f32; 2]) -> Form {
        match &mut self {
            Form::Round([l, t, r, b], ..) => {
                (*l, *r) = (*l + x, *r + x);
                (*t, *b) = (*t + y, *b + y);
            }
            Form::Corners(all, _) => {
                for c in all {
                    *c = [c[0] + x, c[1] + y];
                }
            }
            Form::Rows { at, .. } => *at = [at[0] + x, at[1] + y],
        }
        self
    }
    /// How far it reaches to the left and to the right between two heights.
    pub fn reach(&self, from: f32, to: f32) -> Option<[f32; 2]> {
        match self {
            Form::Round(sides, radii, bends) => of_round(*sides, radii, bends, from, to),
            Form::Corners(all, by) => of_corners(all, *by, from, to),
            Form::Rows {
                rows,
                at,
                each,
                margin,
            } => {
                let one = |r: &[f32; 2]| [r[0] + at[0], r[1] + at[0]];
                of_rows(rows, *each, *margin, from - at[1], to - at[1]).map(|r| one(&r))
            }
        }
    }
}
fn of_round(
    [l, t, r, b]: [f32; 4],
    radii: &[[f32; 2]; 4],
    bends: &[f32; 4],
    from: f32,
    to: f32,
) -> Option<[f32; 2]> {
    if to <= t || from >= b || r <= l || b <= t {
        return None;
    }
    let (from, to) = (from.max(t), to.min(b));
    // How far a corner is in from its side, so far from where it begins.
    let bent = |[rx, ry]: [f32; 2], bend: f32, off: f32| {
        let part = (f64::from(off) / f64::from(ry)).clamp(0.0, 1.0);
        if bend == 1.0 {
            return rx - (f64::from(rx) * (1.0 - part * part).sqrt()) as f32;
        }
        // One that goes inwards is the other one turned over.
        let power = f64::from(bend.abs()).exp2();
        let along = |part: f64| (1.0 - part.powf(power)).powf(1.0 / power);
        let out = match bend < 0.0 {
            true => 1.0 - along(1.0 - part),
            false => along(part),
        };
        rx - (f64::from(rx) * out) as f32
    };
    let side = |i: usize, k: usize| {
        let (upper, lower) = (radii[i], radii[k]);
        // The place that is nearest to where it is straight counts.
        let (ends, begins) = (t + upper[1], b - lower[1]);
        if to < ends && upper[1] > 0.0 {
            bent(upper, bends[i], ends - to)
        } else if from > begins && lower[1] > 0.0 {
            bent(lower, bends[k], from - begins)
        } else {
            0.0
        }
    };
    Some([l + side(0, 3), r - side(1, 2)])
}
fn of_corners(corners: &[[f32; 2]], by: f32, from: f32, to: f32) -> Option<[f32; 2]> {
    let mut out: Option<[f32; 2]> = None;
    let mut add = |x: f32| {
        let [l, r] = out.unwrap_or([x, x]);
        out = Some([l.min(x), r.max(x)]);
    };
    let next = corners.iter().skip(1).chain(corners.first());
    for (&a, &b) in corners.iter().zip(next) {
        // The room around a corner is round.
        let off = (from - a[1]).max(a[1] - to).max(0.0);
        // Touching the end of a line alone takes none of its room.
        if off < by || (from >= to && off <= by) {
            let x = (by * by - off * off).sqrt();
            add(a[0] - x);
            add(a[0] + x);
        }
        // And that around an edge is as wide everywhere.
        let [x, y] = [b[0] - a[0], b[1] - a[1]];
        let long = x.hypot(y);
        let aside = match by > 0.0 && long > 0.0 {
            true => [y * by / long, -x * by / long],
            false => [0.0; 2],
        };
        for s in [1.0, -1.0] {
            let a = [a[0] + s * aside[0], a[1] + s * aside[1]];
            let b = [a[0] + x, a[1] + y];
            let (a, b) = if a[1] <= b[1] { (a, b) } else { (b, a) };
            let touches = from < to && (b[1] == from || a[1] == to);
            if b[1] < from || a[1] > to || touches {
                continue;
            }
            let at = |y: f32| match b[1] > a[1] {
                true => a[0] + (b[0] - a[0]) * ((y - a[1]) / (b[1] - a[1])).clamp(0.0, 1.0),
                false => a[0],
            };
            add(at(from));
            add(if b[1] > a[1] { at(to) } else { b[0] });
        }
    }
    out
}
fn of_rows(rows: &[Option<[f32; 2]>], each: f32, by: f32, from: f32, to: f32) -> Option<[f32; 2]> {
    let first = ((from - by) / each).floor().max(0.0) as usize;
    let end = ((to + by) / each).ceil().max(0.0) as usize;
    let mut out: Option<[f32; 2]> = None;
    for (i, row) in rows.iter().enumerate().take(end).skip(first) {
        let Some([l, r]) = row else { continue };
        let (top, low) = (i as f32 * each, (i + 1) as f32 * each);
        let off = (from - low).max(top - to).max(0.0);
        // A row that only touches takes no room.
        if off > by || (off == by && (low <= from || top >= to)) {
            continue;
        }
        let more = (by * by - off * off).max(0.0).sqrt();
        let [a, b] = out.unwrap_or([l - more, r + more]);
        out = Some([a.min(l - more), b.max(r + more)]);
    }
    out
}

impl Around {
    /// The shape for a float that is that large with its margin.
    pub(crate) fn form(&self, whole: [f32; 2], edges: [[f32; 4]; 3], mode: Mode) -> Form {
        let mut inner = [0.0; 4];
        for e in &edges[..self.within.min(3)] {
            for (i, x) in inner.iter_mut().enumerate() {
                *x += e[i];
            }
        }
        let at = [inner[3], inner[0]];
        let w = (whole[0] - inner[1] - inner[3]).max(0.0);
        let h = (whole[1] - inner[0] - inner[2]).max(0.0);
        let of = |l: &[f32; 2], whole: f32| l[0] + l[1] * whole;
        let round = |[l, t, r, b]: [f32; 4], radii: [[f32; 2]; 4]| {
            let by = self.margin;
            let sides = [l - by, t - by, r + by, b + by];
            let bends = match self.shape {
                AroundShape::Box => self.bends,
                _ => [1.0; 4],
            };
            // A corner that goes all the way out is not round at all.
            let radii = [0, 1, 2, 3].map(|i| match bends[i] == f32::INFINITY {
                true => [0.0; 2],
                false => radii[i].map(|r| r + by),
            });
            Form::Round(sides, radii, bends)
        };
        let form = match &self.shape {
            AroundShape::Box => round([0.0, 0.0, w, h], self.radii(whole, [w, h], None, &edges)),
            AroundShape::Inset(s) => {
                let [t, r, b, l] = [of(&s[0], h), of(&s[1], w), of(&s[2], h), of(&s[3], w)];
                let (r, b) = ((w - r).max(l), (h - b).max(t));
                let size = Some([r - l, b - t]);
                round([l, t, r, b], self.radii(whole, [w, h], size, &edges))
            }
            AroundShape::Ellipse(radii, middle, is_circle) => {
                let c = [of(&middle[0], w), of(&middle[1], h)];
                let r = Radius::both(radii, c, [w, h], *is_circle);
                let sides = [c[0] - r[0], c[1] - r[1], c[0] + r[0], c[1] + r[1]];
                round(sides, [r; 4])
            }
            AroundShape::Polygon(p) => {
                let all = p.iter().map(|p| [of(&p[0], w), of(&p[1], h)]).collect();
                Form::Corners(all, self.margin)
            }
            AroundShape::Line(t) => Form::Corners(t.0.corners([w, h]), self.margin),
            AroundShape::Rows(t) => {
                let (rows, each) = t.0.rows([w, h], mode.vertical);
                Form::Rows {
                    rows,
                    at: [0.0; 2],
                    each: each.max(0.01),
                    margin: self.margin,
                }
            }
        };
        let rows_from_right = mode.vertical && mode.from_right;
        match mode.vertical {
            false => form.moved(at),
            true => match form {
                // What goes down is along the lines, and what goes across is
                // from the side of the first of them.
                Form::Round([l, t, r, b], [a, b2, c, d], [e, f, g, h]) => {
                    let turn = |[x, y]: [f32; 2]| [y, x];
                    let (x, y) = (at[0], at[1]);
                    match rows_from_right {
                        false => Form::Round(
                            [t + y, l + x, b + y, r + x],
                            [turn(a), turn(d), turn(c), turn(b2)],
                            [e, h, g, f],
                        ),
                        true => Form::Round(
                            [t + y, whole[0] - r - x, b + y, whole[0] - l - x],
                            [turn(b2), turn(c), turn(d), turn(a)],
                            [f, g, h, e],
                        ),
                    }
                }
                Form::Corners(mut all, by) => {
                    for c in &mut all {
                        let [x, y] = [c[0] + at[0], c[1] + at[1]];
                        *c = [y, if rows_from_right { whole[0] - x } else { x }];
                    }
                    Form::Corners(all, by)
                }
                Form::Rows {
                    mut rows,
                    each,
                    margin,
                    ..
                } => {
                    let across = match rows_from_right {
                        // The last one of them ends where the box does, if not
                        // a little further.
                        true => {
                            rows.reverse();
                            whole[0] - at[0] - rows.len() as f32 * each
                        }
                        false => at[0],
                    };
                    Form::Rows {
                        rows,
                        at: [at[1], across],
                        each,
                        margin,
                    }
                }
            },
        }
    }
    /// How round the corners of such a box are, or of one that is set in and
    /// comes to a size of its own.
    fn radii(
        &self,
        whole: [f32; 2],
        within: [f32; 2],
        set_in: Option<[f32; 2]>,
        edges: &[[f32; 4]; 3],
    ) -> [[f32; 2]; 4] {
        let Some(round) = &self.round else {
            return [[0.0; 2]; 4];
        };
        let m = &edges[0];
        let border_box = [whole[0] - m[1] - m[3], whole[1] - m[0] - m[2]];
        let size = set_in.unwrap_or(border_box);
        let share = if set_in.is_some() { within } else { border_box };
        let of = |l: &[f32; 2], whole: f32| (l[0] + l[1] * whole).max(0.0);
        let mut radii = round.map(|c| [0, 1].map(|i| of(&c[i], share[i])));
        // Those that do not go beside each other all shrink alike.
        let beside = [(0, 1, 0), (1, 2, 1), (2, 3, 0), (3, 0, 1)];
        let fits = |(a, b, i): (usize, usize, usize)| {
            let both: f32 = radii[a][i] + radii[b][i];
            size[i].max(0.0) / both.max(size[i]).max(0.001)
        };
        let by = beside.map(fits).into_iter().fold(1.0, f32::min);
        let sides = [[3, 0], [1, 0], [1, 2], [3, 2]];
        for (r, sides) in radii.iter_mut().zip(sides) {
            for i in 0..2 {
                r[i] *= by;
                if set_in.is_some() {
                    continue;
                }
                r[i] = match self.within {
                    0 => round_with(r[i], m[sides[i]]),
                    n => {
                        let less = edges[1..n.min(3)].iter();
                        (r[i] - less.map(|e| e[sides[i]]).sum::<f32>()).max(0.0)
                    }
                };
            }
        }
        radii
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn around(shape: AroundShape) -> Around {
        Around {
            shape,
            within: 0,
            margin: 0.0,
            round: None,
            bends: [1.0; 4],
        }
    }
    fn form(a: &Around, size: [f32; 2], mode: Mode) -> Form {
        a.form(size, [[0.0; 4]; 3], mode)
    }
    #[test]
    fn a_line_beside_a_circle_begins_exactly_at_it() {
        let half = [0.0, 0.5];
        let near = [Radius::NEAR; 2];
        let circle = around(AroundShape::Ellipse(near, [half; 2], true));
        let f = form(&circle, [120.0, 120.0], Mode::default());
        // Three, four and five make a right angle.
        assert_eq!(f.reach(0.0, 24.0), Some([12.0, 108.0]));
        assert_eq!(f.reach(96.0, 120.0), Some([12.0, 108.0]));
        assert_eq!(f.reach(24.0, 96.0), Some([0.0, 120.0]));
        assert_eq!(f.reach(120.0, 130.0), None);
    }
    #[test]
    fn lines_go_into_the_corners_that_a_box_leaves_out() {
        let boxed = |bend: f32| Around {
            round: Some([[[50.0, 0.0]; 2]; 4]),
            bends: [bend; 4],
            ..around(AroundShape::Box)
        };
        let left = |bend: f32| {
            let f = form(&boxed(bend), [100.0, 100.0], Mode::default());
            f.reach(0.0, 30.0).map(|r| r[0].round())
        };
        assert_eq!(left(1.0), Some(4.0));
        assert_eq!(left(0.0), Some(20.0));
        assert_eq!(left(-1.0), Some(40.0));
        assert_eq!(left(f32::NEG_INFINITY), Some(50.0));
        assert_eq!(left(f32::INFINITY), Some(0.0));
    }
    #[test]
    fn a_shape_beside_lines_that_run_down_is_turned_with_them() {
        // Only the right half of a box, which lines from the right meet first.
        let half = around(AroundShape::Inset([
            [0.0; 2],
            [0.0; 2],
            [10.0, 0.0],
            [0.0, 0.5],
        ]));
        let mode = |from_right| Mode {
            vertical: true,
            from_right,
            reversed: false,
        };
        let f = form(&half, [40.0, 60.0], mode(true));
        assert_eq!(f.reach(0.0, 20.0), Some([0.0, 50.0]));
        assert_eq!(f.reach(20.0, 40.0), None);
        let f = form(&half, [40.0, 60.0], mode(false));
        assert_eq!(f.reach(0.0, 20.0), None);
        assert_eq!(f.reach(20.0, 40.0), Some([0.0, 50.0]));
    }
    #[test]
    fn rows_of_a_picture_keep_lines_away_on_all_sides() {
        let rows = vec![None, None, Some([4.0, 6.0]), None];
        let f = Form::Rows {
            rows,
            at: [10.0, 0.0],
            each: 1.0,
            margin: 1.0,
        };
        assert_eq!(f.reach(2.0, 3.0), Some([13.0, 17.0]));
        assert_eq!(f.reach(0.0, 1.0), None);
        assert_eq!(f.reach(1.5, 1.8).map(|r| r[1] > 16.0), Some(true));
    }
}
