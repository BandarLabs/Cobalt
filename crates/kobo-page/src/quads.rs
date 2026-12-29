//! `getBoxQuads()` and the methods that tell a place in one element in the
//! terms of another, across turned boxes, drawings and frames.

use crate::boxes::quads::{Edge, Piece};
use crate::conv;
use crate::error::dom_error;
use crate::geometry::{ask, zoom_of};
use crate::idl::{need, op, Method};
use crate::layout::{self, What};
use crate::matrix;
use crate::page::{page, Page};
use crate::rect;
use kobo_dom::{ns, NodeId};
use kobo_js::{Call, Res, Value, Vm};

/// For elements, texts and documents.
pub const METHODS: &[Method] = &[
    op("getBoxQuads", 0, box_quads),
    op("convertQuadFromNode", 2, convert).with(0),
    op("convertRectFromNode", 2, convert).with(1),
    op("convertPointFromNode", 2, convert).with(2),
];

type P = (f64, f64);

/// Where a node is on its page.
struct Placed {
    doc: NodeId,
    /// Of a node that has a box, at least one.
    pieces: Vec<Piece>,
    /// How many times as large as it says itself it is drawn. Places in it are
    /// told without that.
    by: f64,
}
impl Placed {
    /// From where places in it are told: the corner of its first box.
    fn corner(&self, at: Edge) -> P {
        self.pieces[0].corner(at)
    }
}

/// A node that has boxes: an element, a text or a document.
fn geometry_node(vm: &mut Vm, v: Value) -> Res<NodeId> {
    let n = conv::as_node(vm, v);
    let dom = &page(vm).dom;
    let has_boxes =
        |n: &NodeId| dom.is_element(*n) || dom.is_text(*n) || dom.document(*n).is_some();
    match n.filter(has_boxes) {
        Some(n) => Ok(n),
        None => Err(vm.type_error("The argument is no element, text or document.")),
    }
}
fn edge(vm: &mut Vm, options: Value, name: &str) -> Res<Edge> {
    let Some(v) = conv::member(vm, options, name)? else {
        return Ok(Edge::Border);
    };
    let word = vm.to_text(v)?;
    match Edge::read(&word) {
        Some(e) => Ok(e),
        None => Err(vm.type_error("There is no such box.")),
    }
}
/// Has everything laid out that the answer hangs on.
fn lay_out(vm: &mut Vm, all: [NodeId; 2]) -> Res<()> {
    layout::wait_for(vm, What::Boxes)?;
    let mut again = false;
    for n in all {
        again |= crate::boxes::unseen::ask(vm, n);
    }
    if again {
        layout::wait_for(vm, What::Boxes)?;
    }
    layout::refresh_for_script(vm);
    Ok(())
}
/// Where a node is, `None` for one that has no box.
fn place(vm: &mut Vm, n: NodeId) -> Option<Placed> {
    let p = page(vm);
    let doc = p.dom.node(n).doc;
    if p.dom.document(n).is_some() {
        let view = match crate::boxes::view_of(p, n) {
            Some(view) => view,
            None if n == p.main_doc() => {
                let view = layout::viewport(p);
                [view.width, view.height]
            }
            None => return None,
        };
        return Some(Placed {
            doc: n,
            pieces: vec![Piece::of_view(view[0], view[1])],
            by: 1.0,
        });
    }
    let is_text = p.dom.is_text(n);
    let of = match is_text {
        true => crate::focus::flat_parent(p, n).filter(|&u| p.dom.is_element(u)),
        false => Some(n),
    };
    let found = ask(vm, |b, p| b.pieces(p, n)).flatten();
    if let Some(pieces) = found.filter(|all| !all.is_empty()) {
        let by = of.map_or(1.0, |n| zoom_of(vm, n));
        return Some(Placed { doc, pieces, by });
    }
    if is_text {
        return None;
    }
    let (m, r) = crate::svg::place_in_view(vm, n)?;
    let plane = [m[0], m[1], m[4], m[5], m[12], m[13]];
    Some(Placed {
        doc,
        pieces: vec![Piece::of_plane(plane, r)],
        by: 1.0,
    })
}
/// The frames that lead from a document to one around it, the innermost first.
fn frames_to(p: &Page, from: NodeId, to: NodeId) -> Vec<NodeId> {
    let mut out = Vec::new();
    let mut at = from;
    while at != to {
        let Some(f) = crate::frame::around(p, at) else {
            break;
        };
        out.push(f);
        at = p.dom.node(f).doc;
    }
    out
}
/// How to get from what is seen of one document to what is seen of another.
#[derive(Default)]
struct Route {
    /// The contents of the frames that are left, one after another.
    out: Vec<Piece>,
    /// Those that are gone into, the innermost first.
    into: Vec<Piece>,
}
impl Route {
    fn take(&self, at: P) -> P {
        let at = self.out.iter().fold(at, |at, f| f.seen(at));
        self.into.iter().rev().fold(at, |at, f| f.found(at))
    }
}
/// Finds the way from one document to another. Pages of others on the way would
/// tell by it how they are made, so there is none through them.
fn route(vm: &mut Vm, from: NodeId, to: NodeId) -> Res<Route> {
    if from == to {
        return Ok(Route::default());
    }
    let p = page(vm);
    let (all, others) = (
        crate::frame::docs_around(p, from),
        crate::frame::docs_around(p, to),
    );
    let Some(&shared) = all.iter().find(|d| others.contains(d)) else {
        let why = "The two are not on the same page.";
        return Err(dom_error(vm, "NotFoundError", why));
    };
    let up_to = |all: Vec<NodeId>| all.into_iter().take_while(move |&d| d != shared);
    let on_way: Vec<NodeId> = up_to(all).chain(up_to(others)).collect();
    let own = crate::frame::origin_of_doc(p, shared);
    let is_open = |d: &NodeId| {
        let origin = crate::frame::origin_of_doc(p, *d);
        own.zip(origin).is_some_and(|(a, b)| a.may_look(b))
    };
    if !on_way.iter().all(is_open) {
        let why = "There is a page of another site between the two.";
        return Err(dom_error(vm, "SecurityError", why));
    }
    let (out, into) = (frames_to(p, from, shared), frames_to(p, to, shared));
    let mut contents = |all: Vec<NodeId>| -> Option<Vec<Piece>> {
        let all = all.into_iter().map(|f| {
            let (m, [w, h]) = ask(vm, |b, p| b.content_seen(p, f)).flatten()?;
            Some(Piece::of_plane(m, rect::Rect::new(0.0, 0.0, w, h)))
        });
        all.collect()
    };
    match (contents(out), contents(into)) {
        (Some(out), Some(into)) => Ok(Route { out, into }),
        _ => Err(no_box(vm)),
    }
}
fn no_box(vm: &mut Vm) -> kobo_js::Throw {
    dom_error(vm, "NotFoundError", "The element has no box.")
}
/// Tells a point of a piece in the terms of another node.
fn told(at: P, of: &Piece, way: &Route, to: &Placed, corner: Edge) -> P {
    let target = &to.pieces[0];
    let is_near = way.out.is_empty() && way.into.is_empty();
    // Nothing is lost between two that are moved in the same way, even if that
    // leaves nothing of them.
    let (x, y) = match is_near && of.shares_space(target) {
        true => at,
        false => target.found(way.take(of.seen(at))),
    };
    let (left, top) = to.corner(corner);
    ((x - left) / to.by, (y - top) / to.by)
}

fn box_quads(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = geometry_node(vm, c.this)?;
    let options = c.arg(vm, 0);
    let at = edge(vm, options, "box")?;
    let to = match conv::member(vm, options, "relativeTo")? {
        Some(v) => geometry_node(vm, v)?,
        None => page(vm).dom.node(n).doc,
    };
    lay_out(vm, [n, to])?;
    let docs = [n, to].map(|n| page(vm).dom.node(n).doc);
    let own = place(vm, n);
    if own.is_none() && docs[0] == docs[1] {
        return Ok(vm.new_array(Vec::new()).into());
    }
    let way = route(vm, docs[0], docs[1])?;
    let Some(own) = own else {
        return Ok(vm.new_array(Vec::new()).into());
    };
    let Some(to) = place(vm, to) else {
        return Err(no_box(vm));
    };
    let mut all = Vec::with_capacity(own.pieces.len());
    for piece in &own.pieces {
        let corners = piece.corners(at);
        let corners = corners.map(|p| told(p, piece, &way, &to, Edge::Border));
        all.push(matrix::quad_of(vm, corners));
    }
    Ok(vm.new_array(all).into())
}
/// Tells a quad, a rectangle or a point of another node in the terms of this
/// one.
fn convert(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = geometry_node(vm, c.this)?;
    need(vm, c, 2)?;
    let what = c.arg(vm, 0);
    let given: Vec<P> = match c.data {
        0 => {
            let all = matrix::quad_from_dict(vm, what)?;
            all.map(|p| (p[0], p[1])).to_vec()
        }
        1 => {
            let Some((_, r)) = rect::numbers(vm, what) else {
                return Err(vm.type_error("The argument is no rectangle."));
            };
            let r = |i: usize| r.get(i).copied().unwrap_or(0.0);
            let (right, bottom) = (r(0) + r(2), r(1) + r(3));
            vec![(r(0), r(1)), (right, r(1)), (right, bottom), (r(0), bottom)]
        }
        _ => {
            let p = matrix::point_from_dict(vm, what)?;
            vec![(p[0], p[1])]
        }
    };
    let from = c.arg(vm, 1);
    let from = geometry_node(vm, from)?;
    let options = c.arg(vm, 2);
    let (from_box, to_box) = (edge(vm, options, "fromBox")?, edge(vm, options, "toBox")?);
    lay_out(vm, [n, from])?;
    let docs = [from, n].map(|n| page(vm).dom.node(n).doc);
    let way = route(vm, docs[0], docs[1])?;
    let (Some(from), Some(to)) = (place(vm, from), place(vm, n)) else {
        return Err(no_box(vm));
    };
    let (left, top) = from.corner(from_box);
    let all = given.into_iter().map(|(x, y)| {
        let at = (x * from.by + left, y * from.by + top);
        told(at, &from.pieces[0], &way, &to, to_box)
    });
    let all: Vec<P> = all.collect();
    Ok(match *all.as_slice() {
        [a, b, c, d] => matrix::quad_of(vm, [a, b, c, d]),
        [(x, y), ..] => matrix::point(vm, [x, y, 0.0, 1.0]),
        [] => Value::UNDEFINED,
    })
}

#[cfg(test)]
mod tests {
    use crate::live::{LivePage, Options};
    use std::rc::Rc;

    fn page_of(html: &str) -> LivePage {
        let options = Options {
            fonts: Some(Rc::new(kobo_flow::Average)),
            ..Options::default()
        };
        let net = Box::new(crate::net::Offline::new());
        let mut p = LivePage::new("https://example.com/", options, net);
        p.read(html);
        p.end();
        p
    }
    const TELL: &str = "const tell = q => ['p1', 'p2', 'p3', 'p4']
        .map(k => Math.round(q[k].x) + ' ' + Math.round(q[k].y)).join();";

    #[test]
    fn a_turned_box_keeps_its_four_corners() {
        let mut p = page_of(
            "<!doctype html><style>body { margin: 0 }</style>
            <div id=a style='position:absolute;left:100px;top:50px;width:40px;height:20px;
            transform-origin:0 0;transform:rotate(90deg)'></div>",
        );
        p.eval(TELL);
        let asked = p.eval("tell(a.getBoxQuads()[0])");
        assert_eq!(asked.as_deref(), Ok("100 50,100 90,80 90,80 50"));
        let own = p.eval("tell(a.getBoxQuads({ relativeTo: a })[0])");
        assert_eq!(own.as_deref(), Ok("0 0,40 0,40 20,0 20"));
        let back = p.eval("tell(document.convertRectFromNode(new DOMRect(0, 0, 40, 20), a))");
        assert_eq!(back.as_deref(), Ok("100 50,100 90,80 90,80 50"));
    }
    #[test]
    fn each_edge_of_a_box_can_be_asked_for() {
        let mut p = page_of(
            "<!doctype html><style>body { margin: 0 }</style>
            <div id=a style='position:absolute;left:10px;top:10px;width:50px;height:30px;
            margin:4px;border:3px solid;padding:2px'></div>",
        );
        p.eval(TELL);
        let ask = "['margin', 'border', 'padding', 'content']
            .map(box => a.getBoxQuads({ box })[0].getBounds())
            .map(r => [r.x, r.y, r.width, r.height].join(' ')).join()";
        let told = "10 10 68 48,14 14 60 40,17 17 54 34,19 19 50 30";
        assert_eq!(p.eval(ask).as_deref(), Ok(told));
    }
    #[test]
    fn what_has_no_box_has_no_corners_and_no_places_in_it() {
        let mut p = page_of("<!doctype html><p id=a hidden>x<p id=b>y");
        assert_eq!(p.eval("a.getBoxQuads().length").as_deref(), Ok("0"));
        let ask = "let name;
            try { b.convertPointFromNode({ x: 1 }, a) } catch (e) { name = e.name }
            name";
        assert_eq!(p.eval(ask).as_deref(), Ok("NotFoundError"));
    }
    #[test]
    fn places_in_an_enlarged_element_are_told_as_its_own_style_would() {
        let mut p = page_of(
            "<!doctype html><style>body { margin: 0 }</style>
            <div id=a style='zoom:2;width:50px;height:10px'></div>",
        );
        let ask = "const q = document.convertPointFromNode({ x: 5, y: 5 }, a);
            const r = a.convertPointFromNode({ x: 10, y: 10 }, document);
            [q.x, q.y, r.x, r.y].join()";
        assert_eq!(p.eval(ask).as_deref(), Ok("10,10,5,5"));
    }
}
