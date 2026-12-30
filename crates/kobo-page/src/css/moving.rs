//! What a property comes to at one moment of a movement, for scripts that ask.
//!
//! The page itself is painted as it is when all movements are over. A script
//! that asks for a computed value is told what is so right now, as it may count
//! on that to go on from there. It is worked out for each question and kept
//! nowhere, so a page that never asks pays nothing for it.

use super::between::{both, Op};
use super::cascade::{self, Key};
use super::decl::{Name, Val};
use super::easing::Easing;
use super::matching::{self, Source};
use super::motion::{self, list, motions, Animation, Under};
use super::props;
use super::rules::{Rule, What};
use super::sized;
use crate::page::{moment, page};
use crate::timelines::Place;
use kobo_js::Vm;
use std::rc::Rc;

/// How a value and what would be there without it come together.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Joins {
    Replace,
    Add,
    Accumulate,
}
impl Joins {
    pub fn name(self) -> &'static str {
        match self {
            Joins::Replace => "replace",
            Joins::Add => "add",
            Joins::Accumulate => "accumulate",
        }
    }
    pub fn read(text: &str) -> Option<Joins> {
        Some(match text {
            "replace" => Joins::Replace,
            "add" => Joins::Add,
            "accumulate" => Joins::Accumulate,
            _ => return None,
        })
    }
}
/// A keyframe.
#[derive(Clone)]
pub struct Step {
    /// From 0 to 1.
    pub at: f64,
    /// The place on a timeline that it names in place of that.
    pub place: Option<Place>,
    pub easing: Rc<Easing>,
    pub joins: Joins,
    pub says: Source,
}
/// When a movement is where: in milliseconds, or in hundredths of the way where
/// it goes by scrolling.
#[derive(Clone)]
pub struct Times {
    pub delay: f64,
    pub duration: f64,
    /// For how long it is not over yet when it has come to its last keyframe.
    pub after: f64,
    /// Where in its rounds it begins, and how many there are.
    pub first: f64,
    pub count: f64,
    pub direction: String,
    /// It has an effect before it begins, and when it is over.
    pub fills: [bool; 2],
    /// It is still under way at the very ends of its way.
    pub is_open: bool,
}
/// Where a movement is.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Before,
    On,
    After,
}
/// So many rounds of a length, none of either being nothing at all.
pub fn length(duration: f64, count: f64) -> f64 {
    match duration == 0.0 || count == 0.0 {
        true => 0.0,
        false => duration * count,
    }
}
impl Times {
    /// How long it is under way.
    pub fn length(&self) -> f64 {
        length(self.duration, self.count)
    }
    pub fn end(&self) -> f64 {
        (self.delay + self.length() + self.after).max(0.0)
    }
    fn phase(&self, time: f64, goes_back: bool) -> Phase {
        let end = self.end();
        let from = self.delay.clamp(0.0, end);
        let to = (self.delay + self.length()).clamp(0.0, end);
        let closed = !self.is_open;
        if time < from || goes_back && closed && time == from {
            Phase::Before
        } else if time > to || !goes_back && closed && time == to {
            Phase::After
        } else {
            Phase::On
        }
    }
    /// Which phase of three it is in, for those who tell of its beginning and
    /// its end: not begun, under way, over.
    pub fn stage(&self, time: f64, goes_back: bool) -> i8 {
        match self.phase(time, goes_back) {
            Phase::Before => -1,
            Phase::On => 0,
            Phase::After => 1,
        }
    }
    /// The round it is in and how far in that.
    fn place(&self, time: f64, goes_back: bool) -> Option<(f64, f64, Phase)> {
        let long = self.length();
        let phase = self.phase(time, goes_back);
        let on = match phase {
            Phase::Before if self.fills[0] => (time - self.delay).max(0.0),
            Phase::After if self.fills[1] => (time - self.delay).clamp(0.0, long),
            Phase::On => time - self.delay,
            _ => return None,
        };
        let is_before = phase == Phase::Before;
        // The end of its last round is not the beginning of another one. So many
        // parts of a whole do not always come to all of it again.
        let is_whole = on == long || long.is_finite() && (on - long).abs() <= long * 1e-12;
        let at_end = !is_before && is_whole && self.count > 0.0;
        let rounds = self.first
            + match self.duration == 0.0 {
                true if is_before => 0.0,
                true => self.count,
                false if at_end => self.count,
                false => on / self.duration,
            };
        let (round, part) = match rounds {
            r if r.is_infinite() => {
                let part = self.first.fract();
                (r, if part == 0.0 { 1.0 } else { part })
            }
            r if at_end && r > 0.0 && r.fract() == 0.0 => (r - 1.0, 1.0),
            r => (r.floor(), r.fract()),
        };
        Some((round, part, phase))
    }
    /// The round it is in, counted from 0.
    pub fn round(&self, time: f64, goes_back: bool) -> Option<f64> {
        self.place(time, goes_back).map(|p| p.0)
    }
    /// How far it is between its first and its last keyframe so long after its
    /// start, and whether an easing with steps has not taken the first yet that
    /// it is at. `None` where nothing is to be seen of it.
    pub fn progress(&self, time: f64, goes_back: bool) -> Option<(f64, bool)> {
        let (round, part, phase) = self.place(time, goes_back)?;
        let is_odd = round.is_finite() && round % 2.0 == 1.0;
        let back = match &*self.direction {
            "reverse" => true,
            "alternate" => is_odd,
            "alternate-reverse" => !is_odd,
            _ => false,
        };
        Some(match back {
            true => (1.0 - part, phase == Phase::After),
            false => (part, phase == Phase::Before),
        })
    }
}

/// The same as [`now`], where also what moves further out and what else moves
/// in the element has a say: a length in the size of a font that is growing, or
/// a color that a custom property holds.
pub fn read(vm: &mut Vm, k: Key, p: &Name) -> Option<Rc<str>> {
    let all = movers(vm, k, p);
    let Some(first) = all.first().map(|m| m.0) else {
        return now(vm, k, p);
    };
    let mut line = vec![k];
    while let Some(u) = line.last().copied().filter(|u| *u != first) {
        line.extend(cascade::above(vm, u));
    }
    line.reverse();
    let end = value(vm, k, p);
    let old = cascade::put_aside(vm, &line);
    for (u, names) in all {
        // They may go by each other.
        for _ in 0..names.len().min(2) {
            let told = |n: &Name| {
                cascade::has_met_told(vm);
                let v = now(vm, u, n)?;
                Some((n.clone(), v, cascade::has_met_told(vm)))
            };
            let told: Vec<_> = names.iter().filter_map(told).collect();
            cascade::say_instead(vm, u, told);
        }
    }
    let mut out = now(vm, k, p);
    if out.is_none() {
        // Where it comes to the same the layout knows more of it.
        out = Some(value(vm, k, p)).filter(|v| *v != end);
    }
    cascade::put_back(vm, old);
    out
}
fn value(vm: &mut Vm, k: Key, p: &Name) -> Rc<str> {
    match p {
        Name::Long(p) => cascade::value(vm, k, *p),
        Name::Custom(n) => cascade::custom_shown(vm, k, n).into(),
    }
}
/// The elements from the outermost one on with what moves in them, where others
/// may go by it.
fn movers(vm: &mut Vm, k: Key, p: &Name) -> Vec<(Key, Vec<Name>)> {
    let mut out = Vec::new();
    let mut at = Some(k);
    while let Some(u) = at {
        let mut names = moving_in(vm, u);
        names.retain(|n| match n {
            Name::Custom(_) => u != k || n != p,
            Name::Long(l) if u == k => {
                let own = ["font-size", "font-family", "line-height", "color", "zoom"];
                n != p && own.contains(&props::long(*l).name)
            }
            Name::Long(l) => props::long(*l).inherited(),
        });
        if !names.is_empty() {
            out.push((u, names));
        }
        at = cascade::above(vm, u);
    }
    out.reverse();
    out
}
/// What the movements of an element are about.
fn moving_in(vm: &mut Vm, k: Key) -> Vec<Name> {
    let mut out: Vec<Name> = Vec::new();
    let of_block = |b: &super::decl::Block, out: &mut Vec<Name>| {
        for d in &b.list {
            if !out.contains(&d.name) {
                out.push(d.name.clone());
            }
        }
    };
    let m = motions(vm);
    out.extend(
        m.transitions
            .keys()
            .filter(|t| t.0 == k)
            .map(|t| t.1.clone()),
    );
    let named: Vec<Rc<str>> = m.animations.get(&k).map_or(Vec::new(), |all| {
        all.iter().map(|u| u.name.clone()).collect()
    });
    for name in named {
        let Some(rule) = matching::frames(vm, k, &name) else {
            continue;
        };
        let What::Keyframes { rules, .. } = &rule.what else {
            continue;
        };
        for r in rules.borrow().iter() {
            if let What::Keyframe { body, .. } = &r.what {
                of_block(&body.get(), &mut out);
            }
        }
    }
    for e in crate::animation::effects_on(vm, k) {
        for s in e.steps.iter() {
            s.says.with(|b| of_block(b, &mut out));
        }
    }
    // Logical names are about one of the sides.
    out.iter_mut().for_each(|n| {
        if let Name::Long(l) = n {
            *l = super::style::physical_of(vm, k, *l);
        }
    });
    out.sort_unstable();
    out.dedup();
    out
}
/// The value of a longhand or a custom property now, where a movement has a say
/// in it.
pub fn now(vm: &mut Vm, k: Key, p: &Name) -> Option<Rc<str>> {
    let v = so_far(vm, k, p)?;
    Some(finished(vm, k, p, &v))
}
/// The same as a style would say it, and not as scripts are told it.
pub fn so_far(vm: &mut Vm, k: Key, p: &Name) -> Option<Rc<str>> {
    let so_far = in_transition(vm, k, p);
    let name = p.text();
    let is_still = |s| name.starts_with(s);
    if ["animation", "transition", "interpolate-size"]
        .into_iter()
        .any(is_still)
    {
        return None;
    }
    if matches!(p, Name::Long(i) if k.1 != 0 && !cascade::takes(vm, k.1, *i)) {
        return None;
    }
    let mut all = of_sheets(vm, k, p, None);
    all.extend(crate::animation::effects_on(vm, k));
    if all.is_empty() {
        return so_far;
    }
    let names = all_names(vm, k, p);
    let is_about = |s: &Step| {
        s.says
            .with(|b| b.list.iter().any(|d| names.contains(&d.name)))
    };
    all.retain(|e| e.steps.iter().any(is_about));
    if all.is_empty() || cascade::is_firm(vm, k, &names) {
        return so_far;
    }
    let mut value = so_far.unwrap_or_else(|| cascade::as_if(vm, k, p, None));
    for e in &all {
        value = come_to(vm, k, p, &names, e, &value);
    }
    Some(value)
}
/// What a property comes to by one movement and all that have less to say, for
/// a script that has a style keep it. A row of transforms stays one.
pub fn up_to(vm: &mut Vm, k: Key, p: &Name, last: kobo_js::Obj, rank: Rank) -> Rc<str> {
    let under = in_transition(vm, k, p);
    let mut value = under.unwrap_or_else(|| cascade::as_if(vm, k, p, None));
    let mut all = match rank {
        Rank::Transition => Vec::new(),
        Rank::OfSheet => of_sheets(vm, k, p, Some(last)),
        Rank::OfScript => of_sheets(vm, k, p, None),
    };
    if rank == Rank::OfScript {
        all.extend(crate::animation::effects_until(vm, k, Some(last)));
    }
    let names = all_names(vm, k, p);
    let is_about = |s: &Step| {
        s.says
            .with(|b| b.list.iter().any(|d| names.contains(&d.name)))
    };
    all.retain(|e| e.steps.iter().any(is_about));
    for e in &all {
        value = come_to(vm, k, p, &names, e, &value);
    }
    match p {
        Name::Long(l) if props::long(*l).name == "transform" => value,
        _ => finished(vm, k, p, &value),
    }
}
/// Which kind of movement one is: what comes later has more to say.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Rank {
    Transition,
    OfSheet,
    OfScript,
}
/// What a property is without its animations, as scripts are told it.
pub fn without(vm: &mut Vm, k: Key, p: &Name) -> Rc<str> {
    let v = cascade::as_if(vm, k, p, None);
    finished(vm, k, p, &v)
}
/// An effect at one moment.
pub struct Effect {
    pub steps: Rc<Vec<Step>>,
    pub progress: f64,
    /// A step that it is at has not been taken yet.
    pub is_before: bool,
    /// How many rounds came before this one that it goes on from.
    pub rounds: u32,
    /// How it goes on from the start where no keyframe says what is there, if
    /// that is not evenly.
    pub usual: Option<Easing>,
}
/// Where the transition of a longhand is, if there is one under way.
pub(super) fn in_transition(vm: &mut Vm, k: Key, p: &Name) -> Option<Rc<str>> {
    let u = motions(vm).transitions.get(&(k, p.clone()))?;
    let (object, is_told) = (u.object, u.is_told);
    let way = u.easing.clone()?;
    let (by, [from, to]) = (u.by.clone()?, u.between.clone()?);
    let times = times(&by);
    let (began, held) = (u.began, u.held);
    let time = time_of(vm, began, held, object, &by);
    let (part, is_before) = times.progress(time?, false)?;
    let part = Easing::read(&way).map_or(part, |e| e.at(part, is_before));
    let value = mixed(vm, k, p, &from, &to, part);
    if is_told {
        cascade::meet_told(vm);
    }
    Some(finished(vm, k, p, &value))
}
pub(super) fn times(a: &Animation) -> Times {
    Times {
        delay: a.delay,
        duration: a.duration,
        count: a.count,
        after: 0.0,
        first: 0.0,
        direction: a.direction.clone(),
        fills: a.fills,
        is_open: false,
    }
}
/// How long ago a movement started, its delay counted.
fn time_of(
    vm: &mut Vm,
    began: f64,
    held: Option<f64>,
    object: Option<kobo_js::Obj>,
    a: &Animation,
) -> Option<f64> {
    if let Some(o) = object {
        return crate::animation::time_of(vm, o);
    }
    let since = held.unwrap_or(moment(vm) - began);
    Some(whole_steps(since + a.delay))
}
/// Times on a clock leave tiny rests behind when they are taken from each
/// other, and one that is a hair before its beginning would not have begun.
pub fn whole_steps(time: f64) -> f64 {
    (time * 1e6).round() / 1e6
}
/// The animations that the styles of an element name, in their order, all of
/// them or those up to one.
fn of_sheets(vm: &mut Vm, k: Key, p: &Name, last: Option<kobo_js::Obj>) -> Vec<Effect> {
    let Some(all) = motions(vm).animations.get(&k) else {
        return Vec::new();
    };
    let all: Vec<Under> = all.clone();
    // A name that comes later has more to say.
    let named = cascade::named(vm, k, "animation-name");
    let named = list(&named);
    let names = all_names(vm, k, p);
    let mut out = Vec::new();
    for (i, name) in named.iter().enumerate() {
        let name = &*motion::called(name);
        let Some(u) = all.iter().find(|u| &*u.name == name) else {
            continue;
        };
        let Some(by) = &u.by else { continue };
        let progress = match u.object {
            Some(o) => crate::animation::eased(vm, o),
            None => {
                let time = time_of(vm, u.began, u.held, None, by);
                time.and_then(|t| times(by).progress(t, false))
            }
        };
        let Some((progress, is_before)) = progress else {
            continue;
        };
        let given = u.object.and_then(|o| crate::animation::given_steps(vm, o));
        let usual = match given {
            Some(_) => None,
            None => Easing::read(&nth(vm, k, "animation-timing-function", i)),
        };
        let steps = given.unwrap_or_else(|| {
            let mut steps = steps_of(vm, k, name, i);
            steps.retain(|s| {
                s.says
                    .with(|b| b.list.iter().any(|d| names.contains(&d.name)))
            });
            Rc::new(steps)
        });
        let steps = crate::animation::placed(vm, u.object, steps);
        out.push(Effect {
            steps,
            progress,
            is_before,
            rounds: u.object.map_or(0, |o| crate::animation::rounds(vm, o)),
            usual,
        });
        if last.is_some() && u.object == last {
            break;
        }
    }
    out
}
/// What an animation comes to that is held between two of its keyframes, as if
/// it was a keyframe of its own. Pages show how far something has come this
/// way. One that is held at its beginning needs none of that, unless it starts
/// with a step.
pub(super) fn held(vm: &mut Vm, k: Key, a: &Animation, names: &str) -> Option<Rc<Rule>> {
    let i = list(names)
        .iter()
        .rposition(|n| motion::called(n) == a.name)?;
    let is_stepped = |vm: &mut Vm| {
        let ways = cascade::named(vm, k, "animation-timing-function");
        ways.contains("step")
    };
    if a.delay == 0.0 && !is_stepped(vm) {
        return None;
    }
    let (progress, is_before) = times(a).progress(0.0, false)?;
    let rule = matching::frames(vm, k, &a.name)?;
    let What::Keyframes { rules, .. } = &rule.what else {
        return None;
    };
    let mut about: Vec<Name> = Vec::new();
    for r in rules.borrow().iter() {
        let Some(body) = r.what.body() else { continue };
        for d in &body.get().list {
            let name = d.name.text();
            if !name.starts_with("animation") && !name.starts_with("transition") {
                about.push(d.name.clone());
            }
        }
    }
    for p in &mut about {
        if let Name::Long(l) = p {
            *l = super::style::physical_of(vm, k, *l);
        }
    }
    about.sort_unstable();
    about.dedup();
    let mut block = super::decl::Block::new(super::decl::Holds::Keyframe);
    let e = Effect {
        steps: Rc::new(steps_of(vm, k, &a.name, i)),
        progress,
        is_before,
        rounds: 0,
        usual: Easing::read(&nth(vm, k, "animation-timing-function", i)),
    };
    let zoom = cascade::zoom(vm, k);
    for p in about {
        let names = all_names(vm, k, &p);
        let under = cascade::as_if(vm, k, &p, None);
        let v = come_to(vm, k, &p, &names, &e, &under);
        let mut v = finished(vm, k, &p, &v);
        if let (Name::Long(l), true) = (&p, zoom != 1.0) {
            // It is enlarged like all that a keyframe says.
            v = super::compute::unzoomed(super::props::long(*l).name, &v, zoom).into();
        }
        block.list.push(super::decl::Decl {
            val: Val::Text(v),
            name: p,
            important: false,
        });
    }
    Some(super::rules::new_rule(What::Keyframe {
        keys: std::cell::RefCell::new(vec![super::rules::KeyAt {
            on: None,
            at: progress * 100.0,
        }]),
        body: super::rules::Body::ready(block),
    }))
}
/// What a list of the styles says of the `i`th animation.
fn nth(vm: &mut Vm, k: Key, name: &str, i: usize) -> String {
    let all = cascade::named(vm, k, name);
    let all = list(&all);
    all.get(i % all.len().max(1)).map_or("", |t| *t).to_string()
}
/// The keyframes of the animation that is the `i`th an element names.
pub(super) fn steps_of(vm: &mut Vm, k: Key, name: &str, i: usize) -> Vec<Step> {
    let Some(rule) = matching::frames(vm, k, name) else {
        return Vec::new();
    };
    let What::Keyframes { rules, .. } = &rule.what else {
        return Vec::new();
    };
    let way = nth(vm, k, "animation-timing-function", i);
    let joins = nth(vm, k, "animation-composition", i);
    let mut out = Vec::new();
    for rule in rules.borrow().iter() {
        let What::Keyframe { keys, body } = &rule.what else {
            continue;
        };
        let body = body.get();
        let own = |name: &str| {
            let p = props::id(name);
            let d = body.list.iter().rfind(|d| d.name == Name::Long(p))?;
            Some(d.val.shown().to_string())
        };
        let easing = own("animation-timing-function").unwrap_or(way.clone());
        let easing = Rc::new(Easing::read(&easing).unwrap_or(Easing::LINEAR));
        let joins = own("animation-composition").unwrap_or(joins.clone());
        for key in keys.borrow().iter() {
            out.push(Step {
                place: key.place(),
                at: key.at / 100.0,
                easing: easing.clone(),
                joins: Joins::read(&joins).unwrap_or(Joins::Replace),
                says: Source::Frame(rule.clone(), rule.stamp.get()),
            });
        }
    }
    out.sort_by(|a, b| a.at.total_cmp(&b.at));
    out
}
/// Between which two of its keyframes something is that is so far on its way,
/// and how far it has come from the one to the other. The first of them is at 0
/// and the last at 1, and `usual` is how it goes on from one that is not said.
pub(super) fn leg(
    all: &[(f64, Option<&Easing>)],
    (at, is_before): (f64, bool),
    usual: Option<&Easing>,
) -> (usize, usize, f64) {
    let last = all.len() - 1;
    if at < 0.0 && all.get(1).is_some_and(|s| s.0 == 0.0) {
        return (0, 0, 0.0);
    }
    if at >= 1.0 && last > 0 && all[last - 1].0 == 1.0 {
        return (last, last, 0.0);
    }
    let from = match all.iter().rposition(|s| s.0 <= at && s.0 < 1.0) {
        Some(i) => i,
        None => all.iter().rposition(|s| s.0 == 0.0).unwrap_or(0),
    };
    let to = (from + 1).min(last);
    let long = all[to].0 - all[from].0;
    let part = if long > 0.0 {
        (at - all[from].0) / long
    } else {
        1.0
    };
    let easing = all[from].1.or(usual.filter(|_| all[from].0 == 0.0));
    (from, to, easing.map_or(part, |e| e.at(part, is_before)))
}
/// What an effect makes of what is under it.
fn come_to(vm: &mut Vm, k: Key, p: &Name, names: &[Name], e: &Effect, under: &Rc<str>) -> Rc<str> {
    // `None` for what is under it, as it is where no keyframe says anything.
    type Place<'a> = (f64, Option<(&'a Step, Val)>);
    let mut all: Vec<Place> = Vec::new();
    for s in e.steps.iter() {
        let said = s.says.with(|b| {
            let d = b.list.iter().rfind(|d| names.contains(&d.name));
            d.map(|d| d.val.clone())
        });
        let Some(val) = said else { continue };
        // The last keyframe for a place is the one that counts, but at the
        // ends another one before it may be seen beyond them.
        all.push((s.at, Some((s, val))));
    }
    if all.first().is_none_or(|s| s.0 > 0.0) {
        all.insert(0, (0.0, None));
    }
    if all.last().is_none_or(|s| s.0 < 1.0) {
        all.push((1.0, None));
    }
    let places: Vec<_> = all
        .iter()
        .map(|s| (s.0, s.1.as_ref().map(|s| &*s.0.easing)))
        .collect();
    let (from, to, part) = leg(&places, (e.progress, e.is_before), e.usual.as_ref());
    // What is told as nothing may be a word, which a page can want mixed
    // and otherwise is nothing that lies on the way to a length.
    let keeps_words = matches!(p, Name::Long(p) if props::long(*p).name.starts_with("min-"));
    let last = all.last().and_then(|s| s.1.as_ref());
    let piled = last.filter(|_| e.rounds > 0).and_then(|(s, val)| {
        let last = cascade::as_if(vm, k, p, Some((val.clone(), s.says.clone())));
        times_over(vm, k, p, &last, e.rounds)
    });
    let mut value = |place: &Place| -> Rc<str> {
        let Some((s, val)) = &place.1 else {
            if keeps_words && &**under == "0px" {
                return cascade::to_go_by(vm, k, p).text;
            }
            return under.clone();
        };
        if keeps_words && matches!(val.shown(), "auto" | "initial" | "unset") {
            return "auto".into();
        }
        let mut own = cascade::as_if(vm, k, p, Some((val.clone(), s.says.clone())));
        if let Some(before) = &piled {
            own = between(vm, k, p, before, &own, Op::Accumulate).map_or(own, Into::into);
        }
        let op = match s.joins {
            Joins::Replace => return own,
            Joins::Add => Op::Add,
            Joins::Accumulate => Op::Accumulate,
        };
        match between(vm, k, p, under, &own, op) {
            Some(v) => v.into(),
            None => own,
        }
    };
    if from == to {
        return value(&all[from]);
    }
    let (a, b) = (value(&all[from]), value(&all[to]));
    mixed(vm, k, p, &a, &b, part)
}
/// So many times a value on top of itself. Twice as much is one step, or a long
/// row of rounds would take as many.
fn times_over(vm: &mut Vm, k: Key, p: &Name, v: &Rc<str>, mut n: u32) -> Option<Rc<str>> {
    let mut twice = v.clone();
    let mut out: Option<Rc<str>> = None;
    loop {
        if n & 1 == 1 {
            out = Some(match out {
                Some(so_far) => between(vm, k, p, &so_far, &twice, Op::Accumulate)?.into(),
                None => twice.clone(),
            });
        }
        n >>= 1;
        if n == 0 {
            return out;
        }
        twice = between(vm, k, p, &twice, &twice, Op::Accumulate)?.into();
    }
}
/// The longhand whose values are like those of a property. What the type of a
/// custom one takes says what is alike, and without one nothing is.
pub(super) fn kind(vm: &mut Vm, k: Key, p: &Name) -> Option<&'static str> {
    Some(match p {
        Name::Long(p) => props::long(*p).name,
        Name::Custom(n) => {
            let syntax = cascade::syntax_of(vm, k, n)?;
            match () {
                _ if syntax.trim() == "*" => return None,
                _ if syntax.contains("<transform-list>") => "transform",
                _ if syntax.contains("<transform-function>+") => "transform",
                _ if syntax.contains("<transform-function>") => "transform-function",
                _ => "--",
            }
        }
    })
}
/// Whether a custom property takes one function to move a box and a list of
/// them, too.
fn takes_either(vm: &mut Vm, k: Key, p: &Name) -> bool {
    let Name::Custom(n) = p else {
        return false;
    };
    cascade::syntax_of(vm, k, n).is_some_and(|s| {
        let has_list = s.contains("<transform-list>");
        has_list && s.split('|').any(|x| x.trim() == "<transform-function>")
    })
}
/// Whether a page wants words for sizes mixed with lengths. What moves in the
/// element has no say in this.
fn mixes_words(vm: &mut Vm, k: Key) -> bool {
    let asks = Name::Long(props::id("interpolate-size"));
    &*cascade::as_if(vm, k, &asks, None) == "allow-keywords"
}
/// What lies between two values of a property.
pub(super) fn between(vm: &mut Vm, k: Key, p: &Name, a: &str, b: &str, op: Op) -> Option<String> {
    let name = kind(vm, k, p)?;
    if name == "transform" && takes_either(vm, k, p) {
        // One function alone is not a list of one there.
        let is_one = |t: &str| super::decl::words(t).len() == 1;
        if is_one(a) != is_one(b) {
            return None;
        }
    }
    if sized::may_be(name) && sized::is_for(a, b, || mixes_words(vm, k)) {
        return sized::both(a, b, op);
    }
    if name == "outline-color" && [a, b].contains(&"auto") {
        // This is the color of the letters, which is not said.
        let letters = cascade::named(vm, k, "color");
        let known = |t| if t == "auto" { &*letters } else { t };
        return both(name, known(a), known(b), op);
    }
    both(name, a, b, op)
}
/// The names that may have something to say of a property.
fn all_names(vm: &mut Vm, k: Key, p: &Name) -> Vec<Name> {
    match p {
        Name::Long(p) => cascade::same_side(vm, k, *p),
        custom => vec![custom.clone()],
    }
}
pub(super) fn mixed(vm: &mut Vm, k: Key, p: &Name, a: &Rc<str>, b: &Rc<str>, part: f64) -> Rc<str> {
    match between(vm, k, p, a, b, Op::Mix(part)) {
        Some(v) => v.into(),
        None if part < 0.5 => a.clone(),
        None => b.clone(),
    }
}
/// A value as a computed one is written, and within what the property takes.
fn finished(vm: &mut Vm, k: Key, p: &Name, v: &Rc<str>) -> Rc<str> {
    let p = match p {
        Name::Long(p) => *p,
        Name::Custom(n) => return cascade::custom_written(vm, k, n, v),
    };
    match props::long(p).name {
        "transform" => super::matrix::of(v).map_or(v.clone(), Into::into),
        "font-weight" => match super::value::single(v) {
            Some((n, _)) => super::value::number(n.clamp(1.0, 1000.0)).into(),
            None => v.clone(),
        },
        "display" | "overlay" | "color" | "math-depth" | "line-height" => v.clone(),
        // It cannot be less than nothing, and nothing means the usual size.
        "zoom" => match super::value::single(v) {
            Some((n, _)) if n <= 0.0 => "1".into(),
            _ => v.clone(),
        },
        "font-size" if v.starts_with('-') => "0px".into(),
        "font-size" => v.clone(),
        _ => cascade::written(vm, k, p, v),
    }
}

/// Whether changes since somebody last looked take time. This is to be asked
/// before the page is laid out, which has them forgotten unless somebody waits.
pub fn heed(vm: &mut Vm) {
    let unseen = motion::unseen(page(vm));
    if unseen
        .into_iter()
        .any(|n| !cascade::that_take_time(vm, n).is_empty())
    {
        motion::listened(vm, "transition");
    }
}
/// A script reads the styles of an element, so the movements it has are to be
/// known from here on.
pub fn asked(vm: &mut Vm, k: Key) {
    heed(vm);
    // Whoever looks at something that takes time to change will look again.
    if cascade::that_take_time(vm, k.0).contains(&k) {
        motion::listened(vm, "transition");
    }
    motion::look(vm);
    if &*cascade::named(vm, k, "animation-name") != "none" {
        motion::listened(vm, "animation");
        if !motions(vm).animations.contains_key(&k) {
            motion::follow(vm, true);
        }
    }
    asked_around(vm, k);
    crate::driven::catch_up(vm);
}
/// What an element has from further out moves as that does, and so does what
/// goes by the size of a letter there. A script asks for one value after the
/// other, so what is around is looked at once.
fn asked_around(vm: &mut Vm, k: Key) {
    let Some(top) = cascade::above(vm, k) else {
        return;
    };
    let now = (top.0, page(vm).dom.version, page(vm).states);
    if motions(vm).around == Some(now) {
        return;
    }
    let root = page(vm).dom.root(k.0);
    let is_any = matching::rules_of(vm, root)
        .iter()
        .any(|r| !r.frames.is_empty());
    let mut at = Some(top).filter(|_| is_any);
    while let Some(u) = at {
        if &*cascade::named(vm, u, "animation-name") != "none" {
            motion::listened(vm, "animation");
            if !motions(vm).animations.contains_key(&u) {
                motion::follow(vm, true);
                break;
            }
        }
        at = cascade::above(vm, u);
    }
    motions(vm).around = Some(now);
}
/// Whether there is any movement in the page that [`now`] could tell of.
pub fn is_any(vm: &mut Vm) -> bool {
    let p = page(vm);
    motion::is_any(p) || crate::animation::is_any(p)
}
