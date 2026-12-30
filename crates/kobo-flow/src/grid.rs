//! Grids: how large their tracks are, and the items in them.
//!
//! Sizes that go along lines come first, since how high something is depends
//! on how wide it may be. In all pairs here columns come before rows; `ways`
//! says which side of the page that is.

use crate::block::grows_past_shape;
use crate::columns::{self, Row, Seat, Seats};
use crate::places::{follow_names, told_names, Given, Plan, Span};
use crate::style::{
    AlignContent, AlignItems, Ident, Len, Look, Most, Overflow, Track, Tracks, Which,
};
use crate::tracks::{is_share, Way};
use crate::{Ask, Edges, Flow, Got, Id, Kind, Room};
use std::rc::Rc;

mod lanes;
mod wants;

/// A track while its size is looked for.
#[derive(Clone, Copy, Debug)]
struct Slot {
    track: Track,
    base: f32,
    limit: f32,
    /// Nothing holds it at its limit for now.
    grows: bool,
    planned: f32,
    touched: bool,
    empty: bool,
}
impl Load {
    /// What there is around it beside its own margins.
    fn more(&self) -> f32 {
        self.edge[0] + self.edge[1] + self.shim.map_or(0.0, |s| s.1)
    }
}
impl Slot {
    fn part(&self) -> f32 {
        match self.track.most {
            Most::Part(p) => p,
            _ => 0.0,
        }
    }
    fn is_part(&self) -> bool {
        matches!(self.track.most, Most::Part(_))
    }
    /// Its least size comes from what is in it.
    fn by_contents(&self) -> bool {
        !matches!(self.track.least, Len::Px(_) | Len::Part(_) | Len::Math(_))
    }
    /// So does its largest.
    fn up_to_contents(&self) -> bool {
        match self.track.most {
            Most::Is(l) => !matches!(l, Len::Px(_) | Len::Part(_) | Len::Math(_)),
            Most::Part(_) => false,
            Most::Fit(_) => true,
        }
    }
    /// It wants to be as large as its contents can be.
    fn up_to_most(&self) -> bool {
        self.up_to_contents() && self.track.most != Most::Is(Len::MinContent)
    }
    /// How large it is as far as that is known, for its base or its limit.
    fn now(&self, limits: bool) -> f32 {
        if limits && self.limit.is_finite() {
            self.limit
        } else {
            self.base
        }
    }
    /// The size its contents may give it at the most.
    fn cap(&self) -> f32 {
        match self.track.most {
            Most::Fit(Len::Px(x)) => x.max(self.base),
            _ => f32::INFINITY,
        }
    }
}
/// What an item asks of the tracks it stands in.
#[derive(Clone, Debug)]
struct Load {
    id: Id,
    span: Span,
    /// Padding, borders and gaps of the grids it is in between here and there,
    /// before it and after it.
    edge: [f32; 2],
    /// How wide the columns are that it stands in, once they are known.
    area: f32,
    /// The height of its row, where that says how wide it is.
    tall: Option<f32>,
    /// The same for one whose lines run across the columns.
    turned: Option<f32>,
    /// Where it stands on the same line as others: whether that is counted from
    /// the end of its tracks, and how far it goes in from there.
    shim: Option<(bool, f32)>,
    /// The grid it is an item of is this one, not one within.
    is_own: bool,
    /// Just this much, whatever is in it.
    fixed: Option<f32>,
    both: Option<[f32; 2]>,
    floor: Option<f32>,
}
/// What the room is that tracks are sized for.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Goal {
    /// This much.
    Is(f32),
    /// As much as they want, and what is over is not known.
    Open,
    Least,
    Most,
}
/// A grid that is being laid out.
pub(crate) struct Frame {
    id: Id,
    look: Rc<Look>,
    pub plan: Plan,
    gap: [f32; 2],
    /// Sizes of its tracks, once they are known.
    pub sizes: [Vec<f32>; 2],
    /// What it has from the grid around it.
    given: [Option<Rc<Given>>; 2],
    /// The room there is for its rows, if that is known.
    high: Option<f32>,
    /// What spreading the tracks out adds to their gaps, once that is known.
    more: [f32; 2],
    /// The room there is the way items follow each other in lanes, if that is
    /// known, and how far in each of them stands there and how long it is.
    stack_room: Option<f32>,
    /// Its tracks are as large as they would be without anything in them.
    bare: bool,
    at_in_stack: Vec<[f32; 2]>,
    /// Items of grids within that stand on lines with others.
    shims: [Vec<(Id, (bool, f32))>; 2],
}
impl Frame {
    /// How much less than nothing some tracks are that come from the grid
    /// around this one.
    pub fn short(&self, i: usize, span: Span) -> f32 {
        let all = self.given[i]
            .as_ref()
            .and_then(|g| g.short.get(span.range()));
        all.map_or(0.0, |s| s.iter().sum())
    }
}
/// How a grid was laid out: where its tracks begin within its padding box, and
/// how large they are.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Lines {
    pub at: [Vec<f32>; 2],
    pub sizes: [Vec<f32>; 2],
    /// How much sooner a track ends than it begins, for those that have more
    /// taken away than there is of them.
    short: [Vec<f32>; 2],
    /// Where the first track would begin, from the edge of the padding at the
    /// start.
    from: [f32; 2],
    /// The names of the lines that were asked for.
    pub(crate) names: [Vec<Vec<Ident>>; 2],
    /// How many tracks come before the first that was asked for.
    pub lead: [usize; 2],
    /// How often those came that come as often as there is room.
    times: [usize; 2],
    /// The tracks are those of the grid around this one.
    pub follows: [bool; 2],
}

fn is_named(l: Len) -> bool {
    matches!(l, Len::Px(_) | Len::Part(_) | Len::Math(_))
}
/// The gaps between some tracks. There are none around those that are empty.
fn gaps(slots: &[Slot], span: Span, gap: f32) -> f32 {
    let n = slots[span.range()].iter().filter(|s| !s.empty).count();
    gap * n.saturating_sub(1) as f32
}
/// Shares out what an item asks for beyond what its tracks have.
fn share(
    slots: &mut [Slot],
    load: &Load,
    need: f32,
    gap: f32,
    limits: bool,
    takes: impl Fn(&Slot) -> bool,
    beyond: impl Fn(&Slot) -> bool,
) {
    let range = load.span.range();
    let among = &slots[range.clone()];
    // Those that take a part of what is left are the ones to give way.
    let parts = among.iter().any(Slot::is_part);
    let takes = |s: &Slot| !s.empty && takes(s) && (!parts || s.is_part());
    let all: Vec<usize> = range.clone().filter(|&i| takes(&slots[i])).collect();
    if all.is_empty() {
        return;
    }
    for &i in &all {
        slots[i].touched = true;
    }
    let have: f32 = slots[range].iter().map(|s| s.now(limits)).sum();
    let mut left = need - have - gaps(slots, load.span, gap);
    if left <= 0.0 {
        return;
    }
    let sum: f32 = all.iter().map(|&i| slots[i].part()).sum();
    let weight = |s: &Slot| if parts && sum > 0.0 { s.part() } else { 1.0 };
    let room = |s: &Slot| {
        let limit = match limits {
            true if s.grows || s.limit.is_infinite() => f32::INFINITY,
            _ => s.limit,
        };
        let cap = if limits { s.cap() } else { f32::INFINITY };
        (limit.min(cap) - s.now(limits)).max(0.0)
    };
    let mut added = vec![0.0f32; all.len()];
    let mut fill = |left: &mut f32, among: &[usize], room: &dyn Fn(&Slot) -> f32| {
        let mut open: Vec<usize> = among.to_vec();
        while *left > 0.001 && !open.is_empty() {
            let total: f32 = open.iter().map(|&n| weight(&slots[all[n]])).sum();
            if total <= 0.0 {
                return;
            }
            let each = *left / total;
            // The ones that come to their limits first take less than their
            // share, and the rest is shared again.
            let step = open.iter().fold(each, |step, &n| {
                let s = &slots[all[n]];
                let w = weight(s);
                if w > 0.0 {
                    step.min((room(s) - added[n]).max(0.0) / w)
                } else {
                    step
                }
            });
            for &n in &open {
                let more = step * weight(&slots[all[n]]);
                added[n] += more;
                *left -= more;
            }
            let before = open.len();
            open.retain(|&n| room(&slots[all[n]]) - added[n] > 0.001);
            if open.len() == before && step >= each {
                return;
            }
        }
    };
    let everyone: Vec<usize> = (0..all.len()).collect();
    fill(&mut left, &everyone, &room);
    if left > 0.001 {
        let mut some: Vec<usize> = everyone.clone();
        some.retain(|&n| beyond(&slots[all[n]]));
        if some.is_empty() {
            some = everyone;
        }
        let open = |s: &Slot| match limits {
            true => (s.cap() - s.now(true)).max(0.0),
            false => f32::INFINITY,
        };
        fill(&mut left, &some, &open);
    }
    for (&i, more) in all.iter().zip(added) {
        slots[i].planned = slots[i].planned.max(more);
    }
}
/// Gives all tracks what was planned for them.
fn settle(slots: &mut [Slot], limits: bool, marks: bool) {
    for s in slots {
        if std::mem::take(&mut s.touched) {
            if limits {
                marks.then(|| s.grows = s.limit.is_infinite());
                s.limit = s.now(true) + s.planned;
            } else {
                s.base += s.planned;
            }
        }
        s.planned = 0.0;
        s.limit = s.limit.max(s.base);
    }
}
/// How much one part is, where some tracks take parts of a room.
fn one_part(slots: &[Slot], span: Span, room: f32, gap: f32) -> f32 {
    let among = &slots[span.range()];
    let room = room - gaps(slots, span, gap);
    let mut stays: Vec<bool> = among.iter().map(|s| !s.is_part() || s.empty).collect();
    loop {
        let (mut left, mut parts) = (room, 0.0);
        for (s, stays) in among.iter().zip(&stays) {
            match stays {
                true => left -= s.base,
                false => parts += s.part(),
            }
        }
        let one = (left / f32::max(parts, 1.0)).max(0.0);
        let mut again = false;
        for (s, stays) in among.iter().zip(&mut stays) {
            // One whose contents need more than its part is not one of them.
            if !*stays && s.base > one * s.part() + 0.001 {
                (*stays, again) = (true, true);
            }
        }
        if !again {
            return one;
        }
    }
}

impl Flow {
    /// The styles for the tracks and whether items are stretched over them.
    fn tracks_of(look: &Look) -> Rc<Tracks> {
        look.tracks.clone().unwrap_or_default()
    }
    /// Which sides of the page columns and rows are counted along.
    fn ways(look: &Look) -> [usize; 2] {
        [look.mode.line(), look.mode.block()]
    }
    /// For the columns and the rows of the grid around another one: which of its
    /// own go the same way along the page, and whether it counts those from the
    /// other end. The same holds the other way round.
    fn facing(own: &Look, around: &Look) -> [(usize, bool); 2] {
        let (back, up) = (Self::turned(own), Self::turned(around));
        let first = own.mode.line();
        Self::ways(around).map(|axis| (usize::from(first != axis), back[axis] != up[axis]))
    }
    /// The same as `follows`, but for the columns and the rows of the grid that
    /// a box is in.
    pub(crate) fn follows_around(&self, id: Id) -> [bool; 2] {
        let own = self.follows(id);
        let n = self.node(id);
        match self.nodes.get(n.parent as usize) {
            Some(up) if own != [false; 2] => Self::facing(&n.look, &up.look).map(|(k, _)| own[k]),
            _ => [false; 2],
        }
    }
    /// The directions in which a box takes its tracks from the grid it is in.
    fn follows(&self, id: Id) -> [bool; 2] {
        let n = self.node(id);
        let is_inside = |up: Id| self.nodes.get(up as usize).map(|n| &n.look);
        match (&n.look.tracks, is_inside(n.parent)) {
            (Some(t), Some(up))
                if n.look.display.is_grid()
                    && up.display.is_grid()
                    && !n.look.is_out()
                    && !matches!(n.kind, Kind::Replaced(_)) =>
            {
                let mut follows = [t.columns.follows, t.rows.follows];
                // There are no tracks along the lanes, neither here nor there.
                let there = Self::stacks(up).map(|s| Self::facing(&n.look, up)[s].0);
                for stack in [there, Self::stacks(&n.look)].into_iter().flatten() {
                    follows[stack] = false;
                }
                follows
            }
            _ => [false; 2],
        }
    }
    fn given(&self, id: Id) -> [Option<Rc<Given>>; 2] {
        let follows = self.follows(id);
        if follows == [false; 2] {
            return [None, None];
        }
        let given = self.given.get(&id).cloned().unwrap_or_default();
        let mut i = 0;
        given.map(|g| {
            i += 1;
            g.filter(|_| follows[i - 1])
        })
    }
    fn frame(
        &mut self,
        id: Id,
        rooms: [(Option<f32>, f32); 2],
        given: &[Option<Rc<Given>>; 2],
    ) -> Frame {
        let items = self.track_items(id);
        let look = self.node(id).look.clone();
        let gap = std::array::from_fn(|i| match &given[i] {
            Some(g) if look.gap[1 - i].is_auto() => g.gap,
            // Shares of what is not known yet are nothing.
            _ => self
                .len(look.gap[1 - i], Some(rooms[i].0.unwrap_or(0.0)))
                .unwrap_or(0.0)
                .max(0.0),
        });
        let plan = self.plan(&look, &items, rooms, gap, given);
        let mut frame = Frame {
            id,
            look,
            plan,
            gap,
            sizes: std::array::from_fn(|i| {
                given[i].as_ref().map_or(Vec::new(), |g| g.sizes.clone())
            }),
            given: given.clone(),
            high: rooms[1].0,
            more: [0.0; 2],
            stack_room: None,
            bare: false,
            at_in_stack: Vec::new(),
            shims: Default::default(),
        };
        let mut early = [false; 2];
        // Where the styles alone say how large all tracks are, grids within are
        // told so at once. They may be asked how wide they are before the rows
        // are sized, and that can depend on how high those are.
        for (i, early) in early.iter_mut().enumerate() {
            if let (true, Some(all)) = (frame.sizes[i].is_empty(), self.fixed(&frame, i)) {
                frame.sizes[i] = all;
                *early = true;
            }
        }
        for n in 0..frame.plan.items.len() {
            self.hand_down(&frame, n);
        }
        for (sizes, early) in frame.sizes.iter_mut().zip(early) {
            if early {
                sizes.clear();
            }
        }
        frame
    }
    /// The sizes of all tracks, if nothing in them or around them can make them
    /// larger or smaller than their styles say.
    fn fixed(&self, f: &Frame, i: usize) -> Option<Vec<f32>> {
        if f.given[i].is_some() || f.plan.empty[i].contains(&true) {
            return None;
        }
        let one = |t: &Track| match (t.least, t.most) {
            // One that may be larger than its least takes what room there is.
            (Len::Px(a), Most::Is(Len::Px(b))) if a >= b => Some(a.max(0.0)),
            _ => None,
        };
        f.plan.tracks[i].iter().map(one).collect()
    }
    /// Tells a grid within a grid about the tracks they share.
    fn hand_down(&mut self, f: &Frame, n: usize) {
        let (id, spans) = f.plan.items[n];
        let follows = self.follows(id);
        if follows == [false; 2] {
            return;
        }
        let e = self.edges(id, None);
        let own = self.node(id).look.clone();
        let ways = Self::ways(&own);
        let facing = Self::facing(&own, &f.look);
        let new = std::array::from_fn(|k| {
            follows[k].then(|| {
                // Its columns may be the rows here, and its first the last one.
                let (i, is_back) = facing[k];
                let span = spans[i];
                let lead = f.plan.lead[i];
                let is_nameless =
                    f.plan.stack == Some(1 - i) && f.plan.nameless.get(n).copied().unwrap_or(false);
                let name = |l: usize| {
                    let l = l.checked_sub(lead).filter(|_| !is_nameless)?;
                    f.plan.names[i].get(l).cloned()
                };
                let names = (span.at..=span.end()).map(|l| name(l).unwrap_or_default());
                let mut names: Vec<_> = names.collect();
                if is_back {
                    names.reverse();
                }
                let mut given = Given {
                    names,
                    sizes: Vec::new(),
                    short: Vec::new(),
                    count: span.len,
                    gap: f.gap[i] + f.more[i],
                    shims: match f.given[i].as_ref().filter(|_| f.shims[i].is_empty()) {
                        Some(g) => g.shims.clone(),
                        None => f.shims[i].clone(),
                    },
                };
                if is_back {
                    // What was counted from one end is counted from the other.
                    given.shims.iter_mut().for_each(|s| s.1 .0 = !s.1 .0);
                }
                if let Some(sizes) = f.sizes[i].get(span.range()) {
                    let look = &self.node(id).look;
                    let side = self.ends(look, &e, ways[k]);
                    let track_area = sizes.iter().sum::<f32>()
                        + f.gap[i] * sizes.len().saturating_sub(1) as f32
                        - f.short(i, span);
                    let content = (track_area - side[0] - side[1]).max(0.0);
                    let own = self
                        .len(look.gap[1 - k], Some(content))
                        .filter(|_| !look.gap[1 - k].is_auto());
                    let half = own.map_or(0.0, |own| (f.gap[i] + f.more[i] - own) / 2.0);
                    given.sizes = sizes.to_vec();
                    if is_back {
                        given.sizes.reverse();
                    }
                    let last = span.len - 1;
                    for (n, s) in given.sizes.iter_mut().enumerate() {
                        let at = match is_back {
                            true => span.end() - 1 - n,
                            false => span.at + n,
                        };
                        *s -= f.short(i, Span { at, len: 1 });
                        *s += if n > 0 { half } else { -side[0] };
                        *s += if n < last { half } else { -side[1] };
                        given.short.push((-*s).max(0.0));
                        *s = s.max(0.0);
                    }
                }
                Rc::new(given)
            })
        });
        let mut new: [Option<Rc<Given>>; 2] = new;
        // Until the sizes are looked for again, those of the last time stand.
        if let Some(old) = self.given.get(&id) {
            for (new, old) in new.iter_mut().zip(old) {
                if let (Some(n), Some(o)) = (&new, old) {
                    let is_same = n.names == o.names && n.count == o.count;
                    if n.sizes.is_empty() && is_same {
                        *new = Some(o.clone());
                    }
                }
            }
        }
        if self.given.get(&id) != Some(&new) {
            self.given.insert(id, new);
            self.node_mut(id).forget();
        }
    }
    /// What a box has around its contents, before and after them.
    fn ends(&self, look: &Look, e: &Edges, axis: usize) -> [f32; 2] {
        let inner = e.inner();
        let all: [f32; 4] = std::array::from_fn(|i| inner[i] + e.margin[i]);
        let ends = match axis {
            0 => [all[3], all[1]],
            _ => [all[0], all[2]],
        };
        match Self::turned(look)[axis] {
            true => [ends[1], ends[0]],
            false => ends,
        }
    }
    /// Along which sides of the page things go backwards.
    pub(crate) fn turned(look: &Look) -> [bool; 2] {
        let m = look.mode;
        match m.vertical {
            true => [m.from_right, m.reversed],
            false => [m.reversed, false],
        }
    }
    /// What there is in some tracks, those in grids within included.
    fn loads(&mut self, f: &Frame, i: usize) -> Vec<Load> {
        if f.bare {
            return Vec::new();
        }
        let mut out = Vec::with_capacity(f.plan.items.len());
        let ways = Self::ways(&f.look);
        let places = f
            .plan
            .items
            .iter()
            .enumerate()
            .flat_map(|(n, &(id, spans))| {
                let starts = f.starts(n, i, spans[i]);
                starts.into_iter().map(move |at| {
                    let mut spans = spans;
                    spans[i].at = at;
                    (id, spans)
                })
            });
        for (id, spans) in places {
            let area = match i {
                // Along lanes there is as much room as there is.
                1 if f.plan.stack == Some(0) => Some(f.stack_room.unwrap_or(f32::INFINITY)),
                1 => self.area(f, 0, spans[0]),
                _ => None,
            };
            let area = area.unwrap_or(0.0);
            let is_told = area.is_finite().then_some(area);
            // One whose lines run across the columns is as wide as its lines are
            // deep, and that depends on how high its rows are.
            let turns = i == 0 && self.node(id).look.mode.line() != ways[0];
            let turned = match turns {
                true => self
                    .area(f, 1, spans[1])
                    .or_else(|| self.guess(f, spans[1])),
                false => None,
            };
            let tall = match i {
                0 if !turns => self.tall_of(f, id, spans[1]),
                _ => None,
            };
            let mut load = Load {
                id,
                span: spans[i],
                edge: [0.0; 2],
                area,
                tall,
                turned,
                shim: None,
                is_own: true,
                fixed: None,
                both: None,
                floor: None,
            };
            if !self.follows_around(id)[i] {
                out.push(load);
                continue;
            }
            // What is in a grid that follows this one stands in these tracks,
            // and the grid itself takes no more than its edges.
            let e = self.edges(id, is_told);
            let [before, after] = self.ends(&f.look, &e, ways[i]);
            load.fixed = Some(before + after);
            // Edge tracks must accommodate their part of a subgrid's
            // decoration even when no child occupies the outermost track.
            if load.span.len > 1 {
                for (at, edge) in [(load.span.at, before), (load.span.end() - 1, after)] {
                    if edge > 0.0 {
                        out.push(Load {
                            span: Span { at, len: 1 },
                            fixed: Some(edge),
                            is_own: false,
                            ..load.clone()
                        });
                    }
                }
            }
            out.push(load);
            let given = self.given(id);
            // Its rows may be the columns here. How much room it has the other way
            // is known where that has been sized before.
            let (k, is_back) = Self::facing(&self.node(id).look, &f.look)[i];
            let room = match (i, k) {
                (1, _) => is_told,
                (_, 1) => self
                    .area(f, 1, spans[1])
                    .or_else(|| self.guess(f, spans[1])),
                _ => None,
            };
            let beside = ways[1 - i];
            let edge = e.inner_along(beside) + e.margin_along(beside);
            let room = room.map(|a| (a - edge).max(0.0));
            let mut rooms = [(None, 0.0); 2];
            rooms[1 - k].0 = room;
            let inner = self.deeper(4, |flow| {
                let mut sub = flow.frame(id, rooms, &given);
                if k == 1 && sub.sizes[0].is_empty() {
                    let goal = room.map_or(Goal::Open, Goal::Is);
                    sub.sizes[0] = flow.size_tracks(&sub, 0, goal, [0.0, f32::INFINITY], &mut []);
                    // Grids in this one that have its columns go on from there.
                    for n in 0..sub.plan.items.len() {
                        flow.hand_down(&sub, n);
                    }
                }
                let half = match flow.node(id).look.gap[1 - k].is_auto() {
                    true => 0.0,
                    false => (sub.gap[k] - f.gap[i]) / 2.0,
                };
                (flow.loads(&sub, k), half)
            });
            let (inner, half) = inner;
            for mut l in inner {
                if is_back {
                    l.span.at = spans[i].len.saturating_sub(l.span.end());
                    l.edge.swap(0, 1);
                }
                if k != i {
                    // What was known of its other side is said in other words.
                    let is_down = self.node(l.id).look.mode.line() != ways[0];
                    let beside = match k {
                        1 => Some(l.area).filter(|a| a.is_finite()),
                        _ => l.turned,
                    };
                    l.tall = None;
                    l.turned = beside.filter(|_| i == 0 && is_down);
                    l.area = beside.filter(|_| i == 1).unwrap_or(f32::INFINITY);
                }
                let first = l.span.at == 0;
                let last = l.span.end() == spans[i].len;
                l.edge[0] += if first { before } else { half };
                l.edge[1] += if last { after } else { half };
                l.span.at += spans[i].at;
                l.is_own = false;
                out.push(l);
            }
        }
        out
    }
    /// How long the tracks are that something stands in, from the start of the
    /// first to the end of the last, once they are sized.
    fn area(&self, f: &Frame, i: usize, span: Span) -> Option<f32> {
        let sizes: f32 = f.sizes[i].get(span.range())?.iter().sum();
        Some((sizes + self.between(f, i, span)).max(0.0))
    }
    /// The gaps between the tracks something stands in.
    fn between(&self, f: &Frame, i: usize, span: Span) -> f32 {
        let empty = &f.plan.empty[i][span.range()];
        let count = empty.iter().filter(|e| !**e).count().saturating_sub(1);
        (f.gap[i] + f.more[i]) * count as f32 - f.short(i, span)
    }
    /// How high the rows will be at most that something stands in, as far as
    /// their styles and the room for all of them tell.
    fn guess(&self, f: &Frame, span: Span) -> Option<f32> {
        let of = |l: Len| self.len(l, f.high).filter(|_| is_named(l));
        let one = |t: &Track| match t.most {
            Most::Is(l) | Most::Fit(l) => Some(of(l)?.max(of(t.least).unwrap_or(0.0))),
            Most::Part(_) => None,
        };
        let rows = f.plan.tracks[1].get(span.range())?;
        let sum: Option<f32> = rows.iter().map(one).sum();
        let mut sum = sum.map(|s| s + self.between(f, 1, span));
        let more = |all: f32| {
            // Rows that do not fill the grid may be spread out in it.
            let len = f.plan.tracks[1].len();
            let left = f.high? - all - self.between(f, 1, Span { at: 0, len });
            let side = f.look.tracks.as_ref()?.align_content;
            let count = f.plan.empty[1].iter().filter(|e| !**e).count();
            (left > 0.0 && count > 1).then(|| crate::flex::spread(side, left, count as f32).1)
        };
        if let (Some(s), true) = (&mut sum, span.len > 1) {
            let all: Option<f32> = f.plan.tracks[1].iter().map(one).sum();
            *s += all.and_then(more).unwrap_or(0.0) * (span.len - 1) as f32;
        }
        match (sum, f.high) {
            (Some(s), Some(h)) => Some(s.min(h)),
            (s, h) => s.or(h),
        }
    }
    /// Whether an item has a shape and is as high as its area, or as a share of
    /// that, so that the area says how wide it is.
    pub(super) fn goes_by_rows(&self, around: &Look, id: Id) -> bool {
        let n = self.node(id);
        let look = &n.look;
        let [along, across] = Self::ways(around);
        let natural = matches!(n.kind, Kind::Replaced(r) if r.ratio.is_some());
        if !(natural || look.ratio.is_some()) || !look.size[along].is_auto() {
            return false;
        }
        let own = look.tracks.as_ref().and_then(|t| t.align_self);
        let up = around.tracks.as_ref().and_then(|t| t.align_items);
        let stretches = look.size[across].is_auto()
            && match AlignItems::of(own, up) {
                Some(AlignItems::Stretch) => true,
                None => !matches!(n.kind, Kind::Replaced(n) if !n.is_field),
                _ => false,
            };
        is_share(look.size[across]) || stretches
    }
    /// The height of the rows of such an item, if they are sized or their styles
    /// alone tell how high they are.
    fn tall_of(&self, f: &Frame, id: Id, span: Span) -> Option<f32> {
        if f.plan.stack == Some(1) || !self.goes_by_rows(&f.look, id) {
            return None;
        }
        if let Some(h) = self.area(f, 1, span) {
            return Some(h);
        }
        let of = |t: &Track| match t.most {
            Most::Is(l) if is_named(l) && is_named(t.least) => {
                Some(self.len(l, f.high)?.max(self.len(t.least, f.high)?))
            }
            _ => None,
        };
        let rows = f.plan.tracks[1].get(span.range())?;
        let sum: Option<f32> = rows.iter().map(of).sum();
        Some(sum? + self.between(f, 1, span))
    }
    /// How wide such an item is with its margins in an area that is so high.
    pub(super) fn wide_by_height(&mut self, id: Id, axis: usize, h: f32) -> f32 {
        let e = self.edges(id, None);
        let mut ask = Ask {
            known: [None; 2],
            room: [Room::Most; 2],
            whole: [None; 2],
            own: true,
            lift: 0.0,
            loose: false,
        };
        ask.whole[1 - axis] = Some(h);
        if self.node(id).look.size[1 - axis].is_auto() {
            ask.known[1 - axis] = Some((h - e.margin_along(1 - axis)).max(0.0));
        }
        self.size_of(id, ask).size[axis] + e.margin_along(axis)
    }
    /// The least and the most an item takes with its margins.
    fn both(&mut self, l: &mut Load, axis: usize, is_rows: bool) -> [f32; 2] {
        if let Some(x) = l.fixed {
            return [x + l.more(); 2];
        }
        if let Some(b) = l.both {
            return b;
        }
        let mut b = if is_rows && self.node(l.id).look.mode.line() == axis {
            // Its lines may be as long as its longest word or as all of it.
            self.wide_outside(l.id, axis)
        } else if is_rows {
            let x = self.across_lines(l, axis);
            [x, x]
        } else if l.turned.is_some() {
            let e = self.edges(l.id, None);
            let ask = self.item_ask(l.id, [None, l.turned], 1 - axis);
            let x = self.size_of(l.id, ask).size[axis] + e.margin_along(axis);
            [x, x]
        } else if let Some(h) = l.tall {
            [self.wide_by_height(l.id, axis, h); 2]
        } else {
            self.wide_outside(l.id, axis)
        };
        b = b.map(|x| x + l.more());
        l.both = Some(b);
        b
    }
    /// How far an item goes across lines in columns of a known width.
    fn across_lines(&mut self, l: &Load, axis: usize) -> f32 {
        let area = l.area.is_finite().then_some(l.area);
        let e = self.edges(l.id, area);
        let ask = self.item_ask(l.id, [area, None], axis);
        self.size_of(l.id, ask).size[axis] + e.margin_along(axis)
    }
    /// What an item is told in an area, given as columns and rows. `axis` is
    /// the side of the page the rows are counted along.
    pub(crate) fn is_field(&self, id: Id) -> bool {
        matches!(self.node(id).kind, Kind::Replaced(n) if n.is_field)
    }
    fn item_ask(&mut self, id: Id, area: [Option<f32>; 2], axis: usize) -> Ask {
        // The grid it is an item of may have its columns where the one that asks
        // has its rows.
        let up = self.nodes.get(self.node(id).parent as usize);
        let turns = up.is_some_and(|n| Self::ways(&n.look)[1] != axis);
        let (area, axis) = match turns {
            true => ([area[1], area[0]], 1 - axis),
            false => (area, axis),
        };
        let along = 1 - axis;
        let look = self.node(id).look.clone();
        let mut whole = [None; 2];
        (whole[along], whole[axis]) = (area[0], area[1]);
        let e = self.edges(id, area[0]);
        let mut ask = Ask {
            known: [None; 2],
            room: [Room::Most; 2],
            whole,
            own: true,
            lift: 0.0,
            loose: false,
        };
        let up = self.nodes.get(self.node(id).parent as usize);
        let stack = up.and_then(|n| Self::stacks(&n.look));
        let up = up.and_then(|n| n.look.tracks.as_ref());
        let sides = up.map_or([None; 2], |t| [t.justify_items, t.align_items]);
        let own = look.stands_at();
        let sides = [0, 1].map(|i| AlignItems::of(own[i], sides[i]));
        let is_shown = matches!(self.node(id).kind, Kind::Replaced(_));
        let follows = self.follows_around(id);
        // What has a shape is stretched one way only, unless its style insists.
        let has_shape = look.ratio.is_some() && !is_shown;
        let shaped = match sides {
            [Some(AlignItems::Stretch), Some(AlignItems::Stretch)] => [true, true],
            [_, Some(AlignItems::Stretch)] if area[1].is_some() => [false, true],
            [None | Some(AlignItems::Stretch), _] => [true, false],
            [_, None | Some(AlignItems::Stretch)] => [false, true],
            _ => [false, false],
        };
        for i in 0..2 {
            let axis = [along, axis][i];
            let Some(room) = area[i] else { continue };
            let left = (room - e.margin_along(axis)).max(0.0);
            ask.room[axis] = Room::Is(left);
            let (a, b) = match axis {
                0 => (e.auto[1], e.auto[3]),
                _ => (e.auto[0], e.auto[2]),
            };
            let stretches = match sides[i] {
                // One that its style stretches takes no notice of that.
                _ if has_shape && sides[i] != Some(AlignItems::Stretch) => {
                    shaped[i] && crate::block::acts_auto(look.size[1 - axis], area[1 - i])
                }
                Some(AlignItems::Stretch) => true,
                // A picture keeps its size.
                None => !is_shown || self.is_field(id),
                _ => false,
            };
            // Along lanes an item is as long as it is by itself.
            let stretches = stretches && stack != Some(i);
            let stretches = stretches && look.size[axis].is_auto() && !a && !b;
            if follows[i] {
                // It has the size of its tracks, whatever its style says.
                ask.known[axis] = Some(left);
            } else if stretches || look.size[axis] == Len::Stretch {
                let left = self.resized(id, Which::Own, axis, left, Some(room), &e);
                let (least, most) = self.bounds(id, axis, Some(room), &e);
                ask.known[axis] = Some(left.min(most).max(least));
            }
        }
        // Its lines are no longer than its area.
        let line = look.mode.line();
        if ask.known[line].is_none() && !is_shown && whole[line].is_some() {
            ask.known[line] = Some(self.first_size(id, &ask, line, &e));
        }
        ask
    }
    /// The least an item can do with, by its style rather than its contents.
    fn floor(&mut self, l: &mut Load, axis: usize, is_rows: bool, slots: &[Slot]) -> f32 {
        if let Some(x) = l.fixed {
            return x + l.more();
        }
        if let Some(x) = l.floor {
            return x;
        }
        let look = self.node(l.id).look.clone();
        let [contents, _] = self.both(l, axis, is_rows);
        let size = look.size[axis];
        let by_itself = size.is_auto() || is_share(size) || size == Len::Stretch;
        let by_itself = by_itself && !look.is_resized(Which::Own, axis);
        let x = if !by_itself {
            contents
        } else {
            let e = self.edges(l.id, None);
            let edge = e.margin_along(axis) + l.more();
            let among = &slots[l.span.range()];
            let counts = among.iter().any(|s| s.track.least.is_auto())
                && (l.span.len == 1 || !among.iter().any(Slot::is_part));
            let scrolls = !matches!(look.overflow[axis], Overflow::Visible | Overflow::Clip);
            if !look.min[axis].is_auto() {
                self.bounds(l.id, axis, None, &e).0 + edge
            } else if scrolls || !counts {
                e.inner_along(axis) + edge
            } else {
                // Contents do not make it larger than tracks that are held.
                let held = |s: &Slot| match s.track.most {
                    Most::Is(Len::Px(x)) => Some(x),
                    _ => None,
                };
                let held: Option<f32> = among.iter().map(held).sum();
                let edges = e.inner_along(axis) + edge;
                contents.min(held.map_or(f32::INFINITY, |h| h.max(edges)))
            }
        };
        let mut x = x.min(contents);
        if look.min[axis].is_auto() && look.is_resized(Which::Least, axis) {
            let e = self.edges(l.id, None);
            let edge = e.margin_along(axis) + l.more();
            x = self.resized(l.id, Which::Least, axis, x - edge, None, &e) + edge;
        }
        l.floor = Some(x);
        x
    }
    /// The same where the grid itself is to be as narrow, or as wide, as what is
    /// in it: then all of the least that the contents of an item take counts,
    /// but for what tracks that are held do not let through.
    fn limited(&mut self, l: &mut Load, axis: usize, slots: &[Slot]) -> f32 {
        let floor = self.floor(l, axis, false, slots);
        let look = &self.node(l.id).look;
        // One that scrolls gets along with nothing.
        if look.min[axis].is_auto() && !grows_past_shape(look, axis) {
            return floor;
        }
        let least = self.both(l, axis, false)[0];
        let held = |s: &Slot| match s.track.most {
            Most::Is(Len::Px(x)) | Most::Fit(Len::Px(x)) => Some(x),
            _ => None,
        };
        let held: Option<f32> = slots[l.span.range()].iter().map(held).sum();
        least.min(held.unwrap_or(f32::INFINITY)).max(floor)
    }
    /// The sizes of the tracks of a grid along one direction. `bounds` are
    /// those of the room within it.
    fn size_tracks(
        &mut self,
        f: &Frame,
        i: usize,
        goal: Goal,
        bounds: [f32; 2],
        talls: &mut [Option<f32>],
    ) -> Vec<f32> {
        let is_rows = i == 1;
        let axis = Self::ways(&f.look)[i];
        let gap = f.gap[i];
        let room = match goal {
            Goal::Is(x) => Some(x),
            _ => None,
        };
        let number = |flow: &Flow, l: Len| match l {
            // A share of what is not known is what the contents say.
            l if is_named(l) => flow.len(l, room).map_or(Len::Auto, |x| Len::Px(x.max(0.0))),
            Len::FitContent | Len::Stretch => Len::Auto,
            l => l,
        };
        let mut slots: Vec<Slot> = Vec::with_capacity(f.plan.tracks[i].len());
        for (t, &empty) in f.plan.tracks[i].iter().zip(&f.plan.empty[i]) {
            let track = Track {
                least: number(self, t.least),
                most: match t.most {
                    Most::Is(l) => Most::Is(number(self, l)),
                    Most::Part(p) => Most::Part(p),
                    Most::Fit(l) => match number(self, l) {
                        Len::Px(x) => Most::Fit(Len::Px(x)),
                        _ => Most::Is(Len::MaxContent),
                    },
                },
            };
            let base = match track.least {
                Len::Px(x) if !empty => x,
                _ => 0.0,
            };
            let limit = match track.most {
                _ if empty => 0.0,
                Most::Is(Len::Px(x)) => x.max(base),
                _ => f32::INFINITY,
            };
            slots.push(Slot {
                track,
                base,
                limit,
                grows: false,
                planned: 0.0,
                touched: false,
                empty,
            });
        }
        let all = Span {
            at: 0,
            len: slots.len(),
        };
        let has_parts = slots.iter().any(|s| s.is_part() && !s.empty);
        let by_contents = |s: &Slot| s.by_contents() || s.up_to_contents() || s.is_part();
        let mut loads = Vec::new();
        if slots.iter().any(|s| by_contents(s) && !s.empty) {
            loads = self.loads(f, i);
            loads.retain(|l| slots[l.span.range()].iter().any(by_contents));
            for (l, tall) in loads.iter_mut().filter(|l| l.is_own).zip(talls) {
                l.tall = tall.or(l.tall);
            }
            self.stand_together(f, &mut loads, i, false);
            let is_asked = !is_rows && matches!(goal, Goal::Least | Goal::Most);
            self.fit_contents(&mut slots, &mut loads, axis, (is_rows, is_asked), gap);
        }
        for s in &mut slots {
            if s.limit.is_infinite() {
                s.limit = s.base;
            }
        }
        // As far as there is room, tracks are as large as they want to be.
        let used =
            |slots: &[Slot]| slots.iter().map(|s| s.base).sum::<f32>() + gaps(slots, all, gap);
        let free = match goal {
            Goal::Is(x) => x - used(&slots),
            Goal::Least => 0.0,
            Goal::Most | Goal::Open => f32::INFINITY,
        };
        if free == f32::INFINITY {
            slots.iter_mut().for_each(|s| s.base = s.limit);
        } else if free > 0.0 {
            // From the one with the least to go to the one with the most.
            let mut order: Vec<usize> = (0..slots.len())
                .filter(|&n| slots[n].limit > slots[n].base)
                .collect();
            let way = |s: &Slot| s.limit - s.base;
            order.sort_by(|&a, &b| way(&slots[a]).total_cmp(&way(&slots[b])));
            let (mut left, mut count) = (free, order.len());
            for n in order {
                let more = way(&slots[n]).min(left / count as f32);
                slots[n].base += more;
                left -= more;
                count -= 1;
            }
        }
        if has_parts && goal != Goal::Least {
            let one = match goal {
                Goal::Is(x) => one_part(&slots, all, x, gap),
                _ => {
                    let mut one = 0.0f32;
                    for s in slots.iter().filter(|s| s.is_part()) {
                        one = one.max(s.base / s.part().max(1.0));
                    }
                    for l in &mut loads {
                        if slots[l.span.range()].iter().any(Slot::is_part) {
                            let want = self.both(l, axis, is_rows)[1];
                            one = one.max(one_part(&slots, l.span, want, gap));
                        }
                    }
                    let grown = |s: &Slot| s.base.max(s.part() * one);
                    let whole = slots.iter().map(grown).sum::<f32>() + gaps(&slots, all, gap);
                    if whole < bounds[0] {
                        one = one_part(&slots, all, bounds[0], gap);
                    } else if whole > bounds[1] {
                        one = one_part(&slots, all, bounds[1], gap);
                    }
                    one
                }
            };
            for s in slots.iter_mut().filter(|s| s.is_part() && !s.empty) {
                s.base = s.base.max(s.part() * one);
            }
        }
        // What is left then goes to those that are only as large as what is in
        // them.
        let t = Self::tracks_of(&f.look);
        let content = [t.justify_content, t.align_content][i];
        if matches!(content, None | Some(AlignContent::Stretch)) {
            let room = match goal {
                Goal::Is(x) => x,
                _ => bounds[0],
            };
            let left = room - used(&slots);
            let is_open = |s: &&mut Slot| s.track.most == Most::Is(Len::Auto) && !s.empty;
            let count = slots.iter_mut().filter(is_open).count();
            if left > 0.0 && count > 0 {
                for s in slots.iter_mut().filter(is_open) {
                    s.base += left / count as f32;
                }
            }
        }
        slots.iter().map(|s| s.base).collect()
    }
    /// Items of a row, or of a column, that stand on the same line push each
    /// other away from the edge of it.
    fn stand_together(&mut self, f: &Frame, loads: &mut [Load], i: usize, is_last: bool) {
        // For each line the track and the end of it from which it is counted.
        let mut lines: Vec<(usize, bool, f32)> = Vec::new();
        for l in loads.iter_mut() {
            l.shim = None;
            let Some(last) = self.is_on_line(l.id, Self::ways(&f.look)[i]) else {
                continue;
            };
            if self.hangs_on(f, l, i) {
                continue;
            }
            let own = self.area(f, i, l.span).filter(|_| is_last);
            let own = own.map(|a| a - l.edge[0] - l.edge[1]);
            let (is_end, by) = self.line_in(f, l, i, last, own);
            let at = if is_end { l.span.end() - 1 } else { l.span.at };
            match lines.iter_mut().find(|x| (x.0, x.1) == (at, is_end)) {
                Some(x) => x.2 = x.2.max(by),
                None => lines.push((at, is_end, by)),
            }
            l.shim = Some((is_end, by));
        }
        for l in loads {
            let Some((is_end, by)) = &mut l.shim else {
                continue;
            };
            let at = if *is_end { l.span.end() - 1 } else { l.span.at };
            let most = lines.iter().find(|x| (x.0, x.1) == (at, *is_end));
            *by = most.map_or(0.0, |x| x.2 - *by);
        }
    }
    /// Whether an item stands on a line together with others along a side of the
    /// page, and whether that is its last one.
    fn is_on_line(&self, id: Id, axis: usize) -> Option<bool> {
        let n = self.node(id);
        let up = self.nodes.get(n.parent as usize)?;
        let i = usize::from(up.look.mode.line() != axis);
        if Self::stacks(&up.look) == Some(i) {
            return None;
        }
        let own = n.look.stands_at()[i];
        let all = || {
            let t = up.look.tracks.as_ref()?;
            [t.justify_items, t.align_items][i]
        };
        let is_last = match AlignItems::of(own, all())? {
            AlignItems::Baseline => false,
            AlignItems::LastBaseline => true,
            _ => return None,
        };
        let sides = match axis {
            0 => [1, 3],
            _ => [0, 2],
        };
        let floats = sides.iter().any(|&s| n.look.margin[s].is_auto());
        (!floats && !self.follows_around(id)[i]).then_some(is_last)
    }
    /// Whether the size of an item hangs on that of tracks which go by what is
    /// in them. Such a one stands on no line, or each would wait for the other.
    fn hangs_on(&self, f: &Frame, l: &Load, i: usize) -> bool {
        let look = &self.node(l.id).look;
        let axis = Self::ways(&f.look)[i];
        let all = [look.size[axis], look.min[axis], look.max[axis]];
        let by_contents = |t: &Track| {
            let is = |l: Len| matches!(l, Len::Px(_)) || is_share(l) && f.high.is_some();
            !(is(t.least) && matches!(t.most, Most::Is(l) if is(l)))
        };
        all.into_iter().any(is_share) && f.plan.tracks[i][l.span.range()].iter().any(by_contents)
    }
    /// The line of an item from the edge of the tracks it stands in: whether
    /// that is the end of them, and how far it is from there with margins.
    fn line_in(
        &mut self,
        f: &Frame,
        l: &Load,
        i: usize,
        is_last: bool,
        own: Option<f32>,
    ) -> (bool, f32) {
        let ways = Self::ways(&f.look);
        let axis = ways[i];
        let area = match i {
            0 => [own, l.turned],
            _ => [Some(l.area).filter(|a| a.is_finite()), own],
        };
        let e = self.edges(l.id, area[0]);
        let ask = self.item_ask(l.id, area, ways[1]);
        let got = self.size_of(l.id, ask);
        let (is_far, by) = self.stands_on(l.id, &got, axis, is_last, &f.look);
        let is_end = is_far != Self::turned(&f.look)[axis];
        let side = match (axis, is_far) {
            (0, false) => 3,
            (0, true) => 1,
            (_, false) => 0,
            (_, true) => 2,
        };
        let by = if is_far { got.size[axis] - by } else { by };
        (is_end, by + e.margin[side] + l.edge[usize::from(is_end)])
    }
    /// Makes tracks large enough for what is in them.
    fn fit_contents(
        &mut self,
        slots: &mut [Slot],
        loads: &mut [Load],
        axis: usize,
        (is_rows, is_asked): (bool, bool),
        gap: f32,
    ) {
        let crosses = |slots: &[Slot], l: &Load| slots[l.span.range()].iter().any(Slot::is_part);
        // Tracks that take parts of the room are looked at last and together, if
        // something stands in more than one of them.
        let mixes = |l: &Load| l.span.len > 1 && crosses(slots, l);
        let mixes = loads.iter().any(mixes);
        for l in loads.iter_mut().filter(|l| l.span.len == 1) {
            let s = slots[l.span.at];
            if s.empty || !(s.by_contents() || s.up_to_contents()) || mixes && s.is_part() {
                continue;
            }
            let [least, most] = self.both(l, axis, is_rows);
            if s.by_contents() {
                let floor = match s.track.least {
                    Len::MinContent => least,
                    Len::MaxContent => most,
                    _ if is_asked => self.limited(l, axis, slots),
                    _ => self.floor(l, axis, is_rows, slots),
                };
                let s = &mut slots[l.span.at];
                s.base = s.base.max(floor);
            }
            if s.up_to_contents() {
                let s = &mut slots[l.span.at];
                let want = if s.up_to_most() { most } else { least };
                let now = if s.limit.is_finite() { s.limit } else { 0.0 };
                s.limit = now.max(want);
            }
        }
        for s in slots.iter_mut() {
            if s.limit.is_finite() {
                s.limit = s.limit.min(s.cap()).max(s.base);
            }
        }
        let mut order: Vec<(bool, usize, usize)> = Vec::new();
        for (n, l) in loads.iter().enumerate() {
            let parts = crosses(slots, l);
            if l.span.len > 1 || mixes && parts {
                order.push((parts, if parts { 0 } else { l.span.len }, n));
            }
        }
        order.sort_unstable();
        let mut from = 0;
        while from < order.len() {
            let same = |o: &(bool, usize, usize)| (o.0, o.1) == (order[from].0, order[from].1);
            let to = from + order[from..].iter().take_while(|o| same(o)).count();
            let group = &order[from..to];
            from = to;
            for phase in 0..5 {
                for &(_, _, n) in group {
                    let l = &mut loads[n];
                    let [least, most] = self.both(l, axis, is_rows);
                    match phase {
                        0 => {
                            let is_auto = |s: &Slot| s.track.least.is_auto();
                            let need = match is_asked && slots[l.span.range()].iter().any(is_auto) {
                                true => self.limited(l, axis, slots),
                                false => self.floor(l, axis, is_rows, slots),
                            };
                            let beyond = Slot::up_to_contents;
                            share(slots, l, need, gap, false, Slot::by_contents, beyond);
                        }
                        1 => {
                            let takes = |s: &Slot| {
                                matches!(s.track.least, Len::MinContent | Len::MaxContent)
                            };
                            share(slots, l, least, gap, false, takes, Slot::up_to_contents);
                        }
                        2 => {
                            let takes = |s: &Slot| s.track.least == Len::MaxContent;
                            share(slots, l, most, gap, false, takes, Slot::up_to_most);
                        }
                        3 => share(slots, l, least, gap, true, Slot::up_to_contents, |_| true),
                        _ => share(slots, l, most, gap, true, Slot::up_to_most, |_| true),
                    }
                }
                settle(slots, phase > 2, phase == 3);
            }
            slots.iter_mut().for_each(|s| s.grows = false);
        }
    }

    /// The narrowest and the widest a grid is by what is in it.
    pub(crate) fn grid_wide(&mut self, id: Id) -> [f32; 2] {
        let e = self.edges(id, None);
        let given = self.given(id);
        let look = self.node(id).look.clone();
        let rooms = [0, 1].map(|i| {
            let axis = Self::ways(&look)[i];
            let whole = self.known_height(id, axis);
            let edge = e.inner_along(axis);
            let of = |l: Len| {
                self.named(id, l, axis, whole, &e)
                    .map(|x| (x - edge).max(0.0))
            };
            let (least, most) = (of(look.min[axis]).unwrap_or(0.0), of(look.max[axis]));
            // Its own width is not known, or nobody would ask for this.
            let size = if i == 1 { of(look.size[axis]) } else { None };
            let room = match (size, most) {
                (Some(s), Some(m)) => Some(s.min(m)),
                (s, m) => s.or(m),
            };
            (room.map(|r| r.max(least)), least)
        });
        let mut rooms = rooms;
        if let Some(r) = look.ratio.filter(|_| given[0].is_none()) {
            // Limits on its height are such on how wide it is as well.
            let [along, across] = Self::ways(&look);
            let whole = self.known_height(id, across);
            let of = |l: Len| {
                let h = self.named(id, l, across, whole, &e)?;
                let is_whole = look.border_box && !r.1;
                let w = crate::block::across_ratio(h, r.0, along, is_whole, &e);
                Some((w - e.inner_along(along)).max(0.0))
            };
            if look.size[along].is_auto() {
                rooms[0].1 = of(look.min[across]).map_or(rooms[0].1, |w| w.max(rooms[0].1));
                let most = [rooms[0].0, of(look.max[across])];
                let most = most.into_iter().flatten().reduce(f32::min);
                rooms[0].0 = most.map(|m| m.max(rooms[0].1));
            }
        }
        let mut f = self.frame(id, rooms, &given);
        f.bare = look.ignores_contents[Self::ways(&look)[0]];
        if is_share(look.gap[1]) {
            f.gap[0] = self.len(look.gap[1], Some(0.0)).unwrap_or(0.0).max(0.0);
        }
        let edge = e.inner_along(Self::ways(&f.look)[0]);
        if f.plan.stack == Some(0) {
            let is_known = given[1].as_ref().is_some_and(|g| !g.sizes.is_empty());
            let wide = self.lanes_wide(&mut f, rooms[1].0, rooms[1].1, is_known);
            return wide.map(|w| w + edge);
        }
        let [least, most] = [Goal::Least, Goal::Most].map(|goal| {
            if given[0].as_ref().is_none_or(|g| g.sizes.is_empty()) {
                f.sizes[0] = self.size_tracks(&f, 0, goal, [0.0, f32::INFINITY], &mut []);
            }
            self.whole(&f, 0) + edge
        });
        [least, most.max(least)]
    }
    /// Lays out a grid. Unless it `keeps`, only its size counts.
    pub(crate) fn grid(&mut self, id: Id, ask: Ask, keeps: bool) -> Got {
        let look = self.node(id).look.clone();
        let ways = Self::ways(&look);
        let [along, across] = ways;
        if let Some(new) = self.ask_resized(id, &ask) {
            return self.grid(id, new, keeps);
        }
        let before = std::mem::take(&mut self.node_mut(id).place.sunk);
        let mut e = self.edges_in(id, ask.whole);
        let mut goal = match ask.room[along] {
            Room::Least => Goal::Least,
            _ => Goal::Most,
        };
        let mut line = ask.known[along];
        if line.is_none() && (ask.own || matches!(ask.room[along], Room::Is(_))) {
            line = Some(self.first_size(id, &ask, along, &e));
        }
        if let Some(w) = line {
            goal = Goal::Is((w - e.inner_along(along)).max(0.0));
        }
        if look.framed {
            let room = line.map(|w| w - e.inner_along(along));
            self.title(id, room, &ask, &e);
            e = self.edges_in(id, ask.whole);
        }
        let mut named = ask.known[across];
        // Whether it is as high as its shape says, or as its rows if those are
        // higher.
        let mut by_shape = false;
        if named.is_none() && ask.own {
            named = match (look.size[across], ask.room[across]) {
                (Len::Stretch, Room::Is(r)) => Some(r),
                (l, _) => self.named(id, l, across, ask.whole[across], &e),
            };
            if let (None, Some(r), Some(w), true) =
                (named, look.ratio, line, look.size[across].is_auto())
            {
                let is_whole = look.border_box && !r.1;
                let h = crate::block::across_ratio(w, r.0, across, is_whole, &e);
                named = Some(h);
                by_shape = crate::block::grows_past_shape(&look, across);
            }
        }
        // Without a size to take instead, only the tracks have one.
        let is_bare = look.ignores_contents[across] && look.instead[across] == 0.0;
        if look.ignores_contents[across] && !is_bare {
            named = named.or(Some(look.instead[across] + e.inner_along(across)));
        }
        let bounds = match ask.own && ask.known[across].is_none() {
            true => self.bounds(id, across, ask.whole[across], &e),
            false => (e.inner_along(across), f32::INFINITY),
        };
        let named = named.map(|h| h.min(bounds.1).max(bounds.0));
        let edge = e.inner_along(across);
        let high = named.map(|h| (h - edge).max(0.0));
        let limits = [bounds.0 - edge, bounds.1 - edge].map(|x| x.max(0.0));
        let is = |g: Goal| match g {
            Goal::Is(x) => Some(x),
            _ => None,
        };
        // How often tracks come may go by the largest or the smallest size.
        let some = |x: f32| x.is_finite().then_some(x);
        let rooms = [(is(goal), 0.0), (high.or(some(limits[1])), limits[0])];
        let given = self.given(id);
        let mut f = self.frame(id, rooms, &given);
        let (mut named, mut high) = (named, high);
        if is_bare && named.is_none() {
            f.bare = true;
            let tall = match f.plan.stack {
                // Nothing follows anything along the lanes then.
                Some(1) => limits[0],
                Some(_) => self.size_rows(&mut f, None, limits),
                None => {
                    self.size_columns(&mut f, goal, false);
                    self.size_rows(&mut f, None, limits)
                }
            };
            let tall = tall + edge;
            named = Some(tall.min(bounds.1).max(bounds.0));
            high = named.map(|h| (h - edge).max(0.0));
            f = self.frame(id, rooms, &given);
            f.high = high;
        }
        if given[1].is_none() {
            let gap = self.len(look.gap[0], Some(high.unwrap_or(0.0)));
            f.gap[1] = gap.unwrap_or(0.0).max(0.0);
        }
        let is_known = given.map(|g| g.is_some_and(|g| !g.sizes.is_empty()));
        let rooms = if let Some(stack) = f.plan.stack {
            f.stack_room = [is(goal), high][stack];
            self.size_lanes(&mut f, goal, high, limits, is_known)
        } else {
            let inside = self.size_columns(&mut f, goal, is_known[0]);
            let mut tall = high;
            if !is_known[1] {
                tall = Some(self.size_rows(&mut f, high, limits));
                let new = self.size_by_rows(&mut f, goal, high, limits, is_known[0]);
                tall = new.or(tall);
            }
            [inside, tall.unwrap_or_else(|| self.whole(&f, 1))]
        };
        let mut rooms = rooms;
        if by_shape {
            // What has a shape grows with its contents, up to its largest size.
            let whole = (self.whole(&f, 1) + edge).min(bounds.1);
            if let Some(h) = named.filter(|h| whole > *h) {
                named = Some(whole.max(h));
                rooms[1] = (whole - edge).max(0.0);
            }
        }
        let [inside, tall] = rooms;
        let mut size = [0.0; 2];
        size[along] = line.unwrap_or(inside + e.inner_along(along));
        size[across] = named.unwrap_or(tall + edge);
        let t = Self::tracks_of(&look);
        let sides = [t.justify_content, t.align_content];
        let ways = [along, across];
        let turned = Self::turned(&look);
        let lanes_back = Self::lanes_back(&look);
        let at: [Vec<f32>; 2] = std::array::from_fn(|i| {
            let more = std::mem::take(&mut f.more[i]);
            let left = rooms[i] - self.whole(&f, i);
            let side = match (sides[i], lanes_back[i]) {
                // What is filled from the end stands there if nothing is said.
                (None | Some(AlignContent::Stretch), true) if f.plan.stack == Some(i) => {
                    Some(AlignContent::FlexEnd)
                }
                (s, true) => s.map(AlignContent::the_other_way),
                (s, false) => s,
            };
            let side = Way::of(&look, ways[i]).content(side, t.safe.content[i], left);
            f.more[i] = more;
            self.track_places(&f, i, left, side)
        });
        let start = [e.inner()[3], e.inner()[0]];
        let end = [e.inner()[1], e.inner()[2]];
        let begin = |i: usize| match turned[ways[i]] {
            true => end[ways[i]],
            false => start[ways[i]],
        };
        // The lines a grid stands on are those of its first and its last row.
        let mut lines: [Option<f32>; 2] = [None; 2];
        let mut first_at = (usize::MAX, 0, usize::MAX);
        let mut last_at = (0, 0, 0);
        let shims = [0, 1].map(|i| self.shims(&mut f, i));
        if f.shims.iter().any(|s| !s.is_empty()) {
            for n in 0..f.plan.items.len() {
                self.hand_down(&f, n);
            }
        }
        if keeps {
            self.store_edges(id, &e);
            self.node_mut(id).place.size = size;
            self.place_title(id, size[0]);
        }
        let mut stood = Vec::new();
        for (n, &(k, spans)) in f.plan.items.iter().enumerate() {
            // Those that share a line come before the others, and first of all
            // those that share the line at this end of their rows.
            let shares = |is_end: bool| match shims[1][n] {
                Some(s) if s.0 == is_end => 2,
                // It shares that of its other row, if it has more than one.
                Some(_) if spans[1].len == 1 => 1,
                _ => 0,
            };
            let here = (spans[1].at, 2 - shares(false), spans[0].at);
            let there = (spans[1].end(), shares(true), spans[0].end());
            let ends = [here < first_at, there > last_at];
            if !keeps && ends == [false; 2] {
                continue;
            }
            let mut area = [[0.0f32; 2]; 2];
            for i in 0..2 {
                let from = at[i][spans[i].at];
                let last = spans[i].end() - 1;
                let short = f.short(i, Span { at: last, len: 1 });
                area[i] = [
                    from,
                    (at[i][last] + f.sizes[i][last] - short - from).max(0.0),
                ];
            }
            let mut told = area.map(|a| Some(a[1]));
            if let (Some(stack), Some([from, len])) = (f.plan.stack, f.at_in_stack.get(n)) {
                let from = match lanes_back[stack] {
                    true => area[stack][1] - from - len,
                    false => *from,
                };
                area[stack] = [area[stack][0] + from, *len];
                told[stack] = f.stack_room;
            }
            let ask = self.item_ask(k, told, across);
            let got = match keeps {
                true => self.by_itself(k, ask),
                false => self.size_of(k, ask),
            };
            let mut whole = [None; 2];
            (whole[along], whole[across]) = (told[0], told[1]);
            let mut m = self.edges(k, told[0]);
            let mut place = [0.0; 2];
            let kid = self.node(k).look.clone();
            let own = kid.stands_at();
            let safe = kid.tracks.as_ref().map_or([false; 2], |t| t.safe.own);
            let follows = self.follows_around(k);
            let mut own_place = [[0.0; 2]; 2];
            for i in 0..2 {
                let axis = ways[i];
                let (mut a, mut b) = if axis == 0 { (3, 1) } else { (0, 2) };
                if turned[axis] {
                    (a, b) = (b, a);
                }
                let left = area[i][1] - got.size[axis] - m.margin_along(axis);
                let more = left.max(0.0);
                match (m.auto[a], m.auto[b]) {
                    (true, true) => (m.margin[a], m.margin[b]) = (more / 2.0, more / 2.0),
                    (true, false) => m.margin[a] = more,
                    (false, true) => m.margin[b] = more,
                    _ => {}
                }
                let way = Way::of(&look, axis);
                let (side, is_safe) = match own[i] {
                    Some(s) => (AlignItems::of(Some(s), None), safe[i]),
                    None => ([t.justify_items, t.align_items][i], t.safe.items[i]),
                };
                let side = match (side, lanes_back[i]) {
                    // Where lanes are filled from their ends, nothing said means
                    // as near to there as it goes.
                    (None | Some(AlignItems::Stretch), true) if f.plan.stack == Some(i) => {
                        Some(AlignItems::End)
                    }
                    (_, true) => side.map(AlignItems::the_other_way),
                    _ => side,
                };
                let by = match shims[i][n] {
                    _ if m.auto[a] || m.auto[b] || follows[i] => 0.0,
                    Some((false, by)) => by,
                    Some((true, by)) => left - by,
                    None => way.stance(side, is_safe, Self::turned(&kid)).by(left),
                };
                own_place[i] = [area[i][0] + by, m.margin[a]];
                place[axis] = begin(i) + area[i][0] + m.margin[a] + by;
                if turned[axis] {
                    place[axis] = size[axis] - place[axis] - got.size[axis];
                }
            }
            if let (Some(stack), true) = (f.plan.stack, keeps && look.has_lines) {
                let filled = f.at_in_stack.get(n).map_or(0.0, |a| a[0]);
                let mut s = crate::gaps::lanes::Stood::new(spans[1 - stack], filled);
                let whole = |i: usize| {
                    let from = own_place[i][0];
                    [from, from + got.size[ways[i]] + m.margin_along(ways[i])]
                };
                let bare = |i: usize| {
                    let from = own_place[i][0] + own_place[i][1];
                    [from, from + got.size[ways[i]]]
                };
                s.room = [area[stack][0], area[stack][0] + area[stack][1]];
                (s.outer, s.body, s.across) = (whole(stack), bare(stack), bare(1 - stack));
                stood.push(s);
            }
            if ends[0] {
                first_at = here;
            }
            if ends[1] {
                last_at = there;
            }
            for (is_last, line) in lines.iter_mut().enumerate() {
                if ends[is_last] {
                    let (_, near) = self.stands_on(k, &got, across, is_last == 1, &look);
                    let near = place[across] + near;
                    *line = Some(match turned[across] {
                        true => size[across] - near,
                        false => near,
                    });
                }
            }
            if keeps {
                let moved = self.moved(k, whole);
                let p = &mut self.node_mut(k).place;
                (p.holder, p.moved, p.margin) = (id, moved, m.margin);
                p.at = [place[0] + moved[0], place[1] + moved[1]];
            }
        }
        let got = Got {
            size,
            first: lines[0],
            last: lines[1],
        };
        if !keeps {
            // What is seen stays as it was laid out.
            self.node_mut(id).place.sunk = before;
            return got;
        }
        let from = [begin(0), begin(1)];
        if look.has_lines {
            let way = |i: usize| crate::gaps::Way {
                start: from[i],
                back: turned[ways[i]].then_some(size[ways[i]]),
            };
            // From where to where its content is, in the way things follow
            // each other.
            let inner = e.inner();
            let room = [0, 1].map(|i| {
                let axis = ways[i];
                let (a, b) = ([inner[3], inner[0]][axis], [inner[1], inner[2]][axis]);
                let ends = [a, size[axis] - b];
                match turned[axis] {
                    true => [ends[1], ends[0]],
                    false => ends,
                }
            });
            let places = [way(0), way(1)];
            let gaps = match f.plan.stack {
                Some(stack) => {
                    // What is not put anywhere has all the room there is.
                    let from = at[stack].first().copied().unwrap_or(0.0);
                    let long = f.sizes[stack].first().copied().unwrap_or(0.0);
                    let bounds = match sides[stack] {
                        None | Some(AlignContent::Stretch) => {
                            [from.min(0.0), rooms[stack].max(from + long)]
                        }
                        _ => [from, from + long],
                    };
                    let sizes = f.sizes[1 - stack].iter().enumerate();
                    let own =
                        |(at, size): (usize, &f32)| size - f.short(1 - stack, Span { at, len: 1 });
                    let sizes: Vec<f32> = sizes.map(own).collect();
                    let lanes = crate::gaps::lanes::Lanes {
                        stack,
                        at: &at[1 - stack],
                        sizes: &sizes,
                        empty: &f.plan.empty[1 - stack],
                        items: &stood,
                        gap: f.gap[stack],
                        bounds,
                        axes: ways,
                        ways: places,
                        back: [lanes_back[stack], lanes_back[1 - stack]],
                    };
                    lanes.gaps()
                }
                None => crate::gaps::of_grid(&f, &at, ways, places, room),
            };
            self.node_mut(id).rare().gaps = gaps;
        }
        self.keep_lines(&mut f, at, &e, from);
        let kids = self.node(id).kids.clone();
        for &k in kids.iter() {
            if self.node(k).look.is_out() {
                let still = [e.inner()[3], e.inner()[0]];
                let p = &mut self.node_mut(k).place;
                (p.still, p.still_in) = (still, id);
            }
        }
        got
    }
    /// Returns how wide the grid is within.
    fn size_columns(&mut self, f: &mut Frame, goal: Goal, is_known: bool) -> f32 {
        let inf = [0.0, f32::INFINITY];
        let mut inside = match goal {
            Goal::Is(x) => Some(x),
            _ => None,
        };
        if !is_known {
            f.sizes[0] = self.size_tracks(f, 0, goal, inf, &mut []);
            if inside.is_none() && self.has_shares(f, 0) {
                // Shares are of what came out without them.
                let whole = self.whole(f, 0);
                inside = Some(whole);
                let gap = self.len(f.look.gap[1], Some(whole));
                f.gap[0] = gap.unwrap_or(0.0).max(0.0);
                f.sizes[0] = self.size_tracks(f, 0, Goal::Is(whole), inf, &mut []);
            }
        }
        let inside = inside.unwrap_or_else(|| self.whole(f, 0));
        if !is_known {
            self.widen_gaps(f, 0, inside);
        }
        inside
    }
    /// How large all tracks are together.
    fn whole(&self, f: &Frame, i: usize) -> f32 {
        let len = f.sizes[i].len();
        if len == 0 {
            return 0.0;
        }
        (f.sizes[i].iter().sum::<f32>() + self.between(f, i, Span { at: 0, len })).max(0.0)
    }
    /// Whether some track or gap is a share of the whole.
    fn has_shares(&self, f: &Frame, i: usize) -> bool {
        is_share(f.look.gap[1 - i])
            || f.plan.tracks[i].iter().any(|t| {
                is_share(t.least) || matches!(t.most, Most::Is(l) | Most::Fit(l) if is_share(l))
            })
    }
    /// Items over many tracks stand on what there is between those as well, and
    /// that is more than the gaps where the tracks are spread out.
    fn widen_gaps(&self, f: &mut Frame, i: usize, room: f32) {
        let t = Self::tracks_of(&f.look);
        let side = [t.justify_content, t.align_content][i];
        f.more[i] = 0.0;
        let left = room - self.whole(f, i);
        let count = f.plan.empty[i].iter().filter(|e| !**e).count();
        if left > 0.0 && count > 1 {
            f.more[i] = crate::flex::spread(side, left, count as f32).1;
        }
    }
    /// Returns how high the box is within.
    fn size_rows(&mut self, f: &mut Frame, high: Option<f32>, limits: [f32; 2]) -> f32 {
        for n in 0..f.plan.items.len() {
            self.hand_down(f, n);
        }
        let goal = high.map_or(Goal::Open, Goal::Is);
        f.sizes[1] = self.size_tracks(f, 1, goal, limits, &mut []);
        let whole = self.whole(f, 1).min(limits[1]).max(limits[0]);
        let whole = high.unwrap_or(whole);
        // Parts that are less than one together leave some of the height that
        // came out of them.
        let parts = f.plan.tracks[1].iter().zip(&f.plan.empty[1]);
        let parts = parts.filter_map(|(t, empty)| match t.most {
            Most::Part(p) if !empty => Some(p),
            _ => None,
        });
        let parts: f32 = parts.sum();
        if high.is_none() && (self.has_shares(f, 1) || (parts > 0.0 && parts < 1.0)) {
            f.gap[1] = self.len(f.look.gap[0], Some(whole)).unwrap_or(0.0).max(0.0);
            f.sizes[1] = self.size_tracks(f, 1, Goal::Is(whole), limits, &mut []);
        }
        self.widen_gaps(f, 1, whole);
        for n in 0..f.plan.items.len() {
            self.hand_down(f, n);
        }
        whole
    }
    /// Pictures whose height is a share of their row are only as wide as that
    /// makes them, which may change the columns once more.
    fn size_by_rows(
        &mut self,
        f: &mut Frame,
        goal: Goal,
        high: Option<f32>,
        limits: [f32; 2],
        is_known: bool,
    ) -> Option<f32> {
        let along = Self::ways(&f.look)[0];
        let mut talls = vec![None; f.plan.items.len()];
        let mut hangs = false;
        for (n, &(k, spans)) in f.plan.items.iter().enumerate() {
            talls[n] = self.tall_of(f, k, spans[1]);
            let turns = self.node(k).look.mode.line() != along;
            hangs |= turns || talls[n].is_some() || f.more[1] != 0.0 && spans[1].len > 1;
        }
        if is_known || !hangs {
            return None;
        }
        let new = self.size_tracks(f, 0, goal, [0.0, f32::INFINITY], &mut talls);
        if new != f.sizes[0] {
            f.sizes[0] = new;
            f.more = [0.0; 2];
            if let Goal::Is(x) = goal {
                self.widen_gaps(f, 0, x);
            }
            return Some(self.size_rows(f, high, limits));
        }
        None
    }
    /// Where each track begins in the room there is.
    fn track_places(&self, f: &Frame, i: usize, left: f32, side: Option<AlignContent>) -> Vec<f32> {
        let empty = &f.plan.empty[i];
        let count = empty.iter().filter(|e| !**e).count() as f32;
        let (mut at, more) = crate::flex::spread(side, left, count);
        let mut out = Vec::with_capacity(f.sizes[i].len());
        // Tracks that nothing stands in are where the one before them ends.
        let mut end = at;
        for (n, (size, empty)) in f.sizes[i].iter().zip(empty).enumerate() {
            if *empty {
                out.push(end);
                continue;
            }
            out.push(at);
            end = at + size;
            at = end + f.gap[i] + more - f.short(i, Span { at: n, len: 1 });
        }
        out
    }
    /// How far items go in that stand on one line with others, and from which
    /// end. Those in grids that follow this one hear of it there.
    fn shims(&mut self, f: &mut Frame, i: usize) -> Vec<Option<(bool, f32)>> {
        if let Some(g) = &f.given[i] {
            let of = |k: &Id| g.shims.iter().find(|s| s.0 == *k).map(|s| s.1);
            return f.plan.items.iter().map(|(k, _)| of(k)).collect();
        }
        let axis = Self::ways(&f.look)[i];
        let is_one = |k: &Id| self.is_on_line(*k, axis).is_some();
        let has = |flow: &Flow, k: Id| {
            // Whether any is in a grid within is only looked for in few of them.
            is_one(&k) || flow.follows_around(k)[i]
        };
        if !f.plan.items.iter().any(|&(k, _)| has(self, k)) {
            return vec![None; f.plan.items.len()];
        }
        let mut loads = self.loads(f, i);
        self.stand_together(f, &mut loads, i, true);
        let own = loads.iter().filter(|l| l.is_own).map(|l| l.shim).collect();
        let others = loads.iter().filter(|l| !l.is_own);
        f.shims[i] = others.filter_map(|l| Some((l.id, l.shim?))).collect();
        own
    }
    /// Keeps what others may ask of the tracks.
    fn keep_lines(&mut self, f: &mut Frame, at: [Vec<f32>; 2], e: &Edges, from: [f32; 2]) {
        let turned = Self::turned(&f.look);
        let near = [e.border[3], e.border[0]];
        let far = [e.border[1], e.border[2]];
        let ways = Self::ways(&f.look);
        // Propagate forced breaks only from items touching the first or
        // last grid row. A spanning item can contribute to both edges.
        let breaks = [0, 1].map(|edge| {
            self.has_forced_breaks
                && f.plan.items.iter().any(|&(id, spans)| {
                    let touches = if edge == 0 {
                        spans[1].at == 0
                    } else {
                        spans[1].end() == f.sizes[1].len()
                    };
                    touches && self.item_break(id, edge)
                })
        });
        if breaks != [false; 2] || self.node(f.id).rare.is_some() {
            self.node_mut(f.id).rare().track_breaks = breaks;
        }
        if self.has_columns {
            let i = usize::from(f.plan.stack != Some(1));
            let is_open = self.node(f.id).look.size[ways[1]].is_auto();
            let all = f.plan.items.iter().map(|&(id, spans)| Seat {
                id,
                from: spans[i].at,
                to: spans[i].end(),
                stretches: i == 1 && self.fills_area(id, &f.look),
            });
            let all = all.collect();
            let seats = if i == 1 {
                let rows = at[1].iter().zip(&f.sizes[1]).enumerate();
                let row = |(n, (a, size)): (usize, (&f32, &f32))| Row {
                    at: from[1] + a,
                    size: (size - f.short(1, Span { at: n, len: 1 })).max(0.0),
                    grows: columns::may_grow(f.plan.tracks[1].get(n), is_open),
                };
                Seats::of_rows(rows.map(row).collect(), all)
            } else {
                Seats::of_lanes(f.sizes[0].len(), all)
            };
            self.keep_seats(f.id, seats);
        }
        let lines = Lines {
            at,
            sizes: std::mem::take(&mut f.sizes),
            short: [0, 1].map(|i| {
                let given = f.given[i].as_ref();
                given.map_or(Vec::new(), |g| g.short.clone())
            }),
            from: [0, 1].map(|i| {
                let axis = ways[i];
                from[i] - if turned[axis] { far } else { near }[axis]
            }),
            names: std::mem::take(&mut f.plan.names),
            lead: f.plan.lead,
            times: f.plan.times,
            follows: self.follows(f.id),
        };
        self.grids.insert(f.id, Rc::new(lines));
    }
    /// The part of a grid a box placed by hand is measured from, if its style
    /// names one. That is from the padding box of the grid.
    pub fn area_of(&self, id: Id, holder: Id) -> Option<[f32; 4]> {
        let n = self.nodes.get(holder as usize)?;
        if !n.look.display.is_grid() {
            return None;
        }
        let kept = self.grids.get(&holder)?;
        let lines = self.lines_of(id, kept);
        if lines == [[None; 2]; 2] {
            return None;
        }
        let ways = Self::ways(&n.look);
        let turned = Self::turned(&n.look);
        let p = &n.place;
        let frame = p.frame(n.look.mode);
        let mut area = [0.0; 4];
        for i in 0..2 {
            let axis = ways[i];
            let whole = p.size[axis]
                - match axis {
                    0 => frame[1] + frame[3],
                    _ => frame[0] + frame[2],
                };
            let short = |t: usize| kept.short[i].get(t).copied().unwrap_or(0.0);
            let end = |t: usize| kept.at[i][t] + kept.sizes[i][t] - short(t);
            let line = |l: usize, is_end: bool| {
                kept.from[i]
                    + match (l.checked_sub(1), is_end) {
                        (Some(t), true) => end(t),
                        (None, true) => kept.at[i].first().copied().unwrap_or(0.0),
                        // The line after the last track is where that ends.
                        (_, false) => match kept.at[i].get(l) {
                            Some(at) => *at,
                            None => kept.at[i].len().checked_sub(1).map_or(0.0, end),
                        },
                    }
            };
            let from = lines[i][0].map_or(0.0, |l| line(l, false));
            let to = lines[i][1].map_or(whole, |l| line(l, true));
            let len = (to - from).max(0.0);
            area[axis] = if turned[axis] {
                whole - from - len
            } else {
                from
            };
            area[axis + 2] = len;
        }
        Some(area)
    }
    /// From where to where the tracks of a grid go: left, top, right and bottom
    /// from the corner of its border box.
    pub(crate) fn tracks_reach(&self, id: Id) -> Option<[f32; 4]> {
        let n = self.node(id);
        if !n.look.display.is_grid() {
            return None;
        }
        let kept = self.grids.get(&id)?;
        let (ways, turned) = (Self::ways(&n.look), Self::turned(&n.look));
        let p = &n.place;
        let frame = p.frame(n.look.mode);
        let near = [frame[3], frame[0]];
        let far = [frame[1], frame[2]];
        let mut out = [0.0; 4];
        for (i, axis) in ways.into_iter().enumerate() {
            // Along lanes there are no tracks, only the edge they begin at.
            let first = kept.at[i].first().copied().unwrap_or(0.0);
            let last = kept.at[i].last().zip(kept.sizes[i].last());
            let last = last.map_or(first, |(at, size)| at + size);
            let [from, to] = [first, last].map(|x| kept.from[i] + x);
            let ends = match turned[axis] {
                true => [
                    p.size[axis] - far[axis] - to,
                    p.size[axis] - far[axis] - from,
                ],
                false => [near[axis] + from, near[axis] + to],
            };
            (out[axis], out[axis + 2]) = (ends[0], ends[1]);
        }
        Some(out)
    }
    /// Where an item begins in a grid or flexible box, and where it ends, first
    /// along the lines and then across them, both from the side they start at.
    /// This is as it was before anything was cut into columns or pages.
    pub fn span_in(&self, id: Id, holder: Id) -> Option<[[f32; 2]; 2]> {
        let (n, up) = (
            self.nodes.get(id as usize)?,
            self.nodes.get(holder as usize)?,
        );
        if n.place.holder != holder {
            return None;
        }
        let (ways, turned) = (Self::ways(&up.look), Self::turned(&up.look));
        let (own, all) = (&n.place, &up.place);
        let edge = all.frame(up.look.mode);
        Some(ways.map(|axis| {
            // Top, right, bottom, left.
            let (first, last) = if axis == 0 { (3, 1) } else { (0, 2) };
            let whole = all.size[axis] - edge[first] - edge[last];
            let from = own.at[axis] - own.moved[axis] - edge[first];
            let to = from + own.size[axis] + own.margin[last];
            let from = from - own.margin[first];
            match turned[axis] {
                true => [whole - to, whole - from],
                false => [from, to],
            }
        }))
    }
    /// The column and the row of a grid that something at these places from its
    /// start is in. Zero where there are no tracks.
    pub fn track_at(&self, holder: Id, at: [f32; 2]) -> [usize; 2] {
        let Some(lines) = self.grids.get(&holder) else {
            return [0; 2];
        };
        [0, 1].map(|i| {
            let begins = lines.at[i].iter().map(|a| lines.from[i] + a);
            let before = begins.take_while(|a| *a <= at[i] + 0.5).count();
            before.saturating_sub(1)
        })
    }
    /// The tracks of a grid as they were laid out: columns, then rows.
    pub fn grid_lines(&self, id: Id) -> Option<&Rc<Lines>> {
        self.grids.get(&id)
    }
    /// The names the page gave to the lines around the columns of a grid, or
    /// around its rows, from the first that was asked for.
    pub fn line_names(&self, id: Id, i: usize) -> Vec<Vec<Ident>> {
        let look = &self.node(id).look;
        let (Some(lines), Some(t)) = (self.grids.get(&id), &look.tracks) else {
            return Vec::new();
        };
        let t = [&t.columns, &t.rows][i];
        match lines.follows[i] {
            true => {
                let mut names = follow_names(t, lines.sizes[i].len() + 1);
                names.resize(lines.sizes[i].len() + 1, Vec::new());
                names
            }
            false => told_names(t, lines.times[i]),
        }
    }
}
