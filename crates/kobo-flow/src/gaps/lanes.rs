//! The gaps in a grid with lanes. Those between lanes go all the way along
//! these, behind whatever stands over more than one of them. Those between
//! items that follow each other are as wide as one lane, and each lane has its
//! own.

use super::{Gap, Part, Way, MOST};
use crate::places::Span;
use std::ops::Range;

/// This much is not told from nothing.
const NEAR: f32 = 0.01;

/// Where an item has come to stand, in the way lanes go and in the way items
/// follow each other in them.
#[derive(Clone, Debug, Default)]
pub(crate) struct Stood {
    pub lanes: Range<usize>,
    /// How far its lanes were filled when it was put there.
    pub filled: f32,
    /// The room it was given along its lanes.
    pub room: [f32; 2],
    /// From where to where it is along its lanes, with and without its margins.
    pub outer: [f32; 2],
    pub body: [f32; 2],
    /// From where to where it is across them.
    pub across: [f32; 2],
}
impl Stood {
    pub(crate) fn new(span: Span, filled: f32) -> Self {
        Self {
            lanes: span.range(),
            filled,
            ..Self::default()
        }
    }
}

/// A grid with lanes once everything in it has its place.
pub(crate) struct Lanes<'a> {
    /// The way items follow each other: 0 along columns, and 1 along rows.
    pub stack: usize,
    /// Where each lane is, and how large, and which ones take no room.
    pub at: &'a [f32],
    pub sizes: &'a [f32],
    pub empty: &'a [bool],
    pub items: &'a [Stood],
    /// The gap between items that follow each other.
    pub gap: f32,
    /// From where to where the gaps between lanes go.
    pub bounds: [f32; 2],
    pub axes: [usize; 2],
    pub ways: [Way; 2],
    /// Whether things go from the end to the start: the items in each lane, and
    /// the search for a lane among them all.
    pub back: [bool; 2],
}

/// A stretch along the lanes at which no line goes between two of them.
#[derive(Clone, Copy)]
struct Stop {
    at: [f32; 2],
    /// How wide the gaps are that it begins and ends with, if it does.
    ends: [Option<f32>; 2],
    /// Where something stands over both lanes in it.
    over: Option<[f32; 2]>,
}

impl Lanes<'_> {
    pub(crate) fn gaps(&self) -> Vec<Gap> {
        let mut all = Vec::new();
        let count = self.at.len().min(self.sizes.len());
        let cells: usize = self.items.iter().map(|i| i.lanes.len()).sum();
        if cells.saturating_add(count) > MOST {
            return all;
        }
        let is_seen = |t: &usize| !self.empty.get(*t).is_some_and(|e| *e);
        let seen: Vec<usize> = (0..count).filter(is_seen).collect();
        let mut lanes: Vec<Vec<usize>> = vec![Vec::new(); count];
        for (n, i) in self.items.iter().enumerate() {
            for t in i.lanes.clone() {
                if let Some(l) = lanes.get_mut(t) {
                    l.push(n);
                }
            }
        }
        for l in &mut lanes {
            // Later items may have gone back to where there was room.
            l.sort_by(|a, b| self.items[*a].filled.total_cmp(&self.items[*b].filled));
        }
        let [back, is_last_first] = self.back;
        for (nth, two) in seen.windows(2).enumerate() {
            let (a, b) = (two[0], two[1]);
            let end = self.at[a] + self.sizes[a];
            let of = seen.len() - 1;
            all.push(Gap {
                is_row: self.stack == 0,
                axis: self.axes[1 - self.stack],
                nth: if is_last_first { of - 1 - nth } else { nth },
                of,
                middle: self.ways[1 - self.stack].at((end + self.at[b]) / 2.0),
                wide: (self.at[b] - end).max(0.0),
                parts: self.between(a, b, &lanes, back),
                joins: false,
            });
        }
        for (s, &t) in seen.iter().enumerate() {
            // One that has more taken away than there is of it ends too soon.
            let [from, to] = [self.at[t], self.at[t] + self.sizes[t].max(0.0)];
            let before = s.checked_sub(1).map(|p| seen[p]);
            let before = before.map(|p| (from - self.at[p] - self.sizes[p]).max(0.0));
            let after = seen.get(s + 1).map(|&n| (self.at[n] - to).max(0.0));
            let way = self.ways[1 - self.stack];
            for (nth, &n) in lanes[t].iter().skip(1).enumerate() {
                let [a, b] = self.before(&self.items[n], back);
                all.push(Gap {
                    is_row: self.stack == 1,
                    axis: self.axes[self.stack],
                    nth,
                    of: lanes[t].len() - 1,
                    middle: self.ways[self.stack].at((a + b) / 2.0),
                    wide: self.gap,
                    parts: vec![Part {
                        from: way.at(from),
                        to: way.at(to),
                        beside: [true; 2],
                        is_between: true,
                        ends: [before, after],
                        ..Part::default()
                    }],
                    joins: false,
                });
            }
        }
        all
    }
    /// The gap before an item in its lanes. What it does with the room it has
    /// does not move that.
    fn before(&self, i: &Stood, back: bool) -> [f32; 2] {
        match back {
            true => [i.room[1], i.room[1] + self.gap],
            false => [i.room[0] - self.gap, i.room[0]],
        }
    }
    /// What there is of the gap between two lanes.
    fn between(&self, a: usize, b: usize, lanes: &[Vec<usize>], back: bool) -> Vec<Part> {
        let way = self.ways[self.stack];
        let is_over = |i: &Stood| i.lanes.contains(&a) && i.lanes.contains(&b);
        let stops = self.stops([&lanes[a], &lanes[b]], is_over, back);
        // Something over several lanes may be too small to reach each of them.
        let mut bodies = [a, b].map(|t| {
            let [from, to] = [self.at[t], self.at[t] + self.sizes[t]];
            let is_in = |i: &&Stood| {
                !is_over(i) && i.across[0] <= to - NEAR.min(to - from) && i.across[1] > from
            };
            let own = lanes[t].iter().map(|n| &self.items[*n]).filter(is_in);
            own.map(|i| i.body).collect::<Vec<_>>()
        });
        for b in &mut bodies {
            b.sort_by(|a, b| a[0].total_cmp(&b[0]));
        }
        let mut firsts = [0usize; 2];
        let mut parts: Vec<Part> = Vec::new();
        let [start, end] = self.bounds;
        let mut from = start;
        let mut open = None;
        let last = Stop {
            at: [end; 2],
            ends: [None; 2],
            over: None,
        };
        for stop in stops.into_iter().chain([last]) {
            let to = stop.at[0].min(end);
            if to > from + NEAR {
                let here = [0, 1].map(|n| {
                    let all = &bodies[n];
                    while all.get(firsts[n]).is_some_and(|x| x[1] <= from) {
                        firsts[n] += 1;
                    }
                    let own = all[firsts[n]..].iter().take_while(|x| x[0] < to);
                    let own = own.map(|x| [x[0].max(from), x[1].min(to)]);
                    own.filter(|x| x[1] > x[0] + NEAR).collect::<Vec<_>>()
                });
                let beside = here.each_ref().map(|h| !h.is_empty());
                let ends = [open, stop.ends[0].filter(|_| stop.at[0] < end)];
                self.fill([from, to], &shared(&here), beside, ends, &mut parts);
            }
            if let Some([a, b]) = stop.over {
                let [a, b] = [a.max(start), b.min(end)];
                if b > a {
                    parts.push(Part {
                        from: way.at(a),
                        to: way.at(b),
                        is_covered: true,
                        ..Part::default()
                    });
                }
            }
            from = from.max(stop.at[1]);
            open = stop.ends[1];
        }
        parts
    }
    /// A stretch of a gap that nothing crosses, in as many parts as it takes to
    /// say where something stands on both sides.
    fn fill(
        &self,
        [from, to]: [f32; 2],
        both: &[[f32; 2]],
        beside: [bool; 2],
        ends: [Option<f32>; 2],
        parts: &mut Vec<Part>,
    ) {
        let way = self.ways[self.stack];
        let first = parts.len();
        let mut push = |a: f32, b: f32, is_between: bool| {
            if b > a {
                parts.push(Part {
                    from: way.at(a),
                    to: way.at(b),
                    beside,
                    is_between,
                    goes_on: parts.len() > first,
                    ..Part::default()
                });
            }
        };
        let mut at = from;
        for &[a, b] in both {
            // What is this close to the end goes up to there.
            let a = if a <= at + NEAR { at } else { a };
            let b = if b >= to - NEAR { to } else { b };
            push(at, a, false);
            push(a, b, true);
            at = b;
        }
        push(at, to, false);
        if let Some(p) = parts.get_mut(first) {
            p.ends[0] = ends[0];
        }
        if let Some(p) = parts.last_mut() {
            p.ends[1] = ends[1];
        }
    }
    /// Where the gap between two lanes is crossed: by the gaps between the items
    /// in the one and in the other, and by what stands over both.
    fn stops(&self, own: [&[usize]; 2], is_over: impl Fn(&Stood) -> bool, back: bool) -> Vec<Stop> {
        let mut all: Vec<[f32; 2]> = Vec::new();
        for lane in own {
            let items = lane.iter().skip(1).map(|n| &self.items[*n]);
            all.extend(items.map(|i| self.before(i, back)));
        }
        all.sort_by(|a, b| a[0].total_cmp(&b[0]));
        // Gaps that lie beside each other are one to what they cross.
        let mut cuts: Vec<[f32; 2]> = Vec::with_capacity(all.len());
        for c in all {
            match cuts.last_mut() {
                Some(l) if c[0] <= l[1] + NEAR => l[1] = l[1].max(c[1]),
                _ => cuts.push(c),
            }
        }
        let mut stops: Vec<Stop> = Vec::with_capacity(cuts.len());
        stops.extend(cuts.into_iter().map(|at| Stop {
            at,
            ends: [Some(at[1] - at[0]); 2],
            over: None,
        }));
        let over = own[0]
            .iter()
            .map(|n| &self.items[*n])
            .filter(|i| is_over(i));
        stops.extend(over.map(|i| {
            let [a, b] = [i.outer[0].min(i.outer[1]), i.outer[0].max(i.outer[1])];
            Stop {
                at: [a - self.gap, b + self.gap],
                ends: [None; 2],
                over: Some([a, b]),
            }
        }));
        stops.sort_by(|a, b| a.at[0].total_cmp(&b.at[0]));
        let mut out: Vec<Stop> = Vec::with_capacity(stops.len());
        for s in stops {
            let Some(l) = out.last_mut().filter(|l| s.at[0] <= l.at[1] + NEAR) else {
                out.push(s);
                continue;
            };
            // A gap that begins or ends where they do together says how wide
            // the crossing is there.
            if (s.at[0] - l.at[0]).abs() <= NEAR {
                l.ends[0] = l.ends[0].or(s.ends[0]);
            }
            if s.at[1] > l.at[1] + NEAR {
                (l.at[1], l.ends[1]) = (s.at[1], s.ends[1]);
            } else if s.at[1] >= l.at[1] - NEAR {
                l.ends[1] = l.ends[1].or(s.ends[1]);
            }
            l.over = match (l.over, s.over) {
                (Some(a), Some(b)) => Some([a[0].min(b[0]), a[1].max(b[1])]),
                (a, b) => a.or(b),
            };
        }
        out
    }
}
/// Where there is something of both.
fn shared([a, b]: &[Vec<[f32; 2]>; 2]) -> Vec<[f32; 2]> {
    let mut out: Vec<[f32; 2]> = Vec::new();
    let (mut i, mut j) = (0, 0);
    while let (Some(x), Some(y)) = (a.get(i), b.get(j)) {
        let [from, to] = [x[0].max(y[0]), x[1].min(y[1])];
        if to > from + NEAR {
            match out.last_mut() {
                Some(l) if from <= l[1] + NEAR => l[1] = l[1].max(to),
                _ => out.push([from, to]),
            }
        }
        if x[1] < y[1] {
            i += 1;
        } else {
            j += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two items in each of three lanes, 10 long and 5 apart.
    fn gaps(back: [bool; 2]) -> Vec<Gap> {
        let item = |lane: usize, nth: usize| {
            let filled = nth as f32 * 15.0;
            let from = if back[0] { 15.0 - filled } else { filled };
            let is = [from, from + 10.0];
            Stood {
                room: is,
                outer: is,
                body: is,
                across: [lane as f32 * 25.0, lane as f32 * 25.0 + 20.0],
                ..Stood::new(Span { at: lane, len: 1 }, filled)
            }
        };
        let items: Vec<Stood> = (0..6).map(|n| item(n % 3, n / 3)).collect();
        let way = Way {
            start: 0.0,
            back: None,
        };
        let lanes = Lanes {
            stack: 1,
            at: &[0.0, 25.0, 50.0],
            sizes: &[20.0; 3],
            empty: &[false; 3],
            items: &items,
            gap: 5.0,
            bounds: [0.0, 25.0],
            axes: [0, 1],
            ways: [way; 2],
            back,
        };
        lanes.gaps()
    }

    #[test]
    fn gaps_between_lanes_are_counted_from_the_one_that_is_filled_first() {
        let middles = |back: bool| {
            let all = gaps([false, back]).into_iter().filter(|g| !g.is_row);
            all.map(|g| (g.nth, g.middle)).collect::<Vec<_>>()
        };
        assert_eq!(middles(false), [(0, 22.5), (1, 47.5)]);
        assert_eq!(middles(true), [(1, 22.5), (0, 47.5)]);
    }
    #[test]
    fn gaps_between_items_are_found_where_lanes_are_filled_from_their_end() {
        for back in [false, true] {
            let all = gaps([back, false]).into_iter().filter(|g| g.is_row);
            let middles: Vec<f32> = all.map(|g| g.middle).collect();
            assert_eq!(middles, [12.5; 3]);
        }
    }
}
