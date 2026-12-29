//! How long a page takes to answer a person: an entry for each slow event,
//! how many events there were of each kind, and how often somebody did
//! something.

use super::{add, entry_of, json, observer, part, Entry, PERFORMANCE_ENTRY};
use crate::event;
use crate::idl::{members, op, ro, single, this_single, Interface, INTERFACE};
use crate::page::{page, wrap_or_null, Part};
use kobo_dom::{local_name, NodeId, Text};
use kobo_js::builtins::collections as sets;
use kobo_js::data::IterKind;
use kobo_js::{Call, Marker, Obj, Res, Value, Vm};
use std::any::Any;

/// The events that are counted, in the order in which they are listed.
const COUNTED: [&str; 36] = [
    "auxclick",
    "beforeinput",
    "click",
    "compositionend",
    "compositionstart",
    "compositionupdate",
    "contextmenu",
    "dblclick",
    "dragend",
    "dragenter",
    "dragleave",
    "dragover",
    "dragstart",
    "drop",
    "gotpointercapture",
    "input",
    "keydown",
    "keypress",
    "keyup",
    "lostpointercapture",
    "mousedown",
    "mouseenter",
    "mouseleave",
    "mouseout",
    "mouseover",
    "mouseup",
    "pointercancel",
    "pointerdown",
    "pointerenter",
    "pointerleave",
    "pointerout",
    "pointerover",
    "pointerup",
    "touchcancel",
    "touchend",
    "touchstart",
];
/// What takes less than this many milliseconds is never told, and what takes
/// less than the other number only to those who ask for it.
const LEAST: f64 = 16.0;
pub const USUAL: f64 = 104.0;
/// So many slow events are kept for observers that come later.
const KEPT: usize = 150;

/// One event that a person has brought about.
pub struct Seen {
    kind: &'static str,
    start: f64,
    began: f64,
    ended: f64,
    /// Until what it changed could be seen.
    took: f64,
    cancelable: bool,
    target: Option<NodeId>,
    /// All events of one press of a finger or key have the same number, and
    /// those that do not belong to any have none.
    of: u64,
}
/// What an entry says beyond its times.
pub struct Timed {
    began: f64,
    ended: f64,
    cancelable: bool,
    of: u64,
    selector: String,
}
#[derive(Default)]
pub struct Inputs {
    /// How many there were of each kind. Empty before the first.
    counts: Vec<u32>,
    object: Option<Obj>,
    /// The counts as a map, once a script has asked for all of them.
    map: Option<Obj>,
    /// How often a person did something, and the number of the last time.
    times: u64,
    last: u64,
    /// The press of a key that goes on now.
    key: u64,
    /// The last press of each pointer.
    pointers: Vec<(i32, u64)>,
    /// Pointers that went down. Whether that was a press or the beginning of
    /// a scroll is known when they go up again.
    down: Vec<(i32, Option<Seen>)>,
    /// Those that are over and wait for the page to be drawn.
    over: Vec<Seen>,
    soon: bool,
    /// Whether there was an entry for the very first one.
    first: bool,
    kept: Vec<Obj>,
    dropped: usize,
}
impl Part for Inputs {
    fn per_window() -> bool {
        true
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        self.kept
            .iter()
            .chain(&self.object)
            .chain(&self.map)
            .for_each(|&o| m.object(o));
    }
    fn nodes(&self) -> Vec<NodeId> {
        let down = self.down.iter().filter_map(|d| d.1.as_ref());
        self.over
            .iter()
            .chain(down)
            .filter_map(|s| s.target)
            .collect()
    }
}
impl Inputs {
    fn count(&self, kind: usize) -> u32 {
        self.counts.get(kind).copied().unwrap_or(0)
    }
    fn new_time(&mut self) -> u64 {
        self.times += 1;
        // The numbers are not to be taken for a count.
        self.last += 7;
        self.last + 100
    }
    fn of_pointer(&self, id: i32) -> u64 {
        self.pointers.iter().find(|p| p.0 == id).map_or(0, |p| p.1)
    }
    fn pressed(&mut self, id: i32, of: u64) {
        self.pointers.retain(|p| p.0 != id);
        self.pointers.push((id, of));
    }
    /// A pointer that went down is known to belong to something, or not to.
    fn settle(&mut self, id: i32, of: u64) {
        let Some(i) = self.down.iter().position(|d| d.0 == id) else {
            return;
        };
        if let Some(mut s) = self.down.swap_remove(i).1 {
            s.of = of;
            // It came before all that wait.
            self.over.insert(0, s);
        }
    }
}
/// Another document is in the window, with another clock.
pub fn renew(vm: &mut Vm) {
    if page(vm).part_ref::<Inputs>().is_some() {
        let i = inputs(vm);
        i.over.clear();
        i.down.clear();
        i.kept.clear();
        i.dropped = 0;
    }
}
fn inputs(vm: &mut Vm) -> &mut Inputs {
    page(vm).part()
}

/// An event sets out. Gives what is to be told of it, if it is of those that a
/// person brings about.
pub fn begins(vm: &mut Vm, e: Obj) -> Option<Seen> {
    let ev = event::data(vm, e);
    if !ev.trusted {
        return None;
    }
    if ev.is(&crate::kinds::UI_EVENT) {
        let at = ev.time();
        super::frames::input(page(vm), at);
    }
    let ev = event::data(vm, e);
    let (atom, cancelable, start) = (ev.kind, ev.cancelable, ev.time());
    let name = vm.heap.atoms.text(atom);
    let kind = COUNTED.iter().find(|&&k| *k == *name)?;
    let r = vm.realm_of(e);
    vm.in_realm(r, |vm| {
        if matches!(*kind, "click" | "keydown" | "mousedown" | "pointerdown") {
            super::shown::input(vm, false);
        }
        let began = super::now(page(vm));
        let of = belongs(vm, e, kind);
        Some(Seen {
            kind,
            start: super::own(page(vm), start).min(began),
            began,
            ended: began,
            took: 0.0,
            cancelable,
            target: None,
            of,
        })
    })
}
/// Finds the press that an event is of.
fn belongs(vm: &mut Vm, e: Obj, kind: &str) -> u64 {
    let id = |vm: &mut Vm| number(vm, e, "pointerId").map_or(-1, |n| n as i32);
    match kind {
        "keydown" => {
            let composing = vm.intern("isComposing");
            let ev = event::data(vm, e);
            let composes = ev
                .fields
                .iter()
                .any(|f| f.0 == composing && f.1 == Value::TRUE);
            let i = inputs(vm);
            i.key = if composes { 0 } else { i.new_time() };
            i.key
        }
        "keypress" | "keyup" => inputs(vm).key,
        "pointerdown" => {
            let id = id(vm);
            let i = inputs(vm);
            i.key = 0;
            i.pointers.retain(|p| p.0 != id);
            i.settle(id, 0);
            i.down.push((id, None));
            0
        }
        "pointerup" => {
            let id = id(vm);
            let i = inputs(vm);
            if i.down.iter().any(|d| d.0 == id) {
                let of = i.new_time();
                i.pressed(id, of);
                i.settle(id, of);
            }
            i.of_pointer(id)
        }
        "pointercancel" => {
            let id = id(vm);
            inputs(vm).settle(id, 0);
            0
        }
        // The button may stay down as long as the menu is there.
        "contextmenu" => {
            let id = id(vm);
            let i = inputs(vm);
            let Some(&(id, _)) = i.down.iter().find(|d| d.0 == id).or(i.down.first()) else {
                return 0;
            };
            let of = i.new_time();
            i.pressed(id, of);
            i.settle(id, of);
            of
        }
        "click" | "auxclick" => match id(vm) {
            // It is the click of a key.
            ..=-1 => inputs(vm).key,
            id => {
                let i = inputs(vm);
                let of = i.of_pointer(id);
                // A press has one click. That which a label hands on to its
                // control is nothing that the person did.
                i.pointers.retain(|p| p.0 != id);
                of
            }
        },
        _ => 0,
    }
}
fn number(vm: &mut Vm, e: Obj, name: &str) -> Option<f64> {
    let name = vm.intern(name);
    let ev = event::data(vm, e);
    ev.fields.iter().find(|f| f.0 == name)?.1.as_num()
}
/// All who listened to an event have heard of it.
pub fn ends(vm: &mut Vm, e: Obj, mut s: Seen, target: Value) {
    let r = vm.realm_of(e);
    vm.in_realm(r, |vm| {
        s.ended = super::now(page(vm)).max(s.began);
        s.target = crate::conv::as_node(vm, target);
        let id = match s.kind {
            "pointerdown" => number(vm, e, "pointerId").map(|n| n as i32),
            _ => None,
        };
        let i = inputs(vm);
        if let Some(k) = COUNTED.iter().position(|&k| k == s.kind) {
            i.counts.resize(COUNTED.len(), 0);
            i.counts[k] = i.counts[k].saturating_add(1);
            let (n, map) = (i.counts[k], i.map);
            if let Some(map) = map {
                let name = vm.new_str(COUNTED[k]);
                _ = sets::map_set(vm, map, name, Value::from_u32(n));
            }
        }
        let i = inputs(vm);
        match i.down.iter_mut().find(|d| Some(d.0) == id) {
            Some(d) => {
                s.took = took(&s, s.ended);
                d.1 = Some(s);
            }
            None => i.over.push(s),
        }
        soon(vm);
    });
}
fn soon(vm: &mut Vm) {
    let i = inputs(vm);
    if !i.over.is_empty() && !std::mem::replace(&mut i.soon, true) {
        crate::task::queue(vm, tell, Value::UNDEFINED);
    }
}
/// Times are told in steps of eight, or they would say too much of what else
/// the machine does.
fn took(s: &Seen, now: f64) -> f64 {
    ((now - s.start) / 8.0).round() * 8.0
}
/// The page has had its turn since, and what these events changed can be seen.
fn tell(vm: &mut Vm, _: Value) -> Res<()> {
    let now = super::now(page(vm));
    let i = inputs(vm);
    i.soon = false;
    let waits = i.down.iter().any(|d| d.1.is_some());
    for mut s in std::mem::take(&mut i.over) {
        if s.took == 0.0 {
            s.took = took(&s, now);
        }
        let i = inputs(vm);
        let opens = match s.kind {
            "pointerdown" => s.of != 0,
            "click" | "keydown" | "mousedown" => !waits,
            _ => false,
        };
        if opens && !std::mem::replace(&mut i.first, true) {
            let o = make(vm, &s, "first-input");
            add(vm, o)?;
        }
        if s.took >= LEAST {
            slow(vm, &s)?;
        }
    }
    Ok(())
}
/// Tells the observers that want to hear of so slow an event.
fn slow(vm: &mut Vm, s: &Seen) -> Res<()> {
    let mut made = None;
    if s.took >= USUAL {
        if inputs(vm).kept.len() < KEPT {
            let o = make(vm, s, "event");
            inputs(vm).kept.push(o);
            made = Some(o);
        } else {
            inputs(vm).dropped += 1;
        }
    }
    for w in part(vm).observers.clone() {
        let wants = {
            let w = observer(vm, w.into())?;
            s.took >= w.least && w.kinds.iter().any(|k| k == "event")
        };
        if !wants {
            continue;
        }
        let o = match made {
            Some(o) => o,
            None => *made.insert(make(vm, s, "event")),
        };
        observer(vm, w.into())?.waiting.push(o);
        super::tell_soon(vm);
    }
    Ok(())
}
fn make(vm: &mut Vm, s: &Seen, kind: &'static str) -> Obj {
    let target = wrap_or_null(vm, s.target);
    let mut e = Entry::plain(kind, Text::from(s.kind), s.start, s.took);
    e.detail = target;
    e.timed = Some(Box::new(Timed {
        began: s.began,
        ended: s.ended,
        cancelable: s.cancelable,
        of: s.of,
        selector: s.target.map(|n| selector(vm, n)).unwrap_or_default(),
    }));
    let o = crate::idl::new_object(vm, &PERFORMANCE_EVENT_TIMING, e);
    vm.root(o.into());
    o
}
/// A short selector for an element, for whoever reads of it elsewhere.
pub(super) fn selector(vm: &mut Vm, n: NodeId) -> String {
    let dom = &page(vm).dom;
    let Some(e) = dom.element(n) else {
        return String::new();
    };
    let mut out = e.name.local.to_ascii_uppercase().to_string();
    if let Some(id) = dom.attr(n, &local_name!("id")).filter(|t| !t.is_empty()) {
        out.push('#');
        out += &crate::css::grammar::escaped(&id.to_str());
    } else if let Some(src) = dom.attr(n, &local_name!("src")) {
        let src = src.to_str().replace('\\', "\\\\").replace('"', "\\\"");
        if src.len() < 1000 && !src.contains(['\n', '\r', '\u{c}']) {
            out += &format!("[src=\"{src}\"]");
        }
    }
    out
}
/// The slow events so far, for an observer that asks for them.
pub fn kept(vm: &mut Vm) -> Vec<Obj> {
    inputs(vm).kept.clone()
}
pub fn dropped(vm: &mut Vm) -> usize {
    inputs(vm).dropped
}
/// From how many milliseconds on an observer hears of an event.
pub fn least(asked: Option<f64>) -> f64 {
    asked.unwrap_or(USUAL).max(LEAST)
}

pub static PERFORMANCE_EVENT_TIMING: Interface = Interface {
    name: "PerformanceEventTiming",
    parent: Some(&PERFORMANCE_ENTRY),
    attrs: &[
        ro("processingStart", timed).with(0),
        ro("processingEnd", timed).with(1),
        ro("cancelable", timed).with(2),
        ro("target", timed).with(3),
        ro("targetSelector", timed).with(4),
        ro("interactionId", timed).with(5),
    ],
    methods: &[op("toJSON", 0, |vm, c| {
        timed(vm, c)?;
        let own = PERFORMANCE_EVENT_TIMING.attrs.iter().map(|a| a.name);
        let mut names = vec!["name", "entryType", "startTime", "duration", "navigationId"];
        names.extend(own.filter(|&n| n != "target"));
        json(vm, c.this, &names)
    })],
    ..INTERFACE
};
fn timed(vm: &mut Vm, c: &Call) -> Res<Value> {
    let e = entry_of(vm, c.this)?;
    let target = e.detail;
    let Some(t) = &e.timed else {
        return crate::idl::illegal_this(vm);
    };
    Ok(match c.data {
        0 => Value::num(t.began),
        1 => Value::num(t.ended),
        2 => Value::bool(t.cancelable),
        // What has left the page is not to be held on to by this.
        3 => match crate::conv::as_node(vm, target) {
            Some(n) if page(vm).dom.node(n).connected => target,
            _ => Value::NULL,
        },
        4 => {
            let selector = t.selector.clone();
            vm.new_str(&selector)
        }
        _ => Value::num(t.of as f64),
    })
}

/// `performance.eventCounts`, which only looks like a map: it is made into one
/// when a script asks, as events come much more often than such scripts.
static EVENT_COUNTS: Interface = Interface {
    name: "EventCounts",
    attrs: &[ro("size", |vm, c| {
        this_single(vm, c, &EVENT_COUNTS)?;
        Ok(Value::from_usize(COUNTED.len()))
    })],
    methods: &[
        op("entries", 0, |vm, c| walk(vm, c, IterKind::MapEntries)),
        op("forEach", 1, |vm, c| {
            let all = map(vm, c)?;
            crate::highlights::for_each(vm, c, all, false)
        }),
        op("get", 1, |vm, c| {
            Ok(match count(vm, c)? {
                Some(n) => Value::from_u32(n),
                None => Value::UNDEFINED,
            })
        }),
        op("has", 1, |vm, c| Ok(Value::bool(count(vm, c)?.is_some()))),
        op("keys", 0, |vm, c| walk(vm, c, IterKind::MapKeys)),
        op("values", 0, |vm, c| walk(vm, c, IterKind::MapValues)),
    ],
    later: Some(|vm, _, proto| crate::highlights::walked_by(vm, proto, "entries")),
    ..INTERFACE
};
fn count(vm: &mut Vm, c: &Call) -> Res<Option<u32>> {
    this_single(vm, c, &EVENT_COUNTS)?;
    crate::idl::need(vm, c, 1)?;
    let name = c.arg(vm, 0);
    let name = vm.to_text(name)?;
    let at = COUNTED.iter().position(|&k| *k == *name);
    Ok(at.map(|k| inputs(vm).count(k)))
}
fn map(vm: &mut Vm, c: &Call) -> Res<Obj> {
    this_single(vm, c, &EVENT_COUNTS)?;
    // Who walks through them is to see what happens meanwhile.
    if let Some(all) = inputs(vm).map {
        return Ok(all);
    }
    let all = sets::new_map(vm);
    vm.root(all.into());
    for (k, name) in COUNTED.iter().enumerate() {
        let (name, n) = (vm.new_str(name), inputs(vm).count(k));
        sets::map_set(vm, all, name, Value::from_u32(n))?;
    }
    inputs(vm).map = Some(all);
    Ok(all)
}
fn walk(vm: &mut Vm, c: &Call, kind: IterKind) -> Res<Value> {
    let all = map(vm, c)?;
    Ok(sets::new_iterator(vm, all, kind))
}

/// What a window has of this and a worker has not.
pub fn install(vm: &mut Vm) {
    crate::idl::install(vm, &PERFORMANCE_EVENT_TIMING);
    crate::idl::install(vm, &EVENT_COUNTS);
    let proto = crate::idl::install(vm, &super::PERFORMANCE);
    let counts = ro("eventCounts", |vm, c| {
        this_single(vm, c, &super::PERFORMANCE)?;
        if let Some(o) = inputs(vm).object {
            return Ok(o.into());
        }
        let o = single(vm, &EVENT_COUNTS);
        inputs(vm).object = Some(o);
        Ok(o.into())
    });
    let times = ro("interactionCount", |vm, c| {
        this_single(vm, c, &super::PERFORMANCE)?;
        Ok(Value::num(inputs(vm).times as f64))
    });
    members(vm, proto, &[counts, times], &[]);
}
