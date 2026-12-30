//! Cuts flexible boxes, grids and tables between columns of one height.
//!
//! All columns are thought of as one long strip. A place on it is in the column
//! that comes of dividing by their height, and whatever may not be cut goes on
//! to the start of the next one. What is around it gets longer by as much. So
//! everything that stands side by side is cut at the same places on the strip,
//! however differently it was moved, and putting the columns next to each other
//! is all that is left to do.

use super::seats::{Row, Seat, Seats};
use super::{Axes, Part, Run};
use crate::gaps::moved;
use crate::style::{Display, FlexDirection, Mode, Overflow};
use crate::{Flow, Id, Kind};

/// Places this near to each other are the same.
const NEAR: f32 = 0.01;
/// So many boxes are placed for one set of columns, all attempts together.
const STEPS: u32 = 300_000;
/// Boxes within boxes beyond this are left to the simpler way.
const DEEP: usize = 64;
/// The most columns there may be.
const MANY: f32 = 1000.0;

/// What is taken from the start and the end of every column that a box goes on
/// in, for what is repeated there.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Room {
    before: f32,
    after: f32,
    /// Where the box ends whose edges these are. Nothing is repeated around what
    /// reaches out of it there.
    ends: f32,
}
impl Default for Room {
    fn default() -> Self {
        Room {
            before: 0.0,
            after: 0.0,
            ends: f32::INFINITY,
        }
    }
}
/// Where the columns are cut from the strip.
#[derive(Clone, Copy, Debug)]
struct Columns {
    top: f32,
    high: f32,
    /// How many of the first ones are of another height, and which.
    lead: [f32; 2],
}
impl Columns {
    fn index(self, y: f32) -> f32 {
        let [count, high] = self.lead;
        let down = y - self.top + NEAR;
        match down < count * high {
            true => (down / high).floor().max(0.0),
            false => count + ((down - count * high) / self.high).floor().max(0.0),
        }
    }
    /// Where a column begins.
    fn start(self, index: f32) -> f32 {
        let [count, high] = self.lead;
        self.top + index.min(count) * high + (index - count).max(0.0) * self.high
    }
    /// Where there is room in one, after what is repeated there.
    fn first(self, index: f32, room: Room) -> f32 {
        let at = self.start(index);
        match at < room.ends - NEAR {
            true => at + room.before,
            false => at,
        }
    }
    /// The start of the column that something is in.
    fn begin(self, y: f32, room: Room) -> f32 {
        self.first(self.index(y), room)
    }
    fn end(self, y: f32, room: Room) -> f32 {
        let at = self.start(self.index(y) + 1.0);
        match at < room.ends - NEAR {
            true => at - room.after,
            false => at,
        }
    }
    fn next(self, y: f32, room: Room) -> f32 {
        self.first(self.index(y) + 1.0, room)
    }
    fn is_first(self, y: f32, room: Room) -> bool {
        y <= self.begin(y, room) + NEAR
    }
    /// The nearest place from one on that nothing repeated stands in.
    fn within(self, y: f32, room: Room) -> f32 {
        if room.after > 0.0 && y > self.end(y, room) + NEAR {
            return self.next(y, room);
        }
        // What stands above the first column stays there.
        match y < self.top && room.before <= 0.0 {
            true => y,
            false => y.max(self.begin(y, room)),
        }
    }
    /// How much of the strip something takes that is so long, with what is
    /// repeated on its way. So much of what is repeated below it is its own, and
    /// counted already where it ends.
    fn through(self, at: f32, size: f32, room: Room, own: f32) -> f32 {
        if room.before == 0.0 && room.after == 0.0 {
            return size;
        }
        let (mut y, mut left) = (at, size);
        for _ in 0..MANY as usize {
            let here = (self.end(y, room) - y).max(0.0);
            if left <= here + own + NEAR {
                break;
            }
            left -= here;
            y = self.next(y, room);
        }
        y + left - at
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum What {
    /// It goes to one column with all that is in it.
    Whole,
    Divided,
    Lines,
    /// It is placed by hand, and this is where it would be otherwise.
    Out,
}
/// A box on the strip.
struct Cut {
    id: Id,
    /// The one it is measured from, which comes before it.
    up: Option<usize>,
    at: f32,
    size: f32,
    what: What,
    room: Room,
}
/// A piece of a text or of a box along lines, and how far it is from where it
/// was in its block to where it is on the strip.
struct Moved {
    id: Id,
    piece: usize,
    up: Option<usize>,
    by: f32,
}
/// The head or the foot of a table that is there once more in other columns.
pub(super) struct Again {
    pub table: Id,
    pub group: Id,
    pub at: f32,
    pub copies: Vec<f32>,
}

/// Something that cannot be cut and is higher than a column. It reaches out of
/// it by so much, and what comes next begins in the next one all the same.
#[derive(Clone, Copy)]
struct Over {
    cut: usize,
    column: f32,
    by: f32,
}

/// One of several things that follow each other down the page.
#[derive(Clone, Copy)]
enum Unit {
    Box(Id),
    /// Something on one line.
    Line(usize),
    Row(usize),
}
#[derive(Clone, Copy)]
struct Piece {
    unit: Unit,
    /// Where it is without columns, from the upper edge of the box around it.
    from: f32,
    to: f32,
    before: f32,
    after: f32,
    /// A column has to end before it, or had better not.
    forced: bool,
    avoid: bool,
    floats: bool,
    clears: bool,
    /// What is between it and the one before is not a margin that ends with a
    /// column.
    keeps_gap: bool,
    /// Its margins are its own, and only the gap between them ends with a
    /// column.
    in_lane: bool,
    room: Room,
}
/// Something that stands on a line.
struct Member {
    id: Id,
    /// Which fragment of it, or nothing for a box of its own.
    piece: Option<usize>,
    at: [f32; 2],
}
#[derive(Default)]
struct Kids {
    pieces: Vec<Piece>,
    lines: Vec<Vec<Member>>,
    texts: Vec<Id>,
    /// What is placed by hand, with how many of the pieces come before it if
    /// that is told by the order of the page.
    outs: Vec<(Id, Option<usize>)>,
}
/// Rows of a table have boxes of their own.
struct Rows<'s> {
    seats: &'s Seats,
    boxes: &'s [Id],
    /// Those that are not to be cut.
    whole: &'s [bool],
}
/// An item that goes on into the next rows.
#[derive(Clone, Copy)]
struct Open {
    cut: usize,
    until: usize,
    /// Its end with its margin, before and after it was moved.
    natural: f32,
    end: f32,
    after: f32,
    stretches: bool,
}
struct Placed {
    end: f32,
    /// It had better begin in the next column.
    push: bool,
}
/// How far all that follows each other in a box came.
struct Flowed {
    /// Without columns, from the upper edge of the box. Nothing if it is empty.
    natural: Option<f32>,
    end: f32,
    after: f32,
    floats: Option<[f32; 2]>,
    /// What each piece was moved by at its start and at its end.
    by: Vec<[f32; 2]>,
    /// Space left in columns by forced breaks between grid rows.
    forced_rows: f32,
    /// What there is below that, if that does not come of its own edges.
    rest: Option<f32>,
}
#[derive(Clone, Copy, PartialEq)]
enum Wish {
    Break,
    Stay,
}
#[derive(Clone, Copy)]
struct Mark {
    cuts: usize,
    lines: usize,
    again: usize,
    over: usize,
    rows: usize,
    lanes: usize,
}
#[derive(Clone)]
struct State {
    mark: Mark,
    by: f32,
    last: Option<[f32; 2]>,
    floats: Option<[f32; 2]>,
    open: Vec<Open>,
}

struct Strip<'f> {
    flow: &'f Flow,
    mode: Mode,
    block: usize,
    columns: Columns,
    /// Lines that stay together, as the box with the columns says.
    kept: [u16; 2],
    owner: Id,
    /// The box around ends in this column whatever is in it, and nothing was put
    /// into it so far.
    stays: bool,
    cuts: Vec<Cut>,
    lines: Vec<Moved>,
    again: Vec<Again>,
    over: Vec<Over>,
    /// How far the start and the end of each row was moved, for boxes with lines
    /// in their gaps.
    rows: Vec<(usize, Vec<[f32; 2]>)>,
    /// The same of what is in each lane.
    lanes: Vec<(usize, Vec<moved::Lane>)>,
    /// Boxes that go to the next column so that what comes after the one around
    /// them has something to stay with.
    early: Vec<Id>,
    steps: u32,
    deep: usize,
    /// How far down a break took something that asked for one.
    forced: f32,
    failed: bool,
}

/// How it goes with columns of some height: how far down all comes, and how many
/// columns that makes.
type Attempt<'f> = (Strip<'f>, f32, usize);

fn end_of_last(s: &State) -> f32 {
    s.last.map_or(f32::MIN, |l| l[1])
}

/// What a set of columns is to be made of.
pub(super) struct Strips {
    pub parts: Vec<Part>,
    /// What is repeated around each part where it goes on, and until where.
    pub repeated: Vec<[f32; 3]>,
    pub stirred: Vec<bool>,
    /// For each part the starts of columns in which it is as much higher as
    /// something in it is than the column.
    pub tall: Vec<Vec<[f32; 2]>>,
    pub again: Vec<Again>,
    pub starts: Vec<f32>,
    pub high: f32,
    pub bottom: f32,
}

impl Flow {
    /// The boxes in one, with those made here.
    fn inner(&self, id: Id) -> &[Id] {
        let n = self.node(id);
        match n.look.skips_contents {
            true => &[],
            false => n.boxes.as_ref().unwrap_or(&n.kids),
        }
    }
    /// The rows of a table with those around them and the cells in them, all of
    /// which are measured from the table.
    pub(super) fn within_table(&self, id: Id) -> Vec<Id> {
        let mut out = Vec::new();
        let mut work: Vec<Id> = self.inner(id).iter().rev().copied().collect();
        while let Some(k) = work.pop() {
            let n = self.node(k);
            if n.place.holder == id && !self.is_in_lines(k) {
                out.push(k);
            }
            if n.look.display == Display::Row || n.look.display.is_group() {
                work.extend(self.inner(k).iter().rev());
            }
        }
        out
    }
    /// All that is measured from a block, in the order of the page.
    pub(super) fn within_block(&self, id: Id) -> Vec<Id> {
        let mut out = Vec::new();
        let mut work: Vec<Id> = self.inner(id).iter().rev().copied().collect();
        while let Some(k) = work.pop() {
            let n = self.node(k);
            let is_there = !self.is_in_lines(k) || !n.place.fragments.is_empty();
            if n.look.is_out() || (n.place.holder == id && is_there) {
                out.push(k);
            }
            if self.is_in_lines(k) {
                work.extend(self.inner(k).iter().rev());
            }
        }
        out
    }
    /// Whether there is anything among these that this is for: rows of things
    /// side by side, or edges that are there again in each column.
    pub(super) fn has_rows(&self, ids: &[Id]) -> bool {
        let mut work = ids.to_vec();
        let mut left = 20_000;
        while let Some(id) = work.pop().filter(|_| left > 0) {
            left -= 1;
            let look = &self.node(id).look;
            if look.is_out() || look.columns.is_some() {
                continue;
            }
            match look.display {
                Display::Flex | Display::Grid | Display::Table => return true,
                Display::Block | Display::ListItem | Display::FlowRoot => {
                    let (n, b) = (self.node(id), look.mode.block());
                    let edge = |e: [f32; 4]| look.mode.sides(e).across();
                    let is_open = !look.ignores_contents[b] && !look.skips_contents;
                    if look.clones && is_open && edge(n.place.border) + edge(n.place.padding) > 0.0
                    {
                        return true;
                    }
                    work.extend(self.inner(id));
                }
                _ => {}
            }
        }
        false
    }
    /// Cuts what stands in a set of columns, from `top` to `bottom`. Nothing if
    /// there is no row in it, or something that this cannot do: then it is cut
    /// at the same height for all.
    pub(super) fn strip(
        &mut self,
        run: &Run,
        before: usize,
        [top, bottom]: [f32; 2],
        n: usize,
        limit: Option<f32>,
        fills: bool,
        rest: Option<f32>,
    ) -> Option<Strips> {
        let ids = run.placed.get(before..)?;
        let total = bottom - top;
        let flow: &Flow = self;
        if !total.is_finite() || total <= 0.0 || !flow.has_rows(ids) {
            return None;
        }
        // How far down all goes, with what reaches out of the boxes.
        let axes = Axes::default();
        let block = run.mode.block();
        let reach = |&id: &Id| {
            let p = &flow.node(id).place;
            let is_box = !flow.is_in_lines(id) && !flow.node(id).look.is_out();
            let at = is_box.then(|| axes.in_flow(p.at, p.moved, p.size[block]));
            at.map_or(0.0, |at| at + flow.deepest_in(id, run.mode) - top)
        };
        let deepest = ids.iter().map(reach).fold(total, f32::max);
        // All of it stands in the first column, which has no end where none is
        // told and columns are filled one after the other.
        let fits = match limit {
            Some(h) if fills => deepest <= h + NEAR,
            None if fills => true,
            _ => n < 2,
        };
        if fits && !flow.has_forced_breaks {
            return None;
        }
        let steps = std::cell::Cell::new(STEPS);
        let cut = |high: f32| {
            // Columns in columns are first as high as there is room, and later
            // as these.
            let columns = match rest {
                Some(rest) => Columns {
                    top,
                    high: rest,
                    lead: [n as f32, high],
                },
                None => Columns {
                    top,
                    high,
                    lead: [0.0; 2],
                },
            };
            let mut s = Strip::new(flow, run, columns, steps.get());
            let bottom = s.whole(ids);
            steps.set(s.steps);
            let bottom = bottom.filter(|b| b.is_finite() && (b - top) / high < MANY)?;
            let count = s.count(bottom);
            Some((s, bottom, count))
        };
        let mut keeps_rows = false;
        let whole = limit.or(Some(deepest.max(1.0)));
        let (strip, bottom, count) = match whole.filter(|_| fills) {
            Some(h) => cut(h)?,
            None => {
                // As low as it can be without more columns than there are, or
                // than breaks ask for by themselves.
                let most = limit.map_or(deepest, |h| h.min(deepest)).max(1.0);
                let mut first = cut(most)?;
                let goal = n.max(if limit.is_none() { first.2 } else { 1 });
                if first.2 > goal {
                    match limit {
                        // It does not fit in any case.
                        Some(h) if h > most => cut(h)?,
                        _ => first,
                    }
                } else {
                    let average = total / goal as f32;
                    let mut least = average.max(first.0.tallest()).max(1.0);
                    // A single adjustable break can move to either side of
                    // a group of flex rows. Trying a fraction above the
                    // average instead would split the row we meant to keep.
                    if flow.has_kept_breaks
                        && goal == 2
                        && !fills
                        && limit.is_none()
                        && least == average
                        && first.2 == 1
                        && first.0.forced == top
                    {
                        if let Some(height) = first.0.flex_balance_height(average) {
                            keeps_rows = true;
                            least = height;
                        }
                    }
                    flow.lowest(&cut, first, least.min(most), goal)
                }
            }
        };
        // When every break is discouraged, one column can be intentional.
        if count < 2 && !keeps_rows {
            return None;
        }
        let columns = strip.columns;
        let high = match rest {
            Some(_) => columns.lead[1],
            None => columns.high,
        };
        let tall = strip.reaching();
        let Strip {
            cuts,
            lines,
            again,
            rows,
            lanes,
            ..
        } = strip;
        let mode = run.mode;
        let long = |r: &(usize, Vec<[f32; 2]>)| self.node(cuts[r.0].id).place.size[mode.block()];
        let was: Vec<f32> = rows.iter().map(long).collect();
        let long = |i: usize| self.node(cuts[i].id).place.size[mode.block()];
        let was_long: Vec<f32> = lanes.iter().map(|l| long(l.0)).collect();
        let (parts, repeated, stirred) = self.settle_strip(mode, &cuts, &lines);
        for ((i, by), was) in rows.iter().zip(was) {
            self.move_gaps(mode, &cuts[*i], by, was);
        }
        let is_back = mode.vertical && mode.from_right;
        for ((i, lanes), was) in lanes.iter().zip(was_long) {
            let long = [was, cuts[*i].size];
            let back = if is_back { long } else { [0.0; 2] };
            if let Some(rare) = &mut self.node_mut(cuts[*i].id).rare {
                moved::follow_lanes(&mut rare.gaps, lanes, mode.block(), [back, long]);
            }
        }
        Some(Strips {
            parts,
            repeated,
            stirred,
            tall,
            again,
            starts: (0..count).map(|k| columns.start(k as f32)).collect(),
            high,
            bottom,
        })
    }
    /// The least height at which there are no more than so many columns.
    fn lowest<'f>(
        &'f self,
        cut: &dyn Fn(f32) -> Option<Attempt<'f>>,
        first: Attempt<'f>,
        least: f32,
        goal: usize,
    ) -> Attempt<'f> {
        let mut best = first;
        if let Some(low) = cut(least).filter(|c| c.2 <= goal) {
            return low;
        }
        let (mut low, mut high) = (least, best.0.columns.high);
        for _ in 0..14 {
            if high - low < 0.5 {
                break;
            }
            let mid = (low + high) / 2.0;
            match cut(mid) {
                Some(c) if c.2 <= goal => (best, high) = (c, mid),
                Some(_) => low = mid,
                None => break,
            }
        }
        // The search ends somewhere between two heights. It is mostly a whole
        // number, or else the fullest column says which it is.
        let whole = high.floor();
        if whole > low && whole < high {
            if let Some(c) = cut(whole).filter(|c| c.2 <= goal) {
                best = c;
            }
        }
        let full = best.0.fullest(best.1);
        if full > NEAR && full < best.0.columns.high - NEAR {
            if let Some(c) = cut(full).filter(|c| c.2 <= goal) {
                best = c;
            }
        }
        best
    }
    /// Takes the gaps of a box that lines are drawn in along with its rows.
    /// `was` is how long the box was.
    fn move_gaps(&mut self, mode: Mode, cut: &Cut, by: &[[f32; 2]], was: f32) {
        let Some(rare) = &mut self.node_mut(cut.id).rare else {
            return;
        };
        let Some(seats) = rare.seats.clone().filter(|_| cut.what == What::Divided) else {
            return;
        };
        let row = |(r, by): (&Row, &[f32; 2])| moved::Row {
            was: [r.at, r.at + r.size],
            is: [r.at + by[0], r.at + r.size + by[1]],
        };
        let rows: Vec<moved::Row> = seats.rows.iter().zip(by).map(row).collect();
        let back = (mode.vertical && mode.from_right).then_some([was, cut.size]);
        moved::follow(&mut rare.gaps, &rows, mode.block(), back);
    }
    /// Gives all boxes their places on the strip.
    fn settle_strip(
        &mut self,
        mode: Mode,
        cuts: &[Cut],
        lines: &[Moved],
    ) -> (Vec<Part>, Vec<[f32; 3]>, Vec<bool>) {
        let block = mode.block();
        let is_back = mode.vertical && mode.from_right;
        let old: Vec<f32> = cuts
            .iter()
            .map(|c| self.node(c.id).place.size[block])
            .collect();
        let mut stirred = vec![false; cuts.len()];
        // Direct children stand where lines and blocks say, all others have a
        // place on the page already.
        let around = |up: Option<usize>| match up {
            Some(i) => (cuts[i].at, cuts[i].size, old[i], block, is_back),
            None => (0.0, 0.0, 0.0, 1, false),
        };
        for (i, c) in cuts.iter().enumerate() {
            let (origin, size, _, axis, is_back) = around(c.up);
            let y = c.at - origin;
            let p = &mut self.node_mut(c.id).place;
            match c.what {
                What::Lines => {}
                What::Out => {
                    let y = if is_back { size - y } else { y };
                    stirred[i] = (p.still[axis] - y).abs() > NEAR;
                    p.still[axis] = y;
                }
                What::Whole | What::Divided => {
                    let y = if is_back { size - y - c.size } else { y };
                    let y = match c.up {
                        Some(_) => y + p.moved[axis],
                        None => y,
                    };
                    stirred[i] = (p.at[axis] - y).abs() > NEAR || (old[i] - c.size).abs() > NEAR;
                    p.at[axis] = y;
                    p.size[block] = c.size;
                }
            }
        }
        for l in lines {
            let (origin, size, was, axis, is_back) = around(l.up);
            let by = l.by - origin;
            let by = if is_back { size - was - by } else { by };
            if by == 0.0 {
                continue;
            }
            if let Some(f) = self.node_mut(l.id).place.fragments.get_mut(l.piece) {
                f.at[axis] += by;
                f.base += by;
            }
            if let Some(up) = l.up {
                stirred[up] = true;
            }
        }
        for (i, c) in cuts.iter().enumerate().rev() {
            if let Some(up) = c.up.filter(|_| stirred[i]) {
                stirred[up] = true;
            }
        }
        let part = |c: &Cut| Part {
            id: c.id,
            up: c.up,
            from: c.up.map_or(0.0, |i| cuts[i].at),
            divided: c.what == What::Divided,
            parallel: false,
            passes_breaks: false,
            lined: false,
            kept_lines: false,
            expanded_rows: false,
            seen: f32::INFINITY,
        };
        let parts = cuts.iter().map(part).collect();
        let repeated = cuts
            .iter()
            .map(|c| [-c.room.before, -c.room.after, c.room.ends]);
        (parts, repeated.collect(), stirred)
    }
}

impl<'f> Strip<'f> {
    fn new(flow: &'f Flow, run: &Run, columns: Columns, steps: u32) -> Self {
        Strip {
            flow,
            mode: run.mode,
            block: run.mode.block(),
            columns,
            kept: flow.node(run.owner).look.kept,
            owner: run.owner,
            stays: false,
            cuts: Vec::new(),
            lines: Vec::new(),
            again: Vec::new(),
            over: Vec::new(),
            rows: Vec::new(),
            lanes: Vec::new(),
            early: Vec::new(),
            steps,
            deep: 0,
            forced: columns.top,
            failed: false,
        }
    }
    /// Places all there is and says how far down that goes.
    fn whole(&mut self, ids: &[Id]) -> Option<f32> {
        let kids = self.kids(ids, None, [0; 2], Room::default());
        let top = self.columns.top;
        let flowed = self.sequence(None, 0.0, &kids, None, false)?;
        self.finish(None, 0.0, &kids, &flowed);
        if self.failed {
            return None;
        }
        // The margin below the last thing counts where there is room for it.
        let mut end = flowed.end;
        let mut seen = vec![f32::INFINITY; self.cuts.len()];
        for (i, c) in self.cuts.iter().enumerate() {
            let most = c.up.map_or(f32::INFINITY, |u| seen[u]);
            seen[i] = match self.clips(c.id) {
                true => most.min(c.at + c.size),
                false => most,
            };
            if !matches!(c.what, What::Out | What::Lines) {
                end = end.max((c.at + c.size).min(most));
            }
        }
        let floats = flowed.floats.map_or(end, |f| f[1].max(end));
        Some(floats.max(top))
    }
    fn count(&self, bottom: f32) -> usize {
        let c = self.columns;
        // Whatever ends with a column is in that one.
        let count = match bottom > c.top + 2.0 * NEAR {
            true => c.index(bottom - 2.0 * NEAR) + 1.0,
            false => 1.0,
        };
        // What has no height may stand in a column of its own.
        let last = c.index(self.forced);
        count.max(last + 1.0).clamp(1.0, MANY) as usize
    }
    /// How high the highest thing is that cannot be cut.
    fn tallest(&self) -> f32 {
        let whole = self.cuts.iter().filter(|c| c.what == What::Whole);
        whole.map(|c| c.size).fold(0.0, f32::max)
    }
    /// How far down the fullest column goes.
    fn fullest(&self, bottom: f32) -> f32 {
        let c = self.columns;
        let reach = |y: f32, end: f32| {
            if end > c.end(y, Room::default()) + NEAR {
                return c.high;
            }
            end - c.begin(y, Room::default())
        };
        let boxes = self.cuts.iter().filter(|b| b.size > 0.0);
        let boxes = boxes.filter(|b| matches!(b.what, What::Whole | What::Divided));
        let most = boxes
            .map(|b| reach(b.at, b.at + b.size))
            .fold(0.0, f32::max);
        // Lines are not among the boxes, but the last one ends where all does.
        let last = bottom - c.begin((bottom - 2.0 * NEAR).max(c.top), Room::default());
        let has_lines = self.lines.iter().any(|l| l.up.is_none());
        if has_lines {
            c.high
        } else {
            most.max(last)
        }
    }

    /// Which boxes reach out of which columns with something in them.
    fn reaching(&self) -> Vec<Vec<[f32; 2]>> {
        if self.over.is_empty() {
            return Vec::new();
        }
        let mut out: Vec<Vec<[f32; 2]>> = vec![Vec::new(); self.cuts.len()];
        for o in &self.over {
            let from = self.columns.start(o.column);
            let end = self.columns.start(o.column + 1.0);
            let mut at = Some(o.cut).filter(|&i| i < self.cuts.len());
            let mut by = o.by;
            while let Some(i) = at {
                by = by.min(self.left_of(i, end));
                if by <= NEAR {
                    break;
                }
                match out[i].last_mut() {
                    Some(l) if l[0] == from => l[1] = l[1].max(by),
                    _ => out[i].push([from, by]),
                }
                at = self.cuts[i].up;
            }
        }
        out
    }
    /// How much of a box that cuts off its contents may come below the end of a
    /// column.
    fn left_of(&self, i: usize, end: f32) -> f32 {
        let Cut { id, at, room, .. } = self.cuts[i];
        let n = self.flow.node(id);
        let is_told = !n.look.size[self.block].is_auto() || !n.look.max[self.block].is_auto();
        if !is_told || !self.clips(id) {
            return f32::INFINITY;
        }
        let size = n.place.size[self.block];
        (at + self.columns.through(at, size, room, 0.0) - end).max(0.0)
    }
    /// How much of the height of a box, or of a row, that would be `size` from
    /// `at` on is outside of the columns, by what there is in it since then.
    fn spared(&self, since: usize, at: f32, size: f32) -> f32 {
        let mut all = self.over[since..].to_vec();
        all.sort_by(|a, b| a.column.total_cmp(&b.column));
        let mut sum = 0.0;
        for of_column in all.chunk_by(|a, b| a.column == b.column) {
            let by = of_column.iter().map(|o| o.by).fold(0.0, f32::max);
            // One that ends before the column does is not shorter for that.
            let end = self.columns.start(of_column[0].column + 1.0);
            sum += by.min((at + size - sum - end).max(0.0));
        }
        sum
    }

    fn mark(&self) -> Mark {
        Mark {
            cuts: self.cuts.len(),
            lines: self.lines.len(),
            again: self.again.len(),
            over: self.over.len(),
            rows: self.rows.len(),
            lanes: self.lanes.len(),
        }
    }
    fn back_to(&mut self, m: Mark) {
        self.cuts.truncate(m.cuts);
        self.lines.truncate(m.lines);
        self.again.truncate(m.again);
        self.over.truncate(m.over);
        self.rows.truncate(m.rows);
        self.lanes.truncate(m.lanes);
    }
    fn axes(&self, up: Option<usize>) -> Axes {
        up.map_or_else(Axes::default, |i| {
            Axes::in_box(self.mode, self.flow.node(self.cuts[i].id).place.size)
        })
    }
    /// From where to where a box goes without columns, in the one around it.
    fn local(&self, id: Id, axes: Axes) -> [f32; 2] {
        let p = &self.flow.node(id).place;
        let size = p.size[self.block];
        let at = axes.in_flow(p.at, p.moved, size);
        [at, at + size]
    }
    /// Whether something wants a break at its start or its end, or none, itself
    /// or by what is first or last in it.
    fn wants(&mut self, id: Id, edge: usize, wish: Wish) -> bool {
        self.wants_within(id, edge, wish, DEEP)
    }
    fn wants_within(&mut self, id: Id, edge: usize, wish: Wish, deep: usize) -> bool {
        if deep == 0 || self.steps == 0 {
            return false;
        }
        self.steps -= 1;
        let flow = self.flow;
        let n = flow.node(id);
        let look = &n.look;
        let own = match wish {
            Wish::Break => look.column_breaks,
            Wish::Stay => [look.avoid_column_before, look.avoid_column_after],
        };
        if own[edge] {
            return true;
        }
        if look.columns.is_some()
            || look.mode != self.mode
            || !matches!(n.kind, Kind::Box | Kind::Anonymous)
        {
            return false;
        }
        match look.display {
            Display::Flex | Display::Grid => {
                let Some(seats) = n.rare.as_ref().and_then(|r| r.seats.clone()) else {
                    return false;
                };
                if seats.lanes == 0 {
                    let last = seats.rows.len();
                    let at = |s: &&Seat| if edge == 0 { s.from == 0 } else { s.to == last };
                    let mut all = seats.all.iter().filter(at);
                    return all.any(|s| self.wants_within(s.id, edge, wish, deep - 1));
                }
                let axes = Axes::in_box(self.mode, n.place.size);
                (0..seats.lanes.min(1000)).any(|lane| {
                    let all = seats.all.iter().filter(|s| s.from <= lane && lane < s.to);
                    let end = |s: &&Seat| self.local(s.id, axes)[0];
                    let one = match edge {
                        0 => all.min_by(|a, b| end(a).total_cmp(&end(b))),
                        _ => all.max_by(|a, b| end(a).total_cmp(&end(b))),
                    };
                    one.is_some_and(|s| self.wants_within(s.id, edge, wish, deep - 1))
                })
            }
            Display::Row => {
                let cells = flow.inner(id).iter();
                let cells = cells.filter(|&&c| flow.node(c).look.display == Display::Cell);
                cells
                    .copied()
                    .any(|c| self.wants_within(c, edge, wish, deep - 1))
            }
            Display::Table
            | Display::RowGroup
            | Display::HeadGroup
            | Display::FootGroup
            | Display::Block
            | Display::ListItem
            | Display::FlowRoot
            | Display::Cell
            | Display::Caption => {
                let is_table = look.display == Display::Table;
                let mut kids = flow.inner(id).iter().copied().filter(|&k| {
                    let c = flow.node(k);
                    let is_track = matches!(c.look.display, Display::Column | Display::ColumnGroup);
                    let is_empty = flow.is_in_lines(k) && c.place.fragments.is_empty();
                    let is_aside = c.look.is_out() || c.look.floats() || is_table && is_track;
                    !(is_aside || is_empty)
                });
                let kid = match edge {
                    0 => kids.next(),
                    _ => kids.next_back(),
                };
                kid.is_some_and(|k| {
                    !flow.is_inline(k) && self.wants_within(k, edge, wish, deep - 1)
                })
            }
            _ => false,
        }
    }

    /// Sorts what is in a block into lines and boxes.
    fn kids(&mut self, ids: &[Id], up: Option<usize>, own: [u16; 2], room: Room) -> Kids {
        let flow = self.flow;
        let axes = self.axes(up);
        let mut out = Kids::default();
        let mut run: Vec<Member> = Vec::new();
        for &id in ids {
            let n = flow.node(id);
            if n.look.is_out() {
                let above = (run.is_empty() && !flow.is_in_lines(id)).then_some(out.pieces.len());
                out.outs.push((id, above));
                continue;
            }
            if flow.is_in_lines(id) {
                if n.place.fragments.is_empty() {
                    continue;
                }
                out.texts.push(id);
                let line = flow.around(id, self.block, axes);
                run.extend(n.place.fragments.iter().enumerate().map(|(i, f)| Member {
                    id,
                    piece: Some(i),
                    at: line(f),
                }));
                continue;
            }
            let at = self.local(id, axes);
            if flow.is_inline(id) {
                run.push(Member {
                    id,
                    piece: None,
                    at,
                });
                continue;
            }
            self.lines_of(&mut run, &mut out, own, room);
            let m = self.mode.sides(n.place.margin);
            out.pieces.push(Piece {
                unit: Unit::Box(id),
                from: at[0],
                to: at[1],
                before: m.before.max(0.0),
                after: m.after.max(0.0),
                forced: false,
                avoid: false,
                floats: n.look.floats(),
                clears: n.look.clear.is_any(),
                keeps_gap: false,
                in_lane: false,
                room,
            });
        }
        self.lines_of(&mut run, &mut out, own, room);
        if !out.lines.is_empty() && out.lines.len() < out.pieces.len() {
            // What goes along lines may have blocks in it, and comes before them
            // with all of its lines.
            out.pieces.sort_by(|a, b| a.from.total_cmp(&b.from));
            out.outs.iter_mut().for_each(|o| o.1 = None);
        }
        let mut last: Option<Id> = None;
        for p in &mut out.pieces {
            match p.unit {
                Unit::Box(id) if !p.floats => {
                    let mut either = |wish| {
                        last.is_some_and(|l| self.wants(l, 1, wish)) || self.wants(id, 0, wish)
                    };
                    p.forced = either(Wish::Break);
                    p.avoid = !p.forced && either(Wish::Stay);
                    last = Some(id);
                }
                Unit::Line(_) => {
                    if let Some(l) = last.take() {
                        p.forced = self.wants(l, 1, Wish::Break);
                        p.avoid = !p.forced && self.wants(l, 1, Wish::Stay);
                    }
                }
                _ => {}
            }
        }
        out
    }
    /// Puts together what stands on one line. The first few and the last few
    /// lines of a paragraph stay together.
    fn lines_of(&self, run: &mut Vec<Member>, out: &mut Kids, own: [u16; 2], room: Room) {
        if run.is_empty() {
            return;
        }
        run.sort_by(|a, b| a.at[0].total_cmp(&b.at[0]));
        let first = out.lines.len();
        let mut lines: Vec<([f32; 2], Vec<Member>)> = Vec::new();
        for m in run.drain(..) {
            match lines.last_mut() {
                Some((at, all)) if m.at[0] < at[1] - 0.5 || m.at[0] <= at[0] + NEAR => {
                    at[1] = at[1].max(m.at[1]);
                    all.push(m);
                }
                _ => lines.push((m.at, vec![m])),
            }
        }
        let kept: [usize; 2] = std::array::from_fn(|i| match (own[i], self.kept[i]) {
            (0, 0) => 2,
            (0, n) | (n, _) => usize::from(n),
        });
        let count = lines.len();
        for (i, (at, all)) in lines.into_iter().enumerate() {
            out.lines.push(all);
            out.pieces.push(Piece {
                unit: Unit::Line(first + i),
                from: at[0],
                to: at[1],
                before: 0.0,
                after: 0.0,
                forced: false,
                avoid: i > 0 && (i < kept[0] || count - i < kept[1]),
                floats: false,
                clears: false,
                keeps_gap: false,
                in_lane: false,
                room,
            });
        }
    }

    /// Puts things one after the other, from the upper edge of the box around
    /// them on. Nothing if the first of them is better off in the next column,
    /// and the box can go there with it.
    fn sequence(
        &mut self,
        up: Option<usize>,
        y: f32,
        kids: &Kids,
        rows: Option<&Rows>,
        can_push: bool,
    ) -> Option<Flowed> {
        let c = self.columns;
        let stays = std::mem::take(&mut self.stays);
        let pieces = &kids.pieces;
        let mut states: Vec<State> = Vec::with_capacity(pieces.len());
        let mut places: Vec<f32> = Vec::with_capacity(pieces.len());
        let mut by: Vec<[f32; 2]> = Vec::with_capacity(pieces.len());
        let mut s = State {
            mark: self.mark(),
            by: 0.0,
            last: None,
            floats: None,
            open: Vec::new(),
        };
        let mut pushed: Option<f32> = None;
        let mut n = 0;
        while let Some(p) = pieces.get(n) {
            if self.steps == 0 || self.failed {
                self.failed = true;
                break;
            }
            self.steps -= 1;
            states.truncate(n);
            places.truncate(n);
            by.truncate(n);
            s.mark = self.mark();
            states.push(s.clone());
            let was_pushed = pushed.is_some();
            let natural = y + p.from + s.by;
            let mut at = natural;
            let mut breaks = false;
            match (pushed.take(), s.last) {
                (Some(to), _) => at = to,
                (_, Some([start, end])) if !p.floats => {
                    // Something that ends with its column has filled it. What has
                    // no height may stand at the start of one instead.
                    let is_full = end > start + NEAR && c.is_first(end, p.room);
                    let next = match is_full {
                        true => c.within(end, p.room),
                        false => c.next(end, p.room),
                    };
                    let is_early = matches!(p.unit, Unit::Box(id) if self.early.contains(&id));
                    if is_early && !p.forced {
                        at = next;
                    } else if p.forced {
                        at = next + p.before;
                        self.forced = self.forced.max(at);
                    } else if p.clears {
                        at = s.floats.map_or(at, |f| at.max(f[1]));
                    } else if !p.keeps_gap
                        && at > end + NEAR
                        && (is_full || at > c.end(end, p.room) + NEAR)
                    {
                        // Margins end with the column.
                        at = match (p.in_lane, n.checked_sub(1)) {
                            (true, Some(l)) => next.max(end + pieces[l].after + p.before),
                            _ => next,
                        };
                        breaks = true;
                    } else {
                        breaks = is_full && at >= end - NEAR;
                    }
                }
                (_, None) if p.clears => at = s.floats.map_or(at, |f| at.max(f[1])),
                (_, None) if can_push && !p.floats && !p.in_lane => {
                    // A column that ended in the margin of the first thing would
                    // have nothing of the box but its edge.
                    let start = (at - p.before).max(y);
                    if p.before > NEAR && c.index(at) > c.index(start) {
                        return None;
                    }
                }
                // The first of a lane further on breaks only that.
                (_, None) if p.in_lane && p.forced => {
                    at = c.next(y, p.room) + p.before;
                    self.forced = self.forced.max(at);
                }
                (_, None) if !p.floats && !p.in_lane && p.before > NEAR => {
                    let start = (at - p.before).max(y);
                    if c.index(at) > c.index(start) {
                        at = c.next(start, p.room);
                    }
                }
                _ => {}
            }
            at = c.within(at, p.room);
            self.stays = stays && s.last.is_none() && !p.floats;
            let put = self.place(p, up, at, kids, rows, &mut s.open);
            self.stays = false;
            let push = put.push && !c.is_first(at, p.room);
            if !was_pushed && !p.floats && (push || (breaks && p.avoid)) {
                // The break goes before the last thing that allows one.
                let mut m = n;
                while m > 0 && pieces[m].avoid {
                    m -= 1;
                    while m > 0 && pieces[m].floats {
                        m -= 1;
                    }
                }
                let place = if m == n { at } else { places[m] };
                // Only a column that comes to its end can end earlier.
                let end = s.last.map_or(at, |l| (l[1] - 2.0 * NEAR).max(l[0]));
                let is_near = m == n || c.index(place) == c.index(end);
                let is_first = c.is_first(place, pieces[m].room) || pieces[m].forced && m > 0;
                // Better still, it goes before the last thing in that.
                let inner = match (pieces.get(m), n - m) {
                    (Some(q), 1..) if !pieces[n].floats => match q.unit {
                        Unit::Box(_) => self.break_in(states[m].mark.cuts, end_of_last(&s), p),
                        _ => None,
                    },
                    _ => None,
                };
                if let Some(id) = inner {
                    self.early.push(id);
                    s = states[m].clone();
                    self.back_to(s.mark);
                    n = m;
                    continue;
                }
                // What begins further down than in the first column of the box
                // leaves that where it is.
                let is_here = (n == 0 || is_near) && c.index(y) == c.index(place);
                if m == 0 && can_push && is_here {
                    self.back_to(states[0].mark);
                    return None;
                }
                let m = if m < n && (!is_near || is_first) {
                    n
                } else {
                    m
                };
                if push || m < n {
                    let place = if m == n { at } else { place };
                    s = states[m].clone();
                    self.back_to(s.mark);
                    pushed = Some(c.next(place, pieces[m].room));
                    n = m;
                    continue;
                }
            } else if push {
                s = states[n].clone();
                self.back_to(s.mark);
                pushed = Some(c.next(at, p.room));
                continue;
            }
            places.push(at);
            by.push([at - (y + p.from), put.end - (y + p.to)]);
            if p.floats {
                let f = s.floats.unwrap_or([f32::MIN; 2]);
                s.floats = Some([f[0].max(p.to + p.after), f[1].max(put.end + p.after)]);
            } else {
                s.by = put.end - (y + p.to);
                s.last = Some([at, put.end]);
            }
            n += 1;
        }
        let mut natural = None;
        let mut end = y;
        let mut after = 0.0;
        for (p, by) in pieces.iter().zip(&by).filter(|(p, _)| !p.floats) {
            let here = y + p.to + by[1];
            end = if natural.is_none() {
                here
            } else {
                here.max(end)
            };
            natural = Some(natural.map_or(p.to, |n: f32| n.max(p.to)));
            after = p.after;
        }
        Some(Flowed {
            natural,
            end,
            after,
            floats: s.floats,
            by,
            forced_rows: 0.0,
            rest: None,
        })
    }
    /// The last thing in a block that may go to the next column, together with
    /// what comes after the block.
    fn break_in(&mut self, cut: usize, end: f32, next: &Piece) -> Option<Id> {
        let c = self.columns;
        let size = next.to - next.from;
        let mut around = cut;
        for _ in 0..DEEP {
            if self.early.len() >= DEEP || self.cuts.get(around)?.what != What::Divided {
                return None;
            }
            let own = self.cuts[around].id;
            let look = &self.flow.node(own).look;
            let is_block = matches!(
                look.display,
                Display::Block | Display::ListItem | Display::FlowRoot | Display::Caption
            );
            let is_lane = self.is_lane(own)
                && (self.flow.node(own).rare.as_ref())
                    .and_then(|r| r.seats.as_ref())
                    .is_some_and(|s| s.lanes == 1);
            if !(is_block || is_lane) || look.unbroken {
                return None;
            }
            let mut last: Option<(usize, Id, f32)> = None;
            let mut before: Option<Id> = None;
            for (i, k) in self.cuts.iter().enumerate().skip(around + 1) {
                if k.up != Some(around) || !matches!(k.what, What::Whole | What::Divided) {
                    continue;
                }
                if self.flow.node(k.id).look.floats() {
                    continue;
                }
                before = last.map(|l| l.1);
                last = Some((i, k.id, k.at));
            }
            let (i, id, at) = last?;
            // Only what is in the column that comes to its end can leave it.
            if c.is_first(at, next.room) || c.index(at) != c.index((end - 2.0 * NEAR).max(at)) {
                return None;
            }
            let is_free = before
                .is_some_and(|b| !self.wants(b, 1, Wish::Stay) && !self.wants(id, 0, Wish::Stay));
            let fits = size > c.high || end - at + size <= c.high + NEAR;
            if is_free && fits && !self.early.contains(&id) {
                return Some(id);
            }
            around = i;
        }
        None
    }
    fn place(
        &mut self,
        p: &Piece,
        up: Option<usize>,
        at: f32,
        kids: &Kids,
        rows: Option<&Rows>,
        open: &mut Vec<Open>,
    ) -> Placed {
        match (p.unit, rows) {
            (Unit::Box(id), _) => self.put(id, up, at, p.room),
            (Unit::Line(i), _) => {
                let c = self.columns;
                for m in kids.lines.get(i).into_iter().flatten() {
                    match m.piece {
                        Some(piece) => self.lines.push(Moved {
                            id: m.id,
                            piece,
                            up,
                            by: at - p.from,
                        }),
                        None => {
                            self.put(m.id, up, at + m.at[0] - p.from, p.room);
                        }
                    }
                }
                let end = at + p.to - p.from;
                Placed {
                    end,
                    push: end > c.end(at, p.room) + NEAR && !c.is_first(at, p.room),
                }
            }
            (Unit::Row(r), Some(rows)) => self.row(up, r, at, p.room, rows, open),
            (Unit::Row(_), None) => Placed {
                end: at + p.to - p.from,
                push: false,
            },
        }
    }
    /// Gives texts and what is placed by hand their part in it.
    fn finish(&mut self, up: Option<usize>, y: f32, kids: &Kids, flowed: &Flowed) {
        for &id in &kids.texts {
            self.cuts.push(Cut {
                id,
                up,
                at: y,
                size: 0.0,
                what: What::Lines,
                room: Room::default(),
            });
        }
        let axes = self.axes(up);
        let room = up.map_or(Room::default(), |i| self.cuts[i].room);
        for &(id, count) in &kids.outs {
            let p = &self.flow.node(id).place;
            let still = axes.offset(p.still, 0.0);
            // It would stand after the last thing that begins above it. What
            // comes after it may begin at the same height, and in another column.
            let pieces = kids.pieces.iter().zip(&flowed.by);
            let pieces = pieces.take(count.unwrap_or(usize::MAX));
            let above = pieces.filter(|(p, _)| !p.floats && p.from <= still + NEAR);
            let by = above
                .last()
                .map_or(0.0, |(p, by)| match still < p.to - NEAR {
                    true => by[0],
                    // It stays at the end of a column that is full, unless it is
                    // to be divided as well.
                    false if p.to > p.from + NEAR && !self.is_held_within(id) => {
                        let end = y + still + by[1];
                        let is_end = self.columns.is_first(end, room);
                        by[1] - if is_end { 2.0 * NEAR } else { 0.0 }
                    }
                    false => by[1],
                });
            self.cuts.push(Cut {
                id,
                up,
                at: y + still + by,
                size: 0.0,
                what: What::Out,
                room: Room::default(),
            });
        }
    }

    /// Whether what a box placed by hand is measured from stands in these
    /// columns.
    fn is_held_within(&self, id: Id) -> bool {
        let holder = self.flow.holder(id);
        let mut at = self.flow.node(id).parent;
        for _ in 0..DEEP {
            if at == self.owner || at == crate::PAGE {
                return false;
            }
            if at == holder {
                return true;
            }
            at = self.flow.node(at).parent;
        }
        false
    }
    /// Whether nothing below the end of a box is seen.
    fn clips(&self, id: Id) -> bool {
        let n = self.flow.node(id);
        n.look.overflow[self.block] == Overflow::Clip && !self.flow.is_in_lines(id)
    }
    /// Whether what is in a box may go to more than one column.
    fn divides(&self, id: Id, size: f32) -> bool {
        let n = self.flow.node(id);
        let look = &n.look;
        matches!(n.kind, Kind::Box | Kind::Anonymous)
            && matches!(
                look.display,
                Display::Block
                    | Display::ListItem
                    | Display::Flex
                    | Display::Grid
                    | Display::FlowRoot
                    | Display::Table
                    | Display::Cell
                    | Display::Caption
            )
            && look
                .overflow
                .iter()
                .all(|o| matches!(o, Overflow::Visible | Overflow::Clip))
            && look.mode == self.mode
            && (!look.unbroken || size > self.columns.high + NEAR)
            && !look.ignores_contents[self.block]
    }
    /// Puts a box with its upper edge somewhere, and all that is in it.
    fn put(&mut self, id: Id, up: Option<usize>, at: f32, room: Room) -> Placed {
        let flow = self.flow;
        if self.steps == 0 || self.deep > DEEP {
            self.failed = true;
        }
        if self.failed {
            return Placed {
                end: at,
                push: false,
            };
        }
        self.steps -= 1;
        let stays = std::mem::take(&mut self.stays);
        let c = self.columns;
        let n = flow.node(id);
        let look = &n.look;
        let size = n.place.size[self.block];
        let is_first = c.is_first(at, room);
        let fits = at + size <= c.end(at, room) + NEAR;
        let i = self.cuts.len();
        self.cuts.push(Cut {
            id,
            up,
            at,
            size,
            what: What::Whole,
            room,
        });
        let whole = Placed {
            end: at + size,
            push: !fits && !is_first,
        };
        // The first thing in a box that ends in this column stays with that.
        if !fits && (is_first || stays) && !self.divides(id, size) {
            let end = c.end(at, room);
            self.over.push(Over {
                cut: i,
                column: c.index(at),
                by: at + size - end,
            });
            self.failed |= flow.column_owner(id).is_some();
            return Placed { end, push: false };
        }
        let has_columns = look.columns.is_some();
        if has_columns || flow.column_owner(id).is_some() {
            // Columns in columns go on in a way of their own.
            self.failed |= !fits && is_first;
            return whole;
        }
        if !self.divides(id, size) {
            return whole;
        }
        if look.unbroken && whole.push {
            return whole;
        }
        let border = self.mode.sides(n.place.border);
        if border.before > 0.0 && !is_first && at + border.before > c.end(at, room) + NEAR {
            return Placed {
                end: at + size,
                push: true,
            };
        }
        self.cuts[i].what = What::Divided;
        let mut inner = room;
        if look.clones {
            let padding = self.mode.sides(n.place.padding);
            let more = [border.before + padding.before, border.after + padding.after];
            if room.before + room.after + more[0] + more[1] < c.high * 0.75 {
                inner.before += more[0];
                inner.after += more[1];
                if !look.size[self.block].is_auto() {
                    inner.ends = at + self.long(id, at, room, inner, 0.0);
                }
            }
        }
        let since = self.over.len();
        let forced = self.forced;
        self.deep += 1;
        self.stays = match look.size[self.block].is_auto() {
            true => stays,
            false => fits,
        };
        let flowed = self.content(i, id, at, inner, !is_first);
        self.stays = false;
        self.deep -= 1;
        let Some(flowed) = flowed else {
            return Placed {
                end: at + size,
                push: true,
            };
        };
        let end = self.end_of(i, [room, inner], &flowed, since);
        self.cuts[i].size = end - at;
        if self.clips(id) {
            self.forced = self.forced.min(end - 2.0 * NEAR).max(forced);
        }
        Placed { end, push: false }
    }
    /// Where a box ends whose contents came so far.
    fn end_of(&self, i: usize, [room, inner]: [Room; 2], f: &Flowed, since: usize) -> f32 {
        let c = self.columns;
        let Cut { id, up, at, .. } = self.cuts[i];
        let n = self.flow.node(id);
        let look = &n.look;
        let size = n.place.size[self.block];
        let (border, padding) = (
            self.mode.sides(n.place.border),
            self.mode.sides(n.place.padding),
        );
        let own = border.after + padding.after;
        let repeated = (inner.after - room.after).max(0.0);
        let least = at + self.long(id, at, room, inner, self.spared(since, at, size));
        let is_part = matches!(
            look.display,
            Display::Table | Display::Cell | Display::Caption
        );
        if f.natural.is_none() && f.floats.is_none() {
            return least;
        }
        let mut natural = f.natural.unwrap_or(0.0);
        // The height of an item says nothing if it asks for that of its contents.
        let by_content = up.is_some_and(|u| self.is_lane(self.cuts[u].id))
            && look.tracks.as_ref().is_some_and(|t| t.by_content);
        if !look.size[self.block].is_auto() && !is_part && !by_content {
            // A forced row break leaves space in the previous column. The
            // displaced tracks still belong to this grid, even when it has
            // a definite height. Don't include ordinary overflow or count
            // space that the rows could use below the last track.
            if f.forced_rows > NEAR && !self.clips(id) {
                return (f.end + own).min(least + f.forced_rows).max(least);
            }
            return least;
        }
        let mut end = f.end;
        if let Some([was, is]) = f.floats {
            // Only some boxes go around their floats.
            if was > natural && size >= was + own - 0.5 {
                (natural, end) = (was, end.max(is));
            }
        }
        if let Some(rest) = f.rest {
            return end + rest;
        }
        let below = size - natural - own;
        if below < -0.5 {
            // They reach out of it. In a line of items one below the other it is
            // the size of what is in them that counts between columns.
            let in_lane = up.is_some_and(|u| self.is_lane(self.cuts[u].id));
            let is_cut = at + natural > c.end(at, inner) + NEAR;
            let is_seen = look.overflow[self.block] == Overflow::Visible;
            // One that is told how high to be before others share the rest is
            // no higher for that.
            let around = up.map(|u| &self.flow.node(self.cuts[u].id).look);
            let is_told = around.is_some_and(|l| !l.size[self.block].is_auto())
                && look
                    .tracks
                    .as_ref()
                    .is_some_and(|t| !t.basis.is_auto() && !t.by_content);
            let is_free = look.max[self.block].is_auto() && !is_told;
            return match in_lane && is_cut && is_seen && is_free {
                true => (end + own).max(least),
                false => least,
            };
        }
        let mut out = end + own;
        if below > 0.5 {
            if (below - f.after).abs() < 0.5 {
                // The margin of the last thing in it, which ends with the column.
                let stop = match c.is_first(end, inner) {
                    true => end,
                    false => c.end(end, inner),
                };
                out = (end + below).min(stop) + own;
            } else {
                out = out.max(least);
            }
        }
        if border.after > 0.0 {
            // A border is never cut along its length.
            let from = out - border.after;
            if out > c.end(from, room) + NEAR && !c.is_first(from, room) {
                out = c.next(from, room) + border.after;
            }
        }
        if let Some(max) = self.flow.len(look.max[self.block], None) {
            let edges = match look.border_box {
                true => 0.0,
                false => border.across() + padding.across(),
            };
            out = out.min(at + c.through(at, (max + edges).max(size), inner, repeated));
        }
        out
    }
    /// How much of the strip a box takes that is as high as it is told to be,
    /// but for what is outside of the columns.
    fn long(&self, id: Id, at: f32, room: Room, inner: Room, spared: f32) -> f32 {
        let n = self.flow.node(id);
        let size = (n.place.size[self.block] - spared).max(0.0);
        let repeated = (inner.after - room.after).max(0.0);
        // Edges that are repeated are part of a height that counts edges.
        match n.look.border_box && !n.look.size[self.block].is_auto() {
            true => self.columns.through(at, size, room, 0.0),
            false => self.columns.through(at, size, inner, repeated),
        }
    }
    /// Whether anything in a box may go to another column.
    fn may_move(&self, at: f32, size: f32, room: Room) -> bool {
        self.flow.has_forced_breaks || at + size > self.columns.end(at, room) + NEAR
    }
    fn is_lane(&self, id: Id) -> bool {
        let look = &self.flow.node(id).look;
        look.display.is_flex()
            && look.tracks.as_ref().is_some_and(|t| {
                matches!(
                    t.direction,
                    FlexDirection::Column | FlexDirection::ColumnReverse
                )
            })
    }
    fn content(&mut self, i: usize, id: Id, at: f32, room: Room, can_push: bool) -> Option<Flowed> {
        let flow = self.flow;
        let n = flow.node(id);
        let look = &n.look;
        if look.display == Display::Table {
            return self.table(i, id, at, room, can_push);
        }
        if look.display.is_flex() || look.display.is_grid() {
            let Some(seats) = n.rare.as_ref().and_then(|r| r.seats.clone()) else {
                self.failed = true;
                return None;
            };
            let flowed = match seats.lanes {
                0 => {
                    let rows = Rows {
                        seats: &seats,
                        boxes: &[],
                        whole: &[],
                    };
                    let kids = Kids {
                        pieces: self.rows_of(&seats, room),
                        ..Kids::default()
                    };
                    let mut flowed = self.sequence(Some(i), at, &kids, Some(&rows), can_push)?;
                    if look.display.is_grid() && flow.has_forced_breaks {
                        // Each offset already includes all earlier breaks.
                        // Measure only the extra shift from one row to the
                        // next, after the intervening gap has been removed.
                        flowed.forced_rows = flowed
                            .by
                            .windows(2)
                            .zip(kids.pieces.iter().skip(1))
                            .filter(|(_, row)| row.forced)
                            .map(|(pair, _)| (pair[1][0] - pair[0][1]).max(0.0))
                            .sum();
                    }
                    if look.has_lines {
                        self.rows.push((i, flowed.by.clone()));
                    }
                    flowed
                }
                // The gaps in each lane would have to be found anew.
                _ if look.has_lines
                    && !look.display.is_flex()
                    && self.may_move(at, n.place.size[self.block], room) =>
                {
                    self.failed = true;
                    return None;
                }
                _ => self.lanes(i, at, &seats, room, can_push)?,
            };
            // What is placed by hand stands at the start of its contents.
            let outs = n.kids.iter().copied();
            let kids = Kids {
                outs: outs
                    .filter(|&k| flow.node(k).look.is_out())
                    .map(|k| (k, None))
                    .collect(),
                ..Kids::default()
            };
            self.finish(Some(i), at, &kids, &flowed);
            return Some(flowed);
        }
        let ids = flow.within_block(id);
        let kids = self.kids(&ids, Some(i), look.kept, room);
        let flowed = self.sequence(Some(i), at, &kids, None, can_push)?;
        self.finish(Some(i), at, &kids, &flowed);
        Some(flowed)
    }
    /// For a wrapped flex box filling the set, find the extra room
    /// needed when the natural balance point is a protected row edge.
    fn flex_balance_height(&mut self, half: f32) -> Option<f32> {
        let first = self
            .cuts
            .iter()
            .find(|c| c.up.is_none() && c.what == What::Divided)?;
        let id = first.id;
        if !self.flow.wrapped_rows(id)
            || first.at != self.columns.top
            || (first.size - 2.0 * half).abs() > NEAR
            || !self.flow.node(id).look.size[self.block].is_auto()
        {
            return None;
        }
        let seats = self.flow.node(id).rare.as_ref()?.seats.clone()?;
        let i = seats.rows.partition_point(|r| r.at < half - NEAR);
        if i == 0 || (seats.rows.get(i)?.at - half).abs() > NEAR {
            return None;
        }
        let rows = self.rows_of(&seats, Room::default());
        if !rows[i].avoid
            || rows.iter().any(|r| r.forced || r.to - r.from > half + NEAR)
            || rows.windows(2).any(|r| (r[0].to - r[1].from).abs() > NEAR)
        {
            return None;
        }
        let before = rows[..i].iter().rfind(|r| !r.avoid)?.from;
        let after = rows[i + 1..]
            .iter()
            .find(|r| !r.avoid)
            .map_or(2.0 * half, |r| r.from);
        // If rewinding to the earlier break would itself split the
        // protected row, first make room for that row on a fresh column.
        // Otherwise use the smaller shift to an allowed row boundary.
        let together = rows[i].to - before;
        Some(if before > NEAR && together > half + NEAR {
            together
        } else {
            after.min(2.0 * half - before)
        })
    }

    fn rows_of(&mut self, seats: &Seats, room: Room) -> Vec<Piece> {
        let mut out: Vec<Piece> = Vec::with_capacity(seats.rows.len());
        for (r, row) in seats.rows.iter().enumerate() {
            out.push(Piece {
                unit: Unit::Row(r),
                from: row.at,
                to: row.at + row.size,
                before: 0.0,
                after: 0.0,
                forced: false,
                avoid: false,
                floats: false,
                clears: false,
                keeps_gap: false,
                in_lane: false,
                room,
            });
        }
        for s in &seats.all {
            for (row, edge) in [(s.from, 0), (s.to, 1)] {
                if row == 0 || row >= out.len() {
                    continue;
                }
                let (forced, avoid) = (
                    self.wants(s.id, edge, Wish::Break),
                    self.wants(s.id, edge, Wish::Stay),
                );
                out[row].forced |= forced;
                out[row].avoid |= avoid;
            }
        }
        for p in &mut out {
            p.avoid &= !p.forced;
        }
        out
    }
    /// Puts all that begins in a row. The row goes on as a whole where one of
    /// them would, and gets as high as the highest that ends in it.
    fn row(
        &mut self,
        up: Option<usize>,
        r: usize,
        at: f32,
        room: Room,
        rows: &Rows,
        open: &mut Vec<Open>,
    ) -> Placed {
        let c = self.columns;
        let flow = self.flow;
        let Some(&Row {
            at: start,
            size,
            grows,
        }) = rows.seats.rows.get(r)
        else {
            return Placed {
                end: at,
                push: false,
            };
        };
        let is_first = c.is_first(at, room);
        let push = Placed {
            end: at + size,
            push: true,
        };
        let is_whole = rows.whole.get(r) == Some(&true);
        if is_whole
            && !is_first
            && at + size > c.end(at, room) + NEAR
            && size <= c.high - room.before - room.after + NEAR
        {
            return push;
        }
        let stays = std::mem::take(&mut self.stays);
        let since = self.over.len();
        let axes = self.axes(up);
        let own = rows.boxes.get(r).map(|&id| {
            self.cuts.push(Cut {
                id,
                up,
                at,
                size,
                what: What::Divided,
                room,
            });
            self.cuts.len() - 1
        });
        // An item of a flexible box that begins below the start of its row goes
        // on by itself.
        let is_loose = up.is_some_and(|u| {
            let look = &flow.node(self.cuts[u].id).look;
            look.display.is_flex()
        });
        for s in rows.seats.in_row(r) {
            let [a, b] = self.local(s.id, axes);
            let margin = self.mode.sides(self.flow.node(s.id).place.margin);
            let mark = self.mark();
            let to = c.within(at + a - start, room);
            self.stays = stays;
            let mut put = self.put(s.id, up, to, room);
            if put.push {
                let is_same = c.index(to) == c.index(at) && !(is_loose && to > at + NEAR);
                if !is_first && is_same {
                    return push;
                }
                self.back_to(mark);
                put = self.put(s.id, up, c.next(to, room), room);
            }
            // A margin ends with the column, if there is anything above it.
            let mut end = put.end + margin.after;
            if grows && margin.after > 0.0 && put.end > to + NEAR {
                let stop = match c.is_first(put.end, room) {
                    true => put.end,
                    false => c.end(put.end, room),
                };
                end = end.min(stop.max(put.end));
            }
            // A subgrid can lose a gutter at a column break while it still
            // spans that gutter in the parent. Keep its original contribution
            // to the parent tracks. Stretching its own box back to the track
            // edge would put the discarded gutter below its last row.
            let original = to + (b - a);
            let lost_gap = s.to > s.from + 1
                && put.end < original - NEAR
                && self.columns.index(to) != self.columns.index(original - NEAR)
                && flow.follows_around(s.id)[1];
            if lost_gap {
                end += original - put.end;
            }
            open.push(Open {
                cut: mark.cuts,
                until: s.to,
                natural: b + margin.after,
                end,
                after: margin.after,
                stretches: s.stretches && !lost_gap,
            });
        }
        let floor = start + size;
        let mut end = at + (size - self.spared(since, at, size)).max(0.0);
        let is_closed = |o: &&Open| o.until <= r + 1;
        if grows {
            let is_short = |o: &&Open| o.end < at + o.natural - start - NEAR;
            let mut deepest = open.iter().filter(is_closed);
            let is_deep = |o: &&Open| o.natural > floor - 0.5;
            if deepest.any(|o| is_deep(&o)) {
                let mut deepest = open.iter().filter(is_closed).filter(is_deep);
                if deepest.all(|o| is_short(&o)) {
                    end = open
                        .iter()
                        .filter(is_closed)
                        .map(|o| o.end)
                        .fold(at, f32::max);
                }
            }
            for o in open.iter().filter(is_closed) {
                end = end.max(o.end - (o.natural - floor).max(0.0));
            }
        }
        for o in open.iter().filter(is_closed).filter(|o| o.stretches) {
            if let Some(cut) = self.cuts.get_mut(o.cut) {
                cut.size = cut.size.max(end - o.after - cut.at);
            }
        }
        open.retain(|o| o.until > r + 1);
        if let Some(cut) = own.and_then(|i| self.cuts.get_mut(i)) {
            cut.size = end - at;
        }
        Placed { end, push: false }
    }
    /// Items that follow each other in lanes side by side. Each goes on by
    /// itself.
    fn lanes(
        &mut self,
        i: usize,
        y: f32,
        seats: &Seats,
        room: Room,
        can_push: bool,
    ) -> Option<Flowed> {
        let axes = self.axes(Some(i));
        let mut all: Vec<(Seat, [f32; 2])> = seats
            .all
            .iter()
            .map(|s| (*s, self.local(s.id, axes)))
            .collect();
        all.sort_by(|a, b| a.1[0].total_cmp(&b.1[0]));
        let mut out = Flowed {
            natural: None,
            end: y,
            after: 0.0,
            floats: None,
            by: Vec::new(),
            forced_rows: 0.0,
            rest: None,
        };
        let mut add = |natural: f32, end: f32| {
            out.natural = Some(out.natural.map_or(natural, |n| n.max(natural)));
            out.end = out.end.max(end);
        };
        if all.iter().any(|(s, _)| s.to - s.from > 1) {
            self.wide_lanes(i, y, seats.lanes, &all, room, can_push, &mut add)?;
            return Some(out);
        }
        // Few boxes have more than a handful of lanes with something in them.
        let mut lanes: Vec<Vec<Id>> = vec![Vec::new(); seats.lanes];
        for (s, _) in &all {
            lanes[s.from].push(s.id);
        }
        let mut is_first = true;
        let has_lines = self.flow.node(self.cuts[i].id).look.has_lines;
        let mut moved = Vec::new();
        let stays = std::mem::take(&mut self.stays);
        for ids in lanes.iter().filter(|l| !l.is_empty()) {
            self.stays = stays;
            let mut kids = self.kids(ids, Some(i), [1; 2], room);
            // A break before the first item is one before the box. Further on
            // there is one more if a margin is between the two.
            if let Some(p) = kids.pieces.first_mut() {
                p.forced &= !is_first && p.before > NEAR;
            }
            is_first = false;
            for p in &mut kids.pieces {
                p.clears = false;
                p.in_lane = true;
            }
            let flowed = self.sequence(Some(i), y, &kids, None, can_push)?;
            if has_lines {
                let l = 1 - self.block;
                let across = ids.iter().map(|&id| {
                    let p = &self.flow.node(id).place;
                    [p.at[l], p.at[l] + p.size[l]]
                });
                let far = [f32::INFINITY, f32::NEG_INFINITY];
                let row = |(p, by): (&Piece, &[f32; 2])| moved::Row {
                    was: [p.from, p.to],
                    is: [p.from + by[0], p.to + by[1]],
                };
                moved.push(moved::Lane {
                    across: across.fold(far, |a, b| [a[0].min(b[0]), a[1].max(b[1])]),
                    rows: kids.pieces.iter().zip(&flowed.by).map(row).collect(),
                });
            }
            if let Some(natural) = flowed.natural {
                add(natural + flowed.after, flowed.end + flowed.after);
            }
        }
        if has_lines {
            self.lanes.push((i, moved));
        }
        Some(out)
    }
    /// The same where items go over more than one lane and wait for the last of
    /// those.
    #[allow(clippy::too_many_arguments)]
    fn wide_lanes(
        &mut self,
        i: usize,
        y: f32,
        count: usize,
        all: &[(Seat, [f32; 2])],
        room: Room,
        can_push: bool,
        add: &mut dyn FnMut(f32, f32),
    ) -> Option<()> {
        let c = self.columns;
        // For each lane how far its things were moved, where the last one ends
        // and which that is.
        let mut lanes: Vec<(f32, Option<(f32, Id)>)> = vec![(0.0, None); count];
        for &(s, [from, to]) in all {
            let own = &lanes[s.from..s.to];
            let by = own.iter().map(|l| l.0).fold(f32::MIN, f32::max);
            let above: Vec<(f32, Id)> = own.iter().filter_map(|l| l.1).collect();
            let end = above.iter().map(|l| l.0).reduce(f32::max);
            let mut at = c.within(y + from + by, room);
            if let Some(end) = end {
                let next = match c.is_first(end, room) {
                    true => c.within(end, room),
                    false => c.next(end, room),
                };
                let is_forced = self.wants(s.id, 0, Wish::Break)
                    || above.iter().any(|l| self.wants(l.1, 1, Wish::Break));
                if is_forced || (at > end + NEAR && at > c.end(end, room) + NEAR) {
                    at = next;
                }
            }
            let mark = self.mark();
            let mut put = self.put(s.id, Some(i), at, room);
            if put.push {
                if end.is_none() && can_push {
                    return None;
                }
                self.back_to(mark);
                at = c.next(at, room);
                put = self.put(s.id, Some(i), at, room);
            }
            let after = self.mode.sides(self.flow.node(s.id).place.margin).after;
            add(to + after, put.end + after);
            for l in &mut lanes[s.from..s.to] {
                *l = (put.end - (y + to), Some((put.end, s.id)));
            }
        }
        Some(())
    }

    /// A table: its titles, then its rows, all cells of one as high as that is.
    fn table(&mut self, i: usize, id: Id, y: f32, room: Room, can_push: bool) -> Option<Flowed> {
        let flow = self.flow;
        let c = self.columns;
        let axes = self.axes(Some(i));
        let is_here = |k: Id| flow.node(k).place.holder == id;
        let shows = |k: Id| flow.node(k).look.display;
        let mut titles: Vec<Id> = Vec::new();
        let mut tracks: Vec<Id> = Vec::new();
        let mut outs: Vec<(Id, Option<usize>)> = Vec::new();
        let mut groups: Vec<Id> = Vec::new();
        // Each with the group it is in.
        let mut all: Vec<(Id, Option<usize>, f32)> = Vec::new();
        for &k in flow.inner(id) {
            if flow.node(k).look.is_out() {
                outs.push((k, None));
                continue;
            }
            match shows(k) {
                Display::Caption if is_here(k) => titles.push(k),
                Display::Column if is_here(k) => tracks.push(k),
                Display::ColumnGroup => {
                    let inner = flow.inner(k).iter().copied();
                    let one = std::iter::once(k).chain(inner);
                    tracks.extend(one.filter(|&t| is_here(t) && !flow.is_in_lines(t)));
                }
                Display::Row if is_here(k) => all.push((k, None, self.local(k, axes)[0])),
                d if d.is_group() && is_here(k) => {
                    let g = groups.len();
                    groups.push(k);
                    for &r in flow.inner(k) {
                        if shows(r) == Display::Row && is_here(r) {
                            all.push((r, Some(g), self.local(r, axes)[0]));
                        }
                    }
                }
                _ => {}
            }
        }
        // The head may come later on the page than what it is above.
        all.sort_by(|a, b| a.2.total_cmp(&b.2));
        let mut seats = Seats::default();
        for &(r, ..) in &all {
            let [a, b] = self.local(r, axes);
            seats.rows.push(Row {
                at: a,
                size: b - a,
                grows: true,
            });
        }
        for (n, &(r, group, _)) in all.iter().enumerate() {
            for &k in flow.inner(r) {
                if shows(k) != Display::Cell || !is_here(k) {
                    continue;
                }
                let end = self.local(k, axes)[1];
                let mut to = n + 1;
                while to < all.len() && all[to].1 == group && seats.rows[to].at < end - NEAR {
                    to += 1;
                }
                seats.all.push(Seat {
                    id: k,
                    from: n,
                    to,
                    stretches: true,
                });
            }
        }
        // Heads and feet that are not to be cut are there again in each column,
        // unless they leave little room for the rows.
        let block = self.block;
        let size_of = |g: Id| flow.node(g).place.size[block];
        let again = |shown: Display, row: Option<&(Id, Option<usize>, f32)>| {
            let g = *groups.get(row?.1?)?;
            let look = &flow.node(g).look;
            let size = size_of(g);
            (look.display == shown && look.unbroken && size > 0.0 && size <= c.high / 4.0)
                .then_some(g)
        };
        let head = again(Display::HeadGroup, all.first());
        let foot = again(Display::FootGroup, all.last());
        let group_of = |n: usize| all[n].1.map(|g| groups[g]);
        // Some rows have to be left for them to be around.
        let has_body = (0..all.len()).any(|n| {
            let g = group_of(n);
            g != head && g != foot || g.is_none()
        });
        let (head, foot) = (head.filter(|_| has_body), foot.filter(|_| has_body));
        let space = match seats.rows[..] {
            [a, b, ..] => (b.at - a.at - a.size).max(0.0),
            _ => 0.0,
        };
        let more = |g: Option<Id>| g.map_or(0.0, |g| size_of(g) + space);
        let body = Room {
            before: room.before + more(head),
            after: room.after + more(foot),
            ..room
        };
        let whole: Vec<bool> = all.iter().map(|r| flow.node(r.0).look.unbroken).collect();
        let mut pieces = self.rows_of(&seats, room);
        for n in 0..pieces.len() {
            let g = group_of(n);
            if (g.is_none() || g != head) && (g.is_none() || g != foot) {
                pieces[n].room = body;
            }
            if n == 0 {
                continue;
            }
            let (row, last) = (all[n].0, all[n - 1].0);
            let before = group_of(n - 1);
            let mut wants = [Wish::Break, Wish::Stay].map(|w| {
                self.asks(row, 0, w)
                    || self.asks(last, 1, w)
                    || g != before
                        && (g.is_some_and(|g| self.asks(g, 0, w))
                            || before.is_some_and(|g| self.asks(g, 1, w)))
            });
            // All rows of a group that stays whole hold on to each other, and so
            // does the first row to the head above it.
            let high = c.high - pieces[n].room.before - pieces[n].room.after;
            wants[1] |= g == before
                && g.is_some_and(|g| flow.node(g).look.unbroken && size_of(g) <= high + NEAR);
            wants[1] |= before.is_some() && before == head && g != before;
            pieces[n].forced |= wants[0];
            pieces[n].avoid = (pieces[n].avoid || wants[1]) && !pieces[n].forced;
        }
        let ends =
            |g: Option<Id>, edge: usize, w: Wish, s: &Self| g.is_some_and(|g| s.asks(g, edge, w));
        let mut captions = self.kids(&titles, Some(i), [1; 2], room).pieces;
        captions.sort_by(|a, b| a.from.total_cmp(&b.from));
        // A table without rows may still have a height, and that is no margin.
        for n in 1..captions.len() {
            let (p, q) = (captions[n - 1], captions[n]);
            captions[n].keeps_gap = q.from - p.to > p.after + q.before + NEAR;
        }
        let first = seats.rows.first().map_or(f32::MAX, |r| r.at);
        let above = captions.partition_point(|p| p.from < first);
        let rows_from = above;
        if let (Some(p), Some(q), Some(row)) = (
            captions[..above].last().copied(),
            pieces.first_mut(),
            all.first(),
        ) {
            if let Unit::Box(t) = p.unit {
                let both = [Wish::Break, Wish::Stay].map(|w| {
                    self.wants(t, 1, w) || self.wants(row.0, 0, w) || ends(group_of(0), 0, w, self)
                });
                q.forced = both[0];
                q.avoid = both[1] && !both[0];
            }
            q.keeps_gap = true;
        }
        if let (Some(q), Some(row)) = (captions.get_mut(above), all.last()) {
            if let Unit::Box(t) = q.unit {
                let both = [Wish::Break, Wish::Stay].map(|w| {
                    self.wants(row.0, 1, w)
                        || self.wants(t, 0, w)
                        || ends(group_of(all.len() - 1), 1, w, self)
                });
                q.forced = both[0];
                q.avoid = both[1] && !both[0];
            }
            q.keeps_gap = true;
        }
        let below = captions.split_off(above);
        let kids = Kids {
            pieces: captions.into_iter().chain(pieces).chain(below).collect(),
            ..Kids::default()
        };
        let boxes: Vec<Id> = all.iter().map(|r| r.0).collect();
        let rows = Rows {
            seats: &seats,
            boxes: &boxes,
            whole: &whole,
        };
        let mut flowed = self.sequence(Some(i), y, &kids, Some(&rows), can_push)?;
        if self.failed {
            return None;
        }
        let place = |n: usize| {
            let (p, by) = (kids.pieces[rows_from + n], flowed.by[rows_from + n]);
            [y + p.from + by[0], y + p.to + by[1]]
        };
        for (g, &k) in groups.iter().enumerate() {
            let mut own = (0..all.len()).filter(|&n| all[n].1 == Some(g));
            let Some(from) = own.next() else { continue };
            let [at, end] = [place(from)[0], place(own.last().unwrap_or(from))[1]];
            self.cuts.push(Cut {
                id: k,
                up: Some(i),
                at,
                size: end - at,
                what: What::Divided,
                room: kids.pieces[rows_from + from].room,
            });
        }
        if !all.is_empty() {
            let last = all.len() - 1;
            let [at, end] = [place(0)[0], place(last)[1]];
            for t in tracks {
                self.cuts.push(Cut {
                    id: t,
                    up: Some(i),
                    at,
                    size: end - at,
                    what: What::Divided,
                    room,
                });
            }
            // Copies stand where the first and the last row end their columns.
            let in_body =
                |n: &usize| group_of(*n).is_none_or(|g| Some(g) != head && Some(g) != foot);
            let from = (0..all.len()).find(in_body).unwrap_or(0);
            let to = (0..all.len()).rev().find(in_body).unwrap_or(last);
            let [from, to] = [place(from)[0], place(to)[1] - 2.0 * NEAR].map(|y| c.index(y));
            let column = |k: f32| c.start(k);
            if let Some(g) = head {
                let at = place(0)[0];
                let first = c.index(at) + 1.0;
                let last = c.index(place(last)[1] - 2.0 * NEAR);
                let all = first as usize..=(last.min(MANY) as usize);
                let copies = all.map(|k| column(k as f32) + room.before);
                self.repeat(id, g, at, copies.collect());
            }
            if let Some(g) = foot {
                let own = (0..all.len()).find(|&n| group_of(n) == foot);
                let at = place(own.unwrap_or(last))[0];
                let to = to.min(c.index(at) - 1.0);
                let size = size_of(g);
                if to >= from {
                    let all = from as usize..=(to.min(MANY) as usize);
                    let copies = all.map(|k| column(k as f32 + 1.0) - room.after - size);
                    self.repeat(id, g, at, copies.collect());
                }
            }
        }
        let outs = Kids {
            outs,
            ..Kids::default()
        };
        self.finish(Some(i), y, &outs, &flowed);
        let size = flow.node(id).place.size[block];
        flowed.rest = flowed.natural.map(|n| (size - n).max(0.0));
        Some(flowed)
    }
    fn repeat(&mut self, table: Id, group: Id, at: f32, copies: Vec<f32>) {
        if !copies.is_empty() {
            self.again.push(Again {
                table,
                group,
                at,
                copies,
            });
        }
    }
    /// What the style of one box alone says about a break at one of its ends.
    fn asks(&self, id: Id, edge: usize, wish: Wish) -> bool {
        let look = &self.flow.node(id).look;
        match wish {
            Wish::Break => look.column_breaks[edge],
            Wish::Stay => [look.avoid_column_before, look.avoid_column_after][edge],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const COLUMNS: Columns = Columns {
        top: 0.0,
        high: 100.0,
        lead: [0.0; 2],
    };

    #[test]
    fn what_is_repeated_takes_its_height_from_every_column_on_the_way() {
        let head = Room {
            before: 20.0,
            ..Room::default()
        };
        assert_eq!(COLUMNS.through(20.0, 150.0, Room::default(), 0.0), 150.0);
        assert_eq!(COLUMNS.through(20.0, 150.0, head, 0.0), 170.0);
        assert_eq!(COLUMNS.through(20.0, 80.0, head, 0.0), 80.0);
        // The last piece has an edge of its own where others have it again.
        let edges = Room {
            before: 10.0,
            after: 10.0,
            ..Room::default()
        };
        assert_eq!(COLUMNS.through(0.0, 340.0, edges, 10.0), 400.0);
    }

    #[test]
    fn nothing_begins_where_something_is_repeated() {
        let both = Room {
            before: 20.0,
            after: 10.0,
            ..Room::default()
        };
        assert_eq!(COLUMNS.within(105.0, both), 120.0);
        assert_eq!(COLUMNS.within(195.0, both), 220.0);
        assert_eq!(COLUMNS.within(150.0, both), 150.0);
    }
}
