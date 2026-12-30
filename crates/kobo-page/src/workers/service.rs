//! What is different about a service worker: nobody has made it who could end
//! it or hear of its errors, and its scripts are given and not fetched.

use super::{end, fail, has_room, kill, next_id, own_id, remove, Kind, State, Worker, Workers};
use super::{known, page, workers, File};
use crate::net::Head;
use crate::offline::registry::{Import, Script, Sort};
use crate::offline::{jobs, registry};
use crate::page::Page;
use crate::windows::{Origin, MAIN};
use kobo_js::{ModuleId, PromiseState, RealmId, Vm};
use std::rc::Rc;

/// What is to run.
pub struct Service {
    pub version: u32,
    pub url: String,
    pub module: bool,
    /// What its site keeps things under.
    pub key: String,
    pub script: Rc<Script>,
    /// It has not been installed yet, so that it has to run without an error,
    /// and may bring in what it has not had before.
    pub is_new: bool,
}
/// Begins to run a service worker. `None` when there is no room for one more.
pub fn begin_service(vm: &mut Vm, plan: Service) -> Option<u32> {
    if !has_room(vm) || !has_place(vm) {
        page(vm).console.push(format!(
            "There is no room for the service worker {}.",
            plan.url
        ));
        return None;
    }
    let id = next_id(vm);
    let origin = plan.key.split('^').next().unwrap_or("").to_string();
    let origin = Origin::known(origin);
    let mut w = Worker::new(
        id,
        Kind::Service(plan.version),
        MAIN,
        origin.clone(),
        origin,
    );
    w.url.clone_from(&plan.url);
    w.asked_for = plan.url;
    w.module = plan.module;
    w.secure = true;
    // What its script names is fetched when it asks for it, by its own rules.
    w.ruled = true;
    w.is_new = plan.is_new;
    w.source = Some((plan.script.head.clone(), plan.script.body.clone()));
    for f in &plan.script.files {
        let file = File::Here {
            text: f.text.clone(),
            from: f.from.clone(),
            muted: f.muted,
            kind: f.kind.clone(),
        };
        w.files.insert(f.url.clone(), file);
    }
    for url in &plan.script.missing {
        w.files.insert(url.clone(), File::Missing);
    }
    let p = page(vm);
    workers(p).all.push(w);
    p.charge(1000 + plan.script.size());
    Some(id)
}
/// Whether one more service worker can run, for which one is ended that has
/// nothing to do. It can begin again whenever it is needed.
fn has_place(vm: &mut Vm) -> bool {
    let all = workers(page(vm)).all.iter().filter_map(Worker::version);
    let all: Vec<u32> = all.collect();
    if all.len() < super::MOST {
        return true;
    }
    match all.into_iter().find(|&v| jobs::is_idle(page(vm), v)) {
        Some(v) => {
            jobs::end(page(vm), v);
            true
        }
        None => false,
    }
}
/// Whether the running service worker has a module already.
pub fn has_module(vm: &mut Vm, url: &str) -> bool {
    let w = super::running(vm);
    w.is_some_and(|w| matches!(w.files.get(url), Some(File::Here { .. })))
}
pub fn kept_module(vm: &mut Vm, url: &str) -> Option<(Head, Vec<u8>)> {
    let w = super::running(vm)?;
    let Some(File::Here {
        text, from, kind, ..
    }) = w.files.get(url)
    else {
        return None;
    };
    let head = Head {
        status: 200,
        url: from.clone(),
        headers: vec![("Content-Type".into(), kind.clone())],
        ..Head::default()
    };
    Some((head, text.as_bytes().to_vec()))
}
/// Has the running service worker keep a module that it has got, so that it can
/// begin again when there is no network.
pub fn keep_module(vm: &mut Vm, url: &str, head: &Head, body: &[u8]) {
    let is_own = |w: &&mut Worker| w.files.len() < super::FILES && w.url != url;
    let Some(w) = super::running(vm).filter(is_own) else {
        return;
    };
    w.used.insert(url.into());
    let (text, _) = encoding_rs::UTF_8.decode_with_bom_removal(body);
    let file = File::Here {
        text: text.into(),
        from: head.url.clone(),
        muted: false,
        kind: head.kind().unwrap_or_default(),
    };
    w.files.insert(url.into(), file);
}
/// Ends a service worker, and tells nobody.
pub fn end_service(p: &mut Page, id: u32) {
    end(p, id);
    remove(p, id);
}
/// The realm of a worker whose script has run.
pub fn open_realm(p: &mut Page, id: u32) -> Option<RealmId> {
    let w = workers(p).get(id).filter(|w| w.state == State::Open)?;
    w.realm
}
/// The scripts that a worker has brought in.
pub fn imported(p: &mut Page, id: u32) -> Vec<Import> {
    let Some(w) = workers(p).get(id) else {
        return Vec::new();
    };
    let all = w.files.iter().filter(|f| w.used.contains(f.0));
    let all = all.filter_map(|(url, f)| match f {
        File::Here {
            text,
            from,
            muted,
            kind,
        } => Some(Import {
            kind: kind.clone(),
            url: url.clone(),
            from: from.clone(),
            muted: *muted,
            text: text.clone(),
        }),
        _ => None,
    });
    let mut all: Vec<Import> = all.collect();
    all.sort_by(|a, b| a.url.cmp(&b.url));
    all
}
/// Whether the running worker is a service worker that has to do with the
/// scripts it had when it was installed.
pub fn has_all(vm: &mut Vm) -> bool {
    let id = own_id(vm);
    let p = page(vm);
    let version = workers(p).get(id).and_then(|w| w.version());
    let all = registry::known(p);
    let v = version.and_then(|v| all?.see(v));
    v.is_some_and(|v| v.state >= registry::State::Installed)
}
/// The realms of all workers that run.
pub fn realms(p: &Page) -> Vec<RealmId> {
    let all = known(p).into_iter().flat_map(|w| &w.all);
    all.filter_map(|w| w.realm).collect()
}
/// As what a service worker sees the worker of a realm.
pub fn sort_at(p: &Page, r: RealmId) -> Option<Sort> {
    match known(p)?.at(r)?.kind {
        Kind::Shared(_) => Some(Sort::Shared),
        _ => Some(Sort::Worker),
    }
}
impl Worker {
    pub(super) fn version(&self) -> Option<u32> {
        match self.kind {
            Kind::Service(v) => Some(v),
            _ => None,
        }
    }
}
impl Workers {
    pub(super) fn is_service(&mut self, id: u32) -> bool {
        self.get(id).is_some_and(|w| w.version().is_some())
    }
}
/// The realm of a worker was made. It gets to know whose it is before its script
/// asks for anything.
pub(super) fn begins(vm: &mut Vm, id: u32, r: RealmId) {
    let p = page(vm);
    let Some(w) = workers(p).get(id) else { return };
    let Some(version) = w.version() else {
        if registry::known(p).is_some() {
            let name = registry::registry(p).named.remove(&id);
            registry::came(vm, r, name);
        }
        return;
    };
    let all = registry::registry(p);
    if let Some(key) = all.owner(version).map(|r| r.key.clone()) {
        all.keys.insert(r, key);
    }
    all.running.insert(r, version);
}
/// Its script has run.
pub(super) fn has_run(vm: &mut Vm, id: u32) {
    let w = workers(page(vm)).get(id);
    let at = w.and_then(|w| Some((w.version()?, w.realm?)));
    if let Some((version, r)) = at {
        vm.in_realm(r, |vm| jobs::ran(vm, version));
    }
}
/// Runs the module that a service worker consists of. One that waits for
/// something with that could keep a page waiting for ever.
pub(super) fn run_module(vm: &mut Vm, id: u32, m: ModuleId) {
    let done = crate::rest::closed(vm, |vm| {
        crate::rest::script(vm, false, |vm| vm.run_module(m))
    });
    let why = match done {
        Err(t) if t.is_stopped() => Some("it was ended".to_string()),
        Err(t) => Some(vm.describe(t.value())),
        Ok(p) => match vm.promise_state(p.into()) {
            PromiseState::Fulfilled(_) => None,
            PromiseState::Pending => Some("it waits for something outside of a function".into()),
            PromiseState::Rejected(e) => {
                crate::streams::mark_handled(vm, p);
                Some(vm.describe(e))
            }
        },
    };
    match why {
        Some(why) => fail(page(vm), id, why),
        None => super::open(vm, id),
    }
}
/// A script of a new worker has thrown before anything could be heard by it.
/// Nothing comes of such a one.
pub(super) fn has_failed(vm: &mut Vm, id: u32, why: kobo_js::Value) -> bool {
    let w = workers(page(vm)).get(id);
    let is_so = |w: &&mut Worker| w.is_new && w.state == State::First && w.version().is_some();
    if w.filter(is_so).is_none() {
        return false;
    }
    let why = vm.describe(why);
    kill(page(vm), id, &why);
    true
}
