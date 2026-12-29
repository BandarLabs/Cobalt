//! What need not be painted: what nobody sees, as something else covers it, and
//! what is too much for one screen.
//!
//! Pages paint over most pixels a few times. One with ten thousand boxes that
//! let each other through would keep a reader waiting for minutes, and it is
//! hardly seen that some of them are not there. Only such things are left out.
//! Words, pictures and boxes that nothing is seen through are always painted.

use super::area::{Area, Space};
use super::bands::bounds;
use super::border::thick;
use super::outline::Round;
use super::{shadow, Blend, FINE, SOME};
use crate::scene::{Brush, Item, Layer, LineStyle, Shape};

/// So often the pixels of a screen may be painted over, all in all, before
/// things that others are seen through are left out.
pub const OVER: u64 = 80;
/// A small picture may well have more on it.
pub const LEAST: u64 = 20 << 20;

/// Whether other things are seen through all of an item. The shadow of a word
/// is such a thing, the word is not.
pub fn is_see_through(item: &Item) -> bool {
    match item {
        Item::Fill { brush, .. } => match brush {
            Brush::Solid(c) | Brush::Film(_, c) => c.0[3] < 255,
            Brush::Linear { stops, .. }
            | Brush::Radial { stops, .. }
            | Brush::Conic { stops, .. } => stops.iter().any(|s| s.1 .0[3] < 255),
        },
        Item::Border { widths, colors, .. } => {
            let mut sides = widths.iter().zip(colors);
            !sides.any(|(w, c)| *w > 0.0 && c.0[3] == 255)
        }
        Item::Shadow { .. } | Item::Glass { .. } | Item::Tiles { .. } => true,
        Item::Text(run) => run.blur > 0.0,
        Item::Lines(all) => all.is_shadow(),
        _ => false,
    }
}
/// Whether there is something in a layer, up to where it ends, that is painted
/// in any case. In one that is seen through itself only words and pictures are.
pub fn has_more<'i>(within: impl Iterator<Item = &'i Item>, is_clear: bool) -> bool {
    let mut open = 1;
    for item in within.take(SOME) {
        match item {
            Item::Push(_) => open += 1,
            Item::Pop if open == 1 => return false,
            Item::Pop => open -= 1,
            Item::Fill { .. } | Item::Border { .. } if is_clear => {}
            Item::Line { .. } | Item::Strokes(_) if is_clear => {}
            _ if is_see_through(item) => {}
            _ => return true,
        }
    }
    true
}

/// The parts of a screen that are hidden by what comes later, in squares.
#[derive(Clone)]
struct Gone {
    area: Area,
    words: usize,
    bits: Vec<u64>,
    is_any: bool,
    /// How many boxes that nothing is seen through reach into each square, if
    /// there may be too many.
    boxes: Vec<u8>,
}
/// Boxes behind so many others that nothing is seen through are not painted,
/// even if a corner of theirs should not be covered. There are 64 pixels in a
/// square, so these cover each other many times over.
const DEEP: u8 = 200;
/// How many pixels a square has along each side.
const EACH: i32 = 8;
impl Gone {
    fn new(area: Area, may_be_deep: bool) -> Self {
        let squares = |n: usize| n.div_ceil(EACH as usize);
        let words = squares(area.width()).div_ceil(64);
        let high = squares(area.height());
        Gone {
            area,
            words,
            bits: vec![0; words * high],
            is_any: false,
            boxes: match may_be_deep {
                true => vec![0; words * 64 * high],
                false => Vec::new(),
            },
        }
    }
    /// Another box is there.
    fn add(&mut self, a: &Area) {
        if self.boxes.is_empty() {
            return;
        }
        let [from, to, top, bottom] = self.squares(a, false);
        for y in top..bottom {
            let row = y * self.words * 64;
            let row = &mut self.boxes[row + from..row + to];
            row.iter_mut().for_each(|n| *n = n.saturating_add(1));
        }
    }
    /// Whether everywhere in an area it is either hidden or behind too many
    /// boxes for one more.
    fn is_deep(&self, a: &Area) -> bool {
        if self.boxes.is_empty() {
            return false;
        }
        let [from, to, top, bottom] = self.squares(a, false);
        (top..bottom).all(|y| {
            (from..to).all(|x| {
                let bit = (self.bits[y * self.words + x / 64] >> (x % 64)) & 1;
                bit == 1 || self.boxes[y * self.words * 64 + x] > DEEP
            })
        })
    }
    /// The squares an area touches or, if `whole`, those it covers: the first
    /// and the one after the last, across and down.
    fn squares(&self, a: &Area, whole: bool) -> [usize; 4] {
        let s = &self.area;
        let a = a.and(s).moved(-s.left, -s.top);
        if a.is_empty() {
            return [0; 4];
        }
        let (w, h) = (s.right - s.left, s.bottom - s.top);
        let first = |v: i32| {
            if whole {
                (v + EACH - 1) / EACH
            } else {
                v / EACH
            }
        };
        // The last square may reach beyond the screen.
        let last = |v: i32, end: i32| {
            if whole && v < end {
                v / EACH
            } else {
                (v + EACH - 1) / EACH
            }
        };
        let all = [
            first(a.left),
            last(a.right, w),
            first(a.top),
            last(a.bottom, h),
        ];
        all.map(|v| v as usize)
    }
    /// The squares from one to another that are in a word.
    fn mask(word: usize, from: usize, to: usize) -> u64 {
        let at = |n: usize| n.saturating_sub(word * 64).min(64);
        let below = |n: usize| if n == 64 { u64::MAX } else { (1 << n) - 1 };
        below(at(to)) & !below(at(from))
    }
    fn hide(&mut self, a: &Area) {
        let [from, to, top, bottom] = self.squares(a, true);
        if from >= to {
            return;
        }
        for y in top..bottom {
            for w in from / 64..to.div_ceil(64) {
                self.bits[y * self.words + w] |= Gone::mask(w, from, to);
                self.is_any = true;
            }
        }
    }
    fn show(&mut self, a: &Area) {
        if !self.is_any {
            return;
        }
        let [from, to, top, bottom] = self.squares(a, false);
        for y in top..bottom {
            for w in from / 64..to.div_ceil(64) {
                self.bits[y * self.words + w] &= !Gone::mask(w, from, to);
            }
        }
    }
    fn clear(&mut self) {
        self.bits.fill(0);
        self.boxes.fill(0);
        self.is_any = false;
    }
    /// What is seen of an area, or a little more.
    fn left(&self, a: &Area) -> Option<Area> {
        if a.and(&self.area).is_empty() {
            return None;
        }
        if !self.is_any {
            return Some(*a);
        }
        let [from, to, top, bottom] = self.squares(a, false);
        let mut all: Option<[usize; 4]> = None;
        for y in top..bottom {
            for w in from / 64..to.div_ceil(64) {
                let seen = !self.bits[y * self.words + w] & Gone::mask(w, from, to);
                if seen == 0 {
                    continue;
                }
                let low = w * 64 + seen.trailing_zeros() as usize;
                let high = (w + 1) * 64 - seen.leading_zeros() as usize;
                let b = all.unwrap_or([low, high, y, y + 1]);
                all = Some([b[0].min(low), b[1].max(high), b[2], y + 1]);
            }
        }
        let b = all?.map(|v| v as i32 * EACH);
        let seen = Area::new(b[0], b[2], b[1], b[3]);
        Some(seen.moved(self.area.left, self.area.top).and(a))
    }
}

/// How a layer changes where things are.
enum Kind {
    /// It only cuts what is in it, and hides things itself no further than the
    /// second area.
    Plain(Area, Area),
    /// It is put onto the rest once it is whole. What spreads may be seen
    /// elsewhere than where it was.
    Own { spreads: bool },
    /// Nothing is known of it.
    Other,
}
/// What kind of layer it is, with the space inside of it.
fn kind(layer: &Layer, space: &Space) -> Kind {
    let is_still = |m: &[f32; 6]| space.with(m).is_some();
    if !layer.matrix.as_ref().is_none_or(is_still)
        || layer.lean.is_some()
        || layer.stick.is_some()
        || layer.corners.is_some()
        // It is painted smaller than it is.
        || super::small_side(layer, space).is_some()
    {
        return Kind::Other;
    }
    let spreads = layer.shadow.is_some() || layer.blur > 0.0;
    let is_own = layer.opacity.is_some_and(|o| o < 1.0)
        || layer.filter.is_some()
        || layer.tint.is_some()
        || layer.mask.is_some()
        || layer.blend != Blend::Normal;
    if spreads || is_own {
        return Kind::Own { spreads };
    }
    match &layer.clip {
        None => Kind::Plain(EVERYWHERE, EVERYWHERE),
        Some(shape) => {
            let round = Round::new(shape, space);
            Kind::Plain(round.area, whole_part(&round))
        }
    }
}
const EVERYWHERE: Area = Area {
    left: i32::MIN / 4,
    top: i32::MIN / 4,
    right: i32::MAX / 4,
    bottom: i32::MAX / 4,
};
/// The part of a box that its round corners leave whole.
fn whole_part(round: &Round) -> Area {
    let mut area = round.area;
    if !round.is_square() {
        let by = round.radii.iter().map(|r| r[1].ceil() as i32 + 1).max();
        let by = by.unwrap_or(0);
        area.top += by;
        area.bottom -= by;
    }
    area
}
/// The sides of a border from the top on: first all that they may paint, then
/// what they surely cover.
fn sides(shape: &Shape, widths: &[f32; 4], space: &Space) -> [[Area; 4]; 2] {
    let round = Round::new(shape, space);
    let a = round.area;
    let w: [i32; 4] = std::array::from_fn(|i| thick(widths[i], space.scale[1 - i % 2]));
    // Corners where two sides meet share their pixels, and round ones go
    // further in.
    let most = |k: usize| round.radii.iter().map(|r| r[k].ceil() as i32 + 1).max();
    let [x, y] = [0, 1].map(|k| most(k).filter(|_| !round.is_square()).unwrap_or(0));
    let far = |i: usize, by: i32| if w[i] > 0 { w[i].max(by) } else { 0 };
    let all = [
        Area::new(a.left, a.top, a.right, a.top + far(0, y)),
        Area::new(a.right - far(1, x), a.top, a.right, a.bottom),
        Area::new(a.left, a.bottom - far(2, y), a.right, a.bottom),
        Area::new(a.left, a.top, a.left + far(3, x), a.bottom),
    ];
    if a.top + w[0] > a.bottom - w[2] || a.left + w[3] > a.right - w[1] {
        return [all, [Area::default(); 4]];
    }
    let (left, right) = (a.left + x.max(w[3]), a.right - x.max(w[1]));
    let (top, bottom) = (a.top + y.max(w[0]), a.bottom - y.max(w[2]));
    let whole = [
        Area::new(left, a.top, right, a.top + w[0]),
        Area::new(a.right - w[1], top, a.right, bottom),
        Area::new(left, a.bottom - w[2], right, a.bottom),
        Area::new(a.left, top, a.left + w[3], bottom),
    ];
    [all, whole]
}

/// A layer that is gone through from its end to its beginning.
struct Open {
    end: usize,
    /// What was hidden around it, if that is something else.
    around: Option<Gone>,
    limit: Area,
    whole: Area,
    is_seen: bool,
    /// What is in it may be seen beside its place.
    spreads: bool,
    space: Space,
}

/// What has to be painted of each item, as later ones hide the rest. `None` is
/// for those that nobody sees.
///
/// Whatever looks at what is behind it finds that all there. Told as well is
/// whether anything is left out that may be seen after all, for being behind
/// too many others.
pub fn seen(items: &[&Item], space: &Space, screen: &Area) -> (Vec<Option<Area>>, bool) {
    let mut any_deep = false;
    let mut out = vec![Some(EVERYWHERE); items.len()];
    if items.len() < 2 || screen.is_empty() {
        return (out, any_deep);
    }
    // Where each layer begins that ends somewhere.
    let mut begun = Vec::new();
    let mut starts = Vec::new();
    for (i, item) in items.iter().enumerate() {
        match item {
            Item::Push(_) => begun.push(i),
            Item::Pop => match begun.pop() {
                Some(start) => starts.push((i, start)),
                None => return (out, any_deep),
            },
            _ => {}
        }
    }
    if !begun.is_empty() {
        return (out, any_deep);
    }
    let mut space = *space;
    let mut gone = Gone::new(*screen, items.len() > usize::from(DEEP));
    let mut layers: Vec<Open> = Vec::new();
    let mut i = items.len();
    while i > 0 {
        i -= 1;
        let (limit, whole) = layers
            .last()
            .map_or((EVERYWHERE, EVERYWHERE), |l| (l.limit, l.whole));
        match items[i] {
            Item::Pop => {
                // They are sorted by where they end.
                let at = starts.partition_point(|s| s.0 < i);
                let start = starts[at].1;
                let Item::Push(layer) = items[start] else {
                    return (out, any_deep);
                };
                let still = layer.matrix.as_ref().filter(|_| layer.lean.is_none());
                let inner = still.and_then(|m| space.with(m));
                let inner = inner.unwrap_or(space);
                let mut is_soft = layers.last().is_some_and(|l| l.spreads);
                let (around, limit, whole) = match kind(layer, &inner) {
                    Kind::Plain(l, w) => (None, limit.and(&l), whole.and(&w)),
                    Kind::Own { spreads } => {
                        is_soft |= spreads;
                        // Each of ten thousand small layers would take as long
                        // as a large one, so there boxes are not counted.
                        let boxes = std::mem::take(&mut gone.boxes);
                        let mut around = gone.clone();
                        if i - start > usize::from(DEEP) {
                            gone.boxes = boxes.clone();
                        }
                        around.boxes = boxes;
                        if spreads {
                            gone.clear();
                        }
                        (
                            Some(around),
                            if spreads { EVERYWHERE } else { limit },
                            EVERYWHERE,
                        )
                    }
                    Kind::Other => {
                        // It may look at anything behind it.
                        gone.clear();
                        for l in &mut layers {
                            l.is_seen = true;
                            l.around.iter_mut().for_each(Gone::clear);
                        }
                        i = start;
                        continue;
                    }
                };
                layers.push(Open {
                    end: i,
                    around,
                    limit,
                    whole,
                    is_seen: false,
                    spreads: is_soft,
                    space,
                });
                space = inner;
            }
            Item::Push(_) => {
                let Some(l) = layers.pop() else {
                    return (out, any_deep);
                };
                space = l.space;
                if let Some(around) = l.around {
                    gone = around;
                }
                if l.is_seen {
                    if let Some(outer) = layers.last_mut() {
                        outer.is_seen = true;
                    }
                } else {
                    out[i..=l.end].fill(None);
                }
            }
            item => {
                let b = bounds(item).filter(|b| b.at.iter().chain(&b.size).all(|v| v.is_finite()));
                let Some(b) = b else { continue };
                let around = space.around(&b).grown(1);
                // Boxes begin and end on whole pixels.
                let own = match item {
                    Item::Fill { shape, .. } | Item::Border { shape, .. } => {
                        space.snap(&shape.rect)
                    }
                    _ => around,
                };
                // What is beside the screen may still reach into it from a layer
                // that spreads.
                let own_part = own.and(&limit);
                let soft = layers.last_mut().filter(|l| l.spreads);
                if let Some(l) = soft.filter(|_| own_part.and(&gone.area) != own_part) {
                    l.is_seen = true;
                    continue;
                }
                out[i] = gone.left(&own_part);
                let is_box = matches!(item, Item::Fill { .. } | Item::Border { .. });
                if out[i].is_some() && (is_box || is_see_through(item)) {
                    // Most are not that deep, so this ends at the first square.
                    // Of a border only the sides count.
                    let hides = |a: &Area| {
                        let a = a.and(&limit);
                        [gone.left(&a).is_none(), gone.is_deep(&a)]
                    };
                    let [is_gone, is_deep] = match item {
                        Item::Border { shape, widths, .. } => {
                            let all = sides(shape, widths, &space)[0].map(|a| hides(&a));
                            [0, 1].map(|k| all.iter().all(|h| h[0] || h[k]))
                        }
                        _ => hides(&own),
                    };
                    if is_gone || is_deep {
                        out[i] = None;
                        any_deep |= !is_gone;
                    }
                }
                if out[i].is_none() {
                    continue;
                }
                if let Some(l) = layers.last_mut() {
                    l.is_seen = true;
                }
                match item {
                    Item::Glass { blur, .. } => {
                        let far = around.grown(shadow::reach(*blur * space.even()) + 1);
                        gone.show(&far);
                        for l in &mut layers {
                            l.around.iter_mut().for_each(|g| g.show(&far));
                        }
                    }
                    Item::Fill { shape, brush } => {
                        let round = Round::new(shape, &space);
                        let [w, h] = shape.rect.size;
                        if w.min(h) <= FINE {
                            gone.show(&around);
                        }
                        if matches!(brush, Brush::Solid(c) if c.0[3] == 255) {
                            gone.add(&round.area.and(&limit));
                            gone.hide(&whole_part(&round).and(&whole));
                        }
                    }
                    Item::Border {
                        shape,
                        widths,
                        styles,
                        colors,
                    } => {
                        if widths.iter().all(|w| *w <= FINE) {
                            gone.show(&around);
                            continue;
                        }
                        let [all, surely] = sides(shape, widths, &space);
                        for k in 0..4 {
                            if styles[k] == LineStyle::None || colors[k].0[3] < 255 {
                                continue;
                            }
                            gone.add(&all[k].and(&limit));
                            if styles[k] == LineStyle::Solid {
                                gone.hide(&surely[k].and(&whole));
                            }
                        }
                    }
                    Item::Text(_) | Item::Lines(_) | Item::Line { .. } | Item::Strokes(_) => {
                        gone.show(&around)
                    }
                    _ => {}
                }
            }
        }
    }
    (out, any_deep)
}
