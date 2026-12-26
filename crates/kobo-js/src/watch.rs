//! When a script is to be ended: its time is up, or whoever runs it wants the
//! engine back.
//!
//! The interpreter looks at every call and turn of a loop now and then, and
//! native code does with [`Vm::tick`](crate::Vm::tick). Once a script has been
//! ended nothing of it runs any more, no `catch` or `finally` either, until
//! [`Vm::set_deadline`](crate::Vm::set_deadline) starts the next one.

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

/// Why a script was ended.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Ended {
    /// It ran for longer than it may.
    Time,
    /// The program that runs it asked for that, see [`Watch::pulse`], and it
    /// could not be put aside.
    Asked,
    /// It wanted more memory than there is for it.
    Memory,
}

/// Asked while a script runs whether to end it.
pub type Pulse = Rc<dyn Fn() -> bool>;

/// How often that is asked. It may be costly, and nobody notices less.
const BEAT: Duration = Duration::from_millis(50);

#[derive(Default)]
pub struct Watch {
    pub deadline: Option<Instant>,
    pub pulse: Option<Pulse>,
    /// Asks whenever there is an occasion, however often that is. For whoever
    /// tries out what happens when work is broken off anywhere.
    pub always: bool,
    next: Option<Instant>,
    pub ended: Option<Ended>,
    /// From when on the script is to be put aside rather than ended, see
    /// [`Vm::set_rest`](crate::Vm::set_rest).
    pub rest: Option<Instant>,
    /// It is to be put aside at the next place where that can be.
    pub tired: bool,
}
impl Watch {
    pub fn until(deadline: Option<Instant>) -> Watch {
        Watch {
            deadline,
            ..Watch::default()
        }
    }
    /// Gives the next script its time.
    pub fn begin(&mut self, deadline: Option<Instant>) {
        self.deadline = deadline;
        self.next = None;
        self.ended = None;
        self.rest = None;
        self.tired = false;
    }
    /// Whether the program that runs the scripts wants to go on with something
    /// else, asked while none of them runs.
    pub(crate) fn is_wanted(&self) -> bool {
        self.pulse.as_ref().is_some_and(|pulse| pulse())
    }
    /// Whether the script is to go no further.
    pub fn is_over(&mut self) -> bool {
        if self.ended.is_some() {
            return true;
        }
        if self.deadline.is_none() && self.pulse.is_none() && self.rest.is_none() {
            return false;
        }
        let now = crate::clock::now();
        self.tired |= self.rest.is_some_and(|t| now >= t);
        if self.deadline.is_some_and(|d| now >= d) {
            self.ended = Some(Ended::Time);
        } else if let Some(pulse) = &self.pulse {
            match self.next {
                Some(t) if now < t && !self.always => {}
                // A script that has only just begun is not asked about.
                None => self.next = Some(now + BEAT),
                Some(_) => {
                    if pulse() {
                        // One that can be put aside loses nothing by that, and
                        // nearly always gets to such a place at once.
                        self.tired = true;
                        if self.rest.is_none() {
                            self.ended = Some(Ended::Asked);
                        }
                    }
                    self.next = Some(now + BEAT);
                }
            }
        }
        self.ended.is_some()
    }
}

/// Asks the same for long work of the host that cannot go to the engine in
/// between, see [`Vm::watcher`](crate::Vm::watcher).
pub struct Watcher {
    deadline: Option<Instant>,
    pulse: Option<Pulse>,
    always: bool,
    next: Cell<Option<Instant>>,
    pub(crate) ended: Cell<Option<Ended>>,
    /// The work can go on later, from then on at the latest.
    rest: Option<Instant>,
    tired: Cell<bool>,
}
impl Watcher {
    pub(crate) fn new(w: &Watch) -> Watcher {
        // A script that can be put aside soon after this is not to be ended
        // because somebody wants the engine: the page would be broken for good.
        let ends = w.rest.is_none();
        Watcher {
            deadline: w.deadline,
            pulse: w.pulse.clone().filter(|_| ends),
            always: w.always,
            next: Cell::new(w.next),
            ended: Cell::new(w.ended),
            rest: None,
            tired: Cell::new(false),
        }
    }
    /// One for work that is given up at the time to rest, or when somebody
    /// wants the engine, without an end for the script.
    pub(crate) fn of_pieces(w: &Watch) -> Watcher {
        // A script that need not rest does so for whoever wants the engine.
        let never = || crate::clock::now() + Duration::from_secs(3600);
        Watcher {
            rest: Some(w.rest.unwrap_or_else(never)),
            tired: Cell::new(w.tired),
            pulse: w.pulse.clone(),
            ..Watcher::new(w)
        }
    }
    pub(crate) fn of_host(w: &Watch) -> Watcher {
        Watcher {
            deadline: None,
            pulse: w.pulse.clone(),
            always: w.always,
            next: Cell::new(None),
            ended: Cell::new(None),
            rest: None,
            tired: Cell::new(false),
        }
    }
    /// Whether the script that waits for this work is to go no further. Once
    /// it is so it stays so.
    pub fn is_over(&self) -> bool {
        let mut w = Watch {
            deadline: self.deadline,
            pulse: self.pulse.clone(),
            always: self.always,
            next: self.next.get(),
            ended: self.ended.get(),
            rest: self.rest,
            tired: self.tired.get(),
        };
        let over = w.is_over() || w.tired;
        self.next.set(w.next);
        self.ended.set(w.ended);
        self.tired.set(w.tired);
        over
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Limits, Value, Vm};
    use std::cell::Cell;

    fn asked_often(n: u32) -> (Vm, Rc<Cell<u32>>) {
        let mut vm = Vm::new(Limits::default());
        let count = Rc::new(Cell::new(0));
        let c = count.clone();
        vm.set_pulse(Some(Rc::new(move || {
            c.set(c.get() + 1);
            c.get() >= n
        })));
        (vm, count)
    }

    #[test]
    fn a_script_runs_on_until_the_pulse_says_so_and_the_next_one_runs_again() {
        let (mut vm, count) = asked_often(3);
        let start = Instant::now();
        let out = vm.eval_script("try { for (;;); } finally { globalThis.x = 1; }", "a");
        assert_eq!(out.map_err(|t| t.is_stopped()), Err(true));
        assert_eq!((vm.ended(), count.get()), (Some(Ended::Asked), 3));
        assert!(start.elapsed() >= BEAT * 3);
        // Nothing of it runs any more, whoever calls.
        assert!(vm.eval_script("1", "b").is_err());
        vm.set_deadline(None);
        assert_eq!(vm.ended(), None);
        let v = vm.eval_script("typeof x", "c").ok();
        assert_eq!(v.map(|v| vm.describe(v)).as_deref(), Some("undefined"));
    }

    #[test]
    fn long_work_in_native_code_is_ended_too() {
        for script in [
            "/^(a+)+$/.test('a'.repeat(60) + 'b')",
            "[3, 2, 1].sort(() => { for (;;); })",
            "Array.prototype.fill.call({ length: 2 ** 50 }, 0)",
            "Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, 1e9)",
        ] {
            let (mut vm, _) = asked_often(1);
            assert!(vm.eval_script(script, "a").is_err(), "{script}");
            assert_eq!(vm.ended(), Some(Ended::Asked), "{script}");
        }
    }

    #[test]
    fn a_promise_job_of_a_script_that_was_ended_never_runs() {
        let mut vm = Vm::new(Limits::default());
        vm.set_deadline(Some(Instant::now()));
        let script = "globalThis.x = 0; Promise.resolve().then(() => x = 1); for (;;);";
        assert!(vm.eval_script(script, "a").is_err());
        assert_eq!(vm.ended(), Some(Ended::Time));
        vm.enqueue(Value::UNDEFINED, Vec::new());
        vm.drop_script_jobs();
        assert!(vm.has_jobs(), "those of the host stay");
        vm.set_deadline(None);
        assert!(vm.run_jobs().is_ok());
        let v = vm.eval_script("x", "b").ok();
        assert_eq!(v.map(|v| vm.describe(v)).as_deref(), Some("0"));
    }

    #[test]
    fn work_for_a_script_that_can_rest_hears_a_pulse_only_where_it_can_go_on_later() {
        let asked = |rest: Option<Instant>, whom: fn(&Watch) -> Watcher| {
            let watch = Watch {
                pulse: Some(Rc::new(|| true)),
                always: true,
                rest,
                ..Watch::default()
            };
            let w = whom(&watch);
            // Nobody is asked about work that has only just begun.
            (w.is_over(), w.is_over(), w.ended.get())
        };
        let later = Some(Instant::now() + Duration::from_secs(3600));
        assert_eq!(asked(None, Watcher::new), (false, true, Some(Ended::Asked)));
        assert_eq!(asked(later, Watcher::new), (false, false, None));
        assert_eq!(asked(later, Watcher::of_pieces), (false, true, None));
        assert_eq!(asked(None, Watcher::of_pieces), (false, true, None));
    }
}
