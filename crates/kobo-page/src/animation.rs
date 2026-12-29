//! `element.animate()` and what belongs to it.
//!
//! Electronic ink shows no movement, so what an animation comes to is seen at
//! once, for as long as it lasts. It keeps time all the same: scripts wait for
//! its end to go on.

use crate::conv;
use crate::css::cascade::Key;
use crate::css::decl::{block_of, Block, Decl, Holds};
use crate::css::easing::Easing;
use crate::css::matching::Source;
use crate::css::motion::{self, steered, Steer};
use crate::css::moving::{self, Joins, Step, Times};
use crate::css::objects::SharedBlock;
use crate::error::exception;
use crate::event::{dispatch, trusted, Target, EVENT_TARGET, QUIET};
use crate::handler;
use crate::idl::{
    construct, illegal_this, new_object, op, ro, rw, this_single, Interface, INTERFACE,
};
use crate::kinds::ANIMATION_PLAYBACK_EVENT;
use crate::page::{moment, page, Page, Part};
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
    easing: String,
    /// The pseudo-element of the target that is moved in its place. What is
    /// made for a while beside an element, as when one view of a page passes
    /// into another, is not there to be moved, and the element is not to move
    /// for it.
    beside: Option<Rc<str>>,
    /// What the keyframes say, in the order of their places.
    steps: Rc<Vec<Step>>,
    /// What a keyframe is to what is under it unless it says so itself.
    joins: Joins,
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
    /// What the keyframe at the start or at the end says. One alone is where it
    /// goes, from what is there.
    fn end_step(&self, is_late: bool) -> SharedBlock {
        let step = match is_late {
            true => self.steps.last(),
            false => self.steps.first().filter(|_| self.steps.len() > 1),
        };
        match step.map(|s| &s.says) {
            Some(Source::Inline(b)) => b.clone(),
            _ => SharedBlock::default(),
        }
    }
    fn times(&self) -> Times {
        Times {
            delay: self.delay,
            duration: self.duration,
            count: self.iterations,
            direction: self.direction.clone(),
            fills: [
                matches!(&*self.fill, "backwards" | "both"),
                matches!(&*self.fill, "forwards" | "both"),
            ],
        }
    }
}

/// A movement of a style sheet, as [`crate::css::motion`] knows it.
#[derive(Clone)]
pub struct OfSheet {
    pub key: Key,
    /// Of the animation, or of the property of a transition.
    pub name: Rc<str>,
    pub is_transition: bool,
    /// The style sheets have the say in it still. What they do not name any
    /// more is like an animation that a script has made.
    pub is_on: bool,
    /// Where it comes among others of its kind: the state of the page that a
    /// transition began in, and the place of an animation in the list.
    pub place: u64,
}
/// What an animation of a style sheet goes by.
pub struct Model {
    pub delay: f64,
    pub duration: f64,
    pub iterations: f64,
    pub fill: String,
    pub direction: String,
    pub easing: String,
}
/// A keyframe of a style sheet.
pub struct Frame {
    /// From 0 to 1.
    pub at: f64,
    pub easing: String,
    /// Values by the names that scripts have for the properties.
    pub says: Vec<(String, String)>,
}

struct Animation {
    /// How many there were before it.
    order: u64,
    sheet: Option<Box<OfSheet>>,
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
    /// Those that go on or are to be seen, with what they move. They live as
    /// long as that does, whether or not a script still knows of them.
    held: Vec<(Obj, Obj)>,
    made: u64,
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
    fn trace_more(&self, m: &mut Marker) -> bool {
        let mut more = false;
        for &(a, target) in &self.held {
            if !m.has_object(a) && m.has_object(target) {
                m.object(a);
                more = true;
            }
        }
        more
    }
    fn freed(&mut self, gone: &dyn Fn(NodeId) -> bool) {
        self.shown.retain(|n, _| !gone(*n));
    }
    fn swept(&mut self, m: &Marker) {
        self.all.retain(|&a| m.has_object(a));
        self.held.retain(|&(a, _)| m.has_object(a));
    }
}

static TIMELINE: Interface = Interface {
    name: "DocumentTimeline",
    attrs: &[ro("currentTime", |vm, c| {
        this_single(vm, c, &TIMELINE)?;
        Ok(Value::num(moment(vm)))
    })],
    ..INTERFACE
};
static KEYFRAME_EFFECT: Interface = Interface {
    name: "KeyframeEffect",
    make: Some((2, |vm, c| {
        let (target, frames, options) = (c.arg(vm, 0), c.arg(vm, 1), c.arg(vm, 2));
        let beside = part_asked_for(vm, options)?;
        let mut data = new_effect(vm, target, frames, options)?;
        data.beside = beside;
        construct(vm, c, &KEYFRAME_EFFECT, data)
    })),
    attrs: &[
        rw(
            "target",
            |vm, c| Ok(effect(vm, c.this)?.target),
            |vm, c| {
                effect(vm, c.this)?;
                let mut v = c.arg(vm, 0);
                if v.is_nullish() {
                    v = Value::NULL;
                } else {
                    conv::element(vm, v)?;
                }
                effect(vm, c.this)?.target = v;
                show(vm);
                Ok(Value::UNDEFINED)
            },
        ),
        rw(
            "pseudoElement",
            |vm, c| {
                let beside = effect(vm, c.this)?.beside.clone();
                Ok(beside.map_or(Value::NULL, |t| vm.new_str(&t)))
            },
            |vm, c| {
                effect(vm, c.this)?;
                let v = c.arg(vm, 0);
                let beside = part_named(vm, v)?;
                effect(vm, c.this)?.beside = beside;
                show(vm);
                Ok(Value::UNDEFINED)
            },
        ),
    ],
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
            let joins = effect(vm, c.this)?.joins;
            let steps = steps_of(vm, frames, joins)?;
            let e = effect(vm, c.this)?;
            (e.frames, e.steps) = (frames, steps);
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
            (new.target, new.frames, new.steps) = (e.target, e.frames, e.steps.clone());
            new.joins = e.joins;
            new.beside = e.beside.clone();
            *e = new;
            // Whoever goes by it may be over sooner now, or go on.
            for o in page(vm).part::<Running>().all.clone() {
                let own = vm.host_data::<Animation>(o.into()).map(|a| a.effect);
                if own.is_some_and(|e| e.as_object() == c.this.as_object()) {
                    schedule(vm, o.into())?;
                }
            }
            show(vm);
            Ok(Value::UNDEFINED)
        }),
    ],
    ..INTERFACE
};
fn timing(vm: &mut Vm, c: &Call) -> Res<Value> {
    let e = effect(vm, c.this)?;
    let (delay, long, many, end) = (e.delay, e.duration, e.iterations, e.end());
    let (fill, way, even) = (e.fill.clone(), e.direction.clone(), e.easing.clone());
    let (fill, way, even) = (vm.new_str(&fill), vm.new_str(&way), vm.new_str(&even));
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
            let start = moment(vm) - to / rate;
            let a = this(vm, c.this)?;
            (a.start, a.held) = (Some(start), Some(to));
            schedule(vm, c.this)
        }),
        op("cancel", 0, |vm, c| {
            this(vm, c.this)?;
            if state(vm, c.this) == "idle" {
                return Ok(Value::UNDEFINED);
            }
            end(vm, c.this)?;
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

static CSS_ANIMATION: Interface = Interface {
    name: "CSSAnimation",
    parent: Some(&ANIMATION),
    attrs: &[ro("animationName", |vm, c| name_of(vm, c, false))],
    ..INTERFACE
};
static CSS_TRANSITION: Interface = Interface {
    name: "CSSTransition",
    parent: Some(&ANIMATION),
    attrs: &[ro("transitionProperty", |vm, c| name_of(vm, c, true))],
    ..INTERFACE
};
fn name_of(vm: &mut Vm, c: &Call, is_transition: bool) -> Res<Value> {
    let of = this(vm, c.this)?.sheet.as_ref();
    match of.filter(|s| s.is_transition == is_transition) {
        Some(s) => {
            let name = s.name.clone();
            Ok(vm.new_str(&name))
        }
        None => illegal_this(vm),
    }
}

pub fn install(vm: &mut Vm) {
    let all = [
        &TIMELINE,
        &KEYFRAME_EFFECT,
        &ANIMATION,
        &CSS_ANIMATION,
        &CSS_TRANSITION,
    ];
    for i in all {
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
    let proto = crate::idl::install(vm, &crate::document::SHADOW_ROOT);
    crate::idl::members(vm, proto, &[], &methods[1..]);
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

/// One keyframe as a script gives it: its place, how it goes on, how it joins
/// what is under it, and the properties with their values.
#[derive(Default)]
struct Given {
    at: Option<f64>,
    easing: Option<String>,
    joins: Option<Value>,
    says: Vec<(kobo_js::atom::Atom, Value)>,
}
/// The keyframes as a list of objects that have all there is to say of each.
/// They may be given as an object that has a list of values for each property.
fn read_frames(vm: &mut Vm, v: Value) -> Res<Value> {
    let Some(o) = v.as_object() else {
        if v.is_nullish() {
            return Ok(vm.new_array(Vec::new()).into());
        }
        return Err(vm.type_error("Keyframes are objects."));
    };
    let many = vm.get(o, kobo_js::atom::sym::ITERATOR)?;
    let mut all: Vec<Given> = Vec::new();
    // Where each is. Those that a script leaves out are spread evenly.
    let mut places: Vec<f64> = Vec::new();
    if vm.is_callable(many) {
        for v in conv::sequence(vm, v)? {
            let mut one = Given::default();
            if let Some(o) = v.as_object() {
                for key in vm.own_keys(o)? {
                    let v = vm.get(o, key)?;
                    vm.root(v);
                    read_one(vm, &mut one, key, v)?;
                }
            } else if !v.is_nullish() {
                return Err(vm.type_error("Keyframes are objects."));
            }
            all.push(one);
        }
    } else {
        let (mut offsets, mut ways, mut joins) = (Vec::new(), Vec::new(), Vec::new());
        for key in vm.own_keys(o)? {
            let v = vm.get(o, key)?;
            vm.root(v);
            let list = match v.is_object() {
                true => conv::sequence(vm, v)?,
                false => vec![v],
            };
            for v in &list {
                vm.root(*v);
            }
            match &*vm.heap.atoms.text(key).to_string() {
                "offset" => offsets = list,
                "easing" => ways = list,
                "composite" => joins = list,
                name if crate::css::style::sheet_name(name).is_none() => {}
                _ => {
                    let last = (list.len() - usize::from(!list.is_empty())) as f64;
                    for (i, v) in list.into_iter().enumerate() {
                        let at = if last == 0.0 { 1.0 } else { i as f64 / last };
                        let place = places.iter().position(|p| *p >= at);
                        let place = place.unwrap_or(places.len());
                        if places.get(place) != Some(&at) {
                            places.insert(place, at);
                            all.insert(place, Given::default());
                        }
                        all[place].says.push((key, v));
                    }
                }
            }
        }
        let names = ["offset", "easing", "composite"].map(|n| vm.intern(n));
        for (i, one) in all.iter_mut().enumerate() {
            let easing = ways.get(i % ways.len().max(1)).copied();
            let joins = joins.get(i % joins.len().max(1)).copied();
            for (key, v) in names.iter().zip([offsets.get(i).copied(), easing, joins]) {
                if let Some(v) = v {
                    read_one(vm, one, *key, v)?;
                }
            }
        }
    }
    let mut furthest = 0.0;
    for at in all.iter().filter_map(|g| g.at) {
        if !(furthest..=1.0).contains(&at) {
            return Err(vm.type_error("Keyframes are not in the order of their places."));
        }
        furthest = at;
    }
    let places = spread(&all.iter().map(|g| g.at).collect::<Vec<_>>());
    let mut out: Vec<Value> = Vec::with_capacity(all.len());
    for (one, at) in all.into_iter().zip(places) {
        let easing = vm.new_str(one.easing.as_deref().unwrap_or("linear"));
        vm.root(easing);
        let usual = vm.new_str("auto");
        vm.root(usual);
        let first = [
            ("offset", one.at.map_or(Value::NULL, Value::num)),
            ("computedOffset", Value::num(at)),
            ("easing", easing),
            ("composite", one.joins.unwrap_or(usual)),
        ];
        let o = conv::dict(vm, &first);
        vm.root(o.into());
        for (key, v) in one.says {
            vm.create_data_or_throw(o, key, v)?;
        }
        out.push(o.into());
    }
    Ok(vm.new_array(out).into())
}
fn read_one(vm: &mut Vm, one: &mut Given, key: kobo_js::atom::Atom, v: Value) -> Res<()> {
    let name = vm.heap.atoms.text(key).to_string();
    match &*name {
        "offset" if v.is_nullish() => {}
        "offset" => one.at = Some(conv::double(vm, v)?),
        "easing" => one.easing = Some(easing_named(vm, v)?),
        "composite" => {
            let t = vm.to_text(v)?.to_string();
            if t != "auto" {
                joins_named(vm, v)?;
            }
            let t = vm.new_str(&t);
            vm.root(t);
            one.joins = Some(t);
        }
        "computedOffset" => {}
        name => {
            // Others may have names of their own in it.
            if v.is_nullish() || crate::css::style::sheet_name(name).is_none() {
                return Ok(());
            }
            let t = vm.to_text(v)?.to_string();
            let t = vm.new_str(&t);
            vm.root(t);
            one.says.push((key, t));
        }
    }
    Ok(())
}
/// The places of keyframes, those between that have none evenly spread.
fn spread(given: &[Option<f64>]) -> Vec<f64> {
    let Some(last) = given.len().checked_sub(1) else {
        return Vec::new();
    };
    let mut all = given.to_vec();
    if last > 0 {
        all[0] = all[0].or(Some(0.0));
    }
    all[last] = all[last].or(Some(1.0));
    let mut out: Vec<f64> = Vec::with_capacity(all.len());
    let mut before = 0.0;
    while let Some(at) = all.get(out.len()) {
        if let Some(at) = at {
            before = *at;
            out.push(*at);
            continue;
        }
        let from = out.len();
        let open = all[from..].iter().take_while(|p| p.is_none()).count();
        let after = all.get(from + open).copied().flatten().unwrap_or(1.0);
        let one = (after - before) / (open + 1) as f64;
        out.extend((1..=open).map(|n| before + one * n as f64));
    }
    out
}
fn easing_named(vm: &mut Vm, v: Value) -> Res<String> {
    let t = vm.to_text(v)?.to_string();
    let read = crate::css::decl::parse(
        crate::css::props::Prop::Long(crate::css::props::id("transition-timing-function")),
        &t,
    );
    match read.as_deref() {
        Some([(_, v)]) if Easing::read(v.shown()).is_some() => Ok(v.shown().to_string()),
        _ => Err(vm.type_error("This is not a way to go from one keyframe to the next.")),
    }
}
fn joins_named(vm: &mut Vm, v: Value) -> Res<Joins> {
    let t = vm.to_text(v)?.to_string();
    match Joins::read(&t) {
        Some(j) => Ok(j),
        None => Err(vm.type_error("Keyframes replace, add or accumulate.")),
    }
}
fn new_effect(vm: &mut Vm, target: Value, frames: Value, options: Value) -> Res<Effect> {
    let frames = read_frames(vm, frames)?;
    vm.root(frames);
    let mut joins = Joins::Replace;
    if options.is_object() {
        if let Some(v) = conv::member(vm, options, "composite")? {
            joins = joins_named(vm, v)?;
        }
    }
    let steps = steps_of(vm, frames, joins)?;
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
        easing: "linear".into(),
        beside: None,
        steps,
        joins,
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
        e.easing = easing_named(vm, v)?;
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
    let known = page(vm).part::<Running>();
    known.made += 1;
    Animation {
        order: known.made,
        sheet: None,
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
/// `pseudoElement` of the options, in its usual spelling.
fn part_asked_for(vm: &mut Vm, options: Value) -> Res<Option<Rc<str>>> {
    if !options.is_object() {
        return Ok(None);
    }
    match conv::member(vm, options, "pseudoElement")? {
        Some(v) => part_named(vm, v),
        None => Ok(None),
    }
}
fn part_named(vm: &mut Vm, v: Value) -> Res<Option<Rc<str>>> {
    if v.is_nullish() {
        return Ok(None);
    }
    let t = conv::text(vm, v)?.to_str().to_string();
    match crate::css::style::part_named(&t).filter(|_| t.starts_with(':')) {
        Some(e) => Ok(Some(e.to_string().into())),
        None => Err(crate::error::dom_error(
            vm,
            "SyntaxError",
            "This is not a pseudo-element.",
        )),
    }
}
/// Puts an end to an animation, as `cancel()` does.
fn end(vm: &mut Vm, v: Value) -> Res<()> {
    // The event tells how far it was.
    let was = current(vm, v).unwrap_or(0.0);
    let a = this(vm, v)?;
    (a.start, a.held) = (None, None);
    let old = a.finished.as_object().expect("a promise");
    if is_pending(vm, old) {
        let why = exception(vm, "AbortError", "The animation was canceled.");
        mark_handled(vm, old);
        vm.reject_promise(old, why);
    }
    let fresh = vm.new_promise().into();
    this(vm, v)?.finished = fresh;
    schedule_from(vm, v, was)?;
    tell(vm, v, false);
    Ok(())
}
fn animate(vm: &mut Vm, c: &Call) -> Res<Value> {
    conv::this_element(vm, c)?;
    let (frames, options) = (c.arg(vm, 0), c.arg(vm, 1));
    let beside = part_asked_for(vm, options)?;
    let mut data = new_effect(vm, c.this, frames, options)?;
    data.beside = beside;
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

/// What the keyframes say about styles. They are as [`read_frames`] leaves
/// them.
fn steps_of(vm: &mut Vm, frames: Value, joins: Joins) -> Res<Rc<Vec<Step>>> {
    let mut out: Vec<Step> = Vec::new();
    for frame in vm.list_from(frames)? {
        let Some(o) = frame.as_object() else {
            continue;
        };
        let (mut text, mut at) = (String::new(), 0.0);
        let (mut easing, mut own) = (Easing::LINEAR, joins);
        for key in vm.own_keys(o)? {
            let name = vm.heap.atoms.text(key).to_string();
            let v = vm.get(o, key)?;
            match &*name {
                "computedOffset" => at = conv::double(vm, v)?,
                "easing" => {
                    let v = vm.to_text(v)?.to_string();
                    easing = Easing::read(&v).unwrap_or(easing);
                }
                "composite" => {
                    let v = vm.to_text(v)?.to_string();
                    own = Joins::read(&v).unwrap_or(own);
                }
                "offset" => {}
                _ => {
                    let Some(name) = crate::css::style::sheet_name(&name) else {
                        continue;
                    };
                    let v = vm.to_text(v)?.to_string();
                    // One value may not begin another declaration.
                    if !v.contains([';', '{', '}']) {
                        text.push_str(&format!("{name}:{v};"));
                    }
                }
            }
        }
        out.push(Step {
            at,
            easing: Rc::new(easing),
            joins: own,
            says: Source::Inline(Rc::new(RefCell::new(block_of(&text, Holds::Keyframe)))),
        });
    }
    Ok(Rc::new(out))
}
/// The effects that scripts have made for an element, at this moment, those
/// that came first having the least to say.
pub fn effects_on(vm: &mut Vm, k: Key) -> Vec<moving::Effect> {
    if !is_any(page(vm)) {
        return Vec::new();
    }
    let part = crate::css::cascade::pseudo_name(vm, k.1).map(|p| p.to_string());
    let mut out = Vec::new();
    for o in page(vm).part::<Running>().all.clone() {
        let time = current(vm, o.into());
        let Some(a) = vm.host_data::<Animation>(o.into()) else {
            continue;
        };
        if a.sheet.as_ref().is_some_and(|s| s.is_on) {
            continue;
        }
        let (order, goes_back, e) = (a.order, a.rate < 0.0, a.effect);
        let Some(e) = vm.host_data::<Effect>(e) else {
            continue;
        };
        if e.beside.as_deref() != part.as_deref() {
            continue;
        }
        let Some((progress, is_before)) = time.and_then(|t| e.times().progress(t, goes_back))
        else {
            continue;
        };
        let easing = Easing::read(&e.easing).unwrap_or(Easing::LINEAR);
        let (target, steps) = (e.target, e.steps.clone());
        if conv::as_node(vm, target) == Some(k.0) {
            let progress = easing.at(progress, is_before);
            out.push((order, moving::Effect { steps, progress }));
        }
    }
    out.sort_by_key(|x| x.0);
    out.into_iter().map(|x| x.1).collect()
}
/// Whether scripts have made any animation that is not over.
pub fn is_any(p: &Page) -> bool {
    p.part_ref::<Running>().is_some_and(|r| !r.all.is_empty())
}
/// How far an animation is, its delay counted.
pub fn time_of(vm: &mut Vm, o: Obj) -> Option<f64> {
    current(vm, o.into())
}
/// What scripts have given movement, with its keyframes, which part of the way
/// each is at, and whether it goes on.
pub fn at_now(vm: &mut Vm) -> Vec<(Key, motion::Stops, f64, bool)> {
    let mut out = Vec::new();
    let Some(all) = page(vm).part_ref::<Running>().map(|r| r.all.clone()) else {
        return Vec::new();
    };
    for o in all {
        let runs = state(vm, o.into()) == "running";
        let time = current(vm, o.into());
        let (Some(a), Some(time)) = (vm.host_data::<Animation>(o.into()), time) else {
            continue;
        };
        let (order, goes_back) = (a.order, a.rate < 0.0);
        let (effect, sheet) = (a.effect, a.sheet.clone());
        // The styles see to their own until a script takes one from them.
        if let Some(s) = sheet.as_ref().filter(|s| s.is_on) {
            if !motion::is_steered(vm, s) {
                continue;
            }
        }
        let Some(e) = vm.host_data::<Effect>(effect) else {
            continue;
        };
        if sheet.is_none() && e.beside.is_some() {
            continue;
        }
        let Some((part, is_before)) = e.times().progress(time, goes_back) else {
            continue;
        };
        let runs = runs && !is_before && time < e.end();
        let easing = Easing::read(&e.easing).unwrap_or(Easing::LINEAR);
        let part = easing.at(part, is_before);
        let (target, steps) = (e.target, e.steps.clone());
        let Some(n) = conv::as_node(vm, target) else {
            continue;
        };
        if !crate::css::cascade::is_styled(vm, n) {
            continue;
        }
        let k = sheet.map_or((n, 0), |s| s.key);
        out.push((order, (k, motion::Stops::of(vm, k, &steps), part, runs)));
    }
    out.sort_by_key(|x| x.0);
    out.into_iter().map(|x| x.1).collect()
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
    let mut held = Vec::new();
    for o in page(vm).part::<Running>().all.clone() {
        let (state, time) = (state(vm, o.into()), current(vm, o.into()));
        let Some(a) = vm.host_data::<Animation>(o.into()) else {
            continue;
        };
        // The styles of an element see to those of style sheets.
        if a.sheet.as_ref().is_some_and(|s| s.is_on) {
            continue;
        }
        let (rate, e) = (a.rate, a.effect);
        let Some(e) = vm.host_data::<Effect>(e).filter(|e| e.beside.is_none()) else {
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
        if is_seen || matches!(state, "paused" | "running") {
            held.extend(e.target.as_object().map(|t| (o, t)));
        }
        if !is_seen {
            continue;
        }
        let back = match &*e.direction {
            "reverse" => true,
            "alternate" => is_late && e.iterations.ceil() % 2.0 == 0.0,
            "alternate-reverse" => !is_late || e.iterations.ceil() % 2.0 == 1.0,
            _ => false,
        };
        let block = e.end_step(is_late != back);
        let Some(n) = conv::as_node(vm, e.target) else {
            continue;
        };
        let own = now.entry(n).or_default();
        own.extend(block.borrow().list.iter().cloned());
    }
    page(vm).part::<Running>().held = held;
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
    let time = moment(vm);
    let a = vm.host_data::<Animation>(a)?;
    let on = a.held.or_else(|| Some((time - a.start?) * a.rate));
    on.map(crate::css::moving::whole_steps)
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
    let time = moment(vm);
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
    let (time, end, now) = (current(vm, v), end_of(vm, v), moment(vm));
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
/// A script has an animation go on in another way.
fn schedule(vm: &mut Vm, v: Value) -> Res<Value> {
    let time = current(vm, v).unwrap_or(0.0);
    schedule_from(vm, v, time)
}
fn schedule_from(vm: &mut Vm, v: Value, time: f64) -> Res<Value> {
    let sheet = this(vm, v)?.sheet.clone().filter(|s| s.is_on);
    if let Some(of) = sheet {
        let to = Steer {
            state: state(vm, v),
            time,
            rate: this(vm, v)?.rate,
        };
        // A transition that has no way to go on is gone.
        if of.is_transition && to.state == "idle" {
            is_done(vm, v.as_object().expect("an animation"));
        }
        steered(vm, &of, &to);
    }
    wait(vm, v)
}
/// Sees to it that somebody looks when the animation is over.
fn wait(vm: &mut Vm, v: Value) -> Res<Value> {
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
        return wait(vm, v).map(|_| ());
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
    let line = Value::num(moment(vm));
    let fields = [("currentTime", time), ("timelineTime", line)];
    let e = trusted(vm, &ANIMATION_PLAYBACK_EVENT, kind, QUIET, &fields);
    let o = v.as_object().expect("an animation");
    dispatch(vm, Target::Obj(o), e).map(|_| ())
}

/// Whether an animation has a say in what is seen now, or will have one by
/// itself.
fn is_relevant(vm: &mut Vm, a: Value) -> bool {
    let Some(time) = current(vm, a) else {
        return false;
    };
    let Some(Animation { effect, rate, .. }) = vm.host_data::<Animation>(a) else {
        return false;
    };
    let (rate, e) = (*rate, *effect);
    let Some(e) = vm.host_data::<Effect>(e) else {
        return false;
    };
    let (from, to) = (e.delay.min(e.end()).max(0.0), e.end());
    let is_before = time < from || rate < 0.0 && time == from;
    let is_after = time > to || rate >= 0.0 && time == to;
    if is_before {
        return rate > 0.0 || matches!(&*e.fill, "backwards" | "both");
    }
    if is_after {
        return rate < 0.0 || matches!(&*e.fill, "forwards" | "both");
    }
    true
}
/// The animations of an element, or of everything in a document or a shadow
/// tree.
fn all_of(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = conv::this_node(vm, c)?;
    let options = c.arg(vm, 0);
    let is_element = page(vm).dom.is_element(n);
    let part = match is_element {
        true => part_asked_for(vm, options)?,
        false => None,
    };
    let below =
        !is_element || options.is_object() && conv::member_bool(vm, options, "subtree", false)?;
    crate::css::motion::meet(vm, n, below || part.is_some());
    let mut out: Vec<(Obj, NodeId, Option<Rc<str>>)> = Vec::new();
    for o in page(vm).part::<Running>().all.clone() {
        let e = vm.host_data::<Animation>(o.into()).map(|a| a.effect);
        let e = e.and_then(|e| vm.host_data::<Effect>(e));
        let Some((at, beside)) = e.map(|e| (e.target, e.beside.clone())) else {
            continue;
        };
        let Some(at) = conv::as_node(vm, at) else {
            continue;
        };
        let is_asked = match &part {
            Some(p) => at == n && beside.as_ref() == Some(p),
            None if at == n => below || beside.is_none(),
            None => below && page(vm).dom.ancestors(at).any(|x| x == n),
        };
        if is_asked && is_relevant(vm, o.into()) {
            out.push((o, at, beside));
        }
    }
    // Transitions come first, then the animations of style sheets, each kind in
    // the order of the elements, and then the others as they were made.
    let mut nodes: Vec<NodeId> = out.iter().map(|x| x.1).collect();
    page(vm).dom.sort(&mut nodes, |&n| n);
    let places: HashMap<NodeId, usize> =
        nodes.into_iter().enumerate().map(|(i, n)| (n, i)).collect();
    out.sort_by_cached_key(|(o, at, beside)| {
        let a = vm.host_data::<Animation>((*o).into()).expect("just seen");
        let at = places[at];
        let part = match beside.as_deref() {
            None => 0,
            Some("::marker") => 1,
            Some("::before") => 2,
            Some("::after") => 4,
            Some(_) => 3,
        };
        let none = || Rc::from("");
        match a.sheet.as_ref().filter(|s| s.is_on) {
            Some(s) if s.is_transition => (0, s.place, at, part, 0, s.name.clone()),
            Some(s) => (1, 0, at, part, s.place, none()),
            None => (2, a.order, 0, 0, 0, none()),
        }
    });
    let out = out.into_iter().map(|x| x.0.into()).collect();
    Ok(vm.new_array(out).into())
}

// ---- Those of style sheets ----

/// Makes the object of a movement that began at a time of the page.
pub fn of_sheet(
    vm: &mut Vm,
    of: OfSheet,
    model: Model,
    frames: &[Frame],
    [start, now]: [f64; 2],
    is_paused: bool,
) -> Obj {
    let mark = vm.mark();
    let mut all = Vec::new();
    for f in frames {
        let (easing, usual) = (vm.new_str(&f.easing), vm.new_str("auto"));
        vm.root(easing);
        vm.root(usual);
        let at = Value::num(f.at);
        let first = [
            ("offset", at),
            ("computedOffset", at),
            ("easing", easing),
            ("composite", usual),
        ];
        let one = conv::dict(vm, &first);
        vm.root(one.into());
        for (name, v) in &f.says {
            let v = vm.new_str(v);
            vm.def_value(one, name, v, kobo_js::shape::attr::ALL);
        }
        all.push(one.into());
    }
    let frames: Value = vm.new_array(all).into();
    vm.root(frames);
    let target = crate::page::wrap(vm, of.key.0);
    vm.root(target);
    let part = crate::css::cascade::pseudo_name(vm, of.key.1);
    let steps = steps_of(vm, frames, Joins::Replace).unwrap_or_default();
    let data = Effect {
        target,
        frames,
        delay: model.delay,
        duration: model.duration,
        iterations: model.iterations,
        fill: model.fill,
        direction: model.direction,
        easing: model.easing,
        beside: part.map(|p| p.to_string().into()),
        steps,
        joins: Joins::Replace,
    };
    let e = new_object(vm, &KEYFRAME_EFFECT, data).into();
    let mut data = new_animation(vm, e);
    vm.root(data.id);
    let kind = match of.is_transition {
        true => &CSS_TRANSITION,
        false => &CSS_ANIMATION,
    };
    data.sheet = Some(Box::new(of));
    set_going(&mut data, start, now, is_paused);
    let o = new_object(vm, kind, data);
    _ = wait(vm, o.into());
    vm.release(mark);
    vm.root(o.into());
    o
}
/// Both times are of one look at the clock. One that is held from the start
/// stood a little after it otherwise, by what it took to come here.
fn set_going(a: &mut Animation, start: f64, now: f64, is_paused: bool) {
    (a.start, a.held) = match is_paused {
        true => (None, Some((now - start).max(0.0))),
        false => (Some(start), None),
    };
}
/// The style sheets give one other times, or hold it.
pub fn retimed(vm: &mut Vm, o: Obj, model: Model, [start, now]: [f64; 2], is_paused: bool) {
    let Some(a) = vm.host_data_mut::<Animation>(o.into()) else {
        return;
    };
    match (is_paused, a.held) {
        // It stays where it was held.
        (true, Some(_)) => {}
        _ => set_going(a, start, now, is_paused),
    }
    let e = a.effect;
    if let Some(e) = vm.host_data_mut::<Effect>(e) {
        (e.delay, e.duration, e.iterations) = (model.delay, model.duration, model.iterations);
        (e.fill, e.direction) = (model.fill, model.direction);
    }
    _ = wait(vm, o.into());
}
/// The style sheets have nothing more to say about one.
pub fn is_done(vm: &mut Vm, o: Obj) {
    if let Some(s) = vm
        .host_data_mut::<Animation>(o.into())
        .and_then(|a| a.sheet.as_mut())
    {
        s.is_on = false;
    }
}
/// They do not name it any more, so it ends where it is.
pub fn let_go(vm: &mut Vm, o: Obj) {
    is_done(vm, o);
    if state(vm, o.into()) != "idle" {
        _ = end(vm, o.into());
    }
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
        let options = Options {
            fonts: Some(std::rc::Rc::new(kobo_flow::Average)),
            ..Options::default()
        };
        let mut p = LivePage::new("https://example.org/", options, net);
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
        let code = "x.style.height = 0; const o = () => x.offsetHeight;
             var seen = [], b = x.animate({height: ['0px', '5px']}, {duration: 20, fill: 'forwards'});
             seen.push(o()); b.cancel(); seen.push(o());
             var c = x.animate([{height: '0px'}, {height: '10px'}], 30); seen.push(o());
             c.onfinish = () => seen.push(o()); seen.join()";
        assert_eq!(p.eval(code).as_deref(), Ok("5,0,10"));
        p.run(Duration::from_secs(2));
        assert_eq!(p.eval("seen.join()").as_deref(), Ok("5,0,10,0"));
    }

    #[test]
    fn a_script_is_told_how_far_an_animation_is() {
        let mut p = page();
        let code = "const s = getComputedStyle(x), out = [];
             const at = (frames, options, name) => {
                 const a = x.animate(frames, {duration: 100, ...options}); a.pause();
                 a.currentTime = 50; out.push(s[name]); a.cancel() };
             x.style.cssText = 'opacity: 0.2; font-size: 10px';
             at({opacity: [0, 0.5]}, {}, 'opacity');
             at({opacity: 0.6}, {}, 'opacity');
             at({opacity: [0, 0.5]}, {easing: 'steps(1, start)'}, 'opacity');
             at({opacity: [0.1, 0.3]}, {composite: 'add'}, 'opacity');
             at([{opacity: 0}, {opacity: 1, offset: 0.25}, {opacity: 0}], {}, 'opacity');
             at({transform: ['none', 'translateX(1em)']}, {}, 'transform');
             at({display: ['none', 'block']}, {}, 'display');
             at({color: ['#000', '#646464']}, {}, 'color');
             out.push(s.opacity); out.join('|')";
        assert_eq!(
            p.eval(code).as_deref(),
            Ok("0.25|0.4|0.5|0.4|0.666667|matrix(1, 0, 0, 1, 5, 0)|block|rgb(50, 50, 50)|0.2")
        );
    }
    #[test]
    fn keyframes_are_read_with_their_places_and_ways() {
        let mut p = page();
        let code = "const e = new KeyframeEffect(x, {opacity: [0, 1, 0.5], easing: ['ease', 'linear'],
                 width: ['1px', '2px'], none: 3}, {easing: 'ease-in', composite: 'add'});
             const all = e.getKeyframes().map(f => [f.offset, f.computedOffset, f.easing, f.composite,
                 f.opacity, f.width].join(' '));
             for (const wrong of [[{offset: 2}], [{offset: 0.5}, {offset: 0.2}], [{easing: 'fast'}],
                 {composite: 'more', opacity: 1}])
                 try { new KeyframeEffect(x, wrong); } catch (x) { all.push(x.name); }
             all.push(e.getTiming().easing); all.join('|')";
        assert_eq!(
            p.eval(code).as_deref(),
            Ok(
                " 0 ease auto 0 1px| 0.5 linear auto 1 | 1 ease auto 0.5 2px\
                |TypeError|TypeError|TypeError|TypeError|ease-in"
            )
        );
    }

    #[test]
    fn an_effect_moves_what_a_script_gives_it_later() {
        let mut p = page();
        let code = "x.style.opacity = 0; const o = () => getComputedStyle(x).opacity;
             const e = new KeyframeEffect(null, {opacity: [0, 0.5]}, {duration: 1, fill: 'both'});
             const a = new Animation(e); a.play(); a.finish(); const seen = [o()];
             e.target = x; seen.push(o()); e.pseudoElement = '::BEFORE';
             seen.push(o(), e.pseudoElement); e.pseudoElement = null; seen.push(o());
             for (const wrong of [() => e.target = 1, () => e.pseudoElement = 'before'])
                 try { wrong(); } catch (x) { seen.push(x.name); }
             seen.join()";
        let seen = "0,0.5,0,::before,0.5,TypeError,SyntaxError";
        assert_eq!(p.eval(code).as_deref(), Ok(seen));
    }
}
