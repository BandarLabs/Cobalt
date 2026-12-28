//! The interfaces of drawings: what kind of element each is, and its
//! attributes as objects with a `baseVal`.
//!
//! Nothing moves by itself on the reader, so the value an attribute is
//! animated to is always the one that is written there.

mod lists;
pub(crate) mod shape;
pub mod touch;

pub use lists::matrix_changed;
pub use shape::{dots, number};

use crate::conv;
use crate::css::matrix::{times, M, ONE};
use crate::html::SVG_ELEMENT;
use crate::idl::{illegal_this, need, new_object, op, ro, rw, same, Attr, Interface, INTERFACE};
use crate::matrix;
use crate::page::{page, wrap, wrap_or_null};
use crate::rect::{self, Rect};
use kobo_dom::{ns, Dom, LocalName, NodeId, Text};
use kobo_js::data::{HostData, Kind};
use kobo_js::shape::attr;
use kobo_js::{Call, Marker, Obj, Res, Value, Vm};
use std::any::Any;
use std::collections::HashMap;
use std::sync::LazyLock;

/// What an attribute holds, and what it is when it is missing.
#[derive(Clone, Copy, PartialEq)]
pub enum What {
    Length(&'static str),
    Number(f64),
    /// The second of two numbers, which is the same as the first when only one
    /// is written.
    Second(f64),
    Integer(f64),
    Truth,
    /// One of these words, which count from 1.
    Word(&'static [&'static str], u32),
    Words,
    Frame,
    Aspect,
    Transforms,
    Lengths,
    Numbers,
    Angle,
}
use What::{
    Angle, Aspect, Frame, Integer, Length, Lengths, Number, Numbers, Second, Transforms, Truth,
    Word, Words,
};

/// A property of an interface: its name, the attribute behind it, and what
/// that holds.
type Member = (&'static str, &'static str, What);

struct Element {
    interface: Interface,
    tags: &'static [&'static str],
    members: &'static [Member],
}
macro_rules! elements {
    ($($id:ident $name:literal $parent:expr, [$($tag:literal),*] [$($member:expr),* $(,)?];)*) => {
        $(static $id: Element = Element {
            interface: Interface {
                name: $name,
                parent: Some($parent),
                later: Some(add_members),
                ..INTERFACE
            },
            tags: &[$($tag),*],
            members: &[$($member),*],
        };)*
        static ALL: &[&Element] = &[$(&$id),*];
    };
}
const ZERO: What = Length("0");
const HREF: Member = ("href", "href", Words);
const X: Member = ("x", "x", ZERO);
const Y: Member = ("y", "y", ZERO);
const WIDTH: Member = ("width", "width", ZERO);
const HEIGHT: Member = ("height", "height", ZERO);
const FULL_WIDTH: Member = ("width", "width", Length("100%"));
const FULL_HEIGHT: Member = ("height", "height", Length("100%"));
const VIEW_BOX: Member = ("viewBox", "viewBox", Frame);
const ASPECT: Member = ("preserveAspectRatio", "preserveAspectRatio", Aspect);
const IN: Member = ("in1", "in", Words);
const IN2: Member = ("in2", "in2", Words);
const RESULT: Member = ("result", "result", Words);
const UNITS: &[&str] = &["userSpaceOnUse", "objectBoundingBox"];
const SPREAD: &[&str] = &["pad", "reflect", "repeat"];
const EDGE: &[&str] = &["duplicate", "wrap", "none"];
const CHANNEL: &[&str] = &["R", "G", "B", "A"];

elements! {
    GRAPHICS "SVGGraphicsElement" &SVG_ELEMENT, [] [("transform", "transform", Transforms)];
    GEOMETRY "SVGGeometryElement" &GRAPHICS.interface, [] [("pathLength", "pathLength", Number(0.0))];
    SVG "SVGSVGElement" &GRAPHICS.interface, ["svg"]
        [X, Y, FULL_WIDTH, FULL_HEIGHT, VIEW_BOX, ASPECT];
    G "SVGGElement" &GRAPHICS.interface, ["g"] [];
    DEFS "SVGDefsElement" &GRAPHICS.interface, ["defs"] [];
    DESC "SVGDescElement" &SVG_ELEMENT, ["desc"] [];
    METADATA "SVGMetadataElement" &SVG_ELEMENT, ["metadata"] [];
    TITLE "SVGTitleElement" &SVG_ELEMENT, ["title"] [];
    SYMBOL "SVGSymbolElement" &GRAPHICS.interface, ["symbol"] [VIEW_BOX, ASPECT];
    USE "SVGUseElement" &GRAPHICS.interface, ["use"] [X, Y, WIDTH, HEIGHT, HREF];
    SWITCH "SVGSwitchElement" &GRAPHICS.interface, ["switch"] [];
    STYLE "SVGStyleElement" &SVG_ELEMENT, ["style"] [];
    PATH "SVGPathElement" &GEOMETRY.interface, ["path"] [];
    RECT "SVGRectElement" &GEOMETRY.interface, ["rect"]
        [X, Y, WIDTH, HEIGHT, ("rx", "rx", ZERO), ("ry", "ry", ZERO)];
    CIRCLE "SVGCircleElement" &GEOMETRY.interface, ["circle"]
        [("cx", "cx", ZERO), ("cy", "cy", ZERO), ("r", "r", ZERO)];
    ELLIPSE "SVGEllipseElement" &GEOMETRY.interface, ["ellipse"]
        [("cx", "cx", ZERO), ("cy", "cy", ZERO), ("rx", "rx", ZERO), ("ry", "ry", ZERO)];
    LINE "SVGLineElement" &GEOMETRY.interface, ["line"]
        [("x1", "x1", ZERO), ("y1", "y1", ZERO), ("x2", "x2", ZERO), ("y2", "y2", ZERO)];
    POLYLINE "SVGPolylineElement" &GEOMETRY.interface, ["polyline"] [];
    POLYGON "SVGPolygonElement" &GEOMETRY.interface, ["polygon"] [];
    TEXT_CONTENT "SVGTextContentElement" &GRAPHICS.interface, []
        [("textLength", "textLength", ZERO),
         ("lengthAdjust", "lengthAdjust", Word(&["spacing", "spacingAndGlyphs"], 1))];
    TEXT_POSITIONING "SVGTextPositioningElement" &TEXT_CONTENT.interface, []
        [("x", "x", Lengths), ("y", "y", Lengths), ("dx", "dx", Lengths), ("dy", "dy", Lengths),
         ("rotate", "rotate", Numbers)];
    TEXT "SVGTextElement" &TEXT_POSITIONING.interface, ["text"] [];
    TSPAN "SVGTSpanElement" &TEXT_POSITIONING.interface, ["tspan"] [];
    TEXT_PATH "SVGTextPathElement" &TEXT_CONTENT.interface, ["textPath"]
        [("startOffset", "startOffset", ZERO), ("method", "method", Word(&["align", "stretch"], 1)),
         ("spacing", "spacing", Word(&["auto", "exact"], 2)), HREF];
    IMAGE "SVGImageElement" &GRAPHICS.interface, ["image"] [X, Y, WIDTH, HEIGHT, ASPECT, HREF];
    FOREIGN_OBJECT "SVGForeignObjectElement" &GRAPHICS.interface, ["foreignObject"]
        [X, Y, WIDTH, HEIGHT];
    MARKER "SVGMarkerElement" &SVG_ELEMENT, ["marker"]
        [("refX", "refX", ZERO), ("refY", "refY", ZERO),
         ("markerUnits", "markerUnits", Word(&["userSpaceOnUse", "strokeWidth"], 2)),
         ("markerWidth", "markerWidth", Length("3")), ("markerHeight", "markerHeight", Length("3")),
         ("orientType", "orient", Word(&["auto", ""], 2)), ("orientAngle", "orient", Angle),
         VIEW_BOX, ASPECT];
    GRADIENT "SVGGradientElement" &SVG_ELEMENT, []
        [("gradientUnits", "gradientUnits", Word(UNITS, 2)),
         ("gradientTransform", "gradientTransform", Transforms),
         ("spreadMethod", "spreadMethod", Word(SPREAD, 1)), HREF];
    LINEAR_GRADIENT "SVGLinearGradientElement" &GRADIENT.interface, ["linearGradient"]
        [("x1", "x1", ZERO), ("y1", "y1", ZERO), ("x2", "x2", Length("100%")), ("y2", "y2", ZERO)];
    RADIAL_GRADIENT "SVGRadialGradientElement" &GRADIENT.interface, ["radialGradient"]
        [("cx", "cx", Length("50%")), ("cy", "cy", Length("50%")), ("r", "r", Length("50%")),
         ("fx", "fx", Length("50%")), ("fy", "fy", Length("50%")), ("fr", "fr", Length("0%"))];
    STOP "SVGStopElement" &SVG_ELEMENT, ["stop"] [("offset", "offset", Number(0.0))];
    PATTERN "SVGPatternElement" &SVG_ELEMENT, ["pattern"]
        [("patternUnits", "patternUnits", Word(UNITS, 2)),
         ("patternContentUnits", "patternContentUnits", Word(UNITS, 1)),
         ("patternTransform", "patternTransform", Transforms),
         X, Y, WIDTH, HEIGHT, VIEW_BOX, ASPECT, HREF];
    SCRIPT "SVGScriptElement" &SVG_ELEMENT, ["script"] [HREF];
    ANCHOR "SVGAElement" &GRAPHICS.interface, ["a"] [("target", "target", Words), HREF];
    VIEW "SVGViewElement" &SVG_ELEMENT, ["view"] [VIEW_BOX, ASPECT];
    CLIP_PATH "SVGClipPathElement" &SVG_ELEMENT, ["clipPath"]
        [("clipPathUnits", "clipPathUnits", Word(UNITS, 1)), ("transform", "transform", Transforms)];
    MASK "SVGMaskElement" &SVG_ELEMENT, ["mask"]
        [("maskUnits", "maskUnits", Word(UNITS, 2)),
         ("maskContentUnits", "maskContentUnits", Word(UNITS, 1)), X, Y, WIDTH, HEIGHT];
    ANIMATION "SVGAnimationElement" &SVG_ELEMENT, [] [];
    ANIMATE "SVGAnimateElement" &ANIMATION.interface, ["animate"] [];
    SET "SVGSetElement" &ANIMATION.interface, ["set"] [];
    ANIMATE_MOTION "SVGAnimateMotionElement" &ANIMATION.interface, ["animateMotion"] [];
    ANIMATE_TRANSFORM "SVGAnimateTransformElement" &ANIMATION.interface, ["animateTransform"] [];
    M_PATH "SVGMPathElement" &SVG_ELEMENT, ["mpath"] [HREF];
    FILTER "SVGFilterElement" &SVG_ELEMENT, ["filter"]
        [("filterUnits", "filterUnits", Word(UNITS, 2)),
         ("primitiveUnits", "primitiveUnits", Word(UNITS, 1)), X, Y, WIDTH, HEIGHT, HREF];
    BLEND "SVGFEBlendElement" &SVG_ELEMENT, ["feBlend"]
        [IN, IN2, ("mode", "mode", Word(&["normal", "multiply", "screen", "darken", "lighten",
            "overlay", "color-dodge", "color-burn", "hard-light", "soft-light", "difference",
            "exclusion", "hue", "saturation", "color", "luminosity"], 1)),
         X, Y, FULL_WIDTH, FULL_HEIGHT, RESULT];
    COLOR_MATRIX "SVGFEColorMatrixElement" &SVG_ELEMENT, ["feColorMatrix"]
        [IN, ("type", "type", Word(&["matrix", "saturate", "hueRotate", "luminanceToAlpha"], 1)),
         ("values", "values", Numbers), X, Y, FULL_WIDTH, FULL_HEIGHT, RESULT];
    COMPONENT_TRANSFER "SVGFEComponentTransferElement" &SVG_ELEMENT, ["feComponentTransfer"]
        [IN, X, Y, FULL_WIDTH, FULL_HEIGHT, RESULT];
    TRANSFER_FUNCTION "SVGComponentTransferFunctionElement" &SVG_ELEMENT, []
        [("type", "type", Word(&["identity", "table", "discrete", "linear", "gamma"], 1)),
         ("tableValues", "tableValues", Numbers), ("slope", "slope", Number(1.0)),
         ("intercept", "intercept", Number(0.0)), ("amplitude", "amplitude", Number(1.0)),
         ("exponent", "exponent", Number(1.0)), ("offset", "offset", Number(0.0))];
    FUNC_R "SVGFEFuncRElement" &TRANSFER_FUNCTION.interface, ["feFuncR"] [];
    FUNC_G "SVGFEFuncGElement" &TRANSFER_FUNCTION.interface, ["feFuncG"] [];
    FUNC_B "SVGFEFuncBElement" &TRANSFER_FUNCTION.interface, ["feFuncB"] [];
    FUNC_A "SVGFEFuncAElement" &TRANSFER_FUNCTION.interface, ["feFuncA"] [];
    COMPOSITE "SVGFECompositeElement" &SVG_ELEMENT, ["feComposite"]
        [IN, IN2, ("operator", "operator",
            Word(&["over", "in", "out", "atop", "xor", "arithmetic"], 1)),
         ("k1", "k1", Number(0.0)), ("k2", "k2", Number(0.0)), ("k3", "k3", Number(0.0)),
         ("k4", "k4", Number(0.0)), X, Y, FULL_WIDTH, FULL_HEIGHT, RESULT];
    CONVOLVE_MATRIX "SVGFEConvolveMatrixElement" &SVG_ELEMENT, ["feConvolveMatrix"]
        [IN, ("orderX", "order", Integer(3.0)), ("orderY", "order", Second(3.0)),
         ("kernelMatrix", "kernelMatrix", Numbers), ("divisor", "divisor", Number(0.0)),
         ("bias", "bias", Number(0.0)), ("targetX", "targetX", Integer(0.0)),
         ("targetY", "targetY", Integer(0.0)), ("edgeMode", "edgeMode", Word(EDGE, 1)),
         ("preserveAlpha", "preserveAlpha", Truth), X, Y, FULL_WIDTH, FULL_HEIGHT, RESULT];
    DIFFUSE_LIGHTING "SVGFEDiffuseLightingElement" &SVG_ELEMENT, ["feDiffuseLighting"]
        [IN, ("surfaceScale", "surfaceScale", Number(1.0)),
         ("diffuseConstant", "diffuseConstant", Number(1.0)),
         X, Y, FULL_WIDTH, FULL_HEIGHT, RESULT];
    SPECULAR_LIGHTING "SVGFESpecularLightingElement" &SVG_ELEMENT, ["feSpecularLighting"]
        [IN, ("surfaceScale", "surfaceScale", Number(1.0)),
         ("specularConstant", "specularConstant", Number(1.0)),
         ("specularExponent", "specularExponent", Number(1.0)),
         X, Y, FULL_WIDTH, FULL_HEIGHT, RESULT];
    DISTANT_LIGHT "SVGFEDistantLightElement" &SVG_ELEMENT, ["feDistantLight"]
        [("azimuth", "azimuth", Number(0.0)), ("elevation", "elevation", Number(0.0))];
    POINT_LIGHT "SVGFEPointLightElement" &SVG_ELEMENT, ["fePointLight"]
        [("x", "x", Number(0.0)), ("y", "y", Number(0.0)), ("z", "z", Number(0.0))];
    SPOT_LIGHT "SVGFESpotLightElement" &SVG_ELEMENT, ["feSpotLight"]
        [("x", "x", Number(0.0)), ("y", "y", Number(0.0)), ("z", "z", Number(0.0)),
         ("pointsAtX", "pointsAtX", Number(0.0)), ("pointsAtY", "pointsAtY", Number(0.0)),
         ("pointsAtZ", "pointsAtZ", Number(0.0)),
         ("specularExponent", "specularExponent", Number(1.0)),
         ("limitingConeAngle", "limitingConeAngle", Number(0.0))];
    DISPLACEMENT_MAP "SVGFEDisplacementMapElement" &SVG_ELEMENT, ["feDisplacementMap"]
        [IN, IN2, ("scale", "scale", Number(0.0)),
         ("xChannelSelector", "xChannelSelector", Word(CHANNEL, 4)),
         ("yChannelSelector", "yChannelSelector", Word(CHANNEL, 4)),
         X, Y, FULL_WIDTH, FULL_HEIGHT, RESULT];
    DROP_SHADOW "SVGFEDropShadowElement" &SVG_ELEMENT, ["feDropShadow"]
        [IN, ("dx", "dx", Number(2.0)), ("dy", "dy", Number(2.0)),
         ("stdDeviationX", "stdDeviation", Number(2.0)),
         ("stdDeviationY", "stdDeviation", Second(2.0)),
         X, Y, FULL_WIDTH, FULL_HEIGHT, RESULT];
    FLOOD "SVGFEFloodElement" &SVG_ELEMENT, ["feFlood"] [X, Y, FULL_WIDTH, FULL_HEIGHT, RESULT];
    BLUR "SVGFEGaussianBlurElement" &SVG_ELEMENT, ["feGaussianBlur"]
        [IN, ("stdDeviationX", "stdDeviation", Number(0.0)),
         ("stdDeviationY", "stdDeviation", Second(0.0)), ("edgeMode", "edgeMode", Word(EDGE, 3)),
         X, Y, FULL_WIDTH, FULL_HEIGHT, RESULT];
    FE_IMAGE "SVGFEImageElement" &SVG_ELEMENT, ["feImage"]
        [ASPECT, HREF, X, Y, FULL_WIDTH, FULL_HEIGHT, RESULT];
    MERGE "SVGFEMergeElement" &SVG_ELEMENT, ["feMerge"] [X, Y, FULL_WIDTH, FULL_HEIGHT, RESULT];
    MERGE_NODE "SVGFEMergeNodeElement" &SVG_ELEMENT, ["feMergeNode"] [IN];
    MORPHOLOGY "SVGFEMorphologyElement" &SVG_ELEMENT, ["feMorphology"]
        [IN, ("operator", "operator", Word(&["erode", "dilate"], 1)),
         ("radiusX", "radius", Number(0.0)), ("radiusY", "radius", Second(0.0)),
         X, Y, FULL_WIDTH, FULL_HEIGHT, RESULT];
    OFFSET "SVGFEOffsetElement" &SVG_ELEMENT, ["feOffset"]
        [IN, ("dx", "dx", Number(0.0)), ("dy", "dy", Number(0.0)),
         X, Y, FULL_WIDTH, FULL_HEIGHT, RESULT];
    TILE "SVGFETileElement" &SVG_ELEMENT, ["feTile"] [IN, X, Y, FULL_WIDTH, FULL_HEIGHT, RESULT];
    TURBULENCE "SVGFETurbulenceElement" &SVG_ELEMENT, ["feTurbulence"]
        [("baseFrequencyX", "baseFrequency", Number(0.0)),
         ("baseFrequencyY", "baseFrequency", Second(0.0)), ("numOctaves", "numOctaves", Integer(1.0)),
         ("seed", "seed", Number(0.0)), ("stitchTiles", "stitchTiles", Word(&["stitch", "noStitch"], 2)),
         ("type", "type", Word(&["fractalNoise", "turbulence"], 2)),
         X, Y, FULL_WIDTH, FULL_HEIGHT, RESULT];
}

/// Every use of a member asks, so it has to be quick.
static BY_TAG: LazyLock<HashMap<&'static str, &'static Interface>> = LazyLock::new(|| {
    let all = ALL.iter();
    all.flat_map(|e| e.tags.iter().map(|&t| (t, &e.interface)))
        .collect()
});
pub fn for_tag(local: &str) -> &'static Interface {
    BY_TAG.get(local).copied().unwrap_or(&SVG_ELEMENT)
}

/// The numbers of the words that an element's attribute may have, which are all
/// named the same way: the start, and the words from 0 on.
static NUMBERS: &[(&Element, &str, &str)] = &[
    (
        &TEXT_CONTENT,
        "LENGTHADJUST",
        "UNKNOWN SPACING SPACINGANDGLYPHS",
    ),
    (&TEXT_PATH, "TEXTPATH_METHODTYPE", "UNKNOWN ALIGN STRETCH"),
    (&TEXT_PATH, "TEXTPATH_SPACINGTYPE", "UNKNOWN AUTO EXACT"),
    (
        &MARKER,
        "SVG_MARKERUNITS",
        "UNKNOWN USERSPACEONUSE STROKEWIDTH",
    ),
    (&MARKER, "SVG_MARKER_ORIENT", "UNKNOWN AUTO ANGLE"),
    (&GRADIENT, "SVG_SPREADMETHOD", "UNKNOWN PAD REFLECT REPEAT"),
    (
        &BLEND,
        "SVG_FEBLEND_MODE",
        "UNKNOWN NORMAL MULTIPLY SCREEN DARKEN LIGHTEN OVERLAY COLOR_DODGE \
        COLOR_BURN HARD_LIGHT SOFT_LIGHT DIFFERENCE EXCLUSION HUE SATURATION COLOR LUMINOSITY",
    ),
    (
        &COLOR_MATRIX,
        "SVG_FECOLORMATRIX_TYPE",
        "UNKNOWN MATRIX SATURATE HUEROTATE LUMINANCETOALPHA",
    ),
    (
        &TRANSFER_FUNCTION,
        "SVG_FECOMPONENTTRANSFER_TYPE",
        "UNKNOWN IDENTITY TABLE DISCRETE LINEAR GAMMA",
    ),
    (
        &COMPOSITE,
        "SVG_FECOMPOSITE_OPERATOR",
        "UNKNOWN OVER IN OUT ATOP XOR ARITHMETIC",
    ),
    (
        &CONVOLVE_MATRIX,
        "SVG_EDGEMODE",
        "UNKNOWN DUPLICATE WRAP NONE",
    ),
    (&BLUR, "SVG_EDGEMODE", "UNKNOWN DUPLICATE WRAP NONE"),
    (&DISPLACEMENT_MAP, "SVG_CHANNEL", "UNKNOWN R G B A"),
    (
        &MORPHOLOGY,
        "SVG_MORPHOLOGY_OPERATOR",
        "UNKNOWN ERODE DILATE",
    ),
    (
        &TURBULENCE,
        "SVG_TURBULENCE_TYPE",
        "UNKNOWN FRACTALNOISE TURBULENCE",
    ),
    (&TURBULENCE, "SVG_STITCHTYPE", "UNKNOWN STITCH NOSTITCH"),
];
/// Both the class and what is made of it have them.
fn add_numbers(vm: &mut Vm, i: &'static Interface, on: Obj) {
    let own = |e: &Element| std::ptr::eq(&e.interface, i);
    for (_, start, words) in NUMBERS.iter().filter(|n| own(n.0)) {
        for (n, word) in words.split_ascii_whitespace().enumerate() {
            let name = format!("{start}_{word}");
            vm.def_value(on, &name, Value::from_u32(n as u32), attr::E);
        }
    }
}

static UNIT_TYPES: Interface = Interface {
    name: "SVGUnitTypes",
    consts: &[
        ("SVG_UNIT_TYPE_UNKNOWN", 0),
        ("SVG_UNIT_TYPE_USERSPACEONUSE", 1),
        ("SVG_UNIT_TYPE_OBJECTBOUNDINGBOX", 2),
    ],
    ..INTERFACE
};

pub fn install(vm: &mut Vm) {
    crate::idl::install(vm, &UNIT_TYPES);
    let proto = crate::idl::install(vm, &SVG_ELEMENT);
    crate::idl::members(vm, proto, COMMON, &[]);
    for i in ANIMATED {
        crate::idl::install(vm, i);
    }
    lists::install(vm);
    for e in ALL {
        crate::idl::install(vm, &e.interface);
        let ctor = page(vm).ctor(&e.interface);
        add_numbers(vm, &e.interface, ctor);
    }
    for (e, attrs, methods) in MORE {
        let proto = crate::idl::install(vm, &e.interface);
        crate::idl::members(vm, proto, attrs, methods);
    }
}
/// Puts in the attributes a table lists. Each finds its line by the number of
/// the table and its own.
fn add_members(vm: &mut Vm, i: &'static Interface, proto: Obj) {
    let at = ALL.iter().position(|e| std::ptr::eq(&e.interface, i));
    let at = at.expect("only interfaces of the table have this");
    let all: Vec<Attr> = ALL[at]
        .members
        .iter()
        .enumerate()
        .map(|(k, m)| ro(m.0, animated).with((at << 8 | k) as u32))
        .collect();
    crate::idl::members(vm, proto, &all, &[]);
    add_numbers(vm, i, proto);
}

fn this(vm: &mut Vm, c: &Call) -> Res<NodeId> {
    let n = conv::this_element(vm, c)?;
    if page(vm)
        .dom
        .element(n)
        .is_some_and(|e| e.name.ns == ns!(svg))
    {
        return Ok(n);
    }
    illegal_this(vm)
}
fn is(dom: &Dom, n: NodeId, tag: &str) -> bool {
    dom.element(n)
        .is_some_and(|e| e.name.ns == ns!(svg) && &*e.name.local == tag)
}
/// What an attribute says. An address may also be written the old way.
fn written(dom: &Dom, n: NodeId, name: &str) -> Option<String> {
    let name = LocalName::from(name);
    let own = dom.attr(n, &name);
    let own = own.or_else(|| {
        let old = (&*name == "href").then(|| dom.attr_ns(n, &ns!(xlink), &name));
        old.flatten()
    });
    own.map(|t| t.to_str().to_string())
}
fn write(vm: &mut Vm, n: NodeId, name: &str, text: &str) -> Res<()> {
    page(vm)
        .dom
        .set_attr(n, LocalName::from(name), Text::from(text));
    crate::changes::settle(vm)
}
/// The numbers in a list, up to whatever is not one.
pub fn numbers(s: &str) -> Vec<f64> {
    let mut all = Vec::new();
    let mut rest = s;
    while let Some((n, more)) = shape::number(rest) {
        all.push(n);
        rest = more;
    }
    all
}

// ---- What all have ----

static COMMON: &[Attr] = &[
    ro("className", |vm, c| {
        let n = this(vm, c)?;
        kept(vm, c, "className", |vm| {
            Ok(Animated::object(vm, n, "class", Words))
        })
    }),
    ro("ownerSVGElement", |vm, c| {
        let n = this(vm, c)?;
        let up = outer(&page(vm).dom, n);
        Ok(wrap_or_null(vm, up))
    }),
    ro("viewportElement", |vm, c| {
        let n = this(vm, c)?;
        let up = outer(&page(vm).dom, n);
        Ok(wrap_or_null(vm, up))
    }),
];
/// The drawing an element is in.
fn outer(dom: &Dom, n: NodeId) -> Option<NodeId> {
    let mut at = n;
    while let Some(up) = dom.composed_parent(at) {
        if dom.element(up).is_some_and(|e| e.name.ns != ns!(svg)) || is(dom, up, "foreignObject") {
            return None;
        }
        if is(dom, up, "svg") {
            return Some(up);
        }
        at = up;
    }
    None
}
/// Something that is made once for each element and property.
fn kept(vm: &mut Vm, c: &Call, name: &str, make: impl FnOnce(&mut Vm) -> Res<Value>) -> Res<Value> {
    let o = c.this.as_object().expect("an element");
    let slot = page(vm).slots.drawing;
    let all = same(vm, o, slot, |vm| {
        Ok(vm.new_with(Obj::NONE, Kind::PLAIN).into())
    })?;
    let all = all.as_object().expect("just made");
    let key = vm.intern(name);
    if let Some(v) = vm.own_data(all, key) {
        return Ok(v);
    }
    let v = make(vm)?;
    vm.root(v);
    vm.put_new(all, key, v, attr::HIDDEN);
    Ok(v)
}

// ---- Attributes with a base value ----

fn animated(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this(vm, c)?;
    let (name, attr, what) = ALL[(c.data >> 8) as usize].members[(c.data & 255) as usize];
    kept(vm, c, name, |vm| Ok(Animated::object(vm, n, attr, what)))
}

struct Animated {
    /// The element's object, which holds the node.
    owner: Value,
    node: NodeId,
    attr: &'static str,
    what: What,
    /// The base value, when it is an object.
    base: Value,
}
impl HostData for Animated {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        m.value(self.owner);
        m.value(self.base);
    }
}
impl Animated {
    fn object(vm: &mut Vm, node: NodeId, attr: &'static str, what: What) -> Value {
        let owner = wrap(vm, node);
        let i = &ANIMATED[match what {
            Length(_) => 0,
            Number(_) | Second(_) => 1,
            Integer(_) => 2,
            Truth => 3,
            Word(..) => 4,
            Words => 5,
            Frame => 6,
            Aspect => 7,
            Transforms => 8,
            Lengths => 9,
            Numbers => 10,
            Angle => 11,
        }];
        // The two sides of a matrix are whole numbers.
        let whole = matches!(what, Second(_)) && attr == "order";
        let i = if whole { &ANIMATED[2] } else { i };
        let base = Value::UNDEFINED;
        let data = Animated {
            owner,
            node,
            attr,
            what,
            base,
        };
        new_object(vm, i, data).into()
    }
}
macro_rules! animated {
    ($($name:literal)*) => {
        static ANIMATED: &[Interface] = &[$(Interface {
            name: $name,
            attrs: &[rw("baseVal", base, set_base), ro("animVal", base)],
            ..INTERFACE
        }),*];
    };
}
animated! {
    "SVGAnimatedLength" "SVGAnimatedNumber" "SVGAnimatedInteger" "SVGAnimatedBoolean"
    "SVGAnimatedEnumeration" "SVGAnimatedString" "SVGAnimatedRect"
    "SVGAnimatedPreserveAspectRatio" "SVGAnimatedTransformList" "SVGAnimatedLengthList"
    "SVGAnimatedNumberList" "SVGAnimatedAngle"
}
fn base(vm: &mut Vm, c: &Call) -> Res<Value> {
    let Some(a) = vm.host_data::<Animated>(c.this) else {
        return illegal_this(vm);
    };
    let (n, attr, what, base, owner) = (a.node, a.attr, a.what, a.base, a.owner);
    let text = written(&page(vm).dom, n, attr);
    let number = |i: usize| {
        let all = numbers(text.as_deref().unwrap_or(""));
        all.get(i).or(all.first()).copied()
    };
    Ok(match what {
        Number(missing) if attr == "offset" => {
            let part = text.as_deref().unwrap_or("").trim();
            let whole = if part.ends_with('%') { 100.0 } else { 1.0 };
            Value::num(number(0).map_or(missing, |n| n / whole))
        }
        Number(missing) | Integer(missing) => Value::num(number(0).unwrap_or(missing)),
        Second(missing) => Value::num(number(1).unwrap_or(missing)),
        Truth => Value::bool(text.as_deref() == Some("true")),
        Words => vm.new_str(text.as_deref().unwrap_or("")),
        Word(words, missing) => {
            let text = text.as_deref().map(str::trim);
            let at = text.and_then(|t| words.iter().position(|w| *w == t));
            Value::from_u32(at.map_or(missing, |i| i as u32 + 1))
        }
        // A frame that is not there is no object at all.
        Frame if text.is_none() => Value::NULL,
        Frame => {
            let all = numbers(text.as_deref().unwrap_or(""));
            let at = |i: usize| all.get(i).copied().unwrap_or(0.0);
            // Changing it is rare enough that a new one each time does.
            rect::object(vm, Rect::new(at(0), at(1), at(2), at(3)))
        }
        _ if !base.is_undefined() => base,
        _ => {
            let made = lists::object(vm, owner, n, attr, what);
            vm.root(made);
            if let Some(a) = vm.host_data_mut::<Animated>(c.this) {
                a.base = made;
            }
            made
        }
    })
}
fn set_base(vm: &mut Vm, c: &Call) -> Res<Value> {
    let Some(a) = vm.host_data::<Animated>(c.this) else {
        return illegal_this(vm);
    };
    let (n, attr, what) = (a.node, a.attr, a.what);
    let v = c.arg(vm, 0);
    let text = match what {
        Words => crate::trusted::comply_attribute(vm, n, (&ns!(), attr), v)?.to_str(),
        Truth => vm.truthy(v).to_string(),
        Word(words, _) => {
            let i = vm.to_uint32(v)? as usize;
            match i.checked_sub(1).and_then(|i| words.get(i)) {
                Some(w) if !w.is_empty() => (*w).to_string(),
                _ => return Err(vm.type_error("There is no such value for the attribute.")),
            }
        }
        Integer(_) => conv::long(vm, v)?.to_string(),
        Number(_) => crate::css::value::number(conv::double(vm, v)?),
        Second(first) => {
            let text = written(&page(vm).dom, n, attr).unwrap_or_default();
            let first = numbers(&text).first().copied().unwrap_or(first);
            let second = conv::double(vm, v)?;
            let number = crate::css::value::number;
            format!("{} {}", number(first), number(second))
        }
        // Objects are changed and not put in the place of others.
        _ => return Ok(Value::UNDEFINED),
    };
    write(vm, n, attr, &text)?;
    Ok(Value::UNDEFINED)
}

// ---- More of some ----

type More = (
    &'static Element,
    &'static [Attr],
    &'static [crate::idl::Method],
);
static MORE: &[More] = &[
    (
        &GRAPHICS,
        &[
            ro("requiredExtensions", tokens).with(0),
            ro("systemLanguage", tokens).with(1),
            ro("nearestViewportElement", |vm, c| {
                let n = this(vm, c)?;
                let up = outer(&page(vm).dom, n);
                Ok(wrap_or_null(vm, up))
            }),
            ro("farthestViewportElement", |vm, c| {
                let mut at = this(vm, c)?;
                let mut far = None;
                while let Some(up) = outer(&page(vm).dom, at) {
                    (far, at) = (Some(up), up);
                }
                Ok(wrap_or_null(vm, far))
            }),
        ],
        &[
            op("getBBox", 0, |vm, c| {
                crate::layout::wait_for(vm, crate::layout::What::Boxes)?;
                let n = this(vm, c)?;
                let r = shape::bounds(vm, n);
                Ok(rect::object(vm, r.unwrap_or_default()))
            }),
            op("getCTM", 0, |vm, c| {
                let n = this(vm, c)?;
                Ok(place(vm, n, false))
            }),
            op("getScreenCTM", 0, |vm, c| {
                let n = this(vm, c)?;
                Ok(place(vm, n, true))
            }),
            op("getTransformToElement", 1, |vm, c| {
                let n = this(vm, c)?;
                let v = c.arg(vm, 0);
                let to = conv::element(vm, v)?;
                let (a, b) = (to_screen(vm, n, true), to_screen(vm, to, true));
                let m = matrix::invert(&b).map_or(ONE, |b| times(&b, &a));
                Ok(matrix::object(vm, m, Value::UNDEFINED))
            }),
        ],
    ),
    (
        &GEOMETRY,
        &[],
        &[
            op("getTotalLength", 0, |vm, c| {
                let n = this(vm, c)?;
                Ok(Value::num(shape::outline(vm, n).length()))
            }),
            op("getPointAtLength", 1, |vm, c| {
                let n = this(vm, c)?;
                let v = c.arg(vm, 0);
                let at = conv::double(vm, v)?;
                let (x, y) = shape::outline(vm, n).point(at);
                Ok(matrix::point(vm, [x, y, 0.0, 1.0]))
            }),
            op("isPointInFill", 0, |vm, c| {
                let n = this(vm, c)?;
                let v = c.arg(vm, 0);
                let p = matrix::point_from_dict(vm, v)?;
                Ok(Value::bool(shape::outline(vm, n).holds(p[0], p[1])))
            }),
            op("isPointInStroke", 0, |vm, c| {
                let n = this(vm, c)?;
                let v = c.arg(vm, 0);
                let p = matrix::point_from_dict(vm, v)?;
                let wide = crate::css::cascade::named(vm, (n, 0), "stroke-width");
                let wide = shape::number(&wide).map_or(1.0, |n| n.0);
                let far = shape::outline(vm, n).distance(p[0], p[1]);
                Ok(Value::bool(far <= wide / 2.0))
            }),
        ],
    ),
    (&POLYLINE, POINTS, &[]),
    (&POLYGON, POINTS, &[]),
    (
        &SVG,
        &[
            rw(
                "currentScale",
                |vm, c| this(vm, c).map(|_| Value::int(1)),
                |vm, c| this(vm, c).map(|_| Value::UNDEFINED),
            ),
            ro("currentTranslate", |vm, c| {
                this(vm, c)?;
                Ok(matrix::point(vm, [0.0, 0.0, 0.0, 1.0]))
            }),
        ],
        &[
            op("createSVGNumber", 0, |vm, c| {
                this(vm, c)?;
                Ok(lists::new_number(vm, 0.0))
            }),
            op("createSVGLength", 0, |vm, c| {
                this(vm, c)?;
                Ok(lists::new_length(vm, "0"))
            }),
            op("createSVGAngle", 0, |vm, c| {
                this(vm, c)?;
                Ok(lists::new_angle(vm))
            }),
            op("createSVGPoint", 0, |vm, c| {
                this(vm, c)?;
                Ok(matrix::point(vm, [0.0, 0.0, 0.0, 1.0]))
            }),
            op("createSVGMatrix", 0, |vm, c| {
                this(vm, c)?;
                Ok(matrix::object(vm, ONE, Value::UNDEFINED))
            }),
            op("createSVGRect", 0, |vm, c| {
                this(vm, c)?;
                Ok(rect::object(vm, Rect::default()))
            }),
            op("createSVGTransform", 0, |vm, c| {
                this(vm, c)?;
                Ok(lists::new_transform(vm, ONE))
            }),
            op("createSVGTransformFromMatrix", 0, |vm, c| {
                this(vm, c)?;
                let v = c.arg(vm, 0);
                let (m, _) = matrix::from_dict(vm, v)?;
                Ok(lists::new_transform(vm, m))
            }),
            op("getElementById", 1, |vm, c| {
                let n = this(vm, c)?;
                need(vm, c, 1)?;
                let v = c.arg(vm, 0);
                let id = conv::text(vm, v)?;
                let dom = &page(vm).dom;
                let name = kobo_dom::local_name!("id");
                let is_it = |&d: &NodeId| d != n && dom.attr(d, &name) == Some(&id);
                let found = dom.descendants(n).find(is_it).filter(|_| !id.is_empty());
                Ok(wrap_or_null(vm, found))
            }),
            op("suspendRedraw", 1, |vm, c| {
                this(vm, c).map(|_| Value::int(1))
            }),
            op("unsuspendRedraw", 1, nothing),
            op("unsuspendRedrawAll", 0, nothing),
            op("forceRedraw", 0, nothing),
            op("deselectAll", 0, nothing),
            op("pauseAnimations", 0, nothing),
            op("unpauseAnimations", 0, nothing),
            op("setCurrentTime", 1, nothing),
            op("animationsPaused", 0, |vm, c| {
                this(vm, c).map(|_| Value::TRUE)
            }),
            op("getCurrentTime", 0, |vm, c| {
                this(vm, c).map(|_| Value::int(0))
            }),
        ],
    ),
    (
        &TEXT_CONTENT,
        &[],
        &[
            op("getNumberOfChars", 0, |vm, c| {
                let n = this(vm, c)?;
                let t = page(vm).dom.text_of(n);
                Ok(Value::num(t.to_str().encode_utf16().count() as f64))
            }),
            op("getComputedTextLength", 0, |vm, c| {
                let n = this(vm, c)?;
                Ok(Value::num(shape::text_size(vm, n).0))
            }),
            op("getSubStringLength", 2, |vm, c| {
                let n = this(vm, c)?;
                let v = c.arg(vm, 1);
                let wanted = conv::unsigned_long(vm, v)?;
                let (wide, _) = shape::text_size(vm, n);
                let all = page(vm).dom.text_of(n).to_str().chars().count().max(1);
                Ok(Value::num(
                    wide * f64::from(wanted).min(all as f64) / all as f64,
                ))
            }),
        ],
    ),
    (
        &ANCHOR,
        &[ro("relList", |vm, c| {
            this(vm, c)?;
            let slot = page(vm).slots.rel_list;
            crate::element::token_list(vm, c, "rel", slot)
        })],
        &[],
    ),
    (
        &ANIMATION,
        &[ro("targetElement", |vm, c| {
            let n = this(vm, c)?;
            let up = page(vm).dom.parent(n);
            Ok(wrap_or_null(vm, up))
        })],
        &[
            op("beginElement", 0, nothing),
            op("beginElementAt", 1, nothing),
            op("endElement", 0, nothing),
            op("endElementAt", 1, nothing),
            op("getStartTime", 0, |vm, c| {
                this(vm, c).map(|_| Value::int(0))
            }),
            op("getCurrentTime", 0, |vm, c| {
                this(vm, c).map(|_| Value::int(0))
            }),
            op("getSimpleDuration", 0, |vm, c| {
                this(vm, c).map(|_| Value::int(0))
            }),
        ],
    ),
    (
        &BLUR,
        &[],
        &[op("setStdDeviation", 2, |vm, c| {
            let n = this(vm, c)?;
            let (x, y) = (c.arg(vm, 0), c.arg(vm, 1));
            let (x, y) = (conv::double(vm, x)?, conv::double(vm, y)?);
            write(vm, n, "stdDeviation", &format!("{x} {y}"))?;
            Ok(Value::UNDEFINED)
        })],
    ),
];
static POINTS: &[Attr] = &[ro("points", points), ro("animatedPoints", points)];
fn points(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this(vm, c)?;
    let owner = c.this;
    kept(vm, c, "points", |vm| Ok(lists::points(vm, owner, n)))
}
fn tokens(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this(vm, c)?;
    let name = ["requiredExtensions", "systemLanguage"][c.data as usize];
    let owner = c.this;
    kept(vm, c, name, |vm| Ok(lists::strings(vm, owner, n, name)))
}
fn nothing(vm: &mut Vm, c: &Call) -> Res<Value> {
    this(vm, c).map(|_| Value::UNDEFINED)
}

/// The matrix from an element to the drawing it is in, or to what is in view.
fn place(vm: &mut Vm, n: NodeId, screen: bool) -> Value {
    if !page(vm).dom.node(n).connected {
        return Value::NULL;
    }
    let m = to_screen(vm, n, screen);
    matrix::object(vm, m, Value::UNDEFINED)
}
pub fn to_screen(vm: &mut Vm, n: NodeId, screen: bool) -> M {
    let mut out = ONE;
    let mut at = Some(n);
    while let Some(e) = at {
        let dom = &page(vm).dom;
        if dom.element(e).is_none_or(|e| e.name.ns != ns!(svg)) {
            break;
        }
        let own = written(dom, e, "transform").map(|t| shape::transform(&t));
        if is(dom, e, "svg") {
            out = times(&fit(vm, e), &out);
            if !screen {
                break;
            }
        } else if let Some(m) = own {
            out = times(&m, &out);
        }
        at = page(vm).dom.composed_parent(e);
    }
    out
}
/// Where a part of a drawing is in what is seen, if the drawing has a box.
pub fn box_in_view(vm: &mut Vm, n: NodeId) -> Option<Rect> {
    let p = page(vm);
    if p.dom.element(n).is_none_or(|e| e.name.ns != ns!(svg)) {
        return None;
    }
    let mut all = crate::focus::flat_ancestors(p, n);
    all.find(|&a| is(&p.dom, a, "svg") && crate::layout::element(p, a).is_some())?;
    drop(all);
    let r = shape::bounds(vm, n)?;
    let m = to_screen(vm, n, true);
    let at = |x: f64, y: f64| (m[0] * x + m[4] * y + m[12], m[1] * x + m[5] * y + m[13]);
    let (right, low) = (r.x + r.width, r.y + r.height);
    let all = [at(r.x, r.y), at(right, r.y), at(r.x, low), at(right, low)];
    let (mut l, mut t, mut w, mut h) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for (x, y) in all {
        (l, t, w, h) = (l.min(x), t.min(y), w.max(x), h.max(y));
    }
    Some(Rect::new(l, t, w - l, h - t))
}
/// How a drawing puts what its `viewBox` frames into its own box, whole and in
/// the middle.
fn fit(vm: &mut Vm, svg: NodeId) -> M {
    let (wide, high) = shape::size_of(vm, svg);
    let corner =
        crate::layout::element(page(vm), svg).map_or((0.0, 0.0), |b| (b.border.x, b.border.y));
    let frame = written(&page(vm).dom, svg, "viewBox").map(|t| numbers(&t));
    let mut m = ONE;
    (m[12], m[13]) = corner;
    if let Some([x, y, w, h]) = frame.as_deref() {
        if *w > 0.0 && *h > 0.0 {
            let how = written(&page(vm).dom, svg, "preserveAspectRatio").unwrap_or_default();
            let (a, b) = (wide / w, high / h);
            let by = match () {
                () if how.trim() == "none" => (a, b),
                () if how.contains("slice") => (a.max(b), a.max(b)),
                () => (a.min(b), a.min(b)),
            };
            // How much of the room that is left comes before it.
            let part = |least: &str, most: &str| match () {
                () if how.contains(least) => 0.0,
                () if how.contains(most) => 1.0,
                () => 0.5,
            };
            (m[0], m[5]) = by;
            m[12] += (wide - w * by.0) * part("xMin", "xMax") - x * by.0;
            m[13] += (high - h * by.1) * part("YMin", "YMax") - y * by.1;
        }
    }
    m
}

#[cfg(test)]
mod tests {
    use crate::live::{LivePage, Options};
    use crate::net::Offline;

    fn page(html: &str) -> LivePage {
        let net = Box::new(Offline::new());
        let mut p = LivePage::new("https://example.org/", Options::default(), net);
        p.read(html);
        p.end();
        p
    }

    #[test]
    fn a_changed_item_of_a_list_is_written_into_the_attribute() {
        let mut p = page(
            "<svg><g id=g transform='translate(5,6) rotate(90)'></g>\
             <polyline id=l points='1,2 3,4'/></svg>",
        );
        let mut is = |code: &str, wanted: &str| {
            assert_eq!(p.eval(code).as_deref(), Ok(wanted), "{code}");
        };
        is("g.transform.baseVal[1].angle", "90");
        is(
            "g.transform.baseVal[0].setTranslate(1, 2); g.getAttribute('transform')",
            "translate(1 2) rotate(90)",
        );
        is(
            "g.transform.baseVal.consolidate().matrix.b + ' ' + g.getAttribute('transform')",
            "1 matrix(0 1 -1 0 1 2)",
        );
        is("l.points[1].x = 9; l.getAttribute('points')", "1 2 9 4");
    }

    #[test]
    fn a_length_is_told_in_dots_and_kept_in_its_unit() {
        let mut p = page("<svg viewBox='0 0 100 50'><rect id=r width='10%'></rect></svg>");
        let code = "let w = r.width.baseVal, was = w.value; w.value = 20; \
                    was + ' ' + w.valueAsString + ' ' + r.getBBox().width";
        assert_eq!(p.eval(code).as_deref(), Ok("10 20% 20"));
    }
}
