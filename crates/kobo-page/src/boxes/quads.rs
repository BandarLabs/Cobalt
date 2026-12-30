//! The boxes of an element corner by corner, each with the way from where it is
//! measured to what is seen, so that places can be told from one box in the
//! terms of another. A turned box keeps its four corners here, where
//! [`super::query`] tells the rectangle around them.

use super::query::Way;
use super::{Boxes, Doc};
use crate::page::Page;
use crate::rect::Rect;
use kobo_dom::NodeId;
use kobo_flow::Id;

/// Which edge of a box is meant. The numbers are the places in [`Piece::boxes`].
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Edge {
    Margin,
    Border,
    Padding,
    Content,
}
impl Edge {
    pub fn read(t: &str) -> Option<Edge> {
        Some(match t {
            "margin" => Edge::Margin,
            "border" => Edge::Border,
            "padding" => Edge::Padding,
            "content" => Edge::Content,
            _ => return None,
        })
    }
}
/// One box of an element, a line or a column of it, or a line of a text.
#[derive(Clone, Copy, Debug)]
pub struct Piece {
    way: Way,
    /// Left, top, width and height at each edge.
    boxes: [[f64; 4]; 4],
}
impl Piece {
    /// Something without edges of its own.
    fn plain(way: Way, r: [f64; 4]) -> Piece {
        Piece { way, boxes: [r; 4] }
    }
    /// A rectangle of a flat space, such as that of a drawing.
    pub fn of_plane(m: [f64; 6], r: Rect) -> Piece {
        Piece::plain(Way::plane(m), [r.x, r.y, r.width, r.height])
    }
    /// What is in view of a document.
    pub fn of_view(width: f64, height: f64) -> Piece {
        Piece::plain(Way::HERE, [0.0, 0.0, width, height])
    }
    /// One with these margins, borders and paddings around its border box.
    fn edged(way: Way, r: [f64; 4], [margin, border, padding]: [[f64; 4]; 3]) -> Piece {
        let within = |[x, y, w, h]: [f64; 4], [top, right, bottom, left]: [f64; 4]| {
            let (w, h) = (w - left - right, h - top - bottom);
            [x + left, y + top, w.max(0.0), h.max(0.0)]
        };
        let inner = within(r, border);
        let boxes = [
            within(r, margin.map(|m| -m)),
            r,
            inner,
            within(inner, padding),
        ];
        Piece { way, boxes }
    }
    /// The corners at an edge where it is measured, clockwise from the top left.
    pub fn corners(&self, at: Edge) -> [(f64, f64); 4] {
        let [x, y, w, h] = self.boxes[at as usize];
        [(x, y), (x + w, y), (x + w, y + h), (x, y + h)]
    }
    /// Where the first of them is, from which places in this box are told.
    pub fn corner(&self, at: Edge) -> (f64, f64) {
        let [x, y, ..] = self.boxes[at as usize];
        (x, y)
    }
    pub fn way(&self) -> Way {
        self.way
    }
    /// Whether two pieces are measured from the same place.
    pub fn shares_space(&self, other: &Piece) -> bool {
        self.way == other.way
    }
    /// Where a point of its space is in what is seen.
    pub fn seen(&self, (x, y): (f64, f64)) -> (f64, f64) {
        let [x, y, by] = self.way.put(x, y);
        (x / by, y / by)
    }
    /// Where something that is seen is in its space. A box that has been made
    /// as flat as a line has no such place.
    pub fn found(&self, at: (f64, f64)) -> (f64, f64) {
        self.way.undo(at).unwrap_or((f64::NAN, f64::NAN))
    }
}

impl Boxes {
    /// All the boxes of an element or a text, `None` for one that has none.
    pub fn pieces(&self, p: &Page, n: NodeId) -> Option<Vec<Piece>> {
        let (d, id) = self.find(p, n)?;
        if p.dom.is_text(n) {
            let (way, all) = self.text_parts(p, n, 0, p.dom.length(n))?;
            return Some(all.into_iter().map(|r| Piece::plain(way, r)).collect());
        }
        let doc = p.dom.node(n).doc;
        if d.flow.is_in_lines(id) {
            return Some(self.on_lines(p, d, doc, id));
        }
        let edges = Boxes::edges_of(d, id);
        let Some(all) = self.split(p, d, doc, id) else {
            let [w, h] = d.flow.place(id).size.map(f64::from);
            let way = self.way(p, d, doc, id, false);
            return Some(vec![Piece::edged(way, [0.0, 0.0, w, h], edges)]);
        };
        // Only the first has the edges where the box begins, and only the last
        // those where it ends.
        let look = d.flow.look(id);
        let [first, last] = match (look.mode.vertical, look.mode.from_right) {
            (false, _) => [0, 2],
            (true, true) => [1, 3],
            (true, false) => [3, 1],
        };
        Some(ends_cut(all, edges, first, last, look.clones))
    }
    /// The pieces of a box that runs along lines.
    fn on_lines(&self, p: &Page, d: &Doc, doc: NodeId, id: Id) -> Vec<Piece> {
        let (from, within, all) = self.parts_seen(p, d, doc, id);
        let way = self.way(p, d, doc, from, within);
        let edges = d.flow.line_edges(id).map(|e| e.map(f64::from));
        let look = d.flow.look(id);
        let [first, last] = match (look.mode.vertical, look.mode.reversed) {
            (false, false) => [3, 1],
            (false, true) => [1, 3],
            (true, false) => [0, 2],
            (true, true) => [2, 0],
        };
        let all = all.into_iter().map(|r| (way, r)).collect();
        ends_cut(all, edges, first, last, look.clones)
    }
    /// The way from the first corner of what is within the padding of a frame to
    /// what is seen, and how large that is.
    pub fn content_way(&self, p: &Page, n: NodeId) -> Option<(Way, [f64; 2])> {
        let piece = *self.pieces(p, n)?.first()?;
        let [x, y, w, h] = piece.boxes[Edge::Content as usize];
        Some((Way::HERE.then_by(x, y).then_way(piece.way), [w, h]))
    }
    /// Margin, border and padding of a box with a place of its own.
    fn edges_of(d: &Doc, id: Id) -> [[f64; 4]; 3] {
        let place = d.flow.place(id);
        let ([left, top, w, h], [wide, high]) = Boxes::inner(d, id);
        let border = [top, wide - left - w, high - top - h, left];
        [
            place.margin.map(f64::from),
            border,
            place.padding.map(f64::from),
        ]
    }
}
/// The pieces of one box: those between the first and the last are open at both
/// ends, unless the page has all of them closed.
fn ends_cut(
    all: Vec<(Way, [f64; 4])>,
    edges: [[f64; 4]; 3],
    first: usize,
    last: usize,
    are_closed: bool,
) -> Vec<Piece> {
    let many = all.len();
    let piece = |(i, (way, r)): (usize, (Way, [f64; 4]))| {
        let mut own = edges;
        for e in own.iter_mut().filter(|_| !are_closed) {
            if i > 0 {
                e[first] = 0.0;
            }
            if i + 1 < many {
                e[last] = 0.0;
            }
        }
        Piece::edged(way, r, own)
    };
    all.into_iter().enumerate().map(piece).collect()
}
