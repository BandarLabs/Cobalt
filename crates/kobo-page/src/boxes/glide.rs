//! What a script has scrolled "smoothly", which gets there by and by.
//!
//! Only a program whose screen can show it asks for this, see
//! [`Options::glides`](crate::Options::glides). Without that everything is
//! where it is to go at once, and no frame is drawn for the way there.

use super::scroll::{self, Pane};
use super::{snap, Boxes};
use crate::conv;
use crate::layout;
use crate::page::{page, Page, Part};
use kobo_dom::NodeId;
use kobo_js::{Marker, Obj, RealmId, Res, Value, Vm};
use std::any::Any;

/// How something is to be scrolled.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Pace {
    /// As `scroll-behavior` of what is scrolled says.
    Auto,
    AtOnce,
    Smooth,
}
impl Pace {
    /// The `behavior` of the options of a script.
    pub fn of(vm: &mut Vm, options: Value) -> Res<Pace> {
        let Some(v) = conv::member(vm, options, "behavior")? else {
            return Ok(Pace::Auto);
        };
        match &*vm.to_text(v)?.to_string() {
            "auto" => Ok(Pace::Auto),
            "instant" => Ok(Pace::AtOnce),
            "smooth" => Ok(Pace::Smooth),
            _ => Err(vm.type_error("There is no such behavior.")),
        }
    }
    pub fn is_smooth(self, vm: &mut Vm, pane: Pane) -> bool {
        if !page(vm).options.glides || self == Pace::AtOnce {
            return false;
        }
        let holder = snap::holder(page(vm), pane);
        let says = |vm: &mut Vm, h| crate::css::value(vm, h, "scroll-behavior") == "smooth";
        self == Pace::Smooth || holder.is_some_and(|h| says(vm, h))
    }
}

struct Glide {
    /// Counts all there were.
    id: u64,
    pane: Pane,
    from: (f64, f64),
    to: (f64, f64),
    began: f64,
}
/// What a script waits for: a promise, and the glides that it is about.
struct Hope {
    promise: Obj,
    realm: RealmId,
    of: Vec<u64>,
}
#[derive(Default)]
pub struct Glides {
    all: Vec<Glide>,
    made: u64,
    hopes: Vec<Hope>,
    /// Those that the call of a script is about that is just being done.
    named: Option<Vec<u64>>,
    /// Where the program was asked to scroll the page to on the way, and when.
    /// It may say later that it has done so.
    asked: Vec<((i32, i32), f64)>,
}
impl Part for Glides {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        for h in &self.hopes {
            m.value(h.promise.into());
        }
    }
    fn nodes(&self) -> Vec<NodeId> {
        let node = |g: &Glide| match g.pane {
            Pane::Window(n) | Pane::Element(n) => n,
        };
        self.all.iter().map(node).collect()
    }
}
/// A program that has not said within so many milliseconds that it has scrolled
/// somewhere never will.
const LATE: f64 = 500.0;
/// So many of its answers are waited for.
const ASKED: usize = 64;

fn known(p: &Page) -> Option<&Glides> {
    p.part_ref::<Glides>()
}
/// Where a pane is going, or else where it is.
pub fn bound_for(p: &Page, pane: Pane) -> (f64, f64) {
    let all = known(p).map_or(&[][..], |g| &g.all);
    let on = all.iter().find(|g| g.pane == pane);
    on.map_or_else(|| scroll::position(p, pane), |g| g.to)
}
pub fn is_on(p: &Page, pane: Pane) -> bool {
    known(p).is_some_and(|g| g.all.iter().any(|g| g.pane == pane))
}
/// Sends a pane on its way, if there is any. One that goes there already goes
/// on: a page may ask for the same again and again.
pub fn begin(vm: &mut Vm, pane: Pane, to: (f64, f64)) -> bool {
    let all = known(page(vm)).map_or(&[][..], |g| &g.all);
    let same = all.iter().find(|g| g.pane == pane && g.to == to);
    if let Some(id) = same.map(|g| g.id) {
        if let Some(named) = &mut page(vm).part::<Glides>().named {
            named.push(id);
        }
        return true;
    }
    stop(vm, pane);
    let p = page(vm);
    let (from, began) = (scroll::position(p, pane), p.time());
    if from == to {
        return false;
    }
    let g = p.part::<Glides>();
    g.made += 1;
    if let Some(named) = &mut g.named {
        named.push(g.made);
    }
    g.all.push(Glide {
        id: g.made,
        pane,
        from,
        to,
        began,
    });
    p.tasks.draw();
    true
}
/// A pane stays where it is, as somebody has scrolled it meanwhile.
pub fn stop(vm: &mut Vm, pane: Pane) {
    if !is_on(page(vm), pane) {
        return;
    }
    let all = &mut page(vm).part::<Glides>().all;
    if let Some(i) = all.iter().position(|g| g.pane == pane) {
        let id = all.remove(i).id;
        is_over(vm, id, true);
        // Whoever waits for its end hears of it in the next frame.
        page(vm).tasks.draw();
    }
}
/// What is in the page has moved, and with it the place that it goes to.
pub fn shift(p: &mut Page, pane: Pane, down: f64) {
    if !is_on(p, pane) {
        return;
    }
    let all = p.part::<Glides>().all.iter_mut();
    for g in all.filter(|g| g.pane == pane) {
        g.from.1 += down;
        g.to.1 += down;
    }
}
/// Goes a little further with all of them, at the start of a frame.
pub fn step(vm: &mut Vm) {
    if known(page(vm)).is_none_or(|g| g.all.is_empty()) {
        return;
    }
    layout::refresh_for_script(vm);
    let now = page(vm).time();
    let all = &page(vm).part::<Glides>().all;
    let all: Vec<_> = { all.iter().map(|g| (g.id, g.pane, g.from, g.to, g.began)) }.collect();
    for (id, pane, from, to, began) in all {
        if scroll::room(page(vm), pane).is_none() {
            stop(vm, pane);
            continue;
        }
        let far = (to.0 - from.0).abs().max((to.1 - from.1).abs());
        // Further takes longer, but nobody wants to wait for the end of a book.
        let long = (far.sqrt() * 14.0).clamp(150.0, 600.0);
        let t = ((now - began) / long).clamp(0.0, 1.0);
        if t < 1.0 {
            // Slowly on its way, and slowly at its end.
            let part = t * t * (3.0 - 2.0 * t);
            let at = |a: f64, b: f64| (a + (b - a) * part).round();
            go(vm, pane, (at(from.0, to.0), at(from.1, to.1)));
            continue;
        }
        page(vm).part::<Glides>().all.retain(|g| g.id != id);
        // What it is to rest at may have moved meanwhile.
        if !snap::rest_at(vm, pane, to) {
            go(vm, pane, to);
        }
        is_over(vm, id, false);
    }
    if !page(vm).part::<Glides>().all.is_empty() {
        page(vm).tasks.draw();
    }
}
fn go(vm: &mut Vm, pane: Pane, to: (f64, f64)) {
    let p = page(vm);
    if pane != Pane::Window(p.main_doc()) {
        scroll::put(vm, pane, to);
        return;
    }
    // Whoever follows an address is kept there if the page grows meanwhile.
    crate::keeping::while_busy(vm, |vm| scroll::put(vm, pane, to));
    let p = page(vm);
    let (at, now) = (scroll::position(p, pane), p.time());
    let asked = &mut p.part::<Glides>().asked;
    if asked.len() >= ASKED {
        asked.remove(0);
    }
    asked.push(((at.0 as i32, at.1 as i32), now));
}
/// Whether the program only says that it has done what it was asked for on the
/// way. Anything else is its reader, who has the last word.
pub fn is_answer(vm: &mut Vm, (x, y): (f64, f64)) -> bool {
    if known(page(vm)).is_none_or(|g| g.asked.is_empty()) {
        return false;
    }
    let now = page(vm).time();
    let asked = &mut page(vm).part::<Glides>().asked;
    asked.retain(|a| now - a.1 < LATE);
    match asked.iter().rposition(|a| a.0 == (x as i32, y as i32)) {
        Some(i) => {
            asked.drain(..=i);
            true
        }
        None => {
            asked.clear();
            false
        }
    }
}

/// What a script gets for having something scrolled: a promise that is kept
/// once all that it has sent on its way is there, or somebody else has scrolled
/// it.
pub fn promised(vm: &mut Vm, run: impl FnOnce(&mut Vm) -> Res<()>) -> Res<Value> {
    page(vm).part::<Glides>().named = Some(Vec::new());
    let done = run(vm);
    let g = page(vm).part::<Glides>();
    let mut of = g.named.take().unwrap_or_default();
    of.retain(|&i| g.all.iter().any(|g| g.id == i));
    done?;
    if of.is_empty() {
        let o = conv::dict(vm, &[("interrupted", Value::FALSE)]);
        return Ok(crate::streams::resolved(vm, o.into()).into());
    }
    let (promise, realm) = (vm.new_promise(), vm.realm());
    let hopes = &mut page(vm).part::<Glides>().hopes;
    hopes.push(Hope { promise, realm, of });
    Ok(promise.into())
}
fn is_over(vm: &mut Vm, id: u64, interrupted: bool) {
    let hopes = &mut page(vm).part::<Glides>().hopes;
    let mut due = Vec::new();
    hopes.retain_mut(|h| {
        let had = h.of.len();
        h.of.retain(|&o| o != id);
        let is_due = h.of.len() < had && (interrupted || h.of.is_empty());
        if is_due {
            due.push((h.promise, h.realm));
        }
        !is_due
    });
    let mark = vm.mark();
    for &(promise, _) in &due {
        vm.root(promise.into());
    }
    for (promise, realm) in due {
        if vm.has_realm(realm) {
            vm.in_realm(realm, |vm| {
                let o = conv::dict(vm, &[("interrupted", Value::from(interrupted))]);
                vm.resolve_promise(promise, o.into());
            });
        }
    }
    vm.release(mark);
}
/// Whether an element, or the window that its document has, is still being
/// scrolled by this, by a wheel or by a finger. Then it has not come to its end.
pub fn is_moving(p: &Page, pane: Pane) -> bool {
    let turns = p.part_ref::<Boxes>().and_then(|b| b.turn.as_ref());
    is_on(p, pane) || turns.is_some_and(|t| t.is_of(pane)) || crate::pan::is_held(p, pane)
}
