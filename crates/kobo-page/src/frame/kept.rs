//! Pages that are kept as they are when their window goes elsewhere, for
//! whoever goes back to them.
//!
//! Such a page is not read again: its document, its scripts and what they keep
//! are all still there. Only its clock has stood still meanwhile. That costs as
//! much memory as a page that is shown, so the program says how many there may
//! be, see [`Options::kept_pages`], and a page is only kept when nothing goes on
//! in it that others would notice stopping.
//!
//! [`Options::kept_pages`]: crate::live::Options::kept_pages

use super::contact::Contact;
use super::{all_within, frame, frame_at, frame_of, frames, frames_in, reader, remove, stop};
use super::{Frames, Origin, Rules, Stage};
use crate::event::{Target, TRANSITION};
use crate::navigation::Kind;
use crate::page::{page, wrap, Page};
use crate::task::Paused;
use crate::windows::in_realm_of;
use kobo_dom::NodeId;
use kobo_js::{Marker, Obj, RealmId, Res, Value, Vm};
use std::rc::Rc;

/// More frames than this in a page and it is not kept.
const MOST_INSIDE: usize = 8;

pub(super) struct Kept {
    /// The element of the window that it was shown in.
    pub(super) of: NodeId,
    /// The number that the history knows the document by.
    number: u32,
    realm: RealmId,
    /// The global object, which keeps all that the scripts have.
    global: Obj,
    pub(super) doc: NodeId,
    url: String,
    /// What waits in the page and in the frames within it.
    tasks: Vec<(RealmId, Paused)>,
    origin: Origin,
    rules: Rules,
    referrer: Option<String>,
    led_by: Option<Origin>,
    wish: &'static str,
    above: Rc<[Origin]>,
    refresh: Option<String>,
    contact: Option<(Contact, u32)>,
}
impl Kept {
    pub(super) fn trace(&self, m: &mut Marker) {
        m.object(self.global);
        self.tasks.iter().for_each(|t| t.1.trace(m));
    }
}
/// What a window and its page wanted of others before the next page came.
#[derive(Clone)]
pub(super) struct Before {
    pub(super) contact: Contact,
    pub(super) group: u32,
    pub(super) was_opened: bool,
}

/// Whether a document is kept, or stands in a frame of one that is.
pub(super) fn is_aside(p: &Page, n: NodeId) -> bool {
    let Some(f) = p.part_ref::<Frames>().filter(|f| !f.kept.is_empty()) else {
        return false;
    };
    let mut at = Some(n);
    while let Some(n) = at {
        let doc = p.dom.node(n).doc;
        if f.kept.iter().any(|k| k.doc == doc) {
            return true;
        }
        at = frame_of(p, doc);
    }
    false
}
/// Whether the page that a window shows may be kept when it goes elsewhere.
pub(super) fn may_be_kept(vm: &mut Vm, n: NodeId) -> bool {
    let p = page(vm);
    if p.options.kept_pages == 0 {
        return false;
    }
    let Some(f) = frame(p, n) else {
        return false;
    };
    // Whoever has opened a window can reach into it, and would find another
    // page there than the one it spoke to.
    let popup = f.popup.as_ref();
    let was_opened = popup.is_some_and(|w| w.before.as_ref().is_some_and(|b| b.was_opened));
    let is_alone = popup.is_some() && f.opener.is_none() && !was_opened;
    // One whose place is taken is never gone back to.
    let stays = !f.replaces || crate::location::coming(p, n) == Some(Kind::Traverse);
    if !is_alone || !stays || f.first || f.hollow || f.unkept || !f.scripting {
        return false;
    }
    let has_opened = |o: &super::Frame| match o.opener {
        Some(super::popup::Opener::Frame(by)) => by == n,
        _ => false,
    };
    let opens = p.part_ref::<Frames>();
    if opens.is_some_and(|f| f.of.values().any(has_opened)) {
        return false;
    }
    let inside = all_within(p, n);
    if inside.len() > MOST_INSIDE {
        return false;
    }
    inside.into_iter().all(|r| is_at_rest(vm, r))
}
/// Whether nothing goes on in a window that would have to be ended.
fn is_at_rest(vm: &mut Vm, r: RealmId) -> bool {
    let p = page(vm);
    let stage = p.part_of::<reader::Readers>(r).map(|r| r.stage);
    let is_busy = stage != Some(Stage::Loaded)
        || p.wire.borrow().has(r)
        || crate::workers::has_owner(p, r)
        || crate::sockets::has(p, r)
        || crate::locks::has(p, r)
        || crate::idb::is_open(p);
    #[cfg(feature = "offline")]
    let is_busy = is_busy || crate::offline::registry::has_any(p);
    #[cfg(feature = "sound")]
    let is_busy = is_busy || crate::audio::has(p, r);
    if is_busy {
        return false;
    }
    // It has something to do when it is left for good, and is told of nothing
    // else.
    let global = vm.global_of(r);
    !crate::event::is_heard_at(vm, global, "unload")
}
/// Puts the page of a window aside. What it shows next is up to the caller.
pub(super) fn keep(vm: &mut Vm, n: NodeId) {
    let Some(realm) = frame(page(vm), n).and_then(|f| f.realm) else {
        return;
    };
    let number = vm.in_realm(realm, crate::location::number);
    let global = vm.global_of(realm);
    let inside = all_within(page(vm), n);
    let p = page(vm);
    let tasks = inside.into_iter().map(|r| (r, p.tasks.pause(r))).collect();
    let most = p.options.kept_pages;
    let url = frame(p, n).and_then(|f| super::page_url_of(p, f.doc));
    let url = url.unwrap_or_default();
    let Some(f) = frames(vm).of.get_mut(&n) else {
        return;
    };
    let before = f.popup.as_mut().and_then(|w| w.before.take());
    let now = f.popup.as_ref().map(|w| (w.contact.clone(), w.group));
    let kept = Kept {
        of: n,
        number,
        realm,
        global,
        doc: f.doc,
        url,
        tasks,
        origin: f.origin.clone(),
        rules: f.rules,
        referrer: f.referrer.clone(),
        led_by: f.led_by.clone(),
        wish: f.wish,
        above: f.above.clone(),
        refresh: f.refresh.clone(),
        contact: before.map(|b| (b.contact, b.group)).or(now),
    };
    frames(vm).kept.push(kept);
    while frames(vm).kept.len() > most {
        let oldest = frames(vm).kept.remove(0);
        drop_page(vm, oldest);
    }
}
/// Lets go of all that is kept for a window.
pub(super) fn forget(vm: &mut Vm, n: NodeId) {
    while let Some(at) = frames(vm).kept.iter().position(|k| k.of == n) {
        let k = frames(vm).kept.remove(at);
        drop_page(vm, k);
    }
}
/// Lets go of the pages that nobody can go back to any more.
pub(super) fn forget_lost(vm: &mut Vm) {
    let all: Vec<u32> = frames(vm).kept.iter().map(|k| k.number).collect();
    for number in all {
        if crate::location::is_known(page(vm), number) {
            continue;
        }
        if let Some(at) = frames(vm).kept.iter().position(|k| k.number == number) {
            let k = frames(vm).kept.remove(at);
            drop_page(vm, k);
        }
    }
}
/// Lets go of the pages of an origin, whose server does not want what they hold
/// to be seen again. Those that are shown now are not kept later either.
pub(super) fn forget_site(vm: &mut Vm, origin: &str) {
    let is_of = |o: &Origin| matches!(o, Origin::Known(_)) && o.text() == origin;
    while let Some(at) = frames(vm).kept.iter().position(|k| is_of(&k.origin)) {
        let k = frames(vm).kept.remove(at);
        drop_page(vm, k);
    }
    for f in frames(vm).of.values_mut().filter(|f| is_of(&f.origin)) {
        f.unkept = true;
    }
}
fn drop_page(vm: &mut Vm, k: Kept) {
    for inner in frames_in(page(vm), k.doc) {
        remove(vm, inner);
    }
    stop(vm, k.realm);
    super::forget_files(vm, k.of, k.doc);
}
/// Whether the page of that number can be shown again as it was.
pub(super) fn has(p: &Page, n: NodeId, number: u32) -> bool {
    let f = p.part_ref::<Frames>();
    f.is_some_and(|f| f.kept.iter().any(|k| k.of == n && k.number == number))
}
/// Has a window go back to the page of that number in a while. False when that
/// was not kept.
pub(super) fn begins(vm: &mut Vm, n: NodeId, number: u32) -> bool {
    if !has(page(vm), n, number) || frame(page(vm), n).is_none_or(|f| f.leaving || f.asks) {
        return false;
    }
    let turn = super::begin(vm, n);
    if let Some(f) = frames(vm).of.get_mut(&n) {
        f.replaces = true;
    }
    if !super::was_asked(vm, n) {
        super::ask_to_leave(vm, n);
    }
    if frame(page(vm), n).is_none_or(|f| f.turn != turn) {
        // What it did on that counts.
        return true;
    }
    in_realm_of(vm, n, |vm| {
        let node = wrap(vm, n);
        let job = vec![node, Value::from_u32(turn), Value::from_u32(number)];
        let job = vm.new_array(job);
        crate::task::queue(vm, is_due, job.into());
    });
    true
}
fn is_due(vm: &mut Vm, job: Value) -> Res<()> {
    let v = vm.collect(job)?;
    let n = crate::conv::node(vm, v[0])?;
    let turn = frame(page(vm), n).map(|f| f64::from(f.turn));
    if turn != v[1].as_num() {
        return Ok(());
    }
    let number = v[2].as_num().map_or(0, |n| n as u32);
    if show(vm, n, number)? {
        return Ok(());
    }
    // It had to go meanwhile, and is read again.
    crate::location::read_goal(vm, n);
    Ok(())
}
/// Shows a page again that was put aside, in place of the one that is there.
/// False when it has gone meanwhile.
pub(super) fn show(vm: &mut Vm, n: NodeId, number: u32) -> Res<bool> {
    let is_it = |k: &Kept| k.of == n && k.number == number;
    let Some(at) = frames(vm).kept.iter().position(is_it) else {
        return Ok(false);
    };
    let k = frames(vm).kept.remove(at);
    // Nothing of what it keeps is held by anybody while the other page goes.
    vm.root(k.global.into());
    for (_, t) in &k.tasks {
        t.values(|v| {
            vm.root(v);
        });
    }
    super::reveal::leaves(vm, n, &k.origin, k.doc, &k.url);
    super::put_away(vm, n, false);
    let front = vm.global_this_of(k.realm).as_object();
    let Some(f) = frames(vm).of.get_mut(&n) else {
        drop_page(vm, k);
        return Ok(true);
    };
    f.realm = Some(k.realm);
    (f.doc, f.origin, f.rules, f.scripting) = (k.doc, k.origin, k.rules, true);
    (f.referrer, f.led_by, f.wish) = (k.referrer, k.led_by, k.wish);
    (f.above, f.refresh) = (k.above, k.refresh);
    (f.first, f.hollow, f.goes, f.unkept) = (false, false, false, false);
    f.picture = None;
    (f.empty, f.strayed) = (false, false);
    f.front = front;
    if let (Some(w), Some((contact, group))) = (&mut f.popup, k.contact) {
        (w.contact, w.group) = (contact, group);
    }
    if let Some(front) = front {
        vm.set_stand_in_target(front, k.global);
    }
    crate::location::page_came_back(vm, n);
    forget_lost(vm);
    let p = page(vm);
    for (_, t) in k.tasks {
        p.tasks.resume(t);
    }
    p.states += 1;
    crate::layout::changed(p);
    let mut all = all_within(page(vm), n);
    // Those within hear of it before the page around them does.
    all.reverse();
    for r in all {
        vm.in_realm(r, tell)?;
    }
    Ok(true)
}
/// Tells the running window that it is seen again.
fn tell(vm: &mut Vm) -> Res<()> {
    let own = page(vm).doc();
    crate::navigation::came_back(vm)?;
    crate::scheduler::came_back(vm);
    crate::performance::put_aside(vm, false);
    let doc = Target::Node(own);
    crate::event::fire(vm, doc, "visibilitychange", crate::event::BUBBLES)?;
    let e = crate::event::trusted(
        vm,
        &crate::event::PAGE_TRANSITION_EVENT,
        "pageshow",
        TRANSITION,
        &[("persisted", Value::TRUE)],
    );
    let window = Target::Obj(vm.global);
    crate::event::dispatch_shown(vm, window, doc, e)?;
    super::reveal::again(vm);
    let p = page(vm);
    if frame_at(p, p.realm).is_some() {
        p.tasks.draw();
    }
    Ok(())
}
