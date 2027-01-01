//! Flexible boxes: items in rows or columns that share what room there is.
//!
//! In all pairs here the way the items go comes before the way across; `ways`
//! says which side of the page that is.

use crate::block::{across_ratio, acts_auto_across, is_by_contents};
use crate::columns::{Row, Seat, Seats};
use crate::style::{
    AlignContent, AlignItems, Display, FlexDirection, FlexWrap, Len, Look, Overflow, Tracks, Which,
};
use crate::tracks::{is_share, Way};
use crate::{Ask, Edges, Flow, Got, Id, Kind, Room};
use std::ops::Range;
use std::rc::Rc;

/// An item while the room is shared out. Sizes are of border boxes.
struct Item {
    id: Id,
    look: Rc<Look>,
    edges: Edges,
    /// The size it starts from, and what its style and its contents allow.
    base: f32,
    least: f32,
    most: f32,
    /// Whether that is a size by itself and not only by what is in the item.
    is_named: bool,
    /// How large it is, along and across.
    size: [f32; 2],
    /// The size across that others decide, if they do.
    across: Option<f32>,
    /// Where it is, from the start of the line and of the room across.
    at: [f32; 2],
    got: Got,
}
/// What all items of a box have in common.
struct Bar {
    tracks: Rc<Tracks>,
    ways: [usize; 2],
    is_row: bool,
    /// Whether the way along and the way across go backwards.
    turned: [bool; 2],
    /// Those ways as others see them who ask for one of their ends.
    ends: [Way; 2],
    /// The room within, as far as it is known.
    inner: [Option<f32>; 2],
    /// Whether shares of the size of the box along each side of the page are of
    /// something.
    holds: [bool; 2],
    gap: [f32; 2],
    /// Over how many lines the room across is shared out from the start.
    count: usize,
}
impl Bar {
    /// Tells how many items there are, which are in as many lines at most.
    fn has_items(&mut self, n: usize) {
        if self.tracks.balances && self.wraps() {
            self.count = (self.tracks.line_count as usize).min(n).max(1);
        }
    }
    /// The room across for one line, as far as it is known before there are any.
    fn room_across(&self) -> Option<f32> {
        let room = self.inner[1]?;
        if self.count < 2 {
            return Some(room);
        }
        let n = self.count as f32;
        Some(((room - self.gap[1] * (n - 1.0)) / n).max(0.0))
    }
    fn wraps(&self) -> bool {
        self.tracks.wrap != FlexWrap::NoWrap
    }
    /// What the shares in an item are of.
    fn whole(&self) -> [Option<f32>; 2] {
        let mut whole = [None; 2];
        for i in 0..2 {
            whole[self.ways[i]] = self.inner[i];
        }
        for (whole, holds) in whole.iter_mut().zip(self.holds) {
            *whole = whole.filter(|_| holds);
        }
        whole
    }
    fn side(&self, look: &Look) -> Option<AlignItems> {
        let own = look.tracks.as_ref().and_then(|t| t.align_self);
        AlignItems::of(own, self.tracks.align_items)
    }
}
/// The margins before and after a box along a side of the page.
fn sides(axis: usize, turned: bool) -> (usize, usize) {
    match (axis, turned) {
        (0, false) => (3, 1),
        (0, true) => (1, 3),
        (_, false) => (0, 2),
        (_, true) => (2, 0),
    }
}

impl Flow {
    pub(crate) fn ways_back(&self, look: &Look) -> [bool; 2] {
        if !look.display.is_flex() {
            return Self::turned(look);
        }
        let bar = self.bar(look);
        let mut out = [false; 2];
        for i in 0..2 {
            out[bar.ways[i]] = bar.turned[i];
        }
        out
    }
    fn bar(&self, look: &Look) -> Bar {
        let tracks = look.tracks.clone().unwrap_or_default();
        let (line, block) = (look.mode.line(), look.mode.block());
        let is_row = matches!(
            tracks.direction,
            FlexDirection::Row | FlexDirection::RowReverse
        );
        let ways = if is_row { [line, block] } else { [block, line] };
        let page = Self::turned(look);
        let back = matches!(
            tracks.direction,
            FlexDirection::RowReverse | FlexDirection::ColumnReverse
        );
        let turned = [
            page[ways[0]] ^ back,
            page[ways[1]] ^ (tracks.wrap == FlexWrap::WrapReverse),
        ];
        Bar {
            ways,
            is_row,
            turned,
            ends: [0, 1].map(|i| Way::new(look, ways[i], turned[i])),
            inner: [None; 2],
            holds: [true, false],
            gap: [0.0; 2],
            count: 1,
            tracks,
        }
    }
    fn gaps_of(&self, look: &Look, whole: [Option<f32>; 2], ways: [usize; 2]) -> [f32; 2] {
        // Gaps between columns are along the lines, whichever way these run.
        ways.map(|axis| {
            let l = look.gap[usize::from(axis == look.mode.line())];
            self.len(l, whole[axis]).unwrap_or(0.0).max(0.0)
        })
    }
    /// The narrowest and the widest a flexible box is by what is in it.
    pub(crate) fn flex_wide(&mut self, id: Id) -> [f32; 2] {
        let items = self.track_items(id);
        let look = self.node(id).look.clone();
        let mut bar = self.bar(&look);
        bar.has_items(items.len());
        let axis = look.mode.line();
        let edge = self.edges(id, None).inner_along(axis);
        let gap = self.gaps_of(&look, [None; 2], [axis, 1 - axis])[0];
        let (mut least, mut most) = (0.0f32, 0.0f32);
        let mut sizes = Vec::new();
        for &k in items.iter() {
            // Margins may take away more than an item has, which leaves more
            // room for the others in its row.
            let mut w = match bar.is_row && !bar.wraps() {
                true => self.wide_around(k, axis),
                false => self.wide_outside(k, axis),
            };
            if bar.is_row {
                w = self.wide_by_basis(k, axis, w);
                most += w[1];
                least = if bar.wraps() {
                    least.max(w[0])
                } else {
                    least + w[0]
                };
            } else {
                (least, most) = (least.max(w[0]), most.max(w[1]));
            }
            if bar.is_row && bar.count > 1 {
                sizes.push(f64::from(w[1].max(0.0)));
            }
        }
        if !bar.is_row {
            if let Some(w) = self.columns_wide(id, &look, bar, &items) {
                return [least.min(w) + edge, w + edge];
            }
        } else if bar.count > 1 {
            // As wide as the longest line, once they are as even as can be.
            let gap = f64::from(gap);
            let lines = crate::balance::split(&sizes, gap, f64::INFINITY, bar.count);
            let one = |r: Range<usize>| {
                let n = r.len().saturating_sub(1) as f64;
                sizes.get(r).unwrap_or_default().iter().sum::<f64>() + gap * n
            };
            most = lines.into_iter().map(one).fold(0.0, f64::max) as f32;
        } else {
            let gaps = gap * items.len().saturating_sub(1) as f32;
            most += gaps;
            if !bar.wraps() {
                least += gaps;
            }
        }
        let least = least.max(0.0);
        [least + edge, most.max(least) + edge]
    }

    /// What an item asks for in a row, where it may not grow over the size it
    /// begins with or not shrink under that.
    fn wide_by_basis(&mut self, id: Id, axis: usize, wide: [f32; 2]) -> [f32; 2] {
        let look = self.node(id).look.clone();
        let Some(t) = &look.tracks else {
            return wide;
        };
        let e = self.edges(id, None);
        let margin = e.margin_along(axis);
        let base = match t.basis {
            l if look.is_resized(Which::Basis, 0) => {
                let natural = match l {
                    Len::MinContent => self.wide(id, axis)[0],
                    Len::Auto => wide[1] - margin,
                    l => match self.named(id, l, axis, None, &e) {
                        Some(b) => b,
                        None => self.wide(id, axis)[1],
                    },
                };
                self.resized(id, Which::Basis, axis, natural, None, &e)
            }
            // One that hangs on the contents says nothing new.
            Len::Auto | Len::MinContent | Len::MaxContent => return wide,
            l => match self.named(id, l, axis, None, &e) {
                Some(b) => b,
                None => return wide,
            },
        };
        let (least, most) = self.bounds(id, axis, None, &e);
        let scrolls = !matches!(look.overflow[axis], Overflow::Visible | Overflow::Clip);
        let least = match look.min[axis].is_auto() && !scrolls {
            true => {
                let own = self.named_own(id, axis, None, &e);
                let own = own.unwrap_or(f32::INFINITY).min(self.wide(id, axis)[0]);
                match look.is_resized(Which::Least, axis) {
                    true => self.resized(id, Which::Least, axis, own, None, &e),
                    false => least.max(own.min(most)),
                }
            }
            false => least,
        };
        wide.map(|w| {
            let mut w = w - margin;
            if t.grow == 0.0 {
                w = w.min(base);
            }
            if t.shrink == 0.0 {
                w = w.max(base);
            }
            w.min(most).max(least) + margin
        })
    }
    /// How wide columns are that begin anew where a known height ends, or that
    /// there are to be so many of. One alone is as wide as its widest item, but
    /// where items are moved to stand on a line.
    fn columns_wide(&mut self, id: Id, look: &Look, mut bar: Bar, items: &[Id]) -> Option<f32> {
        let e = self.edges(id, None);
        let axis = bar.ways[0];
        let mut room = f32::INFINITY;
        if bar.wraps() {
            // Limits that hang on the contents hang on how wide those are, which
            // is what is asked for here.
            let whole = self.known_height(id, axis);
            let [high, least, most] =
                [look.size, look.min, look.max].map(|l| self.named(id, l[axis], axis, whole, &e));
            let most = most.unwrap_or(f32::INFINITY);
            let high = high.map_or(most, |h| h.min(most)).max(least.unwrap_or(0.0));
            room = (high - e.inner_along(axis)).max(0.0);
        }
        let is_known = room.is_finite();
        if !is_known && bar.count < 2 {
            let on_line = |k: &Id| {
                let side = bar.side(&self.node(*k).look);
                matches!(side, Some(AlignItems::Baseline | AlignItems::LastBaseline))
            };
            if items.len() < 2 || !items.iter().any(on_line) {
                return None;
            }
        }
        bar.inner[0] = is_known.then_some(room);
        bar.gap = self.gaps_of(look, [None; 2], bar.ways);
        let mut all: Vec<Item> = Vec::with_capacity(items.len());
        for &k in items {
            let item = self.start_item(&bar, k);
            all.push(item);
        }
        let lines = self.break_lines(&bar, &all, is_known.then_some(room));
        for r in lines.iter().filter(|_| is_known) {
            share_out(&bar, &mut all[r.clone()], room);
        }
        self.across(&bar, &mut all, &lines, [0.0, f32::INFINITY], false, None)
    }

    /// Lays out a flexible box. Unless it `keeps`, only its size counts.
    pub(crate) fn flex(&mut self, id: Id, ask: Ask, keeps: bool) -> Got {
        let items = self.track_items(id);
        let look = self.node(id).look.clone();
        let mut bar = self.bar(&look);
        bar.has_items(items.len());
        let (along, across) = (look.mode.line(), look.mode.block());
        if let Some(new) = self.ask_resized(id, &ask) {
            return self.flex(id, new, keeps);
        }
        let before = std::mem::take(&mut self.node_mut(id).place.sunk);
        let mut e = self.edges_in(id, ask.whole);
        let line = self.first_size(id, &ask, along, &e);
        if look.framed {
            self.title(id, Some(line - e.inner_along(along)), &ask, &e);
            e = self.edges_in(id, ask.whole);
        }
        let mut named = ask.known[across];
        if named.is_none() && ask.own {
            named = match (look.size[across], ask.room[across]) {
                (Len::Stretch, Room::Is(r)) => Some(r),
                (l, _) => self.named(id, l, across, ask.whole[across], &e),
            };
        }
        let holds = named.is_some() && !(ask.loose && ask.known[across].is_some());
        let mut offset_basis = holds;
        let mut by_shape = false;
        if let (None, Some(r), true) = (
            named,
            look.ratio,
            acts_auto_across(look.size[across], ask.whole[across]),
        ) {
            let is_whole = look.border_box && !r.1;
            named = Some(across_ratio(line, r.0, across, is_whole, &e));
            offset_basis = true;
            by_shape = look.min[across].is_auto()
                && matches!(look.overflow[across], Overflow::Visible | Overflow::Clip);
        }
        if look.ignores_contents[across] {
            // The title on a border is part of what is within.
            let within = (look.instead[across] - e.sunk[across]).max(0.0);
            named = named.or(Some(within + e.inner_along(across)));
        }
        let limits = match ask.own && ask.known[across].is_none() {
            true => self.bounds(id, across, ask.whole[across], &e),
            false => (e.inner_along(across), f32::INFINITY),
        };
        let named = named.map(|h| h.min(limits.1).max(limits.0));
        let edge = [e.inner_along(along), e.inner_along(across)];
        let room = (line - edge[0]).max(0.0);
        let high = named.filter(|_| !by_shape).map(|h| (h - edge[1]).max(0.0));
        let mut limits = [limits.0 - edge[1], limits.1 - edge[1]].map(|x| x.max(0.0));
        // The ratio gives a row room for alignment even when its contents
        // can make it taller. Keep measuring those contents at auto height.
        if let (true, true, Some(h)) = (bar.is_row, by_shape, named) {
            limits[0] = limits[0].max(h - edge[1]);
        }
        bar.inner = match bar.is_row {
            true => [Some(room), high],
            false => [high, Some(room)],
        };
        bar.holds = [true; 2];
        bar.holds[across] = holds || by_shape;
        let mut whole = [None; 2];
        (whole[along], whole[across]) = (Some(room), high.filter(|_| holds));
        bar.gap = self.gaps_of(&look, whole, bar.ways);

        let mut all: Vec<Item> = Vec::with_capacity(items.len());
        for &k in items.iter() {
            let item = self.start_item(&bar, k);
            all.push(item);
        }
        // One whose height comes of what is in it has none while lines are
        // parted.
        let is_open = !holds && look.is_resized(Which::Own, across);
        let limit = match bar.is_row {
            true => Some(room),
            false if is_open => None,
            // The preferred height limits wrapping even when the column
            // can grow to accommodate an oversized unbreakable item.
            false => named
                .map(|h| (h - edge[1]).max(0.0))
                .or(Some(limits[1]).filter(|x| x.is_finite())),
        };
        let lines = self.break_lines(&bar, &all, limit);
        // Along a column whose height nobody named it is as high as its items
        // ask for.
        let main = bar.inner[0].unwrap_or_else(|| {
            let one = |r: &Range<usize>| -> f32 {
                let sum: f32 = all[r.clone()]
                    .iter()
                    .map(|i| i.size[0] + margin(&bar, i, 0))
                    .sum();
                sum + bar.gap[0] * r.len().saturating_sub(1) as f32
            };
            let most = lines.iter().map(one).fold(0.0, f32::max);
            most.min(limits[1]).max(limits[0])
        });
        for r in &lines {
            share_out(&bar, &mut all[r.clone()], main);
        }
        let mut parts = Vec::new();
        let asks = (keeps && (look.has_lines || self.has_columns)).then_some(&mut parts);
        let deep = self.across(&bar, &mut all, &lines, limits, keeps, asks);
        let content = match bar.is_row {
            true => deep.unwrap_or(0.0),
            false => main,
        };
        let mut high = content.min(limits[1]).max(limits[0]);
        if let Some(h) = named {
            high = (h - edge[1]).max(0.0);
            if by_shape {
                let least = content + edge[1];
                let whole = ask.whole[across];
                let least = self.resized(id, Which::Least, across, least, whole, &e);
                high = high.max(least - edge[1]).min(limits[1]);
            }
        }
        let mut size = [0.0; 2];
        size[along] = line;
        size[across] = high + edge[1];
        let inner = match bar.is_row {
            true => [room, high],
            false => [high, room],
        };
        for r in &lines {
            put_along(&bar, &mut all[r.clone()], inner[0]);
        }
        // From the way of the box to the sides of the page.
        let start = [e.inner()[3], e.inner()[0]];
        if look.has_lines && !parts.is_empty() {
            let ways = [0, 1].map(|n| crate::gaps::Way {
                start: match bar.turned[n] {
                    true => -start[bar.ways[n]],
                    false => start[bar.ways[n]],
                },
                back: bar.turned[n].then_some(inner[n]),
            });
            let (a, b) = sides(bar.ways[0], bar.turned[0]);
            let rows = Self::rows_of(&parts, &lines, |n| {
                let i = &all[n];
                let m = i.edges.margin;
                [i.at[0] - m[a], i.at[0] + i.size[0] + m[b]]
            });
            let page = Self::turned(&look);
            let turned = [0, 1].map(|n| bar.turned[n] != page[bar.ways[n]]);
            let gaps = crate::gaps::of_lines(&rows, inner[0], bar.is_row, bar.ways, ways, turned);
            self.node_mut(id).rare().gaps = gaps;
        }
        for i in &mut all {
            let mut at = [0.0; 2];
            for (n, &axis) in bar.ways.iter().enumerate() {
                let x = match bar.turned[n] {
                    true => inner[n] - i.at[n] - i.size[n],
                    false => i.at[n],
                };
                at[axis] = start[axis] + x;
            }
            i.at = at;
        }
        // The box stands on the lines of the first item that does in the row at
        // the top and of the last one in the lowest, or else of the first and
        // the last of all, as one sees them.
        let is_back = matches!(
            bar.tracks.direction,
            FlexDirection::RowReverse | FlexDirection::ColumnReverse
        );
        let is_up = bar.tracks.wrap != FlexWrap::WrapReverse;
        let ends = match is_up {
            true => [lines.first(), lines.last()],
            false => [lines.last(), lines.first()],
        };
        let mut stands = [None; 2];
        for (n, r) in ends.into_iter().enumerate() {
            let Some(row) = r.and_then(|r| all.get(r.clone())) else {
                continue;
            };
            let on_line = |i: &&Item| self.on_line(&bar, i).is_some();
            let i = match (n == 1) == is_back {
                true => row.iter().find(on_line).or(row.first()),
                false => row.iter().rev().find(on_line).or(row.last()),
            };
            stands[n] = i.map(|i| {
                let (_, near) = self.stands_on(i.id, &i.got, across, n == 1, &look);
                let near = i.at[across] + near;
                match Self::turned(&look)[across] {
                    true => size[across] - near,
                    false => near,
                }
            });
        }
        let got = Got {
            size,
            first: stands[0],
            last: stands[1],
        };
        if !keeps {
            // What is seen stays as it was laid out.
            self.node_mut(id).place.sunk = before;
            return got;
        }
        // Only the outer lines propagate breaks to the container. Use
        // the final line membership, including order and wrap-reverse.
        let breaks = [0, 1].map(|edge| {
            let line = if (edge == 0) ^ bar.turned[1] {
                lines.first()
            } else {
                lines.last()
            };
            self.has_forced_breaks
                && bar.is_row
                && line.is_some_and(|r| all[r.clone()].iter().any(|i| self.item_break(i.id, edge)))
        });
        if breaks != [false; 2] || self.node(id).rare.is_some() {
            self.node_mut(id).rare().track_breaks = breaks;
        }
        if self.has_columns {
            let is_back = bar.turned[1] ^ Self::turned(&look)[bar.ways[1]];
            let top = look.mode.sides(e.inner()).before;
            // One that was only stretched to a height gets higher with those
            // beside it.
            let is_open = look.size[look.mode.block()].is_auto();
            let grows = named.is_none() || is_open || bar.wraps();
            let row = |&[a, b]: &[f32; 2]| Row {
                at: top + if is_back { inner[1] - b } else { a },
                size: b - a,
                grows,
            };
            let mut seats = Vec::with_capacity(all.len());
            for (n, r) in lines.iter().enumerate() {
                seats.extend(all[r.clone()].iter().map(|i| Seat {
                    id: i.id,
                    from: n,
                    to: n + 1,
                    stretches: self.may_stretch(&bar, i),
                }));
            }
            let seats = match bar.is_row {
                true => Seats::of_rows(parts.iter().map(row).collect(), seats),
                false => Seats::of_lanes(lines.len(), seats),
            };
            self.keep_seats(id, seats);
        }
        self.store_edges(id, &e);
        self.node_mut(id).place.size = size;
        self.place_title(id, size[0]);
        let mut whole = [None; 2];
        // A height measured from the children is not a percentage basis
        // for their relative offsets. Their inline offsets still use the row.
        whole[along] = Some(room);
        whole[across] = offset_basis.then_some(high);
        for i in &all {
            let moved = self.moved(i.id, whole);
            let p = &mut self.node_mut(i.id).place;
            (p.holder, p.moved, p.margin) = (id, moved, i.edges.margin);
            p.at = [i.at[0] + moved[0], i.at[1] + moved[1]];
        }
        let kids = self.node(id).kids.clone();
        for &k in kids.iter() {
            if self.node(k).look.is_out() {
                let still = [e.inner()[3], e.inner()[0]];
                let p = &mut self.node_mut(k).place;
                (p.still, p.still_in) = (still, id);
            }
        }
        got
    }

    /// A block flex item can inherit a break from its first or last
    /// in-flow child. Stop at line content or a nested column context.
    pub(super) fn item_break(&self, mut id: Id, edge: usize) -> bool {
        loop {
            let n = self.node(id);
            if n.look.column_breaks[edge] {
                return true;
            }
            if n.look.columns.is_some() {
                return false;
            }
            if n.look.display.is_flex() || n.look.display.is_grid() {
                return n.rare.as_ref().is_some_and(|r| r.track_breaks[edge]);
            }
            if !matches!(
                n.look.display,
                Display::Block | Display::ListItem | Display::FlowRoot
            ) {
                return false;
            }
            let mut kids = n.kids.iter().copied().filter(|&k| {
                let child = self.node(k);
                !child.look.is_out()
                    && !child.look.floats()
                    && (!self.is_in_lines(k) || !child.place.fragments.is_empty())
            });
            let Some(k) = (if edge == 0 {
                kids.next()
            } else {
                kids.next_back()
            }) else {
                return false;
            };
            if self.is_inline(k) {
                return false;
            }
            id = k;
        }
    }

    /// The size an item begins with, and how far it may go from there.
    fn start_item(&mut self, bar: &Bar, id: Id) -> Item {
        let look = self.node(id).look.clone();
        let whole = bar.whole();
        let e = self.edges(id, whole[look_line(bar)]);
        let [main, cross] = bar.ways;
        let is_shown = matches!(self.node(id).kind, Kind::Replaced(_));
        let across = self.stretched(bar, id, &look, &e);
        // The size across, if it is known before the item is laid out.
        let cross_known = across.or_else(|| {
            let x = self.named_own(id, cross, whole[cross], &e)?;
            let (least, most) = self.bounds(id, cross, whole[cross], &e);
            Some(x.min(most).max(least))
        });
        let by_content = look.tracks.as_ref().is_some_and(|t| t.by_content);
        let (basis, which) = match look.tracks.as_ref().map(|t| t.basis) {
            None | Some(Len::Auto) => (look.size[main], Which::Own),
            Some(b) => (b, Which::Basis),
        };
        let named = self.named(id, basis, main, whole[main], &e);
        let shape = |flow: &Flow, other: f32| -> Option<f32> {
            if let (Some(r), false) = (look.ratio, is_shown) {
                let is_whole = look.border_box && !r.1;
                return Some(across_ratio(other, r.0, main, is_whole, &e));
            }
            let Kind::Replaced(natural) = flow.node(id).kind else {
                return None;
            };
            let (r, is_border) = match (look.ratio, natural.ratio) {
                (Some((r, false)), _) => (r, look.border_box),
                (_, Some(r)) => (r, false),
                (Some((r, true)), None) => (r, look.border_box),
                _ => return None,
            };
            Some(across_ratio(other, r, main, is_border, &e))
        };
        let by_shape = cross_known.and_then(|c| shape(self, c));
        // With a shape its limits across say as well how far its contents can
        // make it go along.
        let wholes = [None, whole[cross]];
        let carried = self.carried(id, main, (0.0, f32::INFINITY), wholes, &e);
        // How large the contents make it.
        let mut contents: Option<[f32; 2]> = None;
        let mut measure = |flow: &mut Flow| {
            *contents.get_or_insert_with(|| {
                let own = if main == look.mode.line() && !is_shown && !look.display.is_table() {
                    flow.wide(id, main)
                } else {
                    [flow.long(bar, id, &look, &e, cross_known); 2]
                };
                own.map(|x| x.min(carried.1).max(carried.0))
            })
        };
        let scrolls = !matches!(look.overflow[main], Overflow::Visible | Overflow::Clip);
        // What goes by the contents along its lines goes by the shape that comes
        // of its other side.
        let words = is_by_contents(basis) && !by_content;
        let is_shaped = by_shape.is_some() && !is_shown;
        let is_shaped = is_shaped && (by_content || (words && main == look.mode.line()));
        let base = match (named, basis) {
            (Some(b), _) => b,
            _ if is_shaped => {
                let b = by_shape.unwrap_or(0.0);
                match look.min[main] != Len::Auto || scrolls {
                    true => b,
                    false => b.max(measure(self)[0]),
                }
            }
            (_, Len::MinContent) => measure(self)[0],
            (_, Len::MaxContent) => measure(self)[1],
            // No wider than there is room, but where a word is.
            (_, Len::FitContent) if whole[main].is_some() && main == look.mode.line() => {
                let [least, most] = measure(self);
                let room = whole[main].unwrap_or(0.0) - e.margin_along(main);
                most.min(room).max(least)
            }
            _ => match by_shape {
                Some(b) if is_shown || look.min[main] != Len::Auto || scrolls => b,
                Some(b) => b.max(measure(self)[0]),
                None => measure(self)[1],
            },
        };
        let mut base = self.resized(id, which, main, base, whole[main], &e);
        if which == Which::Own {
            // What the basis makes of the size that it goes by.
            base = self.resized(id, Which::Basis, main, base, whole[main], &e);
        }
        let (mut least, mut most) = self.bounds(id, main, whole[main], &e);
        if main != look.mode.line() && !is_shown {
            // How far lines go down hangs on the width that they have here.
            if is_by_contents(look.max[main]) {
                let high = measure(self)[1];
                most = self.resized(id, Which::Most, main, high, whole[main], &e);
            }
            if is_by_contents(look.min[main]) {
                let high = measure(self)[1];
                least = self.resized(id, Which::Least, main, high, whole[main], &e);
            }
            most = most.max(least);
        }
        if look.min[main].is_auto() && !scrolls {
            let size = self.named_own(id, main, whole[main], &e);
            let own = match by_shape {
                Some(b) if is_shown => b,
                // Its shape makes it that wide whatever is in it.
                Some(b) => b.max(measure(self)[0]),
                _ => measure(self)[0],
            };
            // A picture that takes a share of the row may shrink to nothing.
            let own = match is_shown && size.is_none() && is_share(look.size[main]) {
                true => 0.0,
                false => own,
            };
            // So may a field, but for what its style adds to the share.
            let own = match self.is_field(id) && is_share(look.size[main]) {
                true => (self.named(id, look.size[main], main, Some(0.0), &e)).unwrap_or(0.0),
                false => own,
            };
            let own = size.map_or(own, |s| own.min(s));
            least = match look.is_resized(Which::Least, main) {
                true => self.resized(id, Which::Least, main, own, whole[main], &e),
                false => least.max(own.min(most)),
            };
        }
        if look.display.is_table() {
            let narrow = match main == look.mode.line() {
                true => self.wide(id, main)[0],
                false => {
                    let high = measure(self)[0];
                    // What its style names is without the captions.
                    let titles = self.node(id).rare.as_ref().map_or(0.0, |r| r.titles);
                    if named.is_some() {
                        base += titles;
                    }
                    if !look.min[main].is_auto() {
                        least += titles;
                    }
                    high
                }
            };
            // It is never smaller than what is in it, whatever its style says.
            least = least.max(narrow);
        }
        let most = most.max(least);
        Item {
            id,
            is_named: named.is_some() || by_shape.is_some(),
            base,
            least,
            most,
            size: [base.min(most).max(least), 0.0],
            across,
            at: [0.0; 2],
            got: Got::default(),
            edges: e,
            look,
        }
    }
    /// The size across of an item that is stretched over a room that is known
    /// from the start.
    fn stretched(&mut self, bar: &Bar, id: Id, look: &Look, e: &Edges) -> Option<f32> {
        let room = bar.room_across().filter(|_| !bar.wraps())?;
        self.stretched_to(bar, id, look, e, room)
    }
    fn stretched_to(
        &mut self,
        bar: &Bar,
        id: Id,
        look: &Look,
        e: &Edges,
        room: f32,
    ) -> Option<f32> {
        let cross = bar.ways[1];
        let (a, b) = sides(cross, false);
        let stretches = matches!(bar.side(look), None | Some(AlignItems::Stretch))
            && look.size[cross].is_auto()
            && !e.auto[a]
            && !e.auto[b];
        if !stretches && look.size[cross] != Len::Stretch {
            return None;
        }
        let (least, most) = self.limits_in_line(bar, id, look, e, room);
        let left = (room - e.margin_along(cross)).max(0.0);
        let left = self.resized(id, Which::Own, cross, left, bar.whole()[cross], e);
        Some(left.min(most).max(least))
    }
    /// How far an item may go across in a line that is so deep. A limit that is
    /// all the room there is means that of the line, and only there is it known
    /// how much that is.
    fn limits_in_line(
        &mut self,
        bar: &Bar,
        id: Id,
        look: &Look,
        e: &Edges,
        deep: f32,
    ) -> (f32, f32) {
        let cross = bar.ways[1];
        let whole = bar.whole()[cross];
        let (mut least, mut most) = self.bounds(id, cross, whole, e);
        let all = (deep - e.margin_along(cross)).max(e.inner_along(cross));
        if look.max[cross] == Len::Stretch {
            most = self.resized(id, Which::Most, cross, all, whole, e);
        }
        if look.min[cross] == Len::Stretch {
            least = self.resized(id, Which::Least, cross, all, whole, e);
        }
        (least, most.max(least))
    }
    /// Lays out an item with such a limit, now that its line is known.
    fn hold_to_line(&mut self, bar: &Bar, i: &mut Item, deep: f32, keeps: bool) {
        let cross = bar.ways[1];
        let look = i.look.clone();
        let (least, most) = self.limits_in_line(bar, i.id, &look, &i.edges, deep);
        let own = self.named_own(i.id, cross, bar.whole()[cross], &i.edges);
        let size = own.unwrap_or(i.size[1]).min(most).max(least);
        i.across = Some(size);
        let ask = self.last_ask(bar, i, i.across);
        if keeps {
            i.got = self.by_itself(i.id, ask);
        }
        i.size[1] = size;
        i.got.size[cross] = size;
    }
    /// How far an item goes along by what is in it, whatever its style says of
    /// that.
    fn long(&mut self, bar: &Bar, id: Id, look: &Look, e: &Edges, across: Option<f32>) -> f32 {
        let [main, cross] = bar.ways;
        let whole = bar.whole();
        let room = match bar.room_across() {
            Some(r) => Room::Is((r - e.margin_along(cross)).max(0.0)),
            None => Room::Most,
        };
        let mut ask = Ask {
            known: [None; 2],
            room: [Room::Most; 2],
            whole,
            own: false,
            lift: 0.0,
            loose: false,
        };
        ask.room[cross] = room;
        ask.known[cross] = across;
        if let Kind::Replaced(natural) = self.node(id).kind {
            // A drawing with a shape and no size is as wide as the row.
            if let (Some(r), true) = (bar.inner[0], natural.size == [None; 2]) {
                if natural.ratio.is_some() && bar.is_row {
                    ask.room[main] = Room::Is(r);
                }
            }
            let size = self.size_of(id, ask).size;
            if across.is_none() {
                // A limit across carries over to the way along, or a picture
                // that is held to the width of a column keeps its full height.
                let (least, most) = self.bounds(id, cross, whole[cross], e);
                let held = size[cross].min(most).max(least);
                if held != size[cross] {
                    ask.known[cross] = Some(held);
                    return self.size_of(id, ask).size[main];
                }
            }
            return size[main];
        }
        if across.is_none() && cross == look.mode.line() {
            // As wide as it wants to be, but not wider than the room.
            let mut wide = ask;
            wide.own = true;
            ask.known[cross] = Some(self.first_size(id, &wide, cross, e));
        }
        self.size_of(id, ask).size[main]
    }
    /// Which items stand in which line.
    fn break_lines(&self, bar: &Bar, all: &[Item], limit: Option<f32>) -> Vec<Range<usize>> {
        if bar.tracks.balances && bar.wraps() && (limit.is_some() || bar.count > 1) {
            // Items that margins make smaller than nothing count for nothing.
            let long = |i: &Item| f64::from((i.size[0] + margin(bar, i, 0)).max(0.0));
            let sizes: Vec<f64> = all.iter().map(long).collect();
            let limit = limit.map_or(f64::INFINITY, f64::from);
            return crate::balance::split(&sizes, bar.gap[0].into(), limit, bar.count);
        }
        let mut lines = Vec::new();
        let mut from = 0;
        if let (true, Some(limit)) = (bar.wraps(), limit) {
            let mut used = 0.0;
            for (n, i) in all.iter().enumerate() {
                let own = i.size[0] + margin(bar, i, 0);
                if n > from && used + bar.gap[0] + own > limit + 0.01 {
                    lines.push(from..n);
                    (from, used) = (n, own);
                } else {
                    used += own + if n > from { bar.gap[0] } else { 0.0 };
                }
            }
        }
        if !all.is_empty() {
            lines.push(from..all.len());
        }
        lines
    }
    /// How large items and lines are across, and where. Returns how much of
    /// that there is where nobody said how much there should be.
    fn across(
        &mut self,
        bar: &Bar,
        all: &mut [Item],
        lines: &[Range<usize>],
        limits: [f32; 2],
        keeps: bool,
        mut parts: Option<&mut Vec<[f32; 2]>>,
    ) -> Option<f32> {
        let cross = bar.ways[1];
        for i in all.iter_mut() {
            let ask = self.last_ask(bar, i, i.across);
            // One that is not stretched is as large as it is here.
            let ends = i.across.is_some() || !self.may_stretch(bar, i);
            let ends = ends && !has_line_limits(bar, i);
            i.got = match keeps && ends {
                true => self.by_itself(i.id, ask),
                false => self.size_of(i.id, ask),
            };
            i.size[1] = i.got.size[cross];
        }
        // The lines, how deep each is, and how far down its text stands.
        let mut deep: Vec<(f32, [f32; 2])> = Vec::with_capacity(lines.len());
        let is_one = !bar.wraps();
        for r in lines {
            // Those that stand on their first lines are held to the start, and
            // those on their last ones to the end.
            // The line they stand on may well be outside of all of them.
            let none = [f32::NEG_INFINITY; 2];
            let (mut most, mut up, mut down) = (0.0f32, none, none);
            for i in &all[r.clone()] {
                let own = i.size[1] + margin(bar, i, 1);
                if let Some((is_end, by)) = self.line_across(bar, i) {
                    let n = usize::from(is_end);
                    up[n] = up[n].max(by);
                    down[n] = down[n].max(own - by);
                } else {
                    most = most.max(own);
                }
            }
            let mut x = most.max(up[0] + down[0]).max(up[1] + down[1]).max(0.0);
            if is_one {
                x = match bar.inner[1] {
                    Some(room) => room,
                    None if bar.is_row => x.min(limits[1]).max(limits[0]),
                    None => x,
                };
            }
            deep.push((x, up));
        }
        let gaps = bar.gap[1] * lines.len().saturating_sub(1) as f32;
        let sum = deep.iter().map(|d| d.0).sum::<f32>() + gaps;
        let room = bar.inner[1].unwrap_or(sum.min(limits[1]).max(limits[0]));
        let (mut at, mut more) = (0.0, 0.0);
        if !is_one && !lines.is_empty() {
            let left = room - sum;
            let n = lines.len() as f32;
            // Lines may go up the page, but its start and its end do not turn.
            let is_safe = bar.tracks.safe.content[1];
            let content = bar.ends[1].content(bar.tracks.align_content, is_safe, left);
            if matches!(content, None | Some(AlignContent::Stretch)) {
                deep.iter_mut().for_each(|d| d.0 += left.max(0.0) / n);
            } else {
                (at, more) = spread(content, left, n);
            }
        }
        for (r, (deep, up)) in lines.iter().zip(deep) {
            for i in &mut all[r.clone()] {
                if !is_one {
                    self.widen(bar, i, deep, keeps);
                }
                if i.across.is_none() && self.may_stretch(bar, i) {
                    let look = i.look.clone();
                    i.across = self.stretched_to(bar, i.id, &look, &i.edges, deep);
                    let ask = self.last_ask(bar, i, i.across);
                    i.got = match keeps {
                        true => self.by_itself(i.id, ask),
                        false => i.got,
                    };
                    i.size[1] = i.across.unwrap_or(i.size[1]);
                    i.got.size[cross] = i.size[1];
                } else if has_line_limits(bar, i) {
                    self.hold_to_line(bar, i, deep, keeps);
                }
                let (a, b) = sides(cross, bar.turned[1]);
                let left = deep - i.size[1] - i.edges.margin_along(cross);
                let free = left.max(0.0);
                let m = &mut i.edges;
                match (m.auto[a], m.auto[b]) {
                    (true, true) => (m.margin[a], m.margin[b]) = (free / 2.0, free / 2.0),
                    (true, false) => m.margin[a] = free,
                    (false, true) => m.margin[b] = free,
                    _ => {}
                }
                let is_auto = m.auto[a] || m.auto[b];
                let start = m.margin[a];
                let by = match self.line_across(bar, i) {
                    _ if is_auto => 0.0,
                    Some((false, by)) => up[0] - by,
                    Some((true, by)) => left - (up[1] - by),
                    None => {
                        let own = i.look.tracks.as_ref();
                        let own = own.filter(|t| t.align_self.is_some());
                        let is_safe = own.map_or(bar.tracks.safe.items[1], |t| t.safe.own[1]);
                        let way = bar.ends[1];
                        way.stance(bar.side(&i.look), is_safe, Self::turned(&i.look))
                            .by(left)
                    }
                };
                i.at[1] = at + start + by;
            }
            if let Some(parts) = &mut parts {
                parts.push([at, at + deep]);
            }
            at += deep + bar.gap[1] + more;
        }
        bar.inner[1].is_none().then_some(sum)
    }
    /// Whether an item stands on a line together with others, and whether that
    /// is its last one.
    fn on_line(&self, bar: &Bar, i: &Item) -> Option<bool> {
        let (a, b) = sides(bar.ways[1], false);
        let is_last = match bar.side(&i.look)? {
            AlignItems::Baseline => false,
            AlignItems::LastBaseline => true,
            _ => return None,
        };
        (!i.edges.auto[a] && !i.edges.auto[b]).then_some(is_last)
    }
    /// Where that is: whether it is counted from the end across, and how far it
    /// is from there with the margin.
    fn line_across(&self, bar: &Bar, i: &Item) -> Option<(bool, f32)> {
        let is_last = self.on_line(bar, i)?;
        let axis = bar.ways[1];
        let up = &self.node(self.node(i.id).parent).look;
        let (is_far, near) = self.stands_on(i.id, &i.got, axis, is_last, up);
        let is_back = Self::turned(up)[axis];
        // Where lines go up the page, those whose own lines go across keep to
        // the other end.
        let is_turned = axis == 1 && i.look.mode.block() != 1 && is_back;
        let is_end = (is_far != is_back) ^ is_turned;
        let (a, b) = sides(axis, bar.turned[1]);
        Some((
            is_end,
            i.edges.margin[if is_end { b } else { a }]
                + match is_end == bar.turned[1] {
                    true => near,
                    false => i.got.size[axis] - near,
                },
        ))
    }
    fn may_stretch(&self, bar: &Bar, i: &Item) -> bool {
        let cross = bar.ways[1];
        let (a, b) = sides(cross, false);
        (matches!(bar.side(&i.look), None | Some(AlignItems::Stretch))
            && i.look.size[cross].is_auto()
            && !i.edges.auto[a]
            && !i.edges.auto[b])
            || i.look.size[cross] == Len::Stretch
    }
    /// Lets an item go on into the room of its line, where that is larger than
    /// the one it was first told of.
    fn widen(&mut self, bar: &Bar, i: &mut Item, deep: f32, keeps: bool) {
        let cross = bar.ways[1];
        let is_open = i.across.is_none() && i.look.size[cross].is_auto();
        if !is_open || cross != i.look.mode.line() || self.may_stretch(bar, i) {
            return;
        }
        let Some(room) = bar.room_across().filter(|r| deep > r + 0.01) else {
            return;
        };
        let margin = i.edges.margin_along(cross);
        // What had room enough stays as it is.
        if i.size[1] + margin < room - 0.01 {
            return;
        }
        let mut ask = self.last_ask(bar, i, None);
        ask.room[cross] = Room::Is((deep - margin).max(0.0));
        i.got = match keeps {
            true => self.by_itself(i.id, ask),
            false => self.size_of(i.id, ask),
        };
        i.size[1] = i.got.size[cross];
    }
    /// What an item is told when its size along is known.
    fn last_ask(&mut self, bar: &Bar, i: &Item, across: Option<f32>) -> Ask {
        let [main, cross] = bar.ways;
        let whole = bar.whole();
        let room = match bar.room_across() {
            Some(r) => Room::Is((r - i.edges.margin_along(cross)).max(0.0)),
            None => Room::Most,
        };
        let mut ask = Ask {
            known: [None; 2],
            room: [Room::Most; 2],
            whole,
            own: true,
            lift: 0.0,
            loose: false,
        };
        ask.known[main] = Some(i.size[0]);
        ask.known[cross] = across;
        ask.room[cross] = room;
        // Whether the height that is given here counts for the shares in it:
        // one that the item begins with does, and so do one that comes from a
        // column of a known height and one from the line it is stretched over.
        let is_firm = main != i.look.mode.block() || bar.holds[main] || i.is_named;
        ask.loose = ask.known[main].is_some() && !is_firm;
        ask
    }
}
/// Whether an item may be as large across as its line at least or at most.
fn has_line_limits(bar: &Bar, i: &Item) -> bool {
    let cross = bar.ways[1];
    [i.look.min[cross], i.look.max[cross]].contains(&Len::Stretch)
}
fn margin(bar: &Bar, i: &Item, n: usize) -> f32 {
    i.edges.margin_along(bar.ways[n])
}
fn look_line(bar: &Bar) -> usize {
    bar.ways[usize::from(!bar.is_row)]
}
/// Lets the items of a line grow or shrink into the room there is.
fn share_out(bar: &Bar, line: &mut [Item], room: f32) {
    // Factors may be so large that only this many digits hold their sum.
    let gaps = f64::from(bar.gap[0]) * line.len().saturating_sub(1) as f64;
    let margins: f64 = line.iter().map(|i| f64::from(margin(bar, i, 0))).sum();
    let room = f64::from(room) - gaps - margins;
    let sum: f64 = line.iter().map(|i| f64::from(i.size[0])).sum();
    let grows = sum < room;
    let edge = |i: &Item| i.edges.inner_along(bar.ways[0]);
    let factor = |i: &Item| -> f64 {
        let t = i.look.tracks.as_ref();
        match grows {
            true => t.map_or(0.0, |t| t.grow),
            false => t.map_or(1.0, |t| t.shrink),
        }
        .into()
    };
    let mut stays: Vec<bool> = line
        .iter()
        .map(|i| {
            let first = i.size[0];
            factor(i) == 0.0 || (grows && i.base > first) || (!grows && i.base < first)
        })
        .collect();
    let left_of = |line: &[Item], stays: &[bool]| {
        let one =
            |(i, stays): (&Item, &bool)| -> f64 { if *stays { i.size[0] } else { i.base }.into() };
        room - line.iter().zip(stays).map(one).sum::<f64>()
    };
    let first = left_of(line, &stays);
    while stays.iter().any(|s| !s) {
        let mut left = left_of(line, &stays);
        let open = |line: &[Item], by: &dyn Fn(&Item) -> f64| -> f64 {
            line.iter()
                .zip(&stays)
                .filter(|x| !x.1)
                .map(|x| by(x.0))
                .sum()
        };
        let factors = open(line, &factor);
        // Less than one whole part takes only that much of what there is.
        if factors < 1.0 && (first * factors).abs() < left.abs() {
            left = first * factors;
        }
        let scaled = |i: &Item| factor(i) * f64::from(i.base - edge(i)).max(0.0);
        let weights = open(line, &scaled);
        let mut off = 0.0;
        let mut tries = Vec::with_capacity(line.len());
        for (i, stays) in line.iter().zip(&stays) {
            if *stays {
                tries.push((0.0, 0.0));
                continue;
            }
            let x = match grows {
                true if factors > 0.0 => f64::from(i.base) + left * factor(i) / factors,
                false if weights > 0.0 => f64::from(i.base) + left * scaled(i) / weights,
                _ => i.base.into(),
            };
            let held = x.min(i.most.into()).max(i.least.into());
            off += held - x;
            tries.push((x, held));
        }
        // Sizes without end leave a rest that is no number, and then this would
        // not come to an end either.
        let ends = off.abs() < 0.001 || off.is_nan();
        for ((i, stays), (x, held)) in line.iter_mut().zip(&mut stays).zip(tries) {
            if *stays {
                continue;
            }
            i.size[0] = held as f32;
            *stays = if ends {
                true
            } else if off > 0.0 {
                held > x
            } else {
                held < x
            };
        }
    }
}
/// Where the first thing goes and how much more there is between two, where
/// some room is left.
pub(crate) fn spread(side: Option<AlignContent>, left: f32, n: f32) -> (f32, f32) {
    let free = left.max(0.0);
    match side {
        Some(AlignContent::End) => (left, 0.0),
        Some(AlignContent::Center) => (left / 2.0, 0.0),
        Some(AlignContent::SpaceBetween) if n > 1.0 => (0.0, free / (n - 1.0)),
        Some(AlignContent::SpaceAround) if n > 0.0 => (free / n / 2.0, free / n),
        Some(AlignContent::SpaceEvenly) => (free / (n + 1.0), free / (n + 1.0)),
        _ => (0.0, 0.0),
    }
}
/// Puts the items of a line one after the other.
fn put_along(bar: &Bar, line: &mut [Item], room: f32) {
    let main = bar.ways[0];
    let (a, b) = sides(main, bar.turned[0]);
    let gaps = bar.gap[0] * line.len().saturating_sub(1) as f32;
    let used: f32 = line.iter().map(|i| i.size[0] + margin(bar, i, 0)).sum();
    let left = room - used - gaps;
    let autos = |i: &Item| usize::from(i.edges.auto[a]) + usize::from(i.edges.auto[b]);
    let count: usize = line.iter().map(autos).sum();
    let (mut at, mut more) = (0.0, 0.0);
    if count == 0 || left < 0.0 {
        // `start` is that of the box, whichever way its items go.
        let is_safe = bar.tracks.safe.content[0];
        // What would be spread but does not fit begins where the items do.
        let side = match bar.tracks.justify_content {
            Some(AlignContent::SpaceBetween) if left < 0.0 && !is_safe => {
                Some(AlignContent::FlexStart)
            }
            side => side,
        };
        let side = bar.ends[0].content(side, is_safe, left);
        (at, more) = spread(side, left, line.len() as f32);
    }
    let each = left.max(0.0) / count.max(1) as f32;
    for i in line {
        for side in [a, b] {
            if i.edges.auto[side] {
                i.edges.margin[side] = each;
            }
        }
        i.at[0] = at + i.edges.margin[a];
        at = i.at[0] + i.size[0] + i.edges.margin[b] + bar.gap[0] + more;
    }
}
