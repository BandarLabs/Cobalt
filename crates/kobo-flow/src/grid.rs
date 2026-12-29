//! Grids: how large their tracks are, and the items in them.
//!
//! Sizes that go along lines come first, since how high something is depends
//! on how wide it may be. In all pairs here columns come before rows; `ways`
//! says which side of the page that is.

use crate::places::{Given, Plan, Span};
use crate::style::{AlignContent, AlignItems, Len, Look, Most, Overflow, Track, Tracks};
use crate::tracks::is_share;
use crate::{Ask, Edges, Flow, Got, Id, Kind, Room};
use std::rc::Rc;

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
    /// Padding, borders and gaps of the grids it is in between here and there.
    edge: f32,
    /// How wide the columns are that it stands in, once they are known.
    area: f32,
    /// The height of its row, where that says how wide it is.
    tall: Option<f32>,
    /// How far down it goes to stand on the same line as others.
    shim: f32,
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
struct Frame {
    id: Id,
    look: Rc<Look>,
    plan: Plan,
    gap: [f32; 2],
    /// Sizes of its tracks, once they are known.
    sizes: [Vec<f32>; 2],
}
/// How a grid was laid out: where its tracks begin within its padding box, and
/// how large they are.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Lines {
    pub at: [Vec<f32>; 2],
    pub sizes: [Vec<f32>; 2],
    /// Boxes placed by hand that name lines: what they are measured from, from
    /// the padding box of the grid.
    pub(crate) areas: Vec<(Id, [f32; 4])>,
    rules: Option<Box<Rules>>,
}

/// Only grids with decorations need to keep the placement data for painting.
/// A collapsed auto-fit track differs from a zero-sized track with real gaps.
#[derive(Clone, PartialEq, Debug)]
struct Rules {
    collapsed: [Vec<bool>; 2],
    spanners: Vec<[Span; 2]>,
}

impl Lines {
    /// Number of rules to assign colors to, including those obscured by items.
    pub fn gap_count(&self, i: usize) -> usize {
        self.rules.as_ref().map_or(0, |rules| {
            rules.collapsed[i]
                .iter()
                .filter(|&&c| !c)
                .count()
                .saturating_sub(1)
        })
    }

    /// Give the painter a logical gap index, center, perpendicular start and
    /// length for each visible segment. Every segment shares its gap's color.
    /// With rule-break: none the rule continues underneath spanning items.
    pub fn gap_segments(
        &self,
        i: usize,
        length: f32,
        continuous: bool,
        mut draw: impl FnMut(usize, f32, f32, f32),
    ) {
        let Some(rules) = &self.rules else { return };
        let cross = 1 - i;
        // Sweep across the gaps. Each spanning item blocks the intervening
        // rules over its other track range, even if the item is transparent.
        let mut events = Vec::new();
        if !continuous {
            for span in &rules.spanners {
                if span[i].len > 1 {
                    events.push((span[i].at, 1isize, span[cross]));
                    events.push((span[i].end() - 1, -1, span[cross]));
                }
            }
        }
        events.sort_unstable_by_key(|e| e.0);
        let mut changes = if events.is_empty() {
            Vec::new()
        } else {
            vec![0isize; self.at[cross].len() + 1]
        };
        let mut events = events.into_iter().peekable();
        let mut active = 0;
        let tracks =
            |axis: usize| (0..self.at[axis].len()).filter(move |&j| !rules.collapsed[axis][j]);
        for (index, (a, b)) in tracks(i).zip(tracks(i).skip(1)).enumerate() {
            let center = (self.at[i][a] + self.sizes[i][a] + self.at[i][b]) / 2.0;
            while let Some((_, delta, span)) = events.next_if(|e| e.0 <= a) {
                active += delta;
                changes[span.at] += delta;
                changes[span.end()] -= delta;
            }
            if active == 0 {
                draw(index, center, 0.0, length);
                continue;
            }
            // Break on track edges, excluding the adjacent cross gaps. Count
            // overlaps so the end of one item cannot uncover another.
            let mut depth = 0isize;
            let mut start = Some(0.0);
            let mut end = 0.0;
            for (j, change) in changes.iter().take(self.at[cross].len()).enumerate() {
                depth += change;
                if rules.collapsed[cross][j] {
                    continue;
                }
                if depth == 0 {
                    start.get_or_insert(self.at[cross][j]);
                    end = self.at[cross][j] + self.sizes[cross][j];
                } else if let Some(from) = start.take() {
                    if end > from {
                        draw(index, center, from, end - from);
                    }
                }
            }
            if let Some(from) = start.filter(|&from| length > from) {
                draw(index, center, from, length - from);
            }
        }
    }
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
    /// The directions in which a box takes its tracks from the grid it is in.
    fn follows(&self, id: Id) -> [bool; 2] {
        let n = self.node(id);
        let is_inside = |up: Id| self.nodes.get(up as usize).map(|n| &n.look);
        match (&n.look.tracks, is_inside(n.parent)) {
            (Some(t), Some(up))
                if n.look.display.is_grid()
                    && up.display.is_grid()
                    && up.mode.vertical == n.look.mode.vertical
                    && !matches!(n.kind, Kind::Replaced(_)) =>
            {
                [t.columns.follows, t.rows.follows]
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
            _ => self
                .len(look.gap[1 - i], rooms[i].0)
                .unwrap_or(0.0)
                .max(0.0),
        });
        let plan = self.plan(&look, &items, rooms, gap, given);
        let frame = Frame {
            id,
            look,
            plan,
            gap,
            sizes: std::array::from_fn(|i| {
                given[i].as_ref().map_or(Vec::new(), |g| g.sizes.clone())
            }),
        };
        for n in 0..frame.plan.items.len() {
            self.hand_down(&frame, n);
        }
        frame
    }
    /// Tells a grid within a grid about the tracks they share.
    fn hand_down(&mut self, f: &Frame, n: usize) {
        let (id, spans) = f.plan.items[n];
        let follows = self.follows(id);
        if follows == [false; 2] {
            return;
        }
        let e = self.edges(id, None);
        let ways = Self::ways(&f.look);
        let new = std::array::from_fn(|i| {
            follows[i].then(|| {
                let span = spans[i];
                let lead = f.plan.lead[i];
                let name = |l: usize| {
                    let l = l.checked_sub(lead)?;
                    f.plan.names[i].get(l).cloned()
                };
                let names = (span.at..=span.end()).map(|l| name(l).unwrap_or_default());
                let mut given = Given {
                    names: names.collect(),
                    sizes: Vec::new(),
                    count: span.len,
                    gap: f.gap[i],
                };
                if let Some(sizes) = f.sizes[i].get(span.range()) {
                    let look = &self.node(id).look;
                    let side = self.ends(&f.look, &e, ways[i]);
                    let track_area =
                        sizes.iter().sum::<f32>() + f.gap[i] * sizes.len().saturating_sub(1) as f32;
                    let content = (track_area - side[0] - side[1]).max(0.0);
                    let own = self
                        .len(look.gap[1 - i], Some(content))
                        .filter(|_| !look.gap[1 - i].is_auto());
                    let half = own.map_or(0.0, |own| (f.gap[i] - own) / 2.0);
                    given.sizes = sizes.to_vec();
                    let last = span.len - 1;
                    for (n, s) in given.sizes.iter_mut().enumerate() {
                        *s += if n > 0 { half } else { -side[0] };
                        *s += if n < last { half } else { -side[1] };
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
        let mut out = Vec::with_capacity(f.plan.items.len());
        let ways = Self::ways(&f.look);
        for &(id, spans) in &f.plan.items {
            let area = match f.sizes[0].get(spans[0].range()) {
                Some(s) if i == 1 => s.iter().sum::<f32>() + self.between(f, 0, spans[0]),
                _ => 0.0,
            };
            let mut load = Load {
                id,
                span: spans[i],
                edge: 0.0,
                area,
                tall: None,
                shim: 0.0,
                is_own: true,
                fixed: None,
                both: None,
                floor: None,
            };
            if !self.follows(id)[i] {
                out.push(load);
                continue;
            }
            // What is in a grid that follows this one stands in these tracks,
            // and the grid itself takes no more than its edges.
            let e = self.edges(id, Some(area));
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
            let room = (area - self.edges(id, Some(area)).inner_along(ways[0])).max(0.0);
            let room = (i == 1).then_some(room);
            let inner = self.deeper(4, |flow| {
                let mut sub = flow.frame(id, [(room, 0.0), (None, 0.0)], &given);
                if i == 1 && sub.sizes[0].is_empty() {
                    let goal = room.map_or(Goal::Open, Goal::Is);
                    sub.sizes[0] = flow.size_tracks(&sub, 0, goal, [0.0, f32::INFINITY], &mut []);
                }
                let half = match flow.node(id).look.gap[1 - i].is_auto() {
                    true => 0.0,
                    false => (sub.gap[i] - f.gap[i]) / 2.0,
                };
                (flow.loads(&sub, i), half)
            });
            let (inner, half) = inner;
            for mut l in inner {
                let first = l.span.at == 0;
                let last = l.span.end() == spans[i].len;
                l.edge += if first { before } else { half };
                l.edge += if last { after } else { half };
                l.span.at += spans[i].at;
                l.is_own = false;
                out.push(l);
            }
        }
        out
    }
    /// The gaps between the tracks something stands in.
    fn between(&self, f: &Frame, i: usize, span: Span) -> f32 {
        let empty = &f.plan.empty[i][span.range()];
        f.gap[i] * empty.iter().filter(|e| !**e).count().saturating_sub(1) as f32
    }
    /// The least and the most an item takes with its margins.
    fn both(&mut self, l: &mut Load, axis: usize, is_rows: bool) -> [f32; 2] {
        if let Some(x) = l.fixed {
            return [x, x];
        }
        if let Some(b) = l.both {
            return b;
        }
        let mut b = if is_rows {
            let x = self.across_lines(l, axis);
            [x, x]
        } else if let Some(h) = l.tall {
            let e = self.edges(l.id, None);
            let mut ask = Ask {
                known: [None; 2],
                room: [Room::Most; 2],
                whole: [None; 2],
                own: true,
                lift: 0.0,
                loose: false,
            };
            ask.whole[1 - axis] = Some(h);
            if self.node(l.id).look.size[1 - axis].is_auto() {
                ask.known[1 - axis] = Some((h - e.margin_along(1 - axis)).max(0.0));
            }
            let x = self.size_of(l.id, ask).size[axis] + e.margin_along(axis);
            [x, x]
        } else {
            self.wide_outside(l.id, axis)
        };
        b = b.map(|x| x + l.edge + l.shim);
        l.both = Some(b);
        b
    }
    /// How far an item goes across lines in columns of a known width.
    fn across_lines(&mut self, l: &Load, axis: usize) -> f32 {
        let e = self.edges(l.id, Some(l.area));
        let ask = self.item_ask(l.id, [Some(l.area), None], axis);
        self.size_of(l.id, ask).size[axis] + e.margin_along(axis)
    }
    /// What an item is told in an area, given as columns and rows. `axis` is
    /// the side of the page the rows are counted along.
    fn item_ask(&mut self, id: Id, area: [Option<f32>; 2], axis: usize) -> Ask {
        let along = 1 - axis;
        let look = self.node(id).look.clone();
        let mut whole = [None; 2];
        (whole[along], whole[axis]) = (area[0], area[1]);
        let e = self.edges(id, whole[0]);
        let mut ask = Ask {
            known: [None; 2],
            room: [Room::Most; 2],
            whole,
            own: true,
            lift: 0.0,
            loose: false,
        };
        let up = self.nodes.get(self.node(id).parent as usize);
        let up = up.and_then(|n| n.look.tracks.as_ref());
        let sides = up.map_or([None; 2], |t| [t.justify_items, t.align_items]);
        let own = look.stands_at();
        let sides = [own[0].or(sides[0]), own[1].or(sides[1])];
        let is_shown = matches!(self.node(id).kind, Kind::Replaced(_));
        let follows = self.follows(id);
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
                _ if has_shape => {
                    shaped[i] && crate::block::acts_auto(look.size[1 - axis], area[1 - i])
                }
                Some(AlignItems::Stretch) => true,
                // A picture keeps its size.
                None => !is_shown,
                _ => false,
            };
            let stretches = stretches && look.size[axis].is_auto() && !a && !b;
            if follows[i] {
                // It has the size of its tracks, whatever its style says.
                ask.known[axis] = Some(left);
            } else if stretches || look.size[axis] == Len::Stretch {
                let (least, most) = self.bounds(id, axis, Some(room), &e);
                ask.known[axis] = Some(left.min(most).max(least));
            }
        }
        if ask.known[along].is_none() && !is_shown && area[0].is_some() {
            ask.known[along] = Some(self.first_size(id, &ask, along, &e));
        }
        ask
    }
    /// The least an item can do with, by its style rather than its contents.
    fn floor(&mut self, l: &mut Load, axis: usize, is_rows: bool, slots: &[Slot]) -> f32 {
        if let Some(x) = l.fixed {
            return x;
        }
        if let Some(x) = l.floor {
            return x;
        }
        let look = self.node(l.id).look.clone();
        let [contents, _] = self.both(l, axis, is_rows);
        let size = look.size[axis];
        let by_itself = size.is_auto() || is_share(size) || size == Len::Stretch;
        let x = if !by_itself {
            contents
        } else {
            let e = self.edges(l.id, None);
            let edge = e.margin_along(axis) + l.edge + l.shim;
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
        let x = x.min(contents);
        l.floor = Some(x);
        x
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
                l.tall = *tall;
            }
            if is_rows {
                self.stand_together(&mut loads, axis);
            }
            self.fit_contents(&mut slots, &mut loads, axis, is_rows, gap);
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
    /// Items of a row that stand on the same line push each other down.
    fn stand_together(&mut self, loads: &mut [Load], axis: usize) {
        let mut lines: Vec<(usize, f32)> = Vec::new();
        let mut stands: Vec<(usize, f32)> = Vec::new();
        for (n, l) in loads.iter().enumerate() {
            if l.is_own && axis == 1 && self.is_on_line(l.id) {
                stands.push((n, 0.0));
            }
        }
        for (n, down) in &mut stands {
            let l = loads[*n].clone();
            *down = self.first_line(&l, axis);
            match lines.iter_mut().find(|x| x.0 == l.span.at) {
                Some(x) => x.1 = x.1.max(*down),
                None => lines.push((l.span.at, *down)),
            }
        }
        for (n, down) in stands {
            let l = &mut loads[n];
            let most = lines.iter().find(|x| x.0 == l.span.at);
            l.shim = most.map_or(0.0, |x| x.1 - down);
        }
    }
    fn is_on_line(&self, id: Id) -> bool {
        let n = self.node(id);
        let floats = n.look.margin[0].is_auto() || n.look.margin[2].is_auto();
        if floats || self.follows(id)[1] {
            return false;
        }
        let own = n.look.tracks.as_ref().and_then(|t| t.align_self);
        let up = || {
            let up = self.nodes.get(n.parent as usize)?;
            up.look.tracks.as_ref()?.align_items
        };
        own.or_else(up) == Some(AlignItems::Baseline)
    }
    /// How far down the first line of an item is, from its margin.
    fn first_line(&mut self, l: &Load, axis: usize) -> f32 {
        let e = self.edges(l.id, Some(l.area));
        let ask = self.item_ask(l.id, [Some(l.area), None], axis);
        let got = self.size_of(l.id, ask);
        e.margin[0] + got.first.unwrap_or(got.size[1])
    }
    /// Makes tracks large enough for what is in them.
    fn fit_contents(
        &mut self,
        slots: &mut [Slot],
        loads: &mut [Load],
        axis: usize,
        is_rows: bool,
        gap: f32,
    ) {
        let crosses = |slots: &[Slot], l: &Load| slots[l.span.range()].iter().any(Slot::is_part);
        for l in loads.iter_mut().filter(|l| l.span.len == 1) {
            let s = slots[l.span.at];
            if s.empty || !(s.by_contents() || s.up_to_contents()) {
                continue;
            }
            let [least, most] = self.both(l, axis, is_rows);
            if s.by_contents() {
                let floor = match s.track.least {
                    Len::MinContent => least,
                    Len::MaxContent => most,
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
            if l.span.len > 1 {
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
                            let need = self.floor(l, axis, is_rows, slots);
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
        let mut f = self.frame(id, [(None, 0.0); 2], &given);
        let edge = e.inner_along(Self::ways(&f.look)[0]);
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
        let before = std::mem::take(&mut self.node_mut(id).place.sunk);
        let mut e = self.edges(id, ask.whole[0]);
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
            let room = line.map(|w| w - e.inner_along(0));
            self.title(id, room, &e);
            e = self.edges(id, ask.whole[0]);
        }
        let mut named = ask.known[across];
        if named.is_none() && ask.own {
            named = match (look.size[across], ask.room[across]) {
                (Len::Stretch, Room::Is(r)) => Some(r),
                (l, _) => self.named(id, l, across, ask.whole[across], &e),
            };
            if let (None, Some(r), Some(w), true) =
                (named, look.ratio, line, look.size[across].is_auto())
            {
                named = Some(crate::block::across_ratio(
                    w,
                    r.0,
                    across,
                    look.border_box,
                    &e,
                ));
            }
        }
        if look.ignores_contents[across] {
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
        let mut inside = is(goal);
        if let (None, Some(h)) = (&given[1], high) {
            f.gap[1] = self.len(look.gap[0], Some(h)).unwrap_or(0.0).max(0.0);
        }
        let inf = [0.0, f32::INFINITY];
        let is_known = given.map(|g| g.is_some_and(|g| !g.sizes.is_empty()));
        if !is_known[0] {
            f.sizes[0] = self.size_tracks(&f, 0, goal, inf, &mut []);
            if is(goal).is_none() && self.has_shares(&f, 0) {
                // Shares are of what came out without them.
                let whole = self.whole(&f, 0);
                inside = Some(whole);
                f.sizes[0] = self.size_tracks(&f, 0, Goal::Is(whole), inf, &mut []);
            }
        }
        let inside = inside.unwrap_or_else(|| self.whole(&f, 0));
        let mut tall = high;
        if !is_known[1] {
            tall = Some(self.size_rows(&mut f, high, limits));
            let new = self.size_by_rows(&mut f, goal, high, limits, is_known[0]);
            tall = new.or(tall);
        }
        let tall = tall.unwrap_or_else(|| self.whole(&f, 1));
        let rooms = [inside, tall];
        let mut size = [0.0; 2];
        size[along] = line.unwrap_or(inside + e.inner_along(along));
        size[across] = named.unwrap_or(tall + edge);
        let t = Self::tracks_of(&look);
        let sides = [t.justify_content, t.align_content];
        let at: [Vec<f32>; 2] =
            std::array::from_fn(|i| self.track_places(&f, i, rooms[i], sides[i]));
        let ways = [along, across];
        let turned = Self::turned(&look);
        let start = [e.inner()[3], e.inner()[0]];
        let end = [e.inner()[1], e.inner()[2]];
        let begin = |i: usize| match turned[ways[i]] {
            true => end[ways[i]],
            false => start[ways[i]],
        };
        // The line a grid stands on is that of its first row.
        let mut first: Option<f32> = None;
        let mut first_at = (usize::MAX, false, usize::MAX);
        let shims = self.shims(&f, across);
        if keeps {
            self.store_edges(id, &e);
            self.node_mut(id).place.size = size;
        }
        for (n, &(k, spans)) in f.plan.items.iter().enumerate() {
            let here = (spans[1].at, shims[n].is_none(), spans[0].at);
            let is_first = here < first_at;
            if !keeps && !is_first {
                continue;
            }
            let mut area = [[0.0f32; 2]; 2];
            for i in 0..2 {
                let from = at[i][spans[i].at];
                let last = spans[i].end() - 1;
                area[i] = [from, (at[i][last] + f.sizes[i][last] - from).max(0.0)];
            }
            let mut ask = self.item_ask(k, [Some(area[0][1]), Some(area[1][1])], across);
            if shims[n].is_some() {
                ask.known[across] = None;
            }
            let got = match keeps {
                true => self.by_itself(k, ask),
                false => self.size_of(k, ask),
            };
            let mut whole = [None; 2];
            (whole[along], whole[across]) = (Some(area[0][1]), Some(area[1][1]));
            let mut m = self.edges(k, whole[0]);
            let mut place = [0.0; 2];
            let own = self.node(k).look.stands_at();
            let sides = [own[0].or(t.justify_items), own[1].or(t.align_items)];
            let follows = self.follows(k);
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
                let by = match (m.auto[a] || m.auto[b] || follows[i], sides[i]) {
                    (true, _) => 0.0,
                    (_, Some(AlignItems::Center)) => left / 2.0,
                    (_, Some(AlignItems::End | AlignItems::FlexEnd)) => left,
                    _ => 0.0,
                };
                let down = if i == 1 { shims[n].unwrap_or(0.0) } else { 0.0 };
                place[axis] = begin(i) + area[i][0] + m.margin[a] + by + down;
                if turned[axis] {
                    place[axis] = size[axis] - place[axis] - got.size[axis];
                }
            }
            if is_first {
                first_at = here;
                first = Some(place[1] + got.first.unwrap_or(got.size[1]));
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
            first: first.filter(|_| !look.mode.vertical),
            last: first.filter(|_| !look.mode.vertical),
        };
        if !keeps {
            // What is seen stays as it was laid out.
            self.node_mut(id).place.sunk = before;
            return got;
        }
        self.keep_lines(&f, at, &e, begin(0), begin(1));
        let kids = self.node(id).kids.clone();
        for &k in kids.iter() {
            if self.node(k).look.is_out() {
                // Use the grid's content box except on axes where this
                // grid supplies a containing block with explicit lines.
                let mut inner = e.inner();
                if let Some(area) = self.area_of(k, id) {
                    let lines = self.lines_of(k, &f.plan);
                    for (i, axis) in Self::ways(&look).into_iter().enumerate() {
                        if lines[i] != [None; 2] {
                            let (near, far) = if axis == 0 { (3, 1) } else { (0, 2) };
                            inner[near] = e.border[near] + area[axis];
                            inner[far] = size[axis] - inner[near] - area[axis + 2];
                        }
                    }
                }
                let still = self.still_in_tracks(id, k, size, inner);
                let p = &mut self.node_mut(k).place;
                (p.still, p.still_in) = (still, id);
            }
        }
        got
    }
    /// How large all tracks are together.
    fn whole(&self, f: &Frame, i: usize) -> f32 {
        let len = f.sizes[i].len();
        if len == 0 {
            return 0.0;
        }
        f.sizes[i].iter().sum::<f32>() + self.between(f, i, Span { at: 0, len })
    }
    /// Whether some track or gap is a share of the whole.
    fn has_shares(&self, f: &Frame, i: usize) -> bool {
        is_share(f.look.gap[1 - i])
            || f.plan.tracks[i].iter().any(|t| {
                is_share(t.least) || matches!(t.most, Most::Is(l) | Most::Fit(l) if is_share(l))
            })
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
        if high.is_none() && self.has_shares(f, 1) {
            f.gap[1] = self.len(f.look.gap[0], Some(whole)).unwrap_or(0.0).max(0.0);
            f.sizes[1] = self.size_tracks(f, 1, Goal::Is(whole), limits, &mut []);
        }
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
        let [along, across] = Self::ways(&f.look);
        let mut talls = vec![None; f.plan.items.len()];
        for (n, &(k, spans)) in f.plan.items.iter().enumerate() {
            let node = self.node(k);
            let natural = match node.kind {
                Kind::Replaced(r) => r.ratio.is_some(),
                _ => false,
            };
            let look = &node.look;
            let own = look.tracks.as_ref().and_then(|t| t.align_self);
            let up = f.look.tracks.as_ref().and_then(|t| t.align_items);
            let stretches = look.size[across].is_auto()
                && match own.or(up) {
                    Some(AlignItems::Stretch) => true,
                    None => !matches!(node.kind, Kind::Replaced(_)),
                    _ => false,
                };
            if (natural || look.ratio.is_some())
                && look.size[along].is_auto()
                && (is_share(look.size[across]) || stretches)
            {
                let sizes: f32 = f.sizes[1][spans[1].range()].iter().sum();
                talls[n] = Some(sizes + self.between(f, 1, spans[1]));
            }
        }
        if is_known || talls.iter().all(Option::is_none) {
            return None;
        }
        let new = self.size_tracks(f, 0, goal, [0.0, f32::INFINITY], &mut talls);
        if new != f.sizes[0] {
            f.sizes[0] = new;
            return Some(self.size_rows(f, high, limits));
        }
        None
    }
    /// Where each track begins in the room there is.
    fn track_places(&self, f: &Frame, i: usize, room: f32, side: Option<AlignContent>) -> Vec<f32> {
        let left = room - self.whole(f, i);
        let empty = &f.plan.empty[i];
        let count = empty.iter().filter(|e| !**e).count() as f32;
        let free = left.max(0.0);
        let (mut at, more) = match side {
            Some(AlignContent::End | AlignContent::FlexEnd) => (left, 0.0),
            Some(AlignContent::Center) => (left / 2.0, 0.0),
            Some(AlignContent::SpaceBetween) if count > 1.0 => (0.0, free / (count - 1.0)),
            Some(AlignContent::SpaceAround) if count > 0.0 => (free / count / 2.0, free / count),
            Some(AlignContent::SpaceEvenly) => (free / (count + 1.0), free / (count + 1.0)),
            _ => (0.0, 0.0),
        };
        let mut out = Vec::with_capacity(f.sizes[i].len());
        for (size, empty) in f.sizes[i].iter().zip(empty) {
            out.push(at);
            if !empty {
                at += size + f.gap[i] + more;
            }
        }
        out
    }
    /// How far down items go that stand on one line with others.
    fn shims(&mut self, f: &Frame, across: usize) -> Vec<Option<f32>> {
        let is = |flow: &Flow, k: Id| across == 1 && flow.is_on_line(k);
        if !f.plan.items.iter().any(|&(k, _)| is(self, k)) {
            return vec![None; f.plan.items.len()];
        }
        let mut loads = self.loads(f, 1);
        self.stand_together(&mut loads, across);
        let own = loads.iter().filter(|l| l.is_own);
        own.map(|l| is(self, l.id).then_some(l.shim)).collect()
    }
    /// Keeps what others may ask of the tracks, and the areas of boxes that
    /// are placed by hand.
    fn keep_lines(&mut self, f: &Frame, at: [Vec<f32>; 2], e: &Edges, x: f32, y: f32) {
        let ways = Self::ways(&f.look);
        let turned = Self::turned(&f.look);
        let border = [e.border[3], e.border[0]];
        let far = [e.border[1], e.border[2]];
        let size = self.node(f.id).place.size;
        let mut areas = Vec::new();
        let kids = self.node(f.id).kids.clone();
        for &k in kids.iter() {
            if !self.node(k).look.is_out() {
                continue;
            }
            let lines = self.lines_of(k, &f.plan);
            // A child positioned against another ancestor still gets its
            // static position from this grid, but ignores its grid lines.
            // In particular, a relative grid can hold absolute children
            // without holding fixed ones.
            if lines == [[None; 2]; 2] || self.holder(k) != f.id {
                continue;
            }
            let mut area = [0.0; 4];
            for i in 0..2 {
                let axis = ways[i];
                let whole = size[axis] - border[axis] - far[axis];
                let first = if turned[axis] { far } else { border }[axis];
                let line = |l: usize, is_end: bool| {
                    let track = if is_end { l.checked_sub(1) } else { Some(l) };
                    let end = match (track.and_then(|t| Some((t, *at[i].get(t)?))), is_end) {
                        (Some((_, a)), false) => a,
                        (Some((t, a)), true) => a + f.sizes[i][t],
                        // The line after the last track is where that ends.
                        (None, false) => {
                            let last = at[i].len().checked_sub(1);
                            last.map_or(0.0, |t| at[i][t] + f.sizes[i][t])
                        }
                        (None, true) => 0.0,
                    };
                    [x, y][i] - first + end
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
            areas.push((k, area));
        }
        let lines = Lines {
            at,
            sizes: f.sizes.clone(),
            areas,
            rules: f.look.gap_rules.then(|| {
                Box::new(Rules {
                    collapsed: f.plan.empty.clone(),
                    spanners: f
                        .plan
                        .items
                        .iter()
                        .filter_map(|&(_, span)| span.iter().any(|s| s.len > 1).then_some(span))
                        .collect(),
                })
            }),
        };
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
        self.grids.insert(f.id, Rc::new(lines));
    }
    /// The part of a grid a box placed by hand is measured from, if its style
    /// names one.
    pub(crate) fn area_of(&self, id: Id, holder: Id) -> Option<[f32; 4]> {
        let look = &self.nodes.get(holder as usize)?.look;
        if !look.display.is_grid() || self.node(id).parent != holder {
            return None;
        }
        let areas = &self.grids.get(&holder)?.areas;
        areas.iter().find(|a| a.0 == id).map(|a| a.1)
    }
    /// The tracks of a grid as they were laid out: columns, then rows.
    pub fn grid_lines(&self, id: Id) -> Option<&Rc<Lines>> {
        self.grids.get(&id)
    }
}
