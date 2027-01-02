//! Boxes placed by hand: `absolute` and `fixed`.

use crate::style::{AlignItems, Position, Which};
use crate::tracks::{Stance, Way};
use crate::{block, Ask, Flow, Id, Kind, Len, Room, PAGE};
use std::collections::HashMap;

/// Where a box goes that is placed by something else than the box it is
/// measured from.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Stand {
    /// Left, top, width and height of the room for it, from the corner within
    /// the border of the box it is measured from.
    pub area: [f32; 4],
    /// The same of all the room there is, which it may use as far as its area
    /// is too small.
    pub within: [f32; 4],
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
            // A drawing holds what the page has it show, and places it by hand.
            matches!(self.node(*at).kind, Kind::Replaced(_))
                || (fixed && look.holds_fixed)
                || (!fixed && look.holds_absolute())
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
                let n = self.node(h);
                let frame = n.place.frame(n.look.mode);
                [frame[3], frame[0]]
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
    /// How far the things that take up room in a box reach, and at least all
    /// within its border: left, top, right and bottom from the corner there.
    /// What is taken out of the flow does not count, nor how a thing is moved
    /// from its place.
    pub fn room_within(&self, id: Id) -> [f32; 4] {
        fn join(t: &mut [f32; 4], r: [f32; 4]) {
            for i in 0..2 {
                t[i] = t[i].min(r[i]);
                t[i + 2] = t[i + 2].max(r[i + 2]);
            }
        }
        let (mut out, from, pad, back) = match id {
            PAGE => {
                let back = self.root.map_or([false; 2], |r| self.goes_back(r));
                let [w, h] = self.view;
                ([0.0, 0.0, w, h], [0.0; 2], [0.0; 4], back)
            }
            _ => {
                let n = self.node(id);
                let p = &n.place;
                let [t, r, b, l] = p.frame(n.look.mode);
                let from = [l, t];
                let size = [p.size[0] - l - r, p.size[1] - t - b];
                let out = [0.0, 0.0, size[0], size[1]];
                (out, from, p.padding, self.goes_back(id))
            }
        };
        let least = out;
        // Where the corners of the boxes on the way are.
        let mut at: HashMap<Id, [f32; 2]> = HashMap::new();
        at.insert(id, from.map(|x| -x));
        let in_it = |id: Id| {
            let n = self.node(id);
            n.boxes.as_ref().unwrap_or(&n.kids).iter().copied()
        };
        let mut work: Vec<Id> = match id {
            PAGE => self.root.into_iter().collect(),
            _ => in_it(id).collect(),
        };
        let mut left = self.nodes.len();
        while let Some(i) = work.pop() {
            let n = self.node(i);
            left = left.saturating_sub(1);
            if left == 0 {
                break;
            }
            if n.look.is_out() {
                continue;
            }
            let p = &n.place;
            let Some([x, y]) = at.get(&p.holder).copied() else {
                continue;
            };
            if self.is_in_lines(i) {
                for f in &p.fragments {
                    let (l, t) = (x + f.at[0], y + f.at[1]);
                    join(&mut out, [l, t, l + f.size[0], t + f.size[1]]);
                }
                work.extend(in_it(i));
                continue;
            }
            let corner = [x + p.at[0] - p.moved[0], y + p.at[1] - p.moved[1]];
            let [mut l, mut t] = corner;
            let (mut r, mut b) = (l + p.size[0], t + p.size[1]);
            if p.holder == id {
                l -= p.margin[3] + pad[3];
                t -= p.margin[0] + pad[0];
                r += p.margin[1] + pad[1];
                b += p.margin[2] + pad[2];
            }
            join(&mut out, [l, t, r, b]);
            if block::shows_all(n.look.overflow) {
                at.insert(i, corner);
                work.extend(in_it(i));
            }
        }
        for (i, goes_back) in back.into_iter().enumerate() {
            // Nothing can be reached on the side where things begin.
            let shut = if goes_back { i + 2 } else { i };
            out[shut] = least[shut];
        }
        out
    }
    pub(crate) fn place_one(&mut self, id: Id) {
        let holder = self.holder(id);
        // The padding box of the holder, from the first corner of the box that
        // the place is counted from.
        let mut inline_start = None;
        let (from, corner, size) = if holder == PAGE {
            (PAGE, [0.0; 2], self.view)
        } else {
            let n = self.node(holder);
            let p = &n.place;
            let [top, right, bottom, left] = p.frame(n.look.mode);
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
                // Where blocks stand in it, it goes from where its first line
                // begins to where its last one ends.
                if self.node(holder).parted && self.column_owner(holder).is_none() {
                    let all = self.line_boxes(holder);
                    if let (Some(a), Some(z)) = (all.first(), all.last()) {
                        let back = Self::turned(&self.node(holder).look);
                        for i in 0..2 {
                            let (low, high) = if back[i] { (z, a) } else { (a, z) };
                            r[i] = low[i];
                            r[i + 2] = high[i] + high[i + 2];
                        }
                    }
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
        // What it may use before and after its area where that is too small.
        let mut spare = [[0.0f32; 2]; 2];
        if let Some([x, y, w, h]) = self.area_of(id, holder) {
            corner = [corner[0] + x, corner[1] + y];
            size = [w, h];
        }
        let stand = self.stands.get(&id).copied();
        if let Some(s) = stand {
            let [x, y, w, h] = s.area;
            let [l, t, r, b] = s.within;
            spare = [[x - l, l + r - x - w], [y - t, t + b - y - h]];
            corner = [corner[0] + x, corner[1] + y];
            size = [w, h];
        }
        let center = stand.map_or([None; 2], |s| s.center);
        let look = self.node(id).look.clone();
        // Which ways the box goes that it is measured from.
        let around = match holder {
            PAGE => look.clone(),
            h => self.node(h).look.clone(),
        };
        let back = Self::turned(&around);
        let lines = match holder {
            PAGE => 0,
            _ => around.mode.line(),
        };
        let e = self.edges_first(id, Some(size[lines]));
        let [top, right, bottom, left] = look.inset;
        let whole = size.map(Some);
        let mut near = [self.len(left, whole[0]), self.len(top, whole[1])];
        let mut far = [self.len(right, whole[0]), self.len(bottom, whole[1])];
        for i in 0..2 {
            // Sides that leave less than nothing between them leave nothing,
            // and the one where things begin is where it was told to be.
            if let (Some(n), Some(f)) = (near[i], far[i]) {
                match n + f > size[i] {
                    true if back[i] => near[i] = Some(size[i] - f),
                    true => far[i] = Some(size[i] - n),
                    false => {}
                }
            }
        }
        let block = look.mode.block();
        let positioned = near[block].is_some() || far[block].is_some();
        let fixed = look.position == Position::Fixed;
        // Where it would be in the flow counts for a side nobody named.
        let still = {
            let p = &self.node(id).place;
            let inside = p.still_in;
            // Laid out by columns, it is there already.
            let is_moved = self.node(id).rare.as_ref();
            let is_moved = is_moved.is_some_and(|r| r.stood_slice.is_some());
            let at = if fixed && from == PAGE && !is_moved {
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
        // What it stands in along lines may have been moved, and it would have
        // gone with that.
        let still = match self.nodes.get(parent as usize) {
            Some(n) if self.is_in_lines(parent) => {
                [still[0] + n.place.moved[0], still[1] + n.place.moved[1]]
            }
            _ => still,
        };
        // The room it would have there, from where that begins, and how it
        // stands in it. Among blocks and in lines that is only a corner.
        let mut still_room = [0.0; 2];
        let mut stances = [Stance::default(); 2];
        let mut still = still;
        if parent != PAGE {
            let n = self.node(parent);
            if n.look.display.is_flex() || n.look.display.is_grid() {
                stances = self.still_in_tracks(parent, id);
                if n.look.mode.vertical != around.mode.vertical {
                    Stance::trade_safety(&mut stances, back);
                }
                if parent == holder && n.look.display.is_grid() && stand.is_none() {
                    // That is what it is measured from.
                    (still, still_room) = ([0.0; 2], size);
                } else {
                    let p = &n.place;
                    let frame = p.frame(n.look.mode);
                    for (i, room) in still_room.iter_mut().enumerate() {
                        let (a, b) = [(3, 1), (0, 2)][i];
                        let edge = frame[a] + frame[b] + p.padding[a] + p.padding[b];
                        *room = (p.size[i] - edge).max(0.0);
                    }
                }
            } else {
                let back = Self::turned(&n.look);
                stances = back.map(|b| match b {
                    true => Stance::default().mirrored(),
                    false => Stance::default(),
                });
                if !look.was_inline && !self.is_in_lines(parent) {
                    if let Some((axis, by, line)) = self.still_in_blocks(id, &mut stances) {
                        still[axis] += by;
                        still_room[axis] = line;
                    }
                }
            }
        }
        // A field goes from one side to the other as a box does, where a picture
        // keeps its size.
        let stretches = !look.display.is_table()
            && (!matches!(self.node(id).kind, Kind::Replaced(_)) || self.is_field(id));
        // Between two sides it may stand at one of them, or in the middle.
        let mut align = [None; 2];
        let mut keeps = [false; 2];
        let mut goes_out = [false; 2];
        // Or it is told to fill what is between them, whatever it is.
        let mut told = [false; 2];
        if let Some(t) = &look.tracks {
            for i in 0..2 {
                let n = usize::from(i != lines);
                let own = [t.justify_self, t.align_self][n];
                let is_between = near[i].is_some() && far[i].is_some();
                let way = Way::new(&around, i, false);
                let own = AlignItems::alone(AlignItems::of(own, None));
                align[i] = own
                    .filter(|a| is_between && *a != AlignItems::Stretch)
                    .map(|a| way.stance(Some(a), t.safe.own[n], Self::turned(&look)));
                told[i] = is_between && own == Some(AlignItems::Stretch);
                keeps[i] = !t.safe.own[n] && !t.safe.own_unsafe[n];
                goes_out[i] = t.safe.own_unsafe[n];
            }
        }
        // How large its contents are does not hang on what its place made of it
        // the last time.
        let mut limits = look.size.iter().chain(&look.min).chain(&look.max);
        if self.told.contains_key(&id) && limits.any(|l| crate::block::is_by_contents(*l)) {
            self.tell(id, [None; 2]);
        }
        let mut known = [None; 2];
        let mut room = [Room::Most; 2];
        let fills = |i: usize| [look.size[i], look.min[i], look.max[i]].contains(&Len::Stretch);
        for i in 0..2 {
            let used = near[i].unwrap_or(0.0) + far[i].unwrap_or(0.0) + e.margin_along(i);
            let left = match (near[i], far[i]) {
                (None, None) if i == 0 || fills(1) || look.mode.vertical => {
                    let (from, to) = (still[i], still[i] + still_room[i]);
                    used_by(stances[i], from, to, size[i]) - used
                }
                _ => size[i] - used,
            };
            // A table is never wider by itself than what it is placed in, also
            // where it begins before that.
            let left = match look.display.is_table() && i == look.mode.line() {
                true => left.min(size[i] - e.margin_along(i)),
                false => left,
            };
            room[i] = Room::Is(left.max(0.0));
            let both = near[i].is_some() && far[i].is_some();
            let both = both && align[i].is_none() && center[i].is_none();
            let is_filled = told[i] || (stretches && look.ratio.is_none());
            if (both && look.size[i].is_auto() && is_filled) || look.size[i] == Len::Stretch {
                let left = self.resized(id, Which::Own, i, left.max(0.0), whole[i], &e);
                let (least, most) = self.bounds(id, i, whole[i], &e);
                let mut left = left.min(most).max(least);
                if look.display.is_table() && i == look.mode.line() {
                    // It is never narrower than its columns can be.
                    left = left.max(self.wide(id, i)[0]);
                }
                known[i] = Some(left);
            }
        }
        if look.ratio.is_some() && stretches {
            // One side by the place, and the other one by the ratio.
            for i in 0..2 {
                let both = near[i].is_some() && far[i].is_some() && align[i].is_none();
                if both && known == [None; 2] && look.size == [Len::Auto; 2] {
                    if let Room::Is(r) = room[i] {
                        let r = self.resized(id, Which::Own, i, r, whole[i], &e);
                        let limits = self.bounds(id, i, whole[i], &e);
                        let wholes = [whole[i], whole[1 - i]];
                        let (least, most) = self.carried(id, i, limits, wholes, &e);
                        known[i] = Some(r.min(most).max(least));
                    }
                }
            }
        }
        // Shares of its size count for how wide its contents are.
        let named = [0, 1].map(|i| known[i].or_else(|| self.named_own(id, i, whole[i], &e)));
        self.tell(id, named);
        let ask = Ask {
            known,
            room,
            whole,
            own: true,
            lift: 0.0,
            loose: false,
        };
        let mut got = self.by_itself(id, ask);
        // Limits by the room there is, which only this place knows.
        let mut ask = ask;
        for i in 0..2 {
            let (least, most) = (look.min[i], look.max[i]);
            if let (Room::Is(r), true) = (room[i], [least, most].contains(&Len::Stretch)) {
                let r = r.max(e.inner_along(i));
                let own = self.bounds(id, i, whole[i], &e);
                let one = |l: Len, which: Which, limit: f32| match l == Len::Stretch {
                    true => self.resized(id, which, i, r, whole[i], &e),
                    false => limit,
                };
                let most = one(most, Which::Most, own.1);
                let least = one(least, Which::Least, own.0);
                let size = got.size[i].min(most).max(least);
                if size != got.size[i] {
                    ask.known[i] = Some(size);
                    got = self.by_itself(id, ask);
                }
            }
        }
        let scrolls = holder != PAGE && around.overflow.iter().all(|o| o.scrolls());
        let mut at = [0.0; 2];
        let mut margin = e.margin;
        for i in 0..2 {
            let (m0, m1, a0, a1) = match i {
                0 => (e.margin[3], e.margin[1], e.auto[3], e.auto[1]),
                _ => (e.margin[0], e.margin[2], e.auto[0], e.auto[2]),
            };
            at[i] = match (near[i], far[i]) {
                (Some(n), Some(f)) => {
                    let left = size[i] - n - f - got.size[i] - m0 - m1;
                    // Where its room is too small, it stays within that of all
                    // there is, and at least where that begins.
                    let first = -(n + spare[i][0]).max(0.0);
                    let last = left + (f + spare[i][1]).max(0.0);
                    // Where all of it can be scrolled to, it only has to stay
                    // within that on the side where nothing can be.
                    let within = |by: f32, back: bool| match back {
                        true if scrolls => by.min(last),
                        false if scrolls => by.max(first),
                        true => by.max(first).min(last),
                        false => by.min(last).max(first),
                    };
                    let more = match (a0, a1) {
                        // As near to that place as the room lets it be.
                        (false, false) if center[i].is_some() => {
                            let middle = center[i].unwrap_or(0.0);
                            let at = middle - got.size[i] / 2.0 - n - m0;
                            match left < 0.0 && keeps[i] {
                                true => within(at, back[i]),
                                false if goes_out[i] => at,
                                // What does not fit begins where its room does.
                                false if left < 0.0 && back[i] => left,
                                false => at.min(left).max(0.0),
                            }
                        }
                        (false, false) if align[i].is_some() => {
                            let by = align[i].map_or(0.0, |a: Stance| a.by(left));
                            match left < 0.0 && keeps[i] {
                                true => within(by, back[i]),
                                false => by,
                            }
                        }
                        // Along lines it does not go out where they begin.
                        (true, true) if left > 0.0 || i != lines => left / 2.0,
                        (true, false) => left,
                        (false, true) => 0.0,
                        _ if back[i] => left,
                        _ => 0.0,
                    };
                    let [first, last] = if i == 0 { [3, 1] } else { [0, 2] };
                    if a0 {
                        margin[first] = more;
                    }
                    if a1 {
                        margin[last] = left - more;
                    }
                    n + m0 + more
                }
                (Some(n), None) => n + m0,
                (None, Some(f)) => size[i] - f - m1 - got.size[i],
                (None, None) => {
                    let (from, to) = (still[i], still[i] + still_room[i]);
                    m0 + stances[i].within(from, to, size[i], got.size[i] + m0 + m1)
                }
            };
        }
        let b = look.mode.block();
        let is_lower = stances[b].side.is_some() && still_room[b] > 0.0;
        if is_lower && !positioned && !fixed && from != parent && parent != PAGE {
            // It stands further down in a box that may be divided, whose start is
            // all that is known to be in its column.
            let mut point = self.node(id).place.still;
            point[b] += at[b] - margin[[3, 0][b]] - still[b];
            let there = self.point_in_columns(parent, point);
            at = [0, 1].map(|i| at[i] + there[i] - point[i]);
        }
        let p = &mut self.node_mut(id).place;
        let direct = p.still_in == from && holder == from;
        p.holder = from;
        p.margin = margin;
        p.at = [at[0] + corner[0], at[1] + corner[1]];
        // At the containing block's origin the static position is still
        // in its first fragment. Elsewhere it may already include a
        // column offset, which must not be applied a second time.
        if from != PAGE && (direct || positioned || fixed || still == [0.0; 2]) {
            let (area, origin) = inline_start.unwrap_or((from, [0.0; 2]));
            self.split_positioned(id, area, origin);
            self.over_columns(id, ask);
        } else if from != PAGE {
            self.stand_in_columns(id, from, margin);
            self.over_columns(id, ask);
        }
    }
}
/// How much room something has that stands so between two places in a room, if
/// it is not to leave that.
fn used_by(stance: Stance, from: f32, to: f32, whole: f32) -> f32 {
    match stance.side {
        Some(AlignItems::Center) => {
            let middle = (from + to) / 2.0;
            2.0 * middle.min(whole - middle)
        }
        Some(AlignItems::End | AlignItems::LastBaseline) => to,
        _ => whole - from,
    }
}

#[cfg(test)]
#[path = "tests/positioned_columns.rs"]
mod tests;
