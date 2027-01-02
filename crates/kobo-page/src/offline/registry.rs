//! Which service workers there are: registrations with the workers they have,
//! and whom each of these serves.
//!
//! All of it is what this page knows. Another page of the site has its own
//! registry, made from what the program kept when it was opened, so what one
//! page changes the other finds the next time.

use super::cookies::{self, Wishes};
use super::events::Event;
use super::jobs::Queue;
use super::router::{self, Routes};
use super::shelf;
use crate::asker;
use crate::cloning::bytes::{In, Out};
use crate::fetch::request::Cause;
use crate::net::{By, Head, Request, Way};
use crate::page::{page, Page, Part};
use crate::shell::{shell, Change, Kept};
use crate::windows::{Origin, MAIN};
use kobo_dom::Text;
use kobo_js::{Marker, RealmId, Vm};
use std::any::Any;
use std::collections::HashMap;
use std::rc::Rc;

/// How far a worker has come.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum State {
    Parsed,
    Installing,
    Installed,
    Activating,
    Activated,
    Redundant,
}
impl State {
    pub fn word(self) -> &'static str {
        match self {
            State::Parsed => "parsed",
            State::Installing => "installing",
            State::Installed => "installed",
            State::Activating => "activating",
            State::Activated => "activated",
            State::Redundant => "redundant",
        }
    }
}
/// The three places that a registration has for workers.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Slot {
    Installing,
    Waiting,
    Active,
}
pub const SLOTS: [Slot; 3] = [Slot::Installing, Slot::Waiting, Slot::Active];
/// Which of its scripts a site lets come from what the program has kept of the
/// network.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Via {
    Imports,
    All,
    None,
}
pub const VIAS: &[(&str, Via)] = &[
    ("imports", Via::Imports),
    ("all", Via::All),
    ("none", Via::None),
];

pub struct Registration {
    pub id: u32,
    /// The name its site keeps things under, see [`crate::asker::kept_for`].
    pub key: String,
    pub scope: String,
    pub via: Via,
    pub installing: Option<u32>,
    pub waiting: Option<u32>,
    pub active: Option<u32>,
    /// It is not found any more, and lasts only for those that its worker
    /// still serves.
    pub gone: bool,
    /// When its script was last looked for, in seconds since 1970.
    pub checked: f64,
    /// What `navigationPreload` was told. Nothing is fetched ahead.
    pub preload: bool,
    pub preload_header: String,
    /// The cookies its worker is told of.
    pub cookies: Wishes,
}
impl Registration {
    pub fn slot(&mut self, slot: Slot) -> &mut Option<u32> {
        match slot {
            Slot::Installing => &mut self.installing,
            Slot::Waiting => &mut self.waiting,
            Slot::Active => &mut self.active,
        }
    }
    pub fn newest(&self) -> Option<u32> {
        self.installing.or(self.waiting).or(self.active)
    }
}
/// A script that a worker has brought in.
#[derive(Clone, PartialEq)]
pub struct Import {
    /// What it was asked for by, and where it came from in the end.
    pub url: String,
    pub from: String,
    pub muted: bool,
    /// The type that its server gave it.
    pub kind: String,
    pub text: Rc<str>,
}
/// All that a worker consists of.
pub struct Script {
    pub head: Head,
    pub body: Vec<u8>,
    pub files: Vec<Import>,
    /// Those that could not be had when it was looked for new ones.
    pub missing: Vec<String>,
}
impl Script {
    pub fn size(&self) -> usize {
        self.body.len() + self.files.iter().map(|f| f.text.len()).sum::<usize>()
    }
}
pub struct Version {
    pub id: u32,
    pub of: u32,
    pub url: String,
    pub module: bool,
    pub state: State,
    /// `None` until it is read from what the program keeps.
    pub script: Option<Rc<Script>>,
    pub skips: bool,
    /// Its number among the workers while it runs.
    pub worker: Option<u32>,
    /// Whether it hears of requests, once that is known.
    pub listens: Option<bool>,
    /// The timer that ends it when it has nothing to do.
    pub rest: Option<u32>,
    /// How many bytes its scripts take of what the site may keep.
    pub size: usize,
    /// Which requests do without it.
    pub routes: Routes,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Sort {
    Window,
    Worker,
    Shared,
}
/// A window or worker that could be served.
pub struct Client {
    pub realm: RealmId,
    pub id: String,
    pub sort: Sort,
    /// The address it was made with.
    pub url: String,
    pub key: String,
    pub by: Option<u32>,
}

/// A window or worker that will be there when its page or script has come. The
/// worker that is asked for that can send it messages already.
#[derive(Clone)]
pub struct Reserved {
    pub id: String,
    pub key: String,
    /// Who was asked last.
    pub by: u32,
    pub sort: Sort,
    pub url: String,
    pub letters: Vec<u32>,
}

#[derive(Default)]
pub struct Registry {
    last: u32,
    pub all: Vec<Registration>,
    pub versions: Vec<Version>,
    pub clients: Vec<Client>,
    pub queues: Vec<Queue>,
    pub events: Vec<Event>,
    /// Scripts on their way for a queue, by their numbers on the wire.
    pub coming: HashMap<u64, super::jobs::Coming>,
    /// What workers have sent to their clients and nobody has heard yet.
    pub letters: HashMap<u32, super::clients::Letter>,
    /// The windows and workers that have objects for what is here.
    pub homes: Vec<RealmId>,
    /// Sites whose registrations were read.
    known: Vec<String>,
    /// What the running workers keep things under.
    pub keys: HashMap<RealmId, String>,
    /// Which worker runs in a realm.
    pub running: HashMap<RealmId, u32>,
    /// The numbers by which the page in a window or a worker will be known
    /// that is being fetched, by that request.
    pub reserved: HashMap<u64, Reserved>,
    /// The same for a worker whose script is there, by its number.
    pub named: HashMap<u32, Reserved>,
    /// What workers still have to give of their answers: for which request, in
    /// which realm, and what knows the rest.
    pub feeds: Vec<(u64, RealmId, kobo_js::Obj)>,
    /// Registrations whose script is about to be looked for.
    pub looking: Vec<u32>,
    /// Pages that workers have sent somewhere.
    pub travels: Vec<super::clients::Travel>,
}
impl Part for Registry {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        self.queues.iter().for_each(|q| q.trace(m));
        self.events.iter().for_each(|e| e.trace(m));
        self.feeds.iter().for_each(|f| m.object(f.2));
        self.travels.iter().for_each(|t| t.trace(m));
    }
    fn weigh(&self) -> usize {
        let scripts = self.versions.iter().map(|v| match &v.script {
            Some(_) => 500 + v.size + v.routes.len() * 300,
            None => 500 + v.routes.len() * 300,
        });
        scripts.sum::<usize>()
            + self.all.len() * 500
            + self.clients.len() * 300
            + self.events.iter().map(Event::weigh).sum::<usize>()
            + self.queues.iter().map(Queue::weigh).sum::<usize>()
            + { self.coming.values() }
                .map(|c| 500 + c.body.len())
                .sum::<usize>()
            + { self.letters.values() }
                .map(|l| l.message.weigh())
                .sum::<usize>()
    }
}
impl Registry {
    pub fn next(&mut self) -> u32 {
        self.last = self.last.wrapping_add(1);
        self.last
    }
    pub fn get(&mut self, id: u32) -> Option<&mut Registration> {
        self.all.iter_mut().find(|r| r.id == id)
    }
    pub fn version(&mut self, id: u32) -> Option<&mut Version> {
        self.versions.iter_mut().find(|v| v.id == id)
    }
    pub fn see(&self, id: u32) -> Option<&Version> {
        self.versions.iter().find(|v| v.id == id)
    }
    /// The registration a worker belongs to.
    pub fn owner(&mut self, version: u32) -> Option<&mut Registration> {
        let of = self.see(version)?.of;
        self.get(of)
    }
    /// The one with just this scope.
    pub fn at(&mut self, key: &str, scope: &str) -> Option<&mut Registration> {
        let mut all = self.all.iter_mut();
        all.find(|r| !r.gone && r.key == key && r.scope == scope)
    }
    /// The one whose scope an address is in, the longest if there are several.
    pub fn matching(&self, key: &str, url: &str) -> Option<&Registration> {
        let url = url.split('#').next().unwrap_or("");
        let of = |r: &&Registration| !r.gone && r.key == key && url.starts_with(&*r.scope);
        self.all.iter().filter(of).max_by_key(|r| r.scope.len())
    }
    /// The worker that serves a page at an address.
    pub fn serves(&self, key: &str, url: &str) -> Option<u32> {
        self.matching(key, url)?.active
    }
    pub fn client(&self, r: RealmId) -> Option<&Client> {
        self.clients.iter().find(|c| c.realm == r)
    }
    /// Whether somebody is served by a worker of a registration.
    pub fn is_used(&self, id: u32) -> bool {
        let of = |v: u32| self.see(v).is_some_and(|v| v.of == id);
        self.clients.iter().any(|c| c.by.is_some_and(of))
    }
}
pub fn registry(p: &mut Page) -> &mut Registry {
    p.part()
}
pub fn known(p: &Page) -> Option<&Registry> {
    p.part_ref()
}

// ---- Whose is whose ----

/// Under which name the service worker of a realm keeps things.
pub fn key_at(p: &Page, r: RealmId) -> Option<&str> {
    known(p)?.keys.get(&r).map(String::as_str)
}
/// Under which name the site of a window or worker keeps things. `None` for
/// one that is nobody's.
pub fn key_of(p: &Page, r: RealmId) -> Option<String> {
    match p.origin_of(r)? {
        Origin::Known(_) => Some(asker::kept_for(p, r, asker::origin(p, r))),
        Origin::Opaque(_) => None,
    }
}
/// The same for a page at an address that a frame in `around` is to show. A
/// window of its own has nothing around it.
pub fn key_in(p: &Page, around: Option<RealmId>, url: &str) -> Option<String> {
    let origin = crate::url::origin(url);
    if !url.starts_with("http") || origin == "null" {
        return None;
    }
    Some(match around {
        Some(r) => asker::kept_inside(p, r, origin),
        None => origin,
    })
}
pub fn address(p: &Page, r: RealmId) -> Option<String> {
    Some(p.dom.document(p.doc_of(r)?)?.url.clone())
}
/// The address that counts for who serves a window or worker: its own, or that
/// of whoever has made it out of nothing.
pub fn served_as(p: &Page, r: RealmId) -> Option<String> {
    for next in asker::realms_around(p, r) {
        if p.origin_of(next) != p.origin_of(r) {
            return None;
        }
        let known = known(p)?.client(next).map(|c| c.url.clone());
        let url = known.or_else(|| address(p, next))?;
        if url.starts_with("http") {
            return Some(url);
        }
    }
    None
}
/// The worker that serves a window or worker. One that has no address of its
/// own is served like the one that has made it, if they are of one site.
pub fn server_of(p: &Page, r: RealmId) -> Option<u32> {
    let all = known(p).filter(|a| !a.versions.is_empty())?;
    if let Some(c) = all.client(r) {
        return c.by;
    }
    if r == MAIN || all.keys.contains_key(&r) || address(p, r)?.starts_with("http") {
        return None;
    }
    let outside = asker::realms_around(p, r);
    let next = *outside.get(1)?;
    match p.origin_of(next) == p.origin_of(r) {
        true => server_of(p, next),
        false => None,
    }
}
/// A window that a worker serves.
pub fn served_by(p: &Page, version: u32) -> Option<RealmId> {
    let all = known(p)?.clients.iter();
    let own = |c: &&Client| c.by == Some(version) && c.sort == Sort::Window;
    all.filter(own).map(|c| c.realm).next()
}
/// The origin of the site that a worker belongs to.
pub fn site_of(p: &Page, version: u32) -> Option<String> {
    let all = known(p)?;
    let of = all.see(version)?.of;
    let r = all.all.iter().find(|r| r.id == of)?;
    Some(crate::url::origin(&r.scope))
}
/// Whether a worker is to be asked for something, or is known not to listen.
/// One that does not may still have rules for where answers come from.
pub fn answers(p: &Page, version: u32) -> bool {
    let v = known(p).and_then(|a| a.see(version));
    v.is_some_and(|v| {
        let is_asked = v.listens != Some(false) || !v.routes.is_empty();
        is_asked && v.state != State::Redundant
    })
}
/// Which worker is asked first for what a window or worker wants.
pub fn asked_first(p: &Page, r: RealmId, request: &Request) -> Option<By> {
    let all = known(p).filter(|a| !a.versions.is_empty())?;
    if !request.url.starts_with("http")
        || matches!(request.dest, "object" | "embed" | "serviceworker")
    {
        return None;
    }
    // A scope that makes sound is a part of its window.
    #[cfg(feature = "sound")]
    let r = crate::audio::owner_of(p, r).unwrap_or(r);
    // The script of a worker is the worker's own affair, and it is served by
    // whoever its address belongs to.
    let version = match request.dest {
        "worker" | "sharedworker" => all.serves(&key_of(p, r)?, &request.url)?,
        _ => server_of(p, r)?,
    };
    let is_other = matches!(request.dest, "worker" | "sharedworker");
    answers(p, version).then(|| By {
        version,
        realm: r,
        is_other,
        about: None,
        hash: String::new(),
        cause: Cause {
            dest: request.dest,
            ..Cause::default()
        },
        hops: 0,
    })
}
/// Whether there is any worker that could be asked.
pub fn has_any(p: &Page) -> bool {
    known(p).is_some_and(|a| !a.versions.is_empty())
}
/// The same for the page that a frame or another window is to show, where it
/// has come on its way.
pub fn asked_for_page(p: &Page, way: &Way) -> Option<By> {
    let all = known(p).filter(|a| !a.versions.is_empty())?;
    if !way.around.is_none_or(|r| is_safe(p, r)) {
        return None;
    }
    let version = all.serves(&key_in(p, way.around, way.url())?, way.url())?;
    answers(p, version).then(|| By {
        version,
        realm: way.from,
        is_other: true,
        about: None,
        hash: way.hash.clone(),
        cause: way.cause.clone(),
        hops: 0,
    })
}

/// What is known of a window or worker as one that can be served, which is
/// written down when it is first needed.
pub fn client(p: &mut Page, r: RealmId) -> Option<&Client> {
    if registry(p).client(r).is_none() {
        let key = key_of(p, r)?;
        let url = address(p, r)?;
        let by = server_of(p, r);
        let sort = crate::workers::sort_at(p, r).unwrap_or(Sort::Window);
        let c = Client {
            realm: r,
            id: crate::misc::random_uuid(),
            sort,
            url,
            key,
            by,
        };
        registry(p).clients.push(c);
        p.charge(300);
    }
    registry(p).client(r)
}
/// So many are looked through for those that are of no use any more.
const MANY: usize = 100;
/// Announces whoever the answer to a request on the wire will be.
pub fn reserve(p: &mut Page, wire: u64) -> String {
    let found = p.wire.borrow().caught(wire).map(|c| {
        let sort = match c.request.dest {
            "worker" => Sort::Worker,
            "sharedworker" => Sort::Shared,
            _ => Sort::Window,
        };
        (c.by.version, c.request.url.clone() + &c.by.hash, sort)
    });
    let (by, url, sort) = found.unwrap_or((0, String::new(), Sort::Window));
    if registry(p).reserved.len() > MANY {
        // Pages that were given up on their way.
        let all: Vec<u64> = registry(p).reserved.keys().copied().collect();
        for id in all {
            if !p.wire.borrow().is_known(id) {
                nobody_came(p, id);
            }
        }
    }
    let all = registry(p);
    let key = all.owner(by).map(|r| r.key.clone()).unwrap_or_default();
    let new = || Reserved {
        id: crate::misc::random_uuid(),
        key,
        by,
        sort,
        url: String::new(),
        letters: Vec::new(),
    };
    let r = all.reserved.entry(wire).or_insert_with(new);
    (r.by, r.url) = (by, url);
    r.id.clone()
}
/// Nobody comes who was announced.
pub fn nobody_came(p: &mut Page, wire: u64) {
    if known(p).is_none() {
        return;
    }
    let all = registry(p);
    if let Some(r) = all.reserved.remove(&wire) {
        r.letters.iter().for_each(|l| {
            all.letters.remove(l);
        });
    }
}
/// A window has a new page, or a worker begins, and what it was announced as
/// when it was fetched.
pub fn came(vm: &mut Vm, r: RealmId, as_: Option<Reserved>) {
    let p = page(vm);
    if known(p).is_none_or(|a| a.versions.is_empty() && a.clients.is_empty()) {
        return;
    }
    registry(p).clients.retain(|c| c.realm != r);
    let own = key_of(p, r).zip(address(p, r));
    let as_ = as_.filter(|a| own.as_ref().is_some_and(|o| o.0 == a.key));
    let by = match &own {
        // A worker belongs to whoever was asked for its script last.
        _ if as_.as_ref().is_some_and(|a| a.sort != Sort::Window) => as_.as_ref().map(|a| a.by),
        Some((key, url)) if url.starts_with("http") && is_safe(p, r) => {
            registry(p).serves(key, url)
        }
        Some(_) => server_of(p, r),
        None => return,
    };
    if client(p, r).is_none() {
        return;
    }
    let all = registry(p);
    let by = by.filter(|&v| all.see(v).is_some_and(|v| v.state != State::Redundant));
    let Some(c) = all.clients.iter_mut().find(|c| c.realm == r) else {
        return;
    };
    c.by = by;
    let Some(a) = as_ else { return };
    c.id = a.id;
    for id in a.letters {
        if let Some(l) = registry(page(vm)).letters.get_mut(&id) {
            l.to = Some(r);
            super::clients::bring(vm, r, id);
        }
    }
}
/// The page that was fetched by this request is in its window now.
pub fn page_came(vm: &mut Vm, r: RealmId, wire: u64) {
    let p = page(vm);
    if known(p).is_none() {
        return;
    }
    let id = registry(p).reserved.remove(&wire);
    came(vm, r, id);
    let p = page(vm);
    let n = crate::frame::frame_at(p, r);
    super::clients::arrived(vm, n, Some(r));
    super::jobs::check_age(vm, r);
}
/// The script of a worker is there, which was fetched by this request.
pub fn script_came(p: &mut Page, wire: u64, worker: u32) {
    if known(p).is_some() {
        let all = registry(p);
        if let Some(id) = all.reserved.remove(&wire) {
            if all.named.len() > MANY {
                all.named.clear();
            }
            all.named.insert(worker, id);
        }
    }
}
/// Reads what is kept for the page at an address that a frame in `around` is to
/// show.
pub fn know_for(vm: &mut Vm, around: Option<RealmId>, url: &str) {
    let to = crate::url::Url::parse(url, None);
    let p = page(vm);
    if !to.is_some_and(|u| crate::fetch::load::is_trustworthy(&u))
        || !around.is_none_or(|r| is_safe(p, r))
    {
        return;
    }
    if let Some(key) = key_in(p, around, url) {
        know(vm, &key);
    }
}
/// Whether nobody on the way can have changed a window or worker, nor anything
/// around it.
pub fn is_safe(p: &Page, r: RealmId) -> bool {
    asker::realms_around(p, r).iter().all(|&r| {
        let origin = asker::origin(p, r);
        let url = crate::url::Url::parse(&origin, None);
        url.is_some_and(|u| crate::fetch::load::is_trustworthy(&u))
    })
}
/// The same for the running window or worker while it is still being made: what
/// is around it is safe. One that has no address of its own is as safe as
/// whoever has made it, who is around it as well.
pub fn stands_safe(vm: &mut Vm) -> bool {
    let maker = crate::workers::maker_doc(vm);
    let p = page(vm);
    let around = match maker {
        Some(doc) => p.realm_of_doc(doc),
        None => match crate::frame::frame_of(p, p.doc()) {
            Some(n) if crate::frame::popup::of(p, n).is_none() => {
                crate::windows::realm_around(p, n)
            }
            _ => return true,
        },
    };
    asker::realms_around(p, around).into_iter().all(|r| {
        let url = address(p, r).unwrap_or_default();
        !url.starts_with("http:") || {
            let url = crate::url::Url::parse(&url, None);
            url.is_some_and(|u| crate::fetch::load::is_trustworthy(&u))
        }
    })
}
/// Every window and worker of a site that could be served.
pub fn all_clients(p: &mut Page, key: &str) -> Vec<RealmId> {
    let mut all = crate::frame::windows(p);
    all.extend(crate::workers::realms(p));
    all.retain(|&r| {
        key_at(p, r).is_none()
            && crate::frame::is_live(p, r)
            && key_of(p, r).as_deref() == Some(key)
    });
    // Their places are all taken down before any of them changes.
    all.retain(|&r| client(p, r).is_some());
    all
}
/// A window or worker has gone.
pub fn left(p: &mut Page, r: RealmId) {
    if known(p).is_none() {
        return;
    }
    let all = registry(p);
    all.keys.remove(&r);
    all.running.remove(&r);
    all.homes.retain(|&h| h != r);
    super::serving::realm_gone(all, r);
    all.letters.retain(|_, l| l.to != Some(r));
    all.travels.retain(|t| t.worker != r);
    let by = all.client(r).and_then(|c| c.by);
    all.clients.retain(|c| c.realm != r);
    if let Some(of) = by.and_then(|v| all.see(v)).map(|v| v.of) {
        super::jobs::look_again(p, of);
    }
}

/// Those registrations with a worker that waits for its turn.
pub fn waiting(p: &Page) -> Vec<u32> {
    let all = known(p).into_iter().flat_map(|a| &a.all);
    all.filter(|r| r.waiting.is_some()).map(|r| r.id).collect()
}

// ---- What is kept ----

const KEPT_AS: &str = "workers";
fn kept_as() -> String {
    format!("{}{KEPT_AS}", shelf::PREFIX)
}
/// Reads the registrations of a site, once.
pub fn know(vm: &mut Vm, key: &str) {
    if registry(page(vm)).known.iter().any(|k| k == key) {
        return;
    }
    registry(page(vm)).known.push(key.into());
    let Some(plan) = shelf::take_other(vm, key, &kept_as()) else {
        return;
    };
    let Some(ruled) = read(registry(page(vm)), key, &plan) else {
        page(vm)
            .console
            .push("What was kept of the site's workers cannot be read.".into());
        return;
    };
    for (version, rules) in ruled {
        let routes = router::read(vm, &rules);
        if let (Some(v), Some(routes)) = (registry(page(vm)).version(version), routes) {
            v.routes = routes;
        }
    }
    let all = registry(page(vm)).all.iter();
    let asks = all.filter(|r| r.key == key && !r.cookies.all.is_empty());
    let asks: Vec<u32> = asks.map(|r| r.id).collect();
    for of in asks {
        cookies::begin(vm, of);
    }
}
/// One worker of a plan: its number there, its script's address, and whether
/// that is a module and hears of requests.
type Kin = (u32, String, bool, u8, usize);
/// Reads a plan, and gives what stands in it of rules with the numbers of the
/// workers that have them.
fn read(all: &mut Registry, key: &str, plan: &[u8]) -> Option<Vec<(u32, Vec<u8>)>> {
    let mut i = In(plan);
    let string = |i: &mut In| String::from_utf8(i.bytes()?.to_vec()).ok();
    let kin = |i: &mut In| -> Option<Vec<Kin>> {
        i.list(|i| {
            let id = u32::try_from(i.count()?).ok()?;
            Some((id, string(i)?, i.byte()? != 0, i.byte()?, i.count()?))
        })
    };
    let last = u32::try_from(i.count()?).ok()?;
    let count = i.count()?;
    all.last = all.last.max(last);
    for _ in 0..count {
        let scope = string(&mut i)?;
        let via = VIAS.get(usize::from(i.byte()?))?.1;
        let checked = i.number()?;
        let preload = i.byte()? != 0;
        let preload_header = string(&mut i)?;
        let (active, waiting) = (kin(&mut i)?, kin(&mut i)?);
        let id = all.next();
        let mut add = |list: Vec<Kin>, state: State| {
            let (own, url, module, listens, size) = list.into_iter().next()?;
            all.versions.push(Version {
                id: own,
                of: id,
                url,
                module,
                state,
                script: None,
                skips: false,
                worker: None,
                listens: [None, Some(false), Some(true)]
                    .get(usize::from(listens))
                    .copied()
                    .flatten(),
                rest: None,
                size,
                routes: Routes::default(),
            });
            Some(own)
        };
        let active = add(active, State::Activated);
        let waiting = add(waiting, State::Installed);
        all.all.push(Registration {
            id,
            key: key.into(),
            scope,
            via,
            installing: None,
            waiting,
            active,
            gone: false,
            checked,
            preload,
            preload_header,
            cookies: Wishes::default(),
        });
    }
    // One that was written before there were rules ends here.
    if i.0.is_empty() {
        return Some(Vec::new());
    }
    let ruled = i.list(|i| {
        let id = u32::try_from(i.count()?).ok()?;
        Some((id, i.bytes()?.to_vec()))
    })?;
    // And one from before there were wishes for cookies here.
    if !i.0.is_empty() {
        let wishes = i.list(|i| {
            let scope = string(i)?;
            let one = |i: &mut In| {
                let named = i.byte()? != 0;
                let (name, url) = (string(i)?, string(i)?);
                Some((named.then_some(name), url))
            };
            Some((scope, i.list(one)?))
        })?;
        for (scope, wishes) in wishes {
            if let Some(r) = all.at(key, &scope) {
                r.cookies.all = wishes;
            }
        }
    }
    Some(ruled)
}
fn plan(all: &Registry, key: &str) -> (Vec<u8>, bool) {
    let mut o = Out::default();
    let own = all.all.iter().filter(|r| !r.gone && r.key == key);
    let own: Vec<_> = own.filter(|r| r.active.or(r.waiting).is_some()).collect();
    o.count(all.last as usize);
    o.count(own.len());
    for r in &own {
        o.bytes(r.scope.as_bytes());
        o.byte(VIAS.iter().position(|v| v.1 == r.via).unwrap_or(0) as u8);
        o.number(r.checked);
        o.byte(u8::from(r.preload));
        o.bytes(r.preload_header.as_bytes());
        for v in [r.active, r.waiting] {
            let v = v.and_then(|v| all.see(v));
            o.count(usize::from(v.is_some()));
            if let Some(v) = v {
                o.count(v.id as usize);
                o.bytes(v.url.as_bytes());
                o.byte(u8::from(v.module));
                o.byte(v.listens.map_or(0, |l| 1 + u8::from(l)));
                o.count(v.size);
            }
        }
    }
    let kept = own.iter().flat_map(|r| [r.active, r.waiting]);
    let ruled = kept.flatten().filter_map(|v| all.see(v));
    let ruled: Vec<_> = ruled.filter(|v| !v.routes.is_empty()).collect();
    let asks = own.iter().filter(|r| !r.cookies.all.is_empty());
    let asks: Vec<_> = asks.collect();
    if !ruled.is_empty() || !asks.is_empty() {
        o.count(ruled.len());
        for v in ruled {
            o.count(v.id as usize);
            o.bytes(&router::write(&v.routes));
        }
    }
    if !asks.is_empty() {
        o.count(asks.len());
        for r in asks {
            o.bytes(r.scope.as_bytes());
            o.count(r.cookies.all.len());
            for (name, url) in &r.cookies.all {
                o.byte(u8::from(name.is_some()));
                o.bytes(name.as_deref().unwrap_or("").as_bytes());
                o.bytes(url.as_bytes());
            }
        }
    }
    (o.0, own.is_empty())
}
/// Has the program keep what there is of a site's registrations now.
pub fn save(vm: &mut Vm, key: &str) {
    let (plan, none) = plan(registry(page(vm)), key);
    let name = Text::from(kept_as().as_str());
    let change = match none {
        true => Change::Gone,
        false => Change::Plan(&plan),
    };
    shell(vm).keep(key, &name, &[change]);
}
/// The scripts of a worker are in the stores with these numbers: its own, and
/// those it has brought in.
const OWN: u32 = 0;
const FILES: u32 = 1;
fn place(version: u32, at: u32) -> [u8; 8] {
    let mut key = [0; 8];
    key[..4].copy_from_slice(&version.to_be_bytes());
    key[4..].copy_from_slice(&at.to_be_bytes());
    key
}
/// Has the program keep the scripts of a worker. False when there is no room
/// for them. `count` of them were kept before.
pub fn save_script(vm: &mut Vm, key: &str, version: u32) -> bool {
    let Some(s) = registry(page(vm))
        .version(version)
        .and_then(|v| v.script.clone())
    else {
        return true;
    };
    let mut head = Out::default();
    head.count(version as usize);
    head.bytes(s.head.url.as_bytes());
    head.count(usize::from(s.head.status));
    head.count(s.files.len());
    for (n, v) in &s.head.headers {
        head.bytes(n.as_bytes());
        head.bytes(v.as_bytes());
    }
    let own = place(version, 0);
    let heads = s.files.iter().enumerate().map(|(i, f)| {
        let mut o = Out::default();
        o.count(version as usize);
        o.count(i);
        o.byte(u8::from(f.muted));
        o.bytes(f.url.as_bytes());
        o.bytes(f.from.as_bytes());
        o.bytes(f.kind.as_bytes());
        o.0
    });
    let heads: Vec<_> = heads.collect();
    let keys: Vec<_> = (0..s.files.len())
        .map(|i| place(version, i as u32))
        .collect();
    let (plan, _) = plan(registry(page(vm)), key);
    let mut changes = vec![
        Change::Plan(&plan),
        Change::Record {
            store: OWN,
            key: &own,
            head: &head.0,
            value: Some(&s.body),
        },
    ];
    for ((f, head), key) in s.files.iter().zip(&heads).zip(&keys) {
        changes.push(Change::Record {
            store: FILES,
            key,
            head,
            value: Some(f.text.as_bytes()),
        });
    }
    let name = Text::from(kept_as().as_str());
    shell(vm).keep(key, &name, &changes) != Kept::Full
}
/// The scripts of a worker, from what the program keeps if they are not here.
pub fn script(vm: &mut Vm, version: u32) -> Option<Rc<Script>> {
    let all = registry(page(vm));
    let v = all.version(version)?;
    if v.script.is_some() {
        return v.script.clone();
    }
    let key = all.owner(version)?.key.clone();
    let name = Text::from(kept_as().as_str());
    let heads = shell(vm).records(&key, &name);
    let string = |i: &mut In| String::from_utf8(i.bytes()?.to_vec()).ok();
    let own = shell(vm).record(&key, &name, OWN, &place(version, 0))?;
    let mut found = None;
    for (store, head) in &heads {
        let mut i = In(head);
        if *store != OWN {
            continue;
        }
        let (Some(id), Some(url)) = (i.count(), string(&mut i)) else {
            continue;
        };
        if id as u32 != version {
            continue;
        }
        let status = i.count()? as u16;
        let files = i.count()?;
        let mut headers = Vec::new();
        while !i.0.is_empty() {
            headers.push((string(&mut i)?, string(&mut i)?));
        }
        let head = Head {
            status,
            url,
            headers,
            ..Head::default()
        };
        found = Some((head, files));
    }
    let (head, count) = found?;
    let mut files = Vec::new();
    for (store, head) in &heads {
        let mut i = In(head);
        if *store != FILES || i.count() != Some(version as usize) {
            continue;
        }
        let at = i.count()? as u32;
        let muted = i.byte()? != 0;
        let (url, from) = (string(&mut i)?, string(&mut i)?);
        let kind = string(&mut i)?;
        let text = shell(vm).record(&key, &name, FILES, &place(version, at))?;
        files.push(Import {
            url,
            from,
            muted,
            kind,
            text: String::from_utf8_lossy(&text).into(),
        });
    }
    if files.len() != count {
        return None;
    }
    let script = Rc::new(Script {
        head,
        body: own,
        files,
        missing: Vec::new(),
    });
    page(vm).charge(script.size());
    registry(page(vm)).version(version)?.script = Some(script.clone());
    Some(script)
}
/// How much of what a site may keep its workers take.
pub fn used(p: &Page, key: &str) -> usize {
    let Some(all) = known(p) else { return 0 };
    let own = all.all.iter().filter(|r| r.key == key).map(|r| r.id);
    let own: Vec<u32> = own.collect();
    let of = all.versions.iter().filter(|v| own.contains(&v.of));
    of.map(|v| v.size).sum()
}
/// Forgets the scripts of workers that are no more.
pub fn drop_scripts(vm: &mut Vm, key: &str, versions: &[u32]) {
    let name = Text::from(kept_as().as_str());
    let mut keys = Vec::new();
    for &v in versions {
        keys.push((OWN, place(v, 0)));
        let files = registry(page(vm)).see(v).and_then(|v| v.script.as_ref());
        let count = files.map_or(MOST_FILES, |s| s.files.len());
        keys.extend((0..count).map(|i| (FILES, place(v, i as u32))));
    }
    let changes: Vec<_> = keys
        .iter()
        .map(|(store, key)| Change::RecordGone { store: *store, key })
        .collect();
    // Nothing is left to be taken out of when the last one has gone.
    if !plan(registry(page(vm)), key).1 {
        shell(vm).keep(key, &name, &changes);
    }
}
/// How many scripts a worker can bring in.
pub const MOST_FILES: usize = 64;
