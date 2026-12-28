//! Takes a page apart into sheets that move in their own ways when it is
//! scrolled: the page itself, what stays in its place on the screen, and what
//! sticks to an edge of it for a while. Each is painted by itself, and the
//! window slides them over each other without asking the page.
//!
//! What is painted over something that moves otherwise has to be on a sheet
//! above it, so there may be more than one that moves with the page.

use kobo_paint::raster::Bands;
use kobo_paint::scene::{Brush, Item, Layer, Letters, Rect, Run, Scene, Source, Stick};
use std::rc::Rc;

/// From the left, the top, the right and the bottom edge, in CSS pixels.
pub type Sides = [f32; 4];
const NOWHERE: Sides = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];

/// How a sheet moves.
#[derive(Clone, Debug, PartialEq)]
pub enum Way {
    Page,
    Screen,
    /// With the page, and further as each of these says.
    Stick(Vec<Stick>),
}
impl Way {
    /// How far down from its own place it is on a screen, before the page as
    /// such is moved.
    pub fn moved(&self, top: f32, bottom: f32) -> f32 {
        match self {
            Way::Page => 0.0,
            Way::Screen => top,
            Way::Stick(all) => all.iter().map(|s| s.moved(top, bottom)).sum(),
        }
    }
}

pub struct Plate {
    /// The same for the same sheet of the next scene, as far as one can tell.
    pub id: u32,
    pub way: Way,
    /// Nothing of it is seen outside of this part of the page.
    pub clip: Option<Sides>,
    pub sides: Sides,
    /// Others are seen through it. Only the lowest covers everything.
    pub is_clear: bool,
    pub scene: Rc<Scene>,
    pub bands: Bands,
}
/// More than this do not stick: a table may have a thousand cells that do.
const MOST_STUCK: usize = 40;
/// So many rectangles of a sheet are told apart when something is put above it.
const MOST_RECTS: usize = 48;

struct Making {
    way: Way,
    clip: Option<Sides>,
    items: Vec<Item>,
    pictures: Vec<Source>,
    rects: Vec<Sides>,
    /// The layers of the page that are open at its end.
    open: Vec<usize>,
}
impl Making {
    fn new(way: Way, clip: Option<Sides>) -> Self {
        Making {
            way,
            clip,
            items: Vec::new(),
            pictures: Vec::new(),
            rects: Vec::new(),
            open: Vec::new(),
        }
    }
    fn touches(&mut self, s: Sides) {
        if s[0] > s[2] {
            return;
        }
        if self.rects.len() >= MOST_RECTS {
            let all = self.rects.drain(..).fold(NOWHERE, both);
            self.rects.push(all);
        }
        self.rects.push(s);
    }
    /// Whether it may ever be behind or before something at this place of the
    /// page, wherever the page is scrolled to.
    fn meets(&self, s: Sides, far: f32) -> bool {
        self.rects.iter().any(|r| {
            let mut r = *r;
            match &self.way {
                Way::Page => {}
                Way::Screen => r[3] += far,
                Way::Stick(all) => {
                    for s in all {
                        r[1] += if s.bottom.is_some() { s.least } else { 0.0 };
                        r[3] += if s.top.is_some() { s.most } else { 0.0 };
                    }
                }
            }
            r[0] < s[2] && r[2] > s[0] && r[1] < s[3] && r[3] > s[1]
        })
    }
}

struct Split<'a> {
    scene: &'a Scene,
    /// The end of the layer that begins at each place.
    ends: Vec<usize>,
    /// How many layers before each place stick.
    sticks: Vec<u32>,
    /// The address of the picture at each place, for those that have one.
    named: std::collections::HashMap<usize, Rc<str>>,
    named_fixed: std::collections::HashMap<usize, Rc<str>>,
    all: Vec<Making>,
    /// How much of what stays in its place was dealt with.
    next: usize,
    view: [f32; 2],
    far: f32,
}

/// `view` is the size of the window.
pub fn split(scene: &Rc<Scene>, view: [f32; 2]) -> Vec<Plate> {
    let sticks = |i: &Item| matches!(i, Item::Push(l) if l.stick.is_some()) || is_clear(i);
    let page = [0.0, 0.0, view[0].max(scene.size[0]), scene.size[1]];
    if scene.fixed.is_empty() && !scene.items.iter().any(sticks) {
        return vec![Plate {
            id: 0,
            way: Way::Page,
            clip: None,
            sides: page,
            is_clear: false,
            scene: scene.clone(),
            bands: Bands::of(scene),
        }];
    }
    let named = |fixed: bool| {
        let all = scene.pictures.iter().filter(move |s| s.fixed == fixed);
        all.map(|s| (s.item, s.address.clone())).collect()
    };
    let mut s = Split {
        scene,
        ends: ends(&scene.items),
        sticks: Vec::with_capacity(scene.items.len() + 1),
        named: named(false),
        named_fixed: named(true),
        all: vec![Making::new(Way::Page, None)],
        next: 0,
        view,
        far: (scene.size[1] - view[1]).max(0.0),
    };
    let mut count = 0;
    s.sticks.push(0);
    for i in &scene.items {
        count += u32::from(sticks(i));
        s.sticks.push(count);
    }
    s.walk(0, scene.items.len(), &mut Vec::new(), None);
    s.fixed_before(usize::MAX);
    let mut counts = [0; 3];
    let made = s.all.into_iter().enumerate();
    made.filter(|(n, m)| *n == 0 || !m.items.is_empty())
        .map(|(n, mut m)| {
            m.items.extend(m.open.iter().map(|_| Item::Pop));
            let kind = match m.way {
                Way::Page => 0,
                Way::Screen => 1,
                Way::Stick(_) => 2,
            };
            let id = kind as u32 * 10_000 + counts[kind];
            counts[kind] += 1;
            let sides = match n {
                0 => page,
                _ => m.rects.iter().copied().fold(NOWHERE, both),
            };
            if n > 0 {
                (m.items, m.pictures) = as_it_is(m.items, m.pictures);
            }
            let scene = Rc::new(Scene {
                size: [page[2], page[3].max(view[1])],
                ground: scene.ground,
                items: m.items,
                pictures: m.pictures,
                ..Scene::default()
            });
            Plate {
                id,
                way: m.way,
                clip: m.clip,
                sides,
                is_clear: n > 0,
                bands: Bands::of(&scene),
                scene,
            }
        })
        .collect()
}

impl Split<'_> {
    /// Goes over what is within some layers and nothing else.
    fn walk(&mut self, from: usize, to: usize, within: &mut Vec<usize>, clip: Option<Sides>) {
        let scene = self.scene;
        let mut i = from;
        while i < to {
            if within.is_empty() {
                self.fixed_before(i);
            }
            let Item::Push(l) = &scene.items[i] else {
                if !matches!(scene.items[i], Item::Pop) {
                    self.put(i, i + 1, within);
                }
                i += 1;
                continue;
            };
            let end = self.ends[i].min(to);
            let after = (end + 1).min(to);
            let has_stuck = self.sticks[end] > self.sticks[i];
            let stuck = self.all.iter().filter(|m| matches!(m.way, Way::Stick(_)));
            if !has_stuck || stuck.count() >= MOST_STUCK {
                self.put(i, after, within);
            } else if let Some(s) = l.stick {
                self.stick(i, after, s, clip);
            } else if l.is_only_a_frame() {
                let own = l.clip.map(|c| sides(&c.rect));
                let clip = match (clip, own) {
                    (Some(a), Some(b)) => Some(within_both(a, b)),
                    (a, b) => a.or(b),
                };
                within.push(i);
                self.walk(i + 1, end, within, clip);
                within.pop();
            } else {
                self.put(i, after, within);
            }
            i = after;
        }
    }
    /// The lowest that moves with the page and is above all that is here.
    fn above(&mut self, s: Sides) -> usize {
        let far = self.far;
        let over = self.all.iter().skip(1).rposition(|m| m.meets(s, far));
        let at = over.map_or(0, |n| n + 1);
        let above = self.all.iter().skip(at).position(|m| m.way == Way::Page);
        above.map_or_else(
            || {
                self.all.push(Making::new(Way::Page, None));
                self.all.len() - 1
            },
            |n| at + n,
        )
    }
    /// Puts something that moves with the page above all that it may cover.
    fn put(&mut self, from: usize, to: usize, within: &[usize]) {
        let mut at = 0;
        let is_alone = from + 1 == to && is_clear(&self.scene.items[from]);
        if self.all.len() > 1 || is_alone {
            let mut s = reach(&self.scene.items[from..to]);
            for w in within {
                if let Item::Push(l) = &self.scene.items[*w] {
                    s = l.clip.map_or(s, |c| within_both(s, sides(&c.rect)));
                }
            }
            if s[0] >= s[2] || s[1] >= s[3] {
                return;
            }
            at = match is_alone {
                // All that is there already is seen through it.
                true => {
                    self.all.push(Making::new(Way::Page, None));
                    self.all.len() - 1
                }
                false => self.above(s),
            };
            if at > 0 {
                self.all[at].touches(s);
            }
        }
        let scene = self.scene;
        let to_it = &mut self.all[at];
        // The layers around it are open there already, or have to be.
        let same = to_it.open.iter().zip(within).take_while(|(a, b)| a == b);
        let same = same.count();
        for _ in same..to_it.open.len() {
            to_it.items.push(Item::Pop);
        }
        to_it.open.truncate(same);
        for w in &within[same..] {
            to_it.items.push(scene.items[*w].clone());
            to_it.open.push(*w);
        }
        for i in from..to {
            if let Some(address) = self.named.get(&i) {
                to_it.pictures.push(Source {
                    item: to_it.items.len(),
                    fixed: false,
                    address: address.clone(),
                });
            }
            to_it.items.push(scene.items[i].clone());
        }
    }
    fn stick(&mut self, from: usize, to: usize, s: Stick, clip: Option<Sides>) {
        let way = Way::Stick(vec![s]);
        let last = self.all.last();
        if last.is_none_or(|m| m.way != way || m.clip != clip) {
            self.all.push(Making::new(way, clip));
        }
        let scene = self.scene;
        let Some(m) = self.all.last_mut() else { return };
        m.touches(reach(&scene.items[from..to]));
        for i in from..to {
            if let Some(address) = self.named.get(&i) {
                m.pictures.push(Source {
                    item: m.items.len(),
                    fixed: false,
                    address: address.clone(),
                });
            }
            let mut item = scene.items[i].clone();
            if let (true, Item::Push(l)) = (i == from, &mut item) {
                l.stick = None;
            }
            m.items.push(item);
        }
    }
    /// What stays in its place and is painted before this of the items.
    fn fixed_before(&mut self, at: usize) {
        let scene = self.scene;
        let done = scene.between.iter().filter(|b| b.0 as usize <= at);
        let mut to = done.map(|b| b.1 as usize).max().unwrap_or(0);
        if at == usize::MAX {
            to = scene.fixed.len();
        }
        let to = to.min(scene.fixed.len());
        if to <= self.next {
            return;
        }
        let from = std::mem::replace(&mut self.next, to);
        let screen = [0.0, 0.0, self.view[0], self.view[1]];
        let s = within_both(reach(&scene.fixed[from..to]), screen);
        // Many a menu waits beside the screen.
        if s[0] >= s[2] || s[1] >= s[3] {
            return;
        }
        if self.all.last().is_none_or(|m| m.way != Way::Screen) {
            self.all.push(Making::new(Way::Screen, None));
        }
        let Some(m) = self.all.last_mut() else { return };
        // Each part by itself, so that what is between them is free.
        let part = &scene.fixed[from..to];
        let ends = ends(part);
        let mut i = 0;
        while i < part.len() {
            let after = (ends[i] + 1).min(part.len());
            m.touches(within_both(reach(&part[i..after]), screen));
            i = after;
        }
        for i in from..to {
            if let Some(address) = self.named_fixed.get(&i) {
                m.pictures.push(Source {
                    item: m.items.len(),
                    fixed: false,
                    address: address.clone(),
                });
            }
            m.items.push(scene.fixed[i].clone());
        }
    }
}

/// Text is made to stand out from what is behind it as it is painted, and
/// nobody knows yet what will be behind this.
fn as_it_is(items: Vec<Item>, mut pictures: Vec<Source>) -> (Vec<Item>, Vec<Source>) {
    let mut out = Vec::with_capacity(items.len());
    let mut next = 0;
    for (i, item) in items.into_iter().enumerate() {
        while pictures.get(next).is_some_and(|s| s.item == i) {
            pictures[next].item = out.len();
            next += 1;
        }
        match item {
            Item::Text(mut run) => {
                run.edged = true;
                out.push(Item::Text(run));
            }
            Item::Lines(all) => all.each(
                |_| true,
                |l| {
                    out.push(Item::Text(Run {
                        face: l.face,
                        size: l.size,
                        at: l.at,
                        glyphs: l.glyphs.into(),
                        color: l.color,
                        fake_bold: l.fake_bold,
                        fake_italic: l.fake_italic,
                        blur: l.blur,
                        stroke: l.stroke,
                        edged: true,
                    }));
                },
            ),
            _ => out.push(item),
        }
    }
    (out, pictures)
}
/// The window shows something here that has other things behind it.
fn is_clear(i: &Item) -> bool {
    matches!(i, Item::Fill { brush: Brush::Film(_, c), .. } if c.0[3] == 0)
}
/// The place of the end of the layer that begins at each place, and of all
/// other things their own.
fn ends(items: &[Item]) -> Vec<usize> {
    let mut out: Vec<usize> = (0..items.len()).collect();
    let mut open = Vec::new();
    for (i, item) in items.iter().enumerate() {
        match item {
            Item::Push(_) => open.push(i),
            Item::Pop => {
                if let Some(from) = open.pop() {
                    out[from] = i;
                }
            }
            _ => {}
        }
    }
    for from in open {
        out[from] = items.len();
    }
    out
}
fn both(a: Sides, b: Sides) -> Sides {
    [
        a[0].min(b[0]),
        a[1].min(b[1]),
        a[2].max(b[2]),
        a[3].max(b[3]),
    ]
}
fn within_both(a: Sides, b: Sides) -> Sides {
    [
        a[0].max(b[0]),
        a[1].max(b[1]),
        a[2].min(b[2]),
        a[3].min(b[3]),
    ]
}
fn sides(r: &Rect) -> Sides {
    [r.at[0], r.at[1], r.at[0] + r.size[0], r.at[1] + r.size[1]]
}
fn grown(s: Sides, by: f32) -> Sides {
    [s[0] - by, s[1] - by, s[2] + by, s[3] + by]
}
fn moved(s: Sides, by: [f32; 2]) -> Sides {
    [s[0] + by[0], s[1] + by[1], s[2] + by[0], s[3] + by[1]]
}

/// All that some whole layers and other things may touch.
fn reach(items: &[Item]) -> Sides {
    let mut open: Vec<(&Layer, Sides)> = Vec::new();
    let mut all = NOWHERE;
    let mut add = |open: &mut Vec<(&Layer, Sides)>, s: Sides| {
        if s[0] <= s[2] && s[1] <= s[3] {
            let to = open.last_mut().map_or(&mut all, |o| &mut o.1);
            *to = both(*to, s);
        }
    };
    for item in items {
        match item {
            Item::Push(l) => open.push((l, NOWHERE)),
            Item::Pop => {
                if let Some((l, s)) = open.pop() {
                    add(&mut open, seen(l, s));
                }
            }
            _ => add(&mut open, place(item)),
        }
    }
    while let Some((l, s)) = open.pop() {
        add(&mut open, seen(l, s));
    }
    all
}
/// Where what is in a layer is seen once that has been done to it.
fn seen(l: &Layer, mut s: Sides) -> Sides {
    if s[0] > s[2] || l.opacity.is_some_and(|o| o <= 0.0) {
        return NOWHERE;
    }
    if let Some(c) = &l.clip {
        s = within_both(s, sides(&c.rect));
        if s[0] > s[2] || s[1] > s[3] {
            return NOWHERE;
        }
    }
    if l.blur > 0.0 {
        s = grown(s, l.blur * 3.2 + 2.0);
    }
    if let Some(d) = &l.shadow {
        s = both(s, moved(grown(s, d.sigma * 3.2 + 2.0), d.offset));
    }
    let corners = [[s[0], s[1]], [s[2], s[1]], [s[2], s[3]], [s[0], s[3]]];
    if l.lean.is_none() && l.matrix.is_none() {
        return s;
    }
    let mut out = NOWHERE;
    for mut p in corners {
        if let Some(lean) = &l.lean {
            p = lean.seen(p).unwrap_or(lean.at);
        }
        if let Some(m) = &l.matrix {
            p = [
                m[0] * p[0] + m[2] * p[1] + m[4],
                m[1] * p[0] + m[3] * p[1] + m[5],
            ];
        }
        out = both(out, [p[0], p[1], p[0], p[1]]);
    }
    out
}
fn letters(l: &Letters) -> Sides {
    let mut s = NOWHERE;
    for g in l.glyphs {
        s = both(s, [g.at[0], g.at[1], g.at[0], g.at[1]]);
    }
    if l.glyphs.is_empty() {
        return NOWHERE;
    }
    // Some letters reach further, but then one line of text would count as
    // being in the next column.
    let more = l.blur * 1.6 + l.stroke * 2.0 + 1.0;
    let size = l.size.abs();
    s = [
        s[0] - size * 0.1,
        s[1] - size * 1.2,
        s[2] + size * 1.1,
        s[3] + size * 0.5,
    ];
    moved(grown(s, more), l.at)
}
fn place(item: &Item) -> Sides {
    match item {
        Item::Fill { shape, .. } | Item::Border { shape, .. } | Item::Glass { shape, .. } => {
            sides(&shape.rect)
        }
        Item::Shadow {
            shape, inset: true, ..
        } => sides(&shape.rect),
        Item::Shadow {
            shape,
            offset,
            blur,
            spread,
            ..
        } => moved(
            grown(sides(&shape.rect), spread + blur * 1.6 + 2.0),
            *offset,
        ),
        Item::Text(run) => letters(&run.letters()),
        Item::Lines(all) => {
            let mut s = NOWHERE;
            all.each(|_| true, |l| s = both(s, letters(l)));
            s
        }
        Item::Line {
            from,
            length,
            thickness,
            ..
        } => grown(
            [from[0], from[1], from[0] + length, from[1]],
            thickness * 4.0 + 2.0,
        ),
        Item::Strokes(all) => {
            let one = |(at, long): &([f32; 2], f32)| [at[0], at[1], at[0] + long, at[1]];
            let s = all.lines.iter().map(one).fold(NOWHERE, both);
            grown(s, all.thickness * 4.0 + 2.0)
        }
        Item::Image { shown, .. } | Item::Drawing { shown, .. } | Item::Tiles { shown, .. } => {
            sides(&shown.rect)
        }
        Item::Push(_) | Item::Pop => NOWHERE,
    }
}
