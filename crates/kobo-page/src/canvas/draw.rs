//! From what a script says to what is painted.

use super::bitmap::{self, Bits};
use super::path::{flat, Trace};
use super::{
    image_data, numbers, offscreen, pixels, this, ImageData, Shades, State, Tiles, PATTERN, STATE,
};
use crate::conv;
use crate::error::dom_error;
use crate::fonts::{self, Words};
use crate::idl::{need, new_object};
use crate::page::page;
use kobo_dom::NodeId;
use kobo_js::{Call, Res, Value, Vm};
use kobo_paint::canvas::{
    self, BlendMode, FillRule, Gradient, Ink, Line, LineCap, LineJoin, Look, Path, Stamp, Stroke,
    Transform, What,
};
use kobo_paint::scene::{Color, DropShadow};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

const BLACK: Color = Color([0, 0, 0, 255]);

impl State {
    fn value(&self, name: &str) -> Value {
        let at = STATE.iter().position(|s| s.0 == name);
        self.set[at.expect("it is in the table")]
    }
    fn number(&self, name: &str, usual: f32) -> f32 {
        self.value(name).as_num().map_or(usual, |n| n as f32)
    }
    /// `None` if it was never set.
    pub fn text(&self, vm: &mut Vm, name: &str) -> Option<String> {
        let v = self.value(name);
        if v.is_undefined() {
            return None;
        }
        Some(vm.to_text(v).ok()?.to_string())
    }
    fn color(&self, vm: &mut Vm, name: &str, usual: Color) -> Color {
        let v = self.value(name);
        if v.is_undefined() {
            return usual;
        }
        let text = vm.to_text(v).ok();
        text.and_then(|t| super::known(&t).1).unwrap_or(usual)
    }
    fn line(&self, vm: &mut Vm) -> Line {
        let cap = self.text(vm, "lineCap").unwrap_or_default();
        let join = self.text(vm, "lineJoin").unwrap_or_default();
        Line {
            stroke: Stroke {
                width: self.number("lineWidth", 1.0),
                miter_limit: self.number("miterLimit", 10.0),
                line_cap: match &*cap {
                    "round" => LineCap::Round,
                    "square" => LineCap::Square,
                    _ => LineCap::Butt,
                },
                line_join: match &*join {
                    "round" => LineJoin::Round,
                    "bevel" => LineJoin::Bevel,
                    _ => LineJoin::Miter,
                },
                dash: None,
            },
            dashes: self.dash.iter().map(|&n| n as f32).collect(),
            offset: self.number("lineDashOffset", 0.0),
        }
    }
}
fn blend(name: &str) -> BlendMode {
    match name {
        "source-in" => BlendMode::SourceIn,
        "source-out" => BlendMode::SourceOut,
        "source-atop" => BlendMode::SourceAtop,
        "destination-over" => BlendMode::DestinationOver,
        "destination-in" => BlendMode::DestinationIn,
        "destination-out" => BlendMode::DestinationOut,
        "destination-atop" => BlendMode::DestinationAtop,
        "lighter" => BlendMode::Plus,
        "copy" => BlendMode::Source,
        "xor" => BlendMode::Xor,
        "multiply" => BlendMode::Multiply,
        "screen" => BlendMode::Screen,
        "overlay" => BlendMode::Overlay,
        "darken" => BlendMode::Darken,
        "lighten" => BlendMode::Lighten,
        "color-dodge" => BlendMode::ColorDodge,
        "color-burn" => BlendMode::ColorBurn,
        "hard-light" => BlendMode::HardLight,
        "soft-light" => BlendMode::SoftLight,
        "difference" => BlendMode::Difference,
        "exclusion" => BlendMode::Exclusion,
        "hue" => BlendMode::Hue,
        "saturation" => BlendMode::Saturation,
        "color" => BlendMode::Color,
        "luminosity" => BlendMode::Luminosity,
        _ => BlendMode::SourceOver,
    }
}

/// What shapes are painted with, apart from the objects it was told in.
enum Fill {
    Color(Color),
    Shades(Rc<RefCell<Gradient>>),
    Tiles(Arc<Stamp>, [bool; 2], Transform),
}
/// Something to paint. Paths are where they are on the canvas of the page.
enum Drawn {
    Fill(Path, FillRule),
    Stroke(Path, Line),
    Stamp(Arc<Stamp>, [f32; 4], [f32; 4]),
}
/// Paints something the way the state of the context says, with the color it
/// has under this name.
fn put(
    vm: &mut Vm,
    n: NodeId,
    now: &State,
    name: &str,
    place: Transform,
    mut foreign: bool,
    drawn: Drawn,
) -> Res<()> {
    let v = now.value(name);
    let fill = if let Some(s) = vm.host_data::<Shades>(v) {
        Fill::Shades(s.0.clone())
    } else if let Some(t) = vm.host_data::<Tiles>(v) {
        foreign |= t.foreign && !matches!(drawn, Drawn::Stamp(..));
        Fill::Tiles(t.stamp.clone(), t.repeats, t.place)
    } else {
        Fill::Color(now.color(vm, name, BLACK))
    };
    let blend = blend(&now.text(vm, "globalCompositeOperation").unwrap_or_default());
    let color = now.color(vm, "shadowColor", Color([0; 4]));
    let shadow = (color.0[3] > 0).then(|| DropShadow {
        offset: ["shadowOffsetX", "shadowOffsetY"].map(|s| now.number(s, 0.0)),
        sigma: now.number("shadowBlur", 0.0) / 2.0,
        color,
    });
    let smooth = now.value("imageSmoothingEnabled") != Value::FALSE;
    let Some(canvas) = pixels::change(vm, n, foreign) else {
        return Ok(());
    };
    let base = canvas.base();
    let ink = match fill {
        Fill::Color(c) => Ink::Color(c),
        Fill::Shades(g) => Ink::Gradient(g.borrow().clone()),
        Fill::Tiles(s, r, t) => Ink::Pattern(s, r, t),
    };
    let look = Look {
        ink,
        alpha: now.number("globalAlpha", 1.0),
        place: place.post_concat(base),
        blend,
        cut: now.cut.clone(),
        shadow,
        smooth,
    };
    // On one that is kept smaller all is where it is on that.
    let own = |p: Path| match base.is_identity() {
        true => Some(p),
        false => p.transform(base),
    };
    let bytes = canvas.drawn();
    match drawn {
        Drawn::Fill(p, rule) => {
            if let Some(p) = own(p) {
                canvas.draw(What::Fill(p, rule), look);
            }
        }
        Drawn::Stroke(p, line) => {
            if let Some(p) = own(p) {
                canvas.draw(What::Stroke(p, line), look);
            }
        }
        Drawn::Stamp(s, from, to) => canvas.draw(What::Stamp(s, from, to), look),
    }
    // One call may take as long as thousands of others, so that the time that a
    // script has is looked at more often.
    vm.tick_by(bytes / 1024)
}

/// `clearRect`, `fillRect` and `strokeRect`.
pub fn rect(vm: &mut Vm, c: &Call) -> Res<Value> {
    this(vm, c)?;
    let n = numbers::<4>(vm, c)?;
    let x = this(vm, c)?;
    let (node, now) = (x.node, x.now.clone());
    if n.iter().any(|x| !x.is_finite()) {
        return Ok(Value::UNDEFINED);
    }
    let mut trace = Trace::default();
    trace.rect(&now.place, n);
    let place = flat(&now.place);
    match (c.data, trace.path()) {
        (0, _) => {
            if let Some(canvas) = pixels::change(vm, node, false) {
                let place = place.post_concat(canvas.base());
                canvas.wipe(&place, n.map(|x| x as f32), now.cut.clone());
            }
        }
        (1, Some(p)) => {
            let fill = Drawn::Fill(p, FillRule::Winding);
            put(vm, node, &now, "fillStyle", place, false, fill)?;
        }
        (_, Some(p)) => {
            let line = Drawn::Stroke(p, now.line(vm));
            put(vm, node, &now, "strokeStyle", place, false, line)?;
        }
        _ => {}
    }
    Ok(Value::UNDEFINED)
}
/// The path a call names first, or that of the context, and what comes after.
fn path_of(vm: &mut Vm, c: &Call) -> Res<(Option<Path>, usize)> {
    let v = c.arg(vm, 0);
    if let Some(t) = vm.host_data::<Trace>(v) {
        return Ok((t.path(), 1));
    }
    Ok((this(vm, c)?.trace.path(), 0))
}
fn rule_of(vm: &mut Vm, v: Value) -> Res<FillRule> {
    if v.is_undefined() {
        return Ok(FillRule::Winding);
    }
    match &*vm.to_text(v)? {
        "nonzero" => Ok(FillRule::Winding),
        "evenodd" => Ok(FillRule::EvenOdd),
        _ => Err(vm.type_error("This is not a rule for filling.")),
    }
}
/// `fill`, `stroke` and `clip`.
pub fn path(vm: &mut Vm, c: &Call) -> Res<Value> {
    this(vm, c)?;
    let (path, own) = path_of(vm, c)?;
    let v = c.arg(vm, own);
    let rule = match c.data {
        1 => FillRule::Winding,
        _ => rule_of(vm, v)?,
    };
    let x = this(vm, c)?;
    let (node, now) = (x.node, x.now.clone());
    // One that is an object goes along with what is drawn.
    let place = flat(&now.place);
    let path = match own {
        1 => path.and_then(|p| p.transform(place)),
        _ => path,
    };
    match (c.data, path) {
        (0, Some(p)) => {
            let fill = Drawn::Fill(p, rule);
            put(vm, node, &now, "fillStyle", place, false, fill)?;
        }
        (1, Some(p)) => {
            let line = Drawn::Stroke(p, now.line(vm));
            put(vm, node, &now, "strokeStyle", place, false, line)?;
        }
        (2, path) => {
            // Without a path nothing is seen of what comes.
            let cut = pixels::of(vm, node).map(|canvas| {
                let path = path.and_then(|p| p.transform(canvas.base()));
                Arc::new(canvas.cut(now.cut.as_deref(), path.as_ref(), rule))
            });
            let x = this(vm, c)?;
            x.now.cut = cut.or(x.now.cut.take());
        }
        _ => {}
    }
    Ok(Value::UNDEFINED)
}
/// `isPointInPath` and `isPointInStroke`.
pub fn is_in_path(vm: &mut Vm, c: &Call) -> Res<Value> {
    this(vm, c)?;
    let (path, own) = path_of(vm, c)?;
    need(vm, c, own + 2)?;
    let mut p = [0.0; 2];
    for (i, p) in p.iter_mut().enumerate() {
        let v = c.arg(vm, own + i);
        *p = vm.to_number(v)?;
    }
    let v = c.arg(vm, own + 2);
    let rule = match c.data {
        1 => FillRule::Winding,
        _ => rule_of(vm, v)?,
    };
    let now = this(vm, c)?.now.clone();
    let place = flat(&now.place);
    let path = match own {
        1 => path.and_then(|p| p.transform(place)),
        _ => path,
    };
    let Some(path) = path.filter(|_| p.iter().all(|x| x.is_finite())) else {
        return Ok(Value::FALSE);
    };
    let line = (c.data == 1).then(|| now.line(vm));
    let line = line.as_ref().map(|l| (l, &place));
    let p = p.map(|x| x as f32);
    Ok(Value::bool(canvas::holds(&path, line, rule, p)))
}

/// The letters of a text as the state says.
pub fn words(vm: &mut Vm, now: &State, text: &str) -> Option<Words> {
    let font = now.text(vm, "font").unwrap_or_default();
    let mut room = [0.0; 2];
    for (room, name) in room.iter_mut().zip(["letterSpacing", "wordSpacing"]) {
        let text = now.text(vm, name).unwrap_or_default();
        let size = crate::svg::number(&text);
        let size = size.and_then(|(n, unit)| Some(n * crate::svg::dots(unit, 10.0, 0.0)?));
        *room = size.unwrap_or(0.0) as f32;
    }
    let leftward = match now.text(vm, "direction").as_deref() {
        Some("rtl") => Some(true),
        Some("ltr") => Some(false),
        _ => None,
    };
    // All that parts words is as wide as a space.
    let text = text.replace(['\t', '\n', '\r', '\x0C'], " ");
    fonts::words(vm, &font, &text, room, leftward)
}
/// `fillText` and `strokeText`.
pub fn text(vm: &mut Vm, c: &Call) -> Res<Value> {
    this(vm, c)?;
    need(vm, c, 3)?;
    let v = c.arg(vm, 0);
    let text = vm.to_text(v)?.to_string();
    let mut n = [0.0, 0.0, f64::INFINITY];
    for (i, n) in n.iter_mut().enumerate() {
        let v = c.arg(vm, i + 1);
        if i < 2 || !v.is_undefined() {
            *n = vm.to_number(v)?;
        }
    }
    let [x, y, most] = n;
    let context = this(vm, c)?;
    let (node, now) = (context.node, context.now.clone());
    if !x.is_finite() || !y.is_finite() || most.is_nan() || most <= 0.0 {
        return Ok(Value::UNDEFINED);
    }
    let Some(w) = words(vm, &now, &text) else {
        return Ok(Value::UNDEFINED);
    };
    let leftward = now.text(vm, "direction").as_deref() == Some("rtl");
    let part = match now.text(vm, "textAlign").as_deref() {
        Some("center") => 0.5,
        Some("right") => 1.0,
        Some("end") if !leftward => 1.0,
        None | Some("start") if leftward => 1.0,
        _ => 0.0,
    };
    // The top and the bottom are those of a square as high as the font is
    // large, which most letters are a little less high than.
    let top = w.size * w.ascent / (w.ascent + w.descent).max(1e-3);
    let down = match now.text(vm, "textBaseline").as_deref() {
        Some("top") => top,
        Some("hanging") => w.ascent * 0.8,
        Some("middle") => top - w.size / 2.0,
        Some("bottom") => top - w.size,
        Some("ideographic") => -w.descent,
        _ => 0.0,
    };
    // One that is too wide is pressed together.
    let press = (most as f32 / w.width.max(1e-3)).min(1.0);
    let place = flat(&now.place);
    let letters = Transform::from_scale(press, 1.0)
        .post_translate(x as f32 - w.width * press * part, y as f32 + down)
        .post_concat(place);
    let by = letters
        .sx
        .hypot(letters.ky)
        .max(letters.kx.hypot(letters.sy));
    let (pictures, runs) = match c.data {
        0 => w.book.apart(&w.runs, by),
        _ => (Vec::new(), w.runs),
    };
    for (image, to) in &pictures {
        let size = image.size.map(|n| n as f32);
        if let Some(stamp) = Stamp::new(image, size) {
            let to = [to.at[0], to.at[1], to.size[0], to.size[1]];
            let drawn = Drawn::Stamp(Arc::new(stamp), [0.0, 0.0, size[0], size[1]], to);
            put(vm, node, &now, "fillStyle", letters, false, drawn)?;
        }
    }
    if let Some(p) = canvas::letters(&w.book, &runs, &letters) {
        let (name, drawn) = match c.data {
            0 => ("fillStyle", Drawn::Fill(p, FillRule::Winding)),
            _ => ("strokeStyle", Drawn::Stroke(p, now.line(vm))),
        };
        put(vm, node, &now, name, place, false, drawn)?;
    }
    Ok(Value::UNDEFINED)
}

/// What can be drawn: an element, or a picture that a script holds.
pub enum Source {
    Node(NodeId),
    Bits(Bits),
}
/// What a film shows is not known here.
pub fn source(vm: &mut Vm, v: Value) -> Res<Source> {
    let held = bitmap::bits(vm, v).map(|b| b.map(Source::Bits));
    let held = held.or_else(|| offscreen::element(vm, v).map(|n| n.map(Source::Node)));
    if let Some(held) = held {
        let words = "The picture was closed or handed over.";
        return held.ok_or_else(|| dom_error(vm, "InvalidStateError", words));
    }
    let known = ["img", "canvas", "video", "image"];
    let n = conv::as_node(vm, v);
    let dom = &page(vm).dom;
    let tag = n.and_then(|n| dom.element(n));
    match n.filter(|_| tag.is_some_and(|e| known.contains(&&*e.name.local))) {
        Some(n) => Ok(Source::Node(n)),
        None => Err(vm.type_error("This is not a picture.")),
    }
}
/// The size of what an element shows, `None` for one that shows nothing yet.
pub fn size_of(vm: &mut Vm, n: NodeId) -> Option<[u32; 2]> {
    let p = page(vm);
    match p.dom.is_html(n, &kobo_dom::local_name!("canvas")) {
        true => Some(pixels::size(p, n)),
        false => crate::image::natural_size(p, n).map(|s| s.0),
    }
}
/// The pixels of it, and whether they are of another site.
fn stamp(vm: &mut Vm, from: &Source, scale: [f32; 2]) -> Option<(Arc<Stamp>, bool)> {
    match from {
        Source::Node(n) => pixels::stamp(vm, *n, scale),
        Source::Bits(b) => Some((b.held.as_ref()?.stamp().clone(), b.foreign)),
    }
}
/// `drawImage`
pub fn picture(vm: &mut Vm, c: &Call) -> Res<Value> {
    this(vm, c)?;
    need(vm, c, 3)?;
    let v = c.arg(vm, 0);
    let from = source(vm, v)?;
    let many = match c.argc {
        3 | 4 => 2,
        5..=8 => 4,
        _ => 8,
    };
    let mut n = [0.0; 8];
    for (i, n) in n.iter_mut().enumerate().take(many) {
        let v = c.arg(vm, i + 1);
        *n = vm.to_number(v)?;
    }
    if n.iter().any(|x| !x.is_finite()) {
        return Ok(Value::UNDEFINED);
    }
    let x = this(vm, c)?;
    let (node, now) = (x.node, x.now.clone());
    let place = flat(&now.place);
    let size = match &from {
        Source::Node(n) => size_of(vm, *n),
        Source::Bits(b) => Some(b.size),
    };
    let Some(size) = size.map(|s| s.map(|x| x as f32)) else {
        return Ok(Value::UNDEFINED);
    };
    let n = n.map(|x| x as f32);
    let (part, to) = match many {
        2 => ([0.0, 0.0, size[0], size[1]], [n[0], n[1], size[0], size[1]]),
        4 => ([0.0, 0.0, size[0], size[1]], [n[0], n[1], n[2], n[3]]),
        _ => ([n[0], n[1], n[2], n[3]], [n[4], n[5], n[6], n[7]]),
    };
    let Some((part, to)) = within(part, to, size) else {
        return Ok(Value::UNDEFINED);
    };
    let scale = [
        to[2] / part[2] * place.sx.hypot(place.ky),
        to[3] / part[3] * place.kx.hypot(place.sy),
    ];
    if let Some((stamp, foreign)) = stamp(vm, &from, scale) {
        let drawn = Drawn::Stamp(stamp, part, to);
        put(vm, node, &now, "fillStyle", place, foreign, drawn)?;
    }
    Ok(Value::UNDEFINED)
}
/// The part of a picture that there is, and where that goes. Sizes below 0
/// name the same rectangle from its other side.
pub fn within(from: [f32; 4], to: [f32; 4], size: [f32; 2]) -> Option<([f32; 4], [f32; 4])> {
    let right = |r: [f32; 4]| {
        let [x, y, w, h] = r;
        [x.min(x + w), y.min(y + h), w.abs(), h.abs()]
    };
    let (from, to) = (right(from), right(to));
    let (mut a, mut b) = (from, to);
    for i in 0..2 {
        let first = from[i].max(0.0);
        let last = (from[i] + from[i + 2]).min(size[i]);
        // Nothing is left of it, or there was nothing to begin with.
        if last <= first || to[i + 2] <= 0.0 {
            return None;
        }
        let by = to[i + 2] / from[i + 2];
        (a[i], a[i + 2]) = (first, last - first);
        (b[i], b[i + 2]) = (to[i] + (first - from[i]) * by, (last - first) * by);
    }
    Some((a, b))
}
/// `createPattern`
pub fn pattern(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (v, how) = (c.arg(vm, 0), c.arg(vm, 1));
    let from = source(vm, v)?;
    let how = match how.is_null() {
        true => String::new(),
        false => vm.to_text(how)?.to_string(),
    };
    let repeats = match &*how {
        "" | "repeat" => [true; 2],
        "repeat-x" => [true, false],
        "repeat-y" => [false, true],
        "no-repeat" => [false; 2],
        _ => {
            let words = "This is not a way to repeat a picture.";
            return Err(dom_error(vm, "SyntaxError", words));
        }
    };
    let Some((stamp, foreign)) = stamp(vm, &from, [1.0; 2]) else {
        return Ok(Value::NULL);
    };
    let tiles = Tiles {
        stamp,
        foreign,
        repeats,
        place: Transform::identity(),
    };
    Ok(new_object(vm, &PATTERN, tiles).into())
}

/// Throws for a canvas with something of another site on it.
pub fn may_be_read(vm: &mut Vm, n: NodeId) -> Res<()> {
    if !pixels::is_foreign(vm, n) {
        return Ok(());
    }
    let words = "Something from another site was drawn here.";
    Err(dom_error(vm, "SecurityError", words))
}
/// `getImageData`
pub fn read(vm: &mut Vm, c: &Call) -> Res<Value> {
    this(vm, c)?;
    let [x, y, w, h] = numbers::<4>(vm, c)?.map(|x| if x.is_finite() { x.trunc() } else { 0.0 });
    let node = this(vm, c)?.node;
    may_be_read(vm, node)?;
    let size = [w, h].map(|x| x.abs().min(f64::from(u32::MAX)) as u32);
    let at = [x.min(x + w), y.min(y + h)].map(|x| x as i64);
    let out = image_data(vm, size[0], size[1])?;
    let mark = vm.mark();
    vm.root(out);
    let mut bytes = vec![0; size[0] as usize * size[1] as usize * 4];
    if let Some(canvas) = pixels::of(vm, node) {
        canvas.read(at, size, &mut bytes);
    }
    let data = vm.host_data::<ImageData>(out).map(|d| d.data);
    if let Some(o) = data.and_then(|d| d.as_object()) {
        vm.write_bytes(o, &bytes);
    }
    vm.release(mark);
    Ok(out)
}
/// `putImageData`
pub fn write(vm: &mut Vm, c: &Call) -> Res<Value> {
    this(vm, c)?;
    need(vm, c, 3)?;
    let v = c.arg(vm, 0);
    let Some(d) = vm.host_data::<ImageData>(v) else {
        return Err(vm.type_error("This is not the data of a picture."));
    };
    let (width, height, data) = (d.width, d.height, d.data);
    let mut n = [0.0, 0.0, 0.0, 0.0, f64::from(width), f64::from(height)];
    let many = if c.argc >= 7 { 6 } else { 2 };
    for (i, n) in n.iter_mut().enumerate().take(many) {
        let v = c.arg(vm, i + 1);
        *n = vm.to_number(v)?.trunc();
    }
    let node = this(vm, c)?.node;
    let Some(bytes) = data.as_object().and_then(|o| vm.buffer_bytes(o)) else {
        return Ok(Value::UNDEFINED);
    };
    let bytes = bytes.to_vec();
    let [x, y, left, top, w, h] = n;
    let cut = |from: f64, size: f64, all: u32| {
        let (a, b) = (from.min(from + size), from.max(from + size));
        [a, b].map(|x| x.clamp(0.0, f64::from(all)) as u32)
    };
    let ([left, right], [top, bottom]) = (cut(left, w, width), cut(top, h, height));
    if let Some(canvas) = pixels::change(vm, node, false) {
        let part = [left, top, right, bottom];
        canvas.write([x as i64, y as i64], width, &bytes, part);
    }
    Ok(Value::UNDEFINED)
}
