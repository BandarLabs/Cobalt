//! Boxes placed by hand: `absolute` and `fixed`.

use crate::style::{AlignItems, Position};
use crate::{Ask, Flow, Id, Kind, Len, Room, PAGE};

/// Where a box goes that is placed by something else than the box it is
/// measured from.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Stand {
    /// Left, top, width and height of the room for it, from the corner within
    /// the border of the box it is measured from.
    pub area: [f32; 4],
    /// What its middle is to be at, in that room.
    pub center: [Option<f32>; 2],
}

impl Flow {
    /// Places all those within a box that is laid out. Each comes after what
    /// is around it, so that the box it is measured from is done. Tells how many
    /// it went through.
    pub(crate) fn place_out(&mut self, root: Id) -> usize {
        // Only siblings have to wait. A chain of wrappers needs no stack
        // allocation, and wide rows still visit children in tree order.
        let mut work = Vec::new();
        let mut next = Some(root);
        // Each box is met once, unless they stand in a circle.
        let all = self.nodes.len();
        let mut left = all;
        while let Some(id) = next.take().or_else(|| work.pop()) {
            if left == 0 {
                self.gave_up = true;
                break;
            }
            left -= 1;
            if self.cut {
                break;
            }
            if self.node(id).look.is_out() && id != root {
                self.place_one(id);
            }
            if self.node(id).look.skips_contents {
                continue;
            }
            if let Some((&first, rest)) = self.node(id).kids.split_first() {
                next = Some(first);
                work.extend(rest.iter().rev().copied());
            }
        }
        all - left
    }
    /// The box it is measured from.
    pub fn holder(&self, id: Id) -> Id {
        let fixed = self.node(id).look.position == Position::Fixed;
        let holds = |at: &Id| {
            let look = &self.node(*at).look;
            (fixed && look.holds_fixed) || (!fixed && look.holds_absolute())
        };
        let mut ancestors = self.above(id);
        while let Some(at) = ancestors.next() {
            if holds(&at) {
                return at;
            }
            let look = &self.node(at).look;
            if look.column_span_all && !self.is_inline(at) && !look.is_out() && !look.floats() {
                // A spanner participates in the multicol container, outside
                // the column flow. Ignore intervening relative boxes only
                // when the spanner actually reaches that container.
                // Keep the remaining walk limit even if a malformed tree
                // takes us back to this spanner.
                let mut path = ancestors.clone();
                if let Some(root) =
                    path.find(|&up| self.node(up).look.holds_fixed || self.is_closed(up, look.mode))
                {
                    if self.node(root).look.columns.is_some() {
                        if holds(&root) {
                            return root;
                        }
                        ancestors = path;
                    }
                }
            }
        }
        PAGE
    }
    /// Left, top, width and height of a box and its margins, from the corner
    /// within the border of the box it is measured from.
    pub fn stood(&self, id: Id) -> [f32; 4] {
        let p = &self.node(id).place;
        let from = match self.holder(id) {
            PAGE => [0.0; 2],
            h if h == p.holder => {
                let q = &self.node(h).place;
                [q.border[3], q.border[0] + q.sunk]
            }
            _ => [0.0; 2],
        };
        let [t, r, b, l] = p.margin;
        [
            p.at[0] - from[0] - l,
            p.at[1] - from[1] - t,
            p.size[0] + l + r,
            p.size[1] + t + b,
        ]
    }
    pub(crate) fn place_one(&mut self, id: Id) {
        let holder = self.holder(id);
        // The padding box of the holder, from the first corner of the box that
        // the place is counted from.
        let mut inline_start = None;
        let (from, corner, size) = if holder == PAGE {
            (PAGE, [0.0; 2], self.view)
        } else {
            let p = &self.node(holder).place;
            let [mut top, right, bottom, left] = p.border;
            top += p.sunk;
            if self.is_in_lines(holder) {
                let mut r = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
                for f in &p.fragments {
                    r[0] = r[0].min(f.at[0]);
                    r[1] = r[1].min(f.at[1]);
                    r[2] = r[2].max(f.at[0] + f.size[0]);
                    r[3] = r[3].max(f.at[1] + f.size[1]);
                }
                if p.fragments.is_empty() {
                    r = [0.0; 4];
                }
                // An inline interrupted by a block can have only its empty
                // closing fragment. Its start is in the first fragment of
                // the intervening block, possibly several columns earlier.
                if p.fragments.iter().all(|f| f.size == [0.0; 2]) {
                    let first = self.node(holder).kids.iter().copied().find(|&k| {
                        let n = self.node(k);
                        !n.look.is_out() && !n.look.floats() && !self.is_inline(k)
                    });
                    if let Some(k) = first.filter(|&k| self.column_owner(k).is_some()) {
                        let q = &self.node(k).place;
                        if q.holder == p.holder {
                            // Keep the inline's relative shift, not the
                            // one contributed by the block inside it.
                            let [x, y] = [0, 1].map(|i| q.at[i] - q.moved[i] + p.moved[i]);
                            let [w, h] = q.size;
                            r = [x, y, x + w, y + h];
                            inline_start = Some((k, [x, y]));
                        }
                    }
                }
                let size = [r[2] - r[0] - left - right, r[3] - r[1] - top - bottom];
                (
                    p.holder,
                    [r[0] + left, r[1] + top],
                    size.map(|s| s.max(0.0)),
                )
            } else {
                let size = [p.size[0] - left - right, p.size[1] - top - bottom];
                (holder, [left, top], size.map(|s| s.max(0.0)))
            }
        };
        let (mut corner, mut size) = (corner, size);
        if let Some([x, y, w, h]) = self.area_of(id, holder) {
            corner = [corner[0] + x, corner[1] + y];
            size = [w, h];
        }
        let stand = self.stands.get(&id).copied();
        if let Some(s) = stand {
            let [x, y, w, h] = s.area;
            corner = [corner[0] + x, corner[1] + y];
            size = [w, h];
        }
        let center = stand.map_or([None; 2], |s| s.center);
        let look = self.node(id).look.clone();
        let e = self.edges(id, Some(size[0]));
        let [top, right, bottom, left] = look.inset;
        let whole = size.map(Some);
        let near = [self.len(left, whole[0]), self.len(top, whole[1])];
        let far = [self.len(right, whole[0]), self.len(bottom, whole[1])];
        let block = look.mode.block();
        let positioned = near[block].is_some() || far[block].is_some();
        let fixed = look.position == Position::Fixed;
        // Where it would be in the flow counts for a side nobody named.
        let still = {
            let p = &self.node(id).place;
            let inside = p.still_in;
            let at = if fixed && from == PAGE {
                self.fixed_static_point(inside, p.still)
            } else {
                p.still
            };
            // A static position inside a different in-flow box is
            // already in its column. Only undo that displacement when a
            // block inset will select the destination column anew.
            let o = if positioned || fixed {
                self.static_origin(inside, from)
            } else {
                self.origin_in(inside, from)
            };
            [o[0] + at[0] - corner[0], o[1] + at[1] - corner[1]]
        };
        let parent = self.node(id).parent;
        let reversed = parent != PAGE && {
            let m = self.node(parent).look.mode;
            m.reversed && !m.vertical
        };
        let stretches =
            !look.display.is_table() && !matches!(self.node(id).kind, Kind::Replaced(_));
        // Between two sides it may stand at one of them, or in the middle.
        let mut align = [None; 2];
        if let Some(t) = &look.tracks {
            for i in 0..2 {
                let own = if i == 0 { t.justify_self } else { t.align_self };
                let is_between = near[i].is_some() && far[i].is_some();
                align[i] = own.filter(|a| is_between && *a != AlignItems::Stretch);
            }
        }
        let mut known = [None; 2];
        let mut room = [Room::Most; 2];
        for i in 0..2 {
            let used = near[i].unwrap_or(0.0) + far[i].unwrap_or(0.0) + e.margin_along(i);
            let left = match (near[i], far[i], i, reversed) {
                (None, None, 0, false) => size[0] - still[0] - used,
                (None, None, 0, true) => still[0] - used,
                _ => size[i] - used,
            };
            room[i] = Room::Is(left.max(0.0));
            let both = near[i].is_some() && far[i].is_some();
            let both = both && align[i].is_none() && center[i].is_none();
            if (both && look.size[i].is_auto() && stretches && look.ratio.is_none())
                || look.size[i] == Len::Stretch
            {
                let (least, most) = self.bounds(id, i, whole[i], &e);
                known[i] = Some(left.max(0.0).min(most).max(least));
            }
        }
        if look.ratio.is_some() && stretches {
            // One side by the place, and the other one by the ratio.
            for i in 0..2 {
                let both = near[i].is_some() && far[i].is_some();
                if both && known == [None; 2] && look.size == [Len::Auto; 2] {
                    if let Room::Is(r) = room[i] {
                        let (least, most) = self.bounds(id, i, whole[i], &e);
                        known[i] = Some(r.min(most).max(least));
                    }
                }
            }
        }
        let ask = Ask {
            known,
            room,
            whole,
            own: true,
            lift: 0.0,
            loose: false,
        };
        let got = self.by_itself(id, ask);
        let mut at = [0.0; 2];
        for i in 0..2 {
            let (m0, m1, a0, a1) = match i {
                0 => (e.margin[3], e.margin[1], e.auto[3], e.auto[1]),
                _ => (e.margin[0], e.margin[2], e.auto[0], e.auto[2]),
            };
            at[i] = match (near[i], far[i]) {
                (Some(n), Some(f)) => {
                    let left = size[i] - n - f - got.size[i] - m0 - m1;
                    let from_right = i == 0 && look.mode.reversed;
                    let more = match (a0, a1) {
                        // As near to that place as the room lets it be.
                        (false, false) if center[i].is_some() => {
                            let middle = center[i].unwrap_or(0.0);
                            let at = middle - got.size[i] / 2.0 - n - m0;
                            at.min(left).max(0.0)
                        }
                        (false, false) if align[i].is_some() => match align[i] {
                            Some(AlignItems::Center) => left / 2.0,
                            Some(AlignItems::End | AlignItems::FlexEnd) if !from_right => left,
                            Some(AlignItems::End | AlignItems::FlexEnd) => 0.0,
                            _ if from_right => left,
                            _ => 0.0,
                        },
                        (true, true) if left > 0.0 || i == 1 => left / 2.0,
                        (true, false) => left,
                        (false, false) if i == 0 && look.mode.reversed => left,
                        _ => 0.0,
                    };
                    n + m0 + more
                }
                (Some(n), None) => n + m0,
                (None, Some(f)) => size[i] - f - m1 - got.size[i],
                (None, None) if i == 0 && reversed => still[0] - m1 - got.size[0],
                (None, None) => still[i] + m0,
            };
        }
        let p = &mut self.node_mut(id).place;
        let direct = p.still_in == from && holder == from;
        p.holder = from;
        p.margin = e.margin;
        p.at = [at[0] + corner[0], at[1] + corner[1]];
        // At the containing block's origin the static position is still
        // in its first fragment. Elsewhere it may already include a
        // column offset, which must not be applied a second time.
        if from != PAGE && (direct || positioned || fixed || still == [0.0; 2]) {
            let (area, origin) = inline_start.unwrap_or((from, [0.0; 2]));
            self.split_positioned(id, area, origin);
        }
    }
}

#[cfg(test)]
#[path = "tests/positioned_columns.rs"]
mod tests;
