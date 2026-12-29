//! Block edges repeated on each column fragment. Keep the unsliced
//! coordinates for layout and subtract decorations from the available room.
use super::{Display, Flow, Id, Part, Run};

#[derive(Default)]
pub(super) struct Edges(Vec<Edge>);
struct Edge {
    id: Id,
    start: f32,
    end: f32,
    edges: [f32; 3],
    // Header end, table grid end (without bottom captions), and size.
    header: Option<[f32; 3]>,
}

impl Flow {
    pub(super) fn repeated_edges(&self, run: &Run, parts: &[Part], height: f32) -> Edges {
        let mut out = Edges::default();
        let block = run.mode.block();
        for part in parts.iter().take_while(|p| p.up.is_none()) {
            let n = self.node(part.id);
            let table = n.look.display == Display::Table;
            if !part.divided || !(table || n.look.display.is_flex()) {
                continue;
            }
            let p = &n.place;
            let mut edges = [0.0; 3];
            if n.look.clones {
                let border = run.mode.sides(p.border);
                let padding = run.mode.sides(p.padding);
                edges = [
                    border.before + padding.before,
                    border.after + padding.after,
                    0.,
                ];
            }
            // A small unbreakable table header holds room at the start of
            // each continuation, including for a row taller than that room.
            let mut header = None;
            if table {
                if let Some(group) = n.kids.iter().map(|&k| self.node(k)).find(|child| {
                    child.look.display == Display::HeadGroup
                        && child.look.unbroken
                        && child.place.holder == part.id
                }) {
                    let size = group.place.size[block];
                    if size > 0.0 && size <= height * 0.25 {
                        edges[0] += size;
                        // Captions are outside the table grid. Do not reserve
                        // a repeated header in a top or bottom caption.
                        let first = p.at[1] + group.place.at[block] + size;
                        let end = n
                            .kids
                            .iter()
                            .map(|&k| self.node(k))
                            .filter(|c| {
                                c.look.display == Display::Caption
                                    && c.look.caption_below
                                    && c.place.holder == part.id
                            })
                            .map(|c| p.at[1] + c.place.at[block])
                            .fold(p.at[1] + p.size[block], f32::min);
                        header = Some([first, end, size]);
                    }
                }
            }
            let total = edges[0] + edges[1];
            if total > 0.0 && total < height {
                // A monolithic last flex item may be pushed to a fresh
                // column and still overflow. The final border encloses it,
                // including any portion that did not fit in that column.
                if n.look.display.is_flex() && n.look.size[block].is_auto() {
                    let axes = super::Axes::in_box(run.mode, p.size);
                    for &k in n.kids.iter() {
                        let item = self.node(k);
                        if item.look.is_out()
                            || !item.look.ignores_contents[block]
                            || item.place.holder != part.id
                        {
                            continue;
                        }
                        let q = &item.place;
                        let size = q.size[block];
                        let end = axes.in_flow(q.at, q.moved, size) + size + edges[1];
                        if size + total > height && (end - p.size[block]).abs() < 0.01 {
                            edges[2] = edges[2].max(size + total);
                        }
                    }
                }
                out.0.push(Edge {
                    id: part.id,
                    start: p.at[1],
                    end: p.at[1] + p.size[block],
                    edges,
                    header,
                });
            }
        }
        out.0.sort_by(|a, b| a.start.total_cmp(&b.start));
        out
    }
}

impl Edges {
    fn inside(&self, at: f32) -> Option<&Edge> {
        let i = self.0.partition_point(|e| e.start + 0.01 < at);
        self.0.get(i.checked_sub(1)?).filter(|e| at < e.end - 0.01)
    }
    pub(super) fn before(&self, at: f32) -> f32 {
        self.inside(at).map_or(0., |e| match e.header {
            Some([first, end, size]) if at < first - 0.01 || at >= end - 0.01 => e.edges[0] - size,
            _ => e.edges[0],
        })
    }
    pub(super) fn stop(&self, from: f32, height: f32) -> f32 {
        if let Some(edge) = self.inside(from) {
            if edge.edges[2] > 0. && from >= edge.end - edge.edges[2] + edge.edges[0] - 0.01 {
                return edge.end;
            }
        }
        let stop = from + height - self.before(from);
        self.inside(stop)
            .map_or(stop, |e| (stop - e.edges[1]).max(e.start))
    }
    pub(super) fn follows_header(&self, at: f32) -> bool {
        self.inside(at)
            .and_then(|e| e.header)
            .is_some_and(|[first, ..]| (at - first).abs() < 0.01)
    }
    pub(super) fn for_box(&self, id: Id, at: f32) -> [f32; 3] {
        let i = self.0.partition_point(|e| e.start < at - 0.01);
        self.0
            .get(i)
            .filter(|e| e.id == id)
            .map_or([0.; 3], |e| e.edges)
    }
}
