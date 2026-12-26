//! Which window the keyboard talks to: the page, a frame somewhere in it, or
//! a window of its own that was opened over it.

use super::{is_frame, Focus};
use crate::event::Target;
use crate::frame::popup::{self, top_of};
use crate::frame::{ensure, frame_at, frame_of};
use crate::page::{page, Page, Part};
use crate::windows::MAIN;
use kobo_dom::NodeId;
use kobo_js::{Call, Res, Value, Vm};
use std::any::Any;
use std::collections::HashMap;

/// A window: that of the page itself, or of this frame.
pub type Who = Option<NodeId>;

#[derive(Default)]
struct Where {
    /// The frame with the focus in the page and in each window of its own,
    /// where that is not the window itself.
    inside: HashMap<Who, Who>,
    /// The windows that lie over the page, the one in front last.
    over: Vec<NodeId>,
}
impl Part for Where {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

/// The window that a frame is in; none for one that is in no other.
fn parent(p: &Page, who: Who) -> Option<Who> {
    let n = who.filter(|&n| popup::of(p, n).is_none())?;
    Some(frame_of(p, p.dom.node(n).doc))
}
/// A window with all those it is in.
pub(super) fn way_up(p: &Page, who: Who) -> impl Iterator<Item = Who> + '_ {
    std::iter::successors(Some(who), move |&w| parent(p, w))
}
/// Whether the running window may look into another.
pub(super) fn may_look(p: &Page, who: Who) -> bool {
    let to = match who {
        None => p.origin_of(MAIN),
        Some(n) => crate::frame::origin_of_frame(p, n),
    };
    let own = p.origin_of(p.realm);
    own.zip(to).is_some_and(|(a, b)| a.may_look(b))
}
fn front(p: &Page) -> Who {
    p.part_ref::<Where>()?.over.last().copied()
}
/// The window with the focus among those in `top`, whether or not that is the
/// one in front.
fn focused_in(p: &Page, top: Who) -> Who {
    let w = p.part_ref::<Where>();
    w.and_then(|w| w.inside.get(&top).copied()).unwrap_or(top)
}
/// The window that keys go to.
pub fn current(p: &Page) -> Who {
    focused_in(p, front(p))
}
/// Whether the focus is in a window or in a frame inside it.
pub fn is_on(p: &Page, who: Who) -> bool {
    way_up(p, current(p)).any(|w| w == who)
}
/// Whether what gets the focus in a window hears of it, which it does not
/// while another window is in front.
pub(super) fn is_in_front(p: &Page, who: Who) -> bool {
    top_of(p, who) == front(p)
}
/// The frame in a window that the focus is in, or in something further down.
pub fn toward(p: &Page, who: Who) -> Option<NodeId> {
    let at = focused_in(p, top_of(p, who));
    way_up(p, at).find_map(|w| w.filter(|_| parent(p, w) == Some(who)))
}
pub(super) fn in_window<T>(vm: &mut Vm, who: Who, run: impl FnOnce(&mut Vm) -> T) -> Option<T> {
    let r = match who {
        None => MAIN,
        Some(n) => ensure(vm, n)?,
    };
    Some(vm.in_realm(r, run))
}
/// Does something as the window that has the focus.
pub fn in_focus(vm: &mut Vm, run: impl FnOnce(&mut Vm) -> Res<()>) -> Res<()> {
    let who = current(page(vm));
    in_window(vm, who, run).unwrap_or(Ok(()))
}

/// The focus goes to a window, whatever has it in there.
pub(super) fn move_to(vm: &mut Vm, to: Who) -> Res<()> {
    let p = page(vm);
    let top = top_of(p, to);
    let old = focused_in(p, top);
    // A frame that it is no longer in does not have it either.
    let new: Vec<Who> = way_up(p, to).collect();
    let mut left: Vec<Who> = way_up(p, old).filter(|w| !new.contains(w)).collect();
    left.push(to);
    left.extend(way_up(p, old).filter(|w| new.contains(w) && *w != to));
    p.part::<Where>().inside.insert(top, to);
    p.states += 1;
    for w in left {
        in_window(vm, w, |vm| {
            let p = page(vm);
            let at = p.part::<Focus>().at.filter(|&n| is_frame(p, n));
            match at {
                Some(n) if !new.contains(&Some(n)) => super::clear(vm),
                _ => Ok(()),
            }
        })
        .unwrap_or(Ok(()))?;
    }
    if old == to || !is_in_front(page(vm), to) {
        return Ok(());
    }
    tell(vm, old, "blur")?;
    if focused_in(page(vm), top) == to {
        tell(vm, to, "focus")?;
    }
    Ok(())
}
fn tell(vm: &mut Vm, who: Who, kind: &str) -> Res<()> {
    let say = |vm: &mut Vm| super::tell_target(vm, Target::Obj(vm.global), kind, None);
    in_window(vm, who, say).unwrap_or(Ok(()))
}
/// An element of the running window is about to get the focus, which comes from
/// wherever it is in the windows around.
pub(super) fn come(vm: &mut Vm, to: NodeId) -> Res<()> {
    let p = page(vm);
    let own = frame_at(p, p.realm);
    let old = focused_in(p, top_of(p, own));
    if old == own || way_up(p, old).any(|w| w == Some(to)) {
        return Ok(());
    }
    leave_for(vm, own)
}
/// The focus goes to a window, and is taken from whatever had it in the last.
pub(super) fn leave_for(vm: &mut Vm, to: Who) -> Res<()> {
    let p = page(vm);
    let old = focused_in(p, top_of(p, to));
    if old != to {
        in_window(vm, old, super::clear).unwrap_or(Ok(()))?;
    }
    move_to(vm, to)
}
/// An element of the running window has the focus: a frame hands it on.
pub(super) fn arrived(vm: &mut Vm, at: NodeId) -> Res<()> {
    let p = page(vm);
    let own = frame_at(p, p.realm);
    let old = focused_in(p, top_of(p, own));
    if !is_frame(p, at) || way_up(p, old).any(|w| w == Some(at)) {
        return Ok(());
    }
    move_to(vm, Some(at))
}

/// A frame and those inside it go, perhaps with the focus. Nobody is told.
pub fn removed(vm: &mut Vm, n: NodeId) {
    let p = page(vm);
    let Some(w) = p.part_ref::<Where>() else {
        return;
    };
    let lost = w
        .inside
        .iter()
        .filter(|x| way_up(p, *x.1).any(|w| w == Some(n)));
    let lost: Vec<Who> = lost.map(|x| *x.0).collect();
    let to = parent(p, Some(n));
    for top in lost {
        let inside = &mut page(vm).part::<Where>().inside;
        match to {
            Some(to) => inside.insert(top, to),
            None => inside.remove(&top),
        };
        page(vm).states += 1;
    }
}
/// A window has opened over the others.
pub fn opened(vm: &mut Vm, n: NodeId) {
    let old = current(page(vm));
    page(vm).part::<Where>().over.push(n);
    page(vm).states += 1;
    hears_later(vm, old, false);
}
/// A window that lay over others is no longer there.
pub fn closed(vm: &mut Vm, n: NodeId) {
    let was = front(page(vm));
    page(vm).part::<Where>().over.retain(|&w| w != n);
    page(vm).states += 1;
    if was == Some(n) {
        let new = current(page(vm));
        hears_later(vm, new, true);
    }
}
/// A window, and what has the focus in it, are told that they come to the
/// front or no longer are there.
fn hears_later(vm: &mut Vm, who: Who, comes: bool) {
    let told = |vm: &mut Vm, comes: Value| {
        let comes = comes == Value::TRUE;
        let window = Target::Obj(vm.global);
        let at = page(vm).part::<Focus>().at;
        if comes {
            super::tell_target(vm, window, "focus", None)?;
        }
        if let Some(n) = at {
            let kinds = if comes {
                ["focus", "focusin"]
            } else {
                ["blur", "focusout"]
            };
            for kind in kinds {
                super::tell_anyway(vm, n, kind, None)?;
            }
        }
        if !comes {
            super::tell_target(vm, window, "blur", None)?;
        }
        Ok(())
    };
    in_window(vm, who, |vm| {
        crate::task::queue(vm, told, Value::bool(comes));
    });
}

/// `window.focus()`. A window behind another stays there.
pub fn focus_window(vm: &mut Vm, _: &Call) -> Res<Value> {
    let p = page(vm);
    if crate::frame::is_live(p, p.realm) {
        let own = frame_at(p, p.realm);
        move_to(vm, own)?;
    }
    Ok(Value::UNDEFINED)
}
