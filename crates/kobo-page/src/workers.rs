//! Workers: scripts that a page has run beside its own.
//!
//! The reader starts no threads for them. A worker is a realm of the page's
//! engine with a global object of its own, and it runs in turns: each time the
//! page has nothing to do, one worker does one thing. What takes long is put
//! aside in the middle and goes on in a later turn, so a worker holds up
//! neither the page nor whoever taps on it. A call that has to wait for the
//! network, such as `importScripts`, is put aside in the same way.
//!
//! The memory is the page's too. When there is not enough for both the workers
//! end first.

mod scope;
#[cfg(feature = "offline")]
mod service;
#[cfg(feature = "offline")]
pub use service::{
    begin_service, end_service, has_module, imported, keep_module, kept_module, open_realm, realms,
    sort_at, Service,
};

use crate::budget::TASK;
use crate::cloning::{write, Message};
use crate::embedding::Embeds;
use crate::error::dom_error;
use crate::event::{trusted, Target, CANCELABLE, ERROR_EVENT, EVENT_TARGET, QUIET};
use crate::fetch::load::{Answer, Ask, Awaited, Stage};
use crate::handler::on;
use crate::idl::{construct, illegal_this, need, op, plain_data, ro, Interface, INTERFACE};
use crate::modules::{For, Found, How, Known};
use crate::net::{Arrival, Head, Mode, Request};
use crate::page::{page, Page, Part};
use crate::rest::{opened, Aside};
use crate::task::Run;
use crate::trusted::{comply_as, Kind as Trusted};
use crate::windows::{Origin, MAIN};
use crate::{conv, messaging, script, task};
use kobo_js::agents::Ticket;
use kobo_js::{Call, Ended, Marker, Obj, RealmId, Res, Script, Value, Vm};
use std::any::Any;
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;
use std::time::{Duration, Instant};

pub static WORKER: Interface = Interface {
    name: "Worker",
    parent: Some(&EVENT_TARGET),
    make: Some((1, |vm, c| make(vm, c, false))),
    attrs: &[on("onmessage"), on("onmessageerror"), on("onerror")],
    methods: &[
        op("terminate", 0, |vm, c| {
            let id = this(vm, c)?;
            let p = page(vm);
            end(p, id);
            remove(p, id);
            Ok(Value::UNDEFINED)
        }),
        op("postMessage", 1, post_to_worker),
    ],
    ..INTERFACE
};
pub static SHARED_WORKER: Interface = Interface {
    name: "SharedWorker",
    parent: Some(&EVENT_TARGET),
    make: Some((1, |vm, c| make(vm, c, true))),
    attrs: &[
        ro("port", |vm, c| match vm.host_data::<SharedObject>(c.this) {
            Some(s) => Ok(s.0.into()),
            None => illegal_this(vm),
        }),
        on("onerror"),
    ],
    ..INTERFACE
};
/// What `new Worker` gives, with the worker's number.
struct Object(u32);
plain_data!(Object);
struct SharedObject(Obj);
impl kobo_js::data::HostData for SharedObject {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        m.object(self.0);
    }
}

/// So many are there at once. Most pages want one or two. What they keep is
/// weighed besides, so that few large ones find no room for more either.
const MOST: usize = 24;
/// How long a worker goes on before something else has a turn, once the page is
/// there and while it still loads.
const SLICE: Duration = Duration::from_millis(100);
const SLICE_BEFORE: Duration = Duration::from_millis(25);
/// A page that never rests waits for one such turn after so long.
const HUNGER: Duration = Duration::from_secs(1);
/// All workers together may keep one part in so many of what the page may, and
/// are weighed when they have made one part in so many of that.
const SHARE: usize = 4;
const WEIGHED: usize = 4;
/// How often a worker may be ended in the middle of something, and how much
/// longer than a turn of the page one thing it does may take in all.
const CHANCES: u32 = 3;
const PATIENCE: u32 = 4;
/// How long a shared worker goes on that wants to outlive those who have it, so
/// that the next page of its site finds it as the last one has left it.
const LINGERS: Duration = Duration::from_secs(30);
/// How many files are fetched because a script names them.
const FILES: usize = 64;

enum Kind {
    Dedicated(Obj),
    /// Those who have got hold of it, with their windows, the first one having
    /// asked for it.
    Shared(Vec<(Obj, RealmId)>),
    /// Nobody has this one. The number is what [`crate::offline`] knows it by.
    #[cfg(feature = "offline")]
    Service(u32),
}
enum Inbound {
    Message(Message),
    Connect(Message),
}
enum Outbound {
    Message(Message),
    /// An error that nobody has dealt with inside.
    Error {
        message: String,
        told: String,
        place: (String, u32, u32),
    },
    /// Its script could not be had, for this reason.
    Failed(String),
}
/// A file for `importScripts`.
enum File {
    Coming,
    Missing,
    Here {
        text: Rc<str>,
        /// Where it came from in the end.
        from: String,
        /// It is another site's, which nobody may learn anything of by its
        /// errors.
        muted: bool,
        /// The type that its server gave it.
        #[cfg(feature = "offline")]
        kind: String,
    },
}
/// What a script that was put aside waits for.
enum Wait {
    /// Its next turn.
    Rest,
    /// These files, each of which runs before the next one. The error tells
    /// where they were asked for, in case one fails.
    Files(VecDeque<String>, Value),
    Request(Box<Asked>),
    /// Another script that wakes it at its place in shared memory, or this
    /// moment.
    Woken(Ticket, Option<Instant>),
}
impl Wait {
    fn trace(&self, m: &mut Marker) {
        match self {
            Wait::Rest | Wait::Woken(..) => {}
            Wait::Files(_, v) => m.value(*v),
            Wait::Request(a) => m.object(a.object),
        }
    }
}
struct Asked {
    object: Obj,
    load: Awaited,
    got: Option<Result<(Answer, Vec<u8>), String>>,
    until: Option<Instant>,
}
struct Layer {
    aside: Aside,
    wait: Wait,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    /// Its script or a file that this names is under way.
    Loading,
    /// The script runs for the first time, after which messages are heard.
    First,
    Open,
    /// Only what it has sent is left of it.
    Over,
}

struct Worker {
    id: u32,
    name: String,
    /// The address its script came from, and the one it was asked for.
    url: String,
    asked_for: String,
    module: bool,
    credentials: usize,
    kind: Kind,
    /// The window or worker that has made it.
    owner: RealmId,
    /// Others who have connected to it, for one that is shared.
    more: Vec<RealmId>,
    /// It is to outlive those who have it, and until when it does once all of
    /// them have gone.
    lingers: bool,
    until: Option<Instant>,
    /// Whose worker it is, which is not what it is itself when its script is in
    /// its address.
    site: Origin,
    origin: Origin,
    /// Under which name its maker keeps things. A shared one is not the same
    /// below another site.
    place: String,
    secure: bool,
    /// Its page or its own server says what it may ask for.
    ruled: bool,
    /// The script, until it is over for the first time.
    source: Option<(Head, Vec<u8>)>,
    state: State,
    /// `close()` was called.
    closing: bool,
    realm: Option<RealmId>,
    global: Obj,
    inbox: VecDeque<Inbound>,
    outbox: VecDeque<Outbound>,
    /// What came for it from the network.
    arrived: VecDeque<(u64, Arrival)>,
    /// Scripts that were put aside, each of which has called the next one.
    layers: Vec<Layer>,
    files: HashMap<String, File>,
    /// What blocking requests of the first run gave when it was begun before.
    answers: Vec<Result<(Answer, Vec<u8>), String>>,
    answered: usize,
    /// So far nobody has seen anything of what it does: it can begin again.
    unseen: bool,
    /// The first run has to begin again once this is there.
    again: bool,
    /// Tasks for others from before anybody was to see something.
    held: Vec<(RealmId, Run, Value)>,
    /// How many lines the console had at the beginning.
    console: usize,
    /// How long it has been at what it does now.
    spent: Duration,
    overlong: u32,
    /// Nothing happens in it unless somebody sends it something.
    idle: bool,
    /// Its script has never run before, see [`service`].
    #[cfg(feature = "offline")]
    is_new: bool,
    /// Those of its files that it has asked for, and not only been given.
    #[cfg(feature = "offline")]
    used: std::collections::HashSet<String>,
}
impl Worker {
    fn new(id: u32, kind: Kind, owner: RealmId, site: Origin, origin: Origin) -> Worker {
        Worker {
            id,
            name: String::new(),
            asked_for: String::new(),
            url: String::new(),
            module: false,
            credentials: SAME_SITE,
            kind,
            owner,
            more: Vec::new(),
            lingers: false,
            until: None,
            site,
            origin,
            place: String::new(),
            secure: false,
            ruled: false,
            source: None,
            state: State::Loading,
            closing: false,
            realm: None,
            global: Obj::NONE,
            inbox: VecDeque::new(),
            outbox: VecDeque::new(),
            arrived: VecDeque::new(),
            layers: Vec::new(),
            files: HashMap::new(),
            answers: Vec::new(),
            answered: 0,
            unseen: true,
            again: false,
            held: Vec::new(),
            console: 0,
            spent: Duration::ZERO,
            overlong: 0,
            idle: false,
            #[cfg(feature = "offline")]
            is_new: false,
            #[cfg(feature = "offline")]
            used: Default::default(),
        }
    }
    fn is_alive(&self) -> bool {
        self.state != State::Over
    }
    /// Something is missing for it to begin, or to begin again.
    fn is_loading(&self) -> bool {
        self.source.is_none() || self.files.values().any(|f| matches!(f, File::Coming))
    }
    fn trace(&self, m: &mut Marker) {
        for l in &self.layers {
            l.aside.trace(m);
            l.wait.trace(m);
        }
        self.held.iter().for_each(|h| m.value(h.2));
    }
    fn weigh(&self) -> usize {
        let inbox = self.inbox.iter().map(|m| match m {
            Inbound::Message(m) | Inbound::Connect(m) => m.weigh(),
        });
        let outbox = self.outbox.iter().map(|m| match m {
            Outbound::Message(m) => m.weigh(),
            _ => 500,
        });
        let arrived = self.arrived.iter().map(|a| match &a.1 {
            Arrival::Data(d) => 100 + d.len(),
            _ => 500,
        });
        let files = self.files.values().map(|f| match f {
            File::Here { text, .. } => 200 + text.len(),
            _ => 200,
        });
        let answers = self.answers.iter().map(|a| match a {
            Ok((_, body)) => 500 + body.len(),
            Err(_) => 100,
        });
        inbox
            .chain(outbox)
            .chain(arrived)
            .chain(files)
            .chain(answers)
            .sum::<usize>()
            + self.source.as_ref().map_or(0, |s| s.1.len())
            + self.layers.iter().map(|l| l.aside.weigh()).sum::<usize>()
            + self.held.len() * TASK
            + 1000
    }
}

/// Something that is fetched for a worker, and what has come of it.
struct Fetch {
    worker: u32,
    what: Wanted,
    head: Head,
    body: Vec<u8>,
}
enum Wanted {
    Script,
    File(String),
    /// What the topmost script waits for.
    Answer,
    /// The same for a script that has to begin again to get it.
    Again(Box<Awaited>),
}

#[derive(Default)]
struct Workers {
    all: Vec<Worker>,
    last: u32,
    /// The one whose turn it is.
    running: Option<u32>,
    /// The one that had the last turn.
    served: u32,
    /// Since when one waits for its turn.
    hungry: Option<Instant>,
    /// What all of them kept when they were weighed, and what they have made
    /// since.
    size: usize,
    since: usize,
    fetches: HashMap<u64, Fetch>,
    /// What the script waits for that is being put aside.
    asked: Option<Wait>,
    /// Workers that nobody can reach any more.
    lost: Vec<u32>,
    /// Where the functions begin that every worker's realm has.
    natives: Option<usize>,
}
impl Workers {
    fn get(&mut self, id: u32) -> Option<&mut Worker> {
        self.all.iter_mut().find(|w| w.id == id)
    }
    fn at(&self, r: RealmId) -> Option<&Worker> {
        self.all.iter().find(|w| w.realm == Some(r))
    }
}
impl Part for Workers {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        for w in &self.all {
            if w.realm.is_some() {
                m.object(w.global);
            }
            // One that may say something is wanted for that alone.
            if !w.idle || !w.outbox.is_empty() {
                match &w.kind {
                    Kind::Dedicated(o) => m.object(*o),
                    Kind::Shared(all) => all.iter().for_each(|o| m.object(o.0)),
                    #[cfg(feature = "offline")]
                    Kind::Service(_) => {}
                }
            }
            w.trace(m);
        }
        self.asked.iter().for_each(|w| w.trace(m));
    }
    fn weigh(&self) -> usize {
        let fetches = self.fetches.values().map(|f| 500 + f.body.len());
        self.all.iter().map(Worker::weigh).chain(fetches).sum()
    }
    fn swept(&mut self, m: &Marker) {
        for w in &mut self.all {
            match &mut w.kind {
                Kind::Dedicated(o) if !m.has_object(*o) => self.lost.push(w.id),
                Kind::Dedicated(_) => {}
                Kind::Shared(all) => all.retain(|o| m.has_object(o.0)),
                #[cfg(feature = "offline")]
                Kind::Service(_) => {}
            }
        }
    }
}
fn workers(p: &mut Page) -> &mut Workers {
    p.part()
}
fn known(p: &Page) -> Option<&Workers> {
    p.part_ref()
}

// ---- What others ask ----

/// Whether a window has a worker that goes on.
pub fn has_owner(p: &Page, r: RealmId) -> bool {
    let mut all = known(p).into_iter().flat_map(|w| &w.all);
    all.any(|w| w.is_alive() && (w.owner == r || w.more.contains(&r)))
}

/// What a realm knows about being a worker's.
#[derive(Default)]
struct Scope {
    worker: u32,
    secure: bool,
    shared: bool,
    service: bool,
    singles: Vec<Obj>,
}
impl Part for Scope {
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
        self.singles.iter().for_each(|&o| m.object(o));
    }
}
/// Whether what runs is a worker and not a window.
pub fn is_worker(vm: &mut Vm) -> bool {
    page(vm).part_ref::<Scope>().is_some()
}
/// Whether the page of a worker is one that nobody can have changed. `None` for
/// a window.
pub fn is_secure(vm: &mut Vm) -> Option<bool> {
    page(vm).part_ref::<Scope>().map(|s| s.secure)
}
/// Whether what runs is a worker that several pages may have in common.
pub fn is_shared(vm: &mut Vm) -> bool {
    page(vm).part_ref::<Scope>().is_some_and(|s| s.shared)
}
/// Whether what runs is a service worker.
#[cfg(feature = "offline")]
pub fn is_service(vm: &mut Vm) -> bool {
    page(vm).part_ref::<Scope>().is_some_and(|s| s.service)
}
/// Whether an interface is for whoever runs now.
pub fn shows(vm: &mut Vm, name: &str) -> bool {
    #[cfg(feature = "gl")]
    if name.starts_with("WebGL") && name != "WebGLContextEvent" {
        return true;
    }
    #[cfg(feature = "offline")]
    if crate::offline::NAMES.contains(&name) {
        return true;
    }
    #[cfg(feature = "offline")]
    if is_service(vm) {
        let is_own = crate::offline::SERVICE_NAMES.contains(&name);
        return is_own || scope::NAMES.contains(&name) && !scope::NOT_SERVICE.contains(&name);
    }
    !is_worker(vm) || scope::NAMES.contains(&name)
}
/// In whose turns the scripts of a realm run: 0 for the page, whose windows
/// share them, or the number of the worker.
pub fn turn_in(vm: &mut Vm, r: RealmId) -> u32 {
    let w = known(page(vm)).and_then(|w| w.at(r));
    w.map_or(0, |w| w.id)
}
pub fn turn_of(vm: &mut Vm) -> u32 {
    let r = page(vm).realm;
    turn_in(vm, r)
}
/// The window or worker that has made the worker of a realm, or that uses it
/// since the first one has gone.
pub fn maker_of(p: &Page, r: RealmId) -> Option<RealmId> {
    known(p)?.at(r).map(|w| w.owner)
}
/// Whether a realm is that of a worker which belongs to its maker alone.
pub fn is_made_for_one(p: &Page, r: RealmId) -> bool {
    let w = known(p).and_then(|all| all.at(r));
    w.is_some_and(|w| matches!(w.kind, Kind::Dedicated(_)))
}
/// Whether a realm is that of a worker whose tasks may run.
pub fn is_live(p: &Page, r: RealmId) -> bool {
    known(p).is_some_and(|w| w.at(r).is_some_and(|w| !w.closing))
}
/// Keeps a task for others back while nobody may see yet that a worker has
/// begun.
pub fn holds_back(p: &mut Page, r: RealmId, run: Run, v: Value) -> bool {
    if known(p).is_none_or(|w| w.running.is_none()) {
        return false;
    }
    let all = workers(p);
    let running = all.running.and_then(|id| all.get(id));
    match running {
        Some(w) if w.unseen && w.realm != Some(r) => {
            w.held.push((r, run, v));
            true
        }
        _ => false,
    }
}
fn running(vm: &mut Vm) -> Option<&mut Worker> {
    let all = workers(page(vm));
    let id = all.running?;
    all.get(id)
}

/// Puts the constructors on a window.
pub fn install(vm: &mut Vm) {
    crate::idl::install(vm, &WORKER);
    crate::idl::install(vm, &SHARED_WORKER);
}

/// The document whose rules go for what the script of the running worker says
/// in its text that it imports: whoever made the worker is to have it brought.
pub fn maker_doc(vm: &mut Vm) -> Option<kobo_dom::NodeId> {
    let owner = running(vm)?.owner;
    page(vm).doc_of(owner)
}

/// Whoever has made the module worker that runs, if that is like no other site,
/// as its script stands in its address. What it needs before it runs is brought
/// in the name of its maker.
pub fn speaks_for(vm: &mut Vm) -> Option<RealmId> {
    let r = vm.realm();
    let w = known(page(vm))?.at(r)?;
    (w.module && w.origin != w.site).then_some(w.owner)
}

// ---- Making one ----

fn make(vm: &mut Vm, c: &Call, shared: bool) -> Res<Value> {
    need(vm, c, 1)?;
    let interface = if shared { &SHARED_WORKER } else { &WORKER };
    if !c.is_construct() {
        let name = interface.name;
        return Err(vm.type_error(&format!("Constructor {name} requires 'new'")));
    }
    let address = c.arg(vm, 0);
    let (of, sink) = (vm.global.into(), format!("{} constructor", interface.name));
    let address = comply_as(vm, of, address, Trusted::Address, &sink)?.well_formed();
    let options = c.arg(vm, 1);
    let named = shared && !options.is_nullish() && !options.is_object();
    let (name, module, credentials) = if named {
        (vm.to_text(options)?.to_string(), false, SAME_SITE)
    } else {
        read_options(vm, options)?
    };
    let lingers = match shared && !named {
        true => match conv::member(vm, options, "extendedLifetime")? {
            Some(v) => vm.truthy(v),
            None => false,
        },
        false => false,
    };
    let Some(url) = crate::url_class::found(vm, &address) else {
        return crate::url_class::refuse(vm);
    };
    let plan = Plan {
        name,
        url,
        module,
        credentials,
        lingers,
    };
    if shared {
        return make_shared(vm, c, plan);
    }
    let id = next_id(vm);
    let v = construct(vm, c, &WORKER, Object(id))?;
    let o = v.as_object().expect("just made");
    begin(vm, id, Kind::Dedicated(o), plan);
    Ok(v)
}
/// What somebody wants a worker to be.
struct Plan {
    name: String,
    url: String,
    module: bool,
    credentials: usize,
    lingers: bool,
}
fn make_shared(vm: &mut Vm, c: &Call, plan: Plan) -> Res<Value> {
    let [port, other] = messaging::new_pair(vm);
    let v = construct(vm, c, &SHARED_WORKER, SharedObject(port))?;
    let o = v.as_object().expect("just made");
    let connect = write(vm, Value::NULL, &[other.into()])?;
    let (own, r) = (page(vm).origin.clone(), vm.realm());
    let place = crate::blob::place_of(page(vm), r);
    let there = workers(page(vm)).all.iter_mut().find(|w| {
        let shared = matches!(w.kind, Kind::Shared(_));
        let same = w.asked_for == plan.url && w.name == plan.name && w.site == own;
        shared && same && w.place == place && w.is_alive() && !w.closing
    });
    let id = match there {
        Some(w)
            if (w.module, w.credentials, w.lingers)
                != (plan.module, plan.credentials, plan.lingers) =>
        {
            let line = format!(
                "The shared worker {} runs already, and in another way.",
                plan.url
            );
            page(vm).console.push(line);
            let tell = |vm: &mut Vm, v: Value| match v.as_object() {
                Some(o) => crate::event::fire(vm, Target::Obj(o), "error", QUIET).map(|_| ()),
                None => Ok(()),
            };
            task::queue(vm, tell, v);
            return Ok(v);
        }
        Some(w) => {
            if let Kind::Shared(all) = &mut w.kind {
                all.push((o, r));
            }
            match w.until.take() {
                // Nobody had it any more.
                Some(_) => w.owner = r,
                None => w.more.push(r),
            }
            w.id
        }
        None => {
            let id = next_id(vm);
            begin(vm, id, Kind::Shared(vec![(o, r)]), plan);
            id
        }
    };
    receive(vm, id, Inbound::Connect(connect));
    Ok(v)
}
fn next_id(vm: &mut Vm) -> u32 {
    let all = workers(page(vm));
    all.last += 1;
    all.last
}
/// The place of `same-origin` in the list of what `credentials` can be.
const SAME_SITE: usize = 1;
/// That of `omit`, and that of `include`.
const NOBODY: usize = 0;
const ANYBODY: usize = 2;
fn read_options(vm: &mut Vm, options: Value) -> Res<(String, bool, usize)> {
    // The members of a dictionary are read in the order of their names.
    let credentials = match conv::member(vm, options, "credentials")? {
        Some(v) => one_of(vm, v, &["omit", "same-origin", "include"])?,
        None => SAME_SITE,
    };
    let name = match conv::member(vm, options, "name")? {
        Some(v) => vm.to_text(v)?.to_string(),
        None => String::new(),
    };
    let module = match conv::member(vm, options, "type")? {
        Some(v) => one_of(vm, v, &["classic", "module"])? == 1,
        None => false,
    };
    Ok((name, module, credentials))
}
fn one_of(vm: &mut Vm, v: Value, all: &[&str]) -> Res<usize> {
    let s = vm.to_text(v)?.to_string();
    match all.iter().position(|a| *a == s) {
        Some(i) => Ok(i),
        None => Err(vm.type_error(&format!("'{s}' is not one of the values that are allowed."))),
    }
}
/// Whether there is room for one more, for its library and what it will make.
fn has_room(vm: &mut Vm) -> bool {
    let full = |vm: &mut Vm| {
        let alive = |w: &&Worker| w.is_alive() && !w.closing;
        let heap = page(vm).options.heap;
        // Those of the site itself do not take the place of the page's own.
        #[cfg(feature = "offline")]
        let alive = |w: &&Worker| alive(w) && w.version().is_none();
        let count = workers(page(vm)).all.iter().filter(alive).count();
        count >= MOST || vm.heap.bytes > heap / 4 * 3
    };
    if !full(vm) {
        return true;
    }
    vm.collect_garbage();
    end_lost(page(vm));
    !full(vm)
}
fn begin(vm: &mut Vm, id: u32, kind: Kind, plan: Plan) {
    let Plan {
        name,
        url,
        module,
        credentials,
        lingers,
    } = plan;
    let room = has_room(vm);
    let secure = crate::window::is_secure(vm);
    let p = page(vm);
    // It is asked for at its safe address if the page wants that of all.
    let safe = crate::url::Url::parse(&url, None);
    let safe = safe.and_then(|u| crate::safe::instead(p, p.realm, &u, false));
    let asked_for = url.clone();
    let url = safe.map_or(url, |u| u.href());
    let site = p.origin.clone();
    let opaque = url.starts_with("data:");
    let origin = match opaque {
        true => crate::frame::new_origin(vm),
        false => site.clone(),
    };
    let elsewhere = !opaque && crate::url::origin(&url) != site.text();
    let against = !crate::csp::may_use_here(vm, crate::csp::What::Worker, &url);
    let p = page(vm);
    let owner = p.realm;
    let mut request = Request::get(&url);
    request.dest = match kind {
        Kind::Shared(_) => "sharedworker",
        _ => "worker",
    };
    request.mode = Mode::SameOrigin;
    // One that is no module is asked for as if nothing had been said.
    request.credentials = !module || credentials != NOBODY;
    let place = crate::blob::place_of(p, owner);
    workers(p).all.push(Worker {
        name,
        asked_for,
        url,
        module,
        credentials,
        secure,
        place,
        lingers,
        ..Worker::new(id, kind, owner, site, origin)
    });
    let wrong = match (room, elsewhere) {
        _ if against => Some("the page's own rules do not allow it"),
        (false, _) => Some("there are too many already, or they need too much memory"),
        (_, true) => Some("its script has to come from the page's own site"),
        _ => None,
    };
    if let Some(why) = wrong {
        return fail(p, id, why.into());
    }
    p.charge(1000);
    let request = p.sign(request);
    let request = p.wire.borrow_mut().start(request);
    p.wire.borrow_mut().of_page(request);
    expect(p, request, id, Wanted::Script);
}
fn expect(p: &mut Page, request: u64, worker: u32, what: Wanted) {
    // The page can be shown without it.
    p.wire.borrow_mut().stands_apart(request);
    let f = Fetch {
        worker,
        what,
        head: Head::default(),
        body: Vec::new(),
    };
    workers(p).fetches.insert(request, f);
}

// ---- Ending one ----

/// Nothing of a worker runs any more. What it has sent still arrives.
fn end(p: &mut Page, id: u32) {
    let all = workers(p);
    // What it kept is weighed no more, and the others are weighed anew.
    (all.size, all.since) = (0, usize::MAX);
    let Some(w) = all.get(id) else { return };
    #[cfg(feature = "offline")]
    let version = w.version().filter(|_| w.state != State::Over);
    w.state = State::Over;
    let realm = w.realm.take();
    w.global = Obj::NONE;
    w.source = None;
    w.layers.clear();
    w.inbox.clear();
    w.arrived.clear();
    w.files.clear();
    w.answers.clear();
    let held = std::mem::take(&mut w.held);
    let fetches = all.fetches.iter().filter(|f| f.1.worker == id);
    let fetches: Vec<u64> = fetches.map(|f| *f.0).collect();
    all.fetches.retain(|f, _| !fetches.contains(f));
    for f in fetches {
        p.wire.borrow_mut().cancel(f);
    }
    if let Some(r) = realm {
        leave(p, r);
    }
    for (r, run, v) in held {
        p.tasks.add(r, run, v);
    }
    #[cfg(feature = "offline")]
    if let Some(version) = version {
        crate::offline::jobs::ended(p, version);
    }
    if workers(p).get(id).is_some_and(|w| w.outbox.is_empty()) {
        remove(p, id);
    }
}
fn remove(p: &mut Page, id: u32) {
    workers(p).all.retain(|w| w.id != id);
}
/// Lets go of all that is under way in a realm.
fn leave(p: &mut Page, r: RealmId) {
    p.tasks.forget(r);
    crate::fetch::load::window_gone(p, r);
    p.wire.borrow_mut().cancel_all(r);
    messaging::forget(p, r);
    crate::idb::window_gone(p, r);
    crate::sockets::window_gone(p, r);
    crate::locks::window_gone(p, r);
    crate::blob::window_gone(p, r);
    #[cfg(feature = "offline")]
    crate::offline::registry::left(p, r);
    owner_gone(p, r);
}
/// The window or worker is gone that has made some.
pub fn owner_gone(p: &mut Page, r: RealmId) {
    if known(p).is_none() {
        return;
    }
    // One that outlives those who have it needs somebody to act for meanwhile.
    let until = p.tasks.now() + LINGERS;
    let keeper = (r != MAIN).then(|| (p.origin_of(MAIN).cloned(), crate::blob::place_of(p, MAIN)));
    let all = workers(p);
    for w in &mut all.all {
        w.more.retain(|&o| o != r);
        if let Kind::Shared(all) = &mut w.kind {
            all.retain(|o| o.1 != r);
        }
        // One that is shared goes on for the others who have it.
        if w.owner == r && !w.more.is_empty() {
            w.owner = w.more.remove(0);
        } else if w.owner == r && w.lingers && w.is_alive() {
            let is_near =
                |k: &(Option<Origin>, String)| k.0.as_ref() == Some(&w.site) && k.1 == w.place;
            if keeper.as_ref().is_some_and(is_near) {
                (w.owner, w.until) = (MAIN, Some(until));
            }
        }
    }
    let of = all.all.iter().filter(|w| w.owner == r);
    let of: Vec<u32> = of.map(|w| w.id).collect();
    for id in of {
        end(p, id);
        remove(p, id);
    }
}
/// Ends those that have outlived all who had them for long enough.
fn end_late(p: &mut Page, now: Instant) {
    let all = workers(p).all.iter();
    let late = all.filter(|w| w.until.is_some_and(|t| t <= now));
    let late: Vec<u32> = late.map(|w| w.id).collect();
    for id in late {
        end(p, id);
        remove(p, id);
    }
}
fn end_lost(p: &mut Page) {
    for id in std::mem::take(&mut workers(p).lost) {
        end(p, id);
        remove(p, id);
    }
}
/// Ends all of them, since the page needs the room or has no scripts any more.
/// True when there were any.
pub fn end_all(p: &mut Page, why: &str) -> bool {
    let Some(all) = known(p) else { return false };
    let alive = all.all.iter().filter(|w| w.is_alive());
    let alive: Vec<u32> = alive.map(|w| w.id).collect();
    for &id in &alive {
        kill(p, id, why);
    }
    !alive.is_empty()
}
/// The same when the page runs and not one of them.
pub fn make_room(p: &mut Page) -> bool {
    if known(p).is_none_or(|w| w.running.is_some()) {
        return false;
    }
    end_all(p, "the page needs the memory")
}
/// Ends a worker that has done something wrong, and tells its owner.
fn kill(p: &mut Page, id: u32, why: &str) {
    let Some(w) = workers(p).get(id) else { return };
    let message = format!("The worker was stopped: {why}");
    let place = (w.url.clone(), 0, 0);
    let told = message.clone();
    send_out(
        p,
        id,
        Outbound::Error {
            message,
            told,
            place,
        },
    );
    end(p, id);
}
fn fail(p: &mut Page, id: u32, why: String) {
    send_out(p, id, Outbound::Failed(why));
    end(p, id);
}

// ---- Messages ----

fn this(vm: &mut Vm, c: &Call) -> Res<u32> {
    match vm.host_data::<Object>(c.this) {
        Some(o) => Ok(o.0),
        None => illegal_this(vm),
    }
}
fn post_to_worker(vm: &mut Vm, c: &Call) -> Res<Value> {
    let id = this(vm, c)?;
    need(vm, c, 1)?;
    let transfer = messaging::transfer_of(vm, c)?;
    let v = c.arg(vm, 0);
    let m = write(vm, v, &transfer)?;
    receive(vm, id, Inbound::Message(m));
    Ok(Value::UNDEFINED)
}
fn receive(vm: &mut Vm, id: u32, m: Inbound) {
    let size = match &m {
        Inbound::Message(m) | Inbound::Connect(m) => m.weigh(),
    };
    let Some(w) = workers(page(vm)).get(id).filter(|w| w.is_alive()) else {
        return;
    };
    w.idle = false;
    w.inbox.push_back(m);
    let realm = w.realm.filter(|_| w.state == State::Open);
    page(vm).charge(size);
    if let Some(r) = realm {
        task::queue_in(vm, r, deliver, Value::from_u32(id));
    }
}
/// The next message gets to a worker, whose turn it is.
fn deliver(vm: &mut Vm, id: Value) -> Res<()> {
    let ours = crate::rest::takes_turn(vm);
    let id = vm.to_uint32(id)?;
    let g = vm.global;
    let next = workers(page(vm)).get(id).and_then(|w| w.inbox.pop_front());
    opened(vm, ours, |vm| match next {
        Some(Inbound::Message(mut m)) => messaging::send(vm, g, &mut m, "", Value::NULL),
        Some(Inbound::Connect(mut m)) => messaging::connect(vm, g, &mut m),
        None => Ok(()),
    })
}
/// `postMessage` inside of a worker.
fn post_from_worker(vm: &mut Vm, c: &Call) -> Res<Value> {
    need(vm, c, 1)?;
    let transfer = messaging::transfer_of(vm, c)?;
    let v = c.arg(vm, 0);
    let m = write(vm, v, &transfer)?;
    let id = own_id(vm);
    page(vm).charge(m.weigh());
    send_out(page(vm), id, Outbound::Message(m));
    Ok(Value::UNDEFINED)
}
fn own_id(vm: &mut Vm) -> u32 {
    page(vm).part::<Scope>().worker
}
/// Sends something to the owner of a worker.
fn send_out(p: &mut Page, id: u32, m: Outbound) {
    #[cfg(feature = "offline")]
    if workers(p).is_service(id) {
        // Nobody has it who would want to know.
        if let Outbound::Error { message, .. } | Outbound::Failed(message) = m {
            let url = workers(p).get(id).map_or(String::new(), |w| w.url.clone());
            p.console
                .push(format!("The service worker {url}: {message}"));
        }
        return;
    }
    let Some(w) = workers(p).get(id) else { return };
    let owner = w.owner;
    w.outbox.push_back(m);
    if !crate::frame::is_live(p, owner) {
        return;
    }
    p.charge(TASK);
    let id = Value::from_u32(id);
    if !holds_back(p, owner, hear, id) {
        p.tasks.add(owner, hear, id);
    }
}
/// The owner hears of what a worker has sent.
fn hear(vm: &mut Vm, id: Value) -> Res<()> {
    let ours = crate::rest::takes_turn(vm);
    let id = vm.to_uint32(id)?;
    let Some(w) = workers(page(vm)).get(id) else {
        return Ok(());
    };
    let next = w.outbox.pop_front();
    let to = match &w.kind {
        Kind::Dedicated(o) => vec![*o],
        Kind::Shared(all) => all.iter().map(|o| o.0).collect(),
        #[cfg(feature = "offline")]
        Kind::Service(_) => Vec::new(),
    };
    let url = w.url.clone();
    if !w.is_alive() && w.outbox.is_empty() {
        remove(page(vm), id);
    }
    to.iter().for_each(|&o| {
        vm.root(o.into());
    });
    match next {
        Some(Outbound::Message(mut m)) => match to.first() {
            Some(&o) => opened(vm, ours, |vm| {
                messaging::send(vm, o, &mut m, "", Value::NULL)
            }),
            None => Ok(()),
        },
        Some(Outbound::Error {
            message,
            told,
            place,
        }) => {
            let mut goes_on = true;
            for o in to {
                goes_on &= tell_error(vm, o, &message, &place)?;
            }
            match goes_on {
                true => script::report_worker(vm, message, told, place),
                false => Ok(()),
            }
        }
        Some(Outbound::Failed(why)) => {
            let line = format!("The worker {url} could not be started: {why}");
            page(vm).console.push(line);
            for o in to {
                crate::event::fire(vm, Target::Obj(o), "error", QUIET)?;
            }
            Ok(())
        }
        None => Ok(()),
    }
}
fn tell_error(vm: &mut Vm, o: Obj, message: &str, place: &(String, u32, u32)) -> Res<bool> {
    let message = vm.new_str(message);
    vm.root(message);
    let file = vm.new_str(&place.0);
    let fields = [
        ("message", message),
        ("filename", file),
        ("lineno", Value::from_u32(place.1)),
        ("colno", Value::from_u32(place.2)),
        ("error", Value::NULL),
    ];
    let e = trusted(vm, &ERROR_EVENT, "error", CANCELABLE, &fields);
    crate::event::dispatch(vm, Target::Obj(o), e)
}
/// An error in a worker that nobody has dealt with there goes to its owner.
/// False when nobody hears of it.
pub fn tell_owner(vm: &mut Vm, message: &str, told: &str, place: &(String, u32, u32)) -> bool {
    if !is_worker(vm) {
        return false;
    }
    let s = page(vm).part::<Scope>();
    if s.shared || s.service {
        return false;
    }
    let id = own_id(vm);
    let error = Outbound::Error {
        message: message.into(),
        told: told.into(),
        place: place.clone(),
    };
    send_out(page(vm), id, error);
    true
}

// ---- What is fetched ----

/// Something arrived. True when it was for a worker's script.
pub fn arrived(vm: &mut Vm, id: u64, what: &Arrival) -> bool {
    if known(page(vm)).is_none_or(|w| w.fetches.is_empty()) {
        return false;
    }
    let all = workers(page(vm));
    let Some(f) = all.fetches.get_mut(&id) else {
        return false;
    };
    let failed = match what {
        Arrival::Sent(_) | Arrival::Picture(..) => return true,
        Arrival::Head(h) => {
            f.head = h.clone();
            return true;
        }
        Arrival::Data(d) => {
            f.body.extend_from_slice(d);
            page(vm).charge(d.len());
            return true;
        }
        Arrival::Done => None,
        Arrival::Failed(why) => Some(why.clone()),
    };
    let f = all.fetches.remove(&id).expect("just seen");
    let got = match failed {
        None => Ok((f.head, f.body)),
        Some(why) => Err(why),
    };
    match f.what {
        Wanted::Script => {
            #[cfg(feature = "offline")]
            crate::offline::registry::script_came(page(vm), id, f.worker);
            script_came(page(vm), f.worker, got);
        }
        Wanted::File(url) => file_came(page(vm), f.worker, url, got),
        Wanted::Answer => answer_came(vm, f.worker, got),
        Wanted::Again(load) => came_again(vm, f.worker, load, got),
    }
    true
}
/// Whether a file that came can be the script of a worker. What a server says of
/// it counts, and other addresses often say nothing.
fn is_script(head: &Head, url: &str) -> bool {
    let of_web = url.starts_with("http:") || url.starts_with("https:");
    is_there(head) && (!of_web || script::is_script_file(head))
}
fn is_there(head: &Head) -> bool {
    (200..300).contains(&head.status)
}
type Got = Result<(Head, Vec<u8>), String>;
fn script_came(p: &mut Page, id: u32, got: Got) {
    let Some(w) = workers(p).get(id) else { return };
    let (mut head, body) = match got {
        Ok(got) => got,
        Err(why) => return fail(p, id, why),
    };
    if head.url.is_empty() {
        head.url = w.url.clone();
    }
    let asked = w.url.clone();
    let moved = !w.url.starts_with("data:") && crate::url::origin(&head.url) != w.origin.text();
    if moved || !(w.module || is_script(&head, &head.url)) {
        let why = "there is no script at its address";
        return fail(p, id, why.into());
    }
    let (owner, next) = (w.owner, Embeds::read(&head.url, &head.headers));
    let is_made = !head.url.starts_with("http");
    let alone = matches!(w.kind, Kind::Dedicated(_));
    let around = p
        .doc_of(owner)
        .map_or(Embeds::Anything, |d| crate::csp::embeds(p, d));
    let tells = p
        .doc_of(owner)
        .map_or(Embeds::Anything, |d| crate::embedding::told(p, d).tells);
    let is_careless = alone && !is_made && next == Embeds::Anything;
    let (holds, tells) = (around != Embeds::Anything, tells != Embeds::Anything);
    if is_careless && (holds || tells) {
        let it = crate::embedding::Withheld {
            realm: owner,
            what: "worker initialization",
            url: asked,
            dest: None,
            holds,
            tells,
        };
        p.wire.borrow_mut().withhold(it);
    }
    if is_careless && holds {
        let why = "it takes in anything, and the page around it does not";
        return fail(p, id, why.into());
    }
    let Some(w) = workers(p).get(id) else { return };
    w.url = head.url.clone();
    // Where the page or the worker has rules, a file is asked for when the
    // worker names it, and not before anybody has looked whether it may.
    let owner = w.owner;
    let has_own = head.header(crate::csp::HEADER).is_some() || next != Embeds::Anything;
    let ruled = has_own || p.doc_of(owner).is_some_and(|d| crate::csp::any_for(p, d));
    // Another service worker may be asked for its files than for its maker's.
    #[cfg(feature = "offline")]
    let ruled = ruled || crate::offline::registry::has_any(p);
    let Some(w) = workers(p).get(id) else { return };
    w.ruled = ruled;
    let names = match w.module || ruled {
        true => Vec::new(),
        false => named_files(&body, &w.url),
    };
    w.source = Some((head, body));
    for url in names {
        want_file(p, id, url);
    }
}
fn file_came(p: &mut Page, id: u32, url: String, got: Got) {
    let Some(w) = workers(p).get(id) else { return };
    let from = |h: &Head| match h.url.is_empty() {
        true => url.clone(),
        false => h.url.clone(),
    };
    let mut names = Vec::new();
    let file = match got {
        Ok((head, body)) if is_there(&head) && script::is_script_file(&head) => {
            if !w.ruled {
                names = named_files(&body, &w.url);
            }
            let from = from(&head);
            let own = from.starts_with("data:") || crate::url::origin(&from) == w.origin.text();
            let (text, _) = encoding_rs::UTF_8.decode_with_bom_removal(&body);
            File::Here {
                text: text.into(),
                from,
                muted: !own,
                #[cfg(feature = "offline")]
                kind: head.kind().unwrap_or_default(),
            }
        }
        _ => File::Missing,
    };
    w.files.insert(url, file);
    for url in names {
        want_file(p, id, url);
    }
}
/// What a call of `importScripts` asks for.
fn a_script(url: &str) -> Request {
    Request {
        dest: "script",
        initiator: "script",
        ..Request::get(url)
    }
}
/// Fetches a file for `importScripts`, unless that has been done.
fn want_file(p: &mut Page, id: u32, url: String) {
    let Some(w) = workers(p).get(id) else { return };
    // Before its first run it has no realm, and is as its maker.
    let who = w.realm.unwrap_or(w.owner);
    if w.files.contains_key(&url) || w.files.len() >= FILES {
        return;
    }
    w.files.insert(url.clone(), File::Coming);
    let request = p.sign_for(who, a_script(&url));
    let request = p.wire.borrow_mut().start_for_page(request);
    expect(p, request, id, Wanted::File(url));
}
/// The files that a script names in so many words. They are fetched before it
/// runs, so that it does not have to stop for each of them.
fn named_files(body: &[u8], base: &str) -> Vec<String> {
    const CALL: &str = "importScripts";
    let text = String::from_utf8_lossy(body);
    let mut out = Vec::new();
    let mut rest = &*text;
    while let Some(at) = rest.find(CALL) {
        rest = &rest[at + CALL.len()..];
        let Some(mut args) = rest.trim_start().strip_prefix('(') else {
            continue;
        };
        loop {
            args = args.trim_start();
            let Some(quote) = args.chars().next().filter(|c| "\"'`".contains(*c)) else {
                break;
            };
            let Some(end) = args[1..].find([quote, '\n']) else {
                break;
            };
            let name = &args[1..1 + end];
            let after = args.get(end + 2..).unwrap_or("").trim_start();
            let whole = after.starts_with([',', ')']);
            if !whole || name.contains('\\') || (quote == '`' && name.contains("${")) {
                break;
            }
            out.extend(crate::url::resolve(base, name));
            args = &after[1..];
            if after.starts_with(')') {
                break;
            }
        }
    }
    out
}

// ---- Taking turns ----

/// Keeps what came from the network for the turn of the worker that it is for.
/// Gives it back when that is a window's.
pub fn keep(p: &mut Page, r: RealmId, id: u64, what: Arrival) -> Option<Arrival> {
    if r == MAIN || known(p).is_none_or(|w| w.at(r).is_none()) {
        return Some(what);
    }
    if let Arrival::Data(d) = &what {
        p.charge(d.len());
    }
    let w = workers(p).all.iter_mut().find(|w| w.realm == Some(r));
    if let Some(w) = w {
        w.arrived.push_back((id, what));
    }
    None
}
fn is_due(p: &Page, w: &Worker, now: Instant) -> bool {
    match w.state {
        State::Over => return false,
        State::Loading => {
            let asks = known(p).is_some_and(|a| a.fetches.values().any(|f| f.worker == w.id));
            return !w.is_loading() && !asks;
        }
        State::First | State::Open => {}
    }
    let Some(r) = w.realm else { return false };
    if let Some(l) = w.layers.last() {
        return match &l.wait {
            Wait::Rest => true,
            Wait::Files(names, _) => {
                let next = names.front().and_then(|n| w.files.get(n));
                !matches!(next, Some(File::Coming))
            }
            Wait::Request(a) => a.got.is_some() || a.until.is_some_and(|t| t <= now),
            Wait::Woken(ticket, until) => ticket.is_woken() || until.is_some_and(|t| t <= now),
        };
    }
    !w.arrived.is_empty() || p.tasks.is_due(r)
}
/// The worker whose turn is next, if one has something to do.
pub fn next(p: &mut Page) -> Option<u32> {
    if known(p)?.all.is_empty() {
        return None;
    }
    // The first screen comes before them, unless it is them that the page
    // waits for.
    let waits = !crate::reader::is_read(p) || p.wire.borrow().is_wanted();
    // It cannot come without them if one of them is to give it.
    #[cfg(feature = "offline")]
    let waits = waits && !p.wire.borrow().is_served();
    if crate::first::holds_scripts(p) && waits {
        return None;
    }
    end_lost(p);
    let now = p.tasks.now();
    end_late(p, now);
    let all = known(p)?;
    let due = all.all.iter().filter(|w| is_due(p, w, now)).map(|w| w.id);
    // They come round in the order they were made in.
    let next = due.min_by_key(|&id| (id <= all.served, id));
    let all = workers(p);
    all.hungry = match next {
        Some(_) => all.hungry.or(Some(kobo_js::clock::now())),
        None => None,
    };
    next
}
/// The same when one has waited for so long that it goes before the page.
pub fn next_hungry(p: &mut Page) -> Option<u32> {
    let next = next(p)?;
    let since = known(p)?.hungry?;
    (kobo_js::clock::now() - since >= HUNGER).then_some(next)
}
/// When a worker has something to do that is not due yet.
pub fn next_timer(p: &Page) -> Option<Instant> {
    let all = known(p)?.all.iter();
    all.flat_map(|w| {
        let own = match w.layers.last() {
            Some(Layer {
                wait: Wait::Request(a),
                ..
            }) => a.until,
            Some(Layer {
                wait: Wait::Woken(_, until),
                ..
            }) => *until,
            Some(_) => None,
            None => w.realm.and_then(|r| p.tasks.next_of(r)),
        };
        [own, w.until]
    })
    .flatten()
    .min()
}

/// Has a worker do one thing. [`after`] has to be told how it went.
pub fn work(vm: &mut Vm, id: u32) -> Res<()> {
    let now = page(vm).tasks.now();
    let all = workers(page(vm));
    all.running = Some(id);
    all.served = id;
    all.hungry = None;
    let Some(w) = all.get(id) else {
        return Ok(());
    };
    if w.state == State::Loading {
        return start(vm, id);
    }
    let Some(r) = w.realm else { return Ok(()) };
    let mut layer = w.layers.pop();
    if let Some(l) = &mut layer {
        if let Wait::Request(a) = &mut l.wait {
            let late = a.until.is_some_and(|t| t <= now);
            if a.got.is_none() && late {
                a.got = Some(Err("timed out".into()));
            }
        }
    }
    let next = match layer.is_none() {
        true => w.arrived.pop_front(),
        false => None,
    };
    vm.in_realm(r, |vm| {
        if let Some(l) = layer {
            let done = go_on(vm, l);
            finish(vm, id, done)?;
        } else if let Some((wire, what)) = next {
            crate::live::take(vm, wire, &what)?;
        } else {
            opened(vm, true, |vm| task::run_worker(vm, r))?;
        }
        rest(vm)
    })
}
/// Runs what a script has put off, once it is over.
fn rest(vm: &mut Vm) -> Res<()> {
    match running(vm) {
        Some(w) if !w.layers.is_empty() => Ok(()),
        _ => opened(vm, true, script::checkpoint),
    }
}
/// How long one turn of a worker lasts when it can be put aside.
pub fn slice(loaded: bool) -> Duration {
    if loaded {
        SLICE
    } else {
        SLICE_BEFORE
    }
}
pub fn trace_apart(p: &Page, realms: &[RealmId], m: &mut Marker) {
    let all = known(p).into_iter().flat_map(|w| &w.all);
    all.filter(|w| w.realm.is_some_and(|r| realms.contains(&r)))
        .for_each(|w| w.trace(m));
}
/// How many bytes more than now they may keep.
pub fn room(vm: &mut Vm) -> usize {
    let most = page(vm).options.heap / SHARE;
    let all = workers(page(vm));
    // Near the limit an old number could end one that has let go of much.
    if all.size > most - most / WEIGHED && all.since > most / WEIGHED / 4 {
        weigh(vm);
    }
    most.saturating_sub(workers(page(vm)).size)
}
fn weigh(vm: &mut Vm) {
    let all = workers(page(vm));
    let realms: Vec<RealmId> = all.all.iter().filter_map(|w| w.realm).collect();
    let mut size = Part::weigh(all) + realms.len() * crate::budget::WINDOW;
    if !realms.is_empty() {
        size += vm.weigh_realms(&realms);
    }
    let all = workers(page(vm));
    (all.size, all.since) = (size, 0);
}
/// Sees to it that they do not keep more than their share. `made` is what the
/// last turn has made, if that is known. Whoever goes over it has to end.
pub fn keep_within(vm: &mut Vm, id: u32, made: Option<usize>) {
    let most = page(vm).options.heap / SHARE;
    let all = workers(page(vm));
    all.since = all.since.saturating_add(made.unwrap_or(most));
    if all.since < most / WEIGHED {
        return;
    }
    weigh(vm);
    if workers(page(vm)).size > most {
        kill(page(vm), id, NO_ROOM);
    }
}
const NO_ROOM: &str = "it needs too much memory";

/// Makes the realm of a worker and runs its script.
fn start(vm: &mut Vm, id: u32) -> Res<()> {
    let natives = workers(page(vm)).natives;
    let lines = page(vm).console.len();
    let Some(w) = workers(page(vm)).get(id) else {
        return Ok(());
    };
    w.state = State::First;
    w.console = lines;
    w.answered = 0;
    let (url, origin, owner) = (w.url.clone(), w.origin.clone(), w.owner);
    let head = w.source.as_ref().map(|s| s.0.clone()).unwrap_or_default();
    let maker = matches!(w.kind, Kind::Dedicated(_)).then_some(owner);
    let scope = Scope {
        worker: id,
        secure: w.secure,
        shared: matches!(w.kind, Kind::Shared(_)),
        #[cfg(feature = "offline")]
        service: w.version().is_some(),
        #[cfg(not(feature = "offline"))]
        service: false,
        singles: Vec::new(),
    };
    let data = crate::document::blank_html(&url);
    let doc = page(vm).dom.make_document(data);
    if let Some(maker) = page(vm).doc_of(owner) {
        crate::csp::worker(page(vm), doc, &url, &head, maker);
    }
    let is_apart = crate::isolation::of_worker(vm, doc, maker);
    let (r, natives) = vm.new_realm(|vm| {
        let (global, r) = (vm.global, vm.realm());
        let p = page(vm);
        (p.global, p.origin, p.scripting) = (global, origin, true);
        p.document = Some(doc);
        if let Some(d) = p.dom.document_mut(doc) {
            d.realm = r;
        }
        *p.part::<Scope>() = scope;
        crate::isolation::set(p, is_apart);
        vm.natives_again(natives, scope::install)
    });
    let asked = workers(page(vm)).get(id).map(|w| (w.module, w.credentials));
    let (module, credentials) = asked.unwrap_or((false, SAME_SITE));
    let p = page(vm);
    p.tasks.add_worker(r);
    // Whoever can wait for an answer never has to begin again, nor does a
    // module, which needs what it imports before it runs.
    if !module && !p.wire.borrow().can_wait() {
        p.wire.borrow_mut().hold(r);
    }
    let global = p.global_of(r).unwrap_or(Obj::NONE);
    let all = workers(p);
    all.natives = Some(natives);
    let Some(w) = all.get(id) else { return Ok(()) };
    (w.realm, w.global) = (Some(r), global);
    #[cfg(feature = "offline")]
    service::begins(vm, id, r);
    let Some(w) = workers(page(vm)).get(id) else {
        return Ok(());
    };
    let got = match module {
        true => w.source.take(),
        false => w.source.clone(),
    };
    let Some((head, body)) = got else {
        return Ok(());
    };
    vm.in_realm(r, |vm| {
        if module {
            let how = How {
                known: match credentials {
                    NOBODY => Known::None,
                    ANYBODY => Known::All,
                    _ => Known::Own,
                },
                ..How::default()
            };
            crate::modules::given(vm, &url, Ok((head, body)), how, For::Worker)?;
        } else {
            let (text, _) = encoding_rs::UTF_8.decode_with_bom_removal(&body);
            let done = match vm.ready_part(Script::new(text, &url)) {
                Ok(f) => crate::rest::script(vm, true, |vm| vm.call(f.into(), vm.global_this, &[])),
                Err(t) if t.is_stopped() => Err(t),
                Err(t) => {
                    let why = vm.describe(t.value());
                    fail(page(vm), id, why);
                    return Ok(());
                }
            };
            finish(vm, id, done)?;
        }
        rest(vm)
    })
}
/// The module a worker consists of has all it needs, or never will.
pub fn module_ready(vm: &mut Vm, found: Found) {
    let id = own_id(vm);
    let m = match found {
        Some(Ok(m)) => m,
        Some(Err(error)) => {
            let why = vm.describe(error);
            return fail(page(vm), id, why);
        }
        None => return fail(page(vm), id, "a module that it needs is not there".into()),
    };
    #[cfg(feature = "offline")]
    if workers(page(vm)).is_service(id) {
        return service::run_module(vm, id, m);
    }
    // It cannot begin again, so whatever it does may be seen.
    show(page(vm), id);
    // Whoever has called this has more to do afterwards.
    let done = crate::rest::closed(vm, |vm| script::run_module(vm, Ok(m)));
    if done.is_ok() {
        open(vm, id);
    }
}
/// What was begun by one of a worker's tasks is over, or a script was put aside
/// in it: then those below it wait.
fn finish(vm: &mut Vm, id: u32, mut done: Res<Value>) -> Res<()> {
    loop {
        if vm.is_parked() || matches!(&done, Err(t) if t.is_stopped()) {
            return done.map(|_| ());
        }
        let below = running(vm).and_then(|w| w.layers.pop());
        let Some(l) = below else { break };
        let thrown = done.err();
        done = match (thrown, l) {
            // The script that has asked for the file gets its error, or one that
            // tells nothing of what is in the file.
            (Some(t), l) => {
                let t = match l.wait {
                    Wait::Files(_, e) if is_hidden(vm, t.value()) => {
                        vm.root(e);
                        kobo_js::Throw(e)
                    }
                    _ => t,
                };
                crate::rest::go_on(vm, l.aside, Some(Err(t)))
            }
            (None, l) => {
                if is_waiting(vm, &l) {
                    if let Some(w) = running(vm) {
                        w.layers.push(l);
                    }
                    return Ok(());
                }
                go_on(vm, l)
            }
        };
    }
    if let Err(t) = done {
        script::report_first(vm, t.value())?;
        #[cfg(feature = "offline")]
        if service::has_failed(vm, id, t.value()) {
            return Ok(());
        }
    }
    open(vm, id);
    Ok(())
}
/// Whether an error comes from a file of another site.
fn is_hidden(vm: &mut Vm, error: Value) -> bool {
    let place = vm.place_of(error);
    place.is_some_and(|p| page(vm).scripts.muted.contains(&p.name))
}
fn not_loaded(vm: &mut Vm) -> kobo_js::Throw {
    let why = "A script for the worker could not be loaded.";
    dom_error(vm, "NetworkError", why)
}
fn is_waiting(vm: &mut Vm, l: &Layer) -> bool {
    let Wait::Files(names, _) = &l.wait else {
        return false;
    };
    let next = names.front().cloned();
    let file = running(vm).and_then(|w| w.files.get(&next?));
    matches!(file, Some(File::Coming))
}
/// Goes on with a script that has what it was waiting for.
fn go_on(vm: &mut Vm, mut l: Layer) -> Res<Value> {
    match l.wait {
        Wait::Rest => crate::rest::go_on(vm, l.aside, None),
        Wait::Files(ref mut names, error) => {
            let Some(name) = names.pop_front() else {
                return crate::rest::go_on(vm, l.aside, Some(Ok(Value::UNDEFINED)));
            };
            let file = running(vm).and_then(|w| w.files.get(&name));
            if !matches!(file, Some(File::Here { .. })) {
                let line = format!("The script at {name} could not be loaded.");
                page(vm).console.push(line);
                vm.root(error);
                return crate::rest::go_on(vm, l.aside, Some(Err(kobo_js::Throw(error))));
            }
            if let Some(w) = running(vm) {
                w.layers.push(l);
            }
            // If it fails, the one that has asked for it hears of that in
            // `finish`.
            crate::rest::script(vm, true, |vm| run_file(vm, &name))
        }
        Wait::Request(a) => {
            let Asked { object, got, .. } = *a;
            vm.root(object.into());
            let got = got.unwrap_or_else(|| Err("nothing came".into()));
            // A run that begins again after this gets the same answer.
            if let Some(w) = running(vm).filter(|w| w.unseen) {
                w.answers.push(got.clone());
            }
            // Its listeners run inside of the call, so nothing else may.
            let old = std::mem::replace(&mut page(vm).no_checkpoint, true);
            let told = crate::xhr::answered(vm, object, got);
            page(vm).no_checkpoint = old;
            if matches!(&told, Err(t) if t.is_stopped()) {
                return told.map(|()| Value::UNDEFINED);
            }
            crate::rest::go_on(vm, l.aside, Some(told.map(|()| Value::UNDEFINED)))
        }
        Wait::Woken(ticket, _) => {
            let how = match ticket.is_woken() {
                true => "ok",
                false => "timed-out",
            };
            let how = vm.new_str(how);
            vm.root(how);
            crate::rest::go_on(vm, l.aside, Some(Ok(how)))
        }
    }
}
/// The script of a worker has run, and it hears of messages from now on.
fn open(vm: &mut Vm, id: u32) {
    let Some(w) = workers(page(vm)).get(id) else {
        return;
    };
    if w.state != State::First {
        return;
    }
    w.state = State::Open;
    w.source = None;
    w.answers.clear();
    let (count, realm) = (w.inbox.len(), w.realm);
    show(page(vm), id);
    for _ in 0..count {
        if let Some(r) = realm {
            task::queue_in(vm, r, deliver, Value::from_u32(id));
        }
    }
    #[cfg(feature = "offline")]
    service::has_run(vm, id);
}
/// Lets out what a worker has done so far. It cannot begin again after that.
fn show(p: &mut Page, id: u32) {
    let Some(w) = workers(p).get(id) else { return };
    if !std::mem::replace(&mut w.unseen, false) {
        return;
    }
    let held = std::mem::take(&mut w.held);
    for (r, run, v) in held {
        p.tasks.add(r, run, v);
    }
    p.wire.borrow_mut().let_go();
}
/// Forgets a first run, which nobody has seen anything of.
fn undo(vm: &mut Vm, id: u32) {
    vm.drop_script_jobs();
    let p = page(vm);
    let Some(w) = workers(p).get(id) else { return };
    w.again = false;
    w.state = State::Loading;
    w.global = Obj::NONE;
    w.layers.clear();
    w.arrived.clear();
    w.outbox.clear();
    w.closing = false;
    let (realm, lines) = (w.realm.take(), w.console);
    for (_, _, v) in std::mem::take(&mut w.held) {
        messaging::take_back(p, v);
    }
    p.console.truncate(lines);
    if let Some(r) = realm {
        leave(p, r);
    }
}

/// A turn of a worker is over: a script was put aside in it, or was ended.
pub fn after(
    vm: &mut Vm,
    id: u32,
    done: Res<()>,
    ended: Option<Ended>,
    aside: Option<Aside>,
    took: Duration,
) {
    let patience = page(vm).options.patience;
    let all = workers(page(vm));
    all.running = None;
    let asked = all.asked.take();
    let Some(w) = all.get(id) else {
        return;
    };
    w.spent += took;
    let mut wrong = None;
    if let Some(aside) = aside {
        let wait = asked.unwrap_or(Wait::Rest);
        // Whoever is to wake it may still have to hear of it.
        let rests = matches!(wait, Wait::Rest | Wait::Woken(..));
        w.layers.push(Layer { aside, wait });
        if rests {
            show(page(vm), id);
        }
    } else if w.again {
        return undo(vm, id);
    } else if ended.is_some() || done.is_err() {
        // What has called the script that was ended cannot go on either.
        let below = std::mem::take(&mut w.layers);
        wrong = match ended {
            Some(Ended::Memory) => Some(NO_ROOM),
            Some(Ended::Time) => {
                w.overlong += 1;
                (w.overlong >= CHANCES).then_some("it took too long too often")
            }
            Some(Ended::Asked) => None,
            None => Some("something went wrong in it"),
        };
        let why = match ended {
            Some(Ended::Asked) => "something else had to come first".to_string(),
            _ => format!("it ran for more than {patience:?}"),
        };
        if wrong.is_none() {
            let line = format!("A script of a worker was ended, as {why}.");
            page(vm).console.push(line);
            open(vm, id);
            for l in below.into_iter().rev() {
                crate::rest::give_up(vm, l.aside);
            }
        }
    }
    let Some(w) = workers(page(vm)).get(id) else {
        return;
    };
    if w.layers.is_empty() {
        w.spent = Duration::ZERO;
    } else if w.spent > patience * PATIENCE {
        wrong = Some("it took too long");
    }
    if let Some(mut l) = w.layers.pop() {
        // They belong to a script that is not done.
        l.aside.keep_jobs(vm);
        if let Some(w) = workers(page(vm)).get(id) {
            w.layers.push(l);
        }
    }
    let p = page(vm);
    match wrong {
        Some(why) => kill(p, id, why),
        None => settle(p, id),
    }
}
/// Ends a worker that has asked for it, and finds out whether one can still do
/// something by itself.
fn settle(p: &mut Page, id: u32) {
    let Some(w) = workers(p).get(id) else { return };
    let done = w.layers.is_empty();
    if w.closing && done {
        show(p, id);
        return end(p, id);
    }
    let quiet = done && w.state == State::Open && w.arrived.is_empty() && w.inbox.is_empty();
    let Some(r) = w.realm else { return };
    let idle = quiet
        && !p.tasks.is_awaited(r)
        && !p.wire.borrow().has(r)
        && !messaging::listens(p, r)
        && !workers(p).all.iter().any(|w| w.owner == r);
    if let Some(w) = workers(p).get(id) {
        w.idle = idle;
    }
}

// ---- Calls that wait ----

/// The script that is running has to go no further, as it will begin again.
fn give_up<T>(vm: &mut Vm) -> Res<T> {
    if let Some(w) = running(vm) {
        w.again = true;
    }
    Err(vm.stop_here())
}
/// Whether the first run can begin again: nobody has seen anything of it.
fn can_begin_again(vm: &mut Vm) -> bool {
    running(vm).is_some_and(|w| w.unseen && w.state == State::First && !w.module)
}
fn import_scripts(vm: &mut Vm, c: &Call) -> Res<Value> {
    let id = own_id(vm);
    let mut names = VecDeque::new();
    for i in 0..c.argc {
        let v = c.arg(vm, i);
        let (of, sink) = (vm.global.into(), "WorkerGlobalScope importScripts");
        let text = comply_as(vm, of, v, Trusted::Address, sink)?;
        names.push_back(text.well_formed().to_str());
    }
    let Some(w) = workers(page(vm)).get(id) else {
        return Ok(Value::UNDEFINED);
    };
    if w.module {
        return Err(vm.type_error("Module workers import what they need"));
    }
    let base = w.url.clone();
    for name in &mut names {
        match crate::url::resolve(&base, name) {
            Some(url) => *name = url,
            None => return crate::url_class::refuse(vm),
        }
    }
    for name in &names {
        if !crate::csp::may_use_here(vm, crate::csp::What::Script, name) {
            return Err(not_loaded(vm));
        }
    }
    #[cfg(feature = "offline")]
    if service::has_all(vm) {
        let files = workers(page(vm)).get(id).map(|w| &w.files);
        if names
            .iter()
            .any(|n| !files.as_ref().is_some_and(|f| f.contains_key(n)))
        {
            return Err(not_loaded(vm));
        }
    }
    if names.is_empty() {
        return Ok(Value::UNDEFINED);
    }
    if vm.can_park_here() {
        for name in &names {
            want_file(page(vm), id, name.clone());
        }
        let error = not_loaded(vm).value();
        workers(page(vm)).asked = Some(Wait::Files(names, error));
        return Err(vm.park_here());
    }
    // A native function has called this one and cannot be put aside.
    for name in &names {
        let known = |vm: &mut Vm| {
            let w = running(vm);
            w.is_some_and(|w| {
                w.files
                    .get(name)
                    .is_some_and(|f| !matches!(f, File::Coming))
            })
        };
        if !known(vm) {
            if page(vm).wire.borrow().can_wait() {
                let limit = Duration::from_secs(60);
                let wire = page(vm).wire.clone();
                let request = page(vm).sign(a_script(name));
                let got = wire.borrow_mut().fetch_now(request, limit, None);
                let got = got.map(|(head, body, trip)| {
                    if let Some(trip) = trip {
                        crate::performance::went(vm, trip);
                    }
                    (head, body)
                });
                file_came(page(vm), id, name.clone(), got);
            } else if can_begin_again(vm) {
                for name in &names {
                    want_file(page(vm), id, name.clone());
                }
                return give_up(vm);
            }
        }
        match run_file(vm, name) {
            Err(t) if !t.is_stopped() && is_hidden(vm, t.value()) => return Err(not_loaded(vm)),
            done => done?,
        };
    }
    Ok(Value::UNDEFINED)
}
fn run_file(vm: &mut Vm, url: &str) -> Res<Value> {
    let file = running(vm).and_then(|w| w.files.get(url));
    let Some(File::Here {
        text, from, muted, ..
    }) = file
    else {
        let line = format!("The script at {url} could not be loaded.");
        page(vm).console.push(line);
        return Err(not_loaded(vm));
    };
    let (text, from, muted) = (text.clone(), from.clone(), *muted);
    #[cfg(feature = "offline")]
    if let Some(w) = running(vm).filter(|w| w.version().is_some()) {
        w.used.insert(url.into());
    }
    let rule = crate::csp::What::Script;
    if crate::csp::went_on(url, &from) && !crate::csp::may_go_on(vm, None, rule, (&from, url)) {
        return Err(not_loaded(vm));
    }
    if muted {
        page(vm).scripts.muted.insert(from.clone());
    }
    // Its imports would tell others where it is from.
    let base = muted.then_some("about:blank");
    vm.eval_part(Script {
        base,
        ..Script::new(&*text, &from)
    })
}
/// Waits for the answer to a request that a script wants to have before it goes
/// on. An error of the engine means that it is given later.
pub fn wait_for(vm: &mut Vm, object: Obj, ask: Ask, limit: Option<Duration>) -> Res<Finished> {
    if let Some(w) = running(vm).filter(|w| w.unseen) {
        w.answered += 1;
        if let Some(a) = w.answers.get(w.answered - 1) {
            return Ok(a.clone());
        }
    }
    let id = own_id(vm);
    if is_worker(vm) && vm.can_park_here() {
        let until = limit.map(|l| page(vm).tasks.now() + l);
        let (load, stage) = Awaited::start(vm, ask);
        let request = match stage {
            Stage::Over(got) => {
                if let Some(w) = running(vm).filter(|w| w.unseen) {
                    w.answers.push(got.clone());
                }
                return Ok(got);
            }
            Stage::Under(request) => request,
        };
        expect(page(vm), request, id, Wanted::Answer);
        let asked = Asked {
            object,
            load,
            got: None,
            until,
        };
        workers(page(vm)).asked = Some(Wait::Request(Box::new(asked)));
        return Err(vm.park_here());
    }
    if page(vm).wire.borrow().can_wait() || !can_begin_again(vm) {
        return Ok(crate::fetch::load::now(vm, ask, limit));
    }
    let (load, stage) = Awaited::start(vm, ask);
    match stage {
        Stage::Over(got) => {
            if let Some(w) = running(vm) {
                w.answers.push(got.clone());
            }
            Ok(got)
        }
        Stage::Under(request) => {
            expect(page(vm), request, id, Wanted::Again(Box::new(load)));
            give_up(vm)
        }
    }
}
type Finished = Result<(Answer, Vec<u8>), String>;
/// Whether whoever runs may wait for another script. The windows of the page and
/// the workers that others need meanwhile may not.
pub fn may_wait(vm: &mut Vm) -> bool {
    page(vm).part_ref::<Scope>().is_some_and(|s| !s.service)
}
/// Has the running script put aside until its ticket is called, or for as long
/// as it says. `false` when it cannot be.
pub fn wait_woken(vm: &mut Vm, ticket: Ticket, limit: Option<Duration>) -> bool {
    if !vm.can_park_here() {
        return false;
    }
    let p = page(vm);
    let until = limit.and_then(|l| p.tasks.now().checked_add(l));
    workers(p).asked = Some(Wait::Woken(ticket, until));
    true
}
/// What came for the script that was put aside until then.
fn answer_came(vm: &mut Vm, id: u32, got: Got) {
    // It is taken out, as the load looks at the page itself.
    let Some(w) = workers(page(vm)).get(id) else {
        return;
    };
    let realm = w.realm;
    let layer = w.layers.last_mut();
    let Some(Wait::Request(mut a)) = layer.map(|l| std::mem::replace(&mut l.wait, Wait::Rest))
    else {
        return;
    };
    let stage = vm.in_realm(realm.unwrap_or(MAIN), |vm| a.load.go_on(vm, got));
    match stage {
        Stage::Under(request) => expect(page(vm), request, id, Wanted::Answer),
        Stage::Over(got) => a.got = Some(got),
    }
    let w = workers(page(vm)).get(id);
    if let Some(l) = w.and_then(|w| w.layers.last_mut()) {
        l.wait = Wait::Request(a);
    }
}
fn came_again(vm: &mut Vm, id: u32, mut load: Box<Awaited>, got: Got) {
    let Some(w) = workers(page(vm)).get(id) else {
        return;
    };
    let owner = w.owner;
    let stage = vm.in_realm(owner, |vm| load.go_on(vm, got));
    match stage {
        Stage::Under(request) => expect(page(vm), request, id, Wanted::Again(load)),
        Stage::Over(got) => {
            if let Some(w) = workers(page(vm)).get(id) {
                w.answers.push(got);
            }
        }
    }
}

#[cfg(test)]
mod tests;
