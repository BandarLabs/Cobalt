//! Popovers, and buttons that command other elements.
//!
//! What is open is kept here and not in the tree. Nothing is drawn by this:
//! the program asks [`in_top_layer`] which elements lie over the page.

use crate::conv;
use crate::dialog;
use crate::error::dom_error;
use crate::event::{dispatch, fire, trusted, How, Target, COMMAND_EVENT, QUIET, TOGGLE_EVENT};
use crate::global::html_this;
use crate::html::HTML_ELEMENT;
use crate::idl::op;
use crate::page::{page, wrap, wrap_or_null, Page, Part};
use crate::reflect::{element, POPOVER, POPOVER_ACTION};
use kobo_dom::{local_name, Dom, NodeId};
use kobo_js::{Call, Res, Value, Vm};
use std::any::Any;
use std::collections::{HashMap, HashSet};

#[derive(Default)]
struct Popovers {
    /// The documents whose listeners hear just now that one closes.
    hiding: Vec<NodeId>,
    /// Those that are open, with the kind they were opened as.
    open: HashMap<NodeId, &'static str>,
    /// Those that a tap elsewhere closes, in the order they were opened.
    auto: Vec<NodeId>,
    hint: Vec<NodeId>,
    /// The one of `auto` that the first of `hint` was opened in or from.
    hint_parent: Option<NodeId>,
    /// In the middle of being opened or closed.
    busy: HashSet<NodeId>,
    /// What had the focus before.
    before: HashMap<NodeId, NodeId>,
    /// The buttons they were opened with.
    sources: HashMap<NodeId, NodeId>,
    /// What came to lie over the page, in that order. Some of it may not any
    /// more.
    raised: Vec<NodeId>,
}
impl Part for Popovers {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn freed(&mut self, gone: &dyn Fn(NodeId) -> bool) {
        self.open.retain(|&n, _| !gone(n));
        self.sources.retain(|&n, &mut s| !gone(n) && !gone(s));
        self.auto.retain(|&n| !gone(n));
        self.hint.retain(|&n| !gone(n));
        self.busy.retain(|&n| !gone(n));
        self.raised.retain(|&n| !gone(n));
        self.before.retain(|&n, &mut b| !gone(n) && !gone(b));
    }
}
fn state(vm: &mut Vm) -> &mut Popovers {
    page(vm).states += 1;
    page(vm).part()
}
/// Whether anything can match :popover-open, including manual popovers
/// outside the stacks that a press elsewhere can close.
pub fn can_match_open(p: &Page) -> bool {
    p.part_ref::<Popovers>().is_some_and(|s| !s.open.is_empty())
}
pub fn is_open(p: &Page, n: NodeId) -> bool {
    p.part_ref::<Popovers>()
        .is_some_and(|s| s.open.contains_key(&n))
}
/// Everything that lies over the page, from the lowest to the topmost.
pub fn top_layer(p: &Page) -> Vec<NodeId> {
    let Some(s) = p.part_ref::<Popovers>() else {
        return Vec::new();
    };
    let all = s.raised.iter().copied();
    all.filter(|&n| in_top_layer(p, n)).collect()
}
/// Something is over all that was opened before it.
pub fn raise(p: &mut Page, n: NodeId) {
    let mut raised = std::mem::take(&mut p.part::<Popovers>().raised);
    raised.retain(|&x| x != n && in_top_layer(p, x));
    raised.push(n);
    p.part::<Popovers>().raised = raised;
}
/// What a popover was opened with. It stands by that, if it is placed by
/// another element and does not say which.
pub fn source(p: &Page, n: NodeId) -> Option<NodeId> {
    let s = p.part_ref::<Popovers>()?;
    s.open.get(&n)?;
    s.sources.get(&n).copied()
}
/// Whether an element lies over the page: what is open there, and what was
/// closed but takes its time to go.
pub fn in_top_layer(p: &Page, n: NodeId) -> bool {
    is_raised(p, n) || crate::css::motion::stays_over(p, n)
}
/// Whether an element is an open popover or modal dialog, or fills the screen.
pub fn is_raised(p: &Page, n: NodeId) -> bool {
    is_open(p, n) || dialog::is_modal(p, n) || crate::whole::is_whole(p, n)
}
/// The kind a popover is open as, and which of all modal dialogs one is.
pub type Raised = (Option<&'static str>, Option<usize>);
pub fn raised_as(p: &Page, n: NodeId) -> Raised {
    let s = p.part_ref::<Popovers>();
    let kind = s.and_then(|s| s.open.get(&n).copied());
    (kind, dialog::modals(p).iter().position(|&x| x == n))
}
/// Has something lie over the page as it did, or not, for a moment, and gives
/// back what it was.
pub fn swap_raised(p: &mut Page, n: NodeId, was: &mut Raised) {
    let now = raised_as(p, n);
    let open = &mut p.part::<Popovers>().open;
    match was.0 {
        Some(kind) => open.insert(n, kind),
        None => open.remove(&n),
    };
    if now.1.is_some() != was.1.is_some() {
        dialog::set_modal(p, n, was.1);
    }
    p.dom.version += 1;
    *was = now;
}
pub fn kind(dom: &Dom, n: NodeId) -> Option<&'static str> {
    POPOVER.say(dom.attr(n, &local_name!("popover")))
}

pub fn install(vm: &mut Vm) {
    let proto = crate::idl::install(vm, &HTML_ELEMENT);
    crate::idl::members(
        vm,
        proto,
        &[],
        &[
            op("showPopover", 0, |vm, c| {
                let n = html_this(vm, c)?;
                let v = c.arg(vm, 0);
                let source = source_of(vm, v)?;
                show(vm, n, true, source)?;
                Ok(Value::UNDEFINED)
            }),
            op("hidePopover", 0, |vm, c| {
                let n = html_this(vm, c)?;
                hide(vm, n, Hiding::BY_SCRIPT, None)?;
                Ok(Value::UNDEFINED)
            }),
            op("togglePopover", 0, toggle),
        ],
    );
}
fn source_of(vm: &mut Vm, options: Value) -> Res<Option<NodeId>> {
    match conv::member(vm, options, "source")? {
        Some(v) => conv::element(vm, v).map(Some),
        None => Ok(None),
    }
}
fn toggle(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = html_this(vm, c)?;
    let v = c.arg(vm, 0);
    let (force, source) = if v.as_object().is_some() || v.is_nullish() {
        let force = conv::member(vm, v, "force")?;
        let force = force.map(|v| vm.truthy(v));
        (force, source_of(vm, v)?)
    } else {
        (Some(vm.truthy(v)), None)
    };
    let open = is_open(page(vm), n);
    if open && force != Some(true) {
        hide(vm, n, Hiding::BY_SCRIPT, None)?;
    } else if !open && force != Some(false) {
        show(vm, n, true, source)?;
    } else {
        check(vm, n, open, true, None, false)?;
    }
    Ok(Value::bool(is_open(page(vm), n)))
}

/// Whether it can be opened or closed now. `doc` is where it was when this
/// began.
fn check(
    vm: &mut Vm,
    n: NodeId,
    open: bool,
    throws: bool,
    doc: Option<NodeId>,
    whatever: bool,
) -> Res<bool> {
    let p = page(vm);
    if !whatever && kind(&p.dom, n).is_none() {
        return no(
            vm,
            throws,
            "NotSupportedError",
            "The element is not a popover.",
        );
    }
    if is_open(p, n) != open {
        return Ok(false);
    }
    // Opening one from a listener that hears of another closing would close
    // what is only half closed.
    let node = p.dom.node(n);
    let hiding = p.part_ref::<Popovers>();
    let hiding = hiding.is_some_and(|s| s.hiding.contains(&node.doc));
    let clash = !open && hiding && kind(&p.dom, n) != Some("manual");
    if (!whatever && !node.connected)
        || doc.is_some_and(|d| d != node.doc)
        || (!open && (dialog::is_modal(p, n) || crate::whole::is_whole(p, n)))
        || clash
        || (!open && !whatever && !crate::legacy::is_seen(p, node.doc))
    {
        return no(
            vm,
            throws,
            "InvalidStateError",
            "The popover cannot be used in the state it is in.",
        );
    }
    Ok(true)
}
fn no(vm: &mut Vm, throws: bool, name: &'static str, why: &str) -> Res<bool> {
    if throws {
        return Err(dom_error(vm, name, why));
    }
    Ok(false)
}

/// How the source of an event looks from where that is sent to. It stays so,
/// even when a listener takes the source out of its shadow tree.
fn seen_from(vm: &mut Vm, source: Option<NodeId>, n: NodeId) -> Option<NodeId> {
    let dom = &page(vm).dom;
    source.map(|s| crate::shadow::targets::seen_from(dom, n, s))
}
/// Says that something is about to open or close. False when a listener
/// objects.
pub fn before_toggle(vm: &mut Vm, n: NodeId, open: bool, source: Option<NodeId>) -> Res<bool> {
    let how = How {
        cancelable: open,
        ..QUIET
    };
    let source = seen_from(vm, source, n);
    let e = toggle_event(vm, "beforetoggle", how, !open, open, source);
    dispatch(vm, Target::Node(n), e)
}
fn toggle_event(
    vm: &mut Vm,
    name: &str,
    how: How,
    was: bool,
    is: bool,
    source: Option<NodeId>,
) -> kobo_js::Obj {
    // A button in another tree hears of it too, though nothing else does.
    let how = How {
        composed: source.is_some(),
        ..how
    };
    let word = |open: bool| if open { "open" } else { "closed" };
    let old = vm.new_str(word(was));
    vm.root(old);
    let new = vm.new_str(word(is));
    vm.root(new);
    let source = wrap_or_null(vm, source);
    trusted(
        vm,
        &TOGGLE_EVENT,
        name,
        how,
        &[("oldState", old), ("newState", new), ("source", source)],
    )
}

/// `toggle` events that are still to be sent. Opening and closing in one go
/// gives a single one, from the first state to the last.
#[derive(Default)]
struct Toggles(HashMap<(NodeId, bool), (u32, bool)>);
impl Part for Toggles {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn nodes(&self) -> Vec<NodeId> {
        self.0.keys().map(|k| k.0).collect()
    }
}
/// `dialog` when it opened or closed as a dialog, which is told apart from the
/// same element doing so as a popover.
pub fn tell_toggled(vm: &mut Vm, n: NodeId, dialog: bool, open: bool, source: Option<NodeId>) {
    let t = &mut page(vm).part::<Toggles>().0;
    let (turn, was) = t.get(&(n, dialog)).copied().unwrap_or((0, !open));
    t.insert((n, dialog), (turn + 1, was));
    let target = wrap(vm, n);
    let source = seen_from(vm, source, n);
    let source = wrap_or_null(vm, source);
    let job = vm.new_array(vec![
        target,
        Value::from_u32(turn + 1),
        Value::bool(open),
        source,
        Value::bool(dialog),
    ]);
    crate::task::queue(vm, toggled, job.into());
}
fn toggled(vm: &mut Vm, job: Value) -> Res<()> {
    let v = vm.collect(job)?;
    let n = conv::node(vm, v[0])?;
    let turn = vm.to_uint32(v[1])?;
    let key = (n, v[4] == Value::TRUE);
    let t = &mut page(vm).part::<Toggles>().0;
    // A later one speaks for this too.
    if t.get(&key).is_none_or(|x| x.0 != turn) {
        return Ok(());
    }
    let Some((_, was)) = t.remove(&key) else {
        return Ok(());
    };
    let source = conv::as_node(vm, v[3]);
    let e = toggle_event(vm, "toggle", QUIET, was, v[2] == Value::TRUE, source);
    dispatch(vm, Target::Node(n), e).map(|_| ())
}

/// Opens a popover.
pub fn show(vm: &mut Vm, n: NodeId, throws: bool, source: Option<NodeId>) -> Res<()> {
    if !check(vm, n, false, throws, None, false)? {
        return Ok(());
    }
    let nested = !state(vm).busy.insert(n);
    let r = show_inside(vm, n, throws, source, nested);
    if !nested {
        state(vm).busy.remove(&n);
    }
    r
}
fn show_inside(
    vm: &mut Vm,
    n: NodeId,
    throws: bool,
    source: Option<NodeId>,
    nested: bool,
) -> Res<()> {
    let doc = page(vm).dom.node(n).doc;
    if !before_toggle(vm, n, true, source)? || !check(vm, n, false, throws, Some(doc), false)? {
        return Ok(());
    }
    let what = kind(&page(vm).dom, n).unwrap_or("manual");
    let mut restore = false;
    if what != "manual" {
        let with = Hiding {
            refocus: false,
            events: !nested,
            ..Hiding::BY_SCRIPT
        };
        // Hints and what is opened from them stand in a row of their own, which
        // leaves the others open.
        let from = ancestor(vm, n, false, source);
        if what == "hint" || from.is_some() {
            hide_hints(vm, from, with)?;
        } else {
            close_all(vm, false, with)?;
            let a = ancestor(vm, n, true, source);
            hide_autos(vm, a, with)?;
        }
        if kind(&page(vm).dom, n) != Some(what) {
            no(
                vm,
                throws,
                "InvalidStateError",
                "The popover was changed while it was being opened.",
            )?;
            return Ok(());
        }
        if !check(vm, n, false, throws, Some(doc), false)? {
            return Ok(());
        }
        let in_hints = what == "hint" || ancestor(vm, n, false, source).is_some();
        let parent = ancestor(vm, n, true, source);
        let s = state(vm);
        restore = s.auto.is_empty() && s.hint.is_empty();
        if in_hints {
            if s.hint.is_empty() {
                s.hint_parent = parent;
            }
            s.hint.push(n);
        } else {
            s.auto.push(n);
        }
        crate::closing::opened(vm, crate::closing::Open::Node(n));
    }
    let focused = dialog::focused(vm);
    state(vm).before.remove(&n);
    crate::css::motion::raised(page(vm), n);
    state(vm).open.insert(n, what);
    raise(page(vm), n);
    match source {
        Some(s) => state(vm).sources.insert(n, s),
        None => state(vm).sources.remove(&n),
    };
    page(vm).dom.version += 1;
    dialog::focus_popover(vm, n)?;
    if let Some(f) = focused.filter(|_| restore) {
        if kind(&page(vm).dom, n).is_some() {
            state(vm).before.insert(n, f);
        }
    }
    tell_toggled(vm, n, false, true, source);
    Ok(())
}

/// How a popover is closed.
#[derive(Clone, Copy)]
struct Hiding {
    /// The focus goes back to where it was.
    refocus: bool,
    events: bool,
    throws: bool,
    /// Even if it is no popover any more, or in no page.
    whatever: bool,
}
impl Hiding {
    const BY_SCRIPT: Hiding = Hiding {
        refocus: true,
        events: true,
        throws: true,
        whatever: false,
    };
    const QUIETLY: Hiding = Hiding {
        refocus: true,
        events: true,
        throws: false,
        whatever: false,
    };
}
fn hide(vm: &mut Vm, n: NodeId, mut with: Hiding, source: Option<NodeId>) -> Res<()> {
    if !check(vm, n, true, with.throws, None, with.whatever)? {
        return Ok(());
    }
    let nested = !state(vm).busy.insert(n);
    with.events &= !nested;
    let r = hide_inside(vm, n, with, source);
    if !nested {
        state(vm).busy.remove(&n);
    }
    r
}
fn hide_inside(vm: &mut Vm, n: NodeId, with: Hiding, source: Option<NodeId>) -> Res<()> {
    let listed = state(vm).open.get(&n).is_some_and(|&k| k != "manual");
    let doc = page(vm).dom.node(n).doc;
    if listed {
        hide_until(vm, Some(n), with)?;
        if !check(vm, n, true, with.throws, Some(doc), with.whatever)? {
            return Ok(());
        }
    }
    if with.events {
        state(vm).hiding.push(doc);
        let told = before_toggle(vm, n, false, source);
        state(vm).hiding.pop();
        told?;
        if listed && state(vm).auto.contains(&n) && state(vm).auto.last() != Some(&n) {
            hide_until(vm, Some(n), with)?;
        }
        if !check(vm, n, true, with.throws, Some(doc), with.whatever)? {
            return Ok(());
        }
    }
    crate::css::motion::raised(page(vm), n);
    let s = state(vm);
    s.open.remove(&n);
    s.auto.retain(|&x| x != n);
    s.hint.retain(|&x| x != n);
    let before = s.before.remove(&n);
    crate::closing::closed(vm, crate::closing::Open::Node(n));
    page(vm).dom.version += 1;
    if with.events {
        tell_toggled(vm, n, false, false, source);
    }
    if with.refocus {
        crate::picker::closed(vm, n)?;
    }
    if let Some(b) = before.filter(|_| with.refocus) {
        dialog::focus_back(vm, n, b)?;
    }
    Ok(())
}

/// The nearest open popover around or at an element that a tap elsewhere would
/// close.
fn open_around(p: &Page, n: NodeId) -> Option<NodeId> {
    let s = p.part_ref::<Popovers>()?;
    let mut at = Some(n);
    while let Some(n) = at {
        if s.open.get(&n).is_some_and(|&k| k != "manual") {
            return Some(n);
        }
        at = flat_parent(&p.dom, n);
    }
    None
}
fn flat_parent(dom: &Dom, n: NodeId) -> Option<NodeId> {
    dom.assigned_slot(n).or_else(|| dom.composed_parent(n))
}
/// The last opened popover of a list that a new one belongs into, by standing
/// in it or being opened from it.
fn ancestor(vm: &mut Vm, n: NodeId, auto: bool, source: Option<NodeId>) -> Option<NodeId> {
    let p = page(vm);
    let around = flat_parent(&p.dom, n).and_then(|u| open_around(p, u));
    let from = source.and_then(|s| open_around(p, s));
    let s = p.part_ref::<Popovers>()?;
    let list = if auto { &s.auto } else { &s.hint };
    let at = |x: Option<NodeId>| x.and_then(|x| list.iter().position(|&y| y == x));
    at(around).max(at(from)).map(|i| list[i])
}
fn close_all(vm: &mut Vm, auto: bool, with: Hiding) -> Res<()> {
    let with = Hiding {
        throws: false,
        ..with
    };
    loop {
        let s = state(vm);
        let list = if auto { &s.auto } else { &s.hint };
        let Some(&n) = list.last() else {
            return Ok(());
        };
        let before = list.len();
        hide(vm, n, with, None)?;
        // One that is being closed already cannot be closed here again.
        let s = state(vm);
        if (if auto { &s.auto } else { &s.hint }).len() >= before {
            return Ok(());
        }
    }
}
/// Closes every popover opened after this one, or all of them.
fn hide_until(vm: &mut Vm, end: Option<NodeId>, with: Hiding) -> Res<()> {
    let s = state(vm);
    if end.is_some_and(|e| s.hint.contains(&e)) {
        return hide_hints(vm, end, with);
    }
    let place = |x: Option<NodeId>| s.auto.iter().position(|&y| Some(y) == x);
    let at = place(end);
    if at.is_none() || place(s.hint_parent) >= at {
        close_all(vm, false, with)?;
    }
    hide_autos(vm, end, with)
}
/// Closes all but the one that was pressed and what that one is in.
fn hide_around(vm: &mut Vm, end: Option<NodeId>, with: Hiding) -> Res<()> {
    let s = state(vm);
    let hint = end.filter(|e| s.hint.contains(e));
    let auto = if hint.is_some() { s.hint_parent } else { end };
    hide_hints(vm, hint, with)?;
    hide_autos(vm, auto, with)
}
fn hide_hints(vm: &mut Vm, end: Option<NodeId>, with: Hiding) -> Res<()> {
    hide_above(vm, end, false, with)
}
fn hide_autos(vm: &mut Vm, end: Option<NodeId>, with: Hiding) -> Res<()> {
    hide_above(vm, end, true, with)
}
fn hide_above(vm: &mut Vm, end: Option<NodeId>, auto: bool, with: Hiding) -> Res<()> {
    let Some(end) = end else {
        return close_all(vm, auto, with);
    };
    let mut with = Hiding {
        throws: false,
        ..with
    };
    for _ in 0..1000 {
        let s = state(vm);
        let list = if auto { &s.auto } else { &s.hint };
        if !list.contains(&end) || list.last() == Some(&end) {
            return Ok(());
        }
        let last = list[list.len() - 1];
        hide(vm, last, with, None)?;
        let s = state(vm);
        let list = if auto { &s.auto } else { &s.hint };
        if list.last() == Some(&last) {
            // It came back, so listeners get no more turns.
            with.events = false;
        }
    }
    Ok(())
}
/// Before a dialog opens, everything that it does not stand in is closed.
pub fn make_room(vm: &mut Vm, dialog: NodeId) -> Res<()> {
    let end = ancestor(vm, dialog, false, None).or_else(|| ancestor(vm, dialog, true, None));
    let with = Hiding {
        refocus: false,
        ..Hiding::QUIETLY
    };
    hide_around(vm, end, with)
}

pub fn attribute_changed(vm: &mut Vm, n: NodeId) -> Res<()> {
    let p = page(vm);
    let Some(&was) = p.part_ref::<Popovers>().and_then(|s| s.open.get(&n)) else {
        return Ok(());
    };
    if kind(&p.dom, n) == Some(was) {
        return Ok(());
    }
    let with = Hiding {
        whatever: true,
        ..Hiding::QUIETLY
    };
    hide(vm, n, with, None)
}
/// Part of the page was taken out, and what was open in it is not any more.
pub fn removed(vm: &mut Vm, top: NodeId) -> Res<()> {
    let p = page(vm);
    let Some(s) = p.part_ref::<Popovers>() else {
        return Ok(());
    };
    let gone: Vec<NodeId> = s
        .open
        .keys()
        .copied()
        .filter(|&n| p.dom.holds(top, n))
        .collect();
    for n in gone {
        let with = Hiding {
            refocus: false,
            events: false,
            throws: false,
            whatever: true,
        };
        hide(vm, n, with, None)?;
    }
    Ok(())
}

/// Closes what cannot be open any more, though it is still in the page. Nobody
/// hears of it.
pub fn shut(vm: &mut Vm, n: NodeId) {
    let with = Hiding {
        refocus: false,
        events: false,
        throws: false,
        whatever: true,
    };
    // Without events and without the focus nothing of a script runs, and so
    // nothing can go wrong.
    let _ = hide(vm, n, with, None);
}

pub fn any_open(p: &Page) -> bool {
    p.part_ref::<Popovers>()
        .is_some_and(|s| !s.auto.is_empty() || !s.hint.is_empty())
}
/// Whether a tap elsewhere or Escape closes it.
pub fn closes_by_itself(p: &Page, n: NodeId) -> bool {
    p.part_ref::<Popovers>()
        .and_then(|s| s.open.get(&n))
        .is_some_and(|&k| k != "manual")
}
pub fn close_quietly(vm: &mut Vm, n: NodeId) -> Res<()> {
    hide(vm, n, Hiding::QUIETLY, None)
}
/// The popover that a press at `at` belongs to. The button that opens one
/// counts as being inside it.
pub fn pressed(vm: &mut Vm, at: NodeId) -> Option<NodeId> {
    if !any_open(page(vm)) {
        return None;
    }
    let inside = open_around(page(vm), at);
    let mut by_button = None;
    let mut up = Some(at);
    while let Some(n) = up {
        let opened = crate::picker::opened_by(page(vm), n);
        if let Some(t) = opened.or_else(|| popover_target(vm, n)) {
            if open_around(page(vm), t) == Some(t) {
                by_button = Some(t);
                break;
            }
        }
        up = flat_parent(&page(vm).dom, n);
    }
    let s = state(vm);
    let place = |x: Option<NodeId>| {
        let x = x?;
        let hint = s.hint.iter().position(|&y| y == x);
        hint.map(|i| (1, i))
            .or_else(|| s.auto.iter().position(|&y| y == x).map(|i| (0, i)))
    };
    if place(by_button) > place(inside) {
        by_button
    } else {
        inside
    }
}
/// Closes the popovers above the one that was pressed, or all of them.
pub fn light_dismiss(vm: &mut Vm, pressed: Option<NodeId>) -> Res<()> {
    let with = Hiding {
        refocus: false,
        ..Hiding::QUIETLY
    };
    hide_around(vm, pressed, with)
}

// ---- Buttons ----

const COMMANDS: &[&str] = &[
    "toggle-popover",
    "show-popover",
    "hide-popover",
    "close",
    "request-close",
    "show-modal",
];
pub fn command(vm: &mut Vm, n: NodeId) -> Res<Value> {
    let t = page(vm).dom.attr(n, &local_name!("command")).cloned();
    let Some(t) = t else {
        return Ok(vm.new_str(""));
    };
    if t.to_str().starts_with("--") {
        return Ok(conv::value(vm, &t));
    }
    let known = COMMANDS.iter().find(|w| t.eq_ignore_case(w));
    Ok(vm.new_str(known.unwrap_or(&"")))
}
fn popover_target(vm: &mut Vm, n: NodeId) -> Option<NodeId> {
    let p = page(vm);
    let button = p.dom.is_html(n, &local_name!("button"))
        || (forms_input_button(&p.dom, n) && crate::forms::is_input(&p.dom, n));
    if !button || crate::forms::is_disabled(&p.dom, n) {
        return None;
    }
    let t = element(vm, n, &local_name!("popovertarget"))
        .or_else(|| element(vm, n, &local_name!("commandfor")))?;
    let dom = &page(vm).dom;
    let t = dom.meant_by(t)?;
    kind(dom, t).map(|_| t)
}
fn forms_input_button(dom: &Dom, n: NodeId) -> bool {
    use crate::forms::Type;
    matches!(
        crate::forms::input_type(dom, n),
        Type::Submit | Type::Image | Type::Reset | Type::Button
    )
}
/// What a button does to the element it names, when it names one. `on` is what
/// was clicked, the button or something in it.
pub fn press(vm: &mut Vm, button: NodeId, on: Option<NodeId>) -> Res<()> {
    if let Some(target) = element(vm, button, &local_name!("commandfor")) {
        let dom = &page(vm).dom;
        if dom.is_html(button, &local_name!("button")) {
            return match dom.meant_by(target) {
                Some(target) => run_command(vm, button, target),
                None => Ok(()),
            };
        }
    }
    let Some(t) = popover_target(vm, button) else {
        return Ok(());
    };
    let p = page(vm);
    // What stands in the button but opens over the page is not the button.
    let around = |n: NodeId, a: NodeId| crate::focus::flat_ancestors(p, n).any(|x| x == a);
    if t != button && around(t, button) && on.is_some_and(|n| around(n, t)) {
        return Ok(());
    }
    let action = POPOVER_ACTION.say(p.dom.attr(button, &local_name!("popovertargetaction")));
    let open = is_open(p, t);
    match action {
        Some("show") if open => Ok(()),
        Some("hide") if !open => Ok(()),
        _ if open => {
            if check(vm, t, true, false, None, false)? {
                hide(vm, t, Hiding::QUIETLY, Some(button))?;
            }
            Ok(())
        }
        _ => {
            if check(vm, t, false, false, None, false)? {
                show(vm, t, false, Some(button))?;
            }
            Ok(())
        }
    }
}
fn run_command(vm: &mut Vm, button: NodeId, target: NodeId) -> Res<()> {
    let v = command(vm, button)?;
    vm.root(v);
    let what = conv::text(vm, v)?.to_str();
    let custom = what.starts_with("--");
    let p = page(vm);
    let is_dialog = p.dom.is_html(target, &local_name!("dialog"));
    let for_popover = what.ends_with("-popover");
    if what.is_empty()
        || !(custom || for_popover || is_dialog)
        || (for_popover && !crate::reflect::is_a(&p.dom, target, &HTML_ELEMENT))
    {
        return Ok(());
    }
    let source = seen_from(vm, Some(button), target);
    let source = wrap_or_null(vm, source);
    let how = How {
        cancelable: true,
        composed: true,
        ..QUIET
    };
    let e = trusted(
        vm,
        &COMMAND_EVENT,
        "command",
        how,
        &[("source", source), ("command", v)],
    );
    if !dispatch(vm, Target::Node(target), e)? {
        return Ok(());
    }
    let p = page(vm);
    if custom || !p.dom.node(target).connected {
        return Ok(());
    }
    if for_popover {
        if kind(&p.dom, target).is_none() {
            return Ok(());
        }
        let open = is_open(p, target);
        if open && what != "show-popover" {
            return hide(vm, target, Hiding::QUIETLY, Some(button));
        }
        if !open && what != "hide-popover" {
            return show(vm, target, false, Some(button));
        }
        return Ok(());
    }
    let open = p.dom.has_attr(target, &local_name!("open"));
    let result = p.dom.attr(button, &local_name!("value")).cloned();
    match &*what {
        "close" if open => dialog::close(vm, target, result, Some(button)),
        "request-close" if open => dialog::request_close(vm, target, result, Some(button)),
        "show-modal" if !open && !is_open(page(vm), target) => {
            dialog::show_modal(vm, target, Some(button))
        }
        _ => Ok(()),
    }
}

/// The first `summary` in a `details`, which opens it.
pub fn is_summary(dom: &Dom, n: NodeId) -> bool {
    let summary = local_name!("summary");
    if !dom.is_html(n, &summary) {
        return false;
    }
    dom.parent(n).is_some_and(|d| {
        dom.is_html(d, &local_name!("details"))
            && dom.child_elements(d).find(|&c| dom.is_html(c, &summary)) == Some(n)
    })
}

/// For tasks that only have to send a plain event to a node.
pub fn tell(vm: &mut Vm, v: Value, name: &str) -> Res<()> {
    let n = conv::node(vm, v)?;
    fire(vm, Target::Node(n), name, QUIET).map(|_| ())
}
