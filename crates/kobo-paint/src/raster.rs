//! From a scene to pixels.
//!
//! Everything is painted straight onto one screen, back to front, by rows of
//! pixels. A layer gets pixels of its own only when it has to: to be seen
//! through, to go through a filter or a mask, or because it is turned.

mod again;
mod area;
mod bands;
mod blend;
mod blur;
mod border;
mod budget;
mod cover;
mod glyphs;
mod gradient;
mod kept;
mod outline;
mod picture;
mod shadow;
mod surface;
mod tiles;

pub use again::{parts_that_differ, Last};
pub use area::Area;
pub use bands::{places, Bands};
pub use blend::Blend;
pub use picture::Drawings;
pub use tiles::{opaque_rgba, TilePlan};

use crate::fonts::FontBook;
use crate::scene::{
    Brush, Color, DropShadow, Image, Item, Layer, Lean, Letters, LineStyle, Rect, Scene, Shape,
    Tint,
};
use area::{whole, Space};
use bands::{around, bounds};
pub(crate) use bands::{both, with_letters, NOWHERE};
use blur::blurred;
use border::{broken, Ends, What};
use cover::{of, Cover, Spans};
use glyphs::{Glyphs, Ground, Key, Letter};
pub use gradient::alphas;
use gradient::Gradient;
use kept::Kept;
use outline::Round;
use picture::Patch;
use shadow::{Mask, Soft};
use std::rc::Rc;
pub(crate) use surface::grey;

/// How many pixels a picture takes that fills this place on a page, at so many
/// to one of CSS. One that has these is painted as it is.
pub fn pixels(to: &Rect, density: f32) -> [u32; 2] {
    let space = Space {
        scale: [density; 2],
        moved: [0.0; 2],
    };
    let area = space.snap(to);
    [area.width(), area.height()].map(|n| n.max(1) as u32)
}
use surface::{is_all, light, tone, Amount, Clip, Ink, Paint, Surface, ROOM};

/// Which part of a page is painted.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Window {
    /// The upper edge in CSS pixels.
    pub top: f32,
    /// The size of the result.
    pub width: u32,
    pub height: u32,
    /// Pixels of the panel to one of CSS.
    pub scale: f32,
    /// Whether bars that stay in place are painted over it. They are on the
    /// first screen; on later ones they would take room from the text.
    pub fixed: bool,
    /// Whether parts of the page that stick to an edge of the screen are
    /// painted there. Otherwise they are at their place in the page only.
    pub stuck: bool,
    /// Three bytes a pixel in place of one.
    pub color: bool,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Pixels {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

/// Paints scenes and keeps the letters it has painted, which are nearly the
/// same ones on the next screen.
#[derive(Default)]
pub struct Painter {
    glyphs: Glyphs,
    kept: Kept,
    drawings: Option<Box<dyn Drawings>>,
    /// Whether all is painted that there is, for whoever compares.
    is_thorough: bool,
    /// Whether the picture is for a panel of electronic paper.
    is_paper: bool,
    /// How many times over the last screen was painted.
    over: f32,
    /// How much more than on a reader is painted before anything is left out.
    patience: u64,
}
impl Painter {
    pub fn new() -> Self {
        Self::default()
    }
    /// One that can paint [`Item::Drawing`] too.
    pub fn with_drawings(drawings: Box<dyn Drawings>) -> Self {
        Painter {
            drawings: Some(drawings),
            ..Self::default()
        }
    }
    /// Lets so many bytes be kept of pictures in the size they are shown at, in
    /// place of what a reader has room for.
    pub fn set_room(&mut self, bytes: usize) {
        self.kept.set_room(bytes);
    }
    /// Lets them stay for so many screens or parts of one that have no use for
    /// them, for whoever paints a window in many parts.
    pub fn set_stay(&mut self, screens: u32) {
        self.kept.set_stay(screens);
    }
    /// Lets a screen be painted over so many times more often than a reader
    /// could in the time somebody waits for it, for a computer that is faster.
    pub fn set_patience(&mut self, times: u64) {
        self.patience = times;
    }
    /// Paints what is hidden and what would be too much for a screen too, so
    /// that somebody can see whether that makes a difference.
    pub fn set_thorough(&mut self, on: bool) {
        self.is_thorough = on;
    }
    /// Says that the picture is shown on electronic paper, in greys or in
    /// colors. There pale text and fine lines are hardly seen, so they are
    /// painted further apart from what is behind them. Without it everything
    /// has the very color the page gives it, as it should on a screen that
    /// shines. It is to be said before the first screen is painted.
    pub fn set_paper(&mut self, on: bool) {
        self.is_paper = on;
    }
    /// How many times over the last screen was painted, and how often it may be
    /// before see-through things are left out. It is no less than that if boxes
    /// were left out behind too many others.
    pub fn times_over(&self) -> [f32; 2] {
        [self.over, budget::OVER as f32]
    }
    /// Paints what of the scene is in the window. `bands` are those of the
    /// same scene.
    pub fn paint(
        &mut self,
        scene: &Scene,
        bands: &Bands,
        fonts: &FontBook,
        window: Window,
    ) -> Pixels {
        self.paint_unless(scene, bands, fonts, window, &|| false)
            .unwrap_or_default()
    }
    /// The same, but `is_over` is asked again and again meanwhile, and once it
    /// says yes there is no picture. A single thing is not broken off.
    pub fn paint_unless(
        &mut self,
        scene: &Scene,
        bands: &Bands,
        fonts: &FontBook,
        window: Window,
        is_over: &dyn Fn() -> bool,
    ) -> Option<Pixels> {
        blur::begin();
        let area = Area::new(0, 0, window.width as i32, window.height as i32);
        let data = self.bytes(scene, bands, fonts, window, area, is_over);
        self.kept.next();
        Some(Pixels {
            width: window.width,
            height: window.height,
            data: data?,
        })
    }
    /// The bytes of a part of a window.
    fn bytes(
        &mut self,
        scene: &Scene,
        bands: &Bands,
        fonts: &FontBook,
        window: Window,
        area: Area,
        is_over: &dyn Fn() -> bool,
    ) -> Option<Vec<u8>> {
        if window.color {
            self.pixels::<3>(scene, bands, fonts, window, area, is_over)
                .map(Vec::into_flattened)
        } else {
            self.pixels::<1>(scene, bands, fonts, window, area, is_over)
                .map(Vec::into_flattened)
        }
    }
    fn pixels<const N: usize>(
        &mut self,
        scene: &Scene,
        bands: &Bands,
        fonts: &FontBook,
        window: Window,
        area: Area,
        is_over: &dyn Fn() -> bool,
    ) -> Option<Vec<[u8; N]>> {
        // How much may be painted goes by the whole window.
        let all = window.width as u64 * u64::from(window.height);
        // Below what is not covered at all there is white paper.
        let ground: Ink<N> = scene.ground.into();
        let paper = ground
            .color
            .map(|c| of(c, ground.alpha).saturating_add(255 - ground.alpha));
        let space = Space {
            scale: [window.scale; 2],
            moved: [0.0, -(window.top * window.scale).round()],
        };
        let bottom = window.top + window.height as f32 / window.scale;
        let (is_thorough, patience) = (self.is_thorough, self.patience.max(1));
        let mut job = Job {
            painter: self,
            fonts,
            sheets: vec![Surface::filled(area, paper)],
            deep: 0,
            seen: window.stuck.then_some([window.top, bottom]),
            room: ROOM,
            work: 0,
            most: match is_thorough {
                true => u64::MAX,
                false => (budget::OVER * all + budget::LEAST) * patience,
            },
            is_over,
            asked: 0,
            is_stopped: false,
            is_deep: false,
        };
        let clip = Clip {
            area,
            all: Area::new(0, 0, window.width as i32, window.height as i32),
            shapes: Vec::new(),
        };
        let still = Space {
            moved: [0.0; 2],
            ..space
        };
        for part in order(scene, bands, &window) {
            let (items, space) = match part.fixed {
                true => (&scene.fixed, still),
                false => (&scene.items, space),
            };
            let all = part.items.iter().filter_map(|i| items.get(*i as usize));
            job.items(all, space, clip.clone());
        }
        let (work, is_stopped, is_deep) = (job.done(), job.is_stopped, job.is_deep);
        let screen = job.sheets.swap_remove(0);
        self.over = work as f32 / all.max(1) as f32;
        if is_deep {
            self.over = self.over.max(budget::OVER as f32);
        }
        (!is_stopped).then_some(screen.color)
    }
}

/// Things that are painted one after the other, by their numbers among those
/// that go along with the page or among the fixed ones.
struct Part {
    fixed: bool,
    items: Vec<u32>,
}
/// What is painted of a scene in a window, back to front.
fn order(scene: &Scene, bands: &Bands, window: &Window) -> Vec<Part> {
    let bottom = window.top + window.height as f32 / window.scale;
    let seen = bands.between(window.top, bottom);
    let mut out = Vec::new();
    let mut add = |fixed: bool, items: Vec<u32>| {
        if !items.is_empty() {
            out.push(Part { fixed, items });
        }
    };
    let (mut done, mut above) = (0, 0);
    let between = if window.fixed {
        &scene.between[..]
    } else {
        &[]
    };
    for &(before, end) in between {
        // Within a layer nothing else can be painted, so what belongs
        // there comes after it.
        let mut open = 0;
        let mut to = done;
        for (n, i) in seen.iter().enumerate().skip(done) {
            if open == 0 {
                to = n;
                if *i >= before {
                    break;
                }
            }
            match scene.items.get(*i as usize) {
                Some(Item::Push(_)) => open += 1,
                Some(Item::Pop) => open -= 1,
                _ => {}
            }
            if open == 0 {
                to = n + 1;
            }
        }
        add(false, seen[done..to].to_vec());
        let end = (end as usize).clamp(above, scene.fixed.len());
        add(true, (above as u32..end as u32).collect());
        (done, above) = (to, end);
    }
    add(false, seen[done..].to_vec());
    if window.fixed {
        add(true, (above as u32..scene.fixed.len() as u32).collect());
    }
    out
}

/// Makes rows of amounts soft. There must be room around what is in them.
pub(crate) fn soft(amounts: &mut Vec<u8>, wide: usize, sigma: f32) {
    let high = amounts.len() / wide.max(1);
    let mut m = Mask {
        area: Area::new(0, 0, wide as i32, high as i32),
        pixels: std::mem::take(amounts),
    };
    blur::soften_any(&mut m, sigma);
    *amounts = m.pixels;
}
/// How far something soft reaches beyond its edge.
pub(crate) fn soft_reach(sigma: f32) -> i32 {
    shadow::reach(sigma)
}

/// Paints what of the scene is in the window.
pub fn raster(scene: &Scene, fonts: &FontBook, window: Window) -> Pixels {
    Painter::new().paint(scene, &Bands::of(scene), fonts, window)
}

/// How far text has to be from what is behind it, and how far a fine line,
/// to be told apart on a panel of 16 greys.
const TEXT_APART: i32 = 68;
const LINE_APART: i32 = 34;
/// Lines up to this many CSS pixels count as fine.
const FINE: f32 = 2.0;
/// What is further than this many pixels from the screen has no part in what
/// spreads into it.
const FAR: i32 = 400;
/// The same for what casts a shadow somewhere else.
const AWAY: i32 = 1 << 14;
/// Tiles and masks further inside of each other than this are left out.
const DEEP: usize = 8;

/// How often a pixel could be painted in the time it takes to make it soft, and
/// to find it in a layer that is turned.
const SOFT: u64 = 8;
const TURNED: u64 = 12;
/// The same for finding the color of one in a gradient or in a shadow, and for
/// one that an outline goes through.
const SHADED: u64 = 4;
const OUTLINED: u64 = 16;

/// A painting that is under way.
struct Job<'a, const N: usize> {
    painter: &'a mut Painter,
    fonts: &'a FontBook,
    /// The screen and the layers that are open on it.
    sheets: Vec<Surface<N>>,
    /// How many tiles and masks are inside of each other.
    deep: usize,
    /// The part of the page on the screen, for what sticks to its edges.
    seen: Option<[f32; 2]>,
    /// How many bytes more there may be in layers.
    room: usize,
    /// How many pixels have been gone over, beside those painted on the layers
    /// that are still there, and how many may be.
    work: u64,
    most: u64,
    /// Whether nobody wants the picture any more, at how much work that was
    /// asked last, and whether it was so.
    is_over: &'a dyn Fn() -> bool,
    asked: u64,
    is_stopped: bool,
    /// Whether boxes were left out for being behind too many others.
    is_deep: bool,
}

/// What is around the things that are painted.
struct Frame<'a> {
    space: Space,
    clip: Clip,
    /// What to do with the pixels of the layer when it ends.
    end: Option<End<'a>>,
}
type Turn = ([f32; 6], Option<Lean>);
struct End<'a> {
    layer: &'a Layer,
    /// From its own pixels to those of the screen, if it is turned.
    turn: Option<Turn>,
}

impl<const N: usize> Job<'_, N> {
    fn sheet(&mut self) -> &mut Surface<N> {
        self.sheets.last_mut().expect("the screen is always there")
    }
    /// Begins to paint on pixels of their own, if there is room for them.
    fn begin(&mut self, area: Area) -> bool {
        let Some(left) = self.room.checked_sub(Surface::<N>::bytes(&area)) else {
            return false;
        };
        // It is cleared first and laid where it belongs in the end.
        self.work += 2 * area.pixels() as u64;
        self.room = left;
        self.sheets.push(Surface::clear(area));
        true
    }
    fn finish(&mut self) -> Option<Surface<N>> {
        // The first one is the screen.
        let s = (self.sheets.len() > 1).then(|| self.sheets.pop())??;
        self.room += Surface::<N>::bytes(&s.area);
        self.work += s.work;
        Some(s)
    }
    /// Whether the screen has been painted over so often that nobody should
    /// wait for more of it.
    fn is_enough(&self) -> bool {
        self.done() > self.most
    }
    /// Counts what is done to the pixels of an area beside painting them.
    fn looked_at(&mut self, area: &Area, each: u64) {
        self.work += area.pixels() as u64 * each;
    }
    fn done(&self) -> u64 {
        self.work + self.sheets.iter().map(|s| s.work).sum::<u64>()
    }
    /// Asks whether to go on, but not for every little thing.
    fn is_stopped(&mut self) -> bool {
        // Even what paints nothing takes a moment.
        self.work += 200;
        let done = self.done();
        if !self.is_stopped && done >= self.asked + (1 << 20) {
            self.asked = done;
            self.is_stopped = (self.is_over)();
        }
        self.is_stopped
    }

    fn items<'i>(&mut self, items: impl Iterator<Item = &'i Item>, space: Space, clip: Clip) {
        let items: Vec<&Item> = items.collect();
        let (seen, is_deep) = match self.painter.is_thorough {
            true => (Vec::new(), false),
            false => budget::seen(&items, &space, &clip.area.and(&self.sheet().area)),
        };
        self.is_deep |= is_deep;
        let mut frames: Vec<Frame<'i>> = Vec::new();
        let (mut space, mut clip) = (space, clip);
        // How many layers are open that nothing is seen of.
        let mut hidden = 0;
        for (n, &item) in items.iter().enumerate() {
            let Some(near) = seen.get(n).copied().unwrap_or(Some(clip.area)) else {
                continue;
            };
            if self.is_stopped() {
                return;
            }
            match item {
                Item::Push(_) if hidden > 0 => hidden += 1,
                Item::Pop if hidden > 0 => hidden -= 1,
                _ if hidden > 0 => {}
                Item::Push(layer) => {
                    let Some(next) = self.open(layer, &items[n + 1..], &space, &clip) else {
                        hidden = 1;
                        continue;
                    };
                    let now = Frame {
                        space: std::mem::replace(&mut space, next.space),
                        clip: std::mem::replace(&mut clip, next.clip),
                        end: next.end,
                    };
                    frames.push(now);
                }
                Item::Pop => {
                    let Some(f) = frames.pop() else { continue };
                    if let Some(end) = f.end {
                        self.end(&end, &space, &f.clip);
                    }
                    (space, clip) = (f.space, f.clip);
                }
                _ => self.item(item, &near, &space, &clip),
            }
        }
        // Layers that nobody closed end here.
        while let Some(f) = frames.pop() {
            if let Some(end) = f.end {
                self.end(&end, &space, &f.clip);
            }
            space = f.space;
        }
    }

    /// Begins a layer. `None` if nothing of it can be seen.
    fn open<'l>(
        &mut self,
        layer: &'l Layer,
        within: &[&Item],
        space: &Space,
        clip: &Clip,
    ) -> Option<Frame<'l>> {
        if layer.opacity.is_some_and(|o| o <= 0.0) {
            return None;
        }
        let own = layer.opacity.is_some_and(|o| o < 1.0)
            || layer.filter.is_some_and(|f| changes::<N>(&f))
            || layer.shadow.is_some()
            || layer.tint.as_ref().is_some_and(|t| tints::<N>(t))
            || layer.blur > 0.0
            || layer.mask.is_some()
            || layer.apart
            || layer.blend != Blend::Normal;
        // Of layers that others are seen through only the words are left when
        // the screen has been painted over so often.
        let is_enough = self.is_enough();
        if is_enough && !budget::has_more(within.iter().copied(), own) {
            return None;
        }
        let mut turn = None;
        let mut next = *space;
        let mut inner = clip.clone();
        if let Some((s, [top, bottom])) = layer.stick.zip(self.seen) {
            next.moved[1] += (s.moved(top, bottom) * next.scale[1]).round();
        }
        let space = &{ next };
        if let Some(m) = &layer.matrix {
            if let Some(s) = space.with(m).filter(|_| layer.lean.is_none()) {
                next = s;
            } else {
                // What spreads does so as far to all sides.
                let is_even = layer.blur > 0.0 || layer.shadow.is_some();
                let (s, t, area) = own_space(m, layer.lean.as_ref(), is_even, space, &clip.area)?;
                let lean = layer.lean.map(|l| l.times(s.scale));
                (next, turn) = (s, Some((t, lean)));
                inner = Clip {
                    area,
                    all: area,
                    shapes: Vec::new(),
                };
            }
        }
        let is_all = self.painter.is_thorough;
        if let Some(by) = small_side(layer, &next).filter(|_| !is_all) {
            let k = by as f32;
            let moved = next.moved;
            next = Space {
                scale: next.scale.map(|s| s / k),
                moved: [0.0; 2],
            };
            let is_turned = turn.is_some();
            let (t, lean) = turn.unwrap_or(([1.0, 0.0, 0.0, 1.0, moved[0], moved[1]], None));
            turn = Some(([t[0] * k, t[1] * k, t[2] * k, t[3] * k, t[4], t[5]], lean));
            // Those of a layer that is turned are counted from its corner.
            let from = if is_turned { [0.0; 2] } else { moved };
            let a = inner.area;
            let low = |v: i32, m: f32| whole(((v as f32 - m) / k).floor()) - 1;
            let high = |v: i32, m: f32| whole(((v as f32 - m) / k).ceil()) + 1;
            let area = Area::new(
                low(a.left, from[0]),
                low(a.top, from[1]),
                high(a.right, from[0]),
                high(a.bottom, from[1]),
            );
            inner = Clip {
                area,
                all: area,
                shapes: Vec::new(),
            };
        }
        // What spreads is not cut before it has, and what is next to the area
        // reaches into it.
        let mut far = 0;
        // Where a shadow falls, which may be far from what casts it.
        let mut falls = [0; 2];
        if layer.blur > 0.0 {
            far = shadow::reach(layer.blur * next.even()) + 1;
        }
        if let Some(s) = &layer.shadow {
            let s = Fallen::new(s, &next);
            far = far.saturating_add(shadow::reach(s.sigma));
            // All between the two takes room, unless it is known where the
            // things are.
            let is_known = extent(within.iter().copied(), &next, false).is_some();
            let most = if is_known { AWAY } else { FAR };
            falls = s.by.map(|by| by.clamp(-most, most));
        }
        // Not further than this, as nobody would see it.
        let far = far.min(FAR);
        if far > 0 || falls != [0; 2] {
            let [x, y] = falls;
            let from = |a: Area| a.with(&a.moved(-x, -y)).grown(far);
            inner = Clip {
                area: from(inner.area),
                all: from(inner.all),
                shapes: Vec::new(),
            };
        }
        if let Some(shape) = &layer.clip {
            let round = Round::new(shape, &next);
            inner.area = inner.area.and(&round.area);
            inner.all = inner.all.and(&round.area);
            if !round.is_square_in(&inner.area) {
                let c = round.cover(inner.area);
                inner.cut(c.spans());
            }
        }
        if let Some(points) = &layer.corners {
            let mut c = Cover::new(inner.area);
            if layer.is_odd {
                c.count_rounds();
            }
            let points: Vec<_> = points.iter().map(|&p| next.point(p)).collect();
            c.polygon(&points);
            inner.cut(c.spans());
        }
        if inner.area.is_empty() {
            return None;
        }
        let own = own || turn.is_some();
        if own {
            // Most layers are small, and the pixels of the rest of the screen
            // would be cleared and laid for nothing.
            if let Some(area) = extent(within.iter().copied(), &next, is_enough) {
                let area = match area.is_empty() {
                    true => area,
                    false => area.with(&area.moved(falls[0], falls[1])).grown(far),
                };
                inner.area = inner.area.and(&area);
                inner.all = inner.all.and(&area);
                if inner.area.is_empty() {
                    return None;
                }
            }
        }
        // Without room for it a layer is painted as if it were none, unless its
        // pixels are of no use where they are.
        let begun = own && self.begin(inner.area);
        if turn.is_some() && !begun {
            return None;
        }
        Some(Frame {
            space: next,
            clip: inner,
            end: begun.then_some(End { layer, turn }),
        })
    }
    /// Puts a layer that is done onto what is behind it.
    fn end(&mut self, end: &End<'_>, space: &Space, clip: &Clip) {
        let Some(mut top) = self.finish() else {
            return;
        };
        let layer = end.layer;
        // A page may have thousands of layers with nothing in them on this
        // screen, and each would be gone through pixel by pixel.
        let may_be_empty = !matches!(layer.blend, Blend::Keep | Blend::Beyond);
        let sigma = layer.blur * space.even();
        let is_lost = layer.blur > 0.0 && blur::is_lost(top.laid.pixels(), sigma);
        if (top.laid.is_empty() || is_lost) && may_be_empty {
            return;
        }
        if let Some(f) = &layer.filter {
            filter(&mut top, f);
        }
        if layer.blur > 0.0 {
            self.looked_at(&top.area, SOFT);
            top = blurred(&top, top.area, sigma, false);
        }
        if let Some(t) = layer.tint.as_ref().filter(|t| tints::<N>(t)) {
            self.looked_at(&top.area, SOFT);
            tinted(&mut top, t);
        }
        if let Some(s) = &layer.shadow {
            self.looked_at(&top.area, SOFT);
            fall(&mut top, &Fallen::new(s, space));
        }
        let masked = layer.mask.as_ref().filter(|_| self.begin(top.area));
        if let Some(mask) = masked {
            let all = Clip {
                area: top.area,
                all: top.area,
                shapes: Vec::new(),
            };
            self.inner(mask, *space, all);
            let mask = self.finish().and_then(|m| m.alpha).unwrap_or_default();
            let mut gaps = Vec::new();
            let alpha = top.alpha.as_mut().unwrap_or(&mut gaps);
            let mut alpha = alpha.iter_mut();
            for (c, &m) in top.color.iter_mut().zip(&mask) {
                let a = alpha.next();
                if m == 255 {
                    continue;
                }
                *c = c.map(|c| of(c, m));
                if let Some(a) = a {
                    *a = of(*a, m);
                }
            }
        }
        let spreads = layer.blur > 0.0 || layer.shadow.is_some();
        let mut seen = top.laid;
        if spreads {
            seen = top.covered();
            if seen.is_empty() && may_be_empty {
                return;
            }
            // Between two pixels there is something of both.
            seen = seen.grown(1).and(&top.area);
        }
        if let Some((m, lean)) = &end.turn {
            // Each word of a text that runs down is turned by itself.
            let within = match reached(&seen, m, lean.as_ref()) {
                Some(area) => clip.area.and(&area),
                None => clip.area,
            };
            self.looked_at(&within, TURNED);
            top = match m {
                &[k, 0.0, 0.0, l, x, y] if k == l && k > 1.0 && lean.is_none() => {
                    enlarged(&top, k, [x, y], &within)
                }
                _ => turned(&top, m, lean.as_ref(), &within),
            };
            seen = top.area;
        }
        if layer.blend.is_of_masks() {
            return self.sheet().thinned(&top, layer.blend);
        }
        let opacity = layer.opacity.unwrap_or(1.0).clamp(0.0, 1.0);
        let amount = (opacity * 255.0 + 0.5) as u8;
        let under = self.sheet();
        let count = seen.width();
        for y in seen.top..seen.bottom {
            let at = top.at(seen.left, y);
            // Much of most layers is empty.
            let (mut from, mut to) = (0, count);
            if let Some(a) = &top.alpha {
                let row = &a[at..at + count];
                let Some(first) = row.iter().position(|a| *a > 0) else {
                    continue;
                };
                let last = row.iter().rposition(|a| *a > 0);
                (from, to) = (first, last.map_or(count, |l| l + 1));
            }
            let (at, count) = (at + from, to - from);
            let left = seen.left + from as i32;
            let alpha = top.alpha.as_ref().map(|a| &a[at..at + count]);
            let color = &mut top.color[at..at + count];
            if layer.blend == Blend::PlusLighter {
                under.add(clip, [left, y], amount, color, alpha);
                continue;
            }
            if layer.blend != Blend::Normal && y >= under.area.top && y < under.area.bottom {
                // Most pixels are as the one before them, and the sums are long.
                let mut last = ([0; N], 0, [0; N], 0);
                let mut mixed = last.0;
                // Where nothing is behind it, it stays as it is, and that is
                // so for all of a picture that is the first in its layer.
                let from = (under.area.left - left).clamp(0, count as i32);
                let to = (under.area.right - left).clamp(from, count as i32);
                let row = if from < to {
                    under.at(left + from, y)
                } else {
                    0
                };
                let (from, to) = (from as usize, to as usize);
                let behind = under.alpha.as_ref();
                let is_alone = behind.is_some_and(|b| is_all(&b[row..row + to - from], 0));
                let all = if is_alone { from..from } else { from..to };
                for i in all {
                    let c = &mut color[i];
                    let n = row + i - from;
                    let back = under.alpha.as_ref().map_or(255, |b| b[n]);
                    let own = alpha.map_or(255, |a| a[i]);
                    let now = (*c, own, under.color[n], back);
                    if now != last {
                        last = now;
                        mixed = layer.blend.over(*c, own, under.color[n], back);
                    }
                    *c = mixed;
                }
            }
            under.lay(
                clip,
                [left, y],
                count as i32,
                Amount::Even(amount),
                Paint::Each(color, alpha),
            );
        }
    }
    /// Things within a thing. They are not so deep in any page that this
    /// would be too much.
    fn inner(&mut self, items: &[Item], space: Space, clip: Clip) {
        if self.deep < DEEP {
            self.deep += 1;
            self.items(items.iter(), space, clip);
            self.deep -= 1;
        }
    }

    fn item(&mut self, item: &Item, near: &Area, space: &Space, clip: &Clip) {
        let Some(b) = bounds(item) else { return };
        // A page can get to numbers that are none by its own sums.
        if !b.at.iter().chain(&b.size).all(|v| v.is_finite())
            || !self.sheet().sees(clip, space.around(&b))
        {
            return;
        }
        if self.is_enough() && budget::is_see_through(item) {
            return;
        }
        match item {
            Item::Fill { shape, brush } => self.fill(shape, brush, near, space, clip),
            Item::Border {
                shape,
                widths,
                styles,
                colors,
            } => self.border(shape, widths, styles, colors, near, space, clip),
            Item::Shadow {
                shape,
                offset,
                blur,
                spread,
                color,
                inset,
            } => {
                let s = Cast {
                    offset: *offset,
                    blur: *blur,
                    spread: *spread,
                    color: *color,
                };
                if *inset {
                    self.inner_shadow(shape, &s, space, clip);
                } else {
                    self.shadow(shape, &s, space, clip);
                }
            }
            Item::Glass {
                shape,
                blur,
                filter,
                tint,
                through,
            } => self.glass(
                shape,
                *blur,
                (filter, tint.as_deref()),
                *through,
                space,
                clip,
            ),
            Item::Text(run) => self.text(&run.letters(), space, clip),
            Item::Lines(all) => {
                let sheet = self.sheet();
                let (top, bottom) = (sheet.area.top as f32, sheet.area.bottom as f32);
                let far = all.reach() * space.scale[1].abs() + 2.0;
                let is_near = |at: [f32; 2]| {
                    let y = space.y(at[1]);
                    y + far >= top && y - far <= bottom
                };
                all.each(is_near, |l| self.text(l, space, clip));
            }
            Item::Line {
                from,
                length,
                thickness,
                style,
                color,
            } => self.line(*from, *length, *thickness, *style, *color, space, clip),
            Item::Strokes(s) => {
                let sheet = self.sheet();
                let (top, bottom) = (sheet.area.top as f32, sheet.area.bottom as f32);
                let far = (s.thickness * 4.0 + 2.0) * space.scale[1].abs() + 2.0;
                for &(from, length) in &s.lines {
                    let y = space.y(from[1]);
                    if y + far >= top && y - far <= bottom {
                        self.line(from, length, s.thickness, s.style, s.color, space, clip);
                    }
                }
            }
            Item::Image {
                image,
                to,
                shown,
                repeats,
                pixelated,
            } => self.image(image, to, shown, *repeats, *pixelated, space, clip),
            Item::Drawing { svg, to, shown } => self.drawing(svg, to, shown, space, clip),
            Item::Tiles {
                items,
                tile,
                step,
                shown,
            } => self.tiles(items, tile, *step, shown, space, clip),
            Item::Push(_) | Item::Pop => {}
        }
    }

    /// Paints evenly what a shape covers.
    fn cover(&mut self, c: Cover, clip: &Clip, ink: Ink<N>) {
        self.work += c.length() as u64 * OUTLINED;
        let sheet = self.sheet();
        c.each(|y, x, count, amount| {
            sheet.lay(clip, [x, y], count, Amount::Even(amount), Paint::Even(ink));
        });
    }

    fn fill(&mut self, shape: &Shape, brush: &Brush, near: &Area, space: &Space, clip: &Clip) {
        let round = Round::new(shape, space);
        let seen = clip.within(near);
        if let Brush::Solid(color) | Brush::Film(_, color) = brush {
            let mut ink: Ink<N> = (*color).into();
            let [w, h] = shape.rect.size;
            if (w.min(h) <= FINE) && w.max(h) >= 8.0 {
                ink = self.apart(ink, round.area, LINE_APART);
            }
            if round.is_square() {
                self.sheet().fill(&seen, round.area, ink);
            } else {
                self.cover(round.cover(clip.area), &seen, ink);
            }
            return;
        }
        let Some(mut g) = Gradient::<N>::new(brush, *space) else {
            return;
        };
        let within = inside_of(&round, clip).within(near);
        let area = within.area.and(&self.sheet().area);
        self.looked_at(&area, SHADED);
        let (mut color, mut alpha) = (Vec::new(), Vec::new());
        for y in area.top..area.bottom {
            if y == area.top || !g.is_same_in_each_row() {
                g.row(area.left, y, &mut color, &mut alpha, area.width());
            }
            let paint = Paint::Each(&color, g.is_clear().then_some(&alpha[..]));
            let count = area.width() as i32;
            self.sheet()
                .lay(&within, [area.left, y], count, Amount::Even(255), paint);
        }
    }

    fn border(
        &mut self,
        shape: &Shape,
        widths: &[f32; 4],
        styles: &[LineStyle; 4],
        colors: &[Color; 4],
        near: &Area,
        space: &Space,
        clip: &Clip,
    ) {
        let fine = widths.iter().all(|&w| w <= FINE);
        let seen = clip.within(near);
        // Each dash takes as long as a whole box.
        let mut styles = *styles;
        if self.is_enough() {
            styles = styles.map(|s| match s {
                LineStyle::None => s,
                _ => LineStyle::Solid,
            });
        }
        let styles = &styles;
        for part in border::parts(shape, space, widths, styles, colors, clip.area) {
            let mut ink: Ink<N> = part.color.into();
            match part.what {
                What::Areas(areas) => {
                    for a in areas {
                        if fine {
                            ink = self.apart(part.color.into(), a, LINE_APART);
                        }
                        self.sheet().fill(&seen, a, ink);
                    }
                }
                What::Cover(c) => {
                    if fine {
                        ink = self.apart(ink, space.snap(&shape.rect), LINE_APART);
                    }
                    self.cover(c, &seen, ink);
                }
            }
        }
    }

    /// What is there already, as it is seen through a box.
    fn glass(
        &mut self,
        shape: &Shape,
        sigma: f32,
        (amounts, tint): (&[f32; 4], Option<&[Tint]>),
        through: bool,
        space: &Space,
        clip: &Clip,
    ) {
        let round = Round::new(shape, space);
        // Which of the sheets is behind it.
        let behind = (self.sheets.len() - 1).saturating_sub(usize::from(through));
        let area = round.area.and(&clip.area).and(&self.sheet().area);
        let area = area.and(&self.sheets[behind].area);
        let Some(left) = self.room.checked_sub(Surface::<N>::bytes(&area)) else {
            return;
        };
        if area.is_empty() {
            return;
        }
        self.room = left;
        let mut clip = clip.clone();
        if !round.is_square_in(&area) {
            clip.cut(round.cover(area).spans());
        }
        self.looked_at(&area, SOFT);
        let mut seen = blurred(&self.sheets[behind], area, sigma * space.even(), true);
        filter(&mut seen, amounts);
        if let Some(t) = tint.filter(|t| tints::<N>(t)) {
            self.looked_at(&area, SOFT);
            tinted(&mut seen, t);
        }
        let wide = area.width();
        for (n, y) in (area.top..area.bottom).enumerate() {
            let row = n * wide..(n + 1) * wide;
            let alpha = seen.alpha.as_ref().map(|a| &a[row.clone()]);
            let paint = Paint::Each(&seen.color[row], alpha);
            let at = [area.left, y];
            self.sheet()
                .lay(&clip, at, wide as i32, Amount::Even(255), paint);
        }
        self.room += Surface::<N>::bytes(&area);
    }
    fn shadow(&mut self, shape: &Shape, s: &Cast, space: &Space, clip: &Clip) {
        let own = Round::new(shape, space);
        let k = space.even();
        let by = s.spread * k;
        let [dx, dy] = [s.offset[0] * space.scale[0], s.offset[1] * space.scale[1]];
        let edge = own.inside([-by.round(); 4]);
        let area = Area::new(
            whole(edge.sides[3]),
            whole(edge.sides[0]),
            whole(edge.sides[1]),
            whole(edge.sides[2]),
        )
        .moved(whole(dx.round()), whole(dy.round()));
        if area.is_empty() {
            return;
        }
        let round = Round {
            area,
            radii: edge.radii,
            bends: edge.bends,
        }
        .fitting();
        let ink: Ink<N> = s.color.into();
        // Nothing of it is seen through the box itself.
        let hole = own.cover(clip.area).spans();
        let soft = Soft::new(&round, s.blur * k / 2.0, &clip.all);
        let seen = soft.area.and(&clip.area);
        self.looked_at(&seen, SHADED);
        let mut row = vec![0; seen.width()];
        // Beside the box there may be something, and in its corners.
        let most = own.radii.iter().map(|r| r[0].ceil() as i32).max();
        let corner = most.unwrap_or(0);
        for y in seen.top..seen.bottom {
            let beside = (own.area.top..own.area.bottom).contains(&y);
            let (left, right) = (own.area.left + corner, own.area.right - corner);
            let parts = if beside && left < right {
                [(seen.left, left), (right, seen.right)]
            } else {
                [(seen.left, seen.right), (0, 0)]
            };
            for (from, to) in parts {
                let (from, to) = (from.max(seen.left), to.min(seen.right));
                if from >= to {
                    continue;
                }
                let row = &mut row[..(to - from) as usize];
                soft.row(from, y, row);
                hole.leave(y, from, row);
                self.sheet().lay(
                    clip,
                    [from, y],
                    to - from,
                    Amount::Each(row),
                    Paint::Even(ink),
                );
            }
        }
    }
    fn inner_shadow(&mut self, shape: &Shape, s: &Cast, space: &Space, clip: &Clip) {
        let own = Round::new(shape, space);
        let k = space.even();
        let [dx, dy] = [s.offset[0] * space.scale[0], s.offset[1] * space.scale[1]];
        let edge = own.inside([(s.spread * k).round(); 4]);
        let round = Round {
            area: Area::new(
                whole(edge.sides[3]),
                whole(edge.sides[0]),
                whole(edge.sides[1]),
                whole(edge.sides[2]),
            )
            .moved(whole(dx.round()), whole(dy.round())),
            radii: edge.radii,
            bends: edge.bends,
        }
        .fitting();
        let ink: Ink<N> = s.color.into();
        let within = inside_of(&own, clip);
        let soft =
            (!round.area.is_empty()).then(|| Soft::new(&round, s.blur * k / 2.0, &within.all));
        let seen = within.area;
        self.looked_at(&seen, SHADED);
        let mut row = vec![0; seen.width()];
        for y in seen.top..seen.bottom {
            if let Some(soft) = &soft {
                soft.row(seen.left, y, &mut row);
            }
            row.iter_mut().for_each(|v| *v = 255 - *v);
            let count = row.len() as i32;
            self.sheet().lay(
                &within,
                [seen.left, y],
                count,
                Amount::Each(&row),
                Paint::Even(ink),
            );
            if soft.is_none() {
                row.fill(0);
            }
        }
    }

    fn text(&mut self, run: &Letters, space: &Space, clip: &Clip) {
        let ink: Ink<N> = run.color.into();
        if ink.alpha == 0 || run.glyphs.is_empty() {
            return;
        }
        // Letters that were kept from a screen before are painted in another way
        // than others, and still a screen has to come out alike each time.
        let work = self.sheet().work;
        self.letters(run, ink, space, clip);
        self.sheet().work = work;
        let size = (run.size * space.even()).clamp(1.0, 1e4) as u64;
        self.work += run.glyphs.len() as u64 * size * size / 2;
    }
    fn letters(&mut self, run: &Letters, ink: Ink<N>, space: &Space, clip: &Clip) {
        let size = [run.size * space.scale[0], run.size * space.scale[1]];
        let base = space.y(run.at[1]).round();
        let place = |at: [f32; 2]| {
            (
                space.x(run.at[0] + at[0]),
                base + (at[1] * space.scale[1]).round(),
            )
        };
        if run.blur > 0.0 {
            return self.soft_text(run, ink, size, &place, space, clip);
        }
        let first = place(run.glyphs[0].at);
        let last = place(run.glyphs[run.glyphs.len() - 1].at);
        let ink = if run.edged {
            ink
        } else {
            self.apart(
                ink,
                Area::new(
                    whole(first.0.min(last.0)),
                    whole(base - size[1] * 0.4),
                    whole(first.0.max(last.0) + size[0] * 0.5),
                    whole(base),
                ),
                TEXT_APART,
            )
        };
        let Job {
            painter,
            sheets,
            fonts,
            ..
        } = self;
        let sheet = sheets.last_mut().expect("the screen is always there");
        let area = sheet.area.and(&clip.area);
        let stroke = run.stroke * space.even();
        let even = (size[0] - size[1]).abs() < 0.01 && size[1] <= glyphs::LARGE && stroke == 0.0;
        // Letters that are not kept go straight to where they belong.
        let draw = |sheet: &mut Surface<N>, x: f32, y: f32, id: u16| {
            let letter = Letter {
                face: run.face,
                id,
                size,
                at: [x, y],
                bold: run.fake_bold,
                slanted: run.fake_italic,
                stroke,
            };
            if let Some((c, _)) = letter.cover(fonts, Some(area)) {
                c.each(|y, x, count, amount| {
                    sheet.lay(clip, [x, y], count, Amount::Even(amount), Paint::Even(ink));
                });
            }
        };
        for g in run.glyphs.iter() {
            let (x, y) = place(g.at);
            if x > area.right as f32 + size[0] || x < area.left as f32 - 4.0 * size[0] {
                continue;
            }
            if !even {
                draw(sheet, x, y, g.id);
                continue;
            }
            let quarters = whole((x * 4.0).round());
            let key = Key {
                face: run.face,
                id: g.id,
                size: size[1].to_bits(),
                quarter: quarters.rem_euclid(4) as u8,
                bold: run.fake_bold,
                slanted: run.fake_italic,
                ground: Ground::of(light(ink.color)),
            };
            let Some(slot) = painter.glyphs.get(fonts, key) else {
                draw(sheet, x, y, g.id);
                continue;
            };
            let left = quarters.div_euclid(4) + i32::from(slot.left);
            let top = whole(y) + i32::from(slot.top);
            for i in 0..usize::from(slot.height) {
                sheet.lay(
                    clip,
                    [left, top + i as i32],
                    i32::from(slot.width),
                    Amount::Each(painter.glyphs.row(&slot, i)),
                    Paint::Even(ink),
                );
            }
        }
    }
    /// The soft shadow of text.
    fn soft_text(
        &mut self,
        run: &Letters,
        ink: Ink<N>,
        size: [f32; 2],
        place: &dyn Fn([f32; 2]) -> (f32, f32),
        space: &Space,
        clip: &Clip,
    ) {
        let sigma = run.blur * space.even() / 2.0;
        let far = shadow::reach(sigma);
        let Some(b) = around(run) else {
            return;
        };
        let area = space.around(&b).and(&clip.area.grown(far));
        if area.is_empty() || !shadow::has_room(area.pixels()) {
            return;
        }
        self.looked_at(&area, SOFT);
        let mut mask = Mask {
            area,
            pixels: vec![0; area.pixels()],
        };
        for g in run.glyphs.iter() {
            let (x, y) = place(g.at);
            let letter = Letter {
                face: run.face,
                id: g.id,
                size,
                at: [x, y],
                bold: run.fake_bold,
                slanted: run.fake_italic,
                stroke: run.stroke * space.even(),
            };
            if let Some((c, _)) = letter.cover(self.fonts, Some(area)) {
                shadow::fill(&mut mask, c);
            }
        }
        blur::soften(&mut mask, sigma);
        for (y, row) in (area.top..).zip(mask.pixels.chunks_exact(area.width())) {
            self.sheet().lay(
                clip,
                [area.left, y],
                row.len() as i32,
                Amount::Each(row),
                Paint::Even(ink),
            );
        }
    }

    fn line(
        &mut self,
        from: [f32; 2],
        length: f32,
        thickness: f32,
        style: LineStyle,
        color: Color,
        space: &Space,
        clip: &Clip,
    ) {
        let high = whole((thickness * space.scale[1]).round()).clamp(1, 4096);
        let area = Area {
            bottom: 0,
            ..space.snap(&Rect {
                at: from,
                size: [length, 0.0],
            })
        };
        let area = Area::new(area.left, area.top, area.right, area.top + high);
        let ink = self.apart(color.into(), area.moved(0, high + 1), LINE_APART);
        match style {
            LineStyle::None => {}
            LineStyle::Double => {
                self.sheet().fill(clip, area, ink);
                self.sheet().fill(clip, area.moved(0, high + 1), ink);
            }
            LineStyle::Dashed | LineStyle::Dotted => {
                let mut c = Cover::new(area.and(&clip.area));
                let y = area.top as f32 + high as f32 / 2.0;
                let way = [[area.left as f32, y], [area.right as f32, y]];
                let dots = style == LineStyle::Dotted;
                broken(&mut c, &way, high as f32, dots, Ends::Whole);
                self.cover(c, clip, ink);
            }
            LineStyle::Wavy => self.wave(area, ink, space.even(), clip),
            _ => self.sheet().fill(clip, area, ink),
        }
    }
    /// A line that goes up and down, as under a word that is spelled wrong.
    fn wave(&mut self, area: Area, ink: Ink<N>, scale: f32, clip: &Clip) {
        let thick = area.height() as f32;
        // Far enough down for its upper bows not to touch the letters.
        let tall = 0.85 * thick + 0.45 * scale;
        let long = 4.0 * thick + 1.5 * scale;
        let middle = area.top as f32 + thick / 2.0 + tall;
        let turn = std::f32::consts::TAU / long;
        for x in area.left.max(clip.area.left)..area.right.min(clip.area.right) {
            let at = (x - area.left) as f32 + 0.5;
            let y = middle + tall * (at * turn).sin();
            let steep = tall * turn * (at * turn).cos();
            // Where it climbs, a column goes through more of it.
            let half = thick / 2.0 * (1.0 + steep * steep).sqrt();
            let (from, to) = (y - half, y + half);
            let (above, below) = (whole(from.floor()), whole(to.ceil()));
            for row in above.max(clip.area.top)..below.min(clip.area.bottom) {
                let part = to.min(row as f32 + 1.0) - from.max(row as f32);
                let amount = (part.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
                self.sheet()
                    .lay(clip, [x, row], 1, Amount::Even(amount), Paint::Even(ink));
            }
        }
    }

    fn image(
        &mut self,
        image: &Image,
        to: &Rect,
        shown: &Shape,
        repeats: [bool; 2],
        pixelated: bool,
        space: &Space,
        clip: &Clip,
    ) {
        let step = [0, 1].map(|i| if repeats[i] { to.size[i] } else { 0.0 });
        self.repeated(to, step, shown, space, clip, |job, area, [all, seen]| {
            // Its pixels are those of the screen, whatever is around them.
            if image.size == [area.width() as u32, area.height() as u32] {
                return Patch::scaled(image, area, seen, pixelated);
            }
            let (kept, seen) = (&mut job.painter.kept, all);
            let Some(key) = kept.key::<N>(image, area, seen, pixelated) else {
                return Patch::scaled(image, area, seen, pixelated);
            };
            if let Some(p) = kept.find(&key, seen) {
                return Some(p);
            }
            let p = Patch::scaled(image, area, seen, pixelated)?;
            kept.add(key, &p);
            Some(p)
        });
    }
    fn drawing(&mut self, svg: &Rc<str>, to: &Rect, shown: &Shape, space: &Space, clip: &Clip) {
        self.repeated(to, [0.0; 2], shown, space, clip, |job, area, [seen, _]| {
            let size = [area.width() as u32, area.height() as u32];
            let part = seen.moved(-area.left, -area.top);
            let key = kept::Key::of_drawing::<N>(svg, area, seen);
            let have = key.as_ref().and_then(|k| job.painter.kept.find(k, seen));
            if have.is_some() {
                return have;
            }
            let rgba = job.painter.drawings.as_ref()?.draw(svg, size, part)?;
            let p = Patch::from_rgba(seen, &rgba)?;
            if let Some(key) = key {
                job.painter.kept.add(key, &p);
            }
            Some(p)
        });
    }
    fn tiles(
        &mut self,
        items: &Rc<[Item]>,
        tile: &Rect,
        step: [f32; 2],
        shown: &Shape,
        space: &Space,
        clip: &Clip,
    ) {
        self.repeated(tile, step, shown, space, clip, |job, area, [seen, _]| {
            if !job.begin(seen) {
                return None;
            }
            let mut inner = *space;
            // The tile stands on whole pixels, so that all of them are alike.
            inner.moved[0] += area.left as f32 - space.x(tile.at[0]);
            inner.moved[1] += area.top as f32 - space.y(tile.at[1]);
            let all = Clip {
                area: seen,
                all: seen,
                shapes: Vec::new(),
            };
            job.inner(items, inner, all);
            let s = job.finish()?;
            Some(Patch::new(seen, s.color, s.alpha))
        });
    }
    /// Paints the same pixels again at every step within a shape. `make` is
    /// told where a tile goes and which part of that is in the window, and which
    /// is needed. It may give either of them.
    fn repeated(
        &mut self,
        tile: &Rect,
        step: [f32; 2],
        shown: &Shape,
        space: &Space,
        clip: &Clip,
        mut make: impl FnMut(&mut Self, Area, [Area; 2]) -> Option<Patch<N>>,
    ) {
        let within = inside_of(&Round::new(shown, space), clip);
        let seen = within.area.and(&self.sheet().area);
        let is_there = tile.size[0] > 0.0 && tile.size[1] > 0.0;
        if seen.is_empty() || !is_there {
            return;
        }
        let first = space.snap(tile);
        let steps = [step[0] * space.scale[0], step[1] * space.scale[1]];
        // The numbers of the tiles that reach into what is seen.
        let numbers = |step: f32, from: i32, to: i32, low: i32, high: i32| {
            // Tiles of less than a pixel are none that anyone can tell apart.
            if step < 0.5 {
                return 0..1;
            }
            let a = ((low - to) as f32 / step).floor() as i32;
            let b = ((high - from) as f32 / step).ceil() as i32;
            a..b + 1
        };
        // How it is done goes by all of the window, or a part of it would not
        // look the same.
        let all = within.all;
        let of = |a: &Area| {
            [
                numbers(steps[0], first.left, first.right, a.left, a.right),
                numbers(steps[1], first.top, first.bottom, a.top, a.bottom),
            ]
        };
        let [across, down] = of(&all);
        let small = first.width() <= all.width() && first.height() <= all.height();
        let count = across.len().saturating_mul(down.len());
        // Tiles that lie on each other would be more than there are pixels, or
        // paint each of those again and again.
        let each = first.width().min(all.width()) * first.height().min(all.height());
        let pixels = all.pixels();
        // A few are never too many, and the count has some at the edges that
        // are not seen.
        let is_much = count > pixels.saturating_mul(4)
            || count.saturating_mul(each) > pixels.saturating_mul(16);
        if count > 36 && is_much {
            return;
        }
        let many = count > 1;
        let mut kept: Option<Patch<N>> = None;
        let [across, down] = of(&seen);
        for j in down {
            for i in across.clone() {
                let by = [
                    whole((steps[0] * i as f32).round()),
                    whole((steps[1] * j as f32).round()),
                ];
                let area = first.moved(by[0], by[1]);
                let part = area.and(&seen);
                if part.is_empty() {
                    continue;
                }
                if many && small {
                    // All of a small tile is made once.
                    if kept.is_none() {
                        kept = make(self, first, [first; 2]);
                    }
                    let Some(p) = &kept else { return };
                    self.sheet().patch(&within, p, by);
                } else if let Some(p) = make(self, area, [area.and(&all), part]) {
                    self.sheet().patch(&within, &p, [0; 2]);
                }
            }
        }
    }

    /// Text and fine lines that would hardly be seen on what is behind them
    /// get as much darker or lighter as it takes, and no more. That is for
    /// paper only, see [`Painter::set_paper`].
    fn apart(&mut self, ink: Ink<N>, area: Area, least: i32) -> Ink<N> {
        if !self.painter.is_paper || ink.alpha < 32 {
            return ink;
        }
        let sheet = self.sheet();
        let area = area.and(&sheet.area);
        if area.is_empty() {
            return ink;
        }
        let (mut low, mut high, mut sum) = (255, 0, 0);
        // Two hues can be equally bright. Only what is painted in the exact
        // color of its ground is left as it is.
        let mut matches = N > 1 && ink.alpha == 255;
        for i in 0..12 {
            let x = area.left + (area.width() as i32 - 1) * (i % 4) / 3;
            let y = area.top + (area.height() as i32 - 1) * (i / 4) / 2;
            if matches {
                let at = sheet.at(x, y);
                matches = sheet.color[at] == ink.color
                    && sheet.alpha.as_ref().is_none_or(|a| a[at] == 255);
            }
            let v = i32::from(sheet.light_at(x, y));
            (low, high, sum) = (low.min(v), high.max(v), sum + v);
        }
        let behind = sum / 12;
        // On a picture there is no one color to keep away from.
        if high - low > 48 {
            return ink;
        }
        let own = i32::from(light(ink.color));
        let part = i32::from(ink.alpha);
        // What is seen in the end, as it may be seen through.
        let seen = (own * part + behind * (255 - part)) / 255;
        let off = seen - behind;
        let same = off == 0 && ink.alpha == 255 && (N == 1 || is_grey(ink.color));
        if off.abs() >= least || same || matches {
            // What has the very color of the ground is meant not to be seen.
            return ink;
        }
        let darker = if off == 0 { behind >= 128 } else { off < 0 };
        // The other way if there is no room left in this one.
        let up = if darker {
            behind < least
        } else {
            behind + least <= 255
        };
        let wanted = if up { behind + least } else { behind - least };
        let own = ((wanted * 255 - behind * (255 - part)) / part).clamp(0, 255);
        let by = own - i32::from(light(ink.color));
        Ink {
            color: ink.color.map(|c| (i32::from(c) + by).clamp(0, 255) as u8),
            alpha: ink.alpha,
        }
    }
}

struct Cast {
    offset: [f32; 2],
    blur: f32,
    spread: f32,
    color: Color,
}

fn is_grey<const N: usize>(c: [u8; N]) -> bool {
    c.iter().all(|&v| v == c[0])
}

/// A clip with a box in it.
fn inside_of(round: &Round, clip: &Clip) -> Clip {
    let mut inner = clip.within(&round.area);
    inner.all = clip.all.and(&round.area);
    if !inner.area.is_empty() && !round.is_square_in(&inner.area) {
        inner.cut(round.cover(inner.area).spans());
    }
    inner
}

impl Clip {
    /// The same, but nothing is painted outside of an area.
    fn within(&self, near: &Area) -> Clip {
        Clip {
            area: self.area.and(near),
            all: self.all,
            shapes: self.shapes.clone(),
        }
    }
    /// Cuts it to a shape as well. A page may put any number of them inside of
    /// each other, and each costs as much as painting does; no one sees what
    /// is cut away by the last of so many.
    fn cut(&mut self, by: Spans) {
        if self.shapes.len() < 32 {
            self.shapes.push(Rc::new(by));
        }
    }
}

impl<const N: usize> Surface<N> {
    /// Puts a mask together with the one that is here. Beside it the other one
    /// covers nothing.
    fn thinned(&mut self, by: &Surface<N>, how: Blend) {
        if matches!(how, Blend::Beyond | Blend::Either) {
            self.laid = match self.laid.is_empty() {
                true => by.laid.and(&self.area),
                false => self.laid.with(&by.laid).and(&self.area),
            };
        }
        for y in self.area.top..self.area.bottom {
            for x in self.area.left..self.area.right {
                let is_in = x >= by.area.left
                    && x < by.area.right
                    && y >= by.area.top
                    && y < by.area.bottom;
                let at = is_in.then(|| by.at(x, y));
                let covered = match (&by.alpha, at) {
                    (_, None) => 0,
                    (Some(a), Some(at)) => a[at],
                    (None, Some(_)) => 255,
                };
                let n = self.at(x, y);
                let back = self.alpha.as_ref().map_or(255, |a| a[n]);
                let [stays, comes] = how.shares(covered, back);
                let more = at.filter(|_| comes > 0).map_or([0; N], |at| by.color[at]);
                self.color[n] = std::array::from_fn(|k| {
                    of(self.color[n][k], stays).saturating_add(of(more[k], comes))
                });
                if let Some(a) = &mut self.alpha {
                    a[n] = of(a[n], stays).saturating_add(of(covered, comes));
                }
            }
        }
    }
    /// Puts pixels that are done somewhere else, moved by so much.
    fn patch(&mut self, clip: &Clip, p: &Patch<N>, by: [i32; 2]) {
        for y in p.area.top..p.area.bottom {
            let (color, alpha) = p.row(y);
            self.lay(
                clip,
                [p.area.left + by[0], y + by[1]],
                color.len() as i32,
                Amount::Even(255),
                Paint::Each(color, alpha),
            );
        }
    }
}

/// For a layer that is turned: the space of its own pixels, the way from them
/// to those behind it, and which of them are needed to fill `area`.
fn own_space(
    m: &[f32; 6],
    lean: Option<&Lean>,
    is_even: bool,
    space: &Space,
    area: &Area,
) -> Option<(Space, [f32; 6], Area)> {
    let grows = (m[0] * m[3] - m[1] * m[2]).abs().sqrt();
    if !(1e-3..1e4).contains(&grows) {
        return None;
    }
    let mut scale = [space.scale[0] * grows, space.scale[1] * grows];
    if !is_even {
        // As large along each side as it is seen, so that what is only turned
        // by a quarter keeps its sharp edges, however flat it is.
        let [sx, sy] = space.scale;
        let sides = [
            (m[0] * sx).hypot(m[1] * sy) / sx.abs().max(1e-9),
            (m[2] * sx).hypot(m[3] * sy) / sy.abs().max(1e-9),
        ];
        if sides.iter().all(|s| (1e-3..1e4).contains(s)) {
            scale = [sx * sides[0], sy * sides[1]];
        }
    }
    if !scale.iter().all(|s| s.is_finite()) {
        return None;
    }
    let own = Space {
        scale,
        moved: [0.0; 2],
    };
    let turn = [
        m[0] * space.scale[0] / scale[0],
        m[1] * space.scale[1] / scale[0],
        m[2] * space.scale[0] / scale[1],
        m[3] * space.scale[1] / scale[1],
        m[4] * space.scale[0] + space.moved[0],
        m[5] * space.scale[1] + space.moved[1],
    ];
    let back = opposite(&turn)?;
    let (mut low, mut high) = ([f32::MAX; 2], [f32::MIN; 2]);
    for x in [area.left, area.right] {
        for y in [area.top, area.bottom] {
            let p = through(&back, [x as f32, y as f32]);
            // What is as far as one can see is anywhere, and only as much of it
            // is painted as there is.
            let far = [p, [-8000.0; 2], [8000.0; 2]];
            let all = match lean.map(|l| l.times(scale).back(p)) {
                None => &far[..1],
                Some(Some(p)) => &[p],
                Some(None) => &far[1..],
            };
            for p in all {
                for k in 0..2 {
                    low[k] = low[k].min(p[k].clamp(-3e4, 3e4));
                    high[k] = high[k].max(p[k].clamp(-3e4, 3e4));
                }
            }
        }
    }
    let needed = Area::new(
        whole(low[0].floor()) - 1,
        whole(low[1].floor()) - 1,
        whole(high[0].ceil()) + 1,
        whole(high[1].ceil()) + 1,
    );
    // A layer that is stretched a lot one way would take more than there is.
    (lean.is_some() || needed.pixels() <= 1 << 24).then_some((own, turn, needed))
}
fn through(m: &[f32; 6], p: [f32; 2]) -> [f32; 2] {
    [
        m[0] * p[0] + m[2] * p[1] + m[4],
        m[1] * p[0] + m[3] * p[1] + m[5],
    ]
}
fn opposite(m: &[f32; 6]) -> Option<[f32; 6]> {
    let d = m[0] * m[3] - m[1] * m[2];
    if d.abs() < 1e-9 {
        return None;
    }
    let (a, b, c, e) = (m[3] / d, -m[1] / d, -m[2] / d, m[0] / d);
    Some([a, b, c, e, -(a * m[4] + c * m[5]), -(b * m[4] + e * m[5])])
}
/// All pixels that something in an area may touch once it is turned.
/// `None` for some place that nobody can tell.
fn reached(a: &Area, m: &[f32; 6], lean: Option<&Lean>) -> Option<Area> {
    let (mut low, mut high) = ([f32::MAX; 2], [f32::MIN; 2]);
    for x in [a.left, a.right] {
        for y in [a.top, a.bottom] {
            let p = [x as f32, y as f32];
            let p = through(m, lean.map_or(Some(p), |l| l.seen(p))?);
            for k in 0..2 {
                low[k] = low[k].min(p[k]);
                high[k] = high[k].max(p[k]);
            }
        }
    }
    let [left, top] = low.map(|v| whole(v.floor()));
    let [right, bottom] = high.map(|v| whole(v.ceil()));
    Some(Area::new(left, top, right, bottom).grown(1))
}
/// Which pixels of a row in `within` may show something of an area, where the
/// way back from the first of them is `at`, and `by` more for each one after it.
fn met(within: &Area, area: &Area, at: [f32; 2], by: [f32; 2]) -> [i32; 2] {
    let (mut from, mut to) = (0.0, (within.right - within.left) as f32);
    for (k, [low, high]) in [[area.left, area.right], [area.top, area.bottom]]
        .into_iter()
        .enumerate()
    {
        // The pixels around an area get some of those at its edge.
        let (low, high) = (low as f32 - 1.0 - at[k], high as f32 + 1.0 - at[k]);
        if by[k].abs() < 1e-6 {
            if low > 0.0 || high < 0.0 {
                return [0; 2];
            }
            continue;
        }
        let (a, b) = (low / by[k], high / by[k]);
        // One more on both sides, as these sums are not exact.
        from = a.min(b).floor().max(from) - 1.0;
        to = a.max(b).ceil().min(to) + 1.0;
    }
    let most = (within.right - within.left).max(0);
    [from, to].map(|v| within.left + whole(v).clamp(0, most))
}
/// How many pixels go into one, along each side, for a layer that is made so
/// soft that nobody could tell.
///
/// A glow of a few hundred pixels takes as long as a hundred screens of text
/// if each of its pixels is painted first, and there is nothing to be seen of
/// them in the end. It is always a power of two, and counted from the corner
/// of the page, so that two parts of a page have the same ones.
fn small_side(layer: &Layer, space: &Space) -> Option<i32> {
    // Its shadow and its mask may have edges that are to be seen.
    if layer.blur <= 0.0 || layer.shadow.is_some() || layer.mask.is_some() || layer.lean.is_some() {
        return None;
    }
    let sigma = (layer.blur * space.even()).min(shadow::SOFTEST);
    let by = whole(sigma / 20.0).max(1);
    let by = 1 << by.ilog2();
    (by > 1).then_some(by)
}
/// The pixels of a layer that is so many times smaller than it is seen, drawn
/// out between them.
fn enlarged<const N: usize>(
    from: &Surface<N>,
    by: f32,
    moved: [f32; 2],
    within: &Area,
) -> Surface<N> {
    let mut out = Surface::clear(*within);
    let (a, wide, count) = (from.area, from.area.width(), within.width());
    if a.is_empty() || within.is_empty() {
        return out;
    }
    // The first of the two that each is between, and how much of the second.
    let between = |v: i32, moved: f32, first: i32, end: i32| {
        let at = (v as f32 + 0.5 - moved) / by - 0.5 - first as f32;
        let low = at.floor();
        let last = end - first - 1;
        let part = ((at - low) * 256.0) as u32;
        let pixel = |i: i32| (i >= 0 && i <= last).then_some(i as usize);
        (pixel(whole(low)), pixel(whole(low) + 1), part)
    };
    let across: Vec<_> = (within.left..within.right)
        .map(|x| between(x, moved[0], a.left, a.right))
        .collect();
    let gaps = vec![255; if from.alpha.is_none() { wide } else { 0 }];
    let alpha = |y: usize| {
        from.alpha
            .as_ref()
            .map_or(&gaps[..], |a| &a[y * wide..][..wide])
    };
    // One row of the small one between two others, the last one for how much of
    // it there is.
    let mut row = vec![([0u32; N], 0u32); wide];
    for (n, y) in (within.top..within.bottom).enumerate() {
        let (above, below, part) = between(y, moved[1], a.top, a.bottom);
        row.fill(([0; N], 0));
        for (y, part) in [(above, 256 - part), (below, part)] {
            let Some(y) = y.filter(|_| part > 0) else {
                continue;
            };
            let color = &from.color[y * wide..][..wide];
            for ((to, c), &a) in row.iter_mut().zip(color).zip(alpha(y)) {
                for (t, &c) in to.0.iter_mut().zip(c) {
                    *t += u32::from(c) * part;
                }
                to.1 += u32::from(a) * part;
            }
        }
        if row.iter().all(|r| r.1 == 0) {
            continue;
        }
        let nothing = ([0; N], 0);
        let mut ends = out.alpha.as_mut().map(|a| &mut a[n * count..][..count]);
        for (x, (left, right, part)) in across.iter().enumerate() {
            let l = left.map_or(nothing, |i| row[i]);
            let r = right.map_or(nothing, |i| row[i]);
            let mix = |l: u32, r: u32| ((l * (256 - part) + r * part + (1 << 15)) >> 16) as u8;
            out.color[n * count + x] = std::array::from_fn(|k| mix(l.0[k], r.0[k]));
            if let Some(a) = &mut ends {
                a[x] = mix(l.1, r.1);
            }
        }
    }
    out
}
/// The pixels of a layer after it was turned, as far as they are in `within`.
fn turned<const N: usize>(
    from: &Surface<N>,
    m: &[f32; 6],
    lean: Option<&Lean>,
    within: &Area,
) -> Surface<N> {
    let mut out = Surface::clear(*within);
    let Some(back) = opposite(m) else { return out };
    let alpha = from.alpha.as_deref().unwrap_or_default();
    let count = within.width();
    let a = from.area;
    let wide = a.width();
    for y in within.top..within.bottom {
        let begin = through(&back, [within.left as f32 + 0.5, y as f32 + 0.5]);
        let [first, end] = match lean {
            Some(_) => [within.left, within.right],
            None => met(within, &a, begin, [back[0], back[1]]),
        };
        for x in first..end {
            let p = through(&back, [x as f32 + 0.5, y as f32 + 0.5]);
            let p = match lean {
                Some(l) => match l.back(p) {
                    Some(p) => p,
                    None => continue,
                },
                None => p,
            };
            let (px, py) = (p[0] - 0.5, p[1] - 0.5);
            let (left, top) = (px.floor(), py.floor());
            let (sx, sy) = (whole(left), whole(top));
            let is_within = sx >= a.left && sx + 1 < a.right && sy >= a.top && sy + 1 < a.bottom;
            let four = is_within.then(|| {
                let at = from.at(sx, sy);
                [at, at + 1, at + wide, at + wide + 1]
            });
            // Most of what is turned is a ring or a sign with little in it.
            if let (Some(four), false) = (four, alpha.is_empty()) {
                if four.iter().all(|&i| alpha[i] == 0) {
                    continue;
                }
            }
            // A quarter turn meets the pixels as they are.
            let near = |v: f32| {
                if v < 0.002 {
                    0.0
                } else if v > 0.998 {
                    1.0
                } else {
                    v
                }
            };
            let (fx, fy) = (near(px - left), near(py - top));
            let parts = [
                (1.0 - fx) * (1.0 - fy),
                fx * (1.0 - fy),
                (1.0 - fx) * fy,
                fx * fy,
            ];
            let mut color = [0.0; N];
            let mut through = 0.0;
            let mut add = |at: usize, part: f32| {
                through += part * alpha.get(at).map_or(255.0, |&a| f32::from(a));
                for (c, &v) in color.iter_mut().zip(&from.color[at]) {
                    *c += part * f32::from(v);
                }
            };
            if let Some(four) = four {
                for (at, part) in four.into_iter().zip(parts) {
                    add(at, part);
                }
            } else {
                for ((dx, dy), part) in [(0, 0), (1, 0), (0, 1), (1, 1)].into_iter().zip(parts) {
                    let (sx, sy) = (sx.saturating_add(dx), sy.saturating_add(dy));
                    let is_in = sx >= a.left && sx < a.right && sy >= a.top && sy < a.bottom;
                    if part != 0.0 && is_in {
                        add(from.at(sx, sy), part);
                    }
                }
            }
            let at = (y - within.top) as usize * count + (x - within.left) as usize;
            out.color[at] = color.map(|c| (c + 0.5) as u8);
            if let Some(a) = &mut out.alpha {
                a[at] = (through + 0.5) as u8;
            }
        }
    }
    out
}

/// A shadow in pixels.
struct Fallen {
    by: [i32; 2],
    sigma: f32,
    color: Color,
}
impl Fallen {
    fn new(s: &DropShadow, space: &Space) -> Fallen {
        Fallen {
            by: std::array::from_fn(|i| whole((s.offset[i] * space.scale[i]).round())),
            sigma: s.sigma * space.even(),
            color: s.color,
        }
    }
}
/// Puts the shadow of what is in a layer behind it.
fn fall<const N: usize>(top: &mut Surface<N>, s: &Fallen) {
    let Some(alpha) = &mut top.alpha else { return };
    let mut soft = shadow::Mask {
        area: top.area,
        pixels: alpha.clone(),
    };
    blur::soften(&mut soft, s.sigma);
    let ink: Ink<N> = s.color.into();
    let area = top.area;
    let from = area.moved(s.by[0], s.by[1]).and(&area);
    let wide = area.width();
    for y in from.top..from.bottom {
        let row = |y: i32| (y - area.top) as usize * wide;
        let (to, of_it) = (row(y), row(y - s.by[1]));
        for x in from.left..from.right {
            let cast = soft.pixels[of_it + (x - s.by[0] - area.left) as usize];
            if cast == 0 {
                continue;
            }
            let at = to + (x - area.left) as usize;
            let more = of(of(cast, ink.alpha), 255 - alpha[at]);
            alpha[at] += more;
            for (c, &v) in top.color[at].iter_mut().zip(&ink.color) {
                *c = c.saturating_add(of(v, more));
            }
        }
    }
}
/// More things than this in a layer are not looked at before it is painted.
const SOME: usize = 200;
/// The pixels that what is in a layer may touch, up to where it ends. `None`
/// if that is not easily told.
/// With `kept` those do not count that are left out when it is enough.
fn extent<'i>(items: impl Iterator<Item = &'i Item>, space: &Space, kept: bool) -> Option<Area> {
    let mut all: Option<Area> = None;
    let mut open = 1;
    for item in items.take(SOME) {
        match item {
            Item::Push(l)
                if l.matrix.is_some()
                    || l.stick.is_some()
                    || l.shadow.is_some()
                    || l.blur > 0.0 =>
            {
                return None;
            }
            Item::Push(_) => open += 1,
            Item::Pop => {
                open -= 1;
                if open == 0 {
                    return Some(all.unwrap_or(Area::new(0, 0, 0, 0)));
                }
            }
            _ if kept && budget::is_see_through(item) => {}
            _ => {
                let Some(b) = bounds(item) else { continue };
                if b.at.iter().chain(&b.size).all(|v| v.is_finite()) {
                    let one = space.around(&b).grown(1);
                    all = Some(all.map_or(one, |a| a.with(&one)));
                }
            }
        }
    }
    None
}

/// Whether a filter does anything to such pixels. Greys have no color to take.
fn changes<const N: usize>(f: &[f32; 4]) -> bool {
    f[1..] != [1.0, 1.0, 0.0] || N > 1 && f[0] > 0.0
}
/// Runs the pixels of a layer through a `filter`.
fn filter<const N: usize>(s: &mut Surface<N>, [grayscale, bright, contrast, invert]: &[f32; 4]) {
    if !changes::<N>(&[*grayscale, *bright, *contrast, *invert]) {
        return;
    }
    let table: [u8; 256] = std::array::from_fn(|i| {
        let v = (i as f32 / 255.0 * bright).clamp(0.0, 1.0);
        let v = ((v - 0.5) * contrast + 0.5).clamp(0.0, 1.0);
        let v = v + (1.0 - 2.0 * v) * invert.clamp(0.0, 1.0);
        (v * 255.0 + 0.5) as u8
    });
    let toward = grayscale.clamp(0.0, 1.0);
    for (i, c) in s.color.iter_mut().enumerate() {
        let a = s.alpha.as_ref().map_or(255, |a| a[i]);
        if a == 0 {
            continue;
        }
        if a == 255 && N == 1 {
            *c = c.map(|v| table[usize::from(v)]);
            continue;
        }
        let alone = c.map(|v| (u32::from(v) * 255 / u32::from(a)).min(255) as u8);
        // These are the weights that all filters use, and not those of a panel.
        let l = match alone[..] {
            [r, g, b] => 0.2126 * f32::from(r) + 0.7152 * f32::from(g) + 0.0722 * f32::from(b),
            _ => f32::from(light(alone)),
        };
        *c = alone.map(|v| {
            let v = f32::from(v);
            of(table[(v + (l - v) * toward + 0.5) as usize], a)
        });
    }
}

/// Whether such changes do anything here. Many only turn colors or make them
/// stronger, of which greys have none.
fn tints<const N: usize>(all: &[Tint]) -> bool {
    let of = |v: f32, a: f32| all.iter().fold([v, v, v, a], |c, t| t.of(c));
    let near = |a: f32, b: f32| (a - b).abs() < 0.004;
    N > 1
        || [(0.0, 1.0), (0.5, 1.0), (1.0, 1.0), (0.5, 0.5)]
            .iter()
            .any(|&(v, a)| {
                let [r, g, b, alpha] = of(v, a);
                !near(0.299 * r + 0.587 * g + 0.114 * b, v) || !near(alpha, a)
            })
}
/// Runs the pixels of a layer through changes that may be of any kind. Where
/// nothing is, nothing comes to be.
fn tinted<const N: usize>(s: &mut Surface<N>, all: &[Tint]) {
    let work = |(c, a): ([u8; N], u8)| {
        let whole = f32::from(a);
        let part = |i: usize| (f32::from(c[i.min(N - 1)]) / whole).min(1.0);
        let c = [part(0), part(1), part(2), whole / 255.0];
        let [r, g, b, a] = all.iter().fold(c, |c, t| t.of(c));
        let color = tone::<N>([r, g, b].map(|x| (x * a * 255.0 + 0.5) as u8));
        (color, (a * 255.0 + 0.5) as u8)
    };
    // There are only so many greys, and most pixels are like the one before.
    let greys: Vec<_> = match N {
        1 => (0..=255).map(|v| work(([v; N], 255))).collect(),
        _ => Vec::new(),
    };
    let mut last = ([255; N], 255);
    let mut made = work(last);
    let count = s.color.len();
    for (i, c) in s.color.iter_mut().enumerate() {
        let a = s.alpha.as_ref().map_or(255, |a| a[i]);
        if a == 0 {
            continue;
        }
        if a == 255 && N == 1 {
            made = greys[usize::from(c[0])];
            last = (*c, a);
        } else if (*c, a) != last {
            last = (*c, a);
            made = work(last);
        }
        *c = made.0;
        if s.alpha.is_none() && made.1 < 255 {
            // All of it was opaque, and now something is seen through it.
            s.alpha = Some(vec![255; count]);
        }
        if let Some(all) = &mut s.alpha {
            all[i] = made.1;
        }
    }
}

#[cfg(test)]
mod extreme;
#[cfg(test)]
mod tests;
