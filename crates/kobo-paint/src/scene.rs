//! What is to be painted. Lengths are CSS pixels, measured from the top left
//! corner of the page.

use crate::raster::{both, Blend, NOWHERE};
use std::rc::Rc;

/// Red, green, blue and how much of it covers what is behind.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Color(pub [u8; 4]);

/// A rectangle by its corner and its size.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub at: [f32; 2],
    pub size: [f32; 2],
}

/// A rectangle with corners that may be round: the two radii of each corner,
/// from the top left one clockwise.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Shape {
    pub rect: Rect,
    pub radii: [[f32; 2]; 4],
    pub bends: [Bend; 4],
}

/// How a corner goes from one side to the other within its two radii.
///
/// Its curve is `x^k + y^k = 1` where `k` is two to the power of some number: 1
/// is part of an ellipse, 0 a straight line, and less than that goes inwards
/// just as far. That number is kept in sixteenths and without the 1, so that
/// nothing at all is the usual corner.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Bend(i8);
impl Bend {
    pub fn new(power: f32) -> Self {
        // As far as this counts as going to the corner itself.
        Bend(((power - 1.0) * 16.0).round().clamp(-127.0, 127.0) as i8)
    }
    fn power(self) -> f32 {
        1.0 + f32::from(self.0) / 16.0
    }
    /// Whether it leaves nothing out.
    pub fn is_square(self) -> bool {
        self.0 == i8::MAX
    }
    /// How much smaller its radii get for each step that its sides go in, for
    /// an edge that is as wide there as beside it.
    pub fn shrinks(self) -> f32 {
        // What the line between two sides loses of its length.
        let line = 2.0 - std::f32::consts::SQRT_2;
        match self.power() {
            p if p >= 1.0 => 1.0,
            p if p >= 0.0 => line + (1.0 - line) * p,
            p => line * (1.0 + p).max(0.0),
        }
    }
    /// A place on its curve, `part` of the way along, seen from the middle of
    /// the ellipse it would be. Each side of it is at 1.
    pub fn at(self, part: f32) -> [f32; 2] {
        let a = part * std::f32::consts::FRAC_PI_2;
        let [x, y] = [a.cos().max(0.0), a.sin().max(0.0)];
        if self.0 == 0 {
            return [x, y];
        }
        let p = self.power();
        if self.is_square() {
            let far = (x.max(y)).max(f32::MIN_POSITIVE);
            return [x / far, y / far];
        }
        // Even steps in the angle of the ellipse, then bent. The other half of
        // the curves is this one turned over.
        let k = p.abs().exp2();
        let one = |v: f32| (v * v).powf(1.0 / k);
        match p < 0.0 {
            true if self.0 == -i8::MAX => {
                let far = (x.max(y)).max(f32::MIN_POSITIVE);
                [1.0 - y / far, 1.0 - x / far]
            }
            true => [1.0 - one(y), 1.0 - one(x)],
            false => [one(x), one(y)],
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Brush {
    Solid(Color),
    /// A film is shown here by the program, which finds the element by this
    /// number. Where there is nobody to show it, it is a plain color.
    Film(u32, Color),
    /// From one point to another, with places from 0 to 1 along the way.
    Linear {
        from: [f32; 2],
        to: [f32; 2],
        stops: Vec<(f32, Color)>,
        repeats: bool,
    },
    /// Out from a point as far as the two radii.
    Radial {
        at: [f32; 2],
        radii: [f32; 2],
        stops: Vec<(f32, Color)>,
        repeats: bool,
    },
    Conic {
        at: [f32; 2],
        /// Where it starts, clockwise from the top, in radians.
        angle: f32,
        stops: Vec<(f32, Color)>,
        repeats: bool,
    },
}

/// Pixels that have been decoded, not premultiplied.
///
/// How many bytes there are for each says what they are, as most of a page's
/// memory is in here: four are a color and its alpha, two are a grey and its
/// alpha, and one is a grey that nothing is seen through.
#[derive(Clone, Debug, PartialEq)]
pub struct Image {
    pub size: [u32; 2],
    pub rgba: Rc<[u8]>,
}
impl Image {
    /// The bytes for each pixel, or `None` if they are not all there.
    pub fn each(&self) -> Option<usize> {
        let [w, h] = self.size.map(|n| n as usize);
        let all = w.checked_mul(h).filter(|n| *n > 0)?;
        [1, 2, 4]
            .into_iter()
            .find(|n| all.checked_mul(*n) == Some(self.rgba.len()))
    }
    /// All pixels as colors with their alpha.
    pub fn colors(&self) -> impl Iterator<Item = [u8; 4]> + '_ {
        let each = self.each().unwrap_or(4);
        self.rgba.chunks_exact(each).map(|p| match *p {
            [r, g, b, a] => [r, g, b, a],
            [v, a] => [v, v, v, a],
            _ => [p[0], p[0], p[0], 255],
        })
    }
    /// The same picture in no more than so many pixels, and in greys if that
    /// is all that can be shown. `None` for one that is not whole.
    pub fn lean(self, most: usize, greys: bool) -> Option<Image> {
        let each = self.each()?;
        let [w, h] = self.size.map(|n| n as usize);
        let mut step = 1;
        while w.div_ceil(step) * h.div_ceil(step) > most.max(1) {
            step += 1;
        }
        if step == 1 && (!greys || each < 4) {
            return Some(self);
        }
        let clear = each != 1 && self.rgba.chunks_exact(each).any(|p| p[each - 1] < 255);
        let size = [w.div_ceil(step), h.div_ceil(step)];
        let to = match (greys || each < 4, clear) {
            (true, false) => 1,
            (true, true) => 2,
            (false, _) => 4,
        };
        let mut out = Vec::with_capacity(size[0] * size[1] * to);
        for y in 0..size[1] {
            for x in 0..size[0] {
                // Each is the middle of those it stands for, where what is
                // not seen has no part in the color.
                let mut sum = [0usize; 4];
                let mut count = 0;
                for y in y * step..((y + 1) * step).min(h) {
                    for x in x * step..((x + 1) * step).min(w) {
                        let p = &self.rgba[(y * w + x) * each..][..each];
                        let a = usize::from(if each == 1 { 255 } else { p[each - 1] });
                        for (k, s) in sum[..3].iter_mut().enumerate() {
                            *s += usize::from(p[if each < 4 { 0 } else { k }]) * a;
                        }
                        sum[3] += a;
                        count += 1;
                    }
                }
                let all = sum[3].max(1);
                let [r, g, b] = [0, 1, 2].map(|k| ((sum[k] + all / 2) / all) as u8);
                let a = ((sum[3] + count / 2) / count) as u8;
                match to {
                    1 => out.push(crate::raster::grey(r, g, b)),
                    2 => out.extend([crate::raster::grey(r, g, b), a]),
                    _ => out.extend([r, g, b, a]),
                }
            }
        }
        Some(Image {
            size: size.map(|n| n as u32),
            rgba: out.into(),
        })
    }
}

/// A decoded picture that can go from one thread to another, which an [`Image`]
/// cannot. Its bytes are those that an image has.
#[derive(Clone, Debug, PartialEq)]
pub struct Loose {
    pub size: [u32; 2],
    pub rgba: Vec<u8>,
}
/// The pictures of a file that has one after another. A thread that does not
/// paint makes them.
pub trait Frames: Send {
    /// The next one, and for how long it is shown. It goes on from the first
    /// one as often as the file says, and there is none after that.
    fn next(&mut self) -> Option<(Loose, std::time::Duration)>;
    /// What is kept for it meanwhile.
    fn bytes(&self) -> usize;
    /// Which of them the last one was.
    fn place(&self) -> Place;
    /// Has the next one be that one. Only for what has not given any yet.
    fn go_to(&mut self, place: Place);
}
/// How often a file has begun with its first picture, and how many there were
/// since it last did.
pub type Place = (u64, usize);
pub const FIRST: Place = (1, 1);
impl From<Loose> for Image {
    fn from(l: Loose) -> Image {
        Image {
            size: l.size,
            rgba: l.rgba.into(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LineStyle {
    #[default]
    None,
    Solid,
    Dashed,
    Dotted,
    Double,
    Groove,
    Ridge,
    Inset,
    Outset,
    Wavy,
}

/// One letter as the font draws it, from the start of its run.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Glyph {
    /// Its number in the face.
    pub id: u16,
    pub at: [f32; 2],
}

/// Letters of one face and size on one line.
#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    pub face: crate::fonts::FaceId,
    pub size: f32,
    /// Where the line they stand on begins.
    pub at: [f32; 2],
    pub glyphs: Rc<[Glyph]>,
    pub color: Color,
    /// Drawn heavier or at a slant since the family has no such face.
    pub fake_bold: bool,
    pub fake_italic: bool,
    /// Drawn soft, as the shadow of other text: as wide as in `text-shadow`.
    pub blur: f32,
    /// Only a line along the edges of the letters is drawn, that wide. 0 for
    /// the letters themselves.
    pub stroke: f32,
    /// Another run draws such a line around these, so they do not have to stand
    /// out from what is behind them.
    pub edged: bool,
}

impl Run {
    pub fn letters(&self) -> Letters<'_> {
        Letters {
            face: self.face,
            size: self.size,
            at: self.at,
            glyphs: &self.glyphs,
            color: self.color,
            fake_bold: self.fake_bold,
            fake_italic: self.fake_italic,
            blur: self.blur,
            stroke: self.stroke,
            edged: self.edged,
        }
    }
}
/// What a [`Run`] or a line of [`Lines`] has.
#[derive(Clone, Copy, Debug)]
pub struct Letters<'a> {
    pub face: crate::fonts::FaceId,
    pub size: f32,
    pub at: [f32; 2],
    pub glyphs: &'a [Glyph],
    pub color: Color,
    pub fake_bold: bool,
    pub fake_italic: bool,
    pub blur: f32,
    pub stroke: f32,
    pub edged: bool,
}

/// What the letters of most faces touch, from the left, the top, the right and
/// the bottom edge.
///
/// Some letters reach further, but then one line of text would count as being
/// in the next column.
pub fn near(l: &Letters) -> [f32; 4] {
    if l.glyphs.is_empty() {
        return NOWHERE;
    }
    let of = |all, g: &Glyph| both(all, [g.at[0], g.at[1], g.at[0], g.at[1]]);
    let s = l.glyphs.iter().fold(NOWHERE, of);
    let more = l.blur * 1.6 + l.stroke * 2.0 + 1.0;
    let (size, [x, y]) = (l.size.abs(), l.at);
    [
        s[0] - size * 0.1 - more + x,
        s[1] - size * 1.2 - more + y,
        s[2] + size * 1.1 + more + x,
        s[3] + size * 0.5 + more + y,
    ]
}

/// Text on lines one after another. A page may have hundreds of thousands of
/// lines with a letter or two on each, and an item for each would take ten
/// times the room of what is written there.
#[derive(Clone, Debug, PartialEq)]
pub struct Lines {
    /// How they look: the first runs that did, without their letters.
    looks: Vec<Run>,
    /// Where each begins, the number of the letter after its last one, and
    /// that of its look.
    lines: Vec<([f32; 2], u32, u8)>,
    /// How far along the line each letter is and its number in the face, with
    /// the place of its height among `heights`. Two scenes of a whole book are
    /// there at once while a new one is made.
    glyphs: Vec<(f32, u16, u16)>,
    /// Most letters stand on the line. The first of these is 0.
    heights: Vec<f32>,
    /// All that they may touch, from the left, the top, the right and the
    /// bottom edge. A page is asked for it with each frame, and a long one has
    /// far too many letters to go over then.
    sides: [f32; 4],
    /// The same for letters as they are in most faces.
    near: [f32; 4],
}
impl Lines {
    /// So high they may be, that a screen does not look at far more of them
    /// than it shows.
    const HIGH: f32 = 512.0;
    const LOOKS: usize = 200;

    fn of(first: &Run) -> Lines {
        let mut all = Lines {
            looks: Vec::new(),
            lines: Vec::new(),
            glyphs: Vec::new(),
            heights: vec![0.0],
            sides: NOWHERE,
            near: NOWHERE,
        };
        all.add(first);
        all
    }
    fn has_room(&self, r: &Run) -> bool {
        (self.lines[0].0[1] - r.at[1]).abs() < Lines::HIGH
            && self.looks.len() < Lines::LOOKS
            && self.heights.len() + r.glyphs.len() < usize::from(u16::MAX)
    }
    fn add(&mut self, r: &Run) {
        for g in r.glyphs.iter() {
            let mut n = 0;
            if g.at[1] != 0.0 {
                n = self.heights.len() - 1;
                if self.heights[n] != g.at[1] {
                    self.heights.push(g.at[1]);
                    n += 1;
                }
            }
            self.glyphs.push((g.at[0], g.id, n as u16));
        }
        let is_same = |a: &Run| {
            a.face == r.face
                && a.size == r.size
                && a.color == r.color
                && [a.fake_bold, a.fake_italic] == [r.fake_bold, r.fake_italic]
                && [a.blur, a.stroke] == [r.blur, r.stroke]
                && a.edged == r.edged
        };
        let look = self.looks.iter().rposition(is_same).unwrap_or_else(|| {
            self.looks.push(Run {
                glyphs: Rc::new([]),
                ..r.clone()
            });
            self.looks.len() - 1
        });
        let end = self.glyphs.len() as u32;
        self.lines.push((r.at, end, look as u8));
        let letters = &r.letters();
        self.sides = crate::raster::with_letters(self.sides, letters);
        self.near = both(self.near, near(letters));
    }
    /// All that they may touch, from the left, the top, the right and the
    /// bottom edge.
    pub fn sides(&self) -> [f32; 4] {
        self.sides
    }
    /// The same for letters as they are in most faces, see [`near`].
    pub fn near(&self) -> [f32; 4] {
        self.near
    }
    /// How far from their lines letters may reach. Those of odd faces go far
    /// beyond them.
    pub fn reach(&self) -> f32 {
        let one = |l: &Run| l.size.abs() * 2.0 + l.blur.abs() * 1.6 + l.stroke.abs() * 2.0 + 2.0;
        self.looks.iter().map(one).fold(0.0, f32::max)
    }
    /// Whether these are soft shadows of words and no words.
    pub fn is_shadow(&self) -> bool {
        self.looks.iter().all(|l| l.blur > 0.0)
    }
    /// How many lines there are, counting each run on one.
    pub fn count(&self) -> usize {
        self.lines.len()
    }
    /// Goes over the lines that `wanted` says yes to, by where they begin.
    pub fn each(&self, wanted: impl Fn([f32; 2]) -> bool, mut f: impl FnMut(&Letters)) {
        let (mut from, mut glyphs) = (0, Vec::new());
        // Marks may be far from the line of their letters.
        let size = self.looks.iter().map(|l| l.size).fold(f32::MAX, f32::min);
        let far = self.heights.iter().any(|h| h.abs() > size);
        for &(at, end, look) in &self.lines {
            let part = from..end as usize;
            from = end as usize;
            if !far && !wanted(at) {
                continue;
            }
            glyphs.clear();
            glyphs.extend(self.glyphs[part].iter().map(|&(x, id, n)| Glyph {
                id,
                at: [x, self.heights[usize::from(n)]],
            }));
            f(&Letters {
                at,
                glyphs: &glyphs,
                ..self.looks[usize::from(look)].letters()
            });
        }
    }
}

/// Lines along text one after another that all look the same.
#[derive(Clone, Debug, PartialEq)]
pub struct Strokes {
    pub thickness: f32,
    pub style: LineStyle,
    pub color: Color,
    /// Where each begins, and how long it is.
    pub lines: Vec<([f32; 2], f32)>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    Fill {
        shape: Shape,
        brush: Brush,
    },
    /// The four sides, top, right, bottom and left, within the shape.
    Border {
        shape: Shape,
        widths: [f32; 4],
        styles: [LineStyle; 4],
        colors: [Color; 4],
    },
    /// What is there already is seen through this box, made soft and with its
    /// colors changed as a layer's are.
    Glass {
        shape: Shape,
        blur: f32,
        filter: [f32; 4],
        /// What else is done to them, after that.
        tint: Option<Rc<[Tint]>>,
        /// It is alone in a layer that has pixels of its own, and what is
        /// behind that is seen.
        through: bool,
    },
    Shadow {
        shape: Shape,
        offset: [f32; 2],
        blur: f32,
        spread: f32,
        color: Color,
        inset: bool,
    },
    Text(Run),
    Lines(Rc<Lines>),
    /// A line under, over or through text.
    Line {
        from: [f32; 2],
        length: f32,
        thickness: f32,
        style: LineStyle,
        color: Color,
    },
    Strokes(Rc<Strokes>),
    /// A picture put into `to`, seen only within `shown`. It is repeated from
    /// there in both directions as far as `repeats` says.
    Image {
        image: Image,
        to: Rect,
        shown: Shape,
        repeats: [bool; 2],
        /// Sharp edges in place of soft ones.
        pixelated: bool,
    },
    /// A drawing, painted at the density of the panel.
    Drawing {
        svg: Rc<str>,
        to: Rect,
        shown: Shape,
    },
    /// The same things again and again, moved by whole steps from where they
    /// are, wherever that is within `shown`. A step of 0 does not repeat.
    Tiles {
        items: Rc<[Item]>,
        /// The room one of them takes.
        tile: Rect,
        step: [f32; 2],
        shown: Shape,
    },
    /// What comes until the matching [`Item::Pop`] is one layer.
    /// Few items are one, and it is far larger than the others.
    Push(Box<Layer>),
    Pop,
}
impl Item {
    pub fn layer(l: Layer) -> Item {
        Item::Push(Box::new(l))
    }
    /// The picture that this shows, and where one of it goes. It may be there
    /// again and again with room in between.
    pub fn picture(&self) -> Option<(&Image, &Rect)> {
        match self {
            Item::Image { image, to, .. } => Some((image, to)),
            Item::Tiles { items, .. } => match &items[..] {
                [Item::Image { image, to, .. }] => Some((image, to)),
                _ => None,
            },
            _ => None,
        }
    }
    /// The same, to give it other pixels.
    pub fn picture_mut(&mut self) -> Option<(&mut Image, &Rect)> {
        self.picture()?;
        match self {
            Item::Image { image, to, .. } => Some((image, to)),
            Item::Tiles { items, .. } => match Rc::make_mut(items) {
                [Item::Image { image, to, .. }] => Some((image, to)),
                _ => None,
            },
            _ => None,
        }
    }
    /// Puts a line along text after other things, together with those just
    /// before it that look the same.
    pub fn add_stroke(to: &mut Vec<Item>, look: (f32, LineStyle, Color), at: [f32; 2], long: f32) {
        let far = |a: &[f32; 2]| (at[1] - a[1]).abs() < Lines::HIGH;
        match to.last_mut() {
            Some(Item::Strokes(s))
                if (s.thickness, s.style, s.color) == look && far(&s.lines[0].0) =>
            {
                Rc::make_mut(s).lines.push((at, long));
            }
            Some(&mut Item::Line {
                from,
                length,
                thickness,
                style,
                color,
            }) if (thickness, style, color) == look && far(&from) => {
                to.pop();
                to.push(Item::Strokes(Rc::new(Strokes {
                    thickness,
                    style,
                    color,
                    lines: vec![(from, length), (at, long)],
                })));
            }
            _ => to.push(Item::Line {
                from: at,
                length: long,
                thickness: look.0,
                style: look.1,
                color: look.2,
            }),
        }
    }
    /// Puts text after other things, together with other text right before it.
    pub fn add_text(to: &mut Vec<Item>, run: Run) {
        match to.last_mut() {
            Some(Item::Lines(all)) if all.has_room(&run) => Rc::make_mut(all).add(&run),
            Some(Item::Text(first)) => {
                let mut all = Lines::of(first);
                if !all.has_room(&run) {
                    return to.push(Item::Text(run));
                }
                all.add(&run);
                to.pop();
                to.push(Item::Lines(Rc::new(all)));
            }
            last => {
                // Nothing comes to those before any more, and there are many.
                if let Some(all) = last.and_then(Item::lines_alone) {
                    all.lines.shrink_to_fit();
                    all.glyphs.shrink_to_fit();
                }
                to.push(Item::Text(run));
            }
        }
    }
    fn lines_alone(&mut self) -> Option<&mut Lines> {
        match self {
            Item::Lines(all) => Rc::get_mut(all),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Layer {
    /// Nothing is seen beyond this.
    pub clip: Option<Shape>,
    /// 1 for what covers all that is behind it.
    pub opacity: Option<f32>,
    /// `a, b, c, d, e, f` of a CSS matrix, about the corner of the page.
    pub matrix: Option<[f32; 6]>,
    /// How it leans away from who looks at it, before it is moved.
    pub lean: Option<Lean>,
    /// The amounts of `filter`: grayscale, brightness, contrast, invert.
    pub filter: Option<[f32; 4]>,
    /// What else is done to its colors, after it was made soft.
    pub tint: Option<Rc<[Tint]>>,
    /// The width of the bell curve that makes all of it soft.
    pub blur: f32,
    /// Whatever is in it casts this shadow.
    pub shadow: Option<DropShadow>,
    /// Nothing is seen outside of this either: its corners, one after another.
    pub corners: Option<Rc<[[f32; 2]]>>,
    /// What these go around twice is not seen either.
    pub is_odd: bool,
    /// Seen only as far as these cover what is behind them, whatever their
    /// color.
    pub mask: Option<Rc<[Item]>>,
    /// How it is mixed with what is behind it.
    pub blend: Blend,
    /// What is in it mixes with nothing that is behind it.
    pub apart: bool,
    /// Moves along when the page is scrolled past it.
    pub stick: Option<Stick>,
    /// The number of what a page may move from one picture to the next, so that
    /// whoever has a sheet for it finds it again. 0 for all others.
    pub mover: u32,
}
impl Layer {
    /// Nothing happens to what is in such a layer but that it is cut off, so
    /// each thing in it can be in one of its own.
    pub fn is_only_a_frame(&self) -> bool {
        self.opacity.is_none_or(|o| o >= 1.0)
            && self.matrix.is_none()
            && self.lean.is_none()
            && self.filter.is_none()
            && self.tint.is_none()
            && self.blur <= 0.0
            && self.shadow.is_none()
            && self.corners.is_none()
            && self.mask.is_none()
            && self.blend == Blend::Normal
            && !self.apart
    }
}

/// What stands in space gets smaller the further away it is. A flat move is
/// right at one point of it, and this is what is missing at all others.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Lean {
    pub at: [f32; 2],
    /// How much farther it is for each step to the right and down.
    pub by: [f32; 2],
}
impl Lean {
    /// Where a point is seen. `None` if it is behind the eye, or so near that
    /// it is anywhere.
    pub fn seen(&self, p: [f32; 2]) -> Option<[f32; 2]> {
        self.parted(p, 1.0)
    }
    /// The point that is seen there.
    pub fn back(&self, p: [f32; 2]) -> Option<[f32; 2]> {
        self.parted(p, -1.0)
    }
    fn parted(&self, p: [f32; 2], way: f32) -> Option<[f32; 2]> {
        let d = [p[0] - self.at[0], p[1] - self.at[1]];
        let far = 1.0 + way * (self.by[0] * d[0] + self.by[1] * d[1]);
        (far > 0.02).then(|| [self.at[0] + d[0] / far, self.at[1] + d[1] / far])
    }
    /// The same in pixels, so many to one of CSS.
    pub fn times(&self, scale: [f32; 2]) -> Lean {
        Lean {
            at: std::array::from_fn(|i| self.at[i] * scale[i]),
            by: std::array::from_fn(|i| self.by[i] / scale[i]),
        }
    }
}

/// Changes of colors that go beyond the simple amounts of a filter, one after
/// another.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tint {
    pub steps: Vec<TintStep>,
    /// Worked out in amounts of light, as filters of drawings are unless they
    /// say otherwise, and not in the numbers that colors are written with.
    pub linear: bool,
}
#[derive(Clone, Debug, PartialEq)]
pub enum TintStep {
    /// Four rows of five: how much of red, green, blue, alpha and one goes
    /// into each of the first four.
    Mix([f32; 20]),
    /// What each of the four becomes at even steps from none to all, with
    /// straight lines between. One without steps stays as it is.
    Curves([Vec<f32>; 4]),
}
impl Tint {
    /// A color from 0 to 1, not multiplied with its alpha.
    pub fn of(&self, mut c: [f32; 4]) -> [f32; 4] {
        if self.linear {
            for x in &mut c[..3] {
                *x = match *x {
                    x if x <= 0.04045 => x / 12.92,
                    x => ((x + 0.055) / 1.055).powf(2.4),
                };
            }
        }
        for step in &self.steps {
            c = match step {
                TintStep::Mix(m) => std::array::from_fn(|i| {
                    let row = &m[i * 5..i * 5 + 5];
                    let sum: f32 = row.iter().zip(c).map(|(m, c)| m * c).sum();
                    (sum + row[4]).clamp(0.0, 1.0)
                }),
                TintStep::Curves(all) => std::array::from_fn(|i| {
                    let steps = &all[i];
                    let Some(last) = steps.len().checked_sub(1) else {
                        return c[i];
                    };
                    let at = c[i] * last as f32;
                    let from = (at as usize).min(last);
                    let to = (from + 1).min(last);
                    let x = steps[from] + (steps[to] - steps[from]) * (at - from as f32);
                    x.clamp(0.0, 1.0)
                }),
            };
        }
        if self.linear {
            for x in &mut c[..3] {
                *x = match *x {
                    x if x <= 0.003_130_8 => x * 12.92,
                    x => 1.055 * x.powf(1.0 / 2.4) - 0.055,
                };
            }
        }
        c
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DropShadow {
    pub offset: [f32; 2],
    /// The width of the bell curve that softens it.
    pub sigma: f32,
    pub color: Color,
}

/// What stays on the screen while the box it is in goes by, such as a bar at
/// the top. In the scene it is at its place in the page, and it is up to
/// whoever paints a screen whether it goes along.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Stick {
    /// It goes down as soon as a screen begins below this.
    pub top: Option<f32>,
    /// It goes up as long as a screen ends above this.
    pub bottom: Option<f32>,
    /// How far it may go up, which is below 0, and down.
    pub least: f32,
    pub most: f32,
}
impl Stick {
    /// How far down from its place it is on a screen.
    pub fn moved(&self, top: f32, bottom: f32) -> f32 {
        let down = self.top.map_or(0.0, |t| top - t).min(self.most);
        if down > 0.0 {
            return down;
        }
        let up = self.bottom.map_or(0.0, |b| bottom - b);
        up.max(self.least).min(0.0)
    }
}

/// A place on the page that does something when it is tapped.
#[derive(Clone, Debug, PartialEq)]
pub struct Target {
    pub rect: Rect,
    /// The number of the element in the live page.
    pub node: u32,
    pub kind: TargetKind,
    /// Stays where it is on the screen when the page moves on.
    pub fixed: bool,
    /// Where the part of the page that it is in goes on a screen that shows
    /// such parts at the place they stick to.
    pub stick: Option<Stick>,
}
/// A place where something lies over the page and takes every tap, whether it
/// does anything with it or not.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cover {
    pub rect: Rect,
    /// As in [`Target`].
    pub fixed: bool,
    /// How many of the targets lie beneath it, from the first one on.
    pub over: u32,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TargetKind {
    Link,
    Press,
    /// Text is typed into it.
    Entry,
    Choice,
}

/// A picture of the scene whose pixels are only there while it is on the
/// screen. Without them nothing is painted for it.
#[derive(Clone, Debug, PartialEq)]
pub struct Source {
    /// Which of the items it is, or which of those that stay in place.
    pub item: usize,
    pub fixed: bool,
    pub address: Rc<str>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Scene {
    pub size: [f32; 2],
    /// What the page is painted on.
    pub ground: Color,
    pub items: Vec<Item>,
    /// Painted over the page at the same place of every screen: bars that
    /// stay at the top. Measured from the corner of the screen.
    pub fixed: Vec<Item>,
    /// Where these belong among the others: before how many of `items` comes
    /// what of them ends at which number. Those after the last one are over
    /// everything.
    pub between: Vec<(u32, u32)>,
    pub targets: Vec<Target>,
    pub covers: Vec<Cover>,
    /// Upper and lower edges of lines of text and pictures, which the end of
    /// a screen should not go through.
    pub whole: Vec<[f32; 2]>,
    pub pictures: Vec<Source>,
}
