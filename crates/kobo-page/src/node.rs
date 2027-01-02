//! `Node`, and the kinds of node that hold text.

use crate::conv::{self, as_node, this_node};
use crate::error::check;
use crate::event::EVENT_TARGET;
use crate::idl::{illegal_this, need, op, ro, rw, same, Interface, INTERFACE};
use crate::lists::{new_list, Query, NODE_LIST};
use crate::page::{page, wrap, wrap_or_null};
use kobo_dom::{instruction, ns, tree::written, Data, Dom, NodeId, Text};
use kobo_js::{Call, Res, Value, Vm};

pub static NODE: Interface = Interface {
    name: "Node",
    parent: Some(&EVENT_TARGET),
    attrs: &[
        ro("nodeType", node_type),
        ro("nodeName", node_name),
        ro("baseURI", base_uri),
        ro("isConnected", is_connected),
        ro("ownerDocument", owner_document),
        ro("parentNode", link).with(0),
        ro("parentElement", link).with(1),
        ro("childNodes", child_nodes),
        ro("firstChild", link).with(2),
        ro("lastChild", link).with(3),
        ro("previousSibling", link).with(4),
        ro("nextSibling", link).with(5),
        rw("nodeValue", node_value, set_node_value).with(0),
        rw("textContent", node_value, set_node_value).with(1),
    ],
    methods: &[
        op("getRootNode", 0, get_root),
        op("hasChildNodes", 0, has_children),
        op("normalize", 0, normalize),
        op("cloneNode", 0, clone_node),
        op("isEqualNode", 1, is_equal),
        op("isSameNode", 1, is_same),
        op("compareDocumentPosition", 1, compare_position),
        op("contains", 1, contains),
        op("lookupPrefix", 1, lookup_prefix),
        op("lookupNamespaceURI", 1, lookup_namespace),
        op("isDefaultNamespace", 1, is_default_namespace),
        op("insertBefore", 2, insert_before),
        op("appendChild", 1, append_child),
        op("replaceChild", 2, replace_child),
        op("removeChild", 1, remove_child),
    ],
    consts: &[
        ("ELEMENT_NODE", 1),
        ("ATTRIBUTE_NODE", 2),
        ("TEXT_NODE", 3),
        ("CDATA_SECTION_NODE", 4),
        ("ENTITY_REFERENCE_NODE", 5),
        ("ENTITY_NODE", 6),
        ("PROCESSING_INSTRUCTION_NODE", 7),
        ("COMMENT_NODE", 8),
        ("DOCUMENT_NODE", 9),
        ("DOCUMENT_TYPE_NODE", 10),
        ("DOCUMENT_FRAGMENT_NODE", 11),
        ("NOTATION_NODE", 12),
        ("DOCUMENT_POSITION_DISCONNECTED", 1),
        ("DOCUMENT_POSITION_PRECEDING", 2),
        ("DOCUMENT_POSITION_FOLLOWING", 4),
        ("DOCUMENT_POSITION_CONTAINS", 8),
        ("DOCUMENT_POSITION_CONTAINED_BY", 16),
        ("DOCUMENT_POSITION_IMPLEMENTATION_SPECIFIC", 32),
    ],
    ..INTERFACE
};

pub static CHARACTER_DATA: Interface = Interface {
    name: "CharacterData",
    parent: Some(&NODE),
    attrs: &[
        rw("data", get_data, set_data),
        ro("length", data_length),
        ro("previousElementSibling", element_link).with(0),
        ro("nextElementSibling", element_link).with(1),
    ],
    methods: &[
        op("substringData", 2, substring),
        op("appendData", 1, change_data).with(0),
        op("insertData", 2, change_data).with(1),
        op("deleteData", 2, change_data).with(2),
        op("replaceData", 3, change_data).with(3),
        op("before", 0, around).with(0).unscopable(),
        op("after", 0, around).with(1).unscopable(),
        op("replaceWith", 0, around).with(2).unscopable(),
        op("remove", 0, remove).unscopable(),
    ],
    ..INTERFACE
};
pub static TEXT: Interface = Interface {
    name: "Text",
    parent: Some(&CHARACTER_DATA),
    make: Some((0, make_text)),
    attrs: &[
        ro("wholeText", whole_text),
        ro("assignedSlot", assigned_slot),
    ],
    methods: &[op("splitText", 1, split_text)],
    ..INTERFACE
};
pub static CDATA: Interface = Interface {
    name: "CDATASection",
    parent: Some(&TEXT),
    ..INTERFACE
};
pub static COMMENT: Interface = Interface {
    name: "Comment",
    parent: Some(&CHARACTER_DATA),
    make: Some((0, make_comment)),
    ..INTERFACE
};
pub static INSTRUCTION: Interface = Interface {
    name: "ProcessingInstruction",
    parent: Some(&CHARACTER_DATA),
    make: Some((1, make_instruction)),
    attrs: &[
        ro("target", instruction_target),
        ro("sheet", |vm, c| {
            let n = this_node(vm, c)?;
            if !matches!(page(vm).dom.node(n).data, Data::Instruction(_)) {
                return illegal_this(vm);
            }
            Ok(crate::css::sheets::sheet_of(vm, n))
        }),
    ],
    methods: &[
        op("hasAttributes", 0, pi_has_any),
        op("getAttributeNames", 0, pi_names),
        op("getAttribute", 1, pi_get),
        op("setAttribute", 2, pi_set),
        op("removeAttribute", 1, pi_remove),
        op("toggleAttribute", 1, pi_toggle),
        op("hasAttribute", 1, pi_has),
    ],
    ..INTERFACE
};
pub static DOCTYPE: Interface = Interface {
    name: "DocumentType",
    parent: Some(&NODE),
    attrs: &[
        ro("name", doctype).with(0),
        ro("publicId", doctype).with(1),
        ro("systemId", doctype).with(2),
    ],
    methods: &[
        op("before", 0, around).with(0).unscopable(),
        op("after", 0, around).with(1).unscopable(),
        op("replaceWith", 0, around).with(2).unscopable(),
        op("remove", 0, remove).unscopable(),
    ],
    ..INTERFACE
};

pub fn install(vm: &mut Vm) {
    for i in [
        &NODE,
        &CHARACTER_DATA,
        &TEXT,
        &CDATA,
        &COMMENT,
        &INSTRUCTION,
        &DOCTYPE,
    ] {
        crate::idl::install(vm, i);
    }
}

// ---- Reading ----

fn node_type(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_node(vm, c)?;
    Ok(Value::int(match page(vm).dom.node(n).data {
        Data::Element(_) => 1,
        Data::Attr { .. } => 2,
        Data::Text(_) => 3,
        Data::CData(_) => 4,
        Data::Instruction(_) => 7,
        Data::Comment(_) => 8,
        Data::Document(_) => 9,
        Data::Doctype(_) => 10,
        Data::Fragment(_) => 11,
        Data::Free(_) => 0,
    }))
}
fn node_name(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_node(vm, c)?;
    let dom = &page(vm).dom;
    let name = match &dom.node(n).data {
        Data::Element(_) => crate::element::shown_name(dom, n),
        Data::Attr { name, .. } => written(name),
        Data::Text(_) => "#text".into(),
        Data::CData(_) => "#cdata-section".into(),
        Data::Instruction(b) => b.0.to_str(),
        Data::Comment(_) => "#comment".into(),
        Data::Document(_) => "#document".into(),
        Data::Doctype(d) => d[0].to_str(),
        Data::Fragment(_) => "#document-fragment".into(),
        Data::Free(_) => String::new(),
    };
    Ok(vm.new_str(&name))
}
fn base_uri(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_node(vm, c)?;
    let doc = page(vm).dom.node(n).doc;
    let base = crate::document::base_url(vm, doc);
    Ok(vm.new_str(&base))
}
fn is_connected(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_node(vm, c)?;
    Ok(Value::bool(page(vm).dom.node(n).connected))
}
fn owner_document(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_node(vm, c)?;
    let doc = page(vm).dom.node(n).doc;
    Ok(if doc == n { Value::NULL } else { wrap(vm, doc) })
}
fn link(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_node(vm, c)?;
    let dom = &page(vm).dom;
    let to = match c.data {
        0 => dom.parent(n),
        1 => dom.parent_element(n),
        2 => dom.first(n),
        3 => dom.node(n).last,
        4 => dom.prev(n),
        _ => dom.next(n),
    };
    Ok(wrap_or_null(vm, to))
}
fn child_nodes(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_node(vm, c)?;
    let Some(o) = c.this.as_object() else {
        return illegal_this(vm);
    };
    let slot = page(vm).slots.child_nodes;
    same(vm, o, slot, |vm| {
        Ok(new_list(vm, &NODE_LIST, Query::Children(n)))
    })
}
pub fn node_value(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_node(vm, c)?;
    let dom = &page(vm).dom;
    let text = match &dom.node(n).data {
        Data::Attr { .. } => dom.attr_node_value(n).cloned(),
        Data::Element(_) | Data::Fragment(_) if c.data == 1 => Some(dom.text_of(n)),
        _ => dom.char_data(n).cloned(),
    };
    Ok(conv::value_or_null(vm, text.as_ref()))
}
fn set_node_value(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_node(vm, c)?;
    let v = c.arg(vm, 0);
    let text = conv::text_or_null(vm, v)?.unwrap_or_default();
    let dom = &mut page(vm).dom;
    match &dom.node(n).data {
        Data::Attr { .. } => crate::element::set_attr_node_value(vm, n, text)?,
        Data::Element(_) | Data::Fragment(_) if c.data == 1 => dom.set_text(n, text),
        _ if dom.char_data(n).is_some() => dom.set_data(n, &text),
        _ => {}
    }
    crate::changes::settle(vm)?;
    Ok(Value::UNDEFINED)
}
fn get_root(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_node(vm, c)?;
    let options = c.arg(vm, 0);
    let composed = conv::member_bool(vm, options, "composed", false)?;
    let dom = &page(vm).dom;
    let root = if composed {
        dom.composed_root(n)
    } else {
        dom.root(n)
    };
    Ok(wrap(vm, root))
}
fn has_children(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_node(vm, c)?;
    Ok(Value::bool(page(vm).dom.first(n).is_some()))
}
fn normalize(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_node(vm, c)?;
    page(vm).dom.normalize(n);
    crate::changes::settle(vm)?;
    Ok(Value::UNDEFINED)
}
fn clone_node(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_node(vm, c)?;
    let deep = c.arg(vm, 0);
    let deep = vm.truthy(deep);
    if page(vm).dom.shadow(n).is_some() {
        return Err(crate::error::dom_error(
            vm,
            "NotSupportedError",
            "A shadow root cannot be cloned.",
        ));
    }
    let copy = page(vm).dom.clone_node(n, None, deep);
    if matches!(page(vm).dom.node(n).data, Data::Document(_)) {
        let base = crate::document::base_url(vm, n);
        if let Data::Document(d) = &mut page(vm).dom.node_mut(copy).data {
            d.base = Some(base).filter(|b| *b != d.url);
        }
    }
    crate::html::cloned(vm, n, copy, deep)?;
    let v = wrap(vm, copy);
    crate::changes::settle(vm)?;
    Ok(v)
}

pub fn equal(dom: &Dom, a: NodeId, b: NodeId) -> bool {
    let same = |a: NodeId, b: NodeId| match (&dom.node(a).data, &dom.node(b).data) {
        (Data::Document(_), Data::Document(_)) | (Data::Fragment(_), Data::Fragment(_)) => true,
        (Data::Doctype(a), Data::Doctype(b)) => a == b,
        (Data::Element(a), Data::Element(b)) => {
            a.name == b.name
                && a.attrs.len() == b.attrs.len()
                && a.attrs.iter().all(|x| {
                    let at = b.attrs.place(&x.name.ns, &x.name.local);
                    at.is_some_and(|i| b.attrs[i].value == x.value)
                })
        }
        (Data::Attr { name: x, .. }, Data::Attr { name: y, .. }) => {
            x.ns == y.ns && x.local == y.local && dom.attr_node_value(a) == dom.attr_node_value(b)
        }
        (Data::Text(a), Data::Text(b))
        | (Data::CData(a), Data::CData(b))
        | (Data::Comment(a), Data::Comment(b)) => a == b,
        (Data::Instruction(a), Data::Instruction(b)) => a == b,
        _ => false,
    };
    let mut work = vec![(a, b)];
    while let Some((a, b)) = work.pop() {
        if !same(a, b) {
            return false;
        }
        let (mut x, mut y) = (dom.children(a), dom.children(b));
        loop {
            match (x.next(), y.next()) {
                (Some(a), Some(b)) => work.push((a, b)),
                (None, None) => break,
                _ => return false,
            }
        }
    }
    true
}
fn is_equal(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_node(vm, c)?;
    need(vm, c, 1)?;
    let other = c.arg(vm, 0);
    let other = conv::node_or_null(vm, other)?;
    let dom = &page(vm).dom;
    Ok(Value::bool(other.is_some_and(|o| equal(dom, n, o))))
}
fn is_same(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_node(vm, c)?;
    need(vm, c, 1)?;
    let other = c.arg(vm, 0);
    Ok(Value::bool(conv::node_or_null(vm, other)? == Some(n)))
}
fn compare_position(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_node(vm, c)?;
    need(vm, c, 1)?;
    let other = c.arg(vm, 0);
    let other = conv::node(vm, other)?;
    let dom = &page(vm).dom;
    if n == other {
        return Ok(Value::ZERO);
    }
    let owner = |x: NodeId| match &dom.node(x).data {
        Data::Attr { owner, .. } => (*owner, true),
        _ => (Some(x), false),
    };
    let ((a, a_attr), (b, b_attr)) = (owner(other), owner(n));
    let apart = 1 | 32 | if other < n { 2 } else { 4 };
    let (Some(a), Some(b)) = (a, b) else {
        return Ok(Value::int(apart));
    };
    if a == b && a_attr && b_attr {
        let is_before = dom.attr_node_place(other) < dom.attr_node_place(n);
        return Ok(Value::int(32 | if is_before { 2 } else { 4 }));
    }
    if dom.root(a) != dom.root(b) {
        return Ok(Value::int(apart));
    }
    let r = if (a != b && dom.contains(a, b) && !a_attr) || (a == b && b_attr) {
        8 | 2
    } else if (a != b && dom.contains(b, a) && !b_attr) || (a == b && a_attr) {
        16 | 4
    } else if dom.order(a, b).is_lt() {
        2
    } else {
        4
    };
    Ok(Value::int(r))
}
fn contains(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_node(vm, c)?;
    need(vm, c, 1)?;
    let other = c.arg(vm, 0);
    let other = conv::node_or_null(vm, other)?;
    let dom = &page(vm).dom;
    Ok(Value::bool(other.is_some_and(|o| dom.contains(n, o))))
}

// ---- Namespaces ----

/// The element whose declarations count for a node.
fn scope(dom: &Dom, n: NodeId) -> Option<NodeId> {
    match &dom.node(n).data {
        Data::Element(_) => Some(n),
        Data::Document(_) => dom.document_element(n),
        Data::Doctype(_) | Data::Fragment(_) => None,
        Data::Attr { owner, .. } => *owner,
        _ => dom.parent_element(n),
    }
}
pub fn namespace_of_prefix(dom: &Dom, n: NodeId, prefix: Option<&str>) -> Option<String> {
    let mut at = scope(dom, n);
    while let Some(n) = at {
        let e = dom.element(n)?;
        match prefix {
            Some("xml") => return Some("http://www.w3.org/XML/1998/namespace".into()),
            Some("xmlns") => return Some("http://www.w3.org/2000/xmlns/".into()),
            _ => {}
        }
        if !e.name.ns.is_empty() && e.name.prefix.as_deref() == prefix {
            return Some(e.name.ns.to_string());
        }
        let own = e.attrs.iter().find(|a| {
            a.name.ns == ns!(xmlns)
                && match prefix {
                    Some(p) => a.name.prefix.as_deref() == Some("xmlns") && &*a.name.local == p,
                    None => a.name.prefix.is_none() && &*a.name.local == "xmlns",
                }
        });
        if let Some(a) = own {
            return (!a.value.is_empty()).then(|| a.value.to_str());
        }
        at = dom.parent_element(n);
    }
    None
}
fn lookup_namespace(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_node(vm, c)?;
    need(vm, c, 1)?;
    let prefix = c.arg(vm, 0);
    let prefix = conv::text_or_null(vm, prefix)?.map(|t| t.to_str());
    let prefix = prefix.as_deref().filter(|p| !p.is_empty());
    let found = namespace_of_prefix(&page(vm).dom, n, prefix);
    Ok(found.map_or(Value::NULL, |s| vm.new_str(&s)))
}
fn is_default_namespace(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_node(vm, c)?;
    need(vm, c, 1)?;
    let want = c.arg(vm, 0);
    let want = conv::text_or_null(vm, want)?.map(|t| t.to_str());
    let found = namespace_of_prefix(&page(vm).dom, n, None);
    Ok(Value::bool(found == want.filter(|w| !w.is_empty())))
}
fn lookup_prefix(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_node(vm, c)?;
    need(vm, c, 1)?;
    let want = c.arg(vm, 0);
    let Some(want) = conv::text_or_null(vm, want)?.filter(|t| !t.is_empty()) else {
        return Ok(Value::NULL);
    };
    let dom = &page(vm).dom;
    let mut at = scope(dom, n);
    while let Some(n) = at {
        let Some(e) = dom.element(n) else { break };
        let found = if want.eq_str(&e.name.ns) && e.name.prefix.is_some() {
            e.name.prefix.as_deref().map(str::to_string)
        } else {
            e.attrs
                .iter()
                .find(|a| a.name.prefix.as_deref() == Some("xmlns") && a.value == want)
                .map(|a| a.name.local.to_string())
        };
        if let Some(p) = found {
            return Ok(vm.new_str(&p));
        }
        at = dom.parent_element(n);
    }
    Ok(Value::NULL)
}

// ---- Changing ----

/// Puts a node in front of `child`, or last, checking that it may go there.
pub fn pre_insert(vm: &mut Vm, node: NodeId, parent: NodeId, child: Option<NodeId>) -> Res<()> {
    let r = page(vm).dom.check_insert(node, parent, child);
    if r.is_err() {
        // Several nodes have been put into one by now, away from where they were.
        crate::changes::settle(vm)?;
    }
    check(vm, r)?;
    page(vm).dom.insert(node, parent, child);
    crate::changes::settle(vm)
}
fn insert_before(vm: &mut Vm, c: &Call) -> Res<Value> {
    let parent = this_node(vm, c)?;
    need(vm, c, 2)?;
    let (node, child) = (c.arg(vm, 0), c.arg(vm, 1));
    let (n, child) = (conv::node(vm, node)?, conv::node_or_null(vm, child)?);
    pre_insert(vm, n, parent, child)?;
    Ok(node)
}
fn append_child(vm: &mut Vm, c: &Call) -> Res<Value> {
    let parent = this_node(vm, c)?;
    need(vm, c, 1)?;
    let node = c.arg(vm, 0);
    let n = conv::node(vm, node)?;
    pre_insert(vm, n, parent, None)?;
    Ok(node)
}
fn replace_child(vm: &mut Vm, c: &Call) -> Res<Value> {
    let parent = this_node(vm, c)?;
    need(vm, c, 2)?;
    let (node, child) = (c.arg(vm, 0), c.arg(vm, 1));
    let (n, old) = (conv::node(vm, node)?, conv::node(vm, child)?);
    let r = page(vm).dom.check_replace(n, parent, old);
    check(vm, r)?;
    page(vm).dom.replace(n, old);
    crate::changes::settle(vm)?;
    Ok(child)
}
fn remove_child(vm: &mut Vm, c: &Call) -> Res<Value> {
    let parent = this_node(vm, c)?;
    need(vm, c, 1)?;
    let child = c.arg(vm, 0);
    let n = conv::node(vm, child)?;
    if page(vm).dom.parent(n) != Some(parent) {
        return Err(crate::error::dom_error(
            vm,
            "NotFoundError",
            "The node to be removed is not a child of this node.",
        ));
    }
    page(vm).dom.remove(n);
    crate::changes::settle(vm)?;
    Ok(child)
}

/// The one node that a list of nodes and texts comes to: a fragment with all of
/// them when there are several.
pub fn one_node(vm: &mut Vm, doc: NodeId, args: Vec<Value>) -> Res<NodeId> {
    let mut nodes = Vec::new();
    for a in args {
        nodes.push(match as_node(vm, a) {
            Some(n) => n,
            None => {
                let t = conv::text(vm, a)?;
                page(vm).dom.make_text(doc, t)
            }
        });
    }
    if let [one] = nodes[..] {
        return Ok(one);
    }
    let f = page(vm).dom.make_fragment(doc);
    for n in nodes {
        let r = page(vm).dom.check_insert(n, f, None);
        check(vm, r)?;
        page(vm).dom.append(n, f);
    }
    Ok(f)
}
/// `before`, `after` and `replaceWith`.
pub fn around(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_node(vm, c)?;
    let args = c.args(vm);
    let Some(parent) = page(vm).dom.parent(n) else {
        // Text is still made from the arguments, which a script may notice.
        for a in args {
            if as_node(vm, a).is_none() {
                conv::text(vm, a)?;
            }
        }
        return Ok(Value::UNDEFINED);
    };
    let given: Vec<NodeId> = args.iter().filter_map(|&a| as_node(vm, a)).collect();
    let dom = &page(vm).dom;
    // The nearest neighbour that is not about to move.
    let mut before = dom.prev(n);
    while before.is_some_and(|b| given.contains(&b)) {
        before = before.and_then(|b| dom.prev(b));
    }
    let mut after = dom.next(n);
    while after.is_some_and(|b| given.contains(&b)) {
        after = after.and_then(|b| dom.next(b));
    }
    let doc = dom.node(n).doc;
    let node = one_node(vm, doc, args)?;
    let dom = &page(vm).dom;
    match c.data {
        0 => {
            let child = match before {
                Some(b) => dom.next(b),
                None => dom.first(parent),
            };
            pre_insert(vm, node, parent, child)?;
        }
        1 => pre_insert(vm, node, parent, after)?,
        _ if dom.parent(n) == Some(parent) => {
            let r = dom.check_replace(node, parent, n);
            check(vm, r)?;
            page(vm).dom.replace(node, n);
        }
        _ => pre_insert(vm, node, parent, after)?,
    }
    crate::changes::settle(vm)?;
    Ok(Value::UNDEFINED)
}
pub fn remove(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_node(vm, c)?;
    page(vm).dom.remove(n);
    crate::changes::settle(vm)?;
    Ok(Value::UNDEFINED)
}
pub fn element_link(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_node(vm, c)?;
    let dom = &page(vm).dom;
    let mut at = Some(n);
    loop {
        at = at.and_then(|x| {
            if c.data == 0 {
                dom.prev(x)
            } else {
                dom.next(x)
            }
        });
        if at.is_none_or(|x| dom.is_element(x)) {
            break;
        }
    }
    Ok(wrap_or_null(vm, at))
}

// ---- Text ----

fn data_of(vm: &mut Vm, c: &Call) -> Res<NodeId> {
    let n = this_node(vm, c)?;
    if page(vm).dom.char_data(n).is_none() {
        return illegal_this(vm);
    }
    Ok(n)
}
fn get_data(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = data_of(vm, c)?;
    let t = page(vm).dom.char_data(n).cloned();
    Ok(conv::value_or_null(vm, t.as_ref()))
}
fn set_data(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = data_of(vm, c)?;
    let v = c.arg(vm, 0);
    let t = conv::text_null_empty(vm, v)?;
    page(vm).dom.set_data(n, &t);
    crate::changes::settle(vm)?;
    Ok(Value::UNDEFINED)
}
fn data_length(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = data_of(vm, c)?;
    Ok(Value::from_u32(page(vm).dom.length(n)))
}
fn substring(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = data_of(vm, c)?;
    need(vm, c, 2)?;
    let (from, count) = (c.arg(vm, 0), c.arg(vm, 1));
    let (from, count) = (vm.to_uint32(from)?, vm.to_uint32(count)?);
    let dom = &page(vm).dom;
    let len = dom.length(n);
    if from > len {
        return Err(crate::error::dom_error(
            vm,
            "IndexSizeError",
            "The offset is past the end of the text.",
        ));
    }
    let end = from + count.min(len - from);
    let t = dom
        .char_data(n)
        .map(|t| t.slice(from as usize, end as usize));
    Ok(conv::value_or_null(vm, t.as_ref()))
}
fn change_data(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = data_of(vm, c)?;
    need(vm, c, [1, 2, 2, 3][c.data as usize])?;
    let len = page(vm).dom.length(n);
    let a: Vec<Value> = (0..3).map(|i| c.arg(vm, i)).collect();
    let (from, count, text) = match c.data {
        0 => (len, 0, conv::text(vm, a[0])?),
        1 => {
            let at = vm.to_uint32(a[0])?;
            (at, 0, conv::text(vm, a[1])?)
        }
        2 => (vm.to_uint32(a[0])?, vm.to_uint32(a[1])?, Text::new()),
        _ => {
            let (at, count) = (vm.to_uint32(a[0])?, vm.to_uint32(a[1])?);
            (at, count, conv::text(vm, a[2])?)
        }
    };
    let r = page(vm).dom.replace_data(n, from, count, &text);
    check(vm, r)?;
    crate::changes::settle(vm)?;
    Ok(Value::UNDEFINED)
}
fn make(vm: &mut Vm, c: &Call, i: &'static Interface, data: fn(Text) -> Data) -> Res<Value> {
    if !c.is_construct() {
        return Err(vm.type_error(&format!("Constructor {} requires 'new'", i.name)));
    }
    let v = c.arg(vm, 0);
    let t = if v.is_undefined() {
        Text::new()
    } else {
        conv::text(vm, v)?
    };
    let proto = page(vm).proto_for(c, i).resolve(vm)?;
    let doc = page(vm).doc();
    let n = page(vm).dom.make(Some(doc), data(t));
    Ok(crate::page::wrap_with(vm, n, proto))
}
fn make_text(vm: &mut Vm, c: &Call) -> Res<Value> {
    make(vm, c, &TEXT, Data::Text)
}
fn make_comment(vm: &mut Vm, c: &Call) -> Res<Value> {
    make(vm, c, &COMMENT, Data::Comment)
}
fn whole_text(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = data_of(vm, c)?;
    let dom = &page(vm).dom;
    let mut first = n;
    while let Some(p) = dom.prev(first).filter(|&p| dom.is_text(p)) {
        first = p;
    }
    let mut out = Text::new();
    let mut at = Some(first);
    while let Some(x) = at.filter(|&x| dom.is_text(x)) {
        if let Some(t) = dom.char_data(x) {
            out.push(t);
        }
        at = dom.next(x);
    }
    Ok(conv::value(vm, &out))
}
pub fn assigned_slot(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_node(vm, c)?;
    let dom = &page(vm).dom;
    // A closed tree does not show its slots.
    let slot = dom
        .assigned_slot(n)
        .filter(|&s| dom.shadow(dom.root(s)).is_some_and(|r| r.open));
    Ok(wrap_or_null(vm, slot))
}
fn split_text(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = data_of(vm, c)?;
    need(vm, c, 1)?;
    let at = c.arg(vm, 0);
    let at = vm.to_uint32(at)?;
    let r = page(vm).dom.split_text(n, at);
    let new = check(vm, r)?;
    let v = wrap(vm, new);
    crate::changes::settle(vm)?;
    Ok(v)
}
fn instruction_target(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_node(vm, c)?;
    match &page(vm).dom.node(n).data {
        Data::Instruction(b) => {
            let t = b.0.clone();
            Ok(conv::value(vm, &t))
        }
        _ => illegal_this(vm),
    }
}
fn doctype(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_node(vm, c)?;
    match &page(vm).dom.node(n).data {
        Data::Doctype(d) => {
            let t = d[c.data as usize].clone();
            Ok(conv::value(vm, &t))
        }
        _ => illegal_this(vm),
    }
}

// ---- Attributes of processing instructions ----

fn this_instruction(vm: &mut Vm, c: &Call) -> Res<(NodeId, Vec<(Text, Text)>)> {
    let n = this_node(vm, c)?;
    let found = match &page(vm).dom.node(n).data {
        Data::Instruction(b) => Some(instruction::attributes(&b.1)),
        _ => None,
    };
    match found {
        Some(a) => Ok((n, a)),
        None => illegal_this(vm),
    }
}
fn write_pseudo(vm: &mut Vm, n: NodeId, attributes: &[(Text, Text)]) -> Res<()> {
    let mut data = Text::new();
    for (i, (name, value)) in attributes.iter().enumerate() {
        if i > 0 {
            data.push_str(" ");
        }
        data.push(name);
        data.push_str("=\"");
        let mut from = 0;
        for (at, u) in value.units().enumerate() {
            let escaped = match u {
                0x26 => "&amp;",
                0x22 => "&quot;",
                0x3C => "&lt;",
                0x3E => "&gt;",
                _ => continue,
            };
            data.push(&value.slice(from, at));
            data.push_str(escaped);
            from = at + 1;
        }
        data.push(&value.slice(from, value.len()));
        data.push_str("\"");
    }
    page(vm).dom.set_data(n, &data);
    crate::changes::settle(vm)
}
fn pi_name(vm: &mut Vm, c: &Call) -> Res<(NodeId, Vec<(Text, Text)>, Text)> {
    let (n, all) = this_instruction(vm, c)?;
    need(vm, c, 1)?;
    let v = c.arg(vm, 0);
    Ok((n, all, conv::text(vm, v)?))
}
fn bad_character<T>(vm: &mut Vm) -> Res<T> {
    Err(crate::error::dom_error(
        vm,
        "InvalidCharacterError",
        "This cannot be in an instruction's attribute.",
    ))
}
fn pi_has_any(vm: &mut Vm, c: &Call) -> Res<Value> {
    Ok(Value::bool(!this_instruction(vm, c)?.1.is_empty()))
}
fn pi_names(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (_, all) = this_instruction(vm, c)?;
    let names = all.iter().map(|a| conv::value(vm, &a.0)).collect();
    Ok(vm.new_array(names).into())
}
fn pi_get(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (_, all, name) = pi_name(vm, c)?;
    let found = all.iter().find(|a| a.0 == name).map(|a| &a.1);
    Ok(conv::value_or_null(vm, found))
}
fn pi_has(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (_, all, name) = pi_name(vm, c)?;
    Ok(Value::bool(all.iter().any(|a| a.0 == name)))
}
fn pi_set(vm: &mut Vm, c: &Call) -> Res<Value> {
    need(vm, c, 2)?;
    let (n, mut all, name) = pi_name(vm, c)?;
    let v = c.arg(vm, 1);
    let value = conv::text(vm, v)?;
    let good_value = value.well_formed() == value
        && value
            .to_str()
            .chars()
            .all(|c| instruction::is_xml_char(c.into()));
    if !instruction::is_attribute_name(&name) || !good_value {
        return bad_character(vm);
    }
    match all.iter_mut().find(|a| a.0 == name) {
        Some(a) => a.1 = value,
        None => all.push((name, value)),
    }
    write_pseudo(vm, n, &all)?;
    Ok(Value::UNDEFINED)
}
fn pi_remove(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (n, mut all, name) = pi_name(vm, c)?;
    let before = all.len();
    all.retain(|a| a.0 != name);
    if all.len() < before {
        write_pseudo(vm, n, &all)?;
    }
    Ok(Value::UNDEFINED)
}
fn pi_toggle(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (n, mut all, name) = pi_name(vm, c)?;
    if !instruction::is_attribute_name(&name) {
        return bad_character(vm);
    }
    let force = c.arg(vm, 1);
    let force = (!force.is_undefined()).then(|| vm.truthy(force));
    let there = all.iter().any(|a| a.0 == name);
    let on = force.unwrap_or(!there);
    if on != there {
        if on {
            all.push((name, Text::new()));
        } else {
            all.retain(|a| a.0 != name);
        }
        write_pseudo(vm, n, &all)?;
    }
    Ok(Value::bool(on))
}
fn make_instruction(vm: &mut Vm, c: &Call) -> Res<Value> {
    if !c.is_construct() {
        return Err(vm.type_error("Constructor ProcessingInstruction requires 'new'"));
    }
    need(vm, c, 1)?;
    let (target, data) = (c.arg(vm, 0), c.arg(vm, 1));
    let target = conv::text(vm, target)?;
    let data = if data.is_undefined() {
        Text::new()
    } else {
        conv::text(vm, data)?
    };
    let proto = page(vm).proto_for(c, &INSTRUCTION).resolve(vm)?;
    let data = crate::document::instruction(vm, target, data)?;
    let doc = page(vm).doc();
    let n = page(vm).dom.make(Some(doc), data);
    Ok(crate::page::wrap_with(vm, n, proto))
}
