//! `TreeWalker`, `NodeIterator` and `NodeFilter`.

use crate::conv;
use crate::error::dom_error;
use crate::idl::{need, op, ro, rw, Interface, INTERFACE};
use crate::page::{page, wrap};
use kobo_dom::tree::IteratorPlace;
use kobo_dom::{Data, Dom, NodeId};
use kobo_js::data::{HostData, Kind};
use kobo_js::shape::attr;
use kobo_js::{Call, Marker, Obj, Res, Value, Vm};
use std::any::Any;
use std::cell::Cell;
use std::rc::Rc;

/// What a walk goes by.
struct Walk {
    root: NodeId,
    show: u32,
    filter: Value,
    /// The filter is being asked, and must not start another walk.
    asking: bool,
    at: At,
}
#[derive(Clone)]
enum At {
    /// `TreeWalker`'s current node.
    Current(Rc<Cell<NodeId>>),
    Iterator(Rc<IteratorPlace>),
}
impl HostData for Walk {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        m.value(self.filter);
    }
}

/// The constants of `NodeFilter`, which is only a name to keep them under:
/// a filter is any object with an `acceptNode`, or a function.
const FILTER: &[(&str, u32)] = &[
    ("FILTER_ACCEPT", 1),
    ("FILTER_REJECT", 2),
    ("FILTER_SKIP", 3),
    ("SHOW_ALL", 0xFFFF_FFFF),
    ("SHOW_ELEMENT", 0x1),
    ("SHOW_ATTRIBUTE", 0x2),
    ("SHOW_TEXT", 0x4),
    ("SHOW_CDATA_SECTION", 0x8),
    ("SHOW_ENTITY_REFERENCE", 0x10),
    ("SHOW_ENTITY", 0x20),
    ("SHOW_PROCESSING_INSTRUCTION", 0x40),
    ("SHOW_COMMENT", 0x80),
    ("SHOW_DOCUMENT", 0x100),
    ("SHOW_DOCUMENT_TYPE", 0x200),
    ("SHOW_DOCUMENT_FRAGMENT", 0x400),
    ("SHOW_NOTATION", 0x800),
];
pub static TREE_WALKER: Interface = Interface {
    name: "TreeWalker",
    attrs: &[
        ro("root", info).with(0),
        ro("whatToShow", info).with(1),
        ro("filter", info).with(2),
        rw("currentNode", current, set_current),
    ],
    methods: &[
        op("parentNode", 0, parent_node),
        op("firstChild", 0, child).with(0),
        op("lastChild", 0, child).with(1),
        op("previousSibling", 0, sibling).with(1),
        op("nextSibling", 0, sibling).with(0),
        op("previousNode", 0, previous_node),
        op("nextNode", 0, next_node),
    ],
    ..INTERFACE
};
pub static NODE_ITERATOR: Interface = Interface {
    name: "NodeIterator",
    attrs: &[
        ro("root", info).with(3),
        ro("referenceNode", info).with(4),
        ro("pointerBeforeReferenceNode", info).with(5),
        ro("whatToShow", info).with(6),
        ro("filter", info).with(7),
    ],
    methods: &[
        op("nextNode", 0, iterate).with(0),
        op("previousNode", 0, iterate).with(1),
        op("detach", 0, |vm, c| {
            place(vm, c)?;
            Ok(Value::UNDEFINED)
        }),
    ],
    ..INTERFACE
};

pub fn install(vm: &mut Vm) {
    for i in [&TREE_WALKER, &NODE_ITERATOR] {
        crate::idl::install(vm, i);
    }
    let name = vm.intern("NodeFilter");
    let run = |vm: &mut Vm, _: &Call| Err(vm.type_error("Illegal constructor"));
    let filter = vm.new_native_data(name, 0, run, 0);
    let global = vm.global;
    vm.def_value(global, "NodeFilter", filter.into(), attr::HIDDEN);
    for &(name, n) in FILTER {
        vm.def_value(filter, name, Value::from_u32(n), attr::E);
    }
}

// ---- Making ----

/// `document.createTreeWalker` and, with a number of one, `createNodeIterator`.
pub fn create(vm: &mut Vm, c: &Call) -> Res<Value> {
    conv::this_document(vm, c)?;
    need(vm, c, 1)?;
    let (root, show, filter) = (c.arg(vm, 0), c.arg(vm, 1), c.arg(vm, 2));
    let root = conv::node(vm, root)?;
    let show = if show.is_undefined() {
        u32::MAX
    } else {
        conv::unsigned_long(vm, show)?
    };
    let filter = if filter.is_nullish() {
        Value::NULL
    } else if filter.is_object() {
        filter
    } else {
        return Err(vm.type_error("The filter is not an object."));
    };
    let (interface, at) = if c.data == 0 {
        (&TREE_WALKER, At::Current(Rc::new(Cell::new(root))))
    } else {
        let place = page(vm).dom.new_iterator(root);
        (&NODE_ITERATOR, At::Iterator(place))
    };
    let proto = crate::idl::install(vm, interface);
    let walk = Walk {
        root,
        show,
        filter,
        asking: false,
        at: at.clone(),
    };
    let o = vm.new_with(proto, Kind::host(walk));
    page(vm).hold(o, move |nodes| {
        nodes.push(root);
        nodes.push(match &at {
            At::Current(n) => n.get(),
            At::Iterator(p) => p.get().1,
        });
    });
    Ok(o.into())
}

// ---- Reading ----

fn walker(vm: &mut Vm, c: &Call) -> Res<(NodeId, Rc<Cell<NodeId>>)> {
    match vm.host_data::<Walk>(c.this) {
        Some(Walk {
            root,
            at: At::Current(n),
            ..
        }) => Ok((*root, n.clone())),
        _ => crate::idl::illegal_this(vm),
    }
}
fn place(vm: &mut Vm, c: &Call) -> Res<Rc<IteratorPlace>> {
    match vm.host_data::<Walk>(c.this) {
        Some(Walk {
            at: At::Iterator(p),
            ..
        }) => Ok(p.clone()),
        _ => crate::idl::illegal_this(vm),
    }
}
fn info(vm: &mut Vm, c: &Call) -> Res<Value> {
    if c.data < 3 {
        walker(vm, c)?;
    } else {
        place(vm, c)?;
    }
    let Some(w) = vm.host_data::<Walk>(c.this) else {
        return crate::idl::illegal_this(vm);
    };
    let (root, show, filter) = (w.root, w.show, w.filter);
    Ok(match c.data {
        0 | 3 => wrap(vm, root),
        1 | 6 => Value::from_u32(show),
        2 | 7 => filter,
        4 => {
            let at = place(vm, c)?.get().1;
            wrap(vm, at)
        }
        _ => Value::bool(place(vm, c)?.get().2),
    })
}
fn current(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (_, at) = walker(vm, c)?;
    Ok(wrap(vm, at.get()))
}
fn set_current(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (_, at) = walker(vm, c)?;
    let v = c.arg(vm, 0);
    at.set(conv::node(vm, v)?);
    Ok(Value::UNDEFINED)
}

// ---- Walking ----

#[derive(Clone, Copy, PartialEq, Eq)]
enum Verdict {
    Accept,
    Reject,
    Skip,
    /// A number that means nothing, which the steps take one way or the other.
    Other,
}
fn node_type(dom: &Dom, n: NodeId) -> u32 {
    match dom.node(n).data {
        Data::Element(_) => 1,
        Data::Attr { .. } => 2,
        Data::Text(_) => 3,
        Data::CData(_) => 4,
        Data::Instruction(_) => 7,
        Data::Comment(_) => 8,
        Data::Document(_) => 9,
        Data::Doctype(_) => 10,
        Data::Fragment(_) => 11,
        Data::Free(_) => 32,
    }
}
fn judge(vm: &mut Vm, c: &Call, n: NodeId) -> Res<Verdict> {
    let Some(w) = vm.host_data::<Walk>(c.this) else {
        return crate::idl::illegal_this(vm);
    };
    let (show, filter, asking) = (w.show, w.filter, w.asking);
    if asking {
        return Err(dom_error(
            vm,
            "InvalidStateError",
            "The filter of this walk is still being asked.",
        ));
    }
    if show >> (node_type(&page(vm).dom, n) - 1) & 1 == 0 {
        return Ok(Verdict::Skip);
    }
    let Some(f) = filter.as_object() else {
        return Ok(Verdict::Accept);
    };
    // A long walk asks many times in one native call.
    let mark = vm.mark();
    set_asking(vm, c, true);
    let answer = ask(vm, f, n);
    set_asking(vm, c, false);
    vm.release(mark);
    Ok(match answer? {
        1 => Verdict::Accept,
        2 => Verdict::Reject,
        3 => Verdict::Skip,
        _ => Verdict::Other,
    })
}
fn set_asking(vm: &mut Vm, c: &Call, on: bool) {
    if let Some(w) = vm.host_data_mut::<Walk>(c.this) {
        w.asking = on;
    }
}
fn ask(vm: &mut Vm, filter: Obj, n: NodeId) -> Res<u16> {
    let node = wrap(vm, n);
    let answer = if vm.is_callable(filter.into()) {
        vm.call(filter.into(), Value::UNDEFINED, &[node])?
    } else {
        // What is wrong with it is an error of the window it is from.
        vm.in_realm(vm.realm_of(filter), |vm| {
            let key = vm.intern("acceptNode");
            let f = vm.get(filter, key)?;
            vm.root(f);
            if !vm.is_callable(f) {
                return Err(vm.type_error("The filter has no method 'acceptNode'."));
            }
            vm.call(f, filter.into(), &[node])
        })?
    };
    vm.root(answer);
    conv::unsigned_short(vm, answer)
}
fn arrive(vm: &mut Vm, at: &Cell<NodeId>, n: NodeId) -> Res<Value> {
    at.set(n);
    Ok(wrap(vm, n))
}

fn parent_node(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (root, at) = walker(vm, c)?;
    let mut n = at.get();
    while n != root {
        let Some(p) = page(vm).dom.parent(n) else {
            break;
        };
        n = p;
        if judge(vm, c, n)? == Verdict::Accept {
            return arrive(vm, &at, n);
        }
    }
    Ok(Value::NULL)
}
/// The first or last child, and the sibling after or before.
fn first_of(dom: &Dom, n: NodeId, last: bool) -> Option<NodeId> {
    if last {
        dom.node(n).last
    } else {
        dom.first(n)
    }
}
fn beside(dom: &Dom, n: NodeId, back: bool) -> Option<NodeId> {
    if back {
        dom.prev(n)
    } else {
        dom.next(n)
    }
}
/// `firstChild` and `lastChild`.
fn child(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (root, at) = walker(vm, c)?;
    let last = c.data == 1;
    let start = at.get();
    let Some(mut n) = first_of(&page(vm).dom, start, last) else {
        return Ok(Value::NULL);
    };
    loop {
        let verdict = judge(vm, c, n)?;
        if verdict == Verdict::Accept {
            return arrive(vm, &at, n);
        }
        let dom = &page(vm).dom;
        if verdict == Verdict::Skip {
            if let Some(inner) = first_of(dom, n, last) {
                n = inner;
                continue;
            }
        }
        loop {
            if let Some(next) = beside(dom, n, last) {
                n = next;
                break;
            }
            match dom.parent(n) {
                Some(p) if p != root && p != start => n = p,
                _ => return Ok(Value::NULL),
            }
        }
    }
}
/// `nextSibling` and `previousSibling`.
fn sibling(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (root, at) = walker(vm, c)?;
    let back = c.data == 1;
    let mut n = at.get();
    if n == root {
        return Ok(Value::NULL);
    }
    loop {
        let mut next = beside(&page(vm).dom, n, back);
        while let Some(s) = next {
            n = s;
            let verdict = judge(vm, c, n)?;
            if verdict == Verdict::Accept {
                return arrive(vm, &at, n);
            }
            let dom = &page(vm).dom;
            next = first_of(dom, n, back)
                .filter(|_| verdict != Verdict::Reject)
                .or_else(|| beside(dom, n, back));
        }
        match page(vm).dom.parent(n) {
            Some(p) if p != root => n = p,
            _ => return Ok(Value::NULL),
        }
        if judge(vm, c, n)? == Verdict::Accept {
            return Ok(Value::NULL);
        }
    }
}
fn previous_node(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (root, at) = walker(vm, c)?;
    let mut n = at.get();
    while n != root {
        let mut before = page(vm).dom.prev(n);
        while let Some(s) = before {
            n = s;
            let mut verdict = judge(vm, c, n)?;
            while verdict != Verdict::Reject {
                let Some(last) = page(vm).dom.node(n).last else {
                    break;
                };
                n = last;
                verdict = judge(vm, c, n)?;
            }
            if verdict == Verdict::Accept {
                return arrive(vm, &at, n);
            }
            before = page(vm).dom.prev(n);
        }
        if n == root {
            break;
        }
        let Some(p) = page(vm).dom.parent(n) else {
            break;
        };
        n = p;
        if judge(vm, c, n)? == Verdict::Accept {
            return arrive(vm, &at, n);
        }
    }
    Ok(Value::NULL)
}
fn next_node(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (root, at) = walker(vm, c)?;
    let mut n = at.get();
    let mut verdict = Verdict::Accept;
    loop {
        let dom = &page(vm).dom;
        let below = dom.first(n).filter(|_| verdict != Verdict::Reject);
        let Some(next) = below.or_else(|| dom.after(n, root)) else {
            return Ok(Value::NULL);
        };
        n = next;
        verdict = judge(vm, c, n)?;
        if verdict == Verdict::Accept {
            return arrive(vm, &at, n);
        }
    }
}
/// `nextNode` and `previousNode` of a `NodeIterator`.
fn iterate(vm: &mut Vm, c: &Call) -> Res<Value> {
    let at = place(vm, c)?;
    let (root, mut n, mut before) = at.get();
    // The filter may take away nodes that the walk stands on.
    let filtered = vm
        .host_data::<Walk>(c.this)
        .is_some_and(|w| w.filter.is_object());
    let live = filtered.then(|| page(vm).dom.new_iterator(root));
    loop {
        if c.data == 0 {
            if before {
                before = false;
            } else {
                match page(vm).dom.following(n, root) {
                    Some(next) => n = next,
                    None => return Ok(Value::NULL),
                }
            }
        } else if before {
            match page(vm).dom.preceding(n, root) {
                Some(prev) => n = prev,
                None => return Ok(Value::NULL),
            }
        } else {
            before = true;
        }
        if let Some(live) = &live {
            live.set((root, n, before));
        }
        let verdict = judge(vm, c, n)?;
        let judged = n;
        if let Some(live) = &live {
            (_, n, before) = live.get();
        }
        if verdict == Verdict::Accept {
            at.set((root, n, before));
            return Ok(wrap(vm, judged));
        }
    }
}
