//! `navigator.locks`: work that others of the same origin wait for. Frames and
//! workers of a page share them; other pages are not open at the same time.

use crate::abort::{self, Then};
use crate::conv;
use crate::error::{dom_error, exception};
use crate::idl::{
    illegal_this, members, need, new_object, op, ro, this_single, Interface, INTERFACE,
};
use crate::kept::the_one;
use crate::location::this_navigator;
use crate::page::{page, Page, Part};
use crate::streams::{as_promise, call_for_promise, react};
use crate::windows::{Origin, MAIN};
use kobo_dom::Text;
use kobo_js::{Call, Marker, Obj, RealmId, Res, Throw, Value, Vm};
use std::any::Any;
use std::collections::HashMap;

struct Lock(Text, bool);
crate::idl::plain_data!(Lock);

struct Asked {
    /// Counts up, and is how callbacks find it again.
    id: u32,
    /// The window or worker that asked.
    of: RealmId,
    /// Its function has been called.
    begun: bool,
    origin: Origin,
    name: Text,
    shared: bool,
    run: Value,
    /// For whoever asked.
    promise: Obj,
    signal: Option<Value>,
}
impl Asked {
    /// What all who ask for the same lock have in common.
    fn key(&self) -> (String, Text) {
        (self.origin.text().to_string(), self.name.clone())
    }
}
#[derive(Default)]
struct Locks {
    count: u32,
    held: Vec<Asked>,
    waiting: Vec<Asked>,
    /// What each window and worker is called here, once somebody asked.
    names: Vec<(RealmId, String)>,
}
impl Part for Locks {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        for a in self.held.iter().chain(&self.waiting) {
            m.value(a.run);
            m.object(a.promise);
            if let Some(s) = a.signal {
                m.value(s);
            }
        }
    }
}
fn locks(vm: &mut Vm) -> &mut Locks {
    page(vm).part::<Locks>()
}

static LOCK: Interface = Interface {
    name: "Lock",
    attrs: &[
        ro("name", |vm, c| match vm.host_data::<Lock>(c.this) {
            Some(l) => {
                let t = l.0.clone();
                Ok(conv::value(vm, &t))
            }
            None => illegal_this(vm),
        }),
        ro("mode", |vm, c| match vm.host_data::<Lock>(c.this) {
            Some(l) => {
                let t = mode(l.1);
                Ok(vm.new_str(t))
            }
            None => illegal_this(vm),
        }),
    ],
    ..INTERFACE
};
fn mode(shared: bool) -> &'static str {
    ["exclusive", "shared"][usize::from(shared)]
}
static LOCK_MANAGER: Interface = Interface {
    name: "LockManager",
    methods: &[
        op("request", 2, |vm, c| {
            let r = request(vm, c);
            as_promise(vm, r).map(Value::from)
        }),
        op("query", 0, |vm, c| {
            let r = query(vm, c);
            as_promise(vm, r).map(Value::from)
        }),
    ],
    ..INTERFACE
};

fn origin(vm: &mut Vm) -> Res<Origin> {
    let r = vm.realm();
    let p = page(vm);
    let gone = !crate::workers::is_live(p, r) && !crate::frame::is_live(p, r);
    let origin = p.origin.clone();
    if gone {
        let why = "The window is shown no more.";
        return Err(dom_error(vm, "InvalidStateError", why));
    }
    if matches!(origin, Origin::Opaque(_)) {
        let why = "A page without an address of its own shares nothing.";
        return Err(dom_error(vm, "SecurityError", why));
    }
    Ok(origin)
}
fn request(vm: &mut Vm, c: &Call) -> Res<Value> {
    this_single(vm, c, &LOCK_MANAGER)?;
    need(vm, c, 2)?;
    let origin = origin(vm)?;
    let name = c.arg(vm, 0);
    let name = conv::text(vm, name)?;
    let (options, run) = match c.argc {
        2 => (Value::UNDEFINED, c.arg(vm, 1)),
        _ => (c.arg(vm, 1), c.arg(vm, 2)),
    };
    let run = conv::callback(vm, run)?;
    let shared = match conv::member(vm, options, "mode")? {
        Some(m) => match &*conv::text(vm, m)?.to_str() {
            "shared" => true,
            "exclusive" => false,
            _ => return Err(vm.type_error("There is no such mode of a lock.")),
        },
        None => false,
    };
    let at_once = conv::member_bool(vm, options, "ifAvailable", false)?;
    let steal = conv::member_bool(vm, options, "steal", false)?;
    let signal = conv::member(vm, options, "signal")?;
    let refused = if name.to_str().starts_with('-') {
        Some("Names of locks that begin with a hyphen are not for pages.")
    } else if steal && at_once {
        Some("A lock is taken from others or left to them, and not both.")
    } else if steal && shared {
        Some("Only a lock for one alone can be taken from others.")
    } else if signal.is_some() && (steal || at_once) {
        Some("What is done at once cannot be given up.")
    } else {
        None
    };
    if let Some(why) = refused {
        return Err(dom_error(vm, "NotSupportedError", why));
    }
    if let Some(s) = signal {
        if let Some(reason) = abort::reason_of(vm, s)? {
            return Err(Throw(reason));
        }
    }
    let promise = vm.new_promise();
    vm.root(promise.into());
    let of = vm.realm();
    let all = locks(vm);
    all.count += 1;
    let asked = Asked {
        id: all.count,
        of,
        begun: false,
        origin,
        name,
        shared,
        run,
        promise,
        signal,
    };
    if steal {
        let same = |a: &Asked| a.origin == asked.origin && a.name == asked.name;
        let robbed = all.held.iter().filter(|a| same(a));
        let robbed: Vec<(RealmId, Obj)> = robbed.map(|a| (a.of, a.promise)).collect();
        all.held.retain(|a| !same(a));
        for (r, p) in robbed {
            vm.in_realm(r, |vm| {
                let e = exception(vm, "AbortError", "Somebody else took the lock.");
                vm.reject_promise(p, e);
            });
        }
        give(vm, asked);
    } else if at_once && !is_free(vm, &asked, usize::MAX) {
        let done = call_for_promise(vm, run, Value::UNDEFINED, &[Value::NULL])?;
        vm.resolve_promise(promise, done.into());
    } else {
        let id = Value::from_u32(asked.id);
        if let Some(s) = signal {
            abort::on_abort(vm, s, Then::Run(give_up, id));
        }
        locks(vm).waiting.push(asked);
        go_on(vm, Value::UNDEFINED)?;
    }
    Ok(promise.into())
}
/// Whether nobody has it and nobody asked for it before the one at `at`.
fn is_free(vm: &mut Vm, asked: &Asked, at: usize) -> bool {
    let all = locks(vm);
    let before = all.waiting.iter().take(at);
    let mut same = all
        .held
        .iter()
        .chain(before)
        .filter(|a| a.origin == asked.origin && a.name == asked.name);
    same.all(|a| a.shared && asked.shared)
}
/// From now on it is held. Whoever asked hears of it in turn, among the other
/// things that happen there.
fn give(vm: &mut Vm, a: Asked) {
    let (of, id) = (a.of, Value::from_u32(a.id));
    locks(vm).held.push(a);
    crate::task::queue_in(vm, of, begin, id);
}
fn begin(vm: &mut Vm, id: Value) -> Res<()> {
    let of = vm.realm();
    let mut held = locks(vm).held.iter_mut();
    let is_this = |a: &&mut Asked| Value::from_u32(a.id) == id && a.of == of && !a.begun;
    // Somebody may have taken it away again.
    let Some(a) = held.find(is_this) else {
        return Ok(());
    };
    a.begun = true;
    let (run, signal, lock) = (a.run, a.signal, Lock(a.name.clone(), a.shared));
    vm.root(run);
    if let Some(s) = signal {
        abort::off_abort(vm, s, id);
    }
    let lock = new_object(vm, &LOCK, lock);
    let done = call_for_promise(vm, run, Value::UNDEFINED, &[lock.into()])?;
    react(vm, done, Some(let_go), Some(let_go_badly), id);
    Ok(())
}
fn taken_back(vm: &mut Vm, c: &Call) -> Option<Obj> {
    let id = vm.captured(c, 0);
    let held = &mut locks(vm).held;
    let at = held.iter().position(|a| Value::from_u32(a.id) == id)?;
    Some(held.remove(at).promise)
}
fn let_go(vm: &mut Vm, c: &Call) -> Res<Value> {
    if let Some(p) = taken_back(vm, c) {
        let v = c.arg(vm, 0);
        vm.resolve_promise(p, v);
        go_on(vm, Value::UNDEFINED)?;
    }
    Ok(Value::UNDEFINED)
}
fn let_go_badly(vm: &mut Vm, c: &Call) -> Res<Value> {
    if let Some(p) = taken_back(vm, c) {
        let v = c.arg(vm, 0);
        vm.reject_promise(p, v);
        go_on(vm, Value::UNDEFINED)?;
    }
    Ok(Value::UNDEFINED)
}
/// Gives locks to those whose turn it is.
fn go_on(vm: &mut Vm, _: Value) -> Res<()> {
    let waiting = std::mem::take(&mut locks(vm).waiting);
    // How each lock is asked for that is held or that somebody waits for: for
    // one alone, or with others.
    let mut taken: HashMap<(String, Text), bool> = HashMap::new();
    let all = locks(vm);
    for a in &all.held {
        taken.insert(a.key(), a.shared);
    }
    let mut next = Vec::new();
    for a in waiting {
        let key = a.key();
        let free = taken.get(&key).is_none_or(|&shared| shared && a.shared);
        taken.insert(key, free && a.shared);
        match free {
            true => next.push(a),
            false => all.waiting.push(a),
        }
    }
    for a in next {
        give(vm, a);
    }
    Ok(())
}
fn give_up(vm: &mut Vm, id: Value, reason: Value) -> Res<()> {
    let all = locks(vm);
    let is_this = |a: &Asked| Value::from_u32(a.id) == id && !a.begun;
    let a = match all.waiting.iter().position(is_this) {
        Some(at) => Some(all.waiting.remove(at)),
        None => {
            let at = all.held.iter().position(is_this);
            at.map(|at| all.held.remove(at))
        }
    };
    if let Some(a) = a {
        vm.reject_promise(a.promise, reason);
        go_on(vm, Value::UNDEFINED)?;
    }
    Ok(())
}
/// Whether a window has a lock, or waits for one.
pub fn has(p: &Page, r: RealmId) -> bool {
    p.part_ref::<Locks>()
        .is_some_and(|l| l.held.iter().chain(&l.waiting).any(|a| a.of == r))
}
/// A window or worker is gone, and with it all it held and waited for.
pub fn window_gone(p: &mut Page, r: RealmId) {
    if p.part_ref::<Locks>().is_none() {
        return;
    }
    let all = p.part::<Locks>();
    all.names.retain(|n| n.0 != r);
    let before = all.held.len() + all.waiting.len();
    all.held.retain(|a| a.of != r);
    all.waiting.retain(|a| a.of != r);
    if all.held.len() + all.waiting.len() != before {
        p.tasks.add(MAIN, go_on, Value::UNDEFINED);
    }
}
/// What the others know a window or worker by.
fn name_of(vm: &mut Vm, r: RealmId) -> String {
    let names = &mut locks(vm).names;
    if let Some(n) = names.iter().find(|n| n.0 == r) {
        return n.1.clone();
    }
    let name = crate::misc::random_uuid();
    names.push((r, name.clone()));
    name
}
fn query(vm: &mut Vm, c: &Call) -> Res<Value> {
    this_single(vm, c, &LOCK_MANAGER)?;
    let origin = origin(vm)?;
    let all = locks(vm);
    let list = |all: &[Asked]| -> Vec<(Text, bool, RealmId)> {
        let own = all.iter().filter(|a| a.origin == origin);
        own.map(|a| (a.name.clone(), a.shared, a.of)).collect()
    };
    let both = [list(&all.held), list(&all.waiting)];
    let both = both.map(|all| {
        let list = all.iter().map(|(name, shared, of)| {
            let name = conv::value(vm, name);
            vm.root(name);
            let mode = vm.new_str(mode(*shared));
            vm.root(mode);
            let id = name_of(vm, *of);
            let id = vm.new_str(&id);
            vm.root(id);
            let o = conv::dict(vm, &[("name", name), ("mode", mode), ("clientId", id)]);
            vm.root(o.into());
            o.into()
        });
        let list = list.collect();
        let list = vm.new_array(list);
        vm.root(list.into());
        list.into()
    });
    Ok(conv::dict(vm, &[("held", both[0]), ("pending", both[1])]).into())
}

pub fn install(vm: &mut Vm) {
    if !crate::window::is_secure(vm) {
        return;
    }
    crate::idl::install(vm, &LOCK);
    crate::idl::install(vm, &LOCK_MANAGER);
    let nav = crate::location::navigator(vm);
    let nav = crate::idl::install(vm, nav);
    let all = ro("locks", |vm, c| {
        this_navigator(vm, c)?;
        Ok(the_one(vm, &LOCK_MANAGER).into())
    });
    members(vm, nav, &[all], &[]);
}
