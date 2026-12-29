//! Keeps what somebody reads in its place while the page above it grows.
//!
//! Pictures and fonts come long after the text, and what they take pushes the
//! rest down. How far a page is scrolled says nothing about what is read there
//! then. So the element at the top of what is seen is remembered before each
//! new layout, and afterwards the page is scrolled by as much as it has moved.
//! Whoever came by an address that points into the page is brought there again
//! until they go on by themselves.

use crate::ask::{Ask, Asked};
use crate::boxes::glide::{self, Pace};
use crate::boxes::scroll::{into_view, room_of, Pane, Rest};
use crate::boxes::Boxes;
use crate::location::passage::Place;
use crate::page::{page, Page, Part};
use crate::ui::Ui;
use kobo_dom::NodeId;
use kobo_flow::style::{Overflow, Position};
use kobo_js::Vm;
use std::any::Any;

/// So many elements are looked at to find the one at the top.
const LOOKS: u32 = 2_000;

#[derive(Default)]
pub struct Keeping {
    /// What the address points to, as long as nobody has scrolled since.
    aim: Option<NodeId>,
    /// The words in it that the address asked for, if it did.
    passage: Option<(Place, Place)>,
    /// The element at the top, and how far below the edge it begins.
    held: Option<(NodeId, f64)>,
    /// Where the page is scrolled to since the program last asked.
    moved: Option<f64>,
    /// Nothing was found that could be kept in its place since then.
    lost: bool,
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
        self.held = self.held.filter(|h| !gone(h.0));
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
    let k = p.part::<Keeping>();
    if !k.busy {
        (k.aim, k.held) = (None, None);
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

/// To be called before the boxes change.
pub fn before(p: &mut Page) {
    let k = p.part_ref::<Keeping>();
    if k.is_some_and(|k| k.busy || k.held.is_some() || k.aim.is_some()) {
        return;
    }
    if p.part_ref::<Ui>().is_none_or(|u| u.scroll.1 <= 0.0) {
        return;
    }
    let held = at_the_top(p);
    let k = p.part::<Keeping>();
    k.lost |= held.is_none();
    k.held = held;
}
/// And when all of them are in their places again.
pub fn after(vm: &mut Vm) {
    let Some(k) = page(vm).part_ref::<Keeping>().filter(|k| !k.busy) else {
        return;
    };
    if let Some(n) = k.aim {
        aim_again(vm, n);
        return;
    }
    let Some((n, down)) = page(vm).part::<Keeping>().held.take() else {
        return;
    };
    let p = page(vm);
    let now = p.part_ref::<Boxes>().filter(|b| b.has_box(n));
    let Some(now) = now.and_then(|b| b.border(p, n)).map(|r| r.y) else {
        p.part::<Keeping>().lost = true;
        return;
    };
    // What the page does not want to go by leaves all where it is.
    let all: Vec<NodeId> = [n].into_iter().chain(p.dom.ancestors(n)).collect();
    let is_out = |vm: &mut Vm, n| &*crate::css::value(vm, n, "overflow-anchor") == "none";
    if all
        .into_iter()
        .any(|n| page(vm).dom.is_element(n) && is_out(vm, n))
    {
        return;
    }
    let p = page(vm);
    let (x, y) = crate::ui::scrolled(p);
    let to = (y + now - down).max(0.0);
    if (to - y).abs() >= 1.0 {
        p.part::<Keeping>().moved = Some(to);
        while_busy(vm, |vm| crate::ui::scrolled_to(vm, x, to));
        let p = page(vm);
        glide::shift(p, Pane::Window(p.main_doc()), to - y);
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
        // The program is told of it as it takes the new boxes, not later.
        let asked = &mut p.part::<Asked>().0;
        asked.retain(|a| !matches!(a, Ask::Scroll(..)));
        p.part::<Keeping>().moved = Some(now);
    }
}

/// The first element that begins within what is seen, or else the innermost
/// one that goes through all of it.
fn at_the_top(p: &Page) -> Option<(NodeId, f64)> {
    let doc = p.main_doc();
    let b = p.part_ref::<Boxes>()?;
    let high = room_of(p, Pane::Window(doc))[1];
    let mut looks = LOOKS;
    let mut best = None;
    let mut within = p.dom.body(doc)?;
    'down: loop {
        // What has no box of its own may still have some in it.
        let mut row: Vec<NodeId> = p.dom.child_elements(within).collect();
        row.reverse();
        while let Some(n) = row.pop() {
            looks = looks.checked_sub(1)?;
            let Some(look) = b.dress(n).filter(|d| !d.no_anchor).map(|d| &d.look) else {
                continue;
            };
            if !b.has_box(n) {
                let inside = row.len();
                row.extend(p.dom.child_elements(n));
                row[inside..].reverse();
                continue;
            }
            // These do not move with the text.
            let own = [Position::Absolute, Position::Fixed, Position::Sticky];
            if own.contains(&look.position) {
                continue;
            }
            let Some(r) = b.border(p, n) else { continue };
            if r.height <= 0.0 || r.y + r.height <= 0.0 || r.y >= high {
                continue;
            }
            if r.y >= 0.0 {
                return Some((n, r.y));
            }
            best = Some((n, r.y));
            if look
                .overflow
                .iter()
                .any(|o| *o != Overflow::Visible && o.scrolls())
            {
                return best;
            }
            within = n;
            continue 'down;
        }
        return best;
    }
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
}
