//! What lets a site work without the network: `caches`, and service workers.
//!
//! All of it is behind the feature `offline`. Without that nothing here is
//! built and a page finds none of these names.

pub mod cache;
pub mod clients;
pub mod events;
pub mod jobs;
pub mod objects;
pub mod registry;
pub mod serving;
pub mod shelf;
#[cfg(test)]
mod tests;

use crate::error::dom_error;
use crate::handler::on;
use crate::idl::{members, op, ro, Attr, Method};
use crate::kept::the_one;
use crate::page::{page, Page};
use crate::streams::resolved;
use crate::windows::MAIN;
use kobo_dom::Text;
use kobo_js::{RealmId, Res, Value, Vm};

/// The interfaces from here that workers have as well as windows.
pub static NAMES: &[&str] = &["Cache", "CacheStorage"];

/// Those that only service workers have.
pub static SERVICE_NAMES: &[&str] = &[
    "Client",
    "Clients",
    "ExtendableEvent",
    "ExtendableMessageEvent",
    "FetchEvent",
    "NavigationPreloadManager",
    "ServiceWorker",
    "ServiceWorkerGlobalScope",
    "ServiceWorkerRegistration",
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
    if !crate::window::is_secure(vm) {
        return;
    }
    cache::install(vm);
    if is_window(vm) {
        objects::install(vm);
    }
}
fn is_window(vm: &mut Vm) -> bool {
    !crate::workers::is_worker(vm)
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
    registry::came(page(vm), MAIN, None);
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
        let of = v.and_then(|v| registry::registry(page(vm)).see(v)).map(|v| v.of);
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
    Ok(resolved(vm, Value::UNDEFINED).into())
})];
/// Fills the realm of a service worker with what only those have.
pub fn install_service(vm: &mut Vm) {
    let own = [
        &clients::CLIENT,
        &clients::WINDOW_CLIENT,
        &clients::CLIENTS,
        &events::EXTENDABLE,
        &events::MESSAGE,
        &events::FETCH,
        &objects::SERVICE_WORKER,
        &objects::REGISTRATION,
        &objects::PRELOAD,
    ];
    for i in own {
        crate::idl::install(vm, i);
    }
    let g = vm.global;
    members(vm, g, ATTRS, METHODS);
}
