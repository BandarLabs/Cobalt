//! Text in columns, in a simple form: what is in it is laid out as one long
//! column, which is then cut between blocks and lines.

use std::rc::Rc;

use crate::block::Run;
use crate::style::{Display, Overflow};
use crate::{text, Done, Flow, Fragment, Id, Kind};

/// All boxes in a column set share a single list of breaks. Keeping the
/// unsliced size means percentages and absolute offsets still refer to the
/// entire containing block. Expand only the box being painted.
#[derive(Debug, Clone)]
pub(super) struct Slice {
    breaks: Rc<[[f32; 3]]>,
    start: f32,
}
impl Flow {
    /// Offset from the first border box and height of each continuation.
    pub fn column_pieces(&self, id: Id) -> Vec<[f32; 3]> {
        let node = self.node(id);
        let Some(slice) = node.rare.as_ref().and_then(|r| r.column_slice.as_ref()) else {
            return Vec::new();
        };
        let end = slice.start + node.place.size[1];
        let first = slice
            .breaks
            .partition_point(|s| s[0] <= slice.start + 0.01)
            .saturating_sub(1);
        let [_, x, y] = slice.breaks[first];
        let mut start = slice.start;
        let mut pieces = Vec::new();
        for (i, &[_, dx, dy]) in slice.breaks.iter().enumerate().skip(first) {
            let stop = slice.breaks.get(i + 1).map_or(end, |p| p[0].min(end));
            pieces.push([dx - x, dy - y + start - slice.start, stop - start]);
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
        if let Some(area) = area {
            let start = area.start + p.at[1];
            let index = |y| {
                area.breaks
                    .partition_point(|s| s[0] <= y + 0.01)
                    .saturating_sub(1)
            };
            let [_, x, y] = area.breaks[index(area.start)];
            let [_, dx, dy] = area.breaks[index(start)];
            let slice = Slice {
                breaks: area.breaks.clone(),
                start,
            };
            let node = self.node_mut(id);
            node.place.at[0] += dx - x;
            node.place.at[1] += dy - y;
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
                let look = &self.node(*k).look;
                look.column_span_all && !self.is_inline(*k) && !look.is_out() && !look.floats()
            };
            let to = kids[from..]
                .iter()
                .position(goes_over)
                .map_or(kids.len(), |i| from + i);
            self.balance(run, &kids[from..to], n as usize, each, gap);
            if let Some(&k) = kids.get(to) {
                self.block(run, k);
            }
            from = to + 1;
        }
    }
    fn balance(&mut self, run: &mut Run, kids: &[Id], n: usize, each: f32, gap: f32) {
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
        let limit = look
            .column_height
            .or(run.base)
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
        for &id in &run.placed[before..] {
            let node = self.node(id);
            if node.look.is_out() || self.is_inline(id) || node.look.floats() {
                continue;
            }
            let [start, end] = node.look.column_breaks;
            if start {
                forced.push(node.place.at[1]);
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
        forced.sort_by(f32::total_cmp);
        let wrap = look.column_wrap.unwrap_or(look.column_height.is_some()) && limit.is_some();
        let row_gap = self.len(look.gap[0], run.base).unwrap_or(0.0).max(0.0);
        let total = (bottom - top).max(0.0);
        let (parts, rows) = self.parts(run, before);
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
                if stop <= from || stop >= bottom - 0.01 {
                    break;
                }
                starts.push(stop);
                from = stop;
            }
            starts
        };
        let height = match limit {
            Some(h) if h > 0.0 => (total / n as f32).min(h).max(1.0),
            _ => total / n as f32,
        };
        // The lowest height at which all go into so many columns: it is one at
        // which some piece ends.
        let tallest = rows.iter().map(|r| r[1] - r[0]).fold(0.0, f32::max);
        let (mut low, mut high) = (height.max(tallest), total);
        for _ in 0..24 {
            if high - low < 0.5 {
                break;
            }
            let mid = (low + high) / 2.0;
            match split(mid).len() <= n {
                true => high = mid,
                false => low = mid,
            }
        }
        if split(low).len() <= n {
            high = low;
        }
        if let Some(h) = limit {
            high = if fills { h } else { high.min(h) };
        } else if fills && !nested_lines {
            // Without a height constraint sequential fill uses the first
            // column until an explicit break or the end of the content.
            high = total;
        }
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
        // How far each part has gone, for those that are measured from it.
        let mut gone: Vec<[f32; 2]> = Vec::with_capacity(parts.len());
        // Those in which something was moved. Another time they are to be laid
        // out anew and not taken as they are.
        let mut stirred = vec![false; parts.len()];
        for (i, part) in parts.iter().enumerate() {
            let id = part.id;
            let mut moved = [0.0; 2];
            let up = part.up.map_or([0.0; 2], |i| gone[i]);
            let line = self.is_in_lines(id).then(|| self.around(id, block));
            let is_out = self.node(id).look.is_out();
            let top_given = !self.node(id).look.inset[0].is_auto();
            let by = |y: f32| {
                let [a, b] = shift(part.from + y);
                [a - up[0], b - up[1]]
            };
            let p = &mut self.node_mut(id).place;
            let mut own = up;
            if let Some(line) = line {
                for f in &mut p.fragments {
                    // Its middle, as its edges are rounded.
                    let [a, b] = line(f);
                    let [x, y] = by((a + b) / 2.0);
                    moved = [moved[0] + x.abs(), moved[1] + y.abs()];
                    f.at = [f.at[0] + x, f.at[1] + y];
                    f.base += y;
                    end = end.max(part.from + up[1] + line(f)[1]);
                }
            } else if is_out {
                // It is put where it goes later on.
                // A specified top is resolved in the original containing
                // block in place_one. Moving its static x here would apply
                // the next column's offset twice.
                let [x, y] = if top_given && part.up.is_some_and(|u| parts[u].divided) {
                    [0.0; 2]
                } else {
                    by(p.still[1])
                };
                moved = [x, y];
                p.still = [p.still[0] + x, p.still[1] + y];
            } else {
                let at = part.from + p.at[1];
                own = shift(at);
                let [x, y] = by(p.at[1]);
                moved = [x, y];
                p.at = [p.at[0] + x, p.at[1] + y];
                let size = p.size[block];
                end = end.max(at + own[1] + size);
                let next = starts.get(starts.partition_point(|s| *s <= at + 0.01));
                if part.divided && next.is_some_and(|s| *s < at + size - 0.01) {
                    self.node_mut(id).rare().column_slice = Some(Slice {
                        breaks: breaks.clone(),
                        start: at,
                    });
                    stirred[i] = true;
                }
            }
            if let Some(up) = part.up.filter(|_| moved != [0.0; 2]) {
                stirred[up] = true;
            }
            gone.push(own);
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
        let hangs = run.floats.take(|y| shift(y - before)[1]);
        let hangs = hangs.map_or(0.0, |y| y - before - top);
        let high = high.min((end - top).max(0.0)).max(hangs);
        let between = (1..starts.len()).filter_map(|c| {
            let (column, row) = positions(c);
            (column > 0).then_some([
                column as f32 * (each + gap) - gap / 2.0,
                top + row as f32 * row_height,
                high,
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
    fn around(&self, id: Id, block: usize) -> impl Fn(&Fragment) -> [f32; 2] {
        let look = &self.node(id).look;
        let m = text::metrics(&*self.fonts, look);
        let line = text::line_height(&*self.fonts, look);
        // Lines may be closer together than the letters of the font are high.
        let more = ((line - m.ascent - m.descent) / 2.0).max(-0.4 * (m.ascent + m.descent));
        move |f: &Fragment| match f.size[block] > 0.0 {
            true => [f.at[1] - more, f.at[1] + f.size[block] + more],
            false => [f.at[1], f.at[1]],
        }
    }
    /// All that is to be moved, each after what it is measured from, and the
    /// pieces that stay whole, as where each begins and ends.
    fn parts(&mut self, run: &Run, before: usize) -> (Vec<Part>, Vec<[f32; 2]>) {
        let block = run.mode.block();
        let part = |id: Id, up: Option<usize>, from: f32| Part {
            id,
            up,
            from,
            divided: false,
            lined: false,
        };
        let all = run.placed[before..].iter();
        let mut parts: Vec<Part> = all.map(|&id| part(id, None, 0.0)).collect();
        let mut rows: Vec<[f32; 2]> = Vec::new();
        let mut next = 0;
        while next < parts.len() {
            let Part { id, from, .. } = parts[next];
            next += 1;
            let p = &self.node(id).place;
            if self.is_in_lines(id) {
                // Those that fill a block have been taken with it.
                if parts[next - 1].up.is_none_or(|u| !parts[u].lined) {
                    rows.extend(p.fragments.iter().map(self.around(id, block)));
                }
                continue;
            }
            if self.node(id).look.is_out() {
                continue;
            }
            let at = from + p.at[1];
            let whole = [at, at + p.size[block]];
            let divided = self.is_divided(id, run);
            let kids = match divided {
                true => self.held_by(id),
                false => Vec::new(),
            };
            if kids.is_empty() {
                let up = parts[next - 1].up;
                let is_taken = up.is_some_and(|u| parts[u].lined);
                if !is_taken && !divided {
                    rows.push(whole);
                }
                parts[next - 1].divided = divided;
                continue;
            }
            let in_lines = |k: &Id| self.is_in_lines(*k) || self.is_inline(*k);
            let is_lined = kids.iter().all(in_lines);
            if is_lined {
                let mut lines: Vec<[f32; 2]> = Vec::new();
                for &k in &kids {
                    let p = &self.node(k).place;
                    match self.is_in_lines(k) {
                        true => lines.extend(p.fragments.iter().map(self.around(k, block))),
                        false => lines.push([p.at[1], p.at[1] + p.size[block]]),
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
                    n if n < first + last => lines = vec![[0.0, whole[1] - at]],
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
            parts.extend(kids.into_iter().map(|k| part(k, Some(next - 1), at)));
        }
        (parts, together(rows))
    }
    /// Whether what is in a block may go to more than one column.
    fn is_divided(&self, id: Id, run: &Run) -> bool {
        let n = self.node(id);
        let look = &n.look;
        matches!(n.kind, Kind::Box | Kind::Anonymous)
            && matches!(look.display, Display::Block | Display::ListItem | Display::Flex | Display::Grid | Display::FlowRoot)
            // A child already split in an inner context retains its own
            // breaks. Spanners and whole children can still break outside.
            && n.rare.as_ref().is_none_or(|r| r.column_slice.is_none())
            && look.overflow == [Overflow::Visible; 2]
            && look.mode == run.mode
            && !(look.mode.vertical || look.mode.reversed)
            && !look.unbroken
            // Size containment makes a box monolithic in its block axis.
            // Inline-size containment alone still permits fragmentation.
            && !look.ignores_contents[run.mode.block()]
            && !look.floats()
            && !n.kids.iter().any(|&k| self.node(k).look.floats())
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
            if self.is_in_lines(k) {
                work.extend(self.node(k).kids.iter().rev());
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
