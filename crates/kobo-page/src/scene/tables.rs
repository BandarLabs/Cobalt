//! The edges of tables whose cells share them.
//!
//! Every edge between two cells is wished for by both of them, by their rows
//! and columns and by the table, and one wins. All wishes are put on a net of
//! lines through the corners of all cells, so that cells over several rows need
//! no care.

use super::boxes::{plain, Frame};
use super::read::{is_clear, px, CLEAR};
use super::skin::{get, Area, P};
use super::Painter;
use crate::boxes::look::whole_dots;
use crate::page::page;
use kobo_flow::style::{Display, Mode};
use kobo_flow::Id;
use kobo_paint::scene::{Brush, Color, Item, LineStyle, Rect};
use std::cmp::Ordering;

#[derive(Clone, Copy, PartialEq, Debug)]
struct Edge {
    width: f32,
    style: LineStyle,
    color: Color,
    /// Cells come before rows, those before columns and those before the table.
    rank: u8,
    /// It is the end of what comes first, which wins over the start of the next.
    ends: bool,
}
/// More places where lines may meet than any table that is read has.
const MOST: usize = 1 << 20;
const NONE: Edge = Edge {
    width: 0.0,
    style: LineStyle::None,
    color: Color([0; 4]),
    rank: 0,
    ends: false,
};
/// Nothing is there if one of them says `hidden`, whatever the others wish.
const HIDDEN: Edge = Edge {
    rank: u8::MAX,
    ..NONE
};
/// By what a table, a group of columns, a column, a group of rows, a row and a
/// cell go when they want lines that are alike.
const OF_TABLE: u8 = 1;
const OF_COLUMNS: u8 = 2;
const OF_COLUMN: u8 = 3;
const OF_GROUP: u8 = 4;
const OF_ROW: u8 = 5;
const OF_CELL: u8 = 6;
impl Edge {
    /// Whether both look the same, so that one line can be drawn for them.
    fn is_like(&self, o: &Edge) -> bool {
        (self.width, self.style, self.color) == (o.width, o.style, o.color)
    }
    fn beats(&self, o: &Edge) -> bool {
        let style = |s: LineStyle| match s {
            LineStyle::None => 0,
            LineStyle::Inset => 1,
            LineStyle::Groove => 2,
            LineStyle::Outset => 3,
            LineStyle::Ridge => 4,
            LineStyle::Dotted => 5,
            LineStyle::Dashed => 6,
            LineStyle::Solid | LineStyle::Wavy => 7,
            LineStyle::Double => 8,
        };
        let key = |e: &Edge| (e.rank == u8::MAX, e.width, style(e.style), e.rank, e.ends);
        key(self) > key(o)
    }
}

/// Which sides of a cell are those where it ends, in a table that goes this
/// way. What comes first in the table is the one that ends at an edge.
fn ends_in(mode: Mode) -> [bool; 4] {
    let sides = mode.sides([0, 1, 2, 3]);
    std::array::from_fn(|i| i == sides.after || i == sides.end)
}
/// What one column has of a table: where that is on the page, how far from the
/// start of the table it begins and how long it is.
struct Part {
    rect: Rect,
    from: f32,
    long: f32,
    /// The table begins at the right.
    is_back: bool,
}
impl Part {
    /// Where on the page something from one place to another of the table is.
    fn part(&self, from: f32, to: f32, axis: usize) -> Rect {
        let mut r = self.rect;
        r.size[axis] = to - from;
        r.at[axis] += match self.is_back {
            true => self.from + self.long - to,
            false => from - self.from,
        };
        r
    }
    /// What there is in it of an edge that was made for the whole table.
    fn cut(&self, item: &Item, [low, high]: [f32; 2], whole: Rect, axis: usize) -> Option<Item> {
        let of = |r: Rect| {
            let from = match self.is_back {
                true => whole.at[axis] + whole.size[axis] - r.at[axis] - r.size[axis],
                false => r.at[axis] - whole.at[axis],
            };
            let (a, b) = (from.max(low), (from + r.size[axis]).min(high));
            if b - a <= 0.001 {
                return None;
            }
            let mut out = self.part(a, b, axis);
            let line = 1 - axis;
            out.at[line] = r.at[line] - whole.at[line] + self.rect.at[line];
            out.size[line] = r.size[line];
            Some(out)
        };
        match item {
            Item::Fill { shape, brush } => Some(Item::Fill {
                shape: plain(of(shape.rect)?),
                brush: brush.clone(),
            }),
            Item::Border {
                shape,
                widths,
                styles,
                colors,
            } => {
                let r = of(shape.rect)?;
                // An edge that is cut along its length is as wide as what is left.
                let widths = std::array::from_fn(|i| widths[i].min(r.size[1 - i % 2]));
                Some(Item::Border {
                    shape: plain(r),
                    widths,
                    styles: *styles,
                    colors: *colors,
                })
            }
            _ => None,
        }
    }
}

/// The places of the lines, close ones as one.
fn places(mut all: Vec<f32>) -> Vec<f32> {
    all.sort_by(f32::total_cmp);
    all.dedup_by(|a, b| (*a - *b).abs() < 0.1);
    all
}
fn nth(all: &[f32], x: f32) -> usize {
    all.partition_point(|p| *p < x - 0.05)
        .min(all.len().saturating_sub(1))
}

impl Painter<'_, '_> {
    /// A table without its captions, which stand outside of its border.
    pub(super) fn grid_frame(&mut self, id: Id) -> Frame {
        let mut f = self.frame(id);
        for &k in self.d.kids(id) {
            let look = self.d.look(k);
            if look.display != Display::Caption || look.is_out() {
                continue;
            }
            let place = self.d.place(k);
            let (margin, moved) = (place.margin, place.moved);
            let mut r = self.frame(k).border;
            // Where it was moved to makes no difference to the table.
            r.at[1] -= moved[1];
            let end = f.border.at[1] + f.border.size[1];
            if look.caption_below {
                let to = (r.at[1] - margin[0]).max(f.border.at[1]).min(end);
                f.border.size[1] = to - f.border.at[1];
            } else {
                let from = r.at[1] + r.size[1] + margin[2];
                let from = from.max(f.border.at[1]).min(end);
                f.border.at[1] = from;
                f.border.size[1] = end - from;
            }
        }
        f
    }
    /// The same for each column that the table goes on in.
    pub(super) fn grid_frames(&mut self, id: Id) -> Vec<Frame> {
        let pieces = self.pieces_of(id);
        if pieces.len() < 2 {
            return vec![self.grid_frame(id)];
        }
        let look = self.d.look(id);
        let mode = look.mode;
        let sides = mode.sides([0, 1, 2, 3]);
        let mut from = 0.0f32;
        let mut to = pieces.last().map_or(0.0, |p| p.from + p.long);
        for &k in self.d.kids(id) {
            let title = self.d.look(k);
            if title.display != Display::Caption || title.is_out() {
                continue;
            }
            let margin = mode.sides(self.d.place(k).margin);
            let long = self.d.place(k).size[mode.block()];
            let Some(at) = self.along_pieces(&pieces, k, mode.block()) else {
                continue;
            };
            match title.caption_below {
                true => to = to.min(at - margin.before),
                false => from = from.max(at + long + margin.after),
            }
        }
        let whole = self.frame(id);
        let axis = mode.block();
        let mut out = Vec::with_capacity(pieces.len());
        for p in &pieces {
            let (a, b) = (from.max(p.from), to.min(p.from + p.long));
            if b - a <= 0.01 {
                continue;
            }
            let mut f = whole;
            f.border = p.part(a, b, axis);
            let ends = [
                (sides.before, a > from + 0.01),
                (sides.after, b < to - 0.01),
            ];
            for (side, is_open) in ends {
                if is_open && !look.clones {
                    f.open[side] = true;
                    f.widths[side] = 0.0;
                    f.padding[side] = 0.0;
                }
            }
            out.push(f);
        }
        if out.is_empty() {
            out.push(self.grid_frame(id));
        }
        out
    }
    /// Which part of a box each column has.
    fn pieces_of(&mut self, id: Id) -> Vec<Part> {
        let mode = self.d.look(id).mode;
        let is_back = mode.vertical && mode.from_right;
        let mut from = 0.0;
        let frames = self.frames(id);
        let one = |f: Frame| {
            let long = f.border.size[mode.block()];
            let part = Part {
                rect: f.border,
                from,
                long,
                is_back,
            };
            from += long;
            part
        };
        frames.into_iter().map(one).collect()
    }
    /// How far from the start of a table something in it begins, as if all of
    /// the table stood in one column. `axis` is the way the table goes, as a
    /// cell may be written in another one.
    fn along_pieces(&mut self, pieces: &[Part], id: Id, axis: usize) -> Option<f32> {
        let r = self.frames(id).first()?.border;
        let start = |r: &Rect, is_back: bool| match is_back {
            true => -(r.at[axis] + r.size[axis]),
            false => r.at[axis],
        };
        pieces
            .iter()
            .filter(|p| {
                let (line, own) = (1 - axis, &p.rect);
                let middle = r.at[line] + r.size[line] / 2.0;
                middle >= own.at[line] - 0.5 && middle <= own.at[line] + own.size[line] + 0.5
            })
            .map(|p| (p.from + start(&r, p.is_back) - start(&p.rect, p.is_back), p))
            .find(|(at, p)| *at >= p.from - 0.5 && *at < p.from + p.long + 0.5)
            .map(|(at, _)| at)
    }
    /// Where a part of a table would be if all of it stood in one column.
    fn unparted(&mut self, table: Rect, pieces: &[Part], id: Id, axis: usize) -> Rect {
        let r = self.frame(id).border;
        if pieces.len() < 2 {
            return r;
        }
        let (Some(at), Some(first)) = (self.along_pieces(pieces, id, axis), pieces.first()) else {
            return r;
        };
        let own = self.frames(id).first().map_or(r, |f| f.border);
        let piece = pieces.iter().rfind(|p| at >= p.from - 0.5).unwrap_or(first);
        let mut out = r;
        out.at[1 - axis] = own.at[1 - axis] - piece.rect.at[1 - axis] + table.at[1 - axis];
        out.at[axis] = match first.is_back {
            true => table.at[axis] + table.size[axis] - at - r.size[axis],
            false => table.at[axis] + at,
        };
        out
    }
    pub(super) fn is_collapsed(&self, id: Id) -> bool {
        let look = self.d.look(id);
        let d = look.display;
        look.collapse_borders
            && (matches!(
                d,
                Display::Table | Display::InlineTable | Display::Cell | Display::Row
            ) || d.is_group())
    }
    /// What a part of a table that goes that way wants its edges to be.
    fn sides(&mut self, id: Id, mode: Mode, rank: u8) -> Option<[Edge; 4]> {
        let skin = self.skin(id);
        let look = self.d.look(id);
        let (hushed, ends) = (look.hushed, ends_in(mode));
        if skin.border_styles == [LineStyle::None; 4] && hushed == [false; 4] {
            return None;
        }
        const ALL: [P; 4] = [
            P::BorderTopWidth,
            P::BorderRightWidth,
            P::BorderBottomWidth,
            P::BorderLeftWidth,
        ];
        let k = self.d.key(self.vm, id)?;
        // The layout gives each of two cells half of what they share.
        let scale = page(self.vm).options.scale as f32;
        let widths = ALL.map(|p| whole_dots(px(&get(self.vm, k, p)), scale));
        Some(std::array::from_fn(|i| match skin.border_styles[i] {
            _ if hushed[i] => HIDDEN,
            LineStyle::None => NONE,
            style => Edge {
                width: widths[i],
                style,
                // It keeps others away even when nobody sees it.
                color: match skin.visible {
                    true => skin.border_colors[i],
                    false => CLEAR,
                },
                rank,
                ends: ends[i],
            },
        }))
    }
    pub(super) fn edges(&mut self, table: Id) {
        // The net is made for the table in one piece, and then cut with it.
        let pieces = self.pieces_of(table);
        let whole = self.frame(table).border;
        let axis = self.d.look(table).mode.block();
        let mut cells: Vec<(Id, Rect)> = Vec::new();
        let mut rows: Vec<(Id, Rect, u8)> = Vec::new();
        let mode = self.d.look(table).mode;
        let mut work: Vec<Id> = self.d.kids(table).to_vec();
        work.extend(self.d.made(table));
        while let Some(i) = work.pop() {
            let d = self.d.look(i).display;
            let r = self.unparted(whole, &pieces, i, axis);
            match d {
                Display::Cell => cells.push((i, r)),
                Display::Row => {
                    rows.push((i, r, OF_ROW));
                    work.extend(self.d.kids(i));
                    work.extend(self.d.made(i));
                }
                d if d.is_group() => {
                    rows.push((i, r, OF_GROUP));
                    work.extend(self.d.kids(i));
                    work.extend(self.d.made(i));
                }
                // There may be more columns than have a cell.
                Display::Column if r.size.iter().all(|x| *x > 0.0) => {
                    rows.push((i, r, OF_COLUMN));
                }
                Display::ColumnGroup => {
                    if r.size.iter().all(|x| *x > 0.0) {
                        rows.push((i, r, OF_COLUMNS));
                    }
                    work.extend(self.d.kids(i));
                }
                _ => {}
            }
        }
        let ends = |axis: usize| {
            let both = |r: &Rect| [r.at[axis], r.at[axis] + r.size[axis]];
            places(cells.iter().flat_map(|c| both(&c.1)).collect())
        };
        let (xs, ys) = (ends(0), ends(1));
        let (mut xs, mut ys) = (xs, ys);
        if xs.len() < 2 || ys.len() < 2 {
            // What is in it is in a cell that no element stands for.
            let f = self.grid_frame(table);
            let r = f.area(Area::Padding);
            if r.size.iter().any(|x| *x <= 0.0) {
                return;
            }
            xs = vec![r.at[0], r.at[0] + r.size[0]];
            ys = vec![r.at[1], r.at[1] + r.size[1]];
        }
        let (w, h) = (xs.len(), ys.len());
        // One where every cell has lines of its own may have more crossings
        // than there is room for.
        if w.saturating_mul(h) > MOST {
            return;
        }
        // The edge that goes down from each crossing, and that to the right.
        let mut down = vec![NONE; w * h];
        let mut along = vec![NONE; w * h];
        let mut wish = |r: Rect, sides: [Edge; 4]| {
            let (x0, x1) = (nth(&xs, r.at[0]), nth(&xs, r.at[0] + r.size[0]));
            let (y0, y1) = (nth(&ys, r.at[1]), nth(&ys, r.at[1] + r.size[1]));
            let one = |e: &mut Edge, s: &Edge| {
                if s.beats(e) {
                    *e = *s;
                }
            };
            for x in x0..x1 {
                one(&mut along[y0 * w + x], &sides[0]);
                one(&mut along[y1 * w + x], &sides[2]);
            }
            for y in y0..y1 {
                one(&mut down[y * w + x1], &sides[1]);
                one(&mut down[y * w + x0], &sides[3]);
            }
        };
        for (id, r) in &cells {
            if let Some(s) = self.sides(*id, mode, OF_CELL) {
                wish(*r, s);
            }
        }
        for (id, r, rank) in &rows {
            if let Some(s) = self.sides(*id, mode, *rank) {
                wish(*r, s);
            }
        }
        if let Some(s) = self.sides(table, mode, OF_TABLE) {
            let all = Rect {
                at: [xs[0], ys[0]],
                size: [xs[w - 1] - xs[0], ys[h - 1] - ys[0]],
            };
            wish(all, s);
        }
        // No line of a row or a column goes through a cell that spans several.
        for (_, r) in &cells {
            let (x0, x1) = (nth(&xs, r.at[0]), nth(&xs, r.at[0] + r.size[0]));
            let (y0, y1) = (nth(&ys, r.at[1]), nth(&ys, r.at[1] + r.size[1]));
            for y in y0..y1 {
                (x0 + 1..x1).for_each(|x| down[y * w + x] = NONE);
            }
            for y in y0 + 1..y1 {
                (x0..x1).for_each(|x| along[y * w + x] = NONE);
            }
        }
        // Where edges cross, the stronger one goes through.
        let mut out: Vec<(Edge, Item)> = Vec::new();
        let mut put = |rect: Rect, e: &Edge, upright: bool| {
            if e.width <= 0.0 || is_clear(e.color) || rect.size.iter().any(|x| *x <= 0.0) {
                return;
            }
            // A line between two cells has no inside.
            let style = match e.style {
                LineStyle::Inset => LineStyle::Ridge,
                LineStyle::Outset => LineStyle::Groove,
                s => s,
            };
            if style == LineStyle::Solid {
                let shape = plain(rect);
                let brush = Brush::Solid(e.color);
                out.push((*e, Item::Fill { shape, brush }));
                return;
            }
            let mut widths = [0.0; 4];
            widths[if upright { 3 } else { 0 }] = e.width;
            let border = Item::Border {
                shape: plain(rect),
                widths,
                styles: [style; 4],
                colors: [e.color; 4],
            };
            out.push((*e, border));
        };
        for x in 0..w {
            let mut y = 0;
            while y + 1 < h {
                let e = down[y * w + x];
                let from = y;
                while y + 1 < h && down[y * w + x].is_like(&e) {
                    y += 1;
                }
                let half = |y: usize| {
                    let left = if x > 0 {
                        along[y * w + x - 1].width
                    } else {
                        0.0
                    };
                    let right = if x + 1 < w {
                        along[y * w + x].width
                    } else {
                        0.0
                    };
                    left.max(right) / 2.0
                };
                let (a, b) = (half(from), half(y));
                let rect = Rect {
                    at: [xs[x] - e.width / 2.0, ys[from] - a],
                    size: [e.width, ys[y] - ys[from] + a + b],
                };
                put(rect, &e, true);
            }
        }
        for y in 0..h {
            let mut x = 0;
            while x + 1 < w {
                let e = along[y * w + x];
                let from = x;
                while x + 1 < w && along[y * w + x].is_like(&e) {
                    x += 1;
                }
                // It fills the corners it makes with the others.
                let half = |x: usize| {
                    let above = if y > 0 {
                        down[(y - 1) * w + x].width
                    } else {
                        0.0
                    };
                    let below = if y + 1 < h {
                        down[y * w + x].width
                    } else {
                        0.0
                    };
                    above.max(below) / 2.0
                };
                let (a, b) = (half(from), half(x));
                let rect = Rect {
                    at: [xs[from] - a, ys[y] - e.width / 2.0],
                    size: [xs[x] - xs[from] + a + b, e.width],
                };
                put(rect, &e, false);
            }
        }
        out.sort_by(|a, b| match (a.0.beats(&b.0), b.0.beats(&a.0)) {
            (true, _) => Ordering::Greater,
            (_, true) => Ordering::Less,
            _ => Ordering::Equal,
        });
        if pieces.len() < 2 {
            self.out().items.extend(out.into_iter().map(|x| x.1));
            return;
        }
        let count = pieces.len();
        for (n, p) in pieces.iter().enumerate() {
            // What is on the outer edges reaches out of the table by a half.
            let from = if n == 0 { f32::MIN } else { p.from };
            let to = if n + 1 == count {
                f32::MAX
            } else {
                p.from + p.long
            };
            let cut = out
                .iter()
                .filter_map(|(_, i)| p.cut(i, [from, to], whole, axis));
            self.sinks[self.on].items.extend(cut);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_cell_where_a_table_begins_comes_first_whichever_way_it_goes() {
        // The sides are the upper, the right, the lower and the left one.
        let mut mode = Mode::default();
        assert_eq!(ends_in(mode), [false, true, true, false]);
        mode.reversed = true;
        assert_eq!(ends_in(mode), [false, false, true, true]);
        (mode.vertical, mode.from_right) = (true, true);
        assert_eq!(ends_in(mode), [true, false, false, true]);
        mode.reversed = false;
        assert_eq!(ends_in(mode), [false, false, true, true]);
    }
    #[test]
    fn the_wider_edge_wins_and_among_equals_that_of_the_cell() {
        let black = Color([0, 0, 0, 255]);
        let one = |width, style, rank| Edge {
            width,
            style,
            color: black,
            rank,
            ends: false,
        };
        let thin = one(1.0, LineStyle::Solid, 4);
        assert!(one(2.0, LineStyle::Dotted, 1).beats(&thin));
        assert!(thin.beats(&one(1.0, LineStyle::Dashed, 4)));
        assert!(thin.beats(&one(1.0, LineStyle::Solid, 3)));
        // The one that comes first wins where nothing else tells.
        let first = Edge { ends: true, ..thin };
        assert!(first.beats(&thin) && first.is_like(&thin));
    }
    #[test]
    fn nothing_beats_an_edge_that_is_to_be_hidden() {
        let wide = Edge {
            width: 20.0,
            style: LineStyle::Double,
            color: Color([0, 0, 0, 255]),
            rank: OF_CELL,
            ends: true,
        };
        assert!(HIDDEN.beats(&wide) && !wide.beats(&HIDDEN));
    }
}
