//! Where columns are not cut although nothing stands there: between the edge of
//! a block and the first or the last thing in it, and between two blocks that
//! ask to stay together. A cut there would leave a piece of a box with nothing
//! in it.

use super::{Axes, Flow, Part};
use crate::block::Run;
use crate::style::Display;

/// This much of something that can be cut stays with what is before it.
const LEAST: f32 = 1.0;

/// A box in the long column, and whether it is cut in there.
#[derive(Clone, Copy)]
struct Spot {
    from: f32,
    to: f32,
    part: usize,
}

impl Flow {
    /// The pieces of the long column that are to stay whole for that, as long
    /// as they go into a column.
    pub(super) fn kept_whole(
        &self,
        run: &Run,
        parts: &[Part],
        top: f32,
        limit: Option<f32>,
    ) -> Vec<[f32; 2]> {
        let block = run.mode.block();
        let mut out: Vec<[f32; 2]> = Vec::new();
        let mut keep = |from: f32, to: f32| {
            if to > from + 0.01 && limit.is_none_or(|h| to - from <= h + 0.01) {
                out.push([from, to]);
            }
        };
        // What of a box stays with what is before it.
        let start = |s: &Spot| match parts[s.part].divided {
            true => s.to.min(s.from + LEAST),
            false => s.to,
        };
        // The first and the last thing in each of them, and in all.
        let mut inside: Vec<Option<[Spot; 2]>> = vec![None; parts.len() + 1];
        let mut own: Vec<Option<Spot>> = vec![None; parts.len()];
        for (i, p) in parts.iter().enumerate() {
            let node = self.node(p.id);
            if node.look.is_out() || node.look.floats() || p.parallel {
                continue;
            }
            let axes = p.up.map_or_else(Axes::default, |u| {
                Axes::in_box(run.mode, self.node(parts[u].id).place.size)
            });
            let spot = if self.is_in_lines(p.id) {
                let line = self.around(p.id, block, axes);
                let all = node.place.fragments.iter().map(line);
                let whole = all.reduce(|a, b| [a[0].min(b[0]), a[1].max(b[1])]);
                let Some([from, to]) = whole else { continue };
                Spot {
                    from: p.from + from,
                    to: p.from + to,
                    part: i,
                }
            } else {
                let size = node.place.size[block];
                let from = p.from + axes.in_flow(node.place.at, node.place.moved, size);
                Spot {
                    from,
                    to: from + size,
                    part: i,
                }
            };
            own[i] = Some(spot);
            let around = &mut inside[p.up.map_or(0, |u| u + 1)];
            let Some([_, last]) = around else {
                *around = Some([spot; 2]);
                continue;
            };
            let before = &self.node(parts[last.part].id).look;
            let is_block = |i: usize| !self.is_in_lines(parts[i].id);
            let stays = (before.avoid_column_after && is_block(last.part))
                || (node.look.avoid_column_before && is_block(i));
            if stays && spot.from >= last.to - 0.01 && spot.to > spot.from {
                // Both would rather begin anew together than be cut near
                // where they meet.
                let fits = limit.is_none_or(|h| spot.to - last.from <= h);
                match fits {
                    true => keep(last.from, spot.to),
                    false => keep((last.to - LEAST).max(last.from), start(&spot)),
                }
            }
            *last = spot;
        }
        if let Some([first, _]) = inside[0] {
            // The margin of the first block.
            if first.from > top + 0.01 {
                keep(top, first.to.min(first.from + LEAST));
            }
        }
        for (i, p) in parts.iter().enumerate() {
            let (Some(box_), Some([first, last])) = (own[i], inside[i + 1]) else {
                continue;
            };
            let node = self.node(p.id);
            let is_plain = matches!(
                node.look.display,
                Display::Block | Display::ListItem | Display::FlowRoot
            );
            if !p.divided || !is_plain {
                continue;
            }
            // Inner columns can put siblings side by side. Their order
            // describes both edges only for a single indivisible part.
            // Whitespace that produced no fragments doesn't count.
            if node.look.columns.is_some()
                && (first.part != last.part
                    || parts[first.part].divided
                    || self.goes(parts[first.part].id, run.mode) != super::pages::Goes::Whole)
            {
                continue;
            }
            // Lines know by themselves how many of them stay together.
            if first.from > box_.from + 0.01 {
                let to = match self.is_in_lines(parts[first.part].id) {
                    true => first.to.min(first.from + LEAST),
                    false => start(&first),
                };
                keep(box_.from, to);
            }
            let sides = run.mode.sides(node.place.border);
            let edge = sides.after + run.mode.sides(node.place.padding).after;
            if edge > 0.0 && last.to >= box_.to - edge - 0.01 && last.to < box_.to {
                keep((last.to - LEAST).max(last.from), box_.to);
            }
        }
        out
    }
}
