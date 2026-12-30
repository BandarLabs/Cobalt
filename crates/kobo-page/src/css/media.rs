//! Media queries, and the conditions of `@supports`.

use super::decl::{keepable, verbatim, Holds};
use super::grammar::{escaped, plain, resolve_one, sound};
use super::props;
use super::value::{self, Cur, Env, Kind, Letters};
use kobo_dom::token::{preprocess, Tok, Token};
use std::cell::RefCell;

/// What a query asks about.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Screen {
    /// All of the screen, however small the window is.
    pub device: (f64, f64),
    pub width: f64,
    pub height: f64,
    /// Device pixels in one of CSS.
    pub scale: f64,
    pub dark: bool,
    pub scripts: bool,
    /// Bits of grey of a panel without colours, or 0.
    pub grey: u32,
    /// One element of the page fills all of the screen.
    pub whole: bool,
    /// There is a mouse, and what changes is seen at once.
    pub desk: bool,
    /// Movement is seen, and nobody asked for less of it.
    pub moves: bool,
    /// Whether what moves is seen moving on it.
    pub glides: bool,
    /// Those of the font that a page begins with.
    pub letters: Letters,
}
/// Queries that a sheet gave a name.
pub type Custom<'a> = &'a dyn Fn(&str) -> Option<Named>;
#[derive(Clone)]
pub enum Named {
    Always(bool),
    List(Vec<Query>),
}

#[derive(Clone, PartialEq, Debug)]
pub struct Query {
    /// `not` or `only` in front of the type.
    first: Option<&'static str>,
    /// The type in lower case.
    kind: Option<String>,
    cond: Option<Cond>,
}
#[derive(Clone, PartialEq, Debug)]
pub enum Cond {
    Not(Box<Cond>),
    And(Vec<Cond>),
    Or(Vec<Cond>),
    Feature(Feature),
    /// Another condition in brackets.
    Group(Box<Cond>),
    /// `style(…)` or `scroll-state(…)` with a condition in it.
    Within(&'static str, Box<Cond>),
    /// What the custom property of a container is, or that it has it.
    Style(String, Option<String>),
    /// Values that are compared: two, or three with the same sign.
    Range(Vec<String>, Vec<Cmp>),
    /// Something about how a container is scrolled, and to which side.
    Scroll(&'static str, Option<&'static str>),
    /// The place that a box beside another one has got: any but its first, or
    /// this one.
    Place(Option<String>),
    /// What `media()` or `supports()` in a value asks.
    Asked(&'static str, String),
    /// Something later standards may give a meaning.
    Unknown(String),
}
#[derive(Clone, PartialEq, Debug)]
pub struct Feature {
    name: String,
    /// Comparisons as they stand: before the name and after it.
    left: Option<(String, Cmp)>,
    right: Option<(Cmp, String)>,
}
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Cmp {
    Colon,
    Eq,
    Less,
    LessEq,
    More,
    MoreEq,
}
impl Cmp {
    pub fn text(self) -> &'static str {
        match self {
            Cmp::Colon => ":",
            Cmp::Eq => "=",
            Cmp::Less => "<",
            Cmp::LessEq => "<=",
            Cmp::More => ">",
            Cmp::MoreEq => ">=",
        }
    }
    /// Whether two of them may stand in one comparison of three values.
    fn goes_with(self, other: Cmp) -> bool {
        let less = |c| matches!(c, Cmp::Less | Cmp::LessEq);
        let more = |c| matches!(c, Cmp::More | Cmp::MoreEq);
        less(self) && less(other) || more(self) && more(other)
    }
    pub fn holds(self, a: f64, b: f64) -> bool {
        match self {
            Cmp::Colon | Cmp::Eq => (a - b).abs() < 1e-6 || a == b,
            Cmp::Less => a < b,
            Cmp::LessEq => a <= b + 1e-6,
            Cmp::More => a > b,
            Cmp::MoreEq => a >= b - 1e-6,
        }
    }
}

fn never() -> Query {
    Query {
        first: Some("not"),
        kind: Some("all".into()),
        cond: None,
    }
}

/// Reads a list of queries. One that is no query stands for never.
pub fn parse(text: &str) -> Vec<Query> {
    let text = preprocess(text);
    let toks = kobo_dom::token::all(&text);
    parse_tokens(&toks)
}
pub fn parse_tokens(toks: &[Tok]) -> Vec<Query> {
    if toks.iter().all(|t| t.t == Token::White) {
        return vec![];
    }
    let mut out = Vec::new();
    let mut from = 0;
    let mut depth = 0;
    for i in 0..=toks.len() {
        match toks.get(i).map(|t| &t.t) {
            None => out.push(one(&toks[from..i]).unwrap_or_else(never)),
            Some(Token::Comma) if depth == 0 => {
                out.push(one(&toks[from..i]).unwrap_or_else(never));
                from = i + 1;
            }
            Some(Token::Close(_)) if depth > 0 => depth -= 1,
            Some(t) if t.closer().is_some() => depth += 1,
            _ => {}
        }
    }
    out
}
fn one(all: &[Tok]) -> Option<Query> {
    let toks: Vec<Tok> = all
        .iter()
        .filter(|t| t.t != Token::White)
        .cloned()
        .collect();
    if !sound(&toks) {
        return None;
    }
    let mut cur = Cur::new(&toks);
    let start = cur;
    if let Some(c) = condition(&mut cur, None, true, &feature) {
        if cur.done() {
            return Some(Query {
                first: None,
                kind: None,
                cond: Some(c),
            });
        }
    }
    cur = start;
    let first = ["not", "only"].into_iter().find(|w| cur.take_word(w));
    let kind = cur.word()?;
    if ["not", "only", "and", "or", "layer"].contains(&&*kind) {
        return None;
    }
    cur.at += 1;
    let mut cond = None;
    if cur.take_word("and") {
        cond = Some(condition(&mut cur, None, false, &feature)?);
    }
    cur.done().then_some(Query {
        first,
        kind: Some(kind),
        cond,
    })
}
/// A condition alone, as `sizes` has it: a type of screen has no place in it.
pub fn condition_alone(toks: &[Tok]) -> Option<Query> {
    one(toks).filter(|q| q.kind.is_none())
}
/// The same from its text.
pub fn condition_of(text: &str) -> Option<Query> {
    condition_alone(&kobo_dom::token::all(text))
}
/// What `@container` asks. What is in brackets and cannot be read is something
/// that never holds; anything else that makes no sense is no condition.
pub fn of_container(src: &str, all: &[Tok]) -> Option<Cond> {
    let toks: Vec<Tok> = all
        .iter()
        .filter(|t| t.t != Token::White)
        .cloned()
        .collect();
    if toks.is_empty() {
        return None;
    }
    let mut cur = Cur::new(&toks);
    let cond = sound(&toks).then(|| condition(&mut cur, Some(src), true, &|c| of_box(src, c)))?;
    cond.filter(|_| cur.done())
}
fn of_box(src: &str, cur: &mut Cur) -> Option<Cond> {
    let Token::Function(f) = cur.peek()? else {
        return feature(cur);
    };
    let is = |w: &str| f.eq_ignore_ascii_case(w);
    if is("style") {
        return of_style(src, &mut cur.enter()?);
    }
    let (name, one): (_, Leaf) = match () {
        _ if is("scroll-state") => ("scroll-state", &of_scroll),
        _ if is("anchored") => ("anchored", &of_place),
        _ => return None,
    };
    let c = declared(&mut cur.enter()?, src, one)?;
    Some(Cond::Within(name, Box::new(c)))
}
/// What `if()` asks.
pub fn of_if(src: &str, toks: &[Tok]) -> Option<Cond> {
    if !sound(toks) {
        return None;
    }
    let leaf = |cur: &mut Cur| {
        let f = cur.function()?;
        if f == "style" {
            return of_style(src, &mut cur.enter()?);
        }
        let what = ["media", "supports"].into_iter().find(|w| **w == f)?;
        let text = verbatim(src, cur.enter()?.toks).into();
        Some(Cond::Asked(what, text))
    };
    let mut cur = Cur::new(toks);
    condition(&mut cur, Some(src), true, &leaf).filter(|_| cur.done())
}
/// What stands within `style()`.
pub fn of_style(src: &str, cur: &mut Cur) -> Option<Cond> {
    let c = declared(cur, src, &|c| of_custom(src, c))?;
    Some(Cond::Within("style", Box::new(c)))
}
/// All that is left: one thing to ask without brackets, or a condition with
/// some in brackets.
fn declared(cur: &mut Cur, src: &str, one: Leaf) -> Option<Cond> {
    let start = *cur;
    if let Some(c) = one(cur).filter(|_| cur.done()) {
        return Some(c);
    }
    *cur = start;
    let leaf = |cur: &mut Cur| {
        if cur.peek()? != &Token::Open('(') {
            return None;
        }
        let mut inner = cur.enter()?;
        let c = one(&mut inner).filter(|_| inner.done())?;
        Some(Cond::Group(Box::new(c)))
    };
    condition(cur, Some(src), true, &leaf).filter(|_| cur.done())
}
/// A custom property, with or without a value, or values that are compared.
fn of_custom(src: &str, cur: &mut Cur) -> Option<Cond> {
    let toks = &cur.toks[cur.at..];
    cur.at = cur.toks.len();
    if let Some(Token::Ident(s)) = toks.first().map(|t| &t.t) {
        if s.starts_with("--") && toks.get(1).is_none_or(|t| t.t == Token::Colon) {
            let value = toks.get(2..).map(|v| super::decl::importance(v).0);
            if !value.is_none_or(keepable) {
                return None;
            }
            let value = toks
                .get(1)
                .map(|_| verbatim(src, value.unwrap_or(&[])).into());
            return Some(Cond::Style(s.to_string(), value));
        }
    }
    let (mut parts, mut signs) = (Vec::new(), Vec::new());
    let mut c = Cur::new(toks);
    let mut from = 0;
    while !c.done() {
        if toks[c.at].t.closer().is_some() {
            c.enter()?;
            continue;
        }
        let at = c.at;
        match compare(&mut c) {
            Some(sign) => {
                parts.push(&toks[from..at]);
                signs.push(sign);
                from = c.at;
            }
            None => c.at = at + 1,
        }
    }
    parts.push(&toks[from..]);
    let fits = match signs[..] {
        [_] => true,
        [a, b] => a.goes_with(b),
        _ => false,
    };
    if !fits || parts.iter().any(|p| p.is_empty() || !keepable(p)) {
        return None;
    }
    let parts = parts.iter().map(|p| verbatim(src, p).into()).collect();
    Some(Cond::Range(parts, signs))
}
const SIDES: &[&str] = &[
    "none",
    "top",
    "right",
    "bottom",
    "left",
    "block-start",
    "inline-start",
    "block-end",
    "inline-end",
];
const WAYS: &[&str] = &["x", "y", "block", "inline"];
/// Which place a box has got of those its styles name for it.
fn of_place(cur: &mut Cur) -> Option<Cond> {
    if cur.word()? != "fallback" {
        return None;
    }
    cur.at += 1;
    if cur.done() {
        return Some(Cond::Place(None));
    }
    cur.take(&Token::Colon).then_some(())?;
    let place = super::grammar::grammar("none | [ <dashed> || <turns> ]");
    let start = *cur;
    let read = super::grammar::read(&place, cur).filter(|_| cur.done());
    let text = match read {
        Some(o) => o.text(),
        None => {
            *cur = start;
            let mut words = Vec::new();
            while !cur.done() {
                words.push(cur.word()?);
                cur.at += 1;
            }
            let known: Vec<&str> = words
                .iter()
                .map(|w| if *w == "any" { "center" } else { &**w })
                .collect();
            super::areas::canonical(&known)?;
            words.join(" ")
        }
    };
    Some(Cond::Place(Some(text)))
}
fn of_scroll(cur: &mut Cur) -> Option<Cond> {
    let name = cur.word()?;
    let (name, all): (_, [&[&str]; 2]) = match &*name {
        "stuck" => ("stuck", [SIDES, &[]]),
        "snapped" => ("snapped", [&["none", "both"], WAYS]),
        "scrollable" => ("scrollable", [SIDES, WAYS]),
        "scrolled" => ("scrolled", [SIDES, WAYS]),
        _ => return None,
    };
    cur.at += 1;
    if cur.done() {
        return Some(Cond::Scroll(name, None));
    }
    cur.take(&Token::Colon).then_some(())?;
    let word = cur.word()?;
    cur.at += 1;
    let word = all.into_iter().flatten().find(|w| **w == word)?;
    Some(Cond::Scroll(name, Some(word)))
}
type Leaf<'f> = &'f dyn Fn(&mut Cur) -> Option<Cond>;

/// `not`, `and` and `or` between things in brackets.
/// `src` is what the tokens are of, for those that nobody can read.
fn condition(cur: &mut Cur, src: Option<&str>, or: bool, leaf: Leaf) -> Option<Cond> {
    if cur.take_word("not") {
        return Some(Cond::Not(Box::new(bracket(cur, src, leaf)?)));
    }
    let first = bracket(cur, src, leaf)?;
    for (word, make) in [
        ("and", Cond::And as fn(Vec<Cond>) -> Cond),
        ("or", Cond::Or),
    ] {
        if (word == "or" && !or) || cur.word().as_deref() != Some(word) {
            continue;
        }
        let mut all = vec![first];
        while cur.take_word(word) {
            all.push(bracket(cur, src, leaf)?);
        }
        return Some(make(all));
    }
    Some(first)
}
fn bracket(cur: &mut Cur, src: Option<&str>, leaf: Leaf) -> Option<Cond> {
    let from = cur.at;
    if let Some(c) = leaf(cur) {
        return Some(c);
    }
    cur.at = from;
    if cur.peek()? == &Token::Open('(') {
        let mut inner = cur.enter()?;
        if let Some(c) = condition(&mut inner, src, true, leaf) {
            if inner.done() {
                return Some(Cond::Group(Box::new(c)));
            }
        }
        cur.at = from;
    }
    // Brackets, or a function, around anything at all.
    if !matches!(cur.peek()?, Token::Open('(') | Token::Function(_)) {
        return None;
    }
    cur.enter()?;
    let toks = &cur.toks[from..cur.at];
    Some(Cond::Unknown(match src {
        Some(src) => verbatim(src, toks).into(),
        None => plain(toks),
    }))
}

fn feature(cur: &mut Cur) -> Option<Cond> {
    if cur.peek()? != &Token::Open('(') {
        return None;
    }
    let mut c = cur.enter()?;
    let start = c;
    let name = |c: &mut Cur| {
        let Token::Ident(s) = c.peek()? else {
            return None;
        };
        c.at += 1;
        Some(if s.starts_with("--") {
            s.to_string()
        } else {
            s.to_ascii_lowercase()
        })
    };
    let done = |left, name: String, right| {
        let is_sound = !is_broken(&name, &start.toks[start.at..]);
        is_sound.then_some(Cond::Feature(Feature { name, left, right }))
    };
    if let Some(n) = name(&mut c) {
        if c.done() {
            return done(None, n, None);
        }
        if c.take(&Token::Colon) {
            let v = operand(&mut c)?;
            return c.done().then(|| done(None, n, Some((Cmp::Colon, v))))?;
        }
        if let Some(op) = compare(&mut c) {
            if known(&n).is_some_and(|k| k.1) {
                let v = operand(&mut c)?;
                return c.done().then(|| done(None, n, Some((op, v))))?;
            }
        }
    }
    c = start;
    let v = operand(&mut c)?;
    let op = compare(&mut c)?;
    let n = name(&mut c)?;
    if !known(&n)?.1 {
        return None;
    }
    if c.done() {
        return done(Some((v, op)), n, None);
    }
    let second = compare(&mut c)?;
    let w = operand(&mut c)?;
    (c.done() && op.goes_with(second)).then(|| done(Some((v, op)), n, Some((second, w))))?
}
fn compare(c: &mut Cur) -> Option<Cmp> {
    let Token::Delim(d) = c.peek()? else {
        return None;
    };
    let first = c.at;
    let strict = match d {
        '=' => {
            c.at += 1;
            return Some(Cmp::Eq);
        }
        '<' => Cmp::Less,
        '>' => Cmp::More,
        _ => return None,
    };
    c.at += 1;
    // The two signs are one only when they touch.
    let touching = c
        .toks
        .get(first + 1)
        .is_some_and(|t| t.t == Token::Delim('=') && t.from == c.toks[first].to);
    if touching {
        c.at += 1;
        return Some(if strict == Cmp::Less {
            Cmp::LessEq
        } else {
            Cmp::MoreEq
        });
    }
    Some(strict)
}
/// What is counted, and so is never asked for with a fraction, not even with
/// one of nothing.
const COUNTED: [&str; 6] = [
    "color",
    "color-index",
    "monochrome",
    "grid",
    "horizontal-viewport-segments",
    "vertical-viewport-segments",
];
fn is_broken(name: &str, toks: &[Tok]) -> bool {
    let plain = name.strip_prefix("min-").or(name.strip_prefix("max-"));
    let has = |f: fn(&Token) -> bool| toks.iter().any(|t| f(&t.t));
    COUNTED.contains(&plain.unwrap_or(name))
        && has(|t| matches!(t, Token::Number(n) if !n.int))
        && !has(|t| matches!(t, Token::Function(_)))
}
/// A number, a length, a word or a ratio.
fn operand(c: &mut Cur) -> Option<String> {
    let kinds = [Kind::Number, Kind::Length, Kind::Resolution];
    let one = |c: &mut Cur| match c.peek()? {
        Token::Ident(s) => {
            c.at += 1;
            Some(escaped(&s.to_ascii_lowercase()))
        }
        _ => value::numeric(c, &kinds, None, false),
    };
    let a = one(c)?;
    if c.peek() == Some(&Token::Delim('/')) {
        c.at += 1;
        let b = value::numeric(c, &[Kind::Number], None, false)?;
        return Some(format!("{a} / {b}"));
    }
    Some(a)
}

/// The features there are, with whether they can be more or less, and the
/// words they take.
const FEATURES: &[(&str, bool, &[&str])] = &[
    ("width", true, &[]),
    ("height", true, &[]),
    ("aspect-ratio", true, &[]),
    ("device-width", true, &[]),
    ("device-height", true, &[]),
    ("device-aspect-ratio", true, &[]),
    ("resolution", true, &["infinite"]),
    ("-webkit-device-pixel-ratio", true, &[]),
    ("color", true, &[]),
    ("color-index", true, &[]),
    ("monochrome", true, &[]),
    ("horizontal-viewport-segments", true, &[]),
    ("vertical-viewport-segments", true, &[]),
    ("orientation", false, &["portrait", "landscape"]),
    ("grid", false, &[]),
    ("scan", false, &["interlace", "progressive"]),
    ("update", false, &["none", "slow", "fast"]),
    ("overflow-block", false, &["none", "scroll", "paged"]),
    ("overflow-inline", false, &["none", "scroll"]),
    ("hover", false, &["none", "hover"]),
    ("any-hover", false, &["none", "hover"]),
    ("pointer", false, &["none", "coarse", "fine"]),
    ("any-pointer", false, &["none", "coarse", "fine"]),
    ("color-gamut", false, &["srgb", "p3", "rec2020"]),
    ("dynamic-range", false, &["standard", "high"]),
    ("video-dynamic-range", false, &["standard", "high"]),
    ("inverted-colors", false, &["none", "inverted"]),
    ("forced-colors", false, &["none", "active"]),
    ("prefers-color-scheme", false, &["light", "dark"]),
    (
        "prefers-reduced-motion",
        false,
        &["no-preference", "reduce"],
    ),
    (
        "prefers-reduced-transparency",
        false,
        &["no-preference", "reduce"],
    ),
    ("prefers-reduced-data", false, &["no-preference", "reduce"]),
    (
        "prefers-contrast",
        false,
        &["no-preference", "more", "less", "custom"],
    ),
    ("prefers-bold-text", false, &["no-preference", "bold"]),
    ("scripting", false, &["none", "initial-only", "enabled"]),
    (
        "display-mode",
        false,
        &[
            "fullscreen",
            "standalone",
            "minimal-ui",
            "browser",
            "application",
            "picture-in-picture",
            "window-controls-overlay",
        ],
    ),
    ("-webkit-transform-3d", false, &[]),
    // These two only a container has.
    ("inline-size", true, &[]),
    ("block-size", true, &[]),
];
fn known(name: &str) -> Option<&'static (&'static str, bool, &'static [&'static str])> {
    FEATURES.iter().find(|f| f.0 == name)
}

impl Screen {
    pub fn env(&self) -> Env {
        // Queries know nothing of the fonts that a page asks for.
        Env {
            em: 16.0,
            rem: 16.0,
            lh: 20.0,
            rlh: 20.0,
            width: self.width,
            height: self.height,
            letters: self.letters,
            root_letters: self.letters,
            around: [self.width, self.height],
            vertical: false,
        }
    }
    fn word(&self, name: &str) -> Option<&'static str> {
        Some(match name {
            "orientation" if self.height >= self.width => "portrait",
            "orientation" => "landscape",
            // Only a television has lines that are drawn by turns or not.
            "scan" => "none",
            "update" if self.desk || self.glides => "fast",
            // Paper that shows ink: it changes, but slowly.
            "update" => "slow",
            "overflow-block" | "overflow-inline" => "scroll",
            "hover" | "any-hover" if self.desk => "hover",
            "hover" | "any-hover" => "none",
            "pointer" | "any-pointer" if self.desk => "fine",
            "pointer" | "any-pointer" => "coarse",
            "color-gamut" => "srgb",
            "dynamic-range" | "video-dynamic-range" => "standard",
            "inverted-colors" | "forced-colors" => "none",
            "prefers-color-scheme" if self.dark => "dark",
            "prefers-color-scheme" => "light",
            "prefers-reduced-motion" if self.moves => "no-preference",
            "prefers-reduced-motion" => "reduce",
            "prefers-reduced-transparency"
            | "prefers-reduced-data"
            | "prefers-contrast"
            | "prefers-bold-text" => "no-preference",
            "scripting" if self.scripts => "enabled",
            "scripting" => "none",
            "display-mode" if self.whole => "fullscreen",
            "display-mode" => "browser",
            _ => return None,
        })
    }
    fn number(&self, name: &str) -> Option<f64> {
        Some(match name {
            "width" => self.width,
            "device-width" => self.device.0,
            "height" => self.height,
            "device-height" => self.device.1,
            "aspect-ratio" => self.width / self.height,
            "device-aspect-ratio" => self.device.0 / self.device.1,
            "resolution" | "-webkit-device-pixel-ratio" => self.scale,
            "color" if self.grey == 0 => 8.0,
            "monochrome" => f64::from(self.grey),
            "color" | "color-index" | "grid" | "-webkit-transform-3d" => 0.0,
            "horizontal-viewport-segments" | "vertical-viewport-segments" => 1.0,
            _ => return None,
        })
    }
    /// A value as a number of what the feature is measured in.
    fn read(&self, name: &str, text: &str) -> Option<f64> {
        read(name, text, &self.env())
    }
}
fn read(name: &str, text: &str, env: &Env) -> Option<f64> {
    let toks = value::tokens(text);
    if name.ends_with("aspect-ratio") {
        let slash = toks.iter().position(|t| t.t == Token::Delim('/'));
        let num = |toks: &[Tok]| {
            let mut c = Cur::new(toks);
            let s = value::numeric(&mut c, &[Kind::Number], None, false)?;
            let n = plain_number(&s, env)?.0;
            // Less than nothing cannot be written, only worked out.
            (n >= 0.0 || s.starts_with("calc(")).then_some(n.max(0.0))
        };
        return match slash {
            Some(i) => {
                let ratio = num(&toks[..i])? / num(&toks[i + 1..])?;
                // Nothing by nothing counts as something without any height.
                Some(if ratio.is_nan() { f64::INFINITY } else { ratio })
            }
            None => num(&toks),
        };
    }
    if name == "resolution" && text == "infinite" {
        return Some(f64::INFINITY);
    }
    let (n, u) = plain_number(text, env)?;
    let want = match name {
        "width" | "device-width" | "height" | "device-height" | "inline-size" | "block-size" => {
            "px"
        }
        "resolution" => "dppx",
        _ => "",
    };
    // Zero is a length without its unit, too.
    let good = u == want || (n == 0.0 && u.is_empty() && want == "px");
    if name == "grid" && n != 0.0 && n != 1.0 {
        return None;
    }
    if name == "resolution" && n < 0.0 && !text.starts_with("calc(") {
        return None;
    }
    good.then_some(n)
}
fn plain_number(text: &str, env: &Env) -> Option<(f64, String)> {
    let toks = value::tokens(text);
    let mut c = Cur::new(&toks);
    if let Some(s) = resolve_one(&mut c, env, None) {
        let s = s
            .strip_prefix("calc(")
            .and_then(|s| s.strip_suffix(')'))
            .unwrap_or(&s)
            .to_string();
        return c.done().then(|| value::single(&s))?;
    }
    value::single(text)
}

impl Feature {
    /// `None` when it cannot be told, as for a name nobody knows.
    fn holds(&self, s: &Screen, custom: Custom) -> Option<bool> {
        if self.name.starts_with("--") {
            if self.left.is_some() || self.right.is_some() {
                return None;
            }
            return match custom(&self.name)? {
                Named::Always(b) => Some(b),
                Named::List(l) => Some(matches(&l, s, custom)),
            };
        }
        self.compare(
            &|name| s.number(name),
            &|name| s.word(name),
            &|name, text| s.read(name, text),
        )
    }
    fn compare(
        &self,
        number: &dyn Fn(&str) -> Option<f64>,
        word: &dyn Fn(&str) -> Option<&'static str>,
        read: &dyn Fn(&str, &str) -> Option<f64>,
    ) -> Option<bool> {
        let (name, limit) = match self.name.strip_prefix("min-") {
            Some(n) => (n.to_string(), Some(Cmp::MoreEq)),
            None => match self.name.strip_prefix("max-") {
                Some(n) => (n.to_string(), Some(Cmp::LessEq)),
                None => match self.name.strip_prefix("-webkit-min-") {
                    Some(n) => (format!("-webkit-{n}"), Some(Cmp::MoreEq)),
                    None => match self.name.strip_prefix("-webkit-max-") {
                        Some(n) => (format!("-webkit-{n}"), Some(Cmp::LessEq)),
                        None => (self.name.clone(), None),
                    },
                },
            },
        };
        let f = known(&name)?;
        if limit.is_some() && (!f.1 || !matches!(self.right, Some((Cmp::Colon, _)))) {
            return None;
        }
        if self.left.is_none() && self.right.is_none() {
            return Some(match number(&name) {
                Some(n) => n != 0.0,
                None => !matches!(word(&name)?, "none" | "no-preference"),
            });
        }
        let Some(have) = number(&name) else {
            let (_, v) = self.right.as_ref()?;
            if !f.2.contains(&v.as_str()) {
                return None;
            }
            return Some(word(&name) == Some(v));
        };
        let turned = |op| match op {
            Cmp::Less => Cmp::More,
            Cmp::LessEq => Cmp::MoreEq,
            Cmp::More => Cmp::Less,
            Cmp::MoreEq => Cmp::LessEq,
            op => op,
        };
        let mut ok = true;
        if let Some((v, op)) = &self.left {
            ok &= turned(*op).holds(have, read(&name, v)?);
        }
        if let Some((op, v)) = &self.right {
            ok &= limit.unwrap_or(*op).holds(have, read(&name, v)?);
        }
        Some(ok)
    }
}
/// The box that `@container` asks about.
pub struct Extent {
    pub size: [f64; 2],
    /// Which of the two can be asked for.
    pub sized: [bool; 2],
    pub vertical: bool,
    /// Lengths are told in the letters of the container.
    pub env: Env,
}
impl Extent {
    fn number(&self, name: &str) -> Option<f64> {
        let [w, h] = self.size;
        let along = usize::from(self.vertical);
        let is_there = match name {
            "width" => self.sized[0],
            "height" => self.sized[1],
            "inline-size" => self.sized[along],
            "block-size" => self.sized[1 - along],
            _ => self.sized == [true; 2],
        };
        if !is_there {
            return None;
        }
        Some(match name {
            "width" => w,
            "height" => h,
            "inline-size" => self.size[along],
            "block-size" => self.size[1 - along],
            "aspect-ratio" => w / h,
            _ => return None,
        })
    }
    fn word(&self, name: &str) -> Option<&'static str> {
        let [w, h] = self.size;
        (name == "orientation" && self.sized == [true; 2]).then_some(if h >= w {
            "portrait"
        } else {
            "landscape"
        })
    }
}
impl Cond {
    fn any(&self, is: &dyn Fn(&Cond) -> bool) -> bool {
        match self {
            Cond::Not(c) | Cond::Group(c) | Cond::Within(_, c) => c.any(is),
            Cond::And(all) | Cond::Or(all) => all.iter().any(|c| c.any(is)),
            c => is(c),
        }
    }
    /// Whether the width and the height of a container have a say in it.
    pub fn axes(&self, vertical: bool) -> [bool; 2] {
        let has = |all: &[&str]| {
            self.any(&|c| match c {
                Cond::Feature(f) => {
                    let name = f.name.strip_prefix("min-").unwrap_or(&f.name);
                    all.contains(&name.strip_prefix("max-").unwrap_or(name))
                }
                _ => false,
            })
        };
        let both = has(&["aspect-ratio", "orientation"]);
        let along = both || has(&["inline-size"]);
        let across = both || has(&["block-size"]);
        let [w, h] = if vertical {
            [across, along]
        } else {
            [along, across]
        };
        [w || has(&["width"]), h || has(&["height"])]
    }
    pub fn asks_styles(&self) -> bool {
        self.any(&|c| matches!(c, Cond::Style(..) | Cond::Range(..)))
    }
    pub fn asks_scrolling(&self) -> bool {
        self.any(&|c| matches!(c, Cond::Scroll(..)))
    }
    pub fn asks_place(&self) -> bool {
        self.any(&|c| matches!(c, Cond::Place(_)))
    }
    /// Whether there is something in it that a container cannot be asked. The
    /// whole does not hold then, whatever the rest says.
    pub fn is_strange(&self) -> bool {
        self.any(&|c| match c {
            Cond::Unknown(_) => true,
            Cond::Feature(f) => {
                let name = f.name.strip_prefix("min-").unwrap_or(&f.name);
                let name = name.strip_prefix("max-").unwrap_or(name);
                !matches!(
                    name,
                    "width"
                        | "height"
                        | "inline-size"
                        | "block-size"
                        | "aspect-ratio"
                        | "orientation"
                )
            }
            _ => false,
        })
    }
    /// All in it that is no condition itself.
    pub fn leaves<'c>(&'c self, out: &mut Vec<&'c Cond>) {
        match self {
            Cond::Not(c) | Cond::Group(c) | Cond::Within(_, c) => c.leaves(out),
            Cond::And(all) | Cond::Or(all) => all.iter().for_each(|c| c.leaves(out)),
            c => out.push(c),
        }
    }
    /// `other` answers all but what is asked about the size.
    pub fn holds_in(&self, e: &Extent, other: &dyn Fn(&Cond) -> Option<bool>) -> bool {
        let leaf = |c: &Cond| match c {
            Cond::Feature(f) => f.compare(
                &|name| e.number(name),
                &|name| e.word(name),
                &|name, text| read(name, text, &e.env),
            ),
            c => other(c),
        };
        self.holds(&leaf).unwrap_or(false)
    }
    /// Whether it holds, by the logic of three values.
    pub fn holds(&self, leaf: &dyn Fn(&Cond) -> Option<bool>) -> Option<bool> {
        match self {
            Cond::Not(c) => c.holds(leaf).map(|b| !b),
            Cond::Group(c) | Cond::Within(_, c) => c.holds(leaf),
            Cond::And(all) => {
                let all: Vec<_> = all.iter().map(|c| c.holds(leaf)).collect();
                if all.contains(&Some(false)) {
                    return Some(false);
                }
                (!all.contains(&None)).then_some(true)
            }
            Cond::Or(all) => {
                let all: Vec<_> = all.iter().map(|c| c.holds(leaf)).collect();
                if all.contains(&Some(true)) {
                    return Some(true);
                }
                (!all.contains(&None)).then_some(false)
            }
            c => leaf(c),
        }
    }
    pub fn text(&self) -> String {
        let join = |all: &[Cond], w: &str| {
            let all: Vec<String> = all.iter().map(Cond::text).collect();
            all.join(w)
        };
        match self {
            Cond::Not(c) => format!("not {}", c.text()),
            Cond::Group(c) => format!("({})", c.text()),
            Cond::And(all) => join(all, " and "),
            Cond::Or(all) => join(all, " or "),
            Cond::Unknown(s) => s.clone(),
            Cond::Within(name, c) => format!("{name}({})", c.text()),
            Cond::Style(n, None) => escaped(n),
            Cond::Style(n, Some(v)) => format!("{}: {v}", escaped(n)),
            Cond::Asked(what, t) => format!("{what}({t})"),
            Cond::Scroll(n, None) => n.to_string(),
            Cond::Place(None) => "fallback".into(),
            Cond::Place(Some(v)) => format!("fallback: {v}"),
            Cond::Scroll(n, Some(v)) => format!("{n}: {v}"),
            Cond::Range(parts, signs) => {
                let mut out = parts[0].clone();
                for (sign, part) in signs.iter().zip(&parts[1..]) {
                    out += &format!(" {} {part}", sign.text());
                }
                out
            }
            Cond::Feature(f) => {
                let mut out = String::from("(");
                if let Some((v, op)) = &f.left {
                    out += &format!("{v} {} ", op.text());
                }
                out += &escaped(&f.name);
                match &f.right {
                    Some((Cmp::Colon, v)) => out += &format!(": {v}"),
                    Some((op, v)) => out += &format!(" {} {v}", op.text()),
                    None => {}
                }
                out + ")"
            }
        }
    }
}

thread_local! {
    /// Named queries that are being asked, so that none asks for itself.
    static ASKING: RefCell<usize> = const { RefCell::new(0) };
}
/// Whether any of the queries holds. No query at all is no condition.
pub fn matches(list: &[Query], s: &Screen, custom: Custom) -> bool {
    if ASKING.with(|a| *a.borrow() > 16) {
        return false;
    }
    ASKING.with(|a| *a.borrow_mut() += 1);
    let out = list.is_empty() || list.iter().any(|q| q.holds(s, custom));
    ASKING.with(|a| *a.borrow_mut() -= 1);
    out
}
impl Query {
    /// Whether the size of the window has a say in it, or may have one.
    pub fn asks_size(&self) -> bool {
        self.cond.as_ref().is_some_and(|c| {
            // One with a name of its own may stand for anything.
            c.axes(false) != [false; 2]
                || c.any(&|c| matches!(c, Cond::Feature(f) if f.name.starts_with("--")))
        })
    }
    fn holds(&self, s: &Screen, custom: Custom) -> bool {
        let kind = match self.kind.as_deref() {
            None | Some("all" | "screen") => Some(true),
            Some(_) => Some(false),
        };
        let leaf = |c: &Cond| match c {
            Cond::Feature(f) => f.holds(s, custom),
            _ => None,
        };
        let cond = match &self.cond {
            Some(c) => c.holds(&leaf),
            None => Some(true),
        };
        let both = match (kind, cond) {
            (Some(false), _) | (_, Some(false)) => Some(false),
            (_, None) => None,
            _ => Some(true),
        };
        match (self.first, both) {
            (_, None) => false,
            (Some("not"), Some(b)) => !b,
            (_, Some(b)) => b,
        }
    }
    pub fn text(&self) -> String {
        let mut out = String::new();
        if let Some(f) = self.first {
            out += f;
            out += " ";
        }
        let kind = self.kind.as_deref();
        let hidden = kind == Some("all") && self.first.is_none() && self.cond.is_some();
        if let Some(k) = kind.filter(|_| !hidden) {
            out += &escaped(k);
            if self.cond.is_some() {
                out += " and ";
            }
        }
        if let Some(c) = &self.cond {
            out += &c.text();
        }
        out
    }
}
pub fn text(list: &[Query]) -> String {
    let all: Vec<String> = list.iter().map(Query::text).collect();
    all.join(", ")
}
/// The names of queries a list asks for.
pub fn uses_custom(list: &[Query]) -> bool {
    let is = |c: &Cond| matches!(c, Cond::Feature(f) if f.name.starts_with("--"));
    let all = list.iter().filter_map(|q| q.cond.as_ref());
    all.into_iter().any(|c| c.any(&is))
}

// ---- @supports ----

/// Whether a condition of `@supports` holds, `None` if it is not one.
pub fn supports(text: &str, names: &kobo_dom::select::Names, holds: Holds) -> Option<bool> {
    let toks = super::value::tokens(text);
    if !sound(&toks) {
        return None;
    }
    let leaf = |cur: &mut Cur| -> Option<Cond> {
        let yes = |b: bool| Some(Cond::Unknown(if b { "yes" } else { "no" }.into()));
        if let Some(f) = cur.function() {
            let from = cur.at;
            let inner = cur.enter()?;
            let (a, b) = (cur.toks[from].to, &cur.toks[cur.at - 1]);
            let end = if matches!(b.t, Token::Close(_)) {
                b.from
            } else {
                b.to
            };
            let arg = &text[a..end];
            return match &*f {
                "selector" => {
                    let l = kobo_dom::select::parse(arg, names);
                    yes(l.is_ok_and(|l| !l.forgave() && l.all.len() == 1))
                }
                "font-format" | "font-tech" | "at-rule" | "named-feature" => {
                    let mut inner = inner;
                    let one = inner.next();
                    let is_alone = inner.done();
                    yes(is_alone
                        && match (&*f, one) {
                            ("font-format", Some(Token::Ident(s))) => {
                                let known = ["opentype", "truetype", "woff", "woff2"];
                                known.iter().any(|w| s.eq_ignore_ascii_case(w))
                            }
                            ("font-tech", Some(Token::Ident(s))) => crate::fonts::read::is_tech(s),
                            // What no property tells of by itself.
                            ("named-feature", Some(Token::Ident(s))) => {
                                s.eq_ignore_ascii_case("anchor-position-follows-transforms")
                            }
                            ("at-rule", Some(Token::At(s))) => {
                                super::rules::is_at_rule(&s.to_ascii_lowercase())
                            }
                            _ => false,
                        })
                }
                _ => {
                    cur.at = from;
                    None
                }
            };
        }
        if cur.peek()? != &Token::Open('(') {
            return None;
        }
        let mut inner = cur.enter()?;
        let Token::Ident(name) = inner.next()? else {
            return None;
        };
        if !inner.take(&Token::Colon) {
            return None;
        }
        let rest = &inner.toks[inner.at..];
        let (a, b) = match (rest.first(), rest.last()) {
            (Some(a), Some(b)) => (a.from, b.to),
            // Only a custom property may have nothing at all.
            _ => return yes(name.starts_with("--")),
        };
        yes(said_in(holds, name, &text[a..b]))
    };
    let mut cur = Cur::new(&toks);
    let c = condition(&mut cur, None, true, &leaf)?;
    if !cur.done() {
        return None;
    }
    let ask = |c: &Cond| match c {
        Cond::Unknown(s) => Some(s == "yes"),
        _ => None,
    };
    Some(c.holds(&ask).unwrap_or(false))
}
/// Whether a declaration would say something, and something that is heard.
pub fn declaration(name: &str, value: &str) -> bool {
    said_in(Holds::Properties, name, value)
}
fn said_in(holds: Holds, name: &str, value: &str) -> bool {
    let toks = kobo_dom::token::all(value);
    super::decl::Block::new(holds).read(name, value, &toks)
        && !props::find(name).is_some_and(|p| props::is_idle(p, value))
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: Screen = Screen {
        whole: false,
        device: (600.0, 800.0),
        width: 600.0,
        height: 800.0,
        scale: 2.0,
        dark: false,
        scripts: true,
        grey: 0,
        desk: false,
        moves: false,
        glides: false,
        letters: Letters::USUAL,
    };
    fn is(q: &str) -> bool {
        matches(&parse(q), &S, &|_| None)
    }

    #[test]
    fn a_query_is_told_by_the_screen() {
        for q in [
            "",
            "all",
            "screen",
            "(width: 600px)",
            "(min-width: 30em) and (max-width: 40em)",
            "(400px <= width < 601px)",
            "(orientation: portrait)",
            "not print",
            "not (width: 1px)",
            "print, (hover: none)",
            "(aspect-ratio: 3/4)",
            "(min-resolution: 192dpi)",
            "(color) or (unknown)",
            "(prefers-color-scheme: light)",
            "(update: slow)",
            "(prefers-reduced-motion: reduce)",
            "(prefers-reduced-motion)",
            "(pointer: coarse) and (any-pointer: coarse)",
            "(hover: none) and (any-hover: none)",
            "(color) and (monochrome: 0)",
        ] {
            assert!(is(q), "{q}");
        }
        for q in [
            "print",
            "(max-width: 599px)",
            "not all",
            "(unknown)",
            "not (unknown)",
            "(min-hover: none)",
            "(width: red)",
            "(400px < width > 100px)",
            "(hover)",
        ] {
            assert!(!is(q), "{q}");
        }
    }

    #[test]
    fn a_mouse_points_at_small_things_and_stays_over_them() {
        let mouse = Screen { desk: true, ..S };
        let is = |q: &str| matches(&parse(q), &mouse, &|_| None);
        assert!(is("(hover: hover) and (any-hover) and (pointer: fine)"));
        assert!(is("(update: fast)") && !is("(update: slow)"));
        assert!(!is("(any-pointer: coarse)") && !is("(hover: none)"));
    }

    #[test]
    fn a_panel_without_colours_says_how_many_greys_it_has() {
        let grey = Screen { grey: 4, ..S };
        let is = |q: &str, s: &Screen| matches(&parse(q), s, &|_| None);
        for q in [
            "(monochrome)",
            "(monochrome: 4)",
            "(color: 0)",
            "not (color)",
        ] {
            assert!(is(q, &grey) && !is(q, &S), "{q}");
        }
    }

    #[test]
    fn a_query_is_written_in_its_usual_form() {
        for (q, t) in [
            (" ALL and (Color)", "(color)"),
            ("color)", "not all"),
            (",", "not all, not all"),
            ("(min-width:1px)", "(min-width: 1px)"),
            ("(aspect-ratio:1/2)", "(aspect-ratio: 1 / 2)"),
            (
                "only screen and (width>1px)",
                "only screen and (width > 1px)",
            ),
            ("(foo:  bar baz)", "(foo: bar baz)"),
        ] {
            assert_eq!(text(&parse(q)), t);
        }
    }

    #[test]
    fn support_is_told_by_what_the_parser_takes() {
        let s = |t| supports(t, &kobo_dom::select::Names::default(), Holds::Properties);
        assert_eq!(s("(color: red)"), Some(true));
        assert_eq!(s("(color: 1px) or (display: grid)"), Some(true));
        assert_eq!(s("not (color: red)"), Some(false));
        assert_eq!(s("selector(a > b)"), Some(true));
        assert_eq!(s("selector(a >)"), Some(false));
        assert_eq!(s("selector(::-webkit-scrollbar)"), Some(true));
        assert_eq!(s("selector(::-webkit-nothing-of-ours)"), Some(false));
        assert_eq!(s("selector(:is())"), Some(false));
        assert_eq!(s("at-rule( @media )"), Some(true));
        assert_eq!(s("at-rule(@nothing) or font-format(woff2)"), Some(true));
        assert_eq!(s("at-rule(@charset)"), Some(false));
        assert_eq!(s("font-format(opentype, truetype)"), Some(false));
        assert_eq!(
            s("named-feature(anchor-position-follows-transforms)"),
            Some(true)
        );
        assert_eq!(s("named-feature(anything)"), Some(false));
        assert_eq!(s("selector(::details-content::before)"), Some(true));
        assert_eq!(s("selector(::details-content:lang(en))"), Some(true));
        assert_eq!(s("selector(::details-content:has(a))"), Some(false));
        assert_eq!(s("selector(::details-content::part(a))"), Some(false));
        assert_eq!(s("(--a: )"), Some(true));
        assert_eq!(s("color: red"), None);
        assert_eq!(s("(color: red) and"), None);
    }

    #[test]
    fn what_is_read_and_then_does_nothing_is_not_supported() {
        for (name, value) in [
            ("hanging-punctuation", "first"),
            ("Image-Orientation", "none"),
            ("background-image", "element(#a)"),
        ] {
            assert!(!declaration(name, value), "{name}: {value}");
        }
        // One of several that a shorthand stands for takes nothing from it.
        for (name, value) in [("mask", "none"), ("all", "unset"), ("margin-trim", "block")] {
            assert!(declaration(name, value), "{name}: {value}");
        }
    }
}
