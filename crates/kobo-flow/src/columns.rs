//! Text in columns, in a simple form: what is in it is laid out as one long
//! column, which is then cut between blocks and lines.

pub(crate) mod cuts;
mod decoration;
mod flex;
mod kept;
mod nested;
pub(crate) mod pages;
pub(crate) mod rules;
mod seats;
pub(crate) mod sets;
mod spread;
mod strip;

use std::collections::HashMap;
use std::rc::Rc;

use crate::block::Run;
use crate::style::{Display, FlexDirection, FlexWrap, Mode, Overflow};
use crate::{text, Done, Flow, Fragment, Id, Kind};

pub(super) use seats::{may_grow, Row, Seat, Seats};

/// All boxes in a column set share a single list of breaks. Keeping the
/// unsliced size means percentages and absolute offsets still refer to the
/// entire containing block. Expand only the box being painted.
#[derive(Debug, Clone)]
pub(super) struct Slice {
    owner: Id,
    breaks: Rc<[[f32; 3]]>,
    start: f32,
    // Continuations follow the column set even if a positioned child
    // changes its own inline text direction.
    mode: Mode,
    // Inline step and fragmentainer height for overflow columns.
    continuation: Option<[f32; 2]>,
    // The columns around those, for overflow that goes on there: how many
    // stand beside each other, and where the last ones end.
    around: Option<(sets::Outer, usize, f32)>,
    // Logical ranges skipped at a break through a margin or gutter.
    trimmed: Rc<[[f32; 2]]>,
    // Repeated block-start and block-end space, and minimum extent of
    // the last fragment when it contains an oversized monolithic item.
    repeated: [f32; 3],
    // Nothing is repeated any more from there on.
    ends: f32,
    // A paragraph moved to satisfy widows still paints the rest
    // of its fragment up to the column edge.
    fill_lines: bool,
    // The head and the foot of a table that are seen once more in other
    // columns, and how far from where they stand that is.
    again: Rc<[(Id, [f32; 2])]>,
    // Starts of columns that something in it reaches out of, and how far.
    tall: Rc<[[f32; 2]]>,
}

/// Direct children have yet to be settled into physical coordinates.
/// Descendants already have physical positions relative to their parent.
/// Keep breaks in logical coordinates in either case.
#[derive(Clone, Copy, Default)]
struct Axes {
    mode: Mode,
    extent: f32,
    settled: bool,
}

impl Axes {
    fn in_box(mode: Mode, size: [f32; 2]) -> Self {
        Self {
            mode,
            extent: size[mode.block()],
            settled: true,
        }
    }
    fn offset(self, at: [f32; 2], size: f32) -> f32 {
        let y = at[self.mode.block()];
        if self.mode.vertical && self.mode.from_right {
            self.extent - y - size
        } else {
            y
        }
    }
    /// Relative positioning follows fragmentation. Only settled descendants
    /// already have their relative insets included in their coordinates.
    fn in_flow(self, mut at: [f32; 2], moved: [f32; 2], size: f32) -> f32 {
        if self.settled {
            let block = self.mode.block();
            at[block] -= moved[block];
        }
        self.offset(at, size)
    }
    fn delta(self, inline: f32, block: f32) -> [f32; 2] {
        let inline = if self.mode.reversed { -inline } else { inline };
        match (self.mode.vertical, self.mode.from_right) {
            (false, _) => [inline, block],
            (true, false) => [block, inline],
            (true, true) => [-block, inline],
        }
    }
}

impl Slice {
    fn first(&self) -> usize {
        self.breaks
            .partition_point(|b| b[0] <= self.start + 0.01)
            .saturating_sub(1)
    }

    fn piece(&self, axes: Axes, breaks: &[[f32; 3]], index: usize, first: usize) -> [f32; 3] {
        let [_, x, y] = self.breaks[first];
        let [at, dx, dy] = breaks[index];
        // A child may overflow into a column with no parent fragment.
        // That fragment's transform origin uses a zero-height border box.
        let start = if index == first { self.start } else { at };
        let end = self.start + axes.extent;
        let stop = if index < first {
            start
        } else {
            breaks.get(index + 1).map_or(end, |p| p[0].min(end))
        };
        let cut = self.trimmed.partition_point(|r| r[1] < stop - 0.01);
        let size = self
            .trimmed
            .get(cut)
            .filter(|r| r[0] < stop && r[1] >= stop - 0.01)
            .map_or(stop, |r| r[0])
            .max(start)
            - start;
        let before = if index > first && start < end && at < self.ends - 0.01 {
            self.repeated[0]
        } else {
            0.0
        };
        let after = if index >= first && stop < end - 0.01 && stop < self.ends - 0.01 {
            self.repeated[1]
        } else {
            0.0
        };
        let last = if index >= first && start < end && stop >= end - 0.01 {
            self.repeated[2]
        } else {
            0.0
        };
        let mut size = (size + before + after).max(last);
        if index >= first {
            // A box is as high as what is in it, even where that is higher than
            // the column. It has to go as far as that ends, though.
            let reach = self.tall.iter().find(|t| (t[0] - at).abs() < 0.01);
            if let (Some([_, by]), Some([_, high])) = (reach, self.continuation) {
                if start - at - before + size >= high + self.repeated[1].min(0.0) - 0.01 {
                    size += by;
                }
            }
        }
        if self.fill_lines && index >= first && stop < end - 0.01 {
            if let Some([_, high]) = self.continuation {
                size = size.max(high - (start - at));
            }
        }
        let [mut left, top] = axes.delta(dx - x, dy - y + start - self.start - before);
        if axes.mode.vertical && axes.mode.from_right {
            // Each continuation is anchored at its right edge.
            left += axes.extent - size;
        }
        [left, top, size]
    }
}

impl Flow {
    /// Physical offset from the unsplit border box and block size of each continuation.
    pub fn column_pieces(&self, id: Id) -> Vec<[f32; 3]> {
        let Some(slice) = self.slice(id) else {
            return Vec::new();
        };
        let axes = Axes::in_box(slice.mode, self.node(id).place.size);
        let end = slice.start + axes.extent;
        let first = slice.first();
        let mut pieces = Vec::new();
        for index in first..slice.breaks.len() {
            let piece = slice.piece(axes, &slice.breaks, index, first);
            if index == first
                && piece[2] == axes.extent
                && slice
                    .breaks
                    .get(index + 1)
                    .is_none_or(|b| b[0] >= end - 0.01)
            {
                return Vec::new();
            }
            let mut piece = piece;
            // An automatic block continuing across a forced inner break
            // covers the unused space up to the end of that column.
            if self.node(id).look.size[slice.mode.block()].is_auto()
                && self.slice(slice.owner).is_some()
                && slice
                    .breaks
                    .get(index + 1)
                    .is_some_and(|b| b[0] < end - 0.01)
            {
                if let Some([_, height]) = slice.continuation {
                    let inset = (slice.start - slice.breaks[index][0]).max(0.0);
                    piece[2] = piece[2].max(height - inset);
                }
            }
            pieces.push(piece);
            if slice
                .breaks
                .get(index + 1)
                .is_none_or(|b| b[0] >= end - 0.01)
            {
                break;
            }
        }
        pieces
    }

    /// The ancestor's border box in the column occupied by fragment `index`
    /// of a descendant. A positioned descendant may extend the column set.
    pub fn column_ancestor_piece(&self, ancestor: Id, child: Id, index: usize) -> Option<[f32; 3]> {
        let area = self.slice(ancestor)?;
        let slice = self.slice(child)?;
        if area.owner != slice.owner {
            return None;
        }
        let i = slice.first().checked_add(index)?;
        slice.breaks.get(i)?;
        let axes = Axes::in_box(area.mode, self.node(ancestor).place.size);
        let first = area.first();
        let mut piece = area.piece(axes, &slice.breaks, i, first);
        // A negative inset may put the first child fragment before any
        // parent content. Its empty ancestor starts with the child.
        if index == 0 && i < first {
            let [dx, dy] = axes.delta(0., slice.start - slice.breaks[i][0]);
            piece[0] += dx;
            piece[1] += dy;
        }
        Some(piece)
    }

    /// A positioned box can start in a column before its containing block.
    /// There is no block-axis overflow clip from that holder in those columns.
    /// Only return it when the entire box being painted is before its first
    /// fragment, leaving boxes spanning the boundary to the ordinary clip.
    pub fn absent_column_clip(&self, id: Id) -> Option<Id> {
        if !self.has_columns || !self.has_out {
            return None;
        }
        let node = self.node(id);
        let p = &node.place;
        let positioned = if node.look.is_out() { id } else { p.holder };
        if positioned == crate::PAGE || !self.node(positioned).look.is_out() {
            return None;
        }
        let slice = self.slice(positioned)?;
        let out = &self.node(positioned).place;
        let holder = out.holder;
        if holder == crate::PAGE || self.is_in_lines(id) || self.is_in_lines(holder) {
            return None;
        }
        let area = self.slice(holder)?;
        let block = area.mode.block();
        let overflow = self.node(holder).look.overflow;
        if slice.owner != area.owner
            || overflow[block] != Overflow::Clip
            || overflow[area.mode.line()] != Overflow::Visible
            || slice.first() >= area.first()
        {
            return None;
        }
        let size = p.size[block];
        let start = match self.slice(id) {
            Some(s) if s.owner == area.owner => s.start,
            Some(_) => return None,
            // An unsplit child is still relative to the positioned box.
            None => slice.start + Axes::in_box(area.mode, out.size).in_flow(p.at, p.moved, size),
        };
        let edge = area.breaks[area.first()][0];
        (start >= area.breaks[0][0] && start + size <= edge + 0.01).then_some(holder)
    }

    fn slice(&self, id: Id) -> Option<&Slice> {
        self.node(id).rare.as_ref()?.column_slice.as_ref()
    }

    /// The groups of a table that are there again in columns it goes on in,
    /// each with how far from its own place that is.
    pub fn column_repeats(&self, table: Id) -> &[(Id, [f32; 2])] {
        self.slice(table).map_or(&[][..], |s| &s.again[..])
    }

    /// The multicol containing the fragments of this box, if split.
    pub fn column_owner(&self, id: Id) -> Option<Id> {
        self.slice(id).map(|s| s.owner)
    }

    /// The static position is measured before a fragmented containing
    /// block is split. Undo the column displacement of an intervening
    /// positioned ancestor, preserving its own margins and insets.
    pub(super) fn static_origin(&self, inside: Id, from: Id) -> [f32; 2] {
        let origin = self.origin_in(inside, from);
        let [left, top] = self.column_shift(inside, from);
        [origin[0] - left, origin[1] - top]
    }

    /// How much farther a box is from one around it than it was before both
    /// went to their columns. That is nothing unless these are the same ones.
    pub fn column_shift(&self, mut inside: Id, from: Id) -> [f32; 2] {
        if from == crate::PAGE || from == inside {
            return [0.0; 2];
        }
        let Some(area) = self.slice(from) else {
            return [0.0; 2];
        };
        let base = |s: &Slice| s.breaks[s.first()];
        for _ in 0..self.nodes.len() {
            if inside == crate::PAGE || inside == from {
                break;
            }
            if let Some(child) = self.slice(inside).filter(|s| s.owner == area.owner) {
                let [_, x, y] = base(area);
                let [_, dx, dy] = base(child);
                let axes = Axes::in_box(area.mode, self.node(from).place.size);
                return axes.delta(dx - x, dy - y);
            }
            inside = self.node(inside).place.holder;
        }
        [0.0; 2]
    }

    /// A fixed box with the viewport as containing block stays whole,
    /// but its hypothetical position in an absolute box is in the fragment
    /// containing that point. A trailing point belongs to the last fragment.
    pub(super) fn fixed_static_point(&self, inside: Id, point: [f32; 2]) -> [f32; 2] {
        match inside == crate::PAGE || !self.node(inside).look.is_out() {
            true => point,
            false => self.point_in_columns(inside, point),
        }
    }
    /// Where a point in a box is once that went to its columns, still from where
    /// the box begins.
    pub(super) fn point_in_columns(&self, inside: Id, point: [f32; 2]) -> [f32; 2] {
        let Some(slice) = self.slice(inside) else {
            return point;
        };
        let axes = Axes::in_box(slice.mode, self.node(inside).place.size);
        let at = slice.start + axes.offset(point, 0.0);
        let last = slice.start + axes.extent;
        let index = slice
            .breaks
            .partition_point(|b| b[0] <= at + 0.01 && b[0] < last - 0.01)
            .saturating_sub(1);
        let [_, x, y] = slice.breaks[slice.first()];
        let [_, dx, dy] = slice.breaks[index];
        let [left, top] = axes.delta(dx - x, dy - y);
        [point[0] + left, point[1] + top]
    }

    pub(super) fn split_positioned(&mut self, id: Id, holder: Id, origin: [f32; 2]) {
        let p = &self.node(id).place;
        let area = self.slice(holder);
        let child = self.node(id).look.mode;
        if let Some(area) = area.filter(|area| {
            child.vertical == area.mode.vertical
                && (!child.vertical || child.from_right == area.mode.from_right)
        }) {
            let mode = area.mode;
            let axes = Axes::in_box(mode, self.node(holder).place.size);
            let size = p.size[mode.block()];
            let at = [p.at[0] - origin[0], p.at[1] - origin[1]];
            let mut start = area.start + axes.offset(at, size);
            // A line cannot straddle a column boundary. If a negative
            // inset puts its start in the previous column's last few
            // pixels, move the line to the next available column.
            let mut advance = 0.0;
            if start < area.start && start >= area.breaks[0][0] {
                let next = area.breaks.partition_point(|b| b[0] <= start + 0.01);
                if let Some(edge) = area.breaks.get(next).map(|b| b[0]) {
                    let first = self
                        .kids(id)
                        .iter()
                        .copied()
                        .find(|&k| !self.node(k).look.is_out());
                    if let Some(k) = first.filter(|&k| self.is_in_lines(k)) {
                        let line = self.around(k, mode.block(), Axes::in_box(mode, p.size));
                        if let Some(f) = self.node(k).place.fragments.first() {
                            let [top, bottom] = line(f);
                            if start > area.breaks[next - 1][0] + 0.01
                                && start + top < edge
                                && start + bottom > edge + 0.01
                            {
                                advance = edge - start;
                                start = edge;
                            }
                        }
                    }
                }
            }
            // Positioned descendants are laid out after balancing and may
            // need columns beyond the final in-flow fragment.
            let mut breaks = area.breaks.clone();
            if let Some([step, height]) = area.continuation {
                let end = start + size;
                let [mut at, mut x, mut y] = *breaks.last().unwrap();
                let is_low = at + height < end - 0.01 || area.around.is_some();
                if height > 0.0 && is_low {
                    let mut extended = breaks.to_vec();
                    while let Some((outer, count, until)) = area.around {
                        let last = extended[extended.len() - 1];
                        let (next, _) = outer.follow(last, (count, step, until));
                        if extended.len() >= 1000 || next[0] >= end - 0.01 {
                            break;
                        }
                        extended.push(next);
                    }
                    while area.around.is_none() && extended.len() < 1000 && at + height < end - 0.01
                    {
                        at += height;
                        x += step;
                        y -= height;
                        extended.push([at, x, y]);
                    }
                    breaks = extended.into();
                }
            }
            let index = |y| {
                breaks
                    .partition_point(|s| s[0] <= y + 0.01)
                    .saturating_sub(1)
            };
            // A zero-height holder at the column end still belongs to
            // its original column. Only the child sees extended breaks.
            let [_, x, y] = area.breaks[area.first()];
            let first = index(start);
            let [edge, dx, dy] = breaks[first];
            // After its containing block ends, an absolute box has its
            // own flow. A following sibling may have left the column early
            // to stay intact. The remaining physical space is still usable.
            if start >= area.start + axes.extent - 0.01
                && breaks
                    .get(first + 1)
                    .is_some_and(|b| b[0] < start + size - 0.01)
                && area
                    .continuation
                    .is_some_and(|[_, h]| start + size <= edge + h + 0.01)
            {
                breaks = breaks[..=first].into();
            }
            let slice = Slice {
                owner: area.owner,
                breaks,
                mode,
                start,
                continuation: area.continuation,
                around: area.around,
                trimmed: area.trimmed.clone(),
                repeated: [0.; 3],
                ends: f32::INFINITY,
                fill_lines: false,
                again: Rc::default(),
                tall: Rc::default(),
            };
            let node = self.node_mut(id);
            let [left, top] = axes.delta(dx - x, dy - y + advance);
            node.place.at[0] += left;
            node.place.at[1] += top;
            node.rare().column_slice = Some(slice);
            // Those that are laid out by columns find their breaks in that.
            if self.own_columns(id).is_none() {
                self.positioned_blocks(id);
            }
        } else if let Some(r) = self.node_mut(id).rare.as_mut() {
            r.column_slice = None;
        }
    }

    pub(crate) fn columns(&mut self, run: &mut Run, id: Id, kids: &[Id]) {
        let look = self.node(id).look.clone();
        let Some((count, width)) = look.columns else {
            return;
        };
        if let Some(r) = &mut self.node_mut(id).rare {
            r.between = Vec::new();
            r.between_rows = Vec::new();
            r.column_rows = None;
            r.is_in_outer = false;
        }
        let gap = self
            .len(look.gap[1], Some(run.line))
            .unwrap_or(look.font.size)
            .max(0.0);
        let most = f32::from(count.unwrap_or(u16::MAX).max(1));
        let n = match width {
            Some(w) => ((run.line + gap) / (w.max(1.0) + gap))
                .floor()
                .clamp(1.0, most),
            None => most,
        }
        .min(1000.0);
        let whole = run.line;
        let each = ((whole - gap * (n - 1.0)) / n).max(0.0);
        run.column_step = each + gap;
        let row_gap = self.len(look.gap[0], run.base).unwrap_or(0.0).max(0.0);
        let wraps = look.column_wrap.unwrap_or(look.column_height.is_some());
        let grid = (look.column_height.or(run.base).filter(|_| wraps))
            .map(|high| sets::Grid { high, gap: row_gap });
        if look.has_lines {
            self.node_mut(id).rare().column_rows = Some(Box::new(rules::Rows {
                count: n as usize,
                each,
                gap,
                row_gap,
                whole,
                rows: Vec::new(),
            }));
        }
        let outer = self.outer_of(run).filter(|o| {
            // One that is higher than any column around it goes on beside its
            // last columns. Lines of text find their own way there.
            let is_long = run.base.is_some_and(|h| h > o.high)
                && !kids.iter().any(|&k| self.is_inline(k) && !self.is_blank(k))
                && !self.has_rows(kids);
            is_long || grid.is_some() || !self.spanners_in(kids, run.mode).is_empty()
        });
        if !kids.is_empty() {
            if let Some(outer) = outer {
                self.node_mut(id).rare().is_in_outer = true;
                self.balance(run, kids, n as usize, [each, gap], true, Some(outer));
                return;
            }
        }
        // What goes over all columns parts the rest.
        let mut from = 0;
        while from <= kids.len() {
            let goes_over = |k: &Id| {
                // A spanner can be the only content of one or more
                // transparent block ancestors in this formatting context.
                let mut id = *k;
                loop {
                    let node = self.node(id);
                    if node.look.column_span_all {
                        return !self.is_inline(id) && !node.look.is_out() && !node.look.floats();
                    }
                    // A transformed or contained ancestor establishes
                    // a separate containing block. A sized wrapper can
                    // also contribute content outside its spanner.
                    if self.is_closed(id, run.mode)
                        || self.is_inline(id)
                        || node.look.holds_fixed
                        || !node.look.size[run.mode.block()].is_auto()
                    {
                        return false;
                    }
                    let mut children = node.kids.iter().copied().filter(
                        |&kid| !matches!(&self.node(kid).kind, Kind::Text(_) if self.is_blank(kid)),
                    );
                    let Some(only) = children.next() else {
                        return false;
                    };
                    if children.next().is_some() {
                        return false;
                    }
                    id = only;
                }
            };
            let to = kids[from..]
                .iter()
                .position(goes_over)
                .map_or(kids.len(), |i| from + i);
            self.balance(
                run,
                &kids[from..to],
                n as usize,
                [each, gap],
                to == kids.len(),
                None,
            );
            if let Some(&k) = kids.get(to) {
                self.block(run, k);
                let p = &mut self.node_mut(k).place;
                if let Some(g) = grid {
                    // Rows stay where they are, and this may have to go to the
                    // next one.
                    let by = g.fits(p.at[1], p.size[run.mode.block()]) - p.at[1];
                    p.at[1] += by;
                    run.y += by;
                }
                let over = rules::Row {
                    top: p.at[1],
                    bottom: p.at[1] + p.size[run.mode.block()],
                    is_over: true,
                    ..rules::Row::default()
                };
                self.keep_row(id, over);
            }
            from = to + 1;
        }
    }
    fn balance(
        &mut self,
        run: &mut Run,
        kids: &[Id],
        n: usize,
        [each, gap]: [f32; 2],
        last: bool,
        outer: Option<sets::Outer>,
    ) {
        if kids.is_empty() {
            return;
        }
        let deep = self.spanners_in(kids, run.mode);
        // Only the last ones are filled one after the other. Those before
        // something that goes over all columns are not.
        if last && deep.is_empty() {
            if let Some(filled) = self.fill_columns(run, kids, each, gap) {
                self.keep_filled(run.owner, filled, each + gap, gap);
                let row = rules::Row {
                    top: filled.top,
                    bottom: filled.bottom,
                    used: filled.used,
                    ..rules::Row::default()
                };
                self.keep_row(run.owner, row);
                return;
            }
        }
        let whole = std::mem::replace(&mut run.line, each);
        run.y = run.next_y();
        run.strut = Default::default();
        let (top, before) = (run.y, run.placed.len());
        let lines_before = (run.first.take(), run.last.take());
        let around = self.span(deep.clone(), [whole, each], run.left);
        self.flow(run, kids);
        self.spanning = around;
        // A trailing float may begin at a column boundary without
        // advancing the in-flow cursor. Include its margin box when
        // finding breaks, using the same origin as the placed blocks.
        let mut bottom = run.next_y();
        if let Some(y) = run.floats.bottom() {
            bottom = bottom.max(y - run.top);
        }
        run.line = whole;
        if self.cut {
            // The next time goes on with the lines there are, from where they
            // were before they went to their columns.
            return;
        }
        let block = run.mode.block();
        let mut overs = self.overs(&deep, run.owner, run.mode);
        let look = &self.node(run.owner).look;
        // What comes before something that goes over all columns is balanced.
        let fills = look.fills && last;
        let column_height = look.column_height;
        // A spanner consumes room from later sets. Percentages still
        // resolve against the entire container via the original run.base.
        let remaining = run
            .base
            .map(|h| if top > 0.0 { (h - top).max(1.0) } else { h });
        let limit = look
            .column_height
            .or(remaining)
            .or_else(|| self.len(look.max[block], None))
            .filter(|h| *h > 0.0);
        let parent = self.node(run.owner).parent;
        // Nested inline content can use several columns in the remaining
        // space of an outer column. Ignore collapsed whitespace in blocks.
        let nested_lines = self
            .nodes
            .get(parent as usize)
            .is_some_and(|p| p.look.columns.is_some())
            && run.placed[before..]
                .iter()
                .all(|&k| self.is_inline(k) || self.node(k).look.is_out());
        let nested = if outer.is_none()
            && top == 0.0
            && last
            && overs.is_empty()
            && (nested_lines || limit.is_none())
        {
            self.nested_room(run, nested_lines, n)
        } else {
            None
        };
        let limit = nested.map(|room| room.height).or(limit);
        let wrap = look.column_wrap.unwrap_or(look.column_height.is_some());
        let row_gap = self.len(look.gap[0], run.base).unwrap_or(0.0).max(0.0);
        // Rows of columns that begin somewhere within one, and what goes over
        // all columns from within a block, are for the plan below.
        let is_simple = nested.is_none() && overs.is_empty() && outer.is_none();
        // Those in columns begin with the room that is left in the first of these.
        let rest = nested.filter(|r| r.block_step.is_some() && fills && !wrap);
        let rest = rest.map(|r| r.stride);
        let mut strip = match (is_simple || (rest.is_some() && overs.is_empty()))
            && (!wrap || (limit.is_some() && top <= 0.0))
        {
            true => self.strip(run, before, [top, bottom], n, limit, fills, rest),
            false => None,
        };
        let is_strip = strip.is_some();
        if let Some(height) = limit.filter(|_| fills && !is_strip) {
            bottom += self.reserve_clones(run, before, height);
        }
        let mut forced = Vec::new();
        let mut margins = Vec::new();
        let mut previous_end = None;
        for &id in run.placed[before..].iter().filter(|_| !is_strip) {
            let node = self.node(id);
            if node.look.is_out() || node.look.floats() {
                continue;
            }
            if self.is_inline(id) {
                // A line of text between siblings is not a margin.
                if !self.is_in_lines(id) || !node.place.fragments.is_empty() {
                    previous_end = None;
                }
                continue;
            }
            let [start, end] = if node.look.display.is_flex() || node.look.display.is_grid() {
                [0, 1].map(|edge| self.item_break(id, edge))
            } else {
                node.look.column_breaks
            };
            if start {
                // A forced break precedes the following box's margin.
                // Unlike a discarded adjoining margin, this one belongs
                // to the new fragment.
                let margin = run.mode.sides(node.place.margin).before.max(0.0);
                forced.push((node.place.at[1] - margin).max(previous_end.unwrap_or(top)));
            }
            // Adjoining block margins are truncated at an unforced
            // break, including margins that collapse through empty blocks.
            let at = node.place.at[1];
            let size = node.place.size[block];
            if size > 0.0 {
                if let Some(y) = previous_end.filter(|&y| at > y && !node.look.clear.is_any()) {
                    margins.push([y, at]);
                }
                previous_end = Some(at + size);
                // A formatting context encloses its last child's bottom
                // margin. Trim that margin at a fragment boundary too.
                if node.look.size[block].is_auto()
                    && matches!(node.look.display, Display::FlowRoot | Display::Block)
                    && self.is_closed(id, run.mode)
                    && node.look.columns.is_none()
                {
                    if let Some(child) = node.kids.iter().rev().copied().find(|&k| {
                        let c = self.node(k);
                        !c.look.is_out() && !matches!(&c.kind, Kind::Text(_) if self.is_blank(k))
                    }) {
                        let c = &self.node(child).place;
                        let margin = run.mode.sides(c.margin).after;
                        let axes = Axes::in_box(run.mode, node.place.size);
                        let edge = axes.offset(c.at, c.size[block]) + c.size[block];
                        if margin > 0.0 && (size - edge - margin).abs() < 0.01 {
                            margins.push([at + edge, at + size]);
                        }
                    }
                }
            }
            // An oversized avoid box may split, but still prefers a
            // fresh column if it follows other content.
            if node.look.unbroken && limit.is_some_and(|h| size > h) {
                forced.push(at);
            }
            // A nested sequential inline set that used more than one
            // column consumed the remaining block space in this fragment.
            let filled = node.look.columns.is_some()
                && node.look.fills
                && node.look.size[block].is_auto()
                && node.rare.as_ref().is_some_and(|r| !r.between.is_empty());
            if end || (filled && run.base.is_some_and(|h| size <= h)) {
                forced.push(node.place.at[1] + node.place.size[block]);
            }
        }
        let deferred =
            if let Some(h) = limit.filter(|_| fills && forced.is_empty() && !wrap && !is_strip) {
                self.defer_floats(run, before, top, h, each)
            } else {
                Vec::new()
            };
        // A deferred float occupies this clearance in subsequent
        // columns. Discarding it like an adjoining margin would lose
        // the space reserved for the float a second time.
        if !deferred.is_empty() {
            let occupied: std::collections::HashSet<_> = deferred
                .iter()
                .map(|&(_, a, b, _)| [a.to_bits(), b.to_bits()])
                .collect();
            margins.retain(|r| !occupied.contains(&r.map(f32::to_bits)));
        }
        let mut is_held = false;
        let (parts, rows) = match &mut strip {
            Some(s) => {
                bottom = s.bottom;
                (std::mem::take(&mut s.parts), Vec::new())
            }
            None => {
                let (parts, mut rows) =
                    self.parts(run, before, limit, &mut bottom, &mut forced, &mut margins);
                if !fills {
                    let more = self.kept_whole(run, &parts, top, limit);
                    if !more.is_empty() {
                        rows.extend(more);
                        rows = together(rows);
                    }
                }
                if limit.is_none() && !fills {
                    let more = self.held_in(run, &parts);
                    if !more.is_empty() {
                        let deepest = more.iter().filter(|h| h.1).map(|h| h.0[1]);
                        bottom = deepest.fold(bottom, f32::max);
                        is_held = true;
                        rows.extend(more.iter().filter(|h| !h.1).map(|h| h.0));
                        rows = together(rows);
                    }
                }
                (parts, rows)
            }
        };
        if outer.is_some() {
            let mut within: Vec<Option<usize>> = Vec::with_capacity(parts.len());
            for p in &parts {
                let own = overs.iter().position(|o| o.id == p.id);
                let own = own.or_else(|| p.up.and_then(|up| within[up]));
                within.push(own);
                let place = &self.node(p.id).place;
                if let Some(o) = own.filter(|_| !self.is_in_lines(p.id)) {
                    let axes = p.up.map_or_else(Axes::default, |i| {
                        Axes::in_box(run.mode, self.node(parts[i].id).place.size)
                    });
                    let size = place.size[block];
                    let end = p.from + axes.in_flow(place.at, place.moved, size) + size;
                    overs[o].deep = overs[o].deep.max(end);
                }
            }
        }
        let edges = limit
            .filter(|_| fills && !wrap && !is_strip)
            .map(|h| self.repeated_edges(run, &parts, h))
            .unwrap_or_default();
        forced.sort_by(f32::total_cmp);
        let total = (bottom - top).max(0.0);
        let margins = together(margins);
        let split_in = |height: f32, [top, bottom]: [f32; 2]| {
            let mut starts = vec![top];
            // Find breaks in divisible space, pulling a break back to the
            // start of an indivisible line if it would bisect that line.
            let mut from = top;
            let mut next = 0;
            while height > 0.0 && starts.len() < 1000 {
                let mut stop = edges.stop(from, height);
                // An explicit break also applies when everything would
                // otherwise fit. Coalesce adjoining before/after requests.
                let next_forced = forced.partition_point(|y| *y <= from + 0.01);
                if let Some(&y) = forced.get(next_forced) {
                    stop = stop.min(y);
                }
                if stop >= bottom - 0.01 {
                    break;
                }
                while next < rows.len() && rows[next][1] <= stop + 0.01 {
                    next += 1;
                }
                if let Some(&[a, b]) = rows.get(next) {
                    if a < stop - 0.01 {
                        stop = if a > from + 0.01 && !edges.follows_header(a) {
                            a
                        } else {
                            b
                        };
                    }
                }
                // Skip the unconsumed portion of the margin, so the
                // following border starts at the next column's origin.
                let m = margins.partition_point(|r| r[1] <= stop + 0.01);
                if let Some(&[a, b]) = margins.get(m) {
                    if a <= stop + 0.01 && a > from && forced.get(next_forced) != Some(&stop) {
                        stop = b;
                    }
                }
                if stop <= from || stop >= bottom - 0.01 {
                    break;
                }
                starts.push(stop);
                from = stop;
            }
            starts
        };
        let split = |height: f32| split_in(height, [top, bottom]);
        // How high columns have to be at least for so much to go into them.
        let fit = |[top, bottom]: [f32; 2], limit: Option<f32>| {
            let split = |height: f32| split_in(height, [top, bottom]);
            let total = (bottom - top).max(0.0);
            let average = total / n as f32;
            let height = limit.map_or(average, |h| average.min(h).max(1.0));
            let is_here = |r: &&[f32; 2]| r[0] >= top - 0.01 && r[0] < bottom.max(top + 0.01);
            let here = rows.iter().filter(is_here);
            let tallest = here.map(|r| r[1] - r[0]).fold(0.0, f32::max);
            let (mut low, mut high) = (height.max(tallest), total);
            // Most divisible blocks already fit at the lower bound.
            if split(low).len() <= n {
                high = low;
            } else {
                for _ in 0..24 {
                    if high - low < 0.5 {
                        break;
                    }
                    let mid = (low + high) / 2.0;
                    if split(mid).len() <= n {
                        high = mid;
                    } else {
                        low = mid;
                    }
                }
            }
            limit.map_or(high, |h| high.min(h))
        };
        // Rows with a height of their own, or something in them that goes over
        // all columns: each set of columns has its own height then.
        let grid = (column_height.or(run.base).or(limit).filter(|_| wrap))
            .map(|high| sets::Grid { high, gap: row_gap });
        let is_planned = !is_strip
            && nested.is_none()
            && (grid.is_some() || !overs.is_empty() || outer.is_some());
        let planned = is_planned.then(|| {
            let plan = sets::Plan {
                count: n,
                step: each + gap,
                top,
                bottom,
                overs: &overs,
                grid,
                outer,
                end: limit.map(|h| top + h),
                fills,
                is_last: last,
                margins: &margins,
            };
            plan.sets(split_in, fit)
        });
        // Sequential fill already knows its column size. Skip the
        // balancing search (and its temporary break lists) entirely.
        let mut high = if let Some(s) = &strip {
            s.high
        } else if let Some(p) = &planned {
            p.high
        } else if fills && (limit.is_some() || !nested_lines) {
            limit.unwrap_or(total)
        } else {
            fit([top, bottom], limit)
        };
        let mut starts = match (&strip, &planned) {
            (Some(s), _) => s.starts.clone(),
            (None, Some(p)) => p.starts.clone(),
            (None, None) => split(high),
        };
        if nested.is_some() && nested_lines && !fills && forced.is_empty() {
            nested::balance_tail(&mut starts, n, &rows);
        }
        let trimmed = |starts: &[f32]| {
            starts
                .windows(2)
                .filter_map(|w| {
                    let edge = w[0] + high;
                    let i = margins.partition_point(|r| r[1] < w[1] - 0.01);
                    margins
                        .get(i)
                        .filter(|r| {
                            w[1] > edge + 0.01 && r[0] <= edge + 0.01 && (r[1] - w[1]).abs() < 0.01
                        })
                        .map(|_| [edge, w[1]])
                })
                .collect::<Vec<_>>()
        };
        let trimmed: Rc<[[f32; 2]]> = match &planned {
            Some(p) => p.trimmed.as_slice().into(),
            None => trimmed(&starts).into(),
        };
        // The search may have ended between two line edges. Only use the
        // height actually occupied by the tallest balanced column.
        // A forced break cannot shrink a definite sequential column.
        // Positioned overflow can still occupy the unused space.
        if (!fills || (limit.is_none() && !forced.is_empty()))
            && !wrap
            && !is_strip
            && planned.is_none()
        {
            let tail = bottom - starts.last().copied().unwrap_or(top);
            let occupied = starts.windows(2).map(|w| w[1] - w[0]).fold(tail, f32::max);
            high = high.min(occupied);
        }
        // With no block constraint, forced breaks can still wrap.
        // Each new row takes the height of its own tallest column.
        let mut auto_rows = Vec::new();
        if wrap && limit.is_none() && planned.is_none() {
            let mut y = top;
            for (row, columns) in starts.chunks(n).enumerate() {
                let height = columns
                    .iter()
                    .enumerate()
                    .map(|(col, start)| {
                        starts.get(row * n + col + 1).copied().unwrap_or(bottom) - start
                    })
                    .fold(0.0, f32::max);
                auto_rows.push((y, height));
                y += height + row_gap;
            }
        }
        let row_top = |row: usize| {
            auto_rows
                .get(row)
                .map_or(top + row as f32 * (high + row_gap), |r| r.0)
        };
        let row_top = |row: usize| match nested {
            Some(room) if room.block_step.is_some() && row > 0 => {
                top + room.height + (row - 1) as f32 * room.stride
            }
            Some(room) => top + row as f32 * room.stride,
            None => row_top(row),
        };
        let positions = |c: usize| {
            if wrap || nested.is_some() {
                (c % n, c / n)
            } else {
                (c, 0)
            }
        };
        let breaks: Rc<[[f32; 3]]> = starts
            .iter()
            .enumerate()
            .map(|(c, &y)| {
                let (column, row) = positions(c);
                let x = column as f32 * (each + gap);
                let dy = edges.before(y) - y;
                match nested.and_then(|room| room.block_step) {
                    Some(step) => {
                        let used = nested.map_or(0.0, |room| room.stride - room.height);
                        [
                            y,
                            x + row as f32 * step,
                            top + dy - if row > 0 { used } else { 0.0 },
                        ]
                    }
                    None => [y, x, row_top(row) + dy],
                }
            })
            .collect();
        let breaks: Rc<[[f32; 3]]> = match &planned {
            Some(p) => p.breaks.as_slice().into(),
            None => breaks,
        };
        let shift = |y: f32| {
            let c = starts.partition_point(|s| *s <= y + 0.01).max(1) - 1;
            [breaks[c][1], breaks[c][2]]
        };
        let mut end = top;
        // The first and the last line are the uppermost and the lowest of all
        // columns.
        let mut lines = [f32::INFINITY, f32::NEG_INFINITY];
        let mut stands = |y: f32| {
            let y = y + shift(y - 1.0)[1];
            lines = [lines[0].min(y), lines[1].max(y)];
        };
        [run.first, run.last]
            .into_iter()
            .flatten()
            .for_each(&mut stands);
        let end_of_all = run.base.unwrap_or(f32::INFINITY);
        let around = outer.or(nested.and_then(|r| {
            r.block_step.map(|step| sets::Outer {
                first: r.height,
                high: r.stride,
                step,
            })
        }));
        let around = around.map(|o| (o, n, end_of_all));
        // The column shift and any extra block space consumed by
        // pushing a preceding item on the same track to a fresh column.
        let mut gone: Vec<([f32; 2], f32)> = Vec::with_capacity(parts.len());
        let mut pushed = HashMap::new();
        // Those in which something was moved. Another time they are to be laid
        // out anew and not taken as they are.
        let mut stirred = match &mut strip {
            Some(s) => std::mem::take(&mut s.stirred),
            None => vec![false; parts.len()],
        };
        let again = |table: Id| -> Rc<[(Id, [f32; 2])]> {
            let all = strip.iter().flat_map(|s| &s.again);
            let axes = Axes {
                mode: run.mode,
                ..Axes::default()
            };
            all.filter(|a| a.table == table)
                .flat_map(|a| {
                    let [x, y] = shift(a.at);
                    a.copies.iter().map(move |&at| (a.group, at, x, y, a.at))
                })
                .map(|(group, at, x, y, from)| {
                    let [dx, dy] = shift(at);
                    (group, axes.delta(dx - x, dy + at - y - from))
                })
                .collect()
        };
        // What goes over all columns is seen there, unlike what it stands in.
        let mut over = vec![false; if deep.is_empty() { 0 } else { parts.len() }];
        // Within other columns that is cut by itself.
        type Own = (Vec<f32>, Rc<[[f32; 3]]>);
        let of_over = |(_, all): &(Id, Vec<[f32; 3]>)| -> Own {
            (all.iter().map(|b| b[0]).collect(), all.as_slice().into())
        };
        let own_breaks: Vec<Own> = planned
            .iter()
            .flat_map(|p| p.overs.iter().map(of_over))
            .collect();
        let mut nth_over: Vec<Option<usize>> = vec![
            None;
            if own_breaks.is_empty() {
                0
            } else {
                parts.len()
            }
        ];
        for (i, part) in parts.iter().enumerate() {
            let id = part.id;
            if !over.is_empty() {
                over[i] = part.up.is_some_and(|up| over[up]) || deep.contains(&id);
            }
            let trimmed = match over.get(i) {
                Some(true) => Rc::default(),
                _ => trimmed.clone(),
            };
            if let (false, Some(p)) = (nth_over.is_empty(), &planned) {
                let own = p.overs.iter().position(|o| o.0 == id);
                nth_over[i] = own.or_else(|| part.up.and_then(|up| nth_over[up]));
            }
            let (starts, breaks) = match nth_over.get(i).copied().flatten() {
                Some(n) => (&own_breaks[n].0, &own_breaks[n].1),
                None => (&starts, &breaks),
            };
            let shift = |y: f32| {
                let c = starts.partition_point(|s| *s <= y + 0.01).max(1) - 1;
                [breaks[c][1], breaks[c][2]]
            };
            let mut moved = [0.0; 2];
            let (up, inherited) = part.up.map_or(([0.0; 2], 0.0), |i| gone[i]);
            let from = part.from + inherited;
            let axes = part.up.map_or_else(Axes::default, |i| {
                Axes::in_box(run.mode, self.node(parts[i].id).place.size)
            });
            let line = self.is_in_lines(id).then(|| self.around(id, block, axes));
            let is_out = self.node(id).look.is_out();
            let inset = run.mode.sides(self.node(id).look.inset);
            let positioned = !inset.before.is_auto() || !inset.after.is_auto();
            let direct = is_out
                && part.up.is_some_and(|up| {
                    let holder = parts[up].id;
                    self.column_owner(holder) == Some(run.owner) && self.holder(id) == holder
                });
            let by = |y: f32| {
                let [a, b] = shift(from + y);
                axes.delta(a - up[0], b - up[1])
            };
            let mut advance = inherited;
            let track = part
                .up
                .filter(|&i| part.parallel && !parts[i].expanded_rows && !is_out && line.is_none())
                .map(|i| {
                    // Inline alignment does not create a separate track.
                    let single = self.single_column_track(parts[i].id);
                    let p = &self.node(id).place;
                    let axis = run.mode.line();
                    let x = if single {
                        0.0
                    } else {
                        p.at[axis] - p.moved[axis]
                    };
                    (i, x.to_bits())
                });
            let own_lines = match self.node(id).done() {
                Some(Done::InFlow(_, out)) => out.stands_on(),
                _ => [None; 2],
            };
            let p = &mut self.node_mut(id).place;
            let mut own = up;
            if let Some(line) = line {
                for f in &mut p.fragments {
                    // Its middle, as its edges are rounded.
                    let [a, b] = line(f);
                    let [x, y] = by((a + b) / 2.0);
                    moved = [moved[0] + x.abs(), moved[1] + y.abs()];
                    stands(from + f.base);
                    f.at = [f.at[0] + x, f.at[1] + y];
                    f.base += [x, y][axes.mode.block()];
                    end = end.max(from + up[1] + line(f)[1]);
                }
            } else if is_out {
                // It is put where it goes later on.
                // A specified top is resolved in the original containing
                // block in place_one. Moving its static x here would apply
                // the next column's offset twice.
                let [x, y] = if direct || positioned && part.up.is_some_and(|u| parts[u].divided) {
                    [0.0; 2]
                } else {
                    by(axes.offset(p.still, 0.0))
                };
                moved = [x, y];
                let start = from + axes.offset(p.still, 0.0);
                p.still = [p.still[0] + x, p.still[1] + y];
                // A static position inside an anonymous table box already
                // moved with its row. Keep its logical offset as well so a
                // positioned child can continue past the end of that column.
                if !direct && !positioned && part.up.is_some() && starts.len() > 1 {
                    let holder = self.holder(id);
                    if holder != crate::PAGE && {
                        let display = self.node(holder).look.display;
                        display.is_table() || display.is_group() || display == Display::Row
                    } {
                        self.node_mut(id).rare().stood_slice = Some(Slice {
                            owner: run.owner,
                            breaks: breaks.clone(),
                            mode: run.mode,
                            start,
                            continuation: (!wrap).then_some([each + gap, high]),
                            around,
                            trimmed: trimmed.clone(),
                            repeated: [0.; 3],
                            ends: f32::INFINITY,
                            fill_lines: false,
                            again: Rc::default(),
                            tall: Rc::default(),
                        });
                        stirred[i] = true;
                    }
                }
            } else {
                let offset = axes.in_flow(p.at, p.moved, p.size[block]);
                let at = from + offset;
                let mut placement = at;
                own_lines.into_iter().flatten().for_each(|y| stands(at + y));
                if let Some(&(previous_end, extra)) = track.and_then(|key| pushed.get(&key)) {
                    // Do not move intentionally overlapping grid items.
                    if at >= previous_end - 0.01 {
                        placement += extra;
                    }
                }
                if part.parallel
                    && !part.divided
                    && !(offset + p.size[block] > axes.extent && p.size[block] > high)
                {
                    // Push the indivisible item itself, leaving the
                    // container and items on other tracks in place.
                    let next = starts.partition_point(|&s| s <= placement + 0.01);
                    if let Some(&edge) = starts.get(next) {
                        if next != 0
                            && placement > starts[next - 1] + 0.01
                            && edge < placement + p.size[block] - 0.01
                        {
                            placement = edge;
                            // An item pushed into a new fragment must clear
                            // floats occupying the entire column there.
                            if run.floats.reaches(run.top + edge) {
                                let (l, r) = run.floats.free(
                                    run.top + edge,
                                    0.01,
                                    run.left,
                                    run.left + each,
                                );
                                if r <= l + 0.01 {
                                    if let Some(y) = run.under_next(edge) {
                                        placement = y;
                                    }
                                }
                            }
                        }
                    }
                }
                if let Some(key) = track.filter(|_| placement > at) {
                    advance += placement - at;
                    pushed.insert(key, (at + p.size[block], placement - at));
                }
                own = shift(placement);
                let [x, y] = axes.delta(own[0] - up[0], own[1] - up[1] + placement - at);
                moved = [x, y];
                p.at = [p.at[0] + x, p.at[1] + y];
                let size = p.size[block];
                end = end.max(placement + own[1] + size);
                let next = starts.get(starts.partition_point(|s| *s <= placement + 0.01));
                // Overflow continues in parallel with the parent's next
                // sibling. Its forced break doesn't split the part of an
                // earlier child that still fits the physical column.
                let overhang = next.is_some_and(|edge| {
                    part.up.is_some()
                        && *edge >= from + axes.extent - 0.01
                        && forced.binary_search_by(|v| v.total_cmp(edge)).is_ok()
                        && limit.is_some_and(|h| placement + own[1] + size <= top + h + 0.01)
                });
                // A containing block can fit in a single column while its
                // positioned child reaches into an earlier or later one.
                // Keep the break map for resolving those insets in place_one.
                // An unconstrained, single column has no boundary. A box
                // already split by an inner multicol keeps its own map.
                let holds_child = (limit.is_some() || starts.len() > 1)
                    && self.node(id).look.holds_absolute()
                    && self.column_owner(id).is_none()
                    && self
                        .kids(id)
                        .iter()
                        .any(|&child| self.node(child).look.is_out() && self.holder(child) == id);
                let split = part.divided
                    && next.is_some_and(|s| {
                        let i = trimmed.partition_point(|r| r[1] < *s - 0.01);
                        let edge = trimmed.get(i).filter(|r| r[1] == *s).map_or(*s, |r| r[0]);
                        edge < placement + size - 0.01
                    });
                let tall = strip.as_ref().and_then(|s| s.tall.get(i)).cloned();
                let tall = tall.unwrap_or_default();
                // One that ends with what reaches out of its column is not in
                // any other, however high it is.
                let only = tall.iter().find(|[from, _]| {
                    let bottom = from + high + 0.01;
                    (from - 0.01..from + high).contains(&placement) && placement + size <= bottom
                });
                // Where its far side is what others are measured from, they are
                // so from the end of its column.
                let only = only.filter(|_| !(run.mode.vertical && run.mode.from_right));
                // One that is not to be cut has its whole height already.
                if let Some([_, by]) = only.filter(|_| part.divided) {
                    self.node_mut(id).place.size[block] += by;
                }
                let is_whole = only.is_some() || (!part.divided && !tall.is_empty());
                let split = !is_whole && (split || !tall.is_empty());
                if !overhang && (split || holds_child) {
                    // At the end of an unconstrained balanced set, an empty
                    // containing block anchors its child in the last column.
                    // Its provisional height is not a hard break that can
                    // create an extra column beyond the requested count.
                    let balanced_end = limit.is_none()
                        && !fills
                        && starts.len() >= n
                        && size == 0.0
                        && (placement - bottom).abs() < 0.01;
                    // A forced row break consumes the rest of a balanced
                    // column, even when the flex container has a definite
                    // height. Its later rows still start at the break.
                    let forced_next = next
                        .is_some_and(|edge| forced.binary_search_by(|v| v.total_cmp(edge)).is_ok());
                    // Any other block that is broken off fills its column.
                    let after = forced.partition_point(|y| *y <= placement + 0.01);
                    let forced_within = !part.parallel
                        && !wrap
                        && overs.is_empty()
                        && self.node(id).look.size[block].is_auto()
                        && (forced.get(after)).is_some_and(|y| *y < placement + size - 0.01);
                    let fill_lines = (fills && part.kept_lines && forced.is_empty())
                        || forced_within
                        || (forced_next
                            && ((fills
                                && part.parallel
                                && part.passes_breaks
                                && self.node(id).look.size[block].is_auto())
                                || (!fills && limit.is_none() && self.wrapped_rows(id))));
                    // What it holds stays with it in the one column it is in.
                    let own = match is_whole {
                        true => starts.partition_point(|s| *s <= placement + 0.01).max(1),
                        false => breaks.len(),
                    };
                    self.node_mut(id).rare().column_slice = Some(Slice {
                        owner: run.owner,
                        breaks: match own < breaks.len() {
                            true => breaks[..own].into(),
                            false => breaks.clone(),
                        },
                        mode: run.mode,
                        start: placement,
                        continuation: (!wrap && !balanced_end && !is_whole)
                            .then_some([each + gap, high]),
                        around,
                        trimmed: trimmed.clone(),
                        repeated: match &strip {
                            Some(s) => {
                                let [a, b, _] = s.repeated.get(i).copied().unwrap_or_default();
                                [a, b, 0.0]
                            }
                            None => edges.for_box(id, placement),
                        },
                        ends: (strip.as_ref().and_then(|s| s.repeated.get(i)))
                            .map_or(f32::INFINITY, |r| r[2]),
                        fill_lines,
                        again: again(id),
                        tall: match is_whole {
                            true => Rc::default(),
                            false => tall.into(),
                        },
                    });
                    stirred[i] = true;
                }
            }
            if let Some(up) = part.up.filter(|_| moved != [0.0; 2]) {
                stirred[up] = true;
            }
            gone.push((own, advance));
        }
        // A block that could start in the space left by a deferred
        // float resumes after the float, even if it spans several columns.
        for (id, y, start, room) in deferred {
            let [x, dy] = shift(y);
            let resume = start + room;
            let [rx, ry] = shift(resume);
            let mut pieces = vec![[start, x, dy + y - start], [resume, rx, ry]];
            let node = self.node_mut(id);
            let edge = start + node.place.size[block];
            let first = breaks.partition_point(|b| b[0] <= resume + 0.01);
            pieces.extend(breaks[first..].iter().take_while(|b| b[0] < edge).copied());
            let [sx, sy] = shift(start);
            node.place.at[0] += x - sx;
            node.place.at[1] += y + dy - start - sy;
            node.rare().column_slice = Some(Slice {
                owner: run.owner,
                breaks: pieces.into(),
                mode: run.mode,
                start,
                continuation: Some([each + gap, high]),
                around,
                trimmed: trimmed.clone(),
                repeated: [0.; 3],
                ends: f32::INFINITY,
                fill_lines: false,
                again: Rc::default(),
                tall: Rc::default(),
            });
            node.done = None;
        }
        let has_lines = lines[0].is_finite();
        run.first = lines_before.0.or(has_lines.then_some(lines[0]));
        run.last = has_lines.then_some(lines[1]).or(lines_before.1);
        // Each is in one that comes before it here.
        for (i, part) in parts.iter().enumerate().rev() {
            if !stirred[i] {
                continue;
            }
            let node = self.node_mut(part.id);
            if let Some(Done::InFlow(_, out)) = node.done.as_deref_mut() {
                out.mixed = true;
            } else {
                node.done = None;
            }
            if let Some(up) = part.up {
                stirred[up] = true;
            }
        }
        // Floats have gone to the columns with what they are in. A column goes
        // around all of its own, and nothing after it does.
        let before = run.top;
        let hangs = run.floats.take(|id, y, bottom| {
            let extent = bottom - before - top + shift(y - before)[1];
            // Only a split float continues elsewhere. A whole float's
            // margins can make the balanced column taller than its content.
            if self
                .node(id)
                .rare
                .as_ref()
                .is_some_and(|r| r.column_slice.is_some())
            {
                extent.min(high)
            } else {
                extent
            }
        });
        if is_held {
            end = end.max(top + high);
        }
        if let Some(p) = planned {
            let step = each + gap;
            for row in &p.rows {
                let long = row.bottom - row.top;
                let own = (1..row.used).map(|c| [c as f32 * step - gap / 2.0, row.top, long]);
                let rare = self.node_mut(run.owner).rare();
                rare.between.extend(own);
                if row.follows {
                    rare.between_rows
                        .push([0.0, row.top - row_gap / 2.0, whole]);
                }
                self.keep_row(run.owner, *row);
            }
            run.y = p.end;
            run.strut = Default::default();
            run.mixed = true;
            return;
        }
        // Floats that went on to another column hang where they were before.
        let hangs = hangs.map(|h| if is_strip { h.min(high) } else { h });
        let high = match limit.filter(|_| is_strip && wrap && last) {
            // The last row is as high as the others, whatever is in it.
            Some(h) => h,
            None => high.min((end - top).max(0.0)).max(hangs.unwrap_or(0.0)),
        };
        // The final set's rules extend to the end of a definite-height
        // multicol container, including any space left after balancing.
        let rule_height = if let Some(room) = nested {
            if room.block_step.is_some() {
                high
            } else {
                room.height
            }
        } else if last && !wrap {
            remaining.unwrap_or(high).max(high)
        } else {
            high
        };
        let last_row = positions(starts.len() - 1).1;
        let mut tail = auto_rows.last().map_or(high, |r| r.1);
        let auto_lines = nested.is_some() && nested_lines && run.base.is_none();
        if last_row > 0 && (auto_lines || nested.is_some_and(|room| room.block_step.is_some())) {
            tail = starts[last_row * n..]
                .iter()
                .enumerate()
                .map(|(i, start)| {
                    starts.get(last_row * n + i + 1).copied().unwrap_or(bottom) - start
                })
                .fold(0.0, f32::max);
        }
        if let Some(room) = nested.filter(|r| r.block_step.is_some() && last_row > 0) {
            // A monolithic child can overflow the final outer column.
            tail = tail.min(room.stride);
        }
        let row_height = |row: usize| {
            if auto_lines && row == last_row {
                tail
            } else {
                auto_rows.get(row).map_or(rule_height, |r| r.1)
            }
        };
        let between = (1..starts.len()).filter_map(|c| {
            let (column, row) = positions(c);
            (column > 0).then_some([
                column as f32 * (each + gap) - gap / 2.0,
                row_top(row),
                row_height(row),
            ])
        });
        let between: Vec<_> = between.collect();
        if !between.is_empty() {
            self.node_mut(run.owner).rare().between.extend(between);
        }
        for i in 0..=last_row {
            let used = match last_row {
                0 => starts.len(),
                _ => starts.len().saturating_sub(i * n).min(n),
            };
            let long = row_height(i);
            let row = rules::Row {
                top: row_top(i),
                bottom: row_top(i) + long,
                used,
                follows: i > 0 && nested.is_none(),
                is_over: false,
            };
            self.keep_row(run.owner, row);
        }
        if last_row > 0 && nested.is_none() {
            let rows = (1..=last_row).map(|i| [0.0, row_top(i) - row_gap / 2.0, whole]);
            self.node_mut(run.owner).rare().between_rows.extend(rows);
        }
        run.y = row_top(last_row) + tail;
        run.strut = Default::default();
        run.mixed = true;
    }
    /// How far up and down a piece of text goes: as far as its line does.
    fn around(&self, id: Id, block: usize, axes: Axes) -> impl Fn(&Fragment) -> [f32; 2] {
        let look = &self.node(id).look;
        let m = text::metrics(&*self.fonts, look);
        // Use the same rounded split of the leading as line layout.
        // Symmetric half-leading can pull a break backwards into the
        // preceding block when the first line starts between dots.
        let (above, below) = text::around(&*self.fonts, look, self.dot);
        let before = above - m.ascent;
        let after = below - m.descent;
        let moved = self.node(id).place.moved;
        move |f: &Fragment| {
            let y = axes.in_flow(f.at, moved, f.size[block]);
            if f.size[block] > 0.0 {
                [y - before, y + f.size[block] + after]
            } else {
                [y, y]
            }
        }
    }
    /// Boxes placed by hand in others that stand in the columns: from where to
    /// where they go before they are divided, and again what is in them that is
    /// never divided. Columns that are balanced have to have room for them.
    fn held_in(&mut self, run: &Run, parts: &[Part]) -> Vec<([f32; 2], bool)> {
        let mut out = Vec::new();
        for (i, part) in parts.iter().enumerate() {
            let look = &self.node(part.id).look;
            if !look.is_out() || look.position == crate::style::Position::Fixed {
                continue;
            }
            let Some(up) = part.up else { continue };
            let axes = |i: usize| match parts[i].up {
                Some(u) => Axes::in_box(run.mode, self.node(parts[u].id).place.size),
                None => Axes::default(),
            };
            let block = run.mode.block();
            let holder = self.holder(part.id);
            let mut around = Some(up);
            while around.is_some_and(|a| parts[a].id != holder) {
                around = around.and_then(|a| parts[a].up);
            }
            let Some(around) = around else { continue };
            let p = &self.node(holder).place;
            let top = parts[around].from + axes(around).in_flow(p.at, p.moved, p.size[block]);
            let inset = run.mode.sides(look.inset);
            let border = run.mode.sides(p.border).before;
            let at = match (self.len(inset.before, None), inset.after.is_auto()) {
                (Some(y), _) => top + border + y,
                // It stands in the flow.
                (None, true) => part.from + axes(i).offset(self.node(part.id).place.still, 0.0),
                (None, false) => continue,
            };
            let line = p.size[run.mode.line()];
            self.held_one(part.id, line, at, &mut out, 4);
        }
        out
    }
    fn held_one(
        &mut self,
        id: Id,
        line: f32,
        at: f32,
        out: &mut Vec<([f32; 2], bool)>,
        deep: usize,
    ) {
        let look = self.node(id).look.clone();
        let mode = look.mode;
        let (l, b) = (mode.line(), mode.block());
        if deep == 0 || out.len() >= 1000 || self.lies_across(id, mode) {
            return;
        }
        let e = self.edges(id, Some(line));
        let m = mode.sides(e.margin);
        let mut whole = [None; 2];
        whole[l] = Some(line);
        let mut room = [crate::Room::Most; 2];
        room[l] = crate::Room::Is((line - m.along()).max(0.0));
        let ask = crate::Ask {
            known: [None; 2],
            room,
            whole,
            own: true,
            lift: 0.0,
            loose: false,
        };
        let size = self.by_itself(id, ask).size;
        let top = at + m.before;
        out.push(([top, top + size[b]], true));
        if self.goes(id, mode) == pages::Goes::Whole || look.unbroken {
            out.push(([top, top + size[b]], false));
            return;
        }
        let axes = Axes::in_box(mode, size);
        for k in self.within_block(id) {
            let n = self.node(k);
            if self.is_in_lines(k) || n.look.mode != mode {
                continue;
            }
            let p = &n.place;
            if n.look.is_out() {
                let is_static = {
                    let inset = mode.sides(n.look.inset);
                    inset.before.is_auto() && inset.after.is_auto()
                };
                if self.holder(k) == id && is_static {
                    let y = top + axes.offset(p.still, 0.0);
                    self.held_one(k, size[l], y, out, deep - 1);
                }
            } else if n.look.unbroken || self.goes(k, mode) == pages::Goes::Whole {
                let y = top + axes.in_flow(p.at, p.moved, p.size[b]);
                out.push(([y, y + p.size[b]], false));
            }
        }
    }
    /// All that is to be moved, each after what it is measured from, and the
    /// pieces that stay whole, as where each begins and ends.
    fn parts(
        &mut self,
        run: &Run,
        before: usize,
        limit: Option<f32>,
        bottom: &mut f32,
        forced: &mut Vec<f32>,
        margins: &mut Vec<[f32; 2]>,
    ) -> (Vec<Part>, Vec<[f32; 2]>) {
        let block = run.mode.block();
        let part = |id: Id, up: Option<usize>, from: f32, parallel: bool| Part {
            parallel,
            passes_breaks: false,
            id,
            up,
            from,
            divided: false,
            lined: false,
            kept_lines: false,
            expanded_rows: false,
            seen: f32::INFINITY,
        };
        // Expanding a row in place is safe only when no later sibling
        // depends on the flex container's unfragmented bottom edge.
        let last_block = run.placed[before..]
            .iter()
            .rev()
            .find(|&&id| !self.is_in_lines(id) || !self.node(id).place.fragments.is_empty())
            .copied();
        let all = run.placed[before..].iter();
        let mut parts: Vec<Part> = all.map(|&id| part(id, None, 0.0, false)).collect();
        let mut rows: Vec<[f32; 2]> = Vec::new();
        let mut avoid_captions = Vec::new();
        let mut next = 0;
        while next < parts.len() {
            let Part {
                id, from, up, seen, ..
            } = parts[next];
            let axes = up.map_or_else(Axes::default, |i| {
                Axes::in_box(run.mode, self.node(parts[i].id).place.size)
            });
            next += 1;
            let p = &self.node(id).place;
            if self.is_in_lines(id) {
                // Those that fill a block have been taken with it.
                if parts[next - 1].up.is_none_or(|u| !parts[u].lined) {
                    let line = self.around(id, block, axes);
                    let all = p.fragments.iter().map(|f| line(f).map(|v| v + from));
                    rows.extend(all.filter(|r| r[0] < seen).map(|r| r.map(|v| v.min(seen))));
                }
                continue;
            }
            if self.node(id).look.is_out() {
                continue;
            }
            // A fragment already placed in an inner column set still
            // carries its unsplit size. Its outer container accounts for
            // that set's occupied space, so do not charge it twice.
            if up.is_some()
                && self
                    .node(id)
                    .rare
                    .as_ref()
                    .is_some_and(|r| r.column_slice.is_some())
            {
                continue;
            }
            let at = from + axes.in_flow(p.at, p.moved, p.size[block]);
            if at >= seen {
                // It is cut off, and asks for no column.
                continue;
            }
            let whole = [at, (at + p.size[block]).min(seen)];
            // A forced break inside an ordinary block belongs to the
            // enclosing column set. Track items, floats and inner column
            // sets decide their own breaks. Top-level breaks are handled
            // alongside the margins in the caller.
            let look = &self.node(id).look;
            if look.display == Display::Caption && look.avoid_column_before {
                avoid_captions.push(at);
            }
            // A wrapped flex item spanning a whole row has no parallel
            // sibling to disrupt. Its interior breaks can advance the row.
            let full_row = up.is_some_and(|i| {
                let parent = parts[i].id;
                let axis = run.mode.line();
                self.wrapped_rows(parent)
                    && p.size[axis] >= self.node(parent).place.size[axis] - 0.01
            });
            if (full_row || up.is_none_or(|i| parts[i].passes_breaks)) && !look.floats() {
                if up.is_some() && !self.is_inline(id) {
                    for (edge, requested) in look.column_breaks.into_iter().enumerate() {
                        if requested {
                            forced.push(whole[edge]);
                        }
                    }
                }
                parts[next - 1].passes_breaks =
                    look.columns.is_none() && !look.display.is_grid() && !look.display.is_flex();
            }
            // Descendants can overflow a definite-height ancestor and
            // continue in parallel with the following in-flow boxes.
            *bottom = bottom.max(whole[1]);
            let divided = self.is_divided(id, run, limit);
            if divided {
                // Keep the border and padding on each block edge together.
                // If an edge cannot fit even in a fresh column, allow a
                // break in the padding but keep the border intact.
                let border = run.mode.sides(p.border);
                let padding = run.mode.sides(p.padding);
                let edge = |border: f32, padding: f32| {
                    let size = border + padding;
                    if limit.is_some_and(|h| size > h) {
                        border
                    } else {
                        size
                    }
                };
                let before = edge(border.before, padding.before);
                let after = edge(border.after, padding.after);
                if before > 0.0 {
                    let mut first_end = at + before;
                    let node = self.node(id);
                    if node.look.clones {
                        // A break after a cloned border and before the
                        // first monolithic child would produce a fragment
                        // of decoration alone, with no space gained.
                        let first = node.kids.iter().copied().find(|&k| {
                            let child = self.node(k);
                            !child.look.is_out()
                                && child.place.holder == id
                                && (!self.is_in_lines(k) || !child.place.fragments.is_empty())
                        });
                        if let Some(k) =
                            first.filter(|&k| !self.is_inline(k) && !self.is_divided(k, run, limit))
                        {
                            let child = &self.node(k).place;
                            let axes = Axes::in_box(run.mode, p.size);
                            let size = child.size[block];
                            first_end = first_end
                                .max(at + axes.in_flow(child.at, child.moved, size) + size);
                        }
                    }
                    rows.push([at, first_end]);
                }
                if after > 0.0 {
                    rows.push([whole[1] - after, whole[1]]);
                }
            }
            let mut kids = match divided {
                true if self.placed_inner_blocks(id) => Vec::new(),
                true => self.held_by(id),
                false => Vec::new(),
            };
            if kids.is_empty() {
                let up = parts[next - 1].up;
                let is_taken = up.is_some_and(|u| parts[u].lined);
                // A monolithic child overflowing a previous block or
                // inside a track cannot move a parallel flow's boundary.
                let overflow = up.is_some() && at >= from + axes.extent - 0.01;
                // An oversized item cannot fit in a fresh column either.
                // When stacked in the only track it extends the parent's
                // fragment to its own end before the next item starts.
                let extends_track = limit.is_some_and(|h| whole[1] - whole[0] > h)
                    && up.is_some_and(|i| {
                        !parts[i].parallel
                            && (self.single_column_track(parts[i].id)
                                || (self.node(parts[i].id).look.display.is_flex()
                                    && at == from
                                    && self.node(id).look.size[block].is_auto()))
                    });
                let separate = (overflow || (parts[next - 1].parallel && !extends_track))
                    && self.node(id).look.ignores_contents[block];
                if !is_taken && !divided && !separate {
                    rows.push(whole);
                }
                parts[next - 1].divided = divided;
                continue;
            }
            let in_lines = |k: &Id| self.is_in_lines(*k) || self.is_inline(*k);
            let is_lined = kids.iter().all(in_lines);
            // A paragraph after a block sibling still has orphans and
            // widows. Positioned children don't interrupt its line boxes.
            let tail = kids
                .iter()
                .rposition(|k| !in_lines(k) && !self.node(*k).look.is_out())
                .map_or(0, |i| i + 1);
            if is_lined || kids[tail..].iter().any(in_lines) {
                let axes = Axes::in_box(run.mode, self.node(id).place.size);
                let mut lines: Vec<[f32; 2]> = Vec::new();
                for &k in &kids[tail..] {
                    if self.node(k).look.is_out() {
                        continue;
                    }
                    let p = &self.node(k).place;
                    match self.is_in_lines(k) {
                        true => lines.extend(p.fragments.iter().map(self.around(k, block, axes))),
                        false => {
                            let y = axes.in_flow(p.at, p.moved, p.size[block]);
                            lines.push([y, y + p.size[block]]);
                        }
                    }
                }
                let mut lines = together(lines);
                // The first few and the last few stay together.
                let around = self.node(run.owner).look.kept;
                let own = self.node(id).look.kept;
                let [first, last] = [0, 1].map(|i| match (own[i], around[i]) {
                    (0, 0) => 2,
                    (0, n) | (n, _) => usize::from(n),
                });
                parts[next - 1].kept_lines = lines.len() >= first + last
                    && (first > 1 || last > 1)
                    && self.node(id).look.size[block].is_auto();
                match lines.len() {
                    0 => (),
                    n if n < first + last => {
                        // Keep actual lines together. An explicit minimum
                        // block size can leave divisible space below them.
                        if tail == 0 {
                            lines[0][0] = 0.0;
                        }
                        // An over-tall line can overflow its own block,
                        // but must not tie that block to its next sibling.
                        lines[0][1] = lines[n - 1][1].min(whole[1] - at);
                        lines.truncate(1);
                    }
                    n => {
                        lines[n - last][1] = lines[n - 1][1];
                        lines.truncate(n - last + 1);
                        lines[first - 1][0] = lines[0][0];
                        lines.drain(..first - 1);
                    }
                }
                // A first child can have an uncollapsed margin inside a
                // grid or flex item. A column break in that margin would
                // leave an empty piece of the item in the previous column.
                let leading = at - from;
                if tail == 0
                    && up.is_some()
                    && !parts[next - 1].parallel
                    && leading > 0.0
                    && leading <= run.mode.sides(self.node(id).place.margin).before + 0.01
                {
                    if let Some(first) = lines.first_mut() {
                        if limit.is_none_or(|h| leading + first[1] <= h + 0.01) {
                            first[0] = -leading;
                        }
                    }
                }
                // A float whose first line cannot fit moves on its
                // own. A block beside it may remain in this fragment.
                let float_push = limit
                    .filter(|_| {
                        self.node(id).look.floats()
                            && up.is_some()
                            && run.mode == Mode::default()
                            && forced.is_empty()
                            && self.node(run.owner).look.fills
                    })
                    .and_then(|height| {
                        let remaining = height - at.rem_euclid(height);
                        (whole[1] - whole[0] <= height
                            && lines.first()?[1] > remaining
                            && remaining < height)
                            .then_some(remaining)
                    });
                if let Some(delta) = float_push {
                    let old = self.node(id).place.at;
                    let width = self.node(id).place.size[0];
                    let parent = up.unwrap();
                    self.node_mut(id).place.at[1] += delta;
                    for side in parts[next..]
                        .iter()
                        .take_while(|part| part.up == Some(parent))
                    {
                        let c = self.node(side.id);
                        if c.look.is_out() || self.is_in_lines(side.id) {
                            continue;
                        }
                        if c.look.display == Display::FlowRoot
                            && c.place.at == [old[0] + width, old[1]]
                            && c.place.size[1] <= delta
                            && !c.look.floats()
                        {
                            self.node_mut(side.id).place.at[0] = old[0];
                        }
                        break;
                    }
                    *bottom = bottom.max(whole[1] + delta);
                    parts[next - 1].divided = false;
                    continue;
                }
                let all = lines.iter().map(|l| [at + l[0], at + l[1]]);
                rows.extend(all.filter(|r| r[0] < seen).map(|r| [r[0], r[1].min(seen)]));
            }
            parts[next - 1].divided = true;
            parts[next - 1].lined = is_lined;
            let display = self.node(id).look.display;
            // A sole participating item has no sibling flow. Its
            // unbreakable extent constrains the container itself.
            let parallel = parts[next - 1].parallel
                || ((display.is_flex() || display.is_grid())
                    && kids
                        .iter()
                        .filter(|&&k| !self.node(k).look.is_out())
                        .nth(1)
                        .is_some());
            if parallel && (display.is_flex() || display.is_grid()) {
                // Layout order can differ from source order. Process a
                // displaced item before the siblings that follow it.
                let axes = Axes::in_box(run.mode, self.node(id).place.size);
                let offset = |&k: &Id| {
                    let p = &self.node(k).place;
                    axes.in_flow(p.at, p.moved, p.size[block])
                };
                kids.sort_by(|a, b| offset(a).total_cmp(&offset(b)));
                let gutters = display.is_grid().then(|| self.gutters_in(id, block));
                if let Some(all) = gutters.filter(|all| !all.is_empty()) {
                    margins.extend(all.into_iter().map(|[middle, wide]| {
                        // Only the axis it is measured along matters here.
                        let y = axes.offset([middle; 2], 0.0);
                        [at + y - wide / 2.0, at + y + wide / 2.0]
                    }));
                } else {
                    // A gutter between successive flex lines (or items
                    // on one column track) is truncated at a break.
                    let gap = self.len(self.node(id).look.gap[0], run.base).unwrap_or(0.0);
                    let mut end = 0.0_f32;
                    for &k in &kids {
                        let item = self.node(k);
                        if item.look.is_out() {
                            continue;
                        }
                        let start = offset(&k);
                        if end > 0.0 && gap > 0.0 && start - end >= gap - 0.01 {
                            margins.push([at + start - gap, at + start]);
                            if display.is_flex() && item.look.column_breaks[0] {
                                forced.push(at + start);
                            }
                        }
                        end = end.max(start + item.place.size[block]);
                    }
                    if let Some(h) = limit.filter(|_| {
                        display.is_flex()
                            && up.is_none()
                            && last_block == Some(id)
                            && at == 0.0
                            && gap == 0.0
                            && !run.mode.vertical
                            && self.node(run.owner).look.fills
                            && forced.is_empty()
                    }) {
                        parts[next - 1].expanded_rows = self.expand_rows(id, &kids, h);
                        *bottom = bottom.max(self.node(id).place.size[block]);
                    }
                }
            }
            // Nothing of a box that hides what reaches out of it is seen after
            // its end.
            let seen = match self.node(id).look.overflow[block] {
                Overflow::Clip => whole[1],
                _ => seen,
            };
            parts.extend(kids.into_iter().map(|k| Part {
                seen,
                ..part(k, Some(next - 1), at, parallel)
            }));
        }
        let mut rows = together(rows);
        if let Some(height) = limit.filter(|_| !avoid_captions.is_empty()) {
            // Keep the last indivisible part of the previous caption with
            // the first part of this one, if both fit a fresh column.
            avoid_captions.sort_by(f32::total_cmp);
            let mut kept: Vec<[f32; 2]> = Vec::with_capacity(rows.len());
            for [start, end] in rows {
                if let Some(previous) = kept.last_mut() {
                    if (previous[1] - start).abs() < 0.01
                        && end - previous[0] <= height + 0.01
                        && avoid_captions
                            .binary_search_by(|n| n.total_cmp(&start))
                            .is_ok()
                        && !forced.contains(&start)
                    {
                        previous[1] = end;
                        continue;
                    }
                }
                kept.push([start, end]);
            }
            rows = kept;
        }
        (parts, rows)
    }
    /// A full-width float with break-inside:avoid moves to the next
    /// column. A following independent block can occupy the free space
    /// above it unless it clears the float. With divisible empty boxes
    /// this changes only the order of the fragments, not their total size.
    fn defer_floats(
        &mut self,
        run: &Run,
        before: usize,
        top: f32,
        height: f32,
        width: f32,
    ) -> Vec<(Id, f32, f32, f32)> {
        let mut deferred = Vec::new();
        let mut pending: Option<(Id, f32, f32)> = None;
        let block = run.mode.block();
        for &id in &run.placed[before..] {
            let n = self.node(id);
            if n.look.is_out() || (self.is_in_lines(id) && n.place.fragments.is_empty()) {
                continue;
            }
            let y = n.place.at[1];
            let size = n.place.size[block];
            if let Some((float, start, room)) = pending.take() {
                if n.look.display == Display::FlowRoot
                    && !n.look.clear.is_any()
                    && !n.look.floats()
                    && n.kids.is_empty()
                    && self.is_divided(id, run, Some(height))
                    && size >= room
                    && (y - start - self.node(float).place.size[block]).abs() < 0.01
                {
                    self.node_mut(float).place.at[1] += room;
                    deferred.push((id, start, y, room));
                    continue;
                }
            }
            if n.look.floats() && n.look.unbroken && n.place.size[run.mode.line()] >= width - 0.01 {
                let room = height - (y - top).rem_euclid(height);
                if room < height - 0.01 && size > room + 0.01 {
                    pending = Some((id, y, room));
                }
            }
        }
        deferred
    }

    fn single_column_track(&self, id: Id) -> bool {
        let look = &self.node(id).look;
        (look.display.is_grid() && self.grid_lines(id).is_some_and(|g| g.at[0].len() == 1))
            || (look.display.is_flex()
                && look.tracks.as_ref().is_some_and(|t| {
                    matches!(
                        t.direction,
                        FlexDirection::Column | FlexDirection::ColumnReverse
                    ) && t.wrap == FlexWrap::NoWrap
                }))
    }

    /// Whether what is in a block may go to more than one column.
    fn is_divided(&self, id: Id, run: &Run, limit: Option<f32>) -> bool {
        let n = self.node(id);
        let look = &n.look;
        // Do not split a cell's own nested column set a second time.
        let splittable = match look.display {
            Display::Block
            | Display::ListItem
            | Display::Flex
            | Display::Grid
            | Display::FlowRoot => true,
            Display::Table
            | Display::RowGroup
            | Display::HeadGroup
            | Display::FootGroup
            | Display::Row
            | Display::Cell
            | Display::Column
            | Display::ColumnGroup
            | Display::Caption => look.columns.is_none(),
            _ => false,
        };
        matches!(n.kind, Kind::Box | Kind::Anonymous)
            && splittable
            // A child already split in an inner context retains its own
            // breaks. Spanners and whole children can still break outside.
            && n.rare.as_ref().is_none_or(|r| r.column_slice.is_none())
            && crate::block::shows_all(look.overflow)
            && look.mode == run.mode
            && (!look.unbroken || limit.is_some_and(|h| n.place.size[run.mode.block()] > h))
            // Size containment makes a box monolithic in its block axis.
            // Inline-size containment alone still permits fragmentation.
            && !look.ignores_contents[run.mode.block()]
    }
    /// What is measured from the corner of a block.
    fn held_by(&mut self, id: Id) -> Vec<Id> {
        let mut out = Vec::new();
        let mut work: Vec<Id> = self.flow_boxes(id).iter().rev().copied().collect();
        while let Some(k) = work.pop() {
            let n = self.node(k);
            // A text that has lost its last word still says who held it.
            let is_there = !self.is_in_lines(k) || !n.place.fragments.is_empty();
            if n.look.is_out() || (n.place.holder == id && is_there) {
                out.push(k);
            }
            // Table sections, rows, cells and columns share the table's origin.
            if self.is_in_lines(k) {
                work.extend(n.kids.iter().rev());
            } else if n.place.holder == id
                && (n.look.display.is_group()
                    || matches!(n.look.display, Display::Row | Display::ColumnGroup))
            {
                // Include anonymous rows and cells built by table layout.
                work.extend(self.flow_boxes(k).iter().rev());
            }
        }
        out
    }
}
/// Something that goes to a column.
struct Part {
    id: Id,
    /// The part that it is measured from, and how far down that is.
    up: Option<usize>,
    from: f32,
    /// What is in it goes by itself.
    divided: bool,
    /// A break in a track does not force the same break in its siblings.
    parallel: bool,
    /// Descendants still belong to the surrounding column flow.
    passes_breaks: bool,
    /// All that is in it stands on lines.
    lined: bool,
    kept_lines: bool,
    /// Stretch and following row positions already account for pushed items.
    expanded_rows: bool,
    /// So far down is it seen, where a box around it hides the rest.
    seen: f32,
}
/// Pieces side by side go together.
fn together(mut pieces: Vec<[f32; 2]>) -> Vec<[f32; 2]> {
    pieces.sort_by(|a, b| a[0].total_cmp(&b[0]));
    let mut rows: Vec<[f32; 2]> = Vec::new();
    for p in pieces {
        match rows.last_mut() {
            Some(r) if p[0] < r[1] - 0.5 => r[1] = r[1].max(p[1]),
            _ => rows.push(p),
        }
    }
    rows
}
