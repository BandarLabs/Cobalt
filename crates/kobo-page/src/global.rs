//! What every HTML element has beyond its plain attributes.

use crate::conv::{self, this_element};
use crate::error::dom_error;
use crate::html::*;
use crate::idl::{illegal_this, ro, rw, same, Interface, INTERFACE};
use crate::number;
use crate::page::{page, Page, Part};
use crate::reflect::{is_a, put};
use kobo_dom::{local_name, ns, Data, Dom, LocalName, NodeId, Text};
use kobo_js::atom::Atom;
use kobo_js::data::Kind;
use kobo_js::shape::attr;
use kobo_js::{Call, HostClass, Obj, Prop, Res, Value, Vm};
use std::any::Any;
use std::collections::HashMap;

pub static DOM_STRING_MAP: Interface = Interface {
    name: "DOMStringMap",
    ..INTERFACE
};

/// The class of `dataset` objects; the number is the element's.
#[derive(Default)]
struct Global {
    dataset: u16,
    /// What `nonce` says. It is kept out of the attribute, where a style sheet
    /// could read it.
    nonces: HashMap<NodeId, Text>,
    /// Those whose attribute has just been emptied and keep what it said.
    hiding: Vec<NodeId>,
}
impl Part for Global {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn freed(&mut self, gone: &dyn Fn(NodeId) -> bool) {
        self.nonces.retain(|&n, _| !gone(n));
        self.hiding.retain(|&n| !gone(n));
    }
}

pub fn install(vm: &mut Vm) {
    crate::idl::install(vm, &DOM_STRING_MAP);
    let class = page(vm).claim_class("dataset");
    page(vm).part::<Global>().dataset = class;
    crate::lists::set_class(
        vm,
        class,
        HostClass {
            behind: false,
            item: None,
            get: data_get,
            set: Some(data_set),
            delete: Some(data_delete),
            keys: Some(data_keys),
        },
    );
    let html = crate::idl::install(vm, &HTML_ELEMENT);
    crate::idl::members(
        vm,
        html,
        &[
            rw("translate", translate, set_translate),
            rw("hidden", hidden, set_hidden),
            ro("accessKeyLabel", |vm, c| {
                let n = html_this(vm, c)?;
                let key = page(vm).dom.attr(n, &local_name!("accesskey"));
                let key = key.map(kobo_dom::Text::to_str).unwrap_or_default();
                let mut letters = key.chars();
                let label = match (letters.next(), letters.next()) {
                    (Some(c), None) if !c.is_whitespace() => {
                        format!("Alt+Shift+{}", c.to_uppercase())
                    }
                    _ => String::new(),
                };
                Ok(vm.new_str(&label))
            }),
            rw("draggable", draggable, set_true_false).with(0),
            rw("spellcheck", spellcheck, set_true_false).with(1),
            rw("autocorrect", autocorrect, set_autocorrect),
            rw("contentEditable", editable, set_editable),
            ro("isContentEditable", |vm, c| {
                let n = html_this(vm, c)?;
                Ok(Value::bool(
                    crate::focus::editing_host(page(vm), n).is_some(),
                ))
            }),
            rw(
                "innerText",
                crate::rendered::inner_text,
                crate::rendered::set_inner_text,
            ),
            rw(
                "outerText",
                crate::rendered::inner_text,
                crate::rendered::set_outer_text,
            ),
        ],
        &[],
    );
    for i in [&HTML_ELEMENT, &SVG_ELEMENT, &MATHML_ELEMENT] {
        let proto = crate::idl::install(vm, i);
        crate::idl::members(
            vm,
            proto,
            &[ro("dataset", dataset), rw("nonce", nonce, set_nonce)],
            &[],
        );
    }
}
/// The element a member of `HTMLElement` was used on.
pub fn html_this(vm: &mut Vm, c: &Call) -> Res<NodeId> {
    let n = this_element(vm, c)?;
    if is_a(&page(vm).dom, n, &HTML_ELEMENT) {
        return Ok(n);
    }
    illegal_this(vm)
}
/// The element a member of this interface was used on.
pub fn this_is(vm: &mut Vm, c: &Call, i: &'static Interface) -> Res<NodeId> {
    let n = this_element(vm, c)?;
    if is_a(&page(vm).dom, n, i) {
        return Ok(n);
    }
    illegal_this(vm)
}

// ---- dataset ----

fn dataset(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_element(vm, c)?;
    let (Some(o), slot) = (c.this.as_object(), page(vm).slots.dataset) else {
        return illegal_this(vm);
    };
    same(vm, o, slot, |vm| {
        let proto = crate::idl::install(vm, &DOM_STRING_MAP);
        let class = page(vm).part::<Global>().dataset;
        let map = vm.new_with(proto, Kind::Page { class, id: n.raw() });
        vm.root(map.into());
        crate::element::keep(vm, map, c.this);
        Ok(map.into())
    })
}
/// `fooBar` as `data-foo-bar`. `None` when a dash stands before a small letter,
/// because reading it back would not give the same name.
fn data_name(key: &str) -> Option<String> {
    let mut out = String::from("data-");
    let mut chars = key.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '-' && chars.peek().is_some_and(char::is_ascii_lowercase) {
            return None;
        }
        if c.is_ascii_uppercase() {
            out.push('-');
        }
        out.push(c.to_ascii_lowercase());
    }
    Some(out)
}
fn data_key(attr: &str) -> Option<String> {
    let rest = attr.strip_prefix("data-")?;
    if rest.contains(|c: char| c.is_ascii_uppercase()) {
        return None;
    }
    let mut out = String::new();
    let mut chars = rest.chars().peekable();
    while let Some(c) = chars.next() {
        match chars.next_if(|x| c == '-' && x.is_ascii_lowercase()) {
            Some(x) => out.push(x.to_ascii_uppercase()),
            None => out.push(c),
        }
    }
    Some(out)
}
fn element_of(id: u32) -> NodeId {
    NodeId::from_raw(id).expect("made from an element")
}
fn data_attr(vm: &mut Vm, key: Atom) -> Option<LocalName> {
    if key.is_symbol() {
        return None;
    }
    let name = vm.heap.atoms.text(key);
    data_name(&name).map(LocalName::from)
}
fn data_get(vm: &mut Vm, _: Obj, id: u32, key: Atom) -> Res<Option<Prop>> {
    let Some(name) = data_attr(vm, key) else {
        return Ok(None);
    };
    let t = page(vm).dom.attr(element_of(id), &name).cloned();
    Ok(t.map(|t| Prop::data(conv::value(vm, &t), attr::ALL)))
}
fn data_set(vm: &mut Vm, _: Obj, id: u32, key: Atom, v: Value) -> Res<Option<bool>> {
    if key.is_symbol() {
        return Ok(None);
    }
    let t = conv::text(vm, v)?;
    let Some(name) = data_attr(vm, key) else {
        return Err(dom_error(
            vm,
            "SyntaxError",
            "A dash cannot stand before a small letter here.",
        ));
    };
    if !crate::element::good_attr_name(&name) {
        return Err(dom_error(
            vm,
            "InvalidCharacterError",
            "This cannot be the name of an attribute.",
        ));
    }
    put(vm, element_of(id), &name, Some(t))?;
    Ok(Some(true))
}
fn data_delete(vm: &mut Vm, _: Obj, id: u32, key: Atom) -> Res<Option<bool>> {
    let Some(name) = data_attr(vm, key) else {
        return Ok(None);
    };
    let n = element_of(id);
    if !page(vm).dom.has_attr(n, &name) {
        return Ok(None);
    }
    put(vm, n, &name, None)?;
    Ok(Some(true))
}
fn data_keys(vm: &mut Vm, _: Obj, id: u32) -> Vec<Atom> {
    let keys: Vec<String> = page(vm)
        .dom
        .element(element_of(id))
        .map(|e| {
            e.attrs
                .iter()
                .filter(|a| a.name.ns == ns!())
                .filter_map(|a| data_key(&a.name.local))
                .collect()
        })
        .unwrap_or_default();
    keys.iter().map(|k| vm.intern(k)).collect()
}

// ---- nonce ----

/// What `nonce` says of an element.
pub fn nonce_of(p: &mut Page, n: NodeId) -> String {
    let own = p.part::<Global>().nonces.get(&n).cloned();
    let t = own.or_else(|| p.dom.attr(n, &local_name!("nonce")).cloned());
    t.map_or_else(String::new, |t| t.to_str())
}
fn nonce(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_element(vm, c)?;
    let p = page(vm);
    let own = p.part::<Global>().nonces.get(&n).cloned();
    let t = own.or_else(|| p.dom.attr(n, &local_name!("nonce")).cloned());
    Ok(conv::value(vm, &t.unwrap_or_default()))
}
fn set_nonce(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_element(vm, c)?;
    let v = c.arg(vm, 0);
    let t = conv::text(vm, v)?;
    page(vm).part::<Global>().nonces.insert(n, t);
    Ok(Value::UNDEFINED)
}

/// Empties the `nonce` attribute of an element that came into a page whose
/// server has sent rules. What it said is left to scripts, which a style sheet
/// that somebody has smuggled in is not.
pub fn hide_nonce(vm: &mut Vm, n: NodeId) {
    let p = page(vm);
    let name = local_name!("nonce");
    let Some(t) = p.dom.attr(n, &name).filter(|t| !t.is_empty()).cloned() else {
        return;
    };
    let doc = p.dom.node(n).doc;
    if !crate::csp::is_sent_with_rules(p, doc) {
        return;
    }
    let own = p.part::<Global>();
    own.nonces.entry(n).or_insert(t);
    own.hiding.push(n);
    p.dom.set_attr(n, name, Text::new());
}
/// Something about an attribute of any element that is not plain reflection.
pub fn attribute_changed(vm: &mut Vm, n: NodeId, name: &LocalName) {
    if *name == local_name!("nonce") {
        let own = page(vm).part::<Global>();
        match own.hiding.iter().position(|&h| h == n) {
            Some(i) => _ = own.hiding.swap_remove(i),
            None => _ = own.nonces.remove(&n),
        }
    }
}
pub fn cloned(p: &mut Page, from: NodeId, to: NodeId) {
    let nonces = &mut p.part::<Global>().nonces;
    if let Some(t) = nonces.get(&from).cloned() {
        nonces.insert(to, t);
    }
}

// ---- Words that hold for what is inside too ----

fn html_attr<'a>(dom: &'a Dom, n: NodeId, name: &LocalName) -> Option<&'a Text> {
    dom.element(n).filter(|e| e.name.ns == ns!(html))?;
    dom.attr(n, name)
}
/// The nearest answer going up from an element.
fn nearest<T>(dom: &Dom, n: NodeId, own: impl Fn(NodeId) -> Option<T>) -> Option<T> {
    std::iter::successors(Some(n), |&n| dom.composed_parent(n)).find_map(own)
}
fn translate(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = html_this(vm, c)?;
    let dom = &page(vm).dom;
    // It is not asked of the host of what is in a shadow tree.
    let mut way = std::iter::successors(Some(n), |&n| dom.parent_element(n));
    let yes = way.find_map(|n| {
        let t = html_attr(dom, n, &local_name!("translate"))?;
        if t.is_empty() || t.eq_ignore_case("yes") {
            Some(true)
        } else {
            t.eq_ignore_case("no").then_some(false)
        }
    });
    Ok(Value::bool(yes.unwrap_or(true)))
}
fn set_translate(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = html_this(vm, c)?;
    let v = c.arg(vm, 0);
    let word = if vm.truthy(v) { "yes" } else { "no" };
    put(vm, n, &local_name!("translate"), Some(word.into()))?;
    Ok(Value::UNDEFINED)
}
fn true_false(t: &Text) -> Option<bool> {
    if t.eq_ignore_case("true") {
        Some(true)
    } else {
        t.eq_ignore_case("false").then_some(false)
    }
}
fn draggable(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = html_this(vm, c)?;
    let dom = &page(vm).dom;
    let own = dom.attr(n, &local_name!("draggable")).and_then(true_false);
    Ok(Value::bool(own.unwrap_or_else(|| {
        dom.is_html(n, &local_name!("img"))
            || (dom.is_html(n, &local_name!("a")) && dom.has_attr(n, &local_name!("href")))
    })))
}
fn spellcheck(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = html_this(vm, c)?;
    let dom = &page(vm).dom;
    let name = local_name!("spellcheck");
    let yes = nearest(dom, n, |n| {
        let own = html_attr(dom, n, &name);
        let own = own.and_then(|t| {
            if t.is_empty() {
                Some(true)
            } else {
                true_false(t)
            }
        });
        // Places to write in are checked wherever they stand, passwords never.
        own.or_else(|| {
            if crate::forms::is_input(dom, n) {
                Some(crate::forms::input_type(dom, n) != crate::forms::Type::Password)
            } else if dom.is_html(n, &local_name!("textarea"))
                || own_editable(dom, n).is_some_and(|w| w != "false")
            {
                Some(true)
            } else {
                None
            }
        })
    });
    Ok(Value::bool(yes.unwrap_or(true)))
}
fn set_true_false(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = html_this(vm, c)?;
    let v = c.arg(vm, 0);
    let word = if vm.truthy(v) { "true" } else { "false" };
    let name = LocalName::from(if c.data == 0 {
        "draggable"
    } else {
        "spellcheck"
    });
    put(vm, n, &name, Some(word.into()))?;
    Ok(Value::UNDEFINED)
}
pub fn writing_suggestions(vm: &mut Vm, n: NodeId) -> Res<Value> {
    let dom = &page(vm).dom;
    let name = LocalName::from("writingsuggestions");
    let off = nearest(dom, n, |n| {
        html_attr(dom, n, &name).map(|t| t.eq_ignore_case("false"))
    });
    Ok(vm.new_str(if off == Some(true) { "false" } else { "true" }))
}
/// Controls that take these from the form around them.
fn asks_form(p: &Page, n: NodeId) -> Option<NodeId> {
    let local = p.dom.local(n)?;
    matches!(
        &**local,
        "button" | "fieldset" | "input" | "output" | "select" | "textarea"
    )
    .then(|| form_owner(p, n))
    .flatten()
}
pub fn autocapitalize(vm: &mut Vm, n: NodeId) -> Res<Value> {
    let p = page(vm);
    let name = LocalName::from("autocapitalize");
    let own = |n| p.dom.attr(n, &name).filter(|t| !t.is_empty());
    let t = own(n).or_else(|| asks_form(p, n).and_then(own));
    let word = match t {
        None => "",
        Some(t) if t.eq_ignore_case("off") || t.eq_ignore_case("none") => "none",
        Some(t) if t.eq_ignore_case("words") => "words",
        Some(t) if t.eq_ignore_case("characters") => "characters",
        Some(_) => "sentences",
    };
    Ok(vm.new_str(word))
}
fn autocorrect(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = html_this(vm, c)?;
    let p = page(vm);
    let name = LocalName::from("autocorrect");
    if p.dom.is_html(n, &local_name!("input")) {
        let t = crate::reflect::INPUT_TYPE.say(p.dom.attr(n, &local_name!("type")));
        if matches!(t, Some("url" | "email" | "password")) {
            return Ok(Value::FALSE);
        }
    }
    let own = |n| p.dom.attr(n, &name).map(|t| !t.eq_ignore_case("off"));
    let on = own(n).or_else(|| asks_form(p, n).and_then(own));
    Ok(Value::bool(on.unwrap_or(true)))
}
fn set_autocorrect(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = html_this(vm, c)?;
    let v = c.arg(vm, 0);
    let word = if vm.truthy(v) { "on" } else { "off" };
    put(vm, n, &LocalName::from("autocorrect"), Some(word.into()))?;
    Ok(Value::UNDEFINED)
}

// ---- hidden ----

fn hidden(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = html_this(vm, c)?;
    let t = page(vm).dom.attr(n, &local_name!("hidden"));
    Ok(match t {
        None => Value::FALSE,
        Some(t) if t.eq_ignore_case("until-found") => vm.new_str("until-found"),
        Some(_) => Value::TRUE,
    })
}
fn set_hidden(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = html_this(vm, c)?;
    let v = c.arg(vm, 0);
    let new = if let Some(x) = v.as_num() {
        (x != 0.0 && !x.is_nan()).then(Text::new)
    } else if v.is_bool() {
        (v == Value::TRUE).then(Text::new)
    } else if v.is_nullish() {
        None
    } else {
        let t = conv::text(vm, v)?;
        if t.is_empty() {
            None
        } else if t.eq_ignore_case("until-found") {
            Some("until-found".into())
        } else {
            Some(Text::new())
        }
    };
    put(vm, n, &local_name!("hidden"), new)?;
    Ok(Value::UNDEFINED)
}

// ---- tabindex ----

/// Whether the reader can get to an element without the page's help.
pub fn is_focusable_by_nature(dom: &Dom, n: NodeId) -> bool {
    let Some(e) = dom.element(n) else {
        return false;
    };
    match &*e.name.local {
        "a" if e.name.ns != ns!(mathml) => {
            dom.has_attr(n, &local_name!("href"))
                || dom.attr_ns(n, &ns!(xlink), &local_name!("href")).is_some()
        }
        _ if e.name.ns != ns!(html) => false,
        "area" => dom.has_attr(n, &local_name!("href")),
        "button" | "frame" | "iframe" | "input" | "object" | "select" | "textarea" => true,
        "summary" => crate::popover::is_summary(dom, n),
        _ => false,
    }
}
pub fn tab_index(vm: &mut Vm, n: NodeId) -> Res<Value> {
    let dom = &page(vm).dom;
    let own = dom
        .attr(n, &local_name!("tabindex"))
        .and_then(number::integer)
        .filter(|x| (-2_147_483_648.0..=2_147_483_647.0).contains(x));
    Ok(Value::int(match own {
        Some(x) => x as i32,
        None if is_focusable_by_nature(dom, n) => 0,
        None if html_attr(dom, n, &local_name!("contenteditable")).is_some()
            && is_editable(dom, n) =>
        {
            0
        }
        None => -1,
    }))
}

// ---- Editing ----

/// What `contenteditable` on this element itself says.
pub fn own_editable(dom: &Dom, n: NodeId) -> Option<&'static str> {
    let t = html_attr(dom, n, &local_name!("contenteditable"))?;
    if t.is_empty() || t.eq_ignore_case("true") {
        Some("true")
    } else if t.eq_ignore_case("plaintext-only") {
        Some("plaintext-only")
    } else {
        t.eq_ignore_case("false").then_some("false")
    }
}
pub fn is_editable(dom: &Dom, n: NodeId) -> bool {
    let own = std::iter::once(n)
        .chain(dom.ancestors(n))
        .find_map(|n| own_editable(dom, n));
    own.is_some_and(|w| w != "false")
}
fn editable(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = html_this(vm, c)?;
    let word = own_editable(&page(vm).dom, n).unwrap_or("inherit");
    Ok(vm.new_str(word))
}
fn set_editable(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = html_this(vm, c)?;
    let v = c.arg(vm, 0);
    let t = conv::text(vm, v)?.to_ascii_lower();
    let new = match &*t.to_str() {
        "inherit" => None,
        "true" | "false" | "plaintext-only" => Some(t),
        _ => {
            return Err(dom_error(
                vm,
                "SyntaxError",
                "This is not one of the words contentEditable takes.",
            ))
        }
    };
    put(vm, n, &local_name!("contenteditable"), new)?;
    Ok(Value::UNDEFINED)
}

// ---- Which way text runs ----

/// Whether a letter runs to the right, for letters that run at all.
fn runs(c: char) -> Option<Way> {
    let right = matches!(c as u32,
        0x590..=0x5FF | 0x600..=0x8FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFF
        | 0x10800..=0x10FFF | 0x1E800..=0x1EFFF | 0x200F);
    if right {
        // Marks and digits among them do not decide.
        let strong = c == '\u{200F}' || c.is_alphabetic();
        return strong.then_some(Way::Left);
    }
    (c.is_alphabetic() || c == '\u{200E}').then_some(Way::Right)
}
/// The direction text runs towards.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Way {
    /// As this text does.
    Right,
    /// As Hebrew and Arabic do.
    Left,
}
impl Way {
    pub fn word(self) -> &'static str {
        match self {
            Way::Right => "ltr",
            Way::Left => "rtl",
        }
    }
}
fn first_way(t: &Text) -> Option<Way> {
    char::decode_utf16(t.units()).flatten().find_map(runs)
}
fn own_dir(dom: &Dom, n: NodeId) -> Option<&'static str> {
    let t = html_attr(dom, n, &local_name!("dir"))?;
    ["ltr", "rtl", "auto"]
        .into_iter()
        .find(|w| t.eq_ignore_case(w))
}
/// Whether the text of an element says which way it runs.
pub fn goes_by_text(dom: &Dom, n: NodeId) -> bool {
    match own_dir(dom, n) {
        Some(w) => w == "auto",
        None => dom.is_html(n, &local_name!("bdi")),
    }
}
/// What the text inside says, for `dir=auto`.
fn way_of_text(p: &Page, n: NodeId) -> Option<Way> {
    if crate::forms::shows_own_text(&p.dom, n) {
        let t = crate::forms::value_of(p, n);
        return first_way(&t).or((!t.is_empty()).then_some(Way::Right));
    }
    let dom = &p.dom;
    if dom.is_html(n, &local_name!("slot")) && dom.shadow(dom.root(n)).is_some() {
        let host = dom.shadow(dom.root(n))?.host;
        return dom
            .children(host)
            .filter(|&c| dom.assigned_slot(c) == Some(n))
            .find_map(|c| match &dom.node(c).data {
                Data::Text(t) => first_way(t),
                _ => way_inside(p, c, true),
            });
    }
    way_inside(p, n, false)
}
fn way_inside(p: &Page, top: NodeId, top_counts: bool) -> Option<Way> {
    let dom = &p.dom;
    let skips = |n: NodeId| {
        let Some(e) = dom.element(n) else {
            return false;
        };
        matches!(
            &*e.name.local,
            "bdi" | "script" | "style" | "textarea" | "input"
        ) || own_dir(dom, n).is_some()
    };
    if top_counts && skips(top) {
        return None;
    }
    let mut at = dom.first(top);
    while let Some(n) = at {
        if skips(n) {
            at = dom.after(n, top);
            continue;
        }
        if dom.is_html(n, &local_name!("slot")) {
            if let Some(s) = dom.shadow(dom.root(n)) {
                // What is slotted in runs as its own place says.
                return Some(direction(p, s.host));
            }
        }
        if let Data::Text(t) = &dom.node(n).data {
            if let Some(w) = first_way(t) {
                return Some(w);
            }
        }
        at = dom.following(n, top);
    }
    None
}
/// The directionality of an element, as `:dir()` and `dirname` see it.
pub fn direction(p: &Page, n: NodeId) -> Way {
    let dom = &p.dom;
    let mut at = Some(n);
    while let Some(n) = at {
        match own_dir(dom, n) {
            Some("ltr") => return Way::Right,
            Some("rtl") => return Way::Left,
            Some(_) => return way_of_text(p, n).unwrap_or(Way::Right),
            None if dom.is_html(n, &local_name!("bdi")) => {
                return way_of_text(p, n).unwrap_or(Way::Right)
            }
            None if dom.is_html(n, &local_name!("input"))
                && crate::forms::input_type(dom, n) == crate::forms::Type::Tel =>
            {
                return Way::Right;
            }
            None => {}
        }
        at = dom.parent(n).and_then(|up| match dom.shadow(up) {
            Some(s) => Some(s.host),
            None => dom.is_element(up).then_some(up),
        });
    }
    Way::Right
}

// ---- Elements made by constructors ----

/// The object for an element that `new Image()` or its like has made, with the
/// prototype `new` asked for.
pub fn made(vm: &mut Vm, c: &Call, i: &'static Interface, n: NodeId) -> Res<Value> {
    let proto = page(vm).proto_for(c, i).resolve(vm)?;
    Ok(crate::page::wrap_with(vm, n, proto))
}
/// A second constructor for an interface, under a name of its own.
pub fn factory(
    vm: &mut Vm,
    name: &str,
    needs: u8,
    make: kobo_js::vm::NativeFn,
    i: &'static Interface,
) {
    let proto = crate::idl::install(vm, i);
    let own = page(vm).ctor(i);
    let f = vm.new_class(name, needs, make, proto);
    // The prototype goes on naming the interface's own constructor.
    let key = vm.intern("constructor");
    vm.def_value(proto, "constructor", own.into(), attr::HIDDEN);
    let _ = key;
    let global = vm.global;
    vm.def_value(global, name, f.into(), attr::HIDDEN);
}
