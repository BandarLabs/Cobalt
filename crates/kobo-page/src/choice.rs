//! `select` and its options.
//!
//! Which option of a single `select` is chosen depends on which options there
//! are and on the order they came in. That is worked out when somebody asks,
//! from what was true when somebody last did, so that filling a list with a
//! thousand options costs nothing until then.

use crate::conv;
use crate::error::dom_error;
use crate::global::this_is;
use crate::html::{HTML_ELEMENT, OPTION, SELECT};
use crate::idl::{illegal_this, need, op, ro, rw, same, Interface, INTERFACE};
use crate::lists::{new_list, special_of, Query, Special, HTML_COLLECTION};
use crate::page::{page, wrap, wrap_or_null, Page, Part};
use kobo_dom::{local_name, ns, Data, Dom, NodeId, Text};
use kobo_js::{Call, Res, Value, Vm};
use std::any::Any;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

#[derive(Clone, Copy)]
struct Opt {
    selected: bool,
    /// Chosen by a script or the reader, so the attribute has no more say.
    dirty: bool,
}
/// What was true of a `select` when somebody last asked.
struct Menu {
    /// The version of the tree this is right for.
    version: u64,
    known: Rc<Vec<NodeId>>,
    chosen: Option<NodeId>,
}
#[derive(Default)]
struct Choices {
    options: HashMap<NodeId, Opt>,
    menus: HashMap<NodeId, Menu>,
}
impl Part for Choices {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn freed(&mut self, gone: &dyn Fn(NodeId) -> bool) {
        self.options.retain(|&n, _| !gone(n));
        self.menus.retain(|&n, _| !gone(n));
        for m in self.menus.values_mut() {
            if m.known.iter().any(|&n| gone(n)) {
                let left = m.known.iter().copied().filter(|&n| !gone(n)).collect();
                m.known = Rc::new(left);
            }
            m.chosen = m.chosen.filter(|&n| !gone(n));
        }
    }
}

fn is_option(dom: &Dom, n: NodeId) -> bool {
    dom.is_html(n, &local_name!("option"))
}
pub fn is_select(dom: &Dom, n: NodeId) -> bool {
    dom.is_html(n, &local_name!("select"))
}
/// Elements that end a list of options for everything inside them.
pub fn closes(dom: &Dom, n: NodeId) -> bool {
    dom.element(n).is_some_and(|e| {
        e.name.ns == ns!(html)
            && matches!(
                &*e.name.local,
                "datalist" | "hr" | "option" | "select" | "selectedcontent"
            )
    })
}
/// The `select` an option is one of.
pub fn select_of(dom: &Dom, option: NodeId) -> Option<NodeId> {
    let mut grouped = false;
    for a in dom.ancestors(option) {
        if is_select(dom, a) {
            return Some(a);
        }
        if closes(dom, a) {
            return None;
        }
        if dom.is_html(a, &local_name!("optgroup")) {
            if grouped {
                return None;
            }
            grouped = true;
        }
    }
    None
}
fn group_of(dom: &Dom, option: NodeId) -> Option<NodeId> {
    dom.ancestors(option)
        .take_while(|&a| !closes(dom, a))
        .find(|&a| dom.is_html(a, &local_name!("optgroup")))
}
pub fn options_of(dom: &Dom, select: NodeId) -> Vec<NodeId> {
    let mut out = Vec::new();
    let mut at = dom.first(select);
    // Within an `optgroup`, and what comes after all that is in it. Whether
    // each one is in there would take long to ask in a deep tree.
    let mut group: Option<Option<NodeId>> = None;
    while let Some(n) = at {
        if group == Some(Some(n)) {
            group = None;
        }
        let nested = dom.is_html(n, &local_name!("optgroup")) && group.is_some();
        if is_option(dom, n) {
            out.push(n);
        }
        if nested || closes(dom, n) {
            at = dom.after(n, select);
            continue;
        }
        if dom.is_html(n, &local_name!("optgroup")) {
            group = Some(dom.after(n, select));
        }
        at = dom.following(n, select);
    }
    out
}
/// Whether several of its options are seen at once.
pub fn is_list(dom: &Dom, select: NodeId) -> bool {
    let rows = dom.attr(select, &local_name!("size"));
    let rows = rows.and_then(crate::number::integer);
    dom.has_attr(select, &local_name!("multiple")) || rows.is_some_and(|r| r > 1.0)
}
pub fn is_disabled(dom: &Dom, option: NodeId) -> bool {
    dom.has_attr(option, &local_name!("disabled"))
        || group_of(dom, option).is_some_and(|g| dom.has_attr(g, &local_name!("disabled")))
}
/// What styles take for disabled in an option or a group of them. They are off
/// together with their control too, as long as they stand in it as they should.
pub fn is_off(dom: &Dom, n: NodeId) -> bool {
    let is_group = dom.is_html(n, &local_name!("optgroup"));
    if dom.has_attr(n, &local_name!("disabled")) || (!is_group && is_disabled(dom, n)) {
        return true;
    }
    let select = match is_group {
        // A group within another one counts for nothing.
        true => dom
            .ancestors(n)
            .find(|&a| closes(dom, a) || dom.is_html(a, &local_name!("optgroup")))
            .filter(|&a| is_select(dom, a)),
        false => select_of(dom, n),
    };
    select.is_some_and(|s| crate::forms::is_disabled(dom, s))
}
fn is_multiple(dom: &Dom, select: NodeId) -> bool {
    dom.has_attr(select, &local_name!("multiple"))
}
/// Shows one line that opens, as opposed to a box with all of them.
fn is_menu(dom: &Dom, select: NodeId) -> bool {
    let size = crate::reflect::unsigned(dom.attr(select, &local_name!("size")), 1.0, 0);
    !is_multiple(dom, select) && size <= 1
}

fn own(p: &Page, n: NodeId) -> Opt {
    let set = p.part_ref::<Choices>().and_then(|c| c.options.get(&n));
    set.copied().unwrap_or_else(|| Opt {
        selected: p.dom.has_attr(n, &local_name!("selected")),
        dirty: false,
    })
}
/// Which of these options came last, alone or in something that was put into
/// the `select`. Of those that came at once it is the last in the tree.
fn last_to_come(dom: &Dom, select: NodeId, came: &[NodeId], options: &[NodeId]) -> Option<NodeId> {
    if came.is_empty() {
        return None;
    }
    let order: HashMap<NodeId, usize> = came.iter().copied().zip(0..).collect();
    let when = |&n: &NodeId| {
        let up = std::iter::once(n).chain(dom.ancestors(n));
        let up = up.take_while(|&a| a != select);
        up.filter_map(|a| order.get(&a).copied()).max()
    };
    let all = options.iter().filter_map(|n| Some((when(n)?, *n)));
    all.fold(None, |last: Option<(usize, NodeId)>, x| match last {
        Some(l) if l.0 > x.0 => Some(l),
        _ => Some(x),
    })
    .map(|x| x.1)
}
/// The option a single `select` stands at, worked out anew.
fn choose(p: &Page, select: NodeId, options: &[NodeId]) -> Option<NodeId> {
    let menu = p.part_ref::<Choices>().and_then(|c| c.menus.get(&select));
    let (known, chosen): (&[NodeId], _) = match menu {
        Some(m) => (&m.known, m.chosen),
        None => (&[], None),
    };
    let same = menu.is_some() && known == options;
    let known_ones: std::cell::OnceCell<HashSet<NodeId>> = Default::default();
    let is_new = |n: &NodeId| {
        !known_ones
            .get_or_init(|| known.iter().copied().collect())
            .contains(n)
    };
    let selected: Vec<NodeId> = options
        .iter()
        .copied()
        .filter(|&n| own(p, n).selected)
        .collect();
    let came = p.dom.arrivals(select);
    let newest = if selected.len() < 2 {
        None
    } else if let Some(n) = last_to_come(&p.dom, select, came, &selected) {
        Some(n)
    } else if same {
        None
    } else if menu.is_none() && selected.iter().any(|&n| own(p, n).dirty) {
        // What a script has chosen counts more than what the page says.
        let scripted = |n: &&NodeId| own(p, **n).dirty;
        selected.iter().rev().find(scripted).copied()
    } else {
        selected.iter().rev().find(|n| is_new(n)).copied()
    };
    newest
        .or(chosen.filter(|n| selected.contains(n)))
        .or(selected.last().copied())
        .or_else(|| {
            // Emptied by a script, it stays empty until its options change.
            if same || !is_menu(&p.dom, select) {
                return None;
            }
            options.iter().copied().find(|&n| !is_disabled(&p.dom, n))
        })
}
/// Brings what is known about a `select` up to date, and gives its options.
fn settle(p: &mut Page, select: NodeId) -> Rc<Vec<NodeId>> {
    let version = p.dom.version;
    if let Some(m) = p.part::<Choices>().menus.get(&select) {
        if m.version == version {
            return m.known.clone();
        }
    }
    let options = options_of(&p.dom, select);
    let chosen = if is_multiple(&p.dom, select) {
        None
    } else {
        let chosen = choose(p, select, &options);
        for &n in &options {
            let was = own(p, n);
            let is = chosen == Some(n);
            if was.selected != is {
                p.part::<Choices>().options.insert(
                    n,
                    Opt {
                        selected: is,
                        ..was
                    },
                );
            }
        }
        chosen
    };
    p.dom.forget_arrivals(select);
    let known = Rc::new(options);
    p.part::<Choices>().menus.insert(
        select,
        Menu {
            version,
            known: known.clone(),
            chosen,
        },
    );
    known
}
/// Whether an option is chosen, for those that can only look. Correct at any
/// time, and quick once [`settle`] has been here since the last change.
pub fn is_selected(p: &Page, option: NodeId) -> bool {
    let Some(select) = select_of(&p.dom, option) else {
        return own(p, option).selected;
    };
    if is_multiple(&p.dom, select) {
        return own(p, option).selected;
    }
    let menu = p.part_ref::<Choices>().and_then(|c| c.menus.get(&select));
    if menu.is_some_and(|m| m.version == p.dom.version) {
        return own(p, option).selected;
    }
    let work = || choose(p, select, &options_of(&p.dom, select));
    crate::memo::ask(p, |m| &mut m.chosen, select, work) == Some(option)
}
pub fn chosen(p: &mut Page, select: NodeId) -> Vec<NodeId> {
    let all = settle(p, select);
    all.iter()
        .copied()
        .filter(|&n| own(p, n).selected)
        .collect()
}

/// Chooses this option or none, as a script does.
fn choose_only(p: &mut Page, select: NodeId, option: Option<NodeId>) {
    let all = settle(p, select);
    let c = p.part::<Choices>();
    for &n in all.iter() {
        if option != Some(n) {
            c.options
                .entry(n)
                .and_modify(|o| o.selected = false)
                .or_insert(Opt {
                    selected: false,
                    dirty: false,
                });
        }
    }
    if let Some(n) = option {
        let new = Opt {
            selected: true,
            dirty: true,
        };
        c.options.insert(n, new);
    }
    moved(p, select, option);
}
/// The tree is as it was, but questions about it have new answers.
fn moved(p: &mut Page, select: NodeId, chosen: Option<NodeId>) {
    crate::forms::turned(p);
    let version = p.dom.version;
    if let Some(m) = p.part::<Choices>().menus.get_mut(&select) {
        m.version = version;
        m.chosen = chosen;
    }
    crate::boxes::refilled(p, select);
}
fn set_selected(p: &mut Page, option: NodeId, on: bool) {
    let new = Opt {
        selected: on,
        dirty: true,
    };
    let Some(select) = select_of(&p.dom, option) else {
        p.part::<Choices>().options.insert(option, new);
        crate::forms::turned(p);
        return;
    };
    if is_multiple(&p.dom, select) {
        settle(p, select);
        p.part::<Choices>().options.insert(option, new);
        moved(p, select, None);
    } else if on {
        choose_only(p, select, Some(option));
    } else {
        settle(p, select);
        p.part::<Choices>().options.insert(option, new);
        start_over(p, select);
    }
}
/// Takes a `select` as if it had never been asked about.
fn start_over(p: &mut Page, select: NodeId) {
    p.part::<Choices>().menus.remove(&select);
    crate::forms::turned(p);
    crate::boxes::refilled(p, select);
}
/// What a person does to an option: chooses it, or switches it in a list of
/// many. False when that changes nothing.
pub fn pick(p: &mut Page, select: NodeId, option: NodeId) -> bool {
    if is_multiple(&p.dom, select) {
        let on = !own(p, option).selected;
        set_selected(p, option, on);
        return true;
    }
    if is_selected(p, option) {
        return false;
    }
    choose_only(p, select, Some(option));
    true
}
/// Chooses this one and no other, as a click in a list does. From then on it is
/// what somebody chose, also when it was chosen before. False when that is so.
pub fn pick_alone(p: &mut Page, select: NodeId, option: NodeId) -> bool {
    let before = chosen(p, select);
    choose_only(p, select, Some(option));
    before != [option]
}
/// Takes back what was chosen in a list, by the person who chose it.
pub fn unpick(p: &mut Page, select: NodeId) {
    choose_only(p, select, None);
}
pub fn reset(p: &mut Page, select: NodeId) {
    for n in options_of(&p.dom, select) {
        p.part::<Choices>().options.remove(&n);
    }
    start_over(p, select);
}

// ---- When something changes ----

pub fn selected_changed(p: &mut Page, option: NodeId, on: bool) {
    let was = p.part::<Choices>().options.get(&option).copied();
    if was.is_some_and(|o| o.dirty) {
        return;
    }
    let select = select_of(&p.dom, option);
    if let Some(s) = select {
        // Before the attribute counts, so that this one is the newest.
        settle(p, s);
    }
    let new = Opt {
        selected: on,
        dirty: false,
    };
    p.part::<Choices>().options.insert(option, new);
    let Some(s) = select.filter(|&s| !is_multiple(&p.dom, s)) else {
        return;
    };
    if on {
        choose_only(p, s, Some(option));
        p.part::<Choices>().options.insert(option, new);
    } else {
        start_over(p, s);
    }
}
/// `multiple` or `size` changed; `one_now` when it was the former and is gone.
pub fn kind_changed(p: &mut Page, select: NodeId, one_now: bool) {
    let known = p.part::<Choices>().menus.remove(&select).is_some();
    if !known && !one_now {
        return;
    }
    crate::forms::turned(p);
    if is_multiple(&p.dom, select) {
        return;
    }
    // Of several, the first stays.
    let all = options_of(&p.dom, select).into_iter();
    let mut chosen = all.filter(|&n| own(p, n).selected).collect::<Vec<_>>();
    if chosen.len() > 1 {
        for n in chosen.drain(1..) {
            let was = own(p, n);
            let new = Opt {
                selected: false,
                ..was
            };
            p.part::<Choices>().options.insert(n, new);
        }
    }
}
/// An option, or a group of them, can be chosen now that could not before.
pub fn enabled(p: &mut Page, n: NodeId) {
    let dom = &p.dom;
    if !is_option(dom, n) && !dom.is_html(n, &local_name!("optgroup")) {
        return;
    }
    let above = dom.ancestors(n).find(|&a| is_select(dom, a));
    let Some(s) = above else {
        return;
    };
    let menu = p.part_ref::<Choices>().and_then(|c| c.menus.get(&s));
    if menu.is_some_and(|m| m.chosen.is_none()) && is_menu(&p.dom, s) {
        start_over(p, s);
    }
}
pub fn cloned(p: &mut Page, from: NodeId, to: NodeId) {
    if is_option(&p.dom, from) {
        // A `select` that has not been asked yet has to be, or the copy would
        // begin with less than the original shows.
        if let Some(s) = select_of(&p.dom, from) {
            settle(p, s);
        }
        let c = p.part::<Choices>();
        if let Some(&o) = c.options.get(&from) {
            c.options.insert(to, o);
        }
    }
}

// ---- option ----

/// What an option reads as, white space tidied and scripts left out.
pub fn option_text(dom: &Dom, option: NodeId) -> Text {
    let mut all = Text::new();
    let mut at = dom.first(option);
    while let Some(n) = at {
        let unread = dom.element(n).is_some_and(|e| match &*e.name.local {
            "script" => e.name.ns == ns!(html) || e.name.ns == ns!(svg),
            "img" => e.name.ns == ns!(html),
            _ => false,
        });
        if unread {
            at = dom.after(n, option);
            continue;
        }
        if let Data::Text(t) | Data::CData(t) = &dom.node(n).data {
            all.push(t);
        }
        at = dom.following(n, option);
    }
    collapse(&all)
}
/// Every run of white space as one space, and none at the ends.
pub fn collapse(t: &Text) -> Text {
    let mut out = Text::new();
    for w in t.words() {
        if !out.is_empty() {
            out.push_str(" ");
        }
        out.push(&w);
    }
    out
}
pub fn value_of(dom: &Dom, option: NodeId) -> Text {
    match dom.attr(option, &local_name!("value")) {
        Some(t) => t.clone(),
        None => option_text(dom, option),
    }
}
pub fn option_value(vm: &mut Vm, n: NodeId) -> Res<Value> {
    let t = value_of(&page(vm).dom, n);
    Ok(conv::value(vm, &t))
}
pub fn label_of(dom: &Dom, option: NodeId) -> Text {
    let own = dom.attr(option, &local_name!("label"));
    match own.filter(|t| !t.is_empty()) {
        Some(t) => t.clone(),
        None => option_text(dom, option),
    }
}
/// What scripts read is the attribute, also where it is empty.
pub fn option_label(vm: &mut Vm, n: NodeId) -> Res<Value> {
    let dom = &page(vm).dom;
    let own = dom.attr(n, &local_name!("label")).cloned();
    let t = own.unwrap_or_else(|| option_text(dom, n));
    Ok(conv::value(vm, &t))
}
/// `new Option(text, value, defaultSelected, selected)`
pub fn make_option(vm: &mut Vm, c: &Call) -> Res<Value> {
    if !c.is_construct() {
        return Err(vm.type_error("Constructor Option requires 'new'"));
    }
    let (t, v, d, s) = (c.arg(vm, 0), c.arg(vm, 1), c.arg(vm, 2), c.arg(vm, 3));
    let text = if t.is_undefined() {
        Text::new()
    } else {
        conv::text(vm, t)?
    };
    let value = if v.is_undefined() {
        None
    } else {
        Some(conv::text(vm, v)?)
    };
    let (default, on) = (vm.truthy(d), vm.truthy(s));
    let p = page(vm);
    let doc = p.doc();
    let n = p.dom.make_element(doc, kobo_dom::tree::html_name("option"));
    if !text.is_empty() {
        let t = p.dom.make_text(doc, text);
        p.dom.append(t, n);
    }
    if let Some(v) = value {
        p.dom.set_attr(n, local_name!("value"), v);
    }
    if default {
        p.dom.set_attr(n, local_name!("selected"), Text::new());
    }
    let new = Opt {
        selected: on,
        dirty: false,
    };
    crate::changes::settle(vm)?;
    page(vm).part::<Choices>().options.insert(n, new);
    crate::global::made(vm, c, &OPTION, n)
}

// ---- select ----

pub static OPTIONS_COLLECTION: Interface = Interface {
    name: "HTMLOptionsCollection",
    parent: Some(&HTML_COLLECTION),
    attrs: &[
        rw("length", length, set_length),
        rw("selectedIndex", index, set_index),
    ],
    methods: &[op("add", 1, add), op("remove", 1, remove)],
    ..INTERFACE
};
static OPTIONS: Special = Special {
    items: |p, n| options_of(&p.dom, n),
    named: None,
    set: Some(set_item),
};

pub fn install(vm: &mut Vm) {
    crate::idl::install(vm, &OPTIONS_COLLECTION);
    let proto = crate::idl::install(vm, &OPTION);
    crate::idl::members(
        vm,
        proto,
        &[
            rw(
                "selected",
                |vm, c| {
                    let n = this_is(vm, c, &OPTION)?;
                    let p = page(vm);
                    if let Some(s) = select_of(&p.dom, n) {
                        settle(p, s);
                    }
                    Ok(Value::bool(is_selected(p, n)))
                },
                |vm, c| {
                    let n = this_is(vm, c, &OPTION)?;
                    let v = c.arg(vm, 0);
                    let on = vm.truthy(v);
                    set_selected(page(vm), n, on);
                    crate::selected::option_chosen(vm, n)?;
                    Ok(Value::UNDEFINED)
                },
            ),
            rw(
                "text",
                |vm, c| {
                    let n = this_is(vm, c, &OPTION)?;
                    let t = option_text(&page(vm).dom, n);
                    Ok(conv::value(vm, &t))
                },
                |vm, c| {
                    let n = this_is(vm, c, &OPTION)?;
                    let v = c.arg(vm, 0);
                    let t = conv::text(vm, v)?;
                    page(vm).dom.set_text(n, t);
                    crate::changes::settle(vm)?;
                    Ok(Value::UNDEFINED)
                },
            ),
            ro("index", |vm, c| {
                let n = this_is(vm, c, &OPTION)?;
                let p = page(vm);
                let i =
                    select_of(&p.dom, n).and_then(|s| settle(p, s).iter().position(|&x| x == n));
                Ok(Value::from_usize(i.unwrap_or(0)))
            }),
        ],
        &[],
    );
    crate::global::factory(vm, "Option", 0, make_option, &OPTION);
    let proto = crate::idl::install(vm, &SELECT);
    crate::idl::members(
        vm,
        proto,
        &[
            ro("type", |vm, c| {
                let n = this_is(vm, c, &SELECT)?;
                let many = is_multiple(&page(vm).dom, n);
                Ok(vm.new_str(if many {
                    "select-multiple"
                } else {
                    "select-one"
                }))
            }),
            ro("options", |vm, c| {
                let n = this_is(vm, c, &SELECT)?;
                let (Some(o), slot) = (c.this.as_object(), page(vm).slots.options) else {
                    return illegal_this(vm);
                };
                same(vm, o, slot, |vm| {
                    Ok(new_list(
                        vm,
                        &OPTIONS_COLLECTION,
                        Query::Special(n, &OPTIONS),
                    ))
                })
            }),
            ro("selectedOptions", |vm, c| {
                let n = this_is(vm, c, &SELECT)?;
                let (Some(o), slot) = (c.this.as_object(), page(vm).slots.slot_a) else {
                    return illegal_this(vm);
                };
                same(vm, o, slot, |vm| {
                    let find = |p: &Page, n: NodeId| {
                        let mut all = options_of(&p.dom, n);
                        if is_multiple(&p.dom, n) {
                            all.retain(|&n| own(p, n).selected);
                            return all;
                        }
                        choose(p, n, &all).into_iter().collect()
                    };
                    Ok(new_list(
                        vm,
                        &HTML_COLLECTION,
                        Query::Other(n, Rc::new(find)),
                    ))
                })
            }),
            rw("length", length, set_length),
            rw("selectedIndex", index, set_index),
            rw("value", value, set_value),
        ],
        &[
            op("item", 1, |vm, c| {
                let n = owner(vm, c)?;
                need(vm, c, 1)?;
                let i = c.arg(vm, 0);
                let i = vm.to_uint32(i)?;
                let found = item(page(vm), n, i);
                Ok(wrap_or_null(vm, found))
            }),
            op("namedItem", 1, |vm, c| {
                let n = owner(vm, c)?;
                need(vm, c, 1)?;
                let v = c.arg(vm, 0);
                let name = conv::text(vm, v)?;
                let p = page(vm);
                let all = settle(p, n);
                let found = crate::lists::by_name(&p.dom, &all, &name);
                Ok(wrap_or_null(vm, found))
            }),
            op("add", 1, add),
            // Without a number it is the `remove` of every element.
            op("remove", 0, |vm, c| {
                if c.argc == 0 {
                    let n = owner(vm, c)?;
                    page(vm).dom.remove(n);
                    crate::changes::settle(vm)?;
                    return Ok(Value::UNDEFINED);
                }
                remove(vm, c)
            }),
            op("showPicker", 0, crate::forms::show_picker_op),
        ],
    );
}
/// The `select` that a member of it or of its `options` is for.
fn owner(vm: &mut Vm, c: &Call) -> Res<NodeId> {
    if let Some((n, _)) = special_of(vm, c.this) {
        if is_select(&page(vm).dom, n) {
            return Ok(n);
        }
    }
    this_is(vm, c, &SELECT)
}
pub fn item(p: &mut Page, select: NodeId, i: u32) -> Option<NodeId> {
    settle(p, select).get(i as usize).copied()
}
pub fn count(p: &mut Page, select: NodeId) -> usize {
    settle(p, select).len()
}
fn length(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = owner(vm, c)?;
    Ok(Value::from_usize(count(page(vm), n)))
}
fn set_length(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = owner(vm, c)?;
    let v = c.arg(vm, 0);
    let want = conv::unsigned_long(vm, v)?;
    resize(vm, n, want)?;
    Ok(Value::UNDEFINED)
}
fn resize(vm: &mut Vm, select: NodeId, want: u32) -> Res<()> {
    let p = page(vm);
    let all = settle(p, select);
    let have = all.len() as u32;
    // A page that asks for millions of options does not mean it.
    if want > have && want <= 100_000 {
        let doc = p.dom.node(select).doc;
        for _ in have..want {
            // A single setter can grow the whole menu between script budget checks.
            if p.dom.is_full() {
                p.dom.cut_short();
                break;
            }
            let n = p.dom.make_element(doc, kobo_dom::tree::html_name("option"));
            p.dom.append(n, select);
        }
    }
    if want < have {
        for &n in &all[want as usize..] {
            p.dom.remove(n);
        }
    }
    crate::changes::settle(vm)
}
fn index(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = owner(vm, c)?;
    let p = page(vm);
    let all = settle(p, n);
    let i = all.iter().position(|&n| own(p, n).selected);
    Ok(Value::int(i.map_or(-1, |i| i as i32)))
}
fn set_index(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = owner(vm, c)?;
    let v = c.arg(vm, 0);
    let i = conv::long(vm, v)?;
    let p = page(vm);
    let found = u32::try_from(i).ok().and_then(|i| item(p, n, i));
    choose_only(p, n, found);
    crate::selected::chosen(vm, n)?;
    Ok(Value::UNDEFINED)
}
pub fn value_of_select(p: &mut Page, select: NodeId) -> Text {
    let all = settle(p, select);
    let first = all.iter().copied().find(|&n| own(p, n).selected);
    first.map(|n| value_of(&p.dom, n)).unwrap_or_default()
}
fn value(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_is(vm, c, &SELECT)?;
    let t = value_of_select(page(vm), n);
    Ok(conv::value(vm, &t))
}
fn set_value(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_is(vm, c, &SELECT)?;
    let v = c.arg(vm, 0);
    let t = conv::text(vm, v)?;
    let p = page(vm);
    let all = settle(p, n);
    let found = all.iter().copied().find(|&n| value_of(&p.dom, n) == t);
    choose_only(p, n, found);
    crate::selected::chosen(vm, n)?;
    Ok(Value::UNDEFINED)
}
fn add(vm: &mut Vm, c: &Call) -> Res<Value> {
    let select = owner(vm, c)?;
    need(vm, c, 1)?;
    let (v, before) = (c.arg(vm, 0), c.arg(vm, 1));
    let new = conv::as_node(vm, v).filter(|&n| {
        let dom = &page(vm).dom;
        is_option(dom, n) || dom.is_html(n, &local_name!("optgroup"))
    });
    let Some(new) = new else {
        return Err(vm.type_error("Only an option or a group of options can be added."));
    };
    let is_element = conv::as_node(vm, before)
        .filter(|&n| crate::reflect::is_a(&page(vm).dom, n, &HTML_ELEMENT));
    let at = match is_element {
        Some(n) => Some(n),
        None if before.is_nullish() => None,
        None => {
            let i = conv::long(vm, before)?;
            u32::try_from(i)
                .ok()
                .and_then(|i| item(page(vm), select, i))
        }
    };
    let dom = &page(vm).dom;
    if dom.contains(new, select) {
        return Err(dom_error(
            vm,
            "HierarchyRequestError",
            "An element cannot go into itself.",
        ));
    }
    if at.is_some_and(|a| a == select || !dom.contains(select, a)) {
        return Err(dom_error(
            vm,
            "NotFoundError",
            "The place to add it at is not in here.",
        ));
    }
    if at == Some(new) {
        return Ok(Value::UNDEFINED);
    }
    let parent = at.and_then(|a| dom.parent(a)).unwrap_or(select);
    insert(vm, new, parent, at)?;
    Ok(Value::UNDEFINED)
}
fn insert(vm: &mut Vm, n: NodeId, parent: NodeId, before: Option<NodeId>) -> Res<()> {
    let p = page(vm);
    if let Err(e) = p.dom.check_insert(n, parent, before) {
        return Err(dom_error(vm, e.0, e.1));
    }
    page(vm).dom.insert(n, parent, before);
    crate::changes::settle(vm)
}
fn remove(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = owner(vm, c)?;
    need(vm, c, 1)?;
    let v = c.arg(vm, 0);
    let i = conv::long(vm, v)?;
    let found = u32::try_from(i).ok().and_then(|i| item(page(vm), n, i));
    if let Some(o) = found {
        page(vm).dom.remove(o);
        crate::changes::settle(vm)?;
    }
    Ok(Value::UNDEFINED)
}
/// `select[index] = option`
pub fn set_item(vm: &mut Vm, select: NodeId, i: u32, v: Value) -> Res<()> {
    if v.is_nullish() {
        if let Some(o) = item(page(vm), select, i) {
            page(vm).dom.remove(o);
            crate::changes::settle(vm)?;
        }
        return Ok(());
    }
    let option = conv::as_node(vm, v).filter(|&n| is_option(&page(vm).dom, n));
    let Some(new) = option else {
        return Err(vm.type_error("Only an option can be put here."));
    };
    let have = count(page(vm), select) as u32;
    if i > have {
        resize(vm, select, i)?;
    }
    let Some(old) = item(page(vm), select, i) else {
        return insert(vm, new, select, None);
    };
    if old == new {
        return Ok(());
    }
    let p = page(vm);
    let parent = p.dom.parent(old).unwrap_or(select);
    if let Err(e) = p.dom.check_replace(new, parent, old) {
        return Err(dom_error(vm, e.0, e.1));
    }
    page(vm).dom.replace(new, old);
    crate::changes::settle(vm)
}
pub fn option_at(vm: &mut Vm, select: NodeId, i: u32) -> Option<Value> {
    let n = item(page(vm), select, i)?;
    Some(wrap(vm, n))
}

/// For `required`: whether nothing has been chosen that counts.
pub fn is_missing(p: &Page, select: NodeId) -> bool {
    let all = options_of(&p.dom, select);
    let chosen: Vec<NodeId> = if is_multiple(&p.dom, select) {
        all.iter()
            .copied()
            .filter(|&n| own(p, n).selected)
            .collect()
    } else {
        choose(p, select, &all).into_iter().collect()
    };
    // The first option of a menu may only be there to say what to choose.
    let label = all.first().copied().filter(|&n| {
        is_menu(&p.dom, select) && group_of(&p.dom, n).is_none() && value_of(&p.dom, n).is_empty()
    });
    chosen.iter().all(|&n| Some(n) == label)
}
