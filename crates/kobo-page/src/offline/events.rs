//! What service workers are told, and how long they may take over it.
//!
//! An event starts the worker it is for if that does not run. The worker lives
//! as long as something it was told of is not over, and a little longer. None
//! of that can go on for ever: each event has its time, a timer or a request of
//! the worker's own does not count, and what a worker sends to itself or to
//! another one has no more time than was left for what it was doing.

use super::registry::{registry, State};
use super::{clients, cookies, jobs, objects, router, serving};
use crate::cloning::Message;
use crate::conv;
use crate::error::dom_error;
use crate::event::{self, Target, EVENT, QUIET};
use crate::idl::{need, op, promised, Interface, INTERFACE};
use crate::kinds::{add_fields, Ty};
use crate::page::{page, Page};
use crate::rest;
use crate::streams::{microtask, react, resolved};
use crate::task;
use crate::windows::MAIN;
use kobo_js::{Call, Marker, Obj, Res, Value, Vm};
use std::time::{Duration, Instant};

/// How long an event may take in all.
const LONGEST: Duration = Duration::from_secs(if cfg!(test) { 2 } else { 5 * 60 });
/// How long a page waits for what it is answered.
const ANSWER: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 60 });
/// How long a worker is kept that has nothing to do.
const REST: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 30 });
/// So many events wait for one worker. One that does not keep up hears no more.
const MOST: usize = 1000;

pub static EXTENDABLE: Interface = Interface {
    name: "ExtendableEvent",
    parent: Some(&EVENT),
    make: Some((1, event::make_event)),
    methods: &[op("waitUntil", 1, |vm, c| {
        need(vm, c, 1)?;
        let id = known(vm, c)?;
        let v = c.arg(vm, 0);
        extend(vm, id, v)?;
        Ok(Value::UNDEFINED)
    })],
    ..INTERFACE
};
pub static INSTALL: Interface = Interface {
    name: "InstallEvent",
    parent: Some(&EXTENDABLE),
    make: Some((1, event::make_event)),
    methods: &[op("addRoutes", 1, |vm, c| {
        promised(vm, |vm| {
            need(vm, c, 1)?;
            let id = known(vm, c)?;
            let v = c.arg(vm, 0);
            router::add(vm, id, v)?;
            Ok(resolved(vm, Value::UNDEFINED).into())
        })
    })],
    ..INTERFACE
};
pub static MESSAGE: Interface = Interface {
    name: "ExtendableMessageEvent",
    parent: Some(&EXTENDABLE),
    make: Some((1, |vm, c| {
        let init = c.arg(vm, 1);
        let source = conv::member(vm, init, "source")?.unwrap_or(Value::NULL);
        if !source.is_null() && !can_send(vm, source) {
            return Err(vm.type_error("The 'source' is nobody who could send a message."));
        }
        event::make_event(vm, c)
    })),
    later: Some(add_fields),
    ..INTERFACE
};
pub static FETCH: Interface = Interface {
    name: "FetchEvent",
    parent: Some(&EXTENDABLE),
    make: Some((2, event::make_event)),
    later: Some(add_fields),
    methods: &[op("respondWith", 1, |vm, c| {
        need(vm, c, 1)?;
        let id = known(vm, c)?;
        let v = c.arg(vm, 0);
        serving::respond(vm, id, v)?;
        Ok(Value::UNDEFINED)
    })],
    ..INTERFACE
};
pub static COOKIES: Interface = Interface {
    name: "ExtendableCookieChangeEvent",
    parent: Some(&EXTENDABLE),
    make: Some((1, event::make_event)),
    later: Some(add_fields),
    ..INTERFACE
};
fn can_send(vm: &mut Vm, v: Value) -> bool {
    clients::is_one(vm, v) || objects::is_worker(vm, v) || crate::messaging::is_port(vm, v)
}
/// What these add to their parents; see [`crate::kinds::KINDS`].
pub static FIELDS: &[(&Interface, &[(&str, Ty)])] = &[
    (
        &MESSAGE,
        &[
            ("data", Ty::Any),
            ("origin", Ty::Usv),
            ("lastEventId", Ty::Text),
            ("source", Ty::Any),
            ("ports", Ty::Ports),
        ],
    ),
    (
        &FETCH,
        &[
            ("request", Ty::Must("Request")),
            ("preloadResponse", Ty::Promise),
            ("clientId", Ty::Text),
            ("resultingClientId", Ty::Text),
            ("replacesClientId", Ty::Text),
            ("handled", Ty::Promise),
        ],
    ),
    (
        &COOKIES,
        &[("changed", Ty::Cookies), ("deleted", Ty::Cookies)],
    ),
];

/// What a worker is told.
pub enum What {
    Install,
    Activate,
    Message(Message, Sender),
    /// The number of a request on the wire, and whether the network is asked at
    /// the same time.
    Fetch(u64, bool),
    Cookies(cookies::Change),
}
/// Who has sent a message.
pub enum Sender {
    /// The number of a client, with its place and address as it was then.
    Client(Box<clients::Seen>),
    Worker(u32),
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Sort {
    Install,
    Activate,
    Message,
    Fetch(u64),
    Cookies,
}
/// How the network does with a request that the worker was told of as well.
#[derive(Default)]
pub struct Race {
    /// It has answered, or there is no answer to be had from it.
    pub is_over: bool,
    /// What it has answered, where the worker's answer would be better.
    pub answer: Option<Obj>,
    /// The worker has nothing to say, so whatever the network answers is it.
    pub is_last: bool,
}
pub struct Event {
    pub id: u32,
    pub version: u32,
    pub sort: Sort,
    /// Until the worker is told.
    what: Option<What>,
    pub object: Option<Obj>,
    /// Its listeners are being called.
    pub is_sent: bool,
    /// For how many promises it lasts.
    awaited: usize,
    /// There is more of its answer to come. It lasts for that too, but a script
    /// cannot have it last any longer then.
    pub is_open: bool,
    failed: bool,
    /// The worker has ended before it was over.
    lost: bool,
    /// `respondWith` was called.
    pub is_answered: bool,
    /// `FetchEvent.handled`
    handled: Option<Obj>,
    /// The network was asked at the same time.
    pub race: Option<Race>,
    /// Promises of `skipWaiting`, which are kept when the worker has been told
    /// that it is the one now.
    pub skipping: Vec<Obj>,
    timer: u32,
    until: Instant,
}
impl Event {
    pub fn trace(&self, m: &mut Marker) {
        self.object.iter().for_each(|&o| m.object(o));
        self.handled.iter().for_each(|&o| m.object(o));
        let race = self.race.iter().filter_map(|r| r.answer);
        race.for_each(|o| m.object(o));
        self.skipping.iter().for_each(|&o| m.object(o));
    }
    pub fn weigh(&self) -> usize {
        300 + match &self.what {
            Some(What::Message(m, _)) => m.weigh(),
            _ => 0,
        }
    }
}
pub fn event(p: &mut Page, id: u32) -> Option<&mut Event> {
    registry(p).events.iter_mut().find(|e| e.id == id)
}

// ---- Telling a worker ----

/// Keeps a promise until a worker has been told that it is the one now. False
/// when that is not about to happen.
pub fn wait_to_skip(p: &mut Page, version: u32, promise: Obj) -> bool {
    let mut all = registry(p).events.iter_mut();
    let is_it =
        |e: &&mut Event| e.version == version && e.sort == Sort::Activate && e.what.is_some();
    match all.find(is_it) {
        Some(e) if e.skipping.len() < MOST => {
            e.skipping.push(promise);
            true
        }
        _ => false,
    }
}
/// Has a worker told of something. `False` when nothing will come of it.
pub fn send(vm: &mut Vm, version: u32, what: What) -> bool {
    let p = page(vm);
    let (now, own) = (p.tasks.now(), p.realm);
    let all = registry(p);
    if all.see(version).is_none_or(|v| v.state == State::Redundant) {
        return false;
    }
    if all.events.iter().filter(|e| e.version == version).count() >= MOST {
        return false;
    }
    // Two workers could keep each other going by turns.
    let sender = super::version_at(p, own);
    let all = registry(p);
    let left = sender.map(|s| {
        let of = all.events.iter().filter(|e| e.version == s);
        // One that runs for the first time has not been told anything yet.
        let is_new = all.see(s).is_some_and(|v| v.state == State::Parsed);
        let usual = if is_new { now + LONGEST } else { now };
        of.map(|e| e.until).max().unwrap_or(usual)
    });
    let sort = match &what {
        What::Install => Sort::Install,
        What::Activate => Sort::Activate,
        What::Message(..) => Sort::Message,
        What::Fetch(id, _) => Sort::Fetch(*id),
        What::Cookies(_) => Sort::Cookies,
    };
    let until = match sort {
        Sort::Message => left.unwrap_or(now + LONGEST).min(now + LONGEST),
        _ => now + LONGEST,
    };
    let id = all.next();
    all.events.push(Event {
        id,
        version,
        sort,
        what: Some(what),
        object: None,
        is_sent: false,
        awaited: 0,
        is_open: false,
        failed: false,
        lost: false,
        is_answered: false,
        handled: None,
        race: None,
        skipping: Vec::new(),
        timer: 0,
        until,
    });
    let rests = all.version(version).and_then(|v| v.rest.take());
    let size = all.events.last().map_or(0, Event::weigh);
    p.charge(size);
    let first = match sort {
        Sort::Fetch(_) => ANSWER,
        _ => until.saturating_duration_since(now),
    };
    vm.in_realm(MAIN, |vm| {
        if let Some(t) = rests {
            task::cancel(vm, t);
        }
        let ms = first.as_secs_f64() * 1e3;
        let timer = task::after(vm, ms, too_late, Value::from_u32(id));
        if let Some(e) = event(page(vm), id) {
            e.timer = timer;
        }
    });
    run(vm, version);
    true
}
/// Starts a worker that has something to hear, or tells it if it runs.
pub fn run(vm: &mut Vm, version: u32) {
    let all = registry(page(vm));
    let Some(v) = all.version(version) else {
        return;
    };
    let (worker, state) = (v.worker, v.state);
    let waits = |e: &&Event| {
        // Whoever wants an answer has to wait until it is ready for that.
        let is_early = state < State::Activated
            && !matches!(e.sort, Sort::Install | Sort::Activate | Sort::Message);
        e.version == version && e.what.is_some() && !e.lost && !is_early
    };
    let due: Vec<u32> = all.events.iter().filter(waits).map(|e| e.id).collect();
    if due.is_empty() {
        return;
    }
    let Some(worker) = worker else {
        return jobs::start(vm, version);
    };
    let Some(r) = crate::workers::open_realm(page(vm), worker) else {
        return;
    };
    for id in due {
        task::queue_in(vm, r, deliver, Value::from_u32(id));
    }
}
fn deliver(vm: &mut Vm, id: Value) -> Res<()> {
    let ours = rest::takes_turn(vm);
    let id = vm.to_uint32(id)?;
    let Some(what) = event(page(vm), id).and_then(|e| e.what.take()) else {
        return Ok(());
    };
    let made = make(vm, id, what)?;
    vm.root(made.into());
    let Some(e) = event(page(vm), id) else {
        return Ok(());
    };
    (e.object, e.is_sent) = (Some(made), true);
    let g = Target::Obj(vm.global);
    let tell = |vm: &mut Vm| event::dispatch(vm, g, made).map(Value::from);
    let done = rest::then(vm, ours, &[], tell, move |vm, done, _| {
        let canceled = matches!(done, Ok(v) if v == Value::FALSE);
        told(vm, id, done.is_err(), canceled);
        done
    });
    done.map(|_| ())
}
fn make(vm: &mut Vm, id: u32, what: What) -> Res<Obj> {
    Ok(match what {
        What::Install => event::trusted(vm, &INSTALL, "install", QUIET, &[]),
        What::Activate => event::trusted(vm, &EXTENDABLE, "activate", QUIET, &[]),
        What::Message(mut m, from) => {
            let (kind, data, ports) = match crate::messaging::open(vm, &mut m)? {
                Some((data, ports)) => ("message", data, ports),
                None => ("messageerror", Value::NULL, Vec::new()),
            };
            let ports = conv::frozen(vm, ports)?;
            vm.root(ports);
            let (source, origin) = match from {
                Sender::Client(seen) => {
                    let origin = crate::url::origin(&seen.url);
                    (clients::object(vm, *seen), origin)
                }
                Sender::Worker(v) => {
                    let url = registry(page(vm)).see(v).map(|v| v.url.clone());
                    let origin = crate::url::origin(&url.unwrap_or_default());
                    (objects::worker(vm, v), origin)
                }
            };
            vm.root(source.into());
            let origin = vm.new_str(&origin);
            vm.root(origin);
            let fields = [
                ("data", data),
                ("origin", origin),
                ("source", source.into()),
                ("ports", ports),
            ];
            event::trusted(vm, &MESSAGE, kind, QUIET, &fields)
        }
        What::Fetch(wire, races) => {
            let handled = vm.new_promise();
            vm.root(handled.into());
            if let Some(e) = event(page(vm), id) {
                e.handled = Some(handled);
            }
            if races {
                serving::race(vm, id, wire)?;
            }
            serving::event(vm, wire, handled)?
        }
        What::Cookies(change) => {
            let changed = cookies::list(vm, &change.changed, true)?;
            let deleted = cookies::list(vm, &change.deleted, false)?;
            let fields = [("changed", changed), ("deleted", deleted)];
            event::trusted(vm, &COOKIES, "cookiechange", QUIET, &fields)
        }
    })
}
/// All listeners were called.
fn told(vm: &mut Vm, id: u32, stopped: bool, canceled: bool) {
    let Some(e) = event(page(vm), id) else { return };
    e.is_sent = false;
    e.failed |= stopped;
    let skipping = std::mem::take(&mut e.skipping);
    if let (Sort::Fetch(wire), false) = (e.sort, e.is_answered) {
        if canceled {
            let handled = e.handled;
            page(vm)
                .wire
                .borrow_mut()
                .refuse(wire, "the worker refused it");
            fail_handled(vm, handled);
        } else if e.race.is_some() {
            serving::leave_to_network(vm, id);
        } else {
            page(vm).wire.borrow_mut().pass_on(wire);
            handled(vm, id);
        }
    }
    look(vm, id);
    for p in skipping {
        vm.resolve_promise(p, Value::UNDEFINED);
    }
}
/// The answer to a request is known, or that there is none of the worker's.
pub fn handled(vm: &mut Vm, id: u32) {
    if let Some(p) = event(page(vm), id).and_then(|e| e.handled) {
        vm.resolve_promise(p, Value::UNDEFINED);
    }
}
pub fn not_handled(vm: &mut Vm, id: u32) {
    let p = event(page(vm), id).and_then(|e| e.handled);
    fail_handled(vm, p);
}
fn fail_handled(vm: &mut Vm, p: Option<Obj>) {
    let Some(p) = p else { return };
    let e = vm.type_error("The request got no answer.").value();
    vm.root(e);
    crate::streams::mark_handled(vm, p);
    vm.reject_promise(p, e);
}

// ---- How long it lasts ----

/// The event a script calls a method of, if that is one of ours and not over.
fn known(vm: &mut Vm, c: &Call) -> Res<u32> {
    if vm.host_data::<event::Event>(c.this).is_none() {
        return crate::idl::illegal_this(vm);
    }
    let this = c.this.as_object();
    let all = registry(page(vm)).events.iter();
    let found = all
        .into_iter()
        .find(|e| e.object.is_some() && e.object == this);
    match found.filter(|e| e.is_sent || e.awaited > 0) {
        Some(e) => Ok(e.id),
        None => {
            let message = "The event is over, or was made by a script.";
            Err(dom_error(vm, "InvalidStateError", message))
        }
    }
}
/// Has an event last until a promise is settled.
pub fn extend(vm: &mut Vm, id: u32, v: Value) -> Res<Obj> {
    // One that is a promise already counts from the turn in which it is settled
    // itself, and not from a later one.
    let p = vm.promise_resolve(v)?;
    vm.root(p.into());
    if let Some(e) = event(page(vm), id) {
        e.awaited += 1;
    }
    let state = Value::from_u32(id);
    react(
        vm,
        p,
        Some(|vm, c| settled(vm, c, false)),
        Some(|vm, c| settled(vm, c, true)),
        state,
    );
    Ok(p)
}
fn settled(vm: &mut Vm, c: &Call, failed: bool) -> Res<Value> {
    let id = vm.captured(c, 0);
    let n = vm.to_uint32(id)?;
    if let Some(e) = event(page(vm), n) {
        e.failed |= failed;
    }
    // Others who wait for the same promise may still have it last longer.
    microtask(
        vm,
        |vm, c| {
            let id = vm.captured(c, 0);
            let id = vm.to_uint32(id)?;
            if let Some(e) = event(page(vm), id) {
                e.awaited = e.awaited.saturating_sub(1);
            }
            look(vm, id);
            Ok(Value::UNDEFINED)
        },
        id,
        Value::UNDEFINED,
    );
    Ok(Value::UNDEFINED)
}
/// The last of an answer was given.
pub fn answered(vm: &mut Vm, id: u32) {
    if let Some(e) = event(page(vm), id) {
        e.is_open = false;
    }
    look(vm, id);
}
/// Sees whether an event is over.
fn look(vm: &mut Vm, id: u32) {
    let is_over = |e: &Event| e.what.is_none() && !e.is_sent && e.awaited == 0 && !e.is_open;
    if event(page(vm), id).is_some_and(|e| is_over(e)) {
        over(vm, id);
    }
}
fn over(vm: &mut Vm, id: u32) {
    let all = &mut registry(page(vm)).events;
    let Some(at) = all.iter().position(|e| e.id == id) else {
        return;
    };
    let e = all.remove(at);
    let version = e.version;
    let fine = !e.failed && !e.lost;
    vm.in_realm(MAIN, |vm| {
        task::cancel(vm, e.timer);
        match e.sort {
            Sort::Install => jobs::installed(vm, version, fine),
            // Whoever waited to be the next one hears so before.
            Sort::Activate => {
                let tell = |vm: &mut Vm, v: Value| {
                    let v = vm.to_uint32(v)?;
                    jobs::activated(vm, v);
                    Ok(())
                };
                task::queue_in(vm, MAIN, tell, Value::from_u32(version));
            }
            Sort::Message | Sort::Cookies => {}
            Sort::Fetch(_) if !e.lost => {}
            Sort::Fetch(wire) => {
                let wire_of = page(vm).wire.clone();
                if e.what.is_some() {
                    // It never knew, so this is as if there were none.
                    wire_of.borrow_mut().pass_on(wire);
                } else {
                    wire_of
                        .borrow_mut()
                        .refuse(wire, "the site's worker gave no answer");
                }
            }
        }
        let all = registry(page(vm));
        if all.events.iter().any(|e| e.version == version) {
            return;
        }
        if let Some(of) = all.see(version).map(|v| v.of) {
            jobs::look_again(page(vm), of);
        }
        let ms = REST.as_secs_f64() * 1e3;
        let Some(v) = registry(page(vm)).version(version) else {
            return;
        };
        if v.worker.is_some() && v.rest.is_none() {
            let timer = task::after(vm, ms, rested, Value::from_u32(version));
            if let Some(v) = registry(page(vm)).version(version) {
                v.rest = Some(timer);
            }
        }
    });
}
/// A worker has had nothing to do for a while. What it has set timers for is
/// nothing that anybody waits for.
fn rested(vm: &mut Vm, version: Value) -> Res<()> {
    let version = vm.to_uint32(version)?;
    let p = page(vm);
    if let Some(v) = registry(p).version(version) {
        v.rest = None;
    }
    if !registry(p).events.iter().any(|e| e.version == version) {
        jobs::end(p, version);
    }
    Ok(())
}
fn too_late(vm: &mut Vm, id: Value) -> Res<()> {
    let n = vm.to_uint32(id)?;
    let p = page(vm);
    let now = p.tasks.now();
    let Some(e) = event(p, n) else { return Ok(()) };
    let version = e.version;
    if let Sort::Fetch(wire) = e.sort {
        // It has answered in time, and may still have something to do.
        let wire_of = p.wire.clone();
        let is_open = wire_of.borrow().caught(wire).is_some();
        let Some(e) = event(p, n) else { return Ok(()) };
        if !is_open && e.until > now {
            let ms = (e.until - now).as_secs_f64() * 1e3;
            let timer = task::after(vm, ms, too_late, id);
            if let Some(e) = event(page(vm), n) {
                e.timer = timer;
            }
            return Ok(());
        }
    }
    if let Some(e) = event(page(vm), n) {
        e.lost = true;
    }
    page(vm)
        .console
        .push("A service worker took too long over something.".into());
    over(vm, n);
    // Whatever it still does is for nobody.
    let all = registry(page(vm));
    if !all.events.iter().any(|e| e.version == version) {
        jobs::end(page(vm), version);
    }
    Ok(())
}
/// A worker has ended. What it was told will never be over.
pub fn gone(p: &mut Page, version: u32) {
    let mut any = false;
    for e in &mut registry(p).events {
        if e.version == version {
            e.lost = true;
            any = true;
        }
    }
    if any {
        p.tasks.add(MAIN, settle_lost, Value::UNDEFINED);
    }
}
fn settle_lost(vm: &mut Vm, _: Value) -> Res<()> {
    let all = registry(page(vm)).events.iter();
    let lost: Vec<u32> = all.filter(|e| e.lost).map(|e| e.id).collect();
    for id in lost {
        over(vm, id);
    }
    Ok(())
}
