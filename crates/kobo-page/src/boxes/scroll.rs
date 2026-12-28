//! Scrolling: of the window, of a frame, and of elements with more in them
//! than they show.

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
use kobo_flow::PAGE;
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
    let is_old = p
        .dom
        .document(doc)
        .is_some_and(|d| d.quirks == kobo_dom::Quirks::Quirks);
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
fn room(p: &mut Page, pane: Pane) -> Option<[(f64, f64); 2]> {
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
                let r = self.reach(p, root);
                let [w, h] = self.docs.get(&doc)?.flow.view().map(f64::from);
                Some([(0.0, (r[2] - w).max(0.0)), (0.0, (r[3] - h).max(0.0))])
            }
            Pane::Element(n) => {
                let look = self.dress(n)?.look.clone();
                if !look.overflow.iter().any(|o| o.scrolls()) || self.is_plain_inline(p, n) {
                    return None;
                }
                let r = self.reach(p, n);
                let [_, _, w, h] = self.client(p, n);
                Some([
                    (r[0].min(0.0), (r[2] - w).max(0.0)),
                    (r[1].min(0.0), (r[3] - h).max(0.0)),
                ])
            }
        }
    }
    /// After a new layout nothing is scrolled further than there is something.
    pub(super) fn hold(&mut self, p: &Page) {
        let all: Vec<NodeId> = self.scrolls.keys().copied().collect();
        for n in all {
            let is_root = p.dom.document_element(p.dom.node(n).doc) == Some(n);
            let pane = match is_root {
                true => Pane::Window(p.dom.node(n).doc),
                // A list that is closed for a while is to open where it was.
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
            if new != old && self.has_box(n) {
                self.scrolled.push(n);
            }
        }
    }
}
/// Scrolls to a place, as far as that goes. True if anything has moved.
pub fn go(vm: &mut Vm, pane: Pane, to: (f64, f64)) -> bool {
    layout::refresh_for_script(vm);
    let p = page(vm);
    let Some([x, y]) = room(p, pane) else {
        return false;
    };
    // Whole dots, as a screen has them.
    let fit = |v: f64, (low, high): (f64, f64)| match v.is_finite() {
        true => v.max(low).min(high),
        false => 0.0,
    };
    let mut to = (fit(to.0, x), fit(to.1, y));
    if let Pane::Element(n) = pane {
        if to != position(p, pane) {
            to = snapped(vm, n, to);
            to = (fit(to.0, x), fit(to.1, y));
        }
    }
    let p = page(vm);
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
/// Scrolls by so much, which styles may ask about.
pub fn go_by(vm: &mut Vm, pane: Pane, (x, y): (f64, f64)) -> bool {
    layout::refresh_for_script(vm);
    let from = position(page(vm), pane);
    let has_moved = go(vm, pane, (from.0 + x, from.1 + y));
    let to = position(page(vm), pane);
    went(page(vm), pane, (to.0 - from.0, to.1 - from.1));
    has_moved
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
            let state = |b: &mut Boxes| match scrolls {
                true => b.scrolling(p, n),
                false => Scrolling::default(),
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
            stuck: self.stuck(p, n),
            went: self.went.get(&n).copied().unwrap_or_default(),
            ..Scrolling::default()
        };
        if let Some([x, y]) = self.room(p, pane) {
            let at = match pane {
                Pane::Window(doc) => self.window_scroll(p, doc),
                Pane::Element(n) => self.scrolls.get(&n).copied().unwrap_or_default(),
            };
            let more = |to: f64, from: f64| to - from >= 1.0;
            out.more = [
                more(at.1, y.0),
                more(x.1, at.0),
                more(y.1, at.1),
                more(at.0, x.0),
            ];
        }
        out
    }
}
/// So many of the things in a box are asked whether it stops at them.
const STOPS: usize = 400;
/// The place where a box stops that is nearest to one, by `scroll-snap-type`.
fn snapped(vm: &mut Vm, pane: NodeId, to: (f64, f64)) -> (f64, f64) {
    let kind = crate::css::value(vm, pane, "scroll-snap-type");
    if kind == "none" {
        return to;
    }
    let vertical = matches!(
        crate::css::value(vm, pane, "writing-mode").chars().next(),
        Some('v')
    );
    let on = match kind.split(' ').next().unwrap_or("") {
        "both" => [true, true],
        "x" => [true, false],
        "y" => [false, true],
        "inline" => [!vertical, vertical],
        _ => [vertical, !vertical],
    };
    let p = page(vm);
    let now = position(p, Pane::Element(pane));
    let Some([left, top, w, h]) = p.part_ref::<Boxes>().and_then(|b| view_in(b, p, pane)) else {
        return to;
    };
    let pads = SIDES.map(|s| length(vm, pane, &format!("scroll-padding-{s}"), w.min(h)));
    // What is seen of it that things are brought to, along both ways.
    let seen = [(pads[3], w - pads[1]), (pads[0], h - pads[2])];
    let (to, now) = ([to.0, to.1], [now.0, now.1]);
    let mut best: [Option<f64>; 2] = [None; 2];
    let (mut at, mut count) = (page(vm).dom.following(pane, pane), 0);
    while let Some(n) = at.filter(|_| count < STOPS) {
        count += 1;
        let dom = &page(vm).dom;
        at = dom.following(n, pane);
        if !dom.is_element(n) {
            continue;
        }
        let align = crate::css::value(vm, n, "scroll-snap-align");
        if align == "none" {
            continue;
        }
        let p = page(vm);
        let Some(r) = p.part_ref::<Boxes>().and_then(|b| b.border(p, n)) else {
            continue;
        };
        let more = SIDES.map(|s| length(vm, n, &format!("scroll-margin-{s}"), 0.0));
        // The first word is for the way down the page.
        let mut words = align.split(' ');
        let block = words.next().unwrap_or("none").to_string();
        let along = words.next().unwrap_or(&block).to_string();
        let ways = if vertical {
            [&block, &along]
        } else {
            [&along, &block]
        };
        let parts = [
            (r.x - left - more[3], r.x - left + r.width + more[1]),
            (r.y - top - more[0], r.y - top + r.height + more[2]),
        ];
        for i in 0..2 {
            let ((from, end), (first, last)) = (parts[i], seen[i]);
            let stop = now[i]
                + match &**ways[i] {
                    "start" => from - first,
                    "end" => end - last,
                    "center" => (from + end - first - last) / 2.0,
                    _ => continue,
                };
            if best[i].is_none_or(|b| (stop - to[i]).abs() < (b - to[i]).abs()) {
                best[i] = Some(stop);
            }
        }
    }
    let must = kind.ends_with("mandatory");
    let one = |i: usize| {
        let near = |b: &f64| must || (b - to[i]).abs() < [w, h][i] / 3.0;
        best[i].filter(|b| on[i] && near(b)).unwrap_or(to[i])
    };
    (one(0), one(1))
}
/// What a script gets for having something scrolled: a promise that is kept
/// right away, since nothing glides on this screen.
pub fn done(vm: &mut Vm) -> Value {
    let o = conv::dict(vm, &[("interrupted", Value::FALSE)]);
    crate::streams::resolved(vm, o.into()).into()
}
/// Tells elements that they were scrolled, at the start of a frame.
pub fn tell(vm: &mut Vm) -> Res<()> {
    if page(vm).part_ref::<Boxes>().is_none() {
        return Ok(());
    }
    let mut all = std::mem::take(&mut page(vm).part::<Boxes>().scrolled);
    all.dedup();
    let keep = page(vm).held.len();
    page(vm).held.extend(&all);
    for kind in ["scroll", "scrollend"] {
        for &n in &all {
            let p = page(vm);
            if !p.dom.node(n).connected {
                continue;
            }
            let doc = p.dom.node(n).doc;
            if p.dom.document_element(doc) == Some(n) {
                fire(vm, Target::Node(doc), kind, BUBBLES)?;
            } else {
                fire(vm, Target::Node(n), kind, QUIET)?;
            }
        }
    }
    page(vm).held.truncate(keep);
    Ok(())
}

/// The arguments of `scroll()`, `scrollTo()` and `scrollBy()`, as the place
/// to go to.
pub fn wanted(vm: &mut Vm, c: &Call, old: (f64, f64), by: bool) -> Res<(f64, f64)> {
    let from = if by { old } else { (0.0, 0.0) };
    let mut to = old;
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
        if let Some(v) = conv::member(vm, options, "behavior")? {
            let word = vm.to_text(v)?.to_string();
            if !matches!(&*word, "auto" | "instant" | "smooth") {
                return Err(vm.type_error("There is no such behavior."));
            }
        }
        if let Some(v) = conv::member(vm, options, "left")? {
            to.0 = from.0 + read(vm, v)?;
        }
        if let Some(v) = conv::member(vm, options, "top")? {
            to.1 = from.1 + read(vm, v)?;
        }
    }
    Ok(to)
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
/// The argument of `scrollIntoView()`: along lines and across them, and
/// whether only the nearest thing that scrolls is to do so.
pub fn wanted_rest(vm: &mut Vm, c: &Call) -> Res<([Rest; 2], bool)> {
    let v = c.arg(vm, 0);
    if v.as_object().is_none() {
        let top = c.argc == 0 || v.is_undefined() || v.is_nullish() || vm.truthy(v);
        let across = if top { Rest::Start } else { Rest::End };
        return Ok(([Rest::Nearest, across], false));
    }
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
    Ok((out, only_nearest))
}
const SIDES: [&str; 4] = ["top", "right", "bottom", "left"];
/// A length of an element's style in dots, a share being one of `all`.
fn length(vm: &mut Vm, n: NodeId, name: &str, all: f64) -> f64 {
    let v = crate::css::value(vm, n, name);
    let number = |t: &str| t.trim().parse::<f64>().ok();
    match v.strip_suffix('%') {
        Some(share) => number(share).map_or(0.0, |x| x / 100.0 * all),
        None => v.strip_suffix("px").and_then(number).unwrap_or(0.0),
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
pub fn into_view(vm: &mut Vm, n: NodeId, [along, across]: [Rest; 2], only_nearest: bool) {
    layout::refresh_for_script(vm);
    let p = page(vm);
    let Some(b) = p.part_ref::<Boxes>().filter(|b| b.has_box(n)) else {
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
    let mut at = n;
    let p = page(vm);
    let Some(mut r) = p.part_ref::<Boxes>().and_then(|b| b.border(p, n)) else {
        return;
    };
    loop {
        for pane in panes_around(page(vm), at) {
            match bring_in(vm, r, pane, [x, y], around) {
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
/// What scrolls around an element in its own document, the nearest first.
fn panes_around(p: &Page, n: NodeId) -> Vec<Pane> {
    let mut panes = Vec::new();
    let doc = p.dom.node(n).doc;
    let Some(b) = p.part_ref::<Boxes>() else {
        return panes;
    };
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
/// Where one sees into an element: its padding box in the window.
fn view_in(b: &Boxes, p: &Page, e: NodeId) -> Option<[f64; 4]> {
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
fn bring_in(vm: &mut Vm, r: Rect, pane: Pane, [x, y]: [Rest; 2], around: [f64; 4]) -> Option<Rect> {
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
    go(vm, pane, (at.0 + dx, at.1 + dy));
    let now = position(page(vm), pane);
    let moved = (now.0 - at.0, now.1 - at.1);
    let r = Rect::new(r.x - moved.0, r.y - moved.1, r.width, r.height);
    Some(match pane {
        Pane::Window(_) => r,
        Pane::Element(_) => cut(r, view),
    })
}
/// Scrolls what is under a wheel, or what is around that once it cannot go
/// any further.
pub fn by_wheel(vm: &mut Vm, n: NodeId, by: (f64, f64)) {
    layout::refresh_for_script(vm);
    let mut at = Some(n);
    while let Some(e) = at {
        let p = page(vm);
        let doc = p.dom.node(e).doc;
        let pane = match p.dom.document_element(doc) == Some(e) {
            true => Pane::Window(doc),
            false => Pane::Element(e),
        };
        if go_by(vm, pane, by) {
            return;
        }
        let p = page(vm);
        at = crate::focus::flat_parent(p, e)
            .filter(|&u| p.dom.is_element(u))
            .or_else(|| crate::frame::around(p, doc));
    }
}
/// How large all of the page is, as far as anybody knows.
pub fn page_size(p: &mut Page) -> (f64, f64) {
    let told = p.part::<Ui>().page_size;
    let root = p.dom.document_element(p.main_doc());
    if !super::is_on(p) {
        return told;
    }
    let mut b = std::mem::take(p.part::<Boxes>());
    let r = root.map_or([0.0; 4], |r| b.reach(p, r));
    *p.part::<Boxes>() = b;
    (told.0.max(r[2]), told.1.max(r[3]))
}
