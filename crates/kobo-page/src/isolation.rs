//! Pages that stand apart from all others, and the memory that only those may
//! have in common.
//!
//! A page does when its server says so with `Cross-Origin-Opener-Policy` and
//! `Cross-Origin-Embedder-Policy`: then nobody else knows its window, and
//! whatever is brought into it was lent to it. Its scripts get
//! `SharedArrayBuffer`, whose memory its windows and workers of the same origin
//! see at once, and a worker can wait there until another script wakes it.
//!
//! All of them take turns in one engine, so what one writes the next one reads,
//! and a worker that waits is put aside like one that waits for a file.

use crate::embedding::Embeds;
use crate::page::{page, Page, Part};
use crate::windows::Origin;
use kobo_dom::NodeId;
use kobo_js::agents::Waits;
use kobo_js::data::Kind;
use kobo_js::heap::Marker;
use kobo_js::{Obj, RealmId, Res, Value, Vm};
use std::any::Any;
use std::collections::HashMap;
use std::rc::{Rc, Weak};
use std::time::Duration;

/// Whether the running window or worker stands apart, as it was found when that
/// began.
#[derive(Default)]
struct Apart(bool);
impl Part for Apart {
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
/// `crossOriginIsolated`
pub fn is_apart(vm: &mut Vm) -> bool {
    page(vm).part_ref::<Apart>().is_some_and(|a| a.0)
}
/// Says it of a worker or worklet that is about to begin, see [`of_worker`].
pub fn set(p: &mut Page, is_apart: bool) {
    if is_apart {
        p.part::<Apart>().0 = true;
    }
}
/// Finds out about the window that is about to begin.
pub fn window_begins(vm: &mut Vm) {
    let p = page(vm);
    let doc = p.doc();
    let is_apart = is_window_apart(p, doc);
    set(p, is_apart);
    hide(vm);
}
fn is_window_apart(p: &Page, doc: NodeId) -> bool {
    const NAME: &str = "cross-origin-isolated";
    // Nearly every page is done with after the first question.
    crate::csp::embeds(p, doc) != Embeds::Anything
        && crate::frame::keeps_to_itself(p, doc)
        && crate::permissions::is_allowed(p, NAME)
        && crate::frame::docs_around(p, doc)
            .into_iter()
            .all(|d| crate::csp::embeds(p, d) != Embeds::Anything)
        && crate::frame::is_lent(p, doc, NAME)
}
/// Whether a worker stands apart. One that has a maker of its own does if that
/// one does, while others go by what came with their script alone.
pub fn of_worker(vm: &mut Vm, doc: NodeId, maker: Option<RealmId>) -> bool {
    if crate::csp::embeds(page(vm), doc) == Embeds::Anything {
        return false;
    }
    maker.is_none_or(|r| vm.has_realm(r) && vm.in_realm(r, is_apart))
}
/// Memory that several scripts see at once is only for those that stand apart
/// from all others.
pub fn hide(vm: &mut Vm) {
    if !is_apart(vm) {
        let (global, name) = (vm.global, vm.intern("SharedArrayBuffer"));
        let _ = vm.delete(global, name);
    }
}

// ---- Memory on its way ----

/// Who may see the same memory: the windows of an origin that can know of each
/// other, and the workers they have made. A worker that several windows have in
/// common is on its own with those it has made.
#[derive(PartialEq)]
struct Cluster {
    origin: Option<Origin>,
    group: u32,
    worker: u32,
}
/// How deep workers that have made each other are followed at most.
const DEEPEST: usize = 64;

fn cluster(vm: &mut Vm) -> Cluster {
    let mut r = vm.realm();
    #[cfg(feature = "sound")]
    if let Some(owner) = crate::audio::owner_of(page(vm), r) {
        r = owner;
    }
    for _ in 0..DEEPEST {
        let maker = match crate::workers::is_made_for_one(page(vm), r) {
            true => crate::workers::maker_of(page(vm), r),
            false => None,
        };
        let Some(maker) = maker else { break };
        r = maker;
    }
    let worker = crate::workers::turn_in(vm, r);
    let p = page(vm);
    Cluster {
        origin: p.origin_of(r).cloned(),
        group: crate::frame::group_at(p, r),
        worker,
    }
}
/// The memory of a `SharedArrayBuffer` in a message. It lives as long as the
/// message does.
pub struct Memory {
    of: Obj,
    cluster: Cluster,
}
/// All memory that is on its way.
#[derive(Default)]
struct Passing(HashMap<Obj, Weak<Memory>>);
impl Part for Passing {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        for (&o, memory) in &self.0 {
            if memory.strong_count() > 0 {
                m.object(o);
            }
        }
    }
    fn swept(&mut self, _: &Marker) {
        self.0.retain(|_, memory| memory.strong_count() > 0);
    }
}
/// Puts the memory of a shared buffer into a message, if whoever runs may give
/// it to anybody.
pub fn pass(vm: &mut Vm, buffer: Obj) -> Option<Rc<Memory>> {
    if !is_apart(vm) {
        return None;
    }
    let of = vm.memory_of(buffer);
    let known = page(vm).part::<Passing>().0.get(&of);
    if let Some(memory) = known.and_then(Weak::upgrade) {
        return Some(memory);
    }
    let cluster = cluster(vm);
    let memory = Rc::new(Memory { of, cluster });
    let all = page(vm).part::<Passing>();
    all.0.insert(of, Rc::downgrade(&memory));
    Some(memory)
}
/// Takes it out again. `None` if it is not for whoever reads the message.
pub fn receive(vm: &mut Vm, memory: &Memory) -> Option<Obj> {
    if cluster(vm) != memory.cluster {
        return None;
    }
    vm.show_shared(memory.of)
}
/// Whether something is a shared buffer or a view of one.
pub fn is_shared(vm: &Vm, v: Value) -> bool {
    let Some(o) = v.as_object() else {
        return false;
    };
    let buffer = match &vm.heap.head(o).kind {
        Kind::Typed(t) | Kind::DataView(t) => t.buffer,
        _ => o,
    };
    vm.buffer_data(buffer).is_some_and(|b| b.shared)
}
/// Most of what takes bytes wants to have them for itself while it is at work,
/// and refuses those that others may change meanwhile.
pub fn own_bytes_only(vm: &mut Vm, v: Value) -> Res<()> {
    match is_shared(vm, v) {
        true => Err(vm.type_error("The bytes are in memory that is shared.")),
        false => Ok(()),
    }
}

// ---- Waiting there ----

/// The windows and workers with promises that somebody is to wake.
#[derive(Default)]
struct Sleepers(Vec<RealmId>);
impl Part for Sleepers {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}
/// How `Atomics` waits here.
pub const WAITS: Waits = Waits {
    may: crate::workers::may_wait,
    park: crate::workers::wait_woken,
    later,
    woke,
};
fn later(vm: &mut Vm, limit: Option<Duration>) {
    let r = vm.realm();
    let all = &mut page(vm).part::<Sleepers>().0;
    if !all.contains(&r) {
        all.push(r);
    }
    if let Some(limit) = limit {
        // A moment later, so that its time is over by then.
        let ms = limit.as_secs_f64() * 1000.0 + 1.0;
        crate::task::after(vm, ms, wake, Value::UNDEFINED);
    }
}
fn woke(vm: &mut Vm) {
    let own = vm.realm();
    let mut all = std::mem::take(&mut page(vm).part::<Sleepers>().0);
    all.retain(|&r| vm.has_realm(r));
    for &r in all.iter().filter(|&&r| r != own) {
        crate::task::queue_in(vm, r, wake, Value::UNDEFINED);
    }
    page(vm).part::<Sleepers>().0 = all;
}
/// Keeps the promises of the running realm whose time has come.
fn wake(vm: &mut Vm, _: Value) -> Res<()> {
    vm.expire_waits();
    if !vm.has_waits() {
        let r = vm.realm();
        page(vm).part::<Sleepers>().0.retain(|&x| x != r);
    }
    Ok(())
}

#[cfg(test)]
mod tests;
