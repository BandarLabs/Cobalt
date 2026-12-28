//! `element.animate()` and what belongs to it.
//!
//! Electronic ink shows no movement, so what an animation comes to is seen at
//! once, for as long as it lasts. It keeps time all the same: scripts wait for
//! its end to go on.

use crate::conv;
use crate::css::between::Easing;
use crate::css::decl::{block_of, Block, Decl, Holds};
use crate::css::motion;
use crate::css::objects::SharedBlock;
use crate::error::exception;
use crate::event::{dispatch, trusted, Target, EVENT_TARGET, QUIET};
use crate::handler;
use crate::idl::{
    construct, illegal_this, new_object, op, ro, rw, this_single, Interface, INTERFACE,
};
use crate::kinds::ANIMATION_PLAYBACK_EVENT;
use crate::page::{page, Page, Part};
use crate::streams::{is_pending, mark_handled, resolved};
use kobo_dom::NodeId;
use kobo_js::data::HostData;
use kobo_js::{Call, Marker, Obj, Res, Value, Vm};
use std::any::Any;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

struct Effect {
    target: Value,
    frames: Value,
    delay: f64,
    duration: f64,
    iterations: f64,
    fill: String,
    direction: String,
    /// What the first and the last keyframe say.
    ends: [SharedBlock; 2],
    /// How fast it goes, and all keyframes with their places, for a screen that
    /// shows them.
    easing: Easing,
    steps: Rc<Vec<(f64, Easing, SharedBlock)>>,
}
impl HostData for Effect {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        m.value(self.target);
        m.value(self.frames);
    }
}
impl Effect {
    fn end(&self) -> f64 {
        let long = if self.duration == 0.0 || self.iterations == 0.0 {
            0.0
        } else {
            self.duration * self.iterations
        };
        (self.delay + long).max(0.0)
    }
}

struct Animation {
    effect: Value,
    id: Value,
    /// When it began, if it runs, and where it is held, if it does not.
    start: Option<f64>,
    held: Option<f64>,
    rate: f64,
    ready: Value,
    finished: Value,
    timer: Option<u32>,
}
impl HostData for Animation {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        for v in [self.effect, self.id, self.ready, self.finished] {
            m.value(v);
        }
    }
}

/// The animations that are not over, for `getAnimations()`.
#[derive(Default)]
struct Running {
    all: Vec<Obj>,
    timeline: Value,
    /// What the elements look like by them.
    shown: HashMap<NodeId, SharedBlock>,
}
impl Part for Running {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        m.value(self.timeline);
    }
    fn freed(&mut self, gone: &dyn Fn(NodeId) -> bool) {
        self.shown.retain(|n, _| !gone(*n));
    }
    fn swept(&mut self, m: &Marker) {
        self.all.retain(|&a| m.has_object(a));
    }
}

static TIMELINE: Interface = Interface {
    name: "DocumentTimeline",
    attrs: &[ro("currentTime", |vm, c| {
        this_single(vm, c, &TIMELINE)?;
        Ok(Value::num(now(vm)))
    })],
    ..INTERFACE
};
static KEYFRAME_EFFECT: Interface = Interface {
    name: "KeyframeEffect",
    make: Some((2, |vm, c| {
        let (target, frames, options) = (c.arg(vm, 0), c.arg(vm, 1), c.arg(vm, 2));
        let data = new_effect(vm, target, frames, options)?;
        construct(vm, c, &KEYFRAME_EFFECT, data)
    })),
    attrs: &[ro("target", |vm, c| Ok(effect(vm, c.this)?.target))],
    methods: &[
        op("getKeyframes", 0, |vm, c| {
            let frames = effect(vm, c.this)?.frames;
            let list = vm.list_from(frames)?;
            Ok(vm.new_array(list).into())
        }),
        op("setKeyframes", 1, |vm, c| {
            effect(vm, c.this)?;
            let v = c.arg(vm, 0);
            let frames = read_frames(vm, v)?;
            vm.root(frames);
            let ends = ends_of(vm, frames)?;
            let steps = steps_of(vm, frames)?;
            let e = effect(vm, c.this)?;
            (e.frames, e.ends, e.steps) = (frames, ends, steps);
            show(vm);
            Ok(Value::UNDEFINED)
        }),
        op("getTiming", 0, timing),
        op("getComputedTiming", 0, timing),
        op("updateTiming", 0, |vm, c| {
            effect(vm, c.this)?;
            let v = c.arg(vm, 0);
            let mut new = new_effect(vm, Value::NULL, Value::NULL, v)?;
            let e = effect(vm, c.this)?;
            (new.target, new.frames, new.ends) = (e.target, e.frames, e.ends.clone());
            new.steps = e.steps.clone();
            *e = new;
            show(vm);
            Ok(Value::UNDEFINED)
        }),
    ],
    ..INTERFACE
};
fn timing(vm: &mut Vm, c: &Call) -> Res<Value> {
    let e = effect(vm, c.this)?;
    let (delay, long, many, end) = (e.delay, e.duration, e.iterations, e.end());
    let (fill, way) = (e.fill.clone(), e.direction.clone());
    let (fill, way, even) = (vm.new_str(&fill), vm.new_str(&way), vm.new_str("linear"));
    for v in [fill, way, even] {
        vm.root(v);
    }
    let all = [
        ("delay", Value::num(delay)),
        ("endDelay", Value::int(0)),
        ("fill", fill),
        ("iterationStart", Value::int(0)),
        ("iterations", Value::num(many)),
        ("duration", Value::num(long)),
        ("direction", way),
        ("easing", even),
        ("activeDuration", Value::num(end - delay)),
        ("endTime", Value::num(end)),
    ];
    Ok(conv::dict(vm, &all).into())
}

static ANIMATION: Interface = Interface {
    name: "Animation",
    parent: Some(&EVENT_TARGET),
    make: Some((0, |vm, c| {
        let e = c.arg(vm, 0);
        if !e.is_nullish() {
            effect(vm, e)?;
        }
        let data = new_animation(vm, e);
        construct(vm, c, &ANIMATION, data)
    })),
    attrs: &[
        rw(
            "id",
            |vm, c| Ok(this(vm, c.this)?.id),
            |vm, c| {
                let v = c.arg(vm, 0);
                let id = vm.to_text(v)?;
                let id = vm.new_str(&id);
                this(vm, c.this)?.id = id;
                Ok(Value::UNDEFINED)
            },
        ),
        rw(
            "effect",
            |vm, c| Ok(this(vm, c.this)?.effect),
            |vm, c| {
                let v = c.arg(vm, 0);
                if !v.is_nullish() {
                    effect(vm, v)?;
                }
                this(vm, c.this)?.effect = v;
                schedule(vm, c.this)
            },
        ),
        ro("timeline", |vm, c| {
            this(vm, c.this)?;
            Ok(timeline(vm))
        }),
        rw(
            "startTime",
            |vm, c| Ok(this(vm, c.this)?.start.map_or(Value::NULL, Value::num)),
            |vm, c| {
                let v = c.arg(vm, 0);
                let time = current(vm, c.this);
                let at = match v.is_nullish() {
                    true => None,
                    false => Some(conv::double(vm, v)?),
                };
                let a = this(vm, c.this)?;
                (a.start, a.held) = (at, if at.is_some() { None } else { time });
                schedule(vm, c.this)
            },
        ),
        rw(
            "currentTime",
            |vm, c| {
                this(vm, c.this)?;
                Ok(current(vm, c.this).map_or(Value::NULL, Value::num))
            },
            |vm, c| {
                this(vm, c.this)?;
                let v = c.arg(vm, 0);
                if v.is_nullish() {
                    return Ok(Value::UNDEFINED);
                }
                let to = conv::double(vm, v)?;
                seek(vm, c.this, to)?;
                schedule(vm, c.this)
            },
        ),
        rw(
            "playbackRate",
            |vm, c| Ok(Value::num(this(vm, c.this)?.rate)),
            set_rate,
        ),
        ro("playState", |vm, c| {
            this(vm, c.this)?;
            let state = state(vm, c.this);
            Ok(vm.new_str(state))
        }),
        ro("replaceState", |vm, c| {
            this(vm, c.this)?;
            Ok(vm.new_str("active"))
        }),
        ro("pending", |vm, c| this(vm, c.this).map(|_| Value::FALSE)),
        ro("ready", |vm, c| {
            let old = this(vm, c.this)?.ready;
            if old.is_object() {
                return Ok(old);
            }
            let p = resolved(vm, c.this).into();
            this(vm, c.this)?.ready = p;
            Ok(p)
        }),
        ro("finished", |vm, c| Ok(this(vm, c.this)?.finished)),
        handler::on("onfinish"),
        handler::on("oncancel"),
        handler::on("onremove"),
    ],
    methods: &[
        op("play", 0, |vm, c| play(vm, c.this)),
        op("pause", 0, |vm, c| {
            this(vm, c.this)?;
            let time = current(vm, c.this).unwrap_or(0.0);
            let a = this(vm, c.this)?;
            (a.start, a.held) = (None, Some(time));
            schedule(vm, c.this)
        }),
        op("finish", 0, |vm, c| {
            let rate = this(vm, c.this)?.rate;
            let end = end_of(vm, c.this);
            if rate == 0.0 || (rate > 0.0 && end.is_infinite()) {
                let why = "The animation has no end to go to.";
                return Err(crate::error::dom_error(vm, "InvalidStateError", why));
            }
            let to = if rate > 0.0 { end } else { 0.0 };
            let start = now(vm) - to / rate;
            let a = this(vm, c.this)?;
            (a.start, a.held) = (Some(start), Some(to));
            schedule(vm, c.this)
        }),
        op("cancel", 0, |vm, c| {
            this(vm, c.this)?;
            if state(vm, c.this) == "idle" {
                return Ok(Value::UNDEFINED);
            }
            let a = this(vm, c.this)?;
            (a.start, a.held) = (None, None);
            let old = a.finished.as_object().expect("a promise");
            if is_pending(vm, old) {
                let why = exception(vm, "AbortError", "The animation was canceled.");
                mark_handled(vm, old);
                vm.reject_promise(old, why);
            }
            let fresh = vm.new_promise().into();
            this(vm, c.this)?.finished = fresh;
            schedule(vm, c.this)?;
            tell(vm, c.this, false);
            Ok(Value::UNDEFINED)
        }),
        op("reverse", 0, |vm, c| {
            let rate = -this(vm, c.this)?.rate;
            change_rate(vm, c.this, rate)?;
            play(vm, c.this)
        }),
        op("updatePlaybackRate", 1, set_rate),
        op("persist", 0, |vm, c| {
            this(vm, c.this).map(|_| Value::UNDEFINED)
        }),
        op("commitStyles", 0, commit),
    ],
    ..INTERFACE
};

pub fn install(vm: &mut Vm) {
    for i in [&TIMELINE, &KEYFRAME_EFFECT, &ANIMATION] {
        crate::idl::install(vm, i);
    }
    let methods = [op("animate", 1, animate), op("getAnimations", 0, all_of)];
    let proto = crate::idl::install(vm, &crate::element::ELEMENT);
    crate::idl::members(vm, proto, &[], &methods);
    let more = [ro("timeline", |vm, c| {
        conv::this_document(vm, c)?;
        Ok(timeline(vm))
    })];
    let proto = crate::idl::install(vm, &crate::document::DOCUMENT);
    crate::idl::members(vm, proto, &more, &methods[1..]);
}

fn now(vm: &mut Vm) -> f64 {
    let p = page(vm);
    let ahead = p.tasks.ahead();
    p.events.time(ahead)
}
fn timeline(vm: &mut Vm) -> Value {
    let old = page(vm).part::<Running>().timeline;
    if old.is_object() {
        return old;
    }
    let made = crate::idl::single(vm, &TIMELINE).into();
    page(vm).part::<Running>().timeline = made;
    made
}
fn this(vm: &mut Vm, v: Value) -> Res<&mut Animation> {
    if vm.host_data::<Animation>(v).is_none() {
        return illegal_this(vm);
    }
    Ok(vm.host_data_mut::<Animation>(v).expect("just looked"))
}
fn effect(vm: &mut Vm, v: Value) -> Res<&mut Effect> {
    if vm.host_data::<Effect>(v).is_none() {
        return Err(vm.type_error("This is not the effect of an animation."));
    }
    Ok(vm.host_data_mut::<Effect>(v).expect("just looked"))
}

/// The keyframes as a list of objects. They may be given as an object that has
/// a list of values for each property.
fn read_frames(vm: &mut Vm, v: Value) -> Res<Value> {
    let Some(o) = v.as_object() else {
        if v.is_nullish() {
            return Ok(vm.new_array(Vec::new()).into());
        }
        return Err(vm.type_error("Keyframes are objects."));
    };
    let many = vm.get(o, kobo_js::atom::sym::ITERATOR)?;
    if vm.is_callable(many) {
        let list = conv::sequence(vm, v)?;
        return Ok(vm.new_array(list).into());
    }
    let mut frames: Vec<Value> = Vec::new();
    for key in vm.own_keys(o)? {
        let v = vm.get(o, key)?;
        let list = match v.is_object() {
            true => conv::sequence(vm, v)?,
            false => vec![v],
        };
        for (i, v) in list.into_iter().enumerate() {
            if frames.len() <= i {
                let frame = vm.new_object().into();
                vm.root(frame);
                frames.push(frame);
            }
            let frame = frames[i].as_object().expect("just made");
            vm.create_data_or_throw(frame, key, v)?;
        }
    }
    Ok(vm.new_array(frames).into())
}
fn new_effect(vm: &mut Vm, target: Value, frames: Value, options: Value) -> Res<Effect> {
    let frames = read_frames(vm, frames)?;
    vm.root(frames);
    let ends = ends_of(vm, frames)?;
    let steps = steps_of(vm, frames)?;
    if !target.is_nullish() {
        conv::element(vm, target)?;
    }
    let mut e = Effect {
        target: if target.is_nullish() {
            Value::NULL
        } else {
            target
        },
        frames,
        delay: 0.0,
        duration: 0.0,
        iterations: 1.0,
        fill: "auto".into(),
        direction: "normal".into(),
        ends,
        easing: Easing::Even,
        steps,
    };
    if options.as_num().is_some() {
        e.duration = length(vm, options)?;
        return Ok(e);
    }
    if !options.is_object() {
        return Ok(e);
    }
    if let Some(v) = conv::member(vm, options, "delay")? {
        e.delay = conv::double(vm, v)?;
    }
    if let Some(v) = conv::member(vm, options, "duration")? {
        if !v.is_string() {
            e.duration = length(vm, v)?;
        }
    }
    if let Some(v) = conv::member(vm, options, "iterations")? {
        e.iterations = length(vm, v)?;
    }
    if let Some(v) = conv::member(vm, options, "fill")? {
        e.fill = vm.to_text(v)?.to_string();
    }
    if let Some(v) = conv::member(vm, options, "direction")? {
        e.direction = vm.to_text(v)?.to_string();
    }
    if let Some(v) = conv::member(vm, options, "easing")? {
        e.easing = Easing::read(&vm.to_text(v)?);
    }
    Ok(e)
}
/// A number that is not less than nothing. It may be endless.
fn length(vm: &mut Vm, v: Value) -> Res<f64> {
    let n = vm.to_number(v)?;
    if n.is_nan() || n < 0.0 {
        return Err(vm.type_error("An animation takes no less than 0."));
    }
    Ok(n)
}
fn new_animation(vm: &mut Vm, effect: Value) -> Animation {
    let finished = vm.new_promise().into();
    vm.root(finished);
    let id = vm.new_str("");
    Animation {
        effect: if effect.is_undefined() {
            Value::NULL
        } else {
            effect
        },
        id,
        start: None,
        held: None,
        rate: 1.0,
        ready: Value::UNDEFINED,
        finished,
        timer: None,
    }
}
fn animate(vm: &mut Vm, c: &Call) -> Res<Value> {
    conv::this_element(vm, c)?;
    let (frames, options) = (c.arg(vm, 0), c.arg(vm, 1));
    // What is made for a while beside an element, as when one view of a page
    // passes into another, is not there to be moved, and the element is not to
    // move in its place.
    let beside = match options.is_object() {
        true => conv::member(vm, options, "pseudoElement")?,
        false => None,
    };
    let on = match beside.filter(|b| !b.is_nullish()) {
        Some(_) => Value::NULL,
        None => c.this,
    };
    let data = new_effect(vm, on, frames, options)?;
    let e = new_object(vm, &KEYFRAME_EFFECT, data).into();
    vm.root(e);
    let mut data = new_animation(vm, e);
    vm.root(data.id);
    if options.is_object() {
        if let Some(v) = conv::member(vm, options, "id")? {
            let id = vm.to_text(v)?;
            data.id = vm.new_str(&id);
        }
    }
    let a = new_object(vm, &ANIMATION, data).into();
    vm.root(a);
    play(vm, a)?;
    Ok(a)
}

// ---- What is seen ----

/// What the first and the last of the keyframes say about styles.
fn ends_of(vm: &mut Vm, frames: Value) -> Res<[SharedBlock; 2]> {
    let all = vm.list_from(frames)?;
    let mut out = [String::new(), String::new()];
    // One alone is where it goes, from what is there.
    let first = all.first().filter(|_| all.len() > 1);
    for (text, frame) in out.iter_mut().zip([first, all.last()]) {
        let Some(o) = frame.and_then(|f| f.as_object()) else {
            continue;
        };
        for key in vm.own_keys(o)? {
            let name = vm.heap.atoms.text(key).to_string();
            let Some(name) = crate::css::style::sheet_name(&name) else {
                continue;
            };
            let v = vm.get(o, key)?;
            if v.is_nullish() {
                continue;
            }
            let v = vm.to_text(v)?.to_string();
            // One value may not begin another declaration.
            if !v.contains([';', '{', '}']) {
                text.push_str(&format!("{name}:{v};"));
            }
        }
    }
    Ok(out.map(|t| Rc::new(RefCell::new(block_of(&t, Holds::Keyframe)))))
}
/// All keyframes with the place of each from 0 to 1.
fn steps_of(vm: &mut Vm, frames: Value) -> Res<Rc<Vec<(f64, Easing, SharedBlock)>>> {
    if !motion::is_on(page(vm)) {
        return Ok(Rc::default());
    }
    let mut out: Vec<(Option<f64>, Easing, SharedBlock)> = Vec::new();
    for frame in vm.list_from(frames)? {
        let Some(o) = frame.as_object() else { continue };
        let offset = conv::member(vm, frame, "offset")?.filter(|v| !v.is_nullish());
        let offset = offset.map(|v| vm.to_number(v)).transpose()?;
        let easing = match conv::member(vm, frame, "easing")? {
            Some(v) => Easing::read(&vm.to_text(v)?),
            None => Easing::Even,
        };
        let mut text = String::new();
        for key in vm.own_keys(o)? {
            let name = vm.heap.atoms.text(key).to_string();
            let name = match &*name {
                "offset" | "easing" | "composite" => continue,
                "cssOffset" => Some("offset".into()),
                n => crate::css::style::sheet_name(n),
            };
            let (Some(name), v) = (name, vm.get(o, key)?) else {
                continue;
            };
            if v.is_nullish() {
                continue;
            }
            let v = vm.to_text(v)?.to_string();
            if !v.contains([';', '{', '}']) {
                text.push_str(&format!("{name}:{v};"));
            }
        }
        let block = block_of(&text, Holds::Keyframe);
        out.push((offset, easing, Rc::new(RefCell::new(block))));
    }
    // Those without a place are spread between the others.
    if let Some(last) = out.len().checked_sub(1) {
        out[last].0.get_or_insert(1.0);
        out[0].0.get_or_insert(0.0);
        let mut from = 0;
        for i in 1..=last {
            let (Some(to), begin) = (out[i].0, out[from].0.unwrap_or(0.0)) else {
                continue;
            };
            for (k, stop) in out[from + 1..i].iter_mut().enumerate() {
                let part = (k + 1) as f64 / (i - from) as f64;
                stop.0 = Some(begin + (to - begin) * part);
            }
            from = i;
        }
    }
    let all = out.into_iter().map(|(at, e, b)| (at.unwrap_or(1.0), e, b));
    Ok(Rc::new(all.collect()))
}
/// What scripts have given movement, with its keyframes, which part of the way
/// each is at, and whether it goes on.
pub fn at_now(vm: &mut Vm) -> Vec<(NodeId, motion::Stops, f64, bool)> {
    let mut out = Vec::new();
    let Some(all) = page(vm).part_ref::<Running>().map(|r| r.all.clone()) else {
        return out;
    };
    for o in all {
        let (state, time) = (state(vm, o.into()), current(vm, o.into()));
        let (Some(a), Some(time)) = (vm.host_data::<Animation>(o.into()), time) else {
            continue;
        };
        let (effect, rate) = (a.effect, a.rate);
        let Some(e) = vm.host_data::<Effect>(effect) else {
            continue;
        };
        let end = e.end();
        let is_before = time < e.delay || state == "finished" && rate < 0.0 && time <= e.delay;
        let is_after = !is_before && time >= end;
        let fills = match &*e.fill {
            "both" => true,
            "backwards" => is_before,
            "forwards" => is_after,
            _ => false,
        };
        if state == "idle" || (is_before || is_after) && !fills {
            continue;
        }
        let since = (time - e.delay).clamp(0.0, end - e.delay);
        let whole = match e.duration > 0.0 {
            true => since / e.duration,
            false => e.iterations,
        };
        // The end of a round is not the beginning of the next.
        let is_end = whole > 0.0 && whole.fract() == 0.0 && whole >= e.iterations;
        let round = if is_end { whole - 1.0 } else { whole.floor() };
        let round = if round.is_finite() { round } else { 0.0 };
        let mut part = if whole.is_finite() {
            whole - round
        } else {
            1.0
        };
        let back = match &*e.direction {
            "reverse" => true,
            "alternate" => round % 2.0 == 1.0,
            "alternate-reverse" => round % 2.0 == 0.0,
            _ => false,
        };
        if back {
            part = 1.0 - part;
        }
        let part = e.easing.at(part);
        let (target, steps) = (e.target, e.steps.clone());
        let Some(n) = conv::as_node(vm, target) else {
            continue;
        };
        if !crate::css::cascade::is_styled(vm, n) {
            continue;
        }
        let doc = page(vm).dom.node(n).doc;
        let base = crate::document::base_url(vm, doc);
        let mut stops = motion::Stops::default();
        let alone = steps.len() == 1;
        for (at, easing, block) in steps.iter() {
            let says = block.borrow().list.clone();
            // One alone is where it goes, from what is there.
            let at = if alone { 1.0 } else { *at };
            stops.add(vm, (n, 0), at, easing.clone(), &says, &base);
        }
        out.push((
            n,
            stops,
            part,
            state == "running" && !is_before && !is_after,
        ));
    }
    out
}
/// What an element looks like by the animations scripts have given it.
pub fn shown(p: &Page, n: NodeId) -> Option<SharedBlock> {
    p.part_ref::<Running>()?.shown.get(&n).cloned()
}
/// Finds out what is to be seen of the animations now.
fn show(vm: &mut Vm) {
    if motion::is_on(page(vm)) {
        motion::sample(vm);
        page(vm).tasks.draw();
        return;
    }
    let mut now: HashMap<NodeId, Vec<Decl>> = HashMap::new();
    for o in page(vm).part::<Running>().all.clone() {
        let (state, time) = (state(vm, o.into()), current(vm, o.into()));
        let Some(a) = vm.host_data::<Animation>(o.into()) else {
            continue;
        };
        let (rate, e) = (a.rate, a.effect);
        let Some(e) = vm.host_data::<Effect>(e) else {
            continue;
        };
        let (end, fills_before) = (e.end(), matches!(&*e.fill, "backwards" | "both"));
        let fills_after = matches!(&*e.fill, "forwards" | "both");
        let is_late = match state {
            // Held somewhere, it is nearer to one end or the other.
            "paused" => time.unwrap_or(0.0) - e.delay > (end - e.delay) / 2.0,
            _ => rate >= 0.0,
        };
        let is_seen = match (state, is_late) {
            ("idle", _) => false,
            ("finished", true) => fills_after,
            ("finished", false) => fills_before,
            ("paused", _) => {
                let t = time.unwrap_or(0.0);
                (t >= e.delay || fills_before) && (t < end || fills_after)
            }
            // What goes on for ever is still.
            _ => end.is_finite(),
        };
        if !is_seen {
            continue;
        }
        let back = match &*e.direction {
            "reverse" => true,
            "alternate" => is_late && e.iterations.ceil() % 2.0 == 0.0,
            "alternate-reverse" => !is_late || e.iterations.ceil() % 2.0 == 1.0,
            _ => false,
        };
        let block = e.ends[usize::from(is_late != back)].clone();
        let Some(n) = conv::as_node(vm, e.target) else {
            continue;
        };
        let own = now.entry(n).or_default();
        own.extend(block.borrow().list.iter().cloned());
    }
    let old = &page(vm).part::<Running>().shown;
    let is_same = |n: &NodeId, l: &Vec<Decl>| old.get(n).is_some_and(|b| b.borrow().list == *l);
    let mut stirred: Vec<NodeId> = old
        .keys()
        .filter(|n| !now.contains_key(n))
        .copied()
        .collect();
    stirred.extend(now.iter().filter(|(n, l)| !is_same(n, l)).map(|(n, _)| *n));
    if stirred.is_empty() {
        return;
    }
    let shared = |list| {
        let holds = Holds::Keyframe;
        Rc::new(RefCell::new(Block { list, holds }))
    };
    let all = now.into_iter().map(|(n, l)| (n, shared(l)));
    let all = all.collect();
    page(vm).part::<Running>().shown = all;
    crate::boxes::restyled(page(vm), &stirred);
}

// ---- Time ----

fn end_of(vm: &mut Vm, a: Value) -> f64 {
    let e = vm.host_data::<Animation>(a).map(|a| a.effect);
    let e = e.and_then(|e| vm.host_data::<Effect>(e));
    e.map_or(0.0, Effect::end)
}
fn current(vm: &mut Vm, a: Value) -> Option<f64> {
    let time = now(vm);
    let a = vm.host_data::<Animation>(a)?;
    a.held.or_else(|| Some((time - a.start?) * a.rate))
}
fn state(vm: &mut Vm, a: Value) -> &'static str {
    let Some(time) = current(vm, a) else {
        return "idle";
    };
    let end = end_of(vm, a);
    let Some(a) = vm.host_data::<Animation>(a) else {
        return "idle";
    };
    match a.start {
        None => "paused",
        Some(_) if a.rate > 0.0 && time >= end || a.rate < 0.0 && time <= 0.0 => "finished",
        Some(_) => "running",
    }
}
fn seek(vm: &mut Vm, v: Value, to: f64) -> Res<()> {
    let time = now(vm);
    let a = this(vm, v)?;
    match a.start {
        Some(_) if a.rate != 0.0 => (a.start, a.held) = (Some(time - to / a.rate), None),
        _ => a.held = Some(to),
    }
    Ok(())
}
fn change_rate(vm: &mut Vm, v: Value, rate: f64) -> Res<()> {
    let time = current(vm, v);
    this(vm, v)?.rate = rate;
    match time {
        Some(time) => seek(vm, v, time),
        None => Ok(()),
    }
}
fn set_rate(vm: &mut Vm, c: &Call) -> Res<Value> {
    this(vm, c.this)?;
    let v = c.arg(vm, 0);
    let rate = conv::double(vm, v)?;
    change_rate(vm, c.this, rate)?;
    schedule(vm, c.this)
}
fn play(vm: &mut Vm, v: Value) -> Res<Value> {
    let rate = this(vm, v)?.rate;
    let (time, end, now) = (current(vm, v), end_of(vm, v), now(vm));
    let from = match time {
        Some(t) if t > 0.0 && t < end => t,
        _ if rate < 0.0 && end.is_finite() => end,
        _ => 0.0,
    };
    let old = this(vm, v)?.finished.as_object().expect("a promise");
    if !is_pending(vm, old) {
        let fresh = vm.new_promise().into();
        this(vm, v)?.finished = fresh;
    }
    let a = this(vm, v)?;
    (a.start, a.held) = match rate == 0.0 {
        true => (Some(now), Some(from)),
        false => (Some(now - from / rate), None),
    };
    schedule(vm, v)
}
/// Sees to it that somebody looks when the animation is over.
fn schedule(vm: &mut Vm, v: Value) -> Res<Value> {
    let a = this(vm, v)?;
    let (timer, rate) = (a.timer.take(), a.rate);
    if let Some(id) = timer {
        crate::task::cancel(vm, id);
    }
    let (state, time) = (state(vm, v), current(vm, v).unwrap_or(0.0));
    let left = match state {
        "finished" => 0.0,
        "running" if rate > 0.0 => (end_of(vm, v) - time) / rate,
        "running" if rate < 0.0 => time / -rate,
        _ => f64::INFINITY,
    };
    let o = v.as_object().expect("an animation");
    let known = &mut page(vm).part::<Running>().all;
    known.retain(|&a| a != o);
    if state != "idle" {
        known.push(o);
    }
    if left.is_finite() {
        let id = crate::task::after(vm, left, over, v);
        this(vm, v)?.timer = Some(id);
    }
    show(vm);
    Ok(Value::UNDEFINED)
}
fn over(vm: &mut Vm, v: Value) -> Res<()> {
    this(vm, v)?.timer = None;
    if state(vm, v) != "finished" {
        return schedule(vm, v).map(|_| ());
    }
    let end = end_of(vm, v);
    let a = this(vm, v)?;
    a.held = Some(if a.rate > 0.0 { end } else { 0.0 });
    let (e, finished) = (a.effect, a.finished.as_object().expect("a promise"));
    // One that keeps its last state goes on having an effect.
    let stays = vm.host_data::<Effect>(e);
    if !stays.is_some_and(|e| matches!(&*e.fill, "forwards" | "both")) {
        let o = v.as_object();
        page(vm).part::<Running>().all.retain(|&a| Some(a) != o);
    }
    show(vm);
    if is_pending(vm, finished) {
        vm.resolve_promise(finished, v);
        tell(vm, v, true);
    }
    Ok(())
}
fn tell(vm: &mut Vm, v: Value, finished: bool) {
    if finished {
        crate::task::queue(vm, |vm, v| happened(vm, v, "finish"), v);
    } else {
        crate::task::queue(vm, |vm, v| happened(vm, v, "cancel"), v);
    }
}
fn happened(vm: &mut Vm, v: Value, kind: &str) -> Res<()> {
    let time = current(vm, v).map_or(Value::NULL, Value::num);
    let line = Value::num(now(vm));
    let fields = [("currentTime", time), ("timelineTime", line)];
    let e = trusted(vm, &ANIMATION_PLAYBACK_EVENT, kind, QUIET, &fields);
    let o = v.as_object().expect("an animation");
    dispatch(vm, Target::Obj(o), e).map(|_| ())
}

/// The animations of an element, or of everything in a document.
fn all_of(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = conv::this_node(vm, c)?;
    let options = c.arg(vm, 0);
    let below = !page(vm).dom.is_element(n)
        || options.is_object() && conv::member_bool(vm, options, "subtree", false)?;
    let mut out = Vec::new();
    for o in page(vm).part::<Running>().all.clone() {
        let e = vm.host_data::<Animation>(o.into()).map(|a| a.effect);
        let e = e.and_then(|e| vm.host_data::<Effect>(e));
        let Some(at) = e.and_then(|e| conv::as_node(vm, e.target)) else {
            continue;
        };
        let mut up = Some(at);
        while let Some(x) = up.filter(|&x| x != n && below) {
            up = page(vm).dom.parent(x);
        }
        if up == Some(n) {
            out.push(o.into());
        }
    }
    Ok(vm.new_array(out).into())
}
/// Writes how it ends into the `style` attribute.
fn commit(vm: &mut Vm, c: &Call) -> Res<Value> {
    let e = this(vm, c.this)?.effect;
    let Some(e) = vm.host_data::<Effect>(e) else {
        return Ok(Value::UNDEFINED);
    };
    let (target, frames) = (e.target, e.frames);
    let last = vm.list_from(frames)?.last().and_then(|f| f.as_object());
    let (Some(target), Some(last)) = (target.as_object(), last) else {
        return Ok(Value::UNDEFINED);
    };
    let style = vm.intern("style");
    let Some(style) = vm.get(target, style)?.as_object() else {
        return Ok(Value::UNDEFINED);
    };
    for key in vm.own_keys(last)? {
        // The style ignores what is not a property of it.
        let v = vm.get(last, key)?;
        if vm.has(style, key)? {
            vm.set(style, key, v)?;
        }
    }
    Ok(Value::UNDEFINED)
}

#[cfg(test)]
mod tests {
    use crate::live::{LivePage, Options};
    use crate::net::Offline;
    use std::time::Duration;

    fn page() -> LivePage {
        let net = Box::new(Offline::new());
        let mut p = LivePage::new("https://example.org/", Options::default(), net);
        p.read("<p id=x>");
        p.end();
        p
    }

    #[test]
    fn an_animation_ends_when_its_time_is_over() {
        let mut p = page();
        let code =
            "var log = []; var a = x.animate({opacity: [0, 1]}, {duration: 30, fill: 'both'});
             a.onfinish = e => log.push('event ' + e.currentTime);
             a.finished.then(b => log.push(b === a, x.getAnimations().length));
             a.playState + ' ' + a.effect.getKeyframes()[1].opacity";
        assert_eq!(p.eval(code).as_deref(), Ok("running 1"));
        p.run(Duration::from_secs(2));
        let log = p.eval("a.commitStyles(); log + ' ' + a.playState + ' ' + x.style.opacity");
        assert_eq!(log.as_deref(), Ok("true,1,event 30 finished 1"));
    }

    #[test]
    fn a_canceled_animation_never_ends() {
        let mut p = page();
        let code = "var log = []; var a = x.animate([], 30);
             a.finished.catch(e => log.push(e.name));
             a.oncancel = () => log.push('canceled'); a.cancel(); a.playState";
        assert_eq!(p.eval(code).as_deref(), Ok("idle"));
        p.run(Duration::from_secs(2));
        assert_eq!(p.eval("log.join()").as_deref(), Ok("AbortError,canceled"));
    }

    #[test]
    fn what_a_script_animates_is_seen_at_its_end_for_as_long_as_it_lasts() {
        let mut p = page();
        let code = "x.style.opacity = 0; const o = () => getComputedStyle(x).opacity;
             var seen = [], b = x.animate({opacity: [0, 0.5]}, {duration: 20, fill: 'forwards'});
             seen.push(o()); b.cancel(); seen.push(o());
             var c = x.animate([{opacity: 0}, {opacity: 1}], 30); seen.push(o());
             c.onfinish = () => seen.push(o()); seen.join()";
        assert_eq!(p.eval(code).as_deref(), Ok("0.5,0,1"));
        p.run(Duration::from_secs(2));
        assert_eq!(p.eval("seen.join()").as_deref(), Ok("0.5,0,1,0"));
    }
}
