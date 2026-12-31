//! Numbers with units, and the arithmetic of `calc()` and its relatives.

use kobo_dom::token::{Num, Tok, Token};
use std::rc::Rc;

/// A place in a row of tokens. White space is left out of the row; where it
/// matters it shows as a gap between two tokens.
#[derive(Clone, Copy)]
pub struct Cur<'t, 'a> {
    pub toks: &'t [Tok<'a>],
    pub at: usize,
}
impl<'t, 'a> Cur<'t, 'a> {
    pub fn new(toks: &'t [Tok<'a>]) -> Cur<'t, 'a> {
        Cur { toks, at: 0 }
    }
    pub fn peek(&self) -> Option<&'t Token<'a>> {
        self.toks.get(self.at).map(|t| &t.t)
    }
    pub fn next(&mut self) -> Option<&'t Token<'a>> {
        let t = self.toks.get(self.at).map(|t| &t.t);
        self.at += usize::from(t.is_some());
        t
    }
    pub fn done(&self) -> bool {
        self.at >= self.toks.len()
    }
    /// The next word, in lower case, without going past it.
    pub fn word(&self) -> Option<String> {
        match self.peek() {
            Some(Token::Ident(s)) => Some(s.to_ascii_lowercase()),
            _ => None,
        }
    }
    pub fn take_word(&mut self, word: &str) -> bool {
        let is = self.peek().is_some_and(|t| t.is_ident(word));
        self.at += usize::from(is);
        is
    }
    pub fn take(&mut self, t: &Token) -> bool {
        let is = self.peek() == Some(t);
        self.at += usize::from(is);
        is
    }
    /// The name of the function that begins here, in lower case.
    pub fn function(&self) -> Option<String> {
        match self.peek() {
            Some(Token::Function(s)) => Some(s.to_ascii_lowercase()),
            _ => None,
        }
    }
    /// What is inside the bracket that opens here, going past all of it.
    pub fn enter(&mut self) -> Option<Cur<'t, 'a>> {
        self.peek()?.closer()?;
        let from = self.at + 1;
        let end = close_of(self.toks, self.at);
        self.at = (end + 1).min(self.toks.len());
        Some(Cur::new(&self.toks[from..end]))
    }
    /// Whether white space, or a comment, comes before the next token.
    fn gap(&self) -> bool {
        self.at > 0
            && self.at < self.toks.len()
            && self.toks[self.at - 1].to < self.toks[self.at].from
    }
}
/// Where the bracket that opens at `from` closes, or the end.
pub fn close_of(toks: &[Tok], from: usize) -> usize {
    let mut nest = Nest::default();
    for (i, t) in toks.iter().enumerate().skip(from) {
        nest.see(&t.t);
        if !nest.is_open() {
            return i;
        }
    }
    toks.len()
}
/// The brackets that are open. One is closed only by its own kind, and what
/// closes nothing counts for nothing.
#[derive(Default)]
pub struct Nest(Vec<char>);
impl Nest {
    pub fn see(&mut self, t: &Token) {
        match t {
            Token::Close(c) if self.0.last() == Some(c) => {
                self.0.pop();
            }
            t => self.0.extend(t.closer()),
        }
    }
    pub fn is_open(&self) -> bool {
        !self.0.is_empty()
    }
    pub fn depth(&self) -> usize {
        self.0.len()
    }
}
/// The tokens of a text without the white space.
pub fn tokens(s: &str) -> Vec<Tok<'_>> {
    let mut all = kobo_dom::token::all(s);
    all.retain(|t| t.t != Token::White);
    all
}

/// A number as CSS writes it: at most six digits behind the point.
pub fn number(n: f64) -> String {
    if n.is_nan() {
        return "NaN".into();
    }
    if n.is_infinite() {
        return if n > 0.0 { "infinity" } else { "-infinity" }.into();
    }
    // One that is larger has no such small parts, and would only lose of its own.
    let r = match n.abs() < 1e9 {
        true => (n * 1e6).round() / 1e6,
        false => n,
    };
    if r == 0.0 {
        return "0".into();
    }
    format!("{r}")
}
pub fn dimension(n: f64, unit: &str) -> String {
    if n.is_finite() {
        return number(n) + unit;
    }
    match unit {
        "" => format!("calc({})", number(n)),
        _ => format!("calc({} * 1{unit})", number(n)),
    }
}

/// What a dimension measures.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Number,
    Percent,
    Length,
    Angle,
    Time,
    Frequency,
    Resolution,
    Flex,
}
const UNITS: &[(&str, Kind)] = &[
    ("px", Kind::Length),
    ("em", Kind::Length),
    ("rem", Kind::Length),
    ("ex", Kind::Length),
    ("rex", Kind::Length),
    ("ch", Kind::Length),
    ("rch", Kind::Length),
    ("cap", Kind::Length),
    ("rcap", Kind::Length),
    ("ic", Kind::Length),
    ("ric", Kind::Length),
    ("lh", Kind::Length),
    ("rlh", Kind::Length),
    ("vw", Kind::Length),
    ("vh", Kind::Length),
    ("vi", Kind::Length),
    ("vb", Kind::Length),
    ("vmin", Kind::Length),
    ("vmax", Kind::Length),
    ("svw", Kind::Length),
    ("svh", Kind::Length),
    ("svi", Kind::Length),
    ("svb", Kind::Length),
    ("svmin", Kind::Length),
    ("svmax", Kind::Length),
    ("lvw", Kind::Length),
    ("lvh", Kind::Length),
    ("lvi", Kind::Length),
    ("lvb", Kind::Length),
    ("lvmin", Kind::Length),
    ("lvmax", Kind::Length),
    ("dvw", Kind::Length),
    ("dvh", Kind::Length),
    ("dvi", Kind::Length),
    ("dvb", Kind::Length),
    ("dvmin", Kind::Length),
    ("dvmax", Kind::Length),
    ("cqw", Kind::Length),
    ("cqh", Kind::Length),
    ("cqi", Kind::Length),
    ("cqb", Kind::Length),
    ("cqmin", Kind::Length),
    ("cqmax", Kind::Length),
    ("cm", Kind::Length),
    ("mm", Kind::Length),
    ("q", Kind::Length),
    ("in", Kind::Length),
    ("pt", Kind::Length),
    ("pc", Kind::Length),
    ("deg", Kind::Angle),
    ("grad", Kind::Angle),
    ("rad", Kind::Angle),
    ("turn", Kind::Angle),
    ("s", Kind::Time),
    ("ms", Kind::Time),
    ("hz", Kind::Frequency),
    ("khz", Kind::Frequency),
    ("dppx", Kind::Resolution),
    ("x", Kind::Resolution),
    ("dpi", Kind::Resolution),
    ("dpcm", Kind::Resolution),
    ("fr", Kind::Flex),
];
/// The unit in its usual spelling, with what it measures.
pub fn unit(name: &str) -> Option<(&'static str, Kind)> {
    let &unit = UNITS.iter().find(|u| u.0.eq_ignore_ascii_case(name))?;
    // Some lengths, such as a gradient's center, are resolved only at
    // paint time. Layout needs to know about them before it measures the
    // container, so it can refresh the inherited size on the first page.
    if unit.0.starts_with("cq") {
        SHARES.with(|s| s.set(true));
    }
    Some(unit)
}
/// The unit that all of its kind can be turned into, and how many of it one is.
pub fn canonical(unit: &'static str) -> (&'static str, f64) {
    match unit {
        "cm" => ("px", 96.0 / 2.54),
        "mm" => ("px", 96.0 / 25.4),
        "q" => ("px", 96.0 / 101.6),
        "in" => ("px", 96.0),
        "pt" => ("px", 96.0 / 72.0),
        "pc" => ("px", 16.0),
        "grad" => ("deg", 0.9),
        "rad" => ("deg", 180.0 / std::f64::consts::PI),
        "turn" => ("deg", 360.0),
        "ms" => ("s", 0.001),
        "khz" => ("hz", 1000.0),
        "x" => ("dppx", 1.0),
        "dpi" => ("dppx", 1.0 / 96.0),
        "dpcm" => ("dppx", 2.54 / 96.0),
        u => (u, 1.0),
    }
}

/// Shares of the size of a font that lengths are told in.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Letters {
    /// The height of small letters without anything above them.
    pub ex: f64,
    /// The width of a zero.
    pub ch: f64,
    /// The height of capitals.
    pub cap: f64,
}
impl Letters {
    /// What most fonts have, for when none is at hand.
    pub const USUAL: Letters = Letters {
        ex: 0.5,
        ch: 0.5,
        cap: 0.7,
    };
}
impl Default for Letters {
    fn default() -> Letters {
        Letters::USUAL
    }
}

/// What lengths that hang on something else come to.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Env {
    pub em: f64,
    pub rem: f64,
    /// The line height of the element and of the root.
    pub lh: f64,
    pub rlh: f64,
    pub width: f64,
    pub height: f64,
    /// How large some letters are, in the font of the element and in that of
    /// the root.
    pub letters: Letters,
    pub root_letters: Letters,
    /// The container that `cqw` and `cqh` are shares of: the window, where
    /// there is none.
    pub around: [f64; 2],
    /// Whether lines run from top to bottom.
    pub vertical: bool,
}
thread_local! {
    /// Whether a length was ever told in shares of a container.
    static SHARES: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Whether one was told in the size of letters.
    static LETTERS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}
/// Whether a container of another size may mean other lengths in it.
pub fn has_shares_of_containers() -> bool {
    SHARES.with(std::cell::Cell::get)
}
/// Whether a font that measures otherwise may mean other lengths.
pub fn has_shares_of_letters() -> bool {
    LETTERS.with(std::cell::Cell::get)
}
impl Env {
    fn letters(&self) -> Letters {
        LETTERS.with(|s| s.set(true));
        self.letters
    }
    fn root_letters(&self) -> Letters {
        LETTERS.with(|s| s.set(true));
        self.root_letters
    }
    /// Pixels in one of a unit of length.
    pub fn px(&self, unit: &str) -> Option<f64> {
        let (mut w, mut h) = (self.width / 100.0, self.height / 100.0);
        if unit.starts_with("cq") {
            SHARES.with(|s| s.set(true));
            [w, h] = self.around.map(|x| x / 100.0);
        }
        let (i, b) = if self.vertical { (h, w) } else { (w, h) };
        Some(match unit {
            "px" => 1.0,
            "em" => self.em,
            "rem" => self.rem,
            "ex" => self.em * self.letters().ex,
            "ch" => self.em * self.letters().ch,
            "cap" => self.em * self.letters().cap,
            "rex" => self.rem * self.root_letters().ex,
            "rch" => self.rem * self.root_letters().ch,
            "rcap" => self.rem * self.root_letters().cap,
            "ic" => self.em,
            "ric" => self.rem,
            "lh" => self.lh,
            "rlh" => self.rlh,
            "vw" | "svw" | "lvw" | "dvw" | "cqw" => w,
            "vh" | "svh" | "lvh" | "dvh" | "cqh" => h,
            "vi" | "svi" | "lvi" | "dvi" | "cqi" => i,
            "vb" | "svb" | "lvb" | "dvb" | "cqb" => b,
            "vmin" | "svmin" | "lvmin" | "dvmin" | "cqmin" => w.min(h),
            "vmax" | "svmax" | "lvmax" | "dvmax" | "cqmax" => w.max(h),
            _ => return None,
        })
    }
}

// ---- Arithmetic ----

#[derive(Clone, PartialEq, Debug)]
pub enum Calc {
    /// A number with its unit: `""` for none and `"%"` for a percentage.
    Num(f64, &'static str),
    Sum(Vec<Calc>),
    Product(Vec<Calc>),
    Invert(Box<Calc>),
    Func(&'static str, Vec<Calc>),
    /// A word in the place of an argument, as in `clamp(none, 1px, 2px)`.
    Word(&'static str),
    /// The place of an element among its siblings, one of [`COUNTS`], or a part
    /// of another color, one of [`COLOR_PARTS`].
    Count(&'static str),
    /// A length that hangs on another box, `anchor()` or `anchor-size()`. It is
    /// known when everything is laid out.
    Far(Rc<str>),
}
/// Powers of each kind, for telling whether a sum adds up.
type Type = [i8; 7];

fn slot(kind: Kind) -> Option<usize> {
    Some(match kind {
        Kind::Number => return None,
        Kind::Percent => 0,
        Kind::Length => 1,
        Kind::Angle => 2,
        Kind::Time => 3,
        Kind::Frequency => 4,
        Kind::Resolution => 5,
        Kind::Flex => 6,
    })
}
/// The functions of arithmetic, by the name in lower case.
pub fn is_math(name: &str) -> bool {
    MATH.contains(&name) || matches!(name, "calc" | "-webkit-calc") || COUNTS.contains(&name)
}
/// Numbers that hang on where an element stands among others.
pub const COUNTS: [&str; 2] = ["sibling-index", "sibling-count"];
/// What the parts of a color are called where another is made from it. In sums
/// they are only read with [`PART`] before them, which no page can write.
pub const COLOR_PARTS: [&str; 13] = [
    "r", "g", "b", "h", "s", "l", "w", "a", "c", "x", "y", "z", "alpha",
];
pub const PART: char = '\0';
/// How far a sum goes that has no end.
pub const MOST: f64 = 33_554_400.0;
const MATH: &[&str] = &[
    "min", "max", "clamp", "round", "mod", "rem", "sin", "cos", "tan", "asin", "acos", "atan",
    "atan2", "pow", "sqrt", "hypot", "log", "exp", "abs", "sign", "progress",
];

impl Calc {
    /// Reads the function that begins here. `percent` is what a percentage
    /// stands for, if it may mix with other things.
    pub fn read(cur: &mut Cur, percent: Option<Kind>) -> Option<(Calc, Kind)> {
        let name = cur.function()?;
        if !is_math(&name) && !is_far(&name) {
            return None;
        }
        let c = function(cur, percent, 0)?;
        let kind = c.one_kind(percent)?;
        Some((c.reduce(percent.is_none()), kind))
    }
    /// Reads a sum that stands there without a function around it.
    pub(super) fn read_sum(cur: &mut Cur, percent: Option<Kind>) -> Option<(Calc, Kind)> {
        let c = sum(cur, percent, 0)?;
        let kind = c.one_kind(percent)?;
        Some((c.reduce(percent.is_none()), kind))
    }
    fn one_kind(&self, percent: Option<Kind>) -> Option<Kind> {
        let t = self.kind(percent)?;
        let mut used = t.iter().enumerate().filter(|x| *x.1 != 0);
        Some(match (used.next(), used.next()) {
            (None, _) => Kind::Number,
            (Some((i, 1)), None) => [
                Kind::Percent,
                Kind::Length,
                Kind::Angle,
                Kind::Time,
                Kind::Frequency,
                Kind::Resolution,
                Kind::Flex,
            ][i],
            _ => return None,
        })
    }
    fn kind(&self, percent: Option<Kind>) -> Option<Type> {
        match self {
            Calc::Num(_, "") | Calc::Word(_) | Calc::Count(_) => Some([0; 7]),
            Calc::Far(_) => Some([0, 1, 0, 0, 0, 0, 0]),
            Calc::Num(_, u) => {
                let k = if *u == "%" {
                    percent.unwrap_or(Kind::Percent)
                } else {
                    unit(u)?.1
                };
                let mut t = [0; 7];
                if let Some(i) = slot(k) {
                    t[i] = 1;
                }
                Some(t)
            }
            Calc::Sum(all) => same_kind(all, percent),
            Calc::Product(all) => all.iter().try_fold([0; 7], |mut t, c| {
                for (a, b) in t.iter_mut().zip(c.kind(percent)?) {
                    *a += b;
                }
                Some(t)
            }),
            Calc::Invert(c) => c.kind(percent).map(|t| t.map(|x| -x)),
            Calc::Func(name, all) => match *name {
                "sin" | "cos" | "tan" => {
                    let t = all[0].kind(percent)?;
                    (t == [0; 7] || t == [0, 0, 1, 0, 0, 0, 0]).then_some([0; 7])
                }
                "asin" | "acos" | "atan" => {
                    (all[0].kind(percent)? == [0; 7]).then_some([0, 0, 1, 0, 0, 0, 0])
                }
                "atan2" => same_kind(all, percent).map(|_| [0, 0, 1, 0, 0, 0, 0]),
                "pow" | "sqrt" | "log" | "exp" => all
                    .iter()
                    .all(|c| c.kind(percent) == Some([0; 7]))
                    .then_some([0; 7]),
                "sign" => all[0].kind(percent).map(|_| [0; 7]),
                "progress" => {
                    let t = same_kind(all, percent)?;
                    let sum: i8 = t.iter().sum();
                    // Of one kind, and not of a power of it.
                    let is_one = t == [0; 7] || (sum == 1 && t.contains(&1));
                    (is_one && t.iter().all(|p| *p >= 0)).then_some([0; 7])
                }
                _ => same_kind(all, percent),
            },
        }
    }

    /// The same with everything worked out that can be without knowing more.
    #[must_use]
    pub fn simplify(self) -> Calc {
        self.reduce(false)
    }
    /// `shares` says that percentages are as good as numbers. Otherwise what
    /// they are shares of may be below zero, which turns the least of them
    /// into the largest.
    fn reduce(self, shares: bool) -> Calc {
        match self {
            Calc::Num(n, u) => {
                let (u, by) = canonical(u);
                Calc::Num(n * by, u)
            }
            Calc::Word(_) | Calc::Far(_) | Calc::Count(_) => self,
            Calc::Sum(all) => {
                let mut out: Vec<Calc> = Vec::new();
                let mut work: Vec<Calc> = all.into_iter().rev().collect();
                while let Some(c) = work.pop() {
                    match c.reduce(shares) {
                        Calc::Sum(inner) => work.extend(inner.into_iter().rev()),
                        Calc::Num(n, u) => {
                            let same = out.iter_mut().find_map(|x| match x {
                                Calc::Num(m, v) if *v == u => Some(m),
                                _ => None,
                            });
                            match same {
                                Some(m) => *m += n,
                                None => out.push(Calc::Num(n, u)),
                            }
                        }
                        // The same units many times over add up as one does.
                        Calc::Product(p) if is_of_units(&p) => {
                            let same = out.iter_mut().find_map(|x| match x {
                                Calc::Product(o) if is_of_units(o) && o[1..] == p[1..] => {
                                    Some(&mut o[0])
                                }
                                _ => None,
                            });
                            match (same, &p[0]) {
                                (Some(Calc::Num(m, _)), Calc::Num(n, _)) => *m += n,
                                _ => out.push(Calc::Product(p)),
                            }
                        }
                        c => out.push(c),
                    }
                }
                if out.len() == 1 {
                    return out.remove(0);
                }
                Calc::Sum(out)
            }
            Calc::Product(all) => {
                let mut n = 1.0;
                let mut out = Vec::new();
                let mut work: Vec<Calc> = all.into_iter().rev().collect();
                while let Some(c) = work.pop() {
                    match c.reduce(shares) {
                        Calc::Product(inner) => work.extend(inner.into_iter().rev()),
                        Calc::Num(m, "") => n *= m,
                        c => out.push(c),
                    }
                }
                // Units above and below the line cancel out.
                let mut i = 0;
                while i < out.len() {
                    if let Calc::Invert(b) = &out[i] {
                        if let Calc::Num(m, u) = **b {
                            let above = out
                                .iter()
                                .position(|c| matches!(c, Calc::Num(_, v) if *v == u));
                            if let Some(j) = above {
                                if let Calc::Num(k, _) = out[j] {
                                    n *= k / m;
                                }
                                out.remove(i.max(j));
                                out.remove(i.min(j));
                                i = 0;
                                continue;
                            }
                        }
                    }
                    i += 1;
                }
                if out.is_empty() {
                    return Calc::Num(n, "");
                }
                if out.len() == 1 {
                    match &mut out[0] {
                        Calc::Num(m, u) => return Calc::Num(*m * n, u),
                        Calc::Sum(inner) if inner.iter().all(|c| matches!(c, Calc::Num(..))) => {
                            for c in inner.iter_mut() {
                                if let Calc::Num(m, _) = c {
                                    *m *= n;
                                }
                            }
                            return out.remove(0);
                        }
                        _ if n == 1.0 => return out.remove(0),
                        _ => {}
                    }
                }
                if let Some(out) = of_units(n, &out) {
                    return Calc::Product(out);
                }
                let is_num = |c: &Calc| matches!(c, Calc::Num(..));
                match out.iter().position(is_num) {
                    // One unit takes all the numbers there are.
                    Some(i) if out.iter().filter(|c| is_num(c)).count() == 1 => {
                        if let Calc::Num(m, u) = out.remove(i) {
                            out.insert(0, Calc::Num(m * n, u));
                        }
                    }
                    _ if n != 1.0 => out.insert(0, Calc::Num(n, "")),
                    _ => {}
                }
                Calc::Product(out)
            }
            Calc::Invert(c) => match c.reduce(shares) {
                Calc::Num(n, "") => Calc::Num(1.0 / n, ""),
                Calc::Invert(c) => *c,
                c => Calc::Invert(Box::new(c)),
            },
            Calc::Func(name, all) => {
                let all: Vec<Calc> = all.into_iter().map(|c| c.reduce(shares)).collect();
                match &all[..] {
                    [one] if matches!(name, "min" | "max") => one.clone(),
                    _ => work_out(name, &all, shares).unwrap_or(Calc::Func(name, all)),
                }
            }
        }
    }
    /// With every length in pixels.
    #[must_use]
    pub fn resolve(self, env: &Env) -> Calc {
        let one = |c: Calc| match c {
            Calc::Num(n, u) => match env.px(u) {
                Some(px) => Calc::Num(n * px, "px"),
                None => Calc::Num(n, u),
            },
            c => c,
        };
        self.each(&one).simplify()
    }
    /// The same with something else for each part that has none within it.
    pub(super) fn each(self, f: &dyn Fn(Calc) -> Calc) -> Calc {
        let all = |v: Vec<Calc>| v.into_iter().map(|c| c.each(f)).collect();
        match self {
            Calc::Sum(v) => Calc::Sum(all(v)),
            Calc::Product(v) => Calc::Product(all(v)),
            Calc::Invert(c) => Calc::Invert(Box::new(c.each(f))),
            Calc::Func(n, v) => Calc::Func(n, all(v)),
            c => f(c),
        }
    }
    /// How many such parts are like that.
    pub(super) fn count(&self, f: &dyn Fn(&Calc) -> bool) -> usize {
        match self {
            Calc::Sum(v) | Calc::Product(v) | Calc::Func(_, v) => {
                v.iter().map(|c| c.count(f)).sum()
            }
            Calc::Invert(c) => c.count(f),
            c => usize::from(f(c)),
        }
    }
    pub fn has(&self, f: &dyn Fn(&Calc) -> bool) -> bool {
        self.count(f) > 0
    }

    /// As it stands in a value: within `calc()` unless it is a function.
    pub fn write(&self) -> String {
        match self {
            Calc::Func(..) | Calc::Count(_) | Calc::Far(_) => self.inner(false),
            Calc::Num(n, u) if !n.is_finite() && !u.is_empty() => {
                format!("calc({} * 1{u})", number(*n))
            }
            _ => format!("calc({})", self.inner(true)),
        }
    }
    pub(super) fn inner(&self, top: bool) -> String {
        match self {
            Calc::Num(n, u) if !n.is_finite() && !u.is_empty() => {
                format!("({} * 1{u})", number(*n))
            }
            Calc::Num(n, "") if !n.is_finite() => number(*n),
            Calc::Num(n, u) => dimension(*n, u),
            Calc::Word(w) => (*w).into(),
            Calc::Count(f) if COUNTS.contains(f) => format!("{f}()"),
            Calc::Count(f) => (*f).into(),
            Calc::Far(t) => t.to_string(),
            Calc::Func(name, all) => {
                let mut args: Vec<String> = all.iter().map(|c| c.inner(true)).collect();
                // The way of rounding that goes without saying.
                if *name == "round" && all[0] == Calc::Word("nearest") {
                    args.remove(0);
                }
                if all[0] == Calc::Word("no-clamp") {
                    let word = args.remove(0);
                    args[0] = format!("{word} {}", args[0]);
                }
                format!("{name}({})", args.join(", "))
            }
            Calc::Sum(all) => {
                let mut all: Vec<&Calc> = all.iter().collect();
                // Numbers, percentages, then units by the alphabet.
                all.sort_by_key(|c| match c {
                    Calc::Num(_, "") => (0, ""),
                    Calc::Num(_, "%") => (1, ""),
                    Calc::Num(_, u) => (2, *u),
                    _ => (3, ""),
                });
                let mut out = String::new();
                for (i, c) in all.into_iter().enumerate() {
                    match c {
                        Calc::Num(n, u) if i > 0 && *n < 0.0 && n.is_finite() => {
                            out.push_str(" - ");
                            out.push_str(&dimension(-n, u));
                        }
                        Calc::Product(p)
                            if i > 0 && matches!(p[0], Calc::Num(n, "") if n < 0.0) =>
                        {
                            out.push_str(" - ");
                            let mut p = p.clone();
                            if let Calc::Num(n, "") = p[0] {
                                p[0] = Calc::Num(-n, "");
                            }
                            out.push_str(&Calc::Product(p).simplify().inner(false));
                        }
                        c => {
                            out.push_str(if i > 0 { " + " } else { "" });
                            out.push_str(&c.inner(false));
                        }
                    }
                }
                if top {
                    out
                } else {
                    format!("({out})")
                }
            }
            Calc::Product(all) => {
                let mut out = String::new();
                for (i, c) in all.iter().enumerate() {
                    match c {
                        Calc::Invert(c) if i > 0 => {
                            out.push_str(" / ");
                            out.push_str(&c.inner(false));
                        }
                        c => {
                            out.push_str(if i > 0 { " * " } else { "" });
                            out.push_str(&c.inner(false));
                        }
                    }
                }
                if top {
                    out
                } else {
                    format!("({out})")
                }
            }
            Calc::Invert(c) => {
                let s = format!("1 / {}", c.inner(false));
                if top {
                    s
                } else {
                    format!("({s})")
                }
            }
        }
    }
}

fn same_kind(all: &[Calc], percent: Option<Kind>) -> Option<Type> {
    let mut out = None;
    for c in all {
        if matches!(c, Calc::Word(_)) {
            continue;
        }
        let t = c.kind(percent)?;
        if *out.get_or_insert(t) != t {
            return None;
        }
    }
    out
}
/// Whether these are a number and at least two units.
fn is_of_units(all: &[Calc]) -> bool {
    all.len() > 2
        && matches!(all[0], Calc::Num(_, ""))
        && all[1..].iter().all(|c| match c {
            Calc::Num(n, u) => *n == 1.0 && !u.is_empty(),
            Calc::Invert(c) => matches!(**c, Calc::Num(n, _) if n == 1.0),
            _ => false,
        })
}
/// One number and one of each unit there is, `None` where there is something
/// else among them or only one unit.
fn of_units(mut n: f64, all: &[Calc]) -> Option<Vec<Calc>> {
    let mut out = vec![Calc::Num(n, "")];
    for c in all {
        match c {
            Calc::Num(m, u) => {
                n *= m;
                out.push(Calc::Num(1.0, u));
            }
            Calc::Invert(c) => {
                let Calc::Num(m, u) = **c else { return None };
                n /= m;
                out.push(Calc::Invert(Box::new(Calc::Num(1.0, u))));
            }
            _ => return None,
        }
    }
    let unit = |c: &Calc| match c {
        Calc::Num(_, u) => (0, *u),
        Calc::Invert(c) => match **c {
            Calc::Num(_, u) => (1, u),
            _ => (1, ""),
        },
        _ => (0, ""),
    };
    out[0] = Calc::Num(n, "");
    out[1..].sort_by_key(unit);
    (out.len() > 2).then_some(out)
}
fn work_out(name: &'static str, all: &[Calc], shares: bool) -> Option<Calc> {
    let nums: Vec<(f64, &'static str)> = all
        .iter()
        .filter_map(|c| match c {
            Calc::Num(n, u) => Some((*n, *u)),
            _ => None,
        })
        .collect();
    let words = all.iter().filter(|c| matches!(c, Calc::Word(_))).count();
    if nums.len() + words != all.len() || nums.is_empty() {
        return None;
    }
    let u = nums[0].1;
    let same = nums.iter().all(|n| n.1 == u);
    // What a percentage is of may be below zero, which turns these around.
    let known = same && (shares || u != "%");
    let n = |i: usize| nums[i].0;
    let radians = |i: usize| {
        if nums[i].1 == "deg" {
            nums[i].0.to_radians()
        } else {
            nums[i].0
        }
    };
    let plain = |x: f64| Some(Calc::Num(x, ""));
    let like = |x: f64| Some(Calc::Num(x, u));
    let degrees = |x: f64| Some(Calc::Num(x.to_degrees(), "deg"));
    let nan = nums.iter().any(|n| n.0.is_nan());
    match name {
        "min" | "max" | "clamp" | "hypot" | "abs" | "round" | "mod" | "rem" if !known => None,
        "min" if nan => like(f64::NAN),
        "max" if nan => like(f64::NAN),
        "min" => like(nums.iter().fold(f64::INFINITY, |a, b| a.min(b.0))),
        "max" => like(nums.iter().fold(f64::NEG_INFINITY, |a, b| a.max(b.0))),
        "clamp" => {
            let bound = |c: &Calc, none: f64| match c {
                Calc::Num(n, _) => *n,
                _ => none,
            };
            let (low, high) = (
                bound(&all[0], f64::NEG_INFINITY),
                bound(&all[2], f64::INFINITY),
            );
            let mid = bound(&all[1], 0.0);
            if nan {
                return like(f64::NAN);
            }
            like(mid.min(high).max(low))
        }
        "round" => {
            let Calc::Word(how) = all[0] else { return None };
            let (a, b) = (n(0), if nums.len() > 1 { n(1) } else { 1.0 });
            if b == 0.0 || a.is_nan() || b.is_nan() || (a.is_infinite() && b.is_infinite()) {
                return like(f64::NAN);
            }
            if a.is_infinite() {
                return like(a);
            }
            if b.is_infinite() {
                return like(match how {
                    "up" if a > 0.0 => f64::INFINITY,
                    "down" if a < 0.0 => f64::NEG_INFINITY,
                    _ => 0.0_f64.copysign(a),
                });
            }
            let b = b.abs();
            let q = a / b;
            like(
                b * match how {
                    "up" => q.ceil(),
                    "down" => q.floor(),
                    "to-zero" => q.trunc(),
                    _ => (q + 0.5).floor(),
                },
            )
        }
        "mod" | "rem" => {
            let (a, b) = (n(0), n(1));
            if b.is_infinite() && a.is_finite() {
                let turns = name == "mod" && (a < 0.0) != (b < 0.0) && a != 0.0;
                return like(if turns { f64::NAN } else { a });
            }
            like(if name == "rem" {
                a % b
            } else {
                a - b * (a / b).floor()
            })
        }
        // How far the first is on the way from the second to the third.
        "progress" if same => {
            let (at, from, to) = (n(0), n(1), n(2));
            let goes_on = words == 1;
            let far = if from != to {
                (at - from) / (to - from)
            } else if at == from || !goes_on {
                0.0
            } else {
                f64::INFINITY.copysign(at - from)
            };
            // Clamping would hide what is no number.
            plain(match goes_on || far.is_nan() {
                true => far,
                false => far.clamp(0.0, 1.0),
            })
        }
        "hypot" => like(nums.iter().map(|n| n.0 * n.0).sum::<f64>().sqrt()),
        "abs" if known => like(n(0).abs()),
        "sign" if known => plain(if n(0) == 0.0 { n(0) } else { n(0).signum() }),
        "sin" => plain(tidy(radians(0).sin())),
        "cos" => plain(tidy(radians(0).cos())),
        "tan" => plain(tidy(radians(0).tan())),
        "asin" => degrees(n(0).asin()),
        "acos" => degrees(n(0).acos()),
        "atan" => degrees(n(0).atan()),
        "atan2" if same => degrees(n(0).atan2(n(1))),
        "pow" => plain(n(0).powf(n(1))),
        "sqrt" => plain(n(0).sqrt()),
        "exp" => plain(n(0).exp()),
        // Nothing is a power of one, and nothing below zero is less than that.
        "log" => plain(if nums.len() > 1 {
            match n(1) == 1.0 {
                true => f64::NAN,
                false => n(0).ln() / n(1).ln() + 0.0,
            }
        } else {
            n(0).ln()
        }),
        _ => None,
    }
}
/// Takes away what is only left because half a turn is not exact.
fn tidy(x: f64) -> f64 {
    let r = (x * 1e12).round() / 1e12;
    if r.abs() > 1e10 {
        return f64::INFINITY.copysign(x);
    }
    r
}

/// Brackets deeper than this are not arithmetic any more.
pub(super) const DEEP: usize = 64;

const FAR_SIZES: [&str; 6] = [
    "width",
    "height",
    "block",
    "inline",
    "self-block",
    "self-inline",
];
const FAR_SIDES: [&str; 11] = [
    "inside",
    "outside",
    "left",
    "right",
    "top",
    "bottom",
    "start",
    "end",
    "self-start",
    "self-end",
    "center",
];
/// `anchor()` and `anchor-size()`: whose side or size it is, which of them, and
/// after a comma what is taken if there is none. The name comes first in what is
/// written.
fn far_off(name: &str, inner: &mut Cur) -> Option<Calc> {
    let is_size = name == "anchor-size";
    let (mut whose, mut which) = (None, None);
    while !inner.done() && inner.peek() != Some(&Token::Comma) {
        match inner.peek()? {
            Token::Ident(s) if s.starts_with("--") && whose.is_none() => {
                whose = Some(super::grammar::escaped(s));
                inner.at += 1;
            }
            Token::Ident(s) if which.is_none() => {
                let all = if is_size { &FAR_SIZES[..] } else { &FAR_SIDES };
                let known = all.iter().find(|w| s.eq_ignore_ascii_case(w))?;
                which = Some((*known).to_string());
                inner.at += 1;
            }
            _ if is_size && whose.is_none() && which.is_none() => break,
            _ if which.is_none() && !is_size => {
                which = Some(numeric(inner, &[Kind::Percent], None, false)?);
            }
            _ => return None,
        }
    }
    if which.is_none() && !is_size {
        return None;
    }
    let mut out: Vec<String> = whose.into_iter().chain(which).collect();
    out = vec![out.join(" ")];
    // What it is without such a box may stand alone.
    let is_alone = is_size && out[0].is_empty() && !inner.done();
    if is_alone {
        out.clear();
    }
    if is_alone || inner.take(&Token::Comma) {
        out.push(numeric(inner, &[Kind::Length, Kind::Percent], None, false)?);
    }
    let text = format!("{name}({})", out.join(", "));
    inner.done().then(|| Calc::Far(text.into()))
}
/// Whether a function is one of those that hang on another box.
pub fn is_far(name: &str) -> bool {
    ["anchor", "anchor-size"]
        .iter()
        .any(|n| name.eq_ignore_ascii_case(n))
}

fn function(cur: &mut Cur, percent: Option<Kind>, depth: usize) -> Option<Calc> {
    if depth > DEEP {
        return None;
    }
    let name = cur.function()?;
    let mut inner = cur.enter()?;
    if matches!(&*name, "calc" | "-webkit-calc") {
        let c = sum(&mut inner, percent, depth + 1)?;
        return inner.done().then_some(c);
    }
    if matches!(&*name, "anchor" | "anchor-size") && percent == Some(Kind::Length) {
        return far_off(&name, &mut inner);
    }
    if let Some(c) = COUNTS.iter().find(|c| **c == name) {
        return inner.done().then_some(Calc::Count(c));
    }
    let name = *MATH.iter().find(|m| **m == name)?;
    let mut args = Vec::new();
    if name == "round" {
        let how = ["nearest", "up", "down", "to-zero"]
            .into_iter()
            .find(|w| inner.take_word(w));
        if how.is_some() && !inner.take(&Token::Comma) {
            return None;
        }
        args.push(Calc::Word(how.unwrap_or("nearest")));
    }
    if name == "progress" && inner.take_word("no-clamp") {
        args.push(Calc::Word("no-clamp"));
    }
    loop {
        if name == "clamp" && inner.take_word("none") {
            args.push(Calc::Word("none"));
        } else {
            args.push(sum(&mut inner, percent, depth + 1)?);
        }
        if inner.done() {
            break;
        }
        if !inner.take(&Token::Comma) {
            return None;
        }
    }
    let good = match name {
        "min" | "max" | "hypot" => true,
        "clamp" => args.len() == 3 && !matches!(args[1], Calc::Word(_)),
        "round" => args.len() == 3 || (args.len() == 2 && args[1].kind(percent) == Some([0; 7])),
        "mod" | "rem" | "atan2" | "pow" => args.len() == 2,
        "log" => args.len() <= 2,
        "progress" => args.len() == 3 + usize::from(matches!(args[0], Calc::Word(_))),
        _ => args.len() == 1,
    };
    good.then_some(Calc::Func(name, args))
}
fn sum(cur: &mut Cur, percent: Option<Kind>, depth: usize) -> Option<Calc> {
    let mut all = vec![product(cur, percent, depth)?];
    while let Some(Token::Delim(c @ ('+' | '-'))) = cur.peek() {
        // `1px +2px` is two values; the sign wants white space on both sides.
        let before = cur.gap();
        cur.at += 1;
        if !before || !cur.gap() {
            return None;
        }
        let next = product(cur, percent, depth)?;
        all.push(if *c == '+' {
            next
        } else {
            Calc::Product(vec![Calc::Num(-1.0, ""), next])
        });
    }
    Some(if all.len() == 1 {
        all.remove(0)
    } else {
        Calc::Sum(all)
    })
}
fn product(cur: &mut Cur, percent: Option<Kind>, depth: usize) -> Option<Calc> {
    let mut all = vec![atom(cur, percent, depth)?];
    while let Some(Token::Delim(c @ ('*' | '/'))) = cur.peek() {
        cur.at += 1;
        let next = atom(cur, percent, depth)?;
        all.push(if *c == '*' {
            next
        } else {
            Calc::Invert(Box::new(next))
        });
    }
    Some(if all.len() == 1 {
        all.remove(0)
    } else {
        Calc::Product(all)
    })
}
fn atom(cur: &mut Cur, percent: Option<Kind>, depth: usize) -> Option<Calc> {
    if depth > DEEP {
        return None;
    }
    let n = |n: &Num, u| Some(Calc::Num(n.value, u));
    let out = match cur.peek()? {
        Token::Number(x) => n(x, ""),
        Token::Percent(x) => n(x, "%"),
        Token::Dimension(x, u) => n(x, unit(u)?.0),
        // What a sum in `calc-size()` goes by.
        Token::Ident(s) if **s == *super::sized::SIZE => Some(Calc::Far("size".into())),
        Token::Ident(s) if s.starts_with(PART) => {
            let known = |p: &&&str| s[1..].eq_ignore_ascii_case(p);
            Some(Calc::Count(COLOR_PARTS.iter().find(known)?))
        }
        Token::Ident(s) => {
            let x = match &*s.to_ascii_lowercase() {
                "e" => std::f64::consts::E,
                "pi" => std::f64::consts::PI,
                "infinity" => f64::INFINITY,
                "-infinity" => f64::NEG_INFINITY,
                "nan" => f64::NAN,
                _ => return None,
            };
            Some(Calc::Num(x, ""))
        }
        Token::Open('(') => {
            let mut inner = cur.enter()?;
            let c = sum(&mut inner, percent, depth + 1)?;
            return inner.done().then_some(c);
        }
        Token::Function(_) => return function(cur, percent, depth + 1),
        _ => None,
    };
    cur.at += 1;
    out
}

/// A number, percentage or dimension of one of these kinds, as text. `low` is
/// the least that is allowed.
pub fn numeric(cur: &mut Cur, kinds: &[Kind], low: Option<f64>, int: bool) -> Option<String> {
    let has = |k: Kind| kinds.contains(&k);
    let fits = |n: f64| low.is_none_or(|l| n >= l);
    let out = match cur.peek()? {
        Token::Number(n) if has(Kind::Number) && (!int || n.int) => {
            // Pages put things on top with numbers of any length. All browsers
            // stop at the same one.
            let shown = if int {
                n.value.clamp(f64::from(i32::MIN), f64::from(i32::MAX))
            } else {
                n.value
            };
            fits(n.value).then(|| number(shown))?
        }
        // Zero needs no unit, but only where a number means nothing else.
        Token::Number(n) if n.value == 0.0 && has(Kind::Length) && !has(Kind::Number) => {
            "0px".into()
        }
        Token::Percent(n) if has(Kind::Percent) => {
            fits(n.value).then(|| dimension(n.value, "%"))?
        }
        Token::Dimension(n, u) => {
            let (u, k) = unit(u)?;
            if !has(k) || !fits(n.value) {
                return None;
            }
            dimension(n.value, u)
        }
        Token::Function(_) => {
            let mixed = [Kind::Length, Kind::Angle, Kind::Time, Kind::Frequency]
                .into_iter()
                .find(|&k| has(k))
                .filter(|_| has(Kind::Percent));
            let from = cur.at;
            let is_alone = cur.function().is_some_and(|f| COUNTS.contains(&&*f));
            let read = Calc::read(cur, mixed);
            // Where no percentage may stand there is none in arithmetic either.
            // Some come to a number by themselves, so that nothing is left of them.
            let is_share = |t: &Tok| matches!(t.t, Token::Percent(_));
            let is_sound = mixed.is_some()
                || has(Kind::Percent)
                || !cur.toks[from..cur.at.max(from)].iter().any(is_share);
            let Some((c, _)) = read.filter(|r| has(r.1) && is_sound) else {
                cur.at = from;
                return None;
            };
            // What is out of range, or no whole number, is put right when the
            // value is worked out.
            return Some(match is_alone {
                true => c.inner(true),
                false => c.write(),
            });
        }
        _ => return None,
    };
    cur.at += 1;
    Some(out)
}

/// The number, unit and all, that a text holds and nothing else.
pub fn single(s: &str) -> Option<(f64, String)> {
    // Most lengths are one token. Stop at a second value instead of
    // storing the entire expression just to find out it needs parsing.
    // Count whitespace towards the same limit as token::all.
    use kobo_dom::token::{Tokenizer, MOST as TOKEN_LIMIT};
    let mut first = None;
    for (index, token) in Tokenizer::new(s).enumerate() {
        if index >= TOKEN_LIMIT {
            return None;
        }
        match token.t {
            Token::White => {}
            Token::Number(_) | Token::Percent(_) | Token::Dimension(..) if first.is_none() => {
                first = Some(token.t);
            }
            _ => return None,
        }
    }
    Some(match first? {
        Token::Number(n) => (n.value, String::new()),
        Token::Percent(n) => (n.value, "%".into()),
        Token::Dimension(n, u) => (n.value, u.to_ascii_lowercase()),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn length(s: &str) -> Option<String> {
        let toks = tokens(s);
        let mut cur = Cur::new(&toks);
        let out = numeric(&mut cur, &[Kind::Length, Kind::Percent], None, false)?;
        cur.done().then_some(out)
    }

    #[test]
    fn single_numbers_follow_the_css_tokenizer() {
        for (text, expected) in [
            (" /**/ -2.5E+2PX /**/ ", Some((-250.0, "px"))),
            (r"12p\78 ", Some((12.0, "px"))),
            ("+0.25", Some((0.25, ""))),
            ("15%/**/", Some((15.0, "%"))),
            ("", None),
            (" /**/ ", None),
            ("5 px", None),
            ("12/**/px", None),
            ("2px + 3px", None),
            ("1% /**/ 2%", None),
            ("calc(1px + 2%)", None),
        ] {
            assert_eq!(
                single(text),
                expected.map(|(n, u)| (n, u.to_owned())),
                "{text}"
            );
        }
    }

    #[test]
    fn single_counts_whitespace_across_comments_towards_the_token_limit() {
        let mut text = "1px".to_owned();
        text.push_str(&" /**/".repeat(kobo_dom::token::MOST - 1));
        assert_eq!(single(&text), Some((1.0, "px".into())));
        text.push(' ');
        assert_eq!(single(&text), None);
    }

    #[test]
    fn sums_come_out_in_one_unit_where_they_can() {
        assert_eq!(length("calc(1in + 4px)").as_deref(), Some("calc(100px)"));
        assert_eq!(
            length("calc(2em - 10% + 1em)").as_deref(),
            Some("calc(-10% + 3em)")
        );
        assert_eq!(
            length("calc((1px + 50%) * 2)").as_deref(),
            Some("calc(100% + 2px)")
        );
        assert_eq!(length("max(1px, 2px)").as_deref(), Some("calc(2px)"));
        assert_eq!(length("min(1em, 2px)").as_deref(), Some("min(1em, 2px)"));
    }

    #[test]
    fn a_sum_of_different_kinds_or_without_spaces_is_refused() {
        assert_eq!(length("calc(1px + 1)"), None);
        assert_eq!(length("calc(1px +1px)"), None);
        assert_eq!(length("calc(1px * 1px)"), None);
        assert_eq!(length("calc(1s)"), None);
        assert_eq!(
            length("calc(1px * 1px / 2px)").as_deref(),
            Some("calc(0.5px)")
        );
    }

    #[test]
    fn progress_says_how_far_one_value_is_between_two_others() {
        assert_eq!(
            length("calc(progress(30px, 10px, 50px) * 8px)").as_deref(),
            Some("calc(4px)")
        );
        assert_eq!(
            length("calc(progress(90px, 10px, 50px) * 8px)").as_deref(),
            Some("calc(8px)")
        );
        let on = "calc(progress(no-clamp 90px, 10px, 50px) * 8px)";
        assert_eq!(length(on).as_deref(), Some("calc(16px)"));
        assert_eq!(length("calc(progress(1px, 0deg, 2px) * 8px)"), None);
        assert_eq!(length("calc(progress(1px, 2px) * 8px)"), None);
    }
    #[test]
    fn numbers_are_written_without_what_adds_nothing() {
        assert_eq!(number(-0.0), "0");
        assert_eq!(number(1.0 / 3.0), "0.333333");
        assert_eq!(number(1e21), "1000000000000000000000");
    }
}
