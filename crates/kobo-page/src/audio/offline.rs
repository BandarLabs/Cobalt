//! Sound that is made as fast as it can be, into a buffer.

use super::graph::Graph;
use super::play::{self, set_state};
use super::{bad_state, buffer, ctx, State};
use crate::error::exception;
use crate::event::{self, Target, QUIET};
use crate::task;
use kobo_js::{Marker, Obj, Res, Value, Vm};
use std::collections::{BTreeMap, VecDeque};
use std::rc::Rc;

/// How many nanoseconds of work, by what the parts of a graph are known to
/// take, are done before the page has its turn again.
const WORK: u64 = 12_000_000;

/// A piece that a script waits for.
struct Job {
    promise: Obj,
    /// Its end, in whole blocks, and the frames of it that count.
    end: u64,
    len: usize,
}
pub(super) struct Offline {
    channels: usize,
    pub length: Option<u64>,
    jobs: VecDeque<Job>,
    /// The end of the last piece that was asked for.
    promised: u64,
    /// The frames at which it is to stop, and who waits for that.
    stops: BTreeMap<u64, Obj>,
    /// What was made of the piece that comes next.
    out: Vec<Vec<f32>>,
    /// There is a task for it in the page's line.
    queued: bool,
    /// It stands still until a script lets it go on.
    held: bool,
    started: bool,
    closing: Option<Obj>,
}
impl Offline {
    pub fn new(channels: usize, length: Option<u64>) -> Offline {
        Offline {
            channels,
            length,
            jobs: VecDeque::new(),
            promised: 0,
            stops: BTreeMap::new(),
            out: vec![Vec::new(); channels],
            queued: false,
            held: false,
            started: false,
            closing: None,
        }
    }
    pub fn trace(&self, m: &mut Marker) {
        let jobs = self.jobs.iter().map(|j| &j.promise);
        let all = jobs.chain(self.stops.values()).chain(&self.closing);
        all.for_each(|o| m.object(*o));
    }
    pub fn is_busy(&self) -> bool {
        !self.jobs.is_empty() || self.queued
    }
    pub fn weigh(&self) -> usize {
        // What it makes counts for its object, as the buffer will.
        self.jobs.len() * 64 + self.stops.len() * 64
    }
}
fn promise(vm: &mut Vm) -> Obj {
    let p = vm.new_promise();
    vm.root(p.into());
    p
}
/// The offline part of a context that has one.
fn of(vm: &mut Vm, id: u32) -> Res<&mut Offline> {
    if ctx(vm, id)?.offline.is_none() {
        return Err(bad_state(vm, "The context is not an offline one."));
    }
    Ok(ctx(vm, id)?.offline.as_mut().expect("looked for just now"))
}
pub(super) fn start(vm: &mut Vm, id: u32, frames: Option<u32>) -> Res<Value> {
    let c = ctx(vm, id)?;
    let block = c.block as u64;
    let o = of(vm, id)?;
    let (from, count) = (o.promised, o.channels);
    let most = o.length.map(|n| n.div_ceil(block) * block);
    let wanted = match (frames, most) {
        (Some(n), _) => u64::from(n.max(1)).div_ceil(block) * block,
        (None, Some(most)) => most - from,
        (None, None) => block,
    };
    let end = (from + wanted).min(most.unwrap_or(u64::MAX));
    if end == from {
        return Err(bad_state(vm, "All of it has been asked for already."));
    }
    let len = (end.min(o.length.unwrap_or(u64::MAX)) - from) as usize;
    vm.reserve(len.saturating_mul(count).saturating_mul(4))?;
    let p = promise(vm);
    let o = of(vm, id)?;
    o.promised = end;
    o.started = true;
    o.jobs.push_back(Job {
        promise: p,
        end,
        len,
    });
    let bytes: usize = o.jobs.iter().map(|j| j.len * count * 4).sum();
    let is_held = o.held;
    let object = ctx(vm, id)?.object;
    super::context::set_bytes(vm, object, bytes);
    if !is_held {
        set_state(vm, id, State::Running)?;
        go_on(vm, id)?;
    }
    Ok(p.into())
}
/// Has a task do the next part, unless there is one already.
fn go_on(vm: &mut Vm, id: u32) -> Res<()> {
    let o = of(vm, id)?;
    if std::mem::replace(&mut o.queued, true) {
        return Ok(());
    }
    let c = ctx(vm, id)?;
    let (r, object) = (c.realm, c.object);
    task::queue_in(vm, r, work, object.into());
    Ok(())
}
fn work(vm: &mut Vm, object: Value) -> Res<()> {
    let id = super::context::id_of(vm, object)?;
    of(vm, id)?.queued = false;
    super::tidy(vm);
    let mut done = 0;
    while done < WORK {
        let c = ctx(vm, id)?;
        let (is_over, frame) = (c.ended, c.frame);
        let o = of(vm, id)?;
        let Some(job) = o.jobs.front().filter(|_| !is_over && !o.held) else {
            return Ok(());
        };
        if frame >= job.end {
            return finish(vm, id);
        }
        if let Some(p) = o.stops.remove(&frame) {
            o.held = true;
            vm.resolve_promise(p, Value::UNDEFINED);
            return set_state(vm, id, State::Suspended);
        }
        // A block of silence is some work as well.
        done += play::render(vm, id)?.max(200);
        keep(vm, id)?;
    }
    go_on(vm, id)
}
/// Adds the last block to what is there.
fn keep(vm: &mut Vm, id: u32) -> Res<()> {
    let c = ctx(vm, id)?;
    let (Some(o), Some(g)) = (&mut c.offline, &c.graph) else {
        return Ok(());
    };
    let len = o.jobs.front().map_or(0, |j| j.len);
    let heard = Graph::heard(g);
    for (i, out) in o.out.iter_mut().enumerate() {
        let n = c.block.min(len.saturating_sub(out.len()));
        match heard.map(|b| b.channel(i)).filter(|c| c.len() >= n) {
            Some(new) => out.extend_from_slice(&new[..n]),
            None => out.resize(out.len() + n, 0.0),
        }
    }
    Ok(())
}
/// A piece is complete. Whoever waits for it hears of it in a task of its own,
/// after what has happened in it.
fn finish(vm: &mut Vm, id: u32) -> Res<()> {
    let o = of(vm, id)?;
    let count = o.channels;
    let all = std::mem::replace(&mut o.out, vec![Vec::new(); count]);
    let Some(job) = o.jobs.pop_front() else {
        return Ok(());
    };
    vm.root(job.promise.into());
    let is_last = of(vm, id)?.length.is_some_and(|n| job.end >= n);
    let c = ctx(vm, id)?;
    let (r, rate, object) = (c.realm, c.rate, c.object);
    super::context::set_bytes(vm, object, 0);
    vm.in_realm(r, |vm| {
        let all: Vec<Rc<[f32]>> = all.into_iter().map(Rc::from).collect();
        let b = buffer::of(vm, rate, job.len, all);
        let state = vec![
            object.into(),
            job.promise.into(),
            b.into(),
            Value::bool(is_last),
        ];
        let state = vm.new_array(state);
        task::queue(vm, hand_over, state.into());
    });
    if !is_last && !of(vm, id)?.jobs.is_empty() {
        go_on(vm, id)?;
    }
    Ok(())
}
fn hand_over(vm: &mut Vm, state: Value) -> Res<()> {
    let all = vm.collect(state)?;
    let &[object, p, b, is_last] = &all[..] else {
        return Ok(());
    };
    let Some(p) = p.as_object() else {
        return Ok(());
    };
    let id = super::context::id_of(vm, object)?;
    if ctx(vm, id)?.ended {
        let e = exception(vm, "AbortError", "The context was closed.");
        vm.reject_promise(p, e);
        return Ok(());
    }
    vm.resolve_promise(p, b);
    if !vm.truthy(is_last) || ctx(vm, id)?.ended {
        return Ok(());
    }
    ctx(vm, id)?.ended = true;
    let late = std::mem::take(&mut of(vm, id)?.stops);
    refuse(vm, late.into_values());
    set_state(vm, id, State::Closed)?;
    task::queue(vm, tell_complete, state);
    Ok(())
}
fn tell_complete(vm: &mut Vm, state: Value) -> Res<()> {
    let all = vm.collect(state)?;
    let (Some(o), Some(b)) = (all.first().and_then(|o| o.as_object()), all.get(2)) else {
        return Ok(());
    };
    let fields = [("renderedBuffer", *b)];
    let e = event::trusted(vm, &super::events::COMPLETION, "complete", QUIET, &fields);
    event::dispatch(vm, Target::Obj(o), e)?;
    Ok(())
}
fn refuse(vm: &mut Vm, all: impl Iterator<Item = Obj>) {
    for p in all {
        let e = exception(vm, "InvalidStateError", "The context has ended before.");
        vm.reject_promise(p, e);
    }
}
pub(super) fn suspend(vm: &mut Vm, id: u32, time: f64) -> Res<Value> {
    let c = ctx(vm, id)?;
    let block = c.block as f64;
    let blocks = time * c.rate / block;
    // Times that a script works out are a little off.
    let near = blocks.round();
    let blocks = match (blocks - near).abs() < 1e-6 {
        true => near,
        false => blocks.ceil(),
    };
    let frame = blocks * block;
    let is_past = time < 0.0 || frame < c.frame as f64;
    let o = of(vm, id)?;
    let is_late = o.length.is_some_and(|n| frame >= n as f64);
    let is_known = o.stops.contains_key(&(frame as u64));
    if is_past || is_late || is_known {
        let why = "It cannot stop there, or does so already.";
        return Err(bad_state(vm, why));
    }
    let p = promise(vm);
    of(vm, id)?.stops.insert(frame as u64, p);
    Ok(p.into())
}
pub(super) fn resume(vm: &mut Vm, id: u32) -> Res<Value> {
    if !of(vm, id)?.started {
        return Err(bad_state(vm, "It has not been started."));
    }
    of(vm, id)?.held = false;
    let p = promise(vm);
    vm.resolve_promise(p, Value::UNDEFINED);
    set_state(vm, id, State::Running)?;
    go_on(vm, id)?;
    Ok(p.into())
}
pub(super) fn close(vm: &mut Vm, id: u32) -> Res<Value> {
    let p = promise(vm);
    let c = ctx(vm, id)?;
    c.ended = true;
    let (r, object) = (c.realm, c.object);
    of(vm, id)?.closing = Some(p);
    task::queue_in(vm, r, end, object.into());
    Ok(p.into())
}
fn end(vm: &mut Vm, object: Value) -> Res<()> {
    let id = super::context::id_of(vm, object)?;
    let o = of(vm, id)?;
    let (jobs, stops) = (std::mem::take(&mut o.jobs), std::mem::take(&mut o.stops));
    let p = o.closing.take();
    o.out = Vec::new();
    for j in jobs {
        let e = exception(vm, "AbortError", "The context was closed.");
        vm.reject_promise(j.promise, e);
    }
    refuse(vm, stops.into_values());
    if let Some(p) = p {
        vm.resolve_promise(p, Value::UNDEFINED);
    }
    if let Some(o) = object.as_object() {
        super::context::set_bytes(vm, o, 0);
    }
    set_state(vm, id, State::Closed)
}
