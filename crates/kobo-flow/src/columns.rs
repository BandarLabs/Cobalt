//! Text in columns, in a simple form: what is in it is laid out as one long
//! column, which is then cut between blocks and lines.

use crate::block::Run;
use crate::{text, Flow, Fragment, Id};

impl Flow {
    pub(crate) fn columns(&mut self, run: &mut Run, id: Id, kids: &[Id]) {
        let look = self.node(id).look.clone();
        let Some((count, width)) = look.columns else {
            return;
        };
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
        let bottom = run.next_y();
        run.line = whole;
        let block = run.mode.block();
        // A piece of text goes as far as its line does.
        let around = |flow: &Flow, id: Id| {
            let look = &flow.node(id).look;
            let m = text::metrics(&*flow.fonts, look);
            let line = text::line_height(&*flow.fonts, look);
            let more = ((line - m.ascent - m.descent) / 2.0).max(0.0);
            move |f: &Fragment| match f.size[block] > 0.0 {
                true => (f.at[1] - more, f.at[1] + f.size[block] + more),
                false => (f.at[1], f.at[1]),
            }
        };
        // The pieces that stay whole, as where each begins and ends.
        let mut pieces: Vec<(f32, f32)> = Vec::new();
        for &id in &run.placed[before..] {
            let p = &self.node(id).place;
            if self.is_in_lines(id) {
                pieces.extend(p.fragments.iter().map(around(self, id)));
            } else if !self.node(id).look.is_out() {
                pieces.push((p.at[1], p.at[1] + p.size[block]));
            }
        }
        pieces.sort_by(|a, b| a.0.total_cmp(&b.0));
        // Pieces side by side go together.
        let mut rows: Vec<(f32, f32)> = Vec::new();
        for p in pieces {
            match rows.last_mut() {
                Some(r) if p.0 < r.1 - 0.5 => r.1 = r.1.max(p.1),
                _ => rows.push(p),
            }
        }
        let split = |height: f32| {
            let mut starts = vec![top];
            for r in &rows {
                let from = *starts.last().unwrap_or(&top);
                if r.1 - from > height + 0.01 && r.0 > from {
                    starts.push(r.0);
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
        let tallest = rows.iter().map(|r| r.1 - r.0).fold(0.0, f32::max);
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
        let starts = split(high);
        let shift = |y: f32| {
            let c = starts.iter().rposition(|s| *s <= y + 0.01).unwrap_or(0);
            (c as f32 * (each + gap), top - starts[c])
        };
        let mut end = top;
        for &id in &run.placed[before..] {
            let line = self.is_in_lines(id).then(|| around(self, id));
            let is_out = self.node(id).look.is_out();
            let p = &mut self.node_mut(id).place;
            if let Some(line) = line {
                for f in &mut p.fragments {
                    let (x, y) = shift(f.at[1]);
                    f.at = [f.at[0] + x, f.at[1] + y];
                    f.base += y;
                    end = end.max(line(f).1);
                }
            } else if is_out {
                // It is put where it goes later on.
                let (x, y) = shift(p.still[1]);
                p.still = [p.still[0] + x, p.still[1] + y];
            } else {
                let (x, y) = shift(p.at[1]);
                p.at = [p.at[0] + x, p.at[1] + y];
                end = end.max(p.at[1] + p.size[block]);
            }
        }
        run.y = top + high.min((end - top).max(0.0));
        run.strut = Default::default();
        run.mixed = true;
    }
}
