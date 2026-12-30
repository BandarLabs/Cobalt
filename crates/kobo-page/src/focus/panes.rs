//! Boxes that scroll take the focus when nothing in them does.
//!
//! Without a finger or a mouse there is no other way to what is further down in
//! one: the arrow keys scroll what has the focus.

use super::{delegates, flat_ancestors, is_disabled, is_shown, tab_index, takes_focus, Focus};
use crate::boxes::Boxes;
use crate::page::{page, Page};
use kobo_dom::NodeId;
use kobo_flow::style::Overflow;
use kobo_js::Vm;

/// How many elements are looked at for one that takes the focus. A longer pane
/// is taken to have none, and is then itself a place to stop at.
const MOST: usize = 2000;

/// Whether an element that is nothing else to the keyboard takes the focus as it
/// can be scrolled. The one that has it keeps it when something comes into it.
pub(super) fn is_pane(p: &Page, n: NodeId) -> bool {
    let Some(b) = p.part_ref::<Boxes>() else {
        return false;
    };
    // One that hides what is too much only scrolls for scripts.
    let look = b.dress(n).map(|d| &d.look);
    if !look.is_some_and(|l| l.overflow.contains(&Overflow::Scroll)) {
        return false;
    }
    // The page as a whole gets the keys that nothing else takes.
    let doc = p.dom.node(n).doc;
    if p.dom.document_element(doc) == Some(n) || p.dom.body(doc) == Some(n) {
        return false;
    }
    let [left, top, right, bottom] = b.reach(p, n);
    let [_, _, w, h] = b.client(p, n);
    let is_longer = right - w > 0.5 || bottom - h > 0.5 || left < -0.5 || top < -0.5;
    is_longer && !b.is_plain_inline(p, n) && (has_focus(p, n) || !holds_a_stop(p, n))
}
fn has_focus(p: &Page, n: NodeId) -> bool {
    p.part_ref::<Focus>().is_some_and(|f| f.at == Some(n))
}
/// Whether the Tab key stops anywhere in an element.
fn holds_a_stop(p: &Page, n: NodeId) -> bool {
    let mut work = super::reading::shown_in(p, n);
    let mut looked = 0;
    while let Some(c) = work.pop() {
        looked += 1;
        if looked > MOST {
            return false;
        }
        let i = tab_index(p, c);
        let takes = i.is_some() || takes_focus(p, c) || super::editing_host(p, c) == Some(c);
        let is_host = delegates(p, c).is_some();
        if takes && !is_host && i.is_none_or(|i| i >= 0) && !is_disabled(p, c) && is_shown(p, c) {
            return true;
        }
        work.extend(super::reading::shown_in(p, c));
    }
    false
}
/// Whether an element takes the focus for this alone.
pub(super) fn is_only_pane(p: &Page, n: NodeId) -> bool {
    tab_index(p, n).is_none()
        && !takes_focus(p, n)
        && super::editing_host(p, n) != Some(n)
        && is_pane(p, n)
}
/// Has the boxes brought up to date when what a script gives the focus to may
/// be a pane, or shown in spite of being closed, as only they can tell.
pub(super) fn look(vm: &mut Vm, n: NodeId) {
    let p: &Page = page(vm);
    if !p.dom.is_element(n) || !p.dom.node(n).connected {
        return;
    }
    let is_closed = flat_ancestors(p, n).any(|a| p.dom.is_element(a) && super::is_closed(p, a));
    let is_known = tab_index(p, n).is_some() || takes_focus(p, n);
    let scrolls = |v: String| v == "auto" || v == "scroll";
    if is_closed
        || !is_known
            && (scrolls(crate::css::value(vm, n, "overflow-x"))
                || scrolls(crate::css::value(vm, n, "overflow-y")))
    {
        crate::layout::refresh_for_script(vm);
    }
}

#[cfg(test)]
mod tests {
    use crate::live::{LivePage, Options};
    use std::rc::Rc;

    fn page_of(html: &str) -> LivePage {
        let options = Options {
            width: 500,
            height: 600,
            book: Some(Rc::new(kobo_paint::FontBook::new())),
            ..Options::default()
        };
        let net = Box::new(crate::net::Offline::new());
        let mut p = LivePage::new("https://a.test/page", options, net);
        p.read(html);
        p.end();
        p.scene();
        p
    }
    fn after(p: &mut LivePage, script: &str) -> String {
        let (Ok(v) | Err(v)) = p.eval(&format!("{script}; document.activeElement.id"));
        v
    }
    fn tab(p: &mut LivePage, back: bool) -> String {
        let _ = crate::focus::tab(&mut p.vm, back);
        after(p, "")
    }

    const PANE: &str = "<body id=page><button id=a>a</button>
        <div id=pane style='overflow:auto;width:50px;height:50px'>
        <div style='height:100px'></div><button id=in disabled>in</button></div>
        <button id=b>b</button>";

    #[test]
    fn tab_stops_at_a_box_that_scrolls_while_nothing_in_it_takes_the_focus() {
        let mut p = page_of(PANE);
        after(&mut p, "a.focus()");
        assert_eq!(tab(&mut p, false), "pane");
        let on = "document.getElementById('in').disabled = false";
        assert_eq!(after(&mut p, on), "pane");
        assert_eq!(tab(&mut p, false), "in");
        assert_eq!(tab(&mut p, false), "b");
        assert_eq!(tab(&mut p, true), "in");
        assert_eq!(tab(&mut p, true), "a");
    }
    #[test]
    fn a_box_takes_the_focus_only_as_long_as_there_is_something_to_scroll_to() {
        let mut p = page_of(PANE);
        assert_eq!(after(&mut p, "pane.focus()"), "pane");
        let higher = "a.focus(); pane.style.height = '200px'; pane.focus()";
        assert_eq!(after(&mut p, higher), "a");
    }
    #[test]
    fn the_focus_leaves_what_is_hidden_after_many_frames_in_which_nothing_changed() {
        let mut p = page_of("<style id=s></style><body id=page><button id=a>a</button>");
        let frame = |p: &mut LivePage, script: &str| {
            after(p, &format!("{script}; requestAnimationFrame(() => {{}})"));
            // Two frames are an eighth of a second apart.
            p.run(std::time::Duration::from_millis(300));
            after(p, "")
        };
        assert_eq!(frame(&mut p, "a.focus()"), "a");
        assert_eq!(frame(&mut p, ""), "a");
        let hide = "s.sheet.insertRule('button { display: none }')";
        assert_eq!(frame(&mut p, hide), "page");
        assert_eq!(frame(&mut p, "s.sheet.deleteRule(0); a.focus()"), "a");
        assert_eq!(frame(&mut p, "a.hidden = true"), "page");
    }
    #[test]
    fn tab_goes_past_what_a_style_sheet_hides() {
        let mut p = page_of(
            "<style>.off{display:none} .out{visibility:hidden}</style>
             <button id=a>a</button><div class=off><button>b</button></div>
             <button class=out>c</button><button id=d>d</button>",
        );
        after(&mut p, "a.focus()");
        assert_eq!(tab(&mut p, false), "d");
        assert_eq!(tab(&mut p, true), "a");
    }
}
