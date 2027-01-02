//! `Selection`: what is marked on the page.
//!
//! A selection may begin in one shadow tree and end in another, which a
//! `Range` cannot. So it keeps two ends of its own beside the `Range` object a
//! script may get and change; the two agree unless a border is crossed.

use crate::conv;
use crate::css::{cascade, props};
use crate::editing::Unit;
use crate::error::{check, dom_error};
use crate::event::{fire, Target, BUBBLES, QUIET};
use crate::idl::{need, op, ro, Interface, Method, INTERFACE};
use crate::page::{page, wrap, Page, Part};
use crate::range::{check_point, ends_of, new_range, touches};
use kobo_dom::range::{Point, Take};
use kobo_dom::tree::RangeEnds;
use kobo_dom::{Dom, NodeId, Text};
use kobo_js::data::Kind;
use kobo_js::{Call, Marker, Obj, Res, Value, Vm};
use std::any::Any;
use std::rc::Rc;

/// One end of the selection inside shadow trees: for each tree around it the
/// place of the host, innermost first. When a host leaves the page, the end
/// goes to where it stood.
type Around = Vec<Rc<RangeEnds>>;

struct Marked {
    /// The `Range` that `getRangeAt` gives.
    range: Obj,
    ends: Rc<RangeEnds>,
    around: [Around; 2],
    /// The focus is in front of the anchor.
    backward: bool,
}
#[derive(Default)]
pub struct Selected {
    object: Option<Obj>,
    /// The same for scripts within a shadow tree, who see what is marked there.
    within: Vec<(NodeId, Obj)>,
    marked: Option<Marked>,
    /// What the last `selectionchange` told of, or will.
    seen: Option<(Point, Point)>,
    /// Documents and controls that will hear of a change.
    scheduled: Vec<NodeId>,
}
impl Part for Selected {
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
        if let Some(o) = self.object {
            m.object(o);
        }
        self.within.iter().for_each(|w| m.object(w.1));
        if let Some(s) = &self.marked {
            m.object(s.range);
        }
    }
    fn nodes(&self) -> Vec<NodeId> {
        let ends = self.marked.iter().map(|s| s.ends.get());
        ends.flat_map(|(a, b)| [a.0, b.0]).collect()
    }
    fn freed(&mut self, gone: &dyn Fn(NodeId) -> bool) {
        self.within.retain(|w| !gone(w.0));
    }
}

pub static SELECTION: Interface = Interface {
    name: "Selection",
    attrs: &[
        ro("anchorNode", side).with(0),
        ro("anchorOffset", side).with(1),
        ro("focusNode", side).with(2),
        ro("focusOffset", side).with(3),
        ro("isCollapsed", is_collapsed),
        ro("rangeCount", range_count),
        ro("type", kind),
        ro("direction", direction),
    ],
    methods: &[
        op("getRangeAt", 1, range_at),
        op("addRange", 1, add_range),
        op("removeRange", 1, remove_range),
        op("removeAllRanges", 0, remove_all),
        op("empty", 0, remove_all),
        op("getComposedRanges", 0, composed_ranges),
        op("collapse", 1, collapse),
        op("setPosition", 1, collapse),
        op("collapseToStart", 0, collapse_to).with(0),
        op("collapseToEnd", 0, collapse_to).with(1),
        op("extend", 1, extend),
        op("setBaseAndExtent", 4, set_base_and_extent),
        op("selectAllChildren", 1, select_all_children),
        op("modify", 0, modify),
        op("deleteFromDocument", 0, delete),
        op("containsNode", 1, contains),
        op("toString", 0, to_string),
    ],
    ..INTERFACE
};
/// The class of the `Selection` object.
pub const CLASS: u16 = 5;

pub fn install(vm: &mut Vm) {
    crate::idl::install(vm, &SELECTION);
    let g = vm.global;
    let ops: &[Method] = &[
        op("getSelection", 0, |vm, _| Ok(object(vm))),
        op("find", 0, crate::finding::find),
    ];
    crate::idl::members(vm, g, &[], ops);
}
fn object(vm: &mut Vm) -> Value {
    if let Some(o) = page(vm).part::<Selected>().object {
        return o.into();
    }
    let proto = crate::idl::install(vm, &SELECTION);
    let o = vm.new_with(
        proto,
        Kind::Page {
            class: CLASS,
            id: 0,
        },
    );
    page(vm).part::<Selected>().object = Some(o);
    vm.root(o.into())
}
/// `document.getSelection()`, which only the page's own document has.
pub fn of_document(vm: &mut Vm, c: &Call) -> Res<Value> {
    let doc = conv::this_document(vm, c)?;
    Ok(if page(vm).document == Some(doc) {
        object(vm)
    } else {
        Value::NULL
    })
}
/// The same as a shadow tree asks for it.
pub fn of_root(vm: &mut Vm, c: &Call) -> Res<Value> {
    let root = conv::this_node(vm, c)?;
    let p = page(vm);
    if p.dom.shadow(root).is_none() {
        return crate::idl::illegal_this(vm);
    }
    if p.document != Some(p.dom.node(root).doc) {
        return Ok(Value::NULL);
    }
    let known = p.part::<Selected>().within.iter().find(|w| w.0 == root);
    if let Some(w) = known {
        return Ok(w.1.into());
    }
    let proto = crate::idl::install(vm, &SELECTION);
    let (class, id) = (CLASS, root.raw());
    let o = vm.new_with(proto, Kind::Page { class, id });
    page(vm).part::<Selected>().within.push((root, o));
    page(vm).hold(o, move |v| v.push(root));
    Ok(o.into())
}
/// The document can follow a selection into open trees. Keep looking up
/// for an enclosing closed tree even when the innermost tree is open.
/// A shadow root sees places in its own tree, at the host for nested trees.
fn seen_by(vm: &mut Vm, c: &Call, mut at: Point) -> Option<Point> {
    let id = vm.page_thing(c.this).map_or(0, |t| t.1);
    let own = NodeId::from_raw(id);
    let dom = &page(vm).dom;
    let mut node = at.0;
    loop {
        let root = dom.root(node);
        if own == Some(root) {
            return Some(at);
        }
        let Some(shadow) = dom.shadow(root) else {
            return own.is_none().then_some(at);
        };
        node = shadow.host;
        if own.is_some() || !shadow.open {
            at = (dom.parent(node)?, dom.index_of(node));
        }
    }
}
fn this(vm: &mut Vm, c: &Call) -> Res<()> {
    match vm.page_thing(c.this) {
        Some((CLASS, _)) => Ok(()),
        _ => crate::idl::illegal_this(vm),
    }
}

// ---- Keeping up ----

fn marked(vm: &mut Vm) -> Option<&mut Marked> {
    page(vm).part::<Selected>().marked.as_mut()
}
/// Which of two places comes first, when they may be in different trees of one
/// page. What a shadow tree holds counts as inside its host, at the beginning.
pub(crate) fn order(dom: &Dom, a: Point, b: Point) -> std::cmp::Ordering {
    let trees = |p: Point| {
        let mut all = vec![(dom.root(p.0), p, false)];
        while let Some(s) = dom.shadow(all[all.len() - 1].0) {
            all.push((dom.root(s.host), (s.host, 0), true));
        }
        all
    };
    let (ta, tb) = (trees(a), trees(b));
    let both = ta
        .iter()
        .find_map(|x| tb.iter().find(|y| x.0 == y.0).map(|y| (x, y)));
    match both {
        Some((x, y)) => dom.order_points(x.1, y.1).then(x.2.cmp(&y.2)),
        None => a.cmp(&b),
    }
}
fn in_page(p: &Page, n: NodeId) -> bool {
    p.dom.node(n).connected && Some(p.dom.composed_root(n)) == p.document
}
fn around(p: &mut Page, n: NodeId) -> Around {
    let mut out = Vec::new();
    let mut root = p.dom.root(n);
    while let Some(host) = p.dom.shadow(root).map(|s| s.host) {
        if let Some(parent) = p.dom.parent(host) {
            let at = (parent, p.dom.index_of(host));
            out.push(p.dom.new_range(at, at));
        }
        root = p.dom.root(host);
    }
    out
}
/// Marks what is between two places, or nothing. `range` is the object to use
/// for it when a script brought its own.
fn set(vm: &mut Vm, ends: Option<(Point, Point, bool)>, range: Option<Obj>) {
    let Some((start, end, backward)) = ends else {
        page(vm).part::<Selected>().marked = None;
        look(vm);
        return;
    };
    let range = range.unwrap_or_else(|| {
        let dom = &page(vm).dom;
        let one_tree = dom.root(start.0) == dom.root(end.0);
        new_range(vm, if one_tree { start } else { end }, end)
    });
    let p = page(vm);
    let marked = Marked {
        range,
        ends: p.dom.new_range(start, end),
        around: [around(p, start.0), around(p, end.0)],
        backward,
    };
    p.part::<Selected>().marked = Some(marked);
    look(vm);
}
/// A script moved one end of a range. If it is the one that is selected, that
/// end of the selection goes along.
pub fn end_moved(vm: &mut Vm, range: Value, first: bool, to: Point) {
    let Some(s) = marked(vm).filter(|s| range.as_object() == Some(s.range)) else {
        return;
    };
    let ((start, end), backward) = (s.ends.get(), s.backward);
    let p = page(vm);
    let ends = in_page(p, to.0).then(|| {
        let (a, b) = if first { (to, end) } else { (start, to) };
        if order(&p.dom, a, b).is_gt() {
            (to, to, backward)
        } else {
            (a, b, backward)
        }
    });
    let range = range.as_object();
    set(vm, ends, range);
}
/// A script moved both ends of a range.
pub fn range_moved(vm: &mut Vm, range: Value) {
    let Some(s) = marked(vm).filter(|s| range.as_object() == Some(s.range)) else {
        return;
    };
    let backward = s.backward;
    let Some(r) = ends_of(vm, range) else { return };
    let (start, end) = r.get();
    let ends = in_page(page(vm), start.0).then_some((start, end, backward));
    set(vm, ends, range.as_object());
}
/// Looks whether the selection has changed, after anything that may have done
/// so, and has the page told of it.
pub fn look(vm: &mut Vm) {
    let p = page(vm);
    let s = p.part::<Selected>();
    if s.marked.is_none() && s.seen.is_none() {
        return;
    }
    if let Some(m) = &s.marked {
        let (start, end) = m.ends.get();
        let places = [start, end].map(|p| p.0);
        let around = m.around.clone();
        let backward = m.backward;
        if places.iter().any(|&n| !in_page(p, n)) {
            // A host went, and an end inside its shadow tree with it.
            let mut out = [start, end];
            for (i, outer) in around.iter().enumerate() {
                if !in_page(p, out[i].0) {
                    let at = outer.iter().map(|r| r.get().0);
                    match at.into_iter().find(|&x| in_page(p, x.0)) {
                        Some(x) => out[i] = x,
                        None => return set(vm, None, None),
                    }
                }
            }
            return set(vm, Some((out[0], out[1], backward)), None);
        }
    }
    let s = p.part::<Selected>();
    let now = s.marked.as_ref().map(|m| m.ends.get());
    if now != s.seen {
        s.seen = now;
        let doc = p.doc();
        schedule_change(vm, doc);
    }
}
/// Sends `selectionchange` to the document or a text control, once however
/// often the selection changes until then.
pub fn schedule_change(vm: &mut Vm, target: NodeId) {
    let s = page(vm).part::<Selected>();
    if s.scheduled.contains(&target) {
        return;
    }
    s.scheduled.push(target);
    let v = wrap(vm, target);
    crate::task::queue(
        vm,
        |vm, v| {
            let Some(n) = conv::as_node(vm, v) else {
                return Ok(());
            };
            let p = page(vm);
            p.part::<Selected>().scheduled.retain(|&x| x != n);
            let how = if p.dom.is_element(n) { BUBBLES } else { QUIET };
            fire(vm, Target::Node(n), "selectionchange", how)?;
            Ok(())
        },
        v,
    );
}

// ---- Reading ----

/// The two ends of the selection in the order of the page.
pub fn ordered(vm: &mut Vm) -> Option<(Point, Point)> {
    marked(vm).map(|s| s.ends.get())
}
/// Marks nothing any more.
pub fn clear(vm: &mut Vm) {
    set(vm, None, None);
}
/// Where the selection began and where it was drawn to.
pub fn sides(vm: &mut Vm) -> Option<(Point, Point)> {
    let (range, backward) = marked(vm).map(|s| (s.range, s.backward))?;
    let (start, end) = ends_of(vm, range.into())?.get();
    Some(if backward { (end, start) } else { (start, end) })
}
fn side(vm: &mut Vm, c: &Call) -> Res<Value> {
    this(vm, c)?;
    let p = sides(vm).map(|(anchor, focus)| if c.data < 2 { anchor } else { focus });
    let Some(p) = p.and_then(|p| seen_by(vm, c, p)) else {
        return Ok(if c.data & 1 == 0 {
            Value::NULL
        } else {
            Value::ZERO
        });
    };
    Ok(if c.data & 1 == 0 {
        wrap(vm, p.0)
    } else {
        Value::from_u32(p.1)
    })
}
fn is_collapsed(vm: &mut Vm, c: &Call) -> Res<Value> {
    this(vm, c)?;
    Ok(Value::bool(sides(vm).is_none_or(|(a, b)| a == b)))
}
fn range_count(vm: &mut Vm, c: &Call) -> Res<Value> {
    this(vm, c)?;
    Ok(Value::int(marked(vm).is_some().into()))
}
fn kind(vm: &mut Vm, c: &Call) -> Res<Value> {
    this(vm, c)?;
    let name = match marked(vm).map(|s| s.ends.get()) {
        None => "None",
        Some((a, b)) if a == b => "Caret",
        Some(_) => "Range",
    };
    Ok(vm.new_str(name))
}
fn direction(vm: &mut Vm, c: &Call) -> Res<Value> {
    this(vm, c)?;
    let name = match marked(vm).map(|s| (s.ends.get(), s.backward)) {
        // A caret looks neither way.
        Some((ends, _)) if ends.0 == ends.1 => "none",
        None => "none",
        Some((_, true)) => "backward",
        Some((_, false)) => "forward",
    };
    Ok(vm.new_str(name))
}
fn no_range<T>(vm: &mut Vm) -> Res<T> {
    Err(dom_error(vm, "InvalidStateError", "Nothing is selected."))
}
fn range_at(vm: &mut Vm, c: &Call) -> Res<Value> {
    this(vm, c)?;
    need(vm, c, 1)?;
    let i = c.arg(vm, 0);
    let i = conv::unsigned_long(vm, i)?;
    if i != 0 || marked(vm).is_none() {
        return Err(dom_error(
            vm,
            "IndexSizeError",
            "There is no range of this number.",
        ));
    }
    let Some(range) = marked(vm).map(|s| s.range) else {
        return Ok(Value::NULL);
    };
    let (start, end) = ends_of(vm, range.into()).map(|e| e.get()).unzip();
    let seen = |vm: &mut Vm, p: Option<Point>| p.and_then(|p| seen_by(vm, c, p));
    let (a, b) = (seen(vm, start), seen(vm, end));
    match a.zip(b) {
        // It is in a tree that is not theirs to change.
        Some((a, b)) if (Some(a), Some(b)) != (start, end) => Ok(new_range(vm, a, b).into()),
        _ => Ok(range.into()),
    }
}
/// `sequence<ShadowRoot>` in the options of `getComposedRanges`, or the shadow
/// roots given one by one, which is how it was first shipped.
fn shadow_roots(vm: &mut Vm, c: &Call) -> Res<Vec<NodeId>> {
    let first = c.arg(vm, 0);
    let is_root =
        |vm: &mut Vm, v: Value| conv::as_node(vm, v).filter(|&n| page(vm).dom.shadow(n).is_some());
    let given = if is_root(vm, first).is_some() {
        c.args(vm)
    } else {
        match conv::member(vm, first, "shadowRoots")? {
            Some(v) => conv::sequence(vm, v)?,
            None => Vec::new(),
        }
    };
    let mut roots = Vec::new();
    for v in given {
        match is_root(vm, v) {
            Some(n) => roots.push(n),
            None => return Err(vm.type_error("The value is not of type 'ShadowRoot'.")),
        }
    }
    Ok(roots)
}
fn composed_ranges(vm: &mut Vm, c: &Call) -> Res<Value> {
    this(vm, c)?;
    let known = shadow_roots(vm, c)?;
    let Some((start, end)) = marked(vm).map(|s| s.ends.get()) else {
        return Ok(vm.new_array(Vec::new()).into());
    };
    let dom = &page(vm).dom;
    // An end in a tree the script did not name is shown at the host.
    let shown = |mut p: Point, after: u32| loop {
        let root = dom.root(p.0);
        let Some(host) = dom.shadow(root).map(|s| s.host) else {
            return p;
        };
        let inside = |mut n: NodeId| loop {
            if n == root {
                return true;
            }
            match dom.composed_parent(n) {
                Some(up) => n = up,
                None => return false,
            }
        };
        if known.iter().any(|&k| inside(k)) {
            return p;
        }
        match dom.parent(host) {
            Some(parent) => p = (parent, dom.index_of(host) + after),
            None => return p,
        }
    };
    let (start, end) = (shown(start, 0), shown(end, 1));
    let r = crate::range::new_static(vm, start, end);
    Ok(vm.new_array(vec![r.into()]).into())
}
/// Elements whose text nobody sees.
pub fn is_unseen(dom: &Dom, n: NodeId) -> bool {
    dom.element(n).is_some_and(|e| {
        e.name.ns == kobo_dom::ns!(html)
            && matches!(
                &*e.name.local,
                "script" | "style" | "head" | "title" | "template" | "noscript"
            )
    })
}
fn to_string(vm: &mut Vm, c: &Call) -> Res<Value> {
    this(vm, c)?;
    // What is marked in a field is what the person sees as marked.
    let p = page(vm);
    let field = crate::field::focused(p);
    let mut t = field.map_or_else(Text::new, |n| crate::field::marked(p, n));
    if t.is_empty() {
        t = selected_text(vm);
    }
    Ok(conv::value(vm, &t))
}
/// Whether a page keeps the text of a node from being marked and copied, which
/// it does for signs and buttons that stand among the words. Pressing them is
/// another matter.
pub fn is_kept_out(vm: &mut Vm, n: NodeId) -> bool {
    if crate::focus::is_inert(page(vm), n) {
        return true;
    }
    let id = props::id("user-select");
    let mut at = Some(n);
    while let Some(e) = at {
        let dom = &page(vm).dom;
        if dom.element(e).is_some() && cascade::names(vm, (e, 0)).has(id) {
            match &*cascade::named(vm, (e, 0), "user-select") {
                "none" => return true,
                "auto" => {}
                _ => return false,
            }
        }
        at = page(vm).dom.composed_parent(e);
    }
    false
}
/// The marked text as it is read, with the ends of its lines, and without what
/// is not shown and what pages keep out of it.
pub fn selected_text(vm: &mut Vm) -> Text {
    // Without the styles of the page the text is still better than none.
    let _ = crate::layout::wait_for(vm, crate::layout::What::Styles);
    match marked(vm).map(|s| s.ends.get()) {
        Some(ends) => crate::rendered::text_between(vm, ends),
        None => Text::new(),
    }
}
fn contains(vm: &mut Vm, c: &Call) -> Res<Value> {
    this(vm, c)?;
    need(vm, c, 1)?;
    let (n, partly) = (c.arg(vm, 0), c.arg(vm, 1));
    let (n, partly) = (conv::node(vm, n)?, vm.truthy(partly));
    let Some((start, end)) = marked(vm).map(|s| s.ends.get()) else {
        return Ok(Value::FALSE);
    };
    let p = page(vm);
    let dom = &p.dom;
    // Children of a host that no slot takes in are not on the page.
    let shown = |n: NodeId| {
        let host = dom.parent(n).and_then(|p| dom.element(p));
        host.is_none_or(|h| h.shadow.is_none()) || dom.assigned_slot(n).is_some()
    };
    if Some(dom.root(n)) != p.document
        || dom.root(start.0) != dom.root(end.0)
        || !shown(n)
        || !dom.ancestors(n).all(shown)
    {
        return Ok(Value::FALSE);
    }
    if partly {
        return Ok(Value::bool(touches(dom, (start, end), n)));
    }
    let whole = match dom.parent(n) {
        Some(parent) => {
            let at = dom.index_of(n);
            let len = dom.length(n);
            let begins = dom.order_points(start, (parent, at)).is_le()
                || dom.order_points(start, (n, 0)).is_eq();
            let ends = dom.order_points(end, (parent, at + 1)).is_ge()
                || dom.order_points(end, (n, len)).is_eq();
            begins && ends
        }
        None => {
            let len = dom.length(n);
            start == (n, 0) && end == (n, len)
        }
    };
    Ok(Value::bool(whole))
}

// ---- Setting ----

fn add_range(vm: &mut Vm, c: &Call) -> Res<Value> {
    this(vm, c)?;
    need(vm, c, 1)?;
    let v = c.arg(vm, 0);
    let Some(r) = ends_of(vm, v) else {
        return Err(vm.type_error("The argument is not of type 'Range'."));
    };
    let (start, end) = r.get();
    if marked(vm).is_none() && in_page(page(vm), start.0) {
        set(vm, Some((start, end, false)), v.as_object());
        focus_host(vm)?;
    }
    Ok(Value::UNDEFINED)
}
/// A script that puts the selection into something to write in means what is
/// typed next to go there, so the focus follows.
fn focus_host(vm: &mut Vm) -> Res<()> {
    let Some((host, ..)) = crate::editing::place(vm) else {
        return Ok(());
    };
    if !crate::editing::is_active(vm) {
        crate::focus::focus(vm, host, false)?;
    }
    Ok(())
}
fn remove_range(vm: &mut Vm, c: &Call) -> Res<Value> {
    this(vm, c)?;
    need(vm, c, 1)?;
    let v = c.arg(vm, 0);
    if ends_of(vm, v).is_none() {
        return Err(vm.type_error("The argument is not of type 'Range'."));
    }
    if marked(vm).map(|s| s.range) != v.as_object() {
        return Err(dom_error(
            vm,
            "NotFoundError",
            "This range is not the selected one.",
        ));
    }
    set(vm, None, None);
    Ok(Value::UNDEFINED)
}
fn remove_all(vm: &mut Vm, c: &Call) -> Res<Value> {
    this(vm, c)?;
    set(vm, None, None);
    Ok(Value::UNDEFINED)
}
fn collapse(vm: &mut Vm, c: &Call) -> Res<Value> {
    this(vm, c)?;
    need(vm, c, 1)?;
    let (n, offset) = (c.arg(vm, 0), c.arg(vm, 1));
    let n = conv::node_or_null(vm, n)?;
    let offset = conv::unsigned_long(vm, or_zero(offset))?;
    let Some(n) = n else {
        set(vm, None, None);
        return Ok(Value::UNDEFINED);
    };
    check_point(vm, (n, offset))?;
    if in_page(page(vm), n) {
        set(vm, Some(((n, offset), (n, offset), false)), None);
        focus_host(vm)?;
    }
    Ok(Value::UNDEFINED)
}
/// For an offset that may be left out.
fn or_zero(v: Value) -> Value {
    if v.is_undefined() {
        Value::ZERO
    } else {
        v
    }
}
fn collapse_to(vm: &mut Vm, c: &Call) -> Res<Value> {
    this(vm, c)?;
    let Some((start, end)) = marked(vm).map(|s| s.ends.get()) else {
        return no_range(vm);
    };
    let p = if c.data == 0 { start } else { end };
    set(vm, Some((p, p, false)), None);
    Ok(Value::UNDEFINED)
}
/// Marks what is between two places, and has the page told of it.
pub fn mark(vm: &mut Vm, anchor: Point, focus: Point) {
    let ends = if order(&page(vm).dom, focus, anchor).is_lt() {
        (focus, anchor, true)
    } else {
        (anchor, focus, false)
    };
    set(vm, Some(ends), None);
}
fn extend(vm: &mut Vm, c: &Call) -> Res<Value> {
    this(vm, c)?;
    need(vm, c, 1)?;
    let (n, offset) = (c.arg(vm, 0), c.arg(vm, 1));
    let n = conv::node(vm, n)?;
    let offset = conv::unsigned_long(vm, or_zero(offset))?;
    if !in_page(page(vm), n) {
        return Ok(Value::UNDEFINED);
    }
    let Some(s) = marked(vm) else {
        return no_range(vm);
    };
    let (start, end) = s.ends.get();
    let anchor = if s.backward { end } else { start };
    check_point(vm, (n, offset))?;
    mark(vm, anchor, (n, offset));
    focus_host(vm)?;
    Ok(Value::UNDEFINED)
}
fn set_base_and_extent(vm: &mut Vm, c: &Call) -> Res<Value> {
    this(vm, c)?;
    need(vm, c, 4)?;
    let a: Vec<Value> = c.args(vm);
    let anchor = (conv::node(vm, a[0])?, conv::unsigned_long(vm, a[1])?);
    let focus = (conv::node(vm, a[2])?, conv::unsigned_long(vm, a[3])?);
    check_point(vm, anchor)?;
    check_point(vm, focus)?;
    let p = page(vm);
    if in_page(p, anchor.0) && in_page(p, focus.0) {
        mark(vm, anchor, focus);
        focus_host(vm)?;
    }
    Ok(Value::UNDEFINED)
}
fn select_all_children(vm: &mut Vm, c: &Call) -> Res<Value> {
    this(vm, c)?;
    need(vm, c, 1)?;
    let n = c.arg(vm, 0);
    let n = conv::node(vm, n)?;
    check_point(vm, (n, 0))?;
    if in_page(page(vm), n) {
        let count = page(vm).dom.child_count(n);
        set(vm, Some(((n, 0), (n, count), false)), None);
        focus_host(vm)?;
    }
    Ok(Value::UNDEFINED)
}
fn delete(vm: &mut Vm, c: &Call) -> Res<Value> {
    this(vm, c)?;
    let Some((range, (start, end))) = marked(vm).map(|s| (s.range, s.ends.get())) else {
        return Ok(Value::UNDEFINED);
    };
    let dom = &mut page(vm).dom;
    if dom.root(start.0) == dom.root(end.0) {
        let taken = dom.take_contents(start, end, Take::Away);
        let taken = check(vm, taken)?;
        if let (Some(p), Some(r)) = (taken.place, ends_of(vm, range.into())) {
            r.set((p, p));
            set(vm, Some((p, p, false)), Some(range));
        }
        crate::changes::settle(vm)?;
    }
    Ok(Value::UNDEFINED)
}
/// Moves the caret or draws the selection on, by letters, words, paragraphs or
/// to the end of all. Where a line ends only a layout knows, so a paragraph is
/// taken to be one line.
fn modify(vm: &mut Vm, c: &Call) -> Res<Value> {
    this(vm, c)?;
    let mut words = [String::new(), String::new(), String::new()];
    for (i, w) in words.iter_mut().enumerate() {
        let v = c.arg(vm, i);
        if !v.is_undefined() {
            *w = conv::text(vm, v)?.to_ascii_lower().to_str();
        }
    }
    let extend = match &*words[0] {
        "move" => false,
        "extend" => true,
        _ => return Ok(Value::UNDEFINED),
    };
    let back = match &*words[1] {
        "forward" | "right" => false,
        "backward" | "left" => true,
        _ => return Ok(Value::UNDEFINED),
    };
    let Some((anchor, focus)) = sides(vm) else {
        return Ok(Value::UNDEFINED);
    };
    let p = page(vm);
    // Nothing leaves the text a person writes in by the arrow keys.
    let doc = p.doc();
    let host = crate::focus::editing_host(p, focus.0).or_else(|| p.dom.body(doc));
    let Some(host) = host.filter(|&h| p.dom.contains(h, focus.0)) else {
        return Ok(Value::UNDEFINED);
    };
    let unit = match &*words[2] {
        "character" => Unit::Char,
        "word" => Unit::Word,
        "lineboundary" | "paragraphboundary" => Unit::Line,
        "line" | "paragraph" => {
            // To the end and over it, and to the beginning of what is there.
            let there = crate::editing::go_in(vm, host, back, Unit::Line, extend)
                && crate::editing::go_in(vm, host, back, Unit::Char, extend);
            if there && back {
                crate::editing::go_in(vm, host, true, Unit::Line, extend);
            }
            return Ok(Value::UNDEFINED);
        }
        "documentboundary" => {
            let to = crate::editing::end_of(&p.dom, host, back);
            mark(vm, if extend { anchor } else { to }, to);
            return Ok(Value::UNDEFINED);
        }
        _ => return Ok(Value::UNDEFINED),
    };
    crate::editing::go_in(vm, host, back, unit, extend);
    Ok(Value::UNDEFINED)
}

#[cfg(test)]
mod tests {
    use crate::live::{LivePage, Options};
    use crate::net::Offline;

    #[test]
    fn what_a_page_keeps_from_being_marked_is_not_in_the_marked_text() {
        let net = Box::new(Offline::new());
        let mut p = LivePage::new("https://example.org/", Options::default(), net);
        p.read(
            "<p id=p>one <span style='user-select:none'>copy \
             <b style='user-select:text'>two</b> <i>sign</i></span> three</p>",
        );
        p.end();
        let code = "let s = getSelection(); s.selectAllChildren(p); s.toString()";
        assert_eq!(p.eval(code).as_deref(), Ok("one two three"));
        assert_eq!(
            p.eval("CSS.supports('user-select', 'none')").as_deref(),
            Ok("true")
        );
    }
    #[test]
    fn marked_text_ends_its_lines_where_the_page_does() {
        let net = Box::new(Offline::new());
        let mut p = LivePage::new("https://example.org/", Options::default(), net);
        p.read(
            "<h2>A title</h2><p id=a>One  two\n three</p><p>Four<br>five <b>six</b></p>\
             <style>.gone{display:none}</style><div class=gone>not <i id=g>this</i></div>\
             <table><tr><td>k<td>v<tr><td>m<td id=z>n</table><div id=q>last words</div>",
        );
        p.end();
        let code = "(a, i, b, k) => { let s = getSelection();
            s.setBaseAndExtent(a, i, b, k); return JSON.stringify(s.toString()); }";
        for (ends, want) in [
            (
                "document.body, 0, document.body, 3",
                "A title\\n\\nOne two three\\n\\nFour\\nfive six",
            ),
            (
                "a.firstChild, 5, q.firstChild, 4",
                "two three\\n\\nFour\\nfive six\\n\\nk\\tv\\nm\\tn\\nlast",
            ),
            ("a.firstChild, 0, a.firstChild, 3", "One"),
            ("q, 1, q, 1", ""),
            ("q, 1, document.body, document.body.childNodes.length", ""),
            ("g.firstChild, 1, q.firstChild, 4", "k\\tv\\nm\\tn\\nlast"),
            (
                "a, 0, g.firstChild, 2",
                "One two three\\n\\nFour\\nfive six",
            ),
            ("document, 0, a, 1", "A title\\n\\nOne two three"),
        ] {
            let said = p.eval(&format!("({code})({ends})"));
            assert_eq!(said.as_deref(), Ok(&*format!("\"{want}\"")), "{ends}");
        }
    }
    #[test]
    fn the_document_sees_the_live_range_in_an_open_tree_unless_a_closed_tree_encloses_it() {
        let net = Box::new(Offline::new());
        let mut p = LivePage::new("https://example.org/", Options::default(), net);
        p.read("<body><div id=h></div><div id=k></div>");
        p.end();
        p.eval(
            "function mark(host) {
                let root = host.attachShadow({mode: 'open'});
                let t = root.appendChild(document.createTextNode('marked'));
                let s = document.getSelection();
                s.collapse(t, 1);
                s.extend(t, 4);
                return t;
             }
             var t = mark(h), s = getSelection(), r = s.getRangeAt(0)",
        )
        .unwrap();
        let view = p.eval(
            "[s.anchorNode === t, s.anchorOffset, s.focusNode === t, s.focusOffset,
              r === s.getRangeAt(0), r.startContainer === t].join()",
        );
        assert_eq!(view.as_deref(), Ok("true,1,true,4,true,true"));
        assert_eq!(p.eval("r.setEnd(t, 3); s.focusOffset").as_deref(), Ok("3"));
        let outer = p.eval(
            "var outerTree = k.attachShadow({mode: 'closed'});
             var inner = outerTree.appendChild(document.createElement('div'));
             mark(inner);
             [s.anchorNode === document.body, s.anchorOffset, s.focusOffset,
              s.getRangeAt(0).startContainer === document.body,
              outerTree.getSelection().anchorNode === outerTree].join()",
        );
        assert_eq!(outer.as_deref(), Ok("true,1,1,true,true"));
    }
    #[test]
    fn what_is_marked_in_a_closed_tree_is_at_its_host_for_those_outside() {
        let net = Box::new(Offline::new());
        let mut p = LivePage::new("https://example.org/", Options::default(), net);
        p.read("<body><p>one</p><div id=h></div>");
        p.end();
        p.eval(
            "var root = h.attachShadow({mode: 'closed'}); root.innerHTML = '<b>within</b>';
             var t = root.firstChild.firstChild;
             getSelection().setBaseAndExtent(t, 1, t, 3)",
        )
        .unwrap();
        let script = "(s => [s.anchorNode.nodeName, s.anchorOffset, s.focusOffset,
            s.getRangeAt(0).startContainer.nodeName, s.isCollapsed, s].join())";
        let outside = p.eval(&format!("{script}(getSelection())"));
        assert_eq!(outside.as_deref(), Ok("BODY,1,1,BODY,false,it"));
        let inside = p.eval(&format!("{script}(root.getSelection())"));
        assert_eq!(inside.as_deref(), Ok("#text,1,3,#text,false,it"));
        let same = "root.getSelection() === root.getSelection()";
        assert_eq!(p.eval(same).as_deref(), Ok("true"));
    }
}
