//! What a page sees of its service workers: `navigator.serviceWorker`, the
//! registrations and the workers in them.
//!
//! Each window has objects of its own for these. They change by tasks, so that
//! a script finds the same as the event it was told of, whatever has happened
//! since.

use super::clients;
use super::cookies;
use super::events::{self, Sender, What};
use super::jobs::{self, Job, Kind};
use super::registry::{self, key_of, registry, server_of, Slot, State, Via, SLOTS, VIAS};
use crate::cloning::write;
use crate::conv;
use crate::csp;
use crate::error::dom_error;
use crate::event::{fire, Target, EVENT_TARGET, QUIET};
use crate::handler::{self, on};
use crate::idl::{
    illegal_this, members, need, new_object, op, promised, ro, rw, this_single, Attr, Interface,
    INTERFACE,
};
use crate::kept::{asked_for, the_one};
use crate::page::{page, Page, Part};
use crate::streams::{is_pending, resolved};
use crate::task;
use crate::trusted::{comply_as, Kind as Trusted};
use crate::url::Url;
use crate::windows::Origin;
use kobo_js::{Call, Marker, Obj, RealmId, Res, Value, Vm};
use std::any::Any;

struct Worker {
    id: u32,
    url: String,
    state: State,
}
struct Entry {
    id: u32,
    scope: String,
    via: Via,
    /// Its workers, in the order of [`SLOTS`].
    workers: [Option<u32>; 3],
}
/// `NavigationPreloadManager`, with the number of its registration.
struct Preload(u32);
crate::idl::plain_data!(Worker, Entry, Preload);

/// What a window has of all this.
#[derive(Default)]
pub struct Home {
    entries: Vec<(u32, Obj)>,
    workers: Vec<(u32, Obj)>,
    preloads: Vec<(u32, Obj)>,
    managers: Vec<(u32, Obj)>,
    ready: Option<Obj>,
    /// Messages from workers may be heard now.
    pub started: bool,
    /// Those that came before.
    pub letters: Vec<u32>,
}
impl Part for Home {
    fn per_window() -> bool {
        true
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        let all = self.entries.iter().chain(&self.workers);
        let all = all.chain(&self.preloads).chain(&self.managers);
        all.for_each(|o| m.object(o.1));
        self.ready.iter().for_each(|&o| m.object(o));
    }
}
pub fn home(vm: &mut Vm) -> &mut Home {
    let p = page(vm);
    let r = p.realm;
    let all = registry(p);
    if !all.homes.contains(&r) {
        all.homes.push(r);
    }
    p.part::<Home>()
}
/// Does something in each window that has any of it.
fn in_homes(vm: &mut Vm, mut run: impl FnMut(&mut Vm)) {
    for r in registry(page(vm)).homes.clone() {
        if vm.has_realm(r) {
            vm.in_realm(r, &mut run);
        }
    }
}

// ---- Workers ----

pub static SERVICE_WORKER: Interface = Interface {
    name: "ServiceWorker",
    parent: Some(&EVENT_TARGET),
    attrs: &[
        ro("scriptURL", |vm, c| {
            let url = this_worker(vm, c)?.url.clone();
            Ok(vm.new_str(&url))
        }),
        ro("state", |vm, c| {
            let word = this_worker(vm, c)?.state.word();
            Ok(vm.new_str(word))
        }),
        on("onstatechange"),
        on("onerror"),
    ],
    methods: &[op("postMessage", 1, |vm, c| {
        let id = this_worker(vm, c)?.id;
        need(vm, c, 1)?;
        let transfer = crate::messaging::transfer_of(vm, c)?;
        let v = c.arg(vm, 0);
        check_live(vm)?;
        let m = write(vm, v, &transfer)?;
        let r = vm.realm();
        if !crate::frame::is_live(page(vm), r) {
            // What was sent has a getter that has taken the frame away.
            return Ok(Value::UNDEFINED);
        }
        let from = match super::version_at(page(vm), r) {
            Some(own) => Some(Sender::Worker(own)),
            None => clients::seen(page(vm), r).map(|s| Sender::Client(Box::new(s))),
        };
        if let Some(from) = from {
            events::send(vm, id, What::Message(m, from));
        }
        Ok(Value::UNDEFINED)
    })],
    ..INTERFACE
};
fn this_worker<'a>(vm: &'a mut Vm, c: &Call) -> Res<&'a mut Worker> {
    if vm.host_data::<Worker>(c.this).is_none() {
        return illegal_this(vm);
    }
    Ok(vm.host_data_mut(c.this).expect("just looked"))
}
pub fn is_worker(vm: &mut Vm, v: Value) -> bool {
    vm.host_data::<Worker>(v).is_some()
}
/// The object of the running window for a worker.
pub fn worker(vm: &mut Vm, id: u32) -> Obj {
    if let Some(o) = home(vm).workers.iter().find(|w| w.0 == id) {
        return o.1;
    }
    let v = registry(page(vm)).see(id);
    let made = Worker {
        id,
        url: v.map_or(String::new(), |v| v.url.clone()),
        state: v.map_or(State::Redundant, |v| v.state),
    };
    let o = new_object(vm, &SERVICE_WORKER, made);
    home(vm).workers.push((id, o));
    page(vm).charge(200);
    o
}
pub fn worker_or_null(vm: &mut Vm, id: Option<u32>) -> Value {
    id.map_or(Value::NULL, |id| worker(vm, id).into())
}
/// A worker has come further. Its objects say so in a while.
pub fn set_state(vm: &mut Vm, id: u32, state: State) {
    if let Some(v) = registry(page(vm)).version(id) {
        v.state = state;
    }
    in_homes(vm, |vm| {
        let found = home(vm).workers.iter().find(|w| w.0 == id).map(|w| w.1);
        if let Some(o) = found {
            let job = vec![o.into(), Value::from_u32(state as u32)];
            let job = vm.new_array(job);
            task::queue(vm, tell_state, job.into());
        }
    });
}
const STATES: [State; 6] = [
    State::Parsed,
    State::Installing,
    State::Installed,
    State::Activating,
    State::Activated,
    State::Redundant,
];
fn tell_state(vm: &mut Vm, job: Value) -> Res<()> {
    let ours = crate::rest::takes_turn(vm);
    let v = vm.collect(job)?;
    let state = vm.to_uint32(v[1])? as usize;
    let (Some(o), Some(&state)) = (v[0].as_object(), STATES.get(state)) else {
        return Ok(());
    };
    if let Some(w) = vm.host_data_mut::<Worker>(v[0]) {
        w.state = state;
    }
    crate::rest::opened(vm, ours, |vm| {
        fire(vm, Target::Obj(o), "statechange", QUIET).map(|_| ())
    })
}

// ---- Registrations ----

pub static REGISTRATION: Interface = Interface {
    name: "ServiceWorkerRegistration",
    parent: Some(&EVENT_TARGET),
    attrs: &[
        ro("installing", slot).with(0),
        ro("waiting", slot).with(1),
        ro("active", slot).with(2),
        ro("navigationPreload", |vm, c| {
            let id = this_entry(vm, c)?.id;
            if let Some(o) = home(vm).preloads.iter().find(|p| p.0 == id) {
                return Ok(o.1.into());
            }
            let o = new_object(vm, &PRELOAD, Preload(id));
            home(vm).preloads.push((id, o));
            Ok(o.into())
        }),
        ro("scope", |vm, c| {
            let scope = this_entry(vm, c)?.scope.clone();
            Ok(vm.new_str(&scope))
        }),
        ro("updateViaCache", |vm, c| {
            let (id, old) = {
                let e = this_entry(vm, c)?;
                (e.id, e.via)
            };
            let via = registry(page(vm)).get(id).map_or(old, |r| r.via);
            if let Some(e) = vm.host_data_mut::<Entry>(c.this) {
                e.via = via;
            }
            let word = VIAS.iter().find(|v| v.1 == via).map_or("", |v| v.0);
            Ok(vm.new_str(word))
        }),
        on("onupdatefound"),
    ],
    methods: &[
        op("update", 0, |vm, c| promised(vm, |vm| update(vm, c))),
        op("unregister", 0, |vm, c| {
            promised(vm, |vm| {
                let id = this_entry(vm, c)?.id;
                let found = registry(page(vm)).get(id).filter(|r| !r.gone);
                let Some((key, scope)) = found.map(|r| (r.key.clone(), r.scope.clone())) else {
                    return Ok(resolved(vm, Value::FALSE).into());
                };
                Ok(wish(vm, &key, &scope, Kind::Unregister))
            })
        }),
        op("showNotification", 1, |vm, c| {
            promised(vm, |vm| {
                this_entry(vm, c)?;
                crate::notifications::show(vm, c)
            })
        }),
        op("getNotifications", 0, |vm, c| {
            promised(vm, |vm| {
                this_entry(vm, c)?;
                crate::notifications::shown(vm, c)
            })
        }),
    ],
    ..INTERFACE
};
fn this_entry<'a>(vm: &'a mut Vm, c: &Call) -> Res<&'a mut Entry> {
    if vm.host_data::<Entry>(c.this).is_none() {
        return illegal_this(vm);
    }
    Ok(vm.host_data_mut(c.this).expect("just looked"))
}
fn slot(vm: &mut Vm, c: &Call) -> Res<Value> {
    let at = c.data as usize;
    let id = this_entry(vm, c)?.workers.get(at).copied().flatten();
    Ok(worker_or_null(vm, id))
}
fn manager(vm: &mut Vm, c: &Call) -> Res<Value> {
    let id = this_entry(vm, c)?.id;
    if let Some(o) = home(vm).managers.iter().find(|p| p.0 == id) {
        return Ok(o.1.into());
    }
    let o = new_object(vm, &cookies::MANAGER, cookies::Manager(id));
    home(vm).managers.push((id, o));
    Ok(o.into())
}
/// The object of the running window for a registration that there is.
pub fn registration(vm: &mut Vm, id: u32) -> Option<Obj> {
    if let Some(o) = home(vm).entries.iter().find(|w| w.0 == id) {
        return Some(o.1);
    }
    let r = registry(page(vm)).get(id)?;
    let made = Entry {
        id,
        scope: r.scope.clone(),
        via: r.via,
        workers: [r.installing, r.waiting, r.active],
    };
    let o = new_object(vm, &REGISTRATION, made);
    home(vm).entries.push((id, o));
    page(vm).charge(300);
    Some(o)
}
fn registration_or_undefined(vm: &mut Vm, id: Option<u32>) -> Value {
    let o = id.and_then(|id| registration(vm, id));
    o.map_or(Value::UNDEFINED, Value::from)
}
fn in_entries(vm: &mut Vm, id: u32, mut run: impl FnMut(&mut Vm, Obj)) {
    in_homes(vm, |vm| {
        let found = home(vm).entries.iter().find(|w| w.0 == id).map(|w| w.1);
        if let Some(o) = found {
            run(vm, o);
        }
    });
}
/// A registration has another worker in one of its places.
pub fn set_slot(vm: &mut Vm, id: u32, slot: Slot, to: Option<u32>) {
    if let Some(r) = registry(page(vm)).get(id) {
        *r.slot(slot) = to;
    }
    let at = SLOTS.iter().position(|s| *s == slot).unwrap_or(0);
    in_entries(vm, id, |vm, o| {
        let to = to.map_or(Value::NULL, Value::from_u32);
        let job = vm.new_array(vec![o.into(), Value::from_usize(at), to]);
        let tell = |vm: &mut Vm, job: Value| {
            let v = vm.collect(job)?;
            let at = vm.to_uint32(v[1])? as usize;
            let to = v[2].as_num().map(|n| n as u32);
            if let Some(e) = vm.host_data_mut::<Entry>(v[0]) {
                e.workers[at.min(2)] = to;
            }
            Ok(())
        };
        task::queue(vm, tell, job.into());
    });
}
/// Tells that a registration tries a new worker.
pub fn found(vm: &mut Vm, id: u32) {
    in_entries(vm, id, |vm, o| {
        task::queue(vm, |vm, o| fire_at(vm, o, "updatefound"), o.into());
    });
}
fn fire_at(vm: &mut Vm, o: Value, kind: &str) -> Res<()> {
    let ours = crate::rest::takes_turn(vm);
    match o.as_object() {
        Some(o) => crate::rest::opened(vm, ours, |vm| {
            fire(vm, Target::Obj(o), kind, QUIET).map(|_| ())
        }),
        None => Ok(()),
    }
}
/// Has something done for a registration, and gives the promise of it.
fn wish(vm: &mut Vm, key: &str, scope: &str, kind: Kind) -> Value {
    let promise = vm.new_promise();
    vm.root(promise.into());
    let r = vm.realm();
    let from = page(vm).document;
    let from = from.map_or(String::new(), |d| crate::windows::spoken_of(page(vm), d));
    let job = Job {
        kind,
        from,
        waiting: vec![(r, promise)],
    };
    jobs::add(vm, key, scope, job);
    promise.into()
}
fn update(vm: &mut Vm, c: &Call) -> Res<Value> {
    let id = this_entry(vm, c)?.id;
    let r = vm.realm();
    let own = super::version_at(page(vm), r);
    let all = registry(page(vm));
    // A worker that is not there yet cannot be followed by another one.
    let is_early = own
        .and_then(|v| all.see(v))
        .is_some_and(|v| v.state <= State::Installing);
    let found = all.get(id).filter(|r| r.newest().is_some());
    let found = found.map(|r| (r.key.clone(), r.scope.clone()));
    match found.filter(|_| !is_early) {
        Some((key, scope)) => Ok(wish(vm, &key, &scope, Kind::Update)),
        None => {
            let message = "There is no worker to be updated.";
            Err(dom_error(vm, "InvalidStateError", message))
        }
    }
}

pub static PRELOAD: Interface = Interface {
    name: "NavigationPreloadManager",
    methods: &[
        op("enable", 0, |vm, c| preload(vm, c, |r, _| r.preload = true)),
        op("disable", 0, |vm, c| {
            preload(vm, c, |r, _| r.preload = false)
        }),
        op("setHeaderValue", 1, |vm, c| {
            promised(vm, |vm| {
                need(vm, c, 1)?;
                let v = c.arg(vm, 0);
                let s = crate::fetch::headers::byte_string(vm, v)?;
                if !crate::fetch::headers::is_value(&s) {
                    return Err(vm.type_error("The value cannot be sent as a header."));
                }
                preload(vm, c, |r, s| s.clone_into(&mut r.preload_header))
            })
        }),
        op("getState", 0, |vm, c| {
            promised(vm, |vm| {
                let id = this_preload(vm, c)?;
                let r = registry(page(vm)).get(id);
                let (on, header) = r.map_or((false, "true".into()), |r| {
                    (r.preload, r.preload_header.clone())
                });
                let header = vm.new_str(&header);
                vm.root(header);
                let members = [("enabled", Value::bool(on)), ("headerValue", header)];
                let state = conv::dict(vm, &members);
                Ok(resolved(vm, state.into()).into())
            })
        }),
    ],
    ..INTERFACE
};
fn this_preload(vm: &mut Vm, c: &Call) -> Res<u32> {
    match vm.host_data::<Preload>(c.this) {
        Some(p) => Ok(p.0),
        None => illegal_this(vm),
    }
}
/// Changes what a registration says of loading ahead. That is all that comes of
/// it: a page does without, and a worker finds nothing in `preloadResponse`.
fn preload(vm: &mut Vm, c: &Call, set: fn(&mut registry::Registration, &str)) -> Res<Value> {
    promised(vm, |vm| {
        let id = this_preload(vm, c)?;
        let v = c.arg(vm, 0);
        let given = match v.is_undefined() {
            true => String::new(),
            false => vm.to_text(v)?.to_string(),
        };
        let found = registry(page(vm)).get(id).filter(|r| r.active.is_some());
        let Some(r) = found else {
            let message = "There is no active worker.";
            return Err(dom_error(vm, "InvalidStateError", message));
        };
        set(r, &given);
        let key = r.key.clone();
        registry::save(vm, &key);
        Ok(resolved(vm, Value::UNDEFINED).into())
    })
}

// ---- navigator.serviceWorker ----

pub static CONTAINER: Interface = Interface {
    name: "ServiceWorkerContainer",
    parent: Some(&EVENT_TARGET),
    attrs: &[
        ro("controller", |vm, c| {
            this_single(vm, c, &CONTAINER)?;
            let r = vm.realm();
            let by = server_of(page(vm), r);
            Ok(worker_or_null(vm, by))
        }),
        ro("ready", |vm, c| {
            promised(vm, |vm| {
                this_single(vm, c, &CONTAINER)?;
                if let Some(o) = home(vm).ready {
                    return Ok(o.into());
                }
                let o = vm.new_promise();
                home(vm).ready = Some(o);
                be_ready(vm);
                Ok(o.into())
            })
        }),
        on("oncontrollerchange"),
        rw("onmessage", handler::get, |vm, c| {
            let v = handler::set(vm, c)?;
            clients::start(vm);
            Ok(v)
        }),
        on("onmessageerror"),
    ],
    methods: &[
        op("register", 1, |vm, c| {
            promised(vm, |vm| at_home(vm, c, |vm| register(vm, c)))
        }),
        op("getRegistration", 0, |vm, c| {
            promised(vm, |vm| {
                at_home(vm, c, |vm| {
                    this_single(vm, c, &CONTAINER)?;
                    let key = own_key(vm)?;
                    let v = c.arg(vm, 0);
                    let address = match v.is_undefined() {
                        true => String::new(),
                        false => conv::usv(vm, v)?.to_str(),
                    };
                    let Some(url) = resolve(vm, &address, None) else {
                        return crate::url_class::refuse(vm);
                    };
                    if url.origin() != crate::handler::page_origin(vm) {
                        let message = "The address is of another site.";
                        return Err(dom_error(vm, "SecurityError", message));
                    }
                    let id = registry(page(vm)).matching(&key, &url.href()).map(|r| r.id);
                    let v = registration_or_undefined(vm, id);
                    Ok(found_later(vm, v))
                })
            })
        }),
        op("getRegistrations", 0, |vm, c| {
            promised(vm, |vm| {
                this_single(vm, c, &CONTAINER)?;
                let key = own_key(vm)?;
                let all = registry(page(vm)).all.iter();
                let own = all.filter(|r| !r.gone && r.key == key).map(|r| r.id);
                let own: Vec<u32> = own.collect();
                let own = own.into_iter().filter_map(|id| registration(vm, id));
                let own = own.map(Value::from).collect();
                let list = conv::frozen(vm, own)?;
                vm.root(list);
                Ok(found_later(vm, list))
            })
        }),
        op("startMessages", 0, |vm, c| {
            this_single(vm, c, &CONTAINER)?;
            clients::start(vm);
            Ok(Value::UNDEFINED)
        }),
    ],
    ..INTERFACE
};
/// A promise that is kept by a task, as with what has to be looked up. Pages
/// count on what comes meanwhile, such as the rest of themselves.
fn found_later(vm: &mut Vm, v: Value) -> Value {
    vm.root(v);
    let promise = vm.new_promise();
    let job = vm.new_array(vec![promise.into(), v]);
    let keep = |vm: &mut Vm, job: Value| {
        let all = vm.collect(job)?;
        if let Some(p) = all[0].as_object() {
            vm.resolve_promise(p, all[1]);
        }
        Ok(())
    };
    task::queue(vm, keep, job.into());
    promise.into()
}
/// Does something as the window that an object is from. A script may call what
/// another window of its site has lent it, and the addresses it gives are meant
/// from there.
fn at_home(vm: &mut Vm, c: &Call, run: impl FnOnce(&mut Vm) -> Res<Value>) -> Res<Value> {
    let r = c.this.as_object().map(|o| vm.realm_of(o));
    match r.filter(|&r| r != vm.realm() && vm.has_realm(r)) {
        Some(r) => vm.in_realm(r, run),
        None => run(vm),
    }
}
/// Under which name the running window keeps things. One in a sandbox has
/// nothing here at all.
fn check_live(vm: &mut Vm) -> Res<()> {
    let r = vm.realm();
    if crate::frame::is_live(page(vm), r) {
        return Ok(());
    }
    Err(dom_error(vm, "InvalidStateError", "The window is gone."))
}
fn own_key(vm: &mut Vm) -> Res<String> {
    let r = vm.realm();
    let key = key_of(page(vm), r);
    let Some(key) = key.filter(|_| !matches!(page(vm).origin, Origin::Opaque(_))) else {
        let message = "This page cannot have service workers.";
        return Err(dom_error(vm, "SecurityError", message));
    };
    registry::know(vm, &key);
    Ok(key)
}
pub fn resolve(vm: &mut Vm, address: &str, base: Option<&Url>) -> Option<Url> {
    let mut url = match base {
        Some(base) => Url::parse(address, Some(base)),
        None => {
            let doc = page(vm).doc();
            let base = crate::document::base_url(vm, doc);
            let base = Url::parse(&base, None);
            Url::parse(address, base.as_ref())
        }
    }?;
    url.fragment = None;
    Some(url)
}
fn register(vm: &mut Vm, c: &Call) -> Res<Value> {
    this_single(vm, c, &CONTAINER)?;
    check_live(vm)?;
    need(vm, c, 1)?;
    let v = c.arg(vm, 0);
    let sink = "ServiceWorkerContainer register";
    let g = vm.global.into();
    let address = comply_as(vm, g, v, Trusted::Address, sink)?.well_formed();
    let d = c.arg(vm, 1);
    let scope = match conv::member(vm, d, "scope")? {
        Some(v) => Some(conv::usv(vm, v)?.to_str()),
        None => None,
    };
    let kind = conv::member(vm, d, "type")?;
    let module = one_of(vm, kind, &[("classic", false), ("module", true)])?;
    let via = conv::member(vm, d, "updateViaCache")?;
    let via = one_of(vm, via, VIAS)?;
    let key = own_key(vm)?;
    let Some(url) = resolve(vm, &address.to_str(), None) else {
        return crate::url_class::refuse(vm);
    };
    check_address(vm, &url)?;
    let scope = scope.as_deref();
    let scope = match scope {
        Some(s) => resolve(vm, s, None),
        None => resolve(vm, "./", Some(&url)),
    };
    let Some(scope) = scope else {
        return crate::url_class::refuse(vm);
    };
    check_address(vm, &scope)?;
    let own = crate::handler::page_origin(vm);
    if url.origin() != own || scope.origin() != own {
        let message = "The worker and its scope have to be of the page's own site.";
        return Err(dom_error(vm, "SecurityError", message));
    }
    let url = url.href();
    if !csp::may_use_here(vm, csp::What::Worker, &url) {
        let message = "The page's own rules do not allow this worker.";
        return Err(dom_error(vm, "SecurityError", message));
    }
    let kind = Kind::Register { url, module, via };
    Ok(wish(vm, &key, &scope.href(), kind))
}
fn one_of<T: Copy>(vm: &mut Vm, v: Option<Value>, all: &[(&str, T)]) -> Res<T> {
    let Some(v) = v else { return Ok(all[0].1) };
    let s = vm.to_text(v)?.to_string();
    match all.iter().find(|a| a.0 == s) {
        Some(a) => Ok(a.1),
        None => Err(vm.type_error(&format!("'{s}' is not one of the values that are allowed."))),
    }
}
/// Throws for an address that no worker can have or serve. A server may take a
/// slash that is written in another way for one, and then the folder would not
/// be the one it seems.
fn check_address(vm: &mut Vm, url: &Url) -> Res<()> {
    if !matches!(&*url.scheme, "http" | "https") {
        return Err(vm.type_error("Only addresses of the web can have service workers."));
    }
    let path = url.pathname().to_ascii_lowercase();
    if path.contains("%2f") || path.contains("%5c") {
        return Err(vm.type_error("The address holds a hidden slash."));
    }
    Ok(())
}

/// What came of something that a page has wished for.
pub enum Outcome {
    Registration(u32),
    Bool(bool),
    Error(&'static str, String),
}
/// Settles a promise of a window, in a while.
pub fn settle(vm: &mut Vm, r: RealmId, promise: Obj, what: &Outcome) {
    if !vm.has_realm(r) || !crate::frame::is_live(page(vm), r) {
        // Another window may wait for what this one was promised, which is all
        // that is left of it. Nobody else is to hear of it.
        crate::streams::mark_handled(vm, promise);
        let tell = |vm: &mut Vm, promise: Value| {
            let e = dom_error(vm, "InvalidStateError", "The window is gone.");
            vm.root(e.value());
            if let Some(p) = promise.as_object() {
                vm.reject_promise(p, e.value());
            }
            Ok(())
        };
        return task::queue_in(vm, crate::windows::MAIN, tell, promise.into());
    }
    vm.in_realm(r, |vm| {
        let mut job = vec![promise.into()];
        match what {
            Outcome::Registration(id) => {
                // It has its workers from now on, and hears what becomes of them.
                registration(vm, *id);
                job.push(Value::from_u32(*id));
            }
            Outcome::Bool(b) => job.push(Value::bool(*b)),
            Outcome::Error(name, why) => {
                for s in [*name, why] {
                    let s = vm.new_str(s);
                    job.push(vm.root(s));
                }
            }
        }
        let job = vm.new_array(job);
        task::queue(vm, settle_now, job.into());
    });
}
fn settle_now(vm: &mut Vm, job: Value) -> Res<()> {
    let v = vm.collect(job)?;
    let Some(promise) = v[0].as_object() else {
        return Ok(());
    };
    if let Some(&why) = v.get(2) {
        let (name, why) = (vm.to_text(v[1])?.to_string(), vm.to_text(why)?.to_string());
        let e = match &*name {
            "TypeError" => vm.type_error(&why),
            _ => dom_error(vm, &name, &why),
        };
        vm.root(e.value());
        vm.reject_promise(promise, e.value());
        return Ok(());
    }
    let v = match v[1].as_num() {
        Some(id) => registration_or_undefined(vm, Some(id as u32)),
        None => v[1],
    };
    vm.resolve_promise(promise, v);
    Ok(())
}

/// Settles `ready` of the running window if the page has a worker.
fn be_ready(vm: &mut Vm) {
    let Some(promise) = home(vm).ready.filter(|&p| is_pending(vm, p)) else {
        return;
    };
    let r = vm.realm();
    let p = page(vm);
    let at = key_of(p, r).zip(registry::client(p, r).map(|c| c.url.clone()));
    let found = at.and_then(|(key, url)| {
        let r = registry(p).matching(&key, &url)?;
        r.active.is_some().then_some(r.id)
    });
    if let Some(id) = found {
        settle(vm, r, promise, &Outcome::Registration(id));
    }
}
/// A registration has an active worker, which some may have waited for.
pub fn tell_ready(vm: &mut Vm, _of: u32) {
    in_homes(vm, be_ready);
}
/// Another worker serves a window from now on.
pub fn other_controller(vm: &mut Vm, r: RealmId) {
    if !vm.has_realm(r) {
        return;
    }
    vm.in_realm(r, |vm| {
        if let Some(o) = asked_for(vm, &CONTAINER) {
            let tell = |vm: &mut Vm, o| fire_at(vm, o, "controllerchange");
            task::queue(vm, tell, o.into());
        }
    });
}
/// Whether the running window can have any of this.
fn navigator_member() -> Attr {
    ro("serviceWorker", |vm, c| {
        crate::location::this_navigator(vm, c)?;
        own_key(vm)?;
        Ok(the_one(vm, &CONTAINER).into())
    })
}
pub fn install(vm: &mut Vm) {
    for i in [&SERVICE_WORKER, &REGISTRATION, &CONTAINER, &PRELOAD] {
        crate::idl::install(vm, i);
    }
    // Other workers know nothing of cookies.
    if !crate::workers::is_worker(vm) || crate::workers::is_service(vm) {
        crate::idl::install(vm, &cookies::MANAGER);
        let proto = crate::idl::install(vm, &REGISTRATION);
        members(vm, proto, &[ro("cookies", manager)], &[]);
    }
    let of = crate::location::navigator(vm);
    let nav = crate::idl::install(vm, of);
    members(vm, nav, &[navigator_member()], &[]);
}
/// Whether a page has asked for anything here.
pub fn is_used(p: &Page) -> bool {
    p.part_ref::<Home>().is_some()
}
