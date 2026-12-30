//! Sound that is heard while the page is open.
//!
//! Nothing here waits for a device. The program around the page asks for so
//! many frames, and they are made then. The time of a context is what was asked
//! for so far. While nothing is to be heard nobody asks, and time goes by the
//! page's clock.

use super::block::{Block, Fit};
use super::graph::{NoScripts, Notice};
use super::resample::Stream;
use super::{audio, buffer, ctx, node, State};
use crate::event::{self, Target, QUIET};
use crate::page::page;
use crate::task;
use kobo_js::{Marker, Obj, Res, Value, Vm};
use std::rc::Rc;
use std::time::Duration;

/// What the program around the page has for sound.
#[derive(Clone, Copy, Debug)]
pub struct Means {
    /// The frames of a second, which contexts have that do not ask for others.
    pub rate: f64,
    pub channels: usize,
    /// How long it takes until something is heard, in seconds.
    pub delay: f64,
    /// Pages may make sound before anybody has touched them.
    pub free: bool,
}
/// The rate where the program has not said any.
const RATE: f64 = 48_000.0;

/// How long before something begins its context is awake already, in seconds,
/// so that it begins when it should.
const EARLY: f64 = 0.25;
/// How many nanoseconds of work, by what the parts of a graph are known to
/// take, may go into each millisecond of sound. More makes the context skip.
const WORK: u64 = 2_000_000;
/// So many milliseconds of sound may take longer than that.
const PATIENCE: u64 = 500;

/// What only concerns a context that is heard.
#[derive(Default)]
pub(super) struct Live {
    /// A script has suspended it.
    pub by_script: bool,
    /// Its graph may have something new in it.
    pub changed: bool,
    /// It has sources that hear other contexts, which may begin at any time.
    pub hears: bool,
    /// Since when, by the clock of its window, nothing has been heard. The
    /// context's frame is the one it had then.
    pub idle: Option<f64>,
    /// When something begins next.
    next: Option<u64>,
    /// For whoever wants it to run, and for whoever wants it to stop.
    pub wanted: Vec<Obj>,
    pub waits: Vec<Obj>,
    pub closing: Option<Obj>,
    /// What was made and not asked for yet, one frame after the other.
    left: Vec<f32>,
    /// How much of it has been taken.
    taken: usize,
    stream: Option<(f64, Stream)>,
    out: Block,
    /// How much more work it was than it may be.
    debt: u64,
    /// The frames that were skipped for that, and how many times.
    pub skipped: u64,
    pub skips: u32,
}
impl Live {
    pub fn trace(&self, m: &mut Marker) {
        let all = self.wanted.iter().chain(&self.waits).chain(&self.closing);
        all.for_each(|o| m.object(*o));
    }
    pub fn let_go(&mut self) {
        *self = Live::default();
    }
}

pub(crate) fn set_means(vm: &mut Vm, m: Means) {
    let is_free = m.free;
    audio(vm).means = Some(Means {
        rate: match buffer::RATES.contains(&m.rate) {
            true => m.rate,
            false => RATE,
        },
        channels: m.channels.clamp(1, super::block::MOST_CHANNELS),
        ..m
    });
    if is_free {
        start_all(vm, |_| true);
    }
}
pub(super) fn rate(vm: &mut Vm) -> f64 {
    audio(vm).means.map_or(RATE, |m| m.rate)
}
pub(super) fn channels(vm: &mut Vm) -> usize {
    audio(vm).means.map_or(2, |m| m.channels)
}
pub(super) fn delay(vm: &mut Vm) -> f64 {
    audio(vm).means.map_or(0.0, |m| m.delay)
}
/// Whether the running window may be heard. Nobody wants to be shouted at by a
/// page that they have only opened.
pub(super) fn may_start(vm: &mut Vm) -> bool {
    match audio(vm).means {
        Some(m) => m.free || crate::ui::activation(page(vm)).0,
        None => false,
    }
}
/// Somebody has touched the running window.
pub(crate) fn touched(vm: &mut Vm) {
    let r = vm.realm();
    if page(vm).part_ref::<super::Audio>().is_some() && audio(vm).means.is_some() {
        start_all(vm, |of| of == r);
    }
}
fn start_all(vm: &mut Vm, is_one: impl Fn(kobo_js::RealmId) -> bool) {
    let all = audio(vm).all.values().filter(|c| {
        let waits = c.state == State::Suspended && !c.live.by_script && !c.ended;
        waits && c.offline.is_none() && is_one(c.realm)
    });
    let all: Vec<_> = all.map(|c| (c.realm, c.object)).collect();
    for (r, o) in all {
        task::queue_in(vm, r, start, o.into());
    }
}

// ---- States ----

/// Changes the state of a context and has its window told.
pub(super) fn set_state(vm: &mut Vm, id: u32, state: State) -> Res<()> {
    let now = clock(vm, id)?;
    let c = ctx(vm, id)?;
    if c.state == state {
        return Ok(());
    }
    // Its time stands still where it is, or goes on from there.
    c.frame = c.now(now);
    if let Some(g) = &mut c.graph {
        g.frame = c.frame;
    }
    let is_live = c.offline.is_none();
    c.state = state;
    c.live.idle = (state == State::Running && is_live).then_some(now);
    c.live.changed = true;
    let (r, o) = (c.realm, c.object);
    task::queue_in(vm, r, |vm, o| tell(vm, o, "statechange"), o.into());
    Ok(())
}
/// Sends a simple event to something of ours.
pub(super) fn tell(vm: &mut Vm, o: Value, kind: &str) -> Res<()> {
    if let Some(o) = o.as_object() {
        event::fire(vm, Target::Obj(o), kind, QUIET)?;
    }
    Ok(())
}
/// The clock of the window that a context is of.
pub(super) fn clock(vm: &mut Vm, id: u32) -> Res<f64> {
    let r = ctx(vm, id)?.realm;
    Ok(vm.in_realm(r, crate::page::moment))
}
pub(super) fn start(vm: &mut Vm, o: Value) -> Res<()> {
    let id = super::context::id_of(vm, o)?;
    let c = ctx(vm, id)?;
    // One that was to run and then to stop does the one after the other.
    // Told to close, it still does first what it was told before.
    if c.state == State::Closed || (c.live.by_script && c.live.wanted.is_empty()) {
        return Ok(());
    }
    for p in std::mem::take(&mut c.live.wanted) {
        vm.resolve_promise(p, Value::UNDEFINED);
    }
    set_state(vm, id, State::Running)
}
pub(super) fn suspend(vm: &mut Vm, o: Value) -> Res<()> {
    let id = super::context::id_of(vm, o)?;
    let c = ctx(vm, id)?;
    let (all, stays) = (std::mem::take(&mut c.live.waits), c.live.by_script);
    let is_over = c.state == State::Closed;
    for p in all {
        vm.resolve_promise(p, Value::UNDEFINED);
    }
    if stays && !is_over {
        set_state(vm, id, State::Suspended)?;
    }
    Ok(())
}
pub(super) fn close(vm: &mut Vm, o: Value) -> Res<()> {
    let id = super::context::id_of(vm, o)?;
    if let Some(p) = ctx(vm, id)?.live.closing.take() {
        vm.resolve_promise(p, Value::UNDEFINED);
    }
    set_state(vm, id, State::Closed)?;
    // Whatever it had in the middle of it is not needed any more.
    ctx(vm, id)?.live.let_go();
    Ok(())
}

// ---- Making sound ----

/// The contexts that run.
fn running(vm: &mut Vm) -> Vec<u32> {
    if page(vm).part_ref::<super::Audio>().is_none() {
        return Vec::new();
    }
    let all = audio(vm).all.iter().filter(|(_, c)| {
        c.state == State::Running && c.offline.is_none() && !c.ended && c.graph.is_some()
    });
    let mut all: Vec<u32> = all.map(|(id, _)| *id).collect();
    all.sort_unstable();
    all
}
/// Whether something is heard of a context now, or will be in a moment.
fn is_on(vm: &mut Vm, id: u32) -> Res<bool> {
    let now = clock(vm, id)?;
    let c = ctx(vm, id)?;
    let frame = c.now(now);
    let early = (EARLY * c.rate) as u64;
    let is_due = c.live.next.is_some_and(|f| f <= frame + early);
    let may_begin = c.live.idle.is_some() && (is_due || c.live.hears);
    if !c.live.changed && !may_begin {
        return Ok(c.live.idle.is_none());
    }
    c.live.changed = false;
    let Some(g) = &mut c.graph else {
        return Ok(false);
    };
    if let Some(since) = &mut c.live.idle {
        // What is over of a block stays with the clock.
        *since += (frame - c.frame) as f64 / c.rate * 1000.0;
    }
    (c.frame, g.frame) = (frame, frame);
    c.live.next = g.wakes();
    let is_awake = g.is_awake() || c.live.next.is_some_and(|f| f <= frame + early);
    if is_awake {
        c.live.idle = None;
    } else if c.live.idle.is_none() {
        c.live.idle = Some(now);
    }
    Ok(is_awake)
}
/// Whether the page is to be asked for sound.
pub(crate) fn plays(vm: &mut Vm) -> bool {
    let all = running(vm);
    all.into_iter().any(|id| is_on(vm, id).unwrap_or(false))
}
/// How long it is until something begins that a script has planned. While
/// something is heard already whoever plays it asks often enough.
pub(crate) fn wakes(vm: &mut Vm) -> Option<Duration> {
    let mut first: Option<f64> = None;
    for id in running(vm) {
        if is_on(vm, id).unwrap_or(false) {
            continue;
        }
        let (Ok(now), Ok(c)) = (clock(vm, id), ctx(vm, id)) else {
            continue;
        };
        if let Some(next) = c.live.next {
            let left = next.saturating_sub(c.now(now)) as f64 / c.rate - EARLY;
            first = Some(first.map_or(left, |f| f.min(left)));
        }
    }
    // What is a century away need not be planned.
    first.map(|s| Duration::from_secs_f64(s.clamp(0.0, 1e9)))
}
/// Fills `out` with what is heard next, one frame after the other. False when
/// there is nothing more to be heard.
pub(crate) fn pull(vm: &mut Vm, rate: f64, channels: usize, out: &mut [f32]) -> Res<bool> {
    out.fill(0.0);
    let is_sound = buffer::RATES.contains(&rate) && channels > 0;
    let all = running(vm);
    if all.is_empty() || !is_sound {
        return Ok(false);
    }
    super::tidy(vm);
    for id in all {
        if is_on(vm, id)? {
            add(vm, id, rate, channels, out)?;
        }
    }
    Ok(plays(vm))
}
fn add(vm: &mut Vm, id: u32, rate: f64, channels: usize, out: &mut [f32]) -> Res<()> {
    let own = ctx(vm, id)?.rate;
    for part in out.chunks_mut(channels * 1024) {
        let frames = part.len() / channels;
        let need = match own == rate {
            true => frames,
            false => (frames as f64 * own / rate) as usize + 5,
        };
        while there(vm, id, channels)? < need {
            if !is_on(vm, id)? {
                break;
            }
            block(vm, id, channels)?;
        }
        let live = &mut ctx(vm, id)?.live;
        let left = live.left.get(live.taken..).unwrap_or(&[]);
        if own == rate {
            part.iter_mut().zip(left).for_each(|(o, v)| *o += v);
            live.taken += part.len().min(left.len());
        } else {
            let known = live.stream.take().filter(|s| s.0 == rate);
            let mut s = known.unwrap_or_else(|| (rate, Stream::new(own, rate, channels)));
            let mut all = left.iter();
            for frame in part.chunks_exact_mut(channels) {
                s.1.add_frame(frame, |_| all.next().copied().unwrap_or(0.0));
            }
            live.taken = live.left.len() - all.len();
            live.stream = Some(s);
        }
        // The rest is a few frames, which make room at the front.
        live.left.drain(..live.taken);
        live.taken = 0;
    }
    Ok(())
}
fn there(vm: &mut Vm, id: u32, channels: usize) -> Res<usize> {
    let live = &ctx(vm, id)?.live;
    Ok((live.left.len() - live.taken) / channels)
}
/// Makes one block of a context that is heard.
fn block(vm: &mut Vm, id: u32, channels: usize) -> Res<()> {
    let c = ctx(vm, id)?;
    let long = (c.block as f64 / c.rate * 1000.0 * WORK as f64) as u64;
    if c.live.debt > WORK * PATIENCE {
        // It is too much for any device. Its time goes on without a sound.
        c.live.debt = c.live.debt.saturating_sub(long);
        c.live.skipped += c.block as u64;
        c.live.skips += 1;
        c.frame += c.block as u64;
        if let Some(g) = &mut c.graph {
            g.frame = c.frame;
        }
        let new = c.live.left.len() + c.block * channels;
        c.live.left.resize(new, 0.0);
        return Ok(());
    }
    let work = render(vm, id)?;
    let is_silent = super::context::is_silent(vm, id);
    let c = ctx(vm, id)?;
    c.live.debt = (c.live.debt + work).saturating_sub(long);
    let mut out = std::mem::take(&mut c.live.out);
    if out.frames() != c.block {
        out = Block::new(c.block);
    }
    out.be_silent(channels);
    let graph = c.graph.as_ref().filter(|_| !is_silent);
    if let Some(b) = graph.and_then(|g| g.heard()) {
        out.add(b, Fit::Speakers);
    }
    let all = &mut c.live.left;
    let from = all.len();
    all.resize(from + c.block * channels, 0.0);
    for (i, one) in out.channels().enumerate() {
        let to = all[from..].iter_mut().skip(i).step_by(channels);
        to.zip(one).for_each(|(t, v)| *t = *v);
    }
    c.live.out = out;
    let is_active = graph_is_active(c);
    if !is_active {
        c.live.changed = true;
    }
    Ok(())
}
fn graph_is_active(c: &super::Ctx) -> bool {
    c.graph.as_ref().is_some_and(|g| g.active)
}
/// Makes one block of any context, and does what comes of it. Gives how much
/// work that was.
pub(super) fn render(vm: &mut Vm, id: u32) -> Res<u64> {
    let room = super::room(page(vm));
    let c = ctx(vm, id)?;
    let has_scripts = c.scope.is_some();
    let Some(mut g) = c.graph.take() else {
        return Ok(u64::MAX);
    };
    (g.room, g.work) = (room, 0);
    let mut stopped = Ok(());
    let mut failed = Vec::new();
    if has_scripts {
        let mut host = super::worklet::Turn::new(vm, id);
        g.render(&mut host);
        (stopped, failed) = host.end();
    } else {
        g.render(&mut NoScripts);
    }
    let (work, notices) = (g.work, std::mem::take(&mut g.notices));
    let c = ctx(vm, id)?;
    c.frame = g.frame;
    c.graph = Some(g);
    stopped?;
    if !failed.is_empty() {
        super::worklet::tell(vm, id, failed)?;
    }
    for n in notices {
        match n {
            Notice::Ended(n) => {
                let c = ctx(vm, id)?;
                if let Some(o) = c.objects.get(&n).copied() {
                    let r = c.realm;
                    task::queue_in(vm, r, |vm, o| tell(vm, o, "ended"), o.into());
                }
            }
            Notice::Piece(n) => piece(vm, id, n)?,
        }
    }
    Ok(work)
}
/// Has a script look at a piece of sound and make the one after the next.
fn piece(vm: &mut Vm, id: u32, n: u32) -> Res<()> {
    let c = ctx(vm, id)?;
    let (rate, frame, r) = (c.rate, c.frame, c.realm);
    let Some(o) = c.objects.get(&n).copied() else {
        return Ok(());
    };
    if !event::is_heard_at(vm, o, "audioprocess") {
        return Ok(());
    }
    let mark = vm.mark();
    vm.root(o.into());
    let done = vm.in_realm(r, |vm| {
        let Some((size, outs, input)) = node::take_piece(vm, id, n)? else {
            return Ok(());
        };
        let input: Vec<Rc<[f32]>> = input.into_iter().map(Rc::from).collect();
        let input = buffer::of(vm, rate, size, input);
        let output = buffer::create(vm, outs.max(1) as u32, size as u32, rate)?;
        let fields = [
            (
                "playbackTime",
                Value::num((frame + size as u64) as f64 / rate),
            ),
            ("inputBuffer", input.into()),
            ("outputBuffer", output),
        ];
        let e = event::trusted(
            vm,
            &super::events::PROCESSING,
            "audioprocess",
            QUIET,
            &fields,
        );
        event::dispatch(vm, Target::Obj(o), e)?;
        crate::script::checkpoint(vm)?;
        if let Some(s) = buffer::acquire(vm, output)? {
            node::give_piece(vm, id, n, s.channels.iter().map(|c| c.to_vec()).collect())?;
        }
        Ok(())
    });
    vm.release(mark);
    done
}
