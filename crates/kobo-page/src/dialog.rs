//! `dialog`.

use crate::conv;
use crate::error::dom_error;
use crate::event::{fire, Target, CANCELABLE};
use crate::focus;
use crate::global::this_is;
use crate::html::DIALOG;
use crate::idl::{op, rw};
use crate::page::{page, wrap, Page, Part};
use crate::popover::{self, before_toggle, make_room, tell_toggled};
use kobo_dom::{local_name, Dom, NodeId, Text};
use kobo_js::{Call, Res, Value, Vm};
use std::any::Any;
use std::collections::HashMap;

#[derive(Default)]
struct Dialogs {
    /// Those that take over the page, in the order they were opened.
    modal: Vec<NodeId>,
    results: HashMap<NodeId, Text>,
    /// What had the focus before.
    before: HashMap<NodeId, NodeId>,
    /// Every open dialog of the page, in the order they were opened.
    open: Vec<NodeId>,
    /// Dialogs and popovers that Escape or the Back button may close, the
    /// latest last. Those closed since are dropped when they are come upon.
    closing: Vec<NodeId>,
    /// Whose page is being asked whether it may close.
    asking: Vec<NodeId>,
    /// The dialog and the popover that the last press began in.
    pressed: Option<(Option<NodeId>, Option<NodeId>)>,
}
impl Part for Dialogs {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn freed(&mut self, gone: &dyn Fn(NodeId) -> bool) {
        self.modal.retain(|&n| !gone(n));
        self.results.retain(|&n, _| !gone(n));
        self.open.retain(|&n| !gone(n));
        self.closing.retain(|&n| !gone(n));
        self.before.retain(|&n, &mut b| !gone(n) && !gone(b));
    }
}
fn state(vm: &mut Vm) -> &mut Dialogs {
    page(vm).states += 1;
    page(vm).part()
}
pub fn is_modal(p: &Page, n: NodeId) -> bool {
    p.part_ref::<Dialogs>()
        .is_some_and(|d| d.modal.contains(&n))
}
pub fn modals(p: &Page) -> &[NodeId] {
    p.part_ref::<Dialogs>().map_or(&[], |d| &d.modal)
}
/// The dialog that everything outside of is out of reach because of.
pub fn top_modal(p: &Page) -> Option<NodeId> {
    p.part_ref::<Dialogs>()?.modal.last().copied()
}
fn is_open(dom: &Dom, n: NodeId) -> bool {
    dom.has_attr(n, &local_name!("open"))
}

pub fn install(vm: &mut Vm) {
    let proto = crate::idl::install(vm, &DIALOG);
    crate::idl::members(
        vm,
        proto,
        &[rw(
            "returnValue",
            |vm, c| {
                let n = this_is(vm, c, &DIALOG)?;
                let t = state(vm).results.get(&n).cloned().unwrap_or_default();
                Ok(conv::value(vm, &t))
            },
            |vm, c| {
                let n = this_is(vm, c, &DIALOG)?;
                let v = c.arg(vm, 0);
                let t = conv::text(vm, v)?;
                state(vm).results.insert(n, t);
                Ok(Value::UNDEFINED)
            },
        )],
        &[
            op("show", 0, |vm, c| {
                let n = this_is(vm, c, &DIALOG)?;
                show(vm, n)?;
                Ok(Value::UNDEFINED)
            }),
            op("showModal", 0, |vm, c| {
                let n = this_is(vm, c, &DIALOG)?;
                show_modal(vm, n, None)?;
                Ok(Value::UNDEFINED)
            }),
            op("close", 0, |vm, c| {
                let n = this_is(vm, c, &DIALOG)?;
                let result = result_of(vm, c)?;
                close(vm, n, result, None)?;
                Ok(Value::UNDEFINED)
            }),
            op("requestClose", 0, |vm, c| {
                let n = this_is(vm, c, &DIALOG)?;
                let result = result_of(vm, c)?;
                request_close(vm, n, result, None)?;
                Ok(Value::UNDEFINED)
            }),
        ],
    );
}
fn result_of(vm: &mut Vm, c: &Call) -> Res<Option<Text>> {
    let v = c.arg(vm, 0);
    if v.is_undefined() {
        return Ok(None);
    }
    conv::text(vm, v).map(Some)
}
/// What closes it besides the page's own scripts.
pub fn closed_by(vm: &mut Vm, n: NodeId) -> Res<Value> {
    let word = closers(page(vm), n);
    Ok(vm.new_str(word))
}
fn closers(p: &Page, n: NodeId) -> &'static str {
    let t = p.dom.attr(n, &local_name!("closedby"));
    ["any", "closerequest", "none"]
        .into_iter()
        .find(|w| t.is_some_and(|t| t.eq_ignore_case(w)))
        .unwrap_or(if is_modal(p, n) {
            "closerequest"
        } else {
            "none"
        })
}

fn wrong<T>(vm: &mut Vm, why: &str) -> Res<T> {
    Err(dom_error(vm, "InvalidStateError", why))
}
fn show(vm: &mut Vm, n: NodeId) -> Res<()> {
    let p = page(vm);
    if is_open(&p.dom, n) {
        if is_modal(p, n) {
            return wrong(vm, "The dialog is open already, over the page.");
        }
        return Ok(());
    }
    if !before_toggle(vm, n, true, None)? || is_open(&page(vm).dom, n) {
        return Ok(());
    }
    open(vm, n, false, None)
}
pub fn show_modal(vm: &mut Vm, n: NodeId, source: Option<NodeId>) -> Res<()> {
    let p = page(vm);
    if is_open(&p.dom, n) {
        if is_modal(p, n) {
            return Ok(());
        }
        return wrong(vm, "The dialog is open already.");
    }
    let node = p.dom.node(n);
    if !node.connected || !crate::legacy::is_seen(p, node.doc) {
        return wrong(vm, "The dialog is not in a page.");
    }
    if crate::popover::is_open(p, n) {
        return wrong(vm, "The dialog is open as a popover.");
    }
    if !before_toggle(vm, n, true, source)? {
        return Ok(());
    }
    let p = page(vm);
    if is_open(&p.dom, n) || !p.dom.node(n).connected || crate::popover::is_open(p, n) {
        return Ok(());
    }
    state(vm).modal.push(n);
    open(vm, n, true, source)
}
fn open(vm: &mut Vm, n: NodeId, modal: bool, source: Option<NodeId>) -> Res<()> {
    tell_toggled(vm, n, true, true, source);
    page(vm).dom.set_attr(n, local_name!("open"), Text::new());
    crate::changes::settle(vm)?;
    if let Some(f) = focused(vm) {
        state(vm).before.insert(n, f);
    }
    make_room(vm, n)?;
    focus_dialog(vm, n, modal)
}
pub fn close(vm: &mut Vm, n: NodeId, result: Option<Text>, source: Option<NodeId>) -> Res<()> {
    if !is_open(&page(vm).dom, n) {
        return Ok(());
    }
    before_toggle(vm, n, false, source)?;
    if !is_open(&page(vm).dom, n) {
        return Ok(());
    }
    tell_toggled(vm, n, true, false, source);
    page(vm).dom.remove_attr(n, &local_name!("open"));
    let s = state(vm);
    s.modal.retain(|&x| x != n);
    if let Some(r) = result {
        s.results.insert(n, r);
    }
    let before = s.before.remove(&n);
    crate::changes::settle(vm)?;
    if let Some(b) = before {
        focus_back(vm, n, b)?;
    }
    let v = wrap(vm, n);
    crate::task::queue(vm, |vm, v| crate::popover::tell(vm, v, "close"), v);
    Ok(())
}
/// Asks the page before closing.
pub fn request_close(
    vm: &mut Vm,
    n: NodeId,
    result: Option<Text>,
    source: Option<NodeId>,
) -> Res<()> {
    let p = page(vm);
    let node = p.dom.node(n);
    if !is_open(&p.dom, n) || !node.connected || !crate::legacy::is_seen(p, node.doc) {
        return Ok(());
    }
    if state(vm).asking.contains(&n) {
        return Ok(());
    }
    state(vm).asking.push(n);
    let may = fire(vm, Target::Node(n), "cancel", CANCELABLE);
    state(vm).asking.retain(|&x| x != n);
    if may? {
        close(vm, n, result, source)?;
    }
    Ok(())
}
/// Notes that a dialog or a popover has opened, above all the others.
pub fn opened(vm: &mut Vm, n: NodeId) {
    let s = state(vm);
    s.closing.retain(|&x| x != n);
    s.closing.push(n);
}
/// The Back button or Escape asks whatever opened last to close. False when
/// nothing takes any notice.
pub fn close_last(vm: &mut Vm) -> Res<bool> {
    let mut at = state(vm).closing.len();
    while at > 0 {
        at -= 1;
        let p = page(vm);
        let Some(&n) = p.part_ref::<Dialogs>().and_then(|s| s.closing.get(at)) else {
            continue;
        };
        if popover::closes_by_itself(p, n) {
            popover::close_quietly(vm, n)?;
            return Ok(true);
        }
        if !is_open(&p.dom, n) {
            state(vm).closing.remove(at);
        } else if closers(p, n) == "none" {
            // It stands above the others and gives them no turn.
            return Ok(false);
        } else {
            request_close(vm, n, None, None)?;
            return Ok(true);
        }
    }
    Ok(false)
}
/// A press began or ended at an element, which closes the dialog and the
/// popovers it was outside of from its beginning to its end. This comes before
/// the page hears of it, so no listener can stand in the way.
pub fn pressed(vm: &mut Vm, n: NodeId, at: (f64, f64), began: bool) -> Res<()> {
    let p = page(vm);
    let none_open = p.part_ref::<Dialogs>().is_none_or(|s| s.open.is_empty());
    if none_open && !popover::any_open(p) {
        return Ok(());
    }
    let here = (pressed_dialog(vm, n, at), popover::pressed(vm, n));
    if began {
        state(vm).pressed = Some(here);
        return Ok(());
    }
    let Some(from) = state(vm).pressed.take() else {
        return Ok(());
    };
    if from.1 == here.1 {
        popover::light_dismiss(vm, here.1)?;
    }
    if from.0 != here.0 {
        return Ok(());
    }
    let Some(&last) = state(vm).open.last() else {
        return Ok(());
    };
    if here.0 == Some(last) || closers(page(vm), last) != "any" {
        return Ok(());
    }
    request_close(vm, last, None, None)
}
fn pressed_dialog(vm: &mut Vm, n: NodeId, at: (f64, f64)) -> Option<NodeId> {
    if is_modal(page(vm), n) && !crate::geometry::is_over(vm, n, at) {
        // What is under the finger is the shade around the dialog.
        return None;
    }
    let p: &Page = page(vm);
    focus::flat_ancestors(p, n).find(|&a| is_dialog(&p.dom, a) && is_open(&p.dom, a))
}
fn is_dialog(dom: &Dom, n: NodeId) -> bool {
    dom.is_html(n, &local_name!("dialog"))
}
/// `open` came or went, by a method or by the page's own hand.
pub fn open_changed(vm: &mut Vm, n: NodeId) {
    let p = page(vm);
    if !is_dialog(&p.dom, n) {
        return;
    }
    let open = is_open(&p.dom, n) && p.dom.node(n).connected;
    let s = state(vm);
    let was = s.open.contains(&n);
    if open && !was {
        s.open.push(n);
        opened(vm, n);
    } else if was && !open {
        s.open.retain(|&x| x != n);
        s.closing.retain(|&x| x != n);
    }
}
/// Part of the page was taken out.
pub fn removed(vm: &mut Vm, top: NodeId) {
    let p = page(vm);
    let Some(d) = p.part_ref::<Dialogs>() else {
        return;
    };
    let gone: Vec<NodeId> = d
        .modal
        .iter()
        .copied()
        .filter(|&n| p.dom.holds(top, n))
        .collect();
    if !gone.is_empty() {
        state(vm).modal.retain(|n| !gone.contains(n));
    }
    let p = page(vm);
    let dom = &p.dom;
    if let Some(s) = p.part_ref::<Dialogs>().filter(|s| !s.open.is_empty()) {
        let left = |n: &NodeId| dom.node(*n).connected;
        let kept: Vec<NodeId> = s.open.iter().copied().filter(left).collect();
        state(vm).open = kept;
    }
}

// ---- The focus ----

pub fn focused(vm: &mut Vm) -> Option<NodeId> {
    focus::focused(page(vm))
}
/// Gives the focus back after `from` has closed, if it was in there or nowhere.
pub fn focus_back(vm: &mut Vm, from: NodeId, to: NodeId) -> Res<()> {
    let p = page(vm);
    let at = focus::focused(p);
    let inside = at.is_none_or(|a| focus::flat_ancestors(p, a).any(|a| a == from));
    if inside {
        focus::focus(vm, to, true)?;
    }
    Ok(())
}
/// A popover only takes the focus when something in it asks for that.
pub fn focus_popover(vm: &mut Vm, n: NodeId) -> Res<()> {
    let p = page(vm);
    if p.dom.is_html(n, &local_name!("dialog")) {
        return focus_dialog(vm, n, false);
    }
    let wishes = |p: &Page, x: NodeId| p.dom.has_attr(x, &local_name!("autofocus"));
    let to = if wishes(p, n) {
        Some(n)
    } else {
        let all: Vec<NodeId> = p.dom.descendants(n).filter(|&x| wishes(p, x)).collect();
        all.into_iter().find(|&x| focus::is_focusable(p, x))
    };
    if let Some(to) = to {
        focus::focus(vm, to, true)?;
    }
    Ok(())
}
fn focus_dialog(vm: &mut Vm, n: NodeId, modal: bool) -> Res<()> {
    let p = page(vm);
    let to = if p.dom.has_attr(n, &local_name!("autofocus")) {
        Some(n)
    } else {
        focus::delegate(p, n, false)
    };
    // When nobody in there wants it, the dialog as a whole has it.
    let to = to.unwrap_or(n);
    if !focus::focus(vm, to, true)? && modal {
        // Nobody in there wants it, and what is behind must not keep it.
        focus::set(vm, None, false)?;
    }
    Ok(())
}
