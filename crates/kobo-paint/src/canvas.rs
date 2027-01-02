//! A picture that a script draws on, one shape after another.
//!
//! Each shape is painted as it comes and nothing else is kept of it, so that a
//! page that draws for ever takes no more room than one that draws once. Where
//! there are processors to spare, another thread paints, see [`aside`].

use crate::raster::soft_reach;
use crate::scene::{Color, DropShadow, Image};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
pub use tiny_skia::{BlendMode, FillRule, LineCap, LineJoin, Path, PathBuilder, Stroke, Transform};
use tiny_skia::{
    FilterQuality, GradientStop, LinearGradient, Mask, Paint, PathSegment, PathStroker, Pattern,
    Pixmap, PixmapMut, PixmapPaint, Point, PremultipliedColorU8, RadialGradient, Shader,
    SpreadMode, StrokeDash,
};

#[cfg(feature = "aside")]
mod aside;
pub mod filter;
mod outline;
#[cfg(feature = "aside")]
use aside::Board;
/// The pixels of a canvas.
#[cfg(not(feature = "aside"))]
struct Board(Pixmap);
#[cfg(not(feature = "aside"))]
impl Board {
    fn new(map: Pixmap) -> Board {
        Board(map)
    }
    fn map(&mut self) -> &mut Pixmap {
        &mut self.0
    }
    fn take(self) -> Pixmap {
        self.0
    }
    fn size(&self) -> [u32; 2] {
        [self.0.width(), self.0.height()]
    }
    fn clear(&mut self) {
        self.0.data_mut().fill(0);
    }
    fn draw(&mut self, shape: Shape) {
        shape.paint(&mut self.0);
    }
}

/// A canvas with more pixels than this is kept smaller than the page thinks
/// it is: these are all that most readers have on their screen.
const READER: f32 = (1072 * 1448) as f32;
const MOST: f32 = if cfg!(feature = "large") {
    (8192 * 4096) as f32
} else {
    READER
};
/// For the shapes that things are cut to, of one canvas.
const CUTS: usize = if cfg!(feature = "large") {
    256 << 20
} else {
    6 << 20
};
/// What is further away than this is moved here, where the numbers of the
/// painter still tell one pixel from the next.
const FAR: f32 = 1e6;
/// A line has no more dashes than this, or it has none.
const DASHES: f32 = 20_000.0;
/// A shadow from further away than this is left out.
const REACH: i32 = 400;

pub struct Canvas {
    size: [u32; 2],
    /// Pixels to one of the page's.
    shrink: f32,
    map: Board,
    /// As it was last shown.
    shown: Option<Image>,
    /// Bytes left for what shapes are cut to.
    cuts: Arc<AtomicUsize>,
    /// Nothing shines through it: where nothing is, it is black.
    opaque: bool,
}

/// What shapes are cut to.
pub struct Cut {
    /// `None` when there was no room for it: then nothing is painted.
    mask: Option<Mask>,
    left: Arc<AtomicUsize>,
}
impl Drop for Cut {
    fn drop(&mut self) {
        let bytes = self.mask.as_ref().map_or(0, |m| m.data().len());
        self.left.fetch_add(bytes, Ordering::Relaxed);
    }
}

/// A picture to draw with.
pub struct Stamp {
    map: Pixmap,
    /// How large whoever draws takes it to be.
    size: [f32; 2],
}
impl Stamp {
    /// `None` for one without pixels.
    pub fn new(image: &Image, size: [f32; 2]) -> Option<Stamp> {
        let mut map = Pixmap::new(image.size[0], image.size[1])?;
        put(&mut map, image);
        Some(Stamp { map, size })
    }
    pub fn size(&self) -> [f32; 2] {
        self.size
    }
    /// Its points, whose colors are multiplied with how much is seen of them.
    pub fn pixels(&self) -> ([u32; 2], &[u8]) {
        ([self.map.width(), self.map.height()], self.map.data())
    }
    pub fn bytes(&self) -> usize {
        self.map.data().len()
    }
    /// The same drawn as large as this.
    pub fn resized(self, size: [f32; 2]) -> Stamp {
        Stamp { size, ..self }
    }
    /// The same with other colors, which are numbers of another space then.
    pub fn turned(&self, turn: impl FnOnce(&mut [u8])) -> Option<Stamp> {
        let mut rgba = plain_all(&self.map);
        turn(&mut rgba);
        let size = [self.map.width(), self.map.height()];
        let rgba = rgba.into();
        Stamp::new(&Image { size, rgba }, self.size)
    }
}
fn put(map: &mut Pixmap, image: &Image) {
    for (to, from) in map.pixels_mut().iter_mut().zip(image.colors()) {
        *to = tiny_skia::ColorU8::from_rgba(from[0], from[1], from[2], from[3]).premultiply();
    }
}

#[derive(Clone, Copy, Debug)]
pub enum Way {
    /// From one point to another.
    Linear([f32; 4]),
    /// From one circle to another, each by its middle and its radius.
    Radial([f32; 6]),
    /// Around a point, beginning at an angle that is counted from the right.
    Conic([f32; 3]),
}
#[derive(Clone)]
pub struct Gradient {
    pub way: Way,
    /// Places from 0 to 1, in this order.
    pub stops: Vec<(f32, Color)>,
}
#[derive(Clone)]
pub enum Ink {
    Color(Color),
    Gradient(Gradient),
    /// A picture again and again, in both directions or in one of them.
    Pattern(Arc<Stamp>, [bool; 2], Transform),
}
#[derive(Clone)]
pub struct Look {
    pub ink: Ink,
    pub alpha: f32,
    /// From the coordinates that are drawn in to those of the canvas.
    pub place: Transform,
    pub blend: BlendMode,
    pub cut: Option<Arc<Cut>>,
    /// Its lengths are those of the canvas, whatever the place is.
    pub shadow: Option<DropShadow>,
    /// Whether pictures that are drawn larger get soft edges.
    pub smooth: bool,
    /// What is done to the shape before it casts a shadow, if anything is.
    pub filter: Option<Arc<[filter::Step]>>,
}
/// How a line is drawn along a path.
#[derive(Clone, Default)]
pub struct Line {
    /// All but the dashes.
    pub stroke: Stroke,
    /// How long each dash and each gap is, an even number of them.
    pub dashes: Vec<f32>,
    pub offset: f32,
}
#[derive(Clone)]
pub enum What {
    /// Paths are where they are on the canvas.
    Fill(Path, FillRule),
    Stroke(Path, Line),
    /// This part of a picture into that rectangle: left, top, width, height.
    Stamp(Arc<Stamp>, [f32; 4], [f32; 4]),
}
/// One thing to paint, with all that is needed for it.
struct Shape {
    what: What,
    look: Look,
    /// Pixels of the canvas to one of the page's.
    shrink: f32,
    /// Whether it is one that nothing shines through.
    opaque: bool,
}

fn quality(smooth: bool) -> FilterQuality {
    match smooth {
        true => FilterQuality::Bilinear,
        false => FilterQuality::Nearest,
    }
}
/// What came out as no number at all was made of numbers too large to count.
fn near(x: f32) -> f32 {
    match x.is_nan() {
        true => FAR,
        false => x.clamp(-FAR, FAR),
    }
}
/// A point through a transformation, not further away than can be painted.
pub fn at(t: &Transform, [x, y]: [f32; 2]) -> [f32; 2] {
    [
        near(t.sx * x + t.kx * y + t.tx),
        near(t.ky * x + t.sy * y + t.ty),
    ]
}
fn is_flat(t: &Transform) -> bool {
    let all = [t.sx, t.kx, t.ky, t.sy, t.tx, t.ty];
    !all.iter().all(|n| n.is_finite()) || t.invert().is_none()
}
/// The outline of a rectangle by its corner and its size.
pub fn rect(t: &Transform, [x, y, w, h]: [f32; 4]) -> Option<Path> {
    let mut b = PathBuilder::new();
    let p = [[x, y], [x + w, y], [x + w, y + h], [x, y + h]].map(|p| at(t, p));
    b.move_to(p[0][0], p[0][1]);
    p[1..].iter().for_each(|p| b.line_to(p[0], p[1]));
    b.close();
    b.finish()
}

/// The bytes of a picture with as many pixels as a canvas has at most.
pub const MOST_BYTES: usize = MOST as usize * 4;

impl Canvas {
    /// A clear one. `None` for a size that nothing can be drawn on.
    pub fn new(size: [u32; 2]) -> Option<Canvas> {
        Canvas::within(size, usize::MAX)
    }
    /// The same with no more than so many bytes. It is kept smaller than the
    /// page thinks it is for that, and `None` if hardly anything would be left.
    pub fn within(size: [u32; 2], bytes: usize) -> Option<Canvas> {
        let all = size[0] as f32 * size[1] as f32;
        let room = (bytes / 4) as f32;
        // Even on a computer, a page can have a reader's drawing budget.
        // If the larger backing store would be refused, try the reader size
        // before giving up. Leave room for the page's other canvases.
        let limit = if room < MOST.min(all) / 4.0 {
            READER
        } else {
            MOST
        };
        let most = limit.min(room);
        if most < limit.min(all) / 4.0 {
            return None;
        }
        let shrink = (most / all.max(1.0)).sqrt().min(1.0);
        let own = size.map(|x| match shrink < 1.0 {
            true => (x as f32 * shrink).round().max(1.0) as u32,
            false => x,
        });
        // One that is very long and very thin.
        if size.contains(&0) || own[0] as f32 * own[1] as f32 > most * 1.1 {
            return None;
        }
        Some(Canvas {
            size,
            shrink,
            map: Board::new(Pixmap::new(own[0], own[1])?),
            shown: None,
            cuts: Arc::new(AtomicUsize::new(CUTS)),
            opaque: false,
        })
    }
    /// One with this picture on it, which has four bytes for each point.
    pub fn of(image: &Image) -> Option<Canvas> {
        let [w, h] = image.size;
        let mut c = Canvas::new(image.size)?;
        c.write([0, 0], w, &image.rgba, [0, 0, w, h]);
        Some(c)
    }
    /// Nothing shines through it from now on, and it is black to begin with.
    pub fn opaque(mut self) -> Canvas {
        self.opaque = true;
        self.clear();
        self
    }
    /// The most pixels that are kept of a picture of this size.
    pub fn most(size: [u32; 2]) -> [u32; 2] {
        let all = size[0] as f32 * size[1] as f32;
        let shrink = (MOST / all.max(1.0)).sqrt().min(1.0);
        size.map(|x| (x as f32 * shrink).ceil().max(1.0) as u32)
    }
    pub fn size(&self) -> [u32; 2] {
        self.size
    }
    pub fn bytes(&self) -> usize {
        let shown = self.shown.as_ref().map_or(0, |s| s.rgba.len());
        self.drawn() + shown
    }
    /// The same without what is shown of it.
    pub fn drawn(&self) -> usize {
        let [w, h] = self.map.size();
        w as usize * h as usize * 4
    }
    /// From the page's pixels to its own.
    pub fn base(&self) -> Transform {
        Transform::from_scale(self.shrink, self.shrink)
    }
    pub fn clear(&mut self) {
        self.shown = None;
        self.map.clear();
        if self.opaque {
            self.map.map().fill(tiny_skia::Color::BLACK);
        }
    }

    /// What is in both a path and what things were cut to before.
    pub fn cut(&self, before: Option<&Cut>, path: Option<&Path>, rule: FillRule) -> Cut {
        let [w, h] = self.map.size();
        let left = self.cuts.clone();
        let bytes = w as usize * h as usize;
        let none = Cut {
            mask: None,
            left: left.clone(),
        };
        if left.load(Ordering::Relaxed) < bytes || before.is_some_and(|b| b.mask.is_none()) {
            return none;
        }
        let Some(mut mask) = Mask::new(w, h) else {
            return none;
        };
        if let Some(p) = path.filter(|p| is_near(p, 1e12)) {
            mask.fill_path(p, rule, true, Transform::identity());
        }
        if let Some(b) = before.and_then(|b| b.mask.as_ref()) {
            for (a, b) in mask.data_mut().iter_mut().zip(b.data()) {
                *a = ((u32::from(*a) * u32::from(*b) + 127) / 255) as u8;
            }
        }
        left.fetch_sub(bytes, Ordering::Relaxed);
        Cut {
            mask: Some(mask),
            left,
        }
    }

    pub fn draw(&mut self, what: What, look: Look) {
        if matches!(look.cut.as_deref(), Some(Cut { mask: None, .. })) || is_flat(&look.place) {
            return;
        }
        self.shown = None;
        self.map.draw(Shape {
            what,
            look,
            shrink: self.shrink,
            opaque: self.opaque,
        });
    }

    /// Takes away what is in a rectangle.
    pub fn wipe(&mut self, place: &Transform, r: [f32; 4], cut: Option<Arc<Cut>>) {
        // Unclipped integer clears are common during chart interactions.
        // Clearing the board directly also discards queued work when the
        // whole canvas is replaced. Fractional edges still use coverage.
        if cut.is_none()
            && place.kx == 0.0
            && place.ky == 0.0
            && !is_flat(place)
            && r.iter().all(|v| v.is_finite())
        {
            let [x, y, w, h] = r;
            let [x0, y0] = at(place, [x, y]);
            let [x1, y1] = at(place, [x + w, y + h]);
            let [width, height] = self.map.size();
            let clamp =
                |a: f32, b: f32, size: u32| [a.min(b), a.max(b)].map(|n| n.clamp(0.0, size as f32));
            let [left, right] = clamp(x0, x1, width);
            let [top, bottom] = clamp(y0, y1, height);
            if left == right || top == bottom {
                return;
            }
            if [left, top, right, bottom] == [0.0, 0.0, width as f32, height as f32] {
                self.clear();
                return;
            }
            if [left, top, right, bottom].iter().all(|n| n.fract() == 0.0) {
                let stride = width as usize * 4;
                self.shown = None;
                let data = self.map.map().data_mut();
                for y in top as usize..bottom as usize {
                    let start = y * stride;
                    data[start + left as usize * 4..start + right as usize * 4].fill(0);
                }
                return;
            }
        }
        let Some(path) = rect(place, r) else { return };
        let look = Look {
            ink: Ink::Color(Color([0, 0, 0, 255])),
            alpha: 1.0,
            place: *place,
            blend: match self.opaque {
                true => BlendMode::SourceOver,
                false => BlendMode::Clear,
            },
            cut,
            shadow: None,
            smooth: true,
            filter: None,
        };
        self.draw(What::Fill(path, FillRule::Winding), look);
    }

    /// Takes away all there is, but for what things are cut to.
    pub fn wipe_all(&mut self, cut: Option<Arc<Cut>>) {
        let all = [0.0, 0.0, self.size[0] as f32, self.size[1] as f32];
        self.wipe(&self.base(), all, cut);
    }

    /// Its own pixel for one of the page's.
    fn own(&self, x: i64, y: i64) -> Option<usize> {
        let inside = |v: i64, size: u32| (0..i64::from(size)).contains(&v);
        if !inside(x, self.size[0]) || !inside(y, self.size[1]) {
            return None;
        }
        let of = |v: i64, most: u32| {
            let v = match self.shrink < 1.0 {
                true => ((v as f32 + 0.5) * self.shrink) as u32,
                false => v as u32,
            };
            v.min(most - 1) as usize
        };
        let [w, h] = self.map.size();
        Some(of(y, h) * w as usize + of(x, w))
    }
    /// The colors of a rectangle, not premultiplied, into as much room. It may
    /// be as far away as numbers go.
    pub fn read(&mut self, [x, y]: [i64; 2], [w, h]: [u32; 2], to: &mut [u8]) {
        self.map.map();
        let row = w as usize * 4;
        for (n, to) in to.chunks_exact_mut(row.max(4)).take(h as usize).enumerate() {
            for (i, to) in to.chunks_exact_mut(4).enumerate() {
                if let Some(at) = self.own(x.saturating_add(i as i64), y.saturating_add(n as i64)) {
                    to.copy_from_slice(&plain(self.map.map().pixels()[at]));
                }
            }
        }
    }
    /// Puts colors in the place of what is there. `part` is the part of them
    /// that is used: left, top, right and bottom.
    pub fn write(&mut self, [x, y]: [i64; 2], width: u32, rgba: &[u8], part: [u32; 4]) {
        self.shown = None;
        let row = width as usize * 4;
        for n in part[1]..part[3] {
            for i in part[0]..part[2] {
                let from = n as usize * row + i as usize * 4;
                let Some(&[r, g, b, a]) = rgba.get(from..from + 4) else {
                    return;
                };
                if let Some(at) = self.own(x.saturating_add(i.into()), y.saturating_add(n.into())) {
                    let mut c = tiny_skia::ColorU8::from_rgba(r, g, b, a).premultiply();
                    if self.opaque {
                        c = over_black(c);
                    }
                    self.map.map().pixels_mut()[at] = c;
                }
            }
        }
    }
    /// The picture as it is now.
    ///
    /// Nothing but greys if no more can be shown, as this is there beside the
    /// pixels that scripts draw on.
    pub fn shown(&mut self, greys: bool) -> Image {
        let map = self.map.map();
        self.shown
            .get_or_insert_with(|| {
                let all = map.pixels();
                let grey = |p: &PremultipliedColorU8| {
                    let [r, g, b, a] = plain(*p);
                    [crate::raster::grey(r, g, b), a]
                };
                let rgba = if !greys {
                    plain_all(map).into()
                } else if all.iter().all(|p| p.alpha() == 255) {
                    all.iter().map(|p| grey(p)[0]).collect()
                } else {
                    all.iter().flat_map(grey).collect()
                };
                Image {
                    size: [map.width(), map.height()],
                    rgba,
                }
            })
            .clone()
    }
    /// Puts a picture over all of it.
    pub fn put(&mut self, stamp: &Stamp) {
        self.shown = None;
        let map = self.map.map();
        let fits = [map.width(), map.height()] == [stamp.map.width(), stamp.map.height()];
        if fits {
            map.data_mut().copy_from_slice(stamp.map.data());
            return;
        }
        let by = Transform::from_scale(
            map.width() as f32 / stamp.map.width() as f32,
            map.height() as f32 / stamp.map.height() as f32,
        );
        let how = PixmapPaint {
            quality: FilterQuality::Bilinear,
            ..PixmapPaint::default()
        };
        map.draw_pixmap(0, 0, stamp.map.as_ref(), &how, by, None);
    }
    /// The picture as it is now, to draw with.
    pub fn into_stamp(self) -> Stamp {
        Stamp {
            size: self.size.map(|x| x as f32),
            map: self.map.take(),
        }
    }
    pub fn stamp(&mut self) -> Stamp {
        Stamp {
            map: self.map.map().clone(),
            size: self.size.map(|x| x as f32),
        }
    }
    /// A file with the picture.
    pub fn png(&mut self) -> Vec<u8> {
        png(
            self.map.size(),
            self.map.map().pixels().iter().map(|p| plain(*p)),
        )
    }
    /// A file of the kind that a page asks for, and which kind it became. One
    /// that nobody here can write is a PNG, as pages expect. The quality is from
    /// 0 to 1.
    pub fn file(&mut self, kind: &str, quality: Option<f64>) -> (Vec<u8>, &'static str) {
        #[cfg(feature = "files")]
        if let Some(file) = self.other_file(kind, quality) {
            return file;
        }
        let _ = (kind, quality);
        (self.png(), "image/png")
    }
    /// `None` also for one that is larger than such files can be.
    #[cfg(feature = "files")]
    fn other_file(&mut self, kind: &str, quality: Option<f64>) -> Option<(Vec<u8>, &'static str)> {
        let [w, h] = self.map.size();
        let map = self.map.map();
        let mut out = Vec::new();
        if kind.eq_ignore_ascii_case("image/jpeg") {
            let sides = [u16::try_from(w).ok()?, u16::try_from(h).ok()?];
            // Nothing is seen through such a file, and black is behind it.
            let all = map.pixels().iter();
            let rgb: Vec<u8> = all.flat_map(|p| [p.red(), p.green(), p.blue()]).collect();
            let quality = quality.filter(|q| (0.0..=1.0).contains(q)).unwrap_or(0.92);
            let quality = ((quality * 100.0).round() as u8).max(1);
            let mut pen = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality);
            let [w, h] = sides.map(u32::from);
            pen.encode(&rgb, w, h, image::ExtendedColorType::Rgb8)
                .ok()?;
            return Some((out, "image/jpeg"));
        }
        if kind.eq_ignore_ascii_case("image/webp") {
            // Every pixel is kept, whatever quality would have been enough.
            let rgba = plain_all(map);
            let pen = image_webp::WebPEncoder::new(&mut out);
            pen.encode(&rgba, w, h, image_webp::ColorType::Rgba8).ok()?;
            return Some((out, "image/webp"));
        }
        None
    }
}
/// The pixels of a picture as a file.
pub fn file(i: &Image) -> Option<Vec<u8>> {
    i.each()?;
    Some(png(i.size, i.colors()))
}
fn png([w, h]: [u32; 2], mut pixels: impl Iterator<Item = [u8; 4]>) -> Vec<u8> {
    // Before each row stands how it is written, which is as it is.
    let long = w as usize * 4 + 1;
    let mut rows = vec![0; long * h as usize];
    for row in rows.chunks_exact_mut(long) {
        for to in row[1..].chunks_exact_mut(4) {
            to.copy_from_slice(&pixels.next().unwrap_or_default());
        }
    }
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut part = |name: &[u8; 4], data: &[u8]| {
        out.extend((data.len() as u32).to_be_bytes());
        let from = out.len();
        out.extend(name);
        out.extend(data);
        let sum = checksum(&out[from..]);
        out.extend(sum.to_be_bytes());
    };
    // Eight bits for each of four colors, no lines in between.
    let head = [w.to_be_bytes(), h.to_be_bytes(), [8, 6, 0, 0]].concat();
    part(b"IHDR", &[&head[..], &[0]].concat());
    let packed = miniz_oxide::deflate::compress_to_vec_zlib(&rows, 3);
    part(b"IDAT", &packed);
    part(b"IEND", &[]);
    out
}
pub(crate) fn checksum(data: &[u8]) -> u32 {
    let mut c = u32::MAX;
    for b in data {
        c ^= u32::from(*b);
        for _ in 0..8 {
            c = (c >> 1) ^ (0xEDB8_8320 & (c & 1).wrapping_neg());
        }
    }
    !c
}
fn plain(p: PremultipliedColorU8) -> [u8; 4] {
    let c = p.demultiply();
    [c.red(), c.green(), c.blue(), c.alpha()]
}
/// The same for a whole picture. Most pixels are not seen through, and they
/// stay as they are.
fn plain_all(map: &Pixmap) -> Vec<u8> {
    let mut all = map.data().to_vec();
    for (to, from) in all.chunks_exact_mut(4).zip(map.pixels()) {
        if !matches!(to[3], 0 | 255) {
            to.copy_from_slice(&plain(*from));
        }
    }
    all
}
fn tiny(c: Color) -> tiny_skia::Color {
    let [r, g, b, a] = c.0;
    tiny_skia::Color::from_rgba8(r, g, b, a)
}

/// A color as it is seen with black behind it.
fn over_black(c: PremultipliedColorU8) -> PremultipliedColorU8 {
    let all = PremultipliedColorU8::from_rgba(c.red(), c.green(), c.blue(), 255);
    all.unwrap_or(c)
}

impl Shape {
    fn paint(&self, map: &mut Pixmap) {
        self.lay(map);
        // Only these take away from what is there.
        let takes = matches!(
            self.look.blend,
            BlendMode::Source
                | BlendMode::SourceIn
                | BlendMode::SourceOut
                | BlendMode::DestinationIn
                | BlendMode::DestinationOut
                | BlendMode::DestinationAtop
                | BlendMode::Xor
        );
        if self.opaque && takes {
            for p in map.pixels_mut() {
                *p = over_black(*p);
            }
        }
    }
    fn lay(&self, map: &mut Pixmap) {
        let Shape { what, look, .. } = self;
        let cut = match look.cut.as_deref() {
            Some(Cut { mask: None, .. }) => return,
            Some(c) => c.mask.as_ref(),
            None => None,
        };
        if is_flat(&look.place) {
            return;
        }
        // These change also what is beside the shape.
        let wide = matches!(
            look.blend,
            BlendMode::Source
                | BlendMode::SourceIn
                | BlendMode::SourceOut
                | BlendMode::DestinationIn
                | BlendMode::DestinationAtop
        );
        // The shape itself is put in the place of its shadow.
        let replaces = look.blend == BlendMode::Source;
        let seen = |s: &DropShadow| {
            s.color.0[3] > 0 && (s.sigma > 0.0 || s.offset != [0.0; 2]) && !replaces
        };
        let shadow = look.shadow.filter(seen);
        let filter = look.filter.as_deref().filter(|f| !f.is_empty());
        if !wide && shadow.is_none() && filter.is_none() {
            return paint(&mut map.as_mut(), [0; 2], what, look, look.blend, cut);
        }
        let mut area = [0, 0, map.width() as i32, map.height() as i32];
        let shadow = shadow.map(|s| {
            let sigma = (s.sigma * self.shrink).clamp(0.0, 200.0);
            let by = s.offset.map(|x| near(x * self.shrink).round() as i32);
            (sigma, by, s.color)
        });
        if shadow.is_some() || filter.is_some() {
            let (sigma, by) = match &shadow {
                Some((sigma, by, _)) => (Some(*sigma), *by),
                None => (None, [0; 2]),
            };
            let far = sigma.map_or(0, |s| soft_reach(s) + 1);
            let far = far
                + filter
                    .map_or(0, |f| filter::reach(f, self.shrink))
                    .min(REACH);
            let bounds = match wide {
                true => area,
                false => bounds(what, look),
            };
            for i in 0..2 {
                let far = (far + by[i].abs()).min(REACH);
                area[i] = (area[i] - far).max(bounds[i].saturating_sub(far));
                area[i + 2] = (area[i + 2] + far).min(bounds[i + 2].saturating_add(far));
            }
        }
        let [left, top, right, bottom] = area;
        if left >= right || top >= bottom {
            return;
        }
        let Some(mut layer) = Pixmap::new((right - left) as u32, (bottom - top) as u32) else {
            return;
        };
        let own = BlendMode::SourceOver;
        match filter {
            None => paint(&mut layer.as_mut(), [left, top], what, look, own, None),
            Some(steps) => {
                // How much shines through counts only for what comes out.
                let whole = Look {
                    alpha: 1.0,
                    ..look.clone()
                };
                paint(&mut layer.as_mut(), [left, top], what, &whole, own, None);
                filter::run(&mut layer, steps, self.shrink);
                filter::fade(&mut layer, look.alpha);
            }
        }
        let with = PixmapPaint {
            blend_mode: look.blend,
            ..PixmapPaint::default()
        };
        let as_is = Transform::identity();
        if let Some((sigma, by, color)) = shadow {
            let mut under = filter::cast(&layer, sigma, color);
            let mut at = [left + by[0], top + by[1]];
            if wide {
                // It counts for all of the canvas, wherever it lies.
                let Some(mut all) = Pixmap::new(map.width(), map.height()) else {
                    return;
                };
                let over = PixmapPaint::default();
                all.draw_pixmap(at[0], at[1], under.as_ref(), &over, as_is, None);
                (under, at) = (all, [0; 2]);
            }
            map.draw_pixmap(at[0], at[1], under.as_ref(), &with, as_is, cut);
        }
        map.draw_pixmap(left, top, layer.as_ref(), &with, as_is, cut);
    }
}

/// Where a shape is on the canvas: left, top, right and bottom.
fn bounds(what: &What, look: &Look) -> [i32; 4] {
    let (p, more) = match what {
        What::Fill(p, _) => (p.bounds(), 0.0),
        What::Stroke(p, s) => {
            let t = &look.place;
            let scale = t.sx.hypot(t.ky).max(t.kx.hypot(t.sy));
            (
                p.bounds(),
                s.stroke.width * scale * s.stroke.miter_limit.max(1.5),
            )
        }
        What::Stamp(_, _, to) => match rect(&look.place, *to) {
            Some(p) => (p.bounds(), 0.0),
            None => return [0; 4],
        },
    };
    let (less, more) = (
        |x: f32| near(x - more).floor() as i32,
        |x: f32| near(x + more).ceil() as i32,
    );
    [
        less(p.left()),
        less(p.top()),
        more(p.right()),
        more(p.bottom()),
    ]
}

/// Paints one shape. `corner` is where the pixels begin on the canvas.
fn paint(
    on: &mut PixmapMut,
    corner: [i32; 2],
    what: &What,
    look: &Look,
    blend: BlendMode,
    cut: Option<&Mask>,
) {
    let there = Transform::from_translate(-corner[0] as f32, -corner[1] as f32);
    let place = look.place.post_concat(there);
    let size = [on.width(), on.height()];
    if let What::Stamp(stamp, from, to) = what {
        let Some(shape) = rect(&place, *to) else {
            return;
        };
        let by = [to[2] / from[2], to[3] / from[3]];
        if !by.iter().all(|b| b.is_finite() && *b != 0.0) {
            return;
        }
        // One that is made much smaller is made so by whole steps before, or
        // most of its pixels would have no part in it.
        let across = by[0].abs() * place.sx.hypot(place.ky);
        let down = by[1].abs() * place.kx.hypot(place.sy);
        let own = [
            stamp.map.width() as f32 / stamp.size[0],
            stamp.map.height() as f32 / stamp.size[1],
        ];
        let steps = [own[0] / across, own[1] / down].map(|s| s.clamp(1.0, 4096.0) as u32);
        let small = (look.smooth && steps != [1, 1])
            .then(|| smaller(&stamp.map, steps))
            .flatten();
        let map = small.as_ref().unwrap_or(&stamp.map);
        let to_size = [
            stamp.size[0] / map.width() as f32,
            stamp.size[1] / map.height() as f32,
        ];
        // Where the middle of a pixel is just between two of the picture, the
        // one before is taken when nothing is made soft.
        let hair = if look.smooth { 0.0 } else { 1.0 / 1024.0 };
        let t = Transform::from_scale(to_size[0], to_size[1])
            .post_translate(-from[0], -from[1])
            .post_scale(by[0], by[1])
            .post_translate(to[0], to[1])
            .post_concat(place)
            .post_translate(hair, hair);
        if is_flat(&t) {
            return;
        }
        let paint = Paint {
            shader: Pattern::new(
                map.as_ref(),
                SpreadMode::Pad,
                quality(look.smooth),
                look.alpha,
                t,
            ),
            blend_mode: blend,
            ..Paint::default()
        };
        fill(on, &shape, FillRule::Winding, &paint, None, cut);
        return;
    }
    // Lives as long as what is painted with it.
    let mut worked = None;
    let mut limits = None;
    let shader = match &look.ink {
        Ink::Color(c) => {
            let mut s = Shader::SolidColor(tiny(*c));
            s.apply_opacity(look.alpha);
            s
        }
        Ink::Gradient(g) => {
            let Some(s) = gradient(g, &place, size, look.alpha, &mut worked) else {
                return;
            };
            s
        }
        Ink::Pattern(stamp, repeats, own) => {
            let t = own.post_concat(place);
            if is_flat(&t) {
                return;
            }
            if *repeats != [true; 2] {
                limits = Some(once(stamp, *repeats, &t, size, cut));
            }
            let to_size = [
                stamp.size[0] / stamp.map.width() as f32,
                stamp.size[1] / stamp.map.height() as f32,
            ];
            Pattern::new(
                stamp.map.as_ref(),
                SpreadMode::Repeat,
                quality(look.smooth),
                look.alpha,
                t.pre_scale(to_size[0], to_size[1]),
            )
        }
    };
    let cut = match &limits {
        Some(None) => return,
        Some(Some(m)) => Some(m),
        None => cut,
    };
    let paint = Paint {
        shader,
        blend_mode: blend,
        ..Paint::default()
    };
    // Most of what is drawn is of one color and laid over what is there.
    let flat = match (&look.ink, blend) {
        (Ink::Color(c), BlendMode::SourceOver) => {
            let mut c = tiny(*c);
            c.apply_opacity(look.alpha);
            Some(c.to_color_u8().premultiply())
        }
        _ => None,
    };
    let moved = |p: &Path| match corner {
        [0, 0] => Some(p.clone()),
        _ => p.clone().transform(there),
    };
    match what {
        What::Fill(p, rule) => {
            if let Some(p) = moved(p) {
                fill(on, &p, *rule, &paint, flat, cut);
            }
        }
        What::Stroke(p, s) => {
            // The line is as wide as it is where it was drawn, and may be wider
            // one way than the other.
            let Some(p) = outline::pruned(p) else { return };
            let (Some(p), Some(back)) = (moved(&p), place.invert()) else {
                return;
            };
            if let (Ink::Color(c), BlendMode::SourceOver, Some(scale)) =
                (&look.ink, blend, even(&place))
            {
                let mut c = tiny(*c);
                c.apply_opacity(look.alpha);
                let wide = s.stroke.width * scale;
                if crate::lines::draw(on, &p, s, wide, c.to_color_u8(), cut) {
                    return;
                }
            }
            let Some(p) = p.transform(back) else { return };
            along(on, &p, &dashed(&p, s), &place, back, paint, flat, cut);
        }
        What::Stamp(..) => {}
    }
}
/// Whether all of a path is where the painter can still count.
fn is_near(p: &Path, most: f32) -> bool {
    let near = |x: f32| x.abs() <= most;
    p.points().iter().all(|p| near(p.x) && near(p.y))
}
/// By how much lengths grow, if they do so alike in all directions.
fn even(t: &Transform) -> Option<f32> {
    let [a, b] = [t.sx.hypot(t.ky), t.kx.hypot(t.sy)];
    let straight = (t.sx * t.kx + t.ky * t.sy).abs() <= a * b * 1e-3;
    (straight && (a - b).abs() <= a * 1e-3).then_some(a)
}
/// Paints a line along a path that is in the coordinates it was drawn in, which
/// `place` takes to the canvas and `back` takes there.
fn along(
    on: &mut PixmapMut,
    p: &Path,
    s: &Stroke,
    place: &Transform,
    back: Transform,
    mut paint: Paint,
    flat: Option<PremultipliedColorU8>,
    cut: Option<&Mask>,
) {
    let scale = place.sx.hypot(place.ky).max(place.kx.hypot(place.sy));
    let wide = s.width * scale;
    if !is_near(p, 1e12) || !wide.is_finite() || wide > FAR {
        return;
    }
    let mut s = s.clone();
    s.miter_limit = s.miter_limit.clamp(1.0, 1000.0);
    if wide < 1.0 {
        // The painter draws fine lines in a way of its own.
        paint.shader.transform(back);
        return on.stroke_path(p, &paint, &s, *place, cut);
    }
    if let Some(o) = edges(p, &s, place) {
        if flat.is_some_and(|c| crate::dabs::fill(on, &o, FillRule::Winding, c, cut)) {
            return;
        }
        on.fill_path(&o, &paint, FillRule::Winding, Transform::identity(), cut);
    }
}
/// The edges of a line, where they are on the canvas.
fn edges(p: &Path, s: &Stroke, place: &Transform) -> Option<Path> {
    // Made here and not by the painter, which would not look at what came of
    // it: far out, some of its points may be no numbers any more.
    let detail = PathStroker::compute_resolution_scale(place);
    let dashed = match &s.dash {
        Some(d) => Some(p.dash(d, detail)?),
        None => None,
    };
    let outline = dashed.as_ref().unwrap_or(p).stroke(s, detail)?;
    let outline = outline.transform(*place)?;
    is_near(&outline, FAR * 1e3).then_some(outline)
}
/// A line with its dashes, unless there would be more than anyone can see.
fn dashed(p: &Path, l: &Line) -> Stroke {
    let mut s = l.stroke.clone();
    let once: f32 = l.dashes.iter().sum();
    let long = p.points().windows(2).map(|w| (w[1] - w[0]).length());
    if once > 0.0 && long.sum::<f32>() / once * l.dashes.len() as f32 <= DASHES {
        s.dash = StrokeDash::new(l.dashes.clone(), l.offset.rem_euclid(once));
    }
    s
}
/// `flat` is the color if it is one, and laid over what is there.
fn fill(
    on: &mut PixmapMut,
    p: &Path,
    rule: FillRule,
    paint: &Paint,
    flat: Option<PremultipliedColorU8>,
    cut: Option<&Mask>,
) {
    // A path that was finished may still begin with what is no number, which
    // the painter would end the program over.
    if !is_near(p, 1e12) {
        return;
    }
    // Rectangles are most of what charts are made of. The painter has a faster
    // way for them, which counts wrong where they begin or end within a pixel.
    let r = p.bounds();
    let is_even = [r.left(), r.top(), r.right(), r.bottom()].map(|x| x.fract() == 0.0);
    let square = p.len() == 5
        && is_even == [true; 4]
        && p.points().iter().all(|p| {
            (p.x == r.left() || p.x == r.right()) && (p.y == r.top() || p.y == r.bottom())
        })
        && p.points()
            .windows(2)
            .all(|w| (w[0].x == w[1].x) != (w[0].y == w[1].y));
    let clears = paint.blend_mode == BlendMode::Clear;
    if square && cut.is_none() && (clears || flat.is_some()) {
        crate::dabs::fill_whole(on, r, flat);
    } else if !square && flat.is_some_and(|c| crate::dabs::fill(on, p, rule, c, cut)) {
        // It was small.
    } else if square {
        on.fill_rect(r, paint, Transform::identity(), cut);
    } else {
        on.fill_path(p, paint, rule, Transform::identity(), cut);
    }
}
/// Each pixel the middle of so many.
fn smaller(m: &Pixmap, by: [u32; 2]) -> Option<Pixmap> {
    let (w, h) = (m.width(), m.height());
    let mut out = Pixmap::new(w.div_ceil(by[0]), h.div_ceil(by[1]))?;
    let (from, wide) = (m.pixels(), out.width());
    for (i, to) in out.pixels_mut().iter_mut().enumerate() {
        let (x, y) = (i as u32 % wide * by[0], i as u32 / wide * by[1]);
        let (right, bottom) = ((x + by[0]).min(w), (y + by[1]).min(h));
        let mut sum = [0u32; 4];
        for y in y..bottom {
            let row = (y * w) as usize;
            for p in &from[row + x as usize..row + right as usize] {
                let p = [p.red(), p.green(), p.blue(), p.alpha()];
                sum.iter_mut().zip(p).for_each(|(s, p)| *s += u32::from(p));
            }
        }
        let all = (right - x) * (bottom - y);
        let [r, g, b, a] = sum.map(|s| ((s + all / 2) / all) as u8);
        *to = PremultipliedColorU8::from_rgba(r, g, b, a).unwrap_or(*to);
    }
    Some(out)
}
/// Where a pattern is that is not repeated in both directions.
fn once(
    stamp: &Stamp,
    repeats: [bool; 2],
    t: &Transform,
    size: [u32; 2],
    cut: Option<&Mask>,
) -> Option<Mask> {
    let long = |i: usize| match repeats[i] {
        true => [-1e5, 2e5],
        false => [0.0, stamp.size[i]],
    };
    let ([x, w], [y, h]) = (long(0), long(1));
    let path = rect(t, [x, y, w, h])?;
    let mut mask = Mask::new(size[0], size[1])?;
    mask.fill_path(&path, FillRule::Winding, true, Transform::identity());
    if let Some(c) = cut {
        for (a, b) in mask.data_mut().iter_mut().zip(c.data()) {
            *a = ((u32::from(*a) * u32::from(*b) + 127) / 255) as u8;
        }
    }
    Some(mask)
}

fn gradient<'a>(
    g: &Gradient,
    place: &Transform,
    size: [u32; 2],
    alpha: f32,
    worked: &'a mut Option<Pixmap>,
) -> Option<Shader<'a>> {
    if g.stops.is_empty() {
        return None;
    }
    let stops = |first: f32, last: f32| -> Vec<GradientStop> {
        let at = |s: f32| first + (last - first) * s;
        g.stops
            .iter()
            .map(|(s, c)| GradientStop::new(at(*s), tiny(*c)))
            .collect()
    };
    let point = |x: f32, y: f32| Point::from_xy(near(x), near(y));
    let made = match g.way {
        // Nothing is painted between two points that are the same.
        Way::Linear([x, y, a, b]) if x == a && y == b => return None,
        Way::Linear([x, y, a, b]) => LinearGradient::new(
            point(x, y),
            point(a, b),
            stops(0.0, 1.0),
            SpreadMode::Pad,
            *place,
        ),
        Way::Radial([x, y, r, a, b, s]) if x == a && y == b && r == s => return None,
        Way::Radial([x, y, r, a, b, s]) if x == a && y == b && s > r => RadialGradient::new(
            point(x, y),
            point(x, y),
            near(s),
            stops(r / s, 1.0),
            SpreadMode::Pad,
            *place,
        ),
        _ => {
            let mut map = Pixmap::new(size[0], size[1])?;
            work_out(g, &place.invert()?, &mut map);
            let whole = Pattern::new(
                worked.insert(map).as_ref(),
                SpreadMode::Pad,
                FilterQuality::Nearest,
                1.0,
                Transform::identity(),
            );
            Some(whole)
        }
    };
    made.map(|mut s| {
        s.apply_opacity(alpha);
        s
    })
}
/// The gradients the painter does not know, pixel by pixel.
fn work_out(g: &Gradient, back: &Transform, map: &mut Pixmap) {
    let wide = map.width() as usize;
    for (i, p) in map.pixels_mut().iter_mut().enumerate() {
        let (x, y) = ((i % wide) as f32 + 0.5, (i / wide) as f32 + 0.5);
        let x0 = back.sx * x + back.kx * y + back.tx;
        let y0 = back.ky * x + back.sy * y + back.ty;
        let along = match g.way {
            Way::Conic([a, b, angle]) => {
                let turn = (y0 - b).atan2(x0 - a) - angle;
                Some(turn.rem_euclid(std::f32::consts::TAU) / std::f32::consts::TAU)
            }
            Way::Radial(c) => circle(c, [x0, y0]),
            Way::Linear(_) => None,
        };
        let Some(t) = along.filter(|t| t.is_finite()) else {
            continue;
        };
        *p = color_at(&g.stops, t).premultiply();
    }
}
/// On which circle between the two a point is: the last one, if it is on more.
fn circle([x, y, r, a, b, s]: [f32; 6], p: [f32; 2]) -> Option<f32> {
    let [dx, dy, dr] = [a - x, b - y, s - r];
    let [px, py] = [p[0] - x, p[1] - y];
    let k = dx * dx + dy * dy - dr * dr;
    let half = px * dx + py * dy + r * dr;
    let c = px * px + py * py - r * r;
    let good = |t: &f32| r + t * dr >= 0.0;
    if k.abs() < 1e-6 {
        return Some(c / (2.0 * half)).filter(good);
    }
    let root = (half * half - k * c).sqrt();
    let two = [(half + root) / k, (half - root) / k];
    let (first, second) = (two[0].max(two[1]), two[0].min(two[1]));
    // None of them is a number where the root is not.
    [first, second].into_iter().find(good)
}
fn color_at(stops: &[(f32, Color)], t: f32) -> tiny_skia::ColorU8 {
    let n = stops.partition_point(|s| s.0 <= t);
    let last = stops.len() - 1;
    let [r, g, b, a] = if n == 0 {
        stops[0].1 .0
    } else if n > last {
        stops[last].1 .0
    } else {
        let ((from, c), (to, d)) = (stops[n - 1], stops[n]);
        let part = (t - from) / (to - from);
        std::array::from_fn(|i| {
            let (c, d) = (f32::from(c.0[i]), f32::from(d.0[i]));
            (c + (d - c) * part + 0.5) as u8
        })
    };
    tiny_skia::ColorU8::from_rgba(r, g, b, a)
}

/// The edges of a line along a path, in short straight lines.
pub fn edges_of_line(path: &Path, stroke: &Stroke) -> Option<Vec<Vec<[f32; 2]>>> {
    if !is_near(path, 1e12) || !stroke.width.is_finite() || stroke.width > FAR {
        return None;
    }
    let mut stroke = stroke.clone();
    stroke.miter_limit = stroke.miter_limit.clamp(1.0, 1000.0);
    let edges = edges(path, &stroke, &Transform::identity())?;
    let mut all: Vec<Vec<[f32; 2]>> = Vec::new();
    for s in edges.segments() {
        let from = all.last().and_then(|p| p.last()).copied();
        let mut curve = |at: &dyn Fn(f32, f32) -> [f32; 2]| {
            if let Some(part) = all.last_mut() {
                part.extend((1..=8).map(|i| i as f32 / 8.0).map(|t| at(1.0 - t, t)));
            }
        };
        let a = from.unwrap_or_default();
        match s {
            PathSegment::MoveTo(p) => all.push(vec![[p.x, p.y]]),
            PathSegment::LineTo(p) => all.last_mut()?.push([p.x, p.y]),
            PathSegment::QuadTo(b, c) => curve(&|u, t| {
                [[a[0], b.x, c.x], [a[1], b.y, c.y]]
                    .map(|[a, b, c]| u * u * a + 2.0 * u * t * b + t * t * c)
            }),
            PathSegment::CubicTo(b, c, d) => curve(&|u, t| {
                [[a[0], b.x, c.x, d.x], [a[1], b.y, c.y, d.y]].map(|[a, b, c, d]| {
                    u * u * u * a + 3.0 * u * u * t * b + 3.0 * u * t * t * c + t * t * t * d
                })
            }),
            PathSegment::Close => {}
        }
    }
    Some(all)
}

/// Whether a point is in a path, or on a line along it.
pub fn holds(path: &Path, line: Option<(&Line, &Transform)>, rule: FillRule, p: [f32; 2]) -> bool {
    if !is_near(path, 1e12) {
        return false;
    }
    let p = p.map(near);
    let Some((line, place)) = line else {
        return outline::holds(path, rule, p);
    };
    let edges = place.invert().and_then(|back| {
        let own = outline::pruned(path)?.into_owned().transform(back)?;
        let mut s = dashed(&own, line);
        s.miter_limit = s.miter_limit.clamp(1.0, 1000.0);
        is_near(&own, 1e12).then(|| edges(&own, &s, place))?
    });
    edges.is_some_and(|e| outline::holds(&e, FillRule::Winding, p))
}

/// The outlines of letters as one path, put through a transformation.
pub fn letters(book: &crate::FontBook, runs: &[crate::scene::Run], t: &Transform) -> Option<Path> {
    let mut all = PathBuilder::new();
    for run in runs {
        let slant = if run.fake_italic { -0.25 } else { 0.0 };
        // As heavier letters are made on pages, see `Letter::cover`.
        let much = run.size / (18.0 + run.size.min(72.0) / 6.0);
        let twice = [-much / 2.0, much / 2.0];
        for g in run.glyphs.iter() {
            let Some(p) = book.outline(run.face, g.id) else {
                continue;
            };
            for off in if run.fake_bold { &twice[..] } else { &[0.0] } {
                let own = Transform::from_row(
                    run.size,
                    0.0,
                    run.size * slant,
                    run.size,
                    run.at[0] + g.at[0] + off,
                    run.at[1] + g.at[1],
                );
                if let Some(p) = p.clone().transform(own.post_concat(*t)) {
                    all.push_path(&p);
                }
            }
        }
    }
    all.finish()
}

#[cfg(all(test, feature = "files"))]
mod file_tests {
    use super::*;

    #[test]
    fn a_canvas_becomes_the_kind_of_file_that_a_page_asks_for() {
        let mut c = Canvas::new([40, 20]).expect("a small one");
        let mut path = tiny_skia::PathBuilder::new();
        path.push_rect(tiny_skia::Rect::from_xywh(0.0, 0.0, 20.0, 20.0).expect("a rectangle"));
        let path = path.finish().expect("a path");
        let look = Look {
            ink: Ink::Color(crate::scene::Color([200, 40, 10, 255])),
            alpha: 1.0,
            place: Transform::identity(),
            blend: BlendMode::SourceOver,
            cut: None,
            shadow: None,
            filter: None,
            smooth: true,
        };
        c.draw(What::Fill(path.clone(), FillRule::Winding), look.clone());
        let near = |a: [u8; 4], b: [u8; 4]| a.iter().zip(b).all(|(a, b)| a.abs_diff(b) < 12);
        for (kind, clear) in [("image/JPEG", [0, 0, 0, 255]), ("image/webp", [0; 4])] {
            let (file, is) = c.file(kind, Some(0.9));
            assert!(is.eq_ignore_ascii_case(kind));
            let image = crate::files::decode(&file, [40, 20], false).expect("a picture");
            let all: Vec<_> = image.colors().collect();
            assert_eq!(image.size, [40, 20]);
            assert!(near(all[5], [200, 40, 10, 255]), "{kind} {:?}", all[5]);
            assert!(near(all[35], clear), "{kind} {:?}", all[35]);
        }
        let mut long = |q| c.file("image/jpeg", Some(q)).0.len();
        assert!(long(0.1) < long(1.0));
        assert_eq!(c.file("image/tiff", None).1, "image/png");
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    const RED: Color = Color([255, 0, 0, 255]);

    fn look(ink: Ink) -> Look {
        Look {
            ink,
            alpha: 1.0,
            place: Transform::identity(),
            blend: BlendMode::SourceOver,
            cut: None,
            shadow: None,
            smooth: true,
            filter: None,
        }
    }
    fn at(c: &mut Canvas, x: i64, y: i64) -> [u8; 4] {
        let mut out = [0; 4];
        c.read([x, y], [1, 1], &mut out);
        out
    }
    fn square(of: [f32; 4]) -> Path {
        rect(&Transform::identity(), of).expect("a rectangle")
    }
    fn fill(c: &mut Canvas, of: [f32; 4], l: &Look) {
        c.draw(What::Fill(square(of), FillRule::Winding), l.clone());
    }

    #[test]
    fn nothing_shines_through_a_canvas_that_is_opaque() {
        let mut c = Canvas::new([4, 4]).expect("it has a size").opaque();
        assert_eq!(at(&mut c, 1, 1), [0, 0, 0, 255]);
        let half = Look {
            blend: BlendMode::Source,
            ..look(Ink::Color(Color([255, 0, 0, 128])))
        };
        fill(&mut c, [0.0, 0.0, 2.0, 4.0], &half);
        assert_eq!(at(&mut c, 1, 1), [128, 0, 0, 255]);
        c.wipe(&Transform::identity(), [0.0, 0.0, 4.0, 4.0], None);
        assert_eq!(at(&mut c, 1, 1), [0, 0, 0, 255]);
        c.write([0, 0], 1, &[255, 255, 255, 0], [0, 0, 1, 1]);
        assert_eq!(at(&mut c, 0, 0), [0, 0, 0, 255]);
    }
    #[test]
    fn wiping_all_away_leaves_what_is_outside_of_the_cut() {
        let mut c = Canvas::new([4, 4]).expect("it has a size");
        fill(
            &mut c,
            [0.0, 0.0, 4.0, 4.0],
            &look(Ink::Color(Color(RED.0))),
        );
        c.wipe_all(None);
        assert_eq!(at(&mut c, 1, 1), [0; 4]);
    }
    #[test]
    fn a_shadow_counts_like_its_shape_where_what_is_beside_them_goes() {
        let mut c = Canvas::new([10, 10]).expect("it has a size");
        let shadow = DropShadow {
            offset: [0.1, 0.0],
            sigma: 0.0,
            color: Color([0, 255, 0, 255]),
        };
        let red = Look {
            blend: BlendMode::DestinationAtop,
            shadow: Some(shadow),
            ..look(Ink::Color(RED))
        };
        fill(&mut c, [0.0, 0.0, 5.0, 10.0], &red);
        assert_eq!(at(&mut c, 2, 5), [0, 255, 0, 255]);
        assert_eq!(at(&mut c, 8, 5), [0; 4]);
    }
    #[test]
    fn a_shape_is_drawn_cut_and_wiped_away() {
        let mut c = Canvas::new([40, 30]).expect("it has a size");
        let cut = c.cut(
            None,
            Some(&square([0.0, 0.0, 20.0, 30.0])),
            FillRule::Winding,
        );
        let red = Look {
            cut: Some(Arc::new(cut)),
            ..look(Ink::Color(RED))
        };
        fill(&mut c, [10.0, 10.0, 20.0, 10.0], &red);
        assert_eq!(at(&mut c, 15, 15), [255, 0, 0, 255]);
        assert_eq!(at(&mut c, 25, 15), [0; 4]);
        assert_eq!(c.shown(false).rgba.len(), 40 * 30 * 4);
        // Shown in greys, a byte for the grey and one for its alpha are enough.
        fill(&mut c, [10.0, 10.0, 20.0, 10.0], &red);
        let greys = c.shown(true);
        assert_eq!(greys.rgba.len(), 40 * 30 * 2);
        let dark = crate::raster::grey(255, 0, 0);
        assert_eq!(greys.rgba[(15 * 40 + 15) * 2..][..2], [dark, 255]);
        let mut full = Canvas::new([40, 30]).expect("it has a size");
        fill(&mut full, [0.0, 0.0, 40.0, 30.0], &look(Ink::Color(RED)));
        assert_eq!(*full.shown(true).rgba, [dark; 40 * 30]);
        c.wipe(&Transform::identity(), [0.0, 0.0, 16.0, 30.0], None);
        assert_eq!([at(&mut c, 15, 15)[3], at(&mut c, 17, 15)[3]], [0, 255]);
        assert_eq!(&c.png()[..4], b"\x89PNG");
    }
    #[test]
    fn clearing_a_range_preserves_populated_overlays_outside_it() {
        let mut c = Canvas::new([40, 30]).unwrap();
        fill(&mut c, [0.0, 0.0, 40.0, 30.0], &look(Ink::Color(RED)));
        let previous = c.shown(false);
        c.wipe(
            &Transform::from_scale(2.0, 2.0),
            [15.0, 0.0, -10.0, 20.0],
            None,
        );
        assert_eq!(at(&mut c, 9, 15)[3], 255);
        assert_eq!(at(&mut c, 10, 15)[3], 0);
        assert_eq!(at(&mut c, 29, 15)[3], 0);
        assert_eq!(at(&mut c, 30, 15)[3], 255);
        assert_ne!(c.shown(false).rgba, previous.rgba);
        let cut = c.cut(
            None,
            Some(&square([0.0, 0.0, 10.0, 30.0])),
            FillRule::Winding,
        );
        c.wipe(
            &Transform::identity(),
            [0.0, 0.0, 40.0, 30.0],
            Some(Arc::new(cut)),
        );
        assert_eq!(at(&mut c, 9, 15)[3], 0);
        assert_eq!(at(&mut c, 30, 15)[3], 255);
        c.wipe(&Transform::identity(), [-1.0, -1.0, 50.0, 40.0], None);
        assert!(c.shown(false).rgba.iter().all(|&n| n == 0));
    }
    #[test]
    fn gradients_and_patterns_are_where_they_were_put() {
        let mut c = Canvas::new([100, 100]).expect("it has a size");
        let stops = vec![
            (0.0, Color([0, 0, 0, 255])),
            (1.0, Color([200, 200, 200, 255])),
        ];
        for way in [
            Way::Linear([0.0, 0.0, 100.0, 0.0]),
            Way::Radial([0.0, 50.0, 0.0, 0.0, 50.0, 100.0]),
            Way::Radial([0.0, 50.0, 0.0, 1.0, 50.0, 100.0]),
            Way::Radial([0.0, 50.0, 100.0, 0.0, 50.0, 0.0]),
        ] {
            let g = Gradient {
                way,
                stops: stops.clone(),
            };
            fill(&mut c, [0.0, 0.0, 100.0, 100.0], &look(Ink::Gradient(g)));
            let wanted = match way {
                Way::Radial([_, _, r, ..]) if r > 0.0 => 150,
                _ => 50,
            };
            let got = i32::from(at(&mut c, 25, 50)[0]);
            assert!((got - wanted).abs() < 6, "{way:?}: {got}");
        }
        let g = Gradient {
            way: Way::Conic([50.0, 50.0, 0.0]),
            stops: stops.clone(),
        };
        fill(&mut c, [0.0, 0.0, 100.0, 100.0], &look(Ink::Gradient(g)));
        assert!((i32::from(at(&mut c, 50, 90)[0]) - 50).abs() < 6);
        let mut two = Canvas::new([10, 10]).expect("it has a size");
        fill(&mut two, [0.0, 0.0, 5.0, 10.0], &look(Ink::Color(RED)));
        let s = two.stamp();
        c.clear();
        let row = Ink::Pattern(Arc::new(s), [true, false], Transform::identity());
        fill(&mut c, [0.0, 0.0, 100.0, 100.0], &look(row));
        assert_eq!(
            [
                at(&mut c, 42, 5)[3],
                at(&mut c, 47, 5)[3],
                at(&mut c, 42, 15)[3]
            ],
            [255, 0, 0]
        );
    }
    #[test]
    fn a_picture_that_is_drawn_smaller_keeps_all_of_its_pixels() {
        let mut from = Canvas::new([64, 64]).expect("it has a size");
        for i in 0..32 {
            let line = [i as f32 * 2.0, 0.0, 1.0, 64.0];
            fill(&mut from, line, &look(Ink::Color(RED)));
        }
        let mut c = Canvas::new([20, 20]).expect("it has a size");
        let s = from.stamp();
        let part = What::Stamp(Arc::new(s), [0.0, 0.0, 64.0, 64.0], [2.0, 2.0, 16.0, 16.0]);
        c.draw(part, look(Ink::Color(RED)));
        assert!(
            (120..136).contains(&at(&mut c, 10, 10)[3]),
            "{:?}",
            at(&mut c, 10, 10)
        );
        assert_eq!(at(&mut c, 19, 19), [0; 4]);
    }
    #[test]
    fn a_shadow_falls_beside_the_shape_and_a_shape_may_take_what_is_around_it() {
        let mut c = Canvas::new([60, 60]).expect("it has a size");
        let shaded = Look {
            shadow: Some(DropShadow {
                offset: [20.0, 0.0],
                sigma: 2.0,
                color: Color([0, 0, 0, 255]),
            }),
            ..look(Ink::Color(RED))
        };
        fill(&mut c, [10.0, 10.0, 20.0, 20.0], &shaded);
        assert_eq!(at(&mut c, 20, 20), [255, 0, 0, 255]);
        assert_eq!(at(&mut c, 40, 20), [0, 0, 0, 255]);
        assert!((60..200).contains(&at(&mut c, 50, 20)[3]));
        let only = Look {
            blend: BlendMode::DestinationIn,
            ..look(Ink::Color(RED))
        };
        fill(&mut c, [0.0, 0.0, 15.0, 60.0], &only);
        assert_eq!([at(&mut c, 12, 20)[3], at(&mut c, 40, 20)[3]], [255, 0]);
    }
    #[test]
    fn a_filter_changes_a_shape_before_it_gets_to_the_canvas() {
        use filter::Step;
        let mut c = Canvas::new([40, 40]).unwrap();
        fill(
            &mut c,
            [0.0, 0.0, 40.0, 40.0],
            &look(Ink::Color(Color([0, 0, 255, 255]))),
        );
        let swap = crate::scene::Tint {
            steps: vec![crate::scene::TintStep::Mix([
                0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0,
                0.0, 0.0, 1.0, 0.0,
            ])],
            linear: false,
        };
        let shadow = DropShadow {
            offset: [12.0, 0.0],
            sigma: 0.0,
            color: Color([9, 9, 9, 255]),
        };
        let with = |all: Vec<Step>| Look {
            filter: Some(all.into()),
            ..look(Ink::Color(Color([255, 0, 0, 255])))
        };
        let square_at = [4.0, 4.0, 8.0, 8.0];
        fill(
            &mut c,
            square_at,
            &with(vec![Step::Tint(swap), Step::Shadow(shadow)]),
        );
        assert_eq!(at(&mut c, 8, 8), [0, 255, 0, 255]);
        assert_eq!(at(&mut c, 20, 8), [9, 9, 9, 255]);
        assert_eq!(at(&mut c, 8, 20), [0, 0, 255, 255], "all else stays");
        let mut c = Canvas::new([40, 40]).unwrap();
        fill(
            &mut c,
            [10.0, 10.0, 20.0, 20.0],
            &with(vec![Step::Blur(3.0), Step::Fade(0.5)]),
        );
        let [middle, edge, beside] = [20, 10, 7].map(|x| at(&mut c, x, 20)[3]);
        assert!(middle.abs_diff(128) < 4, "{middle}");
        assert!(
            edge < middle && beside < edge && beside > 0,
            "{edge} {beside}"
        );
    }

    #[test]
    fn one_that_is_too_large_is_kept_smaller_and_looks_the_same() {
        let mut c = Canvas::within([8000, 4000], 12 << 20).expect("it is made smaller");
        assert!(c.bytes() < 7 << 20);
        let base = c.base();
        let path = rect(&base, [4000.0, 0.0, 4000.0, 4000.0]).expect("a rectangle");
        c.draw(
            What::Fill(path.clone(), FillRule::Winding),
            look(Ink::Color(RED)),
        );
        assert_eq!([at(&mut c, 3900, 9)[3], at(&mut c, 4100, 9)[3]], [0, 255]);
        assert!(Canvas::new([0, 5]).is_none());
        let less = Canvas::within([1000, 500], 1_500_000).expect("a little smaller");
        assert_eq!((less.size(), less.bytes() / 10_000), ([1000, 500], 149));
        assert!(Canvas::within([1000, 500], 400_000).is_none());
        // A square rounds each side independently at the configured limit.
        let side = MOST.sqrt().round() as usize;
        let square = Canvas::new([u32::MAX, u32::MAX]).expect("a bounded square");
        assert_eq!(square.drawn(), 4 * side * side);
    }
    #[test]
    fn a_line_is_as_wide_as_where_it_was_drawn_and_has_an_end_of_dashes() {
        let mut c = Canvas::new([100, 40]).expect("it has a size");
        let place = Transform::from_scale(1.0, 4.0);
        let mut b = PathBuilder::new();
        b.move_to(0.0, 20.0);
        b.line_to(100.0, 20.0);
        let path = b.finish().expect("a line");
        let mut line = Line {
            stroke: Stroke {
                width: 4.0,
                ..Stroke::default()
            },
            dashes: vec![10.0, 10.0],
            offset: -20.0,
        };
        let l = Look {
            place,
            ..look(Ink::Color(RED))
        };
        c.draw(What::Stroke(path.clone(), line.clone()), l.clone());
        assert_eq!(
            [
                at(&mut c, 5, 14)[3],
                at(&mut c, 15, 14)[3],
                at(&mut c, 5, 10)[3]
            ],
            [255, 0, 0]
        );
        assert!(holds(
            &path,
            Some((&line, &place)),
            FillRule::Winding,
            [5.0, 26.0]
        ));
        assert!(!holds(
            &path,
            Some((&line, &place)),
            FillRule::Winding,
            [15.0, 26.0]
        ));
        line.dashes = vec![1e-6, 1e-6];
        c.draw(What::Stroke(path.clone(), line.clone()), l.clone());
        assert_eq!(at(&mut c, 15, 14)[3], 255);
    }
    #[test]
    fn numbers_that_nobody_means_do_no_harm() {
        let mut dice = 7u32;
        let mut throw = |n: usize| {
            dice ^= dice << 13;
            dice ^= dice >> 17;
            dice ^= dice << 5;
            dice as usize % n
        };
        const ODD: [f32; 18] = [
            0.0,
            -0.0,
            1.0,
            3.5,
            -7.0,
            40.0,
            1e-7,
            1e-30,
            1e5,
            -1e5,
            33_000.0,
            1e9,
            -1e9,
            1e30,
            -1e38,
            f32::NAN,
            f32::INFINITY,
            0.3,
        ];
        let mut c = Canvas::new([50, 40]).expect("it has a size");
        let stamp = Arc::new(c.stamp());
        let all = [
            BlendMode::SourceOver,
            BlendMode::Source,
            BlendMode::DestinationIn,
            BlendMode::Multiply,
            BlendMode::Luminosity,
        ];
        // Many more of them are tried now and then.
        let many = std::env::var("MANY").ok().and_then(|m| m.parse().ok());
        for _ in 0..many.unwrap_or(6000) {
            let mut n = || {
                if throw(3) == 0 {
                    ODD[throw(18)]
                } else {
                    throw(60) as f32
                }
            };
            let six = [n(), n(), n(), n(), n(), n()];
            let place = match n() as i32 % 3 {
                0 => Transform::from_row(n(), n(), n(), n(), n(), n()),
                1 => Transform::from_row(1.0, 0.0, 0.0, 1.0, n(), n()),
                _ => Transform::identity(),
            };
            let g = Gradient {
                way: match n() as i32 % 3 {
                    0 => Way::Linear([n(), n(), n(), n()]),
                    1 => Way::Radial(six),
                    _ => Way::Conic([n(), n(), n()]),
                },
                stops: vec![(0.0, RED), (n().clamp(0.0, 1.0), RED), (1.0, RED)],
            };
            let mut b = PathBuilder::new();
            let p = super::at(&place, [n(), n()]);
            b.move_to(p[0], p[1]);
            for _ in 0..n() as i32 % 4 {
                let (p, q) = (super::at(&place, [n(), n()]), super::at(&place, [n(), n()]));
                b.quad_to(p[0], p[1], q[0], q[1]);
                b.line_to(q[1], p[0]);
            }
            let line = Line {
                stroke: Stroke {
                    width: n(),
                    miter_limit: n(),
                    line_join: LineJoin::Round,
                    line_cap: LineCap::Round,
                    dash: None,
                },
                dashes: vec![n(), n()],
                offset: n(),
            };
            let path = b.finish();
            let what = match (&path, n() as i32 % 3) {
                (Some(p), 0) => What::Fill(p.clone(), FillRule::EvenOdd),
                (Some(p), 1) => What::Stroke(p.clone(), line),
                _ => What::Stamp(stamp.clone(), [n(), n(), n(), n()], [n(), n(), n(), n()]),
            };
            let ink = match n() as i32 % 3 {
                0 => Ink::Color(RED),
                1 => Ink::Gradient(g),
                _ => Ink::Pattern(
                    stamp.clone(),
                    [n() > 9.0, n() > 9.0],
                    Transform::from_translate(n(), n()),
                ),
            };
            let shadow = (n() > 30.0).then(|| DropShadow {
                offset: [n(), n()],
                sigma: n(),
                color: RED,
            });
            let l = Look {
                alpha: n(),
                place,
                blend: all[n() as usize % 5],
                shadow,
                ..look(ink)
            };
            c.draw(what, l);
            // Painted here, or nobody would hear of it when that goes wrong.
            c.map.map();
        }
        assert_eq!(c.bytes(), 50 * 40 * 4);
    }
}
