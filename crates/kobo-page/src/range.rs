//! `Range` and `StaticRange`.

use crate::conv;
use crate::error::{check, dom_error};
use crate::idl::{need, op, ro, Interface, INTERFACE};
use crate::page::{page, wrap, wrap_or_null};
use kobo_dom::range::{Point, Take};
use kobo_dom::tree::RangeEnds;
use kobo_dom::{Data, Dom, NodeId};
use kobo_js::data::{HostData, Kind};
use kobo_js::{Call, Obj, Res, Value, Vm};
use std::any::Any;
use std::cell::Cell;
use std::cmp::Ordering;
use std::rc::Rc;

struct Span {
    ends: Rc<RangeEnds>,
    /// It follows the tree, as a `StaticRange` does not.
    live: bool,
}
impl HostData for Span {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

pub static ABSTRACT_RANGE: Interface = Interface {
    name: "AbstractRange",
    attrs: &[
        ro("startOffset", end).with(1),
        ro("endOffset", end).with(3),
        ro("collapsed", end).with(4),
    ],
    ..INTERFACE
};
/// A range whose ends are in nodes, unlike [`crate::value_range::OPAQUE_RANGE`].
pub static NODE_RANGE: Interface = Interface {
    name: "NodeRange",
    parent: Some(&ABSTRACT_RANGE),
    attrs: &[
        ro("startContainer", end).with(0),
        ro("endContainer", end).with(2),
    ],
    ..INTERFACE
};
pub static STATIC_RANGE: Interface = Interface {
    name: "StaticRange",
    parent: Some(&NODE_RANGE),
    make: Some((1, make_static)),
    ..INTERFACE
};
pub static RANGE: Interface = Interface {
    name: "Range",
    parent: Some(&NODE_RANGE),
    make: Some((0, make)),
    attrs: &[ro("commonAncestorContainer", common)],
    methods: &[
        op("setStart", 2, set_end).with(0),
        op("setEnd", 2, set_end).with(1),
        op("setStartBefore", 1, set_beside).with(0),
        op("setStartAfter", 1, set_beside).with(1),
        op("setEndBefore", 1, set_beside).with(2),
        op("setEndAfter", 1, set_beside).with(3),
        op("collapse", 0, collapse),
        op("selectNode", 1, select_node),
        op("selectNodeContents", 1, select_contents),
        op("compareBoundaryPoints", 2, compare_ends),
        op("deleteContents", 0, contents).with(0),
        op("extractContents", 0, contents).with(1),
        op("cloneContents", 0, contents).with(2),
        op("insertNode", 1, insert_node),
        op("surroundContents", 1, surround),
        op("cloneRange", 0, clone_range),
        op("detach", 0, |vm, c| this(vm, c).map(|_| Value::UNDEFINED)),
        op("isPointInRange", 2, compare_point).with(0),
        op("comparePoint", 2, compare_point).with(1),
        op("intersectsNode", 1, intersects),
        op("createContextualFragment", 1, contextual_fragment),
        op("toString", 0, to_string),
    ],
    consts: &[
        ("START_TO_START", 0),
        ("START_TO_END", 1),
        ("END_TO_END", 2),
        ("END_TO_START", 3),
    ],
    ..INTERFACE
};

pub fn install(vm: &mut Vm) {
    crate::idl::install(vm, &STATIC_RANGE);
    crate::idl::install(vm, &RANGE);
}

// ---- Making ----

fn object(vm: &mut Vm, proto: Obj, ends: Rc<RangeEnds>, live: bool) -> Obj {
    let held = ends.clone();
    let o = vm.new_with(proto, Kind::host(Span { ends, live }));
    page(vm).hold(o, move |nodes| {
        let (start, end) = held.get();
        nodes.extend([start.0, end.0]);
    });
    vm.root(o.into());
    o
}
/// A live range between two places.
pub fn new_range(vm: &mut Vm, start: Point, end: Point) -> Obj {
    let proto = crate::idl::install(vm, &RANGE);
    let ends = page(vm).dom.new_range(start, end);
    object(vm, proto, ends, true)
}
/// `document.createRange()`
pub fn create_range(vm: &mut Vm, c: &Call) -> Res<Value> {
    let doc = conv::this_document(vm, c)?;
    Ok(new_range(vm, (doc, 0), (doc, 0)).into())
}
fn make(vm: &mut Vm, c: &Call) -> Res<Value> {
    if !c.is_construct() {
        return Err(vm.type_error("Constructor Range requires 'new'"));
    }
    let proto = page(vm).proto_for(c, &RANGE).resolve(vm)?;
    let doc = page(vm).doc();
    let ends = page(vm).dom.new_range((doc, 0), (doc, 0));
    Ok(object(vm, proto, ends, true).into())
}
pub fn new_static(vm: &mut Vm, start: Point, end: Point) -> Obj {
    let proto = crate::idl::install(vm, &STATIC_RANGE);
    object(vm, proto, Rc::new(Cell::new((start, end))), false)
}
fn make_static(vm: &mut Vm, c: &Call) -> Res<Value> {
    if !c.is_construct() {
        return Err(vm.type_error("Constructor StaticRange requires 'new'"));
    }
    need(vm, c, 1)?;
    let init = c.arg(vm, 0);
    let mut parts = [Value::UNDEFINED; 4];
    // Members of a dictionary are read in the order of the alphabet.
    let names = ["endContainer", "endOffset", "startContainer", "startOffset"];
    for (name, part) in names.into_iter().zip(&mut parts) {
        let Some(v) = conv::member(vm, init, name)? else {
            return Err(vm.type_error(&format!("The member '{name}' is required.")));
        };
        vm.root(v);
        *part = if name.ends_with("Offset") {
            Value::from_u32(conv::unsigned_long(vm, v)?)
        } else {
            conv::node(vm, v)?;
            v
        };
    }
    let end = (conv::node(vm, parts[0])?, vm.to_uint32(parts[1])?);
    let start = (conv::node(vm, parts[2])?, vm.to_uint32(parts[3])?);
    let dom = &page(vm).dom;
    let unfit = |n: NodeId| matches!(dom.node(n).data, Data::Doctype(_) | Data::Attr { .. });
    if unfit(start.0) || unfit(end.0) {
        return Err(dom_error(
            vm,
            "InvalidNodeTypeError",
            "A range cannot begin or end in this kind of node.",
        ));
    }
    let proto = page(vm).proto_for(c, &STATIC_RANGE).resolve(vm)?;
    Ok(object(vm, proto, Rc::new(Cell::new((start, end))), false).into())
}

// ---- Reading ----

/// The ends behind a `Range` object.
pub fn ends_of(vm: &Vm, v: Value) -> Option<Rc<RangeEnds>> {
    vm.host_data::<Span>(v)
        .filter(|s| s.live)
        .map(|s| s.ends.clone())
}
/// The ends of a range of either kind.
pub fn any_ends(vm: &Vm, v: Value) -> Option<(Point, Point)> {
    vm.host_data::<Span>(v).map(|s| s.ends.get())
}
pub fn this(vm: &mut Vm, c: &Call) -> Res<Rc<RangeEnds>> {
    match ends_of(vm, c.this) {
        Some(r) => Ok(r),
        None => crate::idl::illegal_this(vm),
    }
}
fn end(vm: &mut Vm, c: &Call) -> Res<Value> {
    let Some(s) = vm.host_data::<Span>(c.this) else {
        // One in a text field has places, but no nodes that they are in.
        return match (c.data, crate::value_range::offsets(vm, c.this)) {
            (1, Some((from, _))) => Ok(Value::from_u32(from)),
            (3, Some((_, to))) => Ok(Value::from_u32(to)),
            (4, Some((from, to))) => Ok(Value::bool(from == to)),
            _ => crate::idl::illegal_this(vm),
        };
    };
    let (start, end) = s.ends.get();
    Ok(match c.data {
        0 => wrap(vm, start.0),
        1 => Value::from_u32(start.1),
        2 => wrap(vm, end.0),
        3 => Value::from_u32(end.1),
        _ => Value::bool(start == end),
    })
}
fn common(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (start, end) = this(vm, c)?.get();
    let n = page(vm).dom.common_ancestor(start.0, end.0);
    Ok(wrap_or_null(vm, n))
}
fn to_string(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (start, end) = this(vm, c)?.get();
    let t = page(vm).dom.text_between(start, end);
    Ok(conv::value(vm, &t))
}

// ---- Setting ----

/// Throws unless a range may begin or end at this place.
pub fn check_point(vm: &mut Vm, p: Point) -> Res<()> {
    let dom = &page(vm).dom;
    if matches!(dom.node(p.0).data, Data::Doctype(_)) {
        return Err(dom_error(
            vm,
            "InvalidNodeTypeError",
            "A range cannot begin or end in a doctype.",
        ));
    }
    if p.1 > dom.length(p.0) {
        return Err(dom_error(
            vm,
            "IndexSizeError",
            "The offset is past the end of the node.",
        ));
    }
    Ok(())
}
/// Moves one end. The other goes along when it would be on the wrong side, or
/// is in another tree.
pub fn move_end(dom: &Dom, r: &RangeEnds, first: bool, p: Point) {
    let (start, end) = r.get();
    let other = if first { end } else { start };
    let wrong = if first {
        Ordering::Greater
    } else {
        Ordering::Less
    };
    let along = dom.root(p.0) != dom.root(other.0) || dom.order_points(p, other) == wrong;
    let other = if along { p } else { other };
    r.set(if first { (p, other) } else { (other, p) });
}
fn node_arg(vm: &mut Vm, c: &Call, i: usize) -> Res<NodeId> {
    let v = c.arg(vm, i);
    conv::node(vm, v)
}
fn point_args(vm: &mut Vm, c: &Call) -> Res<Point> {
    need(vm, c, 2)?;
    let n = node_arg(vm, c, 0)?;
    let offset = c.arg(vm, 1);
    Ok((n, conv::unsigned_long(vm, offset)?))
}
fn set_end(vm: &mut Vm, c: &Call) -> Res<Value> {
    let r = this(vm, c)?;
    let p = point_args(vm, c)?;
    check_point(vm, p)?;
    move_end(&page(vm).dom, &r, c.data == 0, p);
    crate::selection::end_moved(vm, c.this, c.data == 0, p);
    crate::highlights::range_moved(vm);
    Ok(Value::UNDEFINED)
}
/// The parent of a node and the node's place in it.
fn place_of(vm: &mut Vm, n: NodeId) -> Res<Point> {
    let dom = &page(vm).dom;
    match dom.parent(n) {
        Some(p) => Ok((p, dom.index_of(n))),
        None => Err(dom_error(
            vm,
            "InvalidNodeTypeError",
            "The node has no parent.",
        )),
    }
}
fn set_beside(vm: &mut Vm, c: &Call) -> Res<Value> {
    let r = this(vm, c)?;
    need(vm, c, 1)?;
    let n = node_arg(vm, c, 0)?;
    let (parent, at) = place_of(vm, n)?;
    let p = (parent, at + (c.data & 1));
    move_end(&page(vm).dom, &r, c.data < 2, p);
    crate::selection::end_moved(vm, c.this, c.data < 2, p);
    crate::highlights::range_moved(vm);
    Ok(Value::UNDEFINED)
}
fn collapse(vm: &mut Vm, c: &Call) -> Res<Value> {
    let r = this(vm, c)?;
    let to_start = c.arg(vm, 0);
    let (start, end) = r.get();
    let p = if vm.truthy(to_start) { start } else { end };
    r.set((p, p));
    moved(vm, c)
}
fn select_node(vm: &mut Vm, c: &Call) -> Res<Value> {
    let r = this(vm, c)?;
    need(vm, c, 1)?;
    let n = node_arg(vm, c, 0)?;
    let (parent, at) = place_of(vm, n)?;
    r.set(((parent, at), (parent, at + 1)));
    moved(vm, c)
}
fn select_contents(vm: &mut Vm, c: &Call) -> Res<Value> {
    let r = this(vm, c)?;
    need(vm, c, 1)?;
    let n = node_arg(vm, c, 0)?;
    check_point(vm, (n, 0))?;
    let len = page(vm).dom.length(n);
    r.set(((n, 0), (n, len)));
    moved(vm, c)
}
/// The range may be what is selected, or in a highlight.
fn moved(vm: &mut Vm, c: &Call) -> Res<Value> {
    crate::selection::range_moved(vm, c.this);
    crate::highlights::range_moved(vm);
    Ok(Value::UNDEFINED)
}
fn clone_range(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (start, end) = this(vm, c)?.get();
    Ok(new_range(vm, start, end).into())
}

// ---- Comparing ----

fn in_same_tree(vm: &mut Vm, a: NodeId, b: NodeId) -> Res<()> {
    let dom = &page(vm).dom;
    if dom.root(a) == dom.root(b) {
        return Ok(());
    }
    Err(dom_error(
        vm,
        "WrongDocumentError",
        "The two are not in one tree.",
    ))
}
fn compare_ends(vm: &mut Vm, c: &Call) -> Res<Value> {
    let r = this(vm, c)?;
    need(vm, c, 2)?;
    let (how, other) = (c.arg(vm, 0), c.arg(vm, 1));
    let how = conv::unsigned_short(vm, how)?;
    let Some(other) = ends_of(vm, other) else {
        return Err(vm.type_error("The argument is not of type 'Range'."));
    };
    if how > 3 {
        return Err(dom_error(
            vm,
            "NotSupportedError",
            "There is no such way to compare.",
        ));
    }
    let ((start, end), (other_start, other_end)) = (r.get(), other.get());
    in_same_tree(vm, start.0, other_start.0)?;
    let (a, b) = match how {
        0 => (start, other_start),
        1 => (end, other_start),
        2 => (end, other_end),
        _ => (start, other_end),
    };
    Ok(Value::int(page(vm).dom.order_points(a, b) as i32))
}
/// `isPointInRange` and `comparePoint`.
fn compare_point(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (start, end) = this(vm, c)?.get();
    let p = point_args(vm, c)?;
    if c.data == 0 {
        let dom = &page(vm).dom;
        if dom.root(p.0) != dom.root(start.0) {
            return Ok(Value::FALSE);
        }
    } else {
        in_same_tree(vm, p.0, start.0)?;
    }
    check_point(vm, p)?;
    let dom = &page(vm).dom;
    let at = if dom.order_points(p, start).is_lt() {
        -1
    } else {
        i32::from(dom.order_points(p, end).is_gt())
    };
    Ok(if c.data == 0 {
        Value::bool(at == 0)
    } else {
        Value::int(at)
    })
}
/// Whether any of a node is between two places.
pub fn touches(dom: &Dom, (start, end): (Point, Point), n: NodeId) -> bool {
    if dom.root(n) != dom.root(start.0) {
        return false;
    }
    let Some(parent) = dom.parent(n) else {
        return true;
    };
    let at = dom.index_of(n);
    dom.order_points((parent, at), end).is_lt() && dom.order_points((parent, at + 1), start).is_gt()
}
fn intersects(vm: &mut Vm, c: &Call) -> Res<Value> {
    let r = this(vm, c)?.get();
    need(vm, c, 1)?;
    let n = node_arg(vm, c, 0)?;
    Ok(Value::bool(touches(&page(vm).dom, r, n)))
}

// ---- Contents ----

fn take(vm: &mut Vm, r: &RangeEnds, how: Take) -> Res<NodeId> {
    let (start, end) = r.get();
    let taken = page(vm).dom.take_contents(start, end, how);
    let taken = check(vm, taken)?;
    if let Some(p) = taken.place.filter(|_| how != Take::Copy) {
        r.set((p, p));
    }
    let held = page(vm).held.len();
    page(vm).held.push(taken.fragment);
    for (from, to, deep) in taken.copies {
        crate::html::cloned(vm, from, to, deep)?;
    }
    page(vm).held.truncate(held);
    Ok(taken.fragment)
}
fn contents(vm: &mut Vm, c: &Call) -> Res<Value> {
    let r = this(vm, c)?;
    let how = [Take::Away, Take::Out, Take::Copy][c.data as usize];
    let f = take(vm, &r, how)?;
    if how != Take::Copy {
        moved(vm, c)?;
    }
    let v = if how == Take::Away {
        Value::UNDEFINED
    } else {
        wrap(vm, f)
    };
    crate::changes::settle(vm)?;
    Ok(v)
}
fn insert_node(vm: &mut Vm, c: &Call) -> Res<Value> {
    let r = this(vm, c)?;
    need(vm, c, 1)?;
    let n = node_arg(vm, c, 0)?;
    let done = page(vm).dom.insert_at_range(&r, n);
    let done = check(vm, done);
    moved(vm, c)?;
    crate::changes::settle(vm)?;
    done.map(|_| Value::UNDEFINED)
}
fn surround(vm: &mut Vm, c: &Call) -> Res<Value> {
    let r = this(vm, c)?;
    need(vm, c, 1)?;
    let n = node_arg(vm, c, 0)?;
    let (start, end) = r.get();
    let dom = &page(vm).dom;
    if dom.cuts_node(start.0, end.0) {
        return Err(dom_error(
            vm,
            "InvalidStateError",
            "The range has only part of a node in it.",
        ));
    }
    if matches!(
        dom.node(n).data,
        Data::Document(_) | Data::Doctype(_) | Data::Fragment(_)
    ) {
        return Err(dom_error(
            vm,
            "InvalidNodeTypeError",
            "This kind of node cannot go around others.",
        ));
    }
    let f = take(vm, &r, Take::Out)?;
    let done = (|| {
        let dom = &mut page(vm).dom;
        if dom.first(n).is_some() {
            dom.replace_all(n, None);
        }
        dom.insert_at_range(&r, n)?;
        dom.check_insert(f, n, None)?;
        dom.append(f, n);
        let parent = dom.parent(n).expect("just put there");
        let at = dom.index_of(n);
        r.set(((parent, at), (parent, at + 1)));
        Ok(())
    })();
    let done = check(vm, done);
    moved(vm, c)?;
    crate::changes::settle(vm)?;
    done.map(|_| Value::UNDEFINED)
}
fn contextual_fragment(vm: &mut Vm, c: &Call) -> Res<Value> {
    let r = this(vm, c)?;
    need(vm, c, 1)?;
    let v = c.arg(vm, 0);
    let html = crate::trusted::Markup::read(vm, v)?;
    let n = r.get().0 .0;
    let f = crate::parsing::contextual_fragment(vm, n, html)?;
    Ok(wrap(vm, f))
}
