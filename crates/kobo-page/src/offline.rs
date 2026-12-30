//! What lets a site work without the network: `caches`, and service workers.
//!
//! All of it is behind the feature `offline`. Without that nothing here is
//! built and a page finds none of these names.
//!
//! A service worker runs like any other worker, on the page's own thread, and
//! there is one of it for each page that is open. What it was installed with is
//! kept by the program around the page, in the same way as databases, so that
//! the next page finds it. Two pages of a site that are open at once each run
//! their own copy: they do not see each other as clients, a message does not
//! get from one to the other, and of what both change about a registration or a
//! cache the last word counts.
//!
//! The page in front always comes from the network. Its frames, and all that it
//! asks for itself, go to the worker first.

pub mod cache;
pub mod clients;
pub mod cookies;
pub mod events;
pub mod jobs;
pub mod objects;
pub mod registry;
pub mod router;
pub mod serving;
pub mod shelf;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod worker_tests;

use crate::error::dom_error;
use crate::handler::on;
use crate::idl::{members, op, ro, Attr, Method};
use crate::kept::the_one;
use crate::page::{page, Page};
use crate::windows::MAIN;
use kobo_dom::Text;
use kobo_js::{RealmId, Res, Value, Vm};

/// The interfaces from here that workers have as well as windows.
pub static NAMES: &[&str] = &[
    "Cache",
    "CacheStorage",
    "NavigationPreloadManager",
    "ServiceWorker",
    "ServiceWorkerContainer",
    "ServiceWorkerRegistration",
];

/// Those that only service workers have.
pub static SERVICE_NAMES: &[&str] = &[
    "Client",
    "Clients",
    "CookieStore",
    "CookieStoreManager",
    "ExtendableCookieChangeEvent",
    "ExtendableEvent",
    "ExtendableMessageEvent",
    "FetchEvent",
    "InstallEvent",
    "ServiceWorkerGlobalScope",
    "WindowClient",
];

/// Whether something is kept under a name that is for what is here, which no
/// page may use for a database.
pub fn is_kept_as(name: &Text) -> bool {
    shelf::PREFIX
        .bytes()
        .enumerate()
        .all(|(i, b)| i < name.len() && name.at(i) == u16::from(b))
}
/// Under which name the running window or worker keeps things. A frame of
/// another site has one of its own for each site it stands in.
pub fn origin(vm: &mut Vm) -> Res<String> {
    let origin = match crate::handler::page_origin(vm) {
        o if o == "null" => {
            let message = "This page cannot keep anything.";
            return Err(dom_error(vm, "SecurityError", message));
        }
        o => o,
    };
    let r = vm.realm();
    Ok(crate::asker::kept_for(page(vm), r, origin))
}
/// Fills a window or a worker with what belongs here.
pub fn install(vm: &mut Vm) {
    if !crate::window::is_secure(vm) || !registry::stands_safe(vm) {
        return;
    }
    cache::install(vm);
    objects::install(vm);
}
fn is_window(vm: &mut Vm) -> bool {
    !crate::workers::is_worker(vm)
}
/// Takes away the caches and the service workers of a site.
pub fn forget_site(vm: &mut Vm, key: &str) {
    for c in shelf::all(vm, key) {
        let name = shelf::name(&c);
        shelf::delete(vm, key, &name);
    }
    registry::know(vm, key);
    jobs::unregister_all(vm, key);
}
/// The service worker that runs in a realm, if one does.
pub fn version_at(p: &Page, r: RealmId) -> Option<u32> {
    registry::known(p)?.running.get(&r).copied()
}
/// The program that keeps things for the page is there. The page may have a
/// service worker from before, which has to be known before it asks for
/// anything.
pub fn begin(vm: &mut Vm) {
    let p = page(vm);
    let url = p.dom.document(p.main_doc());
    let url = url.map_or(String::new(), |d| d.url.clone());
    registry::know_for(vm, None, &url);
    for of in registry::waiting(page(vm)) {
        jobs::look_again(page(vm), of);
    }
    registry::came(vm, MAIN, None);
    jobs::check_age(vm, MAIN);
}
/// Passes on what has come for service workers since the last time.
pub fn look(vm: &mut Vm) {
    let has_news = page(vm).wire.borrow().has_caught();
    if has_news {
        serving::look(vm);
    }
}

// ---- What a service worker finds in its realm ----

static ATTRS: &[Attr] = &[
    ro("clients", |vm, _| Ok(the_one(vm, &clients::CLIENTS).into())),
    ro("registration", |vm, _| {
        let r = vm.realm();
        let v = version_at(page(vm), r);
        let of = v
            .and_then(|v| registry::registry(page(vm)).see(v))
            .map(|v| v.of);
        let o = of.and_then(|of| objects::registration(vm, of));
        Ok(o.map_or(Value::NULL, Value::from))
    }),
    ro("serviceWorker", |vm, _| {
        let r = vm.realm();
        let v = version_at(page(vm), r);
        Ok(objects::worker_or_null(vm, v))
    }),
    on("oninstall"),
    on("onactivate"),
    on("onfetch"),
    on("oncookiechange"),
    on("onmessage"),
    on("onmessageerror"),
];
static METHODS: &[Method] = &[op("skipWaiting", 0, |vm, _| {
    let r = vm.realm();
    let p = page(vm);
    let all = registry::registry(p);
    let v = all.running.get(&r).copied();
    if let Some(v) = v.and_then(|v| all.version(v)) {
        v.skips = true;
        let of = v.of;
        jobs::look_again(p, of);
    }
    // It is told when that was done, which takes a turn of the page and, if the
    // worker is told to take over, one of its own.
    let promise = vm.new_promise();
    let of = Value::from_u32(v.unwrap_or_default());
    let job = vm.new_array(vec![promise.into(), Value::from_u32(r.into()), of]);
    let again = |vm: &mut Vm, job: Value| {
        let parts = vm.collect(job)?;
        let r = parts[1].as_num().map_or(MAIN, |r| r as RealmId);
        let v = vm.to_uint32(parts[2])?;
        let promise = parts[0].as_object();
        if promise.is_some_and(|o| events::wait_to_skip(page(vm), v, o)) {
            return Ok(());
        }
        let tell = |vm: &mut Vm, job: Value| {
            if let Some(p) = vm.collect(job)?[0].as_object() {
                vm.resolve_promise(p, Value::UNDEFINED);
            }
            Ok(())
        };
        if vm.has_realm(r) {
            crate::task::queue_in(vm, r, tell, job);
        }
        Ok(())
    };
    crate::task::queue_in(vm, MAIN, again, job.into());
    Ok(promise.into())
})];
/// Fills the realm of a service worker with what only those have.
pub fn install_service(vm: &mut Vm) {
    let own = [
        &clients::CLIENT,
        &clients::WINDOW_CLIENT,
        &clients::CLIENTS,
        &events::EXTENDABLE,
        &events::INSTALL,
        &events::MESSAGE,
        &events::FETCH,
        &events::COOKIES,
    ];
    for i in own {
        crate::idl::install(vm, i);
    }
    crate::cookie_store::install(vm);
    let g = vm.global;
    members(vm, g, ATTRS, METHODS);
}
