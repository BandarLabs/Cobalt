//! Where the gaps between the things in a grid or a flexible box are, for those
//! who draw a line in them.
//!
//! Hardly any page does, so all of this is only found out for a box whose
//! style asks for it.

use crate::grid::Frame;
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
    /// What is left of it where other gaps cross it.
    pub parts: Vec<Part>,
    /// How wide the gaps are that it begins and ends at, if it does not go to
    /// the end of the box.
    pub ends: [Option<f32>; 2],
}
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Part {
    pub from: f32,
    pub to: f32,
    /// Something stands on both sides and on the gap as well.
    pub is_covered: bool,
    /// Whether there is anything on the one side and on the other.
    pub beside: [bool; 2],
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
    fn at(self, x: f32) -> f32 {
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
    if f.plan.stack.is_some() || count[0].saturating_mul(count[1]) > MOST {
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
    let end = |i: usize, t: usize| at[i][t] + f.sizes[i][t];
    for i in 0..2 {
        let other = 1 - i;
        let of = seen[i].len().saturating_sub(1);
        for (nth, two) in seen[i].windows(2).enumerate() {
            let cell = |t: usize, u: usize| {
                let (c, r) = if i == 0 { (t, u) } else { (u, t) };
                taken.get(r * count[0] + c).copied().unwrap_or_default()
            };
            let parts = seen[other].iter().map(|&u| Part {
                from: ways[other].at(at[other][u]),
                to: ways[other].at(end(other, u)),
                is_covered: cell(two[0], u)[i] && cell(two[1], u)[2],
                beside: [cell(two[0], u)[2], cell(two[1], u)[2]],
            });
            let mut parts: Vec<Part> = parts.collect();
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
                parts,
                ends: [None; 2],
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
/// is how much room there is along the lines.
pub(crate) fn of_lines(
    rows: &[Row],
    long: f32,
    is_row: bool,
    axes: [usize; 2],
    ways: [Way; 2],
) -> Vec<Gap> {
    let mut all = Vec::new();
    let between = |l: usize| -> Option<f32> {
        let (a, b) = (rows.get(l)?, rows.get(l + 1)?);
        Some((b.across[0] - a.across[1]).max(0.0))
    };
    // They are counted on from one line to the next.
    let of = rows.iter().map(|r| r.items.len().saturating_sub(1)).sum();
    for (l, row) in rows.iter().enumerate() {
        for [a, b] in row.gaps() {
            all.push(Gap {
                is_row: !is_row,
                axis: axes[0],
                nth: all.len(),
                of,
                middle: ways[0].at((a + b) / 2.0),
                parts: vec![Part {
                    from: ways[1].at(row.across[0]),
                    to: ways[1].at(row.across[1]),
                    is_covered: false,
                    beside: [true; 2],
                }],
                ends: [l.checked_sub(1).and_then(between), between(l)],
            });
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
                parts.push(Part {
                    from: ways[0].at(from),
                    to: ways[0].at(a),
                    is_covered: false,
                    beside: [has(&two[0]), has(&two[1])],
                });
            }
            from = from.max(b);
        }
        all.push(Gap {
            is_row,
            axis: axes[1],
            nth,
            of: rows.len() - 1,
            middle: ways[1].at((two[0].across[1] + two[1].across[0]) / 2.0),
            parts,
            ends: [None; 2],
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
            Some(r) if n.look.has_lines => &r.gaps,
            _ => &[],
        }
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
