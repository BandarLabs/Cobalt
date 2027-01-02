//! Outlines: how long a path is, what it holds, and the box around it.

use super::{is, numbers, written};
use crate::css::cascade;
use crate::css::matrix::{times, M, ONE};
use crate::matrix::{moved, plane};
use crate::page::page;
use crate::rect::Rect;
use kobo_dom::{ns, Dom, NodeId};
use kobo_js::Vm;
use std::rc::Rc;

pub type P = (f64, f64);

/// The next number of a list and what follows it.
pub fn number(s: &str) -> Option<(f64, &str)> {
    let s = s.trim_start_matches(|c: char| c.is_ascii_whitespace() || c == ',');
    let b = s.as_bytes();
    let digits = |mut i: usize| {
        while b.get(i).is_some_and(u8::is_ascii_digit) {
            i += 1;
        }
        i
    };
    let start = usize::from(matches!(b.first(), Some(b'+' | b'-')));
    let mut end = digits(start);
    let mut some = end > start;
    if b.get(end) == Some(&b'.') {
        // A point that nothing follows is not a part of the number.
        let more = digits(end + 1);
        if more > end + 1 {
            (some, end) = (true, more);
        }
    }
    if !some {
        return None;
    }
    if matches!(b.get(end), Some(b'e' | b'E')) {
        let sign = usize::from(matches!(b.get(end + 1), Some(b'+' | b'-')));
        let more = digits(end + 1 + sign);
        if more > end + 1 + sign {
            end = more;
        }
    }
    Some((s[..end].parse().ok()?, &s[end..]))
}

/// The matrix of a `transform` attribute. Drawings write bare numbers, and a
/// turn may name the point it is about.
pub fn transform(s: &str) -> M {
    functions(s).iter().fold(ONE, |m, f| times(&m, &f.matrix()))
}
/// One function of such a list.
pub struct Function {
    pub name: String,
    pub given: Vec<f64>,
}
impl Function {
    pub fn matrix(&self) -> M {
        let n = |i: usize| self.given.get(i).copied();
        let at = |i: usize| n(i).unwrap_or(0.0);
        match &*self.name {
            "matrix" => plane([at(0), at(1), at(2), at(3), at(4), at(5)]),
            "translate" => plane([1.0, 0.0, 0.0, 1.0, at(0), at(1)]),
            "scale" => plane([at(0), 0.0, 0.0, n(1).unwrap_or(at(0)), 0.0, 0.0]),
            "rotate" => {
                let turn = crate::css::matrix::about(0.0, 0.0, 1.0, at(0));
                let to = plane([1.0, 0.0, 0.0, 1.0, at(1), at(2)]);
                let back = plane([1.0, 0.0, 0.0, 1.0, -at(1), -at(2)]);
                times(&times(&to, &turn), &back)
            }
            "skewX" => plane([1.0, 0.0, at(0).to_radians().tan(), 1.0, 0.0, 0.0]),
            _ => plane([1.0, at(0).to_radians().tan(), 0.0, 1.0, 0.0, 0.0]),
        }
    }
    /// The same as the property that goes by the name of the attribute has it,
    /// which wants units.
    pub fn in_style(&self) -> String {
        let write = |all: &[f64], unit: &str| -> String {
            let number = crate::css::value::number;
            let all: Vec<String> = all.iter().map(|&n| number(n) + unit).collect();
            all.join(", ")
        };
        match &*self.name {
            "translate" => format!("translate({})", write(&self.given, "px")),
            "skewX" | "skewY" | "rotate" if self.given.len() == 1 => {
                format!("{}({})", self.name, write(&self.given, "deg"))
            }
            "rotate" => {
                let m = self.matrix();
                let all = [m[0], m[1], m[4], m[5], m[12], m[13]];
                format!("matrix({})", write(&all, ""))
            }
            _ => format!("{}({})", self.name, write(&self.given, "")),
        }
    }
}
/// The functions of a `transform` attribute, or none if any of it is wrong.
pub fn functions(s: &str) -> Vec<Function> {
    let mut out = Vec::new();
    let mut rest = s.trim_ascii();
    loop {
        if rest.is_empty() {
            return out;
        }
        if !out.is_empty() {
            // There is more after a comma, or it is wrong.
            rest = rest.strip_prefix(',').unwrap_or(rest).trim_ascii_start();
        }
        let Some((name, more)) = rest.split_once('(') else {
            return Vec::new();
        };
        let Some((given, more)) = more.split_once(')') else {
            return Vec::new();
        };
        let f = Function {
            name: name.trim().into(),
            given: numbers(given),
        };
        let right = match &*f.name {
            "matrix" => f.given.len() == 6,
            "translate" | "scale" => matches!(f.given.len(), 1 | 2),
            "rotate" => matches!(f.given.len(), 1 | 3),
            "skewX" | "skewY" => f.given.len() == 1,
            _ => false,
        };
        if !right {
            return Vec::new();
        }
        out.push(f);
        rest = more.trim_ascii_start();
    }
}

/// A part of an ellipse: its middle, how far it reaches from there both ways,
/// how it is turned, and where the part begins and how far it goes round.
pub struct Round {
    mid: P,
    size: P,
    turn: (f64, f64),
    start: f64,
    angle: f64,
}
/// The part of an ellipse that goes from one point to another, by the way of the
/// standard from two ends to a middle and two angles. `None` for one that is a
/// straight line. How it goes is the longer way round, and with rising angles.
pub fn round(from: P, size: P, turn: f64, (large, sweep): (bool, bool), to: P) -> Option<Round> {
    let (mut rx, mut ry) = (size.0.abs(), size.1.abs());
    if rx == 0.0 || ry == 0.0 || from == to {
        return None;
    }
    let (sin, cos) = turn.to_radians().sin_cos();
    let (dx, dy) = ((from.0 - to.0) / 2.0, (from.1 - to.1) / 2.0);
    let (x, y) = (cos * dx + sin * dy, cos * dy - sin * dx);
    let over = (x / rx).powi(2) + (y / ry).powi(2);
    if over > 1.0 {
        (rx, ry) = (rx * over.sqrt(), ry * over.sqrt());
    }
    let below = (rx * y).powi(2) + (ry * x).powi(2);
    let k = (((rx * ry).powi(2) - below) / below).max(0.0).sqrt();
    let k = if large == sweep { -k } else { k };
    let (cx, cy) = (k * rx * y / ry, -k * ry * x / rx);
    let mid = (from.0 + to.0) / 2.0 + cos * cx - sin * cy;
    let mid = (mid, (from.1 + to.1) / 2.0 + sin * cx + cos * cy);
    let start = ((y - cy) / ry).atan2((x - cx) / rx);
    let mut angle = ((-y - cy) / ry).atan2((-x - cx) / rx) - start;
    // One that is far longer than wide has its middle or its ends beyond all
    // numbers, and looks like a line.
    let is_near = |v: f64| v.abs() < 1e12;
    if ![mid.0, mid.1, rx, ry].into_iter().all(is_near) || !angle.is_finite() {
        return None;
    }
    let whole = std::f64::consts::TAU;
    if sweep && angle < 0.0 {
        angle += whole;
    } else if !sweep && angle > 0.0 {
        angle -= whole;
    }
    Some(Round {
        mid,
        size: (rx, ry),
        turn: (sin, cos),
        start,
        angle,
    })
}
impl Round {
    /// The point at an angle.
    fn at(&self, angle: f64) -> P {
        let (s, c) = angle.sin_cos();
        self.placed((c, s))
    }
    /// Where a point of the circle that has a radius of one comes to.
    fn placed(&self, p: P) -> P {
        let (sin, cos) = self.turn;
        let (x, y) = (self.size.0 * p.0, self.size.1 * p.1);
        (
            self.mid.0 + cos * x - sin * y,
            self.mid.1 + sin * x + cos * y,
        )
    }
    /// Curves that look the same, none of them longer than a quarter: the two
    /// control points of each and its end. The last one ends where it is told.
    pub fn curves(&self, to: P) -> Vec<[P; 3]> {
        let quarter = std::f64::consts::FRAC_PI_2 + 1e-3;
        let many = (self.angle.abs() / quarter).ceil().clamp(1.0, 4.0) as usize;
        let step = self.angle / many as f64;
        let far = 4.0 / 3.0 * (step / 4.0).tan();
        let mut out = Vec::with_capacity(many);
        for i in 0..many {
            let (a, b) = (step * i as f64, step * (i + 1) as f64);
            let (s, c) = (self.start + a).sin_cos();
            let (t, d) = (self.start + b).sin_cos();
            let end = if i + 1 == many {
                to
            } else {
                self.placed((d, t))
            };
            out.push([
                self.placed((c - far * s, s + far * c)),
                self.placed((d + far * t, t - far * d)),
                end,
            ]);
        }
        out
    }
}

/// An outline as straight lines, curves cut into short ones. Each part starts
/// anew somewhere.
#[derive(Clone, Default, Debug, PartialEq)]
pub struct Outline(pub Vec<Vec<P>>);

fn apart(a: P, b: P) -> f64 {
    (a.0 - b.0).hypot(a.1 - b.1)
}
/// How far a point is from the nearest one of a line between two.
fn from_line(p: P, a: P, b: P) -> f64 {
    let long = apart(a, b).powi(2);
    let along = ((p.0 - a.0) * (b.0 - a.0) + (p.1 - a.1) * (b.1 - a.1)) / long.max(1e-12);
    let t = along.clamp(0.0, 1.0);
    apart(p, (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t))
}
impl Outline {
    fn go(&mut self, to: P) {
        self.0.push(vec![to]);
    }
    pub fn line(&mut self, to: P) {
        if let Some(part) = self.0.last_mut() {
            part.push(to);
        }
    }
    pub fn curve(&mut self, a: P, b: P, c: P, d: P) {
        let long = apart(a, b) + apart(b, c) + apart(c, d);
        let steps = (long.sqrt() * 2.0).clamp(4.0, 64.0) as usize;
        for i in 1..=steps {
            let t = i as f64 / steps as f64;
            let u = 1.0 - t;
            let k = [u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t];
            let at = |f: fn(P) -> f64| k[0] * f(a) + k[1] * f(b) + k[2] * f(c) + k[3] * f(d);
            self.line((at(|p| p.0), at(|p| p.1)));
        }
    }
    fn arc(&mut self, from: P, size: P, turn: f64, large: bool, sweep: bool, to: P) {
        let Some(r) = round(from, size, turn, (large, sweep), to) else {
            return self.line(to);
        };
        // So short that the lines are as long as the arc, but for a thousandth.
        let steps = (r.angle.abs() * 12.0).ceil().max(4.0) as usize;
        for i in 1..steps {
            self.line(r.at(r.start + r.angle * i as f64 / steps as f64));
        }
        self.line(to);
    }
    fn lines(&self) -> impl Iterator<Item = (P, P)> + '_ {
        self.0
            .iter()
            .flat_map(|p| p.windows(2).map(|w| (w[0], w[1])))
    }
    pub fn length(&self) -> f64 {
        self.lines().map(|(a, b)| apart(a, b)).sum()
    }
    /// The point that lies so far along.
    pub fn point(&self, at: f64) -> P {
        let mut left = at.max(0.0);
        let first = self.0.first().and_then(|p| p.first()).copied();
        let mut last = first.unwrap_or_default();
        for (a, b) in self.lines() {
            let long = apart(a, b);
            if left <= long && long > 0.0 {
                let t = left / long;
                return (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
            }
            left -= long;
            last = b;
        }
        last
    }
    /// The same, with the way the outline goes there, in degrees.
    pub fn along(&self, at: f64) -> (P, f64) {
        let mut left = at.max(0.0);
        let mut last = None;
        for (a, b) in self.lines() {
            let long = apart(a, b);
            if long <= 0.0 {
                continue;
            }
            let way = (b.1 - a.1).atan2(b.0 - a.0).to_degrees();
            if left <= long {
                let t = left / long;
                return ((a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t), way);
            }
            left -= long;
            last = Some((b, way));
        }
        last.unwrap_or_else(|| (self.point(0.0), 0.0))
    }
    /// Whether a point is inside or on the edge. With `odd`, what the outline
    /// goes round twice is outside again.
    pub fn takes(&self, x: f64, y: f64, odd: bool) -> bool {
        let round = self.rounds(x, y);
        let inside = if odd { round % 2 != 0 } else { round != 0 };
        // Curves are lines here, which leave out a little of what is within.
        inside || self.edge(x, y) <= 1e-3
    }
    fn edge(&self, x: f64, y: f64) -> f64 {
        let closing = self
            .0
            .iter()
            .filter_map(|p| Some((*p.last()?, *p.first()?)));
        let near = |(a, b): (P, P)| from_line((x, y), a, b);
        let own = self.lines().map(near).fold(f64::INFINITY, f64::min);
        closing.map(near).fold(own, f64::min)
    }
    /// Whether a point is inside, counting how often the outline goes round it.
    pub fn holds(&self, x: f64, y: f64) -> bool {
        self.rounds(x, y) != 0
    }
    fn rounds(&self, x: f64, y: f64) -> i32 {
        let mut round = 0;
        for part in &self.0 {
            for (i, &a) in part.iter().enumerate() {
                let b = part[(i + 1) % part.len()];
                let side = (b.0 - a.0) * (y - a.1) - (x - a.0) * (b.1 - a.1);
                if a.1 <= y && b.1 > y && side > 0.0 {
                    round += 1;
                } else if a.1 > y && b.1 <= y && side < 0.0 {
                    round -= 1;
                }
            }
        }
        round
    }
    pub fn distance(&self, x: f64, y: f64) -> f64 {
        let near = |(a, b): (P, P)| from_line((x, y), a, b);
        self.lines().map(near).fold(f64::INFINITY, f64::min)
    }
    /// The same outline moved by a matrix.
    pub fn placed(&self, m: &M) -> Outline {
        let at = |p: &P| {
            let [x, y, ..] = moved(m, [p.0, p.1, 0.0, 1.0]);
            (x, y)
        };
        Outline(self.0.iter().map(|p| p.iter().map(at).collect()).collect())
    }
    /// The box around all points, moved by a matrix.
    pub fn around(&self, m: &M, into: &mut Option<[f64; 4]>) {
        for (i, part) in self.0.iter().enumerate() {
            // A move right after a move is as if the first had not been.
            if part.len() == 1 && i + 1 < self.0.len() {
                continue;
            }
            for p in part {
                let [x, y, ..] = moved(m, [p.0, p.1, 0.0, 1.0]);
                grow(into, x, y);
            }
        }
    }

    /// Reads the `d` of a path, as far as it is right.
    pub fn of_path(d: &str) -> Outline {
        let mut out = Outline::default();
        let (mut at, mut start): (P, P) = Default::default();
        // The last control point, for the curves that go on from it.
        let mut hinge: Option<(P, bool)> = None;
        // Whether the part before was closed. What follows without a move then
        // starts a part of its own.
        let mut closed = false;
        for (what, n) in steps(d).0 {
            let kind = what.to_ascii_uppercase();
            let from = if what.is_ascii_lowercase() {
                at
            } else {
                (0.0, 0.0)
            };
            if std::mem::take(&mut closed) && !matches!(kind, 'M' | 'Z') {
                out.go(start);
            }
            let p = |i: usize| (from.0 + n[i], from.1 + n[i + 1]);
            // The mirror image of the last control point.
            let mirrored = |cubic: bool| match hinge {
                Some((h, c)) if c == cubic => (2.0 * at.0 - h.0, 2.0 * at.1 - h.1),
                _ => at,
            };
            let third = |a: P, b: P| (a.0 + (b.0 - a.0) * 2.0 / 3.0, a.1 + (b.1 - a.1) * 2.0 / 3.0);
            let mut next = None;
            let to = match kind {
                'M' => {
                    out.go(p(0));
                    start = p(0);
                    p(0)
                }
                'L' => p(0),
                'H' => (from.0 + n[0], at.1),
                'V' => (at.0, from.1 + n[0]),
                'C' | 'S' => {
                    let short = kind == 'S';
                    let a = if short { mirrored(true) } else { p(0) };
                    let (b, to) = if short { (p(0), p(2)) } else { (p(2), p(4)) };
                    out.curve(at, a, b, to);
                    next = Some((b, true));
                    to
                }
                'Q' | 'T' => {
                    let short = kind == 'T';
                    let a = if short { mirrored(false) } else { p(0) };
                    let to = if short { p(0) } else { p(2) };
                    out.curve(at, third(at, a), third(to, a), to);
                    next = Some((a, false));
                    to
                }
                'A' => {
                    let to = p(5);
                    out.arc(at, (n[0], n[1]), n[2], n[3] != 0.0, n[4] != 0.0, to);
                    to
                }
                _ => {
                    out.line(start);
                    closed = true;
                    start
                }
            };
            if matches!(kind, 'L' | 'H' | 'V') {
                out.line(to);
            }
            (at, hinge) = (to, next);
        }
        out
    }
}
/// How many numbers follow the letter of a step.
pub fn many(step: char) -> Option<usize> {
    Some(match step.to_ascii_uppercase() {
        'M' | 'L' | 'T' => 2,
        'H' | 'V' => 1,
        'C' => 6,
        'S' | 'Q' => 4,
        'A' => 7,
        'Z' => 0,
        _ => return None,
    })
}
/// A step of a path: its letter and the numbers after that.
pub type Step = (char, [f64; 7]);
/// The same steps with all points told from where the path begins to count.
pub fn absolute(all: &[Step]) -> Vec<Step> {
    let (mut at, mut start): (P, P) = Default::default();
    let one = |&(letter, mut n): &Step| {
        let kind = letter.to_ascii_uppercase();
        let from = match letter.is_ascii_lowercase() {
            true => at,
            false => (0.0, 0.0),
        };
        match kind {
            'H' => n[0] += from.0,
            'V' => n[0] += from.1,
            'A' => (n[5], n[6]) = (n[5] + from.0, n[6] + from.1),
            _ => {
                for p in n.chunks_exact_mut(2).take(many(kind).unwrap_or(0) / 2) {
                    (p[0], p[1]) = (p[0] + from.0, p[1] + from.1);
                }
            }
        }
        at = match kind {
            'H' => (n[0], at.1),
            'V' => (at.0, n[0]),
            'Z' => start,
            _ => {
                let end = many(kind).unwrap_or(2).max(2);
                (n[end - 2], n[end - 1])
            }
        };
        if kind == 'M' {
            start = at;
        }
        (kind, n)
    };
    all.iter().map(one).collect()
}
/// The steps of a path, each with its letter, as far as they are right, and
/// whether all of it is.
pub fn steps(d: &str) -> (Vec<(char, [f64; 7])>, bool) {
    let mut out: Vec<(char, [f64; 7])> = Vec::new();
    let mut what = None;
    let trim = |s: &str| {
        s.trim_start_matches(|c: char| c.is_ascii_whitespace())
            .len()
    };
    let mut rest = &d[d.len() - trim(d)..];
    loop {
        let Some(c) = rest.chars().next() else {
            return (out, true);
        };
        let mut is_first = true;
        if c.is_ascii_alphabetic() {
            what = Some(c);
            rest = &rest[1..];
        } else {
            is_first = false;
            if what.is_some_and(|w| matches!(w, 'z' | 'Z')) {
                return (out, false);
            }
        }
        let Some((step, many)) = what.and_then(|w| Some((w, many(w)?))) else {
            return (out, false);
        };
        if out.is_empty() && !matches!(step, 'M' | 'm') {
            return (out, false);
        }
        let mut n = [0.0; 7];
        for (i, n) in n.iter_mut().enumerate().take(many) {
            rest = &rest[rest.len() - trim(rest)..];
            // One comma may stand between two numbers, and none before the
            // first that follows a letter.
            if let Some(more) = rest.strip_prefix(',') {
                if i == 0 && is_first {
                    return (out, false);
                }
                rest = &more[more.len() - trim(more)..];
            }
            // The two flags of an arc need nothing between them.
            let found = if many == 7 && (i == 3 || i == 4) {
                match rest.as_bytes().first() {
                    Some(&c @ (b'0' | b'1')) => Some((f64::from(c - b'0'), &rest[1..])),
                    _ => None,
                }
            } else {
                number(rest).filter(|_| !rest.starts_with(','))
            };
            let Some((x, more)) = found.filter(|f| f.0.is_finite()) else {
                return (out, false);
            };
            (*n, rest) = (x, more);
        }
        out.push((step, n));
        // More points after the first are lines.
        what = match step {
            'M' => Some('L'),
            'm' => Some('l'),
            s => Some(s),
        };
        rest = &rest[rest.len() - trim(rest)..];
        if rest == "," {
            return (out, false);
        }
    }
}
pub fn joined(all: &[(char, [f64; 7])]) -> String {
    let mut out = String::new();
    for (step, n) in all {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push(if *step == 'z' { 'Z' } else { *step });
        for n in n.iter().take(many(*step).unwrap_or(0)) {
            out.push(' ');
            out += &crate::css::value::number(*n);
        }
    }
    out
}
/// The `d` of a path with each step on its own and one space between all. `None`
/// when any of it is wrong, or there is nothing.
pub fn written_out(d: &str) -> Option<String> {
    let (all, whole) = steps(d);
    (whole && !all.is_empty()).then(|| joined(&all))
}
/// The same up to where it goes wrong.
pub fn as_far(d: &str) -> String {
    joined(&steps(d).0)
}
fn grow(into: &mut Option<[f64; 4]>, x: f64, y: f64) {
    let r = into.get_or_insert([x, y, x, y]);
    *r = [r[0].min(x), r[1].min(y), r[2].max(x), r[3].max(y)];
}

/// How many dots one of a unit is at an element. `whole` is what percent are
/// of.
pub fn dots(vm: &mut Vm, n: Option<NodeId>, unit: &str, whole: f64) -> Option<f64> {
    Some(match unit {
        "" | "px" => 1.0,
        "%" => whole / 100.0,
        "in" => 96.0,
        "cm" => 96.0 / 2.54,
        "mm" => 96.0 / 25.4,
        "q" => 96.0 / 101.6,
        "pt" => 96.0 / 72.0,
        "pc" => 16.0,
        // The others hang on fonts and on the window.
        _ => {
            let n = n.filter(|&n| page(vm).dom.node(n).connected)?;
            cascade::base(vm, (n, 0)).env.px(unit)?
        }
    })
}
/// What percent of an attribute are of: the frame of the drawing around it.
pub fn whole_of(vm: &mut Vm, n: NodeId, attr: &str) -> f64 {
    part_of(room_for(vm, n, 0), attr)
}
fn part_of((wide, high): P, attr: &str) -> f64 {
    match attr {
        "x" | "x1" | "x2" | "cx" | "fx" | "dx" | "width" | "rx" | "refX" | "markerWidth" => wide,
        "y" | "y1" | "y2" | "cy" | "fy" | "dy" | "height" | "ry" | "refY" | "markerHeight" => high,
        _ => ((wide * wide + high * high) / 2.0).sqrt(),
    }
}
/// The room that a drawing gives to what is in it.
fn room_for(vm: &mut Vm, n: NodeId, depth: u32) -> P {
    let Some(svg) = super::outer(&page(vm).dom, n) else {
        let o = &page(vm).options;
        return (f64::from(o.width), f64::from(o.height));
    };
    match frame_of(vm, svg) {
        Some([_, _, w, h]) => (w, h),
        None => size_within(vm, svg, depth),
    }
}
/// The four numbers of a `viewBox`, when they are right.
pub fn frame_of(vm: &mut Vm, n: NodeId) -> Option<[f64; 4]> {
    let text = shown(vm, n, "viewBox")?;
    let all: [f64; 4] = whole_list(&text)?.try_into().ok()?;
    (all[2] >= 0.0 && all[3] >= 0.0).then_some(all)
}
/// The numbers in a list, or nothing if any of it is no number.
pub fn whole_list(s: &str) -> Option<Vec<f64>> {
    let mut all = Vec::new();
    let mut rest = s.trim_start_matches(|c: char| c.is_ascii_whitespace());
    while !rest.is_empty() {
        if !all.is_empty() {
            if let Some(more) = rest.strip_prefix(',') {
                rest = more.trim_start_matches(|c: char| c.is_ascii_whitespace());
            }
        }
        if rest.starts_with(',') {
            return None;
        }
        let (n, more) = number(rest)?;
        all.push(n);
        rest = more.trim_start_matches(|c: char| c.is_ascii_whitespace());
    }
    Some(all)
}
/// An attribute as it is shown.
pub fn shown(vm: &mut Vm, n: NodeId, name: &str) -> Option<String> {
    let moved = super::moves::value(vm, n, name);
    moved.or_else(|| written(&page(vm).dom, n, name))
}
/// A length in dots, however it is told.
pub fn read(vm: &mut Vm, n: NodeId, attr: &str, text: &str) -> Option<f64> {
    read_at(vm, n, attr, text, 0)
}
fn read_at(vm: &mut Vm, n: NodeId, attr: &str, text: &str, depth: u32) -> Option<f64> {
    let text = text.trim();
    if text.contains('(') {
        if !page(vm).dom.node(n).connected {
            return None;
        }
        let whole = part_of(room_for(vm, n, depth), attr);
        let env = cascade::base(vm, (n, 0)).env;
        return crate::css::compute::share(text, &env, whole);
    }
    let (value, unit) = number(text)?;
    let whole = match unit {
        "%" => part_of(room_for(vm, n, depth), attr),
        _ => 0.0,
    };
    let each = match unit {
        "" | "px" | "%" => dots(vm, None, unit, whole)?,
        _ => dots(vm, Some(n), &unit.to_ascii_lowercase(), whole)?,
    };
    Some(value * each).filter(|v| v.is_finite())
}
/// The styles that say where a shape is. Without a rule about them they are
/// what the attribute of the name says.
const STYLED: [&str; 9] = ["cx", "cy", "height", "r", "rx", "ry", "width", "x", "y"];
/// What a style says of a property that is written as an attribute as well, if
/// any rule speaks of it.
pub fn styled(vm: &mut Vm, n: NodeId, name: &str) -> Option<Rc<str>> {
    if !page(vm).dom.node(n).connected {
        return None;
    }
    if let Some(t) = super::moves::value(vm, n, name) {
        return Some(t.into());
    }
    let p = crate::css::props::id(name);
    let says = cascade::names(vm, (n, 0)).has(p);
    says.then(|| cascade::value(vm, (n, 0), p))
}
/// A length of an element in dots. `None` for one that is not told or cannot
/// be.
pub fn length(vm: &mut Vm, n: NodeId, attr: &str) -> Option<f64> {
    length_at(vm, n, attr, 0)
}
fn length_at(vm: &mut Vm, n: NodeId, attr: &str, depth: u32) -> Option<f64> {
    if STYLED.contains(&attr) {
        if let Some(t) = styled(vm, n, attr) {
            return read_at(vm, n, attr, &t, depth);
        }
    }
    let text = shown(vm, n, attr)?;
    let v = read_at(vm, n, attr, &text, depth)?;
    (v >= 0.0 || !is_size(attr)).then_some(v)
}
/// How long the side of a shape with sides is that a style leaves open or says
/// as a share. `None` for any other element and for one that is not shown.
pub fn used_side(vm: &mut Vm, n: NodeId, name: &str, said: &str) -> Option<f64> {
    let e = page(vm).dom.element(n).filter(|e| e.name.ns == ns!(svg))?;
    let is_image = match &*e.name.local {
        "image" => true,
        "rect" => false,
        // Definitions have no box in which to resolve percentages or auto.
        "foreignObject" => {
            crate::boxes::foreign::drawing_of(&page(vm).dom, n)?;
            false
        }
        _ => return None,
    };
    if !cascade::is_shown(vm, n) {
        return None;
    }
    if said != "auto" {
        return read(vm, n, name, said).map(|v| v.max(0.0));
    }
    if !is_image {
        return Some(0.0);
    }
    let [_, _, w, h] = super::picture_at(vm, n);
    Some(if name == "width" { w } else { h })
}
/// Whether an attribute says how large something is, which cannot be below
/// nothing.
pub fn is_size(attr: &str) -> bool {
    matches!(
        attr,
        "r" | "rx" | "ry" | "width" | "height" | "markerWidth" | "markerHeight" | "textLength"
    )
}
/// The width and height within a drawing. Without a layout, and without a word
/// on it, it is as wide as the page and in proportion to its frame.
pub fn size_of(vm: &mut Vm, svg: NodeId) -> P {
    size_within(vm, svg, 0)
}
/// Drawings stand in drawings, and those within ask those around them. Nobody
/// goes deeper than this.
const DEEP: u32 = 32;
fn size_within(vm: &mut Vm, svg: NodeId, depth: u32) -> P {
    if let Some(b) = crate::layout::element(page(vm), svg) {
        let room = [b.content, b.border].into_iter().find(|r| r.area() > 0.0);
        if let Some(r) = room {
            // The box is as large as `zoom` makes it, but nothing in it is.
            let zoom = super::zoom_of(vm, svg);
            return (r.width / zoom, r.height / zoom);
        }
    }
    if depth > DEEP {
        return (300.0, 150.0);
    }
    if super::outer(&page(vm).dom, svg).is_some() {
        let mut side = |name: &str| {
            let own = length_at(vm, svg, name, depth + 1);
            own.unwrap_or_else(|| part_of(room_for(vm, svg, depth + 1), name))
        };
        return (side("width"), side("height"));
    }
    let mut fixed = |name: &str| {
        let text = shown(vm, svg, name)?;
        let (n, unit) = number(&text)?;
        Some(n * dots(vm, None, unit.trim(), 0.0).filter(|&d| d > 0.0)?)
    };
    let (wide, high) = (fixed("width"), fixed("height"));
    let shape = match frame_of(vm, svg) {
        Some([_, _, w, h]) if w > 0.0 && h > 0.0 => Some(h / w),
        _ => None,
    };
    let page_wide = f64::from(page(vm).options.width);
    match (wide, high, shape) {
        (Some(w), Some(h), _) => (w, h),
        (Some(w), None, Some(s)) => (w, w * s),
        (None, Some(h), Some(s)) => (h / s, h),
        (None, None, Some(s)) => (page_wide, page_wide * s),
        (w, h, None) => (w.unwrap_or(300.0), h.unwrap_or(150.0)),
    }
}

/// The two radii of a rectangle's corners or of an ellipse. One that is not
/// told is like the other.
fn radii(vm: &mut Vm, n: NodeId) -> P {
    let (x, y) = (length(vm, n, "rx"), length(vm, n, "ry"));
    (x.or(y).unwrap_or(0.0), y.or(x).unwrap_or(0.0))
}
/// The `d` of a path as it counts, which a style may say as well.
pub fn path_of(vm: &mut Vm, n: NodeId) -> String {
    match styled(vm, n, "d") {
        Some(t) => {
            let inner = t.split_once('"').and_then(|t| t.1.rsplit_once('"'));
            inner.map_or(String::new(), |t| t.0.to_string())
        }
        None => shown(vm, n, "d").unwrap_or_default(),
    }
}
/// The outline of a basic shape or a path.
pub fn outline(vm: &mut Vm, n: NodeId) -> Outline {
    let mut out = Outline::default();
    let Some(tag) = page(vm).dom.local(n).map(ToString::to_string) else {
        return out;
    };
    let mut at = |name: &str| length(vm, n, name).unwrap_or(0.0);
    match &*tag {
        "line" => out.0.push(vec![(at("x1"), at("y1")), (at("x2"), at("y2"))]),
        "rect" => {
            let (x, y, w, h) = (at("x"), at("y"), at("width"), at("height"));
            let (r, b) = (x + w, y + h);
            let (rx, ry) = radii(vm, n);
            let (rx, ry) = (rx.min(w / 2.0), ry.min(h / 2.0));
            if !(w > 0.0 && h > 0.0) {
                return out;
            }
            if rx > 0.0 && ry > 0.0 {
                out.go((x + rx, y));
                out.line((r - rx, y));
                out.arc((r - rx, y), (rx, ry), 0.0, false, true, (r, y + ry));
                out.line((r, b - ry));
                out.arc((r, b - ry), (rx, ry), 0.0, false, true, (r - rx, b));
                out.line((x + rx, b));
                out.arc((x + rx, b), (rx, ry), 0.0, false, true, (x, b - ry));
                out.line((x, y + ry));
                out.arc((x, y + ry), (rx, ry), 0.0, false, true, (x + rx, y));
            } else {
                out.0.push(vec![(x, y), (r, y), (r, b), (x, b), (x, y)]);
            }
        }
        "circle" | "ellipse" => {
            let (cx, cy) = (at("cx"), at("cy"));
            let (rx, ry) = match &*tag {
                "circle" => (at("r"), at("r")),
                _ => radii(vm, n),
            };
            if rx > 0.0 && ry > 0.0 {
                let (right, left) = ((cx + rx, cy), (cx - rx, cy));
                let (top, low) = ((cx, cy - ry), (cx, cy + ry));
                out.go(right);
                for (a, b) in [(right, low), (low, left), (left, top), (top, right)] {
                    out.arc(a, (rx, ry), 0.0, false, true, b);
                }
            }
        }
        "polyline" | "polygon" => {
            let text = shown(vm, n, "points").unwrap_or_default();
            let mut all: Vec<P> = as_points(&text);
            if tag == "polygon" {
                all.extend(all.first().copied());
            }
            out.0.push(all);
        }
        "path" => out = Outline::of_path(&path_of(vm, n)),
        _ => {}
    }
    out
}
/// The points of a list, or none if any of it is wrong.
pub fn points(s: &str) -> Vec<P> {
    // Half of a point at the end is let go, with the comma after it.
    let whole = whole_list(s).or_else(|| {
        let all = whole_list(s.trim_ascii_end().strip_suffix(',')?)?;
        (all.len() % 2 == 1).then_some(all)
    });
    let all = whole.unwrap_or_default();
    all.chunks_exact(2).map(|p| (p[0], p[1])).collect()
}
/// The points of a list, as far as it is right.
pub fn as_points(s: &str) -> Vec<P> {
    if s.trim_start().starts_with(',') {
        return Vec::new();
    }
    let all = numbers(s);
    all.chunks_exact(2).map(|p| (p[0], p[1])).collect()
}
/// How an element is moved within what it is in, by a style or its attribute.
pub fn moved_by(vm: &mut Vm, n: NodeId) -> Option<M> {
    let own = own_move(vm, n);
    match super::moves::motion(vm, n) {
        Some(m) => Some(own.map_or(m, |own| crate::css::matrix::times(&m, &own))),
        None => own,
    }
}
fn own_move(vm: &mut Vm, n: NodeId) -> Option<M> {
    if let Some(t) = super::moves::value(vm, n, "transform") {
        return Some(transform(&t));
    }
    let connected = page(vm).dom.node(n).connected;
    let of_style = connected && {
        let names = cascade::names(vm, (n, 0));
        [
            "transform",
            "rotate",
            "scale",
            "translate",
            "transform-origin",
        ]
        .iter()
        .any(|p| names.has(crate::css::props::id(p)))
    };
    if of_style {
        return crate::scene::drawing::moved_by(vm, n).map(|m| plane(m.map(f64::from)));
    }
    let tag = page(vm).dom.local(n).map(ToString::to_string);
    let name = match tag.as_deref() {
        Some("pattern") => "patternTransform",
        Some("linearGradient" | "radialGradient") => "gradientTransform",
        _ => "transform",
    };
    let text = shown(vm, n, name)?;
    Some(transform(&text))
}
/// Whether an element is only there for others to name it, with all that is in
/// it.
pub fn is_never_drawn(tag: &str) -> bool {
    matches!(
        tag,
        "defs"
            | "clipPath"
            | "mask"
            | "marker"
            | "pattern"
            | "linearGradient"
            | "radialGradient"
            | "filter"
            | "symbol"
            | "title"
            | "desc"
            | "metadata"
            | "script"
            | "style"
            | "stop"
            | "view"
            | "animate"
            | "set"
            | "animateMotion"
            | "animateTransform"
            | "mpath"
            | "cursor"
    )
}
/// Whether an element is drawn itself, and not only holds what is.
pub fn is_shape(dom: &Dom, n: NodeId) -> bool {
    const ALL: [&str; 10] = [
        "circle", "ellipse", "image", "line", "path", "polygon", "polyline", "rect", "text", "use",
    ];
    let e = dom.element(n).filter(|e| e.name.ns == ns!(svg));
    e.is_some_and(|e| ALL.contains(&&*e.name.local))
}
/// How large the view is that a part of a drawing is in.
pub fn view_around(vm: &mut Vm, n: NodeId) -> [f64; 2] {
    room_for(vm, n, 0).into()
}
/// The box that shares in the transform of an element are of, and that the
/// place it turns about is in.
pub fn moving_box(vm: &mut Vm, n: NodeId) -> Option<Rect> {
    page(vm).dom.element(n).filter(|e| e.name.ns == ns!(svg))?;
    let which = cascade::named(vm, (n, 0), "transform-box");
    if &*which == "view-box" {
        let (width, height) = room_for(vm, n, 0);
        return Some(Rect::new(0.0, 0.0, width, height));
    }
    let r = bounds(vm, n)?;
    let with_line = matches!(&*which, "stroke-box" | "border-box");
    if !with_line || &*cascade::named(vm, (n, 0), "stroke") == "none" {
        return Some(r);
    }
    let by = super::hit::line_width(vm, n) / 2.0;
    Some(Rect::new(
        r.x - by,
        r.y - by,
        r.width + 2.0 * by,
        r.height + 2.0 * by,
    ))
}
/// How large that box is.
pub fn moving_room(vm: &mut Vm, n: NodeId) -> Option<[f64; 2]> {
    moving_box(vm, n).map(|r| [r.width, r.height])
}
/// Whether an element of a drawing is one of those, or in one.
pub fn is_apart(dom: &Dom, n: NodeId) -> bool {
    let mut at = Some(n);
    while let Some(e) = at {
        let Some(e_name) = dom.element(e).map(|e| &e.name).filter(|n| n.ns == ns!(svg)) else {
            return false;
        };
        if is_never_drawn(&e_name.local) {
            return true;
        }
        at = dom.composed_parent(e);
    }
    false
}
/// The one that a `switch` shows of those in it.
pub fn chosen(vm: &mut Vm, switch: NodeId) -> Option<NodeId> {
    let dom = &page(vm).dom;
    let all = dom.children(switch).filter(|&k| dom.is_element(k));
    let all: Vec<NodeId> = all.collect();
    all.into_iter().find(|&k| super::suits(vm, k))
}
/// Whether an element of a drawing is drawn, as far as styles and what it
/// stands in can tell.
pub fn is_drawn(vm: &mut Vm, n: NodeId) -> bool {
    has_place(vm, n) && cascade::is_shown(vm, n)
}
/// Whether scripts may measure it: what a box leaves out for a while is as large
/// as it will be.
pub fn is_measured(vm: &mut Vm, n: NodeId) -> bool {
    has_place(vm, n) && (cascade::is_shown(vm, n) || cascade::would_show(vm, n))
}
/// Whether what it stands in is drawn by itself.
fn has_place(vm: &mut Vm, n: NodeId) -> bool {
    let mut at = Some(n);
    while let Some(e) = at {
        let dom = &page(vm).dom;
        let Some(name) = dom.element(e).map(|e| &e.name).filter(|n| n.ns == ns!(svg)) else {
            break;
        };
        // One that is used stands for its symbol somewhere else.
        if is_never_drawn(&name.local) {
            return false;
        }
        let up = dom.composed_parent(e);
        let is_choice = up.is_some_and(|u| is(dom, u, "switch"));
        if !super::suits(vm, e) || is_choice && up.and_then(|u| chosen(vm, u)) != Some(e) {
            return false;
        }
        at = up;
    }
    true
}
/// The box around an element and what is in it, in its own coordinates.
pub fn bounds(vm: &mut Vm, top: NodeId) -> Option<Rect> {
    around_all(vm, top, Lines::Left)
}
/// The same with the lines around the shapes, and all of their corners.
pub fn lined(vm: &mut Vm, top: NodeId) -> Option<Rect> {
    around_all(vm, top, Lines::Half)
}
/// The same with room for the lines around the shapes, which may be more than
/// they take.
pub fn reach(vm: &mut Vm, top: NodeId) -> Option<Rect> {
    around_all(vm, top, Lines::Room)
}
/// What of the lines around shapes counts.
#[derive(Clone, Copy, PartialEq)]
enum Lines {
    Left,
    /// As far as they go out.
    Half,
    /// As far as any corner may go out.
    Room,
}
fn around_all(vm: &mut Vm, top: NodeId, lines: Lines) -> Option<Rect> {
    let mut all = None;
    // What an element uses may use others in turn, and more than the page is
    // large if each does so twice.
    let mut left = 100_000u32;
    let mut work = vec![(top, ONE, 0u32)];
    while let Some((n, m, deep)) = work.pop() {
        left = left.saturating_sub(1);
        if left == 0 {
            break;
        }
        let dom = &page(vm).dom;
        let Some(e) = dom.element(n).filter(|e| e.name.ns == ns!(svg)) else {
            continue;
        };
        let tag = e.name.local.to_string();
        if n != top {
            if is_never_drawn(&tag) {
                continue;
            }
            let display = crate::css::props::id("display");
            if page(vm).dom.node(n).connected
                && cascade::names(vm, (n, 0)).has(display)
                && &*cascade::value(vm, (n, 0), display) == "none"
            {
                continue;
            }
        }
        match &*tag {
            "text" | "tspan" | "textPath" => {
                let all_cells = super::text::cells(vm, n);
                match lines {
                    Lines::Half => half_lined(vm, n, all_cells).around(&m, &mut all),
                    _ => all_cells.around(&m, &mut all),
                }
            }
            "image" => {
                let [x, y, w, h] = super::picture_at(vm, n);
                if w <= 0.0 || h <= 0.0 {
                    continue;
                }
                let corners = vec![(x, y), (x + w, y), (x + w, y + h), (x, y + h)];
                Outline(vec![corners]).around(&m, &mut all);
            }
            "foreignObject" => {
                let mut at = |name: &str| length(vm, n, name).unwrap_or(0.0);
                let (x, y, w, h) = (at("x"), at("y"), at("width"), at("height"));
                if w <= 0.0 || h <= 0.0 {
                    continue;
                }
                let corners = vec![(x, y), (x + w, y), (x + w, y + h), (x, y + h)];
                Outline(vec![corners]).around(&m, &mut all);
            }
            "use" => {
                let Some((what, by)) = super::used(vm, n).filter(|_| deep < DEEP) else {
                    continue;
                };
                let is_symbol = is(&page(vm).dom, what, "symbol");
                let mut m = times(&m, &by);
                if !is_symbol {
                    if let Some(own) = moved_by(vm, what) {
                        m = times(&m, &own);
                    }
                    work.push((what, m, deep + 1));
                    continue;
                }
                let kids: Vec<NodeId> = page(vm).dom.children(what).collect();
                for c in kids {
                    let own = moved_by(vm, c);
                    work.push((c, own.map_or(m, |t| times(&m, &t)), deep + 1));
                }
            }
            "svg" | "g" | "a" | "switch" => {
                let kids: Vec<NodeId> = page(vm).dom.children(n).collect();
                for c in kids {
                    if !page(vm).dom.is_element(c) {
                        continue;
                    }
                    let own = moved_by(vm, c);
                    let mut m = own.map_or(m, |t| times(&m, &t));
                    if is(&page(vm).dom, c, "svg") {
                        m = times(&m, &super::fit(vm, c));
                    }
                    work.push((c, m, deep));
                }
            }
            _ if lines == Lines::Half => {
                let o = outline(vm, n);
                o.around(&m, &mut all);
                if let Some(line) = super::hit::edges_of_line(vm, n, &o) {
                    line.around(&m, &mut all);
                }
            }
            _ if lines == Lines::Room => {
                if let Some(o) = super::hit::with_line(vm, n, &m) {
                    o.around(&m, &mut all);
                }
            }
            _ => outline(vm, n).around(&m, &mut all),
        }
    }
    all.map(|[l, t, r, b]| Rect::new(l, t, r - l, b - t))
}

/// The box around the letters of an element, with half of their line.
fn half_lined(vm: &mut Vm, n: NodeId, o: Outline) -> Outline {
    let mut around = None;
    o.around(&ONE, &mut around);
    let Some([l, t, r, b]) = around else {
        return o;
    };
    let by = match &*cascade::named(vm, (n, 0), "stroke") {
        "none" => 0.0,
        _ => super::hit::line_width(vm, n) / 2.0,
    };
    if by == 0.0 {
        return o;
    }
    let (l, t, r, b) = (l - by, t - by, r + by, b + by);
    Outline(vec![vec![(l, t), (r, t), (r, b), (l, b)]])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_is_as_long_as_its_lines() {
        assert_eq!(Outline::of_path("M0 0h3v4z").length(), 12.0);
        assert_eq!(Outline::of_path("m1,1 2,0 0-2").length(), 4.0);
        let half = Outline::of_path("M0 0A5 5 0 0110 0").length();
        assert!((half - 5.0 * std::f64::consts::PI).abs() < 0.05, "{half}");
        let straight = Outline::of_path("M0 0C1 0 2 0 3 0S5 0 6 0").length();
        assert!((straight - 6.0).abs() < 1e-9);
    }

    #[test]
    fn a_path_ends_where_it_goes_wrong() {
        assert_eq!(Outline::of_path("M0 0L5 0 L 3 X").length(), 5.0);
        assert!(Outline::of_path("L5 5").0.is_empty());
    }

    #[test]
    fn a_hair_thin_arc_is_a_line_and_no_shape_without_end() {
        let long = Outline::of_path("M0 0A1e-20 1e-20 0 0 1 10 0").length();
        assert!(long.is_finite() && (10.0..16.0).contains(&long), "{long}");
        let long = Outline::of_path("M0 0A1e30 1e-30 0 0 1 10 10").length();
        assert!((long - 200f64.sqrt()).abs() < 1e-9, "{long}");
    }

    #[test]
    fn a_turn_may_name_the_point_it_is_about() {
        let m = transform("rotate(90 10 10)");
        let [x, y, ..] = moved(&m, [10.0, 0.0, 0.0, 1.0]);
        assert!((x - 20.0).abs() < 1e-9 && (y - 10.0).abs() < 1e-9);
    }
}
