//! A page with the time it has on the reader.
//!
//! The reader is some twenty-five times slower than the machine this runs on,
//! while the clock goes by there as it does here. What a page does by the clock
//! (its timers, its limits, frames, and scripts that stop to look what time it
//! is) therefore comes much more often there between two pieces of work. Here
//! the page's clock goes on by as much as the reader would have taken for what
//! this processor has just done. The page is driven as Browse does it.

use crate::site::{self, Seen};
use crate::Settings;
use kobo_js::clock;
use kobo_js::watch::Pulse;
use kobo_page::live::{LivePage, Status};
use nix::time::{clock_gettime, ClockId};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

/// How many times slower the reader is.
static TIMES: AtomicU32 = AtomicU32::new(25);
/// What was slept through, in microseconds.
static SLEPT: AtomicU64 = AtomicU64::new(0);

/// Processor time of this program so far.
fn worked() -> Duration {
    clock_gettime(ClockId::CLOCK_PROCESS_CPUTIME_ID).map_or(Duration::ZERO, Duration::from)
}
fn there() -> Instant {
    static BEGAN: OnceLock<Instant> = OnceLock::new();
    let more = TIMES.load(Ordering::Relaxed) - 1;
    let slept = Duration::from_micros(SLEPT.load(Ordering::Relaxed));
    let _ = BEGAN.get_or_init(Instant::now);
    Instant::now() + worked() * more + slept
}
fn sleep(time: Duration) {
    SLEPT.fetch_add(time.as_micros() as u64, Ordering::Relaxed);
}

pub fn pace(s: &Settings) {
    if let Some(times) = s.paths.first().and_then(|t| t.parse().ok()) {
        TIMES.store(times, Ordering::Relaxed);
    }
    clock::replace(there);
    site::PACED.store(true, Ordering::Relaxed);
    let address = s.paths.get(1).map_or("", String::as_str);
    if let Err(why) = site::load(s, address, 724, true) {
        eprintln!("refused: {why}");
        std::process::exit(1);
    }
}

// As Browse has them.
const SLICE: Duration = Duration::from_millis(120);
const SKIPPED: Duration = Duration::from_secs(5);
const PATIENCE: Duration = Duration::from_secs(25);
const UNASKED: Duration = Duration::from_secs(5);
const LATER: Duration = Duration::from_secs(15);
const HOLDS: Duration = Duration::from_secs(3);
/// How long the page may take at a time, unless somebody said it.
pub fn slice() -> Option<Duration> {
    site::PACED.load(Ordering::Relaxed).then_some(SLICE)
}
/// When somebody taps the page the next time, in microseconds since the start.
/// With `TAPS` they do so again and again, soon after each answer.
static TAP: AtomicU64 = AtomicU64::new(u64::MAX);
static START: OnceLock<Instant> = OnceLock::new();
fn tap_at() -> Option<Instant> {
    let at = TAP.load(Ordering::Relaxed);
    let start = START.get()?;
    (at != u64::MAX).then(|| *start + Duration::from_micros(at))
}
/// What the page is told by whoever has it run: that somebody wants it.
pub fn pulse() -> Option<Pulse> {
    std::env::var_os("TAPS")?;
    START.get_or_init(clock::now);
    TAP.store(0, Ordering::Relaxed);
    pulse_now()
}
fn pulse_now() -> Option<Pulse> {
    START.get()?;
    Some(Rc::new(|| tap_at().is_some_and(|t| clock::now() >= t)))
}
/// How long a tap waits before anybody could have a look at it.
#[derive(Default)]
struct Taps {
    waits: Vec<(Duration, String)>,
    seed: u64,
}
impl Taps {
    /// The page has done something and can be asked again.
    fn answer(&mut self, from: Instant, kind: &str, more: &str) {
        let (Some(at), Some(start), now) = (tap_at(), START.get(), clock::now()) else {
            return;
        };
        // Whoever only waits for something has a look at once.
        let at = at.max(from);
        if now < at {
            return;
        }
        let since = (at - *start).as_secs_f64();
        self.waits
            .push((now - at, format!("{kind} {more} at {since:.1} s")));
        self.seed = (self.seed + 1) * 48_271 % 2_147_483_647;
        let next = now - *start + Duration::from_millis(50 + self.seed % 500);
        TAP.store(next.as_micros() as u64, Ordering::Relaxed);
    }
    fn tell(&mut self) {
        self.waits.sort_by(|a, b| b.0.cmp(&a.0));
        println!("{} taps, those that waited the longest:", self.waits.len());
        for (took, kind) in self.waits.iter().take(8) {
            println!("  {:.2} s: {kind}", took.as_secs_f64());
        }
    }
}
/// Nobody looks at a page for longer without doing anything.
const ENOUGH: Duration = Duration::from_secs(900);
/// Steps that take longer there are told one by one.
const LONG: Duration = Duration::from_secs(4);
/// Or longer than so many seconds, when LIST says it.
static LIST: OnceLock<Duration> = OnceLock::new();
fn list() -> Duration {
    let said = std::env::var("LIST").ok().and_then(|s| s.parse().ok());
    said.map_or(LONG, Duration::from_secs_f64)
}

#[derive(Default)]
struct Count {
    times: u32,
    took: Duration,
    longest: Duration,
}
struct Run<'a> {
    p: &'a mut LivePage,
    began: Instant,
    kinds: HashMap<&'static str, Count>,
    /// The longest of all: how long, when, and what it was.
    longest: (Duration, f64, String),
    /// The tree and the time when the page was last shown.
    shown: (u64, Instant),
    slept: Duration,
    taps: Taps,
}
impl Run<'_> {
    fn note(&mut self, kind: &'static str, more: &str, from: Instant) {
        let took = clock::now() - from;
        self.taps.answer(from, kind, more);
        let c = self.kinds.entry(kind).or_default();
        c.times += 1;
        c.took += took;
        c.longest = c.longest.max(took);
        let at = (from - self.began).as_secs_f64();
        if took > self.longest.0 {
            self.longest = (took, at, format!("{kind} {more}"));
        }
        if took > *LIST.get_or_init(list) {
            println!("  at {at:.1} s: {kind}, {:.2} s {more}", took.as_secs_f64());
        }
    }
    fn show(&mut self) {
        // Whoever taps meanwhile has their answer first, and then it goes on.
        let mut is_there = false;
        while !is_there {
            let from = clock::now();
            is_there = match pulse_now() {
                Some(over) => {
                    let said = Rc::new(Cell::new(false));
                    let says = said.clone();
                    let ask = move || {
                        says.set(says.get() || over());
                        says.get()
                    };
                    self.p.scene_unless(Rc::new(ask)).is_some() || !said.get()
                }
                None => {
                    drop(self.p.scene());
                    true
                }
            };
            self.note("laid out to be shown", "", from);
        }
        let from = clock::now();
        drop(self.p.snapshot());
        self.note("copied to be shown", "", from);
        self.shown = (self.p.page().dom.version, clock::now());
    }
    fn has_changed(&mut self) -> bool {
        self.p.page().dom.version != self.shown.0 || self.p.pictures().0
    }
    fn wait(&mut self, until: Instant) {
        let time = until.saturating_duration_since(self.p.now());
        self.slept += time;
        sleep(time);
    }
}

pub fn run(p: &mut LivePage, text: &str, seen: &Rc<RefCell<Seen>>) {
    let began = clock::now();
    let mut r = Run {
        p,
        began,
        kinds: HashMap::new(),
        longest: (Duration::ZERO, 0.0, String::new()),
        shown: (0, began),
        slept: Duration::ZERO,
        taps: Taps::default(),
    };
    let since = |t: Instant| (t - began).as_secs_f64();
    r.p.read(text);
    r.p.end();
    r.note("read", "", began);
    let (mut first, mut rested) = (None, None);
    let mut told = 0;
    let mut after_stop = None;
    let end = loop {
        let from = clock::now();
        if from - began > ENOUGH {
            break "it never does";
        }
        let frame = r.p.page().tasks.last_frame;
        let scripts = r.p.page().scripts.count();
        seen.borrow_mut().heard = None;
        let status = r.p.step(Duration::ZERO);
        let heard = seen.borrow_mut().take_heard();
        let kind = match &heard {
            Some(_) => "an answer",
            None if r.p.page().tasks.last_frame != frame => "a frame",
            None if r.p.page().scripts.count() != scripts => "a script of the page",
            None => "a task, a timer or reading",
        };
        r.note(kind, heard.as_deref().unwrap_or(""), from);
        for line in r.p.page().console.iter().skip(told) {
            if line.contains("call stack") || line.contains("ended") || line.contains("stopped") {
                let line: String = line.chars().take(200).collect();
                println!("  at {:.0} s it says: {line}", since(clock::now()));
            }
        }
        let mut new = r.p.page().console[told..].iter();
        if new.any(|line| line.contains("scripts were stopped")) {
            after_stop = Some(seen.borrow().sent());
        }
        told = r.p.page().console.len();
        if first.is_none() {
            let from = clock::now();
            let is_there = r.p.first_screen();
            // Most of the time it only sees that nothing has changed.
            let is_look = clock::now() - from > Duration::from_millis(5);
            let kind = match (is_there, is_look) {
                (true, _) => "the look that found the first screen",
                (false, true) => "a look in vain",
                (false, false) => "asking for the first screen",
            };
            r.note(kind, "", from);
            if is_there {
                r.show();
                first = Some(clock::now());
                continue;
            }
        }
        let now = clock::now();
        let busy = r.p.page().wire.borrow().busy();
        let pause = if rested.is_none() { HOLDS } else { UNASKED };
        let rests = match status {
            Status::Busy => false,
            Status::Idle | Status::Stopped => true,
            _ => !busy,
        };
        let is_due = now - r.shown.1 > if rests { pause } else { LATER };
        let is_shown = first.is_some() || rested.is_some();
        if is_shown && status != Status::Busy && is_due && r.has_changed() {
            r.show();
        }
        if rested.is_none() && (rests && first.is_some() || now - began > PATIENCE) {
            r.show();
            rested = Some((clock::now(), rests));
        }
        match status {
            Status::Idle | Status::Stopped => break "it does nothing more",
            Status::Until(t) if !busy => {
                let tasks = &mut r.p.page().tasks;
                let to = tasks.ahead() + t.saturating_duration_since(tasks.now());
                if rested.is_none() && to < SKIPPED {
                    tasks.skip_to(t);
                } else if r.slept > PATIENCE * 4 {
                    break "only timers are left";
                } else {
                    r.wait(t);
                }
            }
            // The answers take as long here as they do there.
            Status::Until(_) | Status::Waiting => {
                let from = Instant::now();
                std::thread::sleep(Duration::from_millis(2));
                r.slept += from.elapsed();
            }
            Status::Busy => {}
        }
    };
    if r.has_changed() {
        r.show();
    }
    let or = |t: Option<Instant>| t.map_or("never".into(), |t| format!("{:.1} s", since(t)));
    let whole = since(clock::now());
    println!(
        "first screen after {}, shown whole after {} ({}), {end} after {whole:.0} s, of which {:.0} s were waited",
        or(first),
        or(rested.map(|r| r.0)),
        if rested.is_some_and(|r| r.1) { "at rest" } else { "out of patience" },
        r.slept.as_secs_f64()
    );
    if let Some(before) = after_stop {
        let all = seen.borrow().sent_after(before);
        println!("asked for after its scripts were stopped: {all}");
    }
    if !r.taps.waits.is_empty() {
        r.taps.tell();
    }
    let work = worked().as_secs_f64();
    let there = work * f64::from(TIMES.load(Ordering::Relaxed));
    let heap = r.p.vm.heap_bytes() >> 20;
    println!("processor {work:.2} s here, {there:.0} s there, heap {heap} MB");
    let (took, at, what) = &r.longest;
    let took = took.as_secs_f64();
    println!("longest step {took:.1} s, at {at:.0} s: {what}");
    let mut kinds: Vec<_> = r.kinds.iter().collect();
    kinds.sort_by_key(|k| std::cmp::Reverse(k.1.took));
    for (kind, c) in kinds {
        println!(
            "{:8.1} s, longest {:5.1} s, {:6} times: {kind}",
            c.took.as_secs_f64(),
            c.longest.as_secs_f64(),
            c.times
        );
    }
}
