//! Where a box that goes on in other columns is cut, for what is drawn over
//! the whole of it.

use super::{Axes, Flow, Id, Mode};

/// A piece of a box, by how far down the box it begins and ends.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Cut {
    pub from: f32,
    pub to: f32,
    /// Where the column ends that it is in, if the box goes on after it.
    pub room: f32,
    /// How far it is moved from where it would be in one long column.
    pub by: [f32; 2],
}

impl Flow {
    /// Which way text goes in the columns that a box is cut between.
    pub(crate) fn slice_mode(&self, id: Id) -> Option<Mode> {
        self.slice(id).map(|s| s.mode)
    }
    /// The pieces of a box, or none if it is whole.
    pub(crate) fn cuts(&self, id: Id) -> Vec<Cut> {
        let mut out = Vec::new();
        let Some(slice) = self.slice(id) else {
            return out;
        };
        let axes = Axes::in_box(slice.mode, self.node(id).place.size);
        let end = axes.extent;
        let first = slice.first();
        let Some(&[_, x, y]) = slice.breaks.get(first) else {
            return out;
        };
        for (i, &[at, dx, dy]) in slice.breaks.iter().enumerate().skip(first) {
            let from = if i == first { 0.0 } else { at - slice.start };
            if i > first && from >= end - 0.01 {
                break;
            }
            let after = slice.breaks.get(i + 1);
            let next = after.map(|b| b[0] - slice.start);
            // Columns are only as high as each other if they stand side by side.
            let is_beside = after.is_some_and(|b| (b[0] + b[2] - at - dy).abs() < 0.01);
            let full = slice.continuation.map(|[_, high]| at + high - slice.start);
            // Something in it that is not cut may reach out of the column.
            let more = slice.tall.iter().find(|t| (t[0] - at).abs() < 0.01);
            let more = more.map_or(0.0, |t| t[1]);
            let (to, room) = match next.filter(|n| *n < end - 0.01) {
                Some(next) => {
                    let to = full.map_or(next, |f| f.min(next)).max(from);
                    (
                        to,
                        full.filter(|_| is_beside).map_or(to, |f| f.max(to)) + more,
                    )
                }
                None => (end, end),
            };
            out.push(Cut {
                from,
                to,
                room,
                by: axes.delta(dx - x, dy - y),
            });
        }
        out
    }
}
