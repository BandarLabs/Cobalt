//! What moves in a drawing by itself: `animate`, `set` and their like.
//!
//! Nothing is painted while it moves; see [`crate::scene::drawing`] for what a
//! page shows instead. But scripts ask what something is like at a moment, stop
//! the time of a drawing, set it, and wait to be told that a movement began or
//! ended. All of that follows from what the attributes say and from what has
//! happened so far, so it is only worked out when somebody asks. A page
//! without such elements has nothing here at all.

mod clock;
mod sample;

use super::{is, outer, this};
use crate::error::dom_error;
use crate::event::{Target, QUIET};
use crate::idl::{op, ro, Attr, Method};
use crate::page::{page, wrap_or_null, Page, Part};
use clock::{Cond, Spec, Whens};
use kobo_dom::{ns, Dom, LocalName, NodeId};
use kobo_js::{Call, Res, Value, Vm};
use std::any::Any;
use std::collections::HashMap;
use std::rc::Rc;

/// The time of one drawing, in seconds.
#[derive(Clone, Copy, Debug, Default)]
struct Clock {
    /// The time of the page, in milliseconds, at which it stood at `at`. Without
    /// one it does so when the page is loaded.
    since: Option<f64>,
    at: f64,
    stopped: bool,
    /// A script has set it or stopped it, and so says what is to be seen.
    led: bool,
    /// Up to when those who listen have been told.
    told: Option<f64>,
}
/// The movements of one drawing.
struct Group {
    root: NodeId,
    specs: Vec<Spec>,
}
#[derive(Default)]
pub struct Moves {
    /// All elements that move others, those that came first before the others.
    all: Vec<NodeId>,
    clocks: HashMap<NodeId, Clock>,
    /// When scripts and events have begun and ended them.
    given: HashMap<NodeId, [Vec<f64>; 2]>,
    /// What is read of them, with the state of the page it was read in.
    read: Option<(u64, Rc<Vec<Group>>)>,
    /// When they are at work, up to some time, for each drawing.
    whens: HashMap<NodeId, Whens>,
    /// What has begun and ended and is about to be told.
    coming: Vec<News>,
    timer: Option<u32>,
    /// The drawing that was put into the page last, and when.
    latest: Option<(NodeId, f64)>,
    /// Some begin or end when something happens to an element.
    waits: bool,
    /// Values ask for others, which may go round in a circle.
    deep: u32,
}
struct News {
    of: NodeId,
    kind: &'static str,
    detail: u32,
}
impl Part for Moves {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn freed(&mut self, gone: &dyn Fn(NodeId) -> bool) {
        self.all.retain(|&n| !gone(n));
        self.clocks.retain(|&n, _| !gone(n));
        self.given.retain(|&n, _| !gone(n));
        self.whens.retain(|&n, _| !gone(n));
        self.coming.retain(|c| !gone(c.of));
        self.latest = self.latest.filter(|l| !gone(l.0));
        self.read = None;
    }
}
/// The movements of a page that has any.
fn moves(p: &Page) -> Option<&Moves> {
    if !p.has_moves {
        return None;
    }
    p.part_ref::<Moves>().filter(|m| !m.all.is_empty())
}
fn is_one(dom: &Dom, n: NodeId) -> bool {
    dom.element(n).is_some_and(|e| {
        e.name.ns == ns!(svg)
            && matches!(
                &*e.name.local,
                "animate" | "set" | "animateMotion" | "animateTransform"
            )
    })
}
/// The outermost drawing around an element, which has the time for all in it.
fn root_of(dom: &Dom, n: NodeId) -> Option<NodeId> {
    let mut at = is(dom, n, "svg").then_some(n);
    while let Some(up) = outer(dom, at.unwrap_or(n)) {
        at = Some(up);
    }
    at
}
/// When the window that shows a document had loaded it, in its own time.
fn loaded_at(vm: &mut Vm, n: NodeId) -> Option<f64> {
    let p = page(vm);
    let r = p.realm_of_node(n);
    if r == crate::frame::NO_WINDOW || !p.dom.node(n).connected {
        return None;
    }
    vm.in_realm(r, crate::performance::loaded_at)
}

// ---- What the page does ----

/// An element of a drawing came into the page.
pub fn connected(vm: &mut Vm, n: NodeId) {
    let dom = &page(vm).dom;
    if is(dom, n, "svg") {
        let now = page(vm).time();
        // Those that come with a page are many, and their time is that of the
        // page.
        if loaded_at(vm, n).is_some() {
            page(vm).part::<Moves>().latest = Some((n, now));
        }
        return;
    }
    if !is_one(dom, n) {
        return;
    }
    let root = root_of(dom, n);
    let now = page(vm).time();
    let is_loaded = loaded_at(vm, n).is_some();
    page(vm).has_moves = true;
    let m = page(vm).part::<Moves>();
    // It may wait for something that happens before anybody has read it.
    m.waits = true;
    if !m.all.contains(&n) {
        m.all.push(n);
    }
    let is_new = |(l, t): (NodeId, f64)| Some(l) == root && t == now;
    if let (Some(root), true) = (root, is_loaded && m.latest.is_some_and(is_new)) {
        m.clocks.entry(root).or_insert(Clock {
            since: Some(now),
            ..Clock::default()
        });
    }
    if is_loaded {
        follow(vm);
    }
}
/// Something about an element of a drawing was changed.
pub fn attribute_changed(vm: &mut Vm, n: NodeId) {
    let p = page(vm);
    if moves(p).is_some() && is_one(&p.dom, n) {
        follow(vm);
    }
}
/// A script wants to hear of such an event.
pub fn listened(vm: &mut Vm, kind: &str) {
    if !KINDS.contains(&kind) || moves(page(vm)).is_none() {
        return;
    }
    // Up to now nobody has listened, and from now on somebody will.
    catch_up(vm);
    if let Some(t) = page(vm).part::<Moves>().timer.take() {
        crate::task::cancel(vm, t);
    }
    let id = crate::task::after(vm, 0.0, wake, Value::UNDEFINED);
    page(vm).part::<Moves>().timer = Some(id);
}
/// The page is loaded, and the time of its drawings begins.
pub fn started(vm: &mut Vm) {
    if moves(page(vm)).is_some() {
        follow(vm);
    }
}
/// Something happened to these elements, the innermost of them first.
pub fn happened(vm: &mut Vm, e: kobo_js::Obj, path: &[NodeId]) {
    if !moves(page(vm)).is_some_and(|m| m.waits) {
        return;
    }
    let kind = crate::event::data(vm, e).kind;
    let kind = vm.heap.atoms.text(kind).to_string();
    let groups = groups(vm);
    for g in groups.iter() {
        for s in &g.specs {
            for (which, conds) in [&s.begins, &s.ends].into_iter().enumerate() {
                for c in conds {
                    let Cond::Event { of, name, by } = c else {
                        continue;
                    };
                    if *name != kind {
                        continue;
                    }
                    let of = waited_for(&page(vm).dom, s, of.as_deref());
                    if of.is_some_and(|o| path.contains(&o)) {
                        give(vm, s.node, which, *by);
                    }
                }
            }
        }
    }
}
/// The element at which a movement waits for something to happen.
fn waited_for(dom: &Dom, s: &Spec, name: Option<&str>) -> Option<NodeId> {
    match name {
        Some(id) => dom.by_id(dom.root(s.node), &id.into()),
        None => s.target,
    }
}
/// Whether anybody is to be told of such an event at a movement: a script, or
/// another movement that begins or ends with it.
fn is_awaited(vm: &mut Vm, n: NodeId, kind: &str) -> bool {
    if crate::event::listens(vm, n, kind) {
        return true;
    }
    if !moves(page(vm)).is_some_and(|m| m.waits) {
        return false;
    }
    let all = groups(vm);
    let dom = &page(vm).dom;
    let mut conds = all
        .iter()
        .flat_map(|g| &g.specs)
        .flat_map(|s| s.begins.iter().chain(&s.ends).map(move |c| (s, c)));
    conds.any(|(s, c)| match c {
        Cond::Event { of, name, .. } => {
            name == kind && waited_for(dom, s, of.as_deref()) == Some(n)
        }
        _ => false,
    })
}

// ---- Time ----

/// What time it is in a drawing, once that has any.
fn time(vm: &mut Vm, root: NodeId) -> Option<f64> {
    let loaded = loaded_at(vm, root);
    let now = page(vm).time();
    let m = page(vm).part_ref::<Moves>();
    let c = m.and_then(|m| m.clocks.get(&root).copied());
    let c = c.unwrap_or_default();
    let loaded = loaded?;
    if c.stopped {
        return Some(c.at);
    }
    let since = c.since.unwrap_or(loaded);
    Some(fine(c.at + (now - since).max(0.0) / 1e3))
}
/// Without the dust that sums leave, which would put an end before itself.
fn fine(t: f64) -> f64 {
    let out = (t * 1e6).round() / 1e6;
    if out.is_finite() {
        out
    } else {
        t
    }
}
fn groups(vm: &mut Vm) -> Rc<Vec<Group>> {
    let p = page(vm);
    let version = p.dom.version;
    let Some(m) = moves(p) else {
        return Rc::default();
    };
    if let Some((_, g)) = m.read.as_ref().filter(|r| r.0 == version) {
        return g.clone();
    }
    let mut out: Vec<Group> = Vec::new();
    for &n in &m.all {
        if !p.dom.node(n).connected || !is_one(&p.dom, n) {
            continue;
        }
        let Some(root) = root_of(&p.dom, n) else {
            continue;
        };
        // What is not for this reader does not move anything either.
        let mut around = Some(n);
        while let Some(u) = around.filter(|&u| super::suits_page(p, u)) {
            around = p.dom.composed_parent(u);
        }
        if around.is_some() {
            continue;
        }
        let spec = Spec::read(&p.dom, n);
        match out.iter_mut().find(|g| g.root == root) {
            Some(g) => g.specs.push(spec),
            None => out.push(Group {
                root,
                specs: vec![spec],
            }),
        }
    }
    let mut waits = false;
    for g in &mut out {
        let all: HashMap<NodeId, usize> = g
            .specs
            .iter()
            .enumerate()
            .map(|(i, s)| (s.node, i))
            .collect();
        for s in &mut g.specs {
            let root = p.dom.root(s.node);
            for c in s.begins.iter_mut().chain(&mut s.ends) {
                match c {
                    Cond::After { id, of, .. } => {
                        let n = p.dom.by_id(root, &(&**id).into());
                        *of = n.and_then(|n| all.get(&n).copied());
                    }
                    Cond::Event { .. } => waits = true,
                    _ => {}
                }
            }
        }
    }
    let out = Rc::new(out);
    let m = p.part::<Moves>();
    m.read = Some((version, out.clone()));
    m.whens.clear();
    m.waits = waits;
    out
}
/// When the movements of a drawing are at work, as far as that is known at a
/// time.
fn whens<R>(vm: &mut Vm, g: &Group, at: f64, ask: impl FnOnce(&Whens) -> R) -> R {
    let m = page(vm).part::<Moves>();
    let mut w = m.whens.remove(&g.root).unwrap_or_default();
    w.go_on(&g.specs, &m.given, at);
    let out = ask(&w);
    m.whens.insert(g.root, w);
    out
}
fn group_of(vm: &mut Vm, root: NodeId) -> Option<(Rc<Vec<Group>>, usize)> {
    let all = groups(vm);
    let i = all.iter().position(|g| g.root == root)?;
    Some((all, i))
}

// ---- Telling ----

const KINDS: [&str; 3] = ["beginEvent", "endEvent", "repeatEvent"];
/// Movements that begin and end faster than anybody can follow are not told of
/// more often than this at once.
const MOST: usize = 1000;

/// What is at work at a time, each by when it began.
fn at_work(vm: &mut Vm, g: &Group, at: f64) -> Vec<Option<f64>> {
    whens(vm, g, at, |w| {
        let all = 0..g.specs.len();
        all.map(|i| w.at(i, at).filter(|w| at < w.1).map(|w| w.0))
            .collect()
    })
}
/// Changes something about the time of a drawing and tells those who listen
/// what that began and ended. What lies between is passed over.
fn change(vm: &mut Vm, root: NodeId, change: impl FnOnce(&mut Moves)) {
    catch_up(vm);
    let found = group_of(vm, root);
    let was = time(vm, root).zip(found.as_ref());
    let was = was.map(|(t, (all, i))| at_work(vm, &all[*i], t));
    let m = page(vm).part::<Moves>();
    change(m);
    m.whens.remove(&root);
    let now = time(vm, root);
    if let (Some((all, i)), Some(was), Some(now)) = (found, was, now) {
        let g = &all[i];
        let is = at_work(vm, g, now);
        for (s, (was, is)) in g.specs.iter().zip(was.into_iter().zip(is)) {
            if was != is {
                let kinds = [("endEvent", was), ("beginEvent", is)];
                for (kind, _) in kinds.into_iter().filter(|k| k.1.is_some()) {
                    // The script may only ask to hear of it after this.
                    put_down(vm, s.node, kind, 0);
                }
            }
        }
    }
    if let Some(c) = page(vm).part::<Moves>().clocks.get_mut(&root) {
        c.told = now;
    }
    follow(vm);
}
fn say(vm: &mut Vm, of: NodeId, kind: &'static str, detail: u32) {
    if is_awaited(vm, of, kind) {
        put_down(vm, of, kind, detail);
    }
}
fn put_down(vm: &mut Vm, of: NodeId, kind: &'static str, detail: u32) {
    let m = page(vm).part::<Moves>();
    if m.coming.is_empty() {
        crate::task::queue(vm, tell, Value::UNDEFINED);
    }
    let m = page(vm).part::<Moves>();
    m.coming.push(News { of, kind, detail });
}
fn tell(vm: &mut Vm, _: Value) -> Res<()> {
    let all = std::mem::take(&mut page(vm).part::<Moves>().coming);
    for one in all {
        if !is_awaited(vm, one.of, one.kind) {
            continue;
        }
        let view = Value::from(vm.global);
        let fields = [("detail", Value::from_u32(one.detail)), ("view", view)];
        let e = crate::event::trusted(vm, &crate::kinds::TIME_EVENT, one.kind, QUIET, &fields);
        crate::event::dispatch(vm, Target::Node(one.of), e)?;
        crate::script::checkpoint(vm)?;
    }
    Ok(())
}
/// Tells of what has happened since the last time, and gives back when the next
/// thing will that somebody waits for.
fn catch_up(vm: &mut Vm) -> Option<f64> {
    let all = groups(vm);
    let mut next: Option<f64> = None;
    for g in all.iter() {
        let Some(now) = time(vm, g.root) else {
            continue;
        };
        let m = page(vm).part::<Moves>();
        let c = m.clocks.entry(g.root).or_default();
        // One that a script has set before it began begins there.
        let is_first = c.told.is_none();
        let from = c
            .told
            .unwrap_or(if c.led { now } else { f64::NEG_INFINITY });
        let is_stopped = c.stopped;
        c.told = Some(now);
        let heard: Vec<bool> = {
            let mut heard = Vec::with_capacity(g.specs.len());
            for s in &g.specs {
                heard.push(KINDS.iter().any(|k| is_awaited(vm, s.node, k)));
            }
            heard
        };
        if !heard.contains(&true) {
            continue;
        }
        if is_first && from == now {
            let is = at_work(vm, g, now);
            for (s, _) in g.specs.iter().zip(is).filter(|x| x.1.is_some()) {
                say(vm, s.node, "beginEvent", 0);
            }
        }
        let (mut news, coming) = whens(vm, g, now, |w| {
            let mut news: Vec<(f64, NodeId, &'static str, u32)> = Vec::new();
            let mut coming: Option<f64> = None;
            for (i, s) in g.specs.iter().enumerate().filter(|x| heard[x.0]) {
                let mut add = |t: f64, kind, n| {
                    if t > from && t <= now && news.len() < MOST {
                        news.push((t, s.node, kind, n));
                    } else if t > now {
                        coming = Some(coming.map_or(t, |c| c.min(t)));
                    }
                };
                for &(b, e) in w.of(i).iter().rev().take(MOST) {
                    if e < from {
                        break;
                    }
                    add(b, "beginEvent", 0);
                    if let Some(each) = s.simple.filter(|_| s.many() > 1.0) {
                        let last = ((now - b) / each).floor().max(0.0);
                        let first = ((from - b) / each).floor().max(0.0).max(last - 100.0);
                        let mut n = first + 1.0;
                        while n <= last + 1.0 && n < s.many() && b + n * each < e {
                            add(fine(b + n * each), "repeatEvent", n as u32);
                            n += 1.0;
                        }
                    }
                    if e.is_finite() {
                        add(e, "endEvent", 0);
                    }
                }
            }
            (news, coming)
        });
        news.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (_, n, kind, detail) in news {
            say(vm, n, kind, detail);
        }
        if let (Some(t), false) = (coming, is_stopped) {
            let ms = (t - now) * 1e3;
            next = Some(next.map_or(ms, |n| n.min(ms)));
        }
    }
    next
}
/// Keeps those who listen told from now on.
fn follow(vm: &mut Vm) {
    if let Some(t) = page(vm).part::<Moves>().timer.take() {
        crate::task::cancel(vm, t);
    }
    if let Some(ms) = catch_up(vm) {
        let id = crate::task::after(vm, ms.clamp(1.0, 1e9).ceil(), wake, Value::UNDEFINED);
        page(vm).part::<Moves>().timer = Some(id);
    }
}
fn wake(vm: &mut Vm, _: Value) -> Res<()> {
    page(vm).part::<Moves>().timer = None;
    follow(vm);
    Ok(())
}
/// Begins or ends a movement so many seconds from now.
fn give(vm: &mut Vm, n: NodeId, which: usize, by: f64) {
    let Some(root) = root_of(&page(vm).dom, n) else {
        return;
    };
    // Before the page is loaded, the time of its drawings stands still.
    let now = time(vm, root).or_else(|| {
        let c = page(vm).part_ref::<Moves>()?.clocks.get(&root);
        Some(c.map_or(0.0, |c| c.at))
    });
    let Some(((all, i), now)) = group_of(vm, root).zip(now) else {
        return;
    };
    let g = &all[i];
    let Some(s) = g.specs.iter().position(|s| s.node == n) else {
        return;
    };
    // What is not at work cannot end, and may be told not to begin anew as long
    // as it is.
    let is_on = at_work(vm, g, now)[s].is_some();
    let is_idle = match which {
        0 => is_on && g.specs[s].restart != clock::Restart::Always,
        _ => !is_on && by <= 0.0,
    };
    if is_idle {
        return;
    }
    let at = fine(now + by);
    change(vm, root, |m| {
        let all = &mut m.given.entry(n).or_default()[which];
        // Only the last ones say what happens now.
        if all.len() >= MOST {
            all.remove(0);
        }
        all.push(at);
    });
}

// ---- Values ----

/// What an attribute or a style of an element is at the moment, if something
/// moves it.
pub fn value(vm: &mut Vm, n: NodeId, name: &str) -> Option<String> {
    moves(page(vm))?;
    // Values that go by others ask for those, and may come back here.
    if page(vm).part::<Moves>().deep > 8 {
        return None;
    }
    let all = groups(vm);
    let g = all.iter().find(|g| g.moves(n, name))?;
    let now = time(vm, g.root)?;
    page(vm).part::<Moves>().deep += 1;
    let out = sample::value(vm, g, n, name, now);
    page(vm).part::<Moves>().deep -= 1;
    out
}
impl Group {
    fn moves(&self, n: NodeId, name: &str) -> bool {
        self.specs
            .iter()
            .any(|s| s.target == Some(n) && &*s.name == name)
    }
}
/// How `animateMotion` moves an element.
pub fn motion(vm: &mut Vm, n: NodeId) -> Option<crate::css::matrix::M> {
    moves(page(vm))?;
    let all = groups(vm);
    let g = all.iter().find(|g| g.moves(n, clock::MOTION))?;
    let now = time(vm, g.root)?;
    sample::motion(vm, g, n, now)
}
/// What a style comes to that is moved, or taken over from one that is.
pub fn style(vm: &mut Vm, n: NodeId, name: &str) -> Option<String> {
    moves(page(vm))?;
    let p = crate::css::props::id(name);
    let mut at = n;
    loop {
        if let Some(t) = value(vm, at, name) {
            return sample::computed(vm, at, name, &t);
        }
        let is_own = crate::css::cascade::names(vm, (at, 0)).has(p);
        // What is in the colour of the letters goes with that one.
        if is_own && name != "color" && sample::is_color(name) {
            let given = crate::css::cascade::given(vm, (at, 0), p);
            if given.eq_ignore_ascii_case("currentcolor") {
                return style(vm, n, "color");
            }
        }
        if is_own || !crate::css::props::long(p).inherited() {
            return None;
        }
        let dom = &page(vm).dom;
        at = dom.composed_parent(at).filter(|&u| dom.is_element(u))?;
    }
}
/// What is to be seen of an element in a drawing whose time a script has set or
/// stopped: its attributes as they are then.
pub fn led(vm: &mut Vm, n: NodeId) -> Option<Vec<(String, String)>> {
    let m = moves(page(vm))?;
    if !m.clocks.values().any(|c| c.led) {
        return None;
    }
    let root = root_of(&page(vm).dom, n)?;
    moves(page(vm))?.clocks.get(&root).filter(|c| c.led)?;
    let (all, i) = group_of(vm, root)?;
    let mut out: Vec<(String, String)> = Vec::new();
    for s in all[i].specs.iter().filter(|s| s.target == Some(n)) {
        if &*s.name == clock::MOTION || out.iter().any(|o| *o.0 == *s.name) {
            continue;
        }
        if let Some(v) = value(vm, n, &s.name) {
            out.push((s.name.to_string(), v));
        }
    }
    if let Some(m) = motion(vm, n) {
        let own = out.iter().position(|o| o.0 == "transform");
        let own = own.map(|i| out.remove(i).1);
        let own = own.or_else(|| super::written(&page(vm).dom, n, "transform"));
        let own = own.unwrap_or_default();
        let all = [m[0], m[1], m[4], m[5], m[12], m[13]].map(crate::css::value::number);
        out.push((
            "transform".into(),
            format!("matrix({}) {own}", all.join(" ")),
        ));
    }
    Some(out)
}

// ---- What scripts ask ----

pub const OF_ELEMENTS: &[Attr] = &[ro("targetElement", |vm, c| {
    let n = this(vm, c)?;
    let target = clock::target(&page(vm).dom, n);
    Ok(wrap_or_null(vm, target))
})];
pub const ELEMENT_METHODS: &[Method] = &[
    op("getStartTime", 0, |vm, c| {
        let n = this(vm, c)?;
        let root = root_of(&page(vm).dom, n);
        let found = root.and_then(|r| group_of(vm, r)).and_then(|(all, i)| {
            let g = &all[i];
            let at = g.specs.iter().position(|s| s.node == n)?;
            let now = time(vm, g.root).unwrap_or(0.0);
            whens(vm, g, now, |w| {
                let mut all = w.of(at).iter();
                all.find(|w| w.1 > now).map(|w| w.0)
            })
        });
        match found {
            // The largest number there is stands for all that are larger.
            Some(t) => Ok(Value::num(f64::from((t as f32).clamp(f32::MIN, f32::MAX)))),
            None => Err(dom_error(
                vm,
                "InvalidStateError",
                "The element has no time to begin at.",
            )),
        }
    }),
    op("getCurrentTime", 0, |vm, c| {
        let n = this(vm, c)?;
        current(vm, n)
    }),
    op("getSimpleDuration", 0, |vm, c| {
        let n = this(vm, c)?;
        match Spec::read(&page(vm).dom, n).simple {
            Some(t) => Ok(Value::num(f64::from(t as f32))),
            None => Err(dom_error(
                vm,
                "NotSupportedError",
                "The element does not say how long it takes.",
            )),
        }
    }),
    op("beginElement", 0, given).with(0),
    op("beginElementAt", 1, given).with(0),
    op("endElement", 0, given).with(1),
    op("endElementAt", 1, given).with(1),
];
fn given(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this(vm, c)?;
    let by = c.arg(vm, 0);
    let by = match by.is_undefined() {
        true => 0.0,
        false => crate::conv::float(vm, by)?,
    };
    give(vm, n, c.data as usize, by);
    Ok(Value::UNDEFINED)
}
fn current(vm: &mut Vm, n: NodeId) -> Res<Value> {
    let root = root_of(&page(vm).dom, n);
    let now = root.and_then(|r| {
        let m = page(vm).part_ref::<Moves>();
        let before = m.and_then(|m| Some(m.clocks.get(&r)?.at));
        time(vm, r).or(before)
    });
    Ok(Value::num(f64::from(now.unwrap_or(0.0) as f32)))
}
pub const DRAWING_METHODS: &[Method] = &[
    op("pauseAnimations", 0, stop).with(1),
    op("unpauseAnimations", 0, stop).with(0),
    op("animationsPaused", 0, |vm, c| {
        let n = this(vm, c)?;
        let p = page(vm);
        let root = root_of(&p.dom, n);
        let clocks = p.part_ref::<Moves>().map(|m| &m.clocks);
        let c = root.and_then(|r| clocks?.get(&r));
        Ok(Value::bool(c.is_some_and(|c| c.stopped)))
    }),
    op("getCurrentTime", 0, |vm, c| {
        let n = this(vm, c)?;
        current(vm, n)
    }),
    op("setCurrentTime", 1, |vm, c| {
        let n = this(vm, c)?;
        crate::idl::need(vm, c, 1)?;
        let t = c.arg(vm, 0);
        let t = fine(crate::conv::float(vm, t)?);
        go_back(vm, n, t);
        lead(vm, n, |c, now| {
            c.at = t;
            c.since = now;
        });
        Ok(Value::UNDEFINED)
    }),
];
/// The time of a drawing is about to be set. Movements that have not begun at
/// that time forget when scripts and events began and ended them, since none of
/// that has happened yet.
fn go_back(vm: &mut Vm, n: NodeId, to: f64) {
    let Some(root) = root_of(&page(vm).dom, n) else {
        return;
    };
    let Some(((all, i), now)) = group_of(vm, root).zip(time(vm, root)) else {
        return;
    };
    let specs = &all[i].specs;
    let given = |m: &Moves, s: &Spec| m.given.contains_key(&s.node);
    let has_any = moves(page(vm)).is_some_and(|m| specs.iter().any(|s| given(m, s)));
    if to >= now || !has_any {
        return;
    }
    let undone: Vec<NodeId> = whens(vm, &all[i], now, |w| {
        let last = specs.iter().enumerate();
        let last = last.filter(|(k, _)| w.at(*k, now).is_some_and(|w| w.0 > to));
        last.map(|(_, s)| s.node).collect()
    });
    if undone.is_empty() {
        return;
    }
    catch_up(vm);
    let m = page(vm).part::<Moves>();
    m.given.retain(|n, _| !undone.contains(n));
    m.whens.remove(&root);
}
fn stop(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this(vm, c)?;
    let stops = c.data == 1;
    let root = root_of(&page(vm).dom, n);
    let at = root.and_then(|r| time(vm, r));
    lead(vm, n, |c, now| {
        if c.stopped != stops {
            c.at = at.unwrap_or(c.at);
            (c.stopped, c.since) = (stops, now);
        }
    });
    Ok(Value::UNDEFINED)
}
/// A script says what time it is in a drawing.
fn lead(vm: &mut Vm, n: NodeId, run: impl FnOnce(&mut Clock, Option<f64>)) {
    let Some(root) = root_of(&page(vm).dom, n) else {
        return;
    };
    // Before the page is loaded, time does not go on yet.
    let is_loaded = loaded_at(vm, root).is_some();
    let now = page(vm).time();
    change(vm, root, |m| {
        let c = m.clocks.entry(root).or_default();
        run(c, is_loaded.then_some(now));
        c.led = true;
    });
    if moves(page(vm)).is_some() {
        page(vm).tasks.draw();
    }
}
/// An attribute by its name, wherever that comes from.
fn attr(dom: &Dom, n: NodeId, name: &str) -> Option<String> {
    let v = dom.attr(n, &LocalName::from(name))?;
    Some(v.to_str().trim().to_string())
}
