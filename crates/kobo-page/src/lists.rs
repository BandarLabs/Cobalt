//! `NodeList` and `HTMLCollection`.
//!
//! A live list is a question asked of the tree. Its answer is kept until the
//! tree changes, so that a loop over a long list does not ask again each time.

use crate::conv;
use crate::idl::{need, op, ro, Interface, INTERFACE};
use crate::page::{page, wrap, wrap_or_null, Page, LIST};
use kobo_dom::select::has_word;
use kobo_dom::{local_name, ns, Dom, LocalName, Namespace, NodeId, Text};
use kobo_js::atom::{sym, Atom};
use kobo_js::data::Kind;
use kobo_js::shape::attr;
use kobo_js::{Call, HostClass, Marker, Obj, Prop, Res, Value, Vm};
use std::collections::HashSet;
use std::rc::Rc;

/// What a list holds.
pub enum Query {
    /// These nodes and no others.
    Fixed(Rc<Vec<NodeId>>),
    Children(NodeId),
    ChildElements(NodeId),
    /// Everything below a node that this picks.
    Below(NodeId, Rc<dyn Fn(&Dom, NodeId) -> bool>),
    /// The same for what goes by an element's name, or by its class, alone.
    ByName(NodeId, Rc<dyn Fn(&Dom, NodeId) -> bool>),
    ByClass(NodeId, Rc<dyn Fn(&Dom, NodeId) -> bool>),
    /// Anything else that can be worked out from the page.
    Other(NodeId, Rc<dyn Fn(&Page, NodeId) -> Vec<NodeId>>),
    /// A collection with ways of its own.
    Special(NodeId, &'static Special),
}
/// What sets a collection such as `form.elements` or `select.options` apart.
pub struct Special {
    pub items: fn(&Page, NodeId) -> Vec<NodeId>,
    /// What stands under a name, when that is not simply the first item.
    pub named: Option<fn(&mut Vm, NodeId, &Text) -> Option<Value>>,
    /// `list[index] = value`
    pub set: Option<fn(&mut Vm, NodeId, u32, Value) -> Res<()>>,
}
struct List {
    query: Query,
    /// What [`Query::state`] was when `items` was right.
    version: u64,
    items: Rc<Vec<NodeId>>,
    object: Obj,
}
impl Query {
    /// A number that is another once the answer may be.
    fn state(&self, dom: &Dom) -> u64 {
        match self {
            Query::Fixed(_) => 0,
            Query::Children(n) | Query::ChildElements(n) => dom.node(*n).children_since.into(),
            Query::ByName(..) => dom.element_moves,
            // Both only grow, so their sum is never the same again either.
            Query::ByClass(..) => dom.element_moves + dom.class_changes,
            Query::Below(..) | Query::Other(..) | Query::Special(..) => dom.version,
        }
    }
}
#[derive(Default)]
pub struct Lists {
    all: Vec<Option<List>>,
    free: Vec<u32>,
}

impl Lists {
    pub(crate) fn cached_nodes(&self, dom: &Dom, id: u32) -> Option<&[NodeId]> {
        let list = self.all.get(id as usize)?.as_ref()?;
        let nodes = match &list.query {
            Query::Fixed(nodes) => nodes,
            q if q.state(dom) == list.version => &list.items,
            _ => return None,
        };
        Some(nodes)
    }
    pub fn weigh(&self) -> usize {
        let nodes = |l: &List| match &l.query {
            Query::Fixed(v) => v.len(),
            _ => l.items.len(),
        };
        self.all.iter().flatten().map(|l| 150 + nodes(l) * 4).sum()
    }
    /// The nodes that lists in use refer to.
    pub fn nodes(&self, m: &Marker) -> Vec<NodeId> {
        let mut out = Vec::new();
        for l in self.all.iter().flatten().filter(|l| m.has_object(l.object)) {
            match &l.query {
                Query::Fixed(v) => out.extend(v.iter()),
                Query::Children(n)
                | Query::ChildElements(n)
                | Query::Below(n, _)
                | Query::ByName(n, _)
                | Query::ByClass(n, _)
                | Query::Other(n, _)
                | Query::Special(n, _) => out.push(*n),
            }
        }
        out
    }
    pub fn swept(&mut self, m: &Marker) {
        for (i, l) in self.all.iter_mut().enumerate() {
            if l.as_ref().is_some_and(|l| !m.has_object(l.object)) {
                *l = None;
                self.free.push(i as u32);
            }
        }
    }
}

pub static NODE_LIST: Interface = Interface {
    name: "NodeList",
    attrs: &[ro("length", length)],
    methods: &[op("item", 1, item)],
    setup: Some(iterable),
    ..INTERFACE
};
pub static RADIO_NODE_LIST: Interface = Interface {
    name: "RadioNodeList",
    parent: Some(&NODE_LIST),
    ..INTERFACE
};
pub static HTML_COLLECTION: Interface = Interface {
    name: "HTMLCollection",
    attrs: &[ro("length", length)],
    methods: &[op("item", 1, item), op("namedItem", 1, named_item)],
    later: Some(|vm, i, proto| {
        iterable_values(vm, i, proto);
    }),
    ..INTERFACE
};

pub fn install(vm: &mut Vm) {
    for i in [&NODE_LIST, &RADIO_NODE_LIST, &HTML_COLLECTION] {
        crate::idl::install(vm, i);
    }
    set_class(
        vm,
        LIST,
        HostClass {
            behind: true,
            item: Some(list_item),
            get: list_get,
            set: Some(list_set),
            delete: Some(list_delete),
            keys: Some(list_keys),
        },
    );
}
pub fn set_class(vm: &mut Vm, class: u16, what: HostClass) {
    let at = class as usize;
    if vm.host_classes.len() <= at {
        vm.host_classes.resize_with(at + 1, || None);
    }
    vm.host_classes[at] = Some(what);
}
fn array_method(vm: &mut Vm, name: &str) -> Value {
    let key = vm.intern(name);
    vm.get(vm.intr.array_proto, key).unwrap_or(Value::UNDEFINED)
}
/// Gives a prototype the methods of a list of values: those of arrays.
pub fn iterable(vm: &mut Vm, _: &'static Interface, proto: Obj, _: Obj) {
    for name in ["entries", "keys", "values", "forEach"] {
        let f = array_method(vm, name);
        vm.def_value(proto, name, f, attr::ALL);
    }
    let values = array_method(vm, "values");
    vm.put_new(proto, sym::ITERATOR, values, attr::HIDDEN);
}
/// The same without the methods, for lists that only `for ... of` walks over.
pub fn iterable_values(vm: &mut Vm, _: &'static Interface, proto: Obj) {
    let values = vm.intr.array_values.into();
    vm.put_new(proto, sym::ITERATOR, values, attr::HIDDEN);
}

pub fn new_list(vm: &mut Vm, interface: &'static Interface, query: Query) -> Value {
    let proto = crate::idl::install(vm, interface);
    let lists = &mut page(vm).lists;
    let id = lists.free.pop().unwrap_or_else(|| {
        lists.all.push(None);
        lists.all.len() as u32 - 1
    });
    let o = vm.new_with(proto, Kind::Page { class: LIST, id });
    page(vm).lists.all[id as usize] = Some(List {
        query,
        version: u64::MAX,
        items: Rc::default(),
        object: o,
    });
    vm.root(o.into())
}
/// A `NodeList` that never changes, as `querySelectorAll` gives.
pub fn fixed(vm: &mut Vm, nodes: Vec<NodeId>) -> Value {
    page(vm).charge(150 + nodes.len() * 4);
    new_list(vm, &NODE_LIST, Query::Fixed(Rc::new(nodes)))
}
pub fn collection(vm: &mut Vm, query: Query) -> Value {
    new_list(vm, &HTML_COLLECTION, query)
}

pub fn items(p: &mut Page, id: u32) -> Rc<Vec<NodeId>> {
    let Some(l) = &p.lists.all[id as usize] else {
        return Rc::default();
    };
    let version = l.query.state(&p.dom);
    if l.version == version {
        return l.items.clone();
    }
    let found = match &l.query {
        Query::Fixed(v) => return v.clone(),
        Query::Children(n) => p.dom.children(*n).collect(),
        Query::ChildElements(n) => p.dom.child_elements(*n).collect(),
        Query::Below(n, pick) | Query::ByName(n, pick) | Query::ByClass(n, pick) => {
            p.dom.descendants(*n).filter(|&x| pick(&p.dom, x)).collect()
        }
        Query::Other(n, f) => f(p, *n),
        Query::Special(n, s) => (s.items)(p, *n),
    };
    let found = Rc::new(found);
    if let Some(l) = &mut p.lists.all[id as usize] {
        l.version = version;
        l.items = found.clone();
        p.grown += found.len() * 4;
    }
    found
}

/// The owner and the ways of a collection that has some.
pub fn special_of(vm: &mut Vm, v: Value) -> Option<(NodeId, &'static Special)> {
    let (kind, id) = vm.page_thing(v)?;
    if kind != LIST {
        return None;
    }
    special(page(vm), id)
}
fn special(p: &Page, id: u32) -> Option<(NodeId, &'static Special)> {
    match p.lists.all.get(id as usize)?.as_ref()?.query {
        Query::Special(n, s) => Some((n, s)),
        _ => None,
    }
}

fn this_list(vm: &mut Vm, c: &Call) -> Res<Rc<Vec<NodeId>>> {
    match vm.page_thing(c.this) {
        Some((LIST, id)) => Ok(items(page(vm), id)),
        _ => crate::idl::illegal_this(vm),
    }
}
pub(crate) fn length(vm: &mut Vm, c: &Call) -> Res<Value> {
    let Some((LIST, id)) = vm.page_thing(c.this) else {
        return crate::idl::illegal_this(vm);
    };
    let p = page(vm);
    let len = match p.lists.cached_nodes(&p.dom, id) {
        Some(nodes) => nodes.len(),
        None => items(p, id).len(),
    };
    Ok(Value::from_usize(len))
}
fn item(vm: &mut Vm, c: &Call) -> Res<Value> {
    let list = this_list(vm, c)?;
    need(vm, c, 1)?;
    let i = c.arg(vm, 0);
    let i = vm.to_uint32(i)?;
    Ok(wrap_or_null(vm, list.get(i as usize).copied()))
}
fn named_item(vm: &mut Vm, c: &Call) -> Res<Value> {
    let list = this_list(vm, c)?;
    need(vm, c, 1)?;
    let name = c.arg(vm, 0);
    let name = conv::text(vm, name)?;
    let n = by_name(&page(vm).dom, &list, &name);
    Ok(wrap_or_null(vm, n))
}
/// The element a collection knows under a name: by its `id`, or by `name`.
pub fn by_name(dom: &Dom, list: &[NodeId], name: &Text) -> Option<NodeId> {
    if name.is_empty() {
        return None;
    }
    list.iter()
        .copied()
        .find(|&n| names(dom, n).any(|x| x == name))
}
fn names(dom: &Dom, n: NodeId) -> impl Iterator<Item = &Text> {
    let by_name = dom
        .element(n)
        .is_some_and(|e| e.name.ns == ns!(html))
        .then(|| dom.attr(n, &local_name!("name")))
        .flatten();
    dom.attr(n, &local_name!("id")).into_iter().chain(by_name)
}
fn is_collection(vm: &mut Vm, o: Obj) -> bool {
    // Named properties are only for `HTMLCollection` and what builds on it.
    let base = page(vm).proto(&HTML_COLLECTION);
    let mut at = vm.proto_of(o).ok().flatten();
    while let Some(p) = at {
        if Some(p) == base {
            return true;
        }
        at = vm.proto_of(p).ok().flatten();
    }
    false
}
/// What is in a place, without handing the whole answer around: loops ask this
/// most of all.
fn list_item(vm: &mut Vm, id: u32, i: u32) -> Option<Value> {
    let p = page(vm);
    let l = p.lists.all[id as usize].as_ref()?;
    let n = match &l.query {
        Query::Fixed(v) => v.get(i as usize).copied(),
        q if q.state(&p.dom) == l.version => l.items.get(i as usize).copied(),
        _ => items(p, id).get(i as usize).copied(),
    };
    let n = n?;
    // Most loops read the same wrapped nodes repeatedly. Reuse this page
    // borrow for the lookup, and root the result exactly as wrap does.
    if let Some(o) = p.wrapper(n) {
        return Some(vm.root(o.into()));
    }
    Some(wrap(vm, n))
}
fn list_get(vm: &mut Vm, o: Obj, id: u32, key: Atom) -> Res<Option<Prop>> {
    if let Some(i) = vm.array_index(key) {
        let v = list_item(vm, id, i);
        return Ok(v.map(|v| Prop::data(v, attr::E | attr::C)));
    }
    let own = match special(page(vm), id) {
        Some((n, Special { named: Some(f), .. })) => Some((n, f)),
        _ => None,
    };
    if key.is_symbol() || own.is_none() && !is_collection(vm, o) || vm.hidden_by_plain(o, key)? {
        return Ok(None);
    }
    let name = atom_text(vm, key);
    if let Some((n, f)) = own {
        return Ok(f(vm, n, &name).map(|v| Prop::data(v, attr::C)));
    }
    let list = items(page(vm), id);
    let n = by_name(&page(vm).dom, &list, &name);
    Ok(n.map(|n| Prop::data(wrap(vm, n), attr::C)))
}
/// A property's name as text.
pub fn atom_text(vm: &mut Vm, key: Atom) -> Text {
    if let Some(i) = key.index() {
        return Text::from(&*i.to_string());
    }
    match vm.heap.atoms.string(key).view() {
        kobo_js::atom::View::Latin1(b) => Text::from_latin1(b),
        kobo_js::atom::View::Wide(u) => Text::from_units(u.to_vec()),
    }
}
fn list_set(vm: &mut Vm, o: Obj, id: u32, key: Atom, v: Value) -> Res<Option<bool>> {
    if vm.array_index(key).is_some() {
        if let Some((n, Special { set: Some(f), .. })) = special(page(vm), id) {
            f(vm, n, key.index().unwrap_or(u32::MAX), v)?;
            return Ok(Some(true));
        }
        return Ok(Some(false));
    }
    Ok(list_get(vm, o, id, key)?.map(|_| false))
}
fn list_delete(vm: &mut Vm, o: Obj, id: u32, key: Atom) -> Res<Option<bool>> {
    Ok(list_get(vm, o, id, key)?.map(|_| false))
}
fn list_keys(vm: &mut Vm, o: Obj, id: u32) -> Vec<Atom> {
    let list = items(page(vm), id);
    let mut keys: Vec<Atom> = (0..list.len() as u32).map(Atom::from_index).collect();
    if is_collection(vm, o) {
        let mut seen = std::collections::HashSet::new();
        for &n in list.iter() {
            let found: Vec<Text> = names(&page(vm).dom, n)
                .filter(|t| !t.is_empty())
                .cloned()
                .collect();
            for t in found {
                let key = atom_of(vm, &t);
                if seen.insert(key) && !vm.hidden_by_plain(o, key).unwrap_or(true) {
                    keys.push(key);
                }
            }
        }
    }
    keys
}
pub fn atom_of(vm: &mut Vm, t: &Text) -> Atom {
    let v = conv::value(vm, t);
    vm.to_key(v).unwrap_or(Atom::NONE)
}

/// `getElementsByTagName`: the name as written, and in lower case for HTML
/// elements of HTML documents. Which it is stays as it was when a script asked,
/// also once the nodes are elsewhere.
pub fn by_tag(vm: &mut Vm, root: NodeId, name: &str) -> Value {
    if name == "*" {
        return collection(vm, Query::ByName(root, Rc::new(|d, n| d.is_element(n))));
    }
    let (exact, lower) = (name.to_string(), name.to_ascii_lowercase());
    let html_doc = page(vm).dom.is_html_doc(root);
    collection(
        vm,
        Query::ByName(
            root,
            Rc::new(move |d, n| {
                let Some(e) = d.element(n) else { return false };
                let want = if e.name.ns == ns!(html) && html_doc {
                    &lower
                } else {
                    &exact
                };
                match &e.name.prefix {
                    None => *e.name.local == **want,
                    Some(p) => want
                        .strip_prefix(&**p)
                        .and_then(|rest| rest.strip_prefix(':'))
                        .is_some_and(|rest| *rest == *e.name.local),
                }
            }),
        ),
    )
}
pub fn by_tag_ns(vm: &mut Vm, root: NodeId, namespace: &str, local: &str) -> Value {
    let any_ns = namespace == "*";
    let any_local = local == "*";
    let (namespace, local) = (Namespace::from(namespace), LocalName::from(local));
    collection(
        vm,
        Query::ByName(
            root,
            Rc::new(move |d, n| {
                d.element(n).is_some_and(|e| {
                    (any_ns || e.name.ns == namespace) && (any_local || e.name.local == local)
                })
            }),
        ),
    )
}
pub fn by_class(vm: &mut Vm, root: NodeId, names: &Text) -> Value {
    let names: Vec<Text> = names.words();
    let low: Vec<Text> = names.iter().map(Text::to_ascii_lower).collect();
    collection(
        vm,
        Query::ByClass(
            root,
            Rc::new(move |d, n| {
                if names.is_empty() {
                    return false;
                }
                let Some(own) = d.attr(n, &local_name!("class")) else {
                    return false;
                };
                let quirks = d
                    .document(d.node(n).doc)
                    .is_some_and(|d| d.quirks == kobo_dom::Quirks::Quirks);
                // Every element of the tree is asked, so nothing is made for
                // the usual few names.
                if names.len() <= 8 {
                    return names.iter().all(|w| has_word(own, w, quirks));
                }
                let mut own = own.words();
                let wanted = match quirks {
                    true => {
                        own.iter_mut().for_each(|w| *w = w.to_ascii_lower());
                        &low
                    }
                    false => &names,
                };
                let own: HashSet<Text> = own.into_iter().collect();
                wanted.iter().all(|w| own.contains(w))
            }),
        ),
    )
}

#[test]
fn hot_length_reads_follow_live_changes_and_replaced_getters() {
    use crate::{live::LivePage, net::Offline};
    let mut p = LivePage::new(
        "https://example.test/",
        Default::default(),
        Box::new(Offline::new()),
    );
    p.read("<!doctype html><body><p></p><p></p>");
    p.end();
    let result = p.eval(
        r#"
        function count(xs) {
            let n = 0;
            for (let i = 0; i < xs.length; i++) if (xs[i]) n++;
            return n;
        }
        let live = document.body.children, fixed = document.querySelectorAll('p');
        for (let i = 0; i < 50; i++) {
            if (count(live) !== 2 || count(fixed) !== 2) throw 1;
        }
        document.body.append(document.createElement('p'));
        if (count(live) !== 3 || count(fixed) !== 2) throw 2;
        document.body.firstChild.remove();
        if (count(live) !== 2 || count(fixed) !== 2) throw 3;
        const native = Object.getOwnPropertyDescriptor(NodeList.prototype, 'length');
        let calls = 0;
        Object.defineProperty(NodeList.prototype, 'length', {
            configurable: true, get() { calls++; return 1; }
        });
        if (count(fixed) !== 1 || calls !== 2) throw 4;
        Object.defineProperty(NodeList.prototype, 'length', {
            configurable: true, get() { return 0; }
        });
        if (count(fixed) !== 0 || calls !== 2) throw 5;
        Object.defineProperty(fixed, 'length', {configurable: true, get() {return 2;}});
        for (let i = 0; i < 50; i++) if (count(fixed) !== 2) throw 6;
        const problem = {};
        Object.defineProperty(fixed, 'length', {get() {throw problem;}});
        try {
            count(fixed);
            throw 7;
        } catch (e) {
            if (e !== problem) throw e;
        }
        delete fixed.length;
        Object.defineProperty(NodeList.prototype, 'length', native);
        count(fixed) === 2 && count(live) === 2
    "#,
    );
    assert_eq!(result.as_deref(), Ok("true"));
}
