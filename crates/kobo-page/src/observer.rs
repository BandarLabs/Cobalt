//! `MutationObserver`, and the microtask in which it and slots tell of changes.

use crate::budget::RECORD;
use crate::conv;
use crate::event::{fire, Target, BUBBLES};
use crate::idl::{illegal_this, need, op, ro, Interface, INTERFACE};
use crate::page::{page, wrap, wrap_or_null, Page, Part};
use crate::rest;
use kobo_dom::{Change, LocalName, Namespace, NodeId, Text};
use kobo_js::data::{HostData, Kind};
use kobo_js::{Call, Marker, Obj, Res, Value, Vm};
use std::any::Any;
use std::collections::HashMap;
use std::rc::Rc;

pub static MUTATION_OBSERVER: Interface = Interface {
    name: "MutationObserver",
    make: Some((1, make_observer)),
    methods: &[
        op("observe", 1, observe),
        op("disconnect", 0, disconnect),
        op("takeRecords", 0, take_records),
    ],
    ..INTERFACE
};
pub static MUTATION_RECORD: Interface = Interface {
    name: "MutationRecord",
    attrs: &[
        ro("type", record_get).with(0),
        ro("target", record_get).with(1),
        ro("addedNodes", record_get).with(2),
        ro("removedNodes", record_get).with(3),
        ro("previousSibling", record_get).with(4),
        ro("nextSibling", record_get).with(5),
        ro("attributeName", record_get).with(6),
        ro("attributeNamespace", record_get).with(7),
        ro("oldValue", record_get).with(8),
    ],
    ..INTERFACE
};

pub fn install(vm: &mut Vm) {
    crate::idl::install(vm, &MUTATION_OBSERVER);
    crate::idl::install(vm, &MUTATION_RECORD);
}

/// What a script asked to be told about.
#[derive(Default)]
struct Wants {
    child_list: bool,
    attributes: bool,
    data: bool,
    subtree: bool,
    old_attribute: bool,
    old_data: bool,
    filter: Option<Vec<Text>>,
}
/// One observer on one node.
struct Watch {
    observer: Obj,
    wants: Rc<Wants>,
    /// Put on a node when it left a tree that is observed as a whole, so that
    /// what happens to it before the observer runs is not missed.
    transient: bool,
}
/// The object of a `MutationObserver`.
struct Observer {
    callback: Value,
    /// Observers are told in the order they were made.
    turn: u32,
    /// Where it was put. Some may be nodes it has long left.
    nodes: Vec<NodeId>,
}
impl HostData for Observer {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        m.value(self.callback);
    }
}

/// A record before a script sees it.
#[derive(Clone)]
struct Record {
    kind: &'static str,
    target: NodeId,
    added: Vec<NodeId>,
    removed: Vec<NodeId>,
    prev: Option<NodeId>,
    next: Option<NodeId>,
    name: Option<(LocalName, Namespace)>,
    old: Option<Text>,
}

#[derive(Default)]
pub struct Observers {
    /// The observers on each node, with the node's object, which tells whether
    /// the node is still in use.
    on: HashMap<NodeId, (Obj, Vec<Watch>)>,
    /// Observers with something to tell, in the order it came up.
    pending: Vec<(Obj, Vec<Record>)>,
    /// Slots that are to hear `slotchange`.
    slots: Vec<NodeId>,
    queued: bool,
    made: u32,
}
impl Part for Observers {
    fn weigh(&self) -> usize {
        let records = self.pending.iter().flat_map(|p| &p.1);
        let of_record = |r: &Record| {
            let nodes = r.added.len() + r.removed.len();
            RECORD + nodes * 4 + r.old.as_ref().map_or(0, Text::bytes)
        };
        let watches: usize = self.on.values().map(|w| 100 + w.1.len() * 64).sum();
        records.map(of_record).sum::<usize>() + watches
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        for p in &self.pending {
            m.object(p.0);
        }
    }
    fn trace_more(&self, m: &mut Marker) -> bool {
        let mut more = false;
        for (node, list) in self.on.values() {
            if m.has_object(*node) {
                for w in list {
                    if !m.has_object(w.observer) {
                        m.object(w.observer);
                        more = true;
                    }
                }
            }
        }
        more
    }
    fn nodes(&self) -> Vec<NodeId> {
        let mut out = self.slots.clone();
        for r in self.pending.iter().flat_map(|p| &p.1) {
            out.push(r.target);
            out.extend(r.added.iter().chain(&r.removed));
            out.extend(r.prev);
            out.extend(r.next);
        }
        out
    }
    fn swept(&mut self, m: &Marker) {
        self.on.retain(|_, (node, _)| m.has_object(*node));
    }
}

fn make_observer(vm: &mut Vm, c: &Call) -> Res<Value> {
    if !c.is_construct() {
        return Err(vm.type_error("Constructor MutationObserver requires 'new'"));
    }
    need(vm, c, 1)?;
    let f = c.arg(vm, 0);
    let callback = conv::callback(vm, f)?;
    let proto = page(vm).proto_for(c, &MUTATION_OBSERVER).resolve(vm)?;
    let part = page(vm).part::<Observers>();
    part.made += 1;
    let data = Observer {
        callback,
        turn: part.made,
        nodes: Vec::new(),
    };
    Ok(vm.new_with(proto, Kind::host(data)).into())
}

fn this_observer(vm: &mut Vm, c: &Call) -> Res<Obj> {
    match (vm.host_data::<Observer>(c.this), c.this.as_object()) {
        (Some(_), Some(o)) => Ok(o),
        _ => illegal_this(vm),
    }
}

fn observe(vm: &mut Vm, c: &Call) -> Res<Value> {
    let me = this_observer(vm, c)?;
    need(vm, c, 1)?;
    let (target, options) = (c.arg(vm, 0), c.arg(vm, 1));
    let n = conv::node(vm, target)?;
    let filter = match conv::member(vm, options, "attributeFilter")? {
        Some(v) => {
            let mut names = Vec::new();
            for v in conv::sequence(vm, v)? {
                names.push(conv::text(vm, v)?);
            }
            Some(names)
        }
        None => None,
    };
    let mut flags = [None; 6];
    for (flag, name) in flags.iter_mut().zip([
        "attributeOldValue",
        "attributes",
        "characterData",
        "characterDataOldValue",
        "childList",
        "subtree",
    ]) {
        *flag = conv::member(vm, options, name)?.map(|v| vm.truthy(v));
    }
    let [old_attribute, attributes, data, old_data, child_list, subtree] = flags;
    let wants = Wants {
        child_list: child_list == Some(true),
        attributes: attributes.unwrap_or(old_attribute.is_some() || filter.is_some()),
        data: data.unwrap_or(old_data.is_some()),
        subtree: subtree == Some(true),
        old_attribute: old_attribute == Some(true),
        old_data: old_data == Some(true),
        filter,
    };
    let wrong = if !wants.child_list && !wants.attributes && !wants.data {
        "One of childList, attributes and characterData has to be asked for."
    } else if wants.old_attribute && !wants.attributes {
        "attributeOldValue needs attributes."
    } else if wants.filter.is_some() && !wants.attributes {
        "attributeFilter needs attributes."
    } else if wants.old_data && !wants.data {
        "characterDataOldValue needs characterData."
    } else {
        ""
    };
    if !wrong.is_empty() {
        return Err(vm.type_error(wrong));
    }
    let wants = Rc::new(wants);
    let object = target.as_object().expect("it is a node");
    let p = page(vm);
    p.dom.watched = true;
    let on = &mut p.part::<Observers>().on;
    let list = &mut on.entry(n).or_insert_with(|| (object, Vec::new())).1;
    let old = list.iter_mut().find(|w| w.observer == me && !w.transient);
    if let Some(w) = old {
        let was = std::mem::replace(&mut w.wants, wants);
        // What was put on nodes on the strength of the old wishes goes.
        drop_watches(on, |w| w.transient && Rc::ptr_eq(&w.wants, &was));
        return Ok(Value::UNDEFINED);
    }
    list.push(Watch {
        observer: me,
        wants,
        transient: false,
    });
    if let Some(o) = vm.host_data_mut::<Observer>(me.into()) {
        o.nodes.push(n);
    }
    Ok(Value::UNDEFINED)
}
fn drop_watches(on: &mut HashMap<NodeId, (Obj, Vec<Watch>)>, gone: impl Fn(&Watch) -> bool) {
    on.retain(|_, (_, list)| {
        list.retain(|w| !gone(w));
        !list.is_empty()
    });
}
/// Takes an observer off its nodes, or only what was put there for a while.
fn leave(vm: &mut Vm, me: Obj, transient_only: bool) {
    let Some(o) = vm.host_data_mut::<Observer>(me.into()) else {
        return;
    };
    let nodes = std::mem::take(&mut o.nodes);
    let mut stays = Vec::new();
    let p = page(vm);
    let on = &mut p.part::<Observers>().on;
    for n in nodes {
        let Some((_, list)) = on.get_mut(&n) else {
            continue;
        };
        list.retain(|w| w.observer != me || (transient_only && !w.transient));
        if list.iter().any(|w| w.observer == me) && !stays.contains(&n) {
            stays.push(n);
        }
        if list.is_empty() {
            on.remove(&n);
        }
    }
    let any = !on.is_empty();
    p.dom.watched = any;
    if let Some(o) = vm.host_data_mut::<Observer>(me.into()) {
        o.nodes = stays;
    }
}
fn disconnect(vm: &mut Vm, c: &Call) -> Res<Value> {
    let me = this_observer(vm, c)?;
    leave(vm, me, false);
    page(vm)
        .part::<Observers>()
        .pending
        .retain(|(o, _)| *o != me);
    Ok(Value::UNDEFINED)
}
fn take_records(vm: &mut Vm, c: &Call) -> Res<Value> {
    let me = this_observer(vm, c)?;
    // The entry stays, for the microtask still has to visit this observer.
    let part = page(vm).part::<Observers>();
    let records = match part.pending.iter_mut().find(|(o, _)| *o == me) {
        Some((_, r)) => std::mem::take(r),
        None => Vec::new(),
    };
    let keep = page(vm).held.len();
    let list = objects(vm, records);
    page(vm).held.truncate(keep);
    Ok(vm.new_array(list).into())
}

impl Observers {
    fn take(&mut self, me: Obj) -> Vec<Record> {
        match self.pending.iter().position(|(o, _)| *o == me) {
            Some(i) => self.pending.remove(i).1,
            None => Vec::new(),
        }
    }
    /// The records of an observer, which will be visited by the microtask even
    /// if there are none.
    fn entry(&mut self, me: Obj) -> &mut Vec<Record> {
        let at = self.pending.iter().position(|(o, _)| *o == me);
        let at = at.unwrap_or_else(|| {
            self.pending.push((me, Vec::new()));
            self.pending.len() - 1
        });
        &mut self.pending[at].1
    }
}

// ---- Taking down what changed ----

/// Writes down what the observers have to hear of these changes. No script runs
/// in here, so all is on record before any gets to change more.
pub fn record(vm: &mut Vm, changes: &[Change]) {
    if !page(vm).dom.watched {
        return;
    }
    for c in changes {
        let (r, old) = match c {
            Change::Children {
                target,
                added,
                removed,
                prev,
                next,
            } => (
                Record {
                    kind: "childList",
                    target: *target,
                    added: added.clone(),
                    removed: removed.clone(),
                    prev: *prev,
                    next: *next,
                    name: None,
                    old: None,
                },
                None,
            ),
            Change::Attribute {
                target,
                name,
                ns,
                old,
                ..
            } => (
                Record {
                    kind: "attributes",
                    target: *target,
                    added: Vec::new(),
                    removed: Vec::new(),
                    prev: None,
                    next: None,
                    name: Some((name.clone(), ns.clone())),
                    old: None,
                },
                old.as_ref(),
            ),
            Change::Data { target, old } => (
                Record {
                    kind: "characterData",
                    target: *target,
                    added: Vec::new(),
                    removed: Vec::new(),
                    prev: None,
                    next: None,
                    name: None,
                    old: None,
                },
                Some(old),
            ),
            _ => continue,
        };
        for (observer, wants_old) in interested(page(vm), &r) {
            let mut r = r.clone();
            if wants_old {
                r.old = old.cloned();
            }
            let nodes = r.added.len() + r.removed.len();
            let old = r.old.as_ref().map_or(0, Text::bytes);
            page(vm).charge(RECORD + nodes * 4 + old);
            page(vm).part::<Observers>().entry(observer).push(r);
            queue(vm);
        }
        if let Change::Children {
            target, removed, ..
        } = c
        {
            follow(vm, *target, removed);
        }
    }
}
/// The observers to be told of a record, and whether with the old value.
fn interested(p: &mut Page, r: &Record) -> Vec<(Obj, bool)> {
    let path: Vec<NodeId> = std::iter::once(r.target)
        .chain(p.dom.ancestors(r.target))
        .collect();
    let on = &p.part::<Observers>().on;
    let mut out: Vec<(Obj, bool)> = Vec::new();
    for n in path {
        let Some((_, list)) = on.get(&n) else {
            continue;
        };
        for w in list {
            let o = &w.wants;
            let (wanted, old) = match r.kind {
                "childList" => (o.child_list, false),
                "attributes" => {
                    let passes = match (&o.filter, &r.name) {
                        (Some(f), Some((name, ns))) => {
                            ns.is_empty() && f.iter().any(|t| t.eq_str(name))
                        }
                        _ => true,
                    };
                    (o.attributes && passes, o.old_attribute)
                }
                _ => (o.data, o.old_data),
            };
            if !wanted || (n != r.target && !o.subtree) {
                continue;
            }
            match out.iter_mut().find(|x| x.0 == w.observer) {
                Some(x) => x.1 |= old,
                None => out.push((w.observer, old)),
            }
        }
    }
    out
}
/// Has the observers of a whole tree stay with what was taken out of it.
fn follow(vm: &mut Vm, parent: NodeId, removed: &[NodeId]) {
    if removed.is_empty() {
        return;
    }
    let p = page(vm);
    let path: Vec<NodeId> = std::iter::once(parent)
        .chain(p.dom.ancestors(parent))
        .collect();
    let on = &p.part::<Observers>().on;
    let whole: Vec<(Obj, Rc<Wants>)> = path
        .iter()
        .filter_map(|n| on.get(n))
        .flat_map(|(_, list)| list)
        .filter(|w| w.wants.subtree)
        .map(|w| (w.observer, w.wants.clone()))
        .collect();
    if whole.is_empty() {
        return;
    }
    for &n in removed {
        let object = wrap(vm, n).as_object().expect("a node's object");
        for (observer, wants) in &whole {
            let on = &mut page(vm).part::<Observers>().on;
            on.entry(n)
                .or_insert_with(|| (object, Vec::new()))
                .1
                .push(Watch {
                    observer: *observer,
                    wants: wants.clone(),
                    transient: true,
                });
            if let Some(o) = vm.host_data_mut::<Observer>((*observer).into()) {
                o.nodes.push(n);
            }
            page(vm).part::<Observers>().entry(*observer);
        }
    }
    queue(vm);
}

// ---- Telling ----

/// Sends `slotchange` to a slot with the next microtask that tells of changes.
pub fn signal_slot(vm: &mut Vm, slot: NodeId) {
    let slots = &mut page(vm).part::<Observers>().slots;
    if !slots.contains(&slot) {
        slots.push(slot);
        queue(vm);
    }
}
fn queue(vm: &mut Vm) {
    if !std::mem::replace(&mut page(vm).part::<Observers>().queued, true) {
        vm.enqueue_host(tell, Vec::new(), false);
    }
}
/// The standard's "notify mutation observers".
fn tell(vm: &mut Vm, _: &[Value]) -> Res<()> {
    let ours = vm.lets_park();
    let part = page(vm).part::<Observers>();
    part.queued = false;
    let mut list: Vec<Obj> = part.pending.iter().map(|p| p.0).collect();
    let slots = std::mem::take(&mut part.slots);
    list.sort_by_key(|o| vm.host_data::<Observer>((*o).into()).map(|o| o.turn));
    for &o in &list {
        vm.root(o.into());
    }
    let keep = page(vm).held.len();
    page(vm).held.extend(&slots);
    tell_all(vm, ours, list.into_iter(), slots, keep)
}
/// Tells these observers and then the slots. What the page holds for that is
/// all from `keep` on.
fn tell_all(
    vm: &mut Vm,
    ours: bool,
    mut list: std::vec::IntoIter<Obj>,
    slots: Vec<NodeId>,
    keep: usize,
) -> Res<()> {
    while let Some(o) = list.next() {
        let records = page(vm).part::<Observers>().take(o);
        leave(vm, o, true);
        if records.is_empty() {
            continue;
        }
        let mark = vm.mark();
        let held = page(vm).held.len();
        let records = objects(vm, records);
        page(vm).held.truncate(held);
        let records = vm.new_array(records);
        vm.root(records.into());
        let Some(f) = vm.host_data::<Observer>(o.into()).map(|o| o.callback) else {
            continue;
        };
        let args = [records.into(), o.into()];
        let r = rest::script(vm, ours, |vm| vm.call(f, o.into(), &args));
        if vm.is_parked() {
            let mut left: Vec<Value> = vec![f];
            left.extend(list.as_slice().iter().map(|&o| Value::from(o)));
            rest::later(vm, &left, move |vm, r, kept| {
                let ours = rest::takes(vm);
                if let Err(t) = heard(vm, kept[0], r) {
                    return rest::nothing(end(vm, Err(t), slots, keep));
                }
                rest::nothing(tell_all(vm, ours, list, slots, keep))
            });
            return r.map(|_| ());
        }
        if let Err(t) = heard(vm, f, r) {
            return end(vm, Err(t), slots, keep);
        }
        vm.release(mark);
    }
    // Each would go up through all that is around its slot for nobody.
    if crate::event::is_awaited(vm, "slotchange") {
        for (i, s) in slots.iter().enumerate() {
            let sent = fire(vm, Target::Node(*s), "slotchange", BUBBLES);
            if let Err(t) = sent {
                return end(vm, Err(t), slots[i + 1..].to_vec(), keep);
            }
        }
    }
    end(vm, Ok(()), Vec::new(), keep)
}
/// Reports what the function of an observer has thrown. Fails only when it was
/// ended.
fn heard(vm: &mut Vm, f: Value, r: Res<Value>) -> Res<()> {
    match r {
        Err(t) if !t.is_stopped() => crate::script::report_of(vm, f, t.value()),
        r => r.map(|_| ()),
    }
}
fn end(vm: &mut Vm, done: Res<()>, left: Vec<NodeId>, keep: usize) -> Res<()> {
    page(vm).held.truncate(keep);
    let part = page(vm).part::<Observers>();
    part.slots.extend(left);
    if done.is_err() && !(part.pending.is_empty() && part.slots.is_empty()) {
        // One was ended; the others hear of theirs next time.
        queue(vm);
    }
    done
}

// ---- Records as scripts see them ----

struct RecordObject {
    kind: &'static str,
    /// Target, added, removed, previous, next, name, namespace, old value. The
    /// lists are undefined while they are empty and nobody has looked.
    values: [Value; 8],
}
impl HostData for RecordObject {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        m.values(&self.values);
    }
}
/// The objects for some records. The caller cuts `held` back afterwards.
fn objects(vm: &mut Vm, records: Vec<Record>) -> Vec<Value> {
    let proto = crate::idl::install(vm, &MUTATION_RECORD);
    for r in &records {
        let held = &mut page(vm).held;
        held.push(r.target);
        held.extend(r.added.iter().chain(&r.removed));
        held.extend(r.prev);
        held.extend(r.next);
    }
    let mut out = Vec::with_capacity(records.len());
    for r in records {
        let list = |vm: &mut Vm, nodes: Vec<NodeId>| {
            if nodes.is_empty() {
                Value::UNDEFINED
            } else {
                crate::lists::fixed(vm, nodes)
            }
        };
        let (name, ns) = match &r.name {
            Some((name, ns)) => (
                vm.new_str(name),
                if ns.is_empty() {
                    Value::NULL
                } else {
                    vm.new_str(ns)
                },
            ),
            None => (Value::NULL, Value::NULL),
        };
        vm.root(name);
        vm.root(ns);
        let old = conv::value_or_null(vm, r.old.as_ref());
        vm.root(old);
        let values = [
            wrap(vm, r.target),
            list(vm, r.added),
            list(vm, r.removed),
            wrap_or_null(vm, r.prev),
            wrap_or_null(vm, r.next),
            name,
            ns,
            old,
        ];
        let data = RecordObject {
            kind: r.kind,
            values,
        };
        let o = vm.new_with(proto, Kind::host(data));
        out.push(vm.root(o.into()));
    }
    out
}
fn record_get(vm: &mut Vm, c: &Call) -> Res<Value> {
    let Some(r) = vm.host_data::<RecordObject>(c.this) else {
        return illegal_this(vm);
    };
    if c.data == 0 {
        let kind = r.kind;
        return Ok(vm.new_str(kind));
    }
    let at = c.data as usize - 1;
    let v = r.values[at];
    if !v.is_undefined() {
        return Ok(v);
    }
    let v = crate::lists::fixed(vm, Vec::new());
    if let Some(r) = vm.host_data_mut::<RecordObject>(c.this) {
        r.values[at] = v;
    }
    Ok(v)
}
