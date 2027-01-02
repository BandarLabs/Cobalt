//! The context of a canvas.
//!
//! Everything is painted as soon as the script says so, on pixels of the
//! canvas's own, see [`pixels`]. The page then shows them like a picture.

pub mod bitmap;
mod draw;
#[cfg(feature = "gl")]
pub(crate) use draw::{may_be_read, source, Source};
mod letters;
pub mod offscreen;
mod path;
pub mod pixels;
mod spaces;

use crate::cloning::{Cloner, Packed};
use crate::conv;
use crate::css::cascade;
use crate::css::color::{self, Around, Rgba, Space, BLACK};
use crate::css::decl::Block;
use crate::css::matrix::{about, times, M, ONE};
use crate::css::value::tokens;
use crate::error::dom_error;
use crate::idl::{
    construct, illegal_this, need, new_object, op, ro, rw, Attr, Interface, INTERFACE,
};
use crate::matrix::{self, plane};
use crate::page::page;
use kobo_dom::token::Token;
use kobo_dom::NodeId;
use kobo_js::data::{ElemKind, HostData, Kind};
use kobo_js::shape::attr;
use kobo_js::{Call, Marker, Res, Value, Vm};
use kobo_paint::canvas::{Cut, Gradient, Transform, Way};
use kobo_paint::scene::Color as Seen;
use letters::Metrics;
use path::{Trace, PATH};
use pixels::Print;
use spaces::{Numbers, Settings};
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
    /// Room between letters or words.
    Room,
    Filter,
    Text(&'static str),
    Truth,
}
use Fits::{Color, Filter, Font, Number, Paint, Room, Text, Truth, Word};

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
    ("direction", Word(&["inherit", "ltr", "rtl"])),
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
            "clear",
        ]),
    ),
    ("imageSmoothingEnabled", Truth),
    ("imageSmoothingQuality", Word(&["low", "medium", "high"])),
    ("filter", Filter),
    ("letterSpacing", Room),
    ("wordSpacing", Room),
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
    set: Rc<Vec<Value>>,
    place: M,
    dash: Vec<f64>,
    cut: Option<Arc<Cut>>,
}
impl State {
    fn new() -> State {
        State {
            set: Rc::new(vec![Value::UNDEFINED; STATE.len()]),
            place: ONE,
            dash: Vec::new(),
            cut: None,
        }
    }
}
struct Context {
    canvas: Value,
    node: NodeId,
    /// Whether that is an element with styles, and not what is behind an
    /// `OffscreenCanvas`.
    of_element: bool,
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
    fn new(canvas: Value, node: NodeId, of_element: bool) -> Context {
        Context {
            canvas,
            node,
            of_element,
            trace: Trace::default(),
            now: State::new(),
            saved: Vec::new(),
        }
    }
    /// The element whose styles count here.
    fn element(&self) -> Option<NodeId> {
        self.of_element.then_some(self.node)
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
    print: Print,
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
            let n = this(vm, c)?.node;
            Ok(pixels::settings(vm, n).object(vm))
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
        op("measureText", 1, letters::measure),
        op("createImageData", 1, |vm, c| {
            this(vm, c)?;
            let v = c.arg(vm, 0);
            let known = vm.host_data::<ImageData>(v);
            if let Some((w, h, how)) = known.map(|d| (d.width, d.height, d.numbers)) {
                return image_data(vm, w, h, how);
            }
            need(vm, c, 2)?;
            let (w, h, how) = (c.arg(vm, 0), c.arg(vm, 1), c.arg(vm, 2));
            let [w, h] = [side(vm, w)?, side(vm, h)?];
            let n = this(vm, c)?.node;
            let own = pixels::settings(vm, n).space;
            let how = Numbers::read(vm, how, own)?;
            image_data(vm, w.unsigned_abs(), h.unsigned_abs(), how)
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
        op("drawFocusIfNeeded", 1, draw::focus_ring),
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
        Font => vm.new_str(letters::USUAL),
        Room => vm.new_str("0px"),
        Filter => vm.new_str("none"),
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
        Paint(_) if paints => {
            // From here on what the canvas shows may be of another site,
            // whether anything is drawn with it or not.
            let tiles = vm.host_data::<Tiles>(v);
            if tiles.is_some_and(|t| t.print.foreign) {
                let n = this(vm, c)?.node;
                pixels::change(vm, n, true);
            }
            Some(v)
        }
        Paint(_) | Color(_) => {
            let text = vm.to_text(v)?.to_string();
            let has_letters = this(vm, c)?.of_element;
            // Most are set thousands of times, so all of this is looked up.
            let known = known(&text);
            let told = match known.hangs_on {
                Hangs::Styles => told_here(vm, c, &text)?,
                Hangs::Letters if !has_letters => None,
                _ => known.told,
            };
            told.map(|t| vm.new_str(&t))
        }
        Word(all) => {
            let text = vm.to_text(v)?;
            let known = all.iter().find(|w| **w == &*text);
            known.map(|w| vm.new_str(w))
        }
        Font => {
            let text = vm.to_text(v)?.to_string();
            let element = this(vm, c)?.element();
            letters::named(vm, element, &text).map(|t| vm.new_str(&t))
        }
        Room => {
            let text = vm.to_text(v)?;
            letters::length(&text).map(|t| vm.new_str(&t))
        }
        Filter => {
            let text = vm.to_text(v)?.to_string();
            let mut b = Block::default();
            let is_one = !letters::is_borrowed(&text) && b.set("filter", &text, false);
            is_one.then(|| vm.new_str(&text))
        }
        Text(_) => {
            let text = vm.to_text(v)?;
            Some(vm.new_str(&text))
        }
    };
    if let Some(v) = new {
        Rc::make_mut(&mut this(vm, c)?.now.set)[c.data as usize] = v;
    }
    Ok(Value::UNDEFINED)
}
/// What a color takes to be worked out.
#[derive(Clone, Copy)]
enum Hangs {
    Nothing,
    /// The font of the canvas.
    Letters,
    /// The styles of the canvas.
    Styles,
}
/// A color that a script has named.
#[derive(Clone)]
struct Known {
    /// How the context tells it.
    told: Option<Rc<str>>,
    seen: Option<Seen>,
    hangs_on: Hangs,
}
/// What there is to know of a color that a script has named. A
/// chart has a handful of them and sets one before each shape.
fn known(text: &str) -> Known {
    thread_local! {
        static ALL: RefCell<HashMap<Box<str>, Known>> = RefCell::default();
    }
    ALL.with_borrow_mut(|all| {
        if let Some(c) = all.get(text) {
            return c.clone();
        }
        // One that moves from color to color names new ones without end.
        if all.len() >= 256 {
            all.clear();
        }
        let made = Known {
            told: shown(text).map(Rc::from),
            seen: crate::scene::read::color(text),
            hangs_on: match () {
                () if hangs_on_styles(text) => Hangs::Styles,
                () if is_told_in_letters(text) => Hangs::Letters,
                () => Hangs::Nothing,
            },
        };
        if text.len() <= 64 {
            all.insert(text.into(), made.clone());
        }
        made
    })
}
/// A color as the context tells it: with six digits when nothing shines
/// through.
fn shown(s: &str) -> Option<String> {
    shown_with(s, &PLAIN)
}
/// A color that hangs on nothing else.
fn plain(s: &str) -> Option<Rgba> {
    color::parse(s.trim())?.resolve(&PLAIN)
}
fn shown_with(s: &str, around: &Around) -> Option<String> {
    let c: Rgba = color::parse(s.trim())?.resolve(around)?;
    let text = c.write();
    let parts = text.strip_prefix("rgb(").and_then(|t| t.strip_suffix(')'));
    let whole: Option<Vec<u8>> =
        parts.map(|p| p.split(", ").filter_map(|n| n.parse().ok()).collect());
    Some(match whole.as_deref() {
        Some([r, g, b]) => format!("#{r:02x}{g:02x}{b:02x}"),
        _ => text,
    })
}
/// Whether a color is that of the text around it, or one that a dark page has
/// another one for.
fn hangs_on_styles(text: &str) -> bool {
    let text = text.to_ascii_lowercase();
    text.contains("currentcolor") || text.contains("light-dark") || crate::css::accent::is_in(&text)
}
/// Whether a color is worked out with a length that depends on a font, which a
/// canvas without a place on a page has none for.
fn is_told_in_letters(text: &str) -> bool {
    const ALL: [&str; 12] = [
        "em", "rem", "ex", "rex", "ch", "rch", "ic", "ric", "cap", "rcap", "lh", "rlh",
    ];
    text.contains("calc")
        && tokens(text).iter().any(|t| {
            matches!(&t.t, Token::Dimension(_, unit)
                if ALL.iter().any(|a| a.eq_ignore_ascii_case(unit)))
        })
}
/// The same as the first of [`known`] for such a color, with the styles that
/// the canvas has now.
fn told_here(vm: &mut Vm, c: &Call, text: &str) -> Res<Option<Rc<str>>> {
    let element = this(vm, c)?.element();
    let element = element.filter(|&n| cascade::is_styled(vm, n));
    let around = element.map(|n| cascade::base(vm, (n, 0)));
    let around = around.map(|b| Around {
        current: b.color,
        dark: b.dark,
    });
    let around = around.unwrap_or(PLAIN);
    if let Some(n) = element.filter(|_| crate::css::accent::is_in(&text.to_ascii_lowercase())) {
        let text = crate::css::accent::filled(vm, (n, 0), "", text);
        return Ok(shown_with(&text, &around).map(Rc::from));
    }
    Ok(shown_with(text, &around).map(Rc::from))
}
/// What a canvas without a place on a page has around it.
const PLAIN: Around = Around {
    current: BLACK,
    dark: false,
};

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

fn metric(vm: &mut Vm, c: &Call) -> Res<Value> {
    match vm.host_data::<Metrics>(c.this) {
        Some(m) => Ok(Value::num(m.0[c.data as usize])),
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
    numbers: Numbers,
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
fn points(vm: &mut Vm, width: u32, height: u32, numbers: Numbers) -> Res<ImageData> {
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
    let data = vm.new_typed(numbers.kind(), many)?.into();
    vm.root(data);
    Ok(ImageData {
        width,
        height,
        data,
        numbers,
    })
}
/// One side of a picture made of points, which may be told backwards.
fn side(vm: &mut Vm, v: Value) -> Res<i32> {
    Ok(conv::enforce(vm, v, f64::from(i32::MIN), f64::from(i32::MAX))? as i32)
}
fn image_data(vm: &mut Vm, width: u32, height: u32, numbers: Numbers) -> Res<Value> {
    let d = points(vm, width, height, numbers)?;
    Ok(new_object(vm, &IMAGE_DATA, d).into())
}
/// The size and the points of an `ImageData`. `None` for anything else, and
/// inside for one whose buffer was handed over.
#[cfg(feature = "gl")]
#[allow(clippy::type_complexity)]
pub fn points_of(vm: &mut Vm, v: Value) -> Option<Option<([u32; 2], Vec<u8>)>> {
    let d = vm.host_data::<ImageData>(v)?;
    let (size, data) = ([d.width, d.height], d.data);
    let bytes = data.as_object().and_then(|o| vm.buffer_bytes(o));
    let all = size[0] as usize * size[1] as usize * 4;
    let bytes = bytes.filter(|b| b.len() >= all).map(<[u8]>::to_vec);
    Some(bytes.map(|b| (size, b)))
}
fn this_data<'a>(vm: &'a mut Vm, c: &Call) -> Res<&'a mut ImageData> {
    if vm.host_data::<ImageData>(c.this).is_none() {
        return illegal_this(vm);
    }
    Ok(vm.host_data_mut::<ImageData>(c.this).expect("just looked"))
}
/// The points of a picture in a message, by its width.
struct PackedPoints(u32, Vec<u8>, Numbers);
pub static CLONER: Cloner = Cloner {
    pack: |vm, o| {
        let Some(d) = vm.host_data::<ImageData>(o.into()) else {
            return Ok(None);
        };
        let (width, data, how) = (d.width, d.data, d.numbers);
        let Some(bytes) = data.as_object().and_then(|o| vm.buffer_bytes(o)) else {
            return Ok(None);
        };
        let p: Packed = Rc::new(PackedPoints(width, bytes.to_vec(), how));
        Ok(Some(p))
    },
    unpack: |vm, p| {
        let Some(PackedPoints(width, bytes, how)) = p.downcast_ref::<PackedPoints>() else {
            return Ok(None);
        };
        let height = (bytes.len() / how.bytes()) as u32 / width;
        let v = image_data(vm, *width, height, *how)?;
        vm.root(v);
        let data = vm.host_data::<ImageData>(v).map(|d| d.data);
        if let Some(o) = data.and_then(|d| d.as_object()) {
            vm.write_bytes(o, bytes);
        }
        Ok(Some(v))
    },
};
fn given(vm: &mut Vm, how: Value) -> Res<Numbers> {
    if !how.is_object() && !how.is_undefined() && !how.is_null() {
        return Err(vm.type_error("The settings are no object."));
    }
    Numbers::read(vm, how, Space::Srgb)
}
pub static IMAGE_DATA: Interface = Interface {
    name: "ImageData",
    make: Some((2, |vm, c| {
        need(vm, c, 2)?;
        let (first, second, third) = (c.arg(vm, 0), c.arg(vm, 1), c.arg(vm, 2));
        let kind = first.as_object().map(|o| &vm.heap.head(o).kind);
        let half = match kind {
            Some(Kind::Typed(t)) if t.kind == ElemKind::U8Clamped => Some(false),
            Some(Kind::Typed(t)) if t.kind == ElemKind::F16 => Some(true),
            _ => None,
        };
        let data = if let Some(half) = half {
            let key = vm.intern("length");
            let long = vm.get(first.as_object().expect("an array"), key)?;
            let long = long.as_num().unwrap_or(0.0) as u32;
            let width = conv::unsigned_long(vm, second)?;
            let height = long / 4 / width.max(1);
            let how = c.arg(vm, 3);
            let numbers = given(vm, how)?;
            if numbers.half != half {
                let words = "The numbers are not of the kind that was told.";
                return Err(dom_error(vm, "InvalidStateError", words));
            }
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
                numbers,
            }
        } else {
            let width = conv::unsigned_long(vm, first)?;
            let height = conv::unsigned_long(vm, second)?;
            let numbers = given(vm, third)?;
            points(vm, width, height, numbers)?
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
            let space = this_data(vm, c)?.numbers.space;
            Ok(vm.new_str(spaces::name_of(space)))
        }),
        ro("pixelFormat", |vm, c| {
            let name = this_data(vm, c)?.numbers.name();
            Ok(vm.new_str(name))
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
        &bitmap::RENDERER,
        &offscreen::OFFSCREEN,
    ];
    for i in all {
        crate::idl::install(vm, i);
    }
    let g = vm.global;
    crate::idl::members(vm, g, &[], bitmap::MAKE);
}
/// The context of a canvas, or `None` for one that nobody has asked for.
/// Throws if the canvas is not for the scripts of its page any more.
pub fn known_context(vm: &mut Vm, c: &Call) -> Res<Option<Value>> {
    if let Some(v) = offscreen::context_of(vm, c.this) {
        offscreen::node(vm, c)?;
        return Ok(Some(v).filter(|v| !v.is_undefined()));
    }
    let slot = page(vm).slots.context;
    let known = c.this.as_object().and_then(|o| vm.own_data(o, slot));
    if known.is_some_and(|v| offscreen::context_of(vm, v).is_some()) {
        let words = "The drawing on this canvas was handed to another one.";
        return Err(dom_error(vm, "InvalidStateError", words));
    }
    Ok(known)
}
/// The same for one that is drawn on by the graphics processor.
#[cfg(feature = "gl")]
fn context_in_space(vm: &mut Vm, c: &Call, two: bool, options: Value) -> Res<Value> {
    let known = known_context(vm, c)?;
    if known.is_some_and(|v| !crate::webgl::is_context(vm, v)) {
        return Ok(Value::NULL);
    }
    let is_offscreen = offscreen::context_of(vm, c.this).is_some();
    let node = match is_offscreen {
        true => offscreen::node(vm, c)?,
        false => conv::node(vm, c.this)?,
    };
    let v = crate::webgl::context(vm, c.this, node, two, options)?;
    if is_offscreen && v.is_object() {
        offscreen::set_context(vm, c.this, v);
    }
    Ok(v)
}
/// `getContext` of both kinds of canvases: the context is the same one each
/// time, and there is none for a script that wants another kind.
pub fn context(vm: &mut Vm, c: &Call) -> Res<Value> {
    need(vm, c, 1)?;
    let (kind, options) = (c.arg(vm, 0), c.arg(vm, 1));
    let kind = vm.to_text(kind)?;
    let is_offscreen = offscreen::context_of(vm, c.this).is_some();
    let draws = match &*kind {
        "2d" => true,
        "bitmaprenderer" => false,
        #[cfg(feature = "gl")]
        "webgl" | "webgl2" => return context_in_space(vm, c, &kind == "webgl2", options),
        #[cfg(feature = "gl")]
        "experimental-webgl" if !is_offscreen => return context_in_space(vm, c, false, options),
        #[cfg(not(feature = "gl"))]
        "webgl" | "webgl2" => {
            known_context(vm, c)?;
            return Ok(Value::NULL);
        }
        "webgpu" => {
            known_context(vm, c)?;
            return Ok(Value::NULL);
        }
        _ if is_offscreen => return Err(vm.type_error("This is no kind of context.")),
        _ => return Ok(Value::NULL),
    };
    // Reading them may run a script that asks for a context itself.
    let settings = Settings::read(vm, options)?;
    if let Some(v) = known_context(vm, c)? {
        #[cfg(feature = "gl")]
        if crate::webgl::is_context(vm, v) {
            return Ok(Value::NULL);
        }
        let is_it = vm.host_data::<Context>(v).is_some() == draws;
        return Ok(if is_it { v } else { Value::NULL });
    }
    let node = match is_offscreen {
        true => offscreen::node(vm, c)?,
        false => conv::node(vm, c.this)?,
    };
    pixels::set_settings(vm, node, settings);
    let data = Context::new(c.this, node, !is_offscreen);
    let v: Value = match (draws, is_offscreen) {
        (false, _) => bitmap::renderer(vm, c.this, node),
        (_, true) => new_object(vm, &OFF_CONTEXT, data).into(),
        (_, false) => new_object(vm, &CONTEXT, data).into(),
    };
    if is_offscreen {
        offscreen::set_context(vm, c.this, v);
        return Ok(v);
    }
    vm.root(v);
    let slot = page(vm).slots.context;
    if let Some(o) = c.this.as_object() {
        vm.put_new(o, slot, v, attr::HIDDEN);
    }
    Ok(v)
}

/// `width` or `height` was set, which begins everything anew, even if it was
/// the same before.
pub fn resized(vm: &mut Vm, n: NodeId) {
    #[cfg(feature = "gl")]
    if crate::webgl::resized(vm, n) {
        return;
    }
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
    #[cfg(feature = "gl")]
    if crate::webgl::is_here(vm, n) {
        let image = crate::webgl::read(vm, n);
        let c = image.and_then(|i| kobo_paint::canvas::Canvas::of(&i));
        return Ok(c.map(|mut c| c.file(&kind, quality)));
    }
    Ok(pixels::file(vm, n, &kind, quality))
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
        // An unsupported format always falls back to PNG. The browser
        // enables the JPEG encoder when both packages build together.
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
        // As far away as whole numbers go there is nothing, and that is no
        // fault. Further is no place at all.
        is(
            "var far = x.getImageData(2 ** 31 - 1, -(2 ** 31), 2, 3);
            x.putImageData(far, 2 ** 31 - 1, -(2 ** 31)); [...far.data].some(v => v)",
            "false",
        );
        is(
            "[1e30, NaN, Infinity].map(n => { try { x.getImageData(n, 0, 1, 1) }
            catch (e) { return e.name } }).join()",
            "TypeError,TypeError,TypeError",
        );
    }
    /// A page with a canvas that has styles, and what it answers.
    fn page() -> impl FnMut(&str, &str) {
        let options = Options {
            book: Some(std::rc::Rc::new(kobo_paint::FontBook::new())),
            ..Options::default()
        };
        let net = Box::new(Offline::new());
        let mut p = LivePage::new("https://example.org/", options, net);
        p.read(
            "<!DOCTYPE html><canvas id=c width=40 height=40 style='font: 20px serif;color:#0f0'>
             </canvas><script>
             var x = c.getContext('2d');
             var at = (a, b, w = x) => [...w.getImageData(a, b, 1, 1).data].join();
             var fails = f => { try { f() } catch (e) { return e.name } };
             </script>",
        );
        p.end();
        move |code, wanted| assert_eq!(p.eval(code).as_deref(), Ok(wanted), "{code}")
    }
    #[test]
    fn null_characters_do_not_advance_the_canvas_pen() {
        let mut is = page();
        is(r"x.measureText('\u0000').width", "0");
        is(
            r"x.measureText('a\u0000b').width === x.measureText('ab').width",
            "true",
        );
    }

    #[test]
    fn a_font_is_told_in_pixels_and_one_that_hangs_on_others_is_none() {
        let mut is = page();
        is(
            "x.font = 'normal  400 2em/3  Serif, \"A b\"'; x.font",
            "40px serif, A b",
        );
        is(
            "x.font = 'italic small-caps bold 50% arial'; x.font",
            "italic small-caps bold 10px arial",
        );
        is(
            "['inherit', '10px var(--a)', '10px', 'serif', '10px {serif}', '10px inherit', '']
            .map(f => { x.font = f; return x.font == 'italic small-caps bold 10px arial' }).join()",
            "true,true,true,true,true,true,true",
        );
        is(
            "x.font = '10px serif'; var w = x.measureText('ab').width;
            x.letterSpacing = '1EM'; x.wordSpacing = '3furlong';
            [x.letterSpacing, x.wordSpacing, Math.round(x.measureText('ab').width - w)].join()",
            "1em,0px,20",
        );
    }
    #[test]
    fn the_color_of_the_text_around_is_the_one_of_the_moment_it_is_asked_for() {
        let mut is = page();
        is(
            "x.fillStyle = 'currentColor'; c.style.color = 'red'; x.shadowColor = 'currentcolor';
            [x.fillStyle, x.shadowColor].join()",
            "#00ff00,#ff0000",
        );
    }
    #[test]
    fn filters_that_are_none_change_nothing() {
        let mut is = page();
        is(
            "['blur(2px)', 'blur(2)', 'inherit', '', null].map(f => { x.filter = f; return x.filter })
            .join()",
            "blur(2px),blur(2px),blur(2px),blur(2px),blur(2px)",
        );
    }
    #[test]
    fn a_filter_is_run_over_each_shape_and_one_of_the_page_is_found_by_its_name() {
        let mut is = page();
        is(
            "document.body.insertAdjacentHTML('beforeend', `<svg width=0 height=0><filter id=swap
            color-interpolation-filters=sRGB><feColorMatrix
            values='0 0 0 0 0  0 0 0 0 1  0 0 0 0 0  0 0 0 0 1'/></filter></svg>`);
            x.fillStyle = 'red'; x.filter = 'url(#swap)'; x.fillRect(0, 0, 10, 40);
            x.filter = 'invert(1)'; x.fillRect(10, 0, 10, 40);
            x.filter = 'drop-shadow(10px 0 0 blue)'; x.fillRect(20, 0, 10, 40);
            [at(5, 5), at(15, 5), at(25, 5), at(35, 5)].join(' ')",
            "0,255,0,255 0,255,255,255 255,0,0,255 0,0,255,255",
        );
    }
    #[test]
    fn a_ring_is_drawn_for_an_element_inside_that_has_the_focus() {
        let mut is = page();
        is(
            "c.innerHTML = '<a href=#x tabindex=0>a</a>'; var a = c.firstChild;
            x.rect(10, 10, 20, 20); x.drawFocusIfNeeded(a); var before = at(20, 10);
            a.focus(); x.globalAlpha = 0; x.drawFocusIfNeeded(a);
            [before, at(20, 10), fails(() => x.drawFocusIfNeeded('a'))].join(' ')",
            "0,0,0,0 0,95,204,255 TypeError",
        );
    }
    #[test]
    fn points_are_told_as_fractions_when_a_script_asks_for_them() {
        let mut is = page();
        is(
            "x.fillStyle = '#ff8000'; x.fillRect(0, 0, 9, 9);
            var d = x.getImageData(0, 0, 1, 1, {pixelFormat: 'rgba-float16'});
            [d.pixelFormat, d.data instanceof Float16Array, d.data[0], d.data[1].toFixed(2),
             x.getImageData(0, 0, 1, 1).pixelFormat].join()",
            "rgba-float16,true,1,0.50,rgba-unorm8",
        );
        is(
            "d.data.set([0, 7, 0, 1]); x.putImageData(d, 3, 3);
            [at(3, 3), fails(() => new ImageData(d.data, 1)),
             new ImageData(d.data, 1, 1, {pixelFormat: 'rgba-float16'}).data === d.data].join(' ')",
            "0,255,0,255 InvalidStateError true",
        );
    }
    #[test]
    fn a_color_told_in_letters_is_none_where_there_are_no_styles() {
        let mut is = page();
        is(
            "var y = new OffscreenCanvas(9, 9).getContext('2d'); y.fillStyle = '#0f0';
            y.fillStyle = 'rgb(from #f00 calc(r * 1em / 1px) g b)'; y.fillStyle",
            "#00ff00",
        );
    }
    #[test]
    fn a_circle_goes_around_whichever_way_it_is_told() {
        let mut is = page();
        let mut whole = |arc: &str, wanted: &str| {
            is(
                &format!(
                    "x.reset(); x.arc(20, 20, 10, {arc}); x.fill();
                    [at(20, 12), at(20, 28)].map(a => a == '0,0,0,255').join()"
                ),
                wanted,
            );
        };
        whole("0, 7", "true,true");
        whole("0, 2 * Math.PI, true", "true,true");
        whole("0, Math.PI", "false,true");
        whole("0, Math.PI, true", "true,false");
        whole("1, 1, true", "false,false");
    }
    #[test]
    fn a_box_with_round_corners_told_backwards_leaves_a_hole_in_one_told_forwards() {
        let mut is = page();
        is(
            "x.rect(0, 0, 40, 40); x.roundRect(30, 10, -20, 20, 5); x.fill();
            at(20, 20) + ' ' + at(2, 2)",
            "0,0,0,0 0,0,0,255",
        );
    }
    #[test]
    fn a_canvas_is_made_as_the_script_said_the_first_time() {
        let mut is = page();
        is(
            "var o = new OffscreenCanvas(4, 4).getContext('2d', { alpha: false });
            o.clearRect(0, 0, 4, 4); at(1, 1, o) + ' ' + o.getContextAttributes().alpha",
            "0,0,0,255 false",
        );
        is(
            "var o = new OffscreenCanvas(4, 4).getContext('2d', { colorSpace: 'display-p3' });
            o.fillStyle = '#f00'; o.fillRect(0, 0, 4, 4);
            var d = o.getImageData(0, 0, 1, 1); var e = o.getImageData(0, 0, 1, 1,
                { colorSpace: 'srgb' }); [d.colorSpace, d.data.join(), e.data[0] > 250].join(' ')",
            "display-p3 234,51,35,255 true",
        );
    }
    #[test]
    fn a_canvas_for_bitmaps_shows_the_last_one_it_was_given() {
        let mut is = page();
        is(
            "var o = new OffscreenCanvas(2, 2), f = o.getContext('2d'); f.fillStyle = '#00f';
            f.fillRect(0, 0, 2, 2); var b = o.transferToImageBitmap();
            var d = document.createElement('canvas'), r = d.getContext('bitmaprenderer');
            r.transferFromImageBitmap(b); x.drawImage(d, 0, 0);
            [at(0, 0), b.width, d.getContext('2d'), r.canvas === d,
             fails(() => r.transferFromImageBitmap(b))].join(' ')",
            "0,0,255,255 0  true InvalidStateError",
        );
    }
    #[test]
    fn nothing_is_left_where_all_is_to_be_cleared_and_nothing_can_be_drawn_of_nothing() {
        let mut is = page();
        is(
            "x.fillRect(0, 0, 40, 40); x.globalCompositeOperation = 'clear';
            x.fillRect(0, 0, 1, 1); at(30, 30)",
            "0,0,0,0",
        );
        is(
            "var d = document.createElement('canvas'); d.width = 0;
            fails(() => x.drawImage(d, 0, 0)) + ' ' + fails(() => x.createPattern(d, 'repeat'))",
            "InvalidStateError InvalidStateError",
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
