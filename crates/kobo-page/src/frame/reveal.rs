//! `pageswap` and `pagereveal`: what a page hears right before another one
//! takes its place, and right before it is seen for the first time. How the one
//! passes into the other is in [`crate::passing`].

use super::{frame, frames, popup, Origin};
use crate::event::{dispatch, is_heard_at, trusted, Target, QUIET};
use crate::event::{PAGE_REVEAL_EVENT, PAGE_SWAP_EVENT};
use crate::navigation::Kind;
use crate::page::{page, Page, Part};
use crate::passing;
use kobo_dom::NodeId;
use kobo_js::{Obj, RealmId, Res, Value, Vm};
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
/// Whether the page of a window has yet to be seen.
fn waits(p: &Page, r: RealmId) -> bool {
    p.part_ref::<Unseen>().is_some_and(|w| w.0.contains(&r))
}
/// Whether it matters to the page of the running window that it is.
fn is_awaited(vm: &mut Vm) -> bool {
    let window = vm.global;
    let doc = page(vm).document;
    is_heard_at(vm, window, "pagereveal") || doc.is_some_and(|d| passing::expects(page(vm), d))
}
/// The page of the running window has been read. If it waits to hear that it is
/// seen, there has to be a frame for that, whether or not anything else needs
/// one.
pub fn is_read(vm: &mut Vm) {
    let r = vm.realm();
    if waits(page(vm), r) && is_awaited(vm) {
        page(vm).tasks.draw();
    }
}
/// The page of the running window wants to hear of that from now on. One that is
/// still being read gets its frame when that is done.
pub fn heard(vm: &mut Vm) {
    let r = vm.realm();
    if page(vm).content_told && waits(page(vm), r) {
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
            let doc = p.document.filter(|d| p.settled || p.dom.body(*d).is_some());
            let doc = doc.filter(|d| !crate::ui::is_unseen(page(vm), *d));
            let Some(doc) = doc else {
                again(vm);
                return Ok(());
            };
            if crate::held::holds(vm) {
                again(vm);
                // What it waits for may come without any other frame.
                is_read(vm);
                return Ok(());
            }
            let mark = vm.mark();
            let told = reveal(vm, doc);
            vm.release(mark);
            told
        })?;
    }
    Ok(())
}
fn reveal(vm: &mut Vm, doc: NodeId) -> Res<()> {
    let t = passing::reveals(vm, doc);
    let window = vm.global;
    let mut told = Ok(true);
    if is_heard_at(vm, window, "pagereveal") {
        let all = [("viewTransition", or_null(t))];
        let e = trusted(vm, &PAGE_REVEAL_EVENT, "pagereveal", QUIET, &all);
        told = dispatch(vm, Target::Obj(window), e);
    }
    if let Some(t) = t {
        passing::seen(vm, t)?;
    }
    told.map(|_| ())
}
fn or_null(o: Option<Obj>) -> Value {
    o.map_or(Value::NULL, Value::from)
}
/// Tells the page in a frame that another one is about to take its place, which
/// is the one with the document `to`. It learns which one that is only if that
/// is of its own origin, and was all the way there. Then it may also be seen
/// passing into that one.
pub(super) fn leaves(vm: &mut Vm, n: NodeId, origin: &Origin, to: NodeId, url: &str) {
    let p = page(vm);
    let Some(f) = frame(p, n).filter(|f| !popup::is_gone(f)) else {
        return;
    };
    let Some(r) = f.realm else { return };
    let is_known = f.origin == *origin && !f.strayed;
    let kind = crate::location::coming(p, n).unwrap_or(Kind::of(f.replaces));
    let passes = is_known && kind != Kind::Reload && !f.first && !waits(p, r);
    let mark = |vm: &mut Vm, on: bool| {
        if let Some(f) = frames(vm).of.get_mut(&n) {
            f.leaving = on;
        }
    };
    mark(vm, true);
    vm.in_realm(r, |vm| {
        let held = vm.mark();
        let t = match passes {
            true => passing::begins(vm),
            false => None,
        };
        let began = page(vm).time();
        let window = vm.global;
        if is_heard_at(vm, window, "pageswap") {
            let next = is_known.then(|| crate::navigation::next_page(vm, kind, url));
            let next = or_null(next.flatten());
            vm.root(next);
            let all = [("activation", next), ("viewTransition", or_null(t))];
            let e = trusted(vm, &PAGE_SWAP_EVENT, "pageswap", QUIET, &all);
            // The other page comes whatever goes wrong here.
            let _ = dispatch(vm, Target::Obj(window), e);
        }
        if let Some(t) = t {
            let took = page(vm).time() - began;
            passing::keeps(vm, t, to, took);
        }
        vm.release(held);
    });
    mark(vm, false);
}
