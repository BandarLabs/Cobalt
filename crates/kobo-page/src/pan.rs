//! What a finger that moves over a page does of its own accord: it scrolls what
//! is under it, or moves a slider, unless the page wants to have the finger for
//! itself.
//!
//! A program calls the functions here in the place of those in [`ui`] when the
//! page is to see to that. One that scrolls by itself tells the page with
//! [`ui::pointer_cancel`] that it took the finger away.
//!
//! While a finger scrolls the page still hears of it through touch events, as
//! many pages wait for the end of those, but cannot stop it any more.

use crate::boxes::scroll::{self, Pane};
use crate::boxes::snap;
use crate::focus::flat_ancestors;
use crate::mouse;
use crate::page::{page, Page, Part};
use crate::ui;
use kobo_dom::{ns, NodeId};
use kobo_js::{Res, Vm};
use std::any::Any;

type At = (f64, f64);

/// A finger is broad, and goes so far before it is clear where it wants to.
const SLOP: f64 = 15.0;

/// What `touch-action` leaves to the browser.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Ways {
    /// Scrolling that begins to the left, to the right, up and down.
    to: [bool; 4],
    /// What two fingers do.
    pinch: bool,
}
impl Ways {
    const ALL: Ways = Ways {
        to: [true; 4],
        pinch: true,
    };
    fn read(value: &str) -> Ways {
        if matches!(value, "" | "auto" | "manipulation") {
            return Ways::ALL;
        }
        let has = |word: &str| value.split_ascii_whitespace().any(|w| w == word);
        let (x, y) = (has("pan-x"), has("pan-y"));
        Ways {
            to: [
                x || has("pan-left"),
                x || has("pan-right"),
                y || has("pan-up"),
                y || has("pan-down"),
            ],
            pinch: has("pinch-zoom"),
        }
    }
}
#[derive(Clone, Copy)]
enum Doing {
    /// It has not gone far enough to tell.
    Waiting,
    /// The page has it for itself.
    Given,
    /// It scrolls this, in the ways that are open. Nothing if there is nothing
    /// that would move.
    Scrolling(Option<(Pane, [bool; 2])>),
    Sliding(NodeId),
}
struct Finger {
    id: i32,
    on: NodeId,
    from: At,
    last: At,
    ways: Ways,
    /// A slider it is on, and whether that goes up and down.
    slider: Option<(NodeId, bool)>,
    doing: Doing,
}
#[derive(Default)]
struct Fingers(Vec<Finger>);
impl Part for Fingers {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn nodes(&self) -> Vec<NodeId> {
        let mut out = Vec::new();
        for f in &self.0 {
            out.push(f.on);
            out.extend(f.slider.map(|s| s.0));
            if let Doing::Scrolling(Some((Pane::Window(n) | Pane::Element(n), _))) = f.doing {
                out.push(n);
            }
        }
        out
    }
}
fn finger(vm: &mut Vm, id: i32) -> Option<&mut Finger> {
    let all = &mut page(vm).part::<Fingers>().0;
    all.iter_mut().find(|f| f.id == id)
}

/// Whether `touch-action` counts for an element at all. It does not for text
/// that runs along with what is around it, nor for the rows of a table.
fn is_asked(vm: &mut Vm, n: NodeId) -> bool {
    let shown = crate::css::value(vm, n, "display");
    if shown.starts_with("table-row")
        || shown.starts_with("table-column")
        || matches!(&*shown, "table-header-group" | "table-footer-group")
    {
        return false;
    }
    let e = page(vm).dom.element(n).filter(|_| shown == "inline");
    e.is_none_or(|e| {
        let name = &*e.name.local;
        let is_one = [
            "audio", "canvas", "embed", "iframe", "img", "input", "object", "video",
        ];
        e.name.ns == ns!(html) && is_one.contains(&name) || e.name.ns == ns!(svg)
    })
}
/// What a finger on an element may do. That is up to the element and all that
/// is around it, as far as what it would scroll.
fn ways_on(vm: &mut Vm, n: NodeId) -> Ways {
    crate::layout::refresh_for_script(vm);
    let p = page(vm);
    let around = flat_ancestors(p, n).filter(|&a| p.dom.is_element(a));
    let around: Vec<NodeId> = around.collect();
    let mut ways = Ways::ALL;
    let mut open = [true; 2];
    for e in around {
        let mut own = Ways::read(&crate::css::value(vm, e, "touch-action"));
        if own != Ways::ALL && !is_asked(vm, e) {
            own = Ways::ALL;
        }
        for (i, to) in ways.to.iter_mut().enumerate() {
            *to &= own.to[i] || !open[i / 2];
        }
        ways.pinch &= own.pinch;
        let p = page(vm);
        let scrolls = scroll::by_hand(p, pane_at(p, e));
        open = [open[0] && !scrolls[0], open[1] && !scrolls[1]];
    }
    ways
}
fn pane_at(p: &Page, e: NodeId) -> Pane {
    let doc = p.dom.node(e).doc;
    match p.dom.document_element(doc) == Some(e) {
        true => Pane::Window(doc),
        false => Pane::Element(e),
    }
}

/// A button goes down, or a finger touches the glass.
pub fn pointer_down(vm: &mut Vm, id: i32, button: i32) -> Res<()> {
    // What the page changes when it hears of the finger is for the next one.
    if let Some((Some(on), at)) = ui::finger(vm, id) {
        let ways = ways_on(vm, on);
        let slider = mouse::slider_under(vm, on);
        let all = &mut page(vm).part::<Fingers>().0;
        all.retain(|f| f.id != id);
        all.push(Finger {
            id,
            on,
            from: at,
            last: at,
            ways,
            slider,
            doing: Doing::Waiting,
        });
    }
    ui::pointer_down(vm, id, button)
}
/// The pointer is over `under` now, at a place on the page area.
pub fn pointer_move(vm: &mut Vm, id: i32, under: Option<NodeId>, at: At) -> Res<()> {
    let Some(f) = finger(vm, id) else {
        return ui::pointer_move(vm, id, under, at);
    };
    let by = (at.0 - f.last.0, at.1 - f.last.1);
    f.last = at;
    let (doing, from, ways) = (f.doing, f.from, f.ways);
    if let Doing::Scrolling(pane) = doing {
        scroll_on(vm, pane, ways, by);
        return ui::scrolling_moved(vm, id, at);
    }
    ui::pointer_move(vm, id, under, at)?;
    match doing {
        Doing::Sliding(slider) => mouse::slide_to(vm, slider, at),
        Doing::Waiting => {
            let by = (at.0 - from.0, at.1 - from.1);
            if by.0.hypot(by.1) <= SLOP {
                return Ok(());
            }
            decide(vm, id, by, at)
        }
        _ => Ok(()),
    }
}
/// A finger has gone far enough to tell what it wants.
fn decide(vm: &mut Vm, id: i32, by: At, at: At) -> Res<()> {
    let is_kept = ui::no_tap(vm, id);
    let Some(f) = finger(vm, id) else {
        return Ok(());
    };
    let (on, ways, slider) = (f.on, f.ways, f.slider);
    let across = by.0.abs() > by.1.abs();
    // What is under the finger goes along with it, so the view goes the other
    // way.
    let side = match across {
        true => usize::from(by.0 < 0.0),
        false => 2 + usize::from(by.1 < 0.0),
    };
    let all = &page(vm).part::<Fingers>().0;
    let waiting = all.iter().filter(|f| matches!(f.doing, Doing::Waiting));
    let waiting: Vec<(i32, bool)> = waiting.map(|f| (f.id, f.ways.pinch)).collect();
    if let Some((slider, upright)) = slider.filter(|_| waiting.len() < 2 && !is_kept) {
        if upright != across {
            if let Some(f) = finger(vm, id) {
                f.doing = Doing::Sliding(slider);
            }
            return mouse::slide_to(vm, slider, at);
        }
    }
    let may = !is_kept
        && match waiting.len() {
            0 | 1 => ways.to[side],
            _ => waiting.iter().all(|w| w.1),
        };
    for &(id, _) in &waiting {
        if let Some(f) = finger(vm, id) {
            f.doing = match may {
                true => Doing::Scrolling(None),
                false => Doing::Given,
            };
        }
    }
    if !may {
        return Ok(());
    }
    for (id, _) in waiting {
        ui::no_tap(vm, id);
        ui::finger_scrolls(vm, id)?;
    }
    if !ways.to[side] || !page(vm).dom.node(on).connected {
        return Ok(());
    }
    let pane = scroll::under_finger(vm, on, side);
    if let Some(f) = finger(vm, id) {
        f.doing = Doing::Scrolling(pane);
    }
    // It does not leap by what the finger went before that was clear.
    let part = 1.0 - SLOP / by.0.hypot(by.1);
    scroll_on(vm, pane, ways, (by.0 * part, by.1 * part));
    Ok(())
}
fn scroll_on(vm: &mut Vm, pane: Option<(Pane, [bool; 2])>, ways: Ways, by: At) {
    let Some((pane, hands)) = pane else { return };
    let [left, right, up, down] = ways.to;
    let part = |by: f64, goes: bool| if goes && by.is_finite() { -by } else { 0.0 };
    let by = (
        part(by.0, hands[0] && (left || right)),
        part(by.1, hands[1] && (up || down)),
    );
    if by != (0.0, 0.0) {
        snap::turned(vm, pane, by);
    }
}
fn take(vm: &mut Vm, id: i32) -> Option<Doing> {
    let all = &mut page(vm).part::<Fingers>().0;
    let i = all.iter().position(|f| f.id == id)?;
    Some(all.remove(i).doing)
}
/// Whether a finger that scrolls this is still on the glass.
pub fn is_held(p: &Page, pane: Pane) -> bool {
    let holds = |f: &Finger| matches!(f.doing, Doing::Scrolling(Some((at, _))) if at == pane);
    p.part_ref::<Fingers>()
        .is_some_and(|all| all.0.iter().any(holds))
}
/// A finger no longer scrolls. The page hears in the next frame that what it
/// moved has come to rest.
fn let_go(vm: &mut Vm, id: i32, is_taken: bool) -> Res<()> {
    page(vm).tasks.draw();
    ui::scrolling_ended(vm, id, is_taken)
}
/// The button comes up, or the finger leaves the glass.
pub fn pointer_up(vm: &mut Vm, id: i32, button: i32) -> Res<()> {
    match take(vm, id) {
        Some(Doing::Scrolling(_)) => return let_go(vm, id, false),
        Some(Doing::Sliding(_)) => mouse::slider_left(vm)?,
        _ => {}
    }
    ui::pointer_up(vm, id, button)
}
/// The system took the pointer away.
pub fn pointer_cancel(vm: &mut Vm, id: i32) -> Res<()> {
    match take(vm, id) {
        Some(Doing::Scrolling(_)) => return let_go(vm, id, true),
        Some(Doing::Sliding(_)) => mouse::slider_left(vm)?,
        _ => {}
    }
    ui::pointer_cancel(vm, id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::PointerKind;
    use crate::{LivePage, Options};
    use std::rc::Rc;
    use std::time::Duration;

    fn page_of(html: &str) -> LivePage {
        let options = Options {
            book: Some(Rc::new(kobo_paint::FontBook::new())),
            ..Options::default()
        };
        let net = Box::new(crate::net::Offline::new());
        let mut p = LivePage::new("https://example.org/", options, net);
        p.read(&format!(
            "<!doctype html><style>body {{ margin: 0 }} #s {{ width: 100px; height: 100px; \
             overflow: scroll }} #s div {{ width: 400px; height: 400px }}</style>\
             <script>const said = [], say = e => said.push(e.type)</script>{html}"
        ));
        p.end();
        p.run(Duration::from_millis(50));
        p
    }
    fn draw(p: &mut LivePage, places: &[At]) {
        p.act(|vm| {
            let id = ui::new_pointer(vm, PointerKind::Touch);
            for (i, &at) in places.iter().enumerate() {
                let under = crate::geometry::hit(vm, None, at);
                pointer_move(vm, id, under, at)?;
                if i == 0 {
                    pointer_down(vm, id, 0)?;
                }
            }
            pointer_up(vm, id, 0)?;
            ui::drop_pointer(vm, id)
        });
    }
    fn say(p: &mut LivePage, script: &str) -> String {
        p.eval(script).unwrap_or_else(|e| e)
    }
    const BOX: &str = "<div id=s><div></div></div><script>const s = \
         document.getElementById('s'); for (const k of ['up', 'cancel']) \
         s.addEventListener('pointer' + k, say)</script>";
    const ENDS: &str = "said.join() + ' ' + s.scrollLeft + ' ' + s.scrollTop";

    #[test]
    fn a_finger_scrolls_what_is_under_it_and_the_page_loses_the_finger() {
        let mut p = page_of(BOX);
        draw(&mut p, &[(50.0, 80.0), (50.0, 60.0), (50.0, 40.0)]);
        assert_eq!(say(&mut p, ENDS), "pointercancel 0 25");
    }
    #[test]
    fn a_page_still_hears_where_a_finger_goes_that_scrolls() {
        let mut p = page_of(BOX);
        let hear = "for (const k of ['move', 'end', 'cancel']) s.addEventListener('touch' + k, \
             e => said.push(k + e.cancelable + e.touches.length), { passive: false })";
        say(&mut p, hear);
        draw(&mut p, &[(50.0, 80.0), (50.0, 60.0), (50.0, 40.0)]);
        let told = "movetrue1,pointercancel,movefalse1,endfalse0 0 25";
        assert_eq!(say(&mut p, ENDS), told);
    }
    #[test]
    fn a_page_hears_of_the_end_of_scrolling_once_when_the_finger_has_gone() {
        let mut p = page_of(BOX);
        say(&mut p, "s.onscrollend = () => said.push('rests')");
        let mut id = 0;
        for y in [80.0, 60.0, 50.0, 40.0] {
            p.act(|vm| {
                let at = (50.0, y);
                let under = crate::geometry::hit(vm, None, at);
                if y == 80.0 {
                    id = ui::new_pointer(vm, PointerKind::Touch);
                }
                pointer_move(vm, id, under, at)?;
                match y == 80.0 {
                    true => pointer_down(vm, id, 0),
                    false => Ok(()),
                }
            });
            p.pass(Duration::from_millis(400));
        }
        assert_eq!(say(&mut p, "said.join()"), "pointercancel");
        p.act(|vm| pointer_up(vm, id, 0));
        p.pass(Duration::from_millis(400));
        assert_eq!(say(&mut p, "said.join()"), "pointercancel,rests");
    }
    #[test]
    fn a_page_that_wants_the_finger_keeps_it() {
        let mut p = page_of(BOX);
        say(&mut p, "s.style.touchAction = 'none'");
        draw(&mut p, &[(50.0, 80.0), (50.0, 40.0)]);
        assert_eq!(say(&mut p, ENDS), "pointerup 0 0");
        let mut p = page_of(BOX);
        let stop = "s.addEventListener('touchmove', e => e.preventDefault(), { passive: false })";
        say(&mut p, stop);
        draw(&mut p, &[(50.0, 80.0), (50.0, 40.0)]);
        assert_eq!(say(&mut p, ENDS), "pointerup 0 0");
    }
    #[test]
    fn a_page_can_leave_one_way_of_scrolling_to_the_finger() {
        let mut p = page_of(BOX);
        say(&mut p, "s.style.touchAction = 'pan-y'");
        draw(&mut p, &[(80.0, 80.0), (40.0, 80.0), (40.0, 40.0)]);
        assert_eq!(say(&mut p, ENDS), "pointerup 0 0");
        draw(&mut p, &[(80.0, 80.0), (80.0, 40.0), (40.0, 40.0)]);
        assert_eq!(say(&mut p, ENDS), "pointerup,pointercancel 0 25");
    }
    #[test]
    fn a_finger_moves_a_slider_along_and_not_across() {
        let mut p = page_of(
            "<input id=r type=range style='display:block;width:200px;height:20px;margin:0' \
             value=50 onchange=say(event) onpointerup=say(event)>",
        );
        draw(&mut p, &[(100.0, 10.0), (100.0, 40.0)]);
        assert_eq!(say(&mut p, "r.value + said.join()"), "50");
        draw(&mut p, &[(100.0, 10.0), (0.0, 10.0)]);
        assert_eq!(say(&mut p, "r.value + said.join()"), "0change,pointerup");
    }
    #[test]
    fn a_finger_that_went_away_did_not_tap() {
        let mut p =
            page_of("<div id=a style='height:100px;touch-action:none' onclick=say(event)>x</div>");
        draw(&mut p, &[(10.0, 10.0), (40.0, 10.0)]);
        assert_eq!(say(&mut p, "said.length"), "0");
        draw(&mut p, &[(10.0, 10.0), (14.0, 10.0)]);
        assert_eq!(say(&mut p, "said.join()"), "click");
    }
    #[test]
    fn words_of_touch_action_say_which_ways_are_open() {
        assert_eq!(Ways::read("auto"), Ways::ALL);
        let ways = Ways::read("pan-x pan-down");
        assert_eq!(ways.to, [true, true, false, true]);
        assert!(!ways.pinch);
        assert_eq!(Ways::read("none").to, [false; 4]);
    }
}
