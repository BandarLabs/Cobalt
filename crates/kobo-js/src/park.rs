//! Putting a script aside in the middle of what it does, and going on later.
//!
//! The functions of a script run in one loop that keeps their registers and
//! places itself, so all of them can be taken out and put back. That works
//! wherever no native function stands between two of them, which would have to
//! be put aside too. A host uses it for scripts that share one thread with
//! something more urgent: they are stopped after a while, or at a call whose
//! answer is not there yet, and nothing of that can be seen from inside.

use crate::code::{Op, R};
use crate::heap::Marker;
use crate::interp::{mode, Frame};
use crate::vm::Job;
use crate::{Ended, RealmId, Res, Throw, Value, Vm};
use std::rc::Rc;
use std::time::Instant;

/// Where the values of the outermost function start.
pub(crate) const BOTTOM: usize = 8;

/// A script that is to go on, see [`Vm::go_on`].
pub struct Parked {
    realm: RealmId,
    frames: Vec<Frame>,
    values: Vec<Value>,
    /// The register for the answer to the call it was stopped at.
    into: Option<R>,
    /// The promise that waits for the outcome, when it was the handler of
    /// another one.
    pub(crate) derived: Value,
    /// What the script has put off until it is done.
    jobs: Vec<Job>,
    /// What weak references have shown it, which stays until it is done.
    kept: Vec<Value>,
    /// Code is not let go while something else holds this, and the places in
    /// the middle of functions are places in their code.
    _codes: Rc<crate::fast::Codes>,
}
impl Parked {
    pub fn trace(&self, m: &mut Marker) {
        m.values(&self.values);
        m.values(&self.kept);
        m.value(self.derived);
        self.frames.iter().for_each(|f| f.trace(m));
        self.jobs.iter().for_each(|j| j.trace(m));
    }
    /// The realm it goes on in.
    pub fn realm(&self) -> RealmId {
        self.realm
    }
    /// Roughly how many bytes this takes.
    pub fn weigh(&self) -> usize {
        self.values.len() * 8 + self.frames.len() * 40 + self.jobs.len() * 100 + 200
    }
}

/// How the function of the host that runs now was called.
#[derive(Clone, Copy, Default)]
pub(crate) struct Asker {
    /// Where the function and its arguments lie, and how many those are.
    pub at: usize,
    pub argc: usize,
    pub by_script: bool,
    /// By an instruction that reads a property by a key.
    pub reads: bool,
}

impl Vm {
    /// Allows that the script is put aside, and says what held before. Only for
    /// a host that keeps what [`Vm::take_parked`] gives it, and only around a
    /// call after which it has nothing to do that could not be done later.
    pub fn let_park(&mut self, on: bool) -> bool {
        std::mem::replace(&mut self.may_park, on)
    }
    /// Whether the host allows it, as a job of the host may want to know.
    pub fn lets_park(&self) -> bool {
        self.may_park
    }
    /// From when on the running script is to be put aside where it can be.
    /// Until the next [`Vm::set_deadline`].
    pub fn set_rest(&mut self, at: Option<Instant>) {
        self.watch.rest = at;
    }
    fn can_park(&self) -> bool {
        self.depth == 1 && self.has_one_loop()
    }
    /// Whether nothing but functions of one script run, and it may be put aside.
    fn has_one_loop(&self) -> bool {
        let mut frames = self.frames.iter();
        let first = frames.next().map_or(0, |f| f.flags);
        // What runs an asynchronous generator has more to do afterwards.
        self.may_park
            && self.parked.is_none()
            && first & (mode::ENTRY | mode::GEN) == mode::ENTRY
            && frames.all(|f| f.flags & mode::ENTRY == 0)
    }
    /// Whether the script is to be put aside before its next instruction.
    pub(crate) fn wants_rest(&self) -> bool {
        self.watch.tired && self.can_park()
    }
    /// The register for what the native function gives that is running, when
    /// a script calls it directly.
    fn result_place(&self) -> Option<R> {
        let f = self.frames.last()?;
        let code = self.funcs[f.func as usize].code.as_ref()?;
        match code.ops.get((f.pc as usize).checked_sub(1)?)? {
            Op::Call { dst, .. }
            | Op::TailCall { dst, .. }
            | Op::CallArray { dst, .. }
            | Op::CallForward { dst, .. } => Some(*dst),
            _ => None,
        }
    }
    /// For a native function whose answer will take a while: whether the script
    /// that calls it can be put aside until then.
    pub fn can_park_here(&self) -> bool {
        self.can_park() && self.result_place().is_some()
    }
    /// Puts it aside. The native function has to give this back at once, and
    /// [`Vm::go_on`] is told its answer later.
    pub fn park_here(&mut self) -> Throw {
        if self.can_park() {
            let into = self.result_place();
            self.put_by(into);
        }
        Throw(Value::STOP)
    }
    /// For a function of the host that finds that it needs long: whether the
    /// script can be put aside before the instruction that has called it, or
    /// has read the property it stands for. That one runs again later and
    /// calls the function once more. False when anything else would run twice.
    pub fn can_repeat_here(&self) -> bool {
        let Asker {
            at,
            argc,
            by_script,
            reads,
        } = self.asker;
        let depth = if reads { 2 } else { 1 };
        if self.depth != depth || !(by_script || reads) || !self.has_one_loop() {
            return false;
        }
        let Some(f) = self.frames.last() else {
            return false;
        };
        let op = self.funcs[f.func as usize].code.as_ref().and_then(|c| {
            let before = (f.pc as usize).checked_sub(1)?;
            c.ops.get(before)
        });
        match op {
            Some(Op::GetElem { .. } | Op::GetElemMethod { .. }) => reads,
            Some(Op::GetField { .. } | Op::GetMethod { .. } | Op::GetLength { .. }) => {
                reads || argc == 0 && at >= f.base as usize + f.regs as usize
            }
            // `f.call(x)` has moved its arguments by then, so what is there now
            // has to be what the instruction says.
            Some(&(Op::Call { at: a, argc: n, .. } | Op::TailCall { at: a, argc: n, .. })) => {
                by_script && at == f.base as usize + a as usize && argc == n as usize
            }
            _ => false,
        }
    }
    /// Puts the script aside there. The function of the host has to give this
    /// back at once, and must not have done anything yet that can be seen.
    /// [`Vm::go_on`] is told no answer.
    pub fn repeat_later(&mut self) -> Throw {
        if self.watch.ended.is_none() && self.can_repeat_here() {
            if let Some(f) = self.frames.last_mut() {
                f.pc -= 1;
            }
            self.put_by(None);
        }
        Throw(Value::STOP)
    }
    /// Takes the running functions out of the loop. Whoever called them is told
    /// that they were stopped.
    pub(crate) fn put_by(&mut self, into: Option<R>) {
        let Some(last) = self.frames.last() else {
            return;
        };
        let end = last.base as usize + last.regs as usize;
        let values = self.stack.list(BOTTOM, end.saturating_sub(BOTTOM));
        let frames: Vec<Frame> = self.frames.iter().copied().collect();
        self.frames.count = 0;
        self.result = Err(Throw(Value::STOP));
        self.heap.note(values.len() * 8 + frames.len() * 40);
        self.parked = Some(Parked {
            realm: self.realm(),
            frames,
            values,
            into,
            derived: Value::UNDEFINED,
            jobs: Vec::new(),
            kept: std::mem::take(&mut self.kept),
            _codes: Rc::clone(&self.codes),
        });
    }
    /// Nothing of a script runs any more in this turn: it was ended, or put
    /// aside.
    pub(crate) fn is_stopped(&self) -> bool {
        self.watch.ended.is_some() || self.parked.is_some()
    }
    /// Whether the script that ran last was put aside.
    pub fn is_parked(&self) -> bool {
        self.parked.is_some()
    }
    /// The script that was put aside in this turn, with the jobs that belong
    /// to it.
    pub fn take_parked(&mut self) -> Option<Parked> {
        let mut p = self.parked.take()?;
        self.keep_jobs(&mut p);
        Some(p)
    }
    /// The same with all jobs that are there, for a host in which nothing else
    /// runs until the script goes on.
    pub fn take_parked_with_all(&mut self) -> Option<Parked> {
        let mut p = self.parked.take()?;
        p.jobs.extend(std::mem::take(&mut self.jobs));
        Some(p)
    }
    /// Leaves the jobs that are there for when that script goes on, if they
    /// are of its realm.
    pub fn keep_jobs(&mut self, p: &mut Parked) {
        for j in std::mem::take(&mut self.jobs) {
            if self.realm_of_job(&j) == Some(p.realm) {
                p.jobs.push(j);
            } else {
                self.jobs.push_back(j);
            }
        }
    }
    /// Ends the running script without a word, like one whose time is up,
    /// until it returns to the host. For a host that begins it again.
    pub fn stop_here(&mut self) -> Throw {
        self.end(Ended::Asked)
    }
    /// Has a script that was put aside go on, in its realm and with nothing
    /// else running. With `answer`, that is what the call gives or throws that
    /// it was stopped at. Gives what whoever started the script would have got.
    pub fn go_on(&mut self, p: Parked, answer: Option<Res<Value>>) -> Res<Value> {
        let ended = self.watch.ended.is_some();
        if ended || !self.frames.is_empty() || self.sp != BOTTOM || self.realm() != p.realm {
            return Err(Throw(Value::STOP));
        }
        let mark = self.mark();
        self.depth += 1;
        for (i, &v) in p.values.iter().enumerate() {
            self.stack.set(BOTTOM + i, v);
        }
        for f in &p.frames {
            self.frames.push(*f);
        }
        self.sp = BOTTOM + p.values.len();
        for j in p.jobs.into_iter().rev() {
            self.jobs.push_front(j);
        }
        self.kept.extend(p.kept);
        // The stack holds all of it from here on, but for this.
        self.root(p.derived);
        let r = match (answer, p.into) {
            (Some(Err(t)), _) => self.run(Some(t)),
            (Some(Ok(v)), Some(into)) => {
                let base = p.frames.last().map_or(BOTTOM, |f| f.base as usize);
                self.stack.set(base + into as usize, v);
                self.run(None)
            }
            _ => self.run(None),
        };
        self.depth -= 1;
        self.sp = BOTTOM;
        if let Some(again) = &mut self.parked {
            again.derived = p.derived;
        } else if !p.derived.is_undefined() {
            let done = crate::builtins::promise::finish(self, p.derived, r);
            self.release(mark);
            return done.map(|()| Value::UNDEFINED);
        }
        self.release(mark);
        match r {
            Ok(v) => Ok(self.root(v)),
            Err(t) => {
                self.root(t.value());
                Err(t)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Limits;
    use std::time::Duration;

    fn vm() -> Vm {
        let mut vm = Vm::new(Limits::default());
        let g = vm.global;
        vm.def_fn(g, "ask", 1, |vm, c| {
            if vm.can_park_here() {
                Err(vm.park_here())
            } else {
                let v = c.arg(vm, 0);
                let what = vm.describe(v);
                Ok(vm.new_str(&format!("not here {what}")))
            }
        });
        vm
    }
    /// Runs a script that rests after every look at the clock, and counts how
    /// often it was put aside.
    fn in_pieces(vm: &mut Vm, text: &str) -> (Result<String, String>, u32) {
        vm.let_park(true);
        let begin = |vm: &mut Vm| {
            vm.set_deadline(Some(Instant::now() + Duration::from_secs(20)));
            vm.set_rest(Some(Instant::now()));
        };
        begin(vm);
        let mut out = vm.eval_script(text, "test").and_then(|v| {
            vm.run_jobs()?;
            Ok(v)
        });
        let mut times = 0;
        while let Some(p) = vm.take_parked() {
            times += 1;
            begin(vm);
            let r = vm.go_on(p, None);
            out = r.and_then(|v| {
                vm.run_jobs()?;
                Ok(v)
            });
        }
        vm.let_park(false);
        (say(vm, out), times)
    }
    fn say(vm: &mut Vm, r: Res<Value>) -> Result<String, String> {
        match r {
            Ok(v) => Ok(vm.describe(v)),
            Err(t) => Err(vm.describe(t.value())),
        }
    }

    struct Keeper(Option<Parked>);
    impl crate::Host for Keeper {
        fn as_any(&self) -> &dyn std::any::Any {
            self
        }
        fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
            self
        }
        fn trace(&mut self, m: &mut Marker) {
            self.0.iter().for_each(|p| p.trace(m));
        }
    }
    fn keeper(vm: &mut Vm) -> &mut Keeper {
        let host = vm.host.as_mut().expect("it was put in");
        host.as_any_mut().downcast_mut::<Keeper>().expect("it is")
    }

    #[test]
    fn a_long_script_in_pieces_does_what_it_does_in_one() {
        let text = "
            function fib(n) { return n < 2 ? n : fib(n - 1) + fib(n - 2) }
            class A { constructor(n) { this.n = n } get twice() { return this.n * 2 } }
            class B extends A { constructor(n) { super(n); this.m = fib(5) } }
            function* count(to) { for (let i = 0; i < to; i++) yield i }
            let sum = 0;
            for (const i of count(3000)) {
                try { if (i % 7 == 0) throw new B(i); sum += i }
                catch (e) { sum += e.twice + e.m + ((...a) => a.length)(...[1, 2, 3]) }
                finally { sum++ }
            }
            for (let i = 0; i < 40000; i++) sum = (sum + i) % 1000003;
            [sum, fib(18)].join()";
        let whole = {
            let mut vm = vm();
            let v = vm.eval_script(text, "test");
            say(&mut vm, v)
        };
        let (out, times) = in_pieces(&mut vm(), text);
        assert_eq!(out, whole);
        assert!(times > 5, "{times}");
    }
    #[test]
    fn a_promise_waits_for_a_handler_that_is_put_aside() {
        let text = "
            var log = [];
            const spin = n => { let s = 0; for (let i = 0; i < n; i++) s += i; return s };
            Promise.resolve(30000).then(spin).then(v => log.push(v));
            Promise.resolve().then(() => { spin(30000); throw 'no' }).catch(v => log.push(v));
            (async () => { await 0; spin(30000); await 0; log.push('waited') })();
            0";
        let mut vm = vm();
        let (_, times) = in_pieces(&mut vm, text);
        assert!(times > 5, "{times}");
        let log = vm.eval_script("log.sort().join()", "test");
        assert_eq!(say(&mut vm, log).as_deref(), Ok("449985000,no,waited"));
    }
    #[test]
    fn a_call_can_be_answered_after_the_script_was_put_aside() {
        let mut vm = vm();
        vm.let_park(true);
        let text = "
            const o = { f(x) { try { return 1 + ask(x) } catch (e) { return 'caught ' + e } } };
            o.f(1) + ' and ' + o.f(2)";
        let r = vm.eval_script(text, "test");
        assert!(r.is_err() && vm.ended().is_none());
        let p = vm.take_parked().expect("it was called by a script");
        assert!(!vm.is_running());
        let other = vm.eval_script("'12'.replace(/./g, x => ask(x) + ',')", "other");
        assert_eq!(
            say(&mut vm, other).as_deref(),
            Ok("not here 1,not here 2,"),
            "a native function calls it"
        );
        let r = vm.go_on(p, Some(Ok(Value::int(41))));
        assert!(r.is_err());
        let p = vm.take_parked().expect("the second call");
        let why = vm.new_str("trouble");
        let r = vm.go_on(p, Some(Err(Throw(why))));
        assert_eq!(say(&mut vm, r).as_deref(), Ok("42 and caught trouble"));
    }
    thread_local! {
        /// How often the function of the host below began, and how often it
        /// could not leave its work for later.
        static BEGUN: std::cell::Cell<(u32, u32)> = const { std::cell::Cell::new((0, 0)) };
    }
    /// Needs three goes for each answer when it may take them.
    fn slow(vm: &mut Vm, c: &crate::Call) -> Res<Value> {
        let (begun, at_once) = BEGUN.get();
        let repeats = vm.can_repeat_here();
        BEGUN.set((begun + 1, at_once + u32::from(!repeats)));
        if repeats && begun % 3 != 2 {
            return Err(vm.repeat_later());
        }
        Ok(Value::int(c.argc as i32 + 40))
    }
    #[test]
    fn an_instruction_whose_function_needs_long_runs_again_later() {
        let set_up = "
            const o = { slow }, size = 'size', log = [];
            Object.defineProperty(o, 'size', { get: slow, enumerable: true });
            const key = { toString() { log.push('key'); return 'size' } };";
        // The script, what it gives, and how often it had to be at once.
        for (text, gives, at_once) in [
            ("o.size", "40", 0),
            ("o[size]", "40", 0),
            ("o.slow(1, 2)", "42", 0),
            ("o['slow'](1)", "41", 0),
            ("slow.call(o, 1)", "41", 1),
            ("Reflect.get(o, size)", "40", 1),
            ("Object.assign({}, o).size", "40", 1),
            ("[1, 2].map(slow).join()", "43,43", 0),
            ("[...'ab'].sort(slow).join('')", "ab", 1),
            ("(() => o.slow(1))()", "41", 0),
            ("(({ size }) => size)(o)", "40", 0),
            ("o[key] + log.join()", "40key", 1),
            (
                "let n = 0; for (let i = 0; i < 5; i++) n += o.size + o.slow(i); n",
                "405",
                0,
            ),
            ("try { o.size.x.y } catch (e) { e.name }", "TypeError", 0),
            ("new Proxy(o, {}).size", "40", 1),
            ("new Proxy({}, { get: slow }).size", "43", 1),
            ("new Proxy({}, { get: () => o.size }).size", "40", 1),
        ] {
            let mut vm = vm();
            let g = vm.global;
            vm.def_fn(g, "slow", 1, slow);
            vm.eval_script(set_up, "a").expect("it is right");
            BEGUN.set((0, 0));
            vm.let_park(true);
            let mut out = vm.eval_script(text, "test");
            let mut times = 0;
            while let Some(p) = vm.take_parked() {
                times += 1;
                out = vm.go_on(p, None);
            }
            vm.let_park(false);
            assert_eq!(say(&mut vm, out).as_deref(), Ok(gives), "{text}");
            assert_eq!(BEGUN.get().1, at_once, "{text}");
            assert_eq!(times > 1, at_once == 0, "{text}");
        }
    }
    #[test]
    fn work_for_a_script_that_rests_is_broken_off_without_an_end_for_the_script() {
        let mut vm = Vm::new(Limits::default());
        let g = vm.global;
        vm.def_fn(g, "work", 0, |vm, _| {
            let Some(w) = vm.rest_watcher() else {
                return Ok(Value::int(0));
            };
            let from = Instant::now();
            loop {
                // Looked at before asking, so that it is asked once more at
                // the end even on a machine that let nothing run in between.
                let done = from.elapsed() >= Duration::from_millis(30);
                if w.is_over() {
                    vm.heed(&w);
                    return Err(vm.repeat_later());
                }
                if done {
                    return Ok(Value::int(1));
                }
            }
        });
        let mut go = |rest: u64, deadline: u64| {
            let now = Instant::now();
            vm.let_park(true);
            vm.set_deadline(Some(now + Duration::from_millis(deadline)));
            vm.set_rest(Some(now + Duration::from_millis(rest)));
            let out = vm.eval_script("work()", "a");
            (
                say(&mut vm, out).ok(),
                vm.take_parked().is_some(),
                vm.ended(),
            )
        };
        assert_eq!(go(5000, 9000), (Some("1".into()), false, None));
        assert_eq!(go(5, 9000), (None, true, None));
        assert_eq!(go(5000, 5), (None, false, Some(Ended::Time)));
    }
    #[test]
    fn what_a_script_holds_stays_while_it_is_put_aside() {
        let mut vm = vm();
        vm.let_park(true);
        let text = "
            (function () {
                const a = { b: ['kept', 'too'] };
                const f = () => a.b.join(' ');
                Promise.resolve({ c: 'job' }).then(o => { globalThis.d = o.c });
                ask();
                return f();
            })()";
        assert!(vm.eval_script(text, "test").is_err());
        let p = vm.take_parked();
        vm.host = Some(Box::new(Keeper(p)));
        vm.collect_garbage();
        let more = "var l = []; for (let i = 0; i < 5000; i++) l.push({ i, s: 'x' + i }); 0";
        assert!(vm.eval_script(more, "other").is_ok());
        assert!(vm.run_jobs().is_ok());
        let early = vm.eval_script("typeof d", "other");
        assert_eq!(say(&mut vm, early).as_deref(), Ok("undefined"));
        let p = keeper(&mut vm).0.take().expect("it was put aside");
        let r = vm.go_on(p, Some(Ok(Value::UNDEFINED)));
        assert_eq!(say(&mut vm, r).as_deref(), Ok("kept too"));
        assert!(vm.run_jobs().is_ok());
        let late = vm.eval_script("d", "other");
        assert_eq!(say(&mut vm, late).as_deref(), Ok("job"));
    }
    #[test]
    fn what_a_weak_reference_has_shown_stays_until_the_script_is_done() {
        let text = "
            const w = new WeakRef({ here: 1 });
            let n = 0;
            for (let i = 0; i < 40000; i++) if (w.deref()) n++;
            n";
        let mut vm = vm();
        vm.let_park(true);
        vm.set_rest(Some(Instant::now()));
        let mut out = vm.eval_script(text, "test");
        let mut times = 0;
        while let Some(p) = vm.take_parked() {
            times += 1;
            vm.host = Some(Box::new(Keeper(Some(p))));
            vm.collect_garbage();
            let p = keeper(&mut vm).0.take().expect("it was put aside");
            vm.set_deadline(None);
            vm.set_rest(Some(Instant::now()));
            out = vm.go_on(p, None);
        }
        assert!(times > 1, "{times}");
        assert_eq!(say(&mut vm, out).as_deref(), Ok("40000"));
    }
    #[test]
    fn bound_functions_and_apply_do_not_keep_a_script_from_being_put_aside() {
        let text = "
            'use strict';
            const list = [];
            function work(a, b, n) {
                let s = 0;
                for (let i = 0; i < n; i++) s += i;
                list.push(this.x, a, b, arguments.length, s);
                return s;
            }
            const bound = work.bind({ x: 'x' }, 1).bind(null, 2);
            const all = Math.max.bind(null, 5);
            function through() { return work.apply(this, arguments) }
            function named(a) { return work.apply(this, arguments) }
            bound(20000);
            bound.call('unused', 20000);
            work.apply({ x: 'y' }, [3, 4, 20000]);
            work.apply({ x: 'z' }, { length: 3, 0: 5, get 1() { return 6 }, 2: 20000 });
            through.call({ x: 'v' }, 7, 8, 20000);
            named.apply({ x: 'w' }, [9, 10, 20000]);
            bound.apply(null);
            list.push(all(9), all.apply(null, [3, 4]), all.call(null, 7));
            const name = f => { try { f() } catch (e) { return e.name } };
            list.push(name(() => bound.apply(null, 4)), name(() => (class {}).bind()()));
            list.join()";
        let whole = {
            let mut vm = vm();
            let v = vm.eval_script(text, "test");
            say(&mut vm, v)
        };
        let end = "z,5,6,3,199990000,v,7,8,3,199990000,w,9,10,3,199990000,x,1,2,2,0,9,5,7,TypeError,TypeError";
        assert!(whole.as_ref().is_ok_and(|w| w.ends_with(end)), "{whole:?}");
        let mut vm = vm();
        let (out, times) = in_pieces(&mut vm, text);
        assert_eq!(out, whole);
        assert!(times > 6, "{times}");

        // One that native code calls, here a job.
        let text = "
            var got = [];
            const f = function (a, v) {
                for (let i = 0; i < 50000; i++) this.x = 'x';
                got.push(this.x + a + v);
            };
            Promise.resolve('v').then(f.bind({ x: 'x' }).bind(null, 1));";
        let (_, times) = in_pieces(&mut vm, text);
        let got = vm.eval_script("got.join()", "test");
        assert!(say(&mut vm, got).is_ok_and(|s| s == "x1v"));
        assert!(times > 2, "{times}");
    }
    #[test]
    fn callbacks_of_array_methods_do_not_keep_a_script_from_being_put_aside() {
        let text = "
            const out = [];
            const spin = n => { let s = 0; for (let i = 0; i < n; i++) s += i; return s };
            const slow = f => (...a) => { spin(4000); return f(...a) };
            const list = [3, , 1, 2];
            list.forEach(slow(function (v, i, a) { out.push(this.t, v, i, a === list) }), { t: 't' });
            list.forEach(function (v) { if (v == 3) list.push(9); out.push(arguments.length) });
            out.push(list.map(slow(v => v * 2)), list.map(slow(v => v)).length);
            out.push(list.filter(slow(v => { const r = v > 1; v = 0; return r })));
            out.push(list.some(slow(v => v == 1)), list.every(slow(v => v == 3)), [].every(spin));
            out.push(list.find(slow(v => v < 3)), list.findIndex(slow(v => v === undefined)));
            out.push(list.findLast(slow(v => v < 3)), list.findLastIndex(slow(v => v == 7)));
            out.push(list.reduce(slow((a, v, i) => a + ',' + v + i)), list.reduceRight(slow((a, v) => a + v), ''));
            const m = new Map([[1, 'a'], [2, 'b'], [3, 'c']]);
            m.forEach(slow((v, k, all) => { if (k == 1) { m.delete(2); m.set(4, 'd') } out.push(v, k, all === m) }));
            new Set('xy').forEach(slow((v, k, all) => out.push(v, k, all.size)));
            for (const f of [
                () => list.forEach(slow(() => { throw 'each' })),
                () => list.map(3),
                () => [].reduce(slow(() => 0)),
                () => { new Promise(3) },
            ]) try { f() } catch (e) { out.push(e.name || e) }
            const kinds = [];
            const p = new Promise(slow((yes, no) => { out.push(typeof yes, typeof no); yes(1); throw 2 }));
            const q = new Promise(slow(() => { throw 'late' }));
            class Own extends Promise { constructor(f) { super(f); this.own = true } }
            out.push(p instanceof Promise, new Own(slow(() => {})).own);
            const trace = (() => { try { [1].forEach(function inner() { null.x }) } catch (e) { return e.stack } })();
            out.push(trace.split('\\n').filter(l => l.includes(' at ')).length);
            globalThis.settled = [];
            p.then(v => settled.push('yes ' + v)); q.catch(v => settled.push('no ' + v));
            const deep = n => n ? [n].map(() => deep(n - 1))[0] + 1 : 0;
            out.push(deep(300));
            let far = 0;
            try { (function on() { far++; [1].forEach(on) })() } catch (e) { out.push(e.name, far > 1000) }
            JSON.stringify(out)";
        let whole = {
            let mut vm = vm();
            let v = vm.eval_script(text, "test");
            say(&mut vm, v)
        };
        let end = "\"function\",\"function\",true,true,3,300,\"RangeError\",true]";
        assert!(whole.as_ref().is_ok_and(|w| w.ends_with(end)), "{whole:?}");
        let mut vm = vm();
        let (out, times) = in_pieces(&mut vm, text);
        assert_eq!(out, whole);
        assert!(times > 10, "{times}");
        let settled = vm.eval_script("settled.join()", "test");
        assert_eq!(say(&mut vm, settled).as_deref(), Ok("yes 1,no late"));
    }
    #[test]
    fn a_script_that_never_stops_is_ended_all_the_same() {
        let mut vm = vm();
        vm.let_park(true);
        vm.set_deadline(Some(Instant::now() + Duration::from_millis(60)));
        vm.set_rest(Some(Instant::now()));
        // A native function is in between, so there is no place to stop.
        let r = vm.eval_script("[1, 2].sort(() => { for (;;); })", "test");
        assert!(r.is_err());
        assert!(!vm.is_parked());
        assert_eq!(vm.ended(), Some(crate::Ended::Time));
    }
}
