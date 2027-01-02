//! Blocks: one below the other, their margins falling together, around
//! floats.

use crate::clamp;
use crate::floats::Floats;
use crate::style::{
    AlignContent, AlignItems, Clear, Display, Edge, Float, Mode, Overflow, Stands, TextAlign, Which,
};
use crate::tracks::{is_share, Way};
use crate::{Ask, Done, Edges, Flow, Got, Id, Kind, Len, Room, PAGE};

/// How often a box is laid out anew to find where it fits beside floats.
const TRIES: u32 = 12;
/// For how many boxes a grid counts when it is asked how deep all may go.
const GRID: u32 = 12;
const FLEX: u32 = 8;

/// Margins that touch: the largest and the most negative of them.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub(crate) struct Strut {
    plus: f32,
    minus: f32,
    /// The largest that cells of old documents leave out at their ends.
    soft: f32,
}
impl Strut {
    pub fn of(x: f32, is_soft: bool) -> Strut {
        let mut s = Strut::default();
        s.add(x, is_soft);
        s
    }
    pub fn add(&mut self, x: f32, is_soft: bool) {
        match is_soft {
            true => self.soft = self.soft.max(x),
            false => self.plus = self.plus.max(x),
        }
        self.minus = self.minus.min(x);
    }
    pub fn sum(self) -> f32 {
        self.plus.max(self.soft) + self.minus
    }
    /// What is left of it where a box ends.
    fn at_end(self, look: &crate::Look) -> Strut {
        match look.sheds {
            true => Strut { soft: 0.0, ..self },
            false => self,
        }
    }
}

/// Floats that stand where the next block does, for as long as nothing says
/// where that is.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub(crate) struct Near {
    pub sides: Clear,
    /// How much of the first line they take.
    wide: f32,
}

/// A size that says nothing, or is a share of what nobody knows.
pub(crate) fn acts_auto(l: Len, whole: Option<f32>) -> bool {
    l.is_auto() || (whole.is_none() && (crate::tracks::is_share(l) || l == Len::Stretch))
}
/// Sizes that go by the contents alone.
pub(crate) fn is_by_contents(l: Len) -> bool {
    matches!(l, Len::MinContent | Len::MaxContent | Len::FitContent)
}
/// The same across lines, where all that goes by the contents is `auto`.
pub(crate) fn acts_auto_across(l: Len, whole: Option<f32>) -> bool {
    acts_auto(l, whole) || is_by_contents(l)
}
/// Whether a box that has a shape is larger than that where its contents are.
pub(crate) fn grows_past_shape(look: &crate::Look, axis: usize) -> bool {
    look.min[axis].is_auto() && matches!(look.overflow[axis], Overflow::Visible | Overflow::Clip)
}

/// What a block in the flow is told.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct Told {
    /// Of its border box, along lines.
    line: f32,
    /// How long the lines are around it, which shares in its edges are of.
    around: f32,
    /// Where others say how far it goes across lines.
    block: Option<f32>,
    /// What percentages are of, across lines.
    base: Option<f32>,
    /// In documents of old: what they are of for a box within one that does not
    /// say how high it is.
    far: Option<f32>,
    /// The margins above it have been counted, with those of its first block.
    lead: bool,
    /// Floats that come before it and stand where it does, for as long as
    /// nothing says where that is.
    near: Near,
}
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub(crate) struct Out {
    /// Of its border box, across lines.
    pub block: f32,
    /// The margins that go on below it.
    trail: Strut,
    first: Option<f32>,
    last: Option<f32>,
    /// It went around floats or has some that reach out of it, so the same
    /// may not hold elsewhere.
    pub mixed: bool,
    /// How far up what is in it asks for floats, at most 0. Margins can take
    /// it above the box itself.
    high: f32,
    /// Something in it goes below floats, so it has a height although it looks
    /// as if there were nothing in it.
    settled: bool,
    /// Floats in it, if it has no height.
    near: Near,
}

impl Out {
    /// Where its first and its last line stand, from its upper edge.
    pub fn stands_on(&self) -> [Option<f32>; 2] {
        [self.first, self.last]
    }
}

/// What it is that is measured where the boxes in a cell are laid out to find
/// how high that is.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Measures {
    /// Everything as it is by itself.
    All,
    /// Something says how high the cell is, but nobody knows of what that is a
    /// share.
    Told,
    /// The cell will have a height that shares are of.
    Certain,
}
/// The state while boxes are put into one that contains them.
pub(crate) struct Run<'a> {
    pub owner: Id,
    pub mode: Mode,
    /// Room along lines.
    pub line: f32,
    /// Distance between adjacent columns of this run, including their gap.
    pub column_step: f32,
    pub base: Option<f32>,
    pub far: Option<f32>,
    pub floats: &'a mut Floats,
    /// Where the box is among the floats, from their left and their top.
    pub left: f32,
    pub top: f32,
    /// How far down it has come, and the margins that are still open there.
    pub y: f32,
    pub strut: Strut,
    pub lead: bool,
    /// While that is so: the floats that will stand where the first thing does.
    pub near: Near,
    /// The last thing has no height and was moved below floats. Its margins do
    /// not reach out of the box.
    pub cleared: bool,
    pub first: Option<f32>,
    pub last: Option<f32>,
    pub placed: Vec<Id>,
    pub mixed: bool,
    /// The highest place that was asked for floats, at most 0.
    pub high: f32,
    pub ends: Vec<Ended>,
    /// How far down the last line comes.
    pub lined: f32,
    pub measures: Measures,
}
/// How far a line came, and whether there is more than one word on it.
#[derive(Clone, Copy)]
pub(crate) struct Ended {
    pub width: f32,
    pub has_words: bool,
    /// How much room there was for it.
    pub room: f32,
}
impl Run<'_> {
    /// Where the next thing goes.
    pub fn next_y(&self) -> f32 {
        self.y + self.strut.sum()
    }
    /// The side of a float on this screen of lines: left is where lines begin
    /// unless they are reversed.
    pub fn left_of(&self, start: f32, width: f32) -> f32 {
        match self.mode.reversed {
            true => self.left + self.line - start - width,
            false => self.left + start,
        }
    }
    pub fn start_of(&self, left: f32, width: f32) -> f32 {
        match self.mode.reversed {
            true => self.left + self.line - left - width,
            false => left - self.left,
        }
    }
    /// The next height at which a float ends. Beside enormous lengths a sum loses
    /// what is small, and what should go further down would come out where it
    /// was, again and again: then there is none.
    pub fn under_next(&self, y: f32) -> Option<f32> {
        let next = self.floats.next(self.top + y)? - self.top;
        (next > y).then_some(next)
    }
    /// The free room beside floats at a height, from the start of lines.
    pub fn free(&mut self, y: f32, height: f32) -> (f32, f32) {
        let (left, right) = (self.left, self.left + self.line);
        self.high = self.high.min(y);
        if !self.floats.reaches(self.top + y) {
            return (0.0, self.line);
        }
        self.mixed = true;
        let (l, r) = self.floats.free(self.top + y, height, left, right);
        match self.mode.reversed {
            true => (right - r, right - l),
            false => (l - left, r - left),
        }
    }
}

/// What is still to be looked at for the blocks that a box along lines begins
/// with.
struct First {
    work: Vec<Id>,
    /// Whether one of those along lines takes room at its end.
    closes: bool,
}
enum Next {
    Block(Id),
    Line,
    Nothing,
}

/// Whether a block takes no room at all across lines.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Default)]
pub(crate) enum Hollow {
    #[default]
    No,
    /// Only where lines are so short that shares of them are nothing.
    Thin,
    Yes,
}
/// Where margins that touch begin.
#[derive(Clone, Copy)]
struct Above<'a> {
    mode: Mode,
    /// Room along lines.
    line: f32,
    /// How far down among the floats that is.
    top: f32,
    floats: &'a Floats,
}

impl Flow {
    /// Whether nothing reaches out of a box or into it from around: floats and
    /// margins stay where they are.
    pub(crate) fn is_closed(&self, id: Id, around: Mode) -> bool {
        let n = self.node(id);
        let s = &n.look;
        !matches!(s.display, Display::Block | Display::ListItem)
            || matches!(n.kind, Kind::Replaced(_))
            || s.floats()
            || s.is_out()
            || s.overflow.iter().any(|o| o.scrolls())
            || s.columns.is_some()
            || s.clamp.is_some()
            || s.column_span_all
            || s.closed
            || s.ignores_contents != [false; 2]
            || s.skips_contents
            || s.framed
            || s.tracks.as_ref().is_some_and(|t| t.align_content.is_some())
            || s.mode.vertical != around.vertical
            || (s.mode.vertical && s.mode.from_right != around.from_right)
    }
    /// Whether a box goes along lines.
    pub(crate) fn is_inline(&self, id: Id) -> bool {
        let n = self.node(id);
        match n.kind {
            Kind::Text(_) | Kind::Break | Kind::MayBreak => true,
            Kind::Anonymous => false,
            _ => n.look.display.is_inline() && !n.look.is_out() && !n.look.floats(),
        }
    }
    /// Whether a block takes no room at all, so that the margins above and
    /// below it touch.
    fn is_hollow(&mut self, id: Id, around: Mode, line: f32) -> bool {
        match self.hollowness(id, around) {
            Hollow::Yes => return true,
            Hollow::No => return false,
            Hollow::Thin => {}
        }
        let e = self.edges(id, Some(line));
        if around.sides(e.inner()).across() > 0.0 {
            return false;
        }
        let kids = self.flow_boxes(id);
        let own = self.line_size(id, around, line, None, &e).0;
        let line = (own - around.sides(e.inner()).along()).max(0.0);
        self.deeper(1, |flow| {
            kids.iter().all(|&k| {
                let look = &flow.node(k).look;
                let is_beside = look.is_out() || look.floats() || flow.is_inline(k);
                is_beside || flow.is_hollow(k, around, line)
            })
        })
    }
    /// The same as far as it can be told without knowing how long lines are.
    pub(crate) fn hollowness(&mut self, id: Id, around: Mode) -> Hollow {
        let way = [around.vertical, around.from_right];
        if let Some((_, h)) = self.node(id).hollow.filter(|h| h.0 == way) {
            return h;
        }
        let look = self.node(id).look.clone();
        let axis = around.block();
        let nothing =
            |l: Len| matches!(l, Len::Auto | Len::MinContent | Len::FitContent) || l == Len::ZERO;
        // A share of a height that nobody knows is as good as none. Whether that
        // is so may change with the boxes around, so it is asked each time.
        let by_share = is_share(look.size[axis]) || is_share(look.min[axis]);
        let nothing = |l: Len| nothing(l) || is_share(l);
        // Shares of a line without any length are nothing as well.
        let p = around.sides(look.padding);
        let shares = [p.before, p.after].into_iter().any(is_share);
        let empty = |l: Len| l == Len::ZERO || is_share(l);
        let is_open = !self.is_closed(id, around)
            && !(by_share && (self.reaching || self.knows_extent(id, axis)))
            && look.display != Display::ListItem
            && look.ratio.is_none()
            && look.resize.is_none()
            && nothing(look.size[axis])
            && nothing(look.min[axis])
            && around.sides(look.border).across() == 0.0
            && empty(p.before)
            && empty(p.after);
        let hollow = if is_open {
            let kids = self.flow_boxes(id);
            let within = self.deeper(1, |flow| {
                let mut least = Hollow::Yes;
                for &k in kids.iter() {
                    least = least.min(flow.is_nothing(k, around));
                    if least == Hollow::No {
                        break;
                    }
                }
                least
            });
            match shares {
                true => within.min(Hollow::Thin),
                false => within,
            }
        } else {
            Hollow::No
        };
        if !self.cut && !by_share {
            self.node_mut(id).hollow = Some((way, hollow));
        }
        hollow
    }
    /// Whether shares of the size of the box around this one may come to
    /// something. Boxes whose size others may give them count as known.
    fn knows_extent(&self, id: Id, axis: usize) -> bool {
        let mut at = self.node(id).parent;
        for _ in 0..64 {
            let Some(n) = self.nodes.get(at as usize) else {
                return true;
            };
            let look = &n.look;
            if look.display == Display::Inline && !look.is_out() && !look.floats() {
                // Among lines nothing has such a size, whatever its style says.
                at = n.parent;
                continue;
            }
            let is_anonymous = matches!(n.kind, Kind::Anonymous);
            let up = self.nodes.get(n.parent as usize).map(|n| n.look.display);
            let is_given = up.is_none_or(|d| d.is_flex() || d.is_grid());
            if look.is_out() || look.ratio.is_some() || is_given {
                return true;
            }
            let goes_on = match look.display {
                Display::Cell | Display::Row => true,
                Display::HeadGroup | Display::RowGroup | Display::FootGroup => true,
                _ => is_anonymous && look.display == Display::Block,
            };
            match look.size[axis] {
                Len::Auto if goes_on => {}
                Len::Auto | Len::MinContent | Len::MaxContent | Len::FitContent => return false,
                l if crate::tracks::is_share(l) => {}
                _ => return true,
            }
            at = n.parent;
        }
        true
    }
    fn is_nothing(&mut self, id: Id, around: Mode) -> Hollow {
        let look = &self.node(id).look;
        if look.is_out() || look.floats() {
            return Hollow::Yes;
        }
        match self.is_inline(id) {
            true if self.is_blank(id) => Hollow::Yes,
            true => Hollow::No,
            false => self.hollowness(id, around),
        }
    }
    /// Whether something along lines would make no line by itself.
    pub(crate) fn is_blank(&self, id: Id) -> bool {
        let mut work = vec![id];
        while let Some(i) = work.pop() {
            let n = self.node(i);
            match &n.kind {
                Kind::Text(t) => {
                    let s = n.look.space;
                    let white = |b: u8| match b {
                        b' ' | b'\t' | b'\r' => s.collapse,
                        b'\n' => s.collapse && !s.keep_breaks,
                        _ => false,
                    };
                    if !t.bytes().skip(n.taken as usize).all(white) {
                        return false;
                    }
                }
                Kind::MayBreak => {}
                Kind::Box if n.look.display == Display::Inline => {
                    if n.look.is_out() || n.look.floats() {
                        continue;
                    }
                    let e = self.edges(i, None);
                    let s = n.look.mode.sides(e.margin);
                    if e.inner_along(n.look.mode.line()) != 0.0 || s.start != 0.0 || s.end != 0.0 {
                        return false;
                    }
                    work.extend(n.kids.iter());
                }
                _ if n.look.is_out() || n.look.floats() => {}
                _ => return false,
            }
        }
        true
    }
    /// Counts the margins above a block with all those that touch them. Its
    /// own lower margin is not among them, even if there is nothing between.
    /// Something that goes below floats ends them: that the box around it
    /// stands where it does no longer depends on what is in it. Then it says so.
    /// Where the box around it `sheds` margins at its start, soft ones do not
    /// count.
    fn leading(
        &mut self,
        id: Id,
        at: &Above,
        strut: &mut Strut,
        near: &mut Near,
        sheds: bool,
    ) -> bool {
        let (around, line) = (at.mode, at.line);
        let e = self.edges(id, Some(line));
        let m = around.sides(e.margin);
        let soft = self.node(id).look.soft[0];
        if !(sheds && soft) {
            strut.add(m.before, soft);
        }
        let sheds = sheds || self.node(id).look.sheds;
        if self.is_closed(id, around) || around.sides(e.inner()).before > 0.0 {
            return false;
        }
        let kids = self.flow_boxes(id);
        // Shares of the margins within are of how long its own lines are.
        let own = self.line_size(id, around, line, None, &e).0;
        let at = &Above {
            line: (own - around.sides(e.inner()).along()).max(0.0),
            ..*at
        };
        self.deeper(1, |flow| {
            for &k in kids.iter() {
                let look = &flow.node(k).look;
                if look.floats() {
                    flow.add_near(k, near, at.line, around);
                    continue;
                }
                if look.is_out() {
                    continue;
                }
                if flow.is_inline(k) && flow.is_blank(k) {
                    flow.floats_along(k, near, at.line, around);
                    continue;
                }
                // The first blocks may stand in boxes along lines.
                let mut first = First {
                    work: vec![k],
                    closes: false,
                };
                loop {
                    let k = match flow.first_block(&mut first) {
                        Next::Block(k) => k,
                        Next::Line => return false,
                        Next::Nothing => break,
                    };
                    let clear = flow.node(k).look.clear;
                    if clear.meets(near.sides) || flow.is_sent_down(k, near, at.line, around) {
                        return true;
                    }
                    let before = *strut;
                    let ended = flow.leading(k, at, strut, near, sheds);
                    if clear.is_any() {
                        let below = at.floats.below(clear);
                        if below.is_some_and(|b| b > at.top + strut.sum()) {
                            *strut = before;
                            return true;
                        }
                    }
                    if ended {
                        return true;
                    }
                    if !flow.is_hollow(k, around, at.line) {
                        return false;
                    }
                    let e = flow.edges(k, Some(at.line));
                    let soft = flow.node(k).look.soft[1];
                    if !(sheds && soft) {
                        strut.add(around.sides(e.margin).after, soft);
                    }
                }
            }
            false
        })
    }
    /// Adds the floats in something that makes no line.
    fn floats_along(&mut self, id: Id, near: &mut Near, line: f32, mode: Mode) {
        let mut work = vec![id];
        while let Some(i) = work.pop() {
            let n = self.node(i);
            match n.look.floats() {
                true => self.add_near(i, near, line, mode),
                false if n.look.is_out() => {}
                false => work.extend(n.kids.iter()),
            }
        }
    }
    /// The next of the blocks that something begins with, unless there is a line
    /// before it.
    fn first_block(&self, first: &mut First) -> Next {
        while let Some(i) = first.work.pop() {
            let look = &self.node(i).look;
            if look.is_out() || look.floats() {
                continue;
            }
            if !self.is_inline(i) {
                return Next::Block(i);
            }
            if !matches!(self.node(i).kind, Kind::Box) || look.display != Display::Inline {
                match self.is_blank(i) {
                    true => continue,
                    false => return Next::Line,
                }
            }
            // Whether there is anything in it comes out on the way. To ask at
            // each of many boxes in each other would take long.
            let e = self.edges(i, None);
            let s = look.mode.sides(e.margin);
            let inner = look.mode.sides(e.inner());
            if inner.start != 0.0 || s.start != 0.0 {
                return Next::Line;
            }
            first.closes |= inner.end != 0.0 || s.end != 0.0;
            first.work.extend(self.node(i).kids.iter().rev());
        }
        // An edge where one of them ends makes a line too.
        match first.closes {
            true => Next::Line,
            false => Next::Nothing,
        }
    }

    /// Puts boxes into the one around them, one after the other.
    pub(crate) fn flow(&mut self, run: &mut Run, kids: &[Id]) {
        let mut i = 0;
        while i < kids.len() && !self.turns_back() {
            let k = kids[i];
            let look = &self.node(k).look;
            if look.is_out() && !look.was_inline {
                let y = run.next_y();
                self.node_mut(k).place.still = [0.0, y];
                self.stands_in_page(k, y);
                run.placed.push(k);
            } else if look.floats() {
                let y = run.next_y();
                self.float(run, k, y);
            } else if look.is_out() || self.is_inline(k) {
                let goes = |flow: &Flow, k: Id| {
                    let look = &flow.node(k).look;
                    look.is_out() || look.floats() || flow.is_inline(k)
                };
                let mut end = i + 1;
                while end < kids.len() && goes(self, kids[end]) {
                    end += 1;
                }
                self.lines_in_page(run, &kids[i..end]);
                i = end;
                continue;
            } else {
                self.block_in_page(run, k);
            }
            i += 1;
        }
    }

    /// How long the lines of a box may get that go the other way than those
    /// around it. What it is in has no end that way unless it is told, so the
    /// limits of that count, and at last the window does.
    fn across_room(&self, id: Id, axis: usize, base: Option<f32>) -> f32 {
        let view = self.view[axis];
        base.unwrap_or_else(|| {
            let is_passed = |up: Id| {
                let n = self.node(up);
                matches!(n.kind, Kind::Anonymous) || n.look.display == Display::Inline
            };
            let Some(up) = self.above(id).find(|&up| !is_passed(up)) else {
                return view;
            };
            let n = self.node(up);
            let edge = match n.look.border_box {
                true => self.edges(up, None).inner_along(axis),
                false => 0.0,
            };
            let px = |l: Len| self.len(l, None).map(|l| (l - edge).max(0.0));
            let least = px(n.look.min[axis]).unwrap_or(0.0);
            if let Some(size) = px(n.look.size[axis]) {
                let most = px(n.look.max[axis]).unwrap_or(f32::INFINITY);
                return size.min(most).max(least);
            }
            // No less than that box is itself, and never past the window.
            px(n.look.max[axis]).map_or(view, |most| most.max(least).min(view))
        })
    }
    /// Whether the lines in a box go the other way than those around it.
    pub(crate) fn lies_across(&self, id: Id, mode: Mode) -> bool {
        let n = self.node(id);
        n.look.mode.vertical != mode.vertical && !matches!(n.kind, Kind::Replaced(_))
    }
    /// Asks a box for lines that go the other way than those around it, where
    /// `axis` is the way they go: shares of that have to be of something, too.
    pub(crate) fn turn(&mut self, id: Id, axis: usize, e: &Edges, ask: &mut Ask) {
        let room = self.across_room(id, axis, ask.whole[axis]);
        self.turned.insert(id);
        ask.whole[axis] = Some(room);
        ask.room[axis] = Room::Is((room - e.margin_along(axis)).max(0.0));
    }
    /// How long the lines of a box are that go the other way than those around
    /// it, where only its size across them is asked for.
    pub(crate) fn length_across(&mut self, id: Id, axis: usize, whole: Option<f32>) -> f32 {
        let e = self.edges(id, None);
        let mut ask = Ask {
            known: [None; 2],
            room: [Room::Most; 2],
            whole: [None; 2],
            own: true,
            lift: 0.0,
            loose: false,
        };
        ask.whole[axis] = whole;
        self.turn(id, axis, &e, &mut ask);
        self.first_size(id, &ask, axis, &e)
    }

    /// Room for a box along lines, its margins and its place, for a box that
    /// takes a line of its own.
    pub(crate) fn line_size(
        &mut self,
        id: Id,
        mode: Mode,
        line: f32,
        base: Option<f32>,
        e: &Edges,
    ) -> (f32, f32) {
        let axis = mode.line();
        let look = self.node(id).look.clone();
        let m = mode.sides(e.margin);
        let auto = mode.sides(e.auto);
        let room = line - m.along();
        let is_shrunk = look.display.is_table()
            || matches!(self.node(id).kind, Kind::Replaced(_))
            || look.stands == Stands::Middle
            || self.stands_on_border(id);
        let (side, fills) = self.side_of(id);
        // Whether it has been asked as a whole, with all that its style says.
        let mut is_done = false;
        let named = match look.size[axis] {
            // It is told to, whatever it is.
            Len::Auto if fills => Some(room.max(0.0)),
            // Lines that go the other way fill it as far as they come.
            Len::Auto if look.mode.vertical != mode.vertical => {
                let mut whole = [Some(line); 2];
                whole[1 - axis] = base;
                let mut ask = Ask {
                    known: [None; 2],
                    room: [Room::Most; 2],
                    whole,
                    own: true,
                    lift: 0.0,
                    loose: false,
                };
                self.turn(id, 1 - axis, e, &mut ask);
                is_done = true;
                // Placement asks again with a definite width. Keep this
                // measurement too, or every change of axis doubles the work.
                Some(self.size_of(id, ask).size[axis])
            }
            Len::Auto if is_shrunk || side.is_some() => None,
            // One with a height and a ratio is as wide as those say.
            Len::Auto => self
                .shaped(id, axis, base, e)
                .map(|w| self.past_shape(id, axis, w, Some(line), e))
                .or(Some(room.max(0.0))),
            Len::Stretch => Some(room.max(0.0)),
            l => self.named(id, l, axis, Some(line), e),
        };
        let mut size = match named {
            Some(s) => s,
            None if matches!(self.node(id).kind, Kind::Replaced(_)) => {
                let mut whole = [Some(line); 2];
                whole[1 - axis] = base;
                let ask = Ask {
                    known: [None; 2],
                    room: [Room::Is(room.max(0.0)); 2],
                    whole,
                    own: true,
                    lift: 0.0,
                    loose: false,
                };
                is_done = true;
                self.replaced(id, ask).size[axis]
            }
            None => match self.shaped(id, axis, base, e) {
                Some(w) => self.past_shape(id, axis, w, Some(line), e),
                None => {
                    let mut more = self.by_shares(id, axis, e);
                    more += self.by_repeats(id, axis, Some(line), e);
                    let [least, most] = self.wide(id, axis).map(|w| w + more);
                    match look.size[axis] {
                        Len::MinContent => least,
                        Len::MaxContent => most,
                        _ => most.min(room).max(least),
                    }
                }
            },
        };
        if !is_done {
            size = self.resized(id, Which::Own, axis, size, Some(line), e);
        }
        let limits = self.bounds(id, axis, Some(line), e);
        let (least, most) = self.held_by_shape(id, axis, limits, [Some(line), base], e);
        size = size.min(most).max(least);
        if look.display.is_table() && axis == look.mode.line() {
            // It is never narrower than its columns can be.
            size = size.max(self.wide(id, axis)[0]);
        }
        let left = room - size;
        let start = match (auto.start, auto.end) {
            (true, true) if left > 0.0 => left / 2.0,
            (true, false) => left.max(0.0),
            (false, false) if left > 0.0 => match side {
                Some(part) => left * part,
                None => self.pushed(id, mode, left),
            },
            // Out where its line begins, if it is said not to care.
            (false, false) => match (side, &look.tracks) {
                (Some(part), Some(t)) if t.safe.own_unsafe[0] => left * part,
                _ => 0.0,
            },
            _ => 0.0,
        };
        (size, m.start + start)
    }

    /// Where a block stands that is put to one side of its room instead of
    /// filling it, as a share of what is left, and whether it is told to fill
    /// it even if it would not by itself.
    fn side_of(&self, id: Id) -> (Option<f32>, bool) {
        use crate::style::AlignItems as A;
        let n = self.node(id);
        if n.parent == PAGE {
            return (None, false);
        }
        let own = n.look.tracks.as_ref().and_then(|t| t.justify_self);
        let around = &self.node(n.parent).look;
        // What runs along lines has no items.
        let all = match around.display == Display::Inline {
            true => None,
            false => around.tracks.as_ref().and_then(|t| t.justify_items),
        };
        let Some(side) = A::of(own, all) else {
            return (None, false);
        };
        let way = Way::of(around, around.mode.line());
        match way.stance(Some(side), false, Self::turned(&n.look)).side {
            Some(A::Center) => (Some(0.5), false),
            Some(A::Start) => (Some(0.0), false),
            Some(A::End) => (Some(1.0), false),
            Some(A::Stretch) => (None, true),
            _ => (None, false),
        }
    }
    /// How far a block goes to the side since lines around it do.
    fn pushed(&self, id: Id, mode: Mode, left: f32) -> f32 {
        let up = self.node(id).parent;
        if up == crate::PAGE || !self.node(up).look.align_blocks {
            return 0.0;
        }
        match self.node(up).look.align {
            TextAlign::Center => left / 2.0,
            TextAlign::Right if !mode.reversed => left,
            TextAlign::Left if mode.reversed => left,
            _ => 0.0,
        }
    }

    /// What shares of the size of a box across lines are of.
    pub(crate) fn base_for(&self, run: &Run, id: Id) -> Option<f32> {
        let far = || {
            let has_share = crate::tracks::is_share(self.node(id).look.size[run.mode.block()]);
            run.far.filter(|_| has_share)
        };
        run.base.or_else(far)
    }
    /// How far a block goes that fills the room in another one across lines.
    /// Margins that may go out through an edge of that one take nothing away.
    fn filled(&mut self, owner: Id, base: f32, mode: Mode, e: &Edges) -> f32 {
        let is_closed = self.is_closed(owner, mode) || self.node(owner).parent == PAGE;
        let look = &self.node(owner).look;
        let (border, padding) = (mode.sides(look.border), mode.sides(look.padding));
        let goes_out = |b: f32, p: Len| !is_closed && b == 0.0 && p == Len::ZERO;
        let m = mode.sides(e.margin);
        let mut size = base;
        if !goes_out(border.before, padding.before) {
            size -= m.before;
        }
        if !goes_out(border.after, padding.after) {
            size -= m.after;
        }
        size.max(e.inner_along(mode.block()))
    }
    /// A box that scrolls and is a share of the cell it is in asks for no
    /// height while it is still to be found how high that cell is.
    fn scrolls_in_cell(&self, run: &Run, id: Id, e: &Edges) -> Option<f32> {
        let b = run.mode.block();
        let look = &self.node(id).look;
        let goes = match run.measures {
            Measures::All => false,
            // It may come to nothing, unless it says how high it is at least.
            Measures::Told => !look.min[b].is_auto() && look.min[b] != Len::ZERO,
            Measures::Certain => true,
        };
        let scrolls = look.overflow[b] == Overflow::Scroll;
        let is_share = crate::tracks::is_share(look.size[b]) && run.base.is_none();
        (goes && scrolls && is_share).then(|| e.inner_along(b))
    }
    /// The first place no higher than `y` where a box fits beside the floats
    /// that nothing around it reaches into, if it is so `high`. `along` is how
    /// long it would be by itself and where it would begin. Gives where it is
    /// across the lines, how long it is and where it begins.
    fn find_beside(
        &mut self,
        run: &mut Run,
        id: Id,
        mut y: f32,
        high: f32,
        along: [f32; 2],
        e: &Edges,
    ) -> [f32; 3] {
        let axis = run.mode.line();
        let m = run.mode.sides(e.margin);
        let look = self.node(id).look.clone();
        let is_table = look.display.is_table();
        let [size, start] = along;
        let fills = |l: Len| l == Len::Stretch;
        // One whose limit is all the room has that beside the floats as well.
        let all = run.line - m.along() + 0.01;
        let by_limit = fills(look.max[axis]) || (fills(look.min[axis]) && size <= all);
        // One with a shape is as long as its height says.
        let base = self.base_for(run, id);
        let has_shape = self.shaped(id, axis, base, e).is_some();
        let is_auto = (look.size[axis].is_auto() || fills(look.size[axis]) || by_limit)
            && !matches!(self.node(id).kind, Kind::Replaced(_))
            && (by_limit || !has_shape);
        loop {
            let (from, to) = run.free(y, high.max(0.01));
            if from <= 0.0 && to >= run.line {
                return [y, size, start];
            }
            // Its margins may lie under the floats, the box itself may not.
            let begins = match from > 0.0 {
                true => from.max(m.start),
                false => m.start,
            };
            let end = run.line - m.end;
            let ends = if to < run.line { to.min(end) } else { end };
            let room = ends - begins;
            // A word that is too long does not send it down: it reaches out of
            // the box, or is cut off by it.
            let (need, most) = match is_auto {
                true if is_table => {
                    let more = self.by_shares(id, axis, e);
                    let [least, most] = self.wide(id, axis).map(|w| w + more);
                    let (floor, limit) = self.bounds(id, axis, Some(run.line), e);
                    let least = least.min(limit).max(floor).max(least);
                    (least, most.min(limit).max(least))
                }
                true if fills(look.min[axis]) => (e.inner_along(axis).min(size), size),
                true => (self.bounds(id, axis, Some(run.line), e).0.min(size), size),
                false => (size, size),
            };
            let fits = match is_auto {
                true => need <= room + 0.01,
                false => {
                    let is_free = to >= run.line || begins.max(from) + size <= to + 0.01;
                    size <= to - from + 0.01 && is_free
                }
            };
            if let (false, Some(next)) = (fits, run.under_next(y)) {
                y = next;
                continue;
            }
            let size = match is_auto {
                true => most.min(room).max(need).max(0.0),
                false => size,
            };
            let mut start = start.max(begins);
            if to < run.line && start + size > to {
                start = (to - size).max(from);
            }
            return [y, size, start];
        }
    }
    /// Whether a box that nothing reaches into is too long to stand beside the
    /// floats that come before it on the same height. Then it goes below them,
    /// and its margins move neither them nor what is around all of them.
    fn is_sent_down(&mut self, id: Id, near: &Near, line: f32, mode: Mode) -> bool {
        if near.wide <= 0.0 || !self.is_closed(id, mode) {
            return false;
        }
        let e = self.edges_first(id, Some(line));
        let look = self.node(id).look.clone();
        let axis = mode.line();
        let need = match look.size[axis] {
            Len::Auto if look.display.is_table() => {
                self.wide(id, axis)[0] + self.by_shares(id, axis, &e)
            }
            Len::Auto if !matches!(self.node(id).kind, Kind::Replaced(_)) => {
                self.bounds(id, axis, Some(line), &e).0
            }
            _ => self.line_size(id, mode, line, None, &e).0,
        };
        need > 0.0 && need + near.wide > line + 0.01
    }
    /// How much of a line a float takes with its margins.
    fn float_along(&mut self, id: Id, line: f32, mode: Mode) -> f32 {
        let axis = mode.line();
        let e = self.edges_first(id, Some(line));
        let look = self.node(id).look.clone();
        let m = e.margin_along(axis);
        let size = match self.named(id, look.size[axis], axis, Some(line), &e) {
            Some(size) => size,
            None => {
                let more = self.by_shares(id, axis, &e);
                let [least, most] = self.wide(id, axis).map(|w| w + more);
                most.min(line - m).max(least)
            }
        };
        let (least, most) = self.bounds(id, axis, Some(line), &e);
        size.min(most).max(least) + m
    }
    /// Counts a float among those that stand where the next block does.
    pub(crate) fn add_near(&mut self, id: Id, near: &mut Near, line: f32, mode: Mode) {
        near.sides.add(self.node(id).look.float);
        // Those that go below others do not stand on the first line.
        if self.node(id).look.clear.is_any() && near.wide > 0.0 {
            return;
        }
        let wide = self.float_along(id, line, mode);
        if near.wide <= 0.0 || near.wide + wide <= line + 0.01 {
            near.wide += wide.max(0.0);
        }
    }
    /// Limits of a block across lines, of which one that is all the room there
    /// is means as much as a block that fills it would take.
    fn filled_limits(
        &mut self,
        id: Id,
        (owner, base): (Id, Option<f32>),
        mode: Mode,
        e: &Edges,
    ) -> (f32, f32) {
        let b = mode.block();
        let (mut least, mut most) = self.bounds(id, b, base, e);
        let look = &self.node(id).look;
        let fills = [look.min[b], look.max[b]].map(|l| l == Len::Stretch);
        let (Some(whole), true) = (base, owner != PAGE && fills != [false; 2]) else {
            return (least, most);
        };
        let all = self.filled(owner, whole, mode, e);
        if fills[1] {
            most = self.resized(id, Which::Most, b, all, base, e);
        }
        if fills[0] {
            least = self.resized(id, Which::Least, b, all, base, e);
        }
        (least, most.max(least))
    }
    /// Puts one block below what is there.
    pub(crate) fn block(&mut self, run: &mut Run, id: Id) {
        if self.node(id).look.column_span_all && self.goes_over(run, id) {
            return;
        }
        let mode = run.mode;
        let (l, b) = (mode.line(), mode.block());
        let e = self.edges_first(id, Some(run.line));
        let m = mode.sides(e.margin);
        let look = self.node(id).look.clone();
        let hollow = self.is_hollow(id, mode, run.line);
        let mut strut = run.strut;
        let mut y = run.y;
        // One that goes below floats which stand where it would have to is
        // not moved by its margins.
        let near = run.near;
        let is_moved = run.lead
            && (look.clear.meets(near.sides) || self.is_sent_down(id, &near, run.line, mode));
        if is_moved {
            run.lead = false;
        }
        let above = Above {
            mode,
            line: run.line,
            top: run.top + run.y,
            floats: &*run.floats,
        };
        // Nothing but empty boxes came before it.
        let is_first = run.y == 0.0 && run.first.is_none();
        let sheds = is_first && self.node(run.owner).look.sheds;
        let soft = look.soft[1];
        let mut is_cleared = false;
        if !run.lead && !is_moved {
            let ended = self.leading(id, &above, &mut strut, &mut Near::default(), sheds);
            y += strut.sum();
            if hollow && !ended && !(sheds && soft) {
                strut.add(m.after, soft);
            }
        }
        if look.clear.is_any() {
            let clear = match mode.reversed && mode.vertical {
                false => look.clear,
                true => Clear {
                    left: look.clear.right,
                    right: look.clear.left,
                },
            };
            if let Some(below) = run.floats.below(clear) {
                run.mixed = true;
                let below = below - run.top;
                if below > y || is_moved {
                    is_cleared = true;
                    strut = Strut::default();
                    if hollow {
                        self.leading(id, &above, &mut strut, &mut Near::default(), sheds);
                    }
                    y = below.max(y);
                    run.y = y;
                    run.strut = Strut::default();
                    run.lead = false;
                    if hollow {
                        // It stands there with its lower edge as well, and what
                        // follows is as far from it as the margins say.
                        run.y -= strut.sum();
                        strut.add(m.after, soft);
                        run.cleared = true;
                    }
                }
            }
        }
        match hollow {
            true => self.hollow_in_page(y),
            false => y = self.start_in_page(run, id, y, is_cleared),
        }
        let base = self.base_for(run, id);
        let (mut size, mut start) = self.line_size(id, mode, run.line, base, &e);
        let filled = match (look.size[b], run.base) {
            (Len::Stretch, Some(base)) => {
                let all = self.filled(run.owner, base, mode, &e);
                Some(self.resized(id, Which::Own, b, all, run.base, &e))
            }
            _ => None,
        };
        let display = look.display;
        let mut out = if self.is_closed(id, mode) {
            // It stands beside floats and not around them.
            run.high = run.high.min(y);
            let is_beside = run.floats.reaches(run.top + y);
            let along = [size, start];
            let wanted = y;
            if is_beside {
                run.mixed = true;
                [y, size, start] = self.find_beside(run, id, y, 0.0, along, &e);
            }
            // How far it got in its column, as it may be laid out more than once.
            let here = self.page_here();
            y = self.lower_in_page(id, y);
            let mut begun = self.page_here();
            let mut whole = [Some(run.line); 2];
            whole[b] = base;
            let filled = filled.or_else(|| self.scrolls_in_cell(run, id, &e));
            let known_block = filled.map(|f| {
                let (least, most) = self.filled_limits(id, (run.owner, run.base), mode, &e);
                f.min(most).max(least)
            });
            let mut room = [Room::Most; 2];
            // How high it is comes out only once it is laid out, and then
            // another float further down may stand in its way.
            let mut tries = if is_beside { TRIES } else { 0 };
            let (mut ask, mut got) = loop {
                let mut known = [None; 2];
                known[l] = Some(size);
                known[b] = known_block;
                room[l] = Room::Is(size);
                let mut ask = Ask {
                    known,
                    room,
                    whole,
                    own: true,
                    lift: 0.0,
                    // How far lines that go the other way come is a size that
                    // comes from what is in them.
                    loose: look.mode.vertical != mode.vertical && look.size[l].is_auto(),
                };
                if look.mode.vertical != mode.vertical {
                    self.turn(id, b, &e, &mut ask);
                }
                if look.columns.is_some() {
                    self.set_outer_columns(id, run, y);
                }
                let got = self.closed_here(id, mode, ask);
                if tries == 0 || self.turns_back() {
                    break (ask, got);
                }
                tries -= 1;
                let high = got.size[b];
                let now = self.find_beside(run, id, y, high, along, &e);
                if now == [y, size, start] {
                    break (ask, got);
                }
                [y, size, start] = now;
                self.page_again(here);
                y = self.lower_in_page(id, y);
                begun = self.page_here();
            };
            if is_beside {
                self.beside_in_page(run, id, here, [wanted, y]);
            }
            let is_plain = look.size[b].is_auto() && !look.is_resized(Which::Own, b);
            if self.reaching && look.sheds && is_plain && self.root == Some(run.owner) {
                // The body is as high as the page.
                let high = run.far.map(|h| h - m.across());
                if let Some(high) = high.filter(|h| *h > got.size[b]) {
                    ask.known[b] = Some(high);
                    self.page_again(begun);
                    got = self.closed_here(id, mode, ask);
                }
            }
            if [look.min[b], look.max[b]].contains(&Len::Stretch) && run.base.is_some() {
                // Beside its margins it may have more room than it knows of.
                let old = self.bounds(id, b, run.base, &e).1;
                let (least, most) = self.filled_limits(id, (run.owner, run.base), mode, &e);
                let is_held = got.size[b] >= old - 0.01;
                let own = if is_held { most } else { got.size[b] };
                let size = own.min(most).max(least);
                if size != got.size[b] {
                    ask.known[b] = Some(size);
                    self.page_again(begun);
                    got = self.closed_here(id, mode, ask);
                }
            }
            let [first, mut last] = self.lines_from(id, &got, mode);
            // Blocks that scroll have always stood on their lower margin.
            let is_plain = !(display.is_flex() || display.is_grid() || display.is_table());
            let goes_along = look.mode.vertical == mode.vertical;
            if is_plain && goes_along && !shows_all(look.overflow) && !look.apart {
                last = Some(got.size[b] + m.after);
            }
            Out {
                block: got.size[b],
                trail: Strut::of(m.after, soft),
                first,
                last,
                mixed: false,
                high: 0.0,
                settled: true,
                near: Near::default(),
            }
        } else {
            let inner = mode.sides(e.inner());
            let told = Told {
                line: size,
                around: run.line,
                block: filled,
                base,
                far: run.base.or(run.far),
                lead: inner.before == 0.0,
                near: match run.lead && inner.before == 0.0 {
                    true => run.near,
                    false => Near::default(),
                },
            };
            let left = run.left_of(start, size);
            let out = self.in_flow(id, told, run.floats, left, run.top + y);
            run.mixed |= out.mixed;
            run.high = run.high.min(y + out.high);
            out
        };
        out.block = self.end_in_page(id, mode, out.block, hollow && !out.settled);
        let mut at = [0.0; 2];
        at[0] = start;
        at[1] = y;
        let mut whole = [Some(run.line); 2];
        whole[b] = run.base;
        let moved = self.moved(id, whole);
        let p = &mut self.node_mut(id).place;
        p.at = at;
        p.moved = moved;
        p.margin = e.margin;
        // Those that take what is left are told as wide as that made them.
        let sides = mode.sides([0, 1, 2, 3]);
        for (i, room) in [(sides.start, start), (sides.end, run.line - start - size)] {
            if e.auto[i] {
                p.margin[i] = room;
            }
        }
        run.placed.push(id);
        if hollow && !out.settled {
            run.strut = strut;
            if run.lead {
                run.near = out.near;
            }
            return;
        }
        run.cleared = false;
        // Only a table that stands in a line itself makes up for lines that are
        // not there.
        let missing = self.node(id).rare.as_ref();
        let missing = missing.map_or([false; 2], |r| r.lineless);
        run.first = run
            .first
            .or(out.first.filter(|_| !missing[0]).map(|f| f + y));
        let last = out.last.filter(|_| !missing[1]);
        run.last = last.map(|x| x + y).or(run.last);
        run.y = y + out.block;
        run.strut = out.trail;
        run.lead = false;
    }

    /// Lays out a box among others that nothing around it reaches into, by the
    /// columns it goes over if there are any.
    fn closed_here(&mut self, id: Id, mode: Mode, ask: Ask) -> Got {
        let got = self.closed_in_page(id, mode, ask);
        got.unwrap_or_else(|| self.by_itself(id, ask))
    }
    /// Lays out a block among others, whose floats and margins mix with those
    /// around it.
    fn in_flow(&mut self, id: Id, told: Told, floats: &mut Floats, left: f32, top: f32) -> Out {
        // Where columns are filled, what is in it is told about each of them.
        let is_filled = self.pages.is_some();
        if let Some(Done::InFlow(t, out)) = self.node(id).done().filter(|_| !is_filled) {
            if t == told && !out.mixed && !floats.reaches(top + out.high) {
                return out;
            }
        }
        self.work += 1;
        self.start(id);
        self.deeper(1, |flow| {
            let look = flow.node(id).look.clone();
            // Which way its lines go is its own matter, and what is around it
            // agrees on whether they are vertical.
            let mode = look.mode;
            let (l, b) = (mode.line(), mode.block());
            let e = flow.edges(id, Some(told.around));
            let inner = mode.sides(e.inner());
            let mut named = told.block.or_else(|| flow.named_own(id, b, told.base, &e));
            let ratio = look
                .ratio
                .filter(|_| named.is_none() && acts_auto_across(look.size[b], told.base));
            if let Some(r) = ratio {
                let h = across_ratio(told.line, r.0, b, look.border_box && !r.1, &e);
                named = Some(flow.resized(id, Which::Own, b, h, told.base, &e));
            }
            let up = flow.node(id).parent;
            let (mut least, most) = flow.filled_limits(id, (up, told.base), mode, &e);
            let base = named.map(|h| (h.min(most).max(least) - inner.across()).max(0.0));
            let mut far = told.far.filter(|_| flow.reaching && base.is_none());
            let is_plain = !look.is_resized(Which::Own, b);
            if let (Some(h), true) = (far, is_plain && look.sheds && flow.root == Some(up)) {
                // The body is as high as the page.
                let own = h - mode.sides(e.margin).across();
                least = least.max(own);
                far = Some((own - inner.across()).max(0.0));
            }
            flow.store_edges(id, &e);
            let line = (told.line - inner.along()).max(0.0);
            let across = [inner.start, inner.end];
            let from = if mode.reversed { across[1] } else { across[0] };
            let kids = flow.flow_boxes(id);
            let mut run = Run {
                owner: id,
                mode,
                line,
                column_step: 0.0,
                base,
                far,
                floats,
                left: left + from,
                top: top + inner.before,
                y: 0.0,
                strut: Strut::default(),
                lead: told.lead,
                near: told.near,
                cleared: false,
                first: None,
                last: None,
                placed: Vec::new(),
                mixed: false,
                high: 0.0,
                ends: Vec::new(),
                lined: 0.0,
                measures: Measures::All,
            };
            let known = base.map(|h| h + inner.across());
            let spot = flow.enter_page(id, &e, known, most);
            let aside = flow.aside_of(&mut run, 0.0);
            flow.flow(&mut run, &kids);
            flow.stand_mark(&mut run, aside);
            let mark = flow.room_for_mark(id, run.first);
            if mark > 0.0 && run.y < mark {
                run.y = mark;
                if run.lead != told.lead {
                    run.strut = Strut::default();
                }
            }
            let is_open = inner.after == 0.0 && !run.cleared;
            let (y, strut) = (run.y, run.strut.at_end(&look));
            let (mut first, mut last, mixed) = (run.first, run.last, run.mixed);
            let settled = told.lead && !run.lead;
            let near = if settled { Near::default() } else { run.near };
            let (placed, lined) = (run.placed, run.lined);
            let high = (run.high + inner.before).min(0.0);
            let own = mode.sides(e.margin).after;
            let below = if is_open { 0.0 } else { strut.sum() };
            let ends = mode.sides(e.padding).after;
            let ends = [ends, inner.after - ends];
            let ends = Some(ends).filter(|_| named.is_none());
            let content = flow.leave_page(spot, y, below, ends);
            let [up, cut] = flow.trims(&look, [first, last], content);
            first = first.map(|y| y - up);
            last = last.map(|y| y - up);
            // What goes over all columns takes nothing of the height of a block
            // that it is in, and that is not over before it.
            let over = flow.spanned_in(id, mode);
            let spans = over.map_or(0.0, |o| o[0]);
            let whole = (content - up - cut - spans).max(0.0) + inner.across();
            let by_contents = || flow.resized(id, Which::Own, b, whole, told.base, &e);
            let mut size = named.unwrap_or_else(by_contents);
            if ratio.is_some() && grows_past_shape(&look, b) {
                size = size.max(flow.resized(id, Which::Least, b, whole, told.base, &e));
            }
            let limits = (least, most);
            let (least, most) = flow.limits_by(id, b, told.line, whole, limits, told.base, &e);
            size = size.min(most).max(least);
            // The margin of the last box goes out where the block ends with it.
            let mut trail = Strut::of(own, look.soft[1]);
            if is_open && named.is_none() && size == whole {
                trail = strut;
                trail.add(own, look.soft[1]);
            }
            if let Some([_, end]) = over {
                size = (size + spans).max(end - up + inner.before);
            }
            flow.settle(id, &placed, mode, line, size - inner.across(), -up);
            flow.lines_end(id, lined - up + inner.before, size - inner.after);
            let mut whole = [0.0; 2];
            whole[l] = told.line;
            whole[b] = size;
            let n = flow.node_mut(id);
            n.place.size = whole;
            let reaches_out = floats.reaches(top + size);
            // The next time it may begin elsewhere in a column.
            let mixed = mixed || flow.pages.is_some();
            let out = Out {
                block: size,
                trail,
                first: first.map(|f| f + inner.before),
                last: last.map(|f| f + inner.before),
                mixed: mixed || reaches_out || placed.iter().any(|&k| flow.node(k).look.floats()),
                high,
                settled,
                near,
            };
            if !flow.cut {
                flow.node_mut(id).is_done(Done::InFlow(told, out));
                flow.gain();
            }
            out
        })
    }
    /// The mark of an item stands on the first line in it. Where there is none,
    /// it has one for itself.
    fn room_for_mark(&self, id: Id, first: Option<f32>) -> f32 {
        let n = self.node(id);
        match n.look.display == Display::ListItem && !matches!(n.kind, Kind::Anonymous) {
            true if first.is_none() => crate::text::line_height(&*self.fonts, &n.look),
            _ => 0.0,
        }
    }
    /// How far floats push in a line of an item so far down in it.
    fn aside_of(&self, run: &mut Run, at: f32) -> f32 {
        let is_item = self.node(run.owner).look.display == Display::ListItem;
        match is_item && run.floats.reaches(run.top + at) {
            true => run.free(at, 0.0).0.max(0.0),
            false => 0.0,
        }
    }
    /// The mark of an item goes along with its first line. Keeps in mind how far
    /// that is pushed in. Where there is no line, only floats that came before
    /// the item count, which is `aside`.
    fn stand_mark(&mut self, run: &mut Run, aside: f32) {
        let id = run.owner;
        if self.node(id).look.display != Display::ListItem {
            return;
        }
        let aside = match run.first {
            Some(at) => self.aside_of(run, at),
            None => aside,
        };
        let n = self.node_mut(id);
        if aside > 0.0 {
            n.rare().aside = aside;
        } else if let Some(r) = &mut n.rare {
            r.aside = 0.0;
        }
    }
    /// Keeps in mind how far down lines come if that is further than `room`.
    pub(crate) fn lines_end(&mut self, id: Id, down: f32, room: f32) {
        let n = self.node_mut(id);
        if down > room + 0.01 {
            n.rare().lined = down;
        } else if let Some(r) = &mut n.rare {
            r.lined = 0.0;
        }
    }
    /// How far above the line letters stand on one of their edges is.
    pub(crate) fn edge_above(&self, look: &crate::Look, e: Edge) -> f32 {
        let m = crate::text::metrics(&*self.fonts, look);
        match e {
            Edge::Letters => m.ascent,
            Edge::Capital => match self.fonts.letters(&look.font) {
                Some(l) => l[2] * look.font.size,
                None => m.ascent * 0.8,
            },
            Edge::Small => m.x_height,
            Edge::Line => 0.0,
        }
    }
    /// How much of the first and the last line of a block is cut off, given
    /// where they stand and where the last one ends.
    fn trims(&self, look: &crate::Look, [first, last]: [Option<f32>; 2], end: f32) -> [f32; 2] {
        if look.trim == [None; 2] || look.mode.vertical {
            return [0.0; 2];
        }
        let m = crate::text::metrics(&*self.fonts, look);
        let up = first
            .zip(look.trim[0])
            .map(|(y, e)| y - self.edge_above(look, e));
        let cut = last.zip(look.trim[1]).map(|(y, e)| match e {
            Edge::Letters => end - y - m.descent,
            _ => end - y,
        });
        [up.unwrap_or(0.0), cut.unwrap_or(0.0)]
    }
    pub(crate) fn store_edges(&mut self, id: Id, e: &Edges) {
        let before = self.node(id).look.mode.side_before();
        let p = &mut self.node_mut(id).place;
        p.padding = e.padding;
        p.border = e.border;
        if p.sunk != 0.0 {
            p.border[before] -= p.sunk;
        }
        p.margin = e.margin;
    }

    /// Puts a float as high as it may go, no higher than `y`.
    pub(crate) fn float(&mut self, run: &mut Run, id: Id, y: f32) {
        if self.pages.is_some() {
            return self.float_in_page(run, id, y);
        }
        run.mixed = true;
        let mode = run.mode;
        if run.lead {
            let mut near = run.near;
            self.add_near(id, &mut near, run.line, mode);
            run.near = near;
        }
        let (l, b) = (mode.line(), mode.block());
        let e = self.edges_first(id, Some(run.line));
        let m = mode.sides(e.margin);
        let mut whole = [Some(run.line); 2];
        whole[b] = self.base_for(run, id);
        let mut room = [Room::Most; 2];
        room[l] = Room::Is((run.line - m.along()).max(0.0));
        let mut ask = Ask {
            known: [None; 2],
            room,
            whole,
            own: true,
            lift: 0.0,
            loose: false,
        };
        if self.lies_across(id, mode) {
            self.turn(id, b, &e, &mut ask);
        }
        let got = self.by_itself(id, ask);
        let look = self.node(id).look.clone();
        let mut from = run.top + y;
        if look.clear.left || look.clear.right {
            from = run.floats.below(look.clear).map_or(from, |c| c.max(from));
        }
        let (w, h) = (got.size[l] + m.along(), got.size[b] + m.across());
        let [top, right, bottom, left] = e.margin;
        let shown = [got.size[0] + left + right, got.size[1] + top + bottom];
        let form = look.around.as_ref();
        let form = form.map(|a| a.form(shown, [e.margin, e.border, e.padding], mode));
        let sides = [run.left, run.left + run.line];
        let (x, y) = run.floats.put(id, look.float, from, [w, h], sides, form);
        let moved = self.moved(id, whole);
        let p = &mut self.node_mut(id).place;
        p.at = [run.start_of(x, w) + m.start, y - run.top + m.before];
        p.margin = e.margin;
        p.moved = moved;
        run.placed.push(id);
    }

    // ---- Boxes by themselves ----

    /// A box is laid out anew. Where that is only to measure it, what it is in
    /// no longer shows what it was laid out as, and has to be done again. What
    /// is being laid out itself has not been done yet, which ends the way up.
    fn start(&mut self, id: Id) {
        let n = self.node_mut(id);
        n.done = None;
        // There is no room for its title before that is laid out.
        n.place.sunk = 0.0;
        n.place.hidden = false;
        if let Some(r) = &mut n.rare {
            r.lined = 0.0;
            r.end_mark = None;
        }
        let mut up = self.node(id).place.holder;
        while up != crate::PAGE {
            let Some(n) = self.nodes.get_mut(up as usize) else {
                return;
            };
            if n.done.take().is_none() {
                return;
            }
            up = n.place.holder;
        }
    }

    /// Shared by layout and the retry walk, which must count mixed paths
    /// the same way when deciding which containers need simpler layout.
    #[inline]
    pub(super) fn stack_weight(&self, id: Id, display: Display) -> u32 {
        if display.is_flex() {
            FLEX
        } else if display.is_grid() {
            GRID
        } else if display.is_table() {
            4
        } else {
            let look = &self.node(id).look;
            1 + 2 * u32::from(look.floats() || look.display.is_inline())
                + 2 * u32::from(look.columns.is_some())
                + 2 * u32::from(self.is_formula(id))
        }
    }

    /// Lays out a box that nothing around it reaches into.
    pub(crate) fn by_itself(&mut self, id: Id, ask: Ask) -> Got {
        if let Some(pages) = self.pages.take() {
            // The columns around it are nothing to what is in it.
            let got = self.by_itself(id, ask);
            self.pages = Some(pages);
            return got;
        }
        if let Some(Done::ByItself(a, got)) = self.node(id).done() {
            if a == ask {
                return got;
            }
        }
        self.work += 1;
        self.start(id);
        let got = if matches!(self.node(id).kind, Kind::Replaced(_)) {
            let got = self.replaced(id, ask);
            self.node_mut(id).place.size = got.size;
            got
        } else {
            let display = self.layout_display(id);
            let by = self.stack_weight(id, display);
            if display.is_flex() {
                self.deeper(by, |flow| flow.flex(id, ask, true))
            } else if display.is_grid() {
                self.deeper(by, |flow| flow.grid(id, ask, true))
            } else if display.is_table() {
                self.deeper(by, |flow| flow.table(id, ask))
            } else {
                self.deeper(by, |flow| flow.closed_block(id, ask))
            }
        };
        let got = self.lines_seen(id, got);
        if !self.cut {
            self.node_mut(id).is_done(Done::ByItself(ask, got));
            self.gain();
        }
        got
    }
    /// The same for a box whose contents go on from column to column. How it comes
    /// out is up to where it begins, so it is not kept for another time.
    pub(crate) fn by_columns(&mut self, id: Id, ask: Ask) -> Got {
        self.work += 1;
        self.start(id);
        let by = 1 + 2 * u32::from(self.node(id).look.floats());
        let got = self.deeper(by, |flow| flow.closed_block(id, ask));
        if let Some(r) = &mut self.node_mut(id).rare {
            r.column_slice = None;
        }
        self.lines_seen(id, got)
    }
    /// The margins above a block and above the first ones in it, together.
    pub(crate) fn own_lead(&mut self, run: &Run, id: Id) -> f32 {
        let above = Above {
            mode: run.mode,
            line: run.line,
            top: run.top + run.y,
            floats: &*run.floats,
        };
        let mut strut = Strut::default();
        self.leading(id, &above, &mut strut, &mut Near::default(), false);
        strut.sum()
    }
    /// Whether others can stand on the lines in a box depends on the box too:
    /// not on those of one that keeps to itself, and what is scrolled out of
    /// sight does not take them along.
    fn lines_seen(&mut self, id: Id, mut got: Got) -> Got {
        let look = &self.node(id).look;
        if look.apart {
            (got.first, got.last) = (None, None);
            return got;
        }
        if shows_all(look.overflow) || matches!(self.node(id).kind, Kind::Replaced(_)) {
            return got;
        }
        let high = got.size[look.mode.block()];
        let within = |y: f32| y.min(high).max(0.0);
        (got.first, got.last) = (got.first.map(within), got.last.map(within));
        got
    }
    /// The first and the last line of a box as one sees them that lays out its
    /// blocks this way, from where they begin.
    pub(crate) fn lines_from(&self, id: Id, got: &Got, mode: Mode) -> [Option<f32>; 2] {
        let own = self.node(id).look.mode;
        if own.vertical != mode.vertical {
            return [None; 2];
        }
        let high = got.size[mode.block()];
        let turns = own.vertical && own.from_right != mode.from_right;
        [got.first, got.last].map(|y| y.map(|y| if turns { high - y } else { y }))
    }
    /// Only the size, where what is within is laid out again later on.
    pub(crate) fn size_of(&mut self, id: Id, ask: Ask) -> Got {
        if let Some(Done::ByItself(a, got)) = self.node(id).done() {
            if a == ask {
                return got;
            }
        }
        if let Some(all) = &self.node(id).asked {
            if let Some(x) = all.0.iter().find(|x| x.0 == ask) {
                return x.1;
            }
        }
        let display = self.layout_display(id);
        let is_core = display.is_flex() || display.is_grid();
        let got = if is_core && !matches!(self.node(id).kind, Kind::Replaced(_)) {
            let by = self.stack_weight(id, display);
            self.deeper(by, |flow| match display.is_grid() {
                true => flow.grid(id, ask, false),
                false => flow.flex(id, ask, false),
            })
        } else {
            self.by_itself(id, ask)
        };
        let got = match is_core {
            true => self.lines_seen(id, got),
            false => got,
        };
        if self.cut {
            return got;
        }
        let asked = &mut self.node_mut(id).asked.get_or_insert_default().0;
        if asked.len() >= 8 {
            asked.remove(0);
        }
        // Most boxes are only ever asked once.
        asked.reserve_exact(1);
        asked.push((ask, got));
        self.gain();
        got
    }
    /// The size of the border box along an axis, as far as it is known before
    /// what is in it is laid out.
    pub(crate) fn first_size(&mut self, id: Id, ask: &Ask, axis: usize, e: &Edges) -> f32 {
        if let Some(k) = ask.known[axis] {
            return k;
        }
        let look = self.node(id).look.clone();
        let named = match ask.own {
            true => self.named(id, look.size[axis], axis, ask.whole[axis], e),
            false => None,
        };
        let by_ratio = |flow: &Flow| {
            let l = look.size[axis];
            let is_open = acts_auto(l, ask.whole[axis]) || (ask.own && is_by_contents(l));
            let r = look.ratio.filter(|_| is_open)?;
            let other = 1 - axis;
            match ask.known[other] {
                Some(h) => Some(across_ratio(h, r.0, axis, look.border_box && !r.1, e)),
                None => flow.shaped(id, axis, ask.whole[other], e),
            }
        };
        let by_shape = match named {
            None => by_ratio(self),
            _ => None,
        };
        let size = match named.or(by_shape) {
            Some(s) if by_shape.is_some() => self.past_shape(id, axis, s, ask.whole[axis], e),
            Some(s) => s,
            None => {
                let room = ask.room[axis];
                let stretches = look.size[axis] == Len::Stretch && ask.own;
                if let (Room::Is(r), true) = (room, stretches) {
                    r
                } else {
                    let mut more = self.by_shares(id, axis, e);
                    if ask.own {
                        more += self.by_repeats(id, axis, ask.whole[axis], e);
                    }
                    let [least, most] = self.wide(id, axis).map(|w| w + more);
                    match (look.size[axis], room) {
                        (Len::MinContent, _) if ask.own => least,
                        (Len::MaxContent, _) if ask.own => most,
                        (_, Room::Least) => least,
                        (_, Room::Most) => most,
                        // It goes on in the next line or gets smaller, however
                        // little room there is.
                        (_, Room::Is(r)) if self.is_whole_formula(id) => most.min(r),
                        (_, Room::Is(r)) => most.min(r).max(least),
                    }
                }
            }
        };
        if !ask.own {
            return size;
        }
        let size = self.resized(id, Which::Own, axis, size, ask.whole[axis], e);
        let limits = self.bounds(id, axis, ask.whole[axis], e);
        let wholes = [ask.whole[axis], ask.whole[1 - axis]];
        let (least, most) = self.held_by_shape(id, axis, limits, wholes, e);
        size.min(most).max(least)
    }
    /// The size a box names for itself, held to those of its limits that say so
    /// much without a look at its contents.
    pub(crate) fn named_held(
        &self,
        id: Id,
        axis: usize,
        whole: Option<f32>,
        e: &Edges,
    ) -> Option<f32> {
        let size = self.named_own(id, axis, whole, e)?;
        let (least, most) = self.firm_limits(id, axis, whole, e);
        Some(size.min(most).max(least))
    }
    /// The limits that say a length or a share of what is known.
    pub(crate) fn firm_limits(
        &self,
        id: Id,
        axis: usize,
        whole: Option<f32>,
        e: &Edges,
    ) -> (f32, f32) {
        let look = &self.node(id).look;
        let one = |l: Len, which: Which, none: f32| match self.named(id, l, axis, whole, e) {
            Some(x) => self.resized(id, which, axis, x, whole, e),
            None => none,
        };
        let least = one(look.min[axis], Which::Least, 0.0).max(e.inner_along(axis));
        (
            least,
            one(look.max[axis], Which::Most, f32::INFINITY).max(least),
        )
    }
    /// How far a box goes along an axis by its shape, where its other side is
    /// named. `whole` is what shares of that are of.
    pub(crate) fn shaped(&self, id: Id, axis: usize, whole: Option<f32>, e: &Edges) -> Option<f32> {
        let n = self.node(id);
        let r = n.look.ratio?;
        // A shape by nature comes before one that is only for want of it.
        if r.1 && matches!(n.kind, Kind::Replaced(natural) if natural.ratio.is_some()) {
            return None;
        }
        let h = self.named_held(id, 1 - axis, whole, e)?;
        Some(across_ratio(h, r.0, axis, n.look.border_box && !r.1, e))
    }
    /// The limits along an axis of a box that has a shape and that names no size
    /// there: those on its other side carry over, as far as its own let them.
    /// `wholes` are what shares are of, those along the axis first.
    pub(crate) fn carried(
        &self,
        id: Id,
        axis: usize,
        limits: (f32, f32),
        wholes: [Option<f32>; 2],
        e: &Edges,
    ) -> (f32, f32) {
        let n = self.node(id);
        let look = &n.look;
        let Some(r) = look.ratio else {
            return limits;
        };
        let other = 1 - axis;
        let is_open = acts_auto_across(look.size[axis], wholes[0]);
        let has_limits = look.min[other] != Len::Auto || look.max[other] != Len::Auto;
        if !is_open || !has_limits || matches!(n.kind, Kind::Replaced(_)) {
            return limits;
        }
        let one = |l: Len, which: Which| -> Option<f32> {
            let x = self.named(id, l, other, wholes[1], e)?;
            let x = self.resized(id, which, other, x, wholes[1], e);
            Some(across_ratio(x, r.0, axis, look.border_box && !r.1, e))
        };
        let (least, most) = limits;
        // What goes by the contents is no limit for that.
        let cap = match is_by_contents(look.max[axis]) {
            true => f32::INFINITY,
            false => most,
        };
        let low = one(look.min[other], Which::Least).map_or(least, |x| x.min(cap).max(least));
        let high = one(look.max[other], Which::Most).map_or(most, |x| x.min(most));
        (low, high.max(low))
    }
    /// The same, but the most that carries over does not make the box smaller
    /// than what is in it where that is the least it can be.
    pub(crate) fn held_by_shape(
        &mut self,
        id: Id,
        axis: usize,
        limits: (f32, f32),
        wholes: [Option<f32>; 2],
        e: &Edges,
    ) -> (f32, f32) {
        let (least, most) = self.carried(id, axis, limits, wholes, e);
        // That is so only where the shape says how large it is.
        if most >= limits.1 || self.shaped(id, axis, wholes[1], e).is_none() {
            return (least, most);
        }
        let own = self.past_shape(id, axis, 0.0, wholes[0], e);
        (least, most.max(own.min(limits.1)))
    }
    /// The size along lines of a box that has a shape, which is no less than
    /// what is in it needs, or than its style makes of that.
    pub(crate) fn past_shape(
        &mut self,
        id: Id,
        axis: usize,
        size: f32,
        whole: Option<f32>,
        e: &Edges,
    ) -> f32 {
        let n = self.node(id);
        // A picture has nothing in it but itself.
        if matches!(n.kind, Kind::Replaced(_)) || !grows_past_shape(&n.look, axis) {
            return size;
        }
        let least = self.wide(id, axis)[0];
        size.max(self.resized(id, Which::Least, axis, least, whole, e))
    }
    /// Limits across lines that go by the contents, once those are laid out.
    /// Those of a box with a shape go by that and by how far it goes along
    /// them.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn limits_by(
        &self,
        id: Id,
        axis: usize,
        line: f32,
        high: f32,
        limits: (f32, f32),
        whole: Option<f32>,
        e: &Edges,
    ) -> (f32, f32) {
        let look = &self.node(id).look;
        let high = match look.ratio {
            Some(r) => across_ratio(line, r.0, axis, look.border_box && !r.1, e),
            None => high,
        };
        let one = |l: Len, which: Which, limit: f32| match is_by_contents(l) {
            true => self.resized(id, which, axis, high, whole, e),
            false => limit,
        };
        let least = one(look.min[axis], Which::Least, limits.0);
        let most = one(look.max[axis], Which::Most, limits.1);
        (least, most.max(least))
    }
    fn closed_block(&mut self, id: Id, ask: Ask) -> Got {
        let look = self.node(id).look.clone();
        let mode = look.mode;
        let (l, b) = (mode.line(), mode.block());
        let e = self.edges_in(id, ask.whole);
        let inner = mode.sides(e.inner());
        let line_size = self.first_size(id, &ask, l, &e);
        self.title(id, Some(line_size - inner.along()), &ask, &e);
        let e = self.edges_in(id, ask.whole);
        let inner = mode.sides(e.inner());
        // Where contents do not count, a title on the border does not either.
        let mut sized = e;
        if look.ignores_contents[b] {
            sized.border[mode.side_before()] -= sized.sunk[b];
            sized.sunk[b] = 0.0;
        }
        let mut named = ask.known[b];
        if named.is_none() && ask.own {
            named = self.named_own(id, b, ask.whole[b], &sized).or_else(|| {
                match (look.size[b], ask.room[b]) {
                    (Len::Stretch, Room::Is(r)) => {
                        Some(self.resized(id, Which::Own, b, r, ask.whole[b], &e))
                    }
                    _ => None,
                }
            });
        }
        let ratio = look
            .ratio
            .filter(|_| named.is_none() && acts_auto_across(look.size[b], ask.whole[b]));
        if let Some(r) = ratio {
            let h = across_ratio(line_size, r.0, b, look.border_box && !r.1, &e);
            named = Some(match ask.own {
                true => self.resized(id, Which::Own, b, h, ask.whole[b], &e),
                false => h,
            });
        }
        let (mut least, most) = match ask.own && ask.known[b].is_none() {
            true => self.bounds(id, b, ask.whole[b], &sized),
            false => (inner.across(), f32::INFINITY),
        };
        let base = named
            .filter(|_| !(ask.loose && ask.known[b].is_some()))
            .map(|h| (h.min(most).max(least) - inner.across()).max(0.0));
        let mut far = None;
        let is_plain = !look.is_out() && !look.is_resized(Which::Own, b);
        if self.reaching && self.root == Some(id) && named.is_none() && is_plain {
            // It is as high as the view.
            let own = ask.whole[b].map(|h| h - mode.sides(e.margin).across());
            least = least.max(own.unwrap_or(0.0));
            far = own.map(|h| (h - inner.across()).max(0.0));
        }
        self.store_edges(id, &e);
        let line = (line_size - inner.along()).max(0.0);
        let mut floats = Floats::default();
        let kids = self.flow_boxes(id);
        let kids = match self.title_of(id) {
            Some(t) => kids.iter().copied().filter(|&k| k != t).collect(),
            None => kids,
        };
        let measures = match (look.display, ask.own, ask.room[b]) {
            (Display::Cell, false, Room::Least) => Measures::Certain,
            (Display::Cell, false, Room::Is(_)) => Measures::Told,
            _ => Measures::All,
        };
        let mut run = Run {
            owner: id,
            mode,
            line,
            column_step: 0.0,
            base,
            far,
            floats: &mut floats,
            left: 0.0,
            top: 0.0,
            y: 0.0,
            strut: Strut::default(),
            lead: false,
            near: Near::default(),
            cleared: false,
            first: None,
            last: None,
            placed: Vec::new(),
            mixed: false,
            high: 0.0,
            ends: Vec::new(),
            lined: 0.0,
            measures,
        };
        let known = base.map(|h| h + inner.across());
        let spot = self.enter_page(id, &e, known, most);
        if self.is_formula(id) {
            self.formula_in(&mut run, id);
        } else if look.columns.is_some() {
            self.columns(&mut run, id, &kids);
        } else {
            self.flow(&mut run, &kids);
        }
        self.stand_mark(&mut run, 0.0);
        let mark = self.room_for_mark(id, run.first);
        run.strut = run.strut.at_end(&look);
        let edge = mode.sides(e.padding).after;
        let ends = Some([edge, inner.after - edge]).filter(|_| named.is_none());
        let mut content = self
            .leave_page(spot, run.y, run.strut.sum(), ends)
            .max(mark);
        let mut lined = run.lined;
        if !shows_all(look.overflow) && look.columns.is_none() {
            // The margins that are open at the end can be scrolled to as well.
            lined = lined.max(run.next_y());
        }
        let (first, last, placed) = (run.first, run.last, run.placed);
        content = content.max(floats.bottom().unwrap_or(0.0));
        let mut clamped = None;
        if let Some(how) = look.clamp.as_ref().filter(|_| clamp::is_clamped(&look)) {
            let high = clamp::room(base, most, inner.across());
            clamped = self.clamp(id, &kids, how, high);
            if let Some(c) = &clamped {
                content = c.content;
                lined = lined.min(content);
            }
        }
        let [up, cut] = self.trims(&look, [first, last], content);
        content = (content - up - cut).max(0.0);
        // It is still there to be put somewhere if it has no say in the size.
        let held = content;
        if look.ignores_contents[b] {
            // A title on the border counts for nothing either.
            content = look.instead[b] - e.sunk[b];
        }
        let mut size = named.unwrap_or_else(|| match ask.own {
            true => {
                let natural = content + inner.across();
                self.resized(id, Which::Own, b, natural, ask.whole[b], &sized)
            }
            false => content + inner.across(),
        });
        if ratio.is_some() && grows_past_shape(&look, b) {
            let natural = content + inner.across();
            size = size.max(self.resized(id, Which::Least, b, natural, ask.whole[b], &e));
        }
        let (least, most) = match ask.own && ask.known[b].is_none() {
            true => {
                let natural = content + inner.across();
                let limits = (least, most);
                self.limits_by(id, b, line_size, natural, limits, ask.whole[b], &sized)
            }
            false => (least, most),
        };
        let size = size.min(most).max(least);
        let free = size - inner.across() - held;
        // What does not fit goes out at the end, unless it is said not to care.
        let free = match &look.tracks {
            Some(t) if t.safe.content_unsafe => free,
            _ => free.max(0.0),
        };
        let lift = ask.lift - up
            + match look
                .tracks
                .as_ref()
                .filter(|_| look.display != Display::RubyText)
                .and_then(|t| t.align_content)
            {
                Some(AlignContent::Center) => free / 2.0,
                Some(AlignContent::SpaceAround | AlignContent::SpaceEvenly) => free.max(0.0) / 2.0,
                Some(AlignContent::End | AlignContent::FlexEnd) => free,
                _ => 0.0,
            };
        self.settle(id, &placed, mode, line, size - inner.across(), lift);
        self.lines_end(id, lined + lift + inner.before, size - inner.after);
        let mut whole = [0.0; 2];
        whole[l] = line_size;
        whole[b] = size;
        self.node_mut(id).place.size = whole;
        self.place_title(id, whole[0]);
        if let Some((c, how)) = clamped.zip(look.clamp.as_ref()) {
            self.end_clamped(id, c, how, inner.before + lift);
        }
        let base = |y: Option<f32>| y.map(|y| y + inner.before + lift);
        Got {
            size: whole,
            first: base(first),
            last: base(last),
        }
    }
    /// The outermost box, in the window itself.
    pub(crate) fn root_block(&mut self, id: Id) {
        let view = self.view;
        let look = self.node(id).look.clone();
        let mode = look.mode;
        let (l, b) = (mode.line(), mode.block());
        let e = self.edges(id, Some(view[0]));
        let mut known = [None; 2];
        let mut at = [e.margin[3], e.margin[0]];
        // One that is placed by hand is measured from the window as well.
        let [top, right, bottom, left] = look.inset;
        let inset = |len: Len, i: usize| self.len(len, Some(view[i]));
        let near = [inset(left, 0), inset(top, 1)];
        let far = [inset(right, 0), inset(bottom, 1)];
        let mut room = view;
        if look.is_out() {
            for i in 0..2 {
                let used = near[i].unwrap_or(0.0) + far[i].unwrap_or(0.0) + e.margin_along(i);
                room[i] = (view[i] - used).max(0.0);
                let both = near[i].is_some() && far[i].is_some();
                if both && look.size[i].is_auto() && !look.display.is_table() {
                    let (least, most) = self.bounds(id, i, Some(view[i]), &e);
                    known[i] = Some(room[i].min(most).max(least));
                }
            }
        } else if !look.floats() {
            let (size, start) = self.line_size(id, mode, view[l], Some(view[b]), &e);
            known[l] = Some(size);
            at[l] = match mode.reversed {
                true => view[l] - start - size,
                false => start,
            };
        }
        let ask = Ask {
            known,
            room: room.map(Room::Is),
            whole: view.map(Some),
            own: true,
            lift: 0.0,
            loose: false,
        };
        let got = self.by_itself(id, ask);
        if mode.vertical && mode.from_right {
            at[0] = view[0] - got.size[0] - e.margin[1];
        }
        if look.is_out() {
            for (i, end) in [(0, e.margin[1]), (1, e.margin[2])] {
                match (near[i], far[i]) {
                    (Some(near), _) => at[i] += near,
                    (None, Some(far)) => at[i] = view[i] - far - end - got.size[i],
                    _ => {}
                }
            }
        } else if look.float == Float::Right && l == 0 {
            at[0] = view[0] - got.size[0] - e.margin[1];
        }
        let moved = self.moved(id, view.map(Some));
        let p = &mut self.node_mut(id).place;
        p.holder = PAGE;
        p.margin = e.margin;
        p.moved = moved;
        p.at = [at[0] + moved[0], at[1] + moved[1]];
    }

    /// The size of something that has one of its own.
    pub(crate) fn replaced(&mut self, id: Id, ask: Ask) -> Got {
        let Kind::Replaced(mut natural) = self.node(id).kind else {
            return Got::default();
        };
        let look = self.node(id).look.clone();
        for i in 0..2 {
            // One that is not to go by its contents has no size of its own.
            // A field is as large as an empty one then, which whoever measured
            // it has seen to.
            let is_kept = natural.is_field && look.keeps_natural[i];
            if look.ignores_contents[i] && !is_kept {
                natural.size[i] = Some(look.instead[i]);
                natural.ratio = None;
            }
        }
        let e = self.edges_in(id, ask.whole);
        self.store_edges(id, &e);
        let mut size: [Option<f32>; 2] = std::array::from_fn(|i| {
            ask.known[i].or_else(|| {
                if !ask.own {
                    return None;
                }
                match (look.size[i], ask.room[i]) {
                    (Len::Stretch, Room::Is(r)) => {
                        Some(self.resized(id, Which::Own, i, r, ask.whole[i], &e))
                    }
                    _ => self.named_own(id, i, ask.whole[i], &e),
                }
            })
        });
        let edge = [e.inner_along(0), e.inner_along(1)];
        // The box the ratio is of.
        let ratio = match look.ratio {
            Some((r, false)) => Some((r, look.border_box)),
            Some((r, true)) => Some(natural.ratio.map_or((r, look.border_box), |r| (r, false))),
            None => natural.ratio.map(|r| (r, false)),
        };
        let by_ratio = |other: f32, axis: usize| {
            ratio.map(|(r, whole)| across_ratio(other, r, axis, whole, &e))
        };
        for i in 0..2 {
            // What its style makes of one of its sizes says the other one too.
            if size[i].is_none() && ask.own && look.is_resized(Which::Own, i) {
                let shape = size[1 - i].and_then(|o| by_ratio(o, i));
                let natural = natural.size[i].map(|n| n + edge[i]);
                // The other one may itself come from what is made of this one.
                let by_itself = match look.size[1 - i].is_auto() {
                    true => natural.or(shape),
                    false => shape.or(natural),
                };
                let by_itself = by_itself.unwrap_or([300.0, 150.0][i] + edge[i]);
                let own = self.resized(id, Which::Own, i, by_itself, ask.whole[i], &e);
                size[i] = Some(own);
            }
        }
        let bounds: [(f32, f32); 2] = std::array::from_fn(|i| match ask.own {
            true => {
                let by_itself = || {
                    // It goes by the other side, which has limits as well.
                    let o = 1 - i;
                    let by_nature = natural.size[o].map(|n| n + edge[o]);
                    let (least, most) = self.firm_limits(id, o, ask.whole[o], &e);
                    let held = size[o].or(by_nature).map(|x| x.min(most).max(least));
                    let own = natural.size[i].map(|n| n + edge[i]);
                    let is_plain = size[o].is_none() && held == by_nature;
                    match is_plain && own.is_some() {
                        true => own,
                        false => held.and_then(|x| by_ratio(x, i)).or(own),
                    }
                };
                // One that is a share of its room asks for nothing by itself.
                let is_loose = is_share(look.size[i]) || is_share(look.max[i]);
                let one = |l: Len, which: Which, none: f32| {
                    let x = match l {
                        Len::MinContent if is_loose && matches!(which, Which::Least) => {
                            Some(edge[i])
                        }
                        l if is_by_contents(l) => by_itself(),
                        l => self.named(id, l, i, ask.whole[i], &e),
                    };
                    let x = x.unwrap_or(none);
                    self.resized(id, which, i, x, ask.whole[i], &e)
                };
                let least = one(look.min[i], Which::Least, 0.0).max(edge[i]);
                let most = one(look.max[i], Which::Most, f32::INFINITY);
                (least, most.max(least))
            }
            false => (edge[i], f32::INFINITY),
        });
        let clamp = |x: f32, i: usize| x.min(bounds[i].1).max(bounds[i].0);
        match size {
            [Some(_), Some(_)] => {}
            [Some(w), None] => {
                let w = if ask.known[0].is_some() {
                    w
                } else {
                    clamp(w, 0)
                };
                size[1] = by_ratio(w, 1).or(natural.size[1].map(|h| h + edge[1]));
            }
            [None, Some(h)] => {
                let h = if ask.known[1].is_some() {
                    h
                } else {
                    clamp(h, 1)
                };
                let by_nature = natural.size[0].map(|w| w + edge[0]);
                size[0] = by_ratio(h, 0).or(by_nature);
                // What is written in a field makes it wider than its shape, as
                // it does with any other box that has one.
                let is_line = natural.is_field && look.mode.line() == 0;
                if is_line && look.ratio.is_some() && grows_past_shape(&look, 0) {
                    size[0] = size[0].map(|w| w.max(by_nature.unwrap_or(0.0)));
                }
            }
            [None, None] => {
                let w = natural.size[0].map(|w| w + edge[0]);
                let h = natural.size[1].map(|h| h + edge[1]);
                let w = w.or_else(|| by_ratio(h?, 0));
                // With nothing but a ratio it is as wide as there is room, and
                // asks for none.
                let w = w.or(match (ratio, ask.room[0]) {
                    (Some(_), Room::Is(r)) => Some(r),
                    // A share of what nobody knows is one of the usual width.
                    (Some(_), _) if crate::tracks::is_share(look.size[0]) => None,
                    (Some(_), _) => Some(edge[0]),
                    _ => None,
                });
                // A shape the style names comes before the natural one.
                let is_named = matches!(look.ratio, Some((_, false)));
                let h = h.filter(|_| !is_named).or_else(|| by_ratio(w?, 1));
                size = [w, h];
                if let (Some(w), Some(h), true) = (w, h, ratio.is_some()) {
                    // Limits on one side carry over to the other.
                    let (cw, ch) = (clamp(w, 0), clamp(h, 1));
                    if cw != w && ch == h {
                        size = [Some(cw), by_ratio(cw, 1)];
                    } else if ch != h && cw == w {
                        size = [by_ratio(ch, 0), Some(ch)];
                    } else if cw != w && ch != h {
                        let by_w = by_ratio(cw, 1).unwrap_or(ch);
                        size = match (cw < w) == (by_w <= ch) {
                            true => [Some(cw), Some(by_w)],
                            false => [by_ratio(ch, 0), Some(ch)],
                        };
                    }
                }
            }
        }
        let size: [f32; 2] = std::array::from_fn(|i| {
            let s = size[i].unwrap_or([300.0, 150.0][i] + edge[i]);
            match ask.known[i] {
                Some(k) => k,
                None => clamp(s, i),
            }
        });
        // Where a line of text would stand in room of that height.
        let inner = e.inner();
        let text = |room: f32| {
            let (up, down) = crate::text::around(&*self.fonts, &look, self.dot);
            inner[0] + (room - up - down) / 2.0 + up
        };
        let room = size[1] - edge[1];
        let last = match look.stands {
            Stands::Edge => None,
            Stands::Above(by) => Some(size[1] + e.margin[2] - by),
            Stands::Border => Some(size[1]),
            Stands::Contents => Some(size[1] - inner[2]),
            Stands::Middle => Some(text(room)),
            Stands::Top => Some(text(natural.size[1].unwrap_or(room))),
        };
        let last = match look.mode.vertical {
            false => last,
            // Beside letters that lie on their side it stands as beside those
            // that stand up, and what is below them is on the side they lie on.
            true if look.stands == Stands::Border && crate::tracks::made_below(&look) == 0.0 => {
                let is_after =
                    look.mode.from_right || look.font.turned() == crate::style::Turned::Upward;
                Some(if is_after { size[0] } else { 0.0 })
            }
            true => None,
        };
        Got {
            size,
            first: last,
            last,
        }
    }

    // ---- Titles on a border ----

    /// The title that stands on the border before what is in a box, which is
    /// the upper one in most writing.
    pub(crate) fn title_of(&self, id: Id) -> Option<Id> {
        let n = self.node(id);
        if !n.look.framed {
            return None;
        }
        n.kids.iter().copied().find(|&k| {
            let l = &self.node(k).look;
            l.title && !l.is_out() && !l.floats()
        })
    }
    pub fn stands_on_border(&self, id: Id) -> bool {
        let n = self.node(id);
        n.look.title && n.parent != PAGE && self.title_of(n.parent) == Some(id)
    }
    /// Lays out the title of a box whose contents are so long, if it has one,
    /// and makes room for it. `ask` is what is asked of the box.
    pub(crate) fn title(&mut self, id: Id, line: Option<f32>, ask: &Ask, e: &Edges) {
        let title = self.title_of(id);
        let look = self.node(id).look.clone();
        let mode = look.mode;
        let (l, b) = (mode.line(), mode.block());
        let p = &mut self.node_mut(id).place;
        let border = mode.sides(e.border).before - p.sunk;
        p.sunk = 0.0;
        let Some(k) = title else { return };
        let line = line.unwrap_or_else(|| self.wide(k, l)[1]).max(0.0);
        // What the style of the box says of its height counts for shares of it,
        // without the room that the title is about to take from the contents.
        let named = ask.known[b].or_else(|| self.named_own(id, b, ask.whole[b], e));
        let base = named.map(|h| (h - e.inner_along(b) + e.sunk[b]).max(0.0));
        let own = self.node(k).look.clone();
        let ke = self.edges(k, Some(line));
        let (size, start) = self.line_size(k, mode, line, base, &ke);
        let left = (line - size - ke.margin_along(l)).max(0.0);
        let is_back = mode.reversed;
        let start = match own.tracks.as_ref().and_then(|t| t.justify_self) {
            _ if mode.sides(ke.auto).start || mode.sides(ke.auto).end => start,
            Some(AlignItems::Center) => start + left / 2.0,
            Some(AlignItems::End | AlignItems::FlexEnd | AlignItems::SelfEnd) => start + left,
            Some(AlignItems::Right) if !is_back => start + left,
            Some(AlignItems::Left) if is_back => start + left,
            _ => start,
        };
        let whole = mode.of(Some(line), base);
        let ask = Ask {
            known: mode.of(Some(size), None),
            room: mode.of(Room::Is(size), Room::Most),
            whole,
            own: true,
            lift: 0.0,
            loose: false,
        };
        let high = self.by_itself(k, ask).size[b];
        let moved = self.moved(k, whole);
        // Its middle is that of the border.
        let top = ((border - high) / 2.0).max(0.0);
        let inner = e.inner();
        let from = [inner[3], inner[0]][l];
        let along = match is_back {
            true => from + line - start - size,
            false => from + start,
        };
        let at = mode.of(along, top);
        let p = &mut self.node_mut(k).place;
        p.holder = id;
        p.at = [at[0] + moved[0], at[1] + moved[1]];
        p.moved = moved;
        p.margin = ke.margin;
        let after = mode.sides(ke.margin).after;
        self.node_mut(id).place.sunk = (top + high + after - border).max(0.0);
    }
    /// Takes the title of a box to its right side once it is known how wide the
    /// box is, where the first line is there.
    pub(crate) fn place_title(&mut self, id: Id, wide: f32) {
        let look = &self.node(id).look;
        if !(look.framed && look.mode.vertical && look.mode.from_right) {
            return;
        }
        let Some(k) = self.title_of(id) else { return };
        let border = self.node(id).place.border[1];
        let p = &mut self.node_mut(k).place;
        let top = ((border - p.size[0]) / 2.0).max(0.0);
        p.at[0] = wide - top - p.size[0] + p.moved[0];
    }
}

/// One side of a box from the other and its ratio.
pub(crate) fn across_ratio(other: f32, ratio: f32, axis: usize, whole: bool, e: &Edges) -> f32 {
    let (mine, others) = match whole {
        true => (0.0, 0.0),
        // The title on a border goes into the height, as in one that is named.
        false => {
            let edge = |i: usize| e.inner_along(i) - e.sunk[i];
            (edge(axis), edge(1 - axis))
        }
    };
    let other = (other - others).max(0.0);
    let r = if axis == 0 {
        other * ratio
    } else {
        other / ratio.max(1e-6)
    };
    r.min(crate::FAR) + mine
}
/// Whether a box shows all that is in it.
pub(crate) fn shows_all(o: [Overflow; 2]) -> bool {
    !o.iter().any(|o| o.scrolls())
}
