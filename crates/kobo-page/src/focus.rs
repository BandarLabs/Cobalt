//! Which element the keyboard talks to, and how that moves.

pub mod group;
mod panes;
pub mod reading;
pub mod windows;

use self::reading::Flows;
use crate::conv::{self, this_element, this_node};
use crate::event::{dispatch, trusted, How, Target, FOCUS_EVENT};
use crate::idl::{op, ro, rw, Attr, Method};
use crate::page::{page, wrap_or_null, Page, Part};
use crate::windows::MAIN;
use kobo_dom::{local_name, ns, Data, LocalName, NodeId, Text};
use kobo_js::{Call, RealmId, Res, Value, Vm};
use std::any::Any;
use std::collections::{HashMap, HashSet};

#[derive(Default)]
pub struct Focus {
    /// The element that has the focus. Inside a shadow tree it is the innermost.
    pub at: Option<NodeId>,
    /// Whether the focus should be drawn, which it is not after a tap.
    pub visible: bool,
    /// It is only drawn as somebody can write where they have pressed, which
    /// says nothing of where a script puts it next.
    pressed: bool,
    /// Where the Tab key goes on from when nothing has the focus.
    from: Option<NodeId>,
    /// Counts moves of the focus, so that one made by a listener wins over the
    /// one it was told of.
    moves: u32,
    /// Elements with `autofocus` that came into the document.
    wishes: Vec<NodeId>,
    /// The page's one chance to choose the first focus is over.
    settled: bool,
    /// What the page was like when the element with the focus was last seen to
    /// be one that can have it.
    checked: Option<Checked>,
}
/// The element, the tree with the states of what is in it, the style sheets,
/// the size of the window, and how often the page has been laid out.
type Checked = (NodeId, [u64; 4], (u32, u32), u32);
impl Part for Focus {
    fn per_window() -> bool {
        true
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn nodes(&self) -> Vec<NodeId> {
        self.at
            .into_iter()
            .chain(self.from)
            .chain(self.wishes.iter().copied())
            .collect()
    }
}

/// The element with the focus.
pub fn focused(p: &mut Page) -> Option<NodeId> {
    p.part::<Focus>().at
}

// ---- What can have it ----

/// The same, for those that only look.
pub fn now(p: &Page) -> Option<NodeId> {
    in_realm(p, p.realm)
}
/// The element of a window that the focus is in, which is nowhere while
/// another window has it.
pub(crate) fn in_realm(p: &Page, r: RealmId) -> Option<NodeId> {
    let who = crate::frame::frame_at(p, r);
    let on = (who.is_some() || r == MAIN) && windows::is_on(p, who);
    active(p, r).filter(|_| on)
}
/// The element of a window that has the focus as far as that window goes. A
/// frame has it when something in the frame does.
fn active(p: &Page, r: RealmId) -> Option<NodeId> {
    let at = p.part_of::<Focus>(r).and_then(|f| f.at);
    at.or_else(|| {
        let who = crate::frame::frame_at(p, r);
        windows::toward(p, who).filter(|_| who.is_some() || r == MAIN)
    })
}
/// Whether an element shows a page of its own.
fn is_frame(p: &Page, n: NodeId) -> bool {
    crate::frame::has_page(p, n)
}
/// A key was pressed, so that the reader needs to see where it goes.
pub fn by_keys(p: &mut Page) {
    let f = p.part::<Focus>();
    f.pressed = false;
    if !std::mem::replace(&mut f.visible, true) {
        p.states += 1;
    }
}
/// An element has become something to write in. If it has the focus, that is
/// drawn from now on, however it came there.
pub fn is_written_in(p: &mut Page, n: NodeId) {
    let f = p.part::<Focus>();
    if f.at == Some(n) && !std::mem::replace(&mut f.visible, true) {
        f.pressed = true;
        p.states += 1;
    }
}
/// Whether the focus should be drawn, as it came by the keyboard or is in
/// something to write in.
pub fn is_visible(p: &Page) -> bool {
    p.part_ref::<Focus>().is_some_and(|f| f.visible)
}
/// The elements with the focus of all windows that have it, each with whether
/// it should be drawn.
pub fn all(p: &Page) -> Vec<(NodeId, bool)> {
    let windows = crate::frame::windows(p).into_iter();
    let one = |r| {
        let is_visible = p.part_of::<Focus>(r).is_some_and(|f| f.visible);
        in_realm(p, r).map(|at| (at, is_visible))
    };
    windows.filter_map(one).collect()
}
/// Whether an element counts as having the focus: it has it itself, or
/// something in its shadow tree has.
pub fn shows(p: &Page, n: NodeId) -> bool {
    let r = p.realm_of_node(n);
    let Some(at) = in_realm(p, r) else {
        return false;
    };
    if at == n {
        return true;
    }
    let mut root = p.dom.root(at);
    while let Some(s) = p.dom.shadow(root) {
        if s.host == n {
            return true;
        }
        root = p.dom.root(s.host);
    }
    false
}
pub fn is_html_of(p: &Page, n: NodeId, names: &[LocalName]) -> bool {
    p.dom
        .element(n)
        .is_some_and(|e| e.name.ns == ns!(html) && names.contains(&e.name.local))
}
/// Where a node is shown: its slot, its parent, or the host of its tree.
pub fn flat_parent(p: &Page, n: NodeId) -> Option<NodeId> {
    p.dom.assigned_slot(n).or_else(|| p.dom.composed_parent(n))
}
/// A node with everything it is inside of, as it is shown.
pub fn flat_ancestors(p: &Page, n: NodeId) -> impl Iterator<Item = NodeId> + '_ {
    std::iter::successors(Some(n), move |&n| flat_parent(p, n))
}

/// The same as far as each is shown in the next: what a host has no slot for is
/// shown in nothing, though it is still found in the tree of the page.
pub fn with_way_up(p: &Page, n: NodeId) -> impl Iterator<Item = NodeId> + '_ {
    let mut is_over = false;
    flat_ancestors(p, n).take_while(move |&a| {
        let is_apart = p.dom.assigned_slot(a).is_none()
            && p.dom
                .parent(a)
                .and_then(|up| p.dom.element(up))
                .is_some_and(|e| e.shadow.is_some());
        !std::mem::replace(&mut is_over, is_apart)
    })
}
/// `tabindex`, when it is a number.
pub fn tab_index(p: &Page, n: NodeId) -> Option<i32> {
    let t = p.dom.attr(n, &local_name!("tabindex"))?;
    integer(t)
}
/// The standard's rules for reading an integer.
pub fn integer(t: &Text) -> Option<i32> {
    let s = t.to_str();
    let s = s.trim_start_matches([' ', '\t', '\n', '\x0C', '\r']);
    let (sign, digits) = match s.as_bytes().first()? {
        b'-' => (-1, &s[1..]),
        b'+' => (1, &s[1..]),
        _ => (1, s),
    };
    let end = digits
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(digits.len());
    let n: i64 = digits[..end].parse().ok()?;
    i32::try_from(sign * n).ok()
}

/// A `summary` that opens and closes the `details` it is in.
pub fn is_details_summary(p: &Page, n: NodeId) -> bool {
    is_html_of(p, n, &[local_name!("summary")])
        && p.dom.parent(n).is_some_and(|d| {
            is_html_of(p, d, &[local_name!("details")])
                && p.dom
                    .child_elements(d)
                    .find(|&c| is_html_of(p, c, &[local_name!("summary")]))
                    == Some(n)
        })
}
/// A form control that is switched off.
pub fn is_disabled(p: &Page, n: NodeId) -> bool {
    let choice = [local_name!("option"), local_name!("optgroup")];
    !is_html_of(p, n, &choice) && crate::forms::is_disabled(&p.dom, n)
}
/// The element a person edits as a whole, for a node that can be edited.
pub fn editing_host(p: &Page, n: NodeId) -> Option<NodeId> {
    let mut host = None;
    for a in std::iter::once(n).chain(p.dom.ancestors(n)) {
        match editable(p, a) {
            Some(true) => host = Some(a),
            Some(false) => return host,
            None => {}
        }
    }
    crate::editing::designed_root(p, n).or(host)
}
fn editable(p: &Page, n: NodeId) -> Option<bool> {
    let e = p.dom.element(n)?;
    if e.name.ns != ns!(html) {
        return None;
    }
    let v = p.dom.attr(n, &local_name!("contenteditable"))?;
    let v = v.to_ascii_lower().to_str();
    match &*v {
        "" | "true" | "plaintext-only" => Some(true),
        "false" => Some(false),
        _ => None,
    }
}

/// Whether anything of an element is on the page: not when it, or something
/// around it, is not shown.
pub fn is_shown(p: &Page, n: NodeId) -> bool {
    if !p.dom.node(n).connected || p.dom.node(n).doc != p.doc() {
        return false;
    }
    let mut below = n;
    for a in flat_ancestors(p, n) {
        let Data::Element(e) = &p.dom.node(a).data else {
            // The contents of a host that no slot takes are not shown.
            below = a;
            continue;
        };
        if a != n {
            if let Some(shadow) = e.shadow {
                if below != shadow {
                    return false;
                }
            }
            if e.name.ns == ns!(html)
                && e.name.local == local_name!("details")
                && !p.dom.has_attr(a, &local_name!("open"))
                && !is_details_summary(p, below)
            {
                return false;
            }
        }
        if e.name.ns == ns!(html)
            && matches!(
                &*e.name.local,
                "head" | "script" | "style" | "template" | "title" | "meta" | "link" | "noscript"
            )
        {
            return false;
        }
        if hidden_by_style(p, a, a == n) || is_closed(p, a) {
            return false;
        }
        below = a;
    }
    true
}
/// Whether an element is a dialog or popover that is not open.
fn is_closed(p: &Page, n: NodeId) -> bool {
    let dialog = p.dom.is_html(n, &local_name!("dialog"));
    let is_closed = (dialog && !p.dom.has_attr(n, &local_name!("open")))
        || crate::popover::kind(&p.dom, n).is_some();
    // A page may show one all the same, by a style of its own.
    is_closed && !crate::popover::is_open(p, n) && !crate::picker::is_spread(p, n) && {
        let boxes = p.part_ref::<crate::boxes::Boxes>();
        !boxes.is_some_and(|b| b.has_box(n))
    }
}
/// Whether an element's own style or attributes hide it.
fn hidden_by_style(p: &Page, n: NodeId, itself: bool) -> bool {
    if p.dom.has_attr(n, &local_name!("hidden")) {
        return true;
    }
    let Some(style) = p.dom.attr(n, &local_name!("style")) else {
        return false;
    };
    style.to_str().split(';').any(|d| {
        let Some((name, value)) = d.split_once(':') else {
            return false;
        };
        let (name, value) = (name.trim(), value.trim().trim_end_matches("!important"));
        (name.eq_ignore_ascii_case("display") && value.trim().eq_ignore_ascii_case("none"))
            || (itself
                && name.eq_ignore_ascii_case("visibility")
                && matches!(&*value.trim().to_ascii_lowercase(), "hidden" | "collapse"))
    })
}
/// Whether something around a node keeps it from being touched at all.
pub fn is_inert(p: &Page, n: NodeId) -> bool {
    // An open modal dialog keeps the page behind it out of reach, and is in
    // reach itself whatever is around it.
    let modal = crate::dialog::top_modal(p, p.dom.node(n).doc);
    for a in flat_ancestors(p, n) {
        if is_inert_itself(p, a) {
            return true;
        }
        if Some(a) == modal {
            return false;
        }
    }
    modal.is_some()
}
/// Whether an element says so of itself.
pub fn is_inert_itself(p: &Page, n: NodeId) -> bool {
    p.dom.element(n).is_some_and(|e| e.name.ns == ns!(html))
        && p.dom.has_attr(n, &local_name!("inert"))
}

/// Whether an element is of a kind that takes the focus without being told.
fn takes_focus(p: &Page, n: NodeId) -> bool {
    let Some(e) = p.dom.element(n) else {
        return false;
    };
    let has = |name: LocalName| p.dom.has_attr(n, &name);
    if e.name.ns == ns!(svg) || e.name.ns == ns!(mathml) {
        return e.name.local == local_name!("a")
            && (has(local_name!("href"))
                || p.dom
                    .attr_ns(n, &ns!(xlink), &local_name!("href"))
                    .is_some());
    }
    if e.name.ns != ns!(html) {
        return false;
    }
    match &*e.name.local {
        "a" | "area" => has(local_name!("href")),
        "input" => !is_hidden_input(p, n),
        // In a list that the page draws its options have the focus.
        "select" => !crate::picker::is_page_list(p, n),
        "button" | "textarea" | "iframe" | "embed" => true,
        "option" => crate::picker::is_reached(p, n),
        "audio" | "video" => has(local_name!("controls")),
        "summary" => is_details_summary(p, n),
        // By a script or when it opens, never by the Tab key.
        "dialog" => has(local_name!("open")) || crate::popover::is_open(p, n),
        _ => false,
    }
}
fn is_hidden_input(p: &Page, n: NodeId) -> bool {
    is_html_of(p, n, &[local_name!("input")])
        && p.dom
            .attr(n, &local_name!("type"))
            .is_some_and(|t| t.eq_ignore_case("hidden"))
}
/// Whether an element can have the focus.
pub fn is_focusable(p: &Page, n: NodeId) -> bool {
    p.dom.is_element(n)
        // A slot has no box of its own, only what is put into it has.
        && !p.dom.is_html(n, &local_name!("slot"))
        // This is what a control looks like, and pressing it presses that.
        && !p.dom.is_first_button(n)
        // Nobody sees an option of its own unless the page draws it.
        && (!p.dom.is_html(n, &local_name!("option")) || crate::picker::is_reached(p, n))
        && (tab_index(p, n).is_some()
            || takes_focus(p, n)
            || editing_host(p, n) == Some(n)
            || is_whole_drawing(p, n)
            || panes::is_pane(p, n))
        && !crate::svg::shape::is_apart(&p.dom, n)
        && !is_disabled(p, n)
        && !is_hidden_input(p, n)
        && is_shown(p, n)
        && !crate::boxes::unseen::is_shut_away(p, n)
        && !is_inert(p, n)
}
/// A document that is a drawing has nothing else to give the focus to.
fn is_whole_drawing(p: &Page, n: NodeId) -> bool {
    let e = p.dom.element(n);
    e.is_some_and(|e| e.name.ns == ns!(svg) && e.name.local == local_name!("svg"))
        && p.dom.parent(n) == Some(p.dom.node(n).doc)
}
/// Whether the host of a shadow tree gives the focus to something inside.
fn delegates(p: &Page, n: NodeId) -> Option<NodeId> {
    let shadow = p.dom.element(n)?.shadow?;
    p.dom
        .shadow(shadow)
        .is_some_and(|s| s.delegates_focus)
        .then_some(shadow)
}
/// What gets the focus when it is given to `n`.
fn area_of(p: &mut Page, n: NodeId) -> Option<NodeId> {
    let Some(shadow) = delegates(p, n) else {
        return is_focusable(p, n).then_some(n);
    };
    if !is_shown(p, n) || is_inert(p, n) {
        return None;
    }
    // It is there already.
    if let Some(at) = focused(p) {
        if flat_ancestors(p, at).any(|a| a == n) {
            return Some(at);
        }
    }
    delegate(p, shadow)
}
/// The first element inside `root` that takes the focus, or the one that asks
/// for it with `autofocus`.
pub fn delegate(p: &mut Page, root: NodeId) -> Option<NodeId> {
    // A dialog starts at something the Tab key would come to as well.
    // Its page may ask for another.
    let by_key = p.dom.is_html(root, &local_name!("dialog"));
    let may_start = |p: &Page, n: NodeId| {
        !by_key
            || p.dom.has_attr(n, &local_name!("autofocus"))
            || tab_index(p, n).is_none_or(|i| i >= 0) && !panes::is_only_pane(p, n)
    };
    let all: Vec<NodeId> = p.dom.descendants(root).collect();
    let wishes = all
        .iter()
        .copied()
        .filter(|&n| p.dom.has_attr(n, &local_name!("autofocus")));
    let wishes: Vec<NodeId> = wishes.collect();
    for n in wishes.into_iter().chain(all) {
        if !p.dom.is_element(n) {
            continue;
        }
        if let Some(shadow) = delegates(p, n) {
            if is_shown(p, n) && !is_inert(p, n) {
                if let Some(found) = delegate(p, shadow) {
                    return Some(found);
                }
            }
            continue;
        }
        if is_focusable(p, n) && may_start(p, n) {
            return Some(n);
        }
    }
    None
}

// ---- Moving it ----

/// Gives an element the focus. False when it cannot have it.
pub fn focus(vm: &mut Vm, n: NodeId, visible: bool) -> Res<bool> {
    // How large a box around it is may decide whether it is shown, and whether
    // a page draws a list itself is known once that has been laid out.
    let is_option = page(vm).dom.is_html(n, &local_name!("option"));
    if is_option || crate::css::containers::is_any(page(vm)) {
        crate::layout::refresh_for_script(vm);
    }
    panes::look(vm, n);
    let to = area_of(page(vm), n);
    let Some(to) = to.filter(|&to| is_styled_to_show(vm, to)) else {
        return Ok(false);
    };
    set(vm, Some(to), visible)?;
    Ok(true)
}
/// Whether the style sheets leave an element where a person can use it. A box
/// that a label switches in secret is often hidden, and what is pressed there
/// must not take the focus from the page.
pub(crate) fn is_styled_to_show(vm: &mut Vm, n: NodeId) -> bool {
    // The parts of a picture are never shown themselves.
    page(vm).dom.is_html(n, &local_name!("area"))
        || crate::css::is_shown(vm, n) && crate::css::value(vm, n, "visibility") == "visible"
}
/// The focus follows a press of the finger or mouse on `n`: to the nearest
/// element that takes it, or away.
pub fn follow_press(vm: &mut Vm, n: NodeId) -> Res<()> {
    let p = page(vm);
    p.part::<Focus>().from = Some(n);
    let around: Vec<NodeId> = flat_ancestors(p, n).collect();
    let to = around.into_iter().find_map(|a| {
        // A pane is scrolled by the finger or the wheel, and pressing on what
        // is in it is meant for that.
        if panes::is_only_pane(page(vm), a) {
            return None;
        }
        let to = area_of(page(vm), a);
        to.filter(|&to| is_styled_to_show(vm, to))
    });
    let types = to.is_some_and(|t| crate::ui::takes_text(page(vm), t));
    set(vm, to, types)?;
    let f = page(vm).part::<Focus>();
    f.pressed = types && f.at == to;
    if to.is_none() {
        if f.at.is_none() {
            // Tab starts here, but a script moving focus has no focused
            // control to inherit a hidden ring from.
            f.from = Some(n);
            f.visible = true;
        }
        // The window itself has been pressed, if nothing in it.
        let p = page(vm);
        let own = crate::frame::frame_at(p, p.realm);
        let old = windows::current(p);
        if old != own {
            windows::leave_for(vm, own)?;
        }
    }
    Ok(())
}

/// The focus goes to `to`, and everybody concerned hears of it.
pub fn set(vm: &mut Vm, to: Option<NodeId>, visible: bool) -> Res<()> {
    let f = page(vm).part::<Focus>();
    let old = f.at;
    // A tap on nothing in particular leaves the page its wish.
    f.settled |= to.is_some() || old.is_some();
    let keep = page(vm).held.len();
    page(vm).held.extend(old.into_iter().chain(to));
    let r = pass(vm, old, to, visible);
    page(vm).held.truncate(keep);
    r
}
fn pass(vm: &mut Vm, old: Option<NodeId>, to: Option<NodeId>, visible: bool) -> Res<()> {
    if let Some(to) = to {
        windows::come(vm, to)?;
    }
    if old != to {
        shift(vm, to, visible)?;
    }
    let p = page(vm);
    if p.part::<Focus>().at != to {
        return Ok(());
    }
    match to {
        Some(to) => windows::arrived(vm, to),
        None if old.is_some_and(|n| is_frame(p, n)) => {
            let own = crate::frame::frame_at(p, p.realm);
            windows::move_to(vm, own)
        }
        None => Ok(()),
    }
}
/// Nothing in the running window has the focus any more.
fn clear(vm: &mut Vm) -> Res<()> {
    shift(vm, None, false)
}
/// Moves the focus within the running window.
/// How often the focus has moved in the running window.
pub fn moves(vm: &mut Vm) -> u32 {
    page(vm).part::<Focus>().moves
}
/// Puts the focus where a new page would have it: on what asks for it, or on
/// nothing.
pub fn begin_anew(vm: &mut Vm) -> Res<()> {
    let p = page(vm);
    let asks = |&n: &NodeId| p.dom.has_attr(n, &local_name!("autofocus"));
    let all: Vec<NodeId> = p.dom.descendants(p.doc()).filter(asks).collect();
    let to = all.into_iter().find_map(|n| area_of(p, n));
    set(vm, to, false)?;
    // The Tab key begins at the top again as well.
    let f = page(vm).part::<Focus>();
    if f.at == to {
        f.from = to;
    }
    Ok(())
}
fn shift(vm: &mut Vm, to: Option<NodeId>, visible: bool) -> Res<()> {
    let f = page(vm).part::<Focus>();
    let old = f.at;
    if old == to {
        return Ok(());
    }
    f.moves += 1;
    let moves = f.moves;
    let keep = page(vm).held.len();
    page(vm).held.extend(old.into_iter().chain(to));
    let r = change(vm, old, to, visible, moves);
    page(vm).held.truncate(keep);
    r
}
fn change(
    vm: &mut Vm,
    old: Option<NodeId>,
    to: Option<NodeId>,
    visible: bool,
    moves: u32,
) -> Res<()> {
    let current = |vm: &mut Vm| page(vm).part::<Focus>().moves == moves;
    if let Some(old) = old {
        // What was typed counts as changed once the person goes on.
        crate::ui::leaving(vm, old)?;
        if !current(vm) {
            return Ok(());
        }
        page(vm).states += 1;
        let f = page(vm).part::<Focus>();
        f.at = None;
        f.from = Some(old);
        tell(vm, old, "blur", to)?;
        if current(vm) {
            tell(vm, old, "focusout", to)?;
        }
        if !current(vm) {
            return Ok(());
        }
    }
    let Some(to) = to else { return Ok(()) };
    // A listener may have taken it away in the meantime.
    if !is_focusable(page(vm), to) {
        return Ok(());
    }
    page(vm).states += 1;
    let f = page(vm).part::<Focus>();
    f.at = Some(to);
    f.from = Some(to);
    f.visible = visible;
    f.pressed = false;
    group::remember(page(vm), to);
    crate::ui::entering(vm, to)?;
    tell(vm, to, "focus", old)?;
    if current(vm) {
        tell(vm, to, "focusin", old)?;
    }
    Ok(())
}
fn tell(vm: &mut Vm, n: NodeId, kind: &str, other: Option<NodeId>) -> Res<()> {
    let p = page(vm);
    if !windows::is_in_front(p, crate::frame::frame_at(p, p.realm)) {
        return Ok(());
    }
    tell_anyway(vm, n, kind, other)
}
fn tell_anyway(vm: &mut Vm, n: NodeId, kind: &str, other: Option<NodeId>) -> Res<()> {
    let to = Target::Node(n);
    tell_target(vm, to, kind, other)
}
fn tell_target(vm: &mut Vm, to: Target, kind: &str, other: Option<NodeId>) -> Res<()> {
    let how = How {
        bubbles: kind.len() > "focus".len(),
        cancelable: false,
        composed: true,
    };
    // One that a listener moved to another document is not told of there.
    let dom = &page(vm).dom;
    let other = other.filter(|&o| match to {
        Target::Node(n) => dom.node(o).doc == dom.node(n).doc,
        Target::Obj(_) => false,
    });
    let other = wrap_or_null(vm, other);
    let view = crate::windows::this(vm);
    let fields = [("relatedTarget", other), ("view", view)];
    let e = trusted(vm, &FOCUS_EVENT, kind, how, &fields);
    dispatch(vm, to, e).map(|_| ())
}

/// A subtree left the document, perhaps with the focus in it. Nobody is told.
pub fn removed(vm: &mut Vm, top: NodeId, parent: NodeId) {
    let p = page(vm);
    let Some(at) = focused(p) else { return };
    let f = p.part::<Focus>();
    if let Some(from) = f.from {
        if from != at {
            f.from = None;
        }
    }
    let is_there = p.dom.node(at).connected && p.dom.node(at).doc == p.doc();
    // It is lost even if this was only put into another place. What is shown in
    // a slot stays where it is when the slot goes.
    let mut around = std::iter::successors(Some(at), |&n| p.dom.composed_parent(n));
    if is_there && !around.any(|n| n == top) {
        return;
    }
    p.states += 1;
    let f = p.part::<Focus>();
    f.at = None;
    f.from = Some(parent);
    f.moves += 1;
}
/// Takes the focus away from what can no longer have it. Done with each frame,
/// so that something hidden and shown again in one go keeps it. A page that
/// is as it was at the last frame is not looked at again.
pub fn fix_up(vm: &mut Vm) -> Res<()> {
    let Some(at) = focused(page(vm)) else {
        return Ok(());
    };
    let now = as_it_is(vm, at);
    if page(vm).part::<Focus>().checked == Some(now) {
        return Ok(());
    }
    // As long as some rules are not known yet nobody can say what they hide.
    if !crate::css::matching::is_fresh(vm) {
        page(vm).tasks.draw();
        return Ok(());
    }
    if !is_focusable(page(vm), at) || !is_styled_to_show(vm, at) {
        return set(vm, None, false);
    }
    // Asking for styles may have brought more of them up to date.
    let now = as_it_is(vm, at);
    page(vm).part::<Focus>().checked = Some(now);
    Ok(())
}
fn as_it_is(vm: &mut Vm, at: NodeId) -> Checked {
    let sheets = crate::css::sheets::sheets(vm);
    let (sheets, whole) = (sheets.version, sheets.whole);
    let p = page(vm);
    let laid_out = p.part_ref::<crate::boxes::Boxes>();
    let laid_out = laid_out.map_or(0, crate::boxes::Boxes::times);
    let size = (p.options.width, p.options.height);
    (at, [p.dom.version, p.states, sheets, whole], size, laid_out)
}

// ---- `autofocus` ----

/// An element with `autofocus` came into the document.
pub fn wish(vm: &mut Vm, n: NodeId) {
    let p = page(vm);
    if p.dom.node(n).doc != p.doc() || p.part::<Focus>().settled {
        return;
    }
    // A frame of another site may not take the reader somewhere.
    let own = crate::frame::frame_at(p, p.realm);
    if windows::way_up(p, own).any(|w| !windows::may_look(p, w)) {
        return;
    }
    let f = p.part::<Focus>();
    f.wishes.retain(|&w| w != n);
    f.wishes.push(n);
    p.tasks.draw();
}
/// Gives the focus to the first element that asked for it and can have it.
pub fn grant(vm: &mut Vm) -> Res<()> {
    let p = page(vm);
    if p.part::<Focus>().wishes.is_empty() {
        return Ok(());
    }
    if p.part::<Focus>().settled {
        p.part::<Focus>().wishes.clear();
        return Ok(());
    }
    // Something in one of the windows around has it already, or an address
    // names a place in one of them, which is what the person came for.
    let own = crate::frame::frame_at(p, p.realm);
    let around: Vec<windows::Who> = windows::way_up(p, own).collect();
    for (i, &who) in around.iter().enumerate() {
        let taken = |vm: &mut Vm| {
            let p = page(vm);
            let last = i + 1 == around.len();
            let over = last && (p.part::<Focus>().settled || active(p, p.realm).is_some());
            over || crate::location::pointed_at(p).is_some()
        };
        if windows::in_window(vm, who, taken) == Some(true) {
            let f = page(vm).part::<Focus>();
            f.wishes.clear();
            f.settled = true;
            return Ok(());
        }
    }
    let settle = |vm: &mut Vm| page(vm).part::<Focus>().settled = true;
    while !page(vm).part::<Focus>().wishes.is_empty() {
        let n = page(vm).part::<Focus>().wishes.remove(0);
        let p = page(vm);
        if !p.dom.node(n).connected || p.dom.node(n).doc != p.doc() {
            continue;
        }
        if let Some(to) = area_of(p, n) {
            p.part::<Focus>().wishes.clear();
            if let Some(&top) = around.last() {
                windows::in_window(vm, top, settle);
            }
            return set(vm, Some(to), true);
        }
    }
    Ok(())
}

// ---- The Tab key ----

/// The radio button of a group that Tab stops at: the chosen one, or the first.
fn is_group_stop(p: &mut Page, n: NodeId) -> bool {
    let radio = |p: &Page, n: NodeId| {
        is_html_of(p, n, &[local_name!("input")])
            && p.dom
                .attr(n, &local_name!("type"))
                .is_some_and(|t| t.eq_ignore_case("radio"))
    };
    if !radio(p, n) {
        return true;
    }
    let Some(name) = p.dom.attr(n, &local_name!("name")).cloned() else {
        return true;
    };
    if name.is_empty() || crate::ui::is_checked(p, n) {
        return true;
    }
    let (root, form) = (p.dom.root(n), crate::html::form_owner(p, n));
    let group: Vec<NodeId> = p
        .dom
        .descendants(root)
        .filter(|&x| radio(p, x) && p.dom.attr(x, &local_name!("name")) == Some(&name))
        .collect();
    let mut group = group
        .into_iter()
        .filter(|&x| crate::html::form_owner(p, x) == form)
        .filter(|&x| is_focusable(p, x));
    let group: Vec<NodeId> = group.by_ref().collect();
    if group.iter().any(|&x| crate::ui::is_checked(p, x)) {
        return false;
    }
    // Coming from inside the group, it is the one that was left.
    group.first() == Some(&n) || focused(p) == Some(n)
}

/// The popovers that are gone through right after the button that they were
/// opened with, wherever they are, by that button.
fn opened_by(p: &Page) -> HashMap<NodeId, NodeId> {
    let mut opened = HashMap::new();
    for n in crate::popover::top_layer(p) {
        let by = crate::popover::source(p, n);
        let is_there = |&b: &NodeId| {
            is_focusable(p, b)
                && tab_index(p, b).is_none_or(|i| i >= 0)
                && !flat_ancestors(p, b).any(|a| a == n)
        };
        if let Some(by) = by.filter(is_there) {
            opened.insert(by, n);
        }
    }
    opened
}
/// Everything Tab stops at, in its order. A shadow tree and the contents of a
/// slot are each gone through as a whole at the place of their owner. What
/// Tab never reaches is left out, except `from` and the trees it is in, so
/// that there is a way on from it.
pub fn tab_order(p: &mut Page, from: Option<NodeId>, flows: &Flows) -> Vec<NodeId> {
    let around: HashSet<NodeId> = from
        .into_iter()
        .flat_map(|n| flat_ancestors(p, n))
        .collect();
    enum Work {
        Stop(NodeId),
        Scope(NodeId),
    }
    let opened = opened_by(p);
    let elsewhere: HashSet<NodeId> = opened.values().copied().collect();
    let mut out = Vec::new();
    let mut work = vec![Work::Scope(p.doc())];
    while let Some(w) = work.pop() {
        let owner = match w {
            Work::Stop(n) => {
                out.push(n);
                continue;
            }
            Work::Scope(n) => n,
        };
        // (tabindex, element, whether it owns a scope)
        let mut found: Vec<(i32, NodeId, bool)> = Vec::new();
        let flow = flows.get(&owner);
        let mut open: Vec<NodeId> = match flow {
            Some(list) => list.clone(),
            None => roots_of(p, owner),
        };
        open.reverse();
        while let Some(n) = open.pop() {
            let Some(e) = p.dom.element(n) else { continue };
            if elsewhere.contains(&n) {
                continue;
            }
            let own = tab_index(p, n);
            let is_slot = e.name.ns == ns!(html) && e.name.local == local_name!("slot");
            if e.shadow.is_some() || is_slot {
                let i = own.unwrap_or(0);
                // A group reaches into what Tab would go past.
                if i >= 0 || around.contains(&n) || group::is_in_one(p, n) {
                    found.push((i, n, true));
                }
                continue;
            }
            let i = own.unwrap_or_else(|| not_by_key(p, n));
            // Each item of a box with an order of its own is gone through as a
            // whole, and so is such a box.
            if flow.is_some() || flows.contains_key(&n) {
                found.push((i, n, true));
                continue;
            }
            if (i >= 0 || from == Some(n)) && is_focusable(p, n) {
                found.push((i, n, false));
            }
            let mut children: Vec<NodeId> = p.dom.child_elements(n).collect();
            children.reverse();
            open.extend(children);
        }
        // What Tab does not reach comes right before what follows it in the
        // tree, wherever that has its turn.
        let mut turn = i32::MAX;
        let mut turns = HashMap::new();
        for &(i, n, _) in found.iter().rev() {
            if i >= 0 {
                turn = if i == 0 { i32::MAX } else { i };
            }
            turns.insert(n, turn);
        }
        if flow.is_none() {
            found.sort_by_key(|f| turns[&f.1]);
        }
        for (i, n, scope) in found.into_iter().rev() {
            if let Some(&over) = opened.get(&n) {
                work.push(Work::Scope(over));
                if tab_index(p, over).is_some_and(|i| i >= 0) && is_focusable(p, over) {
                    work.push(Work::Stop(over));
                }
            }
            if scope {
                work.push(Work::Scope(n));
                let stops = i >= 0 || from == Some(n);
                if stops && is_focusable(p, n) && delegates(p, n).is_none() {
                    work.push(Work::Stop(n));
                }
            } else {
                work.push(Work::Stop(n));
            }
        }
    }
    let mut stops = HashMap::new();
    out.retain(|&n| match crate::picker::list_of(p, n) {
        Some(list) => {
            let stop = stops.entry(list);
            *stop.or_insert_with(|| crate::picker::stop_in(p, list)) == Some(n)
        }
        None => from == Some(n) || is_group_stop(p, n),
    });
    out
}
fn not_by_key(p: &Page, n: NodeId) -> i32 {
    if p.dom.is_html(n, &local_name!("dialog")) {
        -1
    } else {
        0
    }
}
/// The topmost elements of a scope.
fn roots_of(p: &Page, owner: NodeId) -> Vec<NodeId> {
    if let Some(e) = p.dom.element(owner) {
        if let Some(s) = e.shadow {
            return p.dom.child_elements(s).collect();
        }
        let root = p.dom.root(owner);
        if let Some(host) = p.dom.shadow(root).map(|s| s.host) {
            let taken: Vec<NodeId> = p
                .dom
                .child_elements(host)
                .filter(|&c| p.dom.assigned_slot(c) == Some(owner))
                .collect();
            if !taken.is_empty() {
                return taken;
            }
        }
    }
    p.dom.child_elements(owner).collect()
}

/// Moves the focus as the Tab key does, into frames and out of them. False
/// when it left the last element, and with it the page.
pub fn tab(vm: &mut Vm, back: bool) -> Res<bool> {
    let p = page(vm);
    let mut from = p.part::<Focus>().at.or(p.part::<Focus>().from);
    let mut r = p.realm;
    loop {
        let next = vm.in_realm(r, |vm| {
            // What scrolls and what is in the order of its boxes hangs on them.
            crate::layout::refresh_for_script(vm);
            let flows = reading::flows(vm);
            tab_stop(vm, from, back, &flows)
        });
        let p = page(vm);
        if let Some(n) = next {
            if is_frame(p, n) {
                if let Some(inside) = crate::frame::ensure(vm, n) {
                    (r, from) = (inside, None);
                    continue;
                }
            }
            vm.in_realm(r, |vm| {
                set(vm, next, true)?;
                if now(page(vm)) == next {
                    come_into_sight(vm, n);
                }
                Ok(())
            })?;
            return Ok(true);
        }
        let Some(n) = crate::frame::frame_at(p, r).filter(|&n| crate::frame::is_inside(p, n))
        else {
            break;
        };
        (r, from) = (crate::windows::realm_around(p, n), Some(n));
    }
    set(vm, None, true)?;
    vm.in_realm(r, |vm| {
        page(vm).part::<Focus>().from = None;
        let own = crate::frame::frame_at(page(vm), r);
        windows::move_to(vm, own)
    })?;
    Ok(false)
}
/// Where a key takes its effect: at what has the focus, else where somebody
/// was last on the page.
pub fn whereabouts(p: &Page) -> Option<NodeId> {
    let f = p.part_ref::<Focus>();
    let known = f.and_then(|f| f.at.or(f.from));
    known
        .filter(|&n| p.dom.node(n).connected)
        .or_else(|| p.dom.document_element(p.doc()))
}
/// Has keys go on from an element as if somebody had pressed on it, also from
/// one that cannot have the focus.
pub fn go_on_from(p: &mut Page, n: NodeId) {
    p.part::<Focus>().from = Some(n);
}
/// Where Tab leads from an element, or from the start or end of the page.
fn tab_stop(vm: &mut Vm, from: Option<NodeId>, back: bool, flows: &Flows) -> Option<NodeId> {
    let p = page(vm);
    let from = from.filter(|&n| p.dom.node(n).connected);
    let order = tab_order(p, from, flows);
    let aside = opened_by(p).into_values().collect();
    let order = group::gather(vm, from, order, &aside);
    let p = page(vm);
    let here = from.and_then(|f| order.iter().position(|&n| n == f));
    // The first of all that may come next, by its place in the order.
    let next = match (here, from) {
        (Some(i), _) if back => i.checked_sub(1),
        (Some(i), _) => Some(i + 1),
        (None, Some(f)) => {
            // The nearest one after the place the person was at, or before it.
            let place = |n: NodeId| order_across(&p.dom, n, f);
            if back {
                order
                    .iter()
                    .rposition(|&n| place(n) == std::cmp::Ordering::Less)
            } else {
                order
                    .iter()
                    .position(|&n| place(n) == std::cmp::Ordering::Greater)
            }
        }
        (None, None) if back => order.len().checked_sub(1),
        (None, None) => Some(0),
    }?;
    // Menus that are not open stand in the page all the time, hidden by its
    // style sheets.
    let mut rest: Box<dyn Iterator<Item = &NodeId>> = match back {
        true => Box::new(order.iter().take(next + 1).rev()),
        false => Box::new(order.iter().skip(next)),
    };
    rest.find(|&&n| is_styled_to_show(vm, n)).copied()
}

/// Which of two nodes comes first, also when one is in a shadow tree that the
/// other is not in. What is in there comes right after its host.
fn order_across(dom: &kobo_dom::Dom, a: NodeId, b: NodeId) -> std::cmp::Ordering {
    let out = |mut n: NodeId| {
        let mut all = vec![(dom.root(n), n)];
        while let Some(s) = all.last().and_then(|x| dom.shadow(x.0)) {
            n = s.host;
            all.push((dom.root(n), n));
        }
        all
    };
    let (up_a, up_b) = (out(a), out(b));
    for (i, x) in up_a.iter().enumerate() {
        if let Some(j) = up_b.iter().position(|y| y.0 == x.0) {
            // Both are in the same one when neither is further in.
            return dom.order(x.1, up_b[j].1).then(i.cmp(&j));
        }
    }
    dom.order(a, b)
}

// ---- What scripts see ----

/// Something that is reached by the keyboard comes into sight.
pub fn come_into_sight(vm: &mut Vm, n: NodeId) {
    // Where the next letter goes in a field may well be the part of it that is
    // out of sight.
    let rest = match crate::ui::takes_text(page(vm), n) {
        true => crate::boxes::scroll::Rest::CenterIfCut,
        false => crate::boxes::scroll::Rest::CenterIfHidden,
    };
    crate::boxes::scroll::into_view(vm, n, [rest; 2], false, crate::boxes::glide::Pace::Auto);
    crate::ui::want_shown(vm, n);
}
/// `focus()`, `blur()` and `tabIndex`, which HTML, SVG and MathML elements
/// share.
pub static ATTRS: &[Attr] = &[rw("tabIndex", tab_index_of, |vm, c| {
    let n = this_element(vm, c)?;
    let v = c.arg(vm, 0);
    let i = vm.to_int32(v)?;
    page(vm)
        .dom
        .set_attr(n, local_name!("tabindex"), i.to_string().into());
    crate::changes::settle(vm)?;
    Ok(Value::UNDEFINED)
})];
pub static METHODS: &[Method] = &[
    op("focus", 0, |vm, c| {
        let mut n = this_element(vm, c)?;
        // A label passes it on to what it is for.
        // One that has the focus itself does not, unless nobody can see it.
        if page(vm).dom.is_html(n, &local_name!("label"))
            && (tab_index(page(vm), n).is_none() || !is_styled_to_show(vm, n))
        {
            n = crate::forms::controlled(&page(vm).dom, n).unwrap_or(n);
        }
        let options = c.arg(vm, 0);
        let still = conv::member_bool(vm, options, "preventScroll", false)?;
        let visible = conv::member(vm, options, "focusVisible")?.map(|v| vm.truthy(v));
        let to = area_of(page(vm), n);
        if to.is_some() && to == now(page(vm)) && visible.is_none() {
            // It has the focus already. Pages say so again after each change,
            // and measuring all of the page each time to find out that it is
            // in sight would be most of their work.
            return Ok(Value::UNDEFINED);
        }
        // Shown when it was shown where the focus comes from, or came from
        // nowhere: then it is likely moved by the keyboard.
        let visible = visible.unwrap_or_else(|| {
            let p = page(vm);
            let to = area_of(p, n).unwrap_or(n);
            p.part_ref::<Focus>()
                .is_none_or(|f| f.from.is_none() || f.visible && !f.pressed)
                || crate::ui::takes_text(p, to)
        });
        if focus(vm, n, visible)? && !still {
            come_into_sight(vm, n);
        }
        Ok(Value::UNDEFINED)
    }),
    op("blur", 0, |vm, c| {
        let n = this_element(vm, c)?;
        let p = page(vm);
        let has = focused(p).is_some_and(|at| {
            // A slotted light-DOM child is visible as itself outside the
            // shadow, so blurring the host must leave that child alone.
            at == n || delegates(p, n).is_some_and(|root| p.dom.holds(root, at))
        });
        if has {
            set(vm, None, false)?;
        }
        Ok(Value::UNDEFINED)
    }),
];
fn tab_index_of(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_element(vm, c)?;
    let p = page(vm);
    if let Some(i) = tab_index(p, n) {
        return Ok(Value::int(i));
    }
    let e = p.dom.element(n).expect("checked");
    let stops = match &*e.name.local {
        "a" => true,
        "area" | "button" | "frame" | "iframe" | "input" | "object" | "select" | "textarea" => {
            e.name.ns == ns!(html)
        }
        "summary" => is_details_summary(p, n),
        _ => false,
    };
    Ok(Value::int(if stops { 0 } else { -1 }))
}

/// `activeElement`, which documents and shadow roots have.
pub const ACTIVE: Attr = ro("activeElement", |vm, c| {
    let root = this_node(vm, c)?;
    let p = page(vm);
    let mut found = active(p, p.realm_of_node(root));
    let dom = &p.dom;
    // From outside a shadow tree, its host seems to have the focus.
    while let Some(n) = found {
        let top = dom.root(n);
        if top == root {
            break;
        }
        found = dom.shadow(top).map(|s| s.host);
    }
    if found.is_none() && dom.document(root).is_some() {
        found = dom.body(root);
    }
    Ok(wrap_or_null(vm, found))
});
