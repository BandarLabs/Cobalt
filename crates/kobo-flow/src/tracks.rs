//! What flexible boxes and grids have in common: their items, and where a box
//! placed by hand would be among them.

use crate::style::{AlignContent, AlignItems, Display, FlexDirection, Len, Tracks};
use crate::{Ask, Flow, Id, Kind, Room};
use std::rc::Rc;

pub(crate) fn is_share(l: Len) -> bool {
    matches!(l, Len::Part(_) | Len::Math(_))
}

impl Flow {
    /// The items of a flexible box or a grid, in the order they stand in, with
    /// bare text in blocks made for it.
    pub(crate) fn track_items(&mut self, id: Id) -> Rc<[Id]> {
        if self.node(id).look.skips_contents {
            return Rc::default();
        }
        if let Some(b) = &self.node(id).boxes {
            return b.clone();
        }
        let kids = self.node(id).kids.clone();
        let look = self.node(id).look.clone();
        let title = self.title_of(id);
        let mut out = Vec::new();
        let mut text: Vec<Id> = Vec::new();
        let done = |flow: &mut Flow, text: &mut Vec<Id>, out: &mut Vec<Id>| {
            if text.iter().any(|&k| !flow.is_blank(k)) {
                out.push(flow.wrap(id, look.anonymous_block(), text));
            }
            text.clear();
        };
        for &k in kids.iter() {
            let n = self.node(k);
            if n.look.is_out() || Some(k) == title {
                continue;
            }
            if matches!(n.kind, Kind::Text(_) | Kind::Break | Kind::MayBreak) {
                text.push(k);
                continue;
            }
            done(self, &mut text, &mut out);
            if n_is_plain(self, k) {
                // Items are blocks, whatever they would be elsewhere.
                out.push(self.wrap(id, look.anonymous_block(), &[k]));
                continue;
            }
            out.push(k);
        }
        done(self, &mut text, &mut out);
        let order = |flow: &Flow, k: Id| flow.node(k).look.tracks.as_ref().map_or(0, |t| t.order);
        out.sort_by_key(|&k| order(self, k));
        let out: Rc<[Id]> = out.into();
        self.node_mut(id).boxes = Some(out.clone());
        out
    }
    /// Where a box placed by hand would be if it were the only item.
    pub(crate) fn still_in_tracks(
        &mut self,
        id: Id,
        kid: Id,
        size: [f32; 2],
        inner: [f32; 4],
    ) -> [f32; 2] {
        let look = self.node(id).look.clone();
        let none = Rc::<Tracks>::default();
        let t = look.tracks.as_ref().unwrap_or(&none);
        let own = self.node(kid).look.stands_at();
        let is_column = look.display.is_flex()
            && matches!(
                t.direction,
                FlexDirection::Column | FlexDirection::ColumnReverse
            );
        let across = own[1].or(t.align_items);
        let content = |c: Option<AlignContent>| match c {
            Some(AlignContent::Center | AlignContent::SpaceAround) => 0.5,
            Some(AlignContent::End | AlignContent::FlexEnd) => 1.0,
            _ => 0.0,
        };
        let items = |c: Option<AlignItems>| match c {
            Some(AlignItems::Center) => 0.5,
            Some(AlignItems::End | AlignItems::FlexEnd) => 1.0,
            _ => 0.0,
        };
        let along = match look.display.is_grid() {
            true => items(own[0].or(t.justify_items)),
            false => content(t.justify_content),
        };
        let mut parts = [along, items(across)];
        if is_column {
            parts.swap(0, 1);
        }
        let mut at = [inner[3], inner[0]];
        if parts != [0.0; 2] {
            let room = [size[0] - inner[1] - inner[3], size[1] - inner[0] - inner[2]];
            let e = self.edges(kid, Some(room[0]));
            let got = self.size_of(
                kid,
                Ask {
                    known: [None; 2],
                    room: [Room::Is(room[0].max(0.0)), Room::Most],
                    whole: room.map(Some),
                    own: true,
                    lift: 0.0,
                    loose: false,
                },
            );
            for i in 0..2 {
                at[i] += (room[i] - got.size[i] - e.margin_along(i)) * parts[i];
            }
        }
        at
    }
}
/// A box that would run along lines anywhere else.
fn n_is_plain(flow: &Flow, id: Id) -> bool {
    let n = flow.node(id);
    matches!(n.kind, Kind::Box) && n.look.display == Display::Inline
}
