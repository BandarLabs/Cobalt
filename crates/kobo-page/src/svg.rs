//! The interfaces of drawings: what kind of element each is, and its
//! attributes as objects with a `baseVal`.
//!
//! The value an attribute is animated to is an object of its own, which scripts
//! read and never change.

pub mod hit;
mod lists;
mod meets;
pub mod moves;
pub mod segments;
pub(crate) mod shape;
mod text;

pub use lists::{before_read, matrix_changed, may_change};
pub use shape::number;

use crate::conv;
use crate::css::matrix::{times, M, ONE};
use crate::html::SVG_ELEMENT;
use crate::idl::{illegal_this, need, new_object, op, ro, rw, same, Attr, Interface, INTERFACE};
use crate::matrix;
use crate::matrix::plane;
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

pub struct Element {
    pub interface: Interface,
    tags: &'static [&'static str],
    members: &'static [Member],
}
macro_rules! elements {
    ($($id:ident $name:literal $parent:expr, [$($tag:literal),*] [$($member:expr),* $(,)?];)*) => {
        $(pub static $id: Element = Element {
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
/// How far a filter or a mask reaches out of what it is for.
const OUT_X: Member = ("x", "x", Length("-10%"));
const OUT_Y: Member = ("y", "y", Length("-10%"));
const OUT_WIDTH: Member = ("width", "width", Length("120%"));
const OUT_HEIGHT: Member = ("height", "height", Length("120%"));
const IN_X: Member = ("x", "x", Length("0%"));
const IN_Y: Member = ("y", "y", Length("0%"));
const VIEW_BOX: Member = ("viewBox", "viewBox", Frame);
const ASPECT: Member = ("preserveAspectRatio", "preserveAspectRatio", Aspect);
const IN: Member = ("in1", "in", Words);
const IN2: Member = ("in2", "in2", Words);
const RESULT: Member = ("result", "result", Words);
const KERNEL_X: Member = ("kernelUnitLengthX", "kernelUnitLength", Number(0.0));
const KERNEL_Y: Member = ("kernelUnitLengthY", "kernelUnitLength", Second(0.0));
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
        [("x1", "x1", Length("0%")), ("y1", "y1", Length("0%")), ("x2", "x2", Length("100%")),
         ("y2", "y2", Length("0%"))];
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
         ("maskContentUnits", "maskContentUnits", Word(UNITS, 1)),
         OUT_X, OUT_Y, OUT_WIDTH, OUT_HEIGHT];
    ANIMATION "SVGAnimationElement" &SVG_ELEMENT, [] [];
    ANIMATE "SVGAnimateElement" &ANIMATION.interface, ["animate"] [];
    SET "SVGSetElement" &ANIMATION.interface, ["set"] [];
    ANIMATE_MOTION "SVGAnimateMotionElement" &ANIMATION.interface, ["animateMotion"] [];
    ANIMATE_TRANSFORM "SVGAnimateTransformElement" &ANIMATION.interface, ["animateTransform"] [];
    M_PATH "SVGMPathElement" &SVG_ELEMENT, ["mpath"] [HREF];
    FILTER "SVGFilterElement" &SVG_ELEMENT, ["filter"]
        [("filterUnits", "filterUnits", Word(UNITS, 2)),
         ("primitiveUnits", "primitiveUnits", Word(UNITS, 1)),
         OUT_X, OUT_Y, OUT_WIDTH, OUT_HEIGHT, HREF];
    BLEND "SVGFEBlendElement" &SVG_ELEMENT, ["feBlend"]
        [IN, IN2, ("mode", "mode", Word(&["normal", "multiply", "screen", "darken", "lighten",
            "overlay", "color-dodge", "color-burn", "hard-light", "soft-light", "difference",
            "exclusion", "hue", "saturation", "color", "luminosity"], 1)),
         IN_X, IN_Y, FULL_WIDTH, FULL_HEIGHT, RESULT];
    COLOR_MATRIX "SVGFEColorMatrixElement" &SVG_ELEMENT, ["feColorMatrix"]
        [IN, ("type", "type", Word(&["matrix", "saturate", "hueRotate", "luminanceToAlpha"], 1)),
         ("values", "values", Numbers), IN_X, IN_Y, FULL_WIDTH, FULL_HEIGHT, RESULT];
    COMPONENT_TRANSFER "SVGFEComponentTransferElement" &SVG_ELEMENT, ["feComponentTransfer"]
        [IN, IN_X, IN_Y, FULL_WIDTH, FULL_HEIGHT, RESULT];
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
            Word(&["over", "in", "out", "atop", "xor", "arithmetic", "lighter"], 1)),
         ("k1", "k1", Number(0.0)), ("k2", "k2", Number(0.0)), ("k3", "k3", Number(0.0)),
         ("k4", "k4", Number(0.0)), IN_X, IN_Y, FULL_WIDTH, FULL_HEIGHT, RESULT];
    CONVOLVE_MATRIX "SVGFEConvolveMatrixElement" &SVG_ELEMENT, ["feConvolveMatrix"]
        [IN, ("orderX", "order", Integer(3.0)), ("orderY", "order", Second(3.0)),
         ("kernelMatrix", "kernelMatrix", Numbers), ("divisor", "divisor", Number(1.0)),
         ("bias", "bias", Number(0.0)), KERNEL_X, KERNEL_Y, ("targetX", "targetX", Integer(0.0)),
         ("targetY", "targetY", Integer(0.0)), ("edgeMode", "edgeMode", Word(EDGE, 1)),
         ("preserveAlpha", "preserveAlpha", Truth), IN_X, IN_Y, FULL_WIDTH, FULL_HEIGHT, RESULT];
    DIFFUSE_LIGHTING "SVGFEDiffuseLightingElement" &SVG_ELEMENT, ["feDiffuseLighting"]
        [IN, ("surfaceScale", "surfaceScale", Number(1.0)),
         ("diffuseConstant", "diffuseConstant", Number(1.0)), KERNEL_X, KERNEL_Y,
         IN_X, IN_Y, FULL_WIDTH, FULL_HEIGHT, RESULT];
    SPECULAR_LIGHTING "SVGFESpecularLightingElement" &SVG_ELEMENT, ["feSpecularLighting"]
        [IN, ("surfaceScale", "surfaceScale", Number(1.0)),
         ("specularConstant", "specularConstant", Number(1.0)),
         ("specularExponent", "specularExponent", Number(1.0)), KERNEL_X, KERNEL_Y,
         IN_X, IN_Y, FULL_WIDTH, FULL_HEIGHT, RESULT];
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
         IN_X, IN_Y, FULL_WIDTH, FULL_HEIGHT, RESULT];
    DROP_SHADOW "SVGFEDropShadowElement" &SVG_ELEMENT, ["feDropShadow"]
        [IN, ("dx", "dx", Number(2.0)), ("dy", "dy", Number(2.0)),
         ("stdDeviationX", "stdDeviation", Number(2.0)),
         ("stdDeviationY", "stdDeviation", Second(2.0)),
         IN_X, IN_Y, FULL_WIDTH, FULL_HEIGHT, RESULT];
    FLOOD "SVGFEFloodElement" &SVG_ELEMENT, ["feFlood"] [IN_X, IN_Y, FULL_WIDTH, FULL_HEIGHT, RESULT];
    BLUR "SVGFEGaussianBlurElement" &SVG_ELEMENT, ["feGaussianBlur"]
        [IN, ("stdDeviationX", "stdDeviation", Number(0.0)),
         ("stdDeviationY", "stdDeviation", Second(0.0)), ("edgeMode", "edgeMode", Word(EDGE, 3)),
         IN_X, IN_Y, FULL_WIDTH, FULL_HEIGHT, RESULT];
    FE_IMAGE "SVGFEImageElement" &SVG_ELEMENT, ["feImage"]
        [ASPECT, HREF, IN_X, IN_Y, FULL_WIDTH, FULL_HEIGHT, RESULT];
    MERGE "SVGFEMergeElement" &SVG_ELEMENT, ["feMerge"] [IN_X, IN_Y, FULL_WIDTH, FULL_HEIGHT, RESULT];
    MERGE_NODE "SVGFEMergeNodeElement" &SVG_ELEMENT, ["feMergeNode"] [IN];
    MORPHOLOGY "SVGFEMorphologyElement" &SVG_ELEMENT, ["feMorphology"]
        [IN, ("operator", "operator", Word(&["erode", "dilate"], 1)),
         ("radiusX", "radius", Number(0.0)), ("radiusY", "radius", Second(0.0)),
         IN_X, IN_Y, FULL_WIDTH, FULL_HEIGHT, RESULT];
    OFFSET "SVGFEOffsetElement" &SVG_ELEMENT, ["feOffset"]
        [IN, ("dx", "dx", Number(0.0)), ("dy", "dy", Number(0.0)),
         IN_X, IN_Y, FULL_WIDTH, FULL_HEIGHT, RESULT];
    TILE "SVGFETileElement" &SVG_ELEMENT, ["feTile"] [IN, IN_X, IN_Y, FULL_WIDTH, FULL_HEIGHT, RESULT];
    TURBULENCE "SVGFETurbulenceElement" &SVG_ELEMENT, ["feTurbulence"]
        [("baseFrequencyX", "baseFrequency", Number(0.0)),
         ("baseFrequencyY", "baseFrequency", Second(0.0)), ("numOctaves", "numOctaves", Integer(1.0)),
         ("seed", "seed", Number(0.0)), ("stitchTiles", "stitchTiles", Word(&["stitch", "noStitch"], 2)),
         ("type", "type", Word(&["fractalNoise", "turbulence"], 2)),
         IN_X, IN_Y, FULL_WIDTH, FULL_HEIGHT, RESULT];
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
        "UNKNOWN OVER IN OUT ATOP XOR ARITHMETIC LIGHTER",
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
    let moving = crate::idl::install(vm, &ANIMATION.interface);
    crate::handler::install(vm, moving, crate::handler::MOVING);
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
pub fn written(dom: &Dom, n: NodeId, name: &str) -> Option<String> {
    let name = LocalName::from(name);
    let own = dom.attr(n, &name);
    let own = own.or_else(|| {
        let old = (&*name == "href").then(|| dom.attr_ns(n, &ns!(xlink), &name));
        old.flatten()
    });
    own.map(|t| t.to_str().to_string())
}
/// Writes what an attribute says, an address where the old one is.
pub fn write(vm: &mut Vm, n: NodeId, name: &str, text: &str) -> Res<()> {
    let dom = &mut page(vm).dom;
    let local = LocalName::from(name);
    let is_old = name == "href" && !dom.has_attr(n, &local);
    if is_old && dom.attr_ns(n, &ns!(xlink), &local).is_some() {
        let name = kobo_dom::QualName::new(None, ns!(xlink), local);
        dom.set_attr_named(n, name, Text::from(text));
    } else {
        dom.set_attr(n, local, Text::from(text));
    }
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
/// How many times as large as usual the drawing around a part, or that this is,
/// is by `zoom`. What is in it tells its lengths as if there were none.
pub fn zoom_of(vm: &mut Vm, n: NodeId) -> f64 {
    let dom = &page(vm).dom;
    if !dom.node(n).connected {
        return 1.0;
    }
    let mut top = n;
    while let Some(up) = outer(dom, top) {
        top = up;
    }
    crate::css::cascade::base(vm, (top, 0)).zoom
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
    /// The base value and the one that is shown, when they are objects.
    base: [Value; 2],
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
        self.base.iter().for_each(|v| m.value(*v));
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
        let base = [Value::UNDEFINED; 2];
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
            attrs: &[rw("baseVal", base, set_base), ro("animVal", base).with(1)],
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
/// The numbers an attribute holds, which has room for one or two of them.
fn few(text: &str, most: usize) -> Option<Vec<f64>> {
    let all = shape::whole_list(text)?;
    (1..=most).contains(&all.len()).then_some(all)
}
fn base(vm: &mut Vm, c: &Call) -> Res<Value> {
    let Some(a) = vm.host_data::<Animated>(c.this) else {
        return illegal_this(vm);
    };
    let still = c.data == 1;
    let (n, attr, what, owner) = (a.node, a.attr, a.what, a.owner);
    let base = a.base[c.data as usize];
    let text = match still {
        true => shape::shown(vm, n, attr),
        false => written(&page(vm).dom, n, attr),
    };
    let said = text.as_deref().unwrap_or("");
    Ok(match what {
        Number(missing) if attr == "offset" => {
            let (part, whole) = match said.trim().strip_suffix('%') {
                Some(part) if part.ends_with(|c: char| c.is_ascii_whitespace()) => ("", 1.0),
                Some(part) => (part, 100.0),
                None => (said, 1.0),
            };
            let n = few(part, 1).map_or(missing, |n| n[0] / whole);
            Value::num(f64::from(n as f32))
        }
        Number(missing) | Integer(missing) => {
            let pair = matches!(
                attr,
                "order" | "kernelUnitLength" | "stdDeviation" | "radius" | "baseFrequency"
            );
            let n = few(said, 1 + usize::from(pair)).map_or(missing, |n| n[0]);
            if matches!(what, Integer(_)) && n.fract() != 0.0 {
                return Ok(Value::num(missing));
            }
            Value::num(f64::from(n as f32))
        }
        Second(missing) => {
            let all = few(said, 2);
            let n = all.and_then(|n| n.last().copied()).unwrap_or(missing);
            Value::num(f64::from(n as f32))
        }
        Truth => Value::bool(said == "true"),
        Words => vm.new_str(said),
        Word(words, missing) => {
            let said = said.trim();
            if attr == "orient" && shape::number(said).is_some() {
                return Ok(Value::int(2));
            }
            let at = words.iter().position(|w| *w == said && !w.is_empty());
            Value::from_u32(at.map_or(missing, |i| i as u32 + 1))
        }
        Frame => {
            let all = shape::whole_list(said).unwrap_or_default();
            // One that is not there is an empty one at the corner.
            let r = match all[..] {
                [x, y, w, h] if w >= 0.0 && h >= 0.0 => Rect::new(x, y, w, h),
                _ => Rect::default(),
            };
            if !base.is_undefined() {
                rect::renew(vm, base, r);
                return Ok(base);
            }
            let made = rect::object_of(vm, r, if still { Value::NULL } else { c.this });
            keep(vm, c, made)
        }
        _ if !base.is_undefined() => base,
        _ => {
            let made = lists::object(vm, owner, n, attr, what, still);
            keep(vm, c, made)
        }
    })
}
fn keep(vm: &mut Vm, c: &Call, made: Value) -> Value {
    vm.root(made);
    if let Some(a) = vm.host_data_mut::<Animated>(c.this) {
        a.base[c.data as usize] = made;
    }
    made
}
/// A frame that belongs to an attribute was given other numbers. That of a
/// value that is only shown belongs to nothing and keeps its own.
pub fn frame_changed(vm: &mut Vm, of: Value, r: Rect) -> Res<()> {
    let Some(a) = vm.host_data::<Animated>(of) else {
        return lists::read_only(vm);
    };
    let (n, attr) = (a.node, a.attr);
    let all = [r.x, r.y, r.width, r.height].map(crate::css::value::number);
    write(vm, n, attr, &all.join(" "))
}
fn set_base(vm: &mut Vm, c: &Call) -> Res<Value> {
    let Some(a) = vm.host_data::<Animated>(c.this) else {
        return illegal_this(vm);
    };
    let (n, attr, what) = (a.node, a.attr, a.what);
    let v = c.arg(vm, 0);
    if matches!(what, Second(_)) && attr == "order" {
        return set_number(vm, c, n, attr, what, |vm, v| {
            Ok(f64::from(conv::long(vm, v)?))
        });
    }
    let text = match what {
        Words => crate::trusted::comply_attribute(vm, n, (&ns!(), attr), v)?.to_str(),
        Truth => vm.truthy(v).to_string(),
        Word(words, _) => {
            let i = vm.to_uint32(v)? as usize;
            match i.checked_sub(1).and_then(|i| words.get(i)) {
                Some(w) if !w.is_empty() => (*w).to_string(),
                Some(_) => "0".into(),
                _ => return Err(vm.type_error("There is no such value for the attribute.")),
            }
        }
        Integer(_) => {
            return set_number(vm, c, n, attr, what, |vm, v| {
                Ok(f64::from(conv::long(vm, v)?))
            })
        }
        Number(_) | Second(_) => return set_number(vm, c, n, attr, what, conv::float),
        // Objects are changed and not put in the place of others.
        _ => return Ok(Value::UNDEFINED),
    };
    write(vm, n, attr, &text)?;
    Ok(Value::UNDEFINED)
}

/// Writes a number, beside the other one where an attribute has two.
fn set_number(
    vm: &mut Vm,
    c: &Call,
    n: NodeId,
    attr: &str,
    what: What,
    read: impl FnOnce(&mut Vm, Value) -> Res<f64>,
) -> Res<Value> {
    let v = c.arg(vm, 0);
    let new = read(vm, v)?;
    let old = written(&page(vm).dom, n, attr).and_then(|t| few(&t, 2));
    let number = crate::css::value::number;
    let text = match (what, old.as_deref()) {
        (Second(first), old) => {
            let first = old.map_or(first, |o| o[0]);
            format!("{} {}", number(first), number(new))
        }
        (_, Some([_, second])) => format!("{} {}", number(new), number(*second)),
        _ => number(new),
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
    (&ANIMATION, moves::OF_ELEMENTS, moves::ELEMENT_METHODS),
    (&SVG, &[], moves::DRAWING_METHODS),
    (
        &GRAPHICS,
        &[
            ro("requiredExtensions", tokens).with(0),
            ro("systemLanguage", tokens).with(1),
        ],
        &[
            op("getBBox", 0, |vm, c| {
                crate::layout::wait_for(vm, crate::layout::What::Boxes)?;
                let n = this(vm, c)?;
                // What is left out itself has no box, though what is in it has
                // the one that it would have.
                let r = match page(vm).dom.node(n).connected
                    && &*crate::css::cascade::named(vm, (n, 0), "display") == "none"
                {
                    true => None,
                    false => shape::bounds(vm, n),
                };
                Ok(rect::drawn(vm, r.unwrap_or_default()))
            }),
            op("getCTM", 0, |vm, c| {
                let n = this(vm, c)?;
                Ok(place(vm, n, false))
            }),
            op("getScreenCTM", 0, |vm, c| {
                let n = this(vm, c)?;
                Ok(place(vm, n, true))
            }),
        ],
    ),
    (
        &GEOMETRY,
        &[],
        &[
            op("getTotalLength", 0, |vm, c| {
                let n = this(vm, c)?;
                Ok(Value::num(shape::outline(vm, n).length() + 0.0))
            }),
            op("getPointAtLength", 1, |vm, c| {
                need(vm, c, 1)?;
                let n = this(vm, c)?;
                let v = c.arg(vm, 0);
                let at = conv::float(vm, v)?;
                let line = shape::outline(vm, n);
                if line.0.iter().all(Vec::is_empty) {
                    let why = "There is no path to go along.";
                    return Err(crate::error::dom_error(vm, "InvalidStateError", why));
                }
                let (x, y) = line.point(at);
                Ok(matrix::point(vm, [x, y, 0.0, 1.0]))
            }),
            op("isPointInFill", 0, |vm, c| {
                let n = this(vm, c)?;
                let v = c.arg(vm, 0);
                let p = matrix::point_from_dict(vm, v)?;
                let rule = crate::css::cascade::named(vm, (n, 0), "fill-rule");
                let line = shape::outline(vm, n);
                let odd = &*rule == "evenodd";
                Ok(Value::bool(line.takes(p[0], p[1], odd)))
            }),
            op("isPointInStroke", 0, |vm, c| {
                let n = this(vm, c)?;
                let v = c.arg(vm, 0);
                let p = matrix::point_from_dict(vm, v)?;
                if !(p[0].is_finite() && p[1].is_finite()) {
                    return Ok(Value::FALSE);
                }
                let line = shape::outline(vm, n);
                let m = to_screen(vm, n, true);
                Ok(Value::bool(hit::is_on_line(vm, n, &line, &m, (p[0], p[1]))))
            }),
        ],
    ),
    (&PATH, &[], segments::METHODS),
    (&SCRIPT, crate::script::OF_DRAWINGS, &[]),
    (&POLYLINE, POINTS, &[]),
    (&POLYGON, POINTS, &[]),
    (
        &SVG,
        &[
            rw(
                "currentScale",
                |vm, c| {
                    let n = this(vm, c)?;
                    let own = page(vm).part::<Scales>().0.get(&n).copied();
                    Ok(Value::num(own.unwrap_or(1.0)))
                },
                |vm, c| {
                    let n = this(vm, c)?;
                    let v = c.arg(vm, 0);
                    let by = conv::float(vm, v)?;
                    if outer(&page(vm).dom, n).is_none() {
                        page(vm).part::<Scales>().0.insert(n, by);
                    }
                    Ok(Value::UNDEFINED)
                },
            ),
            ro("currentTranslate", |vm, c| {
                let n = this(vm, c)?;
                // One within another has none that could be changed.
                let of = match outer(&page(vm).dom, n) {
                    Some(_) => Value::NULL,
                    None => Value::UNDEFINED,
                };
                kept(vm, c, "currentTranslate", |vm| {
                    Ok(matrix::point_of(vm, [0.0, 0.0, 0.0, 1.0], of))
                })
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
                Ok(matrix::drawn_point(vm, [0.0, 0.0, 0.0, 1.0]))
            }),
            op("createSVGMatrix", 0, |vm, c| {
                this(vm, c)?;
                Ok(matrix::object(vm, ONE, Value::UNDEFINED))
            }),
            op("createSVGRect", 0, |vm, c| {
                this(vm, c)?;
                Ok(rect::drawn(vm, Rect::default()))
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
            op("deselectAll", 0, |vm, c| {
                this(vm, c)?;
                crate::selection::clear(vm);
                Ok(Value::UNDEFINED)
            }),
            op("getIntersectionList", 2, all_in).with(0),
            op("getEnclosureList", 2, all_in).with(1),
            op("checkIntersection", 2, is_in).with(0),
            op("checkEnclosure", 2, is_in).with(1),
        ],
    ),
    (
        &MARKER,
        &[],
        &[
            op("setOrientToAuto", 0, |vm, c| {
                let n = this(vm, c)?;
                write(vm, n, "orient", "auto")?;
                Ok(Value::UNDEFINED)
            }),
            op("setOrientToAngle", 1, |vm, c| {
                let n = this(vm, c)?;
                need(vm, c, 1)?;
                let v = c.arg(vm, 0);
                let angle = lists::angle(vm, v)?;
                write(vm, n, "orient", &angle)?;
                Ok(Value::UNDEFINED)
            }),
        ],
    ),
    (
        &TEXT_CONTENT,
        &[],
        &[
            op("getNumberOfChars", 0, |vm, c| {
                let n = this(vm, c)?;
                Ok(Value::num(text::of(vm, n).part(n).len() as f64))
            }),
            op("getComputedTextLength", 0, |vm, c| {
                let n = this(vm, c)?;
                Ok(Value::num(text::of(vm, n).long(n, 0..usize::MAX)))
            }),
            op("getSubStringLength", 2, |vm, c| {
                need(vm, c, 2)?;
                let (n, from, laid) = letter(vm, c)?;
                let v = c.arg(vm, 1);
                let many = conv::unsigned_long(vm, v)? as usize;
                let to = from.saturating_add(many);
                Ok(Value::num(laid.long(n, from..to)))
            }),
            op("getStartPositionOfChar", 1, |vm, c| {
                let (n, i, laid) = letter(vm, c)?;
                let (x, y) = laid.first_of(n, i).ends()[0];
                Ok(matrix::point(vm, [x, y, 0.0, 1.0]))
            }),
            op("getEndPositionOfChar", 1, |vm, c| {
                let (n, i, laid) = letter(vm, c)?;
                let (x, y) = laid.first_of(n, i).ends()[1];
                Ok(matrix::point(vm, [x, y, 0.0, 1.0]))
            }),
            op("getExtentOfChar", 1, |vm, c| {
                let (n, i, laid) = letter(vm, c)?;
                Ok(rect::object(vm, text::extent(laid.first_of(n, i))))
            }),
            op("getRotationOfChar", 1, |vm, c| {
                let (n, i, laid) = letter(vm, c)?;
                Ok(Value::num(laid.first_of(n, i).turn))
            }),
            op("getCharNumAtPosition", 0, |vm, c| {
                let n = this(vm, c)?;
                let v = c.arg(vm, 0);
                let p = matrix::point_from_dict(vm, v)?;
                let laid = text::of(vm, n);
                let own = laid.part(n);
                let at = own.iter().rposition(|s| s.holds((p[0], p[1])));
                Ok(at.map_or(Value::int(-1), |i| Value::num(i as f64)))
            }),
            op("selectSubString", 2, |vm, c| {
                need(vm, c, 2)?;
                let (n, at, laid) = letter(vm, c)?;
                let v = c.arg(vm, 1);
                let many = conv::unsigned_long(vm, v)? as usize;
                if let Some([start, end]) = laid.between(n, at, many) {
                    crate::selection::mark(vm, start, end);
                }
                Ok(Value::UNDEFINED)
            }),
        ],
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
/// How much a script has enlarged a drawing, which nobody sees.
#[derive(Default)]
struct Scales(HashMap<NodeId, f64>);
impl crate::page::Part for Scales {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}
static POINTS: &[Attr] = &[
    ro("points", points).with(0),
    ro("animatedPoints", points).with(1),
];
fn points(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this(vm, c)?;
    let owner = c.this;
    let still = c.data == 1;
    let name = ["points", "animatedPoints"][usize::from(still)];
    kept(vm, c, name, |vm| Ok(lists::points(vm, owner, n, still)))
}
fn tokens(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this(vm, c)?;
    let name = ["requiredExtensions", "systemLanguage"][c.data as usize];
    let owner = c.this;
    kept(vm, c, name, |vm| Ok(lists::strings(vm, owner, n, name)))
}
fn is_in(vm: &mut Vm, c: &Call) -> Res<Value> {
    let svg = this(vm, c)?;
    need(vm, c, 2)?;
    let (n, room) = (c.arg(vm, 0), c.arg(vm, 1));
    let n = conv::element(vm, n)?;
    let room = rect::from_dict(vm, room)?;
    let is_inside = page(vm).dom.contains(svg, n);
    Ok(Value::bool(
        is_inside && meets::is_within(vm, svg, n, room, c.data == 1),
    ))
}
fn all_in(vm: &mut Vm, c: &Call) -> Res<Value> {
    let svg = this(vm, c)?;
    need(vm, c, 2)?;
    let (room, of) = (c.arg(vm, 0), c.arg(vm, 1));
    let room = rect::from_dict(vm, room)?;
    let of = if of.is_nullish() {
        svg
    } else {
        conv::element(vm, of)?
    };
    let all: Vec<NodeId> = page(vm).dom.descendants(of).collect();
    let all = all.into_iter().filter(|&n| {
        shape::is_shape(&page(vm).dom, n) && meets::is_one_within(vm, svg, n, room, c.data == 1)
    });
    let all = all.collect();
    Ok(crate::lists::fixed(vm, all))
}
/// The letter of a text that a script names by its number.
fn letter(vm: &mut Vm, c: &Call) -> Res<(NodeId, usize, std::rc::Rc<text::Laid>)> {
    need(vm, c, 1)?;
    let n = this(vm, c)?;
    let v = c.arg(vm, 0);
    let i = conv::unsigned_long(vm, v)? as usize;
    let laid = text::of(vm, n);
    if i >= laid.part(n).len() {
        let why = "The text has no letter with this number.";
        return Err(crate::error::dom_error(vm, "IndexSizeError", why));
    }
    Ok((n, i, laid))
}
fn nothing(vm: &mut Vm, c: &Call) -> Res<Value> {
    this(vm, c).map(|_| Value::UNDEFINED)
}

/// The matrix from an element to the drawing it is in, or to what is in view.
fn place(vm: &mut Vm, n: NodeId, screen: bool) -> Value {
    let m = to_screen(vm, n, screen);
    matrix::object(vm, m, Value::UNDEFINED)
}
pub fn to_screen(vm: &mut Vm, n: NodeId, screen: bool) -> M {
    climb(vm, n, screen, true)
}
/// The way from the room of an element to that within the box of the whole
/// drawing, wherever this is seen.
pub fn to_whole(vm: &mut Vm, n: NodeId) -> M {
    climb(vm, n, true, false)
}
fn climb(vm: &mut Vm, n: NodeId, screen: bool, is_seen: bool) -> M {
    let mut out = ONE;
    let mut at = Some(n);
    while let Some(e) = at {
        let dom = &page(vm).dom;
        if dom.element(e).is_none_or(|e| e.name.ns != ns!(svg)) {
            break;
        }
        let is_svg = is(dom, e, "svg");
        let is_outer = is_svg && outer(dom, e).is_none();
        if is_svg {
            out = times(&fit(vm, e), &out);
            if !screen && (e != n || is_outer) {
                break;
            }
        }
        if is_outer {
            // Its own moves are those of a box, and in what is around it.
            if is_seen {
                out = times(&seen(vm, e), &out);
            }
            break;
        }
        if let Some(m) = shape::moved_by(vm, e) {
            out = times(&m, &out);
        }
        at = page(vm).dom.composed_parent(e);
    }
    out
}
/// The way from the room within the box of a drawing to what is seen, with how
/// much larger that is by `zoom`.
fn seen(vm: &mut Vm, svg: NodeId) -> M {
    let zoom = zoom_of(vm, svg);
    let larger = plane([zoom, 0.0, 0.0, zoom, 0.0, 0.0]);
    let found = crate::geometry::ask(vm, |b, p| b.content_seen(p, svg)).flatten();
    if let Some((m, _)) = found {
        return times(&plane(m), &larger);
    }
    let corner = crate::layout::element(page(vm), svg).map(|b| (b.border.x, b.border.y));
    let (x, y) = corner.unwrap_or_default();
    times(&plane([1.0, 0.0, 0.0, 1.0, x, y]), &larger)
}
/// Where a part of a drawing is in what is seen, if the drawing has a box and
/// the part is drawn.
pub fn box_in_view(vm: &mut Vm, n: NodeId) -> Option<Rect> {
    let (m, r) = place_in_view(vm, n)?;
    Some(around(&m, r))
}
/// The same before it is moved, and what moves it.
pub fn place_in_view(vm: &mut Vm, n: NodeId) -> Option<(M, Rect)> {
    let p = page(vm);
    if p.dom.element(n).is_none_or(|e| e.name.ns != ns!(svg)) {
        return None;
    }
    let mut all = crate::focus::flat_ancestors(p, n);
    all.find(|&a| is(&p.dom, a, "svg") && crate::layout::element(p, a).is_some())?;
    drop(all);
    if !shape::is_drawn(vm, n) {
        return None;
    }
    let r = shape::bounds(vm, n)?;
    Some((to_screen(vm, n, true), r))
}
/// How wide and how high a part of a drawing that has no box is, before
/// anything moves it. `None` for one that is not drawn.
pub fn size_alone(vm: &mut Vm, n: NodeId) -> Option<(f64, f64)> {
    let p = page(vm);
    let is_part = p.dom.element(n).is_some_and(|e| e.name.ns == ns!(svg));
    if !is_part || !p.dom.node(n).connected || !shape::is_drawn(vm, n) {
        return None;
    }
    let dom = &page(vm).dom;
    if is(dom, n, "svg") && outer(dom, n).is_none() {
        // One that stands in a part of the page within another drawing.
        return Some(shape::size_of(vm, n));
    }
    let r = shape::bounds(vm, n)?;
    Some((r.width, r.height))
}
/// The text of a drawing that a node is, laid out, with the way from there to
/// what is seen. `None` for what is no text of a drawing that is shown.
fn text_in_view(vm: &mut Vm, n: NodeId) -> Option<(std::rc::Rc<text::Laid>, M)> {
    let dom = &page(vm).dom;
    let up = match dom.is_text(n) {
        true => dom.parent(n)?,
        false => n,
    };
    dom.element(up).filter(|e| e.name.ns == ns!(svg))?;
    let laid = text::of(vm, up);
    if laid.signs.is_empty() {
        return None;
    }
    Some((laid, to_screen(vm, up, true)))
}
/// Where some letters of a text in a drawing are in what is seen. `None` if the
/// node is no such text.
pub fn letters_in_view(vm: &mut Vm, n: NodeId, from: u32, to: u32) -> Option<Vec<Rect>> {
    let (laid, m) = text_in_view(vm, n)?;
    let all = laid.runs_of(n, from..to).into_iter().filter_map(|run| {
        let mut all = None;
        run.around(&ONE, &mut all);
        all.map(|[l, t, r, b]| around(&m, Rect::new(l, t, r - l, b - t)))
    });
    Some(all.collect())
}
/// The place in the text of a drawing that is nearest to a place in view, if
/// that is on one of its letters.
pub fn letter_at(vm: &mut Vm, n: NodeId, (x, y): (f64, f64)) -> Option<(NodeId, u32)> {
    let (laid, m) = text_in_view(vm, n)?;
    let [x, y, ..] = matrix::moved(&matrix::invert(&m)?, [x, y, 0.0, 1.0]);
    laid.place_at((x, y))
}
/// The box around a rectangle that was moved by a matrix.
fn around(m: &M, r: Rect) -> Rect {
    let at = |x: f64, y: f64| (m[0] * x + m[4] * y + m[12], m[1] * x + m[5] * y + m[13]);
    let (right, low) = (r.x + r.width, r.y + r.height);
    let all = [at(r.x, r.y), at(right, r.y), at(r.x, low), at(right, low)];
    let (mut l, mut t, mut w, mut h) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for (x, y) in all {
        (l, t, w, h) = (l.min(x), t.min(y), w.max(x), h.max(y));
    }
    Rect::new(l, t, w - l, h - t)
}
/// How a drawing puts what its `viewBox` frames into its own room, whole and in
/// the middle, as if nothing were enlarged by `zoom`. One in another is also put
/// where it says.
pub fn fit(vm: &mut Vm, svg: NodeId) -> M {
    let size = shape::size_of(vm, svg);
    let m = framed(vm, svg, size);
    if outer(&page(vm).dom, svg).is_none() {
        return m;
    }
    let x = shape::length(vm, svg, "x").unwrap_or(0.0);
    let y = shape::length(vm, svg, "y").unwrap_or(0.0);
    times(&plane([1.0, 0.0, 0.0, 1.0, x, y]), &m)
}
/// How a `viewBox` is put into a room of that size.
fn framed(vm: &mut Vm, n: NodeId, (wide, high): (f64, f64)) -> M {
    let Some([x, y, w, h]) = shape::frame_of(vm, n).filter(|f| f[2] > 0.0 && f[3] > 0.0) else {
        return ONE;
    };
    let mut m = ONE;
    let how = shape::shown(vm, n, "preserveAspectRatio").unwrap_or_default();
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
    m[12] = (wide - w * by.0) * part("xMin", "xMax") - x * by.0;
    m[13] = (high - h * by.1) * part("YMin", "YMax") - y * by.1;
    m
}
/// Lays out the texts of the drawings in a page, which asks for the fonts they
/// are in. A chart that waits for its fonts measures its labels right after.
pub fn ask_fonts(vm: &mut Vm) {
    let doc = page(vm).doc();
    let dom = &page(vm).dom;
    let all = dom.descendants(doc).filter(|&n| is(dom, n, "text"));
    let all: Vec<NodeId> = all.collect();
    for n in all {
        text::of(vm, n);
    }
}
/// Whether an element is for a reader with these languages. One that names none
/// is for all of them.
pub fn suits(vm: &mut Vm, n: NodeId) -> bool {
    suits_page(page(vm), n)
}
fn suits_page(p: &crate::page::Page, n: NodeId) -> bool {
    let Some(all) = p.dom.attr(n, &LocalName::from("systemLanguage")) else {
        return true;
    };
    let all = all.to_str();
    let mut all = all.split(',').map(str::trim).filter(|t| !t.is_empty());
    // One of the two may say more of the language than the other.
    all.any(|t| {
        p.options.languages.iter().any(|own| {
            let (short, long) = if own.len() < t.len() {
                (&**own, t)
            } else {
                (t, &**own)
            };
            let (start, rest) = long.split_at_checked(short.len()).unwrap_or((long, "-"));
            start.eq_ignore_ascii_case(short) && (rest.is_empty() || rest.starts_with('-'))
        })
    })
}
/// What a `use` stands for, and how it is moved there.
pub fn used(vm: &mut Vm, n: NodeId) -> Option<(NodeId, M)> {
    let name = shape::shown(vm, n, "href")?;
    let dom = &page(vm).dom;
    // Those within something that was used have their names from there.
    let found = dom.by_id(dom.root(n), &name.trim().strip_prefix('#')?.into())?;
    if dom.element(found)?.name.ns != ns!(svg) {
        return None;
    }
    let is_symbol = is(dom, found, "symbol");
    let x = shape::length(vm, n, "x").unwrap_or(0.0);
    let y = shape::length(vm, n, "y").unwrap_or(0.0);
    let mut m = plane([1.0, 0.0, 0.0, 1.0, x, y]);
    if is_symbol {
        let mut side = |name: &str| {
            let own = shape::length(vm, n, name);
            own.unwrap_or_else(|| shape::whole_of(vm, n, name))
        };
        let size = (side("width"), side("height"));
        m = times(&m, &framed(vm, found, size));
    }
    Some((found, m))
}
/// Where a picture in a drawing is: left, top, width and height. A side that is
/// not told comes from the picture itself.
pub fn picture_at(vm: &mut Vm, n: NodeId) -> [f64; 4] {
    let x = shape::length(vm, n, "x").unwrap_or(0.0);
    let y = shape::length(vm, n, "y").unwrap_or(0.0);
    let (w, h) = (
        shape::length(vm, n, "width"),
        shape::length(vm, n, "height"),
    );
    let (w, h) = match (w, h) {
        (Some(w), Some(h)) => (w, h),
        _ => {
            // A picture without a shape of its own has only its size.
            let own = crate::image::natural_size(page(vm), n);
            let (own, shape) = own.map_or(([0.0; 2], None), |(s, shaped)| {
                let s = s.map(f64::from);
                (s, (shaped && s[0] > 0.0 && s[1] > 0.0).then(|| s[1] / s[0]))
            });
            match (w, h, shape) {
                (Some(w), None, Some(s)) => (w, w * s),
                (None, Some(h), Some(s)) => (h / s, h),
                _ => (w.unwrap_or(own[0]), h.unwrap_or(own[1])),
            }
        }
    };
    [x, y, w, h]
}

#[cfg(test)]
mod tests {
    use crate::live::{LivePage, Options};
    use crate::net::Offline;
    use std::rc::Rc;

    pub fn page(html: &str) -> LivePage {
        let net = Box::new(Offline::new());
        let options = Options {
            book: Some(Rc::new(kobo_paint::FontBook::new())),
            ..Options::default()
        };
        let mut p = LivePage::new("https://example.org/", options, net);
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
    fn words_that_are_left_out_measure_what_they_will_but_not_those_without_a_box() {
        let mut p = page(
            "<div id=t style='content-visibility:hidden'><svg><text id=a y=9>words</text></svg>",
        );
        let code = "let wide = () => a.getBBox().width > 0, was = wide(); \
                    t.style = 'display:none'; was + ' ' + wide()";
        assert_eq!(p.eval(code).as_deref(), Ok("true false"));
    }

    #[test]
    fn a_drawing_is_enlarged_with_all_that_is_in_it_whether_it_has_a_frame_or_not() {
        for frame in ["", "viewBox='0 0 200 100'"] {
            let mut p = page(&format!(
                "<!DOCTYPE html><style>body{{margin:0}}svg{{display:block;zoom:2}}</style>\
                 <svg width=200 height=100 {frame}>\
                 <rect id=r x=50 y=10 width='25%' height=30></rect></svg>"
            ));
            let code = "let all = b => [b.x, b.y, b.width, b.height].join(' '); \
                        all(r.getBoundingClientRect()) + ', ' + all(r.getBBox())";
            let wanted = "100 20 100 60, 50 10 50 30";
            assert_eq!(p.eval(code).as_deref(), Ok(wanted), "{frame}");
            let code = "[[90, 30], [110, 30], [190, 70], [210, 70]] \
                        .map(([x, y]) => document.elementFromPoint(x, y).tagName).join(' ')";
            assert_eq!(p.eval(code).as_deref(), Ok("svg rect rect svg"), "{frame}");
        }
    }

    #[test]
    fn a_length_is_told_in_dots_and_kept_in_its_unit() {
        let mut p = page("<svg viewBox='0 0 100 50'><rect id=r width='10%' height=5></rect></svg>");
        let code = "let w = r.width.baseVal, was = w.value; w.value = 20; \
                    was + ' ' + w.valueAsString + ' ' + r.getBBox().width";
        assert_eq!(p.eval(code).as_deref(), Ok("10 20% 20"));
    }

    #[test]
    fn a_whole_drawing_is_moved_by_its_attribute() {
        let mut p = page(
            "<style>body{margin:0}</style><svg id=s width=20 height=20 style='display:block' \
             transform='translate(40 0)'></svg>",
        );
        let code = "let was = s.getBoundingClientRect().x; s.removeAttribute('transform'); \
                    was + ' ' + s.getBoundingClientRect().x";
        assert_eq!(p.eval(code).as_deref(), Ok("40 0"));
    }

    #[test]
    fn a_script_of_a_drawing_says_whether_it_waits() {
        let mut p = page("<svg><script id=s async href='data:text/javascript,'></script></svg>");
        // Its name is only one of the window's while it is in the page.
        let code = "let it = s; it.remove(); let was = it.async; it.removeAttribute('async'); \
                    let made = document.createElementNS(it.namespaceURI, 'script'); \
                    [was, it.async, made.async, it.defer, it.type].join()";
        assert_eq!(p.eval(code).as_deref(), Ok("true,false,true,false,"));
    }

    #[test]
    fn a_size_that_cannot_be_is_as_good_as_none() {
        let mut p = page("<svg><rect id=r x=-4 width=-10 height=5></rect></svg>");
        let code = "[r.width.baseVal.value, r.x.baseVal.value, getComputedStyle(r).width].join()";
        assert_eq!(p.eval(code).as_deref(), Ok("0,-4,0px"));
        let code = "r.setAttribute('width', 20); r.style.height = 'auto'; \
                    [getComputedStyle(r).width, getComputedStyle(r).height].join()";
        assert_eq!(p.eval(code).as_deref(), Ok("20px,0px"));
    }

    #[test]
    fn numbers_without_end_are_refused_by_what_a_drawing_makes() {
        let mut p = page("<svg id=s></svg>");
        let code = "let out = []; for (const o of [s.createSVGPoint(), s.createSVGRect()]) { \
                    o.x = 3; for (const v of [NaN, 'a', Infinity]) { \
                    try { o.x = v; out.push('taken'); } catch (e) { out.push(e.name[0]); } } \
                    out.push(o.x); } const d = new DOMPoint(); d.x = NaN; out.push(d.x); out.join('')";
        assert_eq!(p.eval(code).as_deref(), Ok("TTT3TTT3NaN"));
    }

    #[test]
    fn a_frame_nobody_told_is_empty_and_can_be_written() {
        let mut p = page("<svg id=s></svg>");
        let code = "let v = s.viewBox.baseVal, was = [v.x, v.width].join(); v.width = 7; \
                    was + ' ' + s.getAttribute('viewBox') + ' ' + (v == s.viewBox.baseVal)";
        assert_eq!(p.eval(code).as_deref(), Ok("0,0 0 0 7 0 true"));
    }

    #[test]
    fn an_angle_is_never_more_than_the_largest_number() {
        let mut p = page("<svg id=s></svg>");
        let code = "let a = s.createSVGAngle(); a.valueAsString = '1e38rad'; \
                    let most = a.value == 3.4028234663852886e38; a.valueAsString = '0.5turn'; \
                    [most, a.value, a.unitType].join()";
        assert_eq!(p.eval(code).as_deref(), Ok("true,180,0"));
    }

    #[test]
    fn what_is_not_drawn_does_not_make_a_box_larger() {
        let mut p = page(
            "<svg><g id=g><rect x=5 y=5 width=10 height=10 /><image /><foreignObject /></g>\
             <path id=m d='M1 2M30 40'/><g id=n style='display:none'><rect id=r width=3 height=4 />\
             </g></svg>",
        );
        let code = "[g, m, n, r].map(e => { const b = e.getBBox(); \
                    return [b.x, b.y, b.width, b.height].join() }).join(' ')";
        assert_eq!(
            p.eval(code).as_deref(),
            Ok("5,5,10,10 30,40,0,0 0,0,0,0 0,0,3,4")
        );
    }

    #[test]
    fn text_goes_along_the_path_that_is_right() {
        let mut p = page(
            "<svg><path id=p d='M10 50H390' pathLength=190 />\
             <text><textPath id=a href='#p' path='nothing'>ab</textPath></text>\
             <text><textPath id=b href='#p' startOffset=95>ab</textPath></text>\
             <text><textPath id=c path='M0 9H4'>abcd</textPath></text></svg>",
        );
        let code = "const at = e => { const p = e.getStartPositionOfChar(0); \
                    return Math.round(p.x) + ',' + Math.round(p.y) }; \
                    [at(a), at(b), c.getCharNumAtPosition(c.getEndPositionOfChar(3))].join(' ')";
        assert_eq!(p.eval(code).as_deref(), Ok("10,50 200,50 -1"));
    }

    #[test]
    fn letters_of_a_drawing_are_marked_and_found_where_they_stand() {
        let mut p = page(
            "<style>body{margin:0}</style><svg width=300 height=100 style='display:block'>\
             <g transform='translate(20 0) scale(2)'><text id=t x=10 y=20>one <tspan>two</tspan>\
             </text></g></svg>",
        );
        let code = "t.selectSubString(1, 4); getSelection().toString()";
        assert_eq!(p.eval(code).as_deref(), Ok("ne t"));
        let code = "const r = document.createRange(); r.setStart(t.firstChild, 1); \
                    r.setEnd(t.firstChild, 2); const b = r.getBoundingClientRect(), \
                    s = t.getExtentOfChar(1), near = (a, b) => Math.abs(a - b) < 0.01; \
                    const c = document.caretPositionFromPoint(b.x + b.width / 4, b.y + b.height / 2); \
                    [near(b.x, 20 + 2 * s.x), near(b.width, 2 * s.width), \
                     c.offsetNode == t.firstChild, c.offset].join()";
        assert_eq!(p.eval(code).as_deref(), Ok("true,true,true,1"));
    }

    #[test]
    fn text_from_the_bottom_up_goes_up() {
        let mut p =
            page("<svg><text id=t x=50 y=90 style='writing-mode:sideways-lr'>ab</text></svg>");
        let code = "t.getStartPositionOfChar(0).y == 90 && t.getStartPositionOfChar(1).y < 90 \
                    && t.getRotationOfChar(0) % 360";
        assert_eq!(p.eval(code).as_deref(), Ok("-90"));
    }
}
