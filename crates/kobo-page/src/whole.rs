//! An element that fills the whole screen, with nothing of the page beside it.
//!
//! Here it fills the view that the page has. Whether the program around the
//! page gives it more room than that, or none of this at all, is up to that
//! program: see [`Shell::may_fill`] and [`Shell::fill`].
//!
//! [`Shell::may_fill`]: crate::shell::Shell::may_fill
//! [`Shell::fill`]: crate::shell::Shell::fill

use crate::conv;
use crate::event::{fire, How, Target};
use crate::frame;
use crate::handler::on;
use crate::idl::{members, op, promised, ro, rw, Method};
use crate::page::{page, wrap, wrap_or_null, Page, Part};
use crate::windows::in_realm_of;
use kobo_dom::{local_name, ns, NodeId};
use kobo_js::{Call, Res, Value, Vm};
use std::any::Any;

struct One {
    n: NodeId,
    /// The document it was in when it came to.
    doc: NodeId,
    /// A frame does because of something in it, unless this is set.
    by_itself: bool,
}
#[derive(Default)]
struct Whole {
    /// Those that fill the screen, in the order in which they came to.
    all: Vec<One>,
    /// What a document has to hear of when the page is next drawn.
    news: Vec<(NodeId, &'static str, NodeId)>,
    /// Documents that lost what filled the screen. The rest of what did so in
    /// them ends when they hear of it.
    ends: Vec<NodeId>,
}
impl Part for Whole {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn nodes(&self) -> Vec<NodeId> {
        let news = self.news.iter().flat_map(|n| [n.0, n.2]);
        let all = news.chain(self.all.iter().flat_map(|a| [a.n, a.doc]));
        all.chain(self.ends.iter().copied()).collect()
    }
}
fn all(p: &Page) -> &[One] {
    p.part_ref::<Whole>().map_or(&[], |w| &w.all)
}
fn whole(vm: &mut Vm) -> &mut Whole {
    let p = page(vm);
    // Style sheets have rules for such elements.
    p.states += 1;
    p.dom.version += 1;
    p.part()
}
/// Whether anything of the page does.
pub fn is_on(p: &Page) -> bool {
    !all(p).is_empty()
}
/// Whether an element fills the screen.
pub fn is_whole(p: &Page, n: NodeId) -> bool {
    all(p).iter().any(|a| a.n == n)
}
/// All of them in all documents, from the lowest to the one on top.
pub fn elements(p: &Page) -> impl Iterator<Item = NodeId> + '_ {
    all(p).iter().map(|a| a.n)
}
/// What `:fullscreen` is for: such an element, and one that has it in a tree
/// of its own.
pub fn is_shown_whole(p: &Page, n: NodeId) -> bool {
    if all(p).is_empty() {
        return false;
    }
    let holds = |top: NodeId| hosts(p, top).contains(&n);
    is_whole(p, n) || top_in(p, p.dom.node(n).doc).is_some_and(holds)
}
/// The hosts of the trees that a node is in.
pub(crate) fn hosts(p: &Page, n: NodeId) -> Vec<NodeId> {
    let mut out = Vec::new();
    let mut at = n;
    while let Some(s) = p.dom.shadow(p.dom.root(at)) {
        at = s.host;
        out.push(at);
    }
    out
}
fn top_in(p: &Page, doc: NodeId) -> Option<NodeId> {
    all(p).iter().rfind(|a| a.doc == doc).map(|a| a.n)
}

/// Whether a document may have an element fill the screen at all.
fn is_enabled(vm: &mut Vm, doc: NodeId) -> bool {
    let p = page(vm);
    crate::legacy::is_seen(p, doc)
        && crate::allow::has(p, doc, "fullscreen")
        && crate::shell::shell(vm).may_fill()
}
/// Whether an element can do so just now, whoever asks for it.
fn is_ready(vm: &mut Vm, n: NodeId) -> bool {
    let p = page(vm);
    let node = p.dom.node(n);
    let (is_there, doc) = (node.connected, node.doc);
    let is_open = crate::popover::is_open(p, n);
    is_there && !is_open && is_enabled(vm, doc)
}
fn is_of_a_kind(p: &Page, n: NodeId) -> bool {
    let Some(e) = p.dom.element(n) else {
        return false;
    };
    match &e.name.ns {
        ns if *ns == ns!(html) => e.name.local != local_name!("dialog"),
        ns if *ns == ns!(svg) => e.name.local == local_name!("svg"),
        ns if *ns == ns!(mathml) => e.name.local == local_name!("math"),
        _ => false,
    }
}
fn ask(vm: &mut Vm, c: &Call) -> Res<Value> {
    promised(vm, |vm| {
        let n = conv::this_element(vm, c)?;
        let options = c.arg(vm, 0);
        if !options.is_nullish() && !options.is_object() {
            return Err(vm.type_error("The options are not an object."));
        }
        if let Some(v) = conv::member(vm, options, "navigationUI")? {
            let v = vm.to_text(v)?;
            if !matches!(&*v, "auto" | "show" | "hide") {
                return Err(vm.type_error("That is not a value of navigationUI."));
            }
        }
        let doc = page(vm).dom.node(n).doc;
        if !crate::legacy::is_seen(page(vm), doc) {
            return Err(vm.type_error("The document is not being looked at."));
        }
        let ready = crate::allow::may(vm, doc, "fullscreen")
            && is_of_a_kind(page(vm), n)
            && is_ready(vm, n)
            && in_realm_of(vm, n, |vm| crate::ui::activation(page(vm)).1);
        if ready {
            in_realm_of(vm, n, |vm| crate::ui::consume_activation(page(vm)));
        }
        let promise = vm.new_promise();
        vm.root(promise.into());
        let (thing, from) = (wrap(vm, n), wrap(vm, doc));
        let job = vm.new_array(vec![promise.into(), thing, from, Value::bool(ready)]);
        // The frame it is in may be gone by then, and still gets an answer.
        crate::task::queue_in(vm, crate::windows::MAIN, fill, job.into());
        Ok(promise.into())
    })
}
fn fill(vm: &mut Vm, job: Value) -> Res<()> {
    let job = vm.list_from(job)?;
    let (Some(promise), Some(n), Some(doc)) = (
        job[0].as_object(),
        conv::as_node(vm, job[1]),
        conv::as_node(vm, job[2]),
    ) else {
        return Ok(());
    };
    let stays = page(vm).dom.node(n).doc == doc;
    if job[3] != Value::TRUE || !stays || !is_ready(vm, n) {
        news(vm, doc, "fullscreenerror", n);
        let r = vm.realm_of(promise);
        vm.in_realm(r, |vm| {
            let e = vm.type_error("The element cannot fill the screen now.");
            vm.reject_promise(promise, e.value());
        });
        return Ok(());
    }
    // The frames around it fill the screen first.
    let mut chain = vec![n];
    let mut at = doc;
    while let Some(f) = frame::around(page(vm), at) {
        chain.push(f);
        at = page(vm).dom.node(f).doc;
    }
    if all(page(vm)).is_empty() {
        crate::shell::shell(vm).fill(true);
    }
    for e in chain.into_iter().rev() {
        let doc = page(vm).dom.node(e).doc;
        if top_in(page(vm), doc) == Some(e) {
            continue;
        }
        let by_itself = e == n && frame::is_frame(&page(vm).dom, e);
        crate::popover::make_room(vm, e)?;
        let w = whole(vm);
        w.all.retain(|a| a.n != e);
        w.all.push(One {
            n: e,
            doc,
            by_itself,
        });
        crate::popover::raise(page(vm), e);
        news(vm, doc, "fullscreenchange", e);
    }
    vm.resolve_promise(promise, Value::UNDEFINED);
    Ok(())
}
fn news(vm: &mut Vm, doc: NodeId, kind: &'static str, n: NodeId) {
    whole(vm).news.push((doc, kind, n));
    page(vm).tasks.draw();
}
/// Tells the documents, before the callbacks of a frame.
pub fn tell(vm: &mut Vm) -> Res<()> {
    let p = page(vm);
    if p.part_ref::<Whole>().is_none_or(|w| w.news.is_empty()) {
        return Ok(());
    }
    let how = How {
        bubbles: true,
        cancelable: false,
        composed: true,
    };
    let ends = std::mem::take(&mut whole(vm).ends);
    for (doc, kind, n) in std::mem::take(&mut whole(vm).news) {
        if ends.contains(&doc) {
            clear(vm, doc);
        }
        let p = page(vm);
        if !crate::legacy::is_seen(p, doc) {
            continue;
        }
        let node = p.dom.node(n);
        let to = if node.connected && node.doc == doc {
            n
        } else {
            doc
        };
        fire(vm, Target::Node(to), kind, how)?;
    }
    Ok(())
}

// ---- Its end ----

/// The document itself and those around it that show nothing else but it: they
/// all have an end with it.
fn ends_with(p: &Page, doc: NodeId) -> Vec<NodeId> {
    let mut out = vec![doc];
    let mut at = doc;
    loop {
        let own = all(p).iter().filter(|a| a.doc == at).count();
        let Some(f) = frame::around(p, at).filter(|_| own == 1) else {
            return out;
        };
        if all(p).iter().any(|a| a.n == f && a.by_itself) {
            return out;
        }
        at = p.dom.node(f).doc;
        out.push(at);
    }
}
fn is_within(p: &Page, mut doc: NodeId, outer: NodeId) -> bool {
    while let Some(f) = frame::around(p, doc) {
        doc = p.dom.node(f).doc;
        if doc == outer {
            return true;
        }
    }
    false
}
/// Goes back to what a document showed before: the page, or something else that
/// filled the screen.
fn go_back(vm: &mut Vm, doc: NodeId) {
    let p = page(vm);
    if top_in(p, doc).is_none() {
        return;
    }
    let docs = ends_with(p, doc);
    let mut gone: Vec<NodeId> = docs.iter().filter_map(|&d| top_in(p, d)).collect();
    // What is in frames below goes with them. The outermost page hears first.
    let below = all(p).iter().filter(|a| is_within(p, a.doc, doc));
    let below: Vec<NodeId> = below.map(|a| a.n).collect();
    let mut told: Vec<(NodeId, NodeId)> = Vec::new();
    let going = |a: &&One| gone.contains(&a.n) || below.contains(&a.n);
    let mut going: Vec<&One> = all(p).iter().filter(going).collect();
    going.sort_by_key(|a| frame::docs_around(p, a.doc).len());
    for One { n, doc: d, .. } in going {
        let (n, d) = (*n, *d);
        let top = top_in(p, d).unwrap_or(n);
        if !told.contains(&(d, top)) {
            told.push((d, top));
        }
    }
    gone.extend(below);
    whole(vm).all.retain(|a| !gone.contains(&a.n));
    for (d, n) in told {
        news(vm, d, "fullscreenchange", n);
    }
    ended(vm);
}
fn ended(vm: &mut Vm) {
    if all(page(vm)).is_empty() {
        crate::shell::shell(vm).fill(false);
    }
}
fn leave(vm: &mut Vm, c: &Call) -> Res<Value> {
    promised(vm, |vm| {
        let doc = conv::this_document(vm, c)?;
        let p = page(vm);
        if !crate::legacy::is_seen(p, doc) || top_in(p, doc).is_none() {
            return Err(vm.type_error("Nothing of the document fills the screen."));
        }
        let promise = vm.new_promise();
        vm.root(promise.into());
        let from = wrap(vm, doc);
        let job = vm.new_array(vec![promise.into(), from]);
        let end = |vm: &mut Vm, job: Value| {
            let job = vm.list_from(job)?;
            if let Some(doc) = conv::as_node(vm, job[1]) {
                go_back(vm, doc);
            }
            if let Some(promise) = job[0].as_object() {
                vm.resolve_promise(promise, Value::UNDEFINED);
            }
            Ok(())
        };
        crate::task::queue(vm, end, job.into());
        Ok(promise.into())
    })
}
/// The person has had enough of it, whatever the page thinks. False when
/// nothing fills the screen.
pub fn leave_all(vm: &mut Vm) -> bool {
    let p = page(vm);
    if all(p).is_empty() {
        return false;
    }
    let mut told: Vec<(NodeId, NodeId)> = Vec::new();
    for &One { n, doc, .. } in all(p) {
        told.retain(|t| t.0 != doc);
        told.push((doc, n));
    }
    whole(vm).all.clear();
    for (doc, n) in told {
        news(vm, doc, "fullscreenchange", n);
    }
    ended(vm);
    true
}
/// Nothing in a document fills the screen any more.
fn clear(vm: &mut Vm, doc: NodeId) {
    while top_in(page(vm), doc).is_some() {
        go_back(vm, doc);
    }
}
/// Part of the page was taken out, if only to be put in somewhere else.
pub fn removed(vm: &mut Vm, top: NodeId) {
    let p = page(vm);
    let gone: Vec<NodeId> = elements(p).filter(|&n| p.dom.holds(top, n)).collect();
    if gone.is_empty() {
        return;
    }
    for n in gone {
        let p = page(vm);
        let Some(doc) = all(p).iter().find(|a| a.n == n).map(|a| a.doc) else {
            continue;
        };
        let was_top = top_in(p, doc) == Some(n);
        whole(vm).all.retain(|a| a.n != n);
        if !was_top {
            continue;
        }
        whole(vm).ends.push(doc);
        news(vm, doc, "fullscreenchange", n);
    }
    ended(vm);
}
/// The page in a frame makes room for another one.
pub fn page_left(vm: &mut Vm, doc: NodeId) {
    if top_in(page(vm), doc).is_some() {
        leave_all(vm);
    }
}

// ---- What scripts see ----

/// The element on top as a document or shadow tree sees it: what is deeper in
/// is its host to whoever looks from outside.
fn seen_from(p: &Page, root: NodeId) -> Option<NodeId> {
    let top = top_in(p, p.dom.node(root).doc)?;
    std::iter::once(top)
        .chain(hosts(p, top))
        .find(|&n| p.dom.root(n) == root)
}
pub fn of_root(vm: &mut Vm, c: &Call) -> Res<Value> {
    let Some(root) = conv::as_node(vm, c.this) else {
        return crate::idl::illegal_this(vm);
    };
    let n = seen_from(page(vm), root);
    Ok(wrap_or_null(vm, n))
}
fn enabled(vm: &mut Vm, c: &Call) -> Res<Value> {
    let doc = conv::this_document(vm, c)?;
    Ok(Value::bool(is_enabled(vm, doc)))
}
fn element(vm: &mut Vm, c: &Call) -> Res<Value> {
    conv::this_document(vm, c)?;
    of_root(vm, c)
}
fn is_any(vm: &mut Vm, c: &Call) -> Res<Value> {
    let doc = conv::this_document(vm, c)?;
    Ok(Value::bool(top_in(page(vm), doc).is_some()))
}
/// Writing to these does nothing, which strict scripts are to hear nothing of.
fn left_alone(vm: &mut Vm, c: &Call) -> Res<Value> {
    match c.this.as_object().is_some() && conv::as_node(vm, c.this).is_some() {
        true => Ok(Value::UNDEFINED),
        false => crate::idl::illegal_this(vm),
    }
}

pub fn install(vm: &mut Vm) {
    const ASK: [Method; 2] = [
        op("requestFullscreen", 0, ask),
        op("webkitRequestFullscreen", 0, ask),
    ];
    const LEAVE: [Method; 2] = [
        op("exitFullscreen", 0, leave),
        op("webkitExitFullscreen", 0, leave),
    ];
    let own = [on("onfullscreenchange"), on("onfullscreenerror")];
    let proto = crate::idl::install(vm, &crate::element::ELEMENT);
    members(vm, proto, &own, &ASK);
    let proto = crate::idl::install(vm, &crate::document::DOCUMENT);
    members(vm, proto, &own, &LEAVE);
    let old = [
        ro("webkitFullscreenEnabled", enabled),
        ro("webkitIsFullScreen", is_any),
        ro("webkitFullscreenElement", element),
    ];
    let new = [
        rw("fullscreenEnabled", enabled, left_alone),
        rw("fullscreen", is_any, left_alone),
        rw("fullscreenElement", element, left_alone),
    ];
    members(vm, proto, &new, &[]);
    members(vm, proto, &old, &[]);
    let proto = crate::idl::install(vm, &crate::document::SHADOW_ROOT);
    let one = rw("fullscreenElement", of_root, left_alone);
    members(vm, proto, &[one], &[]);
}
