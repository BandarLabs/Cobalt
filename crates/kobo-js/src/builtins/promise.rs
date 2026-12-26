//! `Promise`, and the jobs that run after a script.
//!
//! Most promises are the engine's own, made and used without a subclass or a
//! replaced `then` in sight. For those nothing is allocated that a script
//! could not get hold of: `await` puts the suspended function itself on the
//! promise's list, and `then` puts the promise it returned there instead of a
//! pair of resolving functions. The order in which things happen, and in how
//! many turns, is the language's in every case; only the objects are saved.
//!
//! What gets a result is written as a value, `derived` in [`Reaction`]: a
//! promise, a scope of (promise, resolve, reject) for a constructor of the
//! script's, or undefined.

use super::collections::{each_item, push, species_getter};
use crate::atom::{sym, Atom};
use crate::data::{Kind, PromiseData, PromiseStatus, Reaction};
use crate::shape::attr;
use crate::value::{Env, Obj, Res, Throw, Value};
use crate::vm::{Call, Job, Vm};

// Native functions of closures are registered right after `then`, so that
// they are found from its number.
const RESOLVE: u32 = 1;
const REJECT: u32 = 2;
const EXECUTOR: u32 = 3;
const ALL_ELEMENT: u32 = 4;
const SETTLED_OK: u32 = 5;
const SETTLED_ERR: u32 = 6;
const ANY_ELEMENT: u32 = 7;
const THEN_FINALLY: u32 = 8;
const CATCH_FINALLY: u32 = 9;
const GIVE: u32 = 10;
const THROW: u32 = 11;

fn closure(vm: &mut Vm, which: u32, values: Vec<Value>) -> Obj {
    let base = match vm.heap.obj(vm.intr.promise_then).kind {
        Kind::Native { id, .. } => id,
        _ => 0,
    };
    vm.new_closure(base + which, values)
}

// Slots of a capability's scope.
const PROMISE: u32 = 0;
const ON_RESOLVE: u32 = 1;
const ON_REJECT: u32 = 2;

// ---- Questions ----

#[inline]
fn is_promise(vm: &Vm, o: Obj) -> bool {
    matches!(vm.heap.obj(o).kind, Kind::Promise(_))
}
/// A promise that finds `key` on `Promise.prototype`, like any other.
#[inline]
fn inherits(vm: &Vm, o: Obj, key: Atom) -> bool {
    let shape = vm.heap.obj(o).shape;
    let s = vm.heap.shapes.get(shape);
    s.proto == vm.intr.promise_proto && (s.count == 0 || vm.heap.shapes.find(shape, key).is_none())
}
/// `o.constructor` is `Promise`, and finding out runs no script.
#[inline]
fn plain_constructor(vm: &mut Vm, o: Obj) -> bool {
    let proto = vm.intr.promise_proto;
    inherits(vm, o, Atom::CONSTRUCTOR)
        && vm.own_data(proto, Atom::CONSTRUCTOR) == Some(vm.intr.promise.into())
}
/// `SpeciesConstructor(o, %Promise%)` is `Promise`, and finding out runs no
/// script.
#[inline]
fn plain_species(vm: &mut Vm, o: Obj) -> bool {
    if !plain_constructor(vm, o) {
        return false;
    }
    let ctor = vm.intr.promise;
    let shape = vm.heap.obj(ctor).shape;
    let Some((slot, attrs)) = vm.heap.shapes.find_quick(shape, sym::SPECIES) else {
        return false;
    };
    let pair = vm.heap.obj(ctor).slot(slot).as_env();
    attrs & attr::ACCESSOR != 0
        && pair.is_some_and(|e| vm.heap.env(e).get(0) == vm.intr.promise_species.into())
}
/// `o.then` is the library's, and finding out runs no script.
#[inline]
fn plain_then(vm: &mut Vm, o: Obj) -> bool {
    let proto = vm.intr.promise_proto;
    is_promise(vm, o)
        && inherits(vm, o, Atom::THEN)
        && vm.own_data(proto, Atom::THEN) == Some(vm.intr.promise_then.into())
}

// ---- Settling ----

impl Vm {
    /// A pending promise.
    pub fn new_promise(&mut self) -> Obj {
        let proto = self.intr.promise_proto;
        new_pending(self, proto)
    }

    /// What a promise's resolve function does: takes over the state of
    /// something with a `then`, and settles for anything else.
    pub fn resolve_promise(&mut self, p: Obj, v: Value) {
        let Some(o) = v.as_object() else {
            return self.fulfill_promise(p, v);
        };
        self.root(p.into());
        self.root(v);
        if o == p {
            let e = self.type_error("A promise cannot be resolved with itself");
            return self.reject_promise(p, e.0);
        }
        let then = if plain_then(self, o) {
            self.intr.promise_then.into()
        } else {
            match self.get(o, Atom::THEN) {
                Ok(then) => then,
                // The script has been ended; nothing will look at `p`.
                Err(t) if t.is_stopped() => return,
                Err(t) => return self.reject_promise(p, t.0),
            }
        };
        if self.is_callable(then) {
            self.jobs.push_back(Job::Thenable {
                promise: p,
                thenable: v,
                then,
            });
        } else {
            self.fulfill_promise(p, v);
        }
    }
    pub fn fulfill_promise(&mut self, p: Obj, v: Value) {
        settle(self, p, v, false);
    }
    pub fn reject_promise(&mut self, p: Obj, reason: Value) {
        settle(self, p, reason, true);
    }

    /// `PromiseResolve(%Promise%, v)`
    pub fn promise_resolve(&mut self, v: Value) -> Res<Obj> {
        if let Some(o) = v.as_object() {
            if is_promise(self, o) {
                self.root(v);
                if plain_constructor(self, o)
                    || self.get(o, Atom::CONSTRUCTOR)? == self.intr.promise.into()
                {
                    return Ok(o);
                }
            }
        }
        let p = self.new_promise();
        self.resolve_promise(p, v);
        Ok(p)
    }

    /// `Await`: has `generator` continued with what `v` comes to. Fails when
    /// looking at `v` already does, and then nothing is waited for.
    pub fn await_value(&mut self, v: Value, generator: Obj) -> Res<()> {
        let to_generator = Reaction {
            on_fulfilled: Value::UNDEFINED,
            on_rejected: Value::UNDEFINED,
            derived: Value::UNDEFINED,
            resume: generator,
        };
        let Some(o) = v.as_object() else {
            self.jobs.push_back(Job::Reaction {
                reaction: to_generator,
                value: v,
                rejected: false,
            });
            return Ok(());
        };
        self.root(generator.into());
        self.root(v);
        if is_promise(self, o)
            && (plain_constructor(self, o)
                || self.get(o, Atom::CONSTRUCTOR)? == self.intr.promise.into())
        {
            add_reaction(self, o, to_generator);
            return Ok(());
        }
        // The language makes a promise here and resolves it with `v`. Nobody
        // else ever sees it, so it is only made when `v` has a `then`.
        let (value, rejected) = match self.get(o, Atom::THEN) {
            Ok(then) if self.is_callable(then) => {
                let p = self.new_promise();
                self.jobs.push_back(Job::Thenable {
                    promise: p,
                    thenable: v,
                    then,
                });
                add_reaction(self, p, to_generator);
                return Ok(());
            }
            Ok(_) => (v, false),
            Err(t) if t.is_stopped() => return Err(t),
            Err(t) => (t.0, true),
        };
        self.jobs.push_back(Job::Reaction {
            reaction: to_generator,
            value,
            rejected,
        });
        Ok(())
    }

    /// `PerformPromiseThen`. Handlers that cannot be called count as absent;
    /// `derived` is a promise, a capability's scope, or undefined.
    pub fn perform_then(
        &mut self,
        p: Obj,
        on_fulfilled: Value,
        on_rejected: Value,
        derived: Value,
    ) {
        let or_none = |vm: &Vm, f: Value| {
            if vm.is_callable(f) {
                f
            } else {
                Value::UNDEFINED
            }
        };
        let reaction = Reaction {
            on_fulfilled: or_none(self, on_fulfilled),
            on_rejected: or_none(self, on_rejected),
            derived,
            resume: Obj::NONE,
        };
        add_reaction(self, p, reaction);
    }
}

fn new_pending(vm: &mut Vm, proto: Obj) -> Obj {
    let data = PromiseData {
        status: PromiseStatus::Pending,
        result: Value::UNDEFINED,
        reactions: Vec::new(),
        handled: false,
    };
    vm.heap.note(64);
    vm.new_with(proto, Kind::Promise(Box::new(data)))
}

fn settle(vm: &mut Vm, p: Obj, v: Value, rejected: bool) {
    let Kind::Promise(d) = &mut vm.heap.obj_mut(p).kind else {
        return;
    };
    if d.status != PromiseStatus::Pending {
        return;
    }
    d.status = if rejected {
        PromiseStatus::Rejected
    } else {
        PromiseStatus::Fulfilled
    };
    d.result = v;
    let handled = d.handled;
    let reactions = std::mem::take(&mut d.reactions);
    for reaction in reactions {
        vm.jobs.push_back(Job::Reaction {
            reaction,
            value: v,
            rejected,
        });
    }
    if rejected && !handled {
        vm.unhandled.push((p, v));
        if let Some(tell) = vm.on_rejection {
            tell(vm, p, false);
        }
    }
}

fn add_reaction(vm: &mut Vm, p: Obj, reaction: Reaction) {
    let Kind::Promise(d) = &mut vm.heap.obj_mut(p).kind else {
        return;
    };
    let was_handled = std::mem::replace(&mut d.handled, true);
    let (value, status) = (d.result, d.status);
    let rejected = match status {
        PromiseStatus::Pending => {
            d.reactions.push(reaction);
            vm.heap.note(std::mem::size_of::<Reaction>());
            return;
        }
        PromiseStatus::Fulfilled => false,
        PromiseStatus::Rejected => true,
    };
    if rejected && !was_handled {
        forgive(vm, p);
    }
    vm.jobs.push_back(Job::Reaction {
        reaction,
        value,
        rejected,
    });
}

/// Nobody needs to be told if this promise is rejected.
pub fn mark_handled(vm: &mut Vm, p: Obj) {
    if let Kind::Promise(d) = &mut vm.heap.obj_mut(p).kind {
        let (handled, status) = (std::mem::replace(&mut d.handled, true), d.status);
        if !handled && status == PromiseStatus::Rejected {
            forgive(vm, p);
        }
    }
}

/// Somebody listens to a rejected promise after all.
fn forgive(vm: &mut Vm, p: Obj) {
    let list = &mut vm.unhandled;
    // Usually the last one; when many are handled in turn, near the front.
    let len = list.len();
    let place = (0..len.div_ceil(2)).find_map(|i| {
        let back = len - 1 - i;
        if list[back].0 == p {
            Some(back)
        } else {
            (list[i].0 == p).then_some(i)
        }
    });
    if let Some(i) = place {
        if len - i > 64 {
            // Keeping the order is not worth moving a long list each time.
            list.swap_remove(i);
        } else {
            list.remove(i);
        }
    }
    if let Some(tell) = vm.on_rejection {
        tell(vm, p, true);
    }
}

// ---- Jobs ----

pub(crate) fn run_job(vm: &mut Vm, job: Job) -> Res<()> {
    // The queue kept these alive until now.
    match job {
        Job::Reaction {
            reaction: r,
            value,
            rejected,
        } => {
            vm.root(value);
            if !r.resume.is_none() {
                vm.root(r.resume.into());
                return vm.resume_async(r.resume, rejected, value);
            }
            vm.root(r.derived);
            let handler = if rejected {
                r.on_rejected
            } else {
                r.on_fulfilled
            };
            let result = if !handler.is_undefined() {
                vm.root(handler);
                vm.call(handler, Value::UNDEFINED, &[value])
            } else if rejected {
                Err(Throw(value))
            } else {
                Ok(value)
            };
            if let Some(p) = &mut vm.parked {
                p.derived = r.derived;
            }
            finish(vm, r.derived, result)
        }
        Job::Thenable {
            promise,
            thenable,
            then,
        } => {
            vm.root(promise.into());
            vm.root(thenable);
            vm.root(then);
            if let Some(o) = thenable.as_object() {
                if then == vm.intr.promise_then.into() && is_promise(vm, o) && plain_species(vm, o)
                {
                    // `then` would make a promise nobody gets and two
                    // functions that do what a reaction without handlers
                    // does to its derived promise.
                    vm.perform_then(o, Value::UNDEFINED, Value::UNDEFINED, promise.into());
                    return Ok(());
                }
            }
            let (resolve, reject) = resolving_functions(vm, promise);
            // What it throws has to get to the promise, so it runs to its end.
            let old = vm.let_park(false);
            let done = vm.call(then, thenable, &[resolve.into(), reject.into()]);
            vm.let_park(old);
            match done {
                Err(t) if t.is_stopped() => Err(t),
                Err(t) => {
                    if let Some(p) = take_promise(vm, reject) {
                        vm.reject_promise(p, t.0);
                    }
                    Ok(())
                }
                Ok(_) => Ok(()),
            }
        }
        Job::Call { func, args, .. } => {
            for &a in &args {
                vm.root(a);
            }
            vm.root(func);
            vm.call(func, Value::UNDEFINED, &args).map(|_| ())
        }
        Job::Host { run, args, .. } => {
            for &a in &args {
                vm.root(a);
            }
            run(vm, &args)
        }
    }
}

/// Hands a result to whoever waits for it.
pub(crate) fn finish(vm: &mut Vm, derived: Value, result: Res<Value>) -> Res<()> {
    if let Err(t) = &result {
        if t.is_stopped() {
            return Err(*t);
        }
    }
    if let Some(p) = derived.as_object() {
        match result {
            Ok(v) => vm.resolve_promise(p, v),
            Err(t) => vm.reject_promise(p, t.0),
        }
        if vm.ended().is_some() {
            return Err(Throw(Value::STOP));
        }
    } else if let Some(cap) = derived.as_env() {
        let (slot, v) = match result {
            Ok(v) => (ON_RESOLVE, v),
            Err(t) => (ON_REJECT, t.0),
        };
        let f = vm.heap.env(cap).get(slot);
        vm.call(f, Value::UNDEFINED, &[v])?;
    }
    Ok(())
}

// ---- Resolving functions and capabilities ----

/// `CreateResolvingFunctions`. Each holds the promise and the other one; the
/// first call of either takes the promise out of both.
fn resolving_functions(vm: &mut Vm, p: Obj) -> (Obj, Obj) {
    let reject = closure(vm, REJECT, vec![p.into(), Value::UNDEFINED]);
    let resolve = closure(vm, RESOLVE, vec![p.into(), reject.into()]);
    if let Kind::NativeWith(b) = &mut vm.heap.obj_mut(reject).kind {
        b.1[1] = resolve.into();
    }
    (resolve, reject)
}
/// The promise, if neither function has been called before.
fn take_promise(vm: &mut Vm, f: Obj) -> Option<Obj> {
    let take = |vm: &mut Vm, f: Obj| match &mut vm.heap.obj_mut(f).kind {
        Kind::NativeWith(b) if b.1.len() == 2 => {
            let old = (b.1[0], b.1[1]);
            b.1.fill(Value::UNDEFINED);
            old
        }
        _ => (Value::UNDEFINED, Value::UNDEFINED),
    };
    let (p, partner) = take(vm, f);
    if let Some(partner) = partner.as_object() {
        take(vm, partner);
    }
    vm.root(p);
    p.as_object()
}
fn resolve_function(vm: &mut Vm, c: &Call) -> Res<Value> {
    if let Some(p) = take_promise(vm, c.func) {
        let v = c.arg(vm, 0);
        vm.resolve_promise(p, v);
        if vm.ended().is_some() {
            return Err(Throw(Value::STOP));
        }
    }
    Ok(Value::UNDEFINED)
}
fn reject_function(vm: &mut Vm, c: &Call) -> Res<Value> {
    if let Some(p) = take_promise(vm, c.func) {
        let v = c.arg(vm, 0);
        vm.reject_promise(p, v);
    }
    Ok(Value::UNDEFINED)
}

/// `NewPromiseCapability`, with its functions made.
fn new_capability(vm: &mut Vm, ctor: Value) -> Res<Env> {
    if ctor == vm.intr.promise.into() {
        let p = vm.new_promise();
        let (resolve, reject) = resolving_functions(vm, p);
        return Ok(new_scope(vm, &[p.into(), resolve.into(), reject.into()]));
    }
    let Some(f) = ctor.as_object().filter(|_| vm.is_constructor(ctor)) else {
        let t = vm.show(ctor);
        return Err(vm.type_error(&format!("{t} is not a constructor")));
    };
    let cap = new_scope(vm, &[Value::UNDEFINED; 3]);
    let executor = closure(vm, EXECUTOR, vec![Value::env(cap)]);
    let p = vm.construct(f, &[executor.into()], f)?;
    let scope = vm.heap.env(cap);
    if !vm.is_callable(scope.get(ON_RESOLVE)) || !vm.is_callable(scope.get(ON_REJECT)) {
        return Err(
            vm.type_error("The promise constructor did not give two functions to its executor")
        );
    }
    vm.heap.env_mut(cap).set(PROMISE, p);
    Ok(cap)
}
fn new_scope(vm: &mut Vm, values: &[Value]) -> Env {
    let e = vm.heap.scope(Env::NONE, values.len());
    for (i, &v) in values.iter().enumerate() {
        vm.heap.env_mut(e).set(i as u32, v);
    }
    e
}
fn capability_executor(vm: &mut Vm, c: &Call) -> Res<Value> {
    let Some(cap) = vm.captured(c, 0).as_env() else {
        return Ok(Value::UNDEFINED);
    };
    let scope = vm.heap.env(cap);
    if !scope.get(ON_RESOLVE).is_undefined() || !scope.get(ON_REJECT).is_undefined() {
        return Err(vm.type_error("The promise executor has already been called"));
    }
    let (resolve, reject) = (c.arg(vm, 0), c.arg(vm, 1));
    let scope = vm.heap.env_mut(cap);
    scope.set(ON_RESOLVE, resolve);
    scope.set(ON_REJECT, reject);
    Ok(Value::UNDEFINED)
}
fn call_slot(vm: &mut Vm, cap: Env, slot: u32, v: Value) -> Res<Value> {
    let f = vm.heap.env(cap).get(slot);
    vm.call(f, Value::UNDEFINED, &[v])
}
/// `IfAbruptRejectPromise`, and the promise.
fn answer(vm: &mut Vm, cap: Env, result: Res<()>) -> Res<Value> {
    if let Err(t) = result {
        if t.is_stopped() {
            return Err(t);
        }
        call_slot(vm, cap, ON_REJECT, t.0)?;
    }
    Ok(vm.heap.env(cap).get(PROMISE))
}

// ---- The constructor ----

fn constructor(vm: &mut Vm, c: &Call) -> Res<Value> {
    if !c.is_construct() {
        return Err(vm.type_error("Constructor Promise requires 'new'"));
    }
    let executor = c.arg(vm, 0);
    if !vm.is_callable(executor) {
        let t = vm.show(executor);
        return Err(vm.type_error(&format!("Promise resolver {t} is not a function")));
    }
    let proto = vm.proto_from(c.new_target, |i| i.promise_proto)?;
    let p = new_pending(vm, proto);
    let (resolve, reject) = resolving_functions(vm, p);
    if let Some(t) = super::round::start_promise(vm, c, p, [resolve, reject]) {
        return Err(t);
    }
    if let Err(t) = vm.call(executor, Value::UNDEFINED, &[resolve.into(), reject.into()]) {
        if t.is_stopped() {
            return Err(t);
        }
        reject_with(vm, reject.into(), t.0);
    }
    Ok(p.into())
}
/// Rejects the promise that `reject` belongs to, unless it is settled.
pub(crate) fn reject_with(vm: &mut Vm, reject: Value, why: Value) {
    let p = reject.as_object().and_then(|f| take_promise(vm, f));
    if let Some(p) = p {
        vm.reject_promise(p, why);
    }
}

/// `PromiseResolve(ctor, v)` for any constructor.
fn resolve_with(vm: &mut Vm, ctor: Value, v: Value) -> Res<Value> {
    if ctor == vm.intr.promise.into() {
        return vm.promise_resolve(v).map(Value::object);
    }
    if let Some(o) = v.as_object().filter(|&o| is_promise(vm, o)) {
        if vm.get(o, Atom::CONSTRUCTOR)? == ctor {
            return Ok(v);
        }
    }
    let cap = new_capability(vm, ctor)?;
    call_slot(vm, cap, ON_RESOLVE, v)?;
    Ok(vm.heap.env(cap).get(PROMISE))
}

fn this_constructor(vm: &mut Vm, c: &Call) -> Res<Value> {
    if c.this.is_object() {
        return Ok(c.this);
    }
    Err(vm.type_error("Promise methods must be called on a constructor"))
}
fn static_resolve(vm: &mut Vm, c: &Call) -> Res<Value> {
    let ctor = this_constructor(vm, c)?;
    let v = c.arg(vm, 0);
    resolve_with(vm, ctor, v)
}
fn static_reject(vm: &mut Vm, c: &Call) -> Res<Value> {
    let reason = c.arg(vm, 0);
    if c.this == vm.intr.promise.into() {
        let p = vm.new_promise();
        vm.reject_promise(p, reason);
        return Ok(p.into());
    }
    let cap = new_capability(vm, c.this)?;
    call_slot(vm, cap, ON_REJECT, reason)?;
    Ok(vm.heap.env(cap).get(PROMISE))
}
fn static_try(vm: &mut Vm, c: &Call) -> Res<Value> {
    let ctor = this_constructor(vm, c)?;
    let f = c.arg(vm, 0);
    let args = c.args_from(vm, 1);
    let v = match vm.call(f, Value::UNDEFINED, &args) {
        // A promise of the same kind is handed on as it is.
        Ok(v) => return resolve_with(vm, ctor, v),
        Err(t) if t.is_stopped() => return Err(t),
        Err(t) => t.0,
    };
    let cap = new_capability(vm, ctor)?;
    call_slot(vm, cap, ON_REJECT, v)?;
    Ok(vm.heap.env(cap).get(PROMISE))
}
fn static_with_resolvers(vm: &mut Vm, c: &Call) -> Res<Value> {
    let cap = new_capability(vm, c.this)?;
    let o = vm.new_object();
    for (key, slot) in [
        (Atom::PROMISE, PROMISE),
        (Atom::RESOLVE, ON_RESOLVE),
        (Atom::REJECT, ON_REJECT),
    ] {
        let v = vm.heap.env(cap).get(slot);
        vm.put_new(o, key, v, attr::ALL);
    }
    Ok(o.into())
}

// ---- Waiting for several ----

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    All,
    Settled,
    Any,
    Race,
}
impl Mode {
    fn of(data: u32) -> Mode {
        match data {
            0 => Mode::All,
            1 => Mode::Settled,
            2 => Mode::Any,
            _ => Mode::Race,
        }
    }
}

// Slots of the scope that the functions made for one call share.
/// An array that becomes the result. A place is empty until the function for
/// it has been called, which is how a second call is known.
const VALUES: u32 = 0;
const REMAINING: u32 = 1;
const CAPABILITY: u32 = 2;
/// An array of the keys, for the keyed forms.
const NAMES: u32 = 3;

struct Several {
    ctor: Value,
    resolve: Value,
    cap: Env,
    state: Env,
    mode: Mode,
    /// Nothing about the constructor has been replaced.
    plain: bool,
}

/// `GetPromiseResolve`
fn resolve_of(vm: &mut Vm, ctor: Value) -> Res<Value> {
    let f = vm.get_v(ctor, Atom::RESOLVE)?;
    if !vm.is_callable(f) {
        return Err(vm.type_error("The constructor's resolve property is not a function"));
    }
    Ok(vm.root(f))
}

impl Several {
    fn new(vm: &mut Vm, ctor: Value, resolve: Value, cap: Env, mode: Mode, keyed: bool) -> Several {
        let values = vm.new_array(Vec::new());
        let names = if keyed {
            vm.new_array(Vec::new()).into()
        } else {
            Value::UNDEFINED
        };
        let state = new_scope(vm, &[values.into(), Value::int(1), Value::env(cap), names]);
        let i = &vm.intr;
        let plain = ctor == i.promise.into() && resolve == i.promise_resolve.into();
        Several {
            ctor,
            resolve,
            cap,
            state,
            mode,
            plain,
        }
    }

    /// Takes in the promise (or anything) at `index`.
    fn add(&self, vm: &mut Vm, index: u32, v: Value) -> Res<()> {
        if self.mode != Mode::Race {
            if let Some(values) = vm.heap.env(self.state).get(VALUES).as_object() {
                push(vm, values, Value::EMPTY);
            }
        }
        let next = if self.plain {
            vm.promise_resolve(v)?.into()
        } else {
            vm.call(self.resolve, self.ctor, &[v])?
        };
        vm.root(next);
        let scope = vm.heap.env(self.cap);
        let (resolve, reject) = (scope.get(ON_RESOLVE), scope.get(ON_REJECT));
        let element = |vm: &mut Vm, which| -> Value {
            closure(
                vm,
                which,
                vec![Value::env(self.state), Value::from_u32(index)],
            )
            .into()
        };
        let (on_fulfilled, on_rejected) = match self.mode {
            Mode::All => (element(vm, ALL_ELEMENT), reject),
            Mode::Settled => (element(vm, SETTLED_OK), element(vm, SETTLED_ERR)),
            Mode::Any => (resolve, element(vm, ANY_ELEMENT)),
            Mode::Race => (resolve, reject),
        };
        if self.mode != Mode::Race {
            count(vm, self.state, 1);
        }
        if self.plain {
            if let Some(o) = next.as_object() {
                if plain_then(vm, o) && plain_species(vm, o) {
                    // The promise `then` returns is dropped by everyone, so
                    // it is not made.
                    vm.perform_then(o, on_fulfilled, on_rejected, Value::UNDEFINED);
                    return Ok(());
                }
            }
        }
        vm.invoke(next, Atom::THEN, &[on_fulfilled, on_rejected])?;
        Ok(())
    }

    /// Everything has been taken in.
    fn end(&self, vm: &mut Vm) -> Res<()> {
        if self.mode != Mode::Race && count(vm, self.state, -1) == 0 {
            if self.mode == Mode::Any {
                return Err(Throw(all_rejected(vm, self.state)));
            }
            give_values(vm, self.state)?;
        }
        Ok(())
    }
}

/// Changes how many are waited for, and tells.
fn count(vm: &mut Vm, state: Env, by: i32) -> i32 {
    let scope = vm.heap.env_mut(state);
    let n = scope
        .get(REMAINING)
        .as_int()
        .unwrap_or(0)
        .saturating_add(by);
    scope.set(REMAINING, Value::int(n));
    n
}

/// Takes the finished array out of the shared scope: it belongs to the
/// script from here on.
fn take_values(vm: &mut Vm, state: Env) -> Value {
    let values = vm.heap.env(state).get(VALUES);
    vm.heap.env_mut(state).set(VALUES, Value::UNDEFINED);
    vm.root(values)
}

fn give_values(vm: &mut Vm, state: Env) -> Res<Value> {
    let values = take_values(vm, state);
    let names = vm.heap.env(state).get(NAMES);
    let mut result = values;
    if let (Some(names), Some(values)) = (names.as_object(), values.as_object()) {
        let o = vm.new_with(Obj::NONE, Kind::PLAIN);
        let len = vm.heap.obj(names).elems().len();
        for i in 0..len {
            let key = vm.heap.obj(names).elems()[i];
            let v = vm
                .heap
                .obj(values)
                .elems()
                .get(i)
                .copied()
                .unwrap_or_default();
            if let Some(key) = key.as_symbol() {
                vm.create_data_or_throw(o, key, v)?;
            }
        }
        result = o.into();
    }
    match vm.heap.env(state).get(CAPABILITY).as_env() {
        Some(cap) => call_slot(vm, cap, ON_RESOLVE, result),
        None => Ok(Value::UNDEFINED),
    }
}

/// The `AggregateError` of `Promise.any`.
fn all_rejected(vm: &mut Vm, state: Env) -> Value {
    let errors = take_values(vm, state);
    let proto = vm.intr.aggregate_error_proto;
    let e = vm.new_error(proto, "All promises were rejected");
    vm.put_new(e, Atom::ERRORS, errors, attr::HIDDEN);
    e.into()
}

/// Stores the result for one place. `None` when this place already has one,
/// otherwise how many are still waited for.
fn store(vm: &mut Vm, c: &Call, make: impl FnOnce(&mut Vm) -> Value) -> Option<(Env, i32)> {
    let state = vm.captured(c, 0).as_env()?;
    let index = vm.captured(c, 1).as_index()? as usize;
    let values = vm.heap.env(state).get(VALUES).as_object()?;
    if !vm.heap.obj(values).elems().get(index)?.is_empty() {
        return None;
    }
    let v = make(vm);
    *vm.heap.obj_mut(values).elem_mut(index)? = v;
    Some((state, count(vm, state, -1)))
}
fn all_element(vm: &mut Vm, c: &Call) -> Res<Value> {
    let v = c.arg(vm, 0);
    match store(vm, c, |_| v) {
        Some((state, 0)) => give_values(vm, state),
        _ => Ok(Value::UNDEFINED),
    }
}
fn settled(vm: &mut Vm, c: &Call, status: Atom, name: Atom) -> Res<Value> {
    let v = c.arg(vm, 0);
    let stored = store(vm, c, |vm| {
        let o = vm.new_object();
        let status = vm.atom_str(status);
        vm.put_new(o, Atom::STATUS, status, attr::ALL);
        vm.put_new(o, name, v, attr::ALL);
        o.into()
    });
    match stored {
        Some((state, 0)) => give_values(vm, state),
        _ => Ok(Value::UNDEFINED),
    }
}
fn settled_ok(vm: &mut Vm, c: &Call) -> Res<Value> {
    settled(vm, c, Atom::FULFILLED, Atom::VALUE)
}
fn settled_err(vm: &mut Vm, c: &Call) -> Res<Value> {
    settled(vm, c, Atom::REJECTED, Atom::REASON)
}
fn any_element(vm: &mut Vm, c: &Call) -> Res<Value> {
    let v = c.arg(vm, 0);
    let Some((state, 0)) = store(vm, c, |_| v) else {
        return Ok(Value::UNDEFINED);
    };
    let cap = vm.heap.env(state).get(CAPABILITY).as_env();
    let e = all_rejected(vm, state);
    match cap {
        Some(cap) => call_slot(vm, cap, ON_REJECT, e),
        None => Ok(Value::UNDEFINED),
    }
}

/// `all`, `allSettled`, `any` and `race`
fn static_several(vm: &mut Vm, c: &Call) -> Res<Value> {
    let cap = new_capability(vm, c.this)?;
    let result = several(vm, c, cap);
    answer(vm, cap, result)
}
fn several(vm: &mut Vm, c: &Call, cap: Env) -> Res<()> {
    let resolve = resolve_of(vm, c.this)?;
    let s = Several::new(vm, c.this, resolve, cap, Mode::of(c.data), false);
    let mut index = 0;
    let iterable = c.arg(vm, 0);
    each_item(vm, iterable, |vm, v| {
        s.add(vm, index, v)?;
        index += 1;
        Ok(())
    })?;
    s.end(vm)
}

/// `allKeyed` and `allSettledKeyed`
fn static_keyed(vm: &mut Vm, c: &Call) -> Res<Value> {
    let cap = new_capability(vm, c.this)?;
    let result = several_keyed(vm, c, cap);
    answer(vm, cap, result)
}
fn several_keyed(vm: &mut Vm, c: &Call, cap: Env) -> Res<()> {
    let resolve = resolve_of(vm, c.this)?;
    let Some(promises) = c.arg(vm, 0).as_object() else {
        return Err(vm.type_error("The promises must be given as an object"));
    };
    let s = Several::new(vm, c.this, resolve, cap, Mode::of(c.data), true);
    let mut index = 0;
    for key in vm.own_keys(promises)? {
        let mark = vm.mark();
        vm.tick()?;
        if vm.get_own(promises, key)?.is_some_and(|p| p.enumerable()) {
            let v = vm.get(promises, key)?;
            if let Some(names) = vm.heap.env(s.state).get(NAMES).as_object() {
                // Any key, wrapped the way symbols are: this array never
                // leaves the engine, and a string would have to be made.
                push(vm, names, Value::symbol(key));
            }
            s.add(vm, index, v)?;
            index += 1;
        }
        vm.release(mark);
    }
    s.end(vm)
}

// ---- The prototype ----

fn proto_then(vm: &mut Vm, c: &Call) -> Res<Value> {
    let Some(p) = c.this.as_object().filter(|&o| is_promise(vm, o)) else {
        let t = vm.show(c.this);
        return Err(vm.type_error(&format!("Promise.prototype.then needs a promise, not {t}")));
    };
    let (on_fulfilled, on_rejected) = (c.arg(vm, 0), c.arg(vm, 1));
    then(vm, p, on_fulfilled, on_rejected)
}
fn then(vm: &mut Vm, p: Obj, on_fulfilled: Value, on_rejected: Value) -> Res<Value> {
    let default = vm.intr.promise;
    let ctor = if plain_species(vm, p) {
        default
    } else {
        vm.species(p, default)?
    };
    let (result, derived) = if ctor == default {
        let v = Value::object(vm.new_promise());
        (v, v)
    } else {
        let cap = new_capability(vm, ctor.into())?;
        (vm.heap.env(cap).get(PROMISE), Value::env(cap))
    };
    vm.perform_then(p, on_fulfilled, on_rejected, derived);
    Ok(result)
}

fn proto_catch(vm: &mut Vm, c: &Call) -> Res<Value> {
    let on_rejected = c.arg(vm, 0);
    if let Some(p) = c.this.as_object() {
        if plain_then(vm, p) {
            return then(vm, p, Value::UNDEFINED, on_rejected);
        }
    }
    vm.invoke(c.this, Atom::THEN, &[Value::UNDEFINED, on_rejected])
}

fn proto_finally(vm: &mut Vm, c: &Call) -> Res<Value> {
    let Some(p) = c.this.as_object() else {
        return Err(vm.type_error("Promise.prototype.finally needs an object"));
    };
    let default = vm.intr.promise;
    let ctor = vm.species(p, default)?;
    let f = c.arg(vm, 0);
    let (on_fulfilled, on_rejected) = if vm.is_callable(f) {
        let values = vec![f, ctor.into()];
        (
            closure(vm, THEN_FINALLY, values.clone()).into(),
            closure(vm, CATCH_FINALLY, values).into(),
        )
    } else {
        (f, f)
    };
    vm.invoke(c.this, Atom::THEN, &[on_fulfilled, on_rejected])
}
/// Runs the function given to `finally`, waits for what it returns, and then
/// goes on with the result there was.
fn after(vm: &mut Vm, c: &Call, which: u32) -> Res<Value> {
    let (f, ctor) = (vm.captured(c, 0), vm.captured(c, 1));
    let v = c.arg(vm, 0);
    let result = vm.call(f, Value::UNDEFINED, &[])?;
    let p = resolve_with(vm, ctor, result)?;
    vm.root(p);
    let go_on = closure(vm, which, vec![v]);
    vm.invoke(p, Atom::THEN, &[go_on.into()])
}
fn then_finally(vm: &mut Vm, c: &Call) -> Res<Value> {
    after(vm, c, GIVE)
}
fn catch_finally(vm: &mut Vm, c: &Call) -> Res<Value> {
    after(vm, c, THROW)
}
fn give(vm: &mut Vm, c: &Call) -> Res<Value> {
    Ok(vm.captured(c, 0))
}
fn throw(vm: &mut Vm, c: &Call) -> Res<Value> {
    Err(Throw(vm.captured(c, 0)))
}

pub(crate) fn init(vm: &mut Vm) {
    let object_proto = vm.intr.object_proto;
    let proto = vm.new_with(object_proto, Kind::PLAIN);
    vm.intr.promise_proto = proto;
    let ctor = vm.def_class("Promise", 1, constructor, proto);
    vm.intr.promise = ctor;

    vm.intr.promise_then = vm.def_fn(proto, "then", 2, proto_then);
    let closures: [(u8, crate::vm::NativeFn); 11] = [
        (1, resolve_function),
        (1, reject_function),
        (2, capability_executor),
        (1, all_element),
        (1, settled_ok),
        (1, settled_err),
        (1, any_element),
        (1, then_finally),
        (1, catch_finally),
        (0, give),
        (0, throw),
    ];
    for (length, run) in closures {
        vm.register(Atom::EMPTY, length, run);
    }

    vm.def_fn(proto, "catch", 1, proto_catch);
    vm.def_fn(proto, "finally", 1, proto_finally);
    vm.def_tag(proto, "Promise");

    vm.def_fn_data(ctor, "all", 1, static_several, 0);
    vm.def_fn_data(ctor, "allSettled", 1, static_several, 1);
    vm.def_fn_data(ctor, "any", 1, static_several, 2);
    vm.def_fn_data(ctor, "race", 1, static_several, 3);
    vm.def_fn_data(ctor, "allKeyed", 1, static_keyed, 0);
    vm.def_fn_data(ctor, "allSettledKeyed", 1, static_keyed, 1);
    vm.def_fn(ctor, "reject", 1, static_reject);
    vm.intr.promise_resolve = vm.def_fn(ctor, "resolve", 1, static_resolve);
    vm.def_fn(ctor, "try", 1, static_try);
    vm.def_fn(ctor, "withResolvers", 0, static_with_resolvers);
    vm.intr.promise_species = vm.def_getter(ctor, sym::SPECIES, species_getter);
}
