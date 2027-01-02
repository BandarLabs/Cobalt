//! What a person does to the page: pointers, keys, scrolling and leaving.
//!
//! The functions here are what a program calls. Each sends the events a script
//! expects in the order it expects them, and then does what the page does of
//! its own accord unless a listener said no.

use crate::boxes::glide::Pace;
use crate::boxes::markers;
use crate::boxes::scroll::Pane;
use crate::boxes::snap::Going;
use crate::conv::{self, this_element};
use crate::error::dom_error;
use crate::event::{dispatch, field_of, fire, trusted, How, Target};
use crate::event::{BUBBLES, DRAG_EVENT, MOUSE_EVENT, POINTER_EVENT};
use crate::event::{TOGGLE_EVENT, TOUCH_EVENT, WHEEL_EVENT};
use crate::focus::{self, flat_ancestors, is_disabled};
use crate::idl::{need, op, ro, Interface, Method};
use crate::page::{page, wrap_or_null, Page, Part};
use crate::rest;
use crate::windows::MAIN;
use kobo_dom::select::{State, States};
use kobo_dom::{local_name, ns, Change, Dom, LocalName, NodeId, Text};
use kobo_js::{Call, Res, Value, Vm};
use std::any::Any;
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

pub use crate::typing::{key_down, key_up, type_text, Key};

/// The keys held down while something else happens.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Mods {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub meta: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PointerKind {
    Mouse,
    Touch,
    Pen,
}
impl PointerKind {
    fn name(self) -> &'static str {
        match self {
            PointerKind::Mouse => "mouse",
            PointerKind::Touch => "touch",
            PointerKind::Pen => "pen",
        }
    }
}

/// A finger, pen or mouse that is about.
struct Pointer {
    id: i32,
    kind: PointerKind,
    primary: bool,
    /// Where it is on the page area, or in the frame that is there.
    at: (f64, f64),
    /// Where it is on the page area, and how far it has come since it was last
    /// told of.
    place: (f64, f64),
    came: (f64, f64),
    /// The state of the page when what is under it was looked up.
    version: u64,
    /// What is under it.
    under: Option<NodeId>,
    /// What the last `pointerover` and the last `mouseover` were sent to.
    over: Option<NodeId>,
    mouse_over: Option<NodeId>,
    /// The buttons that are down, a bit for each.
    buttons: u16,
    /// What the pointer was over last is no longer on the page, and `over` or
    /// `mouse_over` is what was around it.
    over_gone: bool,
    mouse_over_gone: bool,
    /// Where the button went down, for the click.
    pressed: Option<NodeId>,
    /// The host on the page itself of what is in a tree of its own there.
    host: Option<NodeId>,
    /// `pointerdown` was canceled, which keeps the mouse events away.
    quiet: bool,
    /// `touchstart` or `touchend` was canceled, so no click follows.
    no_click: bool,
    /// The page has canceled an event of the finger and moves something with
    /// it by itself.
    kept: bool,
    /// A focus change can end :active without ending the pointer gesture.
    inactive: bool,
    capture: Option<NodeId>,
    wants_capture: Option<NodeId>,
    /// It is a finger that scrolls. The page has lost it as a pointer and only
    /// hears where it goes.
    scrolls: bool,
}

pub struct Ui {
    pointers: Vec<Pointer>,
    next_pointer: i32,
    pub mods: Mods,
    /// The last press: where, when, with which button, and how many in a row.
    pub last: Option<(NodeId, Instant, i32, i32)>,
    /// The place in the window where that was, until the pointer is drawn away
    /// from there while it presses.
    last_at: Option<(f64, f64)>,
    pub scroll: (f64, f64),
    scroll_told: bool,
    size_told: bool,
    hidden: bool,
    /// The documents that have been touched, and when they were last, unless
    /// that is used up.
    touched: HashMap<NodeId, Option<Instant>>,
    /// Elements whose `click()` is running.
    clicking: HashSet<NodeId>,
    /// The element that Space went down on, which is clicked when it comes up.
    pub space_on: Option<NodeId>,
    /// What the wheel turned over last, where and when.
    turning: Option<(NodeId, (f64, f64), Instant)>,
    /// The focus went on while the mouse was held down.
    gone_on: bool,
    /// The click that the page is being told of, for a label to pass on.
    click: Option<Shot>,
    /// Those of them that have not kept anything open since. Each touch lets
    /// them do so once.
    unasked: HashSet<NodeId>,
    /// How large all of the page is, as far as the program said.
    pub page_size: (f64, f64),
    /// The page changed under a pointer that did not move.
    stirred: bool,
    /// What was copied last, for the paste key.
    pub clipboard: (Text, Option<Text>),
    /// How many `execCommand` are running inside one another.
    pub commanding: u32,
    /// `details` whose `toggle` is still to be sent, and whether they were open.
    toggled: Vec<(NodeId, bool)>,
    /// Open `details` in the page that others have been compared with. Of
    /// several that come in at once, the first of a name stays open.
    settled: HashSet<NodeId>,
    /// The page showed a menu of its own when the right button was last used,
    /// so the program shows none.
    has_own_menu: bool,
    /// Open `details` whose page was told, or will be, that they opened. That
    /// one comes into the page is news only when it was made open.
    known_open: HashSet<NodeId>,
}
impl Default for Ui {
    fn default() -> Ui {
        Ui {
            pointers: Vec::new(),
            next_pointer: 2,
            mods: Mods::default(),
            last: None,
            last_at: None,
            scroll: (0.0, 0.0),
            scroll_told: true,
            size_told: true,
            hidden: false,
            touched: HashMap::new(),
            clicking: HashSet::new(),
            space_on: None,
            turning: None,
            gone_on: false,
            click: None,
            unasked: HashSet::new(),
            page_size: (0.0, 0.0),
            stirred: false,
            clipboard: Default::default(),
            commanding: 0,
            toggled: Vec::new(),
            settled: HashSet::new(),
            has_own_menu: false,
            known_open: HashSet::new(),
        }
    }
}
impl Part for Ui {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn freed(&mut self, gone: &dyn Fn(NodeId) -> bool) {
        self.settled.retain(|&n| !gone(n));
        self.known_open.retain(|&n| !gone(n));
        self.touched.retain(|&n, _| !gone(n));
        self.unasked.retain(|&n| !gone(n));
    }
    fn nodes(&self) -> Vec<NodeId> {
        self.pointers
            .iter()
            .flat_map(|p| {
                [
                    p.under,
                    p.over,
                    p.mouse_over,
                    p.pressed,
                    p.host,
                    p.capture,
                    p.wants_capture,
                ]
            })
            .flatten()
            .chain(self.last.map(|l| l.0))
            .chain(self.turning.map(|t| t.0))
            .chain(self.space_on)
            .chain(self.toggled.iter().map(|t| t.0))
            .collect()
    }
}
fn ui(vm: &mut Vm) -> &mut Ui {
    page(vm).part::<Ui>()
}

/// Two presses closer together than this are a double click.
const DOUBLE: Duration = Duration::from_millis(500);
/// For how long after a touch a page may do what only a person may ask for.
const ACTIVE: Duration = Duration::from_secs(5);

/// How far the page is scrolled.
pub fn scrolled(p: &mut Page) -> (f64, f64) {
    p.part::<Ui>().scroll
}
pub fn is_hidden(p: &mut Page) -> bool {
    p.part::<Ui>().hidden
}
/// The same for one document: it may be on its way out, or be shown nowhere.
pub(crate) fn is_unseen(p: &mut Page, doc: NodeId) -> bool {
    doc != p.doc() || is_hidden(p) || p.part::<crate::reader::Readers>().unseen.contains(&doc)
}
/// Whether the person has touched the page of the running window at all, and
/// whether just now.
pub fn activation(p: &mut Page) -> (bool, bool) {
    let doc = p.doc();
    activation_of(p, doc)
}
/// The same for the page with this document.
pub fn activation_of(p: &mut Page, doc: NodeId) -> (bool, bool) {
    let now = p.tasks.now();
    let at = p.part::<Ui>().touched.get(&doc).copied();
    let is_new = |t: Instant| now.saturating_duration_since(t) < ACTIVE;
    (at.is_some(), at.flatten().is_some_and(is_new))
}
/// Whether the person has touched the window, or one that it is in, in the last
/// while.
pub fn touched_within(p: &mut Page, long: Duration) -> bool {
    let now = p.tasks.now();
    let all = crate::frame::docs_around(p, p.doc());
    let touched = &p.part::<Ui>().touched;
    let mut all = all.iter().filter_map(|d| *touched.get(d)?);
    all.any(|t| now.saturating_duration_since(t) < long)
}
/// Uses up the recent touch, as opening a window does. It is gone for all that
/// is in the same window.
pub fn consume_activation(p: &mut Page) {
    let around = crate::frame::docs_around(p, p.doc());
    let top = around.last().copied();
    let mut all = std::mem::take(&mut p.part::<Ui>().touched);
    for (doc, at) in &mut all {
        if crate::frame::docs_around(p, *doc).last().copied() == top {
            *at = None;
        }
    }
    p.part::<Ui>().touched = all;
}
/// The person has touched the page of the running window. That counts for the
/// pages around it and for those of the same origin within it, but not for what
/// a stranger shows there, nor for what else is open.
pub fn touch_now(vm: &mut Vm) {
    let p = page(vm);
    let now = p.tasks.now();
    let own = p.doc();
    let mut all = crate::frame::docs_around(p, own);
    all.extend(crate::frame::own_docs_in(p, own));
    let ui = p.part::<Ui>();
    for &doc in &all {
        ui.touched.insert(doc, Some(now));
        ui.unasked.insert(doc);
    }
    for doc in all {
        crate::windows::in_realm_of(vm, doc, crate::closing::touched);
        #[cfg(feature = "sound")]
        crate::windows::in_realm_of(vm, doc, crate::audio::touched);
    }
}
/// One page takes the place of another that is of the same site and led there
/// itself. The new one counts as touched if the old one was, but not just now.
pub fn carry_touch(p: &mut Page, from: NodeId, to: NodeId) {
    let ui = p.part::<Ui>();
    if ui.touched.contains_key(&from) {
        ui.touched.insert(to, None);
    }
}
/// Whether there was a touch since the page last kept something open that the
/// person wanted closed.
pub fn is_unasked(p: &mut Page) -> bool {
    let doc = p.doc();
    p.part::<Ui>().unasked.contains(&doc)
}
pub fn asked(p: &mut Page) {
    let doc = p.doc();
    p.part::<Ui>().unasked.remove(&doc);
}
/// What is under a mouse, for `:hover`, and what is being pressed, for
/// `:active`. All around them count too.
pub fn hovered(p: &Page) -> Option<NodeId> {
    let ui = p.part_ref::<Ui>()?;
    // What the pointer has come to counts before anybody is told of that. A
    // finger is over nothing, but for the mouse that a tap makes of it.
    ui.pointers.iter().find_map(|x| match x.kind {
        PointerKind::Touch => x.mouse_over,
        _ => x.over,
    })
}
pub fn pressed(p: &Page) -> Option<NodeId> {
    let ui = p.part_ref::<Ui>()?;
    ui.pointers
        .iter()
        .filter(|x| x.buttons != 0 && !ui.gone_on)
        .find_map(|x| x.pressed)
        .or(ui
            .space_on
            .filter(|&n| !crate::forms::is_disabled(&p.dom, n)))
}
/// The person goes on with the keyboard, and what the mouse still holds down
/// is not used any more.
pub fn gone_on(p: &mut Page) {
    p.part::<Ui>().gone_on = true;
    p.states += 1;
}

// ---- Events of the pointer ----

/// The fields a mouse event has, for `trusted`.
#[derive(Clone, Copy)]
pub(crate) struct Shot {
    pub at: (f64, f64),
    pub button: i32,
    pub buttons: u16,
    pub detail: i32,
    pub related: Option<NodeId>,
    pub pointer: i32,
    pub kind: Option<PointerKind>,
    pub primary: bool,
    /// Where that is on the page area, whatever frame it is in.
    pub place: (f64, f64),
}
impl Shot {
    fn of(p: &Pointer) -> Shot {
        Shot {
            at: p.at,
            button: 0,
            buttons: p.buttons,
            detail: 0,
            related: None,
            pointer: p.id,
            kind: Some(p.kind),
            primary: p.primary,
            place: p.place,
        }
    }
}
impl Shot {
    /// The same for the events of what it came to and left. A finger is only
    /// anywhere while it presses.
    fn crossing(self) -> Shot {
        let button = match self.kind {
            Some(PointerKind::Touch) => 0,
            _ => -1,
        };
        Shot { button, ..self }
    }
}
fn mouse_event(
    vm: &mut Vm,
    interface: &'static Interface,
    kind: &str,
    how: How,
    s: Shot,
    more: &[(&'static str, Value)],
) -> kobo_js::Obj {
    let m = ui(vm).mods;
    let related = wrap_or_null(vm, s.related);
    let whole = !std::ptr::eq(interface, &POINTER_EVENT) || kind == "click" || kind == "auxclick";
    let even = |(x, y): (f64, f64)| {
        if whole {
            (x.floor(), y.floor())
        } else {
            (x, y)
        }
    };
    let (left, top) = even(s.place);
    let mut fields = vec![
        ("view", crate::windows::this(vm)),
        ("detail", Value::int(s.detail)),
        (
            "which",
            Value::int(if s.button >= 0 { s.button + 1 } else { 0 }),
        ),
        ("screenX", Value::num(left)),
        ("screenY", Value::num(top)),
        ("clientX", Value::num(s.at.0)),
        ("clientY", Value::num(s.at.1)),
        ("ctrlKey", Value::bool(m.ctrl)),
        ("shiftKey", Value::bool(m.shift)),
        ("altKey", Value::bool(m.alt)),
        ("metaKey", Value::bool(m.meta)),
        ("button", Value::int(s.button)),
        ("buttons", Value::int(i32::from(s.buttons))),
        ("relatedTarget", related),
    ];
    if std::ptr::eq(interface, &POINTER_EVENT) {
        let name = vm.new_str(s.kind.map_or("", PointerKind::name));
        vm.root(name);
        let force = if s.buttons != 0 && !whole { 0.5 } else { 0.0 };
        fields.extend([
            ("pointerId", Value::int(s.pointer)),
            ("pointerType", name),
            ("isPrimary", Value::bool(s.primary && !whole)),
            ("pressure", Value::num(force)),
        ]);
    }
    fields.extend_from_slice(more);
    trusted(vm, interface, kind, how, &fields)
}
/// What stands for an element in a document: itself, or the frame there that
/// shows it. Nobody else is told of an element in another document.
fn as_seen_in(p: &Page, n: NodeId, doc: NodeId) -> Option<NodeId> {
    let mut at = Some(n).filter(|&n| p.dom.node(n).connected);
    // Frames do not go on for ever.
    for _ in 0..100 {
        let of = p.dom.node(at?).doc;
        if of == doc {
            return at;
        }
        at = crate::frame::around(p, of);
    }
    None
}
/// Sends one event of a pointer. False when it was canceled.
fn send(vm: &mut Vm, interface: &'static Interface, kind: &str, n: NodeId, s: Shot) -> Res<bool> {
    let edge = matches!(
        kind,
        "pointerenter" | "pointerleave" | "mouseenter" | "mouseleave"
    );
    let how = How {
        bubbles: !edge,
        cancelable: !edge
            && !matches!(
                kind,
                "pointercancel" | "pointerrawupdate" | "gotpointercapture" | "lostpointercapture"
            ),
        composed: !edge,
    };
    let mut s = s;
    let p = page(vm);
    let doc = p.dom.node(n).doc;
    s.related = s.related.and_then(|r| as_seen_in(p, r, doc));
    // What was left, or has the pointer to itself, may be in another document
    // than what is under it.
    s.at = place_in(vm, n, s.place);
    if kind == "pointercancel" {
        // Nobody knows where it went.
        (s.at, s.place) = ((0.0, 0.0), (0.0, 0.0));
    }
    let mark = vm.mark();
    let came = match kind {
        "pointermove" | "pointerrawupdate" | "mousemove" if s.button <= 0 => {
            find(vm, s.pointer).map(|p| p.came)
        }
        _ => None,
    };
    let (x, y) = came.unwrap_or_default();
    let more = [("movementX", Value::num(x)), ("movementY", Value::num(y))];
    let more: &[_] = if came.is_some() { &more } else { &[] };
    let sent = crate::windows::in_realm_of(vm, n, |vm| {
        let e = mouse_event(vm, interface, kind, how, s, more);
        dispatch(vm, Target::Node(n), e)
    });
    // One of these goes to each element that the pointer came into.
    if sent.is_ok() && !vm.is_parked() {
        vm.release(mark);
    }
    sent
}

/// Tells of a move. Who wants to hear of each one as soon as it is known hears
/// first, if nobody on the way can have changed the page.
fn send_move(vm: &mut Vm, n: NodeId, s: Shot) -> Res<()> {
    if crate::event::is_awaited(vm, "pointerrawupdate")
        && crate::windows::in_realm_of(vm, n, crate::window::is_secure)
    {
        send(vm, &POINTER_EVENT, "pointerrawupdate", n, s)?;
        if connected(vm, Some(n)).is_none() {
            return Ok(());
        }
    }
    send(vm, &POINTER_EVENT, "pointermove", n, s).map(|_| ())
}

/// Sends an event of something that is carried, with its data.
pub(crate) fn send_drag(vm: &mut Vm, kind: &str, n: NodeId, s: Shot, data: Value) -> Res<bool> {
    let how = How {
        bubbles: true,
        cancelable: !matches!(kind, "dragleave" | "dragend"),
        composed: true,
    };
    let dom = &page(vm).dom;
    let related = s.related.filter(|&r| dom.node(r).doc == dom.node(n).doc);
    let s = Shot { related, ..s };
    let e = mouse_event(vm, &DRAG_EVENT, kind, how, s, &[("dataTransfer", data)]);
    dispatch(vm, Target::Node(n), e)
}
/// The mouse carries something from now on, and is no pointer until that has
/// come to an end.
pub(crate) fn hand_over(vm: &mut Vm, s: Shot) -> Res<()> {
    let buttons = s.buttons;
    no_longer(vm, s.pointer)?;
    if let Some(p) = find(vm, s.pointer) {
        p.buttons = buttons;
        p.quiet = true;
    }
    Ok(())
}
fn find(vm: &mut Vm, id: i32) -> Option<&mut Pointer> {
    ui(vm).pointers.iter_mut().find(|p| p.id == id)
}
fn connected(vm: &mut Vm, n: Option<NodeId>) -> Option<NodeId> {
    let p = page(vm);
    n.filter(|&n| p.dom.node(n).connected && crate::legacy::is_seen(p, p.dom.node(n).doc))
}

/// An element and all that is around it, also around the frames it is in.
fn way_out(p: &Page, n: NodeId) -> Vec<NodeId> {
    let mut out = Vec::new();
    let mut at = Some(n);
    for _ in 0..100 {
        let Some(n) = at else { break };
        out.extend(flat_ancestors(p, n).filter(|&a| p.dom.is_element(a)));
        at = crate::frame::around(p, p.dom.node(n).doc);
    }
    out
}
/// The documents that a pointer over an element is in, the innermost first,
/// each with what it is over there.
fn places_of(p: &Page, n: Option<NodeId>) -> Vec<(NodeId, NodeId)> {
    let Some(n) = n else { return Vec::new() };
    let docs = crate::frame::docs_around(p, p.dom.node(n).doc);
    docs.into_iter()
        .filter_map(|d| Some((d, as_seen_in(p, n, d)?)))
        .collect()
}
/// Tells what the pointer left and what it came to. `names` are the events for
/// out, leave, over and enter. With `gone` the last element it was over has
/// left the page, and `from` is what was around that.
fn cross(
    vm: &mut Vm,
    interface: &'static Interface,
    names: [&str; 4],
    (from, gone): (Option<NodeId>, bool),
    to: Option<NodeId>,
    s: Shot,
) -> Res<()> {
    if from == to && !gone {
        return Ok(());
    }
    // A frame may be gone with all that it showed.
    let from = connected(vm, from);
    let p = page(vm);
    let mut left = from.map_or(Vec::new(), |n| way_out(p, n));
    let mut entered = to.map_or(Vec::new(), |n| way_out(p, n));
    // What is around both is neither left nor entered.
    while left.last().is_some_and(|a| entered.last() == Some(a)) {
        left.pop();
        entered.pop();
    }
    let (was, is) = (places_of(p, from), places_of(p, to));
    let part = |p: &Page, all: &[NodeId], doc: NodeId| -> Vec<NodeId> {
        let of = all.iter().filter(|&&a| p.dom.node(a).doc == doc);
        of.copied().collect()
    };
    let lefts: Vec<_> = was.iter().map(|w| part(p, &left, w.0)).collect();
    let enters: Vec<_> = is.iter().map(|w| part(p, &entered, w.0)).collect();
    let out = Shot { related: to, ..s };
    for (i, (at, all)) in was.iter().zip(lefts).enumerate() {
        if !(gone && i == 0) && !is.contains(at) {
            if let Some(n) = connected(vm, Some(at.1)) {
                send(vm, interface, names[0], n, out)?;
            }
        }
        tell_each(vm, interface, names[1], all, out)?;
    }
    let come = Shot { related: from, ..s };
    for (i, (at, mut all)) in is.iter().zip(enters).enumerate().rev() {
        if (gone && i == 0) || !was.contains(at) {
            let Some(n) = connected(vm, Some(at.1)) else {
                break;
            };
            send(vm, interface, names[2], n, come)?;
        }
        all.reverse();
        tell_each(vm, interface, names[3], all, come)?;
    }
    Ok(())
}
/// Tells each of some elements by an event of its own. That comes by all that
/// is around it, which takes long in a deep page where nobody listens.
fn tell_each(
    vm: &mut Vm,
    interface: &'static Interface,
    name: &str,
    all: Vec<NodeId>,
    s: Shot,
) -> Res<()> {
    if !crate::event::is_awaited(vm, name) {
        return Ok(());
    }
    let mut before = crate::event::is_taken_before(vm, name);
    for a in all {
        let is_heard = before || crate::event::listens(vm, a, name);
        if is_heard && connected(vm, Some(a)).is_some() {
            send(vm, interface, name, a, s)?;
            before = crate::event::is_taken_before(vm, name);
        }
    }
    Ok(())
}
const POINTER_NAMES: [&str; 4] = ["pointerout", "pointerleave", "pointerover", "pointerenter"];
const MOUSE_NAMES: [&str; 4] = ["mouseout", "mouseleave", "mouseover", "mouseenter"];

/// Gives and takes back the capture a script asked for since the last event.
fn settle_capture(vm: &mut Vm, id: i32) -> Res<()> {
    let Some(p) = find(vm, id) else { return Ok(()) };
    let (had, wants, shot) = (p.capture, p.wants_capture, Shot::of(p));
    let wants = connected(vm, wants);
    if had == wants {
        return Ok(());
    }
    let shot = Shot { button: 0, ..shot };
    if let Some(p) = find(vm, id) {
        p.capture = wants;
    }
    if let Some(n) = had {
        // The document hears of it when the element is gone.
        let doc = page(vm).dom.node(n).doc;
        let n = connected(vm, Some(n)).unwrap_or(doc);
        send(vm, &POINTER_EVENT, "lostpointercapture", n, shot)?;
    }
    if let Some(n) = connected(vm, wants) {
        // It is over the element that has it now, wherever it really is.
        let (over, s) = match find(vm, id) {
            Some(p) => (
                (p.over.replace(n), std::mem::take(&mut p.over_gone)),
                shot.crossing(),
            ),
            None => return Ok(()),
        };
        cross(vm, &POINTER_EVENT, POINTER_NAMES, over, wants, s)?;
        if let Some(n) = connected(vm, wants) {
            send(vm, &POINTER_EVENT, "gotpointercapture", n, shot)?;
        }
    }
    Ok(())
}
/// What has the mouse to itself, if this pointer is the mouse.
fn locked(vm: &mut Vm, id: i32) -> Option<NodeId> {
    let n = crate::pointer_lock::target(page(vm))?;
    let is_mouse = find(vm, id).is_some_and(|p| p.kind == PointerKind::Mouse);
    connected(vm, Some(n).filter(|_| is_mouse))
}
/// Something asks to have the mouse to itself, which ends any capture.
pub(crate) fn end_capture_of_mouse(vm: &mut Vm) {
    for p in &mut ui(vm).pointers {
        if p.kind == PointerKind::Mouse {
            p.wants_capture = None;
        }
    }
}
/// The mouse is free again. It is where it really went, if that is known.
pub(crate) fn mouse_is_free(vm: &mut Vm, at: Option<(f64, f64)>) {
    for p in &mut ui(vm).pointers {
        if let (PointerKind::Mouse, Some(at)) = (p.kind, at) {
            p.place = at;
            p.version = 0;
        }
    }
}
/// The mouse went on while something has it to itself. It stays where it is for
/// the page, which hears only how far it went.
fn move_locked(vm: &mut Vm, id: i32, to: (f64, f64)) -> Res<()> {
    let was = crate::pointer_lock::went_to(vm, to);
    let Some(p) = find(vm, id) else { return Ok(()) };
    let was = was.unwrap_or(p.place);
    p.came = (to.0 - was.0, to.1 - was.1);
    if let Some(n) = arrive(vm, id)? {
        let Some(p) = find(vm, id) else { return Ok(()) };
        let s = Shot {
            button: -1,
            ..Shot::of(p)
        };
        send_move(vm, n, s)?;
    }
    let target = arrive_mouse(vm, id)?;
    let Some(p) = find(vm, id) else { return Ok(()) };
    let (quiet, s) = (p.quiet, Shot::of(p));
    if let (Some(n), false) = (target, quiet) {
        send(vm, &MOUSE_EVENT, "mousemove", n, s)?;
    }
    Ok(())
}
/// Where the next event of a pointer goes, after telling what it crossed.
fn arrive(vm: &mut Vm, id: i32) -> Res<Option<NodeId>> {
    settle_capture(vm, id)?;
    if let Some(n) = locked(vm, id) {
        return Ok(Some(n));
    }
    // What was just told that it has the pointer to itself may be gone by now.
    let has = find(vm, id).and_then(|p| p.capture);
    if has.is_some() && connected(vm, has).is_none() {
        settle_capture(vm, id)?;
    }
    let Some(p) = find(vm, id) else {
        return Ok(None);
    };
    let (capture, under, shot) = (p.capture, p.under, Shot::of(p));
    let over = (p.over, std::mem::take(&mut p.over_gone));
    let to = connected(vm, capture.or(under));
    if let Some(p) = find(vm, id) {
        p.over = to;
        page(vm).states += 1;
    }
    if shot.primary && shot.kind != Some(PointerKind::Touch) {
        crate::boxes::markers::hover(vm, to.filter(|_| capture.is_none()), shot.at);
    }
    let shot = shot.crossing();
    cross(vm, &POINTER_EVENT, POINTER_NAMES, over, to, shot)?;
    // What was crossed may have been taken away by that, and it is over what
    // was around it then.
    let over = find(vm, id).and_then(|p| p.over);
    Ok(connected(vm, to).or(connected(vm, to.and(over))))
}
fn arrive_mouse(vm: &mut Vm, id: i32) -> Res<Option<NodeId>> {
    if let Some(n) = locked(vm, id) {
        return Ok(Some(n));
    }
    let Some(p) = find(vm, id) else {
        return Ok(None);
    };
    let (capture, under, shot) = (p.capture, p.under, Shot::of(p));
    let over = (p.mouse_over, std::mem::take(&mut p.mouse_over_gone));
    let to = connected(vm, capture.or(under));
    if let Some(p) = find(vm, id) {
        p.mouse_over = to;
    }
    cross(vm, &MOUSE_EVENT, MOUSE_NAMES, over, to, shot)?;
    let over = find(vm, id).and_then(|p| p.mouse_over);
    Ok(connected(vm, to).or(connected(vm, to.and(over))))
}

/// What a finger is on and where on the page area. `None` for what is not one.
pub(crate) fn finger(vm: &mut Vm, id: i32) -> Option<(Option<NodeId>, (f64, f64))> {
    let p = find(vm, id).filter(|p| p.kind == PointerKind::Touch)?;
    Some((p.under, p.place))
}
/// A finger has gone too far for a tap. True when the page wants to have it for
/// itself.
pub(crate) fn no_tap(vm: &mut Vm, id: i32) -> bool {
    find(vm, id).is_none_or(|p| {
        p.no_click = true;
        p.kept
    })
}
/// Announces a pointer. The mouse is always there and has the number 1.
pub fn new_pointer(vm: &mut Vm, kind: PointerKind) -> i32 {
    let ui = ui(vm);
    let id = if kind == PointerKind::Mouse {
        if ui.pointers.iter().any(|p| p.id == 1) {
            return 1;
        }
        1
    } else {
        ui.next_pointer += 1;
        ui.next_pointer - 1
    };
    let primary = !ui.pointers.iter().any(|p| p.kind == kind && p.primary);
    ui.pointers.push(Pointer {
        id,
        kind,
        primary,
        at: (0.0, 0.0),
        place: (0.0, 0.0),
        came: (0.0, 0.0),
        version: 0,
        under: None,
        over: None,
        mouse_over: None,
        over_gone: false,
        mouse_over_gone: false,
        buttons: 0,
        pressed: None,
        host: None,
        quiet: false,
        no_click: false,
        kept: false,
        inactive: false,
        capture: None,
        wants_capture: None,
        scrolls: false,
    });
    id
}
/// Forgets a pointer that is not coming back, such as a pen that was lifted
/// away.
pub fn drop_pointer(vm: &mut Vm, id: i32) -> Res<()> {
    if let Some(p) = find(vm, id) {
        p.under = None;
        p.wants_capture = None;
        arrive(vm, id)?;
    }
    ui(vm).pointers.retain(|p| p.id != id);
    Ok(())
}

/// The pointer is over `under` now, at a place on the page area.
pub fn pointer_move(vm: &mut Vm, id: i32, under: Option<NodeId>, at: (f64, f64)) -> Res<()> {
    if locked(vm, id).is_some() && !crate::mouse::is_carrying(vm) {
        return move_locked(vm, id, at);
    }
    let place = at;
    let (under, at) = into_frames(vm, under, at);
    let version = page(vm).dom.version;
    let Some(p) = find(vm, id) else { return Ok(()) };
    let is_new = p.over.is_none() && p.place == (0.0, 0.0);
    p.came = match is_new {
        true => (0.0, 0.0),
        false => (place.0 - p.place.0, place.1 - p.place.1),
    };
    (p.under, p.at, p.place, p.version) = (under, at, place, version);
    let (kind, down) = (p.kind, p.buttons != 0);
    stay_in_frame(vm, id);
    if kind == PointerKind::Mouse && crate::mouse::is_carrying(vm) {
        let Some(p) = find(vm, id) else { return Ok(()) };
        let s = Shot::of(p);
        return crate::mouse::moved(vm, under, s).map(|_| ());
    }
    if kind == PointerKind::Touch && !down {
        // A finger in the air is nowhere.
        return Ok(());
    }
    if let Some(n) = arrive(vm, id)? {
        if let Some(p) = find(vm, id) {
            let s = Shot {
                button: -1,
                ..Shot::of(p)
            };
            send_move(vm, n, s)?;
        }
    }
    if kind == PointerKind::Touch {
        if let Some(n) = find(vm, id).and_then(|p| p.pressed) {
            if !touch(vm, id, "touchmove", n)? {
                if let Some(p) = find(vm, id) {
                    p.kept = true;
                }
            }
        }
        return Ok(());
    }
    let target = arrive_mouse(vm, id)?;
    if let Some(n) = target {
        crate::speculation::touched(vm, n, false)?;
    }
    // Presses only count as one after the other while the mouse stays.
    let ui = ui(vm);
    ui.last = ui
        .last
        .filter(|l| kind != PointerKind::Mouse || Some(l.0) == under);
    if down {
        // What is drawn over the page is no click that another could follow.
        let is_near = |a: &(f64, f64)| (place.0 - a.0).hypot(place.1 - a.1) <= crate::mouse::SHAKES;
        ui.last_at = ui.last_at.filter(is_near);
    }
    let Some(p) = find(vm, id) else { return Ok(()) };
    let (quiet, s) = (p.quiet, Shot::of(p));
    if let (Some(n), false) = (target, quiet) {
        send(vm, &MOUSE_EVENT, "mousemove", n, s)?;
    }
    if s.buttons & 1 != 0 && kind == PointerKind::Mouse {
        if let Some(n) = find(vm, id).and_then(|p| p.pressed) {
            crate::windows::in_realm_of(vm, n, |vm| crate::mouse::moved(vm, under, s))?;
        }
    }
    Ok(())
}
/// A mouse or pen that was pressed in a frame stays with what that shows until
/// it is let go of, also when it goes over the edge.
fn stay_in_frame(vm: &mut Vm, id: i32) {
    let main = page(vm).main_doc();
    let Some(p) = find(vm, id) else { return };
    let (under, place) = (p.under, p.place);
    let held = p.pressed.filter(|_| p.buttons != 0);
    let held = held.filter(|_| p.kind != PointerKind::Touch);
    let Some(n) = connected(vm, held) else { return };
    let p = page(vm);
    let doc = p.dom.node(n).doc;
    let is_within = |u: NodeId| crate::frame::docs_around(p, p.dom.node(u).doc).contains(&doc);
    if doc == main || under.is_some_and(is_within) {
        return;
    }
    let at = place_in(vm, n, place);
    let there = crate::geometry::under(vm, doc, at).first().copied();
    let there = there.or(page(vm).dom.document_element(doc));
    if let Some(p) = find(vm, id) {
        (p.under, p.at) = (there, at);
    }
}
/// What is under a pointer that is over a frame, and where it is there.
fn into_frames(
    vm: &mut Vm,
    mut under: Option<NodeId>,
    mut at: (f64, f64),
) -> (Option<NodeId>, (f64, f64)) {
    while let Some(n) = under.filter(|&n| crate::frame::is_frame(&page(vm).dom, n)) {
        let Some(doc) = crate::frame::shown_in(page(vm), n) else {
            break;
        };
        let there = within_frame(vm, n, at);
        let Some(&first) = crate::geometry::under(vm, doc, there).first() else {
            break;
        };
        (under, at) = (Some(first), there);
    }
    // Whoever says what is there may only know of boxes, and an area of an
    // image has none.
    if let Some(n) = under.filter(|&n| crate::maps::has_map(&page(vm).dom, n)) {
        under = crate::maps::area_at(vm, n, at).or(under);
    }
    (under, at)
}
/// Where a place is in the page that a frame shows, which may be turned or
/// enlarged.
fn within_frame(vm: &mut Vm, frame: NodeId, at: (f64, f64)) -> (f64, f64) {
    let own = crate::geometry::ask(vm, |b, p| b.place_inside(p, frame, at)).flatten();
    if let Some((there, _)) = own {
        return there;
    }
    let shows = crate::intersection::root_rect(page(vm), Some(frame));
    (at.0 - shows.x, at.1 - shows.y)
}
/// Where a place on the page area is for the document of a node.
pub(crate) fn place_in(vm: &mut Vm, n: NodeId, place: (f64, f64)) -> (f64, f64) {
    let p = page(vm);
    let mut doc = p.dom.node(n).doc;
    let mut frames = Vec::new();
    while let Some(f) = crate::frame::around(p, doc).filter(|_| frames.len() < 100) {
        frames.push(f);
        doc = p.dom.node(f).doc;
    }
    let inwards = frames.into_iter().rev();
    inwards.fold(place, |at, f| within_frame(vm, f, at))
}
/// What is at a place on the page area now, also in a frame that is there, and
/// where that is for it. `near` is something in the window that is meant.
pub(crate) fn look_at(
    vm: &mut Vm,
    near: Option<NodeId>,
    place: (f64, f64),
) -> Option<(NodeId, (f64, f64))> {
    let n = crate::geometry::hit(vm, near, place)?;
    let (under, at) = into_frames(vm, Some(n), place);
    Some((under?, at))
}
/// Looks up again what is under a pointer that stands still, if the page has
/// changed since. True when it is something else.
fn look_again(vm: &mut Vm, id: i32) -> bool {
    if locked(vm, id).is_some() {
        return false;
    }
    let now = page(vm).dom.version;
    let Some(p) = find(vm, id) else { return false };
    // Whoever has no place to tell knows best what was touched.
    if p.place == (0.0, 0.0) || p.version == now {
        return false;
    }
    let (place, was) = (p.place, p.under);
    let Some(n) = crate::geometry::hit(vm, was, place) else {
        return false;
    };
    let (under, at) = into_frames(vm, Some(n), place);
    let Some(p) = find(vm, id) else { return false };
    (p.under, p.at, p.version) = (under, at, now);
    stay_in_frame(vm, id);
    find(vm, id).is_some_and(|p| p.under != was)
}
fn bit(button: i32) -> u16 {
    match button {
        0 => 1,
        1 => 4,
        2 => 2,
        n => 1 << n.clamp(0, 15),
    }
}
/// Which click in a row a press on `n` is.
fn count_press(vm: &mut Vm, id: i32, n: NodeId, button: i32) -> i32 {
    let now = page(vm).tasks.now();
    let place = find(vm, id).map(|p| p.place);
    let ui = ui(vm);
    let count = match ui.last {
        Some((at, when, which, count))
            if at == n
                && which == button
                && ui.last_at.is_some()
                && now.saturating_duration_since(when) < DOUBLE =>
        {
            count + 1
        }
        _ => 1,
    };
    ui.last = Some((n, now, button, count));
    ui.last_at = place;
    count
}

fn touch_at(vm: &mut Vm, under: Option<NodeId>) {
    match under {
        Some(n) => crate::windows::in_realm_of(vm, n, touch_now),
        None => touch_now(vm),
    }
}

/// A button goes down, or a finger touches the glass (button 0).
pub fn pointer_down(vm: &mut Vm, id: i32, button: i32) -> Res<()> {
    if page(vm).part::<Ui>().pointers.iter().all(|p| p.id != id) {
        return Ok(());
    }
    look_again(vm, id);
    let Some(p) = find(vm, id) else { return Ok(()) };
    let under = p.under;
    let kind = p.kind;
    // A finger may still be about to scroll, and has touched something only
    // when it leaves.
    if kind == PointerKind::Mouse {
        let to = locked(vm, id).or(under);
        touch_at(vm, to);
    }
    let Some(p) = find(vm, id) else { return Ok(()) };
    // Whoever shows a menu may have had the end of the last press for itself.
    p.buttons &= !bit(button);
    let first = p.buttons == 0;
    p.buttons |= bit(button);
    ui(vm).gone_on = false;
    let Some(p) = find(vm, id) else { return Ok(()) };
    if first {
        p.quiet = false;
        p.no_click = false;
        p.kept = false;
        if kind == PointerKind::Touch {
            // A finger keeps to what it touched until it leaves.
            p.wants_capture = None;
        }
    }
    let target = arrive(vm, id)?;
    let Some(p) = find(vm, id) else { return Ok(()) };
    p.inactive = false;
    p.pressed = target;
    let host = target.map(|n| outermost(&page(vm).dom, n));
    if let Some(p) = find(vm, id) {
        p.host = host.filter(|_| host != target);
    }
    page(vm).states += 1;
    let Some(p) = find(vm, id) else { return Ok(()) };
    let s = Shot {
        button,
        ..Shot::of(p)
    };
    let Some(n) = target else { return Ok(()) };
    if first {
        crate::speculation::touched(vm, n, true)?;
    }
    if first && kind == PointerKind::Touch {
        if let Some(p) = find(vm, id) {
            p.wants_capture = Some(n);
        }
    }
    if first {
        crate::dialog::pressed(vm, n, s.at, true)?;
    }
    let go = if first {
        send(vm, &POINTER_EVENT, "pointerdown", n, s)?
    } else {
        send_move(vm, n, s)?;
        true
    };
    if !go {
        if let Some(p) = find(vm, id) {
            p.quiet = true;
        }
    }
    if kind == PointerKind::Touch {
        if !touch(vm, id, "touchstart", n)? {
            if let Some(p) = find(vm, id) {
                (p.no_click, p.kept) = (true, true);
            }
        }
        return Ok(());
    }
    if find(vm, id).is_some_and(|p| p.quiet) {
        // Without its mouse event a press still moves the focus nowhere.
        count_press(vm, id, n, button);
        return ask_for_menu(vm, id, button, n);
    }
    let by_hand = kind == PointerKind::Mouse && locked(vm, id).is_none();
    mouse_down(vm, id, button, by_hand)
}
/// `by_hand` when it is a mouse that is known to be at its place, and not a
/// finger that a page is told of in this way too.
fn mouse_down(vm: &mut Vm, id: i32, button: i32, by_hand: bool) -> Res<()> {
    let Some(n) = arrive_mouse(vm, id)? else {
        return Ok(());
    };
    let count = count_press(vm, id, n, button);
    let Some(p) = find(vm, id) else { return Ok(()) };
    p.pressed = Some(n);
    page(vm).states += 1;
    let Some(p) = find(vm, id) else { return Ok(()) };
    let s = Shot {
        button,
        detail: count,
        ..Shot::of(p)
    };
    if send(vm, &MOUSE_EVENT, "mousedown", n, s)? && connected(vm, Some(n)).is_some() {
        let hand = (by_hand && button == 0).then_some(s);
        crate::windows::in_realm_of(vm, n, |vm| {
            if button == 0 && crate::picker::pressed(vm, n, s.at, by_hand)? {
                return Ok(());
            }
            press(vm, n, hand)?;
            if button == 0 {
                crate::forms::open_list(vm, n);
            }
            Ok(())
        })?;
    }
    ask_for_menu(vm, id, button, n)
}
/// The second button asks for the menu of what it is pressed on.
fn ask_for_menu(vm: &mut Vm, id: i32, button: i32, n: NodeId) -> Res<()> {
    let Some(p) = find(vm, id) else { return Ok(()) };
    let s = Shot {
        button,
        ..Shot::of(p)
    };
    if button != 2 {
        return Ok(());
    }
    ui(vm).has_own_menu = false;
    if let Some(n) = connected(vm, Some(n)) {
        let go = send(vm, &POINTER_EVENT, "contextmenu", n, s)?;
        ui(vm).has_own_menu = !go;
    }
    Ok(())
}

/// The focus and the caret go to where the person pressed.
fn press(vm: &mut Vm, n: NodeId, hand: Option<Shot>) -> Res<()> {
    let here = crate::editing::place(vm)
        .is_some_and(|(_, a, _)| a.0 == n || page(vm).dom.contains(n, a.0));
    let had = focus::focused(page(vm));
    // A field may show another part of what is in it once it has the focus.
    let typed = hand.and_then(|s| crate::mouse::typed_at(vm, n, s.at));
    focus::follow_press(vm, n)?;
    if let Some(s) = hand.filter(|_| page(vm).dom.node(n).connected) {
        if crate::mouse::pressed(vm, n, s, typed)? {
            return Ok(());
        }
    }
    // Which letter is under the finger is not known; whoever does moves the
    // caret on.
    let p = page(vm);
    if !here && p.dom.node(n).connected && focus::editing_host(p, n).is_some() {
        crate::editing::put_caret(vm, n, None);
    }
    if let Some(n) = crate::field::focused(page(vm)).filter(|&n| had != Some(n)) {
        crate::field::to_end(vm, n);
    }
    Ok(())
}

/// The button comes up, or the finger leaves the glass.
pub fn pointer_up(vm: &mut Vm, id: i32, button: i32) -> Res<()> {
    let ours = rest::takes(vm);
    let Some(p) = find(vm, id) else { return Ok(()) };
    if p.buttons & bit(button) == 0 {
        return Ok(());
    }
    look_again(vm, id);
    let Some(p) = find(vm, id) else { return Ok(()) };
    let (kind, under) = (p.kind, p.under);
    if kind != PointerKind::Mouse {
        touch_at(vm, under);
    }
    let Some(p) = find(vm, id) else { return Ok(()) };
    p.buttons &= !bit(button);
    let last = p.buttons == 0;
    if kind == PointerKind::Mouse && button == 0 {
        let (under, s) = (p.under, Shot::of(p));
        if crate::mouse::let_go(vm, under, s)? {
            if let Some(p) = find(vm, id) {
                (p.quiet, p.pressed) = (false, None);
            }
            // The page sees the mouse again where it is now.
            arrive(vm, id)?;
            arrive_mouse(vm, id)?;
            return Ok(());
        }
    }
    let target = arrive(vm, id)?;
    let Some(p) = find(vm, id) else { return Ok(()) };
    let captured = p.capture;
    let s = Shot {
        button,
        ..Shot::of(p)
    };
    if let Some(n) = target {
        if last {
            crate::dialog::pressed(vm, n, s.at, false)?;
        }
        if last {
            send(vm, &POINTER_EVENT, "pointerup", n, s)?;
        } else {
            send_move(vm, n, s)?;
        }
    }
    if last {
        if let Some(p) = find(vm, id) {
            p.wants_capture = None;
        }
        settle_capture(vm, id)?;
    }
    if kind == PointerKind::Touch {
        return rest::opened(vm, ours, |vm| finger_up(vm, id, captured));
    }
    // The mouse events of a press go to what had it when it ended.
    let to = match captured {
        Some(n) => connected(vm, Some(n)),
        None => arrive_mouse(vm, id)?,
    };
    let quiet = find(vm, id).is_some_and(|p| p.quiet);
    if last {
        if let Some(p) = find(vm, id) {
            p.quiet = false;
        }
    }
    let Some(p) = find(vm, id) else { return Ok(()) };
    let (pressed, s) = (
        p.pressed.take(),
        Shot {
            button,
            ..Shot::of(p)
        },
    );
    mouse_up(vm, captured.or(pressed), to, quiet, s)?;
    if last && captured.is_some() {
        arrive(vm, id)?;
        arrive_mouse(vm, id)?;
    }
    Ok(())
}
fn mouse_up(
    vm: &mut Vm,
    pressed: Option<NodeId>,
    to: Option<NodeId>,
    quiet: bool,
    s: Shot,
) -> Res<()> {
    let ours = rest::takes(vm);
    let button = s.button;
    let count = ui(vm).last.filter(|l| l.2 == button).map_or(1, |l| l.3);
    let s = Shot { detail: count, ..s };
    let Some(n) = to else { return Ok(()) };
    if !quiet && send(vm, &MOUSE_EVENT, "mouseup", n, s)? && button == 0 {
        crate::windows::in_realm_of(vm, n, |vm| crate::picker::released(vm, n, s.at))?;
    }
    // The click is for the element that saw both the press and its end.
    let (Some(down), Some(n)) = (connected(vm, pressed), connected(vm, Some(n))) else {
        return Ok(());
    };
    let p = page(vm);
    let around: Vec<NodeId> = flat_ancestors(p, down).collect();
    let Some(n) = flat_ancestors(p, n).find(|a| p.dom.is_element(*a) && around.contains(a)) else {
        return Ok(());
    };
    if disabled_around(page(vm), n) {
        return Ok(());
    }
    if button != 0 {
        send(vm, &POINTER_EVENT, "auxclick", n, s)?;
        return Ok(());
    }
    let steers = markers::under(vm, n, s.at);
    if steers.is_some() {
        markers::press(page(vm), true);
    }
    let click = |vm: &mut Vm| {
        ui(vm).click = Some(s);
        let went = send(vm, &POINTER_EVENT, "click", n, s);
        ui(vm).click = None;
        went.map(Value::bool)
    };
    let done = rest::then(vm, ours, &[], click, move |vm, done, _| {
        if let Some(one) = steers {
            markers::press(page(vm), false);
            if matches!(&done, Ok(v) if vm.truthy(*v)) {
                markers::follow(vm, one);
            }
        }
        done?;
        match connected(vm, Some(n)) {
            Some(n) if count % 2 == 0 => send(vm, &MOUSE_EVENT, "dblclick", n, s).map(Value::bool),
            _ => Ok(Value::UNDEFINED),
        }
    });
    done.map(|_| ())
}
/// A disabled fieldset disables its controls but still receives clicks itself.
fn blocks_click(p: &Page, n: NodeId) -> bool {
    is_disabled(p, n) && !p.dom.is_html(n, &local_name!("fieldset"))
}

/// A person cannot click a control that is off, nor what is in a button that is.
fn disabled_around(p: &Page, n: NodeId) -> bool {
    flat_ancestors(p, n).any(|a| blocks_click(p, a))
}
/// After a finger has left the glass come the events of a mouse, for pages
/// that know of nothing else.
fn finger_up(vm: &mut Vm, id: i32, captured: Option<NodeId>) -> Res<()> {
    let ours = rest::takes(vm);
    let Some(p) = find(vm, id) else { return Ok(()) };
    let (over, s) = (p.over.take(), Shot::of(p));
    cross(vm, &POINTER_EVENT, POINTER_NAMES, (over, false), None, s)?;
    let Some(p) = find(vm, id) else { return Ok(()) };
    let pressed = p.pressed;
    let under = p.under;
    let mut go = !p.no_click;
    if let Some(n) = pressed {
        go &= touch(vm, id, "touchend", n)?;
    }
    // A finger that went elsewhere before it left did not tap anything.
    // One that touched what is gone since tapped what that lay on.
    let is_gone = pressed.is_some() && connected(vm, pressed).is_none();
    let tapped = under.is_some() && (under == pressed || is_gone);
    let quiet = find(vm, id).is_some_and(|p| p.quiet);
    if go && tapped {
        // The mouse events come from the one mouse there is.
        let mouse = new_pointer(vm, PointerKind::Mouse);
        if let Some(p) = find(vm, mouse) {
            (p.under, p.at, p.place) = (under, s.at, s.place);
        }
        let mut pressed = connected(vm, under);
        if quiet {
            if let Some(n) = pressed {
                count_press(vm, mouse, n, 0);
            }
        } else if let Some(n) = arrive_mouse(vm, mouse)? {
            send(vm, &MOUSE_EVENT, "mousemove", n, s)?;
            if let Some(p) = find(vm, mouse) {
                p.buttons = 1;
            }
            mouse_down(vm, mouse, 0, false)?;
            if let Some(p) = find(vm, mouse) {
                p.buttons = 0;
                pressed = p.pressed.take();
            }
        }
        // The click still says which finger it came from. It goes to whoever
        // had the finger to itself.
        let to = connected(vm, captured.or(under));
        let up = |vm: &mut Vm| rest::nothing(mouse_up(vm, pressed, to, quiet, s));
        let done = rest::then(vm, ours, &[], up, move |vm, done, _| {
            done?;
            left(vm, id);
            Ok(Value::UNDEFINED)
        });
        return done.map(|_| ());
    }
    left(vm, id);
    Ok(())
}
/// Nothing is under a finger that has gone up.
fn left(vm: &mut Vm, id: i32) {
    if let Some(p) = find(vm, id) {
        p.pressed = None;
        p.under = None;
        page(vm).states += 1;
    }
}
/// The system took the pointer away, to scroll for instance.
pub fn pointer_cancel(vm: &mut Vm, id: i32) -> Res<()> {
    let Some(p) = find(vm, id) else { return Ok(()) };
    if p.kind == PointerKind::Mouse {
        let s = Shot::of(p);
        crate::mouse::canceled(vm, s)?;
        if let Some(p) = find(vm, id) {
            p.quiet = false;
        }
    }
    no_longer(vm, id)
}
/// The page hears that it will see no more of a pointer that was down.
fn no_longer(vm: &mut Vm, id: i32) -> Res<()> {
    let Some(p) = find(vm, id) else { return Ok(()) };
    let kind = p.kind;
    let pressed = p.pressed.take();
    p.buttons = 0;
    let target = arrive(vm, id)?.or(pressed);
    let Some(p) = find(vm, id) else { return Ok(()) };
    let s = Shot::of(p);
    if let Some(n) = connected(vm, target) {
        send(vm, &POINTER_EVENT, "pointercancel", n, s)?;
    }
    if let Some(p) = find(vm, id) {
        p.wants_capture = None;
    }
    settle_capture(vm, id)?;
    // Only then it is no longer over anything.
    if let Some(p) = find(vm, id) {
        p.under = None;
    }
    arrive(vm, id)?;
    let scrolls = find(vm, id).is_some_and(|p| p.scrolls);
    if kind == PointerKind::Touch && !scrolls {
        if let Some(n) = connected(vm, pressed) {
            touch(vm, id, "touchcancel", n)?;
        }
    }
    Ok(())
}
/// A finger scrolls from now on. For the page it is no pointer any more, but
/// it still hears where the finger goes and cannot keep it from that.
pub fn finger_scrolls(vm: &mut Vm, id: i32) -> Res<()> {
    let Some(p) = find(vm, id) else { return Ok(()) };
    let pressed = p.pressed;
    p.scrolls = true;
    no_longer(vm, id)?;
    if let Some(p) = find(vm, id) {
        p.pressed = pressed;
    }
    Ok(())
}
/// Such a finger has gone on to a place on the page area.
pub fn scrolling_moved(vm: &mut Vm, id: i32, at: (f64, f64)) -> Res<()> {
    let Some(p) = find(vm, id).filter(|p| p.scrolls) else {
        return Ok(());
    };
    p.place = at;
    let pressed = p.pressed;
    match connected(vm, pressed) {
        Some(n) => touch(vm, id, "touchmove", n).map(|_| ()),
        None => Ok(()),
    }
}
/// It has left the glass, or the system took it away.
pub fn scrolling_ended(vm: &mut Vm, id: i32, is_taken: bool) -> Res<()> {
    let Some(p) = find(vm, id).filter(|p| p.scrolls) else {
        return Ok(());
    };
    let pressed = p.pressed;
    let kind = if is_taken { "touchcancel" } else { "touchend" };
    let done = match connected(vm, pressed) {
        Some(n) => touch(vm, id, kind, n).map(|_| ()),
        None => Ok(()),
    };
    if let Some(p) = find(vm, id) {
        p.scrolls = false;
    }
    left(vm, id);
    done
}
/// The host that is in no tree of a host itself.
fn outermost(dom: &Dom, mut n: NodeId) -> NodeId {
    while let Some(s) = dom.shadow(dom.root(n)) {
        n = s.host;
    }
    n
}
/// How far the document of an element is scrolled.
fn scroll_around(vm: &mut Vm, n: NodeId) -> (f64, f64) {
    let p = page(vm);
    let doc = p.dom.node(n).doc;
    if doc == p.main_doc() {
        return p.part::<Ui>().scroll;
    }
    crate::boxes::scroll::position(p, Pane::Window(doc))
}
/// Sends an event of a finger. False when it was canceled.
fn touch(vm: &mut Vm, id: i32, kind: &str, n: NodeId) -> Res<bool> {
    let Some(p) = find(vm, id) else {
        return Ok(true);
    };
    let (place, host, scrolls) = (p.place, p.host, p.scrolls);
    let at = place_in(vm, n, place);
    let scroll = scroll_around(vm, n);
    let m = ui(vm).mods;
    let on_page = (at.0 + scroll.0, at.1 + scroll.1);
    // Fingers are counted from zero, whatever their number as pointers.
    let fingers: Vec<(i32, (NodeId, Option<NodeId>), (f64, f64))> = ui(vm)
        .pointers
        .iter()
        .filter(|p| p.kind == PointerKind::Touch)
        .filter(|p| p.buttons != 0 || p.scrolls && (p.id != id || kind == "touchmove"))
        .filter_map(|p| Some((p.id, (p.pressed?, p.host), p.place)))
        .collect();
    let mut all = Vec::new();
    let mut here = Vec::new();
    for (other, on, place) in fingers {
        let at = place_in(vm, on.0, place);
        let scroll = scroll_around(vm, on.0);
        let at_page = (at.0 + scroll.0, at.1 + scroll.1);
        let t = crate::transfer::new_touch(vm, on, other, at, at_page);
        all.push(t.into());
        if on.0 == n {
            here.push(t.into());
        }
    }
    let mine = crate::transfer::new_touch(vm, (n, host), id, at, on_page);
    let lists = [all, here, vec![mine.into()]].map(|l| crate::transfer::touch_list(vm, l));
    let how = How {
        bubbles: true,
        cancelable: kind != "touchcancel" && !scrolls && crate::event::may_be_canceled(vm, n, kind),
        composed: true,
    };
    let fields = [
        ("view", crate::windows::this(vm)),
        ("touches", lists[0]),
        ("targetTouches", lists[1]),
        ("changedTouches", lists[2]),
        ("ctrlKey", Value::bool(m.ctrl)),
        ("shiftKey", Value::bool(m.shift)),
        ("altKey", Value::bool(m.alt)),
        ("metaKey", Value::bool(m.meta)),
    ];
    let e = trusted(vm, &TOUCH_EVENT, kind, how, &fields);
    dispatch(vm, Target::Node(n), e)
}

/// The wheel turns over `n`. True when the page may scroll.
pub fn wheel(vm: &mut Vm, n: NodeId, at: (f64, f64), by: (f64, f64)) -> Res<bool> {
    if let Some(n) = locked(vm, 1) {
        let place = find(vm, 1).map_or(at, |p| p.place);
        let at = place_in(vm, n, place);
        let now = page(vm).tasks.now();
        ui(vm).turning = Some((n, place, now));
        return crate::windows::in_realm_of(vm, n, |vm| wheel_over(vm, n, (at, place), by));
    }
    // What comes under the wheel while it turns gets nothing of it, or a map
    // that a page is scrolled past would be zoomed by that.
    let goes_on = turning(vm, Some(at));
    let place = at;
    let (inner, at) = into_frames(vm, Some(n), at);
    let Some(n) = goes_on.or(inner) else {
        return Ok(true);
    };
    let now = page(vm).tasks.now();
    ui(vm).turning = Some((n, place, now));
    crate::windows::in_realm_of(vm, n, |vm| wheel_over(vm, n, (at, place), by))
}
/// What the wheel is turning over, as long as it goes on at the same place.
pub fn turning(vm: &mut Vm, at: Option<(f64, f64)>) -> Option<NodeId> {
    const A_STOP: std::time::Duration = std::time::Duration::from_millis(500);
    let now = page(vm).tasks.now();
    let (n, was, when) = ui(vm).turning?;
    let goes_on = at.is_none_or(|at| at == was) && now.saturating_duration_since(when) < A_STOP;
    let is_there = goes_on && page(vm).dom.node(n).connected && crate::css::is_shown(vm, n);
    is_there.then_some(n)
}
fn wheel_over(
    vm: &mut Vm,
    n: NodeId,
    (at, place): ((f64, f64), (f64, f64)),
    by: (f64, f64),
) -> Res<bool> {
    let how = How {
        bubbles: true,
        cancelable: ["wheel", "mousewheel"]
            .iter()
            .any(|k| crate::event::may_be_canceled(vm, n, k)),
        composed: true,
    };
    let s = Shot {
        at,
        button: 0,
        buttons: 0,
        detail: 0,
        related: None,
        pointer: 1,
        kind: Some(PointerKind::Mouse),
        primary: true,
        place,
    };
    let more = [("deltaX", Value::num(by.0)), ("deltaY", Value::num(by.1))];
    let e = mouse_event(vm, &WHEEL_EVENT, "wheel", how, s, &more);
    dispatch(vm, Target::Node(n), e)
}

/// A click of the mouse in the middle of an element, from its coming to its
/// going up again.
pub fn click(vm: &mut Vm, n: NodeId, at: (f64, f64)) -> Res<()> {
    let id = new_pointer(vm, PointerKind::Mouse);
    pointer_move(vm, id, Some(n), at)?;
    pointer_down(vm, id, 0)?;
    pointer_up(vm, id, 0)
}
/// A tap with the finger.
pub fn tap(vm: &mut Vm, n: NodeId, at: (f64, f64)) -> Res<()> {
    let ours = rest::takes(vm);
    let id = new_pointer(vm, PointerKind::Touch);
    pointer_move(vm, id, Some(n), at)?;
    let r = pointer_down(vm, id, 0);
    let up = |vm: &mut Vm| rest::nothing(r.and_then(|()| pointer_up(vm, id, 0)));
    let done = rest::then(vm, ours, &[], up, move |vm, done, _| {
        rest::closed(vm, |vm| drop_pointer(vm, id))?;
        done
    });
    done.map(|_| ())
}

/// The click that a key, a label or `click()` makes.
pub fn synthetic_click(vm: &mut Vm, n: NodeId, by_person: bool) -> Res<bool> {
    let s = Shot {
        at: (0.0, 0.0),
        button: 0,
        buttons: 0,
        detail: 0,
        related: None,
        pointer: -1,
        kind: None,
        primary: false,
        place: (0.0, 0.0),
    };
    made_click(vm, n, by_person, s)
}
fn made_click(vm: &mut Vm, n: NodeId, by_person: bool, s: Shot) -> Res<bool> {
    let how = How {
        bubbles: true,
        cancelable: true,
        composed: true,
    };
    let e = mouse_event(vm, &POINTER_EVENT, "click", how, s, &[]);
    let click = crate::event::data(vm, e);
    click.trusted = by_person;
    click.click_without_position = true;
    dispatch(vm, Target::Node(n), e)
}

// ---- Scrolling, resizing, coming and going ----

/// The program has scrolled the page, as its reader wants or as it was asked.
pub fn scrolled_by_program(vm: &mut Vm, x: f64, y: f64) {
    if crate::boxes::glide::is_answer(vm, (x, y)) {
        return;
    }
    let pane = Pane::Window(page(vm).main_doc());
    if ui(vm).scroll != (x, y) {
        crate::boxes::glide::stop(vm, pane);
    }
    scrolled_to(vm, x, y);
}
/// The page is scrolled to here from now on.
pub fn scrolled_to(vm: &mut Vm, x: f64, y: f64) {
    if ui(vm).scroll != (x, y) {
        crate::keeping::let_go(page(vm));
        let ui = ui(vm);
        ui.scroll = (x, y);
        ui.scroll_told = false;
        page(vm).tasks.draw();
        crate::image::hurry(vm);
    }
}
/// The page as a whole is so wide and high. Pages that load more at their end
/// compare it with how far they are scrolled.
pub fn page_is(vm: &mut Vm, width: f64, height: f64) {
    ui(vm).page_size = (width, height);
}
/// The page area has another size now.
pub fn resized(vm: &mut Vm, width: u32, height: u32) {
    let o = &mut page(vm).options;
    if (o.width, o.height) != (width, height) {
        (o.width, o.height) = (width, height);
        ui(vm).size_told = false;
        page(vm).tasks.draw();
    }
}
/// Whether the page has shown a menu of its own for the last press of the
/// right button.
pub fn has_own_menu(vm: &mut Vm) -> bool {
    ui(vm).has_own_menu
}
/// The page is covered by something else, or comes to the front again.
pub fn set_hidden(vm: &mut Vm, hidden: bool) -> Res<()> {
    if std::mem::replace(&mut ui(vm).hidden, hidden) == hidden {
        return Ok(());
    }
    each_window(vm, |vm| {
        crate::performance::turned(vm);
        let doc = page(vm).doc();
        fire(vm, Target::Node(doc), "visibilitychange", BUBBLES)?;
        if !hidden {
            crate::frame::reveal::is_read(vm);
        }
        Ok(())
    })?;
    crate::passing::covered(vm)
}
/// An element should be brought into view by the program that lays the page
/// out. Where that is done here, the page has scrolled there already.
pub fn want_shown(vm: &mut Vm, n: NodeId) {
    if crate::layout::own(page(vm)).is_some() {
        return;
    }
    crate::ask::ask(vm, crate::ask::Ask::Show(n));
}

/// What a frame begins with, before the callbacks of the page.
pub fn before_frame(vm: &mut Vm) -> Res<()> {
    if std::mem::take(&mut ui(vm).stirred) {
        let hovers = |p: &&Pointer| p.kind != PointerKind::Touch;
        let ids: Vec<i32> = ui(vm)
            .pointers
            .iter()
            .filter(hovers)
            .map(|p| p.id)
            .collect();
        for id in ids {
            arrive(vm, id)?;
            arrive_mouse(vm, id)?;
        }
    }
    each_window(vm, focus::grant)?;
    if !std::mem::replace(&mut ui(vm).size_told, true) {
        fire(vm, Target::Obj(vm.global), "resize", crate::event::QUIET)?;
        crate::css::resized(vm)?;
        if let Some(view) = page(vm).part::<crate::window::Around>().view {
            fire(vm, Target::Obj(view), "resize", crate::event::QUIET)?;
        }
    }
    let views = crate::boxes::resized_views(page(vm));
    if !views.is_empty() {
        // They may be as they were by now.
        crate::layout::refresh_for_script(vm);
    }
    for doc in &views {
        if let Some(r) = crate::frame::showing(page(vm), *doc) {
            vm.in_realm(r, crate::geometry::tell_resized)?;
        }
    }
    if crate::boxes::has_guessed_wrong(page(vm)) || !views.is_empty() {
        crate::css::resized(vm)?;
    }
    crate::boxes::glide::step(vm);
    let has_scrolled = !std::mem::replace(&mut ui(vm).scroll_told, true);
    crate::boxes::scroll::tell(vm, has_scrolled)?;
    crate::boxes::markers::in_frame(vm);
    crate::driven::in_frame(vm, false)?;
    crate::whole::tell(vm)
}
/// And what it ends with.
pub fn after_frame(vm: &mut Vm) -> Res<()> {
    let hovers = |p: &&Pointer| p.kind != PointerKind::Touch && p.place != (0.0, 0.0);
    let ids: Vec<i32> = ui(vm)
        .pointers
        .iter()
        .filter(hovers)
        .map(|p| p.id)
        .collect();
    for id in ids {
        if look_again(vm, id) {
            arrive(vm, id)?;
            arrive_mouse(vm, id)?;
        }
    }
    each_window(vm, focus::fix_up)
}
fn each_window(vm: &mut Vm, mut what: impl FnMut(&mut Vm) -> Res<()>) -> Res<()> {
    for r in crate::frame::windows(page(vm)) {
        if crate::frame::is_live(page(vm), r) {
            vm.in_realm(r, &mut what)?;
        }
    }
    Ok(())
}

// ---- What elements do when they are clicked ----

const A: LocalName = local_name!("a");
const AREA: LocalName = local_name!("area");
const LABEL: LocalName = local_name!("label");

pub fn is_link(p: &Page, n: NodeId) -> bool {
    let Some(e) = p.dom.element(n) else {
        return false;
    };
    if e.name.ns == ns!(svg) || e.name.ns == ns!(mathml) {
        return e.name.local == A && link_address(p, n).is_some();
    }
    e.name.ns == ns!(html)
        && (e.name.local == A || e.name.local == AREA)
        && p.dom.has_attr(n, &local_name!("href"))
}
fn link_address(p: &Page, n: NodeId) -> Option<String> {
    let own = p.dom.attr(n, &local_name!("href"));
    own.or_else(|| p.dom.attr_ns(n, &ns!(xlink), &local_name!("href")))
        .map(|t| t.trimmed().to_str())
}
/// Where a tap on a node leads if no script minds, and whether one hears of it.
pub fn link_from(vm: &mut Vm, n: NodeId) -> Option<(String, bool)> {
    let p = page(vm);
    let link = flat_ancestors(p, n).find(|&a| is_link(p, a))?;
    let (address, doc) = (link_address(p, link)?, p.dom.node(link).doc);
    let base = crate::document::base_url(vm, doc);
    let to = crate::url::resolve(&base, &address)?;
    let heard = ["click", "mousedown", "mouseup", "pointerdown", "pointerup"];
    let heard = heard.iter().chain(&["touchstart", "touchend"]);
    let is_heard = { heard }.any(|kind| crate::event::is_heard(vm, n, kind));
    Some((to, is_heard))
}
/// What is left of a tap on a page whose scripts are off: it opens details and
/// ticks boxes, also by their labels. False when it was about something else.
pub fn tap_alone(vm: &mut Vm, n: NodeId) -> Res<bool> {
    let p = page(vm);
    let about = |&a: &NodeId| is_interactive(p, a) || focus::is_details_summary(p, a);
    let Some(mut at) = flat_ancestors(p, n).find(about) else {
        return Ok(false);
    };
    if p.dom.is_html(at, &LABEL) {
        at = crate::forms::controlled(&p.dom, at).unwrap_or(at);
    }
    let is_box = crate::forms::is_input(&p.dom, at)
        && crate::forms::can_be_checked(crate::forms::input_type(&p.dom, at));
    let ours = is_box && !is_disabled(p, at) || focus::is_details_summary(p, at);
    if ours {
        tap(vm, n, (0.0, 0.0))?;
    }
    Ok(ours)
}
/// Links, labels and summaries; form controls are in `forms`.
pub fn can_activate(p: &Page, n: NodeId) -> bool {
    is_link(p, n)
        // One that is for nothing leaves the click to the button around it.
        || (p.dom.is_html(n, &LABEL) && crate::forms::controlled(&p.dom, n).is_some())
        || focus::is_details_summary(p, n)
        || crate::media::is_pressed(p, n)
}
pub fn activate(vm: &mut Vm, n: NodeId, e: kobo_js::Obj) -> Res<()> {
    let p = page(vm);
    if is_link(p, n) {
        return follow(vm, n, e);
    }
    if focus::is_details_summary(p, n) {
        let target = crate::event::data(vm, e).target_node();
        let p = page(vm);
        // A picture's map or a player's buttons in there are used on their own.
        let within = target.is_some_and(|t| {
            flat_ancestors(p, t)
                .take_while(|&a| a != n)
                .any(|a| is_interactive(p, a))
        });
        let Some(d) = p.dom.parent(n).filter(|_| !within) else {
            return Ok(());
        };
        let open = local_name!("open");
        if p.dom.has_attr(d, &open) {
            p.dom.remove_attr(d, &open);
        } else {
            p.dom.set_attr(d, open, "".into());
        }
        return crate::changes::settle(vm);
    }
    if p.dom.is_html(n, &LABEL) {
        return through_label(vm, n, e);
    }
    if crate::media::is_pressed(p, n) {
        crate::media::bar_pressed(vm, n);
    }
    Ok(())
}
fn follow(vm: &mut Vm, n: NodeId, e: kobo_js::Obj) -> Res<()> {
    let p = page(vm);
    // A copy of a link outside of any window leads nowhere.
    if !crate::legacy::is_seen(p, p.dom.node(n).doc) {
        return Ok(());
    }
    // Who presses a link in text that is being written wants the caret there.
    if focus::editing_host(p, n).is_some() && crate::event::data(vm, e).trusted {
        return Ok(());
    }
    let p = page(vm);
    // An area is part of the map that it is in, and nothing by itself.
    if p.dom.is_html(n, &AREA) && !p.dom.node(n).connected {
        return Ok(());
    }
    let Some(mut address) = link_address(p, n) else {
        return Ok(());
    };
    let a = |name: &LocalName| p.dom.attr(n, name).map(kobo_dom::Text::to_str);
    let rel = a(&local_name!("rel"))
        .unwrap_or_default()
        .to_ascii_lowercase();
    let mut go = crate::ask::Navigation::get("");
    let says = |word: &str| rel.split_ascii_whitespace().any(|r| r == word);
    go.referrer = !says("noreferrer");
    let own = a(&local_name!("target")).unwrap_or_default();
    go.target = crate::submit::target_of(&p.dom, n, own);
    go.alone = says("noopener")
        || !go.referrer
        || go.target.eq_ignore_ascii_case("_blank") && !says("opener");
    let policy = a(&LocalName::from("referrerpolicy"));
    go.referrer &= policy.is_none_or(|p| !p.eq_ignore_ascii_case("no-referrer"));
    go.download = a(&local_name!("download"));
    // An image that is a map of the server's adds where it was clicked.
    let target = crate::event::data(vm, e).target_node();
    if let Some(t) = target {
        let p = page(vm);
        if p.dom.is_html(t, &local_name!("img")) && p.dom.has_attr(t, &local_name!("ismap")) {
            let mut at = [0.0; 2];
            for (i, name) in ["clientX", "clientY"].into_iter().enumerate() {
                if let Some(v) = field_of(vm, e, name) {
                    at[i] = vm.to_number(v)?.floor().max(0.0);
                }
            }
            address = format!("{address}?{},{}", at[0], at[1]);
        }
    }
    let Some(url) = crate::html::address(vm, n, &address.into()) else {
        return Ok(());
    };
    go.url = url;
    let by_person = crate::event::data(vm, e).trusted;
    crate::navigation::note(vm, n, by_person, None, None);
    crate::frame::follow(vm, n, go, true)
}

/// Whether a click on an element is for that element alone.
fn is_interactive(p: &Page, n: NodeId) -> bool {
    let Some(e) = p.dom.element(n).filter(|e| e.name.ns == ns!(html)) else {
        return false;
    };
    let has = |name: LocalName| p.dom.has_attr(n, &name);
    match &*e.name.local {
        "a" => has(local_name!("href")),
        "audio" | "video" => has(local_name!("controls")),
        "button" | "details" | "embed" | "iframe" | "label" | "select" | "textarea" => true,
        "img" => has(local_name!("usemap")),
        "input" => crate::forms::is_labelable(&p.dom, n),
        _ => focus::tab_index(p, n).is_some(),
    }
}
fn through_label(vm: &mut Vm, label: NodeId, e: kobo_js::Obj) -> Res<()> {
    let target = crate::event::data(vm, e).target_node();
    let p = page(vm);
    let Some(control) = crate::forms::controlled(&p.dom, label) else {
        return Ok(());
    };
    if let Some(t) = target {
        let within = flat_ancestors(p, t)
            .take_while(|&a| a != label)
            .any(|a| a == control || is_interactive(p, a));
        if within {
            return Ok(());
        }
    }
    if is_disabled(p, control) {
        return Ok(());
    }
    let by_person = crate::event::data(vm, e).trusted;
    if by_person {
        focus::focus(vm, control, false)?;
    }
    let s = ui(vm).click.filter(|_| by_person);
    match s {
        Some(s) => made_click(vm, control, true, s)?,
        None => synthetic_click(vm, control, by_person)?,
    };
    Ok(())
}
/// Nodes that came into the document: those that wish for the focus, and
/// details that stand open.
pub fn joined(vm: &mut Vm, all: Vec<NodeId>) -> Res<()> {
    let p = page(vm);
    let wishes: Vec<NodeId> = all
        .into_iter()
        .filter(|&n| {
            p.dom.element(n).is_some_and(|e| {
                e.attrs.iter().any(|a| {
                    a.name.local == local_name!("autofocus")
                        || (a.name.local == local_name!("open")
                            && e.name.local == local_name!("details"))
                })
            })
        })
        .collect();
    for n in wishes {
        if page(vm).dom.is_html(n, &local_name!("details")) {
            if ui(vm).known_open.insert(n) {
                tell_toggled(vm, n, false);
            }
            details_joined(vm, n)?;
        }
        if page(vm).dom.has_attr(n, &local_name!("autofocus")) {
            focus::wish(vm, n);
        }
    }
    Ok(())
}
/// Follows what matters here of the changes to the tree.
pub fn changed(vm: &mut Vm, change: &Change) -> Res<()> {
    match change {
        Change::Disconnected(top, parent) => {
            focus::removed(vm, *top, *parent);
            let p = page(vm);
            if !p.part::<Ui>().settled.is_empty() {
                let mut settled = std::mem::take(&mut p.part::<Ui>().settled);
                settled.retain(|&n| p.dom.node(n).connected);
                p.part::<Ui>().settled = settled;
            }
            pointers_removed(vm, *top, *parent);
        }
        // It may be somewhere now where styles have nothing shown.
        Change::Moved(..) if focus::focused(page(vm)).is_some() => page(vm).tasks.draw(),
        Change::Attribute {
            target,
            name,
            ns,
            old,
            new,
        } if ns.is_empty() => {
            if focus::focused(page(vm)).is_some() {
                // It may have become something that cannot have the focus.
                page(vm).tasks.draw();
            }
            if page(vm).dom.is_html(*target, &local_name!("details")) {
                if *name == local_name!("open") {
                    return details_changed(vm, *target, new.is_some(), old.is_some());
                }
                if *name == local_name!("name") {
                    return details_joined(vm, *target);
                }
            }
        }
        _ => {}
    }
    Ok(())
}

/// Something went from `parent` that a pointer may have been over. It has to
/// be somewhere, and is over what was around it then, even when the page put
/// it back at once.
fn pointers_removed(vm: &mut Vm, top: NodeId, parent: NodeId) {
    let p = page(vm);
    if p.part::<Ui>().pointers.is_empty() {
        return;
    }
    let around = if p.dom.is_element(parent) {
        Some(parent)
    } else {
        p.dom
            .composed_parent(parent)
            .or(p.dom.shadow(parent).map(|s| s.host))
    };
    let mut all = std::mem::take(&mut p.part::<Ui>().pointers);
    let gone = |n: Option<NodeId>| n.is_some_and(|n| !p.dom.node(n).connected);
    let is_back = p.dom.node(top).connected;
    let left = |n: Option<NodeId>| {
        gone(n) || (is_back && n.is_some_and(|n| flat_ancestors(p, n).any(|a| a == top)))
    };
    let mut stir = false;
    for x in &mut all {
        if left(x.over) {
            (x.over, x.over_gone) = (around, true);
        }
        if left(x.mouse_over) {
            (x.mouse_over, x.mouse_over_gone) = (around, true);
        }
        if gone(x.under) {
            x.under = around;
            stir = true;
        }
        if left(x.wants_capture) {
            // It does not get this back by coming back.
            x.wants_capture = None;
        }
    }
    p.part::<Ui>().pointers = all;
    if stir {
        p.part::<Ui>().stirred = true;
        p.tasks.draw();
    }
}

// ---- `details` ----

/// `open` was set or taken away: others of the same name close, and a task
/// tells the page.
pub fn details_changed(vm: &mut Vm, n: NodeId, open: bool, was: bool) -> Res<()> {
    if open == was {
        return Ok(());
    }
    match open {
        true => _ = ui(vm).known_open.insert(n),
        false => _ = ui(vm).known_open.remove(&n),
    }
    if open {
        if page(vm).dom.node(n).connected {
            ui(vm).settled.insert(n);
        }
        close_others(vm, n);
    } else {
        ui(vm).settled.remove(&n);
    }
    tell_toggled(vm, n, was);
    crate::changes::settle(vm)
}
/// Sends `toggle` once the script is done. What happens in between counts as
/// one change from the first state to the last.
fn tell_toggled(vm: &mut Vm, n: NodeId, was: bool) {
    let waiting = &mut ui(vm).toggled;
    if let Some(i) = waiting.iter().position(|t| t.0 == n) {
        // It counts from the last time that something happened.
        let first = waiting.remove(i);
        waiting.push(first);
        return;
    }
    waiting.push((n, was));
    crate::task::queue(
        vm,
        |vm, _| {
            if ui(vm).toggled.is_empty() {
                return Ok(());
            }
            let (n, was) = ui(vm).toggled.remove(0);
            let open = page(vm).dom.has_attr(n, &local_name!("open"));
            let mut states = [was, open].map(|s| if s { "open" } else { "closed" });
            let states = states.each_mut().map(|s| {
                let v = vm.new_str(s);
                vm.root(v)
            });
            let fields = [("oldState", states[0]), ("newState", states[1])];
            let e = trusted(vm, &TOGGLE_EVENT, "toggle", crate::event::QUIET, &fields);
            dispatch(vm, Target::Node(n), e).map(|_| ())
        },
        Value::UNDEFINED,
    );
}
/// Of the `details` with one name only one is open at a time.
fn close_others(vm: &mut Vm, n: NodeId) {
    for other in namesakes(page(vm), n) {
        page(vm).dom.remove_attr(other, &local_name!("open"));
    }
}
fn namesakes(p: &Page, n: NodeId) -> Vec<NodeId> {
    let name = p.dom.attr(n, &local_name!("name")).cloned();
    let Some(name) = name.filter(|t| !t.is_empty()) else {
        return Vec::new();
    };
    let root = p.dom.root(n);
    std::iter::once(root)
        .chain(p.dom.descendants(root))
        .filter(|&x| {
            x != n
                && p.dom.is_html(x, &local_name!("details"))
                && p.dom.has_attr(x, &local_name!("open"))
                && p.dom.attr(x, &local_name!("name")) == Some(&name)
        })
        .collect()
}
/// A `details` that comes in open, or gets a name, where another of that name
/// is open already is closed.
pub fn details_joined(vm: &mut Vm, n: NodeId) -> Res<()> {
    let mut others = namesakes(page(vm), n);
    others.retain(|o| ui(vm).settled.contains(o));
    let p = page(vm);
    if !p.dom.has_attr(n, &local_name!("open")) {
        return Ok(());
    }
    if others.is_empty() {
        ui(vm).settled.insert(n);
        return Ok(());
    }
    p.dom.remove_attr(n, &local_name!("open"));
    crate::changes::settle(vm)
}

// ---- What scripts see ----

static ELEMENT_METHODS: &[Method] = &[
    op("setPointerCapture", 1, capture).with(0),
    op("releasePointerCapture", 1, capture).with(1),
    op("hasPointerCapture", 1, capture).with(2),
];
fn capture(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_element(vm, c)?;
    need(vm, c, 1)?;
    let id = c.arg(vm, 0);
    let id = vm.to_int32(id)?;
    let there = connected(vm, Some(n)).is_some();
    let is_taken = crate::pointer_lock::target(page(vm)).is_some();
    let Some(p) = find(vm, id) else {
        if c.data == 2 {
            return Ok(Value::FALSE);
        }
        return Err(dom_error(
            vm,
            "NotFoundError",
            "There is no pointer with this number.",
        ));
    };
    match c.data {
        0 => {
            if !there {
                return Err(dom_error(
                    vm,
                    "InvalidStateError",
                    "The element is not in the document.",
                ));
            }
            if is_taken && p.kind == PointerKind::Mouse {
                return Err(dom_error(
                    vm,
                    "InvalidStateError",
                    "An element has the mouse to itself.",
                ));
            }
            // Only the document that the pointer is in may have it.
            let (down, over) = (p.buttons != 0, p.over);
            let dom = &page(vm).dom;
            let doc = dom.node(n).doc;
            if down && over.is_none_or(|o| dom.node(o).doc == doc) {
                if let Some(p) = find(vm, id) {
                    p.wants_capture = Some(n);
                }
            }
        }
        1 => {
            if p.wants_capture == Some(n) {
                p.wants_capture = None;
            }
        }
        _ => return Ok(Value::bool(p.wants_capture == Some(n))),
    }
    Ok(Value::UNDEFINED)
}

/// `element.click()`
const CLICK: Method = op("click", 0, |vm, c| {
    let n = this_element(vm, c)?;
    if blocks_click(page(vm), n) || !ui(vm).clicking.insert(n) {
        return Ok(Value::UNDEFINED);
    }
    let r = synthetic_click(vm, n, false);
    ui(vm).clicking.remove(&n);
    r.map(|_| Value::UNDEFINED)
});

pub fn install(vm: &mut Vm) {
    crate::transfer::install(vm);
    let element = crate::idl::install(vm, &crate::element::ELEMENT);
    crate::idl::members(vm, element, &[], ELEMENT_METHODS);
    for i in [
        &crate::html::HTML_ELEMENT,
        &crate::html::SVG_ELEMENT,
        &crate::html::MATHML_ELEMENT,
    ] {
        let proto = crate::idl::install(vm, i);
        crate::idl::members(vm, proto, focus::ATTRS, focus::METHODS);
        crate::idl::members(vm, proto, focus::group::ATTRS, &[]);
    }
    let html = crate::idl::install(vm, &crate::html::HTML_ELEMENT);
    crate::idl::members(vm, html, &[], &[CLICK]);
    let document = crate::idl::install(vm, &crate::document::DOCUMENT);
    let has_focus = op("hasFocus", 0, |vm, c| {
        let doc = conv::this_document(vm, c)?;
        let p = page(vm);
        Ok(Value::bool(
            doc == p.doc()
                && crate::frame::is_live(p, p.realm)
                && focus::windows::is_on(p, crate::frame::frame_at(p, p.realm)),
        ))
    });
    let hidden = ro("hidden", |vm, c| {
        let doc = conv::this_document(vm, c)?;
        Ok(Value::bool(is_unseen(page(vm), doc)))
    });
    let state = ro("visibilityState", |vm, c| {
        let doc = conv::this_document(vm, c)?;
        let hidden = is_unseen(page(vm), doc);
        Ok(vm.new_str(if hidden { "hidden" } else { "visible" }))
    });
    crate::idl::members(vm, document, &[focus::ACTIVE, hidden, state], &[has_focus]);
    let shadow = crate::idl::install(vm, &crate::document::SHADOW_ROOT);
    crate::idl::members(vm, shadow, &[focus::ACTIVE], crate::geometry::AT_POINT);
    crate::idl::members(vm, document, &[], crate::commands::METHODS);
}

/// The window's part in it.
pub static WINDOW_ATTRS: &[crate::idl::Attr] = &[
    ro("scrollX", offset).with(0).replaceable(),
    ro("scrollY", offset).with(1).replaceable(),
    ro("pageXOffset", offset).with(0).replaceable(),
    ro("pageYOffset", offset).with(1).replaceable(),
];
/// How far the running window is scrolled.
fn window_scroll(vm: &mut Vm) -> (f64, f64) {
    let p = page(vm);
    if p.realm == MAIN {
        return p.part::<Ui>().scroll;
    }
    let doc = p.doc();
    crate::boxes::scroll::position(p, Pane::Window(doc))
}
fn offset(vm: &mut Vm, c: &Call) -> Res<Value> {
    let mut s = window_scroll(vm);
    if s != (0.0, 0.0) {
        // What has changed above it may move it.
        crate::layout::refresh_for_script(vm);
        s = window_scroll(vm);
    }
    Ok(Value::num(if c.data == 0 { s.0 } else { s.1 }))
}
pub static WINDOW_METHODS: &[Method] = &[
    op("scroll", 0, scroll).with(0),
    op("scrollTo", 0, scroll).with(0),
    op("scrollBy", 0, scroll).with(1),
];
pub fn scroll(vm: &mut Vm, c: &Call) -> Res<Value> {
    let run = |vm: &mut Vm| scroll_now(vm, c);
    crate::idl::promised(vm, |vm| crate::boxes::glide::promised(vm, run))
}
pub fn scroll_now(vm: &mut Vm, c: &Call) -> Res<()> {
    let old = window_scroll(vm);
    let (to, pace) = crate::boxes::scroll::wanted(vm, c, old, c.data == 1)?;
    scroll_as(vm, to, Going::of(c.data == 1), pace);
    Ok(())
}
/// Whether the page is not scrolled at all, as far as it was told.
pub fn is_at_top(vm: &mut Vm) -> bool {
    ui(vm).scroll == (0.0, 0.0)
}
/// The page scrolls itself, and asks the program to follow.
pub fn scroll_by_script(vm: &mut Vm, to: (f64, f64)) {
    scroll_as(vm, to, Going::To, Pace::Auto);
}
fn scroll_as(vm: &mut Vm, (x, y): (f64, f64), how: Going, pace: Pace) {
    if vm.realm() != MAIN || crate::boxes::is_on(page(vm)) {
        let pane = Pane::Window(page(vm).doc());
        crate::boxes::scroll::go_as(vm, pane, (x, y), how, pace);
        return;
    }
    let to = (x.max(0.0), y.max(0.0));
    if to != ui(vm).scroll {
        scrolled_to(vm, to.0, to.1);
        crate::ask::ask(vm, crate::ask::Ask::Scroll(to.0 as i32, to.1 as i32));
    }
}

/// What selectors ask about the person: `:hover`, `:active`, `:focus` and the
/// like. An element is hovered and pressed with what is in it, or with a label
/// of its own.
pub fn knows(p: &Page, n: NodeId, s: State) -> Option<bool> {
    // What lies over the page has nothing around it.
    let around = |at: NodeId| {
        let mut done = false;
        flat_ancestors(p, at)
            .take_while(move |&a| !std::mem::replace(&mut done, crate::popover::in_top_layer(p, a)))
    };
    let within = |at: Option<NodeId>| {
        at.is_some_and(|at| {
            around(at).any(|a| {
                a == n
                    || (p.dom.is_html(a, &local_name!("label"))
                        && crate::forms::controlled(&p.dom, a) == Some(n))
            })
        })
    };
    match s {
        State::Hover => Some(within(hovered(p))),
        State::Active => Some(within(pressed(p))),
        State::Focus => Some(focus::shows(p, n)),
        State::FocusVisible => Some(focus::now(p) == Some(n) && focus::is_visible(p)),
        State::FocusWithin => Some(focus::now(p).is_some_and(|at| {
            let mut shown = around(at).zip(focus::with_way_up(p, at));
            shown.any(|(a, _)| a == n)
        })),
        _ => None,
    }
}

/// The elements that are in the states [`knows`] tells of. They are few, and
/// styles ask about every element there is.
#[derive(Default, PartialEq)]
pub struct Touched {
    hover: Vec<NodeId>,
    active: Vec<NodeId>,
    focus: Vec<NodeId>,
    visible: Vec<NodeId>,
    within: Vec<NodeId>,
}
impl Touched {
    pub fn of(p: &Page) -> Touched {
        let around = |at: NodeId, out: &mut Vec<NodeId>| {
            for a in flat_ancestors(p, at) {
                out.push(a);
                if crate::popover::in_top_layer(p, a) {
                    break;
                }
            }
        };
        let person = |at: Option<NodeId>| {
            let mut all = Vec::new();
            at.into_iter().for_each(|at| around(at, &mut all));
            for i in 0..all.len() {
                if p.dom.is_html(all[i], &local_name!("label")) {
                    all.extend(crate::forms::controlled(&p.dom, all[i]));
                }
            }
            all
        };
        let mut t = Touched {
            hover: person(hovered(p)),
            active: person(pressed(p)),
            ..Touched::default()
        };
        for (at, is_visible) in focus::all(p) {
            t.focus.push(at);
            let mut root = p.dom.root(at);
            while let Some(s) = p.dom.shadow(root) {
                t.focus.push(s.host);
                root = p.dom.root(s.host);
            }
            t.visible.extend(is_visible.then_some(at));
            let mut all = Vec::new();
            around(at, &mut all);
            let shown = all.into_iter().zip(focus::with_way_up(p, at));
            t.within.extend(shown.map(|(a, _)| a));
        }
        t
    }
    /// Whether it alone gives the answer about this state, for any element.
    pub fn tells_of(s: State) -> bool {
        use State::{Active, Focus, FocusVisible, FocusWithin, Hover};
        matches!(s, Hover | Active | Focus | FocusVisible | FocusWithin)
    }
    fn knows(&self, n: NodeId, s: State) -> Option<bool> {
        let list = match s {
            State::Hover => &self.hover,
            State::Active => &self.active,
            State::Focus => &self.focus,
            State::FocusVisible => &self.visible,
            State::FocusWithin => &self.within,
            _ => return None,
        };
        Some(list.contains(&n))
    }
}
/// A page and what is known of the person at it.
pub struct WithTouched<'a>(pub &'a Page, pub &'a Touched);
impl States for WithTouched<'_> {
    fn can_enter(&self, dom: &Dom, n: NodeId, s: State) -> bool {
        crate::select::can_be(dom, n, s)
            || dom
                .element(n)
                .is_some_and(|e| e.custom != kobo_dom::CustomState::None)
    }
    fn state(&self, dom: &Dom, n: NodeId, s: State) -> bool {
        let known = self.1.knows(n, s);
        known.unwrap_or_else(|| self.0.state(dom, n, s))
    }
    fn right_to_left(&self, dom: &Dom, n: NodeId) -> bool {
        self.0.right_to_left(dom, n)
    }
    fn language(&self, dom: &Dom, n: NodeId) -> Option<Text> {
        self.0.language(dom, n)
    }
    fn custom(&self, n: NodeId, name: &str) -> bool {
        self.0.custom(n, name)
    }
}

// ---- What form controls do, as far as the rest needs to know ----

/// Whether typing goes into an element.
pub fn takes_text(p: &Page, n: NodeId) -> bool {
    crate::field::is_field(p, n) || focus::editing_host(p, n).is_some()
}
pub fn is_checked(p: &mut Page, n: NodeId) -> bool {
    crate::forms::is_checked(p, n)
}
/// Tabbing away cancels the pressed appearance of a checkable input,
/// including when the pointer is holding its label rather than the input.
pub fn tab_away(p: &mut Page) {
    let Some(n) = pressed(p) else { return };
    let control = flat_ancestors(p, n).find_map(|a| {
        if crate::forms::is_input(&p.dom, a) {
            Some(a)
        } else if p.dom.is_html(a, &local_name!("label")) {
            crate::forms::controlled(&p.dom, a)
        } else {
            None
        }
    });
    if control.is_some_and(|a| {
        crate::forms::is_input(&p.dom, a)
            && crate::forms::can_be_checked(crate::forms::input_type(&p.dom, a))
    }) {
        for pointer in &mut p.part::<Ui>().pointers {
            if pointer.pressed == Some(n) {
                pointer.inactive = true;
            }
        }
        p.states += 1;
    }
}
/// The focus is about to leave a control.
pub fn leaving(vm: &mut Vm, n: NodeId) -> Res<()> {
    let p = page(vm);
    if p.part::<Ui>().space_on == Some(n) {
        p.part::<Ui>().space_on = None;
        p.states += 1;
    }
    crate::field::commit(vm, n)
}
/// A control has got the focus.
pub fn entering(vm: &mut Vm, n: NodeId) -> Res<()> {
    if focus::editing_host(page(vm), n) == Some(n) {
        crate::editing::enter(vm, n);
    }
    // The selection of the page is where the field is. What is marked in the
    // field itself is the field's own affair.
    let p = page(vm);
    if crate::field::is_field(p, n) && p.dom.root(n) == p.doc() {
        let at = p.dom.parent(n).map(|parent| (parent, p.dom.index_of(n)));
        if let Some(at) = at.filter(|a| focus::editing_host(p, a.0).is_none()) {
            crate::selection::mark(vm, at, at);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net::{Arrival, Net, Request};
    use crate::typing::Key;
    use crate::{LivePage, Options};

    struct Nothing;
    impl Net for Nothing {
        fn start(&mut self, _: u64, _: Request) {}
        fn cancel(&mut self, _: u64) {}
        fn poll(&mut self, _: Duration) -> Option<(u64, Arrival)> {
            None
        }
        fn busy(&self) -> bool {
            false
        }
    }
    /// A page that writes down every event of these kinds as `kind:id`.
    fn page_with(body: &str, kinds: &[&str]) -> LivePage {
        let mut p = LivePage::new(
            "https://example.com/",
            Options::default(),
            Box::new(Nothing),
        );
        let kinds: Vec<String> = kinds.iter().map(|k| format!("'{k}'")).collect();
        p.read(&format!(
            "<!doctype html><body>{body}<script>var log = [];
            [{}].forEach(k => document.addEventListener(k, e => log.push(k + ':' + e.target.id), true));
            </script>",
            kinds.join(",")
        ));
        p.end();
        p.run(Duration::from_millis(100));
        p
    }
    fn node(p: &mut LivePage, id: &str) -> NodeId {
        let p = p.page();
        p.dom.by_id(p.doc(), &id.into()).expect("it is in the page")
    }
    fn log(p: &mut LivePage) -> String {
        p.eval("log.join(' ')").expect("it is there")
    }

    #[test]
    fn a_tap_sends_pointer_events_first_and_mouse_events_after_the_finger_has_left() {
        let kinds = [
            "pointerdown",
            "pointerup",
            "touchstart",
            "touchend",
            "mousedown",
            "mouseup",
            "focus",
            "click",
        ];
        let mut p = page_with("<button id=b>B</button>", &kinds);
        let b = node(&mut p, "b");
        p.act(|vm| tap(vm, b, (5.0, 5.0)));
        assert_eq!(
            log(&mut p),
            "pointerdown:b touchstart:b pointerup:b touchend:b mousedown:b focus:b mouseup:b click:b"
        );
    }
    #[test]
    fn a_tap_on_a_link_asks_the_program_to_go_there() {
        let mut p = page_with("<a id=a href='/next'><b id=b>Next</b></a>", &[]);
        let b = node(&mut p, "b");
        p.act(|vm| tap(vm, b, (5.0, 5.0)));
        let asks = p.asks();
        assert!(
            asks.iter().any(
                |a| matches!(a, crate::ask::Ask::Go(n) if n.url == "https://example.com/next")
            ),
            "{asks:?}"
        );
    }
    #[test]
    fn a_page_that_is_told_it_was_scrolled_tells_its_scripts_with_the_next_frame() {
        let mut p = page_with("", &["scroll"]);
        p.act(|vm| {
            scrolled_to(vm, 0.0, 300.0);
            Ok(())
        });
        p.run(Duration::from_millis(300));
        assert_eq!(p.eval("log.length + ' ' + scrollY").as_deref(), Ok("1 300"));
    }
    #[test]
    fn a_key_is_left_for_scrolling_when_nothing_on_the_page_has_a_use_for_it() {
        let html = "<p>text</p><button id=b>B</button><input id=i>\
                    <textarea id=t></textarea><input id=c type=checkbox>\
                    <div id=e contenteditable>x</div>";
        let mut p = page_with(html, &[]);
        let mut left = |on: &str, key: &str| {
            let n = (!on.is_empty()).then(|| node(&mut p, on));
            p.eval("document.activeElement.blur(); 1").ok();
            p.act(|vm| {
                if let Some(n) = n {
                    crate::focus::focus(vm, n, true)?;
                }
                crate::typing::press(vm, &Key::named(key), false)
            })
        };
        for key in ["ArrowDown", "PageDown", "Home", " "] {
            assert_eq!(left("", key), Some(true), "{key} with no focus");
            assert_eq!(left("i", key), Some(false), "{key} in a field");
            assert_eq!(left("t", key), Some(false), "{key} in a text area");
            assert_eq!(left("e", key), Some(false), "{key} in editable text");
        }
        assert_eq!(left("b", " "), Some(false), "it clicks a button");
        assert_eq!(left("b", "ArrowDown"), Some(true));
        assert_eq!(left("c", "PageDown"), Some(true));
        assert_eq!(left("", "Tab"), Some(false), "it moves the focus");
        p.eval("addEventListener('keydown', e => e.preventDefault()); 1")
            .ok();
        let got = p.act(|vm| crate::typing::press(vm, &Key::named("PageDown"), false));
        assert_eq!(got, Some(false), "a listener has forbidden it");
    }
    fn written(before: &str, act: impl FnOnce(&mut Vm) -> Res<()>) -> String {
        let mut p = page_with(&format!("<div id=e contenteditable>{before}</div>"), &[]);
        let e = node(&mut p, "e");
        p.act(|vm| {
            click(vm, e, (0.0, 0.0))?;
            act(vm)
        });
        let html = p.eval("document.getElementById('e').innerHTML");
        html.expect("it is there")
    }
    fn press(vm: &mut Vm, key: &str) -> Res<()> {
        crate::typing::key_down(vm, &Key::named(key), false)?;
        crate::typing::key_up(vm, &Key::named(key))
    }
    #[test]
    fn what_is_typed_goes_to_the_end_of_an_editable_element_that_was_tapped() {
        let got = written("ab", |vm| crate::typing::type_text(vm, "c d"));
        assert_eq!(got, "abc d");
    }
    #[test]
    fn enter_begins_a_paragraph_and_backspace_joins_it_to_the_one_before() {
        let got = written("<p>one</p>", |vm| crate::typing::type_text(vm, "\ntwo"));
        assert_eq!(got, "<p>one</p><p>two</p>");
        let got = written("<p>one</p><p id=x>x</p>", |vm| {
            press(vm, "Backspace")?;
            press(vm, "Backspace")?;
            crate::typing::type_text(vm, "s")
        });
        assert_eq!(got, "<p>ones</p>");
    }
    #[test]
    fn backspace_takes_a_letter_with_all_its_marks() {
        let got = written("ae\u{301}", |vm| press(vm, "Backspace"));
        assert_eq!(got, "a");
        let got = written("a\u{1F468}\u{200D}\u{1F469}", |vm| press(vm, "Backspace"));
        assert_eq!(got, "a");
    }
    #[test]
    fn text_that_a_page_copies_is_handed_to_the_program() {
        let mut p = page_with("<button id=b>B</button><p id=t>some words</p>", &[]);
        let b = node(&mut p, "b");
        let _ = p.eval(
            "document.getElementById('b').onclick = () => {
                getSelection().selectAllChildren(document.getElementById('t'));
                document.execCommand('copy');
            }",
        );
        p.act(|vm| tap(vm, b, (0.0, 0.0)));
        assert_eq!(p.asks(), [crate::ask::Ask::Copy("some words".into())]);
    }
    #[test]
    fn what_is_typed_in_a_field_is_told_letter_by_letter_and_once_more_when_it_is_left() {
        let mut p = page_with("<input id=i value=a>", &["input", "change", "blur"]);
        let i = node(&mut p, "i");
        p.act(|vm| {
            tap(vm, i, (0.0, 0.0))?;
            type_text(vm, "bc")?;
            press(vm, "Tab")
        });
        assert_eq!(log(&mut p), "input:i input:i change:i blur:i");
        assert_eq!(p.eval("i.value").as_deref(), Ok("abc"));
    }
    #[test]
    fn enter_in_a_field_for_searching_says_that_it_is_time_to_search() {
        let html = "<input id=i type=search><input id=j>";
        let mut p = page_with(html, &["search", "change"]);
        for id in ["i", "j"] {
            let n = node(&mut p, id);
            p.act(|vm| {
                tap(vm, n, (0.0, 0.0))?;
                type_text(vm, "b")?;
                press(vm, "Enter")
            });
        }
        assert_eq!(log(&mut p), "change:i search:i change:j");
    }
    #[test]
    fn undo_takes_back_a_run_of_letters_and_redo_brings_it_back() {
        let mut p = page_with("<textarea id=t>one</textarea>", &[]);
        let t = node(&mut p, "t");
        p.act(|vm| {
            tap(vm, t, (0.0, 0.0))?;
            type_text(vm, " two")?;
            crate::commands::by_key(vm, "undo")
        });
        assert_eq!(p.eval("t.value").as_deref(), Ok("one"));
        p.act(|vm| crate::commands::by_key(vm, "redo"));
        assert_eq!(p.eval("t.value").as_deref(), Ok("one two"));
    }
    #[test]
    fn the_radio_button_an_entry_is_for_can_be_the_one_that_was_chosen() {
        let html = "<input type=radio name=r id=a value=1><input type=radio name=r id=b value=2>";
        let mut p = page_with(html, &[]);
        let a = node(&mut p, "a");
        for value in ["1", "2"] {
            p.act(|vm| crate::fill::fill(vm, a, &crate::fill::Entry::Chosen(value.into())));
            let got = p.eval("document.querySelector(':checked').value");
            assert_eq!(got.as_deref(), Ok(value));
        }
    }
    #[test]
    fn a_wheel_says_how_far_it_turned_in_the_old_way_too() {
        let mut p = page_with("<p id=a>x", &[]);
        p.eval(
            "var said = []; addEventListener('wheel', e => {
               said.push([e.wheelDelta, e.wheelDeltaX, e.wheelDeltaY].join()); e.preventDefault();
             }, { passive: false })",
        )
        .unwrap();
        let n = p.page().doc();
        for by in [(0.0, 100.0), (50.0, 0.0), (10.0, -5.0)] {
            let goes = p.act(|vm| wheel(vm, n, (1.0, 1.0), by)).unwrap();
            assert!(!goes);
        }
        let said = p.eval("said.join(' ')");
        assert_eq!(said.as_deref(), Ok("-120,0,-120 -60,-60,0 6,-12,6"));
        let still = p.eval("new WheelEvent('wheel').wheelDelta");
        assert_eq!(still.as_deref(), Ok("0"));
    }

    #[test]
    fn a_page_can_tell_how_far_it_is_scrolled_and_that_its_end_is_near() {
        let mut p = page_with("<p id=a>a<p id=b hidden>b", &["scroll"]);
        p.act(|vm| {
            page_is(vm, 600.0, 5000.0);
            scrolled_to(vm, 0.0, 1200.0);
            Ok(())
        });
        let got = p.eval(
            "const d = document.scrollingElement;
             [d.scrollTop, d.scrollHeight, d.clientHeight === innerHeight,
              a.getClientRects().length, document.elementFromPoint(1, 1) === d].join()",
        );
        assert_eq!(got.as_deref(), Ok("1200,5000,true,1,true"));
    }

    #[test]
    fn tab_clears_a_checkable_controls_pressed_appearance() {
        let mut p = page_with(
            "<input type=checkbox id=a><label for=a id=l>Label</label><input id=b>",
            &[],
        );
        p.eval("a.focus()").unwrap();
        key_down(&mut p.vm, &Key::named(" "), false).unwrap();
        assert_eq!(p.eval("a.matches(':active')").unwrap(), "true");
        press(&mut p.vm, "Tab").unwrap();
        key_up(&mut p.vm, &Key::named(" ")).unwrap();
        assert_eq!(
            p.eval("!a.checked && !document.querySelector(':active')")
                .unwrap(),
            "true"
        );
        let id = new_pointer(&mut p.vm, PointerKind::Mouse);
        let label = node(&mut p, "l");
        pointer_move(&mut p.vm, id, Some(label), (1.0, 1.0)).unwrap();
        pointer_down(&mut p.vm, id, 0).unwrap();
        assert_eq!(p.eval("a.matches(':active')").unwrap(), "true");
        press(&mut p.vm, "Tab").unwrap();
        assert_eq!(
            p.eval("!document.querySelector(':active')").unwrap(),
            "true"
        );
        pointer_up(&mut p.vm, id, 0).unwrap();
    }
}
