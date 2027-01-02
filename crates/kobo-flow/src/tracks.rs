//! What flexible boxes and grids have in common: their items, and where a box
//! placed by hand would be among them.

use crate::style::{AlignContent, AlignItems, Display, FlexDirection, Len, Look, Tracks, Turned};
use crate::{Flow, Got, Id, Kind, PAGE};
use std::rc::Rc;

pub(crate) fn is_share(l: Len) -> bool {
    matches!(l, Len::Part(_) | Len::Math(_))
}

/// Where something stands in its room along one side of the page, once it is
/// known which end of that is meant.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub(crate) struct Stance {
    /// Only the start, the end, the middle, a baseline and the whole room are
    /// left of the many words there are.
    pub side: Option<AlignItems>,
    /// What does not fit begins where the box around it does, at the start or
    /// at the end of this way.
    safe: Option<bool>,
}
impl Stance {
    /// The same seen from the left or the top, for one that is counted from the
    /// other side.
    pub fn mirrored(self) -> Stance {
        Stance {
            side: match self.side {
                Some(AlignItems::Center) => self.side,
                Some(AlignItems::End | AlignItems::LastBaseline) => Some(AlignItems::Start),
                _ => Some(AlignItems::End),
            },
            safe: self.safe.map(|is_end| !is_end),
        }
    }
    /// What is safe along one side of a box whose lines go one way is so along
    /// the other side of one around it whose lines go the other way. Pages rely
    /// on it. `back` is how that one goes.
    pub fn trade_safety(both: &mut [Stance; 2], back: [bool; 2]) {
        let safe = both.map(|s| s.safe.is_some());
        for i in 0..2 {
            both[i].safe = safe[1 - i].then_some(back[i]);
        }
    }
    /// Where something of a size begins that stands so between two places in
    /// a room it was not laid out in. It may go out of its place, but where that
    /// is not safe no further than the room goes on both sides.
    pub fn within(self, from: f32, to: f32, whole: f32, size: f32) -> f32 {
        let free = Stance { safe: None, ..self };
        let at = from + free.by(to - from - size);
        let Some(is_end) = self.safe else {
            return at;
        };
        let (low, high) = match self.side {
            Some(AlignItems::Center) => {
                let middle = (from + to) / 2.0;
                let half = middle.min(whole - middle);
                (middle - half, middle + half)
            }
            Some(AlignItems::End | AlignItems::LastBaseline) => (0.0, to),
            _ => (from, whole),
        };
        match is_end {
            _ if size <= high - low + 0.01 => at,
            true => high - size,
            false => low,
        }
    }
    /// How far from the start something is, where so much room is left.
    pub fn by(self, left: f32) -> f32 {
        let is_end = match (self.safe, self.side) {
            (Some(is_end), _) if left < 0.0 => is_end,
            (_, Some(AlignItems::Center)) => return left / 2.0,
            (_, side) => matches!(side, Some(AlignItems::End | AlignItems::LastBaseline)),
        };
        if is_end {
            left
        } else {
            0.0
        }
    }
}
/// The ends of a way along a side of the page, as those see them who ask to
/// stand at one of them.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Way {
    /// The side of the page: 0 from left to right.
    axis: usize,
    /// It goes to the left, or up.
    back: bool,
    /// So does what the box around it calls its lines or its blocks.
    around: bool,
    /// Whether what is called left is where numbers are large. Down the page
    /// only lines have a left end.
    left: Option<bool>,
}
impl Way {
    /// `back` says whether what is placed goes to the left, or up, which may be
    /// another way than that of the box it is in.
    pub fn new(around: &Look, axis: usize, back: bool) -> Way {
        let upward = around.font.turned() == Turned::Upward;
        Way {
            axis,
            back,
            around: Flow::turned(around)[axis],
            left: match axis {
                0 => Some(false),
                _ => around.mode.vertical.then_some(upward),
            },
        }
    }
    /// The way of the box itself.
    pub fn of(around: &Look, axis: usize) -> Way {
        Way::new(around, axis, Flow::turned(around)[axis])
    }
    /// `kid` says which ways the item itself goes back.
    pub fn stance(self, side: Option<AlignItems>, is_safe: bool, kid: [bool; 2]) -> Stance {
        use AlignItems as A;
        // Whether something that goes back or not begins at the end of this.
        let start = |back: bool| match back == self.back {
            true => A::Start,
            false => A::End,
        };
        let side = side.map(|s| match s {
            A::Start => start(self.around),
            A::End => start(!self.around),
            A::SelfStart => start(kid[self.axis]),
            A::SelfEnd => start(!kid[self.axis]),
            A::Left => start(self.left.unwrap_or(self.around)),
            A::Right => start(self.left.map_or(self.around, |l| !l)),
            A::FlexStart => A::Start,
            A::FlexEnd => A::End,
            s => s,
        });
        Stance {
            side,
            safe: is_safe.then_some(self.around != self.back),
        }
    }
    /// The same for how things are spread over the room they leave. Where more
    /// than that is taken, nothing is spread.
    pub fn content(
        self,
        side: Option<AlignContent>,
        is_safe: bool,
        left: f32,
    ) -> Option<AlignContent> {
        use AlignContent as C;
        let start = |back: bool| match back == self.back {
            true => C::Start,
            false => C::End,
        };
        Some(match side? {
            _ if is_safe && left < 0.0 => start(self.around),
            C::SpaceBetween | C::SpaceAround | C::SpaceEvenly if left < 0.0 => start(self.around),
            C::Start => start(self.around),
            C::End => start(!self.around),
            C::Left => start(self.left.unwrap_or(self.around)),
            C::Right => start(self.left.map_or(self.around, |l| !l)),
            C::FlexStart => C::Start,
            C::FlexEnd => C::End,
            s => s,
        })
    }
}

impl Flow {
    /// Where the line of a box is that others stand on with theirs, from its left
    /// or its upper edge, and whether it goes with those that keep to the right
    /// or the lower end. What has none in that direction has one made from its
    /// edges.
    pub(crate) fn stands_on(
        &self,
        id: Id,
        got: &Got,
        axis: usize,
        is_last: bool,
        around: &Look,
    ) -> (bool, f32) {
        let look = &self.node(id).look;
        let size = got.size[axis];
        let is_own = look.mode.block() == axis;
        let look = if is_own { look } else { around };
        let back = Self::turned(look)[axis];
        let line = if is_last { got.last } else { got.first };
        let near = match line.filter(|_| is_own) {
            Some(x) if back => size - x,
            Some(x) => x,
            None => size * made_line(around, axis),
        };
        (back != is_last, near)
    }
    /// The items of a flexible box or a grid, in the order they stand in, with
    /// bare text in blocks made for it.
    pub(crate) fn track_items(&mut self, id: Id) -> Rc<[Id]> {
        if self.node(id).look.skips_contents {
            return Rc::default();
        }
        if let Some(b) = &self.node(id).boxes {
            return b.clone();
        }
        let kids = self.node(id).kids.clone();
        let look = self.node(id).look.clone();
        let title = self.title_of(id);
        let mut out = Vec::new();
        let mut text: Vec<Id> = Vec::new();
        let done = |flow: &mut Flow, text: &mut Vec<Id>, out: &mut Vec<Id>| {
            if text.iter().any(|&k| !flow.is_blank(k)) {
                out.push(flow.wrap(id, look.anonymous_block(), text));
            }
            text.clear();
        };
        for &k in kids.iter() {
            // Text before and after what is taken out is not one text.
            if Some(k) == title || self.node(k).look.is_out() {
                done(self, &mut text, &mut out);
                continue;
            }
            let n = self.node(k);
            if matches!(n.kind, Kind::Text(_) | Kind::Break | Kind::MayBreak) {
                text.push(k);
                continue;
            }
            done(self, &mut text, &mut out);
            if n_is_plain(self, k) {
                // Items are blocks, whatever they would be elsewhere.
                out.push(self.wrap(id, look.anonymous_block(), &[k]));
                continue;
            }
            out.push(k);
        }
        done(self, &mut text, &mut out);
        let order = |flow: &Flow, k: Id| flow.node(k).look.tracks.as_ref().map_or(0, |t| t.order);
        out.sort_by_key(|&k| order(self, k));
        let out: Rc<[Id]> = out.into();
        self.node_mut(id).boxes = Some(out.clone());
        out
    }
    /// Where a box placed by hand stands in a flexible box or a grid, as if it
    /// were the only item.
    pub(crate) fn still_in_tracks(&self, id: Id, kid: Id) -> [Stance; 2] {
        let look = &self.node(id).look;
        let kid = &self.node(kid).look;
        let none = Rc::<Tracks>::default();
        let t = look.tracks.as_ref().unwrap_or(&none);
        let own = kid.stands_at();
        let safe = kid.tracks.as_ref().map_or([false; 2], |t| t.safe.own);
        let all = [t.justify_items, t.align_items];
        let mut ways = [look.mode.line(), look.mode.block()];
        let is_column = look.display.is_flex()
            && matches!(
                t.direction,
                FlexDirection::Column | FlexDirection::ColumnReverse
            );
        if is_column {
            ways.swap(0, 1);
        }
        let back = self.ways_back(look);
        let mut out = [Stance::default(); 2];
        for i in 0..2 {
            let axis = ways[i];
            let way = Way::new(look, axis, back[axis]);
            let mut s = if i == 0 && look.display.is_flex() {
                let side = way.content(t.justify_content, false, 0.0);
                Stance {
                    side: match side {
                        Some(AlignContent::End) => Some(AlignItems::End),
                        Some(
                            AlignContent::Center
                            | AlignContent::SpaceAround
                            | AlignContent::SpaceEvenly,
                        ) => Some(AlignItems::Center),
                        _ => None,
                    },
                    safe: t.safe.content[0].then_some(way.around != way.back),
                }
            } else {
                let is_safe = if own[i].is_some() {
                    safe[i]
                } else {
                    t.safe.items[i]
                };
                let side = AlignItems::alone(AlignItems::of(own[i], all[i]));
                let side = match Self::lanes_back(look)[i] {
                    // Items begin at the other end there, and so does this one.
                    true => side.map_or(Some(AlignItems::FlexEnd), |s| Some(s.the_other_way())),
                    false => side,
                };
                way.stance(side, is_safe, Self::turned(kid))
            };
            if way.back {
                s = s.mirrored();
            }
            out[axis] = s;
        }
        out
    }
    /// Turns a box placed by hand to where it wants to stand by itself among
    /// the blocks it would be in. That box around it gives it the length of a
    /// line, and across lines only the edge where it would begin. Tells the
    /// side of the page the lines go along, where they begin from the left or
    /// the top, seen from the corner that `still` is at, and how long they are.
    pub(crate) fn still_in_blocks(
        &self,
        id: Id,
        stances: &mut [Stance; 2],
    ) -> Option<(usize, f32, f32)> {
        let look = &self.node(id).look;
        let own = look.stands_at();
        let owner = self.node(id).place.still_in;
        // What a box of blocks says of all that is in it goes along lines only.
        let all = match owner {
            PAGE => None,
            _ => self.node(owner).look.tracks.as_ref(),
        };
        let all = all.and_then(|t| Some((t.justify_items?, t.safe.items[0])));
        if owner == PAGE || (own == [None; 2] && all.is_none()) {
            return None;
        }
        let safe = look.tracks.as_ref().map_or([false; 2], |t| t.safe.own);
        let n = self.node(owner);
        let mut out = None;
        for (i, axis) in [n.look.mode.line(), n.look.mode.block()]
            .into_iter()
            .enumerate()
        {
            let of_all = all.filter(|_| i == 0 && own[0].is_none());
            let side = AlignItems::of(own[i], of_all.map(|a| a.0));
            let side = AlignItems::alone(side);
            let is_safe = of_all.map_or(safe[i], |a| a.1);
            // Which column it would be in is not known here.
            if side.is_none() || (i == 0 && n.look.columns.is_some()) {
                continue;
            }
            let way = Way::of(&n.look, axis);
            let s = way.stance(side, is_safe, Self::turned(look));
            stances[axis] = if way.back { s.mirrored() } else { s };
            if i == 0 {
                let p = &n.place;
                let (a, b) = [(3, 1), (0, 2)][axis];
                let frame = p.frame(n.look.mode);
                let edge = frame[a] + frame[b] + p.padding[a] + p.padding[b];
                let line = (p.size[axis] - edge).max(0.0);
                out = Some((axis, if way.back { -line } else { 0.0 }, line));
            }
        }
        out
    }
}
/// A box that would run along lines anywhere else.
fn n_is_plain(flow: &Flow, id: Id) -> bool {
    let n = flow.node(id);
    matches!(n.kind, Kind::Box) && n.look.display == Display::Inline
}
/// Where the line is that a box without one is taken to stand on beside others
/// in a box like this, as a share of its size from the left or the top.
pub(crate) fn made_line(around: &Look, axis: usize) -> f32 {
    match (made_below(around), axis, around.font.turned()) {
        (0.0, 1, _) | (0.0, _, Turned::Upward) => 1.0,
        (below, _, _) => below,
    }
}
/// How much of a box without a line of its own is below the line of text it is
/// in, as a share of its size.
pub(crate) fn made_below(around: &Look) -> f32 {
    match (around.mode.vertical, around.font.turned()) {
        (false, _) | (_, Turned::Upward | Turned::Sideways) => 0.0,
        _ => 0.5,
    }
}
