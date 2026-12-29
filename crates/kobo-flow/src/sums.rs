//! Formulas: fractions, roots, signs that grow, letters above and below others.
//!
//! Each element of a formula is a box like others, with borders and margins of
//! its own. What is different is how the boxes in it stand to each other, and
//! that is here. How far apart that is, the font says; see [`Shares`].

mod shares;

use crate::block::Run;
use crate::style::{Look, TextAlign};
use crate::text::{self, Grown};
use crate::{Ask, Flow, Font, Got, Id, Kind, Len, Room};
pub use shares::Shares;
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
    /// What is in one cell of a table, which is a formula to itself.
    Cell,
    /// Letters or numbers.
    Letters,
    /// Words between the parts of a formula, which count as room there.
    Words,
    Sign(Sign),
    /// Nothing but room: how wide, above the line and below it.
    Room([f32; 3]),
    /// With a line so thick, if that is said.
    Fraction(Option<Far>),
    /// With a number on the root.
    Root(bool),
    /// Lower and upper, as far as there are any.
    Scripts([bool; 2]),
    /// Below and above, and which of them is a mark that belongs to the letter.
    Limits([bool; 2], [bool; 2]),
    /// Pairs of lower and upper after the first, and after the mark those in
    /// front of it.
    Many,
    /// That mark. It shows nothing.
    Mark,
    /// Told width, height above and below the line, and where its content is
    /// from there.
    Padded([Option<f32>; 3], [f32; 2]),
    /// Lines around it: top, right, bottom, left, and through it.
    Framed([bool; 5]),
}
/// A length, or a share of what it would be if nothing was said.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Far {
    Px(f32),
    Share(f32),
}
impl Far {
    fn px(self, by: f32, usual: f32) -> f32 {
        match self {
            Far::Px(x) => x * by,
            Far::Share(x) => x * usual,
        }
    }
}
/// Those below and above the first of a few, if there are as many as there are
/// to be.
fn pair_of(kids: &[Id], has: [bool; 2]) -> Option<[Option<Id>; 2]> {
    let mut rest = kids.iter().skip(1).copied();
    let pair = has.map(|h| if h { rest.next() } else { None });
    let is_whole = pair.iter().zip(has).all(|(k, h)| k.is_some() == h);
    (is_whole && rest.next().is_none()).then_some(pair)
}
#[derive(Clone, PartialEq, Debug)]
pub struct Sign {
    pub letter: char,
    /// Room before and after it.
    pub apart: [f32; 2],
    pub grows: bool,
    /// It grows along the line and not across it.
    pub flat: bool,
    /// It grows as much above the middle of the line as below.
    pub even: bool,
    /// It is larger where there is room.
    pub large: bool,
    /// What is above and below it goes beside it where there is no room.
    pub moves: bool,
    /// How large it is at least, and at most.
    pub bounds: [Far; 2],
}
impl Sign {
    /// How long it is to be over something so long.
    fn long(&self, wide: f32) -> f32 {
        // By itself it is as long as the letter, which none of them falls below.
        let px = |bound: Far, usual: f32| match bound {
            Far::Px(x) => x,
            Far::Share(_) => usual,
        };
        let [least, most] = self.bounds;
        wide.max(px(least, 0.0)).min(px(most, f32::MAX))
    }
}
/// How large a sign is to be: so far above the line and below it, or so long.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Want {
    High([f32; 2]),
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
    /// The line it stands on goes from right to left.
    pub back: bool,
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

/// No formula is made smaller than this to fit into its room.
const SMALLEST: f32 = 0.5;
/// Nobody looks further than this for the sign that a part is about.
const DEEP: u32 = 16;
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
    /// Whether a formula that is wider than its room goes on in the next line,
    /// and is made smaller where it cannot. Otherwise it goes over the edge like
    /// anything else that is too wide, which pages expect. Who turns pages and
    /// cannot scroll sideways reads the first better.
    pub fn set_fits_formulas(&mut self, fits: bool) {
        if std::mem::replace(&mut self.fits_formulas, fits) != fits {
            self.forget();
        }
    }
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
                Part::Letters | Part::Words => false,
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
        let look = &self.node(id).look;
        let (font, back) = (&look.font, look.mode.reversed);
        let of = |upright, size| {
            let g = self.fonts.grown(font, s.letter, upright, back, size)?;
            Some((s.letter, upright, size, g))
        };
        let grown = match f.want {
            Some(Want::High([up, down])) => of(true, up + down),
            Some(Want::Long(w)) => return of(false, w),
            None => None,
        };
        // As large as the next size that there is, or more than that.
        let large = self.is_large(f).then(|| of(true, -1.0)).flatten();
        let high = |g: &Option<(char, bool, f32, Grown)>| g.map_or(0.0, |g| g.3.high);
        match high(&large) > high(&grown) {
            true => large,
            false => grown,
        }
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
        if sum.part != Part::Whole || !self.fits_formulas {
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
            // What stands above something else stays in the middle.
            _ if matches!(sum.part, Part::Fraction(_) | Part::Limits(..)) => free / 2.0,
            TextAlign::Center | TextAlign::Around | TextAlign::Between => (free / 2.0).max(0.0),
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
        // Boxes are told from the end where the line begins there, and what is
        // drawn is always told from the left.
        let sign = self.formula(id).and_then(|f| f.drawn.sign.as_ref());
        let sign_wide = match (sign, run.mode.reversed) {
            (Some(s), true) => {
                let font = &self.node(id).look.font;
                let g = self.fonts.grown(font, s.letter, s.upright, s.back, s.size);
                g.map_or(0.0, |g| g.wide)
            }
            _ => 0.0,
        };
        let from = |x: f32, wide: f32| match run.mode.reversed {
            true => run.line - x - by - wide,
            false => x + by,
        };
        if let Some(f) = self.formula_mut(id) {
            for b in &mut f.drawn.bars {
                (b[0], b[1]) = (from(b[0], b[2]), b[1] + bit.up);
            }
            if let Some(s) = &mut f.drawn.sign {
                s.at = [from(s.at[0], sign_wide), s.at[1] + bit.up];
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
    /// How far things are from each other here.
    fn shares(&self, id: Id) -> Shares {
        let font = &self.node(id).look.font;
        let usual = || Shares::usual(self.x_height(id) / font.size.max(1.0));
        self.fonts.formula(font).unwrap_or_else(usual)
    }
    /// The middle of the line that a box stands on, above that.
    fn formula_middle(&self, id: Id) -> f32 {
        self.shares(id).middle * self.formula_size(id)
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
                size[1] / 2.0 + self.formula_middle(up)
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
        let is_reversed = self.node(self.node(id).parent).look.mode.reversed;
        let before = e.margin[if is_reversed { 1 } else { 3 }];
        let p = &mut self.node_mut(id).place;
        (p.margin, p.moved) = (e.margin, moved);
        p.at = [x + before, down - bit.up + e.margin[0]];
    }
    /// The sign that a part of a row is about, if it is one: the sign itself, or
    /// what has something above it or beside it.
    fn formula_core(&self, id: Id) -> Option<(Id, Sign, Rc<Sum>)> {
        let mut at = id;
        for _ in 0..DEEP {
            let sum = self.sum_of(at)?;
            match &sum.part {
                Part::Sign(s) => return Some((at, s.clone(), sum.clone())),
                Part::Row | Part::Padded(..) | Part::Framed(_) => {
                    let kids = self.sum_kids(at).into_iter();
                    let mut rest = kids.filter(|&k| !self.is_formula_room(k, DEEP));
                    at = rest.next()?;
                    if rest.next().is_some() {
                        return None;
                    }
                }
                Part::Fraction(_) | Part::Scripts(_) | Part::Limits(..) | Part::Many => {
                    at = *self.sum_kids(at).first()?;
                }
                _ => return None,
            }
        }
        None
    }
    /// Whether there is nothing but room and words in a part of a formula, which
    /// a sign beside it does not belong to.
    fn is_formula_room(&self, id: Id, depth: u32) -> bool {
        self.sum_of(id).is_some_and(|s| match s.part {
            Part::Room(_) | Part::Words => true,
            Part::Row | Part::Padded(..) | Part::Framed(_) => {
                let kids = self.sum_kids(id);
                depth > 0 && kids.iter().all(|&k| self.is_formula_room(k, depth - 1))
            }
            _ => false,
        })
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
        // What is about one sign is laid out by the row that it is in: that has
        // the room around the sign, and tells how high it is.
        let is_core = {
            let is_part =
                |s: Rc<Sum>| matches!(s.part, Part::Row | Part::Padded(..) | Part::Framed(_));
            self.sum_of(id).is_some_and(is_part) && self.formula_core(id).is_some()
        };
        if !is_core {
            self.grow_signs(&kids, &cores, by);
        }
        let mut out = Vec::with_capacity(kids.len());
        let mut bits = Vec::with_capacity(kids.len());
        for (&k, core) in kids.iter().zip(&cores) {
            let own = core.as_ref().filter(|_| !is_core);
            let apart = own.map_or([0.0; 2], |c| c.1.apart.map(|x| x * by));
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
    /// Makes the signs of a row as high as what is beside them.
    fn grow_signs(&mut self, kids: &[Id], cores: &[Option<(Id, Sign, Rc<Sum>)>], by: f32) {
        let grows =
            |c: &Option<(Id, Sign, Rc<Sum>)>| c.as_ref().is_some_and(|c| c.1.grows && !c.1.flat);
        if !cores.iter().any(grows) {
            return;
        }
        // Lines of other fonts are higher than what is written on them.
        let high = |flow: &mut Flow, k: Id| {
            let b = flow.formula_bit(k);
            match flow.shares(k).is_usual {
                true => [b.up, b.down],
                false => {
                    let [top, bottom] = flow.formula_ink(k, b);
                    [top, -bottom]
                }
            }
        };
        let (mut up, mut down, mut any) = (0.0f32, 0.0f32, false);
        for (&k, _) in kids.iter().zip(cores).filter(|x| !grows(x.1)) {
            let b = high(self, k);
            (up, down, any) = (up.max(b[0]), down.max(b[1]), true);
        }
        let all = || kids.iter().zip(cores).filter(|x| grows(x.1));
        if !any {
            // The highest of them says it.
            for (&k, core) in all() {
                if let Some((sign, ..)) = core {
                    self.formula_want(k, *sign, None);
                }
                let b = high(self, k);
                (up, down) = (up.max(b[0]), down.max(b[1]));
            }
        }
        for (&k, core) in all() {
            let Some((sign, s, _)) = core else { continue };
            let want = self.sign_height(*sign, s, [up, down], by);
            self.formula_want(k, *sign, want);
        }
    }
    /// How far a sign is to go above the line and below it that stands beside
    /// something that goes so far.
    fn sign_height(
        &mut self,
        id: Id,
        s: &Sign,
        [mut up, mut down]: [f32; 2],
        by: f32,
    ) -> Option<Want> {
        let shares = self.shares(id);
        let size = self.formula_size(id);
        let mid = shares.middle * size;
        if s.even {
            let half = (up - mid).max(down + mid);
            (up, down) = (half + mid, half - mid);
        }
        let own = match shares.is_usual {
            true => size,
            false => {
                let ink = self
                    .fonts
                    .ink(&self.node(id).look.font, s.letter.encode_utf8(&mut [0; 4]));
                ink.map_or(size, |[top, bottom]| top - bottom)
            }
        };
        let least = s.bounds[0].px(by, own).max(0.0);
        let most = s.bounds[1].px(by, own).max(least);
        let whole = up + down;
        if whole <= 0.0 {
            (up, down) = (least / 2.0 + mid, least / 2.0 - mid);
        } else {
            // A little less than what it is around looks as high.
            let near = match shares.is_usual {
                true => (whole * 0.901).max(whole - 0.5 * size),
                false => whole,
            };
            let to = near.min(most).max(least);
            if to == near {
                let from = (up - down) / 2.0;
                (up, down) = (to / 2.0 + from, to / 2.0 - from);
            } else {
                // One that has to be larger or smaller than what is beside it
                // keeps its share above the middle of the line.
                up = (up - mid).max(0.0) * to / whole + mid;
                down = to - up;
            }
        }
        let is_enough = shares.is_usual && up + down <= size * 1.02;
        (!is_enough).then_some(Want::High([up, down]))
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
            // What is about one sign gets its size and its room from outside.
            let is_core = self.formula_core(k).is_some();
            let look = &self.node(k).look;
            let is_free = [look.size[0], look.min[0], look.max[0]]
                .iter()
                .all(|l| l.is_auto());
            if !is_row || is_core || !is_free {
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
        if !self.fits_formulas {
            return self.set_row(id, f32::INFINITY, true).0;
        }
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
            Part::Whole | Part::Row | Part::Cell | Part::Letters | Part::Words | Part::Mark => {
                self.formula_row(id, keeps)
            }
            Part::Sign(_) => self.formula_sign(id, keeps),
            Part::Room([wide, up, down]) => Bit {
                wide: (wide * by).max(0.0),
                up: up * by,
                down: down * by,
            },
            Part::Fraction(line) => match kids[..] {
                [n, d] => self.formula_fraction(id, [n, d], *line, sum, keeps),
                _ => self.formula_row(id, keeps),
            },
            Part::Root(false) => self.formula_root(id, None, sum, keeps),
            Part::Root(true) => match kids[..] {
                [_, n] => self.formula_root(id, Some(n), sum, keeps),
                _ => self.formula_row(id, keeps),
            },
            Part::Scripts(has) => {
                let pair = pair_of(&kids, *has);
                match kids.first().zip(pair) {
                    Some((&base, pair)) => {
                        self.formula_beside(id, base, &[pair], &[], None, sum, keeps)
                    }
                    None => self.formula_row(id, keeps),
                }
            }
            Part::Many => {
                let is_mark = |k: &Id| self.sum_of(*k).is_some_and(|s| s.part == Part::Mark);
                let front = kids.iter().position(is_mark);
                let before = front.map_or(&[][..], |i| &kids[i + 1..]);
                let after = &kids[..front.unwrap_or(kids.len())];
                // An empty place is an element too, so that they go in pairs.
                let pairs = |all: &[Id]| -> Vec<[Option<Id>; 2]> {
                    all.chunks(2)
                        .map(|p| [p.first(), p.get(1)].map(|x| x.copied()))
                        .collect()
                };
                match after.split_first() {
                    Some((&base, after))
                        if after.len() % 2 == 0
                            && before.len() % 2 == 0
                            && !before.iter().any(is_mark) =>
                    {
                        let mark = front.map(|i| kids[i]);
                        self.formula_beside(
                            id,
                            base,
                            &pairs(after),
                            &pairs(before),
                            mark,
                            sum,
                            keeps,
                        )
                    }
                    _ => self.formula_row(id, keeps),
                }
            }
            Part::Limits(has, marks) => {
                let Some((&base, pair)) = kids.first().zip(pair_of(&kids, *has)) else {
                    return self.formula_row(id, keeps);
                };
                let moves = self.formula_core(base).is_some_and(|c| c.1.moves);
                match moves && !sum.open {
                    true => self.formula_beside(id, base, &[pair], &[], None, sum, keeps),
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
                let shares = self.shares(id);
                let line = self.formula_dots(shares.line * size);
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
                    (*through, [0.0, -shares.middle * size, b.wide, line]),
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
        let grown = self.formula(id).and_then(|f| self.grown_sign(id, f));
        let Some((letter, upright, size, g)) = grown else {
            return Bit::default();
        };
        let f = self.formula(id);
        let is_even = f.is_some_and(|f| matches!(&f.sum.part, Part::Sign(s) if s.even));
        let up = match f.and_then(|f| f.want) {
            Some(Want::High([up, down])) => (g.high + up - down) / 2.0,
            _ if upright && is_even => g.high / 2.0 + self.formula_middle(id),
            _ => g.up,
        };
        let back = self.node(id).look.mode.reversed;
        let sign = Drawing {
            letter,
            upright,
            back,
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
        line: Option<Far>,
        sum: &Sum,
        keeps: bool,
    ) -> Bit {
        let size = self.formula_size(id);
        let s = self.shares(id);
        let by = self.formula_by(id);
        let usual = s.line * size;
        let line = match line.map_or(usual, |l| l.px(by, usual)) {
            l if l <= 0.0 => 0.0,
            l => self.formula_dots(l),
        };
        let (above, below) = (self.formula_bit(n), self.formula_bit(d));
        let mid = s.middle * size;
        let has_line = line > 0.0;
        let [up, down, over, under] = match has_line {
            true => [s.over_up, s.under_down, s.over_gap, s.under_gap],
            false => [s.pile_up, s.pile_down, s.pile_gap, s.pile_gap],
        }
        .map(|x| x[usize::from(sum.open)] * size);
        let (mut up, mut down) = (up, down);
        if has_line {
            up = up.max(mid + line / 2.0 + over + above.down);
            down = down.max(below.up + under + line / 2.0 - mid);
        } else {
            let less = over - (up - above.down - (below.up - down));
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
        let s = self.shares(id);
        let line = self.formula_dots(s.root_line * size);
        let mut gap = s.root_gap[usize::from(sum.open)] * size;
        if s.is_usual {
            gap = gap.max(line);
        }
        let high = inner.up + inner.down + gap + line;
        let back = self.node(id).look.mode.reversed;
        let g = self.fonts.grown(&font, '\u{221a}', true, back, high);
        let g = g.unwrap_or(Grown {
            wide: 0.6 * size,
            high,
            ..Grown::default()
        });
        // Those that come along have few sizes, so what is too much of one is
        // parted between above and below.
        let more = match s.is_usual {
            true => ((g.high - high) / 2.0).max(0.0),
            false => 0.0,
        };
        let top = inner.up + gap + more + line;
        let mut x = 0.0;
        let mut up = top;
        if let Some(n) = index {
            let b = self.formula_bit(n);
            let own = if s.is_usual { b.down * 0.4 } else { b.down };
            let rise = s.root_raise * g.high - (g.high - top) + own;
            let before = (s.root_before * size).max(0.0);
            let after = (s.root_after * size).max(-b.wide);
            x = before + b.wide + after;
            up = up.max(rise + b.up);
            if keeps {
                // A narrow number stands in the bend of the sign.
                let bend = if s.is_usual {
                    -s.root_after * size - b.wide
                } else {
                    0.0
                };
                self.formula_put(n, b, before + bend.max(0.0), -rise);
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
                back,
                size: high,
                at: [x, -top],
            };
            let bar = [from - 0.02 * size, -top, inner.wide + 0.02 * size, line];
            self.formula_draw(id, keeps, std::iter::once(bar), Some(sign));
        }
        up = match s.is_usual {
            true => up + line,
            false => up.max(top + s.root_above * size),
        };
        Bit {
            wide: from + inner.wide,
            up,
            down: inner.down.max(g.high - top),
        }
    }
    /// Things raised and lowered after another one, and in front of it.
    #[allow(clippy::too_many_arguments)]
    fn formula_beside(
        &mut self,
        id: Id,
        base: Id,
        after: &[[Option<Id>; 2]],
        before: &[[Option<Id>; 2]],
        mark: Option<Id>,
        sum: &Sum,
        keeps: bool,
    ) -> Bit {
        let size = self.formula_size(id);
        let s = self.shares(id);
        let of = |share: f32| share * size;
        let b = self.formula_bit(base);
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
        // Beside a letter it counts what is seen of that, and where nothing else
        // is said, everything beside letters is on the same line.
        let (mut up, mut down) = match self.is_plain(base) && s.is_usual {
            true => (0.0, 0.0),
            false => {
                let [top, bottom] = self.formula_ink(base, b);
                (top - of(s.high_drop), -bottom + of(s.low_drop))
            }
        };
        let raise = match (sum.cramped, sum.open) {
            (true, _) => s.high[2],
            (_, true) => s.high[0],
            _ => s.high[1],
        };
        up = up.max(of(raise)).max(high.down + of(s.high_bottom));
        down = down.max(of(s.low[usize::from(has[1])]));
        if !(has[1] && s.is_usual) {
            down = down.max(low.up - of(s.low_top));
        }
        if has == [true; 2] {
            let mut scripts = all.iter().flat_map(|p| p.iter().flatten());
            let is_room = scripts.all(|&k| self.is_formula_room(k, 0));
            let apart = if is_room {
                s.apart.max(s.line)
            } else {
                s.apart
            };
            let less = of(apart) - (up - high.down - (low.up - down));
            if less > 0.0 {
                down += less;
                let more = (of(s.high_most) - (up - high.down)).clamp(0.0, less);
                (up, down) = (up + more, down - more);
            }
        }
        // What is above a sign that leans begins further to the right, and what
        // is below goes under its upper end where that counts as its width.
        let [lean, tuck] = match self.formula_core(base) {
            Some(c) => self.formula_lean(c.0),
            None => [0.0; 2],
        };
        let mut tuck = tuck.min(b.wide);
        let mut at = 0.0;
        for pair in before {
            at += of(s.after);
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
            if let Some(m) = mark {
                let b = self.formula_bit(m);
                self.formula_put(m, b, at, 0.0);
            }
        }
        at += b.wide;
        let mut wide = at;
        for pair in after {
            let bits = pair.map(|k| k.map_or(Bit::default(), |k| self.formula_bit(k)));
            for (i, k) in pair.iter().enumerate() {
                let Some(k) = k else { continue };
                let lean = if i == 0 { -tuck } else { lean };
                if keeps {
                    let y = if i == 0 { down } else { -up };
                    self.formula_put(*k, bits[i], at + lean, y);
                }
                wide = wide.max(at + lean + bits[i].wide);
            }
            wide += of(s.after);
            at = wide;
            // Pairs after the first one stand beside that, and not beside the
            // sign.
            tuck = 0.0;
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
    /// How far the upper end of a large sign stands to the right of its box, and
    /// how much of its box is there for that end alone.
    fn formula_lean(&self, sign: Id) -> [f32; 2] {
        let grown = self.formula(sign).and_then(|f| self.grown_sign(sign, f));
        grown.map_or([0.0; 2], |g| [g.3.lean, g.3.tuck])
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
        let shares = self.shares(id);
        if !shares.is_usual {
            return self.formula_piled(id, base, pair, marks, shares, keeps);
        }
        let flat = |flow: &Flow, k: Id| flow.formula_core(k).filter(|c| c.1.grows && c.1.flat);
        // An arrow is as long as what is written on it, and a brace as long as
        // what it is over.
        let mut b = self.formula_bit(base);
        if let Some((sign, s, _)) = flat(self, base) {
            let on: Vec<Id> = pair.into_iter().flatten().collect();
            let wide = on
                .iter()
                .map(|&k| self.formula_bit(k).wide)
                .fold(0.0, f32::max);
            let long = s.long(wide + 0.6 * size);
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
                let long = s.long(b.wide);
                let is_mark = !matches!(s.letter, '\u{23dc}'..='\u{23e1}');
                let want = (!is_mark || long > own * 1.4).then_some(Want::Long(long));
                self.formula_want(k, sign, want);
            }
        }
        let bits = pair.map(|k| k.map(|k| self.formula_bit(k)));
        let wide = bits.iter().flatten().map(|b| b.wide).fold(b.wide, f32::max);
        let lean = self
            .formula_core(base)
            .map_or(0.0, |c| self.formula_lean(c.0).into_iter().sum::<f32>())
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
    /// The same in a font that says itself how it is done.
    fn formula_piled(
        &mut self,
        id: Id,
        base: Id,
        pair: [Option<Id>; 2],
        marks: [bool; 2],
        s: Shares,
        keeps: bool,
    ) -> Bit {
        let size = self.formula_size(id);
        let of = |share: f32| share * size;
        // Signs that grow along the line are as long as what does not.
        let all: Vec<Id> = [Some(base), pair[0], pair[1]]
            .into_iter()
            .flatten()
            .collect();
        let flat = |flow: &Flow, k: Id| flow.formula_core(k).filter(|c| c.1.grows && c.1.flat);
        let cores: Vec<_> = all.iter().map(|&k| flat(self, k)).collect();
        if cores.iter().any(Option::is_some) {
            let any = cores.iter().any(Option::is_none);
            let mut wide = 0.0f32;
            for (&k, core) in all.iter().zip(&cores).filter(|x| !any || x.1.is_none()) {
                if let Some((sign, ..)) = core {
                    self.formula_want(k, *sign, None);
                }
                wide = wide.max(self.formula_bit(k).wide);
            }
            for (&k, core) in all.iter().zip(&cores) {
                if let Some((sign, s, _)) = core {
                    self.formula_want(k, *sign, Some(Want::Long(s.long(wide))));
                }
            }
        }
        let b = self.formula_bit(base);
        let bits = pair.map(|k| k.map(|k| self.formula_bit(k)));
        let core = self.formula_core(base);
        let lean = core
            .as_ref()
            .map_or(0.0, |c| self.formula_lean(c.0).into_iter().sum::<f32>())
            / 2.0;
        let is_arrow = cores[0].is_some();
        let is_large = core.is_some_and(|c| c.1.large);
        let wide = bits.iter().flatten().map(|b| b.wide).fold(b.wide, f32::max);
        let mut whole = Bit { wide, ..b };
        if keeps {
            self.formula_put(base, b, (wide - b.wide) / 2.0, 0.0);
        }
        if let (Some(k), Some(o)) = (pair[1], bits[1]) {
            let (y, more) = if is_arrow {
                let y = b.up + of(s.arrow_up).max(of(s.arrow_over) + o.down);
                (y, 0.0)
            } else if is_large {
                (b.up + of(s.limit_rise).max(of(s.limit_over) + o.down), 0.0)
            } else if marks[1] && self.is_plain(k) {
                // A mark of the font is where it belongs on a letter of some
                // height, and as much higher as this one is.
                let [top, _] = self.formula_ink(base, b);
                ((top - of(s.mark)).max(0.0), of(s.bar_above))
            } else if marks[1] {
                (b.up.max(of(s.mark)) + o.down, of(s.bar_above))
            } else {
                (b.up + of(s.bar_over) + o.down, of(s.bar_above))
            };
            whole.up = whole.up.max(y + o.up + more);
            if keeps {
                self.formula_put(k, o, (wide - o.wide) / 2.0 + lean, -y);
            }
        }
        if let (Some(k), Some(u)) = (pair[0], bits[0]) {
            let (y, more) = if is_arrow {
                let y = b.down + of(s.arrow_down).max(of(s.arrow_under) + u.up);
                (y, 0.0)
            } else if is_large {
                (b.down + of(s.limit_drop).max(of(s.limit_under) + u.up), 0.0)
            } else {
                let gap = if marks[0] { 0.0 } else { of(s.bar_under) };
                (b.down + gap + u.up, of(s.bar_below))
            };
            whole.down = whole.down.max(y + u.down + more);
            if keeps {
                self.formula_put(k, u, (wide - u.wide) / 2.0 - lean, y);
            }
        }
        whole
    }
    /// Whether there is nothing but letters of the usual size in a box.
    fn is_plain(&self, id: Id) -> bool {
        self.sum_of(id).is_some_and(|s| match s.part {
            Part::Letters | Part::Words | Part::Sign(_) => !self.is_formula(id),
            _ => false,
        })
    }
    /// How far the letters of a box go up, and where they end below, both from
    /// the line upwards, for one that has nothing but letters.
    fn formula_ink(&self, id: Id, b: Bit) -> [f32; 2] {
        let is_plain = self.is_plain(id);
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
