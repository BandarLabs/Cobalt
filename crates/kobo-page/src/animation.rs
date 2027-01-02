//! `element.animate()` and what belongs to it.
//!
//! Electronic ink shows no movement, so what an animation comes to is seen at
//! once, for as long as it lasts. It keeps time all the same: scripts wait for
//! its end to go on.

use crate::conv;
use crate::css::cascade::Key;
use crate::css::decl::{block_of, Block, Decl, Holds, Name};
use crate::css::easing::Easing;
use crate::css::matching::Source;
use crate::css::motion;
use crate::css::moving::{self, Joins, Rank, Step, Times};
use crate::css::objects::SharedBlock;
use crate::css::props;
use crate::event::EVENT_TARGET;
use crate::handler;
use crate::idl::{construct, illegal_this, new_object, op, ro, rw, Interface, INTERFACE};
use crate::page::{page, wrap, Page, Part};
use crate::timelines::{self, Edge, Place};
use kobo_dom::{ns, NodeId};
use kobo_js::data::HostData;
use kobo_js::{Call, Marker, Obj, Res, Value, Vm};
use playing::Waits;
use replaced::Replaced;
use std::any::Any;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

mod frames;
pub mod playing;
mod replaced;

pub use replaced::in_frame;

pub struct Effect {
    target: Value,
    frames: Value,
    /// The animation it is of, if any.
    by: Value,
    delay: f64,
    /// Once it is over.
    end_delay: f64,
    /// `None` for as long as its timeline is.
    duration: Option<f64>,
    /// Where in its rounds it begins, and how many there are.
    first: f64,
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
    /// Each round goes on from where the one before it has ended.
    piles_up: bool,
    /// The keyframes are those of a style sheet.
    is_styled: bool,
    /// Which of delay, duration, iterations, fill and direction a script has
    /// given it.
    given: [bool; 5],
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
        m.value(self.by);
    }
}
impl Effect {
    /// Takes the times that the styles have for it, but for those that a script
    /// has given it.
    fn time_by(&mut self, m: Model) {
        let [delay, duration, iterations, fill, direction] = self.given;
        if !delay {
            self.delay = m.delay;
        }
        if !duration {
            self.duration = m.duration;
        }
        if !iterations {
            self.iterations = m.iterations;
        }
        if !fill {
            self.fill = m.fill;
        }
        if !direction {
            self.direction = m.direction;
        }
    }
    /// Another one that is the same, but of no animation.
    fn copy(&self) -> Effect {
        Effect {
            by: Value::NULL,
            fill: self.fill.clone(),
            direction: self.direction.clone(),
            easing: self.easing.clone(),
            beside: self.beside.clone(),
            steps: self.steps.clone(),
            ..*self
        }
    }
    fn end(&self) -> f64 {
        self.times(None).end()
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
    /// When it is where. On a timeline that goes by scrolling all of it takes
    /// `whole`, the times that were said only being shares of that.
    fn times(&self, whole: Option<f64>) -> Times {
        let (mut delay, mut after) = (self.delay, self.end_delay);
        let mut duration = self.duration.unwrap_or(0.0);
        if let Some(whole) = whole {
            let whole = whole.max(0.0);
            let count = self.iterations;
            let all = delay + moving::length(duration, count) + after;
            if self.duration.is_none_or(f64::is_infinite) {
                let is_some = count > 0.0 && count.is_finite();
                duration = if is_some { whole / count } else { 0.0 };
                (delay, after) = (0.0, 0.0);
            } else if all > 0.0 && all.is_finite() {
                let by = whole / all;
                (delay, duration, after) = (delay * by, duration * by, after * by);
            } else {
                (delay, duration, after) = (0.0, 0.0, 0.0);
            }
        }
        Times {
            delay,
            duration,
            after,
            first: self.first,
            count: self.iterations,
            direction: self.direction.clone(),
            fills: [
                matches!(&*self.fill, "backwards" | "both"),
                matches!(&*self.fill, "forwards" | "both"),
            ],
            is_open: false,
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
    /// `None` for as long as its timeline is.
    pub duration: Option<f64>,
    pub iterations: f64,
    pub fill: String,
    pub direction: String,
    pub easing: String,
}
/// A keyframe of a style sheet.
pub struct Frame {
    /// From 0 to 1.
    pub at: f64,
    /// The place on a timeline that it names in place of that.
    pub place: Option<Place>,
    pub easing: String,
    /// Values by the names that scripts have for the properties.
    pub says: Vec<(String, String)>,
}

pub struct Animation {
    /// How many there were before it.
    order: u64,
    sheet: Option<Box<OfSheet>>,
    effect: Value,
    timeline: Value,
    /// Where on the timeline it begins and ends, and which of these a script
    /// has said, that has more to say than a style.
    range: [Edge; 2],
    is_ranged: [bool; 2],
    /// A script has said by which timeline it goes.
    is_placed: bool,
    id: Value,
    /// When it began, if it runs, and where it is held, if it does not.
    start: Option<f64>,
    held: Option<f64>,
    /// Where it was when somebody last looked whether it is over.
    before: Option<f64>,
    rate: f64,
    /// The speed it is to have once it goes on.
    new_rate: Option<f64>,
    waits: Option<Waits>,
    /// It begins where its range on a timeline does, wherever that comes to be.
    follows: bool,
    ready: Value,
    finished: Value,
    timer: Option<u32>,
    /// What its timeline said when it was over or canceled, for the event that
    /// tells of it.
    told_at: Option<Option<f64>>,
    /// Whoever waits for its end has been told, though a script may make
    /// nothing of that yet.
    is_told: bool,
    /// Others that came after it have the say in all that it moves.
    replaced: Replaced,
}
impl HostData for Animation {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        let all = [
            self.effect,
            self.timeline,
            self.id,
            self.ready,
            self.finished,
        ];
        for v in all {
            m.value(v);
        }
    }
}

/// The timeline of a document.
struct Timeline {
    doc: NodeId,
    /// What scripts know the document by.
    of: Obj,
    made: Value,
}

/// The animations that are not over, for `getAnimations()`.
#[derive(Default)]
struct Running {
    all: Vec<Obj>,
    /// Those that go on or are to be seen, with what they move. They live as
    /// long as that does, whether or not a script still knows of them.
    held: Vec<(Obj, Obj)>,
    made: u64,
    /// That of each document that has been asked for.
    timelines: Vec<Timeline>,
    /// What the elements look like by them.
    shown: HashMap<NodeId, SharedBlock>,
    /// While a frame looks at those that go by scrolling: which are over.
    over: Option<Vec<Value>>,
    /// It is a style that has one go on in another way, and not a script.
    by_style: bool,
    /// Some may have the say now in all that others move, and how the page was
    /// when somebody last looked for that.
    may_replace: bool,
    looked_at: u64,
}
impl Part for Running {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        self.over.iter().flatten().for_each(|&v| m.value(v));
    }
    fn trace_more(&self, m: &mut Marker) -> bool {
        let mut more = false;
        for &(a, target) in &self.held {
            if !m.has_object(a) && m.has_object(target) {
                m.object(a);
                more = true;
            }
        }
        // It holds the window it was made in. So only the document may hold
        // it, or no frame that ever had one would go.
        for t in &self.timelines {
            let is_new = t.made.as_object().is_some_and(|o| !m.has_object(o));
            if is_new && m.has_object(t.of) {
                m.value(t.made);
                more = true;
            }
        }
        more
    }
    fn freed(&mut self, gone: &dyn Fn(NodeId) -> bool) {
        self.shown.retain(|n, _| !gone(*n));
        self.timelines.retain(|t| !gone(t.doc));
    }
    fn swept(&mut self, m: &Marker) {
        self.all.retain(|&a| m.has_object(a));
        self.held.retain(|&(a, _)| m.has_object(a));
        self.timelines.retain(|t| m.has_object(t.of));
    }
}

static EFFECT: Interface = Interface {
    name: "AnimationEffect",
    methods: &[
        op("getTiming", 0, |vm, c| timing(vm, c, false)),
        op("getComputedTiming", 0, |vm, c| timing(vm, c, true)),
        op("updateTiming", 0, |vm, c| {
            effect(vm, c.this)?;
            let v = c.arg(vm, 0);
            let o = c.this.as_object().expect("an effect");
            let said = Timing::read(vm, v)?;
            let by = effect(vm, c.this)?.by;
            if said.iterations == Some(f64::INFINITY) && playing::is_scrolled(vm, by) {
                return Err(vm.type_error("No timeline that is scrolled goes on for ever."));
            }
            said.put(effect(vm, c.this)?);
            playing::retimed(vm, o)?;
            show(vm);
            Ok(Value::UNDEFINED)
        }),
    ],
    ..INTERFACE
};
static KEYFRAME_EFFECT: Interface = Interface {
    name: "KeyframeEffect",
    parent: Some(&EFFECT),
    make: Some((1, |vm, c| {
        let (target, frames, options) = (c.arg(vm, 0), c.arg(vm, 1), c.arg(vm, 2));
        if let Some(e) = vm.host_data::<Effect>(target) {
            let data = e.copy();
            return construct(vm, c, &KEYFRAME_EFFECT, data);
        }
        if c.args(vm).len() < 2 {
            return Err(vm.type_error("An effect has a target and keyframes."));
        }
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
                changed(vm);
                Ok(Value::UNDEFINED)
            },
        ),
        rw(
            "composite",
            |vm, c| {
                let joins = effect(vm, c.this)?.joins.name();
                Ok(vm.new_str(joins))
            },
            |vm, c| {
                effect(vm, c.this)?;
                let v = c.arg(vm, 0);
                let t = vm.to_text(v)?.to_string();
                if let Some(joins) = Joins::read(&t) {
                    let frames = effect(vm, c.this)?.frames;
                    let steps = steps_of(vm, frames, joins)?;
                    let e = effect(vm, c.this)?;
                    (e.joins, e.steps) = (joins, steps);
                    show(vm);
                }
                Ok(Value::UNDEFINED)
            },
        ),
        rw(
            "iterationComposite",
            |vm, c| {
                let piles_up = effect(vm, c.this)?.piles_up;
                Ok(vm.new_str(rounds_name(piles_up)))
            },
            |vm, c| {
                effect(vm, c.this)?;
                let v = c.arg(vm, 0);
                let t = vm.to_text(v)?.to_string();
                for piles_up in [false, true] {
                    if t == rounds_name(piles_up) {
                        effect(vm, c.this)?.piles_up = piles_up;
                        show(vm);
                    }
                }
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
                changed(vm);
                Ok(Value::UNDEFINED)
            },
        ),
    ],
    methods: &[
        op("getKeyframes", 0, |vm, c| {
            let e = effect(vm, c.this)?;
            let (frames, steps, by) = (e.frames, e.steps.clone(), e.by);
            let styled = by.as_object().filter(|_| e.is_styled);
            // It is of a style no more once it is given to another animation.
            let is_of_style = |a: &Animation| a.sheet.is_some();
            let styled = styled.filter(|_| vm.host_data::<Animation>(by).is_some_and(is_of_style));
            // Those that name a place come last, in the order of where that is.
            let mut out: Vec<(Option<f64>, Value)> = Vec::new();
            for (i, v) in vm.list_from(frames)?.into_iter().enumerate() {
                let mut order = None;
                let Some(from) = v.as_object() else { continue };
                let own = conv::dict(vm, &[]);
                vm.root(own.into());
                for key in vm.own_keys(from)? {
                    let v = vm.get(from, key)?;
                    vm.create_data_or_throw(own, key, v)?;
                }
                // Where a place on a timeline is may change.
                let place = steps.get(i).and_then(|s| s.place.clone());
                if let Some((p, o)) = place.zip(by.as_object()) {
                    let timeline = this(vm, by)?.timeline;
                    let at = match timelines::is_gone(vm, timeline) {
                        true => None,
                        false => place_between(vm, o, &p),
                    };
                    let key = vm.intern("computedOffset");
                    vm.create_data_or_throw(own, key, at.map_or(Value::NULL, Value::num))?;
                    order = at;
                }
                out.push((order, own.into()));
            }
            if styled.is_some() {
                out.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
            }
            let mut out: Vec<Value> = out.into_iter().map(|x| x.1).collect();
            if let Some(o) = styled {
                put_ends(vm, o, &steps, &mut out)?;
            }
            Ok(vm.new_array(out).into())
        }),
        op("setKeyframes", 1, |vm, c| {
            effect(vm, c.this)?;
            let v = c.arg(vm, 0);
            let frames = frames::read(vm, v)?;
            vm.root(frames);
            let joins = effect(vm, c.this)?.joins;
            let steps = steps_of(vm, frames, joins)?;
            let e = effect(vm, c.this)?;
            (e.frames, e.steps, e.is_styled) = (frames, steps, false);
            changed(vm);
            Ok(Value::UNDEFINED)
        }),
    ],
    ..INTERFACE
};
fn rounds_name(piles_up: bool) -> &'static str {
    match piles_up {
        true => "accumulate",
        false => "replace",
    }
}
/// How an animation of a style goes on from keyframes that do not say it.
fn usual_easing(vm: &mut Vm, o: Obj) -> String {
    let of = vm.host_data::<Animation>(o.into());
    let of = of.and_then(|a| a.sheet.as_ref()).map(|s| (s.key, s.place));
    let Some((k, i)) = of else {
        return "linear".into();
    };
    let all = crate::css::cascade::named(vm, k, "animation-timing-function");
    let all = crate::css::decl::commas(&all);
    let i = usize::try_from(i).unwrap_or(0);
    all[i % all.len().max(1)].to_string()
}
/// Where the keyframes of a style do not say what a property is at the start or
/// at the end, scripts are told what it is without them.
fn put_ends(vm: &mut Vm, o: Obj, steps: &Rc<Vec<Step>>, out: &mut Vec<Value>) -> Res<()> {
    let Some((k, names)) = is_about(vm, o) else {
        return Ok(());
    };
    let steps = placed(vm, Some(o), steps.clone());
    let mut ends: [Vec<(String, Rc<str>)>; 2] = Default::default();
    for name in names {
        let is_about = |s: &&Step| s.says.with(|b| b.list.iter().any(|d| d.name == name));
        let mut all = steps.iter().filter(is_about).map(|s| s.at).peekable();
        if name.text().starts_with("animation-") || all.peek().is_none() {
            continue;
        }
        let there = all.fold([false; 2], |t, at| [t[0] || at <= 0.0, t[1] || at >= 1.0]);
        for (end, _) in ends.iter_mut().zip(there).filter(|x| !x.1) {
            end.push((
                crate::css::style::name_in_script(&name),
                moving::without(vm, k, &name),
            ));
        }
    }
    let usual = usual_easing(vm, o);
    for (at, says) in ends.into_iter().enumerate().filter(|e| !e.1.is_empty()) {
        let at = at as f64;
        let mut found = None;
        for v in out.iter() {
            let offset = conv::member(vm, *v, "offset")?;
            let easing = conv::member(vm, *v, "easing")?;
            let easing = easing.map(|e| vm.to_text(e)).transpose()?;
            if offset.and_then(|o| o.as_num()) == Some(at)
                && easing.is_some_and(|e| *e.to_string() == *usual)
            {
                found = v.as_object();
            }
        }
        let one = match found {
            Some(o) => o,
            None => {
                let (easing, joins) = (vm.new_str(&usual), vm.new_str("replace"));
                vm.root(easing);
                vm.root(joins);
                let first = [
                    ("offset", Value::num(at)),
                    ("computedOffset", Value::num(at)),
                    ("easing", easing),
                    ("composite", joins),
                ];
                let one = conv::dict(vm, &first);
                vm.root(one.into());
                // It comes before those that name a place.
                let mut i = 0;
                while at > 0.0 && i < out.len() {
                    match conv::member(vm, out[i], "offset")?.and_then(|o| o.as_num()) {
                        Some(_) => i += 1,
                        None => break,
                    }
                }
                out.insert(i, one.into());
                one
            }
        };
        for (name, v) in says {
            let v = vm.new_str(&v);
            vm.def_value(one, &name, v, kobo_js::shape::attr::ALL);
        }
    }
    Ok(())
}
fn timing(vm: &mut Vm, c: &Call, is_worked_out: bool) -> Res<Value> {
    let e = effect(vm, c.this)?;
    let (by, first, many) = (e.by, e.first, e.iterations);
    let said = (e.delay, e.end_delay, e.duration);
    let (mut fill, way, even) = (e.fill.clone(), e.direction.clone(), e.easing.clone());
    let easing = Easing::read(&even).unwrap_or(Easing::LINEAR);
    let mut times = e.times(None);
    if is_worked_out && fill == "auto" {
        fill = "none".into();
    }
    let (fill, way, even) = (vm.new_str(&fill), vm.new_str(&way), vm.new_str(&even));
    for v in [fill, way, even] {
        vm.root(v);
    }
    let mut all = vec![
        ("fill", fill),
        ("iterationStart", Value::num(first)),
        ("iterations", Value::num(many)),
        ("direction", way),
        ("easing", even),
    ];
    let said_delay = ("delay", Value::num(said.0));
    let said_after = ("endDelay", Value::num(said.1));
    if !is_worked_out {
        let long = said.2.map(Value::num);
        let long = long.unwrap_or_else(|| vm.new_str("auto"));
        vm.root(long);
        all.extend([said_delay, said_after, ("duration", long)]);
        return Ok(conv::dict(vm, &all).into());
    }
    let (mut time, mut goes_back) = (None, false);
    if let Some((t, at, back)) = playing::so_far(vm, by) {
        (times, time, goes_back) = (t, at, back);
        times.is_open = playing::is_at_edge(vm, by);
    }
    let at = time.and_then(|t| times.round(t, goes_back));
    let progress = time.and_then(|t| times.progress(t, goes_back));
    let progress = progress.map(|(p, is_before)| easing.at(p, is_before));
    let or_null = |n: Option<f64>| n.map_or(Value::NULL, Value::num);
    all.extend([
        ("progress", or_null(progress)),
        ("currentIteration", or_null(at)),
    ]);
    all.extend([said_delay, said_after]);
    let long = [
        ("duration", Some(times.duration)),
        ("activeDuration", Some(times.length())),
        ("endTime", Some(times.end())),
        ("localTime", time),
    ];
    for (name, t) in long {
        let v = playing::time_told(vm, t, by);
        vm.root(v);
        all.push((name, v));
    }
    Ok(conv::dict(vm, &all).into())
}

static ANIMATION: Interface = Interface {
    name: "Animation",
    parent: Some(&EVENT_TARGET),
    make: Some((0, |vm, c| {
        let (e, timeline) = (c.arg(vm, 0), c.arg(vm, 1));
        if !e.is_nullish() {
            effect(vm, e)?;
        }
        let timeline = timeline_given(vm, timeline)?;
        let data = new_animation(vm, e, timeline);
        vm.root(data.id);
        let made = construct(vm, c, &ANIMATION, data)?;
        takes_effect(vm, made)?;
        Ok(made)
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
                let a = this(vm, c.this)?;
                let old = std::mem::replace(&mut a.effect, or_null(v));
                if let Some(e) = vm.host_data_mut::<Effect>(old) {
                    e.by = Value::NULL;
                }
                takes_effect(vm, c.this)?;
                playing::finish_up(vm, c.this, false, false)?;
                done(playing::schedule(vm, c.this))
            },
        ),
        rw(
            "timeline",
            |vm, c| {
                let t = this(vm, c.this)?.timeline;
                Ok(if timelines::is_known(vm, t) {
                    t
                } else {
                    Value::NULL
                })
            },
            |vm, c| {
                this(vm, c.this)?;
                let v = c.arg(vm, 0);
                let to = match v.is_nullish() {
                    true => Value::NULL,
                    false => timeline_given(vm, v)?,
                };
                this(vm, c.this)?.is_placed = true;
                done(playing::set_timeline(vm, c.this, to))
            },
        ),
        rw(
            "rangeStart",
            |vm, c| edge_told(vm, c, 0),
            |vm, c| set_edge(vm, c, 0),
        ),
        rw(
            "rangeEnd",
            |vm, c| edge_told(vm, c, 1),
            |vm, c| set_edge(vm, c, 1),
        ),
        rw(
            "startTime",
            |vm, c| {
                fresh(vm, c.this)?;
                let start = this(vm, c.this)?.start;
                Ok(playing::time_told(vm, start, c.this))
            },
            |vm, c| {
                fresh(vm, c.this)?;
                this(vm, c.this)?;
                let v = c.arg(vm, 0);
                let to = playing::time_given(vm, v, c.this)?;
                done(playing::set_start(vm, c.this, to))
            },
        ),
        rw(
            "currentTime",
            |vm, c| {
                fresh(vm, c.this)?;
                this(vm, c.this)?;
                let time = playing::current(vm, c.this);
                Ok(playing::time_told(vm, time, c.this))
            },
            |vm, c| {
                fresh(vm, c.this)?;
                this(vm, c.this)?;
                let v = c.arg(vm, 0);
                let to = playing::time_given(vm, v, c.this)?;
                done(playing::set_current(vm, c.this, to))
            },
        ),
        rw(
            "playbackRate",
            |vm, c| Ok(Value::num(this(vm, c.this)?.rate)),
            |vm, c| {
                this(vm, c.this)?;
                let v = c.arg(vm, 0);
                let rate = conv::double(vm, v)?;
                done(playing::set_rate(vm, c.this, rate))
            },
        ),
        ro("playState", |vm, c| {
            fresh(vm, c.this)?;
            let state = playing::state(vm, c.this);
            Ok(vm.new_str(state))
        }),
        ro("replaceState", |vm, c| {
            let state = this(vm, c.this)?.replaced.name();
            Ok(vm.new_str(state))
        }),
        ro("overallProgress", |vm, c| {
            let effect = this(vm, c.this)?.effect;
            let (time, end) = (playing::current(vm, c.this), playing::end_of(vm, c.this));
            let time = time.filter(|_| !effect.is_nullish());
            let part = time.map(|t| match end {
                0.0 if t < 0.0 => 0.0,
                0.0 => 1.0,
                f64::INFINITY => 0.0,
                end => (t / end).clamp(0.0, 1.0),
            });
            Ok(part.map_or(Value::NULL, Value::num))
        }),
        ro("pending", |vm, c| {
            fresh(vm, c.this)?;
            Ok(Value::bool(playing::is_waiting(vm, c.this)))
        }),
        ro("ready", |vm, c| {
            fresh(vm, c.this)?;
            playing::ready(vm, c.this)
        }),
        ro("finished", |vm, c| Ok(this(vm, c.this)?.finished)),
        handler::on("onfinish"),
        handler::on("oncancel"),
        handler::on("onremove"),
    ],
    methods: &[
        op("play", 0, |vm, c| {
            fresh(vm, c.this)?;
            playing::play(vm, c.this, true)?;
            done(playing::schedule(vm, c.this))
        }),
        op("pause", 0, |vm, c| {
            fresh(vm, c.this)?;
            playing::pause(vm, c.this)?;
            done(playing::schedule(vm, c.this))
        }),
        op("finish", 0, |vm, c| {
            this(vm, c.this)?;
            done(playing::finish(vm, c.this))
        }),
        op("cancel", 0, |vm, c| {
            this(vm, c.this)?;
            done(playing::cancel(vm, c.this))
        }),
        op("reverse", 0, |vm, c| {
            fresh(vm, c.this)?;
            done(playing::reverse(vm, c.this))
        }),
        op("updatePlaybackRate", 1, |vm, c| {
            this(vm, c.this)?;
            let v = c.arg(vm, 0);
            let rate = conv::double(vm, v)?;
            done(playing::change_rate(vm, c.this, rate))
        }),
        op("persist", 0, |vm, c| {
            let was = std::mem::replace(&mut this(vm, c.this)?.replaced, Replaced::Never);
            match was {
                Replaced::Gone => done(playing::settle(vm, c.this)),
                _ => Ok(Value::UNDEFINED),
            }
        }),
        op("commitStyles", 0, commit),
    ],
    ..INTERFACE
};

fn done(x: Res<()>) -> Res<Value> {
    x.map(|()| Value::UNDEFINED)
}
fn or_null(v: Value) -> Value {
    if v.is_nullish() {
        Value::NULL
    } else {
        v
    }
}
/// The timeline a script gives an animation: that of the document unless it
/// says something else.
fn timeline_given(vm: &mut Vm, v: Value) -> Res<Value> {
    match v {
        v if v.is_undefined() => Ok(timeline(vm)),
        v if v.is_nullish() => Ok(Value::NULL),
        v if timelines::is_one(vm, v) => Ok(v),
        _ => Err(vm.type_error("This is no timeline.")),
    }
}
/// Its effect is of this animation now, and of no other one any more.
fn takes_effect(vm: &mut Vm, v: Value) -> Res<()> {
    let e = this(vm, v)?.effect;
    if e.is_nullish() {
        return Ok(());
    }
    let old = std::mem::replace(&mut effect(vm, e)?.by, v);
    if old.is_object() && old != v {
        this(vm, old)?.effect = Value::NULL;
        playing::finish_up(vm, old, false, false)?;
        playing::schedule(vm, old)?;
    }
    Ok(())
}
/// An animation of a style is as the styles have it by now, before a script
/// hears anything of it.
fn fresh(vm: &mut Vm, v: Value) -> Res<()> {
    let of = &this(vm, v)?.sheet;
    if of.as_ref().is_some_and(|s| s.is_on && !s.is_transition) {
        crate::css::motion::follow_all(vm);
        crate::driven::resolve(vm);
    }
    Ok(())
}
fn edge_told(vm: &mut Vm, c: &Call, i: usize) -> Res<Value> {
    let edge = this(vm, c.this)?.range[i].clone();
    timelines::edge_told(vm, &edge)
}
fn set_edge(vm: &mut Vm, c: &Call, i: usize) -> Res<Value> {
    this(vm, c.this)?;
    let v = c.arg(vm, 0);
    let edge = timelines::edge_of(vm, v, i == 1)?;
    let a = this(vm, c.this)?;
    (a.range[i], a.is_ranged[i]) = (edge, true);
    done(playing::moved(vm, c.this))
}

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
    timelines::install(vm);
    let all = [
        &EFFECT,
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
        let doc = conv::this_document(vm, c)?;
        Ok(timeline_in(vm, doc))
    })];
    let proto = crate::idl::install(vm, &crate::document::DOCUMENT);
    crate::idl::members(vm, proto, &more, &methods[1..]);
    let proto = crate::idl::install(vm, &crate::document::SHADOW_ROOT);
    crate::idl::members(vm, proto, &[], &methods[1..]);
}

/// The timeline of the running window's document.
fn timeline(vm: &mut Vm) -> Value {
    match page(vm).document {
        Some(doc) => timeline_in(vm, doc),
        None => timelines::clock(vm),
    }
}
/// The timeline of a document, always the same one.
fn timeline_in(vm: &mut Vm, doc: NodeId) -> Value {
    let known = &page(vm).part::<Running>().timelines;
    if let Some(t) = known.iter().find(|t| t.doc == doc) {
        return t.made;
    }
    let made = crate::windows::in_realm_of(vm, doc, timelines::clock);
    if let Some(of) = wrap(vm, doc).as_object() {
        let new = Timeline { doc, of, made };
        page(vm).part::<Running>().timelines.push(new);
    }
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

fn told(vm: &mut Vm, p: &Place) -> Res<Value> {
    let v = timelines::told(vm, p)?;
    Ok(vm.root(v))
}
/// Where a keyframe is that says so by a text or an object: a share of the way,
/// or one of a named part of it.
fn offset_named(vm: &mut Vm, v: Value) -> Res<Option<Place>> {
    let text = match crate::css::typed::said(vm, v) {
        Some(t) => Some(t),
        None if v.is_object() => timelines::named_place(vm, v)?,
        None => Some(vm.to_text(v)?.to_string()),
    };
    let text = text.unwrap_or_default();
    match Place::of_keyframe(&text) {
        Some(p) => Ok(Some(p)),
        None => Err(vm.type_error("This is no place for a keyframe.")),
    }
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
    easing_read(vm, &t)
}
fn easing_read(vm: &mut Vm, t: &str) -> Res<String> {
    let read = crate::css::decl::parse(
        crate::css::props::Prop::Long(crate::css::props::id("transition-timing-function")),
        t,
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
    let frames = frames::read(vm, frames)?;
    vm.root(frames);
    let (mut joins, mut piles_up) = (Joins::Replace, false);
    if options.is_object() {
        if let Some(v) = conv::member(vm, options, "composite")? {
            joins = joins_named(vm, v)?;
        }
        if let Some(v) = conv::member(vm, options, "iterationComposite")? {
            let words = [false, true].map(rounds_name);
            piles_up = one_of(vm, v, &words)? == words[1];
        }
    }
    let steps = steps_of(vm, frames, joins)?;
    if !target.is_nullish() {
        conv::element(vm, target)?;
    }
    let mut e = Effect {
        target: or_null(target),
        frames,
        by: Value::NULL,
        delay: 0.0,
        end_delay: 0.0,
        duration: None,
        first: 0.0,
        iterations: 1.0,
        fill: "auto".into(),
        direction: "normal".into(),
        easing: "linear".into(),
        beside: None,
        steps,
        joins,
        piles_up,
        is_styled: false,
        given: [false; 5],
    };
    if options.is_object() {
        Timing::read(vm, options)?.put(&mut e);
    } else if !options.is_nullish() {
        e.duration = Some(length(vm, options)?);
    }
    Ok(e)
}
/// What a script says of the times of an effect.
#[derive(Default)]
struct Timing {
    delay: Option<f64>,
    end_delay: Option<f64>,
    duration: Option<Option<f64>>,
    first: Option<f64>,
    iterations: Option<f64>,
    fill: Option<String>,
    direction: Option<String>,
    easing: Option<String>,
}
impl Timing {
    fn read(vm: &mut Vm, v: Value) -> Res<Timing> {
        let mut out = Timing::default();
        if let Some(v) = conv::member(vm, v, "delay")? {
            out.delay = Some(conv::double(vm, v)?);
        }
        if let Some(v) = conv::member(vm, v, "direction")? {
            let words = ["normal", "reverse", "alternate", "alternate-reverse"];
            out.direction = Some(one_of(vm, v, &words)?);
        }
        if let Some(v) = conv::member(vm, v, "duration")? {
            let is_text = v.is_string();
            if is_text && *vm.to_text(v)?.to_string() != *"auto" {
                return Err(
                    vm.type_error("An animation takes a time or is as long as its timeline.")
                );
            }
            out.duration = Some(if is_text { None } else { Some(length(vm, v)?) });
        }
        if let Some(v) = conv::member(vm, v, "easing")? {
            out.easing = Some(easing_named(vm, v)?);
        }
        if let Some(v) = conv::member(vm, v, "endDelay")? {
            out.end_delay = Some(conv::double(vm, v)?);
        }
        if let Some(v) = conv::member(vm, v, "fill")? {
            let words = ["none", "forwards", "backwards", "both", "auto"];
            out.fill = Some(one_of(vm, v, &words)?);
        }
        if let Some(v) = conv::member(vm, v, "iterationStart")? {
            let n = conv::double(vm, v)?;
            if n < 0.0 {
                return Err(vm.type_error("An animation begins in one of its rounds."));
            }
            out.first = Some(n);
        }
        if let Some(v) = conv::member(vm, v, "iterations")? {
            out.iterations = Some(length(vm, v)?);
        }
        Ok(out)
    }
    /// A script gives an effect these times. What it has said once is not for
    /// the styles to say again.
    fn put(self, e: &mut Effect) {
        let said = [
            self.delay.is_some(),
            self.duration.is_some(),
            self.iterations.is_some(),
            self.fill.is_some(),
            self.direction.is_some(),
        ];
        for (is_given, is_said) in e.given.iter_mut().zip(said) {
            *is_given |= is_said;
        }
        let put = |n: Option<f64>, to: &mut f64| *to = n.unwrap_or(*to);
        put(self.delay, &mut e.delay);
        put(self.end_delay, &mut e.end_delay);
        put(self.first, &mut e.first);
        put(self.iterations, &mut e.iterations);
        e.duration = self.duration.unwrap_or(e.duration);
        for (t, to) in [
            (self.fill, &mut e.fill),
            (self.direction, &mut e.direction),
            (self.easing, &mut e.easing),
        ] {
            if let Some(t) = t {
                *to = t;
            }
        }
    }
}
fn one_of(vm: &mut Vm, v: Value, words: &[&str]) -> Res<String> {
    let t = vm.to_text(v)?.to_string();
    match words.contains(&&*t) {
        true => Ok(t),
        false => Err(vm.type_error("This is none of the words that say how an animation goes.")),
    }
}
/// A number that is not less than nothing./// A number that is not less than nothing. It may be endless.
fn length(vm: &mut Vm, v: Value) -> Res<f64> {
    let n = vm.to_number(v)?;
    if n.is_nan() || n < 0.0 {
        return Err(vm.type_error("An animation takes no less than 0."));
    }
    Ok(n)
}
fn new_animation(vm: &mut Vm, effect: Value, timeline: Value) -> Animation {
    let finished = vm.new_promise().into();
    vm.root(finished);
    let id = vm.new_str("");
    let known = page(vm).part::<Running>();
    known.made += 1;
    Animation {
        order: known.made,
        sheet: None,
        effect: or_null(effect),
        timeline,
        range: [None, None],
        is_ranged: [false; 2],
        is_placed: false,
        id,
        start: None,
        held: None,
        before: None,
        rate: 1.0,
        new_rate: None,
        waits: None,
        follows: false,
        ready: Value::UNDEFINED,
        finished,
        timer: None,
        told_at: None,
        is_told: false,
        replaced: Replaced::No,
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
fn animate(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = conv::this_element(vm, c)?;
    // What is made for an element is of the window that the element is in.
    crate::windows::in_realm_of(vm, n, |vm| animate_in(vm, c))
}
fn animate_in(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (frames, options) = (c.arg(vm, 0), c.arg(vm, 1));
    let beside = part_asked_for(vm, options)?;
    let mut data = new_effect(vm, c.this, frames, options)?;
    data.beside = beside;
    let e = new_object(vm, &KEYFRAME_EFFECT, data).into();
    vm.root(e);
    let mut on = Value::UNDEFINED;
    let mut range = [None, None];
    if options.is_object() {
        on = conv::member(vm, options, "timeline")?.unwrap_or(on);
        for (i, name) in ["rangeStart", "rangeEnd"].into_iter().enumerate() {
            if let Some(v) = conv::member(vm, options, name)? {
                range[i] = timelines::edge_of(vm, v, i == 1)?;
            }
        }
    }
    let on = timeline_given(vm, on)?;
    let mut data = new_animation(vm, e, on);
    vm.root(data.id);
    data.range = range;
    if options.is_object() {
        if let Some(v) = conv::member(vm, options, "id")? {
            let id = vm.to_text(v)?;
            data.id = vm.new_str(&id);
        }
    }
    let a = new_object(vm, &ANIMATION, data).into();
    vm.root(a);
    takes_effect(vm, a)?;
    playing::play(vm, a, true)?;
    Ok(a)
}

// ---- What is seen ----

/// What the keyframes say about styles. They are as [`frames::read`] leaves
/// them.
fn steps_of(vm: &mut Vm, frames: Value, joins: Joins) -> Res<Rc<Vec<Step>>> {
    let mut out: Vec<Step> = Vec::new();
    for frame in vm.list_from(frames)? {
        let Some(o) = frame.as_object() else {
            continue;
        };
        let (mut says, mut at, mut place) = (Vec::new(), 0.0, None);
        let (mut easing, mut own) = (Easing::LINEAR, joins);
        for key in vm.own_keys(o)? {
            let name = vm.heap.atoms.text(key).to_string();
            let v = vm.get(o, key)?;
            match &*name {
                "computedOffset" => at = v.as_num().unwrap_or(0.0),
                "easing" => {
                    let v = vm.to_text(v)?.to_string();
                    easing = Easing::read(&v).unwrap_or(easing);
                }
                "composite" => {
                    let v = vm.to_text(v)?.to_string();
                    own = Joins::read(&v).unwrap_or(own);
                }
                "offset" if v.is_object() => {
                    let t = timelines::named_place(vm, v)?;
                    place = t.and_then(|t| Place::read(&t, false));
                }
                "offset" => {}
                _ => {
                    let Some(name) = steps_name(&name) else {
                        continue;
                    };
                    let v = vm.to_text(v)?.to_string();
                    says.push((name, v));
                }
            }
        }
        let text = frames::in_order(says);
        out.push(Step {
            at,
            place,
            easing: Rc::new(easing),
            joins: own,
            says: Source::Inline(Rc::new(RefCell::new(block_of(&text, Holds::Keyframe)))),
        });
    }
    Ok(Rc::new(out))
}
/// The name in style sheets for one in a keyframe. Keyframes of style sheets may
/// say more than those of scripts, which leave out the rest by themselves.
fn steps_name(name: &str) -> Option<String> {
    frames::moved_name(name).or_else(|| crate::css::style::sheet_name(name))
}
/// The effects that scripts have made for an element, at this moment, those
/// that came first having the least to say.
pub fn effects_on(vm: &mut Vm, k: Key) -> Vec<moving::Effect> {
    if !is_any(page(vm)) {
        return Vec::new();
    }
    effects_until(vm, k, None)
}
/// Those of them up to one, which has its say even where nobody sees it any
/// more.
pub fn effects_until(vm: &mut Vm, k: Key, last: Option<Obj>) -> Vec<moving::Effect> {
    let part = crate::css::cascade::pseudo_name(vm, k.1).map(|p| p.to_string());
    let mut out = Vec::new();
    let mut all = page(vm).part::<Running>().all.clone();
    let most = last.and_then(|o| vm.host_data::<Animation>(o.into()).map(|a| a.order));
    all.extend(last.filter(|o| !all.contains(o)));
    for o in all {
        let Some(a) = vm.host_data::<Animation>(o.into()) else {
            continue;
        };
        if a.sheet.as_ref().is_some_and(|s| s.is_on) || most.is_some_and(|m| a.order > m) {
            continue;
        }
        let (order, e) = (a.order, a.effect);
        let Some(e) = vm.host_data::<Effect>(e) else {
            continue;
        };
        let (target, steps) = (e.target, e.steps.clone());
        if e.beside.as_deref() != part.as_deref() || conv::as_node(vm, target) != Some(k.0) {
            continue;
        }
        let Some((progress, is_before)) = eased(vm, o) else {
            continue;
        };
        let effect = moving::Effect {
            steps: placed(vm, Some(o), steps),
            progress,
            is_before,
            rounds: rounds(vm, o),
            usual: None,
        };
        out.push((order, effect));
    }
    out.sort_by_key(|x| x.0);
    out.into_iter().map(|x| x.1).collect()
}
/// How far an animation is between its keyframes, as its easing has it, and
/// whether a step that it is at has not been taken yet.
pub fn eased(vm: &mut Vm, o: Obj) -> Option<(f64, bool)> {
    let (progress, is_before) = playing::progress(vm, o.into())?;
    let e = vm.host_data::<Animation>(o.into())?.effect;
    let easing = Easing::read(&vm.host_data::<Effect>(e)?.easing);
    let at = easing.map_or(progress, |e| e.at(progress, is_before));
    Some((at, is_before))
}
/// How many rounds came before the one an animation is in, where each goes on
/// from the last.
pub fn rounds(vm: &mut Vm, o: Obj) -> u32 {
    let e = vm.host_data::<Animation>(o.into()).map(|a| a.effect);
    let e = e.and_then(|e| vm.host_data::<Effect>(e));
    if !e.is_some_and(|e| e.piles_up) {
        return 0;
    }
    let Some((times, Some(time), goes_back)) = playing::so_far(vm, o.into()) else {
        return 0;
    };
    // The cast keeps to what there is room for.
    times.round(time, goes_back).map_or(0, |n| n as u32)
}
/// The keyframes that a script has given an animation of a style in place of
/// those of the style.
pub fn given_steps(vm: &Vm, o: Obj) -> Option<Rc<Vec<Step>>> {
    let e = vm.host_data::<Animation>(o.into())?.effect;
    let e = vm.host_data::<Effect>(e).filter(|e| !e.is_styled)?;
    Some(e.steps.clone())
}
/// Keyframes with those that name a place on a timeline put where that is now.
/// They are left out where there is no such place.
pub fn placed(vm: &mut Vm, o: Option<Obj>, steps: Rc<Vec<Step>>) -> Rc<Vec<Step>> {
    if steps.iter().all(|s| s.place.is_none()) {
        return steps;
    }
    let mut all = Vec::with_capacity(steps.len());
    for s in steps.iter() {
        let at = match &s.place {
            Some(p) => o.and_then(|o| place_between(vm, o, p)),
            None => Some(s.at),
        };
        let at = at.filter(|at| !at.is_nan());
        all.extend(at.map(|at| Step { at, ..s.clone() }));
    }
    all.sort_by(|a, b| a.at.total_cmp(&b.at));
    Rc::new(all)
}
fn place_between(vm: &mut Vm, o: Obj, p: &Place) -> Option<f64> {
    let a = vm.host_data::<Animation>(o.into())?;
    let (timeline, range, e) = (a.timeline, a.range.clone(), a.effect);
    let target = vm.host_data::<Effect>(e)?.target;
    let n = conv::as_node(vm, target);
    timelines::place_between(vm, timeline, &range, p, n)
}
/// Whether one is under way or held, so that whoever waits for its end has to
/// go on waiting.
pub fn is_going(vm: &mut Vm, o: Obj) -> bool {
    matches!(playing::state(vm, o.into()), "running" | "paused")
}
/// The same for any that scripts have made for a pseudo-element whose name
/// begins like this.
pub fn is_moving_part(vm: &mut Vm, n: NodeId, begins: &str) -> bool {
    if !is_any(page(vm)) {
        return false;
    }
    let all = page(vm).part::<Running>().all.clone();
    all.into_iter().any(|o| {
        let a = vm.host_data::<Animation>(o.into());
        let a = a.filter(|a| !a.sheet.as_ref().is_some_and(|s| s.is_on));
        let e = a.and_then(|a| vm.host_data::<Effect>(a.effect));
        let is_part = |e: &Effect| {
            let beside = e.beside.as_deref();
            beside.is_some_and(|b| b.starts_with(begins)) && conv::as_node(vm, e.target) == Some(n)
        };
        e.is_some_and(is_part) && is_going(vm, o)
    })
}
/// Whether scripts have made any animation that is not over.
pub fn is_any(p: &Page) -> bool {
    p.part_ref::<Running>().is_some_and(|r| !r.all.is_empty())
}
/// How far an animation is, its delay counted.
pub fn time_of(vm: &mut Vm, o: Obj) -> Option<f64> {
    playing::current(vm, o.into())
}
/// What scripts have given movement, with its keyframes, which part of the way
/// each is at, and whether it goes on.
pub fn at_now(vm: &mut Vm) -> Vec<(Key, motion::Stops, (f64, bool), bool)> {
    let mut out = Vec::new();
    let Some(all) = page(vm).part_ref::<Running>().map(|r| r.all.clone()) else {
        return Vec::new();
    };
    for o in all {
        if playing::is_scrolled(vm, o.into()) {
            continue;
        }
        let runs = playing::state(vm, o.into()) == "running";
        let time = playing::current(vm, o.into());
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
        let Some((part, is_before)) = e.times(None).progress(time, goes_back) else {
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
        let stops = motion::Stops::of(vm, k, &steps);
        out.push((order, (k, stops, (part, is_before), runs)));
    }
    out.sort_by_key(|x| x.0);
    out.into_iter().map(|x| x.1).collect()
}
/// What an element looks like by the animations scripts have given it.
pub fn shown(p: &Page, n: NodeId) -> Option<SharedBlock> {
    p.part_ref::<Running>()?.shown.get(&n).cloned()
}
/// A script has an effect move something else. Another one may have the say in
/// all of that now.
fn changed(vm: &mut Vm) {
    show(vm);
    let known = page(vm).part::<Running>();
    if known.all.len() > 1 {
        known.may_replace = true;
        page(vm).tasks.draw();
    }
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
    let mut is_held = false;
    for o in page(vm).part::<Running>().all.clone() {
        // What goes by scrolling is seen where it is: see [`crate::driven`].
        let by_scrolling = playing::is_scrolled(vm, o.into());
        let state = playing::state(vm, o.into());
        let time = playing::current(vm, o.into());
        is_held |= stands_still(vm, o, state) && !by_scrolling;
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
            _ if by_scrolling => false,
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
        if is_seen || by_scrolling || matches!(state, "paused" | "running") {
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
        // How something moves is not itself moved.
        let is_own = |d: &&Decl| {
            let name = d.name.text();
            let all = ["transition-", "animation-", "interpolate-size"];
            all.iter().any(|a| name.starts_with(a))
        };
        let block = block.borrow();
        own.extend(block.list.iter().filter(|d| !is_own(d)).cloned());
    }
    page(vm).part::<Running>().held = held;
    let by_style = page(vm).part::<Running>().by_style;
    crate::driven::held(page(vm), is_held, by_style);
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

/// Whether an animation has a say in what is seen now, or will have one by
/// itself.
fn is_relevant(vm: &mut Vm, a: Value) -> bool {
    let Some((times, time, _)) = playing::so_far(vm, a) else {
        return false;
    };
    let Some(Animation { rate, waits, .. }) = vm.host_data::<Animation>(a) else {
        return false;
    };
    let (rate, waits) = (*rate, waits.is_some());
    let Some(time) = time else {
        // It has not come to its time yet, or scrolling cannot say any.
        return !playing::is_idle(vm, a);
    };
    let end = times.end();
    let (from, to) = (
        times.delay.clamp(0.0, end),
        (times.delay + times.length()).clamp(0.0, end),
    );
    let is_before = time < from || rate < 0.0 && time == from;
    let is_after = time > to || rate >= 0.0 && time == to;
    if is_before {
        return waits || rate > 0.0 || times.fills[0];
    }
    if is_after {
        let scrolls = playing::is_scrolled(vm, a);
        return waits || scrolls || rate < 0.0 || times.fills[1];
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
    // What moves may hang on how large a container is.
    if crate::css::cascade::hangs_on_boxes(vm, n)
        || is_element && crate::css::cascade::hangs_on_a_frame(vm, n)
    {
        crate::boxes::steps::wait_for(vm, crate::boxes::steps::What::Boxes)?;
        crate::layout::refresh_for_script(vm);
    }
    let doc = page(vm).dom.node(n).doc;
    if crate::frame::frame_of(page(vm), doc).is_some() {
        // Which rules count hangs on how large the page around makes the frame.
        crate::layout::refresh_for_script(vm);
    }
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
        let (said, at) = match &f.place {
            Some(p) => (told(vm, p).unwrap_or(Value::NULL), Value::NULL),
            None => (Value::num(f.at), Value::num(f.at)),
        };
        let first = [
            ("offset", said),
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
    let is_styled = !of.is_transition;
    let data = Effect {
        target,
        frames,
        by: Value::NULL,
        is_styled,
        given: [false; 5],
        delay: model.delay,
        end_delay: 0.0,
        duration: model.duration,
        first: 0.0,
        iterations: model.iterations,
        fill: model.fill,
        direction: model.direction,
        easing: model.easing,
        beside: part.map(|p| p.to_string().into()),
        steps,
        joins: Joins::Replace,
        piles_up: false,
    };
    let e = new_object(vm, &KEYFRAME_EFFECT, data).into();
    let doc = page(vm).dom.node(of.key.0).doc;
    let clock = timeline_in(vm, doc);
    let mut data = new_animation(vm, e, clock);
    vm.root(data.id);
    let kind = match of.is_transition {
        true => &CSS_TRANSITION,
        false => &CSS_ANIMATION,
    };
    data.sheet = Some(Box::new(of));
    set_going(&mut data, start, now, is_paused);
    let o = new_object(vm, kind, data);
    _ = takes_effect(vm, o.into());
    _ = playing::settle(vm, o.into());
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
/// The styles have one go by something else than the clock, or by other times on
/// that. `pauses` where they hold it now or let it go on, and `is_new` for one
/// that they have not had until now, with whether it is to have no timeline.
pub fn driven_by(
    vm: &mut Vm,
    o: Obj,
    model: Model,
    range: &[String; 2],
    pauses: Option<bool>,
    is_new: Option<bool>,
) {
    let v = o.into();
    // One that is to have no timeline stands at its beginning, and one whose
    // timeline is still to be found has not begun.
    let from = match is_new {
        Some(true) => Value::NULL,
        _ => timelines::of_style(vm, timelines::Kind::Nowhere, None).into(),
    };
    let Some(a) = vm.host_data_mut::<Animation>(v) else {
        return;
    };
    for (i, t) in range.iter().enumerate() {
        if !a.is_ranged[i] {
            a.range[i] = Place::read(t, i == 1);
        }
    }
    let e = a.effect;
    if is_new.is_some() {
        (a.start, a.held, a.timeline) = (None, None, from);
        a.follows = true;
    }
    if let Some(e) = vm.host_data_mut::<Effect>(e) {
        e.time_by(model);
    }
    by_style(vm, |vm| {
        _ = match pauses {
            Some(true) => playing::pause(vm, v),
            Some(false) => playing::play(vm, v, is_new.is_some()),
            None => Ok(()),
        };
        _ = playing::moved(vm, v);
    });
}
fn by_style(vm: &mut Vm, f: impl FnOnce(&mut Vm)) {
    let old = std::mem::replace(&mut page(vm).part::<Running>().by_style, true);
    f(vm);
    page(vm).part::<Running>().by_style = old;
}
/// The timeline that the styles have found for one, unless a script has given
/// it another.
pub fn goes_by(vm: &mut Vm, o: Obj, timeline: Value) {
    let a = vm.host_data::<Animation>(o.into());
    if a.is_some_and(|a| !a.is_placed && a.timeline != timeline) {
        by_style(vm, |vm| {
            _ = playing::set_timeline(vm, o.into(), timeline);
        });
    }
}
pub fn goes_by_clock(vm: &mut Vm, o: Obj) {
    let e = vm.host_data::<Animation>(o.into()).map(|a| a.effect);
    let target = e.and_then(|e| vm.host_data::<Effect>(e)).map(|e| e.target);
    let n = target.and_then(|t| conv::as_node(vm, t));
    let clock = match n.map(|n| page(vm).dom.node(n).doc) {
        Some(doc) => timeline_in(vm, doc),
        None => timeline(vm),
    };
    goes_by(vm, o, clock);
}
/// The animations that go by scrolling.
pub fn driven(vm: &mut Vm) -> Vec<Obj> {
    let all = page(vm).part::<Running>().all.clone();
    let is_one = |o: &Obj| playing::is_scrolled(vm, (*o).into());
    all.into_iter().filter(is_one).collect()
}
/// Whether an animation stands still where none of its keyframes may be.
fn stands_still(vm: &Vm, o: Obj, state: &str) -> bool {
    let e = vm.host_data::<Animation>(o.into()).map(|a| a.effect);
    let e = e.and_then(|e| vm.host_data::<Effect>(e));
    state == "paused" || state == "finished" && e.is_some_and(|e| e.piles_up)
}
/// Those that go by the clock and are held somewhere.
pub fn held_ones(vm: &mut Vm) -> Vec<Obj> {
    let all = page(vm).part::<Running>().all.clone();
    let is_one = |o: &Obj| {
        let v = (*o).into();
        let state = playing::state(vm, v);
        !playing::is_scrolled(vm, v) && stands_still(vm, *o, state)
    };
    all.into_iter().filter(is_one).collect()
}
pub fn timeline_of(vm: &Vm, o: Obj) -> Option<Obj> {
    vm.host_data::<Animation>(o.into())?.timeline.as_object()
}
/// What one moves, and which properties its keyframes speak of.
pub fn is_about(vm: &mut Vm, o: Obj) -> Option<(Key, Vec<Name>)> {
    let a = vm.host_data::<Animation>(o.into())?;
    let (e, own) = (a.effect, a.sheet.as_ref().map(|s| s.key));
    let e = vm.host_data::<Effect>(e)?;
    let (target, beside, steps) = (e.target, e.beside.clone(), e.steps.clone());
    let n = conv::as_node(vm, target)?;
    let k = match (own.filter(|k| k.0 == n), beside) {
        (Some(k), _) => k,
        (None, None) => (n, 0),
        (None, Some(p)) => {
            let part = crate::css::style::part_named(&p)?;
            (n, crate::css::cascade::pseudo(vm, &part))
        }
    };
    let mut names: Vec<Name> = Vec::new();
    for s in steps.iter() {
        s.says.with(|b| {
            for d in &b.list {
                if !names.contains(&d.name) {
                    names.push(d.name.clone());
                }
            }
        });
    }
    Some((k, names))
}
/// What an animation of a style moves, and its name there.
pub fn name_in_style(vm: &Vm, o: Obj) -> Option<(Key, Rc<str>)> {
    let of = vm.host_data::<Animation>(o.into())?.sheet.as_ref()?;
    (!of.is_transition).then(|| (of.key, of.name.clone()))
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
        e.time_by(model);
    }
    _ = playing::finish_up(vm, o.into(), false, false);
    _ = playing::settle(vm, o.into());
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
    _ = playing::cancel(vm, o.into());
}
/// Writes what it comes to now into the `style` attribute, with what is under
/// it but without what is above.
fn commit(vm: &mut Vm, c: &Call) -> Res<Value> {
    fresh(vm, c.this)?;
    let a = this(vm, c.this)?;
    let (e, of) = (a.effect, a.sheet.as_ref().filter(|s| s.is_on));
    let rank = of.map_or(Rank::OfScript, |s| match s.is_transition {
        true => Rank::Transition,
        false => Rank::OfSheet,
    });
    let Some(e) = vm.host_data::<Effect>(e) else {
        return Ok(Value::UNDEFINED);
    };
    let (target, is_beside) = (e.target, e.beside.is_some());
    let Some(n) = conv::as_node(vm, target) else {
        return Ok(Value::UNDEFINED);
    };
    let name = page(vm).dom.element(n).map(|e| e.name.ns.clone());
    let has_style = name.is_some_and(|ns| ns == ns!(html) || ns == ns!(svg) || ns == ns!(mathml));
    if is_beside || !has_style {
        return Err(crate::error::dom_error(
            vm,
            "NoModificationAllowedError",
            "What is moved has no style of its own.",
        ));
    }
    if !crate::css::cascade::is_shown(vm, n) {
        return Err(crate::error::dom_error(
            vm,
            "InvalidStateError",
            "What is moved is not in the page as it is shown.",
        ));
    }
    let (Some(o), Some((k, names))) = (c.this.as_object(), about(vm, c.this)) else {
        return Ok(Value::UNDEFINED);
    };
    // One that is over and does not stay leaves what is under it, which is
    // written down all the same.
    let mut all = Vec::with_capacity(names.len());
    for p in names {
        let mut v = moving::up_to(vm, k, &p, o, rank);
        if matches!(p, Name::Long(l) if props::long(l).name == "transform") {
            v = without_second_zero(&v).into();
        }
        all.push((p, v));
    }
    crate::css::style::say(vm, n, &all)?;
    Ok(Value::UNDEFINED)
}
/// A style says how far something is moved in the shortest way, with the second
/// length left out where that is zero.
fn without_second_zero(t: &str) -> String {
    let mut out = String::with_capacity(t.len());
    let mut rest = t;
    while let Some((before, after)) = rest.split_once("translate(") {
        out.push_str(before);
        out.push_str("translate(");
        rest = after;
        if let Some((x, more)) = rest.split_once(", 0px)") {
            if !x.contains([',', ')', '(']) {
                out.push_str(x);
                out.push(')');
                rest = more;
            }
        }
    }
    out.push_str(rest);
    out
}
/// What an animation moves, with the names of the properties as they are for
/// the way the text of that runs.
fn about(vm: &mut Vm, v: Value) -> Option<(Key, Vec<Name>)> {
    let (k, mut names) = is_about(vm, v.as_object()?)?;
    for name in &mut names {
        if let Name::Long(l) = name {
            *l = crate::css::style::physical_of(vm, k, *l);
        }
    }
    names.sort_unstable();
    names.dedup();
    Some((k, names))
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
    #[test]
    fn an_animation_goes_when_others_have_the_say_in_all_that_it_moves() {
        let mut p = page();
        let code = "var log = [], go = {duration: 20, fill: 'forwards'};
             const one = (frames, name) => { const a = x.animate(frames, go);
                 a.onremove = e => log.push(name + e.type + e.currentTime); return a; };
             var a = one({opacity: 0.5}, 'a'), b = one({opacity: 0.6, width: '9px'}, 'b'),
                 c = one({opacity: 0.7}, 'c'), d = one({width: '5px'}, 'd');
             b.persist(); a.finished.then(() => log.push(a.replaceState));";
        p.eval(code).unwrap();
        p.run(Duration::from_secs(2));
        let code = "log.push(b.replaceState, c.replaceState, x.getAnimations().length,
                 getComputedStyle(x).opacity); a.commitStyles(); log.push(x.style.opacity);
             log.join()";
        assert_eq!(
            p.eval(code).as_deref(),
            Ok("removed,aremove20,persisted,active,3,0.7,0.5")
        );
    }
    #[test]
    fn rounds_go_on_from_each_other_where_a_script_wants_that() {
        let mut p = page();
        let code = "const a = x.animate({marginLeft: ['0px', '10px']}, {duration: 100,
                 iterations: 10, iterationComposite: 'accumulate'});
             a.pause(); a.currentTime = 250; const s = getComputedStyle(x), out = [s.marginLeft];
             a.effect.iterationComposite = 'replace'; out.push(s.marginLeft);
             a.effect.iterationComposite = 'more'; out.push(a.effect.iterationComposite);
             out.join()";
        assert_eq!(p.eval(code).as_deref(), Ok("25px,5px,replace"));
    }
    #[test]
    fn a_style_keeps_what_an_animation_has_come_to() {
        let mut p = page();
        let code = "x.style.cssText = 'font-size: 10px; margin-left: 1px';
             const a = x.animate({transform: ['none', 'translate(2em)'], marginLeft: ['0px', '2em'],
                 opacity: [0, 1]}, 100);
             a.pause(); a.currentTime = 50; a.commitStyles(); a.cancel();
             const out = [x.style.transform, x.style.marginLeft, x.style.opacity];
             // Its id is a name of the window only as long as it is in the page.
             const e = x;
             for (const f of [() => { e.remove(); e.animate({opacity: 0}, 9).commitStyles(); },
                 () => e.animate({opacity: 0}, {pseudoElement: '::before'}).commitStyles()])
                 try { f(); } catch (e) { out.push(e.name); }
             out.join('|')";
        let kept = "translate(10px)|10px|0.5|InvalidStateError|NoModificationAllowedError";
        assert_eq!(p.eval(code).as_deref(), Ok(kept));
    }
    #[test]
    fn only_what_can_be_moved_is_asked_of_keyframes() {
        let mut p = page();
        let code = "const asked = [], names = ['width', 'opacity', 'direction', 'float', 'easing',
                 'cssFloat', 'composite', 'offset', 'more'];
             const o = {}; for (const n of names) Object.defineProperty(o, n, {enumerable: true,
                 get() { asked.push(n); return n == 'easing' ? 'ease' : undefined; }});
             const f = new KeyframeEffect(null, [o, {width: 'none', height: '1.0px',
                 margin: 'var(--a)', easing: 'steps( 2 )'}]).getKeyframes();
             const out = [asked.join(), f[0].easing, 'width' in f[1], f[1].height, f[1].margin,
                 f[1].easing];
             for (const wrong of [{easing: ''}, {easing: ['ease', 'none'], width: '1px'}])
                 try { new KeyframeEffect(null, wrong); } catch (e) { out.push(e.name); }
             out.join('|')";
        assert_eq!(
            p.eval(code).as_deref(),
            Ok(
                "composite,easing,offset,cssFloat,opacity,width|ease|false|1px|var(--a)|steps(2)|TypeError|TypeError"
            )
        );
    }
}
