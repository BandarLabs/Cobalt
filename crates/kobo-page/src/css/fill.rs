//! Putting in what `var()` and other functions stand for whose value is only
//! known at the element: `env()`, `attr()`, `if()`, `inherit()` and those that
//! a page makes itself.

use super::decl::{keepable, verbatim};
use super::media::{self, Cond};
use super::value::{self, close_of, tokens};
use kobo_dom::token::{Tok, Token};
use std::cell::Cell;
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
    /// A number from 0 to nearly 1, the same one whenever the same is asked.
    fn draw(&mut self, _lot: &Lot) -> f64 {
        0.0
    }
    /// A function that the page has made.
    fn made(&mut self, _name: &str) -> Option<Rc<Made>> {
        None
    }
}
/// Who shares a number that is drawn: everybody who asks with the same name,
/// or only the same element, property and place in its value.
#[derive(Default, Debug, Hash)]
pub struct Lot {
    pub name: Option<String>,
    pub element: bool,
    pub property: bool,
    pub index: Option<u32>,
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
    /// A name put together from parts.
    Ident,
    /// One of several values, and a number between two, drawn by lot.
    Item,
    Random,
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
        ("ident", Which::Ident),
        ("random-item", Which::Item),
        ("random", Which::Random),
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
    // What to take instead has to be able to stand in a declaration.
    let has_two = matches!(
        which(name),
        Some(Which::Env | Which::Var | Which::Inherit | Which::Attribute)
    );
    if has_two && !arguments(args).is_some_and(|(_, b)| b.is_none_or(keepable)) {
        return false;
    }
    match which(name) {
        None => true,
        Some(Which::Env) => arguments(args).is_some_and(|a| matches!(a.0[0].t, Token::Ident(_))),
        Some(Which::Var) => true,
        Some(Which::Inherit) => arguments(args).is_some_and(|(n, _)| {
            is_later(n) || matches!(n, [Tok { t: Token::Ident(n), .. }] if n.starts_with("--"))
        }),
        Some(Which::Attribute) => {
            arguments(args).is_some_and(|(a, _)| is_later(a) || asked_of(src, a).is_some())
        }
        Some(Which::If) => branches(args).is_some(),
        Some(Which::Ident) => {
            let alone = |t: &Tok| !matches!(t.t, Token::Open('{') | Token::Comma);
            let is_one = split(args, &Token::Comma).len() == 1;
            !trim(args).is_empty() && keepable(args) && is_one && args.iter().all(alone)
        }
        Some(Which::Item) => {
            let all = split(args, &Token::Comma);
            let good = |a: &&[Tok]| one_given(a).is_some();
            all.len() > 1 && !trim(all[0]).is_empty() && all.iter().all(good)
        }
        Some(Which::Random) => {
            let all = split(args, &Token::Comma);
            (2..=4).contains(&all.len()) && all.iter().all(|a| !trim(a).is_empty() && keepable(a))
        }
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
        // White space at the end stays, as it does in what stands around it.
        let value = &part[colon + 1..];
        let from = value.iter().position(|t| t.t != Token::White);
        out.push((trim(&part[..colon]), &value[from.unwrap_or(0)..]));
    }
    Some(out)
}
/// The arguments of a function that a page has made.
fn given<'a, 's>(toks: &'a [Tok<'s>]) -> Option<Vec<&'a [Tok<'s>]>> {
    if trim(toks).is_empty() {
        return Some(Vec::new());
    }
    let all = split(toks, &Token::Comma).into_iter();
    all.map(|part| one_given(part).filter(|p| !p.is_empty()))
        .collect()
}
/// An argument without the braces that may be around it.
fn one_given<'a, 's>(part: &'a [Tok<'s>]) -> Option<&'a [Tok<'s>]> {
    let part = trim(part);
    let inner = match part.first().map(|t| &t.t) {
        Some(Token::Open('{')) => bare(part)?,
        _ if split(part, &Token::Open('{')).len() > 1 => return None,
        _ => part,
    };
    keepable(inner).then_some(inner)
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
/// How many functions of the page may be called for one value.
const MANY: u32 = 4096;
struct Filler<'s> {
    src: &'s mut dyn Source,
    circle: bool,
    /// Something from an attribute was looked at.
    told: bool,
    /// It is asked whether a container is as somebody says.
    is_container: bool,
    /// The attributes whose text is being read.
    attributes: Vec<String>,
    /// The first of them that leads back to itself, by its place there. None
    /// of those from there on comes to anything.
    round: Option<usize>,
    /// How many times something was drawn for this value.
    lots: u32,
    calls: Calls,
}
/// The functions of the page a value is in, from the outermost on.
#[derive(Clone)]
struct Calls {
    way: Vec<Rc<str>>,
    /// How many more may be called for one value, as each may call others more
    /// than once.
    left: Rc<Cell<u32>>,
    /// The first in the way that was called again from within.
    again: Rc<Cell<usize>>,
}
impl<'s> Filler<'s> {
    fn new(src: &'s mut dyn Source) -> Filler<'s> {
        Filler {
            src,
            circle: false,
            told: false,
            is_container: false,
            attributes: Vec::new(),
            round: None,
            lots: 0,
            calls: Calls {
                way: Vec::new(),
                left: Rc::new(Cell::new(MANY)),
                again: Rc::new(Cell::new(usize::MAX)),
            },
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
            match kind {
                Which::If => {
                    self.branch(text, args, depth, out)?;
                    continue;
                }
                Which::Item => {
                    self.item(text, args, depth, out)?;
                    continue;
                }
                _ => {}
            }
            let (own, rest) = match (kind, name) {
                (Which::Ident, _) => (self.ident(text, args, depth)?, None),
                (Which::Random, _) => (self.random(text, args, depth)?, None),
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
        // Which property it is tells of an attribute that its name comes from.
        let mut told = false;
        let (text, what) = if what.iter().all(is_whole) {
            (text, what.to_vec())
        } else {
            let inner = self.inner(text, what, depth);
            match self.part(inner)? {
                None => return Ok(Look::Missing),
                Some(t) => (whole, told) = t,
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
        let look = match kind {
            Which::Var if is_custom => self.src.property(n),
            Which::Inherit if is_custom => self.src.further(n),
            // No part of the screen is covered here.
            Which::Env if n.starts_with("safe-area-inset-") => Look::Is("0px".into()),
            _ => Look::Missing,
        };
        Ok(match look {
            Look::Is(v) if told => Look::Told(v),
            look => look,
        })
    }
    /// The name that `ident()` puts together.
    fn ident(&mut self, text: &str, args: &[Tok], depth: usize) -> Result<Look, Stop> {
        let (whole, told) = self.inner(text, args, depth)?;
        let whole = self.src.worked_out(&whole);
        let mut name = String::new();
        for t in kobo_dom::token::all(&whole) {
            match &t.t {
                Token::White => {}
                Token::Ident(s) | Token::Str(s) => name.push_str(s),
                Token::Number(n) if n.value.fract() == 0.0 => name += &value::number(n.value),
                _ => return Err(Stop::Nothing),
            }
        }
        if name.is_empty() {
            return Err(Stop::Nothing);
        }
        let mut out = String::new();
        kobo_dom::token::write_ident(&mut out, &name);
        let out = out.into();
        Ok(if told { Look::Told(out) } else { Look::Is(out) })
    }
    /// What is drawn for a key, from 0 to nearly 1, and whether the key has
    /// something from an attribute in it. `None` for what is no key.
    fn lot(&mut self, text: &str, key: &[Tok], depth: usize) -> Result<Option<(f64, bool)>, Stop> {
        let key = one_given(key).ok_or(Stop::Nothing)?;
        let (whole, told) = self.inner(text, key, depth)?;
        let whole = self.src.worked_out(&whole);
        let toks = tokens(&whole);
        if let [f, Tok {
            t: Token::Number(n),
            ..
        }] = &toks[..]
        {
            let fits = f.t.is_ident("fixed") && (0.0..=1.0).contains(&n.value);
            return Ok(fits.then_some((n.value.min(1.0 - 1e-9), told)));
        }
        let mut lot = Lot::default();
        for t in &toks {
            let Token::Ident(w) = &t.t else {
                return Ok(None);
            };
            let was = match &*w.to_ascii_lowercase() {
                "auto" if toks.len() == 1 => {
                    (lot.element, lot.property, lot.index) = (true, true, Some(self.lots));
                    false
                }
                "element-scoped" => std::mem::replace(&mut lot.element, true),
                "property-scoped" => std::mem::replace(&mut lot.property, true),
                "property-index-scoped" => {
                    lot.index = Some(self.lots);
                    std::mem::replace(&mut lot.property, true)
                }
                n if n.starts_with("--") => lot.name.replace(w.to_string()).is_some(),
                _ => return Ok(None),
            };
            if was {
                return Ok(None);
            }
        }
        if toks.is_empty() {
            return Ok(None);
        }
        self.lots += 1;
        Ok(Some((self.src.draw(&lot), told)))
    }
    /// Puts in one of the values of `random-item()`.
    fn item(
        &mut self,
        text: &str,
        args: &[Tok],
        depth: usize,
        out: &mut Built,
    ) -> Result<(), Stop> {
        let all = split(args, &Token::Comma);
        let (key, items) = all.split_first().ok_or(Stop::Nothing)?;
        let (at, told) = self.lot(text, key, depth)?.ok_or(Stop::Nothing)?;
        let i = (at * items.len() as f64) as usize;
        let one = items.get(i).and_then(|one| one_given(one));
        let one = one.ok_or(Stop::Nothing)?;
        let from = out.text.len();
        self.put(text, one, depth + 1, out)?;
        if told {
            out.told.push(from..out.text.len());
        }
        Ok(())
    }
    /// A number between two others, or one of the steps from the first to the
    /// second.
    fn random(&mut self, text: &str, args: &[Tok], depth: usize) -> Result<Look, Stop> {
        let mut all = split(args, &Token::Comma);
        let begins_key = |a: &[Tok]| match trim(a).first().map(|t| &t.t) {
            Some(Token::Ident(w)) => !w.eq_ignore_ascii_case("by"),
            Some(Token::Open('{')) => true,
            _ => false,
        };
        let key = begins_key(all[0]).then(|| all.remove(0));
        let drawn = match key {
            Some(key) => self.lot(text, key, depth)?,
            None => self.lot("auto", &kobo_dom::token::all("auto"), depth)?,
        };
        let (at, mut told) = drawn.ok_or(Stop::Nothing)?;
        let mut parts = Vec::new();
        for a in &all {
            let a = match trim(a) {
                [by, rest @ ..] if parts.len() == 2 && by.t.is_ident("by") => trim(rest),
                a => a,
            };
            let (t, from_attribute) = self.inner(text, a, depth)?;
            told |= from_attribute;
            parts.push(t);
        }
        let sum: Rc<str> = match &parts[..] {
            [low, high] => {
                format!("calc(({low}) + (max({high}, {low}) - ({low})) * {at})")
            }
            [low, high, step] => format!(
                "min(max({high}, {low}), ({low}) + \
                 round(down, (max({high}, {low}) - ({low}) + ({step})) * {at}, {step}))"
            ),
            _ => return Err(Stop::Nothing),
        }
        .into();
        Ok(if told { Look::Told(sum) } else { Look::Is(sum) })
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
            // Of a container it is asked as if nothing had been said, which is
            // like nothing. In a value it is no question at all.
            None if !self.is_container => return Ok(false),
            None => None,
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
    /// What a function of the page gives for these arguments.
    fn call(&mut self, name: &str, text: &str, args: &[Tok], depth: usize) -> Result<Look, Stop> {
        let args = given(args).ok_or(Stop::Nothing)?;
        // One that calls itself, by whatever way, comes to nothing.
        let again = self.calls.again.clone();
        if let Some(i) = self.calls.way.iter().position(|c| **c == *name) {
            again.set(again.get().min(i));
            return Ok(Look::Circle);
        }
        let left = &self.calls.left;
        left.set(left.get().checked_sub(1).ok_or(Stop::Nothing)?);
        let Some(made) = self.src.made(name).filter(|m| args.len() <= m.takes.len()) else {
            return Ok(Look::Missing);
        };
        let mut known: Vec<(Rc<str>, Given)> = Vec::new();
        let starts = made.takes.iter();
        let starts = starts
            .map(|t| (t.name.clone(), t.instead.clone()))
            .collect();
        for (i, takes) in made.takes.iter().enumerate() {
            let mut own = Given::Nothing;
            if let Some(arg) = args.get(i) {
                let inner = self.inner(text, arg, depth);
                if let Some((t, told)) = self.part(inner)? {
                    own = self.fits(&takes.syntax, &t, told);
                }
            }
            if matches!(own, Given::Nothing) {
                if let Some(t) = &takes.instead {
                    own = Given::Later(t.clone(), takes.syntax.clone());
                }
            }
            known.push((takes.name.clone(), own));
        }
        for (n, t) in &made.says {
            known.retain(|k| k.0 != *n);
            known.push((n.clone(), Given::Later(t.clone(), "*".into())));
        }
        let mut calls = self.calls.clone();
        calls.way.push(name.into());
        let mut frame = Frame {
            around: &mut *self.src,
            known,
            starts,
            way: Vec::new(),
            round: None,
            calls,
            depth: depth + 1,
            stop: None,
        };
        let look = frame.come_to(super::decl::RESULT);
        // What nobody asks for may call the function again all the same.
        let names: Vec<_> = frame.known.iter().map(|k| k.0.clone()).collect();
        for name in names {
            frame.come_to(&name);
        }
        if let Some(n) = frame.stop {
            return Err(Stop::Needs(n));
        }
        let own = self.calls.way.len();
        if again.get() <= own {
            if again.get() == own {
                again.set(usize::MAX);
            }
            return Ok(Look::Missing);
        }
        let own = match look {
            Look::Is(t) => self.fits(&made.returns, &t, false),
            Look::Told(t) => self.fits(&made.returns, &t, true),
            _ => Given::Nothing,
        };
        Ok(match own {
            Given::Is(t, true) => Look::Told(t),
            Given::Is(t, false) => Look::Is(t),
            _ => Look::Missing,
        })
    }
    /// A value of a type as it is here.
    fn fits(&mut self, syntax: &str, text: &str, told: bool) -> Given {
        let read = match syntax.trim() {
            "*" => Some(text.trim().to_string()),
            s => self.src.typed(s, text),
        };
        read.map_or(Given::Nothing, |t| Given::Is(t.into(), told))
    }
}
/// What is known of a name in a function.
#[derive(Clone)]
enum Given {
    /// A value, and whether there is something from an attribute in it.
    Is(Rc<str>, bool),
    /// One of a type that nobody has asked for yet.
    Later(Rc<str>, String),
    Nothing,
}
/// A function that is being worked out: it knows its arguments and what it says
/// itself, and of the rest what is known where it was called.
struct Frame<'s> {
    around: &'s mut dyn Source,
    known: Vec<(Rc<str>, Given)>,
    /// What its arguments are where nothing is given for them.
    starts: Vec<(Rc<str>, Option<Rc<str>>)>,
    /// The names that are being worked out, each because of the one before.
    way: Vec<Rc<str>>,
    /// The first of these that leads back to itself. None of those from there
    /// on comes to anything.
    round: Option<usize>,
    calls: Calls,
    depth: usize,
    /// What has to be known before any of this can be.
    stop: Option<Rc<str>>,
}
impl Frame<'_> {
    fn come_to(&mut self, name: &str) -> Look {
        let Some(at) = self.known.iter().position(|k| *k.0 == *name) else {
            return match name.starts_with("--") {
                true => self.around.property(name),
                false => Look::Missing,
            };
        };
        let (name, own) = self.known[at].clone();
        let (text, syntax) = match own {
            Given::Is(t, false) => return Look::Is(t),
            Given::Is(t, true) => return Look::Told(t),
            Given::Nothing => return Look::Missing,
            Given::Later(t, s) => (t, s),
        };
        let here = self.way.len();
        let depth = self.depth + here;
        if let Some(i) = self.way.iter().position(|w| *w == name) {
            self.round = Some(self.round.map_or(i, |r| r.min(i)));
            return Look::Circle;
        }
        if depth > DEEP {
            return Look::Missing;
        }
        self.way.push(name.clone());
        let word = text.trim().to_ascii_lowercase();
        let made = match &*word {
            "initial" => Ok(None),
            "inherit" | "unset" if &*name != super::decl::RESULT => {
                match self.around.property(&name) {
                    Look::Is(t) => Ok(Some((t.to_string(), false))),
                    Look::Told(t) => Ok(Some((t.to_string(), true))),
                    Look::Later(n) => Err(Stop::Needs(n)),
                    _ => Ok(None),
                }
            }
            _ => {
                let calls = self.calls.clone();
                let mut filler = Filler::new(self);
                filler.calls = calls;
                let toks = kobo_dom::token::all(&text);
                let inner = filler.inner(&text, &toks, depth);
                let went_round = filler.circle;
                let inner = filler.part(inner);
                inner.map(|t| t.filter(|_| !went_round))
            }
        };
        self.way.pop();
        let in_circle = self.round.is_some_and(|r| r <= here);
        let is_first = self.round == Some(here);
        if is_first {
            self.round = None;
        }
        let own = match made {
            Err(Stop::Needs(n)) => {
                self.stop.get_or_insert(n.clone());
                return Look::Later(n);
            }
            Ok(Some((t, told))) if !in_circle => {
                let read = match syntax.trim() {
                    "*" => Some(t.trim().to_string()),
                    s => self.around.typed(s, &t),
                };
                read.map_or(Given::Nothing, |t| Given::Is(t.into(), told))
            }
            _ => Given::Nothing,
        };
        let look = match &own {
            Given::Is(t, false) => Look::Is(t.clone()),
            Given::Is(t, true) => Look::Told(t.clone()),
            _ if in_circle && !is_first => return Look::Circle,
            _ => Look::Missing,
        };
        self.known[at].1 = own;
        look
    }
}
impl Source for Frame<'_> {
    fn property(&mut self, name: &str) -> Look {
        self.come_to(name)
    }
    /// What is further out is where the function was called.
    fn further(&mut self, name: &str) -> Look {
        self.around.property(name)
    }
    fn start(&mut self, name: &str) -> (Option<Rc<str>>, bool) {
        match self.known.iter().any(|k| *k.0 == *name) {
            true => {
                let start = self.starts.iter().find(|s| *s.0 == *name);
                (start.and_then(|s| s.1.clone()), true)
            }
            false => self.around.start(name),
        }
    }
    fn attribute(&mut self, name: &str) -> Option<String> {
        self.around.attribute(name)
    }
    fn read(&mut self, name: &str, text: &str) -> Option<String> {
        match self.known.iter().any(|k| *k.0 == *name) {
            true => Some(text.trim().into()),
            false => self.around.read(name, text),
        }
    }
    fn typed(&mut self, syntax: &str, text: &str) -> Option<String> {
        self.around.typed(syntax, text)
    }
    fn worked_out(&mut self, text: &str) -> String {
        self.around.worked_out(text)
    }
    fn asks(&mut self, what: &str, text: &str) -> bool {
        self.around.asks(what, text)
    }
    fn draw(&mut self, lot: &Lot) -> f64 {
        self.around.draw(lot)
    }
    fn made(&mut self, name: &str) -> Option<Rc<Made>> {
        self.around.made(name)
    }
}
/// Whether what a condition asks about the custom properties of an element is
/// so.
pub fn is_so(cond: &Cond, src: &mut dyn Source) -> bool {
    let mut filler = Filler::new(src);
    filler.is_container = true;
    filler.is_so(cond, 0).unwrap_or(false)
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
