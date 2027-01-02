//! Lanes: a grid that has tracks one way only. Along those its items stand one
//! after the other, each where there is room first.

use super::{Frame, Goal};
use crate::places::Span;
use crate::style::{AlignContent, Lanes, Look};
use crate::{Flow, Id};

/// So many places are looked at for all items together when tracks are sized.
/// Beyond that those who look at each other are too many to matter.
pub(super) const PLACES: usize = 20_000;

/// The gaps that items over several lanes leave behind them, lane by lane.
type Holes = Vec<Vec<[f32; 2]>>;

impl Frame {
    fn lanes(&self) -> Option<Lanes> {
        self.look.tracks.as_ref()?.lanes
    }
    /// The places an item may come to stand in, as far as its tracks have to be
    /// large enough for it there. That is one for all but those in lanes.
    pub(super) fn starts(&self, n: usize, i: usize, span: Span) -> Vec<usize> {
        if i != 1 - self.plan.stack.unwrap_or(1 - i) || self.plan.loose.get(n) != Some(&true) {
            return vec![span.at];
        }
        let empty = &self.plan.empty[i];
        let most = PLACES.div_ceil(self.plan.items.len());
        let last = empty.len().saturating_sub(span.len);
        let is_open = |at: &usize| !empty[*at..at + span.len].contains(&true);
        let mut all: Vec<usize> = match self.lanes().is_some_and(|l| l.tracks_back) {
            true => (0..=last).rev().filter(is_open).take(most).collect(),
            false => (0..=last).filter(is_open).take(most).collect(),
        };
        if all.is_empty() {
            all.push(0);
        }
        all
    }
}
impl Flow {
    /// The way items follow each other in a grid with lanes: 0 for one after
    /// the other along columns, 1 along rows.
    pub(crate) fn stacks(look: &Look) -> Option<usize> {
        let lanes = look.tracks.as_ref()?.lanes?;
        look.display.is_grid().then_some(usize::from(!lanes.rows))
    }
    /// Whether things go from the end to the start, along columns and along rows.
    pub(crate) fn lanes_back(look: &Look) -> [bool; 2] {
        let lanes = look.tracks.as_ref().and_then(|t| t.lanes);
        match (Self::stacks(look), lanes) {
            (Some(0), Some(l)) => [l.fills_back, l.tracks_back],
            (Some(_), Some(l)) => [l.tracks_back, l.fills_back],
            _ => [false; 2],
        }
    }
    /// Sizes the lanes and puts all items in them. Returns the room within the
    /// grid, along columns and along rows.
    pub(super) fn size_lanes(
        &mut self,
        f: &mut Frame,
        goal: Goal,
        high: Option<f32>,
        limits: [f32; 2],
        is_known: [bool; 2],
    ) -> [f32; 2] {
        let mut rooms = [0.0; 2];
        if f.plan.stack == Some(1) {
            rooms[0] = self.size_columns(f, goal, is_known[0]);
            let whole = self.stack(f, None);
            rooms[1] = high.unwrap_or(whole.min(limits[1]).max(limits[0]));
        } else {
            rooms[1] = match is_known[1] {
                true => high.unwrap_or_else(|| self.whole(f, 1)),
                false => self.size_rows(f, high, limits),
            };
            let (wide, by_words) = match goal {
                Goal::Is(x) => (Some(x), None),
                Goal::Least => (None, Some(0)),
                Goal::Open | Goal::Most => (None, Some(1)),
            };
            let whole = self.stack(f, by_words);
            rooms[0] = wide.unwrap_or(whole);
        }
        for n in 0..f.plan.items.len() {
            self.hand_down(f, n);
        }
        rooms
    }
    /// The narrowest and the widest a grid is whose lanes are rows.
    pub(super) fn lanes_wide(
        &mut self,
        f: &mut Frame,
        high: Option<f32>,
        least: f32,
        is_known: bool,
    ) -> [f32; 2] {
        if !is_known {
            self.size_rows(f, high, [least, f32::INFINITY]);
        }
        let before = (f.plan.items.clone(), f.plan.loose.clone());
        [0, 1].map(|by| {
            (f.plan.items, f.plan.loose) = before.clone();
            self.stack(f, Some(by))
        })
    }
    /// How long an item is with its margins the way items follow each other, in
    /// lanes that are so large together. `by_words` asks for the least or the
    /// most it takes, where nobody knows the room yet.
    fn length_in(&mut self, f: &Frame, id: Id, area: f32, by_words: Option<usize>) -> f32 {
        let stack = f.plan.stack.unwrap_or(1);
        let ways = Self::ways(&f.look);
        let axis = ways[stack];
        if let Some(by) = by_words {
            if self.node(id).look.mode.line() == axis {
                if stack == 0 && self.goes_by_rows(&f.look, id) {
                    return self.wide_by_height(id, axis, area);
                }
                return self.wide_outside(id, axis)[by];
            }
        }
        let mut areas = [f.stack_room; 2];
        areas[1 - stack] = Some(area);
        let e = self.edges(id, areas[0]);
        let ask = self.item_ask(id, areas, ways[1]);
        self.size_of(id, ask).size[axis] + e.margin_along(axis)
    }
    /// Puts each item where it goes in least, and returns how long that makes
    /// the longest lane.
    fn stack(&mut self, f: &mut Frame, by_words: Option<usize>) -> f32 {
        let (Some(stack), Some(lanes)) = (f.plan.stack, f.lanes()) else {
            return 0.0;
        };
        let across = 1 - stack;
        let gap = f.gap[stack];
        let count = f.plan.empty[across].len();
        let whole = self.whole(f, across);
        let slack = match lanes.slack {
            Some(l) => self.len(l, Some(whole)).unwrap_or(0.0).max(0.0),
            None => f32::INFINITY,
        };
        // How far each lane is filled, the next item's gap included.
        let mut ends = vec![0.0f32; count];
        let mut holes: Holes = vec![Vec::new(); if lanes.dense { count } else { 0 }];
        // The line at which the last item ended, on the way lanes are filled.
        let back = lanes.tracks_back;
        let mut next = if back { count } else { 0 };
        f.at_in_stack.clear();
        for n in 0..f.plan.items.len() {
            let (id, spans) = f.plan.items[n];
            let span = spans[across];
            if span.end() > count {
                f.at_in_stack.push([0.0; 2]);
                continue;
            }
            let starts = f.starts(n, across, span);
            if lanes.dense {
                if let Some((at, from, len)) = self.hole(f, n, &starts, &mut holes, by_words) {
                    f.plan.items[n].1[across].at = at;
                    f.at_in_stack.push([from, len]);
                    continue;
                }
            }
            let end = |at: &usize| ends[*at..at + span.len].iter().copied().fold(0.0, f32::max);
            let least = starts.iter().map(end).fold(f32::INFINITY, f32::min);
            let is_near = |at: &&usize| end(at) <= least + slack + 0.001;
            let is_after = |at: usize| match back {
                true => at + span.len <= next,
                false => at >= next,
            };
            let after = starts.iter().filter(|at| is_after(**at)).find(is_near);
            let at = *after.or(starts.iter().find(is_near)).unwrap_or(&span.at);
            let from = end(&at);
            f.plan.items[n].1[across].at = at;
            let len = self.length_at(f, n, by_words);
            for (t, e) in ends.iter_mut().enumerate().skip(at).take(span.len) {
                if lanes.dense && from - gap > *e {
                    holes[t].push([*e, from - gap]);
                }
                *e = from + len + gap;
            }
            next = if back { at } else { at + span.len };
            f.at_in_stack.push([from, len]);
            debug_assert!(id == f.plan.items[n].0);
        }
        f.plan.loose.clear();
        let ends = ends.into_iter().fold(0.0, f32::max);
        let whole = match f.plan.items.is_empty() {
            true => 0.0,
            false => (ends - gap).max(0.0),
        };
        f.sizes[stack] = vec![whole];
        if by_words.is_none() {
            // The last one of a lane has what the box is higher as well, unless
            // all of them are put somewhere in it.
            let t = Self::tracks_of(&f.look);
            let side = [t.justify_content, t.align_content][stack];
            let is_free = matches!(side, None | Some(AlignContent::Stretch));
            let room = f.stack_room.filter(|_| is_free).unwrap_or(0.0);
            Self::give_room(f, across, whole.max(room));
        }
        whole
    }
    /// What has nothing right after it in its lanes, as something over several
    /// of them comes next or nothing at all, may stand anywhere up to there.
    fn give_room(f: &mut Frame, across: usize, whole: f32) {
        let gap = f.gap[1 - across];
        let mut lanes: Vec<Vec<(f32, usize)>> = vec![Vec::new(); f.plan.empty[across].len()];
        for (n, (_, spans)) in f.plan.items.iter().enumerate() {
            let from = f.at_in_stack.get(n).map_or(0.0, |a| a[0]);
            for t in spans[across].range() {
                if let Some(l) = lanes.get_mut(t) {
                    l.push((from, n));
                }
            }
        }
        let mut ends = vec![whole; f.plan.items.len()];
        for l in &mut lanes {
            l.sort_by(|a, b| a.0.total_cmp(&b.0));
            for two in l.windows(2) {
                let end = &mut ends[two[0].1];
                *end = end.min(two[1].0 - gap);
            }
        }
        for (place, end) in f.at_in_stack.iter_mut().zip(ends) {
            place[1] = place[1].max(end - place[0]);
        }
    }
    /// The length of an item that has got its lanes.
    fn length_at(&mut self, f: &Frame, n: usize, by_words: Option<usize>) -> f32 {
        let (id, spans) = f.plan.items[n];
        let across = 1 - f.plan.stack.unwrap_or(1);
        self.hand_down(f, n);
        let area = self.area(f, across, spans[across]).unwrap_or(0.0);
        self.length_in(f, id, area, by_words)
    }
    /// The nearest gap an item fits in that others have left: its first lane,
    /// how far in it is, and how long the item is there.
    fn hole(
        &mut self,
        f: &mut Frame,
        n: usize,
        starts: &[usize],
        holes: &mut Holes,
        by_words: Option<usize>,
    ) -> Option<(usize, f32, f32)> {
        let stack = f.plan.stack?;
        let gap = f.gap[stack];
        let len = f.plan.items[n].1[1 - stack].len;
        let mut best: Option<(usize, f32, f32)> = None;
        for &at in starts {
            let lanes = at..at + len;
            if holes[lanes.clone()].iter().any(Vec::is_empty) {
                continue;
            }
            f.plan.items[n].1[1 - stack].at = at;
            let long = self.length_at(f, n, by_words);
            let fits = |from: f32| {
                let is_in = |h: &[f32; 2]| h[0] <= from + 0.001 && from + long <= h[1] + 0.001;
                holes[lanes.clone()].iter().all(|l| l.iter().any(is_in))
            };
            let all = holes[lanes.clone()].iter().flatten().map(|h| h[0]);
            let from = all.filter(|x| fits(*x)).fold(f32::INFINITY, f32::min);
            if from < best.map_or(f32::INFINITY, |b| b.1) {
                best = Some((at, from, long));
            }
        }
        let (at, from, long) = best?;
        for lane in &mut holes[at..at + len] {
            let is_in = |h: &[f32; 2]| h[0] <= from + 0.001 && from + long <= h[1] + 0.001;
            let Some(i) = lane.iter().position(is_in) else {
                continue;
            };
            let old = lane.swap_remove(i);
            let rest = [[old[0], from - gap], [from + long + gap, old[1]]];
            lane.extend(rest.into_iter().filter(|h| h[1] > h[0]));
        }
        best
    }
}
