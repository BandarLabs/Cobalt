//! Places where what scrolls comes to rest, by `scroll-snap-type` and
//! `scroll-snap-align`.
//!
//! A pane is asked for them after it was scrolled, and again after each layout
//! that may have moved what it rests at. Pages without such panes pay for
//! none of this.

use super::glide::{self, Pace};
use super::scroll::{self, length, Pane, SIDES};
use super::{flat_kids, Boxes};
use crate::layout;
use crate::page::{page, Page};
use kobo_dom::NodeId;
use kobo_js::{Res, Value, Vm};
use std::hash::{Hash, Hasher};
use std::rc::Rc;

/// What the styles of an element say about this.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Snap {
    /// `scroll-snap-type`, empty for `none`.
    pub kind: Rc<str>,
    /// `scroll-snap-align`, empty for `none`.
    pub align: Rc<str>,
    /// A scroll along may not go past it.
    pub always: bool,
}
/// One of the elements that a pane rests at.
#[derive(Clone, Copy)]
struct Held {
    n: NodeId,
    /// Where it began.
    from: f64,
    /// It has come there by a layout only, and does not count beside what was
    /// there before.
    late: bool,
}
/// What a pane rests at, and where that was.
#[derive(Default)]
pub struct Rests {
    at: (f64, f64),
    /// The elements across and down, and where they began.
    on: [Vec<Held>; 2],
    /// What the styles said then of where to rest, see [`Sight::said`].
    said: u64,
}
impl Rests {
    pub fn forget(&mut self, gone: &dyn Fn(NodeId) -> bool) {
        self.on.iter_mut().for_each(|l| l.retain(|o| !gone(o.n)));
    }
}
/// How a pane was scrolled.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Going {
    /// To a place.
    To,
    /// So far from where it was: it is to go on, and not back.
    By,
    /// On by as much as is seen, by somebody who reads: nothing between here and
    /// there is to be missed.
    Page,
}
impl Going {
    pub fn of(by: bool) -> Going {
        if by {
            Going::By
        } else {
            Going::To
        }
    }
}
/// A pane that a wheel moves. It goes as far as the wheel says and comes to
/// rest when that stands still: a turn is told in many small steps, and each
/// of them would have to lead back to where it began or on to the next place.
pub struct Turn {
    /// The element whose styles count for it.
    pub holder: NodeId,
    pane: Pane,
    /// Where it was when the turn began.
    from: (f64, f64),
    timer: u32,
}
impl Turn {
    pub fn is_of(&self, pane: Pane) -> bool {
        self.pane == pane
    }
}
/// A wheel that says nothing for so many milliseconds stands still.
const STILL: f64 = 150.0;
/// So many elements of a pane are places to rest at.
const MOST: usize = 500;
/// So many of them are kept in mind as those that it rests at.
const KEPT: usize = 32;

/// Something a pane may come to rest at.
struct Area {
    n: NodeId,
    /// From where to where it goes in all that the pane has, across and down.
    parts: [(f64, f64); 2],
    /// How far the pane is scrolled when it rests there.
    stops: [Option<f64>; 2],
    always: bool,
}
/// All about a pane that is needed to find its places.
struct Sight {
    areas: Vec<Area>,
    on: [bool; 2],
    must: bool,
    /// The way in which the lines of the pane follow each other.
    block: usize,
    /// How much is seen of what the pane has, and how much of that at each end
    /// does not count.
    size: [f64; 2],
    pads: [(f64, f64); 2],
    /// A number for all that the styles say of where to rest.
    said: u64,
    /// See [`Going::Page`].
    pages: bool,
}
type Found = Option<(f64, usize)>;

impl Boxes {
    /// Whether what scrolls around an element rests at it, across and down.
    pub(super) fn is_rested_at(&self, p: &Page, n: NodeId) -> [bool; 2] {
        if self.rests.is_empty() || self.snap(n).is_none_or(|s| s.align.is_empty()) {
            return [false; 2];
        }
        let pane = self.panes_around(p, n).into_iter().next();
        let pane = pane.and_then(|pane| holder(p, pane));
        let rests = pane.and_then(|h| self.rests.get(&h));
        rests.map_or([false; 2], |r| {
            [0, 1].map(|i| r.on[i].iter().any(|o| o.n == n))
        })
    }
}
/// The element whose styles count for a pane.
pub fn holder(p: &Page, pane: Pane) -> Option<NodeId> {
    match pane {
        Pane::Window(doc) => p.dom.document_element(doc),
        Pane::Element(n) => Some(n),
    }
}
fn look(vm: &mut Vm, pane: Pane) -> Option<Sight> {
    let p = page(vm);
    let h = holder(p, pane)?;
    let b = p.part_ref::<Boxes>()?;
    let kind = b.snap(h)?.kind.clone();
    if kind.is_empty() {
        return None;
    }
    // The lines of a page go as those of its body do.
    let body = match pane {
        Pane::Window(doc) => p.dom.body(doc),
        Pane::Element(_) => None,
    };
    let mode = b.dress(body.unwrap_or(h)).or_else(|| b.dress(h))?.look.mode;
    let mut words = kind.split(' ');
    let on = match words.next().unwrap_or("") {
        "both" => [true, true],
        "x" => [true, false],
        "y" => [false, true],
        "inline" => [!mode.vertical, mode.vertical],
        _ => [mode.vertical, !mode.vertical],
    };
    let must = words.next() == Some("mandatory");
    let room = scroll::room(p, pane)?;
    let size = scroll::room_of(p, pane);
    // From first to last in the order in which they are laid out.
    let mut found = Vec::new();
    let mut open = flat_kids(&p.dom, h);
    open.reverse();
    let b = p.part_ref::<Boxes>()?;
    while let Some(n) = open.pop().filter(|_| found.len() < MOST) {
        open.extend(flat_kids(&p.dom, n).into_iter().rev());
        // A text has the styles of what it is in.
        if p.dom.is_element(n)
            && b.snap(n).is_some_and(|s| !s.align.is_empty())
            && scroll::pane_around(p, n) == Some(pane)
        {
            found.push(n);
        }
    }
    let pad = SIDES.map(|s| {
        let all = size[usize::from(matches!(s, "top" | "bottom"))];
        length(vm, h, &format!("scroll-padding-{s}"), all)
    });
    let pads = [(pad[3], pad[1]), (pad[0], pad[2])];
    let mut areas = Vec::with_capacity(found.len());
    let mut said = std::hash::DefaultHasher::new();
    kind.hash(&mut said);
    for n in found {
        let more = SIDES.map(|s| length(vm, n, &format!("scroll-margin-{s}"), 0.0));
        let p = page(vm);
        let b = p.part_ref::<Boxes>()?;
        let up = matches!(pane, Pane::Element(_)).then_some(h);
        let (Some(r), Some(s), Some(d)) = (b.within(p, n, up), b.snap(n), b.dress(n)) else {
            continue;
        };
        let parts = [
            (r.x - more[3], r.x + r.width + more[1]),
            (r.y - more[0], r.y + r.height + more[2]),
        ];
        (n, &s.align).hash(&mut said);
        let mut words = s.align.split(' ');
        let block = words.next().unwrap_or("none");
        let along = words.next().unwrap_or(block);
        let stop = |i: usize| {
            let (from, end) = parts[i];
            let (first, last) = (pads[i].0, size[i] - pads[i].1);
            // What is larger than the pane is read from its own beginning.
            let mode = if end - from > last - first {
                d.look.mode
            } else {
                mode
            };
            let is_block = mode.vertical == (i == 0);
            let back = match is_block {
                true => mode.from_right,
                false => mode.reversed,
            };
            let to = match (if is_block { block } else { along }, back) {
                ("start", false) | ("end", true) => from - first,
                ("end", false) | ("start", true) => end - last,
                ("center", _) => (from + end - first - last) / 2.0,
                _ => return None,
            };
            Some(to.max(room[i].0).min(room[i].1))
        };
        areas.push(Area {
            n,
            parts,
            stops: [stop(0), stop(1)],
            always: s.always,
        });
    }
    Some(Sight {
        areas,
        on,
        must,
        block: usize::from(!mode.vertical),
        size,
        pads,
        said: said.finish(),
        pages: false,
    })
}
impl Sight {
    /// How long the part is in which things come to rest.
    fn port(&self, i: usize) -> f64 {
        self.size[i] - self.pads[i].0 - self.pads[i].1
    }
    fn is_seen(&self, a: &Area, i: usize, at: f64) -> bool {
        let (from, end) = a.parts[i];
        // What only touches the edge counts, as it may have no size at all.
        from <= at + self.size[i] - self.pads[i].1 && end >= at + self.pads[i].0
    }
    /// The place nearest to one where nothing but a part of this is seen, for
    /// what is larger than the pane: there one can stay and read.
    fn inside(&self, k: usize, i: usize, to: f64) -> Option<f64> {
        let (from, end) = self.areas[k].parts[i];
        let port = self.port(i);
        if end - from <= port {
            return None;
        }
        let first = to + self.pads[i].0;
        let (mut low, mut high) = (from, end);
        for (o, a) in self.areas.iter().enumerate() {
            let (f, e) = a.parts[i];
            if o == k || a.stops[i].is_none() || (f <= from && e >= end) {
                continue;
            }
            if f < first {
                low = low.max(e);
            } else {
                high = high.min(f);
            }
        }
        // Where two others are so near that one of them is always seen, the
        // pane begins where the first is over.
        let at = first.min(high - port).max(low);
        (at >= from && at + port <= end).then_some(at - self.pads[i].0)
    }
    /// Whether somebody who goes on to a place would never see all of something
    /// on the way there that can be seen at once.
    fn misses(&self, i: usize, from: f64, to: f64) -> bool {
        let seen = |x: f64| (x + self.pads[i].0, x + self.size[i] - self.pads[i].1);
        let (here, there) = (seen(from), seen(to));
        self.areas.iter().any(|a| {
            let (first, last) = a.parts[i];
            let within = |s: (f64, f64)| first >= s.0 && last <= s.1;
            let on_the_way = match to > from {
                true => first >= here.0 && last <= there.1,
                false => last <= here.1 && first >= there.0,
            };
            let fits = a.stops[i].is_some() && last - first <= self.port(i);
            fits && on_the_way && !within(here) && !within(there)
        })
    }
    /// The place nearest to one, across or down. `other` is where the pane is
    /// the other way; `with` has to stay in sight. `from` is where a scroll
    /// begins that is to go on.
    fn nearest(
        &self,
        i: usize,
        to: f64,
        other: f64,
        with: Option<usize>,
        from: Option<f64>,
    ) -> Found {
        let mut best: Found = None;
        let mut held: Found = None;
        for (k, a) in self.areas.iter().enumerate() {
            let Some(stop) = a.stops[i] else { continue };
            if !self.is_seen(a, 1 - i, other) {
                continue;
            }
            let fits = |s: f64| with.is_none_or(|w| self.is_seen(&self.areas[w], i, s));
            let ahead = |s: f64| from.is_none_or(|f| (s - f) * (to - f) > 0.0);
            let near = |s: f64| self.must || (s - to).abs() < self.size[i] / 3.0;
            if let Some(f) = from.filter(|_| a.always && ahead(stop) && fits(stop)) {
                let far = |s: f64| (s - f).abs();
                if far(stop) < far(to) && held.is_none_or(|h| far(stop) < far(h.0)) {
                    held = Some((stop, k));
                }
            }
            let way = |s: f64| (s - to).abs();
            for at in [Some(stop), self.inside(k, i, to)].into_iter().flatten() {
                if !ahead(at) || !fits(at) || !near(at) {
                    continue;
                }
                if self.pages && from.is_some_and(|f| self.misses(i, f, at)) {
                    continue;
                }
                let closer =
                    |b: (f64, usize)| way(at) < way(b.0) || (way(at) == way(b.0) && at < b.0);
                if best.is_none_or(closer) {
                    best = Some((at, k));
                }
            }
        }
        held.or(best)
    }
    /// Where to come to rest both ways.
    fn rest(&self, to: [f64; 2], from: Option<[f64; 2]>) -> [f64; 2] {
        let goes = |i: usize| self.on[i] && from.is_none_or(|f| f[i] != to[i]);
        let ask = |i: usize, other: f64, with: Option<usize>| {
            if !goes(i) {
                return None;
            }
            let on = self.nearest(i, to[i], other, with, from.map(|f| f[i]));
            // Past the last one it goes back to that.
            on.or_else(|| self.nearest(i, to[i], other, with, None))
        };
        self.both(to, [ask(0, to[1], None), ask(1, to[0], None)], None, ask)
    }
    /// Two places that go together: what the pane rests at across has to be in
    /// sight down there, and the other way round.
    fn both(
        &self,
        to: [f64; 2],
        found: [Found; 2],
        first: Option<usize>,
        ask: impl Fn(usize, f64, Option<usize>) -> Found,
    ) -> [f64; 2] {
        let at = |f: Found, i: usize| f.map_or(to[i], |f| f.0);
        if let [Some(x), Some(y)] = found {
            let (a, b) = (&self.areas[x.1], &self.areas[y.1]);
            if !(self.is_seen(a, 1, y.0) && self.is_seen(b, 0, x.0)) {
                // The one that is nearer stays, if nobody knows better.
                let nearer = usize::from((y.0 - to[1]).abs() < (x.0 - to[0]).abs());
                let i = first.unwrap_or(nearer);
                let first = [x, y][i];
                let second = at(ask(1 - i, first.0, Some(first.1)), 1 - i);
                return if i == 0 {
                    [first.0, second]
                } else {
                    [second, first.0]
                };
            }
        }
        if let ([None, None], Some(all)) = (found, self.out_of_sight(to)) {
            return all;
        }
        [at(found[0], 0), at(found[1], 1)]
    }
    /// The nearest thing to rest at where none is in sight across or down, for
    /// a pane that always has to rest at one. Going there both ways at once
    /// brings it into sight.
    fn out_of_sight(&self, to: [f64; 2]) -> Option<[f64; 2]> {
        if !self.must || self.on != [true; 2] {
            return None;
        }
        let places = self.areas.iter().filter_map(|a| {
            let at = [0, 1].map(|i| a.stops[i].unwrap_or(to[i]));
            (a.stops != [None; 2]).then_some(at)
        });
        let far = |at: &[f64; 2]| (at[0] - to[0]).hypot(at[1] - to[1]);
        places.min_by(|a, b| far(a).total_cmp(&far(b)))
    }
    /// Where to go after a layout, for one that rested at something: it goes
    /// after that as long as it is there, across and down on its own.
    fn again(&self, p: &mut Page, now: [f64; 2], was: &Rests) -> [f64; 2] {
        let old = |i: usize, k: usize| was.on[i].iter().find(|o| o.n == self.areas[k].n);
        let still = |i: usize, k: usize| {
            let a = &self.areas[k];
            // Whether it is in sight the other way is seen to once it is known
            // which of two matters more.
            let there = self.on[i] && a.stops[i].is_some();
            there && old(i, k).is_some_and(|o| !o.late)
        };
        let mut words = [(false, false); 2];
        let found = [0, 1].map(|i| {
            let all: Vec<usize> = (0..self.areas.len()).filter(|&k| still(i, k)).collect();
            let (word, k) = self.lead(p, &all, |k| still(0, k) && still(1, k))?;
            words[i] = word;
            // One that has not moved may be read on where it is.
            let has_moved = old(i, k).is_none_or(|o| o.from != self.areas[k].parts[i].0);
            let stays = !has_moved && self.inside(k, i, now[i]) == Some(now[i]);
            let to = if stays {
                now[i]
            } else {
                self.areas[k].stops[i]?
            };
            let near = self.must || (to - now[i]).abs() < self.size[i] / 3.0;
            near.then_some((to, k))
        });
        let is_known = found.iter().any(Option::is_some);
        let ask = |i: usize, other: f64, with: Option<usize>| {
            let on = self.on[i];
            on.then(|| self.nearest(i, now[i], other, with, None))?
        };
        let [x, y] = found;
        let x = x.or_else(|| ask(0, y.map_or(now[1], |f| f.0), y.map(|f| f.1)));
        let y = y.or_else(|| ask(1, x.map_or(now[0], |f| f.0), x.map(|f| f.1)));
        let first = match words[0] == words[1] {
            true => self.block,
            false => usize::from(words[1] > words[0]),
        };
        // Of two that it has never rested at the nearer one is as good as any.
        self.both(now, [x, y], is_known.then_some(first), ask)
    }
    /// The one of several things a pane rests at that it follows: what the
    /// reader is in, then what the address points at, then what lies in the
    /// others, then what stands in place both ways.
    /// Also says whether it is one of the first two.
    fn lead(
        &self,
        p: &mut Page,
        all: &[usize],
        both: impl Fn(usize) -> bool,
    ) -> Option<((bool, bool), usize)> {
        let focus = crate::focus::focused(p);
        let dom = &p.dom;
        let holds = |up: NodeId, n: NodeId| dom.ancestors(n).any(|a| a == up);
        let mut best: Option<([bool; 4], usize)> = None;
        for &k in all {
            let n = self.areas[k].n;
            let key = [
                focus.is_some_and(|f| f == n || holds(n, f)),
                crate::select::is_target(dom, n),
                !all.iter().any(|&o| o != k && holds(n, self.areas[o].n)),
                both(k),
            ];
            if best.is_none_or(|b| key > b.0) {
                best = Some((key, k));
            }
        }
        best.map(|(key, k)| ((key[0], key[1]), k))
    }
    /// What it rests at here.
    fn rests(&self, at: (f64, f64), was: Option<&Rests>) -> Rests {
        let now = [at.0, at.1];
        let on = [0, 1].map(|i| {
            let here = |a: &&Area| {
                let stands = a.stops[i].is_some_and(|s| (s - now[i]).abs() < 1.0);
                self.on[i] && stands && self.is_seen(a, 1 - i, now[1 - i])
            };
            let all = self.areas.iter().filter(here).take(KEPT);
            let old = |n: NodeId| was?.on[i].iter().find(|o| o.n == n);
            let hold = |a: &Area| Held {
                n: a.n,
                from: a.parts[i].0,
                late: old(a.n).is_none_or(|o| o.late),
            };
            let mut all: Vec<Held> = all.map(hold).collect();
            if all.iter().all(|h| h.late) {
                all.iter_mut().for_each(|h| h.late = false);
            }
            all
        });
        let said = self.said;
        Rests { at, on, said }
    }
}
/// Moves a pane as a wheel says. True if it has moved.
pub fn turned(vm: &mut Vm, pane: Pane, by: (f64, f64)) -> bool {
    glide::stop(vm, pane);
    let p = page(vm);
    let holder = holder(p, pane).filter(|h| {
        let b = p.part_ref::<Boxes>();
        b.is_some_and(|b| b.snaps.contains(h))
    });
    let Some(holder) = holder else {
        return scroll::go_by(vm, pane, by);
    };
    let from = scroll::position(p, pane);
    let to = (from.0 + by.0, from.1 + by.1);
    if !scroll::put(vm, pane, to) {
        return false;
    }
    let last = page(vm).part::<Boxes>().turn.take();
    if let Some(last) = &last {
        crate::task::cancel(vm, last.timer);
    }
    let from = match last {
        Some(t) if t.pane == pane => t.from,
        Some(t) => {
            settle(vm, &t);
            from
        }
        None => from,
    };
    let timer = crate::task::after(vm, STILL, is_still, Value::UNDEFINED);
    page(vm).part::<Boxes>().turn = Some(Turn {
        holder,
        pane,
        from,
        timer,
    });
    true
}
fn is_still(vm: &mut Vm, _: Value) -> Res<()> {
    if let Some(t) = page(vm).part::<Boxes>().turn.take() {
        layout::refresh_for_script(vm);
        settle(vm, &t);
    }
    Ok(())
}
/// Has what a wheel has moved come to rest, further on than where it began.
fn settle(vm: &mut Vm, t: &Turn) {
    let to = scroll::position(page(vm), t.pane);
    if Pace::Smooth.is_smooth(vm, t.pane) {
        if let Some((_, to)) = place_from(vm, t.pane, to, Some(t.from), Going::By) {
            glide::begin(vm, t.pane, to);
        }
    } else {
        rest(vm, t.pane, to, Some(t.from), Going::By);
    }
    // It has come to its end, also when it stays here.
    page(vm).tasks.draw();
}
/// Scrolls a pane to where it comes to rest when it is to go to a place. True
/// if anything has moved, `None` for one that rests anywhere.
pub fn go(vm: &mut Vm, pane: Pane, to: (f64, f64), how: Going) -> Option<bool> {
    let p = page(vm);
    let now = scroll::position(p, pane);
    end_turn(vm, pane);
    rest(vm, pane, to, (how != Going::To).then_some(now), how)
}
/// Whoever says where a pane is to go has the last word.
fn end_turn(vm: &mut Vm, pane: Pane) {
    let turn = &mut page(vm).part::<Boxes>().turn;
    if let Some(t) = turn.take_if(|t| t.pane == pane) {
        crate::task::cancel(vm, t.timer);
    }
}
/// Where a pane would come to rest that is to go to a place. `None` for one
/// that rests anywhere.
pub fn place(vm: &mut Vm, pane: Pane, to: (f64, f64), how: Going) -> Option<(f64, f64)> {
    let now = scroll::position(page(vm), pane);
    end_turn(vm, pane);
    let from = (how != Going::To).then_some(now);
    place_from(vm, pane, to, from, how).map(|(_, to)| to)
}
fn place_from(
    vm: &mut Vm,
    pane: Pane,
    to: (f64, f64),
    from: Option<(f64, f64)>,
    how: Going,
) -> Option<(Sight, (f64, f64))> {
    let mut sight = look(vm, pane)?;
    sight.pages = how == Going::Page;
    let [x, y] = sight.rest([to.0, to.1], from.map(|f| [f.0, f.1]));
    Some((sight, (x, y)))
}
/// Comes to rest at the place that is nearest to one.
pub(super) fn rest_at(vm: &mut Vm, pane: Pane, to: (f64, f64)) -> bool {
    rest(vm, pane, to, None, Going::To).is_some()
}
fn rest(
    vm: &mut Vm,
    pane: Pane,
    to: (f64, f64),
    from: Option<(f64, f64)>,
    how: Going,
) -> Option<bool> {
    let (sight, to) = place_from(vm, pane, to, from, how)?;
    let moved = scroll::put(vm, pane, to);
    let p = page(vm);
    let (h, at) = (holder(p, pane)?, scroll::position(p, pane));
    let rests = sight.rests(at, None);
    p.part::<Boxes>().rests.insert(h, rests);
    Some(moved)
}
/// Somebody wants a pane to be where it is, and with it all that is there.
pub fn stays(p: &mut Page, pane: Pane) {
    let Some(h) = holder(p, pane).filter(|_| p.part_ref::<Boxes>().is_some()) else {
        return;
    };
    if let Some(r) = p.part::<Boxes>().rests.get_mut(&h) {
        r.on.iter_mut().flatten().for_each(|o| o.late = false);
    }
}
/// Whether there are panes that a layout may move while somebody looks: after
/// what they rest at, or back to the end of what they hold. Where nothing is seen to move, the next picture is soon enough.
pub fn is_any(p: &Page) -> bool {
    let b = p.part_ref::<Boxes>().filter(|_| p.options.glides);
    b.is_some_and(|b| !b.snaps.is_empty() || !b.scrolls.is_empty())
}
/// After a layout, each pane that rested at something goes after it.
pub fn follow(vm: &mut Vm) {
    let Some(b) = page(vm).part_ref::<Boxes>() else {
        return;
    };
    if b.snaps.is_empty() {
        return;
    }
    // What moves just now comes to rest when it has moved.
    let moves = b.turn.as_ref().map(|t| t.holder);
    let mut all: Vec<NodeId> = b.snaps.iter().copied().collect();
    all.retain(|n| Some(*n) != moves);
    all.sort_unstable();
    let mut is_first = false;
    for h in all {
        let p = page(vm);
        let doc = p.dom.node(h).doc;
        let pane = match p.dom.document_element(doc) == Some(h) {
            true => Pane::Window(doc),
            false => Pane::Element(h),
        };
        if glide::is_on(p, pane) {
            continue;
        }
        let connected = p.dom.node(h).connected;
        let Some(sight) = connected.then(|| look(vm, pane)).flatten() else {
            let b = page(vm).part::<Boxes>();
            if !b.snap(h).is_some_and(|s| !s.kind.is_empty()) {
                b.snaps.remove(&h);
                b.rests.remove(&h);
            }
            continue;
        };
        let p = page(vm);
        let now = scroll::position(p, pane);
        let was = p.part::<Boxes>().rests.remove(&h);
        is_first |= was.is_none();
        // The reader goes through the page on their own, and is not to be
        // taken back whenever something in it changes.
        let at = was.as_ref().map_or((0.0, 0.0), |w| w.at);
        if pane != Pane::Window(p.main_doc()) || at == now {
            let none = Rests::default();
            let [x, y] = sight.again(p, [now.0, now.1], was.as_ref().unwrap_or(&none));
            // What a layout has moved it stays with, as if nothing had happened.
            // Only a new wish of the styles is a scroll that may be watched, and
            // not the one that a pane begins with.
            let is_new = match &was {
                Some(w) => w.said != sight.said,
                None => now != (0.0, 0.0),
            };
            if (x, y) != now && is_new && Pace::Auto.is_smooth(vm, pane) {
                glide::begin(vm, pane, (x, y));
            } else {
                scroll::put(vm, pane, (x, y));
            }
        }
        let p = page(vm);
        let at = scroll::position(p, pane);
        let rests = sight.rests(at, was.as_ref());
        p.part::<Boxes>().rests.insert(h, rests);
    }
    // Styles may have asked before anything rested. Later on they hear of it
    // at the next frame.
    if is_first && super::asks_scrolling(page(vm)) {
        super::tell_scrolling(vm);
    }
}
