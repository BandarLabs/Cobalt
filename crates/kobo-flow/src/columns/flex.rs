//! A monolithic item may need the next column. The additional space
//! belongs to the whole flex line, including its stretched siblings.
use super::{FlexDirection, FlexWrap, Flow, Id};

impl Flow {
    pub(super) fn wrapped_rows(&self, id: Id) -> bool {
        let look = &self.node(id).look;
        look.display.is_flex()
            && look
                .tracks
                .as_ref()
                .is_some_and(|t| t.wrap == FlexWrap::Wrap && t.direction == FlexDirection::Row)
    }

    pub(super) fn expand_rows(&mut self, id: Id, kids: &[Id], height: f32) -> bool {
        let parent = self.node(id);
        let look = &parent.look;
        if !look.size[1].is_auto()
            || !look.tracks.as_ref().is_some_and(|t| {
                t.wrap == FlexWrap::Wrap
                    && matches!(t.direction, FlexDirection::Row | FlexDirection::RowReverse)
            })
            || !kids.iter().any(|&k| self.node(k).look.ignores_contents[1])
        {
            return false;
        }

        // With start alignment and stretch the margin boxes on one
        // flex line have a common top. Leave overlapping tracks alone.
        let mut items = Vec::with_capacity(kids.len());
        for &k in kids {
            let node = self.node(k);
            if node.look.is_out() {
                continue;
            }
            let p = &node.place;
            let y = p.at[1] - p.moved[1];
            let start = y - p.margin[0];
            let end = y + p.size[1] + p.margin[2];
            items.push((k, start, end, y));
        }
        items.sort_by(|a, b| a.1.total_cmp(&b.1));
        let groups = || items.chunk_by(|a, b| (a.1 - b.1).abs() < 0.01);
        let end = |row: &[(Id, f32, f32, f32)]| row.iter().map(|item| item.2).fold(0., f32::max);
        let mut previous = 0.;
        for row in groups() {
            if row[0].1 < previous - 0.01 {
                return false;
            }
            previous = end(row);
        }
        let mut extra = 0.;
        for row in groups() {
            let last = end(row);
            let mut added = 0.0_f32;
            for &(k, _, edge, y) in row {
                let n = self.node(k);
                if !n.look.ignores_contents[1] || n.place.size[1] > height {
                    continue;
                }
                let left = height - (y + extra).rem_euclid(height);
                if n.place.size[1] > left + 0.01 {
                    added = added.max(edge + left - last);
                }
            }
            if extra > 0. || added > 0. {
                for &(k, _, edge, _) in row {
                    let n = self.node_mut(k);
                    n.place.at[1] += extra;
                    if n.look.size[1].is_auto()
                        && !n.look.ignores_contents[1]
                        && (edge - last).abs() < 0.01
                    {
                        n.place.size[1] += added;
                    }
                    n.done = None;
                }
                extra += added;
            }
        }
        if extra > 0. {
            let n = self.node_mut(id);
            n.place.size[1] += extra;
            n.done = None;
        }
        extra > 0.
    }
}
