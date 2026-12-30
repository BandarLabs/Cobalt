//! Controls to choose by that a page draws itself, and what opens by them.
//!
//! Such a `select` has a small tree of its own that no script gets to see: a
//! place for the button that a page may put first in it, with the words of what
//! is chosen for when there is none, and after that the picker, in which all
//! else stands. The picker is a popover like any other one, so what lies over
//! what, what a press elsewhere closes and where it stands need no rules of
//! their own here. What does is here: how it is opened, and how options in it
//! are gone through and chosen by hand.

use crate::choice;
use crate::css::based::{self, How};
use crate::css::cascade;
use crate::focus::{self, flat_ancestors, is_focusable};
use crate::forms;
use crate::listed;
use crate::page::{page, Page, Part};
use crate::popover;
use crate::typing::Key;
use crate::ui::Ui;
use kobo_dom::{local_name, ns, NodeId, QualName, Shadow, SlotAssignment, Text};
use kobo_js::{Res, Vm};
use std::any::Any;
use std::time::{Duration, Instant};

type At = (f64, f64);
/// A press that began on a control or on what it opened.
struct Held {
    select: NodeId,
    from: At,
    /// It opened the picker. If the finger only leaves again where it was, it
    /// chooses nothing, though an option may have come to lie under it.
    opened: bool,
}
#[derive(Default)]
struct Pickers {
    /// The controls with a tree of this kind.
    all: Vec<NodeId>,
    /// What the page was like when their words were last seen to.
    seen: Option<(u64, u64)>,
    held: Option<Held>,
    /// What was typed in a row, to find an option by, when the last of it was,
    /// and in which control.
    typed: Option<(String, Instant, NodeId)>,
}
impl Part for Pickers {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn freed(&mut self, gone: &dyn Fn(NodeId) -> bool) {
        self.all.retain(|&n| !gone(n));
        if self.held.as_ref().is_some_and(|h| gone(h.select)) {
            self.held = None;
        }
    }
}
/// Letters that follow each other this fast are one word.
const IN_A_ROW: Duration = Duration::from_millis(1000);
/// A finger that moves no further than this has stayed where it was.
const SHAKES: f64 = 5.0;

// ---- The tree ----

/// Gives the controls that need one a tree to be drawn by, and says whether
/// anything came of it. That is known only once their styles are, so whoever
/// lays out does it again then.
pub fn build(vm: &mut Vm) -> bool {
    let mut any = false;
    for select in based::take_wanted(vm) {
        let p = page(vm);
        if p.dom.is_free(select.raw()) || !p.dom.node(select).connected {
            continue;
        }
        let how = based::how(vm, select);
        any |= make(vm, select, how);
    }
    any
}
/// Brings the tree of one control up to how it is drawn.
fn make(vm: &mut Vm, select: NodeId, how: How) -> bool {
    let p = page(vm);
    let had = based::picker_of(&p.dom, select);
    if had.is_none() && how == How::Auto {
        return false;
    }
    if p.dom.element(select).is_none_or(|e| e.shadow.is_some()) && had.is_none() {
        return false;
    }
    let before = p.dom.changes.len();
    let picker = match had {
        Some(n) => n,
        None => new_tree(p, select),
    };
    // A list has all in it where it stands, and nothing opens.
    let style = local_name!("style");
    let is_open_list = p.dom.has_attr(picker, &style);
    if (how == How::List) != is_open_list {
        match is_open_list {
            true => _ = p.dom.remove_attr(picker, &style),
            false => p.dom.set_attr(picker, style, "display:contents".into()),
        }
    }
    write(p, select);
    // Nobody can have asked to hear of any of this.
    p.dom.changes.truncate(before);
    if how != (How::Menu { picker: true }) && popover::is_open(p, picker) {
        popover::shut(vm, picker);
    }
    let p = page(vm);
    if let Some(root) = p.dom.parent(picker) {
        crate::boxes::slotted(p, root);
    }
    crate::layout::changed(p);
    true
}
fn new_tree(p: &mut Page, select: NodeId) -> NodeId {
    let doc = p.dom.node(select).doc;
    let registry = p.dom.registry_at(select);
    let root = p.dom.attach_shadow(Shadow {
        host: select,
        open: false,
        delegates_focus: false,
        slots: SlotAssignment::Picker,
        clonable: false,
        serializable: false,
        declarative: false,
        available_to_internals: false,
        registry,
        keep_no_registry: false,
        reference_target: None,
        sheets: None,
    });
    let mut one = |name| {
        p.dom
            .make_element(doc, QualName::new(None, ns!(html), name))
    };
    let button = one(local_name!("slot"));
    let words = one(local_name!("span"));
    let picker = one(local_name!("div"));
    let rest = one(local_name!("slot"));
    let dom = &mut p.dom;
    // It is there from the beginning, so that only its letters change.
    let text = dom.make_text(doc, Text::new());
    dom.append(text, words);
    dom.set_attr(button, local_name!("name"), "button".into());
    dom.set_attr(picker, local_name!("popover"), "auto".into());
    dom.append(words, button);
    dom.append(rest, picker);
    dom.append(button, root);
    dom.append(picker, root);
    p.part::<Pickers>().all.push(select);
    picker
}
/// Writes the words of what is chosen where no button of the page stands.
fn write(p: &mut Page, select: NodeId) {
    let chosen = choice::chosen(p, select);
    let is_menu = !choice::is_list(&p.dom, select);
    let first = chosen.first().filter(|_| is_menu);
    let now = first.map_or_else(Text::new, |&o| choice::label_of(&p.dom, o));
    let root = p.dom.element(select).and_then(|e| e.shadow);
    let words = root
        .and_then(|r| p.dom.first(r))
        .and_then(|slot| p.dom.first(slot))
        .and_then(|words| p.dom.first(words));
    let Some(words) = words else { return };
    if p.dom.char_data(words) != Some(&now) {
        p.dom.set_data(words, &now);
        crate::boxes::rewritten(p, words);
    }
}
/// Before the page is laid out: what is chosen may be something else than when
/// this was seen to last.
pub fn catch_up(vm: &mut Vm) {
    if !based::is_any() {
        return;
    }
    let p = page(vm);
    let now = (p.dom.version, p.states);
    let s = p.part::<Pickers>();
    if s.all.is_empty() || s.seen == Some(now) {
        return;
    }
    let all = s.all.clone();
    let before = p.dom.changes.len();
    for select in all {
        if p.dom.node(select).connected {
            write(p, select);
        }
    }
    p.dom.changes.truncate(before);
    let now = (p.dom.version, p.states);
    p.part::<Pickers>().seen = Some(now);
}

// ---- Opening and closing ----

/// Whether a control is laid out and painted from its own tree, as opposed to
/// being drawn by the program.
pub fn is_drawn_by_page(p: &Page, select: NodeId) -> bool {
    based::last_how(p, select) != How::Auto && based::picker_of(&p.dom, select).is_some()
}
/// The control that opened its picker by hand, by which that is known to those
/// who close what lies over the page.
pub fn opened_by(p: &Page, n: NodeId) -> Option<NodeId> {
    if !based::is_any() || !choice::is_select(&p.dom, n) {
        return None;
    }
    based::picker_of(&p.dom, n).filter(|&k| popover::is_open(p, k))
}

pub fn is_open(p: &Page, select: NodeId) -> bool {
    opened_by(p, select).is_some()
}
/// The control and the picker that a node is shown in.
fn around(p: &Page, n: NodeId) -> Option<(NodeId, NodeId)> {
    if !based::is_any() {
        return None;
    }
    let mut up = flat_ancestors(p, n);
    up.find_map(|a| based::host_of_picker(&p.dom, a).map(|host| (host, a)))
}
/// Whether an option is one that can be reached now, by a picker that is open.
pub fn is_reached(p: &Page, option: NodeId) -> bool {
    if !based::is_any() || choice::is_disabled(&p.dom, option) {
        return false;
    }
    let select = choice::select_of(&p.dom, option);
    select.is_some_and(|s| match is_page_list(p, s) {
        true => !forms::is_disabled(&p.dom, s),
        false => is_open(p, s),
    })
}
/// Whether the page draws all options of a control where it stands.
pub fn is_page_list(p: &Page, select: NodeId) -> bool {
    based::last_how(p, select) == How::List
}
/// Whether an element holds the options of a list that the page draws. It is
/// made like what opens by a control, but stands open where it is.
pub fn is_spread(p: &Page, n: NodeId) -> bool {
    based::is_any()
        && based::host_of_picker(&p.dom, n).is_some_and(|select| is_page_list(p, select))
}
/// The list that an option is in, if the page draws that.
pub fn list_of(p: &Page, option: NodeId) -> Option<NodeId> {
    if !based::is_any() || !is_option(p, option) {
        return None;
    }
    choice::select_of(&p.dom, option).filter(|&s| is_page_list(p, s))
}
/// The one option of a list that Tab stops at: where the focus is, else the
/// first that is chosen, else the first of all.
pub fn stop_in(p: &mut Page, select: NodeId) -> Option<NodeId> {
    let all = choice::options_of(&p.dom, select);
    if let Some(f) = focus::focused(p).filter(|f| all.contains(f)) {
        return Some(f);
    }
    let mut chosen = choice::chosen(p, select).into_iter();
    let first = chosen.find(|&o| is_focusable(p, o));
    first.or_else(|| all.into_iter().find(|&o| is_focusable(p, o)))
}
/// The same as [`is_own`], as it was when the page was laid out last.
pub fn has_own(p: &Page, select: NodeId) -> bool {
    based::last_how(p, select) == How::Menu { picker: true }
}
/// Whether the page draws what opens by a control, and the program has nothing
/// to show for it.
pub fn is_own(vm: &mut Vm, select: NodeId) -> bool {
    based::how(vm, select) == How::Menu { picker: true }
}
/// Opens the picker of a control. The focus goes to what is chosen, or where
/// there is more in it than options to the first that takes it.
pub fn open(vm: &mut Vm, select: NodeId, by_key: bool) -> Res<bool> {
    if forms::is_disabled(&page(vm).dom, select) || !is_own(vm, select) {
        return Ok(false);
    }
    if based::picker_of(&page(vm).dom, select).is_none() {
        make(vm, select, How::Menu { picker: true });
    }
    let Some(picker) = based::picker_of(&page(vm).dom, select) else {
        return Ok(false);
    };
    popover::show(vm, picker, false, Some(select))?;
    if !popover::is_open(page(vm), picker) {
        return Ok(false);
    }
    if !is_own(vm, select) {
        // Its page wants it otherwise as soon as it is open.
        popover::shut(vm, picker);
        return Ok(false);
    }
    page(vm).part::<Pickers>().typed = None;
    let p = page(vm);
    let has_more = has_more(p, picker);
    let first = match has_more {
        true => None,
        false => choice::chosen(p, select).first().copied(),
    };
    let first = first.filter(|&o| can_take(vm, o));
    let to = match first {
        Some(o) => Some(o),
        None if has_more => first_in(vm, picker),
        None => next(vm, select, None, true),
    };
    if let Some(to) = to {
        focus::focus(vm, to, by_key)?;
        show(vm, to);
    }
    Ok(true)
}
pub fn close(vm: &mut Vm, select: NodeId) -> Res<()> {
    match based::picker_of(&page(vm).dom, select) {
        Some(picker) if popover::is_open(page(vm), picker) => popover::close_quietly(vm, picker),
        _ => Ok(()),
    }
}
/// A popover was closed by hand. If it was a picker with the focus in it, that
/// goes to its control.
pub fn closed(vm: &mut Vm, n: NodeId) -> Res<()> {
    if !based::is_any() {
        return Ok(());
    }
    let p = page(vm);
    let Some(select) = based::host_of_picker(&p.dom, n) else {
        return Ok(());
    };
    let was_in = focus::focused(p).is_some_and(|f| flat_ancestors(p, f).any(|a| a == n));
    if was_in {
        let visible = focus::is_visible(p);
        focus::focus(vm, select, visible)?;
    }
    Ok(())
}
fn can_take(vm: &mut Vm, n: NodeId) -> bool {
    is_focusable(page(vm), n) && focus::is_styled_to_show(vm, n)
}
/// What is in a picker, as it is shown, in order.
fn within(p: &Page, picker: NodeId) -> Vec<NodeId> {
    let mut out = Vec::new();
    let mut work = vec![picker];
    while let Some(n) = work.pop() {
        if n != picker {
            out.push(n);
        }
        let kids = crate::boxes::flat_kids(&p.dom, n);
        work.extend(kids.into_iter().rev().filter(|&k| p.dom.is_element(k)));
    }
    out
}
fn is_option(p: &Page, n: NodeId) -> bool {
    p.dom.is_html(n, &local_name!("option"))
}
/// Whether there is more in a picker that takes the focus than options.
fn has_more(p: &Page, picker: NodeId) -> bool {
    let all = within(p, picker);
    all.into_iter()
        .any(|n| !is_option(p, n) && is_focusable(p, n))
}
fn first_in(vm: &mut Vm, picker: NodeId) -> Option<NodeId> {
    let all = within(page(vm), picker);
    all.into_iter().find(|&n| can_take(vm, n))
}

// ---- By finger or mouse ----

/// The first button went down on `n`, and no listener had anything against it.
/// True when nothing else is to come of that.
pub fn pressed(vm: &mut Vm, n: NodeId, at: At, by_mouse: bool) -> Res<bool> {
    let p = page(vm);
    if !based::is_any() && !listed::is_any(p) {
        return Ok(false);
    }
    p.part::<Pickers>().held = None;
    let up: Vec<NodeId> = flat_ancestors(p, n).collect();
    for (i, &a) in up.iter().enumerate() {
        let p = page(vm);
        if let Some(select) = based::host_of_picker(&p.dom, a) {
            p.part::<Pickers>().held = Some(Held {
                select,
                from: at,
                opened: false,
            });
            let p = page(vm);
            let to = up[..i].iter().copied().find(|&x| is_focusable(p, x));
            return match to {
                Some(o) if is_option(p, o) => {
                    focus::focus(vm, o, false)?;
                    Ok(true)
                }
                // It takes the finger as it would anywhere else.
                Some(_) => Ok(false),
                None => Ok(true),
            };
        }
        if !choice::is_select(&p.dom, a) {
            continue;
        }
        if forms::is_disabled(&p.dom, a) {
            return Ok(false);
        }
        return match based::how(vm, a) {
            How::Menu { picker: true } => {
                if is_open(page(vm), a) {
                    close(vm, a)?;
                    return Ok(true);
                }
                let opened = open(vm, a, false)?;
                page(vm).part::<Pickers>().held = opened.then_some(Held {
                    select: a,
                    from: at,
                    opened,
                });
                Ok(opened)
            }
            // It was beside all options.
            How::List => Ok(true),
            How::Auto if listed::is_list(page(vm), a) => {
                choose_row(vm, a, at, by_mouse)?;
                // The control gets the focus as any other one does.
                Ok(false)
            }
            _ => Ok(false),
        };
    }
    Ok(false)
}
/// Chooses what is under a mouse or a finger in a list that the program draws.
/// A finger has no key to hold for choosing several, so there each press
/// switches one of them.
fn choose_row(vm: &mut Vm, select: NodeId, at: At, by_mouse: bool) -> Res<()> {
    let row = crate::geometry::ask(vm, |b, p| {
        let (x, y) = b.event_offset(p, select, at)?;
        let [_, _, w, h] = b.client(p, select);
        if !(0.0..w).contains(&x) || !(0.0..h).contains(&y) {
            return None;
        }
        listed::option_at(p, select, y as f32 + b.scrolled_by(select)[1])
    });
    let Some(option) = row.flatten() else {
        return Ok(());
    };
    let p = page(vm);
    let several = p.dom.has_attr(select, &local_name!("multiple"));
    let m = p.part::<Ui>().mods;
    match several && (!by_mouse || m.ctrl || m.meta) {
        true => forms::choose_by_user(vm, option),
        false => forms::choose_alone_by_user(vm, option),
    }
}
/// The button came up over `n`. An option there is chosen, also when the press
/// began on the control and the mouse went on to the option.
pub fn released(vm: &mut Vm, n: NodeId, at: At) -> Res<()> {
    if !based::is_any() {
        return Ok(());
    }
    let p = page(vm);
    let Some(held) = p.part::<Pickers>().held.take() else {
        return Ok(());
    };
    let stayed = (at.0 - held.from.0).hypot(at.1 - held.from.1) <= SHAKES;
    if held.opened && stayed {
        return Ok(());
    }
    let Some((select, picker)) = around(p, n).filter(|a| a.0 == held.select) else {
        return Ok(());
    };
    let up: Vec<NodeId> = flat_ancestors(p, n).take_while(|&a| a != picker).collect();
    for a in up {
        let p = page(vm);
        if is_option(p, a) {
            return pick(vm, select, a);
        }
        if is_focusable(p, a) {
            // A button in an option is there for something else.
            return Ok(());
        }
    }
    Ok(())
}
fn pick(vm: &mut Vm, select: NodeId, option: NodeId) -> Res<()> {
    let dom = &page(vm).dom;
    if choice::select_of(dom, option) != Some(select) || choice::is_disabled(dom, option) {
        return Ok(());
    }
    forms::choose_by_user(vm, option)?;
    close(vm, select)
}

// ---- By key ----

/// A key went down, and no listener had anything against it. True when that is
/// all that comes of it.
pub fn key(vm: &mut Vm, key: &Key) -> Res<bool> {
    let p = page(vm);
    let n = crate::typing::listener(p);
    let m = p.part::<Ui>().mods;
    if m.ctrl || m.meta {
        return Ok(false);
    }
    if let Some((select, picker)) = around(p, n) {
        return inside(vm, (select, picker), n, key);
    }
    if !choice::is_select(&p.dom, n) || forms::is_disabled(&p.dom, n) {
        return Ok(false);
    }
    let several = p.dom.has_attr(n, &local_name!("multiple"));
    if !is_own(vm, n) {
        // What the program draws is still chosen from by letters.
        let is_letter = key.text().is_some_and(|t| t != " ") && !m.alt && !several;
        return if is_letter {
            type_on(vm, n, key, false)
        } else {
            Ok(false)
        };
    }
    let p = page(vm);
    if let Some(picker) = based::picker_of(&p.dom, n).filter(|&k| popover::is_open(p, k)) {
        return inside(vm, (n, picker), n, key);
    }
    match &*key.key {
        " " if is_typing(vm, n) => type_on(vm, n, key, false),
        " " | "ArrowUp" | "ArrowDown" | "ArrowLeft" | "ArrowRight" => open(vm, n, true),
        // Where controls of this kind open by it, that is what is expected.
        "Enter" if !page(vm).options.platform.starts_with("Mac") => open(vm, n, true),
        _ if key.text().is_some() && !m.alt => type_on(vm, n, key, false),
        _ => Ok(false),
    }
}
/// The same with the focus in a picker that is open, or on its control.
fn inside(vm: &mut Vm, (select, picker): (NodeId, NodeId), n: NodeId, key: &Key) -> Res<bool> {
    let p = page(vm);
    let is_list = is_page_list(p, select);
    if key.key == "Tab" {
        if is_list || has_more(p, picker) {
            return Ok(false);
        }
        close(vm, select)?;
        return Ok(true);
    }
    if n != select && crate::ui::takes_text(p, n) {
        return Ok(false);
    }
    let alt = p.part::<Ui>().mods.alt;
    let to = match &*key.key {
        "ArrowUp" | "ArrowDown" if alt && !is_list => {
            close(vm, select)?;
            return Ok(true);
        }
        " " if is_typing(vm, select) => return type_on(vm, select, key, true),
        "Enter" | " " => {
            if is_option(page(vm), n) {
                match is_list {
                    true => forms::turn_by_user(vm, n)?,
                    false => pick(vm, select, n)?,
                }
                return Ok(true);
            }
            return Ok(n == select);
        }
        "Home" => next(vm, select, None, true),
        "End" => next(vm, select, None, false),
        "PageDown" => by_page(vm, (select, picker), n, true),
        "PageUp" => by_page(vm, (select, picker), n, false),
        name if name.starts_with("Arrow") => match direction(vm, picker, name) {
            Some(on) => next(vm, select, Some(n), on),
            None => None,
        },
        _ if key.text().is_some() && !alt => return type_on(vm, select, key, true),
        _ => return Ok(false),
    };
    if let Some(to) = to {
        go(vm, to)?;
    }
    Ok(true)
}
fn go(vm: &mut Vm, to: NodeId) -> Res<()> {
    focus::focus(vm, to, true)?;
    show(vm, to);
    Ok(())
}
/// Options come into sight by no more than they have to, so that somebody who
/// goes through them sees where the others went.
fn show(vm: &mut Vm, n: NodeId) {
    use crate::boxes::{glide::Pace, scroll};
    scroll::into_view(vm, n, [scroll::Rest::Nearest; 2], false, Pace::Auto);
    crate::ui::want_shown(vm, n);
}
/// Whether an arrow goes on to what comes next or back, if it goes anywhere.
/// Where lines stand upright the options are beside each other.
fn direction(vm: &mut Vm, picker: NodeId, name: &str) -> Option<bool> {
    let mode = cascade::named(vm, (picker, 0), "writing-mode");
    match name {
        "ArrowDown" => Some(true),
        "ArrowUp" => Some(false),
        "ArrowRight" | "ArrowLeft" => {
            let right = name == "ArrowRight";
            match &*mode {
                "vertical-lr" | "sideways-lr" => Some(right),
                "vertical-rl" | "sideways-rl" => Some(!right),
                _ => None,
            }
        }
        _ => None,
    }
}
/// The option after the one that `from` is or is in, or the one before it.
/// Without `from` it is the first one, or the last. Those that nobody can
/// choose are gone past.
fn next(vm: &mut Vm, select: NodeId, from: Option<NodeId>, on: bool) -> Option<NodeId> {
    let p = page(vm);
    let all = choice::options_of(&p.dom, select);
    let from = from.filter(|&n| n != select);
    let own = from.and_then(|n| flat_ancestors(p, n).find(|a| all.contains(a)));
    let left: Vec<NodeId> = match (from, own) {
        (_, Some(o)) => {
            let at = all.iter().position(|&x| x == o).unwrap_or(0);
            match on {
                true => all[at + 1..].to_vec(),
                false => all[..at].iter().rev().copied().collect(),
            }
        }
        (Some(n), None) => {
            // It is something else that stands between them.
            let after = |o: NodeId| p.dom.order(n, o).is_lt();
            match on {
                true => all.iter().copied().filter(|&o| after(o)).collect(),
                false => all.iter().rev().copied().filter(|&o| !after(o)).collect(),
            }
        }
        (None, None) => match on {
            true => all,
            false => all.into_iter().rev().collect(),
        },
    };
    left.into_iter().find(|&o| can_take(vm, o))
}
/// The last option that is in sight, or the first. If it has the focus
/// already, the one that is as far from it as the picker is high.
fn by_page(vm: &mut Vm, (select, picker): (NodeId, NodeId), n: NodeId, on: bool) -> Option<NodeId> {
    let own = {
        let p = page(vm);
        flat_ancestors(p, n).find(|&a| is_option(p, a))
    };
    let Some(own) = own else {
        return next(vm, select, Some(n), on);
    };
    // Which way they go hangs on how lines are written.
    let mode = cascade::named(vm, (picker, 0), "writing-mode");
    let upright = &*mode != "horizontal-tb";
    let turned = mode.ends_with("-rl");
    let place = |vm: &mut Vm, n: NodeId| {
        let r = crate::geometry::ask(vm, |b, p| b.border(p, n)).flatten()?;
        Some(match (upright, turned) {
            (false, _) => (r.y, r.y + r.height),
            (true, false) => (r.x, r.x + r.width),
            (true, true) => (-r.x - r.width, -r.x),
        })
    };
    // In a list this has no box of its own.
    let view = place(vm, picker).or_else(|| place(vm, select))?;
    let here = place(vm, own)?;
    let size = view.1 - view.0;
    let mut best = None;
    let mut far = None;
    let mut at = own;
    while let Some(o) = next(vm, select, Some(at), on) {
        at = o;
        let Some(r) = place(vm, o) else { continue };
        let (is_in, is_near) = match on {
            true => (r.1 <= view.1 + 1.0, r.1 <= here.0 + size + 1.0),
            false => (r.0 >= view.0 - 1.0, r.0 >= here.1 - size - 1.0),
        };
        if is_in {
            best = Some(o);
        } else if is_near || far.is_none() {
            far = Some(o);
        }
        if !is_in && !is_near {
            break;
        }
    }
    best.or(far)
}
fn is_typing(vm: &mut Vm, select: NodeId) -> bool {
    let p = page(vm);
    let now = p.tasks.now();
    let last = p.part::<Pickers>().typed.as_ref();
    let last = last.filter(|t| t.2 == select).map(|t| t.1);
    last.is_some_and(|t| now.saturating_duration_since(t) < IN_A_ROW)
}
/// Goes to the next option that begins with what was typed. The same letter
/// again and again goes through all that begin with it. With the picker closed
/// the option is chosen right away.
fn type_on(vm: &mut Vm, select: NodeId, key: &Key, is_open: bool) -> Res<bool> {
    let Some(t) = key.text() else {
        return Ok(false);
    };
    let goes_on = is_typing(vm, select);
    let p = page(vm);
    let now = p.tasks.now();
    let s = p.part::<Pickers>();
    let mut word = s
        .typed
        .take()
        .filter(|_| goes_on)
        .map_or_else(String::new, |t| t.0);
    if word.len() < 200 {
        word.push_str(&t.to_lowercase());
    }
    s.typed = Some((word.clone(), now, select));
    let mut letters = word.chars();
    let first = letters.next();
    let same = letters.all(|c| Some(c) == first);
    let word = match first {
        Some(c) if same => c.to_string(),
        _ => word,
    };
    let p = page(vm);
    let all = choice::options_of(&p.dom, select);
    let at = match is_open {
        true => focus::focused(p).and_then(|f| flat_ancestors(p, f).find(|&a| is_option(p, a))),
        false => choice::chosen(p, select).first().copied(),
    };
    let at = at.and_then(|o| all.iter().position(|&x| x == o));
    // A word that is still being typed may stay with the option it found.
    let start = at.map_or(0, |i| if same { i + 1 } else { i });
    for i in 0..all.len() {
        let o = all[(start + i) % all.len()];
        let dom = &page(vm).dom;
        let label = choice::label_of(dom, o)
            .to_str()
            .trim_start()
            .to_lowercase();
        if !label.starts_with(&*word) || choice::is_disabled(dom, o) {
            continue;
        }
        if !is_open {
            forms::choose_by_user(vm, o)?;
            break;
        }
        if can_take(vm, o) {
            go(vm, o)?;
            break;
        }
    }
    Ok(true)
}
