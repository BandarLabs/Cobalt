//! Several engines that share memory: the agents of the standard's agent
//! cluster.
//!
//! They take turns. Only one engine runs at any moment, each on a thread of its
//! own that the host has made, and the bytes of the shared buffers move into
//! the engine whose turn it is. Every engine therefore keeps its plain arrays of
//! bytes and pays nothing for the others, and no two of them ever look at the
//! same bytes at once. What scripts see is one of the orders the standard
//! allows. An engine that is alone uses none of this but the line of those who
//! wait.

use crate::data::Kind;
use crate::heap::Marker;
use crate::value::{Obj, Res, Value};
use crate::vm::Vm;
use crate::watch::Ended;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// What the host does for an engine that is not alone.
pub trait Others {
    /// Lets the other engines run and comes back when it is this one's turn
    /// again: at once if there is no moment given, and not before that moment
    /// otherwise, or a little earlier. False when this engine is to stop.
    fn take_turns(&mut self, until: Option<Instant>) -> bool;
}

/// Shared memory on its way from one engine to another.
#[derive(Clone)]
pub struct SharedMemory(Arc<Block>);
struct Block {
    id: u64,
    max: Option<usize>,
    /// Empty while the engine that runs has them.
    bytes: Mutex<Vec<u8>>,
}

/// Those who wait at a place in shared memory, in the order they came.
#[derive(Default)]
pub struct Line {
    last: u64,
    waiting: Vec<Waiter>,
    /// Those who were woken and do not know yet.
    woken: Vec<u64>,
}
struct Waiter {
    ticket: u64,
    place: Place,
}
/// The number of a buffer, and which of its bytes.
pub(crate) type Place = (u64, usize);

pub(crate) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Line {
    pub(crate) fn join(&mut self, place: Place) -> u64 {
        self.last += 1;
        let ticket = self.last;
        self.waiting.push(Waiter { ticket, place });
        ticket
    }
    /// Wakes the first `most` that wait at a place, and says how many those
    /// were.
    pub(crate) fn wake(&mut self, place: Place, most: f64) -> usize {
        let before = self.woken.len();
        let woken = &mut self.woken;
        let mut left = most;
        self.waiting.retain(|w| {
            let hit = left > 0.0 && w.place == place;
            if hit {
                left -= 1.0;
                woken.push(w.ticket);
            }
            !hit
        });
        self.woken.len() - before
    }
    /// Whether one was woken. It is asked once.
    pub(crate) fn was_woken(&mut self, ticket: u64) -> bool {
        let at = self.woken.iter().position(|&t| t == ticket);
        at.map(|at| self.woken.remove(at)).is_some()
    }
    pub(crate) fn leave(&mut self, ticket: u64) {
        self.waiting.retain(|w| w.ticket != ticket);
    }
}

/// A place in the line of those who wait. It is left when this is dropped.
pub struct Ticket {
    line: Arc<Mutex<Line>>,
    number: u64,
}
impl Ticket {
    pub(crate) fn new(line: Arc<Mutex<Line>>, place: Place) -> Ticket {
        let number = lock(&line).join(place);
        Ticket { line, number }
    }
    /// Whether somebody has woken it.
    pub fn is_woken(&self) -> bool {
        lock(&self.line).woken.contains(&self.number)
    }
}
impl Drop for Ticket {
    fn drop(&mut self) {
        let mut line = lock(&self.line);
        line.leave(self.number);
        line.was_woken(self.number);
    }
}
/// What a host does whose scripts take turns in one engine, so that one of them
/// can wait for another.
#[derive(Clone, Copy)]
pub struct Waits {
    /// Whether the running script may stand still at all.
    pub may: fn(&mut Vm) -> bool,
    /// Has the running script put aside until its ticket is called, or for so
    /// long. The host tells it `ok` or `timed-out` then. False when it cannot be
    /// put aside where it is.
    pub park: fn(&mut Vm, Ticket, Option<Duration>) -> bool,
    /// The running realm has a promise that is to be kept when somebody wakes
    /// it, or after so long at the latest. [`Vm::expire_waits`] sees to that,
    /// called in this realm.
    pub later: fn(&mut Vm, Option<Duration>),
    /// Somebody was woken, perhaps in another realm.
    pub woke: fn(&mut Vm),
}

/// What an engine knows of the others.
#[derive(Default)]
pub(crate) struct Agents {
    pub(crate) line: Arc<Mutex<Line>>,
    others: Option<Box<dyn Others>>,
    /// The buffers that others can see too.
    shared: Vec<(Obj, SharedMemory)>,
}
impl Agents {
    pub(crate) fn trace(&self, m: &mut Marker) {
        for s in &self.shared {
            m.object(s.0);
        }
    }
}

impl Vm {
    /// Makes this engine one of several. All of them are given the same line,
    /// and each is made on the thread it stays on, when it is its turn.
    pub fn join_agents(&mut self, line: Arc<Mutex<Line>>, others: Box<dyn Others>) {
        self.agents.line = line;
        self.agents.others = Some(others);
    }
    /// Gives the shared memory back, which an engine has to do before it goes.
    pub fn leave_agents(&mut self) {
        self.agents.others = None;
        for (o, memory) in std::mem::take(&mut self.agents.shared) {
            self.swap_memory(o, &memory);
        }
    }
    pub(crate) fn has_others(&self) -> bool {
        self.agents.others.is_some()
    }

    /// The number of a shared buffer, which it has in every engine.
    pub(crate) fn buffer_id(&mut self, o: Obj) -> u64 {
        static LAST: AtomicU64 = AtomicU64::new(1);
        let o = self.memory_of(o);
        match &mut self.heap.obj_mut(o).kind {
            Kind::Buffer(b) => {
                if b.id == 0 {
                    b.id = LAST.fetch_add(1, Ordering::Relaxed);
                }
                b.id
            }
            _ => 0,
        }
    }
    /// The memory of a `SharedArrayBuffer`, to be given to another engine.
    pub fn share_memory(&mut self, v: Value) -> Option<SharedMemory> {
        let o = self.memory_of(v.as_object()?);
        let max = match &self.heap.head(o).kind {
            Kind::Buffer(b) if b.shared => b.max,
            _ => return None,
        };
        let id = self.buffer_id(o);
        if let Some(s) = self.agents.shared.iter().find(|s| s.1 .0.id == id) {
            return Some(s.1.clone());
        }
        let bytes = Mutex::new(Vec::new());
        let memory = SharedMemory(Arc::new(Block { id, max, bytes }));
        self.agents.shared.push((o, memory.clone()));
        Some(memory)
    }
    /// A buffer over the memory of another engine.
    pub fn adopt_memory(&mut self, memory: &SharedMemory) -> Obj {
        let found = self.agents.shared.iter().find(|s| s.1 .0.id == memory.0.id);
        if let Some(s) = found {
            return s.0;
        }
        let o = self.new_shared_buffer(memory.0.id, memory.0.max);
        self.swap_memory(o, memory);
        self.agents.shared.push((o, memory.clone()));
        o
    }
    fn swap_memory(&mut self, o: Obj, memory: &SharedMemory) {
        if let Kind::Buffer(b) = &mut self.heap.obj_mut(o).kind {
            std::mem::swap(b.bytes.own(), &mut *lock(&memory.0.bytes));
        }
    }
    /// Lets the other engines run, if there are any, for a moment or until the
    /// time given. No native function may be holding bytes of a shared buffer.
    pub fn take_turns(&mut self, until: Option<Instant>) -> Res<()> {
        let Some(mut others) = self.agents.others.take() else {
            return Ok(());
        };
        let shared = std::mem::take(&mut self.agents.shared);
        for (o, memory) in &shared {
            self.swap_memory(*o, memory);
        }
        let goes_on = others.take_turns(until);
        for (o, memory) in &shared {
            self.swap_memory(*o, memory);
        }
        self.agents.shared = shared;
        self.agents.others = Some(others);
        if !goes_on {
            return Err(self.end(Ended::Asked));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Limits;

    /// Runs a script in an engine of its own whenever the first one gives way.
    struct Beside {
        line: Arc<Mutex<Line>>,
        memory: Arc<Mutex<Option<SharedMemory>>>,
        scripts: Vec<&'static str>,
    }
    struct Nobody;
    impl Others for Nobody {
        fn take_turns(&mut self, _: Option<Instant>) -> bool {
            true
        }
    }
    impl Others for Beside {
        fn take_turns(&mut self, until: Option<Instant>) -> bool {
            let memory = lock(&self.memory).clone();
            let (Some(memory), Some(_)) = (memory, until) else {
                return true;
            };
            if let Some(script) = self.scripts.pop() {
                let mut vm = Vm::new(Limits::default());
                vm.join_agents(self.line.clone(), Box::new(Nobody));
                let buffer = vm.adopt_memory(&memory);
                vm.def_value(vm.global, "memory", buffer.into(), 7);
                assert!(vm.eval_script(script, "beside").is_ok());
                vm.leave_agents();
            }
            true
        }
    }
    fn run(vm: &mut Vm, text: &str) -> String {
        match vm.eval_script(text, "test") {
            Ok(v) => vm.describe(v),
            Err(t) => vm.describe(t.value()),
        }
    }

    #[test]
    fn a_wait_ends_when_another_engine_wakes_it_and_the_memory_is_the_same() {
        let line = Arc::<Mutex<Line>>::default();
        let memory = Arc::<Mutex<Option<SharedMemory>>>::default();
        let mut vm = Vm::new(Limits::default());
        let beside = Beside {
            line: line.clone(),
            memory: memory.clone(),
            scripts: vec![
                "const a = new Int32Array(memory); a[1] = 7; Atomics.notify(a, 0)",
                "Atomics.notify(new Int32Array(memory), 1)",
            ],
        };
        vm.join_agents(line, Box::new(beside));
        let text = "var a = new Int32Array(new SharedArrayBuffer(8)); a.buffer";
        let Ok(buffer) = vm.eval_script(text, "test") else {
            panic!("no buffer");
        };
        *lock(&memory) = vm.share_memory(buffer);
        assert_eq!(run(&mut vm, "Atomics.wait(a, 0, 0) + a[1]"), "ok7");
        assert_eq!(run(&mut vm, "Atomics.wait(a, 0, 0, 5)"), "timed-out");
    }
    #[test]
    fn waits_are_woken_in_the_order_they_came_even_without_other_engines() {
        let mut vm = Vm::new(Limits::default());
        let text = "
            var a = new Int32Array(new SharedArrayBuffer(8)), log = [];
            for (const n of [1, 2, 3]) Atomics.waitAsync(a, 0, 0).value.then(v => log.push(n + v));
            Atomics.notify(a, 1) + ',' + Atomics.notify(a, 0, 2)";
        assert_eq!(run(&mut vm, text), "0,2");
        assert!(vm.run_jobs().is_ok() && vm.has_waits());
        assert_eq!(run(&mut vm, "log.join()"), "1ok,2ok");
    }
}
