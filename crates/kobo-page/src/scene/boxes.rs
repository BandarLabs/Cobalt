//! Boxes: shadows, backgrounds, borders and outlines.

use super::pictures::{Art, Gallery};
use super::read::{is_clear, Picture, Shadow, Size};
use super::skin::{
    Area, BorderPicture, Clipping, Cut, Fit, Layer as Back, Reach, Repeat, Skin, Slice, Within,
};
use kobo_flow::style::Radius;
use kobo_paint::raster::Blend;
use kobo_paint::scene::{Brush, Color, Image, Item, Layer, LineStyle, Rect, Shape, Stick};
use std::rc::Rc;

/// Things to paint, the lowest first, and where to put the pictures among
/// them once they are decoded.
#[derive(Debug, Default)]
pub struct Sink {
    pub items: Vec<Item>,
    /// The place in the list, and the address.
    pub pictures: Vec<(usize, Rc<str>)>,
    /// How large the screens are that go over the page, for what stays in its
    /// place on them. `None` where nothing goes over it.
    pub view: Option<[f32; 2]>,
}
impl Sink {
    pub fn push(&mut self, i: Item) {
        self.items.push(i);
    }
    /// A picture whose pixels are only there while it is on the screen.
    pub fn picture(&mut self, address: Rc<str>, size: [f32; 2], to: Rect, shown: Shape) {
        self.repeated(address, size, to, shown, [false; 2], false);
    }
    pub fn repeated(
        &mut self,
        address: Rc<str>,
        size: [f32; 2],
        to: Rect,
        shown: Shape,
        repeats: [bool; 2],
        pixelated: bool,
    ) {
        self.pictures.push((self.items.len(), address));
        self.items.push(Item::Image {
            image: Image {
                size: size.map(|x| x.max(1.0) as u32),
                rgba: Rc::new([]),
            },
            to,
            shown,
            repeats,
            pixelated,
        });
    }
}

/// Where a box is, with its edges.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Frame {
    pub border: Rect,
    /// Top, right, bottom, left.
    pub widths: [f32; 4],
    pub padding: [f32; 4],
    /// Sides at which it goes on in another piece, so that it has no corners
    /// there.
    pub open: [bool; 4],
}
/// A rectangle with so much taken off its sides.
pub fn inset(r: Rect, [top, right, bottom, left]: [f32; 4]) -> Rect {
    Rect {
        at: [r.at[0] + left, r.at[1] + top],
        size: [
            (r.size[0] - left - right).max(0.0),
            (r.size[1] - top - bottom).max(0.0),
        ],
    }
}
pub fn plain(rect: Rect) -> Shape {
    Shape {
        rect,
        ..Shape::default()
    }
}
pub fn holds(a: Rect, b: Rect) -> bool {
    (0..2).all(|i| a.at[i] <= b.at[i] + 0.01 && a.at[i] + a.size[i] >= b.at[i] + b.size[i] - 0.01)
}
/// The smallest box with both in it.
pub fn around(a: Rect, b: Rect) -> Rect {
    let at = [a.at[0].min(b.at[0]), a.at[1].min(b.at[1])];
    let end = |i: usize| (a.at[i] + a.size[i]).max(b.at[i] + b.size[i]);
    Rect {
        at,
        size: [end(0) - at[0], end(1) - at[1]],
    }
}
pub fn common(a: Rect, b: Rect) -> Rect {
    let at = [a.at[0].max(b.at[0]), a.at[1].max(b.at[1])];
    let end = |i: usize| (a.at[i] + a.size[i]).min(b.at[i] + b.size[i]);
    Rect {
        at,
        size: [(end(0) - at[0]).max(0.0), (end(1) - at[1]).max(0.0)],
    }
}

/// Farther from a box than anything of it goes.
const FAR: f32 = 1e5;
/// A drawing is painted up to this long. On a screen with the finest pixels the
/// painter still gets there, if only with a softer picture.
const LONGEST: f32 = 4e5;
impl Frame {
    pub fn area(&self, a: Area) -> Rect {
        match a {
            Area::Border | Area::Edge | Area::EdgeAndText => self.border,
            Area::Everywhere => inset(self.border, [-FAR; 4]),
            Area::Padding | Area::Text => inset(self.border, self.widths),
            Area::Content => {
                let all = std::array::from_fn(|i| self.widths[i] + self.padding[i]);
                inset(self.border, all)
            }
        }
    }
    /// The same with corners as round as those of the box are there.
    pub fn shape(&self, skin: &Skin, a: Area) -> Shape {
        let rect = self.area(a);
        let Some(radii) = skin.radii.as_ref().filter(|_| a != Area::Everywhere) else {
            return plain(rect);
        };
        let outer = corners(radii, self.border.size, self.open);
        let within = |n: usize, x: f32, y: f32| {
            let (r, k) = (outer[n], skin.bends[n].shrinks());
            let r = [r[0] - x * k, r[1] - y * k];
            // A corner that is round one way only is none.
            if r[0] <= 0.0 || r[1] <= 0.0 {
                [0.0; 2]
            } else {
                r
            }
        };
        let e: [f32; 4] = std::array::from_fn(|i| match a {
            Area::Border | Area::Edge | Area::EdgeAndText | Area::Everywhere => 0.0,
            Area::Padding | Area::Text => self.widths[i],
            Area::Content => self.widths[i] + self.padding[i],
        });
        Shape {
            rect,
            radii: [
                within(0, e[3], e[0]),
                within(1, e[1], e[0]),
                within(2, e[1], e[2]),
                within(3, e[3], e[2]),
            ],
            bends: skin.bends,
        }
    }
}
/// No corner is as large as this. Pages ask for the largest number there is to
/// have the ends of a box round, and two of those have no sum.
const ROUND: f32 = 1e9;
/// The radii of a box, less where two of them would meet. There is no corner
/// where a box is open, and so nothing that others could meet.
fn corners(radii: &[[Size; 2]; 4], size: [f32; 2], open: [bool; 4]) -> [[f32; 2]; 4] {
    corners_of(radii, size, size, open)
}
/// The same where shares are not those of the box itself.
fn corners_of(
    radii: &[[Size; 2]; 4],
    whole: [f32; 2],
    size: [f32; 2],
    open: [bool; 4],
) -> [[f32; 2]; 4] {
    let mut r: [[f32; 2]; 4] = std::array::from_fn(|i| {
        std::array::from_fn(|j| radii[i][j].of(whole[j]).clamp(0.0, ROUND))
    });
    for (r, sides) in r.iter_mut().zip([[0, 3], [0, 1], [2, 1], [2, 3]]) {
        if sides.into_iter().any(|s: usize| open[s]) {
            *r = [0.0; 2];
        }
    }
    let sides = [
        (size[0], r[0][0] + r[1][0]),
        (size[1], r[1][1] + r[2][1]),
        (size[0], r[2][0] + r[3][0]),
        (size[1], r[3][1] + r[0][1]),
    ];
    let share = |(room, sum): (f32, f32)| if sum > room { room / sum } else { 1.0 };
    let by = sides.into_iter().map(share).fold(1.0, f32::min);
    for x in r.iter_mut().flatten() {
        *x *= by;
    }
    r
}
/// A shape made larger on all sides, its round corners with it.
pub fn grown(s: Shape, by: f32) -> Shape {
    Shape {
        rect: Rect {
            at: [s.rect.at[0] - by, s.rect.at[1] - by],
            size: [
                (s.rect.size[0] + 2.0 * by).max(0.0),
                (s.rect.size[1] + 2.0 * by).max(0.0),
            ],
        },
        radii: s.radii.map(|r| {
            if r[0] > 0.0 && r[1] > 0.0 {
                r.map(|x| (x + by).max(0.0))
            } else {
                r
            }
        }),
        bends: s.bends,
    }
}
/// The same with round corners that keep more of their looks.
pub fn swollen(s: Shape, by: f32) -> Shape {
    let grown = grown(s, by);
    let size = s.rect.size;
    let one = |r: [f32; 2]| match r[0] > 0.0 && r[1] > 0.0 {
        true => {
            let share = |i: usize| 2.0 * r[i] / size[i].max(1.0);
            let covers = share(0).min(share(1));
            r.map(|x| crate::boxes::clips::corner(x, by, covers))
        }
        false => r,
    };
    Shape {
        radii: s.radii.map(one),
        ..grown
    }
}

/// The background of a box with the shadows under it and on it.
pub fn grounds(
    out: &mut Sink,
    skin: &Skin,
    f: &Frame,
    whole: Option<&Frame>,
    art: &mut dyn Gallery,
) {
    let edge = f.shape(skin, Area::Border);
    for s in skin.shadows.iter().rev().filter(|s| !s.inset) {
        cast(out, edge, f, s);
    }
    background(out, skin, f, whole, art);
    let inner = f.shape(skin, Area::Padding);
    for s in skin.shadows.iter().rev().filter(|s| s.inset) {
        cast(out, inner, f, s);
    }
}
/// The shadow of one piece of a box. It is that of the box as a whole, of which
/// nothing is seen beyond the sides where the box goes on elsewhere.
fn cast(out: &mut Sink, shape: Shape, f: &Frame, s: &Shadow) {
    if f.open == [false; 4] {
        return out.push(shadow(shape, s));
    }
    let far = s.offset[0].abs().max(s.offset[1].abs()) + s.spread.abs() + 3.0 * s.blur + 1.0;
    let beyond = |s: usize, open: f32, closed: f32| match f.open[s] {
        true => -open,
        false => -closed,
    };
    let sides =
        |open: f32, closed: f32| -> [f32; 4] { std::array::from_fn(|s| beyond(s, open, closed)) };
    let whole = Shape {
        rect: inset(shape.rect, sides(far, 0.0)),
        ..shape
    };
    let clip = Layer {
        clip: Some(plain(inset(shape.rect, sides(0.0, 2.0 * far)))),
        ..Layer::default()
    };
    out.items
        .extend([Item::layer(clip), shadow(whole, s), Item::Pop]);
}
/// Everything of a box but its outline. `whole` is the box its pictures are
/// laid out in, when that is another one, as with the rows of a table.
pub fn paint(out: &mut Sink, skin: &Skin, f: &Frame, whole: Option<&Frame>, art: &mut dyn Gallery) {
    let edge = f.shape(skin, Area::Border);
    grounds(out, skin, f, whole, art);
    let picture = skin.border_picture.as_ref();
    if !picture.is_some_and(|p| border_picture(out, p, f, art)) {
        border(out, skin, f, edge);
    }
}
/// The parts of a picture along the sides and in the corners of a box. False
/// as long as the picture is not there, when the border is painted as usual.
fn border_picture(out: &mut Sink, b: &BorderPicture, f: &Frame, art: &mut dyn Gallery) -> bool {
    let found = match &b.picture {
        Picture::Address(url) => match art.art(url) {
            Some(a) => Some(a),
            None => return false,
        },
        _ => None,
    };
    let reach = |r: &Reach, i: usize, whole: f32, own: f32| match r {
        Reach::Times(n) => n * f.widths[i],
        Reach::Size(s) => s.of(whole).max(0.0),
        Reach::Auto => own,
    };
    let around: [f32; 4] = std::array::from_fn(|i| -reach(&b.outsets[i], i, 0.0, 0.0));
    let area = Rect {
        at: [f.border.at[0] + around[3], f.border.at[1] + around[0]],
        size: [
            f.border.size[0] - around[1] - around[3],
            f.border.size[1] - around[0] - around[2],
        ],
    };
    let own = Fit::Sizes([Size::Auto, Size::Auto]);
    let (natural, ratio) = found.as_ref().map_or(([None; 2], None), Art::natural);
    let whole = fitted(&own, natural, ratio, area.size);
    if whole.iter().chain(&area.size).any(|x| *x <= 0.0) {
        return true;
    }
    // Sides at the top and the bottom are measured by the height.
    let along = |i: usize| (i + 1) % 2;
    let slices: [f32; 4] = std::array::from_fn(|i| {
        let all = whole[along(i)];
        let s = match b.slices[i] {
            Slice::Dots(x) => x,
            Slice::Share(x) => x * all,
        };
        s.clamp(0.0, all)
    });
    let mut wide: [f32; 4] =
        std::array::from_fn(|i| reach(&b.widths[i], i, area.size[along(i)], slices[i]));
    let less = (area.size[0] / (wide[1] + wide[3])).min(area.size[1] / (wide[0] + wide[2]));
    if less < 1.0 {
        wide = wide.map(|w| w * less);
    }
    let lines = |at: f32, size: f32, first: f32, last: f32| {
        [
            at,
            at + first,
            (at + size - last).max(at + first),
            at + size,
        ]
    };
    // Two sides may take more than there is of the picture. Each corner still
    // has all that its sides say, and then nothing is left between them.
    let taken = |i: usize, first: f32, last: f32| {
        let end = whole[i] - last;
        [[0.0, first], [first, end.max(first)], [end, whole[i]]]
    };
    let from = [
        taken(0, slices[3], slices[1]),
        taken(1, slices[0], slices[2]),
    ];
    let to = [
        lines(area.at[0], area.size[0], wide[3], wide[1]),
        lines(area.at[1], area.size[1], wide[0], wide[2]),
    ];
    let scale = |w: f32, s: f32| {
        if s > 0.0 && w > 0.0 {
            Some(w / s)
        } else {
            None
        }
    };
    // How much larger the middle is than in the picture: as much as a side.
    let middle = [
        scale(wide[0], slices[0]).or(scale(wide[2], slices[2])),
        scale(wide[3], slices[3]).or(scale(wide[1], slices[1])),
    ];
    for (row, column) in (0..9).map(|i| (i / 3, i % 3)) {
        let cell = [column, row];
        if cell == [1, 1] && !b.fills {
            continue;
        }
        let of = Rect {
            at: std::array::from_fn(|i| from[i][cell[i]][0]),
            size: std::array::from_fn(|i| from[i][cell[i]][1] - from[i][cell[i]][0]),
        };
        let room = Rect {
            at: std::array::from_fn(|i| to[i][cell[i]]),
            size: std::array::from_fn(|i| to[i][cell[i] + 1] - to[i][cell[i]]),
        };
        if of.size.iter().chain(&room.size).any(|x| *x <= 0.0) {
            continue;
        }
        let mut one = room;
        let mut step = [0.0; 2];
        for i in 0..2 {
            let Some(repeat) = b.repeat[i].filter(|_| cell[i] == 1) else {
                continue;
            };
            // It keeps the shape it has in the picture.
            let by = match cell[1 - i] {
                1 => middle[i].unwrap_or(1.0),
                _ => room.size[1 - i] / of.size[1 - i],
            };
            let size = (of.size[i] * by).max(0.5);
            let times = room.size[i] / size;
            (one.at[i], one.size[i], step[i]) = match repeat {
                Repeat::Round => {
                    let size = room.size[i] / times.round().max(1.0);
                    (room.at[i], size, size)
                }
                Repeat::Space => {
                    let n = (times + 0.001).floor();
                    let gap = (room.size[i] - n * size) / (n + 1.0);
                    if n < 1.0 {
                        (room.at[i], 0.0, 0.0)
                    } else {
                        (room.at[i] + gap, size, size + gap)
                    }
                }
                _ => (room.at[i] + (room.size[i] - size) / 2.0, size, size),
            };
        }
        if one.size.iter().any(|x| *x <= 0.0) {
            continue;
        }
        // Where the whole picture is, for this part of it to be there.
        let by: [f32; 2] = std::array::from_fn(|i| one.size[i] / of.size[i]);
        let all = Rect {
            at: std::array::from_fn(|i| one.at[i] - of.at[i] * by[i]),
            size: std::array::from_fn(|i| whole[i] * by[i]),
        };
        let once = step == [0.0; 2];
        let shown = plain(one);
        let items = match (&b.picture, &found) {
            (Picture::Address(url), Some(Art::Pixels(size))) => {
                if once {
                    out.repeated(art.name(url), *size, all, shown, [false; 2], b.coarse);
                    continue;
                }
                let name = art.name(url);
                let Some(image) = art.pixels(&name, all.size) else {
                    continue;
                };
                vec![Item::Image {
                    image,
                    to: all,
                    shown,
                    repeats: [false; 2],
                    pixelated: b.coarse,
                }]
            }
            (_, Some(Art::Drawing { svg, .. })) => vec![Item::Drawing {
                svg: svg.clone(),
                to: all,
                shown,
            }],
            (Picture::Gradient(g), _) => {
                let whole = Rect {
                    at: [0.0; 2],
                    size: whole,
                };
                let layer = Layer {
                    matrix: Some([by[0], 0.0, 0.0, by[1], all.at[0], all.at[1]]),
                    ..Layer::default()
                };
                let part = Item::Fill {
                    shape: plain(of),
                    brush: g.brush(whole),
                };
                vec![Item::layer(layer), part, Item::Pop]
            }
            _ => continue,
        };
        if once {
            out.items.extend(items);
        } else {
            out.push(Item::Tiles {
                items: items.into(),
                tile: one,
                step,
                shown: plain(room),
            });
        }
    }
    true
}
fn shadow(shape: Shape, s: &Shadow) -> Item {
    Item::Shadow {
        shape,
        offset: s.offset,
        blur: s.blur,
        spread: s.spread,
        color: s.color,
        inset: s.inset,
    }
}
pub fn border(out: &mut Sink, skin: &Skin, f: &Frame, edge: Shape) {
    let is_seen = |i: usize| {
        f.widths[i] > 0.0
            && skin.border_styles[i] != LineStyle::None
            && !is_clear(skin.border_colors[i])
    };
    if !(0..4).any(is_seen) {
        return;
    }
    out.push(Item::Border {
        shape: edge,
        widths: f.widths,
        styles: skin.border_styles,
        colors: skin.border_colors,
    });
}
pub fn background(
    out: &mut Sink,
    skin: &Skin,
    f: &Frame,
    whole: Option<&Frame>,
    art: &mut dyn Gallery,
) {
    if !is_clear(skin.background) && skin.background_clip != Area::Text {
        let fill = Item::Fill {
            shape: f.shape(skin, skin.background_clip),
            brush: Brush::Solid(skin.background),
        };
        on_edge(out, skin, f, skin.background_clip, |out| out.push(fill));
    }
    for l in skin.layers.iter().rev() {
        if l.clip == Area::Text {
            continue;
        }
        let shown = f.shape(skin, l.clip);
        let room = whole.unwrap_or(f).area(l.origin);
        on_edge(out, skin, f, l.clip, |out| layer(out, l, room, shown, art));
    }
}
/// Paints something and, where it is meant for the border alone, takes away
/// what lies within that.
fn on_edge(out: &mut Sink, skin: &Skin, f: &Frame, clip: Area, paint: impl FnOnce(&mut Sink)) {
    if !clip.is_in_edge() {
        return paint(out);
    }
    let own = Layer {
        apart: true,
        ..Layer::default()
    };
    let less = Layer {
        blend: Blend::Erase,
        ..Layer::default()
    };
    out.push(Item::layer(own));
    paint(out);
    let inner = Item::Fill {
        shape: f.shape(skin, Area::Padding),
        brush: Brush::Solid(Color([0, 0, 0, 255])),
    };
    out.items
        .extend([Item::layer(less), inner, Item::Pop, Item::Pop]);
}
/// One picture of a background, laid out in `room`.
pub fn layer(out: &mut Sink, l: &Back, room: Rect, shown: Shape, art: &mut dyn Gallery) {
    if shown.rect.size.iter().any(|x| *x <= 0.0) {
        return;
    }
    if l.blend != Blend::Normal {
        out.push(Item::layer(Layer {
            blend: l.blend,
            ..Layer::default()
        }));
        let same = Back {
            blend: Blend::Normal,
            ..l.clone()
        };
        layer(out, &same, room, shown, art);
        return out.push(Item::Pop);
    }
    if let Some(view) = out.view.filter(|_| l.still) {
        return still(out, l, view, shown, art);
    }
    let found = match &l.picture {
        Picture::None => return,
        Picture::Gradient(_) => None,
        Picture::Address(url) => match art.art(url) {
            Some(a) => Some(a),
            None => return,
        },
    };
    let (natural, ratio) = found.as_ref().map_or(([None; 2], None), Art::natural);
    let mut tile = fitted(&l.fit, natural, ratio, room.size);
    if tile.iter().any(|x| *x < 0.05 || !x.is_finite()) {
        return;
    }
    // One that is made to fit a whole number of times one way, and is as large
    // as it likes the other way, keeps its shape.
    for i in 0..2 {
        let other = 1 - i;
        let is_free = matches!(&l.fit, Fit::Sizes(s) if s[other].is_auto());
        let is_round = l.repeat[i] == Repeat::Round && l.repeat[other] != Repeat::Round;
        if is_free && is_round && ratio.is_some() {
            let n = (room.size[i] / tile[i]).round().max(1.0);
            let by = room.size[i] / n / tile[i];
            tile = tile.map(|x| x * by);
        }
    }
    if let Some(Art::Drawing { .. }) = found {
        // One that is flat without end is no longer than can be painted. Any
        // that is cut here comes out in another shape.
        tile = tile.map(|x| x.min(LONGEST));
    }
    let mut step = [0.0; 2];
    let mut at = [0.0; 2];
    for i in 0..2 {
        // Less than a dot cannot be told apart, and would only be many.
        if l.repeat[i] == Repeat::Yes {
            tile[i] = tile[i].max(1.0);
        }
        let free = room.size[i] - tile[i];
        at[i] = room.at[i] + l.at[i].of(free);
        match l.repeat[i] {
            Repeat::No => {}
            Repeat::Yes => step[i] = tile[i],
            Repeat::Round => {
                let n = (room.size[i] / tile[i]).round().max(1.0);
                tile[i] = room.size[i] / n;
                step[i] = tile[i];
                at[i] = room.at[i];
            }
            Repeat::Space => {
                let n = (room.size[i] / tile[i] + 0.001).floor();
                if n >= 2.0 {
                    step[i] = (room.size[i] - tile[i]) / (n - 1.0);
                    at[i] = room.at[i];
                }
            }
        }
        // Once is enough where one goes over all there is to see.
        let (a, b) = (shown.rect.at[i], shown.rect.at[i] + shown.rect.size[i]);
        if step[i] > 0.0 {
            let first = at[i] + ((a - at[i]) / step[i]).floor() * step[i];
            if first + tile[i] >= b - 0.01 && first + step[i] >= b - 0.01 {
                at[i] = first;
                step[i] = 0.0;
            }
        }
    }
    let tile = Rect { at, size: tile };
    let once = step == [0.0; 2];
    match (&l.picture, found) {
        (Picture::Address(url), Some(Art::Pixels(natural))) => {
            let close = |i: usize| step[i] == 0.0 || (step[i] - tile.size[i]).abs() < 0.01;
            if close(0) && close(1) {
                let repeats = step.map(|s| s > 0.0);
                out.repeated(art.name(url), natural, tile, shown, repeats, l.coarse);
                return;
            }
            let name = art.name(url);
            if let Some(image) = art.pixels(&name, tile.size) {
                let one = Item::Image {
                    image,
                    to: tile,
                    shown: plain(tile),
                    repeats: [false; 2],
                    pixelated: l.coarse,
                };
                tiles(out, one, tile, step, shown);
            }
        }
        (_, Some(art @ Art::Drawing { .. })) => {
            let Some(svg) = art.drawing(tile.size) else {
                return;
            };
            let one = |shown| Item::Drawing {
                svg: svg.clone(),
                to: tile,
                shown,
            };
            match once {
                true => out.push(one(shown)),
                false => tiles(out, one(plain(tile)), tile, step, shown),
            }
        }
        (Picture::Gradient(g), None) => {
            let brush = g.brush(tile);
            if once {
                fill(out, tile, shown, brush);
            } else {
                let one = Item::Fill {
                    shape: plain(tile),
                    brush,
                };
                tiles(out, one, tile, step, shown);
            }
        }
        _ => {}
    }
}
/// One that stays in its place on the screen. What sticks to both of its
/// edges does just that, and where there are no screens it is at the upper
/// edge of its box.
fn still(out: &mut Sink, l: &Back, size: [f32; 2], shown: Shape, art: &mut dyn Gallery) {
    let (top, high) = (shown.rect.at[1], shown.rect.size[1]);
    let clip = Layer {
        clip: Some(shown),
        ..Layer::default()
    };
    let stick = Layer {
        stick: Some(Stick {
            top: Some(top),
            bottom: Some(top + size[1]),
            least: -size[1],
            most: high,
        }),
        ..Layer::default()
    };
    out.items.extend([Item::layer(clip), Item::layer(stick)]);
    let room = Rect {
        at: [0.0, top],
        size,
    };
    let same = Back {
        still: false,
        ..l.clone()
    };
    layer(out, &same, room, plain(room), art);
    out.items.extend([Item::Pop, Item::Pop]);
}
fn tiles(out: &mut Sink, one: Item, tile: Rect, step: [f32; 2], shown: Shape) {
    out.push(Item::Tiles {
        items: Rc::new([one]),
        tile,
        step,
        shown,
    });
}
/// A brush on a rectangle that is seen only within a shape.
fn fill(out: &mut Sink, to: Rect, shown: Shape, brush: Brush) {
    if holds(to, shown.rect) {
        out.push(Item::Fill {
            shape: shown,
            brush,
        });
        return;
    }
    let both = common(to, shown.rect);
    if both.size.iter().any(|x| *x <= 0.0) {
        return;
    }
    let round = shown.radii.iter().flatten().any(|r| *r > 0.0);
    let one = Item::Fill {
        shape: plain(both),
        brush,
    };
    if round {
        let clip = Layer {
            clip: Some(shown),
            ..Layer::default()
        };
        out.items.extend([Item::layer(clip), one, Item::Pop]);
    } else {
        out.push(one);
    }
}
/// How large a picture is drawn.
pub fn fitted(
    fit: &Fit,
    natural: [Option<f32>; 2],
    ratio: Option<f32>,
    room: [f32; 2],
) -> [f32; 2] {
    let by_ratio = |cover: bool| {
        let Some(r) = ratio.filter(|r| *r > 0.0) else {
            return room;
        };
        let wide = [room[0], room[0] / r];
        let high = [room[1] * r, room[1]];
        if (wide[1] >= room[1]) == cover {
            wide
        } else {
            high
        }
    };
    match fit {
        Fit::Cover => by_ratio(true),
        Fit::Contain => by_ratio(false),
        Fit::Sizes([w, h]) => {
            let one = |s: &Size, i: usize| (!s.is_auto()).then(|| s.of(room[i]).max(0.0));
            match (one(w, 0), one(h, 1), ratio) {
                (Some(w), Some(h), _) => [w, h],
                (Some(w), None, Some(r)) => [w, w / r],
                (None, Some(h), Some(r)) => [h * r, h],
                (Some(w), None, None) => [w, natural[1].unwrap_or(room[1])],
                (None, Some(h), None) => [natural[0].unwrap_or(room[0]), h],
                (None, None, r) => match (natural, r) {
                    ([Some(w), Some(h)], _) => [w, h],
                    ([Some(w), None], Some(r)) => [w, w / r],
                    ([None, Some(h)], Some(r)) => [h * r, h],
                    ([None, None], Some(_)) => by_ratio(false),
                    ([w, h], None) => [w.unwrap_or(room[0]), h.unwrap_or(room[1])],
                },
            }
        }
    }
}

pub fn outline(out: &mut Sink, skin: &Skin, f: &Frame) {
    let Some(o) = &skin.outline else { return };
    let edge = f.shape(skin, Area::Border);
    let by = o.offset + o.width;
    let mut shape = grown(edge, by);
    // However far inside it is, its two sides meet in the middle at most.
    for i in 0..2 {
        let least = 2.0 * o.width;
        if by < 0.0 && shape.rect.size[i] < least {
            shape.rect.size[i] = least;
            shape.rect.at[i] = edge.rect.at[i] + edge.rect.size[i] / 2.0 - o.width;
        }
    }
    out.push(Item::Border {
        shape,
        widths: [o.width; 4],
        styles: [o.style; 4],
        colors: [o.color; 4],
    });
}

/// What of a box a `clip-path` leaves. `margin` is what is around it.
pub fn clip(l: &mut Layer, c: &Clipping, f: &Frame, margin: [f32; 4], skin: &Skin) {
    let area = match c.within {
        Within::Margin | Within::Border | Within::HalfBorder => Area::Border,
        Within::Padding => Area::Padding,
        Within::Content => Area::Content,
    };
    let mut edge = f.shape(skin, area);
    if c.within == Within::Margin {
        edge.rect = inset(edge.rect, margin.map(|m| -m));
        for (r, sides) in edge.radii.iter_mut().zip([[3, 0], [1, 0], [1, 2], [3, 2]]) {
            *r = [0, 1].map(|i| kobo_flow::style::round_with(r[i], margin[sides[i]]));
        }
    }
    if c.within == Within::HalfBorder {
        let half = f.widths.map(|w| w / 2.0);
        edge.rect = inset(edge.rect, half);
        for (r, sides) in edge.radii.iter_mut().zip([[3, 0], [1, 0], [1, 2], [3, 2]]) {
            let less = [0, 1].map(|i| r[i] - half[sides[i]]);
            // A corner that is round one way only is none.
            *r = match less.iter().all(|x| *x > 0.0) {
                true => less,
                false => [0.0; 2],
            };
        }
    }
    match &c.shape {
        Some(s) => cut(l, s, edge.rect),
        None => l.clip = Some(edge),
    }
}
/// What a shape leaves of a box.
pub fn cut(l: &mut Layer, c: &Cut, r: Rect) {
    let [w, h] = r.size;
    match c {
        Cut::Inset(sides, radii) => {
            let wide = |i: usize| if i % 2 == 1 { w } else { h };
            let rect = inset(r, std::array::from_fn(|i| sides[i].of(wide(i))));
            l.clip = Some(Shape {
                rect,
                radii: corners_of(radii, r.size, rect.size, [false; 4]),
                bends: Default::default(),
            });
        }
        Cut::Ellipse(radii, at, circle) => {
            let c = [at[0].of(w), at[1].of(h)];
            let across = w.hypot(h) / std::f32::consts::SQRT_2;
            let whole = if *circle { [across; 2] } else { [w, h] };
            let radii = [0, 1].map(|i| radii[i].within(whole[i]));
            let radii = Radius::both(&radii, c, r.size, *circle);
            l.clip = Some(Shape {
                rect: Rect {
                    at: [r.at[0] + c[0] - radii[0], r.at[1] + c[1] - radii[1]],
                    size: [radii[0] * 2.0, radii[1] * 2.0],
                },
                radii: [radii; 4],
                bends: Default::default(),
            });
        }
        Cut::Polygon(all, is_odd) => {
            l.is_odd = *is_odd;
            let one = |p: &[Size; 2]| [r.at[0] + p[0].of(w), r.at[1] + p[1].of(h)];
            l.corners = Some(all.iter().map(one).collect());
        }
        Cut::Line(t, zoom) => {
            // Of a line that is none nothing is seen.
            let all = crate::boxes::along::ring(t, [f64::from(w), f64::from(h)]);
            let all = all.unwrap_or_default().into_iter();
            let one = |p: [f32; 2]| [r.at[0] + p[0] * zoom, r.at[1] + p[1] * zoom];
            l.corners = Some(all.map(one).collect());
            let args = t.split_once('(').map_or("", |a| a.1);
            l.is_odd = args.trim_start().starts_with("evenodd");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect {
            at: [x, y],
            size: [w, h],
        }
    }
    #[test]
    fn a_path_cuts_a_box_with_the_holes_that_are_in_it() {
        let c = "path(evenodd, \"M0 0h9v9h-9z M3 3h3v3h-3z\")";
        let mut l = Layer::default();
        cut(
            &mut l,
            &Cut::Line(c.into(), 1.0),
            rect(10.0, 20.0, 50.0, 50.0),
        );
        let all = l.corners.take().unwrap();
        let sides = all.iter().zip(all.iter().skip(1));
        let area: f32 = sides.map(|(a, b)| a[0] * b[1] - b[0] * a[1]).sum::<f32>() / 2.0;
        assert_eq!((all[0], area.abs()), ([10.0, 20.0], 72.0));
        cut(
            &mut l,
            &Cut::Line(
                "shape(from center, hline to right, vline to bottom)".into(),
                1.0,
            ),
            rect(0.0, 0.0, 50.0, 40.0),
        );
        assert_eq!(l.corners.unwrap()[1], [50.0, 20.0]);
    }
    #[test]
    fn corners_that_would_meet_become_a_half_circle() {
        let r = std::array::from_fn(|_| [Size::Sum(999.0, 0.0), Size::Sum(999.0, 0.0)]);
        assert_eq!(corners(&r, [100.0, 40.0], [false; 4]), [[20.0; 2]; 4]);
        // The largest number there is, which is how pages ask for round ends.
        let r = std::array::from_fn(|_| [Size::Sum(f32::MAX, 0.0), Size::Sum(f32::MAX, 0.0)]);
        for r in corners(&r, [100.0, 40.0], [false; 4]).into_iter().flatten() {
            assert!((r - 20.0).abs() < 0.01, "{r}");
        }
    }
    #[test]
    fn a_picture_that_covers_keeps_its_shape() {
        let natural = [Some(200.0), Some(100.0)];
        let cover = fitted(&Fit::Cover, natural, Some(2.0), [100.0, 100.0]);
        let contain = fitted(&Fit::Contain, natural, Some(2.0), [100.0, 100.0]);
        assert_eq!((cover, contain), ([200.0, 100.0], [100.0, 50.0]));
    }
    #[test]
    fn a_picture_at_the_right_edge_is_painted_once() {
        let l = Back {
            picture: Picture::Address("a".into()),
            at: [Size::Sum(0.0, 1.0), Size::Sum(0.0, 0.5)],
            fit: Fit::Sizes([Size::Auto, Size::Auto]),
            repeat: [Repeat::No; 2],
            origin: Area::Padding,
            clip: Area::Border,
            nth: 0,
            still: false,
            blend: Blend::Normal,
            by_light: false,
            coarse: true,
        };
        struct One;
        impl Gallery for One {
            fn art(&mut self, _: &str) -> Option<Art> {
                Some(Art::Pixels([10.0, 10.0]))
            }
            fn pixels(&mut self, _: &str, _: [f32; 2]) -> Option<Image> {
                None
            }
        }
        let mut out = Sink::default();
        let room = rect(0.0, 0.0, 100.0, 30.0);
        layer(&mut out, &l, room, plain(room), &mut One);
        let [Item::Image {
            to,
            repeats,
            pixelated,
            ..
        }] = &out.items[..]
        else {
            panic!("not one picture")
        };
        assert_eq!((*to, *repeats), (rect(90.0, 10.0, 10.0, 10.0), [false; 2]));
        assert!(pixelated, "the dots of it are to keep their edges");
    }
    #[test]
    fn a_picture_that_is_made_to_fit_one_way_keeps_its_shape_the_other_way() {
        let of = |repeat, fit: [Size; 2], art: Art| {
            struct One(Art);
            impl Gallery for One {
                fn art(&mut self, _: &str) -> Option<Art> {
                    Some(self.0.clone())
                }
                fn pixels(&mut self, _: &str, _: [f32; 2]) -> Option<Image> {
                    None
                }
            }
            let l = Back {
                picture: Picture::Address("a".into()),
                at: [Size::Sum(0.0, 0.0), Size::Sum(0.0, 0.0)],
                fit: Fit::Sizes(fit),
                repeat,
                origin: Area::Padding,
                clip: Area::Border,
                nth: 0,
                still: false,
                blend: Blend::Normal,
                by_light: false,
                coarse: false,
            };
            let mut out = Sink::default();
            let room = rect(0.0, 0.0, 180.0, 180.0);
            layer(&mut out, &l, room, plain(room), &mut One(art));
            out.items.first().map(|i| match i {
                Item::Image { to, .. } | Item::Drawing { to, .. } => to.size,
                _ => panic!("no picture"),
            })
        };
        let square = || Art::Pixels([100.0, 100.0]);
        let wide = || [Size::Sum(52.0, 0.0), Size::Auto];
        let (round, yes) = (Repeat::Round, Repeat::Yes);
        assert_eq!(of([round, yes], wide(), square()), Some([60.0; 2]));
        // With a size for both ways only one changes.
        let both = [Size::Sum(52.0, 0.0), Size::Sum(52.0, 0.0)];
        assert_eq!(of([round, yes], both, square()), Some([60.0, 52.0]));

        // A view that is flat without end is still seen, and one with no room
        // at all is not.
        let flat = Art::Drawing {
            svg: "<svg/>".into(),
            size: [Some(8.0), Some(4e-9)],
            ratio: Some(2e9),
        };
        let tall = [Size::Auto, Size::Sum(0.0, 1.0)];
        assert_eq!(of([Repeat::No; 2], tall, flat), Some([LONGEST, 180.0]));
        // One that is only very wide keeps its shape.
        let wide = Art::Drawing {
            svg: "<svg/>".into(),
            size: [None; 2],
            ratio: Some(2000.0),
        };
        let high = [Size::Auto, Size::Sum(100.0, 0.0)];
        assert_eq!(of([Repeat::No; 2], high, wide), Some([2e5, 100.0]));
        let none = Art::Drawing {
            svg: "<svg/>".into(),
            size: [Some(0.0); 2],
            ratio: None,
        };
        assert_eq!(of([Repeat::No; 2], [Size::Auto, Size::Auto], none), None);
    }
    #[test]
    fn a_clip_may_go_along_the_middle_of_a_border() {
        let mut skin = Skin::plain();
        skin.radii = Some(std::array::from_fn(|_| {
            [Size::Sum(20.0, 0.0), Size::Sum(20.0, 0.0)]
        }));
        let f = Frame {
            border: rect(0.0, 0.0, 100.0, 80.0),
            widths: [10.0, 30.0, 20.0, 40.0],
            ..Frame::default()
        };
        let c = super::super::skin::clipping("half-border-box", 1.0).unwrap();
        let mut l = Layer::default();
        clip(&mut l, &c, &f, [0.0; 4], &skin);
        let s = l.clip.unwrap();
        assert_eq!(s.rect, rect(20.0, 5.0, 65.0, 65.0));
        assert_eq!(s.radii, [[0.0; 2], [5.0, 15.0], [5.0, 10.0], [0.0; 2]]);
    }
    #[test]
    fn each_corner_of_a_border_has_the_whole_picture_where_all_sides_ask_for_it() {
        struct Dot;
        impl Gallery for Dot {
            fn art(&mut self, _: &str) -> Option<Art> {
                Some(Art::Pixels([1.0, 1.0]))
            }
            fn pixels(&mut self, _: &str, _: [f32; 2]) -> Option<Image> {
                None
            }
        }
        let b = BorderPicture {
            picture: Picture::Address("a".into()),
            slices: [Slice::Share(1.0); 4],
            fills: true,
            widths: std::array::from_fn(|_| Reach::Times(1.0)),
            outsets: std::array::from_fn(|_| Reach::Times(0.0)),
            repeat: [None; 2],
            coarse: false,
        };
        let f = Frame {
            border: rect(0.0, 0.0, 100.0, 60.0),
            widths: [20.0; 4],
            ..Frame::default()
        };
        let mut out = Sink::default();
        assert!(border_picture(&mut out, &b, &f, &mut Dot));
        let place = |i: &Item| match i {
            Item::Image { to, .. } => *to,
            _ => panic!("no picture"),
        };
        let places: Vec<_> = out.items.iter().map(place).collect();
        // Nothing of it is left for the sides and the middle.
        let corners = [[0.0, 0.0], [80.0, 0.0], [0.0, 40.0], [80.0, 40.0]];
        assert_eq!(places, corners.map(|[x, y]| rect(x, y, 20.0, 20.0)));
    }
    #[test]
    fn a_box_cut_to_one_of_its_parts_keeps_its_round_corners() {
        let mut skin = Skin::plain();
        skin.radii = Some(std::array::from_fn(|_| {
            [Size::Sum(20.0, 0.0), Size::Sum(20.0, 0.0)]
        }));
        let f = Frame {
            border: rect(10.0, 10.0, 100.0, 100.0),
            widths: [5.0; 4],
            ..Frame::default()
        };
        let cut_to = |within| {
            let mut l = Layer::default();
            let c = Clipping {
                shape: None,
                within,
            };
            clip(&mut l, &c, &f, [20.0; 4], &skin);
            l.clip.expect("a shape")
        };
        let inner = cut_to(Within::Padding);
        assert_eq!(inner.rect, rect(15.0, 15.0, 90.0, 90.0));
        assert_eq!(inner.radii, [[15.0; 2]; 4]);
        let outer = cut_to(Within::Margin);
        assert_eq!(outer.rect, rect(-10.0, -10.0, 140.0, 140.0));
        assert_eq!(outer.radii, [[40.0; 2]; 4]);
    }
    #[test]
    fn a_share_in_a_round_inset_is_one_of_the_whole_box() {
        let mut l = Layer::default();
        let part = || Size::Sum(0.0, 0.1);
        let c = Cut::Inset(
            std::array::from_fn(|_| Size::Sum(20.0, 0.0)),
            std::array::from_fn(|_| [part(), part()]),
        );
        cut(&mut l, &c, rect(0.0, 0.0, 100.0, 100.0));
        assert_eq!(l.clip.expect("a shape").radii, [[10.0; 2]; 4]);
    }
    #[test]
    fn a_circle_cut_out_of_a_box_reaches_the_nearest_side() {
        let mut l = Layer::default();
        let half = || [Size::Sum(0.0, 0.5), Size::Sum(0.0, 0.5)];
        let near = || crate::scene::skin::Wide::To(Radius::NEAR);
        let c = Cut::Ellipse([near(), near()], half(), true);
        cut(&mut l, &c, rect(0.0, 0.0, 40.0, 20.0));
        let clip = l.clip.expect("a shape");
        assert_eq!(clip.rect, rect(10.0, 0.0, 20.0, 20.0));
    }
}
