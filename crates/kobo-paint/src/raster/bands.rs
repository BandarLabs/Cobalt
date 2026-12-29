//! Which things of a page are where, so that painting a screen looks only at
//! those that are on it.

use super::area::Space;
use crate::scene::{DropShadow, Item, Lean, Letters, Rect, Scene, Stick};

/// The height of a band in CSS pixels, somewhat less than a screen.
const HEIGHT: f32 = 512.0;

/// The things of a scene sorted by the height they are at. It is made once
/// for a scene and good for as long as that is not changed.
#[derive(Clone, Debug, Default)]
pub struct Bands {
    /// The numbers of the things that reach into each band, layers with all
    /// that opens and closes them.
    bands: Vec<Vec<u32>>,
    /// Things that go through many bands, each with the first and the last.
    long: Vec<(u32, u32, u32)>,
}
/// A thing in more bands than this is not in the list of each.
const MANY: usize = 16;

/// From the left, the top, the right and the bottom edge.
pub type Sides = [f32; 4];
pub const NOWHERE: Sides = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
pub fn both(a: Sides, b: Sides) -> Sides {
    [
        a[0].min(b[0]),
        a[1].min(b[1]),
        a[2].max(b[2]),
        a[3].max(b[3]),
    ]
}
fn sides(r: &Rect) -> Sides {
    [r.at[0], r.at[1], r.at[0] + r.size[0], r.at[1] + r.size[1]]
}
fn grown(r: Sides, by: f32) -> Sides {
    [r[0] - by, r[1] - by, r[2] + by, r[3] + by]
}

/// All that a thing may touch. `None` for what opens and closes layers.
pub fn bounds(item: &Item) -> Option<Rect> {
    let s = match item {
        Item::Fill { shape, .. } | Item::Border { shape, .. } | Item::Glass { shape, .. } => {
            return Some(shape.rect)
        }
        Item::Shadow {
            shape,
            offset,
            blur,
            spread,
            inset,
            ..
        } => {
            if *inset {
                return Some(shape.rect);
            }
            let s = grown(sides(&shape.rect), spread + blur * 1.6 + 2.0);
            [
                s[0] + offset[0],
                s[1] + offset[1],
                s[2] + offset[0],
                s[3] + offset[1],
            ]
        }
        Item::Text(run) => return around(&run.letters()),
        Item::Lines(all) => all.sides(),
        Item::Line {
            from,
            length,
            thickness,
            ..
        } => grown(
            [from[0], from[1], from[0] + length, from[1]],
            thickness * 4.0 + 2.0,
        ),
        Item::Strokes(s) => {
            let one = |&(at, long): &([f32; 2], f32)| [at[0], at[1], at[0] + long, at[1]];
            let all = s.lines.iter().map(one).fold(NOWHERE, both);
            grown(all, s.thickness * 4.0 + 2.0)
        }
        Item::Image { shown, .. } | Item::Drawing { shown, .. } | Item::Tiles { shown, .. } => {
            return Some(shown.rect)
        }
        Item::Push(_) | Item::Pop => return None,
    };
    Some(Rect {
        at: [s[0], s[1]],
        size: [s[2] - s[0], s[3] - s[1]],
    })
}
/// What some things touch, and letters with them.
pub fn with_letters(all: Sides, run: &Letters) -> Sides {
    both(all, sides(&around(run).unwrap_or_default()))
}
/// All that letters may touch.
pub fn around(run: &Letters) -> Option<Rect> {
    if run.glyphs.is_empty() {
        return Some(Rect::default());
    }
    let mut s = NOWHERE;
    for g in run.glyphs {
        s = both(s, [g.at[0], g.at[1], g.at[0], g.at[1]]);
    }
    // Letters of odd faces reach far beyond their line.
    let s = grown(s, run.size * 2.0 + run.blur * 1.6 + run.stroke * 2.0 + 2.0);
    let [x, y] = run.at;
    Some(Rect {
        at: [s[0] + x, s[1] + y],
        size: [s[2] - s[0], s[3] - s[1]],
    })
}
/// The rectangle around one that went through a matrix.
fn turned(s: Sides, m: &[f32; 6]) -> Sides {
    let mut out = NOWHERE;
    for (x, y) in [(s[0], s[1]), (s[2], s[1]), (s[2], s[3]), (s[0], s[3])] {
        let p = [m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5]];
        out = both(out, [p[0], p[1], p[0], p[1]]);
    }
    out
}

struct Open {
    at: usize,
    all: Sides,
    matrix: Option<[f32; 6]>,
    lean: Option<Lean>,
    stick: Option<Stick>,
    shadow: Option<DropShadow>,
    blur: f32,
}
/// Where each thing is on the page, whatever matrices are around it.
///
/// What sticks may be anywhere on its way, unless it is said which part of the
/// page is `seen`: then it is where it is on that screen, and whatever is in a
/// layer that spreads is where all of that layer is.
pub fn places(items: &[&Item], seen: Option<[f32; 2]>) -> Vec<Sides> {
    let mut places = vec![NOWHERE; items.len()];
    let mut open: Vec<Open> = Vec::new();
    let close = |open: &mut Vec<Open>, places: &mut Vec<Sides>, end: usize| {
        let Some(o) = open.pop() else { return };
        let mut all = o.all;
        // What spreads is seen beside its place, and so is all that is in it.
        let spread = |mut p: Sides| {
            if o.blur > 0.0 {
                p = grown(p, o.blur.min(500.0) * 3.2 + 2.0);
            }
            if let Some(s) = o.shadow {
                let far = grown(p, s.sigma.clamp(0.0, 500.0) * 3.2 + 2.0);
                let [x, y] = s.offset;
                p = both(p, [far[0] + x, far[1] + y, far[2] + x, far[3] + y]);
            }
            p
        };
        let spreads = o.blur > 0.0 || o.shadow.is_some();
        if spreads && all[0] <= all[2] {
            all = spread(all);
            if seen.is_none() {
                for p in places[o.at + 1..end].iter_mut().filter(|p| p[0] <= p[2]) {
                    *p = spread(*p);
                }
            }
        }
        if let Some(l) = o.lean.filter(|_| all[0] <= all[2]) {
            let corners = [[0, 1], [2, 1], [0, 3], [2, 3]].map(|c| c.map(|i| all[i]));
            let mut seen = NOWHERE;
            for p in corners {
                // Too near to say where it is.
                let [x, y] = l.seen(p).unwrap_or([l.at[0], l.at[1]]);
                seen = both(seen, [x, y, x, y]);
            }
            all = both(all, seen);
        }
        if let Some(m) = o.matrix.filter(|_| all[0] <= all[2]) {
            all = turned(all, &m);
            // What is inside goes the same way. Where that is not only
            // along the page, all of it counts as one.
            let still = Space {
                scale: [1.0; 2],
                moved: [0.0; 2],
            }
            .with(&m)
            .is_some()
                && o.lean.is_none();
            for p in &mut places[o.at + 1..end] {
                if p[0] <= p[2] {
                    *p = if still { turned(*p, &m) } else { all };
                }
            }
        }
        if (seen.is_some() && spreads) || o.lean.is_some() {
            let inside = &mut places[o.at + 1..end];
            inside.iter_mut().for_each(|p| *p = all);
        }
        // It may be on any screen from its place to where it stops.
        if let Some(s) = o.stick.filter(|_| all[0] <= all[2]) {
            let [up, down] = match seen {
                Some([top, bottom]) => [s.moved(top, bottom); 2],
                None => [
                    if s.bottom.is_some() { s.least } else { 0.0 },
                    if s.top.is_some() { s.most } else { 0.0 },
                ],
            };
            let along = |p: &mut Sides| {
                p[1] += up;
                p[3] += down;
            };
            along(&mut all);
            let inside = &mut places[o.at + 1..end];
            inside.iter_mut().filter(|p| p[0] <= p[2]).for_each(along);
        }
        places[o.at] = all;
        if end < places.len() {
            places[end] = all;
        }
        if let Some(o) = open.last_mut() {
            o.all = both(o.all, all);
        }
    };
    for (i, &item) in items.iter().enumerate() {
        match item {
            Item::Push(l) => open.push(Open {
                at: i,
                all: NOWHERE,
                matrix: l.matrix,
                lean: l.lean,
                stick: l.stick,
                shadow: l.shadow,
                blur: l.blur,
            }),
            Item::Pop => close(&mut open, &mut places, i),
            _ => {
                places[i] = sides(&bounds(item).unwrap_or_default());
                if let Some(o) = open.last_mut() {
                    o.all = both(o.all, places[i]);
                }
            }
        }
    }
    while !open.is_empty() {
        close(&mut open, &mut places, items.len());
    }
    places
}
impl Bands {
    pub fn of(scene: &Scene) -> Self {
        let places = places(&scene.items.iter().collect::<Vec<_>>(), None);
        let end = scene.size[1].clamp(0.0, 4.0e6);
        let count = (end / HEIGHT) as usize + 1;
        let mut bands = vec![Vec::new(); count];
        let mut long = Vec::new();
        for (i, p) in places.iter().enumerate() {
            if p[0] <= p[2] && p[3] >= 0.0 {
                let band = |y: f32| ((y.max(0.0) / HEIGHT) as usize).min(count - 1);
                let (from, to) = (band(p[1]), band(p[3]).max(band(p[1])));
                if to - from > MANY {
                    long.push((i as u32, from as u32, to as u32));
                    continue;
                }
                for b in &mut bands[from..=to] {
                    b.push(i as u32);
                }
            }
        }
        Bands { bands, long }
    }
    /// The numbers of all things between two heights, back to front.
    pub fn between(&self, top: f32, bottom: f32) -> Vec<u32> {
        let last = self.bands.len().saturating_sub(1);
        let band = |y: f32| ((y.max(0.0) / HEIGHT) as usize).min(last);
        let mut out = Vec::new();
        for b in self.bands.iter().take(band(bottom) + 1).skip(band(top)) {
            out.extend_from_slice(b);
        }
        let (first, end) = (band(top) as u32, band(bottom) as u32);
        let long = self.long.iter().filter(|l| l.1 <= end && l.2 >= first);
        out.extend(long.map(|l| l.0));
        out.sort_unstable();
        out.dedup();
        out
    }
}
