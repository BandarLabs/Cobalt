//! Shadow trees, and what is shown in their slots.

pub mod sheets;
pub mod targets;
#[cfg(test)]
mod tests;

use crate::conv::{self, this_element, this_node};
use crate::document::SHADOW_ROOT;
use crate::element::ELEMENT;
use crate::error::{check, dom_error};
use crate::idl::{illegal_this, need, op, ro, rw, Attr, Method};
use crate::observer::signal_slot;
use crate::page::{page, wrap, wrap_or_null};
use kobo_dom::parse::OWN_REGISTRY;
use kobo_dom::{
    local_name, Change, CustomState, Dom, LocalName, NodeId, Shadow, SlotAssignment, Text,
};
use kobo_js::{Call, Res, Value, Vm};

static ELEMENT_ATTRS: &[Attr] = &[ro("shadowRoot", shadow_root)];
static ELEMENT_METHODS: &[Method] = &[op("attachShadow", 1, attach)];
static HTML_ATTRS: &[Attr] = &[rw(
    "htmlCustomElementRegistry",
    |vm, c| {
        let n = this_element(vm, c)?;
        let t = page(vm).dom.attr(n, &OWN_REGISTRY.into()).cloned();
        Ok(conv::value(vm, &t.unwrap_or_default()))
    },
    |vm, c| {
        let n = this_element(vm, c)?;
        let v = c.arg(vm, 0);
        let t = conv::text(vm, v)?;
        page(vm).dom.set_attr(n, OWN_REGISTRY.into(), t);
        crate::changes::settle(vm)?;
        Ok(Value::UNDEFINED)
    },
)];
static ROOT_ATTRS: &[Attr] = &[
    ro("mode", root_get).with(0),
    ro("delegatesFocus", root_get).with(1),
    ro("serializable", root_get).with(2),
    ro("slotAssignment", root_get).with(3),
    ro("clonable", root_get).with(4),
    ro("host", root_get).with(5),
    rw("referenceTarget", reference_target, set_reference_target),
    crate::handler::on("onslotchange"),
];
/// There is one selection for the page and all the trees in it.
static ROOT_METHODS: &[Method] = &[op("getSelection", 0, crate::selection::of_root)];
static SLOT_ATTRS: &[Attr] = &[rw("name", slot_name, set_slot_name)];
static SLOT_METHODS: &[Method] = &[
    op("assignedNodes", 0, assigned).with(0),
    op("assignedElements", 0, assigned).with(1),
    op("assign", 0, assign),
];

static TEMPLATE_ATTRS: &[Attr] = &[
    rw("htmlFor", template_text, set_template_text).with(0),
    rw("shadowRootMode", template_text, set_template_text).with(1),
    rw("shadowRootSlotAssignment", template_text, set_template_text).with(2),
    rw(
        "shadowRootCustomElementRegistry",
        template_text,
        set_template_text,
    )
    .with(3),
    rw("shadowRootDelegatesFocus", template_flag, set_template_flag).with(4),
    rw("shadowRootSerializable", template_flag, set_template_flag).with(5),
    rw("shadowRootClonable", template_flag, set_template_flag).with(6),
    rw("sanitize", template_text, set_template_text).with(7),
    rw(
        "shadowRootAdoptedStyleSheets",
        template_text,
        set_template_text,
    )
    .with(8),
    rw(
        "shadowRootReferenceTarget",
        |vm, c| {
            let n = this_template(vm, c)?;
            let t = page(vm).dom.attr(n, &REFERENCE_TARGET.into()).cloned();
            Ok(conv::value_or_null(vm, t.as_ref()))
        },
        |vm, c| {
            let n = this_template(vm, c)?;
            let v = c.arg(vm, 0);
            match conv::text_or_null(vm, v)? {
                Some(t) => page(vm).dom.set_attr(n, REFERENCE_TARGET.into(), t),
                None => {
                    page(vm).dom.remove_attr(n, &REFERENCE_TARGET.into());
                }
            }
            crate::changes::settle(vm)?;
            Ok(Value::UNDEFINED)
        },
    ),
];
const REFERENCE_TARGET: &str = "shadowrootreferencetarget";
const TEMPLATE_NAMES: [&str; 9] = [
    "for",
    "shadowrootmode",
    "shadowrootslotassignment",
    "shadowrootcustomelementregistry",
    "shadowrootdelegatesfocus",
    "shadowrootserializable",
    "shadowrootclonable",
    "sanitize",
    "shadowrootadoptedstylesheets",
];

pub fn install(vm: &mut Vm) {
    let html = crate::idl::install(vm, &crate::html::HTML_ELEMENT);
    crate::idl::more_members(vm, html, HTML_ATTRS, &[]);
    let template = crate::idl::install(vm, &crate::html::TEMPLATE);
    crate::idl::more_members(vm, template, TEMPLATE_ATTRS, &[]);
    let element = crate::idl::install(vm, &ELEMENT);
    crate::idl::more_members(vm, element, ELEMENT_ATTRS, ELEMENT_METHODS);
    let root = crate::idl::install(vm, &SHADOW_ROOT);
    crate::idl::more_members(vm, root, ROOT_ATTRS, ROOT_METHODS);
    let slot = crate::idl::install(vm, &crate::html::SLOT);
    crate::idl::more_members(vm, slot, SLOT_ATTRS, SLOT_METHODS);
}

// ---- Shadow roots ----

fn attach(vm: &mut Vm, c: &Call) -> Res<Value> {
    let host = this_element(vm, c)?;
    need(vm, c, 1)?;
    let init = c.arg(vm, 0);
    if !init.is_nullish() && !init.is_object() {
        return Err(vm.type_error("The provided value is not an object."));
    }
    let clonable = conv::member_bool(vm, init, "clonable", false)?;
    let registry = match conv::member(vm, init, "customElementRegistry")? {
        Some(v) => Some(crate::custom::registry_or_null(vm, v)?),
        None => None,
    };
    let delegates_focus = conv::member_bool(vm, init, "delegatesFocus", false)?;
    let Some(mode) = conv::member(vm, init, "mode")? else {
        return Err(vm.type_error("The mode of the shadow root is missing."));
    };
    let open = match &*conv::text(vm, mode)?.to_str() {
        "open" => true,
        "closed" => false,
        _ => return Err(vm.type_error("The mode is neither 'open' nor 'closed'.")),
    };
    let reference_target = match conv::member(vm, init, "referenceTarget")? {
        Some(v) => conv::text_or_null(vm, v)?,
        None => None,
    };
    let serializable = conv::member_bool(vm, init, "serializable", false)?;
    let slots = match conv::member(vm, init, "slotAssignment")? {
        None => SlotAssignment::Named,
        Some(v) => match &*conv::text(vm, v)?.to_str() {
            "named" => SlotAssignment::Named,
            "manual" => SlotAssignment::Manual,
            _ => return Err(vm.type_error("The slot assignment is neither 'named' nor 'manual'.")),
        },
    };
    let dom = &page(vm).dom;
    let of_doc = dom.registry_at(dom.node(host).doc);
    if registry.is_some_and(|r| r != of_doc && dom.is_of_window(r)) {
        return Err(dom_error(
            vm,
            "NotSupportedError",
            "This registry belongs to another document.",
        ));
    }
    let r = page(vm).dom.may_have_shadow(host);
    check(vm, r)?;
    let dom = &mut page(vm).dom;
    let e = dom.element(host).expect("checked");
    let internals = matches!(e.custom, CustomState::Coming | CustomState::Custom);
    if let Some(root) = e.shadow {
        let old = dom.shadow(root).expect("a shadow root");
        if !old.declarative || old.open != open {
            return Err(dom_error(
                vm,
                "NotSupportedError",
                "This element has a shadow tree already.",
            ));
        }
        // What the markup set up is taken over by the script, empty.
        dom.replace_all(root, None);
        if let kobo_dom::Data::Fragment(Some(s)) = &mut dom.node_mut(root).data {
            s.declarative = false;
        }
        crate::changes::settle(vm)?;
        return Ok(wrap(vm, root));
    }
    let root = dom.attach_shadow(Shadow {
        host,
        open,
        delegates_focus,
        slots,
        clonable,
        serializable,
        declarative: false,
        available_to_internals: internals,
        registry: registry.unwrap_or(of_doc),
        keep_no_registry: false,
        reference_target,
        sheets: None,
    });
    let doc = dom.node(host).doc;
    crate::custom::associate(page(vm), registry.unwrap_or(of_doc), doc);
    crate::boxes::slotted(page(vm), root);
    Ok(wrap(vm, root))
}
fn shadow_root(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_element(vm, c)?;
    let dom = &page(vm).dom;
    let root = dom
        .element(n)
        .and_then(|e| e.shadow)
        .filter(|&r| dom.shadow(r).is_some_and(|s| s.open));
    Ok(wrap_or_null(vm, root))
}
fn this_root(vm: &mut Vm, c: &Call) -> Res<NodeId> {
    let n = this_node(vm, c)?;
    if page(vm).dom.shadow(n).is_some() {
        return Ok(n);
    }
    illegal_this(vm)
}
fn root_get(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_root(vm, c)?;
    let s = page(vm).dom.shadow(n).expect("checked");
    let word = match c.data {
        0 if s.open => "open",
        0 => "closed",
        1 => return Ok(Value::bool(s.delegates_focus)),
        2 => return Ok(Value::bool(s.serializable)),
        3 if s.slots == SlotAssignment::Manual => "manual",
        3 => "named",
        4 => return Ok(Value::bool(s.clonable)),
        _ => {
            let host = s.host;
            return Ok(wrap(vm, host));
        }
    };
    Ok(vm.new_str(word))
}

fn reference_target(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_root(vm, c)?;
    let s = page(vm).dom.shadow(n).expect("checked");
    let id = s.reference_target.clone();
    Ok(conv::value_or_null(vm, id.as_ref()))
}
fn set_reference_target(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_root(vm, c)?;
    let v = c.arg(vm, 0);
    let id = conv::text_or_null(vm, v)?;
    page(vm).dom.set_reference_target(n, id);
    crate::internals::look_at_all(vm);
    crate::changes::settle(vm)?;
    Ok(Value::UNDEFINED)
}

// ---- Templates ----

fn this_template(vm: &mut Vm, c: &Call) -> Res<NodeId> {
    let n = this_element(vm, c)?;
    if page(vm).dom.is_html(n, &local_name!("template")) {
        return Ok(n);
    }
    illegal_this(vm)
}
fn template_text(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_template(vm, c)?;
    let name = LocalName::from(TEMPLATE_NAMES[c.data as usize]);
    let t = page(vm).dom.attr(n, &name).cloned().unwrap_or_default();
    let known = |words: [&'static str; 2]| words.into_iter().find(|w| t.eq_ignore_case(w));
    Ok(match c.data {
        1 => conv::str(vm, known(["open", "closed"]).unwrap_or("")),
        2 => conv::str(vm, known(["named", "manual"]).unwrap_or("named")),
        _ => conv::value(vm, &t),
    })
}
fn set_template_text(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_template(vm, c)?;
    let v = c.arg(vm, 0);
    let t = conv::text(vm, v)?;
    let name = LocalName::from(TEMPLATE_NAMES[c.data as usize]);
    page(vm).dom.set_attr(n, name, t);
    crate::changes::settle(vm)?;
    Ok(Value::UNDEFINED)
}
fn template_flag(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_template(vm, c)?;
    let name = LocalName::from(TEMPLATE_NAMES[c.data as usize]);
    Ok(Value::bool(page(vm).dom.has_attr(n, &name)))
}
fn set_template_flag(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_template(vm, c)?;
    let v = c.arg(vm, 0);
    let name = LocalName::from(TEMPLATE_NAMES[c.data as usize]);
    if vm.truthy(v) {
        page(vm).dom.set_attr(n, name, Text::new());
    } else {
        page(vm).dom.remove_attr(n, &name);
    }
    crate::changes::settle(vm)?;
    Ok(Value::UNDEFINED)
}

// ---- Slots ----

fn this_slot(vm: &mut Vm, c: &Call) -> Res<NodeId> {
    let n = this_node(vm, c)?;
    if page(vm).dom.is_slot(n) {
        return Ok(n);
    }
    illegal_this(vm)
}
fn slot_name(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_slot(vm, c)?;
    let t = page(vm).dom.attr(n, &local_name!("name")).cloned();
    Ok(conv::value(vm, &t.unwrap_or_default()))
}
fn set_slot_name(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_slot(vm, c)?;
    let v = c.arg(vm, 0);
    let t = conv::text(vm, v)?;
    page(vm).dom.set_attr(n, local_name!("name"), t);
    crate::changes::settle(vm)?;
    Ok(Value::UNDEFINED)
}
fn assigned(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_slot(vm, c)?;
    let options = c.arg(vm, 0);
    let flatten = conv::member_bool(vm, options, "flatten", false)?;
    let dom = &page(vm).dom;
    let mut list = if flatten {
        dom.flattened_nodes(n)
    } else {
        dom.assigned_nodes(n)
    };
    if c.data == 1 {
        list.retain(|&n| dom.is_element(n));
    }
    let list = list.into_iter().map(|n| wrap(vm, n)).collect();
    Ok(vm.new_array(list).into())
}
fn assign(vm: &mut Vm, c: &Call) -> Res<Value> {
    let slot = this_slot(vm, c)?;
    let mut nodes: Vec<NodeId> = Vec::new();
    for v in c.args(vm) {
        let n = conv::as_node(vm, v).filter(|&n| {
            let dom = &page(vm).dom;
            dom.is_element(n) || dom.is_text(n)
        });
        match n {
            Some(n) if nodes.contains(&n) => {}
            Some(n) => nodes.push(n),
            None => return Err(vm.type_error("Only elements and text can be assigned.")),
        }
    }
    let dom = &mut page(vm).dom;
    // The slots that lose something to this one are told as well.
    let mut touched = vec![slot];
    for n in &nodes {
        if let Some(&s) = dom.manual_slots.get(n) {
            if !touched.contains(&s) {
                touched.push(s);
            }
        }
    }
    let before: Vec<Vec<NodeId>> = touched.iter().map(|&s| dom.assigned_nodes(s)).collect();
    for n in dom.manual_nodes.remove(&slot).unwrap_or_default() {
        dom.manual_slots.remove(&n);
    }
    for &n in &nodes {
        if let Some(old) = dom.manual_slots.insert(n, slot) {
            if let Some(list) = dom.manual_nodes.get_mut(&old) {
                list.retain(|&x| x != n);
            }
        }
    }
    dom.manual_nodes.insert(slot, nodes);
    dom.version += 1;
    let mut changed: Vec<NodeId> = touched
        .into_iter()
        .zip(before)
        .filter(|(s, old)| dom.assigned_nodes(*s) != *old)
        .map(|(s, _)| s)
        .collect();
    dom.sort(&mut changed, |&n| n);
    if !changed.is_empty() {
        let root = dom.root(slot);
        crate::boxes::slotted(page(vm), root);
    }
    for s in changed {
        signal_slot(vm, s);
    }
    Ok(Value::UNDEFINED)
}

/// Finds out which slots now show something else than before, and has them
/// told.
pub fn changed(vm: &mut Vm, changes: &[Change]) {
    if !page(vm).dom.shadows {
        return;
    }
    for c in changes {
        match c {
            Change::Children {
                target,
                added,
                removed,
                ..
            } => children_changed(vm, *target, added, removed),
            Change::Attribute {
                target,
                name,
                ns,
                old,
                new,
            } if ns.is_empty() && *name == local_name!("slot") => {
                let dom = &page(vm).dom;
                let root = dom.parent(*target).and_then(|p| named_root(dom, p));
                let Some(root) = root else { continue };
                let map = dom.slot_map(root);
                let find = |t: &Option<Text>| map.get(t.as_ref().unwrap_or(&Text::new()));
                let (a, b) = (find(old), find(new));
                if a != b {
                    for s in [a, b].into_iter().flatten() {
                        signal_slot(vm, s);
                    }
                }
            }
            _ => {}
        }
    }
    for (root, old) in std::mem::take(&mut page(vm).dom.old_slot_maps) {
        let dom = &page(vm).dom;
        let Some(shadow) = dom.shadow(root) else {
            continue;
        };
        match shadow.slots {
            SlotAssignment::Manual => continue,
            // No script can listen to the slots of a control.
            SlotAssignment::Picker => {
                crate::boxes::slotted(page(vm), root);
                continue;
            }
            SlotAssignment::Named => {}
        }
        let (new, host) = (dom.slot_map(root), shadow.host);
        let mut names: Vec<(&Text, NodeId)> = Vec::new();
        for (name, slot) in &new.order {
            if old.get(name) != Some(*slot) {
                names.push((name, *slot));
            }
        }
        for (name, slot) in &old.order {
            if new.get(name) != Some(*slot) {
                names.push((name, *slot));
            }
        }
        if names.is_empty() {
            continue;
        }
        crate::boxes::slotted(page(vm), root);
        let dom = &page(vm).dom;
        let wanted: std::collections::HashSet<Text> = dom
            .children(host)
            .filter_map(|n| dom.slot_name(n))
            .collect();
        names.retain(|(name, _)| wanted.contains(*name));
        let slots: Vec<NodeId> = names.into_iter().map(|x| x.1).collect();
        for s in slots {
            signal_slot(vm, s);
        }
    }
}
/// The shadow root of a host whose slots go by name.
fn named_root(dom: &Dom, host: NodeId) -> Option<NodeId> {
    let root = dom.element(host)?.shadow?;
    (dom.shadow(root)?.slots == SlotAssignment::Named).then_some(root)
}
fn children_changed(vm: &mut Vm, target: NodeId, added: &[NodeId], removed: &[NodeId]) {
    let dom = &page(vm).dom;
    let mut signal: Vec<NodeId> = Vec::new();
    if let Some(root) = named_root(dom, target) {
        let map = dom.slot_map(root);
        for &n in removed.iter().chain(added) {
            signal.extend(dom.slot_name(n).and_then(|name| map.get(&name)));
        }
    } else if dom.element(target).is_some_and(|e| e.shadow.is_some()) {
        // What was assigned by hand stays so, and only goes missing.
        for n in removed {
            signal.extend(dom.manual_slots.get(n));
        }
    }
    let root = dom.root(target);
    if let Some(shadow) = dom.shadow(root) {
        if dom.is_slot(target) && !dom.is_given(target) {
            signal.push(target);
        }
        if shadow.slots == SlotAssignment::Manual && !dom.manual_nodes.is_empty() {
            for &top in removed.iter().chain(added) {
                for s in std::iter::once(top).chain(dom.descendants(top)) {
                    let shown = dom.manual_nodes.get(&s).is_some_and(|list| {
                        list.iter().any(|&n| dom.parent(n) == Some(shadow.host))
                    });
                    if shown {
                        signal.push(s);
                    }
                }
            }
        }
    }
    for s in signal {
        signal_slot(vm, s);
    }
}
