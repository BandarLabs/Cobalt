//! Tables: which cell is where, how wide columns and how high rows are.

use crate::block::across_ratio;
use crate::style::{Baseline, Display, Look, Mode, Position, Style, Turned, VerticalAlign, Which};
use crate::{Ask, Done, Flow, Got, Id, Kind, Len, Place, Room};
use std::ops::Range;
use std::rc::Rc;

/// Rows and columns beyond this are left out.
const MOST: usize = 10_000;
/// Cells in a table up to which borders are shared.
const LINES: usize = 1_000_000;

struct Cell {
    id: Id,
    row: usize,
    column: usize,
    rows: usize,
    columns: usize,
}
#[derive(Default)]
struct Grid {
    captions: Vec<Id>,
    /// What says something about columns, each with how many it is for.
    tracks: Vec<(Id, usize)>,
    /// Groups that have columns of their own in them, with the first column
    /// and the one after the last.
    groups_of_tracks: Vec<(Id, usize, usize)>,
    groups: Vec<(Id, usize, usize)>,
    rows: Vec<Id>,
    cells: Vec<Cell>,
    columns: usize,
    /// Whether there are columns or rows that are put away. Most tables have
    /// none.
    folds: [bool; 2],
}
#[derive(Clone, Copy, Default, Debug)]
struct Column {
    least: f32,
    most: f32,
    named: bool,
    share: Option<f32>,
    /// What comes to the share: the edges of the cell that asks for it, where
    /// columns go by the first row alone.
    edges: f32,
}

impl Flow {
    /// The boxes of a block or of what runs along lines. Parts of tables that
    /// stand there by themselves get a table made around them.
    pub(crate) fn flow_boxes(&mut self, id: Id) -> Rc<[Id]> {
        let n = self.node(id);
        if n.look.skips_contents {
            return Rc::default();
        }
        if let Some(b) = &n.boxes {
            return b.clone();
        }
        let kids = n.kids.clone();
        // A picture is put into a cell and never is one. If it were wrapped here,
        // the cell made for it would wrap it again, and so on without an end.
        let is_part = |flow: &Flow, k: Id| {
            let n = flow.node(k);
            let l = &n.look;
            l.display.is_table_part()
                && !matches!(n.kind, Kind::Replaced(_))
                && !l.is_out()
                && !l.floats()
        };
        let own = n.look.display;
        if own.is_table() || own.is_flex() || own.is_grid() {
            return kids;
        }
        if own.is_table_part() && !matches!(own, Display::Cell | Display::Caption) {
            return kids;
        }
        let is_above = |flow: &Flow, k: Id| {
            let l = &flow.node(k).look;
            l.display == Display::RubyText && !l.is_out() && !l.floats()
        };
        let has_above = own == Display::Inline && kids.iter().any(|&k| is_above(self, k));
        if !kids.iter().any(|&k| is_part(self, k)) {
            return match has_above {
                true => self.with_text_above(id, &kids),
                false => kids,
            };
        }
        let make = match own == Display::Inline {
            true => Display::InlineTable,
            false => Display::Table,
        };
        let look = Look::new(n.look.style.anonymous(make));
        let mut out: Vec<Id> = Vec::new();
        let mut parts: Vec<Id> = Vec::new();
        let mut blank: Vec<Id> = Vec::new();
        for &k in kids.iter() {
            if is_part(self, k) {
                // White space between two of them is nothing.
                blank.drain(..).for_each(|b| self.leave_out(b));
                parts.push(k);
                continue;
            }
            if !parts.is_empty() && self.is_white(k) {
                blank.push(k);
                continue;
            }
            if !parts.is_empty() {
                out.push(self.wrap(id, look.clone(), &parts));
                parts.clear();
                out.append(&mut blank);
            }
            out.push(k);
        }
        if !parts.is_empty() {
            out.push(self.wrap(id, look, &parts));
            out.append(&mut blank);
        }
        if has_above {
            return self.with_text_above(id, &out);
        }
        let out: Rc<[Id]> = out.into();
        self.node_mut(id).boxes = Some(out.clone());
        out
    }
    /// Whether this is a text with nothing in it but white space that is not
    /// shown. Other boxes count for a table even when they are empty.
    /// Between the parts of a table that is nothing, whatever its style says.
    fn is_white(&self, id: Id) -> bool {
        let n = self.node(id);
        let is_white = |b: u8| matches!(b, b' ' | b'\t' | b'\n' | b'\r');
        matches!(&n.kind, Kind::Text(t) if t.bytes().skip(n.taken as usize).all(is_white))
    }
    /// Whether anything stands in a cell that is not placed on its own.
    fn has_contents(&self, id: Id) -> bool {
        let n = self.node(id);
        let is_nothing = |k: Id| self.is_white(k) && self.is_blank(k);
        (n.kids.iter()).any(|&k| !self.node(k).look.is_out() && !is_nothing(k))
    }
    /// A box is no longer laid out, so it is not where it was.
    fn leave_out(&mut self, id: Id) {
        self.node_mut(id).place = Place::default();
    }
    /// Puts small text and what it stands above into one box each, which goes
    /// along the line as a whole.
    fn with_text_above(&mut self, id: Id, kids: &[Id]) -> Rc<[Id]> {
        let look = self.node(id).look.clone();
        // What stands over a line that runs downwards is at its right, which
        // is where the next one comes when lines follow each other to there.
        let mode = look.mode;
        let is_mirrored = mode.vertical && !mode.from_right && look.font.turned() != Turned::Upward;
        let words_first = look.ruby_under != is_mirrored;
        let pair = Look::new(Style {
            indent: Len::ZERO,
            // The words stand on the line, wherever the small text is.
            baseline: match words_first {
                true => Baseline::First,
                false => Baseline::Usual,
            },
            ..look.style.anonymous(Display::InlineBlock)
        });
        let below = Look::new(Style {
            indent: Len::ZERO,
            align: look.ruby_align,
            align_last: None,
            ruby_base: true,
            // The small text stands right on its letters.
            line_height: Some(look.font.size),
            ..look.style.anonymous(Display::Block)
        });
        let mut out: Vec<Id> = Vec::new();
        let mut parts: Vec<Id> = Vec::new();
        for &k in kids {
            if self.node(k).look.display != Display::RubyText {
                parts.push(k);
                continue;
            }
            let base = self.wrap(id, below.clone(), &parts);
            parts.clear();
            let both = match words_first {
                true => [base, k],
                false => [k, base],
            };
            out.push(self.wrap(id, pair.clone(), &both));
        }
        out.append(&mut parts);
        let out: Rc<[Id]> = out.into();
        self.node_mut(id).boxes = Some(out.clone());
        out
    }
    /// The boxes of a table or a part of one, with what does not belong there
    /// put into rows and cells made for it.
    fn table_boxes(&mut self, id: Id, takes: fn(Display) -> bool, make: Display) -> Rc<[Id]> {
        if let Some(b) = &self.node(id).boxes {
            return b.clone();
        }
        let kids = self.node(id).kids.clone();
        let mut out = Vec::new();
        let mut stray = Vec::new();
        let look = self.node(id).look.clone();
        let done = |flow: &mut Flow, stray: &mut Vec<Id>, out: &mut Vec<Id>| {
            if !stray.is_empty() {
                let look = Look::new(look.style.anonymous(make));
                out.push(flow.wrap(id, look, stray));
            }
            stray.clear();
        };
        let belongs = |flow: &Flow, k: Id| {
            let n = flow.node(k);
            let is_box = !matches!(n.kind, Kind::Text(_) | Kind::Replaced(_));
            is_box && takes(n.look.display) && !n.look.is_out()
        };
        for (i, &k) in kids.iter().enumerate() {
            // White space that is kept shows before what gets a cell of its own.
            let is_between = |flow: &Flow| {
                let next = kids[i..].iter().find(|&&k| !flow.is_white(k));
                flow.is_blank(k) || next.is_none_or(|&k| belongs(flow, k))
            };
            if belongs(self, k) {
                done(self, &mut stray, &mut out);
                out.push(k);
            } else if stray.is_empty() && self.is_white(k) && is_between(self) {
                self.leave_out(k);
            } else {
                stray.push(k);
            }
        }
        done(self, &mut stray, &mut out);
        let out: Rc<[Id]> = out.into();
        self.node_mut(id).boxes = Some(out.clone());
        out
    }
    pub(crate) fn learn_borders(&mut self, id: Id) {
        self.cells(id);
    }
    fn cells(&mut self, id: Id) -> Grid {
        let mut g = Grid::default();
        let all = self.table_boxes(
            id,
            |d| d.is_table_part() && d != Display::Cell,
            Display::Row,
        );
        // Where rows come from: heads first, feet last.
        let mut parts: [Vec<(Option<Id>, Vec<Id>)>; 3] = Default::default();
        for &k in all.iter() {
            let d = self.node(k).look.display;
            match d {
                Display::Caption => g.captions.push(k),
                Display::Column => {
                    let n = usize::from(self.node(k).spans[0]);
                    g.tracks.push((k, n));
                }
                Display::ColumnGroup => {
                    let inner: Vec<Id> = self.node(k).kids.iter().copied().collect();
                    let cols: Vec<Id> = inner
                        .into_iter()
                        .filter(|&c| self.node(c).look.display == Display::Column)
                        .collect();
                    if cols.is_empty() {
                        g.tracks.push((k, usize::from(self.node(k).spans[0])));
                    }
                    let from = g.tracks.iter().map(|t| t.1).sum();
                    for &c in &cols {
                        g.tracks.push((c, usize::from(self.node(c).spans[0])));
                    }
                    if !cols.is_empty() {
                        let to = g.tracks.iter().map(|t| t.1).sum();
                        g.groups_of_tracks.push((k, from, to));
                    }
                }
                Display::Row => match parts[1].last_mut() {
                    Some((None, rows)) => rows.push(k),
                    _ => parts[1].push((None, vec![k])),
                },
                d => {
                    let rows = self.table_boxes(k, |d| d == Display::Row, Display::Row);
                    let at = match d {
                        Display::HeadGroup if parts[0].is_empty() => 0,
                        Display::FootGroup if parts[2].is_empty() => 2,
                        _ => 1,
                    };
                    parts[at].push((Some(k), rows.to_vec()));
                }
            }
        }
        // Until which row each column is taken from above.
        let mut taken: Vec<usize> = Vec::new();
        for (group, rows) in parts.into_iter().flatten() {
            let first = g.rows.len();
            // A cell does not reach into rows that are not there any more.
            let last = (first + rows.len()).min(MOST);
            for r in rows {
                let row = g.rows.len();
                if row >= MOST {
                    break;
                }
                g.rows.push(r);
                let cells = self.table_boxes(r, |d| d == Display::Cell, Display::Cell);
                let mut at = 0;
                for &c in cells.iter() {
                    while taken.get(at).is_some_and(|&t| t > row) {
                        at += 1;
                    }
                    let [columns, rows] = self.node(c).spans.map(usize::from);
                    if at + columns > MOST {
                        break;
                    }
                    let rows = if rows == 0 { MOST } else { rows };
                    let rows = rows.min(last - row).max(1);
                    if taken.len() < at + columns {
                        taken.resize(at + columns, 0);
                    }
                    for t in &mut taken[at..at + columns] {
                        *t = row + rows;
                    }
                    g.cells.push(Cell {
                        id: c,
                        row,
                        column: at,
                        rows,
                        columns,
                    });
                    at += columns;
                }
            }
            if let Some(k) = group {
                g.groups.push((k, first, g.rows.len()));
            }
        }
        let named: usize = g.tracks.iter().map(|t| t.1).sum();
        g.columns = taken.len().max(named.min(MOST));
        self.merge_columns(id, &mut g);
        g.folds = [
            g.tracks.iter().any(|t| self.is_folded(t.0)),
            g.rows.iter().any(|r| self.is_folded(*r)),
        ];
        if self.node(id).look.collapse_borders {
            self.share_borders(id, &g);
        }
        g
    }
    /// Takes out the columns that no cell begins in and that nothing says a
    /// width for: they are one with the column before them, and there is no
    /// room between the two.
    fn merge_columns(&self, id: Id, g: &mut Grid) {
        let look = &self.node(id).look;
        let a = look.mode.line();
        if is_fixed(look, a) {
            return;
        }
        let mut stays = vec![false; g.columns];
        for c in &g.cells {
            stays[c.column] = true;
        }
        if stays.iter().all(|s| *s) {
            return;
        }
        let mut at = 0;
        for &(t, n) in &g.tracks {
            let n = n.min(g.columns - at);
            let up = &self.node(self.node(t).parent).look;
            let in_group = up.display == Display::ColumnGroup && !up.size[a].is_auto();
            if in_group || !self.node(t).look.size[a].is_auto() {
                stays[at..at + n].fill(true);
            }
            at += n;
        }
        // The number that each column has among those that stay.
        let mut now = Vec::with_capacity(stays.len() + 1);
        let mut count = 0;
        for s in &stays {
            now.push(count);
            count += usize::from(*s);
        }
        now.push(count);
        let new = |n: usize| now[n.min(stays.len())];
        for c in &mut g.cells {
            let end = new(c.column + c.columns);
            c.column = new(c.column);
            c.columns = (end - c.column).max(1);
        }
        let mut at = 0;
        for t in &mut g.tracks {
            let from = at;
            at += t.1;
            t.1 = new(at) - new(from);
        }
        for t in &mut g.groups_of_tracks {
            (t.1, t.2) = (new(t.1), new(t.2));
        }
        g.columns = count;
    }
    /// Where the borders of cells meet, the widest one is there for all of
    /// them, and each cell gives half of the room for it. Those of rows, of
    /// columns and of the table itself count too.
    fn share_borders(&mut self, id: Id, g: &Grid) {
        let (rows, columns) = (g.rows.len(), g.columns);
        // Every one of so many cells with a line of its own would take more
        // memory than there is.
        if rows == 0 || columns == 0 || rows * columns > LINES {
            return;
        }
        let mode = self.node(id).look.mode;
        let sides = mode.sides([0usize, 1, 2, 3]);
        let (start, end) = (sides.start, sides.end);
        let (before, after) = (sides.before, sides.after);
        // The lines beside the columns, row by row, and those between rows.
        let across = columns + 1;
        let mut beside = vec![0.0f32; rows * across];
        let mut between = vec![0.0f32; (rows + 1) * columns];
        let whole = (0, 0, rows, columns);
        let mut parts = vec![(id, whole)];
        let track = |k: Id, from: usize, to: usize| {
            let (from, to) = (from.min(columns), to.min(columns));
            (from < to).then_some((k, (0, from, rows, to)))
        };
        let groups = g.groups_of_tracks.iter();
        parts.extend(groups.filter_map(|&(k, a, b)| track(k, a, b)));
        let mut at = 0usize;
        for &(k, n) in &g.tracks {
            parts.extend(track(k, at, at.saturating_add(n)));
            at = at.saturating_add(n);
        }
        parts.extend(g.groups.iter().map(|&(k, a, b)| (k, (a, 0, b, columns))));
        let line = |(i, r): (usize, &Id)| (*r, (i, 0, i + 1, columns));
        parts.extend(g.rows.iter().enumerate().map(line));
        let place = |c: &Cell| (c.row, c.column, c.row + c.rows, c.column + c.columns);
        parts.extend(g.cells.iter().map(|c| (c.id, place(c))));
        for (k, (top, left, bottom, right)) in &parts {
            let look = &self.node(*k).look;
            let mut b = look.border;
            if b == [0.0; 4] && look.hushed == [false; 4] {
                continue;
            }
            // One that is to be hidden is stronger than any other.
            for (b, _) in b.iter_mut().zip(look.hushed).filter(|x| x.1) {
                *b = f32::INFINITY;
            }
            let wider = |x: &mut f32, by: f32| *x = x.max(by);
            for r in *top..*bottom {
                wider(&mut beside[r * across + left], b[start]);
                wider(&mut beside[r * across + right], b[end]);
            }
            for c in *left..*right {
                wider(&mut between[top * columns + c], b[before]);
                wider(&mut between[bottom * columns + c], b[after]);
            }
        }
        let most = |all: &mut dyn Iterator<Item = f32>| {
            all.filter(|x| x.is_finite()).fold(0.0f32, f32::max) / 2.0
        };
        // Rows have no room of their own.
        parts.retain(|p| p.0 == id || self.node(p.0).look.display == Display::Cell);
        for (k, (top, left, bottom, right)) in parts {
            let mut half = [0.0; 4];
            half[before] = most(&mut (left..right).map(|c| between[top * columns + c]));
            half[after] = most(&mut (left..right).map(|c| between[bottom * columns + c]));
            half[start] = most(&mut (top..bottom).map(|r| beside[r * across + left]));
            half[end] = most(&mut (top..bottom).map(|r| beside[r * across + right]));
            let n = self.node_mut(k);
            if n.rare().shared != Some(half) {
                n.rare().shared = Some(half);
                if k != id {
                    n.forget();
                }
            }
        }
    }
    fn spacing(&self, id: Id) -> [f32; 2] {
        let look = &self.node(id).look;
        match look.collapse_borders {
            true => [0.0; 2],
            false => look.spacing.map(|s| s.clamp(0.0, 10_000.0)),
        }
    }
    fn columns_of(&mut self, id: Id, g: &Grid, space: f32) -> Vec<Column> {
        let look = self.node(id).look.clone();
        let a = look.mode.line();
        let is_fixed = is_fixed(&look, a);
        let mut all = vec![Column::default(); g.columns];
        let mut at = 0;
        for &(t, n) in &g.tracks {
            // A column that does not say goes by the group it is in.
            let l = match self.node(t).look.size[a] {
                Len::Auto if self.node(t).look.display == Display::Column => {
                    let up = &self.node(self.node(t).parent).look;
                    match up.display {
                        Display::ColumnGroup => up.size[a],
                        _ => Len::Auto,
                    }
                }
                l => l,
            };
            let floor = match self.node(t).look.min[a] {
                Len::Px(x) => x,
                _ => 0.0,
            };
            for c in all.iter_mut().skip(at).take(n) {
                c.least = c.least.max(floor);
                c.most = c.most.max(floor);
                match l {
                    Len::Px(x) if x > 0.0 => {
                        (c.most, c.named) = (x.max(floor), true);
                        if is_fixed {
                            c.least = x.max(floor);
                        }
                    }
                    Len::Part(p) if p > 0.0 => c.share = Some(p),
                    _ => {}
                }
            }
            at += n;
        }
        let mut wide = Vec::new();
        for (i, c) in g.cells.iter().enumerate() {
            if is_fixed && c.row > 0 {
                break;
            }
            let look = self.node(c.id).look.clone();
            let e = self.edges(c.id, None);
            let named = match look.size[a] {
                Len::Px(_) => self.named(c.id, look.size[a], a, None, &e),
                l if look.is_resized(Which::Own, a) => {
                    let [least, most] = self.wide(c.id, a);
                    let natural = if l == Len::MinContent { least } else { most };
                    Some(self.resized(c.id, Which::Own, a, natural, None, &e))
                }
                _ => None,
            };
            let share = match look.size[a] {
                Len::Part(p) if p > 0.0 => Some(p),
                _ => None,
            };
            let [mut least, mut most] = match is_fixed {
                true => [named.unwrap_or(0.0); 2],
                false => self.wide(c.id, a),
            };
            let (low, high) = self.bounds(c.id, a, None, &e);
            if !is_fixed {
                // One that may only be so wide does not ask for more, however
                // long the words in it are.
                least = least.min(high).max(low);
                most = most.min(high).max(least);
            }
            if let Some(w) = named {
                most = w.min(high).max(least);
            }
            if c.columns > 1 {
                wide.push((i, least, most, share));
                continue;
            }
            let t = &mut all[c.column];
            if is_fixed && (t.named || t.share.is_some()) {
                continue;
            }
            t.least = t.least.max(least);
            t.most = match (t.named, named.is_some()) {
                (true, false) => t.most.max(t.least),
                (false, true) => most.max(t.least),
                _ => t.most.max(most),
            };
            t.named |= named.is_some();
            if is_fixed && share.is_some() && !look.border_box {
                t.edges = t.edges.max(e.inner_along(a));
            }
            t.share = match (t.share, share) {
                (Some(a), Some(b)) => Some(a.max(b)),
                (a, b) => a.or(b),
            };
        }
        wide.sort_by_key(|w| g.cells[w.0].columns);
        for (i, least, most, share) in wide {
            let c = &g.cells[i];
            let of = &mut all[c.column..c.column + c.columns];
            let gaps = space * (c.columns - 1) as f32;
            // Columns that are to be shares take that much of it first.
            by_shares(of, most - gaps, |t| &mut t.most);
            by_shares(of, least - gaps, |t| &mut t.least);
            let sum: f32 = of.iter().map(|t| t.most).sum();
            let more = (most - gaps - sum).max(0.0);
            // What a wide cell needs goes to the columns that have no width of
            // their own, by how wide they are.
            let free = |t: &Column| !t.named && t.share.is_none();
            let any = of.iter().any(free);
            let count = of.iter().filter(|t| !any || free(t)).count() as f32;
            let weight: f32 = of.iter().filter(|t| !any || free(t)).map(|t| t.most).sum();
            for t in of.iter_mut().filter(|t| !any || free(t)) {
                let part = if weight > 0.0 {
                    t.most / weight
                } else {
                    1.0 / count
                };
                t.most += more * part;
            }
            let sum: f32 = of.iter().map(|t| t.least).sum();
            let more = (least - gaps - sum).max(0.0);
            let has_shares = of.iter().any(|t| t.share.is_some());
            let any = has_shares && of.iter().any(|t| t.share.is_none());
            let takes = |t: &Column| !any || t.share.is_none();
            let count = of.iter().filter(|t| takes(t)).count() as f32;
            let slack = |t: &Column| (t.most - t.least).max(0.0);
            let all_slack: f32 = of.iter().filter(|t| takes(t)).map(slack).sum();
            for t in of.iter_mut().filter(|t| takes(t)) {
                let part = match all_slack > 0.0 {
                    true => slack(t) / all_slack,
                    false => 1.0 / count,
                };
                t.least += more * part;
                t.most = t.most.max(t.least);
            }
            if let Some(p) = share {
                let have: f32 = of.iter().filter_map(|t| t.share).sum();
                let open = of.iter().filter(|t| t.share.is_none()).count();
                for t in of.iter_mut().filter(|t| t.share.is_none()) {
                    t.share = Some((p - have).max(0.0) / open as f32);
                }
            }
        }
        for t in &mut all {
            t.most = t.most.max(t.least);
        }
        all
    }
    /// The narrowest and the widest border box of a table.
    pub(crate) fn table_wide(&mut self, id: Id) -> [f32; 2] {
        let g = self.cells(id);
        let e = self.edges(id, None);
        let a = self.node(id).look.mode.line();
        let space = match g.columns {
            0 => 0.0,
            _ => self.spacing(id)[a],
        };
        let all = self.columns_of(id, &g, space);
        let more = e.inner_along(a) + gaps(g.columns, space);
        let [mut least, mut most] = widths(&all);
        // Nothing is wide enough where some columns are to be all of the table
        // and there are others. One in a cell of another table does not make
        // that one so wide, nor an item of a flexible box or a grid that is as
        // wide as what is in it.
        let shares: f32 = all.iter().filter_map(|c| c.share).sum();
        let has_others = || all.iter().any(|c| c.share.is_none() && c.most > 0.0);
        if shares >= 1.0 && has_others() {
            let is_cell = |i: Id| self.node(i).look.display == Display::Cell;
            let shares_room = |i: Id| {
                let d = self.node(i).look.display;
                d.is_flex() || d.is_grid()
            };
            // Up to one that names a size itself.
            let mut is_open = true;
            let is_item = self.above(id).any(|i| {
                let found = is_open && shares_room(i);
                is_open &= self.node(i).look.size[a].is_auto();
                found
            });
            if !is_item && !self.above(id).any(is_cell) {
                most = crate::FAR;
            }
        }
        for &c in &g.captions {
            let w = self.wide_outside(c, a)[0];
            least = least.max(w - more);
            most = most.max(w - more);
        }
        [least + more, most + more]
    }

    pub(crate) fn table(&mut self, id: Id, ask: Ask) -> Got {
        let g = self.cells(id);
        let look = self.node(id).look.clone();
        // Columns stand beside each other along the lines of the table, and
        // rows come one after another as its blocks would.
        let mode = look.mode;
        let [a, b] = [mode.line(), mode.block()];
        let e = self.edges_in(id, ask.whole);
        self.store_edges(id, &e);
        let [mut space, mut line_space] = [a, b].map(|i| self.spacing(id)[i]);
        if g.columns == 0 {
            // Rows without any cells are as wide as the table, and as long as
            // nothing says how high they are there is no room between them.
            space = 0.0;
            let is_bare = |k: Id| self.node(k).look.size[b].is_auto();
            let groups = g.groups.iter().map(|k| k.0);
            if ask.known[b].is_none()
                && is_bare(id)
                && g.rows.iter().copied().chain(groups).all(is_bare)
            {
                line_space = 0.0;
            }
        }
        let inner = mode.sides(e.inner());
        let more = e.inner_along(a) + gaps(g.columns, space);
        let all = self.columns_of(id, &g, space);
        let [least, _] = widths(&all);
        // A table is never narrower than what is in it.
        let mut width = self.first_size(id, &ask, a, &e).max(least + more);
        for &c in &g.captions {
            width = width.max(self.wide_outside(c, a)[0]);
        }
        let is_fixed = is_fixed(&look, a);
        let columns = share_out(&all, (width - more).max(0.0), is_fixed);
        // What is put away has no width, and no room beside it either.
        let folded = [0, 1].map(|axis| self.folded(&g, axis));
        let is_away = |axis: usize, n: usize| folded[axis].get(n) == Some(&true);
        let mut left = Vec::with_capacity(columns.len() + 1);
        let mut x = inner.start + space;
        let mut away = 0.0;
        for (i, w) in columns.iter().enumerate() {
            left.push(x);
            match is_away(0, i) {
                true => away += w + space,
                false => x += w + space,
            }
        }
        left.push(x);
        width -= away;
        let span = |c: &Cell| (left[c.column + c.columns] - left[c.column] - space).max(0.0);
        // The edges of cells are shares of all columns and the room between.
        let shared = (left[columns.len()] - left[0] - space).max(0.0);

        let view_height = ask.whole[b];
        let mut y = inner.before;
        let mut captions = [0.0; 2];
        let mut titles = Vec::with_capacity(g.captions.len());
        for (is_below, total) in captions.iter_mut().enumerate() {
            for &c in &g.captions {
                if usize::from(self.node(c).look.caption_below) != is_below {
                    continue;
                }
                let e = self.edges(c, Some(width));
                let (w, start) = self.line_size(c, mode, width, None, &e);
                let got = self.by_itself(
                    c,
                    Ask {
                        known: mode.of(Some(w), None),
                        room: mode.of(Room::Is(width), Room::Most),
                        whole: mode.of(Some(width), None),
                        own: true,
                        lift: 0.0,
                        loose: false,
                    },
                );
                self.node_mut(c).place.margin = e.margin;
                titles.push((c, [start, *total + mode.sides(e.margin).before], got.size));
                *total += got.size[b] + e.margin_along(b);
            }
        }
        y += captions[0];
        let above_and_below = captions[0] + captions[1];
        if above_and_below > 0.0 || self.node(id).rare.is_some() {
            self.node_mut(id).rare().titles = above_and_below;
        }

        // How high rows are.
        let mut heights = vec![0.0f32; g.rows.len()];
        let mut bases = vec![0.0f32; g.rows.len()];
        let mut fixed = vec![false; g.rows.len()];
        let mut lineless = [!g.rows.is_empty(); 2];
        let mut gots = Vec::with_capacity(g.cells.len());
        let mut below = vec![0.0f32; g.rows.len()];
        // Whether anything says how high the table is, and whether that comes
        // to something.
        let is_told = !look.size[b].is_auto() || ask.known[b].is_some();
        let is_certain = ask.known[b].is_some() || self.named_own(id, b, view_height, &e).is_some();
        // Shares of the height of a cell count once that is known, and until
        // then what scrolls in it needs no room. The cell is told so by its own
        // room, see [`Measures`].
        let across: Vec<Room> = (g.cells.iter())
            .map(|c| {
                let own = &self.node(c.id).look;
                if own.mode.vertical != mode.vertical {
                    Room::Most
                } else if is_certain || self.is_height_certain(id, c.id, b) {
                    Room::Least
                } else if is_told || !own.size[b].is_auto() {
                    Room::Is(0.0)
                } else {
                    Room::Most
                }
            })
            .collect();
        for (c, &across) in g.cells.iter().zip(&across) {
            // Lines that go down in a cell have to end somewhere.
            let down = match self.lies_across(c.id, mode) {
                true => Some(self.length_across(c.id, b, None)),
                false => None,
            };
            let ask = Ask {
                known: mode.of(Some(span(c)), down),
                room: mode.of(Room::Is(span(c)), across),
                whole: mode.of(self.told_of_width(c.id, shared), None),
                // What is in it stands above, in the middle or below in the
                // height that it is told, so it has to be known how high that
                // is by itself.
                own: false,
                lift: 0.0,
                loose: false,
            };
            let got = match self.node(c.id).done() {
                // As before, only the row has made it higher since.
                Some(Done::Stretched(was, got, vertical))
                    if vertical == mode.vertical
                        && was.known[a] == ask.known[a]
                        && was.room[b] == ask.room[b]
                        && was.whole == ask.whole =>
                {
                    got
                }
                _ => self.by_itself(c.id, ask),
            };
            let tall = self.told_height(c.id, b, got.size[b]);
            let by_base = !matches!(
                self.node(c.id).look.vertical_align,
                VerticalAlign::Top | VerticalAlign::Middle | VerticalAlign::Bottom
            );
            let goes_along = self.node(c.id).look.mode.vertical == mode.vertical;
            let has_line = c.rows == 1 && goes_along && self.has_contents(c.id);
            let up = match has_line {
                true => self.lines_from(c.id, &got, mode)[0],
                false => None,
            };
            if up.is_some() {
                if c.row == 0 {
                    lineless[0] = false;
                }
                if c.row + 1 == g.rows.len() {
                    lineless[1] = false;
                }
            }
            if by_base && has_line {
                // One without a line stands on its contents.
                let up = up.unwrap_or(tall - self.edge_below(c.id, mode));
                bases[c.row] = bases[c.row].max(up);
                below[c.row] = below[c.row].max(tall - up);
            }
            if c.rows == 1 {
                heights[c.row] = heights[c.row].max(tall);
                fixed[c.row] |= matches!(self.node(c.id).look.size[b], Len::Px(_));
            }
            gots.push((got, tall));
        }
        for (i, &r) in g.rows.iter().enumerate() {
            heights[i] = heights[i].max(bases[i] + below[i]);
            let look = &self.node(r).look;
            let own = match look.resized_by(Which::Own, b) {
                Some(by) => self.resize(by, heights[i], None),
                None => self.len(look.size[b], None).unwrap_or(0.0),
            };
            heights[i] = heights[i].max(own);
            // A percentage on a row lets it grow with the table even if
            // a cell in it has a fixed minimum.
            fixed[i] = match look.size[b] {
                Len::Px(_) => true,
                Len::Part(_) => false,
                _ => fixed[i],
            };
        }
        for (c, (_, tall)) in g.cells.iter().zip(&gots) {
            if c.rows > 1 {
                let gaps = line_space * (c.rows - 1) as f32;
                let rows = c.row..c.row + c.rows;
                fill_span(&mut heights[rows.clone()], &fixed[rows], tall - gaps);
            }
        }
        for &(k, from, to) in &g.groups {
            let l = self.node(k).look.size[b];
            if let Some(h) = self.len(l, None) {
                let have: f32 = heights[from..to].iter().sum::<f32>()
                    + line_space * (to - from).saturating_sub(1) as f32;
                self.fill_part(&g, b, &mut heights, from..to, h - have);
            }
        }
        let rest = e.inner_along(b) + captions[0] + captions[1] + gaps(g.rows.len(), line_space);
        let mut height: f32 = heights.iter().sum::<f32>() + rest;
        let named = ask.known[b].or_else(|| {
            let titles = captions[0] + captions[1];
            let h = match self.named_own(id, b, view_height, &e) {
                Some(h) => h,
                None if look.ratio.is_some() && look.size[b].is_auto() => {
                    let r = look.ratio?;
                    let h = across_ratio(width, r.0, b, look.border_box && !r.1, &e);
                    self.resized(id, Which::Own, b, h, view_height, &e)
                }
                None if look.is_resized(Which::Own, b) => {
                    self.resized(id, Which::Own, b, height - titles, view_height, &e)
                }
                None => return None,
            };
            Some(h + titles).filter(|_| ask.own)
        });
        // It is as high as its contents at least, whatever words say so.
        let low = self.named(id, look.min[b], b, view_height, &e);
        let low = low.filter(|_| ask.own).unwrap_or(0.0);
        let named = named.unwrap_or(0.0).max(low);
        if named > height {
            self.fill_rows(&g, b, &mut heights, named - height);
            height = named;
        }

        let mut tops = Vec::with_capacity(heights.len() + 1);
        y += line_space;
        for (i, h) in heights.iter_mut().enumerate() {
            tops.push(y);
            if is_away(1, i) {
                height -= std::mem::take(h) + line_space;
                continue;
            }
            y += *h + line_space;
        }
        tops.push(y);
        // Where something is that begins so far along the lines and so far
        // after the start of the table.
        let back = Self::turned(&look);
        let put = |at: [f32; 2], size: [f32; 2]| {
            let one = |i: usize, x: f32, whole: f32| match back[i] {
                true => whole - x - size[i],
                false => x,
            };
            mode.of(one(a, at[0], width), one(b, at[1], height))
        };
        let carried = self.moved_rows(&g, mode, width, ask.whole[b], &look);
        for ((c, (got, tall)), &across) in g.cells.iter().zip(&gots).zip(&across) {
            let w = span(c);
            let h = (tops[c.row + c.rows] - tops[c.row] - line_space).max(0.0);
            let is_away = (c.row..c.row + c.rows).all(|r| is_away(1, r))
                || (c.column..c.column + c.columns).all(|c| is_away(0, c));
            if is_away {
                self.fold_away(c.id);
                self.node_mut(c.id).place.holder = id;
                self.node_mut(c.id).place.at = put([left[c.column], tops[c.row]], mode.of(w, h));
                continue;
            }
            let free = h - got.size[b];
            let free = match &self.node(c.id).look.tracks {
                Some(t) if t.safe.content_unsafe => free,
                _ => free.max(0.0),
            };
            let lift = match self.node(c.id).look.vertical_align {
                // Its lines go the other way, and it stands where they begin.
                _ if self.node(c.id).look.mode.vertical != mode.vertical => 0.0,
                VerticalAlign::Top => 0.0,
                VerticalAlign::Middle => free / 2.0,
                VerticalAlign::Bottom => free,
                _ if c.rows > 1 || !self.has_contents(c.id) => 0.0,
                _ => {
                    let up = self.lines_from(c.id, got, mode)[0];
                    let up = up.unwrap_or(tall - self.edge_below(c.id, mode));
                    (bases[c.row] - up).clamp(0.0, free.max(0.0))
                }
            };
            self.stretch_cell(c.id, *got, mode, [w, h], shared, (lift, across));
            let whole = self.len(self.node(g.rows[c.row]).look.size[b], None);
            let own = self.moved(c.id, mode.of(Some(width), whole));
            // It goes wherever its row goes.
            let more = carried.get(c.row).copied().unwrap_or_default();
            let moved = [own[0] + more[0], own[1] + more[1]];
            let at = put([left[c.column], tops[c.row]], mode.of(w, h));
            let p = &mut self.node_mut(c.id).place;
            p.holder = id;
            p.moved = moved;
            p.at = [at[0] + moved[0], at[1] + moved[1]];
        }
        let inside = (width - e.inner_along(a) - 2.0 * space).max(0.0);
        for (i, &r) in g.rows.iter().enumerate() {
            let node = self.node_mut(r);
            if let Some(rare) = &mut node.rare {
                rare.column_slice = None;
            }
            let p = &mut node.place;
            p.holder = id;
            p.size = mode.of(inside, heights[i]);
            let at = put([inner.start + space, tops[i]], p.size);
            p.moved = carried.get(i).copied().unwrap_or_default();
            p.at = [at[0] + p.moved[0], at[1] + p.moved[1]];
        }
        for &(k, from, to) in &g.groups {
            let whole = self.len(look.size[b], ask.whole[b]);
            let moved = self.moved(k, mode.of(Some(width), whole));
            let node = self.node_mut(k);
            if let Some(rare) = &mut node.rare {
                rare.column_slice = None;
            }
            let p = &mut node.place;
            p.holder = id;
            p.size = mode.of(inside, (tops[to] - tops[from] - line_space).max(0.0));
            let at = put([inner.start + space, tops[from]], p.size);
            p.moved = moved;
            p.at = [at[0] + moved[0], at[1] + moved[1]];
        }
        let mut at = 0;
        let mut tracks = g.groups_of_tracks.clone();
        tracks.extend(g.tracks.iter().map(|&(t, n)| {
            at += n;
            (t, at - n, at)
        }));
        for (t, from, to) in tracks {
            if from >= columns.len() {
                self.leave_out(t);
                continue;
            }
            let end = to.min(columns.len());
            let w = (left[end] - left[from] - space).max(0.0);
            let node = self.node_mut(t);
            if let Some(rare) = &mut node.rare {
                rare.column_slice = None;
            }
            let p = &mut node.place;
            p.holder = id;
            let high = height - captions[0] - captions[1] - e.inner_along(b);
            p.size = mode.of(w, (high - 2.0 * line_space).max(0.0));
            let top = inner.before + captions[0] + line_space;
            p.at = put([left[from], top], p.size);
        }
        for (c, [start, mut top], size) in titles {
            if self.node(c).look.caption_below {
                top += height - captions[1];
            }
            let moved = self.moved(c, mode.of(Some(width), None));
            let at = put([start, top], size);
            let p = &mut self.node_mut(c).place;
            p.holder = id;
            p.moved = moved;
            p.at = [at[0] + moved[0], at[1] + moved[1]];
        }
        self.node_mut(id).place.size = mode.of(width, height);
        // It stands on the text of its first row, or on the lower end of what is
        // in there when none of that has a line. Those that stand on last lines
        // go by its last row.
        let of_row = |n: usize| match bases.get(n) {
            Some(b) if *b > 0.0 => Some(tops[n] + b),
            // They are all as high as the row by now, but for those that go on
            // in the next.
            _ => [true, false].into_iter().find_map(|is_own| {
                (g.cells.iter())
                    .filter(|c| c.row == n && (c.rows == 1) == is_own)
                    .map(|c| tops[n] + heights[n] - self.edge_below(c.id, mode))
                    .reduce(f32::max)
            }),
        };
        let stands = [of_row(0), of_row(bases.len().saturating_sub(1))];
        if lineless != [false; 2] || self.node(id).rare.is_some() {
            let rare = self.node_mut(id).rare();
            rare.lineless = lineless;
            rare.has_one_row = g.rows.len() == 1;
        }
        Got {
            size: mode.of(width, height),
            first: stands[0],
            last: stands[1],
        }
    }
    /// How far `position: relative` takes each row, with the group it is in.
    /// Nothing for a table where no row goes anywhere. A share of a height is
    /// one of what is named for the box around it, as no other is known yet.
    fn moved_rows(
        &self,
        g: &Grid,
        mode: Mode,
        width: f32,
        view: Option<f32>,
        look: &Look,
    ) -> Vec<[f32; 2]> {
        let is_moved = |id: Id| self.node(id).look.position == Position::Relative;
        let groups = g.groups.iter().map(|&(k, ..)| k);
        if !groups.chain(g.rows.iter().copied()).any(is_moved) {
            return Vec::new();
        }
        let b = mode.block();
        let around = self.len(look.size[b], view);
        let mut out = vec![[0.0; 2]; g.rows.len()];
        let mut whole = vec![around; g.rows.len()];
        for &(k, from, to) in &g.groups {
            let by = self.moved(k, mode.of(Some(width), around));
            let high = self.len(self.node(k).look.size[b], None);
            for i in from..to.min(out.len()) {
                (out[i], whole[i]) = (by, high);
            }
        }
        for (i, &r) in g.rows.iter().enumerate() {
            let own = self.moved(r, mode.of(Some(width), whole[i]));
            out[i] = [out[i][0] + own[0], out[i][1] + own[1]];
        }
        out
    }
    /// One of a group that is put away goes with it, whatever it says itself.
    fn is_folded(&self, id: Id) -> bool {
        let n = self.node(id);
        let is_group = |d: Display| d.is_group() || d == Display::ColumnGroup;
        let up = self.nodes.get(n.parent as usize);
        n.look.folded || up.is_some_and(|u| u.look.folded && is_group(u.look.display))
    }
    /// Which columns are put away, or which rows. Nothing if none is.
    fn folded(&self, g: &Grid, axis: usize) -> Vec<bool> {
        if !g.folds[axis] {
            return Vec::new();
        }
        if axis == 1 {
            return g.rows.iter().map(|r| self.is_folded(*r)).collect();
        }
        let all = g.tracks.iter();
        let all = all.flat_map(|&(t, n)| std::iter::repeat_n(self.is_folded(t), n));
        all.chain(std::iter::repeat(false))
            .take(g.columns)
            .collect()
    }
    /// Takes a cell away with all that is in it, until it is laid out anew.
    fn fold_away(&mut self, id: Id) {
        let mut all = vec![id];
        let mut left = self.nodes.len();
        while let Some(id) = all.pop().filter(|_| left > 0) {
            left -= 1;
            self.leave_out(id);
            let n = self.node_mut(id);
            n.forget();
            all.extend(n.boxes.as_ref().unwrap_or(&n.kids).iter());
        }
    }
    /// How wide the columns of the table are together, for a cell with edges
    /// that are shares of that.
    /// The others stay as they are when only the table gets wider.
    fn told_of_width(&self, id: Id, width: f32) -> Option<f32> {
        let hangs = |l: &Len| matches!(l, Len::Part(_) | Len::Math(_));
        let look = &self.node(id).look;
        look.padding.iter().any(hangs).then_some(width)
    }
    /// Whether the style of a cell, of its row or of the group that is in says
    /// how high it is, whatever is in it.
    fn is_height_certain(&self, table: Id, cell: Id, axis: usize) -> bool {
        let mut at = cell;
        for _ in 0..4 {
            let Some(n) = self.nodes.get(at as usize).filter(|_| at != table) else {
                return false;
            };
            if matches!(n.look.size[axis], Len::Px(_))
                || n.look.resized_by(Which::Own, axis).is_some()
            {
                return true;
            }
            at = n.parent;
        }
        false
    }
    /// What there is of a cell below its contents.
    fn edge_below(&self, id: Id, mode: Mode) -> f32 {
        let p = &self.node(id).place;
        mode.sides(p.padding).after + mode.sides(p.border).after
    }
    /// How high a cell is by what it is told, and at least as its contents are.
    /// Limits are for boxes that do not stand in rows.
    fn told_height(&mut self, id: Id, axis: usize, contents: f32) -> f32 {
        let look = self.node(id).look.clone();
        if look.size[axis].is_auto() && look.resize.is_none() {
            return contents;
        }
        let e = self.edges(id, None);
        let named = self.named_own(id, axis, None, &e);
        let named = named.unwrap_or(match look.is_resized(Which::Own, axis) {
            true => self.resized(id, Which::Own, axis, contents, None, &e),
            false => 0.0,
        });
        contents.max(named)
    }
    /// Shares out what a table is higher than its rows. Groups that are to be a
    /// share of it come first, then the bodies that nothing was said about, and
    /// heads and feet only grow where there is no body.
    fn fill_rows(&self, g: &Grid, axis: usize, heights: &mut [f32], mut by: f32) {
        let mut parts: Vec<(Option<Id>, Range<usize>)> = Vec::new();
        let mut at = 0;
        for &(k, from, to) in g.groups.iter().filter(|k| k.1 < k.2) {
            if from > at {
                parts.push((None, at..from));
            }
            parts.push((Some(k), from..to));
            at = to;
        }
        if at < heights.len() {
            parts.push((None, at..heights.len()));
        }
        if parts.len() < 2 {
            let all = 0..heights.len();
            return self.fill_part(g, axis, heights, all, by);
        }
        let mut highs: Vec<f32> = parts
            .iter()
            .map(|p| heights[p.1.clone()].iter().sum())
            .collect();
        let room = highs.iter().sum::<f32>() + by;
        let before = highs.clone();
        let size = |n: usize| {
            parts[n]
                .0
                .map_or(Len::Auto, |k| self.node(k).look.size[axis])
        };
        let lacks: Vec<f32> = (highs.iter().enumerate())
            .map(|(n, h)| match size(n) {
                Len::Part(p) => (p * room - h).max(0.0),
                _ => 0.0,
            })
            .collect();
        let sum: f32 = lacks.iter().sum();
        if sum > 0.0 {
            let part = (by / sum).min(1.0);
            for (h, l) in highs.iter_mut().zip(&lacks) {
                *h += l * part;
            }
            by -= sum * part;
        }
        let is_body = |n: usize| {
            let display = parts[n].0.map(|k| self.node(k).look.display);
            !matches!(display, Some(Display::HeadGroup | Display::FootGroup))
        };
        let has_body = (0..parts.len()).any(is_body);
        let all: Vec<usize> = (0..parts.len())
            .filter(|&n| !has_body || is_body(n))
            .collect();
        let is_free = |n: &&usize| size(**n).is_auto();
        let is_px = |n: &&usize| matches!(size(**n), Len::Px(_));
        let mut takes: Vec<usize> = all.iter().filter(is_free).copied().collect();
        if takes.is_empty() {
            takes = all.iter().filter(is_px).copied().collect();
        }
        if takes.is_empty() {
            takes = all;
        }
        let mut some: Vec<f32> = takes.iter().map(|&n| highs[n]).collect();
        stretch(&mut some, by);
        for (n, h) in takes.into_iter().zip(some) {
            highs[n] = h;
        }
        for (n, (_, rows)) in parts.iter().enumerate() {
            self.fill_part(g, axis, heights, rows.clone(), highs[n] - before[n]);
        }
    }
    /// Shares out what some rows are to be higher. Those that are to be a share
    /// of it all come first, then those that nothing was said about, and one
    /// that is told its height only grows where there is no other.
    fn fill_part(&self, g: &Grid, axis: usize, heights: &mut [f32], of: Range<usize>, mut by: f32) {
        if by <= 0.0 {
            return;
        }
        let first = of.start;
        let heights = &mut heights[of.clone()];
        let room = heights.iter().sum::<f32>() + by;
        let mut shares = vec![0.0f32; heights.len()];
        let mut told = vec![false; heights.len()];
        let cells = g.cells.iter().filter(|c| c.rows == 1);
        let all = g.rows.iter().copied().enumerate();
        for (row, id) in all.chain(cells.map(|c| (c.row, c.id))) {
            if !of.contains(&row) {
                continue;
            }
            let row = row - first;
            match self.node(id).look.size[axis] {
                Len::Part(p) => shares[row] = shares[row].max(p),
                l => told[row] |= !l.is_auto(),
            }
        }
        let lacks = |h: f32, share: f32| (share * room - h).max(0.0);
        let sum: f32 = heights
            .iter()
            .zip(&shares)
            .map(|(h, s)| lacks(*h, *s))
            .sum();
        if sum > 0.0 {
            let part = (by / sum).min(1.0);
            for (h, s) in heights.iter_mut().zip(&shares) {
                *h += lacks(*h, *s) * part;
            }
            by -= sum * part;
        }
        let is_free = |i: usize| !told[i] && shares[i] == 0.0;
        let count = heights.len();
        let mut rows: Vec<usize> = (0..count)
            .filter(|&i| is_free(i) && heights[i] > 0.0)
            .collect();
        if rows.is_empty() {
            rows = (0..count).filter(|&i| is_free(i)).collect();
        }
        if rows.is_empty() {
            return stretch(heights, by);
        }
        let mut some: Vec<f32> = rows.iter().map(|&i| heights[i]).collect();
        stretch(&mut some, by);
        for (i, h) in rows.into_iter().zip(some) {
            heights[i] = h;
        }
    }
    /// How far down what is in a cell comes, from its upper edge.
    fn end_in_cell(&self, id: Id, all: &[Id]) -> f32 {
        let mut end = 0.0f32;
        for &k in all {
            let n = self.node(k);
            if n.look.is_out() || n.place.holder != id {
                continue;
            }
            if self.is_in_lines(k) {
                let ends = n.place.fragments.iter().map(|f| f.at[1] + f.size[1]);
                end = ends.fold(end, f32::max);
                continue;
            }
            end = end.max(n.place.at[1] + n.place.size[1] + n.place.margin[2]);
        }
        end + room_below(&self.node(id).place)
    }
    /// The boxes in a cell, with those that are in others along lines.
    fn of_cell(&self, id: Id) -> Vec<Id> {
        let of = |id: Id| self.node(id).boxes.as_ref().unwrap_or(&self.node(id).kids);
        let mut all = of(id).to_vec();
        let mut at = 0;
        while let Some(&k) = all.get(at) {
            if self.is_in_lines(k) {
                all.extend(of(k).iter());
            }
            at += 1;
        }
        all
    }
    /// Gives a cell the height of its row, with what is in it moved down.
    fn stretch_cell(
        &mut self,
        id: Id,
        got: Got,
        mode: Mode,
        [wide, high]: [f32; 2],
        width: f32,
        (lift, across): (f32, Room),
    ) {
        let size = mode.of(wide, high);
        let b = mode.block();
        let ask = Ask {
            known: size.map(Some),
            room: mode.of(Room::Is(wide), across),
            whole: mode.of(self.told_of_width(id, width), None),
            own: true,
            lift,
            loose: false,
        };
        let mut by = lift;
        match self.node(id).done() {
            Some(Done::ByItself(a, _) | Done::Stretched(a, ..)) if a == ask => return,
            Some(Done::Stretched(a, ..)) => by -= a.lift,
            _ => {}
        }
        let look = self.node(id).look.clone();
        let hangs = |l: Len| matches!(l, Len::Part(_) | Len::Math(_) | Len::Stretch);
        let all = self.of_cell(id);
        // Shares of a height that only the contents of the row make up come to
        // nothing. Pictures and tables have always gone by it all the same.
        let shares = all.iter().any(|&k| {
            let n = self.node(k);
            let s = &n.look;
            let is_kept = across == Room::Least
                || look.mode.vertical != mode.vertical
                || self.reaching
                || matches!(n.kind, Kind::Replaced(_))
                || s.display.is_table()
                || s.size[b] == Len::Stretch;
            is_kept && (hangs(s.size[b]) || hangs(s.min[b]) || hangs(s.max[b]))
        });
        if shares || look.mode.vertical || look.tracks.is_some() {
            let mut now = ask;
            let free = size[b] - got.size[b];
            if shares && lift > 0.0 && free > 0.0 {
                // What is a share of its height may leave it less to go down.
                now.lift = 0.0;
                self.by_itself(id, now);
                let still_free = (size[b] - self.end_in_cell(id, &all)).max(0.0);
                now.lift = lift.min(still_free * lift / free);
            }
            if now.lift != 0.0 || ask.lift == 0.0 {
                self.by_itself(id, now);
            }
            // What it was before is asked for again. Were it forgotten, tables
            // in tables would take twice the time with each one more.
            if !self.cut {
                self.node_mut(id)
                    .is_done(Done::Stretched(ask, got, mode.vertical));
            }
            return;
        }
        if self.cut {
            return;
        }
        // It is the same as before but for where it is.
        if by != 0.0 {
            for k in all {
                let n = self.node_mut(k);
                if n.look.is_out() {
                    if n.place.still_in == id {
                        n.place.still[1] += by;
                    }
                    continue;
                }
                if n.place.holder != id {
                    continue;
                }
                n.place.at[1] += by;
                for f in &mut n.place.fragments {
                    f.at[1] += by;
                    f.base += by;
                }
            }
        }
        let lined = self.node(id).rare.as_ref().map_or(0.0, |r| r.lined);
        if lined > 0.0 {
            let below = self.edges(id, Some(width)).inner()[2];
            self.lines_end(id, lined + by, size[1] - below);
        }
        let n = self.node_mut(id);
        n.place.size = size;
        n.is_done(Done::Stretched(ask, got, mode.vertical));
    }
}
/// The room below what is in a box, within its edge.
fn room_below(p: &Place) -> f32 {
    p.padding[2] + p.border[2]
}
fn gaps(n: usize, space: f32) -> f32 {
    space * if n == 0 { 0.0 } else { (n + 1) as f32 }
}
/// Give a spanning cell's extra height to nonempty rows, preferring
/// those without a height on the row or a single-row cell. Only when
/// the entire span is empty does the last row take it all.
fn fill_span(heights: &mut [f32], fixed: &[bool], need: f32) {
    let have = heights.iter().sum::<f32>();
    let by = need - have;
    if by <= 0.0 {
        return;
    }
    if have == 0.0 {
        if let Some(last) = heights.last_mut() {
            *last = by;
        }
        return;
    }
    let free: f32 = heights
        .iter()
        .zip(fixed)
        .filter_map(|(&h, &f)| (!f).then_some(h))
        .sum();
    if free == 0.0 {
        stretch(heights, by);
        return;
    }
    for (h, &told) in heights.iter_mut().zip(fixed) {
        if !told {
            *h += by * *h / free;
        }
    }
}

fn stretch(heights: &mut [f32], by: f32) {
    if by <= 0.0 || heights.is_empty() {
        return;
    }
    let sum: f32 = heights.iter().sum();
    let count = heights.len() as f32;
    for h in heights {
        *h += match sum > 0.0 {
            true => by * *h / sum,
            false => by / count,
        };
    }
}
fn widths(all: &[Column]) -> [f32; 2] {
    let least: f32 = all.iter().map(|c| c.least).sum();
    let mut most: f32 = all.iter().map(|c| c.most).sum();
    // A column that is to be a share of the table makes that wide enough.
    let mut shares = 0.0;
    let mut others = 0.0;
    for c in all {
        match c.share {
            Some(p) => {
                shares += p;
                most = most.max(c.most / p.clamp(0.01, 1.0));
            }
            None => others += c.most,
        }
    }
    if shares > 0.0 && shares < 1.0 {
        most = most.max(others / (1.0 - shares));
    }
    [least, most.max(least).min(crate::FAR)]
}
/// Makes the columns that are to be shares of the table as large as those are
/// of what a cell over several of them needs, as far as that goes.
fn by_shares(of: &mut [Column], need: f32, what: fn(&mut Column) -> &mut f32) {
    let sum: f32 = of.iter().filter_map(|t| t.share).sum();
    if sum <= 0.0 || need <= 0.0 {
        return;
    }
    // Where there is no other column, all of it goes to them.
    let has_others = of.iter().any(|t| t.share.is_none());
    let scale = if sum > 1.0 || !has_others {
        1.0 / sum
    } else {
        1.0
    };
    let have: f32 = of.iter_mut().map(|t| *what(t)).sum();
    let mut left = (need - have).max(0.0);
    for t in of {
        if let Some(p) = t.share {
            let x = what(t);
            let by = (p * scale * need - *x).clamp(0.0, left);
            *x += by;
            left -= by;
        }
    }
}
/// Whether its columns go by the first row alone, which takes a width that is
/// not just what they come to.
pub(crate) fn is_fixed(look: &Look, axis: usize) -> bool {
    let is_open = matches!(look.size[axis], Len::Auto | Len::MaxContent);
    look.fixed_table && (!is_open || look.is_resized(Which::Own, axis))
}
/// How wide each column is when all are to be so wide together.
fn share_out(all: &[Column], width: f32, is_fixed: bool) -> Vec<f32> {
    let mut out: Vec<f32> = all.iter().map(|c| c.least).collect();
    if all.is_empty() {
        return out;
    }
    let mut left = width - out.iter().sum::<f32>();
    let give = |out: &mut Vec<f32>, left: &mut f32, want: &dyn Fn(&Column) -> Option<f32>| {
        let need: Vec<f32> = all
            .iter()
            .zip(out.iter())
            .map(|(c, have)| want(c).map_or(0.0, |w| (w - have).max(0.0)))
            .collect();
        let sum: f32 = need.iter().sum();
        if sum <= 0.0 || *left <= 0.0 {
            return;
        }
        let part = (*left / sum).min(1.0);
        for (o, n) in out.iter_mut().zip(&need) {
            *o += n * part;
        }
        *left -= sum * part;
    };
    give(&mut out, &mut left, &|c| {
        c.share.map(|p| p * width + c.edges)
    });
    give(&mut out, &mut left, &|c| {
        (c.share.is_none() && c.named).then_some(c.most)
    });
    if !is_fixed {
        give(&mut out, &mut left, &|c| {
            (c.share.is_none() && !c.named).then_some(c.most)
        });
    }
    if left <= 0.0 {
        return out;
    }
    // What is still left goes to those that did not ask for a width.
    let is_open = |c: &Column| c.share.is_none() && !c.named;
    let kinds: [&dyn Fn(&Column) -> bool; 3] = [&is_open, &|c| c.share.is_none(), &|_| true];
    for takes in kinds {
        let count = all.iter().filter(|c| takes(c)).count();
        if count == 0 {
            continue;
        }
        let sum: f32 = all.iter().filter(|c| takes(c)).map(|c| c.most).sum();
        for (o, c) in out.iter_mut().zip(all) {
            if takes(c) {
                *o += match sum > 0.0 && (!is_fixed || c.named) {
                    true => left * c.most / sum,
                    false => left / count as f32,
                };
            }
        }
        break;
    }
    out
}
