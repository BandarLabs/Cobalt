//! Attributes that say how an element looks, from before there were styles:
//! `width`, `bgcolor`, `align` and, in drawings, one for each property.

use super::decl::{Block, Holds};
use super::props;
use crate::page::Page;
use kobo_dom::{local_name, ns, Dom, LocalName, NodeId};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::LazyLock;

/// Those that drawings take as attributes of the same name.
pub const DRAWN: &[&str] = &[
    "alignment-baseline",
    "baseline-shift",
    "clip",
    "clip-path",
    "clip-rule",
    "color",
    "color-interpolation",
    "color-interpolation-filters",
    "cursor",
    "direction",
    "display",
    "dominant-baseline",
    "fill",
    "fill-opacity",
    "fill-rule",
    "filter",
    "flood-color",
    "flood-opacity",
    "font-family",
    "font-size",
    "font-size-adjust",
    "font-stretch",
    "font-style",
    "font-variant",
    "font-weight",
    "image-rendering",
    "letter-spacing",
    "lighting-color",
    "marker-end",
    "marker-mid",
    "marker-start",
    "mask",
    "mask-type",
    "opacity",
    "overflow",
    "paint-order",
    "pointer-events",
    "shape-rendering",
    "stop-color",
    "stop-opacity",
    "stroke",
    "stroke-dasharray",
    "stroke-dashoffset",
    "stroke-linecap",
    "stroke-linejoin",
    "stroke-miterlimit",
    "stroke-opacity",
    "stroke-width",
    "text-anchor",
    "text-decoration",
    "text-overflow",
    "text-rendering",
    "transform-origin",
    "unicode-bidi",
    "vector-effect",
    "visibility",
    "white-space",
    "word-spacing",
    "writing-mode",
];

/// The elements of formulas that the sheet for all pages speaks of.
const KNOWN: &[&str] = &[
    "annotation",
    "annotation-xml",
    "maction",
    "math",
    "menclose",
    "merror",
    "mfenced",
    "mfrac",
    "mi",
    "mmultiscripts",
    "mn",
    "mo",
    "mover",
    "mpadded",
    "mphantom",
    "mprescripts",
    "mroot",
    "mrow",
    "ms",
    "mspace",
    "msqrt",
    "mstyle",
    "msub",
    "msubsup",
    "msup",
    "mtable",
    "mtd",
    "mtext",
    "mtr",
    "munder",
    "munderover",
    "none",
    "semantics",
];
/// What the attributes of an element ask for, if anything.
pub fn of(p: &Page, n: NodeId) -> Option<Rc<RefCell<Block>>> {
    let dom = &p.dom;
    let e = dom.element(n)?;
    let by_text = e.name.ns == ns!(html) && crate::global::goes_by_text(dom, n);
    let is_cell = e.name.ns == ns!(html) && is_in_table(&e.name.local);
    let is_math = e.name.ns == ns!(mathml);
    let centers = e.name.ns == ns!(html) && &*e.name.local == "center";
    let fitted = crate::viewport::fitted(p, n);
    if e.attrs.is_empty()
        && !by_text
        && !is_cell
        && !centers
        && !is_math
        && fitted.is_none()
        && crate::image::measured(p, n) == n
    {
        return None;
    }
    let mut b = Block::new(Holds::Properties);
    if let Some(by) = fitted {
        // No attribute says so, but it is as weak: a page that says how large
        // something is shown itself is heeded.
        b.set("zoom", &super::value::number(by), false);
    }
    let by = match &*e.name.local {
        "img" => crate::image::measured(p, n),
        _ => n,
    };
    if centers {
        // It moves the boxes within it and not only the text.
        b.set("text-align", "-webkit-center", false);
    }
    if e.name.ns == ns!(svg) {
        // How something moves is told by an attribute of the same name.
        let moves = matches!(&*e.name.local, "set") || e.name.local.starts_with("animate");
        for a in &e.attrs {
            if moves && &*a.name.local == "fill" {
                continue;
            }
            if a.name.ns == ns!() && DRAWN.binary_search(&&*a.name.local).is_ok() {
                // Lengths need no unit here.
                let v = a.value.to_str();
                let v = v.trim();
                if !b.set(&a.name.local, v, false) {
                    if &*a.name.local == "transform-origin" {
                        // Either coordinate can be a length in SVG user units.
                        let mut words = super::decl::words(v);
                        for word in &mut words {
                            if super::value::single(word).is_some_and(|(_, unit)| unit.is_empty()) {
                                word.push_str("px");
                            }
                        }
                        b.set("transform-origin", &words.join(" "), false);
                    } else {
                        b.set(&a.name.local, &format!("{v}px"), false);
                    }
                }
            }
        }
        sizes(&mut b, p, n);
    } else if e.name.ns == ns!(html) {
        for a in &e.attrs {
            let is_size = matches!(&*a.name.local, "width" | "height");
            if a.name.ns == ns!() && !(is_size && by != n) {
                old(&mut b, dom, n, &a.name.local, &a.value.to_str());
            }
        }
        if by != n {
            for name in [local_name!("width"), local_name!("height")] {
                if let Some(v) = dom.attr(by, &name) {
                    old(&mut b, dom, n, &name, &v.to_str());
                }
            }
        }
    }
    if e.name.ns == ns!(html) {
        shape(&mut b, dom, n, by);
    }
    if is_math {
        // Nothing of a formula stands upright, and what nobody knows is a row.
        b.set("writing-mode", "horizontal-tb", true);
        if !KNOWN.contains(&&*e.name.local) {
            b.set("display", "block math", false);
            b.set("font-size", "math", false);
        }
        // What it says itself counts more than its place.
        part(&mut b, dom, n);
        for a in &e.attrs {
            if a.name.ns == ns!() {
                in_formula(&mut b, dom, n, &a.name.local, a.value.to_str().trim());
            }
        }
        if &*e.name.local == "mtd" {
            column(&mut b, dom, n);
        }
    }
    if is_cell {
        in_table(&mut b, dom, n);
    }
    if by_text {
        b.set("direction", crate::global::direction(p, n).word(), false);
    }
    (!b.list.is_empty()).then(|| Rc::new(RefCell::new(b)))
}
/// The properties that [`of_shape`] knows, by their numbers.
pub fn is_of_shape(p: u16) -> bool {
    const ALL: [&str; 11] = [
        "x",
        "y",
        "width",
        "height",
        "cx",
        "cy",
        "r",
        "rx",
        "ry",
        "d",
        "transform",
    ];
    static IDS: LazyLock<[u16; 11]> = LazyLock::new(|| ALL.map(props::id));
    IDS.contains(&p)
}
/// What an attribute of a drawing says of where a shape is and how it is moved,
/// when no rule says anything. Charts have thousands of elements and each its
/// own numbers, so these are only read when somebody asks, and never kept as
/// declarations like the others.
pub fn of_shape(p: &Page, n: NodeId, name: &'static str) -> Option<Rc<str>> {
    let e = p.dom.element(n).filter(|e| e.name.ns == ns!(svg))?;
    let tag = &*e.name.local;
    let is_in = |all: &[&str]| all.contains(&tag);
    let attr = match name {
        "x" | "y" if is_in(&["rect", "image", "foreignObject", "svg", "use"]) => name,
        "width" | "height" if is_in(&["rect", "image", "foreignObject"]) => name,
        "cx" | "cy" if is_in(&["circle", "ellipse"]) => name,
        "r" if tag == "circle" => name,
        "rx" | "ry" if is_in(&["ellipse", "rect"]) => name,
        "d" if tag == "path" => name,
        "transform" => crate::svg::shape::transform_name(tag),
        _ => return None,
    };
    let own = p.dom.attr(n, &LocalName::from(attr))?.to_str();
    let own = own.trim();
    match name {
        "d" => {
            let own = crate::svg::shape::as_far(own);
            return (!own.is_empty()).then(|| format!("path(\"{own}\")").into());
        }
        "transform" => {
            let all = crate::svg::shape::functions(own);
            let all: Vec<String> = all.iter().map(|f| f.in_style()).collect();
            return (!all.is_empty()).then(|| all.join(" ").into());
        }
        _ => {}
    }
    let mut b = Block::new(Holds::Properties);
    if !b.set(name, own, false) && !b.set(name, &format!("{own}px"), false) {
        return None;
    }
    b.list.first().map(|d| d.val.shown().into())
}
/// How large a drawing is that stands in a page, which is more than the size
/// it has by nature: a box that stretches what is in it leaves it alone.
fn sizes(b: &mut Block, p: &Page, n: NodeId) {
    let dom = &p.dom;
    let is_drawn = |n: NodeId| dom.element(n).is_some_and(|e| e.name.ns == ns!(svg));
    let is_whole = dom.local(n).is_some_and(|t| &**t == "svg");
    if !is_whole || dom.node(n).parent.is_some_and(is_drawn) {
        return;
    }
    // It is moved as the box it is, and takes its room there.
    if let Some(v) = dom.attr(n, &LocalName::from("transform")) {
        let all = crate::svg::shape::functions(&v.to_str());
        let all: Vec<String> = all.iter().map(|f| f.in_style()).collect();
        if !all.is_empty() {
            b.set("transform", &all.join(" "), false);
        }
    }
    let is_page = dom.parent(n) == Some(dom.node(n).doc);
    // What shows it as a picture has asked it how large it wants to be, and
    // then it fills that.
    let fills = is_page
        && crate::frame::frame_of(p, dom.node(n).doc).is_some_and(|f| {
            let tag = dom.local(f);
            tag.is_some_and(|t| matches!(&**t, "embed" | "object"))
        });
    for name in [local_name!("width"), local_name!("height")] {
        let Some(v) = dom.attr(n, &name).filter(|_| !fills) else {
            // One that is the whole document has the whole window.
            if is_page {
                b.set(&name, "100%", false);
            }
            continue;
        };
        let v = v.to_str();
        let v = v.trim();
        if !b.set(&name, v, false) {
            b.set(&name, &format!("{v}px"), false);
        }
    }
}
/// How a part of a formula stands in what it is a part of, which goes by its
/// place there. A sheet could say so too, but its rules would then be looked at
/// for every element of every page, for the sake of the few with formulas.
fn part(b: &mut Block, dom: &Dom, n: NodeId) {
    let up = dom.parent(n).and_then(|u| Some((u, dom.element(u)?)));
    let Some((up, e)) = up.filter(|u| u.1.name.ns == ns!(mathml)) else {
        return;
    };
    let tag = &*e.name.local;
    if !matches!(
        tag,
        "mfrac"
            | "mroot"
            | "msub"
            | "msup"
            | "msubsup"
            | "munder"
            | "mover"
            | "munderover"
            | "mmultiscripts"
            | "semantics"
            | "maction"
    ) {
        return;
    }
    // From the third on they are all alike, but that many scripts of one letter
    // take turns. Those in front of it are counted from the mark between.
    let is_many = tag == "mmultiscripts";
    let most = if is_many { 16 } else { 3 };
    let (mut place, mut turn) = (0, None);
    let mut before = dom.node(n).prev;
    while let Some(k) = before.filter(|_| place < most) {
        if let Some(e) = dom.element(k) {
            place += 1;
            if is_many && &*e.name.local == "mprescripts" {
                turn = turn.or(Some(place));
            }
        }
        before = dom.node(k).prev;
    }
    let is_low = turn.unwrap_or(place) % 2 == 1;
    let mut set = |p: &str, v: &str| _ = b.set(p, v, false);
    if tag == "mfrac" {
        set("math-depth", "auto-add");
        set("math-style", "compact");
        if place == 1 {
            set("math-shift", "compact");
        }
        return;
    }
    // Marks on a letter are as large as that.
    let is_mark = |name: &str| {
        let v = dom.attr(up, &LocalName::from(name));
        v.is_some_and(|v| v.to_str().trim().eq_ignore_ascii_case("true"))
    };
    if place == 0 {
        // A mark stands closer to what is raised below it.
        if matches!(tag, "mover" | "munderover") && is_mark("accent") {
            set("math-shift", "compact");
        }
        return;
    }
    if matches!(tag, "semantics" | "maction") {
        set("display", "none");
        return;
    }
    let deeper = match (tag, place) {
        ("mroot", _) => "add(2)",
        ("munder" | "munderover", 1) if is_mark("accentunder") => "add(0)",
        ("mover", 1) | ("munderover", 2) if is_mark("accent") => "add(0)",
        _ => "add(1)",
    };
    set("math-depth", deeper);
    set("math-style", "compact");
    if place == 1 && matches!(tag, "msub" | "msubsup") || is_many && is_low {
        set("math-shift", "compact");
    }
}
/// What an attribute of a formula asks for.
fn in_formula(b: &mut Block, dom: &Dom, n: NodeId, name: &str, v: &str) {
    let tag = dom.local(n).map(|t| t.to_string()).unwrap_or_default();
    let lower = v.to_ascii_lowercase();
    let mut set = |p: &str, v: &str| b.set(p, v, false);
    match name {
        "mathcolor" => _ = set("color", v),
        "mathbackground" => _ = set("background-color", v),
        // Names of sizes were in use before.
        "mathsize" => {
            _ = match &*lower {
                "small" => set("font-size", "0.75em"),
                "normal" => true,
                "big" => set("font-size", "1.5em"),
                _ => set("font-size", v),
            }
        }
        "displaystyle" => match &*lower {
            "true" => _ = set("math-style", "normal"),
            "false" => _ = set("math-style", "compact"),
            _ => {}
        },
        "scriptlevel" => {
            let number = v.strip_prefix(['+', '-']).unwrap_or(v);
            let is_number = number.bytes().all(|b| b.is_ascii_digit());
            if is_number && number.parse::<u16>().is_ok() {
                _ = match v.strip_prefix('+') {
                    Some(v) => set("math-depth", &format!("add({v})")),
                    None if v != number => set("math-depth", &format!("add({v})")),
                    None => set("math-depth", v),
                };
            }
        }
        "dir" if matches!(&*lower, "ltr" | "rtl") => _ = set("direction", &lower),
        "mathvariant" if tag == "mtext" && lower == "italic" => _ = set("font-style", "italic"),
        "mathvariant" if tag == "mi" && lower == "normal" => _ = set("text-transform", "none"),
        _ => {}
    }
}
/// A table of a formula tells for each column which side its cells keep to.
fn column(b: &mut Block, dom: &Dom, n: NodeId) {
    let name = LocalName::from("columnalign");
    let mut at = Some(n);
    for _ in 0..3 {
        let Some(k) = at else { return };
        if let Some(v) = dom.attr(k, &name) {
            let v = v.to_str().to_ascii_lowercase();
            let all: Vec<&str> = v.split_ascii_whitespace().collect();
            let is_cell = |k: &NodeId| dom.element(*k).is_some();
            let before = |k: NodeId| {
                let up = dom.node(k).parent;
                up.map_or(0, |u| {
                    let all = dom.children(u).filter(is_cell);
                    all.take_while(|x| *x != k).count()
                })
            };
            // The last one holds for all columns after it.
            let own = if k == n { 0 } else { before(n) };
            if let Some(w) = all.get(own).or(all.last()) {
                if matches!(*w, "left" | "right" | "center") {
                    b.set("text-align", w, false);
                }
            }
            return;
        }
        at = dom.node(k).parent;
    }
}
fn old(b: &mut Block, dom: &Dom, n: NodeId, name: &str, raw: &str) {
    let v = raw.trim();
    let Some(tag) = dom.local(n) else { return };
    let cell = matches!(*tag, local_name!("td") | local_name!("th"));
    let row = matches!(&**tag, "tr" | "thead" | "tbody" | "tfoot");
    let is_picture = is_picture(dom, n);
    let framed = is_picture || matches!(&**tag, "iframe" | "embed" | "object" | "video" | "table");
    let lower = v.to_ascii_lowercase();
    let mut set = |p: &str, v: &str| {
        b.set(p, v, false);
    };
    let color = |b: &mut Block, property| {
        if let Some(value) = super::color::legacy(raw) {
            b.set(property, &value, false);
        }
    };
    match name {
        "width" | "height" => {
            let takes = framed
                || cell
                || match &**tag {
                    "col" | "colgroup" | "hr" => name == "width",
                    "tr" | "thead" | "tbody" | "tfoot" => name == "height",
                    "marquee" => true,
                    _ => false,
                };
            if let (true, Some(len)) = (takes, dimension(v)) {
                // Cells and the width of a table do not take nothing for an
                // answer.
                let is_nothing = len.starts_with("0px") || len.starts_with("0%");
                if !(is_nothing && (cell || **tag == *"table" && name == "width")) {
                    set(name, &len);
                }
            }
        }
        "bgcolor" if cell || row || matches!(&**tag, "body" | "table") => {
            color(b, "background-color");
        }
        "text" if **tag == *"body" => {
            color(b, "color");
        }
        "color" if **tag == *"font" => {
            color(b, "color");
        }
        "face" if **tag == *"font" => set("font-family", v),
        "size" if **tag == *"font" => {
            let size = match v.trim_start_matches(['+', '-']).parse::<i32>() {
                Ok(n) if v.starts_with('+') => 3 + n,
                Ok(n) if v.starts_with('-') => 3 - n,
                Ok(n) => n,
                Err(_) => return,
            };
            let words = [
                "x-small",
                "small",
                "medium",
                "large",
                "x-large",
                "xx-large",
                "xxx-large",
            ];
            set("font-size", words[(size.clamp(1, 7) - 1) as usize]);
        }
        "align" if framed && matches!(&*lower, "left" | "right") => set("float", &lower),
        "align" if **tag == *"table" => {
            if lower == "center" {
                set("margin-inline", "auto");
            }
        }
        "align" if framed => {
            let to = match &*lower {
                "top" => "top",
                "texttop" => "text-top",
                // The middle of it stands on the line and not beside the letters.
                "middle" | "center" => "-webkit-baseline-middle",
                "absmiddle" | "abscenter" => "middle",
                "absbottom" => "bottom",
                _ => return,
            };
            set("vertical-align", to);
        }
        "align" if **tag == *"hr" => match &*lower {
            "left" => {
                set("margin-left", "0");
                set("margin-right", "auto");
            }
            "right" => {
                set("margin-left", "auto");
                set("margin-right", "0");
            }
            _ => {}
        },
        "align" if **tag == *"caption" && lower == "bottom" => set("caption-side", "bottom"),
        // In these blocks go to the side as well as lines.
        "align" if cell || row || matches!(&**tag, "div" | "caption") => {
            let to = match &*lower {
                "left" => "-webkit-left",
                "right" => "-webkit-right",
                "center" | "middle" => "-webkit-center",
                "justify" => "justify",
                _ => return,
            };
            set("text-align", to);
        }
        "align" if **tag == *"legend" => {
            if matches!(&*lower, "left" | "center" | "right") {
                set("justify-self", &lower);
            }
        }
        "align"
            if (**tag == *"p" || is_heading(tag))
                && matches!(&*lower, "left" | "right" | "center" | "justify") =>
        {
            set("text-align", &lower);
        }
        "vspace" | "hspace"
            if (framed && !matches!(&**tag, "table" | "iframe")) || **tag == *"marquee" =>
        {
            if let Some(len) = dimension(v) {
                let axis = if name == "vspace" { "block" } else { "inline" };
                set(&format!("margin-{axis}"), &len);
            }
        }
        "marginheight" | "topmargin" | "marginwidth" | "leftmargin" if **tag == *"body" => {
            let Some(len) = dimension(v) else { return };
            match name {
                "marginheight" => set("margin-block", &len),
                "marginwidth" => set("margin-inline", &len),
                "topmargin" => set("margin-top", &len),
                _ => set("margin-left", &len),
            }
        }
        "frameborder" if **tag == *"iframe" => {
            // Whatever is no number means none as well.
            let digits = v.trim_start_matches(['-', '+']);
            let end = digits.find(|c: char| !c.is_ascii_digit());
            let number = &digits[..end.unwrap_or(digits.len())];
            if number.trim_start_matches('0').is_empty() {
                set("border-width", "0");
            }
        }
        "clear" if **tag == *"br" => match &*lower {
            "left" | "right" => set("clear", &lower),
            "all" | "both" => set("clear", "both"),
            _ => {}
        },
        "type" if matches!(&**tag, "ol" | "ul" | "li") => {
            let to = match v {
                // One without numbers has signs only.
                "1" | "a" | "A" | "i" | "I" if **tag == *"ul" => return,
                "1" => "decimal",
                "a" => "lower-alpha",
                "A" => "upper-alpha",
                "i" => "lower-roman",
                "I" => "upper-roman",
                _ => match &*lower {
                    "none" | "disc" | "circle" | "square" if **tag != *"ol" => &lower,
                    _ => return,
                },
            };
            set("list-style-type", to);
        }
        "value" if **tag == *"li" => {
            if let Some(n) = whole(v) {
                set("counter-set", &format!("list-item {n}"));
            }
        }
        "start" | "reversed" if **tag == *"ol" => {
            let start = dom.attr(n, &local_name!("start"));
            let start = start.and_then(|t| whole(&t.to_str()));
            let to = match (dom.attr(n, &LocalName::from("reversed")).is_some(), start) {
                (true, None) => "reversed(list-item)".into(),
                (true, Some(n)) => format!("reversed(list-item) {}", n.saturating_add(1)),
                (false, Some(n)) => format!("list-item {}", n.saturating_sub(1)),
                (false, None) => return,
            };
            set("counter-reset", &to);
        }
        "color" if **tag == *"hr" => {
            set("border-style", "solid");
            color(b, "color");
        }
        "noshade" if **tag == *"hr" => set("border-style", "solid"),
        // One that is filled is nothing but its edges.
        "size"
            if **tag == *"hr"
                && ["color", "noshade"]
                    .iter()
                    .any(|a| dom.attr(n, &LocalName::from(*a)).is_some()) =>
        {
            if let Some(high) = whole(v).filter(|n| *n > 0) {
                set("border-width", &format!("{}px", f64::from(high) / 2.0));
            }
        }
        "size" if **tag == *"hr" => match v.parse::<u32>() {
            Ok(0 | 1) => set("border-bottom-width", "0"),
            Ok(n) => set("height", &format!("{}px", n - 2)),
            Err(_) => {}
        },
        "background" if cell || row || matches!(&**tag, "body" | "table") => {
            set("background-image", &format!("url({v:?})"));
        }
        "cellspacing" if **tag == *"table" => {
            if let Some(len) = dimension(v) {
                set("border-spacing", &len);
            }
        }
        "wrap" if **tag == *"textarea" && lower == "off" => set("white-space", "pre"),
        "valign"
            if (cell || row) && matches!(&*lower, "top" | "middle" | "bottom" | "baseline") =>
        {
            set("vertical-align", &lower);
        }
        "nowrap" if cell => set("white-space", "nowrap"),
        "border" if is_picture || **tag == *"object" => {
            if let Some(width) = dimension(v).filter(|w| w != "0px") {
                set("border-width", &width);
                set("border-style", "solid");
            }
        }
        "border" if **tag == *"table" => {
            let width = table_border(v);
            if width > 0 {
                set("border-width", &format!("{width}px"));
            }
            // What stands around it counts more, whichever is written first.
            if width > 0 && frame_of(dom, n).is_none() {
                set("border-style", "outset");
            }
        }
        "frame" if **tag == *"table" => {
            if let Some(style) = frame_of(dom, n) {
                set("border-style", style);
            }
        }
        "rules" if **tag == *"table" => {
            if RULES.iter().any(|r| *r == lower) {
                set("border-collapse", "collapse");
                set("border-color", "black");
                let has_border = || {
                    let v = dom.attr(n, &local_name!("border"));
                    v.is_some_and(|v| table_border(&v.to_str()) > 0)
                };
                if frame_of(dom, n).is_none() && !has_border() {
                    set("border-style", "hidden");
                }
            }
        }
        "bordercolor" if **tag == *"table" => {
            color(b, "border-color");
        }
        _ => {}
    }
}
/// What `rules` may say of a table.
const RULES: [&str; 5] = ["none", "groups", "rows", "cols", "all"];

/// How wide the border of a table is by its attribute. One that is there and
/// says nothing that can be read still asks for one.
fn table_border(v: &str) -> i32 {
    whole(v).filter(|n| *n >= 0).unwrap_or(1)
}
/// On which sides of a table there is a border, by its `frame`.
fn frame_of(dom: &Dom, table: NodeId) -> Option<&'static str> {
    let v = dom.attr(table, &LocalName::from("frame"))?.to_str();
    Some(match &*v.trim().to_ascii_lowercase() {
        "void" => "hidden",
        "above" => "outset hidden hidden hidden",
        "below" => "hidden hidden outset hidden",
        "hsides" => "outset hidden",
        "lhs" => "hidden hidden hidden outset",
        "rhs" => "hidden outset hidden hidden",
        "vsides" => "hidden outset",
        "box" | "border" => "outset",
        _ => return None,
    })
}
/// The parts of a table that go by what is said of it as a whole.
fn is_in_table(tag: &str) -> bool {
    matches!(
        tag,
        "td" | "th" | "tr" | "thead" | "tbody" | "tfoot" | "colgroup"
    )
}
/// What the attributes of a table say of its cells, rows and groups.
fn in_table(b: &mut Block, dom: &Dom, n: NodeId) {
    let table = local_name!("table");
    let mut up = dom.parent(n);
    // Not further than through a row and a group of them.
    for _ in 0..3 {
        match up {
            Some(u) if !dom.is_html(u, &table) => up = dom.parent(u),
            _ => break,
        }
    }
    let Some(t) = up.filter(|&u| dom.is_html(u, &table)) else {
        return;
    };
    let Some(tag) = dom.local(n) else { return };
    let tag = &**tag;
    let attr = |name: &str| {
        let t = dom.attr(t, &LocalName::from(name))?;
        Some(t.to_str().trim().to_string())
    };
    let rules = attr("rules").map(|v| v.to_ascii_lowercase());
    let rules = rules.filter(|v| RULES.contains(&&**v));
    if !matches!(tag, "td" | "th") {
        // Lines around whole rows and groups, on two of their sides.
        let axis = match (tag, rules.as_deref()) {
            ("tr", Some("rows")) | ("thead" | "tbody" | "tfoot", Some("groups")) => "block",
            ("colgroup", Some("groups")) => "inline",
            _ => return,
        };
        b.set(&format!("border-{axis}-width"), "1px", false);
        b.set(&format!("border-{axis}-style"), "solid", false);
        return;
    }
    if let Some(len) = attr("cellpadding").and_then(|v| dimension(&v)) {
        for side in ["top", "right", "bottom", "left"] {
            // What the cell says itself has been read before.
            b.set(&format!("padding-{side}"), &len, false);
        }
    }
    let lines = attr("border").is_some_and(|v| table_border(&v) > 0);
    let style = match rules.as_deref() {
        None if lines => "inset",
        None => return,
        Some("all") => "solid",
        Some("cols") => "none solid",
        Some(_) => "none",
    };
    b.set("border-width", "1px", false);
    b.set("border-style", style, false);
    if rules.is_some() {
        b.set("border-color", "black", false);
    }
}
fn is_heading(tag: &str) -> bool {
    matches!(tag, "h1" | "h2" | "h3" | "h4" | "h5" | "h6")
}
/// An image or a button that is one.
fn is_picture(dom: &Dom, n: NodeId) -> bool {
    let is_image = || {
        let kind = dom.attr(n, &local_name!("type"));
        kind.is_some_and(|t| t.eq_ignore_case("image"))
    };
    dom.is_html(n, &local_name!("img")) || (dom.is_html(n, &local_name!("input")) && is_image())
}
/// What has a width and a height as attributes has its shape by them for as
/// long as nobody knows it, so that a page does not jump when it comes.
fn shape(b: &mut Block, dom: &Dom, n: NodeId, by: NodeId) {
    let is_canvas = dom.is_html(n, &local_name!("canvas"));
    if !(is_canvas || is_picture(dom, n) || dom.is_html(n, &local_name!("video"))) {
        return;
    }
    let side = |name| {
        let v = dom.attr(by, &name)?;
        let v = v.to_str();
        // The dots of a canvas are whole ones.
        match is_canvas {
            true => whole(&v).filter(|n| *n >= 0).map(f64::from),
            false => amount(&v).filter(|a| !a.1).map(|a| a.0),
        }
    };
    let Some(w) = side(local_name!("width")) else {
        return;
    };
    if let Some(h) = side(local_name!("height")) {
        let [w, h] = [w, h].map(super::value::number);
        b.set("aspect-ratio", &format!("auto {w} / {h}"), false);
    }
}
/// A whole number with anything behind it.
fn whole(v: &str) -> Option<i32> {
    let v = v.trim_start();
    let digits = v.strip_prefix(['-', '+']).unwrap_or(v);
    let end = digits.find(|c: char| !c.is_ascii_digit());
    let end = v.len() - digits.len() + end.unwrap_or(digits.len());
    v[..end].parse().ok()
}
/// A number with anything behind it, and whether that is `%`.
pub(crate) fn amount(v: &str) -> Option<(f64, bool)> {
    let v = v.trim_start();
    let mut dots = 0;
    let end = v.find(|c: char| {
        dots += usize::from(c == '.');
        !(c.is_ascii_digit() || c == '.' && dots == 1)
    });
    let end = end.unwrap_or(v.len());
    let n: f64 = v[..end].parse().ok()?;
    let is_number = v.starts_with(|c: char| c.is_ascii_digit()) && n.is_finite();
    is_number.then(|| (n, v[end..].starts_with('%')))
}
/// `12`, `12.5` or `12%`, with anything behind it.
fn dimension(v: &str) -> Option<String> {
    let (n, is_share) = amount(v)?;
    Some(super::value::number(n) + if is_share { "%" } else { "px" })
}
#[cfg(test)]
mod tests {
    #[test]
    fn the_names_for_drawings_are_in_order_and_known() {
        assert!(super::DRAWN.is_sorted());
        for n in super::DRAWN {
            assert!(crate::css::props::find(n).is_some(), "{n}");
        }
    }
    #[test]
    fn a_table_has_a_border_unless_it_says_plainly_that_it_has_none() {
        for v in ["", "foo", "1", "1%", "-1", "-1foo"] {
            assert_eq!(super::table_border(v), 1, "{v}");
        }
        for v in ["0", "0foo", "0%", "+0", "-0%"] {
            assert_eq!(super::table_border(v), 0, "{v}");
        }
        assert_eq!(super::table_border(" 12px"), 12);
    }
    #[test]
    fn a_dimension_ends_where_the_number_does() {
        assert_eq!(super::dimension("12").as_deref(), Some("12px"));
        assert_eq!(super::dimension(" 12.5%").as_deref(), Some("12.5%"));
        assert_eq!(super::dimension("1.5.2").as_deref(), Some("1.5px"));
        assert_eq!(super::dimension("auto"), None);
        assert_eq!(super::dimension(".5"), None);
    }
}
