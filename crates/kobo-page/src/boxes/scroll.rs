//! Scrolling: of the window, of a frame, and of elements with more in them
//! than they show.

use super::glide::{self, Pace};
use super::snap::{self, Going};
use super::Boxes;
use crate::conv;
use crate::css::containers::{Measure, Scrolling};
use crate::event::{fire, Target, BUBBLES, QUIET};
use crate::layout;
use crate::page::{page, Page};
use crate::rect::Rect;
use crate::ui::{self, Ui};
use kobo_dom::NodeId;
use kobo_flow::style::{Overflow, Position};
use kobo_flow::{Id, PAGE};
use kobo_js::{Call, Res, Value, Vm};

/// What is scrolled: the window of a document, or an element in it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Pane {
    Window(NodeId),
    Element(NodeId),
}

/// What an element scrolls when a script asks it to. The outermost one stands
/// for the window, and in old pages the body does.
pub fn pane_of(p: &Page, n: NodeId) -> Option<Pane> {
    let doc = p.dom.node(n).doc;
    let is_old = crate::document::is_old(&p.dom, doc);
    if p.dom.document_element(doc) == Some(n) {
        return (!is_old).then_some(Pane::Window(doc));
    }
    if is_old && p.dom.body(doc) == Some(n) {
        // One that scrolls by itself, within a root that does not, does so.
        let own = p.part_ref::<Boxes>().and_then(|b| b.dress(n));
        let scrolls = Overflow::scrolls;
        if !own.is_some_and(|d| d.look.overflow.into_iter().any(scrolls)) {
            return Some(Pane::Window(doc));
        }
    }
    Some(Pane::Element(n))
}
pub fn position(p: &Page, pane: Pane) -> (f64, f64) {
    let Some(b) = p.part_ref::<Boxes>() else {
        return (0.0, 0.0);
    };
    match pane {
        Pane::Window(doc) => b.window_scroll(p, doc),
        // What is hidden is not scrolled, though its place is kept.
        Pane::Element(n) if !b.has_box(n) => (0.0, 0.0),
        Pane::Element(n) => b.scrolls.get(&n).copied().unwrap_or_default(),
    }
}
/// How far it can go: the least and the most to the right, and down. `None`
/// for what does not scroll.
pub fn room(p: &mut Page, pane: Pane) -> Option<[(f64, f64); 2]> {
    if !super::is_on(p) {
        // Nobody knows how long the page is.
        let far = (0.0, f64::from(i32::MAX));
        return matches!(pane, Pane::Window(_)).then_some([far, far]);
    }
    // The boxes need the page and the page holds them.
    let mut b = std::mem::take(p.part::<Boxes>());
    let out = b.room(p, pane);
    *p.part::<Boxes>() = b;
    out
}
impl Boxes {
    fn room(&mut self, p: &Page, pane: Pane) -> Option<[(f64, f64); 2]> {
        match pane {
            Pane::Window(doc) => {
                let root = p.dom.document_element(doc)?;
                let mut r = self.reach(p, root);
                let flow = &self.docs.get(&doc)?.flow;
                // Where a page goes to the left, or up, nothing lies the other way.
                let back = flow.root().map_or([false; 2], |id| flow.goes_back(id));
                if let Some(ui) = p.part_ref::<Ui>().filter(|_| doc == p.main_doc()) {
                    let told = [ui.page_size.0, ui.page_size.1];
                    for i in (0..2).filter(|i| !back[*i]) {
                        r[i + 2] = r[i + 2].max(told[i]);
                    }
                }
                let [w, h] = flow.view().map(f64::from);
                Some([
                    (r[0].min(0.0), (r[2] - w).max(0.0)),
                    (r[1].min(0.0), (r[3] - h).max(0.0)),
                ])
            }
            Pane::Element(n) if self.is_line_field(p, n) => {
                let most = f64::from(self.typed_beyond(p, n)?);
                Some([(0.0, most), (0.0, 0.0)])
            }
            Pane::Element(n) => {
                let look = self.dress(n)?.look.clone();
                if !look.overflow.iter().any(|o| o.scrolls()) || self.is_plain_inline(p, n) {
                    return None;
                }
                let r = self.reach(p, n);
                let [_, _, w, h] = self.client(p, n);
                let mut room = [
                    (r[0].min(0.0), (r[2] - w).max(0.0)),
                    (r[1].min(0.0), (r[3] - h).max(0.0)),
                ];
                // One that scrolls one way only stays where it is the other way.
                for (room, own) in room.iter_mut().zip(look.overflow) {
                    if own == Overflow::Clip {
                        *room = (0.0, 0.0);
                    }
                }
                Some(room)
            }
        }
    }
    /// After a new layout nothing is scrolled further than there is something.
    pub(super) fn hold(&mut self, p: &Page) {
        let all: Vec<NodeId> = self.scrolls.keys().copied().collect();
        // What does not scroll for a while is to be where it was once it does
        // so again.
        let kept: Vec<NodeId> = self.unscrolled.keys().copied().collect();
        for n in kept {
            let room = self.room(p, Pane::Element(n));
            if let Some(([x, y], old)) = room.zip(self.unscrolled.get(&n).copied()) {
                let at = (old.0.max(x.0).min(x.1), old.1.max(y.0).min(y.1));
                self.unscrolled.remove(&n);
                if at != (0.0, 0.0) {
                    self.scrolls.insert(n, at);
                    self.scrolled.push(n);
                }
            }
        }
        for n in all {
            let doc = p.dom.node(n).doc;
            let is_root = p.dom.document_element(doc) == Some(n);
            // Nor does a page scroll while its frame is not shown.
            let frame = crate::frame::frame_of(p, doc).filter(|_| is_root);
            if frame.is_some_and(|f| !self.has_box(f)) {
                continue;
            }
            let pane = match is_root {
                true => Pane::Window(p.dom.node(n).doc),
                // A list that is closed for a while is to open where it was, and so
                // is one whose contents are left out.
                false if super::unseen::leaves_out(p, n) => continue,
                false if p.dom.node(n).connected && !self.has_box(n) => continue,
                false => Pane::Element(n),
            };
            let old = self.scrolls.get(&n).copied().unwrap_or_default();
            let new = match self.room(p, pane) {
                Some([x, y]) => (old.0.max(x.0).min(x.1), old.1.max(y.0).min(y.1)),
                None => (0.0, 0.0),
            };
            if new == (0.0, 0.0) {
                self.scrolls.remove(&n);
            } else {
                self.scrolls.insert(n, new);
            }
            if !is_root && self.room(p, pane).is_none() && p.dom.node(n).connected {
                self.unscrolled.insert(n, old);
            }
            if new != old && self.has_box(n) {
                self.scrolled.push(n);
            }
        }
    }
}
/// Scrolls to a place, as far as that goes. True if anything has moved.
pub fn go(vm: &mut Vm, pane: Pane, to: (f64, f64)) -> bool {
    go_as(vm, pane, to, Going::To, Pace::Auto)
}
/// The same for one that goes so far from where it is.
pub fn go_by(vm: &mut Vm, pane: Pane, by: (f64, f64)) -> bool {
    let from = position(page(vm), pane);
    let to = (from.0 + by.0, from.1 + by.1);
    go_as(vm, pane, to, Going::By, Pace::AtOnce)
}
/// True also for one that has only been sent on its way.
pub fn go_as(vm: &mut Vm, pane: Pane, to: (f64, f64), how: Going, pace: Pace) -> bool {
    layout::refresh_for_script(vm);
    let p = page(vm);
    let fit = fitted(p, pane, to).filter(|&to| to != position(p, pane));
    let smooth = fit.is_some() && pace.is_smooth(vm, pane);
    if let Some(to) = fit.filter(|_| smooth) {
        let to = snap::place(vm, pane, to, how).unwrap_or(to);
        if how != Going::To {
            let from = position(page(vm), pane);
            went(page(vm), pane, (to.0 - from.0, to.1 - from.1));
        }
        return glide::begin(vm, pane, to);
    }
    // Whoever scrolls it now has the last word, also to say that it stays.
    glide::stop(vm, pane);
    let Some(to) = fit else {
        snap::stays(page(vm), pane);
        return false;
    };
    let from = position(page(vm), pane);
    let has_moved = match snap::go(vm, pane, to, how) {
        Some(moved) => moved,
        None => put(vm, pane, to),
    };
    if how != Going::To && has_moved {
        let to = position(page(vm), pane);
        went(page(vm), pane, (to.0 - from.0, to.1 - from.1));
    }
    has_moved
}
/// The nearest place to one that a pane can be scrolled to.
pub(super) fn fitted(p: &mut Page, pane: Pane, to: (f64, f64)) -> Option<(f64, f64)> {
    let [x, y] = room(p, pane)?;
    let fit = |v: f64, (low, high): (f64, f64)| match v.is_finite() {
        true => v.max(low).min(high),
        false => 0.0,
    };
    Some((fit(to.0, x), fit(to.1, y)))
}
/// Has a pane scrolled so far.
pub(crate) fn put(vm: &mut Vm, pane: Pane, to: (f64, f64)) -> bool {
    let p = page(vm);
    let Some(to) = fitted(p, pane, to) else {
        return false;
    };
    if to == position(p, pane) {
        return false;
    }
    let n = match pane {
        Pane::Window(doc) if doc == p.main_doc() => {
            ui::scrolled_to(vm, to.0, to.1);
            layout::changed(page(vm));
            // The program shows the page, and has to come along.
            crate::ask::ask(vm, crate::ask::Ask::Scroll(to.0 as i32, to.1 as i32));
            return true;
        }
        Pane::Window(doc) => match p.dom.document_element(doc) {
            Some(n) => n,
            None => return false,
        },
        Pane::Element(n) => n,
    };
    crate::keeping::let_go_in(p, pane);
    let b = p.part::<Boxes>();
    if to == (0.0, 0.0) {
        b.scrolls.remove(&n);
    } else {
        b.scrolls.insert(n, to);
    }
    if !b.scrolled.contains(&n) {
        b.scrolled.push(n);
    }
    p.tasks.draw();
    true
}
/// Writes down which way something was scrolled.
pub fn went(p: &mut Page, pane: Pane, (x, y): (f64, f64)) {
    let n = match pane {
        Pane::Window(doc) => p.dom.document_element(doc),
        Pane::Element(n) => Some(n),
    };
    let Some(n) = n.filter(|_| crate::css::containers::matter(p)) else {
        return;
    };
    let sides = p.part::<Boxes>().went.entry(n).or_default();
    if x != 0.0 {
        (sides[1], sides[3]) = (x > 0.0, x < 0.0);
    }
    if y != 0.0 {
        (sides[0], sides[2]) = (y < 0.0, y > 0.0);
    }
}
impl Boxes {
    /// How large containers are and how they stand to what is scrolled.
    pub(super) fn measures(&mut self, p: &Page) -> Vec<(NodeId, Option<Measure>)> {
        let all = crate::css::containers::sized(p).into_iter();
        all.map(|(n, scrolls)| {
            let size = self.content_size(p, n);
            let state = |b: &mut Boxes| {
                let scrolling = match scrolls {
                    true => b.scrolling(p, n),
                    false => Scrolling::default(),
                };
                Scrolling {
                    taken: b.taken(n),
                    ..scrolling
                }
            };
            (n, size.map(|s| (s, state(self))))
        })
        .collect()
    }
    fn scrolling(&mut self, p: &Page, n: NodeId) -> Scrolling {
        let pane = match p.dom.document_element(p.dom.node(n).doc) == Some(n) {
            true => Pane::Window(p.dom.node(n).doc),
            false => Pane::Element(n),
        };
        let mut out = Scrolling {
            stuck: self.held_at(p, n),
            went: self.went.get(&n).copied().unwrap_or_default(),
            snapped: self.is_rested_at(p, n),
            ..Scrolling::default()
        };
        if let Some([x, y]) = self.room(p, pane) {
            let at = match pane {
                Pane::Window(doc) => self.window_scroll(p, doc),
                Pane::Element(n) => self.scrolls.get(&n).copied().unwrap_or_default(),
            };
            let more = |to: f64, from: f64| to - from >= 1.0;
            // What only scripts can scroll shows nobody that there is more.
            let says = |n: NodeId| self.dress(n).map(|d| d.overflow);
            let body = match pane {
                Pane::Window(doc) => self.giving_body(p, doc),
                Pane::Element(_) => None,
            };
            let own = says(n).filter(|o| body.is_none() || *o != [Overflow::Visible; 2]);
            let own = own.or_else(|| body.and_then(says)).unwrap_or_default();
            let is_shut = own.map(|o| matches!(o, Overflow::Hidden | Overflow::Clip));
            out.more = [
                more(at.1, y.0),
                more(x.1, at.0),
                more(y.1, at.1),
                more(at.0, x.0),
            ];
            for (i, more) in out.more.iter_mut().enumerate() {
                *more &= !is_shut[usize::from(i % 2 == 0)];
            }
        }
        out
    }
}
/// Tells elements that they were scrolled, at the start of a frame, and the
/// page itself if `whole` has been.
pub fn tell(vm: &mut Vm, whole: bool) -> Res<()> {
    let main = page(vm).main_doc();
    let mut all: Vec<NodeId> = whole.then_some(main).into_iter().collect();
    let mut ending = Vec::new();
    if page(vm).part_ref::<Boxes>().is_some() {
        let b = page(vm).part::<Boxes>();
        all.append(&mut b.scrolled);
        ending = std::mem::take(&mut b.ending);
    }
    if all.is_empty() && ending.is_empty() {
        return Ok(());
    }
    all.dedup();
    let keep = page(vm).held.len();
    page(vm).held.extend(all.iter().chain(&ending));
    for &n in &all {
        tell_one(vm, n, "scroll")?;
    }
    all.retain(|n| !ending.contains(n));
    ending.append(&mut all);
    for n in ending {
        let p = page(vm);
        let doc = p.dom.node(n).doc;
        let is_window = n == doc || p.dom.document_element(doc) == Some(n);
        let pane = if is_window {
            Pane::Window(doc)
        } else {
            Pane::Element(n)
        };
        if glide::is_moving(p, pane) {
            p.part::<Boxes>().ending.push(n);
        } else {
            tell_one(vm, n, "scrollend")?;
        }
    }
    page(vm).held.truncate(keep);
    Ok(())
}
fn tell_one(vm: &mut Vm, n: NodeId, kind: &str) -> Res<()> {
    let p = page(vm);
    let doc = p.dom.node(n).doc;
    if n != doc && !p.dom.node(n).connected {
        return Ok(());
    }
    let is_window = n == doc || p.dom.document_element(doc) == Some(n);
    if is_window && kind == "scroll" {
        crate::performance::scrolled(vm, doc);
    }
    match is_window {
        true => fire(vm, Target::Node(doc), kind, BUBBLES)?,
        false => fire(vm, Target::Node(n), kind, QUIET)?,
    };
    Ok(())
}

/// The arguments of `scroll()`, `scrollTo()` and `scrollBy()`, as the place
/// to go to and how.
pub fn wanted(vm: &mut Vm, c: &Call, old: (f64, f64), by: bool) -> Res<((f64, f64), Pace)> {
    let from = if by { old } else { (0.0, 0.0) };
    let (mut to, mut pace) = (old, Pace::Auto);
    let read = |vm: &mut Vm, v: Value| -> Res<f64> {
        let x = vm.to_number(v)?;
        Ok(if x.is_finite() { x } else { 0.0 })
    };
    if c.argc >= 2 {
        let (x, y) = (c.arg(vm, 0), c.arg(vm, 1));
        to = (from.0 + read(vm, x)?, from.1 + read(vm, y)?);
    } else if c.argc == 1 {
        let options = c.arg(vm, 0);
        if !options.is_nullish() && options.as_object().is_none() {
            return Err(vm.type_error("The place to scroll to is no object."));
        }
        pace = Pace::of(vm, options)?;
        if let Some(v) = conv::member(vm, options, "left")? {
            to.0 = from.0 + read(vm, v)?;
        }
        if let Some(v) = conv::member(vm, options, "top")? {
            to.1 = from.1 + read(vm, v)?;
        }
    }
    Ok((to, pace))
}

/// Where in what is seen an element should come to stand.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Rest {
    Start,
    Center,
    End,
    /// As little as needed.
    Nearest,
    /// In the middle if nothing of it is seen, and else as little as needed.
    CenterIfHidden,
    /// In the middle, unless all of it is seen as it is.
    CenterIfCut,
}
impl Rest {
    fn read(t: &str) -> Option<Rest> {
        Some(match t {
            "start" => Rest::Start,
            "center" => Rest::Center,
            "end" => Rest::End,
            "nearest" => Rest::Nearest,
            _ => return None,
        })
    }
    /// How far to go for what is from `a` to `b` in a view so long.
    fn by(self, a: f64, b: f64, view: f64) -> f64 {
        match self {
            Rest::Start => a,
            Rest::End => b - view,
            // Going to the middle of what fills the screen already, such as the
            // whole page, would take its reader far away.
            Rest::CenterIfHidden if b > 0.0 && a < view => Rest::Nearest.by(a, b, view),
            Rest::CenterIfCut if a >= 0.0 && b <= view => 0.0,
            Rest::CenterIfCut | Rest::Center | Rest::CenterIfHidden => (a + b - view) / 2.0,
            Rest::Nearest => {
                let (before, after) = (a < 0.0, b > view);
                match (before, after) {
                    (true, true) | (false, false) => 0.0,
                    // The side that needs less.
                    (true, false) if b - a < view => a,
                    (false, true) if b - a >= view => a,
                    _ => b - view,
                }
            }
        }
    }
}
/// The argument of `scrollIntoView()`: along lines and across them, whether
/// only the nearest thing that scrolls is to do so, and how.
pub fn wanted_rest(vm: &mut Vm, c: &Call) -> Res<([Rest; 2], bool, Pace)> {
    let v = c.arg(vm, 0);
    if v.as_object().is_none() {
        let top = c.argc == 0 || v.is_undefined() || v.is_nullish() || vm.truthy(v);
        let across = if top { Rest::Start } else { Rest::End };
        return Ok(([Rest::Nearest, across], false, Pace::Auto));
    }
    let pace = Pace::of(vm, v)?;
    let mut out = [Rest::Nearest, Rest::Start];
    for (i, name) in ["inline", "block"].into_iter().enumerate() {
        if let Some(v) = conv::member(vm, v, name)? {
            let word = vm.to_text(v)?.to_string();
            match Rest::read(&word) {
                Some(r) => out[i] = r,
                None => return Err(vm.type_error("There is no such place to scroll to.")),
            }
        }
    }
    let mut only_nearest = false;
    if let Some(v) = conv::member(vm, v, "container")? {
        let word = vm.to_text(v)?.to_string();
        only_nearest = match &*word {
            "nearest" => true,
            "all" => false,
            _ => return Err(vm.type_error("There is no such container.")),
        };
    }
    Ok((out, only_nearest, pace))
}
pub(super) const SIDES: [&str; 4] = ["top", "right", "bottom", "left"];
/// A length of an element's style in dots, a share being one of `all`.
pub fn length(vm: &mut Vm, n: NodeId, name: &str, all: f64) -> f64 {
    let v = crate::css::value(vm, n, name);
    let number = |t: &str| t.trim().parse::<f64>().ok();
    match v.strip_suffix('%') {
        Some(share) => number(share).map_or(0.0, |x| x / 100.0 * all),
        None => match v.strip_suffix("px").and_then(number) {
            Some(px) => px,
            None => crate::timelines::length_of(&v, all).unwrap_or(0.0),
        },
    }
}
/// How much of what is in a pane is seen at once.
pub fn room_of(p: &Page, pane: Pane) -> [f64; 2] {
    let b = p.part_ref::<Boxes>();
    let size = b.and_then(|b| match pane {
        Pane::Window(doc) => Some(b.docs.get(&doc)?.flow.view().map(f64::from)),
        Pane::Element(e) => Some([b.client(p, e)[2], b.client(p, e)[3]]),
    });
    size.unwrap_or_default()
}
/// Scrolls everything around an element until it is seen.
pub fn into_view(
    vm: &mut Vm,
    n: NodeId,
    [along, across]: [Rest; 2],
    only_nearest: bool,
    pace: Pace,
) {
    layout::refresh_for_script(vm);
    // What is in a drawing has its place there, and the drawing a box.
    if let Some(r) = crate::geometry::box_of(vm, n) {
        rect_into_view(vm, n, r, [along, across], only_nearest, pace);
    }
}
/// The same for a part of an element, such as some words in it.
pub fn rect_into_view(
    vm: &mut Vm,
    n: NodeId,
    r: Rect,
    [along, across]: [Rest; 2],
    only_nearest: bool,
    pace: Pace,
) {
    let p = page(vm);
    let Some(holder) = boxed(p, n) else {
        return;
    };
    let Some(b) = p.part_ref::<Boxes>() else {
        return;
    };
    let vertical = b.dress(n).is_some_and(|d| d.look.mode.vertical);
    let reversed = b.dress(n).is_some_and(|d| d.look.mode.reversed);
    let from_right = b.dress(n).is_some_and(|d| d.look.mode.from_right);
    let turned = |r: Rest, back: bool| match (r, back) {
        (Rest::Start, true) => Rest::End,
        (Rest::End, true) => Rest::Start,
        (r, _) => r,
    };
    let [x, y] = match vertical {
        false => [turned(along, reversed), across],
        true => [turned(across, from_right), turned(along, reversed)],
    };
    let around = SIDES.map(|s| length(vm, n, &format!("scroll-margin-{s}"), 0.0));
    // From the inside out, since each moves what is in it: also out of the
    // frame that the page is in, if both come from the same place.
    let (mut at, mut r) = (holder, r);
    loop {
        for pane in panes_around(page(vm), at) {
            match bring_in(vm, r, pane, [x, y], around, pace) {
                Some(new) if !only_nearest => r = new,
                _ => return,
            }
        }
        let p = page(vm);
        let doc = p.dom.node(at).doc;
        let frame = crate::frame::around(p, doc);
        match frame.filter(|&f| crate::frame::document_of(p, f) == Some(doc)) {
            Some(f) => at = f,
            None => return,
        }
        // From where the page in the frame begins in the one around it.
        let Some([x, y, w, h]) = p.part_ref::<Boxes>().and_then(|b| view_in(b, p, at)) else {
            return;
        };
        (r.x, r.y) = (r.x + x, r.y + y);
        r = cut(r, [x, y, w, h]);
    }
}
/// The nearest pane around an element in its own document.
pub fn pane_around(p: &Page, n: NodeId) -> Option<Pane> {
    panes_around(p, n).into_iter().next()
}
/// The element that has the box in which something is: itself, or what is around
/// it.
pub fn boxed(p: &Page, n: NodeId) -> Option<NodeId> {
    let b = p.part_ref::<Boxes>()?;
    let mut all = std::iter::once(n).chain(p.dom.ancestors(n));
    all.find(|&a| b.has_box(a))
}
/// What scrolls around an element in its own document, the nearest first.
pub fn panes_around(p: &Page, n: NodeId) -> Vec<Pane> {
    let b = p.part_ref::<Boxes>();
    b.map_or(Vec::new(), |b| b.panes_around(p, n))
}
impl Boxes {
    /// What scrolls around an element in its own document, the nearest first.
    pub(crate) fn panes_around(&self, p: &Page, n: NodeId) -> Vec<Pane> {
        let b = self;
        let mut panes = Vec::new();
        let doc = p.dom.node(n).doc;
        if let (Some(d), Some(id)) = (b.doc(p, n), b.rec(n).and_then(|r| r.id)) {
            let mut at = d.flow.place(id).holder;
            // What stays in its place in the window does so with all that is in
            // it, and scrolling the page shows no more of it.
            let mut outermost = id;
            let mut steps = 0;
            while at != PAGE && steps < 100_000 {
                steps += 1;
                outermost = at;
                if d.flow.look(at).overflow.iter().any(|o| o.scrolls()) {
                    panes.extend(d.owner(at).map(Pane::Element));
                }
                at = d.flow.place(at).holder;
            }
            if d.flow.look(outermost).position != Position::Fixed {
                panes.push(Pane::Window(doc));
            }
        }
        panes
    }
}
/// The element whose styles say how a pane scrolls.
pub use super::snap::holder;
/// Whether paragraphs in a pane follow each other sideways, and whether it is
/// scrolled backwards, across and down.
pub fn flows(p: &Page, pane: Pane) -> Option<(bool, [bool; 2])> {
    let b = p.part_ref::<Boxes>()?;
    let h = holder(p, pane)?;
    // The lines of a page go as those of its body do.
    let body = match pane {
        Pane::Window(doc) => p.dom.body(doc),
        Pane::Element(_) => None,
    };
    let mode = b.dress(body.unwrap_or(h)).or_else(|| b.dress(h))?.look.mode;
    let back = match pane {
        Pane::Window(_) => [false; 2],
        Pane::Element(n) => b.doc(p, n)?.flow.goes_back(b.rec(n)?.id?),
    };
    Some((mode.vertical, back))
}
/// Where an element is in what its pane scrolls, and how large, across and
/// down, as if nothing were turned and nothing stuck.
pub fn place_in(p: &Page, pane: Pane, n: NodeId) -> Option<[(f64, f64); 2]> {
    let b = p.part_ref::<Boxes>()?;
    let up = match pane {
        Pane::Window(_) => None,
        Pane::Element(e) => Some(e),
    };
    let [x, y] = b.between(p, n, up);
    let [w, h] = b.offset_size(p, n);
    let [dx, dy] = b.moved_by_sticking(p, n);
    Some([(x - dx, w), (y - dy, h)])
}
/// The boxes from an element to its pane that stick somewhere.
fn sticky(b: &Boxes, p: &Page, pane: Pane, n: NodeId) -> Vec<Id> {
    let mut out = Vec::new();
    let end = match pane {
        Pane::Element(e) => b.rec(e).and_then(|r| r.id),
        Pane::Window(_) => None,
    };
    if let (Some(d), Some(id)) = (b.doc(p, n), b.rec(n).and_then(|r| r.id)) {
        let mut at = id;
        let mut steps = 0;
        while at != PAGE && Some(at) != end && steps < 100_000 {
            steps += 1;
            if d.flow.look(at).position == Position::Sticky {
                out.push(at);
            }
            at = d.flow.place(at).holder;
        }
    }
    out
}
/// Whether an element sticks somewhere on its way through a pane.
pub fn sticks(p: &Page, pane: Pane, n: NodeId) -> bool {
    let b = p.part_ref::<Boxes>();
    b.is_some_and(|b| !sticky(b, p, pane, n).is_empty())
}
/// How far it is from its own place along an axis when its pane is scrolled to
/// some place.
pub fn stuck_at(p: &Page, pane: Pane, n: NodeId, axis: usize, to: f64) -> f64 {
    let now = position(p, pane);
    let to = match axis {
        0 => (to, now.1),
        _ => (now.0, to),
    };
    let Some((b, d)) = p.part_ref::<Boxes>().and_then(|b| Some((b, b.doc(p, n)?))) else {
        return 0.0;
    };
    let all = sticky(b, p, pane, n).into_iter();
    all.map(|id| b.stuck(d, id, |_| to)[axis]).sum()
}
/// Where one sees into an element: its padding box in the window.
pub(crate) fn view_in(b: &Boxes, p: &Page, e: NodeId) -> Option<[f64; 4]> {
    let o = b.border(p, e)?;
    let [l, t, w, h] = b.client(p, e);
    Some([o.x + l, o.y + t, w, h])
}
/// The part of something that is seen through a hole, or the edge of the hole
/// that is nearest to it.
fn cut(r: Rect, [x, y, w, h]: [f64; 4]) -> Rect {
    let across = |v: f64| v.max(x).min(x + w);
    let down = |v: f64| v.max(y).min(y + h);
    let (left, top) = (across(r.x), down(r.y));
    let (right, bottom) = (across(r.x + r.width), down(r.y + r.height));
    Rect::new(left, top, right - left, bottom - top)
}
/// Scrolls one pane until a part of the window is seen in it. Says where that
/// is afterwards, as far as it is seen, or `None` when nobody knows where
/// things are.
fn bring_in(
    vm: &mut Vm,
    r: Rect,
    pane: Pane,
    [x, y]: [Rest; 2],
    around: [f64; 4],
    pace: Pace,
) -> Option<Rect> {
    let p = page(vm);
    // Pages keep room for what stays at the top of the window while the
    // rest moves under it.
    let holder = match pane {
        Pane::Window(doc) => p.dom.document_element(doc),
        Pane::Element(e) => Some(e),
    };
    let size = room_of(p, pane);
    let kept = SIDES.map(|s| {
        let all = if matches!(s, "top" | "bottom") {
            size[1]
        } else {
            size[0]
        };
        holder.map_or(0.0, |h| length(vm, h, &format!("scroll-padding-{s}"), all))
    });
    let p = page(vm);
    let b = p.part_ref::<Boxes>()?;
    let view = match pane {
        Pane::Window(doc) => {
            let [w, h] = b.docs.get(&doc)?.flow.view().map(f64::from);
            [0.0, 0.0, w, h]
        }
        Pane::Element(e) => view_in(b, p, e)?,
    };
    let [from_x, from_y] = [view[0] + kept[3], view[1] + kept[0]];
    let wide = view[2] - kept[1] - kept[3];
    let high = view[3] - kept[0] - kept[2];
    let (left, top) = (r.x - around[3] - from_x, r.y - around[0] - from_y);
    let right = r.x + r.width + around[1] - from_x;
    let bottom = r.y + r.height + around[2] - from_y;
    let dx = x.by(left, right, wide);
    let dy = y.by(top, bottom, high);
    let at = position(p, pane);
    go_as(vm, pane, (at.0 + dx, at.1 + dy), Going::To, pace);
    // Where it is about to be counts for what is around it.
    let now = glide::bound_for(page(vm), pane);
    let moved = (now.0 - at.0, now.1 - at.1);
    let r = Rect::new(r.x - moved.0, r.y - moved.1, r.width, r.height);
    Some(match pane {
        Pane::Window(_) => r,
        Pane::Element(_) => cut(r, view),
    })
}
/// Scrolls what is under a wheel, or what is around that once it cannot go
/// any further and does not keep the rest to itself.
pub fn by_wheel(vm: &mut Vm, n: NodeId, by: (f64, f64)) {
    let n = crate::ui::turning(vm, None).unwrap_or(n);
    outwards(vm, n, |vm, pane, goes| {
        let part = |i: usize, by: f64| if goes[i] { by } else { 0.0 };
        snap::turned(vm, pane, (part(0, by.0), part(1, by.1)))
    });
}
/// In which ways, across and down, a person can scroll something by hand. What
/// is `hidden` moves only for scripts.
pub fn by_hand(p: &Page, pane: Pane) -> [bool; 2] {
    let Some(b) = p.part_ref::<Boxes>() else {
        return [matches!(pane, Pane::Window(_)); 2];
    };
    let says = |n: NodeId| b.dress(n).map(|d| d.overflow);
    let own = match pane {
        Pane::Element(n) if b.is_plain_inline(p, n) => return [false; 2],
        Pane::Element(n) => {
            let own = b.dress(n).map(|d| d.look.overflow);
            return own.map_or([false; 2], |o| o.map(|o| o == Overflow::Scroll));
        }
        // The window goes by what its root says, or else its body.
        Pane::Window(doc) => {
            let root = p.dom.document_element(doc).and_then(says);
            let root = root.filter(|o| *o != [Overflow::Visible; 2]);
            root.or_else(|| p.dom.body(doc).and_then(says))
        }
    };
    let own = own.unwrap_or_default();
    own.map(|o| !matches!(o, Overflow::Hidden | Overflow::Clip))
}
/// What a finger on an element scrolls that first goes to one side, and in
/// which ways: the innermost pane with something left there. The sides are left,
/// right, up and down.
pub fn under_finger(vm: &mut Vm, n: NodeId, side: usize) -> Option<(Pane, [bool; 2])> {
    let axis = side / 2 % 2;
    let mut found = None;
    outwards(vm, n, |vm, pane, goes| {
        let p = page(vm);
        let hands = by_hand(p, pane);
        if !goes[axis] || !hands[axis] {
            return false;
        }
        let Some(room) = room(p, pane) else {
            return false;
        };
        let at = position(p, pane);
        let (at, (low, high)) = ([at.0, at.1][axis], room[axis]);
        let left = if side % 2 == 0 { at - low } else { high - at };
        if left >= 0.5 {
            found = Some((pane, hands));
        }
        left >= 0.5
    });
    found
}
/// How far a key scrolls something.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Stride {
    /// So many dots.
    Dots(f64),
    /// So many times as much as is seen, but for a little that stays in sight.
    Views(f64),
    /// To the beginning, or to the end.
    ToEnd(bool),
}
/// The same for a key that nothing on the page has a use for: `axis` is 0 for
/// one that scrolls across and 1 for one that scrolls down.
pub fn by_key(vm: &mut Vm, n: NodeId, axis: usize, stride: Stride) {
    outwards(vm, n, |vm, pane, goes| {
        if !goes[axis] {
            return false;
        }
        // Keys that come fast add up, before the first has done its work.
        let now = position(page(vm), pane);
        let mut to = now;
        if axis == 0 {
            to.0 = glide::bound_for(page(vm), pane).0;
        } else {
            to.1 = glide::bound_for(page(vm), pane).1;
        }
        let by = match stride {
            Stride::Dots(by) => by,
            Stride::Views(many) => {
                let all = room_of(page(vm), pane)[axis];
                let ends = [[SIDES[3], SIDES[1]], [SIDES[0], SIDES[2]]][axis];
                let kept: f64 = snap::holder(page(vm), pane).map_or(0.0, |h| {
                    let pad = |s| length(vm, h, &format!("scroll-padding-{s}"), all);
                    ends.map(pad).iter().sum()
                });
                many * (all * 0.875 - kept).max(all * 0.125)
            }
            Stride::ToEnd(last) => match room(page(vm), pane) {
                Some(r) if last => r[axis].1 - [now.0, now.1][axis],
                Some(r) => r[axis].0 - [now.0, now.1][axis],
                None => 0.0,
            },
        };
        if matches!(stride, Stride::ToEnd(_)) {
            to = now;
        }
        *(if axis == 0 { &mut to.0 } else { &mut to.1 }) += by;
        let how = match stride {
            Stride::Dots(_) => Going::By,
            Stride::Views(_) => Going::Page,
            Stride::ToEnd(_) => Going::To,
        };
        go_as(vm, pane, to, how, Pace::Smooth)
    });
}
/// Has the innermost pane around an element scroll, or the next one out for as
/// long as `scrolls` says that there was nothing to scroll. It is told which
/// ways are open: a pane can keep what is around it from going on for it.
fn outwards(vm: &mut Vm, n: NodeId, mut scrolls: impl FnMut(&mut Vm, Pane, [bool; 2]) -> bool) {
    layout::refresh_for_script(vm);
    let mut goes = [true; 2];
    let mut at = Some(n);
    while let Some(e) = at {
        let p = page(vm);
        let doc = p.dom.node(e).doc;
        let pane = match p.dom.document_element(doc) == Some(e) {
            true => Pane::Window(doc),
            false => Pane::Element(e),
        };
        if scrolls(vm, pane, goes) {
            return;
        }
        let keeps = keeps_rest(vm, e, pane);
        goes = [goes[0] && !keeps[0], goes[1] && !keeps[1]];
        if goes == [false; 2] {
            return;
        }
        let p = page(vm);
        at = crate::focus::flat_parent(p, e)
            .filter(|&u| p.dom.is_element(u))
            .or_else(|| crate::frame::around(p, doc));
    }
}
/// Whether `overscroll-behavior` has what is around a pane stay where it is
/// once the pane is at its end, across and down. It counts only in the
/// directions that the pane is made to scroll in.
fn keeps_rest(vm: &mut Vm, e: NodeId, pane: Pane) -> [bool; 2] {
    let scrolls = match pane {
        Pane::Window(_) => [true; 2],
        Pane::Element(_) => {
            let own = page(vm).part_ref::<Boxes>().and_then(|b| b.dress(e));
            own.map_or([false; 2], |d| d.look.overflow.map(Overflow::scrolls))
        }
    };
    let names = ["overscroll-behavior-x", "overscroll-behavior-y"];
    let mut says =
        |i: usize| scrolls[i] && !matches!(&*crate::css::value(vm, e, names[i]), "auto" | "chain");
    [says(0), says(1)]
}
/// How large all of the page is, as far as anybody knows.
pub fn page_size(p: &mut Page) -> (f64, f64) {
    let told = p.part::<Ui>().page_size;
    let root = p.dom.document_element(p.main_doc());
    if !super::is_on(p) {
        return told;
    }
    let b = std::mem::take(p.part::<Boxes>());
    let r = root.map_or([0.0; 4], |r| b.reach(p, r));
    *p.part::<Boxes>() = b;
    (told.0.max(r[2] - r[0]), told.1.max(r[3] - r[1]))
}
