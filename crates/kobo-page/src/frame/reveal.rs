//! `pageswap` and `pagereveal`: what a page hears right before another one
//! takes its place, and right before it is seen for the first time.

use super::{frame, frames, popup, Origin};
use crate::event::{dispatch_shown, is_heard_at, trusted, Target, QUIET};
use crate::event::{PAGE_REVEAL_EVENT, PAGE_SWAP_EVENT};
use crate::navigation::Kind;
use crate::page::{page, Part};
use kobo_dom::NodeId;
use kobo_js::{RealmId, Res, Value, Vm};
use std::any::Any;

/// The windows whose page has not been seen yet.
#[derive(Default)]
struct Unseen(Vec<RealmId>);
impl Part for Unseen {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

/// The page of the running window is one that is yet to be seen, for the first
/// time or once more.
pub fn again(vm: &mut Vm) {
    let r = vm.realm();
    let all = &mut page(vm).part::<Unseen>().0;
    if !all.contains(&r) {
        all.push(r);
    }
}
/// The page of the running window has been read. If it waits to hear that it is
/// seen, there has to be a frame for that, whether or not anything else needs
/// one.
pub fn is_read(vm: &mut Vm) {
    let r = vm.realm();
    let waits = page(vm).part_ref::<Unseen>();
    if !waits.is_some_and(|w| w.0.contains(&r)) {
        return;
    }
    let window = vm.global;
    if is_heard_at(vm, window, "pagereveal") {
        page(vm).tasks.draw();
    }
}
/// Tells the pages that are about to be seen. A page has to have something to
/// show, and nothing that it wants to wait for.
pub fn before_frame(vm: &mut Vm) -> Res<()> {
    if page(vm).part_ref::<Unseen>().is_none_or(|w| w.0.is_empty()) {
        return Ok(());
    }
    for r in std::mem::take(&mut page(vm).part::<Unseen>().0) {
        if !vm.has_realm(r) || !super::is_live(page(vm), r) {
            continue;
        }
        vm.in_realm(r, |vm| {
            let p = page(vm);
            let has_body = p.document.is_some_and(|d| p.dom.body(d).is_some());
            if !has_body || crate::held::holds(vm) {
                again(vm);
                return Ok(());
            }
            reveal(vm)
        })?;
    }
    Ok(())
}
fn reveal(vm: &mut Vm) -> Res<()> {
    let window = vm.global;
    if !is_heard_at(vm, window, "pagereveal") {
        return Ok(());
    }
    let none = [("viewTransition", Value::NULL)];
    let e = trusted(vm, &PAGE_REVEAL_EVENT, "pagereveal", QUIET, &none);
    let doc = Target::Node(page(vm).doc());
    dispatch_shown(vm, Target::Obj(window), doc, e).map(|_| ())
}
/// Tells the page in a frame that another one is about to take its place. It
/// learns which one that is only if that is of its own origin, and was all the
/// way there.
pub(super) fn leaves(vm: &mut Vm, n: NodeId, origin: &Origin, url: &str) {
    let p = page(vm);
    let Some(f) = frame(p, n).filter(|f| !popup::is_gone(f)) else {
        return;
    };
    let Some(r) = f.realm else { return };
    let is_known = f.origin == *origin && !f.strayed;
    let kind = crate::location::coming(p, n).unwrap_or(Kind::of(f.replaces));
    let window = vm.global_of(r);
    if !is_heard_at(vm, window, "pageswap") {
        return;
    }
    let mark = |vm: &mut Vm, on: bool| {
        if let Some(f) = frames(vm).of.get_mut(&n) {
            f.leaving = on;
        }
    };
    mark(vm, true);
    vm.in_realm(r, |vm| {
        let next = is_known.then(|| crate::navigation::next_page(vm, kind, url));
        let next = next.flatten().map_or(Value::NULL, Value::from);
        vm.root(next);
        let all = [("activation", next), ("viewTransition", Value::NULL)];
        let e = trusted(vm, &PAGE_SWAP_EVENT, "pageswap", QUIET, &all);
        let doc = Target::Node(page(vm).doc());
        let _ = dispatch_shown(vm, Target::Obj(window), doc, e);
    });
    mark(vm, false);
}
