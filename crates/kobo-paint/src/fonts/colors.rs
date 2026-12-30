//! Letters that are made of several shapes, each with its own color, as fonts
//! with little pictures have them (`COLR`). Such a letter is written down as a
//! drawing, which the page shows in place of the letter.
//!
//! On a screen without colors they are told apart by their greys, where the
//! bare outline would be one dark patch or nothing at all.

use super::{FaceId, FontBook};
use crate::scene::{Color, Rect};
use rustybuzz::ttf_parser::colr::{
    ClipBox, CompositeMode, GradientExtend, GradientStopsIter, Paint, Painter,
};
use rustybuzz::ttf_parser::{self, GlyphId, OutlineBuilder, RgbaColor, Tag, Transform};
use std::collections::HashMap;
use std::fmt::Write;
use std::rc::Rc;

/// So many drawings are kept, and all are let go when there are more.
const KEPT: usize = 400;
/// A drawing that grows larger than this is not finished. A file can ask for
/// the same part of itself again and again.
const LARGEST: usize = 200_000;

/// A letter and where it is, for a size of 1 on a line at 0.
type Colored = Option<(Rc<str>, Rect)>;
/// By the face, the letter and the color of the text, which some parts have.
pub(super) type Kept = HashMap<(u16, u16, [u8; 4]), Colored>;

impl FontBook {
    /// Whether some letters of a face have colors of their own.
    pub fn has_colors(&self, face: FaceId) -> bool {
        if self.has_pictures(face) {
            return true;
        }
        let shelf = self.shelf.borrow();
        let face = shelf.faces.get(usize::from(face.0));
        face.is_some_and(|f| shelf.files[f.file].has_layers)
    }
    /// The drawing of a letter that has colors of its own, and where it goes
    /// for text of size 1 that begins at 0.
    pub fn colored(&self, face: FaceId, glyph: u16, ink: Color) -> Colored {
        let key = (face.0, glyph, ink.0);
        if let Some(known) = self.colored.borrow().get(&key) {
            return known.clone();
        }
        let made = self.draw_colored(face, glyph, ink);
        let mut all = self.colored.borrow_mut();
        if all.len() >= KEPT {
            all.clear();
        }
        all.insert(key, made.clone());
        made
    }
    fn draw_colored(&self, face: FaceId, glyph: u16, ink: Color) -> Colored {
        let shelf = self.shelf.borrow();
        let face = shelf.faces.get(usize::from(face.0))?;
        let file = &shelf.files[face.file];
        if !file.has_layers {
            return None;
        }
        let mut parsed = ttf_parser::Face::parse(file.bytes.get(), 0).ok()?;
        for (tag, v) in &face.axes {
            parsed.set_variation(Tag::from_bytes(tag), *v);
        }
        let glyph = GlyphId(glyph);
        if !parsed.is_color_glyph(glyph) {
            return None;
        }
        let [r, g, b, a] = ink.0;
        let mut pen = Pen {
            face: &parsed,
            out: String::new(),
            path: String::new(),
            made: 0,
            open: 0,
            at: Transform::default(),
            path_at: Transform::default(),
            before: Vec::new(),
        };
        parsed.paint_color_glyph(glyph, 0, RgbaColor::new(r, g, b, a), &mut pen)?;
        for _ in 0..pen.open {
            pen.out.push_str("</g>");
        }
        let bounds = match parsed
            .tables()
            .colr
            .and_then(|c| c.clip_box(glyph, parsed.variation_coordinates()))
        {
            Some(b) => [b.x_min, b.y_min, b.x_max, b.y_max],
            None => {
                let b = parsed.global_bounding_box();
                [b.x_min, b.y_min, b.x_max, b.y_max].map(f32::from)
            }
        };
        let [left, low, right, high] = bounds;
        let (w, h) = (right - left, high - low);
        if w <= 0.0 || h <= 0.0 || pen.out.is_empty() || pen.out.len() > LARGEST {
            return None;
        }
        let svg = format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w}\" height=\"{h}\" \
             viewBox=\"{left} {} {w} {h}\"><g transform=\"scale(1 -1)\">{}</g></svg>",
            -high, pen.out
        );
        let em = f32::from(parsed.units_per_em());
        let to = Rect {
            at: [left / em, -high / em],
            size: [w / em, h / em],
        };
        Some((svg.into(), to))
    }
}

struct Pen<'a> {
    face: &'a ttf_parser::Face<'a>,
    out: String,
    /// The shape that is about to be filled, or cut out of what follows.
    path: String,
    /// Names given so far.
    made: usize,
    /// Groups that are not closed yet.
    open: usize,
    at: Transform,
    /// How the shape was moved when it was made.
    path_at: Transform,
    before: Vec<Transform>,
}
fn moved(t: Transform) -> String {
    match t.is_default() {
        true => String::new(),
        false => format!("matrix({} {} {} {} {} {})", t.a, t.b, t.c, t.d, t.e, t.f),
    }
}
/// What leads back, if anything does.
fn back(t: Transform) -> Option<Transform> {
    let by = t.a * t.d - t.b * t.c;
    if by.abs() < 1e-9 {
        return None;
    }
    let (a, b, c, d) = (t.d / by, -t.b / by, -t.c / by, t.a / by);
    let (e, f) = (-(a * t.e + c * t.f), -(b * t.e + d * t.f));
    Some(Transform { a, b, c, d, e, f })
}
impl Pen<'_> {
    fn is_full(&self) -> bool {
        self.out.len() > LARGEST
    }
    fn group(&mut self, with: &str) {
        _ = write!(self.out, "<g{with}>");
        self.open += 1;
    }
    fn leave(&mut self) {
        if self.open > 0 {
            self.out.push_str("</g>");
            self.open -= 1;
        }
    }
    fn cut(&mut self, path: &str, at: Transform) {
        self.made += 1;
        let n = self.made;
        let at = moved(at);
        _ = write!(
            self.out,
            "<clipPath id=\"c{n}\"><path transform=\"{at}\" d=\"{path}\"/></clipPath>"
        );
        self.group(&format!(" clip-path=\"url(#c{n})\""));
    }
    fn fill(&mut self, with: &str) {
        let at = moved(self.path_at);
        _ = write!(
            self.out,
            "<path transform=\"{at}\" d=\"{}\" {with}/>",
            self.path
        );
    }
    /// Fills the shape with a gradient, whose places go by where things are now
    /// and not by where the shape was made.
    fn gradient(
        &mut self,
        kind: &str,
        ends: String,
        extend: GradientExtend,
        stops: GradientStopsIter,
    ) {
        self.made += 1;
        let n = self.made;
        let to = back(self.path_at).map_or(self.at, |b| Transform::combine(b, self.at));
        let to = moved(to);
        let spread = match extend {
            GradientExtend::Pad => "pad",
            GradientExtend::Repeat => "repeat",
            GradientExtend::Reflect => "reflect",
        };
        _ = write!(
            self.out,
            "<{kind} id=\"p{n}\" gradientUnits=\"userSpaceOnUse\" spreadMethod=\"{spread}\" \
             gradientTransform=\"{to}\" {ends}>"
        );
        for s in stops.take(64) {
            let c = s.color;
            _ = write!(
                self.out,
                "<stop offset=\"{}\" stop-color=\"rgb({},{},{})\" stop-opacity=\"{}\"/>",
                s.stop_offset,
                c.red,
                c.green,
                c.blue,
                f32::from(c.alpha) / 255.0
            );
        }
        _ = write!(self.out, "</{kind}>");
        self.fill(&format!("fill=\"url(#p{n})\""));
    }
    fn solid(&mut self, [r, g, b, a]: [f32; 4]) {
        let alpha = a / 255.0;
        self.fill(&format!(
            "fill=\"rgb({r:.0},{g:.0},{b:.0})\" fill-opacity=\"{alpha}\""
        ));
    }
}
struct Outline<'p>(&'p mut String);
impl OutlineBuilder for Outline<'_> {
    fn move_to(&mut self, x: f32, y: f32) {
        _ = write!(self.0, "M{x} {y}");
    }
    fn line_to(&mut self, x: f32, y: f32) {
        _ = write!(self.0, "L{x} {y}");
    }
    fn quad_to(&mut self, a: f32, b: f32, x: f32, y: f32) {
        _ = write!(self.0, "Q{a} {b} {x} {y}");
    }
    fn curve_to(&mut self, a: f32, b: f32, c: f32, d: f32, x: f32, y: f32) {
        _ = write!(self.0, "C{a} {b} {c} {d} {x} {y}");
    }
    fn close(&mut self) {
        self.0.push('Z');
    }
}
impl<'a> Painter<'a> for Pen<'a> {
    fn outline_glyph(&mut self, glyph: GlyphId) {
        self.path.clear();
        self.face.outline_glyph(glyph, &mut Outline(&mut self.path));
        self.path_at = self.at;
    }
    fn paint(&mut self, paint: Paint<'a>) {
        if self.is_full() || self.path.is_empty() {
            return;
        }
        let axes = self.face.variation_coordinates();
        match paint {
            Paint::Solid(c) => self.solid([c.red, c.green, c.blue, c.alpha].map(f32::from)),
            Paint::LinearGradient(g) => {
                // The third point turns the lines of one color: they go through
                // it and the first.
                let (dx, dy) = (g.x2 - g.x0, g.y2 - g.y0);
                let (ex, ey) = (g.x1 - g.x0, g.y1 - g.y0);
                let square = dx * dx + dy * dy;
                let by = if square > 0.0 {
                    (ex * dx + ey * dy) / square
                } else {
                    0.0
                };
                let (x, y) = (g.x1 - by * dx, g.y1 - by * dy);
                let ends = format!("x1=\"{}\" y1=\"{}\" x2=\"{x}\" y2=\"{y}\"", g.x0, g.y0);
                self.gradient("linearGradient", ends, g.extend, g.stops(0, axes));
            }
            Paint::RadialGradient(g) => {
                let ends = format!(
                    "cx=\"{}\" cy=\"{}\" r=\"{}\" fx=\"{}\" fy=\"{}\" fr=\"{}\"",
                    g.x1, g.y1, g.r1, g.x0, g.y0, g.r0
                );
                self.gradient("radialGradient", ends, g.extend, g.stops(0, axes));
            }
            Paint::SweepGradient(g) => {
                // Drawings have none that goes around, so it is what its colors
                // come to together.
                let mut sum = [0.0f32; 4];
                let mut count = 0.0f32;
                for s in g.stops(0, axes).take(64) {
                    let c = [s.color.red, s.color.green, s.color.blue, s.color.alpha];
                    sum.iter_mut().zip(c).for_each(|(s, c)| *s += f32::from(c));
                    count += 1.0;
                }
                self.solid(sum.map(|s| s / count.max(1.0)));
            }
        }
    }
    fn push_clip(&mut self) {
        if self.is_full() {
            return self.group("");
        }
        let path = std::mem::take(&mut self.path);
        self.cut(&path, self.path_at);
        self.path = path;
    }
    fn push_clip_box(&mut self, b: ClipBox) {
        let path = format!(
            "M{} {}H{}V{}H{}Z",
            b.x_min, b.y_min, b.x_max, b.y_max, b.x_min
        );
        self.cut(&path, self.at);
    }
    fn pop_clip(&mut self) {
        self.leave();
    }
    fn push_layer(&mut self, mode: CompositeMode) {
        let blend = match mode {
            CompositeMode::Screen => "screen",
            CompositeMode::Overlay => "overlay",
            CompositeMode::Darken => "darken",
            CompositeMode::Lighten => "lighten",
            CompositeMode::ColorDodge => "color-dodge",
            CompositeMode::ColorBurn => "color-burn",
            CompositeMode::HardLight => "hard-light",
            CompositeMode::SoftLight => "soft-light",
            CompositeMode::Difference => "difference",
            CompositeMode::Exclusion => "exclusion",
            CompositeMode::Multiply => "multiply",
            CompositeMode::Hue => "hue",
            CompositeMode::Saturation => "saturation",
            CompositeMode::Color => "color",
            CompositeMode::Luminosity => "luminosity",
            _ => return self.group(""),
        };
        self.group(&format!(" style=\"mix-blend-mode:{blend}\""));
    }
    fn pop_layer(&mut self) {
        self.leave();
    }
    fn push_transform(&mut self, t: Transform) {
        self.before.push(self.at);
        self.at = Transform::combine(self.at, t);
    }
    fn pop_transform(&mut self) {
        if let Some(t) = self.before.pop() {
            self.at = t;
        }
    }
}
