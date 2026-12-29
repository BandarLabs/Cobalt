//! Rules by which a site has some of its requests go past its service worker:
//! to the network at once, or to what is in its caches. A worker that is not
//! asked need not be started, which on a slow computer takes longer than many a
//! file from the network.
//!
//! A worker hands its rules in while it is installed, and has them for as long
//! as it is the same worker. They are kept with it.

use super::events;
use super::registry::registry;
use super::shelf::{self, Bytes, Loosely, Wanted, DESTS};
use crate::cloning::bytes::{In, Out};
use crate::conv;
use crate::error::dom_error;
use crate::fetch::headers;
use crate::fetch::load::Answer;
use crate::fetch::request::MODES;
use crate::net::Mode;
use crate::page::page;
use crate::url::Url;
use crate::url_pattern::Shape;
use kobo_dom::Text;
use kobo_js::atom::sym;
use kobo_js::{Res, Value, Vm};
use std::rc::Rc;

/// So many conditions the rules of a worker have in all. Each request of its
/// pages may go through every one of them.
const MOST: usize = 1024;
/// So deep they stand in one another.
const DEEPEST: usize = 10;

enum Condition {
    Address(Shape),
    Method(String),
    Mode(Mode),
    For(&'static str),
    /// Whether the worker runs already.
    Running(bool),
    /// All that stands in one object.
    All(Vec<Condition>),
    Any(Vec<Condition>),
    Not(Box<Condition>),
}
#[derive(Clone)]
enum Source {
    Network,
    Event,
    Race,
    /// The cache with this name, or the first that has it.
    Cache(Option<Text>),
}
pub struct Route {
    when: Condition,
    from: Source,
}
pub type Routes = Rc<Vec<Route>>;

impl Condition {
    /// How many objects a script has written it with.
    fn count(&self) -> usize {
        match self {
            Condition::All(c) => 1 + c.iter().map(Self::count).sum::<usize>(),
            Condition::Any(c) => c.iter().map(Self::count).sum(),
            Condition::Not(c) => c.count(),
            _ => 0,
        }
    }
}

// ---- What a worker hands in ----

/// Takes the rules of `addRoutes` for the worker that is told of an event.
/// Either all of them are taken or none.
pub fn add(vm: &mut Vm, event: u32, v: Value) -> Res<()> {
    let e = events::event(page(vm), event);
    let version = e
        .filter(|e| e.sort == events::Sort::Install)
        .map(|e| e.version);
    let found = version.and_then(|v| registry(page(vm)).see(v));
    let found = found.map(|v| {
        let before: usize = v.routes.iter().map(|r| r.when.count()).sum();
        (v.id, v.url.clone(), v.listens == Some(true), before)
    });
    let Some((version, base, listens, before)) = found else {
        let why = "Rules can only be given while the worker is installed.";
        return Err(dom_error(vm, "InvalidStateError", why));
    };
    let mut left = MOST.saturating_sub(before);
    let mut new = Vec::new();
    let is_list = match v.as_object() {
        Some(o) => !vm.get(o, sym::ITERATOR)?.is_nullish(),
        None => return Err(vm.type_error("The value is neither a rule nor a list of them.")),
    };
    if is_list {
        conv::each(vm, v, |vm, v| {
            new.push(rule(vm, v, &base, &mut left)?);
            Ok(())
        })?;
    } else {
        new.push(rule(vm, v, &base, &mut left)?);
    }
    let asks = |r: &Route| matches!(r.from, Source::Event | Source::Race);
    if !listens && new.iter().any(asks) {
        return Err(vm.type_error("The worker does not listen for requests."));
    }
    // Those that were there come first.
    page(vm).charge(new.len() * 300);
    if let Some(v) = registry(page(vm)).version(version) {
        let old = std::mem::take(&mut v.routes);
        let mut all = Rc::try_unwrap(old).unwrap_or_default();
        all.append(&mut new);
        v.routes = Rc::new(all);
    }
    Ok(())
}
fn rule(vm: &mut Vm, v: Value, base: &str, left: &mut usize) -> Res<Route> {
    if !v.is_object() {
        return Err(vm.type_error("A rule has to be an object."));
    }
    let Some(when) = conv::member(vm, v, "condition")? else {
        return Err(vm.type_error("The rule has no condition."));
    };
    vm.root(when);
    let when = condition(vm, when, base, (1, left))?;
    let Some(from) = conv::member(vm, v, "source")? else {
        return Err(vm.type_error("The rule does not say where the answer comes from."));
    };
    vm.root(from);
    let from = source(vm, from)?;
    Ok(Route { when, from })
}
fn source(vm: &mut Vm, v: Value) -> Res<Source> {
    if v.is_object() {
        let name = match conv::member(vm, v, "cacheName")? {
            Some(n) => Some(conv::text(vm, n)?),
            None => None,
        };
        return match name {
            Some(n) => Ok(Source::Cache(Some(n))),
            None => Err(vm.type_error("The source names no cache.")),
        };
    }
    let word = conv::text(vm, v)?.to_str().to_string();
    Ok(match &*word {
        "network" => Source::Network,
        "fetch-event" => Source::Event,
        "race-network-and-fetch-handler" => Source::Race,
        "cache" => Source::Cache(None),
        _ => {
            let why = format!("'{word}' is not where an answer can come from.");
            return Err(vm.type_error(&why));
        }
    })
}
fn condition(
    vm: &mut Vm,
    v: Value,
    base: &str,
    (depth, left): (usize, &mut usize),
) -> Res<Condition> {
    if !v.is_object() {
        return Err(vm.type_error("A condition has to be an object."));
    }
    if depth > DEEPEST {
        return Err(vm.type_error("The conditions stand too deep in one another."));
    }
    if *left == 0 {
        return Err(vm.type_error("There are too many conditions."));
    }
    *left -= 1;
    let mut all = Vec::new();
    // Members of a dictionary are read in the order of the alphabet.
    let mut is_joined = false;
    if let Some(v) = conv::member(vm, v, "not")? {
        vm.root(v);
        let c = condition(vm, v, base, (depth + 1, &mut *left))?;
        all.push(Condition::Not(Box::new(c)));
        is_joined = true;
    }
    if let Some(v) = conv::member(vm, v, "or")? {
        vm.root(v);
        let mut any = Vec::new();
        conv::each(vm, v, |vm, v| {
            any.push(condition(vm, v, base, (depth + 1, &mut *left))?);
            Ok(())
        })?;
        all.push(Condition::Any(any));
        is_joined = true;
    }
    if let Some(v) = conv::member(vm, v, "requestDestination")? {
        let word = conv::text(vm, v)?.to_str().to_string();
        match DESTS.iter().find(|d| **d == word) {
            Some(d) => all.push(Condition::For(d)),
            None => return Err(vm.type_error(&format!("Nothing is fetched for '{word}'."))),
        }
    }
    if let Some(v) = conv::member(vm, v, "requestMethod")? {
        let word = headers::byte_string(vm, v)?;
        match headers::method(&word) {
            Ok(m) => all.push(Condition::Method(m)),
            Err(why) => return Err(vm.type_error(why)),
        }
    }
    if let Some(v) = conv::member(vm, v, "requestMode")? {
        let word = conv::text(vm, v)?.to_str().to_string();
        match MODES.iter().find(|m| m.0 == word) {
            Some(m) => all.push(Condition::Mode(m.1)),
            None => return Err(vm.type_error(&format!("'{word}' is not the mode of a request."))),
        }
    }
    if let Some(v) = conv::member(vm, v, "runningStatus")? {
        let word = conv::text(vm, v)?.to_str().to_string();
        match &*word {
            "running" => all.push(Condition::Running(true)),
            "not-running" => all.push(Condition::Running(false)),
            _ => return Err(vm.type_error(&format!("A worker cannot be '{word}'."))),
        }
    }
    if let Some(v) = conv::member(vm, v, "urlPattern")? {
        vm.root(v);
        let shape = Shape::given(vm, v, base)?;
        // An expression can take as long as it likes, and here nobody is there
        // to stop it.
        if shape.has_expression() {
            return Err(vm.type_error("The pattern cannot have regular expressions here."));
        }
        all.push(Condition::Address(shape));
    }
    if all.is_empty() {
        return Err(vm.type_error("The condition is empty."));
    }
    if is_joined && all.len() > 1 {
        return Err(vm.type_error("Neither 'or' nor 'not' can stand beside something else."));
    }
    Ok(Condition::All(all))
}

// ---- What becomes of a request ----

/// What a request is held against the rules by.
struct Question {
    url: Url,
    text: String,
    method: String,
    mode: Mode,
    dest: &'static str,
    is_running: bool,
}
fn holds(vm: &mut Vm, c: &Condition, q: &Question) -> bool {
    match c {
        Condition::Address(shape) => shape.fits(vm, &q.url),
        Condition::Method(m) => *m == q.method,
        Condition::Mode(m) => *m == q.mode,
        Condition::For(d) => *d == q.dest,
        Condition::Running(is) => *is == q.is_running,
        Condition::All(all) => all.iter().all(|c| holds(vm, c, q)),
        Condition::Any(any) => any.iter().any(|c| holds(vm, c, q)),
        Condition::Not(c) => !holds(vm, c, q),
    }
}
/// Where the answer to a request is to come from.
pub enum Goes {
    /// The worker is asked, and when `races` is set the network with it.
    Worker {
        races: bool,
    },
    /// The worker has no part in it.
    Past,
    Kept(Box<Answer>, Option<Bytes>),
}
/// Finds out where the answer to a request on the wire comes from, for which a
/// worker would be asked.
pub fn way(vm: &mut Vm, version: u32, wire: u64) -> Goes {
    let Some(v) = registry(page(vm)).see(version) else {
        return Goes::Worker { races: false };
    };
    let (routes, is_running) = (v.routes.clone(), v.worker.is_some());
    // A worker that does not listen is only looked at for its rules.
    let usual = match v.listens {
        Some(false) => Goes::Past,
        _ => Goes::Worker { races: false },
    };
    if routes.is_empty() {
        return usual;
    }
    let on_wire = page(vm).wire.clone();
    let asked = on_wire.borrow().caught(wire).and_then(|c| {
        let mode = c.by.about.as_ref().map_or(c.request.mode, |a| a.mode);
        let q = Question {
            url: Url::parse(&c.request.url, None)?,
            text: c.request.url.clone(),
            method: c.request.method.to_string(),
            mode,
            dest: c.request.dest,
            is_running,
        };
        Some((q, c.request.headers.clone()))
    });
    let Some((q, headers)) = asked else {
        return usual;
    };
    let found = routes.iter().find(|r| holds(vm, &r.when, &q));
    let name = match found.map(|r| r.from.clone()) {
        None => return usual,
        Some(Source::Network) => return Goes::Past,
        Some(Source::Event) => return Goes::Worker { races: false },
        Some(Source::Race) => return Goes::Worker { races: true },
        Some(Source::Cache(name)) => name,
    };
    let key = registry(page(vm)).owner(version).map(|r| r.key.clone());
    let (Some(key), "GET") = (key, &*q.method) else {
        return Goes::Past;
    };
    let want = Wanted {
        url: q.text,
        headers,
    };
    for s in shelf::all(vm, &key) {
        if name.as_ref().is_some_and(|n| *n != shelf::name(&s)) {
            continue;
        }
        let at = shelf::first(vm, &s, &want, Loosely::default());
        if let Some((answer, body)) = at.and_then(|at| shelf::answer(vm, &s, at)) {
            return Goes::Kept(Box::new(answer), body);
        }
    }
    Goes::Past
}

// ---- What is kept of them ----

fn write_condition(o: &mut Out, c: &Condition) {
    match c {
        Condition::Address(shape) => {
            o.byte(0);
            let (texts, is_loose) = shape.texts();
            o.byte(u8::from(is_loose));
            for t in texts {
                o.bytes(t.as_bytes());
            }
        }
        Condition::Method(m) => {
            o.byte(1);
            o.bytes(m.as_bytes());
        }
        Condition::Mode(m) => {
            o.byte(2);
            o.byte(MODES.iter().position(|x| x.1 == *m).unwrap_or(0) as u8);
        }
        Condition::For(d) => {
            o.byte(3);
            o.byte(DESTS.iter().position(|x| x == d).unwrap_or(0) as u8);
        }
        Condition::Running(is) => {
            o.byte(4);
            o.byte(u8::from(*is));
        }
        Condition::All(all) | Condition::Any(all) => {
            o.byte(if matches!(c, Condition::All(_)) { 5 } else { 6 });
            o.count(all.len());
            all.iter().for_each(|c| write_condition(o, c));
        }
        Condition::Not(c) => {
            o.byte(7);
            write_condition(o, c);
        }
    }
}
fn read_condition(vm: &mut Vm, i: &mut In, depth: usize) -> Option<Condition> {
    // Each has one object around what it says, and `or` and `not` one more.
    if depth > DEEPEST * 2 + 2 {
        return None;
    }
    let string = |i: &mut In| String::from_utf8(i.bytes()?.to_vec()).ok();
    Some(match i.byte()? {
        0 => {
            let is_loose = i.byte()? != 0;
            let mut texts: [String; 8] = Default::default();
            for t in &mut texts {
                *t = string(i)?;
            }
            Condition::Address(Shape::kept(vm, texts, is_loose)?)
        }
        1 => Condition::Method(string(i)?),
        2 => Condition::Mode(MODES.get(usize::from(i.byte()?))?.1),
        3 => Condition::For(DESTS.get(usize::from(i.byte()?))?),
        4 => Condition::Running(i.byte()? != 0),
        5 => Condition::All(i.list(|i| read_condition(vm, i, depth + 1))?),
        6 => Condition::Any(i.list(|i| read_condition(vm, i, depth + 1))?),
        7 => Condition::Not(Box::new(read_condition(vm, i, depth + 1)?)),
        _ => return None,
    })
}
pub fn write(routes: &Routes) -> Vec<u8> {
    let mut o = Out::default();
    o.count(routes.len());
    for r in routes.iter() {
        write_condition(&mut o, &r.when);
        match &r.from {
            Source::Network => o.byte(0),
            Source::Event => o.byte(1),
            Source::Race => o.byte(2),
            Source::Cache(None) => o.byte(3),
            Source::Cache(Some(name)) => {
                o.byte(4);
                o.text(name);
            }
        }
    }
    o.0
}
/// Reads the same back. `None` when it is not what was written.
pub fn read(vm: &mut Vm, bytes: &[u8]) -> Option<Routes> {
    let mut i = In(bytes);
    let all = i.list(|i| {
        let when = read_condition(vm, i, 0)?;
        let from = match i.byte()? {
            0 => Source::Network,
            1 => Source::Event,
            2 => Source::Race,
            3 => Source::Cache(None),
            4 => Source::Cache(Some(i.text()?)),
            _ => return None,
        };
        Some(Route { when, from })
    })?;
    Some(Rc::new(all))
}
