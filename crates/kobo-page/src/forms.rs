//! Forms and their controls.
//!
//! A control has a state of its own beside its attributes: what was typed, what
//! is ticked, where the cursor is. It is kept here by the element's number, and
//! only once it differs from what the attributes say.

use crate::choice;
use crate::conv;
use crate::error::dom_error;
use crate::event::{Target, BUBBLES};
use crate::global::this_is;
use crate::html::*;
use crate::idl::{illegal_this, op, ro, rw, same, Interface, INTERFACE};
use crate::lists::{new_list, Query, HTML_COLLECTION, NODE_LIST, RADIO_NODE_LIST};
use crate::number;
use crate::page::{page, wrap, wrap_or_null, Page, Part};
use crate::reflect::{put, INPUT_TYPE};
use crate::shadow::targets;
use crate::{dates, validity};
use kobo_dom::{local_name, ns, Dom, LocalName, Near, NodeId, Text};
use kobo_js::data::Kind;
use kobo_js::shape::QuickMap;
use kobo_js::{Call, Marker, Res, Value, Vm};
use std::any::Any;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

// ---- State ----

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Way {
    #[default]
    None,
    Forward,
    Backward,
}

/// What a control has that its attributes do not say.
#[derive(Clone, Debug, Default)]
pub struct Control {
    /// The value when it is not simply what the attribute or the text says.
    pub value: Option<Text>,
    /// The reader can leave an incomplete number in one field and edit another.
    pub(crate) draft: Option<Box<crate::field::Draft>>,
    /// The value was set, so the attribute has no more say in it.
    pub dirty: bool,
    /// The same for whether it is ticked.
    pub checked: Option<bool>,
    pub checked_dirty: bool,
    pub indeterminate: bool,
    pub start: u32,
    pub end: u32,
    pub way: Way,
    /// What `setCustomValidity` was given.
    pub error: Text,
    /// The value came from a person, whose text can be too long or too short.
    pub by_user: bool,
    /// The person is done with it, or has tried to send the form, so that it
    /// may be shown as wrong.
    pub touched: bool,
}

#[derive(Default)]
pub struct Controls {
    /// One script assignment can change the state of a checkbox without
    /// touching any other control. Both ends must match the style pass.
    checkbox: Option<(NodeId, [u64; 2], [u64; 2])>,
    all: QuickMap<NodeId, Control>,
    /// Forms that controls got from where they stood in the HTML, though the
    /// tree does not show it.
    owners: QuickMap<NodeId, NodeId>,
    /// The `FileList` of file inputs, and whether there is anything in it.
    files: HashMap<NodeId, (Value, bool)>,
    /// Names that controls of a form once had still lead to them.
    pub past_names: HashMap<NodeId, Vec<(Text, NodeId)>>,
    /// Lists of controls that share a name, by form, name and kind.
    lists: HashMap<(NodeId, Text, bool), Value>,
}
impl Part for Controls {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        for v in self.files.values() {
            m.value(v.0);
        }
        for &v in self.lists.values() {
            m.value(v);
        }
    }
    fn freed(&mut self, gone: &dyn Fn(NodeId) -> bool) {
        self.checkbox = self.checkbox.filter(|(n, _, _)| !gone(*n));
        self.all.retain(|&n, _| !gone(n));
        self.owners.retain(|&a, &mut b| !gone(a) && !gone(b));
        self.files.retain(|&n, _| !gone(n));
        self.lists.retain(|k, _| !gone(k.0));
        self.past_names.retain(|&n, list| {
            list.retain(|x| !gone(x.1));
            !gone(n)
        });
    }
}

/// The page has to be shown anew as something in a control is another now.
pub fn turned(p: &mut Page) {
    p.dom.version += 1;
    p.ticks[1] += 1;
}
pub fn control(p: &mut Page, n: NodeId) -> &mut Control {
    p.states += 1;
    p.ticks[0] += 1;
    p.part::<Controls>().all.entry(n).or_default()
}
pub fn state(p: &Page, n: NodeId) -> Option<&Control> {
    p.part_ref::<Controls>()?.all.get(&n)
}

// ---- Which control it is ----

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Type {
    Hidden,
    Text,
    Search,
    Tel,
    Url,
    Email,
    Password,
    Date,
    Month,
    Week,
    Time,
    DateTime,
    Number,
    Range,
    Color,
    Checkbox,
    Radio,
    File,
    Submit,
    Image,
    Reset,
    Button,
}
fn type_of_word(t: Option<&Text>) -> Type {
    match INPUT_TYPE.say(t).unwrap_or("text") {
        "hidden" => Type::Hidden,
        "search" => Type::Search,
        "tel" => Type::Tel,
        "url" => Type::Url,
        "email" => Type::Email,
        "password" => Type::Password,
        "date" => Type::Date,
        "month" => Type::Month,
        "week" => Type::Week,
        "time" => Type::Time,
        "datetime-local" => Type::DateTime,
        "number" => Type::Number,
        "range" => Type::Range,
        "color" => Type::Color,
        "checkbox" => Type::Checkbox,
        "radio" => Type::Radio,
        "file" => Type::File,
        "submit" => Type::Submit,
        "image" => Type::Image,
        "reset" => Type::Reset,
        "button" => Type::Button,
        _ => Type::Text,
    }
}
pub fn input_type(dom: &Dom, n: NodeId) -> Type {
    type_of_word(dom.attr(n, &local_name!("type")))
}
pub fn is_input(dom: &Dom, n: NodeId) -> bool {
    dom.is_html(n, &local_name!("input"))
}
pub fn is_text_area(dom: &Dom, n: NodeId) -> bool {
    dom.is_html(n, &local_name!("textarea"))
}
/// What the `value` of an input has to do with its attribute.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    /// It is the control's own once set.
    Value,
    /// It is the attribute.
    Default,
    /// It is the attribute, or "on".
    On,
    FileName,
}
impl Type {
    pub fn mode(self) -> Mode {
        match self {
            Type::Hidden | Type::Submit | Type::Image | Type::Reset | Type::Button => Mode::Default,
            Type::Checkbox | Type::Radio => Mode::On,
            Type::File => Mode::FileName,
            _ => Mode::Value,
        }
    }
    /// Text in one line that a person types freely.
    pub fn is_text(self) -> bool {
        matches!(
            self,
            Type::Text | Type::Search | Type::Tel | Type::Url | Type::Email | Type::Password
        )
    }
    fn has_selection(self) -> bool {
        self.is_text() && self != Type::Email
    }
    pub fn is_temporal(self) -> bool {
        matches!(
            self,
            Type::Date | Type::Month | Type::Week | Type::Time | Type::DateTime
        )
    }
    pub fn is_numeric(self) -> bool {
        self.is_temporal() || matches!(self, Type::Number | Type::Range)
    }
    pub fn is_submit(self) -> bool {
        matches!(self, Type::Submit | Type::Image)
    }
    /// Takes `readonly`.
    pub fn can_be_read_only(self) -> bool {
        self.is_text() || self.is_temporal() || self == Type::Number
    }
    /// Takes `required`.
    pub fn can_be_required(self) -> bool {
        self.can_be_read_only() || matches!(self, Type::Checkbox | Type::Radio | Type::File)
    }
}

/// Elements a form lists among its controls.
pub fn is_listed(dom: &Dom, n: NodeId) -> bool {
    dom.element(n).is_some_and(|e| listed_element(dom, e))
}
pub(crate) fn listed_element(dom: &Dom, e: &kobo_dom::Element) -> bool {
    e.name.ns == ns!(html)
        && (matches!(
            e.name.local,
            local_name!("button")
                | local_name!("fieldset")
                | local_name!("input")
                | local_name!("object")
                | local_name!("output")
                | local_name!("select")
                | local_name!("textarea")
        ) || associated_element(dom, e))
}
pub fn is_labelable(dom: &Dom, n: NodeId) -> bool {
    dom.element(n).is_some_and(|e| {
        e.name.ns == ns!(html)
            && match &*e.name.local {
                "button" | "meter" | "output" | "progress" | "select" | "textarea" => true,
                "input" => input_type(dom, n) != Type::Hidden,
                _ => is_form_associated(dom, n),
            }
    })
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ButtonType {
    Submit,
    Reset,
    Button,
}
pub fn button_type(p: &Page, n: NodeId) -> ButtonType {
    type_of_button(&p.dom, n)
}
/// Whether a `button` sends the form that it is in.
pub fn says_submit(dom: &Dom, n: NodeId) -> bool {
    type_of_button(dom, n) == ButtonType::Submit
}
fn type_of_button(dom: &Dom, n: NodeId) -> ButtonType {
    match dom.attr(n, &local_name!("type")) {
        Some(t) if t.eq_ignore_case("reset") => ButtonType::Reset,
        Some(t) if t.eq_ignore_case("button") => ButtonType::Button,
        Some(t) if t.eq_ignore_case("submit") => ButtonType::Submit,
        // A button that commands another element is not taken for a submit
        // button unless it says so.
        _ if dom
            .parent(n)
            .is_some_and(|s| dom.is_html(s, &local_name!("select")))
            || dom.has_attr(n, &local_name!("command"))
            || dom.has_attr(n, &local_name!("commandfor")) =>
        {
            ButtonType::Button
        }
        _ => ButtonType::Submit,
    }
}
pub fn button_type_value(vm: &mut Vm, n: NodeId) -> Res<Value> {
    Ok(match button_type(page(vm), n) {
        ButtonType::Submit => vm.new_str("submit"),
        ButtonType::Reset => vm.new_str("reset"),
        ButtonType::Button => vm.new_str("button"),
    })
}
pub fn is_submit_button(p: &Page, n: NodeId) -> bool {
    if is_input(&p.dom, n) {
        return input_type(&p.dom, n).is_submit();
    }
    p.dom.is_html(n, &local_name!("button")) && button_type(p, n) == ButtonType::Submit
}

/// Whether a control is disabled, by itself or by a `fieldset` around it.
pub fn is_disabled(dom: &Dom, n: NodeId) -> bool {
    let Some(e) = dom.element(n).filter(|e| e.name.ns == ns!(html)) else {
        return false;
    };
    match &*e.name.local {
        "option" => return choice::is_disabled(dom, n),
        "optgroup" => return dom.has_attr(n, &local_name!("disabled")),
        "button" | "input" | "select" | "textarea" | "fieldset" => {}
        _ if is_form_associated(dom, n) => {}
        _ => return false,
    }
    if dom.has_attr(n, &local_name!("disabled")) {
        return true;
    }
    dom.nearest(Near::Disabled, n).is_some()
}

// ---- Whose it is ----

/// The form a control belongs to.
pub fn owner(p: &Page, n: NodeId) -> Option<NodeId> {
    let dom = &p.dom;
    let is_form = |&f: &NodeId| dom.is_html(f, &local_name!("form"));
    let listed = is_listed(dom, n);
    if !listed && !dom.is_html(n, &local_name!("img")) {
        return dom.nearest(Near::Form, n);
    }
    if listed && dom.node(n).connected {
        if let Some(id) = dom.attr(n, &local_name!("form")) {
            let named = dom.by_id(dom.root(n), id);
            return named.and_then(|f| dom.meant_by(f)).filter(is_form);
        }
    }
    let given = p
        .part_ref::<Controls>()
        .and_then(|c| c.owners.get(&n))
        .copied()
        // Nobody tells when they are parted outside a page.
        .filter(|&f| dom.node(n).connected || dom.root(n) == dom.root(f));
    given.or_else(|| dom.nearest(Near::Form, n))
}
/// Told by the parser which form a control was read inside of.
pub fn associate(p: &mut Page, pairs: Vec<(NodeId, NodeId)>) {
    for (n, form) in pairs {
        // Only what the tree does not show by itself is worth remembering.
        let shown = p.dom.nearest(Near::Form, n);
        if shown != Some(form) && p.dom.root(n) == p.dom.root(form) {
            p.part::<Controls>().owners.insert(n, form);
        }
    }
}
/// A form has another `id`, and with that perhaps other controls.
pub fn renamed(p: &mut Page, ids: [Option<&Text>; 2]) {
    let Some(c) = p.part_ref::<Controls>() else {
        return;
    };
    let named = |n: NodeId| {
        let id = p.dom.attr(n, &local_name!("form"));
        id.is_some() && ids.contains(&id)
    };
    let checked = c.all.iter().filter(|x| x.1.checked == Some(true));
    let all: Vec<NodeId> = checked.map(|x| *x.0).filter(|&n| named(n)).collect();
    for n in all {
        placed(p, n);
    }
}
/// Something was taken out of a tree, and with it perhaps a control from its
/// form.
pub fn taken(p: &mut Page, top: NodeId) {
    let Some(c) = p.part_ref::<Controls>() else {
        return;
    };
    if c.all.is_empty() && c.owners.is_empty() {
        return;
    }
    // A page may have very many controls, and little is taken out at a time.
    let (mut checked, mut apart, mut has_form) = (Vec::new(), Vec::new(), false);
    for n in std::iter::once(top).chain(p.dom.descendants(top)) {
        let Some(e) = p.dom.element(n) else { continue };
        has_form |= e.name.local == local_name!("form") && e.name.ns == ns!(html);
        // A radio button that named its form may now be in a group with others.
        if c.all.get(&n).is_some_and(|x| x.checked == Some(true))
            && p.dom.has_attr(n, &local_name!("form"))
        {
            checked.push(n);
        }
        let form = c.owners.get(&n);
        if form.is_some_and(|&f| !p.dom.contains(top, f)) {
            apart.push(n);
        }
    }
    if has_form {
        let left = c.owners.iter();
        let left = left.filter(|(&n, &f)| !p.dom.contains(top, n) && p.dom.contains(top, f));
        apart.extend(left.map(|x| *x.0));
    }
    for n in checked {
        leave_alone(p, n);
    }
    for n in apart {
        p.part::<Controls>().owners.remove(&n);
    }
}

/// The controls a form lists, in the order of the tree.
pub fn controls_of(p: &Page, form: NodeId) -> Vec<NodeId> {
    let dom = &p.dom;
    if targets::outermost(dom, form) != dom.root(form) {
        let all = targets::around(dom, form).into_iter();
        return all
            .filter(|&n| is_listed(dom, n) && owner(p, n) == Some(form))
            .collect();
    }
    dom.descendants(dom.root(form))
        .filter(|&n| is_listed(dom, n) && owner(p, n) == Some(form))
        .collect()
}
/// `form.elements`, which leaves out image buttons for old reasons.
fn listed_in(p: &Page, form: NodeId) -> Vec<NodeId> {
    let mut all = controls_of(p, form);
    all.retain(|&n| !(is_input(&p.dom, n) && input_type(&p.dom, n) == Type::Image));
    all
}

// ---- Values ----

fn without_newlines(t: &Text) -> Text {
    if t.units().all(|u| u != 10 && u != 13) {
        return t.clone();
    }
    Text::from_units(t.units().filter(|&u| u != 10 && u != 13).collect())
}
/// Every kind of line end as a line feed.
pub fn plain_newlines(t: &Text) -> Text {
    if t.units().all(|u| u != 13) {
        return t.clone();
    }
    let mut out = Vec::with_capacity(t.len());
    let mut u = t.units().peekable();
    while let Some(c) = u.next() {
        if c == 13 {
            u.next_if_eq(&10);
            out.push(10);
        } else {
            out.push(c);
        }
    }
    Text::from_units(out)
}
/// What a control makes of any text it is given.
pub fn sanitized(p: &Page, n: NodeId, t: &Text) -> Text {
    if is_text_area(&p.dom, n) {
        return plain_newlines(t);
    }
    sanitize(&p.dom, n, input_type(&p.dom, n), t)
}
/// What a type makes of any text it is given.
fn sanitize(dom: &Dom, n: NodeId, ty: Type, t: &Text) -> Text {
    let kept = |good: bool| if good { t.clone() } else { Text::new() };
    match ty {
        Type::Text | Type::Search | Type::Tel | Type::Password => without_newlines(t),
        Type::Url => without_newlines(t).trimmed(),
        Type::Email => {
            let t = without_newlines(t);
            if !dom.has_attr(n, &local_name!("multiple")) {
                return plain_host(&t.trimmed().to_str()).into();
            }
            let all = t.to_str();
            let parts: Vec<String> = all
                .split(',')
                .map(|s| plain_host(s.trim_matches(['\t', '\n', '\x0C', '\r', ' '])))
                .collect();
            Text::from(parts.join(","))
        }
        Type::Number => kept(number::valid_real(t).is_some()),
        Type::DateTime => dates::date_time(&t.to_str())
            .and_then(dates::date_time_text)
            .map_or_else(Text::new, Text::from),
        _ if ty.is_temporal() => kept(to_number(ty, t).is_some()),
        Type::Range => in_range(dom, n, number::valid_real(t)),
        Type::Color => {
            let alpha = dom.has_attr(n, &LocalName::from("alpha"));
            let space = dom.attr(n, &LocalName::from("colorspace"));
            let wide = crate::reflect::COLOR_SPACE.say(space) == Some("display-p3");
            crate::color::held(t, alpha, wide).into()
        }
        _ => t.clone(),
    }
}
/// Writes the host of an email address in the letters the network knows.
fn plain_host(s: &str) -> String {
    match s.split_once('@') {
        Some((name, host)) if !host.is_ascii() => match crate::idna::to_ascii(host) {
            Some(host) => format!("{name}@{host}"),
            None => s.into(),
        },
        _ => s.into(),
    }
}
/// Fits a number to a range control, which can only hold what it can show.
fn in_range(dom: &Dom, n: NodeId, x: Option<f64>) -> Text {
    let l = Limits::of(dom, n, Type::Range);
    let (min, max) = (l.min.unwrap_or(0.0), l.max.unwrap_or(100.0));
    let mut y = x.unwrap_or(if max < min {
        min
    } else {
        min + (max - min) / 2.0
    });
    if y > max {
        y = max;
    }
    if y < min {
        y = min;
    }
    if l.is_off(y) {
        let up = l.next(y);
        let down = l.last(y);
        y = match () {
            () if up > max => down,
            () if down < min => up,
            () if y - down < up - y => down,
            () => up,
        };
        if max < min {
            y = min;
        }
    }
    number::to_text(y).into()
}

/// The live value, as `value` gives it, of an input or text area.
pub fn value_of(p: &Page, n: NodeId) -> Text {
    let dom = &p.dom;
    let own = state(p, n).and_then(|c| c.value.as_ref());
    if is_text_area(dom, n) {
        return match own {
            Some(t) => t.clone(),
            None => plain_newlines(&dom.child_text(n)),
        };
    }
    let ty = input_type(dom, n);
    let attr = dom.attr(n, &local_name!("value"));
    match ty.mode() {
        Mode::Value => match own {
            Some(t) => t.clone(),
            None => sanitize(dom, n, ty, attr.unwrap_or(&Text::new())),
        },
        Mode::Default => attr.cloned().unwrap_or_default(),
        Mode::On => attr.cloned().unwrap_or_else(|| "on".into()),
        Mode::FileName => Text::new(),
    }
}
/// Controls whose own text decides which way they run.
pub fn shows_own_text(dom: &Dom, n: NodeId) -> bool {
    is_text_area(dom, n)
        || (is_input(dom, n)
            && matches!(
                input_type(dom, n),
                Type::Hidden
                    | Type::Text
                    | Type::Search
                    | Type::Tel
                    | Type::Url
                    | Type::Email
                    | Type::Password
                    | Type::Submit
                    | Type::Reset
                    | Type::Button
            ))
}
/// Gives an input or text area a value. The cursor goes to its end when it is
/// a new one.
pub fn set_value(p: &mut Page, n: NodeId, t: &Text) {
    if put_value(p, n, t) {
        crate::value_range::replaced(p, n);
    }
}
/// The same when the new value is the old one with so much taken out of it at a
/// place, and something else put there.
pub fn splice_value(p: &mut Page, n: NodeId, t: &Text, at: u32, removed: u32) {
    let old = value_of(p, n).len() as u32;
    if put_value(p, n, t) {
        // Of what was put in, some may not have been fit for the field.
        let kept = old.saturating_sub(removed);
        let added = (value_of(p, n).len() as u32).saturating_sub(kept);
        crate::value_range::edited(p, n, at, removed, added);
    }
}
/// The same when nobody says what was done to it, as when an edit is undone or a
/// keyboard hands over all of the text: then it is another in one place only.
pub fn rewrite_value(p: &mut Page, n: NodeId, t: &Text) {
    let old = value_of(p, n);
    if put_value(p, n, t) {
        let new = value_of(p, n);
        crate::value_range::compared(p, n, &old, &new);
    }
}
/// Says whether it is another value than before.
fn put_value(p: &mut Page, n: NodeId, t: &Text) -> bool {
    let old = value_of(p, n);
    let new = sanitized(p, n, t);
    let is_new = new != old;
    let c = control(p, n);
    c.dirty = true;
    c.by_user = false;
    c.draft = None;
    if is_new {
        c.start = new.len() as u32;
        c.end = c.start;
        c.way = Way::None;
    }
    c.value = Some(new);
    // Lists and selectors may ask about values.
    turned(p);
    crate::boxes::refilled(p, n);
    is_new
}

pub fn is_checked(p: &Page, n: NodeId) -> bool {
    state(p, n)
        .and_then(|c| c.checked)
        .unwrap_or_else(|| p.dom.has_attr(n, &local_name!("checked")))
}
pub fn can_be_checked(ty: Type) -> bool {
    matches!(ty, Type::Checkbox | Type::Radio)
}
/// Ticks a box or not for a moment, and gives back what it was.
pub fn swap_tick(p: &mut Page, n: NodeId, on: &mut bool) {
    let was = is_checked(p, n);
    control(p, n).checked = Some(*on);
    turned(p);
    *on = was;
}
fn set_checked(p: &mut Page, n: NodeId, on: bool) {
    // A same-value script assignment still sets the dirty flag and
    // overrides the default. Only an effective change invalidates layout.
    if is_checked(p, n) != on {
        crate::css::motion::ticked(p, n, !on);
        turned(p);
    }
    control(p, n).checked = Some(on);
    if on {
        leave_alone(p, n);
    }
}
/// The other radio buttons of the group.
pub fn group(p: &Page, n: NodeId) -> Vec<NodeId> {
    let mut found = group_where(p, n, |_| true);
    if p.dom.node(n).connected {
        p.dom.sort(&mut found, |&n| n);
    }
    found
}
/// Those of them for which `is` holds, in no order.
fn group_where(p: &Page, n: NodeId, is: impl Fn(NodeId) -> bool) -> Vec<NodeId> {
    let dom = &p.dom;
    let name = dom.attr(n, &local_name!("name"));
    let Some(name) = name.filter(|t| !t.is_empty()) else {
        return Vec::new();
    };
    if !is_input(dom, n) || input_type(dom, n) != Type::Radio {
        return Vec::new();
    }
    let form = owner(p, n);
    let top = dom.root(n);
    let is_other = |&x: &NodeId| {
        x != n
            && is(x)
            && is_input(dom, x)
            && dom.attr(x, &local_name!("name")) == Some(name)
            && input_type(dom, x) == Type::Radio
            && owner(p, x) == form
    };
    if !dom.node(n).connected {
        return dom.descendants(top).filter(is_other).collect();
    }
    let mut found: Vec<NodeId> = dom.with_name(name).filter(is_other).collect();
    found.retain(|&x| dom.root(x) == top);
    found
}
/// Unticks the others of a radio button that is ticked.
fn leave_alone(p: &mut Page, n: NodeId) {
    if !is_checked(p, n) {
        return;
    }
    // Hardly any of them is, and there may be very many.
    for x in group_where(p, n, |x| is_checked(p, x)) {
        crate::css::motion::ticked(p, x, true);
        control(p, x).checked = Some(false);
    }
}

// ---- Numbers behind values ----

/// The number an input's text stands for, in the unit its steps are counted in.
pub fn to_number(ty: Type, t: &Text) -> Option<f64> {
    let s = t.to_str();
    match ty {
        Type::Date => dates::date(&s),
        Type::Month => dates::month(&s),
        Type::Week => dates::week(&s),
        Type::Time => dates::time(&s),
        Type::DateTime => dates::date_time(&s),
        Type::Number | Type::Range => number::real(t),
        _ => None,
    }
}
fn from_number(ty: Type, x: f64) -> Text {
    let s = match ty {
        Type::Date => dates::date_text(x),
        Type::Month => dates::month_text(x),
        Type::Week => dates::week_text(x),
        Type::Time => dates::time_text(x),
        Type::DateTime => dates::date_time_text(x),
        _ => Some(number::to_text(x)),
    };
    s.map_or_else(Text::new, Text::from)
}

/// What an input's value is measured by.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub min: Option<f64>,
    pub max: Option<f64>,
    /// `None` when any value will do.
    pub step: Option<f64>,
    base: f64,
}
/// How many digits a number has behind the point.
fn places(x: f64) -> i64 {
    let s = number::to_text(x);
    let (digits, power) = s.split_once('e').unwrap_or((&s, "0"));
    let behind = digits.split_once('.').map_or(0, |d| d.1.len()) as i64;
    (behind - power.parse::<i64>().unwrap_or(0)).max(0)
}
/// A number as so many units of a certain digit behind the point, if it is
/// neither too large nor too fine for that.
fn in_digits(x: f64, behind: i64) -> Option<i128> {
    if !x.is_finite() {
        return None;
    }
    let s = number::to_text(x);
    let (digits, power) = s.split_once('e').unwrap_or((&s, "0"));
    let more = behind - digits.split_once('.').map_or(0, |d| d.1.len()) as i64;
    let more = u32::try_from(more + power.parse::<i64>().ok()?).ok()?;
    let n: i128 = digits.replacen('.', "", 1).parse().ok()?;
    // Half the room, so that the difference of two fits.
    let n = n.checked_mul(10_i128.checked_pow(more)?)?;
    (n.unsigned_abs() < 1 << 126).then_some(n)
}

impl Limits {
    pub fn of(dom: &Dom, n: NodeId, ty: Type) -> Limits {
        let read = |name: LocalName| dom.attr(n, &name).and_then(|t| to_number(ty, t));
        let (own_min, own_max) = (read(local_name!("min")), read(local_name!("max")));
        let range = ty == Type::Range;
        let (scale, usual) = match ty {
            Type::Date => (86_400_000.0, 1.0),
            Type::Week => (604_800_000.0, 1.0),
            Type::Time | Type::DateTime => (1000.0, 60.0),
            _ => (1.0, 1.0),
        };
        let step = match dom.attr(n, &local_name!("step")) {
            Some(t) if t.eq_ignore_case("any") => None,
            t => {
                let x = t.and_then(number::real).filter(|&x| x > 0.0);
                let whole = matches!(ty, Type::Date | Type::Month | Type::Week);
                let x = x.map(|x| if whole { x.round().max(1.0) } else { x });
                Some(x.unwrap_or(usual) * scale)
            }
        };
        let start = if ty == Type::Week {
            -259_200_000.0
        } else {
            0.0
        };
        Limits {
            min: own_min.or(range.then_some(0.0)),
            max: own_max.or(range.then_some(100.0)),
            step,
            base: own_min
                .or_else(|| read(local_name!("value")))
                .unwrap_or(start),
        }
    }
    /// Whether a value is between two steps.
    pub fn is_off(&self, x: f64) -> bool {
        let Some(step) = self.step else { return false };
        // Counted in the last digit that any of them has, nothing is lost.
        let last = [x, self.base, step].into_iter().map(places).max();
        let whole = |x: f64| in_digits(x, last?);
        if let (Some(x), Some(base), Some(step)) = (whole(x), whole(self.base), whole(step)) {
            return step != 0 && (x - base) % step != 0;
        }
        let gone = ((x - self.base) / step).abs();
        // Beyond this there is nothing between two whole numbers.
        if gone >= 9_007_199_254_740_992.0 {
            return false;
        }
        let off = (gone - gone.round()).abs();
        // Tenths and the like are never exact, so a hair does not count.
        off > (gone * f64::EPSILON * 4.0).max(1e-9)
    }
    fn at(&self, k: f64) -> f64 {
        let step = self.step.unwrap_or(1.0);
        let x = self.base + k * step;
        // As many digits as went in, or 0.1 three times would not be 0.3.
        let n = places(step).max(places(self.base));
        if n > 17 || x.abs() > 1e15 {
            return x;
        }
        format!("{x:.*}", n as usize).parse().unwrap_or(x)
    }
    /// The first step above a value that is between two.
    fn next(&self, x: f64) -> f64 {
        self.at(((x - self.base) / self.step.unwrap_or(1.0)).ceil())
    }
    fn last(&self, x: f64) -> f64 {
        self.at(((x - self.base) / self.step.unwrap_or(1.0)).floor())
    }
    fn at_or_above(&self, x: f64) -> f64 {
        if self.is_off(x) {
            self.next(x)
        } else {
            x
        }
    }
    fn at_or_below(&self, x: f64) -> f64 {
        if self.is_off(x) {
            self.last(x)
        } else {
            x
        }
    }
}

// ---- When something changes ----

fn is_control_attr(name: &LocalName) -> bool {
    matches!(
        &**name,
        "type"
            | "value"
            | "checked"
            | "name"
            | "form"
            | "min"
            | "max"
            | "step"
            | "multiple"
            | "alpha"
            | "colorspace"
    )
}
pub fn attribute_changed(
    vm: &mut Vm,
    n: NodeId,
    name: &LocalName,
    old: Option<&Text>,
    new: Option<&Text>,
) -> Res<()> {
    let p = page(vm);
    if !is_control_attr(name) || !is_input(&p.dom, n) {
        return Ok(());
    }
    let ty = input_type(&p.dom, n);
    match &**name {
        "type" => type_changed(p, n, type_of_word(old), ty),
        "value" => {
            if state(p, n).is_none_or(|c| !c.dirty) && old != new {
                crate::value_range::replaced(p, n);
            }
            if let Some(c) = p.part::<Controls>().all.get_mut(&n) {
                if !c.dirty {
                    c.value = None;
                    let len = value_of(p, n).len() as u32;
                    let c = control(p, n);
                    (c.start, c.end) = (c.start.min(len), c.end.min(len));
                }
            }
        }
        "checked" if old.is_some() != new.is_some() => {
            let dirty = state(p, n).is_some_and(|c| c.checked_dirty);
            if !dirty {
                if let Some(c) = p.part::<Controls>().all.get_mut(&n) {
                    c.checked = None;
                }
                if ty == Type::Radio {
                    leave_alone(p, n);
                }
            }
        }
        "name" | "form" if ty == Type::Radio => leave_alone(p, n),
        "min" | "max" | "step" | "multiple" | "alpha" | "colorspace"
            if matches!(ty, Type::Range | Type::Email | Type::Color) =>
        {
            if let Some(t) = state(p, n).and_then(|c| c.value.clone()) {
                let t = sanitize(&p.dom, n, ty, &t);
                let c = control(p, n);
                c.value = Some(t);
                c.draft = None;
            }
        }
        _ => {}
    }
    Ok(())
}
fn type_changed(p: &mut Page, n: NodeId, from: Type, to: Type) {
    if from == to {
        return;
    }
    crate::value_range::let_go(p, n);
    if to.can_be_read_only() && !from.can_be_read_only() {
        crate::focus::is_written_in(p, n);
    }
    let attr = p.dom.attr(n, &local_name!("value")).cloned();
    let own = state(p, n).and_then(|c| c.value.clone());
    // What it was, before the new type has its say.
    let was = match from.mode() {
        Mode::Value => own
            .clone()
            .unwrap_or_else(|| sanitize(&p.dom, n, from, attr.as_ref().unwrap_or(&Text::new()))),
        _ => Text::new(),
    };
    let has_state = state(p, n).is_some();
    if has_state {
        control(p, n).draft = None;
    }
    match (from.mode(), to.mode()) {
        (Mode::Value, Mode::Default | Mode::On) => {
            if !was.is_empty() {
                p.dom.set_attr(n, local_name!("value"), was);
            }
            if has_state {
                control(p, n).value = None;
            }
        }
        (Mode::Value, Mode::Value) => {
            let new = sanitize(&p.dom, n, to, &was);
            let plain = sanitize(&p.dom, n, to, attr.as_ref().unwrap_or(&Text::new()));
            let dirty = state(p, n).is_some_and(|c| c.dirty);
            if dirty || (own.is_some() && new != plain) {
                control(p, n).value = Some(new);
            }
        }
        (_, Mode::Value) => {
            if has_state {
                let c = control(p, n);
                c.value = None;
                c.dirty = false;
            }
        }
        (_, Mode::FileName) if has_state => {
            control(p, n).value = None;
        }
        _ => {}
    }
    if to.has_selection() && !from.has_selection() && has_state {
        let c = control(p, n);
        (c.start, c.end, c.way) = (0, 0, Way::None);
    }
    if to == Type::Radio {
        leave_alone(p, n);
    }
}
/// Getting a form owner can change the group of a radio button even when
/// its form is not in a document. Without an owner, insertion into a
/// detached tree alone must leave the other buttons as they were.
pub fn placed_apart(p: &mut Page, parent: NodeId, added: &[NodeId]) {
    let dom = &p.dom;
    if added.is_empty() || dom.node(parent).connected {
        return;
    }
    if !dom.is_html(parent, &local_name!("form")) && dom.nearest(Near::Form, parent).is_none() {
        return;
    }
    let radios: Vec<_> = added
        .iter()
        .copied()
        .filter(|&n| dom.parent(n) == Some(parent))
        .flat_map(|n| std::iter::once(n).chain(dom.descendants(n)))
        .filter(|&n| is_input(dom, n) && input_type(dom, n) == Type::Radio && is_checked(p, n))
        .collect();
    // The last checked button in a fragment wins.
    for n in radios.into_iter().rev() {
        leave_alone(p, n);
    }
}
/// A control came into a tree.
pub fn placed(p: &mut Page, n: NodeId) {
    if is_input(&p.dom, n) && input_type(&p.dom, n) == Type::Radio {
        leave_alone(p, n);
    }
}
pub fn cloned(p: &mut Page, from: NodeId, to: NodeId) {
    let c = p.part::<Controls>();
    if let Some(old) = c.all.get(&from) {
        let copy = Control {
            draft: None,
            error: Text::new(),
            start: 0,
            end: 0,
            way: Way::None,
            ..old.clone()
        };
        c.all.insert(to, copy);
    }
    if let Some(&f) = c.files.get(&from) {
        c.files.insert(to, f);
    }
}

// ---- Interfaces ----

pub static CONTROLS_COLLECTION: Interface = Interface {
    name: "HTMLFormControlsCollection",
    parent: Some(&HTML_COLLECTION),
    methods: &[op("namedItem", 1, |vm, c| {
        let Some((form, _)) = crate::lists::special_of(vm, c.this) else {
            return illegal_this(vm);
        };
        crate::idl::need(vm, c, 1)?;
        let v = c.arg(vm, 0);
        let name = conv::text(vm, v)?;
        Ok(named(vm, form, &name).unwrap_or(Value::NULL))
    })],
    ..INTERFACE
};

/// Methods and attributes that all controls with a value to check have.
fn checked_members(vm: &mut Vm, i: &'static Interface) {
    let proto = crate::idl::install(vm, i);
    crate::idl::members(vm, proto, validity::ATTRS, validity::METHODS);
}

pub fn install(vm: &mut Vm) {
    validity::install(vm);
    choice::install(vm);
    crate::submit::install(vm);
    crate::idl::install(vm, &CONTROLS_COLLECTION);
    // `for ... of` walks over the options and the controls.
    for i in [&crate::html::FORM, &SELECT] {
        let proto = crate::idl::install(vm, i);
        crate::lists::iterable_values(vm, i, proto);
    }
    for i in [
        &BUTTON, &INPUT, &TEXT_AREA, &SELECT, &OUTPUT, &FIELD_SET, &OBJECT,
    ] {
        checked_members(vm, i);
    }
    for i in [
        &BUTTON, &INPUT, &TEXT_AREA, &SELECT, &OUTPUT, &FIELD_SET, &OBJECT, &LABEL, &LEGEND,
        &OPTION,
    ] {
        let proto = crate::idl::install(vm, i);
        crate::idl::members(vm, proto, &[ro("form", form)], &[]);
    }
    for i in [
        &BUTTON, &INPUT, &TEXT_AREA, &SELECT, &OUTPUT, &METER, &PROGRESS,
    ] {
        let proto = crate::idl::install(vm, i);
        crate::idl::members(vm, proto, &[ro("labels", labels)], &[]);
    }
    let add = |vm: &mut Vm, i, attrs: &[_], methods: &[_]| {
        let proto = crate::idl::install(vm, i);
        crate::idl::members(vm, proto, attrs, methods);
    };
    add(
        vm,
        &INPUT,
        &[
            rw("value", input_value, set_input_value),
            rw("checked", checked, set_checked_by_script).with(0),
            rw("indeterminate", checked, set_checked_by_script).with(1),
            rw("valueAsNumber", as_number, set_as_number),
            rw("valueAsDate", as_date, set_as_date),
            rw("files", files, set_files),
            ro("list", list),
            rw("selectionStart", selection, set_selection).with(0),
            rw("selectionEnd", selection, set_selection).with(1),
            rw("selectionDirection", selection, set_selection).with(2),
        ],
        &[
            op("stepUp", 0, step).with(0),
            op("stepDown", 0, step).with(1),
            op("select", 0, select_all),
            op("setSelectionRange", 2, set_range),
            op("setRangeText", 1, set_range_text),
            op("createValueRange", 2, value_range),
            op("showPicker", 0, show_picker),
        ],
    );
    add(
        vm,
        &TEXT_AREA,
        &[
            rw("value", area_value, set_area_value),
            rw("defaultValue", area_default, set_area_default),
            ro("textLength", |vm, c| {
                let n = this_is(vm, c, &TEXT_AREA)?;
                Ok(Value::from_usize(value_of(page(vm), n).len()))
            }),
            ro("type", |vm, c| {
                this_is(vm, c, &TEXT_AREA)?;
                Ok(vm.new_str("textarea"))
            }),
            rw("selectionStart", selection, set_selection).with(0),
            rw("selectionEnd", selection, set_selection).with(1),
            rw("selectionDirection", selection, set_selection).with(2),
        ],
        &[
            op("select", 0, select_all),
            op("setSelectionRange", 2, set_range),
            op("setRangeText", 1, set_range_text),
            op("createValueRange", 2, value_range),
        ],
    );
    add(vm, &LABEL, &[ro("control", label_control)], &[]);
    add(
        vm,
        &FIELD_SET,
        &[
            ro("type", |vm, c| {
                this_is(vm, c, &FIELD_SET)?;
                Ok(vm.new_str("fieldset"))
            }),
            ro("elements", |vm, c| {
                let n = this_is(vm, c, &FIELD_SET)?;
                let (Some(o), slot) = (c.this.as_object(), page(vm).slots.elements) else {
                    return illegal_this(vm);
                };
                same(vm, o, slot, |vm| {
                    let q = Query::Below(n, Rc::new(is_listed));
                    Ok(new_list(vm, &HTML_COLLECTION, q))
                })
            }),
        ],
        &[],
    );
    add(
        vm,
        &OUTPUT,
        &[
            rw("value", output_value, set_output_value).with(0),
            rw("defaultValue", output_value, set_output_value).with(1),
            ro("type", |vm, c| {
                this_is(vm, c, &OUTPUT)?;
                Ok(vm.new_str("output"))
            }),
        ],
        &[],
    );
    add(
        vm,
        &FORM,
        &[
            ro("elements", form_elements),
            ro("length", |vm, c| {
                let n = this_is(vm, c, &FORM)?;
                Ok(Value::from_usize(listed_in(page(vm), n).len()))
            }),
        ],
        &[],
    );
    add(
        vm,
        &DATA_LIST,
        &[ro("options", |vm, c| {
            let n = this_is(vm, c, &DATA_LIST)?;
            let (Some(o), slot) = (c.this.as_object(), page(vm).slots.options) else {
                return illegal_this(vm);
            };
            same(vm, o, slot, |vm| {
                let q = Query::Below(n, Rc::new(|d, n| d.is_html(n, &local_name!("option"))));
                Ok(new_list(vm, &HTML_COLLECTION, q))
            })
        })],
        &[],
    );
    add(vm, &PROGRESS, &[ro("position", progress_position)], &[]);
    add(
        vm,
        &RADIO_NODE_LIST,
        &[rw("value", radio_value, set_radio_value)],
        &[],
    );
}

// ---- Owners and labels ----

fn form(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = conv::this_element(vm, c)?;
    let p = page(vm);
    let dom = &p.dom;
    let f = match dom.local(n).map(|l| &**l) {
        Some("label") => controlled(dom, n).and_then(|x| form_owner(p, x)),
        Some("legend") => dom
            .parent(n)
            .filter(|&f| dom.is_html(f, &local_name!("fieldset")))
            .and_then(|f| form_owner(p, f)),
        Some("option") => choice::select_of(dom, n).and_then(|s| form_owner(p, s)),
        Some(_) if is_listed(dom, n) => form_owner(p, n),
        _ => return illegal_this(vm),
    };
    let f = f.map(|f| targets::seen_from(dom, n, f));
    Ok(wrap_or_null(vm, f))
}
/// The control a label is for.
pub fn controlled(dom: &Dom, label: NodeId) -> Option<NodeId> {
    if let Some(id) = dom.attr(label, &local_name!("for")) {
        return dom
            .by_id(dom.root(label), id)
            .and_then(|n| dom.meant_by(n))
            .filter(|&n| is_labelable(dom, n));
    }
    let mut meant = { dom.descendants(label) }.filter_map(|n| dom.meant_by(n));
    meant.find(|&n| is_labelable(dom, n))
}
fn label_control(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_is(vm, c, &LABEL)?;
    let dom = &page(vm).dom;
    let found = controlled(dom, n).map(|x| targets::seen_from(dom, n, x));
    Ok(wrap_or_null(vm, found))
}
fn labels(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = conv::this_element(vm, c)?;
    let p = page(vm);
    if !is_labelable(&p.dom, n) {
        if is_input(&p.dom, n) {
            return Ok(Value::NULL);
        }
        return illegal_this(vm);
    }
    let (Some(o), slot) = (c.this.as_object(), page(vm).slots.labels) else {
        return illegal_this(vm);
    };
    same(vm, o, slot, |vm| {
        Ok(new_list(
            vm,
            &NODE_LIST,
            Query::Other(n, Rc::new(labels_of)),
        ))
    })
}
/// The labels that are for a control, in the order of the tree.
pub fn labels_of(p: &Page, n: NodeId) -> Vec<NodeId> {
    let dom = &p.dom;
    targets::around(dom, n)
        .into_iter()
        .filter(|&l| dom.is_html(l, &local_name!("label")) && controlled(dom, l) == Some(n))
        .collect()
}

// ---- form.elements and names on the form itself ----

static CONTROLS: crate::lists::Special = crate::lists::Special {
    items: listed_in,
    named: Some(named),
    set: None,
};
fn form_elements(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_is(vm, c, &FORM)?;
    let (Some(o), slot) = (c.this.as_object(), page(vm).slots.elements) else {
        return illegal_this(vm);
    };
    same(vm, o, slot, |vm| {
        Ok(new_list(
            vm,
            &CONTROLS_COLLECTION,
            Query::Special(n, &CONTROLS),
        ))
    })
}
fn has_name(dom: &Dom, n: NodeId, name: &Text) -> bool {
    dom.attr(n, &local_name!("id")) == Some(name) || dom.attr(n, &local_name!("name")) == Some(name)
}
fn one_or_list(
    vm: &mut Vm,
    form: NodeId,
    name: &Text,
    found: Vec<NodeId>,
    images: bool,
) -> Option<Value> {
    let all = if images { images_of } else { listed_in };
    match found[..] {
        [] => None,
        [one] => Some(wrap(vm, one)),
        _ => {
            let name = name.clone();
            let q = Query::Other(
                form,
                Rc::new({
                    let name = name.clone();
                    move |p, form| {
                        let mut found = all(p, form);
                        found.retain(|&n| has_name(&p.dom, n, &name));
                        found
                    }
                }),
            );
            // Asked again, it is the same list.
            let key = (form, name, images);
            if let Some(&v) = page(vm).part::<Controls>().lists.get(&key) {
                return Some(v);
            }
            let v = new_list(vm, &RADIO_NODE_LIST, q);
            page(vm).part::<Controls>().lists.insert(key, v);
            Some(v)
        }
    }
}
/// The control of a form with this name, or a list of them.
fn named(vm: &mut Vm, form: NodeId, name: &Text) -> Option<Value> {
    if name.is_empty() {
        return None;
    }
    let p = page(vm);
    let mut found = listed_in(p, form);
    found.retain(|&n| has_name(&p.dom, n, name));
    one_or_list(vm, form, name, found, false)
}
fn images_of(p: &Page, form: NodeId) -> Vec<NodeId> {
    let dom = &p.dom;
    dom.descendants(dom.root(form))
        .filter(|&n| dom.is_html(n, &local_name!("img")) && owner(p, n) == Some(form))
        .collect()
}
/// `form.email`: controls first, then images, then names of the past.
pub fn form_named(vm: &mut Vm, form: NodeId, name: &Text) -> Option<Value> {
    if name.is_empty() {
        return None;
    }
    let p = page(vm);
    // Scripts ask a form for its own members all the time, and there is no
    // need to look through the page for controls that are called like them.
    let none = p.dom.node(form).connected
        && p.dom.with_id(name).is_empty()
        && p.dom.with_name(name).next().is_none();
    let mut found = match none {
        true => Vec::new(),
        false => listed_in(p, form),
    };
    found.retain(|&n| has_name(&p.dom, n, name));
    let images = found.is_empty();
    if images && !none {
        found = images_of(p, form);
        found.retain(|&n| has_name(&p.dom, n, name));
    }
    let past = p.part::<Controls>().past_names.entry(form).or_default();
    if let [one] = found[..] {
        past.retain(|x| x.0 != *name);
        past.push((name.clone(), one));
    }
    if found.is_empty() {
        let old = past.iter().find(|x| x.0 == *name).map(|x| x.1);
        return old
            .filter(|&n| form_owner(page(vm), n) == Some(form))
            .map(|n| wrap(vm, n));
    }
    one_or_list(vm, form, name, found, images)
}
/// The names `form` answers to, for listing them.
pub fn form_names(p: &Page, form: NodeId) -> Vec<Text> {
    let dom = &p.dom;
    let mut out: Vec<Text> = Vec::new();
    let mut nodes = controls_of(p, form);
    nodes.retain(|&n| !(is_input(dom, n) && input_type(dom, n) == Type::Image));
    let images = images_of(p, form);
    if !images.is_empty() {
        nodes.extend(images);
        dom.sort(&mut nodes, |&n| n);
    }
    for n in nodes {
        for name in [local_name!("id"), local_name!("name")] {
            if let Some(t) = dom.attr(n, &name).filter(|t| !t.is_empty()) {
                if !out.contains(t) {
                    out.push(t.clone());
                }
            }
        }
    }
    out
}
pub fn form_item(p: &Page, form: NodeId, i: u32) -> Option<NodeId> {
    listed_in(p, form).get(i as usize).copied()
}
pub fn form_length(p: &Page, form: NodeId) -> usize {
    listed_in(p, form).len()
}

fn radios(vm: &mut Vm, c: &Call) -> Res<Vec<NodeId>> {
    let Some((crate::page::LIST, id)) = vm.page_thing(c.this) else {
        return illegal_this(vm);
    };
    let p = page(vm);
    let all = crate::lists::items(p, id);
    Ok(all
        .iter()
        .copied()
        .filter(|&n| is_input(&p.dom, n) && input_type(&p.dom, n) == Type::Radio)
        .collect())
}
fn radio_value(vm: &mut Vm, c: &Call) -> Res<Value> {
    let all = radios(vm, c)?;
    let p = page(vm);
    let t = all
        .into_iter()
        .find(|&n| is_checked(p, n))
        .map(|n| value_of(p, n));
    Ok(conv::value(vm, &t.unwrap_or_default()))
}
fn set_radio_value(vm: &mut Vm, c: &Call) -> Res<Value> {
    let v = c.arg(vm, 0);
    let t = conv::text(vm, v)?;
    let all = radios(vm, c)?;
    let p = page(vm);
    if let Some(n) = all.into_iter().find(|&n| value_of(p, n) == t) {
        control(p, n).checked_dirty = true;
        set_checked(p, n, true);
    }
    Ok(Value::UNDEFINED)
}

// ---- input ----

fn input_value(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_is(vm, c, &INPUT)?;
    if input_type(&page(vm).dom, n) == Type::File {
        return file_name(vm, n);
    }
    let t = value_of(page(vm), n);
    Ok(conv::value(vm, &t))
}
fn set_input_value(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_is(vm, c, &INPUT)?;
    let v = c.arg(vm, 0);
    let t = conv::text_null_empty(vm, v)?;
    match input_type(&page(vm).dom, n).mode() {
        Mode::Value => {
            let before = selection_of(page(vm), n);
            set_value(page(vm), n, &t);
            selection_moved(vm, n, before, false);
        }
        Mode::Default | Mode::On => put(vm, n, &local_name!("value"), Some(t))?,
        Mode::FileName if t.is_empty() => {
            page(vm).part::<Controls>().files.remove(&n);
        }
        Mode::FileName => {
            return Err(dom_error(
                vm,
                "InvalidStateError",
                "Only the reader can choose a file.",
            ))
        }
    }
    Ok(Value::UNDEFINED)
}
fn checked(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_is(vm, c, &INPUT)?;
    let p = page(vm);
    Ok(Value::bool(if c.data == 0 {
        is_checked(p, n)
    } else {
        state(p, n).is_some_and(|c| c.indeterminate)
    }))
}
pub(crate) fn only_checkbox(p: &Page, since: [u64; 2]) -> Option<NodeId> {
    let (n, before, after) = p.part_ref::<Controls>()?.checkbox?;
    (before == since && after == p.ticks).then_some(n)
}

fn set_checked_by_script(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_is(vm, c, &INPUT)?;
    let v = c.arg(vm, 0);
    let on = vm.truthy(v);
    let p = page(vm);
    if c.data == 0 {
        let before = p.ticks;
        control(p, n).checked_dirty = true;
        set_checked(p, n, on);
        if input_type(&p.dom, n) == Type::Checkbox && p.dom.node(n).connected {
            let after = p.ticks;
            p.part::<Controls>().checkbox = Some((n, before, after));
        }
    } else {
        let field = control(p, n);
        if field.indeterminate != on {
            field.indeterminate = on;
            turned(p);
        }
    }
    Ok(Value::UNDEFINED)
}
fn wrong_type<T>(vm: &mut Vm) -> Res<T> {
    Err(dom_error(
        vm,
        "InvalidStateError",
        "This type of control does not have that.",
    ))
}
fn as_number(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_is(vm, c, &INPUT)?;
    let p = page(vm);
    let ty = input_type(&p.dom, n);
    let x = to_number(ty, &value_of(p, n));
    Ok(Value::num(x.unwrap_or(f64::NAN)))
}
fn set_as_number(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_is(vm, c, &INPUT)?;
    let v = c.arg(vm, 0);
    let x = vm.to_number(v)?;
    if x.is_infinite() {
        return Err(vm.type_error("The value is not finite."));
    }
    let ty = input_type(&page(vm).dom, n);
    if !ty.is_numeric() {
        return wrong_type(vm);
    }
    let t = if x.is_nan() {
        Text::new()
    } else {
        from_number(ty, x)
    };
    set_value(page(vm), n, &t);
    Ok(Value::UNDEFINED)
}
fn has_date(ty: Type) -> bool {
    matches!(ty, Type::Date | Type::Month | Type::Week | Type::Time)
}
fn as_date(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_is(vm, c, &INPUT)?;
    let p = page(vm);
    let ty = input_type(&p.dom, n);
    if !has_date(ty) {
        return Ok(Value::NULL);
    }
    let Some(x) = to_number(ty, &value_of(p, n)) else {
        return Ok(Value::NULL);
    };
    let ms = if ty == Type::Month {
        dates::month_start(x)
    } else {
        x
    };
    Ok(vm.new_with(vm.intr.date_proto, Kind::date(ms)).into())
}
fn set_as_date(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_is(vm, c, &INPUT)?;
    let v = c.arg(vm, 0);
    let ms = match v.as_object().map(|o| &vm.heap.head(o).kind) {
        Some(Kind::Date(ms)) => ms.0,
        None if v.is_nullish() => f64::NAN,
        _ => return Err(vm.type_error("The value is not a Date.")),
    };
    let ty = input_type(&page(vm).dom, n);
    if !has_date(ty) {
        return wrong_type(vm);
    }
    let t = match ty {
        _ if ms.is_nan() => Text::new(),
        Type::Month => from_number(ty, dates::month_of(ms)),
        _ => from_number(ty, ms),
    };
    set_value(page(vm), n, &t);
    Ok(Value::UNDEFINED)
}
fn step(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_is(vm, c, &INPUT)?;
    let v = c.arg(vm, 0);
    let count = if v.is_undefined() {
        1.0
    } else {
        f64::from(conv::long(vm, v)?)
    };
    let p = page(vm);
    if !input_type(&p.dom, n).is_numeric() {
        return wrong_type(vm);
    }
    if !step_by(p, n, count, c.data == 1) {
        return Err(dom_error(
            vm,
            "InvalidStateError",
            "Any value will do here, so there are no steps.",
        ));
    }
    Ok(Value::UNDEFINED)
}
/// Moves a number or date by so many steps. False when it has none.
pub fn step_by(p: &mut Page, n: NodeId, count: f64, down: bool) -> bool {
    let ty = input_type(&p.dom, n);
    let l = Limits::of(&p.dom, n, ty);
    let Some(size) = l.step else { return false };
    let (low, high) = (
        l.min.map(|x| l.at_or_above(x)),
        l.max.map(|x| l.at_or_below(x)),
    );
    if let (Some(min), Some(max)) = (l.min, l.max) {
        if min > max || low.zip(high).is_some_and(|(a, b)| a > b) {
            return true;
        }
    }
    let own = to_number(ty, &value_of(p, n));
    let before = own.unwrap_or(0.0);
    let mut x = before;
    if l.is_off(x) {
        x = if down { l.last(x) } else { l.next(x) };
    } else {
        let count = if down { -count } else { count };
        x = l.at(((x - l.base) / size).round() + count);
    }
    if let Some(low) = low.filter(|&low| x < low) {
        x = low;
    }
    if let Some(high) = high.filter(|&high| x > high) {
        x = high;
    }
    let wrong_way = if down { x > before } else { x < before };
    if !wrong_way || count < 0.0 || own.is_none() {
        let t = from_number(ty, x);
        set_value(p, n, &t);
    }
    true
}
fn list(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_is(vm, c, &INPUT)?;
    let dom = &page(vm).dom;
    let found = list_of(dom, n).map(|x| targets::seen_from(dom, n, x));
    Ok(wrap_or_null(vm, found))
}
/// The `datalist` with what a page suggests for an input.
pub fn list_of(dom: &Dom, n: NodeId) -> Option<NodeId> {
    let ty = input_type(dom, n);
    let takes = !matches!(ty, Type::Hidden | Type::Password | Type::File)
        && matches!(ty.mode(), Mode::Value);
    dom.attr(n, &local_name!("list"))
        .filter(|_| takes)
        .and_then(|id| dom.by_id(dom.root(n), id))
        .and_then(|d| dom.meant_by(d))
        .filter(|&d| dom.is_html(d, &local_name!("datalist")))
}
fn show_picker(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = conv::this_element(vm, c)?;
    let p = page(vm);
    let read_only =
        p.dom.has_attr(n, &local_name!("readonly")) && input_type(&p.dom, n).can_be_read_only();
    if is_disabled(&p.dom, n) || read_only {
        return Err(dom_error(
            vm,
            "InvalidStateError",
            "The control cannot be changed.",
        ));
    }
    let is_select = p.dom.is_html(n, &local_name!("select"));
    let is_seen = crate::focus::is_shown(p, n) && crate::css::is_shown(vm, n);
    let p = page(vm);
    if is_select && !is_seen {
        return Err(dom_error(
            vm,
            "NotSupportedError",
            "The control is not shown.",
        ));
    }
    let is_free = matches!(input_type(&p.dom, n), Type::File | Type::Color);
    if !(is_input(&p.dom, n) && is_free) && crate::frame::is_strange(p) {
        return Err(dom_error(
            vm,
            "SecurityError",
            "The page around the frame is from elsewhere.",
        ));
    }
    if !crate::ui::activation(p).1 {
        return Err(dom_error(
            vm,
            "NotAllowedError",
            "The reader has not touched the page.",
        ));
    }
    if is_select && crate::picker::is_own(vm, n) {
        crate::ui::consume_activation(page(vm));
        crate::picker::open(vm, n, false)?;
        return Ok(Value::UNDEFINED);
    }
    let p = page(vm);
    if is_input(&p.dom, n) || p.dom.is_html(n, &local_name!("select")) {
        crate::ask::ask(vm, crate::ask::Ask::Picker(n));
        crate::ui::consume_activation(page(vm));
    }
    Ok(Value::UNDEFINED)
}
pub fn show_picker_op(vm: &mut Vm, c: &Call) -> Res<Value> {
    show_picker(vm, c)
}

// ---- Files ----

fn keep_files(vm: &mut Vm, n: NodeId, v: Value) {
    let any = crate::blob::files_in(vm, v).is_some_and(|f| !f.is_empty());
    page(vm).part::<Controls>().files.insert(n, (v, any));
}
pub fn has_files(p: &Page, n: NodeId) -> bool {
    p.part_ref::<Controls>()
        .and_then(|c| c.files.get(&n))
        .is_some_and(|f| f.1)
}
pub fn files_of(vm: &mut Vm, n: NodeId) -> Option<Value> {
    page(vm).part::<Controls>().files.get(&n).map(|f| f.0)
}
fn files(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_is(vm, c, &INPUT)?;
    if input_type(&page(vm).dom, n) != Type::File {
        return Ok(Value::NULL);
    }
    if let Some(v) = files_of(vm, n) {
        return Ok(v);
    }
    let v = crate::blob::new_file_list(vm, Vec::new()).into();
    keep_files(vm, n, v);
    Ok(v)
}
fn set_files(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_is(vm, c, &INPUT)?;
    let v = c.arg(vm, 0);
    if v.is_nullish() {
        return Ok(Value::UNDEFINED);
    }
    if crate::blob::files_in(vm, v).is_none() {
        return Err(vm.type_error("The value is not a FileList."));
    }
    if input_type(&page(vm).dom, n) == Type::File {
        keep_files(vm, n, v);
    }
    Ok(Value::UNDEFINED)
}
/// Gives a file field what somebody has picked for it.
pub fn pick_files(vm: &mut Vm, n: NodeId, files: &[crate::fill::Picked]) -> Res<()> {
    let dom = &page(vm).dom;
    if !is_input(dom, n) || input_type(dom, n) != Type::File || is_disabled(dom, n) {
        return Ok(());
    }
    let several = dom.has_attr(n, &local_name!("multiple"));
    let mut all = Vec::new();
    for file in files.iter().take(if several { usize::MAX } else { 1 }) {
        let blob = crate::blob::Blob {
            data: crate::blob::Bytes::shared(Arc::clone(&file.data)),
            kind: file.kind.to_ascii_lowercase(),
            file: None,
        };
        let name = Text::from(file.name.as_str());
        let file = crate::blob::new_file(vm, blob, name, file.modified);
        vm.root(file.into());
        all.push(file);
    }
    let list = crate::blob::new_file_list(vm, all).into();
    keep_files(vm, n, list);
    // The name is drawn beside the button.
    page(vm).dom.version += 1;
    crate::event::fire(vm, Target::Node(n), "input", BUBBLES)?;
    crate::event::fire(vm, Target::Node(n), "change", BUBBLES)?;
    Ok(())
}
fn file_name(vm: &mut Vm, n: NodeId) -> Res<Value> {
    let first = match files_of(vm, n) {
        Some(v) => crate::blob::files_in(vm, v).and_then(|f| f.first().copied()),
        None => None,
    };
    let Some(f) = first else {
        return Ok(vm.new_str(""));
    };
    let key = vm.intern("name");
    let name = vm.get_v(f, key)?;
    let name = vm.to_text(name)?;
    // The path is made up, for pages that cut one off.
    Ok(vm.new_str(&format!("C:\\fakepath\\{name}")))
}

// ---- textarea ----

fn area_value(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_is(vm, c, &TEXT_AREA)?;
    let t = value_of(page(vm), n);
    Ok(conv::value(vm, &t))
}
fn set_area_value(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_is(vm, c, &TEXT_AREA)?;
    let v = c.arg(vm, 0);
    let t = conv::text_null_empty(vm, v)?;
    let before = selection_of(page(vm), n);
    set_value(page(vm), n, &t);
    selection_moved(vm, n, before, false);
    Ok(Value::UNDEFINED)
}
fn area_default(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_is(vm, c, &TEXT_AREA)?;
    let t = page(vm).dom.child_text(n);
    Ok(conv::value(vm, &t))
}
fn set_area_default(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_is(vm, c, &TEXT_AREA)?;
    let v = c.arg(vm, 0);
    let t = conv::text(vm, v)?;
    page(vm).dom.set_text(n, t);
    crate::changes::settle(vm)?;
    Ok(Value::UNDEFINED)
}

// ---- The cursor ----

/// The text that a field begins with has changed. Where some of it went, the
/// cursor stays within what was left before anything new came.
pub fn children_changed(p: &mut Page, n: NodeId, added: &[NodeId], removed: &[NodeId]) {
    if is_text_area(&p.dom, n) && state(p, n).is_none_or(|c| !c.dirty) {
        crate::value_range::replaced(p, n);
    }
    let has_cursor = |c: &Control| !c.dirty && (c.start, c.end) != (0, 0);
    if removed.is_empty() || !is_text_area(&p.dom, n) || !state(p, n).is_some_and(has_cursor) {
        return;
    }
    let new = |n: &NodeId| p.dom.is_text(*n).then(|| p.dom.length(*n));
    let new: u32 = added.iter().filter_map(new).sum();
    let left = (value_of(p, n).len() as u32).saturating_sub(new);
    let c = control(p, n);
    (c.start, c.end) = (c.start.min(left), c.end.min(left));
}

/// Start, end and direction, within the value as it is now.
pub fn selection_of(p: &Page, n: NodeId) -> (u32, u32, Way) {
    let Some(c) = state(p, n) else {
        return (0, 0, Way::None);
    };
    if c.start == 0 && c.end == 0 {
        return (0, 0, c.way);
    }
    let len = value_of(p, n).len() as u32;
    (c.start.min(len), c.end.min(len), c.way)
}
/// The control a method about the cursor is for, or an error for one that has
/// none.
fn selectable(vm: &mut Vm, c: &Call) -> Res<Option<NodeId>> {
    let n = conv::this_element(vm, c)?;
    let dom = &page(vm).dom;
    if is_text_area(dom, n) {
        return Ok(Some(n));
    }
    if !is_input(dom, n) {
        return illegal_this(vm);
    }
    Ok(input_type(dom, n).has_selection().then_some(n))
}
fn selection(vm: &mut Vm, c: &Call) -> Res<Value> {
    let Some(n) = selectable(vm, c)? else {
        return Ok(Value::NULL);
    };
    let (start, end, way) = selection_of(page(vm), n);
    Ok(match c.data {
        0 => Value::from_u32(start),
        1 => Value::from_u32(end),
        _ => vm.new_str(match way {
            Way::None => "none",
            Way::Forward => "forward",
            Way::Backward => "backward",
        }),
    })
}
fn way_of(t: &Text) -> Way {
    match () {
        () if t.eq_str("forward") => Way::Forward,
        () if t.eq_str("backward") => Way::Backward,
        () => Way::None,
    }
}
fn set_selection(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = conv::this_element(vm, c)?;
    let v = c.arg(vm, 0);
    let at = if c.data == 2 {
        (0, way_of(&conv::text(vm, v)?))
    } else {
        (conv::unsigned_long(vm, v)?, Way::None)
    };
    let Some(n) = selectable(vm, c)? else {
        let _ = n;
        return wrong_type(vm);
    };
    let (start, end, way) = selection_of(page(vm), n);
    match c.data {
        0 => select_range(vm, n, at.0, end.max(at.0), way),
        1 => select_range(vm, n, start, at.0, way),
        _ => select_range(vm, n, start, end, at.1),
    }
    Ok(Value::UNDEFINED)
}
fn select_range(vm: &mut Vm, n: NodeId, start: u32, end: u32, way: Way) {
    mark(vm, n, (start, end, way), true);
}
/// Puts the cursor somewhere. `selected` when `select` is to be told as well.
pub fn mark(vm: &mut Vm, n: NodeId, (start, end, way): (u32, u32, Way), selected: bool) {
    let p = page(vm);
    let before = selection_of(p, n);
    let len = value_of(p, n).len() as u32;
    let end = end.min(len);
    let start = start.min(end);
    if before != (start, end, way) {
        let c = control(p, n);
        (c.start, c.end, c.way) = (start, end, way);
    }
    selection_moved(vm, n, before, selected);
}
/// Tells the page, a moment later, that the cursor is elsewhere.
pub fn selection_moved(vm: &mut Vm, n: NodeId, before: (u32, u32, Way), selected: bool) {
    let now = selection_of(page(vm), n);
    if now == before {
        return;
    }
    let v = wrap(vm, n);
    if selected {
        crate::task::queue(vm, |vm, v| tell(vm, v, "select"), v);
    }
    if (now.0, now.1) != (before.0, before.1) {
        crate::selection::schedule_change(vm, n);
    }
}
fn tell(vm: &mut Vm, v: Value, kind: &str) -> Res<()> {
    let n = conv::node(vm, v)?;
    crate::event::fire(vm, Target::Node(n), kind, BUBBLES).map(|_| ())
}
fn select_all(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = conv::this_element(vm, c)?;
    let dom = &page(vm).dom;
    // Email and number inputs allow selecting the entire displayed text
    // even though their selectionStart/End properties are unavailable.
    let whole = is_input(dom, n) && matches!(input_type(dom, n), Type::Email | Type::Number);
    if whole || selectable(vm, c)?.is_some() {
        // What is marked in a field is copied only while it has the focus, and
        // pages that copy something give it to a field in this way.
        if page(vm).dom.node(n).connected {
            crate::focus::focus(vm, n, false)?;
        }
        if whole {
            crate::field::mark_all(vm, n);
        } else {
            select_range(vm, n, 0, u32::MAX, Way::None);
        }
    }
    Ok(Value::UNDEFINED)
}
fn set_range(vm: &mut Vm, c: &Call) -> Res<Value> {
    conv::this_element(vm, c)?;
    crate::idl::need(vm, c, 2)?;
    let (a, b, w) = (c.arg(vm, 0), c.arg(vm, 1), c.arg(vm, 2));
    let (a, b) = (conv::unsigned_long(vm, a)?, conv::unsigned_long(vm, b)?);
    let way = if w.is_undefined() {
        Way::None
    } else {
        way_of(&conv::text(vm, w)?)
    };
    let Some(n) = selectable(vm, c)? else {
        return wrong_type(vm);
    };
    select_range(vm, n, a, b, way);
    Ok(Value::UNDEFINED)
}
fn set_range_text(vm: &mut Vm, c: &Call) -> Res<Value> {
    conv::this_element(vm, c)?;
    crate::idl::need(vm, c, 1)?;
    let v = c.arg(vm, 0);
    let new = conv::text(vm, v)?;
    if c.argc == 2 {
        return Err(vm.type_error("Both a start and an end are needed."));
    }
    let mut given = None;
    let mut mode = Text::from("preserve");
    if c.argc > 2 {
        let (a, b, m) = (c.arg(vm, 1), c.arg(vm, 2), c.arg(vm, 3));
        given = Some((conv::unsigned_long(vm, a)?, conv::unsigned_long(vm, b)?));
        if !m.is_undefined() {
            mode = conv::text(vm, m)?;
        }
        let known = ["select", "start", "end", "preserve"];
        if !known.iter().any(|k| mode.eq_str(k)) {
            return Err(vm.type_error("This is not a way to select."));
        }
    }
    let Some(n) = selectable(vm, c)? else {
        return wrong_type(vm);
    };
    let p = page(vm);
    let before = selection_of(p, n);
    let (mut sel_start, mut sel_end, _) = before;
    let (start, end) = given.unwrap_or((sel_start, sel_end));
    if start > end {
        return Err(dom_error(
            vm,
            "IndexSizeError",
            "The start is behind the end.",
        ));
    }
    let mut value = value_of(p, n);
    let len = value.len() as u32;
    let (start, end) = (start.min(len), end.min(len));
    value.splice(start as usize, (end - start) as usize, &new);
    let new_len = new.len() as u32;
    let new_end = start + new_len;
    splice_value(p, n, &value, start, end - start);
    match &*mode.to_str() {
        "select" => (sel_start, sel_end) = (start, new_end),
        "start" => (sel_start, sel_end) = (start, start),
        "end" => (sel_start, sel_end) = (new_end, new_end),
        _ => {
            let moved =
                |x: u32| (i64::from(x) + i64::from(new_len) - i64::from(end - start)) as u32;
            if sel_start > end {
                sel_start = moved(sel_start);
            } else if sel_start > start {
                sel_start = start;
            }
            if sel_end > end {
                sel_end = moved(sel_end);
            } else if sel_end > start {
                sel_end = new_end;
            }
        }
    }
    let c = control(p, n);
    (c.start, c.end, c.way) = (sel_start, sel_end, Way::None);
    selection_moved(vm, n, before, true);
    Ok(Value::UNDEFINED)
}

fn value_range(vm: &mut Vm, c: &Call) -> Res<Value> {
    conv::this_element(vm, c)?;
    crate::idl::need(vm, c, 2)?;
    match selectable(vm, c)? {
        Some(n) => crate::value_range::create(vm, c, n),
        None => Err(dom_error(
            vm,
            "NotSupportedError",
            "Nothing can be marked in this kind of field.",
        )),
    }
}

// ---- output, progress and meter ----

fn output_value(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_is(vm, c, &OUTPUT)?;
    let p = page(vm);
    let own = state(p, n)
        .and_then(|c| c.value.clone())
        .filter(|_| c.data == 1);
    let t = own.unwrap_or_else(|| p.dom.text_of(n));
    Ok(conv::value(vm, &t))
}
fn set_output_value(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_is(vm, c, &OUTPUT)?;
    let v = c.arg(vm, 0);
    let t = conv::text(vm, v)?;
    let p = page(vm);
    let own = state(p, n).and_then(|c| c.value.clone());
    if c.data == 1 {
        if own.is_some() {
            control(p, n).value = Some(t);
            return Ok(Value::UNDEFINED);
        }
    } else {
        // What it said until now is what a reset brings back.
        let old = own.unwrap_or_else(|| p.dom.text_of(n));
        control(p, n).value = Some(old);
    }
    p.dom.set_text(n, t);
    crate::changes::settle(vm)?;
    Ok(Value::UNDEFINED)
}
fn real_attr(dom: &Dom, n: NodeId, name: &str) -> Option<f64> {
    dom.attr(n, &LocalName::from(name)).and_then(number::real)
}
fn progress_max(dom: &Dom, n: NodeId) -> f64 {
    real_attr(dom, n, "max").filter(|&x| x > 0.0).unwrap_or(1.0)
}
fn progress_now(dom: &Dom, n: NodeId) -> f64 {
    let x = real_attr(dom, n, "value").unwrap_or(0.0);
    x.clamp(0.0, progress_max(dom, n))
}
pub fn progress_value(vm: &mut Vm, n: NodeId) -> Res<Value> {
    Ok(Value::num(progress_now(&page(vm).dom, n)))
}
fn progress_position(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_is(vm, c, &PROGRESS)?;
    let dom = &page(vm).dom;
    if !dom.has_attr(n, &local_name!("value")) {
        return Ok(Value::int(-1));
    }
    Ok(Value::num(progress_now(dom, n) / progress_max(dom, n)))
}
/// Minimum, maximum, value, low, high and optimum, each kept in its place.
fn meter(dom: &Dom, n: NodeId) -> [f64; 6] {
    let min = real_attr(dom, n, "min").unwrap_or(0.0);
    let max = real_attr(dom, n, "max").unwrap_or(1.0).max(min);
    let value = real_attr(dom, n, "value").unwrap_or(0.0).clamp(min, max);
    let low = real_attr(dom, n, "low").unwrap_or(min).clamp(min, max);
    let high = real_attr(dom, n, "high").unwrap_or(max).clamp(low, max);
    let best = real_attr(dom, n, "optimum")
        .unwrap_or(min + (max - min) / 2.0)
        .clamp(min, max);
    [min, max, value, low, high, best]
}
macro_rules! meters {
    ($($name:ident $i:literal)*) => {
        $(pub fn $name(vm: &mut Vm, n: NodeId) -> Res<Value> {
            Ok(Value::num(meter(&page(vm).dom, n)[$i]))
        })*
    };
}
meters! { meter_min 0 meter_max 1 meter_value 2 meter_low 3 meter_high 4 meter_optimum 5 }

// ---- autocomplete ----

const ON_FILE: &[&str] = &[
    "name",
    "honorific-prefix",
    "given-name",
    "additional-name",
    "family-name",
    "honorific-suffix",
    "nickname",
    "username",
    "new-password",
    "current-password",
    "one-time-code",
    "organization-title",
    "organization",
    "street-address",
    "address-line1",
    "address-line2",
    "address-line3",
    "address-level4",
    "address-level3",
    "address-level2",
    "address-level1",
    "country",
    "country-name",
    "postal-code",
    "cc-name",
    "cc-given-name",
    "cc-additional-name",
    "cc-family-name",
    "cc-number",
    "cc-exp",
    "cc-exp-month",
    "cc-exp-year",
    "cc-csc",
    "cc-type",
    "transaction-currency",
    "transaction-amount",
    "language",
    "bday",
    "bday-day",
    "bday-month",
    "bday-year",
    "sex",
    "url",
    "photo",
];
const TO_CALL: &[&str] = &[
    "tel",
    "tel-country-code",
    "tel-national",
    "tel-area-code",
    "tel-local",
    "tel-local-prefix",
    "tel-local-suffix",
    "tel-extension",
    "email",
    "impp",
];
/// The words of `autocomplete` when they are in order, or nothing at all.
pub fn autocomplete(vm: &mut Vm, n: NodeId) -> Res<Value> {
    let t = page(vm).dom.attr(n, &local_name!("autocomplete"));
    let words: Vec<String> = t
        .map(|t| t.to_ascii_lower().words())
        .unwrap_or_default()
        .iter()
        .map(Text::to_str)
        .collect();
    let dom = &page(vm).dom;
    let hidden = is_input(dom, n) && input_type(dom, n) == Type::Hidden;
    let s = in_order(&words, hidden).then(|| words.join(" "));
    Ok(vm.new_str(&s.unwrap_or_default()))
}
fn in_order(words: &[String], hidden: bool) -> bool {
    let mut left: Vec<&str> = words.iter().map(String::as_str).collect();
    if left == ["on"] || left == ["off"] {
        return !hidden;
    }
    if left.last() == Some(&"webauthn") {
        left.pop();
        if left.is_empty() {
            return true;
        }
    }
    let Some(field) = left.pop() else {
        return false;
    };
    let call = TO_CALL.contains(&field);
    if !call && !ON_FILE.contains(&field) {
        return false;
    }
    if call
        && matches!(
            left.last(),
            Some(&("home" | "work" | "mobile" | "fax" | "pager"))
        )
    {
        left.pop();
    }
    if matches!(left.last(), Some(&("shipping" | "billing"))) {
        left.pop();
    }
    if left.last().is_some_and(|w| w.starts_with("section-")) {
        left.pop();
    }
    left.is_empty()
}

// ---- Resetting ----

/// Puts one control back to what the HTML says.
pub fn reset(vm: &mut Vm, n: NodeId) -> Res<()> {
    let p = page(vm);
    if state(p, n).is_some_and(|c| c.dirty) {
        crate::value_range::replaced(p, n);
    }
    let marked = p.part::<Controls>().all.get(&n).map(|c| (c.start, c.end));
    turned(p);
    crate::boxes::refilled(p, n);
    match p.dom.local(n).map(|l| &**l) {
        Some("input") => {
            let c = p.part::<Controls>();
            c.files.remove(&n);
            if let Some(c) = c.all.get_mut(&n) {
                *c = Control {
                    error: std::mem::take(&mut c.error),
                    ..Control::default()
                };
            }
            leave_alone(p, n);
        }
        Some("textarea") => {
            if let Some(c) = p.part::<Controls>().all.get_mut(&n) {
                *c = Control {
                    error: std::mem::take(&mut c.error),
                    ..Control::default()
                };
            }
        }
        Some("select") => {
            choice::reset(p, n);
            crate::selected::chosen(vm, n)?;
        }
        Some("output") => {
            if let Some(t) = control(p, n).value.take() {
                p.dom.set_text(n, t);
                crate::changes::settle(vm)?;
            }
        }
        _ => custom_reset(vm, n)?,
    }
    let p = page(vm);
    let is_text = is_text_area(&p.dom, n) || is_input(&p.dom, n);
    if let Some((start, end)) = marked.filter(|m| is_text && m.1 > 0) {
        // The caret stays where it was as far as there is text.
        let most = value_of(p, n).len() as u32;
        let c = control(p, n);
        (c.start, c.end) = (start.min(most), end.min(most));
    }
    Ok(())
}

// ---- Taps on controls ----

/// What a tap changed before its event was sent, to be put back if that is
/// canceled.
pub struct Undo {
    n: NodeId,
    checked: bool,
    indeterminate: bool,
    /// The radio button that was ticked before.
    other: Option<NodeId>,
}
/// Undo notes of taps whose events are still under way, by number.
#[derive(Default)]
struct Taps(Vec<Option<Undo>>);
impl Part for Taps {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn nodes(&self) -> Vec<NodeId> {
        let all = self.0.iter().flatten();
        all.flat_map(|u| [Some(u.n), u.other]).flatten().collect()
    }
}
/// A tap ticks a box before the page hears of it. What it gives is for
/// [`undo_tap`].
pub fn before_tap(p: &mut Page, n: NodeId) -> Option<Value> {
    if !is_input(&p.dom, n) {
        return None;
    }
    let ty = input_type(&p.dom, n);
    if !can_be_checked(ty) {
        return None;
    }
    let was = is_checked(p, n);
    let undo = Undo {
        n,
        checked: was,
        indeterminate: state(p, n).is_some_and(|c| c.indeterminate),
        other: if ty == Type::Radio {
            group(p, n).into_iter().find(|&x| is_checked(p, x))
        } else {
            None
        },
    };
    let c = control(p, n);
    c.checked_dirty = true;
    if ty == Type::Checkbox {
        c.indeterminate = false;
        set_checked(p, n, !was);
    } else {
        set_checked(p, n, true);
    }
    let taps = &mut p.part::<Taps>().0;
    taps.push(Some(undo));
    Some(Value::from_usize(taps.len() - 1))
}
fn take_undo(p: &mut Page, before: Option<Value>) -> Option<Undo> {
    let i = before?.as_num()? as usize;
    let taps = &mut p.part::<Taps>().0;
    let u = taps.get_mut(i)?.take();
    while matches!(taps.last(), Some(None)) {
        taps.pop();
    }
    u
}
pub fn undo_tap(p: &mut Page, before: Option<Value>) {
    let Some(u) = take_undo(p, before) else {
        return;
    };
    control(p, u.n).indeterminate = u.indeterminate;
    set_checked(p, u.n, u.checked);
    // Only when the group is still the one it was.
    if let Some(o) = u.other.filter(|&o| group(p, u.n).contains(&o)) {
        set_checked(p, o, true);
    }
}
/// Whether this is a control on which a tap does nothing.
pub fn is_idle(p: &Page, n: NodeId) -> bool {
    let input = is_input(&p.dom, n);
    let has = |name| p.dom.has_attr(n, &name);
    if !input && !p.dom.is_html(n, &local_name!("button"))
        || is_disabled(&p.dom, n)
        || has(local_name!("popovertarget"))
        || has(local_name!("commandfor"))
    {
        return false;
    }
    if !input {
        return button_type(p, n) == ButtonType::Button || owner(p, n).is_none();
    }
    match input_type(&p.dom, n) {
        Type::Checkbox | Type::Radio | Type::Color | Type::File => false,
        Type::Submit | Type::Image | Type::Reset => owner(p, n).is_none(),
        ty => !ty.is_temporal(),
    }
}
pub fn tapped(vm: &mut Vm, n: NodeId, e: kobo_js::Obj) -> Res<()> {
    let p = page(vm);
    // The notes for undoing are not needed any more.
    let noted = p
        .part::<Taps>()
        .0
        .iter()
        .rposition(|u| u.as_ref().is_some_and(|u| u.n == n));
    let undo = noted.and_then(|i| take_undo(p, Some(Value::from_usize(i))));
    let input = is_input(&p.dom, n);
    let ty = if input {
        input_type(&p.dom, n)
    } else {
        match button_type(p, n) {
            ButtonType::Submit => Type::Submit,
            ButtonType::Reset => Type::Reset,
            ButtonType::Button => Type::Button,
        }
    };
    // What is ticked is ticked, even when a listener has turned it off since.
    if is_disabled(&p.dom, n) && !can_be_checked(ty) {
        return Ok(());
    }
    match ty {
        Type::Checkbox | Type::Radio => {
            let same = ty == Type::Radio && undo.is_some_and(|u| u.checked);
            if same || !p.dom.node(n).connected {
                return Ok(());
            }
            return changed(vm, n);
        }
        Type::Submit | Type::Image | Type::Reset => {
            if let Some(form) = owner(p, n) {
                if !crate::legacy::is_seen(p, p.dom.node(form).doc) {
                    return Ok(());
                }
                if ty == Type::Reset {
                    return crate::submit::reset(vm, form, true);
                }
                if ty == Type::Image {
                    let mut at = [0; 2];
                    for (at, name) in at.iter_mut().zip(["offsetX", "offsetY"]) {
                        let key = vm.intern(name);
                        let v = vm.get(e, key)?;
                        *at = vm.to_int32(v)?;
                    }
                    crate::submit::tapped(page(vm), n, at[0], at[1]);
                }
                let by_person = crate::event::data(vm, e).trusted;
                crate::navigation::pressed(vm, by_person);
                return crate::submit::submit(vm, form, Some(n), true);
            }
        }
        Type::Button => {
            let said = p.dom.attr(n, &local_name!("type"));
            let said = said.is_some_and(|t| t.eq_ignore_case("button"));
            if !input && !said && owner(p, n).is_some() {
                // It might have been meant to send the form, so it does nothing.
                return Ok(());
            }
        }
        Type::Color | Type::File => return open_picker(vm, n),
        _ if ty.is_temporal() => return open_picker(vm, n),
        _ => return Ok(()),
    }
    let on = crate::event::data(vm, e).target_node();
    crate::popover::press(vm, n, on)
}
/// A tap on a control that is filled in by choosing brings up what there is to
/// choose from, once for each time that the reader touched the page.
fn open_picker(vm: &mut Vm, n: NodeId) -> Res<()> {
    let p = page(vm);
    if crate::validity::is_read_only(&p.dom, n) || !crate::ui::activation(p).1 {
        return Ok(());
    }
    crate::ui::consume_activation(p);
    crate::ask::ask(vm, crate::ask::Ask::Picker(n));
    Ok(())
}
/// Brings up the list of a `select` that has been pressed, on a computer with a
/// mouse and keys. A reader is told where a finger went and shows the list by
/// itself. True if `n` is in such an element.
pub fn open_list(vm: &mut Vm, n: NodeId) -> bool {
    let p = page(vm);
    if !p.options.desk {
        return false;
    }
    let list = std::iter::once(n)
        .chain(p.dom.ancestors(n))
        .find(|&n| choice::is_select(&p.dom, n));
    let Some(list) = list else {
        return false;
    };
    if !is_disabled(&p.dom, list) {
        crate::ui::consume_activation(p);
        crate::ask::ask(vm, crate::ask::Ask::Picker(list));
    }
    true
}
/// `input` and `change`, one after the other.
pub fn changed(vm: &mut Vm, n: NodeId) -> Res<()> {
    control(page(vm), n).touched = true;
    let how = crate::event::How {
        bubbles: true,
        cancelable: false,
        composed: true,
    };
    crate::event::fire(vm, Target::Node(n), "input", how)?;
    crate::event::fire(vm, Target::Node(n), "change", BUBBLES)?;
    Ok(())
}

// ---- What the program sees and does ----

/// A control as the reader should see it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Shown {
    /// What an input or text area says now.
    pub value: Option<Text>,
    /// For a checkbox or radio button.
    pub checked: Option<bool>,
    /// For an option.
    pub selected: Option<bool>,
    pub disabled: bool,
    /// A dialog or popover that lies over the page.
    pub open_top_layer: bool,
}
pub fn shown(vm: &mut Vm, n: NodeId) -> Shown {
    let open_top_layer = crate::popover::in_top_layer(page(vm), n);
    let file = {
        let dom = &page(vm).dom;
        is_input(dom, n) && input_type(dom, n) == Type::File
    };
    let mut file_text = None;
    if file {
        if let Ok(v) = file_name(vm, n) {
            file_text = conv::text(vm, v).ok();
        }
    }
    let p = page(vm);
    let mut s = Shown {
        disabled: is_disabled(&p.dom, n),
        open_top_layer,
        ..Shown::default()
    };
    if is_input(&p.dom, n) {
        s.value = file_text.or_else(|| Some(value_of(p, n)));
        if can_be_checked(input_type(&p.dom, n)) {
            s.checked = Some(is_checked(p, n));
        }
    } else if is_text_area(&p.dom, n) {
        s.value = Some(value_of(p, n));
    } else if p.dom.is_html(n, &local_name!("option")) {
        s.selected = Some(choice::is_selected(p, n));
    }
    s
}
/// Types into an input or text area for the reader. Does nothing to a control
/// that cannot be typed in.
pub fn set_by_user(vm: &mut Vm, n: NodeId, value: &Text) -> Res<()> {
    write_by_user(vm, n, value, "insertText")
}
/// The same, with what is said of how the text came there.
pub fn write_by_user(vm: &mut Vm, n: NodeId, value: &Text, how: &str) -> Res<()> {
    let p = page(vm);
    let typed = is_text_area(&p.dom, n)
        || (is_input(&p.dom, n) && input_type(&p.dom, n).mode() == Mode::Value);
    let closed = is_disabled(&p.dom, n) || validity::is_read_only(&p.dom, n);
    if !typed || closed || crate::field::shown(p, n) == *value {
        return Ok(());
    }
    // Typing on the reader's keyboard can arrive a whole word at a time.
    // Defer change until Return or blur, just like typing individual keys.
    // Record this before dispatch: an input listener can itself move focus.
    let field = (is_text_area(&p.dom, n)
        || input_type(&p.dom, n).is_text()
        || input_type(&p.dom, n) == Type::Number)
        && crate::focus::focused(p) == Some(n);
    let entered = how == "insertText";
    if field && entered && matches!(input_type(&p.dom, n), Type::Email | Type::Number) {
        crate::field::put(vm, n, value, value.len(), None);
    } else {
        if field {
            crate::field::begin_edit(p, n);
        }
        rewrite_value(p, n, value);
        control(p, n).by_user = true;
    }
    let data = conv::value(vm, value);
    vm.root(data);
    let kind = vm.new_str(how);
    vm.root(kind);
    let how = crate::event::How {
        bubbles: true,
        cancelable: false,
        composed: true,
    };
    let e = crate::event::trusted(
        vm,
        &crate::event::INPUT_EVENT,
        "input",
        how,
        &[("data", data), ("inputType", kind)],
    );
    crate::event::dispatch(vm, Target::Node(n), e)?;
    if !field {
        crate::event::fire(vm, Target::Node(n), "change", BUBBLES)?;
    } else if !entered {
        // Accepting a suggestion commits the current edit immediately.
        crate::field::commit(vm, n)?;
    }
    Ok(())
}
/// Chooses an option for the reader.
pub fn choose_by_user(vm: &mut Vm, n: NodeId) -> Res<()> {
    let p = page(vm);
    let Some(select) = choice::select_of(&p.dom, n) else {
        return Ok(());
    };
    if is_disabled(&p.dom, select) || choice::is_disabled(&p.dom, n) {
        return Ok(());
    }
    if choice::pick(p, select, n) {
        crate::selected::chosen(vm, select)?;
        changed(vm, select)?;
    }
    Ok(())
}

/// Chooses an option and none beside it, as a mouse does in a list.
pub fn choose_alone_by_user(vm: &mut Vm, n: NodeId) -> Res<()> {
    let p = page(vm);
    let Some(select) = choice::select_of(&p.dom, n) else {
        return Ok(());
    };
    if is_disabled(&p.dom, select) || choice::is_disabled(&p.dom, n) {
        return Ok(());
    }
    if choice::pick_alone(p, select, n) {
        crate::selected::chosen(vm, select)?;
        changed(vm, select)?;
    }
    Ok(())
}
/// Chooses an option of a list by a key, or takes that back if it was.
pub fn turn_by_user(vm: &mut Vm, n: NodeId) -> Res<()> {
    let p = page(vm);
    let Some(select) = choice::select_of(&p.dom, n) else {
        return Ok(());
    };
    let is_one = !p.dom.has_attr(select, &local_name!("multiple"));
    if !is_one || !choice::is_selected(p, n) {
        return choose_by_user(vm, n);
    }
    if is_disabled(&p.dom, select) || choice::is_disabled(&p.dom, n) {
        return Ok(());
    }
    choice::unpick(p, select);
    crate::selected::chosen(vm, select)?;
    changed(vm, select)
}

// ---- Custom elements that are controls ----

/// Whether a custom element takes part in forms.
pub fn is_form_associated(dom: &Dom, n: NodeId) -> bool {
    dom.element(n).is_some_and(|e| associated_element(dom, e))
}
pub(crate) fn associated_element(dom: &Dom, e: &kobo_dom::Element) -> bool {
    e.custom == kobo_dom::CustomState::Custom
        && e.definition
            .and_then(|i| dom.definitions.get(i as usize))
            .is_some_and(|d| d.form_associated)
}
/// What a custom control says is wrong with it.
pub fn own_problems(p: &Page, n: NodeId) -> u32 {
    u32::from(!crate::internals::is_valid(p, n)) << 9
}
fn custom_reset(vm: &mut Vm, n: NodeId) -> Res<()> {
    crate::custom::tell_of_form(vm, n, crate::custom::FormNews::Reset);
    Ok(())
}
