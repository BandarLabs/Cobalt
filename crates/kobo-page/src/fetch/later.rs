//! `fetchLater`: what a page wants its server to hear, at the latest when the
//! page is left.
//!
//! A page that is being closed can send very little by itself. So it says ahead
//! of time what is to be sent, and it is sent when the time that it gave is
//! over or its window goes, whichever comes first. What waits this way counts
//! against a fixed room, so that there is nothing to refuse in the end.

use super::load::{self, Ask, Referrer};
use super::{policy, request};
use crate::abort::{off_abort, on_abort, reason_of, Then};
use crate::conv;
use crate::idl::{illegal_this, members, need, new_object, op, ro, Interface, INTERFACE};
use crate::page::{page, Page, Part};
use kobo_js::{Call, Marker, Obj, RealmId, Res, Throw, Value, Vm};
use std::any::Any;

/// What a page may have waiting, and how much of that for one server.
const ROOM: usize = 512 << 10;
const FOR_ONE: usize = 64 << 10;
/// What a frame of another site may have waiting, and how many such frames.
const LEAST: usize = 8 << 10;
const FRAMES: usize = 16;

static RESULT: Interface = Interface {
    name: "FetchLaterResult",
    attrs: &[ro("activated", |vm, c| {
        match vm.host_data::<Activated>(c.this) {
            Some(a) => Ok(Value::bool(a.0)),
            None => illegal_this(vm),
        }
    })],
    ..INTERFACE
};
/// Whether it has been sent.
struct Activated(bool);
crate::idl::plain_data!(Activated);

struct Waiting {
    ask: Ask,
    size: usize,
    /// Whom it is for.
    origin: String,
    /// The window that asked, and the one whose room it takes.
    realm: RealmId,
    room: RealmId,
    result: Obj,
    signal: Value,
    timer: Option<u32>,
}
#[derive(Default)]
struct Later(Vec<Waiting>);
impl Part for Later {
    fn weigh(&self) -> usize {
        self.0.iter().map(|w| 500 + w.size).sum()
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        for w in &self.0 {
            m.object(w.result);
            m.value(w.signal);
        }
    }
}

pub fn install(vm: &mut Vm) {
    if crate::workers::is_worker(vm) || !crate::window::is_secure(vm) {
        return;
    }
    crate::idl::install(vm, &RESULT);
    let global = vm.global;
    members(vm, global, &[], &[op("fetchLater", 1, fetch_later)]);
}

/// The window whose room a window has a part in: the farthest one out that is of
/// the same origin, with none of another in between.
fn room_of(p: &Page, r: RealmId) -> (RealmId, bool) {
    let all = crate::asker::realms_around(p, r);
    let own = crate::asker::origin(p, r);
    let same = |x: &&RealmId| **x == r || !own.is_empty() && crate::asker::origin(p, **x) == own;
    let of = all.iter().take_while(same).last().copied().unwrap_or(r);
    (of, all.last() == Some(&of))
}
/// Whether the server of the page has kept it from sending anything later, as in
/// `Permissions-Policy: deferred-fetch=()`.
fn is_kept_from(p: &Page, name: &str) -> bool {
    use crate::structured::{dictionary, joined, Member};
    let says = joined(&p.options.headers, "permissions-policy").and_then(|t| dictionary(&t));
    let says = says.unwrap_or_default();
    let mut own = says.iter().filter(|m| m.0 == name);
    own.any(|m| matches!(&m.1, Member::Many(all, _) if all.is_empty()))
}
/// How much more a window may have waiting for a server.
fn room_left(p: &Page, r: RealmId, origin: &str) -> usize {
    let (room, is_in_front) = room_of(p, r);
    let all = p.part_ref::<Later>().map_or(&[][..], |l| l.0.as_slice());
    let sum = |of: &dyn Fn(&&Waiting) -> bool| -> usize {
        let own = all.iter().filter(|w| w.room == room);
        own.filter(of).map(|w| w.size).sum()
    };
    let taken = sum(&|_| true);
    if is_in_front {
        if is_kept_from(p, "deferred-fetch") {
            return 0;
        }
        let for_one = FOR_ONE.saturating_sub(sum(&|w| w.origin == origin));
        return for_one.min(ROOM.saturating_sub(taken));
    }
    if is_kept_from(p, "deferred-fetch-minimal") {
        return 0;
    }
    let mut others: Vec<RealmId> = all.iter().map(|w| w.room).collect();
    others.retain(|&o| o != room && !room_of(p, o).1);
    others.sort_unstable();
    others.dedup();
    if others.len() >= FRAMES {
        return 0;
    }
    LEAST.saturating_sub(taken)
}
/// How many bytes a request takes, by the count that pages are told.
fn size_of(vm: &mut Vm, ask: &Ask) -> usize {
    let from = match &ask.referrer {
        Referrer::None => 0,
        Referrer::Url(u) => u.len(),
        Referrer::Client => {
            let doc = page(vm).doc();
            crate::windows::spoken_of(page(vm), doc).len()
        }
    };
    let list = { &ask.headers }.iter();
    let list: usize = list
        .map(|h| h.0.chars().count() + h.1.chars().count())
        .sum();
    let body = ask.body.as_ref().map_or(0, |b| b.len());
    ask.url.without_fragment().len() + from + list + body
}

fn fetch_later(vm: &mut Vm, c: &Call) -> Res<Value> {
    need(vm, c, 1)?;
    let (input, init) = (c.arg(vm, 0), c.arg(vm, 1));
    let after = match conv::member(vm, init, "activateAfter")? {
        Some(v) => {
            let ms = vm.to_number(v)?;
            if !ms.is_finite() {
                return Err(vm.type_error("'activateAfter' is not a number of milliseconds."));
            }
            Some(ms)
        }
        None => None,
    };
    let r = request::read(vm, input, init)?;
    vm.root(r.headers.into());
    let signal: Value = r.signal.into();
    vm.root(signal);
    if let Some(reason) = reason_of(vm, signal)? {
        return Err(Throw(reason));
    }
    if after.is_some_and(|ms| ms < 0.0) {
        return Err(vm.range_error("'activateAfter' is less than nothing."));
    }
    let realm = vm.realm();
    if !crate::frame::is_live(page(vm), realm) {
        return Err(vm.type_error("The page is not shown any more."));
    }
    let is_web = matches!(&*r.url.scheme, "http" | "https");
    if !is_web || !load::is_trustworthy(&r.url) {
        return Err(vm.type_error("Something can be sent later only over a safe line."));
    }
    if r.body.some && r.body.data.is_none() {
        return Err(vm.type_error("A stream cannot be sent later."));
    }
    let mut ask = request::ask(vm, &r);
    ask.keepalive = true;
    ask.initiator = load::LATER;
    if ask.policy.is_empty() {
        ask.policy = policy::of_page(vm);
    }
    let size = size_of(vm, &ask);
    let origin = ask.url.origin();
    let left = room_left(page(vm), realm, &origin);
    if size > left {
        let why = "There is no room for so much to be sent later.";
        return Err(crate::error::quota_error(vm, why, left as f64, size as f64));
    }
    let result = new_object(vm, &RESULT, Activated(false));
    let (room, _) = room_of(page(vm), realm);
    page(vm).charge(500 + size);
    page(vm).part::<Later>().0.push(Waiting {
        ask,
        size,
        origin,
        realm,
        room,
        result,
        signal,
        timer: None,
    });
    on_abort(vm, signal, Then::Run(aborted, result.into()));
    if let Some(ms) = after {
        let timer = crate::task::after(vm, ms, in_time, result.into());
        if let Some(w) = { &mut page(vm).part::<Later>().0 }.last_mut() {
            w.timer = Some(timer);
        }
    }
    Ok(result.into())
}
fn take(vm: &mut Vm, result: Value) -> Option<Waiting> {
    let all = &mut page(vm).part::<Later>().0;
    let at = all.iter().position(|w| Value::from(w.result) == result)?;
    Some(all.remove(at))
}
fn aborted(vm: &mut Vm, result: Value, _: Value) -> Res<()> {
    if let Some(timer) = take(vm, result).and_then(|w| w.timer) {
        crate::task::cancel(vm, timer);
    }
    Ok(())
}
fn in_time(vm: &mut Vm, result: Value) -> Res<()> {
    if let Some(w) = take(vm, result) {
        send(vm, w);
    }
    Ok(())
}
fn send(vm: &mut Vm, w: Waiting) {
    vm.root(w.result.into());
    if let Some(a) = vm.host_data_mut::<Activated>(w.result.into()) {
        a.0 = true;
    }
    off_abort(vm, w.signal, w.result.into());
    load::start(vm, w.ask, load::nobody, Value::UNDEFINED);
}
/// The window that is running is left, and what waits in it goes out now.
pub fn send_all(vm: &mut Vm) {
    let r = vm.realm();
    if page(vm).part_ref::<Later>().is_none_or(|l| l.0.is_empty()) {
        return;
    }
    let all = &mut page(vm).part::<Later>().0;
    let (own, others) = std::mem::take(all).into_iter().partition(|w| w.realm == r);
    *all = others;
    let own: Vec<Waiting> = own;
    for w in own {
        if let Some(timer) = w.timer {
            crate::task::cancel(vm, timer);
        }
        send(vm, w);
    }
}
