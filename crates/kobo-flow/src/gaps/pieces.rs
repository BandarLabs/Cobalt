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
            let previous = i.checked_sub(1).map(|j| &cuts[j]);
            let own = gaps.iter().filter_map(|g| match g.axis == block {
                true => is_across(g, cut, is_end, back).then(|| g.clone()),
                false => along(
                    g,
                    cut,
                    is_end,
                    back,
                    look.display.is_flex() && !g.joins,
                    previous,
                ),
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
fn along(
    g: &Gap,
    cut: &Cut,
    is_end: [bool; 2],
    back: Option<f32>,
    between_items: bool,
    previous: Option<&Cut>,
) -> Option<Gap> {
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
        // A monolithic item can carry the end of its line past the break.
        // Do not draw that end again before the gap in the next column.
        // Without a gap, the rule remains continuous across the two lines.
        if between_items
            && gap[1] > NEAR
            && previous
                .is_some_and(|before| p.from < before.to - NEAR && p.to <= before.room + NEAR)
        {
            continue;
        }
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
            // A rule between flex items belongs to their line. If the
            // break consumes the following gap, leave that space blank.
            // A rule between lines still runs to the end of the column.
            let end = if between_items {
                p.to.min(cut.room)
            } else {
                cut.room
            };
            (p.to, p.ends[1], p.is_flanked) = (end, None, false);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rule_between_items_stops_with_its_flex_line() {
        let gap = Gap {
            parts: vec![Part {
                from: 60.0,
                to: 110.0,
                ends: [Some(10.0); 2],
                ..Part::default()
            }],
            ..Gap::default()
        };
        let end = |room, items| {
            let cut = Cut {
                from: 0.0,
                to: room,
                room,
                by: [0.0; 2],
            };
            let piece = along(&gap, &cut, [true, false], None, items, None).unwrap();
            assert_eq!(piece.parts[0].ends[1], None);
            piece.parts[0].to
        };
        assert_eq!(end(115.0, true), 110.0);
        assert_eq!(end(115.0, false), 115.0);
        assert_eq!(end(95.0, true), 95.0);
    }

    #[test]
    fn an_overhanging_line_ends_only_once_before_a_row_gap() {
        let mut gap = Gap {
            parts: vec![Part {
                from: 0.0,
                to: 55.0,
                ends: [None, Some(10.0)],
                ..Part::default()
            }],
            ..Gap::default()
        };
        let first = Cut {
            from: 0.0,
            to: 47.0,
            room: 55.0,
            by: [0.0; 2],
        };
        let second = Cut {
            from: 47.0,
            to: 94.0,
            room: 94.0,
            by: [120.0, -47.0],
        };
        assert_eq!(
            along(&gap, &first, [true, false], None, true, None)
                .unwrap()
                .parts[0]
                .to,
            55.0
        );
        let next = |g: &Gap| along(g, &second, [false, false], None, true, Some(&first));
        assert!(next(&gap).is_none());
        gap.parts[0].to = 65.0;
        assert_eq!(next(&gap).unwrap().parts[0].from, 47.0);
    }
}
