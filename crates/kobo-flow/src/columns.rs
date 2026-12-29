//! Text in columns, in a simple form: what is in it is laid out as one long
//! column, which is then cut between blocks and lines.

use crate::block::Run;
use crate::style::{Display, Overflow};
use crate::{text, Done, Flow, Fragment, Id, Kind};

impl Flow {
    pub(crate) fn columns(&mut self, run: &mut Run, id: Id, kids: &[Id]) {
        let look = self.node(id).look.clone();
        let Some((count, width)) = look.columns else {
            return;
        };
        if let Some(r) = &mut self.node_mut(id).rare {
            r.between = Vec::new();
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
        let lines_before = (run.first.take(), run.last.take());
        self.flow(run, kids);
        let bottom = run.next_y();
        run.line = whole;
        if self.cut {
            // The next time goes on with the lines there are, from where they
            // were before they went to their columns.
            return;
        }
        let block = run.mode.block();
        let fills = self.node(run.owner).look.fills;
        let (parts, rows) = self.parts(run, before);
        // Where a column ends whatever there is room for.
        let mut told: Vec<f32> = Vec::new();
        for p in &parts {
            let n = self.node(p.id);
            if n.look.parts != [false; 2] && !n.look.is_out() && !self.is_in_lines(p.id) {
                let at = p.from + n.place.at[1];
                let edges = [at, at + n.place.size[block]];
                let is_told = |i: &usize| n.look.parts[*i];
                told.extend([0, 1].into_iter().filter(is_told).map(|i| edges[i]));
            }
        }
        told.sort_by(f32::total_cmp);
        let split = |height: f32| {
            let mut starts = vec![top];
            let mut told = told.iter().peekable();
            for r in &rows {
                let from = *starts.last().unwrap_or(&top);
                let mut ends = r[1] - from > height + 0.01;
                while told.next_if(|t| **t <= r[0] + 0.01).is_some() {
                    ends = true;
                }
                if ends && r[0] > from {
                    starts.push(r[0]);
                }
            }
            starts
        };
        let total = (bottom - top).max(0.0);
        let height = match run.base {
            Some(h) if h > 0.0 => (total / n as f32).min(h).max(1.0),
            _ => total / n as f32,
        };
        // The lowest height at which all go into so many columns: it is one at
        // which some piece ends.
        let tallest = rows.iter().map(|r| r[1] - r[0]).fold(0.0, f32::max);
        let (mut low, mut high) = (height.max(tallest), total);
        let n = n.max(split(total).len());
        if fills && run.base.is_none() && !self.is_in_columns(run.owner) {
            // One after the other, and there is no end to the first. In other
            // columns it ends with the one that it stands in.
            low = high;
        }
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
        if let Some(h) = run.base.filter(|h| *h > 0.0 && fills) {
            high = h;
        }
        let starts = split(high);
        let shift = |y: f32| {
            let c = starts.partition_point(|s| *s <= y + 0.01).max(1) - 1;
            [c as f32 * (each + gap), top - starts[c]]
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
            let by = |y: f32| {
                let [a, b] = shift(part.from + y);
                [a - up[0], b - up[1]]
            };
            let n = self.node_mut(id);
            let p = &mut n.place;
            let mut own = up;
            if let Some(line) = line {
                for f in &mut p.fragments {
                    // Its middle, as its edges are rounded.
                    let [a, b] = line(f);
                    let [x, y] = by((a + b) / 2.0);
                    moved = [moved[0] + x.abs(), moved[1] + y.abs()];
                    stands(part.from + f.base);
                    f.at = [f.at[0] + x, f.at[1] + y];
                    f.base += y;
                    end = end.max(part.from + up[1] + line(f)[1]);
                }
            } else if is_out {
                // It is put where it goes later on.
                let [x, y] = by(p.still[1]);
                moved = [x, y];
                p.still = [p.still[0] + x, p.still[1] + y];
            } else {
                let at = part.from + p.at[1];
                if let Some(Done::InFlow(_, out)) = n.done() {
                    let own = out.stands_on().into_iter().flatten();
                    own.for_each(|y| stands(at + y));
                }
                let p = &mut n.place;
                own = shift(at);
                let [x, y] = by(p.at[1]);
                moved = [x, y];
                p.at = [p.at[0] + x, p.at[1] + y];
                let mut high = p.size[block];
                // Its first piece is the one that has its background.
                let next = starts.get(starts.partition_point(|s| *s <= at + 0.01));
                if let Some(next) = next.filter(|s| part.divided && **s < at + high - 0.01) {
                    high = next - at;
                    p.size[block] = high;
                    stirred[i] = true;
                }
                end = end.max(at + own[1] + high);
            }
            if let Some(up) = part.up.filter(|_| moved != [0.0; 2]) {
                stirred[up] = true;
            }
            gone.push(own);
        }
        let has_lines = lines[0].is_finite();
        run.first = lines_before.0.or(has_lines.then_some(lines[0]));
        run.last = has_lines.then_some(lines[1]).or(lines_before.1);
        // Each is in one that comes before it here.
        for (i, part) in parts.iter().enumerate().rev() {
            if !stirred[i] {
                continue;
            }
            if let Some(Done::InFlow(_, out)) = self.node_mut(part.id).done.as_deref_mut() {
                out.mixed = true;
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
        let between = (1..starts.len()).map(|c| [c as f32 * (each + gap) - gap / 2.0, top, high]);
        let between: Vec<_> = between.collect();
        if !between.is_empty() {
            self.node_mut(run.owner).rare().between.extend(between);
        }
        run.y = top + high;
        run.strut = Default::default();
        run.mixed = true;
    }
    /// Whether a box stands in the columns of another one.
    fn is_in_columns(&self, id: Id) -> bool {
        let up = |id: &Id| Some(self.node(*id).parent).filter(|u| *u != crate::PAGE);
        std::iter::successors(up(&id), up).any(|u| self.node(u).look.columns.is_some())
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
            let kids = match self.is_divided(id, run) {
                true => self.held_by(id),
                false => Vec::new(),
            };
            if kids.is_empty() {
                let up = parts[next - 1].up;
                let is_taken = up.is_some_and(|u| parts[u].lined);
                if !is_taken {
                    rows.push(whole);
                }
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
            && matches!(look.display, Display::Block | Display::ListItem)
            && matches!(n.done(), Some(Done::InFlow(..)))
            && look.overflow == [Overflow::Visible; 2]
            && look.mode == run.mode
            && !(look.mode.vertical || look.mode.reversed)
            && !look.unbroken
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
