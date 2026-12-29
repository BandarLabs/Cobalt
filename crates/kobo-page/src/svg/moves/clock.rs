//! When movements in drawings are at work: what their attributes say of time,
//! and what that comes to.

use super::super::is;
use super::{attr, fine};
use kobo_dom::{ns, Dom, NodeId};
use std::collections::HashMap;
use std::rc::Rc;

/// The name under which `animateMotion` is found, which has no attribute.
pub const MOTION: &str = "#motion";

/// One of the times in `begin` and `end`.
#[derive(Clone, PartialEq, Debug)]
pub enum Cond {
    At(f64),
    /// When another movement does something, which is found by its name.
    After {
        id: String,
        /// Its place among those of the drawing.
        of: Option<usize>,
        what: Edge,
        by: f64,
    },
    /// When something happens to an element, or without a name to the one that
    /// is moved.
    Event {
        of: Option<String>,
        name: String,
        by: f64,
    },
    /// When a script says so.
    Never,
}
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Edge {
    Begin,
    End,
    Repeat(u32),
}
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Restart {
    Always,
    WhenNotActive,
    Never,
}
/// What the attributes of a movement say.
#[derive(Clone, Debug)]
pub struct Spec {
    pub node: NodeId,
    pub target: Option<NodeId>,
    /// The attribute that it changes, or [`MOTION`].
    pub name: Rc<str>,
    pub begins: Vec<Cond>,
    pub ends: Vec<Cond>,
    /// There is an `end`, even if it cannot be read.
    has_end: bool,
    /// How long it takes once. Without that it does not go on by itself.
    pub simple: Option<f64>,
    count: Option<f64>,
    repeat_for: Option<f64>,
    least: f64,
    most: f64,
    pub restart: Restart,
    pub stays: bool,
}
/// `1:02:03.5`, `02:30`, `1.5s` and so on, in seconds.
pub fn clock(t: &str) -> Option<f64> {
    let digits = |t: &str| !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit());
    let decimal = |t: &str| match t.split_once('.') {
        Some((a, b)) => digits(a) && digits(b),
        None => digits(t),
    };
    let parts: Vec<&str> = t.split(':').collect();
    // Of minutes and seconds there are two digits and never more than 59.
    let small = |t: &str| {
        let whole = t.split('.').next().unwrap_or("");
        let v: f64 = t.parse().ok().filter(|_| decimal(t) && whole.len() == 2)?;
        (v < 60.0).then_some(v)
    };
    let out = match parts[..] {
        [one] => {
            let unit = one.trim_start_matches(|c: char| c.is_ascii_digit() || c == '.');
            let each = match unit {
                "h" => 3600.0,
                "min" => 60.0,
                "" | "s" => 1.0,
                "ms" => 1e-3,
                _ => return None,
            };
            let n = &one[..one.len() - unit.len()];
            n.parse::<f64>().ok().filter(|_| decimal(n))? * each
        }
        [m, s] => small(m).filter(|_| digits(m))? * 60.0 + small(s)?,
        [h, m, s] => {
            let h: f64 = h.parse().ok().filter(|_| digits(h))?;
            h * 3600.0 + small(m).filter(|_| digits(m))? * 60.0 + small(s)?
        }
        _ => return None,
    };
    Some(fine(out))
}
/// The same with a sign, after which there may be room.
fn offset(t: &str) -> Option<f64> {
    let t = t.trim();
    match t.strip_prefix('-') {
        Some(t) => clock(t.trim_start()).map(|t| -t),
        None => clock(t.strip_prefix('+').unwrap_or(t).trim_start()),
    }
}
fn cond(t: &str) -> Option<Cond> {
    let t = t.trim();
    if t == "indefinite" {
        return Some(Cond::Never);
    }
    if t.starts_with(|c: char| c.is_ascii_digit() || matches!(c, '+' | '-')) {
        return offset(t).map(Cond::At);
    }
    // A name may hold a sign itself, with a stroke before it or without.
    let mut name = t;
    let mut by = 0.0;
    for (i, _) in t.char_indices().filter(|c| matches!(c.1, '+' | '-')) {
        if t[..i].ends_with('\\') {
            continue;
        }
        if let Some(o) = offset(&t[i..]) {
            (name, by) = (t[..i].trim_end(), o);
            break;
        }
    }
    let mut dot = None;
    let mut is_told = false;
    for (i, c) in name.char_indices() {
        match c {
            '\\' => is_told = !is_told,
            '.' if !is_told => {
                dot = Some(i);
                break;
            }
            _ => is_told = false,
        }
    }
    let plain = |t: &str| t.replace('\\', "");
    let (id, what) = match dot {
        Some(i) => (Some(plain(&name[..i])), &name[i + 1..]),
        None => (None, name),
    };
    if what.is_empty() || what.contains(char::is_whitespace) {
        return None;
    }
    // A key that goes with a letter. Nobody presses one here, so it is a time
    // that never comes, and not the name of an event.
    let is_key = |t: &str| t.eq_ignore_ascii_case("accesskey(");
    if id.is_none() && what.ends_with(')') && what.get(..10).is_some_and(is_key) {
        return Some(Cond::Never);
    }
    let edge = match what {
        "begin" => Some(Edge::Begin),
        "end" => Some(Edge::End),
        w => {
            let n = w.strip_prefix("repeat(").and_then(|w| w.strip_suffix(')'));
            // The first round is no repetition.
            let n = n.and_then(|n| n.parse().ok()).filter(|n| *n > 0);
            n.map(Edge::Repeat)
        }
    };
    match (id, edge) {
        (Some(id), Some(what)) => Some(Cond::After {
            id,
            of: None,
            what,
            by,
        }),
        _ if what.contains('(') => None,
        (of, _) => Some(Cond::Event {
            of,
            name: plain(what),
            by,
        }),
    }
}
/// The element that a movement is about: the one that it names, or else the
/// one that it is in.
pub fn target(dom: &Dom, n: NodeId) -> Option<NodeId> {
    let Some(address) = super::super::written(dom, n, "href") else {
        return dom.parent(n).filter(|&p| dom.is_element(p));
    };
    let id = address.trim().strip_prefix('#')?;
    dom.by_id(dom.root(n), &id.into())
}
impl Spec {
    pub fn read(dom: &Dom, n: NodeId) -> Spec {
        let get = |name: &str| attr(dom, n, name);
        let conds = |t: &str| t.split(';').filter_map(cond).collect::<Vec<_>>();
        let begins = match get("begin").filter(|t| !t.is_empty()) {
            Some(t) => conds(&t),
            None => vec![Cond::At(0.0)],
        };
        let end = get("end").filter(|t| !t.is_empty());
        let forever = |t: &str| t == "indefinite";
        let time = |name: &str| {
            let t = get(name)?;
            match forever(&t) {
                true => Some(f64::INFINITY),
                false => clock(&t).filter(|t| *t > 0.0),
            }
        };
        let count = get("repeatCount").and_then(|t| match forever(&t) {
            true => Some(f64::INFINITY),
            false => t.parse().ok().filter(|n: &f64| *n > 0.0 && n.is_finite()),
        });
        let (least, most) = (time("min").unwrap_or(0.0), time("max"));
        let most = most.unwrap_or(f64::INFINITY);
        let (least, most) = match least <= most {
            true => (least, most),
            false => (0.0, f64::INFINITY),
        };
        let target = target(dom, n).filter(|&t| {
            let e = dom.element(t);
            e.is_some_and(|e| e.name.ns == ns!(svg))
        });
        let name = match is(dom, n, "animateMotion") {
            true => MOTION.into(),
            false => {
                let name = get("attributeName").unwrap_or_default();
                name.rsplit(':').next().unwrap_or_default().into()
            }
        };
        Spec {
            node: n,
            target,
            name,
            begins,
            has_end: end.is_some(),
            ends: end.map(|t| conds(&t)).unwrap_or_default(),
            simple: time("dur").filter(|t| t.is_finite()),
            count,
            repeat_for: time("repeatDur"),
            least,
            most,
            restart: match get("restart").as_deref() {
                Some("never") => Restart::Never,
                Some("whenNotActive") => Restart::WhenNotActive,
                _ => Restart::Always,
            },
            stays: get("fill").is_some_and(|f| f == "freeze"),
        }
    }
    /// How often it goes round, unless something ends it before.
    pub fn many(&self) -> f64 {
        let by_time = self.repeat_for.zip(self.simple).map(|(t, s)| t / s);
        match (self.count, by_time) {
            (Some(a), Some(b)) => a.min(b),
            (a, b) => a.or(b).unwrap_or(1.0),
        }
    }
    /// How long it goes on with that.
    fn whole(&self) -> f64 {
        match (self.simple, self.repeat_for) {
            (Some(s), _) => fine(s * self.many()),
            (None, Some(t)) => t,
            (None, None) => f64::INFINITY,
        }
    }
    /// The way it has gone at a time after its beginning, as a part of one
    /// round and how many rounds were before it. `None` when nothing is left of
    /// it.
    pub fn round(&self, since: f64, is_on: bool) -> Option<(f64, f64)> {
        let whole = self.whole();
        let is_over = since >= whole;
        if (is_over || !is_on) && !self.stays {
            return None;
        }
        let since = since.min(whole);
        let Some(simple) = self.simple else {
            return Some((0.0, 0.0));
        };
        let mut round = (since / simple).floor();
        let mut part = (since - round * simple) / simple;
        // At the end it stays there, and does not begin another round.
        if (is_over || !is_on) && part < 1e-9 && round > 0.0 {
            (round, part) = (round - 1.0, 1.0);
        }
        Some((part, round))
    }
}
/// From when to when each movement of a drawing is at work.
#[derive(Default)]
pub struct Whens {
    all: Vec<Vec<(f64, f64)>>,
    /// So far they are known.
    upto: Option<f64>,
    /// Two that begin each other may go on without end.
    steps: usize,
}
/// Nobody follows more than so many rounds of movements that begin each other.
const STEPS: usize = 3000;

impl Whens {
    pub fn of(&self, i: usize) -> &[(f64, f64)] {
        self.all.get(i).map_or(&[], |w| w)
    }
    /// The last one that has begun at a time.
    pub fn at(&self, i: usize, t: f64) -> Option<(f64, f64)> {
        self.of(i).iter().rev().find(|w| w.0 <= t).copied()
    }
    /// Finds out what is at work up to a time, and what comes next after it.
    pub fn go_on(&mut self, specs: &[Spec], given: &HashMap<NodeId, [Vec<f64>; 2]>, to: f64) {
        if self.upto.is_some_and(|u| u >= to) {
            return;
        }
        self.upto = Some(to);
        self.all.resize_with(specs.len(), Vec::new);
        // What hangs on nothing else is known at once, and the others once
        // those before them are.
        while self.steps < STEPS {
            let mut has_changed = false;
            for (i, s) in specs.iter().enumerate() {
                let new = self.one(specs, s, given.get(&s.node), to);
                if new != self.all[i] {
                    self.all[i] = new;
                    has_changed = true;
                }
            }
            if !has_changed {
                break;
            }
            self.steps += 1;
        }
    }
    fn times(&self, specs: &[Spec], all: &[Cond], given: Option<&Vec<f64>>) -> Vec<f64> {
        let mut out: Vec<f64> = given.cloned().unwrap_or_default();
        for c in all {
            match c {
                Cond::At(t) => out.push(*t),
                Cond::After {
                    of: Some(of),
                    what,
                    by,
                    ..
                } => {
                    let s = &specs[*of];
                    out.extend(self.of(*of).iter().filter_map(|&(b, e)| {
                        let t = match what {
                            Edge::Begin => b,
                            Edge::End => e,
                            Edge::Repeat(n) => {
                                let n = f64::from(*n);
                                let t = b + n * s.simple?;
                                Some(t).filter(|t| *t < e && n < s.many())?
                            }
                        };
                        Some(fine(t + by)).filter(|t| t.is_finite())
                    }));
                }
                _ => {}
            }
        }
        out.sort_by(f64::total_cmp);
        out.dedup();
        out
    }
    fn one(
        &self,
        specs: &[Spec],
        s: &Spec,
        given: Option<&[Vec<f64>; 2]>,
        to: f64,
    ) -> Vec<(f64, f64)> {
        let begins = self.times(specs, &s.begins, given.map(|g| &g[0]));
        let ends = self.times(specs, &s.ends, given.map(|g| &g[1]));
        // An end that is not known yet may still come.
        let is_open = s.ends.iter().any(|c| !matches!(c, Cond::At(_)));
        let mut out: Vec<(f64, f64)> = Vec::new();
        let mut after = f64::NEG_INFINITY;
        let mut i = 0;
        while let Some(&b) = begins.get(i) {
            i += 1;
            let last = out.last().copied();
            if b < after || last.is_some_and(|l| l.0 >= b) {
                continue;
            }
            // Nothing begins twice at an end that is there once.
            let is_used = |e: f64| last.is_some_and(|l| l.1 == e && e == b);
            let mut late = ends.iter().copied();
            let own = late.find(|&e| e >= b && !is_used(e));
            if own.is_none() && s.has_end && !is_open {
                break;
            }
            let own = own.unwrap_or(f64::INFINITY) - b;
            let long = own.min(s.whole()).max(s.least).min(s.most);
            let mut e = fine(b + long);
            // The first one has to be there after the time begins.
            if out.is_empty() && e <= 0.0 && !(b == 0.0 && e == 0.0) {
                after = e;
                continue;
            }
            if s.restart == Restart::Always {
                e = begins.get(i).map_or(e, |&next| e.min(next));
            }
            out.push((b, e));
            if b > to || s.restart == Restart::Never {
                break;
            }
            after = e;
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_are_read_as_strictly_as_they_are_told() {
        assert_eq!(clock("1193047:00:00"), Some(4_294_969_200.0));
        assert_eq!(clock("00:59.50"), Some(59.5));
        assert_eq!(clock("1.5min"), Some(90.0));
        for wrong in [
            "5:30",
            "99:01",
            "00:59:59.",
            "00:59:.9",
            "01::01",
            ".5s",
            "",
        ] {
            assert_eq!(clock(wrong), None, "{wrong}");
        }
        let after = |id: &str, what, by| Cond::After {
            id: id.into(),
            of: None,
            what,
            by,
        };
        assert_eq!(cond("a-b.end - 1.5s"), Some(after("a-b", Edge::End, -1.5)));
        assert_eq!(cond("a.repeat(0)"), None);
        assert_eq!(cond("a.repeat(2)"), Some(after("a", Edge::Repeat(2), 0.0)));
        let event = Cond::Event {
            of: None,
            name: "click".into(),
            by: 2.0,
        };
        assert_eq!(cond("click+2s"), Some(event));
        assert_eq!(cond("wallclock(1)"), None);
        assert_eq!(cond("accessKey(a) + 2s"), Some(Cond::Never));
    }
}
