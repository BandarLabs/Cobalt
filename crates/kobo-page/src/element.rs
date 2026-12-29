//! `Element`, its attributes, and what elements share with documents.

use crate::conv::{self, this_element, this_node};
use crate::error::{check, dom_error};
use crate::idl::{illegal_this, need, op, ro, rw, same, Interface, Method, INTERFACE};
use crate::lists::{atom_of, atom_text, by_class, by_tag, by_tag_ns, collection, Query};
use crate::node::{around, assigned_slot, element_link, one_node, pre_insert, remove, NODE};
use crate::page::{page, wrap, wrap_or_null};
use crate::tokens;
use crate::trusted::{comply_attribute, Markup};
use kobo_dom::tree::{plain_name, written};
use kobo_dom::{
    local_name, ns, Attribute, Data, Dom, LocalName, Namespace, NodeId, QualName, Text,
};
use kobo_js::atom::Atom;
use kobo_js::data::Kind;
use kobo_js::shape::attr;
use kobo_js::{Call, HostClass, Obj, Prop, Res, Value, Vm};

/// The class of `NamedNodeMap` objects; the number is the element's.
pub const ATTR_MAP: u16 = 2;
/// The class of `DOMTokenList` objects.
pub const TOKENS: u16 = 3;

pub static ELEMENT: Interface = Interface {
    name: "Element",
    parent: Some(&NODE),
    attrs: &[
        ro("namespaceURI", names).with(0),
        ro("prefix", names).with(1),
        ro("localName", names).with(2),
        ro("tagName", names).with(3),
        rw("id", reflect, set_reflect).with(0),
        rw("className", reflect, set_reflect).with(1),
        rw("slot", reflect, set_reflect).with(2).unscopable(),
        rw("classList", class_list, set_class_list),
        rw("part", part_list, set_part),
        ro("attributes", attributes),
        ro("children", children),
        ro("firstElementChild", child_element).with(0),
        ro("lastElementChild", child_element).with(1),
        ro("childElementCount", child_count),
        ro("previousElementSibling", element_link).with(0),
        ro("nextElementSibling", element_link).with(1),
        ro("assignedSlot", assigned_slot),
    ],
    methods: &[
        op("hasAttributes", 0, has_attributes),
        op("getAttributeNames", 0, attribute_names),
        op("getAttribute", 1, get_attribute),
        op("getAttributeNS", 2, get_attribute_ns),
        op("setAttribute", 2, set_attribute),
        op("setAttributeNS", 3, set_attribute_ns),
        op("removeAttribute", 1, remove_attribute),
        op("removeAttributeNS", 2, remove_attribute_ns),
        op("toggleAttribute", 1, toggle_attribute),
        op("hasAttribute", 1, has_attribute),
        op("hasAttributeNS", 2, has_attribute_ns),
        op("getAttributeNode", 1, get_attribute_node),
        op("getAttributeNodeNS", 2, get_attribute_node_ns),
        op("setAttributeNode", 1, set_attribute_node),
        op("setAttributeNodeNS", 1, set_attribute_node),
        op("removeAttributeNode", 1, remove_attribute_node),
        op("getElementsByTagName", 1, get_by_tag),
        op("getElementsByTagNameNS", 2, get_by_tag_ns),
        op("getElementsByClassName", 1, get_by_class),
        op("insertAdjacentElement", 2, insert_adjacent).with(0),
        op("insertAdjacentText", 2, insert_adjacent).with(1),
        op("insertAdjacentHTML", 2, insert_adjacent).with(2),
        op("prepend", 0, add_inside).with(0).unscopable(),
        op("append", 0, add_inside).with(1).unscopable(),
        op("replaceChildren", 0, add_inside).with(2).unscopable(),
        op("moveBefore", 2, move_before),
        op("before", 0, around).with(0).unscopable(),
        op("after", 0, around).with(1).unscopable(),
        op("replaceWith", 0, around).with(2).unscopable(),
        op("remove", 0, remove).unscopable(),
    ],
    ..INTERFACE
};
pub static ATTR: Interface = Interface {
    name: "Attr",
    parent: Some(&NODE),
    attrs: &[
        ro("namespaceURI", attr_get).with(0),
        ro("prefix", attr_get).with(1),
        ro("localName", attr_get).with(2),
        ro("name", attr_get).with(3),
        rw("value", attr_get, attr_set).with(4),
        ro("ownerElement", attr_get).with(5),
        ro("specified", attr_get).with(6),
    ],
    ..INTERFACE
};
pub static NAMED_NODE_MAP: Interface = Interface {
    name: "NamedNodeMap",
    attrs: &[ro("length", map_length)],
    methods: &[
        op("item", 1, map_item),
        op("getNamedItem", 1, get_attribute_node),
        op("getNamedItemNS", 2, get_attribute_node_ns),
        op("setNamedItem", 1, set_attribute_node),
        op("setNamedItemNS", 1, set_attribute_node),
        op("removeNamedItem", 1, map_remove),
        op("removeNamedItemNS", 2, map_remove_ns),
    ],
    later: Some(|vm, i, proto| {
        crate::lists::iterable_values(vm, i, proto);
    }),
    ..INTERFACE
};
pub static TOKEN_LIST: Interface = Interface {
    name: "DOMTokenList",
    attrs: &[
        ro("length", token_length),
        rw("value", token_value, set_token_value),
    ],
    methods: &[
        op("item", 1, token_item),
        op("contains", 1, token_contains),
        op("add", 0, token_change).with(0),
        op("remove", 0, token_change).with(1),
        op("toggle", 1, token_toggle),
        op("replace", 2, token_replace),
        op("supports", 1, token_supports),
        op("toString", 0, token_value),
    ],
    setup: Some(crate::lists::iterable),
    ..INTERFACE
};
/// What elements, documents and fragments have in common, for their tables.
pub static PARENT_METHODS: &[Method] = &[
    op("prepend", 0, add_inside).with(0).unscopable(),
    op("append", 0, add_inside).with(1).unscopable(),
    op("replaceChildren", 0, add_inside).with(2).unscopable(),
    op("moveBefore", 2, move_before),
];

pub fn install(vm: &mut Vm) {
    for i in [&ELEMENT, &ATTR, &NAMED_NODE_MAP, &TOKEN_LIST] {
        crate::idl::install(vm, i);
    }
    crate::lists::set_class(
        vm,
        ATTR_MAP,
        HostClass {
            behind: true,
            item: None,
            get: map_get,
            set: None,
            delete: Some(|vm, o, id, key| Ok(map_get(vm, o, id, key)?.map(|_| false))),
            keys: Some(map_keys),
        },
    );
    crate::lists::set_class(
        vm,
        TOKENS,
        HostClass {
            behind: true,
            item: None,
            get: token_get,
            set: Some(|vm, _, _, key, _| Ok(vm.array_index(key).map(|_| false))),
            delete: Some(|vm, o, id, key| Ok(token_get(vm, o, id, key)?.map(|_| false))),
            keys: Some(|vm, _, id| {
                let n = token_count(vm, id) as u32;
                (0..n).map(Atom::from_index).collect()
            }),
        },
    );
}

// ---- Names ----

/// The name as `tagName` gives it: in capitals for HTML.
pub fn shown_name(dom: &Dom, n: NodeId) -> String {
    let Some(e) = dom.element(n) else {
        return String::new();
    };
    let name = written(&e.name);
    if e.name.ns == ns!(html) && dom.is_html_doc(n) {
        name.to_ascii_uppercase()
    } else {
        name
    }
}
fn names(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_element(vm, c)?;
    let dom = &page(vm).dom;
    let e = dom.element(n).expect("checked");
    let s = match c.data {
        0 if e.name.ns.is_empty() => return Ok(Value::NULL),
        0 => e.name.ns.to_string(),
        1 => match &e.name.prefix {
            Some(p) => p.to_string(),
            None => return Ok(Value::NULL),
        },
        2 => e.name.local.to_string(),
        _ => shown_name(dom, n),
    };
    Ok(vm.new_str(&s))
}
const REFLECTED: [LocalName; 3] = [local_name!("id"), local_name!("class"), local_name!("slot")];
fn reflect(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_element(vm, c)?;
    let t = page(vm).dom.attr(n, &REFLECTED[c.data as usize]).cloned();
    Ok(conv::value(vm, &t.unwrap_or_default()))
}
fn set_reflect(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_element(vm, c)?;
    let v = c.arg(vm, 0);
    let t = conv::text(vm, v)?;
    let name = REFLECTED[c.data as usize].clone();
    page(vm).dom.set_attr(n, name, t);
    crate::changes::settle(vm)?;
    Ok(Value::UNDEFINED)
}

// ---- Attributes ----

/// Whether text can be the name of an attribute.
pub fn good_attr_name(s: &str) -> bool {
    !s.is_empty()
        && !s.contains(|c: char| {
            matches!(
                c,
                '\t' | '\n' | '\x0C' | '\r' | ' ' | '\0' | '/' | '=' | '>'
            )
        })
}
pub fn good_element_name(s: &str) -> bool {
    let Some(first) = s.chars().next() else {
        return false;
    };
    if first.is_ascii_alphabetic() {
        return !s.contains(['\t', '\n', '\x0C', '\r', ' ', '\0', '/', '>']);
    }
    (first == ':' || first == '_' || first >= '\u{80}')
        && s.chars().skip(1).all(|c| {
            c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | ':' | '_') || c >= '\u{80}'
        })
}
fn good_prefix(s: &str) -> bool {
    !s.is_empty() && !s.contains(['\t', '\n', '\x0C', '\r', ' ', '\0', '/', '>'])
}
/// The standard's "validate and extract" for a name with a namespace.
pub fn split_name(
    vm: &mut Vm,
    namespace: Option<Text>,
    name: &str,
    element: bool,
) -> Res<QualName> {
    let ns = namespace.map(|t| t.to_str()).unwrap_or_default();
    let (prefix, local) = match name.split_once(':') {
        Some((p, l)) => (Some(p), l),
        None => (None, name),
    };
    let good = prefix.is_none_or(good_prefix)
        && if element {
            good_element_name(local)
        } else {
            good_attr_name(local)
        };
    if !good {
        return Err(dom_error(
            vm,
            "InvalidCharacterError",
            "This is not a valid name.",
        ));
    }
    let xmlns = "http://www.w3.org/2000/xmlns/";
    let bad = (prefix.is_some() && ns.is_empty())
        || (prefix == Some("xml") && ns != "http://www.w3.org/XML/1998/namespace")
        || ((name == "xmlns" || prefix == Some("xmlns")) != (ns == xmlns));
    if bad {
        return Err(dom_error(
            vm,
            "NamespaceError",
            "The name does not go with the namespace.",
        ));
    }
    Ok(kobo_dom::tree::prefixed(prefix, Namespace::from(ns), local))
}
/// The name an attribute is looked up by: in lower case on HTML elements.
fn lookup_name(dom: &Dom, n: NodeId, name: &Text) -> Text {
    let html = dom.element(n).is_some_and(|e| e.name.ns == ns!(html)) && dom.is_html_doc(n);
    if html {
        name.to_ascii_lower()
    } else {
        name.clone()
    }
}
/// Where the attribute with this name, as it is written, is.
fn find(dom: &Dom, n: NodeId, name: &Text) -> Option<usize> {
    let e = dom.element(n)?;
    e.attrs.place_written(&lookup_name(dom, n, name).to_str())
}
fn find_ns(dom: &Dom, n: NodeId, ns: Option<&Text>, local: &Text) -> Option<usize> {
    let ns = Namespace::from(ns.map(Text::to_str).unwrap_or_default());
    let local = LocalName::from(local.to_str());
    dom.element(n)?.attrs.place(&ns, &local)
}
/// The element a method of `Element` or of its `attributes` is for.
fn holder(vm: &mut Vm, c: &Call) -> Res<NodeId> {
    match vm.page_thing(c.this) {
        Some((ATTR_MAP, id)) => Ok(NodeId::from_raw(id).expect("made from a node")),
        _ => this_element(vm, c),
    }
}
fn name_arg(vm: &mut Vm, c: &Call) -> Res<(NodeId, Text)> {
    let n = holder(vm, c)?;
    need(vm, c, 1)?;
    let v = c.arg(vm, 0);
    Ok((n, conv::text(vm, v)?))
}
fn ns_args(vm: &mut Vm, c: &Call) -> Res<(NodeId, Option<Text>, Text)> {
    let n = holder(vm, c)?;
    need(vm, c, 2)?;
    let (ns, local) = (c.arg(vm, 0), c.arg(vm, 1));
    let ns = conv::text_or_null(vm, ns)?;
    Ok((n, ns, conv::text(vm, local)?))
}
fn has_attributes(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_element(vm, c)?;
    Ok(Value::bool(
        page(vm).dom.element(n).is_some_and(|e| !e.attrs.is_empty()),
    ))
}
fn attribute_names(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_element(vm, c)?;
    let names: Vec<String> = page(vm)
        .dom
        .element(n)
        .map(|e| e.attrs.iter().map(|a| written(&a.name)).collect())
        .unwrap_or_default();
    let names = names.iter().map(|s| vm.new_str(s)).collect();
    Ok(vm.new_array(names).into())
}
fn value_at(vm: &mut Vm, n: NodeId, i: Option<usize>) -> Value {
    let t = i.and_then(|i| page(vm).dom.element(n).map(|e| e.attrs[i].value.clone()));
    conv::value_or_null(vm, t.as_ref())
}
fn get_attribute(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (n, name) = name_arg(vm, c)?;
    let i = find(&page(vm).dom, n, &name);
    Ok(value_at(vm, n, i))
}
fn get_attribute_ns(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (n, ns, local) = ns_args(vm, c)?;
    let i = find_ns(&page(vm).dom, n, ns.as_ref(), &local);
    Ok(value_at(vm, n, i))
}
fn has_attribute(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (n, name) = name_arg(vm, c)?;
    Ok(Value::bool(find(&page(vm).dom, n, &name).is_some()))
}
fn has_attribute_ns(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (n, ns, local) = ns_args(vm, c)?;
    Ok(Value::bool(
        find_ns(&page(vm).dom, n, ns.as_ref(), &local).is_some(),
    ))
}
fn set_attribute(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_element(vm, c)?;
    need(vm, c, 2)?;
    let (name, value) = (c.arg(vm, 0), c.arg(vm, 1));
    let name = conv::text(vm, name)?;
    let value = if crate::csp::is_ruled(vm, n) {
        let own = lookup_name(&page(vm).dom, n, &name).to_str();
        comply_attribute(vm, n, (&ns!(), &own), value)?
    } else {
        conv::text(vm, value)?
    };
    if !good_attr_name(&name.to_str()) {
        return Err(dom_error(
            vm,
            "InvalidCharacterError",
            "This is not a valid attribute name.",
        ));
    }
    let dom = &mut page(vm).dom;
    match find(dom, n, &name) {
        Some(i) => dom.change_attr_at(n, i, value),
        None => {
            let name = plain_name(LocalName::from(lookup_name(dom, n, &name).to_str()));
            dom.append_attr(
                n,
                Attribute {
                    name,
                    value,
                    node: None,
                },
            );
        }
    }
    crate::changes::settle(vm)?;
    Ok(Value::UNDEFINED)
}
fn set_attribute_ns(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (n, ns, name) = ns_args(vm, c)?;
    need(vm, c, 3)?;
    let name = split_name(vm, ns, &name.to_str(), false)?;
    let v = c.arg(vm, 2);
    let value = comply_attribute(vm, n, (&name.ns, &name.local), v)?;
    page(vm).dom.set_attr_named(n, name, value);
    crate::changes::settle(vm)?;
    Ok(Value::UNDEFINED)
}
fn remove_attribute(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (n, name) = name_arg(vm, c)?;
    if let Some(i) = find(&page(vm).dom, n, &name) {
        page(vm).dom.remove_attr_at(n, i);
        crate::changes::settle(vm)?;
    }
    Ok(Value::UNDEFINED)
}
fn remove_attribute_ns(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (n, ns, local) = ns_args(vm, c)?;
    if let Some(i) = find_ns(&page(vm).dom, n, ns.as_ref(), &local) {
        page(vm).dom.remove_attr_at(n, i);
        crate::changes::settle(vm)?;
    }
    Ok(Value::UNDEFINED)
}
fn toggle_attribute(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (n, name) = name_arg(vm, c)?;
    if !good_attr_name(&name.to_str()) {
        return Err(dom_error(
            vm,
            "InvalidCharacterError",
            "This is not a valid attribute name.",
        ));
    }
    let force = c.arg(vm, 1);
    let force = (!force.is_undefined()).then(|| vm.truthy(force));
    let dom = &mut page(vm).dom;
    let at = find(dom, n, &name);
    let on = match (at, force) {
        (Some(i), None | Some(false)) => {
            dom.remove_attr_at(n, i);
            false
        }
        (None, None | Some(true)) => {
            let name = LocalName::from(lookup_name(dom, n, &name).to_str());
            dom.set_attr(n, name, Text::new());
            true
        }
        (at, _) => at.is_some(),
    };
    crate::changes::settle(vm)?;
    Ok(Value::bool(on))
}
fn node_at(vm: &mut Vm, n: NodeId, i: Option<usize>) -> Value {
    let node = i.map(|i| page(vm).dom.attr_node(n, i));
    wrap_or_null(vm, node)
}
fn get_attribute_node(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (n, name) = name_arg(vm, c)?;
    let i = find(&page(vm).dom, n, &name);
    Ok(node_at(vm, n, i))
}
fn get_attribute_node_ns(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (n, ns, local) = ns_args(vm, c)?;
    let i = find_ns(&page(vm).dom, n, ns.as_ref(), &local);
    Ok(node_at(vm, n, i))
}
fn attr_arg(vm: &mut Vm, c: &Call) -> Res<(Value, NodeId)> {
    need(vm, c, 1)?;
    let v = c.arg(vm, 0);
    match conv::as_node(vm, v) {
        Some(a) if matches!(page(vm).dom.node(a).data, Data::Attr { .. }) => Ok((v, a)),
        _ => Err(vm.type_error("The argument is not of type 'Attr'.")),
    }
}
fn set_attribute_node(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = holder(vm, c)?;
    let (v, a) = attr_arg(vm, c)?;
    let Data::Attr { name, value, .. } = &page(vm).dom.node(a).data else {
        return illegal_this(vm);
    };
    let (name, value) = (name.clone(), value.clone());
    let value = conv::value(vm, &value);
    let value = comply_attribute(vm, n, (&name.ns, &name.local), value)?;
    let dom = &mut page(vm).dom;
    let Data::Attr { owner, .. } = &dom.node(a).data else {
        return illegal_this(vm);
    };
    match owner {
        Some(o) if *o == n => return Ok(v),
        Some(_) => {
            return Err(dom_error(
                vm,
                "InUseAttributeError",
                "The attribute is on another element.",
            ))
        }
        None => {}
    }
    let new = Attribute {
        name: (*name).clone(),
        value,
        node: Some(a),
    };
    let doc = dom.node(n).doc;
    dom.adopt(a, doc);
    let e = dom.element(n).expect("checked");
    let old = match e.attrs.place(&new.name.ns, &new.name.local) {
        Some(i) => {
            let old = dom.attr_node(n, i);
            dom.replace_attr_at(n, i, new);
            Some(old)
        }
        None => {
            dom.append_attr(n, new);
            None
        }
    };
    let old = wrap_or_null(vm, old);
    crate::changes::settle(vm)?;
    Ok(old)
}
fn remove_attribute_node(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_element(vm, c)?;
    let (v, a) = attr_arg(vm, c)?;
    let dom = &mut page(vm).dom;
    let Some((_, i)) = dom.attr_node_place(a).filter(|(o, _)| *o == n) else {
        return Err(dom_error(
            vm,
            "NotFoundError",
            "The attribute is not on this element.",
        ));
    };
    dom.remove_attr_at(n, i);
    crate::changes::settle(vm)?;
    Ok(v)
}
/// Gives an `Attr` node a value, and with it the attribute it stands for.
pub fn set_attr_node_value(vm: &mut Vm, a: NodeId, mut text: Text) -> Res<()> {
    if let Data::Attr {
        owner: Some(n),
        name,
        ..
    } = &page(vm).dom.node(a).data
    {
        let (n, name) = (*n, name.clone());
        let v = conv::value(vm, &text);
        text = comply_attribute(vm, n, (&name.ns, &name.local), v)?;
    }
    let dom = &mut page(vm).dom;
    let owner = match &dom.node(a).data {
        Data::Attr { owner, .. } => *owner,
        _ => return Ok(()),
    };
    if let Some(o) = owner {
        if let Some((_, i)) = dom.attr_node_place(a) {
            dom.change_attr_at(o, i, text);
        }
    } else if let Data::Attr { value, .. } = &mut dom.node_mut(a).data {
        *value = text;
    }
    crate::changes::settle(vm)
}
fn attr_get(vm: &mut Vm, c: &Call) -> Res<Value> {
    let a = this_node(vm, c)?;
    let dom = &page(vm).dom;
    let Data::Attr { owner, name, .. } = &dom.node(a).data else {
        return illegal_this(vm);
    };
    let s = match c.data {
        0 if name.ns.is_empty() => return Ok(Value::NULL),
        0 => name.ns.to_string(),
        1 => match &name.prefix {
            Some(p) => p.to_string(),
            None => return Ok(Value::NULL),
        },
        2 => name.local.to_string(),
        3 => written(name),
        4 => {
            let t = dom.attr_node_value(a).cloned().unwrap_or_default();
            return Ok(conv::value(vm, &t));
        }
        5 => {
            let owner = *owner;
            return Ok(wrap_or_null(vm, owner));
        }
        _ => return Ok(Value::TRUE),
    };
    Ok(vm.new_str(&s))
}
fn attr_set(vm: &mut Vm, c: &Call) -> Res<Value> {
    let a = this_node(vm, c)?;
    let v = c.arg(vm, 0);
    let t = conv::text(vm, v)?;
    set_attr_node_value(vm, a, t)?;
    Ok(Value::UNDEFINED)
}

// ---- `attributes` ----

fn attributes(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_element(vm, c)?;
    let (Some(o), slot) = (c.this.as_object(), page(vm).slots.attributes) else {
        return illegal_this(vm);
    };
    same(vm, o, slot, |vm| {
        let proto = crate::idl::install(vm, &NAMED_NODE_MAP);
        let kind = Kind::Page {
            class: ATTR_MAP,
            id: n.raw(),
        };
        let map = vm.new_with(proto, kind);
        vm.root(map.into());
        keep(vm, map, c.this);
        Ok(map.into())
    })
}
/// Keeps `v` alive as long as `o` is.
pub fn keep(vm: &mut Vm, o: Obj, v: Value) {
    let slot = page(vm).slots.slot_d;
    vm.put_new(o, slot, v, attr::HIDDEN);
}
fn map_length(vm: &mut Vm, c: &Call) -> Res<Value> {
    let Some((ATTR_MAP, _)) = vm.page_thing(c.this) else {
        return illegal_this(vm);
    };
    let n = holder(vm, c)?;
    Ok(Value::from_usize(
        page(vm).dom.element(n).map_or(0, |e| e.attrs.len()),
    ))
}
fn map_item(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = holder(vm, c)?;
    need(vm, c, 1)?;
    let i = c.arg(vm, 0);
    let i = vm.to_uint32(i)? as usize;
    let count = page(vm).dom.element(n).map_or(0, |e| e.attrs.len());
    Ok(node_at(vm, n, (i < count).then_some(i)))
}
fn take(vm: &mut Vm, n: NodeId, i: Option<usize>) -> Res<Value> {
    let Some(i) = i else {
        return Err(dom_error(
            vm,
            "NotFoundError",
            "There is no attribute of this name.",
        ));
    };
    let v = node_at(vm, n, Some(i));
    page(vm).dom.remove_attr_at(n, i);
    crate::changes::settle(vm)?;
    Ok(v)
}
fn map_remove(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (n, name) = name_arg(vm, c)?;
    let i = find(&page(vm).dom, n, &name);
    take(vm, n, i)
}
fn map_remove_ns(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (n, ns, local) = ns_args(vm, c)?;
    let i = find_ns(&page(vm).dom, n, ns.as_ref(), &local);
    take(vm, n, i)
}
fn map_get(vm: &mut Vm, o: Obj, id: u32, key: Atom) -> Res<Option<Prop>> {
    let n = NodeId::from_raw(id).expect("made from a node");
    let count = page(vm).dom.element(n).map_or(0, |e| e.attrs.len());
    if let Some(i) = vm.array_index(key) {
        let at = ((i as usize) < count).then_some(i as usize);
        return Ok(at.map(|i| Prop::data(node_at(vm, n, Some(i)), attr::E | attr::C)));
    }
    if key.is_symbol() || vm.hidden_by_plain(o, key)? {
        return Ok(None);
    }
    let name = atom_text(vm, key);
    let dom = &page(vm).dom;
    let html = dom.element(n).is_some_and(|e| e.name.ns == ns!(html)) && dom.is_html_doc(n);
    if html && name != name.to_ascii_lower() {
        return Ok(None);
    }
    let at = find(dom, n, &name);
    Ok(at.map(|i| Prop::data(node_at(vm, n, Some(i)), attr::C)))
}
fn map_keys(vm: &mut Vm, o: Obj, id: u32) -> Vec<Atom> {
    let n = NodeId::from_raw(id).expect("made from a node");
    let dom = &page(vm).dom;
    let html = dom.element(n).is_some_and(|e| e.name.ns == ns!(html)) && dom.is_html_doc(n);
    let names: Vec<String> = dom
        .element(n)
        .map(|e| e.attrs.iter().map(|a| written(&a.name)).collect())
        .unwrap_or_default();
    let mut keys: Vec<Atom> = (0..names.len() as u32).map(Atom::from_index).collect();
    let mut seen = std::collections::HashSet::new();
    for name in names {
        if html && name.contains(|c: char| c.is_ascii_uppercase()) {
            continue;
        }
        let key = atom_of(vm, &Text::from(&*name));
        if seen.insert(key) && !vm.hidden_by_plain(o, key).unwrap_or(true) {
            keys.push(key);
        }
    }
    keys
}

// ---- Token lists ----

/// Token lists are told apart by which attribute they show: the object's number
/// is the element's, and the attribute's name is kept beside it.
pub fn token_list(vm: &mut Vm, c: &Call, name: &str, slot: Atom) -> Res<Value> {
    let n = this_element(vm, c)?;
    let Some(o) = c.this.as_object() else {
        return illegal_this(vm);
    };
    same(vm, o, slot, |vm| {
        let proto = crate::idl::install(vm, &TOKEN_LIST);
        let p = page(vm);
        let entry = (n, LocalName::from(name));
        let id = match p.free_token_lists.pop() {
            Some(i) => {
                p.token_lists[i as usize] = entry;
                i
            }
            None => {
                p.token_lists.push(entry);
                p.token_lists.len() as u32 - 1
            }
        };
        let list = vm.new_with(proto, Kind::Page { class: TOKENS, id });
        vm.root(list.into());
        keep(vm, list, c.this);
        Ok(list.into())
    })
}
fn class_list(vm: &mut Vm, c: &Call) -> Res<Value> {
    let slot = page(vm).slots.class_list;
    token_list(vm, c, "class", slot)
}
fn set_class_list(vm: &mut Vm, c: &Call) -> Res<Value> {
    crate::idl::forward(vm, c, "classList", "value")
}
fn part_list(vm: &mut Vm, c: &Call) -> Res<Value> {
    let slot = page(vm).slots.part_list;
    token_list(vm, c, "part", slot)
}
fn set_part(vm: &mut Vm, c: &Call) -> Res<Value> {
    crate::idl::forward(vm, c, "part", "value")
}
fn this_tokens(vm: &mut Vm, c: &Call) -> Res<u32> {
    match vm.page_thing(c.this) {
        Some((TOKENS, id)) => Ok(id),
        _ => illegal_this(vm),
    }
}
fn token_get(vm: &mut Vm, _: Obj, id: u32, key: Atom) -> Res<Option<Prop>> {
    let Some(i) = vm.array_index(key) else {
        return Ok(None);
    };
    let word = token_at(vm, id, i as usize);
    Ok(word.map(|w| Prop::data(conv::value(vm, &w), attr::E | attr::C)))
}
fn token_length(vm: &mut Vm, c: &Call) -> Res<Value> {
    let id = this_tokens(vm, c)?;
    Ok(Value::from_usize(token_count(vm, id)))
}
fn token_count(vm: &mut Vm, id: u32) -> usize {
    let words = tokens::words(vm, id);
    let count = words.all().len();
    tokens::keep(vm, id, words);
    count
}
fn token_at(vm: &mut Vm, id: u32, i: usize) -> Option<Text> {
    let words = tokens::words(vm, id);
    let word = words.all().get(i).cloned();
    tokens::keep(vm, id, words);
    word
}
fn token_item(vm: &mut Vm, c: &Call) -> Res<Value> {
    let id = this_tokens(vm, c)?;
    need(vm, c, 1)?;
    let i = c.arg(vm, 0);
    let i = vm.to_uint32(i)? as usize;
    let w = token_at(vm, id, i);
    Ok(conv::value_or_null(vm, w.as_ref()))
}
fn token_value(vm: &mut Vm, c: &Call) -> Res<Value> {
    let id = this_tokens(vm, c)?;
    let (n, name) = page(vm).token_lists[id as usize].clone();
    let t = page(vm).dom.attr(n, &name).cloned().unwrap_or_default();
    Ok(conv::value(vm, &t))
}
fn set_token_value(vm: &mut Vm, c: &Call) -> Res<Value> {
    let id = this_tokens(vm, c)?;
    let v = c.arg(vm, 0);
    let t = conv::text(vm, v)?;
    let (n, name) = page(vm).token_lists[id as usize].clone();
    page(vm).dom.set_attr(n, name, t);
    crate::changes::settle(vm)?;
    Ok(Value::UNDEFINED)
}
fn token_contains(vm: &mut Vm, c: &Call) -> Res<Value> {
    let id = this_tokens(vm, c)?;
    need(vm, c, 1)?;
    let v = c.arg(vm, 0);
    let t = conv::text(vm, v)?;
    let mut words = tokens::words(vm, id);
    let is_there = words.has(&t);
    tokens::keep(vm, id, words);
    Ok(Value::bool(is_there))
}
fn check_tokens(vm: &mut Vm, tokens: &[Text]) -> Res<()> {
    if tokens.iter().any(Text::is_empty) {
        return Err(dom_error(vm, "SyntaxError", "The token is empty."));
    }
    if tokens
        .iter()
        .any(|t| t.units().any(kobo_dom::text::is_space))
    {
        return Err(dom_error(
            vm,
            "InvalidCharacterError",
            "The token contains a space.",
        ));
    }
    Ok(())
}
fn token_change(vm: &mut Vm, c: &Call) -> Res<Value> {
    let id = this_tokens(vm, c)?;
    let mut names = Vec::new();
    for v in c.args(vm) {
        names.push(conv::text(vm, v)?);
    }
    check_tokens(vm, &names)?;
    let mut words = tokens::words(vm, id);
    if c.data == 1 {
        words.remove(&names);
    } else {
        names.into_iter().for_each(|t| words.add(t));
    }
    tokens::write(vm, id, words)?;
    Ok(Value::UNDEFINED)
}
fn token_toggle(vm: &mut Vm, c: &Call) -> Res<Value> {
    let id = this_tokens(vm, c)?;
    need(vm, c, 1)?;
    let (v, force) = (c.arg(vm, 0), c.arg(vm, 1));
    let t = conv::text(vm, v)?;
    let force = (!force.is_undefined()).then(|| vm.truthy(force));
    check_tokens(vm, std::slice::from_ref(&t))?;
    let mut words = tokens::words(vm, id);
    let was = words.has(&t);
    let on = force.unwrap_or(!was);
    if on == was {
        tokens::keep(vm, id, words);
        return Ok(Value::bool(on));
    }
    if on {
        words.add(t);
    } else {
        words.remove(&[t]);
    }
    tokens::write(vm, id, words)?;
    Ok(Value::bool(on))
}
fn token_replace(vm: &mut Vm, c: &Call) -> Res<Value> {
    let id = this_tokens(vm, c)?;
    need(vm, c, 2)?;
    let (a, b) = (c.arg(vm, 0), c.arg(vm, 1));
    let (a, b) = (conv::text(vm, a)?, conv::text(vm, b)?);
    check_tokens(vm, &[a.clone(), b.clone()])?;
    let mut words = tokens::words(vm, id);
    let was = words.replace(&a, &b);
    if was {
        tokens::write(vm, id, words)?;
    } else {
        tokens::keep(vm, id, words);
    }
    Ok(Value::bool(was))
}
fn token_supports(vm: &mut Vm, c: &Call) -> Res<Value> {
    let id = this_tokens(vm, c)?;
    need(vm, c, 1)?;
    let v = c.arg(vm, 0);
    let t = conv::text(vm, v)?.to_ascii_lower().to_str();
    let (n, name) = page(vm).token_lists[id as usize].clone();
    let local = page(vm)
        .dom
        .local(n)
        .map(|l| l.to_string())
        .unwrap_or_default();
    match crate::html::supported_tokens(&local, &name) {
        Some(list) => Ok(Value::bool(list.contains(&&*t))),
        None => Err(vm.type_error("This list has no tokens that are supported or not.")),
    }
}

// ---- Children ----

pub fn children(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_node(vm, c)?;
    let (Some(o), slot) = (c.this.as_object(), page(vm).slots.children) else {
        return illegal_this(vm);
    };
    same(vm, o, slot, |vm| {
        Ok(collection(vm, Query::ChildElements(n)))
    })
}
pub fn child_element(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_node(vm, c)?;
    let dom = &page(vm).dom;
    let found = if c.data == 0 {
        dom.child_elements(n).next()
    } else {
        std::iter::successors(dom.node(n).last, |&x| dom.prev(x)).find(|&x| dom.is_element(x))
    };
    Ok(wrap_or_null(vm, found))
}
pub fn child_count(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_node(vm, c)?;
    Ok(Value::from_usize(page(vm).dom.child_elements(n).count()))
}
fn move_before(vm: &mut Vm, c: &Call) -> Res<Value> {
    let parent = this_node(vm, c)?;
    need(vm, c, 2)?;
    let (n, child) = (c.arg(vm, 0), c.arg(vm, 1));
    let (n, child) = (conv::node(vm, n)?, conv::node_or_null(vm, child)?);
    let r = page(vm).dom.check_move(n, parent, child);
    check(vm, r)?;
    let kept = crate::css::motion::before_move(vm, n);
    page(vm).dom.move_before(n, parent, child);
    crate::css::motion::after_move(vm, kept);
    crate::changes::settle(vm)?;
    Ok(Value::UNDEFINED)
}
/// `prepend`, `append` and `replaceChildren`.
pub fn add_inside(vm: &mut Vm, c: &Call) -> Res<Value> {
    let parent = this_node(vm, c)?;
    let args = c.args(vm);
    if args.is_empty() && c.data != 2 {
        return Ok(Value::UNDEFINED);
    }
    let doc = page(vm).dom.node(parent).doc;
    let node = one_node(vm, doc, args)?;
    match c.data {
        0 => {
            let first = page(vm).dom.first(parent);
            pre_insert(vm, node, parent, first)?;
        }
        1 => pre_insert(vm, node, parent, None)?,
        _ => {
            let r = page(vm).dom.check_replace_all(node, parent);
            check(vm, r)?;
            page(vm).dom.replace_all(parent, Some(node));
            crate::changes::settle(vm)?;
        }
    }
    Ok(Value::UNDEFINED)
}
pub fn get_by_tag(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_node(vm, c)?;
    need(vm, c, 1)?;
    let v = c.arg(vm, 0);
    let name = conv::text(vm, v)?.to_str();
    Ok(by_tag(vm, n, &name))
}
pub fn get_by_tag_ns(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_node(vm, c)?;
    need(vm, c, 2)?;
    let (ns, local) = (c.arg(vm, 0), c.arg(vm, 1));
    let ns = conv::text_or_null(vm, ns)?.unwrap_or_default().to_str();
    let local = conv::text(vm, local)?.to_str();
    Ok(by_tag_ns(vm, n, &ns, &local))
}
pub fn get_by_class(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_node(vm, c)?;
    need(vm, c, 1)?;
    let v = c.arg(vm, 0);
    let names = conv::text(vm, v)?;
    Ok(by_class(vm, n, &names))
}

// ---- Beside an element ----

fn insert_adjacent(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_element(vm, c)?;
    need(vm, c, 2)?;
    let (place, what) = (c.arg(vm, 0), c.arg(vm, 1));
    let place = conv::text(vm, place)?.to_ascii_lower().to_str();
    let mut element = None;
    let mut text = Text::new();
    let mut html = None;
    match c.data {
        0 => element = Some(conv::element(vm, what)?),
        1 => text = conv::text(vm, what)?,
        _ => html = Some(Markup::read(vm, what)?),
    }
    let outside = matches!(&*place, "beforebegin" | "afterend");
    let sink = "Element insertAdjacentHTML";
    if !outside && !matches!(&*place, "afterbegin" | "beforeend") {
        // Whether the page allows the markup comes before that.
        if let Some(html) = html {
            crate::trusted::comply_text(vm, c.this, html, sink)?;
        }
        return Err(dom_error(
            vm,
            "SyntaxError",
            "This is not a place next to an element.",
        ));
    }
    let parent = page(vm).dom.parent(n);
    if outside && c.data == 2 {
        let in_doc = parent.is_none_or(|p| page(vm).dom.document(p).is_some());
        if in_doc {
            return Err(dom_error(
                vm,
                "NoModificationAllowedError",
                "There is no element around this one.",
            ));
        }
    }
    if outside && parent.is_none() {
        return Ok(Value::NULL);
    }
    let doc = page(vm).dom.node(n).doc;
    let node = match (element, html) {
        (Some(e), _) => e,
        (_, None) => page(vm).dom.make_text(doc, text),
        (_, Some(html)) => {
            let mut context = if outside { parent.unwrap_or(n) } else { n };
            let dom = &page(vm).dom;
            if !dom.is_element(context)
                || (dom.is_html(context, &local_name!("html")) && dom.is_html_doc(context))
            {
                context = crate::parsing::body_like(vm, context);
            }
            let to = (c.this, sink);
            crate::parsing::old_fragment(vm, context, html, to, false)?
        }
    };
    let dom = &page(vm).dom;
    let (into, child) = match (&*place, parent) {
        ("beforebegin", Some(p)) => (p, Some(n)),
        ("afterend", Some(p)) => (p, dom.next(n)),
        ("afterbegin", _) => (n, dom.first(n)),
        _ => (n, None),
    };
    pre_insert(vm, node, into, child)?;
    Ok(if c.data == 0 {
        wrap(vm, node)
    } else {
        Value::UNDEFINED
    })
}
