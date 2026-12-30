//! `Observable` and `Subscriber`: values that come one after the other, such
//! as the events of a button, which are followed and changed as lists are.
//!
//! The functions follow the draft closely, because the order in which things
//! happen is something scripts can see. Whoever follows an observable is an
//! [`Observer`]: the functions of a script, or steps of our own for `map` and
//! the others, which follow one observable to feed another.

use crate::abort::{self, Then};
use crate::conv;
use crate::idl::{need, op, ro, Interface, INTERFACE};
use crate::page::page;
use crate::streams::{caught, hold, host_data, is, of, react};
use crate::windows::{called_for, caller};
use kobo_js::atom::{sym, Atom};
use kobo_js::data::Kind;
use kobo_js::vm::IterRec;
use kobo_js::{Call, Obj, RealmId, Res, Throw, Value, Vm};
use std::collections::VecDeque;

pub static OBSERVABLE: Interface = Interface {
    name: "Observable",
    make: Some((1, construct)),
    methods: &[
        op("subscribe", 0, subscribe_method),
        op("takeUntil", 1, take_until),
        op("map", 1, with_function).with(MAP),
        op("filter", 1, with_function).with(FILTER),
        op("take", 1, with_amount).with(TAKE),
        op("drop", 1, with_amount).with(DROP),
        op("flatMap", 1, with_function).with(FLAT_MAP),
        op("switchMap", 1, with_function).with(SWITCH_MAP),
        op("inspect", 0, inspect),
        op("catch", 1, with_function).with(CATCH),
        op("finally", 1, with_function).with(FINALLY),
        op("toArray", 0, wait).with(TO_ARRAY),
        op("forEach", 1, wait).with(FOR_EACH),
        op("every", 1, wait).with(EVERY),
        op("first", 0, wait).with(FIRST),
        op("last", 0, wait).with(LAST),
        op("find", 1, wait).with(FIND),
        op("some", 1, wait).with(SOME),
        op("reduce", 1, wait).with(REDUCE),
    ],
    statics: &[op("from", 1, from_method)],
    ..INTERFACE
};
pub static SUBSCRIBER: Interface = Interface {
    name: "Subscriber",
    attrs: &[ro("active", active), ro("signal", signal)],
    methods: &[
        op("next", 1, next_method),
        op("error", 1, error_method),
        op("complete", 0, complete_method),
        op("addTeardown", 1, teardown_method),
    ],
    ..INTERFACE
};

pub fn install(vm: &mut Vm) {
    crate::idl::install(vm, &OBSERVABLE);
    crate::idl::install(vm, &SUBSCRIBER);
}

// ---- Observables ----

/// Begins to feed a subscriber, with what the observable was made with.
type Start = fn(&mut Vm, Obj, Value) -> Res<()>;
#[derive(Clone, Copy)]
enum Source {
    Script(Value, RealmId),
    Native(Start, Value),
}
struct Observable {
    source: Source,
    /// Whom it feeds. Several observers share one as long as it lasts.
    now: Option<Obj>,
}
host_data!(Observable, |s, m| {
    match s.source {
        Source::Script(v, _) | Source::Native(_, v) => m.value(v),
    }
    s.now.iter().for_each(|&o| m.object(o));
});

struct Subscriber {
    active: bool,
    signal: Obj,
    teardowns: Vec<(Value, RealmId)>,
    observers: Vec<Obj>,
}
host_data!(Subscriber, |s, m| {
    m.object(s.signal);
    s.teardowns.iter().for_each(|t| m.value(t.0));
    s.observers.iter().for_each(|&o| m.object(o));
});

/// Something of our own that is told of a value, with the state it was given.
type Step = fn(&mut Vm, Value, Value) -> Res<()>;
#[derive(Clone, Copy)]
enum Steps {
    /// Functions of a script, each of which may be missing.
    Script {
        next: Value,
        error: Value,
        complete: Value,
        by: RealmId,
    },
    Native {
        next: Step,
        error: Step,
        complete: Step,
        state: Value,
    },
}
struct Observer {
    steps: Steps,
    /// The signals that end its subscription, and what each of them was asked
    /// to call with.
    watched: Vec<(Value, Value)>,
}
host_data!(Observer, |s, m| {
    match s.steps {
        Steps::Script {
            next,
            error,
            complete,
            ..
        } => m.values(&[next, error, complete]),
        Steps::Native { state, .. } => m.value(state),
    }
    for w in &s.watched {
        m.values(&[w.0, w.1]);
    }
});
/// One subscription, for the signal that may end it.
struct Watch {
    subscriber: Obj,
    observer: Obj,
}
host_data!(Watch, |s, m| {
    m.object(s.subscriber);
    m.object(s.observer);
});

fn construct(vm: &mut Vm, c: &Call) -> Res<Value> {
    if !c.is_construct() {
        return Err(vm.type_error("Constructor Observable requires 'new'"));
    }
    need(vm, c, 1)?;
    let f = c.arg(vm, 0);
    let f = conv::callback(vm, f)?;
    let source = Source::Script(f, caller(vm));
    crate::idl::construct(vm, c, &OBSERVABLE, Observable { source, now: None })
}
fn new_native(vm: &mut Vm, start: Start, state: Value) -> Obj {
    let source = Source::Native(start, state);
    crate::idl::new_object(vm, &OBSERVABLE, Observable { source, now: None })
}
fn from_method(vm: &mut Vm, c: &Call) -> Res<Value> {
    need(vm, c, 1)?;
    let v = c.arg(vm, 0);
    from(vm, v).map(Value::from)
}
fn this_observable(vm: &mut Vm, c: &Call) -> Res<Obj> {
    match is::<Observable>(vm, c.this) {
        Some(o) => Ok(o),
        None => crate::idl::illegal_this(vm),
    }
}
fn this_subscriber(vm: &mut Vm, c: &Call) -> Res<Obj> {
    match is::<Subscriber>(vm, c.this) {
        Some(o) => Ok(o),
        None => crate::idl::illegal_this(vm),
    }
}
/// The object that a state of ours is kept on.
fn obj(v: Value) -> Obj {
    v.as_object().expect("a state is an object")
}

fn active(vm: &mut Vm, c: &Call) -> Res<Value> {
    let s = this_subscriber(vm, c)?;
    Ok(Value::bool(is_active(vm, s)))
}
fn signal(vm: &mut Vm, c: &Call) -> Res<Value> {
    let s = this_subscriber(vm, c)?;
    Ok(signal_of(vm, s))
}
fn next_method(vm: &mut Vm, c: &Call) -> Res<Value> {
    let s = this_subscriber(vm, c)?;
    need(vm, c, 1)?;
    let v = c.arg(vm, 0);
    next(vm, s, v)?;
    Ok(Value::UNDEFINED)
}
fn error_method(vm: &mut Vm, c: &Call) -> Res<Value> {
    let s = this_subscriber(vm, c)?;
    need(vm, c, 1)?;
    let v = c.arg(vm, 0);
    error(vm, s, v)?;
    Ok(Value::UNDEFINED)
}
fn complete_method(vm: &mut Vm, c: &Call) -> Res<Value> {
    let s = this_subscriber(vm, c)?;
    complete(vm, s)?;
    Ok(Value::UNDEFINED)
}
fn teardown_method(vm: &mut Vm, c: &Call) -> Res<Value> {
    let s = this_subscriber(vm, c)?;
    need(vm, c, 1)?;
    let f = c.arg(vm, 0);
    let f = conv::callback(vm, f)?;
    let by = caller(vm);
    add_teardown(vm, s, f, by)?;
    Ok(Value::UNDEFINED)
}

fn is_active(vm: &mut Vm, s: Obj) -> bool {
    of::<Subscriber>(vm, s).active
}
fn signal_of(vm: &mut Vm, s: Obj) -> Value {
    of::<Subscriber>(vm, s).signal.into()
}
/// Whether the window that something is of is still shown. Nothing goes on in
/// one that has gone.
fn is_live(vm: &mut Vm, o: Obj) -> bool {
    let r = vm.realm_of(o);
    crate::frame::is_live(page(vm), r)
}
/// Tells the window that something is of about an error nobody took.
fn tell(vm: &mut Vm, o: Obj, e: Value) -> Res<()> {
    if !is_live(vm, o) {
        return Ok(());
    }
    vm.root(e);
    let r = vm.realm_of(o);
    vm.in_realm(r, |vm| crate::script::report(vm, e))
}
/// Calls a function of a script. What it throws is the inner error; an outer
/// one means that scripts were stopped.
fn call(vm: &mut Vm, f: Value, by: RealmId, args: &[Value]) -> Res<Result<Value, Value>> {
    if let Some(f) = f.as_object() {
        let own = vm.function_realm(f).unwrap_or(vm.realm_of(f));
        if !crate::frame::is_live(page(vm), own) {
            return Ok(Ok(Value::UNDEFINED));
        }
    }
    let done = called_for(vm, by, |vm| vm.call(f, Value::UNDEFINED, args));
    let done = caught(done)?;
    match done {
        Ok(v) | Err(v) => vm.root(v),
    };
    Ok(done)
}

/// A `signal` that options may have.
fn signal_in(vm: &mut Vm, options: Value) -> Res<Option<Value>> {
    let Some(v) = conv::member(vm, options, "signal")? else {
        return Ok(None);
    };
    // Which throws for what is no signal.
    abort::is_aborted(vm, v)?;
    vm.root(v);
    Ok(Some(v))
}
/// What `subscribe` and `inspect` are told: a function or a dictionary.
fn functions<const N: usize>(vm: &mut Vm, v: Value, names: [&str; N]) -> Res<[Value; N]> {
    if !v.is_nullish() && !v.is_object() {
        return Err(vm.type_error("The observer is neither a function nor an object."));
    }
    let mut all = [Value::UNDEFINED; N];
    let just_next = vm.is_callable(v);
    for (f, name) in all.iter_mut().zip(names) {
        if !just_next {
            *f = crate::streams::function_member(vm, v, name)?;
        } else if name == "next" {
            *f = v;
        }
    }
    Ok(all)
}

fn subscribe_method(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = this_observable(vm, c)?;
    let (observer, options) = (c.arg(vm, 0), c.arg(vm, 1));
    let [complete, error, next] = functions(vm, observer, ["complete", "error", "next"])?;
    let signal = signal_in(vm, options)?;
    let by = caller(vm);
    let steps = Steps::Script {
        next,
        error,
        complete,
        by,
    };
    subscribe(vm, o, steps, signal.as_slice())?;
    Ok(Value::UNDEFINED)
}
/// Has an observable tell of its values, until one of the signals aborts.
fn subscribe(vm: &mut Vm, o: Obj, steps: Steps, signals: &[Value]) -> Res<()> {
    if !is_live(vm, o) {
        return Ok(());
    }
    vm.root(o.into());
    let r = vm.realm_of(o);
    vm.in_realm(r, |vm| {
        let watched = Vec::new();
        let observer = hold(vm, Observer { steps, watched });
        let now = of::<Observable>(vm, o).now;
        let now = now.filter(|&s| is_active(vm, s));
        let s = match now {
            Some(s) => s,
            None => new_subscriber(vm, o),
        };
        vm.root(s.into());
        of::<Subscriber>(vm, s).observers.push(observer);
        for &signal in signals {
            if let Some(reason) = abort::reason_of(vm, signal)? {
                leave(vm, s, observer, reason)?;
                break;
            }
            let watch = Watch {
                subscriber: s,
                observer,
            };
            let watch: Value = hold(vm, watch).into();
            of::<Observer>(vm, observer).watched.push((signal, watch));
            abort::on_abort(vm, signal, Then::Run(ended, watch));
        }
        if now.is_some() {
            return Ok(());
        }
        match of::<Observable>(vm, o).source {
            Source::Native(start, state) => start(vm, s, state),
            Source::Script(f, by) => match call(vm, f, by, &[s.into()])? {
                Ok(_) => Ok(()),
                Err(e) => error(vm, s, e),
            },
        }
    })
}
fn new_subscriber(vm: &mut Vm, o: Obj) -> Obj {
    let signal = abort::new_signal(vm);
    let new = Subscriber {
        active: true,
        signal,
        teardowns: Vec::new(),
        observers: Vec::new(),
    };
    let s = crate::idl::new_object(vm, &SUBSCRIBER, new);
    of::<Observable>(vm, o).now = Some(s);
    s
}
/// A signal has ended one subscription.
fn ended(vm: &mut Vm, watch: Value, reason: Value) -> Res<()> {
    let w = of::<Watch>(vm, obj(watch));
    let (s, observer) = (w.subscriber, w.observer);
    leave(vm, s, observer, reason)
}
/// Takes one observer away. When it was the last, nobody wants the values.
fn leave(vm: &mut Vm, s: Obj, observer: Obj, reason: Value) -> Res<()> {
    unwatch(vm, observer);
    let sub = of::<Subscriber>(vm, s);
    if !sub.active {
        return Ok(());
    }
    sub.observers.retain(|&o| o != observer);
    if sub.observers.is_empty() {
        return close(vm, s, reason);
    }
    Ok(())
}
/// Signals that outlive a subscription need not know of it any more.
fn unwatch(vm: &mut Vm, observer: Obj) {
    let watched = std::mem::take(&mut of::<Observer>(vm, observer).watched);
    for (signal, watch) in watched {
        abort::off_abort(vm, signal, watch);
    }
}
/// The end of what feeds a subscriber, however it came about.
fn close(vm: &mut Vm, s: Obj, reason: Value) -> Res<()> {
    vm.root(s.into());
    let sub = of::<Subscriber>(vm, s);
    if !std::mem::replace(&mut sub.active, false) {
        return Ok(());
    }
    let signal = sub.signal;
    for o in sub.observers.clone() {
        unwatch(vm, o);
    }
    abort::signal_abort(vm, signal, reason)?;
    while let Some((f, by)) = of::<Subscriber>(vm, s).teardowns.pop() {
        if !is_live(vm, s) {
            break;
        }
        tear_down(vm, s, f, by)?;
    }
    Ok(())
}
fn tear_down(vm: &mut Vm, s: Obj, f: Value, by: RealmId) -> Res<()> {
    vm.root(f);
    match call(vm, f, by, &[])? {
        Ok(_) => Ok(()),
        Err(e) => tell(vm, s, e),
    }
}
fn add_teardown(vm: &mut Vm, s: Obj, f: Value, by: RealmId) -> Res<()> {
    if !is_live(vm, s) {
        return Ok(());
    }
    let sub = of::<Subscriber>(vm, s);
    if sub.active {
        sub.teardowns.push((f, by));
        vm.heap.note(24);
        return Ok(());
    }
    tear_down(vm, s, f, by)
}
fn next(vm: &mut Vm, s: Obj, v: Value) -> Res<()> {
    if !is_active(vm, s) || !is_live(vm, s) {
        return Ok(());
    }
    vm.root(s.into());
    vm.root(v);
    // Those that come while it is told only hear of what comes after it.
    let all = of::<Subscriber>(vm, s).observers.clone();
    for &o in &all {
        vm.root(o.into());
    }
    for o in all {
        match of::<Observer>(vm, o).steps {
            Steps::Native { next, state, .. } => next(vm, state, v)?,
            Steps::Script { next, .. } if next.is_undefined() => {}
            Steps::Script { next, by, .. } => {
                if let Err(e) = call(vm, next, by, &[v])? {
                    tell(vm, s, e)?;
                }
            }
        }
    }
    Ok(())
}
fn error(vm: &mut Vm, s: Obj, e: Value) -> Res<()> {
    vm.root(e);
    if !is_active(vm, s) {
        return tell(vm, s, e);
    }
    if !is_live(vm, s) {
        return Ok(());
    }
    for o in finish(vm, s, e)? {
        match of::<Observer>(vm, o).steps {
            Steps::Native { error, state, .. } => error(vm, state, e)?,
            Steps::Script { error, .. } if error.is_undefined() => tell(vm, s, e)?,
            Steps::Script { error, by, .. } => {
                if let Err(e) = call(vm, error, by, &[e])? {
                    tell(vm, s, e)?;
                }
            }
        }
    }
    Ok(())
}
fn complete(vm: &mut Vm, s: Obj) -> Res<()> {
    if !is_active(vm, s) || !is_live(vm, s) {
        return Ok(());
    }
    for o in finish(vm, s, Value::UNDEFINED)? {
        match of::<Observer>(vm, o).steps {
            Steps::Native {
                complete, state, ..
            } => complete(vm, state, Value::UNDEFINED)?,
            Steps::Script { complete, .. } if complete.is_undefined() => {}
            Steps::Script { complete, by, .. } => {
                if let Err(e) = call(vm, complete, by, &[])? {
                    tell(vm, s, e)?;
                }
            }
        }
    }
    Ok(())
}
/// Closes a subscriber, and gives those who are to hear why.
fn finish(vm: &mut Vm, s: Obj, reason: Value) -> Res<Vec<Obj>> {
    close(vm, s, reason)?;
    let all = std::mem::take(&mut of::<Subscriber>(vm, s).observers);
    for &o in &all {
        vm.root(o.into());
    }
    Ok(all)
}

// ---- What observables are made from ----

/// `Observable.from`: another observable, or what can be walked or waited for.
fn from(vm: &mut Vm, v: Value) -> Res<Obj> {
    let Some(o) = v.as_object().filter(|_| v.is_object()) else {
        return Err(vm.type_error("The value cannot be converted to an Observable."));
    };
    vm.root(v);
    if is::<Observable>(vm, v).is_some() {
        return Ok(o);
    }
    // The methods are only looked at here. They are looked up once more when
    // somebody subscribes, as the value may have changed until then.
    if vm.method(v, sym::ASYNC_ITERATOR)?.is_some() {
        return Ok(new_native(vm, walk_async, v));
    }
    if vm.method(v, sym::ITERATOR)?.is_some() {
        return Ok(new_native(vm, walk, v));
    }
    if matches!(vm.heap.head(o).kind, Kind::Promise(_)) {
        return Ok(new_native(vm, wait_for, v));
    }
    Err(vm.type_error("The value cannot be converted to an Observable."))
}

/// An iterator that is being walked for a subscriber.
struct Walk {
    r: IterRec,
    /// What looking for its `next` has thrown, which counts as thrown by the
    /// first step.
    broken: Option<Value>,
    to: Obj,
    /// It has come to its end or failed, and needs no closing.
    done: bool,
}
host_data!(Walk, |s, m| {
    m.values(&[s.r.iter, s.r.next]);
    s.broken.iter().for_each(|&v| m.value(v));
    m.object(s.to);
});
/// Notes a walk, which is ended when the subscriber is closed.
fn begin(vm: &mut Vm, to: Obj, r: IterRec, broken: Option<Value>, end: Step) -> Obj {
    let walk = Walk {
        r,
        broken,
        to,
        done: false,
    };
    let walk = hold(vm, walk);
    let signal = signal_of(vm, to);
    abort::on_abort(vm, signal, Then::Run(end, walk.into()));
    walk
}
fn walk(vm: &mut Vm, s: Obj, v: Value) -> Res<()> {
    if !is_active(vm, s) {
        return Ok(());
    }
    let opened = vm.iter_open(v);
    let r = match caught(opened)? {
        Ok(r) => r,
        Err(e) => return error(vm, s, e),
    };
    vm.root(r.iter);
    vm.root(r.next);
    if !is_active(vm, s) {
        return Ok(());
    }
    let walk = begin(vm, s, r, None, close_walk);
    let mark = vm.mark();
    while is_active(vm, s) {
        let step = vm.iter_step(&r);
        match caught(step)? {
            Ok(Some(v)) => next(vm, s, v)?,
            Ok(None) => {
                of::<Walk>(vm, walk).done = true;
                return complete(vm, s);
            }
            Err(e) => {
                of::<Walk>(vm, walk).done = true;
                return error(vm, s, e);
            }
        }
        vm.release(mark);
    }
    Ok(())
}
const NO_RESULT: &str = "The iterator's return() did not give an Object.";
fn close_walk(vm: &mut Vm, walk: Value, _: Value) -> Res<()> {
    let w = of::<Walk>(vm, obj(walk));
    let (iter, s) = (w.r.iter, w.to);
    if std::mem::replace(&mut w.done, true) {
        return Ok(());
    }
    let closed = match vm.method(iter, Atom::RETURN) {
        Ok(None) => return Ok(()),
        Ok(Some(f)) => vm.call(f, iter, &[]),
        Err(e) => Err(e),
    };
    // Whoever aborts has not begun this walk, and is not to get its errors.
    let e = match caught(closed)? {
        Ok(v) if v.is_object() => return Ok(()),
        Ok(_) => vm.type_error(NO_RESULT).value(),
        Err(e) => e,
    };
    tell(vm, s, e)
}

fn walk_async(vm: &mut Vm, s: Obj, v: Value) -> Res<()> {
    if !is_active(vm, s) {
        return Ok(());
    }
    let opened = open_async(vm, v);
    let (r, broken) = match caught(opened)? {
        Ok(x) => x,
        Err(e) => return error(vm, s, e),
    };
    vm.root(r.iter);
    vm.root(r.next);
    if !is_active(vm, s) {
        return Ok(());
    }
    let walk = begin(vm, s, r, broken, close_async);
    step_async(vm, walk)
}
fn open_async(vm: &mut Vm, v: Value) -> Res<(IterRec, Option<Value>)> {
    let Some(f) = vm.method(v, sym::ASYNC_ITERATOR)? else {
        return Ok((vm.iter_open_wrapped(v)?, None));
    };
    let iter = vm.call(f, v, &[])?;
    if !iter.is_object() {
        return Err(vm.type_error("The iterator is not an object."));
    }
    vm.root(iter);
    let found = vm.get_v(iter, Atom::NEXT);
    let (next, broken) = match caught(found)? {
        Ok(next) => (next, None),
        Err(e) => (Value::UNDEFINED, Some(vm.root(e))),
    };
    Ok((IterRec { iter, next }, broken))
}
fn step_async(vm: &mut Vm, walk: Obj) -> Res<()> {
    let w = of::<Walk>(vm, walk);
    let (r, s, broken) = (w.r, w.to, w.broken.take());
    if !is_active(vm, s) {
        return Ok(());
    }
    let step = match broken {
        Some(e) => Err(Throw(e)),
        None => vm.call(r.next, r.iter, &[]),
    };
    if step.is_err() {
        of::<Walk>(vm, walk).done = true;
    }
    let p = crate::streams::as_promise(vm, step)?;
    react(vm, p, Some(stepped), Some(failed), walk.into());
    Ok(())
}
/// The value of an iterator's result, or nothing when that is the last.
fn read(vm: &mut Vm, result: Value) -> Res<Option<Value>> {
    if !result.is_object() {
        return Err(vm.type_error("The iterator's result is not an object."));
    }
    let done = vm.get_v(result, Atom::DONE)?;
    if vm.truthy(done) {
        return Ok(None);
    }
    vm.get_v(result, Atom::VALUE).map(Some)
}
fn stepped(vm: &mut Vm, c: &Call) -> Res<Value> {
    let walk = obj(vm.captured(c, 0));
    let s = of::<Walk>(vm, walk).to;
    let result = c.arg(vm, 0);
    let found = read(vm, result);
    match caught(found)? {
        Ok(Some(v)) => {
            next(vm, s, v)?;
            step_async(vm, walk)?;
        }
        Ok(None) => {
            of::<Walk>(vm, walk).done = true;
            complete(vm, s)?;
        }
        Err(e) => {
            of::<Walk>(vm, walk).done = true;
            error(vm, s, e)?;
        }
    }
    Ok(Value::UNDEFINED)
}
fn failed(vm: &mut Vm, c: &Call) -> Res<Value> {
    let walk = obj(vm.captured(c, 0));
    let e = c.arg(vm, 0);
    let w = of::<Walk>(vm, walk);
    w.done = true;
    let s = w.to;
    error(vm, s, e)?;
    Ok(Value::UNDEFINED)
}
fn close_async(vm: &mut Vm, walk: Value, reason: Value) -> Res<()> {
    let w = of::<Walk>(vm, obj(walk));
    let iter = w.r.iter;
    if std::mem::replace(&mut w.done, true) {
        return Ok(());
    }
    let found = vm.method(iter, Atom::RETURN);
    let f = match caught(found)? {
        Ok(None) => return Ok(()),
        Ok(Some(f)) => f,
        Err(e) => {
            // It is told as a promise that nobody has looked after.
            crate::streams::rejected(vm, e);
            return Ok(());
        }
    };
    let p = crate::streams::call_for_promise(vm, f, iter, &[reason])?;
    crate::streams::react_then(vm, p, Some(check_closed), None, Value::UNDEFINED);
    Ok(())
}
fn check_closed(vm: &mut Vm, c: &Call) -> Res<Value> {
    if c.arg(vm, 0).is_object() {
        return Ok(Value::UNDEFINED);
    }
    Err(vm.type_error(NO_RESULT))
}

fn wait_for(vm: &mut Vm, s: Obj, p: Value) -> Res<()> {
    if is_active(vm, s) {
        react(vm, obj(p), Some(kept), Some(broken), s.into());
    }
    Ok(())
}
fn kept(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (s, v) = (obj(vm.captured(c, 0)), c.arg(vm, 0));
    next(vm, s, v)?;
    complete(vm, s)?;
    Ok(Value::UNDEFINED)
}
fn broken(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (s, e) = (obj(vm.captured(c, 0)), c.arg(vm, 0));
    error(vm, s, e)?;
    Ok(Value::UNDEFINED)
}

/// The events of a target, for `when`.
struct Events {
    target: Obj,
    kind: Atom,
    capture: bool,
    passive: Option<bool>,
}
host_data!(Events, |s, m| { m.object(s.target) });
/// An observable of the events of one kind that a target hears of.
pub fn of_events(
    vm: &mut Vm,
    target: Obj,
    kind: Atom,
    capture: bool,
    passive: Option<bool>,
) -> Obj {
    let events = Events {
        target,
        kind,
        capture,
        passive,
    };
    let events = hold(vm, events).into();
    new_native(vm, listen, events)
}
fn listen(vm: &mut Vm, s: Obj, events: Value) -> Res<()> {
    if !is_active(vm, s) {
        return Ok(());
    }
    let f = crate::streams::callback(vm, heard, vec![s.into()]);
    let signal = signal_of(vm, s);
    let e = of::<Events>(vm, obj(events));
    let (target, kind, capture, passive) = (e.target, e.kind, e.capture, e.passive);
    crate::event::listen_until(vm, target, kind, f, (capture, passive), signal);
    Ok(())
}
fn heard(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (s, e) = (obj(vm.captured(c, 0)), c.arg(vm, 0));
    next(vm, s, e)?;
    Ok(Value::UNDEFINED)
}

// ---- What makes one observable of another ----

const MAP: u32 = 0;
const FILTER: u32 = 1;
const FLAT_MAP: u32 = 2;
const SWITCH_MAP: u32 = 3;
const CATCH: u32 = 4;
const FINALLY: u32 = 5;
const TAKE: u32 = 6;
const DROP: u32 = 7;

/// What an observable does with the values of the one it was made of.
struct Plan {
    from: Obj,
    what: u32,
    f: Value,
    by: RealmId,
    amount: u64,
}
host_data!(Plan, |s, m| {
    m.object(s.from);
    m.value(s.f);
});
/// How far one subscription to such an observable has come.
struct Flow {
    to: Obj,
    f: Value,
    by: RealmId,
    /// The number of the next value, or how many are left to take or to drop.
    count: u64,
    /// Values that wait for the observable made of an earlier one to end.
    queue: VecDeque<Value>,
    busy: bool,
    /// The source has no more.
    over: bool,
    /// How many of those observables have ended while the next was begun, one
    /// inside of the other.
    nested: u32,
    /// The next value waits for the innermost of them to return, as there were
    /// many.
    put_off: bool,
    /// What ends the observable that `switchMap` follows now.
    inner: Option<Obj>,
}
host_data!(Flow, |s, m| {
    m.object(s.to);
    m.value(s.f);
    s.queue.iter().for_each(|&v| m.value(v));
    s.inner.iter().for_each(|&o| m.object(o));
});
/// So many may be inside of one another before the stack is spared.
const NESTED: u32 = 24;

fn make(vm: &mut Vm, from: Obj, what: u32, f: Value, amount: u64) -> Value {
    let by = caller(vm);
    let r = vm.realm_of(from);
    vm.in_realm(r, |vm| {
        let plan = Plan {
            from,
            what,
            f,
            by,
            amount,
        };
        let plan = hold(vm, plan).into();
        new_native(vm, flow, plan).into()
    })
}
fn with_function(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = this_observable(vm, c)?;
    need(vm, c, 1)?;
    let f = c.arg(vm, 0);
    let f = conv::callback(vm, f)?;
    Ok(make(vm, o, c.data, f, 0))
}
fn with_amount(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = this_observable(vm, c)?;
    need(vm, c, 1)?;
    let v = c.arg(vm, 0);
    let n = vm.to_number(v)?;
    // `unsigned long long`: what is below nothing counts from the other end.
    let n = if n.is_finite() { n.trunc() } else { 0.0 };
    let n = n.rem_euclid(18_446_744_073_709_551_616.0) as u64;
    Ok(make(vm, o, c.data, Value::UNDEFINED, n))
}

/// Passes on what one observable tells to the subscriber of another.
fn pass(vm: &mut Vm, from: Obj, to: Obj) -> Res<()> {
    let steps = Steps::Native {
        next: |vm, to, v| next(vm, obj(to), v),
        error: |vm, to, e| error(vm, obj(to), e),
        complete: |vm, to, _| complete(vm, obj(to)),
        state: to.into(),
    };
    let signal = signal_of(vm, to);
    subscribe(vm, from, steps, &[signal])
}
fn flow(vm: &mut Vm, to: Obj, plan: Value) -> Res<()> {
    let p = of::<Plan>(vm, obj(plan));
    let (from, what, f, by, amount) = (p.from, p.what, p.f, p.by, p.amount);
    let steps: (Step, Step, Step) = match what {
        FINALLY => {
            add_teardown(vm, to, f, by)?;
            return pass(vm, from, to);
        }
        TAKE if amount == 0 => return complete(vm, to),
        MAP => (map_next, flow_error, flow_complete),
        FILTER => (filter_next, flow_error, flow_complete),
        TAKE => (take_next, flow_error, flow_complete),
        DROP => (drop_next, flow_error, flow_complete),
        FLAT_MAP => (flat_next, flow_error, flat_complete),
        SWITCH_MAP => (switch_next, flow_error, switch_complete),
        _ => (flow_next, catch_error, flow_complete),
    };
    let flow = Flow {
        to,
        f,
        by,
        count: amount,
        queue: VecDeque::new(),
        busy: false,
        over: false,
        nested: 0,
        put_off: false,
        inner: None,
    };
    let state = hold(vm, flow).into();
    let steps = Steps::Native {
        next: steps.0,
        error: steps.1,
        complete: steps.2,
        state,
    };
    let signal = signal_of(vm, to);
    subscribe(vm, from, steps, &[signal])
}
fn flow_of(vm: &mut Vm, state: Value) -> &mut Flow {
    of::<Flow>(vm, obj(state))
}
fn flow_next(vm: &mut Vm, state: Value, v: Value) -> Res<()> {
    let to = flow_of(vm, state).to;
    next(vm, to, v)
}
fn flow_error(vm: &mut Vm, state: Value, e: Value) -> Res<()> {
    let to = flow_of(vm, state).to;
    error(vm, to, e)
}
fn flow_complete(vm: &mut Vm, state: Value, _: Value) -> Res<()> {
    let to = flow_of(vm, state).to;
    complete(vm, to)
}
/// What the function of the script makes of a value. Nothing if it threw,
/// which ends it all.
fn made(vm: &mut Vm, state: Value, v: Value) -> Res<Option<Value>> {
    let w = flow_of(vm, state);
    let (to, f, by, count) = (w.to, w.f, w.by, w.count);
    match call(vm, f, by, &[v, Value::num(count as f64)])? {
        Ok(v) => {
            flow_of(vm, state).count = count.wrapping_add(1);
            Ok(Some(v))
        }
        Err(e) => {
            error(vm, to, e)?;
            Ok(None)
        }
    }
}
fn map_next(vm: &mut Vm, state: Value, v: Value) -> Res<()> {
    match made(vm, state, v)? {
        Some(v) => flow_next(vm, state, v),
        None => Ok(()),
    }
}
fn filter_next(vm: &mut Vm, state: Value, v: Value) -> Res<()> {
    match made(vm, state, v)? {
        Some(yes) if vm.truthy(yes) => flow_next(vm, state, v),
        _ => Ok(()),
    }
}
fn take_next(vm: &mut Vm, state: Value, v: Value) -> Res<()> {
    flow_next(vm, state, v)?;
    let w = flow_of(vm, state);
    w.count = w.count.saturating_sub(1);
    if w.count == 0 {
        return flow_complete(vm, state, v);
    }
    Ok(())
}
fn drop_next(vm: &mut Vm, state: Value, v: Value) -> Res<()> {
    let w = flow_of(vm, state);
    if w.count > 0 {
        w.count -= 1;
        return Ok(());
    }
    flow_next(vm, state, v)
}

/// Follows what the function has made of a value, until that ends.
fn follow(vm: &mut Vm, state: Value, made: Value, done: Step, until: Option<Obj>) -> Res<()> {
    let to = flow_of(vm, state).to;
    let inner = from(vm, made);
    let inner = match caught(inner)? {
        Ok(o) => o,
        Err(e) => return error(vm, to, e),
    };
    let steps = Steps::Native {
        next: flow_next,
        error: flow_error,
        complete: done,
        state,
    };
    let mut signals = vec![signal_of(vm, to)];
    signals.extend(until.map(Value::from));
    subscribe(vm, inner, steps, &signals)
}
fn catch_error(vm: &mut Vm, state: Value, e: Value) -> Res<()> {
    let w = flow_of(vm, state);
    let (to, f, by) = (w.to, w.f, w.by);
    match call(vm, f, by, &[e])? {
        Ok(v) => follow(vm, state, v, flow_complete, None),
        Err(e) => error(vm, to, e),
    }
}

fn flat_next(vm: &mut Vm, state: Value, v: Value) -> Res<()> {
    let w = flow_of(vm, state);
    if w.busy {
        w.queue.push_back(v);
        vm.heap.note(16);
        return Ok(());
    }
    w.busy = true;
    flat_one(vm, state, v)
}
fn flat_one(vm: &mut Vm, state: Value, v: Value) -> Res<()> {
    let mut v = v;
    loop {
        flow_of(vm, state).nested += 1;
        let done = match made(vm, state, v) {
            Ok(Some(v)) => follow(vm, state, v, flat_ended, None),
            Ok(None) => Ok(()),
            Err(t) => Err(t),
        };
        let w = flow_of(vm, state);
        w.nested = w.nested.saturating_sub(1);
        done?;
        if !std::mem::replace(&mut w.put_off, false) {
            return Ok(());
        }
        match w.queue.pop_front() {
            Some(next) => v = vm.root(next),
            None => return Ok(()),
        }
    }
}
fn flat_ended(vm: &mut Vm, state: Value, _: Value) -> Res<()> {
    let w = flow_of(vm, state);
    if w.queue.is_empty() {
        w.busy = false;
        if w.over {
            return flow_complete(vm, state, Value::UNDEFINED);
        }
        return Ok(());
    }
    if w.nested >= NESTED {
        w.put_off = true;
        return Ok(());
    }
    match w.queue.pop_front() {
        Some(v) => {
            vm.root(v);
            flat_one(vm, state, v)
        }
        None => Ok(()),
    }
}
fn flat_complete(vm: &mut Vm, state: Value, v: Value) -> Res<()> {
    let w = flow_of(vm, state);
    w.over = true;
    if w.busy {
        return Ok(());
    }
    flow_complete(vm, state, v)
}

fn switch_next(vm: &mut Vm, state: Value, v: Value) -> Res<()> {
    if let Some(last) = flow_of(vm, state).inner.take() {
        abort::signal_abort(vm, last, Value::UNDEFINED)?;
    }
    let until = abort::new_signal(vm);
    flow_of(vm, state).inner = Some(until);
    match made(vm, state, v)? {
        Some(v) => follow(vm, state, v, switch_ended, Some(until)),
        None => Ok(()),
    }
}
fn switch_ended(vm: &mut Vm, state: Value, v: Value) -> Res<()> {
    let w = flow_of(vm, state);
    w.inner = None;
    if w.over {
        return flow_complete(vm, state, v);
    }
    Ok(())
}
fn switch_complete(vm: &mut Vm, state: Value, v: Value) -> Res<()> {
    let w = flow_of(vm, state);
    w.over = true;
    if w.inner.is_some() {
        return Ok(());
    }
    flow_complete(vm, state, v)
}

/// The observable that `takeUntil` makes: its source, and what ends it.
struct Until(Obj, Obj);
host_data!(Until, |s, m| {
    m.object(s.0);
    m.object(s.1);
});
fn take_until(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = this_observable(vm, c)?;
    need(vm, c, 1)?;
    let v = c.arg(vm, 0);
    let r = vm.realm_of(o);
    vm.in_realm(r, |vm| {
        let end = from(vm, v)?;
        let until = hold(vm, Until(o, end)).into();
        Ok(new_native(vm, until_start, until).into())
    })
}
fn until_start(vm: &mut Vm, to: Obj, until: Value) -> Res<()> {
    let u = of::<Until>(vm, obj(until));
    let (source, end) = (u.0, u.1);
    let steps = Steps::Native {
        next: |vm, to, _| complete(vm, obj(to)),
        error: |vm, to, _| complete(vm, obj(to)),
        // That nothing will end it early is no reason to end it.
        complete: |_, _, _| Ok(()),
        state: to.into(),
    };
    let signal = signal_of(vm, to);
    subscribe(vm, end, steps, &[signal])?;
    if !is_active(vm, to) {
        return Ok(());
    }
    pass(vm, source, to)
}

// ---- inspect ----

/// The functions that `inspect` was given, for all who subscribe.
#[derive(Clone, Copy)]
struct Tap {
    from: Obj,
    by: RealmId,
    abort: Value,
    complete: Value,
    error: Value,
    next: Value,
    subscribe: Value,
}
host_data!(Tap, |s, m| {
    m.object(s.from);
    m.values(&[s.abort, s.complete, s.error, s.next, s.subscribe]);
});
/// The same for one of them.
struct Tapped {
    tap: Tap,
    to: Obj,
}
host_data!(Tapped, |s, m| {
    m.object(s.to);
    m.object(s.tap.from);
    m.values(&[s.tap.abort, s.tap.complete, s.tap.error, s.tap.next]);
});
fn inspect(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = this_observable(vm, c)?;
    let v = c.arg(vm, 0);
    let names = ["abort", "complete", "error", "next", "subscribe"];
    let [abort, complete, error, next, subscribe] = functions(vm, v, names)?;
    let by = caller(vm);
    let tap = Tap {
        from: o,
        by,
        abort,
        complete,
        error,
        next,
        subscribe,
    };
    let r = vm.realm_of(o);
    vm.in_realm(r, |vm| {
        let tap = hold(vm, tap).into();
        Ok(new_native(vm, tap_start, tap).into())
    })
}
fn tap_start(vm: &mut Vm, to: Obj, tap: Value) -> Res<()> {
    let tap = *of::<Tap>(vm, obj(tap));
    if !tap.subscribe.is_undefined() {
        if let Err(e) = call(vm, tap.subscribe, tap.by, &[])? {
            return error(vm, to, e);
        }
    }
    let state: Value = hold(vm, Tapped { tap, to }).into();
    let signal = signal_of(vm, to);
    if !tap.abort.is_undefined() {
        abort::on_abort(vm, signal, Then::Run(tap_abort, state));
    }
    let steps = Steps::Native {
        next: tap_next,
        error: tap_error,
        complete: tap_complete,
        state,
    };
    subscribe(vm, tap.from, steps, &[signal])
}
fn tap_next(vm: &mut Vm, state: Value, v: Value) -> Res<()> {
    let (tap, to) = tap_of(vm, state);
    if tapped(vm, state, tap.next, &[v])? {
        next(vm, to, v)?;
    }
    Ok(())
}
fn tap_error(vm: &mut Vm, state: Value, e: Value) -> Res<()> {
    let (tap, to) = tap_of(vm, state);
    not_aborted(vm, state);
    if tapped(vm, state, tap.error, &[e])? {
        error(vm, to, e)?;
    }
    Ok(())
}
fn tap_complete(vm: &mut Vm, state: Value, _: Value) -> Res<()> {
    let (tap, to) = tap_of(vm, state);
    not_aborted(vm, state);
    if tapped(vm, state, tap.complete, &[])? {
        complete(vm, to)?;
    }
    Ok(())
}
fn tap_of(vm: &mut Vm, state: Value) -> (Tap, Obj) {
    let t = of::<Tapped>(vm, obj(state));
    (t.tap, t.to)
}
/// Lets a function see what comes by. False when it threw, which is then the
/// error of what it looks at.
fn tapped(vm: &mut Vm, state: Value, f: Value, args: &[Value]) -> Res<bool> {
    if f.is_undefined() {
        return Ok(true);
    }
    let (tap, to) = tap_of(vm, state);
    match call(vm, f, tap.by, args)? {
        Ok(_) => Ok(true),
        Err(e) => {
            not_aborted(vm, state);
            error(vm, to, e)?;
            Ok(false)
        }
    }
}
/// It ends of itself, so nobody has aborted it.
fn not_aborted(vm: &mut Vm, state: Value) {
    let to = tap_of(vm, state).1;
    let signal = signal_of(vm, to);
    abort::off_abort(vm, signal, state);
}
fn tap_abort(vm: &mut Vm, state: Value, reason: Value) -> Res<()> {
    let (tap, to) = tap_of(vm, state);
    match call(vm, tap.abort, tap.by, &[reason])? {
        Ok(_) => Ok(()),
        Err(e) => tell(vm, to, e),
    }
}

// ---- What gives a promise ----

const TO_ARRAY: u32 = 0;
const FOR_EACH: u32 = 1;
const EVERY: u32 = 2;
const FIRST: u32 = 3;
const LAST: u32 = 4;
const FIND: u32 = 5;
const SOME: u32 = 6;
const REDUCE: u32 = 7;

/// What a promise for something about all of the values waits for.
struct Wait {
    what: u32,
    promise: Obj,
    f: Value,
    by: RealmId,
    count: u64,
    /// The list, the last value, or what the function has made so far.
    so_far: Option<Value>,
    /// Ends the subscription as soon as the answer is known.
    enough: Option<Obj>,
}
host_data!(Wait, |s, m| {
    m.object(s.promise);
    m.value(s.f);
    s.so_far.iter().for_each(|&v| m.value(v));
    s.enough.iter().for_each(|&o| m.object(o));
});
fn wait(vm: &mut Vm, c: &Call) -> Res<Value> {
    crate::idl::promised(vm, |vm| wait_now(vm, c))
}
fn wait_now(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = this_observable(vm, c)?;
    let what = c.data;
    let (mut f, mut so_far, mut at) = (Value::UNDEFINED, None, 0);
    if !matches!(what, TO_ARRAY | FIRST | LAST) {
        need(vm, c, 1)?;
        let v = c.arg(vm, 0);
        f = conv::callback(vm, v)?;
        at = 1;
    }
    if what == REDUCE {
        so_far = Some(c.arg(vm, 1)).filter(|v| !v.is_undefined());
        at = 2;
    }
    let options = c.arg(vm, at);
    let mut signal = signal_in(vm, options)?;
    if what == TO_ARRAY {
        let list = vm.new_array(Vec::new()).into();
        so_far = Some(vm.root(list));
    }
    let mut enough = None;
    if !matches!(what, TO_ARRAY | LAST) {
        let own = abort::new_signal(vm);
        enough = Some(own);
        let mut all: Vec<Value> = vec![own.into()];
        all.extend(signal);
        signal = Some(abort::dependent(vm, all)?.into());
    }
    if let Some(s) = signal {
        if let Some(reason) = abort::reason_of(vm, s)? {
            return Ok(crate::streams::rejected(vm, reason).into());
        }
    }
    let promise = vm.new_promise();
    vm.root(promise.into());
    if let Some(s) = signal {
        abort::on_abort(vm, s, Then::Run(refuse, promise.into()));
    }
    let by = caller(vm);
    let state = Wait {
        what,
        promise,
        f,
        by,
        count: 0,
        so_far,
        enough,
    };
    let steps = Steps::Native {
        next: wait_next,
        error: wait_error,
        complete: wait_complete,
        state: hold(vm, state).into(),
    };
    subscribe(vm, o, steps, signal.as_slice())?;
    Ok(promise.into())
}
fn refuse(vm: &mut Vm, promise: Value, reason: Value) -> Res<()> {
    vm.reject_promise(obj(promise), reason);
    Ok(())
}
fn wait_next(vm: &mut Vm, state: Value, v: Value) -> Res<()> {
    let w = of::<Wait>(vm, obj(state));
    let (what, f, by, so_far) = (w.what, w.f, w.by, w.so_far);
    let number = Value::num(w.count as f64);
    w.count += 1;
    let answer = match (what, so_far) {
        (TO_ARRAY, list) => {
            if let Some(list) = list {
                vm.heap.push_elem(obj(list), v);
            }
            return Ok(());
        }
        (LAST, _) | (REDUCE, None) => {
            w.so_far = Some(v);
            return Ok(());
        }
        (FIRST, _) => return enough(vm, state, Ok(v)),
        (REDUCE, Some(so_far)) => call(vm, f, by, &[so_far, v, number])?,
        _ => call(vm, f, by, &[v, number])?,
    };
    let answer = match answer {
        Ok(answer) => answer,
        Err(e) => return enough(vm, state, Err(e)),
    };
    if what == REDUCE {
        of::<Wait>(vm, obj(state)).so_far = Some(answer);
        return Ok(());
    }
    match (what, vm.truthy(answer)) {
        (EVERY, false) => enough(vm, state, Ok(Value::FALSE)),
        (SOME, true) => enough(vm, state, Ok(Value::TRUE)),
        (FIND, true) => enough(vm, state, Ok(v)),
        _ => Ok(()),
    }
}
/// The answer is known, and no more values are wanted.
fn enough(vm: &mut Vm, state: Value, answer: Result<Value, Value>) -> Res<()> {
    let w = of::<Wait>(vm, obj(state));
    let (p, signal) = (w.promise, w.enough);
    let reason = match answer {
        Ok(v) => {
            vm.resolve_promise(p, v);
            Value::UNDEFINED
        }
        Err(e) => {
            vm.reject_promise(p, e);
            e
        }
    };
    match signal {
        Some(s) => abort::signal_abort(vm, s, reason),
        None => Ok(()),
    }
}
fn wait_error(vm: &mut Vm, state: Value, e: Value) -> Res<()> {
    let p = of::<Wait>(vm, obj(state)).promise;
    vm.reject_promise(p, e);
    Ok(())
}
fn wait_complete(vm: &mut Vm, state: Value, _: Value) -> Res<()> {
    let w = of::<Wait>(vm, obj(state));
    let p = w.promise;
    let answer = match (w.what, w.so_far) {
        (EVERY, _) => Value::TRUE,
        (SOME, _) => Value::FALSE,
        (FOR_EACH | FIND, _) => Value::UNDEFINED,
        // Only now is it an array that scripts can have, of its full length.
        (TO_ARRAY, Some(list)) => {
            let by = w.by;
            let all = vm.heap.take_elems(obj(list));
            vm.in_realm(by, |vm| vm.new_array(all)).into()
        }
        (_, Some(v)) => v,
        (what, None) => {
            let e = if what == REDUCE {
                vm.type_error("There is no value to begin with.")
            } else {
                vm.range_error("There was no value.")
            };
            vm.reject_promise(p, e.value());
            return Ok(());
        }
    };
    vm.resolve_promise(p, answer);
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::{LivePage, Options};

    fn told(script: &str) -> String {
        let net = Box::new(crate::net::Offline::new());
        let mut p = LivePage::new("https://a.test/", Options::default(), net);
        p.read("<body>");
        p.end();
        p.eval(&format!("var out = []; {script}")).expect("it runs");
        p.eval("out.join()").expect("it is there")
    }

    #[test]
    fn what_changes_values_sits_between_the_source_and_whoever_follows() {
        let out = told(
            "const source = new Observable(s => {
                s.addTeardown(() => out.push('torn'));
                for (let i = 1; s.active; i++) s.next(i);
            });
            source.filter(x => x % 2).map(x => x * 10).drop(1).take(2).subscribe({
                next: x => out.push(x), complete: () => out.push('done') });",
        );
        assert_eq!(out, "30,50,torn,done");
    }

    #[test]
    fn many_observables_that_end_at_once_follow_one_another_without_filling_the_stack() {
        let out = told(
            "let hold, seen = 0;
            const first = new Observable(s => hold = s);
            const source = new Observable(s => {
                for (let i = 0; i < 3000; i++) s.next(i);
                s.complete();
            });
            source.flatMap(i => i ? [i] : first).subscribe({
                next: () => seen++, complete: () => out.push(seen) });
            hold.complete();",
        );
        assert_eq!(out, "2999");
    }

    #[test]
    fn the_events_of_a_target_come_until_nobody_follows_them() {
        let out = told(
            "const t = new EventTarget, c = new AbortController;
            const events = t.when('a');
            events.subscribe(e => out.push(e.type), { signal: c.signal });
            events.first().then(e => out.push('first ' + e.type));
            t.dispatchEvent(new Event('a'));
            c.abort();
            t.dispatchEvent(new Event('a'));",
        );
        assert_eq!(out, "a,first a");
    }

    #[test]
    fn promises_tell_of_all_values_or_of_why_there_is_none() {
        let out = told(
            "const list = Observable.from([1, 2, 3]);
            list.toArray().then(x => out.push('all ' + x.length));
            list.reduce((a, b) => a + b).then(x => out.push('sum ' + x));
            list.every(x => x < 3).then(x => out.push(x));
            Observable.from([]).last().then(0, e => out.push(e.name));
            list.forEach(x => { if (x == 2) throw 'no'; }).then(0, e => out.push(e));",
        );
        assert_eq!(out, "all 3,sum 6,false,RangeError,no");
    }

    #[test]
    fn an_iterator_that_is_left_early_is_closed() {
        let out = told(
            "function* all() { try { yield 1; yield 2; yield 3 } finally { out.push('closed') } }
            Observable.from(all()).take(2).subscribe({
                next: x => out.push(x), complete: () => out.push('done') });",
        );
        assert_eq!(out, "1,2,closed,done");
    }
}
