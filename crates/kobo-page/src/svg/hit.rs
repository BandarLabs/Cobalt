//! What of a drawing is at a place. A chart wants to know which of its bars was
//! touched, and a map which country.

use super::shape::{self, length, moved_by, Outline};
use super::{fit, is, used};
use crate::css::matrix::{times, M};
use crate::css::{cascade, props};
use crate::matrix::{invert, moved};
use crate::page::{page, Part};
use kobo_dom::{ns, LocalName, NodeId};
use kobo_js::Vm;
use kobo_paint::canvas::Transform;
use kobo_paint::canvas::{self, FillRule, Line, LineCap, LineJoin, PathBuilder, Stroke};
use std::any::Any;
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};

type P = (f64, f64);

/// The boxes around paths, for as long as their text stays the same. Every move
/// of a mouse asks a map for all of its countries.
#[derive(Default)]
struct Known(HashMap<NodeId, (u64, Option<[f64; 4]>)>);
impl Part for Known {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}
/// Paths shorter than this are read as quickly as looked for.
const SHORT: usize = 100;

pub(super) fn value(vm: &mut Vm, n: NodeId, name: &str) -> String {
    cascade::named(vm, (n, 0), name).to_string()
}
/// The same for what few elements have, without a look at what is around them.
fn own(vm: &mut Vm, n: NodeId, name: &str) -> Option<String> {
    let p = props::id(name);
    let says = cascade::names(vm, (n, 0)).has(p);
    says.then(|| cascade::value(vm, (n, 0), p).to_string())
}
fn back(m: &M, at: P) -> Option<P> {
    let [x, y, _, w] = moved(&invert(m)?, [at.0, at.1, 0.0, 1.0]);
    (x.is_finite() && y.is_finite() && w != 0.0).then_some((x, y))
}

/// The elements of a drawing at a place in view, the topmost first.
pub fn under(vm: &mut Vm, svg: NodeId, at: P) -> Vec<NodeId> {
    let m = super::to_screen(vm, svg, true);
    let mut work = Vec::new();
    push_kids(vm, svg, &m, None, 0, &mut work);
    walk(vm, work, at)
}
/// What an element that uses another one shows of it at a place in view: the
/// element that is touched there and all around it, as far as they are used.
pub fn used_at(vm: &mut Vm, n: NodeId, at: P) -> Vec<NodeId> {
    let m = super::to_screen(vm, n, true);
    let Some((what, by)) = used(vm, n) else {
        return Vec::new();
    };
    let m = times(&m, &by);
    let mut work = Vec::new();
    match is(&page(vm).dom, what, "symbol") {
        true => push_kids(vm, what, &m, None, 1, &mut work),
        false => work.push((what, m, None, 1)),
    }
    let found = walk(vm, work, at);
    let dom = &page(vm).dom;
    let up = |k: &NodeId| dom.parent(*k).filter(|_| *k != what);
    std::iter::successors(found.first().copied(), up).collect()
}
fn walk(vm: &mut Vm, mut work: Vec<Work>, at: P) -> Vec<NodeId> {
    let mut out = Vec::new();
    // What is used may use others, twice each.
    let mut left = 100_000u32;
    while let Some((n, m, stands_for, deep)) = work.pop() {
        left = left.saturating_sub(1);
        if left == 0 {
            break;
        }
        let Some(e) = page(vm).dom.element(n).filter(|e| e.name.ns == ns!(svg)) else {
            continue;
        };
        let tag = e.name.local.to_string();
        if shape::is_never_drawn(&tag) || !super::suits(vm, n) {
            continue;
        }
        if own(vm, n, "display").as_deref() == Some("none") {
            continue;
        }
        let m = match moved_by(vm, n) {
            Some(own) => times(&m, &own),
            None => m,
        };
        if !is_in_clip(vm, n, &m, at, 0) {
            continue;
        }
        let told = stands_for.unwrap_or(n);
        let touch = value(vm, n, "pointer-events").to_ascii_lowercase();
        if touch == "bounding-box" {
            let r = match &*tag {
                // One within another has the place that it was given.
                "svg" => {
                    let (w, h) = shape::size_of(vm, n);
                    let x = length(vm, n, "x").unwrap_or(0.0);
                    let y = length(vm, n, "y").unwrap_or(0.0);
                    Some(crate::rect::Rect::new(x, y, w, h))
                }
                _ => shape::bounds(vm, n),
            };
            let is_in = back(&m, at).zip(r).is_some_and(|((x, y), r)| {
                (r.x..=r.x + r.width).contains(&x) && (r.y..=r.y + r.height).contains(&y)
            });
            if is_in {
                // Of a text it is the part whose letter is there.
                let letter = match tag == "text" {
                    true => back(&m, at).and_then(|p| {
                        let laid = super::text::of(vm, n);
                        let i = laid.signs.iter().rposition(|s| s.holds(p))?;
                        laid.owner(i)
                    }),
                    false => None,
                };
                out.push(stands_for.or(letter).unwrap_or(n));
            }
        }
        match &*tag {
            "svg" => {
                if own(vm, n, "overflow-x").as_deref() != Some("visible") {
                    let (w, h) = shape::size_of(vm, n);
                    let x = length(vm, n, "x").unwrap_or(0.0);
                    let y = length(vm, n, "y").unwrap_or(0.0);
                    let is_in = back(&m, at)
                        .is_some_and(|p| (x..=x + w).contains(&p.0) && (y..=y + h).contains(&p.1));
                    if !is_in {
                        continue;
                    }
                }
                let m = times(&m, &fit(vm, n));
                push_kids(vm, n, &m, stands_for, deep, &mut work);
            }
            "g" | "a" => push_kids(vm, n, &m, stands_for, deep, &mut work),
            "switch" => {
                let first = shape::chosen(vm, n);
                work.extend(first.map(|k| (k, m, stands_for, deep)));
            }
            "use" => {
                let Some((what, by)) = used(vm, n).filter(|_| deep < 32) else {
                    continue;
                };
                let m = times(&m, &by);
                match is(&page(vm).dom, what, "symbol") {
                    true => push_kids(vm, what, &m, Some(told), deep + 1, &mut work),
                    false => work.push((what, m, Some(told), deep + 1)),
                }
            }
            "text" => {
                let Some(p) = back(&m, at) else { continue };
                let laid = super::text::of(vm, n);
                let mut last = None;
                for (i, s) in laid.signs.iter().enumerate() {
                    if s.first != i || !s.holds(p) {
                        continue;
                    }
                    let Some(of) = laid.owner(i).filter(|of| last != Some(*of)) else {
                        continue;
                    };
                    last = Some(of);
                    let touch = value(vm, of, "pointer-events").to_ascii_lowercase();
                    let takes = takes(vm, of, &touch);
                    if takes[0] || takes[1] {
                        out.push(stands_for.unwrap_or(of));
                    }
                }
            }
            "image" | "foreignObject" => {
                let [x, y, w, h] = super::picture_at(vm, n);
                let Some(p) = back(&m, at) else { continue };
                if !(x..=x + w).contains(&p.0) || !(y..=y + h).contains(&p.1) {
                    continue;
                }
                let is_seen = value(vm, n, "visibility") == "visible";
                let takes = match &*touch {
                    "none" | "bounding-box" => false,
                    "painted" | "fill" | "stroke" | "all" => true,
                    _ => is_seen,
                };
                out.extend(takes.then_some(told));
            }
            _ => {
                if is_on_shape(vm, n, &tag, &touch, &m, at) {
                    out.push(told);
                }
            }
        }
    }
    out.reverse();
    out
}
type Work = (NodeId, M, Option<NodeId>, u32);
fn push_kids(
    vm: &mut Vm,
    n: NodeId,
    m: &M,
    stands_for: Option<NodeId>,
    deep: u32,
    work: &mut Vec<Work>,
) {
    let dom = &page(vm).dom;
    let from = work.len();
    let kids = dom.children(n).filter(|&k| dom.is_element(k));
    work.extend(kids.map(|k| (k, *m, stands_for, deep)));
    work[from..].reverse();
}
/// Whether what an element is filled with, and the line around it, can be
/// touched.
pub(super) fn takes(vm: &mut Vm, n: NodeId, touch: &str) -> [bool; 2] {
    let mut painted = |name: &str| value(vm, n, name) != "none";
    let mut out = match touch {
        "none" | "bounding-box" => return [false; 2],
        "visiblefill" | "fill" => [true, false],
        "visiblestroke" | "stroke" => [false, true],
        "visible" | "all" => [true; 2],
        _ => [painted("fill"), painted("stroke")],
    };
    let anyhow = matches!(touch, "painted" | "fill" | "stroke" | "all");
    if !anyhow && value(vm, n, "visibility") != "visible" {
        out = [false; 2];
    }
    out
}
fn is_on_shape(vm: &mut Vm, n: NodeId, tag: &str, touch: &str, m: &M, at: P) -> bool {
    if !matches!(
        tag,
        "rect" | "circle" | "ellipse" | "line" | "polyline" | "polygon" | "path"
    ) {
        return false;
    }
    let [fill, stroke] = takes(vm, n, touch);
    if !fill && !stroke {
        return false;
    }
    let Some(p) = back(m, at) else { return false };
    let wide = if stroke { line_width(vm, n) } else { 0.0 };
    if tag == "path" && is_far(vm, n, m, p, wide) {
        return false;
    }
    let outline = shape::outline(vm, n);
    if fill && tag != "line" {
        let odd = value(vm, n, "fill-rule") == "evenodd";
        if outline.takes(p.0, p.1, odd) {
            return true;
        }
    }
    stroke && is_on_line(vm, n, &outline, m, p)
}
pub(super) fn line_width(vm: &mut Vm, n: NodeId) -> f64 {
    let wide = value(vm, n, "stroke-width");
    shape::read(vm, n, "stroke-width", &wide).map_or(1.0, |w| w.max(0.0))
}
/// Where all that is drawn of a part of a drawing is seen, its line included.
pub fn painted_in_view(vm: &mut Vm, n: NodeId) -> Option<crate::rect::Rect> {
    const LINED: [&str; 9] = [
        "rect", "circle", "ellipse", "line", "path", "polygon", "polyline", "text", "tspan",
    ];
    let (m, mut r) = super::place_in_view(vm, n)?;
    let has_line = LINED.iter().any(|t| is(&page(vm).dom, n, t));
    if has_line && value(vm, n, "stroke") != "none" {
        r = r.grown([line_width(vm, n) / 2.0; 4]);
    }
    Some(super::around(&m, r))
}
/// The rectangle around what the clip path that a part of a drawing names lets
/// through, in view. `None` in it is nothing, and `None` alone means that there
/// is none.
pub fn left_by_clip(vm: &mut Vm, n: NodeId) -> Option<Option<crate::rect::Rect>> {
    let clip = own(vm, n, "clip-path").filter(|c| c.starts_with("url("))?;
    let by = named_by(vm, n, &clip)?;
    let mut m = super::to_screen(vm, n, true);
    let units = page(vm).dom.attr(by, &LocalName::from("clipPathUnits"));
    if units.is_some_and(|t| t.to_str() == "objectBoundingBox") {
        let b = shape::bounds(vm, n)?;
        let mut into = crate::css::matrix::ONE;
        (into[0], into[5], into[12], into[13]) = (b.width, b.height, b.x, b.y);
        m = times(&m, &into);
    }
    let kids: Vec<NodeId> = page(vm).dom.children(by).collect();
    let mut all: Option<crate::rect::Rect> = None;
    for k in kids {
        let Some(r) = shape::bounds(vm, k) else {
            continue;
        };
        let r = match moved_by(vm, k) {
            Some(own) => super::around(&times(&m, &own), r),
            None => super::around(&m, r),
        };
        all = Some(all.map_or(r, |a| crate::boxes::query::joined(&[a, r])));
    }
    Some(all)
}
/// Whether a point is nowhere near a path, which is known without reading it
/// once more.
fn is_far(vm: &mut Vm, n: NodeId, m: &M, p: P, wide: f64) -> bool {
    let long = page(vm).dom.attr(n, &LocalName::from("d"));
    if long.is_some_and(|d| d.to_str().len() < SHORT) || shape::styled(vm, n, "d").is_some() {
        return false;
    }
    let Some([l, t, r, b]) = box_of(vm, n) else {
        return true;
    };
    // One that does not grow with the drawing does with a `zoom` of the page.
    let wide = wide * super::zoom_of(vm, n).max(1.0);
    let room = line_room(m, wide) + 1.0;
    p.0 < l - room || p.0 > r + room || p.1 < t - room || p.1 > b + room
}
/// How far a line may reach from the shape it is around. Its corners go further
/// than its sides, and one that does not grow with the drawing may be as wide
/// as anything.
fn line_room(m: &M, wide: f64) -> f64 {
    let scale = m[0].hypot(m[1]).min(m[4].hypot(m[5])).max(1e-9);
    wide * 5.0 * (1.0 / scale).max(1.0)
}
/// The box around a shape with room for its line, as it is moved by a matrix.
pub fn with_line(vm: &mut Vm, n: NodeId, m: &M) -> Option<Outline> {
    let [l, t, r, b] = box_of(vm, n)?;
    let room = match &*value(vm, n, "stroke") {
        "none" => 0.0,
        _ => {
            let wide = line_width(vm, n);
            line_room(m, wide)
        }
    };
    let (l, t, r, b) = (l - room, t - room, r + room, b + room);
    Some(Outline(vec![vec![(l, t), (r, t), (r, b), (l, b)]]))
}
/// The box around the points of a shape.
fn box_of(vm: &mut Vm, n: NodeId) -> Option<[f64; 4]> {
    let one = |vm: &mut Vm| {
        let mut all = None;
        shape::outline(vm, n).around(&crate::css::matrix::ONE, &mut all);
        all
    };
    let d = page(vm).dom.attr(n, &LocalName::from("d"));
    let d = d.filter(|d| d.to_str().len() >= SHORT).cloned();
    let Some(d) = d.filter(|_| shape::styled(vm, n, "d").is_none()) else {
        return one(vm);
    };
    let d = d.to_str();
    let mut h = DefaultHasher::new();
    d.hash(&mut h);
    let of = h.finish();
    let old = page(vm)
        .part_ref::<Known>()
        .and_then(|k| k.0.get(&n))
        .copied();
    match old {
        Some((then, r)) if then == of => r,
        _ => {
            let all = one(vm);
            let known = &mut page(vm).part::<Known>().0;
            if known.len() >= 20_000 {
                known.clear();
            }
            known.insert(n, (of, all));
            all
        }
    }
}

/// How much longer a corner may be than the line is wide.
fn miter_limit(vm: &mut Vm, n: NodeId) -> f64 {
    let limit = value(vm, n, "stroke-miterlimit");
    shape::number(&limit).map_or(4.0, |x| x.0).max(1.0)
}
/// The line of a shape, this wide and without its dashes.
fn stroke_of(vm: &mut Vm, n: NodeId, wide: f64) -> Stroke {
    Stroke {
        width: wide as f32,
        miter_limit: miter_limit(vm, n) as f32,
        line_cap: match &*value(vm, n, "stroke-linecap") {
            "round" => LineCap::Round,
            "square" => LineCap::Square,
            _ => LineCap::Butt,
        },
        line_join: match &*value(vm, n, "stroke-linejoin") {
            "round" => LineJoin::Round,
            "bevel" => LineJoin::Bevel,
            _ => LineJoin::Miter,
        },
        dash: None,
    }
}
/// An outline as the painter has it, so much larger around a point that is its
/// corner then.
fn path_of(outline: &Outline, corner: P, grow: f64) -> Option<canvas::Path> {
    let put = |q: P| {
        let [x, y] = [q.0 - corner.0, q.1 - corner.1].map(|x| (x * grow) as f32);
        (x, y)
    };
    let mut path = PathBuilder::new();
    for part in &outline.0 {
        let closed = part.len() > 2 && part.first() == part.last();
        let end = part.len() - usize::from(closed);
        for (i, &q) in part[..end].iter().enumerate() {
            let (x, y) = put(q);
            match i {
                0 => path.move_to(x, y),
                _ => path.line_to(x, y),
            }
        }
        if closed {
            path.close();
        }
    }
    path.finish()
}
/// The edges of the line around a shape, with its corners and ends. Dashes do
/// not count for how large it is. Nothing where no line is drawn.
pub fn edges_of_line(vm: &mut Vm, n: NodeId, outline: &Outline) -> Option<Outline> {
    let wide = line_width(vm, n);
    if wide <= 0.0 || &*value(vm, n, "stroke") == "none" {
        return None;
    }
    let corner = *outline.0.first()?.first()?;
    // As above, a fine line is best looked at larger.
    let grow = if wide < 1.0 { 1.0 / wide } else { 1.0 };
    let path = path_of(outline, corner, grow)?;
    let stroke = stroke_of(vm, n, wide * grow);
    let edges = canvas::edges_of_line(&path, &stroke)?;
    let back = |[x, y]: [f32; 2]| {
        (
            f64::from(x) / grow + corner.0,
            f64::from(y) / grow + corner.1,
        )
    };
    let parts = edges.into_iter();
    Some(Outline(
        parts.map(|p| p.into_iter().map(back).collect()).collect(),
    ))
}

/// Whether a point is on the line around a shape, dashes, corners and all.
pub fn is_on_line(vm: &mut Vm, n: NodeId, outline: &Outline, m: &M, p: P) -> bool {
    let mut wide = line_width(vm, n);
    if wide <= 0.0 {
        return false;
    }
    let steady = own(vm, n, "vector-effect").as_deref() == Some("non-scaling-stroke");
    let (mut outline, mut p) = (std::borrow::Cow::Borrowed(outline), p);
    if steady {
        // Its line is drawn where it is seen and not in the drawing, though a
        // `zoom` makes that wider too.
        let less = 1.0 / super::zoom_of(vm, n);
        let mut m = times(&crate::matrix::plane([less, 0.0, 0.0, less, 0.0, 0.0]), m);
        (m[12], m[13]) = (0.0, 0.0);
        let [x, y, ..] = moved(&m, [p.0, p.1, 0.0, 1.0]);
        (p, outline) = ((x, y), std::borrow::Cow::Owned(outline.placed(&m)));
    }
    let limit = miter_limit(vm, n);
    let far = outline.distance(p.0, p.1);
    if far > wide / 2.0 * limit.max(2.0) {
        return false;
    }
    let dashes = value(vm, n, "stroke-dasharray");
    let mut all = Vec::new();
    for d in dashes.split(|c: char| c == ',' || c.is_ascii_whitespace()) {
        all.extend(shape::read(vm, n, "stroke-dasharray", d));
    }
    if all.len() % 2 == 1 {
        all.extend_from_within(..);
    }
    let mut offset = value(vm, n, "stroke-dashoffset");
    let mut offset = shape::read(vm, n, "stroke-dashoffset", &std::mem::take(&mut offset));
    if let Some(told) = shape::shown(vm, n, "pathLength") {
        if let Some((told, _)) = shape::number(&told).filter(|t| t.0 > 0.0) {
            let by = outline.length() / told;
            all.iter_mut().for_each(|d| *d *= by);
            offset = offset.map(|o| o * by);
        }
    }
    // The painter counts in small numbers, and is best near nothing and at a
    // size that is not too fine.
    let grow = if wide < 1.0 { 1.0 / wide } else { 1.0 };
    let Some(path) = path_of(&outline, p, grow) else {
        return false;
    };
    wide *= grow;
    let line = Line {
        stroke: stroke_of(vm, n, wide),
        dashes: all.iter().map(|d| (d * grow) as f32).collect(),
        offset: (offset.unwrap_or(0.0) * grow) as f32,
    };
    let here = Transform::identity();
    canvas::holds(&path, Some((&line, &here)), FillRule::Winding, [0.0; 2])
}

/// Whether a place is in what the clip path of an element leaves of it.
fn is_in_clip(vm: &mut Vm, n: NodeId, m: &M, at: P, deep: u32) -> bool {
    let Some(clip) = own(vm, n, "clip-path").filter(|c| c != "none") else {
        return true;
    };
    if !clip.starts_with("url(") {
        return back(m, at).is_some_and(|p| is_in_shape(vm, n, &clip, p));
    }
    let Some(by) = named_by(vm, n, &clip) else {
        return true;
    };
    let bounds = shape::bounds(vm, n);
    is_in_path(vm, by, m, at, bounds, deep)
}
/// The clip path that an element names.
pub fn named_by(vm: &mut Vm, n: NodeId, clip: &str) -> Option<NodeId> {
    let id = clip.split_once('#')?.1.split(['"', ')']).next()?;
    let dom = &page(vm).dom;
    let found = dom.by_id(dom.root(n), &id.into());
    found.filter(|&c| is(dom, c, "clipPath"))
}
/// What a shape that is told in words is measured by: the view, or what the
/// element is around with its lines or without them. A drawing has no more
/// boxes than those, so each other name stands for one of them.
pub fn cut_box(vm: &mut Vm, n: NodeId, clip: &str) -> Option<crate::rect::Rect> {
    let says = |w: &str| clip.split_ascii_whitespace().any(|x| x == w);
    if says("view-box") {
        let [width, height] = shape::view_around(vm, n);
        return Some(crate::rect::Rect::new(0.0, 0.0, width, height));
    }
    match ["fill-box", "content-box", "padding-box"]
        .into_iter()
        .any(says)
    {
        true => shape::bounds(vm, n),
        false => shape::lined(vm, n),
    }
}
/// The same for a shape that is told in words, as those of boxes are.
fn is_in_shape(vm: &mut Vm, n: NodeId, clip: &str, at: P) -> bool {
    let Some(r) = cut_box(vm, n, clip) else {
        return true;
    };
    let base = cascade::base(vm, (n, 0));
    let own = crate::boxes::along::Around {
        size: [r.width, r.height],
        ..Default::default()
    };
    // Lengths in a drawing are not enlarged with the page, its view is.
    let at = [at.0 - r.x, at.1 - r.y];
    crate::boxes::along::is_within(clip, 1.0, &base.env, &own, [0.0; 4], at)
}
/// Whether the clip path that a box names leaves the place that is touched.
pub fn is_in_clip_of_box(
    vm: &mut Vm,
    n: NodeId,
    clip: &str,
    spot: &crate::boxes::query::Spot,
) -> bool {
    let Some(by) = named_by(vm, n, clip) else {
        return true;
    };
    // What is in a clip path tells its lengths as if nothing were enlarged.
    let zoom = cascade::base(vm, (n, 0)).zoom;
    let [w, h] = spot.size.map(|x| x / zoom);
    let r = crate::rect::Rect::new(0.0, 0.0, w, h);
    let at = (spot.at.0 / zoom, spot.at.1 / zoom);
    is_in_path(vm, by, &crate::css::matrix::ONE, at, Some(r), 0)
}
/// Whether a place is in a clip path, for what has these bounds.
fn is_in_path(
    vm: &mut Vm,
    by: NodeId,
    m: &M,
    at: P,
    bounds: Option<crate::rect::Rect>,
    deep: u32,
) -> bool {
    let dom = &page(vm).dom;
    if deep > 8 {
        return false;
    }
    let mut m = *m;
    let of_box = dom.attr(by, &LocalName::from("clipPathUnits"));
    let of_box = of_box.is_some_and(|u| &*u.to_str() == "objectBoundingBox");
    // It is moved in the units of what it cuts, not in shares of the box.
    if let Some(own) = moved_by(vm, by) {
        m = times(&m, &own);
    }
    if of_box {
        let Some(r) = bounds else {
            return false;
        };
        let own = [r.width, 0.0, 0.0, r.height, r.x, r.y];
        m = times(&m, &crate::matrix::plane(own));
    }
    if !is_in_clip(vm, by, &m, at, deep + 1) {
        return false;
    }
    let kids: Vec<NodeId> = page(vm).dom.children(by).take(1000).collect();
    kids.into_iter().any(|k| {
        let mut m = m;
        let mut k = k;
        if own_is_hidden(vm, k) {
            return false;
        }
        if let Some(own) = moved_by(vm, k) {
            m = times(&m, &own);
        }
        if !is_in_clip(vm, k, &m, at, deep + 1) {
            return false;
        }
        if is(&page(vm).dom, k, "use") {
            let Some((what, by)) = used(vm, k) else {
                return false;
            };
            m = times(&m, &by);
            if let Some(own) = moved_by(vm, what) {
                m = times(&m, &own);
            }
            k = what;
        }
        let Some(p) = back(&m, at) else { return false };
        if is(&page(vm).dom, k, "text") {
            let laid = super::text::of(vm, k);
            return laid.signs.iter().any(|s| s.holds(p));
        }
        let odd = value(vm, k, "clip-rule") == "evenodd";
        shape::outline(vm, k).takes(p.0, p.1, odd)
    })
}
fn own_is_hidden(vm: &mut Vm, n: NodeId) -> bool {
    if !page(vm).dom.is_element(n) {
        return true;
    }
    own(vm, n, "display").as_deref() == Some("none") || value(vm, n, "visibility") != "visible"
}
