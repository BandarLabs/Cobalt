//! What lies over what.
//!
//! The rules are those of appendix E of CSS 2: every box that keeps what is
//! in it together paints its background, what lies below, blocks, floats,
//! lines, and what is placed by hand. Pages may be nested deeper than a stack
//! of calls goes, so what is still to be painted is kept in a list.

use super::boxes::{self, Frame};
use super::depth::Moved;
use super::pictures::{Art, For, Gallery, Of};
use super::read::{self, Picture, Size};
use super::sheets::{Part, Sheet};
use super::skin::{self, get, Area, Fit, Skin, P};
use super::Painter;
use crate::css::cascade;
use crate::flow::Source;
use crate::page::page;
use kobo_dom::{LocalName, NodeId};
use kobo_flow::style::{Display, Position};
use kobo_flow::{Id, Kind, PAGE};
use kobo_js::shape::QuickSet;
use kobo_paint::raster::Blend;
use kobo_paint::scene::{Brush, Color, Item, Layer, LineStyle, Rect, Shape, Stick};
use std::rc::Rc;

/// How far off the edge of its column a cell may begin.
const NEAR: f32 = 0.6;

/// The blocks in a box along lines, which is painted in parts between them.
/// There may be thousands, so nothing here goes through all for each of them.
#[derive(Default)]
pub(super) struct Parted {
    blocks: Vec<Id>,
    known: QuickSet<Id>,
    /// The numbers of the pieces before the first block, after that and so on.
    /// Empty until somebody asks.
    pieces: Vec<Vec<usize>>,
}
impl Parted {
    /// How many blocks there are with this one, if it was not there before.
    fn add(&mut self, block: Id) -> Option<usize> {
        if !self.known.insert(block) {
            return None;
        }
        self.pieces.clear();
        self.blocks.push(block);
        Some(self.blocks.len())
    }
}

#[derive(Debug)]
pub enum Work {
    /// A box with everything in it. True for one that keeps all of it
    /// together; otherwise what is placed by hand in it is painted by the one
    /// around it.
    Context(Id, bool),
    Back(Id),
    /// The part of a box along lines that comes after one of the blocks in it,
    /// by the number of that.
    Rest(Id, usize),
    /// One of the boxes that share a space, or a part of one.
    Sheet(Box<Sheet>),
    /// What there is within a box that is not made of others: text, pictures
    /// and controls.
    Front(Id),
    /// The shapes of a drawing between two boxes that stand in it, or all of
    /// them. See [`super::foreign`].
    Piece(Id, Option<usize>),
    Mark(Id),
    /// What stands at the end of its last line, where there is more.
    Ending(Id),
    /// The edges that the cells of a table share.
    Edges(Id),
    Outline(Id),
    /// The head or the foot of a table once more, so far from where it stands.
    Again(Id, [f32; 2]),
    /// What lies between the page and an element that was opened over it.
    Behind(NodeId),
    /// The end of a layer, with where its clips begin.
    End(usize, Option<Stick>, usize),
    /// Back to what moves with the page, with how many layers end before.
    Return(Vec<u32>, usize, usize),
}

/// The layer is painted using its first fragment's matrix. In other
/// columns the same affine map is centered on a different border box.
pub(super) struct ColumnTransform {
    id: Id,
    border: Rect,
    matrix: [f32; 6],
    transform: Rc<skin::Moves>,
    // Children usually share the same fragment geometry. A negative inset
    // can give a different origin even for the same column number.
    pieces: super::QuickMap<[u32; 3], Option<[f32; 6]>>,
}

impl ColumnTransform {
    fn piece(&mut self, piece: [f32; 3], block: usize) -> Option<[f32; 6]> {
        let key = piece.map(f32::to_bits);
        if let Some(matrix) = self.pieces.get(&key) {
            return *matrix;
        }
        let mut border = self.border;
        border.at[0] += piece[0];
        border.at[1] += piece[1];
        border.size[block] = piece[2];
        let matrix = self.transform.matrix(border.at, border.size);
        // Bound storage when many descendants have distinct origins.
        if self.pieces.len() < 1024 {
            self.pieces.insert(key, matrix);
        }
        matrix
    }
}

/// How a box takes part in the order.
struct Rank {
    /// It is painted by the nearest box that keeps things together.
    lifted: bool,
    whole: bool,
    z: i32,
}

impl Painter<'_, '_> {
    fn rank(&mut self, id: Id) -> Rank {
        let look = self.d.look(id);
        let position = look.position;
        // What is placed by hand in it, even if it is fixed, goes by it.
        let keeps = look.holds_fixed;
        if position == Position::Static && matches!(self.d.kind(id), Kind::Text(_)) {
            return Rank {
                lifted: false,
                whole: false,
                z: 0,
            };
        }
        if self.is_on_top(id) {
            // It is painted at the very end.
            return Rank {
                lifted: true,
                whole: true,
                z: i32::MAX,
            };
        }
        let skin = self.skin(id);
        let parent = self.d.parent(id);
        let is_item = parent != PAGE && {
            let p = self.d.look(parent).display;
            p.is_flex() || p.is_grid()
        };
        let placed = position != Position::Static;
        let z = skin.z.filter(|_| placed || is_item);
        let in_lines = self.d.is_in_lines(id);
        let effects = skin.effects.as_ref();
        let apart = keeps
            || effects.is_some_and(|e| !(in_lines && e.is_only_moved()))
            || skin.isolated
            || !skin.mask.is_empty()
            || skin.stencil.is_some();
        let stays = matches!(position, Position::Fixed | Position::Sticky);
        Rank {
            lifted: placed || z.is_some() || apart,
            // What is not shown takes along all that is in it.
            whole: z.is_some() || apart || stays || self.d.is_veiled(id),
            z: z.unwrap_or(0),
        }
    }
    /// Whether it is over the page, whatever its styles say.
    fn is_on_top(&mut self, id: Id) -> bool {
        let n = self.element(id);
        n.is_some_and(|n| crate::popover::in_top_layer(page(self.vm), n))
    }
    pub(super) fn step(&mut self, w: Work) {
        match w {
            Work::Context(id, whole) => self.context(id, whole),
            Work::Sheet(s) => self.sheet(&s),
            Work::Back(id) => {
                let c = self.clip_of(id);
                self.go_to(c);
                self.back(id, 0);
            }
            Work::Rest(id, nth) => {
                let c = self.clip_of(id);
                self.go_to(c);
                self.back(id, nth);
            }
            Work::Front(id) => {
                let c = self.clip_of(id);
                self.go_to(c);
                match self.d.kind(id) {
                    Kind::Text(_) => self.text(id),
                    _ => self.content(id),
                }
            }
            Work::Piece(id, part) => {
                let c = self.clip_of(id);
                self.go_to(c);
                self.drawing_piece(id, part);
            }
            Work::Edges(id) => {
                let c = self.clip_of(id);
                self.go_to(c);
                self.edges(id);
            }
            Work::Mark(id) => {
                // An outside marker is beyond the principal box. Paint
                // containment clips it to that box along with its contents.
                let contained = self.d.look(id).holds_fixed
                    && self.d.key(self.vm, id).is_some_and(|k| {
                        cascade::named(self.vm, k, "contain")
                            .split_ascii_whitespace()
                            .any(|v| matches!(v, "paint" | "strict" | "content"))
                    });
                let c = if contained {
                    self.clip_in(id)
                } else {
                    self.clip_of(id)
                };
                self.go_to(c);
                self.mark(id);
            }
            Work::Ending(id) => {
                let c = self.clip_in(id);
                self.go_to(c);
                self.end_mark(id);
            }
            Work::Outline(id) => {
                let c = self.clip_of(id);
                self.go_to(c);
                let skin = self.skin(id);
                for f in self.painted_frames(id) {
                    boxes::outline(self.out(), &skin, &f);
                }
            }
            Work::Behind(n) => self.behind(n),
            Work::Again(id, [x, y]) => {
                let c = self.clip_of(id);
                self.go_to(c);
                self.push(Item::layer(Layer {
                    matrix: Some([1.0, 0.0, 0.0, 1.0, x, y]),
                    ..Layer::default()
                }));
                self.work.push(Work::End(
                    self.floor,
                    self.stick,
                    self.column_transforms.len(),
                ));
                self.floor = self.open.len();
                self.work.push(Work::Context(id, false));
            }
            Work::End(floor, stick, transforms) => {
                self.column_transforms.truncate(transforms);
                self.stick = stick;
                while self.open.len() > self.floor {
                    self.open.pop();
                    self.push(Item::Pop);
                }
                self.push(Item::Pop);
                self.floor = floor;
            }
            Work::Return(open, floor, layers) => {
                self.go_to(0);
                for _ in 0..layers {
                    self.push(Item::Pop);
                }
                self.on = 0;
                let [page, bars] = [0, 1].map(|i| self.sinks[i].items.len() as u32);
                self.between.push((page, bars));
                (self.open, self.floor) = (open, floor);
            }
        }
    }
    /// What comes next stays at its place on the screen, within these layers.
    fn stand_still(&mut self, around: Vec<Layer>) {
        // Clips are closed, so that it can be painted right here.
        self.go_to(0);
        let open = std::mem::take(&mut self.open);
        let floor = std::mem::take(&mut self.floor);
        self.work.push(Work::Return(open, floor, around.len()));
        self.on = 1;
        for l in around {
            self.push(Item::layer(l));
        }
    }
    /// What the boxes around one that stays in its place do to all that is in
    /// them. It is painted beside them, and still fades and is cut as they are.
    fn around_still(&mut self, id: Id) -> Vec<Layer> {
        const MOST: usize = 16;
        let mut all = Vec::new();
        // On a longer page the part that is seen would go along with that.
        let is_one_screen = self.size[1] <= self.d.view()[1] + 0.5;
        let mut up = self.d.parent(id);
        while up != PAGE && all.len() < MOST {
            let skin = self.skin(up);
            let e = skin.effects.as_ref();
            let mut l = Layer {
                opacity: e.map(|e| e.opacity).filter(|o| *o < 1.0),
                ..Layer::default()
            };
            let cut = e.and_then(|e| e.cut.as_ref());
            if cut.is_some() || skin.clip.is_some() {
                let f = self.frames(up).first().copied().unwrap_or_default();
                match (cut, &skin.clip) {
                    (Some(c), _) => boxes::clip(&mut l, c, &f, self.d.place(up).margin, &skin),
                    (None, Some(c)) => boxes::cut(&mut l, c, f.border),
                    (None, None) => {}
                }
                let is_gone = l.corners.as_ref().is_some_and(|c| c.len() < 3)
                    || l.clip
                        .is_some_and(|s| s.rect.size.iter().any(|x| *x <= 0.0));
                if !is_one_screen && !is_gone {
                    (l.clip, l.corners, l.is_odd) = (None, None, false);
                }
            }
            if l != Layer::default() {
                all.push(l);
            }
            up = self.d.parent(up);
        }
        all.reverse();
        all
    }
    /// Whether what is behind something in a box is seen through that in
    /// another way.
    fn has_glass_in(&mut self, id: Id) -> bool {
        const MOST: usize = 2_000;
        let mut work = self.d.kids(id).to_vec();
        for _ in 0..MOST {
            let Some(i) = work.pop() else { return false };
            if matches!(self.d.kind(i), Kind::Text(_)) {
                continue;
            }
            let skin = self.skin(i);
            if skin.effects.as_ref().is_some_and(|e| e.glass.is_some()) {
                return true;
            }
            work.extend(self.d.kids(i));
        }
        false
    }
    /// What is behind a box is seen through it in another way.
    fn glass(&mut self, skin: &Skin, f: &Frame, through: bool) {
        let glass = skin.effects.as_ref().and_then(|e| e.glass.as_ref());
        if let Some(g) = glass.filter(|_| skin.visible) {
            self.push(Item::Glass {
                shape: f.shape(skin, Area::Border),
                blur: g.blur,
                filter: g.amounts,
                tint: g.tint.clone(),
                through,
            });
        }
    }
    /// The backdrop of a dialog covers the screen.
    fn behind(&mut self, n: NodeId) {
        let name = kobo_dom::select::PseudoElement {
            name: "backdrop".into(),
            arg: None,
        };
        let k = (n, cascade::pseudo(self.vm, &Rc::new(name)));
        if &*get(self.vm, k, P::Display) == "none" {
            return;
        }
        let skin = skin::skin(self.vm, k);
        if !skin.visible || !skin.has_back() {
            return;
        }
        if self.on == 0 && self.depth == 0 {
            self.stand_still(Vec::new());
        }
        let f = Frame {
            border: Rect {
                at: [0.0; 2],
                size: self.d.view(),
            },
            ..Frame::default()
        };
        let opacity = skin
            .effects
            .as_ref()
            .map(|e| e.opacity)
            .filter(|o| *o < 1.0);
        if opacity.is_some() {
            self.push(Item::layer(Layer {
                opacity,
                ..Layer::default()
            }));
        }
        self.add_cover(f.border, self.targets.len() as u32);
        self.glass(&skin, &f, false);
        let mut of = Of(self.vm);
        boxes::paint(&mut self.sinks[self.on], &skin, &f, None, &mut of);
        if opacity.is_some() {
            self.push(Item::Pop);
        }
    }
    fn context(&mut self, id: Id, whole: bool) {
        if self.d.is_veiled(id) {
            return;
        }
        let p = self.d.place(id);
        if self.on == 0
            && self.d.look(id).position == Position::Fixed
            && p.holder == PAGE
            && self.depth == 0
        {
            // What is on top of the page is in none of its boxes.
            let around = match self.is_on_top(id) {
                true => Vec::new(),
                false => self.around_still(id),
            };
            self.stand_still(around);
        }
        // What it cuts off itself moves along with it, and cuts off as well what
        // a filter spreads around a box that is not moved.
        let skin = self.skin(id);
        let spreads = |e: &skin::Effects| {
            (e.blur > 0.0 || e.shadow.is_some()) && e.transform.is_none() && e.cut.is_none()
        };
        let is_first = skin.clip.is_some() && skin.effects.as_ref().is_some_and(spreads);
        let c = match is_first {
            true => self.clip_of(id),
            false => self.clip_around(id),
        };
        self.go_to(c);
        if let Some(sheets) = self.sheets(id) {
            return self.space(id, sheets);
        }
        let skin = self.skin(id);
        let moved = self.moved(id, &skin);
        self.context_in(id, whole, moved, None);
    }
    /// Paints a box where it is moved to, or that which is on a sheet of it.
    pub(super) fn context_in(&mut self, id: Id, whole: bool, moved: Moved, sheet: Option<&Sheet>) {
        if moved.is_away {
            return;
        }
        let skin = self.skin(id);
        // All sheets of a space go along together.
        let stick = match sheet {
            Some(_) => None,
            None => self.stick_of(id),
        };
        let mut layer = self.layer(id, &skin, moved);
        if stick.is_some() {
            layer.get_or_insert_with(Layer::default).stick = stick;
        }
        if let Some(cut) = sheet.and_then(Sheet::corners) {
            let l = layer.get_or_insert_with(Layer::default);
            if l.corners.is_none() {
                l.corners = Some(cut.into());
            }
        }
        let mut all = if whole { self.lifted(id) } else { Vec::new() };
        if sheet.is_some() && self.keeps(id) {
            all.retain(|x| !self.is_sheet(x.1));
        }
        // What mixes with all that is behind it sees no further than the box
        // that keeps it together with others. That is so for the page as well,
        // though it makes no difference where that has a color of its own.
        let is_root = self.on == 0 && self.d.root() == Some(id);
        let canvas = self.canvas.filter(|_| is_root);
        let ground = canvas.map_or(0, |c| self.skin(c).background.0[3]);
        if !(is_root && ground == 255) && all.iter().any(|x| self.mixes(x.1)) {
            layer.get_or_insert_with(Layer::default).apart = true;
        }
        // What is cut sees no further behind it either.
        let is_edge = skin
            .effects
            .as_ref()
            .is_some_and(|e| e.cut.is_some() || (e.glass.is_some() && !is_root));
        if is_edge && self.has_glass_in(id) {
            layer.get_or_insert_with(Layer::default).apart = true;
        }
        if is_root {
            self.canvas_inside = layer.as_ref().is_some_and(|l| l.matrix.is_none());
            if !self.canvas_inside {
                self.paint_canvas(id);
            }
        }
        // Within pixels of its own there would be nothing behind it.
        let apart = layer.as_ref().is_some_and(|l| {
            let still = Layer {
                stick: l.stick,
                ..Layer::default()
            };
            *l != still && l.matrix.is_none()
        });
        // Behind the page is nothing that could be seen through it.
        let glass = !is_root && skin.effects.as_ref().is_some_and(|e| e.glass.is_some());
        let frames = if glass { self.frames(id) } else { Vec::new() };
        if let Some(l) = layer.as_ref().filter(|_| apart && glass) {
            // It is cut and faded the way the rest of the box is.
            let around = Layer {
                clip: l.clip,
                corners: l.corners.clone(),
                opacity: l.opacity,
                mask: l.mask.clone(),
                stick: l.stick,
                ..Layer::default()
            };
            let through = l.mask.is_some() || l.opacity.is_some();
            self.push(Item::layer(around));
            frames.iter().for_each(|f| self.glass(&skin, f, through));
            self.push(Item::Pop);
        }
        if let Some(l) = layer {
            #[cfg(feature = "movement")]
            self.keep_layer(id);
            self.push(Item::layer(l));
            self.work.push(Work::End(
                self.floor,
                self.stick,
                self.column_transforms.len(),
            ));
            if let Some(matrix) = moved.matrix.filter(|_| moved.lean.is_none()) {
                if let Some(transform) = skin.effects.as_ref().and_then(|e| e.transform.as_ref()) {
                    if self.d.column_ancestor_piece(id, id, 0).is_some() {
                        let border = self.frame(id).border;
                        self.column_transforms.push(ColumnTransform {
                            id,
                            border,
                            matrix,
                            transform: transform.clone(),
                            pieces: Default::default(),
                        });
                    }
                }
            }
            self.stick = stick.or(self.stick);
            self.floor = self.open.len();
        }
        if is_root && self.canvas_inside {
            self.paint_canvas(id);
        }
        if !apart {
            frames.iter().for_each(|f| self.glass(&skin, f, false));
        }

        let (mut below, mut above) = (Vec::new(), Vec::new());
        if whole {
            all.sort_by_key(|x| x.0);
            for (z, id, whole) in all {
                let list = if z < 0 { &mut below } else { &mut above };
                list.push(Work::Context(id, whole));
            }
        }
        let part = sheet.map_or(Part::All, |s| s.part);
        if part == Part::Ground {
            self.work.extend(below.into_iter().rev());
            self.work.push(Work::Back(id));
            return;
        }
        let f = self.in_flow(id);
        // The last one that is put on the list is done first.
        let work = &mut self.work;
        work.extend(f.outlines.into_iter().rev().map(Work::Outline));
        work.extend(above.into_iter().rev());
        work.extend(f.lines.into_iter().rev());
        work.extend(f.floats.into_iter().rev().map(|i| Work::Context(i, false)));
        work.extend(f.blocks.into_iter().rev().filter_map(|b| match b {
            Block::Back(i) => Some(Work::Back(i)),
            Block::Edges(i) => Some(Work::Edges(i)),
            Block::After(_) => None,
        }));
        if part == Part::All {
            work.extend(below.into_iter().rev());
            work.push(Work::Back(id));
        }
    }
    fn mixes(&mut self, id: Id) -> bool {
        let skin = self.skin(id);
        skin.effects
            .as_ref()
            .is_some_and(|e| e.blend != Blend::Normal)
    }
    /// How a box goes along with the screens. What stays in place anyway does
    /// not, and neither does what is in a frame, which is as high as it is.
    pub(super) fn stick_of(&self, id: Id) -> Option<Stick> {
        if self.d.look(id).position != Position::Sticky || self.on == 1 || self.depth > 0 {
            return None;
        }
        let hold = self.d.hold(id).filter(|h| h.around == PAGE)?;
        Some(hold.on_page())
    }
    /// What is painted as one because of how it is changed as a whole.
    pub(super) fn layer(&mut self, id: Id, skin: &Skin, moved: Moved) -> Option<Layer> {
        let e = skin.effects.as_ref();
        if e.is_none() && moved.matrix.is_none() && skin.mask.is_empty() && skin.stencil.is_none() {
            return None;
        }
        let f = self.frames(id).first().copied().unwrap_or_default();
        let r = f.border;
        let mut l = Layer::default();
        if let Some(e) = e {
            l.opacity = (e.opacity < 1.0).then_some(e.opacity);
            l.matrix = moved.matrix;
            l.lean = moved.lean;
            #[cfg(feature = "movement")]
            if self.depth == 0 && e.transform.is_some() && e.glass.is_none() {
                let k = self.d.key(self.vm, id).filter(|_| self.on == 0);
                l.mover = k.filter(|k| k.1 == 0).map_or(0, |k| k.0.raw());
            }
            l.filter = e.filter;
            l.tint.clone_from(&e.tint);
            l.blend = e.blend;
            // What is cut away casts none, and it is cut away itself.
            l.blur = e.blur;
            l.shadow = e.shadow.filter(|_| e.cut.is_none());
            if let Some(c) = &e.cut {
                boxes::clip(&mut l, c, &f, self.d.place(id).margin, skin);
            }
        }
        if !skin.mask.is_empty() {
            let mut sink = boxes::Sink::default();
            for m in skin.mask.iter().rev() {
                self.mask_in(&mut sink, m, skin, &f);
            }
            // They are small, and seldom more than a drawing.
            for (i, address) in std::mem::take(&mut sink.pictures) {
                if let Some(Item::Image { image, to, .. }) = sink.items.get_mut(i) {
                    if let Some(p) = Of(self.vm).pixels(&address, to.size) {
                        *image = p;
                    }
                }
            }
            l.mask = Some(sink.items.into());
        } else if let Some(s) = &skin.stencil {
            let n = self.d.key(self.vm, id).map_or(self.doc, |k| k.0);
            if let Some(svg) = super::drawing::stencil(self.vm, n, s, r.size) {
                let svg = self.keep_text(svg);
                let seen = Item::Drawing {
                    svg,
                    to: r,
                    shown: boxes::plain(r),
                };
                l.mask = Some([seen].into());
            }
        }
        (l != Layer::default()).then_some(l)
    }
    /// Puts one mask onto those that are under it.
    fn mask_in(&mut self, sink: &mut boxes::Sink, m: &skin::Layer, skin: &Skin, f: &Frame) {
        let shown = f.shape(skin, m.clip);
        // It changes those under it also where nothing of itself is.
        if m.blend != Blend::Normal {
            sink.push(Item::layer(Layer {
                blend: m.blend,
                ..Layer::default()
            }));
        }
        if m.by_light {
            sink.push(Item::layer(Layer {
                tint: Some([super::filters::bright()].into()),
                ..Layer::default()
            }));
            // What is seen through lets as little through as what is black.
            sink.push(Item::Fill {
                shape: shown,
                brush: Brush::Solid(Color([0, 0, 0, 255])),
            });
        }
        let same = skin::Layer {
            blend: Blend::Normal,
            ..m.clone()
        };
        let room = f.area(m.origin);
        boxes::layer(sink, &same, room, shown, &mut Of(self.vm));
        for _ in 0..usize::from(m.blend != Blend::Normal) + usize::from(m.by_light) {
            sink.push(Item::Pop);
        }
    }
    /// Everything that a box which keeps things together has to paint beside
    /// what is in line with it.
    pub(super) fn lifted(&mut self, id: Id) -> Vec<(i32, Id, bool)> {
        let mut out = Vec::new();
        let mut work: Vec<Id> = Vec::new();
        self.kids_backwards(id, &mut work, |k| k);
        while let Some(i) = work.pop() {
            // What stands in a drawing is painted with that.
            let is_apart = self.d.is_foreign(i) || self.d.is_hidden(i);
            if matches!(self.d.kind(i), Kind::Text(_)) || is_apart {
                continue;
            }
            let r = self.rank(i);
            if r.lifted && !self.is_on_top(i) {
                out.push((r.z, i, r.whole));
            }
            if !r.whole {
                self.kids_backwards(i, &mut work, |k| k);
            }
        }
        out
    }
    /// Puts what is in a box on a list, the last one first.
    fn kids_backwards<T>(&self, id: Id, work: &mut Vec<T>, f: impl Fn(Id) -> T) {
        let kids = self.d.painted_kids(id);
        work.extend(kids.iter().rev().copied().map(f));
    }
    fn in_flow(&mut self, id: Id) -> InFlow {
        let mut out = InFlow::default();
        let mut work = vec![Block::Back(id)];
        while let Some(next) = work.pop() {
            let i = match next {
                Block::Back(i) => i,
                Block::After(i) => {
                    self.go_on_after(i, id, &mut out);
                    continue;
                }
                Block::Edges(_) => {
                    out.blocks.push(next);
                    continue;
                }
            };
            if i != id {
                if self.d.is_hidden(i) {
                    continue;
                }
                if matches!(self.d.kind(i), Kind::Text(_)) {
                    out.lines.push(Work::Front(i));
                    continue;
                }
                if self.rank(i).lifted {
                    continue;
                }
                // Lines that go on below a block are over the text in it.
                let look = self.d.look(i);
                let parent = self.d.parent(i);
                if parent != PAGE
                    && !look.floats()
                    && !look.mode.vertical
                    && !self.d.is_in_lines(i)
                    && self.d.is_in_lines(parent)
                {
                    work.push(Block::After(i));
                }
            }
            if self.sort_in(i, &mut out, i == id, &mut work) {
                self.kids_backwards(i, &mut work, Block::Back);
            }
        }
        out
    }
    /// The boxes along lines that a block stands in go on after it, the outer
    /// ones first.
    fn go_on_after(&mut self, block: Id, end: Id, out: &mut InFlow) {
        let mut around = Vec::new();
        let mut at = self.d.parent(block);
        while at != PAGE && self.d.is_in_lines(at) {
            around.push(at);
            if at == end {
                break;
            }
            at = self.d.parent(at);
        }
        for &i in around.iter().rev() {
            if let Some(nth) = self.parted.entry(i).or_default().add(block) {
                out.lines.push(Work::Rest(i, nth));
            }
        }
    }
    /// The pieces of a box along lines that stand after so many of the blocks in
    /// it, and before the next one. None if it has no blocks.
    fn part_of(&mut self, id: Id, nth: usize) -> Option<Vec<usize>> {
        let parted = self.parted.get_mut(&id)?;
        if parted.pieces.is_empty() {
            let place = self.d.place(id);
            // The highest of each block and all after it: these only go down the
            // page, so the last block above a piece is found at once.
            let mut tops: Vec<f32> = (parted.blocks.iter())
                .map(|&b| self.d.place(b))
                .map(|p| match p.holder == place.holder {
                    true => p.at[1] - p.moved[1],
                    false => f32::MAX,
                })
                .collect();
            for i in (1..tops.len()).rev() {
                tops[i - 1] = tops[i - 1].min(tops[i]);
            }
            parted.pieces = vec![Vec::new(); tops.len() + 1];
            for (i, f) in place.fragments.iter().enumerate() {
                let y = f.base - place.moved[1];
                parted.pieces[tops.partition_point(|top| *top <= y)].push(i);
            }
        }
        parted.pieces.get(nth).cloned()
    }
    /// Puts one box where it belongs. False when what is in it comes with it.
    fn sort_in(&mut self, i: Id, out: &mut InFlow, is_first: bool, work: &mut Vec<Block>) -> bool {
        let look = self.d.look(i);
        let in_lines = self.d.is_in_lines(i);
        if !is_first {
            if look.floats() {
                out.floats.push(i);
                return false;
            }
            let parent = self.d.parent(i);
            let is_item = parent != PAGE && {
                let p = self.d.look(parent).display;
                p.is_flex() || p.is_grid()
            };
            if !in_lines && (look.display.is_inline() || is_item) {
                if is_item || !self.is_cut_away(i) {
                    out.lines.push(Work::Context(i, false));
                }
                return false;
            }
            match in_lines {
                true => out.lines.push(Work::Back(i)),
                false => out.blocks.push(Block::Back(i)),
            }
        }
        // Nothing is ever around a column.
        let is_column = matches!(look.display, Display::Column | Display::ColumnGroup);
        if !is_column && self.skin(i).outline.is_some() {
            out.outlines.push(i);
        }
        // Rows may stand in a box that is no table, and have one all the same.
        for &t in [i].iter().chain(self.d.made(i)) {
            let d = self.d.look(t).display;
            if matches!(d, Display::Table | Display::InlineTable) && self.is_collapsed(t) {
                // After all of the cell backgrounds, but before the
                // following block's background and border.
                work.push(Block::Edges(t));
            }
            let again = self.d.column_repeats(t).iter();
            out.lines.extend(again.map(|&(g, by)| Work::Again(g, by)));
        }
        if self.d.is_item(i) {
            out.lines.push(Work::Mark(i));
        }
        if self.d.end_mark(i).is_some() {
            out.lines.push(Work::Ending(i));
        }
        if self.has_content(i) {
            out.lines.push(Work::Front(i));
        }
        true
    }
    /// Whether it shows something that is no box.
    fn has_content(&self, id: Id) -> bool {
        matches!(self.d.kind(id), Kind::Replaced(_))
    }

    // ---- One box ----

    /// Adjust each fragment in layer coordinates, keeping the stacking
    /// context (including its opacity and blending) intact. This moves
    /// backgrounds, borders, outlines and their hit regions together.
    fn painted_frames(&mut self, id: Id) -> Vec<Frame> {
        let frames = self.frames(id);
        self.with_columns(id, frames, |i| i)
    }
    /// Moves pieces of a box, of which each says its number, with their columns.
    fn with_columns(
        &mut self,
        id: Id,
        mut frames: Vec<Frame>,
        number: impl Fn(usize) -> usize,
    ) -> Vec<Frame> {
        if self.column_transforms.is_empty() {
            return frames;
        }
        for (index, frame) in frames.iter_mut().enumerate() {
            let index = number(index);
            let mut offset = [0.0; 2];
            for layer in &mut self.column_transforms {
                let Some(piece) = self.d.column_ancestor_piece(layer.id, id, index) else {
                    continue;
                };
                let [a, b, c, d, e, f] = layer.matrix;
                let det = a * d - b * c;
                let Some(m) = layer.piece(piece, self.d.look(layer.id).mode.block()) else {
                    continue;
                };
                if det.abs() < 1e-8 || m[..4] != layer.matrix[..4] {
                    continue;
                }
                // For M(x) = A*x + t, applying M to x + A^-1*(t' - t)
                // paints the fragment at A*x + t'. Compose from outside in.
                let dx = offset[0] + m[4] - e;
                let dy = offset[1] + m[5] - f;
                offset = [(d * dx - c * dy) / det, (a * dy - b * dx) / det];
            }
            frame.border.at[0] += offset[0];
            frame.border.at[1] += offset[1];
        }
        frames
    }

    /// With a number for what of it comes after that many blocks in it.
    fn back(&mut self, id: Id, nth: usize) {
        let skin = self.skin(id);
        let look = self.d.look(id);
        if matches!(self.d.kind(id), Kind::Break | Kind::MayBreak) {
            return;
        }
        let is_column = matches!(look.display, Display::Column | Display::ColumnGroup);
        if look.display.is_group() || look.display == Display::Row || is_column {
            self.row(id, &skin);
            return;
        }
        // Captions lie outside the table's border. Otherwise the grid's
        // background and border are sliced just like any other block's.
        let has_title = look.display.is_table()
            && self.d.kids(id).iter().any(|&k| {
                let child = self.d.look(k);
                child.display == Display::Caption && !child.is_out()
            });
        let frames = match has_title {
            true => self.grid_frames(id),
            false => {
                let frames = match self.part_of(id, nth) {
                    None => self.painted_frames(id),
                    Some(some) => {
                        let frames = self.line_frames(id, Some(&some));
                        self.with_columns(id, frames, |i| some[i])
                    }
                };
                if frames.is_empty() {
                    return;
                }
                frames
            }
        };
        let skin_is_seen = skin.visible;
        if skin.visible {
            let mut skin = skin;
            let shared = self.is_collapsed(id);
            if self.canvas == Some(id) || shared {
                let mut s = (*skin).clone();
                if shared {
                    // They are painted for the table as a whole.
                    s.border_styles = [Default::default(); 4];
                } else {
                    // The page has it.
                    s.background = super::read::CLEAR;
                    s.layers.clear();
                }
                skin = Rc::new(s);
            }
            if skin.layers.iter().any(|l| l.still) && self.is_carried(id) {
                let mut s = (*skin).clone();
                s.layers.iter_mut().for_each(|l| l.still = false);
                skin = Rc::new(s);
            }
            if self.hides_empty(id) {
                return;
            }
            let is_control = self.canvas != Some(id) && self.control_back(id, &skin);
            if skin.has_back() && !is_control && !self.fieldset(id, &skin) {
                let who = match skin.layers.is_empty() {
                    true => None,
                    false => self.d.key(self.vm, id),
                };
                // A sliced background is positioned once for the entire
                // box. Each column clips a different part of that image.
                let sliced = frames.len() > 1
                    && !look.clones
                    && !self.d.is_in_lines(id)
                    && !skin.layers.is_empty();
                let mut whole = sliced.then(|| self.frame(id));
                let mut consumed = 0.0;
                let axis = look.mode.block();
                if let Some(w) = whole.as_mut().filter(|_| has_title) {
                    w.border.size[axis] = frames.iter().map(|f| f.border.size[axis]).sum();
                }
                for f in &frames {
                    if let Some(w) = &mut whole {
                        w.border.at = f.border.at;
                        let extent = f.border.size[axis];
                        let before = if look.mode.vertical && look.mode.from_right {
                            w.border.size[axis] - consumed - extent
                        } else {
                            consumed
                        };
                        w.border.at[axis] -= before;
                        consumed += extent;
                    }
                    let sink = &mut self.sinks[self.on];
                    match who {
                        Some((n, _)) => {
                            boxes::paint(sink, &skin, f, whole.as_ref(), &mut For(self.vm, n));
                        }
                        None => boxes::paint(sink, &skin, f, whole.as_ref(), &mut Of(self.vm)),
                    }
                }
            }
        }
        if skin_is_seen && look.has_lines {
            self.between_items(id);
        }
        self.formula(id);
        self.cover(id, &frames);
        self.target(id, &frames);
    }
    /// Whether a box is moved by its style or together with one around it.
    /// Nothing in it can then stay in its place on the screen.
    fn is_carried(&mut self, id: Id) -> bool {
        let mut at = id;
        while at != PAGE {
            let skin = self.skin(at);
            if skin.effects.as_ref().is_some_and(|e| e.transform.is_some()) {
                return true;
            }
            at = self.d.parent(at);
        }
        false
    }
    /// The lines and the large signs of a formula.
    fn formula(&mut self, id: Id) {
        let Some(drawn) = self.d.drawn(id) else {
            return;
        };
        let skin = self.skin(id);
        if !skin.visible || super::read::is_clear(skin.color) {
            return;
        }
        let place = self.d.place(id);
        let at = self.at(id);
        let from = [
            at[0] + place.border[3] + place.padding[3],
            at[1] + place.border[0] + place.padding[0],
        ];
        for b in &drawn.bars {
            let rect = Rect {
                at: [from[0] + b[0], from[1] + b[1]],
                size: [b[2], b[3]],
            };
            self.push(Item::Fill {
                shape: boxes::plain(rect),
                brush: kobo_paint::scene::Brush::Solid(skin.color),
            });
        }
        if let Some(s) = &drawn.sign {
            let font = self.d.look(id).font.clone();
            let at = [from[0] + s.at[0], from[1] + s.at[1]];
            let what = (s.letter, (s.upright, s.back), s.size);
            let runs = self.fonts.grown_runs(&font, what, at, skin.color);
            self.text_items(runs);
        }
    }
    /// A line in a gap, which is upright for the axis 0.
    pub(super) fn gap_line(&mut self, r: Rect, axis: usize, style: LineStyle, color: Color) {
        // It is the left or the lower edge of a box that is no larger.
        let side = [3, 2][axis];
        let (mut styles, mut widths) = ([LineStyle::None; 4], [0.0; 4]);
        (styles[side], widths[side]) = (style, r.size[axis]);
        self.push(Item::Border {
            shape: boxes::plain(r),
            widths,
            styles,
            colors: [color; 4],
        });
    }
    /// Whether a cell shows nothing because there is nothing in it.
    fn hides_empty(&mut self, id: Id) -> bool {
        let look = self.d.look(id);
        if look.display != Display::Cell || look.collapse_borders {
            return false;
        }
        let blank = |i: &Id| match self.d.kind(*i) {
            Kind::Text(t) => t.trim_matches([' ', '\n', '\t', '\r', '\u{c}']).is_empty(),
            _ => false,
        };
        self.d.kids(id).iter().all(blank)
            && (self.d.key(self.vm, id)).is_some_and(|k| &*get(self.vm, k, P::EmptyCells) == "hide")
    }
    /// The edge of a `fieldset` runs through the middle of its legend and
    /// leaves out where that stands. False for any other box.
    fn fieldset(&mut self, id: Id, skin: &Rc<Skin>) -> bool {
        let is = |p: &mut Self, id: Id, name: &str| {
            let n = p.element(id);
            n.filter(|n| page(p.vm).dom.is_html(*n, &LocalName::from(name)))
        };
        if is(self, id, "fieldset").is_none() {
            return false;
        }
        let kids = self.d.kids(id);
        let Some(&legend) = kids.iter().find(|k| is(self, **k, "legend").is_some()) else {
            return false;
        };
        let look = self.d.look(legend);
        if look.is_out() || look.floats() {
            return false;
        }
        // The gap stays where the legend would be without being moved.
        let moved = self.d.place(legend).moved;
        let mut l = self.frame(legend).border;
        l.at = [l.at[0] - moved[0], l.at[1] - moved[1]];
        let mode = self.d.look(id).mode;
        let (along, across) = (mode.line(), mode.block());
        let side = mode.side_before();
        let is_right = side == 1;
        let mut f = self.frame(id);
        let down = ((l.size[across] - f.widths[side]) / 2.0).max(0.0);
        if !is_right {
            f.border.at[across] += down;
        }
        f.border.size[across] -= down;
        let mut of = Of(self.vm);
        let sink = &mut self.sinks[self.on];
        boxes::grounds(sink, skin, &f, None, &mut of);
        let edge = f.shape(skin, Area::Border);
        let ends = |i: usize, r: &Rect| [r.at[i], r.at[i] + r.size[i]];
        let (line, deep) = (ends(along, &f.border), ends(across, &f.border));
        let (gap, mut high) = (ends(along, &l), ends(across, &l));
        // It goes through all of the edge, also where that is the wider one.
        match is_right {
            true => high[0] = high[0].min(deep[1] - f.widths[side]),
            false => high[1] = high[1].max(deep[0] + f.widths[side]),
        }
        let (strip, rest) = match is_right {
            true => ([high[0], deep[1]], [deep[0], high[0]]),
            false => ([deep[0], high[1]], [high[1], deep[1]]),
        };
        let part = |x: [f32; 2], y: [f32; 2]| Rect {
            at: mode.of(x[0], y[0]),
            size: mode.of((x[1] - x[0]).max(0.0), (y[1] - y[0]).max(0.0)),
        };
        let rooms = [
            part([line[0], gap[0]], strip),
            part([gap[1], line[1]], strip),
            part(line, rest),
        ];
        for r in rooms {
            sink.push(Item::layer(Layer {
                clip: Some(boxes::plain(r)),
                ..Layer::default()
            }));
            boxes::border(sink, skin, &f, edge);
            sink.push(Item::Pop);
        }
        true
    }
    /// The background of a row shows in its cells, but not between them. That
    /// of a column shows in all of each cell that begins there.
    fn row(&mut self, id: Id, skin: &Rc<Skin>) {
        if !skin.visible || !skin.has_back() {
            return;
        }
        let whole = self.frame(id);
        let mut table = id;
        while matches!(
            self.d.look(table).display,
            Display::Column | Display::ColumnGroup
        ) {
            table = self.d.parent(table);
            if table == PAGE {
                return;
            }
        }
        // How the lines of a column would go by its own style means nothing.
        let mode = self.d.look(table).mode;
        let axis = mode.block();
        let is_back = mode.vertical && mode.from_right;
        let mut consumed = 0.0;
        let strips: Vec<_> = self
            .d
            .column_pieces(id)
            .into_iter()
            .map(|[dx, dy, extent]| {
                let mut origin = whole;
                let at = [whole.border.at[0] + dx, whole.border.at[1] + dy];
                origin.border.at = at;
                origin.border.at[axis] -= match is_back {
                    true => whole.border.size[axis] - consumed - extent,
                    false => consumed,
                };
                consumed += extent;
                let mut size = whole.border.size;
                size[axis] = extent;
                (Rect { at, size }, origin)
            })
            .collect();
        // Where the table goes on in another column, so does this column of it.
        let along = 1 - axis;
        let mut ways: Vec<f32> = strips.iter().map(|s| s.0.at[along]).collect();
        if ways.is_empty() {
            ways.push(whole.border.at[along]);
        }
        let begins_here = |cell: Rect| {
            let at = cell.at[along];
            table == id
                || ways.iter().any(|from| {
                    let to = from + whole.border.size[along];
                    match mode.reversed {
                        true => (from + NEAR..=to + NEAR).contains(&(at + cell.size[along])),
                        false => (from - NEAR..to - NEAR).contains(&at),
                    }
                })
        };
        // With the cells and rows that the layout made for what needs them.
        let mut work: Vec<Id> = self.d.made(table).to_vec();
        work.extend(self.d.kids(table).iter().rev());
        while let Some(i) = work.pop() {
            let d = self.d.look(i).display;
            match d {
                d if d == Display::Row || (table != id && d.is_group()) => {
                    work.extend(self.d.made(i));
                    work.extend(self.d.kids(i).iter().rev());
                }
                Display::Cell => {
                    let cell = self.frame(i).border;
                    let pieces = self.d.column_pieces(i);
                    let mut first = cell;
                    if let Some(&[dx, dy, _]) = pieces.first() {
                        first.at = [cell.at[0] + dx, cell.at[1] + dy];
                    }
                    if !begins_here(first) {
                        continue;
                    }
                    let single = pieces.is_empty().then_some([0.0, 0.0, cell.size[axis]]);
                    for [dx, dy, extent] in pieces.into_iter().chain(single) {
                        let mut size = cell.size;
                        size[axis] = extent;
                        let f = Frame {
                            border: Rect {
                                at: [cell.at[0] + dx, cell.at[1] + dy],
                                size,
                            },
                            ..Frame::default()
                        };
                        // A row group can start several columns before a
                        // cell. Locate the corresponding slice by position.
                        let origin = strips
                            .iter()
                            .find(|(strip, _)| {
                                (0..2).all(|axis| {
                                    let delta = f.border.at[axis] - strip.at[axis];
                                    delta >= -0.01 && delta < strip.size[axis]
                                })
                            })
                            .map_or(&whole, |(_, origin)| origin);
                        let mut of = Of(self.vm);
                        let sink = &mut self.sinks[self.on];
                        boxes::background(sink, skin, &f, Some(origin), &mut of);
                    }
                }
                _ => {}
            }
        }
    }
    /// Pictures and the like.
    pub(super) fn content(&mut self, id: Id) {
        let skin = self.skin(id);
        if !skin.visible {
            return;
        }
        let f = self.frame(id);
        let n = match self.d.source(id) {
            Some(Source::Element(n)) => n,
            Some(Source::Before(_) | Source::After(_) | Source::Part(..)) => {
                return self.put_there(id, &skin, &f)
            }
            _ => return,
        };
        self.replaced(id, n, &skin, &f);
    }
    /// Headings for those who listen are often words in a box of one point that
    /// cuts them off. What nobody sees must not move the end of a screen.
    pub(super) fn keep_whole(&mut self, r: Rect) {
        let r = self.in_sight(r);
        if self.on == 0 && r.size.iter().all(|x| *x > 1.0) {
            self.whole.push([r.at[1], r.at[1] + r.size[1]]);
        }
    }
    fn replaced(&mut self, id: Id, n: NodeId, skin: &Skin, f: &Frame) {
        let room = f.shape(skin, Area::Content);
        if room.rect.size.iter().any(|x| *x <= 0.0) {
            return;
        }
        let Some(tag) = page(self.vm).dom.local(n).map(|l| l.to_string()) else {
            return;
        };
        let content = cascade::named(self.vm, (n, 0), "content");
        match crate::boxes::shown::of_element(self.vm, n, &content) {
            Some(Picture::Gradient(g)) => return self.fill_with(&g, room),
            Some(Picture::Address(a)) if super::pictures::is_on(self.vm) => {
                return self.picture_at(n, room, Some(a.to_string()));
            }
            _ => {}
        }
        match &*tag {
            "svg" => self.drawing(id, n, room),
            "img" => self.picture(n, room),
            "video" => self.film(n, room),
            "input" if is_picture(page(self.vm), n) => self.picture(n, room),
            "canvas" => self.sketch(n, room),
            "audio" => self.player(id, n, room.rect),
            "iframe" | "object" | "embed" => {
                let picture = crate::frame::picture_in(page(self.vm), n);
                match picture.map(|p| p.0.to_string()) {
                    Some(address) => self.picture_at(n, room, Some(address)),
                    None => self.document(n, f),
                }
            }
            _ => self.control(id, n, skin, f),
        }
    }
    fn fill_with(&mut self, g: &read::Gradient, room: Shape) {
        self.keep_whole(room.rect);
        self.push(Item::Fill {
            shape: room,
            brush: g.brush(room.rect),
        });
    }
    /// A picture that styles put before or after an element.
    fn put_there(&mut self, id: Id, skin: &Skin, f: &Frame) {
        let Some(k) = self.d.key(self.vm, id) else {
            return;
        };
        let content = get(self.vm, k, P::Content);
        let room = f.shape(skin, Area::Content);
        let Some(address) = crate::boxes::picture_in(&content) else {
            if let Some(Picture::Gradient(g)) = crate::boxes::shown::picture(&content) {
                self.fill_with(&g, room);
            }
            return;
        };
        match Of(self.vm).art(&address) {
            Some(Art::Pixels(s)) => self.out().picture(address, s, room.rect, room),
            art => {
                if let Some(svg) = art.and_then(|a| a.drawing(room.rect.size)) {
                    self.push(Item::Drawing {
                        svg,
                        to: room.rect,
                        shown: room,
                    });
                }
            }
        }
    }
    /// A film as it is before it runs, with a button to start it.
    fn film(&mut self, n: NodeId, room: Shape) {
        use crate::film;
        let mut address = crate::image::poster(self.vm, n);
        let r = room.rect;
        if crate::media::is_shown(page(self.vm), n) {
            self.keep_whole(r);
            return self.push(Item::Fill {
                shape: room,
                brush: Brush::Film(n.raw(), film::DARK),
            });
        }
        let size = film::button_on(r.size).filter(|_| film::waits(&page(self.vm).dom, n));
        let Some(size) = size else {
            return self.picture_at(n, room, address);
        };
        let mut items = Vec::new();
        if address.is_none() {
            if self.named.is_none() {
                self.named = Some(film::named(self.vm, self.doc));
            }
            let named = self.named.iter().flatten().find(|x| x.0 == n);
            address = named.map(|x| x.1.clone());
            // Without a picture it goes together with the button.
            if address.is_none() {
                items.push(self.out().items.len());
            }
            self.keep_whole(r);
            self.push(Item::Fill {
                shape: room,
                brush: Brush::Solid(film::DARK),
            });
        }
        self.picture_at(n, room, address);
        items.push(self.out().items.len());
        let button = Rect {
            at: std::array::from_fn(|i| r.at[i] + (r.size[i] - size) / 2.0),
            size: [size; 2],
        };
        let svg = self.keep_text(film::BUTTON.into());
        self.push(Item::Drawing {
            svg,
            to: button,
            shown: room,
        });
        let film = r;
        self.films.push((
            self.on,
            film::Painted {
                items,
                button,
                film,
            },
        ));
    }
    fn picture(&mut self, n: NodeId, room: Shape) {
        let address = crate::image::address(page(self.vm), n).map(str::to_string);
        self.picture_at(n, room, address);
    }
    /// Paints the picture of an element that has this address.
    fn picture_at(&mut self, n: NodeId, room: Shape, address: Option<String>) {
        let art = address.as_ref().and_then(|a| For(self.vm, n).art(a));
        let (Some(address), Some(art)) = (address, art) else {
            // Its words, if it has failed, are a text of its own.
            return;
        };
        let r = room.rect;
        let (to, coarse) = self.placed(n, art.natural(), r);
        self.keep_whole(r);
        match &art {
            Art::Pixels(s) => {
                self.out()
                    .repeated(address.as_str().into(), *s, to, room, [false; 2], coarse);
            }
            Art::Drawing { .. } => {
                if let Some(svg) = art.drawing(to.size) {
                    self.push(Item::Drawing {
                        svg,
                        to,
                        shown: room,
                    });
                }
            }
        }
    }
    /// Where the whole of a picture lies, some of which may be outside of the
    /// room for it, and whether its dots are to be seen.
    fn placed(
        &mut self,
        n: NodeId,
        (whole, shape): ([Option<f32>; 2], Option<f32>),
        r: Rect,
    ) -> (Rect, bool) {
        let k = (n, 0);
        let names = cascade::names(self.vm, k);
        let one = |vm: &mut kobo_js::Vm, p: P| match names.has(skin::id(p)) {
            true => get(vm, k, p),
            false => "".into(),
        };
        let fit = one(self.vm, P::ObjectFit);
        let place = one(self.vm, P::ObjectPosition);
        let coarse = matches!(
            &*one(self.vm, P::ImageRendering),
            "pixelated" | "crisp-edges"
        );
        let part = crate::boxes::looked_at::part(self.vm, n, whole);
        let (natural, ratio) = match part {
            Some([_, [w, h]]) => ([Some(w), Some(h)], Some(w / h)),
            None => (whole, shape),
        };
        // The room for it is in dots that are enlarged already.
        let zoom = cascade::base(self.vm, k).zoom as f32;
        let natural = natural.map(|x| x.map(|x| x * zoom));
        let own = by_itself();
        let size = match &*fit {
            "contain" => boxes::fitted(&Fit::Contain, natural, ratio, r.size),
            "cover" => boxes::fitted(&Fit::Cover, natural, ratio, r.size),
            "none" => boxes::fitted(&own, natural, ratio, r.size),
            "scale-down" => {
                let whole = boxes::fitted(&own, natural, ratio, r.size);
                let less = boxes::fitted(&Fit::Contain, natural, ratio, r.size);
                if whole[0] < less[0] {
                    whole
                } else {
                    less
                }
            }
            _ => r.size,
        };
        let at = match place.is_empty() {
            true => [Size::Sum(0.0, 0.5), Size::Sum(0.0, 0.5)],
            false => {
                let toks = crate::css::value::tokens(&place);
                let mut c = crate::css::value::Cur::new(&toks);
                read::read_place(&mut c).unwrap_or([Size::Sum(0.0, 0.5), Size::Sum(0.0, 0.5)])
            }
        };
        let to = Rect {
            at: std::array::from_fn(|i| r.at[i] + at[i].of(r.size[i] - size[i])),
            size,
        };
        let to = match (part, whole) {
            (Some([from, long]), [Some(w), Some(h)]) => {
                let by = [0, 1].map(|i| size[i] / long[i]);
                Rect {
                    at: [0, 1].map(|i| to.at[i] - from[i] * by[i]),
                    size: [w * by[0], h * by[1]],
                }
            }
            _ => to,
        };
        (to, coarse)
    }
    /// Leaves a hole for a canvas that the window shows.
    #[cfg(feature = "gl")]
    fn is_put(&mut self, n: NodeId, room: Shape) -> bool {
        let r = room.rect;
        if !crate::webgl::is_here(self.vm, n) || self.is_coarse(n) {
            return false;
        }
        // One that is seen through gets a sheet of its own, which has no hole
        // that would give it a shape. So nothing can be around it that cuts
        // some of it off, or does something else to what is in it.
        let holds = |s: &Shape| {
            let ends = |r: &Rect| [r.at[0] + r.size[0], r.at[1] + r.size[1]];
            let ([l, t], [right, bottom], [x, y]) = (s.rect.at, ends(&s.rect), ends(&r));
            let is_in = l <= r.at[0] && t <= r.at[1] && x <= right && y <= bottom;
            is_in && s.radii == [[0.0; 2]; 4]
        };
        let mut open = vec![holds(&room)];
        for i in &self.out().items {
            match i {
                Item::Push(l) => open.push(
                    l.is_only_a_frame() && l.stick.is_none() && l.clip.as_ref().is_none_or(holds),
                ),
                Item::Pop => _ = open.pop(),
                _ => {}
            }
        }
        let is_free = self.depth == 0 && open.iter().all(|is| *is);
        let Some(is_whole) = crate::webgl::puts(self.vm, n, is_free) else {
            return false;
        };
        let color = if is_whole {
            crate::film::DARK
        } else {
            kobo_paint::scene::Color([0; 4])
        };
        self.keep_whole(r);
        self.push(Item::Fill {
            shape: room,
            brush: Brush::Film(n.raw(), color),
        });
        true
    }
    /// Whether a picture that is drawn larger is to have sharp edges.
    #[cfg(feature = "gl")]
    fn is_coarse(&mut self, n: NodeId) -> bool {
        let k = (n, 0);
        cascade::names(self.vm, k).has(skin::id(P::ImageRendering))
            && matches!(
                &*get(self.vm, k, P::ImageRendering),
                "pixelated" | "crisp-edges"
            )
    }
    /// What a script has drawn on a canvas.
    fn sketch(&mut self, n: NodeId, room: Shape) {
        #[cfg(feature = "gl")]
        if self.is_put(n, room) {
            return;
        }
        let Some(image) = crate::canvas::pixels::shown(self.vm, n) else {
            return;
        };
        self.keep_whole(room.rect);
        let [w, h] = crate::canvas::pixels::size(page(self.vm), n).map(|x| x as f32);
        let shape = (w > 0.0 && h > 0.0).then(|| w / h);
        let (to, pixelated) = self.placed(n, ([Some(w), Some(h)], shape), room.rect);
        self.push(Item::Image {
            image,
            to,
            shown: room,
            repeats: [false; 2],
            pixelated,
        });
    }
    /// A document in a frame of this one.
    fn document(&mut self, n: NodeId, f: &Frame) {
        const DEEPEST: u32 = 8;
        let Some(doc) = crate::frame::shown_in(page(self.vm), n) else {
            return;
        };
        let Some(d) = self.tree.document(doc) else {
            return;
        };
        if self.depth >= DEEPEST {
            return;
        }
        let r = f.area(Area::Content);
        let mut p = Painter::new(self.vm, self.tree, d, self.fonts, r.size, self.depth + 1);
        p.doc = doc;
        // If that is broken off, so is this one at its next step, and nobody
        // is given what has come out, see `LivePage::unless`.
        _ = p.run();
        let own = p.canvas.filter(|_| !p.canvas_inside);
        let own = own.map(|id| p.skin(id).background);
        let scene = p.done();
        // The page around it is seen through a frame, as far as the document
        // in it leaves room for that. One that is light in a dark page, or the
        // other way round, would not be legible then, so it has its paper.
        let root = page(self.vm).dom.document_element(doc);
        let is_dark = |vm: &mut kobo_js::Vm, n| cascade::base(vm, (n, 0)).dark;
        let is_alike = root.is_none_or(|root| is_dark(self.vm, root) == is_dark(self.vm, n));
        let ground = if is_alike { own } else { Some(scene.ground) };
        let [x, y] = r.at;
        self.push(Item::layer(Layer {
            clip: Some(f.shape(&Skin::plain(), Area::Content)),
            ..Layer::default()
        }));
        if let Some(ground) = ground.filter(|g| !super::read::is_clear(*g)) {
            self.push(Item::Fill {
                shape: boxes::plain(r),
                brush: Brush::Solid(ground),
            });
        }
        self.push(Item::layer(Layer {
            matrix: Some([1.0, 0.0, 0.0, 1.0, x, y]),
            ..Layer::default()
        }));
        let from = self.out().items.len();
        for s in scene.pictures.iter().filter(|s| !s.fixed) {
            self.out().pictures.push((from + s.item, s.address.clone()));
        }
        self.out().items.extend(scene.items);
        self.push(Item::Pop);
        self.push(Item::Pop);
        let beneath = self.targets.len() as u32;
        for c in scene.covers {
            let rect = Rect {
                at: [c.rect.at[0] + x, c.rect.at[1] + y],
                size: c.rect.size,
            };
            self.add_cover(boxes::common(rect, r), beneath + c.over);
        }
        for t in scene.targets {
            let rect = Rect {
                at: [t.rect.at[0] + x, t.rect.at[1] + y],
                size: t.rect.size,
            };
            let rect = boxes::common(rect, r);
            if rect.size.iter().all(|x| *x > 0.0) {
                let fixed = self.on == 1;
                self.targets
                    .push(kobo_paint::scene::Target { rect, fixed, ..t });
            }
        }
        if self.on == 0 {
            let whole = scene.whole.iter().map(|w| [w[0] + y, w[1] + y]);
            self.whole.extend(whole.filter(|w| w[1] <= y + r.size[1]));
        }
    }
}
fn is_picture(p: &crate::page::Page, n: NodeId) -> bool {
    crate::forms::input_type(&p.dom, n) == crate::forms::Type::Image
}
/// As large as it is by itself.
fn by_itself() -> Fit {
    Fit::Sizes([Size::Auto, Size::Auto])
}
enum Block {
    Back(Id),
    Edges(Id),
    /// A block within a line is done, and the line goes on.
    After(Id),
}
#[derive(Default)]
struct InFlow {
    blocks: Vec<Block>,
    floats: Vec<Id>,
    lines: Vec<Work>,
    outlines: Vec<Id>,
}
