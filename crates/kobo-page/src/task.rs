//! What happens when: tasks one after the other, timers, and frames.

mod paused;

pub use paused::Paused;

use crate::conv;
use crate::idl::{need, op, ro, Interface, Method, INTERFACE};
use crate::page::{page, Page};
use crate::performance::{script_ends, script_enters, What as Caller};
use crate::rest;
use crate::trusted;
use crate::windows::MAIN;
use kobo_js::data::{HostData, Kind};
use kobo_js::{Call, Marker, Obj, RealmId, Res, Value, Vm};
use std::any::Any;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::rc::Rc;
use std::time::{Duration, Instant};

/// Native work put off until the running script is done, with a value of its
/// choice.
pub type Run = fn(&mut Vm, Value) -> Res<()>;

enum What {
    Native(Run, Value),
    Script {
        code: Value,
        args: Vec<Value>,
        every: Option<f64>,
        /// What the imports of a text go by: that of the script that set it.
        base: Option<Rc<str>>,
        /// How they are asked for, see [`crate::modules::How`].
        by: u32,
    },
}
struct Timer {
    id: u32,
    /// How many timers set one another in a row; long rows are slowed down.
    nesting: u32,
    /// The window that set it.
    realm: RealmId,
    what: What,
}

/// What waits for its turn: that of the page with its frames, or of one worker.
#[derive(Default)]
struct Line {
    /// What to run, with what, when it was asked for, counted as timers are, and
    /// in which window.
    ready: VecDeque<(Run, Value, u64, RealmId)>,
    /// How many of them run before a timer that was set earlier gets its turn,
    /// so that tasks that lead to more tasks do not hold up timers forever.
    round: usize,
    /// How many times in a row something that goes on after a pause was let
    /// through before the timers.
    let_on: u32,
    /// By when they are due. Those of the same time run in the order they were
    /// set, which the second number counts.
    timers: BTreeMap<(Instant, u64), Timer>,
    /// How many timers there were in all before the worker of this line began.
    /// Its scripts count their own from one.
    before: u32,
}
impl Line {
    fn trace(&self, m: &mut Marker) {
        self.ready.iter().for_each(|t| m.value(t.1));
        for t in self.timers.values() {
            match &t.what {
                What::Native(_, v) => m.value(*v),
                What::Script { code, args, .. } => {
                    m.value(*code);
                    m.values(args);
                }
            }
        }
    }
    fn is_due(&self, now: Instant) -> bool {
        !self.ready.is_empty() || self.next().is_some_and(|t| t <= now)
    }
    fn next(&self) -> Option<Instant> {
        self.timers.first_key_value().map(|(at, _)| at.0)
    }
}

#[derive(Default)]
pub struct Tasks {
    page: Line,
    /// Those of the workers, by their realm.
    workers: Vec<(RealmId, Line)>,
    /// What microtasks of ours run, by number.
    native: Vec<Run>,
    /// Where each timer is in its line, by its number.
    timer_places: HashMap<u32, (Instant, u64)>,
    next: u32,
    turn: u64,
    pub nesting: u32,
    frame: u32,
    frames: Vec<(u32, Value, RealmId)>,
    /// The frame that is being drawn, whose callbacks may be canceled still.
    drawing: VecDeque<(u32, Value, RealmId)>,
    handle: u32,
    idle: Vec<(u32, Value, RealmId)>,
    /// Those that this idle period is for, and when it ends. What is asked for
    /// during one waits for the next, as many ask again each time.
    resting: VecDeque<(u32, Value, RealmId)>,
    rest_ends: Option<Instant>,
    pub last_frame: Option<Instant>,
    /// The page itself has something to do with the next frame.
    draw: bool,
    /// How far the page's clock is ahead of the real one, see [`Tasks::skip_to`].
    ahead: Duration,
    /// The same for whoever asks the network.
    pub skipped: Rc<std::cell::Cell<Duration>>,
}

impl Tasks {
    pub fn weigh(&self) -> usize {
        let frames = self.frames.len() + self.drawing.len() + self.idle.len() + self.resting.len();
        let lines: usize = self.lines().map(|l| l.ready.len() + l.timers.len()).sum();
        (lines + frames) * crate::budget::TASK
    }
    fn lines(&self) -> impl Iterator<Item = &Line> {
        std::iter::once(&self.page).chain(self.workers.iter().map(|w| &w.1))
    }
    /// The line that something of a realm waits in.
    fn line(&mut self, r: RealmId) -> &mut Line {
        match self.workers.iter().position(|w| w.0 == r) {
            Some(at) => &mut self.workers[at].1,
            None => &mut self.page,
        }
    }
    /// The realm whose line something of a realm waits in.
    pub fn line_of(&self, r: RealmId) -> RealmId {
        let is_worker = self.workers.iter().any(|w| w.0 == r);
        if is_worker {
            r
        } else {
            MAIN
        }
    }
    /// Counts one more thing that waits, over all windows.
    pub fn count(&mut self) -> u64 {
        self.turn += 1;
        self.turn
    }
    /// The realm of a new worker gets a line of its own.
    pub fn add_worker(&mut self, r: RealmId) {
        let line = Line {
            before: self.next,
            ..Line::default()
        };
        self.workers.push((r, line));
    }
    /// How many timers there were before the scripts of a realm began.
    fn before(&self, r: RealmId) -> u32 {
        let line = self.workers.iter().find(|w| w.0 == r);
        line.map_or(0, |l| l.1.before)
    }
    /// The number of a timer as the scripts of a realm know it.
    fn shown(&self, r: RealmId, id: u32) -> Value {
        Value::from_u32(id.wrapping_sub(self.before(r)))
    }
    /// Whether a worker has something to do now.
    pub fn is_due(&self, worker: RealmId) -> bool {
        let line = self.workers.iter().find(|w| w.0 == worker);
        line.is_some_and(|l| l.1.is_due(self.now()))
    }
    /// Whether anything waits for a worker, now or later.
    pub fn is_awaited(&self, worker: RealmId) -> bool {
        let line = self.workers.iter().find(|w| w.0 == worker);
        line.is_some_and(|l| !l.1.ready.is_empty() || !l.1.timers.is_empty())
    }
    pub fn trace(&self, m: &mut Marker) {
        self.lines().for_each(|l| l.trace(m));
        let frames = self.frames.iter().chain(&self.drawing);
        for f in frames.chain(&self.idle).chain(&self.resting) {
            m.value(f.1);
        }
    }
    /// Marks only what waits for a worker.
    pub fn trace_worker(&self, r: RealmId, m: &mut Marker) {
        let own = self.workers.iter().filter(|w| w.0 == r);
        own.for_each(|w| w.1.trace(m));
    }
    /// Drops all that waits for a window that is gone.
    pub fn forget(&mut self, r: RealmId) {
        let places = &mut self.timer_places;
        if let Some(at) = self.workers.iter().position(|w| w.0 == r) {
            let (_, line) = self.workers.swap_remove(at);
            for t in line.timers.values() {
                places.remove(&t.id);
            }
            return;
        }
        let line = &mut self.page;
        line.ready.retain(|t| t.3 != r);
        line.round = line.round.min(line.ready.len());
        line.timers.retain(|_, t| {
            if t.realm == r {
                places.remove(&t.id);
            }
            t.realm != r
        });
        self.frames.retain(|f| f.2 != r);
        self.drawing.retain(|f| f.2 != r);
        self.idle.retain(|f| f.2 != r);
        self.resting.retain(|f| f.2 != r);
    }
    pub fn now(&self) -> Instant {
        kobo_js::clock::now() + self.ahead
    }
    /// Moves the page's clock forward instead of waiting, for tests that would
    /// otherwise sit out their own time limits.
    pub fn skip_to(&mut self, t: Instant) {
        self.ahead += t.saturating_duration_since(self.now());
        self.skipped.set(self.ahead);
    }
    pub fn ahead(&self) -> Duration {
        self.ahead
    }
    pub fn has_ready(&self) -> bool {
        !self.page.ready.is_empty()
    }
    pub fn wants_frame(&self) -> bool {
        self.draw || !self.frames.is_empty()
    }
    /// Asks for a frame though no script has.
    pub fn draw(&mut self) {
        self.draw = true;
    }
    /// From when on a callback for idle moments may be run, given what time it
    /// is. Whoever compares the answer with the time has to do so with the same
    /// one: a clock that is read twice has gone on in between, and nothing
    /// would ever be due.
    pub fn next_idle(&self, now: Instant) -> Option<Instant> {
        if self.resting.is_empty() && self.idle.is_empty() {
            return None;
        }
        let waits = self.rest_ends.filter(|_| self.resting.is_empty());
        Some(waits.map_or(now, |t| t.max(now)))
    }
    /// Whether a timer is still to come.
    pub fn is_set(&self, id: u32) -> bool {
        self.timer_places.contains_key(&id)
    }
    /// When the next timer of the page is due.
    pub fn next_timer(&self) -> Option<Instant> {
        self.page.next()
    }
    /// When the next one of a worker is.
    pub fn next_of(&self, worker: RealmId) -> Option<Instant> {
        let line = self.workers.iter().find(|w| w.0 == worker);
        line.and_then(|l| l.1.next())
    }
    /// Puts something in the line of a realm. The page has to be told of what
    /// that weighs.
    pub fn add(&mut self, r: RealmId, run: Run, v: Value) {
        self.turn += 1;
        let turn = self.turn;
        self.line(r).ready.push_back((run, v, turn, r));
    }
}

/// Runs this after the script that is running now, in turn.
pub fn queue(vm: &mut Vm, run: Run, v: Value) {
    let r = page(vm).realm;
    queue_in(vm, r, run, v);
}
/// The same as a task of the window or worker that an object is from.
pub fn queue_for(vm: &mut Vm, o: Obj, run: Run, v: Value) {
    let r = vm.realm_of(o);
    queue_in(vm, r, run, v);
}
pub fn queue_in(vm: &mut Vm, r: RealmId, run: Run, v: Value) {
    let p = page(vm);
    if !crate::frame::is_live(p, r) {
        return;
    }
    p.charge(crate::budget::TASK);
    if !crate::workers::holds_back(p, r, run, v) {
        p.tasks.add(r, run, v);
    }
}
/// Runs this as soon as the script is done, before any task.
pub fn microtask(vm: &mut Vm, run: fn(&mut Vm, Value) -> Res<()>, v: Value) {
    let name = vm.intern("");
    let f = vm.new_native(name, 0, |vm, c| {
        let at = c.arg(vm, 0).as_num().unwrap_or(0.0) as usize;
        let run = page(vm).tasks.native[at];
        let v = c.arg(vm, 1);
        run(vm, v)?;
        Ok(Value::UNDEFINED)
    });
    let known = &mut page(vm).tasks.native;
    let at = known
        .iter()
        .position(|&f| std::ptr::fn_addr_eq(f, run))
        .unwrap_or_else(|| {
            known.push(run);
            known.len() - 1
        });
    vm.enqueue(f.into(), vec![Value::from_usize(at), v]);
}
/// Runs a function of a script like a timer, with the time it is then.
pub fn frame_of_worker(vm: &mut Vm, c: &Call) -> Res<Value> {
    let v = c.arg(vm, 0);
    let code = crate::conv::callback(vm, v)?;
    let ms = page(vm).options.frame.as_secs_f64() * 1e3;
    let time = page(vm).time() + ms;
    let what = What::Script {
        code,
        args: vec![Value::num(time)],
        every: None,
        base: None,
        by: 0,
    };
    let id = set_timer(vm, ms, what);
    let p = page(vm);
    Ok(p.tasks.shown(p.realm, id))
}
/// Runs this after so many milliseconds.
pub fn after(vm: &mut Vm, ms: f64, run: Run, v: Value) -> u32 {
    set_timer(vm, ms, What::Native(run, v))
}
pub fn cancel(vm: &mut Vm, id: u32) {
    let tasks = &mut page(vm).tasks;
    if let Some(at) = tasks.timer_places.remove(&id) {
        let mut others = tasks.workers.iter_mut().map(|w| &mut w.1);
        if tasks.page.timers.remove(&at).is_none() {
            others.find_map(|l| l.timers.remove(&at));
        }
    }
}
fn set_timer(vm: &mut Vm, ms: f64, what: What) -> u32 {
    let p = page(vm);
    let live = crate::frame::is_live(p, p.realm);
    let (tasks, realm) = (&mut p.tasks, p.realm);
    tasks.next += 1;
    tasks.turn += 1;
    if !live {
        return tasks.next;
    }
    let nesting = tasks.nesting + 1;
    let ms = if nesting > 5 { ms.max(4.0) } else { ms };
    let at = tasks.now() + Duration::from_secs_f64(ms.clamp(0.0, 1e12) / 1e3);
    let at = (at, tasks.turn);
    let id = tasks.next;
    let timer = Timer {
        id,
        nesting,
        realm,
        what,
    };
    p.grown += crate::budget::TASK;
    tasks.line(realm).timers.insert(at, timer);
    tasks.timer_places.insert(id, at);
    id
}

/// How often in a row something may go on after its pauses before timers that
/// are due get their turn after all.
const GOES_ON: u32 = 200;

/// Takes the oldest task of the page and runs it. False when there was none.
pub fn run_ready(vm: &mut Vm) -> Res<bool> {
    ready_in(vm, MAIN)
}
/// Runs what is next in the line of a worker.
pub fn run_worker(vm: &mut Vm, worker: RealmId) -> Res<bool> {
    let ours = rest::takes(vm);
    let ready = rest::opened(vm, ours, |vm| ready_in(vm, worker))?;
    Ok(ready || rest::opened(vm, ours, |vm| run_timer_before(vm, worker, u64::MAX))?)
}
fn ready_in(vm: &mut Vm, whose: RealmId) -> Res<bool> {
    let ours = rest::takes(vm);
    let line = page(vm).tasks.line(whose);
    match line.round {
        0 => line.round = line.ready.len(),
        1 if line.let_on < GOES_ON
            && (line.ready.front()).is_some_and(|r| crate::scheduler::goes_on(r.0)) =>
        {
            line.let_on += 1;
        }
        1 => {
            line.round = 0;
            line.let_on = 0;
            let turn = line.ready.front().map_or(0, |r| r.2);
            if rest::opened(vm, ours, |vm| run_timer_before(vm, whose, turn))? {
                return Ok(true);
            }
        }
        _ => line.round -= 1,
    }
    let next = page(vm).tasks.line(whose).ready.pop_front();
    let Some((run, v, _, realm)) = next else {
        return Ok(false);
    };
    vm.root(v);
    page(vm).ran_in = realm;
    rest::offered(vm, ours, |vm| vm.in_realm(realm, |vm| run(vm, v)))?;
    Ok(true)
}
/// Even when loading needs to yield to a timer, an older ready task gets
/// its turn first. New tasks join the back, so they cannot keep an already
/// due timer waiting indefinitely.
pub fn run_timer_turn(vm: &mut Vm) -> Res<bool> {
    let tasks = &page(vm).tasks;
    let line = &tasks.page;
    let Some((&(at, turn), _)) = line.timers.first_key_value() else {
        return Ok(false);
    };
    if at > tasks.now() {
        return Ok(false);
    }
    if line.ready.front().is_some_and(|task| task.2 < turn) {
        return run_ready(vm);
    }
    run_timer(vm)
}

/// Runs the first timer of the page that is due. False when none is.
pub fn run_timer(vm: &mut Vm) -> Res<bool> {
    run_timer_before(vm, MAIN, u64::MAX)
}
/// The same, among those that were set before this turn.
fn run_timer_before(vm: &mut Vm, whose: RealmId, turn: u64) -> Res<bool> {
    let tasks = &mut page(vm).tasks;
    let now = tasks.now();
    let line = tasks.line(whose);
    let due = line
        .timers
        .keys()
        .take_while(|at| at.0 <= now)
        .find(|at| at.1 < turn)
        .copied();
    let Some(timer) = due.and_then(|at| line.timers.remove(&at)) else {
        return Ok(false);
    };
    tasks.timer_places.remove(&timer.id);
    page(vm).ran_in = timer.realm;
    vm.in_realm(timer.realm, |vm| run_one(vm, timer))?;
    Ok(true)
}
fn run_one(vm: &mut Vm, timer: Timer) -> Res<()> {
    let ours = rest::takes(vm);
    match timer.what {
        What::Native(run, v) => {
            vm.root(v);
            rest::offered(vm, ours, |vm| run(vm, v))
        }
        What::Script {
            code,
            args,
            every,
            base,
            by,
        } => {
            vm.root(code);
            args.iter().for_each(|&a| {
                vm.root(a);
            });
            tasks_nesting(vm, timer.nesting);
            // Put back first, so that the script can clear it from inside.
            if let Some(ms) = every {
                let id = set_timer(
                    vm,
                    ms,
                    What::Script {
                        code,
                        args: args.clone(),
                        every,
                        base: base.clone(),
                        by,
                    },
                );
                let tasks = &mut page(vm).tasks;
                tasks.next -= 1;
                if let Some(at) = tasks.timer_places.remove(&id) {
                    tasks.timer_places.insert(timer.id, at);
                    if let Some(t) = tasks.line(timer.realm).timers.get_mut(&at) {
                        t.id = timer.id;
                    }
                }
            }
            let name = match every {
                Some(_) => "TimerHandler:setInterval",
                None => "TimerHandler:setTimeout",
            };
            let first = script_enters(vm, || Caller::Callback(name, code));
            let run = |vm: &mut Vm| {
                if vm.is_callable(code) {
                    let run = |vm: &mut Vm| vm.call(code, vm.global_this, &args);
                    return rest::script(vm, ours, run);
                }
                let text = vm.to_text(code)?;
                let url = crate::handler::page_url(vm);
                let script = kobo_js::Script {
                    base: Some(base.as_deref().unwrap_or("")),
                    by,
                    ..kobo_js::Script::new(text, &url)
                };
                rest::script(vm, ours, |vm| vm.eval_part(script))
            };
            let r = rest::then(vm, ours, &[code], run, move |vm, r, kept| {
                tasks_nesting(vm, 0);
                let done = called(vm, kept[0], r);
                script_ends(vm, first);
                done
            });
            r.map(|_| ())
        }
    }
}
/// What comes after a function that a script gave the page to call: whatever it
/// has thrown is told, as nobody else will, to the window the function is of.
fn called(vm: &mut Vm, f: Value, r: Res<Value>) -> Res<Value> {
    let ours = rest::takes(vm);
    match r {
        Err(t) if t.is_stopped() => return Err(t),
        Err(t) => {
            let e = t.value();
            vm.root(e);
            let of = f.as_object().and_then(|f| vm.function_realm(f).ok());
            let of = of.filter(|&r| crate::frame::is_live(page(vm), r));
            let of = of.unwrap_or(vm.realm());
            vm.in_realm(of, |vm| crate::script::report(vm, e))?;
        }
        Ok(_) => {}
    }
    rest::nothing(rest::opened(vm, ours, crate::script::checkpoint))
}
fn tasks_nesting(vm: &mut Vm, n: u32) {
    page(vm).tasks.nesting = n;
}
/// Runs what waits for the next frame.
pub fn run_frame(vm: &mut Vm) -> Res<()> {
    let ours = rest::takes(vm);
    let draw = |vm: &mut Vm| rest::nothing(draw_frame(vm));
    let done = rest::then(vm, ours, &[], draw, |vm, done, _| {
        if done.is_err() {
            // What did not get its turn is part of the frame after this one.
            let tasks = &mut page(vm).tasks;
            let mut rest = Vec::from(std::mem::take(&mut tasks.drawing));
            rest.append(&mut tasks.frames);
            tasks.frames = rest;
            tasks.draw = true;
        }
        done
    });
    done.map(|_| ())
}
fn draw_frame(vm: &mut Vm) -> Res<()> {
    let ours = rest::takes(vm);
    let every = page(vm).options.frame;
    let tasks = &mut page(vm).tasks;
    // One that is a little late leaves the next where it would have been, or
    // there would be fewer in a second than were asked for.
    let now = tasks.now();
    let due = tasks.last_frame.map(|t| t + every);
    let is_near = |t: &Instant| *t <= now && now < *t + every;
    tasks.last_frame = Some(due.filter(is_near).unwrap_or(now));
    tasks.draw = false;
    crate::performance::draws(page(vm));
    // All of a frame happens at one time.
    let now = page(vm).time();
    page(vm).frame_time = Some(now);
    let done = make_frame(vm, ours, now);
    page(vm).frame_time = None;
    done
}
fn make_frame(vm: &mut Vm, ours: bool, now: f64) -> Res<()> {
    crate::frame::reveal::before_frame(vm)?;
    if page(vm).speculates {
        crate::speculation::before_frame(vm);
    }
    crate::ui::before_frame(vm)?;
    crate::animation::in_frame(vm)?;
    let mut all = std::mem::take(&mut page(vm).tasks.frames);
    // Those of a page that is not to be drawn yet wait for another frame.
    let mut held: Vec<(RealmId, bool)> = Vec::new();
    let mut waiting = Vec::new();
    all.retain(|f| {
        let r = f.2;
        let known = held.iter().find(|h| h.0 == r).map(|h| h.1);
        let holds = known.unwrap_or_else(|| {
            let holds = vm.in_realm(r, |vm| crate::held::holds(vm) || crate::passing::holds(vm));
            held.push((r, holds));
            holds
        });
        if holds {
            waiting.push(*f);
        }
        !holds
    });
    let tasks = &mut page(vm).tasks;
    tasks.frames = waiting;
    tasks.drawing = all.into();
    draw_on(vm, ours, now)
}
/// Runs the functions that are left of the frame.
fn draw_on(vm: &mut Vm, ours: bool, now: f64) -> Res<()> {
    while let Some((_, f, r)) = page(vm).tasks.drawing.pop_front() {
        vm.root(f);
        page(vm).ran_in = r;
        let run = |vm: &mut Vm| {
            vm.in_realm(r, |vm| {
                let now = crate::performance::own(page(vm), now);
                let first = script_enters(vm, || Caller::Callback("FrameRequestCallback", f));
                let done = call_back(vm, f, &[Value::num(now)]);
                script_ends(vm, first);
                done
            })
        };
        let done = rest::opened(vm, ours, run);
        if vm.is_parked() {
            rest::later(vm, &[], move |vm, done, _| {
                let ours = rest::takes(vm);
                done?;
                rest::nothing(draw_on(vm, ours, now))
            });
        }
        done?;
    }
    crate::passing::in_frame(vm)?;
    crate::performance::lays_out(page(vm));
    // While one view gives way to another nothing begins to move.
    if !crate::passing::holds_page(vm) {
        crate::css::motion::in_frame(vm);
    }
    crate::layout::in_frame(vm, now)?;
    crate::driven::in_frame(vm, true)?;
    crate::boxes::look_at_scrolling(vm);
    crate::performance::drew(vm);
    crate::ui::after_frame(vm)
}
pub fn run_idle(vm: &mut Vm) -> Res<bool> {
    let ours = rest::takes(vm);
    let p = page(vm);
    let now = p.tasks.now();
    if p.tasks.next_idle(now).is_none_or(|t| t > now) {
        return Ok(false);
    }
    if p.tasks.rest_ends.is_none_or(|t| t <= now) {
        let end = rest_until(p, now + REST);
        p.tasks.rest_ends = Some(end);
        let new = std::mem::take(&mut p.tasks.idle);
        p.tasks.resting.extend(new);
    }
    let Some((_, f, r)) = p.tasks.resting.pop_front() else {
        return Ok(false);
    };
    vm.root(f);
    page(vm).ran_in = r;
    let run = |vm: &mut Vm| vm.in_realm(r, |vm| call_idle(vm, f, false));
    rest::opened(vm, ours, run)?;
    Ok(true)
}

/// How long an idle period is at most. Whatever a reader does then is answered
/// soon enough.
const REST: Duration = Duration::from_millis(50);
/// What was asked for meanwhile cuts such a period short.
fn rest_until(p: &Page, end: Instant) -> Instant {
    let tasks = &p.tasks;
    let frame = tasks.wants_frame();
    let frame = frame.then(|| tasks.last_frame.unwrap_or(tasks.now()) + p.options.frame);
    let all = [Some(end), frame, tasks.next_timer()];
    all.into_iter().flatten().min().unwrap_or(end)
}
/// What a callback for idle moments is told.
struct Deadline {
    end: Instant,
    timed_out: bool,
}
impl HostData for Deadline {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, _: &mut Marker) {}
}
pub static IDLE_DEADLINE: Interface = Interface {
    name: "IdleDeadline",
    attrs: &[ro("didTimeout", |vm, c| {
        Ok(Value::bool(deadline(vm, c)?.1))
    })],
    methods: &[op("timeRemaining", 0, |vm, c| {
        let (end, timed_out) = deadline(vm, c)?;
        if timed_out {
            return Ok(Value::int(0));
        }
        let p = page(vm);
        let left = rest_until(p, end).saturating_duration_since(p.tasks.now());
        Ok(Value::num(left.as_secs_f64() * 1e3))
    })],
    ..INTERFACE
};
fn deadline(vm: &mut Vm, c: &Call) -> Res<(Instant, bool)> {
    match vm.host_data::<Deadline>(c.this) {
        Some(d) => Ok((d.end, d.timed_out)),
        None => crate::idl::illegal_this(vm),
    }
}
fn call_idle(vm: &mut Vm, f: Value, timed_out: bool) -> Res<()> {
    let tasks = &page(vm).tasks;
    let end = tasks.rest_ends.unwrap_or(tasks.now());
    let proto = crate::idl::install(vm, &IDLE_DEADLINE);
    let data = Deadline { end, timed_out };
    let d = vm.new_with(proto, Kind::host(data));
    vm.root(d.into());
    let first = script_enters(vm, || Caller::Callback("IdleRequestCallback", f));
    let done = crate::scheduler::at_rest(vm, |vm| call_back(vm, f, &[d.into()]));
    script_ends(vm, first);
    done
}
/// An idle moment did not come in the time its caller gave.
fn idle_overdue(vm: &mut Vm, id: Value) -> Res<()> {
    let id = vm.to_uint32(id)?;
    let tasks = &mut page(vm).tasks;
    let of = |f: &(u32, Value, RealmId)| f.0 == id;
    let f = match tasks.idle.iter().position(of) {
        Some(i) => Some(tasks.idle.remove(i)),
        None => {
            let i = tasks.resting.iter().position(of);
            i.and_then(|i| tasks.resting.remove(i))
        }
    };
    f.map_or(Ok(()), |f| call_idle(vm, f.1, true))
}
/// Calls a script's function and reports what it throws, as nobody else will.
pub fn call_back(vm: &mut Vm, f: Value, args: &[Value]) -> Res<()> {
    let ours = rest::takes(vm);
    vm.root(f);
    let call = |vm: &mut Vm| vm.call(f, vm.global_this, args);
    let run = |vm: &mut Vm| rest::script(vm, ours, call);
    let done = rest::then(vm, ours, &[f], run, |vm, r, kept| called(vm, kept[0], r));
    done.map(|_| ())
}

// ---- What the window offers ----

pub static METHODS: &[Method] = &[
    op("setTimeout", 1, set_timeout).with(0),
    op("setInterval", 1, set_timeout).with(1),
    op("clearTimeout", 0, clear_timeout),
    op("clearInterval", 0, clear_timeout),
    op("queueMicrotask", 1, queue_microtask),
];
/// Those that a worker does not have.
pub static OF_WINDOW: &[Method] = &[
    op("requestAnimationFrame", 1, request_frame).with(0),
    op("cancelAnimationFrame", 1, cancel_frame).with(0),
    op("requestIdleCallback", 1, request_frame).with(1),
    op("cancelIdleCallback", 1, cancel_frame).with(1),
];

fn set_timeout(vm: &mut Vm, c: &Call) -> Res<Value> {
    need(vm, c, 1)?;
    let mut code = c.arg(vm, 0);
    if !vm.is_callable(code) {
        let whose = match crate::workers::is_worker(vm) {
            true => "WorkerGlobalScope",
            false => "Window",
        };
        let name = ["setTimeout", "setInterval"][c.data as usize];
        let (sink, of) = (format!("{whose} {name}"), vm.global.into());
        let text = crate::trusted::comply_as(vm, of, code, trusted::Kind::Script, &sink)?;
        if !crate::csp::may_make(vm, &text.to_str()) {
            return Ok(Value::from_u32(0));
        }
        code = conv::value(vm, &text);
        vm.root(code);
    }
    let ms = c.arg(vm, 1);
    let ms = f64::from(vm.to_int32(ms)?.max(0));
    let args = c.args_from(vm, 2);
    let every = (c.data == 1).then_some(ms);
    let base = (!vm.is_callable(code))
        .then(|| vm.running_script())
        .flatten();
    let by = vm.running_by();
    let id = set_timer(
        vm,
        ms,
        What::Script {
            code,
            args,
            every,
            base,
            by,
        },
    );
    let p = page(vm);
    Ok(p.tasks.shown(p.realm, id))
}
pub fn clear_timeout(vm: &mut Vm, c: &Call) -> Res<Value> {
    let id = c.arg(vm, 0);
    let id = vm.to_uint32(id)?;
    // Only what a script set: the page's own timers are not its to clear.
    let realm = page(vm).realm;
    let tasks = &mut page(vm).tasks;
    let id = id.wrapping_add(tasks.before(realm));
    let at = tasks.timer_places.get(&id).copied();
    let timer = at.and_then(|at| tasks.line(realm).timers.get(&at));
    if timer.is_some_and(|t| matches!(t.what, What::Script { .. })) {
        cancel(vm, id);
    }
    Ok(Value::UNDEFINED)
}
fn request_frame(vm: &mut Vm, c: &Call) -> Res<Value> {
    need(vm, c, 1)?;
    let f = c.arg(vm, 0);
    let f = conv::callback(vm, f)?;
    let realm = vm.realm();
    if c.data == 0 {
        page(vm).charge(crate::budget::TASK);
        let tasks = &mut page(vm).tasks;
        tasks.frame += 1;
        tasks.frames.push((tasks.frame, f, realm));
        return Ok(Value::from_u32(tasks.frame));
    }
    let options = c.arg(vm, 1);
    let limit = conv::member(vm, options, "timeout")?;
    let limit = limit.map(|v| vm.to_uint32(v)).transpose()?;
    page(vm).charge(crate::budget::TASK);
    let tasks = &mut page(vm).tasks;
    tasks.handle += 1;
    let id = tasks.handle;
    tasks.idle.push((id, f, realm));
    if let Some(ms) = limit.filter(|&ms| ms > 0) {
        after(vm, f64::from(ms), idle_overdue, Value::from_u32(id));
    }
    Ok(Value::from_u32(id))
}
fn cancel_frame(vm: &mut Vm, c: &Call) -> Res<Value> {
    need(vm, c, 1)?;
    let id = c.arg(vm, 0);
    let id = vm.to_uint32(id)?;
    let tasks = &mut page(vm).tasks;
    if c.data == 0 {
        tasks.frames.retain(|f| f.0 != id);
        tasks.drawing.retain(|f| f.0 != id);
    } else {
        tasks.idle.retain(|f| f.0 != id);
        tasks.resting.retain(|f| f.0 != id);
    }
    Ok(Value::UNDEFINED)
}
fn queue_microtask(vm: &mut Vm, c: &Call) -> Res<Value> {
    need(vm, c, 1)?;
    let f = c.arg(vm, 0);
    let f = conv::callback(vm, f)?;
    let run = |vm: &mut Vm, args: &[Value]| {
        let ours = vm.lets_park();
        rest::opened(vm, ours, |vm| call_back(vm, args[0], &[]))
    };
    vm.enqueue_host(run, vec![f], true);
    Ok(Value::UNDEFINED)
}
