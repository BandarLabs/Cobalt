//! What changes the registrations of a site: to register, to look for a new
//! script, and to unregister. For each scope one of these goes on at a time,
//! and those that want the same share it.

use super::events::{self, What};
use super::objects::{self, settle, Outcome};
use super::registry::{
    self, registry, server_of, Import, Registration, Script, Slot, State, Version, Via,
};
use crate::fetch::headers;
use crate::net::{Arrival, Head, Mode, Rank, Request};
use crate::page::{page, Page};
use crate::task;
use crate::url::Url;
use crate::windows::MAIN;
use kobo_js::{Marker, Obj, RealmId, Res, Value, Vm};
use std::collections::VecDeque;
use std::rc::Rc;
use std::time::{SystemTime, UNIX_EPOCH};

/// How long a script counts as looked for, in seconds.
const FRESH: f64 = 24.0 * 3600.0;
/// So many scopes a site can have. Each page of it goes through all of them.
const MOST: usize = 200;

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Kind {
    Register { url: String, module: bool, via: Via },
    Update,
    Unregister,
}
pub struct Job {
    pub kind: Kind,
    /// The page that wants it, as a server is told of it.
    pub from: String,
    /// The promises of those who wait for it, with their realms.
    pub waiting: Vec<(RealmId, Obj)>,
}
type Got = Result<(Head, Vec<u8>), String>;
/// A script on its way.
pub struct Coming {
    queue: u32,
    /// Which of the imported ones it is.
    file: Option<usize>,
    head: Head,
    pub body: Vec<u8>,
}
/// What is known of the job that goes on.
#[derive(Default)]
struct Under {
    url: String,
    module: bool,
    via: Option<Via>,
    got: Option<(Head, Vec<u8>)>,
    /// How many of the imported scripts are still awaited.
    left: usize,
    /// One of them is another now.
    changed: bool,
    /// What has come of them, which a new worker need not ask for again.
    files: Vec<Import>,
    missing: Vec<String>,
    /// The worker that is being tried.
    version: Option<u32>,
    settled: bool,
}
pub struct Queue {
    id: u32,
    key: String,
    scope: String,
    jobs: VecDeque<Job>,
    under: Under,
}
impl Queue {
    pub fn trace(&self, m: &mut Marker) {
        let all = self.jobs.iter().flat_map(|j| &j.waiting);
        all.for_each(|w| m.object(w.1));
    }
    pub fn weigh(&self) -> usize {
        let waiting = self.jobs.iter().map(|j| 200 + j.waiting.len() * 20);
        let got = self.under.got.as_ref().map_or(0, |g| g.1.len());
        waiting.sum::<usize>() + got
    }
}
fn queue(p: &mut Page, id: u32) -> Option<&mut Queue> {
    registry(p).queues.iter_mut().find(|q| q.id == id)
}
fn queue_trying(p: &mut Page, version: u32) -> Option<&mut Queue> {
    let mut all = registry(p).queues.iter_mut();
    all.find(|q| q.under.version == Some(version))
}

// ---- The line of them ----

pub fn add(vm: &mut Vm, key: &str, scope: &str, job: Job) {
    let p = page(vm);
    p.charge(300);
    let all = registry(p);
    let there = all
        .queues
        .iter_mut()
        .find(|q| q.key == key && q.scope == scope);
    if let Some(q) = there {
        let is_settled = q.jobs.len() == 1 && q.under.settled;
        match q
            .jobs
            .back_mut()
            .filter(|j| j.kind == job.kind && !is_settled)
        {
            Some(last) => last.waiting.extend(job.waiting),
            None => q.jobs.push_back(job),
        }
        return;
    }
    let id = all.next();
    all.queues.push(Queue {
        id,
        key: key.into(),
        scope: scope.into(),
        jobs: VecDeque::from([job]),
        under: Under::default(),
    });
    task::queue_in(vm, MAIN, run, Value::from_u32(id));
}
/// The first of them is done.
fn finish(vm: &mut Vm, id: u32) {
    let Some(q) = queue(page(vm), id) else { return };
    q.jobs.pop_front();
    q.under = Under::default();
    if q.jobs.is_empty() {
        registry(page(vm)).queues.retain(|q| q.id != id);
    } else {
        task::queue_in(vm, MAIN, run, Value::from_u32(id));
    }
}
/// Tells those who wait for the first one what came of it.
fn answer(vm: &mut Vm, id: u32, what: Outcome) {
    let Some(q) = queue(page(vm), id) else { return };
    if std::mem::replace(&mut q.under.settled, true) {
        return;
    }
    let waiting = q.jobs.front_mut().map(|j| std::mem::take(&mut j.waiting));
    for (r, promise) in waiting.unwrap_or_default() {
        vm.root(promise.into());
        settle(vm, r, promise, &what);
    }
}
fn fail(vm: &mut Vm, id: u32, name: &'static str, why: &str) {
    answer(vm, id, Outcome::Error(name, why.into()));
    let at = queue(page(vm), id).map(|q| (q.key.clone(), q.scope.clone()));
    // One that has never had a worker is as if it had not been made.
    if let Some((key, scope)) = at {
        let all = registry(page(vm));
        if let Some(of) = all.at(&key, &scope).filter(|r| r.newest().is_none()) {
            let of = of.id;
            all.all.retain(|r| r.id != of);
        }
    }
    finish(vm, id);
}
fn run(vm: &mut Vm, id: Value) -> Res<()> {
    let id = vm.to_uint32(id)?;
    let Some(q) = queue(page(vm), id) else {
        return Ok(());
    };
    let (key, scope) = (q.key.clone(), q.scope.clone());
    let Some(kind) = q.jobs.front().map(|j| j.kind.clone()) else {
        return Ok(());
    };
    match kind {
        Kind::Register { url, module, via } => register(vm, id, (key, scope), (url, module, via)),
        Kind::Update => {
            let all = registry(page(vm));
            let at = all
                .at(&key, &scope)
                .and_then(|r| Some((r.newest()?, r.via)));
            let newest = at.and_then(|(v, via)| {
                let v = all.see(v)?;
                Some((v.url.clone(), v.module, via))
            });
            match newest {
                Some(what) => fetch(vm, id, what),
                None => fail(vm, id, "TypeError", "There is nothing registered any more."),
            }
        }
        Kind::Unregister => {
            let found = registry(page(vm)).at(&key, &scope).map(|r| r.id);
            if let Some(of) = found {
                unregister(vm, &key, of);
            }
            answer(vm, id, Outcome::Bool(found.is_some()));
            finish(vm, id);
        }
    }
    Ok(())
}
fn register(
    vm: &mut Vm,
    id: u32,
    (key, scope): (String, String),
    (url, module, via): (String, bool, Via),
) {
    let all = registry(page(vm));
    let there = all.at(&key, &scope).map(|r| (r.id, r.newest(), r.via));
    if let Some((of, newest, old_via)) = there {
        let v = newest.and_then(|v| all.see(v));
        if v.is_some_and(|v| v.url == url && v.module == module) && old_via == via {
            answer(vm, id, Outcome::Registration(of));
            return finish(vm, id);
        }
    } else {
        if all.all.iter().filter(|r| r.key == key).count() >= MOST {
            return fail(
                vm,
                id,
                "QuotaExceededError",
                "The site has too many workers.",
            );
        }
        let of = all.next();
        all.all.push(Registration {
            id: of,
            key,
            scope,
            via,
            installing: None,
            waiting: None,
            active: None,
            gone: false,
            checked: 0.0,
            preload: false,
            preload_header: "true".into(),
            cookies: Default::default(),
        });
        page(vm).charge(500);
    }
    fetch(vm, id, (url, module, via));
}
fn now() -> f64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.map_or(0.0, |d| d.as_secs_f64())
}

// ---- Getting the scripts ----

/// Asks for the script of a worker, or for one that it imports. A page may have
/// wanted it that is gone by now, so it is asked for as by the site itself.
fn ask(vm: &mut Vm, id: u32, url: &str, file: Option<usize>) {
    let Some(q) = queue(page(vm), id) else { return };
    let from = q.jobs.front().map_or(String::new(), |j| j.from.clone());
    let (key, via, own) = (q.key.clone(), q.under.via, q.under.url.clone());
    let is_module = q.under.module;
    let mut request = Request::get(url);
    request.rank = Rank::Later;
    match file {
        None => {
            request.dest = "serviceworker";
            request.mode = Mode::SameOrigin;
            // A site may look at this to give nobody a worker who can only put
            // files there.
            let header = ("Service-Worker".to_string(), "script".to_string());
            request.headers.push(header);
            request.follow = false;
            request.told = from;
            // Modules are fetched without anybody being known.
            request.credentials &= !is_module;
        }
        Some(_) => {
            request.dest = "script";
            request.told = own;
            if is_module {
                // What a module brings in is fetched as what it is brought into.
                request.dest = "serviceworker";
                request.across("");
                request.credentials = false;
            }
        }
    }
    let is_kept = match file {
        None => via == Some(Via::All),
        Some(_) => via != Some(Via::None),
    };
    if !is_kept {
        let header = ("Cache-Control".to_string(), "max-age=0".to_string());
        request.headers.push(header);
        // Its server need not send again what is here already.
        if let Some(old) = file.is_none().then(|| known_script(vm, id)).flatten() {
            let names = [
                ("etag", "If-None-Match"),
                ("last-modified", "If-Modified-Since"),
            ];
            for (theirs, ours) in names {
                if let Some(v) = old.head.header(theirs) {
                    request.headers.push((ours.into(), v.into()));
                }
            }
        }
    }
    let p = page(vm);
    let request = crate::asker::sign_as(&key, request);
    let wire = p.wire.borrow_mut().start_for_page(request);
    p.wire.borrow_mut().stands_apart(wire);
    let coming = Coming {
        queue: id,
        file,
        head: Head::default(),
        body: Vec::new(),
    };
    registry(p).coming.insert(wire, coming);
}
/// The script that the newest worker of a queue's registration has, if a new one
/// would come from the same address.
fn known_script(vm: &mut Vm, id: u32) -> Option<Rc<Script>> {
    let q = queue(page(vm), id)?;
    let (key, scope) = (q.key.clone(), q.scope.clone());
    let (url, module) = (q.under.url.clone(), q.under.module);
    let all = registry(page(vm));
    let newest = all.at(&key, &scope)?.newest()?;
    let v = all.see(newest)?;
    if v.url != url || v.module != module {
        return None;
    }
    registry::script(vm, newest)
}
fn fetch(vm: &mut Vm, id: u32, (url, module, via): (String, bool, Via)) {
    if let Some(q) = queue(page(vm), id) {
        q.under.url.clone_from(&url);
        q.under.module = module;
        q.under.via = Some(via);
    }
    ask(vm, id, &url, None);
}
/// Something arrived. True when it was for one of these.
pub fn arrived(vm: &mut Vm, wire: u64, what: &Arrival) -> bool {
    if registry::known(page(vm)).is_none_or(|a| a.coming.is_empty()) {
        return false;
    }
    let all = registry(page(vm));
    let Some(c) = all.coming.get_mut(&wire) else {
        return false;
    };
    let failed = match what {
        Arrival::Sent(_) | Arrival::Picture(..) => return true,
        Arrival::Head(h) => {
            c.head = h.clone();
            return true;
        }
        Arrival::Data(d) => {
            c.body.extend_from_slice(d);
            page(vm).charge(d.len());
            return true;
        }
        Arrival::Done => None,
        Arrival::Failed(why) => Some(why.clone()),
    };
    let Some(c) = all.coming.remove(&wire) else {
        return true;
    };
    let got = match failed {
        None => Ok((c.head, c.body)),
        Some(why) => Err(why),
    };
    match c.file {
        None => own_came(vm, c.queue, got),
        Some(at) => file_came(vm, c.queue, at, got),
    }
    true
}
/// The scope that a script can have at most: what is beside it and below, or
/// what its server says.
fn widest(url: &Url, head: &Head) -> Option<String> {
    let allowed = head.header("service-worker-allowed").unwrap_or("./");
    let to = Url::parse(allowed.trim(), Some(url))?;
    (to.origin() == url.origin()).then(|| to.pathname())
}
fn check(
    url: &str,
    scope: &str,
    got: Got,
    is_update: bool,
) -> Result<(Head, Vec<u8>), (&'static str, String)> {
    let (mut head, body) = got.map_err(|why| ("TypeError", why))?;
    if head.url.is_empty() {
        head.url = url.into();
    }
    // Who can lead one address of a site to another must not be able to put a
    // worker there.
    if matches!(head.status, 300..=399) || crate::csp::went_on(url, &head.url) {
        let why = "The script is somewhere else.";
        // The page has done nothing wrong that only wants a newer one.
        let name = if is_update {
            "TypeError"
        } else {
            "SecurityError"
        };
        return Err((name, why.into()));
    }
    if !(200..300).contains(&head.status) {
        let why = format!("The script could not be loaded: {}.", head.status);
        return Err(("TypeError", why));
    }
    if !crate::script::is_script_file(&head) {
        let why = "The script does not have the type of one.";
        return Err(("SecurityError", why.into()));
    }
    let parsed = Url::parse(url, None).zip(Url::parse(scope, None));
    let fits = parsed.is_some_and(|(url, scope)| {
        widest(&url, &head).is_some_and(|most| scope.pathname().starts_with(&most))
    });
    if !fits {
        let why = "The scope is not below the script, and its server does not allow it.";
        return Err(("SecurityError", why.into()));
    }
    Ok((head, body))
}
fn own_came(vm: &mut Vm, id: u32, got: Got) {
    let Some(q) = queue(page(vm), id) else { return };
    let (key, scope) = (q.key.clone(), q.scope.clone());
    let (url, module) = (q.under.url.clone(), q.under.module);
    let is_update = q.jobs.front().is_some_and(|j| j.kind == Kind::Update);
    let is_same = got.as_ref().is_ok_and(|g| g.0.status == 304);
    let known = is_same.then(|| known_script(vm, id)).flatten();
    let got = match known {
        Some(old) => Ok((old.head.clone(), old.body.clone())),
        None => got,
    };
    let got = match check(&url, &scope, got, is_update) {
        Ok(got) => got,
        Err((name, why)) => return fail(vm, id, name, &why),
    };
    let all = registry(page(vm));
    let Some(newest) = all.at(&key, &scope).map(|r| r.newest()) else {
        return fail(vm, id, "TypeError", "It was unregistered meanwhile.");
    };
    let same = newest.filter(|&v| {
        let v = all.see(v);
        v.is_some_and(|v| v.url == url && v.module == module)
    });
    let old = same.and_then(|v| registry::script(vm, v));
    let old = old.filter(|s| s.body == got.1);
    let Some(q) = queue(page(vm), id) else { return };
    q.under.got = Some(got);
    let Some(old) = old else {
        return try_new(vm, id);
    };
    q.under.left = old.files.len();
    if old.files.is_empty() {
        return unchanged(vm, id);
    }
    for (i, f) in old.files.iter().enumerate() {
        ask(vm, id, &f.url, Some(i));
    }
}
fn file_came(vm: &mut Vm, id: u32, at: usize, got: Got) {
    let Some(q) = queue(page(vm), id) else { return };
    let (key, scope) = (q.key.clone(), q.scope.clone());
    let newest = registry(page(vm)).at(&key, &scope).and_then(|r| r.newest());
    let old = newest.and_then(|v| registry::script(vm, v));
    let Some(old) = old.as_ref().and_then(|s| s.files.get(at)) else {
        return fail(vm, id, "TypeError", "It was unregistered meanwhile.");
    };
    let is_kind =
        |h: &Head| crate::script::is_script_file(h) || h.kind().as_ref() == Some(&old.kind);
    let good = got
        .ok()
        .filter(|(h, _)| (200..300).contains(&h.status) && is_kind(h));
    let new = good.map(|(head, body)| {
        let (text, _) = encoding_rs::UTF_8.decode_with_bom_removal(&body);
        Import {
            kind: head.kind().unwrap_or_default(),
            muted: old.muted || crate::url::origin(&head.url) != crate::url::origin(&old.from),
            from: head.url,
            text: text.into(),
            url: old.url.clone(),
        }
    });
    let Some(q) = queue(page(vm), id) else { return };
    match new {
        Some(f) => {
            q.under.changed |= f.text != old.text;
            q.under.files.push(f);
        }
        // One that cannot be had now is no reason to take away a worker that
        // has it.
        None => q.under.missing.push(old.url.clone()),
    }
    q.under.left = q.under.left.saturating_sub(1);
    if q.under.left > 0 {
        return;
    }
    match q.under.changed {
        true => try_new(vm, id),
        false => unchanged(vm, id),
    }
}
/// The worker is what its site has now.
fn unchanged(vm: &mut Vm, id: u32) {
    let Some(q) = queue(page(vm), id) else { return };
    let (key, scope, via) = (q.key.clone(), q.scope.clone(), q.under.via);
    let found = registry(page(vm)).at(&key, &scope).map(|r| {
        r.checked = now();
        r.via = via.unwrap_or(r.via);
        r.id
    });
    registry::save(vm, &key);
    if let Some(of) = found {
        answer(vm, id, Outcome::Registration(of));
    }
    finish(vm, id);
}

// ---- A new worker ----

fn try_new(vm: &mut Vm, id: u32) {
    let Some(q) = queue(page(vm), id) else { return };
    let Some((head, body)) = q.under.got.take() else {
        return;
    };
    let files = std::mem::take(&mut q.under.files);
    let missing = std::mem::take(&mut q.under.missing);
    let (key, scope) = (q.key.clone(), q.scope.clone());
    let (url, module) = (q.under.url.clone(), q.under.module);
    let all = registry(page(vm));
    let Some(of) = all.at(&key, &scope).map(|r| r.id) else {
        return fail(vm, id, "TypeError", "It was unregistered meanwhile.");
    };
    let version = all.next();
    let script = Script {
        head,
        body,
        files,
        missing,
    };
    let size = script.size();
    all.versions.push(Version {
        id: version,
        of,
        url,
        module,
        state: State::Parsed,
        script: Some(Rc::new(script)),
        skips: false,
        worker: None,
        listens: None,
        rest: None,
        size,
        routes: Default::default(),
    });
    if let Some(q) = queue(page(vm), id) {
        q.under.version = Some(version);
    }
    page(vm).charge(500 + size);
    start(vm, version);
}
/// Runs the script of a worker.
pub fn start(vm: &mut Vm, version: u32) {
    let script = registry::script(vm, version);
    let all = registry(page(vm));
    let Some(v) = all.version(version) else {
        return;
    };
    if v.worker.is_some() {
        return;
    }
    let (url, module, state) = (v.url.clone(), v.module, v.state);
    let key = all.owner(version).map(|r| r.key.clone());
    let worker = script.zip(key).and_then(|(script, key)| {
        let plan = crate::workers::Service {
            version,
            url,
            module,
            key,
            script,
            is_new: state < State::Installed,
        };
        crate::workers::begin_service(vm, plan)
    });
    match worker {
        Some(_) => {
            if let Some(v) = registry(page(vm)).version(version) {
                v.worker = worker;
            }
        }
        None => ended(page(vm), version),
    }
}
/// The script of a worker has run to its end for the first time since it was
/// started.
pub fn ran(vm: &mut Vm, version: u32) {
    let g = vm.global;
    let listens = crate::event::is_heard_at(vm, g, "fetch");
    let Some(v) = registry(page(vm)).version(version) else {
        return;
    };
    // What it listens to later than this was never promised to be heard.
    if v.listens.is_none() {
        v.listens = Some(listens);
    }
    if v.state == State::Parsed {
        task::queue_in(vm, MAIN, install, Value::from_u32(version));
    }
    events::run(vm, version);
}
fn install(vm: &mut Vm, version: Value) -> Res<()> {
    let version = vm.to_uint32(version)?;
    let Some(q) = queue_trying(page(vm), version) else {
        return Ok(());
    };
    let (id, via) = (q.id, q.under.via);
    let Some(r) = registry(page(vm)).owner(version) else {
        return Ok(());
    };
    r.via = via.unwrap_or(r.via);
    let of = r.id;
    objects::set_slot(vm, of, Slot::Installing, Some(version));
    objects::set_state(vm, version, State::Installing);
    answer(vm, id, Outcome::Registration(of));
    objects::found(vm, of);
    if !events::send(vm, version, What::Install) {
        installed(vm, version, false);
    }
    Ok(())
}
pub fn installed(vm: &mut Vm, version: u32, mut fine: bool) {
    let Some(id) = queue_trying(page(vm), version).map(|q| q.id) else {
        return;
    };
    let all = registry(page(vm));
    let Some((of, key, old)) = all.owner(version).map(|r| (r.id, r.key.clone(), r.waiting)) else {
        return finish(vm, id);
    };
    if fine {
        keep_files(vm, version);
        let used = super::shelf::used(vm, &key) + crate::idb::used(vm, &key);
        fine = used <= crate::idb::quota(vm);
    }
    if !fine {
        // Whoever hears that it has failed does not find it any more.
        objects::set_slot(vm, of, Slot::Installing, None);
        objects::set_state(vm, version, State::Redundant);
        drop_version(vm, version);
        let all = registry(page(vm));
        if all.get(of).is_some_and(|r| r.newest().is_none()) {
            all.all.retain(|r| r.id != of);
        }
        return finish(vm, id);
    }
    if let Some(old) = old {
        objects::set_state(vm, old, State::Redundant);
        drop_version(vm, old);
        registry::drop_scripts(vm, &key, &[old]);
    }
    objects::set_slot(vm, of, Slot::Waiting, Some(version));
    objects::set_slot(vm, of, Slot::Installing, None);
    objects::set_state(vm, version, State::Installed);
    if let Some(r) = registry(page(vm)).get(of) {
        r.checked = now();
    }
    let is_gone = registry(page(vm)).get(of).is_none_or(|r| r.gone);
    if !is_gone && !registry::save_script(vm, &key, version) {
        // It works for as long as the page lasts.
        page(vm)
            .console
            .push("There is no room to keep the site's worker.".into());
    }
    finish(vm, id);
    look_again(page(vm), of);
}
/// What a worker has imported belongs to it from now on.
fn keep_files(vm: &mut Vm, version: u32) {
    let Some(worker) = registry(page(vm)).see(version).and_then(|v| v.worker) else {
        return;
    };
    let files: Vec<Import> = crate::workers::imported(page(vm), worker);
    let Some(v) = registry(page(vm)).version(version) else {
        return;
    };
    let Some(old) = &v.script else { return };
    let script = Script {
        head: old.head.clone(),
        body: old.body.clone(),
        files,
        missing: Vec::new(),
    };
    v.size = script.size();
    v.script = Some(Rc::new(script));
}
/// Ends a worker and lets go of what it consists of.
fn drop_version(vm: &mut Vm, version: u32) {
    end(page(vm), version);
    if let Some(v) = registry(page(vm)).version(version) {
        v.state = State::Redundant;
        v.script = None;
        v.size = 0;
    }
}
/// Whether a worker has nothing to do that anybody waits for.
pub fn is_idle(p: &mut Page, version: u32) -> bool {
    let all = registry(p);
    let is_ready = all
        .see(version)
        .is_some_and(|v| v.state >= State::Installed);
    is_ready && !all.events.iter().any(|e| e.version == version)
}
pub fn end(p: &mut Page, version: u32) {
    let worker = registry(p).version(version).and_then(|v| v.worker);
    if let Some(w) = worker {
        crate::workers::end_service(p, w);
    }
}
/// A worker does not run any more, whoever has ended it, or could not begin.
pub fn ended(p: &mut Page, version: u32) {
    let Some(v) = registry(p).version(version) else {
        return;
    };
    v.worker = None;
    let timer = v.rest.take();
    let is_new = v.state == State::Parsed;
    if let Some(t) = timer {
        p.tasks.add(MAIN, stop_timer, Value::from_u32(t));
    }
    if is_new {
        p.tasks.add(MAIN, fell, Value::from_u32(version));
    }
    events::gone(p, version);
}
fn stop_timer(vm: &mut Vm, t: Value) -> Res<()> {
    let t = vm.to_uint32(t)?;
    task::cancel(vm, t);
    Ok(())
}
/// The script of a new worker did not run to its end.
fn fell(vm: &mut Vm, version: Value) -> Res<()> {
    let version = vm.to_uint32(version)?;
    if let Some(id) = queue_trying(page(vm), version).map(|q| q.id) {
        drop_version(vm, version);
        fail(vm, id, "TypeError", "The script failed.");
    }
    Ok(())
}

// ---- Taking over ----

/// Sees whether a registration can go on now: one that is unregistered ends
/// when nobody needs it any more, and a worker that waits follows the old one.
pub fn look_again(p: &mut Page, of: u32) {
    p.tasks.add(MAIN, see_to, Value::from_u32(of));
}
fn see_to(vm: &mut Vm, of: Value) -> Res<()> {
    let of = vm.to_uint32(of)?;
    let all = registry(page(vm));
    let Some(r) = all.get(of) else { return Ok(()) };
    let (gone, active, waiting, installing) = (r.gone, r.active, r.waiting, r.installing);
    let is_busy = |v: Option<u32>| v.is_some_and(|v| all.events.iter().any(|e| e.version == v));
    let (used, busy) = (all.is_used(of), is_busy(active));
    if gone {
        if !used && !busy && !is_busy(waiting) && !is_busy(installing) {
            clear(vm, of);
        }
        return Ok(());
    }
    let Some(next) = waiting else { return Ok(()) };
    let state = |v: Option<u32>| v.and_then(|v| all.see(v)).map(|v| v.state);
    if state(active) == Some(State::Activating) {
        return Ok(());
    }
    let skips = all.see(next).is_some_and(|v| v.skips);
    if active.is_none() || !busy && (!used || skips) {
        activate(vm, of, active, next);
    }
    Ok(())
}
fn activate(vm: &mut Vm, of: u32, old: Option<u32>, new: u32) {
    let Some(key) = registry(page(vm)).get(of).map(|r| r.key.clone()) else {
        return;
    };
    if let Some(old) = old {
        objects::set_state(vm, old, State::Redundant);
        drop_version(vm, old);
        registry::drop_scripts(vm, &key, &[old]);
    }
    objects::set_slot(vm, of, Slot::Active, Some(new));
    objects::set_slot(vm, of, Slot::Waiting, None);
    objects::set_state(vm, new, State::Activating);
    registry::save(vm, &key);
    let mut served = Vec::new();
    for c in &mut registry(page(vm)).clients {
        if c.by.is_some() && c.by == old {
            c.by = Some(new);
            served.push(c.realm);
        }
    }
    objects::tell_ready(vm, of);
    for r in served {
        objects::other_controller(vm, r);
    }
    if !events::send(vm, new, What::Activate) {
        activated(vm, new);
    }
}
pub fn activated(vm: &mut Vm, version: u32) {
    let all = registry(page(vm));
    if all
        .see(version)
        .is_none_or(|v| v.state != State::Activating)
    {
        return;
    }
    objects::set_state(vm, version, State::Activated);
    events::run(vm, version);
    if let Some(of) = registry(page(vm)).owner(version).map(|r| r.id) {
        look_again(page(vm), of);
    }
}
fn unregister(vm: &mut Vm, key: &str, of: u32) {
    let Some(r) = registry(page(vm)).get(of) else {
        return;
    };
    let workers: Vec<u32> = [r.installing, r.waiting, r.active]
        .into_iter()
        .flatten()
        .collect();
    // Those it still serves go on with what is here.
    for &v in &workers {
        registry::script(vm, v);
    }
    if let Some(r) = registry(page(vm)).get(of) {
        r.gone = true;
    }
    registry::save(vm, key);
    registry::drop_scripts(vm, key, &workers);
    look_again(page(vm), of);
}
/// Takes away all registrations of a site, also those that somebody is still
/// served by: what the site keeps here is cleared, and its workers would only
/// bring it back.
///
/// Nobody finds them from here on. The workers end a little later, as one of
/// them may have asked for just the answer that clears them.
pub fn unregister_all(vm: &mut Vm, key: &str) {
    let all = registry(page(vm));
    let is_busy = all.queues.iter().any(|q| q.key == key);
    let mut gone = Vec::new();
    for r in all.all.iter_mut().filter(|r| r.key == key) {
        r.gone = true;
        gone.push(r.id);
    }
    if !gone.is_empty() {
        registry::save(vm, key);
    } else if !is_busy {
        return;
    }
    let mut job = vec![vm.new_str(key)];
    job.extend(gone.into_iter().map(Value::from_u32));
    let job = vm.new_array(job);
    task::queue_in(vm, MAIN, end_all, job.into());
}
fn end_all(vm: &mut Vm, job: Value) -> Res<()> {
    let job = vm.collect(job)?;
    let key = vm.to_text(job[0])?.to_string();
    // What has not begun yet sees for itself what is left when its turn comes.
    let queues = registry(page(vm)).queues.iter();
    let begun = queues.filter(|q| q.key == key && !q.under.url.is_empty());
    let begun: Vec<_> = begun.map(|q| (q.id, q.under.version)).collect();
    for (id, tried) in begun {
        ask_no_more(page(vm), id);
        fail(vm, id, "AbortError", "What the site keeps was cleared.");
        if let Some(version) = tried {
            drop_version(vm, version);
        }
    }
    for of in &job[1..] {
        let of = vm.to_uint32(*of)?;
        let Some(r) = registry(page(vm)).get(of) else {
            continue;
        };
        let workers: Vec<u32> = [r.installing, r.waiting, r.active]
            .into_iter()
            .flatten()
            .collect();
        let mut served = Vec::new();
        for c in &mut registry(page(vm)).clients {
            if c.by.is_some_and(|by| workers.contains(&by)) {
                c.by = None;
                served.push(c.realm);
            }
        }
        clear(vm, of);
        for r in served {
            objects::other_controller(vm, r);
        }
    }
    Ok(())
}
/// Nobody wants the scripts any more that are on their way for a queue.
fn ask_no_more(p: &mut Page, id: u32) {
    let mut wires = Vec::new();
    registry(p).coming.retain(|&wire, c| {
        if c.queue == id {
            wires.push(wire);
        }
        c.queue != id
    });
    for wire in wires {
        p.wire.borrow_mut().cancel(wire);
    }
}
/// Ends all workers of a registration that is over.
fn clear(vm: &mut Vm, of: u32) {
    let mut all = Vec::new();
    // Whoever hears of the end of one finds none of them there any more.
    for slot in registry::SLOTS {
        let v = registry(page(vm)).get(of).and_then(|r| *r.slot(slot));
        if let Some(v) = v {
            objects::set_slot(vm, of, slot, None);
            all.push(v);
        }
    }
    for v in all {
        objects::set_state(vm, v, State::Redundant);
        drop_version(vm, v);
    }
    registry(page(vm)).all.retain(|r| r.id != of);
}

// ---- Now and then ----

/// Looks for a new script of the worker whose scope a page is in, unless that
/// was done today.
pub fn check_age(vm: &mut Vm, r: RealmId) {
    let Some(v) = server_of(page(vm), r) else {
        return;
    };
    let Some(reg) = registry(page(vm)).owner(v) else {
        return;
    };
    if (now() - reg.checked).abs() < FRESH {
        return;
    }
    let of = reg.id;
    vm.in_realm(MAIN, |vm| {
        task::after(vm, PAUSE, look_for_update, Value::from_u32(of));
    });
}
/// How many milliseconds a page has to itself before that.
const PAUSE: f64 = 5000.0;
/// The page of a frame, or of a window that a page has opened, is on its way.
/// Its site may have mended its worker meanwhile, and one that breaks all of
/// its pages has no other way to be rid of it.
pub fn page_sets_out(vm: &mut Vm, around: Option<RealmId>, url: &str) {
    let p = page(vm);
    if registry::known(p).is_none_or(|a| a.all.is_empty()) {
        return;
    }
    let Some(key) = registry::key_in(p, around, url) else {
        return;
    };
    let all = registry(p);
    let of = all.matching(&key, url).filter(|r| r.active.is_some());
    let Some(of) = of.map(|r| r.id).filter(|of| !all.looking.contains(of)) else {
        return;
    };
    all.looking.push(of);
    vm.in_realm(MAIN, |vm| {
        task::after(vm, SOON, look_for_update, Value::from_u32(of));
    });
}
/// How many milliseconds the page of a frame has to itself before that.
const SOON: f64 = 1000.0;
fn look_for_update(vm: &mut Vm, of: Value) -> Res<()> {
    let of = vm.to_uint32(of)?;
    registry(page(vm)).looking.retain(|&r| r != of);
    let Some(r) = registry(page(vm)).get(of).filter(|r| !r.gone) else {
        return Ok(());
    };
    let (key, scope) = (r.key.clone(), r.scope.clone());
    let job = Job {
        kind: Kind::Update,
        from: String::new(),
        waiting: Vec::new(),
    };
    add(vm, &key, &scope, job);
    Ok(())
}
/// Whether a header can have this for a value.
pub fn is_header_value(s: &str) -> bool {
    headers::is_value(s) && s.chars().all(|c| u32::from(c) < 256)
}
