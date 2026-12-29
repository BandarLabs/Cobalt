//! `document.startViewTransition`: a change of the page that is to be seen as
//! one picture passing into the next.
//!
//! Nothing passes on paper, and the page is shown as it is in the end at once.
//! But a page waits for the promises of this, moves the pictures by scripts and
//! styles, and counts on nothing else happening between the two views. So all
//! of the steps are taken: what is seen is kept in a frame, the page changes
//! while no other frame comes, and then the pictures of both views are there
//! until nothing moves any more. What they are is in [`crate::css::views`].

use crate::conv;
use crate::css::views;
use crate::error::exception;
use crate::idl::{illegal_this, members, new_object, op, ro, Interface, INTERFACE};
use crate::page::{page, Page, Part};
use crate::streams::{
    as_promise, call_for_promise, illegal_promise, is_pending, mark_handled, react,
};
use crate::task;
use kobo_dom::NodeId;
use kobo_js::data::HostData;
use kobo_js::{Call, Marker, Obj, PromiseState, RealmId, Res, Value, Vm};
use std::any::Any;

mod across;
mod types;

pub use across::{reveal, swap};

/// A page that has not changed itself after so many milliseconds goes on
/// without pictures, as nothing else is drawn until then.
const LONGEST: f64 = 4000.0;
/// So often is looked whether something still moves that has no end of its own.
const EVERY: f64 = 100.0;

#[derive(Clone, Copy, PartialEq)]
enum Phase {
    /// The next frame keeps what is seen.
    Waits,
    /// The page is about to change, and nothing is drawn.
    Changes,
    /// The new view is there, and the pictures move.
    Moves,
    /// It is over, or was left out.
    Done,
}
struct Passing {
    /// For the change, for the picture and for the end of it all.
    promises: [Obj; 3],
    types: Obj,
    update: Value,
    phase: Phase,
    /// The function that changes the page has been called.
    is_called: bool,
    /// How large the page was seen when it began.
    size: [f64; 2],
    /// What ends the change that takes too long, or looks at it again.
    timer: Option<u32>,
}
impl HostData for Passing {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        self.promises.iter().for_each(|&o| m.object(o));
        m.object(self.types);
        m.value(self.update);
    }
}
static VIEW_TRANSITION: Interface = Interface {
    name: "ViewTransition",
    attrs: &[
        ro("updateCallbackDone", promise).with(0),
        ro("ready", promise).with(1),
        ro("finished", promise).with(2),
        ro("types", |vm, c| match vm.host_data::<Passing>(c.this) {
            Some(p) => Ok(p.types.into()),
            None => illegal_this(vm),
        }),
    ],
    methods: &[op("skipTransition", 0, |vm, c| {
        let Some(t) = c.this.as_object().filter(|_| is_one(vm, c.this)) else {
            return illegal_this(vm);
        };
        leave_out(vm, t, "AbortError", "The view transition was skipped.");
        Ok(Value::UNDEFINED)
    })],
    ..INTERFACE
};
fn is_one(vm: &Vm, v: Value) -> bool {
    vm.host_data::<Passing>(v).is_some()
}
fn promise(vm: &mut Vm, c: &Call) -> Res<Value> {
    match vm.host_data::<Passing>(c.this) {
        Some(p) => Ok(p.promises[c.data as usize].into()),
        None => illegal_promise(vm),
    }
}

/// One that is not over, with the window and the document it is of.
#[derive(Clone, Copy)]
struct Going {
    realm: RealmId,
    doc: NodeId,
    /// Whose parts the pictures are.
    root: Option<NodeId>,
    of: Obj,
}
#[derive(Default)]
struct All {
    /// At most one for each document.
    going: Vec<Going>,
    /// Those whose change is still to be made, whatever has become of them. A
    /// page counts on every one of its changes and on their order.
    owed: Vec<(RealmId, Obj)>,
    /// The documents that have been drawn, of those that are there.
    drawn: Vec<NodeId>,
    /// What was seen of pages whose successors have not been drawn yet.
    left: Vec<across::Left>,
}
impl Part for All {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        self.going.iter().for_each(|g| m.object(g.of));
        self.owed.iter().for_each(|o| m.object(o.1));
    }
    fn freed(&mut self, gone: &dyn Fn(NodeId) -> bool) {
        self.going.retain(|g| !gone(g.doc));
        self.drawn.retain(|n| !gone(*n));
        self.left.retain(|l| !gone(l.to));
        for g in &mut self.going {
            g.root = g.root.filter(|n| !gone(*n));
        }
    }
}
fn going(p: &Page) -> &[Going] {
    p.part_ref::<All>().map_or(&[], |a| &a.going)
}
fn phase(vm: &Vm, t: Obj) -> Phase {
    let p = vm.host_data::<Passing>(t.into());
    p.map_or(Phase::Done, |p| p.phase)
}
fn passing(vm: &mut Vm, t: Obj) -> Option<&mut Passing> {
    vm.host_data_mut::<Passing>(t.into())
}
/// Whether the frames of a window wait until its page has changed.
pub fn holds(vm: &mut Vm) -> bool {
    let p = page(vm);
    let realm = p.realm;
    let own = going(p).iter().find(|g| g.realm == realm).map(|g| g.of);
    own.is_some_and(|t| phase(vm, t) == Phase::Changes)
}
/// The same for the page itself.
pub fn holds_page(vm: &mut Vm) -> bool {
    let p = page(vm);
    let doc = p.main_doc();
    let own = going(p).iter().find(|g| g.doc == doc).map(|g| g.of);
    own.is_some_and(|t| phase(vm, t) == Phase::Changes)
}

fn start(vm: &mut Vm, c: &Call) -> Res<Value> {
    let doc = conv::this_document(vm, c)?;
    let given = c.arg(vm, 0);
    let mut words = Vec::new();
    let update = if vm.is_callable(given) || given.is_nullish() {
        given
    } else {
        if let Some(list) = conv::member(vm, given, "types")? {
            if !list.is_nullish() {
                words = conv::sequence(vm, list)?;
            }
        }
        conv::member(vm, given, "update")?.unwrap_or(Value::NULL)
    };
    if !update.is_nullish() {
        conv::callback(vm, update)?;
    }
    vm.root(update);
    words.iter().for_each(|w| _ = vm.root(*w));
    let types = types::make(vm, &words)?;
    let t = make(vm, doc, types, update);
    // It may be the document of another window than that of the script.
    match crate::frame::showing(page(vm), doc) {
        Some(r) => vm.in_realm(r, |vm| begin(vm, doc, t)),
        None => leave_out(vm, t, "InvalidStateError", "The document is not shown."),
    }
    Ok(t.into())
}
fn begin(vm: &mut Vm, doc: NodeId, t: Obj) {
    if crate::ui::is_unseen(page(vm), doc) {
        return leave_out(vm, t, "InvalidStateError", "The document is hidden.");
    }
    let old = going(page(vm)).iter().find(|g| g.doc == doc).map(|g| g.of);
    if let Some(old) = old {
        leave_out(vm, old, "AbortError", "Another view transition has begun.");
    }
    let p = page(vm);
    let own = Going {
        realm: p.realm,
        doc,
        root: p.dom.document_element(doc),
        of: t,
    };
    p.part::<All>().going.push(own);
    p.tasks.draw();
}
fn make(vm: &mut Vm, doc: NodeId, types: Obj, update: Value) -> Obj {
    let promises = std::array::from_fn(|i| {
        let p = vm.new_promise();
        vm.root(p.into());
        // What goes wrong is told once, by the promise for the change itself.
        if i > 0 {
            mark_handled(vm, p);
        }
        p
    });
    let own = Passing {
        promises,
        types,
        update,
        phase: Phase::Waits,
        is_called: false,
        size: views::view_size(page(vm), doc),
        timer: None,
    };
    let t = new_object(vm, &VIEW_TRANSITION, own);
    vm.root(t.into());
    t
}
/// Goes on without pictures. The change of the page is made all the same.
fn leave_out(vm: &mut Vm, t: Obj, name: &str, why: &str) {
    if phase(vm, t) != Phase::Done {
        let why = exception(vm, name, why);
        vm.root(why);
        give_up(vm, t, why);
    }
}
fn give_up(vm: &mut Vm, t: Obj, why: Value) {
    if phase(vm, t) == Phase::Done {
        return;
    }
    if phase(vm, t) == Phase::Waits {
        owe(vm, t);
    }
    end(vm, t);
    let Some(p) = passing(vm, t).map(|p| p.promises) else {
        return;
    };
    if is_pending(vm, p[1]) {
        vm.reject_promise(p[1], why);
    }
    finish(vm, p);
}
/// The end has come once the page has changed, with the picture or without.
fn finish(vm: &mut Vm, [change, _, end]: [Obj; 3]) {
    match vm.promise_state(change.into()) {
        PromiseState::Pending => {}
        PromiseState::Fulfilled(_) => vm.resolve_promise(end, Value::UNDEFINED),
        PromiseState::Rejected(why) => vm.reject_promise(end, why),
    }
}
/// Lets go of the pictures and of everything that waits.
fn end(vm: &mut Vm, t: Obj) {
    let timer = passing(vm, t).and_then(|p| {
        p.phase = Phase::Done;
        p.timer.take()
    });
    if let Some(id) = timer {
        task::cancel(vm, id);
    }
    let all = &mut page(vm).part::<All>().going;
    if let Some(i) = all.iter().position(|g| g.of == t) {
        let g = all.remove(i);
        if let Some(root) = g.root {
            views::clear(vm, root);
        }
        // Whatever waited for a frame may have it now.
        page(vm).tasks.draw();
    }
}
/// Has a page changed in a task of its own.
fn owe(vm: &mut Vm, t: Obj) {
    let p = page(vm);
    let realm = p.realm;
    p.part::<All>().owed.push((realm, t));
    task::queue(vm, |vm, _| pay(vm), Value::UNDEFINED);
}
/// Makes all changes that are still to be made in the running window.
fn pay(vm: &mut Vm) -> Res<()> {
    loop {
        let p = page(vm);
        let realm = p.realm;
        let owed = &mut p.part::<All>().owed;
        let Some(i) = owed.iter().position(|o| o.0 == realm) else {
            return Ok(());
        };
        let t = owed.remove(i).1;
        let mark = vm.mark();
        vm.root(t.into());
        let done = change(vm, t);
        vm.release(mark);
        done?;
    }
}
fn change(vm: &mut Vm, t: Obj) -> Res<()> {
    let Some(p) = passing(vm, t).filter(|p| !p.is_called) else {
        return Ok(());
    };
    p.is_called = true;
    let (update, is_awaited) = (p.update, p.phase == Phase::Changes);
    p.update = Value::UNDEFINED;
    vm.root(update);
    if is_awaited {
        let id = task::after(vm, LONGEST, too_long, t.into());
        if let Some(p) = passing(vm, t) {
            p.timer = Some(id);
        }
    }
    let done = match update.is_nullish() {
        true => as_promise(vm, Ok(Value::UNDEFINED))?,
        false => call_for_promise(vm, update, Value::UNDEFINED, &[])?,
    };
    react(vm, done, Some(changed), Some(failed), t.into());
    Ok(())
}
fn too_long(vm: &mut Vm, t: Value) -> Res<()> {
    if let Some(t) = t.as_object() {
        leave_out(vm, t, "TimeoutError", "The page took too long to change.");
    }
    Ok(())
}
fn changed(vm: &mut Vm, c: &Call) -> Res<Value> {
    let Some(t) = vm.captured(c, 0).as_object() else {
        return Ok(Value::UNDEFINED);
    };
    let Some(p) = passing(vm, t).map(|p| p.promises) else {
        return Ok(Value::UNDEFINED);
    };
    vm.resolve_promise(p[0], Value::UNDEFINED);
    match phase(vm, t) {
        Phase::Done => finish(vm, p),
        // The picture is told of in the same turn, before anybody who has heard
        // of the change can do anything.
        _ => arrive(vm, t),
    }
    Ok(Value::UNDEFINED)
}
fn failed(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (t, why) = (vm.captured(c, 0), c.arg(vm, 0));
    let Some(t) = t.as_object() else {
        return Ok(Value::UNDEFINED);
    };
    let Some(p) = passing(vm, t).map(|p| p.promises) else {
        return Ok(Value::UNDEFINED);
    };
    vm.reject_promise(p[0], why);
    match phase(vm, t) {
        Phase::Done => finish(vm, p),
        _ => give_up(vm, t, why),
    }
    Ok(Value::UNDEFINED)
}

const TWICE: &str = "Two elements have the same view-transition-name.";
const OTHER_SIZE: &str = "The window has another size now.";

fn of(vm: &mut Vm, t: Obj) -> Option<Going> {
    going(page(vm)).iter().find(|g| g.of == t).copied()
}
/// Whether there is still somebody who would see the same page pass, and leaves
/// it out otherwise.
fn is_seen(vm: &mut Vm, t: Obj) -> bool {
    let Some(g) = of(vm, t) else { return false };
    let size = passing(vm, t).map(|p| p.size);
    let why = if crate::ui::is_unseen(page(vm), g.doc) {
        "The document is hidden."
    } else if size != Some(views::view_size(page(vm), g.doc)) {
        OTHER_SIZE
    } else {
        return true;
    };
    leave_out(vm, t, "InvalidStateError", why);
    false
}
/// Keeps what is seen now, and has the page change.
fn leave(vm: &mut Vm, t: Obj) -> Res<()> {
    // The view before is the one after all earlier changes.
    pay(vm)?;
    if phase(vm, t) != Phase::Waits || !is_seen(vm, t) {
        return Ok(());
    }
    let Some(g) = of(vm, t) else { return Ok(()) };
    let root = page(vm).dom.document_element(g.doc);
    let all = &mut page(vm).part::<All>().going;
    all.iter_mut()
        .filter(|g| g.of == t)
        .for_each(|g| g.root = root);
    let Some(old) = views::look(vm, g.doc) else {
        leave_out(vm, t, "InvalidStateError", TWICE);
        return Ok(());
    };
    if let Some(root) = root {
        views::leave(vm, root, old);
    }
    if let Some(p) = passing(vm, t) {
        p.phase = Phase::Changes;
    }
    owe(vm, t);
    Ok(())
}
/// The page has changed.
fn arrive(vm: &mut Vm, t: Obj) {
    let timer = passing(vm, t).and_then(|p| p.timer.take());
    if let Some(id) = timer {
        task::cancel(vm, id);
    }
    if !is_seen(vm, t) {
        return;
    }
    let Some(g) = of(vm, t) else { return };
    let root = page(vm).dom.document_element(g.doc);
    let Some(root) = root.filter(|_| root == g.root) else {
        let why = "The outermost element is another one now.";
        return leave_out(vm, t, "InvalidStateError", why);
    };
    let Some(new) = views::look(vm, g.doc) else {
        return leave_out(vm, t, "InvalidStateError", TWICE);
    };
    let Some(p) = passing(vm, t) else { return };
    p.phase = Phase::Moves;
    let ready = p.promises[1];
    views::arrive(vm, root, new);
    vm.resolve_promise(ready, Value::UNDEFINED);
    page(vm).tasks.draw();
}
/// Looks whether anything still moves, and when to look again.
fn go_on(vm: &mut Vm, t: Obj) {
    if phase(vm, t) != Phase::Moves || !is_seen(vm, t) {
        return;
    }
    let Some(root) = of(vm, t).and_then(|g| g.root) else {
        return;
    };
    views::follow(vm, root);
    let old = passing(vm, t).and_then(|p| p.timer.take());
    if let Some(id) = old {
        task::cancel(vm, id);
    }
    let Some(left) = views::lasts(vm, root) else {
        let promises = passing(vm, t).map(|p| p.promises);
        end(vm, t);
        if let Some(p) = promises {
            finish(vm, p);
        }
        return;
    };
    let ms = if left > 0.0 { left.min(EVERY) } else { EVERY };
    let id = task::after(vm, ms.max(1.0), again, t.into());
    if let Some(p) = passing(vm, t) {
        p.timer = Some(id);
    }
}
fn again(vm: &mut Vm, t: Value) -> Res<()> {
    if let Some(t) = t.as_object() {
        if let Some(p) = passing(vm, t) {
            p.timer = None;
        }
        go_on(vm, t);
    }
    Ok(())
}
/// Has every one take its next step, once the page has had its say in a frame.
pub fn in_frame(vm: &mut Vm) -> Res<()> {
    each(vm, |vm, t| match phase(vm, t) {
        Phase::Waits => leave(vm, t),
        Phase::Changes => {
            is_seen(vm, t);
            Ok(())
        }
        Phase::Moves => {
            go_on(vm, t);
            Ok(())
        }
        Phase::Done => Ok(()),
    })
}
/// The page is covered by something else now, and nobody sees it pass.
pub fn covered(vm: &mut Vm) -> Res<()> {
    each(vm, |vm, t| {
        is_seen(vm, t);
        Ok(())
    })
}
fn each(vm: &mut Vm, what: fn(&mut Vm, Obj) -> Res<()>) -> Res<()> {
    for g in going(page(vm)).to_vec() {
        if !crate::frame::is_live(page(vm), g.realm) {
            page(vm).part::<All>().going.retain(|x| x.of != g.of);
            continue;
        }
        let mark = vm.mark();
        vm.root(g.of.into());
        let done = vm.in_realm(g.realm, |vm| what(vm, g.of));
        vm.release(mark);
        done?;
    }
    Ok(())
}

pub fn install(vm: &mut Vm) {
    crate::idl::install(vm, &VIEW_TRANSITION);
    crate::idl::install(vm, &types::TYPE_SET);
    let doc = crate::idl::install(vm, &crate::document::DOCUMENT);
    let now = ro("activeViewTransition", |vm, c| {
        let doc = conv::this_document(vm, c)?;
        let own = going(page(vm)).iter().find(|g| g.doc == doc);
        Ok(own.map_or(Value::NULL, |g| g.of.into()))
    });
    members(vm, doc, &[now], &[op("startViewTransition", 0, start)]);
}
