//! Movement that is seen, for a screen that can show it.
//!
//! What an element is at in a frame is worked out from the keyframes and the
//! transitions it has, and laid over its rules as one block. The layout and the
//! painter know nothing of it: to them the element has another style each time.
//! What is out of view keeps the look it had until somebody can see it.

use super::*;
use crate::animation;
use crate::css::between::{self, Op};
use crate::css::cascade::Mode;
use crate::css::compute;
use crate::css::decl::{Decl, Holds};
use crate::css::easing::Easing;
use crate::css::matching::Source;
use crate::css::moving::{self, Joins, Step};
use crate::css::objects::SharedBlock;
use std::cell::RefCell;

/// Elements whose changes may take time that are watched at once.
const WATCHED: usize = 3000;
/// How far out of view something still moves, in pixels.
const AROUND: f64 = 100.0;
/// After so many milliseconds it is seen whether what rests is in view.
const REST: f64 = 200.0;

/// One property on its way from one value to another.
struct Passing {
    p: Name,
    /// The longhand whose values are like these: see [`moving::kind`].
    kind: Option<&'static str>,
    from: Rc<str>,
    to: Rc<str>,
    /// Without the delay.
    began: f64,
    long: f64,
    easing: Easing,
    /// Where it would be on the way back, and which part of the whole way it
    /// goes: one that turns around half way needs half the time.
    back: Rc<str>,
    share: f64,
}
impl Passing {
    fn part(&self, now: f64) -> f64 {
        match self.long > 0.0 {
            true => self
                .easing
                .at(((now - self.began) / self.long).clamp(0.0, 1.0), false),
            false => 1.0,
        }
    }
    fn is_over(&self, now: f64) -> bool {
        now >= self.began + self.long
    }
    fn at(&self, now: f64) -> Rc<str> {
        if now < self.began {
            return self.from.clone();
        }
        if self.is_over(now) {
            return self.to.clone();
        }
        let part = self.part(now);
        let kind = self.kind;
        match kind.and_then(|k| between::both(k, &self.from, &self.to, Op::Mix(part))) {
            Some(v) => within(&self.p, v.into()),
            None if part < 0.5 => self.from.clone(),
            None => self.to.clone(),
        }
    }
    /// Whether this one is at the same place at any time.
    fn goes_with(&self, o: &Passing) -> bool {
        let same = |a: &Rc<str>, b: &Rc<str>| Rc::ptr_eq(a, b) || a == b;
        (&self.p, self.kind, self.began, self.long) == (&o.p, o.kind, o.began, o.long)
            && same(&self.from, &o.from)
            && same(&self.to, &o.to)
            && self.easing == o.easing
    }
}
/// Rows of a list often begin together to become the same thing, and what lies
/// between is worked out for one of them. Only the last few are looked through,
/// as those that go together come one after another.
#[derive(Default)]
struct Together<'a>(Vec<(&'a Passing, Rc<str>)>);
impl<'a> Together<'a> {
    fn at(&mut self, o: &'a Passing, now: f64) -> Rc<str> {
        let known = self.0.iter().rev().take(8).find(|k| k.0.goes_with(o));
        if let Some((_, value)) = known {
            return value.clone();
        }
        let value = o.at(now);
        self.0.push((o, value.clone()));
        value
    }
}
/// A value within what the property takes, as some movements swing beyond it.
fn within(p: &Name, v: Rc<str>) -> Rc<str> {
    match p {
        Name::Long(p) => compute::within(*p, &v).into(),
        Name::Custom(_) => v,
    }
}
/// What an element was at when somebody looked last.
struct Seen {
    held: Rc<cascade::Done>,
    values: Values,
}
/// One keyframe with what it says, as this element has it.
struct Stop {
    at: f64,
    easing: Rc<Easing>,
    joins: Joins,
    says: Vec<(Name, Rc<str>)>,
}
/// Keyframes in the order they come.
pub struct Stops(Vec<Stop>);
/// What keyframes are worked out from.
type Made = (usize, (u64, u32, u32), u64, [u128; 2], [Rc<str>; 2]);

/// Blocks to lay over an element or a part of it, and whether transitions made
/// them.
type Shown = Vec<(u16, SharedBlock, bool)>;
/// What takes time by the rules, the custom properties and the way letters go.
/// The rules are held, so that others do not come to their place.
type Ways = QuickMap<(usize, [u128; 2], Mode), (Rc<dyn Any>, Rc<Vec<Way>>)>;
#[derive(Default)]
pub(super) struct Moving {
    watched: QuickMap<Key, Option<Seen>>,
    /// Those of them nobody has looked at yet.
    new: Vec<Key>,
    passing: QuickMap<Key, Vec<Passing>>,
    shown: QuickMap<NodeId, Shown>,
    stops: QuickMap<Key, Vec<(Rc<str>, Made, Rc<Stops>)>>,
    ways: ((u64, u32, u32), Ways),
    /// The state of the page that changes were looked for in last.
    compared: Option<(u64, u64, (u64, u32, u32))>,
    /// Something in view is on its way.
    is_active: bool,
    is_resting: bool,
    /// The state of the page when it was painted last, moved on with each frame
    /// that made nothing but the layers of these other ones.
    painted: Option<(u64, u64, (u64, u32, u32))>,
    since: Vec<Key>,
}
impl Moving {
    pub fn freed(&mut self, gone: &dyn Fn(NodeId) -> bool) {
        self.watched.retain(|k, _| !gone(k.0));
        self.new.retain(|k| !gone(k.0));
        self.passing.retain(|k, _| !gone(k.0));
        self.shown.retain(|n, _| !gone(*n));
        self.stops.retain(|k, _| !gone(k.0));
    }
}
fn all(vm: &mut Vm) -> &mut Moving {
    &mut motions(vm).moving
}

/// Whether this page shows movement at all.
pub fn is_on(p: &Page) -> bool {
    cfg!(feature = "movement") && p.options.moves
}
/// Whether something in view is on its way.
pub fn is_moving(p: &Page) -> bool {
    is_on(p) && p.part_ref::<Motions>().is_some_and(|m| m.moving.is_active)
}
pub(super) fn is_waiting(p: &Page) -> bool {
    p.part_ref::<Motions>()
        .is_some_and(|m| m.moving.is_active || m.seen != p.dom.version)
}
pub(super) fn shown(p: &Page, n: NodeId) -> Shown {
    let all = p.part_ref::<Motions>().and_then(|m| m.moving.shown.get(&n));
    all.cloned().unwrap_or_default()
}
/// An element has rules that make changes take time.
pub fn met(vm: &mut Vm, k: Key) {
    let m = all(vm);
    if m.watched.len() < WATCHED && !m.watched.contains_key(&k) {
        m.watched.insert(k, None);
        m.new.push(k);
    }
}

/// The page has been put together as it is now.
#[cfg(feature = "movement")]
pub fn painted(vm: &mut Vm) {
    let now = state(vm);
    let m = all(vm);
    m.painted = Some(now);
    m.since.clear();
}
/// What has moved since then, if that is all that is different.
#[cfg(feature = "movement")]
pub fn only_layers(vm: &mut Vm) -> Option<Vec<Key>> {
    let now = state(vm);
    let m = all(vm);
    (m.painted == Some(now) && !m.since.is_empty()).then(|| m.since.clone())
}
/// Whether something is laid over the rules of an element or a part of it.
#[cfg(feature = "movement")]
pub fn is_moved(p: &Page, k: Key) -> bool {
    let shown = p
        .part_ref::<Motions>()
        .and_then(|m| m.moving.shown.get(&k.0));
    shown.is_some_and(|all| all.iter().any(|s| s.0 == k.1))
}
/// Whether two blocks for one element differ in nothing but how the whole of it
/// is moved and faded.
fn differ_in_layers(a: &[Decl], b: &[Decl]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|(a, b)| {
            a == b
                || a.name == b.name
                    && matches!(&a.name, Name::Long(p) if ids(|i| i.layers.contains(p)))
        })
}

// ---- Transitions ----

fn state(vm: &mut Vm) -> (u64, u64, (u64, u32, u32)) {
    let p = page(vm);
    (p.dom.version, p.states, cascade::sheets_now(vm))
}
/// Finds what changed since the last time and has it begin to move.
pub(super) fn look(vm: &mut Vm) {
    if motions(vm).is_looking || all(vm).watched.is_empty() {
        return;
    }
    let now = Some(state(vm));
    if all(vm).compared == now {
        return;
    }
    motions(vm).is_looking = true;
    // What was begun has to be finished, or half of the changes would be lost.
    let over = page(vm).over.take();
    let has_begun = compare(vm);
    page(vm).over = over;
    if has_begun {
        sample(vm);
    }
    all(vm).compared = Some(state(vm));
    motions(vm).is_looking = false;
}
/// Keeps what those are at that were met since, so that a change right after
/// this has something to begin from.
pub fn remember(vm: &mut Vm) {
    if !is_on(page(vm)) || motions(vm).is_looking || all(vm).new.is_empty() {
        return;
    }
    motions(vm).is_looking = true;
    let over = page(vm).over.take();
    let mut began = false;
    for k in std::mem::take(&mut all(vm).new) {
        if all(vm).watched.get(&k).is_some_and(Option::is_none) && has_box(vm, k) {
            let (slow, seen) = see(vm, k);
            began |= first_look(vm, k, &slow, &seen);
            all(vm).watched.insert(k, Some(seen));
        }
    }
    page(vm).over = over;
    if began {
        sample(vm);
    }
    motions(vm).is_looking = false;
}
/// Both layout and a script reading styles can see a new box first.
fn first_look(vm: &mut Vm, k: Key, slow: &[Way], seen: &Seen) -> bool {
    if slow.is_empty() || !matching::has_starting(vm) {
        return false;
    }
    let Some(was) = starting_values(vm, k, slow, &seen.values) else {
        return false;
    };
    let now = page(vm).time();
    let mut began = false;
    for ((way, (_, from)), (_, to)) in slow.iter().zip(was).zip(&seen.values) {
        if from.text != to.text && !(from.by_letters && to.by_letters) {
            pass(vm, k, way.clone(), from, to.clone(), now);
            began = true;
        }
    }
    began
}
/// What takes time to change on an element. Many are ruled by the same, and most
/// stay so when something else about them changes.
fn ways_of(vm: &mut Vm, k: Key) -> Rc<Vec<Way>> {
    let Some((group, marks)) = cascade::ruled_by(vm, k) else {
        return Rc::new(ways(vm, k));
    };
    let mode = cascade::base(vm, k).mode;
    let by = (Rc::as_ptr(&group).cast::<()>() as usize, marks, mode);
    let sheets = cascade::sheets_now(vm);
    let known = &mut all(vm).ways;
    if known.0 != sheets || known.1.len() >= WATCHED {
        *known = (sheets, QuickMap::default());
    }
    if let Some((_, ways)) = known.1.get(&by) {
        return ways.clone();
    }
    let ways = Rc::new(ways(vm, k));
    all(vm).ways.1.insert(by, (group, ways.clone()));
    ways
}
/// Takes a snapshot of the properties that can change over time.
fn see(vm: &mut Vm, k: Key) -> (Rc<Vec<Way>>, Seen) {
    let slow = ways_of(vm, k);
    let values: Values = slow
        .iter()
        .map(|s| (s.0.clone(), cascade::to_go_by(vm, k, &s.0)))
        .collect();
    let held = cascade::held(vm, k);
    (slow, Seen { held, values })
}
/// Look at the same refreshed styles together, before sorting. Keep a
/// detached element on the watch list for when it comes back. Its first
/// disappearance must still cancel any transitions, even script-driven ones.
fn changed(p: &Page) -> Vec<Key> {
    let Some(m) = p.part_ref::<Motions>() else {
        return Vec::new();
    };
    let styles = p.part_ref::<cascade::Styles>();
    let steered = m.transitions.values().any(|u| u.is_steered);
    let mut keys = Vec::new();
    for (&k, seen) in &m.moving.watched {
        if let Some(seen) = seen {
            if styles
                .and_then(|s| s.done_of(k))
                .is_some_and(|d| Rc::ptr_eq(&seen.held, d))
            {
                continue;
            }
        } else if !p.dom.node(k.0).connected && !steered && !m.moving.passing.contains_key(&k) {
            continue;
        }
        keys.push(k);
    }
    keys
}
fn compare(vm: &mut Vm) -> bool {
    matching::fresh(vm);
    let mut keys = changed(page(vm));
    keys.sort_unstable();
    let mut has_begun = false;
    let now = page(vm).time();
    for k in keys {
        if !has_box(vm, k) {
            all(vm).watched.insert(k, None);
            has_begun |= stop(vm, k, |_| true);
            continue;
        }
        let (slow, seen) = see(vm, k);
        has_begun |= stop(vm, k, |p| slow.iter().all(|s| s.0 != *p));
        let was = all(vm).watched.get_mut(&k).and_then(Option::take);
        if let Some(was) = was {
            for (i, (s, (p, to))) in slow.iter().zip(&seen.values).enumerate() {
                // The property lists usually have the same order.
                let old = was
                    .values
                    .get(i)
                    .filter(|v| &v.0 == p)
                    .or_else(|| was.values.iter().find(|v| &v.0 == p))
                    .map(|v| &v.1);
                // Nothing was said of it before.
                let unsaid_value;
                let old = match old {
                    Some(old) => old,
                    None => {
                        unsaid_value = Going {
                            text: unsaid(vm, k, p),
                            by_letters: false,
                            is_told: false,
                        };
                        &unsaid_value
                    }
                };
                if old.text != to.text && !(to.by_letters && old.by_letters) {
                    pass(vm, k, s.clone(), old.clone(), to.clone(), now);
                    has_begun = true;
                }
            }
        } else {
            has_begun |= first_look(vm, k, &slow, &seen);
        }
        all(vm).watched.insert(k, Some(seen));
    }
    has_begun
}
fn unsaid(vm: &mut Vm, k: Key, p: &Name) -> Rc<str> {
    let word = Val::Text("unset".into());
    let says = shared(vec![Decl {
        name: p.clone(),
        val: word.clone(),
        important: false,
    }]);
    cascade::as_if(vm, k, p, Some((word, Source::Inline(says))))
}
/// Ends the transitions of some properties at once.
fn stop(vm: &mut Vm, k: Key, is_it: impl Fn(&Name) -> bool) -> bool {
    // Those that a script steers are not among the others here.
    let known = motions(vm).transitions.iter();
    let steered = known.filter(|(x, u)| x.0 == k && u.is_steered);
    let mut gone: Vec<Name> = steered.map(|(x, _)| x.1.clone()).filter(&is_it).collect();
    if let Some(mut own) = all(vm).passing.remove(&k) {
        gone.extend(own.iter().map(|o| o.p.clone()).filter(&is_it));
        own.retain(|o| !is_it(&o.p));
        if !own.is_empty() {
            all(vm).passing.insert(k, own);
        }
    }
    for p in &gone {
        if let Some(u) = motions(vm).transitions.remove(&(k, p.clone())) {
            call_off(vm, k, u, "transitioncancel");
        }
    }
    !gone.is_empty()
}
/// A script has taken a transition into its own hands, and says from now on
/// where it is.
pub fn hand_over(vm: &mut Vm, k: Key, p: &Name) {
    if let Some(own) = all(vm).passing.get_mut(&k) {
        own.retain(|o| o.p != *p);
    }
}
/// Has one property go from what it was to what it is to be.
fn pass(vm: &mut Vm, k: Key, way: Way, was: Going, to: Going, now: f64) {
    let (p, delay, long, flips) = way;
    let own = all(vm).passing.entry(k).or_default();
    let old = own.iter().position(|o| o.p == p).map(|i| own.remove(i));
    let from = old.as_ref().map_or(was.text, |o| o.at(now));
    let going = |text: &Rc<str>, is_told| Going {
        text: text.clone(),
        by_letters: false,
        is_told,
    };
    let (told, to) = ([was.is_told, to.is_told], to.text);
    let (mut long, mut delay, mut share, mut back) = (long, delay, 1.0, from.clone());
    if let Some(o) = old.filter(|o| *o.back == *to) {
        share = (o.part(now) * o.share + 1.0 - o.share).abs().min(1.0);
        long *= share;
        delay = if delay < 0.0 { delay * share } else { delay };
        back = o.to;
    }
    let of = (p.clone(), delay, long, flips);
    if from == to || !start(vm, k, &of, &going(&from, told[0]), &going(&to, told[1])) {
        if let Some(u) = motions(vm).transitions.remove(&(k, p)) {
            call_off(vm, k, u, "transitioncancel");
        }
        return;
    }
    let easing = crate::css::followed::easing_of(vm, k, &p);
    let easing = Easing::read(&easing).unwrap_or(Easing::LINEAR);
    let kind = moving::kind(vm, k, &p);
    all(vm).passing.entry(k).or_default().push(Passing {
        p,
        kind,
        from,
        to,
        began: now + delay,
        long,
        easing,
        back,
        share,
    });
}
// ---- Keyframes ----

impl Stops {
    /// The keyframes as an element has them.
    pub fn of(vm: &mut Vm, k: Key, steps: &[Step]) -> Stops {
        let mut all = Vec::new();
        for s in steps {
            let own = s.says.with(|b| {
                let own = b.list.iter().filter(|d| !d.important);
                let own = own.map(|d| (d.name.clone(), d.val.clone()));
                own.collect::<Vec<(Name, Val)>>()
            });
            let mut says: Vec<(Name, Rc<str>)> = Vec::new();
            for (name, val) in own {
                let name = match name {
                    // These say how it moves, and do not move themselves.
                    Name::Long(p) if props::long(p).name.starts_with("animation-") => continue,
                    Name::Long(p) => Name::Long(crate::css::style::physical_of(vm, k, p)),
                    name => name,
                };
                let v = cascade::as_if(vm, k, &name, Some((val, s.says.clone())));
                says.retain(|s| s.0 != name);
                says.push((name, v));
            }
            all.push(Stop {
                at: s.at,
                easing: s.easing.clone(),
                joins: s.joins,
                says,
            });
        }
        Stops(all)
    }
    /// What an element is at after this part of the way, `out` being what others
    /// have made of it before.
    pub fn at(&self, vm: &mut Vm, k: Key, t: (f64, bool), out: &mut Vec<Decl>) {
        let mut names: Vec<&Name> = Vec::new();
        for s in self.0.iter().flat_map(|s| &s.says) {
            if !names.contains(&&s.0) {
                names.push(&s.0);
            }
        }
        let usual = self.0.first().map(|s| &*s.easing);
        for name in names {
            let own = self.0.iter().filter_map(|s| {
                let v = s.says.iter().find(|v| v.0 == *name)?;
                Some((s.at, Some((s, &v.1))))
            });
            let mut own: Vec<(f64, Option<(&Stop, &Rc<str>)>)> = own.collect();
            if own.first().is_none_or(|s| s.0 > 0.0) {
                own.insert(0, (0.0, None));
            }
            if own.last().is_none_or(|s| s.0 < 1.0) {
                own.push((1.0, None));
            }
            let places: Vec<_> = own
                .iter()
                .map(|s| (s.0, s.1.map(|s| &*s.0.easing)))
                .collect();
            let (from, to, part) = moving::leg(&places, t, usual);
            let was = out.iter().position(|d| d.name == *name);
            let was = was.map(|i| out.remove(i).val.shown().into());
            let mut under: Option<Rc<str>> = was;
            let mut value = |vm: &mut Vm, i: usize| {
                let own = own[i].1;
                if let Some((_, v)) = own.filter(|s| s.0.joins == Joins::Replace) {
                    return v.clone();
                }
                let under = under.get_or_insert_with(|| cascade::apart(vm, k, name));
                let Some((s, v)) = own else {
                    return under.clone();
                };
                let op = match s.joins {
                    Joins::Accumulate => Op::Accumulate,
                    _ => Op::Add,
                };
                let both = moving::between(vm, k, name, under, v, op);
                both.map_or(v.clone(), Into::into)
            };
            let a = value(vm, from);
            let v = match from == to {
                true => a,
                false => {
                    let b = value(vm, to);
                    moving::mixed(vm, k, name, &a, &b, part)
                }
            };
            let v = within(name, v);
            if v.is_empty() && matches!(name, Name::Custom(_)) {
                continue;
            }
            out.push(Decl {
                name: name.clone(),
                val: Val::Text(v),
                important: false,
            });
        }
    }
}
/// The keyframes of an animation as an element has them.
fn stops_of(vm: &mut Vm, k: Key, a: &Animation) -> Option<Rc<Stops>> {
    let rule = matching::frames(vm, k, &a.name)?;
    let ways = ["animation-timing-function", "animation-composition"];
    let made = (
        Rc::as_ptr(&rule) as usize,
        cascade::sheets_now(vm),
        cascade::em(vm, k).to_bits(),
        cascade::marks(vm, k),
        ways.map(|name| cascade::named(vm, k, name)),
    );
    let known = all(vm).stops.entry(k).or_default();
    if let Some(i) = known.iter().position(|s| *s.0 == *a.name) {
        if known[i].1 == made {
            return Some(known[i].2.clone());
        }
        known.remove(i);
    }
    let named = cascade::named(vm, k, "animation-name");
    let is_it = |n: &&str| n.trim_matches(['"', '\'']) == a.name;
    let i = list(&named).iter().position(is_it).unwrap_or(0);
    let steps = moving::steps_of(vm, k, &a.name, i);
    let stops = Rc::new(Stops::of(vm, k, &steps));
    let known = all(vm).stops.entry(k).or_default();
    known.push(((&*a.name).into(), made, stops.clone()));
    Some(stops)
}
/// Which part of its way an animation is at so long after it began, `None`
/// where nothing is to be seen of it, and whether that is about to change.
fn part_of(a: &Animation, since: f64) -> (Option<(f64, bool)>, bool) {
    let time = moving::whole_steps(since + a.delay);
    let at = moving::times(a).progress(time, false);
    (at, since >= 0.0 && since < a.length())
}
// ---- Frames ----

pub(super) fn in_frame(vm: &mut Vm) {
    let m = motions(vm);
    m.heard = m.heard.map(|h| h.or(Some(0.0)));
    if crate::boxes::giving_way(vm, matching::fresh).is_none() {
        page(vm).tasks.draw();
        return;
    }
    look(vm);
    let is_there = crate::layout::is_there(page(vm));
    if is_there && crate::boxes::giving_way(vm, crate::layout::refresh).is_none() {
        page(vm).tasks.draw();
        return;
    }
    if motions(vm).seen != page(vm).dom.version {
        follow(vm, true);
    }
    sample(vm);
}
/// Whether anybody would see an element move.
fn is_near(vm: &mut Vm, n: NodeId) -> bool {
    let p = page(vm);
    let Some(b) = crate::layout::element(p, n).map(|b| b.border) else {
        return cascade::is_shown(vm, n);
    };
    let view = crate::layout::viewport(p);
    b.x < view.width + AROUND
        && b.y < view.height + AROUND
        && b.x + b.width > -AROUND
        && b.y + b.height > -AROUND
}
/// Lays over each element what it is at now.
pub fn sample(vm: &mut Vm) {
    let now = page(vm).time();
    let mut next: Laid = Laid::default();
    let (mut is_active, mut has_far) = (false, false);

    let mut keys: Vec<Key> = motions(vm).animations.keys().copied().collect();
    keys.sort_unstable();
    for k in keys {
        let own = motions(vm).animations.get(&k);
        // One that a script has taken into its own hands is among its own, and
        // those that go by scrolling are seen to in [`crate::driven`].
        let is_driven = |u: &Under| u.by.as_ref().is_some_and(|a| a.is_driven());
        let own = own.into_iter().flatten();
        let own = own.filter(|u| !u.is_steered && !is_driven(u));
        let own = own.filter_map(|u| {
            let a = u.by.clone()?;
            Some((a, u.held.unwrap_or(now - u.began), u.held.is_some()))
        });
        let own: Vec<(Animation, f64, bool)> = own.collect();
        let runs = |o: &(Animation, f64, bool)| !o.2 && part_of(&o.0, o.1).1;
        if own.iter().any(runs) {
            if is_near(vm, k.0) {
                is_active = true;
            } else {
                has_far = true;
                if let Some(old) = laid(page(vm), k, false) {
                    next.insert((k, false), old);
                    continue;
                }
            }
        }
        let mut out = Vec::new();
        for (a, since, _) in own {
            let Some(part) = part_of(&a, since).0 else {
                continue;
            };
            if let Some(stops) = stops_of(vm, k, &a) {
                stops.at(vm, k, part, &mut out);
            }
        }
        if !out.is_empty() {
            next.insert((k, false), out);
        }
    }

    // What scripts have begun comes after what the rules say.
    for (k, stops, part, runs) in animation::at_now(vm) {
        if runs {
            if is_near(vm, k.0) {
                is_active = true;
            } else {
                has_far = true;
                if let Some(old) = laid(page(vm), k, false) {
                    next.insert((k, false), old);
                    continue;
                }
            }
        }
        let out = next.entry((k, false)).or_default();
        stops.at(vm, k, part, out);
    }

    let passing = &mut all(vm).passing;
    passing.retain(|_, own| {
        own.retain(|o| !o.is_over(now));
        !own.is_empty()
    });
    let mut keys: Vec<Key> = passing.keys().copied().collect();
    keys.sort_unstable();
    let mut together = Together::default();
    for k in keys {
        let own = &passing[&k];
        is_active |= own.iter().any(|o| now >= o.began);
        let out = own.iter().map(|o| Decl {
            name: o.p.clone(),
            val: Val::Text(together.at(o, now)),
            important: true,
        });
        next.insert((k, true), out.collect());
    }

    lay(vm, next);
    let m = all(vm);
    m.is_active = is_active;
    if has_far && !m.is_resting {
        m.is_resting = true;
        let again = |vm: &mut Vm, _: Value| {
            all(vm).is_resting = false;
            page(vm).tasks.draw();
            Ok(())
        };
        crate::task::after(vm, REST, again, Value::UNDEFINED);
    }
}
fn laid(p: &Page, k: Key, passing: bool) -> Option<Vec<Decl>> {
    let all = p.part_ref::<Motions>()?.moving.shown.get(&k.0)?;
    let own = all.iter().find(|s| s.0 == k.1 && s.2 == passing)?;
    Some(own.1.borrow().list.clone())
}
fn shared(list: Vec<Decl>) -> SharedBlock {
    let holds = Holds::Keyframe;
    Rc::new(RefCell::new(Block { list, holds }))
}
/// What is laid over which element, and whether by a transition.
type Laid = QuickMap<(Key, bool), Vec<Decl>>;
/// Puts new blocks in the place of the old ones.
fn lay(vm: &mut Vm, mut next: Laid) {
    let mut stirred: Vec<NodeId> = Vec::new();
    let was = state(vm);
    // Those of which only the layer is another one, as long as that is all.
    let mut layers = Some(Vec::new());
    let shown = &mut all(vm).shown;
    shown.retain(|n, own| {
        own.retain_mut(|(which, block, passing)| {
            let Some(list) = next.remove(&((*n, *which), *passing)) else {
                stirred.push(*n);
                layers = None;
                return false;
            };
            if block.borrow().list != list {
                if !differ_in_layers(&block.borrow().list, &list) {
                    layers = None;
                }
                if let Some(l) = &mut layers {
                    l.push((*n, *which));
                }
                // Another block, as rules that are the same are taken to say
                // the same.
                *block = shared(list);
                stirred.push(*n);
            }
            true
        });
        !own.is_empty()
    });
    for (((n, which), passing), list) in next {
        layers = None;
        let own = shown.entry(n).or_default();
        own.push((which, shared(list), passing));
        own.sort_by_key(|s| (s.0, s.2));
        stirred.push(n);
    }
    stirred.sort_unstable();
    stirred.dedup();
    if !stirred.is_empty() {
        match layers {
            Some(_) => crate::boxes::moved(page(vm), &stirred, was),
            None => crate::boxes::restyled(page(vm), &stirred),
        }
        let now = state(vm);
        let m = all(vm);
        match layers.filter(|_| m.painted == Some(was)) {
            Some(own) => {
                m.painted = Some(now);
                m.since.extend(own);
                m.since.sort_unstable();
                m.since.dedup();
            }
            None => m.painted = None,
        }
    }
}

#[cfg(all(test, feature = "movement"))]
mod tests {
    use crate::live::{LivePage, Options};
    use crate::net::Offline;
    use std::rc::Rc;
    use std::time::Duration;

    /// A page whose clock runs only when it is told to.
    fn page(html: &str) -> LivePage {
        let options = Options {
            fonts: Some(Rc::new(kobo_flow::Average)),
            frame: Duration::from_millis(5),
            moves: true,
            ..Options::default()
        };
        let mut p = LivePage::new("https://example.org/", options, Box::new(Offline::new()));
        p.read(html);
        p.end();
        p.run(Duration::from_millis(40));
        p
    }
    fn said(p: &mut LivePage, code: &str) -> String {
        p.eval(code).expect("the page answers")
    }
    fn number(p: &mut LivePage, code: &str) -> f64 {
        said(p, code).parse().expect("a number")
    }
    const WIDTH: &str = "document.getElementById('a').getBoundingClientRect().width";

    #[test]
    fn a_generated_box_appears_from_its_starting_style() {
        let mut p = page(
            "<style>#a::before { content: ''; background-color: white;
                transition: background-color 1s steps(2, start) }
             @starting-style { #a::before { background-color: black } }
             </style><div id=a></div>",
        );
        let color = "getComputedStyle(a, '::before').backgroundColor";
        assert_eq!(said(&mut p, color), "rgb(128, 128, 128)");
        p.run(Duration::from_millis(1200));
        assert_eq!(said(&mut p, color), "rgb(255, 255, 255)");
        said(&mut p, "a.hidden=true; a.offsetWidth");
        p.run(Duration::from_millis(40));
        said(&mut p, "a.hidden=false; a.offsetWidth");
        p.run(Duration::from_millis(40));
        assert_eq!(said(&mut p, color), "rgb(128, 128, 128)");
    }

    #[test]
    fn a_generated_box_moves_between_padding_values() {
        let mut p = page(
            "<style>#a::before { content: 'x'; padding-left: 0; transition: padding-left 1s linear }
             #a.on::before { padding-left: 100px }</style><div id=a></div>",
        );
        let left = "parseFloat(getComputedStyle(a, '::before').paddingLeft)";
        assert_eq!(number(&mut p, left), 0.);
        said(&mut p, "a.className='on'; a.offsetWidth");
        p.run(Duration::from_millis(500));
        let halfway = number(&mut p, left);
        assert!((40.0..60.0).contains(&halfway), "{halfway}");
        p.run(Duration::from_millis(600));
        assert_eq!(number(&mut p, left), 100.);
    }

    #[test]
    fn a_change_that_takes_time_is_seen_on_its_way_and_ends_where_it_should() {
        let mut p = page(
            "<style>#a { width: 100px; height: 9px; transition: width 400ms linear }
             #a.on { width: 500px }</style><div id=a></div>",
        );
        said(
            &mut p,
            "var log = []; a.ontransitionend = e => log.push(e.propertyName, a.offsetWidth);
             a.className = 'on'; 0",
        );
        // Nothing has moved at the moment it begins.
        assert!(number(&mut p, WIDTH) < 140.0);
        p.run(Duration::from_millis(200));
        let half = number(&mut p, WIDTH);
        assert!((200.0..460.0).contains(&half), "{half}");
        p.run(Duration::from_millis(400));
        assert_eq!(number(&mut p, WIDTH), 500.0);
        assert_eq!(said(&mut p, "log.join()"), "width,500");
    }
    #[test]
    fn one_that_turns_around_goes_back_from_where_it_is() {
        let mut p = page(
            "<style>#a { width: 100px; transition: width 1s linear }
             #a.on { width: 500px }</style><div id=a></div>",
        );
        said(&mut p, "a.className = 'on'; 0");
        p.run(Duration::from_millis(200));
        let there = number(&mut p, WIDTH);
        said(&mut p, "a.className = ''; 0");
        p.run(Duration::from_millis(30));
        let back = number(&mut p, WIDTH);
        assert!(back <= there && back > 100.0, "{there} {back}");
        // The way back is as long as the way there was, not the whole second.
        p.run(Duration::from_millis(450));
        assert_eq!(number(&mut p, WIDTH), 100.0);
    }
    #[test]
    fn a_change_right_after_the_first_look_at_an_element_moves_too() {
        let mut p =
            page("<style>i { opacity: 0; transition: opacity 1s } .on { opacity: 1 }</style>");
        let now = said(
            &mut p,
            "var i = document.body.appendChild(document.createElement('i'));
             var o = () => +getComputedStyle(i).opacity, first = o();
             i.className = 'on'; first + ' ' + (o() < 0.2)",
        );
        assert_eq!(now, "0 true");
        // Without anybody looking there is nothing to begin from.
        let now = said(
            &mut p,
            "i = document.body.appendChild(document.createElement('i')); i.className = 'on'; o()",
        );
        assert_eq!(now, "1");
    }
    #[test]
    fn transitions_survive_unrelated_changes_and_restart_after_reconnection() {
        let mut p = page(
            "<style>i { opacity: 0; transition: opacity 1s linear, color 1s }
             .on { opacity: 1; transition-property: color, opacity }</style>
             <i id=a></i><i id=b></i><div id=c></div>",
        );
        assert_eq!(
            said(
                &mut p,
                "var opacity = el => +getComputedStyle(el).opacity;
            var saved = a; opacity(a) + opacity(b)"
            ),
            "0"
        );
        said(
            &mut p,
            "saved.remove(); c.offsetWidth; c.textContent = 'x'; c.offsetWidth",
        );
        assert_eq!(
            said(
                &mut p,
                "saved.className = 'on'; document.body.append(saved); opacity(saved)"
            ),
            "1"
        );
        said(
            &mut p,
            "saved.className = ''; b.className = 'on'; c.textContent = 'y'; c.offsetWidth",
        );
        p.run(Duration::from_millis(200));
        assert_eq!(
            said(
                &mut p,
                "opacity(saved) > 0 && opacity(saved) < 1 && opacity(b) > 0 && opacity(b) < 1"
            ),
            "true"
        );
    }
    #[test]
    fn keyframes_are_gone_through_and_what_is_after_them_is_as_the_rules_say() {
        let mut p = page(
            "<style>@keyframes k { from { width: 0px } 50% { width: 300px } }
             @keyframes in { from { opacity: 0 } }
             #a { width: 100px; animation: k 600ms linear }
             #b { animation: in 200ms 200ms both }
             #c { width: 50px; animation: k 1s linear infinite paused }
             #d::before { content: 'x'; animation: in 9s steps(2, start) }</style>
             <div id=a></div><div id=b></div><div id=c></div><div id=d></div>",
        );
        let early = number(&mut p, WIDTH);
        assert!(early < 90.0, "{early}");
        assert_eq!(
            said(&mut p, "getComputedStyle(b).opacity + c.offsetWidth"),
            "00"
        );
        assert_eq!(
            said(&mut p, "getComputedStyle(d, '::before').opacity"),
            "0.5"
        );
        p.run(Duration::from_millis(200));
        assert!(number(&mut p, WIDTH) > early);
        p.run(Duration::from_millis(600));
        assert_eq!(number(&mut p, WIDTH), 100.0);
        assert_eq!(said(&mut p, "getComputedStyle(b).opacity"), "1");
        // One that was held begins now.
        said(&mut p, "c.style.animationPlayState = 'running'; 0");
        p.run(Duration::from_millis(150));
        let there = number(&mut p, "c.offsetWidth");
        assert!((20.0..300.0).contains(&there), "{there}");
    }
    #[test]
    fn what_a_script_moves_goes_through_its_keyframes() {
        let mut p = page("<div id=a style='width: 100px'></div>");
        said(
            &mut p,
            "var m = a.animate([{ width: '100px' }, { width: '500px' }], { duration: 400 }); 0",
        );
        p.run(Duration::from_millis(200));
        let half = number(&mut p, WIDTH);
        assert!((160.0..460.0).contains(&half), "{half}");
        said(&mut p, "m.pause(); m.currentTime = 100; 0");
        assert_eq!(number(&mut p, WIDTH), 200.0);
        said(&mut p, "m.finish(); 0");
        assert_eq!(number(&mut p, WIDTH), 100.0);
    }
    #[test]
    fn what_a_script_moves_where_nobody_sees_it_leaves_the_page_as_it_is() {
        let mut p = page(
            "<div style='height: 5000px'></div><div id=a>a</div>
             <div style='display: none'><p id=b></p></div>
             <script>for (const e of [a, b])
                 e.animate([{ opacity: 0 }, { opacity: 1 }], { duration: 400, iterations: 1/0 })
             </script>",
        );
        p.run(Duration::from_millis(300));
        let before = p.page().dom.version;
        p.run(Duration::from_millis(700));
        assert_eq!(p.page().dom.version, before);
        assert!(!p.is_moving());
    }
    #[test]
    fn a_movement_of_the_styles_is_seen_where_a_script_puts_it() {
        let mut p = page(
            "<style>@keyframes k { from { width: 0px } to { width: 400px } }
             #a { width: 50px; animation: k 400ms linear infinite }
             #b { width: 100px; transition: width 400ms linear } #b.on { width: 500px }
             #c::before { content: ''; display: block; width: 7px; animation: k 9s linear }
             </style><div id=a></div><div id=b></div><div id=c></div>",
        );
        let first = |p: &mut _, id: &str| {
            said(
                p,
                &format!("var m = {id}.getAnimations({{ subtree: true }})[0]; m.pause(); 0"),
            );
        };
        first(&mut p, "a");
        said(&mut p, "m.currentTime = 100; 0");
        assert_eq!(number(&mut p, WIDTH), 100.0);
        p.run(Duration::from_millis(60));
        assert_eq!(number(&mut p, WIDTH), 100.0);
        said(&mut p, "m.cancel(); 0");
        assert_eq!(number(&mut p, WIDTH), 50.0);
        // It goes on from there, and slowly.
        said(
            &mut p,
            "m.play(); m.playbackRate = 0.01; m.currentTime = 200; 0",
        );
        let there = number(&mut p, WIDTH);
        assert!((199.0..210.0).contains(&there), "{there}");

        said(&mut p, "b.className = 'on'; b.offsetWidth");
        first(&mut p, "b");
        said(&mut p, "m.currentTime = 300; 0");
        assert_eq!(number(&mut p, "b.offsetWidth"), 400.0);
        said(&mut p, "m.finish(); 0");
        assert_eq!(number(&mut p, "b.offsetWidth"), 500.0);

        first(&mut p, "c");
        said(&mut p, "m.currentTime = 4500; 0");
        let part = "parseFloat(getComputedStyle(c, '::before').width)";
        assert_eq!(number(&mut p, part), 200.0);
    }
    #[test]
    fn what_is_important_moves_like_all_else_and_the_page_comes_to_rest() {
        let mut p = page(
            "<style>#a { width: 100px !important; transition: width 100ms }
             #a.on { width: 200px !important }</style><div id=a></div>",
        );
        said(&mut p, "a.className = 'on'; 0");
        assert!(number(&mut p, WIDTH) < 150.0);
        let status = p.run(Duration::from_millis(500));
        assert_eq!(number(&mut p, WIDTH), 200.0);
        assert_eq!(format!("{status:?}"), "Idle");
    }
    #[test]
    fn a_rule_that_begins_to_hold_while_an_element_moves_is_followed() {
        let mut p = page(
            "<style>@keyframes k { from { width: 0px } to { width: 400px } }
             #a { animation: k 400ms linear infinite; height: 9px }
             #a.on { height: 30px }</style><div id=a></div>",
        );
        let high = |p: &mut _| number(p, "a.offsetHeight");
        p.run(Duration::from_millis(100));
        assert_eq!(high(&mut p), 9.0);
        // It is both on its way and another one in the same moment.
        said(&mut p, "a.className = 'on'; 0");
        p.run(Duration::from_millis(100));
        assert_eq!(high(&mut p), 30.0);
        said(&mut p, "a.className = ''; 0");
        p.run(Duration::from_millis(100));
        assert_eq!(high(&mut p), 9.0);
    }
    #[test]
    fn rules_that_ask_a_container_on_its_way_change_with_its_size() {
        let mut p = page(
            "<style>#a { container-type: inline-size; width: 100px; transition: width 200ms linear }
             #a.on { width: 500px }
             @keyframes k { from { opacity: 0 } }
             #b { height: 5px; animation: k 100ms infinite }
             @container (min-width: 300px) { #b { height: 50px } }</style>
             <div id=a><div id=b></div></div>",
        );
        let high = |p: &mut _| number(p, "b.offsetHeight");
        p.run(Duration::from_millis(50));
        assert_eq!(high(&mut p), 5.0);
        said(&mut p, "a.className = 'on'; 0");
        assert_eq!(high(&mut p), 5.0);
        p.run(Duration::from_millis(500));
        assert_eq!((number(&mut p, WIDTH), high(&mut p)), (500.0, 50.0));
    }
}
