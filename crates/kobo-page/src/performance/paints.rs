//! What a document has painted that was not there before: its pictures and its
//! blocks of text, each once, with where they are seen and how large.
//!
//! The largest paint, the elements a page has named and the containers it has
//! named all go by the same list. The document is only looked through while one
//! of their observers asks, so a page without any pays nothing.

use crate::boxes::query::joined;
use crate::boxes::{flat_kids, Boxes};
use crate::css::cascade::{self, Key};
use crate::css::compute;
use crate::image;
use crate::intersection::root_rect;
use crate::layout;
use crate::page::{page, Page};
use crate::rect::Rect;
use crate::scene::boxes::{fitted, Frame};
use crate::scene::pictures::{self, Gallery, Of};
use crate::scene::read::{self, Picture, Size};
use crate::scene::skin::{self, Fit, Repeat};
use kobo_dom::{local_name, ns, Data, NodeId};
use kobo_js::Vm;
use kobo_paint::scene::Rect as Room;
use std::collections::hash_map::DefaultHasher;
use std::collections::HashSet;
use std::hash::{Hash, Hasher};
use std::rc::Rc;

/// So many nodes are looked at in one frame.
const LOOKED: usize = 6000;
/// So many paints are told apart. A page with more of them has long said what
/// there was to say of how fast it is.
const KNOWN: usize = 20_000;
/// Boxes are not deeper in each other than this, or nobody asks what cuts them
/// off.
const DEEP: usize = 1000;

/// One thing that was painted for the first time.
pub struct Paint {
    /// The element that shows the picture, or the block that a text is in.
    pub of: NodeId,
    /// Where the picture is from. A text has none.
    pub address: Option<Rc<str>>,
    pub natural: [u32; 2],
    /// The part of it that is in the window.
    pub seen: Rect,
    /// How much of the window it takes. A picture that is drawn larger than it
    /// is counts for no more than its own dots.
    pub size: f64,
    /// It fills the window, as what lies behind a page does.
    pub is_ground: bool,
    /// When it was painted, and when its file was there.
    pub at: f64,
    pub loaded: f64,
    /// How many bytes its file has, if that is known.
    pub file: Option<usize>,
}
/// An element, and which of its pictures or its text.
pub type Seen = (NodeId, u64);
const TEXT: u64 = 0;

fn seal(what: impl Hash) -> u64 {
    let mut h = DefaultHasher::new();
    what.hash(&mut h);
    // Zero is the text.
    h.finish().max(1)
}

struct Search<'v> {
    vm: &'v mut Vm,
    known: &'v mut HashSet<Seen>,
    view: Rect,
    /// Blocks with a text that is new, and where the parts of it are.
    texts: Vec<(NodeId, Vec<Rect>)>,
    out: Vec<Paint>,
}

/// Looks through a document for what is painted and not known yet. The page has
/// been laid out.
pub fn find(vm: &mut Vm, doc: NodeId, known: &mut HashSet<Seen>) -> Vec<Paint> {
    let Some(root) = page(vm).dom.document_element(doc) else {
        return Vec::new();
    };
    if known.len() >= KNOWN {
        return Vec::new();
    }
    let view = root_rect(page(vm), Some(doc));
    let mut s = Search {
        vm,
        known,
        view,
        texts: Vec::new(),
        out: Vec::new(),
    };
    let mut open = vec![(root, root)];
    for _ in 0..LOOKED {
        let Some((n, holder)) = open.pop() else { break };
        let text = match &page(s.vm).dom.node(n).data {
            Data::Text(t) => Some(!t.is_blank()),
            Data::Element(_) => None,
            _ => continue,
        };
        if let Some(says_something) = text {
            if says_something {
                s.words(n, holder);
            }
            continue;
        }
        if !cascade::is_shown(s.vm, n) || says(s.vm, (n, 0), "opacity", "0") {
            // Nothing in it can be seen, whatever it says of itself.
            continue;
        }
        let holder = holder_of(page(s.vm), n, holder);
        if says(s.vm, (n, 0), "visibility", "visible") {
            s.element(n, holder);
        }
        let from = open.len();
        open.extend(
            flat_kids(&page(s.vm).dom, n)
                .into_iter()
                .map(|k| (k, holder)),
        );
        open[from..].reverse();
    }
    s.tell_texts();
    s.out
}
fn says(vm: &mut Vm, k: Key, name: &str, what: &str) -> bool {
    &*cascade::named(vm, k, name) == what
}
/// The element that a text in `n` is told of. That is a block, as a sentence is
/// one thing to its reader whatever words in it stand out.
fn holder_of(p: &Page, n: NodeId, up: NodeId) -> NodeId {
    match p.part_ref::<Boxes>() {
        Some(b) if !b.has_box(n) || b.is_plain_inline(p, n) => up,
        _ => n,
    }
}
/// What is left of a rectangle in a document once everything around it has cut
/// off its part, from the element `from` on. `None` when nothing is.
pub fn in_sight(p: &Page, from: Option<NodeId>, r: Rect, view: &Rect) -> Option<Rect> {
    let mut seen = r.shared(view)?;
    let mut at = from;
    for _ in 0..DEEP {
        let Some((clip, container)) = at.and_then(|n| layout::around(p, n)) else {
            break;
        };
        if let Some(c) = clip {
            seen = seen.shared(&c.rect)?;
        }
        at = container;
    }
    (seen.width > 0.0 && seen.height > 0.0).then_some(seen)
}
/// The box that an element is laid out in, whose edges may cut it off.
fn container(p: &Page, n: NodeId) -> Option<NodeId> {
    layout::around(p, n)?.1
}
/// Whole dots, as a part of one is painted too.
fn dots(side: f64) -> f64 {
    (side - 0.02).ceil().max(0.0)
}
fn area(r: &Rect) -> f64 {
    dots(r.width) * dots(r.height)
}
/// How large a picture counts that is painted in `to` and seen in `seen`.
fn told(to: &Rect, seen: &Rect, natural: [f64; 2]) -> f64 {
    let Some(shared) = to.shared(seen) else {
        return 0.0;
    };
    let own = natural[0] * natural[1];
    let grown = if own > 0.0 { to.area() / own } else { 1.0 };
    area(&shared) / grown.max(1.0)
}
/// The box around a rectangle that was moved by a matrix.
fn placed(m: &[f64; 6], [x, y, w, h]: [f64; 4]) -> Rect {
    let at = |x: f64, y: f64| (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5]);
    let all = [at(x, y), at(x + w, y), at(x, y + h), at(x + w, y + h)];
    let (mut left, mut top) = all[0];
    let (mut right, mut low) = all[0];
    for (x, y) in all {
        (left, top) = (left.min(x), top.min(y));
        (right, low) = (right.max(x), low.max(y));
    }
    Rect::new(left, top, right - left, low - top)
}
/// Whether the letters of an element leave anything on the page.
fn has_ink(vm: &mut Vm, k: Key) -> bool {
    let is_seen = |t: &str| read::color(t).is_none_or(|c| !read::is_clear(c));
    let color = cascade::named(vm, k, "color");
    if is_seen(&color) || !says(vm, k, "text-shadow", "none") {
        return true;
    }
    let line = cascade::named(vm, k, "-webkit-text-stroke-color");
    is_seen(&line) && !says(vm, k, "-webkit-text-stroke-width", "0px")
}

impl Search<'_> {
    fn is_new(&self, of: NodeId, what: u64) -> bool {
        !self.known.contains(&(of, what))
    }
    /// A text that is not blank. All of a block counts from its first letter
    /// on, so what is known already is not measured again.
    fn words(&mut self, n: NodeId, holder: NodeId) {
        if !self.is_new(holder, TEXT) {
            return;
        }
        let dom = &page(self.vm).dom;
        let around = dom.parent(n).filter(|&u| dom.is_element(u));
        let k = (around.unwrap_or(holder), 0);
        if !says(self.vm, k, "visibility", "visible") || !has_ink(self.vm, k) {
            return;
        }
        let p = page(self.vm);
        let all = p.part_ref::<Boxes>();
        let all = all.map(|b| b.text_rects(p, n, 0, u32::MAX));
        self.text(holder, all.unwrap_or_default());
    }
    fn text(&mut self, holder: NodeId, mut rects: Vec<Rect>) {
        if rects.is_empty() {
            return;
        }
        match self.texts.last_mut().filter(|t| t.0 == holder) {
            Some(t) => t.1.append(&mut rects),
            None => self.texts.push((holder, rects)),
        }
    }
    fn tell_texts(&mut self) {
        // What is in a block may be taken apart by a block within it.
        let mut texts = std::mem::take(&mut self.texts);
        texts.sort_by_key(|t| t.0);
        let mut all: Vec<(NodeId, Vec<Rect>)> = Vec::with_capacity(texts.len());
        for (of, mut rects) in texts {
            match all.last_mut().filter(|t| t.0 == of) {
                Some(t) => t.1.append(&mut rects),
                None => all.push((of, rects)),
            }
        }
        for (of, rects) in all {
            let p = page(self.vm);
            let seen: Vec<Rect> = rects
                .into_iter()
                .filter_map(|r| in_sight(p, Some(of), r, &self.view))
                .collect();
            if seen.is_empty() {
                continue;
            }
            let seen = joined(&seen);
            self.known.insert((of, TEXT));
            self.out.push(Paint {
                of,
                address: None,
                natural: [0; 2],
                seen,
                size: area(&seen),
                is_ground: false,
                at: 0.0,
                loaded: 0.0,
                file: None,
            });
        }
    }
    fn picture(&mut self, of: NodeId, what: u64, address: Rc<str>, natural: [f64; 2], to: Place) {
        self.known.insert((of, what));
        let is_ground = to.seen.area() >= self.view.area();
        let side = |x: f64| x.round().clamp(0.0, f64::from(u32::MAX)) as u32;
        self.out.push(Paint {
            of,
            address: Some(address),
            natural: natural.map(side),
            seen: to.seen,
            size: to.size,
            is_ground,
            at: 0.0,
            loaded: 0.0,
            file: None,
        });
    }
    /// Whether all of a picture is there. The first dots of one are not what
    /// its reader waits for.
    fn is_whole(&mut self, address: &str) -> bool {
        !pictures::is_coming(self.vm, address, false)
    }
    /// The natural size of a picture that a style names, once it is there. One
    /// that nobody has sent for yet is sent for, since a frame can be made
    /// without anybody who draws it.
    fn styled(&mut self, address: &str) -> Option<[Option<f32>; 2]> {
        if !pictures::is_on(self.vm) {
            return None;
        }
        let art = Of(&mut *self.vm).art(address)?;
        self.is_whole(address).then(|| art.natural().0)
    }

    fn element(&mut self, n: NodeId, holder: NodeId) {
        let Some(e) = page(self.vm).dom.element(n) else {
            return;
        };
        let is_drawing = e.name.ns == ns!(svg);
        let name = e.name.local.clone();
        match &*name {
            "img" | "image" | "input" => self.shown(n),
            "video" => self.poster(n),
            "text" if is_drawing && self.is_new(n, TEXT) => {
                if has_ink(self.vm, (n, 0)) {
                    let r = crate::svg::box_in_view(self.vm, n);
                    self.text(n, r.into_iter().collect());
                }
            }
            _ => {}
        }
        if is_drawing {
            return;
        }
        self.grounds(n);
        self.instead(n);
        for (i, part) in ["before", "after"].into_iter().enumerate() {
            if let Some(k) = cascade::styled_part(self.vm, n, part) {
                self.part(n, holder, k, i);
            }
        }
        self.sign(n);
    }
    /// The picture that is what the element is about.
    fn shown(&mut self, n: NodeId) {
        let p = page(self.vm);
        let Some(([w, h], _)) = image::natural_size(p, n) else {
            return;
        };
        let Some(address) = image::address(p, n).map(Rc::<str>::from) else {
            return;
        };
        let what = seal(&address);
        if w == 0 || h == 0 || !self.is_new(n, what) || !self.is_whole(&address) {
            return;
        }
        let natural = [f64::from(w), f64::from(h)];
        if let Some(to) = self.fitted(n, natural) {
            self.picture(n, what, address, natural, to);
        }
    }
    fn poster(&mut self, n: NodeId) {
        let Some(address) = image::poster(self.vm, n) else {
            return;
        };
        let what = seal(&address);
        if !self.is_new(n, what) {
            return;
        }
        let Some([Some(w), Some(h)]) = self.styled(&address) else {
            return;
        };
        let natural = [f64::from(w), f64::from(h)];
        if let Some(to) = self.fitted(n, natural) {
            self.picture(n, what, address.into(), natural, to);
        }
    }
    /// Where the picture of an element is painted in its box, as `object-fit`
    /// and `object-position` say.
    fn fitted(&mut self, n: NodeId, natural: [f64; 2]) -> Option<Place> {
        let p = page(self.vm);
        let own = p.part_ref::<Boxes>().and_then(|b| b.content_seen(p, n));
        let Some((way, room)) = own else {
            // One in a drawing is laid out by the drawing.
            let to = crate::geometry::box_of(self.vm, n)?;
            let p = page(self.vm);
            let svg = crate::focus::flat_ancestors(p, n).find(|&a| layout::around(p, a).is_some());
            let seen = in_sight(p, svg, to, &self.view)?;
            let size = told(&to, &seen, natural);
            return Some(Place { seen, size });
        };
        let whole = placed(&way, [0.0, 0.0, room[0], room[1]]);
        let seen = in_sight(p, container(p, n), whole, &self.view)?;
        let room = room.map(|x| x as f32);
        let sides = natural.map(|x| Some(x as f32));
        let ratio = (natural[1] > 0.0).then(|| (natural[0] / natural[1]) as f32);
        let own = Fit::Sizes([Size::Auto, Size::Auto]);
        let fit = cascade::named(self.vm, (n, 0), "object-fit");
        let size = match &*fit {
            "contain" => fitted(&Fit::Contain, sides, ratio, room),
            "cover" => fitted(&Fit::Cover, sides, ratio, room),
            "none" => fitted(&own, sides, ratio, room),
            "scale-down" => {
                let whole = fitted(&own, sides, ratio, room);
                let less = fitted(&Fit::Contain, sides, ratio, room);
                if whole[0] < less[0] {
                    whole
                } else {
                    less
                }
            }
            _ => room,
        };
        let place = cascade::named(self.vm, (n, 0), "object-position");
        let toks = crate::css::value::tokens(&place);
        let place = read::read_place(&mut crate::css::value::Cur::new(&toks));
        let middle = || [Size::Sum(0.0, 0.5), Size::Sum(0.0, 0.5)];
        let place = place.unwrap_or_else(middle);
        let at = |i: usize| f64::from(place[i].of(room[i] - size[i]));
        let to = placed(&way, [at(0), at(1), size[0].into(), size[1].into()]);
        let size = told(&to, &seen, natural);
        Some(Place { seen, size })
    }
    /// The pictures behind what is in an element.
    fn grounds(&mut self, n: NodeId) {
        let image = cascade::named(self.vm, (n, 0), "background-image");
        if !image.contains("url(") || self.is_canvas(n) {
            return;
        }
        let p = page(self.vm);
        let Some(border) = layout::element(p, n).map(|b| b.border) else {
            return;
        };
        let Some(seen) = in_sight(p, container(p, n), border, &self.view) else {
            return;
        };
        for l in skin::skin(self.vm, (n, 0)).layers {
            let Picture::Address(address) = &l.picture else {
                continue;
            };
            let what = seal(("behind", address));
            if !self.is_new(n, what) {
                continue;
            }
            let Some(own) = self.styled(address) else {
                continue;
            };
            let natural = own.map(|x| f64::from(x.unwrap_or(0.0)));
            let all = match natural[0] * natural[1] {
                own if own > 0.0 => own.min(area(&seen)),
                _ => area(&seen),
            };
            let size = match l.repeat == [Repeat::No; 2] {
                true => self.once(n, &l, own).map(|to| told(&to, &seen, natural)),
                // Where it is painted again and again, its own dots are all
                // that there is to see.
                false => None,
            };
            let size = size.unwrap_or(all);
            if size > 0.0 {
                self.picture(n, what, address.clone(), natural, Place { seen, size });
            }
        }
    }
    /// Where a picture behind an element is that is painted once.
    fn once(&mut self, n: NodeId, l: &skin::Layer, own: [Option<f32>; 2]) -> Option<Rect> {
        let p = page(self.vm);
        let b = p.part_ref::<Boxes>()?;
        let (way, inner) = b.content_seen(p, n)?;
        let [widths, padding] = b.edges(p, n)?;
        let (left, top) = (widths[3] + padding[3], widths[0] + padding[0]);
        let (right, low) = (widths[1] + padding[1], widths[2] + padding[2]);
        let whole = [inner[0] + left + right, inner[1] + top + low];
        let frame = Frame {
            border: Room {
                at: [0.0; 2],
                size: whole.map(|x| x as f32),
            },
            widths: widths.map(|x| x as f32),
            padding: padding.map(|x| x as f32),
            ..Frame::default()
        };
        let room = frame.area(l.origin);
        let ratio = match own {
            [Some(w), Some(h)] if h > 0.0 => Some(w / h),
            _ => None,
        };
        let size = fitted(&l.fit, own, ratio, room.size);
        let at = |i: usize| f64::from(room.at[i] + l.at[i].of(room.size[i] - size[i]));
        let to = [at(0) - left, at(1) - top, size[0].into(), size[1].into()];
        Some(placed(&way, to))
    }
    /// Whether what is behind an element is behind all of the page: that of the
    /// root, or of the body if the root has none.
    fn is_canvas(&mut self, n: NodeId) -> bool {
        let dom = &page(self.vm).dom;
        let doc = dom.node(n).doc;
        let Some(root) = dom.document_element(doc) else {
            return false;
        };
        if n == root {
            return true;
        }
        let is_body = dom.is_html(n, &local_name!("body")) && dom.parent(n) == Some(root);
        is_body
            && says(self.vm, (root, 0), "background-image", "none")
            && says(self.vm, (root, 0), "background-color", "rgba(0, 0, 0, 0)")
    }
    /// A picture in place of what is in an element.
    fn instead(&mut self, n: NodeId) {
        let content = cascade::named(self.vm, (n, 0), "content");
        let Some(address) = compute::pictures_in(&content).into_iter().next() else {
            return;
        };
        let what = seal(("instead", &address));
        if !self.is_new(n, what) {
            return;
        }
        let Some(natural) = self.styled(&address) else {
            return;
        };
        let natural = natural.map(|x| f64::from(x.unwrap_or(0.0)));
        if let Some(to) = self.fitted(n, natural) {
            self.picture(n, what, address.into(), natural, to);
        }
    }
    /// What a style puts before or after what is in an element.
    fn part(&mut self, n: NodeId, holder: NodeId, k: Key, i: usize) {
        let content = cascade::named(self.vm, k, "content");
        if matches!(&*content, "none" | "normal")
            || says(self.vm, k, "opacity", "0")
            || !says(self.vm, k, "visibility", "visible")
        {
            return;
        }
        let p = page(self.vm);
        let to = p.part_ref::<Boxes>().and_then(|b| b.made_border(p, n, i));
        let Some(to) = to else { return };
        let all = compute::pictures_in(&content);
        let behind = cascade::named(self.vm, k, "background-image");
        for address in all.iter().chain(&compute::pictures_in(&behind)) {
            self.one_of_part(n, i, address, to);
        }
        let is_blank = content.chars().all(|c| c == '"' || c.is_whitespace());
        if all.is_empty() && !is_blank && self.is_new(holder, TEXT) && has_ink(self.vm, k) {
            self.text(holder, vec![to]);
        }
    }
    /// The picture that stands before an item of a list.
    fn sign(&mut self, n: NodeId) {
        let p = page(self.vm);
        let to = p.part_ref::<Boxes>().and_then(|b| b.made_border(p, n, 2));
        let Some(to) = to else { return };
        let image = cascade::named(self.vm, (n, 0), "list-style-image");
        for address in compute::pictures_in(&image) {
            self.one_of_part(n, 2, &address, to);
        }
    }
    fn one_of_part(&mut self, n: NodeId, i: usize, address: &str, to: Rect) {
        let what = seal((i, address));
        if !self.is_new(n, what) {
            return;
        }
        let Some(seen) = in_sight(page(self.vm), Some(n), to, &self.view) else {
            return;
        };
        if let Some(natural) = self.styled(address) {
            let natural = natural.map(|x| f64::from(x.unwrap_or(0.0)));
            let size = told(&to, &seen, natural);
            self.picture(n, what, address.into(), natural, Place { seen, size });
        }
    }
}
/// Where a picture is seen, and how large it counts.
struct Place {
    seen: Rect,
    size: f64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_that_is_drawn_larger_than_it_is_counts_for_its_own_dots() {
        let to = Rect::new(0.0, 0.0, 200.0, 100.0);
        assert_eq!(told(&to, &to, [100.0, 50.0]), 5000.0);
        // A quarter of it is in sight.
        let seen = Rect::new(0.0, 0.0, 100.0, 50.0);
        assert_eq!(told(&to, &seen, [100.0, 50.0]), 1250.0);
    }
    #[test]
    fn a_picture_that_is_drawn_smaller_counts_for_the_room_it_takes() {
        let to = Rect::new(8.0, 8.0, 50.0, 50.0);
        assert_eq!(told(&to, &to, [100.0, 50.0]), 2500.0);
    }
    #[test]
    fn a_turned_rectangle_is_in_the_box_around_its_corners() {
        // A quarter of a turn about the corner.
        let r = placed(&[0.0, 1.0, -1.0, 0.0, 100.0, 0.0], [0.0, 0.0, 30.0, 10.0]);
        assert_eq!(r, Rect::new(90.0, 0.0, 10.0, 30.0));
    }
}
