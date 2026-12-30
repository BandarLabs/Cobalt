//! The movements of style sheets as objects, for `getAnimations()`.
//!
//! Scripts wait for them to end, hold them or put an end to them. Nothing of
//! this is made before a script asks for it: until then a movement is what
//! [`super::motion`] knows of it.

use super::cascade::{self, Key};
use super::decl::{Name, Val};
use super::matching;
use super::motion::{
    call_off, follow, is_over, list, listened, look, motions, moving, plan, Animation, Under,
};
use super::props;
use super::rules::What;
use super::style::camel;
use crate::animation::{self, Frame, Model, OfSheet};
use crate::page::{moment, page};
use kobo_dom::NodeId;
use kobo_js::{Obj, Vm};

/// What a script has made of a movement.
pub struct Steer {
    pub state: &'static str,
    /// How far it is, with its delay counted, and how fast it goes.
    pub time: f64,
    pub rate: f64,
}

/// Makes the objects of all that moves an element, or anything in it, by style
/// sheets now.
pub fn meet(vm: &mut Vm, root: NodeId, below: bool) {
    listened(vm, "animation");
    listened(vm, "transition");
    match below {
        true => crate::layout::refresh_for_script(vm),
        false => _ = cascade::named(vm, (root, 0), "animation-name"),
    }
    look(vm);
    follow(vm, true);
    crate::driven::resolve(vm);
    let now = moment(vm);
    let is_new = |u: &Under| u.object.is_none() && !is_over(u, now);
    let m = motions(vm);
    let mut animations: Vec<(Key, usize)> = Vec::new();
    for (k, all) in &m.animations {
        let new = all.iter().enumerate().filter(|(_, u)| is_new(u));
        animations.extend(new.map(|(i, _)| (*k, i)));
    }
    let transitions = m.transitions.iter().filter(|(_, u)| is_new(u));
    let mut transitions: Vec<(Key, Name)> = transitions.map(|(k, _)| k.clone()).collect();
    let is_in = |vm: &mut Vm, n: NodeId| {
        let dom = &page(vm).dom;
        n == root || below && dom.ancestors(n).any(|a| a == root)
    };
    animations.sort_unstable();
    transitions.sort_unstable();
    for (k, i) in animations {
        if is_in(vm, k.0) {
            meet_animation(vm, k, i);
        }
    }
    for k in transitions {
        if is_in(vm, k.0 .0) {
            meet_transition(vm, k);
        }
    }
}
fn meet_animation(vm: &mut Vm, k: Key, i: usize) {
    let Some(a) = motions(vm).animations[&k][i].by.clone() else {
        return;
    };
    let frames = frames_of(vm, k, &a.name, i);
    let now = moment(vm);
    let u = &motions(vm).animations[&k][i];
    let of = OfSheet {
        key: k,
        name: u.name.clone(),
        is_transition: false,
        is_on: true,
        place: i as u64,
    };
    let start = u.start(&a, now);
    let o = animation::of_sheet(vm, of, model(&a), &frames, [start, now], a.is_paused);
    motions(vm).animations.get_mut(&k).expect("just seen")[i].object = Some(o);
}
/// Has an animation go by what its style names in place of the clock, or by the
/// clock again. It is what `was` says until now, or new.
pub(super) fn drive(vm: &mut Vm, k: Key, i: usize, was: Option<Animation>) {
    let u = &motions(vm).animations[&k][i];
    let (Some(a), is_met) = (u.by.clone(), u.object.is_some()) else {
        return;
    };
    if !is_met && was.is_some() {
        // It has gone by the clock, and goes on from where it is.
        if let Some(u) = motions(vm).animations.get_mut(&k) {
            u[i].by = was.clone();
        }
    }
    if !is_met {
        meet_animation(vm, k, i);
    }
    let Some(u) = motions(vm).animations.get_mut(&k).map(|all| &mut all[i]) else {
        return;
    };
    u.by = Some(a.clone());
    let (o, name) = (u.object, u.name.clone());
    let is_new = was.is_none();
    if a.is_driven() {
        for t in std::mem::take(&mut u.timers) {
            crate::task::cancel(vm, t);
        }
        let mine = |c: &super::motion::Coming| c.target == k && c.name == name;
        motions(vm).coming.retain(|_, c| !mine(c));
    }
    let Some(o) = o else { return };
    let is_held = was.is_some_and(|w| w.is_paused);
    let pauses = (is_new || is_held != a.is_paused).then_some(a.is_paused);
    let is_new = is_new.then_some(a.timeline == "none");
    animation::driven_by(vm, o, model(&a), &a.range, pauses, is_new);
    if !a.is_driven() {
        animation::goes_by_clock(vm, o);
    }
}
fn meet_transition(vm: &mut Vm, k: (Key, Name)) {
    let now = moment(vm);
    let u = &motions(vm).transitions[&k];
    let (Some(a), Some(between)) = (u.by.clone(), u.between.clone()) else {
        return;
    };
    let easing = u.easing.as_deref().unwrap_or("ease").to_string();
    let of = OfSheet {
        key: k.0,
        name: u.name.clone(),
        is_transition: true,
        is_on: true,
        place: u.batch,
    };
    let start = u.start(&a, now);
    let name = match k.1 {
        Name::Long(_) => camel(&u.name),
        Name::Custom(_) => u.name.to_string(),
    };
    let frames = [0.0, 1.0].map(|at| Frame {
        at,
        place: None,
        easing: "linear".into(),
        says: vec![(name.clone(), between[at as usize].to_string())],
    });
    let mut model = model(&a);
    model.easing = easing;
    let o = animation::of_sheet(vm, of, model, &frames, [start, now], false);
    motions(vm)
        .transitions
        .get_mut(&k)
        .expect("just seen")
        .object = Some(o);
}
/// How a transition of this property goes along, by the last name in the list
/// that speaks of it.
pub(super) fn easing_of(vm: &mut Vm, k: Key, p: &Name) -> String {
    let ways = cascade::named(vm, k, "transition-timing-function");
    let ways = list(&ways);
    let at = place_of(vm, k, p).unwrap_or(0);
    ways[at % ways.len()].to_string()
}
/// The last place in the list of what takes time that speaks of a property.
pub(super) fn place_of(vm: &mut Vm, k: Key, p: &Name) -> Option<usize> {
    let names = cascade::named(vm, k, "transition-property");
    let is_it = |name: &&str| {
        *name == "all"
            || match props::find(name) {
                Some(props::Prop::Long(q)) => Name::Long(super::style::physical_of(vm, k, q)) == *p,
                Some(props::Prop::Short(s)) => {
                    let mut longs = props::longs_of(s).iter();
                    longs.any(|q| Name::Long(super::style::physical_of(vm, k, *q)) == *p)
                }
                None => **name == *p.text(),
            }
    };
    list(&names).iter().rposition(is_it)
}
/// What scripts have of a movement, made if none has asked for it so far.
pub(super) fn object_of(vm: &mut Vm, k: Key, name: &str, is_transition: bool) -> Option<Obj> {
    if is_transition {
        let id = (k, Name::of(name));
        if motions(vm).transitions.get(&id)?.object.is_none() {
            meet_transition(vm, id.clone());
        }
        return motions(vm).transitions.get(&id)?.object;
    }
    let all = motions(vm).animations.get(&k)?;
    let i = all.iter().position(|u| &*u.name == name)?;
    if all[i].object.is_none() {
        meet_animation(vm, k, i);
    }
    motions(vm).animations.get(&k)?.get(i)?.object
}
fn model(a: &Animation) -> Model {
    Model {
        delay: a.delay,
        duration: (!a.is_auto).then_some(a.duration),
        iterations: a.count,
        fill: match a.fills {
            [true, true] => "both",
            [true, false] => "backwards",
            [false, true] => "forwards",
            _ => "none",
        }
        .into(),
        direction: a.direction.clone(),
        easing: "linear".into(),
    }
}
/// The keyframes of an animation, those for the same place put together.
fn frames_of(vm: &mut Vm, k: Key, name: &str, i: usize) -> Vec<Frame> {
    let ways = cascade::named(vm, k, "animation-timing-function");
    let ways = list(&ways);
    let usual = ways[i % ways.len()];
    let Some(rule) = matching::frames(vm, k, name) else {
        return Vec::new();
    };
    let What::Keyframes { rules, .. } = &rule.what else {
        return Vec::new();
    };
    let mut out: Vec<Frame> = Vec::new();
    let way = props::id("animation-timing-function");
    for rule in rules.borrow().iter() {
        let What::Keyframe { keys, body } = &rule.what else {
            continue;
        };
        let body = body.get();
        let own = |d: &&super::decl::Decl| d.name == Name::Long(way);
        let easing = body.list.iter().rfind(own);
        let easing = easing.map_or(usual, |d| d.val.shown());
        for key in keys.borrow().iter() {
            let (at, place) = (key.at / 100.0, key.place());
            let is_same = |f: &Frame| match &place {
                Some(_) => f.place == place,
                None => f.place.is_none() && f.at == at,
            };
            let same = out.iter().position(|f| is_same(f) && f.easing == easing);
            let i = same.unwrap_or_else(|| {
                out.push(Frame {
                    at,
                    place: place.clone(),
                    easing: easing.into(),
                    says: Vec::new(),
                });
                out.len() - 1
            });
            // Of two for the same place the later one says where it stands.
            let last = out.len() - 1;
            if place.is_some() {
                out[i..].rotate_left(1);
            }
            let i = if place.is_some() { last } else { i };
            for d in &body.list {
                // These say how it moves, and do not move themselves.
                if d.name.text().starts_with("animation-") {
                    continue;
                }
                let name = super::style::name_in_script(&d.name);
                if !matches!(d.val, Val::Pending(..)) {
                    let says = &mut out[i].says;
                    says.retain(|s| s.0 != name);
                    says.push((name, d.val.shown().to_string()));
                }
            }
        }
    }
    let order = |f: &Frame| {
        (
            f.place.is_some(),
            if f.place.is_some() { 0.0 } else { f.at },
        )
    };
    out.sort_by(|a, b| {
        let (a, b) = (order(a), order(b));
        a.0.cmp(&b.0).then(a.1.total_cmp(&b.1))
    });
    out
}

/// A style has given a movement other times, or holds it. One that a script
/// has taken into its own hands stays as that says.
pub(super) fn retimed(vm: &mut Vm, u: &Under) {
    if let (Some(o), Some(a), false) = (u.object, &u.by, u.is_steered) {
        let now = moment(vm);
        let start = u.start(a, now);
        animation::retimed(vm, o, model(a), [start, now], a.is_paused);
    }
}
/// Whether a script has put an end to an animation that a style still names.
pub(super) fn is_off(vm: &mut Vm, k: Key, name: &str) -> bool {
    let off = &motions(vm).off;
    !off.is_empty() && off.iter().any(|x| x.0 == k && *x.1 == *name)
}

/// Whether a script has the say in a movement.
pub fn is_steered(vm: &mut Vm, of: &OfSheet) -> bool {
    let m = motions(vm);
    let u = match of.is_transition {
        true => m.transitions.get(&(of.key, Name::of(&of.name))),
        false => {
            let all = m.animations.get(&of.key);
            all.and_then(|all| all.iter().find(|u| u.name == of.name))
        }
    };
    u.is_some_and(|u| u.is_steered)
}
/// A script has a movement do something else, so its events come at other
/// times or not at all.
pub fn steered(vm: &mut Vm, of: &OfSheet, to: &Steer) {
    let k = of.key;
    let p = of.is_transition.then(|| Name::of(&of.name));
    let m = motions(vm);
    let found = match &p {
        Some(p) => m.transitions.remove(&(k, p.clone())),
        None => m.animations.get_mut(&k).and_then(|all| {
            let i = all.iter().position(|u| u.name == of.name)?;
            let old = &mut all[i];
            // It keeps its place among the others meanwhile.
            let still = Under {
                timers: Vec::new(),
                ..old.clone()
            };
            Some(std::mem::replace(old, still))
        }),
    };
    let Some(mut u) = found else { return };
    let m = motions(vm);
    let mine = |c: &super::motion::Coming| c.target == k && c.name == u.name;
    // Nothing that is done to it undoes that it is there.
    let is_new = m
        .coming
        .values()
        .any(|c| mine(c) && c.kind.ends_with("run"));
    for c in m.coming.values().filter(|c| mine(c)) {
        u.owes[0] |= c.kind.ends_with("start");
        u.owes[1] |= c.kind.ends_with("end");
    }
    m.coming.retain(|_, c| !mine(c));
    for t in std::mem::take(&mut u.timers) {
        crate::task::cancel(vm, t);
    }
    u.is_steered = true;
    if let Some(p) = &p {
        moving::hand_over(vm, k, p);
    }
    if p.is_none() && to.state != "idle" && to.state != "finished" {
        tell_round(vm, k, &mut u, to.time);
    }
    if to.state == "idle" {
        let kind = match p {
            Some(_) => "transitioncancel",
            None => "animationcancel",
        };
        if u.owes[1] {
            let elapsed = (to.time - u.by.as_ref().map_or(0.0, |a| a.delay)).max(0.0) / 1e3;
            plan(vm, k, kind, &u.name, elapsed, 0.0);
        }
        if p.is_none() {
            u.owes = [true; 2];
            motions(vm).off.push((k, u.name.clone()));
            crate::boxes::restyled(page(vm), &[k.0]);
            put_back(vm, k, u);
        }
        return;
    }
    let off = &mut motions(vm).off;
    let many = off.len();
    off.retain(|x| !(x.0 == k && x.1 == u.name));
    if off.len() < many {
        crate::boxes::restyled(page(vm), &[k.0]);
    }
    if is_new {
        let run = plan(vm, k, "transitionrun", &u.name, 0.0, 0.0);
        u.timers.push(run);
    }
    if to.state != "paused" {
        plan_again(vm, k, &mut u, to, p.is_some());
    } else if u.owes[0] && u.by.as_ref().is_some_and(|a| to.time >= a.delay) {
        // It is held after its beginning.
        let start = match p {
            Some(_) => "transitionstart",
            None => "animationstart",
        };
        let start = plan(vm, k, start, &u.name, 0.0, 0.0);
        u.timers.push(start);
        u.owes[0] = false;
    }
    match p {
        Some(p) => _ = motions(vm).transitions.insert((k, p), u),
        None => put_back(vm, k, u),
    }
}
/// One that is sent to another of its rounds has come to that one now, if
/// scripts know that it has begun.
fn tell_round(vm: &mut Vm, k: Key, u: &mut Under, time: f64) {
    let Some(a) = &u.by else { return };
    let since = time - a.delay;
    if since < 0.0 || a.duration < 50.0 {
        return;
    }
    let round = (since / a.duration).floor();
    if round != u.round && !u.owes[0] && round > 0.0 && round < a.count {
        let elapsed = round * a.duration / 1e3;
        plan(vm, k, "animationiteration", &u.name, elapsed, 0.0);
    }
    u.round = round;
}
fn put_back(vm: &mut Vm, k: Key, u: Under) {
    if let Some(all) = motions(vm).animations.get_mut(&k) {
        if let Some(old) = all.iter_mut().find(|x| x.name == u.name) {
            *old = u;
        }
    }
}
/// Plans the events of a movement that goes on from some time at some speed.
fn plan_again(vm: &mut Vm, k: Key, u: &mut Under, to: &Steer, is_transition: bool) {
    let Some(a) = u.by.clone() else { return };
    let length = a.length();
    let [start, end] = match is_transition {
        true => ["transitionstart", "transitionend"],
        false => ["animationstart", "animationend"],
    };
    // How long until it is at a time of its own.
    let until = |time: f64| match to.rate == 0.0 {
        true => f64::INFINITY,
        false => ((time - to.time) / to.rate).max(0.0),
    };
    let is_done = to.state == "finished";
    if u.owes[0] {
        let after = if is_done { 0.0 } else { until(a.delay) };
        if after.is_finite() {
            u.timers.push(plan(vm, k, start, &u.name, 0.0, after));
        }
    }
    if to.rate > 0.0 && !is_transition && !is_done && a.duration >= 50.0 {
        let first = ((to.time - a.delay) / a.duration).floor().max(0.0);
        for i in 1..=100 {
            let at = first + f64::from(i);
            if at >= a.count {
                break;
            }
            let when = a.duration * at;
            let after = until(a.delay + when);
            let id = plan(vm, k, "animationiteration", &u.name, when / 1e3, after);
            u.timers.push(id);
        }
    }
    let (at, elapsed) = match to.rate >= 0.0 {
        true => (a.delay + length, length / 1e3),
        false => (a.delay, 0.0),
    };
    let after = if is_done { 0.0 } else { until(at) };
    if u.owes[1] && after.is_finite() {
        u.timers.push(plan(vm, k, end, &u.name, elapsed, after));
    }
    u.owes = [false; 2];
}
/// Takes a movement away that a style does not ask for any more.
pub(super) fn dropped(vm: &mut Vm, k: Key, u: Under, was_on: bool) {
    motions(vm).off.retain(|x| !(x.0 == k && x.1 == u.name));
    match was_on {
        true => call_off(vm, k, u, "animationcancel"),
        false => let_go(vm, &u),
    }
}
/// Its object goes on without it, as one that has been canceled.
pub(super) fn let_go(vm: &mut Vm, u: &Under) {
    if let Some(o) = u.object {
        animation::let_go(vm, o);
    }
}
