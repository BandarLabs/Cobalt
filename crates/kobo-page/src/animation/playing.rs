//! Where an animation is: when it plays, waits, stands still, goes back and is
//! over. Times are milliseconds, or hundredths where it goes by scrolling.

use super::replaced::Replaced;
use super::{effect, show, this, Animation, Effect, Running};
use crate::conv;
use crate::css::motion::{steered, Steer};
use crate::css::moving::{whole_steps, Times};
use crate::css::typed;
use crate::error::{dom_error, exception};
use crate::event::{dispatch, trusted, Target, QUIET};
use crate::kinds::ANIMATION_PLAYBACK_EVENT;
use crate::page::page;
use crate::streams::{is_pending, mark_handled, resolved};
use crate::timelines::{self, Line};
use kobo_js::{Obj, Res, Throw, Value, Vm};

/// What an animation is about to do as soon as its timeline has a time for it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Waits {
    Play,
    Pause,
}

/// What its timeline says to an animation now.
pub fn line(vm: &mut Vm, v: Value) -> Line {
    let Some(a) = vm.host_data::<Animation>(v) else {
        return Line::default();
    };
    let (timeline, range, e) = (a.timeline, a.range.clone(), a.effect);
    let n = vm.host_data::<Effect>(e).map(|e| e.target);
    let n = n.and_then(|t| conv::as_node(vm, t));
    timelines::line(vm, timeline, &range, n)
}
/// Whether an animation goes by scrolling.
pub fn is_scrolled(vm: &Vm, v: Value) -> bool {
    let t = vm.host_data::<Animation>(v).map(|a| a.timeline);
    let t = t.and_then(|t| t.as_object());
    t.is_some_and(|t| timelines::is_scrolled(vm, t))
}
/// The times of its effect, as they are on its timeline.
pub fn times(vm: &mut Vm, v: Value) -> Option<Times> {
    let line = line(vm, v);
    times_by(vm, v, &line)
}
fn times_by(vm: &Vm, v: Value, line: &Line) -> Option<Times> {
    let e = vm.host_data::<Animation>(v)?.effect;
    let e = vm.host_data::<Effect>(e)?;
    // One that goes by scrolling is stretched over all of its range.
    let whole = line
        .range
        .map_or(100.0, |[from, to]| timelines::tidy(to - from));
    Some(e.times(line.is_scrolled.then_some(whole)))
}
pub fn end_of(vm: &mut Vm, v: Value) -> f64 {
    times(vm, v).map_or(0.0, |t| t.end())
}
pub fn current(vm: &mut Vm, v: Value) -> Option<f64> {
    let line = line(vm, v);
    time_by(vm, v, &line)
}
fn time_by(vm: &Vm, v: Value, line: &Line) -> Option<f64> {
    let a = vm.host_data::<Animation>(v)?;
    a.held.or_else(|| a.unheld(line)).map(|t| line.step(t))
}
impl Line {
    /// A time without the tiny rests that taking one from another leaves.
    fn step(&self, time: f64) -> f64 {
        match self.is_scrolled {
            true => timelines::tidy(time),
            // Nobody is to be told that it is less than nothing by nothing.
            false => whole_steps(time) + 0.0,
        }
    }
}
impl Animation {
    /// Where it would be if nothing held it.
    fn unheld(&self, line: &Line) -> Option<f64> {
        Some((line.now? - self.start?) * self.rate)
    }
    /// The speed it is to have as soon as it goes on.
    fn next_rate(&self) -> f64 {
        self.new_rate.unwrap_or(self.rate)
    }
    fn take_rate(&mut self) {
        self.rate = self.new_rate.take().unwrap_or(self.rate);
    }
}
/// How far the effect is between its keyframes, and whether it has not begun.
/// `None` where nothing is to be seen of it.
pub fn progress(vm: &mut Vm, v: Value) -> Option<(f64, bool)> {
    let (mut times, time, goes_back) = so_far(vm, v)?;
    times.is_open = is_at_edge(vm, v);
    times.progress(time?, goes_back)
}
/// What a script is told of the effect of an animation: its times, where it is,
/// and whether it goes back.
pub fn so_far(vm: &mut Vm, v: Value) -> Option<(Times, Option<f64>, bool)> {
    let line = line(vm, v);
    let times = times_by(vm, v, &line)?;
    let time = time_by(vm, v, &line);
    let rate = vm.host_data::<Animation>(v)?.rate;
    Some((times, time, rate < 0.0))
}
/// Whether scrolling is where it cannot go on, and has brought an animation to
/// where it is. At the very end of its way it is still to be seen then, as it
/// could not come any further.
pub fn is_at_edge(vm: &mut Vm, v: Value) -> bool {
    let line = line(vm, v);
    let (Some(now), true) = (line.now, line.is_at_end) else {
        return false;
    };
    let time = time_by(vm, v, &line);
    let Some(a) = vm.host_data::<Animation>(v) else {
        return false;
    };
    let (Some(time), true) = (time, a.rate != 0.0) else {
        return false;
    };
    let start = a.start.unwrap_or(now - time / a.rate);
    let on = time / a.rate + start;
    (on - now).abs() < 1e-6
}

pub fn state(vm: &mut Vm, v: Value) -> &'static str {
    let line = line(vm, v);
    let time = time_by(vm, v, &line);
    // Times are told in whole steps, so an end between two of them is one, too.
    let end = times_by(vm, v, &line).map_or(0.0, |t| line.step(t.end()));
    let Some(a) = vm.host_data::<Animation>(v) else {
        return "idle";
    };
    let rate = a.next_rate();
    match (a.waits, a.start, time) {
        (None, None, None) => "idle",
        (Some(Waits::Pause), ..) | (None, None, _) => "paused",
        (_, _, Some(t)) if rate > 0.0 && t >= end || rate < 0.0 && t <= 0.0 => "finished",
        _ => "running",
    }
}
pub fn is_waiting(vm: &Vm, v: Value) -> bool {
    let a = vm.host_data::<Animation>(v);
    a.is_some_and(|a| a.waits.is_some())
}
/// Whether it has nothing left to do by itself.
pub fn is_idle(vm: &mut Vm, v: Value) -> bool {
    state(vm, v) == "idle"
}

/// What one is told that asks for something an animation without an end, or
/// without a time, cannot do.
fn not_now(vm: &mut Vm, why: &str) -> Throw {
    dom_error(vm, "InvalidStateError", why)
}
/// A time that a script gives. On a timeline that goes by scrolling it is a
/// percentage, and elsewhere never one.
pub fn time_given(vm: &mut Vm, v: Value, of: Value) -> Res<Option<f64>> {
    if v.is_nullish() {
        return Ok(None);
    }
    let is_share = is_scrolled(vm, of);
    let time = match typed::time(vm, v, is_share) {
        Some(t) => t,
        None if is_share => {
            conv::double(vm, v)?;
            None
        }
        None => Some(conv::double(vm, v)?),
    };
    match time {
        Some(t) => Ok(Some(t)),
        None => Err(vm.type_error("This is no time of the timeline of the animation.")),
    }
}
/// A time of an animation as a script is told it.
pub fn time_told(vm: &mut Vm, t: Option<f64>, of: Value) -> Value {
    let is_share = is_scrolled(vm, of);
    match t {
        Some(t) => timelines::time(vm, t, is_share),
        None => Value::NULL,
    }
}

// ---- What scripts do with one ----

/// What `ready` gives. It is only made once somebody asks for it.
pub fn ready(vm: &mut Vm, v: Value) -> Res<Value> {
    let a = this(vm, v)?;
    let (old, waits) = (a.ready, a.waits.is_some());
    if old.is_object() {
        return Ok(old);
    }
    let p = match waits {
        true => vm.new_promise(),
        false => resolved(vm, v),
    };
    this(vm, v)?.ready = p.into();
    Ok(p.into())
}
/// It does not wait any more. Whoever waits for that hears of it.
fn is_ready(vm: &mut Vm, v: Value) -> Res<()> {
    let a = this(vm, v)?;
    a.waits = None;
    if let Some(p) = a.ready.as_object() {
        if is_pending(vm, p) {
            vm.resolve_promise(p, v);
        }
    }
    Ok(())
}
/// It begins to wait. Those who heard that it was ready ask anew.
fn begin_to_wait(vm: &mut Vm, v: Value, what: Waits) -> Res<()> {
    let a = this(vm, v)?;
    if a.waits.replace(what).is_none() {
        a.ready = Value::UNDEFINED;
    }
    match is_scrolled(vm, v) {
        // The next frame says where scrolling is.
        true => page(vm).tasks.draw(),
        false => crate::task::queue(vm, go_on, v),
    }
    Ok(())
}

pub fn play(vm: &mut Vm, v: Value, rewinds: bool) -> Res<()> {
    let line = line(vm, v);
    let time = time_by(vm, v, &line);
    let end = times_by(vm, v, &line).map_or(0.0, |t| t.end());
    let a = this(vm, v)?;
    let (rate, broke_off) = (a.next_rate(), a.waits == Some(Waits::Pause));
    let mut from = None;
    if line.is_scrolled {
        if rewinds || a.start.is_none() {
            a.follows = true;
            a.held = time;
        }
    } else if rewinds {
        from = match time {
            Some(t) if rate > 0.0 && (0.0..end).contains(&t) => None,
            Some(t) if rate < 0.0 && t > 0.0 && t <= end => None,
            Some(_) if rate == 0.0 => None,
            _ if rate >= 0.0 => Some(0.0),
            _ if end.is_infinite() => {
                return Err(not_now(vm, "The animation has no end to go back from."))
            }
            _ => Some(end),
        };
    }
    let a = this(vm, v)?;
    if from.is_some() {
        a.held = from;
    }
    if a.held.is_some() {
        a.start = None;
    }
    let is_new = a.new_rate.is_some() || broke_off || a.follows;
    if a.held.is_none() && a.start.is_some() && !is_new {
        return settle(vm, v);
    }
    begin_to_wait(vm, v, Waits::Play)?;
    finish_up(vm, v, false, false)?;
    settle(vm, v)
}
pub fn pause(vm: &mut Vm, v: Value) -> Res<()> {
    if this(vm, v)?.waits == Some(Waits::Pause) || state(vm, v) == "paused" {
        return Ok(());
    }
    let line = line(vm, v);
    if time_by(vm, v, &line).is_none() {
        let end = times_by(vm, v, &line).map_or(0.0, |t| t.end());
        let a = this(vm, v)?;
        let rate = a.next_rate();
        if line.is_scrolled {
            a.follows = true;
        } else if rate >= 0.0 {
            a.held = Some(0.0);
        } else if end.is_infinite() {
            return Err(not_now(vm, "The animation has no end to go back from."));
        } else {
            a.held = Some(end);
        }
    }
    begin_to_wait(vm, v, Waits::Pause)?;
    finish_up(vm, v, false, false)?;
    settle(vm, v)
}
/// Does what an animation waits for, once its timeline has a time.
fn go_on(vm: &mut Vm, v: Value) -> Res<()> {
    // Whoever hears that it is ready is at the time when it became so.
    let old = std::mem::replace(&mut page(vm).no_checkpoint, true);
    let done = go_on_now(vm, v);
    page(vm).no_checkpoint = old;
    done?;
    crate::script::checkpoint(vm)
}
pub fn go_on_now(vm: &mut Vm, v: Value) -> Res<()> {
    let Some(waits) = this(vm, v)?.waits else {
        return Ok(());
    };
    let line = line(vm, v);
    let Some(now) = line.now else { return Ok(()) };
    align_by(vm, v, &line)?;
    let a = this(vm, v)?;
    match waits {
        Waits::Play => {
            let was = a.held.or_else(|| a.unheld(&line)).unwrap_or(0.0);
            let moves = a.held.is_some() || a.new_rate.is_some() || a.start.is_none();
            a.take_rate();
            if moves && a.rate != 0.0 {
                (a.start, a.held) = (Some(now - was / a.rate), None);
            } else if moves {
                (a.start, a.held) = (Some(now), Some(was));
            }
        }
        Waits::Pause => {
            a.held = a.held.or_else(|| a.unheld(&line));
            a.take_rate();
            a.start = None;
        }
    }
    is_ready(vm, v)?;
    finish_up(vm, v, false, false)?;
    settle(vm, v)
}
/// One that nobody has said a start for begins where its range on the timeline
/// does, wherever that is by now.
fn align_by(vm: &mut Vm, v: Value, line: &Line) -> Res<()> {
    let is_idle = is_idle(vm, v);
    let a = this(vm, v)?;
    let (Some([from, to]), true) = (line.range, a.follows && !is_idle) else {
        return Ok(());
    };
    let stands = a.waits != Some(Waits::Play) && a.start.is_none();
    if stands && a.held.is_some() {
        return Ok(());
    }
    let start = Some(if a.next_rate() >= 0.0 { from } else { to });
    if a.start != start {
        // Where it was on another range says nothing about this one.
        a.before = None;
    }
    (a.start, a.held) = (start, None);
    Ok(())
}
/// Has an animation that goes by scrolling do what a frame brings: go on if it
/// waits, begin where its range does now, and be over or not.
pub fn follow(vm: &mut Vm, v: Value) -> Res<()> {
    if this(vm, v)?.waits.is_some() {
        go_on_now(vm, v)?;
    }
    let line = line(vm, v);
    if line.now.is_some() {
        align_by(vm, v, &line)?;
    }
    finish_up(vm, v, false, false)
}

/// Its range on the timeline is another one.
pub fn moved(vm: &mut Vm, v: Value) -> Res<()> {
    let line = line(vm, v);
    this(vm, v)?.before = None;
    if line.is_scrolled {
        page(vm).tasks.draw();
    }
    if line.now.is_some() {
        align_by(vm, v, &line)?;
    }
    finish_up(vm, v, false, false)?;
    schedule(vm, v)
}

/// Goes to a time without telling anybody.
fn seek(vm: &mut Vm, v: Value, to: f64) -> Res<()> {
    let line = line(vm, v);
    let a = this(vm, v)?;
    a.follows = false;
    match line.now {
        Some(now) if a.held.is_none() && a.start.is_some() && a.rate != 0.0 => {
            a.start = Some(now - to / a.rate);
        }
        _ => a.held = Some(to),
    }
    if line.now.is_none() {
        a.start = None;
    }
    a.before = None;
    Ok(())
}
pub fn set_current(vm: &mut Vm, v: Value, to: Option<f64>) -> Res<()> {
    let Some(to) = to else {
        return match current(vm, v) {
            Some(_) => Err(vm.type_error("An animation that has a time keeps one.")),
            None => Ok(()),
        };
    };
    seek(vm, v, to)?;
    let a = this(vm, v)?;
    if a.waits == Some(Waits::Pause) {
        a.held = Some(to);
        a.take_rate();
        a.start = None;
        is_ready(vm, v)?;
    }
    finish_up(vm, v, true, false)?;
    schedule(vm, v)
}
pub fn set_start(vm: &mut Vm, v: Value, to: Option<f64>) -> Res<()> {
    let line = line(vm, v);
    let time = time_by(vm, v, &line);
    let a = this(vm, v)?;
    a.follows = false;
    let time = match line.now {
        None if to.is_some() => {
            a.held = None;
            None
        }
        _ => time,
    };
    a.take_rate();
    a.start = to;
    match to {
        Some(_) if a.rate != 0.0 => a.held = None,
        Some(_) => {}
        None => a.held = time,
    }
    if a.waits.is_some() {
        is_ready(vm, v)?;
    }
    finish_up(vm, v, true, false)?;
    schedule(vm, v)
}
pub fn set_rate(vm: &mut Vm, v: Value, rate: f64) -> Res<()> {
    let line = line(vm, v);
    let end = times_by(vm, v, &line).map_or(0.0, |t| t.end());
    let time = time_by(vm, v, &line);
    let a = this(vm, v)?;
    a.new_rate = None;
    let turns = (a.rate < 0.0) != (rate < 0.0);
    a.rate = rate;
    if !line.is_scrolled {
        if let Some(t) = time {
            return set_current(vm, v, Some(t));
        }
    } else if let (Some(start), true, true) = (a.start, turns, end.is_finite()) {
        // It goes the same way from the other end.
        a.start = Some(match (a.follows, line.range) {
            (true, Some([_, to])) if rate < 0.0 => to,
            (true, Some([from, _])) => from,
            _ => end - start,
        });
    }
    finish_up(vm, v, true, false)?;
    schedule(vm, v)
}
/// Another speed from where it is then, without a jump.
pub fn change_rate(vm: &mut Vm, v: Value, rate: f64) -> Res<()> {
    let was = state(vm, v);
    let line = line(vm, v);
    let a = this(vm, v)?;
    a.new_rate = Some(rate);
    if a.waits.is_some() {
        return Ok(());
    }
    match was {
        "idle" | "paused" => a.take_rate(),
        "finished" => {
            let at = a.unheld(&line);
            a.start = match (rate == 0.0, at) {
                (false, Some(at)) => line.now.map(|now| now - at / rate),
                _ => line.now,
            };
            a.take_rate();
            finish_up(vm, v, false, false)?;
        }
        _ => return play(vm, v, false),
    }
    schedule(vm, v)
}
pub fn reverse(vm: &mut Vm, v: Value) -> Res<()> {
    if line(vm, v).now.is_none() {
        return Err(not_now(vm, "The animation has no timeline to go back on."));
    }
    let a = this(vm, v)?;
    let old = a.new_rate;
    a.new_rate = Some(0.0 - a.next_rate());
    let done = play(vm, v, true);
    match done {
        Ok(()) => schedule(vm, v),
        Err(why) => {
            this(vm, v)?.new_rate = old;
            Err(why)
        }
    }
}
pub fn finish(vm: &mut Vm, v: Value) -> Res<()> {
    let end = end_of(vm, v);
    let rate = this(vm, v)?.next_rate();
    if rate == 0.0 || (rate > 0.0 && end.is_infinite()) {
        return Err(not_now(vm, "The animation has no end to go to."));
    }
    this(vm, v)?.take_rate();
    let to = if rate > 0.0 { end } else { 0.0 };
    seek(vm, v, to)?;
    let now = line(vm, v).now;
    let a = this(vm, v)?;
    if let (None, Some(now)) = (a.start, now) {
        a.start = Some(now - to / a.rate);
    }
    if a.waits.is_some() && a.start.is_some() {
        if a.waits == Some(Waits::Pause) {
            a.held = None;
        }
        is_ready(vm, v)?;
    }
    finish_up(vm, v, true, true)?;
    schedule(vm, v)
}
pub fn cancel(vm: &mut Vm, v: Value) -> Res<()> {
    // The event tells how far it was.
    let was = current(vm, v).unwrap_or(0.0);
    if !is_idle(vm, v) {
        let a = this(vm, v)?;
        let (waits, ready) = (a.waits.take(), a.ready);
        a.take_rate();
        a.ready = Value::UNDEFINED;
        let why = |vm: &mut Vm| exception(vm, "AbortError", "The animation was canceled.");
        if let (Some(_), Some(p)) = (waits, ready.as_object()) {
            let why = why(vm);
            mark_handled(vm, p);
            vm.reject_promise(p, why);
        }
        let old = this(vm, v)?.finished.as_object().expect("a promise");
        if is_pending(vm, old) && !this(vm, v)?.is_told {
            let why = why(vm);
            mark_handled(vm, old);
            vm.reject_promise(old, why);
        }
        let fresh = vm.new_promise().into();
        let a = this(vm, v)?;
        (a.finished, a.is_told) = (fresh, false);
        let now = line(vm, v).now;
        this(vm, v)?.told_at = Some(now);
        crate::task::queue(vm, |vm, v| happened(vm, v, "cancel"), v);
    }
    let a = this(vm, v)?;
    (a.start, a.held, a.before, a.follows) = (None, None, None, false);
    schedule_from(vm, v, was)
}
/// Has it go by another timeline, or by none, and stay as far as it is.
pub fn set_timeline(vm: &mut Vm, v: Value, timeline: Value) -> Res<()> {
    if this(vm, v)?.timeline == timeline {
        return Ok(());
    }
    let (was, was_scrolled) = (state(vm, v), is_scrolled(vm, v));
    let (time, end) = (current(vm, v), end_of(vm, v));
    let part = time.map(|t| match end > 0.0 && end.is_finite() {
        true => t / end,
        false => 0.0,
    });
    this(vm, v)?.timeline = timeline;
    let is_scrolled = is_scrolled(vm, v);
    let end = end_of(vm, v);
    let there = |p: f64| if p == 0.0 { 0.0 } else { p * end };
    let a = this(vm, v)?;
    if is_scrolled {
        a.take_rate();
        a.follows = was != "idle";
        match was {
            "idle" => (a.start, a.held) = (None, None),
            "paused" => {
                (a.start, a.held) = (None, part.map(there));
                if a.waits.is_some() {
                    page(vm).tasks.draw();
                }
            }
            _ => {
                (a.start, a.held) = (None, None);
                begin_to_wait(vm, v, Waits::Play)?;
            }
        }
    } else if let (Some(p), true) = (part, was_scrolled) {
        a.follows = false;
        match was {
            "paused" => (a.start, a.held) = (None, Some(there(p))),
            _ => {
                let now = line(vm, v).now;
                let a = this(vm, v)?;
                (a.start, a.held) = match now {
                    Some(now) if a.rate != 0.0 => (Some(now - there(p) / a.rate), None),
                    _ => (None, Some(there(p))),
                };
            }
        }
        if this(vm, v)?.waits.is_some() {
            crate::task::queue(vm, go_on, v);
        }
    }
    let a = this(vm, v)?;
    if a.start.is_some() {
        a.held = None;
    }
    a.before = None;
    finish_up(vm, v, false, false)?;
    schedule(vm, v)
}

/// Finds out whether it is over. `has_jumped` after a script has sent it
/// somewhere, and `at_once` where whoever waits for the end hears of it before
/// anything else runs.
pub fn finish_up(vm: &mut Vm, v: Value, has_jumped: bool, at_once: bool) -> Res<()> {
    let line = line(vm, v);
    let end = times_by(vm, v, &line).map_or(0.0, |t| line.step(t.end()));
    let time = time_by(vm, v, &line);
    let a = this(vm, v)?;
    let unheld = if has_jumped {
        time
    } else {
        a.unheld(&line).map(|t| line.step(t))
    };
    if let (Some(t), Some(_), None) = (unheld, a.start, a.waits) {
        if a.rate > 0.0 && t >= end {
            let most = |b: f64| b.max(end);
            a.held = Some(if has_jumped {
                t
            } else {
                a.before.map_or(end, most)
            });
        } else if a.rate < 0.0 && t <= 0.0 {
            let least = |b: f64| b.min(0.0);
            a.held = Some(if has_jumped {
                t
            } else {
                a.before.map_or(0.0, least)
            });
        } else if a.rate != 0.0 {
            if let (true, Some(held), Some(now)) = (has_jumped, a.held, line.now) {
                a.start = Some(now - held / a.rate);
            }
            a.held = None;
        }
    }
    let before = time_by(vm, v, &line);
    this(vm, v)?.before = before;
    let is_over = state(vm, v) == "finished";
    let is_told = this(vm, v)?.is_told;
    if !is_over && is_told {
        let fresh = vm.new_promise().into();
        let a = this(vm, v)?;
        (a.finished, a.is_told) = (fresh, false);
    } else if is_over && !is_told {
        match at_once {
            true => is_finished(vm, v)?,
            false => crate::task::microtask(vm, is_finished, v),
        }
    }
    Ok(())
}
fn is_finished(vm: &mut Vm, v: Value) -> Res<()> {
    let a = this(vm, v)?;
    let (finished, is_told) = (a.finished.as_object().expect("a promise"), a.is_told);
    if is_told || state(vm, v) != "finished" {
        return Ok(());
    }
    this(vm, v)?.is_told = true;
    vm.resolve_promise(finished, v);
    let now = line(vm, v).now;
    this(vm, v)?.told_at = Some(now);
    match &mut page(vm).part::<Running>().over {
        // The frame that has brought it there tells of it.
        Some(all) => all.push(v),
        None => crate::task::queue(vm, |vm, v| happened(vm, v, "finish"), v),
    }
    Ok(())
}
/// Has all of them do what a frame brings, and tells of those that are over
/// before anything else happens in the frame.
pub fn follow_all(vm: &mut Vm, all: &[Obj]) -> Res<()> {
    page(vm).part::<Running>().over = Some(Vec::new());
    let done = all.iter().try_for_each(|&o| follow(vm, o.into()));
    let done = done.and_then(|()| crate::script::checkpoint(vm));
    let over = page(vm).part::<Running>().over.take();
    done?;
    for v in over.unwrap_or_default() {
        vm.root(v);
        happened(vm, v, "finish")?;
    }
    Ok(())
}
pub(super) fn happened(vm: &mut Vm, v: Value, kind: &str) -> Res<()> {
    let time = current(vm, v);
    let time = time_told(vm, time, v);
    vm.root(time);
    // The time at which it has happened, and not the one of being told.
    let now = match this(vm, v)?.told_at.take() {
        Some(now) => now,
        None => line(vm, v).now,
    };
    let now = time_told(vm, now, v);
    vm.root(now);
    let fields = [("currentTime", time), ("timelineTime", now)];
    let e = trusted(vm, &ANIMATION_PLAYBACK_EVENT, kind, QUIET, &fields);
    let o = v.as_object().expect("an animation");
    dispatch(vm, Target::Obj(o), e).map(|_| ())
}

// ---- Keeping up with it ----

/// A script has an animation go on in another way.
pub fn schedule(vm: &mut Vm, v: Value) -> Res<()> {
    let time = current(vm, v).unwrap_or(0.0);
    schedule_from(vm, v, time)
}
fn schedule_from(vm: &mut Vm, v: Value, time: f64) -> Res<()> {
    let sheet = this(vm, v)?.sheet.clone().filter(|s| s.is_on);
    // Those that go by scrolling are looked at in each frame.
    if let Some(of) = sheet.filter(|_| !is_scrolled(vm, v)) {
        let to = Steer {
            state: state(vm, v),
            time,
            rate: this(vm, v)?.next_rate(),
        };
        // A transition that has no way to go on is gone.
        if of.is_transition && to.state == "idle" {
            super::is_done(vm, v.as_object().expect("an animation"));
        }
        steered(vm, &of, &to);
    }
    settle(vm, v)
}
/// Sees to it that somebody looks when the animation is over.
pub fn settle(vm: &mut Vm, v: Value) -> Res<()> {
    let a = this(vm, v)?;
    let (timer, rate, waits) = (a.timer.take(), a.rate, a.waits.is_some());
    if let Some(id) = timer {
        crate::task::cancel(vm, id);
    }
    let (state, time) = (state(vm, v), current(vm, v).unwrap_or(0.0));
    let left = match state {
        "running" if waits || is_scrolled(vm, v) => f64::INFINITY,
        "running" if rate > 0.0 => (end_of(vm, v) - time) / rate,
        "running" if rate < 0.0 => time / -rate,
        _ => f64::INFINITY,
    };
    let o = v.as_object().expect("an animation");
    let known = &mut page(vm).part::<Running>().all;
    known.retain(|&a| a != o);
    let is_gone = this(vm, v)?.replaced == Replaced::Gone;
    if state != "idle" && !is_gone && (state != "finished" || stays(vm, v)) {
        let known = page(vm).part::<Running>();
        known.all.push(o);
        // It may have the say in all that others move, or they in what it does.
        if state == "finished" && known.all.len() > 1 {
            known.may_replace = true;
            page(vm).tasks.draw();
        }
    }
    if left.is_finite() {
        let id = crate::task::after(vm, left, over, v);
        this(vm, v)?.timer = Some(id);
    }
    if is_scrolled(vm, v) && !page(vm).part::<Running>().by_style {
        crate::driven::changed(page(vm));
    }
    show(vm);
    Ok(())
}
/// Whether one that is over goes on having an effect, or may have one again.
fn stays(vm: &mut Vm, v: Value) -> bool {
    let is_scrolled = is_scrolled(vm, v);
    let Some(e) = vm.host_data::<Animation>(v).map(|a| a.effect) else {
        return false;
    };
    is_scrolled || effect(vm, e).is_ok_and(|e| matches!(&*e.fill, "forwards" | "both"))
}
fn over(vm: &mut Vm, v: Value) -> Res<()> {
    let old = std::mem::replace(&mut page(vm).no_checkpoint, true);
    let done = over_now(vm, v).and_then(|()| over_with(vm, v));
    page(vm).no_checkpoint = old;
    done?;
    crate::script::checkpoint(vm)
}
/// Those that are over at the same time as another one are over before anybody
/// hears of either, or one would seem to be left alone for a moment.
fn over_with(vm: &mut Vm, v: Value) -> Res<()> {
    for o in page(vm).part::<Running>().all.clone() {
        let one = o.into();
        let is_due = vm
            .host_data::<Animation>(one)
            .is_some_and(|a| a.timer.is_some() && one != v);
        if is_due && state(vm, one) == "finished" {
            if let Some(id) = this(vm, one)?.timer.take() {
                crate::task::cancel(vm, id);
            }
            over_now(vm, one)?;
        }
    }
    for v in super::replaced::look(vm) {
        // Whoever waits for the end of one hears of that first.
        crate::task::microtask(
            vm,
            |vm, v| {
                crate::task::queue(vm, super::replaced::tell, v);
                Ok(())
            },
            v,
        );
    }
    Ok(())
}
fn over_now(vm: &mut Vm, v: Value) -> Res<()> {
    this(vm, v)?.timer = None;
    finish_up(vm, v, false, false)?;
    settle(vm, v)
}
/// An effect has other times, or another one is in its place. The animation it
/// is of may be over sooner now, or go on.
pub fn retimed(vm: &mut Vm, e: Obj) -> Res<()> {
    let by = vm.host_data::<Effect>(e.into()).map(|e| e.by);
    match by.filter(|by| by.is_object()) {
        Some(v) if !is_idle(vm, v) => {
            finish_up(vm, v, false, false)?;
            schedule(vm, v)
        }
        _ => Ok(()),
    }
}
