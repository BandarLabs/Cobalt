//! Windows of their own that a page opens with `window.open`, or with a link
//! or form that is meant for a window nobody has.
//!
//! Such a window is kept as a frame is, under an element that is in no
//! document, so that all that works for frames works for it. It has nothing
//! around it: it is its own `top` and `parent`, and it stays when the page
//! that opened it moves on. The program that shows the page decides whether
//! there are such windows at all; see [`Options::popups`].
//!
//! [`Options::popups`]: crate::live::Options::popups

use super::{ask_to_leave, begin_empty, ensure, frame, frame_at, frames, go, leave_all};
use super::{may_open, remove, window_of};
use super::{Frame, NodeId, Rules};
use crate::ask::Navigation;
use crate::event::{fire, Target, QUIET};
use crate::focus::integer;
use crate::page::{page, Page, Part};
use crate::windows::{seen_from, Origin, MAIN};
use kobo_dom::Text;
use kobo_js::{RealmId, Res, Value, Vm};
use std::any::Any;

/// What sets a window apart from a frame.
pub struct Popup {
    /// Who an empty page in it acts for, and what addresses in it are
    /// relative to.
    pub(super) origin: Origin,
    pub(super) base: String,
    pub(super) address: String,
    /// Whether an empty page in it has come as safely as the one that opened it
    /// and all around that.
    pub(super) safe: bool,
    pub(super) rules: Rules,
    /// Those of one group can find each other by name.
    pub(super) group: u32,
    /// The frame that it was opened from, which a sandbox lets send it
    /// somewhere. No other one that finds it later may.
    pub(super) maker: Option<NodeId>,
    /// What its page wants of those who know the window.
    pub(super) contact: super::contact::Contact,
    /// The same before the answer for the page that is coming was there.
    pub(super) before: Option<super::kept::Before>,
    pub place: Place,
    /// Somebody has led it where it is about to go, or has led it before and
    /// has not been brought to a passage by that so far.
    pub(super) led: bool,
    /// It has gone as far as its scripts know, though its page is still there.
    closing: bool,
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Opener {
    Page,
    Frame(NodeId),
}
impl Opener {
    fn of(own: Option<NodeId>) -> Opener {
        own.map_or(Opener::Page, Opener::Frame)
    }
    /// What the program must not let go of while the window is there.
    pub(super) fn node(&self) -> Option<NodeId> {
        match self {
            Opener::Frame(n) => Some(*n),
            Opener::Page => None,
        }
    }
}
/// Where a window is on the screen and what it shows around its page.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Place {
    pub left: i32,
    pub top: i32,
    pub width: i32,
    pub height: i32,
    pub bars: bool,
}
/// No window is made smaller than this, in either direction.
const SMALLEST: i32 = 100;

/// What the last argument of `open` asks for: names with their values, in
/// small letters.
pub struct Features(Vec<(String, String)>);
impl Features {
    pub fn read(text: &str) -> Features {
        let is_break = |c: char| c.is_ascii_whitespace() || matches!(c, '=' | ',');
        let text = text.to_ascii_lowercase();
        let mut rest = &*text;
        let mut all: Vec<(String, String)> = Vec::new();
        loop {
            rest = rest.trim_start_matches(is_break);
            if rest.is_empty() {
                return Features(all);
            }
            let (key, after) = rest.split_at(rest.find(is_break).unwrap_or(rest.len()));
            // A value follows when only spaces are before the `=`.
            let gap = after.find(|c: char| !c.is_ascii_whitespace());
            let mut value = "";
            rest = after;
            if let Some(after) = gap.and_then(|i| after[i..].strip_prefix('=')) {
                let start = after
                    .find(|c| c == ',' || !is_break(c))
                    .unwrap_or(after.len());
                let after = &after[start..];
                (value, rest) = after.split_at(after.find(is_break).unwrap_or(after.len()));
            }
            let key = match key {
                "screenx" => "left",
                "screeny" => "top",
                "innerwidth" => "width",
                "innerheight" => "height",
                other => other,
            };
            all.retain(|x| x.0 != key);
            all.push((key.into(), value.into()));
        }
    }
    fn value(&self, name: &str) -> Option<&str> {
        self.0.iter().find(|x| x.0 == name).map(|x| &*x.1)
    }
    pub fn has(&self, name: &str) -> bool {
        self.is_on(name, false)
    }
    fn is_on(&self, name: &str, otherwise: bool) -> bool {
        match self.value(name) {
            None => otherwise,
            Some("" | "yes" | "true") => true,
            Some(v) => integer(&Text::from(v)).is_some_and(|n| n != 0),
        }
    }
    /// Whether nobody is to know who opened the window.
    pub fn is_alone(&self) -> bool {
        self.has("noopener") || self.has("noreferrer")
    }
    /// Whether a small window with little around its page is meant.
    fn is_small(&self) -> bool {
        let apart = |k: &str| matches!(k, "noopener" | "noreferrer");
        if self.0.iter().all(|x| apart(&x.0)) {
            return false;
        }
        if self.value("popup").is_some() {
            return self.has("popup");
        }
        !(self.has("location") || self.has("toolbar"))
            || !self.has("menubar")
            || !self.is_on("resizable", true)
            || !self.has("scrollbars")
            || !self.has("status")
    }
    fn place(&self, p: &Page) -> Place {
        let number = |name| self.value(name).and_then(|v| integer(&Text::from(v)));
        let side = |name, whole: u32| match number(name) {
            Some(n) if n != 0 => n.max(SMALLEST),
            _ => whole as i32,
        };
        Place {
            left: number("left").unwrap_or(0).max(0),
            top: number("top").unwrap_or(0).max(0),
            width: side("width", p.options.width),
            height: side("height", p.options.height),
            bars: self.is_alone() || !self.is_small(),
        }
    }
}

pub fn of(p: &Page, n: NodeId) -> Option<&Popup> {
    frame(p, n)?.popup.as_deref()
}
/// Whether the document is an empty page in a window that was opened by one that
/// had not come safely.
pub fn is_unsafe(p: &Page, doc: NodeId) -> bool {
    let is_empty = |d: &kobo_dom::DocumentData| d.url.starts_with("about:");
    let of = super::frame_of(p, doc).and_then(|n| of(p, n));
    of.is_some_and(|w| !w.safe) && p.dom.document(doc).is_some_and(is_empty)
}
/// The same for the window of a realm.
pub fn at(p: &Page, r: RealmId) -> Option<&Popup> {
    of(p, frame_at(p, r)?)
}
fn change(vm: &mut Vm, r: RealmId, what: impl FnOnce(&mut Popup)) {
    let Some(n) = frame_at(page(vm), r) else {
        return;
    };
    let popup = frames(vm).of.get_mut(&n).and_then(|f| f.popup.as_mut());
    if let Some(p) = popup {
        what(p);
    }
}
/// The window that a frame is in, whichever way down: one of its own, or
/// `None` for the page itself.
pub fn top_of(p: &Page, own: Option<NodeId>) -> Option<NodeId> {
    let mut at = own?;
    while of(p, at).is_none() {
        at = super::frame_of(p, p.dom.node(at).doc)?;
    }
    Some(at)
}

/// The windows that were opened, in that order.
#[derive(Default)]
struct Order(Vec<NodeId>);
impl Part for Order {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn freed(&mut self, gone: &dyn Fn(NodeId) -> bool) {
        self.0.retain(|&n| !gone(n));
    }
}
/// The window that lies over the page, for a program that shows them: the last
/// one that was opened. While it still waits for its page there is nothing to
/// see in it, and what is below stays in front.
pub fn front(p: &Page) -> Option<NodeId> {
    if !p.options.shows_windows {
        return None;
    }
    let all = &p.part_ref::<Order>()?.0;
    all.iter().rev().copied().find(|&n| {
        let Some(f) = frame(p, n) else { return false };
        let open = f.popup.as_ref().is_some_and(|w| !w.closing);
        let body = || p.dom.body(f.doc).and_then(|b| p.dom.first(b));
        open && (!f.first || body().is_some())
    })
}
/// The document in it, or that of the page.
pub fn front_doc(p: &Page) -> NodeId {
    let own = front(p).and_then(|n| frame(p, n));
    own.map_or_else(|| p.main_doc(), |f| f.doc)
}
/// Closes the window in front, as somebody does who has seen enough of it.
pub fn close_front(vm: &mut Vm) -> bool {
    let Some(n) = front(page(vm)) else {
        return false;
    };
    close(vm, n);
    true
}

/// Opens a window from the one of a realm. It goes to the address in `to`, or
/// stays empty when there is none. Nothing opens when a sandbox forbids it or
/// the program wants no other windows. `by` is the window whose script sends it
/// there, which need not be the one that it is opened from.
pub fn open(
    vm: &mut Vm,
    (from, by): (RealmId, RealmId),
    to: Option<Navigation>,
    name: &Text,
    features: &Features,
    alone: bool,
) -> Option<NodeId> {
    let p = page(vm);
    if !p.options.popups || !may_open(p, from) || super::windows(p).len() > p.options.most_windows {
        return None;
    }
    let shown = p.options.shows_windows;
    let own = frame_at(p, from);
    let (base, address, safe) = vm.in_realm(from, |vm| {
        let doc = page(vm).doc();
        let base = crate::document::base_url(vm, doc);
        let safe = crate::window::is_secure(vm);
        (base, crate::windows::address(vm), safe)
    });
    let p = page(vm);
    let origin = p.origin_of(from)?.clone();
    let rules = match super::rules_of(p, own) {
        rules if rules.escapes => Rules::FREE,
        rules => rules,
    };
    let mut place = features.place(p);
    if shown {
        // It covers the page, however small it wants to be.
        (place.left, place.top) = (0, 0);
        place.width = p.options.width as i32;
        place.height = p.options.height as i32;
    }
    let (contact, _) = super::contact::at_first(p, own, &origin);
    let origin = if alone { super::new_origin(vm) } else { origin };
    let group = match alone {
        true => super::new_group(vm),
        false => super::group(page(vm), own),
    };
    let popup = Popup {
        origin,
        base,
        address,
        safe,
        rules,
        group,
        maker: own.filter(|_| !alone),
        contact,
        before: None,
        place,
        led: false,
        closing: false,
    };
    // An address like this names the page that is there anyway.
    let (to, blank) = match to {
        Some(to) if to.url.starts_with("about:blank") => (None, Some(to.url)),
        to => (to, None),
    };
    let main = page(vm).main_doc();
    let holder = kobo_dom::tree::html_name("iframe");
    let n = page(vm).dom.make_element(main, holder);
    let opener = (!alone).then(|| Opener::of(own));
    begin_empty(vm, n, false, opener, Some(Box::new(popup)));
    page(vm).part::<Order>().0.push(n);
    if !name.eq_ignore_case("_blank") {
        super::set_name(vm, n, name.clone());
    }
    if let Some(url) = blank {
        let doc = frame(page(vm), n)?.doc;
        if let Some(d) = page(vm).dom.document_mut(doc) {
            d.url = url;
        }
    }
    if !alone {
        crate::storage::copy_session(vm, own, n);
    }
    let is_led = vm.in_realm(from, |vm| crate::ui::activation(page(vm)).1);
    crate::ui::consume_activation(page(vm));
    window_of(vm, n)?;
    crate::focus::windows::opened(vm, n);
    if let Some(mut to) = to {
        to.by_reader |= is_led;
        go(vm, n, to, Some(by));
    }
    Some(n)
}

/// Whether the page that comes into a window may bring its reader to a passage.
/// That uses up what the reader did to get there.
pub(super) fn leads_to_passages(p: &mut Page, n: NodeId) -> bool {
    let Some(f) = p.part::<super::Frames>().of.get_mut(&n) else {
        return false;
    };
    let is_alone = f.opener.is_none();
    let popup = f.popup.as_mut().filter(|_| is_alone);
    popup.is_some_and(|w| std::mem::take(&mut w.led))
}
/// `window.opener` of the running window, as it may see it.
pub fn opener(vm: &mut Vm) -> Value {
    let own = vm.realm();
    let p = page(vm);
    let opener = frame_at(p, own).and_then(|n| frame(p, n)?.opener);
    let r = match opener {
        None => return Value::NULL,
        Some(Opener::Page) => MAIN,
        Some(Opener::Frame(n)) => match ensure(vm, n) {
            Some(r) => r,
            None => return Value::NULL,
        },
    };
    seen_from(vm, r, own)
}
/// A script wants the running window to forget who opened it.
pub fn forget_opener(vm: &mut Vm) {
    let r = vm.realm();
    if let Some(n) = frame_at(page(vm), r) {
        set_opener(vm, n, None);
    }
}
/// The window of a realm has used `open` for a window that was there already.
pub fn used_by(vm: &mut Vm, n: NodeId, by: RealmId) {
    let own = frame_at(page(vm), by);
    if own != Some(n) {
        set_opener(vm, n, Some(Opener::of(own)));
    }
}
fn set_opener(vm: &mut Vm, n: NodeId, opener: Option<Opener>) {
    if let Some(f) = frames(vm).of.get_mut(&n) {
        f.opener = opener;
    }
}
/// Moves the running window, or changes its size.
pub fn set_place(vm: &mut Vm, what: impl FnOnce(&mut Place)) {
    let r = vm.realm();
    let (mut old, mut new) = (None, None);
    change(vm, r, |p| {
        old = Some(p.place);
        what(&mut p.place);
        p.place.width = p.place.width.max(SMALLEST);
        p.place.height = p.place.height.max(SMALLEST);
        new = Some(p.place);
    });
    let size = |p: Option<Place>| p.map(|p| (p.width, p.height));
    if size(old) != size(new) {
        // The boxes, and those who listen for a new size, hear of it as when
        // a frame gets another size.
        page(vm).states += 1;
        crate::layout::changed(page(vm));
        let told = |vm: &mut Vm, _| fire(vm, Target::Obj(vm.global), "resize", QUIET).map(|_| ());
        crate::task::queue(vm, told, Value::UNDEFINED);
    }
}
/// Whether a window is closed as far as scripts are told.
pub fn is_closing(p: &Page, r: RealmId) -> bool {
    at(p, r).is_some_and(|p| p.closing)
}
/// Whether a frame is a window that is closed.
pub(super) fn is_gone(f: &Frame) -> bool {
    f.popup.as_ref().is_some_and(|p| p.closing)
}
/// Closes the running window, if it is one of its own.
pub fn close_this(vm: &mut Vm) {
    let p = page(vm);
    if let Some(n) = frame_at(p, p.realm) {
        close(vm, n);
    }
}
/// Closes a window in a while.
pub(super) fn close(vm: &mut Vm, n: NodeId) {
    let Some(r) = ensure(vm, n) else { return };
    let mut first = false;
    change(vm, r, |p| {
        first = !std::mem::replace(&mut p.closing, true);
    });
    if first {
        vm.in_realm(r, |vm| crate::task::queue(vm, gone, Value::UNDEFINED));
    }
}
fn gone(vm: &mut Vm, _: Value) -> Res<()> {
    let r = vm.realm();
    let Some(n) = frame_at(page(vm), r) else {
        return Ok(());
    };
    ask_to_leave(vm, n);
    leave_all(vm, n, false);
    remove(vm, n);
    crate::focus::windows::closed(vm, n);
    Ok(())
}
impl Popup {
    pub fn address(&self) -> &str {
        &self.address
    }
}

#[cfg(test)]
mod tests {
    use super::Features;

    #[test]
    fn a_wish_for_a_window_counts_unless_its_value_says_no() {
        for on in [
            "noopener",
            " NOOPENER = yes",
            ",noopener=,width=3",
            "noopener=-1",
        ] {
            assert!(Features::read(on).has("noopener"), "{on}");
        }
        for off in ["", "noopener=0", "noopener=no", "foo=noopener", "no opener"] {
            assert!(!Features::read(off).has("noopener"), "{off}");
        }
    }

    #[test]
    fn the_last_of_several_wishes_for_the_same_thing_is_taken() {
        let all = Features::read("screenX=5,innerWidth=300 left=7");
        assert_eq!(all.value("left"), Some("7"));
        assert_eq!(all.value("width"), Some("300"));
    }
}
