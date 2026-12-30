//! The gaps between columns and between rows of these, for those who draw a
//! line in them. What is needed for that is kept only where the style of the
//! box asks for lines.

use crate::gaps::{meet, Gap, Part, Way};
use crate::{Flow, Id};

/// A box with more rows and columns than this has no lines in its gaps.
const MOST: usize = 100_000;

/// A row of columns, or what goes over all of them.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Row {
    pub top: f32,
    pub bottom: f32,
    /// In how many of its columns there is something.
    pub used: usize,
    /// Nothing but a gap is between it and the row before it.
    pub follows: bool,
    /// It is not a row, and something goes over all columns here.
    pub is_over: bool,
}
/// All rows of a box, from the corner of what is in it.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Rows {
    /// How many columns there are, how wide each is, and how far apart.
    pub count: usize,
    pub each: f32,
    pub gap: f32,
    /// The gap between rows.
    pub row_gap: f32,
    /// How wide all of it is.
    pub whole: f32,
    pub rows: Vec<Row>,
}

impl Flow {
    /// Keeps a row for the lines there are, if any.
    pub(super) fn keep_row(&mut self, id: Id, row: Row) {
        let has_lines = self.node(id).look.has_lines;
        if let Some(r) = self.node_mut(id).rare.as_mut().filter(|_| has_lines) {
            if let Some(all) = r.column_rows.as_mut().filter(|a| a.rows.len() < MOST) {
                all.rows.push(row);
            }
        }
    }
    /// The gaps between the columns of a box and between their rows, from the
    /// corner of its border box.
    pub(crate) fn gaps_of_columns(&self, id: Id) -> Vec<Gap> {
        let node = self.node(id);
        let Some(all) = node.rare.as_ref().and_then(|r| r.column_rows.as_deref()) else {
            return Vec::new();
        };
        let (mode, place) = (node.look.mode, &node.place);
        let edges: [f32; 4] = std::array::from_fn(|i| place.border[i] + place.padding[i]);
        let sides = mode.sides(edges);
        let is_back = [mode.reversed, mode.vertical && mode.from_right];
        let axes = [mode.line(), mode.block()];
        let ways = [0, 1].map(|i| Way {
            // A title on the border may have moved all of it down.
            start: [sides.start, sides.before + place.sunk][i],
            back: is_back[i].then_some(place.size[axes[i]]),
        });
        all.gaps(axes, ways)
    }
}
impl Rows {
    fn gaps(&self, axes: [usize; 2], ways: [Way; 2]) -> Vec<Gap> {
        let mut out = Vec::new();
        let used = self.rows.iter().map(|r| r.used).max().unwrap_or(0);
        let count = self.count.max(used);
        if count.saturating_mul(self.rows.len()) > MOST {
            return out;
        }
        let step = self.each + self.gap;
        for k in 1..count {
            let mut parts: Vec<Part> = Vec::with_capacity(self.rows.len());
            for r in &self.rows {
                // A spanner covers only the declared columns. A gap from an
                // overflowing row continues beside it when visibility is all.
                let covered = r.is_over && k < self.count;
                let beside = if covered {
                    [true; 2]
                } else if k >= self.count && r.used <= k {
                    [false; 2]
                } else {
                    [r.used >= k, r.used > k]
                };
                let mut part = Part {
                    from: ways[1].at(r.top),
                    to: ways[1].at(r.bottom),
                    is_covered: covered,
                    beside,
                    is_between: beside == [true; 2],
                    ..Part::default()
                };
                if let Some(last) = parts.last_mut().filter(|_| r.follows) {
                    last.ends[1] = Some(self.row_gap);
                    part.ends[0] = Some(self.row_gap);
                }
                parts.push(part);
            }
            if parts.is_empty() {
                continue;
            }
            out.push(Gap {
                is_row: false,
                axis: axes[0],
                nth: k - 1,
                of: count - 1,
                middle: ways[0].at(k as f32 * step - self.gap / 2.0),
                wide: self.gap,
                parts,
                joins: false,
            });
        }
        let of = self.rows.iter().filter(|r| r.follows).count();
        let two = self.rows.windows(2).filter(|w| w[1].follows);
        for (nth, w) in two.enumerate() {
            let column = |k: usize| {
                let from = k as f32 * step;
                let beside = [w[0].used > k, w[1].used > k];
                Part {
                    from: ways[0].at(from),
                    // The last one goes as far as the box, however these were
                    // rounded.
                    to: ways[0].at(match k + 1 == self.count {
                        true => self.whole.max(from),
                        false => from + self.each,
                    }),
                    beside,
                    is_between: beside == [true; 2],
                    ..Part::default()
                }
            };
            let mut parts: Vec<Part> = (0..self.count).map(column).collect();
            meet(&mut parts);
            out.push(Gap {
                is_row: true,
                axis: axes[1],
                nth,
                of,
                middle: ways[1].at(w[1].top - self.row_gap / 2.0),
                wide: self.row_gap,
                parts,
                // The cross rule is one line. Where both pieces overlap
                // a column rule, paint that intersection only once.
                joins: true,
            });
        }
        out
    }
}
