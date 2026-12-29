//! Drawings with parts of the page in them.
//!
//! What stands in a `foreignObject` has boxes and is painted like any others,
//! moved to where the drawing has it. Shapes that come after it lie over it,
//! so the drawing is painted in pieces with those boxes between them.

use super::boxes::Frame;
use super::drawing::{self, Share};
use super::order::Work;
use super::skin::{self, get, Effects, Moves, Skin, P};
use super::{read, Painter};
use crate::page::page;
use kobo_dom::NodeId;
use kobo_flow::{Id, PAGE};
use kobo_paint::scene::{Item, Rect, Shape};
use std::rc::Rc;

/// A chart has a hundred labels, each after the shape it is on, and to paint as
/// many drawings of its size would take a reader seconds. Such a one is
/// painted at once, with all of its boxes over it.
const MOST: usize = 8;

impl Painter<'_, '_> {
    /// The boxes that stand in a drawing, in their order.
    fn standing(&self, id: Id) -> Vec<(Id, NodeId)> {
        let kids = self.d.kids(id).iter().copied();
        kids.filter(|&k| self.d.is_foreign(k))
            .filter_map(|k| Some((k, self.element(k)?)))
            .collect()
    }
    /// Paints a drawing with all that stands in it.
    pub(super) fn drawing(&mut self, id: Id, n: NodeId, room: Shape) {
        let all = match page(self.vm).dom.foreign {
            true => self.standing(id),
            false => Vec::new(),
        };
        if all.is_empty() {
            return self.draw_shapes(n, room, &mut Share::default());
        }
        let boxed: Vec<NodeId> = all.iter().map(|b| b.1).collect();
        let dom = &page(self.vm).dom;
        let has_shapes = drawing::pieces(dom, n, &boxed);
        let many = has_shapes.iter().filter(|has| **has).count();
        let mut next = Vec::with_capacity(all.len() + MOST);
        if !(2..=MOST).contains(&many) {
            let mut share = Share::new(dom, n, boxed, None);
            // All of the shapes there are may come after the first box.
            match has_shapes.iter().position(|has| *has).filter(|_| many == 1) {
                Some(i) if i > 0 => next.push((i, Work::Piece(id, None))),
                _ => self.draw_shapes(n, room, &mut share),
            }
        } else {
            let pieces = has_shapes.iter().enumerate().filter(|p| *p.1);
            next.extend(pieces.map(|(i, _)| (i, Work::Piece(id, Some(i)))));
        }
        // The shapes of a piece come before the box with the same number.
        let boxes = all.iter().enumerate();
        next.extend(boxes.map(|(i, b)| (i, Work::Context(b.0, true))));
        next.sort_by_key(|(i, w)| (*i, matches!(w, Work::Context(..))));
        self.work.extend(next.into_iter().rev().map(|w| w.1));
    }
    /// Paints the shapes between two of those boxes, or all there are.
    pub(super) fn drawing_piece(&mut self, id: Id, part: Option<usize>) {
        let Some(n) = self.element(id) else { return };
        let skin = self.skin(id);
        let f: Frame = self.frame(id);
        let room = f.shape(&skin, skin::Area::Content);
        let boxed = self.standing(id).into_iter().map(|b| b.1).collect();
        let mut share = Share::new(&page(self.vm).dom, n, boxed, part);
        self.draw_shapes(n, room, &mut share);
    }
    fn draw_shapes(&mut self, n: NodeId, mut room: Shape, share: &mut Share) {
        let size = room.rect.size;
        let mut svg = drawing::write(self.vm, n, size, share);
        if svg.is_empty() {
            return;
        }
        let over = drawing::beyond(self.vm, n, size);
        if over != [0.0; 4] {
            svg = drawing::widened(&svg, size, over);
            let [t, r, b, l] = over;
            room = Shape {
                rect: Rect {
                    at: [room.rect.at[0] - l, room.rect.at[1] - t],
                    size: [size[0] + l + r, size[1] + t + b],
                },
                ..Shape::default()
            };
        }
        let svg = self.keep_text(svg);
        self.keep_whole(room.rect);
        self.push(Item::Drawing {
            svg,
            to: room.rect,
            shown: room,
        });
    }
    /// The skin of a box that stands in a drawing. The layout knows where that
    /// has it, whatever its own styles say, and it is as faint as the parts of
    /// the drawing around it.
    pub(super) fn skin_in_drawing(&mut self, id: Id, mut skin: Skin) -> Skin {
        let none: Rc<str> = "none".into();
        let moves = Moves {
            origin: [read::NONE; 2],
            deep: 0.0,
            by_content: false,
            translate: None,
            rotate: none.clone(),
            scale: none.clone(),
            transform: none,
            is_along: true,
        };
        let mut e = skin.effects.take().unwrap_or(Effects {
            opacity: 1.0,
            transform: None,
            filter: None,
            tint: None,
            blur: 0.0,
            glass: None,
            shadow: None,
            cut: None,
            blend: Default::default(),
            turned: None,
        });
        e.transform = Some(Rc::new(moves));
        let whole = match self.d.parent(id) {
            PAGE => None,
            up => self.element(up),
        };
        let mut at = self.element(id);
        while let Some(up) = at.and_then(|n| page(self.vm).dom.parent(n)) {
            if Some(up) == whole || !page(self.vm).dom.is_element(up) {
                break;
            }
            let own = get(self.vm, (up, 0), P::Opacity).parse::<f32>();
            e.opacity *= own.unwrap_or(1.0).clamp(0.0, 1.0);
            at = Some(up);
        }
        skin.effects = Some(e);
        skin.z = None;
        skin
    }
}
