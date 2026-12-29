//! `ElementInternals`: what a custom element says about itself that its users
//! are not to see or change, such as its value in a form.

use crate::conv::{self, this_element};
use crate::custom::{self, FormNews};
use crate::error::dom_error;
use crate::forms::is_disabled;
use crate::html::HTML_ELEMENT;
use crate::idl::{illegal_this, op, ro, rw, Attr, Interface, Method, INTERFACE};
use crate::page::{page, wrap, wrap_or_null, Page, Part};
use kobo_dom::{local_name, ns, Change, CustomState, Dom, NodeId, Text};
use kobo_js::atom::sym;
use kobo_js::data::{HostData, Kind};
use kobo_js::shape::attr;
use kobo_js::{Call, Marker, Obj, Res, Value, Vm};
use std::any::Any;
use std::collections::HashMap;

pub static ELEMENT_INTERNALS: Interface = Interface {
    name: "ElementInternals",
    attrs: &[
        ro("shadowRoot", shadow_root),
        ro("form", form),
        ro("willValidate", will_validate),
        ro("validity", validity),
        ro("validationMessage", message),
        ro("labels", labels),
        ro("states", states),
    ],
    methods: &[
        op("setFormValue", 1, set_form_value),
        op("setValidity", 0, set_validity),
        op("checkValidity", 0, check_validity),
        op("reportValidity", 0, check_validity),
    ],
    later: Some(|vm, _, proto| crate::idl::members(vm, proto, ARIA, &[])),
    ..INTERFACE
};
pub static CUSTOM_STATE_SET: Interface = Interface {
    name: "CustomStateSet",
    attrs: &[ro("size", states_size)],
    methods: &[
        op("add", 1, states_add),
        op("delete", 1, states_change).with(0),
        op("clear", 0, states_change).with(1),
        op("has", 1, states_ask).with(0),
        op("forEach", 1, states_for_each),
        op("entries", 0, states_ask).with(1),
        op("values", 0, states_ask).with(2),
    ],
    later: Some(|vm, _, proto| {
        // `keys` and the iterator are the very function `values` is.
        let key = vm.intern("values");
        if let Ok(f) = vm.get(proto, key) {
            let keys = vm.intern("keys");
            vm.put_new(proto, keys, f, attr::ALL);
            vm.put_new(proto, sym::ITERATOR, f, attr::HIDDEN);
        }
    }),
    ..INTERFACE
};
/// The `ValidityState` of a custom element, which it sets itself.
pub static VALIDITY_FLAGS: [&str; 10] = [
    "valueMissing",
    "typeMismatch",
    "patternMismatch",
    "tooLong",
    "tooShort",
    "rangeUnderflow",
    "rangeOverflow",
    "stepMismatch",
    "badInput",
    "customError",
];
static VALIDITY: &[Attr] = &[
    ro("valueMissing", flag).with(0),
    ro("typeMismatch", flag).with(1),
    ro("patternMismatch", flag).with(2),
    ro("tooLong", flag).with(3),
    ro("tooShort", flag).with(4),
    ro("rangeUnderflow", flag).with(5),
    ro("rangeOverflow", flag).with(6),
    ro("stepMismatch", flag).with(7),
    ro("badInput", flag).with(8),
    ro("customError", flag).with(9),
    ro("valid", flag).with(10),
];
pub static VALIDITY_STATE: Interface = Interface {
    name: "ValidityState",
    attrs: VALIDITY,
    ..INTERFACE
};
static ATTACH: &[Method] = &[op("attachInternals", 0, attach)];

pub fn install(vm: &mut Vm) {
    let proto = crate::idl::install(vm, &HTML_ELEMENT);
    crate::idl::members(vm, proto, &[], ATTACH);
    crate::idl::install(vm, &ELEMENT_INTERNALS);
    crate::idl::install(vm, &CUSTOM_STATE_SET);
    crate::idl::install(vm, &VALIDITY_STATE);
}

/// What a control gives a form to send.
#[derive(Clone, Copy, Default, Debug)]
pub enum FormValue {
    #[default]
    Nothing,
    /// A string, a `File` or a `FormData`.
    Of(Value),
}
/// An element whose internals have been asked for, or whose form matters.
#[derive(Default)]
struct Inner {
    value: FormValue,
    state: FormValue,
    /// One bit for each of [`VALIDITY_FLAGS`].
    flags: u16,
    message: Text,
    anchor: Option<NodeId>,
    states: Vec<Text>,
    aria: HashMap<u32, Aria>,
    owner: Option<NodeId>,
    disabled: bool,
}
enum Aria {
    Text(Text),
    /// With the array given out last, as long as it is still right.
    Elements(Vec<NodeId>, Option<(Vec<NodeId>, Value)>),
}
#[derive(Default)]
struct Internals {
    of: HashMap<NodeId, Inner>,
    /// Each cached object and the element wrapper that keeps it alive.
    objects: HashMap<(NodeId, u8), (Obj, Obj)>,
    /// Elements that take part in forms.
    in_forms: Vec<NodeId>,
}
impl Part for Internals {
    fn weigh(&self) -> usize {
        self.of.len() * 400 + self.objects.len() * 40
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        for i in self.of.values() {
            for v in [i.value, i.state] {
                if let FormValue::Of(v) = v {
                    m.value(v);
                }
            }
            for a in i.aria.values() {
                if let Aria::Elements(_, Some((_, v))) = a {
                    m.value(*v);
                }
            }
        }
    }
    fn trace_more(&self, m: &mut Marker) -> bool {
        // Internals keep their target alive. Marking the cache unconditionally
        // would therefore root every detached custom element forever.
        let mut more = false;
        for &(o, owner) in self.objects.values() {
            if m.has_object(owner) && !m.has_object(o) {
                m.object(o);
                more = true;
            }
        }
        more
    }
    fn freed(&mut self, gone: &dyn Fn(NodeId) -> bool) {
        self.of.retain(|&n, _| !gone(n));
        self.objects.retain(|k, _| !gone(k.0));
        self.in_forms.retain(|&n| !gone(n));
        for i in self.of.values_mut() {
            i.anchor = i.anchor.filter(|&n| !gone(n));
            i.owner = i.owner.filter(|&n| !gone(n));
            for a in i.aria.values_mut() {
                if let Aria::Elements(list, _) = a {
                    list.retain(|&n| !gone(n));
                }
            }
        }
    }
}
fn all(vm: &mut Vm) -> &mut Internals {
    page(vm).part::<Internals>()
}
fn inner(vm: &mut Vm, n: NodeId) -> &mut Inner {
    page(vm).states += 1;
    all(vm).of.entry(n).or_default()
}

/// The object of one of the interfaces here, for the element it is about.
struct About(NodeId, u8, Obj);
const INTERNALS: u8 = 0;
const STATES: u8 = 1;
const VALID: u8 = 2;
impl HostData for About {
    fn trace(&self, m: &mut Marker) {
        m.object(self.2);
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}
fn object(vm: &mut Vm, n: NodeId, what: u8, i: &'static Interface) -> Value {
    if let Some(&(o, _)) = all(vm).objects.get(&(n, what)) {
        return o.into();
    }
    let proto = crate::idl::install(vm, i);
    let owner = wrap(vm, n).as_object().expect("element");
    let o = vm.new_with(proto, Kind::host(About(n, what, owner)));
    vm.root(o.into());
    all(vm).objects.insert((n, what), (o, owner));
    o.into()
}
fn this(vm: &mut Vm, c: &Call, what: u8) -> Res<NodeId> {
    match vm.host_data::<About>(c.this) {
        Some(&About(n, w, _)) if w == what => Ok(n),
        _ => illegal_this(vm),
    }
}
/// The element of internals that only controls have a use for.
fn control(vm: &mut Vm, c: &Call) -> Res<NodeId> {
    let n = this(vm, c, INTERNALS)?;
    if custom::is_form_associated(vm, n) {
        return Ok(n);
    }
    Err(dom_error(
        vm,
        "NotSupportedError",
        "The element does not take part in forms.",
    ))
}

fn attach(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_element(vm, c)?;
    let e = page(vm).dom.element(n).expect("checked");
    if e.name.ns != ns!(html) {
        return illegal_this(vm);
    }
    let no = |vm: &mut Vm, why| Err(dom_error(vm, "NotSupportedError", why));
    if e.is.is_some() {
        return no(vm, "Customized built-in elements have no internals.");
    }
    let ready = matches!(e.custom, CustomState::Coming | CustomState::Custom);
    let known = page(vm).dom.definition_of(n);
    let Some(at) = known else {
        return no(vm, "This is not a custom element.");
    };
    if custom::has_no_internals(vm, at) {
        return no(vm, "This custom element does without internals.");
    }
    // Attaching need not allocate form values, validation and ARIA state.
    if all(vm).objects.contains_key(&(n, INTERNALS)) {
        return no(vm, "The internals have been asked for before.");
    }
    if !ready {
        return no(vm, "The element is not a custom element yet.");
    }
    Ok(object(vm, n, INTERNALS, &ELEMENT_INTERNALS))
}
fn shadow_root(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this(vm, c, INTERNALS)?;
    let dom = &page(vm).dom;
    let root = dom
        .element(n)
        .and_then(|e| e.shadow)
        .filter(|&r| dom.shadow(r).is_some_and(|s| s.available_to_internals));
    Ok(wrap_or_null(vm, root))
}

// ---- States ----

/// Whether an element is in a state it made up, for `:state()`.
pub fn has_state(p: &Page, n: NodeId, name: &str) -> bool {
    p.part_ref::<Internals>()
        .and_then(|i| i.of.get(&n))
        .is_some_and(|i| i.states.iter().any(|s| s.eq_str(name)))
}
/// The script's own set stands behind the object, so that going through it
/// follows every change as the language has it.
fn state_set(vm: &mut Vm, n: NodeId) -> Res<Obj> {
    const PLAIN: u8 = 3;
    if let Some(&(o, _)) = all(vm).objects.get(&(n, PLAIN)) {
        return Ok(o);
    }
    let v = vm.construct(vm.intr.set, &[], vm.intr.set)?;
    let o = v.as_object().expect("a set");
    let owner = wrap(vm, n).as_object().expect("element");
    all(vm).objects.insert((n, PLAIN), (o, owner));
    Ok(o)
}
pub(crate) fn on_set(vm: &mut Vm, set: Obj, name: &str, args: &[Value]) -> Res<Value> {
    let key = vm.intern(name);
    let f = page(vm).part::<SetFunctions>().0.get(name).copied();
    let f = match f {
        Some(f) => f,
        None => {
            let f = vm.get(vm.intr.set_proto, key)?;
            let known = &mut page(vm).part::<SetFunctions>().0;
            known.insert(name.to_string(), f);
            f
        }
    };
    vm.call(f, set.into(), args)
}
/// The functions of sets as they were first seen.
#[derive(Default)]
struct SetFunctions(HashMap<String, Value>);
impl Part for SetFunctions {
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
        self.0.values().for_each(|&v| m.value(v));
    }
}
fn states(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this(vm, c, INTERNALS)?;
    Ok(object(vm, n, STATES, &CUSTOM_STATE_SET))
}
fn states_size(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this(vm, c, STATES)?;
    let len = inner(vm, n).states.len();
    Ok(Value::from_u32(len as u32))
}
fn states_add(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this(vm, c, STATES)?;
    crate::idl::need(vm, c, 1)?;
    let v = c.arg(vm, 0);
    let t = conv::text(vm, v)?;
    let set = state_set(vm, n)?;
    let v = conv::value(vm, &t);
    on_set(vm, set, "add", &[v])?;
    let i = inner(vm, n);
    if !i.states.contains(&t) {
        i.states.push(t);
        page(vm).dom.version += 1;
    }
    Ok(c.this)
}
fn states_change(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this(vm, c, STATES)?;
    let set = state_set(vm, n)?;
    if c.data == 1 {
        inner(vm, n).states.clear();
        page(vm).dom.version += 1;
        return on_set(vm, set, "clear", &[]);
    }
    crate::idl::need(vm, c, 1)?;
    let v = c.arg(vm, 0);
    let t = conv::text(vm, v)?;
    inner(vm, n).states.retain(|s| *s != t);
    page(vm).dom.version += 1;
    let v = conv::value(vm, &t);
    on_set(vm, set, "delete", &[v])
}
fn states_ask(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this(vm, c, STATES)?;
    let set = state_set(vm, n)?;
    match c.data {
        0 => {
            crate::idl::need(vm, c, 1)?;
            let v = c.arg(vm, 0);
            let t = conv::text(vm, v)?;
            Ok(Value::bool(inner(vm, n).states.contains(&t)))
        }
        1 => on_set(vm, set, "entries", &[]),
        _ => on_set(vm, set, "values", &[]),
    }
}
fn states_for_each(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this(vm, c, STATES)?;
    crate::idl::need(vm, c, 1)?;
    let (f, with) = (c.arg(vm, 0), c.arg(vm, 1));
    let f = conv::callback(vm, f)?;
    let mut at = 0;
    while let Some(t) = inner(vm, n).states.get(at).cloned() {
        let v = conv::value(vm, &t);
        vm.root(v);
        vm.call(f, with, &[v, v, c.this])?;
        // One that went makes its successors move up.
        if inner(vm, n).states.get(at) == Some(&t) {
            at += 1;
        }
    }
    Ok(Value::UNDEFINED)
}

// ---- Forms ----

/// What this custom element gives a form to send, and what it wants to find
/// again when the page is restored.
pub fn form_value(vm: &mut Vm, n: NodeId) -> (FormValue, FormValue) {
    let i = inner(vm, n);
    (i.value, i.state)
}
/// Whether a custom element that takes part in forms has found nothing wrong
/// with itself.
pub fn is_valid(p: &Page, n: NodeId) -> bool {
    p.part_ref::<Internals>()
        .and_then(|i| i.of.get(&n))
        .is_none_or(|i| i.flags == 0)
}
fn form(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = control(vm, c)?;
    let p = page(vm);
    let f = crate::html::form_owner(p, n);
    let f = f.map(|f| crate::shadow::targets::seen_from(&p.dom, n, f));
    Ok(wrap_or_null(vm, f))
}
fn form_value_of(vm: &mut Vm, v: Value) -> Res<FormValue> {
    if v.is_nullish() {
        return Ok(FormValue::Nothing);
    }
    let list = ["File", "FormData"];
    let special = match v.as_object() {
        Some(_) => list.iter().any(|name| conv::is_a(vm, v, name)),
        None => false,
    };
    if special {
        return Ok(FormValue::Of(v));
    }
    let t = conv::usv(vm, v)?;
    Ok(FormValue::Of(conv::value(vm, &t)))
}
fn set_form_value(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this(vm, c, INTERNALS)?;
    crate::idl::need(vm, c, 1)?;
    let (v, s) = (c.arg(vm, 0), c.arg(vm, 1));
    let value = form_value_of(vm, v)?;
    if let FormValue::Of(v) = value {
        vm.root(v);
    }
    let state = if c.argc > 1 && !s.is_undefined() {
        form_value_of(vm, s)?
    } else {
        value
    };
    control(vm, c)?;
    let i = inner(vm, n);
    (i.value, i.state) = (value, state);
    Ok(Value::UNDEFINED)
}
fn set_validity(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this(vm, c, INTERNALS)?;
    let (flags, text, anchor) = (c.arg(vm, 0), c.arg(vm, 1), c.arg(vm, 2));
    // The members of a dictionary are read in the order of their names.
    let mut order: Vec<usize> = (0..VALIDITY_FLAGS.len()).collect();
    order.sort_by_key(|&i| VALIDITY_FLAGS[i]);
    let mut bits = 0;
    for i in order {
        if conv::member_bool(vm, flags, VALIDITY_FLAGS[i], false)? {
            bits |= 1 << i;
        }
    }
    let text = match text.is_undefined() {
        true => Text::new(),
        false => plain_lines(&conv::text(vm, text)?),
    };
    let anchor = if anchor.is_undefined() {
        None
    } else {
        let a = conv::as_node(vm, anchor);
        let html = |e: &kobo_dom::Element| e.name.ns == ns!(html);
        match a.filter(|&a| page(vm).dom.element(a).is_some_and(html)) {
            Some(a) => Some(a),
            None => return Err(vm.type_error("The anchor is not an HTML element.")),
        }
    };
    control(vm, c)?;
    if bits != 0 && text.is_empty() {
        return Err(vm.type_error("What is wrong needs a message."));
    }
    let dom = &page(vm).dom;
    if let Some(a) = anchor {
        let inside = std::iter::successors(Some(a), |&x| dom.composed_parent(x)).any(|x| x == n);
        if !inside {
            return Err(dom_error(
                vm,
                "NotFoundError",
                "The anchor is not inside the element.",
            ));
        }
    }
    let i = inner(vm, n);
    i.flags = bits;
    i.message = if bits == 0 { Text::new() } else { text };
    i.anchor = if bits == 0 { None } else { anchor };
    page(vm).dom.version += 1;
    Ok(Value::UNDEFINED)
}
/// Ends every line with a line feed alone.
fn plain_lines(t: &Text) -> Text {
    if !t.units().any(|u| u == 13) {
        return t.clone();
    }
    Text::from(
        t.to_str()
            .replace("\r\n", "\n")
            .replace('\r', "\n")
            .as_str(),
    )
}
fn is_barred(dom: &Dom, n: NodeId) -> bool {
    is_disabled(dom, n)
        || dom.has_attr(n, &local_name!("readonly"))
        || dom
            .ancestors(n)
            .any(|a| dom.is_html(a, &local_name!("datalist")))
}
fn will_validate(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = control(vm, c)?;
    Ok(Value::bool(!is_barred(&page(vm).dom, n)))
}
fn validity(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = control(vm, c)?;
    Ok(object(vm, n, VALID, &VALIDITY_STATE))
}
fn flag(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this(vm, c, VALID)?;
    let flags = inner(vm, n).flags;
    Ok(Value::bool(match c.data {
        10 => flags == 0,
        i => flags & 1 << i != 0,
    }))
}
fn message(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = control(vm, c)?;
    let t = inner(vm, n).message.clone();
    Ok(conv::value(vm, &t))
}
fn check_validity(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = control(vm, c)?;
    Ok(Value::bool(crate::validity::check(vm, n)?))
}
fn labels(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = control(vm, c)?;
    if let Some(&(o, _)) = all(vm).objects.get(&(n, 4)) {
        return Ok(o.into());
    }
    let v = crate::lists::new_list(
        vm,
        &crate::lists::NODE_LIST,
        crate::lists::Query::Other(n, std::rc::Rc::new(crate::forms::labels_of)),
    );
    if let Some(o) = v.as_object() {
        let owner = wrap(vm, n).as_object().expect("element");
        all(vm).objects.insert((n, 4), (o, owner));
    }
    Ok(v)
}

/// An element was made whose class takes part in forms.
pub fn made(vm: &mut Vm, n: NodeId) {
    if !all(vm).in_forms.contains(&n) {
        all(vm).in_forms.push(n);
        page(vm).dom.counts_children = true;
    }
}
/// An element whose class takes part in forms has got its constructor run.
pub fn joined(vm: &mut Vm, n: NodeId) {
    made(vm, n);
    look_again(vm, n);
}
/// Tells an element when its form, or whether it is disabled, has changed.
fn look_again(vm: &mut Vm, n: NodeId) {
    let p = page(vm);
    let owner = crate::html::form_owner(p, n);
    let disabled = is_disabled(&p.dom, n);
    let i = inner(vm, n);
    let before = (i.owner, i.disabled);
    (i.owner, i.disabled) = (owner, disabled);
    if before.0 != owner {
        custom::tell_of_form(vm, n, FormNews::Owner(owner));
    }
    if before.1 != disabled {
        custom::tell_of_form(vm, n, FormNews::Disabled(disabled));
    }
}
/// Looks at all of them again, as what other elements are named by has changed.
pub fn look_at_all(vm: &mut Vm) {
    let known = page(vm).part_ref::<Internals>();
    for n in known.map(|i| i.in_forms.clone()).unwrap_or_default() {
        look_again(vm, n);
    }
}
/// Looks whether changes to the tree matter to elements in forms.
pub fn follow(vm: &mut Vm, change: &Change) {
    let p = page(vm);
    let known = p.part_ref::<Internals>();
    let Some(known) = known.filter(|i| !i.in_forms.is_empty()) else {
        return;
    };
    let dom = &p.dom;
    let by_id = |n: NodeId| dom.has_attr(n, &local_name!("form"));
    let below = |n: NodeId, top: NodeId| {
        std::iter::successors(Some(n), |&x| dom.composed_parent(x)).any(|x| x == top)
    };
    let touched: Vec<NodeId> = match change {
        Change::Connected(top)
        | Change::Disconnected(top, _)
        | Change::Moved(top, _)
        | Change::Adopted(top, _) => {
            let all = known.in_forms.iter().copied();
            all.filter(|&n| by_id(n) || below(n, *top)).collect()
        }
        // What went into a document or out of it is dealt with when that is
        // told, which is after the element has heard of it. A new first
        // `legend` is let off what a `fieldset` switches off.
        Change::Children {
            target,
            added,
            removed,
            ..
        } => {
            let of_legends = dom.is_html(*target, &local_name!("fieldset"));
            let moved = |n| added.iter().chain(removed).any(|&top| below(n, top));
            let quiet = !dom.node(*target).connected;
            let all = known.in_forms.iter().copied();
            all.filter(|&n| match moved(n) {
                true => quiet && !dom.node(n).connected,
                false => of_legends && below(n, *target),
            })
            .collect()
        }
        Change::Attribute {
            target, name, ns, ..
        } if ns.is_empty() => match &**name {
            "form" if known.in_forms.contains(target) => vec![*target],
            "id" => known
                .in_forms
                .iter()
                .copied()
                .filter(|&n| by_id(n))
                .collect(),
            "disabled" => {
                let all = known.in_forms.iter().copied();
                all.filter(|&n| below(n, *target)).collect()
            }
            _ => return,
        },
        _ => return,
    };
    for n in touched {
        look_again(vm, n);
    }
}

// ---- What is said to those who cannot see ----

macro_rules! aria {
    ($($at:literal $name:literal)*) => {
        &[$(rw($name, aria_text, set_aria_text).with($at)),*,
          rw("ariaActiveDescendantElement", aria_one, set_aria_one).with(100),
          rw("ariaControlsElements", aria_many, set_aria_many).with(101),
          rw("ariaDescribedByElements", aria_many, set_aria_many).with(102),
          rw("ariaDetailsElements", aria_many, set_aria_many).with(103),
          rw("ariaErrorMessageElements", aria_many, set_aria_many).with(104),
          rw("ariaFlowToElements", aria_many, set_aria_many).with(105),
          rw("ariaLabelledByElements", aria_many, set_aria_many).with(106),
          rw("ariaOwnsElements", aria_many, set_aria_many).with(107),
        ]
    };
}
static ARIA: &[Attr] = aria! {
    0 "role" 1 "ariaAtomic" 2 "ariaAutoComplete" 3 "ariaBrailleLabel" 4 "ariaBrailleRoleDescription"
    5 "ariaBusy" 6 "ariaChecked" 7 "ariaColCount" 8 "ariaColIndex" 9 "ariaColIndexText"
    10 "ariaColSpan" 11 "ariaCurrent" 12 "ariaDescription" 13 "ariaDisabled" 14 "ariaExpanded"
    15 "ariaHasPopup" 16 "ariaHidden" 17 "ariaInvalid" 18 "ariaKeyShortcuts" 19 "ariaLabel"
    20 "ariaLevel" 21 "ariaLive" 22 "ariaModal" 23 "ariaMultiLine" 24 "ariaMultiSelectable"
    25 "ariaOrientation" 26 "ariaPlaceholder" 27 "ariaPosInSet" 28 "ariaPressed" 29 "ariaReadOnly"
    30 "ariaRelevant" 31 "ariaRequired" 32 "ariaRoleDescription" 33 "ariaRowCount"
    34 "ariaRowIndex" 35 "ariaRowIndexText" 36 "ariaRowSpan" 37 "ariaSelected" 38 "ariaSetSize"
    39 "ariaSort" 40 "ariaValueMax" 41 "ariaValueMin" 42 "ariaValueNow" 43 "ariaValueText"
};
fn aria_text(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this(vm, c, INTERNALS)?;
    let t = match inner(vm, n).aria.get(&c.data) {
        Some(Aria::Text(t)) => Some(t.clone()),
        _ => None,
    };
    Ok(conv::value_or_null(vm, t.as_ref()))
}
fn set_aria_text(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this(vm, c, INTERNALS)?;
    let v = c.arg(vm, 0);
    match conv::text_or_null(vm, v)? {
        Some(t) => inner(vm, n).aria.insert(c.data, Aria::Text(t)),
        None => inner(vm, n).aria.remove(&c.data),
    };
    Ok(Value::UNDEFINED)
}
/// The names of what [`ARIA`] has as text, in the order of its numbers.
const SPOKEN: [&str; 44] = [
    "role",
    "aria-atomic",
    "aria-autocomplete",
    "aria-braillelabel",
    "aria-brailleroledescription",
    "aria-busy",
    "aria-checked",
    "aria-colcount",
    "aria-colindex",
    "aria-colindextext",
    "aria-colspan",
    "aria-current",
    "aria-description",
    "aria-disabled",
    "aria-expanded",
    "aria-haspopup",
    "aria-hidden",
    "aria-invalid",
    "aria-keyshortcuts",
    "aria-label",
    "aria-level",
    "aria-live",
    "aria-modal",
    "aria-multiline",
    "aria-multiselectable",
    "aria-orientation",
    "aria-placeholder",
    "aria-posinset",
    "aria-pressed",
    "aria-readonly",
    "aria-relevant",
    "aria-required",
    "aria-roledescription",
    "aria-rowcount",
    "aria-rowindex",
    "aria-rowindextext",
    "aria-rowspan",
    "aria-selected",
    "aria-setsize",
    "aria-sort",
    "aria-valuemax",
    "aria-valuemin",
    "aria-valuenow",
    "aria-valuetext",
];
/// What a custom element says of itself where it has no such attribute.
pub fn says<'p>(p: &'p Page, n: NodeId, attribute: &str) -> Option<&'p Text> {
    let known = p.part_ref::<Internals>()?.of.get(&n)?;
    let i = SPOKEN.iter().position(|s| *s == attribute)?;
    match known.aria.get(&(i as u32)) {
        Some(Aria::Text(t)) => Some(t),
        _ => None,
    }
}
/// The elements that it has as those it is labelled by.
pub fn labelled_by(p: &Page, n: NodeId) -> Option<Vec<NodeId>> {
    let known = p.part_ref::<Internals>()?.of.get(&n)?;
    match known.aria.get(&106) {
        Some(Aria::Elements(all, _)) => Some(all.clone()),
        _ => None,
    }
}
/// The elements named, as far as they may be known to the element: those in
/// its own tree and in the trees around it.
fn aria_elements(vm: &mut Vm, n: NodeId, what: u32) -> Option<Vec<NodeId>> {
    let Some(Aria::Elements(list, _)) = inner(vm, n).aria.get(&what) else {
        return None;
    };
    let mut list = list.clone();
    let dom = &page(vm).dom;
    let mut roots = vec![dom.root(n)];
    while let Some(s) = dom.shadow(roots[roots.len() - 1]) {
        roots.push(dom.root(s.host));
    }
    list.retain(|&x| roots.contains(&dom.root(x)));
    Some(list)
}
fn aria_one(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this(vm, c, INTERNALS)?;
    let list = aria_elements(vm, n, c.data).unwrap_or_default();
    Ok(wrap_or_null(vm, list.first().copied()))
}
fn set_aria_one(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this(vm, c, INTERNALS)?;
    let v = c.arg(vm, 0);
    if v.is_nullish() {
        inner(vm, n).aria.remove(&c.data);
    } else {
        let e = conv::element(vm, v)?;
        inner(vm, n)
            .aria
            .insert(c.data, Aria::Elements(vec![e], None));
    }
    Ok(Value::UNDEFINED)
}
fn aria_many(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this(vm, c, INTERNALS)?;
    let Some(list) = aria_elements(vm, n, c.data) else {
        return Ok(Value::NULL);
    };
    if let Some(Aria::Elements(_, Some((of, v)))) = inner(vm, n).aria.get(&c.data) {
        if *of == list {
            return Ok(*v);
        }
    }
    let values = list.iter().map(|&n| wrap(vm, n)).collect();
    let v = conv::frozen(vm, values)?;
    if let Some(Aria::Elements(_, last)) = inner(vm, n).aria.get_mut(&c.data) {
        *last = Some((list, v));
    }
    Ok(v)
}
fn set_aria_many(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this(vm, c, INTERNALS)?;
    let v = c.arg(vm, 0);
    if v.is_nullish() {
        inner(vm, n).aria.remove(&c.data);
        return Ok(Value::UNDEFINED);
    }
    let mut list = Vec::new();
    for v in conv::sequence(vm, v)? {
        list.push(conv::element(vm, v)?);
    }
    inner(vm, n).aria.insert(c.data, Aria::Elements(list, None));
    Ok(Value::UNDEFINED)
}

/// Lets two nodes trade what is known about them.
pub fn exchange(vm: &mut Vm, a: NodeId, b: NodeId) {
    let all = all(vm);
    let trade = |n: NodeId| match n {
        n if n == a => b,
        n if n == b => a,
        n => n,
    };
    let of = std::mem::take(&mut all.of);
    all.of = of.into_iter().map(|(n, i)| (trade(n), i)).collect();
    let objects = std::mem::take(&mut all.objects);
    for (&(n, what), &(o, owner)) in &objects {
        if let Kind::Host(h) = &mut vm.heap.obj_mut(o).kind {
            if let Some(about) = h.as_any_mut().downcast_mut::<About>() {
                *about = About(trade(n), what, owner);
            }
        }
    }
    let objects = objects.into_iter().map(|((n, w), o)| ((trade(n), w), o));
    self::all(vm).objects = objects.collect();
}
