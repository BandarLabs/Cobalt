//! How narrow and how wide a box can be by what is in it.

use crate::block::acts_auto_across;
use crate::lines::Item;
use crate::style::{
    AlignContent, AlignItems, Breaks, Display, FlexDirection, FlexWrap, Mode, RubyOverhang, Which,
};
use crate::text::{self, Kind as Piece_};
use crate::tracks::is_share;
use crate::{Ask, Done, Edges, Flow, Id, Kind, Len, Room, PAGE};

/// As wide as something is that has no end. Other sizes still count beside it.
const ENDLESS: f32 = 1.0e6;

impl Flow {
    /// The narrowest and the widest border box along an axis that the contents
    /// ask for. The size the style names does not count here.
    pub(crate) fn wide(&mut self, id: Id, axis: usize) -> [f32; 2] {
        if let Some(w) = self.node(id).wide[axis] {
            return w;
        }
        // Those that share out room among tracks take more of the stack.
        let look = &self.node(id).look;
        let display = self.layout_display(id);
        let by = match display.is_grid() || display.is_flex() || look.columns.is_some() {
            true => 3,
            false => 1,
        };
        let before = match self.node(id).done() {
            Some(Done::ByItself(ask, _)) => Some(ask),
            _ => None,
        };
        let w = self.deeper(by, |flow| flow.wide_now(id, axis));
        if !self.cut {
            self.node_mut(id).wide[axis] = Some(w);
            self.gain();
        }
        // It was laid out to be shown, and to be measured it may have been laid
        // out once more in another way. Whoever asks does not know of that.
        if let Some(ask) = before {
            let is_as_it_was =
                matches!(self.node(id).done(), Some(Done::ByItself(a, _)) if a == ask);
            if !is_as_it_was && !self.cut {
                self.by_itself(id, ask);
            }
        }
        w
    }
    fn wide_now(&mut self, id: Id, axis: usize) -> [f32; 2] {
        let look = self.node(id).look.clone();
        let e = self.edges(id, None);
        let inner = e.inner_along(axis);
        let ask = |room: Room| {
            let mut rooms = [Room::Most; 2];
            rooms[axis] = room;
            Ask {
                known: [None; 2],
                room: rooms,
                whole: [None; 2],
                own: false,
                lift: 0.0,
                loose: false,
            }
        };
        if matches!(self.node(id).kind, Kind::Replaced(_)) {
            let mut a = ask(Room::Most);
            // A height that is named says how wide it is.
            let other = 1 - axis;
            let whole = self.known_height(id, other);
            a.known[other] = self.named_own(id, other, whole, &e);
            if a.known[other].is_none() && whole.is_some() && self.is_stretched(id, other) {
                a.known[other] = whole.map(|w| w - e.margin_along(other));
            }
            let mut size = self.replaced(id, a).size;
            if a.known[other].is_none() && look.is_resized(Which::Own, other) {
                let own = self.resized(id, Which::Own, other, size[other], whole, &e);
                a.known[other] = Some(own);
                size = self.replaced(id, a).size;
            }
            // Limits on the height count as well: a logo of 600 pixels that may
            // be 140 high does not ask for the width of the whole file.
            let [low, high] =
                [look.min[other], look.max[other]].map(|l| match crate::block::is_by_contents(l) {
                    true => self.replaced(id, ask(Room::Most)).size[other],
                    false => self.named(id, l, other, whole, &e).unwrap_or(f32::NAN),
                });
            let held = size[other].min(high).max(low);
            if held != size[other] {
                a.known[other] = Some(held);
                size = self.replaced(id, a).size;
            }
            let w = size[axis];
            // One that is a share of what is around it may get as small as that
            // does.
            let shrinks = [look.size[axis], look.max[axis]]
                .iter()
                .any(|l| is_share(*l));
            return [if shrinks { inner.min(w) } else { w }, w];
        }
        // The tracks of a grid have a size without anything in them.
        let display = self.layout_display(id);
        let is_bare = display.is_grid() && look.instead[axis] == 0.0;
        if (look.ignores_contents[axis] || look.skips_contents) && !is_bare {
            // Columns have a width without anything in them.
            if let (Some((count, width)), true) = (look.columns, look.instead[axis] == 0.0) {
                let gap = self.len(look.gap[1], Some(0.0)).unwrap_or(look.font.size);
                let n = f32::from(count.unwrap_or(1).max(1));
                let all = width.unwrap_or(0.0) * n + gap * (n - 1.0);
                let along = axis == look.mode.line();
                return [inner, inner + if along { all } else { 0.0 }];
            }
            return [inner + look.instead[axis]; 2];
        }
        // Lines that go the other way than those around are as long as they
        // will be, or it would be asked how wide it is with all in one line.
        let mut lined = [None; 2];
        let up = self.node(id).parent;
        if look.mode.line() != axis && up != PAGE && self.node(up).look.mode.line() == axis {
            let whole = self.known_height(id, 1 - axis);
            lined[1 - axis] = Some(self.length_across(id, 1 - axis, whole));
        }
        let ask = |room: Room| Ask {
            known: lined,
            ..ask(room)
        };
        if look.display.is_table() && axis == look.mode.line() {
            return self.table_wide(id);
        }
        if display.is_grid() && look.mode.line() == axis {
            return self.grid_wide(id);
        }
        if display.is_flex() && look.mode.line() == axis {
            return self.flex_wide(id);
        }
        if display.is_flex() || display.is_grid() {
            let most = self.size_of(id, ask(Room::Most)).size[axis];
            let least = self.size_of(id, ask(Room::Least)).size[axis];
            return [least.min(most), most.max(least)];
        }
        if look.mode.line() != axis || look.display.is_table() {
            let s = self.size_of(id, ask(Room::Most)).size[axis];
            return [s, s];
        }
        if self.is_formula(id) {
            return self.formula_wide(id).map(|w| w + inner);
        }
        let kids = self.flow_boxes(id);
        // What comes before a title and after it is on the same line.
        let title = self.title_of(id);
        let kids = match title {
            Some(t) => kids.iter().copied().filter(|&k| k != t).collect(),
            None => kids,
        };
        let [mut least, mut most] = match look.columns {
            Some(columns) => self.wide_columns(id, &kids, axis, columns),
            None => self.wide_kids(id, &kids, axis),
        };
        // It stands over all columns there are.
        if let Some(t) = title {
            let own = self.wide_outside(t, axis);
            (least, most) = (least.max(own[0]), most.max(own[1]));
        }
        [least + inner, most + inner]
    }
    /// The same for what is in columns. What goes over all of them asks for its
    /// own room once, and not for that in each column.
    fn wide_columns(
        &mut self,
        id: Id,
        kids: &[Id],
        axis: usize,
        (count, width): (Option<u16>, Option<f32>),
    ) -> [f32; 2] {
        let look = self.node(id).look.clone();
        let (mut own, mut over) = (Vec::new(), [0.0f32; 2]);
        for &k in kids {
            match self.wide_over(k, axis, look.mode, 0) {
                Some(w) => over = [over[0].max(w[0]), over[1].max(w[1])],
                None => own.push(k),
            }
        }
        let [mut least, mut most] = self.wide_kids(id, &own, axis);
        let gap = self.len(look.gap[1], Some(0.0)).unwrap_or(look.font.size);
        let n = f32::from(count.unwrap_or(1).max(1));
        match width {
            // There are fewer columns where there is no room for as many.
            Some(w) => (least, most) = (least.min(w), most.max(w)),
            None => least = least * n + gap * (n - 1.0),
        }
        most = most * n + gap * (n - 1.0);
        [least.max(over[0]), most.max(over[1])]
    }
    /// The same for something that goes over all columns, or a block with nothing
    /// else in it than one that does.
    fn wide_over(&mut self, id: Id, axis: usize, mode: Mode, deep: usize) -> Option<[f32; 2]> {
        let n = self.node(id);
        let look = &n.look;
        if look.is_out() || look.floats() || self.is_inline(id) || deep > 64 {
            return None;
        }
        if look.column_span_all {
            return Some(self.wide_outside(id, axis));
        }
        if self.is_closed(id, mode) || look.holds_fixed || !look.size[axis].is_auto() {
            return None;
        }
        let mut kids = n.kids.iter().copied().filter(|&k| !self.is_blank(k));
        let only = kids.next()?;
        if kids.next().is_some() {
            return None;
        }
        let w = self.wide_over(only, axis, mode, deep + 1)?;
        let e = self.edges(id, None);
        let edges = e.margin_along(axis) + e.inner_along(axis);
        Some(w.map(|w| w + edges))
    }
    /// How much a box that is as wide as its contents grows by what its edges
    /// take of a room that is known. Without that, shares of it are nothing.
    pub(crate) fn by_shares(&self, id: Id, axis: usize, e: &Edges) -> f32 {
        let look = &self.node(id).look;
        let (a, b) = [(3, 1), (0, 2)][axis];
        match is_share(look.padding[a]) || is_share(look.padding[b]) {
            true => e.inner_along(axis) - self.edges(id, None).inner_along(axis),
            false => 0.0,
        }
    }
    /// How high the box around one is, where the styles alone tell that: shares
    /// of it are known before anything is laid out. Where lines are vertical it
    /// is how far that box goes across the page.
    pub(crate) fn known_height(&self, id: Id, axis: usize) -> Option<f32> {
        if self.node(id).look.is_out() {
            return None;
        }
        // In a grid they are shares of an area. That is as high as the grid for a
        // drawing that is alone in it and has a shape only.
        let up = self.node(id).parent;
        if up != PAGE && self.node(up).look.display.is_grid() {
            let has_size = !matches!(&self.node(id).kind,
                Kind::Replaced(natural) if natural.size == [None; 2]);
            if has_size || !self.is_all_of_grid(id) {
                return None;
            }
        }
        // Shares of shares, up to one that is so many pixels high.
        let mut shares = Vec::new();
        let mut at = self.node(id).parent;
        let mut whole = loop {
            if at == PAGE || shares.len() > 16 {
                return None;
            }
            let n = self.node(at);
            // A block within a box of a line has its share of what is around that.
            let is_passed = matches!(n.kind, Kind::Anonymous)
                || (matches!(n.kind, Kind::Box) && n.look.display == Display::Inline);
            let told = self.told.get(&at).and_then(|t| t[axis]);
            if let Some(h) = told {
                break h - self.edges(at, None).inner_along(axis);
            }
            if !is_passed {
                // How far a box goes along its lines is up to more than styles.
                if axis == 0 && !n.look.mode.vertical {
                    return None;
                }
                let e = self.edges(at, None);
                match n.look.size[axis] {
                    Len::Px(_) => {
                        let h = self.named_held(at, axis, None, &e)?;
                        break h - e.inner_along(axis);
                    }
                    _ if n.look.is_out() || !self.is_all_of_grid(at) => return None,
                    l if is_share(l) => shares.push((at, e)),
                    _ if self.fills(at, axis) => shares.push((at, e)),
                    _ => return None,
                }
            }
            at = n.parent;
        };
        for (id, e) in shares.into_iter().rev() {
            let (least, most) = self.firm_limits(id, axis, Some(whole), &e);
            let own = match is_share(self.node(id).look.size[axis]) {
                true => self.named_own(id, axis, Some(whole), &e)?,
                false => whole - e.margin_along(axis),
            };
            whole = own.min(most).max(least) - e.inner_along(axis);
        }
        Some(whole.max(0.0))
    }
    /// Whether what is around a box is no grid, or one whose only area it has.
    fn is_all_of_grid(&self, id: Id) -> bool {
        let up = self.node(id).parent;
        if up == PAGE || !self.node(up).look.display.is_grid() {
            return true;
        }
        let n = self.node(up);
        let sides = n.look.tracks.as_ref().and_then(|t| t.align_content);
        n.kids.len() == 1 && matches!(sides, None | Some(AlignContent::Stretch))
    }
    /// Whether a box is as high as the room in the one around it, where that is
    /// known.
    fn fills(&self, id: Id, axis: usize) -> bool {
        let look = &self.node(id).look;
        !look.is_resized(Which::Own, axis)
            && (look.size[axis] == Len::Stretch || self.is_stretched(id, axis))
    }
    /// Keeps how large its place makes a box that is placed by hand, for shares
    /// of that further in.
    pub(crate) fn tell(&mut self, id: Id, told: [Option<f32>; 2]) {
        let old = self.told.get(&id).copied();
        if old == Some(told) || (old.is_none() && told == [None; 2]) {
            return;
        }
        // Whoever goes by it has to be measured anew, and all up to here.
        let mut going = Vec::new();
        let mut work = vec![id];
        let mut left = self.nodes.len();
        while let Some(at) = work.pop() {
            let n = self.node(at);
            for &k in n.boxes.as_ref().unwrap_or(&n.kids).iter() {
                if left == 0 {
                    break;
                }
                left -= 1;
                let kid = self.node(k);
                let look = &kid.look;
                let is_passed = matches!(kid.kind, Kind::Anonymous)
                    || (matches!(kid.kind, Kind::Box) && look.display == Display::Inline);
                let has_share = look.size.iter().chain(&look.min).chain(&look.max);
                let goes = has_share.copied().any(is_share)
                    // Lines that go the other way are as long as that is.
                    || self.lies_across(k, n.look.mode)
                    || (matches!(kid.kind, Kind::Replaced(_)) && self.is_stretched(k, 1));
                if !look.is_out() && (is_passed || goes) {
                    going.push((k, goes));
                    work.push(k);
                }
            }
        }
        if !going.iter().any(|g| g.1) {
            self.told.remove(&id);
            return;
        }
        for (k, _) in going {
            self.node_mut(k).forget();
        }
        self.node_mut(id).forget();
        self.told.insert(id, told);
    }
    /// Whether an item is as high as the row it stands in.
    fn is_stretched(&self, id: Id, axis: usize) -> bool {
        let n = self.node(id);
        if n.parent == PAGE || !n.look.size[axis].is_auto() {
            return false;
        }
        let up = &self.node(n.parent).look;
        let own = n.look.tracks.as_ref().and_then(|t| t.align_self);
        let all = up
            .tracks
            .as_ref()
            .map(|t| (t.align_items, t.wrap, t.direction));
        let (items, wrap, direction) = all.unwrap_or_default();
        let (a, b) = [(3, 1), (0, 2)][axis];
        up.display.is_flex()
            && up.mode.line() != axis
            && wrap == FlexWrap::NoWrap
            && matches!(direction, FlexDirection::Row | FlexDirection::RowReverse)
            && matches!(AlignItems::of(own, items), None | Some(AlignItems::Stretch))
            && !n.look.margin[a].is_auto()
            && !n.look.margin[b].is_auto()
    }
    /// What hangs on a height by the styles alone has to be measured anew once
    /// that changes, though nothing in it did. So has what has lines that go
    /// the other way than those around it, which are as long as that has room
    /// for, and all there is in a box that `has_turned` its own.
    pub(crate) fn forget_shares_of(&mut self, id: Id, has_turned: bool) {
        let mut work = vec![id];
        while let Some(at) = work.pop() {
            let (kids, up) = (self.node(at).kids.clone(), self.node(at).look.display);
            let vertical = self.node(at).look.mode.vertical;
            for &k in kids.iter() {
                let n = self.node(k);
                let look = &n.look;
                let hangs = |l: Len| is_share(l) || l == Len::Stretch;
                let goes_on = matches!(n.kind, Kind::Anonymous)
                    || look.display == Display::Inline
                    || look.size.iter().any(|l| hangs(*l))
                    || (look.size.iter().any(|l| l.is_auto()) && up.is_flex());
                let has_limits = look.min.iter().chain(&look.max).any(|l| hangs(*l));
                let is_across = has_turned || look.mode.vertical != vertical;
                if matches!(n.kind, Kind::Text(_)) || !(goes_on || has_limits || is_across) {
                    continue;
                }
                self.forget_wide(k);
                if goes_on {
                    work.push(k);
                }
            }
        }
    }
    /// The boxes that were made for one are measured with it.
    fn forget_wide(&mut self, id: Id) {
        let mut work = vec![id];
        while let Some(at) = work.pop() {
            let n = self.node_mut(at);
            n.wide = [None; 2];
            // Its limits may be by its contents, so it is laid out by that too.
            n.done = None;
            n.asked = None;
            if let Some(r) = &n.rare {
                work.extend(r.made.iter().filter(|m| **m != at));
            }
        }
    }
    /// The size of a box with its margins, as it counts for the one around it.
    pub(crate) fn wide_outside(&mut self, id: Id, axis: usize) -> [f32; 2] {
        self.wide_around(id, axis).map(|w| w.max(0.0))
    }
    /// The same where margins may take away more than there is, as they do from
    /// the other items of a row.
    pub(crate) fn wide_around(&mut self, id: Id, axis: usize) -> [f32; 2] {
        let look = self.node(id).look.clone();
        let e = self.edges(id, None);
        let margin = e.margin_along(axis);
        // A share of what is not known yet says no more than `auto`.
        let shape = match acts_auto_across(look.size[axis], None) {
            true => self.shape_outside(id, axis, &e),
            false => None,
        };
        let named = match look.size[axis] {
            _ if shape.is_some() => None,
            Len::MinContent => Some(self.wide(id, axis)[0]),
            Len::MaxContent => Some(self.wide(id, axis)[1]),
            Len::Px(_) => self.named(id, look.size[axis], axis, None, &e),
            _ => None,
        };
        let is_shown = matches!(self.node(id).kind, Kind::Replaced(_));
        let [mut least, mut most] = match named {
            Some(w) if is_shown && is_share(look.max[axis]) => [e.inner_along(axis).min(w), w],
            Some(w) => [w, w],
            None => match shape {
                Some(w) => [self.past_shape(id, axis, w, None, &e); 2],
                None => {
                    let w = self.wide(id, axis);
                    // A share of what is not known yet can be nothing.
                    let share = matches!(look.size[axis], Len::Part(_) | Len::Math(_));
                    match share && is_shown {
                        true => [0.0, w[1]],
                        false => w,
                    }
                }
            },
        };
        if look.is_resized(Which::Own, axis) {
            [least, most] = [least, most].map(|w| self.resized(id, Which::Own, axis, w, None, &e));
            (least, most) = (least.min(most), most.max(least));
        }
        let mut limits = self.bounds(id, axis, None, &e);
        if is_share(look.min[axis]) {
            // Of a least size only the share is nothing, not what is added to it.
            let least = self.named(id, look.min[axis], axis, Some(0.0), &e);
            limits.0 = limits.0.max(least.unwrap_or(0.0));
            limits.1 = limits.1.max(limits.0);
        }
        let (low, high) = match look.ratio.is_some() {
            true => {
                let whole = self.known_height(id, 1 - axis);
                self.held_by_shape(id, axis, limits, [None, whole], &e)
            }
            false => limits,
        };
        // What fits the contents is, where there is no room, as narrow as they
        // can be.
        let (mut low_least, mut high_least) = (low, high);
        if look.min[axis] == Len::FitContent || look.max[axis] == Len::FitContent {
            let narrow = self.wide(id, axis)[0];
            if look.min[axis] == Len::FitContent {
                low_least = self.resized(id, Which::Least, axis, narrow, None, &e);
            }
            if look.max[axis] == Len::FitContent {
                high_least = self.resized(id, Which::Most, axis, narrow, None, &e);
            }
        }
        least = least.min(high_least).max(low_least);
        most = most.min(high).max(low);
        if look.display.is_table() && axis == look.mode.line() {
            // It is never narrower than its columns can be.
            let narrow = self.wide(id, axis)[0];
            (least, most) = (least.max(narrow), most.max(narrow));
            // One that does not look into its rows and is a share of what is
            // around it takes all the room it can get.
            if is_share(look.size[axis]) && crate::table::is_fixed(&look, axis) {
                most = most.max(ENDLESS);
            }
        }
        [least + margin, most + margin]
    }
    /// How wide a box is by its shape and by a height that is named or that of
    /// the row it is stretched over, as far as the styles alone tell.
    fn shape_outside(&mut self, id: Id, axis: usize, e: &Edges) -> Option<f32> {
        let look = self.node(id).look.clone();
        let r = look.ratio?;
        let other = 1 - axis;
        let whole = self.known_height(id, other);
        if let Some(w) = self.shaped(id, axis, whole, e) {
            return Some(w);
        }
        if matches!(self.node(id).kind, Kind::Replaced(_)) || !self.is_stretched(id, other) {
            return None;
        }
        let (least, most) = self.firm_limits(id, other, whole, e);
        let h = (whole? - e.margin_along(other)).min(most).max(least);
        let is_whole = look.border_box && !r.1;
        Some(crate::block::across_ratio(h, r.0, axis, is_whole, e))
    }
    fn wide_kids(&mut self, id: Id, kids: &[Id], axis: usize) -> [f32; 2] {
        let (mut least, mut most) = (0.0f32, 0.0f32);
        let mut floats = 0.0;
        let mut i = 0;
        while i < kids.len() {
            let k = kids[i];
            let look = self.node(k).look.clone();
            i += 1;
            if look.is_out() {
                continue;
            }
            if look.floats() {
                let w = self.wide_outside(k, axis);
                least = least.max(w[0]);
                if look.clear.left || look.clear.right {
                    floats = 0.0;
                }
                floats += w[1];
                most = most.max(floats);
                continue;
            }
            if !self.is_inline(k) {
                let w = self.wide_outside(k, axis);
                least = least.max(w[0]);
                if look.clear.is_any() {
                    floats = 0.0;
                }
                match self.is_closed(k, self.node(id).look.mode) {
                    true => most = most.max(w[1] + floats),
                    false => most = most.max(w[1]),
                }
                continue;
            }
            let from = i - 1;
            while i < kids.len() {
                let look = &self.node(kids[i]).look;
                if !(look.is_out() || look.floats() || self.is_inline(kids[i])) {
                    break;
                }
                i += 1;
            }
            let w = self.wide_lines(id, &kids[from..i], axis, floats);
            least = least.max(w[0]);
            most = most.max(w[1]);
        }
        [least, most]
    }
    /// The widest of some letters of a text.
    fn widest_letter(&self, id: Id, from: u32, to: u32) -> f32 {
        let n = self.node(id);
        let Kind::Text(text) = &n.kind else {
            return 0.0;
        };
        let part = text.get(from as usize..to as usize).unwrap_or("");
        let (mut at, mut widest) = (0, 0.0f32);
        // A letter goes with its marks.
        while let Some(rest) = part.get(at..).filter(|r| !r.is_empty()) {
            let end = crate::clusters::end(rest).max(1);
            let Some(one) = rest.get(..end) else { break };
            widest = widest.max(text::width(&*self.fonts, &n.look.font, one));
            at += end;
        }
        widest
    }
    fn wide_lines(&mut self, id: Id, kids: &[Id], axis: usize, mut floats: f32) -> [f32; 2] {
        let owner = self.node(id).look.clone();
        // Shares are of nothing as long as nobody knows of what.
        let indent = self.len(owner.indent, Some(0.0)).unwrap_or(0.0);
        // That of the first line, of one after a break and of the others.
        let [indent, broken, others] = [
            owner.indents(true, false),
            owner.indents(false, true),
            owner.indents(false, false),
        ]
        .map(|is| if is { indent } else { 0.0 });
        let mut most = 0.0f32;
        // What cannot be parted so far, and the line as a whole.
        let mut word = Unparted::new(indent);
        let mut line = indent;
        let mut space = 0.0;
        let mut starts = true;
        let mut held = 0.0;
        let (mut last, mut wraps) = ([None; 2], false);
        // Nothing came yet since a space where the line may end.
        let mut is_spaced = false;
        // The text that ends right here, and where.
        let mut beside: Option<(Id, u32)> = None;
        let items = self.items(kids);
        // Tabs, by the item they are, and how far small text goes over blanks
        // that come right after it; see the lines themselves.
        let (mut tabs, mut over_blanks) = (Vec::new(), 0.0);
        for (index, &item) in items.iter().enumerate() {
            if !matches!(item, Item::Open(_) | Item::Close(_) | Item::Text(..)) {
                (beside, is_spaced) = (None, false);
            }
            match item {
                Item::Open(k) | Item::Close(k) => {
                    let is_end = matches!(item, Item::Close(_));
                    if is_end {
                        wraps = self.wraps_after(k);
                    }
                    // Words may be parted there that may be parted anywhere.
                    let parts = last[1].is_some() && self.cuts_around(k)[1];
                    if parts && !is_end {
                        word.may_part(false, 0.0);
                    }
                    let mode = self.node(k).look.mode;
                    let e = self.edges(k, None);
                    let (m, inner) = (mode.sides(e.margin), mode.sides(e.inner()));
                    let w = match item {
                        Item::Open(_) => m.start + inner.start,
                        _ => m.end + inner.end,
                    };
                    is_spaced &= matches!(item, Item::Close(_));
                    match is_spaced {
                        // It does not go along with what comes next.
                        true => word.add_end(w),
                        false => word.wide += w,
                    }
                    line += w;
                    if w != 0.0 {
                        beside = None;
                    }
                    if parts && is_end {
                        word.may_part(false, 0.0);
                    }
                }
                Item::Text(k, at) => {
                    let all = self.pieces(k);
                    let mut p = all[at as usize];
                    let is_within = at > 0 && at as usize + 1 < all.len();
                    if self.is_tab(k, p.from) {
                        let x = line + space + over_blanks;
                        p.width = text::tab(&*self.fonts, &self.node(k).look, &owner, x);
                        tabs.push((index, p.width));
                    } else if over_blanks > 0.0 && !self.is_blank_piece(k, p) {
                        over_blanks = 0.0;
                    }
                    if p.kind != Piece_::Word {
                        last = [None; 2];
                    }
                    is_spaced &= p.kind == Piece_::Space;
                    let look = self.node(k).look.clone();
                    let mut near = 0.0;
                    if let (Some(b), true) = (beside.filter(|_| !starts), at == 0) {
                        let more = self.nearness(b, k);
                        // A space at the end of a line goes, and with it goes
                        // how near it was.
                        match p.kind == Piece_::Space && look.space.collapse {
                            true => near = more,
                            false => {
                                line += more;
                                if space == 0.0 {
                                    word.wide += more;
                                }
                            }
                        }
                    }
                    beside = Some((k, p.to));
                    match p.kind {
                        Piece_::Break => {
                            word.next_line();
                            most = most.max(line + floats);
                            (line, space, held) = (broken, 0.0, 0.0);
                            starts = true;
                        }
                        Piece_::Space => {
                            if look.space.collapse {
                                if look.space.wrap && held > 0.0 {
                                    word.may_part(is_within, std::mem::take(&mut held));
                                }
                                if starts || space > 0.0 {
                                    continue;
                                }
                                space = p.width + near;
                                // One that ends the text takes no room, so it
                                // is up to what comes next.
                                if !look.space.wrap {
                                    held = space;
                                    continue;
                                }
                            } else {
                                line += space + p.width;
                                space = 0.0;
                            }
                            if look.space.wrap && look.space.break_spaces {
                                word.wide += p.width;
                                word.may_part(is_within, 0.0);
                            } else if look.space.wrap {
                                word.may_part(is_within, p.width);
                                is_spaced = look.space.collapse && word.before.is_none();
                            } else {
                                word.wide += p.width;
                            }
                        }
                        Piece_::Word => {
                            let splits = (p.splits && look.space.wrap)
                                || (at == 0
                                    && self.parts_before(if wraps { last } else { [None; 2] }, k));
                            let is_soft = last[1] == Some('\u{ad}');
                            last = self.letters_before(k, p.to);
                            wraps = look.space.wrap;
                            word.wide += std::mem::take(&mut held);
                            if splits {
                                if is_soft {
                                    word.wide += text::hyphen(&*self.fonts, &look);
                                }
                                word.may_part(at > 0, 0.0);
                            }
                            let cuts = look.space.wrap
                                && (look.cut_words.1 || look.breaks == Breaks::Anywhere);
                            if cuts {
                                let letter = self.widest_letter(k, p.from, p.to);
                                word.add_letters(p.width, letter.min(p.width));
                            } else {
                                let ends = match look.space.wrap {
                                    true => self.syllables(k, p.from, p.to),
                                    false => Vec::new(),
                                };
                                let mut from = p.from;
                                for end in ends {
                                    word.wide += self.width_of(k, from, end)
                                        + text::hyphen(&*self.fonts, &look);
                                    word.may_part(true, 0.0);
                                    from = end;
                                }
                                word.wide += match from == p.from {
                                    true => p.width,
                                    false => self.width_of(k, from, p.to),
                                };
                                word.has_letters = true;
                            }
                            line += space + p.width;
                            (space, starts) = (0.0, false);
                        }
                    }
                }
                Item::Atom(k) => {
                    word.wide += std::mem::take(&mut held);
                    let before = std::mem::take(&mut last);
                    let w = self.wide_outside(k, axis);
                    let ruby = self.ruby_of(k);
                    let letters = ruby.map(|r| self.letters_around(r.1));
                    let may_end = match letters {
                        Some((Some(first), _)) if before[1].is_some() && wraps => {
                            let look = self.node(k).look.clone();
                            text::may_split(&look, before, first)
                        }
                        _ => !text::keeps(before[1]),
                    };
                    // The first thing on a line stays with how far that is moved in.
                    if owner.space.wrap && may_end && !starts {
                        word.may_part(false, 0.0);
                    }
                    word.wide += w[0];
                    last = letters.map_or([None; 2], |l| l.1);
                    let is_said = last[1].is_some();
                    if is_said {
                        wraps = owner.space.wrap;
                    }
                    if owner.space.wrap && !(is_said && self.is_text_next(&items[index + 1..])) {
                        word.may_part(false, 0.0);
                    }
                    let mut over = [0.0; 2];
                    if ruby.is_some() && self.node(k).look.ruby_overhang == RubyOverhang::Spaces {
                        let right = line + space + w[1];
                        over = self.space_overhang(k, axis, &items, index, &tabs, right);
                        if starts {
                            over[0] = 0.0;
                        }
                    }
                    over_blanks = over[1];
                    line += space + w[1] - over[0] - over[1];
                    (space, starts) = (0.0, false);
                }
                Item::Float(k) => {
                    let w = self.wide_outside(k, axis);
                    word.least = word.least.max(w[0]);
                    // One that goes below others does not stand beside them.
                    if self.node(k).look.clear.is_any() {
                        most = most.max(line + floats);
                        floats = 0.0;
                    }
                    floats += w[1];
                }
                Item::Out(_) => {}
                Item::Break(_) => {
                    word.next_line();
                    most = most.max(line + floats);
                    (line, space, held) = (broken, 0.0, 0.0);
                    starts = true;
                }
                Item::MayBreak => word.may_part(false, 0.0),
                Item::Block(k) => {
                    word.next_line();
                    most = most.max(line + floats);
                    (line, space, held) = (0.0, 0.0, 0.0);
                    starts = true;
                    let w = self.wide_outside(k, axis);
                    word.least = word.least.max(w[0]);
                    most = most.max(w[1]);
                }
            }
        }
        word.next_line();
        most = most.max(line + floats);
        if others > 0.0 && word.least > 0.0 {
            // The longest word may be on any line.
            word.least += others;
            most = most.max(word.least);
        }
        [word.least, most]
    }
}

/// What of a line cannot be parted so far, for the least width of lines.
///
/// A first line that begins far before its box has room there, and takes as
/// many words of a text as go into it. That is how pages hide the words of a
/// button.
struct Unparted {
    /// Where it ends, from where the lines begin.
    wide: f32,
    has_letters: bool,
    /// Where it began, as long as the first line has room before the box, and
    /// whether there is anything before it in that line.
    before: Option<(f32, bool)>,
    /// The one before it.
    parted: f32,
    /// The widest one so far.
    least: f32,
}
impl Unparted {
    fn new(indent: f32) -> Unparted {
        Unparted {
            wide: indent,
            has_letters: false,
            before: (indent < 0.0).then_some((indent, false)),
            parted: 0.0,
            least: 0.0,
        }
    }
    /// The line may end here, before a space so wide. What comes after it in
    /// the same text may go on in the room before the box.
    fn may_part(&mut self, is_within: bool, space: f32) {
        self.has_letters = false;
        if self.before.is_some() && self.wide <= 0.0 {
            self.wide = if is_within { self.wide + space } else { 0.0 };
            self.before = is_within.then_some((self.wide, true));
            return;
        }
        let own = match self.before.take() {
            // It goes to the next line, since there is not room enough.
            Some((from, true)) => self.wide - from,
            _ => self.wide,
        };
        self.least = self.least.max(own);
        (self.parted, self.wide) = (own, 0.0);
    }
    /// What stays on the line of the word before.
    fn add_end(&mut self, more: f32) {
        self.parted += more;
        self.least = self.least.max(self.parted);
    }
    /// A word that may be parted between any two letters.
    fn add_letters(&mut self, all: f32, widest: f32) {
        let is_first = !std::mem::replace(&mut self.has_letters, true);
        if self.before.is_some() {
            if self.wide + all <= 0.0 {
                self.wide += all;
                return;
            }
            // What does not fit into the room goes to the next lines.
            (self.wide, self.before) = (widest, None);
        } else if is_first {
            // Borders and the like stay with the first letter.
            self.least = self.least.max(self.wide + widest);
            self.wide = widest;
        } else {
            self.wide = self.wide.max(widest);
        }
    }
    fn next_line(&mut self) {
        self.may_part(false, 0.0);
    }
}
