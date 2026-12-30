//! Where elements are and how far things are scrolled, as scripts ask for it.
//!
//! The answers come from [`crate::layout`]. Without a layout engine an element
//! that is shown has one box with no size: scripts that take an element
//! without any box for a hidden one then see what a person sees.

use crate::boxes::glide::{self, Pace};
use crate::boxes::scroll::{self, Pane};
use crate::boxes::snap::Going;
use crate::boxes::Boxes;
use crate::conv::{self, this_document, this_element};
use crate::css::cascade;
use crate::focus::flat_ancestors;
use crate::idl::{
    self, illegal_this, need, op, ro, rw, single, this_single, Attr, Interface, Method, INTERFACE,
};
use crate::layout::{self, What};
use crate::page::{page, wrap, wrap_or_null, Page};
use crate::rect::Rect;
use crate::ui::{self, Ui};
use crate::window::Around;
use kobo_dom::{local_name, ns, NodeId};
use kobo_js::atom::Atom;
use kobo_js::data::{HostData, Kind};
use kobo_js::heap::Marker;
use kobo_js::shape::attr;
use kobo_js::{Call, Res, Value, Vm};
use std::any::Any;
use std::collections::{HashMap, HashSet};

struct List(Vec<Value>);
impl HostData for List {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        m.values(&self.0);
    }
}
pub static RECT_LIST: Interface = Interface {
    name: "DOMRectList",
    attrs: &[ro("length", |vm, c| match vm.host_data::<List>(c.this) {
        Some(l) => Ok(Value::from_usize(l.0.len())),
        None => illegal_this(vm),
    })],
    methods: &[op("item", 1, |vm, c| {
        if vm.host_data::<List>(c.this).is_none() {
            return illegal_this(vm);
        }
        need(vm, c, 1)?;
        let i = c.arg(vm, 0);
        let i = vm.to_uint32(i)? as usize;
        let l = vm.host_data::<List>(c.this);
        Ok(l.and_then(|l| l.0.get(i).copied()).unwrap_or(Value::NULL))
    })],
    later: Some(|vm, i, proto| {
        crate::lists::iterable_values(vm, i, proto);
    }),
    ..INTERFACE
};
pub(crate) fn rect_list(vm: &mut Vm, rects: &[Rect]) -> Value {
    let mut all = Vec::new();
    for &r in rects {
        let v = crate::rect::object(vm, r);
        vm.root(v);
        all.push(v);
    }
    let proto = crate::idl::install(vm, &RECT_LIST);
    let o = vm.new_with(proto, Kind::host(List(all.clone())));
    vm.root(o.into());
    for (i, v) in all.into_iter().enumerate() {
        vm.put_new(o, Atom::from_index(i as u32), v, attr::E | attr::C);
    }
    o.into()
}

/// The element that a script asks for its place, with the page laid out.
fn this_laid_out(vm: &mut Vm, c: &Call) -> Res<NodeId> {
    layout::wait_for(vm, What::Boxes)?;
    let n = this_element(vm, c)?;
    if crate::boxes::unseen::ask(vm, n) {
        layout::wait_for(vm, What::Boxes)?;
    }
    Ok(n)
}
/// The border box of an element that has one.
pub fn box_of(vm: &mut Vm, n: NodeId) -> Option<Rect> {
    layout::refresh_for_script(vm);
    let p = page(vm);
    if let Some(b) = layout::element(p, n) {
        return Some(b.border);
    }
    if !layout::is_there(p) {
        return crate::focus::is_shown(p, n).then(Rect::default);
    }
    // An option has a place in a list, though it has no box there.
    if let Some(r) = p.part_ref::<Boxes>().and_then(|b| b.border(p, n)) {
        return Some(r);
    }
    // What is in a drawing is laid out by the drawing.
    crate::svg::box_in_view(vm, n)
}
/// The boxes of the page itself, brought up to date.
fn boxes(vm: &mut Vm) -> Option<&mut Boxes> {
    layout::refresh_for_script(vm);
    layout::own(page(vm))
}
/// Asks the boxes something that needs the page as well.
pub fn ask<R>(vm: &mut Vm, f: impl FnOnce(&mut Boxes, &Page) -> R) -> Option<R> {
    let mut b = std::mem::take(boxes(vm)?);
    let out = f(&mut b, page(vm));
    *page(vm).part::<Boxes>() = b;
    Some(out)
}
/// How many times as large as it says an element is drawn. Boxes are laid out
/// with that in them, while scripts are told what the sheets say. This is only
/// to be asked once the page is laid out.
pub fn zoom_of(vm: &mut Vm, n: NodeId) -> f64 {
    let by = cascade::zoom(vm, (n, 0));
    if by.is_finite() && by > 0.0 {
        by
    } else {
        1.0
    }
}
/// What the places are told in that something is scrolled to. Those of a whole
/// page are the window's, which is not enlarged with what is in it.
fn zoom_of_pane(vm: &mut Vm, pane: Option<Pane>) -> f64 {
    match pane {
        Some(Pane::Element(n)) => zoom_of(vm, n),
        _ => 1.0,
    }
}
/// The element that stands for the page as a whole.
fn root(p: &Page) -> Option<NodeId> {
    p.dom.document_element(p.main_doc())
}

const ATTRS: &[Attr] = &[
    rw("scrollTop", scrolled, scroll_to_side).with(1),
    rw("scrollLeft", scrolled, scroll_to_side).with(0),
    ro("scrollWidth", size).with(2),
    ro("scrollHeight", size).with(3),
    ro("clientTop", edge).with(1),
    ro("clientLeft", edge).with(0),
    ro("clientWidth", size).with(0),
    ro("clientHeight", size).with(1),
    ro("currentCSSZoom", |vm, c| {
        let n = this_laid_out(vm, c)?;
        let has_box = box_of(vm, n).is_some();
        Ok(Value::num(if has_box { zoom_of(vm, n) } else { 1.0 }))
    }),
];
const METHODS: &[Method] = &[
    op("getClientRects", 0, |vm, c| {
        let n = this_laid_out(vm, c)?;
        let own = ask(vm, |b, p| b.has_box(n).then(|| b.rects(p, n)));
        let all = match own.flatten() {
            Some(all) => all,
            None => box_of(vm, n).into_iter().collect(),
        };
        Ok(rect_list(vm, &all))
    }),
    op("getBoundingClientRect", 0, |vm, c| {
        let n = this_laid_out(vm, c)?;
        let r = box_of(vm, n).unwrap_or_default();
        Ok(crate::rect::object(vm, r))
    }),
    op("checkVisibility", 0, is_visible),
    op("scrollIntoView", 0, |vm, c| {
        layout::wait_for(vm, What::Boxes)?;
        idl::promised(vm, |vm| {
            let n = this_element(vm, c)?;
            let (rest, only_nearest, pace) = scroll::wanted_rest(vm, c)?;
            glide::promised(vm, |vm| {
                if page(vm).dom.node(n).connected {
                    scroll::into_view(vm, n, rest, only_nearest, pace);
                    ui::want_shown(vm, n);
                }
                Ok(())
            })
        })
    }),
    op("scrollIntoViewIfNeeded", 0, |vm, c| {
        let n = this_laid_out(vm, c)?;
        let v = c.arg(vm, 0);
        let rest = match c.argc == 0 || vm.truthy(v) {
            true => scroll::Rest::CenterIfHidden,
            false => scroll::Rest::Nearest,
        };
        if page(vm).dom.node(n).connected {
            scroll::into_view(vm, n, [rest; 2], false, Pace::Auto);
            ui::want_shown(vm, n);
        }
        Ok(Value::UNDEFINED)
    }),
    op("scroll", 0, scroll).with(0),
    op("scrollTo", 0, scroll).with(0),
    op("scrollBy", 0, scroll).with(1),
];
/// `checkVisibility()`: whether there is a box, and if asked for, whether it
/// can be seen.
fn is_visible(vm: &mut Vm, c: &Call) -> Res<Value> {
    layout::wait_for(vm, What::Styles)?;
    let n = this_element(vm, c)?;
    let options = c.arg(vm, 0);
    let mut flag = |names: [&str; 2]| -> Res<bool> {
        let mut out = false;
        for name in names {
            out |= conv::member_bool(vm, options, name, false)?;
        }
        Ok(out)
    };
    let opacity = flag(["checkOpacity", "opacityProperty"])?;
    let visible = flag(["checkVisibilityCSS", "visibilityProperty"])?;
    let near = flag(["contentVisibilityAuto"; 2])?;
    if near {
        layout::wait_for(vm, What::Boxes)?;
    }
    if !crate::css::is_shown(vm, n) || crate::css::value(vm, n, "display") == "contents" {
        return Ok(Value::FALSE);
    }
    if visible && crate::css::value(vm, n, "visibility") != "visible" {
        return Ok(Value::FALSE);
    }
    if opacity && is_see_through(vm, n) {
        return Ok(Value::FALSE);
    }
    if near && crate::boxes::unseen::is_far_off(vm, n) {
        return Ok(Value::FALSE);
    }
    Ok(Value::TRUE)
}
/// Whether an element, or something that it is in, has no opacity at all.
pub fn is_see_through(vm: &mut Vm, n: NodeId) -> bool {
    let p = page(vm);
    let all: Vec<NodeId> = crate::focus::flat_ancestors(p, n)
        .filter(|&a| p.dom.is_element(a))
        .collect();
    { all.into_iter() }.any(|a| crate::css::value(vm, a, "opacity") == "0")
}
/// Without a layout only the page itself is ever scrolled.
fn scroll(vm: &mut Vm, c: &Call) -> Res<Value> {
    layout::wait_for(vm, What::Boxes)?;
    idl::promised(vm, |vm| glide::promised(vm, |vm| scroll_now(vm, c)))
}
fn scroll_now(vm: &mut Vm, c: &Call) -> Res<()> {
    let n = this_laid_out(vm, c)?;
    if !layout::is_there(page(vm)) {
        if root(page(vm)) == Some(n) {
            return ui::scroll_now(vm, c);
        }
        return Ok(());
    }
    layout::refresh_for_script(vm);
    let pane = scroll::pane_of(page(vm), n);
    let old = pane.map_or((0.0, 0.0), |x| scroll::position(page(vm), x));
    let by = zoom_of_pane(vm, pane);
    let told = (old.0 / by, old.1 / by);
    let (to, pace) = scroll::wanted(vm, c, told, c.data == 1)?;
    // A side that nobody spoke of stays where it is to the last bit.
    let back = |to: f64, told: f64, old: f64| if to == told { old } else { to * by };
    let to = (back(to.0, told.0, old.0), back(to.1, told.1, old.1));
    if let Some(pane) = pane {
        scroll::go_as(vm, pane, to, Going::of(c.data == 1), pace);
    }
    Ok(())
}
fn scrolled(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_laid_out(vm, c)?;
    layout::refresh_for_script(vm);
    let p = page(vm);
    let pane = layout::is_there(p).then(|| scroll::pane_of(p, n)).flatten();
    let at = match (pane, layout::is_there(p)) {
        (Some(x), _) => scroll::position(p, x),
        (None, false) if root(p) == Some(n) => p.part::<Ui>().scroll,
        _ => (0.0, 0.0),
    };
    let by = zoom_of_pane(vm, pane);
    Ok(Value::num(if c.data == 0 { at.0 } else { at.1 } / by))
}
fn scroll_to_side(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_laid_out(vm, c)?;
    let v = c.arg(vm, 0);
    let x = vm.to_number(v)?;
    let x = if x.is_finite() { x } else { 0.0 };
    let p = page(vm);
    if !layout::is_there(p) {
        if root(p) == Some(n) {
            let mut at = p.part::<Ui>().scroll;
            *(if c.data == 0 { &mut at.0 } else { &mut at.1 }) = x;
            ui::scroll_by_script(vm, at);
        }
        return Ok(Value::UNDEFINED);
    }
    layout::refresh_for_script(vm);
    if let Some(pane) = scroll::pane_of(page(vm), n) {
        let mut at = scroll::position(page(vm), pane);
        let x = x * zoom_of_pane(vm, Some(pane));
        *(if c.data == 0 { &mut at.0 } else { &mut at.1 }) = x;
        scroll::go(vm, pane, at);
    }
    Ok(Value::UNDEFINED)
}
fn edge(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_laid_out(vm, c)?;
    let r = ask(vm, |b, p| b.client_told(p, n)).unwrap_or_default();
    let by = zoom_of(vm, n);
    Ok(Value::num((r[c.data as usize] / by).round()))
}
/// Width and height of what is seen of an element, and of all that is in it.
fn size(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_laid_out(vm, c)?;
    let is_page = matches!(scroll::pane_of(page(vm), n), Some(Pane::Window(_)));
    let doc = page(vm).dom.node(n).doc;
    if is_page && doc == page(vm).main_doc() {
        layout::refresh_for_script(vm);
        let p = page(vm);
        let view = layout::viewport(p);
        let (mut w, mut h) = (view.width, view.height);
        if c.data >= 2 {
            let whole = scroll::page_size(p);
            (w, h) = (w.max(whole.0), h.max(whole.1));
        }
        return Ok(Value::num(if c.data % 2 == 0 { w } else { h }.round()));
    }
    let own = ask(vm, |b, p| {
        let [mut w, mut h] = b.client_size(p, n);
        if is_page {
            if let Some([vw, vh]) = crate::boxes::view_of(p, doc) {
                (w, h) = (vw, vh);
            }
        }
        if c.data >= 2 && !b.is_plain_inline(p, n) {
            let r = b.reach(
                p,
                if is_page {
                    p.dom.document_element(doc).unwrap_or(n)
                } else {
                    n
                },
            );
            (w, h) = (r[2] - r[0].min(0.0), r[3] - r[1].min(0.0));
            if !is_page {
                // What is not seen of a field does not count as hidden in it.
                let (all, told) = (b.client(p, n), b.client_told(p, n));
                (w, h) = (w - all[2] + told[2], h - all[3] + told[3]);
                // What is typed in a field has no box that would reach further.
                if b.is_line_field(p, n) {
                    w += b.typed_beyond(p, n).map_or(0.0, f64::from);
                }
            }
        }
        (w, h)
    });
    let (w, h) = match own {
        Some(s) => s,
        None => box_of(vm, n).map_or((0.0, 0.0), |r| (r.width, r.height)),
    };
    let by = if is_page { 1.0 } else { zoom_of(vm, n) };
    let side = if c.data % 2 == 0 { w } else { h };
    Ok(Value::num((side / by).round()))
}

const HTML_ATTRS: &[Attr] = &[
    ro("offsetParent", |vm, c| {
        let n = this_element(vm, c)?;
        let found = offset_parent(vm, n);
        Ok(wrap_or_null(vm, found))
    }),
    ro("offsetTop", offset).with(1),
    ro("offsetLeft", offset).with(0),
    ro("offsetWidth", offset).with(2),
    ro("offsetHeight", offset).with(3),
];
const HTML_METHODS: &[Method] = &[op("scrollParent", 0, |vm, c| {
    let n = this_laid_out(vm, c)?;
    let found = scroll_parent(vm, n);
    Ok(wrap_or_null(vm, found))
})];
/// The nearest element that scrolls what `n` is in. It may be in a tree that
/// the script does not know of, and then the next one outside of it counts.
fn scroll_parent(vm: &mut Vm, n: NodeId) -> Option<NodeId> {
    box_of(vm, n)?;
    let doc = page(vm).dom.node(n).doc;
    let whole = scroller(vm, doc);
    let p = page(vm);
    if whole == Some(n) || p.dom.document_element(doc) == Some(n) {
        return None;
    }
    if layout::own(p).is_none() {
        return whole;
    }
    let p = page(vm);
    let mut panes = scroll::panes_around(p, n).into_iter();
    let first = panes.find(|pane| match pane {
        Pane::Window(_) => true,
        Pane::Element(e) => is_open_to(p, n, *e),
    })?;
    match first {
        Pane::Window(_) => whole,
        Pane::Element(e) => Some(e),
    }
}
/// Whether an element is in one of the trees that another is in, from the
/// inside out, so that whoever has the other one may be told of it.
fn is_open_to(p: &Page, n: NodeId, a: NodeId) -> bool {
    let mut root = p.dom.root(n);
    loop {
        if p.dom.root(a) == root {
            return true;
        }
        match p.dom.shadow(root) {
            Some(s) => root = p.dom.root(s.host),
            None => return false,
        }
    }
}
/// The element that `offsetTop` is measured from. One in a tree that the
/// script may not look into is passed over.
fn offset_parent(vm: &mut Vm, n: NodeId) -> Option<NodeId> {
    let there = box_of(vm, n).is_some();
    let p = page(vm);
    let doc = p.dom.node(n).doc;
    let body = p.dom.body(doc);
    let is_body = p.dom.is_html(n, &local_name!("body"));
    if !there || is_body || p.dom.document_element(doc) == Some(n) {
        return None;
    }
    let own = p.part_ref::<Boxes>();
    if own.is_some_and(|b| b.is_fixed(p, n)) {
        return None;
    }
    let is_static = own.is_none_or(|b| !b.is_positioned(n));
    let open_to = |a: NodeId| is_open_to(p, n, a);
    let is_zoomed = cascade::is_any_zoomed();
    let mut between = Vec::new();
    // What a script may not look into can still fix it to the window, and then
    // its place is told from there.
    let found = crate::focus::flat_ancestors(p, n)
        .skip(1)
        .filter(|&a| p.dom.is_element(a))
        .take_while(|&a| open_to(a) || !own.is_some_and(|b| b.is_fixed(p, a)))
        .filter(|&a| open_to(a))
        .inspect(|&a| {
            if is_zoomed {
                between.push(a);
            }
        })
        .find(|&a| {
            Some(a) == body
                || own.is_some_and(|b| b.is_positioned(a))
                || is_static
                    && [local_name!("td"), local_name!("th"), local_name!("table")]
                        .iter()
                        .any(|t| p.dom.is_html(a, t))
        });
    if between.is_empty() {
        return found;
    }
    // Something of another size is measured from as well, as its numbers mean
    // other lengths.
    let by = zoom_of(vm, n);
    let other = between
        .into_iter()
        .find(|&a| (zoom_of(vm, a) - by).abs() > 1e-6);
    other.or(found)
}
fn offset(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_laid_out(vm, c)?;
    if layout::own(page(vm)).is_none() {
        let r = box_of(vm, n).unwrap_or_default();
        let at = page(vm).part::<Ui>().scroll;
        let all = [r.x + at.0, r.y + at.1, r.width, r.height];
        return Ok(Value::num(all[c.data as usize].round()));
    }
    if c.data >= 2 {
        let r = ask(vm, |b, p| b.offset_size(p, n)).unwrap_or_default();
        let by = zoom_of(vm, n);
        return Ok(Value::num((r[c.data as usize - 2] / by).round()));
    }
    let up = offset_parent(vm, n);
    let p = page(vm);
    let body = p.dom.body(p.dom.node(n).doc);
    if Some(n) == body {
        return Ok(Value::ZERO);
    }
    // Places in a body that is not positioned are told from the page.
    let up = up
        .filter(|&u| Some(u) != body || p.part_ref::<Boxes>().is_some_and(|b| b.is_positioned(u)));
    let at = ask(vm, |b, p| b.has_box(n).then(|| b.between(p, n, up))).flatten();
    let by = zoom_of(vm, n);
    Ok(Value::num(
        (at.unwrap_or_default()[c.data as usize] / by).round(),
    ))
}

/// The part of the page that is in view. It cannot be made larger with two
/// fingers without the page being told, so it is always all of the window.
pub static VISUAL_VIEWPORT: Interface = Interface {
    name: "VisualViewport",
    parent: Some(&crate::event::EVENT_TARGET),
    attrs: &[
        ro("offsetLeft", in_view).with(0),
        ro("offsetTop", in_view).with(0),
        ro("pageLeft", in_view).with(1),
        ro("pageTop", in_view).with(2),
        ro("width", in_view).with(3),
        ro("height", in_view).with(4),
        ro("scale", in_view).with(5),
        crate::handler::on("onresize"),
        crate::handler::on("onscroll"),
        crate::handler::on("onscrollend"),
    ],
    ..INTERFACE
};
fn in_view(vm: &mut Vm, c: &Call) -> Res<Value> {
    layout::wait_for(vm, What::Boxes)?;
    this_single(vm, c, &VISUAL_VIEWPORT)?;
    let framed = page(vm).document;
    let framed = framed.filter(|_| vm.realm() != crate::windows::MAIN);
    let (view, at) = match framed {
        // What a frame shows is as large as the page around it makes it.
        Some(doc) => {
            layout::refresh_for_script(vm);
            let s = crate::css::watch::screen_of(vm, doc);
            let at = scroll::position(page(vm), Pane::Window(doc));
            (Rect::new(0.0, 0.0, s.width, s.height), at)
        }
        None => {
            let p = page(vm);
            (layout::viewport(p), p.part::<Ui>().scroll)
        }
    };
    Ok(Value::num(match c.data {
        0 => 0.0,
        1 => at.0,
        2 => at.1,
        3 => view.width,
        4 => view.height,
        _ => 1.0,
    }))
}

/// Tells the running window that it has another size, and then what stands for
/// the part of it that is in view.
pub fn tell_resized(vm: &mut Vm) -> Res<()> {
    use crate::event::{fire, Target, QUIET};
    fire(vm, Target::Obj(vm.global), "resize", QUIET)?;
    if let Some(view) = page(vm).part::<Around>().view {
        fire(vm, Target::Obj(view), "resize", QUIET)?;
    }
    Ok(())
}

/// The element that scripts scroll a document by.
pub fn scroller(vm: &mut Vm, doc: NodeId) -> Option<NodeId> {
    let dom = &page(vm).dom;
    let is_old = crate::document::is_old(dom, doc);
    let n = match is_old {
        true => dom.body(doc),
        false => dom.document_element(doc),
    }?;
    if is_old && layout::is_there(page(vm)) {
        // A body that scrolls by itself does not stand for the page.
        layout::refresh_for_script(vm);
        let pane = scroll::pane_of(page(vm), n);
        return matches!(pane, Some(Pane::Window(_))).then_some(n);
    }
    Some(n)
}
const DOCUMENT_ATTRS: &[Attr] = &[ro("scrollingElement", |vm, c| {
    let doc = this_document(vm, c)?;
    let n = scroller(vm, doc);
    Ok(wrap_or_null(vm, n))
})];
/// What is at a place in view, which documents and shadow roots tell.
pub const AT_POINT: &[Method] = &[
    op("elementFromPoint", 2, |vm, c| {
        let all = at_point(vm, c, true)?;
        Ok(wrap_or_null(vm, all.first().copied()))
    }),
    op("elementsFromPoint", 2, |vm, c| {
        let all = at_point(vm, c, false)?;
        let all = all.into_iter().map(|n| wrap(vm, n)).collect();
        Ok(vm.new_array(all).into())
    }),
];
/// Whether an element's box covers a place in view. One without a box covers
/// every place, since nobody can tell.
pub fn is_over(vm: &mut Vm, n: NodeId, (x, y): (f64, f64)) -> bool {
    layout::refresh_for_script(vm);
    layout::element(page(vm), n).is_none_or(|b| {
        let r = b.border;
        (r.x..r.x + r.width).contains(&x) && (r.y..r.y + r.height).contains(&y)
    })
}
/// The topmost of them.
pub fn topmost(vm: &mut Vm, c: &Call, at: (f64, f64)) -> Res<Option<NodeId>> {
    layout::wait_for(vm, What::Boxes)?;
    let root = crate::conv::this_node(vm, c)?;
    let doc = page(vm).dom.node(root).doc;
    let all = under(vm, doc, at);
    Ok(seen_from(vm, root, all).first().copied())
}
/// The elements at a place in view, the topmost first, and with `texts` also
/// those that have a text there.
fn at_point(vm: &mut Vm, c: &Call, texts: bool) -> Res<Vec<NodeId>> {
    layout::wait_for(vm, What::Boxes)?;
    let root = crate::conv::this_node(vm, c)?;
    let doc = page(vm).dom.node(root).doc;
    need(vm, c, 2)?;
    let (x, y) = (c.arg(vm, 0), c.arg(vm, 1));
    let (x, y) = (crate::conv::double(vm, x)?, crate::conv::double(vm, y)?);
    let all = lying(vm, doc, (x, y), texts);
    Ok(seen_from(vm, root, all))
}
/// Whether a place is in what is seen of a document.
pub fn is_in_view(p: &crate::page::Page, doc: NodeId, (x, y): (f64, f64)) -> bool {
    let view = match crate::boxes::view_of(p, doc) {
        Some([w, h]) => Rect::new(0.0, 0.0, w, h),
        None if doc == p.main_doc() => layout::viewport(p),
        None => return false,
    };
    // The lower and the right edge belong to what is not in view any more.
    (0.0..view.width).contains(&x) && (0.0..view.height).contains(&y)
}
/// The one thing at a place in the window that `near` is in, for whoever knows
/// that the page may have changed under it.
pub fn hit(vm: &mut Vm, near: Option<NodeId>, at: (f64, f64)) -> Option<NodeId> {
    let p = page(vm);
    layout::own(p)?;
    let mut doc = near.map_or(p.main_doc(), |n| p.dom.node(n).doc);
    while let Some(f) = crate::frame::around(p, doc) {
        doc = p.dom.node(f).doc;
    }
    under(vm, doc, at).first().copied()
}
/// What was opened over the page is touched wherever its backdrop is, and that
/// is everywhere below it. What opens by a control to choose by leaves the rest
/// of the page to be touched, as any popover does.
fn backdrops(vm: &mut Vm, doc: NodeId, all: &mut Vec<NodeId>) {
    let mut tops = crate::popover::top_layer(page(vm));
    let dom = &page(vm).dom;
    tops.retain(|&n| dom.node(n).doc == doc);
    tops.retain(|&n| crate::css::based::host_of_picker(dom, n).is_none());
    let mut above = Vec::new();
    for n in tops.into_iter().rev() {
        above.push(n);
        if !has_backdrop(vm, n) || all.contains(&n) {
            continue;
        }
        let p = page(vm);
        let is_above = |&e: &NodeId| flat_ancestors(p, e).any(|a| above.contains(&a));
        let i = all.iter().position(|e| !is_above(e)).unwrap_or(all.len());
        all.insert(i, n);
    }
}
/// The parts of a drawing lie over the drawing itself.
fn in_drawings(vm: &mut Vm, all: &mut Vec<NodeId>, at: (f64, f64)) {
    let svg = local_name!("svg");
    let is_one = |vm: &mut Vm, n: NodeId| {
        let e = page(vm).dom.element(n);
        e.is_some_and(|e| e.name.ns == ns!(svg) && e.name.local == svg)
    };
    let mut i = 0;
    while i < all.len() {
        if is_one(vm, all[i]) {
            let parts = crate::svg::hit::under(vm, all[i], at);
            if page(vm).dom.foreign {
                i = among_shapes(page(vm), all, i, parts) + 1;
                continue;
            }
            let many = parts.len();
            all.splice(i..i, parts);
            i += many;
        }
        i += 1;
    }
}
/// Puts the shapes that were met in a drawing before it, and the boxes in it to
/// where those they are in stand among the shapes. Tells where the drawing is
/// then.
fn among_shapes(p: &Page, all: &mut Vec<NodeId>, svg: usize, parts: Vec<NodeId>) -> usize {
    let drawing = all[svg];
    let holder = |n: NodeId| {
        flat_ancestors(p, n)
            .find(|&a| crate::boxes::foreign::drawing_of(&p.dom, a) == Some(drawing))
    };
    let mut from = svg;
    let mut boxes: Vec<(NodeId, NodeId)> = Vec::new();
    while let Some(h) = from.checked_sub(1).and_then(|i| holder(all[i])) {
        from -= 1;
        boxes.push((h, all[from]));
    }
    boxes.reverse();
    let mut sorted = Vec::with_capacity(boxes.len() + parts.len());
    // What reaches out of the one it is in has no place among the shapes there.
    let (inside, beyond): (Vec<(NodeId, NodeId)>, Vec<(NodeId, NodeId)>) =
        boxes.iter().partition(|b| parts.contains(&b.0));
    sorted.extend(beyond.iter().map(|b| b.1));
    for n in parts {
        let own = inside.iter().filter(|b| b.0 == n).map(|b| b.1);
        sorted.extend(own.filter(|&b| b != n));
        sorted.push(n);
    }
    let many = sorted.len();
    all.splice(from..svg, sorted);
    from + many
}
/// The areas of a map lie over the image that names it.
fn on_maps(vm: &mut Vm, all: &mut Vec<NodeId>, at: (f64, f64)) {
    let mut i = 0;
    while i < all.len() {
        if let Some(area) = crate::maps::area_at(vm, all[i], at) {
            all.insert(i, area);
            i += 1;
        }
        i += 1;
    }
}
fn has_backdrop(vm: &mut Vm, n: NodeId) -> bool {
    let name = kobo_dom::select::PseudoElement {
        name: "backdrop".into(),
        arg: None,
    };
    let k = (n, cascade::pseudo(vm, &std::rc::Rc::new(name)));
    let mut says = |name: &str, word: &str| &*cascade::named(vm, k, name) == word;
    !says("display", "none") && !says("pointer-events", "none") && says("visibility", "visible")
}
/// The elements of a document at a place in what is seen of it.
pub fn under(vm: &mut Vm, doc: NodeId, at: (f64, f64)) -> Vec<NodeId> {
    lying(vm, doc, at, false)
}
fn lying(vm: &mut Vm, doc: NodeId, (x, y): (f64, f64), texts: bool) -> Vec<NodeId> {
    layout::refresh_for_script(vm);
    let p = page(vm);
    if !is_in_view(p, doc, (x, y)) {
        return Vec::new();
    }
    // Pictures of the page lie over it while one view passes into another, and
    // what they are of is not seen itself.
    let mut unseen = Vec::new();
    if let Some(root) = p.dom.document_element(doc) {
        use crate::css::views::{hides, Hides};
        match hides(vm, root, (x, y)) {
            Some(Hides::All) => return vec![root],
            Some(Hides::These(all)) => unseen = all,
            None => {}
        }
    }
    let p = page(vm);
    if layout::own(p).is_some() {
        let mut found = ask(vm, |b, p| b.at(p, doc, (x, y), texts)).unwrap_or_default();
        let mut shapes = crate::boxes::shapes::Shapes::default();
        found.retain(|f| f.part.is_some() || shapes.leave(vm, f.node, (x, y)));
        let mut all: Vec<NodeId> = found.iter().map(|f| f.node).collect();
        // Drawings that let touches through themselves, but maybe not what is
        // in them.
        let passed = found.iter().filter(|f| !f.is_touched).map(|f| f.node);
        let passed: Vec<NodeId> = passed.collect();
        backdrops(vm, doc, &mut all);
        in_drawings(vm, &mut all, (x, y));
        on_maps(vm, &mut all, (x, y));
        all.retain(|n| !passed.contains(n) && !crate::focus::is_inert(page(vm), *n));
        if !unseen.is_empty() {
            let p = page(vm);
            let is_unseen = |n: NodeId| unseen.contains(&n);
            all.retain(|&n| !is_unseen(n) && !flat_ancestors(p, n).any(is_unseen));
        }
        let root = page(vm).dom.document_element(doc);
        if root.is_some_and(|r| !all.contains(&r)) {
            all.extend(root);
        }
        return all;
    }
    let holds = |n: NodeId| {
        layout::element(p, n).is_some_and(|b| {
            let r = b.border;
            (r.x..r.x + r.width).contains(&x) && (r.y..r.y + r.height).contains(&y)
        })
    };
    let mut all: Vec<NodeId> = match layout::is_there(p) {
        true => p.dom.descendants(doc).filter(|&n| holds(n)).collect(),
        false => Vec::new(),
    };
    // Whatever is in view and holds nothing else belongs to the page as such.
    let root = root(p);
    all.retain(|&n| Some(n) != root);
    all.reverse();
    all.extend(root);
    all
}
/// What a script may see of them from a document or a shadow tree: the hosts of
/// those in shadow trees that it is not in itself.
fn seen_from(vm: &mut Vm, root: NodeId, all: Vec<NodeId>) -> Vec<NodeId> {
    let dom = &page(vm).dom;
    let up = |r: &NodeId| dom.shadow(*r).map(|s| dom.root(s.host));
    let around: Vec<NodeId> = std::iter::successors(Some(root), up).collect();
    let mut out: Vec<NodeId> = Vec::new();
    for mut n in all {
        let found = loop {
            let own = dom.root(n);
            if around.contains(&own) {
                break Some(n);
            }
            match dom.shadow(own) {
                Some(s) => n = s.host,
                None => break None,
            }
        };
        // What is made beside the contents of an element, and what is in its
        // shadow tree, may lie over others that lie over the element.
        if let Some(n) = found.filter(|n| out.last() != Some(n)) {
            out.push(n);
        }
    }
    out
}

/// The range that a script asks for its place, with what is in it laid out.
fn this_range(vm: &mut Vm, c: &Call) -> Res<((NodeId, u32), (NodeId, u32))> {
    layout::wait_for(vm, What::Boxes)?;
    let r = crate::range::this(vm, c)?.get();
    let mut again = false;
    for n in [r.0 .0, r.1 .0] {
        again |= crate::boxes::unseen::ask(vm, n);
    }
    if again {
        layout::wait_for(vm, What::Boxes)?;
    }
    Ok(r)
}
const RANGE_METHODS: &[Method] = &[
    op("getClientRects", 0, |vm, c| {
        let r = this_range(vm, c)?;
        let all = range_rects(vm, r, false);
        Ok(rect_list(vm, &all))
    }),
    op("getBoundingClientRect", 0, |vm, c| {
        let r = this_range(vm, c)?;
        let all = range_rects(vm, r, false);
        let r = crate::boxes::query::joined(&all);
        Ok(crate::rect::object(vm, r))
    }),
];
/// Where the text stands that is marked, for whoever paints that.
pub fn marked(vm: &mut Vm) -> Vec<Rect> {
    match crate::selection::ordered(vm) {
        Some((start, end)) if start != end => range_rects(vm, (start, end), true),
        _ => Vec::new(),
    }
}
/// The same for what is marked in the text field with the focus. Its letters are
/// no part of the tree, so no range tells of them. What is scrolled out of the
/// field is not seen.
pub fn marked_in_field(vm: &mut Vm) -> Vec<Rect> {
    let Some(n) = crate::field::focused(page(vm)) else {
        return Vec::new();
    };
    let p = page(vm);
    // A date is painted in parts and not as it is written.
    let is_date = !crate::field::is_area(p, n) && crate::forms::input_type(&p.dom, n).is_temporal();
    let (text, from, to) = crate::field::content(p, n);
    if is_date || from >= to {
        return Vec::new();
    }
    let all = ask(vm, |b, p| b.typed_rects(p, n, &text, (from, to))).unwrap_or_default();
    let Some(field) = box_of(vm, n) else {
        return Vec::new();
    };
    let seen = all.into_iter().filter_map(|r| {
        let (x, y) = (r.x.max(field.x), r.y.max(field.y));
        let (right, end) = (
            (r.x + r.width).min(field.x + field.width),
            (r.y + r.height).min(field.y + field.height),
        );
        (right > x && end > y).then(|| Rect::new(x, y, right - x, end - y))
    });
    seen.collect()
}
/// The first node with something in a range, and the one after the last.
pub fn ends_of_walk(
    dom: &kobo_dom::Dom,
    start: (NodeId, u32),
    end: (NodeId, u32),
) -> (Option<NodeId>, Option<NodeId>) {
    let behind = match dom.is_text(end.0) {
        true => None,
        false => dom.children(end.0).nth(end.1 as usize),
    };
    let behind = behind.or_else(|| dom.after(end.0, dom.root(end.0)));
    let first = match dom.is_text(start.0) {
        true => Some(start.0),
        false => dom
            .children(start.0)
            .nth(start.1 as usize)
            .or_else(|| dom.after(start.0, dom.root(start.0))),
    };
    (first, behind)
}
/// Whether an element has no box, but what is in it does.
fn is_open(p: &Page, n: NodeId) -> bool {
    let b = p.part_ref::<Boxes>();
    b.is_some_and(|b| b.is_open(n))
}
/// The boxes of all elements in a range, and those of the text between.
pub fn range_rects(
    vm: &mut Vm,
    (start, end): ((NodeId, u32), (NodeId, u32)),
    only_text: bool,
) -> Vec<Rect> {
    let p = page(vm);
    if layout::own(p).is_none() || !p.dom.node(start.0).connected {
        return Vec::new();
    }
    let dom = &p.dom;
    // From the first node with something in the range to the one after it. A
    // range over a deep page has as many ends of elements in it as the page, so
    // each node is told by what it is and not by where it stands.
    let (mut at, behind) = ends_of_walk(dom, start, end);
    let not_whole: HashSet<NodeId> = std::iter::once(end.0).chain(dom.ancestors(end.0)).collect();
    let mut parts = Vec::new();
    let mut has_drawing = false;
    // What follows after the last element that is in it as a whole.
    let mut whole_to: Option<Option<NodeId>> = None;
    while let Some(n) = at.filter(|&n| Some(n) != behind) {
        if whole_to == Some(Some(n)) {
            whole_to = None;
        }
        has_drawing |= dom.element(n).is_some_and(|e| e.name.ns == ns!(svg));
        if dom.is_text(n) {
            let from = if n == start.0 { start.1 } else { 0 };
            let to = if n == end.0 { end.1 } else { dom.length(n) };
            parts.push((n, Some((from, to))));
        } else if dom.is_element(n) {
            // Only those that are in it as a whole, and not what is in them
            // a second time.
            // One that stands in no box of its own has them for it.
            let is_whole = whole_to.is_none() && !not_whole.contains(&n);
            if !only_text && is_whole && !is_open(p, n) {
                parts.push((n, None));
                whole_to = Some(dom.after(n, dom.root(n)));
            }
        }
        at = dom.following(n, dom.root(n));
    }
    // Letters of drawings have no boxes, and each stands where it was put. Nor
    // have the shapes there.
    let is_drawn = |n: NodeId| {
        let up = dom.parent(n).and_then(|u| dom.element(u));
        up.is_some_and(|e| e.name.ns == ns!(svg))
    };
    let of_drawings: Vec<bool> = parts
        .iter()
        .map(|(n, text)| text.is_some() && is_drawn(*n))
        .collect();
    let is_shape = |n: NodeId| dom.element(n).is_some_and(|e| e.name.ns == ns!(svg));
    let shapes: Vec<NodeId> = match has_drawing && !only_text {
        true => {
            let whole = parts
                .iter()
                .filter(|(n, text)| text.is_none() && is_shape(*n));
            whole.map(|p| p.0).collect()
        }
        false => Vec::new(),
    };
    let mut drawn: HashMap<NodeId, Vec<Rect>> = HashMap::new();
    for ((n, text), _) in parts.iter().zip(of_drawings).filter(|p| p.1) {
        if let Some((from, to)) = *text {
            let all = crate::svg::letters_in_view(vm, *n, from, to);
            drawn.insert(*n, all.unwrap_or_default());
        }
    }
    for n in shapes {
        if let Some(r) = box_of(vm, n) {
            drawn.insert(n, vec![r]);
        }
    }
    ask(vm, |b, p| {
        let mut out = Vec::new();
        for (n, text) in parts {
            match text {
                Some(_) if drawn.contains_key(&n) => {
                    out.extend(drawn.remove(&n).into_iter().flatten())
                }
                Some((from, to)) => out.extend(b.text_rects(p, n, from, to)),
                None if b.has_box(n) => out.extend(b.rects(p, n)),
                None => out.extend(drawn.remove(&n).into_iter().flatten()),
            }
        }
        out
    })
    .unwrap_or_default()
}

pub fn install(vm: &mut Vm) {
    let on: [(&'static Interface, &[Attr], &[Method]); 8] = [
        (&crate::element::ELEMENT, ATTRS, METHODS),
        (&crate::html::HTML_ELEMENT, HTML_ATTRS, HTML_METHODS),
        (&crate::document::DOCUMENT, DOCUMENT_ATTRS, AT_POINT),
        (&crate::document::DOCUMENT, &[], crate::caret_at::METHODS),
        (&crate::range::RANGE, &[], RANGE_METHODS),
        (&crate::element::ELEMENT, &[], crate::quads::METHODS),
        (&crate::node::TEXT, &[], crate::quads::METHODS),
        (&crate::document::DOCUMENT, &[], crate::quads::METHODS),
    ];
    for (i, attrs, methods) in on {
        let proto = crate::idl::install(vm, i);
        crate::idl::members(vm, proto, attrs, methods);
    }
    crate::idl::install(vm, &RECT_LIST);
    crate::idl::install(vm, &crate::caret_at::CARET_POSITION);
    let view = single(vm, &VISUAL_VIEWPORT);
    page(vm).part::<Around>().view = Some(view);
    let global = vm.global;
    let attr = ro("visualViewport", |vm, _| {
        let view = page(vm).part::<Around>().view;
        Ok(view.map_or(Value::NULL, Value::from))
    });
    crate::idl::members(vm, global, &[attr.replaceable()], &[]);
}
