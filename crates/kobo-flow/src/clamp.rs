//! Boxes that end after so many lines, or where they are full, and the mark
//! that says there is more.
//!
//! All of the box is laid out first. Then its lines are gone through in the
//! order they have in the document, as far as there is room. What comes after
//! that is hidden and takes up none, and the blocks that go on there end.

use crate::style::{self, Clamp, Len, TextAlign, Which};
use crate::text::Kind as PieceKind;
use crate::{text, End, Flow, Id, Kind, Mode, DEEPEST};
use std::rc::Rc;

/// What stands at the end of the last line that is shown.
#[derive(Clone, PartialEq, Debug)]
pub struct Mark {
    pub text: Rc<str>,
    /// Where it begins on the line its letters stand on, from the corner of the
    /// block with that line.
    pub at: [f32; 2],
    pub width: f32,
}
/// What is left of a box.
pub(crate) struct Clamped {
    /// How high that is.
    pub content: f32,
    hidden: Vec<Id>,
    line: Line,
    /// Boxes along lines, and how far down the block with them begins.
    along: Vec<(Id, f32)>,
}
/// A line as it comes together.
#[derive(Clone, Debug)]
struct Line {
    /// The block that it is in.
    owner: Id,
    /// How far down it goes.
    bottom: f32,
    /// What is on it: pieces of text, by their number, and boxes.
    on: Vec<(Id, Option<usize>)>,
}
impl Line {
    fn none(top: f32) -> Line {
        Line {
            owner: crate::PAGE,
            bottom: top,
            on: Vec::new(),
        }
    }
}
/// How far things have come.
#[derive(Clone, Debug)]
struct Point {
    line: Line,
    /// How far down all of it goes, and the margin below that.
    y: f32,
    trail: f32,
    /// So many lines and boxes that take up room.
    count: usize,
}
struct Walk {
    depth: u32,
    /// Lines that are still to come.
    left: Option<u16>,
    now: Point,
    /// The same before the line that is being gone through.
    before: Point,
    is_over: bool,
    /// Boxes without any height since the last line.
    empty: Vec<Id>,
    hidden: Vec<Id>,
    /// From which piece on a text is not shown.
    after: Vec<(Id, usize)>,
    along: Vec<(Id, f32)>,
    /// Blocks that end earlier than they did.
    ended: Vec<(Id, f32)>,
}
/// Where the walk is.
#[derive(Clone, Copy)]
struct Spot {
    owner: Id,
    /// How far down the corner is that places are from.
    top: f32,
    /// How far down what is here may go, with what comes below it when the
    /// blocks around it end.
    most: f32,
    foot: [f32; 2],
    /// Places do not have in them yet how far a box is moved.
    is_raw: bool,
}

impl Flow {
    /// Where a box ends that shows only so much, given how high it may be.
    /// `None` if all of it is shown.
    pub(crate) fn clamp(&mut self, id: Id, kids: &[Id], how: &Clamp, high: f32) -> Option<Clamped> {
        let start = Point {
            line: Line::none(f32::NEG_INFINITY),
            y: 0.0,
            trail: 0.0,
            count: 0,
        };
        let mut w = Walk {
            depth: 0,
            left: how.lines,
            before: start.clone(),
            now: start,
            is_over: false,
            empty: Vec::new(),
            hidden: Vec::new(),
            after: Vec::new(),
            along: Vec::new(),
            ended: Vec::new(),
        };
        let spot = Spot {
            owner: id,
            top: 0.0,
            most: if how.fits { high } else { f32::INFINITY },
            foot: [0.0; 2],
            is_raw: true,
        };
        self.walk(&mut w, kids, spot);
        if !w.is_over {
            return None;
        }
        for (id, from) in w.after.into_iter().rev() {
            self.cut_off(id, from);
        }
        for (id, high) in w.ended {
            self.undo(id);
            self.node_mut(id).place.size[1] = high;
        }
        let trail = if how.is_old { 0.0 } else { w.now.trail };
        Some(Clamped {
            content: w.now.y + trail,
            hidden: w.hidden,
            line: w.now.line,
            along: w.along,
        })
    }
    /// Hides what is too much, once all of the box is where it is to be. `down`
    /// is how far that has moved what stands right in it.
    pub(crate) fn end_clamped(&mut self, id: Id, c: Clamped, how: &Clamp, down: f32) {
        for h in c.hidden {
            self.hide(h);
        }
        let end = c.line.bottom + down;
        for &(i, top) in &c.along {
            let n = self.node(i);
            let own = if n.place.holder == id { 0.0 } else { down };
            let from = |f: &crate::Fragment| f.base + top + own > end;
            if let Some(at) = n.place.fragments.iter().position(from) {
                self.cut_off(i, at);
            }
        }
        let Some(mark) = how.mark.clone().filter(|m| !m.is_empty()) else {
            return;
        };
        if !c.line.on.is_empty() {
            let along: Vec<Id> = c.along.iter().map(|a| a.0).collect();
            self.put_mark(&c.line, mark, how, &along);
        }
    }
    /// The mark at the end of the last line in a block, if there is one.
    pub fn end_mark(&self, id: Id) -> Option<&Mark> {
        self.node(id).rare.as_ref()?.end_mark.as_ref()
    }
    /// Whether a box comes after the last line that the one around it shows.
    pub fn is_hidden(&self, id: Id) -> bool {
        self.node(id).place.hidden
    }
    fn hide(&mut self, id: Id) {
        self.undo(id);
        self.node_mut(id).place.hidden = true;
    }
    /// It and what it is in are laid out anew the next time, as more of it may
    /// be seen then.
    fn undo(&mut self, id: Id) {
        self.node_mut(id).done = None;
        for up in self.above(id).collect::<Vec<_>>() {
            self.node_mut(up).done = None;
        }
    }
    /// Only so many pieces of a text are shown.
    fn cut_off(&mut self, id: Id, at: usize) {
        self.node_mut(id).place.fragments.truncate(at);
        self.undo(id);
    }

    fn walk(&mut self, w: &mut Walk, kids: &[Id], s: Spot) {
        // What is deeper has no place at all.
        if w.depth > DEEPEST {
            return;
        }
        w.depth += 1;
        for &k in kids {
            self.walk_one(w, k, s);
        }
        w.depth -= 1;
    }
    fn walk_one(&mut self, w: &mut Walk, k: Id, s: Spot) {
        let n = self.node(k);
        // What is placed by hand is where it says, wherever the lines end.
        if n.look.is_out() {
            return;
        }
        if n.look.floats() {
            match w.is_over {
                true => w.hidden.push(k),
                false => w.empty.push(k),
            }
            return;
        }
        let within = n.boxes.clone().unwrap_or_else(|| n.kids.clone());
        if self.is_in_lines(k) {
            if !matches!(n.kind, Kind::Text(_) | Kind::Break) {
                self.walk(w, &within, s);
                w.along.push((k, s.top));
                return;
            }
            for i in 0..n.place.fragments.len() {
                if self.reach_line(w, k, Some(i), s) {
                    continue;
                }
                if !matches!(self.node(k).kind, Kind::Break) {
                    w.after.push((k, i));
                }
                break;
            }
            return;
        }
        if self.is_inline(k) {
            if !self.reach_line(w, k, None, s) {
                w.hidden.push(k);
            }
            return;
        }
        self.walk_block(w, k, &within, s);
    }
    /// Something stands on a line. False if that line is not shown.
    fn reach_line(&self, w: &mut Walk, k: Id, piece: Option<usize>, s: Spot) -> bool {
        if w.is_over {
            return false;
        }
        let n = self.node(k);
        let p = &n.place;
        let top = if s.is_raw { s.top } else { s.top - p.moved[1] };
        let fonts = &*self.fonts;
        let own = &self.node(s.owner).look;
        let (bottom, is_new) = match piece {
            Some(i) => {
                let Some(f) = p.fragments.get(i) else {
                    return true;
                };
                let base = top + f.base;
                // Letters that are lower than others are on their line.
                let is_new = w.now.line.owner != s.owner || base > w.now.line.bottom;
                let down = text::around(fonts, &n.look, self.dot).1;
                let around = match is_new {
                    true => text::around(fonts, own, self.dot).1,
                    false => down,
                };
                (base + down.max(around), is_new)
            }
            None => {
                let from = top + p.at[1] - p.margin[0];
                let to = top + p.at[1] + p.size[1] + p.margin[2];
                let line = &w.now.line;
                let is_new = line.owner != s.owner || from > line.bottom - 0.5;
                (to, is_new)
            }
        };
        if is_new {
            if w.left == Some(0) {
                self.stop(w, true);
                return false;
            }
            w.left = w.left.map(|n| n - 1);
            w.before = w.now.clone();
            w.now.line = Line {
                owner: s.owner,
                bottom,
                on: Vec::new(),
            };
            w.now.count += 1;
        }
        let line = &mut w.now.line;
        line.bottom = line.bottom.max(bottom);
        line.on.push((k, piece));
        let bottom = line.bottom;
        if bottom + s.foot[0] + s.foot[1] > s.most + 0.01 && w.now.count > 1 {
            // All of the line goes, also what was there before it was too high.
            let gone = std::mem::replace(&mut w.now, w.before.clone());
            for (id, piece) in gone.line.on {
                match piece {
                    None => w.hidden.push(id),
                    Some(i) => match w.after.last_mut() {
                        Some(last) if last.0 == id => last.1 = last.1.min(i),
                        _ => w.after.push((id, i)),
                    },
                }
            }
            self.stop(w, false);
            return true;
        }
        w.now.y = w.now.y.max(bottom);
        w.now.trail = 0.0;
        if is_new {
            w.empty.clear();
        }
        true
    }
    /// Nothing is shown from here on. What takes no room since the last line
    /// is not either, where the end comes right after that.
    fn stop(&self, w: &mut Walk, at_line: bool) {
        w.is_over = true;
        let empty = std::mem::take(&mut w.empty);
        if at_line {
            w.hidden.extend(empty);
        }
    }
    fn walk_block(&mut self, w: &mut Walk, k: Id, within: &[Id], s: Spot) {
        let n = self.node(k);
        let p = &n.place;
        let top = s.top + p.at[1] - if s.is_raw { 0.0 } else { p.moved[1] };
        let (high, after) = (p.size[1], p.margin[2]);
        let feet = p.border[2] + p.padding[2];
        let look = n.look.clone();
        if w.is_over {
            w.hidden.push(k);
            return;
        }
        let foot = match feet > 0.0 {
            true => [s.foot[0] + feet + s.foot[1].max(after), 0.0],
            false => [s.foot[0], s.foot[1].max(after)],
        };
        let fits = |high: f32| top + high + s.foot[0] + s.foot[1].max(after) <= s.most + 0.01;
        let is_own = self.is_closed(k, Mode::default()) || look.apart;
        let named = !look.size[1].is_auto() || look.ratio.is_some();
        // One that says itself how high it is has all of that or nothing.
        let mut most = s.most;
        if is_own || named {
            if high <= 0.0 && is_own {
                w.empty.push(k);
                return;
            }
            let is_full = w.left == Some(0) && high > 0.0;
            if is_full || (!fits(high) && w.now.count > 0) {
                self.stop(w, is_full);
                w.hidden.push(k);
                return;
            }
            most = f32::INFINITY;
        } else if let Len::Px(limit) = look.max[1] {
            if fits(limit) {
                most = f32::INFINITY;
            }
        }
        let count = w.now.count;
        if is_own {
            w.now.line = Line::none(top + high);
            w.now.y = w.now.y.max(top + high);
            w.now.trail = after;
            w.now.count += 1;
            w.empty.clear();
            return;
        }
        let inside = Spot {
            owner: k,
            top,
            most,
            foot,
            is_raw: false,
        };
        let from = w.now.y;
        self.walk(w, within, inside);
        if w.is_over && w.now.count == count {
            // The end comes before the first line in it.
            w.hidden.push(k);
            return;
        }
        if !w.is_over {
            if high <= 0.0 && w.now.count == count {
                w.empty.push(k);
                return;
            }
            // Nothing else is known to be in it but borders and padding.
            if w.now.count == count {
                if w.left == Some(0) || !fits(high) {
                    self.stop(w, w.left == Some(0));
                    w.hidden.push(k);
                    return;
                }
                w.now.line = Line::none(top + high);
                w.now.count += 1;
            }
            w.now.y = match named {
                true => top + high,
                false => w.now.y.max(top + high),
            };
            w.now.trail = match feet > 0.0 || named {
                true => after,
                false => w.now.trail.max(after),
            };
            return;
        }
        let mut ends = high;
        if !named {
            let line = &w.now;
            let own = if feet > 0.0 { line.trail } else { 0.0 };
            let natural = (line.y + own - top).max(0.0) + feet;
            let e = self.edges(k, None);
            let (least, _) = self.bounds(k, 1, None, &e);
            ends = self
                .resized(k, Which::Own, 1, natural, None, &e)
                .max(least)
                .min(high);
        }
        if ends < high {
            w.ended.push((k, ends));
        }
        let bottom = top + ends;
        w.now.trail = match feet > 0.0 || named {
            true => after,
            false => w.now.trail.max(after),
        };
        w.now.y = if named { bottom } else { bottom.max(from) };
    }

    /// Where things on a line begin and end along it, from the corner of the
    /// block with it.
    fn sides_of(&self, (id, piece): (Id, Option<usize>)) -> Option<[f32; 2]> {
        let p = &self.node(id).place;
        match piece {
            Some(i) => {
                let f = p.fragments.get(i)?;
                // What hangs over the end of its line may stay there.
                let back = self
                    .nodes
                    .get(p.holder as usize)
                    .is_some_and(|h| h.look.mode.reversed);
                let [start, end] = [f.at[0], f.at[0] + f.size[0]];
                Some(match back {
                    true => [(start + f.hangs).min(end), end],
                    false => [start, (end - f.hangs).max(start)],
                })
            }
            None => Some([p.at[0] - p.margin[3], p.at[0] + p.size[0] + p.margin[1]]),
        }
    }
    /// Makes room for the mark at the end of a line and puts it there.
    fn put_mark(&mut self, line: &Line, mark: Rc<str>, how: &Clamp, along: &[Id]) {
        let owner = line.owner;
        let look = self.node(owner).look.clone();
        let back = look.mode.reversed;
        // All of this is as if the line went to the right.
        let turn = |[a, b]: [f32; 2]| if back { [-b, -a] } else { [a, b] };
        let p = &self.node(owner).place;
        let [first, last] = turn([
            p.border[3] + p.padding[3],
            p.size[0] - p.border[1] - p.padding[1],
        ]);
        let fonts = self.fonts.clone();
        let width = fonts.width(&look.font, &mark);
        let mut on = line.on.clone();
        let base = on
            .iter()
            .filter_map(|&(id, i)| Some(self.node(id).place.fragments.get(i?)?.base))
            .fold(None, |a: Option<f32>, b| Some(a.map_or(b, |a| a.max(b))));
        let sides: Vec<[f32; 2]> = on
            .iter()
            .filter_map(|&o| self.sides_of(o).map(turn))
            .collect();
        let start = sides.iter().map(|s| s[0]).fold(f32::INFINITY, f32::min);
        if !start.is_finite() {
            return;
        }
        // Edges of the boxes around the words are on the line as well.
        let is_here = |b: f32| base.is_some_and(|base| (b - base).abs() < 0.5);
        let frames: Vec<(Id, usize)> = along
            .iter()
            .filter(|&&a| self.node(a).place.holder == owner)
            .filter_map(|&a| {
                let all = &self.node(a).place.fragments;
                let at = all.iter().rposition(|f| is_here(f.base))?;
                Some((a, at))
            })
            .collect();
        let around = frames
            .iter()
            .filter_map(|&(a, i)| self.sides_of((a, Some(i))).map(turn));
        let mut end = sides
            .iter()
            .copied()
            .chain(around)
            .fold(start, |e, s| e.max(s[1]));
        let share = match (look.align, back) {
            (TextAlign::End, _) | (TextAlign::Right, false) | (TextAlign::Left, true) => 1.0,
            (TextAlign::Center | TextAlign::Around, _) => 0.5,
            _ => 0.0,
        };
        let from = if share > 0.0 { start.max(first) } else { first };
        let limit = from + (last - first) - width + 0.01;
        while end > limit {
            let Some((id, piece)) = on.pop() else { break };
            let Some([a, _]) = self.sides_of((id, piece)).map(turn) else {
                continue;
            };
            if a < limit {
                if let Some(i) = piece {
                    if let Some(w) = self.shorten(id, i, limit - a, how, on.is_empty()) {
                        end = a + w;
                        if let Some(f) = self.node_mut(id).place.fragments.get_mut(i) {
                            f.at[0] = if back { -end } else { a };
                            f.size[0] = w;
                        }
                        self.cut_off(id, i + 1);
                        break;
                    }
                }
            }
            match piece {
                Some(i) => self.cut_off(id, i),
                None => self.hide(id),
            }
            let left = on.iter().filter_map(|&o| self.sides_of(o).map(turn));
            end = left.fold(start, |e, s| e.max(s[1]));
        }
        // Boxes around words end with them.
        for &(a, i) in &frames {
            let Some([x, to]) = self.sides_of((a, Some(i))).map(turn) else {
                continue;
            };
            let is_cut = to > end;
            if let Some(f) = self
                .node_mut(a)
                .place
                .fragments
                .get_mut(i)
                .filter(|_| is_cut)
            {
                f.size[0] = (end - x).max(0.0);
                f.at[0] = if back { -x.max(end) } else { x };
            }
        }
        // The rest stands where lines go, with the mark as a part of it.
        let by = match share > 0.0 {
            true => first + (last - first - (end - start) - width).max(0.0) * share - start,
            false => 0.0,
        };
        let by_side = if back { -by } else { by };
        let frames = frames.into_iter().map(|(a, i)| (a, Some(i)));
        for (id, piece) in on.iter().copied().chain(frames).collect::<Vec<_>>() {
            let p = &mut self.node_mut(id).place;
            match piece {
                Some(i) => {
                    if let Some(f) = p.fragments.get_mut(i) {
                        f.at[0] += by_side;
                    }
                }
                None => p.at[0] += by_side,
            }
        }
        let place = &self.node(owner).place;
        let base = base.unwrap_or(place.size[1] - place.border[2] - place.padding[2]);
        let x = end + by;
        self.undo(owner);
        self.node_mut(owner).rare().end_mark = Some(Mark {
            text: mark,
            at: [if back { -x - width } else { x }, base],
            width,
        });
    }
    /// Cuts a piece of text so that it is no wider than this, and tells how wide
    /// it is then. `None` if nothing of it may stay.
    fn shorten(&mut self, id: Id, at: usize, room: f32, how: &Clamp, alone: bool) -> Option<f32> {
        let pieces = self.pieces(id);
        let fonts = self.fonts.clone();
        let n = self.node(id);
        let Kind::Text(t) = &n.kind else { return None };
        let f = *n.place.fragments.get(at)?;
        let look = n.look.clone();
        let all = t.get(f.from as usize..f.to as usize)?;
        // Lines end between words, unless there is only one, or none may.
        let mut found = None;
        if look.space.wrap && !how.is_old {
            let within = pieces
                .iter()
                .rev()
                .filter(|p| p.from >= f.from && p.from < f.to);
            for p in within {
                let ends = match p.kind {
                    PieceKind::Space => true,
                    PieceKind::Word => p.splits,
                    PieceKind::Break => false,
                };
                if !ends || p.from == f.from {
                    continue;
                }
                let Some(part) = all.get(..(p.from - f.from) as usize) else {
                    continue;
                };
                let part = if look.space.collapse {
                    part.trim_end()
                } else {
                    part
                };
                let is_parted = part.ends_with('\u{ad}');
                let mut width = text::width(&*fonts, &look.font, part);
                if is_parted {
                    width += text::hyphen(&*fonts, &look);
                }
                if width <= room {
                    found = Some((part.len(), width, is_parted)).filter(|p| p.0 > 0);
                    break;
                }
            }
        }
        if found.is_none() && (how.is_old || !look.space.wrap || (alone && how.cuts)) {
            let shown = if look.space.collapse {
                all.trim_end()
            } else {
                all
            };
            if shown.is_empty() {
                return None;
            }
            let (to, width) = match text::width(&*fonts, &look.font, shown) {
                w if w <= room => (shown.len(), w),
                _ => text::cut(&*fonts, &look.font, shown, room),
            };
            if width > room && !alone {
                return None;
            }
            // A space before the mark would look like the end of a word.
            let part = shown.get(..to).map_or(shown, |p| match how.is_old {
                true if look.space.collapse => p.trim_end(),
                _ => p,
            });
            let width = match part.len() == to {
                true => width,
                false => text::width(&*fonts, &look.font, part),
            };
            found = Some((part.len(), width, false));
        }
        let (to, width, is_parted) = found?;
        let f = self.node_mut(id).place.fragments.get_mut(at)?;
        f.to = f.from + to as u32;
        (f.stretch, f.hangs) = (0.0, 0.0);
        f.end = if is_parted { End::Hyphen } else { End::None };
        Some(width)
    }
}

/// The room that is there for a box that ends where it is full: as high as it
/// is or may be at most.
pub(crate) fn room(base: Option<f32>, most: f32, inner: f32) -> f32 {
    base.unwrap_or(f32::INFINITY).min((most - inner).max(0.0))
}

/// Whether a box ends in such a way at all.
pub(crate) fn is_clamped(look: &style::Style) -> bool {
    look.clamp.is_some() && !look.mode.vertical && look.columns.is_none()
}
