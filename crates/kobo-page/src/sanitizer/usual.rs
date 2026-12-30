//! The lists that the standard gives for cleaning markup: what gets through
//! when a script says nothing, and what never does where it has to be safe.

use super::{Allowed, Config, Elements, List, Name, Names, HTML, MATH, SVG};
use kobo_dom::{LocalName, Namespace};
use std::collections::HashMap;

/// A name, and behind it the attributes that only this element may have.
const ELEMENTS: &str = "html,head,title,body,article,section,nav,aside,h1,h2,h3,h4,h5,h6,\
    hgroup,header,footer,address,p,hr,pre,blockquote cite,ol reversed start type,ul,menu,\
    li value,dl,dt,dd,figure,figcaption,main,search,div,a href hreflang type,em,strong,small,s,\
    cite,q,dfn,abbr,ruby,rt,rp,data value,time datetime,code,var,samp,kbd,sub,sup,i,b,u,mark,\
    bdi,bdo,span,br,wbr,ins cite datetime,del cite datetime,table,caption,colgroup span,\
    col span,tbody,thead,tfoot,tr,td colspan headers rowspan,\
    th abbr colspan headers rowspan scope";
const MATH_ELEMENTS: &str = "a href hreflang type,math,merror,mfrac,mi,mmultiscripts,mn,\
    mo fence form largeop lspace maxsize minsize movablelimits rspace separator stretchy symmetric,\
    mover accent,mpadded depth height lspace voffset width,mphantom,mprescripts,mroot,mrow,ms,\
    mspace depth height width,msqrt,mstyle,msub,msubsup,msup,mtable,mtd columnspan rowspan,mtext,\
    mtr,munder accentunder,munderover accent accentunder,semantics";
const SVG_ELEMENTS: &str = "a href hreflang type,circle cx cy pathLength r,defs,desc,\
    ellipse cx cy pathLength rx ry,foreignObject height width x y,g,line pathLength x1 x2 y1 y2,\
    marker markerHeight markerUnits markerWidth orient preserveAspectRatio refX refY viewBox,\
    metadata,path d pathLength,polygon pathLength points,polyline pathLength points,\
    rect height pathLength rx ry width x y,svg height preserveAspectRatio viewBox width x y,\
    text dx dy lengthAdjust rotate textLength x y,\
    textPath lengthAdjust method path side spacing startOffset textLength,title,\
    tspan dx dy lengthAdjust rotate textLength x y";
/// Those that every element may have.
const ATTRIBUTES: &str = "dir lang title alignment-baseline baseline-shift clip-path clip-rule \
    color color-interpolation cursor direction display displaystyle dominant-baseline fill \
    fill-opacity fill-rule font-family font-size font-size-adjust font-stretch font-style \
    font-variant font-weight letter-spacing marker-end marker-mid marker-start mathbackground \
    mathcolor mathsize opacity paint-order pointer-events scriptlevel shape-rendering stop-color \
    stop-opacity stroke stroke-dasharray stroke-dashoffset stroke-linecap stroke-linejoin \
    stroke-miterlimit stroke-opacity stroke-width text-anchor text-decoration text-overflow \
    text-rendering transform transform-origin unicode-bidi vector-effect visibility white-space \
    word-spacing writing-mode";

/// Elements that bring scripts, or other pages with scripts of their own.
const UNSAFE: [(&str, &str); 8] = [
    (HTML, "base"),
    (HTML, "embed"),
    (HTML, "frame"),
    (HTML, "iframe"),
    (HTML, "object"),
    (HTML, "script"),
    (SVG, "script"),
    (SVG, "use"),
];
/// Handlers of other standards. None of them runs here, but whoever asks what
/// was taken out may count on seeing them.
const OTHER_HANDLERS: [&str; 7] = [
    "onbegin",
    "onencrypted",
    "onend",
    "onfullscreenchange",
    "onfullscreenerror",
    "onrepeat",
    "onwaitingforkey",
];
/// Without one of these around them, their children would not be read again as
/// what they are.
const ALWAYS_WHOLE: [(&str, &str); 3] = [(HTML, "html"), (SVG, "svg"), (MATH, "math")];

fn name(ns: &str, local: &str) -> Name {
    (Namespace::from(ns), LocalName::from(local))
}
fn attributes<'a>(all: impl Iterator<Item = &'a str>) -> Names {
    all.map(|a| name("", a)).collect()
}

/// What `"default"` stands for.
pub(super) fn config() -> Config {
    let mut elements = HashMap::new();
    for (ns, list) in [(HTML, ELEMENTS), (MATH, MATH_ELEMENTS), (SVG, SVG_ELEMENTS)] {
        for element in list.split(',') {
            let mut words = element.split_ascii_whitespace();
            let Some(local) = words.next() else { continue };
            let allowed = Allowed {
                only: Some(attributes(words)),
                without: None,
            };
            elements.insert(name(ns, local), allowed);
        }
    }
    Config {
        elements: Elements::Only(elements),
        unwrap: None,
        attributes: List::Only(attributes(ATTRIBUTES.split_ascii_whitespace())),
        instructions: List::Only(Default::default()),
        comments: false,
        data: Some(false),
        script_urls: false,
    }
}
pub(super) fn unsafe_elements() -> impl Iterator<Item = Name> {
    UNSAFE.iter().map(|(ns, local)| name(ns, local))
}
/// Every attribute that may hold a script. All that the engine makes a handler
/// of have to be among them, so they come from its own lists.
pub(super) fn handlers() -> Vec<Name> {
    use crate::handler::{GLOBAL, WINDOW};
    let all = GLOBAL.iter().chain(WINDOW).chain(&OTHER_HANDLERS);
    all.map(|h| name("", h)).collect()
}
pub(super) fn stays_whole(n: &Name) -> bool {
    ALWAYS_WHOLE
        .iter()
        .any(|(ns, local)| *n.0 == **ns && *n.1 == **local)
}
