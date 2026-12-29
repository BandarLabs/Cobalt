//! One page passing into the next one in the same window: what the old page is
//! told when it is left, what is kept of it, and what the new page is told
//! before it is drawn for the first time.
//!
//! Both pages have to ask for it, by `@view-transition { navigation: auto }`,
//! and both have to be of the same origin. Only windows within a page go that
//! way. The page in front has an engine of its own, and what comes after it
//! hears of itself alone.

use super::{going, leave_out, make, page, passing, phase, types, All, Going, Phase, LONGEST};
use crate::css::{cascade, views};
use crate::event::{self, Target, QUIET};
use crate::navigation::{self, Kind};
use kobo_dom::NodeId;
use kobo_js::{Obj, Res, Value, Vm};

/// What was seen of a page that has been left, for the one in its place.
pub(super) struct Left {
    /// The page that comes.
    pub(super) to: NodeId,
    old: Vec<views::Found>,
    size: [f64; 2],
}

/// The running window is about to show another document. Its page hears of
/// that, and what is seen of it is kept if it is to pass into the next.
pub fn swap(vm: &mut Vm, to: NodeId, is_ours: bool, kind: Kind, place: navigation::Place) {
    let mark = vm.mark();
    let kept = tell_left(vm, to, is_ours, kind, place);
    vm.release(mark);
    page(vm).part::<All>().left.extend(kept);
}
fn tell_left(
    vm: &mut Vm,
    to: NodeId,
    is_ours: bool,
    kind: Kind,
    place: navigation::Place,
) -> Option<Left> {
    let doc = page(vm).doc();
    let t = match is_ours && kind != Kind::Reload {
        true => outbound(vm, doc),
        false => None,
    };
    let window = vm.global;
    if event::is_heard_at(vm, window, "pageswap") {
        // Where it leads is not for a page of somebody else.
        let activation = match is_ours {
            true => navigation::leads_to(vm, to, kind, place),
            false => None,
        };
        let or_null = |o: Option<Obj>| o.map_or(Value::NULL, Value::from);
        let fields = [
            ("viewTransition", or_null(t)),
            ("activation", or_null(activation)),
        ];
        fields.iter().for_each(|f| _ = vm.root(f.1));
        let e = event::trusted(vm, &event::PAGE_SWAP_EVENT, "pageswap", QUIET, &fields);
        let began = page(vm).time();
        // The next page comes whatever goes wrong here.
        let _ = event::dispatch(vm, Target::Obj(window), e);
        if page(vm).time() - began > LONGEST {
            if let Some(t) = t {
                leave_out(vm, t, "TimeoutError", "The page took too long to leave.");
            }
        }
    }
    let t = t.filter(|t| phase(vm, *t) == Phase::Waits)?;
    let kept = match crate::ui::is_unseen(page(vm), doc) {
        true => None,
        false => views::look(vm, doc).map(|old| Left {
            to,
            old,
            size: views::view_size(page(vm), doc),
        }),
    };
    // Its part is done. Its promises stay as they are until the page is gone.
    if let Some(p) = passing(vm, t) {
        p.phase = Phase::Done;
    }
    page(vm).part::<All>().going.retain(|g| g.of != t);
    kept
}
/// The passing of a page that is left, if it asks for one and has been seen.
fn outbound(vm: &mut Vm, doc: NodeId) -> Option<Obj> {
    let was_drawn = page(vm).part_ref::<All>()?.drawn.contains(&doc);
    if !was_drawn || crate::ui::is_unseen(page(vm), doc) {
        return None;
    }
    let words = cascade::passes(vm, doc)?;
    let own = going(page(vm)).iter().find(|g| g.doc == doc).map(|g| g.of);
    if let Some(own) = own {
        leave_out(vm, own, "AbortError", "The page is being left.");
    }
    begin(vm, doc, &words)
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

/// Tells every page that is about to be drawn for the first time.
pub fn reveal(vm: &mut Vm) -> Res<()> {
    for r in crate::frame::windows(page(vm)) {
        if crate::frame::is_live(page(vm), r) {
            vm.in_realm(r, |vm| {
                let mark = vm.mark();
                let done = reveal_own(vm);
                vm.release(mark);
                done
            })?;
        }
    }
    Ok(())
}
fn reveal_own(vm: &mut Vm) -> Res<()> {
    let p = page(vm);
    let Some(doc) = p.document else { return Ok(()) };
    let all = p.part_ref::<All>();
    if all.is_some_and(|a| a.drawn.contains(&doc)) {
        return Ok(());
    }
    let own = crate::frame::frame_at(p, p.realm);
    if own.is_some_and(|n| crate::frame::is_first(p, n)) || crate::ui::is_unseen(p, doc) {
        return Ok(());
    }
    let window = vm.global;
    let is_heard = event::is_heard_at(vm, window, "pagereveal");
    let left = &page(vm).part::<All>().left;
    let is_wanted = is_heard || left.iter().any(|l| l.to == doc);
    if crate::held::holds(vm) {
        if is_wanted {
            page(vm).tasks.draw();
        }
        return Ok(());
    }
    let all = page(vm).part::<All>();
    all.drawn.push(doc);
    if !is_wanted {
        return Ok(());
    }
    let left = all.left.iter().position(|l| l.to == doc);
    let left = left.map(|i| all.left.swap_remove(i));
    let t = left.and_then(|left| inbound(vm, doc, left));
    let view = t.map_or(Value::NULL, Value::from);
    let fields = [("viewTransition", view)];
    let e = event::trusted(vm, &event::PAGE_REVEAL_EVENT, "pagereveal", QUIET, &fields);
    let told = event::dispatch(vm, Target::Obj(window), e);
    if let Some(t) = t.filter(|t| phase(vm, *t) == Phase::Changes) {
        super::arrive(vm, t);
        // The page hears of it before its functions for this frame are called.
        crate::script::checkpoint(vm)?;
    }
    told.map(|_| ())
}
/// The passing into a new page, whose change has been made by its coming.
fn inbound(vm: &mut Vm, doc: NodeId, left: Left) -> Option<Obj> {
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
