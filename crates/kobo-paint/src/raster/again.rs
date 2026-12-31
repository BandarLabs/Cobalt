//! A screen that is nearly the one before.
//!
//! While a page loads it is painted again for each picture that comes, and most
//! of it is as it was. So the pixels of the last screen are kept, and rows are
//! painted only where a thing is there that was not, or is gone.
//!
//! Once somebody has scrolled all of it is painted. Most pages have something
//! that stays where it is on the screen, from its top to its end, and an edge
//! in the middle of a pixel may go to the other side of it on the way.
//!
//! What comes out is what painting all of it gives, dot for dot. Some things
//! take their color from what is under all of them, or spread over it, and such
//! a thing is painted whole or not at all.

use super::area::{whole, Area, Space};
use super::bands::places;
use super::{blur, border, budget, order, shadow, Bands, Painter, Part, Pixels, Window, FINE};
use crate::fonts::FontBook;
use crate::scene::{Brush, Glyph, Item, Layer, Letters, Scene};
use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;

/// The last screen, and what it was made from.
pub struct Last {
    scene: Rc<Scene>,
    window: Window,
    parts: Vec<Part>,
    // Reuse the last frame's visibility and transformed paint bounds.
    bounds: Option<Vec<Shown>>,
    /// How much of what is allowed for one screen went into it, up to 1. What
    /// was painted later is counted too, so that this is rather too much.
    spent: f32,
    /// Whoever has no use for them later may take the bytes out. Then all of
    /// the next screen is painted, unless it looks the same.
    pub pixels: Pixels,
}

/// Rows that are looked at together.
const STRIP: i32 = 16;

/// Rows of which either all are painted or none, and how far to the sides that
/// goes, if not as far as the thing itself.
type Whole = (Range<i32>, Option<Range<i32>>);

/// Where on the screen a thing is. `whole` are the rows of which either all are
/// painted or none, and `wide` how far to the sides that goes.
struct Shown {
    fixed: bool,
    item: u32,
    rows: Range<i32>,
    whole: Vec<Whole>,
    wide: Range<i32>,
}
impl Shown {
    fn item<'s>(&self, scene: &'s Scene) -> Option<&'s Item> {
        let items = if self.fixed {
            &scene.fixed
        } else {
            &scene.items
        };
        items.get(self.item as usize)
    }
}

impl Painter {
    /// Paints a window for which there may be one that was painted before, in
    /// `last`, and keeps it there. False if it looks as it did, and `None` when
    /// `is_over` said to stop, with nothing kept.
    ///
    /// The scene has to be painted with the same fonts as before. Something in
    /// `last` that was made with others is to be taken out first.
    pub fn paint_again(
        &mut self,
        last: &mut Option<Last>,
        scene: &Rc<Scene>,
        bands: &Bands,
        fonts: &FontBook,
        window: Window,
        is_over: &dyn Fn() -> bool,
    ) -> Option<bool> {
        let parts = order(scene, bands, &window);
        // Things are left out of a screen that has too much on it, and others
        // would be if only a part of it was painted.
        let is_simple = !self.is_thorough && last.as_ref().is_some_and(|l| l.spent < 0.25);
        let old = last
            .as_mut()
            .filter(|l| is_simple && l.is_like(scene, &window));
        if let Some(l) = old {
            if Rc::ptr_eq(&l.scene, scene) {
                return Some(false);
            }
            let previous = l.bounds.take();
            let both = Both::with_previous(l, scene, &parts, previous);
            let rows = both.rows();
            let count: i32 = rows.iter().map(|r| r.end - r.start).sum();
            // Of one that is nearly all new the rest may as well be painted.
            let each = if window.color { 3 } else { 1 };
            let line = window.width as usize * each;
            let is_there = l.pixels.data.len() == line * window.height as usize;
            if rows.is_empty() || is_there && count * 4 < window.height as i32 * 3 {
                let mut is_done = true;
                blur::begin();
                for r in &rows {
                    let to = r.start as usize * line..r.end as usize * line;
                    let area = Area::new(0, r.start, window.width as i32, r.end);
                    let own = self.bytes(scene, bands, fonts, window, area, is_over);
                    match (own, l.pixels.data.get_mut(to)) {
                        (Some(own), Some(to)) if own.len() == to.len() => to.copy_from_slice(&own),
                        _ => is_done = false,
                    }
                    l.spent += self.over / budget::OVER as f32;
                }
                l.spent += blur::used();
                if is_done {
                    (l.scene, l.parts) = (scene.clone(), parts);
                    // Bound retained memory independently of page complexity.
                    let bytes = both.shown.capacity() * std::mem::size_of::<Shown>()
                        + both
                            .shown
                            .iter()
                            .map(|s| s.whole.capacity() * std::mem::size_of::<Range<i32>>())
                            .sum::<usize>();
                    if bytes <= 512 * 1024 {
                        l.bounds = Some(both.shown);
                    }
                    return Some(!rows.is_empty());
                }
            }
        }
        *last = None;
        let pixels = self.paint_unless(scene, bands, fonts, window, is_over)?;
        *last = Some(Last {
            scene: scene.clone(),
            bounds: None,
            window,
            parts,
            spent: self.over / budget::OVER as f32 + blur::used(),
            pixels,
        });
        Some(true)
    }
}
impl Painter {
    /// Only this part of a window, as it is when all of it is painted: from the
    /// left, the top, the right and the bottom edge, in pixels.
    pub fn paint_part(
        &mut self,
        scene: &Scene,
        bands: &Bands,
        fonts: &FontBook,
        window: Window,
        [left, top, right, bottom]: [i32; 4],
    ) -> Vec<u8> {
        blur::begin();
        let area = Area::new(left, top, right, bottom);
        let own = self.bytes(scene, bands, fonts, window, area, &|| false);
        self.kept.next();
        own.unwrap_or_default()
    }
}
/// The parts of a window in which one scene looks otherwise than another, for
/// whoever keeps the pixels: from the left, the top, the right and the bottom
/// edge. `None` if that is nearly all of it.
pub fn parts_that_differ(
    old: (&Rc<Scene>, &Bands),
    new: (&Rc<Scene>, &Bands),
    window: Window,
) -> Option<Vec<[i32; 4]>> {
    let last = Last {
        scene: old.0.clone(),
        bounds: None,
        window,
        parts: order(old.0, old.1, &window),
        spent: 0.0,
        pixels: Pixels::default(),
    };
    let parts = order(new.0, new.1, &window);
    if !last.is_like(new.0, &window) {
        return None;
    }
    let both = Both::of(&last, new.0, &parts);
    let wide = window.width as i32;
    let part = |r: Range<i32>| {
        let c = both.columns(&r, wide);
        [c.start, r.start, c.end, r.end]
    };
    let parts = both.places(wide);
    let parts = parts.unwrap_or_else(|| both.rows().into_iter().map(part).collect());
    let dots = |p: &[i32; 4]| i64::from(p[2] - p[0]) * i64::from(p[3] - p[1]);
    let count: i64 = parts.iter().map(dots).sum();
    (count * 4 < i64::from(window.width) * i64::from(window.height) * 3).then_some(parts)
}
impl Last {
    /// Takes its scene out and puts another in. Whoever changes a scene would
    /// have all of it copied as long as this has it too. Before anything is
    /// painted again the one that it was made from has to be back.
    pub fn swap_scene(&mut self, scene: Rc<Scene>) -> Rc<Scene> {
        std::mem::replace(&mut self.scene, scene)
    }
    /// Whether it is the same part of the page on the same ground.
    fn is_like(&self, scene: &Scene, window: &Window) -> bool {
        self.window == *window && self.scene.ground == scene.ground
    }
}

/// Where the things of a window are, back to front.
fn shown(scene: &Scene, parts: &[Part], window: &Window) -> Vec<Shown> {
    let (wide, high) = (window.width as f32, window.height as i32);
    let bottom = window.top + window.height as f32 / window.scale;
    let seen = match window.stuck {
        true => [window.top, bottom],
        // Then nothing is moved from where it is on the page.
        false => [f32::NEG_INFINITY, f32::INFINITY],
    };
    let mut out = Vec::new();
    for part in parts {
        let (list, moved) = match part.fixed {
            true => (&scene.fixed, 0.0),
            false => (&scene.items, -(window.top * window.scale).round()),
        };
        let space = Space {
            scale: [window.scale; 2],
            moved: [0.0, moved],
        };
        let numbers = part.items.iter().filter(|i| (**i as usize) < list.len());
        let items: Vec<&Item> = numbers.clone().map(|i| &list[*i as usize]).collect();
        let places = places(&items, Some(seen));
        // How many layers are around that are painted whole or not at all.
        let mut around: Vec<bool> = Vec::new();
        // What a layer makes larger or moves is not where its own numbers say.
        let mut spaces = vec![space];
        for ((&number, item), place) in numbers.zip(items).zip(places) {
            let mut now = *spaces.last().unwrap_or(&space);
            let mut rows =
                whole(space.y(place[1]).floor()) - 2..whole(space.y(place[3]).ceil()) + 2;
            if place[0] > place[2] || !place.iter().all(|v| v.is_finite()) {
                rows = 0..0;
            }
            let side = |x: f32| whole(space.x(x).clamp(-1e6, 1e6));
            let (a, b) = (side(place[0]), side(place[2]));
            let mut cols = a.min(b) - 2..a.max(b) + 3;
            if rows.is_empty() {
                cols = 0..0;
            }
            let mut own = Vec::new();
            match item {
                Item::Push(l) => {
                    let is_whole = is_whole(l);
                    if l.blend.is_of_masks() {
                        // It takes away what it does not cover.
                        rows = 0..high;
                        cols = 0..window.width as i32;
                    }
                    if is_whole {
                        let wide = space.x(place[0]) < 0.0 || space.x(place[2]) > wide;
                        let is_cut = wide || rows.start < 0 || rows.end > high;
                        // Of one that is turned as much is made as the screen
                        // needs, which is not a part that is cut off straight.
                        let all = match is_turned(l) && is_cut {
                            true => 0..high,
                            false => rows.clone(),
                        };
                        own.push((all, None));
                        if is_turned(l) && is_cut {
                            cols = 0..window.width as i32;
                        }
                    }
                    around.push(is_whole);
                    let by = { l.stick.filter(|_| window.stuck) }
                        .map_or(0.0, |s| s.moved(window.top, bottom));
                    now.moved[1] += (by * now.scale[1]).round();
                    if let Some(s) = l.matrix.as_ref().and_then(|m| now.with(m)) {
                        now = s;
                    }
                    spaces.push(now);
                }
                Item::Pop => {
                    around.pop();
                    if spaces.len() > 1 {
                        spaces.pop();
                    }
                }
                // All of the layer is painted then.
                _ if around.contains(&true) => {}
                _ => indivisible(item, &now, &rows, high, &mut own),
            }
            if let Item::Glass { blur, .. } = item {
                let far = shadow::reach(blur * now.even()) + 2;
                cols = cols.start - far..cols.end + far;
            }
            out.push(Shown {
                fixed: part.fixed,
                item: number,
                rows,
                whole: own,
                wide: cols,
            });
        }
    }
    out
}
/// Whether the pixels of a layer are made from others than those behind them.
fn is_whole(l: &Layer) -> bool {
    l.blur > 0.0 || l.shadow.is_some() || l.mask.is_some() || l.blend.is_of_masks() || is_turned(l)
}
fn is_turned(l: &Layer) -> bool {
    let is_still = |m: &[f32; 6]| {
        let space = Space {
            scale: [1.0; 2],
            moved: [0.0; 2],
        };
        space.with(m).is_some()
    };
    l.lean.is_some() || !l.matrix.as_ref().is_none_or(is_still)
}
/// The rows of a thing that depend on each other.
fn indivisible(item: &Item, space: &Space, rows: &Range<i32>, high: i32, out: &mut Vec<Whole>) {
    let near = |r: &Range<i32>| r.start < high && r.end > 0;
    // Letters are made to stand out from what is behind their lower half.
    let mut line = |l: &Letters| {
        let (base, size) = (space.y(l.at[1]), l.size * space.scale[1].abs());
        let mut r = whole(base - size * 0.4) - 2..whole(base) + 3;
        let of = |g: &Glyph| space.x(l.at[0] + g.at[0]);
        let ends = l
            .glyphs
            .iter()
            .map(of)
            .fold([f32::MAX, f32::MIN], |e, x| [e[0].min(x), e[1].max(x)]);
        let wide = l.size * space.scale[0].abs();
        let mut c = whole(ends[0]) - 2..whole(ends[1] + wide * 0.5) + 3;
        if l.blur > 0.0 {
            let far = shadow::reach(l.blur * space.even() / 2.0) + 2;
            let size = whole(size * 2.0 + 2.0);
            r = whole(base) - size - far..whole(base) + size + far;
            let size = whole(wide * 2.0 + 2.0);
            c = whole(ends[0]) - size - far..whole(ends[1]) + size + far;
        }
        if near(&r) {
            out.push((r, Some(c)));
        }
    };
    let is_fine = |w: f32| w <= FINE;
    match item {
        Item::Text(run) => line(&run.letters()),
        Item::Lines(all) => {
            let far = all.reach() * space.scale[1].abs() + 2.0;
            let is_near = |at: [f32; 2]| {
                let y = space.y(at[1]);
                y + far >= 0.0 && y - far <= high as f32
            };
            all.each(is_near, line);
        }
        Item::Fill { shape, brush } => {
            let [w, h] = shape.rect.size;
            if matches!(brush, Brush::Solid(_)) && is_fine(w.min(h)) {
                out.push((rows.clone(), None));
            }
        }
        Item::Border {
            shape,
            widths,
            styles,
            colors,
        } if widths.iter().all(|w| is_fine(*w)) => {
            match border::lines(shape, space, widths, styles, colors) {
                // Each of them has a shade of its own, and nothing is painted
                // in between.
                Some(all) => {
                    for a in all.iter().filter(|a| !a.is_empty()) {
                        let rows = a.top - 2..a.bottom + 3;
                        if near(&rows) {
                            out.push((rows, Some(a.left - 2..a.right + 3)));
                        }
                    }
                }
                None => out.push((rows.clone(), None)),
            }
        }
        Item::Border { .. } => {}
        // These are made for the whole window, whatever part of it is painted.
        Item::Shadow { .. } | Item::Image { .. } | Item::Drawing { .. } | Item::Tiles { .. } => {}
        Item::Glass { blur, .. } => {
            let far = shadow::reach(blur * space.even()) + 2;
            out.push((rows.start - far..rows.end + far, None));
        }
        _ => out.push((rows.clone(), None)),
    }
}

/// The rows that are not what they were.
#[cfg(test)]
fn news(last: &Last, scene: &Scene, parts: &[Part]) -> Vec<Range<i32>> {
    Both::of(last, scene, parts).rows()
}
/// Two screens beside each other.
struct Both {
    high: i32,
    old: Vec<Shown>,
    shown: Vec<Shown>,
    /// Which of the old ones each of the new ones is.
    known: Vec<Option<u32>>,
}
/// What is in each strip, back to front.
type Strips = Vec<Vec<u32>>;
impl Both {
    fn of(last: &Last, scene: &Scene, parts: &[Part]) -> Both {
        Self::with_previous(last, scene, parts, None)
    }
    fn with_previous(
        last: &Last,
        scene: &Scene,
        parts: &[Part],
        previous: Option<Vec<Shown>>,
    ) -> Both {
        let old = previous.unwrap_or_else(|| shown(&last.scene, &last.parts, &last.window));
        let shown = shown(scene, parts, &last.window);
        let known = known((&old, &last.scene), (&shown, scene));
        let high = last.window.height as i32;
        Both {
            high,
            old,
            shown,
            known,
        }
    }
    /// What is in the strips now, and what was. What is new has the number
    /// `u32::MAX`.
    fn strips(&self) -> [Strips; 2] {
        let high = self.high;
        let strips = (high + STRIP - 1) / STRIP;
        let mut now: Strips = vec![Vec::new(); strips.max(0) as usize];
        let mut then = now.clone();
        let add = |to: &mut Strips, r: Range<i32>, n: u32| {
            let r = r.start.clamp(0, high)..r.end.clamp(0, high);
            if !r.is_empty() {
                let strips = (r.start / STRIP) as usize..((r.end + STRIP - 1) / STRIP) as usize;
                to[strips].iter_mut().for_each(|s| s.push(n));
            }
        };
        for (s, n) in self.shown.iter().zip(&self.known) {
            add(&mut now, s.rows.clone(), n.unwrap_or(u32::MAX));
        }
        for (n, s) in self.old.iter().enumerate() {
            add(&mut then, s.rows.clone(), n as u32);
        }
        [now, then]
    }
    fn rows(&self) -> Vec<Range<i32>> {
        let high = self.high;
        let mut new = vec![false; high.max(0) as usize];
        let mark = |new: &mut Vec<bool>, r: &Range<i32>| {
            let r = r.start.clamp(0, high) as usize..r.end.clamp(0, high) as usize;
            let part = new.get_mut(r).unwrap_or(&mut []);
            let is_more = part.contains(&false);
            part.fill(true);
            is_more
        };
        // In each strip the same things have to follow each other.
        let [now, then] = self.strips();
        for (n, (a, b)) in now.iter().zip(&then).enumerate() {
            if a != b || a.contains(&u32::MAX) {
                let from = n as i32 * STRIP;
                mark(&mut new, &(from..from + STRIP));
            }
        }
        // What is painted whole may bring others in which are.
        let mut is_more = true;
        while is_more {
            is_more = false;
            for (r, _) in self.shown.iter().flat_map(|s| &s.whole) {
                let own = r.start.clamp(0, high) as usize..r.end.clamp(0, high) as usize;
                if new.get(own).is_some_and(|p| p.contains(&true)) {
                    is_more |= mark(&mut new, r);
                }
            }
        }
        let mut out: Vec<Range<i32>> = Vec::new();
        for (y, _) in (0..).zip(&new).filter(|(_, is)| **is) {
            match out.last_mut() {
                Some(r) if r.end == y => r.end += 1,
                _ => out.push(y..y + 1),
            }
        }
        out
    }
    /// The places that are not what they were, for a screen on which few things
    /// are other ones: from the left, the top, the right and the bottom edge.
    ///
    /// Whole rows would take in each line of text beside what has changed, and
    /// with that a rule under it that goes from one side to the other.
    fn places(&self, wide: i32) -> Option<Vec<[i32; 4]>> {
        const FEW: usize = 24;
        let high = self.high;
        let mut is_gone = vec![true; self.old.len()];
        for n in self.known.iter().flatten() {
            is_gone[*n as usize] = false;
        }
        let new = self.shown.iter().zip(&self.known);
        let new = new.filter(|(_, n)| n.is_none()).map(|(s, _)| s);
        let gone = self.old.iter().zip(&is_gone);
        let gone = gone.filter(|(_, is)| **is).map(|(s, _)| s);
        let place = |rows: &Range<i32>, cols: &Range<i32>| {
            let [l, r] = [cols.start, cols.end].map(|x| x.clamp(0, wide));
            let [t, b] = [rows.start, rows.end].map(|y| y.clamp(0, high));
            (l < r && t < b).then_some([l, t, r, b])
        };
        let places = new.chain(gone).filter_map(|s| place(&s.rows, &s.wide));
        let mut out: Vec<_> = places.take(FEW + 1).collect();
        // Those that stay may lie over each other the other way round now.
        let [now, then] = self.strips();
        for (y, (a, b)) in (0..).step_by(STRIP as usize).zip(now.iter().zip(&then)) {
            let a = a.iter().filter(|n| **n != u32::MAX);
            if !a.eq(b.iter().filter(|n| !is_gone[**n as usize])) {
                out.extend(place(&(y..y + STRIP), &(0..wide)));
            }
        }
        if out.len() > FEW {
            return None;
        }
        let meets =
            |a: &[i32; 4], b: &[i32; 4]| a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3];
        let both = |a: &[i32; 4], b: &[i32; 4]| {
            [
                a[0].min(b[0]),
                a[1].min(b[1]),
                a[2].max(b[2]),
                a[3].max(b[3]),
            ]
        };
        // What is painted whole may bring others in which are.
        let of = |s: &'_ Shown| -> Vec<[i32; 4]> {
            { s.whole.iter() }
                .filter_map(|(r, c)| place(r, c.as_ref().unwrap_or(&s.wide)))
                .collect()
        };
        let whole: Vec<[i32; 4]> = self.shown.iter().flat_map(of).collect();
        let mut is_more = true;
        while is_more {
            is_more = false;
            for p in &mut out {
                for w in &whole {
                    if meets(w, p) && both(p, w) != *p {
                        *p = both(p, w);
                        is_more = true;
                    }
                }
            }
            let mut apart: Vec<[i32; 4]> = Vec::new();
            for mut p in out {
                while let Some(n) = apart.iter().position(|o| meets(o, &p)) {
                    p = both(&p, &apart.swap_remove(n));
                    is_more = true;
                }
                apart.push(p);
            }
            out = apart;
        }
        out.sort_unstable_by_key(|p| (p[1], p[0]));
        Some(out)
    }
    /// How far to the sides these rows, which are some of [`Both::rows`], are
    /// not what they were.
    fn columns(&self, rows: &Range<i32>, wide: i32) -> Range<i32> {
        let meets = |a: &Range<i32>, b: &Range<i32>| a.start < b.end && b.start < a.end;
        let mut is_gone = vec![true; self.old.len()];
        for n in self.known.iter().flatten() {
            is_gone[*n as usize] = false;
        }
        // Those that stay may lie over each other the other way round now.
        let strips = (rows.start / STRIP) as usize..((rows.end + STRIP - 1) / STRIP) as usize;
        let [now, then] = self.strips();
        for (a, b) in now.iter().zip(&then).take(strips.end).skip(strips.start) {
            let a = a.iter().filter(|n| **n != u32::MAX);
            if !a.eq(b.iter().filter(|n| !is_gone[**n as usize])) {
                return 0..wide;
            }
        }
        let new = self.shown.iter().zip(&self.known);
        let new = new.filter(|(_, n)| n.is_none()).map(|(s, _)| s);
        let gone = self.old.iter().zip(&is_gone);
        let gone = gone.filter(|(_, is)| **is).map(|(s, _)| s);
        let mut out = wide..0;
        for s in new.chain(gone).filter(|s| meets(&s.rows, rows)) {
            out = out.start.min(s.wide.start)..out.end.max(s.wide.end);
        }
        // As with the rows, what is painted whole brings in others.
        let mut is_more = true;
        while is_more {
            is_more = false;
            for s in &self.shown {
                let is_in = s.wide.start >= out.start && s.wide.end <= out.end;
                if !is_in && meets(&s.wide, &out) && s.whole.iter().any(|w| meets(&w.0, rows)) {
                    out = out.start.min(s.wide.start)..out.end.max(s.wide.end);
                    is_more = true;
                }
            }
        }
        out.start.clamp(0, wide)..out.end.clamp(0, wide)
    }
}
/// For each thing the number it had among those of the last screen, if it is
/// there as it was.
fn known((old, last): (&[Shown], &Scene), (shown, scene): (&[Shown], &Scene)) -> Vec<Option<u32>> {
    // Chart points often share a row. Include both horizontal edges so
    // panning a row does not compare every SVG with every other one.
    let key = |s: &Shown| (s.rows.start, s.rows.end, s.wide.start, s.wide.end, s.fixed);
    // Many things may be at one height, but few of them have been changed.
    let mut at: HashMap<_, Vec<u32>> = HashMap::new();
    for (n, s) in old.iter().enumerate().rev() {
        at.entry(key(s)).or_default().push(n as u32);
    }
    let number = |s: &Shown| {
        let all = at.get_mut(&key(s))?;
        let item = s.item(scene)?;
        let is_it = |n: &u32| {
            // What is put together from many is known by where it is.
            { old[*n as usize].item(last) }.is_some_and(|o| std::ptr::eq(o, item) || o == item)
        };
        // The first of them comes last here.
        let found = all.iter().rposition(is_it)?;
        Some(all.remove(found))
    };
    shown.iter().map(number).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::raster::Blend;
    use crate::scene::{Color, DropShadow, Image, LineStyle, Rect, Run, Shape, Stick};

    /// Any row of numbers does, as long as it is the same one each time.
    struct Dice(u64);
    impl Dice {
        fn next(&mut self, of: u64) -> u64 {
            let n = self.0.wrapping_mul(6_364_136_223_846_793_005);
            self.0 = n.wrapping_add(1_442_695_040_888_963_407);
            (self.0 >> 33) % of
        }
        fn is(&mut self, of: u64) -> bool {
            self.next(of) == 0
        }
        /// A length with quarters, as columns and lines of text make them.
        fn upto(&mut self, most: u64) -> f32 {
            self.next(most * 4) as f32 / 4.0
        }
        fn color(&mut self) -> Color {
            let v = self.next(256) as u8;
            let alpha = if self.is(4) { 120 } else { 255 };
            match self.next(3) {
                0 => Color([v, v, v, alpha]),
                1 => Color([255, 255, 255, 255]),
                _ => Color([v, self.next(256) as u8, 90, alpha]),
            }
        }
        fn shape(&mut self) -> Shape {
            let round = if self.is(3) { self.upto(12) } else { 0.0 };
            let high = if self.is(8) { 400 } else { 50 };
            Shape {
                rect: Rect {
                    at: [self.upto(120), self.upto(500)],
                    size: [self.upto(100), self.upto(high)],
                },
                radii: [[round; 2]; 4],
                bends: Default::default(),
            }
        }
        fn image(&mut self) -> Item {
            let shown = self.shape();
            let mut to = shown.rect;
            if self.is(2) {
                to.at = to.at.map(f32::round);
                to.size = to.size.map(|n| n.round().max(1.0));
            }
            // Half of them are as large as they are shown.
            let size = match self.is(2) {
                true => to.size.map(|n| (n * 2.0).max(1.0) as u32),
                false => [30, 40],
            };
            let bytes = size[0] as usize * size[1] as usize * 4;
            let by = self.next(250) as usize + 1;
            let is_clear = self.is(3);
            let value = |i: usize| match i % 4 {
                3 if !is_clear => 255,
                _ => (i / 7 * by) as u8,
            };
            Item::Image {
                image: Image {
                    size,
                    rgba: (0..bytes).map(value).collect(),
                },
                to,
                shown,
                repeats: [self.is(5), self.is(5)],
                pixelated: self.is(5),
            }
        }
        fn run(&mut self) -> Run {
            let glyphs = (0..6).map(|n| Glyph {
                id: 36 + self.next(20) as u16,
                at: [n as f32 * 9.0, 0.0],
            });
            let glyphs = glyphs.collect();
            Run {
                face: Default::default(),
                size: [9.0, 12.0, 16.0, 40.0][self.next(4) as usize],
                at: [self.upto(100), self.upto(500)],
                glyphs,
                color: self.color(),
                fake_bold: self.is(4),
                fake_italic: self.is(4),
                blur: if self.is(5) { 3.0 } else { 0.0 },
                stroke: if self.is(7) { 1.0 } else { 0.0 },
                edged: false,
            }
        }
        fn layer(&mut self) -> Layer {
            let mut l = Layer::default();
            match self.next(9) {
                0 => l.opacity = Some(0.5),
                1 => l.matrix = Some([1.0, 0.0, 0.0, 1.0, 3.25, 20.5]),
                2 => l.matrix = Some([0.8, 0.6, -0.6, 0.8, 40.0, 0.0]),
                3 => l.blur = 2.0,
                4 => {
                    l.shadow = Some(DropShadow {
                        offset: [2.0, 9.0],
                        sigma: 3.0,
                        color: Color([0, 0, 0, 160]),
                    });
                }
                5 => {
                    l.stick = Some(Stick {
                        top: Some(4.0),
                        most: 300.0,
                        ..Stick::default()
                    });
                }
                6 => l.blend = Blend::Multiply,
                7 => l.mask = Some([self.item()].into()),
                _ => l.clip = Some(self.shape()),
            }
            l
        }
        fn item(&mut self) -> Item {
            match self.next(12) {
                0 | 1 => Item::Fill {
                    shape: self.shape(),
                    brush: Brush::Solid(self.color()),
                },
                2 => Item::Fill {
                    shape: self.shape(),
                    brush: Brush::Linear {
                        from: [0.0, 0.0],
                        to: [self.upto(90), 500.0],
                        stops: vec![(0.0, self.color()), (1.0, self.color())],
                        repeats: false,
                    },
                },
                3 => {
                    let mut shape = self.shape();
                    shape.rect.size[self.next(2) as usize] = 1.0;
                    Item::Fill {
                        shape,
                        brush: Brush::Solid(self.color()),
                    }
                }
                4 => Item::Border {
                    // A box is never smaller than its border.
                    shape: {
                        let mut shape = self.shape();
                        shape.rect.size = shape.rect.size.map(|n| n.max(8.0));
                        shape
                    },
                    widths: {
                        let all = [
                            [1.0; 4],
                            [4.0; 4],
                            [0.0, 3.0, 1.0, 3.0],
                            [0.0, 1.0, 2.0, 0.0],
                        ];
                        all[self.next(4) as usize]
                    },
                    styles: [[LineStyle::Solid, LineStyle::Dashed][self.next(2) as usize]; 4],
                    colors: [self.color(); 4],
                },
                5 => Item::Shadow {
                    shape: self.shape(),
                    offset: [0.0, self.upto(9)],
                    blur: if self.is(3) { 0.0 } else { self.upto(20) },
                    spread: 1.0,
                    color: self.color(),
                    inset: self.is(3),
                },
                6 => Item::Glass {
                    shape: self.shape(),
                    blur: self.upto(6),
                    filter: [1.0; 4],
                    tint: None,
                    through: false,
                },
                7 => Item::Line {
                    from: [self.upto(90), self.upto(500)],
                    length: self.upto(90),
                    thickness: 1.0,
                    style: [LineStyle::Solid, LineStyle::Wavy][self.next(2) as usize],
                    color: self.color(),
                },
                8 | 9 => self.image(),
                _ => Item::Text(self.run()),
            }
        }
        fn add(&mut self, all: &mut Vec<Item>, at: usize) {
            if self.is(3) {
                let count = 1 + self.next(3);
                let mut own = vec![Item::layer(self.layer())];
                own.extend((0..count).map(|_| self.item()));
                own.push(Item::Pop);
                all.splice(at..at, own);
            } else {
                all.insert(at, self.item());
            }
        }
    }
    /// Places where nothing is open, so that something can be put there.
    fn gaps(items: &[Item]) -> Vec<usize> {
        let mut open = 0;
        let mut out = vec![0];
        for (n, i) in (1..).zip(items) {
            open += match i {
                Item::Push(_) => 1,
                Item::Pop => -1,
                _ => 0,
            };
            if open == 0 {
                out.push(n);
            }
        }
        out
    }
    /// Changes a scene again and again as a page does while it loads, scrolls
    /// it, and compares with one that is painted from the start. Says how many
    /// of the rows were painted.
    fn try_from(seed: u64, count: usize) -> f32 {
        let mut dice = Dice(seed);
        let fonts = FontBook::new();
        let mut scene = Scene {
            size: [200.0, 600.0],
            ground: Color([255; 4]),
            ..Scene::default()
        };
        for _ in 0..14 {
            let at = gaps(&scene.items);
            let at = at[dice.next(at.len() as u64) as usize];
            dice.add(&mut scene.items, at);
        }
        for _ in 0..dice.next(3) {
            let mut item = dice.item();
            if let Item::Fill { shape, .. } = &mut item {
                shape.rect.at[1] = 10.0;
            }
            scene.fixed.push(item);
        }
        let all = scene.items.len() as u32;
        scene.between = vec![(dice.next(1 + u64::from(all)) as u32, 1)];
        let mut window = Window {
            top: 0.0,
            width: 200,
            height: 200,
            scale: [1.0, 2.0][dice.next(2) as usize],
            fixed: true,
            stuck: true,
            color: !dice.is(3),
        };
        let (mut last, mut painter, mut before) = (None::<Last>, on_paper(), None);
        let mut painted = 0;
        for step in 0..count {
            let gaps = gaps(&scene.items);
            let at = dice.next(gaps.len() as u64) as usize;
            let what = dice.next(9);
            match what {
                0 => dice.add(&mut scene.items, gaps[at]),
                1 if at + 1 < gaps.len() => {
                    scene.items.drain(gaps[at]..gaps[at + 1]);
                }
                2 => window.top = dice.upto(400),
                3 => window.top = (window.top + dice.upto(20)).min(400.0),
                4 => window.top = (window.top - dice.upto(20)).max(0.0),
                5 if !scene.items.is_empty() => {
                    let n = dice.next(scene.items.len() as u64) as usize;
                    match &mut scene.items[n] {
                        Item::Image { image, .. } => image.rgba = [].into(),
                        Item::Text(run) => run.color = Color([200, 0, 0, 255]),
                        Item::Fill { brush, .. } => *brush = Brush::Solid(dice.color()),
                        _ => {}
                    }
                }
                _ => {}
            }
            let now = Rc::new(scene.clone());
            let bands = Bands::of(&now);
            let whole = on_paper().paint(&now, &bands, &fonts, window);
            painted += match &last {
                Some(l) if l.is_like(&now, &window) => {
                    let rows = news(l, &now, &order(&now, &bands, &window));
                    rows.iter().map(|r| r.end - r.start).sum()
                }
                _ => window.height as i32,
            };
            // The same for who keeps the pixels elsewhere.
            if let (Some(l), Some(old)) = (&last, &before) {
                let was = Bands::of(&l.scene);
                let parts = parts_that_differ((&l.scene, &was), (&now, &bands), window);
                let parts = parts.filter(|_| l.window == window);
                let (mut own, line) = (Pixels::clone(old), old.data.len() / 200);
                let each = line / 200;
                for &[l, t, r, b] in parts.iter().flatten() {
                    let new = painter.paint_part(&now, &bands, &fonts, window, [l, t, r, b]);
                    let [l, r] = [l, r].map(|x| x as usize * each);
                    for (y, row) in (t..b).zip(new.chunks_exact((r - l).max(1))) {
                        let y = y as usize * line;
                        own.data[y + l..y + r].copy_from_slice(row);
                    }
                }
                assert!(parts.is_none() || own == whole, "seed {seed}, step {step}");
            }
            let is_new = painter.paint_again(&mut last, &now, &bands, &fonts, window, &|| false);
            let is_new = is_new.expect("nobody stops it");
            let got = &last.as_ref().expect("it is kept").pixels;
            let line = got.data.len() / 200;
            let row = got.data.iter().zip(&whole.data).position(|(a, b)| a != b);
            let row = row.map(|n| n / line);
            assert_eq!(
                row, None,
                "seed {seed}, step {step}, change {what}, {window:?}"
            );
            assert!(is_new || before.as_ref() == Some(&whole), "{seed} {step}");
            before = Some(whole);
        }
        painted as f32 / (count as f32 * 200.0)
    }
    /// Fine lines and text take their color from what is behind them there, so
    /// it is harder to paint a part as the whole is.
    fn on_paper() -> Painter {
        let mut painter = Painter::new();
        painter.set_paper(true);
        painter
    }
    /// A page of three boxes, of which the middle one has this color.
    fn boxes(middle: Color) -> Rc<Scene> {
        let one = |y: f32, color| Item::Fill {
            shape: Shape {
                rect: Rect {
                    at: [10.0, y],
                    size: [100.0, 40.0],
                },
                radii: [[0.0; 2]; 4],
                bends: Default::default(),
            },
            brush: Brush::Solid(color),
        };
        let dark = Color([30, 30, 30, 255]);
        Rc::new(Scene {
            size: [200.0, 600.0],
            ground: Color([255; 4]),
            items: vec![one(0.0, dark), one(80.0, middle), one(160.0, dark)],
            ..Scene::default()
        })
    }
    #[test]
    fn a_screen_that_looks_the_same_is_not_new_and_its_bytes_may_be_gone() {
        let fonts = FontBook::new();
        let window = Window {
            top: 0.0,
            width: 200,
            height: 200,
            scale: 1.0,
            fixed: true,
            stuck: true,
            color: false,
        };
        let (mut last, mut painter) = (None, on_paper());
        let mut paint = |last: &mut Option<Last>, scene: &Rc<Scene>, window, is_over: bool| {
            let bands = Bands::of(scene);
            painter.paint_again(last, scene, &bands, &fonts, window, &|| is_over)
        };
        let (red, blue) = (Color([255, 0, 0, 255]), Color([0, 0, 255, 255]));
        assert_eq!(paint(&mut last, &boxes(red), window, false), Some(true));
        assert_eq!(paint(&mut last, &boxes(red), window, false), Some(false));
        // Whoever took the bytes has them, so there is still nothing to do.
        last.as_mut().expect("it is kept").pixels.data.clear();
        assert_eq!(paint(&mut last, &boxes(red), window, false), Some(false));
        // Then all of it has to be painted once more.
        assert_eq!(paint(&mut last, &boxes(blue), window, false), Some(true));
        let whole = on_paper().paint(&boxes(blue), &Bands::of(&boxes(blue)), &fonts, window);
        assert!(last.as_ref().is_some_and(|l| l.pixels == whole));
        // One that nobody waits for leaves nothing half done behind.
        let larger = Window {
            width: 2000,
            height: 2000,
            scale: 20.0,
            ..window
        };
        assert_eq!(paint(&mut last, &boxes(red), larger, true), None);
        assert!(last.is_none());
    }
    #[test]
    fn panning_one_row_reuses_bounds_without_leaving_stale_pixels() {
        let fonts = FontBook::new();
        let window = Window {
            top: 0.0,
            width: 200,
            height: 200,
            scale: 1.0,
            fixed: true,
            stuck: true,
            color: true,
        };
        let (mut last, mut painter) = (None, on_paper());
        for x in [10.0, 25.0, 40.0, 10.0] {
            let mut scene = boxes(Color([0, 0, 255, 255]));
            let Item::Fill { shape, .. } = &mut Rc::make_mut(&mut scene).items[1] else {
                unreachable!()
            };
            shape.rect.at[0] = x;
            let bands = Bands::of(&scene);
            assert_eq!(
                painter.paint_again(&mut last, &scene, &bands, &fonts, window, &|| false),
                Some(true)
            );
            let all = on_paper().paint(&scene, &bands, &fonts, window);
            assert!(last.as_ref().is_some_and(|l| l.pixels == all));
            assert_eq!(
                painter.paint_again(&mut last, &scene, &bands, &fonts, window, &|| false),
                Some(false)
            );
        }
        assert!(last.as_ref().unwrap().bounds.is_some());
    }
    #[test]
    fn a_screen_with_too_much_on_it_is_never_painted_in_part() {
        let fonts = FontBook::new();
        let window = Window {
            top: 0.0,
            width: 200,
            height: 200,
            scale: 1.0,
            fixed: true,
            stuck: true,
            color: false,
        };
        let veil = Item::Fill {
            shape: Shape {
                rect: Rect {
                    at: [0.0, 0.0],
                    size: [200.0, 200.0],
                },
                radii: [[0.0; 2]; 4],
                bends: Default::default(),
            },
            brush: Brush::Solid(Color([0, 0, 0, 2])),
        };
        let mut scene = (*boxes(Color([255, 0, 0, 255]))).clone();
        // More than anybody would wait for, so that some of them are left out.
        scene.items.extend(vec![veil; 900]);
        let (mut last, mut painter) = (None::<Last>, on_paper());
        for middle in [90, 160, 230] {
            if let Item::Fill { brush, .. } = &mut scene.items[1] {
                *brush = Brush::Solid(Color([middle, middle, middle, 255]));
            }
            let now = Rc::new(scene.clone());
            let bands = Bands::of(&now);
            painter.paint_again(&mut last, &now, &bands, &fonts, window, &|| false);
            let whole = on_paper().paint(&now, &bands, &fonts, window);
            assert!(last.as_ref().is_some_and(|l| l.pixels == whole));
            assert!(last.as_ref().is_some_and(|l| l.spent >= 0.25));
        }
    }
    #[test]
    fn a_screen_that_is_painted_in_part_is_dot_for_dot_what_all_of_it_would_be() {
        let most = std::env::var("SEEDS").ok().and_then(|s| s.parse().ok());
        let most = most.unwrap_or(60);
        let part: f32 = (1..=most).map(|seed| try_from(seed * 7919, 30)).sum();
        let part = part / most as f32;
        assert!(part < 0.75, "{part}");
    }
    /// A bar that grows beside a board with a soft edge and pictures on it.
    #[test]
    fn what_changes_over_a_shadow_and_a_picture_brings_in_neither() {
        let shape = |at: [f32; 2], size: [f32; 2]| Shape {
            rect: Rect { at, size },
            radii: [[6.0; 2]; 4],
            bends: Default::default(),
        };
        let board = shape([20.0, 20.0], [300.0, 160.0]);
        let scene = |long: f32| {
            let items = vec![
                Item::Shadow {
                    shape: board,
                    offset: [0.0, 2.0],
                    blur: 12.0,
                    spread: 0.0,
                    color: Color([0, 0, 0, 90]),
                    inset: false,
                },
                Item::Image {
                    image: Image {
                        size: [30, 40],
                        rgba: (0..30 * 40 * 4).map(|i| (i / 5) as u8).collect(),
                    },
                    to: board.rect,
                    shown: board,
                    repeats: [false; 2],
                    pixelated: false,
                },
                Item::Fill {
                    shape: shape([200.0, 100.0], [long, 10.0]),
                    brush: Brush::Solid(Color([0, 90, 200, 255])),
                },
            ];
            Rc::new(Scene {
                size: [400.0, 200.0],
                ground: Color([255; 4]),
                items,
                ..Scene::default()
            })
        };
        let [old, new] = [40.0, 41.0].map(scene);
        let window = Window {
            top: 0.0,
            width: 400,
            height: 200,
            scale: 1.0,
            fixed: true,
            stuck: true,
            color: true,
        };
        let [was, is] = [&old, &new].map(|s| Bands::of(s));
        let parts = parts_that_differ((&old, &was), (&new, &is), window);
        let parts = parts.expect("most of it is as it was");
        assert_eq!(parts.len(), 1, "{parts:?}");
        let [l, t, r, b] = parts[0];
        assert!(l >= 195 && r <= 250 && t >= 95 && b <= 115, "{parts:?}");
        let (fonts, mut painter) = (FontBook::new(), on_paper());
        let whole = painter.paint(&new, &is, &fonts, window).data;
        let part = painter.paint_part(&new, &is, &fonts, window, parts[0]);
        let row = |y: i32| &whole[((y * 400 + l) * 3) as usize..((y * 400 + r) * 3) as usize];
        assert_eq!(part, (t..b).flat_map(row).copied().collect::<Vec<_>>());
    }
    /// A line of text at the left would take in its whole height, and with that
    /// the rule under it, from one side to the other.
    #[test]
    fn what_changes_beside_a_line_of_text_does_not_bring_in_the_rule_under_it() {
        let fill = |at: [f32; 2], size: [f32; 2], color| Item::Fill {
            shape: Shape {
                rect: Rect { at, size },
                radii: [[0.0; 2]; 4],
                bends: Default::default(),
            },
            brush: Brush::Solid(Color(color)),
        };
        let text = Item::Text(Run {
            at: [10.0, 40.0],
            blur: 0.0,
            ..Dice(1).run()
        });
        let scene = |dot: [u8; 4]| {
            let items = vec![
                text.clone(),
                fill([0.0, 44.0], [600.0, 1.0], [200, 200, 200, 255]),
                fill([500.0, 20.0], [12.0, 12.0], dot),
            ];
            Rc::new(Scene {
                size: [600.0, 200.0],
                ground: Color([255; 4]),
                items,
                ..Scene::default()
            })
        };
        let [old, new] = [[0, 0, 200, 255], [0, 90, 200, 255]].map(scene);
        let window = Window {
            top: 0.0,
            width: 600,
            height: 200,
            scale: 1.0,
            fixed: true,
            stuck: true,
            color: true,
        };
        let [was, is] = [&old, &new].map(|s| Bands::of(s));
        let parts = parts_that_differ((&old, &was), (&new, &is), window);
        let parts = parts.expect("most of it is as it was");
        assert_eq!(parts.len(), 1, "{parts:?}");
        let [l, t, r, b] = parts[0];
        assert!(l >= 495 && r <= 520 && t >= 15 && b <= 40, "{parts:?}");
    }
    #[test]
    fn what_is_kept_of_where_lines_are_is_where_each_of_them_is() {
        let mut dice = Dice(7);
        let mut items = Vec::new();
        (0..40).for_each(|_| Item::add_text(&mut items, dice.run()));
        let mut count = 0;
        for i in &items {
            let Item::Lines(all) = i else { continue };
            let (mut sides, mut close) = ([super::super::NOWHERE; 2], 0);
            all.each(
                |_| true,
                |l| {
                    let [far, near] = &mut sides;
                    *far = super::super::with_letters(*far, l);
                    *near = super::super::both(*near, crate::scene::near(l));
                    close += 1;
                },
            );
            assert_eq!([all.sides(), all.near()], sides);
            count += close;
        }
        assert!(count > 20, "{count}");
    }
}
