//! One page passing into the next one in the same window: what is kept of the
//! page that is left, and what the new page has of that when it is drawn for
//! the first time. Who is told of it and when is in [`crate::frame::reveal`].
//!
//! Both pages have to ask for it, by `@view-transition { navigation: auto }`,
//! and both have to be of the same origin. Only windows within a page go that
//! way. The page in front has an engine of its own, and what comes after it
//! hears of itself alone.

use super::{going, leave_out, make, page, passing, phase, types, All, Going, Phase, LONGEST};
use crate::css::{cascade, views};
use crate::page::Page;
use kobo_dom::NodeId;
use kobo_js::{Obj, Res, Value, Vm};

/// What was seen of a page that has been left, for the one in its place.
pub(super) struct Left {
    /// The page that comes.
    pub(super) to: NodeId,
    old: Vec<views::Found>,
    size: [f64; 2],
}

// ---- The page that is left ----

/// The passing of the page of the running window into one of the same origin
/// that is about to take its place, if it asks for that.
pub fn begins(vm: &mut Vm) -> Option<Obj> {
    let doc = page(vm).doc();
    if crate::ui::is_unseen(page(vm), doc) {
        return None;
    }
    let words = cascade::passes(vm, doc)?;
    skip_own(vm, doc);
    begin(vm, doc, &words)
}
/// The page has had its say about that, which took it so many milliseconds.
/// Keeps what is seen of it for the document that comes.
pub fn keeps(vm: &mut Vm, t: Obj, to: NodeId, took: f64) {
    if took > LONGEST {
        leave_out(vm, t, "TimeoutError", "The page took too long to leave.");
    }
    if phase(vm, t) != Phase::Waits {
        return;
    }
    let doc = page(vm).doc();
    if crate::ui::is_unseen(page(vm), doc) {
        let why = "The document is hidden.";
        return leave_out(vm, t, "InvalidStateError", why);
    }
    let Some(old) = views::look(vm, doc) else {
        return leave_out(vm, t, "InvalidStateError", super::TWICE);
    };
    let size = views::view_size(page(vm), doc);
    let left = &mut page(vm).part::<All>().left;
    left.push(Left { to, old, size });
    // The change is that the other page comes, and nothing is left to be done
    // here.
    if let Some(p) = passing(vm, t) {
        (p.phase, p.is_called) = (Phase::Changes, true);
        let change = p.promises[0];
        vm.resolve_promise(change, Value::UNDEFINED);
    }
}
/// Nobody sees the page of the running window any more, whether it is over or
/// only put aside.
pub fn page_left(vm: &mut Vm) {
    let doc = page(vm).doc();
    if page(vm).part_ref::<All>().is_none() {
        return;
    }
    skip_own(vm, doc);
    page(vm).part::<All>().left.retain(|l| l.to != doc);
}
fn skip_own(vm: &mut Vm, doc: NodeId) {
    let own = going(page(vm)).iter().find(|g| g.doc == doc).map(|g| g.of);
    if let Some(own) = own {
        let mark = vm.mark();
        vm.root(own.into());
        leave_out(vm, own, "AbortError", "The page is being left.");
        vm.release(mark);
    }
}
fn begin(vm: &mut Vm, doc: NodeId, words: &[String]) -> Option<Obj> {
    let words: Vec<Value> = words
        .iter()
        .map(|w| {
            let w = vm.new_str(w);
            vm.root(w)
        })
        .collect();
    let types = types::make(vm, &words).ok()?;
    let t = make(vm, doc, types, Value::UNDEFINED);
    let p = page(vm);
    let own = Going {
        realm: p.realm,
        doc,
        root: p.dom.document_element(doc),
        of: t,
    };
    p.part::<All>().going.push(own);
    Some(t)
}

// ---- The page that comes ----

/// Whether something was kept of the page before this one.
pub fn expects(p: &Page, doc: NodeId) -> bool {
    let all = p.part_ref::<All>();
    all.is_some_and(|a| a.left.iter().any(|l| l.to == doc))
}
/// The passing into the page of the running window, which is about to be drawn
/// for the first time. Its change has been made by its coming.
pub fn reveals(vm: &mut Vm, doc: NodeId) -> Option<Obj> {
    if !expects(page(vm), doc) {
        return None;
    }
    let all = &mut page(vm).part::<All>().left;
    let at = all.iter().position(|l| l.to == doc)?;
    let left = all.swap_remove(at);
    let words = cascade::passes(vm, doc)?;
    let root = page(vm).dom.document_element(doc)?;
    let t = begin(vm, doc, &words)?;
    let p = passing(vm, t)?;
    (p.phase, p.is_called, p.size) = (Phase::Changes, true, left.size);
    let change = p.promises[0];
    vm.resolve_promise(change, Value::UNDEFINED);
    views::leave(vm, root, left.old);
    Some(t)
}
/// The page has heard of that, and is seen now.
pub fn seen(vm: &mut Vm, t: Obj) -> Res<()> {
    if phase(vm, t) == Phase::Changes {
        super::arrive(vm, t);
    }
    // The page hears of it before its functions for this frame are called.
    crate::script::checkpoint(vm)
}
