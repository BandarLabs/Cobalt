//! Animations that go by scrolling, from one frame to the next.
//!
//! They are where scrolling is, so they are painted where they are and not as
//! they end, provided that the program shows movement: elsewhere the styles
//! show the keyframe where the most is to be seen, see [`crate::css::motion`],
//! and only scripts that ask are told how far one is.

use crate::animation::{self, playing};
use crate::css::cascade::{self, Key};
use crate::css::decl::{commas, words, Block, Decl, Holds, Name, Val};
use crate::css::motion;
use crate::css::moving;
use crate::css::objects::SharedBlock;
use crate::page::{page, Page, Part};
use crate::timelines::{self, Axis, Kind};
use kobo_dom::NodeId;
use kobo_js::{Marker, Obj, Res, Value, Vm};
use std::any::Any;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

#[derive(Default)]
struct Driven {
    /// A style has an animation go by something else than the clock.
    is_on: bool,
    /// A script has changed one since they were painted last.
    is_stale: bool,
    /// Some are held between two keyframes by a script, or were a moment ago.
    holds: bool,
    /// What the elements look like by those that go by scrolling.
    seen: HashMap<Key, SharedBlock>,
    /// What an animation of a style was doing when its events were told last:
    /// its stage and its round.
    told: Vec<(Obj, i8, f64)>,
    /// Which elements have timelines with names, and what this was found with.
    names: Option<(State, Rc<[Named]>)>,
}
/// The state of the page and its sheets.
type State = (u64, u64, (u64, u32, u32));
/// What an element says of timelines with names.
struct Named {
    n: NodeId,
    scrolls: Rc<str>,
    views: Rc<str>,
    scope: Rc<str>,
}
impl Part for Driven {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, _: &mut Marker) {}
    fn freed(&mut self, gone: &dyn Fn(NodeId) -> bool) {
        self.seen.retain(|k, _| !gone(k.0));
        self.names = None;
    }
    fn swept(&mut self, m: &Marker) {
        self.told.retain(|t| m.has_object(t.0));
    }
}

/// A style of the page names a timeline, so frames have to look at scrolling
/// from here on.
pub fn wanted(vm: &mut Vm) {
    let p = page(vm);
    if p.options.glides && !p.part::<Driven>().is_on {
        p.part::<Driven>().is_on = true;
        p.tasks.draw();
    }
}
/// Whether frames have to look at anything here, or for it.
pub fn is_any(p: &Page) -> bool {
    timelines::is_any(p) || p.options.glides && crate::css::decl::has_timelines()
}
/// What an element and its pseudo-elements look like by scrolling.
pub fn seen(p: &Page, n: NodeId) -> Vec<(u16, SharedBlock)> {
    let Some(d) = p.part_ref::<Driven>().filter(|d| !d.seen.is_empty()) else {
        return Vec::new();
    };
    let own = d.seen.iter().filter(|(k, _)| k.0 == n);
    let mut all: Vec<_> = own.map(|(k, b)| (k.1, b.clone())).collect();
    all.sort_by_key(|x| x.0);
    all
}

/// Looks at where scrolling is now. This is done when a frame begins, and once
/// more before it is drawn if there is `more` since: a timeline that is new
/// by then has said nothing yet.
pub fn in_frame(vm: &mut Vm, more: bool) -> Res<()> {
    if !is_any(page(vm)) {
        return Ok(());
    }
    let ready = |vm: &mut Vm| {
        crate::layout::refresh_for_script(vm);
        if page(vm).part::<Driven>().is_on {
            motion::listened(vm, "animation");
            motion::follow_all(vm);
        }
        resolve(vm);
    };
    if crate::boxes::giving_way(vm, ready).is_none() {
        page(vm).tasks.draw();
        return Ok(());
    }
    let seen = timelines::look_at_all(vm, more);
    if more && seen.is_empty() {
        catch_up(vm);
        return Ok(());
    }
    let mut all = animation::driven(vm);
    if more {
        // For the others scrolling is where it was when the frame began.
        all.retain(|&o| animation::timeline_of(vm, o).is_some_and(|t| seen.contains(&t)));
    }
    let mark = vm.mark();
    for &o in &all {
        vm.root(o.into());
    }
    let done = go_by(vm, &all);
    vm.release(mark);
    done
}
fn go_by(vm: &mut Vm, all: &[Obj]) -> Res<()> {
    playing::follow_all(vm, all)?;
    for &o in all {
        tell(vm, o);
    }
    // Those that a script or a style has put an end to.
    let told = &page(vm).part::<Driven>().told;
    let gone: Vec<Obj> = told.iter().map(|t| t.0).collect();
    // Scripts may have changed what there is.
    let all = animation::driven(vm);
    for o in gone.into_iter().filter(|o| !all.contains(o)) {
        tell(vm, o);
        page(vm).part::<Driven>().told.retain(|t| t.0 != o);
    }
    if page(vm).options.glides {
        paint(vm, &all);
    }
    Ok(())
}
/// A script has one that goes by scrolling do something else, which is to be
/// seen as soon as somebody looks.
pub fn changed(p: &mut Page) {
    if p.options.glides {
        p.part::<Driven>().is_stale = true;
        p.tasks.draw();
    }
}
/// Hears whether any animation is held where a script has sent it. Nothing is
/// drawn anew while one stands still, so it can be seen exactly where it is,
/// and what is in its element goes by that. `by_style` where the styles are
/// being looked at, after which the page is drawn without being told.
pub fn held(p: &mut Page, is_held: bool, by_style: bool) {
    if !is_held && !p.part_ref::<Driven>().is_some_and(|d| d.holds) {
        return;
    }
    let d = p.part::<Driven>();
    (d.is_stale, d.holds) = (true, true);
    if !by_style {
        p.tasks.draw();
    }
}
/// Paints them again if a script has changed any.
pub fn catch_up(vm: &mut Vm) {
    if page(vm).part_ref::<Driven>().is_some_and(|d| d.is_stale) {
        let all = match page(vm).options.glides {
            true => animation::driven(vm),
            false => Vec::new(),
        };
        paint(vm, &all);
    }
}
fn paint(vm: &mut Vm, all: &[Obj]) {
    let mut all = all.to_vec();
    let holds = page(vm).part::<Driven>().holds;
    page(vm).part::<Driven>().is_stale = false;
    if holds {
        let held = animation::held_ones(vm);
        page(vm).part::<Driven>().holds = !held.is_empty();
        all.extend(held);
    }
    // What each element has to say something of.
    let mut of: Vec<(Key, Vec<Name>)> = Vec::new();
    for o in all {
        if playing::progress(vm, o.into()).is_none() {
            continue;
        }
        let Some((k, names)) = animation::is_about(vm, o) else {
            continue;
        };
        let i = of.iter().position(|x| x.0 == k).unwrap_or_else(|| {
            of.push((k, Vec::new()));
            of.len() - 1
        });
        for name in names {
            let name = match name {
                Name::Long(p) => Name::Long(crate::css::style::physical_of(vm, k, p)),
                name => name,
            };
            if !of[i].1.contains(&name) {
                of[i].1.push(name);
            }
        }
    }
    let old = std::mem::take(&mut page(vm).part::<Driven>().seen);
    let mut now: HashMap<Key, SharedBlock> = HashMap::new();
    let mut stirred: Vec<NodeId> = Vec::new();
    for (k, names) in of {
        let mut list = Vec::new();
        for name in names {
            if let Some(v) = moving::so_far(vm, k, &name) {
                list.push(Decl {
                    name,
                    val: Val::Text(v),
                    important: false,
                });
            }
        }
        let same = old.get(&k).filter(|b| b.borrow().list == list);
        let block = match same {
            Some(b) => b.clone(),
            None => {
                stirred.push(k.0);
                let holds = Holds::Keyframe;
                Rc::new(RefCell::new(Block { list, holds }))
            }
        };
        now.insert(k, block);
    }
    stirred.extend(old.keys().filter(|k| !now.contains_key(k)).map(|k| k.0));
    page(vm).part::<Driven>().seen = now;
    if !stirred.is_empty() {
        stirred.sort_unstable();
        stirred.dedup();
        crate::boxes::restyled(page(vm), &stirred);
    }
}
/// Has the events of an animation of a style sent that scrolling has brought to
/// another stage.
fn tell(vm: &mut Vm, o: Obj) {
    let Some((k, name)) = animation::name_in_style(vm, o) else {
        return;
    };
    const NONE: i8 = -2;
    let waits = playing::is_waiting(vm, o.into());
    let at = playing::so_far(vm, o.into()).filter(|_| !waits);
    let now = at.and_then(|(mut times, time, goes_back)| {
        times.is_open = playing::is_at_edge(vm, o.into());
        let time = time?;
        let round = times.round(time, goes_back).unwrap_or(0.0);
        Some((times.stage(time, goes_back), round, times))
    });
    let told = &mut page(vm).part::<Driven>().told;
    let (stage, round) = now.as_ref().map_or((NONE, 0.0), |x| (x.0, x.1));
    let old = told.iter().position(|t| t.0 == o);
    let (_, was, was_round) = old.map_or((o, NONE, 0.0), |i| told.swap_remove(i));
    told.push((o, stage, round));
    // Seconds have no meaning on such a way, but its ends can be told apart.
    let (length, one) = now.map_or((0.0, 0.0), |x| (x.2.length(), x.2.duration));
    let kinds: &[(&'static str, f64)] = match (was, stage) {
        (a, b) if a == b && b != 0 => &[],
        (NONE | -1, 0) => &[("animationstart", 0.0)],
        (NONE | -1, 1) => &[("animationstart", 0.0), ("animationend", length)],
        (0, -1) => &[("animationend", 0.0)],
        (0, 1) => &[("animationend", length)],
        (1, 0) => &[("animationstart", length)],
        (1, -1) => &[("animationstart", length), ("animationend", 0.0)],
        (0, 0) if round != was_round => &[("animationiteration", round * one)],
        (0, NONE) => &[("animationcancel", 0.0)],
        _ => &[],
    };
    for (kind, elapsed) in kinds {
        motion::plan_now(vm, k, kind, &name, elapsed / 1e3);
    }
}

// ---- Which timeline a style means ----

/// Finds the timelines that styles speak of, and gives them to their
/// animations.
pub fn resolve(vm: &mut Vm) {
    if !motion::has_driven(vm) {
        return;
    }
    // Which box scrolls around another one is known once they are laid out.
    crate::layout::refresh_for_script(vm);
    for (k, o, text) in motion::driven(vm) {
        let kind = kind_of(vm, k, &text);
        let timeline = match kind {
            Some(kind) => {
                // One without a name belongs to its animation alone.
                let own = (!text.starts_with("--")).then_some(k);
                timelines::of_style(vm, kind, own).into()
            }
            None if text == "none" => Value::NULL,
            None => timelines::of_style(vm, Kind::Nowhere, None).into(),
        };
        vm.root(timeline);
        animation::goes_by(vm, o, timeline);
    }
}
/// What `animation-timeline` says, for something with that animation. `None`
/// where there is no such timeline.
fn kind_of(vm: &mut Vm, k: Key, text: &str) -> Option<Kind> {
    let inner = |name: &str| text.strip_prefix(name)?.strip_suffix(')');
    if let Some(args) = inner("scroll(") {
        let args = words(args.trim());
        let axis = args.iter().find_map(|w| Axis::read(w));
        let which = |w: &str| args.iter().any(|a| a == w);
        // A pseudo-element is in its element, which may be what scrolls.
        let n = if which("root") {
            let doc = page(vm).dom.node(k.0).doc;
            crate::geometry::scroller(vm, doc)
        } else if which("self") {
            Some(k.0).filter(|_| k.1 == 0)
        } else if k.1 != 0 && timelines::holds(vm, k.0) {
            Some(k.0)
        } else {
            timelines::around(vm, k.0)
        };
        return Some(Kind::Scroll(n, axis.unwrap_or(Axis::Block)));
    }
    if let Some(args) = inner("view(") {
        let args = words(args.trim());
        let axis = args.iter().find_map(|w| Axis::read(w));
        let rest: Vec<&str> = args
            .iter()
            .filter(|w| Axis::read(w).is_none())
            .map(|w| &**w)
            .collect();
        let insets = timelines::pair(&rest.join(" "));
        return Some(Kind::View(k.0, axis.unwrap_or(Axis::Block), insets));
    }
    if !text.starts_with("--") {
        return None;
    }
    // The nearest element around it that has one of that name, or that says
    // that such a name is about what is in it.
    let mut at = Some(k.0);
    while let Some(n) = at {
        let own = Named::of(vm, n);
        if let Some(kind) = own.as_ref().and_then(|o| o.timeline(vm, text)) {
            return Some(kind);
        }
        if own.is_some_and(|o| o.is_scope_of(text)) {
            return last_in(vm, Some(n), text);
        }
        at = cascade::above(vm, (n, 0)).map(|k| k.0);
    }
    last_in(vm, None, text)
}
/// The last element in the page with a timeline of a name that belongs to a
/// scope, or to none.
fn last_in(vm: &mut Vm, scope: Option<NodeId>, name: &str) -> Option<Kind> {
    let all = names(vm);
    for x in all.iter().rev() {
        let Some(kind) = x.timeline(vm, name) else {
            continue;
        };
        let mut at = Some(x.n);
        let mut around = None;
        while let Some(n) = at {
            if all.iter().any(|y| y.n == n && y.is_scope_of(name)) {
                around = Some(n);
                break;
            }
            at = cascade::above(vm, (n, 0)).map(|k| k.0);
        }
        if around == scope {
            return Some(kind);
        }
    }
    None
}
/// All the elements that say something of timelines with names, in order.
fn names(vm: &mut Vm) -> Rc<[Named]> {
    let sheets = cascade::sheets_now(vm);
    let p = page(vm);
    let state = (p.dom.version, p.states, sheets);
    if let Some((s, all)) = &p.part::<Driven>().names {
        if *s == state {
            return all.clone();
        }
    }
    let mut out = Vec::new();
    let doc = p.main_doc();
    let mut open: Vec<NodeId> = p.dom.document_element(doc).into_iter().collect();
    while let Some(n) = open.pop() {
        if !page(vm).dom.is_element(n) {
            continue;
        }
        out.extend(Named::of(vm, n));
        // What is not shown has no boxes that could be scrolled or seen.
        if &*cascade::named(vm, (n, 0), "display") != "none" {
            let from = open.len();
            open.extend(crate::boxes::flat_kids(&page(vm).dom, n));
            open[from..].reverse();
        }
    }
    let out: Rc<[Named]> = out.into();
    page(vm).part::<Driven>().names = Some((state, out.clone()));
    out
}
impl Named {
    /// `None` for an element that says nothing of this, as most.
    fn of(vm: &mut Vm, n: NodeId) -> Option<Named> {
        if !cascade::has_timeline(vm, n) {
            return None;
        }
        let text = |vm: &mut Vm, name| cascade::named(vm, (n, 0), name);
        Some(Named {
            n,
            scrolls: text(vm, "scroll-timeline-name"),
            views: text(vm, "view-timeline-name"),
            scope: text(vm, "timeline-scope"),
        })
    }
    fn is_scope_of(&self, name: &str) -> bool {
        &*self.scope == "all" || commas(&self.scope).contains(&name)
    }
    /// The timeline of a name on this element. One that goes by how far it is
    /// scrolled comes before one that goes by where it is.
    fn timeline(&self, vm: &mut Vm, name: &str) -> Option<Kind> {
        let at = |all: &str| commas(all).iter().rposition(|x| *x == name);
        let nth = |vm: &mut Vm, name: &str, i: usize| {
            let all = cascade::named(vm, (self.n, 0), name);
            let all = commas(&all);
            all[i % all.len().max(1)].to_string()
        };
        let axis = |t: String| Axis::read(&t).unwrap_or(Axis::Block);
        if let Some(i) = at(&self.scrolls) {
            let axis = axis(nth(vm, "scroll-timeline-axis", i));
            return Some(Kind::Scroll(Some(self.n), axis));
        }
        let i = at(&self.views)?;
        let axis = axis(nth(vm, "view-timeline-axis", i));
        let insets = timelines::pair(&nth(vm, "view-timeline-inset", i));
        Some(Kind::View(self.n, axis, insets))
    }
}
