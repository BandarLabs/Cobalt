//! Outlines: how long a path is, what it holds, and the box around it.

use super::{is, numbers, written};
use crate::css::cascade;
use crate::css::matrix::{times, M, ONE};
use crate::matrix::{moved, plane};
use crate::page::page;
use crate::rect::Rect;
use kobo_dom::{ns, NodeId};
use kobo_js::Vm;

type P = (f64, f64);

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
        let more = digits(end + 1);
        some |= more > end + 1;
        end = more;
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
}
/// The functions of a `transform` attribute, or none if any of it is wrong.
pub fn functions(s: &str) -> Vec<Function> {
    let mut out = Vec::new();
    let mut rest = s;
    loop {
        rest = rest.trim_start_matches(|c: char| c.is_ascii_whitespace() || c == ',');
        if rest.is_empty() {
            return out;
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
        rest = more;
    }
}

/// An outline as straight lines, curves cut into short ones. Each part starts
/// anew somewhere.
#[derive(Clone, Default, Debug, PartialEq)]
pub struct Outline(pub Vec<Vec<P>>);

fn apart(a: P, b: P) -> f64 {
    (a.0 - b.0).hypot(a.1 - b.1)
}
impl Outline {
    fn go(&mut self, to: P) {
        self.0.push(vec![to]);
    }
    fn line(&mut self, to: P) {
        if let Some(part) = self.0.last_mut() {
            part.push(to);
        }
    }
    fn curve(&mut self, a: P, b: P, c: P, d: P) {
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
        let (mut rx, mut ry) = (size.0.abs(), size.1.abs());
        if rx == 0.0 || ry == 0.0 || from == to {
            return self.line(to);
        }
        // The standard's way from two ends to a middle and two angles.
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
        let whole = std::f64::consts::TAU;
        if sweep && angle < 0.0 {
            angle += whole;
        } else if !sweep && angle > 0.0 {
            angle -= whole;
        }
        // So short that the lines are as long as the arc, but for a thousandth.
        let steps = (angle.abs() * 12.0).ceil().max(4.0) as usize;
        for i in 1..steps {
            let (s, c) = (start + angle * i as f64 / steps as f64).sin_cos();
            let (x, y) = (rx * c, ry * s);
            self.line((mid.0 + cos * x - sin * y, mid.1 + sin * x + cos * y));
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
    /// Whether a point is inside, counting how often the outline goes round it.
    pub fn holds(&self, x: f64, y: f64) -> bool {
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
        round != 0
    }
    pub fn distance(&self, x: f64, y: f64) -> f64 {
        let near = |(a, b): (P, P)| {
            let long = apart(a, b).powi(2);
            let along = ((x - a.0) * (b.0 - a.0) + (y - a.1) * (b.1 - a.1)) / long.max(1e-12);
            let t = along.clamp(0.0, 1.0);
            apart((x, y), (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t))
        };
        self.lines().map(near).fold(f64::INFINITY, f64::min)
    }
    /// The box around all points, moved by a matrix.
    fn around(&self, m: &M, into: &mut Option<[f64; 4]>) {
        for p in self.0.iter().flatten() {
            let [x, y, ..] = moved(m, [p.0, p.1, 0.0, 1.0]);
            grow(into, x, y);
        }
    }

    /// Reads the `d` of a path, as far as it is right.
    pub fn of_path(d: &str) -> Outline {
        let mut out = Outline::default();
        let mut rest = d;
        let (mut at, mut start): (P, P) = Default::default();
        // The last control point, for the curves that go on from it.
        let mut hinge: Option<(P, bool)> = None;
        let mut what = 'M';
        loop {
            rest = rest.trim_start_matches(|c: char| c.is_ascii_whitespace() || c == ',');
            let Some(c) = rest.chars().next() else { break };
            if c.is_ascii_alphabetic() {
                what = c;
                rest = &rest[1..];
            }
            let kind = what.to_ascii_uppercase();
            let from = if what.is_ascii_lowercase() {
                at
            } else {
                (0.0, 0.0)
            };
            let many = match kind {
                'M' | 'L' | 'T' => 2,
                'H' | 'V' => 1,
                'C' => 6,
                'S' | 'Q' => 4,
                'A' => 7,
                'Z' => 0,
                _ => break,
            };
            let mut n = [0.0; 7];
            let mut whole = true;
            for (i, n) in n.iter_mut().enumerate().take(many) {
                // The two flags of an arc need nothing between them.
                if kind == 'A' && (i == 3 || i == 4) {
                    let s = rest.trim_start_matches(|c: char| c.is_ascii_whitespace() || c == ',');
                    let flag = s.as_bytes().first();
                    whole &= matches!(flag, Some(b'0' | b'1'));
                    if whole {
                        *n = f64::from(flag == Some(&b'1'));
                        rest = &s[1..];
                    }
                    continue;
                }
                match number(rest) {
                    Some((x, more)) => (*n, rest) = (x, more),
                    None => whole = false,
                }
            }
            if !whole || (out.0.is_empty() && kind != 'M') {
                break;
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
                    // More points after the first are lines.
                    what = if what == 'm' { 'l' } else { 'L' };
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
                    // What follows without a move starts a part of its own.
                    let after = rest.trim_start_matches(|c: char| c.is_ascii_whitespace());
                    let goes_on = after.starts_with(|c: char| c.is_ascii_alphabetic());
                    if goes_on && !after.starts_with(['M', 'm', 'Z', 'z']) {
                        out.go(start);
                    } else if !goes_on && !after.is_empty() {
                        break;
                    }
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
/// The `d` of a path with each step on its own and one space between all. `None`
/// when any of it is wrong, or there is nothing.
pub fn written_out(d: &str) -> Option<String> {
    let mut out = String::new();
    let mut rest = d;
    let mut what = None;
    let skip = |c: char| c.is_ascii_whitespace() || c == ',';
    loop {
        rest = rest.trim_start_matches(skip);
        let Some(c) = rest.chars().next() else { break };
        if c.is_ascii_alphabetic() {
            what = Some(if c == 'z' { 'Z' } else { c });
            rest = &rest[1..];
        } else if what == Some('Z') {
            return None;
        }
        let step = what?;
        let many = match step.to_ascii_uppercase() {
            'M' | 'L' | 'T' => 2,
            'H' | 'V' => 1,
            'C' => 6,
            'S' | 'Q' => 4,
            'A' => 7,
            'Z' => 0,
            _ => return None,
        };
        if out.is_empty() && !matches!(step, 'M' | 'm') {
            return None;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push(step);
        for i in 0..many {
            rest = rest.trim_start_matches(skip);
            let n = if many == 7 && (i == 3 || i == 4) {
                let flag = rest.chars().next().filter(|c| matches!(c, '0' | '1'))?;
                rest = &rest[1..];
                f64::from(u8::from(flag == '1'))
            } else {
                let (n, more) = number(rest)?;
                rest = more;
                n
            };
            out.push(' ');
            out += &crate::css::value::number(n);
        }
        // More points after the first are lines.
        what = match step {
            'M' => Some('L'),
            'm' => Some('l'),
            s => Some(s),
        };
    }
    (!out.is_empty()).then_some(out)
}
fn grow(into: &mut Option<[f64; 4]>, x: f64, y: f64) {
    let r = into.get_or_insert([x, y, x, y]);
    *r = [r[0].min(x), r[1].min(y), r[2].max(x), r[3].max(y)];
}

/// How many dots one of a unit is. `whole` is what percent are of.
pub fn dots(unit: &str, font: f64, whole: f64) -> Option<f64> {
    Some(match unit {
        "" | "px" => 1.0,
        "%" => whole / 100.0,
        "em" | "rem" => font,
        "ex" | "ch" => font / 2.0,
        "in" => 96.0,
        "cm" => 96.0 / 2.54,
        "mm" => 96.0 / 25.4,
        "pt" => 96.0 / 72.0,
        "pc" => 16.0,
        _ => return None,
    })
}
pub fn font_of(vm: &mut Vm, n: NodeId) -> f64 {
    let size = cascade::named(vm, (n, 0), "font-size");
    number(&size).map_or(16.0, |n| n.0)
}
/// What percent of an attribute are of: the frame of the drawing around it.
pub fn whole_of(vm: &mut Vm, n: NodeId, attr: &str) -> f64 {
    let up = super::outer(&page(vm).dom, n);
    let (wide, high) = match up {
        Some(svg) => {
            let frame = written(&page(vm).dom, svg, "viewBox").map(|t| numbers(&t));
            match frame.as_deref() {
                Some(&[_, _, w, h]) => (w, h),
                _ => size_of(vm, svg),
            }
        }
        None => {
            let o = &page(vm).options;
            (f64::from(o.width), f64::from(o.height))
        }
    };
    match attr {
        "x" | "x1" | "x2" | "cx" | "fx" | "dx" | "width" | "rx" | "refX" | "markerWidth" => wide,
        "y" | "y1" | "y2" | "cy" | "fy" | "dy" | "height" | "ry" | "refY" | "markerHeight" => high,
        _ => ((wide * wide + high * high) / 2.0).sqrt(),
    }
}
/// A length attribute in dots.
fn length(vm: &mut Vm, n: NodeId, attr: &str) -> Option<f64> {
    let text = written(&page(vm).dom, n, attr)?;
    let (value, unit) = number(&text)?;
    let unit = unit.trim();
    let whole = if unit == "%" {
        whole_of(vm, n, attr)
    } else {
        0.0
    };
    let font = if unit.starts_with('e') {
        font_of(vm, n)
    } else {
        0.0
    };
    Some(value * dots(unit, font, whole)?)
}
/// The width and height of a drawing. Without a layout, and without a word on
/// it, it is as wide as the page and in proportion to its frame.
pub fn size_of(vm: &mut Vm, svg: NodeId) -> (f64, f64) {
    if let Some(b) = crate::layout::element(page(vm), svg) {
        if b.border.area() > 0.0 {
            return (b.border.width, b.border.height);
        }
    }
    let dom = &page(vm).dom;
    let fixed = |name: &str| {
        let text = written(dom, svg, name)?;
        let (n, unit) = number(&text)?;
        Some(n * dots(unit.trim(), 16.0, 0.0).filter(|&d| d > 0.0)?)
    };
    let (wide, high) = (fixed("width"), fixed("height"));
    let frame = written(dom, svg, "viewBox").map(|t| numbers(&t));
    let shape = match frame.as_deref() {
        Some(&[_, _, w, h]) if w > 0.0 && h > 0.0 => Some(h / w),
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
            // One without a height is not drawn, but has its width all the same.
            if w >= 0.0 && h >= 0.0 {
                out.0.push(vec![(x, y), (r, y), (r, b), (x, b), (x, y)]);
            }
        }
        "circle" | "ellipse" => {
            let (cx, cy) = (at("cx"), at("cy"));
            let (rx, ry) = if tag == "circle" {
                (at("r"), at("r"))
            } else {
                (at("rx"), at("ry"))
            };
            out.go((cx + rx, cy));
            out.arc((cx + rx, cy), (rx, ry), 0.0, false, true, (cx - rx, cy));
            out.arc((cx - rx, cy), (rx, ry), 0.0, false, true, (cx + rx, cy));
        }
        "polyline" | "polygon" => {
            let text = written(&page(vm).dom, n, "points").unwrap_or_default();
            let mut all: Vec<P> = numbers(&text)
                .chunks_exact(2)
                .map(|p| (p[0], p[1]))
                .collect();
            if tag == "polygon" {
                all.extend(all.first().copied());
            }
            out.0.push(all);
        }
        "path" => {
            let d = written(&page(vm).dom, n, "d").unwrap_or_default();
            out = Outline::of_path(&d);
        }
        _ => {}
    }
    out
}
/// About how much room text takes: letters are half as wide as they are high.
pub fn text_size(vm: &mut Vm, n: NodeId) -> (f64, f64) {
    let font = font_of(vm, n);
    let text = page(vm).dom.text_of(n).to_str().to_string();
    let letters = text
        .split_whitespace()
        .map(|w| w.chars().count() + 1)
        .sum::<usize>();
    let letters = letters.saturating_sub(1);
    (letters as f64 * font * 0.5, font * 1.2)
}
/// The box around an element and what is in it, in its own coordinates.
pub fn bounds(vm: &mut Vm, top: NodeId) -> Option<Rect> {
    let mut all = None;
    let mut work = vec![(top, ONE)];
    while let Some((n, m)) = work.pop() {
        let dom = &page(vm).dom;
        let Some(e) = dom.element(n).filter(|e| e.name.ns == ns!(svg)) else {
            continue;
        };
        match &*e.name.local {
            "text" | "tspan" | "textPath" => {
                let (wide, high) = text_size(vm, n);
                let first = |vm: &mut Vm, name: &str| length(vm, n, name).unwrap_or(0.0);
                let (x, y) = (first(vm, "x"), first(vm, "y"));
                let anchor = cascade::named(vm, (n, 0), "text-anchor");
                let x = match &*anchor {
                    "middle" => x - wide / 2.0,
                    "end" => x - wide,
                    _ => x,
                };
                if wide > 0.0 {
                    let top = y - high * 0.8;
                    let corners = vec![
                        (x, top),
                        (x + wide, top),
                        (x + wide, top + high),
                        (x, top + high),
                    ];
                    Outline(vec![corners]).around(&m, &mut all);
                }
            }
            "image" | "foreignObject" | "use" => {
                let mut at = |name: &str| length(vm, n, name).unwrap_or(0.0);
                let (x, y, w, h) = (at("x"), at("y"), at("width"), at("height"));
                let corners = vec![(x, y), (x + w, y), (x + w, y + h), (x, y + h)];
                Outline(vec![corners]).around(&m, &mut all);
            }
            "svg" | "g" | "a" | "switch" => {
                let below: Vec<NodeId> = dom.children(n).collect();
                for c in below {
                    let own = written(&page(vm).dom, c, "transform");
                    let m = own.map_or(m, |t| times(&m, &transform(&t)));
                    work.push((c, m));
                }
            }
            _ if is(dom, n, "defs") => {}
            _ => outline(vm, n).around(&m, &mut all),
        }
    }
    all.map(|[l, t, r, b]| Rect::new(l, t, r - l, b - t))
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
    fn a_turn_may_name_the_point_it_is_about() {
        let m = transform("rotate(90 10 10)");
        let [x, y, ..] = moved(&m, [10.0, 0.0, 0.0, 1.0]);
        assert!((x - 20.0).abs() < 1e-9 && (y - 10.0).abs() < 1e-9);
    }
}
