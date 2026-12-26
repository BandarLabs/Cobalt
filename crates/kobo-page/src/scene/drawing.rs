//! Drawings that stand in the page itself, written out as files of their own.
//!
//! Styles of the page reach into them, colors come from the text around them,
//! and icons are often kept elsewhere in the page and only named where they
//! are used. The one who draws knows nothing of all that, so it is worked in
//! here.

use super::pictures::{Art, Gallery, Of};
use super::skin::{get, id as number_of, Moves, P};
use crate::css::{cascade, hints, props};
use crate::page::page;
use kobo_dom::tree::Data;
use kobo_dom::{ns, NodeId};
use kobo_js::Vm;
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

/// An `svg` element as a file, drawn that large.
pub fn write(vm: &mut Vm, root: NodeId, size: [f32; 2]) -> String {
    let mut out = String::new();
    // Everything that is named and not in here, each once.
    let mut named: Vec<(NodeId, String)> = Vec::new();
    let mut files: Vec<String> = Vec::new();
    let mut here: HashSet<NodeId> = HashSet::new();
    let mut work = vec![Work::Node(root, true)];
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
                        (top && n == root).then_some(size),
                        &mut out,
                        &mut work,
                        &mut named,
                    );
                }
            }
            if out.len() + more.len() > MOST {
                return String::new();
            }
        }
        // What was written is the drawing first and then what it needs.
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

fn node(
    vm: &mut Vm,
    n: NodeId,
    size: Option<[f32; 2]>,
    out: &mut String,
    work: &mut Vec<Work>,
    named: &mut Vec<(NodeId, String)>,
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
        "script" | "style" | "foreignObject" | "title" | "desc" | "metadata" | "animate" | "set"
    ) || tag.starts_with("animate")
    {
        return;
    }
    let attrs: Vec<(String, String)> = e
        .attrs
        .iter()
        .map(|a| (a.name.local.to_string(), a.value.to_str().to_string()))
        .collect();
    let k = (n, 0);
    let set = cascade::names(vm, k);
    if size.is_none() && set.has(number_of(P::Display)) && &*get(vm, k, P::Display) == "none" {
        return;
    }
    out.push('<');
    out.push_str(&tag);
    if let Some([w, h]) = size {
        out.push_str(" xmlns=\"http://www.w3.org/2000/svg\"");
        out.push_str(" xmlns:xlink=\"http://www.w3.org/1999/xlink\"");
        out.push_str(&format!(" width=\"{w}\" height=\"{h}\""));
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
        if !(top || set.has(i)) {
            continue;
        }
        let mut v = cascade::value(vm, k, i).to_string();
        if size.is_none() {
            // An icon that is used somewhere takes from there what it does not
            // say itself, so here it may not have it from its own place yet.
            match cascade::plain(vm, k, i) {
                Some(t) if t.eq_ignore_ascii_case("currentcolor") => v = "currentColor".into(),
                None if props::long(i).inherited() => continue,
                _ => {}
            }
        }
        // As a box the drawing is faded, cut and moved like any other, unless
        // it is by something that only drawings have.
        let of_boxes = matches!(
            name,
            "opacity" | "filter" | "mask" | "clip-path" | "transform-origin"
        );
        if size.is_some() && of_boxes && !v.contains("url(") {
            continue;
        }
        if let Some(a) = v.find("url(\"").filter(|_| v.contains('#')) {
            // The address of the page itself stands before the name.
            let (start, rest) = v.split_at(a);
            let id = rest.split_once('#').and_then(|r| r.1.split_once('"'));
            v = match id {
                Some((id, more)) => format!("{start}url(#{id}{more}"),
                None => continue,
            };
            wanted(n, &v, named);
        }
        if name == "stroke-dasharray" || name == "stroke-width" || name == "stroke-dashoffset" {
            v = v.replace("px", "");
        }
        attribute(name, &v, out);
    }
    let moves = [P::Transform, P::Rotate, P::Scale, P::Translate].map(number_of);
    if size.is_some() {
        // The same goes for where it is moved to.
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
    let end = match size {
        Some(_) => format!("</{tag}>\n"),
        None => format!("</{tag}>"),
    };
    work.push(Work::End(end));
    let at = work.len();
    let kids = page(vm).dom.children(n);
    work.extend(kids.map(|c| Work::Node(c, false)));
    work[at..].reverse();
}
/// Turns go about a place in the drawing, which without `transform-box` is
/// its corner.
fn moved(vm: &mut Vm, n: NodeId, m: &Moves) -> Option<[f32; 6]> {
    let own = &*get(vm, (n, 0), P::TransformBox) == "fill-box";
    let r = match own {
        true => crate::svg::shape::bounds(vm, n)
            .map(|r| ([r.x as f32, r.y as f32], [r.width as f32, r.height as f32])),
        false => None,
    };
    let (at, size) = r.unwrap_or(([0.0; 2], [0.0; 2]));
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
