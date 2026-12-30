//! Where the gaps between the things in a grid or a flexible box are, for those
//! who draw a line in them.
//!
//! Hardly any page does, so all of this is only found out for a box whose
//! style asks for it.

pub(crate) mod lanes;
pub(crate) mod moved;
mod pieces;

use crate::grid::Frame;
use crate::places::Span;
use crate::Id;
use std::ops::Range;

/// A grid with more cells than this has no lines in its gaps.
const MOST: usize = 100_000;

/// A gap, from the corner of the border box and in the way things follow each
/// other: where that is to the left or upwards, it begins at the larger number.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Gap {
    /// It is between rows, and not between columns.
    pub is_row: bool,
    /// The side of the page it goes across: 0 for one that stands upright.
    pub axis: usize,
    /// Which one it is of those beside each other, and how many there are.
    pub nth: usize,
    pub of: usize,
    pub middle: f32,
    /// How far it is from the one side of it to the other.
    pub wide: f32,
    /// What is left of it where other gaps cross it.
    pub parts: Vec<Part>,
    /// Two pieces of a line in it that reach for each other are painted as one.
    pub joins: bool,
}
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Part {
    pub from: f32,
    pub to: f32,
    /// Something stands on both sides and on the gap as well.
    pub is_covered: bool,
    /// Whether there is anything on the one side and on the other.
    pub beside: [bool; 2],
    /// There is something on both sides all along.
    pub is_between: bool,
    /// How wide the gaps are that it begins and ends at. There are none where
    /// the box ends.
    pub ends: [Option<f32>; 2],
    /// What stands on the one side and on the other goes over the gap that this
    /// ends at.
    pub is_flanked: bool,
    /// It is one with the part before it, and no gap crosses in between.
    pub goes_on: bool,
}
/// Says of each part how wide the gaps are between it and those beside it.
pub(crate) fn meet(parts: &mut [Part]) {
    for i in 1..parts.len() {
        let wide = (parts[i].from - parts[i - 1].to).abs();
        parts[i - 1].ends[1] = Some(wide);
        parts[i].ends[0] = Some(wide);
    }
}
/// The same parts from the other end.
fn turn(parts: &mut [Part]) {
    parts.reverse();
    let flanked: Vec<bool> = parts.iter().map(|p| p.is_flanked).collect();
    let goes_on: Vec<bool> = parts.iter().map(|p| p.goes_on).collect();
    for (i, p) in parts.iter_mut().enumerate() {
        (p.from, p.to) = (p.to, p.from);
        p.ends.swap(0, 1);
        // Both of these are about a neighbour, which is now on the other side.
        p.is_flanked = flanked.get(i + 1).copied().unwrap_or(false);
        p.goes_on = i > 0 && goes_on[i - 1];
    }
}

/// From the way things follow each other to a place on the page.
#[derive(Clone, Copy)]
pub(crate) struct Way {
    /// Where the first thing would begin, from the side they begin at.
    pub start: f32,
    /// The size of the whole box, if they begin at its far side.
    pub back: Option<f32>,
}
impl Way {
    pub(crate) fn at(self, x: f32) -> f32 {
        let x = self.start + x;
        self.back.map_or(x, |whole| whole - x)
    }
}

/// The gaps between the tracks of a grid. `ways` are those of its columns and
/// of its rows, and `axes` the sides of the page these are counted along. `room`
/// is from where to where its content is, for a grid with rows and no columns.
pub(crate) fn of_grid(
    f: &Frame,
    at: &[Vec<f32>; 2],
    axes: [usize; 2],
    ways: [Way; 2],
    room: [[f32; 2]; 2],
) -> Vec<Gap> {
    let mut all = Vec::new();
    let count = at.each_ref().map(Vec::len);
    if count[0].saturating_mul(count[1]) > MOST {
        return all;
    }
    // Tracks that nothing stands in have no gaps of their own.
    let seen = [0, 1].map(|i| {
        let is_empty = |t: &usize| f.plan.empty[i].get(*t).is_some_and(|e| *e);
        (0..count[i]).filter(|t| !is_empty(t)).collect::<Vec<_>>()
    });
    // Which cells are taken, and which are one with the next cell each way.
    let mut taken = vec![[false; 3]; count[0] * count[1]];
    let mut left = 4 * MOST;
    for (_, spans) in &f.plan.items {
        for r in spans[1].range() {
            for c in spans[0].range() {
                let Some(cell) = taken.get_mut(r * count[0] + c) else {
                    continue;
                };
                left = left.saturating_sub(1);
                if left == 0 {
                    return all;
                }
                cell[0] |= c + 1 < spans[0].end();
                cell[1] |= r + 1 < spans[1].end();
                cell[2] = true;
            }
        }
    }
    // Some that come from a grid around it end sooner than they begin.
    let end = |i: usize, t: usize| {
        let short = f.short(i, Span { at: t, len: 1 });
        at[i][t] + f.sizes[i][t] - short
    };
    for i in 0..2 {
        let other = 1 - i;
        let of = seen[i].len().saturating_sub(1);
        for (nth, two) in seen[i].windows(2).enumerate() {
            let cell = |t: usize, u: usize| {
                let (c, r) = if i == 0 { (t, u) } else { (u, t) };
                taken.get(r * count[0] + c).copied().unwrap_or_default()
            };
            let parts = seen[other].iter().map(|&u| {
                let beside = [cell(two[0], u), cell(two[1], u)];
                Part {
                    from: ways[other].at(at[other][u]),
                    to: ways[other].at(end(other, u).max(at[other][u])),
                    is_covered: beside[0][i] && beside[1][2],
                    beside: [beside[0][2], beside[1][2]],
                    is_between: beside[0][2] && beside[1][2],
                    is_flanked: beside[0][other] && beside[1][other],
                    ..Part::default()
                }
            });
            let mut parts: Vec<Part> = parts.collect();
            meet(&mut parts);
            if parts.is_empty() {
                let [from, to] = room[other];
                parts.push(Part {
                    from,
                    to,
                    ..Part::default()
                });
            }
            all.push(Gap {
                is_row: i == 1,
                axis: axes[i],
                nth,
                of,
                middle: ways[i].at((end(i, two[0]) + at[i][two[1]]) / 2.0),
                wide: (at[i][two[1]] - end(i, two[0])).max(0.0),
                parts,
                joins: false,
            });
        }
    }
    all
}

/// A line of a flexible box: where it is across, and where each of the items on
/// it begins and ends with its margins.
#[derive(Default)]
pub(crate) struct Row {
    pub across: [f32; 2],
    pub items: Vec<[f32; 2]>,
}
impl Row {
    fn gaps(&self) -> impl Iterator<Item = [f32; 2]> + '_ {
        self.items.windows(2).map(|w| [w[0][1], w[1][0]])
    }
}
/// The gaps between the items of a flexible box and between its lines. `long`
/// is how much room there is along the lines. `turned` says for each way
/// whether things go against that in which text is written, as a line begins
/// where text does.
pub(crate) fn of_lines(
    rows: &[Row],
    long: f32,
    is_row: bool,
    axes: [usize; 2],
    ways: [Way; 2],
    turned: [bool; 2],
) -> Vec<Gap> {
    let mut all = Vec::new();
    // Those between items are counted through all lines.
    let of = rows.iter().map(|r| r.items.len().saturating_sub(1)).sum();
    let mut nth = 0;
    let between = |l: usize| -> Option<f32> {
        let (a, b) = (rows.get(l)?, rows.get(l + 1)?);
        Some((b.across[0] - a.across[1]).max(0.0))
    };
    for (l, row) in rows.iter().enumerate() {
        for [a, b] in row.gaps() {
            let mut parts = vec![Part {
                from: ways[1].at(row.across[0]),
                to: ways[1].at(row.across[1]),
                beside: [true; 2],
                is_between: true,
                ends: [l.checked_sub(1).and_then(between), between(l)],
                ..Part::default()
            }];
            if turned[1] {
                turn(&mut parts);
            }
            all.push(Gap {
                is_row: !is_row,
                axis: axes[0],
                nth,
                of,
                middle: ways[0].at((a + b) / 2.0),
                wide: (b - a).max(0.0),
                parts,
                joins: false,
            });
            nth += 1;
        }
    }
    for (nth, two) in rows.windows(2).enumerate() {
        // Gaps between items end at it from both sides.
        let mut cuts: Vec<[f32; 2]> = two[0].gaps().chain(two[1].gaps()).collect();
        cuts.sort_by(|a, b| a[0].total_cmp(&b[0]));
        let mut parts = Vec::new();
        let mut from = 0.0f32;
        for [a, b] in cuts.into_iter().chain([[long; 2]]) {
            if a >= from {
                let has = |r: &Row| r.items.iter().any(|i| i[0] < a && i[1] > from);
                let beside = [has(&two[0]), has(&two[1])];
                parts.push(Part {
                    from: ways[0].at(from),
                    to: ways[0].at(a),
                    beside,
                    is_between: beside == [true; 2],
                    ..Part::default()
                });
            }
            from = from.max(b);
        }
        meet(&mut parts);
        if turned[0] {
            turn(&mut parts);
        }
        all.push(Gap {
            is_row,
            axis: axes[1],
            nth,
            of: rows.len() - 1,
            middle: ways[1].at((two[0].across[1] + two[1].across[0]) / 2.0),
            wide: (two[1].across[0] - two[0].across[1]).max(0.0),
            parts,
            joins: true,
        });
    }
    all
}

impl crate::Flow {
    /// Where lines are drawn between the things in a grid or a flexible box.
    /// There are none unless its style asks for them.
    pub fn gaps(&self, id: Id) -> &[Gap] {
        let n = self.node(id);
        match &n.rare {
            Some(r)
                if n.look.has_lines && (n.look.display.is_flex() || n.look.display.is_grid()) =>
            {
                &r.gaps
            }
            _ => &[],
        }
    }
    /// The middle of each gap that goes across a side of the page, and how wide
    /// it is, for a grid with lines in its gaps.
    pub(crate) fn gutters_in(&self, id: Id, axis: usize) -> Vec<[f32; 2]> {
        // Each lane has gaps of its own, and no break goes through all of them.
        let is_there = |g: &&Gap| g.axis == axis && g.wide > 0.0;
        let look = &self.node(id).look;
        if look.tracks.as_ref().is_some_and(|t| t.lanes.is_some()) {
            return Vec::new();
        }
        let all = self.gaps(id).iter().filter(is_there);
        all.map(|g| [g.middle, g.wide]).collect()
    }
    /// The items on each line, once they have their places on it.
    pub(crate) fn rows_of(
        across: &[[f32; 2]],
        lines: &[Range<usize>],
        item: impl Fn(usize) -> [f32; 2],
    ) -> Vec<Row> {
        let one = |(across, r): (&[f32; 2], &Range<usize>)| Row {
            across: *across,
            items: r.clone().map(&item).collect(),
        };
        across.iter().zip(lines).map(one).collect()
    }
}
