//! `$262.agent`: engines beside the one that runs the test, which share memory
//! with it.
//!
//! Each has a thread of its own and they run in turn, as
//! [`kobo_js::agents`] wants it. The turn goes round in a queue. One that
//! sleeps is not in the queue.

use kobo_js::agents::{Line, Others, SharedMemory};
use kobo_js::{Call, Limits, Res, Value, Vm};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// How long one that waits sleeps before it looks again.
const NAP: Duration = Duration::from_millis(1);

#[derive(Default)]
struct Turns {
    running: Option<u32>,
    next: VecDeque<u32>,
}
/// What all the engines of a test have in common.
#[derive(Default)]
struct World {
    turns: Mutex<Turns>,
    moved: Condvar,
    line: Arc<Mutex<Line>>,
    talk: Mutex<Talk>,
}
#[derive(Default)]
struct Talk {
    /// Everybody is to stop: the test is over.
    over: bool,
    started: u32,
    /// How many are still there, and how many of them have the last memory.
    alive: u32,
    heard: u32,
    /// The memory that was sent last, a second value, and their number.
    sent: Option<(SharedMemory, Option<i32>)>,
    number: u32,
    reports: VecDeque<String>,
}
impl World {
    fn turns(&self) -> MutexGuard<'_, Turns> {
        self.turns.lock().unwrap_or_else(PoisonError::into_inner)
    }
    fn talk(&self) -> MutexGuard<'_, Talk> {
        self.talk.lock().unwrap_or_else(PoisonError::into_inner)
    }
    /// Waits until it is this one's turn.
    fn enter(&self, me: u32) {
        let mut t = self.turns();
        if t.running.is_none() {
            t.running = Some(me);
            return;
        }
        t.next.push_back(me);
        while t.running != Some(me) {
            t = self.moved.wait(t).unwrap_or_else(PoisonError::into_inner);
        }
    }
    fn leave(&self) {
        let mut t = self.turns();
        t.running = t.next.pop_front();
        self.moved.notify_all();
    }
}

struct Place {
    world: Arc<World>,
    me: u32,
}
impl Others for Place {
    fn take_turns(&mut self, until: Option<Instant>) -> bool {
        let w = &self.world;
        match until {
            None if w.turns().next.is_empty() => {}
            None => {
                let mut t = w.turns();
                t.next.push_back(self.me);
                t.running = t.next.pop_front();
                w.moved.notify_all();
                while t.running != Some(self.me) {
                    t = w.moved.wait(t).unwrap_or_else(PoisonError::into_inner);
                }
            }
            Some(until) => {
                w.leave();
                let left = until.saturating_duration_since(Instant::now());
                std::thread::sleep(left.min(NAP));
                w.enter(self.me);
            }
        }
        self.me == 0 || !w.talk().over
    }
}

/// What an engine's own functions find.
struct Seat {
    world: Arc<World>,
    limits: (usize, Instant),
    /// The number of the last memory it was given.
    heard: u32,
    threads: Vec<JoinHandle<()>>,
}
thread_local! {
    static SEAT: RefCell<Option<Seat>> = const { RefCell::new(None) };
}
fn seat<T>(vm: &mut Vm, what: impl FnOnce(&mut Seat) -> T) -> Res<T> {
    match SEAT.with(|s| s.borrow_mut().as_mut().map(what)) {
        Some(t) => Ok(t),
        None => Err(vm.type_error("There are no agents here")),
    }
}
fn world(vm: &mut Vm) -> Res<Arc<World>> {
    seat(vm, |s| s.world.clone())
}

/// Makes `vm` the engine that can start others. [`finish`] has to follow.
pub fn install(vm: &mut Vm, heap: usize, deadline: Instant) {
    let world = Arc::<World>::default();
    world.enter(0);
    sit(vm, world, 0, (heap, deadline));
    let agent = agent(vm);
    vm.def_fn(agent, "start", 1, start);
    vm.def_fn(agent, "broadcast", 2, broadcast);
    vm.def_fn(agent, "getReport", 0, get_report);
}
fn sit(vm: &mut Vm, world: Arc<World>, me: u32, limits: (usize, Instant)) {
    let place = Place {
        world: world.clone(),
        me,
    };
    vm.join_agents(world.line.clone(), Box::new(place));
    let seat = Seat {
        world,
        limits,
        heard: 0,
        threads: Vec::new(),
    };
    SEAT.with(|s| *s.borrow_mut() = Some(seat));
}
/// The object `$262.agent`, which the engine's own test host has made.
fn agent(vm: &mut Vm) -> kobo_js::Obj {
    let found = vm.eval_script("$262.agent", "agents");
    let found = found.ok().and_then(|v| v.as_object());
    found.expect("the test host is there")
}
/// Ends the other engines and waits for them.
pub fn finish() {
    let Some(seat) = SEAT.with(|s| s.borrow_mut().take()) else {
        return;
    };
    seat.world.talk().over = true;
    seat.world.leave();
    for t in seat.threads {
        // One that failed has said so.
        let _ = t.join();
    }
}
/// Whether another engine may still do something this one waits for.
pub fn others_live() -> bool {
    SEAT.with(|s| {
        s.borrow()
            .as_ref()
            .is_some_and(|s| s.world.talk().alive > 0)
    })
}

fn start(vm: &mut Vm, c: &Call) -> Res<Value> {
    let v = c.arg(vm, 0);
    let text = vm.to_text(v)?;
    let (world, limits) = seat(vm, |s| (s.world.clone(), s.limits))?;
    let me = {
        let mut t = world.talk();
        t.started += 1;
        t.alive += 1;
        t.started
    };
    let run = move || {
        world.enter(me);
        run_agent(&world, me, limits, &text);
        SEAT.with(|s| *s.borrow_mut() = None);
        world.talk().alive -= 1;
        world.leave();
    };
    // As much as the main thread of a program usually has.
    let thread = std::thread::Builder::new().stack_size(8 << 20).spawn(run);
    match thread {
        Ok(t) => seat(vm, |s| s.threads.push(t))?,
        Err(e) => return Err(vm.type_error(&format!("no thread: {e}"))),
    }
    Ok(Value::UNDEFINED)
}
fn run_agent(world: &Arc<World>, me: u32, limits: (usize, Instant), text: &str) {
    if world.talk().over {
        return;
    }
    let mut vm = Vm::new(Limits {
        heap: limits.0,
        deadline: Some(limits.1),
    });
    let vm = &mut vm;
    vm.install_test_host();
    sit(vm, world.clone(), me, limits);
    let agent = agent(vm);
    vm.def_fn(agent, "receiveBroadcast", 1, receive);
    vm.def_fn(agent, "report", 1, report);
    vm.def_fn(agent, "leaving", 0, |_, _| Ok(Value::UNDEFINED));
    let done = vm
        .eval_script(text, "agent")
        .and_then(|_| crate::run::drain(vm));
    if let Err(t) = done {
        if t.is_stopped() {
            // The test is over, or its time is.
            if !world.talk().over {
                eprintln!("agent {me} was stopped by a limit");
            }
        } else {
            eprintln!("agent {me}: {}", vm.describe(t.value()));
        }
    }
    vm.leave_agents();
}

fn broadcast(vm: &mut Vm, c: &Call) -> Res<Value> {
    let v = c.arg(vm, 0);
    let Some(memory) = vm.share_memory(v) else {
        return Err(vm.type_error("broadcast needs a SharedArrayBuffer"));
    };
    let more = c.arg(vm, 1);
    let more = match more.is_undefined() {
        true => None,
        false => Some(vm.to_int32(more)?),
    };
    let world = world(vm)?;
    {
        let mut t = world.talk();
        t.sent = Some((memory, more));
        t.number += 1;
        t.heard = 0;
    }
    // All that were started get it before this goes on.
    loop {
        {
            let t = world.talk();
            if t.heard >= t.alive {
                return Ok(Value::UNDEFINED);
            }
        }
        rest(vm)?;
    }
}
fn receive(vm: &mut Vm, c: &Call) -> Res<Value> {
    let f = c.arg(vm, 0);
    let world = world(vm)?;
    let heard = seat(vm, |s| s.heard)?;
    let (memory, more) = loop {
        {
            let mut t = world.talk();
            if t.number > heard {
                t.heard += 1;
                let number = t.number;
                let sent = t.sent.clone().expect("it has a number");
                drop(t);
                seat(vm, |s| s.heard = number)?;
                break sent;
            }
        }
        rest(vm)?;
    };
    let buffer = vm.adopt_memory(&memory).into();
    let more = more.map_or(Value::UNDEFINED, Value::int);
    vm.call(f, Value::UNDEFINED, &[buffer, more])?;
    Ok(Value::UNDEFINED)
}
/// Sleeps for a moment, unless the time of the test is over.
fn rest(vm: &mut Vm) -> Res<()> {
    let (_, deadline) = seat(vm, |s| s.limits)?;
    if Instant::now() >= deadline {
        return Err(kobo_js::Throw(Value::STOP));
    }
    vm.take_turns(Some(Instant::now() + NAP))
}
fn report(vm: &mut Vm, c: &Call) -> Res<Value> {
    let v = c.arg(vm, 0);
    let text = vm.to_text(v)?;
    let world = world(vm)?;
    world.talk().reports.push_back(text);
    Ok(Value::UNDEFINED)
}
fn get_report(vm: &mut Vm, _: &Call) -> Res<Value> {
    vm.take_turns(None)?;
    let first = world(vm)?.talk().reports.pop_front();
    Ok(first.map_or(Value::NULL, |t| vm.new_str(&t)))
}
