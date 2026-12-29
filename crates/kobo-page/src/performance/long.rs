//! Tasks that kept a page from answering for so long that a person notices.
//!
//! They are few, so all of them are noted, for observers that ask for what was
//! before them. Entries are only made for a window in which one does.

use super::shown::{self, at, more, more_json, TASK};
use super::PERFORMANCE_ENTRY;
use crate::conv;
use crate::frame::frame_at;
use crate::idl::{illegal_this, new_object, op, ro, Interface, INTERFACE};
use crate::page::{page, Page, Part};
use kobo_dom::{local_name, LocalName, Text};
use kobo_js::data::HostData;
use kobo_js::{Call, RealmId, Res, Value, Vm};
use std::any::Any;
use std::time::Duration;

/// From this on it counts.
const LONG: Duration = Duration::from_millis(50);
/// So many are noted before anybody asks.
const NOTED: usize = 200;

struct Long {
    start: f64,
    took: f64,
    /// The window that it was the work of.
    of: RealmId,
}
/// Those of all windows of a page.
#[derive(Default)]
pub struct Tasks {
    all: Vec<Long>,
    /// How many are gone from the front of the list.
    gone: usize,
}
impl Part for Tasks {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}
/// How many of them a window has made entries of.
#[derive(Default)]
struct Told(usize);
impl Part for Told {
    fn per_window() -> bool {
        true
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

/// A task of the page is over.
pub fn ran(vm: &mut Vm, took: Duration) {
    super::frames::ran(vm, took);
    if took < LONG {
        return;
    }
    let p = page(vm);
    let took = took.as_secs_f64() * 1e3;
    let start = (p.time() - took).max(0.0);
    let of = p.ran_in;
    let t = p.part::<Tasks>();
    if t.all.len() >= NOTED * 2 {
        t.all.drain(..NOTED);
        t.gone += NOTED;
    }
    t.all.push(Long {
        start,
        took: took.round(),
        of,
    });
    for r in crate::frame::windows(p) {
        let asks = page(vm).part_of::<shown::Shown>(r);
        if asks.is_some_and(|s| s.asks(TASK)) {
            vm.in_realm(r, catch_up);
        }
    }
}
/// Makes entries of what this window has not been told of.
pub fn catch_up(vm: &mut Vm) {
    let p = page(vm);
    let t = p.part::<Tasks>();
    let all = t.gone + t.all.len();
    let from = std::mem::replace(&mut p.part::<Told>().0, all);
    let me = vm.realm();
    let now = super::now(page(vm));
    for i in from..all {
        let p = page(vm);
        let t = p.part::<Tasks>();
        let Some(l) = i.checked_sub(t.gone).and_then(|i| t.all.get(i)) else {
            continue;
        };
        let (start, took, of) = (l.start, l.took, l.of);
        if start + took <= p.part::<super::Timeline>().zero {
            // That was before this window had its document.
            continue;
        }
        let start = super::own(p, start);
        let name = relation(p, me, of);
        let holder = holder(p, me, of);
        let by = new_object(vm, &TASK_ATTRIBUTION_TIMING, By(holder));
        let all = conv::frozen(vm, vec![by.into()]).unwrap_or(Value::NULL);
        vm.root(all);
        let o = shown::make(vm, TASK, name, [start, took], vec![all]);
        // It was over by now, however late it is told of.
        shown::tell(vm, TASK, o, start + took, now);
    }
}
fn parent(p: &Page, r: RealmId) -> Option<RealmId> {
    Some(p.realm_of_node(frame_at(p, r)?))
}
/// Whether one window is somewhere in another one. Frames are not deeper in
/// each other than a few dozen.
pub(super) fn is_within(p: &Page, inner: RealmId, outer: RealmId) -> bool {
    std::iter::successors(parent(p, inner), |&r| parent(p, r))
        .take(1000)
        .any(|r| r == outer)
}
pub(super) fn is_ours(p: &Page, a: RealmId, b: RealmId) -> bool {
    match (p.origin_of(a), p.origin_of(b)) {
        (Some(a), Some(b)) => a == b,
        _ => a == b,
    }
}
/// How the window that a task was of stands to the one that is told.
fn relation(p: &Page, me: RealmId, of: RealmId) -> &'static str {
    let ours = is_ours(p, me, of);
    match () {
        () if me == of => "self",
        () if is_within(p, me, of) && ours => "same-origin-ancestor",
        () if is_within(p, me, of) => "cross-origin-ancestor",
        () if is_within(p, of, me) && ours => "same-origin-descendant",
        () if is_within(p, of, me) => "cross-origin-descendant",
        () if ours => "same-origin",
        () => "cross-origin-unreachable",
    }
}
/// What holds the window that a task was of: the kind of element, and its
/// address, id and name.
struct Holder {
    kind: &'static str,
    said: [Text; 3],
}
fn holder(p: &Page, me: RealmId, of: RealmId) -> Holder {
    let nobody = Holder {
        kind: "window",
        said: Default::default(),
    };
    // Of its own frames a window knows all, and of where it is itself only
    // what it could look up.
    let mut at = of;
    let mut steps = 0;
    if of != me && !is_within(p, of, me) {
        return nobody;
    }
    while of != me && parent(p, at) != Some(me) && steps < 1000 {
        let Some(up) = parent(p, at) else {
            return nobody;
        };
        at = up;
        steps += 1;
    }
    let Some(n) = frame_at(p, at) else {
        return nobody;
    };
    if of == me && !is_ours(p, me, p.realm_of_node(n)) {
        return nobody;
    }
    let Some(e) = p.dom.element(n) else {
        return nobody;
    };
    let (kind, src) = match &*e.name.local {
        "iframe" => ("iframe", local_name!("src")),
        "frame" => ("frame", local_name!("src")),
        "embed" => ("embed", local_name!("src")),
        "object" => ("object", local_name!("data")),
        _ => return nobody,
    };
    let said = |name: &LocalName| p.dom.attr(n, name).cloned().unwrap_or_default();
    Holder {
        kind,
        said: [
            said(&src),
            said(&local_name!("id")),
            said(&local_name!("name")),
        ],
    }
}

pub static PERFORMANCE_LONG_TASK_TIMING: Interface = Interface {
    name: "PerformanceLongTaskTiming",
    parent: Some(&PERFORMANCE_ENTRY),
    attrs: &[ro("attribution", more).with(at(TASK, 0))],
    methods: &[op("toJSON", 0, |vm, c| {
        more_json(vm, c, &PERFORMANCE_LONG_TASK_TIMING)
    })],
    ..INTERFACE
};
/// Who a task was of. It is said to be an entry, but is on no list of them.
struct By(Holder);
impl HostData for By {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}
static TASK_ATTRIBUTION_TIMING: Interface = Interface {
    name: "TaskAttributionTiming",
    parent: Some(&PERFORMANCE_ENTRY),
    attrs: &[
        ro("name", by).with(5),
        ro("entryType", by).with(6),
        ro("startTime", by).with(7),
        ro("duration", by).with(7),
        ro("navigationId", by).with(8),
        ro("containerType", by).with(3),
        ro("containerSrc", by).with(0),
        ro("containerId", by).with(1),
        ro("containerName", by).with(2),
    ],
    methods: &[op("toJSON", 0, |vm, c| {
        by(vm, c)?;
        let names: Vec<&str> = TASK_ATTRIBUTION_TIMING
            .attrs
            .iter()
            .map(|a| a.name)
            .collect();
        super::json(vm, c.this, &names)
    })],
    ..INTERFACE
};
fn by(vm: &mut Vm, c: &Call) -> Res<Value> {
    let Some(b) = vm.host_data::<By>(c.this) else {
        return illegal_this(vm);
    };
    let kind = b.0.kind;
    if let Some(t) = b.0.said.get(c.data as usize) {
        let t = t.clone();
        return Ok(conv::value(vm, &t));
    }
    Ok(match c.data {
        3 => vm.new_str(kind),
        5 => vm.new_str("unknown"),
        6 => vm.new_str("taskattribution"),
        8 => Value::num(super::part(vm).visit as f64),
        _ => Value::ZERO,
    })
}
pub fn install(vm: &mut Vm) {
    crate::idl::install(vm, &PERFORMANCE_LONG_TASK_TIMING);
    crate::idl::install(vm, &TASK_ATTRIBUTION_TIMING);
}
