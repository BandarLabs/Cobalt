//! Which part of a drawing is at a place.

use super::shape::{self, transform};
use super::{fit, is, written};
use crate::css::cascade;
use crate::css::matrix::M;
use crate::matrix::moved;
use crate::page::page;
use kobo_dom::{ns, NodeId};
use kobo_js::Vm;

/// So many parts of one drawing are looked at, and one is looked for behind
/// the first only in smaller drawings.
const LOOKED_AT: usize = 20_000;
const SMALL: usize = 2_000;
/// A `use` may show something with another `use` in it, and so on.
const DEEP: u8 = 8;

type P = (f64, f64);

/// The point as it is before a matrix moves it.
fn back(m: &M, at: P) -> Option<P> {
    let [x, y, ..] = moved(&crate::matrix::invert(m)?, [at.0, at.1, 0.0, 1.0]);
    Some((x, y))
}
/// The shapes, texts and pictures of a drawing at a place in view, the topmost
/// first.
pub fn at(vm: &mut Vm, svg: NodeId, at: P) -> Vec<NodeId> {
    let m = fit(vm, svg);
    let Some(at) = back(&m, at) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut work: Vec<(NodeId, P)> = children(vm, svg, at);
    let mut left = LOOKED_AT;
    while let Some((n, at)) = work.pop() {
        left = left.saturating_sub(1);
        if left == 0 || (left < LOOKED_AT - SMALL && !out.is_empty()) {
            break;
        }
        let Some((tag, at)) = enter(vm, n, at) else {
            continue;
        };
        if matches!(&*tag, "svg" | "g" | "a" | "switch") {
            work.extend(children(vm, n, at));
        } else if is_on(vm, n, &tag, at, (DEEP, &mut left)) {
            out.push(n);
        }
    }
    out
}
/// The children of a part, the last of which is painted over the others.
fn children(vm: &mut Vm, n: NodeId, at: P) -> Vec<(NodeId, P)> {
    let all = page(vm).dom.child_elements(n);
    all.map(|c| (c, at)).collect()
}
/// The name of a part that is drawn, and the point in its own coordinates.
fn enter(vm: &mut Vm, n: NodeId, at: P) -> Option<(String, P)> {
    let dom = &page(vm).dom;
    let e = dom.element(n).filter(|e| e.name.ns == ns!(svg))?;
    let tag = e.name.local.to_string();
    let is_drawn = matches!(
        &*tag,
        "svg"
            | "g"
            | "a"
            | "switch"
            | "text"
            | "image"
            | "foreignObject"
            | "use"
            | "path"
            | "rect"
            | "circle"
            | "ellipse"
            | "line"
            | "polyline"
            | "polygon"
    );
    if !is_drawn {
        return None;
    }
    let m = match is(dom, n, "svg") {
        true => Some(fit(vm, n)),
        false => written(dom, n, "transform").map(|t| transform(&t)),
    };
    if &*cascade::named(vm, (n, 0), "display") == "none" {
        return None;
    }
    let at = match m {
        Some(m) => back(&m, at)?,
        None => at,
    };
    Some((tag, at))
}
/// Whether a point is on a part that has nothing in it, as far as
/// `pointer-events` lets it be touched there.
fn is_on(vm: &mut Vm, n: NodeId, tag: &str, at: P, limits: (u8, &mut usize)) -> bool {
    let word = cascade::named(vm, (n, 0), "pointer-events");
    let (seen, painted) = match &*word {
        "none" => return false,
        "all" | "fill" | "stroke" | "bounding-box" => (false, false),
        "painted" => (false, true),
        "visible" | "visibleFill" | "visibleStroke" => (true, false),
        _ => (true, true),
    };
    if seen && &*cascade::named(vm, (n, 0), "visibility") != "visible" {
        return false;
    }
    let is_boxed = matches!(tag, "text" | "image" | "foreignObject") || &*word == "bounding-box";
    if is_boxed {
        return shape::bounds(vm, n).is_some_and(|r| {
            (r.x..r.x + r.width).contains(&at.0) && (r.y..r.y + r.height).contains(&at.1)
        });
    }
    if tag == "use" {
        return is_on_shown(vm, n, at, limits);
    }
    let mut paints = |name: &str| !painted || &*cascade::named(vm, (n, 0), name) != "none";
    let fill = !matches!(&*word, "stroke" | "visibleStroke") && paints("fill");
    let stroke = !matches!(&*word, "fill" | "visibleFill") && paints("stroke");
    let line = shape::outline(vm, n);
    if fill && tag != "line" && line.holds(at.0, at.1) {
        return true;
    }
    if !stroke {
        return false;
    }
    let wide = cascade::named(vm, (n, 0), "stroke-width");
    let wide = shape::number(&wide).map_or(1.0, |w| w.0);
    line.distance(at.0, at.1) <= wide / 2.0
}
/// Whether a point is on what a `use` shows.
fn is_on_shown(vm: &mut Vm, n: NodeId, at: P, (deep, left): (u8, &mut usize)) -> bool {
    let Some(deep) = deep.checked_sub(1) else {
        return false;
    };
    let dom = &page(vm).dom;
    let link = written(dom, n, "href").or_else(|| written(dom, n, "xlink:href"));
    let Some(id) = link.as_deref().and_then(|l| l.strip_prefix('#')) else {
        return false;
    };
    let Some(shown) = dom.by_id(dom.root(n), &id.into()) else {
        return false;
    };
    let mut side = |name: &str| {
        let t = written(&page(vm).dom, n, name);
        t.and_then(|t| shape::number(&t).map(|x| x.0))
            .unwrap_or(0.0)
    };
    let at = (at.0 - side("x"), at.1 - side("y"));
    let mut work = vec![(shown, at)];
    while let Some((n, at)) = work.pop() {
        *left = left.saturating_sub(1);
        if *left == 0 {
            return false;
        }
        // Something kept to be shown elsewhere is only drawn there.
        let is_kept = is(&page(vm).dom, n, "symbol");
        let Some((tag, at)) = (match is_kept {
            true => Some(("g".into(), at)),
            false => enter(vm, n, at),
        }) else {
            continue;
        };
        if matches!(&*tag, "svg" | "g" | "a" | "switch") {
            work.extend(children(vm, n, at));
        } else if is_on(vm, n, &tag, at, (deep, &mut *left)) {
            return true;
        }
    }
    false
}
