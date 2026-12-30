//! Gaps in a box that goes on in another column. Each piece of the box has its
//! own: a gap that a piece ends at is not there, and a line along the pieces
//! ends and begins with each of them as it does with the box.

use super::{turn, Gap, Part};
use crate::columns::cuts::Cut;
use crate::{Flow, Id};

/// This much is not told from nothing.
const NEAR: f32 = 0.01;

impl Flow {
    /// The gaps in each piece of a box, and how far that is moved from where it
    /// would be if the box were whole.
    pub fn gaps_in_pieces(&self, id: Id) -> Vec<(Vec<Gap>, [f32; 2])> {
        let look = &self.node(id).look;
        if !look.has_lines {
            return Vec::new();
        }
        let gaps =
            match look.columns.is_some() && !look.display.is_flex() && !look.display.is_grid() {
                true => self.gaps_of_columns(id),
                false => self.gaps(id).to_vec(),
            };
        if gaps.is_empty() {
            return Vec::new();
        }
        let cuts = self.cuts(id);
        if cuts.len() < 2 {
            return vec![(gaps, [0.0; 2])];
        }
        // The columns are those of the text around the box.
        let mode = self.slice_mode(id).unwrap_or(look.mode);
        let block = mode.block();
        let size = self.node(id).place.size[block];
        let back = (mode.vertical && mode.from_right).then_some(size);
        let one = |(i, cut): (usize, &Cut)| {
            let is_end = [i == 0, i + 1 == cuts.len()];
            let own = gaps.iter().filter_map(|g| match g.axis == block {
                true => is_across(g, cut, is_end, back).then(|| g.clone()),
                false => along(g, cut, is_end, back),
            });
            (own.collect::<Vec<Gap>>(), cut.by)
        };
        cuts.iter().enumerate().map(one).collect()
    }
}
/// Whether a gap across the box is within a piece of it and does not touch where
/// that is cut.
fn is_across(g: &Gap, cut: &Cut, is_end: [bool; 2], back: Option<f32>) -> bool {
    let middle = back.map_or(g.middle, |whole| whole - g.middle);
    let [from, to] = [middle - g.wide / 2.0, middle + g.wide / 2.0];
    (is_end[0] || from > cut.from + NEAR) && (is_end[1] || to < cut.to - NEAR)
}
/// What a piece has of a gap that goes down the box.
fn along(g: &Gap, cut: &Cut, is_end: [bool; 2], back: Option<f32>) -> Option<Gap> {
    let mut parts = g.parts.clone();
    let flip = |parts: &mut Vec<Part>| {
        if let Some(whole) = back {
            for p in parts {
                (p.from, p.to) = (whole - p.from, whole - p.to);
            }
        }
    };
    flip(&mut parts);
    let is_falling = parts.first()?.from > parts.last()?.to;
    if is_falling {
        turn(&mut parts);
    }
    let mut own: Vec<Part> = Vec::new();
    let starts: Vec<f32> = parts.iter().map(|p| p.from).collect();
    for (i, mut p) in parts.into_iter().enumerate() {
        let gap = p.ends.map(|e| e.unwrap_or(0.0));
        // Where it goes up to a gap that is not there, it goes on to the end.
        let opens = !is_end[0] && p.from - gap[0] <= cut.from + NEAR;
        // The next one may have gone to the next column before this one ended.
        let is_last = starts.get(i + 1).is_some_and(|y| *y >= cut.to - NEAR);
        let ends = !is_end[1] && (is_last || p.to + gap[1] >= cut.to - NEAR);
        if (!is_end[0] && p.to <= cut.from + NEAR) || (!is_end[1] && p.from >= cut.to - NEAR) {
            continue;
        }
        if opens {
            (p.from, p.ends[0], p.goes_on) = (cut.from, None, false);
        }
        if ends {
            (p.to, p.ends[1], p.is_flanked) = (cut.room, None, false);
        }
        own.push(p);
    }
    if own.is_empty() {
        return None;
    }
    if is_falling {
        turn(&mut own);
    }
    flip(&mut own);
    Some(Gap {
        parts: own,
        ..g.clone()
    })
}
