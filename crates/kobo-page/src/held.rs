//! What keeps a page from drawing its first frame: sheets and scripts that say
//! `blocking=render`, sheets at the top, and links that name a part of the page
//! which has to be there. Until then the functions that wait for a frame wait
//! on, so that a page never moves things that the reader has not seen yet.
//!
//! Only what comes before the `body` can hold a page back, and all of it is
//! looked at just when a frame is due, so other pages pay nothing for it.

use crate::page::{page, Page, Part};
use crate::reader::{stage, Stage};
use kobo_dom::{local_name, LocalName, NodeId};
use kobo_js::Vm;
use std::any::Any;
use std::time::{Duration, Instant};

/// A page is held back for so long at most, as what it waits for may never
/// come.
const LONGEST: Duration = Duration::from_secs(10);

#[derive(Default)]
struct Held {
    /// Links with `rel=expect`.
    links: Vec<NodeId>,
    /// Scripts, sheets and links to sheets.
    things: Vec<NodeId>,
    since: Option<Instant>,
}
impl Part for Held {
    fn per_window() -> bool {
        true
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn freed(&mut self, gone: &dyn Fn(NodeId) -> bool) {
        self.links.retain(|n| !gone(*n));
        self.things.retain(|n| !gone(*n));
    }
}

fn says(p: &Page, n: NodeId, name: &str, word: &str) -> bool {
    let list = p.dom.attr(n, &LocalName::from(name));
    list.is_some_and(|t| t.words().iter().any(|w| w.eq_ignore_case(word)))
}
fn has_body(p: &Page, doc: NodeId) -> bool {
    p.dom.root_child(doc, &local_name!("body")).is_some()
}
/// Whether something has its place before the `body`.
pub fn is_at_the_top(p: &Page, doc: NodeId, n: NodeId) -> bool {
    let root = p.dom.document_element(doc);
    let holder = p.dom.parent(n);
    holder.is_some() && (holder == root || holder == p.dom.root_child(doc, &local_name!("head")))
}
/// Whether something that counts only until the body begins has come too late
/// for that.
pub fn is_too_late(vm: &mut Vm, n: NodeId) -> bool {
    let is_parsing = crate::css::sheets::is_parsing(vm);
    let p = page(vm);
    let doc = p.dom.node(n).doc;
    has_body(p, doc) && !(is_parsing && is_at_the_top(p, doc, n))
}
/// A link, sheet or script came into the document or says something else now.
pub fn look(vm: &mut Vm, n: NodeId) {
    let is_parsing = crate::css::sheets::is_parsing(vm);
    let p = page(vm);
    let node = p.dom.node(n);
    let doc = node.doc;
    if !node.connected || p.document != Some(doc) || p.settled {
        return;
    }
    // What the parser has read is followed up a piece at a time, and the body
    // may have come with the same piece.
    let by_parser = is_parsing || p.scripts.holds_parser(n);
    if has_body(p, doc) && !(by_parser && is_at_the_top(p, doc, n)) {
        return;
    }
    let blocks = says(p, n, "blocking", "render");
    if blocks && p.dom.is_html(n, &local_name!("link")) && says(p, n, "rel", "expect") {
        let is_known = p.part::<Held>().links.contains(&n);
        if !is_known && expects(vm, doc, n) {
            page(vm).part::<Held>().links.push(n);
        }
        return;
    }
    let holds = match crate::css::sheets::waits_for(vm, n) {
        Some(from_parser) => blocks || from_parser,
        None => holds_as_script(page(vm), n, blocks),
    };
    let things = &mut page(vm).part::<Held>().things;
    if holds && !things.contains(&n) {
        things.push(n);
    }
}
/// Whether nothing is drawn before the file of a sheet or script is there, as
/// that is asked for. `by_parser` when the parser has made it one to wait for.
pub fn would_hold(p: &Page, n: NodeId, by_parser: bool) -> bool {
    let doc = p.dom.node(n).doc;
    if p.document != Some(doc) || p.settled || has_body(p, doc) && !is_at_the_top(p, doc, n) {
        return false;
    }
    by_parser || !has_body(p, doc) && says(p, n, "blocking", "render")
}
fn holds_as_script(p: &Page, n: NodeId, says_so: bool) -> bool {
    p.scripts.holds_parser(n) || says_so && p.scripts.waits_for(n)
}
/// Whether the running window may not draw yet.
pub fn holds(vm: &mut Vm) -> bool {
    let reads = stage(vm) == Stage::Reading;
    let p = page(vm);
    let Some(doc) = p.document else { return false };
    if p.settled || !p.dom.is_html_doc(doc) {
        return false;
    }
    let now = p.tasks.now();
    let has_begun = !reads || has_body(p, doc);
    let held = p.part::<Held>();
    if has_begun && held.links.is_empty() && held.things.is_empty() {
        return false;
    }
    if now >= *held.since.get_or_insert(now) + LONGEST {
        return false;
    }
    if !reads {
        held.links.clear();
    }
    settle(vm);
    let mut things = std::mem::take(&mut page(vm).part::<Held>().things);
    things.retain(|&n| {
        let p = page(vm);
        let still = says(p, n, "blocking", "render");
        let is_there = p.dom.node(n).connected;
        let waits = match crate::css::sheets::waits_for(vm, n) {
            Some(from_parser) => from_parser || still,
            None => holds_as_script(page(vm), n, still),
        };
        is_there && waits
    });
    let held = page(vm).part::<Held>();
    held.things = things;
    !has_begun || !held.links.is_empty() || !held.things.is_empty()
}
/// Forgets the links whose part of the page is there by now.
pub fn settle(vm: &mut Vm) {
    let p = page(vm);
    let Some(doc) = p.document else { return };
    let mut links = std::mem::take(&mut p.part::<Held>().links);
    links.retain(|&n| expects(vm, doc, n));
    page(vm).part::<Held>().links = links;
}
/// Whether a link names a part of the page that is not there yet as a whole.
fn expects(vm: &mut Vm, doc: NodeId, n: NodeId) -> bool {
    let p = page(vm);
    let is_meant = p.dom.node(n).connected
        && says(p, n, "blocking", "render")
        && says(p, n, "rel", "expect")
        && !p.dom.has_attr(n, &local_name!("disabled"));
    let Some(href) = p.dom.attr(n, &local_name!("href")).filter(|_| is_meant) else {
        return false;
    };
    let (href, media) = (href.clone(), p.dom.attr(n, &local_name!("media")).cloned());
    if media.is_some_and(|m| !crate::css::sheets::is_for_screen(vm, &m.to_str())) {
        return false;
    }
    let Some(url) = crate::html::address(vm, n, &href) else {
        return false;
    };
    let p = page(vm);
    let own = p.dom.document(doc).map_or("", |d| &d.url);
    let Some((plain, _)) = url.split_once('#') else {
        return false;
    };
    if own.split('#').next() != Some(plain) {
        return false;
    }
    match crate::location::place_in(p, &url) {
        Some(at) => !is_whole(p, at),
        None => true,
    }
}
/// Whether an element has been read to its end, which shows by something that
/// comes after it.
fn is_whole(p: &Page, n: NodeId) -> bool {
    let up = std::iter::successors(Some(n), |&n| p.dom.parent(n));
    up.into_iter().any(|n| p.dom.next(n).is_some())
}

#[cfg(test)]
mod tests {
    use crate::live::{LivePage, Options};
    use crate::net::{Arrival, Net, Offline, Request};
    use std::time::Duration;

    fn begun(html: &str) -> LivePage {
        let net = Box::new(Offline::new());
        let options = Options {
            frame: Duration::from_millis(1),
            ..Options::default()
        };
        let mut p = LivePage::new("https://a.test/", options, net);
        p.read(html);
        wait(&mut p);
        p
    }
    fn wait(p: &mut LivePage) {
        for _ in 0..5 {
            p.run(Duration::from_millis(50));
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    const DRAWN: &str = "<script>var drawn = 0; requestAnimationFrame(() => drawn++)</script>";
    fn drawn(p: &mut LivePage) -> String {
        p.eval("drawn").unwrap()
    }

    #[test]
    fn a_page_that_expects_a_part_draws_when_that_is_there_as_a_whole() {
        let link = "<link rel=expect href=#it blocking=render>";
        let mut p = begun(&format!("<!doctype html>{link}{DRAWN}<body><p>a</p>"));
        assert_eq!(drawn(&mut p), "0");
        p.read("<div id=it>some");
        wait(&mut p);
        assert_eq!(drawn(&mut p), "0");
        p.read("thing</div><p>b");
        wait(&mut p);
        assert_eq!(drawn(&mut p), "1");
    }

    #[test]
    fn a_page_draws_without_the_part_it_expects_once_it_has_been_read() {
        let link = "<link rel=expect href=#never blocking=render>";
        let mut p = begun(&format!("<!doctype html>{link}{DRAWN}<body><p>a</p>"));
        assert_eq!(drawn(&mut p), "0");
        p.end();
        wait(&mut p);
        assert_eq!(drawn(&mut p), "1");
    }

    #[test]
    fn a_page_draws_nothing_before_it_has_a_body() {
        let mut p = begun(&format!("<!doctype html>{DRAWN}"));
        assert_eq!(drawn(&mut p), "0");
        p.read("<body>a");
        wait(&mut p);
        assert_eq!(drawn(&mut p), "1");
    }

    /// Never answers.
    struct Silent;
    impl Net for Silent {
        fn start(&mut self, _: u64, _: Request) {}
        fn cancel(&mut self, _: u64) {}
        fn poll(&mut self, _: Duration) -> Option<(u64, Arrival)> {
            None
        }
        fn busy(&self) -> bool {
            true
        }
    }
    fn holds(html: &str) -> bool {
        let mut p = LivePage::new("https://a.test/", Options::default(), Box::new(Silent));
        p.read(html);
        p.end();
        p.run(Duration::from_millis(20));
        super::holds(&mut p.vm)
    }

    #[test]
    fn a_page_waits_for_the_sheets_at_its_top_though_its_body_came_with_them() {
        assert!(holds("<link rel=stylesheet href=a.css><p>x</p>"));
        assert!(holds("<style>@import 'a.css';</style><p>x</p>"));
        assert!(!holds("<style>p { top: 0 }</style><p>x</p>"));
    }
    #[test]
    fn a_sheet_in_the_body_holds_nothing_back() {
        assert!(!holds("<p>x</p><link rel=stylesheet href=a.css><p>y</p>"));
    }
    #[test]
    fn a_page_waits_for_a_script_that_its_parser_waits_for_whatever_that_says() {
        let body = "<script>new MutationObserver(() => {
                s.blocking = ''; document.body = document.createElement('body');
            }).observe(document.head, {childList: true})</script>";
        let script = |more: &str| holds(&format!("{body}<script id=s src=a.js {more}></script>"));
        assert!(script("blocking=render"));
        assert!(!script("async"));
    }
}
