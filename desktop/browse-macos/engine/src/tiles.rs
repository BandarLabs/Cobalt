//! The page in tiles that lie ready some screens ahead, so that the window can
//! scroll it by itself whatever the page is doing.
//!
//! The window is told of a new picture of the page in one piece: first the new
//! tiles that it sees come, and then the plan that they belong to. Until that
//! one is there it goes on with the old one.

use super::photos::{named, swap, Photos};
use super::plates::{split, Movers, Plate, Way};
use super::{say, used, View};
use crate::wire::Msg;
use kobo_flow::style::{Overflow, Position};
use kobo_page::boxes::scroll;
use kobo_page::page::page;
use kobo_paint::raster::{opaque_rgba, parts_that_differ, Bands, TilePlan, Window};
use kobo_paint::scene::{Brush, Color, Item, Scene};
use kobo_paint::{FontBook, Painter};
use std::collections::{HashMap, VecDeque};
use std::fmt::Write;
use std::rc::Rc;
use std::time::{Duration, Instant};

/// How high a tile is in dots.
pub(super) const HIGH: i32 = 512;
/// Bytes that the tiles of a page may take in the window before it says more
/// of it.
const ROOM: usize = 160 << 20;
/// What moves by itself takes a moment to be looked for.
const ZONES: Duration = Duration::from_millis(250);
/// What nobody sees yet is not painted before it has stayed the same for this
/// long. Otherwise it would be painted for each step of what moves there.
const STAYS: Duration = Duration::from_millis(400);

/// From the left, the top, the right and the bottom edge, in dots of a tile.
type Part = [i32; 4];

/// The sheet and which of its rows.
type Place = (u32, i32);
struct Have {
    /// Left, top, width and height in dots of its sheet.
    at: [i32; 4],
    mark: u64,
    /// The pictures in it that have not come yet.
    lacks: Vec<Rc<str>>,
    /// The page looks otherwise there now.
    old: bool,
    /// Only in these parts of it, if that is known.
    news: Option<Vec<Part>>,
    /// It is there from edge to edge, with nothing but films seen through it.
    is_whole: bool,
}
/// Where the page wants to be scrolled to.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Go {
    To(f32),
    /// Something above has grown, and what is read stays where it is.
    By(f32),
}
pub struct Tiles {
    /// What the page moves about, on sheets of their own.
    movers: Movers,
    /// The window can put tiles together.
    pub on: bool,
    plates: Vec<Plate>,
    made_of: Option<Rc<Scene>>,
    have: HashMap<Place, Have>,
    /// Counts the plans.
    plan: u64,
    /// Width and height of the window in CSS pixels, and the density.
    size: [u32; 2],
    scale: f32,
    room: usize,
    /// Nobody looks at it, so nothing is made ready around the screen.
    is_behind: bool,
    /// How fast it is scrolled, in CSS pixels a second.
    speed: f32,
    heard: Option<Instant>,
    /// Counts how often the page has moved itself.
    moves: u64,
    go: Option<Go>,
    /// Where it was when the reader left it.
    wish: Option<f32>,
    /// The window waits for a plan, whether there is something new or not.
    owes: bool,
    zones: String,
    looked: Option<Instant>,
    /// Something has changed since, too soon after to be looked at again.
    is_late: bool,
    is_locked: bool,
    marks: String,
    /// All that was wanted is there, or has to wait for its pictures.
    rests: bool,
    /// Those that were thrown away for being old, and when each may be painted
    /// again if nobody sees it before.
    later: HashMap<Place, Instant>,
}
impl Default for Tiles {
    fn default() -> Self {
        Tiles {
            on: false,
            movers: Movers::default(),
            plates: Vec::new(),
            made_of: None,
            have: HashMap::new(),
            plan: 0,
            size: [0; 2],
            scale: 0.0,
            room: ROOM,
            is_behind: false,
            speed: 0.0,
            heard: None,
            moves: 0,
            go: None,
            wish: None,
            owes: false,
            zones: String::new(),
            looked: None,
            is_late: false,
            is_locked: false,
            marks: String::new(),
            rests: true,
            later: HashMap::new(),
        }
    }
}

/// A painted tile.
struct Made {
    place: Place,
    at: [i32; 4],
    form: &'static str,
    data: Vec<u8>,
}

impl Tiles {
    pub fn plates(&self) -> &[Plate] {
        &self.plates
    }
    pub fn has_work(&mut self) {
        self.rests = false;
    }
    pub fn is_seen(&mut self, yes: bool) {
        (self.is_behind, self.rests) = (!yes, false);
    }
    /// Whether a tile on the screen was painted without all of its pictures.
    pub fn lacks_some(&self, top: f32) -> bool {
        if self.have.values().all(|h| h.lacks.is_empty()) {
            return false;
        }
        self.plates.iter().any(|p| {
            let mut rows = self.rows(p, top, 0.0, 0.0);
            rows.any(|r| {
                self.have
                    .get(&(p.id, r))
                    .is_some_and(|h| !h.lacks.is_empty())
            })
        })
    }
    /// Has those painted again that would get more of their pictures now.
    pub fn finds_filled(&mut self, photos: &Photos) {
        let scale = self.scale;
        for (place, h) in self.have.iter_mut().filter(|h| !h.1.lacks.is_empty()) {
            let Some(p) = self.plates.iter().find(|p| p.id == place.0) else {
                continue;
            };
            let row = [place.1, place.1 + 1].map(|r| (r * HIGH) as f32 / scale);
            let still = photos.lacks(p, row);
            let has_come =
                |n: &str| h.lacks.iter().any(|l| **l == *n) && !still.iter().any(|l| **l == *n);
            if !h.lacks.iter().any(|n| has_come(n)) {
                continue;
            }
            let waits = h.old && h.news.is_none();
            let (old, new) = (signed(p, row, &has_come), signed(p, row, &|_| false));
            let parts = news_of((&old, &p.bands), (&new, &p.bands), h.at, scale);
            h.news = { parts.filter(|_| h.is_whole && !waits) }
                .map(|n| all_of(h.news.take().unwrap_or_default(), n));
            (h.old, h.lacks) = (true, still);
            self.rests = false;
        }
    }
    /// Has the parts painted again where pictures of these names are: of all
    /// tiles, or of those that are seen on a screen from its top on.
    pub fn shows_others(&mut self, is_other: &dyn Fn(&str) -> bool, screen: Option<f32>) {
        let scale = self.scale;
        let mut have = std::mem::take(&mut self.have);
        for p in &self.plates {
            let mut scene = p.scene.clone();
            for s in p.scene.pictures.iter().filter(|s| is_other(&s.address)) {
                let items = &mut Rc::make_mut(&mut scene).items;
                if let Some((image, _)) = items.get_mut(s.item).and_then(Item::picture_mut) {
                    // Any pixels are others than those that a sheet has.
                    image.rgba = Rc::new([1]);
                }
            }
            if Rc::ptr_eq(&scene, &p.scene) {
                continue;
            }
            let seen = screen.map(|top| self.rows(p, top, 0.0, 0.0));
            for ((_, row), h) in have.iter_mut().filter(|h| h.0 .0 == p.id) {
                let waits = h.old && h.news.is_none();
                if waits || seen.as_ref().is_some_and(|s| !s.contains(row)) {
                    continue;
                }
                let (old, new) = ((&p.scene, &p.bands), (&scene, &p.bands));
                let parts = news_of(old, new, h.at, scale);
                if parts.as_ref().is_some_and(Vec::is_empty) {
                    continue;
                }
                h.news = { parts.filter(|_| h.is_whole) }
                    .map(|n| all_of(h.news.take().unwrap_or_default(), n));
                h.old = true;
                self.rests = false;
            }
        }
        self.have = have;
    }
    pub fn goes_to(&mut self, y: f32) {
        self.go = Some(Go::To(y));
    }
    pub fn goes_by(&mut self, y: f32) {
        self.go = match self.go {
            Some(Go::To(to)) => Some(Go::To(to + y)),
            Some(Go::By(by)) => Some(Go::By(by + y)),
            None => Some(Go::By(y)),
        };
    }
    /// The window waits for a plan before it says more.
    pub fn is_asked(&mut self) {
        self.owes = true;
    }
    /// Those that have stayed the same for long enough may be painted.
    fn finds_due(&mut self) {
        let (now, count) = (Instant::now(), self.later.len());
        self.later.retain(|_, at| *at > now);
        if self.later.len() < count {
            self.rests = false;
        }
    }
    pub fn has_more(&self) -> bool {
        self.on && !self.rests
    }
    fn dots(&self, css: f32) -> i32 {
        (css * self.scale).round() as i32
    }
    /// The rows of a sheet that are seen on a screen, and so many CSS pixels
    /// above and below.
    fn rows(&self, p: &Plate, top: f32, above: f32, below: f32) -> std::ops::Range<i32> {
        let bottom = top + self.size[1] as f32;
        let down = p.way.moved(top, bottom);
        let from = (top - down - above).max(p.sides[1]);
        let to = (bottom - down + below).min(p.sides[3]);
        if from >= to {
            return 0..0;
        }
        let row = |y: f32| (y * self.scale / HIGH as f32).max(0.0);
        let first = row(from).floor() as i32;
        first..(row(to).ceil() as i32).max(first)
    }
    /// The part of a row that there is something in.
    fn part(&self, p: &Plate, row: i32) -> Option<[i32; 4]> {
        let wide = self.dots(self.size[0] as f32);
        if !p.is_clear {
            return Some([0, row * HIGH, wide, HIGH]);
        }
        let [l, t, r, b] = p.sides.map(|v| v * self.scale);
        // What is moved may be seen from its other end later. It has some more
        // room, or all of it would be painted again for each thing that comes
        // to it.
        if let Way::Moved(_) = p.way {
            let is_small = r - l <= HIGH as f32 && b - t <= HIGH as f32;
            let [x, y] = if is_small { [64, 64] } else { [HIGH * 4, HIGH] };
            let before = |v: f32, by: i32| (v.floor() as i32 - 1).div_euclid(by) * by;
            let after = |v: f32, by: i32| (v.ceil() as i32 + 1 + by - 1).div_euclid(by) * by;
            let (l, r) = (before(l, x).max(0), after(r, x));
            let t = before(t, y).max(row * HIGH);
            let b = after(b, y).min((row + 1) * HIGH);
            return (l < r && t < b).then_some([l, t, r - l, b - t]);
        }
        let (l, r) = (
            (l.floor() as i32 - 1).max(0),
            (r.ceil() as i32 + 1).min(wide),
        );
        let t = (t.floor() as i32 - 1).max(row * HIGH);
        let b = (b.ceil() as i32 + 1).min((row + 1) * HIGH);
        (l < r && t < b).then_some([l, t, r - l, b - t])
    }
    fn plate(&self, id: u32) -> Option<&Plate> {
        self.plates.iter().find(|p| p.id == id)
    }
    /// How far tiles are made ready against the way and along it.
    fn ahead(&self) -> [f32; 2] {
        if self.is_behind {
            return [0.0; 2];
        }
        let high = self.size[1] as f32;
        let screen = self.dots(self.size[0] as f32) as f32 * self.dots(high) as f32 * 4.0;
        let more = (self.room as f32 / screen.max(1.0) - 2.0).clamp(0.5, 9.0) * high;
        match self.speed {
            s if s < 0.0 => [more * 0.7, more * 0.3],
            _ => [more * 0.3, more * 0.7],
        }
    }
    /// Visit in sheet and row order, which also breaks ties for distance.
    fn pending(&self, top: f32, above: f32, below: f32, waits: bool, plan: &mut TilePlan<Place>) {
        for p in &self.plates {
            let (above, below) = match p.way {
                Way::Page => (above, below),
                _ => (above.min(200.0), below.min(200.0)),
            };
            let down = p.way.moved(top, top + self.size[1] as f32);
            let middle = top - down + self.size[1] as f32 / 2.0;
            for row in self.rows(p, top, above, below) {
                let place = (p.id, row);
                if self.have.get(&place).is_some_and(|h| !h.old) {
                    continue;
                }
                if waits && self.later.contains_key(&place) {
                    continue;
                }
                let at = (row as f32 + 0.5) * HIGH as f32 / self.scale;
                plan.offer(place, at, middle, self.speed);
            }
        }
    }
    fn next(&self, top: f32, above: f32, below: f32, waits: bool) -> Option<Place> {
        TilePlan::nearest(|plan| self.pending(top, above, below, waits, plan))
    }
    fn visible(&self, top: f32, near: f32) -> impl Iterator<Item = Place> {
        TilePlan::visible(&mut |plan| self.pending(top, near, near, false, plan))
    }
    /// Takes out what is too far away to be of use, and says what that was.
    fn far_away(&mut self, top: f32) -> Vec<Place> {
        let more = match self.is_behind {
            true => 0.0,
            false => self.size[1] as f32,
        };
        let [above, below] = self.ahead().map(|a| a + more);
        let near: HashMap<u32, std::ops::Range<i32>> = self
            .plates
            .iter()
            .map(|p| (p.id, self.rows(p, top, above, below)))
            .collect();
        let is_near = |p: &Place| near.get(&p.0).is_some_and(|r| r.contains(&p.1));
        let gone: Vec<Place> = self.have.keys().filter(|p| !is_near(p)).copied().collect();
        for g in &gone {
            self.have.remove(g);
        }
        gone
    }
    /// A new scene: tiles of the last one that it changes nothing of stay.
    fn takes(&mut self, scene: &Rc<Scene>, size: [u32; 2], scale: f32, news: bool) {
        // A window that is only higher or lower has the same tiles, and those
        // that this changes something of are found as after any other change.
        if (size[0], scale) != (self.size[0], self.scale) {
            for h in self.have.values_mut() {
                h.old = true;
                // They would never be taken for the same.
                h.mark = 0;
            }
        }
        (self.size, self.scale) = (size, scale);
        let new = split(scene, size.map(|s| s as f32), &mut self.movers);
        let old = std::mem::replace(&mut self.plates, new);
        let high = HIGH as f32 / scale;
        let mut kept = std::mem::take(&mut self.have);
        kept.retain(|place, h| {
            let was = old.iter().find(|p| p.id == place.0);
            let Some((was, is)) = was.zip(self.plate(place.0)) else {
                return false;
            };
            let Some(at) = self.part(is, place.1) else {
                // The window still has it, and hears with the next plan that
                // there is nothing there any more.
                (h.old, h.news) = (true, None);
                return true;
            };
            let (top, bottom) = (place.1 as f32 * high, (place.1 + 1) as f32 * high);
            let before = std::mem::replace(&mut h.old, true).then(|| h.news.take());
            let has_come = |n: &str| news && h.lacks.iter().any(|l| **l == *n);
            let is_filled = news && !h.lacks.is_empty();
            if h.is_whole && before != Some(None) && at == h.at && was.is_clear == is.is_clear {
                if is_filled || !looks_the_same(was, is, top, bottom) {
                    let rows = [top, bottom];
                    let (a, b) = match !is_filled && has_same_pictures(was, is, top, bottom) {
                        true => (was.scene.clone(), is.scene.clone()),
                        false => (signed(was, rows, &has_come), signed(is, rows, &|_| false)),
                    };
                    let new = news_of((&a, &was.bands), (&b, &is.bands), at, scale);
                    h.news = new.map(|n| all_of(before.flatten().unwrap_or_default(), n));
                } else {
                    h.news = before.flatten();
                    h.old = h.news.is_some();
                }
                return true;
            }
            h.old = before.is_some()
                || (at != h.at && is.is_clear && !fits(at, h.at))
                || is_filled
                || !looks_the_same(was, is, top, bottom);
            true
        });
        self.have = kept;
        self.made_of = Some(scene.clone());
        self.rests = false;
    }
}
/// A sheet with the names of its pictures in the place of their pixels, so that
/// it can be told where there are others. Those that are said to be are.
fn signed(p: &Plate, [top, bottom]: [f32; 2], is_other: &dyn Fn(&str) -> bool) -> Rc<Scene> {
    let mut scene = p.scene.clone();
    for i in p.bands.between(top, bottom) {
        let Some(name) = named(&p.scene, i as usize) else {
            continue;
        };
        let mut sign = name.as_bytes().to_vec();
        if is_other(name) {
            sign.push(0);
        }
        if let Some((image, _)) = Rc::make_mut(&mut scene).items[i as usize].picture_mut() {
            image.rgba = sign.into();
        }
    }
    scene
}
/// The parts that are in either. Those that lie over each other become one.
fn all_of(a: Vec<Part>, b: Vec<Part>) -> Vec<Part> {
    let mut out = a;
    for mut p in b {
        while let Some(n) = out.iter().position(|o| meets(o, &p)) {
            let o = out.swap_remove(n);
            p = [
                p[0].min(o[0]),
                p[1].min(o[1]),
                p[2].max(o[2]),
                p[3].max(o[3]),
            ];
        }
        out.push(p);
    }
    out
}
fn meets(a: &Part, b: &Part) -> bool {
    a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3]
}
/// Of places where the window or the mouse was one after another, only the last
/// is of use to a page that had no time for them.
pub fn only_the_last(all: &mut VecDeque<Msg>) {
    let is_place = |m: Option<&Msg>| m.map(|m| m.kind).filter(|k| b"ym".contains(k));
    while is_place(all.front()).is_some_and(|k| all.get(1).is_some_and(|m| m.kind == k)) {
        all.pop_front();
    }
}
/// A tile without its empty edges is still within what there may be.
fn fits(may: [i32; 4], is: [i32; 4]) -> bool {
    is[0] >= may[0]
        && is[1] >= may[1]
        && is[0] + is[2] <= may[0] + may[2]
        && is[1] + is[3] <= may[1] + may[3]
}
/// Whether the same is painted between two heights of a sheet.
fn looks_the_same(a: &Plate, b: &Plate, top: f32, bottom: f32) -> bool {
    if a.is_clear != b.is_clear || (!b.is_clear && a.scene.ground != b.scene.ground) {
        return false;
    }
    let (x, y) = (a.bands.between(top, bottom), b.bands.between(top, bottom));
    x.len() == y.len()
        && x.iter().zip(&y).all(|(i, j)| {
            let (i, j) = (*i as usize, *j as usize);
            a.scene.items[i] == b.scene.items[j] && named(&a.scene, i) == named(&b.scene, j)
        })
}
/// Whether the same pictures are there, which the scenes do not say themselves.
fn has_same_pictures(a: &Plate, b: &Plate, top: f32, bottom: f32) -> bool {
    let all = |p: &Plate| -> Vec<Option<String>> {
        let all = p.bands.between(top, bottom).into_iter();
        all.filter(|i| p.scene.items[*i as usize].picture().is_some())
            .map(|i| named(&p.scene, i as usize).map(str::to_string))
            .collect()
    };
    all(a) == all(b)
}
/// A number that is another one for almost any other bytes.
fn mark(form: &str, b: &[u8]) -> u64 {
    let add = |h: &mut u64, v: u64| {
        *h = (*h ^ v).wrapping_mul(0x9e37_79b9_7f4a_7c15);
        *h ^= *h >> 29;
    };
    // Four at a time, as none of them waits for the others.
    let mut four = [1, 2, 3, 4u64];
    let blocks = b.chunks_exact(32);
    let rest = blocks.remainder();
    for block in blocks {
        for (h, e) in four.iter_mut().zip(block.chunks_exact(8)) {
            add(h, u64::from_le_bytes(std::array::from_fn(|i| e[i])));
        }
    }
    let mut h = b.len() as u64 ^ ((form.len() as u64) << 40);
    rest.iter().for_each(|v| add(&mut h, u64::from(*v)));
    four.iter().for_each(|v| add(&mut h, *v));
    h | 1
}

/// The parts of a tile that look otherwise in one scene than in another. `None`
/// if that is nearly all of it.
///
/// Things are given some dots more than they have, and a sheet begins close to
/// what is on it. So a part may begin before the tile does, and the window would
/// not know where to put the whole of it.
fn news_of(
    old: (&Rc<Scene>, &Bands),
    new: (&Rc<Scene>, &Bands),
    at: [i32; 4],
    scale: f32,
) -> Option<Vec<Part>> {
    let mut parts = parts_that_differ(old, new, window(at, scale))?;
    for p in &mut parts {
        p[0] = p[0].max(at[0]);
    }
    parts.retain(|p| p[0] < p[2]);
    Some(parts)
}
/// The part of the page that is on a tile.
fn window([left, top, wide, high]: [i32; 4], scale: f32) -> Window {
    Window {
        top: top as f32 / scale,
        width: (left + wide) as u32,
        height: high as u32,
        scale,
        fixed: false,
        stuck: false,
        color: true,
    }
}

/// Where the window shows films through a tile, which is nowhere on most.
struct Holes {
    /// The sheet with black in the place of its films, and with white.
    both: Option<[Rc<Scene>; 2]>,
    parts: Vec<Part>,
}
impl Holes {
    fn of(p: &Plate, at: [i32; 4], scale: f32) -> Holes {
        // The painter knows no pixels that one can see through. But what is the
        // same on black and on white hides both.
        if p.is_clear {
            return Holes {
                both: Some([0, 255].map(|v| on_paper(p, v))),
                parts: vec![[0, 0, at[0] + at[2], at[3]]],
            };
        }
        let [top, bottom] = [at[1], at[1] + at[3]].map(|y| y as f32 / scale);
        let films: Vec<usize> = { p.bands.between(top, bottom) }
            .iter()
            .map(|i| *i as usize)
            .filter(|i| match &p.scene.items[*i] {
                Item::Fill { brush, .. } => matches!(brush, Brush::Film(..)),
                _ => false,
            })
            .collect();
        if films.is_empty() {
            return Holes {
                both: None,
                parts: Vec::new(),
            };
        }
        let both = [0, 255].map(|v| {
            let mut scene = p.scene.clone();
            let items = &mut Rc::make_mut(&mut scene).items;
            for i in &films {
                if let Item::Fill { brush, .. } = &mut items[*i] {
                    *brush = Brush::Solid(Color([v, v, v, 255]));
                }
            }
            scene
        });
        let [black, white] = [&both[0], &both[1]].map(|s| (s, &p.bands));
        let parts = parts_that_differ(black, white, window(at, scale));
        let parts = parts.unwrap_or_else(|| vec![[0, 0, at[0] + at[2], at[3]]]);
        Holes {
            both: Some(both),
            parts,
        }
    }
    /// A part of a tile. It has a fourth byte for each pixel if a film may be
    /// seen in it.
    fn paint(
        &self,
        painter: &mut Painter,
        fonts: &FontBook,
        p: &Plate,
        window: Window,
        part: Part,
    ) -> (&'static str, Vec<u8>) {
        let Some([black, white]) = &self.both else {
            let data = painter.paint_part(&p.scene, &p.bands, fonts, window, part);
            return ("rgb", data);
        };
        // What is the same on black and on white hides both, and what is as
        // different as they are hides nothing.
        let dark = painter.paint_part(black, &p.bands, fonts, window, part);
        let wide = (part[2] - part[0]).max(0) as usize;
        let mut out = opaque_rgba(&dark);
        for h in self.parts.iter().filter(|h| meets(h, &part)) {
            let h = [
                h[0].max(part[0]),
                h[1].max(part[1]),
                h[2].min(part[2]),
                h[3].min(part[3]),
            ];
            let light = painter.paint_part(white, &p.bands, fonts, window, h);
            let long = (h[2] - h[0]) as usize;
            for (y, row) in (h[1]..h[3]).zip(light.chunks_exact(long * 3)) {
                let from = (y - part[1]) as usize * wide + (h[0] - part[0]) as usize;
                let from_dark = y as usize - part[1] as usize;
                let dark = &dark[(from_dark * wide + (h[0] - part[0]) as usize) * 3..];
                // Most of it hides both, and that is seen for many at once.
                let all = out[from * 4..].chunks_mut(RUN * 4);
                for ((o, d), e) in all.zip(dark.chunks(RUN * 3)).zip(row.chunks(RUN * 3)) {
                    if d.get(..e.len()) != Some(e) {
                        let each = o.chunks_exact_mut(4).zip(e.chunks_exact(3));
                        each.for_each(|(o, e)| see_through(o, e));
                    }
                }
            }
        }
        ("rgba", out)
    }
}
/// A sheet with black or white behind it, and in the place of its films.
fn on_paper(p: &Plate, v: u8) -> Rc<Scene> {
    let mut scene = p.scene.clone();
    let s = Rc::make_mut(&mut scene);
    s.ground = Color([v, v, v, 255]);
    for i in &mut s.items {
        if let Item::Fill { brush, .. } = i {
            if matches!(brush, Brush::Film(..)) {
                *brush = Brush::Solid(Color([v, v, v, 255]));
            }
        }
    }
    scene
}
/// So many pixels are looked at together.
const RUN: usize = 32;
/// Makes a pixel that was painted on black one that can be seen through, by
/// how it looks on white.
fn see_through(o: &mut [u8], light: &[u8]) {
    let through = [0, 1, 2].map(|i| light[i].saturating_sub(o[i]));
    let alpha = 255 - through[0].max(through[1]).max(through[2]);
    // Never lighter than it covers.
    (0..3).for_each(|i| o[i] = o[i].min(alpha));
    o[3] = alpha;
}

/// Paints one row of a sheet. Pixels of its pictures have to be there.
fn paint(
    painter: &mut Painter,
    fonts: &FontBook,
    p: &mut Plate,
    place: Place,
    at: [i32; 4],
    scale: f32,
) -> Made {
    let [left, top, wide, high] = at;
    let window = window(at, scale);
    if !p.is_clear {
        let holes = Holes::of(p, at, scale);
        let whole = [0, 0, left + wide, high];
        let (form, data) = holes.paint(painter, fonts, p, window, whole);
        // Every pixel is like the one before it.
        if form == "rgb" && data[3..] == data[..data.len() - 3] {
            return Made {
                place,
                at,
                form: "flat",
                data: data[..3].to_vec(),
            };
        }
        return Made {
            place,
            at,
            form,
            data,
        };
    }
    let holes = Holes::of(p, at, scale);
    let (_, data) = holes.paint(painter, fonts, p, window, [left, 0, left + wide, high]);
    let row = wide as usize * 4;
    // The part that has something in it.
    let (mut l, mut r, mut t, mut b) = (usize::MAX, 0, usize::MAX, 0);
    for (y, out) in data.chunks_exact(row).enumerate() {
        let is_there = |o: &[u8]| o[3] > 0;
        if let Some(first) = out.chunks_exact(4).position(is_there) {
            let last = out.chunks_exact(4).rposition(is_there).unwrap_or(first);
            (l, r) = (l.min(first), r.max(last + 1));
            (t, b) = (t.min(y), y + 1);
        }
    }
    if r <= l {
        return Made {
            place,
            at: [left, top, 1, 1],
            form: "none",
            data: Vec::new(),
        };
    }
    // With its empty edges it can be painted on later, if they are not most.
    let is_moved = matches!(p.way, Way::Moved(_));
    let is_all = is_moved || (r - l) * (b - t) * 2 > (wide * high) as usize;
    let data = match is_all {
        true => data,
        false => {
            let cut = data.chunks_exact(row).take(b).skip(t);
            cut.map(|d| &d[l * 4..r * 4]).collect::<Vec<_>>().concat()
        }
    };
    Made {
        place,
        at: match is_all {
            true => at,
            false => [
                left + l as i32,
                top + t as i32,
                (r - l) as i32,
                (b - t) as i32,
            ],
        },
        form: "rgba",
        data,
    }
}

impl View {
    /// What only a window that puts tiles together says.
    pub(super) fn hears_of_tiles(&mut self, m: &Msg) {
        match m.kind {
            b'h' => {
                let on = m.get::<u8>(0) == 1;
                if on && self.tiles.on {
                    // Told again: it has shown something else since, and has
                    // nothing of this page any more.
                    self.tiles = Tiles {
                        plan: self.tiles.plan,
                        moves: self.tiles.moves,
                        room: self.tiles.room,
                        is_behind: self.tiles.is_behind,
                        owes: true,
                        ..Tiles::default()
                    };
                    self.tiles.goes_to(self.top);
                    self.address.clear();
                }
                self.tiles.on = on;
                self.moved |= self.shown;
                // So that it is there when the first ones are painted.
                self.asks_for_board();
            }
            // Where the window is by now.
            b'y' => {
                let y: f32 = m.get(0);
                self.tiles.speed = m.get(2);
                self.tiles.heard = Some(Instant::now());
                let room: usize = m.get(3);
                if room > 0 {
                    self.tiles.room = room.min(400 << 20);
                }
                self.tiles.rests = false;
                // It may not have heard yet that the page has moved itself.
                if m.get::<u64>(1) < self.tiles.moves || !y.is_finite() {
                    return;
                }
                let high = self.scene.as_ref().map_or(0.0, |s| s.size[1]);
                let to = y.min(high - self.size[1] as f32).max(0.0);
                if (to - self.top).abs() > 0.01 {
                    self.tiles.wish = None;
                    self.top = to;
                    self.p.scrolled_to(0.0, to.into());
                }
            }
            b'W' => {
                self.tiles.wish = Some(m.get::<f32>(0)).filter(|y| y.is_finite() && *y > 0.0);
                self.moved |= self.shown;
            }
            _ => {}
        }
    }
    /// Has memory made that its tiles fit in, unless there is some.
    fn asks_for_board(&self) {
        let wide = (self.size[0] as f32 * self.scale).ceil() as usize;
        if self.tiles.on && !self.behind.is_one() {
            if let Some(m) = crate::board::lacks(wide, HIGH as usize) {
                say(&m);
            }
        }
    }
    /// Shows what is new of the page in the window.
    pub(super) fn lays(&mut self, news: bool) {
        let before = used();
        self.asks_for_board();
        let Some(scene) = self.scene.clone() else {
            return;
        };
        let is_new = !self
            .tiles
            .made_of
            .as_ref()
            .is_some_and(|m| Rc::ptr_eq(m, &scene))
            || (self.tiles.size, self.tiles.scale) != (self.size, self.scale)
            || news;
        let high = self.size[1] as f32;
        let most = (scene.size[1] - high).max(0.0);
        if let Some(wish) = self.tiles.wish {
            if most >= wish || self.p.loading().loaded {
                self.tiles.wish = None;
                self.top = wish.min(most);
                self.p.scrolled_to(0.0, self.top.into());
                self.tiles.goes_to(self.top);
            }
        }
        if self.top > most {
            self.top = most;
            self.tiles.goes_to(most);
        }
        if is_new {
            self.tiles.takes(&scene, self.size, self.scale, news);
            self.refresh_lock();
        }
        let has_marks = self.marks_text();
        let go = self.tiles.go.take();
        let is_late = self.zones_due().is_some_and(|d| d <= Instant::now());
        if !is_new && go.is_none() && !has_marks && !self.tiles.owes && !is_late && self.shown {
            self.moved = false;
            return;
        }
        self.tiles.owes = false;
        self.tiles.plan += 1;
        // What is seen is there with the plan. A little more, as the window
        // may have gone on.
        let near = match self.tiles.speed == 0.0 {
            true => 0.0,
            false => high * 0.5,
        };
        for place in self.tiles.visible(self.top, near) {
            if self.tiles.have.get(&place).is_none_or(|h| h.old) {
                self.paints(place, true);
            }
        }
        let mut gone = self.tiles.far_away(self.top);
        self.tiles.have.retain(|place, h| {
            if h.old {
                gone.push(*place);
                self.tiles.later.insert(*place, Instant::now() + STAYS);
            }
            !h.old
        });
        self.finds_zones(is_new || is_late);
        self.tells_plan(&scene, go, &gone);
        self.numbers.paint += used() - before;
        self.numbers.frames += 1;
        if !self.shown {
            let begun = self.numbers.begun;
            self.numbers.first = begun.map_or(0.0, |b| b.elapsed().as_secs_f64());
        }
        (self.moved, self.shown) = (false, true);
        self.painted = Instant::now();
    }
    /// Has the window give up what is too far away to be of use.
    pub(super) fn gives_up_far_ones(&mut self) {
        let gone = self.tiles.far_away(self.top);
        if !gone.is_empty() {
            say(&Msg::new(b'g', 0).with(places(&gone)));
        }
    }
    /// Paints some of what will be seen soon. Not for long, as the page has
    /// other things to do.
    pub(super) fn paints_ahead(&mut self) {
        if !self.tiles.on || !self.shown || self.moved || self.touched || self.behind.rests() {
            return;
        }
        self.hears_of_pictures();
        self.tiles.finds_due();
        if !self.tiles.has_more() {
            return;
        }
        let (start, before) = (Instant::now(), used());
        let is_scrolled =
            { self.tiles.heard }.is_some_and(|h| h.elapsed() < Duration::from_millis(300));
        if !is_scrolled {
            self.tiles.speed = 0.0;
        }
        self.gives_up_far_ones();
        let most = Duration::from_millis(if is_scrolled { 25 } else { 10 });
        while start.elapsed() < most {
            // What is on the screen first, whatever its sheet.
            let [above, below] = self.tiles.ahead();
            let seen = self.tiles.next(self.top, 0.0, 0.0, false);
            let next = match seen.is_none() && self.awaits_the_screen() {
                true => None,
                false => seen.or_else(|| self.tiles.next(self.top, above, below, !is_scrolled)),
            };
            if next.is_none_or(|place| !self.paints(place, seen.is_some())) {
                self.tiles.rests = true;
                break;
            }
        }
        self.numbers.paint += used() - before;
    }
    /// Paints one tile and sends it, unless the window has the very same.
    /// Paints only the parts of a tile that are others now. False if it is not
    /// known which those are.
    fn paints_news(&mut self, place: Place, sheet: usize) -> bool {
        let Some(have) = self.tiles.have.get_mut(&place) else {
            return false;
        };
        let Some(parts) = have.news.take() else {
            return false;
        };
        let (scale, at) = (self.tiles.scale, have.at);
        let fonts = self.p.fonts();
        let plate = &mut self.tiles.plates[sheet];
        let all = [at[1], at[1] + at[3]].map(|y| y as f32 / scale);
        let lacks = self.photos.lacks(plate, all);
        let was = self.photos.put_in(plate, all);
        let holes = match parts.is_empty() {
            true => None,
            false => Some(Holes::of(plate, at, scale)),
        };
        for (part, holes) in parts.into_iter().zip(holes.iter().cycle()) {
            let window = window(at, scale);
            let (form, data) = holes.paint(&mut self.painter, &fonts, plate, window, part);
            // Another number for each of what it has been.
            have.mark = (have.mark ^ mark("part", &data)).rotate_left(7) | 1;
            let mut m = Msg::new(b'i', 0)
                .num(self.tiles.plan)
                .num(place.0)
                .num(place.1);
            let [l, t, r, b] = part;
            for v in [l, at[1] + t, r - l, b - t] {
                m = m.num(v);
            }
            let form = if form == "rgb" {
                "part"
            } else {
                "part with holes"
            };
            super::mouth::frame(&m.with(form), data);
        }
        swap(plate, was);
        (have.old, have.lacks) = (false, lacks);
        true
    }
    /// False if that has to wait: nobody sees it yet, and it lacks pictures that
    /// are being decoded.
    fn paints(&mut self, place: Place, is_seen: bool) -> bool {
        let scale = self.tiles.scale;
        let fonts = self.p.fonts();
        let Some(n) = self.tiles.plates.iter().position(|p| p.id == place.0) else {
            return true;
        };
        let at = self.tiles.part(&self.tiles.plates[n], place.1);
        let at = at.unwrap_or([0, place.1 * HIGH, 1, 1]);
        let all = [at[1], at[1] + at[3]].map(|y| y as f32 / scale);
        if !self.tiles.plates[n].scene.pictures.is_empty() {
            self.develops(n, all);
        }
        let lacks = self.photos.lacks(&self.tiles.plates[n], all);
        if !lacks.is_empty() && !is_seen && self.awaits_pictures() {
            return false;
        }
        if self.paints_news(place, n) {
            return true;
        }
        let plate = &mut self.tiles.plates[n];
        let was = self.photos.put_in(plate, all);
        let made = paint(&mut self.painter, &fonts, plate, place, at, scale);
        swap(plate, was);
        let mark = mark(made.form, &made.data);
        let was = self.tiles.have.get(&place);
        let is_there = was.is_some_and(|h| h.mark == mark && h.at == made.at);
        self.tiles.have.insert(
            place,
            Have {
                at: made.at,
                mark,
                lacks,
                old: false,
                news: None,
                is_whole: made.form == "rgb" || (made.form == "rgba" && made.at == at),
            },
        );
        if !is_there {
            let plan = self.tiles.plan;
            let mut m = Msg::new(b'i', 0)
                .num(plan)
                .num(made.place.0)
                .num(made.place.1);
            for v in made.at {
                m = m.num(v);
            }
            super::mouth::frame(&m.with(made.form), made.data);
        }
        true
    }
    fn tells_plan(&mut self, scene: &Scene, go: Option<Go>, gone: &[Place]) {
        let holes = self.holes();
        let mut t = &mut self.tiles;
        let go = match go {
            None => String::new(),
            Some(go) => {
                t.moves += 1;
                match go {
                    Go::To(y) => format!("to {y}"),
                    Go::By(y) => format!("by {y}"),
                }
            }
        };
        let mut sheets = String::new();
        for p in &t.plates {
            let _ = write!(sheets, "{} ", p.id);
            match &p.way {
                Way::Page => sheets.push_str("page"),
                Way::Screen => sheets.push_str("screen"),
                Way::Moved([x, y]) => _ = write!(sheets, "moved:{x},{y}"),
                Way::Stick(all) => {
                    let or = |v: Option<f32>| v.map_or("-".into(), |v| v.to_string());
                    let one = |s: &kobo_paint::scene::Stick| {
                        format!("{},{},{},{}", or(s.top), or(s.bottom), s.least, s.most)
                    };
                    let all: Vec<String> = all.iter().map(one).collect();
                    let _ = write!(sheets, "stick:{}", all.join(";"));
                }
            }
            if let Some([l, t, r, b]) = p.clip {
                let _ = write!(sheets, " {l},{t},{r},{b}");
            }
            sheets.push('\n');
        }
        let Color([r, g, b, a]) = scene.ground;
        // As the painter does it: below it there is white paper.
        let on_white = |c: u8| {
            let (c, a) = (u32::from(c), u32::from(a));
            (c * a + 255 * (255 - a)) / 255
        };
        t = &mut self.tiles;
        let m = Msg::new(b'f', 0)
            .num(t.plan)
            .num(t.size[0])
            .num(t.size[1])
            .num(scene.size[1])
            .num(t.scale)
            .with([r, g, b].map(|c| on_white(c).to_string()).join(","))
            .num(t.moves)
            .with(go)
            .num(u8::from(t.is_locked))
            .with(sheets)
            .with(&*t.zones)
            .with(places(gone))
            .with(&*t.marks)
            .with(holes);
        say(&m);
    }
    /// The text that is marked, by its places in the page. True if that has
    /// changed.
    fn marks_text(&mut self) -> bool {
        if self.p.is_aside() {
            return false;
        }
        let marked = self.p.act(|vm| Ok(super::marks::marked(vm)));
        let mut all = String::new();
        let screens: Vec<_> = { self.tiles.plates.iter() }
            .filter(|p| p.way == Way::Screen)
            .map(|p| p.sides)
            .collect();
        for r in marked.unwrap_or_default().iter().take(3000) {
            let (x, y) = (r.x as f32, r.y as f32);
            let (w, h) = (r.width as f32, r.height as f32);
            let (mx, my) = (x + w / 2.0, y + h / 2.0);
            let stays = |s: &[f32; 4]| mx > s[0] && mx < s[2] && my > s[1] && my < s[3];
            let _ = match screens.len() == 1 && screens.iter().any(stays) {
                true => writeln!(all, "s {x} {y} {w} {h}"),
                false => writeln!(all, "p {x} {} {w} {h}", y + self.top),
            };
        }
        let is_new = all != self.tiles.marks;
        self.tiles.marks = all;
        is_new
    }
    /// When the wheel is to be looked at again, for a change that came too soon
    /// after the last. It may have been the last one of all: a box that was
    /// closed would keep the wheel from the page for ever.
    pub(super) fn zones_due(&mut self) -> Option<Instant> {
        let looked = self.tiles.looked.filter(|_| self.tiles.is_late);
        looked.filter(|_| !self.p.is_aside()).map(|l| l + ZONES)
    }
    /// Where the wheel is not for the page as a whole: boxes with more in them
    /// than they show, and those whose scripts want to be asked first.
    fn finds_zones(&mut self, is_new: bool) {
        let is_time = self.tiles.looked.is_none_or(|l| l.elapsed() > ZONES);
        if self.p.is_aside() || !is_new || !is_time {
            self.tiles.is_late |= is_new;
            return;
        }
        self.tiles.is_late = false;
        self.tiles.looked = Some(Instant::now());
        let view = self.size.map(f64::from);
        let found = self.p.act(move |vm| {
            let kind = vm.intern("wheel");
            let down = kobo_page::ui::scrolled(page(vm)).1;
            let found = kobo_page::geometry::ask(vm, |b, p| {
                let mut all: Vec<(kobo_dom::NodeId, bool)> = Vec::new();
                let asks = |n| {
                    let heard = p.wrapper(n).and_then(|o| p.listeners.get(&o));
                    heard.is_some_and(|l| {
                        l.iter().any(|l| l.kind == kind && l.passive != Some(true))
                    })
                };
                let doc = p.main_doc();
                let window = p.window_showing(doc).and_then(|o| p.listeners.get(&o));
                let everywhere = asks(doc)
                    || window.is_some_and(|l| {
                        l.iter().any(|l| l.kind == kind && l.passive != Some(true))
                    });
                for n in p.dom.descendants(doc) {
                    if !p.dom.is_element(n) || !b.has_box(n) {
                        continue;
                    }
                    let look = b.dress(n).map(|d| d.look.overflow);
                    let is_root = p.dom.document_element(doc) == Some(n);
                    let scrolls = !is_root && look.is_some_and(|o| o.contains(&Overflow::Scroll));
                    let has_frame = kobo_page::frame::shown_in(p, n).is_some();
                    let asks = asks(n);
                    if scrolls || has_frame || asks {
                        all.push((n, asks));
                    }
                }
                let mut out = String::new();
                if everywhere {
                    out.push_str("p a -1e7 -1e7 1e7 1e7\n");
                }
                let mut count = 0;
                for (n, asks) in all {
                    let Some(r) = b.border(p, n).filter(|r| r.width > 0.0 && r.height > 0.0) else {
                        continue;
                    };
                    // Which ways there is something left to see.
                    let mut ways = String::new();
                    if asks {
                        ways.push('a');
                    } else {
                        let (pane, reach, [w, h]) = match kobo_page::frame::shown_in(p, n) {
                            Some(doc) => {
                                let Some(root) = p.dom.document_element(doc) else {
                                    continue;
                                };
                                let pane = scroll::Pane::Window(doc);
                                (pane, b.reach(p, root), scroll_view(b, doc))
                            }
                            None => {
                                let [_, _, w, h] = b.client(p, n);
                                (scroll::Pane::Element(n), b.reach(p, n), [w, h])
                            }
                        };
                        let own = b.dress(n).map(|d| d.look.overflow);
                        let is_frame = matches!(pane, scroll::Pane::Window(_));
                        let may =
                            |i: usize| is_frame || own.is_some_and(|o| o[i] == Overflow::Scroll);
                        let at = match pane {
                            scroll::Pane::Element(n) => b.scrolled_by(n).map(f64::from),
                            scroll::Pane::Window(d) => {
                                let root = p.dom.document_element(d);
                                root.map_or([0.0; 2], |r| b.scrolled_by(r).map(f64::from))
                            }
                        };
                        for (c, is) in [
                            ('u', may(1) && at[1] > reach[1].min(0.0) + 0.5),
                            ('d', may(1) && at[1] < reach[3] - h - 0.5),
                            ('l', may(0) && at[0] > reach[0].min(0.0) + 0.5),
                            ('r', may(0) && at[0] < reach[2] - w - 0.5),
                        ] {
                            if is {
                                ways.push(c);
                            }
                        }
                        if ways.is_empty() {
                            continue;
                        }
                    }
                    let stays = std::iter::once(n).chain(p.dom.ancestors(n)).any(|a| {
                        b.dress(a)
                            .is_some_and(|d| d.look.position == Position::Fixed)
                    });
                    let [w, h] = view;
                    if stays
                        && (r.x >= w || r.y >= h || r.x + r.width <= 0.0 || r.y + r.height <= 0.0)
                    {
                        continue;
                    }
                    let down = if stays { 0.0 } else { down };
                    let _ = writeln!(
                        out,
                        "{} {ways} {} {} {} {}",
                        if stays { 's' } else { 'p' },
                        r.x,
                        r.y + down,
                        r.x + r.width,
                        r.y + down + r.height,
                    );
                    count += 1;
                    if count >= 300 {
                        break;
                    }
                }
                out
            });
            Ok(found)
        });
        if let Some(zones) = found.flatten() {
            self.tiles.zones = zones;
        }
    }

    /// Viewport overflow can change without moving a single pixel. It also
    /// belongs to the computed style, not the root's layout box.
    pub(super) fn refresh_lock(&mut self) {
        if !self.tiles.on || self.p.is_aside() {
            return;
        }
        let p = self.p.page();
        let is_held = !scroll::by_hand(p, scroll::Pane::Window(p.main_doc()))[1];
        let [w, h] = self.size.map(|v| v as f32);
        let covers = |p: &Plate| {
            let [l, t, r, b] = p.sides;
            p.way == Way::Screen && (r - l) * (b - t) > w * h / 4.0
        };
        let high = self.scene.as_ref().map_or(0.0, |s| s.size[1]);
        let locked = is_held && (self.tiles.plates.iter().any(covers) || high < h * 1.3);
        if locked != self.tiles.is_locked {
            self.tiles.is_locked = locked;
            self.tiles.owes = true;
            self.moved = true;
        }
    }
}
fn scroll_view(b: &kobo_page::boxes::Boxes, doc: kobo_dom::NodeId) -> [f64; 2] {
    b.shown(doc)
        .map_or([0.0; 2], |d| d.flow.view().map(f64::from))
}
fn places(all: &[Place]) -> String {
    let mut out = String::new();
    for (id, row) in all {
        let _ = write!(out, "{id}:{row} ");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use kobo_paint::scene::{Rect, Shape};

    #[test]
    fn visible_plan_matches_repeated_nearest_tile() {
        let scene = Rc::new(Scene {
            size: [640.0, 9000.0],
            ..Scene::default()
        });
        for speed in [0.0, -400.0, 400.0] {
            let mut tiles = Tiles::default();
            tiles.takes(&scene, [640, 1024], 2.0, false);
            tiles.speed = speed;
            let top = 2500.0;
            let near = 512.0;
            let plan: Vec<_> = tiles.visible(top, near).collect();
            assert!(plan.len() >= 3);
            for place in plan {
                assert_eq!(tiles.next(top, near, near, false), Some(place));
                tiles.have.insert(
                    place,
                    Have {
                        at: [0; 4],
                        mark: 0,
                        lacks: Default::default(),
                        old: false,
                        news: None,
                        is_whole: true,
                    },
                );
            }
            assert!(tiles.visible(top, near).next().is_none());
        }
    }

    #[test]
    fn tiles_outlast_another_height_of_the_window_but_not_another_width() {
        let scene = Rc::new(Scene {
            size: [640.0, 9000.0],
            ..Scene::default()
        });
        let mut tiles = Tiles::default();
        tiles.takes(&scene, [640, 1024], 2.0, false);
        let there = Have {
            at: [0, 0, 1280, HIGH],
            mark: 7,
            lacks: Default::default(),
            old: false,
            news: None,
            is_whole: true,
        };
        let place = (tiles.plates[0].id, 0);
        tiles.have.insert(place, there);
        // A bar of tabs has come above the page.
        tiles.takes(&scene, [640, 996], 2.0, false);
        let have = &tiles.have[&place];
        assert_eq!((have.old, have.mark), (false, 7));
        tiles.takes(&scene, [600, 996], 2.0, false);
        let have = &tiles.have[&place];
        assert_eq!((have.old, have.mark), (true, 0));
    }

    #[test]
    fn a_page_behind_keeps_its_screen_and_nothing_around_it() {
        let scene = Rc::new(Scene {
            size: [640.0, 9000.0],
            ..Scene::default()
        });
        let mut tiles = Tiles::default();
        tiles.takes(&scene, [640, 1024], 2.0, false);
        let (top, id) = (2560.0, tiles.plates[0].id);
        let all = tiles.rows(&tiles.plates[0], top, 2000.0, 2000.0);
        for row in all.clone() {
            let there = Have {
                at: [0; 4],
                mark: 0,
                lacks: Default::default(),
                old: false,
                news: None,
                is_whole: true,
            };
            tiles.have.insert((id, row), there);
        }
        tiles.is_seen(false);
        let gone = tiles.far_away(top);
        let mut left: Vec<i32> = tiles.have.keys().map(|p| p.1).collect();
        left.sort_unstable();
        // A screen of 2048 dots that begins with a tile.
        assert_eq!(left, [10, 11, 12, 13]);
        assert_eq!(gone.len() + left.len(), all.len());
        let [above, below] = tiles.ahead();
        assert_eq!(tiles.next(top, above, below, false), None);
        // What is around it is made again once somebody looks.
        tiles.is_seen(true);
        let [above, below] = tiles.ahead();
        assert!(tiles.next(top, above, below, false).is_some());
    }

    fn fill(at: [f32; 2], size: [f32; 2], brush: Brush) -> Item {
        Item::Fill {
            shape: Shape {
                rect: Rect { at, size },
                ..Shape::default()
            },
            brush,
        }
    }
    /// What is painted for the first row of each sheet.
    fn made(items: Vec<Item>) -> Vec<Made> {
        let scene = Rc::new(Scene {
            size: [8.0, 4.0],
            ground: Color([200, 200, 200, 255]),
            items,
            ..Scene::default()
        });
        let (mut painter, fonts) = (Painter::new(), FontBook::new());
        let all = split(&scene, [8.0, 4.0], &mut Movers::default()).into_iter();
        all.map(|mut p| paint(&mut painter, &fonts, &mut p, (0, 0), [0, 0, 8, 4], 1.0))
            .collect()
    }
    const RED: Brush = Brush::Solid(Color([255, 0, 0, 255]));
    fn film(alpha: u8) -> Item {
        fill(
            [2.0, 0.0],
            [4.0, 4.0],
            Brush::Film(7, Color([0, 0, 0, alpha])),
        )
    }

    #[test]
    fn a_film_covers_what_is_behind_it_on_its_own_sheet() {
        let all = made(vec![fill([0.0, 0.0], [8.0, 4.0], RED), film(255)]);
        assert_eq!((all.len(), all[0].form), (1, "rgba"));
        assert_eq!(all[0].data[..4], [255, 0, 0, 255]);
        assert_eq!(all[0].data[12..16], [0; 4]);
    }
    #[test]
    fn a_picture_that_moves_has_only_its_own_place_painted_again() {
        let to = Rect {
            at: [4.0, 10.0],
            size: [2.0, 20.0],
        };
        let picture = Item::Image {
            image: kobo_paint::scene::Image {
                size: [0; 2],
                rgba: Rc::new([]),
            },
            to,
            shown: Shape {
                rect: to,
                ..Shape::default()
            },
            repeats: [false; 2],
            pixelated: false,
        };
        let scene = Rc::new(Scene {
            size: [80.0, HIGH as f32 * 2.0],
            items: vec![fill([0.0, 0.0], [80.0, 40.0], RED), picture],
            pictures: vec![kobo_paint::scene::Source {
                item: 1,
                fixed: false,
                address: "/a".into(),
            }],
            ..Scene::default()
        });
        let mut t = Tiles::default();
        t.takes(&scene, [80, HIGH as u32 * 2], 1.0, false);
        for row in 0..2 {
            let have = Have {
                at: [0, row * HIGH, 80, HIGH],
                mark: 1,
                lacks: Vec::new(),
                old: false,
                news: None,
                is_whole: true,
            };
            t.have.insert((0, row), have);
        }
        t.shows_others(&|n| n == "/b", Some(0.0));
        assert!(t.have.values().all(|h| !h.old));
        t.shows_others(&|n| n == "/a", Some(0.0));
        let of = |row| &t.have[&(0, row)];
        assert!(of(0).old && !of(1).old);
        let [l, top, r, b] = of(0).news.as_ref().expect("a part")[0];
        assert!((1..=4).contains(&l) && (6..=10).contains(&r), "{l} {r}");
        assert!(
            (6..=10).contains(&top) && (30..=34).contains(&b),
            "{top} {b}"
        );
    }
    #[test]
    fn what_is_moved_gets_a_sheet_that_is_painted_once() {
        let scene = |x: f32| {
            let slid = kobo_paint::scene::Layer {
                matrix: Some([1.0, 0.0, 0.0, 1.0, x, 3.0]),
                mover: 9,
                ..Default::default()
            };
            Rc::new(Scene {
                size: [400.0, 300.0],
                items: vec![
                    fill([0.0, 0.0], [400.0, 300.0], RED),
                    Item::layer(slid),
                    fill([-20.0, 10.0], [50.0, 50.0], RED),
                    Item::Pop,
                    fill([100.0, 0.0], [60.0, 60.0], RED),
                    fill([0.0, 200.0], [9.0, 9.0], RED),
                ],
                ..Scene::default()
            })
        };
        let mut t = Tiles::default();
        let mut take = |x: f32| {
            t.takes(&scene(x), [400, 300], 1.0, false);
            let ways: Vec<Way> = t.plates.iter().map(|p| p.way.clone()).collect();
            let own = t.plates.get(1).map(|p| (p.id, p.scene.clone(), p.sides));
            (ways, own)
        };
        // Nobody knows yet that it moves.
        assert_eq!(take(0.0).0, [Way::Page]);
        let (ways, one) = take(5.0);
        let Way::Moved([x, y]) = ways[1] else {
            panic!("{ways:?}");
        };
        let (_, sheet, sides) = one.clone().expect("a sheet");
        assert_eq!([x + sides[0], y + sides[1]], [-15.0, 13.0]);
        assert_eq!(ways.len(), 2);
        // It gets below something, which has to be above it from then on.
        let (ways, two) = take(90.0);
        assert_eq!(ways.len(), 3);
        assert_eq!(ways[2], Way::Page);
        let two = two.expect("a sheet");
        assert_eq!((two.0, two.2), (one.expect("a sheet").0, sides));
        assert_eq!(two.1.items, sheet.items);
        assert_eq!(take(5.0).0.len(), 3);
        let over = &t.plates[2].scene.items;
        assert_eq!(over.len(), 1, "{over:?}");
    }
    #[test]
    fn what_is_new_at_the_edge_of_a_sheet_stays_within_its_tile() {
        let scene = |y: f32| {
            Rc::new(Scene {
                size: [80.0, HIGH as f32],
                items: vec![
                    fill([0.0, 0.0], [80.0, HIGH as f32], RED),
                    film(0),
                    fill([2.0, 0.0], [40.0, 400.0], RED),
                    fill([2.0, y], [9.0, 9.0], Brush::Solid(Color([0, 0, 255, 255]))),
                ],
                ..Scene::default()
            })
        };
        let size = [80, HIGH as u32];
        let mut t = Tiles::default();
        t.takes(&scene(100.0), size, 1.0, false);
        let sheet = &t.plates[1];
        let (place, at) = ((sheet.id, 0), t.part(sheet, 0).expect("a tile"));
        assert_eq!(at[0], 1);
        let have = Have {
            at,
            mark: 1,
            lacks: Vec::new(),
            old: false,
            news: None,
            is_whole: true,
        };
        t.have.insert(place, have);
        t.takes(&scene(300.0), size, 1.0, false);
        let news = t.have[&place].news.as_ref().expect("parts of it");
        assert!(!news.is_empty());
        for [l, top, r, b] in news {
            assert!(*l >= at[0] && *r <= at[0] + at[2] && l < r, "{news:?}");
            assert!(*top >= 0 && *b <= at[3] && top < b, "{news:?}");
        }
    }
    #[test]
    fn a_sheet_that_gets_shorter_says_which_of_its_tiles_are_gone() {
        let high = HIGH as f32;
        let scene = |panel: f32| {
            Rc::new(Scene {
                size: [8.0, high * 4.0],
                items: vec![
                    fill([0.0, 0.0], [8.0, high * 4.0], RED),
                    film(0),
                    fill([0.0, 0.0], [8.0, panel], RED),
                ],
                ..Scene::default()
            })
        };
        let size = [8, HIGH as u32 * 4];
        let mut t = Tiles::default();
        t.takes(&scene(high * 3.0), size, 1.0, false);
        let over = t.plates[1].id;
        for row in 0..3 {
            let have = Have {
                at: [0, row * HIGH, 8, HIGH],
                mark: 1,
                lacks: Vec::new(),
                old: false,
                news: None,
                is_whole: false,
            };
            t.have.insert((over, row), have);
        }
        t.takes(&scene(high - 2.0), size, 1.0, false);
        let mut gone = t.far_away(0.0);
        gone.extend(t.have.iter().filter(|h| h.1.old).map(|h| *h.0));
        gone.sort_unstable();
        assert!(gone.ends_with(&[(over, 1), (over, 2)]), "{gone:?}");
        // The painter does not look for something there either.
        assert_eq!(t.rows(&t.plates[1], 0.0, 0.0, 0.0), 0..1);
    }
    #[test]
    fn what_is_seen_through_has_a_sheet_above_all_that_is_behind_it() {
        let over = fill([3.0, 1.0], [1.0, 1.0], RED);
        let behind = fill([0.0, 0.0], [8.0, 4.0], RED);
        let all = made(vec![behind.clone(), film(0), over]);
        assert_eq!(all.len(), 2);
        // What is behind it is all there, and only what is over it above that.
        assert_eq!((all[0].form, &all[0].data[..]), ("flat", &[255, 0, 0][..]));
        assert_eq!((all[1].form, all[1].at), ("rgba", [3, 1, 1, 1]));
        assert_eq!(all[1].data, [255, 0, 0, 255]);
        // With nothing over it there is no tile in its way.
        assert_eq!(made(vec![behind, film(0)])[1].form, "none");
    }
}
