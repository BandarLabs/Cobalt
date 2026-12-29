//! The context of a canvas.
//!
//! Everything is painted as soon as the script says so, on pixels of the
//! canvas's own, see [`pixels`]. The page then shows them like a picture.

pub mod bitmap;
mod draw;
pub mod offscreen;
mod path;
pub mod pixels;

use crate::cloning::{Cloner, Packed};
use crate::conv;
use crate::css::color::{self, Around, Rgba, BLACK};
use crate::css::matrix::{about, times, M, ONE};
use crate::error::dom_error;
use crate::idl::{
    construct, illegal_this, need, new_object, op, ro, rw, Attr, Interface, INTERFACE,
};
use crate::matrix::{self, plane};
use crate::page::page;
use kobo_dom::NodeId;
use kobo_js::data::{ElemKind, HostData, Kind};
use kobo_js::shape::attr;
use kobo_js::{Call, Marker, Res, Value, Vm};
use kobo_paint::canvas::{Cut, Gradient, Stamp, Transform, Way};
use kobo_paint::scene::Color as Seen;
use path::{Trace, PATH};
use std::any::Any;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

/// What may be put into a property of the context. Anything else is ignored.
#[derive(Clone, Copy)]
enum Fits {
    Number(f64, fn(f64) -> bool),
    Word(&'static [&'static str]),
    /// A color, or an object that paints.
    Paint(&'static str),
    Color(&'static str),
    Font,
    Text(&'static str),
    Truth,
}
use Fits::{Color, Font, Number, Paint, Text, Truth, Word};

static STATE: &[(&str, Fits)] = &[
    ("font", Font),
    ("fillStyle", Paint("#000000")),
    ("strokeStyle", Paint("#000000")),
    ("lineWidth", Number(1.0, |n| n > 0.0)),
    ("miterLimit", Number(10.0, |n| n > 0.0)),
    ("lineDashOffset", Number(0.0, |_| true)),
    ("globalAlpha", Number(1.0, |n| (0.0..=1.0).contains(&n))),
    ("shadowOffsetX", Number(0.0, |_| true)),
    ("shadowOffsetY", Number(0.0, |_| true)),
    ("shadowBlur", Number(0.0, |n| n >= 0.0)),
    ("shadowColor", Color("rgba(0, 0, 0, 0)")),
    ("lineCap", Word(&["butt", "round", "square"])),
    ("lineJoin", Word(&["miter", "round", "bevel"])),
    (
        "textAlign",
        Word(&["start", "end", "left", "right", "center"]),
    ),
    (
        "textBaseline",
        Word(&[
            "alphabetic",
            "top",
            "hanging",
            "middle",
            "ideographic",
            "bottom",
        ]),
    ),
    ("direction", Word(&["ltr", "rtl", "inherit"])),
    (
        "globalCompositeOperation",
        Word(&[
            "source-over",
            "source-in",
            "source-out",
            "source-atop",
            "destination-over",
            "destination-in",
            "destination-out",
            "destination-atop",
            "lighter",
            "copy",
            "xor",
            "multiply",
            "screen",
            "overlay",
            "darken",
            "lighten",
            "color-dodge",
            "color-burn",
            "hard-light",
            "soft-light",
            "difference",
            "exclusion",
            "hue",
            "saturation",
            "color",
            "luminosity",
        ]),
    ),
    ("imageSmoothingEnabled", Truth),
    ("imageSmoothingQuality", Word(&["low", "medium", "high"])),
    ("filter", Text("none")),
    ("letterSpacing", Text("0px")),
    ("wordSpacing", Text("0px")),
    ("lang", Text("inherit")),
    ("fontKerning", Word(&["auto", "normal", "none"])),
    (
        "fontStretch",
        Word(&[
            "normal",
            "ultra-condensed",
            "extra-condensed",
            "condensed",
            "semi-condensed",
            "semi-expanded",
            "expanded",
            "extra-expanded",
            "ultra-expanded",
        ]),
    ),
    (
        "fontVariantCaps",
        Word(&[
            "normal",
            "small-caps",
            "all-small-caps",
            "petite-caps",
            "all-petite-caps",
            "unicase",
            "titling-caps",
        ]),
    ),
    (
        "textRendering",
        Word(&[
            "auto",
            "optimizeSpeed",
            "optimizeLegibility",
            "geometricPrecision",
        ]),
    ),
];

#[derive(Clone)]
struct State {
    /// By place in the table. What was not set is undefined.
    set: Vec<Value>,
    place: M,
    dash: Vec<f64>,
    cut: Option<Arc<Cut>>,
}
impl State {
    fn new() -> State {
        State {
            set: vec![Value::UNDEFINED; STATE.len()],
            place: ONE,
            dash: Vec::new(),
            cut: None,
        }
    }
}
struct Context {
    canvas: Value,
    node: NodeId,
    /// Where it is on the canvas, whatever the place was changed to since.
    trace: Trace,
    now: State,
    saved: Vec<State>,
}
impl HostData for Context {
    fn weigh(&self) -> usize {
        (1 + self.saved.len()) * 400 + self.trace.weigh()
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        m.value(self.canvas);
        for s in self.saved.iter().chain([&self.now]) {
            s.set.iter().for_each(|&v| m.value(v));
        }
    }
}
impl Context {
    fn new(canvas: Value, node: NodeId) -> Context {
        Context {
            canvas,
            node,
            trace: Trace::default(),
            now: State::new(),
            saved: Vec::new(),
        }
    }
    fn reset(&mut self) {
        self.saved.clear();
        self.now = State::new();
        self.trace = Trace::default();
    }
}
/// How often a state may be saved without being taken back.
const MOST_SAVED: usize = 1000;

/// A gradient, which may get more colors after it was put to use.
struct Shades(Rc<RefCell<Gradient>>);
crate::idl::plain_data!(Shades);
struct Tiles {
    stamp: Arc<Stamp>,
    foreign: bool,
    repeats: [bool; 2],
    place: Transform,
}
crate::idl::plain_data!(Tiles);

fn this<'a>(vm: &'a mut Vm, c: &Call) -> Res<&'a mut Context> {
    if vm.host_data::<Context>(c.this).is_none() {
        return illegal_this(vm);
    }
    Ok(vm.host_data_mut::<Context>(c.this).expect("just looked"))
}
fn numbers<const N: usize>(vm: &mut Vm, c: &Call) -> Res<[f64; N]> {
    need(vm, c, N)?;
    let mut out = [0.0; N];
    for (i, n) in out.iter_mut().enumerate() {
        let v = c.arg(vm, i);
        *n = vm.to_number(v)?;
    }
    Ok(out)
}
/// Puts one more transformation in front of what is drawn.
fn move_by(vm: &mut Vm, c: &Call, m: M) -> Res<Value> {
    let now = &mut this(vm, c)?.now;
    if m.iter().all(|n| n.is_finite()) {
        now.place = times(&now.place, &m);
    }
    Ok(Value::UNDEFINED)
}

static CONTEXT: Interface = Interface {
    name: "CanvasRenderingContext2D",
    ..DRAWS
};
static OFF_CONTEXT: Interface = Interface {
    name: "OffscreenCanvasRenderingContext2D",
    ..DRAWS
};
/// What both kinds of contexts can do.
const DRAWS: Interface = Interface {
    attrs: &[ro("canvas", |vm, c| Ok(this(vm, c)?.canvas))],
    methods: &[
        op("getContextAttributes", 0, |vm, c| {
            this(vm, c)?;
            let color = vm.new_str("srgb");
            let all = [
                ("alpha", Value::TRUE),
                ("colorSpace", color),
                ("desynchronized", Value::FALSE),
                ("willReadFrequently", Value::FALSE),
            ];
            Ok(conv::dict(vm, &all).into())
        }),
        op("save", 0, |vm, c| {
            let x = this(vm, c)?;
            if x.saved.len() < MOST_SAVED {
                x.saved.push(x.now.clone());
            }
            Ok(Value::UNDEFINED)
        }),
        op("restore", 0, |vm, c| {
            let x = this(vm, c)?;
            if let Some(s) = x.saved.pop() {
                x.now = s;
            }
            Ok(Value::UNDEFINED)
        }),
        op("reset", 0, |vm, c| {
            let n = this(vm, c)?.node;
            pixels::clear(vm, n);
            this(vm, c)?.reset();
            Ok(Value::UNDEFINED)
        }),
        op("isContextLost", 0, |vm, c| {
            this(vm, c).map(|_| Value::FALSE)
        }),
        op("scale", 2, |vm, c| {
            let [x, y] = numbers(vm, c)?;
            move_by(vm, c, plane([x, 0.0, 0.0, y, 0.0, 0.0]))
        }),
        op("rotate", 1, |vm, c| {
            let [turn] = numbers(vm, c)?;
            move_by(vm, c, about(0.0, 0.0, 1.0, turn.to_degrees()))
        }),
        op("translate", 2, |vm, c| {
            let [x, y] = numbers(vm, c)?;
            move_by(vm, c, plane([1.0, 0.0, 0.0, 1.0, x, y]))
        }),
        op("transform", 6, |vm, c| {
            let n = numbers::<6>(vm, c)?;
            move_by(vm, c, plane(n))
        }),
        op("getTransform", 0, |vm, c| {
            let m = this(vm, c)?.now.place;
            Ok(matrix::object(vm, m, Value::UNDEFINED))
        }),
        op("setTransform", 0, |vm, c| {
            this(vm, c)?;
            let m = if c.argc >= 6 {
                plane(numbers::<6>(vm, c)?)
            } else {
                let v = c.arg(vm, 0);
                matrix::from_dict(vm, v)?.0
            };
            if m.iter().all(|n| n.is_finite()) {
                this(vm, c)?.now.place = m;
            }
            Ok(Value::UNDEFINED)
        }),
        op("resetTransform", 0, |vm, c| {
            this(vm, c)?.now.place = ONE;
            Ok(Value::UNDEFINED)
        }),
        op("createLinearGradient", 4, gradient::<4>),
        op("createRadialGradient", 6, gradient::<6>),
        op("createConicGradient", 3, gradient::<3>),
        op("createPattern", 2, |vm, c| {
            this(vm, c)?;
            need(vm, c, 2)?;
            draw::pattern(vm, c)
        }),
        op("setLineDash", 1, |vm, c| {
            this(vm, c)?;
            let v = c.arg(vm, 0);
            let mut dash = Vec::new();
            for v in conv::sequence(vm, v)? {
                dash.push(vm.to_number(v)?);
            }
            if dash.iter().all(|n| n.is_finite() && *n >= 0.0) {
                if dash.len() % 2 == 1 {
                    dash.extend_from_within(..);
                }
                this(vm, c)?.now.dash = dash;
            }
            Ok(Value::UNDEFINED)
        }),
        op("getLineDash", 0, |vm, c| {
            let all = this(vm, c)?
                .now
                .dash
                .iter()
                .map(|&n| Value::num(n))
                .collect();
            Ok(vm.new_array(all).into())
        }),
        op("measureText", 1, |vm, c| {
            need(vm, c, 1)?;
            let v = c.arg(vm, 0);
            let text = vm.to_text(v)?.to_string();
            let now = this(vm, c)?.now.clone();
            let font = now.text(vm, "font").unwrap_or_default();
            let size = size_of(&font);
            // The canvas text preparation algorithm treats tabs and line
            // endings as individual spaces. The default spacing needs only
            // measurement, without constructing a second set of glyph runs.
            let text = if text.contains(['\t', '\n', '\r', '\x0C']) {
                text.replace(['\t', '\n', '\r', '\x0C'], " ")
            } else {
                text
            };
            let mut m =
                crate::fonts::measure(vm, &font, &text).unwrap_or_else(|| measured(&text, size));
            let spaced = ["letterSpacing", "wordSpacing"]
                .iter()
                .any(|name| now.text(vm, name).is_some_and(|s| s != "0px" && s != "0"));
            if spaced {
                if let Some(words) = draw::words(vm, &now, &text) {
                    let wide = f64::from(words.width);
                    m[2] += wide - m[0];
                    m[0] = wide;
                }
            }
            let [part, down] =
                draw::anchor(vm, &now, size as f32, m[5] as f32, m[6] as f32).map(f64::from);
            let [width, left, right, up, below, ascent, descent] = m;
            let top = size * ascent / (ascent + descent).max(1e-3);
            let shift = part * width;
            let m = Metrics([
                width,
                left + shift,
                right - shift,
                up - down,
                below + down,
                ascent - down,
                descent + down,
                top - down,
                size - top + down,
                ascent * 0.8 - down,
                -down,
                -descent - down,
            ]);
            Ok(new_object(vm, &METRICS, m).into())
        }),
        op("createImageData", 1, |vm, c| {
            this(vm, c)?;
            let v = c.arg(vm, 0);
            let size = vm.host_data::<ImageData>(v).map(|d| (d.width, d.height));
            let (w, h) = match size {
                Some(s) => s,
                None => {
                    let [w, h] = numbers(vm, c)?;
                    (w.abs() as u32, h.abs() as u32)
                }
            };
            image_data(vm, w, h)
        }),
        op("getImageData", 4, draw::read),
        op("putImageData", 3, draw::write),
        op("isPointInPath", 2, draw::is_in_path),
        op("isPointInStroke", 2, draw::is_in_path).with(1),
        op("clearRect", 4, draw::rect).with(0),
        op("fillRect", 4, draw::rect).with(1),
        op("strokeRect", 4, draw::rect).with(2),
        op("beginPath", 0, |vm, c| {
            this(vm, c)?.trace = Trace::default();
            Ok(Value::UNDEFINED)
        }),
        op("closePath", 0, |vm, c| {
            path::close(&mut this(vm, c)?.trace);
            Ok(Value::UNDEFINED)
        }),
        op("fill", 0, draw::path).with(0),
        op("stroke", 0, draw::path).with(1),
        op("clip", 0, draw::path).with(2),
        op("drawFocusIfNeeded", 1, |vm, c| {
            this(vm, c)?;
            need(vm, c, 1)?;
            Ok(Value::UNDEFINED)
        }),
        op("fillText", 3, draw::text).with(0),
        op("strokeText", 3, draw::text).with(1),
        op("drawImage", 3, draw::picture),
        op("moveTo", 2, step).with(0),
        op("lineTo", 2, step).with(1),
        op("quadraticCurveTo", 4, step).with(2),
        op("bezierCurveTo", 6, step).with(3),
        op("arcTo", 5, step).with(4),
        op("rect", 4, step).with(5),
        op("arc", 5, step).with(6),
        op("ellipse", 7, step).with(7),
        op("roundRect", 4, step).with(8),
    ],
    setup: Some(|vm, _, proto, _| {
        let all: Vec<Attr> = (0..STATE.len())
            .map(|i| rw(STATE[i].0, get, set).with(i as u32))
            .collect();
        crate::idl::members(vm, proto, &all, &[]);
    }),
    ..INTERFACE
};
fn step(vm: &mut Vm, c: &Call) -> Res<Value> {
    let place = this(vm, c)?.now.place;
    path::step(vm, c, &place, |vm, v| {
        &mut vm.host_data_mut::<Context>(v).expect("just looked").trace
    })
}
fn get(vm: &mut Vm, c: &Call) -> Res<Value> {
    let v = this(vm, c)?.now.set[c.data as usize];
    if !v.is_undefined() {
        return Ok(v);
    }
    Ok(match STATE[c.data as usize].1 {
        Number(n, _) => Value::num(n),
        Truth => Value::TRUE,
        Font => vm.new_str("10px sans-serif"),
        Word(all) => vm.new_str(all[0]),
        Paint(s) | Color(s) | Text(s) => vm.new_str(s),
    })
}
fn set(vm: &mut Vm, c: &Call) -> Res<Value> {
    this(vm, c)?;
    let v = c.arg(vm, 0);
    let fits = STATE[c.data as usize].1;
    let paints = vm.host_data::<Shades>(v).is_some() || vm.host_data::<Tiles>(v).is_some();
    let new = match fits {
        Number(_, right) => {
            let n = vm.to_number(v)?;
            (n.is_finite() && right(n)).then(|| Value::num(n))
        }
        Truth => Some(Value::bool(vm.truthy(v))),
        Paint(_) if paints => Some(v),
        Paint(_) | Color(_) => {
            let text = vm.to_text(v)?;
            known(&text).0.map(|t| vm.new_str(&t))
        }
        Word(all) => {
            let text = vm.to_text(v)?;
            let known = all.iter().find(|w| **w == &*text);
            known.map(|w| vm.new_str(w))
        }
        Font => {
            let text = vm.to_text(v)?;
            let text = text.trim();
            size(text).map(|_| vm.new_str(text))
        }
        Text(_) => {
            let text = vm.to_text(v)?;
            Some(vm.new_str(&text))
        }
    };
    if let Some(v) = new {
        this(vm, c)?.now.set[c.data as usize] = v;
    }
    Ok(Value::UNDEFINED)
}
/// How the context tells a color that a script has named, and the color. A
/// chart has a handful of them and sets one before each shape.
fn known(text: &str) -> (Option<Rc<str>>, Option<Seen>) {
    type Colors = HashMap<Box<str>, (Option<Rc<str>>, Option<Seen>)>;
    thread_local! {
        static ALL: RefCell<Colors> = RefCell::default();
    }
    ALL.with_borrow_mut(|all| {
        if let Some(c) = all.get(text) {
            return c.clone();
        }
        // One that moves from color to color names new ones without end.
        if all.len() >= 256 {
            all.clear();
        }
        let made = (shown(text).map(Rc::from), crate::scene::read::color(text));
        if text.len() <= 64 {
            all.insert(text.into(), made.clone());
        }
        made
    })
}
/// A color as the context tells it: with six digits when nothing shines
/// through.
fn shown(s: &str) -> Option<String> {
    let around = Around {
        current: BLACK,
        dark: false,
    };
    let c: Rgba = color::parse(s.trim())?.resolve(&around)?;
    let text = c.write();
    let parts = text.strip_prefix("rgb(").and_then(|t| t.strip_suffix(')'));
    let whole: Option<Vec<u8>> =
        parts.map(|p| p.split(", ").filter_map(|n| n.parse().ok()).collect());
    Some(match whole.as_deref() {
        Some([r, g, b]) => format!("#{r:02x}{g:02x}{b:02x}"),
        _ => text,
    })
}
/// The size a font is asked for in, if the text names one.
fn size(font: &str) -> Option<f64> {
    let words = || font.split_ascii_whitespace();
    let at = words().position(|w| {
        w.starts_with(|c: char| c.is_ascii_digit() || c == '.') && {
            let end = w.trim_start_matches(|c: char| c.is_ascii_digit() || c == '.');
            !end.is_empty()
        }
    })?;
    words().nth(at + 1)?;
    let word = words().nth(at)?.split('/').next()?;
    let (n, unit) = crate::svg::number(word)?;
    let whole = if unit == "%" { 10.0 } else { 0.0 };
    Some(n * crate::svg::dots(unit, 10.0, whole)?)
}
fn size_of(font: &str) -> f64 {
    size(font).unwrap_or(10.0)
}

fn gradient<const N: usize>(vm: &mut Vm, c: &Call) -> Res<Value> {
    this(vm, c)?;
    let n = numbers::<N>(vm, c)?;
    if n.iter().any(|n| !n.is_finite()) {
        return Err(vm.type_error("The number is not finite."));
    }
    let n = n.map(|x| x as f32);
    let way = match n[..] {
        [a, b, c, d] => Way::Linear([a, b, c, d]),
        [x, y, r, a, b, s] if r < 0.0 || s < 0.0 => {
            let _ = (x, y, a, b);
            let words = "A radius is not less than 0.";
            return Err(dom_error(vm, "IndexSizeError", words));
        }
        [x, y, r, a, b, s] => Way::Radial([x, y, r, a, b, s]),
        // The angle comes first here.
        [angle, x, y] => Way::Conic([x, y, angle]),
        _ => return Ok(Value::UNDEFINED),
    };
    let stops = Vec::new();
    let g = Rc::new(RefCell::new(Gradient { way, stops }));
    Ok(new_object(vm, &GRADIENT, Shades(g)).into())
}
/// More colors than this a gradient does not get.
const MOST_STOPS: usize = 1000;
static GRADIENT: Interface = Interface {
    name: "CanvasGradient",
    methods: &[op("addColorStop", 2, |vm, c| {
        let Some(g) = vm.host_data::<Shades>(c.this).map(|s| s.0.clone()) else {
            return illegal_this(vm);
        };
        need(vm, c, 2)?;
        let (at, color) = (c.arg(vm, 0), c.arg(vm, 1));
        let at = conv::double(vm, at)?;
        let color = vm.to_text(color)?;
        if !(0.0..=1.0).contains(&at) {
            return Err(dom_error(
                vm,
                "IndexSizeError",
                "The offset is from 0 to 1.",
            ));
        }
        let color = shown(&color).and_then(|t| crate::scene::read::color(&t));
        let Some(color) = color else {
            return Err(dom_error(vm, "SyntaxError", "This is not a color."));
        };
        let stops = &mut g.borrow_mut().stops;
        if stops.len() < MOST_STOPS {
            let at = at as f32;
            // One at the same place comes after those that are there.
            stops.insert(stops.partition_point(|s| s.0 <= at), (at, color));
        }
        Ok(Value::UNDEFINED)
    })],
    ..INTERFACE
};
static PATTERN: Interface = Interface {
    name: "CanvasPattern",
    methods: &[op("setTransform", 0, |vm, c| {
        if vm.host_data::<Tiles>(c.this).is_none() {
            return illegal_this(vm);
        }
        let v = c.arg(vm, 0);
        let m = matrix::from_dict(vm, v)?.0;
        if let Some(t) = vm.host_data_mut::<Tiles>(c.this) {
            if m.iter().all(|n| n.is_finite()) {
                t.place = path::flat(&m);
            }
        }
        Ok(Value::UNDEFINED)
    })],
    ..INTERFACE
};

// ---- How wide text is ----

/// The width, then how far the letters reach to the left, to the right, up and
/// down, and how high the font is above and below the line.
struct Metrics([f64; 12]);
crate::idl::plain_data!(Metrics);
/// Letters are taken to be half as wide as the font is high, and those of the
/// scripts of East Asia as wide as that.
fn measured(text: &str, size: f64) -> [f64; 7] {
    let each = |c: char| match c as u32 {
        0x1100..=0x11ff | 0x2e80..=0x9fff | 0xac00..=0xd7af | 0xf900..=0xfaff => 1.0,
        0xff00..=0xff60 | 0x1f000..=0x3ffff => 1.0,
        _ => 0.5,
    };
    let wide = size * text.chars().map(each).sum::<f64>();
    let high = if wide > 0.0 { size } else { 0.0 };
    [
        wide,
        0.0,
        wide,
        high * 0.7,
        high * 0.2,
        size * 0.9,
        size * 0.2,
    ]
}
fn metric(vm: &mut Vm, c: &Call) -> Res<Value> {
    match vm.host_data::<Metrics>(c.this) {
        Some(m) if c.data < 12 => Ok(Value::num(m.0[c.data as usize])),
        Some(_) => Ok(Value::int(0)),
        None => illegal_this(vm),
    }
}
static METRICS: Interface = Interface {
    name: "TextMetrics",
    attrs: &[
        ro("width", metric).with(0),
        ro("actualBoundingBoxLeft", metric).with(1),
        ro("actualBoundingBoxRight", metric).with(2),
        ro("actualBoundingBoxAscent", metric).with(3),
        ro("actualBoundingBoxDescent", metric).with(4),
        ro("fontBoundingBoxAscent", metric).with(5),
        ro("fontBoundingBoxDescent", metric).with(6),
        ro("emHeightAscent", metric).with(7),
        ro("emHeightDescent", metric).with(8),
        ro("hangingBaseline", metric).with(9),
        ro("alphabeticBaseline", metric).with(10),
        ro("ideographicBaseline", metric).with(11),
    ],
    ..INTERFACE
};

// ---- Points ----

struct ImageData {
    width: u32,
    height: u32,
    data: Value,
}
impl HostData for ImageData {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        m.value(self.data);
    }
}
fn points(vm: &mut Vm, width: u32, height: u32) -> Res<ImageData> {
    if width == 0 || height == 0 {
        return Err(dom_error(
            vm,
            "IndexSizeError",
            "A picture has a width and a height.",
        ));
    }
    let many = (width as usize)
        .saturating_mul(height as usize)
        .saturating_mul(4);
    let data = vm.new_typed(ElemKind::U8Clamped, many)?.into();
    vm.root(data);
    Ok(ImageData {
        width,
        height,
        data,
    })
}
fn image_data(vm: &mut Vm, width: u32, height: u32) -> Res<Value> {
    let d = points(vm, width, height)?;
    Ok(new_object(vm, &IMAGE_DATA, d).into())
}
fn this_data<'a>(vm: &'a mut Vm, c: &Call) -> Res<&'a mut ImageData> {
    if vm.host_data::<ImageData>(c.this).is_none() {
        return illegal_this(vm);
    }
    Ok(vm.host_data_mut::<ImageData>(c.this).expect("just looked"))
}
/// The points of a picture in a message, by its width.
struct PackedPoints(u32, Vec<u8>);
pub static CLONER: Cloner = Cloner {
    pack: |vm, o| {
        let Some(d) = vm.host_data::<ImageData>(o.into()) else {
            return Ok(None);
        };
        let (width, data) = (d.width, d.data);
        let Some(bytes) = data.as_object().and_then(|o| vm.buffer_bytes(o)) else {
            return Ok(None);
        };
        let p: Packed = Rc::new(PackedPoints(width, bytes.to_vec()));
        Ok(Some(p))
    },
    unpack: |vm, p| {
        let Some(PackedPoints(width, bytes)) = p.downcast_ref::<PackedPoints>() else {
            return Ok(None);
        };
        let height = (bytes.len() / 4) as u32 / width;
        let v = image_data(vm, *width, height)?;
        vm.root(v);
        let data = vm.host_data::<ImageData>(v).map(|d| d.data);
        if let Some(o) = data.and_then(|d| d.as_object()) {
            vm.write_bytes(o, bytes);
        }
        Ok(Some(v))
    },
};
pub static IMAGE_DATA: Interface = Interface {
    name: "ImageData",
    make: Some((2, |vm, c| {
        need(vm, c, 2)?;
        let (first, second, third) = (c.arg(vm, 0), c.arg(vm, 1), c.arg(vm, 2));
        let given = first.as_object().map(|o| &vm.heap.head(o).kind);
        let clamped = matches!(given, Some(Kind::Typed(t)) if t.kind == ElemKind::U8Clamped);
        let data = if clamped {
            let key = vm.intern("length");
            let long = vm.get(first.as_object().expect("an array"), key)?;
            let long = long.as_num().unwrap_or(0.0) as u32;
            let width = conv::unsigned_long(vm, second)?;
            let height = long / 4 / width.max(1);
            if long == 0 || long % 4 != 0 {
                return Err(dom_error(
                    vm,
                    "InvalidStateError",
                    "A point takes four numbers.",
                ));
            }
            let told = match third.is_undefined() {
                true => height,
                false => conv::unsigned_long(vm, third)?,
            };
            if width == 0 || long / 4 % width != 0 || told != height {
                return Err(dom_error(
                    vm,
                    "IndexSizeError",
                    "The points do not fill the picture.",
                ));
            }
            ImageData {
                width,
                height,
                data: first,
            }
        } else {
            let width = conv::unsigned_long(vm, first)?;
            let height = conv::unsigned_long(vm, second)?;
            points(vm, width, height)?
        };
        construct(vm, c, &IMAGE_DATA, data)
    })),
    attrs: &[
        ro("width", |vm, c| {
            Ok(Value::from_u32(this_data(vm, c)?.width))
        }),
        ro("height", |vm, c| {
            Ok(Value::from_u32(this_data(vm, c)?.height))
        }),
        ro("data", |vm, c| Ok(this_data(vm, c)?.data)),
        ro("colorSpace", |vm, c| {
            this_data(vm, c)?;
            Ok(vm.new_str("srgb"))
        }),
    ],
    ..INTERFACE
};

pub fn install(vm: &mut Vm) {
    crate::idl::install(vm, &CONTEXT);
    install_in_worker(vm);
}
/// All that does not need an element.
pub fn install_in_worker(vm: &mut Vm) {
    let all = [
        &OFF_CONTEXT,
        &GRADIENT,
        &PATTERN,
        &PATH,
        &METRICS,
        &IMAGE_DATA,
        &bitmap::IMAGE_BITMAP,
        &offscreen::OFFSCREEN,
    ];
    for i in all {
        crate::idl::install(vm, i);
    }
    let g = vm.global;
    crate::idl::members(vm, g, &[], bitmap::MAKE);
}
/// The context of a canvas, which is the same one each time.
pub fn context(vm: &mut Vm, canvas: Value) -> Res<Value> {
    let o = canvas.as_object().expect("an element");
    let slot = page(vm).slots.context;
    if let Some(v) = vm.own_data(o, slot) {
        if offscreen::context_of(vm, v).is_some() {
            let words = "The drawing on this canvas was handed to another one.";
            return Err(dom_error(vm, "InvalidStateError", words));
        }
        return Ok(v);
    }
    let node = conv::node(vm, canvas)?;
    let data = Context::new(canvas, node);
    let v = new_object(vm, &CONTEXT, data).into();
    vm.root(v);
    vm.put_new(o, slot, v, attr::HIDDEN);
    Ok(v)
}

/// `width` or `height` was set, which begins everything anew, even if it was
/// the same before.
pub fn resized(vm: &mut Vm, n: NodeId) {
    pixels::clear(vm, n);
    let slot = page(vm).slots.context;
    let known = page(vm).wrapper(n).and_then(|o| vm.own_data(o, slot));
    let Some(v) = known else { return };
    let v = offscreen::context_of(vm, v).unwrap_or(v);
    if let Some(x) = vm.host_data_mut::<Context>(v) {
        x.reset();
    }
}
/// `toDataURL`: the file with its picture, written out as an address.
pub fn address(vm: &mut Vm, n: NodeId, kind: Value, quality: Value) -> Res<Value> {
    let Some((file, kind)) = file(vm, n, kind, quality)? else {
        return Ok(vm.new_str("data:,"));
    };
    let text = crate::encoding::base64(&file);
    Ok(vm.new_str(&format!("data:{kind};base64,{text}")))
}
/// The file with its picture and what kind that is. `None` for one without
/// pixels.
pub fn file(
    vm: &mut Vm,
    n: NodeId,
    kind: Value,
    quality: Value,
) -> Res<Option<(Vec<u8>, &'static str)>> {
    let kind = match kind.is_undefined() {
        true => "image/png".into(),
        false => vm.to_text(kind)?.to_string(),
    };
    // What is no number counts as not given.
    let quality = quality
        .is_number()
        .then(|| vm.to_number(quality))
        .transpose()?;
    draw::may_be_read(vm, n)?;
    Ok(pixels::of(vm, n).map(|c| c.file(&kind, quality)))
}

#[cfg(test)]
mod tests {
    use crate::live::{LivePage, Options};
    use crate::net::Offline;

    #[test]
    fn a_context_keeps_what_it_is_told_and_takes_it_back() {
        let net = Box::new(Offline::new());
        let mut p = LivePage::new("https://example.org/", Options::default(), net);
        p.read("<canvas id=c></canvas>");
        p.end();
        let mut is = |code: &str, wanted: &str| {
            assert_eq!(p.eval(code).as_deref(), Ok(wanted), "{code}");
        };
        is(
            "var x = c.getContext('2d'); x === c.getContext('2d') && x.canvas === c",
            "true",
        );
        is("c.getContext('webgl')", "null");
        is(
            "x.fillStyle = 'red'; x.fillStyle = 'no color'; x.fillStyle",
            "#ff0000",
        );
        is(
            "x.save(); x.font = '20px serif'; x.scale(2, 2); x.measureText('abcd').width",
            "40",
        );
        is(
            "x.restore(); x.font + ' ' + x.getTransform().a",
            "10px sans-serif 1",
        );
        is(
            "x.save(); x.font='20px serif'; x.textAlign='center'; x.textBaseline='middle';
             var m=x.measureText('abcd');
             [m.actualBoundingBoxLeft, m.actualBoundingBoxRight,
              m.emHeightAscent + m.emHeightDescent, m.width].map(Math.round).join(',')",
            "20,20,20,40",
        );
        is(
            "x.textAlign='start'; x.direction='rtl'; x.textBaseline='top';
             var t=x.measureText('a\\tb'); x.restore();
             [t.actualBoundingBoxLeft,t.actualBoundingBoxRight, Math.round(t.emHeightAscent), t.width].join(',')",
            "30,0,0,30",
        );
        is("x.getImageData(0, 0, 2, 3).data.length", "24");
        // A kind that nobody writes is the one that all can read. Whether photos
        // are written hangs on what is built together with this.
        is(
            "c.toDataURL('image/unknown', 0.5).split(';')[0]",
            "data:image/png",
        );
        let mut canvas = kobo_paint::canvas::Canvas::new([1, 1]).expect("it has a size");
        let (_, kind) = canvas.file("image/jpeg", Some(0.5));
        is(
            "c.toDataURL('image/jpeg', 0.5).split(';')[0]",
            &format!("data:{kind}"),
        );
        is(
            "[SVGRect === DOMRect, SVGFEColorMatrixElement.SVG_FECOLORMATRIX_TYPE_SATURATE,
            document.createElementNS('http://www.w3.org/2000/svg', 'feBlend').SVG_FEBLEND_MODE_COLOR_BURN].join()",
            "true,2,8",
        );
        // As far away as numbers go there is nothing, and that is no fault.
        is(
            "var far = x.getImageData(1e30, -1e30, 2, 3); x.putImageData(far, 1e30, 1e30);
            [...far.data].some(v => v)",
            "false",
        );
    }
    #[test]
    fn what_a_script_draws_is_there_to_be_read_and_to_be_seen() {
        let net = Box::new(Offline::new());
        let mut p = LivePage::new("https://example.org/", Options::default(), net);
        p.read("<canvas id=c width=60 height=40></canvas><canvas id=d width=9 height=9></canvas>");
        p.end();
        let mut is = |code: &str, wanted: &str| {
            assert_eq!(p.eval(code).as_deref(), Ok(wanted), "{code}");
        };
        is(
            "var x = c.getContext('2d'), at = (a, b) => [...x.getImageData(a, b, 1, 1).data].join();
            x.fillStyle = 'red'; x.fillRect(10, 10, 20, 20); at(15, 15) + ' ' + at(5, 5)",
            "255,0,0,255 0,0,0,0",
        );
        is(
            "x.save(); x.translate(30, 0); x.beginPath(); x.arc(10, 10, 8, 0, 7); x.clip();
            x.fillStyle = 'blue'; x.fillRect(0, 0, 30, 40); x.restore(); at(40, 10) + ' ' + at(31, 1)",
            "0,0,255,255 0,0,0,0",
        );
        is("x.clearRect(0, 0, 60, 40); at(15, 15)", "0,0,0,0");
        is(
            "x.strokeStyle = 'rgb(0 128 0)'; x.lineWidth = 4; x.beginPath(); x.moveTo(0, 20);
            x.lineTo(60, 20); x.stroke(); at(30, 21) + ' ' + at(30, 25) + ' ' +
            x.isPointInStroke(30, 21) + x.isPointInStroke(30, 25)",
            "0,128,0,255 0,0,0,0 truefalse",
        );
        is(
            "var g = x.createLinearGradient(0, 0, 60, 0); g.addColorStop(0, 'black');
            g.addColorStop(1, 'white'); x.fillStyle = g; x.fillRect(0, 0, 60, 40);
            Math.abs(x.getImageData(30, 5, 1, 1).data[0] - 128) < 5",
            "true",
        );
        is(
            "var y = d.getContext('2d'); y.fillStyle = '#0f0'; y.fillRect(0, 0, 9, 9);
            x.drawImage(d, 0, 0, 9, 9, 20, 20, 18, 18); at(37, 37) + ' ' + (at(39, 39) == '0,255,0,255')",
            "0,255,0,255 false",
        );
        is(
            "var i = x.createImageData(2, 1); i.data.set([1, 2, 3, 255, 4, 5, 6, 255]);
            x.putImageData(i, 3, 4); at(4, 4)",
            "4,5,6,255",
        );
        is(
            "var q = new Path2D('M0 0H10V10H0Z'); x.isPointInPath(q, 5, 5) + ' ' +
            x.isPointInPath(q, 15, 5) + ' ' + d.toDataURL().slice(0, 32)",
            "true false data:image/png;base64,iVBORw0KGg",
        );
        is("c.width = 60; at(4, 4) + x.fillStyle", "0,0,0,0#000000");
        is(
            "x.roundRect(0, 0, 20, 20, 10); x.fill(); at(10, 10) + ' ' + at(0, 0)",
            "0,0,0,255 0,0,0,0",
        );
    }
}
