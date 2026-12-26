//! Formulas: fractions, roots, signs that grow, letters above and below others.
//!
//! Each element of a formula is a box like others, with borders and margins of
//! its own. What is different is how the boxes in it stand to each other, and
//! that is here. The shares of the size of the letters are those that printed
//! books have had for long.

use crate::block::Run;
use crate::style::{Look, TextAlign};
use crate::text::{self, Grown};
use crate::{Ask, Flow, Font, Got, Id, Kind, Len, Room};
use std::rc::Rc;

/// What an element of a formula is. Lengths are in pixels.
#[derive(Clone, PartialEq, Debug)]
pub struct Sum {
    pub part: Part,
    /// There is room for large signs, with what belongs to them above and below.
    pub open: bool,
    /// What is raised here is raised less, as something stands above it.
    pub cramped: bool,
}
#[derive(Clone, PartialEq, Debug)]
pub enum Part {
    /// One beside the other.
    Row,
    /// The formula as a whole, which may go over several lines.
    Whole,
    /// Letters or numbers.
    Letters,
    Sign(Sign),
    /// Nothing but room: how wide, above the line and below it.
    Room([f32; 3]),
    /// With a line so thick, if that is said.
    Fraction(Option<f32>),
    /// With a number on the root.
    Root(bool),
    /// Lower and upper, as far as there are any.
    Scripts([bool; 2]),
    /// Below and above, and which of them is a mark that belongs to the letter.
    Limits([bool; 2], [bool; 2]),
    /// Pairs of lower and upper after the first, and so many children before
    /// the mark that those in front of it come after.
    Many(Option<u16>),
    /// Told width, height above and below the line, and where its content is
    /// from there.
    Padded([Option<f32>; 3], [f32; 2]),
    /// Lines around it: top, right, bottom, left, and through it.
    Framed([bool; 5]),
}
#[derive(Clone, PartialEq, Debug)]
pub struct Sign {
    pub letter: char,
    /// Room before and after it.
    pub apart: [f32; 2],
    pub grows: bool,
    /// It grows as much above the middle of the line as below.
    pub even: bool,
    /// It is larger where there is room.
    pub large: bool,
    /// What is above and below it goes beside it where there is no room.
    pub moves: bool,
    /// How large it is at least, and at most.
    pub bounds: [f32; 2],
}
impl Sign {
    /// Whether it grows along the line and not across it.
    fn is_flat(&self) -> bool {
        matches!(
            u32::from(self.letter),
            0x2d | 0x5e | 0x5f | 0x7e | 0xaf | 0x2c6 | 0x2c7 | 0x2c9 | 0x2cd | 0x2dc | 0x302
                | 0x303 | 0x304 | 0x305 | 0x332 | 0x203e | 0x2190 | 0x2192 | 0x2194
                | 0x219a..=0x219e | 0x21a0 | 0x21a2..=0x21a4 | 0x21a6 | 0x21a9..=0x21ae
                | 0x21bc | 0x21bd | 0x21c0 | 0x21c1 | 0x21cb | 0x21cc | 0x21d0 | 0x21d2 | 0x21d4
                | 0x2212 | 0x2500 | 0x23b4..=0x23b6 | 0x23dc..=0x23e1 | 0x27f5..=0x27fc
        )
    }
}

/// How large a sign is to be: across the line, or along it.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Want {
    High(f32),
    Long(f32),
}
/// What is drawn of a formula beside its letters. Places are from the corner of
/// what is within the borders and the padding of its box.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Drawn {
    pub bars: Vec<[f32; 4]>,
    pub sign: Option<Drawing>,
}
/// A sign that has grown. It takes the place of the text of its box, if there
/// is any.
#[derive(Clone, PartialEq, Debug)]
pub struct Drawing {
    pub letter: char,
    pub upright: bool,
    pub size: f32,
    /// Its first corner.
    pub at: [f32; 2],
}
/// What the box of an element of a formula has beside others.
#[derive(Debug)]
pub(crate) struct Formula {
    sum: Rc<Sum>,
    want: Option<Want>,
    drawn: Drawn,
    /// At which share of its size it is drawn.
    by: f32,
}

/// Where something is from the start of a line and how far it goes above and
/// below that line.
#[derive(Clone, Copy, Debug, Default)]
struct Bit {
    wide: f32,
    up: f32,
    down: f32,
}

// Shares of the size of the letters.
const MIDDLE: f32 = 0.25;
const LINE: f32 = 0.04;
/// No formula is made smaller than this to fit into its room.
const SMALLEST: f32 = 0.5;
/// How far lines after the first of a long formula go in.
const INDENT: f32 = 2.0;

/// How a box is laid out by itself, always in the same way, so that it is done
/// only once.
const FREE: Ask = Ask {
    known: [None; 2],
    room: [Room::Most; 2],
    whole: [None; 2],
    own: true,
    lift: 0.0,
    loose: false,
};

impl Flow {
    /// Makes a box part of a formula, or no longer.
    pub fn set_sum(&mut self, id: Id, sum: Option<Sum>) {
        let old = self.sum_of(id);
        if old.as_deref() == sum.as_ref() {
            return;
        }
        self.touch(id);
        self.node_mut(id).rare().formula = sum.map(|s| {
            Box::new(Formula {
                sum: Rc::new(s),
                want: None,
                drawn: Drawn::default(),
                by: 1.0,
            })
        });
    }
    /// What is drawn for a box beside its text.
    pub fn drawn(&self, id: Id) -> Option<&Drawn> {
        let f = self.formula(id)?;
        let is_any = f.drawn.sign.is_some() || !f.drawn.bars.is_empty();
        is_any.then_some(&f.drawn)
    }
    fn formula(&self, id: Id) -> Option<&Formula> {
        self.node(id).rare.as_ref()?.formula.as_deref()
    }
    fn formula_mut(&mut self, id: Id) -> Option<&mut Formula> {
        self.node_mut(id).rare.as_mut()?.formula.as_deref_mut()
    }
    fn sum_of(&self, id: Id) -> Option<Rc<Sum>> {
        self.formula(id).map(|f| f.sum.clone())
    }
    /// The page gives a box another look, so the one it has to be compared with
    /// is that of before.
    pub(crate) fn back_to_full(&mut self, id: Id) {
        if let Some(full) = self.node_mut(id).rare.as_mut().and_then(|r| r.full.take()) {
            self.drop_pieces(id);
            self.node_mut(id).look = full;
            self.touch(id);
            if let Some(f) = self.formula_mut(id) {
                f.by = 1.0;
            }
        }
    }
    /// Whether what is in a box stands as in a formula, and not in lines.
    pub(crate) fn is_formula(&self, id: Id) -> bool {
        !self.node(id).look.mode.vertical
            && self.formula(id).is_some_and(|f| match f.sum.part {
                Part::Letters => false,
                // One that nobody has in a larger size stays as it is.
                Part::Sign(_) => self.grown_sign(id, f).is_some(),
                _ => true,
            })
    }
    /// How a sign grows, if it does and there is such a one.
    fn grown_sign(&self, id: Id, f: &Formula) -> Option<(char, bool, f32, Grown)> {
        let Part::Sign(s) = &f.sum.part else {
            return None;
        };
        let (upright, size) = match f.want {
            Some(Want::High(h)) => (true, h),
            Some(Want::Long(w)) => (false, w),
            // As large as the next size that there is.
            None if self.is_large(f) => (true, -1.0),
            None => return None,
        };
        let font = &self.node(id).look.font;
        let g = self.fonts.grown(font, s.letter, upright, size)?;
        Some((s.letter, upright, size, g))
    }
    pub(crate) fn is_whole_formula(&self, id: Id) -> bool {
        self.formula(id).is_some_and(|f| f.sum.part == Part::Whole)
    }
    fn is_large(&self, f: &Formula) -> bool {
        matches!(&f.sum.part, Part::Sign(s) if s.large && f.sum.open)
    }
    /// How wide the inside of such a box is, at least and at most.
    pub(crate) fn formula_wide(&mut self, id: Id) -> [f32; 2] {
        let Some(sum) = self.sum_of(id) else {
            return [0.0; 2];
        };
        if sum.part != Part::Whole {
            let w = self.formula_part(id, &sum, false).wide;
            return [w, w];
        }
        self.at_full_size(id);
        let row = self.long_row(id);
        let kids = self.set_row(row.0, f32::INFINITY, false);
        let parts = self.parts_of(row.0, &kids.1);
        let widest = parts.iter().copied().fold(0.0, f32::max);
        // Where it is asked how narrow a cell can be, it stays in one piece like
        // elsewhere, unless hardly any screen would be wide enough.
        let most = kids.0.wide + row.1;
        let least = ((widest + row.1) * SMALLEST).max(0.85 * self.view[0]);
        [least.min(most), most]
    }
    /// Lays out what is in such a box. Tells how far down it goes.
    pub(crate) fn formula_in(&mut self, run: &mut Run, id: Id) {
        let Some(sum) = self.sum_of(id) else { return };
        if let Some(f) = self.formula_mut(id) {
            f.drawn = Drawn::default();
        }
        let kids = self.node(id).kids.clone();
        for &k in kids.iter() {
            if matches!(self.node(k).kind, Kind::Text(_)) {
                self.node_mut(k).place.fragments.clear();
            }
        }
        let bit = match sum.part == Part::Whole {
            true => self.formula_whole(id, run.line),
            false => self.formula_part(id, &sum, true),
        };
        let free = run.line - bit.wide;
        let look = &self.node(id).look;
        let by = match look.align {
            TextAlign::Center | TextAlign::Around => (free / 2.0).max(0.0),
            TextAlign::End => free.max(0.0),
            TextAlign::Right if !run.mode.reversed => free.max(0.0),
            TextAlign::Left if run.mode.reversed => free.max(0.0),
            _ => 0.0,
        };
        for &k in kids.iter() {
            let n = self.node(k);
            if matches!(n.kind, Kind::Text(_)) {
                continue;
            }
            let is_out = n.look.is_out();
            let p = &mut self.node_mut(k).place;
            match is_out {
                true => p.still = [0.0; 2],
                false => p.at = [p.at[0] + by, p.at[1] + bit.up],
            }
            run.placed.push(k);
        }
        if let Some(f) = self.formula_mut(id) {
            for b in &mut f.drawn.bars {
                (b[0], b[1]) = (b[0] + by, b[1] + bit.up);
            }
            if let Some(s) = &mut f.drawn.sign {
                s.at = [s.at[0] + by, s.at[1] + bit.up];
            }
        }
        run.y = bit.up + bit.down;
        run.lined = run.y;
        (run.first, run.last) = (Some(bit.up), Some(bit.up));
    }

    // ---- What all parts need ----

    fn formula_size(&self, id: Id) -> f32 {
        self.node(id).look.font.size
    }
    /// What lengths in this formula have to be multiplied by, as it was made
    /// smaller than the page asks for.
    fn formula_by(&self, id: Id) -> f32 {
        self.formula(id).map_or(1.0, |f| f.by)
    }
    fn x_height(&self, id: Id) -> f32 {
        text::metrics(&*self.fonts, &self.node(id).look).x_height
    }
    /// The usual thickness of a line, in whole dots of the screen.
    fn formula_line(&self, size: f32) -> f32 {
        self.formula_dots(LINE * size)
    }
    fn formula_dots(&self, x: f32) -> f32 {
        (x / self.dot).round().max(1.0) * self.dot
    }
    /// The boxes in one that take part.
    fn sum_kids(&self, id: Id) -> Vec<Id> {
        let is_in = |k: &Id| {
            let n = self.node(*k);
            !matches!(n.kind, Kind::Text(_) | Kind::Break | Kind::MayBreak) && !n.look.is_out()
        };
        self.node(id).kids.iter().copied().filter(is_in).collect()
    }
    fn formula_bit(&mut self, id: Id) -> Bit {
        let Got { size, first, last } = self.by_itself(id, FREE);
        let e = self.edges(id, None);
        // A table stands in the middle of the line.
        let up = match self.node(id).look.display.is_table() {
            true => {
                let up = self.node(id).parent;
                size[1] / 2.0 + MIDDLE * self.formula_size(up)
            }
            false => first.or(last).unwrap_or(size[1]),
        };
        Bit {
            wide: size[0] + e.margin_along(0),
            up: up + e.margin[0],
            down: size[1] - up + e.margin[2],
        }
    }
    /// Puts a box so that its line is so far below that of what it is in.
    fn formula_put(&mut self, id: Id, bit: Bit, x: f32, down: f32) {
        let e = self.edges(id, None);
        let moved = self.moved(id, [None; 2]);
        let p = &mut self.node_mut(id).place;
        (p.margin, p.moved) = (e.margin, moved);
        p.at = [x + e.margin[3], down - bit.up + e.margin[0]];
    }
    /// The sign that a part of a row is about, if it is one: the sign itself, or
    /// what has something above it or beside it.
    fn formula_core(&self, id: Id) -> Option<(Id, Sign, Rc<Sum>)> {
        let mut at = id;
        for _ in 0..16 {
            let sum = self.sum_of(at)?;
            match &sum.part {
                Part::Sign(s) => return Some((at, s.clone(), sum.clone())),
                Part::Row | Part::Padded(..) => {
                    let kids = self.sum_kids(at);
                    let is_room = |k: &Id| {
                        let sum = self.sum_of(*k);
                        sum.is_some_and(|s| matches!(s.part, Part::Room(_)))
                    };
                    let mut rest = kids.into_iter().filter(|k| !is_room(k));
                    at = rest.next()?;
                    if rest.next().is_some() {
                        return None;
                    }
                }
                Part::Fraction(_) | Part::Scripts(_) | Part::Limits(..) | Part::Many(_) => {
                    at = *self.sum_kids(at).first()?;
                }
                _ => return None,
            }
        }
        None
    }
    /// Tells a sign how large it is to be, which may be within `outer`.
    fn formula_want(&mut self, outer: Id, sign: Id, want: Option<Want>) {
        let Some(f) = self.formula_mut(sign) else {
            return;
        };
        if std::mem::replace(&mut f.want, want) == want {
            return;
        }
        let mut at = sign;
        loop {
            self.node_mut(at).forget();
            if at == outer || at == crate::PAGE {
                return;
            }
            at = self.node(at).parent;
        }
    }

    // ---- Rows ----

    /// Puts things beside each other. With a limit, the row is parted into
    /// lines no longer than that. Tells where each ends too.
    fn set_row(&mut self, id: Id, limit: f32, keeps: bool) -> (Bit, Vec<(Id, f32, f32)>) {
        let kids = self.sum_kids(id);
        let size = self.formula_size(id);
        let by = self.formula_by(id);
        let cores: Vec<_> = kids.iter().map(|&k| self.formula_core(k)).collect();
        let grows = |c: &Option<(Id, Sign, Rc<Sum>)>| {
            c.as_ref().is_some_and(|c| c.1.grows && !c.1.is_flat())
        };
        // Signs are as high as what does not grow.
        let (mut up, mut down, mut any) = (0.0f32, 0.0f32, false);
        for (&k, _) in kids.iter().zip(&cores).filter(|x| !grows(x.1)) {
            let b = self.formula_bit(k);
            (up, down, any) = (up.max(b.up), down.max(b.down), true);
        }
        let mid = MIDDLE * size;
        let mut out = Vec::with_capacity(kids.len());
        let mut bits = Vec::with_capacity(kids.len());
        for (&k, core) in kids.iter().zip(&cores) {
            let mut apart = [0.0; 2];
            if let Some((sign, s, _)) = core {
                apart = s.apart.map(|x| x * by);
                if grows(core) {
                    let half = (up - mid).max(down + mid);
                    let whole = if s.even { 2.0 * half } else { up + down };
                    // A little less than what it is around looks as high.
                    let near = (whole * 0.901).max(whole - 0.5 * size);
                    let high = near.min(s.bounds[1] * by).max(s.bounds[0] * by);
                    let want = (any && high > size * 1.02).then_some(Want::High(high));
                    self.formula_want(k, *sign, want);
                }
            }
            let b = self.formula_bit(k);
            bits.push((k, b, apart));
            out.push((k, apart[0] + b.wide + apart[1], apart[0]));
        }
        let mut lines = vec![Bit::default()];
        let mut starts = vec![0];
        for (i, (_, b, apart)) in bits.iter().enumerate() {
            let wide = apart[0] + b.wide + apart[1];
            let line = lines[lines.len() - 1];
            // Only before a sign between two things, which has room at both
            // sides.
            let parts = apart[0] > 0.0 && apart[1] > 0.0 && i > starts[starts.len() - 1];
            // All up to the next such place goes along.
            let rest: f32 = match parts && limit.is_finite() {
                true => (i + 1..bits.len())
                    .take_while(|&j| !(bits[j].2[0] > 0.0 && bits[j].2[1] > 0.0))
                    .map(|j| out[j].1)
                    .sum(),
                false => 0.0,
            };
            if parts && line.wide + wide + rest > limit {
                lines.push(Bit {
                    wide: INDENT.min(limit / size / 8.0) * size,
                    ..Bit::default()
                });
                starts.push(i);
            }
            let n = lines.len() - 1;
            let l = &mut lines[n];
            l.wide += wide;
            (l.up, l.down) = (l.up.max(b.up), l.down.max(b.down));
        }
        let mut whole = lines[0];
        for l in &lines[1..] {
            whole.wide = whole.wide.max(l.wide);
            whole.down += 0.3 * size + l.up + l.down;
        }
        if keeps {
            let mut y = 0.0;
            for (n, l) in lines.iter().enumerate() {
                let to = starts.get(n + 1).copied().unwrap_or(bits.len());
                let mut x = 0.0;
                if n > 0 {
                    y += lines[n - 1].down + 0.3 * size + l.up;
                    let sum: f32 = out[starts[n]..to].iter().map(|o| o.1).sum();
                    x = l.wide - sum;
                }
                for (i, (k, b, apart)) in bits[starts[n]..to].iter().enumerate() {
                    self.formula_put(*k, *b, x + apart[0], y);
                    x += out[starts[n] + i].1;
                }
            }
        }
        (whole, out)
    }
    /// How wide the parts of a row are that no line ends within.
    fn parts_of(&self, id: Id, all: &[(Id, f32, f32)]) -> Vec<f32> {
        let mut out = vec![0.0];
        let first = self.sum_kids(id).first().copied();
        for (k, wide, before) in all {
            if *before > 0.0 && wide > before && Some(*k) != first {
                out.push(0.0);
            }
            if let Some(l) = out.last_mut() {
                *l += wide;
            }
        }
        out
    }
    /// The row that may be parted: within a formula there is often only one more
    /// row, with the borders and the padding of those around it.
    fn long_row(&mut self, id: Id) -> (Id, f32) {
        let (mut at, mut edge) = (id, 0.0);
        for _ in 0..16 {
            let kids = self.sum_kids(at);
            let [k] = kids[..] else { break };
            let is_row = self.sum_of(k).is_some_and(|s| s.part == Part::Row);
            if !is_row || !self.node(k).look.size[0].is_auto() {
                break;
            }
            let e = self.edges(k, None);
            edge += e.inner_along(0) + e.margin_along(0);
            at = k;
        }
        (at, edge)
    }
    /// The formula as a whole. One that is too long goes on in the next line,
    /// and one that cannot is made smaller.
    fn formula_whole(&mut self, id: Id, room: f32) -> Bit {
        self.at_full_size(id);
        let mut by = 1.0;
        for _ in 0..4 {
            let bit = self.whole_in(id, room);
            if bit.wide <= room + 0.5 || by <= SMALLEST || room <= 0.0 {
                return bit;
            }
            // Lines in whole dots do not shrink with the rest.
            by = (by * room / bit.wide * 0.995).max(SMALLEST);
            self.formula_shrink(id, by);
        }
        self.whole_in(id, room)
    }
    fn whole_in(&mut self, id: Id, room: f32) -> Bit {
        let (row, edge) = self.long_row(id);
        let limit = match self.set_row(row, f32::INFINITY, false).0.wide + edge > room + 0.5 {
            true => (room - edge).max(1.0),
            false => f32::INFINITY,
        };
        if row == id {
            return self.set_row(id, limit, true).0;
        }
        // Those between only stand around it. They are laid out with the lines
        // that are made here.
        let mut at = row;
        while at != id {
            if let Some(f) = self.formula_mut(at) {
                let limit = limit.is_finite().then_some(Want::Long(limit));
                if std::mem::replace(&mut f.want, limit) != limit {
                    self.node_mut(at).forget();
                }
            }
            at = self.node(at).parent;
        }
        self.set_row(id, f32::INFINITY, true).0
    }
    /// All boxes in a formula, the outermost first.
    fn all_in(&self, id: Id) -> Vec<Id> {
        let mut all = vec![id];
        let mut i = 0;
        while i < all.len() {
            all.extend(self.node(all[i]).kids.iter());
            i += 1;
        }
        all
    }
    fn at_full_size(&mut self, id: Id) {
        if self.formula_by(id) != 1.0 {
            self.formula_shrink(id, 1.0);
        }
    }
    /// Draws a formula at a share of its size.
    fn formula_shrink(&mut self, id: Id, by: f32) {
        let mut met: Vec<(Rc<Look>, Rc<Look>)> = Vec::new();
        for k in self.all_in(id) {
            let n = self.node(k);
            let kept = n.rare.as_ref().and_then(|r| r.full.clone());
            let full = kept.unwrap_or_else(|| n.look.clone());
            let small = match met.iter().find(|m| Rc::ptr_eq(&m.0, &full)) {
                _ if by == 1.0 => full.clone(),
                Some(m) => m.1.clone(),
                None => {
                    let small = smaller(&full, by);
                    met.push((full.clone(), small.clone()));
                    small
                }
            };
            self.drop_pieces(k);
            let n = self.node_mut(k);
            n.look = small;
            n.done = None;
            n.wide = [None; 2];
            let r = n.rare();
            r.asked.clear();
            r.full = (by != 1.0).then_some(full);
            if let Some(f) = &mut r.formula {
                f.by = by;
            }
        }
    }

    // ---- The others ----

    fn formula_part(&mut self, id: Id, sum: &Sum, keeps: bool) -> Bit {
        let size = self.formula_size(id);
        let by = self.formula_by(id);
        let kids = self.sum_kids(id);
        match &sum.part {
            Part::Whole | Part::Row | Part::Letters => self.formula_row(id, keeps),
            Part::Sign(_) => self.formula_sign(id, keeps),
            Part::Room([wide, up, down]) => Bit {
                wide: (wide * by).max(0.0),
                up: up * by,
                down: down * by,
            },
            Part::Fraction(line) => match kids[..] {
                [n, d] => self.formula_fraction(id, [n, d], line.map(|l| l * by), sum, keeps),
                _ => self.formula_row(id, keeps),
            },
            Part::Root(false) => self.formula_root(id, None, sum, keeps),
            Part::Root(true) => match kids[..] {
                [_, n] => self.formula_root(id, Some(n), sum, keeps),
                _ => self.formula_root(id, None, sum, keeps),
            },
            Part::Scripts(has) => {
                let mut rest = kids.iter().skip(1).copied();
                let pair = [has[0], has[1]].map(|h| if h { rest.next() } else { None });
                match kids.first() {
                    Some(&base) => self.formula_beside(id, base, &[pair], &[], sum, keeps),
                    None => Bit::default(),
                }
            }
            Part::Many(front) => {
                let Some(&base) = kids.first() else {
                    return Bit::default();
                };
                let front = front.map_or(kids.len(), usize::from).clamp(1, kids.len());
                let behind = (front + 1).min(kids.len());
                // An empty place is an element too, so that they go in pairs.
                let pairs = |all: &[Id]| -> Vec<[Option<Id>; 2]> {
                    let pair = |p: &[Id]| [p.first().copied(), p.get(1).copied()];
                    all.chunks(2).map(pair).collect()
                };
                let (after, before) = (pairs(&kids[1..front]), pairs(&kids[behind..]));
                self.formula_beside(id, base, &after, &before, sum, keeps)
            }
            Part::Limits(has, marks) => {
                let Some(&base) = kids.first() else {
                    return Bit::default();
                };
                let mut rest = kids.iter().skip(1).copied();
                let pair = has.map(|h| if h { rest.next() } else { None });
                let moves = self
                    .formula_core(base)
                    .is_some_and(|c| c.1.moves && !c.2.open);
                match moves {
                    true => self.formula_beside(id, base, &[pair], &[], sum, keeps),
                    false => self.formula_stacked(id, base, pair, *marks, keeps),
                }
            }
            Part::Padded(told, at) => {
                let mut b = self.formula_row(id, keeps);
                let [x, y] = at.map(|x| x * by);
                if keeps && (x != 0.0 || y != 0.0) {
                    for k in kids {
                        let p = &mut self.node_mut(k).place;
                        p.at = [p.at[0] + x, p.at[1] - y];
                    }
                }
                let told = told.map(|t| t.map(|t| (t * by).max(0.0)));
                b.wide = told[0].unwrap_or(b.wide);
                b.up = told[1].unwrap_or(b.up);
                b.down = told[2].unwrap_or(b.down);
                b
            }
            Part::Framed([top, right, bottom, left, through]) => {
                let mut b = self.formula_row(id, keeps);
                let line = self.formula_line(size);
                let room = |has: bool| if has { 0.2 * size + line } else { 0.0 };
                if keeps && *left {
                    for k in kids {
                        self.node_mut(k).place.at[0] += room(true);
                    }
                }
                b.wide += room(*left) + room(*right);
                b.up += room(*top);
                b.down += room(*bottom);
                let high = b.up + b.down;
                let bars = [
                    (*top, [0.0, -b.up, b.wide, line]),
                    (*right, [b.wide - line, -b.up, line, high]),
                    (*bottom, [0.0, b.down - line, b.wide, line]),
                    (*left, [0.0, -b.up, line, high]),
                    (*through, [0.0, -MIDDLE * size, b.wide, line]),
                ];
                self.formula_draw(id, keeps, bars.iter().filter(|b| b.0).map(|b| b.1), None);
                b
            }
        }
    }
    fn formula_draw(
        &mut self,
        id: Id,
        keeps: bool,
        bars: impl Iterator<Item = [f32; 4]>,
        sign: Option<Drawing>,
    ) {
        if let Some(f) = self.formula_mut(id).filter(|_| keeps) {
            f.drawn.bars.extend(bars);
            f.drawn.sign = sign;
        }
    }
    /// A row within others, which has been told how long its lines may be if it
    /// is all there is in the formula.
    fn formula_row(&mut self, id: Id, keeps: bool) -> Bit {
        let limit = match self.formula(id).and_then(|f| f.want) {
            Some(Want::Long(x)) => x,
            _ => f32::INFINITY,
        };
        self.set_row(id, limit, keeps).0
    }
    fn formula_sign(&mut self, id: Id, keeps: bool) -> Bit {
        let mid = MIDDLE * self.formula_size(id);
        let grown = self.formula(id).and_then(|f| self.grown_sign(id, f));
        let Some((letter, upright, size, g)) = grown else {
            return Bit::default();
        };
        let up = if upright { g.high / 2.0 + mid } else { g.up };
        let sign = Drawing {
            letter,
            upright,
            size,
            at: [0.0, -up],
        };
        self.formula_draw(id, keeps, std::iter::empty(), Some(sign));
        Bit {
            wide: g.wide,
            up,
            down: g.high - up,
        }
    }
    fn formula_fraction(
        &mut self,
        id: Id,
        [n, d]: [Id; 2],
        line: Option<f32>,
        sum: &Sum,
        keeps: bool,
    ) -> Bit {
        let size = self.formula_size(id);
        let line = match line {
            Some(l) if l <= 0.0 => 0.0,
            Some(l) => self.formula_dots(l),
            None => self.formula_line(size),
        };
        let (above, below) = (self.formula_bit(n), self.formula_bit(d));
        let mid = MIDDLE * size;
        let has_line = line > 0.0;
        let up = match (sum.open, has_line) {
            (true, _) => 0.677,
            (_, true) => 0.394,
            _ => 0.444,
        };
        let down = if sum.open { 0.686 } else { 0.345 };
        let (mut up, mut down) = (up * size, down * size);
        let thin = LINE * size;
        if has_line {
            let gap = if sum.open { 2.0 * thin } else { thin };
            up = up.max(mid + line / 2.0 + gap + above.down);
            down = down.max(below.up + gap + line / 2.0 - mid);
        } else {
            let gap = if sum.open { 7.0 * thin } else { 3.0 * thin };
            let less = gap - (up - above.down - (below.up - down));
            if less > 0.0 {
                (up, down) = (up + less / 2.0, down + less / 2.0);
            }
        }
        let wide = above.wide.max(below.wide);
        if keeps {
            self.formula_put(n, above, (wide - above.wide) / 2.0, -up);
            self.formula_put(d, below, (wide - below.wide) / 2.0, down);
            let bar = [0.0, -mid - line / 2.0, wide, line];
            self.formula_draw(id, keeps, has_line.then_some(bar).into_iter(), None);
        }
        Bit {
            wide,
            up: up + above.up,
            down: down + below.down,
        }
    }
    fn formula_root(&mut self, id: Id, index: Option<Id>, sum: &Sum, keeps: bool) -> Bit {
        let size = self.formula_size(id);
        let font = self.node(id).look.font.clone();
        let base = match index {
            Some(_) => self.sum_kids(id).first().copied(),
            None => None,
        };
        let inner = match base {
            Some(b) => self.formula_bit(b),
            None => self.set_row(id, f32::INFINITY, keeps).0,
        };
        let line = self.formula_line(size);
        let gap = match sum.open {
            true => line + self.x_height(id) / 4.0,
            false => line * 1.25,
        };
        // Boxes of letters are higher than most letters are.
        let gap = (gap - 0.08 * size).max(line);
        let high = inner.up + inner.down + gap + line;
        let g = self.fonts.grown(&font, '\u{221a}', true, high);
        let g = g.unwrap_or(Grown {
            wide: 0.6 * size,
            high,
            ..Grown::default()
        });
        let more = ((g.high - high) / 2.0).max(0.0);
        let top = inner.up + gap + more + line;
        let mut x = 0.0;
        let mut up = top;
        if let Some(n) = index {
            let b = self.formula_bit(n);
            let rise = 0.6 * g.high - (g.high - top) + b.down * 0.4;
            x = (b.wide - 0.45 * size).max(0.0);
            up = up.max(rise + b.up);
            if keeps {
                self.formula_put(n, b, (0.45 * size - b.wide).max(0.0), -rise);
            }
        }
        let from = x + g.wide;
        if keeps {
            match base {
                Some(b) => self.formula_put(b, inner, from, 0.0),
                None => {
                    for k in self.sum_kids(id) {
                        self.node_mut(k).place.at[0] += from;
                    }
                }
            }
            let sign = Drawing {
                letter: '\u{221a}',
                upright: true,
                size: high,
                at: [x, -top],
            };
            let bar = [from - 0.02 * size, -top, inner.wide + 0.02 * size, line];
            self.formula_draw(id, keeps, std::iter::once(bar), Some(sign));
        }
        Bit {
            wide: from + inner.wide,
            up: up + line,
            down: inner.down.max(g.high - top),
        }
    }
    /// Things raised and lowered after another one, and in front of it.
    fn formula_beside(
        &mut self,
        id: Id,
        base: Id,
        after: &[[Option<Id>; 2]],
        before: &[[Option<Id>; 2]],
        sum: &Sum,
        keeps: bool,
    ) -> Bit {
        let size = self.formula_size(id);
        let b = self.formula_bit(base);
        let is_letter = self.sum_of(base).is_some_and(|s| match s.part {
            Part::Letters => true,
            Part::Sign(_) => !self.is_formula(base),
            _ => false,
        });
        let (mut low, mut high) = (Bit::default(), Bit::default());
        let mut has = [false; 2];
        let all: Vec<_> = after.iter().chain(before).collect();
        for pair in &all {
            for (i, (&k, to)) in pair.iter().zip([&mut low, &mut high]).enumerate() {
                let Some(k) = k else { continue };
                let one = self.formula_bit(k);
                (to.up, to.down) = (to.up.max(one.up), to.down.max(one.down));
                has[i] = true;
            }
        }
        let x = self.x_height(id);
        let thin = LINE * size;
        let (mut up, mut down) = match is_letter {
            true => (0.0, 0.0),
            false => (b.up - 0.27 * size, b.down + 0.035 * size),
        };
        let raise = match (sum.cramped, sum.open) {
            (true, _) => 0.289,
            (_, true) => 0.413,
            _ => 0.363,
        };
        up = up.max(raise * size).max(high.down + x / 4.0 - 0.05 * size);
        down = match has[1] {
            true => down.max(0.247 * size),
            false => down.max(0.15 * size).max(low.up - 0.8 * x - 0.1 * size),
        };
        if has == [true; 2] {
            // Boxes of letters are higher than most letters are.
            let less = 4.0 * thin - (up - high.down - (low.up - down)) - 0.25 * size;
            if less > 0.0 {
                down += less;
                let more = (0.8 * x - (up - high.down)).clamp(0.0, less);
                (up, down) = (up + more, down - more);
            }
        }
        // What is above a sign that leans begins further to the right.
        let lean = self
            .formula_core(base)
            .map_or(0.0, |c| self.formula_lean(c.0));
        let mut at = 0.0;
        for pair in before {
            let bits = pair.map(|k| k.map_or(Bit::default(), |k| self.formula_bit(k)));
            let wide = bits[0].wide.max(bits[1].wide);
            for (i, k) in pair.iter().enumerate() {
                if let (Some(k), true) = (k, keeps) {
                    let y = if i == 0 { down } else { -up };
                    self.formula_put(*k, bits[i], at + wide - bits[i].wide, y);
                }
            }
            at += wide;
        }
        if keeps {
            self.formula_put(base, b, at, 0.0);
        }
        at += b.wide;
        let mut wide = at;
        for pair in after {
            let bits = pair.map(|k| k.map_or(Bit::default(), |k| self.formula_bit(k)));
            for (i, k) in pair.iter().enumerate() {
                let Some(k) = k else { continue };
                let lean = if i == 0 { 0.0 } else { lean };
                if keeps {
                    let y = if i == 0 { down } else { -up };
                    self.formula_put(*k, bits[i], at + lean, y);
                }
                wide = wide.max(at + lean + bits[i].wide);
            }
            at = wide;
        }
        if !all.is_empty() {
            wide += 0.05 * size;
        }
        Bit {
            wide,
            up: if has[1] { b.up.max(up + high.up) } else { b.up },
            down: match has[0] {
                true => b.down.max(down + low.down),
                false => b.down,
            },
        }
    }
    /// How far the upper end of a large sign stands to the right of its box.
    fn formula_lean(&self, sign: Id) -> f32 {
        let grown = self.formula(sign).and_then(|f| self.grown_sign(sign, f));
        grown.map_or(0.0, |g| g.3.lean)
    }
    /// Things above and below another one.
    fn formula_stacked(
        &mut self,
        id: Id,
        base: Id,
        pair: [Option<Id>; 2],
        marks: [bool; 2],
        keeps: bool,
    ) -> Bit {
        let size = self.formula_size(id);
        let flat = |flow: &Flow, k: Id| flow.formula_core(k).filter(|c| c.1.grows && c.1.is_flat());
        // An arrow is as long as what is written on it, and a brace as long as
        // what it is over.
        let mut b = self.formula_bit(base);
        if let Some((sign, s, _)) = flat(self, base) {
            let on: Vec<Id> = pair.into_iter().flatten().collect();
            let wide = on
                .iter()
                .map(|&k| self.formula_bit(k).wide)
                .fold(0.0, f32::max);
            let long = (wide + 0.6 * size).max(s.bounds[0]).min(s.bounds[1]);
            self.formula_want(base, sign, (long > size).then_some(Want::Long(long)));
            b = self.formula_bit(base);
        }
        let is_short = b.wide < 0.8 * size;
        for (k, mark) in pair.into_iter().zip(marks) {
            let Some(k) = k else { continue };
            // An arrow over one letter is a small one, which there is.
            let is_arrow = |c: &(Id, Sign, Rc<Sum>)| mark && is_short && c.1.letter == '\u{2192}';
            let arrow = self.formula_core(k).filter(is_arrow);
            if let Some((sign, ..)) = arrow {
                self.formula_want(k, sign, Some(Want::Long(b.wide)));
            } else if let Some((sign, s, _)) = flat(self, k) {
                let own = self.fonts.width(&self.node(base).look.font.clone(), "n");
                let long = b.wide.max(s.bounds[0]).min(s.bounds[1]);
                let is_mark = !matches!(s.letter, '\u{23dc}'..='\u{23e1}');
                let want = (!is_mark || long > own * 1.4).then_some(Want::Long(long));
                self.formula_want(k, sign, want);
            }
        }
        let bits = pair.map(|k| k.map(|k| self.formula_bit(k)));
        let wide = bits.iter().flatten().map(|b| b.wide).fold(b.wide, f32::max);
        let lean = self
            .formula_core(base)
            .map_or(0.0, |c| self.formula_lean(c.0))
            / 2.0;
        let mut whole = Bit { wide, ..b };
        if keeps {
            self.formula_put(base, b, (wide - b.wide) / 2.0, 0.0);
        }
        if let (Some(k), Some(o)) = (pair[1], bits[1]) {
            let grown = self.formula_core(k).is_some_and(|c| self.is_formula(c.0));
            let y = match (marks[1], grown) {
                // A mark stands as high above a letter as above a small one.
                (true, false) => {
                    let [top, _] = self.formula_ink(base, b);
                    let [_, bottom] = self.formula_ink(k, o);
                    top + 0.1 * size - bottom
                }
                (true, true) => self.formula_ink(base, b)[0] + 0.08 * size + o.down,
                _ => b.up + 0.06 * size + o.down,
            };
            whole.up = whole.up.max(y + o.up);
            if keeps {
                self.formula_put(k, o, (wide - o.wide) / 2.0 + lean, -y);
            }
        }
        if let (Some(k), Some(u)) = (pair[0], bits[0]) {
            let y = b.down + 0.06 * size + u.up;
            whole.down = whole.down.max(y + u.down);
            if keeps {
                self.formula_put(k, u, (wide - u.wide) / 2.0 - lean, y);
            }
        }
        whole
    }
    /// How far the letters of a box go up, and where they end below, both from
    /// the line upwards, for one that has nothing but letters.
    fn formula_ink(&self, id: Id, b: Bit) -> [f32; 2] {
        let is_plain = self.sum_of(id).is_some_and(|s| match s.part {
            Part::Letters | Part::Sign(_) => !self.is_formula(id),
            _ => false,
        });
        let mut texts = self.node(id).kids.iter().map(|&k| self.node(k));
        let ink = texts
            .next()
            .filter(|_| is_plain)
            .and_then(|n| match &n.kind {
                Kind::Text(t) => self.fonts.ink(&n.look.font, t.trim()),
                _ => None,
            });
        ink.unwrap_or([b.up, -b.down])
    }
}
impl Default for Sum {
    fn default() -> Sum {
        Sum {
            part: Part::Row,
            open: false,
            cramped: false,
        }
    }
}
/// The same look with all of its lengths at a share of what they are.
fn smaller(look: &Look, by: f32) -> Rc<Look> {
    let mut s = look.style.clone();
    let len = |l: Len| match l {
        Len::Px(x) => Len::Px(x * by),
        l => l,
    };
    s.font = Rc::new(Font {
        size: s.font.size * by,
        ..(*s.font).clone()
    });
    s.line_height = s.line_height.map(|h| h * by);
    s.padding = s.padding.map(len);
    s.margin = s.margin.map(len);
    s.size = s.size.map(len);
    s.min = s.min.map(len);
    s.max = s.max.map(len);
    s.spacing = s.spacing.map(|x| x * by);
    Look::new(s)
}
