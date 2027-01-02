//! Frames as large as what is in them, by `frame-sizing`. Both sides have to
//! want it: the page around the frame says so in its style, and the page in it
//! names in a `meta` element who may learn how large it is.
//!
//! It is measured in the window that the frame would have had without this. If
//! it were asked again in the window that it has got, a page that fills its
//! window and a little more would grow for ever.

use super::{around, frame_at, frame_of, origin_of_doc, popup};
use crate::error::dom_error;
use crate::page::{page, Page, Part};
use kobo_dom::{local_name, NodeId};
use kobo_js::{Res, Vm};
use std::any::Any;
use std::collections::HashMap;

/// Which way a frame goes by what is in it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Fit {
    Width,
    Height,
    /// As its own lines go, or across them.
    Inline,
    Block,
}
impl Fit {
    pub fn read(t: &str) -> Option<Fit> {
        Some(match t {
            "content-width" => Fit::Width,
            "content-height" => Fit::Height,
            "content-inline-size" => Fit::Inline,
            "content-block-size" => Fit::Block,
            _ => return None,
        })
    }
    /// 0 for the width and 1 for the height.
    pub fn axis(self, is_vertical: bool) -> usize {
        match self {
            Fit::Width => 0,
            Fit::Height => 1,
            Fit::Inline => usize::from(is_vertical),
            Fit::Block => usize::from(!is_vertical),
        }
    }
}
/// What is known of one frame.
#[derive(Default)]
struct Own {
    /// The page in it lets the page around know. A new page has not said so
    /// yet, and the frame stays as large as it was until that is settled.
    is_open: bool,
    /// How large what is in it was, in dots of a page that is not enlarged.
    natural: Option<[f64; 2]>,
    /// The window that it was first measured in.
    window: Option<[f64; 2]>,
    /// It is to be measured with the next layout.
    is_due: bool,
}
#[derive(Default)]
struct Sizes(HashMap<NodeId, Own>);
impl Part for Sizes {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn freed(&mut self, gone: &dyn Fn(NodeId) -> bool) {
        self.0.retain(|n, _| !gone(*n));
    }
}
fn own(p: &mut Page, frame: NodeId) -> Option<&mut Own> {
    p.part_ref::<Sizes>()?;
    p.part::<Sizes>().0.get_mut(&frame)
}
/// Has the frame laid out anew.
fn changed(p: &mut Page, frame: NodeId) {
    crate::boxes::resized(p, frame);
    p.tasks.draw();
}

// ---- What the page in the frame says ----

/// A `meta` element came or says something else. It counts until the body
/// begins, and what it said then holds even if it goes.
pub fn meta(vm: &mut Vm, n: NodeId) {
    let p = page(vm);
    let dom = &p.dom;
    let is_named = |t: &kobo_dom::Text| {
        let t = t.to_str();
        t.eq_ignore_ascii_case("responsive-embedded-sizing")
    };
    if !dom.attr(n, &local_name!("name")).is_some_and(is_named) || !dom.node(n).connected {
        return;
    }
    let doc = dom.node(n).doc;
    let Some(frame) = frame_of(p, doc).filter(|&f| dom.is_html(f, &local_name!("iframe"))) else {
        return;
    };
    if popup::of(p, frame).is_some() || crate::held::is_too_late(vm, n) {
        return;
    }
    let p = page(vm);
    let dom = &p.dom;
    let says = dom.attr(n, &local_name!("content")).map(|t| t.to_str());
    let Some(list) = says
        .as_deref()
        .and_then(|t| t.strip_prefix("allow-origins="))
    else {
        return;
    };
    let outer = around(p, doc).map(|f| dom.node(f).doc);
    let outer = outer.and_then(|d| origin_of_doc(p, d));
    let (Some(outer), Some(inner)) = (outer, origin_of_doc(p, doc)) else {
        return;
    };
    if crate::csp::is_listed(list, inner.text(), outer.text()) {
        p.part::<Sizes>().0.entry(frame).or_default().is_open = true;
    }
}
/// The page in a frame has been read, or has loaded, so that it can be measured.
pub fn ready(vm: &mut Vm, doc: NodeId) {
    let p = page(vm);
    // An object can have been measured as an empty frame between the
    // response headers and the SVG root providing its natural dimensions.
    if !p.dom.is_html_doc(doc)
        && p.dom
            .document_element(doc)
            .and_then(|r| p.dom.element(r))
            .is_some_and(crate::boxes::sizes::is_drawing)
    {
        if let Some(n) = around(p, doc).filter(|&n| super::is_object(&p.dom, n)) {
            crate::boxes::resized(p, n);
        }
    }
    if p.part_ref::<Sizes>().is_none_or(|s| s.0.is_empty()) {
        return;
    }
    let Some(frame) = frame_of(p, doc) else {
        return;
    };
    let Some(o) = own(p, frame) else { return };
    if o.is_open {
        o.is_due = true;
    } else {
        // The page before this one was open, and this one is not.
        p.part::<Sizes>().0.remove(&frame);
    }
    changed(p, frame);
}
/// Another page comes into a frame. One of the same site takes over the size
/// that is there until it has its own, so that nothing jumps in between. Others
/// would see by it how large the page before them was.
pub(super) fn turned(vm: &mut Vm, frame: NodeId, is_same_site: bool) {
    let p = page(vm);
    let Some(o) = own(p, frame) else { return };
    if is_same_site {
        (o.is_open, o.is_due, o.window) = (false, false, None);
    } else {
        gone(vm, frame);
    }
}
/// Nothing that was known of a frame holds any more.
pub(super) fn gone(vm: &mut Vm, frame: NodeId) {
    let p = page(vm);
    if own(p, frame).is_some() {
        p.part::<Sizes>().0.remove(&frame);
        changed(p, frame);
    }
}
/// `requestResize()` of the running window.
pub fn ask(vm: &mut Vm) -> Res<()> {
    let p = page(vm);
    if let Some(frame) = frame_at(p, p.realm) {
        if let Some(o) = own(p, frame).filter(|o| o.is_open) {
            o.is_due = true;
            changed(p, frame);
            return Ok(());
        }
    }
    let why = "The page is in no frame that may go by its size.";
    Err(dom_error(vm, "NotAllowedError", why))
}

// ---- For the layout ----

/// How large a frame is that says nothing of its size.
pub fn natural(p: &Page, frame: NodeId, axis: Option<usize>) -> [f64; 2] {
    let mut size = [300.0, 150.0];
    let own = p.part_ref::<Sizes>().and_then(|s| s.0.get(&frame));
    if let (Some(i), Some(known)) = (axis, own.and_then(|o| o.natural)) {
        size[i] = known[i];
    }
    size
}
/// The frames that are to be measured.
pub fn due(p: &Page) -> Vec<NodeId> {
    let all = p.part_ref::<Sizes>().into_iter().flat_map(|s| &s.0);
    all.filter(|(_, o)| o.is_due).map(|(n, _)| *n).collect()
}
/// Forgets the size that a page before this one had, which would else be the
/// window that this one is measured in. Whether there was one.
pub fn begin_anew(p: &mut Page, frame: NodeId) -> bool {
    let o = own(p, frame).filter(|o| o.window.is_none());
    o.is_some_and(|o| o.natural.take().is_some())
}
/// The window to measure a frame in, which is this one if it is the first time.
pub fn window(p: &mut Page, frame: NodeId, now: [f64; 2]) -> [f64; 2] {
    own(p, frame).map_or(now, |o| *o.window.get_or_insert(now))
}
/// Takes down how large what is in a frame is. Whether that is news.
pub fn measured(p: &mut Page, frame: NodeId, size: [f64; 2]) -> bool {
    let Some(o) = own(p, frame) else {
        return false;
    };
    o.is_due = false;
    // A page can say any number.
    let size = size.map(|x| {
        if x.is_finite() {
            x.clamp(0.0, 1e7)
        } else {
            0.0
        }
    });
    o.natural.replace(size) != Some(size)
}

#[cfg(test)]
mod tests {
    use crate::live::{LivePage, Options};
    use std::rc::Rc;
    use std::time::Duration;

    const OPEN: &str = "<!doctype html><meta name=responsive-embedded-sizing \
        content=\"allow-origins=*\"><style>*{margin:0}</style>";

    /// A page with a frame that goes by the height of what it holds.
    fn framed(style: &str, inner: &str) -> LivePage {
        let options = Options {
            fonts: Some(Rc::new(kobo_flow::Average)),
            ..Options::default()
        };
        let net = Box::new(crate::net::Offline::new());
        let mut p = LivePage::new("https://example.com/", options, net);
        let inner = inner.replace('&', "&amp;").replace('\'', "&#39;");
        p.read(&format!(
            "<!doctype html><iframe id=a style='border:0;{style}' srcdoc='{inner}'></iframe>"
        ));
        p.end();
        p.pass(Duration::from_millis(300));
        p
    }
    fn size(p: &mut LivePage) -> String {
        p.eval("a.offsetWidth + ' ' + a.offsetHeight").unwrap()
    }
    #[test]
    fn a_frame_is_as_high_as_its_page_if_both_sides_want_that() {
        let inner = format!("{OPEN}<div style=\"width:100px;height:400px\">");
        let mut p = framed("frame-sizing:content-height", &inner);
        assert_eq!(size(&mut p), "300 400");
        let mut p = framed("", &inner);
        assert_eq!(size(&mut p), "300 150");
        let mut p = framed("frame-sizing:content-width", &inner);
        assert_eq!(size(&mut p), "300 150", "the body is as wide as the window");
    }
    #[test]
    fn a_page_that_says_nothing_keeps_its_size_to_itself() {
        let inner = "<!doctype html><div style=\"height:400px\">";
        let mut p = framed("frame-sizing:content-height", inner);
        assert_eq!(size(&mut p), "300 150");
        let late = "<!doctype html><body><meta name=responsive-embedded-sizing \
            content=\"allow-origins=*\"><div style=\"height:400px\">";
        let mut p = framed("frame-sizing:content-height", late);
        assert_eq!(size(&mut p), "300 150");
    }
    #[test]
    fn a_page_a_little_higher_than_its_window_does_not_grow_for_ever() {
        let inner = format!("{OPEN}<div style=\"height:calc(100vh + 10px)\">");
        let mut p = framed("frame-sizing:content-height", &inner);
        assert_eq!(size(&mut p), "300 160");
        p.eval("a.contentWindow.requestResize()").unwrap();
        assert_eq!(size(&mut p), "300 160");
    }
    #[test]
    fn only_a_page_in_such_a_frame_can_ask_to_be_measured() {
        let mut p = framed("", "<!doctype html>x");
        let ask = "let name; try { requestResize() } catch (e) { name = e.name } name";
        assert_eq!(p.eval(ask).as_deref(), Ok("NotAllowedError"));
    }
}
