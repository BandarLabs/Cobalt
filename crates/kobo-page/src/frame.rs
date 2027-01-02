//! `iframe`, `frame` and `object`: a page inside the page.
//!
//! Such a page has a window of its own, with a realm of the engine, a document
//! and everything a script finds there; see [`crate::windows`]. It costs about
//! as much as the page itself does before anything is in it, so a frame that
//! nobody has looked into and that runs no scripts goes without one until a
//! script asks for it.
//!
//! What scripts hold as the window of a frame is an object in front of the
//! real one. It stays the same while the frame goes from page to page, and it
//! shows pages of other sites only what they may see; see [`crate::across`].

mod ahead;
pub mod contact;
mod kept;
pub mod popup;
pub mod reveal;
pub mod sizing;

use crate::ask::Navigation;
use crate::charset::{of_type, Bytes};
use crate::conv;
use crate::event::{fire, Target, QUIET};
use crate::idl::{op, ro, Attr, Interface, Method};
use crate::live::Frames as Which;
use crate::navigation::{Kind, Move};
use crate::net::{Arrival, Rank, Request};
use crate::page::{page, wrap, Page, Part};
use crate::picture_size::{look, Look};
use crate::reader::{self, Stage};
use crate::url::Url;
use crate::windows::{in_realm_of, realm_around, Origin, MAIN};
use kobo_dom::{local_name, DocumentData, Dom, LocalName, NodeId, Text};
use kobo_js::{Marker, Obj, RealmId, Res, Value, Vm};
use std::any::Any;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

/// A page inside the page may be so large, in bytes.
const LARGEST: usize = 2 << 20;
/// The same for a picture.
const LARGEST_PICTURE: usize = 8 << 20;
/// Frames that are taken out by one that is told of being taken out, and so on:
/// from here on nobody is told any more.
const DEEPEST_GOODBYE: u32 = 4;
/// So many frames of a page may show what is from other sites, where they are
/// not all wanted. Those that lie furthest up have it.
const MOST_APART: usize = 6;

/// What the `sandbox` attributes around a page leave it.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Rules {
    scripts: bool,
    /// It counts as a page of its site.
    own_origin: bool,
    /// It may send other frames than its own elsewhere.
    others: bool,
    /// It may send the whole page elsewhere.
    top: bool,
    /// The same, but only right after a person has touched the page.
    top_if_touched: bool,
    /// It may open other windows.
    opens: bool,
    /// Those are free of all this.
    escapes: bool,
    /// `document.domain` can be changed.
    domain: bool,
    /// It may ask for what its site keeps.
    asks: bool,
    /// Something in it may have the mouse to itself.
    locks: bool,
    /// Its forms can be sent.
    submits: bool,
    /// Its links can have something saved.
    saves: bool,
}
impl Rules {
    const FREE: Rules = Rules {
        scripts: true,
        own_origin: true,
        others: true,
        top: true,
        top_if_touched: true,
        opens: true,
        escapes: true,
        domain: true,
        asks: true,
        locks: true,
        submits: true,
        saves: true,
    };
    /// The same for a page that nobody around it is to know anything of.
    fn of_nobody(self) -> Rules {
        Rules {
            own_origin: false,
            ..self
        }
    }
    /// What is left of them in one more sandbox, whose words `has` knows.
    fn within(&mut self, has: impl Fn(&str) -> bool) {
        self.scripts &= has("allow-scripts");
        self.own_origin &= has("allow-same-origin");
        self.others = false;
        self.top_if_touched &= has("allow-top-navigation-by-user-activation");
        self.top &= has("allow-top-navigation");
        self.opens &= has("allow-popups");
        self.escapes &= has("allow-popups-to-escape-sandbox");
        self.domain = false;
        self.asks &= has("allow-storage-access-by-user-activation");
        self.locks &= has("allow-pointer-lock");
        self.submits &= has("allow-forms");
        self.saves &= has("allow-downloads");
    }
    /// What is left of them for a page whose server asks for a sandbox itself.
    fn within_own(mut self, headers: &[(String, String)]) -> Rules {
        for words in crate::csp::sandboxes(headers) {
            self.within(|w| words.iter().any(|x| x == w));
        }
        self
    }
}
/// Puts the page itself into the sandbox that its server asks for, before
/// anything of it is read.
pub fn sandbox_page(p: &mut Page) {
    let rules = Rules::FREE.within_own(&p.options.headers);
    if rules == Rules::FREE {
        return;
    }
    p.scripting &= rules.scripts;
    if !rules.own_origin {
        p.origin = Origin::Opaque(0);
    }
    p.part::<Frames>().page = Some(rules);
}
pub struct Frame {
    /// Position among the child windows, independent of later atomic DOM moves.
    created: u64,
    doc: NodeId,
    /// The realm of its window, once there is one.
    realm: Option<RealmId>,
    /// What scripts have as its window.
    front: Option<Obj>,
    /// `window.name`, which a script in the frame may change.
    name: Text,
    origin: Origin,
    /// Its document may run scripts.
    scripting: bool,
    /// What the sandbox left its document when that came in.
    rules: Rules,
    /// It still shows the empty page it began with, whose window goes on to
    /// serve the first real one.
    first: bool,
    /// Holds a picture or nothing at all rather than a page.
    hollow: bool,
    /// The picture that an `object` or `embed` holds: its address and its size.
    picture: Option<(String, [u32; 2])>,
    /// The window whose `load` waits for it.
    holds: Option<RealmId>,
    /// Its `load` has not been told.
    quiet: bool,
    /// Another page is on its way that nothing is seen of yet.
    goes: bool,
    /// Counts the pages it was sent to, of which only the last counts.
    turn: u32,
    /// The page on its way takes the place of this one in the history.
    replaces: bool,
    /// It is that page itself which wants to be loaded once more.
    again: bool,
    /// The first page for a new frame is on its way.
    begins: bool,
    /// What it shows only stands for a page that it was not given, so there is
    /// no other part of it to go to.
    empty: bool,
    /// Its page is being told to go, and may not send it elsewhere now.
    leaving: bool,
    /// Whose `open` it was; `None` when there was none, and once nobody is to
    /// know.
    opener: Option<popup::Opener>,
    /// The origin of the page that sent it where it goes.
    led_by: Option<Origin>,
    /// `document.referrer`, once it is settled by more than who has made the
    /// frame.
    referrer: Option<String>,
    /// What `referrerpolicy` said when it was last sent somewhere.
    wish: &'static str,
    /// Whose pages it is in, the nearest first, as far as it may know.
    above: Rc<[Origin]>,
    /// What the server said about going elsewhere after a while.
    refresh: Option<String>,
    /// Its scripts are being told that it may go somewhere else.
    asks: bool,
    /// They have been, for what comes next.
    was_asked: bool,
    /// The server does not want its page to be there again without being asked
    /// for it.
    unkept: bool,
    /// The page on its way was at another origin before it got here.
    strayed: bool,
    /// It is a window of its own rather than in a page.
    popup: Option<Box<popup::Popup>>,
}
struct Coming {
    frame: NodeId,
    turn: u32,
    /// What was asked for, before a server sent the page on.
    asked: String,
    url: String,
    kind: String,
    bytes: Bytes,
    size: usize,
    /// The server says that there is no such thing.
    missing: bool,
    /// The document that is being read, with the realm of its window.
    into: Option<(RealmId, NodeId)>,
    /// What came, for a document that is read as a whole.
    text: String,
    /// The file so far, for one that may be a picture.
    picture: Option<Vec<u8>>,
    /// Text rather than HTML.
    plain: bool,
    referrer: String,
    /// What may be told of it to a site that it is sent on to.
    policy: &'static str,
    /// The rules that it has from whoever sent the frame there, where no server
    /// says any.
    handed: crate::csp::Handed,
    /// The address that it was fetched from before anybody went there.
    early: Option<String>,
}
/// Where a link or form is about to lead.
struct Plan {
    id: u32,
    from: NodeId,
    into: NodeId,
    to: Navigation,
}
#[derive(Default)]
struct Frames {
    /// What the page itself may do, if its server wants it in a sandbox.
    page: Option<Rules>,
    made: u64,
    of: HashMap<NodeId, Frame>,
    coming: HashMap<u64, Coming>,
    planned: Vec<Plan>,
    /// The form that the page itself is about to send, and where to.
    sends: Option<(NodeId, Navigation)>,
    plans: u32,
    /// Origins like no other that were given out.
    opaque: u32,
    /// How many windows are being told that they go, one within the other.
    goodbyes: u32,
    /// The addresses of blobs that a page of such an origin has made.
    addresses: HashMap<String, u32>,
    /// Those whose page is from another site and has yet to be fetched.
    apart: Vec<Apart>,
    late: Vec<Late>,
    blank: Vec<Blank>,
    /// How many of these were.
    had_apart: usize,
    /// Which sites keep their pages apart from those of their neighbours, by
    /// the group of windows. What the first page of an origin says holds for
    /// all the others.
    keyed: HashMap<(u32, String), bool>,
    /// The groups of windows that there have been besides the first.
    groups: u32,
    /// Pages that are put aside for whoever goes back to them.
    kept: Vec<kept::Kept>,
}
/// A frame that waits until something of it is to be seen.
struct Apart {
    frame: NodeId,
    turn: u32,
    /// A collapsed frame must acquire a visible box before it can load.
    needs_box: bool,
    to: Navigation,
    from: Option<RealmId>,
}
/// A frame that a script has sent to an empty page, which comes in with the
/// next task.
struct Blank {
    frame: NodeId,
    turn: u32,
    to: Navigation,
    from: Option<RealmId>,
    stand: Option<Stand>,
}
/// What the element of a frame names, once it is known.
enum Wanted {
    /// The page in its `srcdoc`.
    Text(String),
    To(Navigation),
}
/// One that its page wants to come late: only when it is near.
struct Late {
    frame: NodeId,
    turn: u32,
    what: Wanted,
}
impl Part for Frames {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn weigh(&self) -> usize {
        self.of.len() * crate::budget::FRAME
    }
    fn trace(&self, m: &mut Marker) {
        for f in self.of.values() {
            if let Some(o) = f.front {
                m.object(o);
            }
        }
        self.kept.iter().for_each(|k| k.trace(m));
    }
    fn nodes(&self) -> Vec<NodeId> {
        let planned = self.planned.iter().flat_map(|p| [p.from, p.into]);
        let frames = self.of.iter().flat_map(|(&n, f)| [n, f.doc]);
        let read = self.coming.values().filter_map(|c| c.into.map(|x| x.1));
        let senders = self.coming.values().filter_map(|c| c.handed.node());
        let openers = self.of.values().flat_map(|f| {
            let maker = f.popup.as_ref().and_then(|w| w.maker);
            [maker, f.opener.as_ref().and_then(popup::Opener::node)]
        });
        let openers = openers.flatten();
        let kept = self.kept.iter().map(|k| k.doc);
        let sends = self.sends.iter().map(|s| s.0);
        let rest = read.chain(senders).chain(openers).chain(kept).chain(sends);
        frames.chain(planned).chain(rest).collect()
    }
}
fn frames(vm: &mut Vm) -> &mut Frames {
    page(vm).part()
}
pub fn is_frame(dom: &Dom, n: NodeId) -> bool {
    dom.is_html(n, &local_name!("iframe")) || dom.is_html(n, &local_name!("frame"))
}
/// `object` and `embed` show a page only when they are told to load one.
fn is_object(dom: &Dom, n: NodeId) -> bool {
    dom.is_html(n, &local_name!("object")) || dom.is_html(n, &local_name!("embed"))
}
/// What the rules of a page call the thing that shows another.
fn policy_word(p: &Page, n: NodeId) -> crate::csp::What {
    match is_object(&p.dom, n) {
        true => crate::csp::What::Object,
        false => crate::csp::What::Frame,
    }
}
/// How many frames a document is in. A page that shows itself has no end.
fn depth(p: &Page, mut doc: NodeId) -> usize {
    let mut deep = 0;
    while let Some(n) = around(p, doc) {
        doc = p.dom.node(n).doc;
        deep += 1;
    }
    deep
}
const DEEPEST: usize = 3;
fn frame(p: &Page, n: NodeId) -> Option<&Frame> {
    p.part_ref::<Frames>()?.of.get(&n)
}
/// Who the document that an element is in acts for.
fn origin_at(p: &Page, n: NodeId) -> Option<&Origin> {
    if let Some(w) = popup::of(p, n) {
        return Some(&w.origin);
    }
    let doc = p.dom.node(n).doc;
    match frame_of(p, doc) {
        Some(f) => frame(p, f).map(|f| &f.origin),
        None => p.origin_of(MAIN),
    }
}
/// Who the page in a frame acts for.
pub fn origin_of_frame(p: &Page, n: NodeId) -> Option<&Origin> {
    frame(p, n).map(|f| &f.origin)
}
/// Whether an element shows a page of its own, whoever may look at it.
pub fn has_page(p: &Page, n: NodeId) -> bool {
    frame(p, n).is_some_and(|f| !f.hollow)
}
/// The document in a frame. The reader sees it whoever it is of; what the page
/// around it may see is up to [`document_of`].
pub fn shown_in(p: &Page, n: NodeId) -> Option<NodeId> {
    frame(p, n).filter(|f| !f.hollow).map(|f| f.doc)
}
/// The address and the size of the picture that an `object` or `embed` shows.
pub fn picture_in(p: &Page, n: NodeId) -> Option<(&str, [u32; 2])> {
    let (url, size) = frame(p, n)?.picture.as_ref()?;
    Some((url, *size))
}
/// The document in a frame, when the page around it may see it.
pub fn document_of(p: &Page, n: NodeId) -> Option<NodeId> {
    let f = frame(p, n).filter(|f| !f.hollow)?;
    origin_at(p, n)?.may_look(&f.origin).then_some(f.doc)
}
/// The frame that a frame is in. A window of its own is in none.
fn up(p: &Page, n: NodeId) -> Option<NodeId> {
    let inside = popup::of(p, n).is_none();
    frame_of(p, p.dom.node(n).doc).filter(|_| inside)
}
/// Whether a frame is in another window.
pub fn is_inside(p: &Page, n: NodeId) -> bool {
    popup::of(p, n).is_none()
}
/// The element that shows a document on another page.
pub fn around(p: &Page, doc: NodeId) -> Option<NodeId> {
    frame_of(p, doc).filter(|&n| popup::of(p, n).is_none())
}
/// Whether the running window is in a page from elsewhere.
pub fn is_strange(p: &Page) -> bool {
    let all = docs_around(p, p.doc());
    all.last()
        .is_some_and(|&d| origin_of_doc(p, d) != origin_of_doc(p, p.doc()))
}
/// Whose a document is that is shown.
pub fn origin_of_doc(p: &Page, doc: NodeId) -> Option<&Origin> {
    match frame_of(p, doc) {
        Some(n) => origin_of_frame(p, n),
        None => p.origin_of(MAIN),
    }
}
/// A document and those of the pages around it, the outermost last.
pub fn docs_around(p: &Page, doc: NodeId) -> Vec<NodeId> {
    let up = |&d: &NodeId| around(p, d).map(|n| p.dom.node(n).doc);
    std::iter::successors(Some(doc), up).collect()
}
/// The documents of the same origin that are in frames of one.
pub fn own_docs_in(p: &Page, doc: NodeId) -> Vec<NodeId> {
    let (Some(own), Some(f)) = (origin_of_doc(p, doc), p.part_ref::<Frames>()) else {
        return Vec::new();
    };
    let all = f.of.values().filter(|f| f.origin == *own).map(|f| f.doc);
    all.filter(|&d| d != doc && docs_around(p, d).contains(&doc))
        .collect()
}
/// The frame that shows a document.
pub fn frame_of(p: &Page, doc: NodeId) -> Option<NodeId> {
    // Every element of a page asks, and there may be very many frames.
    if p.doc_of(MAIN) == Some(doc) {
        return None;
    }
    let all = &p.part_ref::<Frames>()?.of;
    all.iter().find(|x| x.1.doc == doc).map(|x| *x.0)
}
/// The frame whose window this realm is.
pub fn frame_at(p: &Page, r: RealmId) -> Option<NodeId> {
    let all = &p.part_ref::<Frames>()?.of;
    all.iter().find(|x| x.1.realm == Some(r)).map(|x| *x.0)
}
pub fn documents(p: &Page) -> impl Iterator<Item = NodeId> + '_ {
    let f = p.part_ref::<Frames>().into_iter();
    f.flat_map(|f| f.of.values().map(|f| f.doc))
}
/// `document.referrer`
pub fn referrer_of(p: &Page, doc: NodeId) -> String {
    let f = frame_of(p, doc).and_then(|n| frame(p, n));
    match f {
        // The empty page that a frame begins with comes from the page around it.
        Some(f) if f.first && f.referrer.is_none() => crate::windows::address_of(p, doc),
        Some(f) => f.referrer.clone().unwrap_or_default(),
        None => String::new(),
    }
}
/// The `Refresh` header that came with what a frame shows.
pub fn refresh_of(p: &Page, n: NodeId) -> Option<String> {
    frame(p, n)?.refresh.clone()
}
/// The window that shows a document.
pub fn showing(p: &Page, doc: NodeId) -> Option<RealmId> {
    windows(p).into_iter().find(|r| p.doc_of(*r) == Some(doc))
}
/// The realms of all windows that are shown, that of the page first.
pub fn windows(p: &Page) -> Vec<RealmId> {
    let mut all = vec![MAIN];
    if let Some(f) = p.part_ref::<Frames>() {
        all.extend(f.of.values().filter_map(|f| f.realm));
    }
    all[1..].sort_unstable();
    all
}
/// Whether there is any but the page's own.
pub fn has_windows(p: &Page) -> bool {
    p.part_ref::<Frames>()
        .is_some_and(|f| f.of.values().any(|f| f.realm.is_some()))
}
/// Whether a window is still shown, so that its tasks may run.
pub fn is_live(p: &Page, r: RealmId) -> bool {
    #[cfg(feature = "sound")]
    if crate::audio::is_live(p, r) {
        return true;
    }
    let is_window = |n: NodeId| !kept::is_aside(p, n);
    r == MAIN || frame_at(p, r).is_some_and(is_window) || crate::workers::is_live(p, r)
}
/// The realm of the window that a frame has already.
pub fn realm_in(p: &Page, n: NodeId) -> Option<RealmId> {
    frame(p, n)?.realm
}
/// Child windows are indexed in creation order. Moving an iframe without
/// tearing down its browsing context also preserves the window index.
fn in_order(p: &Page, doc: NodeId) -> Vec<NodeId> {
    let Some(f) = p.part_ref::<Frames>() else {
        return Vec::new();
    };
    let of = f.of.keys().copied();
    // Those in shadow trees are not to be found from outside.
    let mut all: Vec<NodeId> = of
        .filter(|n| !f.of[n].hollow && p.dom.root(*n) == doc)
        .collect();
    all.sort_unstable_by_key(|n| f.of[n].created);
    all
}
/// How many frames the document of a window has.
pub fn count(p: &Page, r: RealmId) -> usize {
    match p.doc_of(r) {
        Some(doc) if is_live(p, r) => in_order(p, doc).len(),
        _ => 0,
    }
}

// ---- Coming and going ----

/// A frame came into the page.
pub fn connected(vm: &mut Vm, n: NodeId) -> Res<()> {
    let p = page(vm);
    if is_object(&p.dom, n) {
        // Those that stand in it come into the page by themselves.
        return object_loads(vm, n).map(|_| ());
    }
    let doc = p.dom.node(n).doc;
    if !is_frame(&p.dom, n)
        || !crate::legacy::is_seen(p, doc)
        || frame(p, n).is_some()
        || depth(p, doc) >= DEEPEST
    {
        return Ok(());
    }
    begin_empty(vm, n, false, None, None);
    load(vm, n, true)
}
/// Gives an element an empty page to begin with.
fn begin_empty(
    vm: &mut Vm,
    n: NodeId,
    hollow: bool,
    opener: Option<popup::Opener>,
    popup: Option<Box<popup::Popup>>,
) {
    let (rules, origin, base);
    if let Some(w) = &popup {
        rules = w.rules;
        origin = if rules.own_origin {
            w.origin.clone()
        } else {
            new_origin(vm)
        };
        base = Some(w.base.clone());
    } else {
        rules = rules_for(page(vm), n);
        origin = origin_for(vm, n, "about:blank", None, rules);
        base = None;
    }
    let doc = make(vm, n, "about:blank", "text/html", base);
    crate::parsing::read_html(vm, doc, "");
    let name = page(vm).dom.attr(n, &local_name!("name")).cloned();
    // Whoever opened a window alone is not known to it.
    let is_alone = popup.is_some() && opener.is_none();
    let referrer = is_alone.then(String::new);
    let wish = wish_of(page(vm), n);
    let above = match popup {
        Some(_) => Rc::default(),
        None => all_above(vm, n, &origin, wish),
    };
    frames(vm).made += 1;
    let new = Frame {
        created: frames(vm).made,
        doc,
        realm: None,
        front: None,
        name: name.unwrap_or_default(),
        origin,
        scripting: rules.scripts,
        rules,
        led_by: None,
        first: true,
        hollow,
        picture: None,
        holds: None,
        quiet: false,
        goes: false,
        turn: 0,
        replaces: true,
        again: false,
        begins: true,
        empty: false,
        leaving: false,
        opener,
        referrer,
        wish,
        above,
        refresh: None,
        asks: false,
        was_asked: false,
        unkept: false,
        strayed: false,
        popup,
    };
    if new.popup.is_none() {
        crate::allow::enter(page(vm), n, doc, &new.origin, false);
    }
    frames(vm).of.insert(n, new);
    page(vm).charge(crate::budget::FRAME);
}
/// A script begins the document of a frame anew. It is not the empty one that a
/// frame has at first any more, so the next page there gets a window of its own.
pub fn opened(vm: &mut Vm, doc: NodeId) {
    let Some(n) = around(page(vm), doc) else {
        return;
    };
    let f = frames(vm).of.get_mut(&n);
    if let Some(f) = f.filter(|f| f.doc == doc) {
        f.first = false;
    }
}
/// What was below `top` left the page. That ends the windows of the frames
/// there, in shadow trees too, even when it has come back since: it may stand
/// in one of their own documents now, which would be a circle.
pub fn disconnected(vm: &mut Vm, top: NodeId) {
    let p = page(vm);
    let Some(f) = p.part_ref::<Frames>().filter(|f| !f.of.is_empty()) else {
        return;
    };
    let gone: Vec<NodeId> =
        f.of.keys()
            .copied()
            .filter(|&n| p.dom.holds(top, n))
            .collect();
    for n in gone {
        // Its scripts may want to keep something, as when it goes elsewhere. One
        // that takes out more of them on that is not asked without end.
        // Nor one that never had a page in it.
        let had_page = frame(page(vm), n).is_some_and(|f| !f.first);
        if had_page && frames(vm).goodbyes < DEEPEST_GOODBYE {
            leave_marked(vm, n, false);
        }
        release(vm, n);
        remove(vm, n);
    }
}
/// Takes a frame out of the page, with those inside it.
fn remove(vm: &mut Vm, n: NodeId) {
    crate::focus::windows::removed(vm, n);
    sizing::gone(vm, n);
    let mut left = vec![n];
    while let Some(n) = left.pop() {
        kept::forget(vm, n);
        frames(vm).blank.retain(|b| b.frame != n);
        if let Some(r) = frame(page(vm), n).and_then(|f| f.realm) {
            let _ = vm.in_realm(r, crate::navigation::window_gone);
        }
        let Some(f) = frames(vm).of.remove(&n) else {
            continue;
        };
        crate::location::forget_frame(vm, n);
        left.extend(frames_in(page(vm), f.doc));
        if let Some(r) = f.realm {
            stop(vm, r);
        }
        forget_files(vm, n, f.doc);
    }
}
/// Lets go of what a document that was shown in a frame has fetched.
fn forget_files(vm: &mut Vm, n: NodeId, doc: NodeId) {
    crate::css::sheets::forget(vm, doc);
    crate::image::forget(vm, doc);
    in_realm_of(vm, n, |vm| crate::preload::forget(vm, doc));
}
fn frames_in(p: &Page, doc: NodeId) -> Vec<NodeId> {
    let Some(f) = p.part_ref::<Frames>() else {
        return Vec::new();
    };
    let all = f.of.keys().copied();
    all.filter(|&n| p.dom.node(n).doc == doc).collect()
}
/// Nothing more happens in a window that was left: its requests are let go,
/// and its timers with them.
fn stop(vm: &mut Vm, r: RealmId) {
    vm.in_realm(r, crate::streaming::window_gone);
    let p = page(vm);
    p.tasks.forget(r);
    crate::fetch::load::window_gone(p, r);
    p.wire.borrow_mut().cancel_all(r);
    crate::workers::owner_gone(p, r);
    crate::idb::window_gone(p, r);
    crate::sockets::window_gone(p, r);
    crate::locks::window_gone(p, r);
    crate::blob::window_gone(p, r);
    #[cfg(feature = "offline")]
    crate::offline::registry::left(p, r);
    #[cfg(feature = "sound")]
    crate::audio::window_gone(p, r);
}
/// How the page of a frame, or of a window of its own, gets here where there
/// are service workers that may be asked for it. One in a sandbox is of no
/// site, and has none.
#[cfg(feature = "offline")]
pub fn way_of(p: &Page, n: NodeId, from: RealmId, request: &Request) -> Option<crate::net::Way> {
    if !crate::offline::registry::has_any(p) || is_object(&p.dom, n) || !rules_for(p, n).own_origin
    {
        return None;
    }
    let around = popup::of(p, n).is_none().then(|| realm_around(p, n));
    let how = crate::location::coming(p, n);
    let cause = crate::fetch::request::Cause {
        dest: request.dest,
        reload: how == Some(crate::navigation::Kind::Reload)
            || frame(p, n).is_some_and(|f| f.again),
        history: how == Some(crate::navigation::Kind::Traverse),
        ..Default::default()
    };
    Some(crate::net::Way::new(request, (around, from), cause))
}
/// Where a window stands, in the words that service workers are told it in.
#[cfg(feature = "offline")]
pub fn place_of(p: &Page, r: RealmId) -> &'static str {
    match frame_at(p, r) {
        None => "top-level",
        Some(n) if popup::of(p, n).is_some() => "auxiliary",
        Some(_) => "nested",
    }
}
pub fn attribute_changed(vm: &mut Vm, n: NodeId, name: &LocalName) -> Res<()> {
    let p = page(vm);
    if is_object(&p.dom, n) && matches!(&**name, "data" | "src" | "type") {
        return object_changed(vm, n);
    }
    if !is_frame(&p.dom, n) || frame(p, n).is_none() {
        return Ok(());
    }
    // What it is known as was settled by the `name` it had when it began, and
    // is for its own page to change from then on.
    let has_text = p.dom.has_attr(n, &local_name!("srcdoc"));
    match &**name {
        "src" if has_text => return Ok(()),
        "src" | "srcdoc" => {}
        "loading" if !is_lazy(p, n) => return no_later(vm, n),
        _ => return Ok(()),
    }
    load(vm, n, false)
}
/// An `object` or `embed` names something else, or nothing more.
fn object_changed(vm: &mut Vm, n: NodeId) -> Res<()> {
    match object_loads(vm, n)? {
        true => Ok(()),
        false => look_inside(vm, n),
    }
}
/// Loads what an `object` or `embed` names. Whether that is a page is only
/// known when it is there. False when there is nothing to be loaded.
fn object_loads(vm: &mut Vm, n: NodeId) -> Res<bool> {
    let p = page(vm);
    let doc = p.dom.node(n).doc;
    if !p.dom.node(n).connected || !crate::legacy::is_seen(p, doc) || depth(p, doc) >= DEEPEST {
        return Ok(false);
    }
    let is_media =
        |a| p.dom.is_html(a, &local_name!("video")) || p.dom.is_html(a, &local_name!("audio"));
    if p.dom.ancestors(n).any(is_media) {
        // There it is for those who cannot play the media.
        return Ok(false);
    }
    let has_other = |a| p.dom.is_html(a, &local_name!("object")) && frame(p, a).is_some();
    if p.dom.ancestors(n).any(has_other) {
        // It is there in case the one around it has nothing to show.
        return Ok(false);
    }
    if p.dom.is_html(n, &local_name!("embed")) && !crate::css::cascade::would_show(vm, n) {
        return Ok(false);
    }
    let p = page(vm);
    let from = if p.dom.is_html(n, &local_name!("object")) {
        local_name!("data")
    } else {
        local_name!("src")
    };
    let says = p.dom.attr(n, &from).filter(|t| !t.is_empty()).cloned();
    let url = says.as_ref();
    let url = url.and_then(|t| crate::html::address(vm, n, t));
    release(vm, n);
    remove(vm, n);
    crate::boxes::resized(page(vm), n);
    let Some(url) = url else {
        // The page's rules may be against anything of the kind.
        crate::csp::embeds_nothing(vm, n);
        if says.is_some() && from == local_name!("data") {
            let node = wrap(vm, n);
            crate::task::queue(vm, is_lost, node);
        }
        return Ok(false);
    };
    begin_empty(vm, n, true, None, None);
    for inner in objects_in(page(vm), n) {
        release(vm, inner);
        remove(vm, inner);
    }
    go(vm, n, Navigation::get(url), None);
    Ok(true)
}

/// An address that is none leads to nothing.
fn is_lost(vm: &mut Vm, node: Value) -> Res<()> {
    let n = conv::node(vm, node)?;
    if frame(page(vm), n).is_some() {
        // It has another one by now.
        return Ok(());
    }
    fire(vm, Target::Node(n), "error", QUIET).map(|_| ())
}
/// Every `object` and `embed` below an element.
fn objects_in(p: &Page, n: NodeId) -> Vec<NodeId> {
    let all = p.dom.descendants(n);
    all.filter(|&x| is_object(&p.dom, x)).collect()
}
/// What stands in an `object` is shown from now on. Those in there load what
/// they name, but for the ones that stand in one of them.
fn look_inside(vm: &mut Vm, n: NodeId) -> Res<()> {
    for inner in objects_in(page(vm), n) {
        if frame(page(vm), inner).is_none() {
            object_loads(vm, inner)?;
        }
    }
    Ok(())
}

// ---- Who may do what ----

/// What the sandbox of a frame, and of those around it, allows.
fn rules_for(p: &Page, n: NodeId) -> Rules {
    if let Some(w) = popup::of(p, n) {
        return w.rules;
    }
    let mut out = rules_of(p, frame_of(p, p.dom.node(n).doc));
    if let Some(t) = p.dom.attr(n, &local_name!("sandbox")) {
        let words = t.words();
        out.within(|w| words.iter().any(|x| x.eq_ignore_case(w)));
    }
    out
}
/// Whether a sandbox leaves the page that is next in a frame no site.
pub fn is_alone(p: &Page, n: NodeId) -> bool {
    !rules_for(p, n).own_origin
}
/// Whether the page that a document is in, by whatever way, keeps to itself and
/// wants to know what is brought into it.
pub fn keeps_to_itself(p: &Page, doc: NodeId) -> bool {
    contact::is_alone_at(p, frame_of(p, doc))
}
/// The group of windows that the window of a realm is in.
pub fn group_at(p: &Page, r: RealmId) -> u32 {
    group(p, frame_at(p, r))
}
/// Whether the sandbox of a document lets something in it have the mouse to
/// itself.
pub fn may_lock(p: &Page, doc: NodeId) -> bool {
    rules_of(p, around(p, doc)).locks
}
/// Who the scripts of a document act for.
pub fn acts_for(p: &Page, doc: NodeId) -> Option<&Origin> {
    match frame_of(p, doc) {
        Some(n) => frame(p, n).map(|f| &f.origin),
        None => p.origin_of(p.realm_of_doc(doc)),
    }
}
/// What the window of a frame may do, or of the page itself when it is `None`.
fn rules_of(p: &Page, n: Option<NodeId>) -> Rules {
    match n {
        None => p.part_ref::<Frames>().and_then(|f| f.page),
        Some(n) => frame(p, n).map(|f| Rules {
            scripts: f.scripting,
            ..f.rules
        }),
    }
    .unwrap_or(Rules::FREE)
}
/// Whether the page in a window may change its `document.domain`.
pub fn has_domain(p: &Page, r: RealmId) -> bool {
    rules_of(p, frame_at(p, r)).domain
}
/// Whether the page in a window may ask for what its site keeps.
pub fn may_ask_for_storage(p: &Page, r: RealmId) -> bool {
    rules_of(p, frame_at(p, r)).asks
}
/// What the `referrerpolicy` of a frame says.
fn wish_of(p: &Page, n: NodeId) -> &'static str {
    let is_one = p.dom.is_html(n, &local_name!("iframe"));
    let says = p.dom.attr(n, &LocalName::from("referrerpolicy"));
    let says = says.filter(|_| is_one).map(Text::to_str);
    says.and_then(|s| crate::fetch::policy::known(&s))
        .unwrap_or_default()
}
/// The origins of the pages around what is to be shown in a frame. A frame that
/// is not to tell where it stands hides the page that it is in, and those of
/// the same origin right around that.
fn all_above(vm: &mut Vm, n: NodeId, origin: &Origin, wish: &str) -> Rc<[Origin]> {
    let p = page(vm);
    let Some(own) = origin_at(p, n).cloned() else {
        return Rc::default();
    };
    let further = up(p, n).and_then(|f| frame(p, f));
    let further = further.map(|f| f.above.clone()).unwrap_or_default();
    let mut hides = wish == "no-referrer" || wish == "same-origin" && own != *origin;
    let mut all = Vec::with_capacity(further.len() + 1);
    for o in std::iter::once(&own).chain(further.iter()) {
        hides &= *o == own;
        all.push(if hides { new_origin(vm) } else { o.clone() });
    }
    all.into()
}
/// `location.ancestorOrigins` for the window of a realm.
pub fn above(p: &Page, r: RealmId) -> Vec<Text> {
    let f = frame_at(p, r).and_then(|n| frame(p, n));
    let all = f.map(|f| f.above.clone()).unwrap_or_default();
    all.iter().map(|o| o.text().into()).collect()
}
fn new_group(vm: &mut Vm) -> u32 {
    let f = frames(vm);
    f.groups += 1;
    f.groups
}
/// The group of windows that a frame is in: those that can know of each other.
/// That of the page itself is 0.
fn group(p: &Page, n: Option<NodeId>) -> u32 {
    popup::top_of(p, n)
        .and_then(|top| popup::of(p, top))
        .map_or(0, |w| w.group)
}
/// Notes whether the pages of an origin want to be kept from those of its
/// neighbours, which `document.domain` lets in otherwise.
fn keep_apart(vm: &mut Vm, n: Option<NodeId>, origin: &Origin, asks: Option<&str>) {
    let Origin::Known(site) = origin else {
        return;
    };
    let safe = site.is_secure();
    let of = (group(page(vm), n), origin.text().to_string());
    let asks = safe && asks.is_some_and(|t| t.trim().split(';').next() == Some("?1"));
    let all = &mut frames(vm).keyed;
    site.set_apart(*all.entry(of).or_insert(asks));
}
/// The same for the page itself, when it begins.
pub fn main_begins(vm: &mut Vm) {
    let p = page(vm);
    let (origin, asks) = (p.origin.clone(), p.options.header(KEEP_APART));
    let asks = asks.map(str::to_string);
    keep_apart(vm, None, &origin, asks.as_deref());
}
/// The header with which a page asks for that.
const KEEP_APART: &str = "origin-agent-cluster";
/// Whether a window may send another one elsewhere. `None` is the page.
pub fn may_send(p: &mut Page, from: RealmId, to: Option<NodeId>) -> bool {
    if !may_step(p, from, to) {
        return false;
    }
    let (Some(own), Some(to)) = (frame_at(p, from), to) else {
        return true;
    };
    let top = popup::top_of(p, Some(to));
    let is_opened = top.and_then(|n| popup::of(p, n));
    if top == Some(to) || is_opened.is_some_and(|w| w.maker == Some(own)) {
        return true;
    }
    // A frame belongs to the page that it is in. One from elsewhere that could
    // send it away might put a page of its own into the midst of that.
    let mine = p.origin_of(from);
    let around = |n: &NodeId| up(p, *n);
    std::iter::successors(Some(to), around)
        .any(|n| n == own || origin_of_frame(p, n) == mine || origin_at(p, n) == mine)
}
/// Whether the sandbox of a window lets it send another one elsewhere, be it
/// only by a step through the history that both share.
pub fn may_step(p: &mut Page, from: RealmId, to: Option<NodeId>) -> bool {
    let Some(own) = frame_at(p, from) else {
        return true;
    };
    let rules = frame(p, own).map_or(Rules::FREE, |f| f.rules);
    let top = popup::top_of(p, Some(own));
    let Some(to) = to.filter(|_| to != top) else {
        // A page of another site takes the reader elsewhere only after a tap.
        let around = match top {
            Some(n) => origin_of_frame(p, n),
            None => p.origin_of(MAIN),
        };
        let alike = around
            .zip(p.origin_of(from))
            .is_some_and(|(a, b)| a.text() == b.text());
        // What counts is a tap on that page, not on the one around it.
        let doc = p.doc_of(from);
        let (ever, now) = doc.map_or((false, false), |d| crate::ui::activation_of(p, d));
        if rules.others {
            return alike || ever;
        }
        return rules.top || rules.top_if_touched && now;
    };
    let around = |n: &NodeId| up(p, *n);
    // Those that it opened itself are its own to send.
    rules.others
        || popup::of(p, to).is_some_and(|w| w.maker == Some(own))
        || std::iter::successors(Some(to), around).any(|n| n == own)
}
/// Whether the sandbox of a window lets it open another.
pub fn may_open(p: &Page, from: RealmId) -> bool {
    if p.part_ref::<Frames>().is_some_and(|f| f.goodbyes > 0) {
        return false;
    }
    rules_of(p, frame_at(p, from)).opens
}
/// Whether the sandbox around a form lets it be sent. That goes for `dialog`
/// forms too, which only close what they are in.
pub fn may_submit(p: &Page, form: NodeId) -> bool {
    rules_of(p, frame_of(p, p.dom.node(form).doc)).submits
}
/// One that nothing else has.
pub fn new_origin(vm: &mut Vm) -> Origin {
    let f = frames(vm);
    f.opaque += 1;
    Origin::Opaque(f.opaque)
}
/// Who a page with this address acts for. `from` is who sent the frame there.
fn origin_for(vm: &mut Vm, n: NodeId, url: &str, from: Option<Origin>, rules: Rules) -> Origin {
    if !rules.own_origin {
        return new_origin(vm);
    }
    if url.starts_with("about:") || url.starts_with("javascript:") {
        let around = origin_at(page(vm), n).cloned();
        let from = from.filter(|_| !url.starts_with("about:srcdoc"));
        return from.or(around).unwrap_or(Origin::Opaque(0));
    }
    let made_by = frames(vm)
        .addresses
        .get(url.split('#').next().unwrap_or(url));
    if let Some(&n) = made_by {
        return Origin::Opaque(n);
    }
    match crate::url::origin(url) {
        o if o == "null" => new_origin(vm),
        o => Origin::known(o),
    }
}

// ---- Documents ----

/// A document for a frame, without a window so far.
fn make(vm: &mut Vm, n: NodeId, url: &str, kind: &str, base: Option<String>) -> NodeId {
    let p = page(vm);
    let base = if base.is_some() {
        base
    } else if let Some(w) = popup::of(p, n) {
        url.starts_with("about:").then(|| w.base.clone())
    } else if url.starts_with("about:") {
        let doc = p.dom.node(n).doc;
        Some(crate::document::base_url(vm, doc))
    } else {
        None
    };
    let xml = kind.ends_with("/xml") || kind.ends_with("+xml");
    let data = DocumentData {
        base,
        html: !xml,
        declarative_shadows: true,
        content_type: kind.into(),
        ..crate::document::blank_html(url)
    };
    let dom = &mut page(vm).dom;
    let doc = dom.make_document(data);
    if let Some(d) = dom.document_mut(doc) {
        d.realm = NO_WINDOW;
    }
    // Whatever has no server of its own to say it.
    if !matches!(url.split(':').next(), Some("http" | "https")) {
        let p = page(vm);
        let maker = p.document.filter(|_| popup::of(p, n).is_some());
        let maker = maker.unwrap_or(p.dom.node(n).doc);
        crate::csp::inherit(p, doc, maker);
    }
    doc
}
/// What an empty page takes over from whoever sent a window there, and has
/// again when somebody goes back to it.
#[derive(Clone)]
pub struct Stand {
    origin: Origin,
    base: Option<String>,
}
impl Stand {
    pub fn origin(&self) -> &Origin {
        &self.origin
    }
}
/// What the window of a realm would pass on.
fn stand_of(vm: &mut Vm, r: RealmId) -> Option<Stand> {
    let origin = page(vm).origin_of(r)?.clone();
    let doc = page(vm).doc_of(r)?;
    let base = Some(crate::document::base_url(vm, doc));
    Some(Stand { origin, base })
}
/// What the page in a frame has taken over, if it is an empty one.
pub fn stands(p: &Page, n: NodeId) -> Option<Stand> {
    let f = frame(p, n)?;
    let d = p.dom.document(f.doc)?;
    d.url.starts_with("about:blank").then(|| Stand {
        origin: f.origin.clone(),
        base: d.base.clone(),
    })
}
/// The realm of a document whose frame has no window so far.
pub const NO_WINDOW: RealmId = RealmId::MAX;

/// Shows what `srcdoc` or `src` say.
fn load(vm: &mut Vm, n: NodeId, first: bool) -> Res<()> {
    let which = page(vm).options.frames;
    let dom = &page(vm).dom;
    if let Some(t) = dom.attr(n, &local_name!("srcdoc")).map(Text::to_str) {
        let t = if which == Which::None {
            String::new()
        } else {
            t
        };
        return come(vm, n, Wanted::Text(t));
    }
    let src = dom
        .attr(n, &local_name!("src"))
        .cloned()
        .unwrap_or_default();
    let url = if src.trimmed().is_empty() {
        "about:blank".into()
    } else {
        crate::html::address(vm, n, &src).unwrap_or_else(|| "about:blank".into())
    };
    if first && url.starts_with("about:blank") {
        // Everybody expects to find the empty page at once.
        if let Some(d) = frame(page(vm), n).map(|f| f.doc) {
            if let Some(d) = page(vm).dom.document_mut(d) {
                d.url = url;
            }
        }
        if let Some(f) = frames(vm).of.get_mut(&n) {
            f.begins = false;
        }
        return in_realm_of(vm, n, |vm| fire(vm, Target::Node(n), "load", QUIET)).map(|_| ());
    }
    if is_around(page(vm), n, &url) {
        // It would show itself in itself without end.
        begin(vm, n);
        release(vm, n);
        return Ok(());
    }
    // Nobody goes back to a page that is left before all of it is there.
    let window = frame(page(vm), n).and_then(|f| f.realm);
    let is_whole = window.is_none_or(|r| vm.in_realm(r, |vm| page(vm).settled));
    let to = Navigation {
        policy: wish_of(page(vm), n),
        replace: !is_whole,
        ..Navigation::get(url)
    };
    come(vm, n, Wanted::To(to))
}
/// Has a frame show something, now or when it is near.
fn come(vm: &mut Vm, n: NodeId, what: Wanted) -> Res<()> {
    frames(vm).late.retain(|l| l.frame != n);
    let p = page(vm);
    // Before there are boxes nobody can tell what is near.
    let waits = is_lazy(p, n) && crate::layout::is_there(p) && !crate::image::is_near(p, n, 0.0);
    if waits {
        let turn = frame(p, n).map_or(0, |f| f.turn);
        let frame = n;
        frames(vm).late.push(Late { frame, turn, what });
        page(vm).tasks.draw();
        return Ok(());
    }
    come_now(vm, n, what);
    Ok(())
}
fn come_now(vm: &mut Vm, n: NodeId, what: Wanted) {
    let text = match what {
        Wanted::To(to) => return go(vm, n, to, None),
        Wanted::Text(text) => text,
    };
    if !may_show_text(vm, n) {
        return;
    }
    let turn = begin(vm, n);
    let replaces = frame(page(vm), n).is_some_and(|f| f.first);
    if let Some(f) = frames(vm).of.get_mut(&n) {
        f.replaces = replaces;
    }
    // The empty page is there until this one is.
    let node = wrap(vm, n);
    let text = crate::conv::from_utf8(text.as_bytes());
    let text = conv::value(vm, &text);
    vm.root(text);
    let job = vm.new_array(vec![node, Value::from_u32(turn), text]);
    in_realm_of(vm, n, |vm| crate::task::queue(vm, text_due, job.into()));
}
/// Whether the scripts of a frame let the page in its `srcdoc` take their
/// place. They are not asked when it is only gone back to.
fn may_show_text(vm: &mut Vm, n: NodeId) -> bool {
    let p = page(vm);
    let Some(f) = frame(p, n).filter(|f| !f.leaving && !f.asks && !f.first) else {
        return true;
    };
    let is_own = origin_at(p, n) == Some(&f.origin);
    let Some(r) = f.realm.filter(|_| is_own) else {
        return true;
    };
    if crate::location::coming(p, n).is_some() {
        return true;
    }
    let m = Move::new(Kind::Push, "about:srcdoc");
    let asked = vm.in_realm(r, |vm| crate::navigation::announce(vm, m));
    matches!(asked, Ok(Some(_))) && frame(page(vm), n).is_some()
}
/// Whether a frame may come late. Without scripts it may not, as its server
/// would learn by the time of the request how far somebody has read.
fn is_lazy(p: &Page, n: NodeId) -> bool {
    let says = p.dom.attr(n, &local_name!("loading"));
    let runs = || {
        let around = frame_of(p, p.dom.node(n).doc).and_then(|f| frame(p, f));
        around.map_or(p.scripting, |f| f.scripting)
    };
    says.is_some_and(|t| t.eq_ignore_case("lazy")) && runs()
}
/// Its page does not want a frame to wait any longer.
fn no_later(vm: &mut Vm, n: NodeId) -> Res<()> {
    let late = &mut frames(vm).late;
    if let Some(at) = late.iter().position(|l| l.frame == n) {
        let l = late.remove(at);
        come_late(vm, l);
    }
    Ok(())
}
/// One that was late comes, unless its frame has gone elsewhere since.
fn come_late(vm: &mut Vm, l: Late) {
    if frame(page(vm), l.frame).is_some_and(|f| f.turn == l.turn) {
        in_realm_of(vm, l.frame, |vm| come_now(vm, l.frame, l.what));
    }
}
/// Whether a page with this address would show itself in itself without end:
/// it is the one that all the others are in, or two of those have it already.
fn is_around(p: &Page, n: NodeId, url: &str) -> bool {
    let plain = |u: &str| u.split('#').next().unwrap_or_default().to_string();
    let alike = |n: NodeId| {
        let own = page_url_of(p, p.dom.node(n).doc);
        own.is_some_and(|own| plain(&own) == plain(url))
    };
    let around: Vec<NodeId> = std::iter::successors(Some(n), |n| up(p, *n)).collect();
    let is_top = around.last().is_some_and(|&n| alike(n));
    is_top || around.iter().filter(|&&n| alike(n)).count() > 1
}
/// The page in a `srcdoc` attribute comes in.
fn text_due(vm: &mut Vm, job: Value) -> Res<()> {
    let v = vm.collect(job)?;
    let n = conv::node(vm, v[0])?;
    let turn = frame(page(vm), n).map(|f| f64::from(f.turn));
    if turn != v[1].as_num() {
        return Ok(());
    }
    let text = conv::text(vm, v[2])?.to_str();
    let doc = make(vm, n, "about:srcdoc", "text/html", None);
    let rules = rules_for(page(vm), n);
    let origin = origin_for(vm, n, "about:srcdoc", None, rules);
    let around = in_realm_of(vm, n, crate::windows::address);
    show_text(vm, n, doc, (origin, rules, around), &text);
    Ok(())
}
/// Something new is on its way into a frame, and the page waits for it.
fn begin(vm: &mut Vm, n: NodeId) -> u32 {
    hold(vm, n);
    let wish = wish_of(page(vm), n);
    crate::allow::sent(vm, n);
    let Some(f) = frames(vm).of.get_mut(&n) else {
        return 0;
    };
    f.wish = wish;
    f.turn += 1;
    f.goes = true;
    f.empty = false;
    f.turn
}
/// The page that a frame is in does not say that it has loaded before the frame
/// has, unless the frame may come late.
fn hold(vm: &mut Vm, n: NodeId) {
    // Nobody waits for a window of its own.
    if is_lazy(page(vm), n) || popup::of(page(vm), n).is_some() {
        return;
    }
    let around = realm_around(page(vm), n);
    let Some(f) = frames(vm).of.get_mut(&n) else {
        return;
    };
    if f.holds.is_none() {
        f.holds = Some(around);
        vm.in_realm(around, |vm| reader::hold_load(vm, true));
    }
}
fn release(vm: &mut Vm, n: NodeId) {
    let held = frames(vm).of.get_mut(&n).and_then(|f| f.holds.take());
    if held.is_some() {
        let_go(vm, n, held);
    }
}
/// A window need not wait any longer for the frame that it was held for.
fn let_go(vm: &mut Vm, n: NodeId, held: Option<RealmId>) {
    if let Some(r) = held.filter(|&r| vm.has_realm(r)) {
        vm.in_realm(r, |vm| reader::hold_load(vm, false));
    }
    // A page without a window of its own has nobody but its frame who waits.
    let p = page(vm);
    if let Some(outer) = frame_of(p, p.dom.node(n).doc) {
        tell(vm, outer);
    }
}
/// Who a new page acts for, what it may do and which page led to it.
type Terms = (Origin, Rules, String);
/// Puts a document into a frame. True when it has a window whose scripts may
/// run, where it is to be read by a [`reader`].
fn put(vm: &mut Vm, n: NodeId, doc: NodeId, terms: Terms) -> Option<RealmId> {
    let (origin, rules, referrer) = terms;
    let shown = windows(page(vm)).len();
    let scripting = rules.scripts && shown <= page(vm).options.most_windows;
    let f = frame(page(vm), n)?;
    let (old_doc, is_first) = (f.doc, f.first);
    let goes_on = f.first && f.origin == origin && f.scripting == scripting;
    // The empty page of a new frame is not one that somebody went away from.
    let was_ours = !f.first && f.origin == origin;
    let url = page_url_of(page(vm), doc).unwrap_or_default();
    reveal::leaves(vm, n, &origin, doc, &url);
    let left = put_away(vm, n, goes_on).filter(|_| was_ours);
    let f = frame(page(vm), n)?;
    let wish = f.wish;
    let is_own = f.led_by.as_ref().is_none_or(|o| *o == origin);
    if is_own && f.origin == origin {
        crate::ui::carry_touch(page(vm), old_doc, doc);
    }
    let above = all_above(vm, n, &origin, wish);
    let is_same_site = frame(page(vm), n)?.origin == origin;
    sizing::turned(vm, n, is_same_site);
    if popup::of(page(vm), n).is_none() {
        let p = page(vm);
        let led_by = frame(p, n).and_then(|f| f.led_by.as_ref());
        let is_led = led_by.is_some() && led_by == origin_at(p, n);
        crate::allow::enter(p, n, doc, &origin, is_led);
    }
    let f = frames(vm).of.get_mut(&n)?;
    (f.doc, f.origin, f.scripting, f.rules) = (doc, origin, scripting, rules);
    (f.referrer, f.above) = (Some(referrer), above);
    (f.first, f.hollow, f.goes, f.refresh) = (false, false, false, None);
    f.picture = None;
    (f.unkept, f.strayed) = (false, false);
    if let Some(w) = &mut f.popup {
        w.before = None;
    }
    if !goes_on {
        f.realm = None;
    }
    let (own, looked_into) = (f.realm, f.front.is_some());
    if is_object(&page(vm).dom, n) {
        // It is as large as a frame from now on, not as what it holds in case
        // there is nothing to show.
        crate::boxes::resized(page(vm), n);
    }
    if let Some(r) = own {
        vm.in_realm(r, |vm| crate::windows::take_document(vm, doc));
    } else if scripting || looked_into {
        window_for(vm, n);
    }
    let f = frame(page(vm), n)?;
    let (realm, step) = (f.realm, !f.replaces);
    crate::location::document_came(vm, n, realm, &url, step, is_first);
    if let Some(r) = realm {
        vm.in_realm(r, |vm| crate::performance::document_began(vm, left));
    }
    kept::forget_lost(vm);
    realm.filter(|_| scripting)
}
/// The page in a frame makes room for another one. `goes_on` when its window
/// serves that one too. It is kept as it is if somebody may go back to it and
/// nothing speaks against that. Says when it was told that it is over, and when
/// it had done what it does on that.
fn put_away(vm: &mut Vm, n: NodeId, goes_on: bool) -> Option<[f64; 2]> {
    let f = frame(page(vm), n)?;
    let (old, old_doc) = (f.realm, f.doc);
    if let Some(r) = old.filter(|_| !f.first) {
        vm.in_realm(r, |vm| {
            crate::location::leaves(vm);
            crate::location::note_policy(vm);
        });
    }
    let stays = !goes_on && kept::may_be_kept(vm, n);
    leave_marked(vm, n, stays);
    let left = old.and_then(|r| crate::performance::left_at(page(vm), r));
    // One that is put aside does not go on holding the mouse.
    crate::pointer_lock::page_left(vm, old_doc);
    if stays {
        for r in all_within(page(vm), n) {
            crate::fetch::load::window_rests(page(vm), r);
        }
    }
    // What it did on that may be a reason to end it after all.
    if stays && kept::may_be_kept(vm, n) {
        kept::keep(vm, n);
        return left;
    }
    fold_inner(vm, n, old_doc);
    for inner in frames_in(page(vm), old_doc) {
        remove(vm, inner);
    }
    if let (Some(r), false) = (old, goes_on) {
        stop(vm, r);
    }
    forget_files(vm, n, old_doc);
    crate::whole::page_left(vm, old_doc);
    left
}
/// The frames within a page go with it, but not the steps that they have taken.
fn fold_inner(vm: &mut Vm, n: NodeId, doc: NodeId) {
    let mut look = frames_in(page(vm), doc);
    let mut seen = HashSet::new();
    while let Some(inner) = look.pop() {
        if popup::of(page(vm), inner).is_some() || !seen.insert(inner) {
            continue;
        }
        crate::location::fold_frame(vm, inner, n);
        if let Some(doc) = frame(page(vm), inner).map(|f| f.doc) {
            look.extend(frames_in(page(vm), doc));
        }
    }
}
/// Tells the scripts of a window that its page is being left. When it `stays`,
/// it is only put aside, and nothing of it is over.
fn leave(vm: &mut Vm, r: RealmId, stays: bool) {
    frames(vm).goodbyes += 1;
    vm.in_realm(r, |vm| {
        let window = Target::Obj(vm.global);
        let own = page(vm).doc();
        let doc = Target::Node(own);
        page(vm).part::<reader::Readers>().leaving.push(own);
        let e = crate::event::trusted(
            vm,
            &crate::event::PAGE_TRANSITION_EVENT,
            "pagehide",
            crate::event::TRANSITION,
            &[("persisted", Value::bool(stays))],
        );
        let told = crate::event::dispatch_shown(vm, window, doc, e);
        // From here on nobody sees it.
        page(vm).part::<reader::Readers>().unseen.push(own);
        if stays {
            crate::performance::put_aside(vm, true);
        }
        let how = crate::event::BUBBLES;
        let told = told.and_then(|_| crate::event::fire(vm, doc, "visibilitychange", how));
        crate::passing::page_left(vm);
        if !stays && told.is_ok() {
            let e = crate::event::trusted(vm, &crate::event::EVENT, "unload", QUIET, &[]);
            crate::performance::leaves(vm, false);
            let _ = crate::event::dispatch_shown(vm, window, doc, e);
            crate::performance::leaves(vm, true);
        }
        let readers = page(vm).part::<reader::Readers>();
        readers.leaving.pop();
        readers.unseen.pop();
        crate::fetch::later::send_all(vm);
        crate::reporting::send_all(vm);
    });
    frames(vm).goodbyes -= 1;
}
/// The windows of a frame and of all the frames in it. A script can have put a
/// frame into its own page, so none is looked into twice.
fn all_within(p: &Page, n: NodeId) -> Vec<RealmId> {
    let mut all = Vec::new();
    let mut seen = HashSet::new();
    let mut look = vec![n];
    while let Some(n) = look.pop() {
        if let Some(f) = frame(p, n).filter(|_| seen.insert(n)) {
            all.extend(f.realm);
            look.extend(frames_in(p, f.doc));
        }
    }
    all
}
/// The same with a mark on the frame, which goes nowhere else meanwhile.
fn leave_marked(vm: &mut Vm, n: NodeId, stays: bool) {
    let mark = |vm: &mut Vm, on: bool| {
        if let Some(f) = frames(vm).of.get_mut(&n) {
            f.leaving = on;
        }
    };
    mark(vm, true);
    leave_all(vm, n, stays);
    mark(vm, false);
}
fn leave_all(vm: &mut Vm, n: NodeId, stays: bool) {
    for r in all_within(page(vm), n) {
        if is_live(page(vm), r) {
            leave(vm, r, stays);
        }
    }
}
/// Tells the scripts of a frame that it is about to go somewhere else. Nobody
/// is asked whether it may, whatever they answer: the person has most likely
/// not touched it.
fn ask_to_leave(vm: &mut Vm, n: NodeId) {
    let mark = |vm: &mut Vm, on: bool| {
        if let Some(f) = frames(vm).of.get_mut(&n) {
            f.asks = on;
        }
    };
    mark(vm, true);
    frames(vm).goodbyes += 1;
    for r in all_within(page(vm), n) {
        vm.in_realm(r, |vm| {
            let e = &crate::event::BEFORE_UNLOAD_EVENT;
            let how = crate::event::CANCELABLE;
            let e = crate::event::trusted(vm, e, "beforeunload", how, &[]);
            let own = page(vm).doc();
            page(vm).part::<reader::Readers>().leaving.push(own);
            let window = Target::Obj(vm.global);
            let _ = crate::event::dispatch_shown(vm, window, Target::Node(own), e);
            page(vm).part::<reader::Readers>().leaving.pop();
        });
    }
    frames(vm).goodbyes -= 1;
    mark(vm, false);
}
/// The same before the scripts of the page are asked about the step through the
/// history that would leave it. They do not hear of that twice.
pub fn ask_first(vm: &mut Vm, n: NodeId) {
    if frame(page(vm), n).is_none_or(|f| f.leaving || f.asks) {
        return;
    }
    ask_to_leave(vm, n);
    if let Some(f) = frames(vm).of.get_mut(&n) {
        f.was_asked = true;
    }
}
/// Shows a document whose text is all there.
fn show_text(vm: &mut Vm, n: NodeId, doc: NodeId, terms: Terms, text: &str) {
    match put(vm, n, doc, terms) {
        Some(r) => vm.in_realm(r, |vm| {
            reader::begin(vm, doc, false);
            reader::push(vm, doc, text);
            reader::end(vm, doc);
        }),
        None => {
            read_whole(vm, doc, text);
            shown(vm, n);
        }
    }
}
/// Reads a document that no script of its own is to see.
fn read_whole(vm: &mut Vm, doc: NodeId, text: &str) {
    if page(vm).dom.is_html_doc(doc) {
        crate::parsing::read_html(vm, doc, text);
        return;
    }
    if let Err(e) = kobo_dom::xml::parse_document(&mut page(vm).dom, doc, text) {
        page(vm).dom.replace_all(doc, None);
        crate::parsing::say_error(vm, doc, None, &e);
    }
}
/// A document without scripts is in its frame: fetches its sheets, and lets
/// the page know in a while.
fn shown(vm: &mut Vm, n: NodeId) {
    let Some(f) = frames(vm).of.get_mut(&n) else {
        return;
    };
    f.quiet = true;
    let doc = f.doc;
    let _ = crate::css::sheets::frame_shown(vm, doc);
    if let Some(r) = frame(page(vm), n).and_then(|f| f.realm) {
        vm.in_realm(r, is_read);
    }
    if !crate::css::sheets::is_waiting(vm, doc) {
        tell(vm, n);
    }
}
/// The document of the running window came as a whole, and nothing is left to
/// be done for it.
fn is_read(vm: &mut Vm) {
    page(vm).ready_state = "complete";
    page(vm).settled = true;
    page(vm).content_told = true;
    page(vm).part::<reader::Readers>().stage = Stage::Loaded;
}
/// The sheets of a document are there, so its frame may say that it is loaded.
pub fn styled(vm: &mut Vm, doc: NodeId) {
    if let Some(n) = frame_of(page(vm), doc) {
        tell(vm, n);
    }
}
/// Says in a while that a frame has loaded, once for each document.
fn tell(vm: &mut Vm, n: NodeId) {
    let p = page(vm);
    let Some(f) = frame(p, n).filter(|f| f.quiet) else {
        return;
    };
    let waits = |n: &NodeId| frame(p, *n).is_some_and(|f| f.holds.is_some());
    if frames_in(p, f.doc).iter().any(waits) {
        // It is asked again when the last of them has loaded.
        return;
    }
    let Some(f) = frames(vm).of.get_mut(&n) else {
        return;
    };
    f.quiet = false;
    let (turn, doc) = (f.turn, f.doc);
    sizing::ready(vm, doc);
    in_realm_of(vm, n, |vm| {
        let node = wrap(vm, n);
        let job = vm.new_array(vec![node, Value::from_u32(turn)]);
        crate::task::queue(
            vm,
            |vm, job| {
                let v = vm.collect(job)?;
                let n = conv::node(vm, v[0])?;
                let turn = frame(page(vm), n).map(|f| f64::from(f.turn));
                if turn != v[1].as_num() {
                    return Ok(());
                }
                let r = fire(vm, Target::Node(n), "load", QUIET);
                release(vm, n);
                r.map(|_| ())
            },
            job.into(),
        );
    });
}
/// The running window has loaded, which its frame hears of.
pub fn loaded(vm: &mut Vm) -> Res<()> {
    let p = page(vm);
    let Some(n) = frame_at(p, p.realm) else {
        return Ok(());
    };
    let again = frames(vm).coming.values().any(|c| c.frame == n);
    in_realm_of(vm, n, |vm| {
        let r = fire(vm, Target::Node(n), "load", QUIET);
        if !again {
            release(vm, n);
        }
        r.map(|_| ())
    })
}

// ---- Loading ----

/// Sends a frame to another address. `from` is the realm of whoever does.
pub fn go(vm: &mut Vm, n: NodeId, to: Navigation, from: Option<RealmId>) {
    go_by(vm, n, to, from, None);
}
/// The same for a link or a form.
fn go_by(vm: &mut Vm, n: NodeId, mut to: Navigation, from: Option<RealmId>, by: Option<NodeId>) {
    if let Some(f) = frames(vm).of.get_mut(&n) {
        f.was_asked = false;
    }
    if let Some(from) = from {
        crate::safe::lead(page(vm), from, by, &mut to.url);
    }
    if let Some(from) = from {
        if !may_go(vm, n, &mut to, by, from) {
            return;
        }
    }
    crate::location::forget_coming(vm, n);
    let stand = from.and_then(|r| stand_of(vm, r));
    go_as(vm, n, to, from, stand, by);
}
/// Whether the scripts of a frame let it go to another page. What leads to
/// another place on the same one they are asked about when it gets there.
/// Nor are they when another origin sends it somewhere, whoever's page the
/// frame is in: they would learn from it what that one does.
fn may_go(vm: &mut Vm, n: NodeId, to: &mut Navigation, by: Option<NodeId>, from: RealmId) -> bool {
    let p = page(vm);
    let Some(f) = frame(p, n).filter(|f| !f.leaving && !f.asks && !f.first) else {
        return true;
    };
    let (Some(r), Some(here)) = (f.realm, page_url_of(p, f.doc)) else {
        return true;
    };
    let old = Url::parse(&here, None).map(|u| u.without_fragment());
    let same = |u: &Url| u.fragment.is_some() && Some(u.without_fragment()) == old;
    let Some(url) = Url::parse(&to.url, None) else {
        return true;
    };
    if url.scheme == "javascript" || to.method == "GET" && same(&url) {
        return true;
    }
    if p.origin_of(from).is_none_or(|o| !f.origin.may_look(o)) {
        return true;
    }
    let asked = vm.in_realm(r, |vm| {
        to.replace |= crate::location::takes_place_of(vm, to, &here);
        let m = Move {
            source: by,
            ..Move::new(Kind::of(to.replace), &to.url)
        };
        crate::navigation::announce(vm, m)
    });
    matches!(asked, Ok(Some(_)))
}
/// Whether the page of a window is hearing that it is being left.
pub fn is_leaving(p: &Page, r: RealmId) -> bool {
    let f = frame_at(p, r).and_then(|n| frame(p, n));
    f.is_some_and(|f| f.leaving || f.asks)
}
/// Whether a frame has shown nothing but the empty page it begins with.
pub fn is_first(p: &Page, n: NodeId) -> bool {
    frame(p, n).is_none_or(|f| f.first)
}
fn go_as(
    vm: &mut Vm,
    n: NodeId,
    to: Navigation,
    from: Option<RealmId>,
    stand: Option<Stand>,
    by: Option<NodeId>,
) {
    if frame(page(vm), n).is_none_or(|f| f.leaving || f.asks) {
        return;
    }
    let Some(url) = Url::parse(&to.url, None) else {
        return;
    };
    frames(vm).late.retain(|l| l.frame != n);
    let begins = from.is_none();
    let from_realm = from;
    let by_whom = from.unwrap_or_else(|| realm_around(page(vm), n));
    let from = stand.as_ref().map(|s| s.origin.clone());
    if to.url.starts_with("javascript:") {
        // Whatever else is on its way comes all the same, unless this gives a
        // page of its own.
        if let Some(f) = frames(vm).of.get_mut(&n) {
            f.begins &= begins && f.first;
        }
        // A frame that begins with one is sent there by the page it stands in.
        let sent = from_realm.map_or((page(vm).realm_of_node(n), Some(n)), |r| (r, by));
        run_address(vm, n, &to.url, (from, sent));
        return;
    }
    let p = page(vm);
    let here = frame(p, n).and_then(|f| page_url_of(p, f.doc));
    let again = frame(p, n).is_some_and(|f| f.again || f.empty);
    if to.method == "GET" && url.fragment.is_some() && !again {
        let old = here.as_ref().and_then(|u| Url::parse(u, None));
        if old.is_some_and(|h| h.without_fragment() == url.without_fragment()) {
            to_part(vm, n, &to, &url.href(), by);
            return;
        }
    }
    let turn = begin(vm, n);
    if let Some(f) = frames(vm).of.get_mut(&n) {
        f.replaces = to.replace || f.first;
        f.begins &= begins && f.first;
    }
    let own = popup::of(page(vm), n).is_some();
    if own && url.scheme == "data" {
        // Nobody could tell whose page that is.
        release(vm, n);
        if frame(page(vm), n).is_some_and(|f| f.first) {
            popup::close(vm, n);
        }
        return;
    }
    if !was_asked(vm, n) {
        ask_to_leave(vm, n);
    }
    if frame(page(vm), n).is_none_or(|f| f.turn != turn) {
        return;
    }
    let which = match popup::of(page(vm), n) {
        Some(_) => Which::All,
        None => page(vm).options.frames,
    };
    if popup::of(page(vm), n).is_none() {
        // A program that plays what scripts put together shows the player.
        let film = crate::film::embedded(&to.url);
        if let Some(film) = film.filter(|_| !cfg!(feature = "streams")) {
            show_made(vm, n, &to.url, Rules::FREE, &film.html());
            return;
        }
    }
    let rules = rules_for(page(vm), n);
    if to.url.starts_with("about:srcdoc") {
        // Only its element can say what that is.
        show_nothing(vm, n, &to.url, rules.of_nobody());
        return;
    }
    if to.url.starts_with("about:") || which == Which::None {
        if !own && from_realm.is_some() {
            // The script that sends it there still finds the page that is left.
            frames(vm).blank.retain(|b| b.frame != n);
            frames(vm).blank.push(Blank {
                frame: n,
                turn,
                to,
                from: from_realm,
                stand,
            });
            let node = wrap(vm, n);
            in_realm_of(vm, n, |vm| crate::task::queue(vm, blank_due, node));
            return;
        }
        show_blank(vm, n, to, (from_realm, by_whom), (stand, rules));
        return;
    }
    let holder = page(vm).dom.node(n).doc;
    // A window of its own is nobody's frame.
    let framed = !own && popup::of(page(vm), n).is_none();
    let what = policy_word(page(vm), n);
    if framed && !crate::csp::may_use(vm, holder, what, &to.url) {
        if page(vm).dom.is_html(n, &local_name!("object")) {
            return fall_back(vm, n);
        }
        show_nothing(vm, n, &to.url, rules.of_nobody());
        return;
    }
    if which == Which::SameOrigin && !is_near(page(vm), n, &to.url) {
        // Most of them are advertisements, and nobody could look into it.
        show_nothing(vm, n, &to.url, rules);
        return;
    }
    if which == Which::Seen && !is_near(page(vm), n, &to.url) {
        let needs_box = is_tiny(&page(vm).dom, n);
        if needs_box
            && (from_realm.is_some()
                || to.method != "GET"
                || !page(vm).dom.is_html(n, &local_name!("iframe")))
        {
            show_nothing(vm, n, &to.url, rules);
            return;
        }
        // The page is not kept from having loaded by it.
        release(vm, n);
        frames(vm).apart.push(Apart {
            frame: n,
            turn,
            needs_box,
            to,
            from: from_realm,
        });
        page(vm).tasks.draw();
        return;
    }
    fetch(vm, n, turn, to, from_realm);
}
/// The empty page that a script has sent a frame to comes in, unless the frame
/// has gone elsewhere since.
fn blank_due(vm: &mut Vm, node: Value) -> Res<()> {
    let n = conv::node(vm, node)?;
    let all = &mut frames(vm).blank;
    let Some(at) = all.iter().position(|b| b.frame == n) else {
        return Ok(());
    };
    let b = all.remove(at);
    if frame(page(vm), n).is_some_and(|f| f.turn == b.turn) {
        let by = b.from.filter(|&r| vm.has_realm(r));
        let by = by.unwrap_or_else(|| realm_around(page(vm), n));
        let rules = rules_for(page(vm), n);
        show_blank(vm, n, b.to, (b.from, by), (b.stand, rules));
    }
    Ok(())
}
/// Shows an empty page, for the window that sends the frame there and the one
/// that this is done in the name of.
fn show_blank(
    vm: &mut Vm,
    n: NodeId,
    to: Navigation,
    (from, by): (Option<RealmId>, RealmId),
    (stand, rules): (Option<Stand>, Rules),
) {
    let Some(url) = Url::parse(&to.url, None) else {
        return;
    };
    let origin = stand.as_ref().map(|s| s.origin.clone());
    let origin = origin_for(vm, n, &to.url, origin, rules);
    let base = stand.and_then(|s| s.base);
    let base = base.filter(|_| to.url.starts_with("about:blank"));
    let doc = make(vm, n, &to.url, "text/html", base);
    let maker = from.and_then(|r| page(vm).doc_of(r));
    let maker = maker.unwrap_or(page(vm).dom.node(n).doc);
    crate::csp::inherit(page(vm), doc, maker);
    let referrer = vm.in_realm(by, |vm| says_from(vm, &to, &url));
    let terms = (origin, rules, referrer.unwrap_or_default());
    if popup::of(page(vm), n).is_some() {
        // Whoever opened it listens to the window, and expects to find the
        // empty page at once.
        show_text(vm, n, doc, terms, "");
        if let Some(r) = frame(page(vm), n).and_then(|f| f.realm) {
            vm.in_realm(
                r,
                |vm| while matches!(reader::advance(vm, doc), Ok(true)) {},
            );
        }
        return;
    }
    put(vm, n, doc, terms);
    crate::parsing::read_html(vm, doc, "");
    shown(vm, n);
}
/// Whether the scripts of a frame know already that it goes somewhere.
fn was_asked(vm: &mut Vm, n: NodeId) -> bool {
    let f = frames(vm).of.get_mut(&n);
    f.is_some_and(|f| std::mem::take(&mut f.was_asked))
}
/// Shows another part of the page that is in a frame already. What is on its
/// way there still comes.
fn to_part(vm: &mut Vm, n: NodeId, to: &Navigation, url: &str, by: Option<NodeId>) {
    let p = page(vm);
    let Some(f) = frame(p, n) else { return };
    let (doc, realm) = (f.doc, f.realm);
    // The same address again is no new place for the page itself, but one for
    // those who cannot know that it is the same.
    let is_same = page_url_of(p, doc).is_some_and(|here| here == url);
    let is_own = to.from.is_empty() || f.origin.text() == to.from;
    let replace = to.replace || f.first || is_same && is_own;
    // Nor may another site ask what words are in it.
    let url = match is_own {
        true => url,
        false => crate::location::passage::plain(url),
    };
    let Some(r) = realm else {
        if let Some(d) = page(vm).dom.document_mut(doc) {
            d.url = crate::location::passage::plain(url).into();
        }
        return;
    };
    let _ = vm.in_realm(r, |vm| {
        let replace = replace && !(is_same && !to.replace && crate::navigation::must_push(vm));
        crate::location::to_part(vm, url, replace, by)
    });
}
/// What a page may hear of the running window, which leads there. An element
/// that does so goes before the page that it is on.
fn says_from(vm: &mut Vm, to: &Navigation, url: &Url) -> Option<String> {
    let policy = match to.policy {
        "" => crate::fetch::policy::of_page(vm),
        own => own,
    };
    let own = crate::windows::address(vm);
    crate::fetch::policy::referrer(policy, &own, url).filter(|_| to.referrer)
}
/// Whether its page says itself that nobody is to see anything of a frame.
fn is_tiny(dom: &Dom, n: NodeId) -> bool {
    let small = |name: &LocalName| {
        let t = dom.attr(n, name).map(Text::to_str);
        let t = t.as_deref().map(|t| t.trim().trim_end_matches("px"));
        t.and_then(|t| t.parse::<f32>().ok())
            .is_some_and(|t| t < 3.0)
    };
    dom.has_attr(n, &local_name!("hidden"))
        || small(&local_name!("width"))
        || small(&local_name!("height"))
}
/// Whether there are frames that wait to be seen.
pub fn is_waiting(p: &Page) -> bool {
    let f = p.part_ref::<Frames>();
    f.is_some_and(|f| !f.late.is_empty() || p.settled && !f.apart.is_empty())
}
/// Fetches what belongs into the frames that have come near. One within
/// something hidden is fetched too: what asks for consent is not shown before
/// its page has said that it is there.
pub fn look_near(vm: &mut Vm) {
    if !is_waiting(page(vm)) {
        return;
    }
    let far = crate::intersection::ahead(page(vm)).max(2.0);
    for l in std::mem::take(&mut frames(vm).late) {
        match crate::image::is_near(page(vm), l.frame, far) {
            true => come_late(vm, l),
            false => frames(vm).late.push(l),
        }
    }
    if !page(vm).settled {
        return;
    }
    let mut left = Vec::new();
    let mut all = std::mem::take(&mut frames(vm).apart);
    // When the budget is tight, frames with a box go before those
    // waiting for an ancestor to become visible.
    let mut collapsed = 0;
    let missing = if all.len() > MOST_APART.saturating_sub(frames(vm).had_apart) {
        f64::MAX
    } else {
        f64::MIN
    };
    let top =
        |p: &Page, a: &Apart| crate::layout::element(p, a.frame).map_or(missing, |b| b.border.y);
    let p = page(vm);
    all.sort_by(|a, b| top(p, a).total_cmp(&top(p, b)));
    for mut a in all {
        let room = frames(vm).had_apart < MOST_APART;
        let p = page(vm);
        if frame(p, a.frame).is_none_or(|f| f.turn != a.turn) {
            continue;
        }
        let place = crate::layout::element(p, a.frame);
        let is_seen = !is_tiny(&p.dom, a.frame)
            && place.as_ref().map_or(!a.needs_box, |b| {
                b.border.width >= 3.0 && b.border.height >= 3.0
            });
        // Layout already revisits pending frames when styles or geometry
        // change. Keep a bounded set of initial iframe GETs there. A new
        // navigation invalidates the old turn before it can be fetched.
        if !is_seen
            && collapsed < MOST_APART
            && a.from.is_none()
            && a.to.method == "GET"
            && p.dom.is_html(a.frame, &local_name!("iframe"))
            && room
        {
            collapsed += 1;
            a.needs_box = true;
            left.push(a);
            continue;
        }
        if is_seen && place.is_some() && !crate::image::is_near(p, a.frame, far) {
            left.push(a);
            continue;
        }
        if is_seen && room {
            if a.needs_box {
                let holder = page(vm).dom.node(a.frame).doc;
                if !crate::csp::may_use(vm, holder, crate::csp::What::Frame, &a.to.url) {
                    let rules = rules_for(page(vm), a.frame);
                    show_nothing(vm, a.frame, &a.to.url, rules.of_nobody());
                    continue;
                }
            }
            frames(vm).had_apart += 1;
            fetch(vm, a.frame, a.turn, a.to, a.from);
        } else {
            let rules = rules_for(page(vm), a.frame);
            show_nothing(vm, a.frame, &a.to.url, rules);
        }
    }
    frames(vm).apart.append(&mut left);
}
fn fetch(vm: &mut Vm, n: NodeId, turn: u32, to: Navigation, from_realm: Option<RealmId>) {
    let Some(url) = Url::parse(&to.url, None) else {
        return;
    };
    let p = page(vm);
    let from = from_realm.unwrap_or(realm_around(p, n));
    // What is told depends on where it goes in the end.
    let safe = match popup::of(p, n) {
        Some(_) => None,
        None => crate::safe::instead(p, realm_around(p, n), &url, false),
    };
    let url = safe.unwrap_or(url);
    let led_by = page(vm).origin_of(from).cloned();
    if let Some(f) = frames(vm).of.get_mut(&n) {
        f.led_by = led_by;
    }
    if from_realm.is_some() && ahead::takes(vm, n, turn, &to, from) {
        return;
    }
    let mut request = Request::get(&url.without_fragment());
    #[cfg(feature = "offline")]
    if let Some(hash) = url.fragment.as_ref() {
        // It is taken off again before anybody is asked.
        request.url = format!("{}#{hash}", request.url);
    }
    request.rank = Rank::Later;
    let e = page(vm).dom.element(n);
    request.initiator = match e.map(|e| &e.name.local) {
        Some(name) if *name == local_name!("frame") => "frame",
        Some(name) if *name == local_name!("embed") => "embed",
        Some(name) if *name == local_name!("object") => "object",
        _ => "iframe",
    };
    request.by_reader = to.by_reader;
    if let Some(w) = frames(vm).of.get_mut(&n).and_then(|f| f.popup.as_mut()) {
        w.led |= to.by_reader;
    }
    request.method = to.method;
    request.body = to.body;
    if let Some(kind) = to.content_type {
        request.headers.push(("Content-Type".into(), kind));
    }
    request.policy = to.policy;
    if to.referrer {
        page(vm).tell_from(from, &mut request);
    }
    let own = request.referrer().map(str::to_string);
    let policy = request.policy;
    // Whoever may have led there first, the page asks for itself now.
    let itself = frame(page(vm), n).filter(|f| f.again).and_then(|f| f.realm);
    #[cfg(feature = "offline")]
    {
        let p = page(vm);
        let around = popup::of(p, n).is_none().then(|| realm_around(p, n));
        crate::offline::registry::know_for(vm, around, &request.url);
        crate::offline::jobs::page_sets_out(vm, around, &request.url);
    }
    let sender = page(vm).doc_of(itself.unwrap_or(from));
    let handed = crate::csp::handed(page(vm), &to.url, sender);
    let request = page(vm).sign_step(n, itself.unwrap_or(from), request);
    let id = page(vm).wire.borrow_mut().start(request);
    // Whoever is left by it must not take it along.
    page(vm).wire.borrow_mut().of_page(id);
    page(vm).wire.borrow_mut().stands_apart(id);
    let c = Coming {
        frame: n,
        turn,
        asked: url.href(),
        url: url.href(),
        kind: String::new(),
        bytes: Bytes::default(),
        size: 0,
        missing: false,
        into: None,
        text: String::new(),
        picture: None,
        plain: false,
        referrer: own.unwrap_or_default(),
        policy,
        handed,
        early: None,
    };
    frames(vm).coming.insert(id, c);
}
/// Whether an address belongs to the site that the page itself is from.
fn is_near(p: &Page, n: NodeId, url: &str) -> bool {
    let own = crate::url::origin(url);
    if own == "null" {
        return !url.starts_with("http");
    }
    let main = p.origin_of(MAIN).map(Origin::text);
    main == Some(&*own) || origin_at(p, n).map(Origin::text) == Some(&*own)
}
/// An `object` has nothing to show: what stands in it is shown instead.
fn fall_back(vm: &mut Vm, n: NodeId) {
    let held = frames(vm).of.get_mut(&n).and_then(|f| f.holds.take());
    remove(vm, n);
    crate::boxes::resized(page(vm), n);
    // The page around it waits for what comes instead, too.
    let _ = in_realm_of(vm, n, |vm| look_inside(vm, n));
    let _ = in_realm_of(vm, n, |vm| fire(vm, Target::Node(n), "error", QUIET));
    let_go(vm, n, held);
}
/// An empty page in place of one that is not fetched.
fn show_nothing(vm: &mut Vm, n: NodeId, url: &str, rules: Rules) {
    #[cfg(feature = "offline")]
    crate::offline::clients::arrived(vm, Some(n), None);
    show_made(vm, n, url, rules, "");
    if let Some(f) = frames(vm).of.get_mut(&n) {
        f.empty = true;
    }
}
/// A page of our own in place of the one at an address. It has no scripts, and
/// to those around it, it is that other one.
fn show_made(vm: &mut Vm, n: NodeId, url: &str, rules: Rules, html: &str) {
    let origin = origin_for(vm, n, url, None, rules);
    let doc = make(vm, n, url, "text/html", None);
    let rules = Rules {
        scripts: false,
        ..rules
    };
    put(vm, n, doc, (origin, rules, String::new()));
    crate::parsing::read_html(vm, doc, html);
    shown(vm, n);
}
fn page_url_of(p: &Page, doc: NodeId) -> Option<String> {
    p.dom.document(doc).map(|d| d.url.clone())
}
/// Runs the script in a `javascript:` address in a while. Text that it gives
/// is the frame's next page. Whoever sends it there is known by its origin, its
/// window, and the element that does it.
fn run_address(
    vm: &mut Vm,
    n: NodeId,
    url: &str,
    (from, (by, link)): (Option<Origin>, (RealmId, Option<NodeId>)),
) {
    let (turn, target, source) = {
        let p = page(vm);
        let Some(f) = frame(p, n) else { return };
        let from = from.as_ref().or(origin_at(p, n));
        if !f.scripting || !from.is_some_and(|o| o.may_look(&f.origin)) {
            return;
        }
        let Some(source) = p.doc_of(by) else { return };
        (f.turn, f.doc, source)
    };
    // Keep the documents themselves alive until dispatch. A window and even
    // its first realm can survive the replacement of its document.
    let target_node = wrap(vm, target);
    let source_node = wrap(vm, source);
    let url = vm.in_realm(by, |vm| crate::location::admit(vm, url, link));
    // A policy of the page is a script, which may have taken the frame away.
    if !address_current(page(vm), n, turn, by, source, target) {
        return;
    }
    let Ok(Some(url)) = url else { return };
    hold(vm, n);
    in_realm_of(vm, n, |vm| {
        let node = wrap(vm, n);
        let url = vm.new_str(&url);
        let job = vec![
            node,
            Value::from_u32(turn),
            url,
            Value::from_u32(by.into()),
            target_node,
            source_node,
        ];
        let job = vm.new_array(job);
        crate::task::queue(vm, address_due, job.into());
    });
}
fn address_current(
    p: &Page,
    n: NodeId,
    turn: u32,
    by: RealmId,
    source: NodeId,
    target: NodeId,
) -> bool {
    let Some(f) = frame(p, n) else { return false };
    f.turn == turn
        && f.doc == target
        && f.scripting
        && is_live(p, by)
        && p.doc_of(by) == Some(source)
        && p.origin_of(by)
            .is_some_and(|origin| origin.may_look(&f.origin))
}

fn address_due(vm: &mut Vm, job: Value) -> Res<()> {
    let v = vm.collect(job)?;
    let n = conv::node(vm, v[0])?;
    let address = vm.to_text(v[2])?;
    let Some(turn) = v[1].as_num() else {
        return Ok(());
    };
    let Some(by) = v[3].as_num() else {
        return Ok(());
    };
    let by = by as RealmId;
    let target = conv::node(vm, v[4])?;
    let source = conv::node(vm, v[5])?;
    let current = |p: &Page| address_current(p, n, turn as u32, by, source, target);
    let realm = if current(page(vm)) {
        ensure(vm, n)
    } else {
        None
    };
    let Some(r) = realm.filter(|&r| {
        let p = page(vm);
        current(p) && p.doc_of(r) == Some(target)
    }) else {
        // Only release the wait belonging to this document.
        if frame(page(vm), n)
            .is_some_and(|f| f64::from(f.turn) == turn && f.doc == target && !f.goes)
        {
            release(vm, n);
        }
        return Ok(());
    };
    let given = vm.in_realm(r, |vm| crate::location::run_address(vm, &address, by))?;
    // Setting an address gives that address as text. Where it leads counts, and
    // not the text.
    let has_gone = |f: &Frame| f.doc != target || (f.goes && f64::from(f.turn) != turn);
    if frame(page(vm), n).is_some_and(has_gone) {
        return Ok(());
    }
    if let (Some(text), Some(f)) = (given, frame(page(vm), n)) {
        let (origin, old) = (f.origin.clone(), f.doc);
        begin(vm, n);
        if let Some(f) = frames(vm).of.get_mut(&n) {
            // It is what this address shows from now on.
            f.replaces = true;
        }
        let told = referrer_of(page(vm), old);
        let url = page_url_of(page(vm), old).unwrap_or_default();
        let doc = make(vm, n, &url, "text/html", None);
        crate::csp::inherit(page(vm), doc, old);
        let rules = rules_for(page(vm), n);
        show_text(vm, n, doc, (origin, rules, told), &text);
        return Ok(());
    }
    // The empty page counts as loaded once, whatever else is run in it.
    let begins = { frames(vm).of.get_mut(&n) }.is_some_and(|f| std::mem::take(&mut f.begins));
    if begins {
        fire(vm, Target::Node(n), "load", QUIET)?;
    }
    if frame(page(vm), n).is_some_and(|f| !f.goes) {
        release(vm, n);
    }
    Ok(())
}

/// A window has given a blob an address, or taken it back. What is shown from
/// there acts for whoever made it.
pub fn note_blob(vm: &mut Vm, url: &str, there: bool) {
    let by = match page(vm).origin {
        Origin::Opaque(n) => n,
        Origin::Known(_) => return,
    };
    let all = &mut frames(vm).addresses;
    if there {
        all.insert(url.into(), by);
    } else {
        all.remove(url);
    }
}
/// A script writes a page of its own into a frame, so that whatever was on its
/// way there is not wanted any more, nor what the old page has asked for.
pub fn stop_going(vm: &mut Vm, doc: NodeId) {
    let Some(n) = frame_of(page(vm), doc) else {
        return;
    };
    let was_going = give_up(vm, n);
    crate::location::give_up_way(vm, n, true);
    if let (true, Some(r)) = (was_going, frame(page(vm), n).and_then(|f| f.realm)) {
        page(vm).wire.borrow_mut().cancel_all(r);
    } else if let Some(f) = frames(vm).of.get_mut(&n).filter(|f| f.begins) {
        // Its element may name a script, which is not to run any more either.
        f.turn += 1;
    }
}
/// A script has begun the document of a frame anew. It is not the empty one any
/// more that every frame has at first, whose window the next page takes over.
pub fn begun_anew(vm: &mut Vm, doc: NodeId) {
    if let Some(n) = frame_of(page(vm), doc) {
        if let Some(f) = frames(vm).of.get_mut(&n).filter(|f| f.doc == doc) {
            f.first = false;
        }
    }
}
/// Another page that is on its way into a frame is not wanted any more. False
/// when there was none.
pub fn give_up(vm: &mut Vm, n: NodeId) -> bool {
    let f = frames(vm);
    let Some(own) = f.of.get_mut(&n).filter(|f| f.goes) else {
        return false;
    };
    own.goes = false;
    own.turn += 1;
    let mut coming = Vec::new();
    f.coming.retain(|&id, c| {
        // What is being read already is the page that is there.
        let is_new = c.frame == n && c.into.is_none();
        coming.extend(is_new.then_some(id));
        !is_new
    });
    for id in coming {
        page(vm).wire.borrow_mut().cancel(id);
    }
    true
}

/// `stop()` in the running window: what was on its way there and to the frames
/// in it does not come any more, and none of them says that it has loaded.
pub fn stop_loading(vm: &mut Vm) -> Res<()> {
    let p = page(vm);
    let own = frame_at(p, p.realm);
    if !is_live(p, p.realm) {
        return Ok(());
    }
    if let Some(n) = own {
        give_up(vm, n);
        crate::location::give_up_way(vm, n, true);
        release(vm, n);
    }
    let mut all = Vec::new();
    let p = page(vm);
    let mut look = frames_in(p, p.doc());
    while let Some(n) = look.pop() {
        let p = page(vm);
        if popup::of(p, n).is_none() {
            let Some(f) = frame(p, n) else { continue };
            all.push(n);
            look.extend(frames_in(p, f.doc));
        }
    }
    for n in all {
        give_up(vm, n);
        crate::location::give_up_way(vm, n, true);
        release(vm, n);
        if let Some(r) = frame(page(vm), n).and_then(|f| f.realm) {
            vm.in_realm(r, reader::give_up)?;
        }
    }
    reader::give_up(vm)
}
/// Something came from the network. False when it was not for a frame.
pub fn arrived(vm: &mut Vm, id: u64, what: &Arrival) -> bool {
    let f = frames(vm);
    let Some(c) = f.coming.get_mut(&id) else {
        return ahead::came(vm, id, what);
    };
    let stale = f.of.get(&c.frame).is_none_or(|x| x.turn != c.turn);
    if stale {
        f.coming.remove(&id);
        page(vm).wire.borrow_mut().cancel(id);
        return true;
    }
    let n = c.frame;
    let p = page(vm);
    let own = origin_at(p, n).map(|o| o.text().to_string());
    let usual = p.dom.document(p.dom.node(n).doc);
    let usual = usual.and_then(|d| encoding_rs::Encoding::for_label(d.charset.as_bytes()));
    let f = frames(vm);
    let Some(c) = f.coming.get_mut(&id) else {
        return true;
    };
    match what {
        Arrival::Sent(_) | Arrival::Picture(..) => {}
        Arrival::Head(h) => {
            // What is the same at two addresses is at the one that was gone to.
            let is_same = c.early.as_ref().is_some_and(|early| *early == h.url);
            if !h.url.is_empty() && !is_same {
                // What came after `#` is not sent and so not told either.
                let hash = c.url.find('#').map(|i| c.url[i..].to_string());
                c.url = h.url.clone();
                if let Some(hash) = hash.filter(|_| !h.url.contains('#')) {
                    c.url.push_str(&hash);
                }
            }
            if matches!(h.status, 204 | 205) || is_file(h) {
                // There is nothing to show, so what is there stays.
                let n = c.frame;
                f.coming.remove(&id);
                if let Some(f) = f.of.get_mut(&n) {
                    f.goes = false;
                }
                page(vm).wire.borrow_mut().cancel(id);
                crate::location::give_up_way(vm, n, true);
                release(vm, n);
                return true;
            }
            c.kind = h.kind().unwrap_or_else(|| "text/html".into());
            c.missing = h.status >= 400;
            c.bytes.label = of_type(&c.kind);
            // A page that does not say reads like the one around it, if that is
            // of the same site.
            let near = own.as_deref() == Some(&*crate::url::origin(&c.url));
            c.bytes.usual = usual.filter(|_| near);
            c.bytes.xml = c.kind.contains("xml") && !c.kind.contains("text/html");
            begin_page(vm, id, h);
        }
        Arrival::Data(d) if c.picture.is_some() => {
            c.size += d.len();
            if c.size > LARGEST_PICTURE {
                c.missing = true;
                page(vm).wire.borrow_mut().cancel(id);
                finish(vm, id);
            } else if let Some(file) = &mut c.picture {
                file.extend_from_slice(d);
            }
        }
        Arrival::Data(d) => {
            c.size += d.len();
            let (text, _) = c.bytes.read(d, false);
            let large = c.size > LARGEST;
            more(vm, id, &text);
            if large {
                page(vm).wire.borrow_mut().cancel(id);
                finish(vm, id);
            }
        }
        Arrival::Done => {
            let (text, _) = c.bytes.read(&[], true);
            more(vm, id, &text);
            finish(vm, id);
        }
        Arrival::Failed(_) => {
            c.missing = true;
            finish(vm, id);
        }
    }
    true
}
/// The server of an origin does not want the pages that it has given here to
/// be shown again as they were.
pub fn forget_kept(vm: &mut Vm, origin: &str) {
    if page(vm).options.kept_pages > 0 {
        kept::forget_site(vm, origin);
    }
}
/// Whether what comes under this number is for a frame, be it that this one has
/// yet to say whether it will do.
pub fn waits_for(p: &Page, id: u64) -> bool {
    let of_frame = |f: &Frames| f.coming.contains_key(&id);
    p.part_ref::<Frames>().is_some_and(of_frame) || ahead::waits_for(p, id)
}
/// Whether a server gives a file to be put somewhere, and not a page.
fn is_file(h: &crate::net::Head) -> bool {
    let says = h.header("content-disposition").unwrap_or_default();
    let how = says.split(';').next().unwrap_or_default().trim();
    how.eq_ignore_ascii_case("attachment")
}
/// The answer begins: decides what is to be made of it.
fn begin_page(vm: &mut Vm, id: u64, head: &crate::net::Head) {
    let Some(c) = frames(vm).coming.get(&id) else {
        return;
    };
    let (n, url, missing) = (c.frame, c.url.clone(), c.missing);
    let asked = c.asked.clone();
    let handed = c.handed.clone();
    let kind = c.kind.split(';').next().unwrap_or("").trim();
    let kind = kind.to_ascii_lowercase();
    if page(vm).dom.is_html(n, &local_name!("embed")) {
        let image = kind.starts_with("image/") && !kind.ends_with("+xml");
        if image || kind == "application/octet-stream" {
            return is_picture(vm, id);
        }
    } else if is_object(&page(vm).dom, n) {
        let image = kind.starts_with("image/") && !kind.ends_with("+xml");
        if missing || image || kind == "application/octet-stream" {
            return is_picture(vm, id);
        }
    }
    if let Some(f) = frames(vm).of.get_mut(&n) {
        f.strayed = crate::url::origin(&asked) != crate::url::origin(&url);
    }
    let rules = rules_for(page(vm), n).within_own(&head.headers);
    let sent_on = popup::of(page(vm), n).is_none() && crate::csp::went_on(&asked, &url);
    let holder = page(vm).dom.node(n).doc;
    let against = sent_on && {
        let what = policy_word(page(vm), n);
        !crate::csp::may_go_on(vm, Some(holder), what, (&url, &asked))
    };
    let is_made = url.starts_with("data:") || url.starts_with("blob:");
    let next = match is_made {
        true => handed.embeds,
        false => crate::embedding::Embeds::read(&url, &head.headers),
    };
    let p = page(vm);
    let refused = against
        || popup::of(p, n).is_none()
            && (p.options.frames == Which::SameOrigin && !is_near(p, n, &url)
                || !may_be_framed(vm, n, &url, head)
                || !crate::embedding::lets_in(vm, holder, next, head, (&url, &asked)));
    if refused {
        frames(vm).coming.remove(&id);
        page(vm).wire.borrow_mut().cancel(id);
        #[cfg(feature = "offline")]
        crate::offline::registry::nobody_came(page(vm), id);
        // Not even whether it was held back is for those around it to see.
        show_nothing(vm, n, &url, rules.of_nobody());
        return;
    }
    let is_window = popup::of(page(vm), n).is_some();
    let around = page(vm).realm_of_doc(holder);
    crate::clearing::frame_came(vm, (!is_window).then_some(around), &url, head);
    let medium = medium(&kind, &url);
    let is_text = kind.starts_with("text/") || kind.contains("json") || kind.contains("javascript");
    let html = matches!(&*kind, "text/html" | "");
    let xml = kind.ends_with("/xml") || kind.ends_with("+xml");
    let plain = !html && !xml;
    if plain && !is_text && medium.is_none() {
        // What cannot be shown here, such as the pages of a book, is nobody's
        // to look into. The page around it has not loaded anything either.
        frames(vm).coming.remove(&id);
        page(vm).wire.borrow_mut().cancel(id);
        if page(vm).dom.is_html(n, &local_name!("object")) {
            // Its page says what else there is, such as a link to it.
            return fall_back(vm, n);
        }
        show_nothing(vm, n, &url, rules.of_nobody());
        return;
    }
    let trip = page(vm).wire.borrow().trip(id).cloned();
    let trip = trip.or_else(|| crate::performance::of_answer(page(vm), id, &url, head));
    let c = frames(vm).coming.get(&id);
    let is_hidden = c.is_some_and(|c| c.policy == "no-referrer");
    let is_early = c.is_some_and(|c| c.early.is_some());
    let shown = if html { "text/html" } else { &*kind };
    let whole = url;
    let url = crate::location::passage::plain(&whole).to_string();
    let doc = make(vm, n, &url, shown, None);
    // Finding a passage tells how a page is scrolled, and by that what is in
    // it. So only somebody who goes there in a window that nobody else knows
    // is brought to it.
    if url.len() < whole.len() && popup::leads_to_passages(page(vm), n) {
        crate::location::passage::take(page(vm), doc, &whole);
    }
    crate::csp::given(page(vm), doc, &url, head);
    let policy = head.header("document-policy");
    crate::location::passage::heed(page(vm), doc, policy);
    if is_made {
        crate::csp::hand(page(vm), doc, handed);
    }
    let origin = origin_for(vm, n, &url, None, rules);
    // A server that has sent it on elsewhere may have been told more than who is
    // there now.
    let from = frames(vm).coming.get(&id).map(|c| {
        let is_same = crate::url::origin(&c.asked) == crate::url::origin(&url);
        let to = Url::parse(&url, None).filter(|_| !is_same);
        match to {
            Some(to) => crate::fetch::policy::referrer(c.policy, &c.referrer, &to),
            None => Some(c.referrer.clone()),
        }
        .unwrap_or_default()
    });
    let told = from.clone().unwrap_or_default();
    if !contact::page_comes(vm, n, (&asked, &url), &origin, head, &told) {
        enough(vm, id);
        show_nothing(vm, n, &url, rules.of_nobody());
        return;
    }
    keep_apart(vm, Some(n), &origin, head.header(KEEP_APART));
    if plain {
        if let Some(d) = page(vm).dom.document_mut(doc) {
            d.html = true;
        }
    }
    #[cfg(feature = "offline")]
    let from = {
        let wire = page(vm).wire.borrow();
        let told = wire.way(id).and_then(|w| w.referrer().map(String::from));
        told.or(from)
    };
    let terms = (origin, rules, from.unwrap_or_default());
    if let Some(html) = medium {
        crate::csp::shows(page(vm), doc, &url);
        enough(vm, id);
        show_text(vm, n, doc, terms, &html);
        let realm = page(vm).realm_of_node(doc);
        if vm.has_realm(realm) {
            vm.in_realm(realm, |vm| {
                if let Some(t) = trip {
                    crate::performance::document_is_fetched(vm, t, is_hidden, is_early);
                    // No more of it is waited for.
                    crate::performance::document_is_whole(vm, 0);
                }
                crate::preload::of_headers(vm, doc, &url, &head.headers)
            });
        }
        return;
    }
    let realm = put(vm, n, doc, terms);
    if let Some(r) = realm {
        vm.in_realm(r, |vm| {
            if let Some(t) = trip {
                crate::performance::document_is_fetched(vm, t, is_hidden, is_early);
            }
            crate::preload::of_headers(vm, doc, &url, &head.headers);
            crate::speculation::of_headers(vm, &url, &head.headers);
        });
    }
    if let Some(f) = frames(vm).of.get_mut(&n) {
        f.refresh = head.header("refresh").map(str::to_string);
        let says = head.header("cache-control").unwrap_or_default();
        let mut says = says.split(',').map(str::trim);
        f.unkept = says.any(|w| w.eq_ignore_ascii_case("no-store"));
    }
    #[cfg(feature = "offline")]
    match realm {
        Some(r) => crate::offline::registry::page_came(vm, r, id),
        // One without scripts is not known to its site's worker.
        None => crate::offline::registry::nobody_came(page(vm), id),
    }
    if let Some(r) = realm {
        vm.in_realm(r, |vm| reader::begin(vm, doc, false));
    }
    if let Some(c) = frames(vm).coming.get_mut(&id) {
        c.into = Some((realm.unwrap_or(NO_WINDOW), doc));
        c.plain = plain;
    }
    if plain {
        give(vm, id, "<pre>");
    }
}
/// The file is kept as it comes, to be looked at as a picture.
fn is_picture(vm: &mut Vm, id: u64) {
    if let Some(c) = frames(vm).coming.get_mut(&id) {
        c.picture = Some(Vec::new());
    }
}
/// Shows a picture in an `object` or `embed`. False when the file is none.
fn show_picture(vm: &mut Vm, id: u64, n: NodeId, url: String, file: Vec<u8>) -> bool {
    use crate::scene::pictures;
    let Look::Size(w, h) = look(&file) else {
        return false;
    };
    let Some(f) = frames(vm).of.get_mut(&n) else {
        return false;
    };
    (f.hollow, f.picture) = (true, Some((url.clone(), [w, h])));
    crate::boxes::resized(page(vm), n);
    if pictures::is_on(vm) {
        pictures::take_over(vm, id, &url, file);
        pictures::arrived(vm, id, &Arrival::Done);
    }
    true
}
/// The kind of an answer says all that is to be known of it. For the page it has
/// arrived all the same. What is shown instead is made here, so nobody serves it
/// and it is no client.
fn enough(vm: &mut Vm, id: u64) {
    frames(vm).coming.remove(&id);
    #[cfg(feature = "offline")]
    crate::offline::registry::nobody_came(page(vm), id);
    crate::performance::is_there(vm, id);
    page(vm).wire.borrow_mut().cancel(id);
}
/// The page around a picture or a film that a frame was sent to: nothing but
/// the thing itself.
fn medium(kind: &str, url: &str) -> Option<String> {
    let (class, _) = kind.split_once('/')?;
    let (before, after) = match class {
        "image" if !kind.ends_with("+xml") => ("<img", ""),
        "video" => ("<video controls autoplay", "</video>"),
        "audio" => ("<audio controls autoplay", "</audio>"),
        _ => return None,
    };
    let mut out = format!("<body marginwidth=0 marginheight=0>{before} src=\"");
    kobo_dom::write::escape_attr(&url.into(), &mut out);
    out.push_str("\">");
    out.push_str(after);
    Some(out)
}
/// Whether a site lets its page be shown inside this one.
fn may_be_framed(vm: &mut Vm, n: NodeId, url: &str, head: &crate::net::Head) -> bool {
    let p = page(vm);
    let mut around = Vec::new();
    let mut at = Some(n);
    while let Some(n) = at {
        around.push(origin_at(p, n).map_or("", Origin::text).to_string());
        at = up(p, n);
    }
    // Where a site says it both ways, the older one does not count.
    if let Some(ok) = crate::csp::may_be_framed(vm, url, head, &around) {
        return ok;
    }
    match framing(&head.headers) {
        Framing::Any => true,
        Framing::Nobody => false,
        Framing::Own => {
            let own = crate::url::origin(url);
            around.iter().all(|a| *a == own)
        }
    }
}
/// Who may show a page in a frame, by `X-Frame-Options`.
#[derive(Debug, PartialEq, Eq)]
enum Framing {
    Any,
    Own,
    Nobody,
}
fn framing(headers: &[(String, String)]) -> Framing {
    let ours = headers
        .iter()
        .filter(|h| h.0.eq_ignore_ascii_case("x-frame-options"));
    let mut said: Vec<String> = ours
        .flat_map(|h| h.1.split(','))
        .map(|w| w.trim_matches([' ', '\t']).to_ascii_lowercase())
        .collect();
    said.sort_unstable();
    said.dedup();
    let is_known = |w: &String| matches!(&**w, "deny" | "sameorigin" | "allowall");
    match &said[..] {
        // A site that contradicts itself has meant to forbid something.
        [_, _, ..] if said.iter().any(is_known) => Framing::Nobody,
        [w] if w == "deny" => Framing::Nobody,
        [w] if w == "sameorigin" => Framing::Own,
        _ => Framing::Any,
    }
}
/// More of the text is there.
fn more(vm: &mut Vm, id: u64, text: &str) {
    if frames(vm).coming.get(&id).is_some_and(|c| c.plain) {
        let text = text.replace('&', "&amp;").replace('<', "&lt;");
        give(vm, id, &text);
    } else {
        give(vm, id, text);
    }
}
fn give(vm: &mut Vm, id: u64, text: &str) {
    let Some(c) = frames(vm).coming.get_mut(&id) else {
        return;
    };
    let Some((r, doc)) = c.into else { return };
    if r == NO_WINDOW {
        c.text.push_str(text);
        return;
    }
    let charset = c.bytes.name();
    vm.in_realm(r, |vm| {
        if let (Some(name), Some(d)) = (charset, page(vm).dom.document_mut(doc)) {
            d.charset = name.into();
        }
        reader::push(vm, doc, text);
    });
}
fn finish(vm: &mut Vm, id: u64) {
    let Some(c) = frames(vm).coming.remove(&id) else {
        return;
    };
    let n = c.frame;
    match c.into {
        Some((NO_WINDOW, doc)) => {
            if let (Some(name), Some(d)) = (c.bytes.name(), page(vm).dom.document_mut(doc)) {
                d.charset = name.into();
            }
            read_whole(vm, doc, &c.text);
            shown(vm, n);
        }
        Some((r, doc)) => vm.in_realm(r, |vm| {
            crate::performance::document_is_whole(vm, c.size);
            reader::end(vm, doc)
        }),
        None if is_object(&page(vm).dom, n) => {
            let file = c.picture.filter(|_| !c.missing);
            let is_there = file.is_some_and(|file| show_picture(vm, id, n, c.url, file));
            if !is_there && page(vm).dom.is_html(n, &local_name!("object")) {
                return fall_back(vm, n);
            }
            if let Some(f) = frames(vm).of.get_mut(&n) {
                f.quiet = true;
            }
            tell(vm, n);
        }
        None => {
            // Nobody answered. That is a page of no site.
            let rules = Rules {
                scripts: false,
                own_origin: false,
                ..rules_for(page(vm), n)
            };
            show_nothing(vm, n, &c.url, rules);
        }
    }
}

// ---- Names and links ----

/// Changes what a frame is known as.
pub fn set_name(vm: &mut Vm, n: NodeId, name: Text) {
    if let Some(f) = frames(vm).of.get_mut(&n) {
        f.name = name;
    }
}
pub fn name_of(p: &Page, n: NodeId) -> Text {
    frame(p, n).map(|f| f.name.clone()).unwrap_or_default()
}
/// Where a link, a form or `open` in a window leads.
pub enum Goal {
    /// The page itself.
    Page,
    Frame(NodeId),
    /// Another window, which is for the program to find or open.
    Other,
}
/// What a `target` means in the window of a realm.
pub fn goal(p: &Page, from: RealmId, target: &Text) -> Goal {
    goal_in(p, frame_at(p, from), target)
}
/// The same for whatever is in this frame, which may have no window.
fn goal_in(p: &Page, own: Option<NodeId>, target: &Text) -> Goal {
    let of = |n: Option<NodeId>| n.map_or(Goal::Page, Goal::Frame);
    match &*target.to_str().to_ascii_lowercase() {
        "" | "_self" => return of(own),
        "_parent" => {
            let window = own.filter(|&n| popup::of(p, n).is_some());
            return of(window.or_else(|| up(p, own?)));
        }
        "_top" => return of(popup::top_of(p, own)),
        "_blank" => return Goal::Other,
        _ => {}
    }
    let main = p.part_of::<crate::window::Around>(MAIN);
    let main = main.filter(|w| w.name() == target).map(|_| None);
    let named = p.part_ref::<Frames>().into_iter().flat_map(|f| &f.of);
    let named = named.filter(|x| x.1.name == *target && !popup::is_gone(x.1));
    let mut all: Vec<Option<NodeId>> = named.map(|x| Some(*x.0)).chain(main).collect();
    if all.is_empty() {
        return Goal::Other;
    }
    // Windows that must not know of each other do not find each other either.
    let group = group(p, own);
    all.retain(|&n| self::group(p, n) == group && knows(p, own, n));
    // One that is close by is meant before one elsewhere in the page, and that
    // before another window.
    let top = popup::top_of(p, own);
    let is_within = |n: Option<NodeId>| {
        let mut around = std::iter::successors(n, |&n| up(p, n)).map(Some);
        around.any(|n| n == own) || own.is_none() && popup::top_of(p, n).is_none()
    };
    all.sort_by_key(|&n| {
        let far = popup::top_of(p, n) != top;
        (n != own, !is_within(n), far, n.map_or(0, |n| n.raw()))
    });
    all.first().map_or(Goal::Other, |&n| of(n))
}
/// Whether the page in one window may find another by its name: if it is of the
/// same origin as that or as one around it, or is in it, or knows who opened it.
fn knows(p: &Page, own: Option<NodeId>, other: Option<NodeId>) -> bool {
    let origin = |n: Option<NodeId>| match n {
        Some(n) => frame(p, n).map(|f| &f.origin),
        None => p.origin_of(MAIN),
    };
    let mine = origin(own);
    let mut at = other;
    // Openers may lead in a circle.
    for _ in 0..=p.options.most_windows {
        if popup::top_of(p, own) == at {
            return true;
        }
        let top = popup::top_of(p, at);
        let around = std::iter::successors(at, |&n| up(p, n)).map(Some);
        if around.chain([top]).any(|n| origin(n) == mine) {
            return true;
        }
        // Only a window is known by who opened it, not what is in it.
        let Some(n) = at.filter(|_| at == top) else {
            return false;
        };
        let Some(by) = frame(p, n).and_then(|f| f.opener) else {
            return false;
        };
        at = by.node();
    }
    false
}
/// Goes where a link or form in some document leads. `_self` is the frame
/// that the document is in. What the element does by itself takes the place of
/// what a script made it do just before.
pub fn follow(vm: &mut Vm, from: NodeId, mut to: Navigation, by_itself: bool) -> Res<()> {
    let p = page(vm);
    to.from = crate::asker::origin(p, realm_around(p, from));
    to.alone |= crate::blob::is_from_elsewhere(p, realm_around(p, from), &to.url);
    to.policy = crate::fetch::policy::of_element(p, from);
    to.by_reader = in_realm_of(vm, from, |vm| crate::ui::activation(page(vm)).1);
    let p = page(vm);
    let own = frame_of(p, p.dom.node(from).doc);
    let target = Text::from(&*to.target);
    let goal = goal_in(p, own, &target);
    let into = match goal {
        Goal::Frame(n) => Some(n),
        _ => None,
    };
    if let Some(name) = &to.download {
        if !rules_of(p, own).saves {
            return Ok(());
        }
        // The page that the link is on hears of it, as it stays.
        let m = Move {
            source: Some(from),
            download: Some(name.clone()),
            ..Move::new(Kind::Push, &to.url)
        };
        let goes = in_realm_of(vm, from, |vm| {
            let goes = crate::navigation::announce(vm, m)?.is_some();
            if goes {
                crate::navigation::stop(vm)?;
            }
            Ok(goes)
        })?;
        if !goes {
            return Ok(());
        }
    }
    let has_plan = |vm: &mut Vm| frames(vm).planned.iter().any(|p| Some(p.into) == into);
    if by_itself && leads_nowhere(page(vm), from, &to.url) && has_plan(vm) {
        // Many pages have a script send a form where such a link is pressed.
        return Ok(());
    }
    let planned = &mut frames(vm).planned;
    planned.retain(|p| p.from != from || !by_itself && Some(p.into) != into);
    let is_form = page(vm).dom.is_html(from, &local_name!("form"));
    let is_web = to.url.starts_with("http:") || to.url.starts_with("https:");
    if let Some(n) = into.filter(|_| to.download.is_none() && !is_form && is_web) {
        // A link leads there at once, and a script that has clicked it finds
        // the new address. Only a form waits for the script that sends it.
        let r = in_realm_of(vm, from, |vm| vm.realm());
        if may_send(page(vm), r, Some(n)) {
            go_by(vm, n, to, Some(r), Some(from));
        }
        return Ok(());
    }
    if let Some(n) = into.filter(|_| to.download.is_none()) {
        let f = frames(vm);
        f.plans += 1;
        let plan = f.plans;
        f.planned.push(Plan {
            id: plan,
            from,
            into: n,
            to,
        });
        let job = Value::from_u32(plan);
        let run = |vm: &mut Vm, job: Value| {
            let from = vm.realm();
            let plan = vm.to_uint32(job)?;
            let all = &mut frames(vm).planned;
            if let Some(i) = all.iter().position(|p| p.id == plan) {
                let p = all.remove(i);
                if !may_send(page(vm), from, Some(p.into)) {
                    return Ok(());
                }
                go_by(vm, p.into, p.to, Some(from), Some(p.from));
            }
            Ok(())
        };
        in_realm_of(vm, from, |vm| crate::task::queue(vm, run, job));
        return Ok(());
    }
    // One that knows nothing of this page is a page like any other for a
    // program that shows them.
    let apart = to.alone && page(vm).options.shows_windows;
    if matches!(goal, Goal::Other) && to.download.is_none() && page(vm).options.popups && !apart {
        let r = own.map_or(MAIN, |n| ensure(vm, n).unwrap_or(MAIN));
        let alone = to.alone;
        let p = page(vm);
        let policy = match to.policy {
            "" => crate::fetch::policy::of_doc(p, p.dom.node(from).doc),
            own => own,
        };
        let is_silent = !to.referrer || policy == "no-referrer";
        let alone = alone || contact::is_alone(page(vm), r);
        let n = popup::open(
            vm,
            (r, r),
            Some(to),
            &target,
            &popup::Features::read(""),
            alone,
        );
        // An empty window has no request that would say it, and the page that
        // did not want to be named may be gone by the time somebody asks.
        let f = n.and_then(|n| frames(vm).of.get_mut(&n));
        if let Some(f) = f.filter(|_| is_silent) {
            f.referrer = Some(String::new());
        }
        return Ok(());
    }
    let Some(own) = own else {
        // Scripts that ask where the page goes hear of a form only after what
        // sent it. Without any, the reader need not wait for that.
        if is_form && crate::navigation::is_used_in(page(vm), MAIN) {
            frames(vm).sends = Some((from, to));
            let run = |vm: &mut Vm, _: Value| match frames(vm).sends.take() {
                Some((form, to)) => crate::location::follow(vm, to, Some(form)),
                None => Ok(()),
            };
            vm.in_realm(MAIN, |vm| crate::task::queue(vm, run, Value::UNDEFINED));
            return Ok(());
        }
        return crate::location::follow(vm, to, Some(from));
    };
    let p = page(vm);
    let realm = frame(p, own).and_then(|f| f.realm).unwrap_or(p.realm);
    let allowed = match goal {
        Goal::Other => may_open(p, realm),
        _ => may_send(p, realm, None),
    };
    if !allowed {
        return Ok(());
    }
    if matches!(goal, Goal::Page) {
        to.target.clear();
    }
    vm.in_realm(MAIN, |vm| crate::location::follow(vm, to, Some(from)))
}
/// Whether the running window is about to go somewhere else. Its page is not
/// told that it has loaded before that.
pub fn has_plan(p: &Page) -> bool {
    let (Some(n), Some(f)) = (frame_at(p, p.realm), p.part_ref::<Frames>()) else {
        return false;
    };
    let comes = |c: &Coming| c.frame == n && c.into.is_none();
    f.planned.iter().any(|x| x.into == n) || f.coming.values().any(comes)
}
/// Whether a link only leads to another place on its own page.
fn leads_nowhere(p: &Page, from: NodeId, to: &str) -> bool {
    let Some((plain, _)) = to.split_once('#') else {
        return false;
    };
    let own = page_url_of(p, p.dom.node(from).doc);
    own.is_some_and(|own| own.split('#').next() == Some(plain))
}
/// A script says where a frame is to go, which is right whatever a form had in
/// mind.
pub fn sent(vm: &mut Vm, n: NodeId, mut to: Navigation, from: RealmId) {
    if !may_send(page(vm), from, Some(n)) {
        return;
    }
    to.by_reader = vm.in_realm(from, |vm| crate::ui::activation(page(vm)).1);
    frames(vm).planned.retain(|p| p.into != n);
    go(vm, n, to, Some(from));
}
/// Goes back to a page that the frame has shown before. If that is the document
/// with this number, and it was kept, it need not be read again.
pub fn show_again(vm: &mut Vm, n: NodeId, url: &str, stand: Option<Stand>, number: Option<u32>) {
    if number.is_some_and(|number| kept::begins(vm, n, number)) {
        return;
    }
    if url.starts_with("about:srcdoc") {
        let _ = load(vm, n, false);
        if let Some(f) = frames(vm).of.get_mut(&n) {
            f.replaces = true;
        }
        return;
    }
    replace_page(vm, n, url, stand, None);
}
fn replace_page(vm: &mut Vm, n: NodeId, url: &str, stand: Option<Stand>, from: Option<RealmId>) {
    let to = Navigation {
        replace: true,
        ..Navigation::get(url)
    };
    go_as(vm, n, to, from, stand, None);
}
/// Loads the page of a frame once more.
pub fn reload(vm: &mut Vm, n: NodeId) -> Res<()> {
    reload_from(vm, n, None)
}
pub(crate) fn reload_from(vm: &mut Vm, n: NodeId, from: Option<RealmId>) -> Res<()> {
    let p = page(vm);
    let url = frame(p, n).and_then(|f| page_url_of(p, f.doc));
    match url {
        Some(u) if !u.starts_with("about:") => {
            if let Some(f) = frames(vm).of.get_mut(&n) {
                f.again = true;
            }
            replace_page(vm, n, &u, None, from);
            if let Some(f) = frames(vm).of.get_mut(&n) {
                f.again = false;
            }
            Ok(())
        }
        Some(u) if u.starts_with("about:blank") && frame(page(vm), n).is_some_and(|f| !f.first) => {
            let stand = stands(page(vm), n);
            show_again(vm, n, &u, stand, None);
            Ok(())
        }
        _ => load(vm, n, false),
    }
}

// ---- Windows ----

/// The realm of a frame's window, which is made when it is first needed.
pub fn ensure(vm: &mut Vm, n: NodeId) -> Option<RealmId> {
    let f = frame(page(vm), n).filter(|f| !f.hollow)?;
    if let Some(r) = f.realm {
        return Some(r);
    }
    let r = window_for(vm, n)?;
    vm.in_realm(r, is_read);
    Some(r)
}
fn window_for(vm: &mut Vm, n: NodeId) -> Option<RealmId> {
    let f = frame(page(vm), n)?;
    let (doc, origin, scripting, front) = (f.doc, f.origin.clone(), f.scripting, f.front);
    let r = crate::windows::make(vm, doc, origin, scripting);
    let global = vm.global_of(r);
    let front = match front {
        Some(o) => {
            vm.set_stand_in_target(o, global);
            o
        }
        // It outlives the pages that the frame shows, and must not keep the
        // realm of the first one.
        None => vm.in_realm(MAIN, |vm| {
            let o = vm.new_stand_in(global, crate::across::ahead);
            vm.root(o.into());
            o
        }),
    };
    vm.in_realm(r, |vm| vm.set_global_this(front.into()));
    let f = frames(vm).of.get_mut(&n)?;
    (f.realm, f.front) = (Some(r), Some(front));
    Some(r)
}
/// What scripts get as the window of a frame.
pub fn window_of(vm: &mut Vm, n: NodeId) -> Option<Value> {
    ensure(vm, n)?;
    let front = frame(page(vm), n)?.front?;
    Some(vm.root(front.into()))
}
/// `window[0]` in the window of a realm.
pub fn window_at(vm: &mut Vm, r: RealmId, i: u32) -> Option<Value> {
    let p = page(vm);
    if !is_live(p, r) {
        return None;
    }
    let n = in_order(p, p.doc_of(r)?).get(i as usize).copied()?;
    window_of(vm, n)
}
/// The window a name leads to, when it is the name of a frame.
pub fn window_named(vm: &mut Vm, n: NodeId, name: &Text) -> Option<Value> {
    if page(vm).dom.attr(n, &local_name!("name")) != Some(name) {
        return None;
    }
    window_of(vm, n)
}
/// The frame of a document of this window that goes by a name.
pub fn child_named(vm: &mut Vm, r: RealmId, name: &Text) -> Option<Value> {
    let p = page(vm);
    if name.is_empty() || !is_live(p, r) {
        return None;
    }
    let doc = p.doc_of(r)?;
    // Scripts ask a window for every name that is nowhere else, so nothing is
    // put in order for one that no frame has.
    let f = p.part_ref::<Frames>()?;
    f.of.keys().find(|&&n| name_of(p, n) == *name)?;
    let all = in_order(p, doc);
    let n = all.into_iter().find(|&n| name_of(p, n) == *name)?;
    // What a page of another site calls itself is not to stand in the way of
    // what this one has under that name.
    let given = p.dom.attr(n, &local_name!("name")) == Some(name);
    if !given && p.origin_of(r) != origin_of_frame(p, n) {
        return None;
    }
    window_of(vm, n)
}
/// Makes sure that a document in a frame has a window before a script gets
/// hold of a part of it.
pub fn looked_into(vm: &mut Vm, doc: NodeId) {
    if let Some(n) = frame_of(page(vm), doc) {
        ensure(vm, n);
    }
}

// ---- What the elements have for it ----

/// The document in a frame, for whoever may see it.
fn content(vm: &mut Vm, n: NodeId) -> Option<NodeId> {
    let p = page(vm);
    let f = frame(p, n).filter(|f| !f.hollow)?;
    let doc = p.origin.may_look(&f.origin).then_some(f.doc)?;
    ensure(vm, n)?;
    Some(doc)
}
static FRAME_ATTRS: &[Attr] = &[
    ro("contentDocument", |vm, c| {
        let n = conv::this_element(vm, c)?;
        let doc = content(vm, n);
        Ok(crate::page::wrap_or_null(vm, doc))
    }),
    ro("contentWindow", |vm, c| {
        let n = conv::this_element(vm, c)?;
        Ok(window_of(vm, n).unwrap_or(Value::NULL))
    }),
];
static FRAME_METHODS: &[Method] = &[op("getSVGDocument", 0, |vm, c| {
    let n = conv::this_element(vm, c)?;
    let doc = content(vm, n);
    let p = page(vm);
    let doc = doc.filter(|&d| {
        p.dom
            .document(d)
            .is_some_and(|d| d.content_type == "image/svg+xml")
    });
    Ok(crate::page::wrap_or_null(vm, doc))
})];
pub fn install(vm: &mut Vm) {
    use crate::html::{EMBED, FRAME, IFRAME, OBJECT};
    let kinds: [&'static Interface; 3] = [&IFRAME, &OBJECT, &FRAME];
    for i in kinds {
        let proto = crate::idl::install(vm, i);
        crate::idl::more_members(vm, proto, FRAME_ATTRS, &[]);
    }
    for i in [&IFRAME, &OBJECT, &EMBED] {
        let proto = crate::idl::install(vm, i);
        crate::idl::more_members(vm, proto, &[], FRAME_METHODS);
    }
}

#[test]
fn a_queued_address_requires_both_original_documents_and_permission() {
    let (mut live, _) = crate::frame_tests::shown_with(
        crate::Options {
            frames: crate::live::Frames::SameOrigin,
            ..Default::default()
        },
        "<iframe src=/child></iframe>",
        "<p>Child</p>",
    );
    let vm = &mut live.vm;
    let (&n, f) = frames(vm).of.iter().next().unwrap();
    let (turn, child) = (f.turn, f.doc);
    let parent = page(vm).main_doc();
    assert!(address_current(page(vm), n, turn, MAIN, parent, child));
    assert!(!address_current(page(vm), n, turn, MAIN, parent, parent));
    assert!(!address_current(page(vm), n, turn, MAIN, child, child));
    assert!(!address_current(page(vm), n, turn + 1, MAIN, parent, child));
    frames(vm).of.get_mut(&n).unwrap().scripting = false;
    assert!(!address_current(page(vm), n, turn, MAIN, parent, child));
    let f = frames(vm).of.get_mut(&n).unwrap();
    f.scripting = true;
    f.origin = Origin::known("https://other.example".into());
    assert!(!address_current(page(vm), n, turn, MAIN, parent, child));
}

#[test]
fn a_queued_address_needs_a_live_source_window() {
    let (mut live, _) = crate::frame_tests::shown_with(
        crate::Options {
            frames: crate::live::Frames::SameOrigin,
            ..Default::default()
        },
        "<iframe src=/first></iframe><iframe src=/second></iframe>",
        "<p>Child</p>",
    );
    let vm = &mut live.vm;
    let mut children = frames(vm).of.iter();
    let (&from, source) = children.next().unwrap();
    let (&to, target) = children.next().unwrap();
    let (by, doc, turn, dest) = (source.realm.unwrap(), source.doc, target.turn, target.doc);
    assert!(address_current(page(vm), to, turn, by, doc, dest));
    remove(vm, from);
    assert!(!is_live(page(vm), by));
    assert!(!address_current(page(vm), to, turn, by, doc, dest));
}
