//! Transitions and animations of style sheets.
//!
//! Electronic ink shows no movement, so whatever moves is painted as it is in
//! the end, at once: an animation that keeps its last keyframe has it from the
//! start, and a transition is at its new value. Scripts go on when they hear
//! that a movement is over, so its events come at the times and in the order
//! they would have with the movement.
//!
//! A program with a screen that shows movement has it seen: see [`moving`].

pub(super) mod moving;

#[cfg(feature = "movement")]
pub use moving::{is_moved, only_layers, painted};
pub use moving::{is_moving, is_on, met, remember, sample, Stops};

use super::cascade::{self, Key};
use super::decl::{Block, Name, Val};
use super::followed;
use super::matching;
use super::objects::SharedBlock;
use super::props::{self, Prop};
use super::rules::{has_starting, Rule, What};
use crate::event::{dispatch, trusted, Target, BUBBLES};
use crate::kinds::{ANIMATION_EVENT, TRANSITION_EVENT};
use crate::page::{moment, page, Page, Part};
use kobo_dom::token::Token;
use kobo_dom::tree::Attribute;
use kobo_dom::{local_name, ns, Attributes, Change, NodeId};
use kobo_js::shape::{QuickMap, QuickSet};
use kobo_js::{Marker, Obj, Res, Value, Vm};
use std::any::Any;
use std::collections::HashMap;
use std::rc::Rc;

pub use super::followed::{is_steered, meet, steered, Steer};

fn longs(names: &[&str]) -> Vec<u16> {
    names.iter().map(|n| props::id(n)).collect()
}
/// The numbers of the longhands this file asks for again and again.
struct Ids {
    name: u16,
    animation: Vec<u16>,
    transition: Vec<u16>,
    opacity: u16,
    visibility: u16,
    /// Those that move or fade a box as a whole.
    layers: Vec<u16>,
}
fn ids<R>(f: impl FnOnce(&Ids) -> R) -> R {
    thread_local! {
        static IDS: Ids = Ids {
            name: props::id("animation-name"),
            animation: longs(&[
                "animation-delay",
                "animation-duration",
                "animation-iteration-count",
                "animation-direction",
                "animation-fill-mode",
                "animation-play-state",
                "animation-timeline",
                "animation-range-start",
                "animation-range-end",
            ]),
            transition: longs(&[
                "transition-property",
                "transition-duration",
                "transition-delay",
                "transition-behavior",
            ]),
            opacity: props::id("opacity"),
            visibility: props::id("visibility"),
            layers: longs(&["transform", "translate", "rotate", "scale", "opacity"]),
        };
    }
    IDS.with(f)
}

/// Whether declarations name an animation.
pub fn names_one(b: &Block) -> bool {
    ids(|i| {
        let is_it = |v: &Val| !matches!(v, Val::Text(t) if &**t == "none");
        let mut all = b.list.iter();
        all.any(|d| d.name == Name::Long(i.name) && is_it(&d.val))
    })
}
/// Whether custom properties have a say in which animations there are.
pub fn goes_by_others(b: &Block) -> bool {
    ids(|i| {
        let is_one = |p: u16| p == i.name || i.animation.contains(&p);
        let mut all = b.list.iter();
        all.any(|d| {
            let known = matches!(d.val, Val::Text(_));
            !known && matches!(d.name, Name::Long(p) if is_one(p))
        })
    })
}
/// The custom properties that have a say in what the animations of an element
/// with these declarations come to: see [`find_ends`] for what is looked at.
/// `None` where that cannot be told from the declarations alone.
pub fn goes_by(b: &Block, out: &mut Vec<Rc<str>>) -> Option<()> {
    for d in &b.list {
        let text = match (&d.name, &d.val) {
            (Name::Long(p), Val::Var(t) | Val::Pending(_, t)) if counts(*p) => t,
            _ => continue,
        };
        for n in super::fill::names(text)? {
            if !out.contains(&n) {
                out.push(n);
            }
        }
    }
    Some(())
}
/// Whether declarations say something of what [`find_ends`] looks at.
pub fn has_a_say(b: &Block) -> bool {
    let mut all = b.list.iter();
    all.any(|d| matches!(d.name, Name::Long(p) if counts(p)))
}
fn counts(p: u16) -> bool {
    ids(|i| p == i.name || i.animation.contains(&p) || p == i.opacity || p == i.visibility)
}
/// Whether declarations give a timeline a name, or say who may use one.
pub fn names_timeline(b: &Block) -> bool {
    thread_local! {
        static ALL: Vec<u16> = longs(&["scroll-timeline-name", "view-timeline-name", "timeline-scope"]);
    }
    ALL.with(|all| {
        let is_it = |d: &super::decl::Decl| matches!(d.name, Name::Long(p) if all.contains(&p));
        b.list.iter().any(is_it)
    })
}
/// Whether declarations make changes take time.
pub fn takes_time(b: &Block) -> bool {
    ids(|i| {
        let is_none = |t: &str| t.split(',').all(|t| t.trim() == "0s");
        let is_it = |v: &Val| !matches!(v, Val::Text(t) if is_none(t));
        let mut all = b.list.iter();
        let [_, length, delay, _] = i.transition[..] else {
            return false;
        };
        all.any(|d| matches!(d.name, Name::Long(p) if p == length || p == delay) && is_it(&d.val))
    })
}

// ---- What animations come to ----

#[derive(Clone, PartialEq, Debug)]
pub(super) struct Animation {
    pub name: String,
    /// In milliseconds.
    pub delay: f64,
    pub duration: f64,
    pub count: f64,
    pub direction: String,
    /// It has its first keyframe before it begins, its last one when it is over.
    pub fills: [bool; 2],
    pub is_paused: bool,
    /// It is as long as its timeline.
    pub is_auto: bool,
    pub timeline: String,
    /// Where on that it begins and ends.
    pub range: [String; 2],
}
impl Animation {
    /// Whether it goes by something else than the clock.
    pub fn is_driven(&self) -> bool {
        self.timeline != "auto"
    }
    /// How far it is at the end, in hundredths, with the way it goes heeded.
    fn end(&self) -> f64 {
        let part = self.count.fract();
        let whole = if part == 0.0 && self.count > 0.0 {
            100.0
        } else {
            part * 100.0
        };
        self.turned(self.count.ceil() - 1.0, whole)
    }
    fn turned(&self, round: f64, at: f64) -> f64 {
        let is_odd = round.max(0.0) % 2.0 == 1.0;
        let back = match &*self.direction {
            "reverse" => true,
            "alternate" => is_odd,
            "alternate-reverse" => !is_odd,
            _ => false,
        };
        if back {
            100.0 - at
        } else {
            at
        }
    }
    /// Whether another one has its events at the same times.
    fn keeps_time_of(&self, o: &Animation) -> bool {
        (self.delay, self.duration, self.count) == (o.delay, o.duration, o.count)
    }
    /// The round it is in so long after its beginning, counted from 0.
    fn round(&self, since: f64) -> f64 {
        match self.duration > 0.0 {
            true => (since / self.duration).floor().clamp(0.0, self.count),
            false => 0.0,
        }
    }
    /// How long it is under way, its delay not counted.
    pub fn length(&self) -> f64 {
        match self.duration > 0.0 {
            true => self.duration * self.count,
            false => 0.0,
        }
    }
}
pub(super) fn list(text: &str) -> Vec<&str> {
    // None of the values has a comma of its own but in a function.
    let (mut out, mut depth, mut from) = (Vec::new(), 0, 0);
    for (i, c) in text.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            ',' if depth == 0 => {
                out.push(text[from..i].trim());
                from = i + 1;
            }
            _ => {}
        }
    }
    out.push(text[from..].trim());
    out
}
fn time(text: &str) -> f64 {
    let of = |unit: &str| text.strip_suffix(unit)?.trim().parse::<f64>().ok();
    match of("ms").or_else(|| of("s").map(|s| s * 1e3)) {
        Some(t) => t,
        None => {
            let toks = super::value::tokens(text);
            let sum = super::value::Calc::read(&mut super::value::Cur::new(&toks), None);
            match sum {
                Some((super::value::Calc::Num(n, "s"), _)) => n * 1e3,
                Some((super::value::Calc::Num(n, "ms"), _)) => n,
                _ => 0.0,
            }
        }
    }
}
/// The name that a word or a string of a style stands for.
pub(super) fn called(name: &str) -> String {
    if !name.contains(['"', '\'', '\\']) {
        return name.into();
    }
    match super::value::tokens(name).into_iter().next().map(|t| t.t) {
        Some(Token::Ident(s) | Token::Str(s)) => s.to_string(),
        _ => name.into(),
    }
}
/// The animations of an element as `text` has the longhands.
fn read(names: &str, mut text: impl FnMut(u16) -> Rc<str>) -> Vec<Animation> {
    let names = list(names);
    if names.iter().all(|n| *n == "none") {
        return Vec::new();
    }
    let all: Vec<Rc<str>> = ids(|i| i.animation.clone())
        .into_iter()
        .map(&mut text)
        .collect();
    let all: Vec<Vec<&str>> = all.iter().map(|t| list(t)).collect();
    let mut out = Vec::new();
    for (i, name) in names.iter().enumerate().filter(|n| *n.1 != "none") {
        let of = |k: usize| all[k][i % all[k].len()];
        let fill = of(4);
        out.push(Animation {
            name: called(name),
            delay: time(of(0)),
            duration: time(of(1)).max(0.0),
            count: match of(2) {
                "infinite" => f64::INFINITY,
                n => n.parse().unwrap_or(1.0),
            },
            direction: of(3).into(),
            fills: [
                matches!(fill, "backwards" | "both"),
                matches!(fill, "forwards" | "both"),
            ],
            is_paused: of(5) == "paused",
            is_auto: of(1) == "auto",
            timeline: of(6).into(),
            range: [of(7).into(), of(8).into()],
        });
    }
    out
}

/// The keyframes an element looks like while it has its animations. This is
/// asked while its rules are gathered, so it may only look at those.
pub(super) fn ends(vm: &mut Vm, k: Key) -> Vec<Rc<Rule>> {
    let name = ids(|i| i.name);
    if cascade::plain(vm, k, name).is_none() {
        return Vec::new();
    }
    // One that is under way lies over the rules by itself.
    if is_on(page(vm)) && motions(vm).animations.contains_key(&k) {
        note(vm, k);
        return Vec::new();
    }
    // Lists that are still to come are shown as hundreds of boxes that move all
    // the same way, and are looked at again whenever something is put in.
    let is_shared = !motions(vm).off.iter().any(|x| x.0 == k);
    let key = is_shared.then(|| cascade::looks_of(vm, k)).flatten();
    if let Some(known) = key.as_ref().and_then(|key| motions(vm).ends.get(&key.0)) {
        let rules = known.rules.clone();
        note(vm, k);
        return rules;
    }
    let (rules, moves) = find_ends(vm, k);
    if let Some((key, group)) = key.filter(|_| moves) {
        let all = &mut motions(vm).ends;
        if all.len() >= ENDS {
            all.clear();
        }
        let known = Ends {
            _group: group,
            rules: rules.clone(),
        };
        all.insert(key, known);
    }
    rules
}
/// Sheets came or went. What is remembered holds rules, and with them all that
/// was made of the sheets they are from.
pub(super) fn forget_ends(vm: &mut Vm) {
    motions(vm).ends.clear();
}
/// The same without what is remembered, and whether there are animations.
fn find_ends(vm: &mut Vm, k: Key) -> (Vec<Rc<Rule>>, bool) {
    let (name, opacity, visibility) = ids(|i| (i.name, i.opacity, i.visibility));
    let Some(names) = cascade::plain(vm, k, name) else {
        return (Vec::new(), false);
    };
    let mut is_from_above = false;
    let all = read(&names, |p| {
        cascade::plain(vm, k, p).unwrap_or_else(|| {
            // It may be told to go by what is around it.
            let given = cascade::given(vm, k, p);
            is_from_above |= *given != *props::long(p).initial;
            given
        })
    });
    if all.is_empty() {
        return (Vec::new(), false);
    }
    note(vm, k);
    let mut out = Vec::new();
    let mut is_own = is_from_above;
    for a in all {
        if followed::is_off(vm, k, &a.name) {
            continue;
        }
        let Some(rule) = matching::frames(vm, k, &a.name) else {
            continue;
        };
        let What::Keyframes { rules, .. } = &rule.what else {
            continue;
        };
        let frames = rules.borrow().clone();
        let at = if a.is_driven() {
            crate::driven::wanted(vm);
            if a.timeline == "none" || page(vm).options.glides {
                // It is seen where it is: see [`crate::driven`].
                continue;
            }
            // One that goes with scrolling shows the most when it is in view.
            clearest(&frames)
        } else if is_on(page(vm)) {
            // Until its first frame it is where it begins.
            (a.delay <= 0.0 || a.fills[0]).then(|| a.turned(0.0, 0.0))
        } else if a.is_paused || is_slow(&a) {
            if let Some(rule) = super::moving::held(vm, k, &a, &names) {
                is_own = true;
                out.push(rule);
                continue;
            }
            super::moving::times(&a)
                .progress(0.0, false)
                .map(|p| p.0 * 100.0)
        } else if a.count.is_finite() {
            a.fills[1].then(|| a.end())
        } else {
            // What goes on for ever is still, unless that means that nobody
            // ever sees it.
            let is = |v: Option<Rc<str>>, words: [&str; 2]| v.is_some_and(|v| words.contains(&&*v));
            let hides = is(cascade::plain(vm, k, opacity), ["0", "0%"])
                || is(cascade::plain(vm, k, visibility), ["hidden", "collapse"]);
            let seen = hides.then(|| clearest(&frames)).flatten();
            seen.or_else(|| is_one_look(&frames).then_some(100.0))
        };
        let Some(at) = at else { continue };
        for f in frames.iter() {
            if keys(f).any(|k| (k - at).abs() < 0.01) {
                out.push(f.clone());
            }
        }
    }
    // What lies between two keyframes goes by the size of its own letters.
    (out, !is_own)
}
/// Something that takes longer than this is not waited for: nobody would see the
/// page as it is on the way, so that is what is painted and not the end.
const SLOW: f64 = 60_000.0;
/// Whether an animation has been under way from the start and will be for long.
fn is_slow(a: &Animation) -> bool {
    a.count.is_finite() && a.delay <= 0.0 && a.delay + a.length() > SLOW
}
/// Whether all keyframes, with one at each end, say the very same, so that
/// what goes on for ever looks like that all the time.
fn is_one_look(frames: &[Rc<Rule>]) -> bool {
    let has = |at: f64| frames.iter().any(|f| keys(f).any(|k| k == at));
    let bodies: Vec<_> = frames.iter().filter_map(|f| f.what.body()).collect();
    let Some((first, rest)) = bodies.split_first() else {
        return false;
    };
    let first = first.get();
    has(0.0) && has(100.0) && rest.iter().all(|b| b.get().list == first.list)
}
fn keys(frame: &Rule) -> impl Iterator<Item = f64> {
    let all = match &frame.what {
        What::Keyframe { keys, .. } => keys.borrow().clone(),
        _ => Vec::new(),
    };
    // Where the others are only shows while something is scrolled.
    all.into_iter().filter(|k| k.on.is_none()).map(|k| k.at)
}
/// Where the most is to be seen, unless it is the same everywhere. Of places
/// that are alike the last one counts.
fn clearest(frames: &[Rc<Rule>]) -> Option<f64> {
    let (opacity, visibility) = ids(|i| (i.opacity, i.visibility));
    let mut best: Option<(f64, f64)> = None;
    let mut differs = false;
    for f in frames.iter() {
        let Some(body) = f.what.body() else { continue };
        let b = body.get();
        let text = |p: u16| {
            let mut all = b.list.iter().rev();
            let d = all.find(|d| d.name == Name::Long(p))?;
            Some(d.val.shown().to_string())
        };
        let seen = match text(opacity) {
            Some(t) => match t.strip_suffix('%') {
                Some(t) => t.parse::<f64>().unwrap_or(100.0) / 100.0,
                None => t.parse().unwrap_or(1.0),
            },
            None if text(visibility).is_some_and(|v| v != "visible") => 0.0,
            None => 1.0,
        };
        for at in keys(f) {
            match best {
                Some(b) if b.1 != seen => {
                    differs = true;
                    if seen > b.1 {
                        best = Some((at, seen));
                    }
                }
                Some(b) if at < b.0 => {}
                _ => best = Some((at, seen)),
            }
        }
    }
    best.filter(|_| differs).map(|b| b.0)
}

/// What lies over the rules of an element and of its parts: which part, the
/// declarations, and whether they are what transitions are at.
pub fn laid_over(p: &Page, n: NodeId) -> Vec<(u16, SharedBlock, bool)> {
    if is_on(p) {
        return moving::shown(p, n);
    }
    let own = crate::animation::shown(p, n);
    own.map(|b| (0, b, false)).into_iter().collect()
}

// ---- Telling scripts ----

/// One event that is still to come.
pub(super) struct Coming {
    pub target: Key,
    pub kind: &'static str,
    /// The property or the name of the animation.
    pub name: Rc<str>,
    /// Seconds.
    elapsed: f64,
    /// What a script has of a movement that is gone by then.
    object: Option<Obj>,
}
/// One movement a script may hear of, with its timers.
#[derive(Clone)]
pub(super) struct Under {
    pub name: Rc<str>,
    pub timers: Vec<u32>,
    pub began: f64,
    /// How long after that the style held it, if it does.
    pub held: Option<f64>,
    /// What it went by when its events were planned.
    pub by: Option<Animation>,
    /// The values that a transition goes from and to.
    pub between: Option<[Rc<str>; 2]>,
    /// See [`Going::is_told`].
    pub is_told: bool,
    /// The way it goes there, as it was said when it began.
    pub easing: Option<Rc<str>>,
    /// The state of the page it began in. Several do so at once.
    pub batch: u64,
    /// What a script has of it, once one has asked.
    pub object: Option<Obj>,
    /// A script has held it, sent it elsewhere or put an end to it.
    pub is_steered: bool,
    /// Whether its beginning and its end are still to be told, while it is
    /// held.
    pub owes: [bool; 2],
    /// The round that scripts know it to be in.
    pub round: f64,
}
impl Under {
    /// Whether its end is still to come, for one that leaves before that.
    fn is_on(&self, p: &Page) -> bool {
        self.held.is_some() && self.owes[1] || self.timers.iter().any(|id| p.tasks.is_set(*id))
    }
    /// When it would have begun without its delay, and without being held.
    pub fn start(&self, a: &Animation, now: f64) -> f64 {
        self.held.map_or(self.began, |held| now - held) - a.delay
    }
}
/// What an element had before a script changed it.
struct Before {
    of: NodeId,
    was: Past,
}
enum Past {
    Attrs(Attributes),
    /// A box that is ticked or not. Menus without scripts hang on one, and
    /// scripts put them away once they have moved out.
    Ticked(bool),
    /// As what it lay over the page.
    Raised(crate::popover::Raised),
}
impl Past {
    /// Has an element be as it was, and keeps what it is.
    fn swap(&mut self, p: &mut Page, n: NodeId) {
        match self {
            Past::Attrs(all) => p.dom.swap_attrs(n, all),
            Past::Ticked(on) => crate::forms::swap_tick(p, n, on),
            Past::Raised(was) => crate::popover::swap_raised(p, n, was),
        }
    }
}
#[derive(Default)]
pub(super) struct Motions {
    /// Since when somebody wants to hear of animations, of transitions.
    heard: [Option<f64>; 2],
    /// Elements with animations whose styles were asked for, and when first.
    met: QuickMap<Key, f64>,
    pub animations: QuickMap<Key, Vec<Under>>,
    /// What these were found with. As long as that is the same, so are they.
    found_with: QuickMap<Key, FoundWith>,
    ends: HashMap<cascade::Looks, Ends>,
    pub transitions: HashMap<(Key, Name), Under>,
    /// Animations that a script has put an end to while a style names them.
    pub off: Vec<(Key, Rc<str>)>,
    before: Vec<Before>,
    /// What came into a document since anybody looked, as far as it is few.
    fresh: Vec<NodeId>,
    /// Somebody has looked at the page, or it has been shown, since all of it
    /// was there.
    was_seen: bool,
    /// What was looked at before that, where something may have to come into
    /// view from somewhere.
    early: QuickSet<NodeId>,
    pub coming: HashMap<u32, Coming>,
    next: u32,
    /// The tree these were looked for in.
    seen: u64,
    /// Around which element nothing else moves that has not been met, and in
    /// which state of the page.
    pub around: Option<(NodeId, u64, u64)>,
    /// The state of the page those that had some were compared in last.
    looked: Option<(u64, u64, (u64, u32, u32))>,
    is_looking: bool,
    moving: moving::Moving,
}
impl Part for Motions {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        let all = self.animations.values().flatten();
        for o in all
            .chain(self.transitions.values())
            .filter_map(|u| u.object)
            .chain(self.coming.values().filter_map(|c| c.object))
        {
            m.object(o);
        }
    }
    fn freed(&mut self, gone: &dyn Fn(NodeId) -> bool) {
        self.off.retain(|x| !gone(x.0 .0));
        self.early.retain(|n| !gone(*n));
        self.met.retain(|k, _| !gone(k.0));
        self.animations.retain(|k, _| !gone(k.0));
        self.found_with.retain(|k, _| !gone(k.0));
        self.ends.retain(|k, _| !gone(k.2));
        self.transitions.retain(|k, _| !gone(k.0 .0));
        self.moving.freed(gone);
        self.before.retain(|b| !gone(b.of));
        self.fresh.retain(|n| !gone(*n));
        self.coming.retain(|_, c| !gone(c.target.0));
    }
}
impl Motions {
    /// Whether one more state is kept, unless there is one already.
    fn has_room(&self, known: impl Fn(&Before) -> bool) -> bool {
        let most = if self.heard[1].is_some() { MANY } else { FEW };
        self.before.len() < most && !self.before.iter().any(known)
    }
}
/// So many answers of [`ends`] are remembered.
const ENDS: usize = 256;
struct Ends {
    /// The place of the rules is in the key, and while they are held no other
    /// ones get it.
    _group: Rc<dyn Any>,
    rules: Vec<Rc<Rule>>,
}
struct FoundWith {
    /// The values, `None` for one that was not shown.
    values: Option<Rc<cascade::Done>>,
    sheets: (u64, u32, u32),
    /// The rules and the marks of the custom properties, where animations go by
    /// nothing else. Values are others after any change further out, and these
    /// hardly ever.
    rules: Option<(Rc<dyn Any>, [u128; 2])>,
}
pub(super) fn motions(vm: &mut Vm) -> &mut Motions {
    page(vm).part::<Motions>()
}
/// A page that nobody listens in keeps the changes to so many elements, in
/// case somebody begins to right after.
const FEW: usize = 32;
const MANY: usize = 256;
/// So many pieces that came into the page are told from what was there. After
/// more than that the next change of one may take its time.
const FRESH: usize = 32;
/// How many elements below a changed one are looked at.
const WITHIN: usize = 400;
/// And how many of a page that nobody has seen yet.
const FIRST: usize = 4000;
/// And how many beside it.
const BESIDE: usize = 8;

fn note(vm: &mut Vm, k: Key) {
    if !can_have_box(vm, k) {
        return;
    }
    let now = moment(vm);
    motions(vm).met.entry(k).or_insert(now);
}
/// Whether something of an element can be in the page at all. Styles can be
/// asked for of any part, but those of a transition between two views, say,
/// are parts of the page as a whole and only there while it goes on. A rule for
/// them is about every element otherwise, and each would be heard to move.
fn can_have_box(vm: &mut Vm, k: Key) -> bool {
    if super::views::is_piece(page(vm), k) {
        return true;
    }
    cascade::pseudo_name(vm, k.1).is_none_or(|p| match &*p.name {
        "details-content" => page(vm).dom.is_html(k.0, &local_name!("details")),
        "before" | "after" | "marker" | "backdrop" => true,
        _ => false,
    })
}
/// Whether it is in the page now.
fn has_box(vm: &mut Vm, k: Key) -> bool {
    if !page(vm).dom.node(k.0).connected || !cascade::is_shown(vm, k.0) {
        return false;
    }
    let Some(part) = cascade::pseudo_name(vm, k.1) else {
        return true;
    };
    let is_there = match &*part.name {
        // The slot itself stays in the page even when it hides its children.
        // Unlike generated text, its existence is independent of content.
        "details-content" => page(vm).dom.is_html(k.0, &local_name!("details")),
        "backdrop" => crate::popover::in_top_layer(page(vm), k.0),
        "marker" => cascade::named(vm, (k.0, 0), "display").contains("list-item"),
        _ if part.is_of_views() => super::views::is_on(vm, k),
        _ => !matches!(&*cascade::named(vm, k, "content"), "none" | "normal"),
    };
    if !is_there {
        return false;
    }
    if &*cascade::named(vm, k, "display") != "none" {
        return true;
    }
    // One that takes itself away in the end is there until then.
    if &*cascade::named(vm, k, "animation-name") == "none" {
        return false;
    }
    let display = Name::Long(props::id("display"));
    &*cascade::as_if(vm, k, &display, None) != "none"
}
/// Somebody listens for events of this kind.
pub fn listened(vm: &mut Vm, kind: &str) {
    let kind = kind.strip_prefix("webkit").unwrap_or(kind);
    let begins = |w: &str| {
        kind.get(..w.len())
            .is_some_and(|k| k.eq_ignore_ascii_case(w))
    };
    let which = match (begins("animation"), begins("transition")) {
        (true, _) => 0,
        (_, true) => 1,
        _ => return,
    };
    let now = moment(vm);
    let m = motions(vm);
    if m.heard[which].is_some() {
        return;
    }
    m.heard[which] = Some(now);
    page(vm).tasks.draw();
}
/// The elements that have other attributes than when somebody last looked.
pub(super) fn unseen(p: &Page) -> Vec<NodeId> {
    let m = p.part_ref::<Motions>().filter(|m| m.heard[1].is_none());
    m.map_or(Vec::new(), |m| m.before.iter().map(|b| b.of).collect())
}
/// Whether any movement of a style sheet is known.
pub(super) fn is_any(p: &Page) -> bool {
    p.part_ref::<Motions>()
        .is_some_and(|m| !m.animations.is_empty() || !m.transitions.is_empty())
}
/// Whether frames have to come though nobody asked for one.
pub fn is_waiting(p: &Page) -> bool {
    if is_on(p) {
        return moving::is_waiting(p);
    }
    p.part_ref::<Motions>().is_some_and(|m| {
        m.heard[1].is_some() && !m.before.is_empty()
            || m.heard[0].is_some() && m.seen != p.dom.version
    })
}
/// Keeps what an element had, as a change says it.
pub fn changed(vm: &mut Vm, c: &Change) -> Res<()> {
    match c {
        Change::Connected(top) => {
            let m = motions(vm);
            let most = if has_starting() { MANY } else { FRESH };
            if m.fresh.len() < most {
                m.fresh.push(*top);
            }
        }
        Change::Disconnected(top, _) => leave_with(vm, *top),
        _ => {}
    }
    let Change::Attribute {
        target,
        name,
        ns,
        old,
        ..
    } = c
    else {
        return Ok(());
    };
    if !ns.is_empty() || &**name == "id" {
        return Ok(());
    }
    let p = page(vm);
    if is_on(p) {
        return Ok(());
    }
    let known = |b: &Before| b.of == *target && matches!(b.was, Past::Attrs(_));
    if !p.part::<Motions>().has_room(known) {
        return Ok(());
    }
    let Some(e) = p
        .dom
        .element(*target)
        .filter(|_| p.dom.node(*target).connected)
    else {
        return Ok(());
    };
    let mut attrs = e.attrs.clone();
    match (attrs.place(&ns!(), name), old) {
        (Some(i), Some(old)) => *attrs.value_mut(i) = old.clone(),
        (Some(i), None) => {
            attrs.remove(i);
        }
        (None, Some(old)) => attrs.push(Attribute {
            name: kobo_dom::tree::plain_name(name.clone()),
            value: old.clone(),
            node: None,
        }),
        (None, None) => {}
    }
    p.part::<Motions>().before.push(Before {
        of: *target,
        was: Past::Attrs(attrs),
    });
    Ok(())
}
/// Nothing goes on moving that was taken out of the page, not even if it comes
/// back somewhere else at once.
fn leave_with(vm: &mut Vm, top: NodeId) {
    let Some(m) = page(vm).part_ref::<Motions>() else {
        return;
    };
    let mut changes: Vec<(Key, Name)> = m.transitions.keys().cloned().collect();
    let mut moved: Vec<Key> = m.animations.keys().copied().collect();
    if changes.is_empty() && moved.is_empty() {
        return;
    }
    let dom = &page(vm).dom;
    let is_in = |k: &Key| k.0 == top || dom.contains(top, k.0);
    changes.retain(|(k, _)| is_in(k));
    moved.retain(is_in);
    changes.sort_unstable();
    moved.sort_unstable();
    for k in changes {
        if let Some(u) = motions(vm).transitions.remove(&k) {
            call_off(vm, k.0, u, "transitioncancel");
        }
    }
    for k in moved {
        let m = motions(vm);
        m.found_with.remove(&k);
        for u in m.animations.remove(&k).unwrap_or_default() {
            let was_on = u.is_on(page(vm));
            followed::dropped(vm, k, u, was_on);
        }
    }
}
/// The page has been shown as it is, so nothing in it is new any more. It is
/// taken as shown before it hears that it is loaded.
pub fn shown(vm: &mut Vm) {
    // Where some of it has to come from somewhere, the next frame sees to that.
    if known(vm).is_some() && !matching::has_starting(vm) {
        see(vm);
    }
}
/// Keeps whether a box was ticked before it is another way.
pub fn ticked(p: &mut Page, n: NodeId, was: bool) {
    let is_there = p.dom.node(n).connected && !is_on(p);
    let m = p.part::<Motions>();
    if is_there && m.has_room(|b| b.of == n && matches!(b.was, Past::Ticked(_))) {
        let was = Past::Ticked(was);
        m.before.push(Before { of: n, was });
    }
}
/// Keeps whether something lay over the page before it opens or closes.
pub fn raised(p: &mut Page, n: NodeId) {
    let is_there = p.dom.node(n).connected;
    let was = Past::Raised(crate::popover::raised_as(p, n));
    let m = p.part::<Motions>();
    if is_there && m.has_room(|b| b.of == n && matches!(b.was, Past::Raised(_))) {
        m.before.push(Before { of: n, was });
    }
}
/// Whether something that was closed is still to lie over the page, as its
/// style has it take time to leave that place.
pub fn stays_over(p: &Page, n: NodeId) -> bool {
    p.part_ref::<Motions>().is_some_and(|m| {
        !m.transitions.is_empty() && {
            let name = Name::Long(props::id("overlay"));
            let under = m.transitions.get(&((n, 0), name));
            let between = under.and_then(|u| u.between.as_ref());
            between.is_some_and(|[from, to]| &**from == "auto" && &**to == "none")
        }
    })
}
/// What lies over the page is another now if it was `overlay` that began or
/// ceased to change.
fn tell_overlay(vm: &mut Vm, name: &str) {
    if name == "overlay" {
        let p = page(vm);
        p.states += 1;
        p.dom.version += 1;
    }
}

/// Nothing in the page is new any more, though more of it may be on its way.
fn see(vm: &mut Vm) {
    // Before anybody asked for a style no sheet has been read, and nobody can
    // have seen anything.
    let is_whole = page(vm).ready_state != "loading" && matching::has_read(vm);
    let m = motions(vm);
    m.fresh.clear();
    m.was_seen |= is_whole;
    if is_whole {
        m.early = QuickSet::default();
    }
}
/// Nothing is known of a page that nobody has changed, which only matters where
/// all of it comes into view from somewhere.
fn known(vm: &mut Vm) -> Option<&Motions> {
    if has_starting() {
        motions(vm);
    }
    page(vm).part_ref::<Motions>()
}
/// What the elements of a part of the page are like that is about to be put
/// elsewhere without ever leaving. Other rules may speak of them there, and
/// what these change takes the time that is said there. A page where nothing
/// takes time has nothing to keep.
pub struct Kept(Vec<(Key, Values)>);
/// Looks at them before they go.
pub fn before_move(vm: &mut Vm, top: NodeId) -> Kept {
    let p = page(vm);
    if !p.dom.node(top).connected || !p.dom.is_element(top) || !matching::has_read(vm) {
        return Kept(Vec::new());
    }
    let dom = &page(vm).dom;
    let below = dom.descendants(top).filter(|n| dom.is_element(*n));
    let all: Vec<NodeId> = std::iter::once(top).chain(below).take(WITHIN).collect();
    let mut keys = Vec::new();
    for n in all {
        keys.extend(cascade::that_take_time(vm, n));
    }
    if keys.is_empty() {
        return Kept(Vec::new());
    }
    listened(vm, "transition");
    look(vm);
    let found = keys.into_iter().filter_map(|k| moving(vm, k));
    Kept(found.map(|m| (m.k, m.now)).collect())
}
/// Lets what looks otherwise in its new place come to that in its time.
pub fn after_move(vm: &mut Vm, kept: Kept) {
    for (k, was) in kept.0 {
        if !page(vm).dom.node(k.0).connected {
            continue;
        }
        let Some(mut m) = moving(vm, k) else { continue };
        // What takes time only here is asked for by its name, and what nobody
        // has kept goes to its new value at once.
        let had = |p: &Name| was.iter().position(|w| w.0 == *p);
        let places: Vec<Option<usize>> = m.of.iter().map(|w| had(&w.0)).collect();
        let mut is_there = places.iter().map(Option::is_some);
        m.of.retain(|_| is_there.next() == Some(true));
        let mut is_there = places.iter().map(Option::is_some);
        m.now.retain(|_| is_there.next() == Some(true));
        let mut was: Vec<Option<(Name, Going)>> = was.into_iter().map(Some).collect();
        let old = places.into_iter().flatten().filter_map(|i| was[i].take());
        let old: Values = old.collect();
        if old.len() == m.of.len() {
            set_out(vm, &m, &old);
        }
    }
}
/// Finds the transitions that changes since the last time have begun. A script
/// that asks for a box or a style between two changes has both of them seen.
pub fn look(vm: &mut Vm) {
    if is_on(page(vm)) {
        return moving::look(vm);
    }
    let Some(m) = known(vm) else { return };
    if m.is_looking {
        return;
    }
    // An animation that a script takes away and gives back begins anew.
    if m.heard[0].is_some() && !m.animations.is_empty() && m.seen != page(vm).dom.version {
        // Once for each state of the page: scripts ask for sizes again and
        // again without a change between.
        let now = (
            page(vm).dom.version,
            page(vm).states,
            cascade::sheets_now(vm),
        );
        if motions(vm).looked != Some(now) {
            follow(vm, false);
            motions(vm).looked = Some(now);
        }
    }
    let m = motions(vm);
    let fresh = std::mem::take(&mut m.fresh);
    let is_first = !m.was_seen;
    let mut before = std::mem::take(&mut m.before);
    // Whoever asks does so once the page is there, and has not said that it
    // would when an element came into view.
    let is_new = is_first || !fresh.is_empty();
    let starts = (is_new || !before.is_empty()) && matching::has_starting(vm);
    if before.is_empty() && !starts {
        see(vm);
        return;
    }
    leave_hidden(vm);
    let now = moment(vm);
    let m = motions(vm);
    if starts {
        m.heard[1].get_or_insert(now);
        if is_first {
            // Nobody has seen how anything was before that.
            before.retain(|b| m.early.contains(&b.of));
        }
    }
    if m.heard[1].is_none() {
        see(vm);
        return;
    }
    m.is_looking = true;
    let new = match starts {
        true => came(vm, &fresh, is_first),
        false => Vec::new(),
    };
    see(vm);
    if !before.is_empty() {
        begin(vm, before, &fresh, starts);
    }
    if !new.is_empty() && asks_boxes(vm) {
        crate::layout::refresh_for_script(vm);
    }
    for n in new {
        for k in cascade::that_take_time(vm, n) {
            if let Some(m) = moving(vm, k) {
                appear(vm, &m);
            }
        }
    }
    motions(vm).is_looking = false;
    leave_behind(vm);
}
/// What is not shown any more has no movement to go on with.
fn leave_hidden(vm: &mut Vm) {
    let mut all: Vec<(Key, Name)> = motions(vm).transitions.keys().cloned().collect();
    all.sort_unstable();
    for k in all {
        if has_box(vm, k.0) {
            continue;
        }
        if let Some(u) = motions(vm).transitions.remove(&k) {
            call_off(vm, k.0, u, "transitioncancel");
        }
    }
}
/// A transition ends where its property is not said to take time any more, or
/// has gone elsewhere at once.
fn leave_behind(vm: &mut Vm) {
    let mut all: Vec<(Key, Name)> = motions(vm).transitions.keys().cloned().collect();
    all.sort_unstable();
    for (k, p) in all {
        let is_named = followed::place_of(vm, k, &p).is_some();
        let to = motions(vm).transitions.get(&(k, p.clone()));
        let to = to.and_then(|u| u.between.clone()).map(|b| b[1].clone());
        let now = cascade::to_go_by(vm, k, &p);
        if is_named && (now.by_letters || to.is_none_or(|to| to == now.text)) {
            continue;
        }
        if let Some(u) = motions(vm).transitions.remove(&(k, p)) {
            call_off(vm, k, u, "transitioncancel");
        }
    }
}
/// What a property was or is, for those a transition of an element is about.
type Values = Vec<(Name, Going)>;
/// A value to go to or from.
#[derive(Clone)]
pub(super) struct Going {
    pub text: Rc<str>,
    /// It is whatever the color of the letters is. That stays the same when
    /// they get another one.
    pub by_letters: bool,
    /// Text from an attribute may be in it, of which no address may come. What
    /// lies between it and another value is no different.
    pub is_told: bool,
}
/// A longhand with its delay and duration, and whether it takes that time to
/// become another value where there is nothing between the two.
type Way = (Name, f64, f64, bool);
struct Moving {
    k: Key,
    of: Vec<Way>,
    now: Values,
}
/// Whether what styles come to is only known with the page laid out.
fn asks_boxes(vm: &mut Vm) -> bool {
    let p = page(vm);
    super::containers::matter(p) && crate::layout::is_there(p)
}
/// What nobody has seen before: all of a page until it has been seen as a whole,
/// and then what was put in.
fn came(vm: &mut Vm, fresh: &[NodeId], is_first: bool) -> Vec<NodeId> {
    let p = page(vm);
    let within = |top: NodeId, most: usize| {
        let all = std::iter::once(top).chain(p.dom.descendants(top));
        all.filter(|n| p.dom.is_element(*n)).take(most)
    };
    if is_first {
        let mut all: Vec<NodeId> = within(p.main_doc(), FIRST).collect();
        let early = &mut motions(vm).early;
        all.retain(|n| early.insert(*n));
        return all;
    }
    let there = fresh.iter().filter(|n| p.dom.node(**n).connected);
    let mut met = std::collections::HashSet::new();
    there
        .flat_map(|top| within(*top, WITHIN))
        .filter(|n| met.insert(*n))
        .take(FIRST)
        .collect()
}
/// Values on first appearance. The surrounding elements already have
/// their usual styles. Only the element or pseudo-element appears here.
fn starting_values(vm: &mut Vm, k: Key, of: &[Way], now: &Values) -> Option<Values> {
    let all = matching::starting(vm, k.0)?;
    let (_, group) = all.iter().find(|g| g.0 == k.1)?;
    let old = cascade::put_under(vm, k, group.clone());
    // One that would not be shown there either has nowhere to come from.
    let is_there = &*cascade::named(vm, k, "display") != "none";
    let was = is_there.then(|| values(vm, k, of));
    cascade::put_back(vm, old);
    let mut was = was?;
    let dom = &page(vm).dom;
    if k.1 == 0 && dom.is_html(k.0, &local_name!("legend")) {
        // The title of a set of fields comes from no line, whatever is said.
        let is_line =
            |x: &(Name, Going)| *x.0.text() == *"display" && x.1.text.starts_with("inline");
        for (x, now) in was.iter_mut().zip(now).filter(|(x, _)| is_line(x)) {
            x.1.text = now.1.text.clone();
        }
    }
    Some(was)
}
fn appear(vm: &mut Vm, m: &Moving) {
    if let Some(was) = starting_values(vm, m.k, &m.of, &m.now) {
        set_out(vm, m, &was);
    }
}
fn values(vm: &mut Vm, k: Key, of: &[Way]) -> Values {
    let ask = |x: &Way| (x.0.clone(), cascade::to_go_by(vm, k, &x.0));
    of.iter().map(ask).collect()
}
/// Starts what goes from these values to others.
fn set_out(vm: &mut Vm, m: &Moving, was: &Values) {
    for ((of, now), was) in m.of.iter().zip(&m.now).zip(was) {
        let (now, was) = (&now.1, &was.1);
        if now.text != was.text && !(now.by_letters && was.by_letters) {
            start(vm, m.k, of, was, now);
        } else if now.is_told && !was.is_told {
            // It goes to the same, which it now has from an attribute.
            let under = motions(vm).transitions.get_mut(&(m.k, of.0.clone()));
            under.into_iter().for_each(|u| u.is_told = true);
        }
    }
}
fn begin(vm: &mut Vm, before: Vec<Before>, fresh: &[NodeId], starts: bool) {
    let mut all: Vec<NodeId> = Vec::new();
    for b in &before {
        let dom = &page(vm).dom;
        if dom.node(b.of).connected {
            let within = |n| dom.descendants(n).filter(|n| dom.is_element(*n));
            all.push(b.of);
            all.extend(within(b.of).take(WITHIN));
            // Rules speak of what comes after a box, too.
            let mut next = dom.next(b.of);
            let mut left = BESIDE;
            while let Some(n) = next.filter(|_| left > 0) {
                next = dom.next(n);
                if dom.is_element(n) {
                    left -= 1;
                    all.push(n);
                    if matches!(b.was, Past::Ticked(_)) {
                        all.extend(within(n).take(WITHIN));
                    }
                }
            }
        }
    }
    let mut met = std::collections::HashSet::new();
    all.retain(|n| met.insert(*n));
    // What nobody has seen before does not change.
    if !fresh.is_empty() {
        let dom = &page(vm).dom;
        all.retain(|n| !fresh.iter().any(|f| f == n || dom.contains(*f, *n)));
    }
    // Which rules ask a container that has another size now is only known with
    // that size, and so is what comes into view by them.
    let mut hidden: Vec<NodeId> = Vec::new();
    if starts && asks_boxes(vm) {
        let p = page(vm);
        let boxes = p.part_ref::<crate::boxes::Boxes>();
        let is_there = |n: &NodeId| boxes.is_some_and(|b| b.has_box(*n));
        hidden = all.iter().copied().filter(|n| !is_there(n)).collect();
        crate::layout::refresh_for_script(vm);
    }
    let mut found = Vec::new();
    for n in all {
        for k in cascade::that_take_time(vm, n) {
            found.extend(moving(vm, k));
        }
    }
    if found.is_empty() {
        return;
    }
    // The page as it was: with the old attributes for a moment. Nobody may
    // break that off, as the tree has to be put right first.
    let over = page(vm).over.take();
    cascade::look_back(vm, found.iter().map(|m| m.k.0));
    let version = page(vm).dom.version;
    let mut other: Vec<(NodeId, Past)> = before.into_iter().map(|b| (b.of, b.was)).collect();
    for (n, was) in &mut other {
        was.swap(page(vm), *n);
    }
    let mut was: Vec<Option<Values>> = Vec::new();
    for m in &found {
        let was_there = !hidden.contains(&m.k.0) && has_box(vm, m.k);
        was.push(was_there.then(|| values(vm, m.k, &m.of)));
    }
    for (n, was) in other.iter_mut().rev() {
        was.swap(page(vm), *n);
    }
    cascade::looked_back(vm, version);
    page(vm).over = over;
    for (m, was) in found.into_iter().zip(was) {
        match was {
            Some(was) => set_out(vm, &m, &was),
            None if starts => appear(vm, &m),
            None => {}
        }
    }
}
/// What a change of an element that is shown now would take time for.
fn moving(vm: &mut Vm, k: Key) -> Option<Moving> {
    if !can_have_box(vm, k) || !has_box(vm, k) {
        return None;
    }
    let of = ways(vm, k);
    let now = values(vm, k, &of);
    (!of.is_empty()).then_some(Moving { k, of, now })
}
/// What takes time to change on an element.
fn ways(vm: &mut Vm, k: Key) -> Vec<Way> {
    let texts: Vec<Rc<str>> = ids(|i| i.transition.clone())
        .into_iter()
        .map(|p| cascade::value(vm, k, p))
        .collect();
    let all: Vec<Vec<&str>> = texts.iter().map(|t| list(t)).collect();
    let mut of: Vec<Way> = Vec::new();
    for (i, name) in all[0].iter().enumerate() {
        let at = |n: usize| all[n][i % all[n].len()];
        let (long, delay) = (time(at(1)).max(0.0), time(at(2)));
        let mut one = |p: Name| {
            of.retain(|x| x.0 != p);
            // How sizes are mixed has to stay as it is while they are.
            let flips = at(3) == "allow-discrete" && *p.text() != *"interpolate-size";
            if long + delay > 0.0 && (moves(&p) || flips) {
                of.push((p, delay, long, flips));
            }
        };
        if *name == "all" {
            // What no rule speaks of does not change by itself.
            let names = cascade::names(vm, k);
            (0..props::count())
                .filter(|p| names.has(*p) && props::long(*p).name != "overlay")
                .for_each(|p| one(Name::Long(super::style::physical_of(vm, k, p))));
            for name in cascade::typed_names(vm, k) {
                one(Name::Custom(name));
            }
            continue;
        }
        match props::find(name) {
            Some(Prop::Long(p)) => one(Name::Long(super::style::physical_of(vm, k, p))),
            Some(Prop::Short(s)) => {
                let longs = props::longs_of(s).iter();
                longs.for_each(|p| one(Name::Long(super::style::physical_of(vm, k, *p))));
            }
            None if name.starts_with("--") => one(Name::Custom((*name).into())),
            None => {}
        }
    }
    of
}
/// Whether a longhand may have values between two others. Which it has is only
/// known when both are.
fn moves(p: &Name) -> bool {
    let Name::Long(p) = p else {
        return true;
    };
    let name = props::long(*p).name;
    let ends = [
        "color",
        "width",
        "height",
        "radius",
        "shadow",
        "size",
        "spacing",
        "origin",
        "gap",
        "offset",
        "opacity",
        "basis",
        "position",
        "position-x",
        "position-y",
        "outset",
        "slice",
        "shape",
        "style",
        "inset",
        "cap-start",
        "cap-end",
        "junction-start",
        "junction-end",
        "thickness",
        "tolerance",
        "adjust",
        "stretch",
        "weight",
        "path",
        "margin",
        "threshold",
    ];
    let begins = ["margin", "padding", "min-", "max-", "font-"];
    let others = [
        "transform",
        "translate",
        "rotate",
        "scale",
        "top",
        "left",
        "right",
        "bottom",
        "filter",
        "backdrop-filter",
        "clip-path",
        "shape-outside",
        "visibility",
        "flex-grow",
        "flex-shrink",
        "line-height",
        "fill",
        "stroke",
        "d",
        "stroke-dashoffset",
        "stroke-dasharray",
        "z-index",
        "order",
        "reading-order",
        "perspective",
        "text-indent",
        "baseline-shift",
        "grid-template-columns",
        "grid-template-rows",
        "object-position",
        "offset-anchor",
        "offset-distance",
        "offset-rotate",
        "background-image",
        "aspect-ratio",
        "orphans",
        "widows",
        "clip",
        "column-count",
        "flex-line-count",
        "tab-size",
        "zoom",
        "object-view-box",
        "content-visibility",
        "display",
    ];
    let is_place = name == "position" || name == "list-style-position";
    !is_place
        && (ends.iter().any(|e| {
            let rest = name.strip_suffix(e);
            rest.is_some_and(|r| r.is_empty() || r.ends_with('-'))
        }) || begins.iter().any(|b| name.starts_with(b))
            || others.contains(&name))
}
/// Plans the events of a transition. `false` when there is none, as there is no
/// way from one value to the other.
fn start(vm: &mut Vm, k: Key, way: &Way, was: &Going, now: &Going) -> bool {
    let (p, delay, long, flips) = way.clone();
    let (from, to) = (&*was.text, &*now.text);
    let mut is_told = was.is_told || now.is_told;
    let name = p.text();
    // One that is under way goes on from where it is.
    let so_far = super::moving::in_transition(vm, k, &p);
    let from = so_far.as_deref().unwrap_or(from);
    if let Some(old) = motions(vm).transitions.remove(&(k, p.clone())) {
        is_told |= old.is_told;
        call_off(vm, k, old, "transitioncancel");
    }
    let half = super::between::Op::Mix(0.5);
    let has_way = super::moving::between(vm, k, &p, from, to, half).is_some();
    if from == to || !has_way && !flips {
        return false;
    }
    let now = moment(vm);
    let easing = followed::easing_of(vm, k, &p);
    let mut under = Under {
        name: name.clone(),
        timers: Vec::new(),
        began: now + delay,
        held: None,
        by: Some(Animation {
            name: name.to_string(),
            delay,
            duration: long,
            count: 1.0,
            direction: "normal".into(),
            fills: [true, false],
            is_paused: false,
            is_auto: false,
            timeline: "auto".into(),
            range: ["normal".into(), "normal".into()],
        }),
        between: Some([from.into(), to.into()]),
        is_told,
        easing: Some(easing.into()),
        batch: page(vm).dom.version,
        object: None,
        is_steered: false,
        owes: [false; 2],
        round: 0.0,
    };
    let skipped = (-delay).max(0.0).min(long) / 1e3;
    for (kind, after, elapsed) in [
        ("transitionrun", 0.0, skipped),
        ("transitionstart", delay.max(0.0), skipped),
        ("transitionend", delay + long, long / 1e3),
    ] {
        under.timers.push(plan(vm, k, kind, &name, elapsed, after));
    }
    motions(vm).transitions.insert((k, p), under);
    tell_overlay(vm, &name);
    true
}
/// Has an event sent in so many milliseconds.
pub(super) fn plan(
    vm: &mut Vm,
    target: Key,
    kind: &'static str,
    name: &Rc<str>,
    elapsed: f64,
    after: f64,
) -> u32 {
    let id = plan_one(vm, target, kind, name, elapsed);
    crate::task::after(vm, after.max(0.0), happen, Value::from_u32(id))
}
/// Puts down an event to be sent, for whoever sets the time.
fn plan_one(vm: &mut Vm, target: Key, kind: &'static str, name: &Rc<str>, elapsed: f64) -> u32 {
    let m = motions(vm);
    m.next += 1;
    let id = m.next;
    m.coming.insert(
        id,
        Coming {
            target,
            kind,
            name: name.clone(),
            elapsed,
            object: None,
        },
    );
    id
}
fn happen(vm: &mut Vm, id: Value) -> Res<()> {
    let id = vm.to_uint32(id)?;
    let Some(c) = motions(vm).coming.remove(&id) else {
        return Ok(());
    };
    let n = c.target.0;
    let is_transition = c.kind.starts_with("transition");
    // Only who listens can ask for what moves.
    let mut moves = c.object;
    if moves.is_none() && page(vm).dom.node(n).connected && crate::event::is_heard(vm, n, c.kind) {
        moves = followed::object_of(vm, c.target, &c.name, is_transition);
    }
    if let Some(o) = moves {
        vm.root(o.into());
    }
    if c.kind == "transitionend" {
        let p = Name::of(&c.name);
        if let Some(u) = motions(vm).transitions.remove(&(c.target, p)) {
            tell_overlay(vm, &c.name);
            if let Some(o) = u.object {
                crate::animation::is_done(vm, o);
            }
        }
    }
    if is_on(page(vm)) {
        // What a script asks for now is at the end, or has begun.
        sample(vm);
        page(vm).tasks.draw();
    }
    if c.kind == "animationiteration" {
        let all = motions(vm).animations.get_mut(&c.target);
        if let Some(u) = all.and_then(|all| all.iter_mut().find(|u| u.name == c.name)) {
            let long = u.by.as_ref().map_or(0.0, |a| a.duration);
            u.round = (c.elapsed * 1e3 / long.max(1.0)).round();
        }
    }
    // What has left the page is only told that it moves no longer.
    if !page(vm).dom.node(n).connected && !c.kind.ends_with("cancel") {
        return Ok(());
    }
    let pseudo = cascade::pseudo_name(vm, c.target.1);
    let pseudo = pseudo.map_or(String::new(), |p| format!("::{}", p.name));
    let (name, pseudo) = (vm.new_str(&c.name), vm.new_str(&pseudo));
    vm.root(name);
    vm.root(pseudo);
    let (kind, key) = match is_transition {
        true => (&TRANSITION_EVENT, "propertyName"),
        false => (&ANIMATION_EVENT, "animationName"),
    };
    let fields = [
        (key, name),
        ("elapsedTime", Value::num(c.elapsed)),
        ("pseudoElement", pseudo),
        ("animation", moves.map_or(Value::NULL, Value::from)),
    ];
    let e = trusted(vm, kind, c.kind, BUBBLES, &fields);
    dispatch(vm, Target::Node(n), e)?;
    crate::script::checkpoint(vm)
}
pub(super) fn call_off(vm: &mut Vm, of: Key, u: Under, kind: &'static str) {
    followed::let_go(vm, &u);
    tell_overlay(vm, &u.name);
    for t in u.timers {
        crate::task::cancel(vm, t);
    }
    let elapsed = (moment(vm) - u.began).max(0.0) / 1e3;
    let m = motions(vm);
    m.coming
        .retain(|_, c| !(c.target == of && c.name == u.name));
    let id = plan_one(vm, of, kind, &u.name, elapsed);
    if let Some(c) = motions(vm).coming.get_mut(&id) {
        c.object = u.object;
    }
    crate::task::after(vm, 0.0, happen, Value::from_u32(id));
}

/// Finds out in a frame which animations have begun and which are gone.
pub fn in_frame(vm: &mut Vm) {
    if is_on(page(vm)) {
        return moving::in_frame(vm);
    }
    if known(vm).is_none() {
        return;
    }
    let p = page(vm);
    let Some(m) = p.part_ref::<Motions>() else {
        return;
    };
    let is_other = m.heard[0].is_some() && m.seen != p.dom.version;
    let is_new = has_starting() && !(m.was_seen && m.fresh.is_empty());
    if m.before.is_empty() && !is_other && !is_new {
        see(vm);
        return;
    }
    // All of this is about styles, which may take long and can wait.
    if crate::boxes::giving_way(vm, matching::fresh).is_none() {
        page(vm).tasks.draw();
        return;
    }
    look(vm);
    let p = page(vm);
    let Some(m) = p.part_ref::<Motions>().filter(|m| m.heard[0].is_some()) else {
        return;
    };
    if m.seen == p.dom.version {
        return;
    }
    // Styles are asked for as far as the page is laid out.
    if crate::layout::is_there(p) && crate::boxes::giving_way(vm, crate::layout::refresh).is_none()
    {
        page(vm).tasks.draw();
        return;
    }
    follow(vm, true);
}
/// Compares the animations of elements with those known: of all that have been
/// met, or only of those that had some.
pub(super) fn follow(vm: &mut Vm, is_all: bool) {
    let version = page(vm).dom.version;
    let m = motions(vm);
    if is_all {
        m.seen = version;
    }
    let is_due = |k: &Key| is_all || m.animations.contains_key(k);
    let all = m.met.iter().filter(|(k, _)| is_due(k));
    let mut all: Vec<(Key, f64)> = all.map(|(k, t)| (*k, *t)).collect();
    // A page may have hundreds that nothing has happened to, and asks for one
    // size after the other. The values of an element are forgotten as soon as
    // it, or whatever is around it, may look otherwise.
    // It may still be hidden or shown together with something around it.
    let sheets = cascade::sheets_now(vm);
    all.retain(|(k, since)| {
        if !cascade::is_shown(vm, k.0) {
            let m = motions(vm);
            if m.animations.contains_key(k) {
                return true;
            }
            // What it has begins when it is shown.
            m.met.insert(*k, f64::INFINITY);
            return false;
        }
        let there = cascade::held_already(vm, *k);
        let old = motions(vm).found_with.get(k);
        let old = old.filter(|f| f.sheets == sheets && since.is_infinite());
        let old = old.and_then(|f| f.values.as_ref());
        !matches!((old, &there), (Some(a), Some(b)) if Rc::ptr_eq(a, b))
    });
    all.sort_by_key(|(k, _)| *k);
    for (k, since) in all {
        let is_there = has_box(vm, k);
        let with = is_there.then(|| cascade::held(vm, k));
        let sheets = cascade::sheets_now(vm);
        let before = motions(vm).found_with.get(&k);
        let before = before.filter(|b| b.sheets == sheets && b.values.is_some());
        let mut same =
            before.is_some_and(|b| b.values.iter().zip(&with).any(|(a, b)| Rc::ptr_eq(a, b)));
        let rules = before.and_then(|b| b.rules.clone()).filter(|_| !same);
        if let (Some((old, marks)), true) = (&rules, is_there) {
            same =
                cascade::ruled_by(vm, k).is_some_and(|(r, m)| m == *marks && Rc::ptr_eq(&r, old));
        }
        if same {
            if let Some(b) = motions(vm).found_with.get_mut(&k) {
                b.values = with;
            }
            if let Some(at) = motions(vm).met.get_mut(&k) {
                *at = f64::INFINITY;
            }
            continue;
        }
        let now = match is_there {
            true => {
                let names = cascade::value(vm, k, ids(|i| i.name));
                read(&names, |p| cascade::value(vm, k, p))
            }
            false => Vec::new(),
        };
        let all = ids(|i| {
            i.animation
                .iter()
                .chain([&i.name])
                .copied()
                .collect::<Vec<_>>()
        });
        let by_others = is_there && all.into_iter().any(|p| cascade::is_taken_over(vm, k, p));
        let rules = (is_there && !by_others).then(|| cascade::ruled_by(vm, k));
        let found = FoundWith {
            values: with,
            sheets,
            rules: rules.flatten(),
        };
        motions(vm).found_with.insert(k, found);
        // One that is hidden begins anew once it is shown again.
        if now.is_empty() && is_there {
            motions(vm).met.remove(&k);
        }
        let mut old = motions(vm).animations.remove(&k).unwrap_or_default();
        let mut new = Vec::new();
        // Those that go by scrolling, or did, with what they went by.
        let mut drives: Vec<(usize, Option<Animation>)> = Vec::new();
        for a in now {
            if let Some(i) = old.iter().position(|u| *u.name == *a.name) {
                let u = old.remove(i);
                if u.by.as_ref() == Some(&a) {
                    new.push(u);
                    continue;
                }
                if a.is_driven() || u.by.as_ref().is_some_and(|b| b.is_driven()) {
                    drives.push((new.len(), u.by));
                    new.push(Under { by: Some(a), ..u });
                    continue;
                }
                let has_other_times = u.by.as_ref().is_some_and(|b| !b.keeps_time_of(&a));
                let u = if !u.is_steered && (a.is_paused || u.held.is_some()) {
                    hold(vm, k, u, a)
                } else if has_other_times {
                    go_on(vm, k, u, a)
                } else {
                    Under { by: Some(a), ..u }
                };
                followed::retimed(vm, &u);
                new.push(u);
            } else if matching::frames(vm, k, &a.name).is_some() {
                if a.is_driven() {
                    drives.push((new.len(), None));
                }
                new.push(begin_animation(vm, k, &a, since));
            }
        }
        for u in old {
            // One that is over has nothing left to call off.
            let was_on = u.is_on(page(vm));
            followed::dropped(vm, k, u, was_on);
        }
        if !new.is_empty() {
            motions(vm).animations.insert(k, new);
        }
        for (i, was) in drives {
            followed::drive(vm, k, i, was);
        }
        if let Some(at) = motions(vm).met.get_mut(&k) {
            // Any that comes later begins then.
            *at = f64::INFINITY;
        }
    }
}
fn begin_animation(vm: &mut Vm, k: Key, a: &Animation, since: f64) -> Under {
    let now = moment(vm);
    let began = since.min(now) + a.delay;
    let heard = motions(vm).heard[0].unwrap_or(now);
    // What was over before anybody listened is not told late.
    let is_told = began + a.length() >= heard;
    // One that is held after its beginning has begun all the same.
    let begins = is_told && a.is_paused && a.delay <= 0.0 && !a.is_driven();
    let timers = match is_told && !a.is_paused && !a.is_driven() {
        true => plan_all(vm, k, a, began, None),
        false if begins => {
            let since = (-a.delay).min(a.length()) / 1e3;
            let name = (&*a.name).into();
            vec![plan(vm, k, "animationstart", &name, since, 0.0)]
        }
        false => Vec::new(),
    };
    Under {
        name: (&*a.name).into(),
        timers,
        began,
        // One that is held from the start has not moved, however long it took to
        // come to it.
        held: a.is_paused.then_some(-a.delay),
        by: Some(a.clone()),
        between: None,
        is_told: false,
        easing: None,
        batch: 0,
        object: None,
        is_steered: false,
        owes: [a.is_paused && !begins, a.is_paused],
        round: 0.0,
    }
}
/// The same as [`follow`] for all of them, unless nothing has changed.
pub fn follow_all(vm: &mut Vm) {
    look(vm);
    if motions(vm).seen != page(vm).dom.version {
        follow(vm, true);
    }
}
/// Whether any animation of a style goes by something else than the clock.
pub fn has_driven(vm: &mut Vm) -> bool {
    let mut all = motions(vm).animations.values().flatten();
    all.any(|u| u.by.as_ref().is_some_and(|a| a.is_driven()))
}
/// These, with what their styles have them go by.
pub fn driven(vm: &mut Vm) -> Vec<(Key, Obj, String)> {
    let mut out = Vec::new();
    for (k, all) in &motions(vm).animations {
        for u in all {
            if let (Some(a), Some(o)) = (u.by.as_ref().filter(|a| a.is_driven()), u.object) {
                out.push((*k, o, a.timeline.clone()));
            }
        }
    }
    out.sort_by_key(|x| x.0);
    out
}
/// How many milliseconds something still goes on in these pseudo-elements of an
/// element at least, or `None` where nothing does. What a script steers or
/// holds may go on for any time.
pub(super) fn lasts(vm: &mut Vm, n: NodeId, parts: &[u16]) -> Option<f64> {
    let now = moment(vm);
    let p = page(vm);
    let m = p.part_ref::<Motions>()?;
    let animations = parts.iter().filter_map(|w| m.animations.get(&(n, *w)));
    let is_in = |k: &Key| k.0 == n && parts.contains(&k.1);
    let transitions = m.transitions.iter().filter(|(k, _)| is_in(&k.0));
    let mut met = Vec::new();
    let mut left: Option<f64> = None;
    for u in animations.flatten().chain(transitions.map(|t| t.1)) {
        let more = match (u.object, &u.by) {
            (Some(o), _) => {
                met.push(o);
                continue;
            }
            _ if u.held.is_some() => 0.0,
            (_, Some(a)) if a.is_driven() => 0.0,
            // Whoever listens is to hear of the end before it is all gone.
            (_, by) => {
                let end = by.as_ref().map_or(0.0, |a| u.began + a.length() - now);
                if end <= 0.0 && !u.is_on(p) {
                    continue;
                }
                end.max(0.0)
            }
        };
        left = Some(left.map_or(more, |l| l.max(more)));
    }
    for o in met {
        if crate::animation::is_going(vm, o) {
            left = Some(left.unwrap_or(0.0));
        }
    }
    left
}
/// Has an event of an animation sent as soon as the script is done.
pub fn plan_now(vm: &mut Vm, k: Key, kind: &'static str, name: &Rc<str>, elapsed: f64) {
    plan(vm, k, kind, name, elapsed, 0.0);
}
/// Whether nothing is to be seen or heard of a movement any more.
pub(super) fn is_over(u: &Under, now: f64) -> bool {
    u.by.as_ref().is_none_or(|a| {
        !a.is_driven() && !a.is_paused && !a.fills[1] && u.began + a.length() <= now
    })
}
/// A script has given an animation other times while it is on. It has begun when
/// it had, so with a shorter delay it is further on.
fn go_on(vm: &mut Vm, k: Key, u: Under, a: Animation) -> Under {
    let is_on = |id: &u32| page(vm).tasks.is_set(*id);
    let is_on = u.timers.iter().any(is_on);
    let Some(old) = u.by.filter(|_| is_on) else {
        return Under { by: Some(a), ..u };
    };
    for t in &u.timers {
        crate::task::cancel(vm, *t);
        motions(vm)
            .coming
            .retain(|_, c| !(c.target == k && c.name == u.name));
    }
    let now = moment(vm);
    let began = u.began - old.delay + a.delay;
    let told = (u.began <= now).then(|| old.round(now - u.began));
    let timers = plan_all(vm, k, &a, began, told);
    Under {
        timers,
        began,
        held: None,
        by: Some(a),
        name: u.name,
        between: u.between,
        is_told: u.is_told,
        easing: u.easing,
        batch: u.batch,
        object: u.object,
        is_steered: u.is_steered,
        owes: u.owes,
        round: u.round,
    }
}
/// A style holds an animation, or lets it go on from where it was held.
fn hold(vm: &mut Vm, k: Key, mut u: Under, a: Animation) -> Under {
    let now = moment(vm);
    if a.is_paused {
        if u.held.is_none() {
            u.held = Some(now - u.began);
            // The end of one that goes on forever is not planned, and still to come.
            u.owes[1] |= u.by.as_ref().is_some_and(|b| b.length().is_infinite());
        }
        for t in std::mem::take(&mut u.timers) {
            crate::task::cancel(vm, t);
        }
        let name = u.name.clone();
        motions(vm).coming.retain(|_, c| {
            let is_mine = c.target == k && c.name == name;
            u.owes[0] |= is_mine && c.kind == "animationstart";
            u.owes[1] |= is_mine && c.kind == "animationend";
            !is_mine
        });
    } else if let Some(held) = u.held.take() {
        u.began = now - held;
        let owes = std::mem::take(&mut u.owes);
        let told = (!owes[0]).then(|| a.round(held));
        // One that was held after its end has nothing more to tell.
        if owes[1] {
            u.timers = plan_all(vm, k, &a, u.began, told);
        }
    }
    u.by = Some(a);
    u
}
/// Plans the events of an animation that are still to come. `told` is the round
/// that scripts know it to be in, if they know of it.
fn plan_all(vm: &mut Vm, k: Key, a: &Animation, began: f64, told: Option<f64>) -> Vec<u32> {
    let now = moment(vm);
    let name: Rc<str> = (&*a.name).into();
    let mut timers = Vec::new();
    if told.is_none() {
        // It may be under way already when it begins.
        let since = (-a.delay).clamp(0.0, a.length()) / 1e3;
        timers.push(plan(vm, k, "animationstart", &name, since, began - now));
    }
    let length = a.length();
    // The rounds in between, as far as anybody can count them. Of those that
    // are behind it, none is told but the one it has come to.
    let is_far = now - began >= length;
    let here = a.round(now - began);
    let mut at = told.map_or(here, |t| {
        if t < here && !is_far {
            here - 1.0
        } else {
            here
        }
    });
    for _ in 0..100 {
        at += 1.0;
        if a.duration < 50.0 || at >= a.count {
            break;
        }
        let when = a.duration * at;
        timers.push(plan(
            vm,
            k,
            "animationiteration",
            &name,
            when / 1e3,
            began + when - now,
        ));
    }
    if length.is_finite() {
        let after = began + length - now;
        timers.push(plan(vm, k, "animationend", &name, length / 1e3, after));
    }
    timers
}

#[cfg(test)]
mod tests {
    use crate::live::{LivePage, Options};
    use crate::net::Offline;
    use std::rc::Rc;
    use std::time::Duration;

    fn page(html: &str) -> LivePage {
        let options = Options {
            fonts: Some(Rc::new(kobo_flow::Average)),
            frame: Duration::from_millis(5),
            ..Options::default()
        };
        let net = Box::new(Offline::new());
        let mut p = LivePage::new("https://example.org/", options, net);
        p.read(html);
        p.end();
        p.run(Duration::from_millis(50));
        p
    }
    fn said(p: &mut LivePage, code: &str) -> String {
        p.eval(code).expect("the page answers")
    }

    #[test]
    fn an_animation_that_a_style_holds_waits_where_it_is_and_ends_later() {
        let mut p = page(
            "<style>@keyframes in { to { height: 30px } } p { animation: in 200ms linear }</style>
             <p id=a style='animation-play-state: paused'></p>
             <script>var log = [], at = () => Math.round(a.getAnimations()[0].currentTime);
             a.onanimationstart = a.onanimationend = e => log.push(e.type)</script>",
        );
        // The clock stands still where nothing is to come.
        let pass = |p: &mut LivePage, long: u64| {
            said(p, &format!("setTimeout(() => 0, {long}); 0"));
            p.run(Duration::from_millis(long + 50));
        };
        assert_eq!(said(&mut p, "at()"), "0");
        pass(&mut p, 400);
        assert_eq!(said(&mut p, "at() + log.join()"), "0animationstart");
        said(&mut p, "a.style.animationPlayState = 'running'");
        pass(&mut p, 100);
        said(&mut p, "a.style.animationPlayState = 'paused'; a.offsetTop");
        pass(&mut p, 20);
        let there: f64 = said(&mut p, "at()").parse().expect("a time");
        assert!((60.0..200.0).contains(&there), "{there}");
        pass(&mut p, 400);
        assert_eq!(
            said(&mut p, "at() + log.join()"),
            format!("{there}animationstart")
        );
        said(&mut p, "a.style.animationPlayState = 'running'");
        pass(&mut p, 400);
        assert_eq!(said(&mut p, "log.join()"), "animationstart,animationend");
    }

    #[test]
    fn what_a_held_animation_has_told_is_told_once_and_the_rest_later() {
        let mut p = page(
            "<style>@keyframes in { to { height: 30px } } p { animation: in 200ms linear }</style>
             <p id=a style='animation-delay: -50ms; animation-play-state: paused'></p>
             <p id=b style='animation-fill-mode: forwards'></p>
             <script>var log = [];
             a.onanimationstart = a.onanimationend = e => log.push('a' + e.type.slice(9));
             b.onanimationstart = b.onanimationend = e => log.push('b' + e.type.slice(9))</script>",
        );
        let pass = |p: &mut LivePage, long: u64| {
            said(p, &format!("setTimeout(() => 0, {long}); 0"));
            p.run(Duration::from_millis(long + 50));
        };
        pass(&mut p, 400);
        // One that is held from the start has begun, too.
        assert_eq!(said(&mut p, "log.join()"), "astart,bstart,bend");
        said(&mut p, "log = []; a.style.animationPlayState = 'running'");
        pass(&mut p, 400);
        assert_eq!(said(&mut p, "log.join()"), "aend");
        // This one had come to its end before it was held.
        said(
            &mut p,
            "log = []; b.style.animationPlayState = 'paused'; b.offsetTop",
        );
        pass(&mut p, 20);
        said(
            &mut p,
            "b.style.animationPlayState = 'running'; b.offsetTop",
        );
        pass(&mut p, 400);
        assert_eq!(said(&mut p, "log.join()"), "");
    }

    #[test]
    fn an_animation_that_keeps_its_end_is_there_at_once() {
        let mut p = page(
            "<style>
             @keyframes in { from { opacity: 0; height: 5px } to { opacity: 1; height: 30px } }
             p { opacity: 0; height: 10px }
             #a { animation: in 9s forwards }
             #b { animation: in 9s }
             #c { animation: in 9s forwards reverse }
             #d { animation: in 9s 2 alternate both }
             #e { animation: in 9s both paused }
             #f { animation: in 9s infinite }
             #g { animation: in linear both; animation-timeline: view() }
             #h { --k: in; animation: var(--k) 9s forwards; opacity: 0.5 !important }
             #i { animation: in 9s forwards; animation: none }</style>
             <p id=a><p id=b><p id=c><p id=d><p id=e><p id=f><p id=g><p id=h><p id=i>",
        );
        let all = said(
            &mut p,
            "[...document.querySelectorAll('p')].map(e =>
               Math.round(getComputedStyle(e).opacity * 10) / 10 + ' ' + e.offsetHeight).join()",
        );
        assert_eq!(
            all, "0 30,0 10,1 5,0 5,0 5,0 30,1 30,0.5 30,0 10",
            "a script is told how far it is, the page has where it goes"
        );
    }

    #[test]
    fn an_animation_follows_the_properties_it_goes_by_and_no_others() {
        let mut p = page(
            "<style>
             @keyframes one { to { height: 11px } }
             @keyframes two { to { height: 22px } }
             div { height: 5px; transition: width 1s }
             p, i { height: 1px; animation: var(--which, one) 1s forwards }
             i { display: block; --which: var(--from) }
             b { display: block; height: 3px; opacity: var(--seen, 1); animation: one 1s infinite }
             s { display: block; animation: one 1s forwards; --any: var(--other) }
             a { display: block }
             a::before { content: ''; display: block; height: 1px; --mine: var(--from); animation: var(--mine) 1s forwards }
             </style>
             <div id=box><p id=a><p id=b style='color: red'><p id=c style='animation-name: two'>
             <p id=d dir=auto>text</p><i id=e></i><s id=g></s><a id=h></a></div>
             <script>
             var root = document.documentElement;
             function all() {
                 var out = ['a', 'b', 'c', 'd', 'e', 'g'].map(i => document.getElementById(i).offsetHeight);
                 out.push(h.offsetHeight);
                 return out.join() }
             </script>",
        );
        let first = "11,11,22,11,11,11,1";
        assert_eq!(said(&mut p, "all()"), first);
        let set = "root.style.setProperty('--other', 1), all()";
        assert_eq!(said(&mut p, set), first, "nothing goes by this one");
        let set = "root.style.setProperty('--which', 'two'), all()";
        assert_eq!(said(&mut p, set), "22,22,22,22,11,11,1");
        let set = "root.style.setProperty('--from', 'two'), all()";
        assert_eq!(said(&mut p, set), "22,22,22,22,22,11,22");
        // One that is heard of has the page looked at as it was.
        let set = "root.addEventListener('transitionrun', () => 0), box.style.width = '5px', all(),
            root.style.setProperty('--which', 'missing'), box.style.width = '9px', all()";
        assert_eq!(said(&mut p, set), "1,1,22,1,22,11,22");
        let set = "b.style.animationName = 'one', c.style.animationName = 'var(--which)', all()";
        assert_eq!(said(&mut p, set), "1,11,1,1,22,11,22");
        let set = "root.style.cssText = '', all()";
        assert_eq!(said(&mut p, set), "11,11,1,11,11,11,1");
    }

    #[test]
    fn text_that_runs_another_way_turns_the_element_around_it() {
        let mut p = page(
            "<p id=a dir=auto>text</p><p id=b dir=auto>text</p><bdi id=c>text</bdi>
             <script>function all() { return [a, b, c].map(e => getComputedStyle(e).direction).join() }</script>",
        );
        assert_eq!(said(&mut p, "all()"), "ltr,ltr,ltr");
        let turn = "a.firstChild.data = '\u{5d0}', all()";
        assert_eq!(said(&mut p, turn), "rtl,ltr,ltr");
        let turn = "b.append('more'), c.textContent = '\u{5d0}', all()";
        assert_eq!(said(&mut p, turn), "rtl,ltr,rtl");
        let turn = "a.dir = 'ltr', a.firstChild.data = '\u{5d1}', c.firstChild.data = 'x', all()";
        assert_eq!(said(&mut p, turn), "ltr,ltr,ltr");
        let turn = "a.dir = 'auto', b.prepend('\u{5d0}'), all()";
        assert_eq!(said(&mut p, turn), "rtl,rtl,ltr");
    }

    #[test]
    fn what_an_animation_ends_with_goes_with_its_class() {
        let mut p = page(
            "<style>@keyframes in { to { height: 30px } }
             p { height: 10px } .on { animation: in 1s both }</style><p id=a>",
        );
        let code = "a.className = 'on'; let one = a.offsetHeight; a.className = '';
             one + ' ' + a.offsetHeight";
        assert_eq!(said(&mut p, code), "30 10");
    }

    #[test]
    fn a_transition_is_heard_of_in_the_order_it_would_have_happened() {
        let mut p = page(
            "<style>p { transition: height 40ms 10ms, opacity 20ms; height: 10px }
             .on { height: 30px; opacity: 0; color: red }</style><p id=a>x</p>
             <script>var log = [];
             for (const k of ['run', 'start', 'end', 'cancel'])
               a.addEventListener('transition' + k, e => log.push(k + ' ' + e.propertyName +
                 (k == 'end' ? ' ' + e.elapsedTime : '')));</script>",
        );
        said(&mut p, "a.className = 'on'");
        p.run(Duration::from_millis(300));
        let log = said(
            &mut p,
            "log.sort((a, b) => a.includes('run') ? -1 : 0).join()",
        );
        for one in [
            "run height",
            "run opacity",
            "end opacity 0.02",
            "end height 0.04",
        ] {
            assert!(log.contains(one), "{one} in {log}");
        }
        let at = |one: &str| log.find(one);
        assert!(at("end opacity") < at("end height") && at("start height") < at("end height"));
    }

    #[test]
    fn a_change_between_two_that_a_script_measures_is_a_transition() {
        let mut p = page(
            "<style>p { transition: height 10ms; overflow: hidden }</style><p id=a>x</p>
             <script>var log = [];
             a.ontransitionend = e => { log.push(e.propertyName); a.style.height = 'auto' };
             </script>",
        );
        said(
            &mut p,
            "a.style.height = '0px'; a.offsetHeight; a.style.height = '40px'",
        );
        p.run(Duration::from_millis(200));
        // To `auto` and back from it nothing is on the way.
        assert_eq!(said(&mut p, "log + ' ' + a.style.height"), "height auto");
    }

    #[test]
    fn a_change_to_all_of_a_page_leaves_the_right_styles_to_those_that_do_not_move() {
        let mut p = page(
            "<style>i, b { height: 1px; width: 1px } .on i { height: 3px } .on { font-size: 30px }
             .on b { height: 5px } .on i:nth-child(2) { width: 7px } .on > u > i { width: 9px }
             section { transition: height 10ms; height: 2em }</style>
             <main id=m><section id=a><i></i><i></i><b></b></section><u><i></i></u></main>
             <script>var log = [];
             const all = () => [...m.querySelectorAll('*')].map(e => {
                 const s = getComputedStyle(e);
                 return (e == a ? a.offsetHeight : s.height) + s.width + s.fontSize }).join();
             a.ontransitionrun = e => log.push(e.propertyName);
             const off = all(); m.className = 'on'; const on = all();
             const x = document.createElement('i'); a.append(x);
             x.remove(); m.className = ''; const again = all();
             m.className = 'on'; a.append(x); x.className = 'z'; all(); x.remove();
             log.push(off == again, on == all(), on != off);</script>",
        );
        p.run(Duration::from_millis(100));
        assert_eq!(said(&mut p, "log.join()"), "true,true,true,height");
    }

    #[test]
    fn a_script_gets_the_movements_of_style_sheets_and_waits_for_them() {
        let mut p = page(
            "<style>@keyframes come { from { opacity: 0 } to { opacity: 1; margin-left: 3px } }
             @keyframes go { to { width: 0 } }
             .in { animation: come 40ms 10ms both, go 20ms }
             b { transition: height 30ms ease-in } .on b { height: 9px }
             b { display: block; height: 1px } p::before { content: 'x'; animation: go 9s }
             </style><p id=a class=in>x</p><div id=d><b id=b></b></div>
             <script>var log = [];
             const kind = a => a.constructor.name + ':' +
                 (a.animationName || a.transitionProperty);
             getComputedStyle(b).height; d.className = 'on';
             var all = document.getAnimations();
             log.push(all.map(kind).join(' '), a.getAnimations().length);
             var [t, c] = all;
             log.push(t.effect.getKeyframes().map(f => f.height).join('-'),
                 t.effect.getTiming().easing, t.effect.target === b,
                 c.effect.getKeyframes().map(f => f.offset + f.opacity).join('-'),
                 c.effect.getTiming().delay, all[3].effect.pseudoElement,
                 a.getAnimations()[0] === c, c.playState);
             Promise.all([t.finished, c.finished]).then(() => log.push('over',
                 document.getAnimations().length));</script>",
        );
        p.run(Duration::from_millis(150));
        assert_eq!(
            said(&mut p, "log.join('|')"),
            "CSSTransition:height CSSAnimation:come CSSAnimation:go CSSAnimation:go|2\
             |1px-9px|ease-in|true|00-11|10|::before|true|running|over|2"
        );
    }
    #[test]
    fn what_stands_before_an_element_takes_its_time_until_it_is_gone() {
        let mut p = page(
            "<style>p::before { content: 'x'; width: 0; transition: width 100s }
             .on::before { width: 9px } p.off::before { content: none }</style><p id=a>x</p>",
        );
        said(
            &mut p,
            "var log = []; for (const k of ['transitionrun', 'transitioncancel'])
             a.addEventListener(k, e => log.push(e.type + e.pseudoElement + e.propertyName));
             a.className = 'on'; getComputedStyle(a, '::before').width",
        );
        p.run(Duration::from_millis(60));
        assert_eq!(said(&mut p, "log.join()"), "transitionrun::beforewidth");
        said(&mut p, "a.className = 'off'; a.offsetWidth");
        p.run(Duration::from_millis(60));
        let all = "transitionrun::beforewidth,transitioncancel::beforewidth";
        assert_eq!(said(&mut p, "log.join()"), all);
    }

    #[test]
    fn what_was_there_when_the_page_was_loaded_is_not_new() {
        let mut p = page(
            "<style>p { transition: opacity 1s }</style><p id=a>x</p><script>var log = [];
             a.addEventListener('transitionrun', () => log.push('run'));
             addEventListener('load', () => a.style.opacity = 0)</script>",
        );
        p.run(Duration::from_millis(100));
        assert_eq!(said(&mut p, "log.join()"), "run");
    }

    #[test]
    fn what_leaves_the_page_moves_no_longer_and_what_is_new_does_not_yet() {
        let mut p = page(
            "<style>@keyframes a { to { left: 9px } }</style><div id=t></div><div id=u></div>",
        );
        let say = |p: &mut LivePage, code: &str| p.eval(code).unwrap_or_else(|e| format!("{e:?}"));
        say(
            &mut p,
            "var w = u, all = []; for (const k of ['animationcancel', 'transitioncancel', 'transitionrun'])
                 document.addEventListener(k, e => all.push(k), true);
             for (const e of [t, u]) for (const k of ['animationcancel', 'transitioncancel'])
                 e.addEventListener(k, () => e.isConnected || all.push(k));
             t.style.animation = 'a 100s';
             u.style.transition = 'opacity 100s'; getComputedStyle(u).opacity;
             u.style.opacity = 0; getComputedStyle(u).opacity",
        );
        p.run(Duration::from_millis(100));
        assert_eq!(say(&mut p, "all.join()"), "transitionrun");
        say(
            &mut p,
            "all = []; t.remove(); u.remove(); all.push('later')",
        );
        p.run(Duration::from_millis(100));
        let left = say(&mut p, "all.join()");
        assert_eq!(left, "later,animationcancel,transitioncancel");
        let new = say(
            &mut p,
            "document.body.append(w); w.style.opacity = .5; getComputedStyle(w).opacity",
        );
        assert_eq!(new, "0.5");
    }
    #[test]
    fn a_transition_keeps_its_way_and_ends_with_its_name() {
        let mut p = page(
            "<style>#a{transition:padding-left 100s -50s linear;padding-left:0}</style><p id=a>",
        );
        said(
            &mut p,
            "var got = [], at = () => Math.round(parseFloat(getComputedStyle(a).paddingLeft));
             for (const k of ['run', 'cancel'])
                 a.addEventListener('transition' + k, e => got.push(e.type + e.propertyName
                     + (e.animation instanceof CSSTransition)));
             at(); a.style.paddingLeft = '100px'; at()",
        );
        said(&mut p, "a.style.transition = 'padding 9s ease-in'; at()");
        assert_eq!(said(&mut p, "at()"), "50");
        p.run(Duration::from_millis(50));
        assert_eq!(said(&mut p, "a.style.transition = 'color 1s'; at()"), "100");
        p.run(Duration::from_millis(50));
        assert_eq!(
            said(&mut p, "got.join()"),
            "transitionrunpadding-lefttrue,transitioncancelpadding-lefttrue"
        );
    }
    #[test]
    fn a_change_that_only_waits_happens_after_that() {
        let mut p = page("<style>#a{width:9px;transition:width 0s 5s}</style><p id=a>");
        let now = "getComputedStyle(a).width";
        said(&mut p, now);
        assert_eq!(
            said(&mut p, &format!("a.style.width = '1px'; {now}")),
            "9px"
        );
    }
    #[test]
    fn a_name_that_is_also_another_word_is_read_back_as_that_name() {
        let mut p = page("<p id=a>");
        for (written, name, all) in [
            ("none forwards", "forwards", "none forwards"),
            ("1s 'a b'", "a\\ b", "1s a\\ b"),
            ("1s 'none'", "\"none\"", "1s \"none\""),
            ("b paused, 4 1s", "b, none", "paused b, 1s 4"),
        ] {
            let js = format!("a.style.animation = `{written}`; a.style.animationName");
            assert_eq!(said(&mut p, &js), name);
            assert_eq!(said(&mut p, "a.style.animation"), all);
            assert_eq!(said(&mut p, "getComputedStyle(a).animation"), all);
        }
        assert_eq!(said(&mut p, "a.style.animationDuration"), "auto, 1s");
        assert_eq!(
            said(&mut p, "getComputedStyle(a).animationDuration"),
            "0s, 1s"
        );
    }
    #[test]
    fn a_script_holds_ends_and_cancels_the_movements_of_style_sheets() {
        let mut p = page(
            "<style>@keyframes come { to { margin-left: 3px } }
             p { animation: come 20ms forwards }</style>
             <p id=a>x</p><p id=b>x</p><p id=c>x</p><script>var log = [];
             for (const kind of ['start', 'end', 'cancel'])
                 document.addEventListener('animation' + kind,
                     e => log.push(e.target.id + ' ' + kind));
             const of = e => e.getAnimations()[0];
             var held = of(a), ended = of(b), off = of(c);
             held.pause(); ended.finish(); off.cancel();
             const margin = e => getComputedStyle(e).marginLeft;
             log.push(margin(b), margin(c), c.getAnimations().length);</script>",
        );
        p.run(Duration::from_millis(100));
        assert_eq!(
            said(&mut p, "log.join()"),
            "3px,0px,0,a start,b start,b end,c cancel"
        );
        said(&mut p, "log = []; held.play(); off.play(); margin(c)");
        p.run(Duration::from_millis(200));
        assert_eq!(
            said(&mut p, "log.sort().join() + margin(c)"),
            "a end,c end,c start3px"
        );
        // A style that does not name it any more takes it away.
        said(
            &mut p,
            "a.style.animation = 'none'; log = [a.getAnimations().length]",
        );
        assert_eq!(said(&mut p, "log.join() + held.playState"), "0idle");
    }

    #[test]
    fn a_change_to_what_is_not_shown_takes_no_time() {
        let mut p = page(
            "<style>p { transition: opacity 10ms } .on { opacity: 0 }
             .off { display: none }</style><p id=a class=off>x</p>
             <script>var log = [];
             document.addEventListener('transitionend', () => log.push(1));</script>",
        );
        said(&mut p, "a.className = 'on'");
        p.run(Duration::from_millis(100));
        said(&mut p, "a.className = ''");
        p.run(Duration::from_millis(200));
        assert_eq!(said(&mut p, "log.length"), "1");
    }

    #[test]
    fn an_animation_is_heard_of_from_its_start_to_its_end() {
        let mut p = page(
            "<style>@keyframes a1 { to { opacity: 0 } }
             .on { animation: a1 60ms 2 5ms }</style><p id=a>x</p>
             <script>var log = [];
             for (const k of ['start', 'iteration', 'end', 'cancel'])
               document.addEventListener('animation' + k,
                 e => log.push(k + ' ' + e.animationName + ' ' + e.elapsedTime));</script>",
        );
        said(&mut p, "a.className = 'on'");
        p.run(Duration::from_millis(400));
        let log = "start a1 0,iteration a1 0.06,end a1 0.12";
        assert_eq!(said(&mut p, "log.join()"), log);
        // Taken away and given back it begins again.
        said(
            &mut p,
            "log = []; a.className = ''; a.offsetHeight; a.className = 'on'",
        );
        p.run(Duration::from_millis(400));
        assert_eq!(said(&mut p, "log.join()"), log);
        said(
            &mut p,
            "a.className = ''; a.offsetHeight; log = []; a.style.animation = 'a1 60ms -15ms'",
        );
        p.run(Duration::from_millis(400));
        let log = said(&mut p, "log.slice(-2).join()");
        assert_eq!(log, "start a1 0.015,end a1 0.06");
    }

    #[test]
    fn the_details_slot_can_animate_without_generated_text() {
        let mut p = page(
            "<style>@keyframes fade { to { opacity: 0 } }
             ::details-content { animation: fade 20ms }
             .off::details-content { display: none }
             </style><details id=a open><summary>s</summary>x</details>
             <details id=b class=off open><summary>hidden</summary>x</details>
             <div id=c>x</div>
             <script>var log = [];
             document.addEventListener('animationstart',
               e => log.push(e.target.id + e.pseudoElement));</script>",
        );
        p.run(Duration::from_millis(200));
        assert_eq!(said(&mut p, "log.join()"), "a::details-content");
    }

    #[test]
    fn only_what_is_in_the_page_is_heard_to_move() {
        let mut p = page(
            "<style>@keyframes a1 { to { opacity: 0 } }
             ::view-transition-new(x), ::view-transition-old(*) { animation: a1 20ms }
             p::before { animation: a1 20ms } .on::before { content: 'x' }
             </style><p id=a>x</p><p id=b class=on>x</p>
             <script>var log = [];
             document.addEventListener('animationstart',
               e => log.push(e.target.id + e.pseudoElement));</script>",
        );
        p.run(Duration::from_millis(200));
        assert_eq!(said(&mut p, "log.join()"), "b::before");
        said(&mut p, "a.className = 'on'");
        p.run(Duration::from_millis(200));
        assert_eq!(said(&mut p, "log.join()"), "b::before,a::before");
    }

    #[test]
    fn an_animation_with_other_times_goes_on_from_its_beginning() {
        let mut p = page(
            "<style>@keyframes a1 { to { opacity: 0 } }</style><p id=a>x</p>
             <script>var log = [];
             for (const k of ['start', 'iteration', 'end'])
               a.addEventListener('animation' + k, () => {
                 log.push(k); a.style.animationDelay = -100 * log.length + 's' });
             a.style.animation = 'a1 100s 2';</script>",
        );
        p.run(Duration::from_millis(400));
        assert_eq!(said(&mut p, "log.join()"), "start,iteration,end");
    }

    #[test]
    fn what_goes_on_for_ever_ends_with_whatever_hides_it_and_begins_anew_with_it() {
        let mut p = page(
            "<style>.h { display: none }</style><div id=a></div><div id=b class=h></div>
             <script>var log = [];
             for (const [n, e] of Object.entries({a, b})) {
                 const s = e.attachShadow({mode: 'open'});
                 s.innerHTML = '<style>@keyframes t { to { opacity: 0 } }' +
                     'i { animation: t 1s linear infinite }</style><p><i>x</i></p>';
                 const i = s.querySelector('i');
                 i.onanimationstart = () => log.push(n + ' begins');
                 i.onanimationcancel = () => log.push(n + ' ends');
             }
             var run = e => e.shadowRoot.querySelector('i').getAnimations().length;
             </script>",
        );
        let mut now = |code: &str| {
            said(&mut p, &format!("{code}; setTimeout(() => 0, 60); 0"));
            p.run(Duration::from_millis(90));
            said(&mut p, "log.splice(0).join() + ' ' + run(a) + run(b)")
        };
        assert_eq!(now("0"), "a begins 10");
        assert_eq!(now("a.className = 'h'"), "a ends 00");
        assert_eq!(
            now("a.className = b.className = ''"),
            "a begins,b begins 11"
        );
        assert_eq!(now("b.style.display = 'none'"), "b ends 10");
    }
    #[test]
    fn what_is_hidden_on_the_way_is_heard_to_stop() {
        let mut p = page(
            "<style>p { transition: opacity 9s }</style><p id=a>x</p>
             <script>var log = [];
             a.ontransitionstart = () => { a.style.display = 'none' };
             a.ontransitioncancel = e => log.push(e.propertyName);</script>",
        );
        said(&mut p, "a.style.opacity = 0");
        p.run(Duration::from_millis(400));
        assert_eq!(said(&mut p, "log.join()"), "opacity");
    }

    #[test]
    fn a_menu_that_hangs_on_a_ticked_box_is_heard_to_move() {
        let mut p = page(
            "<style>p { transition: transform 20ms } :checked ~ p { transform: translateX(9px) }
             </style><input type=checkbox id=a><p id=m>x</p>
             <script>var log = [];
             m.ontransitionend = e => log.push(e.propertyName + a.checked);</script>",
        );
        said(&mut p, "a.click()");
        p.run(Duration::from_millis(200));
        said(&mut p, "a.checked = false");
        p.run(Duration::from_millis(200));
        let all = said(&mut p, "log.join() + getComputedStyle(m).transform");
        assert_eq!(all, "transformtrue,transformfalsenone");
    }

    #[test]
    fn what_comes_into_view_comes_from_where_a_style_has_it() {
        let mut p = page(
            "<style>p, p::before { transition: width 100s steps(2, start) }
             p { width: 40px } p::before { content: ''; width: 9px }
             @starting-style { p { width: 0px } p::before { width: 1px } }
             .out { display: none } @starting-style { @layer a { .out { width: 2px } } }
             </style><p id=a></p><p id=b class=out></p>
             <script>const wide = (e, part) => getComputedStyle(e, part).width</script>",
        );
        // The page itself comes into view when it is shown for the first time.
        assert_eq!(said(&mut p, "wide(a) + wide(a, '::before')"), "20px5px");
        assert_eq!(said(&mut p, "wide(b)"), "40px");
        said(&mut p, "b.className = ''");
        assert_eq!(said(&mut p, "wide(b)"), "20px");
        said(
            &mut p,
            "var c = document.createElement('p'); document.body.append(c)",
        );
        assert_eq!(said(&mut p, "wide(c)"), "20px");
        said(&mut p, "a.style.width = '80px'");
        assert_eq!(said(&mut p, "wide(a)"), "50px");
    }
    #[test]
    fn what_a_container_brings_into_view_comes_from_somewhere_too() {
        let mut p = page(
            "<style>div { container-type: inline-size; width: 100px }
             p { width: 40px; transition: width 100s steps(2, start) }
             @container (width < 200px) { p { display: none } }
             @container (width > 300px) { @starting-style { p { width: 0px } } }
             </style><div id=a><p id=b></div>
             <script>const wide = () => getComputedStyle(b).width</script>",
        );
        said(&mut p, "a.offsetTop; a.style.width = '400px'");
        assert_eq!(said(&mut p, "wide()"), "20px");
        said(
            &mut p,
            "a.style.width = ''; wide(); a.style.width = '250px'",
        );
        assert_eq!(said(&mut p, "wide()"), "40px");
    }
    #[test]
    fn no_address_comes_of_an_attribute_on_the_way_to_another_value() {
        let mut p = page(
            "<style>@property --s { syntax: '<string>'; inherits: false; initial-value: 'x' }
             p { --s: attr(title); transition: --s 100s allow-discrete -90s;
             background-image: image-set(var(--s)) }
             @starting-style { p { --s: 'https://example.org/a.png' } }
             b { --s: 'https://example.org/a.png'; background-image: image-set(var(--s));
             transition: --s 100s allow-discrete -90s; display: block }
             @starting-style { b { --s: 'other.png' } }
             </style><p id=a title='https://example.org/secret.png'></p><b id=b></b>
             <script>const image = e => getComputedStyle(e).backgroundImage</script>",
        );
        assert_eq!(said(&mut p, "image(a) + a.getAnimations().length"), "none1");
        // What has nothing to do with an attribute is as good as ever, until
        // it has.
        assert_eq!(said(&mut p, "image(b).includes('a.png')"), "true");
        said(&mut p, "b.title = 'https://example.org/a.png'");
        said(&mut p, "b.style.setProperty('--s', 'attr(title)')");
        assert_eq!(said(&mut p, "image(b) + b.getAnimations().length"), "none1");
    }
    #[test]
    fn a_page_that_says_nothing_of_it_has_what_is_new_stand_where_it_is() {
        let mut p = page(
            "<style>p { transition: width 100s; width: 40px }</style><p id=a></p>
             <script>const wide = e => getComputedStyle(e).width</script>",
        );
        said(&mut p, "a.style.display = 'none'; a.offsetTop");
        said(&mut p, "a.style.display = ''");
        assert_eq!(said(&mut p, "wide(a) + a.getAnimations().length"), "40px0");
    }
    #[test]
    fn what_starts_from_the_values_around_it_goes_by_those_it_will_have() {
        let mut p = page(
            "<style>div { color: rgb(0, 100, 0) } p { color: rgb(0, 200, 0) }
             div, p { transition: color 100s steps(2, start) }
             @starting-style { div { color: rgb(0, 0, 0) } p { color: inherit } }
             </style><div id=a hidden><p id=b>",
        );
        said(&mut p, "a.offsetTop; a.hidden = false");
        assert_eq!(said(&mut p, "getComputedStyle(b).color"), "rgb(0, 150, 0)");
        assert_eq!(said(&mut p, "getComputedStyle(a).color"), "rgb(0, 50, 0)");
    }
    #[test]
    fn a_fold_goes_to_the_height_of_its_contents_and_back() {
        let mut p = page(
            "<style>#a { height: 0; overflow: hidden; transition: height 100s steps(2, start) }
             .open#a { height: auto } i { display: block; height: 60px }
             .words { interpolate-size: allow-keywords }</style>
             <div id=a><i></i></div>
             <script>const high = () => getComputedStyle(a).height</script>",
        );
        said(&mut p, "a.offsetTop; a.className = 'open'");
        // Only a page that asks for it has a word mixed with a length.
        assert_eq!(said(&mut p, "high()"), "60px");
        said(
            &mut p,
            "document.body.className = 'words'; a.className = ''; a.offsetTop",
        );
        assert_eq!(said(&mut p, "high()"), "30px");
        said(
            &mut p,
            "a.style.transition = 'none'; a.offsetTop; a.style.transition = ''; a.offsetTop",
        );
        said(&mut p, "a.className = 'open'");
        assert_eq!(said(&mut p, "high()"), "30px");
        // It is laid out as it is in the end all the same.
        assert_eq!(said(&mut p, "a.offsetHeight"), "60");
        assert_eq!(said(&mut p, "high()"), "30px");
    }
}
