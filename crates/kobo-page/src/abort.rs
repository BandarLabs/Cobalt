//! `AbortController` and `AbortSignal`.

use crate::conv;
use crate::error::exception;
use crate::event::{fire, Target, EVENT_TARGET, QUIET};
use crate::idl::{need, op, ro, Interface, INTERFACE};
use crate::page::page;
use crate::scheduler::Priority;
use kobo_js::data::{HostData, Kind};
use kobo_js::{Call, Marker, Obj, Res, Throw, Value, Vm};
use std::any::Any;
use std::cell::Cell;
use std::rc::Rc;

/// What happens when a signal aborts, before its listeners hear of it.
pub enum Then {
    /// Takes away the listener of this object whose mark is this one.
    Unlisten(Obj, Rc<Cell<bool>>),
    /// Calls native code with a value and the reason.
    Run(fn(&mut Vm, Value, Value) -> Res<()>, Value),
}

struct Signal {
    /// Set once it has aborted.
    reason: Option<Value>,
    then: Vec<Then>,
    /// Signals made from this one by `AbortSignal.any`.
    dependents: Vec<Obj>,
    /// What a dependent signal was made from.
    sources: Vec<Obj>,
    dependent: bool,
    /// How much the tasks that go by this signal matter, for those that say.
    priority: Option<Priority>,
    /// Signals that have their priority from this one.
    followers: Vec<Obj>,
    /// The page is being told that the priority is another one.
    is_changing: bool,
}
impl HostData for Signal {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        if let Some(v) = self.reason {
            m.value(v);
        }
        for t in &self.then {
            match t {
                Then::Unlisten(o, _) => m.object(*o),
                Then::Run(_, v) => m.value(*v),
            }
        }
        let near = self.dependents.iter().chain(&self.sources);
        for &o in near.chain(&self.followers) {
            m.object(o);
        }
    }
}
struct Controller(Obj);
impl HostData for Controller {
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

pub static ABORT_SIGNAL: Interface = Interface {
    name: "AbortSignal",
    parent: Some(&EVENT_TARGET),
    attrs: &[
        ro("aborted", aborted),
        ro("reason", reason),
        crate::handler::on("onabort"),
    ],
    methods: &[op("throwIfAborted", 0, throw_if_aborted)],
    statics: &[
        op("abort", 0, make_aborted),
        op("timeout", 1, timeout),
        op("any", 1, any),
    ],
    ..INTERFACE
};
pub static ABORT_CONTROLLER: Interface = Interface {
    name: "AbortController",
    make: Some((0, make_controller)),
    attrs: &[ro("signal", signal_of)],
    methods: &[op("abort", 0, abort)],
    ..INTERFACE
};

pub fn install(vm: &mut Vm) {
    crate::idl::install(vm, &ABORT_SIGNAL);
    crate::idl::install(vm, &ABORT_CONTROLLER);
}

pub fn new_signal(vm: &mut Vm) -> Obj {
    let proto = crate::idl::install(vm, &ABORT_SIGNAL);
    new_signal_with(vm, proto, None)
}
pub fn new_signal_with(vm: &mut Vm, proto: Obj, priority: Option<Priority>) -> Obj {
    let data = Signal {
        reason: None,
        then: Vec::new(),
        dependents: Vec::new(),
        sources: Vec::new(),
        dependent: false,
        priority,
        followers: Vec::new(),
        is_changing: false,
    };
    let o = vm.new_with(proto, Kind::host(data));
    vm.root(o.into());
    o
}
fn signal(vm: &mut Vm, v: Value) -> Res<&mut Signal> {
    if vm.host_data::<Signal>(v).is_none() {
        return Err(vm.type_error("The value is not of type 'AbortSignal'."));
    }
    Ok(vm.host_data_mut::<Signal>(v).expect("just looked"))
}
pub fn is_aborted(vm: &mut Vm, v: Value) -> Res<bool> {
    Ok(signal(vm, v)?.reason.is_some())
}
/// Why it aborted, if it has.
pub fn reason_of(vm: &mut Vm, v: Value) -> Res<Option<Value>> {
    Ok(signal(vm, v)?.reason)
}
pub fn on_abort(vm: &mut Vm, v: Value, then: Then) {
    if let Ok(s) = signal(vm, v) {
        s.then.push(then);
    }
}

/// Aborts a signal and all that were made from it.
pub fn signal_abort(vm: &mut Vm, o: Obj, reason: Value) -> Res<()> {
    let reason = if reason.is_undefined() {
        exception(vm, "AbortError", "The operation was aborted.")
    } else {
        reason
    };
    vm.root(reason);
    let s = signal(vm, o.into())?;
    if s.reason.is_some() {
        return Ok(());
    }
    s.reason = Some(reason);
    let mut all = vec![o];
    for d in s.dependents.clone() {
        let s = signal(vm, d.into())?;
        if s.reason.is_none() {
            s.reason = Some(reason);
            all.push(d);
        }
    }
    for o in all {
        vm.root(o.into());
        let then = std::mem::take(&mut signal(vm, o.into())?.then);
        for t in then {
            match t {
                Then::Unlisten(target, mark) => {
                    crate::event::forget(vm, target, |l| Rc::ptr_eq(&l.removed, &mark));
                }
                Then::Run(f, v) => {
                    vm.root(v);
                    f(vm, v, reason)?;
                }
            }
        }
        fire(vm, Target::Obj(o), "abort", QUIET)?;
    }
    Ok(())
}

fn aborted(vm: &mut Vm, c: &Call) -> Res<Value> {
    is_aborted(vm, c.this).map(Value::bool)
}
fn reason(vm: &mut Vm, c: &Call) -> Res<Value> {
    Ok(signal(vm, c.this)?.reason.unwrap_or(Value::UNDEFINED))
}
fn throw_if_aborted(vm: &mut Vm, c: &Call) -> Res<Value> {
    match signal(vm, c.this)?.reason {
        Some(r) => Err(Throw(r)),
        None => Ok(Value::UNDEFINED),
    }
}
fn make_aborted(vm: &mut Vm, c: &Call) -> Res<Value> {
    let reason = c.arg(vm, 0);
    let o = new_signal(vm);
    signal_abort(vm, o, reason)?;
    Ok(o.into())
}
fn timeout(vm: &mut Vm, c: &Call) -> Res<Value> {
    need(vm, c, 1)?;
    let v = c.arg(vm, 0);
    let ms = conv::enforce(vm, v, 0.0, 9_007_199_254_740_991.0)?;
    let o = new_signal(vm);
    crate::task::after(
        vm,
        ms,
        |vm, v| {
            let reason = exception(vm, "TimeoutError", "The operation timed out.");
            match v.as_object() {
                Some(o) => signal_abort(vm, o, reason),
                None => Ok(()),
            }
        },
        o.into(),
    );
    Ok(o.into())
}
fn any(vm: &mut Vm, c: &Call) -> Res<Value> {
    need(vm, c, 1)?;
    let list = c.arg(vm, 0);
    let list = conv::sequence(vm, list)?;
    for &v in &list {
        signal(vm, v)?;
    }
    dependent(vm, list).map(Into::into)
}
/// A new signal that aborts as soon as one of these does.
pub fn dependent(vm: &mut Vm, list: Vec<Value>) -> Res<Obj> {
    let o = new_signal(vm);
    depend(vm, o, list)?;
    Ok(o)
}
pub fn depend(vm: &mut Vm, o: Obj, list: Vec<Value>) -> Res<()> {
    signal(vm, o.into())?.dependent = true;
    for &v in &list {
        if let Some(r) = signal(vm, v)?.reason {
            signal(vm, o.into())?.reason = Some(r);
            return Ok(());
        }
    }
    for v in list {
        let s = signal(vm, v)?;
        let from = match (s.dependent, v.as_object()) {
            (true, _) => s.sources.clone(),
            (false, Some(v)) => vec![v],
            _ => Vec::new(),
        };
        for source in from {
            let mine = &mut signal(vm, o.into())?.sources;
            if !mine.contains(&source) {
                mine.push(source);
                signal(vm, source.into())?.dependents.push(o);
            }
        }
    }
    Ok(())
}

fn make_controller(vm: &mut Vm, c: &Call) -> Res<Value> {
    if !c.is_construct() {
        return Err(vm.type_error("Constructor AbortController requires 'new'"));
    }
    let signal = new_signal(vm);
    let proto = page(vm).proto_for(c, &ABORT_CONTROLLER).resolve(vm)?;
    Ok(new_controller(vm, proto, signal).into())
}
pub fn new_controller(vm: &mut Vm, proto: Obj, signal: Obj) -> Obj {
    vm.new_with(proto, Kind::host(Controller(signal)))
}
/// The signal of a controller.
pub fn controlled(vm: &mut Vm, v: Value) -> Option<Obj> {
    vm.host_data::<Controller>(v).map(|c| c.0)
}
/// `None` for what has none, and for what is no signal.
pub fn priority(vm: &mut Vm, v: Value) -> Option<Priority> {
    vm.host_data::<Signal>(v)?.priority
}
/// Gives a signal and all that follow it another priority. Returns those for
/// which it is another one, with the one they had.
pub fn set_priority(vm: &mut Vm, o: Obj, p: Priority) -> Vec<(Obj, Priority)> {
    let mut out = Vec::new();
    let mut all = vec![o];
    while let Some(o) = all.pop() {
        let Some(s) = vm.host_data_mut::<Signal>(o.into()) else {
            continue;
        };
        if let Some(old) = s.priority.replace(p).filter(|old| *old != p) {
            out.push((o, old));
            all.extend(&s.followers);
        }
    }
    out
}
/// Notes whether listeners hear of a new priority now, and gives what was noted.
pub fn is_changing(vm: &mut Vm, o: Obj, now: bool) -> bool {
    let s = vm.host_data_mut::<Signal>(o.into());
    s.is_some_and(|s| std::mem::replace(&mut s.is_changing, now))
}
pub fn follow_priority(vm: &mut Vm, o: Obj, source: Value) {
    if let Some(s) = vm.host_data_mut::<Signal>(source) {
        s.followers.push(o);
    }
}
fn signal_of(vm: &mut Vm, c: &Call) -> Res<Value> {
    match vm.host_data::<Controller>(c.this) {
        Some(x) => Ok(x.0.into()),
        None => crate::idl::illegal_this(vm),
    }
}
fn abort(vm: &mut Vm, c: &Call) -> Res<Value> {
    let Some(o) = vm.host_data::<Controller>(c.this).map(|x| x.0) else {
        return crate::idl::illegal_this(vm);
    };
    let reason = c.arg(vm, 0);
    signal_abort(vm, o, reason)?;
    Ok(Value::UNDEFINED)
}
/// Forgets what [`on_abort`] was asked to run with this value.
pub fn off_abort(vm: &mut Vm, v: Value, with: Value) {
    if let Ok(s) = signal(vm, v) {
        s.then
            .retain(|t| !matches!(t, Then::Run(_, w) if *w == with));
    }
}
