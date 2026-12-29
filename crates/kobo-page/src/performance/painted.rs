//! What there is to see of a document, for those who ask when its reader saw
//! something for the first time.

use crate::boxes::{flat_kids, scroll, scroll::Pane};
use crate::css::cascade::{self, Key};
use crate::css::compute;
use crate::geometry::box_of;
use crate::image;
use crate::page::{page, Page};
use crate::scene::pictures;
use kobo_dom::{local_name, Data, NodeId};
use kobo_js::Vm;

/// How much is painted of a document.
#[derive(Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Painted {
    #[default]
    Nothing,
    /// Colours, or a place that a frame takes.
    Something,
    /// Text or a picture.
    Content,
}
/// So many nodes are looked through for something that can be seen.
const SEEN: usize = 400;

/// Looks for the first text or picture that is to be seen.
pub fn look(vm: &mut Vm, doc: NodeId) -> Painted {
    let mut found = Painted::Nothing;
    let mut open: Vec<NodeId> = page(vm).dom.document_element(doc).into_iter().collect();
    let mut left = SEEN;
    while let Some(n) = open.pop() {
        if left == 0 {
            break;
        }
        left -= 1;
        match &page(vm).dom.node(n).data {
            Data::Text(t) if !t.is_blank() => {
                let holder = page(vm).dom.parent(n);
                if holder.is_some_and(|h| is_visible(vm, h) && is_on_paper(vm, h)) {
                    return Painted::Content;
                }
                continue;
            }
            Data::Element(_) => {}
            _ => continue,
        }
        // Nothing in these can be seen, whatever it says of itself.
        if says(vm, (n, 0), "display", "none") || says(vm, (n, 0), "opacity", "0") {
            continue;
        }
        if is_visible(vm, n) && found < Painted::Content {
            let own = of_element(vm, n);
            if own > found && (is_on_paper(vm, n) || is_unmeasured(vm, n)) {
                found = own;
            }
            if found == Painted::Content {
                return found;
            }
        }
        if !page(vm)
            .dom
            .element(n)
            .is_some_and(|e| &*e.name.local == "svg")
        {
            let from = open.len();
            open.extend(flat_kids(&page(vm).dom, n));
            open[from..].reverse();
        }
    }
    found
}
fn says(vm: &mut Vm, k: Key, name: &str, what: &str) -> bool {
    &*cascade::named(vm, k, name) == what
}
fn is_visible(vm: &mut Vm, n: NodeId) -> bool {
    says(vm, (n, 0), "visibility", "visible") && cascade::is_shown(vm, n)
}
/// Whether a box has a size and is where one can scroll to.
fn is_on_paper(vm: &mut Vm, n: NodeId) -> bool {
    let doc = page(vm).dom.node(n).doc;
    is_all(vm, n) || is_within(vm, n, |p| scroll::room(p, Pane::Window(doc)))
}
/// Whether an element shows a picture in place of what is in it whose size
/// nobody knows yet.
fn is_unmeasured(vm: &mut Vm, n: NodeId) -> bool {
    let content = cascade::named(vm, (n, 0), "content");
    !compute::pictures_in(&content).is_empty()
        && box_of(vm, n).is_none_or(|r| r.width == 0.0 || r.height == 0.0)
}
/// Whether one looks at a box now.
fn is_in_sight(vm: &mut Vm, n: NodeId) -> bool {
    let doc = page(vm).dom.node(n).doc;
    is_all(vm, n)
        || is_within(vm, n, |p| {
            let (x, y) = scroll::position(p, Pane::Window(doc));
            Some([(x, x), (y, y)])
        })
}
/// What is behind these two is behind all of the page.
fn is_all(vm: &mut Vm, n: NodeId) -> bool {
    let dom = &page(vm).dom;
    dom.is_html(n, &local_name!("body")) || dom.is_html(n, &local_name!("html"))
}
/// Whether something of a box is seen when one has scrolled by so much, at
/// least and at most.
fn is_within(
    vm: &mut Vm,
    n: NodeId,
    room: impl FnOnce(&mut Page) -> Option<[(f64, f64); 2]>,
) -> bool {
    let doc = page(vm).dom.node(n).doc;
    let Some(r) = box_of(vm, n) else {
        return false;
    };
    let p = page(vm);
    let Some([across, down]) = room(p) else {
        return true;
    };
    let pane = Pane::Window(doc);
    let ((x, y), size) = (scroll::position(p, pane), scroll::room_of(p, pane));
    let is_in = |from: f64, long: f64, at: f64, (low, high): (f64, f64), seen: f64| {
        let from = from + at;
        long > 0.0 && from + long > low && from < high + seen
    };
    is_in(r.x, r.width, x, across, size[0]) && is_in(r.y, r.height, y, down, size[1])
}
/// What an element paints by itself, wherever it is.
fn of_element(vm: &mut Vm, n: NodeId) -> Painted {
    let p = page(vm);
    let name = p.dom.element(n).map(|e| e.name.local.to_string());
    let name = name.unwrap_or_default();
    let is_content = match &*name {
        "img" => image::natural_size(p, n).is_some_and(|(s, _)| s[0] > 0 && s[1] > 0),
        "svg" => draws(vm, n),
        "canvas" => crate::canvas::pixels::is_in_use(p, n),
        "video" => image::poster(vm, n).is_some_and(|url| image::is_there(page(vm), &url)),
        "input" | "textarea" => {
            let is_text = crate::field::is_field(p, n);
            is_text && !crate::forms::value_of(p, n).is_blank()
        }
        _ => false,
    };
    if is_content || shows_picture(vm, (n, 0)) {
        return Painted::Content;
    }
    for part in ["before", "after"] {
        if let Some(k) = cascade::styled_part(vm, n, part) {
            if part_shows(vm, k) {
                return Painted::Content;
            }
        }
    }
    let is_plain = says(vm, (n, 0), "background-color", "rgba(0, 0, 0, 0)")
        && says(vm, (n, 0), "background-image", "none");
    match is_plain && !matches!(&*name, "iframe" | "embed" | "object") {
        true => Painted::Nothing,
        false => Painted::Something,
    }
}
/// Whether something has a picture behind it, around it or in place of what is
/// in it, and it has come.
fn shows_picture(vm: &mut Vm, k: Key) -> bool {
    for name in [
        "background-image",
        "border-image-source",
        "mask-image",
        "content",
    ] {
        let what = cascade::named(vm, k, name);
        if !has_picture(vm, k.0, &what) {
            continue;
        }
        let size = match name {
            "background-image" => cascade::named(vm, k, "background-size"),
            _ => return true,
        };
        if !size
            .split(' ')
            .any(|t| t.starts_with("0px") || t.starts_with("0%"))
        {
            return true;
        }
    }
    false
}
/// Whether a picture that an element shows in this way has come.
fn has_picture(vm: &mut Vm, n: NodeId, text: &str) -> bool {
    let all = compute::pictures_in(text);
    if all.is_empty() {
        return false;
    }
    // Where nobody draws them, none is ever asked for.
    if !pictures::is_on(vm) || all.iter().any(|url| image::is_there(page(vm), url)) {
        return true;
    }
    if super::is_awaited(page(vm)) && (is_in_sight(vm, n) || is_unmeasured(vm, n)) {
        // Whoever draws the page asks for the same ones, but a frame can be
        // made without anybody who draws it.
        pictures::is_coming(vm, &all[0], true);
    }
    false
}
/// Whether a pseudo-element before or after what is in an element is seen.
fn part_shows(vm: &mut Vm, k: Key) -> bool {
    let content = cascade::named(vm, k, "content");
    if matches!(&*content, "none" | "normal") {
        return false;
    }
    let is_blank = content.chars().all(|c| c == '"' || c.is_whitespace());
    let is_text = !is_blank && compute::pictures_in(&content).is_empty();
    (is_text || shows_picture(vm, k))
        && !says(vm, k, "display", "none")
        && !says(vm, k, "opacity", "0")
        && says(vm, k, "visibility", "visible")
}
/// Whether a drawing draws anything.
fn draws(vm: &mut Vm, svg: NodeId) -> bool {
    let mut open: Vec<NodeId> = page(vm).dom.children(svg).collect();
    for _ in 0..SEEN {
        let Some(n) = open.pop() else { break };
        let Some(e) = page(vm).dom.element(n) else {
            continue;
        };
        let is_drawn = match &*e.name.local {
            "circle" | "ellipse" | "image" | "line" | "path" | "polygon" | "polyline" | "rect"
            | "text" | "use" | "foreignObject" => true,
            "a" | "g" | "svg" | "switch" => false,
            _ => continue,
        };
        if says(vm, (n, 0), "display", "none") {
            continue;
        }
        if is_drawn {
            return true;
        }
        open.extend(page(vm).dom.children(n));
    }
    false
}
