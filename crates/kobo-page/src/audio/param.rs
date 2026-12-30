//! A number that changes over time: an `AudioParam` without its script side.
//!
//! What a page asks for is a list of events, each with a time. The value at any
//! moment follows from the last event before it and the next one after it, so
//! nothing has to be computed for the time in between, and a value that nobody
//! hears costs nothing.

use super::block::Block;
use super::graph::Edge;
use std::collections::VecDeque;

/// More events than this in one list are not taken.
pub const MOST_EVENTS: usize = 100_000;

/// What a kind of node says of one of its numbers.
#[derive(Clone, Copy, Debug)]
pub struct Spec {
    pub name: &'static str,
    pub default: f32,
    pub min: f32,
    pub max: f32,
    /// One value for each sample, and not one for each block.
    pub fine: bool,
    /// Scripts cannot change that.
    pub fixed: bool,
}

#[derive(Clone, Debug)]
pub enum What {
    Set(f32),
    Line(f32),
    Exp(f32),
    /// Goes towards a value, ever more slowly, by this time constant.
    Target(f32, f64),
    Curve {
        points: Vec<f32>,
        long: f64,
        /// Where it stops to move, if that is before its end.
        held: Option<f64>,
    },
}
impl What {
    fn is_ramp(&self) -> bool {
        matches!(self, What::Line(_) | What::Exp(_))
    }
}
#[derive(Clone, Debug)]
struct Event {
    time: f64,
    what: What,
    /// The value just before it, or where a ramp begins, and when.
    from: f64,
    since: f64,
}
/// Why an event is not taken.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Refused {
    /// It lies in a curve, or is a curve with something in it.
    Overlap,
    TooMany,
}

pub struct Param {
    pub spec: Spec,
    /// As in [`Spec`], but a script may have changed it.
    pub fine: bool,
    /// The outputs that add to it.
    pub from: Vec<Edge>,
    events: VecDeque<Event>,
    /// The value before the first event of the list.
    base: f64,
    /// What a script has written, and in which frame, until a block is made.
    written: Option<(f32, u64)>,
    /// The beginnings in the list are to be worked out again.
    stale: bool,
    /// One value, or one for each sample of the block.
    values: Vec<f32>,
    len: usize,
}

/// The first frame whose time is not before this one, to the last digit.
fn first_from(time: f64, rate: f64) -> u64 {
    let f = (time * rate).ceil();
    if f <= 0.0 {
        return u64::from(time > 0.0);
    }
    if f >= 9e15 {
        return u64::MAX;
    }
    match (f - 1.0) / rate >= time {
        true => f as u64 - 1,
        false if f / rate < time => f as u64 + 1,
        false => f as u64,
    }
}
/// The first frame that is not before a time.
pub fn frame_at(time: f64, rate: f64) -> u64 {
    let f = time * rate;
    if f <= 0.0 {
        return 0;
    }
    if f >= 9e15 {
        return u64::MAX;
    }
    // A time that was worked out from a frame is that frame again.
    let near = f.round();
    if (f - near).abs() < 1e-6 {
        near as u64
    } else {
        f.ceil() as u64
    }
}

impl Param {
    pub fn new(spec: Spec, frames: usize) -> Param {
        Param {
            spec,
            fine: spec.fine,
            from: Vec::new(),
            events: VecDeque::new(),
            base: f64::from(spec.default),
            written: None,
            stale: false,
            values: vec![spec.default; frames.max(1)],
            len: 1,
        }
    }
    pub fn weigh(&self) -> usize {
        let points = |e: &Event| match &e.what {
            What::Curve { points, .. } => points.len() * 4,
            _ => 0,
        };
        self.values.len() * 4 + self.events.iter().map(|e| 64 + points(e)).sum::<usize>()
    }
    /// The values of this block: one for each sample or a single one for all.
    pub fn values(&self) -> &[f32] {
        &self.values[..self.len]
    }
    /// The single value of a block, or the first.
    pub fn value(&self) -> f32 {
        self.values.first().copied().unwrap_or(0.0)
    }
    /// The one value, if it is the same for the whole block.
    pub fn constant(&self) -> Option<f32> {
        (self.len == 1).then(|| self.value())
    }
    /// The value of each sample.
    pub fn each(&self) -> Each<'_> {
        Each {
            values: self.values(),
            i: 0,
        }
    }

    /// The value a script reads. It is that of the beginning of the last block,
    /// unless a script has written one since.
    pub fn shown(&mut self, frame: u64, block: usize, rate: f64) -> f32 {
        if let Some((v, at)) = self.written {
            if at == frame {
                return v.clamp(self.spec.min, self.spec.max);
            }
        }
        let last = frame.saturating_sub(block as u64);
        (self.at(last as f64 / rate) as f32).clamp(self.spec.min, self.spec.max)
    }
    /// The value before anything is added to it and before its limits.
    pub fn at(&mut self, time: f64) -> f64 {
        self.settle();
        let i = self.events.partition_point(|e| e.time <= time);
        self.value_in(i, time)
    }
    /// The value at a time that `i` events are not after.
    fn value_in(&self, i: usize, time: f64) -> f64 {
        if let Some(next) = self.events.get(i).filter(|e| e.what.is_ramp()) {
            if time >= next.since {
                return on_ramp(next, time);
            }
        }
        match i.checked_sub(1).and_then(|i| self.events.get(i)) {
            Some(e) => after(e, time),
            None => self.base,
        }
    }
    /// Works out where each event begins.
    fn settle(&mut self) {
        if !std::mem::take(&mut self.stale) {
            return;
        }
        for i in 0..self.events.len() {
            let time = self.events[i].time;
            let (from, since) = match i.checked_sub(1).and_then(|i| self.events.get(i)) {
                None => (self.base, 0.0),
                Some(before) => match &before.what {
                    What::Curve { long, held, .. } => {
                        let end = before.time + held.map_or(*long, |h| h.min(*long));
                        (after(before, time.max(end)), end)
                    }
                    // A ramp takes the place of what goes towards a value.
                    What::Target(..) if self.events[i].what.is_ramp() => (before.from, before.time),
                    _ => (after(before, time), before.time),
                },
            };
            let e = &mut self.events[i];
            (e.from, e.since) = (from, since);
        }
    }

    /// A script has written the value itself.
    pub fn write(&mut self, v: f32, frame: u64, rate: f64) -> Result<(), Refused> {
        if self.events.is_empty() {
            self.base = f64::from(v);
        } else {
            self.add(frame as f64 / rate, What::Set(v), frame, rate)?;
        }
        self.written = Some((v, frame));
        Ok(())
    }
    /// Puts an event into the list. `frame` is where the clock stands.
    pub fn add(&mut self, time: f64, what: What, frame: u64, rate: f64) -> Result<(), Refused> {
        let now = frame as f64 / rate;
        let time = time.max(now);
        if self.events.len() >= MOST_EVENTS {
            self.let_go(now);
            if self.events.len() >= MOST_EVENTS {
                return Err(Refused::TooMany);
            }
        }
        let is_curve = matches!(what, What::Curve { .. });
        let end = match &what {
            What::Curve { long, .. } => time + long,
            _ => time,
        };
        // Whether there is a curve at all is asked first: a long list of others
        // is not gone through for every one that is added.
        let from = self.events.partition_point(|e| e.time < time);
        let around = self.events.iter().skip(from.saturating_sub(1));
        for e in around.take_while(|e| e.time <= end) {
            let overlaps = match &e.what {
                What::Curve { long, held, .. } => {
                    let until = e.time + held.map_or(*long, |h| h.min(*long));
                    (time >= e.time && time < until) || (is_curve && e.time >= time && e.time < end)
                }
                _ => is_curve && e.time > time && e.time < end,
            };
            if overlaps {
                return Err(Refused::Overlap);
            }
        }
        let mut at = self.events.partition_point(|e| e.time <= time);
        if what.is_ramp() {
            self.settle();
            match at.checked_sub(1).map(|i| self.events[i].clone()) {
                // There is nothing it could begin with but the value it has now.
                None => {
                    let v = match self.written {
                        Some((v, f)) if f == frame => f64::from(v),
                        _ => self.at(now),
                    };
                    self.base = v;
                    self.events.push_front(event(now, What::Set(v as f32)));
                    at += 1;
                }
                Some(e) if matches!(e.what, What::Target(..)) => {
                    let since = e.time.max(now);
                    let v = if e.time >= now {
                        e.from
                    } else {
                        after(&e, now)
                    };
                    self.events[at - 1] = event(since, What::Set(v as f32));
                }
                _ => {}
            }
        }
        // Of several at one time each counts for what is before or after them:
        // a ramp goes to the first, and it goes on from the last. Those that are
        // set in between do not, and a page may do so again and again.
        let is_set = |i: Option<usize>| {
            let e = i.and_then(|i| self.events.get(i));
            e.is_some_and(|e| e.time == time && matches!(e.what, What::Set(_)))
        };
        let is_between = is_set(at.checked_sub(1)) && is_set(at.checked_sub(2));
        match matches!(what, What::Set(_)) && is_between {
            true => self.events[at - 1] = event(time, what),
            false => self.events.insert(at, event(time, what)),
        }
        self.stale = true;
        Ok(())
    }
    pub fn cancel(&mut self, time: f64) {
        self.settle();
        let mut keep = self.events.partition_point(|e| e.time < time);
        if let Some(e) = keep.checked_sub(1).and_then(|i| self.events.get(i)) {
            if matches!(&e.what, What::Curve { long, .. } if time <= e.time + long) {
                keep -= 1;
            }
        }
        self.events.truncate(keep);
        self.stale = true;
    }
    /// Lets go of what comes after a time, and stays at the value of then.
    pub fn hold(&mut self, time: f64, now: f64) {
        let time = time.max(now);
        self.settle();
        let v = self.at(time);
        let next = self.events.partition_point(|e| e.time <= time);
        let after = self.events.get(next);
        let ends_ramp = after.is_some_and(|e| e.what.is_ramp() && e.since <= time);
        let mut keep = next;
        if ends_ramp {
            let e = &mut self.events[next];
            e.time = time;
            match &mut e.what {
                What::Line(to) | What::Exp(to) => *to = v as f32,
                _ => {}
            }
            keep += 1;
        } else if let Some(e) = next.checked_sub(1).and_then(|i| self.events.get_mut(i)) {
            let since = e.time;
            match &mut e.what {
                What::Target(..) => {
                    self.events.truncate(keep);
                    self.events.push_back(event(time, What::Set(v as f32)));
                    keep += 1;
                }
                // One that was about to begin does not.
                What::Curve { .. } if time <= since => keep -= 1,
                What::Curve { long, held, .. } if time < since + *long => {
                    *held = Some(time - since);
                }
                _ => {}
            }
        }
        self.events.truncate(keep);
        self.stale = true;
    }
    /// Forgets events that nothing depends on any more.
    fn let_go(&mut self, now: f64) {
        self.settle();
        while self.events.get(1).is_some_and(|e| e.time <= now) {
            if let Some(e) = self.events.get(1) {
                self.base = match e.what {
                    What::Line(v) | What::Exp(v) => f64::from(v),
                    // It knows the value before itself.
                    _ => e.from,
                };
            }
            self.events.pop_front();
        }
    }

    /// Works out the values of a block. `added` is what the outputs give that
    /// are connected to it, as one channel.
    pub fn render(&mut self, frame: u64, rate: f64, added: Option<&Block>) {
        self.written = None;
        let frames = self.values.len();
        if self.events.is_empty() {
            self.values[0] = self.base as f32;
            self.len = 1;
        } else {
            self.let_go(frame as f64 / rate);
            if self.fine {
                self.fill(frame, rate);
            } else {
                self.values[0] = self.at(frame as f64 / rate) as f32;
                self.len = 1;
            }
        }
        let added = added.filter(|b| !b.silent).map(|b| b.channel(0));
        if let Some(added) = added {
            if self.fine {
                if self.len == 1 {
                    let v = self.values[0];
                    self.values.fill(v);
                    self.len = frames;
                }
                self.values.iter_mut().zip(added).for_each(|(v, a)| *v += a);
            } else {
                self.values[0] += added.first().copied().unwrap_or(0.0);
            }
        }
        let Spec {
            min, max, default, ..
        } = self.spec;
        for v in &mut self.values[..self.len] {
            *v = if v.is_nan() { default } else { *v }.clamp(min, max);
        }
    }
    /// One value for each sample, as far as they differ.
    fn fill(&mut self, first: u64, rate: f64) {
        self.settle();
        let frames = self.values.len();
        let mut values = std::mem::take(&mut self.values);
        let time = |k: usize| (first + k as u64) as f64 / rate;
        let mut i = self.events.partition_point(|e| e.time <= time(0));
        let mut k = 0;
        let mut still = true;
        while k < frames {
            // Up to the next event nothing changes in how it goes.
            let until =
                |t: f64| first_from(t, rate).saturating_sub(first).min(frames as u64) as usize;
            let next = self.events.get(i);
            let mut end = next.map_or(frames, |e| until(e.time));
            if end <= k {
                i += 1;
                continue;
            }
            let last = i.checked_sub(1).and_then(|i| self.events.get(i));
            let ramp = next.filter(|e| e.what.is_ramp());
            if let Some(r) = ramp.filter(|r| time(k) < r.since) {
                end = end.min(until(r.since).max(k + 1));
            }
            let out = &mut values[k..end];
            let ramp = ramp.filter(|r| time(k) >= r.since);
            still &= k == 0 && end == frames;
            let was_still = still;
            match (ramp, last) {
                (Some(r), _) => {
                    still = false;
                    run_ramp(r, out, first + k as u64, rate);
                }
                (None, Some(e)) => match &e.what {
                    What::Target(to, constant) => {
                        still = false;
                        let to = f64::from(*to);
                        let mut away = after(e, time(k)) - to;
                        if away.abs() <= to.abs() * 1e-9 || away.abs() < 1e-12 {
                            // It is there, as near as anybody can tell.
                            still = was_still;
                            out.fill(to as f32);
                            k = end;
                            continue;
                        }
                        let less = if *constant > 0.0 {
                            (-1.0 / (constant * rate)).exp()
                        } else {
                            0.0
                        };
                        for v in out {
                            *v = (to + away) as f32;
                            away *= less;
                        }
                    }
                    What::Curve { long, .. } if time(k) < e.time + long => {
                        still = false;
                        for (j, v) in out.iter_mut().enumerate() {
                            *v = after(e, time(k + j)) as f32;
                        }
                    }
                    _ => out.fill(after(e, time(k)) as f32),
                },
                (None, None) => out.fill(self.base as f32),
            }
            k = end;
        }
        self.values = values;
        self.len = if still { 1 } else { frames };
    }
}
fn event(time: f64, what: What) -> Event {
    Event {
        time,
        what,
        from: 0.0,
        since: 0.0,
    }
}
/// The value once an event has begun, as if there were none after it.
fn after(e: &Event, time: f64) -> f64 {
    match &e.what {
        What::Set(v) | What::Line(v) | What::Exp(v) => f64::from(*v),
        What::Target(to, constant) => {
            let to = f64::from(*to);
            if *constant <= 0.0 {
                return to;
            }
            to + (e.from - to) * (-(time - e.time).max(0.0) / constant).exp()
        }
        What::Curve { points, long, held } => {
            let past = (time - e.time).max(0.0);
            let past = held.map_or(past, |h| past.min(h));
            let last = points.len().saturating_sub(1);
            let end = f64::from(points.last().copied().unwrap_or(0.0));
            if past >= *long {
                return end;
            }
            let at = past / long * last as f64;
            let i = at as usize;
            match (points.get(i), points.get(i + 1)) {
                (Some(&a), Some(&b)) => {
                    let (a, b) = (f64::from(a), f64::from(b));
                    a + (b - a) * (at - i as f64)
                }
                _ => end,
            }
        }
    }
}
fn on_ramp(e: &Event, time: f64) -> f64 {
    let (from, long) = (e.from, e.time - e.since);
    let part = if long > 0.0 {
        ((time - e.since) / long).min(1.0)
    } else {
        1.0
    };
    match e.what {
        // In the precision of a sample, so that a ramp is the same as one that
        // begins at zero and is added to something.
        What::Line(to) => {
            let way = (f64::from(to) - from) * part;
            f64::from((from + f64::from(way as f32)) as f32)
        }
        What::Exp(to) => {
            let to = f64::from(to);
            // It cannot get past zero, so it waits for its end.
            if from == 0.0 || (from < 0.0) != (to < 0.0) {
                return if part < 1.0 { from } else { to };
            }
            from * (to / from).powf(part)
        }
        _ => from,
    }
}
fn run_ramp(e: &Event, out: &mut [f32], first: u64, rate: f64) {
    let long = e.time - e.since;
    let time = |k: usize| (first + k as u64) as f64 / rate;
    match e.what {
        What::Exp(to) if e.from != 0.0 && (e.from < 0.0) == (to < 0.0) && long > 0.0 => {
            let by = (f64::from(to) / e.from).powf(1.0 / (long * rate));
            // Begun again now and then, so that small errors do not grow.
            for (n, part) in out.chunks_mut(64).enumerate() {
                let mut v = on_ramp(e, time(n * 64));
                for x in part {
                    *x = v as f32;
                    v *= by;
                }
            }
        }
        _ => {
            for (k, v) in out.iter_mut().enumerate() {
                *v = on_ramp(e, time(k)) as f32;
            }
        }
    }
}

/// See [`Param::each`].
pub struct Each<'a> {
    values: &'a [f32],
    i: usize,
}
impl Iterator for Each<'_> {
    type Item = f32;
    #[inline]
    fn next(&mut self) -> Option<f32> {
        let v = self.values.get(self.i).or(self.values.last()).copied();
        self.i += 1;
        v
    }
}
