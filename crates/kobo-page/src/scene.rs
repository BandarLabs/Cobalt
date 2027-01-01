//! From the live page to what is painted of it.
//!
//! The layout says where every box and every line of text is ([`crate::flow`]),
//! the styles say how they look, and this puts both together as a
//! [`Scene`]: a flat list of things to paint, the lowest first. Nothing is
//! drawn here, and no picture is decoded before it is on the screen.

#[cfg(feature = "movement")]
pub mod again;
pub mod boxes;
pub mod controls;
mod cuts;
pub mod depth;
pub mod drawing;
#[cfg(test)]
mod extreme;
pub mod filters;
mod foreign;
pub(crate) mod gaps;
#[cfg(any(test, feature = "helpers"))]
pub mod helpers;
#[cfg(not(any(test, feature = "helpers")))]
#[path = "scene/no_helpers.rs"]
mod helpers;
mod lit;
pub mod order;
mod others;
pub mod pictures;
pub mod read;
#[cfg(test)]
mod seen_tests;
mod sheets;
pub mod skin;
pub mod tables;
pub mod targets;
pub mod text;
mod view;

use crate::flow::{self, Shown, Tree};
use crate::page::page;
use boxes::{plain, Frame, Sink};
use kobo_dom::NodeId;
use kobo_flow::style::Position;
use kobo_flow::{Id, PAGE};
use kobo_js::shape::QuickMap;
use kobo_js::Vm;
use kobo_paint::scene::{
    Brush, Color, Cover, Item, Layer, Rect, Scene, Shape, Source, Stick, Target,
};
use kobo_paint::FontBook;
use pictures::Of;
use skin::Skin;
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;

/// A part of the page beyond which something is not seen.
struct Clip {
    /// The one it is in, by its number and one more; 0 for none.
    up: u32,
    shape: Shape,
    /// The outline of all its pieces, if it goes over several columns.
    corners: Option<Rc<[[f32; 2]]>>,
}

/// One line around several rectangles. It goes back to where it began after each
/// of them, so the ways between them cancel each other out.
fn outline_of(rects: &[Rect]) -> Rc<[[f32; 2]]> {
    let mut out = Vec::with_capacity(rects.len() * 6);
    let base = rects.first().map_or([0.0; 2], |r| r.at);
    for r in rects {
        let ([x, y], [w, h]) = (r.at, r.size);
        out.extend([[x, y], [x + w, y], [x + w, y + h], [x, y + h], [x, y], base]);
    }
    out.into()
}

/// Paints one document. What is worked out for a box is kept until the end,
/// since it is come by more than once.
pub struct Painter<'a, 'v> {
    pub vm: &'v mut Vm,
    pub tree: &'a Tree,
    pub d: Shown<'a>,
    pub fonts: &'a FontBook,
    skins: QuickMap<Id, Rc<Skin>>,
    latest: VecDeque<Rc<Skin>>,
    places: QuickMap<Id, [f32; 2]>,
    clips: Vec<Clip>,
    /// What holds for the insides of a box.
    inside: QuickMap<Id, u32>,
    /// The same for a box itself that `clip` cuts.
    clipped: QuickMap<Id, u32>,
    /// What moves with the page, and what stays in place.
    sinks: [Sink; 2],
    on: usize,
    /// As in [`Scene::between`].
    between: Vec<(u32, u32)>,
    /// The clips that are in force now. Those before `floor` are around the
    /// layer that is being painted and stay.
    open: Vec<u32>,
    floor: usize,
    /// How what is painted now goes along with the screen.
    stick: Option<Stick>,
    work: Vec<order::Work>,
    column_transforms: Vec<order::ColumnTransform>,
    /// The boxes along lines that have blocks in them, and are painted in parts.
    parted: QuickMap<Id, order::Parted>,
    size: [f32; 2],
    /// The box whose background is that of the whole page.
    canvas: Option<Id>,
    /// The canvas is painted within the layer of the outermost element, as it
    /// fades and is cut together with that.
    canvas_inside: bool,
    texts: text::Texts,
    lights: lit::Lights,
    taps: QuickMap<Id, Option<(NodeId, kobo_paint::scene::TargetKind)>>,
    targets: Vec<Target>,
    covers: Vec<Cover>,
    /// How many places in a row are of the same one.
    lines_of_target: usize,
    whole: Vec<[f32; 2]>,
    /// Drawings that were written already, so that each is there once.
    drawings: HashMap<String, Rc<str>>,
    /// The buttons on films, each with the list it is in, and the picture that
    /// the page names for one of them once somebody has looked for it.
    films: Vec<(usize, crate::film::Painted)>,
    named: Option<Option<(NodeId, String)>>,
    /// How many frames it is in.
    depth: u32,
    doc: NodeId,
    /// The layers of what is on its way.
    #[cfg(feature = "movement")]
    layers: HashMap<crate::css::cascade::Key, again::At>,
}

/// All that is painted of a page. `None` without a layout, and once whoever
/// may want something else in the meantime does.
pub fn scene(vm: &mut Vm, fonts: &FontBook) -> Option<Scene> {
    pictures::seen(vm);
    let size = flow::lay_out(vm)?;
    flow::read(vm, |vm, tree| {
        let d = tree.page()?;
        let [w, h] = d.view();
        let size = [size[0].max(w), size[1].max(h)];
        let mut p = Painter::new(vm, tree, d, fonts, size, 0);
        if !p.run() {
            return None;
        }
        #[cfg(feature = "movement")]
        {
            // The buttons on films are told apart by what is around them.
            let layers = std::mem::take(&mut p.layers);
            let layers = if p.films.is_empty() {
                layers
            } else {
                HashMap::new()
            };
            again::made(p.vm, layers);
        }
        Some(p.done())
    })?
}

/// On so many lines the background and the borders of one box are painted.
/// This is as much as a book has.
const LINES_OF_BOX: usize = 50_000;

impl<'a, 'v> Painter<'a, 'v> {
    fn new(
        vm: &'v mut Vm,
        tree: &'a Tree,
        d: Shown<'a>,
        fonts: &'a FontBook,
        size: [f32; 2],
        depth: u32,
    ) -> Self {
        let doc = crate::frame::popup::front_doc(page(vm));
        let mut sinks: [Sink; 2] = Default::default();
        sinks[0].view = Some(d.view()).filter(|_| depth == 0);
        Painter {
            vm,
            tree,
            d,
            fonts,
            skins: QuickMap::default(),
            latest: VecDeque::new(),
            places: QuickMap::default(),
            clips: Vec::new(),
            inside: QuickMap::default(),
            clipped: QuickMap::default(),
            sinks,
            on: 0,
            between: Vec::new(),
            open: Vec::new(),
            floor: 0,
            stick: None,
            work: Vec::new(),
            column_transforms: Vec::new(),
            parted: QuickMap::default(),
            size,
            canvas: None,
            canvas_inside: false,
            texts: text::Texts::default(),
            lights: lit::Lights::default(),
            taps: QuickMap::default(),
            targets: Vec::new(),
            covers: Vec::new(),
            lines_of_target: 0,
            whole: Vec::new(),
            drawings: HashMap::new(),
            films: Vec::new(),
            named: None,
            depth,
            doc,
            #[cfg(feature = "movement")]
            layers: HashMap::new(),
        }
    }
    fn done(mut self) -> Scene {
        let mut whole = std::mem::take(&mut self.whole);
        whole.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
        whole.dedup();
        whole.shrink_to_fit();
        let ground = self.ground();
        if !self.films.is_empty() {
            let films = std::mem::take(&mut self.films);
            let (fixed, moving): (Vec<_>, Vec<_>) = films.into_iter().partition(|f| f.0 == 1);
            for (sink, films) in self.sinks.iter_mut().zip([moving, fixed]) {
                let films: Vec<_> = films.into_iter().map(|f| f.1).collect();
                crate::film::give_way(&mut sink.items, &films);
            }
        }
        let [main, bars] = self.sinks;
        let mut pictures = Vec::new();
        for (fixed, sink) in [(false, &main), (true, &bars)] {
            let all = sink.pictures.iter().map(|(item, address)| Source {
                item: *item,
                fixed,
                address: address.clone(),
            });
            pictures.extend(all);
        }
        Scene {
            size: self.size,
            ground,
            items: main.items,
            fixed: bars.items,
            between: self.between,
            targets: self.targets,
            covers: self.covers,
            whole,
            pictures,
        }
    }
    pub fn out(&mut self) -> &mut Sink {
        &mut self.sinks[self.on]
    }
    pub fn push(&mut self, i: Item) {
        self.out().push(i);
    }
    fn keep_text(&mut self, svg: String) -> Rc<str> {
        if let Some(t) = self.drawings.get(&svg) {
            return t.clone();
        }
        let t: Rc<str> = svg.as_str().into();
        self.drawings.insert(svg, t.clone());
        t
    }

    // ---- Boxes ----

    pub fn skin(&mut self, id: Id) -> Rc<Skin> {
        if let Some(s) = self.skins.get(&id) {
            return s.clone();
        }
        let s = match self.d.key(self.vm, id) {
            Some(k) => {
                let mut own = skin::skin(self.vm, k);
                if self.d.is_foreign(id) {
                    own = self.skin_in_drawing(id, own);
                }
                // Rows and cells of a table mostly look like those before them.
                match self.latest.iter().find(|s| ***s == own) {
                    Some(s) => s.clone(),
                    None => {
                        let s = Rc::new(own);
                        self.latest.push_front(s.clone());
                        self.latest.truncate(4);
                        s
                    }
                }
            }
            None => Rc::new(Skin::plain()),
        };
        self.skins.insert(id, s.clone());
        s
    }
    /// The corner of a box on the page, with all that is scrolled counted in.
    pub fn at(&mut self, id: Id) -> [f32; 2] {
        let mut way = Vec::new();
        let mut i = id;
        let mut at = loop {
            if i == PAGE {
                break [0.0; 2];
            }
            if let Some(p) = self.places.get(&i) {
                break *p;
            }
            way.push(i);
            i = self.d.place(i).holder;
        };
        while let Some(i) = way.pop() {
            let p = self.d.place(i);
            let by = match self.element(p.holder) {
                Some(n) => self.d.scrolled(n),
                None => [0.0; 2],
            };
            at = [at[0] + p.at[0] - by[0], at[1] + p.at[1] - by[1]];
            if self.d.look(i).position == Position::Sticky {
                let by = self.stuck_within(i);
                at = [at[0] + by[0], at[1] + by[1]];
            }
            let by = self.moved_in_lines(i);
            at = [at[0] + by[0], at[1] + by[1]];
            self.places.insert(i, at);
        }
        at
    }
    /// How far something is moved to stay on a part of the page that is
    /// scrolled for itself.
    fn stuck_within(&self, id: Id) -> [f32; 2] {
        if self.d.hold(id).is_none_or(|h| h.around == PAGE) {
            return [0.0; 2];
        }
        let by = self.d.stuck(id, |around| {
            let by = self.element(around).map(|n| self.d.scrolled(n));
            let [x, y] = by.unwrap_or_default().map(f64::from);
            (x, y)
        });
        by.map(|x| x as f32)
    }
    /// The same for all the boxes along lines that something is in.
    fn moved_in_lines(&self, id: Id) -> [f32; 2] {
        let mut sum = [0.0; 2];
        for i in self.d.sticky_around(id) {
            let by = self.stuck_within(i);
            sum = [sum[0] + by[0], sum[1] + by[1]];
        }
        sum
    }
    /// Where the pieces of what runs along lines are measured from.
    pub fn line_corner(&mut self, id: Id) -> [f32; 2] {
        let at = self.corner_of_lines(self.d.place(id).holder);
        let mut by = self.moved_in_lines(id);
        if self.d.look(id).position == Position::Sticky {
            let own = self.stuck_within(id);
            by = [by[0] + own[0], by[1] + own[1]];
        }
        [at[0] + by[0], at[1] + by[1]]
    }
    /// The same for what is on the lines of a block, without what moves only a
    /// part of them.
    pub fn corner_of_lines(&mut self, holder: Id) -> [f32; 2] {
        let at = self.at(holder);
        match self.element(holder) {
            Some(n) => {
                let by = self.d.scrolled(n);
                [at[0] - by[0], at[1] - by[1]]
            }
            None => at,
        }
    }
    pub fn element(&self, id: Id) -> Option<NodeId> {
        if id == PAGE {
            return None;
        }
        match self.d.source(id)? {
            flow::Source::Element(n) => Some(n),
            _ => None,
        }
    }
    pub fn frame(&mut self, id: Id) -> Frame {
        let at = self.at(id);
        let p = self.d.place(id);
        Frame {
            border: Rect { at, size: p.size },
            widths: p.border,
            padding: p.padding,
            ..Frame::default()
        }
    }
    /// The boxes of what runs along lines, one for each line, open where it
    /// goes on in another one.
    pub fn frames(&mut self, id: Id) -> Vec<Frame> {
        if !self.d.is_in_lines(id) {
            let frame = self.frame(id);
            let pieces = self.d.column_pieces(id);
            if pieces.is_empty() {
                return vec![frame];
            }
            let look = self.d.look(id);
            let sides = look.mode.sides([0, 1, 2, 3]);
            let last = pieces.len() - 1;
            return pieces
                .into_iter()
                .enumerate()
                .map(|(i, [x, y, extent])| {
                    let mut f = frame;
                    f.border.at[0] += x;
                    f.border.at[1] += y;
                    f.border.size[look.mode.block()] = extent;
                    if !look.clones {
                        for (side, open) in [(sides.before, i != 0), (sides.after, i != last)] {
                            if open {
                                f.open[side] = true;
                                f.widths[side] = 0.0;
                                f.padding[side] = 0.0;
                            }
                        }
                    }
                    f
                })
                .collect();
        }
        self.line_frames(id, None)
    }
    /// The same for a box along lines, or for some of its pieces only.
    fn line_frames(&mut self, id: Id, some: Option<&[usize]>) -> Vec<Frame> {
        let at = self.line_corner(id);
        let p = self.d.place(id);
        let look = self.d.look(id);
        let mode = look.mode;
        let last = p.fragments.len().saturating_sub(1);
        let one = |(i, f): (usize, &kobo_flow::Fragment)| {
            let (mut widths, mut padding) = (p.border, p.padding);
            // The sides at which a line begins and ends.
            let [start, end] = match (mode.vertical, mode.reversed) {
                (false, false) => [3, 1],
                (false, true) => [1, 3],
                (true, false) => [0, 2],
                (true, true) => [2, 0],
            };
            let mut open = [false; 4];
            if i > 0 && !look.clones {
                (widths[start], padding[start]) = (0.0, 0.0);
                open[start] = true;
            }
            if i < last && !look.clones {
                (widths[end], padding[end]) = (0.0, 0.0);
                open[end] = true;
            }
            Frame {
                border: Rect {
                    at: [at[0] + f.at[0], at[1] + f.at[1]],
                    size: f.size,
                },
                widths,
                padding,
                open,
            }
        };
        // A box that goes on over more lines is not painted beyond them.
        let all = &p.fragments[..p.fragments.len().min(LINES_OF_BOX)];
        match some {
            Some(some) => (some.iter())
                .filter_map(|&i| Some(one((i, all.get(i)?))))
                .collect(),
            None => all.iter().enumerate().map(one).collect(),
        }
    }

    // ---- Clips ----

    /// Drop only the holder's own overflow clip, keeping its CSS clip and
    /// all outer clips. An intervening clip must never be removed with it.
    fn inherited_clip(&self, id: Id, c: u32) -> u32 {
        if c != 0 {
            if let Some(holder) = self.d.absent_column_clip(id) {
                if self.inside.get(&holder) == Some(&c) {
                    return self.clips[c as usize - 1].up;
                }
            }
        }
        c
    }

    /// What of the insides of a box is seen, by the boxes that hold it.
    fn clip_in(&mut self, id: Id) -> u32 {
        let mut way = Vec::new();
        let mut i = id;
        let mut c = loop {
            if i == PAGE {
                break 0;
            }
            if let Some(c) = self.inside.get(&i) {
                break *c;
            }
            way.push(i);
            i = self.d.place(i).holder;
        };
        while let Some(i) = way.pop() {
            if self.d.is_title(i) {
                c = self.around_title(i);
            } else {
                c = self.inherited_clip(i, c);
            }
            c = self.cut_in(i, c);
            if let Some((shape, corners)) = self.own_clip(i) {
                self.clips.push(Clip {
                    up: c,
                    shape,
                    corners,
                });
                c = self.clips.len() as u32;
            }
            self.inside.insert(i, c);
        }
        c
    }
    pub fn clip_of(&mut self, id: Id) -> u32 {
        let c = self.clip_around(id);
        self.cut_in(id, c)
    }
    /// What of a box is seen but for what it cuts off itself.
    fn clip_around(&mut self, id: Id) -> u32 {
        let holder = self.d.place(id).holder;
        let c = self.clip_in(holder);
        match self.d.is_title(id) {
            true => self.around_title(id),
            false => self.inherited_clip(id, c),
        }
    }
    /// The clips around a title: the box whose border it stands on cuts off its
    /// contents, but not that. All around it must have been looked at.
    fn around_title(&self, id: Id) -> u32 {
        let holder = self.d.place(id).holder;
        if let Some(c) = self.clipped.get(&holder) {
            return *c;
        }
        let around = self.d.place(holder).holder;
        self.inside.get(&around).copied().unwrap_or(0)
    }
    /// What a `clip` leaves, which counts for the box and all that is in it.
    fn cut_in(&mut self, id: Id, up: u32) -> u32 {
        let is_out = matches!(
            self.d.look(id).position,
            Position::Absolute | Position::Fixed
        );
        if !is_out {
            return up;
        }
        if let Some(c) = self.clipped.get(&id) {
            return *c;
        }
        let mut c = up;
        if let Some(cut) = self.skin(id).clip.clone() {
            let mut l = Layer::default();
            boxes::cut(&mut l, &cut, self.frame(id).border);
            if let Some(shape) = l.clip {
                self.clips.push(Clip {
                    up,
                    shape,
                    corners: l.corners,
                });
                c = self.clips.len() as u32;
            }
        }
        self.clipped.insert(id, c);
        c
    }
    fn own_clip(&mut self, id: Id) -> Option<(Shape, Option<Rc<[[f32; 2]]>>)> {
        use kobo_flow::style::Overflow::Visible;
        let shown = self.d.look(id).overflow;
        if shown == [Visible; 2] || self.d.is_in_lines(id) {
            return None;
        }
        let skin = self.skin(id);
        // What only scrolls out of sight is in a box that is never divided.
        let frames = match shown.contains(&kobo_flow::style::Overflow::Clip) {
            true => self.frames(id),
            false => vec![self.frame(id)],
        };
        let mut area = skin::Area::Padding;
        let mut by = 0.0;
        if shown.contains(&kobo_flow::style::Overflow::Clip) {
            if let Some(k) = self.d.key(self.vm, id) {
                use crate::boxes::clips::{margin, Edge};
                let t = crate::css::cascade::named(self.vm, k, "overflow-clip-margin");
                let (from, more) = margin(&t);
                area = match from {
                    Edge::Border => skin::Area::Border,
                    Edge::Padding => skin::Area::Padding,
                    Edge::Content => skin::Area::Content,
                };
                by = more;
            }
        }
        const FAR: f32 = 1.0e5;
        let one = |f: &Frame| {
            let mut shape = boxes::swollen(f.shape(&skin, area), by);
            let inner = f.area(skin::Area::Padding);
            for (i, o) in shown.iter().enumerate() {
                // The way it scrolls it ends at its padding.
                if o.scrolls() && (area != skin::Area::Padding || by != 0.0) {
                    shape = plain(shape.rect);
                    shape.rect.at[i] = inner.at[i];
                    shape.rect.size[i] = inner.size[i];
                }
                if *o == Visible {
                    shape = plain(shape.rect);
                    shape.rect.at[i] -= FAR;
                    shape.rect.size[i] += 2.0 * FAR;
                }
            }
            shape
        };
        if let [f] = frames[..] {
            return Some((one(&f), None));
        }
        // What is in it is seen in each of its pieces, and not between them.
        let rects: Vec<Rect> = frames.iter().map(|f| one(f).rect).collect();
        let all = rects.iter().copied().reduce(boxes::around)?;
        Some((plain(all), Some(outline_of(&rects))))
    }
    /// Brings the clips in force to those of what is painted next.
    pub fn go_to(&mut self, clip: u32) {
        let mut chain = Vec::new();
        let mut c = clip;
        while c != 0 {
            chain.push(c);
            c = self.clips[c as usize - 1].up;
        }
        chain.reverse();
        let same = self.open.iter().zip(&chain).take_while(|(a, b)| a == b);
        let same = same.count();
        let keep = same.max(self.floor);
        while self.open.len() > keep {
            self.open.pop();
            self.push(Item::Pop);
        }
        for c in chain {
            if !self.open.contains(&c) {
                self.open.push(c);
                let clip = &self.clips[c as usize - 1];
                let (shape, corners) = (clip.shape, clip.corners.clone());
                self.push(Item::layer(Layer {
                    clip: Some(shape),
                    corners,
                    ..Layer::default()
                }));
            }
        }
    }

    // ---- The page as a whole ----

    /// What the page is painted on: the color of the outermost element, or of
    /// the body, over white.
    fn ground(&mut self) -> Color {
        let mut under = [255.0f32; 3];
        if let Some(id) = self.canvas.filter(|_| !self.canvas_inside) {
            let c = self.skin(id).background.0;
            let a = f32::from(c[3]) / 255.0;
            under = std::array::from_fn(|i| f32::from(c[i]) * a + under[i] * (1.0 - a));
        }
        let [r, g, b] = under.map(|x| x.round() as u8);
        Color([r, g, b, 255])
    }
    /// False if it was broken off.
    fn run(&mut self) -> bool {
        let Some(root) = self.d.root() else {
            return true;
        };
        let over = page(self.vm).over.clone();
        self.find_canvas(root);
        // What was opened over the page comes after all that is in it.
        let tops = crate::popover::top_layer(page(self.vm));
        for n in tops.into_iter().rev() {
            if page(self.vm).dom.node(n).doc == self.doc {
                if let Some(id) = self.d.box_of(n) {
                    self.work.push(order::Work::Context(id, true));
                    self.work.push(order::Work::Behind(n));
                }
            }
        }
        self.work.push(order::Work::Context(root, true));
        let mut steps = 0_u32;
        while let Some(w) = self.work.pop() {
            self.step(w);
            steps += 1;
            // A page of a hundred screens takes a reader seconds.
            if steps % 256 == 0 && over.as_ref().is_some_and(|over| over()) {
                return false;
            }
        }
        self.go_to(0);
        true
    }
    fn find_canvas(&mut self, root: Id) {
        let has = |s: &Skin| !read::is_clear(s.background) || !s.layers.is_empty();
        let mut from = root;
        if !has(&self.skin(root)) {
            let body = self.d.giving_body(page(self.vm), self.doc);
            let body = body.and_then(|b| self.d.box_of(b));
            match body.filter(|b| self.d.parent_is(*b, root)) {
                // What is for its border alone is nothing for a page.
                Some(b) if !self.skin(b).background_clip.is_in_edge() => from = b,
                _ => return,
            }
        }
        self.canvas = Some(from);
    }
    /// The pictures of the canvas, and its color where that is not simply what
    /// all is painted on.
    fn paint_canvas(&mut self, root: Id) {
        let Some(from) = self.canvas else { return };
        let skin = self.skin(from);
        let f = self.frame(root);
        let shown = plain(Rect {
            at: [0.0; 2],
            size: self.size,
        });
        let sink = &mut self.sinks[0];
        if self.canvas_inside && !read::is_clear(skin.background) {
            sink.push(Item::Fill {
                shape: shown,
                brush: Brush::Solid(skin.background),
            });
        }
        let mut of = Of(self.vm);
        for l in skin.layers.iter().rev() {
            boxes::layer(sink, l, f.area(l.origin), shown, &mut of);
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::live::{LivePage, Options};
    use kobo_paint::scene::{Item, Scene, Target};
    use std::rc::Rc;

    fn page_of(html: &str) -> LivePage {
        let options = Options {
            width: 536,
            height: 600,
            book: Some(Rc::new(kobo_paint::FontBook::new())),
            ..Options::default()
        };
        let mut p = LivePage::new(
            "https://a.test/",
            options,
            Box::new(crate::net::Offline::new()),
        );
        p.read(html);
        p.end();
        p
    }
    fn scene_of(html: &str) -> Rc<Scene> {
        page_of(html).scene().expect("a page")
    }
    fn target(s: &Scene, nth: usize) -> &Target {
        &s.targets[nth]
    }

    #[test]
    fn a_control_inside_its_label_is_pressed_itself() {
        for control in [
            "<input>",
            "<input type=range>",
            "<select><option>One</select>",
            "<textarea></textarea>",
        ] {
            let mut p = page_of(&format!(
                "<!DOCTYPE html><style>label{{display:block}}input{{width:100%}}</style>
                <form><label>Name {control}</label></form>"
            ));
            let s = p.scene().expect("a page");
            let page = p.page();
            let doc = page.doc();
            let is_control = |&n: &kobo_dom::NodeId| crate::forms::is_labelable(&page.dom, n);
            let own = page.dom.descendants(doc).find(is_control);
            let own = own.expect("a control").raw();
            let all: Vec<_> = s.targets.iter().map(|t| (t.node, t.kind, t.rect)).collect();
            assert!(
                all.iter().any(|t| t.0 == own),
                "{control}: {own} of {all:?}"
            );
        }
    }
    #[test]
    fn what_lies_over_the_page_and_takes_taps_is_told_with_what_is_beneath_it() {
        let link = "<a href=/x>A link</a>";
        for (html, covers) in [
            (format!("{link}<div class=over>{link}</div>"), 1),
            // A finger goes through this one.
            (
                format!("{link}<div class=over style='pointer-events:none'></div>"),
                0,
            ),
            (
                format!("{link}<div class=over style='visibility:hidden'></div>"),
                0,
            ),
            // Nothing is beneath it.
            (format!("<div class=over>{link}</div>"), 0),
            (format!("{link}<div>{link}</div>"), 0),
            (
                format!("{link}<div class=over style='position:absolute'>{link}</div>"),
                1,
            ),
            (
                format!("{link}<iframe class=over srcdoc='<a href=/y>Another</a>'></iframe>"),
                1,
            ),
        ] {
            let mut p = page_of(&format!(
                "<!DOCTYPE html><style>.over{{position:fixed;inset:0;width:100%;height:100%;border:0}}</style>{html}"
            ));
            p.run(std::time::Duration::from_millis(200));
            let s = p.scene().expect("a page");
            let over: Vec<u32> = s.covers.iter().map(|c| c.over).collect();
            assert_eq!(over, vec![1; covers], "{html}");
            if let Some(c) = s.covers.first() {
                assert!(super::boxes::holds(c.rect, s.targets[0].rect), "{html}");
            }
        }
    }
    #[test]
    fn who_waits_for_a_long_page_can_have_something_else_first() {
        let html = "<!DOCTYPE html><p>".to_string() + &"some <b>words</b> ".repeat(2000);
        let whole = scene_of(&html);
        let mut p = page_of(&html);
        for most in [1, 2, 50, 1000] {
            let left = std::cell::Cell::new(most);
            let over = move || {
                left.set(left.get() - 1);
                left.get() == 0
            };
            assert!(p.scene_unless(Rc::new(over)).is_none());
        }
        let s = p.scene_unless(Rc::new(|| false)).expect("it is done now");
        assert_eq!((s.size, s.items.len()), (whole.size, whole.items.len()));
    }
    #[test]
    fn a_page_that_is_laid_out_is_broken_off_too_while_it_is_made_ready_to_paint() {
        let mut p = page_of(&("<!DOCTYPE html>".to_string() + &"<p>words".repeat(3000)));
        let whole = p.scene().expect("a scene");
        let asked = Rc::new(std::cell::Cell::new(0));
        let counts = asked.clone();
        let over = move || {
            counts.set(counts.get() + 1);
            counts.get() == 3
        };
        // It is given up there and then, and not asked to its end.
        assert!(p.scene_unless(Rc::new(over)).is_none());
        assert_eq!(asked.get(), 3);
        let s = p.scene().expect("a scene");
        assert_eq!((s.size, s.items.len()), (whole.size, whole.items.len()));
    }
    #[test]
    fn lines_along_a_text_that_lie_on_each_other_are_drawn_once() {
        let lines = |open: &str| {
            let html = "<!DOCTYPE html>".to_string() + open + "word";
            let s = scene_of(&html);
            let count = |i: &Item| match i {
                Item::Line { .. } => 1,
                Item::Strokes(s) => s.lines.len(),
                _ => 0,
            };
            s.items.iter().map(count).sum::<usize>()
        };
        assert_eq!(lines("<u>"), 1);
        assert_eq!(lines(&"<u>".repeat(300)), 1);
        assert_eq!(lines("<u><u style='color: red'>"), 2);
        // Of very many that differ the inner ones are seen.
        let each = |i| format!("<u style='color: rgb({i}, 0, 0)'>");
        let many: String = (0..200).map(each).collect();
        assert_eq!(lines(&many), super::text::MOST_ALONG);
    }
    #[test]
    fn a_bar_that_sticks_says_how_far_it_goes_with_the_page() {
        let s = scene_of(
            "<!DOCTYPE html><body style='margin:0'><p style='margin:0;height:50px'></p>
             <div style='height:1000px'><div style='position:sticky;top:10px;height:40px'>
             <a href=x>Home</a></div></div><div style='height:3000px'><a href=y>Next</a></div>",
        );
        // What sticks lies over the rest.
        let stick = target(&s, 1).stick.expect("it sticks");
        assert_eq!(stick.moved(0.0, 600.0), 0.0);
        assert_eq!(stick.moved(300.0, 900.0), 260.0);
        // It stays in the box it is in.
        assert_eq!(stick.moved(2000.0, 2600.0), 960.0);
        assert_eq!(target(&s, 0).stick, None);
        let layers = s.items.iter().filter(|i| match i {
            Item::Push(l) => l.stick == Some(stick),
            _ => false,
        });
        assert_eq!(layers.count(), 1);
    }
    /// The greys of the boxes in the order they are painted in, those that
    /// stay in place marked and where they come.
    fn order(s: &Scene) -> Vec<(bool, u8)> {
        let greys = |bar: bool, all: &[Item]| {
            let one = |i: &Item| match i {
                Item::Fill {
                    brush: kobo_paint::scene::Brush::Solid(c),
                    ..
                } => Some((bar, c.0[0])),
                _ => None,
            };
            all.iter().filter_map(one).collect::<Vec<_>>()
        };
        let (mut a, mut b, mut out) = (0, 0, Vec::new());
        for &(before, end) in &s.between {
            out.extend(greys(false, &s.items[a..before as usize]));
            out.extend(greys(true, &s.fixed[b..end as usize]));
            (a, b) = (before as usize, end as usize);
        }
        out.extend(greys(false, &s.items[a..]));
        out
    }
    #[test]
    fn a_box_that_stays_in_place_is_painted_where_it_comes_among_the_others() {
        let s = scene_of(
            "<!DOCTYPE html><style>div{height:9px}</style>
             <div style='overflow:hidden'><div style='position:relative;z-index:3;background:#030303'>
             </div><div style='position:fixed;top:0;z-index:2;background:#020202'></div></div>
             <div style='position:relative;z-index:1;background:#010101'></div>",
        );
        assert_eq!(order(&s), [(false, 1), (true, 2), (false, 3)]);
    }
    #[test]
    fn what_is_opened_over_the_page_lies_over_all_of_it_with_its_backdrop_below() {
        let s = scene_of(
            "<!DOCTYPE html><style>dialog::backdrop{background:#080808} dialog{border:0}</style>
             <div style='position:relative;z-index:0'><dialog id=d style='background:#020202'>
             <p>Text</dialog></div><div popover id=o style='background:#040404;border:0'>x</div>
             <div style='position:relative;z-index:9;height:9px;background:#090909'></div>
             <script>o.showPopover(); d.showModal()</script>",
        );
        let all = order(&s);
        assert_eq!(all[0], (false, 9));
        assert_eq!(all[all.len() - 2..], [(true, 8), (true, 2)]);
    }
    #[test]
    fn a_bar_in_a_part_that_scrolls_for_itself_is_painted_where_it_stands() {
        let s = scene_of(
            "<!DOCTYPE html><body style='margin:0'><div id=d style='height:100px;overflow:auto'>
             <a href=x style='position:sticky;top:0;display:block;height:20px'>Home</a>
             <p style='height:900px'></div><script>d.scrollTop=300</script>",
        );
        let t = target(&s, 0);
        assert_eq!((t.rect.at[1], t.stick), (0.0, None));
    }
    #[test]
    fn a_part_of_a_drawing_says_once_where_it_is_moved_to() {
        let s = scene_of(
            "<!DOCTYPE html><svg viewBox='0 0 24 24' fill='red'>
             <g transform='translate(2, 3)' class=a><path d='M0 0h9v9z'/></g></svg>",
        );
        let of = |i: &Item| match i {
            Item::Drawing { svg, .. } => Some(svg.clone()),
            _ => None,
        };
        let svg = s.items.iter().find_map(of).expect("a drawing");
        assert_eq!(svg.matches("transform=").count(), 1, "{svg}");
    }

    #[test]
    fn a_shape_turns_about_its_own_box_once_in_paint_and_in_script() {
        let mut p = page_of(
            "<!DOCTYPE html><style>rect{transform-box:fill-box}</style>
             <svg width=200 height=100>
             <rect id=a x=10 y=20 width=40 height=10 transform='scale(2)' transform-origin='50%'/>
             <rect id=b x=10 y=20 width=40 height=10 transform='scale(3)' transform-origin='5 4'/>
             <rect id=c x=10 y=20 width=40 height=10 transform='scale(8)'
                   style='transform:scale(2);transform-origin:50% 50%'/>
             </svg>",
        );
        let code = "[a,b,c].map(r => {let m=r.getCTM(); return [m.a,m.e,m.f]}).join(';')";
        assert_eq!(p.eval(code).as_deref(), Ok("2,-30,-25;3,-30,-48;2,-30,-25"));
        let s = p.scene().unwrap();
        let svg = s
            .items
            .iter()
            .find_map(|item| match item {
                Item::Drawing { svg, .. } => Some(svg),
                _ => None,
            })
            .unwrap();
        assert!(!svg.contains("transform-origin"), "{svg}");
        assert_eq!(svg.matches("matrix(2,0,0,2,-30,-25)").count(), 2, "{svg}");
        assert!(svg.contains("matrix(3,0,0,3,-30,-48)"), "{svg}");
    }

    #[test]
    fn changing_an_origin_keeps_the_transform_of_each_shape() {
        let mut p = page_of(
            "<!DOCTYPE html><style>rect{transform-origin:10px 20px}</style>
             <svg width=200 height=100>
             <rect id=a width=40 height=10 transform='scale(2)'/>
             <rect id=b width=40 height=10 transform='scale(3)'/>
             </svg>",
        );
        let code = "[a,b].map(r => {let m=r.getCTM(); return [m.a,m.e,m.f]}).join(';')";
        assert_eq!(p.eval(code).as_deref(), Ok("2,-10,-20;3,-20,-40"));
        p.eval("a.style.transformOrigin='0 0'; b.style.transform='none'")
            .unwrap();
        assert_eq!(p.eval(code).as_deref(), Ok("2,0,0;1,0,0"));
    }

    #[test]
    fn a_picture_in_a_drawing_is_sent_for_and_stands_in_it_with_its_file() {
        let options = Options {
            book: Some(Rc::new(kobo_paint::FontBook::new())),
            ..Options::default()
        };
        let (mut p, _) = crate::frame_tests::shown_with(
            options,
            "<svg width=9 height=9><image href='/a.svg' width=9 height=9 /></svg>",
            "<svg xmlns='http://www.w3.org/2000/svg' width='2' height='2'/>",
        );
        let mut drawing = || {
            let s = p.scene().expect("a page");
            p.run(std::time::Duration::from_millis(50));
            let mut all = s.items.iter().filter_map(|i| match i {
                Item::Drawing { svg, .. } => Some(svg.to_string()),
                _ => None,
            });
            all.next().expect("a drawing")
        };
        assert!(!drawing().contains("href="));
        assert!(drawing().contains("href=\"data:image/svg+xml;base64,PHN2Zy"));
    }

    #[test]
    fn an_icon_takes_its_color_from_where_it_is_used() {
        let s = scene_of(
            "<!DOCTYPE html><style>b{color:#fff} .d{fill:currentColor}</style>
             <b><svg width=9 height=9><use href='#i'></use></svg></b>
             <svg width=0 height=0><symbol id=i><path d='M0 0h9' fill='currentColor'/>
             <path d='M0 1h9' class=d /><path d='M0 2h9'/></symbol></svg>",
        );
        let of = |i: &Item| match i {
            Item::Drawing { svg, .. } => Some(svg.clone()),
            _ => None,
        };
        let svg = s.items.iter().find_map(of).expect("a drawing");
        let icon = svg.split_once("<symbol").expect("the icon").1;
        assert_eq!(icon.matches("fill=").count(), 2, "{svg}");
        assert_eq!(icon.matches("fill=\"currentColor\"").count(), 2, "{svg}");
        assert!(svg.starts_with("<svg") && svg.contains(" color=\"rgb(255, 255, 255)\""));
    }

    #[test]
    fn words_that_a_box_cuts_off_do_not_move_the_end_of_a_screen() {
        let hidden = "position:absolute;width:1px;height:1px;overflow:hidden";
        let s = scene_of(&format!(
            "<!DOCTYPE html><body style='margin:0'><p style='margin:0;height:300px'>Seen
             <h3 style='{hidden}'>Heading for those who listen</h3>
             <p style='margin:0'>Also seen</p>
             <div style='width:50px;overflow:hidden'><p style='margin-left:90px'>Beside</div>"
        ));
        assert_eq!(s.whole.len(), 2, "{:?}", s.whole);
        assert!(s.whole.iter().all(|w| w[1] - w[0] < 40.0), "{:?}", s.whole);
    }

    #[test]
    fn a_page_whose_scripts_were_stopped_still_gets_its_pictures() {
        let options = Options {
            patience: std::time::Duration::from_millis(5),
            book: Some(Rc::new(kobo_paint::FontBook::new())),
            ..Options::default()
        };
        let mut p = LivePage::new(
            "https://a.test/",
            options,
            Box::new(crate::net::Offline::new()),
        );
        p.read("<p style='background:url(b.png)'>Text</p><script>for(;;);</script>");
        p.end();
        p.run(std::time::Duration::from_secs(1));
        p.scene();
        assert_eq!(p.pictures().1, 1);
        p.run(std::time::Duration::from_secs(1));
        assert_eq!(p.pictures().1, 0);
    }

    #[test]
    fn a_rectangle_to_clip_to_counts_for_what_is_placed_on_its_own_only() {
        let cuts = |css: &str| {
            let s = scene_of(&format!(
                "<!DOCTYPE html><style>body{{margin:0}} a{{display:block;width:80px;height:40px;{css}}}</style><a>x</a>",
            ));
            let of = |i: &Item| match i {
                Item::Push(l) => l.clip.as_ref().map(|c| (c.rect.at, c.rect.size)),
                _ => None,
            };
            s.items.iter().find_map(of)
        };
        let placed = |clip: &str| cuts(&format!("position:absolute;top:0;left:0;clip:{clip}"));
        assert_eq!(placed("rect(0 0 0 0)").expect("a cut").1, [0.0, 0.0]);
        let some = placed("rect(5px, 60px, auto, 10px)");
        assert_eq!(some, Some(([10.0, 5.0], [50.0, 35.0])));
        assert_eq!(placed("auto"), None);
        assert_eq!(cuts("clip:rect(0 0 0 0)"), None);
    }

    #[test]
    fn a_drawing_that_is_turned_or_faded_as_a_box_is_not_so_a_second_time_inside() {
        let s = scene_of(
            "<!DOCTYPE html><style>svg{transform:rotate(90deg);opacity:.5} g{opacity:.25}</style>
             <svg width=9 height=9><g transform='scale(2)'><path d='M0 0h9'/></g></svg>",
        );
        let drawn = s.items.iter().find_map(|i| match i {
            Item::Drawing { svg, .. } => Some(svg.clone()),
            _ => None,
        });
        let drawn = drawn.expect("a drawing");
        let (own, inner) = drawn.split_once("<g").expect("a group");
        assert!(
            !own.contains("transform=") && !own.contains("opacity=\"0.5"),
            "{own}"
        );
        assert!(
            inner.contains("scale(2)") && inner.contains("0.25"),
            "{inner}"
        );
    }

    #[test]
    fn rows_in_a_block_have_the_lines_between_their_cells_too() {
        let lines = |display: &str| {
            let s = scene_of(&format!(
                "<!DOCTYPE html><style>table{{border-collapse:collapse;display:{display}}}
                 td{{border:1px solid #777;width:40px;height:20px}}</style>
                 <table><tr><td><td><tr><td><td></table>",
            ));
            order(&s).iter().filter(|x| x.1 == 0x77).count()
        };
        assert_eq!(lines("table"), 6);
        assert_eq!(lines("block"), 6);
    }
}
