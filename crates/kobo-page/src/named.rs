//! Elements found under names of other objects: `form.email`, `select[0]` and
//! `document.login`.
//!
//! Looking there costs something at every use of a member, so only the few
//! kinds of node that answer to names are made with a class of their own.

use crate::lists::{atom_of, atom_text, set_class, Query};
use crate::page::{page, wrap, Page, Part, DOCUMENT_CLASS, FORM_CLASS, NODE, SELECT_CLASS};
use kobo_dom::{local_name, ns, Data, Dom, NodeId, Text};
use kobo_js::atom::Atom;
use kobo_js::shape::attr;
use kobo_js::{HostClass, Marker, Obj, Prop, Res, Value, Vm};
use std::any::Any;
use std::rc::Rc;

/// The class the wrapper of a node is made with.
pub fn class_of(dom: &Dom, n: NodeId) -> u16 {
    match &dom.node(n).data {
        Data::Document(_) => DOCUMENT_CLASS,
        Data::Element(_) if dom.is_html(n, &local_name!("form")) => FORM_CLASS,
        Data::Element(_) if dom.is_html(n, &local_name!("select")) => SELECT_CLASS,
        _ => NODE,
    }
}
fn node(id: u32) -> NodeId {
    NodeId::from_raw(id).expect("wrappers have nodes")
}

pub fn install(vm: &mut Vm) {
    set_class(
        vm,
        FORM_CLASS,
        HostClass {
            behind: false,
            item: None,
            get: form_get,
            set: Some(|vm, o, id, key, _| refuse_set(vm, o, id, key, form_get)),
            delete: Some(|vm, o, id, key| refuse(vm, o, id, key, form_get)),
            keys: Some(|vm, _, id| {
                let p = page(vm);
                let count = crate::forms::form_length(p, node(id));
                let names = crate::forms::form_names(p, node(id));
                let mut keys: Vec<Atom> = (0..count as u32).map(Atom::from_index).collect();
                keys.extend(names.iter().map(|t| atom_of(vm, t)));
                keys
            }),
        },
    );
    set_class(
        vm,
        SELECT_CLASS,
        HostClass {
            behind: true,
            item: None,
            get: select_get,
            set: Some(|vm, _, id, key, v| {
                let Some(i) = vm.array_index(key) else {
                    return Ok(None);
                };
                crate::choice::set_item(vm, node(id), i, v)?;
                Ok(Some(true))
            }),
            delete: Some(|vm, o, id, key| refuse(vm, o, id, key, select_get)),
            keys: Some(|vm, _, id| {
                let count = crate::choice::count(page(vm), node(id));
                (0..count as u32).map(Atom::from_index).collect()
            }),
        },
    );
    set_class(
        vm,
        DOCUMENT_CLASS,
        HostClass {
            behind: false,
            item: None,
            get: document_get,
            set: Some(|vm, o, id, key, _| refuse_set(vm, o, id, key, document_get)),
            delete: Some(|vm, o, id, key| refuse(vm, o, id, key, document_get)),
            keys: Some(|vm, _, id| {
                let names = document_names(page(vm), node(id));
                names.iter().map(|t| atom_of(vm, t)).collect()
            }),
        },
    );
}
type Get = fn(&mut Vm, Obj, u32, Atom) -> Res<Option<Prop>>;
/// What is found by its name can be neither written nor taken away.
fn refuse(vm: &mut Vm, o: Obj, id: u32, key: Atom, get: Get) -> Res<Option<bool>> {
    if vm.array_index(key).is_some() {
        return Ok(Some(false));
    }
    Ok(get(vm, o, id, key)?.map(|_| false))
}
/// A name does not stand in the way of writing what the interface has: with a
/// control called `method`, `form.method = 'post'` still sets the attribute.
fn refuse_set(vm: &mut Vm, o: Obj, id: u32, key: Atom, get: Get) -> Res<Option<bool>> {
    if let Some(p) = vm.proto_of(o)? {
        if vm.has(p, key)? {
            return Ok(None);
        }
    }
    refuse(vm, o, id, key, get)
}
fn form_get(vm: &mut Vm, o: Obj, id: u32, key: Atom) -> Res<Option<Prop>> {
    if let Some(i) = vm.array_index(key) {
        let n = crate::forms::form_item(page(vm), node(id), i);
        return Ok(n.map(|n| Prop::data(wrap(vm, n), attr::E | attr::C)));
    }
    // What a script put there itself stays, whatever comes to be called so.
    if key.is_symbol() || vm.has_plain(o, key) {
        return Ok(None);
    }
    let name = atom_text(vm, key);
    let found = crate::forms::form_named(vm, node(id), &name);
    Ok(found.map(|v| Prop::data(v, attr::C)))
}
fn select_get(vm: &mut Vm, _: Obj, id: u32, key: Atom) -> Res<Option<Prop>> {
    let Some(i) = vm.array_index(key) else {
        return Ok(None);
    };
    let v = crate::choice::option_at(vm, node(id), i);
    Ok(v.map(|v| Prop::data(v, attr::E | attr::C)))
}

// ---- `document.name` ----

/// The name or names a document knows an element by.
fn is_known(dom: &Dom, n: NodeId, name: &Text) -> bool {
    let Some(e) = dom.element(n).filter(|e| e.name.ns == ns!(html)) else {
        return false;
    };
    let by_name = || dom.attr(n, &local_name!("name")) == Some(name);
    let by_id = || dom.attr(n, &local_name!("id")) == Some(name);
    match &*e.name.local {
        "form" | "iframe" | "embed" => by_name(),
        "object" => by_name() || by_id(),
        "img" => {
            by_name()
                || (by_id()
                    && dom
                        .attr(n, &local_name!("name"))
                        .is_some_and(|t| !t.is_empty()))
        }
        _ => false,
    }
}
fn document_named(p: &Page, doc: NodeId, name: &Text) -> Vec<NodeId> {
    let mut all = p.dom.known_as(doc, name);
    all.retain(|&n| is_known(&p.dom, n, name));
    all
}
fn document_names(p: &Page, doc: NodeId) -> Vec<Text> {
    let dom = &p.dom;
    let mut out: Vec<Text> = Vec::new();
    for n in dom.descendants(doc) {
        if !dom.element(n).is_some_and(|e| {
            matches!(
                &*e.name.local,
                "form" | "iframe" | "embed" | "object" | "img"
            )
        }) {
            continue;
        }
        for a in [local_name!("id"), local_name!("name")] {
            if let Some(t) = dom.attr(n, &a) {
                if !t.is_empty() && is_known(dom, n, t) && !out.contains(t) {
                    out.push(t.clone());
                }
            }
        }
    }
    out
}
fn document_get(vm: &mut Vm, o: Obj, id: u32, key: Atom) -> Res<Option<Prop>> {
    if key.is_symbol() || vm.has_plain(o, key) {
        return Ok(None);
    }
    let doc = node(id);
    let p = page(vm);
    // Most of what is asked of a document is no element's name.
    if p.unnamed.0 != p.dom.namings {
        p.unnamed = (p.dom.namings, Default::default());
    }
    if p.unnamed.1.contains_key(&key) || p.dom.first(doc).is_none() {
        return Ok(None);
    }
    let name = atom_text(vm, key);
    if !page(vm).dom.is_known(&name) {
        page(vm).unnamed.1.insert(key, ());
        return Ok(None);
    }
    let v = match document_named(page(vm), doc, &name)[..] {
        [] => return Ok(None),
        [one] => {
            let window = crate::frame::window_named(vm, one, &name);
            window.unwrap_or_else(|| wrap(vm, one))
        }
        _ => all_named(vm, doc, name),
    };
    Ok(Some(Prop::data(v, attr::E | attr::C)))
}

/// The collections that scripts still have of the elements with one name. Asking
/// again gives the same one, as long as somebody has it.
#[derive(Default)]
struct Shared(Vec<(NodeId, Text, Obj)>);
impl Part for Shared {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, _: &mut Marker) {}
    fn freed(&mut self, gone: &dyn Fn(NodeId) -> bool) {
        self.0.retain(|x| !gone(x.0));
    }
    fn swept(&mut self, m: &Marker) {
        self.0.retain(|x| m.has_object(x.2));
    }
}
fn all_named(vm: &mut Vm, doc: NodeId, name: Text) -> Value {
    let known = &page(vm).part::<Shared>().0;
    if let Some(x) = known.iter().find(|x| x.0 == doc && x.1 == name) {
        return x.2.into();
    }
    let asked = name.clone();
    let pick = move |p: &Page, n| document_named(p, n, &asked);
    let v = crate::lists::collection(vm, Query::Other(doc, Rc::new(pick)));
    if let Some(o) = v.as_object() {
        page(vm).part::<Shared>().0.push((doc, name, o));
    }
    v
}

/// Whether a class is one of those that stand for nodes.
pub fn is_node(class: u16) -> bool {
    matches!(class, NODE | FORM_CLASS | SELECT_CLASS | DOCUMENT_CLASS)
}
