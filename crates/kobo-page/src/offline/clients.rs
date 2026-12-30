//! `clients`: the windows and workers of its site, as a service worker sees
//! them.

use super::objects::{self, home, CONTAINER};
use super::registry::{self, key_at, registry, Sort, State};
use crate::cloning::{write, Message};
use crate::conv;
use crate::error::dom_error;
use crate::idl::{
    illegal_this, need, new_object, op, promised, ro, this_single, Interface, INTERFACE,
};
use crate::kept::the_one;
use crate::page::{page, Page};
use crate::streams::resolved;
use crate::task;
use kobo_dom::NodeId;
use kobo_js::{Call, Marker, Obj, RealmId, Res, Value, Vm};

/// A client as it was when a worker asked for it.
#[derive(Clone)]
pub struct Seen {
    pub id: String,
    pub url: String,
    pub sort: Sort,
    frame: &'static str,
    is_visible: bool,
    is_focused: bool,
}
crate::idl::plain_data!(Seen);
/// Something that a worker sends to a client.
pub struct Letter {
    /// `None` while nobody but the request for it is there.
    pub to: Option<RealmId>,
    from: u32,
    pub message: Message,
}
/// So many wait for a client. One that never listens gets no more.
const MOST: usize = 1000;

pub static CLIENT: Interface = Interface {
    name: "Client",
    attrs: &[
        ro("url", |vm, c| {
            let url = this(vm, c)?.url;
            Ok(vm.new_str(&url))
        }),
        ro("id", |vm, c| {
            let id = this(vm, c)?.id;
            Ok(vm.new_str(&id))
        }),
        ro("type", |vm, c| {
            let sort = this(vm, c)?.sort;
            Ok(vm.new_str(word(sort)))
        }),
        ro("frameType", |vm, c| {
            let frame = this(vm, c)?.frame;
            Ok(vm.new_str(frame))
        }),
    ],
    methods: &[op("postMessage", 1, post)],
    ..INTERFACE
};
pub static WINDOW_CLIENT: Interface = Interface {
    name: "WindowClient",
    parent: Some(&CLIENT),
    attrs: &[
        ro("visibilityState", |vm, c| {
            let word = match this(vm, c)?.is_visible {
                true => "visible",
                false => "hidden",
            };
            Ok(vm.new_str(word))
        }),
        ro("focused", |vm, c| Ok(Value::bool(this(vm, c)?.is_focused))),
    ],
    methods: &[
        op("focus", 0, |vm, c| {
            promised(vm, |vm| {
                this(vm, c)?;
                Err(not_touched(vm))
            })
        }),
        op("navigate", 1, |vm, c| {
            promised(vm, |vm| {
                let id = this(vm, c)?.id;
                need(vm, c, 1)?;
                let v = c.arg(vm, 0);
                let address = conv::usv(vm, v)?;
                let url = goal(vm, &address.to_str())?;
                navigate(vm, &id, &url)
            })
        }),
    ],
    ..INTERFACE
};
pub static CLIENTS: Interface = Interface {
    name: "Clients",
    methods: &[
        op("get", 1, |vm, c| {
            promised(vm, |vm| {
                this_single(vm, c, &CLIENTS)?;
                need(vm, c, 1)?;
                let id = c.arg(vm, 0);
                let id = vm.to_text(id)?.to_string();
                let all = own(vm);
                let found = all.into_iter().find(|s| s.id == id);
                let found = found.or_else(|| announced(vm, &id));
                let v = found.map_or(Value::UNDEFINED, |s| object(vm, s).into());
                Ok(resolved(vm, v).into())
            })
        }),
        op("matchAll", 0, |vm, c| {
            promised(vm, |vm| {
                this_single(vm, c, &CLIENTS)?;
                match_all(vm, c)
            })
        }),
        op("openWindow", 1, |vm, c| {
            promised(vm, |vm| {
                this_single(vm, c, &CLIENTS)?;
                need(vm, c, 1)?;
                let v = c.arg(vm, 0);
                let address = conv::usv(vm, v)?;
                goal(vm, &address.to_str())?;
                Err(not_touched(vm))
            })
        }),
        op("claim", 0, |vm, c| {
            promised(vm, |vm| {
                this_single(vm, c, &CLIENTS)?;
                claim(vm)
            })
        }),
    ],
    ..INTERFACE
};
fn not_touched(vm: &mut Vm) -> kobo_js::Throw {
    let message = "Only a touch of the reader allows this.";
    dom_error(vm, "InvalidAccessError", message)
}
/// The address of a page that a worker wants to see in a window.
fn goal(vm: &mut Vm, address: &str) -> Res<String> {
    let base = crate::windows::address(vm);
    let url = crate::url::resolve(&base, address);
    match url.filter(|u| u.starts_with("http:") || u.starts_with("https:")) {
        Some(url) => Ok(url),
        None => Err(vm.type_error("The text is not the address of a page.")),
    }
}
/// A page on its way that a worker has sent there.
pub struct Travel {
    /// `None` for the window in front.
    frame: Option<NodeId>,
    pub worker: RealmId,
    key: String,
    promise: Obj,
}
impl Travel {
    pub fn trace(&self, m: &mut Marker) {
        m.object(self.promise);
    }
}
/// Leads a client elsewhere, as a script in it could do itself. Only the worker
/// that serves it may do so.
fn navigate(vm: &mut Vm, id: &str, url: &str) -> Res<Value> {
    let r = vm.realm();
    let p = page(vm);
    let own = super::version_at(p, r);
    let key = key_at(p, r).map(String::from).unwrap_or_default();
    let all = registry(p);
    let found = all.clients.iter().find(|c| c.id == id);
    let found = found.filter(|c| c.by.is_some() && c.by == own && c.sort == Sort::Window);
    let Some(to) = found.map(|c| c.realm).filter(|_| all.travels.len() < MOST) else {
        return Err(vm.type_error("The page is not one that this worker serves."));
    };
    let promise = vm.new_promise();
    vm.root(promise.into());
    let p = page(vm);
    let frame = crate::frame::frame_at(p, to);
    let is_here = { registry::address(p, to) }.is_some_and(|here| {
        let plain = |u: &str| u.split('#').next().unwrap_or("").to_string();
        url.contains('#') && plain(&here) == plain(url)
    });
    registry(p).travels.push(Travel {
        frame,
        worker: r,
        key,
        promise,
    });
    vm.in_realm(to, |vm| crate::location::navigate(vm, url, false, to))?;
    if is_here {
        arrived(vm, frame, Some(to));
    }
    Ok(promise.into())
}
/// A window has its next page, or did not get one. Whoever has sent it there is
/// told, but not of a page of another site.
pub fn arrived(vm: &mut Vm, frame: Option<NodeId>, came: Option<RealmId>) {
    let Some(all) = registry::known(page(vm)).filter(|a| !a.travels.is_empty()) else {
        return;
    };
    let mut done = Vec::new();
    for (at, t) in all.travels.iter().enumerate() {
        if t.frame == frame {
            done.push((at, t.worker, t.key.clone(), t.promise));
        }
    }
    for &(at, ..) in done.iter().rev() {
        registry(page(vm)).travels.remove(at);
    }
    for (_, r, key, promise) in done {
        vm.root(promise.into());
        let seen = came.and_then(|c| {
            let p = page(vm);
            let is_own = registry::key_of(p, c).as_deref() == Some(&*key);
            is_own.then(|| seen(p, c)).flatten()
        });
        vm.in_realm(r, |vm| match came {
            Some(_) => {
                let v = seen.map_or(Value::NULL, |s| object(vm, s).into());
                vm.root(v);
                vm.resolve_promise(promise, v);
            }
            None => {
                let e = vm.type_error("The page could not be loaded.").value();
                vm.root(e);
                vm.reject_promise(promise, e);
            }
        });
    }
}
pub fn is_one(vm: &mut Vm, v: Value) -> bool {
    vm.host_data::<Seen>(v).is_some()
}
fn word(sort: Sort) -> &'static str {
    match sort {
        Sort::Window => "window",
        Sort::Worker => "worker",
        Sort::Shared => "sharedworker",
    }
}
fn this(vm: &mut Vm, c: &Call) -> Res<Seen> {
    match vm.host_data::<Seen>(c.this) {
        Some(s) => Ok(s.clone()),
        None => illegal_this(vm),
    }
}
pub fn object(vm: &mut Vm, seen: Seen) -> Obj {
    let of = match seen.sort {
        Sort::Window => &WINDOW_CLIENT,
        _ => &CLIENT,
    };
    new_object(vm, of, seen)
}
/// How a window or worker looks now.
pub fn seen(p: &mut Page, r: RealmId) -> Option<Seen> {
    let c = registry::client(p, r)?;
    let (id, url, sort) = (c.id.clone(), c.url.clone(), c.sort);
    let is_window = sort == Sort::Window;
    Some(Seen {
        id,
        url,
        sort,
        frame: match is_window {
            true => crate::frame::place_of(p, r),
            false => "none",
        },
        is_visible: is_window,
        is_focused: is_window && crate::focus::windows::is_on(p, crate::frame::frame_at(p, r)),
    })
}
/// One whose page or script is still on its way.
fn announced(vm: &mut Vm, id: &str) -> Option<Seen> {
    let r = vm.realm();
    let p = page(vm);
    let key = key_at(p, r)?.to_string();
    let all = registry(p);
    let a = { all.reserved.values() }.chain(all.named.values());
    let a = { a }.find(|a| a.id == id && a.key == key)?;
    Some(Seen {
        id: a.id.clone(),
        url: a.url.clone(),
        sort: a.sort,
        frame: match a.sort {
            Sort::Window => "nested",
            _ => "none",
        },
        is_visible: a.sort == Sort::Window,
        is_focused: false,
    })
}
/// The clients of the running worker's site, the one with the focus first.
fn own(vm: &mut Vm) -> Vec<Seen> {
    let r = vm.realm();
    let p = page(vm);
    let Some(key) = key_at(p, r).map(String::from) else {
        return Vec::new();
    };
    let all = registry::all_clients(p, &key);
    let mut all: Vec<Seen> = all.into_iter().filter_map(|r| seen(p, r)).collect();
    all.sort_by_key(|s| !s.is_focused);
    all
}
fn match_all(vm: &mut Vm, c: &Call) -> Res<Value> {
    let d = c.arg(vm, 0);
    let all_of_them = conv::member_bool(vm, d, "includeUncontrolled", false)?;
    let kind = match conv::member(vm, d, "type")? {
        Some(v) => vm.to_text(v)?.to_string(),
        None => "window".into(),
    };
    if !matches!(&*kind, "window" | "worker" | "sharedworker" | "all") {
        return Err(vm.type_error("There is no such type of client."));
    }
    let r = vm.realm();
    let version = super::version_at(page(vm), r);
    let all = own(vm);
    let mut out = Vec::new();
    for s in all {
        let by = { registry(page(vm)).clients.iter() }.find(|c| c.id == s.id);
        let is_own = by.is_some_and(|c| c.by.is_some() && c.by == version);
        if (all_of_them || is_own) && (kind == "all" || kind == word(s.sort)) {
            out.push(object(vm, s).into());
        }
    }
    let list = conv::frozen(vm, out)?;
    vm.root(list);
    Ok(resolved(vm, list).into())
}
/// The worker takes over all pages in its scope at once, and not only those
/// that are opened from now on.
fn claim(vm: &mut Vm) -> Res<Value> {
    let r = vm.realm();
    let p = page(vm);
    let found = super::version_at(p, r).and_then(|v| {
        let v = registry(p).see(v)?;
        Some((v.id, v.of, v.state))
    });
    let is_active = |s| matches!(s, State::Activating | State::Activated);
    let Some((version, of, _)) = found.filter(|f| is_active(f.2)) else {
        let message = "Only an active worker can take over pages.";
        return Err(dom_error(vm, "InvalidStateError", message));
    };
    let key = key_at(p, r).map(String::from).unwrap_or_default();
    let all = registry::all_clients(p, &key);
    let mut taken = Vec::new();
    let mut left = Vec::new();
    for r in all {
        // What was made by a page out of nothing belongs with that page.
        let Some(url) = registry::served_as(p, r) else {
            continue;
        };
        let all = registry(p);
        if all.matching(&key, &url).map(|r| r.id) != Some(of) {
            continue;
        }
        if let Some(c) = all.clients.iter_mut().find(|c| c.realm == r) {
            if c.by != Some(version) {
                left.extend(c.by);
                c.by = Some(version);
                taken.push(r);
            }
        }
    }
    for v in left {
        if let Some(of) = registry(p).see(v).map(|v| v.of) {
            super::jobs::look_again(p, of);
        }
    }
    for r in taken {
        objects::other_controller(vm, r);
    }
    Ok(resolved(vm, Value::UNDEFINED).into())
}

// ---- Messages to clients ----

fn post(vm: &mut Vm, c: &Call) -> Res<Value> {
    let to = this(vm, c)?.id;
    need(vm, c, 1)?;
    let transfer = crate::messaging::transfer_of(vm, c)?;
    let v = c.arg(vm, 0);
    let message = write(vm, v, &transfer)?;
    let r = vm.realm();
    let p = page(vm);
    let Some(from) = super::version_at(p, r) else {
        return Ok(Value::UNDEFINED);
    };
    let all = registry(p);
    let found = all.clients.iter().find(|c| c.id == to).map(|c| c.realm);
    let id = all.next();
    let coming = all.reserved.values_mut().chain(all.named.values_mut());
    let coming = coming.filter(|_| found.is_none());
    let coming = { coming }.find(|r| r.id == to);
    if all.letters.len() >= MOST || found.is_none() && coming.is_none() {
        return Ok(Value::UNDEFINED);
    }
    if let Some(r) = coming {
        r.letters.push(id);
    }
    let size = message.weigh();
    let letter = Letter {
        to: found,
        from,
        message,
    };
    all.letters.insert(id, letter);
    p.charge(200 + size);
    if let Some(to) = found {
        bring(vm, to, id);
    }
    Ok(Value::UNDEFINED)
}
/// Has a client hear of what was sent to it.
pub fn bring(vm: &mut Vm, to: RealmId, letter: u32) {
    task::queue_in(vm, to, hear, Value::from_u32(letter));
}
fn hear(vm: &mut Vm, id: Value) -> Res<()> {
    let ours = crate::rest::takes_turn(vm);
    let n = vm.to_uint32(id)?;
    // One that is still being read may not have said yet that it listens.
    if !home(vm).started && super::is_window(vm) && page(vm).ready_state == "loading" {
        home(vm).letters.push(n);
        return Ok(());
    }
    let Some(mut l) = registry(page(vm)).letters.remove(&n) else {
        return Ok(());
    };
    let source = objects::worker(vm, l.from);
    let to = the_one(vm, &CONTAINER);
    let origin = crate::handler::page_origin(vm);
    crate::rest::opened(vm, ours, |vm| {
        crate::messaging::send(vm, to, &mut l.message, &origin, source.into())
    })
}
/// Messages are heard from now on, with those that came before.
pub fn start(vm: &mut Vm) {
    let h = home(vm);
    h.started = true;
    for n in std::mem::take(&mut h.letters) {
        task::queue(vm, hear, Value::from_u32(n));
    }
}
/// The document of the running window was read to its end.
pub fn page_is_read(vm: &mut Vm) {
    if objects::is_used(page(vm)) {
        start(vm);
    }
}
