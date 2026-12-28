//! Putting in what `var()` and other functions stand for whose value is only
//! known at the element: `env()`, `attr()`, `if()`, `inherit()` and those that
//! a page makes itself.

use super::decl::{keepable, verbatim};
use super::media::{self, Cond};
use super::value::{self, close_of, tokens};
use kobo_dom::token::{Tok, Token};
use std::ops::Range;
use std::rc::Rc;

/// Values that grow larger than this by being put into one another are
/// nothing.
const LARGEST: usize = 1 << 20;

pub enum Stop {
    /// There is nothing to put in.
    Nothing,
    /// Another custom property has to be worked out first.
    Needs(Rc<str>),
}
/// What is known of a custom property.
pub enum Look {
    Is(Rc<str>),
    /// The same for a value with text from an attribute in it. No address may
    /// come of that: what a page keeps in its attributes could be sent
    /// elsewhere by a sheet alone.
    Told(Rc<str>),
    Missing,
    Later(Rc<str>),
    /// It leads back to where it is asked for, so that the whole comes to
    /// nothing. The rest is looked at for more such ways only.
    Circle,
}
/// Who knows what the functions stand for. A closure that knows custom
/// properties is enough where nothing else is to be put in.
pub trait Source {
    fn property(&mut self, name: &str) -> Look;
    /// The property as the element around this one has it.
    fn further(&mut self, _name: &str) -> Look {
        Look::Missing
    }
    /// What a property is where nothing is said of it, and whether it is what
    /// it is further out then.
    fn start(&mut self, _name: &str) -> (Option<Rc<str>>, bool) {
        (None, true)
    }
    fn attribute(&mut self, _name: &str) -> Option<String> {
        None
    }
    /// A value in the one spelling its type has for it, or all that have none.
    fn read(&mut self, _name: &str, text: &str) -> Option<String> {
        Some(text.trim().into())
    }
    /// A value of one of these types with nothing in it that hangs on a font.
    fn typed(&mut self, _syntax: &str, _text: &str) -> Option<String> {
        None
    }
    /// The same text with its sums worked out.
    fn worked_out(&mut self, text: &str) -> String {
        text.into()
    }
    /// Whether what `media()` or `supports()` asks is so.
    fn asks(&mut self, _what: &str, _text: &str) -> bool {
        false
    }
    /// A function that the page has made.
    fn made(&mut self, _name: &str) -> Option<Rc<Made>> {
        None
    }
}
impl<F: FnMut(&str) -> Look> Source for F {
    fn property(&mut self, name: &str) -> Look {
        self(name)
    }
}
/// A function of a page as it is for one element, with the conditions in it
/// answered.
#[derive(Debug, Default)]
pub struct Made {
    pub takes: Vec<Taken>,
    pub returns: String,
    /// What is said in it, in the order in which it counts, the last one most.
    pub says: Vec<(Rc<str>, Rc<str>)>,
}
/// One of the arguments.
#[derive(Debug, Clone, PartialEq)]
pub struct Taken {
    pub name: Rc<str>,
    pub syntax: String,
    pub instead: Option<Rc<str>>,
}

#[derive(Clone, Copy, PartialEq)]
enum Which {
    Var,
    Env,
    Attribute,
    If,
    Inherit,
    /// One that the page has made.
    Own,
}
fn which(name: &str) -> Option<Which> {
    if name.starts_with("--") {
        return (name.len() > 2).then_some(Which::Own);
    }
    let all = [
        ("var", Which::Var),
        ("env", Which::Env),
        ("attr", Which::Attribute),
        ("if", Which::If),
        ("inherit", Which::Inherit),
    ];
    let found = all.iter().find(|w| w.0.eq_ignore_ascii_case(name));
    found.map(|w| w.1)
}
pub fn is_later(name: &str) -> bool {
    which(name).is_some()
}
/// Whether what a function stands for may be another thing at each element with
/// the same custom properties.
pub fn is_personal(name: &str) -> bool {
    !matches!(which(name), None | Some(Which::Var | Which::Env)) || is_count(name)
}
/// `sibling-index()` and `sibling-count()`, which are numbers wherever one may
/// stand.
pub fn is_count(name: &str) -> bool {
    value::COUNTS.iter().any(|c| c.eq_ignore_ascii_case(name))
}
/// Whether the arguments of a function that is put in later may stand there.
pub fn is_good(src: &str, name: &str, args: &[Tok]) -> bool {
    let is_later = |toks: &[Tok]| {
        let is = |t: &Tok| matches!(&t.t, Token::Function(f) if is_later(f));
        toks.iter().any(is)
    };
    match which(name) {
        None => true,
        Some(Which::Env) => arguments(args).is_some_and(|a| matches!(a.0[0].t, Token::Ident(_))),
        Some(Which::Var) => arguments(args).is_some(),
        Some(Which::Inherit) => arguments(args).is_some_and(|(n, _)| {
            is_later(n) || matches!(n, [Tok { t: Token::Ident(n), .. }] if n.starts_with("--"))
        }),
        Some(Which::Attribute) => {
            arguments(args).is_some_and(|(a, _)| is_later(a) || asked_of(src, a).is_some())
        }
        Some(Which::If) => branches(args).is_some(),
        Some(Which::Own) => given(args).is_some(),
    }
}
/// What `attr()` asks for: the attribute, and what to make of its text.
fn asked_of(src: &str, toks: &[Tok]) -> Option<(String, As)> {
    let bar = |t: &Tok| t.t == Token::Delim('|');
    let (name, rest) = match toks {
        // Nothing is known of a name with a namespace in front.
        [Tok {
            t: Token::Ident(_), ..
        }, b, Tok {
            t: Token::Ident(n), ..
        }, rest @ ..]
            if bar(b) =>
        {
            (format!("|{n}"), rest)
        }
        [b, Tok {
            t: Token::Ident(n), ..
        }, rest @ ..]
            if bar(b) =>
        {
            (n.to_string(), rest)
        }
        [Tok {
            t: Token::Ident(n), ..
        }, rest @ ..] => (n.to_string(), rest),
        _ => return None,
    };
    let kind = match trim(rest) {
        [] => As::Text(true),
        [Tok {
            t: Token::Delim('%'),
            ..
        }] => As::Unit("%".into()),
        [Tok {
            t: Token::Ident(w), ..
        }] if w.eq_ignore_ascii_case("raw-string") => As::Text(false),
        [Tok {
            t: Token::Ident(w), ..
        }] if w.eq_ignore_ascii_case("number") => As::Unit(String::new()),
        [Tok {
            t: Token::Ident(w), ..
        }] => match value::unit(w) {
            Some((u, _)) => As::Unit(u.into()),
            None => As::Nothing,
        },
        [Tok {
            t: Token::Function(f),
            ..
        }, inner @ ..]
            if f.eq_ignore_ascii_case("type") =>
        {
            let end = close_of(rest, 0);
            let whole = trim(rest);
            let inner = match inner {
                [all @ .., Tok {
                    t: Token::Close(')'),
                    ..
                }] => all,
                all => all,
            };
            if end + 1 < rest.len() && close_of(whole, 0) + 1 < whole.len() {
                return None;
            }
            let syntax = verbatim(src, trim(inner)).to_string();
            super::registry::is_syntax(&syntax).then_some(As::Type(syntax))?
        }
        _ => return None,
    };
    Some((name, kind))
}
enum As {
    /// The text as it is. If nothing was said of the kind, an attribute that is
    /// not there is an empty one.
    Text(bool),
    /// Nothing can be made of it by a unit that nobody knows.
    Nothing,
    /// A number with this unit.
    Unit(String),
    Type(String),
}
/// The conditions of `if()`, each with what stands there when it holds.
#[allow(clippy::type_complexity)]
fn branches<'a, 's>(toks: &'a [Tok<'s>]) -> Option<Vec<(&'a [Tok<'s>], &'a [Tok<'s>])>> {
    let mut out = Vec::new();
    let mut parts = split(toks, &Token::Semicolon);
    // The last one may end like the others.
    if parts.len() > 1 && parts.last().is_some_and(|p| trim(p).is_empty()) {
        parts.pop();
    }
    for part in parts {
        let colon = split(part, &Token::Colon).first()?.len();
        if colon >= part.len() || trim(&part[..colon]).is_empty() || !keepable(part) {
            return None;
        }
        out.push((trim(&part[..colon]), trim(&part[colon + 1..])));
    }
    Some(out)
}
/// The arguments of a function that a page has made.
fn given<'a, 's>(toks: &'a [Tok<'s>]) -> Option<Vec<&'a [Tok<'s>]>> {
    if trim(toks).is_empty() {
        return Some(Vec::new());
    }
    let one = |part: &'a [Tok<'s>]| {
        let part = trim(part);
        match part.first()?.t {
            Token::Open('{') => bare(part),
            _ => {
                let braces = split(part, &Token::Open('{')).len() > 1;
                (!braces).then_some(part)
            }
        }
    };
    split(toks, &Token::Comma).into_iter().map(one).collect()
}
/// The parts between tokens that are not within brackets.
pub fn split<'a, 's>(toks: &'a [Tok<'s>], at: &Token) -> Vec<&'a [Tok<'s>]> {
    let mut out = Vec::new();
    let (mut from, mut i) = (0, 0);
    while i < toks.len() {
        if toks[i].t == *at {
            out.push(&toks[from..i]);
            from = i + 1;
        }
        i = match toks[i].t.closer() {
            Some(_) => close_of(toks, i) + 1,
            None => i + 1,
        };
    }
    out.push(&toks[from.min(toks.len())..]);
    out
}
/// The two arguments of `var()`: a name, which may itself be put together,
/// and what to take instead. Braces around one are not part of it.
#[allow(clippy::type_complexity)]
pub fn arguments<'a, 's>(toks: &'a [Tok<'s>]) -> Option<(&'a [Tok<'s>], Option<&'a [Tok<'s>]>)> {
    let mut depth = 0usize;
    let mut comma = None;
    let mut braces = false;
    for (i, t) in toks.iter().enumerate() {
        match &t.t {
            Token::Comma if depth == 0 => {
                comma = Some(i);
                break;
            }
            Token::Close(_) => depth = depth.saturating_sub(1),
            t if t.closer().is_some() => {
                braces |= depth == 0 && *t == Token::Open('{');
                depth += 1;
            }
            _ => {}
        }
    }
    let name = trim(&toks[..comma.unwrap_or(toks.len())]);
    let name = match name.first()?.t {
        Token::Open('{') => bare(name)?,
        _ if braces => return None,
        _ => name,
    };
    if name.is_empty() {
        return None;
    }
    let rest = match comma {
        Some(c) => {
            let rest = trim(&toks[c + 1..]);
            Some(match rest.first() {
                Some(t) if t.t == Token::Open('{') => bare(rest)?,
                _ => rest,
            })
        }
        None => None,
    };
    Some((name, rest))
}
fn trim<'a, 's>(mut toks: &'a [Tok<'s>]) -> &'a [Tok<'s>] {
    while let [first, rest @ ..] = toks {
        if first.t != Token::White {
            break;
        }
        toks = rest;
    }
    while let [rest @ .., last] = toks {
        if last.t != Token::White {
            break;
        }
        toks = rest;
    }
    toks
}
/// What is within braces, if there is nothing beside them.
fn bare<'a, 's>(toks: &'a [Tok<'s>]) -> Option<&'a [Tok<'s>]> {
    let end = close_of(toks, 0);
    (end + 1 >= toks.len()).then(|| trim(&toks[1..end.min(toks.len())]))
}

/// A text with everything put in.
pub fn fill(text: &str, look: &mut dyn FnMut(&str) -> Look) -> Result<String, Stop> {
    let mut look = |n: &str| look(n);
    fill_by(text, &mut look).map(|f| f.text)
}
/// The same with whatever is known of the element.
pub fn fill_by(text: &str, src: &mut dyn Source) -> Result<Filled, Stop> {
    Filler::new(src).whole(text)
}
pub struct Filled {
    pub text: String,
    /// There is text from an attribute in it.
    pub told: bool,
    /// And that is part of an address.
    pub leads_out: bool,
}
/// The custom properties that a text may ask for, whatever others have to say.
/// `None` where one of them says which.
pub fn names(text: &str) -> Option<Vec<Rc<str>>> {
    let toks = kobo_dom::token::all(text);
    let mut out: Vec<Rc<str>> = Vec::new();
    for (i, t) in toks.iter().enumerate() {
        match &t.t {
            // What these come to hangs on more.
            Token::Function(f) if is_personal(f) => return None,
            Token::Function(f) if is_later(f) => {
                let mut rest = toks[i + 1..].iter();
                let first = rest.find(|t| t.t != Token::White);
                if !first.is_some_and(|t| matches!(t.t, Token::Ident(_))) {
                    return None;
                }
            }
            Token::Ident(n) if n.starts_with("--") => {
                let n: &str = n;
                if out.iter().all(|o| **o != *n) {
                    out.push(n.into());
                }
            }
            _ => {}
        }
    }
    Some(out)
}
/// A text put together from pieces of others.
#[derive(Default)]
pub struct Built {
    pub text: String,
    /// Where the last token begins that stands at the end.
    last: usize,
    /// The parts that come from attributes.
    told: Vec<Range<usize>>,
}
impl Built {
    /// Adds tokens as they were written. Where two would become one, a
    /// comment keeps them apart.
    pub fn add(&mut self, text: &str, toks: &[Tok]) {
        let (Some(a), Some(b)) = (toks.first(), toks.last()) else {
            return;
        };
        let before = &self.text[self.last..];
        if tokens(before).last().is_some_and(|t| clash(&t.t, &a.t)) {
            self.text.push_str("/**/");
        }
        let start = self.text.len();
        self.text.push_str(&text[a.from..b.to]);
        self.last = start + b.from - a.from;
    }
    /// Adds what a function stands for.
    fn piece(&mut self, text: &str) {
        let all = kobo_dom::token::all(text);
        self.add(text, trim(&all));
    }
    /// Whether text from an attribute is in something that is fetched.
    fn leads_out(&self) -> bool {
        if self.told.is_empty() {
            return false;
        }
        let toks = kobo_dom::token::all(&self.text);
        let is_told = |from: usize, to: usize| {
            let mut all = self.told.iter();
            all.any(|r| r.start < to && from < r.end)
        };
        toks.iter().enumerate().any(|(i, t)| {
            let to = match &t.t {
                Token::Url(_) | Token::BadUrl => t.to,
                Token::Function(f) if fetches(f) => {
                    let end = close_of(&toks, i);
                    toks.get(end).map_or(self.text.len(), |t| t.to)
                }
                _ => return false,
            };
            is_told(t.from, to)
        })
    }
}
/// The functions with an address in them.
fn fetches(name: &str) -> bool {
    let all = ["url", "src", "image", "image-set", "-webkit-image-set"];
    all.iter().any(|f| f.eq_ignore_ascii_case(name))
}
/// How deep functions may stand in one another.
const DEEP: usize = 64;
struct Filler<'s> {
    src: &'s mut dyn Source,
    circle: bool,
    /// Something from an attribute was looked at.
    told: bool,
    /// The attributes whose text is being read.
    attributes: Vec<String>,
    /// The first of them that leads back to itself, by its place there. None
    /// of those from there on comes to anything.
    round: Option<usize>,
}
impl<'s> Filler<'s> {
    fn new(src: &'s mut dyn Source) -> Filler<'s> {
        Filler {
            src,
            circle: false,
            told: false,
            attributes: Vec::new(),
            round: None,
        }
    }
    /// What cannot be put in is nothing, unless that ends more than this part.
    fn part<T>(&self, r: Result<T, Stop>) -> Result<Option<T>, Stop> {
        match r {
            Err(Stop::Nothing) if self.round.is_none() => Ok(None),
            r => r.map(Some),
        }
    }
    fn whole(&mut self, text: &str) -> Result<Filled, Stop> {
        let toks = kobo_dom::token::all(text);
        let mut out = Built::default();
        self.put(text, &toks, 0, &mut out)?;
        Ok(Filled {
            leads_out: out.leads_out(),
            told: !out.told.is_empty(),
            text: out.text,
        })
    }
    /// A part with everything put in, and whether it has something from an
    /// attribute.
    fn inner(&mut self, text: &str, toks: &[Tok], depth: usize) -> Result<(String, bool), Stop> {
        let mut out = Built::default();
        self.put(text, toks, depth + 1, &mut out)?;
        Ok((out.text, !out.told.is_empty()))
    }
    fn put(&mut self, text: &str, toks: &[Tok], depth: usize, out: &mut Built) -> Result<(), Stop> {
        if depth > DEEP || out.text.len() > LARGEST {
            return Err(Stop::Nothing);
        }
        let mut done = 0;
        let mut i = 0;
        while i < toks.len() {
            let Some(kind) = (match &toks[i].t {
                Token::Function(f) => which(f),
                _ => None,
            }) else {
                i += 1;
                continue;
            };
            out.add(text, &toks[done..i]);
            let end = close_of(toks, i).min(toks.len());
            let args = &toks[i + 1..end];
            done = (end + 1).min(toks.len());
            let name = &toks[i].t;
            i = done;
            if kind == Which::If {
                self.branch(text, args, depth, out)?;
                continue;
            }
            let (own, rest) = match (kind, name) {
                (Which::Own, Token::Function(f)) => (self.call(f, text, args, depth)?, None),
                _ => {
                    let (what, rest) = arguments(args).ok_or(Stop::Nothing)?;
                    let own = self.look(kind, text, what, depth, rest.is_none())?;
                    (own, rest)
                }
            };
            match (own, rest) {
                (Look::Is(v), _) => out.piece(&v),
                (Look::Told(v), _) => {
                    self.told = true;
                    let from = out.text.len();
                    out.piece(&v);
                    out.told.push(from..out.text.len());
                }
                (Look::Later(n), _) => return Err(Stop::Needs(n)),
                (Look::Circle, _) => self.circle = true,
                (Look::Missing, _) if self.circle => {}
                (Look::Missing, Some(rest)) => self.put(text, rest, depth + 1, out)?,
                (Look::Missing, None) => return Err(Stop::Nothing),
            }
        }
        out.add(text, &toks[done..]);
        if out.text.len() > LARGEST {
            return Err(Stop::Nothing);
        }
        Ok(())
    }
    /// What a function with a name in it stands for. The name itself may be put
    /// together.
    fn look(
        &mut self,
        kind: Which,
        text: &str,
        what: &[Tok],
        depth: usize,
        is_last: bool,
    ) -> Result<Look, Stop> {
        let is_whole = |t: &Tok| !matches!(&t.t, Token::Function(f) if is_later(f));
        let whole;
        let (text, what) = if what.iter().all(is_whole) {
            (text, what.to_vec())
        } else {
            let inner = self.inner(text, what, depth);
            match self.part(inner)? {
                None => return Ok(Look::Missing),
                Some(t) => whole = t.0,
            }
            (&*whole, kobo_dom::token::all(&whole))
        };
        if kind == Which::Attribute {
            return match asked_of(text, trim(&what)) {
                Some((name, kind)) => self.attribute(name, &kind, depth, is_last),
                None => Ok(Look::Missing),
            };
        }
        let [Tok {
            t: Token::Ident(n), ..
        }] = trim(&what)
        else {
            return Ok(Look::Missing);
        };
        let is_custom = n.starts_with("--") && n.len() > 2;
        Ok(match kind {
            Which::Var if is_custom => self.src.property(n),
            Which::Inherit if is_custom => self.src.further(n),
            // No part of the screen is covered here.
            Which::Env if n.starts_with("safe-area-inset-") => Look::Is("0px".into()),
            _ => Look::Missing,
        })
    }
    fn attribute(
        &mut self,
        name: String,
        kind: &As,
        depth: usize,
        is_last: bool,
    ) -> Result<Look, Stop> {
        if let Some(at) = self.attributes.iter().position(|a| *a == name) {
            self.round = Some(self.round.map_or(at, |r| r.min(at)));
            return Err(Stop::Nothing);
        }
        let has = self.src.attribute(&name);
        let told = |t: String| Ok(Look::Told(t.into()));
        match kind {
            As::Nothing => Ok(Look::Missing),
            As::Text(usual) if has.is_none() && !(is_last && *usual) => Ok(Look::Missing),
            As::Text(_) => {
                let mut out = String::new();
                kobo_dom::token::write_string(&mut out, &has.unwrap_or_default());
                told(out)
            }
            As::Unit(unit) => {
                let n = has.and_then(|t| value::single(&t));
                match n.filter(|n| n.1.is_empty()) {
                    Some((n, _)) => told(value::dimension(n, unit)),
                    None => Ok(Look::Missing),
                }
            }
            As::Type(syntax) => {
                let Some(has) = has else {
                    return Ok(Look::Missing);
                };
                let toks = kobo_dom::token::all(&has);
                if !super::decl::is_custom_value(&has, &toks) {
                    return Ok(Look::Missing);
                }
                self.attributes.push(name);
                let whole = self.inner(&has, &toks, depth);
                self.attributes.pop();
                if self.round == Some(self.attributes.len()) {
                    self.round = None;
                }
                let Some((whole, _)) = self.part(whole)? else {
                    return Ok(Look::Missing);
                };
                let read = match syntax.trim() {
                    "*" => Some(whole.trim().to_string()),
                    s => super::registry::read(s, &whole).map(|r| r.0),
                };
                Ok(read.map_or(Look::Missing, |t| Look::Told(t.into())))
            }
        }
    }
    /// Puts in what stands behind the first condition of `if()` that holds.
    fn branch(
        &mut self,
        text: &str,
        args: &[Tok],
        depth: usize,
        out: &mut Built,
    ) -> Result<(), Stop> {
        let before = std::mem::take(&mut self.told);
        let all = branches(args).ok_or(Stop::Nothing)?;
        let mut found = Ok(());
        for (cond, value) in all {
            if self.holds(text, cond, depth)? {
                let (from, was) = (out.text.len(), self.told);
                found = self.put(text, value, depth + 1, out);
                // Which one it is tells of the attribute, too.
                if was {
                    out.told.push(from..out.text.len());
                }
                break;
            }
        }
        self.told |= before;
        found
    }
    fn holds(&mut self, text: &str, cond: &[Tok], depth: usize) -> Result<bool, Stop> {
        let is_else = |toks: &[Tok]| matches!(toks, [t] if t.t.is_ident("else"));
        if is_else(cond) {
            return Ok(true);
        }
        // What is within `style()` is only put in where that is asked.
        let is = |t: &Token, w: &str| matches!(t, Token::Function(f) if f.eq_ignore_ascii_case(w));
        let mut i = 0;
        let mut open = false;
        while let Some(t) = cond.get(i) {
            open |= matches!(&t.t, Token::Function(f) if is_later(f));
            i = if is(&t.t, "style") {
                close_of(cond, i)
            } else {
                i
            } + 1;
        }
        let whole;
        let cond = if open {
            let inner = self.inner(text, cond, depth);
            match self.part(inner)? {
                None => return Ok(false),
                Some(t) => whole = t.0,
            }
            let toks = tokens(&whole);
            if is_else(&toks) {
                return Ok(true);
            }
            media::of_if(&whole, &toks)
        } else {
            let toks: Vec<Tok> = cond
                .iter()
                .filter(|t| t.t != Token::White)
                .cloned()
                .collect();
            media::of_if(text, &toks)
        };
        match cond {
            Some(c) => self.is_so(&c, depth),
            None => Ok(false),
        }
    }
    /// Whether a condition holds here. What nobody can answer does not.
    fn is_so(&mut self, cond: &Cond, depth: usize) -> Result<bool, Stop> {
        let mut leaves = Vec::new();
        cond.leaves(&mut leaves);
        let mut said: Vec<(*const Cond, bool)> = Vec::new();
        for c in leaves {
            let yes = match c {
                Cond::Asked(what, text) => self.src.asks(what, text),
                Cond::Style(name, want) => self.is_like(name, want.as_deref(), depth)?,
                Cond::Range(parts, signs) => self.compares(parts, signs, depth)?,
                _ => continue,
            };
            said.push((std::ptr::from_ref(c), yes));
        }
        let leaf = |c: &Cond| {
            let at = std::ptr::from_ref(c);
            said.iter().find(|s| s.0 == at).map(|s| s.1)
        };
        Ok(cond.holds(&leaf).unwrap_or(false))
    }
    /// The value of a property for a condition.
    fn value(&mut self, own: Look) -> Result<Option<Rc<str>>, Stop> {
        Ok(match own {
            Look::Is(v) => Some(v),
            Look::Told(v) => {
                self.told = true;
                Some(v)
            }
            Look::Missing => None,
            Look::Later(n) => return Err(Stop::Needs(n)),
            Look::Circle => {
                self.circle = true;
                None
            }
        })
    }
    fn is_like(&mut self, name: &str, want: Option<&str>, depth: usize) -> Result<bool, Stop> {
        let own = self.src.property(name);
        let have = self.value(own)?;
        let Some(want) = want else {
            let start = self.src.start(name).0;
            return Ok(have.is_some() && have.as_deref() != start.as_deref());
        };
        let toks = kobo_dom::token::all(want);
        let inner = self.inner(want, &toks, depth);
        let want: Option<Rc<str>> = match self.part(inner)? {
            None => return Ok(false),
            Some((t, _)) => {
                let (start, inherits) = self.src.start(name);
                match t.trim().to_ascii_lowercase().as_str() {
                    "initial" => start,
                    "unset" if !inherits => start,
                    "inherit" | "unset" => {
                        let own = self.src.further(name);
                        self.value(own)?
                    }
                    w if super::grammar::is_wide(w) => return Ok(false),
                    _ => Some(t.trim().into()),
                }
            }
        };
        Ok(match (have, want) {
            (Some(h), Some(w)) => {
                let w = self.src.read(name, &w);
                w.is_some() && self.src.read(name, &h) == w
            }
            (None, None) => true,
            _ => false,
        })
    }
    fn compares(
        &mut self,
        parts: &[String],
        signs: &[media::Cmp],
        depth: usize,
    ) -> Result<bool, Stop> {
        let mut all: Vec<(f64, &str)> = Vec::new();
        for t in parts {
            let own = match t.starts_with("--") && value::tokens(t).len() == 1 {
                true => {
                    let own = self.src.property(t);
                    self.value(own)?
                }
                false => {
                    let inner = self.inner(t, &kobo_dom::token::all(t), depth);
                    self.part(inner)?.map(|t| t.0.into())
                }
            };
            let number = own.and_then(|t| value::single(&self.src.worked_out(t.trim())));
            let Some((n, u)) = number else {
                return Ok(false);
            };
            let (u, by) = match value::unit(&u) {
                Some((u, _)) => value::canonical(u),
                None => (if u == "%" { "%" } else { "" }, 1.0),
            };
            all.push((n * by, u));
        }
        let mut pairs = signs.iter().zip(all.windows(2));
        Ok(pairs.all(|(sign, pair)| {
            let [(a, u), (b, v)] = pair[..] else {
                return false;
            };
            // Nothing is a length, too.
            let is_zero = |n: f64, u: &str, other: &str| n == 0.0 && u.is_empty() && other == "px";
            (u == v || is_zero(a, u, v) || is_zero(b, v, u)) && sign.holds(a, b)
        }))
    }
    fn call(
        &mut self,
        _name: &str,
        _text: &str,
        _args: &[Tok],
        _depth: usize,
    ) -> Result<Look, Stop> {
        Ok(Look::Missing)
    }
}
/// Whether what a condition asks about the custom properties of an element is
/// so.
pub fn is_so(cond: &Cond, src: &mut dyn Source) -> bool {
    Filler::new(src).is_so(cond, 0).unwrap_or(false)
}
/// A text with the places among siblings put in: which one the element is, and
/// how many there are.
pub fn counted(text: &str, [index, count]: [u32; 2]) -> String {
    super::grammar::rewrite(text, |cur| {
        let f = cur.function().filter(|f| is_count(f))?;
        if !cur.enter()?.done() {
            return None;
        }
        Some(if f == value::COUNTS[0] { index } else { count }.to_string())
    })
}
/// Whether two tokens would be read as something else side by side.
fn clash(a: &Token, b: &Token) -> bool {
    use Token::*;
    let word = matches!(b, Ident(_) | Function(_) | Url(_) | BadUrl);
    let amount = matches!(b, Number(_) | Percent(_) | Dimension(..));
    let minus = matches!(b, Delim('-'));
    match a {
        Ident(_) => word || amount || minus || matches!(b, Cdc | Open('(')),
        At(_) | Hash(..) | Dimension(..) => word || amount || minus || *b == Cdc,
        Delim('#') => word || amount || minus,
        Delim('-') => word || amount || minus || *b == Cdc,
        Number(_) => word || amount || matches!(b, Delim('%') | Cdc),
        Delim('@') => word || minus || *b == Cdc,
        Delim('.' | '+') => amount,
        Delim('/') => matches!(b, Delim('*')),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::{fill, Look};

    fn filled(text: &str) -> Option<String> {
        let mut look = |n: &str| match n {
            "--a" => Look::Is("foo".into()),
            "--other" => Look::Is("--a".into()),
            "--none" => Look::Is("".into()),
            _ => Look::Missing,
        };
        fill(text, &mut look).ok()
    }

    #[test]
    fn a_comment_keeps_two_words_apart_that_stood_in_different_places() {
        assert_eq!(filled("var(--a)var(--a)").as_deref(), Some("foo/**/foo"));
        assert_eq!(filled("var(--a) , 1px").as_deref(), Some("foo , 1px"));
    }
    #[test]
    fn a_text_tells_which_properties_it_may_ask_for() {
        let names = |t: &str| super::names(t).map(|all| all.join(" "));
        assert_eq!(
            names("1s var( --a, var(--b)) VAR(--\\63 )").as_deref(),
            Some("--a --b --c")
        );
        assert_eq!(names("slide 1s").as_deref(), Some(""));
        assert_eq!(names("var(var(--a))"), None);
    }
    #[test]
    fn what_to_take_instead_counts_only_when_there_is_nothing() {
        assert_eq!(filled("var(--b, var(--a))").as_deref(), Some("foo"));
        assert_eq!(filled("var(--b,)").as_deref(), Some(""));
        assert_eq!(filled("var(--b, {x, y})").as_deref(), Some("x, y"));
        assert_eq!(filled("var(--b)"), None);
    }
    #[test]
    fn a_name_may_come_from_another_property() {
        assert_eq!(filled("var(var(--other))").as_deref(), Some("foo"));
        assert_eq!(filled("var({--a})").as_deref(), Some("foo"));
        assert_eq!(filled("var(var(--a), 3px)").as_deref(), Some("3px"));
    }
}
