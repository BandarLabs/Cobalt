//! What lies between two values, for whoever shows movement.
//!
//! Both are texts as a style sheet has them once lengths are pixels and colors
//! are numbers. They are taken apart into numbers, colors and all the rest. If
//! they are built alike, each number goes from one to the other.

use super::color::{self, Color, Rgba, Space};
use super::matrix::{self, M, ONE};
use super::props;
use super::value::number;

/// How fast something moves along its way.
#[derive(Clone, Debug, PartialEq)]
pub enum Easing {
    Even,
    /// The two points between the corners of a square.
    Curve([f64; 4]),
    /// So many steps, and whether there is one at the very start and the end.
    Steps(f64, bool, bool),
    /// Points along the way, each with how far it is by then.
    Points(Vec<[f64; 2]>),
}
impl Easing {
    pub fn read(text: &str) -> Easing {
        let text = text.trim();
        let inner = |name: &str| {
            let rest = text.strip_prefix(name)?.trim_start().strip_prefix('(')?;
            Some(rest.strip_suffix(')')?.split(',').map(str::trim).collect())
        };
        let ease = Easing::Curve([0.25, 0.1, 0.25, 1.0]);
        match text {
            "linear" => return Easing::Even,
            "ease-in" => return Easing::Curve([0.42, 0.0, 1.0, 1.0]),
            "ease-out" => return Easing::Curve([0.0, 0.0, 0.58, 1.0]),
            "ease-in-out" => return Easing::Curve([0.42, 0.0, 0.58, 1.0]),
            "step-start" => return Easing::Steps(1.0, true, false),
            "step-end" => return Easing::Steps(1.0, false, false),
            _ => {}
        }
        if let Some(all) = inner("cubic-bezier") {
            let all: Vec<&str> = all;
            let n: Vec<f64> = all.iter().filter_map(|n| n.parse().ok()).collect();
            return n.try_into().map_or(ease, Easing::Curve);
        }
        if let Some(all) = inner("steps") {
            let all: Vec<&str> = all;
            let n = all[0].parse::<f64>().unwrap_or(1.0).max(1.0);
            let (first, last) = match all.get(1).copied().unwrap_or("end") {
                "start" | "jump-start" => (true, false),
                "jump-both" => (true, true),
                // Neither end is a step of its own, so there is one less.
                "jump-none" => return Easing::Steps((n - 1.0).max(1.0), false, true),
                _ => (false, false),
            };
            return Easing::Steps(n, first, last);
        }
        if let Some(all) = inner("linear") {
            return points(&all).map_or(Easing::Even, Easing::Points);
        }
        ease
    }
    /// How far it has come after this part of the time.
    pub fn at(&self, t: f64) -> f64 {
        match self {
            Easing::Even => t,
            Easing::Curve(c) => curve(*c, t),
            Easing::Steps(n, first, last) => {
                if t < 0.0 {
                    return 0.0;
                }
                let at = (t * n + 1e-9).floor();
                match (first, last) {
                    (true, true) => (at + 1.0).min(n + 1.0) / (n + 1.0),
                    (true, false) => (at + 1.0).min(*n) / n,
                    // One step more than there are parts, the last at the end.
                    (false, true) => ((t * (n + 1.0) + 1e-9).floor() / n).min(1.0),
                    (false, false) => at.min(*n) / n,
                }
            }
            Easing::Points(all) => {
                let after = all.iter().position(|p| p[0] > t).unwrap_or(all.len());
                let after = after.clamp(1, all.len() - 1);
                let ([x, y], [u, v]) = (all[after - 1], all[after]);
                match u > x {
                    true => y + (v - y) * (t - x) / (u - x),
                    false => v,
                }
            }
        }
    }
}
/// The points of `linear()`. Those without a place are spread between others.
fn points(all: &[&str]) -> Option<Vec<[f64; 2]>> {
    let mut out: Vec<(Option<f64>, f64)> = Vec::new();
    for one in all {
        let (mut value, mut places) = (None, Vec::new());
        for part in one.split_ascii_whitespace() {
            match part.strip_suffix('%') {
                Some(p) => places.push(p.parse::<f64>().ok()? / 100.0),
                None => value = part.parse::<f64>().ok(),
            }
        }
        let value = value?;
        match places.is_empty() {
            true => out.push((None, value)),
            false => out.extend(places.iter().map(|p| (Some(*p), value))),
        }
    }
    let last = out.len().checked_sub(1).filter(|n| *n > 0)?;
    out[0].0.get_or_insert(0.0);
    out[last].0.get_or_insert(1.0);
    let mut from = 0;
    for i in 1..=last {
        let Some(to) = out[i].0 else { continue };
        let begin = out[from].0.unwrap_or(0.0);
        let to = to.max(begin);
        out[i].0 = Some(to);
        for (k, stop) in out[from + 1..i].iter_mut().enumerate() {
            let part = (k + 1) as f64 / (i - from) as f64;
            stop.0 = Some(begin + (to - begin) * part);
        }
        from = i;
    }
    Some(out.iter().map(|p| [p.0.unwrap_or(0.0), p.1]).collect())
}
fn curve([a, b, c, d]: [f64; 4], t: f64) -> f64 {
    if t <= 0.0 || t >= 1.0 {
        return t.clamp(0.0, 1.0);
    }
    let at = |p: f64, q: f64, s: f64| {
        let r = 1.0 - s;
        3.0 * r * r * s * p + 3.0 * r * s * s * q + s * s * s
    };
    // The place along the time never goes back, so halving finds it.
    let (mut low, mut high) = (0.0, 1.0);
    for _ in 0..30 {
        let mid = (low + high) / 2.0;
        match at(a, c, mid) < t {
            true => low = mid,
            false => high = mid,
        }
    }
    at(b, d, (low + high) / 2.0)
}

// ---- Values ----

#[derive(Clone, Debug, PartialEq)]
enum Part {
    Number(f64, String),
    /// A sum that only a box can work out.
    Sum(String),
    Color(Rgba),
    /// Whatever has to be the same in both.
    Word(String),
}
fn parts(text: &str) -> Vec<Part> {
    let bytes = text.as_bytes();
    let mut out: Vec<Part> = Vec::new();
    let mut at = 0;
    let is_name = |b: u8| b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || b >= 0x80;
    let word = |out: &mut Vec<Part>, w: &str| match out.last_mut() {
        Some(Part::Word(s)) => s.push_str(w),
        _ => out.push(Part::Word(w.into())),
    };
    while at < bytes.len() {
        let b = bytes[at];
        let next = |i: usize| bytes.get(at + i).copied().unwrap_or(0);
        let digit = |b: u8| b.is_ascii_digit();
        let is_number = digit(b)
            || b == b'.' && digit(next(1))
            || matches!(b, b'-' | b'+') && (digit(next(1)) || next(1) == b'.' && digit(next(2)));
        if is_number {
            let mut end = at + 1;
            while end < bytes.len() {
                let b = bytes[end];
                let is_exponent = matches!(b, b'e' | b'E')
                    && (bytes.get(end + 1).copied().is_some_and(digit)
                        || matches!(bytes.get(end + 1), Some(b'-' | b'+'))
                            && bytes.get(end + 2).copied().is_some_and(digit));
                if is_exponent {
                    end += 2;
                } else if digit(b) || b == b'.' {
                    end += 1;
                } else {
                    break;
                }
            }
            let mut unit = end;
            while unit < bytes.len() && (bytes[unit].is_ascii_alphabetic() || bytes[unit] == b'%') {
                unit += 1;
            }
            match text[at..end].parse() {
                Ok(n) => out.push(Part::Number(n, text[end..unit].into())),
                Err(_) => word(&mut out, &text[at..unit]),
            }
            at = unit;
        } else if matches!(b, b'"' | b'\'') {
            let end = text[at + 1..]
                .find(b as char)
                .map_or(text.len(), |i| at + i + 2);
            word(&mut out, &text[at..end]);
            at = end;
        } else if is_name(b) || b == b'#' {
            let mut end = at + 1;
            while end < bytes.len() && is_name(bytes[end]) {
                end += 1;
            }
            let name = &text[at..end];
            let mut whole = end;
            if bytes.get(end) == Some(&b'(') {
                whole = end + close(&text[end..]);
                if matches!(name, "calc" | "min" | "max" | "clamp") {
                    out.push(Part::Sum(text[at..whole].into()));
                    at = whole;
                    continue;
                }
                if name == "url" {
                    word(&mut out, &text[at..whole]);
                    at = whole;
                    continue;
                }
            }
            match colored(&text[at..whole]) {
                Some(c) => {
                    out.push(Part::Color(c));
                    at = whole;
                }
                None => {
                    word(&mut out, name);
                    at = end;
                }
            }
        } else {
            let end = at + text[at..].chars().next().map_or(1, char::len_utf8);
            word(&mut out, &text[at..end]);
            at = end;
        }
    }
    out
}
fn colored(text: &str) -> Option<Rgba> {
    match color::parse(text)? {
        Color::Known(c) => Some(c),
        Color::Word(w) => match Color::Word(w).resolve(&AROUND) {
            Some(c) if w != "currentcolor" => Some(c),
            _ => None,
        },
        _ => None,
    }
}
const AROUND: color::Around = color::Around {
    current: color::BLACK,
    dark: false,
};
/// How long the brackets are that a text begins with.
fn close(text: &str) -> usize {
    let mut depth = 0;
    for (i, c) in text.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return i + 1;
                }
            }
            _ => {}
        }
    }
    text.len()
}
fn joined(all: &[Part]) -> String {
    let mut out = String::new();
    for p in all {
        match p {
            Part::Number(n, u) => {
                out.push_str(&number(*n));
                out.push_str(u);
            }
            Part::Sum(s) | Part::Word(s) => out.push_str(s),
            Part::Color(c) => out.push_str(&c.write()),
        }
    }
    out
}
fn lerp(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t
}
/// What is seen through counts the less for the color it has.
fn color_between(a: &Rgba, b: &Rgba, t: f64) -> Rgba {
    let is_old = |c: &Rgba| matches!(c.space, Space::Rgb | Space::Hsl | Space::Hwb);
    let space = match is_old(a) && is_old(b) {
        true => Space::Rgb,
        false => Space::Oklab,
    };
    let (a, b) = (a.to(space), b.to(space));
    let of = |c: &Rgba| c.alpha.unwrap_or(1.0);
    let alpha = lerp(of(&a), of(&b), t).clamp(0.0, 1.0);
    let part = |i: usize| {
        let (p, q) = (a.parts[i].unwrap_or(0.0), b.parts[i].unwrap_or(0.0));
        let sum = lerp(p * of(&a), q * of(&b), t);
        let part = if alpha > 0.0 { sum / alpha } else { 0.0 };
        Some(match space {
            Space::Rgb => part.clamp(0.0, 255.0),
            _ => part,
        })
    };
    Rgba {
        space,
        parts: [part(0), part(1), part(2)],
        alpha: Some(alpha),
    }
}
fn part_between(a: &Part, b: &Part, t: f64) -> Option<Part> {
    let text = |p: &Part| joined(std::slice::from_ref(p));
    Some(match (a, b) {
        (Part::Number(m, u), Part::Number(n, v)) if u == v => {
            Part::Number(lerp(*m, *n, t), u.clone())
        }
        (Part::Number(m, u), Part::Number(n, v)) if *m == 0.0 && u.is_empty() => {
            Part::Number(n * t, v.clone())
        }
        (Part::Number(m, u), Part::Number(n, v)) if *n == 0.0 && v.is_empty() => {
            Part::Number(m * (1.0 - t), u.clone())
        }
        (Part::Number(..) | Part::Sum(_), Part::Number(..) | Part::Sum(_)) => {
            let (from, to) = (number(1.0 - t), number(t));
            Part::Sum(format!("calc({} * {from} + {} * {to})", text(a), text(b)))
        }
        (Part::Color(a), Part::Color(b)) => Part::Color(color_between(a, b, t)),
        (Part::Word(a), Part::Word(b)) if a == b => Part::Word(a.clone()),
        _ => return None,
    })
}
fn all_between(a: &[Part], b: &[Part], t: f64) -> Option<String> {
    if a.len() != b.len() {
        return None;
    }
    let all = a.iter().zip(b).map(|(a, b)| part_between(a, b, t));
    all.collect::<Option<Vec<_>>>().map(|p| joined(&p))
}
/// The same thing without any effect: nothing for lengths, nothing to be seen
/// of colors.
fn nought(text: &str) -> String {
    let none = |p| match p {
        Part::Number(_, u) => Part::Number(0.0, u),
        Part::Color(c) => Part::Color(Rgba {
            alpha: Some(0.0),
            ..c
        }),
        p => p,
    };
    // These have no effect at one.
    let is_whole = ["brightness", "contrast", "saturate", "opacity", "scale"];
    if is_whole.iter().any(|w| text.trim_start().starts_with(w)) {
        let name = text.trim().split('(').next().unwrap_or("");
        return format!("{name}(1)");
    }
    let all: Vec<Part> = parts(text).into_iter().map(none).collect();
    joined(&all)
}
/// Cuts a text at a sign outside of brackets.
fn cut(text: &str, sign: char) -> Vec<&str> {
    let (mut out, mut depth, mut from) = (Vec::new(), 0, 0);
    for (i, c) in text.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            c if c == sign && depth == 0 => {
                out.push(text[from..i].trim());
                from = i + c.len_utf8();
            }
            _ => {}
        }
    }
    out.push(text[from..].trim());
    out.retain(|t| !t.is_empty());
    out
}
/// Lists of things of which one side may have fewer, or none at all.
fn lists(a: &str, b: &str, sign: char, t: f64) -> Option<String> {
    let of = |s: &str| match s {
        "none" => Vec::new(),
        s => cut(s, sign).into_iter().map(String::from).collect(),
    };
    let (mut a, mut b): (Vec<String>, Vec<String>) = (of(a), of(b));
    for i in 0..a.len().max(b.len()) {
        if i >= a.len() {
            a.push(nought(&b[i]));
        } else if i >= b.len() {
            b.push(nought(&a[i]));
        }
    }
    let all = a.iter().zip(&b);
    let all: Option<Vec<_>> = all
        .map(|(a, b)| all_between(&parts(a), &parts(b), t))
        .collect();
    Some(all?.join(if sign == ',' { ", " } else { " " }))
}

/// The value at a place from 0 to 1 between two. It may be a little beyond
/// either, as some movements swing. `None` where there is no way.
pub fn at(p: u16, a: &str, b: &str, t: f64) -> Option<String> {
    let name = props::long(p).name;
    if a == b {
        return Some(a.into());
    }
    match name {
        "transform" => return transforms(a, b, t),
        // It is there for as long as any of it is.
        "visibility" => {
            let is_seen = [a, b].contains(&"visible");
            return is_seen.then(|| match t {
                t if t <= 0.0 => a.into(),
                t if t >= 1.0 => b.into(),
                _ => "visible".into(),
            });
        }
        "z-index" | "order" => {
            let [a, b] = [a, b].map(|t| t.parse::<f64>().ok());
            return Some(number(lerp(a?, b?, t).round()));
        }
        "box-shadow" | "text-shadow" => return lists(a, b, ',', t),
        "filter" | "backdrop-filter" => return lists(a, b, ' ', t),
        "translate" | "scale" | "rotate" => {
            let missing = match name {
                "translate" => "0px",
                "scale" => "1",
                _ => "0deg",
            };
            let of = |s: &str| {
                let s = if s == "none" { missing } else { s };
                let mut all: Vec<String> = cut(s, ' ').iter().map(|s| (*s).into()).collect();
                if name != "rotate" {
                    while all.len() < 3 {
                        let last = match (name, all.len()) {
                            ("scale", 1) => all[0].clone(),
                            _ => missing.into(),
                        };
                        all.push(last);
                    }
                }
                all.join(" ")
            };
            return all_between(&parts(&of(a)), &parts(&of(b)), t);
        }
        _ if name.ends_with("-image") || name == "display" || name == "content" => return None,
        _ => {}
    }
    let (mut x, mut y) = (parts(a), parts(b));
    if name.ends_with("-radius") && x.len() != y.len() {
        // One radius is that of both directions.
        for one in [&mut x, &mut y] {
            if one.len() == 1 {
                let same = one[0].clone();
                one.extend([Part::Word(" ".into()), same]);
            }
        }
    }
    let out = all_between(&x, &y, t)?;
    let is_below = out.starts_with('-') && !a.starts_with('-') && !b.starts_with('-');
    let may_not_be = [
        "width", "height", "opacity", "radius", "blur", "size", "gap", "grow", "shrink",
    ];
    let may_not_be = may_not_be.iter().any(|e| name.ends_with(e)) || name.starts_with("padding");
    // A swing below nothing is no value at all.
    if is_below && may_not_be {
        let unit = out.trim_start_matches(|c: char| "-+.0123456789e".contains(c));
        return Some(format!("0{unit}"));
    }
    Some(out)
}
/// The same for a custom property that is known to be a number or a color.
pub fn plain(a: &str, b: &str, t: f64) -> Option<String> {
    all_between(&parts(a), &parts(b), t)
}

// ---- Transforms ----

/// One function in the form that others of its kind have too.
#[derive(Clone, Debug)]
struct Step {
    name: &'static str,
    args: Vec<Part>,
}
fn steps(text: &str) -> Option<Vec<Step>> {
    if text == "none" {
        return Some(Vec::new());
    }
    let px = || Part::Number(0.0, "px".into());
    let one = || Part::Number(1.0, String::new());
    let deg = || Part::Number(0.0, "deg".into());
    let mut out = Vec::new();
    for f in cut(text, ' ') {
        let (name, rest) = f.split_once('(')?;
        let mut a = Vec::new();
        for arg in cut(rest.strip_suffix(')')?, ',') {
            match &parts(arg)[..] {
                [one] => a.push(one.clone()),
                _ => return None,
            }
        }
        let first = a.first()?.clone();
        let second = a.get(1).cloned();
        let (name, args) = match &*name.trim().to_ascii_lowercase() {
            "translate" => ("translate3d", vec![first, second.unwrap_or_else(px), px()]),
            "translatex" => ("translate3d", vec![first, px(), px()]),
            "translatey" => ("translate3d", vec![px(), first, px()]),
            "translatez" => ("translate3d", vec![px(), px(), first]),
            "translate3d" if a.len() == 3 => ("translate3d", a),
            "scale" => (
                "scale3d",
                vec![first.clone(), second.unwrap_or(first), one()],
            ),
            "scalex" => ("scale3d", vec![first, one(), one()]),
            "scaley" => ("scale3d", vec![one(), first, one()]),
            "scalez" => ("scale3d", vec![one(), one(), first]),
            "scale3d" if a.len() == 3 => ("scale3d", a),
            "rotate" | "rotatez" => ("rotate", vec![first]),
            "rotatex" => ("rotateX", vec![first]),
            "rotatey" => ("rotateY", vec![first]),
            "rotate3d" if a.len() == 4 => ("rotate3d", a),
            "skew" => ("skew", vec![first, second.unwrap_or_else(deg)]),
            "skewx" => ("skew", vec![first, deg()]),
            "skewy" => ("skew", vec![deg(), first]),
            "perspective" => ("perspective", vec![first]),
            "matrix" if a.len() == 6 => ("matrix", a),
            "matrix3d" if a.len() == 16 => ("matrix3d", a),
            _ => return None,
        };
        out.push(Step { name, args });
    }
    Some(out)
}
impl Step {
    /// The same function when it does nothing.
    fn still(&self) -> Step {
        let args = match (self.name, &self.args[..]) {
            ("scale3d", all) => all
                .iter()
                .map(|_| Part::Number(1.0, String::new()))
                .collect(),
            ("rotate3d", [x, y, z, _]) => {
                vec![
                    x.clone(),
                    y.clone(),
                    z.clone(),
                    Part::Number(0.0, "deg".into()),
                ]
            }
            (_, all) => {
                let none = |p: &Part| match p {
                    Part::Number(_, u) => Part::Number(0.0, u.clone()),
                    _ => Part::Number(0.0, "px".into()),
                };
                all.iter().map(none).collect()
            }
        };
        Step {
            name: self.name,
            args,
        }
    }
    fn write(&self) -> String {
        let is_none = |p: &Part, of: f64| matches!(p, Part::Number(n, _) if *n == of);
        let all = |a: &[Part]| {
            let all: Vec<String> = a.iter().map(|p| joined(std::slice::from_ref(p))).collect();
            all.join(", ")
        };
        // What stays in the plane is written so, as it costs less to paint.
        match (self.name, &self.args[..]) {
            ("translate3d", [x, y, z]) if is_none(z, 0.0) => {
                format!("translate({})", all(&[x.clone(), y.clone()]))
            }
            ("scale3d", [x, y, z]) if is_none(z, 1.0) => {
                format!("scale({})", all(&[x.clone(), y.clone()]))
            }
            (name, args) => format!("{name}({})", all(args)),
        }
    }
}
fn transforms(a: &str, b: &str, t: f64) -> Option<String> {
    if let (Some(mut x), Some(mut y)) = (steps(a), steps(b)) {
        let is_alike = x.iter().zip(&y).all(|(x, y)| {
            let is_matrix =
                x.name.starts_with("matrix") || x.name == "rotate3d" && x.args[..3] != y.args[..3];
            x.name == y.name && !is_matrix
        });
        let (few, many) = match x.len() < y.len() {
            true => (&mut x, &y),
            false => (&mut y, &x),
        };
        let rest = &many[few.len()..];
        let has_still = |s: &Step| !s.name.starts_with("matrix") && s.name != "perspective";
        if is_alike && rest.iter().all(has_still) {
            let more: Vec<Step> = rest.iter().map(Step::still).collect();
            few.extend(more);
            let mut out = Vec::new();
            for (x, y) in x.iter().zip(&y) {
                let args = x.args.iter().zip(&y.args);
                let args: Option<Vec<Part>> = args.map(|(a, b)| part_between(a, b, t)).collect();
                out.push(
                    Step {
                        name: x.name,
                        args: args?,
                    }
                    .write(),
                );
            }
            return Some(match out.is_empty() {
                true => "none".into(),
                false => out.join(" "),
            });
        }
    }
    let of = |s: &str| match s {
        "none" => Some((ONE, true)),
        s => matrix::read(s),
    };
    let ((x, flat), (y, also)) = (of(a)?, of(b)?);
    if !(flat && also) {
        let mut m: M = ONE;
        for (i, m) in m.iter_mut().enumerate() {
            *m = lerp(x[i], y[i], t);
        }
        return Some(matrix::write(&m, false));
    }
    let (x, y) = (Flat::of(&x)?, Flat::of(&y)?);
    Some(matrix::write(&x.towards(&y, t).matrix(), true))
}
/// A matrix of the plane as what it does, one after the other.
struct Flat {
    to: [f64; 2],
    scale: [f64; 2],
    /// Degrees.
    angle: f64,
    skew: f64,
}
impl Flat {
    /// `None` for one that leaves nothing to be seen.
    fn of(m: &M) -> Option<Flat> {
        let [a, b, c, d] = [m[0], m[1], m[4], m[5]];
        let whole = a * d - b * c;
        let wide = a.hypot(b);
        if whole == 0.0 || wide == 0.0 {
            return None;
        }
        Some(Flat {
            to: [m[12], m[13]],
            scale: [wide, whole / wide],
            angle: b.atan2(a).to_degrees(),
            skew: (a * c + b * d) / (wide * wide),
        })
    }
    fn towards(&self, o: &Flat, t: f64) -> Flat {
        // The short way around.
        let mut angle = o.angle - self.angle;
        if angle > 180.0 {
            angle -= 360.0;
        } else if angle < -180.0 {
            angle += 360.0;
        }
        let pair = |a: [f64; 2], b: [f64; 2]| [lerp(a[0], b[0], t), lerp(a[1], b[1], t)];
        Flat {
            to: pair(self.to, o.to),
            scale: pair(self.scale, o.scale),
            angle: self.angle + angle * t,
            skew: lerp(self.skew, o.skew, t),
        }
    }
    fn matrix(&self) -> M {
        let (sin, cos) = self.angle.to_radians().sin_cos();
        let [w, h] = self.scale;
        let mut m = ONE;
        (m[0], m[1]) = (cos * w, sin * w);
        (m[4], m[5]) = (m[0] * self.skew - sin * h, m[1] * self.skew + cos * h);
        (m[12], m[13]) = (self.to[0], self.to[1]);
        m
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn half(name: &str, a: &str, b: &str) -> String {
        at(props::id(name), a, b, 0.5).unwrap_or("none there".into())
    }
    #[test]
    fn half_way_between_two_values_each_number_is_half_way() {
        for (name, a, b, wanted) in [
            ("width", "10px", "20px", "15px"),
            ("width", "10px", "50%", "calc(10px * 0.5 + 50% * 0.5)"),
            ("width", "10px", "auto", "none there"),
            ("opacity", "0", "1", "0.5"),
            (
                "color",
                "rgb(0, 0, 0)",
                "rgb(200, 100, 0)",
                "rgb(100, 50, 0)",
            ),
            (
                "background-color",
                "rgba(0, 0, 0, 0)",
                "rgb(200, 100, 0)",
                "rgba(200, 100, 0, 0.5)",
            ),
            (
                "box-shadow",
                "none",
                "rgba(0, 0, 0, 0.5) 0px 4px 8px 0px",
                "rgba(0, 0, 0, 0.25) 0px 2px 4px 0px",
            ),
            (
                "filter",
                "none",
                "blur(4px) brightness(2)",
                "blur(2px) brightness(1.5)",
            ),
            ("visibility", "hidden", "visible", "visible"),
            ("z-index", "1", "4", "3"),
            ("grid-template-rows", "0fr", "1fr", "0.5fr"),
            (
                "border-top-left-radius",
                "4px",
                "50% 8px",
                "calc(4px * 0.5 + 50% * 0.5) 6px",
            ),
            (
                "clip-path",
                "inset(0px 0px 100%)",
                "inset(0px 0px 0%)",
                "inset(0px 0px 50%)",
            ),
            ("background-image", "none", "url(1.png)", "none there"),
        ] {
            assert_eq!(half(name, a, b), wanted, "{name}: {a} to {b}");
        }
    }
    #[test]
    fn transforms_keep_their_functions_where_both_have_the_same() {
        for (a, b, wanted) in [
            ("none", "translateX(50%)", "translate(25%, 0px)"),
            ("rotate(0deg)", "rotate(360deg)", "rotate(180deg)"),
            (
                "translate(-50%, -50%)",
                "translate(-50%, -50%) scale(3)",
                "translate(-50%, -50%) scale(2, 2)",
            ),
            (
                "scale(1)",
                "translate(10px, 0px)",
                "matrix(1, 0, 0, 1, 5, 0)",
            ),
            (
                "translateZ(0px)",
                "translate3d(4px, 0, 0)",
                "translate(2px, 0px)",
            ),
            ("scale(1)", "translate(10%, 0px)", "none there"),
        ] {
            assert_eq!(half("transform", a, b), wanted, "{a} to {b}");
        }
    }
    #[test]
    fn movements_are_as_fast_as_their_curve_says() {
        let at = |text: &str, t: f64| (Easing::read(text).at(t) * 1e3).round() / 1e3;
        assert_eq!(at("linear", 0.3), 0.3);
        assert_eq!(at("ease", 0.5), 0.802);
        assert_eq!(at("ease-in-out", 0.5), 0.5);
        assert_eq!(at("cubic-bezier(0.34, 1.56, 0.64, 1)", 0.7), 1.076);
        assert_eq!(
            [at("steps(4)", 0.3), at("steps(4, start)", 0.3)],
            [0.25, 0.5]
        );
        assert_eq!(
            [
                at("steps(3, jump-none)", 0.1),
                at("steps(3, jump-none)", 0.5)
            ],
            [0.0, 0.5]
        );
        assert_eq!(
            [at("steps(1, jump-both)", 0.0), at("step-end", 0.99)],
            [0.5, 0.0]
        );
        assert_eq!(at("linear(0, 0.5 20%, 1)", 0.6), 0.75);
    }
}
