//! The outline a script describes point by point: the one of a context and
//! those that are objects of their own.

use crate::conv;
use crate::css::matrix::{times, M, ONE};
use crate::error::dom_error;
use crate::idl::{construct, illegal_this, op, Interface, INTERFACE};
use crate::matrix::{self, invert, moved, plane};
use crate::svg::shape::Outline;
use kobo_js::atom::sym;
use kobo_js::data::HostData;
use kobo_js::{Call, Res, Value, Vm};
use kobo_paint::canvas::{at, Path, PathBuilder, Transform};
use std::any::Any;
use std::f64::consts::{FRAC_PI_2, TAU};

/// More parts than this an outline does not get.
const MOST: usize = 200_000;

/// The six numbers of a matrix that count in the plane.
pub fn flat(m: &M) -> Transform {
    let n = [m[0], m[1], m[4], m[5], m[12], m[13]].map(|x| x as f32);
    Transform::from_row(n[0], n[1], n[2], n[3], n[4], n[5])
}

#[derive(Clone, Default)]
pub struct Trace(PathBuilder);
impl HostData for Trace {
    fn weigh(&self) -> usize {
        100 + self.0.len() * 20
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}
impl Trace {
    pub fn path(&self) -> Option<Path> {
        self.0.clone().finish()
    }
    fn is_full(&self) -> bool {
        self.0.len() >= MOST
    }
    fn go(&mut self, m: &M, x: f64, y: f64) {
        let [x, y] = at(&flat(m), [x as f32, y as f32]);
        self.0.move_to(x, y);
    }
    fn line(&mut self, m: &M, x: f64, y: f64) {
        if self.0.is_empty() {
            return self.go(m, x, y);
        }
        let [x, y] = at(&flat(m), [x as f32, y as f32]);
        self.0.line_to(x, y);
    }
    /// A curve begins where it is first drawn to if there is nothing yet.
    fn begin(&mut self, m: &M, x: f64, y: f64) {
        if self.0.is_empty() {
            self.go(m, x, y);
        }
    }
    fn cubic(&mut self, m: &M, n: [f64; 6]) {
        self.begin(m, n[0], n[1]);
        let t = flat(m);
        let p = |i: usize| at(&t, [n[i] as f32, n[i + 1] as f32]);
        let [a, b, c] = [p(0), p(2), p(4)];
        self.0.cubic_to(a[0], a[1], b[0], b[1], c[0], c[1]);
    }
    fn close(&mut self) {
        if !self.0.is_empty() {
            self.0.close();
        }
    }
    pub fn rect(&mut self, m: &M, [x, y, w, h]: [f64; 4]) {
        self.go(m, x, y);
        self.line(m, x + w, y);
        self.line(m, x + w, y + h);
        self.line(m, x, y + h);
        self.0.close();
        self.go(m, x, y);
    }
    /// Part of an ellipse: its middle, its radii, how it is turned, where it
    /// begins and ends.
    fn ellipse(&mut self, m: &M, [x, y, rx, ry, turn, from, to]: [f64; 7], left: bool) {
        let whole = if left { from - to } else { to - from };
        let sweep = if whole >= TAU {
            TAU
        } else if whole < 0.0 {
            // Against its way, whole turns bring it around once.
            TAU - (-whole) % TAU
        } else {
            whole
        };
        let sweep = if left { -sweep } else { sweep };
        let (sin, cos) = turn.sin_cos();
        let m = times(m, &plane([cos, sin, -sin, cos, x, y]));
        let on = |a: f64| (rx * a.cos(), ry * a.sin());
        let first = on(from);
        self.line(&m, first.0, first.1);
        let parts = (sweep.abs() / FRAC_PI_2).ceil().max(1.0);
        let step = sweep / parts;
        // How far the hinges are from the ends of such a part.
        let k = 4.0 / 3.0 * (step / 4.0).tan();
        for i in 0..parts as usize {
            let (a, b) = (from + step * i as f64, from + step * (i + 1) as f64);
            let (p, q) = (on(a), on(b));
            self.cubic(
                &m,
                [
                    p.0 - k * rx * a.sin(),
                    p.1 + k * ry * a.cos(),
                    q.0 + k * rx * b.sin(),
                    q.1 - k * ry * b.cos(),
                    q.0,
                    q.1,
                ],
            );
        }
    }
    /// A line towards one point and from there to another, with a round corner.
    fn arc_to(&mut self, m: &M, [x1, y1, x2, y2, r]: [f64; 5]) {
        self.begin(m, x1, y1);
        let (Some(last), Some(back)) = (self.0.last_point(), invert(m)) else {
            return;
        };
        let [x0, y0, ..] = moved(&back, [f64::from(last.x), f64::from(last.y), 0.0, 1.0]);
        let (a, b) = ((x0 - x1, y0 - y1), (x2 - x1, y2 - y1));
        let (la, lb) = (a.0.hypot(a.1), b.0.hypot(b.1));
        let (a, b) = ((a.0 / la, a.1 / la), (b.0 / lb, b.1 / lb));
        let cross = a.0 * b.1 - a.1 * b.0;
        if !cross.is_finite() || cross.abs() < 1e-9 || r == 0.0 {
            return self.line(m, x1, y1);
        }
        let half = (a.0 * b.0 + a.1 * b.1).clamp(-1.0, 1.0).acos() / 2.0;
        let (long, far) = (r / half.tan(), r / half.sin());
        let to_middle = (a.0 + b.0, a.1 + b.1);
        let l = to_middle.0.hypot(to_middle.1);
        let (cx, cy) = (x1 + to_middle.0 / l * far, y1 + to_middle.1 / l * far);
        let angle = |d: (f64, f64)| (y1 + d.1 * long - cy).atan2(x1 + d.0 * long - cx);
        self.ellipse(m, [cx, cy, r, r, 0.0, angle(a), angle(b)], cross > 0.0);
    }
    /// A rectangle with these corners, from the top left one clockwise.
    fn round_rect(&mut self, m: &M, [x, y, w, h]: [f64; 4], mut r: [[f64; 2]; 4]) {
        let backwards = (w < 0.0) != (h < 0.0);
        // Drawn backwards, its corners are where they would be on the page.
        if w < 0.0 {
            r = [r[1], r[0], r[3], r[2]];
        }
        if h < 0.0 {
            r = [r[3], r[2], r[1], r[0]];
        }
        let (wide, high) = (w.abs(), h.abs());
        let sums = [
            wide / (r[0][0] + r[1][0]),
            high / (r[1][1] + r[2][1]),
            wide / (r[2][0] + r[3][0]),
            high / (r[3][1] + r[0][1]),
        ];
        let less = sums.into_iter().fold(1.0, f64::min);
        let r = r.map(|c| c.map(|x| x * less));
        let (left, top) = (x.min(x + w), y.min(y + h));
        let (right, bottom) = (left + wide, top + high);
        let mut corners = [
            (left + r[0][0], top + r[0][1], r[0], 2.0),
            (right - r[1][0], top + r[1][1], r[1], 3.0),
            (right - r[2][0], bottom - r[2][1], r[2], 0.0),
            (left + r[3][0], bottom - r[3][1], r[3], 1.0),
        ];
        if backwards {
            corners.reverse();
        }
        for (i, (cx, cy, [rx, ry], quarter)) in corners.into_iter().enumerate() {
            let mut ends = [quarter * FRAC_PI_2, (quarter + 1.0) * FRAC_PI_2];
            if backwards {
                ends.reverse();
            }
            if i == 0 {
                self.go(m, cx + rx * ends[0].cos(), cy + ry * ends[0].sin());
            }
            self.ellipse(m, [cx, cy, rx, ry, 0.0, ends[0], ends[1]], backwards);
        }
        self.0.close();
        self.go(m, x, y);
    }
    fn add(&mut self, other: &Path, m: &M) {
        if let Some(p) = other.clone().transform(flat(m)) {
            self.0.push_path(&p);
        }
    }
}

/// Which step a call adds, by the number its name comes with.
pub const STEPS: [(&str, u8, u32); 9] = [
    ("moveTo", 2, 0),
    ("lineTo", 2, 1),
    ("quadraticCurveTo", 4, 2),
    ("bezierCurveTo", 6, 3),
    ("arcTo", 5, 4),
    ("rect", 4, 5),
    ("arc", 5, 6),
    ("ellipse", 7, 7),
    ("roundRect", 4, 8),
];
/// Adds a step to a path, drawn in these coordinates.
pub fn step(vm: &mut Vm, c: &Call, m: &M, trace: fn(&mut Vm, Value) -> &mut Trace) -> Res<Value> {
    let (_, many, what) = STEPS[c.data as usize];
    crate::idl::need(vm, c, usize::from(many))?;
    let mut n = [0.0; 7];
    for (i, n) in n.iter_mut().enumerate().take(many.into()) {
        let v = c.arg(vm, i);
        *n = vm.to_number(v)?;
    }
    let left = c.arg(vm, many.into());
    let left = matches!(what, 6 | 7) && vm.truthy(left);
    let radii = match what {
        8 => corners(vm, c)?,
        _ => Some([[0.0; 2]; 4]),
    };
    let radius = match what {
        4 => n[4],
        6 => n[2],
        7 => n[2].min(n[3]),
        _ => 0.0,
    };
    let Some(radii) = radii.filter(|_| n.iter().all(|x| x.is_finite())) else {
        return Ok(Value::UNDEFINED);
    };
    if radius < 0.0 {
        let words = "A radius is not less than 0.";
        return Err(dom_error(vm, "IndexSizeError", words));
    }
    let t = trace(vm, c.this);
    if t.is_full() {
        return Ok(Value::UNDEFINED);
    }
    let [a, b, d, e, f, g, h] = n;
    match what {
        0 => t.go(m, a, b),
        1 => t.line(m, a, b),
        2 => {
            t.begin(m, a, b);
            let to = flat(m);
            let p = at(&to, [a as f32, b as f32]);
            let q = at(&to, [d as f32, e as f32]);
            t.0.quad_to(p[0], p[1], q[0], q[1]);
        }
        3 => t.cubic(m, [a, b, d, e, f, g]),
        4 => t.arc_to(m, [a, b, d, e, f]),
        5 => t.rect(m, [a, b, d, e]),
        6 => t.ellipse(m, [a, b, d, d, 0.0, e, f], left),
        7 => t.ellipse(m, [a, b, d, e, f, g, h], left),
        _ => t.round_rect(m, [a, b, d, e], radii),
    }
    Ok(Value::UNDEFINED)
}
/// The radii of `roundRect`: one for all corners, or up to four of them.
/// `None` if one is not a number.
fn corners(vm: &mut Vm, c: &Call) -> Res<Option<[[f64; 2]; 4]>> {
    let v = c.arg(vm, 4);
    let many = match v.as_object() {
        Some(o) => {
            let f = vm.get(o, sym::ITERATOR)?;
            vm.is_callable(f)
        }
        None => false,
    };
    let list = match many {
        true => conv::sequence(vm, v)?,
        _ if v.is_undefined() => vec![Value::int(0)],
        _ => vec![v],
    };
    if !(1..=4).contains(&list.len()) {
        return Err(vm.range_error("A rectangle has one to four radii."));
    }
    let mut all = Vec::new();
    for v in list {
        let r = if v.is_object() {
            let [x, y, ..] = matrix::point_from_dict(vm, v)?;
            [x, y]
        } else {
            [vm.to_number(v)?; 2]
        };
        if !r.iter().all(|x| x.is_finite()) {
            return Ok(None);
        }
        if r.iter().any(|x| *x < 0.0) {
            return Err(vm.range_error("A radius is not less than 0."));
        }
        all.push(r);
    }
    let of = |i: usize| match all.len() {
        1 => all[0],
        2 => all[i % 2],
        3 => all[[0, 1, 2, 1][i]],
        _ => all[i],
    };
    Ok(Some(std::array::from_fn(of)))
}
pub fn close(t: &mut Trace) {
    t.close();
}

fn own(vm: &mut Vm, v: Value) -> &mut Trace {
    vm.host_data_mut::<Trace>(v).expect("just looked")
}
fn add_step(vm: &mut Vm, c: &Call) -> Res<Value> {
    if vm.host_data::<Trace>(c.this).is_none() {
        return illegal_this(vm);
    }
    step(vm, c, &ONE, own)
}
pub static PATH: Interface = Interface {
    name: "Path2D",
    make: Some((0, |vm, c| {
        let v = c.arg(vm, 0);
        let t = if v.is_undefined() {
            Trace::default()
        } else if let Some(t) = vm.host_data::<Trace>(v) {
            t.clone()
        } else {
            let text = vm.to_text(v)?.to_string();
            let mut t = Trace::default();
            for part in Outline::of_path(&text).0 {
                for (i, p) in part.iter().take(MOST - t.0.len().min(MOST)).enumerate() {
                    match i {
                        0 => t.go(&ONE, p.0, p.1),
                        _ => t.line(&ONE, p.0, p.1),
                    }
                }
                if part.len() > 2 && part.first() == part.last() {
                    t.close();
                }
            }
            t
        };
        construct(vm, c, &PATH, t)
    })),
    methods: &[
        op("addPath", 1, |vm, c| {
            let (from, v) = (c.arg(vm, 0), c.arg(vm, 1));
            let m = matrix::from_dict(vm, v)?.0;
            if vm.host_data::<Trace>(c.this).is_none() {
                return illegal_this(vm);
            }
            let Some(other) = vm.host_data::<Trace>(from) else {
                return Err(vm.type_error("This is not a path."));
            };
            let other = other.path().filter(|p| p.len() <= MOST);
            let t = own(vm, c.this);
            if let Some(o) = other.filter(|_| !t.is_full()) {
                t.add(&o, &m);
            }
            Ok(Value::UNDEFINED)
        }),
        op("closePath", 0, |vm, c| {
            if vm.host_data::<Trace>(c.this).is_none() {
                return illegal_this(vm);
            }
            own(vm, c.this).close();
            Ok(Value::UNDEFINED)
        }),
        op("moveTo", 2, add_step).with(0),
        op("lineTo", 2, add_step).with(1),
        op("quadraticCurveTo", 4, add_step).with(2),
        op("bezierCurveTo", 6, add_step).with(3),
        op("arcTo", 5, add_step).with(4),
        op("rect", 4, add_step).with(5),
        op("arc", 5, add_step).with(6),
        op("ellipse", 7, add_step).with(7),
        op("roundRect", 4, add_step).with(8),
    ],
    ..INTERFACE
};
