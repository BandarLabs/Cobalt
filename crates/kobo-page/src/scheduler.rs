//! `scheduler`: tasks in the order of how much they matter, and `yield`, with
//! which a long piece of work lets others have their turn and then goes on.
//!
//! Each task waits here, and for each one a turn is asked for among the other
//! tasks of the page. Whoever gets a turn runs what matters most by then, so
//! nothing has to be moved when a priority changes.

use crate::abort::{self, Then, ABORT_CONTROLLER, ABORT_SIGNAL};
use crate::conv;
use crate::event::{dispatch, trusted, Target, QUIET};
use crate::idl::{illegal_this, members, op, ro, Interface, INTERFACE};
use crate::page::{page, Part};
use crate::rest;
use kobo_js::data::{HostData, Kind};
use kobo_js::{Call, Marker, Obj, Res, Throw, Value, Vm};
use std::any::Any;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Default)]
pub enum Priority {
    Blocking,
    #[default]
    Visible,
    Background,
}
const NAMES: [&str; 3] = ["user-blocking", "user-visible", "background"];
impl Priority {
    pub fn name(self) -> &'static str {
        NAMES[self as usize]
    }
}

/// What a task goes by.
#[derive(Clone, Copy)]
enum By {
    Fixed(Priority),
    /// A signal that has a priority, which may change.
    Signal(Value),
}
struct Task {
    /// What to call, or nothing where `yield` only waits for its turn.
    run: Option<Value>,
    promise: Obj,
    by: By,
    /// What it is given up by.
    signal: Option<Value>,
}
#[derive(Default)]
struct Queue {
    /// In the order they were asked for.
    waiting: Vec<Task>,
    /// Those that a delay has not let in yet.
    delayed: Vec<Task>,
    /// What the running task goes by, which `yield` takes over.
    current: Option<(By, Option<Value>)>,
    single: Option<Obj>,
}
impl Part for Queue {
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
        let mut both = |by: &By, signal: &Option<Value>| {
            if let By::Signal(v) = by {
                m.value(*v);
            }
            if let Some(v) = signal {
                m.value(*v);
            }
        };
        for t in self.waiting.iter().chain(&self.delayed) {
            both(&t.by, &t.signal);
        }
        if let Some((by, signal)) = &self.current {
            both(by, signal);
        }
        for t in self.waiting.iter().chain(&self.delayed) {
            m.object(t.promise);
            if let Some(v) = t.run {
                m.value(v);
            }
        }
        if let Some(o) = self.single {
            m.object(o);
        }
    }
}
fn queue(vm: &mut Vm) -> &mut Queue {
    page(vm).part::<Queue>()
}

struct Scheduler;
impl HostData for Scheduler {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, _: &mut Marker) {}
}
static SCHEDULER: Interface = Interface {
    name: "Scheduler",
    methods: &[op("postTask", 1, post_task), op("yield", 0, yield_turn)],
    ..INTERFACE
};
static TASK_SIGNAL: Interface = Interface {
    name: "TaskSignal",
    parent: Some(&ABORT_SIGNAL),
    attrs: &[
        ro("priority", |vm, c| match abort::priority(vm, c.this) {
            Some(p) => Ok(conv::str(vm, p.name())),
            None => illegal_this(vm),
        }),
        crate::handler::on("onprioritychange"),
    ],
    statics: &[op("any", 1, any)],
    ..INTERFACE
};
static TASK_CONTROLLER: Interface = Interface {
    name: "TaskController",
    parent: Some(&ABORT_CONTROLLER),
    make: Some((0, make_controller)),
    methods: &[op("setPriority", 1, set_priority)],
    ..INTERFACE
};

pub fn install(vm: &mut Vm) {
    crate::idl::install(vm, &TASK_SIGNAL);
    crate::idl::install(vm, &TASK_CONTROLLER);
    let proto = crate::idl::install(vm, &SCHEDULER);
    let o = vm.new_with(proto, Kind::host(Scheduler));
    queue(vm).single = Some(o);
    let get = |vm: &mut Vm, _: &Call| Ok(queue(vm).single.map_or(Value::UNDEFINED, Into::into));
    let g = vm.global;
    members(vm, g, &[ro("scheduler", get).replaceable()], &[]);
}

fn read_priority(vm: &mut Vm, v: Value) -> Res<Priority> {
    let t = conv::text(vm, v)?;
    let t = t.to_str();
    match NAMES.iter().position(|n| *n == t) {
        Some(0) => Ok(Priority::Blocking),
        Some(1) => Ok(Priority::Visible),
        Some(_) => Ok(Priority::Background),
        None => Err(vm.type_error(&format!("'{t}' is not a valid value of TaskPriority."))),
    }
}

// ---- Asking for a turn ----

/// `postTask` and `yield` never throw: what is wrong shows in their promise.
fn promised(vm: &mut Vm, f: impl FnOnce(&mut Vm, Obj) -> Res<()>) -> Res<Value> {
    let promise = vm.new_promise();
    vm.root(promise.into());
    match f(vm, promise) {
        Err(t) if t.is_stopped() => return Err(t),
        Err(t) => vm.reject_promise(promise, t.value()),
        Ok(()) => {}
    }
    Ok(promise.into())
}
fn post_task(vm: &mut Vm, c: &Call) -> Res<Value> {
    promised(vm, |vm, promise| {
        if vm.host_data::<Scheduler>(c.this).is_none() {
            return illegal_this(vm);
        }
        crate::idl::need(vm, c, 1)?;
        let run = c.arg(vm, 0);
        let run = conv::callback(vm, run)?;
        let options = c.arg(vm, 1);
        let delay = match conv::member(vm, options, "delay")? {
            Some(v) => conv::enforce(vm, v, 0.0, 9_007_199_254_740_991.0)?,
            None => 0.0,
        };
        let given = match conv::member(vm, options, "priority")? {
            Some(v) => Some(read_priority(vm, v)?),
            None => None,
        };
        let signal = conv::member(vm, options, "signal")?;
        if let Some(s) = signal {
            if let Some(reason) = abort::reason_of(vm, s)? {
                return Err(Throw(reason));
            }
        }
        let by = match (given, signal) {
            (Some(p), _) => By::Fixed(p),
            (None, Some(s)) if abort::priority(vm, s).is_some() => By::Signal(s),
            _ => By::Fixed(Priority::default()),
        };
        let run = Some(run);
        wait(
            vm,
            Task {
                run,
                promise,
                by,
                signal,
            },
            delay,
        );
        Ok(())
    })
}
fn yield_turn(vm: &mut Vm, c: &Call) -> Res<Value> {
    promised(vm, |vm, promise| {
        if vm.host_data::<Scheduler>(c.this).is_none() {
            return illegal_this(vm);
        }
        let (by, signal) = queue(vm)
            .current
            .unwrap_or((By::Fixed(Priority::default()), None));
        if let Some(s) = signal {
            if let Some(reason) = abort::reason_of(vm, s)? {
                return Err(Throw(reason));
            }
        }
        wait(
            vm,
            Task {
                run: None,
                promise,
                by,
                signal,
            },
            0.0,
        );
        Ok(())
    })
}
fn wait(vm: &mut Vm, t: Task, delay: f64) {
    let promise = Value::from(t.promise);
    if let Some(s) = t.signal {
        abort::on_abort(vm, s, Then::Run(give_up, promise));
    }
    if delay > 0.0 {
        queue(vm).delayed.push(t);
        crate::task::after(vm, delay, let_in, promise);
    } else {
        queue(vm).waiting.push(t);
        crate::task::queue(vm, run_next, Value::UNDEFINED);
    }
}
fn let_in(vm: &mut Vm, promise: Value) -> Res<()> {
    let q = queue(vm);
    // It is not there any more when it was given up.
    if let Some(i) = position(&q.delayed, promise) {
        let t = q.delayed.remove(i);
        q.waiting.push(t);
        crate::task::queue(vm, run_next, Value::UNDEFINED);
    }
    Ok(())
}
fn position(all: &[Task], promise: Value) -> Option<usize> {
    all.iter().position(|t| Value::from(t.promise) == promise)
}
fn give_up(vm: &mut Vm, promise: Value, reason: Value) -> Res<()> {
    let q = queue(vm);
    if let Some(i) = position(&q.waiting, promise) {
        q.waiting.remove(i);
    } else if let Some(i) = position(&q.delayed, promise) {
        q.delayed.remove(i);
    }
    if let Some(p) = promise.as_object() {
        vm.reject_promise(p, reason);
    }
    Ok(())
}

// ---- Taking a turn ----

fn run_next(vm: &mut Vm, _: Value) -> Res<()> {
    let ours = rest::takes_turn(vm);
    let ranks: Vec<_> = queue(vm)
        .waiting
        .iter()
        .map(|t| (t.by, t.run.is_some()))
        .collect();
    // What goes on after a pause comes before what has not begun, if both
    // matter as much.
    let first = ranks
        .into_iter()
        .enumerate()
        .min_by_key(|&(i, (by, is_new))| (priority_of(vm, by), is_new, i));
    let Some((i, _)) = first else {
        return Ok(());
    };
    let t = queue(vm).waiting.remove(i);
    let promise = Value::from(t.promise);
    vm.root(promise);
    if let Some(s) = t.signal {
        vm.root(s);
        abort::off_abort(vm, s, promise);
    }
    queue(vm).current = Some((t.by, t.signal));
    let go = |vm: &mut Vm| rest::nothing(go(vm, &t));
    let done = rest::then(vm, ours, &[], go, |vm, done, _| {
        queue(vm).current = None;
        done
    });
    done.map(|_| ())
}
fn priority_of(vm: &mut Vm, by: By) -> Priority {
    match by {
        By::Fixed(p) => p,
        By::Signal(s) => abort::priority(vm, s).unwrap_or_default(),
    }
}
fn go(vm: &mut Vm, t: &Task) -> Res<()> {
    let ours = rest::takes(vm);
    let run = |vm: &mut Vm| match t.run {
        Some(f) => {
            vm.root(f);
            rest::script(vm, ours, |vm| vm.call(f, Value::UNDEFINED, &[]))
        }
        None => Ok(Value::UNDEFINED),
    };
    let promise = t.promise;
    let done = rest::then(vm, ours, &[promise.into()], run, move |vm, got, _| {
        let ours = rest::takes(vm);
        match got {
            Err(t) if t.is_stopped() => return Err(t),
            Err(e) => vm.reject_promise(promise, e.value()),
            Ok(v) => vm.resolve_promise(promise, v),
        }
        rest::nothing(rest::opened(vm, ours, crate::script::checkpoint))
    });
    done.map(|_| ())
}

// ---- Priorities that change ----

fn make_controller(vm: &mut Vm, c: &Call) -> Res<Value> {
    if !c.is_construct() {
        return Err(vm.type_error("Constructor TaskController requires 'new'"));
    }
    let init = c.arg(vm, 0);
    let p = match conv::member(vm, init, "priority")? {
        Some(v) => read_priority(vm, v)?,
        None => Priority::default(),
    };
    let proto = crate::idl::install(vm, &TASK_SIGNAL);
    let signal = abort::new_signal_with(vm, proto, Some(p));
    let proto = page(vm).proto_for(c, &TASK_CONTROLLER).resolve(vm)?;
    Ok(abort::new_controller(vm, proto, signal).into())
}
fn set_priority(vm: &mut Vm, c: &Call) -> Res<Value> {
    crate::idl::need(vm, c, 1)?;
    let Some(signal) = abort::controlled(vm, c.this) else {
        return illegal_this(vm);
    };
    let v = c.arg(vm, 0);
    let p = read_priority(vm, v)?;
    for (o, old) in abort::set_priority(vm, signal, p) {
        vm.root(o.into());
        let old = conv::str(vm, old.name());
        let e = trusted(
            vm,
            &crate::kinds::TASK_PRIORITY_CHANGE_EVENT,
            "prioritychange",
            QUIET,
            &[("previousPriority", old)],
        );
        dispatch(vm, Target::Obj(o), e)?;
    }
    Ok(Value::UNDEFINED)
}
fn any(vm: &mut Vm, c: &Call) -> Res<Value> {
    crate::idl::need(vm, c, 1)?;
    let list = c.arg(vm, 0);
    let list = conv::sequence(vm, list)?;
    for &v in &list {
        abort::is_aborted(vm, v)?;
    }
    let init = c.arg(vm, 1);
    let given = conv::member(vm, init, "priority")?;
    let from = given.filter(|&v| abort::priority(vm, v).is_some());
    let p = match (given, from) {
        (_, Some(s)) => abort::priority(vm, s).unwrap_or_default(),
        (Some(v), None) => read_priority(vm, v)?,
        (None, None) => Priority::default(),
    };
    let proto = crate::idl::install(vm, &TASK_SIGNAL);
    let o = abort::new_signal_with(vm, proto, Some(p));
    abort::depend(vm, o, list)?;
    if let Some(s) = from {
        abort::follow_priority(vm, o, s);
    }
    Ok(o.into())
}

#[cfg(test)]
mod tests {
    use crate::live::{LivePage, Options};
    use std::time::Duration;

    fn log_of(script: &str) -> String {
        let net = Box::new(crate::net::Offline::new());
        let mut p = LivePage::new("https://a.test/", Options::default(), net);
        p.read(&format!(
            "<!DOCTYPE html><script>const log = []; const say = x => () => {{ log.push(x); return x }};
             {script}</script>"
        ));
        p.end();
        p.run(Duration::from_millis(300));
        p.eval("log.join(' ')").expect("the page answers")
    }

    #[test]
    fn tasks_run_by_how_much_they_matter_and_then_by_when_they_were_asked_for() {
        let log = log_of(
            "scheduler.postTask(say('c'), {priority: 'background'});
             scheduler.postTask(say('b'));
             scheduler.postTask(say('b2'), {priority: 'user-visible'});
             scheduler.postTask(say('late'), {priority: 'user-blocking', delay: 20});
             scheduler.postTask(say('a'), {priority: 'user-blocking'}).then(x => log.push('got-' + x));",
        );
        assert_eq!(log, "a got-a b b2 c late");
    }
    #[test]
    fn a_pause_goes_on_before_new_tasks_that_matter_as_much() {
        let log = log_of(
            "scheduler.postTask(async () => {
               log.push('one'); await scheduler.yield(); log.push('two');
             });
             scheduler.postTask(say('other'));",
        );
        assert_eq!(log, "one two other");
    }
    #[test]
    fn a_task_whose_signal_aborts_never_runs_and_its_promise_says_why() {
        let log = log_of(
            "const c = new TaskController();
             scheduler.postTask(say('never'), {signal: c.signal}).catch(e => log.push(e));
             scheduler.postTask(say('late'), {signal: c.signal, delay: 5}).catch(e => log.push(e));
             c.abort('no');
             scheduler.postTask(say('x'), {signal: c.signal}).catch(e => log.push('at-once-' + e));
             scheduler.postTask(1).catch(e => log.push(e.name));",
        );
        assert_eq!(log, "no no at-once-no TypeError");
    }
    #[test]
    fn a_priority_can_change_while_the_task_waits_and_the_signal_tells_of_it() {
        let log = log_of(
            "const c = new TaskController({priority: 'background'});
             const both = TaskSignal.any([], {priority: c.signal});
             c.signal.onprioritychange = e => log.push(e.previousPriority + '>' + c.signal.priority);
             scheduler.postTask(say('moved'), {signal: c.signal});
             scheduler.postTask(say('usual'));
             c.setPriority('user-blocking');
             log.push(both.priority, c.signal instanceof AbortSignal, c instanceof AbortController);",
        );
        assert_eq!(
            log,
            "background>user-blocking user-blocking true true moved usual"
        );
    }
}
