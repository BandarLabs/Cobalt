//! Text in columns, in a simple form: what is in it is laid out as one long
//! column, which is then cut between blocks and lines.

use std::collections::HashMap;
use std::rc::Rc;

use crate::block::Run;
use crate::style::{Display, FlexDirection, FlexWrap, Mode, Overflow};
use crate::{text, Done, Flow, Fragment, Id, Kind};

/// All boxes in a column set share a single list of breaks. Keeping the
/// unsliced size means percentages and absolute offsets still refer to the
/// entire containing block. Expand only the box being painted.
#[derive(Debug, Clone)]
pub(super) struct Slice {
    breaks: Rc<[[f32; 3]]>,
    start: f32,
    // Continuations follow the column set even if a positioned child
    // changes its own inline text direction.
    mode: Mode,
    // Inline step and fragmentainer height for overflow columns.
    continuation: Option<[f32; 2]>,
}

/// Direct children have yet to be settled into physical coordinates.
/// Descendants already have physical positions relative to their parent.
/// Keep breaks in logical coordinates in either case.
#[derive(Clone, Copy, Default)]
struct Axes {
    mode: Mode,
    extent: f32,
}

impl Axes {
    fn in_box(mode: Mode, size: [f32; 2]) -> Self {
        Self {
            mode,
            extent: size[mode.block()],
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
    fn delta(self, inline: f32, block: f32) -> [f32; 2] {
        let inline = if self.mode.reversed { -inline } else { inline };
        match (self.mode.vertical, self.mode.from_right) {
            (false, _) => [inline, block],
            (true, false) => [block, inline],
            (true, true) => [-block, inline],
        }
    }
}

impl Flow {
    /// Physical offset from the unsplit border box and block size of each continuation.
    pub fn column_pieces(&self, id: Id) -> Vec<[f32; 3]> {
        let node = self.node(id);
        let Some(slice) = node.rare.as_ref().and_then(|r| r.column_slice.as_ref()) else {
            return Vec::new();
        };
        let axes = Axes::in_box(slice.mode, node.place.size);
        let end = slice.start + axes.extent;
        let first = slice
            .breaks
            .partition_point(|s| s[0] <= slice.start + 0.01)
            .saturating_sub(1);
        let [_, x, y] = slice.breaks[first];
        let mut start = slice.start;
        let mut pieces = Vec::new();
        for (i, &[_, dx, dy]) in slice.breaks.iter().enumerate().skip(first) {
            let stop = slice.breaks.get(i + 1).map_or(end, |p| p[0].min(end));
            let size = stop - start;
            let [mut left, top] = axes.delta(dx - x, dy - y + start - slice.start);
            if axes.mode.vertical && axes.mode.from_right {
                // Each continuation is anchored at its right edge.
                left += axes.extent - size;
            }
            pieces.push([left, top, size]);
            if stop >= end - 0.01 {
                break;
            }
            start = stop;
        }
        pieces
    }

    pub(super) fn split_positioned(&mut self, id: Id, holder: Id) {
        let p = &self.node(id).place;
        let area = self
            .node(holder)
            .rare
            .as_ref()
            .and_then(|r| r.column_slice.as_ref());
        let child = self.node(id).look.mode;
        if let Some(area) = area.filter(|area| {
            child.vertical == area.mode.vertical
                && (!child.vertical || child.from_right == area.mode.from_right)
        }) {
            let mode = area.mode;
            let axes = Axes::in_box(mode, self.node(holder).place.size);
            let size = p.size[mode.block()];
            let start = area.start + axes.offset(p.at, size);
            // Positioned descendants are laid out after balancing and may
            // need columns beyond the final in-flow fragment.
            let mut breaks = area.breaks.clone();
            if let Some([step, height]) = area.continuation {
                let end = start + size;
                let [mut at, mut x, mut y] = *breaks.last().unwrap();
                if height > 0.0 && at + height < end - 0.01 {
                    let mut extended = breaks.to_vec();
                    while extended.len() < 1000 && at + height < end - 0.01 {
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
            let [_, x, y] = breaks[index(area.start)];
            let [_, dx, dy] = breaks[index(start)];
            let slice = Slice {
                breaks,
                mode,
                start,
                continuation: area.continuation,
            };
            let node = self.node_mut(id);
            let [left, top] = axes.delta(dx - x, dy - y);
            node.place.at[0] += left;
            node.place.at[1] += top;
            node.rare().column_slice = Some(slice);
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
                each,
                gap,
                to == kids.len(),
            );
            if let Some(&k) = kids.get(to) {
                self.block(run, k);
            }
            from = to + 1;
        }
    }
    fn balance(&mut self, run: &mut Run, kids: &[Id], n: usize, each: f32, gap: f32, last: bool) {
        if kids.is_empty() {
            return;
        }
        let whole = std::mem::replace(&mut run.line, each);
        run.y = run.next_y();
        run.strut = Default::default();
        let (top, before) = (run.y, run.placed.len());
        self.flow(run, kids);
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
        let look = &self.node(run.owner).look;
        let fills = look.fills;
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
        let mut forced = Vec::new();
        let mut margins = Vec::new();
        let mut previous_end = None;
        for &id in &run.placed[before..] {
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
                forced.push(node.place.at[1]);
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
            if end || (filled && run.base.is_some()) {
                forced.push(node.place.at[1] + node.place.size[block]);
            }
        }
        let wrap = look.column_wrap.unwrap_or(look.column_height.is_some()) && limit.is_some();
        let row_gap = self.len(look.gap[0], run.base).unwrap_or(0.0).max(0.0);
        let (parts, rows) = self.parts(run, before, limit, &mut bottom, &mut forced);
        forced.sort_by(f32::total_cmp);
        let total = (bottom - top).max(0.0);
        let margins = together(margins);
        let split = |height: f32| {
            let mut starts = vec![top];
            // Find breaks in divisible space, pulling a break back to the
            // start of an indivisible line if it would bisect that line.
            let mut from = top;
            let mut next = 0;
            while height > 0.0 && starts.len() < 1000 {
                let mut stop = from + height;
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
                        stop = if a > from + 0.01 { a } else { b };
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
        // Sequential fill already knows its column size. Skip the
        // balancing search (and its temporary break lists) entirely.
        let mut high = if fills && (limit.is_some() || !nested_lines) {
            limit.unwrap_or(total)
        } else {
            let average = total / n as f32;
            let height = limit.map_or(average, |h| average.min(h).max(1.0));
            let tallest = rows.iter().map(|r| r[1] - r[0]).fold(0.0, f32::max);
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
        let starts = split(high);
        // The search may have ended between two line edges. Only use the
        // height actually occupied by the tallest balanced column.
        if (!fills || !forced.is_empty()) && !wrap {
            let tail = bottom - starts.last().copied().unwrap_or(top);
            let occupied = starts.windows(2).map(|w| w[1] - w[0]).fold(tail, f32::max);
            high = high.min(occupied);
        }
        let row_height = high + row_gap;
        let positions = |c: usize| if wrap { (c % n, c / n) } else { (c, 0) };
        let breaks: Rc<[[f32; 3]]> = starts
            .iter()
            .enumerate()
            .map(|(c, &y)| {
                let (column, row) = positions(c);
                [
                    y,
                    column as f32 * (each + gap),
                    top + row as f32 * row_height - y,
                ]
            })
            .collect();
        let shift = |y: f32| {
            let c = starts.partition_point(|s| *s <= y + 0.01).max(1) - 1;
            [breaks[c][1], breaks[c][2]]
        };
        let mut end = top;
        // The column shift and any extra block space consumed by
        // pushing a preceding item on the same track to a fresh column.
        let mut gone: Vec<([f32; 2], f32)> = Vec::with_capacity(parts.len());
        let mut pushed = HashMap::new();
        // Those in which something was moved. Another time they are to be laid
        // out anew and not taken as they are.
        let mut stirred = vec![false; parts.len()];
        for (i, part) in parts.iter().enumerate() {
            let id = part.id;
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
            let by = |y: f32| {
                let [a, b] = shift(from + y);
                axes.delta(a - up[0], b - up[1])
            };
            let mut advance = inherited;
            let track = part
                .up
                .filter(|_| part.parallel && !is_out && line.is_none())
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
            let p = &mut self.node_mut(id).place;
            let mut own = up;
            if let Some(line) = line {
                for f in &mut p.fragments {
                    // Its middle, as its edges are rounded.
                    let [a, b] = line(f);
                    let [x, y] = by((a + b) / 2.0);
                    moved = [moved[0] + x.abs(), moved[1] + y.abs()];
                    f.at = [f.at[0] + x, f.at[1] + y];
                    f.base += [x, y][axes.mode.block()];
                    end = end.max(from + up[1] + line(f)[1]);
                }
            } else if is_out {
                // It is put where it goes later on.
                // A specified top is resolved in the original containing
                // block in place_one. Moving its static x here would apply
                // the next column's offset twice.
                let [x, y] = if positioned && part.up.is_some_and(|u| parts[u].divided) {
                    [0.0; 2]
                } else {
                    by(axes.offset(p.still, 0.0))
                };
                moved = [x, y];
                p.still = [p.still[0] + x, p.still[1] + y];
            } else {
                let offset = axes.offset(p.at, p.size[block]);
                let at = from + offset;
                let mut placement = at;
                if let Some(&(previous_end, extra)) = track.and_then(|key| pushed.get(&key)) {
                    // Do not move intentionally overlapping grid items.
                    if at >= previous_end - 0.01 {
                        placement += extra;
                    }
                }
                if part.parallel && !part.divided {
                    // Push the indivisible item itself, leaving the
                    // container and items on other tracks in place.
                    let next = starts.partition_point(|&s| s <= placement + 0.01);
                    if let Some(&edge) = starts.get(next) {
                        if next != 0
                            && placement > starts[next - 1] + 0.01
                            && edge < placement + p.size[block] - 0.01
                        {
                            placement = edge;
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
                if part.divided && next.is_some_and(|s| *s < placement + size - 0.01) {
                    self.node_mut(id).rare().column_slice = Some(Slice {
                        breaks: breaks.clone(),
                        mode: run.mode,
                        start: placement,
                        continuation: (!wrap).then_some([each + gap, high]),
                    });
                    stirred[i] = true;
                }
            }
            if let Some(up) = part.up.filter(|_| moved != [0.0; 2]) {
                stirred[up] = true;
            }
            gone.push((own, advance));
        }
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
        let high = high.min((end - top).max(0.0)).max(hangs.unwrap_or(0.0));
        // The final set's rules extend to the end of a definite-height
        // multicol container, including any space left after balancing.
        let rule_height = if last && !wrap {
            remaining.unwrap_or(high).max(high)
        } else {
            high
        };
        let between = (1..starts.len()).filter_map(|c| {
            let (column, row) = positions(c);
            (column > 0).then_some([
                column as f32 * (each + gap) - gap / 2.0,
                top + row as f32 * row_height,
                rule_height,
            ])
        });
        let between: Vec<_> = between.collect();
        if !between.is_empty() {
            self.node_mut(run.owner).rare().between.extend(between);
        }
        let last_row = positions(starts.len() - 1).1;
        if last_row > 0 {
            let rows =
                (1..=last_row).map(|i| [0.0, top + i as f32 * row_height - row_gap / 2.0, whole]);
            self.node_mut(run.owner).rare().between_rows.extend(rows);
        }
        run.y = top + high + positions(starts.len() - 1).1 as f32 * row_height;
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
        move |f: &Fragment| {
            let y = axes.offset(f.at, f.size[block]);
            if f.size[block] > 0.0 {
                [y - before, y + f.size[block] + after]
            } else {
                [y, y]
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
        };
        let all = run.placed[before..].iter();
        let mut parts: Vec<Part> = all.map(|&id| part(id, None, 0.0, false)).collect();
        let mut rows: Vec<[f32; 2]> = Vec::new();
        let mut next = 0;
        while next < parts.len() {
            let Part { id, from, up, .. } = parts[next];
            let axes = up.map_or_else(Axes::default, |i| {
                Axes::in_box(run.mode, self.node(parts[i].id).place.size)
            });
            next += 1;
            let p = &self.node(id).place;
            if self.is_in_lines(id) {
                // Those that fill a block have been taken with it.
                if parts[next - 1].up.is_none_or(|u| !parts[u].lined) {
                    let line = self.around(id, block, axes);
                    rows.extend(p.fragments.iter().map(|f| line(f).map(|v| v + from)));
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
            let at = from + axes.offset(p.at, p.size[block]);
            let whole = [at, at + p.size[block]];
            // A forced break inside an ordinary block belongs to the
            // enclosing column set. Track items, floats and inner column
            // sets decide their own breaks. Top-level breaks are handled
            // alongside the margins in the caller.
            let look = &self.node(id).look;
            if up.is_none_or(|i| parts[i].passes_breaks) && !look.floats() {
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
                // Keep each block border intact. A break through the top
                // border has to move back to the start of the block.
                let border = run.mode.sides(p.border);
                if border.before > 0.0 {
                    let mut first_end = at + border.before;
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
                            first_end = first_end.max(at + axes.offset(child.at, size) + size);
                        }
                    }
                    rows.push([at, first_end]);
                }
                if border.after > 0.0 {
                    rows.push([whole[1] - border.after, whole[1]]);
                }
            }
            let mut kids = match divided {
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
                        !parts[i].parallel && self.single_column_track(parts[i].id)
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
            if is_lined {
                let axes = Axes::in_box(run.mode, self.node(id).place.size);
                let mut lines: Vec<[f32; 2]> = Vec::new();
                for &k in &kids {
                    let p = &self.node(k).place;
                    match self.is_in_lines(k) {
                        true => lines.extend(p.fragments.iter().map(self.around(k, block, axes))),
                        false => {
                            let y = axes.offset(p.at, p.size[block]);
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
                match lines.len() {
                    0 => (),
                    n if n < first + last => {
                        // Keep actual lines together. An explicit minimum
                        // block size can leave divisible space below them.
                        lines[0][0] = 0.0;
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
                rows.extend(lines.iter().map(|l| [at + l[0], at + l[1]]));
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
                    axes.offset(p.at, p.size[block])
                };
                kids.sort_by(|a, b| offset(a).total_cmp(&offset(b)));
            }
            parts.extend(
                kids.into_iter()
                    .map(|k| part(k, Some(next - 1), at, parallel)),
            );
        }
        (parts, together(rows))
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
        // Table parts use a common physical row origin. Do not
        // reinterpret it as a vertical progression, or split a cell's
        // own nested column set a second time.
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
            | Display::Caption => !look.mode.vertical && look.columns.is_none(),
            _ => false,
        };
        matches!(n.kind, Kind::Box | Kind::Anonymous)
            && splittable
            // A child already split in an inner context retains its own
            // breaks. Spanners and whole children can still break outside.
            && n.rare.as_ref().is_none_or(|r| r.column_slice.is_none())
            && look.overflow == [Overflow::Visible; 2]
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
            // Table sections, rows and cells share the table's origin.
            if self.is_in_lines(k) {
                work.extend(n.kids.iter().rev());
            } else if n.place.holder == id
                && (n.look.display.is_group() || n.look.display == Display::Row)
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
