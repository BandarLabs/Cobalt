//! Moves what was laid out as one long column to where its columns stand, once
//! it is known where each of them ends.

use std::rc::Rc;

use super::pages::{Goes, Pages, COLUMNS};
use super::{Axes, Slice};
use crate::block::Run;
use crate::floats::Floats;
use crate::lines::Stand;
use crate::style::{Mode, Overflow};
use crate::{Ask, Done, Flow, Id, PAGE};

/// What all boxes in a set of columns go by.
struct Spread {
    owner: Id,
    mode: Mode,
    pages: Pages,
    /// Where the set begins in its box, and how far it is from one column to the
    /// next.
    top: f32,
    step: f32,
    height: f32,
    breaks: Rc<[[f32; 3]]>,
    /// How high up the first line is and how far down the last one, in whatever
    /// column.
    lines: [f32; 2],
}
/// The box that others are measured from.
#[derive(Clone, Copy)]
struct Around {
    axes: Axes,
    /// How far down it begins, and in which column.
    from: f32,
    page: usize,
    /// What is in it goes no further than to this one.
    last: usize,
    /// It is not in a box, but in the set itself.
    is_set: bool,
    /// A transformed ancestor needs its origin in each occupied column.
    transformed: bool,
    /// All that is in it stays where it is.
    is_whole: bool,
}

impl Spread {
    fn new(owner: Id, mode: Mode, pages: Pages, [top, step, height]: [f32; 3]) -> Spread {
        let mut s = Spread {
            owner,
            mode,
            pages,
            top,
            step,
            height,
            breaks: Rc::default(),
            lines: [f32::INFINITY, f32::NEG_INFINITY],
        };
        s.breaks = (0..=s.pages.most()).map(|c| s.cut(c)).collect();
        s
    }
    /// Where a column begins in the long one, and how far things in it go from
    /// there.
    fn cut(&self, page: usize) -> [f32; 3] {
        let y = self.pages.start(page);
        [self.top + y, page as f32 * self.step, -y]
    }
    /// How far something goes from the column of what it is in to its own.
    fn delta(&self, axes: Axes, from: usize, to: usize) -> [f32; 2] {
        let block = self.pages.start(from) - self.pages.start(to);
        axes.delta((to as f32 - from as f32) * self.step, block)
    }
    /// The same from where the long column has it.
    fn moved(&self, around: &Around, to: usize) -> [f32; 2] {
        match around.is_set {
            true => around
                .axes
                .delta(to as f32 * self.step, -self.pages.start(to)),
            false => self.delta(around.axes, around.page, to),
        }
    }
    /// The pieces of a box that begins at a height in this column.
    fn slice(&self, from: f32, page: usize, last: usize) -> Slice {
        let start = self.top + from;
        // One that stands above its column still begins in it.
        let is_natural = self.pages.page_of(from) == page;
        let is_cut = last < COLUMNS - 1;
        let breaks = match is_natural && !is_cut {
            true => self.breaks.clone(),
            false => {
                let to = match is_cut {
                    true => last.max(page),
                    false => self.breaks.len().saturating_sub(1).max(page),
                };
                // One that begins at the very end of a column goes no further.
                let to = match self.pages.page_of(from) > page {
                    true => page,
                    false => to,
                };
                let one = |c: usize| {
                    let [y, dx, dy] = self.cut(c);
                    [if c <= page { y.min(start) } else { y }, dx, dy]
                };
                (0..=to).map(one).collect()
            }
        };
        Slice {
            owner: self.owner,
            breaks,
            start,
            mode: self.mode,
            continuation: (!is_cut).then_some([self.step, self.height]),
            around: None,
            trimmed: Rc::default(),
            repeated: [0.0; 3],
            ends: f32::INFINITY,
            fill_lines: false,
            again: Rc::default(),
            tall: Rc::default(),
        }
    }
    fn stands(&mut self, y: f32) {
        // It stands on its lower side, which may be the end of its column.
        let y = y - self.pages.start(self.pages.page_of(y - 1.0));
        self.lines = [self.lines[0].min(y), self.lines[1].max(y)];
    }
}

impl Flow {
    /// Lays out boxes in columns of a height that is known, each filled before
    /// the next. Gives which it filled, or nothing for others, which are left as
    /// they were.
    pub(super) fn fill_columns(
        &mut self,
        run: &mut Run,
        kids: &[Id],
        each: f32,
        gap: f32,
    ) -> Option<Filled> {
        let look = self.node(run.owner).look.clone();
        let is_nested = self
            .node(run.owner)
            .rare
            .as_ref()
            .is_some_and(|r| r.outer_columns.is_some());
        let wraps = look.column_wrap.unwrap_or(look.column_height.is_some());
        if !look.fills || wraps || is_nested || self.pages.is_some() || self.cut {
            return None;
        }
        let top = run.next_y();
        // What goes over all columns above it takes some of the room.
        let left = |h: f32| if top > 0.0 { (h - top).max(1.0) } else { h };
        let remaining = run.base.map(left);
        let most = self.len(look.max[run.mode.block()], None);
        let height = look.column_height.or(remaining).or(most);
        let height = height.filter(|h| *h > 0.0 && h.is_finite())?;
        let before = Stand::of(run);
        let (placed, ends) = (run.placed.len(), run.ends.len());
        let whole = std::mem::replace(&mut run.line, each);
        let mut pages = Pages::new(height, look.kept);
        for _ in 0..AGAIN {
            before.put(run);
            run.placed.truncate(placed);
            run.ends.truncate(ends);
            // Those before it have gone to their own columns.
            *run.floats = Floats::default();
            (run.y, run.strut) = (top, Default::default());
            (run.first, run.last) = (None, None);
            pages.begin(-top, 0.0, 0, COLUMNS - 1);
            self.pages = Some(Box::new(pages));
            self.flow(run, kids);
            pages = match self.pages.take() {
                Some(p) => *p,
                None => break,
            };
            if self.cut {
                // The next time goes on with what is done by then.
                run.line = whole;
                return Some(Filled {
                    top,
                    bottom: top,
                    used: 1,
                });
            }
            if pages.is_unfit() {
                break;
            }
            if pages.has_to_go_back() {
                continue;
            }
            run.line = whole;
            let first = (before.lines(), placed);
            let shape = [top, each + gap, height];
            return Some(self.spread_columns(run, pages, first, shape, remaining));
        }
        run.line = whole;
        before.put(run);
        run.placed.truncate(placed);
        run.ends.truncate(ends);
        *run.floats = Floats::default();
        None
    }
    /// Keeps in mind where there are lines between columns that were filled.
    pub(super) fn keep_filled(&mut self, owner: Id, filled: Filled, step: f32, gap: f32) {
        if filled.used > 1 {
            let long = filled.bottom - filled.top;
            let middle = |c: usize| [c as f32 * step - gap / 2.0, filled.top, long];
            let between = (1..filled.used).map(middle);
            self.node_mut(owner).rare().between.extend(between);
        }
    }
    /// Moves all of it to its columns, and goes on below them.
    fn spread_columns(
        &mut self,
        run: &mut Run,
        pages: Pages,
        (lines, placed): ([Option<f32>; 2], usize),
        shape: [f32; 3],
        room: Option<f32>,
    ) -> Filled {
        let [top, _, height] = shape;
        let mut end = (run.y - top).max(0.0);
        if let Some(y) = run.floats.bottom() {
            end = end.max(y - run.top - top);
        }
        run.floats.take(|_, _, _| 0.0);
        let mut spread = Spread::new(run.owner, run.mode, pages, shape);
        let around = Around {
            axes: Axes::default(),
            from: -top,
            page: 0,
            last: COLUMNS - 1,
            is_set: true,
            transformed: false,
            is_whole: false,
        };
        for y in [run.first, run.last].into_iter().flatten() {
            spread.stands(y - top);
        }
        for i in placed..run.placed.len() {
            self.spread_one(&mut spread, &around, run.placed[i]);
        }
        let has_lines = spread.lines[0].is_finite();
        let [high, low] = spread.lines.map(|y| has_lines.then_some(top + y));
        run.first = lines[0].or(high);
        run.last = low.or(lines[1]);
        let most = spread.pages.most();
        let high = match most {
            0 => end.min(height),
            _ => height,
        };
        // Lines between the last columns reach to the end of the box.
        let long = room.map_or(high, |r| r.max(high));
        run.y = top + high;
        run.strut = Default::default();
        run.lead = false;
        run.mixed = true;
        Filled {
            top,
            bottom: top + long,
            used: most + 1,
        }
    }
    /// Moves one box to its column, and what is in it from there. Says whether
    /// it cannot be kept for another time.
    fn spread_one(&mut self, s: &mut Spread, around: &Around, id: Id) -> bool {
        let block = s.mode.block();
        let axes = around.axes;
        let own_block = axes.mode.block();
        if self.is_in_lines(id) {
            let line = self.around(id, block, axes);
            let mut stirred = false;
            let mut fragments = std::mem::take(&mut self.node_mut(id).place.fragments);
            for f in &mut fragments {
                // Its middle, as its edges are rounded.
                let [a, b] = line(f);
                let page = match around.is_whole {
                    true => around.page,
                    false => s
                        .pages
                        .page_of(around.from + (a + b) / 2.0)
                        .min(around.last),
                };
                if around.is_set {
                    s.stands(around.from + f.base);
                }
                let [x, y] = s.moved(around, page);
                stirred |= x != 0.0 || y != 0.0;
                f.at = [f.at[0] + x, f.at[1] + y];
                f.base += [x, y][own_block];
            }
            self.node_mut(id).place.fragments = fragments;
            return stirred;
        }
        let look = self.node(id).look.clone();
        if look.is_out() {
            let inset = s.mode.sides(look.inset);
            let is_placed = !inset.before.is_auto() || !inset.after.is_auto();
            let holder = self.holder(id);
            let is_direct = holder == self.node(id).place.still_in
                && !around.is_set
                && self.is_split_in(holder, s.owner);
            // It is moved with the column of what holds it later on.
            if is_direct || (is_placed && !around.is_set) || around.is_whole {
                return false;
            }
            let still = self.node(id).place.still;
            let at = around.from + axes.offset(still, 0.0);
            let natural = s.pages.page_of(at);
            let page = match s.pages.moved(id) {
                // One that is divided as well has no room at the end of a column.
                Some(page) if self.is_split_in(holder, s.owner) => page.max(natural),
                Some(page) => page,
                None => natural,
            };
            let page = page.min(around.last);
            let [x, y] = s.moved(around, page);
            let slice = s.slice(at, page, around.last);
            let n = self.node_mut(id);
            n.place.still = [still[0] + x, still[1] + y];
            n.rare().stood_slice = Some(slice);
            return x != 0.0 || y != 0.0;
        }
        let p = &self.node(id).place;
        let size = p.size[block];
        let from = around.from + axes.in_flow(p.at, p.moved, p.size[own_block]);
        let page = match around.is_whole {
            true => around.page,
            false => s.pages.moved(id).unwrap_or_else(|| s.pages.page_of(from)),
        }
        .min(around.last);
        if around.is_set {
            if let Some(Done::InFlow(_, out)) = self.node(id).done() {
                for y in out.stands_on().into_iter().flatten() {
                    s.stands(from + y);
                }
            }
        }
        let goes = self.goes(id, s.mode);
        let is_whole = around.is_whole || goes == Goes::Own;
        // Nothing of a box that hides what reaches out of it is beyond its end.
        let mut last = around.last;
        if goes == Goes::Parts
            && look.overflow[block] == Overflow::Clip
            && !(look.size[block].is_auto() && look.max[block].is_auto())
        {
            last = last.min(s.pages.ends_in(from + size).max(page));
        }
        let is_bare = goes == Goes::Own && self.is_bare(id);
        let is_split = !around.is_whole
            && (goes == Goes::Parts || is_bare)
            && s.pages.ends_in(from + size).min(around.last) > page;
        // What is out of the flow in it may reach into other columns.
        let holds = goes != Goes::Whole && look.holds_absolute() && self.holds_any(id);
        let moved = around.transformed && page != 0 && s.pages.ends_in(from + size) <= page;
        let slice = (is_split || holds || moved).then(|| s.slice(from, page, last));
        let has_slice = slice.is_some();
        let n = self.node_mut(id);
        match slice {
            Some(slice) => n.rare().column_slice = Some(slice),
            None => {
                if let Some(r) = &mut n.rare {
                    r.column_slice = None;
                }
            }
        }
        let mut stirred = has_slice;
        if goes != Goes::Whole && look.columns.is_none() {
            let inner = Around {
                axes: Axes::in_box(s.mode, self.node(id).place.size),
                from,
                page,
                last,
                is_set: false,
                transformed: around.transformed || (has_slice && look.holds_fixed),
                is_whole: is_whole && !is_bare,
            };
            for k in self.held_by(id) {
                stirred |= self.spread_one(s, &inner, k);
            }
        }
        let [x, y] = s.moved(around, page);
        let n = self.node_mut(id);
        n.place.at = [n.place.at[0] + x, n.place.at[1] + y];
        if stirred {
            match n.done.as_deref_mut() {
                Some(Done::InFlow(_, out)) => out.mixed = true,
                _ => n.done = None,
            }
        }
        stirred || x != 0.0 || y != 0.0
    }
    /// Whether a box, which may be the page itself, has pieces in the columns of
    /// a set.
    fn is_split_in(&self, id: Id, owner: Id) -> bool {
        id != PAGE && self.column_owner(id) == Some(owner)
    }
    /// Whether a box out of the flow is placed by this one.
    fn holds_any(&self, id: Id) -> bool {
        let mut work: Vec<Id> = self.node(id).kids.to_vec();
        // Most have few boxes in them. One in a very long text is taken to.
        for _ in 0..MANY {
            let Some(k) = work.pop() else { return false };
            let n = self.node(k);
            if n.look.is_out() && self.holder(k) == id {
                return true;
            }
            work.extend(n.kids.iter().copied());
        }
        true
    }

    // ---- Boxes out of the flow ----

    /// A box that stands where it would in the flow, in one that does not hold
    /// it, goes on in the columns after that.
    pub(crate) fn stand_in_columns(&mut self, id: Id, holder: Id, margin: [f32; 4]) {
        let stood = self.node(id).rare.as_ref();
        let stood = stood.and_then(|r| r.stood_slice.clone());
        let owner = self.column_owner(holder);
        let mode = self.node(id).look.mode;
        let fits = |s: &Slice| {
            owner == Some(s.owner)
                && mode.vertical == s.mode.vertical
                && (!mode.vertical || mode.from_right == s.mode.from_right)
        };
        let slice = stood.filter(fits).map(|s| Slice {
            start: s.start + s.mode.sides(margin).before,
            ..s
        });
        let has_slice = slice.is_some();
        let n = self.node_mut(id);
        if has_slice || n.rare.is_some() {
            n.rare().column_slice = slice;
        }
    }
    /// The columns that a box out of the flow is in, for what is in it.
    pub(super) fn own_columns(&self, id: Id) -> Option<OwnColumns> {
        let slice = self.slice(id)?;
        if self.goes(id, slice.mode) != Goes::Parts || self.is_bare(id) {
            return None;
        }
        let breaks = &slice.breaks;
        let page = slice.first();
        let (top, second) = (breaks.first()?[0], breaks.get(1));
        let [step, height] = match (slice.continuation, second) {
            (Some(c), _) => c,
            (None, Some(b)) => [b[1] - breaks[0][1], breaks[0][2] - b[2]],
            _ => return None,
        };
        // Only for columns side by side that begin at the same height.
        // The box itself can start above them. Keep its negative offset
        // in the first column so its children meet the usual breaks.
        let is_plain = |(i, b): (usize, &[f32; 3])| {
            let is_there = i <= page || (b[0] + b[2] - top).abs() < 0.01;
            is_there && (b[1] - i as f32 * step).abs() < 0.01
        };
        if !(height > 0.0 && height.is_finite())
            || breaks[0][2].abs() > 0.01
            || !breaks.iter().enumerate().all(is_plain)
        {
            return None;
        }
        let longer = |(i, w): (usize, &[[f32; 3]])| {
            let more = w[0][2] - w[1][2] - height;
            (more.abs() > 0.01).then_some((i, more))
        };
        Some(OwnColumns {
            tall: breaks.windows(2).enumerate().filter_map(longer).collect(),
            shape: [top, step, height],
            page,
            last: match slice.continuation {
                Some(_) => COLUMNS - 1,
                None => breaks.len() - 1,
            },
        })
    }
    /// Lays out what is in a box out of the flow by the columns it is in, now
    /// that these are known.
    pub(crate) fn over_columns(&mut self, id: Id, ask: Ask) {
        if self.cut {
            return;
        }
        let Some(own) = self.own_columns(id) else {
            return;
        };
        let Some(mut slice) = self.slice(id).cloned() else {
            return;
        };
        let [top, _, height] = own.shape;
        let from = slice.start - top;
        let (page, last) = (own.page, own.last);
        let kept = self.node(slice.owner).look.kept;
        let block = slice.mode.block();
        let mut pages = Pages::given(height, kept, own.tall);
        for _ in 0..AGAIN {
            pages.begin(from, from, page, last);
            pages.begin_alone();
            self.pages = Some(Box::new(pages));
            self.by_columns(id, ask);
            pages = match self.pages.take() {
                Some(p) => *p,
                None => break,
            };
            if self.cut {
                return;
            }
            if pages.is_unfit() {
                break;
            }
            if pages.has_to_go_back() {
                continue;
            }
            let size = self.node(id).place.size;
            pages.reach(pages.ends_in(from + size[block]).min(last));
            let mut s = Spread::new(slice.owner, slice.mode, pages, own.shape);
            // Those after the first may be further down than was known before.
            let count = slice.breaks.len().max(s.breaks.len());
            let own = |c: usize| match slice.breaks.get(c) {
                Some(b) if c <= page => *b,
                _ => s.cut(c),
            };
            slice.breaks = (0..count).map(own).collect();
            let mode = slice.mode;
            self.node_mut(id).rare().column_slice = Some(slice);
            let holder = self.node(id).place.holder;
            let transformed = self.node(id).look.holds_fixed
                || (holder != crate::PAGE && self.node(holder).look.holds_fixed);
            let inner = Around {
                transformed,
                axes: Axes::in_box(mode, size),
                from,
                page,
                last,
                is_set: false,
                is_whole: false,
            };
            for k in self.held_by(id) {
                self.spread_one(&mut s, &inner, k);
            }
            self.node_mut(id).done = None;
            return;
        }
        // The fallback also needs the outer break map while it lays out
        // nested columns. The last by_columns call cleared it.
        self.node_mut(id).rare().column_slice = Some(slice);
        self.by_itself(id, ask);
        self.positioned_blocks(id);
    }
}
/// The columns that a set has filled, from the corner of what is in its box.
#[derive(Clone, Copy, Debug)]
pub(super) struct Filled {
    pub top: f32,
    /// How far down lines between them go.
    pub bottom: f32,
    /// In how many of them there is something.
    pub used: usize,
}
/// The columns that a box out of the flow goes on in.
pub(super) struct OwnColumns {
    /// Those that are longer or shorter than the others, and by how much.
    tall: Vec<(usize, f32)>,
    /// Where the first begins, how far it is to the next, and how high all are.
    shape: [f32; 3],
    /// Where the box begins, and the last one it may reach.
    page: usize,
    last: usize,
}
/// So often a set is laid out anew before the way of others is taken.
const AGAIN: u32 = 60;
/// So many boxes are looked at for one that is out of the flow.
const MANY: usize = 1000;
