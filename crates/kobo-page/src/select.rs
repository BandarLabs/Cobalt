//! `querySelector`, `matches` and `closest`, and the states selectors ask for.

use crate::conv::{self, this_element, this_node};
use crate::error::dom_error;
use crate::forms::is_disabled;
use crate::idl::{need, op, Method};
use crate::page::{page, wrap_or_null, Page, Part};
use kobo_dom::select::{find, parse, Matcher, Names, SelectorList, State, States};
use kobo_dom::{local_name, ns, Data, Dom, LocalName, NodeId, Text};
use kobo_js::{Call, Res, Value, Vm};
use std::any::Any;
use std::collections::HashMap;
use std::rc::Rc;

/// Selectors that were read before. A page asks for the same few again and
/// again.
#[derive(Default)]
struct Known {
    lists: HashMap<Text, Rc<SelectorList>>,
}
/// More than any page has in use; one that makes up selectors starts afresh.
const MOST_KNOWN: usize = 512;
impl Part for Known {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

static IN_TREES: &[Method] = &[
    op("querySelector", 1, query).with(1),
    op("querySelectorAll", 1, query).with(0),
];
static ON_ELEMENTS: &[Method] = &[
    op("closest", 1, closest),
    op("matches", 1, matches),
    op("webkitMatchesSelector", 1, matches),
];

pub fn install(vm: &mut Vm) {
    for i in [
        &crate::document::DOCUMENT,
        &crate::document::FRAGMENT,
        &crate::element::ELEMENT,
    ] {
        let proto = crate::idl::install(vm, i);
        crate::idl::members(vm, proto, &[], IN_TREES);
    }
    let proto = crate::idl::install(vm, &crate::element::ELEMENT);
    crate::idl::members(vm, proto, &[], ON_ELEMENTS);
}

/// The selectors in a text, or the `SyntaxError` that a method throws.
pub fn selectors(vm: &mut Vm, text: &Text) -> Res<Rc<SelectorList>> {
    let known = page(vm).part::<Known>();
    if let Some(l) = known.lists.get(text) {
        return Ok(l.clone());
    }
    let s = text.to_str();
    match parse(&s, &Names::default()) {
        Ok(l) => {
            let l = Rc::new(l);
            if known.lists.len() >= MOST_KNOWN {
                known.lists.clear();
            }
            known.lists.insert(text.clone(), l.clone());
            Ok(l)
        }
        Err(_) => Err(dom_error(
            vm,
            "SyntaxError",
            &format!("'{s}' is not a valid selector."),
        )),
    }
}
fn argument(vm: &mut Vm, c: &Call) -> Res<Rc<SelectorList>> {
    need(vm, c, 1)?;
    let v = c.arg(vm, 0);
    let text = conv::text(vm, v)?;
    selectors(vm, &text)
}
fn query(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_node(vm, c)?;
    if !matches!(
        page(vm).dom.node(n).data,
        Data::Document(_) | Data::Fragment(_) | Data::Element(_)
    ) {
        return crate::idl::illegal_this(vm);
    }
    let list = argument(vm, c)?;
    let p = &*page(vm);
    if c.data == 1 {
        let found = find(&p.dom, p, n, &list, 1);
        return Ok(wrap_or_null(vm, found.first().copied()));
    }
    let found = find(&p.dom, p, n, &list, usize::MAX);
    Ok(crate::lists::fixed(vm, found))
}
fn matches(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_element(vm, c)?;
    let list = argument(vm, c)?;
    let p = &*page(vm);
    Ok(Value::bool(Matcher::query(&p.dom, p, n).matches(&list, n)))
}
fn closest(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_element(vm, c)?;
    let list = argument(vm, c)?;
    let p = &*page(vm);
    let m = Matcher::query(&p.dom, p, n);
    let found =
        std::iter::successors(Some(n), |&x| p.dom.parent_element(x)).find(|&x| m.matches(&list, x));
    Ok(wrap_or_null(vm, found))
}

// ---- States ----

/// Answers whether an element is in a state, or `None` to leave it to the next.
pub type Knower = fn(&Page, NodeId, State) -> Option<bool>;
/// The modules that know more about a state than the attributes tell. The
/// first answer counts.
static KNOWERS: &[Knower] = &[
    crate::ui::knows,
    crate::validity::knows,
    crate::boxes::markers::knows,
];

impl States for Page {
    fn state(&self, _: &Dom, n: NodeId, s: State) -> bool {
        KNOWERS
            .iter()
            .find_map(|k| k(self, n, s))
            .unwrap_or_else(|| by_attributes(&self.dom, n, s))
    }
    fn custom(&self, n: NodeId, name: &str) -> bool {
        crate::internals::has_state(self, n, name)
    }
    fn right_to_left(&self, _: &Dom, n: NodeId) -> bool {
        right_to_left(self, n)
    }
    fn language(&self, dom: &Dom, n: NodeId) -> Option<Text> {
        said_in_page(dom, n).unwrap_or_else(|| self.said_by_server(dom, n))
    }
}
impl Page {
    /// The language the server has named for the page, which counts when the
    /// page names none itself.
    fn said_by_server(&self, dom: &Dom, n: NodeId) -> Option<Text> {
        if dom.node(n).doc != self.doc() || crate::frame::frame_at(self, self.realm).is_some() {
            return None;
        }
        let said = self.options.header("content-language")?.trim();
        let is_one = !said.is_empty() && !said.contains([',', ' ']);
        is_one.then(|| Text::from(said.to_string()))
    }
}
/// What the last `<meta http-equiv=content-language>` that holds something says.
/// `Some(None)` where it names more than one, which is none.
fn said_in_page(dom: &Dom, n: NodeId) -> Option<Option<Text>> {
    let doc = dom.node(n).doc;
    let head = dom.root_child(doc, &local_name!("head"))?;
    let metas = dom.child_elements(head).filter(|&m| {
        dom.is_html(m, &local_name!("meta"))
            && dom
                .attr(m, &local_name!("http-equiv"))
                .is_some_and(|v| v.eq_ignore_case("content-language"))
    });
    let content = metas
        .filter_map(|m| dom.attr(m, &local_name!("content")))
        .last()?;
    if content.units().any(|u| u == u16::from(b',')) {
        return Some(None);
    }
    content.words().into_iter().next().map(Some)
}

/// The type of an `input`, in lower case; `text` for one nobody knows.
pub fn input_type(dom: &Dom, n: NodeId) -> String {
    input_kind(dom, n).to_owned()
}
/// Use the reflected spelling directly for selectors. Classifying a control
/// does not need a lowercased Text and a second owned string for each rule.
fn input_kind(dom: &Dom, n: NodeId) -> &'static str {
    crate::reflect::INPUT_TYPE
        .say(dom.attr(n, &local_name!("type")))
        .unwrap_or("text")
}
/// Whether text is typed into it.
fn is_typed(kind: &str) -> bool {
    matches!(
        kind,
        "text"
            | "search"
            | "tel"
            | "url"
            | "email"
            | "password"
            | "number"
            | "date"
            | "month"
            | "week"
            | "time"
            | "datetime-local"
    )
}
fn can_disable(dom: &Dom, n: NodeId) -> bool {
    dom.element(n).is_some_and(|e| can_disable_element(dom, e))
}
fn can_disable_element(dom: &Dom, e: &kobo_dom::Element) -> bool {
    e.name.ns == ns!(html)
        && (matches!(
            e.name.local,
            local_name!("button")
                | local_name!("input")
                | local_name!("select")
                | local_name!("textarea")
                | local_name!("optgroup")
                | local_name!("option")
                | local_name!("fieldset")
        ) || crate::forms::associated_element(dom, e))
}
/// Inside something that `contenteditable` lets a person edit.
fn is_editable(dom: &Dom, n: NodeId) -> bool {
    std::iter::once(n)
        .chain(dom.ancestors(n))
        .filter(|&a| dom.element(a).is_some_and(|e| e.name.ns == ns!(html)))
        .find_map(|a| {
            let v = dom.attr(a, &local_name!("contenteditable"))?;
            match &*v.to_ascii_lower().to_str() {
                "" | "true" | "plaintext-only" => Some(true),
                "false" => Some(false),
                _ => None,
            }
        })
        .unwrap_or(false)
}

/// Whether an element can ever be in a state, by what it is. A sheet that says
/// something about `:checked` or `:disabled` asks nearly every element of a
/// page, and whatever happens to the page, most of them can only say no.
pub fn can_be(dom: &Dom, n: NodeId, s: State) -> bool {
    let Some(e) = dom.element(n).filter(|e| e.name.ns == ns!(html)) else {
        return true;
    };
    let name = &e.name.local;
    let input = *name == local_name!("input");
    match s {
        State::Checked => input || *name == local_name!("option"),
        State::Default => input || matches!(*name, local_name!("option") | local_name!("button")),
        State::Indeterminate => input || *name == local_name!("progress"),
        State::PlaceholderShown => input || *name == local_name!("textarea"),
        State::InRange | State::OutOfRange => input,
        State::Required | State::Optional => {
            input || matches!(*name, local_name!("select") | local_name!("textarea"))
        }
        State::Disabled | State::Enabled => can_disable_element(dom, e),
        State::Valid | State::Invalid | State::UserValid | State::UserInvalid => {
            *name == local_name!("form") || crate::forms::listed_element(dom, e)
        }
        _ => true,
    }
}

/// Whether what is in a control may have a say in a state.
pub fn is_of_controls(s: State) -> bool {
    use State::{
        Active, Buffering, Focus, FocusVisible, FocusWithin, Fullscreen, HasSlotted, Hover, Modal,
        Muted, Paused, PictureInPicture, Playing, PopoverOpen, Seeking, Stalled, Target,
        TargetAfter, TargetBefore, TargetCurrent, VolumeLocked,
    };
    let by_people = matches!(s, Active | Focus | FocusVisible | FocusWithin | Hover);
    let by_media = matches!(s, Buffering | Muted | Paused | Playing | Seeking | Stalled);
    let is_other = matches!(
        s,
        Fullscreen
            | HasSlotted
            | Modal
            | PictureInPicture
            | PopoverOpen
            | Target
            | TargetAfter
            | TargetBefore
            | TargetCurrent
            | VolumeLocked
    );
    !(by_people || by_media || is_other)
}

/// What the attributes and the tree say about a state.
fn by_attributes(dom: &Dom, n: NodeId, s: State) -> bool {
    let html = |local: &LocalName| dom.is_html(n, local);
    let has = |name: &LocalName| dom.has_attr(n, name);
    let kind = html(&local_name!("input")).then(|| input_kind(dom, n));
    let textarea = html(&local_name!("textarea"));
    let media = || html(&local_name!("video")) || html(&local_name!("audio"));
    match s {
        // Choices are off together with the list they are in.
        State::Disabled | State::Enabled
            if html(&local_name!("option")) || html(&local_name!("optgroup")) =>
        {
            crate::choice::is_off(dom, n) == (s == State::Disabled)
        }
        State::Disabled => is_disabled(dom, n),
        State::Enabled => can_disable(dom, n) && !is_disabled(dom, n),
        State::Checked | State::Default if matches!(kind, Some("checkbox" | "radio")) => {
            has(&local_name!("checked"))
        }
        State::Checked | State::Default if html(&local_name!("option")) => {
            has(&local_name!("selected"))
        }
        State::Default => {
            let form = dom
                .ancestors(n)
                .find(|&a| dom.is_html(a, &local_name!("form")));
            is_submit(dom, n)
                && form.is_some_and(|f| dom.descendants(f).find(|&x| is_submit(dom, x)) == Some(n))
        }
        State::Required | State::Optional => {
            let field = kind.is_some() || textarea || html(&local_name!("select"));
            let takes = !matches!(
                kind,
                Some("hidden" | "range" | "color" | "submit" | "image" | "reset" | "button")
            );
            let required = field && takes && has(&local_name!("required"));
            if s == State::Required {
                required
            } else {
                field && !required
            }
        }
        State::ReadWrite | State::ReadOnly => {
            let write = if kind.is_some_and(is_typed) || textarea {
                !has(&local_name!("readonly")) && !is_disabled(dom, n)
            } else {
                kind.is_none() && is_editable(dom, n)
            };
            write == (s == State::ReadWrite)
        }
        State::PlaceholderShown => {
            let takes = matches!(
                kind,
                Some("text" | "search" | "tel" | "url" | "email" | "password" | "number")
            );
            (takes || textarea) && has(&local_name!("placeholder")) && value_of(dom, n).is_empty()
        }
        State::Indeterminate => html(&local_name!("progress")) && !has(&local_name!("value")),
        State::Open => {
            (html(&local_name!("details")) || html(&local_name!("dialog")))
                && has(&local_name!("open"))
        }
        State::HasSlotted => {
            html(&local_name!("slot"))
                && dom.shadow(dom.root(n)).is_some_and(|s| {
                    dom.children(s.host)
                        .any(|c| dom.assigned_slot(c) == Some(n) && !dom.handed_on(c).is_empty())
                })
        }
        State::Target => is_target(dom, n),
        State::Paused | State::Playing => media(),
        State::Muted => media() && has(&local_name!("muted")),
        _ => false,
    }
}
fn is_submit(dom: &Dom, n: NodeId) -> bool {
    if dom.is_html(n, &local_name!("input")) {
        return matches!(input_kind(dom, n), "submit" | "image");
    }
    dom.is_html(n, &local_name!("button")) && crate::forms::says_submit(dom, n)
}
/// Whether the address of the page points at this element.
pub fn is_target(dom: &Dom, n: NodeId) -> bool {
    // Most elements cannot be it, and need no look through the page.
    let named = dom.is_html(n, &local_name!("a")) && dom.has_attr(n, &local_name!("name"));
    if !named && !dom.has_attr(n, &local_name!("id")) {
        return false;
    }
    let doc = dom.node(n).doc;
    let named = || dom.document(doc)?.url.split_once('#').map(|x| x.1);
    let Some(name) = dom.gone_to.get(&doc).map(|n| &**n).or_else(named) else {
        return false;
    };
    target_of(dom, doc, name) == Some(n)
}
/// The element that a fragment of an address, what is after `#`, points at.
pub fn target_of(dom: &Dom, doc: NodeId, name: &str) -> Option<NodeId> {
    if name.is_empty() {
        return None;
    }
    let find = |name: &Text| {
        dom.by_id(doc, name).or_else(|| {
            dom.descendants(doc).find(|&a| {
                dom.is_html(a, &local_name!("a")) && dom.attr(a, &local_name!("name")) == Some(name)
            })
        })
    };
    find(&Text::from(name)).or_else(|| {
        let mut bytes = Vec::with_capacity(name.len());
        let mut rest = name.as_bytes();
        while let [b, tail @ ..] = rest {
            rest = tail;
            let hex = |b: Option<&u8>| b.and_then(|&b| (b as char).to_digit(16));
            if let (b'%', Some(h), Some(l)) = (b, hex(tail.first()), hex(tail.get(1))) {
                bytes.push((h * 16 + l) as u8);
                rest = &tail[2..];
            } else {
                bytes.push(*b);
            }
        }
        find(&Text::from(&*String::from_utf8_lossy(&bytes)))
    })
}

/// Which way a character is written: true for right to left, `None` for one
/// that goes along with what is around it.
fn direction(c: char) -> Option<bool> {
    match c as u32 {
        0x5BE
        | 0x5C0
        | 0x5C3
        | 0x5C6
        | 0x5D0..=0x5F4
        | 0x608
        | 0x60B
        | 0x60D
        | 0x61B..=0x64A
        | 0x66D..=0x66F
        | 0x671..=0x6D5
        | 0x6E5
        | 0x6E6
        | 0x6EE
        | 0x6EF
        | 0x6FA..=0x710
        | 0x712..=0x72F
        | 0x74D..=0x7A5
        | 0x7B1
        | 0x7C0..=0x7EA
        | 0x7F4
        | 0x7F5
        | 0x7FA
        | 0x800..=0x815
        | 0x81A
        | 0x824
        | 0x828
        | 0x830..=0x858
        | 0x85E..=0x88E
        | 0x8A0..=0x8C9
        | 0x200F
        | 0xFB1D
        | 0xFB1F..=0xFB28
        | 0xFB2A..=0xFD3D
        | 0xFD50..=0xFDCE
        | 0xFDF0..=0xFDFC
        | 0xFE70..=0xFEFE
        | 0x10800..=0x1091E
        | 0x10920..=0x10A00
        | 0x10A10..=0x10D23
        | 0x10D4A..=0x10E5F
        | 0x10E7F..=0x10FFF
        | 0x1E800..=0x1E8CF
        | 0x1E900..=0x1E943
        | 0x1E94B..=0x1EEEF => Some(true),
        0x200E => Some(false),
        _ => c.is_alphabetic().then_some(false),
    }
}
fn text_direction(t: &Text) -> Option<bool> {
    char::decode_utf16(t.units())
        .filter_map(Result::ok)
        .find_map(direction)
}
/// The state of `dir`: `Some(None)` for `auto`.
fn dir_attr(dom: &Dom, n: NodeId) -> Option<Option<bool>> {
    dom.element(n).filter(|e| e.name.ns == ns!(html))?;
    let v = dom.attr(n, &local_name!("dir"))?.to_ascii_lower();
    match &*v.to_str() {
        "ltr" => Some(Some(false)),
        "rtl" => Some(Some(true)),
        "auto" => Some(None),
        _ => None,
    }
}
/// The direction of an element, as the HTML standard works it out.
pub fn right_to_left(p: &Page, n: NodeId) -> bool {
    let dom = &p.dom;
    let mut at = n;
    loop {
        if dom.is_element(at) {
            match dir_attr(dom, at) {
                Some(Some(rtl)) => return rtl,
                Some(None) => return auto_direction(p, at).unwrap_or(false),
                None if dom.is_html(at, &local_name!("bdi")) => {
                    return auto_direction(p, at).unwrap_or(false)
                }
                None => {}
            }
            if dom.is_html(at, &local_name!("input")) && input_kind(dom, at) == "tel" {
                return false;
            }
        }
        match dom.composed_parent(at) {
            Some(up) => at = up,
            None => return false,
        }
    }
}
/// What `dir=auto` comes to, from the first letter that has a direction.
fn auto_direction(p: &Page, n: NodeId) -> Option<bool> {
    let dom = &p.dom;
    let textarea = dom.is_html(n, &local_name!("textarea"));
    if textarea || dom.is_html(n, &local_name!("input")) {
        let counts = textarea
            || matches!(
                input_kind(dom, n),
                "hidden"
                    | "text"
                    | "search"
                    | "tel"
                    | "url"
                    | "email"
                    | "password"
                    | "submit"
                    | "reset"
                    | "button"
            );
        if !counts {
            return None;
        }
        return text_direction(&crate::forms::value_of(p, n));
    }
    if dom.is_html(n, &local_name!("slot")) {
        if let Some(s) = dom.shadow(dom.root(n)) {
            let shown = dom.children(s.host);
            let mut shown = shown
                .filter(|&c| dom.assigned_slot(c) == Some(n))
                .peekable();
            // One that nothing is put into shows what it has itself.
            if shown.peek().is_some() {
                return shown.find_map(|c| match &dom.node(c).data {
                    Data::Text(t) | Data::CData(t) => text_direction(t),
                    _ => contained_direction(p, c, true),
                });
            }
        }
    }
    contained_direction(p, n, false)
}
fn contained_direction(p: &Page, top: NodeId, with_top: bool) -> Option<bool> {
    let dom = &p.dom;
    let skip = |n: NodeId| {
        dir_attr(dom, n).is_some()
            || dom.element(n).is_some_and(|e| {
                e.name.ns == ns!(html)
                    && matches!(
                        e.name.local,
                        local_name!("bdi")
                            | local_name!("script")
                            | local_name!("style")
                            | local_name!("textarea")
                    )
            })
    };
    if with_top && skip(top) {
        return None;
    }
    let mut at = dom.first(top);
    while let Some(n) = at {
        if skip(n) {
            at = dom.after(n, top);
            continue;
        }
        if let Data::Text(t) | Data::CData(t) = &dom.node(n).data {
            if let Some(d) = text_direction(t) {
                return Some(d);
            }
        }
        // What shows in a slot is not text of this tree; the host's own
        // direction stands for it.
        if dom.is_html(n, &local_name!("slot")) {
            if let Some(s) = dom.shadow(dom.root(n)) {
                return Some(right_to_left(p, s.host));
            }
        }
        at = dom.following(n, top);
    }
    None
}
/// The value of a field.
fn value_of(dom: &Dom, n: NodeId) -> Text {
    if dom.is_html(n, &local_name!("textarea")) {
        return dom.child_text(n);
    }
    dom.attr(n, &local_name!("value"))
        .cloned()
        .unwrap_or_default()
}
