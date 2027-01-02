//! Drawings that stand in the page itself, written out as files of their own.
//!
//! Styles of the page reach into them, colors come from the text around them,
//! and icons are often kept elsewhere in the page and only named where they
//! are used. The one who draws knows nothing of all that, so it is worked in
//! here.

mod ended;
mod foreign;

use super::pictures::{Art, Gallery, Of};
use super::skin::{get, id as number_of, Moves, Stencil, P};
use crate::css::{cascade, hints, props};
use crate::page::page;
use kobo_dom::tree::Data;
use kobo_dom::{ns, Dom, LocalName, NodeId};
use kobo_js::Vm;
use kobo_paint::scene::{Layer, Rect, Shape};
use std::collections::HashSet;
use std::sync::OnceLock;

/// What the outermost element passes on to those in it.
const PASSED: &[&str] = &[
    "color",
    "fill",
    "fill-opacity",
    "fill-rule",
    "font-family",
    "font-size",
    "font-style",
    "font-weight",
    "stroke",
    "stroke-dasharray",
    "stroke-linecap",
    "stroke-linejoin",
    "stroke-opacity",
    "stroke-width",
    "text-anchor",
];
fn drawn() -> &'static [(u16, &'static str)] {
    static ALL: OnceLock<Vec<(u16, &'static str)>> = OnceLock::new();
    ALL.get_or_init(|| {
        let known = |n: &&'static str| match props::find(n)? {
            props::Prop::Long(i) => Some((i, *n)),
            _ => None,
        };
        // These say how something is laid out or pressed, not drawn.
        let other = |n: &&&str| !matches!(**n, "cursor" | "pointer-events" | "transform");
        hints::DRAWN
            .iter()
            .filter(other)
            .filter_map(known)
            .collect()
    })
}

enum Work {
    Node(NodeId, bool),
    End(String),
}
/// Nobody draws icons with more than this.
const MOST: usize = 4 << 20;

/// What of a drawing is written: all of it, except for what the page has boxes
/// for, or only the shapes between two of those. Shapes that are left out are
/// still there for others to use.
#[derive(Default)]
pub struct Share {
    boxed: HashSet<NodeId>,
    /// What those stand in, up to the drawing itself.
    around: HashSet<NodeId>,
    part: Option<usize>,
    passed: usize,
}
impl Share {
    pub fn new(dom: &Dom, svg: NodeId, boxed: Vec<NodeId>, part: Option<usize>) -> Share {
        Share {
            around: around(dom, svg, &boxed),
            boxed: boxed.into_iter().collect(),
            part,
            passed: 0,
        }
    }
    /// Whether an element stands where another was chosen of which there is a
    /// box.
    fn is_not_chosen(&self, dom: &Dom, n: NodeId) -> bool {
        let up = dom.parent(n).filter(|u| self.around.contains(u));
        !self.around.contains(&n) && up.is_some_and(|u| is_switch(dom, u))
    }
    /// Whether an element with all in it belongs to another piece.
    fn is_elsewhere(&self, dom: &Dom, n: NodeId) -> bool {
        self.part.is_some_and(|p| p != self.passed)
            && !self.around.contains(&n)
            && dom.parent(n).is_some_and(|u| self.around.contains(&u))
    }
}
fn is_switch(dom: &Dom, n: NodeId) -> bool {
    dom.local(n).is_some_and(|l| &**l == "switch")
}
fn around(dom: &Dom, svg: NodeId, boxed: &[NodeId]) -> HashSet<NodeId> {
    let mut out = HashSet::from([svg]);
    for &b in boxed {
        let mut at = b;
        while let Some(up) = dom.parent(at).filter(|u| out.insert(*u)) {
            at = up;
        }
    }
    out
}
/// Whether there are shapes before the first of these boxes in a drawing, and
/// after each of them.
pub fn pieces(dom: &Dom, svg: NodeId, boxed: &[NodeId]) -> Vec<bool> {
    let around = around(dom, svg, boxed);
    let boxed: HashSet<NodeId> = boxed.iter().copied().collect();
    let mut out = vec![false];
    let mut work = vec![svg];
    while let Some(n) = work.pop() {
        if boxed.contains(&n) {
            out.push(false);
        } else if around.contains(&n) {
            let from = work.len();
            let is_choice = is_switch(dom, n);
            let counts = |k: &NodeId| !is_choice || around.contains(k) || boxed.contains(k);
            work.extend(dom.children(n).filter(counts));
            work[from..].reverse();
        } else if let Some(e) = dom.element(n).filter(|e| e.name.ns == ns!(svg)) {
            let tag = &*e.name.local;
            let shows = !crate::svg::shape::is_never_drawn(tag)
                && !matches!(tag, "script" | "style" | "set")
                && !tag.starts_with("animate");
            if let Some(last) = out.last_mut().filter(|_| shows) {
                *last = true;
            }
        }
    }
    out
}

/// An `svg` element as a file, drawn that large.
pub fn write(vm: &mut Vm, root: NodeId, size: [f32; 2], share: &mut Share) -> String {
    whole(
        vm,
        vec![Work::Node(root, true)],
        size,
        "",
        Vec::new(),
        share,
    )
}
/// How far what is in a drawing goes over the edges of its room of that size,
/// from the upper one on, where its style lets that be seen. Lines that are
/// drawn by hand have a drawing each, just as large as the points of the line.
pub fn beyond(vm: &mut Vm, root: NodeId, size: [f32; 2]) -> [f32; 4] {
    /// Nothing on a screen is further out than that.
    const MOST: f64 = 10_000.0;
    let k = (root, 0);
    let is_seen = |vm: &mut Vm, p| &*get(vm, k, p) == "visible";
    if !is_seen(vm, P::OverflowX) || !is_seen(vm, P::OverflowY) {
        return [0.0; 4];
    }
    let Some(r) = crate::svg::shape::reach(vm, root) else {
        return [0.0; 4];
    };
    let m = crate::svg::fit(vm, root);
    let zoom = crate::svg::zoom_of(vm, root);
    let at = |x: f64, y: f64| (zoom * (m[0] * x + m[12]), zoom * (m[5] * y + m[13]));
    let ((l, t), (r, b)) = (at(r.x, r.y), at(r.x + r.width, r.y + r.height));
    let [w, h] = size.map(f64::from);
    let out = [-t, r - w, b - h, -l];
    // Whole points, so that the drawing itself stays where it is.
    out.map(|o| {
        if o > 0.0 {
            o.min(MOST).ceil() as f32
        } else {
            0.0
        }
    })
}
/// The drawing of a room of that size in one that is larger by so much.
pub fn widened(svg: &str, size: [f32; 2], [t, r, b, l]: [f32; 4]) -> String {
    let (w, h) = (size[0] + l + r, size[1] + t + b);
    let inner = svg.strip_prefix("<svg").unwrap_or(svg);
    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w}\" height=\"{h}\">\
         <svg x=\"{l}\" y=\"{t}\" overflow=\"visible\"{inner}</svg>"
    )
}
/// A drawing that covers what is seen of a box of that size through elements
/// of the page. `None` if there are none of these names: then all is seen.
pub fn stencil(vm: &mut Vm, from: NodeId, s: &Stencil, size: [f32; 2]) -> Option<String> {
    let tree = page(vm).dom.root(from);
    let mut named = Vec::new();
    let mut looks = String::new();
    for (name, tag, by) in [
        (&s.mask, "mask", "mask"),
        (&s.clip, "clipPath", "clip-path"),
    ] {
        let Some(name) = name else { continue };
        if let Some((file, name)) = super::others::split(vm, from, name) {
            if super::others::has(vm, &file, tag, &name) {
                named.push((from, file));
                attribute(by, &format!("url(#{name})"), &mut looks);
            }
            continue;
        }
        let dom = &page(vm).dom;
        let n = dom.by_id(tree, &(&**name).into());
        if n.and_then(|n| dom.local(n)).is_some_and(|l| &**l == tag) {
            named.push((from, format!("#{name}")));
            attribute(by, &format!("url(#{name})"), &mut looks);
        }
    }
    if named.is_empty() {
        return None;
    }
    let [wide, high] = size;
    // What cuts a box tells its lengths as if the box were not enlarged.
    let zoom = match page(vm).dom.is_element(from) {
        true => cascade::base(vm, (from, 0)).zoom as f32,
        false => 1.0,
    };
    let [w, h] = size.map(|x| x / zoom);
    // Within a drawing a box is cut by what is measured as the drawing is.
    let [x, y] = match crate::boxes::foreign::is_one(&page(vm).dom, from) {
        true => ["x", "y"].map(|a| crate::svg::shape::length(vm, from, a).unwrap_or(0.0)),
        false => [0.0; 2],
    };
    let mut frame = match zoom == 1.0 {
        true => String::new(),
        false => frame_for([w, h]),
    };
    if [x, y] != [0.0; 2] && w > 0.0 && h > 0.0 {
        looks.push_str(&format!(" x=\"{x}\" y=\"{y}\""));
        frame = format!(" viewBox=\"{x} {y} {w} {h}\"");
    }
    let cover = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" \
         xmlns:xlink=\"http://www.w3.org/1999/xlink\" width=\"{wide}\" height=\"{high}\"{frame}>\
         <rect width=\"{w}\" height=\"{h}\" fill=\"#fff\"{looks}/>{END}"
    );
    let share = &mut Share::default();
    Some(whole(vm, Vec::new(), size, &cover, named, share)).filter(|t| !t.is_empty())
}
/// The attributes that show a room of that size as large as the drawing is.
fn frame_for([w, h]: [f32; 2]) -> String {
    format!(" viewBox=\"0 0 {w} {h}\" preserveAspectRatio=\"none\"")
}
/// Writes elements, and after them whatever they name, after what is there.
fn whole(
    vm: &mut Vm,
    mut work: Vec<Work>,
    size: [f32; 2],
    before: &str,
    // Everything that is named and not in here, each once.
    mut named: Vec<(NodeId, String)>,
    share: &mut Share,
) -> String {
    let moving = match work.first() {
        Some(Work::Node(root, _)) => ended::named(&page(vm).dom, *root),
        _ => ended::Named::new(),
    };
    let mut out = String::from(before);
    let mut files: Vec<String> = Vec::new();
    let mut here: HashSet<NodeId> = HashSet::new();
    let mut next = 0;
    let mut more = String::new();
    loop {
        while let Some(w) = work.pop() {
            match w {
                Work::End(s) => out.push_str(&s),
                Work::Node(n, top) => {
                    here.insert(n);
                    node(
                        vm,
                        n,
                        top.then_some(size),
                        &mut out,
                        &mut work,
                        &mut named,
                        &moving,
                        share,
                    );
                }
            }
            if out.len() + more.len() > MOST {
                return String::new();
            }
        }
        // What was written is the drawing first and then what it needs, which
        // is not cut into pieces.
        share.part = None;
        let Some((from, name)) = named.get(next).cloned() else {
            more.push_str(&out);
            break;
        };
        if next == 0 {
            more = std::mem::take(&mut out);
        } else {
            more.push_str(&std::mem::take(&mut out));
        }
        next += 1;
        if named[..next - 1].iter().any(|x| x.1 == name) {
            continue;
        }
        match name.strip_prefix('#') {
            Some(id) => {
                let dom = &page(vm).dom;
                let tree = dom.root(from);
                let found = dom.by_id(tree, &id.into());
                if let Some(n) = found.filter(|n| !here.contains(n)) {
                    work.push(Work::Node(n, false));
                }
            }
            None => files.push(name),
        }
    }
    let mut inner = String::new();
    for f in files {
        let doc = crate::frame::popup::front_doc(page(vm));
        let base = crate::document::base_url(vm, doc);
        let Some(url) = crate::url::Url::parse(&f, crate::url::Url::parse(&base, None).as_ref())
        else {
            continue;
        };
        if let Some(Art::Drawing { svg, .. }) = Of(vm).art(&url.without_fragment()) {
            if let (Some(a), Some(b)) = (svg.find("<svg"), svg.rfind("</svg>")) {
                inner.push_str(&svg[a..b + 6]);
            }
        }
        if inner.len() > MOST {
            return String::new();
        }
    }
    // What is needed stands in the drawing, before its end.
    let end = first_end(&more);
    let rest = more.split_off(end);
    let mut out = more;
    if !rest.is_empty() || !inner.is_empty() {
        if let Some(at) = out.rfind("</svg>") {
            out.truncate(at);
            out.push_str("<defs>");
            out.push_str(&rest);
            out.push_str(&inner);
            out.push_str("</defs></svg>");
        }
    }
    out
}
/// A picture in a drawing, with its file in the address, since whoever paints
/// drawings knows no others.
fn picture(vm: &mut Vm, n: NodeId, address: &str) -> Option<String> {
    if address.starts_with("data:") {
        return Some(address.to_string());
    }
    let doc = page(vm).dom.node(n).doc;
    let base = crate::document::base_url(vm, doc);
    let url = crate::url::Url::parse(address, crate::url::Url::parse(&base, None).as_ref())?;
    super::pictures::whole(vm, &url.without_fragment())
}
/// Where the drawing itself ends and what it needs begins. A mark that cannot
/// be in a page is put there.
fn first_end(s: &str) -> usize {
    s.find(END).map_or(s.len(), |i| i + END.len())
}
const END: &str = "</svg>\n";

/// The address in a `url("...")`.
fn inner(v: &str) -> &str {
    let t = v.strip_prefix("url(\"").unwrap_or(v);
    t.split('"').next().unwrap_or(t)
}
/// Writes what the `clip-path` of an element leaves of it, where that is told
/// as a shape and not by the name of another element, and gives the name that
/// it has now. Who paints drawings knows only such names.
fn cut_out(vm: &mut Vm, n: NodeId, tag: &str, out: &mut String) -> Option<String> {
    let clip = get(vm, (n, 0), P::ClipPath).to_string();
    if clip == "none" || clip.starts_with("url(") || crate::svg::shape::is_never_drawn(tag) {
        return None;
    }
    // Nothing but words may be among words, and a `switch` would choose this.
    let dom = &page(vm).dom;
    let up = dom.parent(n).and_then(|u| dom.local(u));
    if up.is_some_and(|l| matches!(&**l, "text" | "tspan" | "textPath" | "switch")) {
        return None;
    }
    let c = super::skin::clipping(&clip, 1.0)?;
    let r = crate::svg::hit::cut_box(vm, n, &clip)?;
    let mut l = Layer::default();
    let room = Rect {
        at: [r.x as f32, r.y as f32],
        size: [r.width as f32, r.height as f32],
    };
    match &c.shape {
        Some(s) => super::boxes::cut(&mut l, s, room),
        None => l.clip = Some(super::boxes::plain(room)),
    }
    let line = match (&l.corners, &l.clip) {
        (Some(all), _) => {
            let one = |(i, p): (usize, &[f32; 2])| {
                format!("{}{} {}", if i == 0 { 'M' } else { 'L' }, p[0], p[1])
            };
            all.iter().enumerate().map(one).collect()
        }
        (None, Some(s)) => edge_of(s),
        (None, None) => return None,
    };
    let id = format!("cut-{}", n.raw());
    let rule = if l.is_odd { "evenodd" } else { "nonzero" };
    out.push_str(&format!(
        "<clipPath id=\"{id}\"><path d=\"{line}\" clip-rule=\"{rule}\"/></clipPath>"
    ));
    Some(id)
}
/// The path around a rectangle with round corners.
fn edge_of(s: &Shape) -> String {
    let [l, t] = s.rect.at;
    let (r, b) = (l + s.rect.size[0], t + s.rect.size[1]);
    if r <= l || b <= t {
        return String::new();
    }
    let [a, c, e, g] = s.radii;
    let arc = |by: [f32; 2], x: f32, y: f32| format!("A{} {} 0 0 1 {x} {y}", by[0], by[1]);
    [
        format!("M{} {t}H{}", l + a[0], r - c[0]),
        arc(c, r, t + c[1]),
        format!("V{}", b - e[1]),
        arc(e, r - e[0], b),
        format!("H{}", l + g[0]),
        arc(g, l, b - g[1]),
        format!("V{}", t + a[1]),
        arc(a, l + a[0], t),
        "Z".to_string(),
    ]
    .concat()
}

#[allow(clippy::too_many_arguments)]
fn node(
    vm: &mut Vm,
    n: NodeId,
    size: Option<[f32; 2]>,
    out: &mut String,
    work: &mut Vec<Work>,
    named: &mut Vec<(NodeId, String)>,
    moving: &ended::Named,
    share: &mut Share,
) {
    let p = page(vm);
    let e = match &p.dom.node(n).data {
        Data::Text(t) | Data::CData(t) => {
            let parent = p.dom.parent(n).and_then(|e| p.dom.local(e));
            if parent.is_some_and(|l| matches!(&**l, "text" | "tspan" | "textPath")) {
                escape(&t.to_str().replace(END, " "), out);
            }
            return;
        }
        Data::Element(e) if e.name.ns == ns!(svg) => e,
        _ => return,
    };
    let tag = e.name.local.to_string();
    if matches!(
        &*tag,
        "script" | "style" | "title" | "desc" | "metadata" | "animate" | "set"
    ) || tag.starts_with("animate")
    {
        return;
    }
    let mut is_elsewhere = false;
    let mut tag = tag;
    if !share.boxed.is_empty() {
        if share.boxed.contains(&n) {
            share.passed += 1;
            return;
        }
        if share.is_not_chosen(&p.dom, n) {
            return;
        }
        is_elsewhere = share.is_elsewhere(&p.dom, n) && !crate::svg::shape::is_never_drawn(&tag);
        if tag == "switch" && share.around.contains(&n) {
            // What was chosen is no longer in it.
            tag = "g".into();
        }
    }
    let tag = tag;
    let is_foreign = tag == "foreignObject";
    let attrs: Vec<(String, String)> = e
        .attrs
        .iter()
        .map(|a| (a.name.local.to_string(), a.value.to_str().to_string()))
        .collect();
    if is_foreign && foreign::has_other(vm, n) {
        return;
    }
    // Things that move are shown as they are when they have stopped.
    let ended = ended::of(vm, n, moving);
    let is_ended = |name: &str| ended.iter().any(|e| e.0 == name);
    let k = (n, 0);
    let set = cascade::names(vm, k);
    if size.is_none()
        && set.has(number_of(P::Display))
        && !is_ended("display")
        && &*get(vm, k, P::Display) == "none"
    {
        return;
    }
    let steady = size.is_none()
        && set.has(props::id("vector-effect"))
        && &*cascade::named(vm, k, "vector-effect") == "non-scaling-stroke";
    let steady = steady.then(|| Steady::of(vm, n));
    // Drawn as it is on the screen, and put back to where the rest is.
    let redrawn = match &steady {
        Some(Steady::Redrawn { path, back }) => Some((path, back)),
        _ => None,
    };
    if is_elsewhere {
        out.push_str("<defs>");
    }
    let cut = match size {
        None if set.has(number_of(P::ClipPath)) => cut_out(vm, n, &tag, out),
        _ => None,
    };
    // The drawing itself is larger by a `zoom`, which goes for all in it at
    // once. A frame of its own does that already.
    let zoom = match size {
        Some(_) => cascade::base(vm, k).zoom,
        None => 1.0,
    };
    let framed = match size {
        Some(size) if zoom != 1.0 && crate::svg::shape::frame_of(vm, n).is_none() => {
            Some(frame_for(size.map(|x| x / zoom as f32)))
        }
        _ => None,
    };
    out.push('<');
    out.push_str(match () {
        () if is_foreign => "g",
        () if redrawn.is_some() => "path",
        () => &tag,
    });
    if let Some([w, h]) = size {
        out.push_str(" xmlns=\"http://www.w3.org/2000/svg\"");
        out.push_str(" xmlns:xlink=\"http://www.w3.org/1999/xlink\"");
        out.push_str(&format!(" width=\"{w}\" height=\"{h}\""));
        out.push_str(framed.as_deref().unwrap_or_default());
    }
    let is_styled = |name: &str| hints::DRAWN.binary_search(&name).is_ok();
    let mut has_address = false;
    for (name, value) in &attrs {
        let left = matches!(
            &**name,
            // Where it is moved to is said below, once.
            "class" | "style" | "xmlns" | "xlink" | "tabindex" | "role" | "transform"
        ) || name.starts_with("on")
            || name.starts_with("aria-")
            || name.starts_with("data-")
            || name.contains(':')
            || is_styled(name)
            || is_ended(name)
            || is_foreign
            || redrawn.is_some()
            || (framed.is_some() && matches!(&**name, "viewBox" | "preserveAspectRatio"))
            || (size.is_some() && matches!(&**name, "width" | "height" | "x" | "y"));
        if left
            || !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        {
            continue;
        }
        let mut value = value.trim().to_string();
        if name == "href" && tag != "a" {
            // Many give both the old name and the new one, for which there is
            // one place only.
            if std::mem::replace(&mut has_address, true) {
                continue;
            }
            if tag == "image" {
                // One too many is left out, and not the whole drawing.
                let left = (MOST - (MOST >> 3)).saturating_sub(out.len());
                let file = picture(vm, n, &value).filter(|f| f.len() < left);
                let Some(file) = file else { continue };
                value = file;
            } else {
                // Icons in a file of their own are brought in whole.
                if let Some((file, id)) = value.split_once('#') {
                    let name = if file.is_empty() {
                        value.clone()
                    } else {
                        file.to_string()
                    };
                    named.push((n, name));
                    value = format!("#{id}");
                }
            }
            attribute("xlink:href", &value, out);
            continue;
        }
        if value.contains("url(") {
            wanted(n, &value, named);
        }
        attribute(name, &value, out);
    }
    for &(i, name) in drawn() {
        let top = size.is_some() && PASSED.contains(&name);
        // One that has its width from those around it has to say it itself.
        let line = matches!(
            name,
            "stroke-width" | "stroke-dasharray" | "stroke-dashoffset"
        );
        let thinner = line && matches!(steady, Some(Steady::Thinner(_)));
        if !(top || set.has(i) || thinner) || is_ended(name) {
            continue;
        }
        let mut v = cascade::value(vm, k, i).to_string();
        if zoom != 1.0 {
            v = crate::css::compute::unzoomed(name, &v, zoom);
        }
        if size.is_none() && !thinner {
            // An icon that is used somewhere takes from there what it does not
            // say itself, so here it may not have it from its own place yet.
            match cascade::plain(vm, k, i) {
                Some(t) if t.eq_ignore_ascii_case("currentcolor") => v = "currentColor".into(),
                None if props::long(i).inherited() => continue,
                _ => {}
            }
        }
        if name == "clip-path" && size.is_none() {
            if let Some(id) = &cut {
                attribute(name, &format!("url(#{id})"), out);
                continue;
            }
            // Without a clip path of that name in the page nothing is cut. Who
            // paints drawings would leave out the whole element.
            let is_here =
                v.starts_with("url(\"") && super::others::split(vm, n, inner(&v)).is_none();
            if !v.starts_with("url(") || is_here && crate::svg::hit::named_by(vm, n, &v).is_none() {
                continue;
            }
        }
        // As a box the drawing is faded, cut and moved like any other, unless
        // it is by something that only drawings have.
        let of_boxes = matches!(
            name,
            "opacity" | "filter" | "mask" | "clip-path" | "transform-origin"
        );
        if size.is_some() && of_boxes && (name == "clip-path" || !v.contains("url(")) {
            continue;
        }
        if let Some(a) = v.find("url(\"").filter(|_| v.contains('#')) {
            // The address of the page itself stands before the name.
            let (start, rest) = v.split_at(a);
            let address = rest["url(\"".len()..].split('"').next().unwrap_or("");
            let other = super::others::split(vm, n, address);
            let id = rest.split_once('#').and_then(|r| r.1.split_once('"'));
            v = match id {
                Some((id, more)) => format!("{start}url(#{id}{more}"),
                None => continue,
            };
            match other {
                Some((file, _)) => named.push((n, file)),
                None => wanted(n, &v, named),
            }
        }
        // Whoever draws knows only the older ways of writing a color.
        if ["color(", "lab(", "lch(", "oklab(", "oklch("]
            .iter()
            .any(|f| v.starts_with(f))
        {
            if let Some(c) = super::read::color(&v) {
                let [r, g, b, a] = c.0;
                v = format!("rgba({r}, {g}, {b}, {})", f32::from(a) / 255.0);
            }
        }
        if line {
            v = v.replace("px", "");
            if let Some(Steady::Thinner(by)) = steady {
                let all = crate::svg::numbers(&v);
                let all: Vec<String> = all.iter().map(|x| (x / by).to_string()).collect();
                if !all.is_empty() {
                    v = all.join(" ");
                }
            }
        }
        attribute(name, &v, out);
    }
    // Marks at the ends of lines are often larger than the room they have.
    if size.is_none() && set.has(number_of(P::OverflowX)) && !is_foreign {
        let is_seen = &*get(vm, k, P::OverflowX) == "visible";
        attribute("overflow", if is_seen { "visible" } else { "hidden" }, out);
    }
    // What the attribute is called stands for many properties by now.
    if size.is_none() && set.has(number_of(P::MaskImage)) {
        let v = get(vm, k, P::MaskImage);
        let id = v.split_once("url(\"").and_then(|r| r.1.split_once('"'));
        let address = id.map_or("", |r| r.0);
        if let Some((_, id)) = address.split_once('#') {
            let v = format!("url(#{id})");
            match super::others::split(vm, n, address) {
                Some((file, _)) => named.push((n, file)),
                None => wanted(n, &v, named),
            }
            attribute("mask", &v, out);
        }
    }
    for (name, value) in ended.iter().filter(|e| e.0 != "transform") {
        if value.contains("url(") {
            wanted(n, value, named);
        }
        attribute(name, value, out);
    }
    let moves = [P::Transform, P::Rotate, P::Scale, P::Translate].map(number_of);
    if size.is_some() {
        // The same goes for where it is moved to.
    } else if let Some((path, back)) = redrawn {
        attribute("d", path, out);
        attribute("transform", back, out);
    } else if let Some((_, t)) = ended.iter().find(|e| e.0 == "transform") {
        attribute("transform", t, out);
    } else if cascade::is_authored(vm, k, &moves) {
        if let Some(m) = super::skin::skin(vm, k)
            .effects
            .as_ref()
            .and_then(|e| e.transform.clone())
        {
            if let Some(m) = moved(vm, n, &m) {
                let m = m.map(|x| x.to_string()).join(",");
                attribute("transform", &format!("matrix({m})"), out);
            }
        }
    } else if let Some((_, t)) = attrs.iter().find(|a| a.0 == "transform") {
        attribute("transform", t, out);
    }
    out.push('>');
    if is_foreign {
        foreign::write(vm, n, out);
        out.push_str(if is_elsewhere { "</g></defs>" } else { "</g>" });
        return;
    }
    let end = match size {
        Some(_) => format!("</{tag}>\n"),
        None if is_elsewhere => format!("</{tag}></defs>"),
        None => format!("</{tag}>"),
    };
    work.push(Work::End(end));
    let at = work.len();
    let kids = page(vm).dom.children(n);
    work.extend(kids.map(|c| Work::Node(c, false)));
    work[at..].reverse();
}
/// Lines that stay as wide as they are however large the drawing is.
enum Steady {
    /// All of it is so many times as large, so the line has to be thinner.
    Thinner(f64),
    /// It is not as much wider as it is higher, and a line would be of two
    /// widths. The shape is written as it is on the screen instead, with what
    /// puts it back.
    Redrawn {
        path: String,
        back: String,
    },
    Usual,
}
impl Steady {
    fn of(vm: &mut Vm, n: NodeId) -> Steady {
        // Such a line does get wider with a `zoom`, so it is as if there were
        // none until the whole drawing is enlarged.
        let less = 1.0 / crate::svg::zoom_of(vm, n);
        let less = crate::matrix::plane([less, 0.0, 0.0, less, 0.0, 0.0]);
        let m = crate::css::matrix::times(&less, &crate::svg::to_screen(vm, n, true));
        let (across, down) = (m[0].hypot(m[1]), m[4].hypot(m[5]));
        let (across, down) = match (m[0] * m[5] - m[1] * m[4]).abs() {
            x if x > 1e-9 && x.is_finite() => (across, down),
            _ => return Steady::Usual,
        };
        if (across - down).abs() < 0.01 * across {
            return Steady::Thinner(across);
        }
        let own = page(vm).dom.attr(n, &LocalName::from("transform"));
        let own = own.map(|t| crate::svg::shape::transform(&t.to_str()));
        let back = crate::matrix::invert(&m).map(|b| match own {
            Some(own) => crate::css::matrix::times(&own, &b),
            None => b,
        });
        let outline = crate::svg::shape::outline(vm, n);
        let Some(b) = back.filter(|_| !outline.0.is_empty()) else {
            return Steady::Usual;
        };
        let mut path = String::new();
        for part in &outline.0 {
            for (i, p) in part.iter().enumerate() {
                let [x, y, ..] = crate::matrix::moved(&m, [p.0, p.1, 0.0, 1.0]);
                path.push(if i == 0 { 'M' } else { 'L' });
                path.push_str(&format!("{x:.2} {y:.2}"));
            }
            if part.len() > 2 && part.first() == part.last() {
                path.push('Z');
            }
        }
        let [a, c, e, f, g, h] = [b[0], b[1], b[4], b[5], b[12], b[13]];
        Steady::Redrawn {
            path,
            back: format!("matrix({a},{c},{e},{f},{g},{h})"),
        }
    }
}
/// How the styles of an element move it within its drawing.
pub fn moved_by(vm: &mut Vm, n: NodeId) -> Option<[f32; 6]> {
    let skin = super::skin::skin(vm, (n, 0));
    let m = skin.effects.as_ref()?.transform.clone()?;
    moved(vm, n, &m)
}
/// Turns go about a place in the drawing, or in the box around the element if
/// `transform-box` says so. That is the corner where no style names another.
fn moved(vm: &mut Vm, n: NodeId, m: &Moves) -> Option<[f32; 6]> {
    thread_local! {
        /// The box of a group hangs on how those in it are moved, who may ask
        /// for their boxes in turn. Past a few of them nobody can tell.
        static DEEP: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    }
    let deep = DEEP.get();
    let r = match deep < 4 {
        true => {
            DEEP.set(deep + 1);
            let r = crate::svg::shape::moving_box(vm, n);
            DEEP.set(deep);
            r.map(|r| ([r.x as f32, r.y as f32], [r.width as f32, r.height as f32]))
        }
        false => None,
    };
    let (at, size) = r.unwrap_or(([0.0; 2], [0.0; 2]));
    if cascade::names(vm, (n, 0)).has(number_of(P::TransformOrigin)) {
        return m.matrix(at, size);
    }
    let m = Moves {
        origin: [super::read::NONE; 2],
        ..m.clone()
    };
    m.matrix(at, size)
}
/// Notes what `url(#name)` asks for.
fn wanted(n: NodeId, v: &str, named: &mut Vec<(NodeId, String)>) {
    for part in v.split("url(").skip(1) {
        let name = part.split(')').next().unwrap_or("");
        let name = name.trim_matches(|c: char| c == '"' || c == '\'' || c.is_whitespace());
        if name.starts_with('#') {
            named.push((n, name.to_string()));
        }
    }
}
fn attribute(name: &str, value: &str, out: &mut String) {
    out.push(' ');
    out.push_str(name);
    out.push_str("=\"");
    escape(value, out);
    out.push('"');
}
fn escape(s: &str, out: &mut String) {
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\n' => out.push(' '),
            c if c < ' ' => out.push(' '),
            c => out.push(c),
        }
    }
}
