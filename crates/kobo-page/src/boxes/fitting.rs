//! Lays out what is in the frames that are as large as that, to measure it.

use super::{cascade, mark, page, view_of, Now, Views, Work};
use crate::frame::sizing;
use kobo_dom::NodeId;

/// A frame of this kind can be in another, and each has its own turn. What is
/// left after so many is measured with the next layout.
const ROUNDS: usize = 8;

impl Work<'_> {
    pub(super) fn fit_frames(&mut self, now: Now) {
        for _ in 0..ROUNDS {
            let mut is_other = false;
            for f in sizing::due(page(self.vm)) {
                if self.cut {
                    return;
                }
                is_other |= self.measure(f);
            }
            if !is_other || self.cut {
                return;
            }
            self.all = false;
            self.catch_up(now);
            self.lay_out();
            self.place_containers();
        }
    }
    /// Whether something has to be laid out anew by what was found.
    fn measure(&mut self, f: NodeId) -> bool {
        // One that does not go by its contents may do so later, and is measured
        // then.
        let fits = self.b.dress(f).and_then(|d| d.fits_frame);
        let Some(doc) = crate::frame::document_of(page(self.vm), f).filter(|_| fits.is_some())
        else {
            return false;
        };
        let Some(real) = self.b.content_size(page(self.vm), f) else {
            return false;
        };
        if !self.b.docs.contains_key(&doc) {
            return false;
        }
        if sizing::begin_anew(page(self.vm), f) {
            self.b.mark(f, mark::SIZE);
            return true;
        }
        let axis = fits.map_or(1, |fit| self.b.axis_of(f, fit));
        let zoom = cascade::zoom(self.vm, (f, 0));
        let first = sizing::window(page(self.vm), f, real.map(|x| x / zoom));
        // The other side is as long as it is by now.
        let mut view = real;
        view[axis] = first[axis];
        let is_other = view != real;
        if is_other {
            self.lay_out_in(doc, view);
            if self.cut {
                return false;
            }
        }
        let Some(size) = self.b.contents(doc) else {
            return false;
        };
        let is_news = sizing::measured(page(self.vm), f, size);
        if is_news {
            self.b.mark(f, mark::SIZE);
        }
        is_other || is_news
    }
    /// Lays a page out as if its window had another size. Its scripts do not
    /// hear of that, and the next layout sets it right.
    fn lay_out_in(&mut self, doc: NodeId, view: [f64; 2]) {
        let p = page(self.vm);
        let old = view_of(p, doc);
        let views = p.part::<Views>();
        views.of.insert(doc, view);
        views.borrowed.insert(doc);
        cascade::forget_in(p, doc);
        if let Some(d) = self.b.docs.get_mut(&doc) {
            d.wardrobe.forget();
        }
        self.document(doc, true);
        self.count(doc);
        if !self.cut {
            self.initials(doc);
            if let Some(d) = self.b.docs.get_mut(&doc) {
                d.flow.set_view(view.map(|x| x as f32));
            }
            self.lay_out_one(doc);
        }
        if let Some(old) = old {
            page(self.vm).part::<Views>().of.insert(doc, old);
        }
    }
}
impl super::Boxes {
    fn axis_of(&self, f: NodeId, fit: sizing::Fit) -> usize {
        let is_vertical = self.dress(f).is_some_and(|d| d.look.mode.vertical);
        fit.axis(is_vertical)
    }
    /// How large what is in a document is, from the side on where it begins.
    fn contents(&self, doc: NodeId) -> Option<[f64; 2]> {
        let d = self.docs.get(&doc)?;
        let [left, top, right, bottom] = d.flow.page_reach(&|i| self.turned(d, i));
        let mut size = [right, bottom];
        let Some(root) = d.flow.root() else {
            return Some(size.map(f64::from));
        };
        let (mode, place) = (d.flow.look(root).mode, d.flow.place(root));
        let view = d.flow.view();
        // One that is written from the right or from below begins there, and may
        // leave room on the other side.
        let is_from_end = match mode.vertical {
            true => [mode.from_right, mode.reversed],
            false => [mode.reversed, false],
        };
        for (i, (over, margin)) in [(left, place.margin[3]), (top, place.margin[0])]
            .into_iter()
            .enumerate()
        {
            if is_from_end[i] {
                let edge = place.at[i] - margin;
                size[i] = view[i] - if over < 0.0 { edge.min(over) } else { edge };
            }
        }
        Some(size.map(f64::from))
    }
}
