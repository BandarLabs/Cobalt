//! Keeps what somebody reads in its place while the page above it grows.
//!
//! Pictures and fonts come long after the text, and what they take pushes the
//! rest down. How far a page is scrolled says nothing about what is read there
//! then. So the element at the top of what is seen is remembered before each
//! new layout, and afterwards the page is scrolled by as much as it has moved.
//! The same goes for all that is scrolled within the page.
//! Whoever came by an address that points into the page is brought there again
//! until they go on by themselves.

use crate::ask::{Ask, Asked};
use crate::boxes::glide::{self, Pace};
use crate::boxes::look::Turn;
use crate::boxes::scroll::{self, into_view, room_of, Pane, Rest};
use crate::boxes::{flat_kids, Boxes};
use crate::location::passage::Place;
use crate::page::{page, Page, Part};
use kobo_dom::NodeId;
use kobo_flow::style::{Display, Look, Position};
use kobo_js::Vm;
use std::any::Any;
use std::rc::Rc;

/// So many elements are looked at to find the one at the top.
const LOOKS: u32 = 2_000;
/// So many panes within the page are kept in their places.
const PANES: usize = 8;
/// So many of those that were scrolled are remembered.
const BEGUN: usize = 1_000;

/// What is at the top of a pane, before the boxes change.
struct Held {
    pane: Pane,
    n: NodeId,
    way: Way,
    /// How far its first edge is from that of the pane.
    at: f64,
    /// It and what is around it up to the pane, with what they looked like.
    around: Vec<(NodeId, Rc<Look>, Option<Rc<Turn>>)>,
}

#[derive(Default)]
pub struct Keeping {
    /// What the address points to, as long as nobody has scrolled since.
    aim: Option<NodeId>,
    /// The words in it that the address asked for, if it did.
    passage: Option<(Place, Place)>,
    /// What is at the top of the panes that are scrolled.
    held: Vec<Held>,
    /// Where the page is scrolled to since the program last asked.
    moved: Option<f64>,
    /// Nothing was found that could be kept in its place since then.
    lost: bool,
    /// Panes that somebody has scrolled: they no longer begin where the styles
    /// say.
    begun: Vec<NodeId>,
    busy: bool,
}
impl Part for Keeping {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn freed(&mut self, gone: &dyn Fn(NodeId) -> bool) {
        self.aim = self.aim.filter(|&n| !gone(n));
        self.passage = self.passage.filter(|p| !gone(p.0 .0) && !gone(p.1 .0));
        self.held
            .retain(|h| !h.around.iter().any(|a| gone(a.0)) && !gone(h.n));
        self.begun.retain(|&n| !gone(n));
    }
}

impl Keeping {
    fn has_begun(&mut self, n: NodeId) {
        if !self.begun.contains(&n) && self.begun.len() < BEGUN {
            self.begun.push(n);
        }
    }
}
fn node_of(pane: Pane) -> NodeId {
    match pane {
        Pane::Window(n) | Pane::Element(n) => n,
    }
}

/// Somebody has been brought to this element by an address.
pub fn aim(p: &mut Page, n: NodeId) {
    let k = p.part::<Keeping>();
    (k.aim, k.passage) = (Some(n), None);
}
/// The same for some words in an element.
pub fn aim_at_passage(p: &mut Page, n: NodeId, words: (Place, Place)) {
    let k = p.part::<Keeping>();
    (k.aim, k.passage) = (Some(n), Some(words));
}
/// Has the page scrolled without forgetting what is kept in its place.
pub fn while_busy<R>(vm: &mut Vm, run: impl FnOnce(&mut Vm) -> R) -> R {
    let was = std::mem::replace(&mut page(vm).part::<Keeping>().busy, true);
    let out = run(vm);
    page(vm).part::<Keeping>().busy = was;
    out
}
/// The page was scrolled by its reader or by a script.
pub fn let_go(p: &mut Page) {
    let doc = p.main_doc();
    let k = p.part::<Keeping>();
    if !k.busy {
        k.aim = None;
        k.held.clear();
        k.has_begun(doc);
    }
}
/// How far down the page is now, if that has changed to keep the place.
pub fn moved(p: &mut Page) -> Option<f64> {
    p.part::<Keeping>().moved.take()
}
/// Whether the page was laid out anew while nobody knew what was read there.
pub fn is_lost(p: &mut Page) -> bool {
    std::mem::take(&mut p.part::<Keeping>().lost)
}

/// The same for something else that is scrolled.
pub fn let_go_in(p: &mut Page, pane: Pane) {
    let k = p.part::<Keeping>();
    if !k.busy {
        k.held.retain(|h| h.pane != pane);
        k.has_begun(node_of(pane));
    }
}

/// To be called before the boxes change.
pub fn before(vm: &mut Vm) {
    let all = to_hold(page(vm));
    let kept = all.into_iter().map(|pane| {
        // What is behind the edge of a pane is not read.
        let n = scroll::holder(page(vm), pane);
        let size = room_of(page(vm), pane);
        let all = ["top", "right", "bottom", "left"];
        let side = |(i, s): (usize, &str)| match n {
            Some(n) => scroll::length(vm, n, &format!("scroll-padding-{s}"), size[1 - i % 2]),
            None => 0.0,
        };
        let sides: Vec<f64> = all.into_iter().enumerate().map(side).collect();
        (pane, [sides[0], sides[1], sides[2], sides[3]])
    });
    let kept = kept.collect();
    hold(page(vm), kept);
}
/// The same where no script runs that could tell more of the styles.
pub fn before_fonts(p: &mut Page) {
    let all = to_hold(p).into_iter().map(|pane| (pane, [0.0; 4]));
    let all = all.collect();
    hold(p, all);
}
/// What is scrolled down now, inner panes first.
fn to_hold(p: &Page) -> Vec<Pane> {
    let k = p.part_ref::<Keeping>();
    if k.is_some_and(|k| k.busy || !k.held.is_empty()) {
        return Vec::new();
    }
    let Some(b) = p.part_ref::<Boxes>() else {
        return Vec::new();
    };
    let mut all = b.scrolled_panes(p);
    all.truncate(PANES);
    if k.is_none_or(|k| k.aim.is_none()) {
        all.push(Pane::Window(p.main_doc()));
    }
    all.retain(|&pane| {
        let at = scroll::position(p, pane);
        match Way::of(p, pane) {
            Way::Down => at.1 != 0.0,
            Way::Right | Way::Left => at.0 != 0.0,
        }
    });
    all
}
fn hold(p: &mut Page, all: Vec<(Pane, [f64; 4])>) {
    if all.is_empty() {
        return;
    }
    let own = Pane::Window(p.main_doc());
    for (pane, kept) in all {
        let held = at_the_top(p, pane, kept);
        let k = p.part::<Keeping>();
        k.lost |= held.is_none() && pane == own;
        k.held.extend(held);
    }
    // Only what leaves its line from here on counts.
    p.part::<Boxes>().shifted.clear();
}
/// And when all of them are in their places again.
pub fn after(vm: &mut Vm) {
    let p = page(vm);
    // Nothing has been scrolled yet where nothing is kept.
    if p.part_ref::<Keeping>().is_none() && p.part::<Boxes>().begins.is_empty() {
        return;
    }
    let k = p.part::<Keeping>();
    if k.busy {
        return;
    }
    let aim = k.aim;
    let held = std::mem::take(&mut page(vm).part::<Keeping>().held);
    let shifted = std::mem::take(&mut page(vm).part::<Boxes>().shifted);
    for h in held {
        keep(vm, &h, &shifted);
    }
    begin(vm, aim.is_some());
    if let Some(n) = aim {
        aim_again(vm, n);
    }
}
/// Brings all that nobody has scrolled yet to where the styles have it begin.
fn begin(vm: &mut Vm, has_aim: bool) {
    let p = page(vm);
    if p.part::<Boxes>().begins.is_empty() {
        return;
    }
    let begins = std::mem::take(&mut p.part::<Boxes>().begins);
    let b = p.part_ref::<Boxes>();
    let is_one = |n: &NodeId| b.is_some_and(|b| b.dress(*n).is_some_and(|d| d.begins));
    let mut all: Vec<NodeId> = begins.into_iter().filter(is_one).collect();
    let kept = all.iter().copied().collect();
    p.part::<Boxes>().begins = kept;
    all.retain(|&n| p.dom.node(n).connected);
    all.sort_by(|&a, &b| p.dom.order(a, b));
    let own = Pane::Window(p.main_doc());
    // The first one in each is what counts.
    let mut done: Vec<Pane> = Vec::new();
    for n in all.into_iter().take(PANES) {
        let p = page(vm);
        let Some(pane) = scroll::pane_around(p, n).filter(|a| !done.contains(a)) else {
            continue;
        };
        done.push(pane);
        let k = p.part::<Keeping>();
        if k.begun.contains(&node_of(pane)) || (has_aim && pane == own) {
            continue;
        }
        let old = scroll::position(p, own);
        let rest = [Rest::Start, Rest::Start];
        while_busy(vm, |vm| into_view(vm, n, rest, true, Pace::AtOnce));
        let p = page(vm);
        let now = scroll::position(p, own);
        if pane == own && (now.1 - old.1).abs() >= 1.0 {
            tell(p, now.1);
        }
    }
}
/// The program is told of it as it takes the new boxes, not later.
fn tell(p: &mut Page, down: f64) {
    let asked = &mut p.part::<Asked>().0;
    asked.retain(|a| !matches!(a, Ask::Scroll(..)));
    p.part::<Keeping>().moved = Some(down);
}
/// Scrolls one pane by as much as what is held in it has moved.
fn keep(vm: &mut Vm, h: &Held, shifted: &[NodeId]) {
    let p = page(vm);
    let own = Pane::Window(p.main_doc());
    let now = p
        .part_ref::<Boxes>()
        .and_then(|b| h.way.edge(p, b, h.pane, h.n));
    let Some(now) = now else {
        p.part::<Keeping>().lost |= h.pane == own;
        return;
    };
    if (now - h.at).abs() < 0.02 {
        return;
    }
    // A page that places something around it otherwise means it to move.
    let is_same = |(n, look, turn): &(NodeId, Rc<Look>, Option<Rc<Turn>>)| {
        let now = p.part_ref::<Boxes>().and_then(|b| b.dress(*n));
        now.is_some_and(|d| stands_alike(look, &d.look) && *turn == d.turn)
    };
    if !h.around.iter().all(is_same) || shifted.iter().any(|&n| is_within(p, n, h.pane)) {
        return;
    }
    // What the page does not want to go by leaves all where it is.
    let all: Vec<NodeId> = [h.n]
        .into_iter()
        .filter(|&n| p.dom.is_element(n))
        .chain(h.around.iter().map(|a| a.0))
        .collect();
    if all
        .into_iter()
        .any(|n| &*crate::css::value(vm, n, "overflow-anchor") == "none")
    {
        return;
    }
    let p = page(vm);
    let (x, y) = scroll::position(p, h.pane);
    let by = now - h.at;
    if h.way != Way::Down {
        while_busy(vm, |vm| scroll::put(vm, h.pane, (x + by, y)));
        return;
    }
    if h.pane != own {
        while_busy(vm, |vm| scroll::put(vm, h.pane, (x, y + by)));
        glide::shift(page(vm), h.pane, by);
        return;
    }
    let to = (y + by).max(y.min(0.0));
    // The program goes by whole dots.
    if (to - y).abs() >= 1.0 || to.round() != y.round() {
        p.part::<Keeping>().moved = Some(to);
    }
    while_busy(vm, |vm| crate::ui::scrolled_to(vm, x, to));
    glide::shift(page(vm), own, to - y);
}
/// Whether two looks put a box in the same place and give it the same room.
fn stands_alike(a: &Look, b: &Look) -> bool {
    (a.position, a.margin, a.padding, a.inset) == (b.position, b.margin, b.padding, b.inset)
        && (a.size, a.min, a.max) == (b.size, b.min, b.max)
}
fn is_within(p: &Page, n: NodeId, pane: Pane) -> bool {
    match pane {
        Pane::Window(doc) => p.dom.node(n).doc == doc,
        Pane::Element(e) => p.dom.ancestors(n).any(|a| a == e),
    }
}
fn aim_again(vm: &mut Vm, n: NodeId) {
    let old = crate::ui::scrolled(page(vm)).1;
    // One that is still on its way there goes on.
    let pane = Pane::Window(page(vm).main_doc());
    let pace = match glide::is_on(page(vm), pane) {
        true => Pace::Smooth,
        false => Pace::AtOnce,
    };
    let rest = [Rest::Nearest, Rest::Start];
    let words = page(vm).part::<Keeping>().passage;
    while_busy(vm, |vm| match words {
        Some(words) => crate::location::passage_into_view(vm, words, pace),
        None => into_view(vm, n, rest, false, pace),
    });
    let p = page(vm);
    let now = crate::ui::scrolled(p).1;
    if (now - old).abs() >= 1.0 {
        tell(p, now);
    }
}

/// Which way what is in a pane follows on each other.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Way {
    Down,
    Right,
    Left,
}
impl Way {
    fn of(p: &Page, pane: Pane) -> Way {
        let first = match pane {
            Pane::Window(doc) => p.dom.body(doc),
            Pane::Element(n) => Some(n),
        };
        let all = [first, scroll::holder(p, pane)].into_iter().flatten();
        let b = p.part_ref::<Boxes>();
        let mode = b.and_then(|b| all.into_iter().find_map(|n| b.dress(n)));
        match mode.map(|d| d.look.mode) {
            Some(m) if m.vertical && m.from_right => Way::Left,
            Some(m) if m.vertical => Way::Right,
            _ => Way::Down,
        }
    }
    /// How far the first edge of something is from that of its pane.
    fn edge(self, p: &Page, b: &Boxes, pane: Pane, n: NodeId) -> Option<f64> {
        let r = b.border(p, n).filter(|_| b.has_box(n))?;
        let [x, y, w, _] = view(p, b, pane)?;
        Some(match self {
            Way::Down => r.y - y,
            Way::Right => r.x - x,
            Way::Left => r.x + r.width - x - w,
        })
    }
}
/// Where one sees into a pane, in its window.
fn view(p: &Page, b: &Boxes, pane: Pane) -> Option<[f64; 4]> {
    match pane {
        Pane::Window(_) => {
            let [w, h] = room_of(p, pane);
            Some([0.0, 0.0, w, h])
        }
        Pane::Element(e) => scroll::view_in(b, p, e),
    }
}
/// The first thing that is wholly seen in a pane, or else the innermost one of
/// which a part is.
fn at_the_top(p: &Page, pane: Pane, kept: [f64; 4]) -> Option<Held> {
    let b = p.part_ref::<Boxes>()?;
    let [x, y, w, h] = view(p, b, pane)?;
    let (left, top) = (x + kept[3], y + kept[0]);
    let (right, bottom) = (x + w - kept[1], y + h - kept[2]);
    let first = match pane {
        Pane::Window(doc) => p.dom.body(doc)?,
        Pane::Element(n) => n,
    };
    let is_against = |n: NodeId| b.dress(n).is_some_and(|d| d.no_anchor);
    if is_against(first) || scroll::holder(p, pane).is_some_and(is_against) {
        return None;
    }
    let mut looks = LOOKS;
    let mut best = None;
    let mut within = first;
    'down: loop {
        let mut row = flat_kids(&p.dom, within);
        row.reverse();
        while let Some(n) = row.pop() {
            looks = looks.checked_sub(1)?;
            let is_text = p.dom.is_text(n);
            let look = b.dress(n).filter(|d| !d.no_anchor).map(|d| &d.look);
            if !is_text {
                let Some(look) = look else { continue };
                // What has no box of its own may still have some in it, and one
                // along lines is only as much as they are.
                let is_along = look.display == Display::Inline
                    && !look.is_out()
                    && !look.floats()
                    && p.dom.child_elements(n).next().is_some();
                if !b.has_box(n) || is_along {
                    let inside = row.len();
                    row.extend(flat_kids(&p.dom, n));
                    row[inside..].reverse();
                    continue;
                }
                // These do not move with the rest.
                let stays = look.position == Position::Sticky
                    || (look.is_out() && !b.panes_around(p, n).contains(&pane));
                if stays {
                    continue;
                }
            } else if !b.has_box(n) {
                continue;
            }
            let r = match is_text {
                true => b.border(p, n),
                false => b.extent(p, n),
            };
            let Some(r) = r.filter(|r| r.width > 0.0 && r.height > 0.0) else {
                continue;
            };
            let (end_x, end_y) = (r.x + r.width, r.y + r.height);
            if end_x <= left || end_y <= top || r.x >= right || r.y >= bottom {
                continue;
            }
            best = Some(n);
            let is_whole = r.x >= left && r.y >= top && end_x <= right && end_y <= bottom;
            let is_pane = look.is_some_and(|l| l.overflow.iter().any(|o| o.scrolls()));
            if is_text || is_whole || is_pane {
                break 'down;
            }
            within = n;
            continue 'down;
        }
        break;
    }
    let n = best?;
    let way = Way::of(p, pane);
    let end = scroll::holder(p, pane);
    let mut around = Vec::new();
    for a in std::iter::once(n).chain(p.dom.ancestors(n)) {
        if let Some(d) = b.dress(a) {
            around.push((a, d.look.clone(), d.turn.clone()));
        }
        if Some(a) == end {
            break;
        }
    }
    Some(Held {
        pane,
        n,
        way,
        at: way.edge(p, b, pane, n)?,
        around,
    })
}

#[cfg(test)]
mod tests {
    use crate::live::LivePage;
    use std::rc::Rc;

    fn laid_out(html: &str) -> LivePage {
        let options = crate::Options {
            fonts: Some(Rc::new(kobo_flow::Average)),
            ..crate::Options::default()
        };
        let mut p = LivePage::new(
            "https://a.example/",
            options,
            Box::new(crate::net::Offline::default()),
        );
        p.read(html);
        p.end();
        _ = p.lay_out();
        p
    }

    const PAGE: &str = "<body style='margin:0'><div id=top style='height:100px'></div>
        <main><p id=a style='margin:0;height:400px'></p><p id=b style='margin:0;height:400px'></p>
        <p id=c style='margin:0;height:4000px'></p></main>";

    #[test]
    fn what_a_page_does_not_want_to_go_by_does_not_keep_the_place() {
        let mut p = laid_out(PAGE);
        p.eval("document.querySelector('main').style.overflowAnchor = 'none'")
            .unwrap();
        p.scrolled_to(0.0, 450.0);
        _ = p.lay_out();
        p.eval("document.getElementById('top').style.height = '350px'")
            .unwrap();
        _ = p.lay_out();
        assert_eq!(p.moved_to(), None);
    }
    #[test]
    fn a_box_keeps_the_place_though_what_is_in_it_may_not() {
        let mut p = laid_out(&PAGE.replace("<p id=b", "<p style='overflow-anchor:none' id=b"));
        p.scrolled_to(0.0, 550.0);
        _ = p.lay_out();
        p.eval("document.getElementById('top').style.height = '350px'")
            .unwrap();
        _ = p.lay_out();
        assert_eq!(p.moved_to(), Some(800.0));
    }
    #[test]
    fn what_is_read_stays_in_its_place_as_something_above_it_grows() {
        let mut p = laid_out(PAGE);
        p.scrolled_to(0.0, 450.0);
        _ = p.lay_out();
        assert_eq!(p.moved_to(), None);
        p.eval("document.getElementById('top').style.height = '350px'")
            .unwrap();
        _ = p.lay_out();
        assert_eq!(p.moved_to(), Some(700.0));
        assert_eq!(p.moved_to(), None);
        assert_eq!(p.eval("scrollY").unwrap(), "700");
        // What grows below it moves nothing, nor does anything at the top.
        p.eval("document.getElementById('c').style.height = '9000px'")
            .unwrap();
        _ = p.lay_out();
        assert_eq!(p.moved_to(), None);
        p.scrolled_to(0.0, 0.0);
        p.eval("document.getElementById('top').style.height = '90px'")
            .unwrap();
        _ = p.lay_out();
        assert_eq!(p.moved_to(), None);
    }

    #[test]
    fn an_element_that_goes_away_leaves_its_reader_where_they_are() {
        let mut p = laid_out(PAGE);
        p.scrolled_to(0.0, 520.0);
        p.eval("document.querySelector('main').remove()").unwrap();
        _ = p.lay_out();
        assert_eq!(p.moved_to(), None);
    }

    #[test]
    fn an_address_leads_to_its_place_until_somebody_goes_on_from_there() {
        let mut p = laid_out(PAGE);
        p.eval("location.hash = 'b'").unwrap();
        _ = p.lay_out();
        assert_eq!(p.eval("scrollY").unwrap(), "500");
        p.eval("document.getElementById('a').style.height = '1000px'")
            .unwrap();
        _ = p.lay_out();
        assert_eq!(p.moved_to(), Some(1100.0));
        // The reader has turned a page.
        p.scrolled_to(0.0, 1700.0);
        p.eval("document.getElementById('b').style.height = '500px'")
            .unwrap();
        _ = p.lay_out();
        assert_eq!(p.eval("scrollY").unwrap(), "1800");
    }

    const PANE: &str = "<body style='margin:0'><div id=pane style='height:200px;overflow:auto'>
        <div id=top style='height:100px'></div><main id=main><p id=a style='margin:0;height:400px'></p>
        <p id=b style='margin:0;height:2000px'></p></main></div>";
    fn run(p: &mut LivePage, script: &str) -> String {
        p.eval(script).unwrap()
    }

    #[test]
    fn a_pane_within_the_page_keeps_its_place_as_well() {
        let mut p = laid_out(PANE);
        assert_eq!(run(&mut p, "pane.scrollTop = 450; pane.scrollTop"), "450");
        let grown = "document.getElementById('top').style.height = '350px'; pane.scrollTop";
        assert_eq!(run(&mut p, grown), "700");
        let shrunk = "document.getElementById('top').style.height = '20px'; pane.scrollTop";
        assert_eq!(run(&mut p, shrunk), "370");
        // Nothing is kept where it begins.
        let first = "pane.scrollTop = 0;
            document.getElementById('top').style.height = '90px'; pane.scrollTop";
        assert_eq!(run(&mut p, first), "0");
    }
    #[test]
    fn a_pane_that_does_not_want_it_stays_where_it_was_scrolled_to() {
        let mut p = laid_out(&PANE.replace("overflow:auto", "overflow:auto;overflow-anchor:none"));
        let grown = "pane.scrollTop = 450;
            document.getElementById('top').style.height = '350px'; pane.scrollTop";
        assert_eq!(run(&mut p, grown), "450");
    }
    #[test]
    fn what_the_page_moves_by_the_styles_around_it_does_not_take_the_reader_along() {
        let mut p = laid_out(PANE);
        let moved = "pane.scrollTop = 450; main.style.paddingTop = '70px'; pane.scrollTop";
        assert_eq!(run(&mut p, moved), "450");
        // Its colour moves nothing, and does not stand in the way.
        let both = "main.style.color = 'red';
            document.getElementById('top').style.height = '150px'; pane.scrollTop";
        assert_eq!(run(&mut p, both), "500");
        // Nor is one followed as something leaves the line of the others.
        let out = "document.getElementById('top').style.position = 'absolute'; pane.scrollTop";
        assert_eq!(run(&mut p, out), "500");
    }
    #[test]
    fn a_pane_begins_where_its_styles_say_until_somebody_scrolls_it() {
        let html = PANE.replace(
            "<p id=b style='",
            "<p id=b style='scroll-initial-target:nearest;",
        );
        let mut p = laid_out(&html);
        assert_eq!(run(&mut p, "pane.scrollTop"), "500");
        let grown = "document.getElementById('top').style.height = '150px'; pane.scrollTop";
        assert_eq!(run(&mut p, grown), "550");
        let gone = "pane.scrollTop = 0; b.style.height = '1500px'; pane.scrollTop";
        assert_eq!(run(&mut p, gone), "0");
    }
    #[test]
    fn a_page_that_goes_to_the_left_scrolls_only_that_way() {
        let mut p = laid_out(
            "<html dir=rtl><body style='margin:0'><div style='width:3000px;height:10px'></div>",
        );
        let there = "scrollTo(-240, 0); const at = scrollX; scrollTo(240, 0); at + ' ' + scrollX";
        assert_eq!(run(&mut p, there), "-240 0");
    }
    #[test]
    fn a_page_whose_body_goes_to_the_left_scrolls_that_way_too() {
        let mut p = laid_out(
            "<body style='margin:0;direction:rtl'><div style='width:3000px;height:10px'></div>",
        );
        let there = "scrollTo(-240, 0); const at = scrollX; scrollTo(240, 0); at + ' ' + scrollX";
        assert_eq!(run(&mut p, there), "-240 0");
    }
}
