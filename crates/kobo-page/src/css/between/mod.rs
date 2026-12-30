//! What lies between two values of a property, and what two of them come to
//! together.
//!
//! Values are texts, as everywhere here. Two that are written the same way but
//! for their numbers and colors have others between them, which are written
//! that way too. A few properties have rules of their own for what is alike.

mod path;
mod shapes;
mod tracks;
mod turns;

use super::color::{self, Color, Rgba};
use super::decl::{commas, words};
use super::grammar::bend;
use super::value::{self, number, Calc, Cur, Kind};
use kobo_dom::token::{Tok, Token};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Op {
    /// So far on the way from the first to the second, 0 being the first.
    Mix(f64),
    /// The second put behind the first.
    Add,
    /// The second as so much more of the first.
    Accumulate,
}
impl Op {
    pub(super) fn weights(self) -> [f64; 2] {
        match self {
            Op::Mix(t) => [1.0 - t, t],
            _ => [1.0, 1.0],
        }
    }
    pub(super) fn numbers(self, a: f64, b: f64) -> f64 {
        let [x, y] = self.weights();
        a * x + b * y
    }
    /// The same for what changes nothing when it is 1.
    pub(super) fn factors(self, a: f64, b: f64) -> f64 {
        match self {
            Op::Mix(_) => self.numbers(a, b),
            Op::Add => a * b,
            Op::Accumulate => a + b - 1.0,
        }
    }
}

/// So long may a list become that two others are repeated for.
const LONGEST: usize = 512;

/// `None` where there is nothing between: the first value then lasts for half
/// of the way, and nothing is added to it.
pub fn both(name: &str, a: &str, b: &str, op: Op) -> Option<String> {
    let name = name.strip_prefix("-webkit-").unwrap_or(name);
    let halves = |a: &str, b: &str| zip(a, b, op, whole(name));
    match name {
        "visibility" | "content-visibility" | "display" | "overlay" => {
            return shown(name, a, b, op)
        }
        "transform" => return turns::functions(a, b, op),
        "transform-function" => return turns::alone(a, b, op),
        "rotate" => return turns::rotate(a, b, op),
        "scale" => return scale(a, b, op),
        "translate" => {
            let long = |t: &str| {
                let mut all = if t == "none" { Vec::new() } else { words(t) };
                all.resize(3, "0px".into());
                all.join(" ")
            };
            return match (a, b) {
                ("none", "none") => Some("none".into()),
                _ => halves(&long(a), &long(b)),
            };
        }
        "filter" | "backdrop-filter" => return filters(a, b, op),
        _ if name.starts_with("corner-") => return corner(a, b, op),
        "box-shadow" | "text-shadow" => return shadows(a, b, op),
        "aspect-ratio" => return ratio(a, b, op),
        "grid-template-columns" | "grid-template-rows" => return tracks::both(a, b, op),
        "font-style" => {
            let slant = |t: &str| match t {
                "normal" => "oblique 0deg".to_string(),
                "oblique" => "oblique 14deg".into(),
                t => t.into(),
            };
            let all = halves(&slant(a), &slant(b))?;
            let turned = all.strip_prefix("oblique ").and_then(value::single);
            return Some(match turned {
                Some((n, u)) => format!("oblique {}{u}", number(n.clamp(-90.0, 90.0))),
                None => all,
            });
        }
        "background-image"
        | "border-image-source"
        | "mask-image"
        | "list-style-image"
        | "content"
        | "cursor"
        | "quotes"
        | "grid-template-areas"
        | "will-change"
        | "font-family"
        | "counter-increment"
        | "counter-reset"
        | "counter-set"
        | "font-feature-settings" => return None,
        _ => {}
    }
    if ["rule-color", "rule-style", "rule-width"]
        .iter()
        .any(|e| name.ends_with(e))
    {
        return rules(a, b, op);
    }
    let is_repeated = name.starts_with("background-position")
        || name.starts_with("mask-position")
        || matches!(name, "background-size" | "mask-size" | "stroke-dasharray");
    if name == "stroke-dasharray" && !matches!(op, Op::Mix(_)) {
        // One row of dashes and another is no row of dashes.
        return None;
    }
    if is_repeated {
        return repeated(&commas(a), &commas(b), &halves).map(|all| all.join(", "));
    }
    // What may be left out where it goes without saying.
    let filled = |t: &str| -> String {
        let all = words(t);
        let four = |all: &[String]| {
            let at = |i: usize| all.get(i).cloned();
            let top = at(0).unwrap_or_default();
            let right = at(1).unwrap_or(top.clone());
            let bottom = at(2).unwrap_or(top.clone());
            let left = at(3).unwrap_or(right.clone());
            [top, right, bottom, left].join(" ")
        };
        match name {
            "border-image-width" | "border-image-outset" => four(&all),
            "border-image-slice" => match all.split_last() {
                Some((f, rest)) if f == "fill" => four(rest) + " fill",
                _ => four(&all),
            },
            _ if name.ends_with("-radius") || name == "border-spacing" => match &all[..] {
                [one] => format!("{one} {one}"),
                _ => t.into(),
            },
            "letter-spacing" | "word-spacing" if t == "normal" => "0px".into(),
            "transform-origin" if all.len() == 2 => format!("{t} 0px"),
            "offset-rotate" if t == "auto" || t == "reverse" => format!("{t} 0deg"),
            _ => t.into(),
        }
    };
    if name == "d" {
        return path::both(a, b, op);
    }
    if matches!(
        name,
        "clip-path" | "offset-path" | "shape-outside" | "object-view-box"
    ) {
        let all = shapes::both(name, a, b, op)?;
        // Where neither says that it is in the middle, this one does not.
        let says = |t: &str| t.contains(" at ") || t.contains("(at ");
        let all = match says(a) || says(b) {
            true => all,
            false => all.replace(" at 50% 50%", ""),
        };
        return Some(super::decl::shape(name, &all));
    }
    halves(&filled(a), &filled(b))
}
/// Corners go from one to the other by how far the middle of each is out.
fn corner(a: &str, b: &str, op: Op) -> Option<String> {
    let out = |t: &str| {
        let p = bend(t);
        let far = 0.5f64.powf(0.5f64.powf(p.abs()));
        if p < 0.0 {
            1.0 - far
        } else {
            far
        }
    };
    let Op::Mix(t) = op else {
        // There is no such thing as one corner and another.
        return Some(b.into());
    };
    let v = (out(a) + (out(b) - out(a)) * t).clamp(0.0, 1.0);
    let far = v.max(1.0 - v);
    let p = (0.5f64.ln() / far.ln()).log2();
    let p = if far >= 1.0 { f64::INFINITY } else { p };
    let p = if v < 0.5 { -p } else { p };
    Some(format!("superellipse({})", number(p)))
}
/// Properties that take whole numbers only.
fn whole(name: &str) -> bool {
    matches!(
        name,
        "z-index"
            | "order"
            | "orphans"
            | "widows"
            | "column-count"
            | "max-lines"
            | "flex-line-count"
            | "math-depth"
            | "hyphenate-limit-chars"
            | "grid-row-start"
            | "grid-row-end"
            | "grid-column-start"
            | "grid-column-end"
    )
}
/// What is there at one end is there all the way.
fn shown(name: &str, a: &str, b: &str, op: Op) -> Option<String> {
    let Op::Mix(t) = op else { return None };
    let is_there = |v: &str| match name {
        "visibility" => v == "visible",
        "display" | "overlay" => v != "none",
        _ => v != "hidden",
    };
    let there = match (is_there(a), is_there(b)) {
        (true, false) => a,
        (false, true) => b,
        // Neither of two that show something shows more of it.
        (true, true) if name != "visibility" => return None,
        (false, false) => return None,
        _ => a,
    };
    Some(
        if t <= 0.0 {
            a
        } else if t >= 1.0 {
            b
        } else {
            there
        }
        .into(),
    )
}
fn scale(a: &str, b: &str, op: Op) -> Option<String> {
    if a == "none" && b == "none" {
        return Some("none".into());
    }
    let read = |t: &str| -> Option<[f64; 3]> {
        let mut out = [1.0; 3];
        if t == "none" {
            return Some(out);
        }
        let all = words(t);
        for (i, w) in all.iter().enumerate().take(3) {
            out[i] = value::single(w).filter(|n| n.1.is_empty())?.0;
        }
        if all.len() == 1 {
            out[1] = out[0];
        }
        Some(out)
    };
    let (a, b) = (read(a)?, read(b)?);
    let all: Vec<String> = (0..3).map(|i| number(op.factors(a[i], b[i]))).collect();
    Some(all.join(" "))
}
fn ratio(a: &str, b: &str, op: Op) -> Option<String> {
    let read = |t: &str| -> Option<(bool, f64)> {
        let is_auto = t.starts_with("auto ");
        let t = t.trim_start_matches("auto ");
        let (w, h) = t.split_once('/').unwrap_or((t, "1"));
        let one = |t: &str| value::single(t.trim()).map(|n| n.0);
        let r = one(w)? / one(h)?;
        (r > 0.0 && r.is_finite()).then_some((is_auto, r))
    };
    let (a, b) = (read(a)?, read(b)?);
    if a.0 != b.0 {
        return None;
    }
    // Two shapes come to one that is as many times wider as both together.
    let r = op.numbers(a.1.ln(), b.1.ln()).exp();
    let auto = if a.0 { "auto " } else { "" };
    Some(format!("{auto}{} / 1", number(r)))
}

/// Two lists, each said again until they are equally long.
fn repeated(
    a: &[&str],
    b: &[&str],
    one: &impl Fn(&str, &str) -> Option<String>,
) -> Option<Vec<String>> {
    let (x, y) = (a.len(), b.len());
    if x == 0 || y == 0 {
        return None;
    }
    let (mut m, mut n) = (x, y);
    while n != 0 {
        (m, n) = (n, m % n);
    }
    let long = (x / m).checked_mul(y).filter(|l| *l <= LONGEST)?;
    let pairs = a.iter().cycle().zip(b.iter().cycle()).take(long);
    pairs.map(|(a, b)| one(a, b)).collect()
}
/// Lists of lines in gaps. Parts that are said a number of times are written
/// out; those that fill what is left over only go with others that do.
fn rules(a: &str, b: &str, op: Op) -> Option<String> {
    type Parts<'a> = (Vec<&'a str>, Option<(Vec<&'a str>, Vec<&'a str>)>);
    fn parts(t: &str) -> Option<Parts<'_>> {
        let mut first = Vec::new();
        let mut rest: Option<(Vec<&str>, Vec<&str>)> = None;
        for part in commas(t) {
            let inner = part
                .strip_prefix("repeat(")
                .and_then(|p| p.strip_suffix(')'));
            let into = match &mut rest {
                Some(r) => &mut r.1,
                None => &mut first,
            };
            let Some((n, all)) = inner.and_then(|p| p.split_once(',')) else {
                into.push(part);
                continue;
            };
            let all = commas(all);
            match n.trim().parse::<usize>() {
                Ok(n) => {
                    let many = n.checked_mul(all.len()).filter(|m| *m <= LONGEST)?;
                    into.extend(all.iter().cycle().take(many));
                }
                Err(_) => rest = Some((all, Vec::new())),
            }
        }
        Some((first, rest))
    }
    let one = |a: &str, b: &str| zip(a, b, op, false);
    let (a, b) = (parts(a)?, parts(b)?);
    let same = |a: &[&str], b: &[&str]| -> Option<Vec<String>> {
        (a.len() == b.len()).then_some(())?;
        a.iter().zip(b).map(|(a, b)| one(a, b)).collect()
    };
    let all = match (&a.1, &b.1) {
        (None, None) => repeated(&a.0, &b.0, &one)?,
        (Some(x), Some(y)) => {
            let mut all = same(&a.0, &b.0)?;
            let fill = repeated(&x.0, &y.0, &one)?;
            all.push(format!("repeat(auto, {})", fill.join(", ")));
            all.extend(same(&x.1, &y.1)?);
            all
        }
        _ => return None,
    };
    Some(all.join(", "))
}
fn filters(a: &str, b: &str, op: Op) -> Option<String> {
    let list = |t: &str| if t == "none" { Vec::new() } else { words(t) };
    let (a, b) = (list(a), list(b));
    if a.is_empty() && b.is_empty() {
        return Some("none".into());
    }
    if op == Op::Add {
        return Some([a, b].concat().join(" "));
    }
    fn name(f: &str) -> &str {
        f.split('(').next().unwrap_or("")
    }
    // What changes nothing.
    let nothing = |f: &str| -> Option<String> {
        let same = match name(f) {
            "blur" => "blur(0px)",
            "brightness" => "brightness(1)",
            "contrast" => "contrast(1)",
            "drop-shadow" => {
                let inner = f.strip_prefix("drop-shadow(")?.strip_suffix(')')?;
                return Some(format!("drop-shadow({})", unseen(inner)));
            }
            "grayscale" => "grayscale(0)",
            "hue-rotate" => "hue-rotate(0deg)",
            "invert" => "invert(0)",
            "opacity" => "opacity(1)",
            "saturate" => "saturate(1)",
            "sepia" => "sepia(0)",
            _ => return None,
        };
        Some(same.into())
    };
    let mut out = Vec::new();
    for i in 0..a.len().max(b.len()) {
        let (x, y) = match (a.get(i), b.get(i)) {
            (Some(x), Some(y)) if name(x) == name(y) => (x.clone(), y.clone()),
            (Some(x), None) => (x.clone(), nothing(x)?),
            (None, Some(y)) => (nothing(y)?, y.clone()),
            _ => return None,
        };
        let (x, y) = (&*x, &*y);
        let usual = nothing(x)?;
        let single = |f: &str| {
            let inner = f.split_once('(')?.1.strip_suffix(')')?;
            value::single(inner).map(|(n, u)| if u == "%" { n / 100.0 } else { n })
        };
        let is_factor = usual.ends_with("(1)");
        out.push(
            match (is_factor || usual.ends_with("(0)"), single(x), single(y)) {
                (true, Some(m), Some(n)) => {
                    let sum = match is_factor {
                        true => op.factors(m, n),
                        false => op.numbers(m, n),
                    };
                    let most = match name(x) {
                        "grayscale" | "invert" | "opacity" | "sepia" => 1.0,
                        _ => f64::INFINITY,
                    };
                    format!("{}({})", name(x), number(sum.clamp(0.0, most)))
                }
                _ => match zip(x, y, op, false)? {
                    f if f.starts_with("blur(-") => "blur(0px)".into(),
                    f if name(&f) == "drop-shadow" => {
                        let inner = f.strip_prefix("drop-shadow(")?.strip_suffix(')')?;
                        format!("drop-shadow({})", blurred(inner))
                    }
                    f => f,
                },
            },
        );
    }
    Some(out.join(" "))
}
/// A shadow that nobody sees, with as many lengths as another one and on the
/// same side.
fn unseen(other: &str) -> String {
    let one = |w: &String| match value::single(w) {
        Some(_) => "0px".to_string(),
        None if w == "inset" => w.clone(),
        None => "rgba(0, 0, 0, 0)".into(),
    };
    let all: Vec<String> = words(other).iter().map(one).collect();
    all.join(" ")
}
fn shadows(a: &str, b: &str, op: Op) -> Option<String> {
    let list = |t: &str| -> Vec<String> {
        let all = if t == "none" { Vec::new() } else { commas(t) };
        all.into_iter().map(String::from).collect()
    };
    let (a, b) = (list(a), list(b));
    if a.is_empty() && b.is_empty() {
        return Some("none".into());
    }
    if op == Op::Add {
        return Some([a, b].concat().join(", "));
    }
    let mut out = Vec::new();
    for i in 0..a.len().max(b.len()) {
        let one = match (a.get(i), b.get(i)) {
            (Some(x), Some(y)) => zip(x, y, op, false)?,
            (Some(x), None) => zip(x, &unseen(x), op, false)?,
            (None, Some(y)) => zip(&unseen(y), y, op, false)?,
            (None, None) => break,
        };
        out.push(blurred(&one));
    }
    Some(out.join(", "))
}
/// A shadow, which is never less than not blurred at all.
fn blurred(one: &str) -> String {
    let mut lengths = 0;
    let parts = words(one).into_iter().map(|w| {
        let is_length = value::single(&w).is_some();
        lengths += usize::from(is_length);
        match is_length && lengths == 3 && w.starts_with('-') {
            true => "0px".into(),
            false => w,
        }
    });
    parts.collect::<Vec<String>>().join(" ")
}
/// A shape with all it may leave out.
fn shape(t: &str) -> String {
    let Some((name, args)) = t.split_once('(') else {
        return t.into();
    };
    // What comes behind it, as the box it is drawn by, stays.
    let Some((args, rest)) = args.rsplit_once(')') else {
        return t.into();
    };
    let all = words(args);
    let args = match name {
        "inset" => {
            let end = all.iter().position(|w| w == "round").unwrap_or(all.len());
            let four = |all: &[String]| {
                let at = |i: usize| all.get(i).cloned();
                let top = at(0).unwrap_or_else(|| "0px".into());
                let right = at(1).unwrap_or(top.clone());
                let bottom = at(2).unwrap_or(top.clone());
                let left = at(3).unwrap_or(right.clone());
                [top, right, bottom, left].join(" ")
            };
            let round = all.get(end + 1..).unwrap_or_default();
            let mut ways = round.split(|w| w == "/").map(four);
            let across = ways.next().unwrap_or_else(|| four(&[]));
            let down = ways.next().unwrap_or(across.clone());
            format!("{} round {across} / {down}", four(&all[..end]))
        }
        "circle" | "ellipse" => {
            let end = all.iter().position(|w| w == "at").unwrap_or(all.len());
            let size = match (end, name) {
                (0, "circle") => "closest-side".to_string(),
                (0, _) => "closest-side closest-side".into(),
                _ => all[..end].join(" "),
            };
            let at = all.get(end + 1..).unwrap_or_default();
            let at = if at.is_empty() {
                "50% 50%".into()
            } else {
                at.join(" ")
            };
            format!("{size} at {at}")
        }
        _ => return t.into(),
    };
    format!("{name}({args}){rest}")
}

// ---- Any other value ----

/// Two values that differ in nothing but numbers and colors.
fn zip(a: &str, b: &str, op: Op, whole: bool) -> Option<String> {
    let (ta, tb) = (value::tokens(a), value::tokens(b));
    let (mut x, mut y) = (Cur::new(&ta), Cur::new(&tb));
    let mut out = String::with_capacity(a.len());
    let mut done = 0;
    while !x.done() || !y.done() {
        let from = x.at;
        let made = pair(a, b, &mut x, &mut y, op, whole)?;
        out.push_str(&a[done..ta[from].from]);
        out.push_str(&made);
        done = ta[x.at - 1].to;
    }
    out.push_str(&a[done..]);
    Some(out)
}
fn pair(a: &str, b: &str, x: &mut Cur, y: &mut Cur, op: Op, whole: bool) -> Option<String> {
    let (from, to) = (x.at, y.at);
    if let (Some(m), Some(n)) = (amount(a, x), amount(b, y)) {
        return amounts(&m, &n, op, whole);
    }
    (x.at, y.at) = (from, to);
    let (p, q) = (x.peek()?, y.peek()?);
    let begins = |t: &Token| matches!(t, Token::Ident(_) | Token::Hash(..) | Token::Function(_));
    if begins(p) && begins(q) {
        if let (Some(m), Some(n)) = (Color::read(x), Color::read(y)) {
            let around = color::Around::NOBODY;
            let known = [m.resolve(&around)?, n.resolve(&around)?];
            return Some(colors(known, op).write());
        }
        (x.at, y.at) = (from, to);
    }
    if p != q {
        return None;
    }
    let text = |t: &Tok, of: &str| of[t.from..t.to].to_string();
    let first = text(&x.toks[from], a);
    x.next();
    y.next();
    if first.eq_ignore_ascii_case("repeat(") {
        // How often something is there is no more or less.
        let many = [text(x.toks.get(x.at)?, a), text(y.toks.get(y.at)?, b)];
        if many[0] != many[1] {
            return None;
        }
        x.next();
        y.next();
        return Some(first + &many[0]);
    }
    Some(first)
}
pub fn colors([a, b]: [Rgba; 2], op: Op) -> Rgba {
    match op {
        Op::Mix(t) => color::on_the_way(a, b, t),
        _ => color::together(a, b),
    }
}
/// A number with its unit, or arithmetic that is known later.
struct Amount<'a> {
    known: Option<(f64, &'static str)>,
    kind: Kind,
    text: &'a str,
}
fn amount<'a>(all: &'a str, cur: &mut Cur) -> Option<Amount<'a>> {
    let from = cur.toks.get(cur.at)?.from;
    let (known, kind) = match cur.next()? {
        Token::Number(n) => (Some((n.value, "")), Kind::Number),
        Token::Percent(n) => (Some((n.value, "%")), Kind::Percent),
        Token::Dimension(n, u) => {
            let (u, kind) = value::unit(u)?;
            let (u, by) = value::canonical(u);
            (Some((n.value * by, u)), kind)
        }
        Token::Function(f) if value::is_math(&f.to_ascii_lowercase()) => {
            cur.at -= 1;
            let (c, kind) = Calc::read(cur, Some(Kind::Length))?;
            let known = match c {
                Calc::Num(n, u) => Some((n, u)),
                _ => None,
            };
            (known, kind)
        }
        _ => return None,
    };
    let to = cur.toks.get(cur.at.checked_sub(1)?)?.to;
    Some(Amount {
        known,
        kind,
        text: &all[from..to],
    })
}
/// Where a length is on its way from or to one without end. The longest that
/// can be said stands for those.
fn without_end(from: f64, to: f64, t: f64) -> Option<f64> {
    const LONGEST: f64 = 33_554_400.0;
    let of = |n: f64, share: f64| (n.abs() >= LONGEST).then(|| (n * share).signum() * LONGEST);
    match (of(from, 1.0 - t), of(to, t)) {
        (None, None) | (Some(_), Some(_)) => None,
        (Some(_), None) if t == 1.0 => None,
        (one, other) => one.or(other),
    }
}
/// A sum of percent and pixels, which is what most come to.
fn part_and_px(t: &str) -> Option<[f64; 2]> {
    let toks = value::tokens(t);
    let (sum, _) = Calc::read(&mut Cur::new(&toks), Some(Kind::Length))?;
    let all = match sum {
        Calc::Sum(all) => all,
        one => vec![one],
    };
    let mut out = [0.0; 2];
    for c in all {
        match c {
            Calc::Num(n, "%") if n.is_finite() => out[0] += n,
            Calc::Num(n, "px") if n.is_finite() => out[1] += n,
            _ => return None,
        }
    }
    Some(out)
}
fn amounts(a: &Amount, b: &Amount, op: Op, whole: bool) -> Option<String> {
    if let (Some((m, u)), Some((n, v))) = (a.known, b.known) {
        if u == v {
            let sum = match op {
                Op::Mix(t) if u == "px" && t != 0.0 => without_end(m, n, t),
                _ => None,
            };
            let sum = sum.unwrap_or_else(|| op.numbers(m, n));
            let sum = if whole { (sum + 0.5).floor() } else { sum };
            return Some(value::dimension(sum, u));
        }
    }
    let is_length = |k: Kind| matches!(k, Kind::Length | Kind::Percent);
    if a.kind != b.kind && !(is_length(a.kind) && is_length(b.kind)) {
        return None;
    }
    let [x, y] = op.weights();
    let sides = |a: &Amount| match a.known {
        Some((n, "%")) => Some([n, 0.0]),
        Some((n, "px")) => Some([0.0, n]),
        Some(_) => None,
        None => part_and_px(a.text),
    };
    if let (Some(m), Some(n)) = (sides(a), sides(b)) {
        let [part, px] = [0, 1].map(|i| m[i] * x + n[i] * y);
        if px.abs() < 1e-9 {
            return Some(number(part) + "%");
        }
        let sign = if px < 0.0 { '-' } else { '+' };
        return Some(format!(
            "calc({}% {sign} {}px)",
            number(part),
            number(px.abs())
        ));
    }
    match (x, y) {
        (_, 0.0) => return Some(a.text.into()),
        (0.0, _) => return Some(b.text.into()),
        _ => {}
    }
    let sum = format!("calc(({}) * {x} + ({}) * {y})", a.text, b.text);
    let toks = value::tokens(&sum);
    let (c, _) = Calc::read(&mut Cur::new(&toks), Some(Kind::Length))?;
    Some(c.write())
}

#[cfg(test)]
mod tests {
    use super::{both, Op};

    fn mix(name: &str, a: &str, b: &str, t: f64) -> String {
        both(name, a, b, Op::Mix(t)).unwrap_or_else(|| "nothing".into())
    }
    #[test]
    fn matrices_are_stretched_before_they_are_slanted() {
        let of = |t| {
            mix(
                "transform",
                "matrix(1, 0, 0, 7, 0, 0)",
                "matrix(7, 0, 1, 1, 0, 0)",
                t,
            )
        };
        assert_eq!(of(0.5), "matrix(4, 0, 2, 4, 0, 0)");
        assert_eq!(of(2.0), "matrix(13, 0, -10, -5, 0, 0)");
        // All the way round is about no line at all.
        let turned = mix("rotate", "1 2 3 360deg", "0 1 0 100deg", 0.25);
        assert_eq!(turned, "0 1 0 25deg");
        let part = mix("object-view-box", "inset(10px)", "inset(20px)", 0.5);
        assert_eq!(part, "inset(15px)");
    }
    #[test]
    fn numbers_and_colors_have_others_between_them() {
        assert_eq!(mix("width", "10px", "20px", 0.25), "12.5px");
        assert_eq!(mix("width", "10px", "50%", 0.5), "calc(25% + 5px)");
        assert_eq!(mix("width", "10px", "auto", 0.5), "nothing");
        assert_eq!(mix("line-height", "10px", "2", 0.5), "nothing");
        assert_eq!(mix("z-index", "1", "4", 0.5), "3");
        assert_eq!(
            mix("color", "rgb(255, 0, 0)", "rgb(0, 0, 255)", 0.5),
            "rgb(128, 0, 128)"
        );
        assert_eq!(
            mix("border-top-left-radius", "10px", "20px 30px", 0.5),
            "15px 20px"
        );
        assert_eq!(mix("visibility", "hidden", "visible", 0.1), "visible");
        assert_eq!(mix("aspect-ratio", "4 / 1", "1 / 1", 0.5), "2 / 1");
        let sum = both("aspect-ratio", "2 / 1", "3 / 1", Op::Add);
        assert_eq!(sum.as_deref(), Some("6 / 1"));
        let to = "path(\"M 0 0 L 300 10\")";
        assert_eq!(
            mix("d", "path(\"M 0 0 L 100 10\")", to, 0.5),
            "path(\"M 0 0 L 200 10\")"
        );
        assert_eq!(both("stroke-dasharray", "5px", "1px", Op::Add), None);
    }
    #[test]
    fn lists_are_said_again_until_they_are_equally_long() {
        assert_eq!(
            mix("background-size", "10px 10px", "20px 20px, 30px 30px", 0.5),
            "15px 15px, 20px 20px"
        );
        assert_eq!(
            mix(
                "column-rule-width",
                "repeat(2, 2px)",
                "4px, 6px, repeat(auto, 1px)",
                0.5
            ),
            "nothing"
        );
        assert_eq!(
            mix(
                "column-rule-width",
                "2px, repeat(auto, 2px)",
                "4px, repeat(auto, 4px, 6px)",
                0.5
            ),
            "3px, repeat(auto, 3px, 4px)"
        );
        assert_eq!(
            mix("filter", "none", "blur(4px) opacity(0)", 0.5),
            "blur(2px) opacity(0.5)"
        );
        assert_eq!(
            mix(
                "box-shadow",
                "none",
                "rgb(0, 0, 0) 2px 2px 2px 0px inset",
                0.5
            ),
            "rgba(0, 0, 0, 0.5) 1px 1px 1px 0px inset"
        );
        assert_eq!(
            mix("clip-path", "inset(10px)", "inset(20px 0px round 4px)", 0.5),
            "inset(15px 5px round 2px)"
        );
    }
    #[test]
    fn one_value_is_put_behind_another_or_makes_it_more() {
        let add = |name: &str, a: &str, b: &str, op: Op| both(name, a, b, op).expect("a value");
        assert_eq!(add("width", "10px", "5%", Op::Add), "calc(5% + 10px)");
        assert_eq!(add("scale", "2", "3 1", Op::Add), "6 2 1");
        assert_eq!(add("scale", "2", "3 1", Op::Accumulate), "4 2 1");
        assert_eq!(
            add("filter", "blur(1px)", "blur(2px)", Op::Add),
            "blur(1px) blur(2px)"
        );
        assert_eq!(
            add("filter", "blur(1px)", "blur(2px)", Op::Accumulate),
            "blur(3px)"
        );
        assert_eq!(
            add("color", "rgb(100, 0, 0)", "rgb(50, 50, 50)", Op::Add),
            "rgb(150, 50, 50)"
        );
    }
}
