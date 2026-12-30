//! Several sets of columns below each other: rows of these that have a height
//! of their own, and those before and after something deep within a block that
//! goes over all columns.
//!
//! What stands in the columns is laid out as one long column all the same, and
//! what goes over them takes its own height in it. Here it is found out where
//! that is cut, and where each piece goes.

use super::{rules, Axes, Flow, Id, Mode};
use crate::block::Run;
use crate::style::Display;
use crate::Kind;

const NEAR: f32 = 0.01;
/// So many pieces at most, as for one set.
const MOST: usize = 1000;

/// Something that goes over all columns, by where it is in the long column.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Over {
    pub at: f32,
    pub size: f32,
    /// Its margins before and after it, which the long column knows nothing of.
    pub margin: [f32; 2],
    pub id: Id,
    /// How far down in the long column that goes which is in it.
    pub deep: f32,
}
/// What goes over the columns that are laid out just now.
#[derive(Clone, Debug, Default)]
pub(crate) struct Spanning {
    ids: Vec<Id>,
    /// How wide all columns are together, and how wide one is.
    whole: f32,
    each: f32,
    /// Where the columns begin, as floats count it.
    left: f32,
}
/// Rows of columns that are all as high.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Grid {
    pub high: f32,
    pub gap: f32,
}
impl Grid {
    fn step(self) -> f32 {
        (self.high + self.gap).max(1.0)
    }
    /// Where the next thing goes that would begin here, and how much there is
    /// left of the row there.
    fn room(self, y: f32) -> [f32; 2] {
        let row = ((y + NEAR) / self.step()).floor();
        let down = y - row * self.step();
        match down < self.high - NEAR || down <= NEAR {
            true => [y, (self.high - down).max(0.0)],
            false => [(row + 1.0) * self.step(), self.high],
        }
    }
    fn next(self, y: f32) -> f32 {
        (((y + NEAR) / self.step()).floor() + 1.0) * self.step()
    }
    /// Something that is not to be cut goes to the next row if it only fits
    /// there, or if nothing was before it in this one.
    pub(super) fn fits(self, y: f32, size: f32) -> f32 {
        let [at, left] = self.room(y);
        match left < self.high - NEAR && size > left + NEAR {
            true => self.next(at),
            false => at,
        }
    }
}

/// The columns around a box that has columns itself, by where that is cut.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Outer {
    /// How much there is of the first one, and how high the others are.
    pub first: f32,
    pub high: f32,
    /// From one to the next.
    pub step: f32,
}
impl Outer {
    /// How many of them end above something.
    fn index(self, y: f32) -> f32 {
        match y < self.first - NEAR {
            true => 0.0,
            false => ((y - self.first + NEAR) / self.high).floor() + 1.0,
        }
    }
    fn next(self, y: f32) -> f32 {
        self.first + self.index(y) * self.high
    }
    fn is_first(self, y: f32) -> bool {
        y <= NEAR || (self.next(y) - self.high - y).abs() <= NEAR
    }
    /// The column of those within that follows the last one in a list of breaks,
    /// `count` of which stand beside each other for `step` each, up to where
    /// they end. Also how much there is of the last one.
    pub(super) fn follow(
        self,
        [at, x, y]: [f32; 3],
        (count, step, until): (usize, f32, f32),
    ) -> ([f32; 3], f32) {
        let k = ((x + NEAR) / self.step.max(1.0)).floor();
        let top = at + y + k * self.high;
        let end = self.first + k * self.high;
        let high = (end.min(until) - top).max(1.0);
        let nth = ((x - k * self.step) / step.max(1.0)).round() + 1.0;
        let next = at + high;
        let to = match nth < count as f32 || end >= until - NEAR {
            true => [next, x + step, y - high],
            false => [
                next,
                (k + 1.0) * self.step,
                end - next - (k + 1.0) * self.high,
            ],
        };
        (to, high)
    }
    /// Where something is seen that would be at some place without them.
    fn shift(self, y: f32) -> [f32; 2] {
        let k = self.index(y);
        [k * self.step, -k * self.high]
    }
}

/// What is known before anything is cut.
pub(super) struct Plan<'a> {
    pub count: usize,
    /// From one column to the next.
    pub step: f32,
    /// From where to where the long column goes.
    pub top: f32,
    pub bottom: f32,
    pub overs: &'a [Over],
    pub grid: Option<Grid>,
    pub outer: Option<Outer>,
    /// Where the room ends, if somebody says so.
    pub end: Option<f32>,
    /// Columns are filled one after the other, unless something follows that
    /// goes over all of them.
    pub fills: bool,
    /// Nothing comes after the last set.
    pub is_last: bool,
    /// Room at which a cut leaves nothing for the next column.
    pub margins: &'a [[f32; 2]],
}
/// Where the long column is cut, and what comes of it.
#[derive(Debug, Default)]
pub(super) struct Sets {
    pub starts: Vec<f32>,
    pub breaks: Vec<[f32; 3]>,
    /// What is in no column.
    pub trimmed: Vec<[f32; 2]>,
    pub rows: Vec<rules::Row>,
    /// Where what goes over the columns is cut itself, with all that reaches out
    /// of it, if there are other columns around these.
    pub overs: Vec<(Id, Vec<[f32; 3]>)>,
    /// How far down all of it goes, and how high the highest column is.
    pub end: f32,
    pub high: f32,
}
/// What two margins come to that touch.
fn joined(a: f32, b: f32) -> f32 {
    a.max(b).max(0.0) + a.min(b).min(0.0)
}

impl Plan<'_> {
    /// `split` says where a part of the long column begins anew if its columns
    /// are so high, and `fit` how high they have to be at least for it to have
    /// room in them.
    pub(super) fn sets(
        &self,
        split: impl Fn(f32, [f32; 2]) -> Vec<f32>,
        fit: impl Fn([f32; 2], Option<f32>) -> f32,
    ) -> Sets {
        if let Some(outer) = self.outer {
            return self.sets_within(outer, split, fit);
        }
        let mut out = Sets::default();
        let (mut y, mut from) = (self.top, self.top);
        // The margin after what went over all columns last.
        let mut margin: Option<f32> = None;
        for i in 0..=self.overs.len() {
            let over = self.overs.get(i);
            let to = over.map_or(self.bottom, |o| o.at).max(from);
            if to > from + NEAR || (over.is_none() && out.starts.is_empty()) {
                y += margin.take().unwrap_or(0.0);
                y = self.fill(&mut out, [from, to], y, over.is_none(), &split, &fit);
                from = to;
            } else if over.is_none() {
                y += margin.take().unwrap_or(0.0);
                // What has no height may still stand here.
                out.starts.push(from);
                out.breaks.push([from, 0.0, y - from]);
            }
            let Some(o) = over else { continue };
            let [before, after] = o.margin;
            y += margin.take().map_or(before, |m| joined(m, before));
            if let Some(g) = self.grid {
                y = g.fits(y, o.size);
            }
            let end = o.at.max(from) + o.size;
            out.starts.push(from);
            out.breaks.push([from, 0.0, y - from]);
            out.trimmed.push([from, end]);
            out.rows.push(rules::Row {
                top: y,
                bottom: y + o.size,
                is_over: true,
                ..rules::Row::default()
            });
            y += o.size;
            margin = Some(after);
            from = end;
        }
        out.end = y;
        out
    }
    /// The same for columns within others. A row of them goes to the next one
    /// around if it has no room any more, and is cut there if it never has.
    fn sets_within(
        &self,
        outer: Outer,
        split: impl Fn(f32, [f32; 2]) -> Vec<f32>,
        fit: impl Fn([f32; 2], Option<f32>) -> f32,
    ) -> Sets {
        let mut out = Sets::default();
        let (mut y, mut from) = (self.top, self.top);
        // How much is left of the row, if anything says how high it is.
        let mut left = match self.grid {
            Some(g) => g.high,
            None => self.end.map_or(f32::INFINITY, |e| e - y),
        };
        let mut follows = false;
        let next_row = |y: f32, left: f32, g: Grid| {
            let y = y + left + g.gap;
            match y + g.high > outer.next(y) + NEAR && !outer.is_first(y) {
                // Something less than a gap may have been left as well.
                true => outer.next(y),
                false if outer.index(y - NEAR) > outer.index(y - g.gap - 2.0 * NEAR) => {
                    outer.next(y - g.gap - 2.0 * NEAR)
                }
                false => y,
            }
        };
        let mut margin: Option<f32> = None;
        for i in 0..=self.overs.len() {
            let over = self.overs.get(i);
            let is_end = over.is_none();
            let to = over.map_or(self.bottom, |o| o.at).max(from);
            if to > from + NEAR || (is_end && out.starts.is_empty()) {
                y += margin.take().unwrap_or(0.0);
                while out.starts.len() < MOST {
                    if let Some(g) = self.grid.filter(|_| left <= NEAR) {
                        y = next_row(y, left, g);
                        (left, follows) = (g.high, true);
                    }
                    let room = outer.next(y) - y;
                    let high = room.min(left).max(1.0);
                    let mut starts = split(high, [from, to]);
                    // Something that is not to be cut waits for more room.
                    let first = starts.get(1).copied().unwrap_or(to) - from;
                    if room < left && first > high + NEAR && !outer.is_first(y) {
                        (y, left) = (y + room, left - room);
                        continue;
                    }
                    let is_open = self.grid.is_some() || room < left - NEAR;
                    let goes_on = is_open && starts.len() > self.count;
                    let mut stop = to;
                    if goes_on {
                        stop = starts[self.count];
                        starts.truncate(self.count);
                    } else if !(self.fills && is_end && self.is_last) {
                        starts = split(fit([from, to], Some(high)).max(1.0), [from, to]);
                    }
                    let [dx, dy] = outer.shift(y);
                    let mut used = 0.0f32;
                    for (c, &s) in starts.iter().enumerate() {
                        let next = starts.get(c + 1).copied().unwrap_or(stop);
                        let edge = s + high;
                        let is_cut = |r: &&[f32; 2]| {
                            next > edge + NEAR && r[0] <= edge + NEAR && (r[1] - next).abs() < NEAR
                        };
                        let cut = self.margins.partition_point(|r| r[1] < next - NEAR);
                        let cut = self.margins.get(cut).filter(is_cut);
                        if cut.is_some() {
                            out.trimmed.push([edge, next]);
                        }
                        used = used.max(cut.map_or(next, |_| edge) - s);
                        out.starts.push(s);
                        out.breaks.push([s, c as f32 * self.step + dx, y - s + dy]);
                    }
                    // A row goes on to its end, whatever is in it.
                    let is_whole = goes_on || (is_end && self.is_last && self.grid.is_some());
                    let long = if is_whole { high } else { used.min(high) };
                    out.high = out.high.max(high.min(used.max(1.0)));
                    out.rows.push(rules::Row {
                        top: y,
                        bottom: y + long,
                        used: starts.len(),
                        follows: std::mem::take(&mut follows),
                        is_over: false,
                    });
                    (y, left) = (y + long, left - long);
                    if !goes_on {
                        break;
                    }
                    from = stop;
                }
                from = to;
            } else if is_end {
                y += margin.take().unwrap_or(0.0);
                let [dx, dy] = outer.shift(y);
                out.starts.push(from);
                out.breaks.push([from, dx, y - from + dy]);
            }
            let Some(o) = over else { continue };
            let [before, after] = o.margin;
            y += margin.take().map_or(before, |m| joined(m, before));
            if let Some(g) = self.grid.filter(|g| o.size > left + NEAR && left < g.high) {
                y = next_row(y, left, g);
                left = g.high;
            }
            let end = o.at.max(from) + o.size;
            out.trimmed.push([from, end]);
            let mut own = Vec::new();
            loop {
                let room = (outer.next(y) - y).max(1.0);
                let next = split(room, [from, end]).get(1).copied();
                if next.unwrap_or(end) - from > room + NEAR && !outer.is_first(y) {
                    y = outer.next(y);
                    continue;
                }
                let next = next.filter(|n| *n < end - NEAR && out.starts.len() < MOST);
                let [dx, dy] = outer.shift(y);
                out.starts.push(from);
                out.breaks.push([from, dx, y - from + dy]);
                own.push([from, dx, y - from + dy]);
                let long = next.unwrap_or(end) - from;
                out.rows.push(rules::Row {
                    top: y,
                    bottom: y + long,
                    is_over: true,
                    ..rules::Row::default()
                });
                left -= long;
                let Some(next) = next else {
                    y += long;
                    break;
                };
                (y, from) = (outer.next(y), next);
            }
            // What reaches out of it goes on beside what comes after it.
            let mut s = own.last().map_or(from, |b: &[f32; 3]| b[0]);
            let mut at = y - (end - s);
            while own.len() < MOST {
                let room = (outer.next(at) - at).max(1.0);
                let next = split(room, [s, o.deep.max(end)]).get(1).copied();
                let Some(next) = next.filter(|n| *n > s) else {
                    break;
                };
                at = outer.next(at);
                let [dx, dy] = outer.shift(at);
                own.push([next, dx, at - next + dy]);
                s = next;
            }
            out.overs.push((o.id, own));
            margin = Some(after);
            from = end;
        }
        out.end = y;
        out
    }
    /// Puts a part of the long column into columns. Returns how far down these
    /// go.
    fn fill(
        &self,
        out: &mut Sets,
        [mut from, to]: [f32; 2],
        mut y: f32,
        is_end: bool,
        split: &impl Fn(f32, [f32; 2]) -> Vec<f32>,
        fit: &impl Fn([f32; 2], Option<f32>) -> f32,
    ) -> f32 {
        let mut follows = false;
        loop {
            let (at, left) = match self.grid {
                Some(g) => {
                    let [at, left] = g.room(y);
                    (at, Some(left))
                }
                None => (y, self.end.map(|e| (e - y).max(0.0))),
            };
            // Something goes to each column, however low these are.
            let room = left.map(|l| l.max(1.0));
            let all = match room {
                Some(h) => split(h, [from, to]),
                None => split((to - from).max(1.0), [from, to]),
            };
            let goes_on = self.grid.is_some()
                && all.len() > self.count
                && out.starts.len() + all.len() < 2 * MOST;
            let (starts, stop, high) = if goes_on {
                let stop = all[self.count];
                (all[..self.count].to_vec(), stop, room.unwrap_or(1.0))
            } else if self.fills && is_end && self.is_last {
                (all, to, room.unwrap_or(to - from))
            } else {
                let high = fit([from, to], room);
                (split(high.max(1.0), [from, to]), to, high)
            };
            // How much is in the fullest column.
            let mut used = 0.0f32;
            for (c, &s) in starts.iter().enumerate() {
                let next = starts.get(c + 1).copied().unwrap_or(stop);
                let edge = s + high;
                let cut = self.margins.partition_point(|r| r[1] < next - NEAR);
                let cut = self.margins.get(cut).filter(|r| {
                    next > edge + NEAR && r[0] <= edge + NEAR && (r[1] - next).abs() < NEAR
                });
                let end = cut.map_or(next, |_| edge);
                if cut.is_some() {
                    out.trimmed.push([edge, next]);
                }
                used = used.max(end - s);
                out.starts.push(s);
                out.breaks.push([s, c as f32 * self.step, at - s]);
            }
            let mut long = used.min(high).min(left.unwrap_or(f32::INFINITY));
            // A row is as high as it is said to be, unless something that goes
            // over all columns comes before its end.
            let is_whole = goes_on || (is_end && self.is_last && self.grid.is_some());
            if is_whole {
                long = left.unwrap_or(long);
            }
            out.high = out.high.max(high.min(used.max(1.0)));
            // Lines go on to the end of a box that says how high it is.
            let end = self
                .end
                .filter(|_| is_end && self.is_last && self.grid.is_none());
            out.rows.push(rules::Row {
                top: at,
                bottom: end.map_or(at + long, |e| e.max(at + long)),
                used: starts.len(),
                follows,
                is_over: false,
            });
            if !goes_on {
                return at + long;
            }
            (from, follows) = (stop, true);
            y = self.grid.map_or(at + long, |g| g.next(at));
        }
    }
}

impl Flow {
    /// What goes over all columns although it stands within a block in one of
    /// them, for as long as nothing holds it there.
    pub(super) fn spanners_in(&self, kids: &[Id], mode: Mode) -> Vec<Id> {
        const DEEP: usize = 100_000;
        let mut out = Vec::new();
        let mut work: Vec<Id> = kids.iter().rev().copied().collect();
        let mut left = DEEP;
        while let (Some(id), Some(next)) = (work.pop(), left.checked_sub(1)) {
            left = next;
            let n = self.node(id);
            if !matches!(n.kind, Kind::Box | Kind::Anonymous) || n.look.is_out() || n.look.floats()
            {
                continue;
            }
            let is_inline = self.is_inline(id);
            if n.look.column_span_all && !is_inline {
                out.push(id);
                continue;
            }
            let is_open = match is_inline {
                true => n.look.display == Display::Inline,
                false => !self.is_closed(id, mode),
            };
            if is_open && !n.look.holds_fixed {
                work.extend(n.kids.iter().rev());
            }
        }
        out
    }
    /// Has some boxes go over all columns until the given ones are laid out.
    /// Returns what did so before.
    pub(super) fn span(
        &mut self,
        ids: Vec<Id>,
        [whole, each]: [f32; 2],
        left: f32,
    ) -> Option<Box<Spanning>> {
        let new = (!ids.is_empty()).then(|| {
            Box::new(Spanning {
                ids,
                whole,
                each,
                left,
            })
        });
        std::mem::replace(&mut self.spanning, new)
    }
    /// Lays out a box that goes over all columns, if it is one. It stands below
    /// all that came before it, and its margins touch nothing that is in a
    /// column: they are counted once the columns are as high as they will be.
    pub(crate) fn goes_over(&mut self, run: &mut Run, id: Id) -> bool {
        let Some(s) = self.spanning.take() else {
            return false;
        };
        if !s.ids.contains(&id) {
            self.spanning = Some(s);
            return false;
        }
        let mut y = run.next_y();
        if let Some(low) = run.floats.bottom() {
            y = y.max(low - run.top);
        }
        let line = std::mem::replace(&mut run.line, s.whole);
        let into = match run.mode.reversed {
            true => s.left + s.each - run.left - line,
            false => run.left - s.left,
        };
        // Floats that end above it do not matter to it.
        (run.y, run.strut, run.lead) = (y, Default::default(), false);
        self.block(run, id);
        run.line = line;
        let block = run.mode.block();
        let p = &mut self.node_mut(id).place;
        p.at[0] -= into;
        p.at[1] = y;
        run.y = y + p.size[block];
        run.strut = Default::default();
        self.spanning = Some(s);
        true
    }
    /// How high all boxes together are that go over the columns from within a
    /// block, and how far down in that the last one ends. The block itself has
    /// not been settled yet.
    pub(crate) fn spanned_in(&self, id: Id, mode: Mode) -> Option<[f32; 2]> {
        let s = self.spanning.as_ref()?;
        let block = mode.block();
        let mut out: Option<[f32; 2]> = None;
        for &k in &s.ids {
            if let Some(y) = self.down_from(id, k, mode) {
                let size = self.node(k).place.size[block];
                let [sum, end] = out.unwrap_or_default();
                out = Some([sum + size, end.max(y + size)]);
            }
        }
        out
    }
    /// How far down a box is in a block around it that has not been settled.
    fn down_from(&self, up: Id, mut id: Id, mode: Mode) -> Option<f32> {
        let block = mode.block();
        let mut y = 0.0;
        for _ in 0..self.nodes.len() {
            let mut around = self.node(id).parent;
            while around != crate::PAGE && self.is_inline(around) {
                around = self.node(around).parent;
            }
            let p = &self.node(id).place;
            if around == up {
                return Some(y + p.at[1]);
            }
            if around == crate::PAGE {
                return None;
            }
            let axes = Axes::in_box(mode, self.node(around).place.size);
            y += axes.in_flow(p.at, p.moved, p.size[block]);
            id = around;
        }
        None
    }
    /// The same for all that go over the columns of a box, in the long column.
    pub(super) fn overs(&self, ids: &[Id], owner: Id, mode: Mode) -> Vec<Over> {
        let one = |&id: &Id| {
            let p = &self.node(id).place;
            let m = mode.sides(p.margin);
            Some(Over {
                at: self.down_from(owner, id, mode)?,
                size: p.size[mode.block()],
                margin: [m.before, m.after],
                id,
                deep: 0.0,
            })
        };
        let mut all: Vec<Over> = ids.iter().filter_map(one).collect();
        all.sort_by(|a, b| a.at.total_cmp(&b.at));
        all
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn columns_within_others_go_on_in_the_next_one_around_once_all_are_full() {
        let outer = Outer {
            first: 60.0,
            high: 100.0,
            step: 200.0,
        };
        let inner = (2, 100.0, f32::INFINITY);
        let second = outer.follow([0.0; 3], inner);
        assert_eq!(second, ([60.0, 100.0, -60.0], 60.0));
        let third = outer.follow(second.0, inner);
        assert_eq!(third, ([120.0, 200.0, -160.0], 60.0));
        assert_eq!(outer.follow(third.0, inner).0, [220.0, 300.0, -260.0]);
        // Those with a height of their own go on beside each other at its end.
        let aside = outer.follow(third.0, (1, 100.0, 90.0));
        assert_eq!(aside, ([150.0, 300.0, -190.0], 30.0));
    }

    /// Everything can be cut everywhere.
    fn split(high: f32, [from, to]: [f32; 2]) -> Vec<f32> {
        let mut out = vec![from];
        while out[out.len() - 1] + high < to - NEAR {
            out.push(out[out.len() - 1] + high);
        }
        out
    }
    fn plan(bottom: f32, overs: &[Over], grid: Option<Grid>) -> Sets {
        let plan = Plan {
            count: 2,
            step: 50.0,
            top: 0.0,
            bottom,
            overs,
            grid,
            outer: None,
            end: None,
            fills: false,
            is_last: true,
            margins: &[],
        };
        plan.sets(split, |[from, to], limit| {
            let half = (to - from) / 2.0;
            limit.map_or(half, |l| half.min(l))
        })
    }

    #[test]
    fn columns_are_as_high_before_and_after_what_goes_over_them() {
        let over = Over {
            at: 40.0,
            size: 10.0,
            margin: [5.0, 0.0],
            ..Over::default()
        };
        let s = plan(110.0, &[over], None);
        assert_eq!(s.starts, [0.0, 20.0, 40.0, 50.0, 80.0]);
        assert_eq!(s.breaks[2], [40.0, 0.0, -15.0]);
        assert_eq!(s.breaks[3], [50.0, 0.0, -15.0]);
        assert_eq!(s.breaks[4], [80.0, 50.0, -45.0]);
        assert_eq!((s.end, s.trimmed), (65.0, vec![[40.0, 50.0]]));
    }
    #[test]
    fn rows_go_on_where_they_were_after_what_goes_over_the_columns() {
        let over = Over {
            at: 50.0,
            size: 10.0,
            margin: [0.0; 2],
            ..Over::default()
        };
        let grid = Grid {
            high: 20.0,
            gap: 10.0,
        };
        let s = plan(130.0, &[over], Some(grid));
        let rows: Vec<_> = s.rows.iter().map(|r| [r.top, r.bottom]).collect();
        assert_eq!(
            rows,
            [
                [0.0, 20.0],
                [30.0, 35.0],
                [35.0, 45.0],
                [45.0, 50.0],
                [60.0, 80.0],
                [90.0, 110.0]
            ]
        );
        assert_eq!(s.end, 110.0);
    }
    #[test]
    fn what_goes_over_the_columns_does_not_begin_where_only_a_part_of_it_fits() {
        let grid = Grid {
            high: 20.0,
            gap: 10.0,
        };
        assert_eq!(grid.fits(10.0, 25.0), 30.0);
        assert_eq!(grid.fits(0.0, 50.0), 0.0);
        assert_eq!(grid.fits(10.0, 10.0), 10.0);
        assert_eq!(grid.fits(25.0, 5.0), 30.0);
    }
}
