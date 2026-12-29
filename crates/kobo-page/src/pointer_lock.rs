//! An element that has the mouse to itself: all that the mouse does goes to it,
//! and the page hears how far the mouse went instead of where it is.
//!
//! A program has to allow that, as nobody can point at anything else until it
//! ends: see [`Shell::may_lock`]. [`leave`] is the way out, which the Escape
//! key takes too.
//!
//! [`Shell::may_lock`]: crate::shell::Shell::may_lock

use crate::conv;
use crate::error::dom_error;
use crate::event::{fire, Target, QUIET};
use crate::handler::on;
use crate::idl::{members, op, promised, ro};
use crate::page::{page, wrap, wrap_or_null, Page, Part};
use crate::windows::in_realm_of;
use kobo_dom::NodeId;
use kobo_js::{Call, Res, Value, Vm};
use std::any::Any;

#[derive(Default)]
struct Lock {
    on: Option<NodeId>,
    /// Where the program says that the mouse is since, which the page does not
    /// see.
    real: Option<(f64, f64)>,
    /// The document that gave the mouse back itself, and may have it again
    /// without being touched.
    gave_back: Option<NodeId>,
}
impl Part for Lock {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn nodes(&self) -> Vec<NodeId> {
        self.on.into_iter().chain(self.gave_back).collect()
    }
}
/// What has the mouse to itself.
pub fn target(p: &Page) -> Option<NodeId> {
    p.part_ref::<Lock>()?.on
}
/// The mouse is at this place now. Gives where it was before, if it has moved
/// since something got it.
pub(crate) fn went_to(vm: &mut Vm, at: (f64, f64)) -> Option<(f64, f64)> {
    page(vm).part::<Lock>().real.replace(at)
}
/// The document of what has it.
fn holder(p: &Page) -> Option<NodeId> {
    target(p).map(|n| p.dom.node(n).doc)
}

/// Why something does not get the mouse.
fn refusal(vm: &mut Vm, n: NodeId, unadjusted: bool) -> Option<(&'static str, &'static str)> {
    let p = page(vm);
    let node = p.dom.node(n);
    let (is_there, doc) = (node.connected, node.doc);
    if !is_there || !crate::legacy::is_seen(p, doc) {
        return Some((
            "WrongDocumentError",
            "The element is in no page that is shown.",
        ));
    }
    if !crate::frame::may_lock(p, doc) {
        return Some((
            "SecurityError",
            "The sandbox of the page does not allow that.",
        ));
    }
    if !crate::shell::shell(vm).may_lock(unadjusted) {
        return Some(("NotSupportedError", "The mouse cannot be had alone here."));
    }
    None
}
fn ask(vm: &mut Vm, c: &Call) -> Res<Value> {
    promised(vm, |vm| {
        let n = conv::this_element(vm, c)?;
        let options = c.arg(vm, 0);
        let unadjusted = conv::member_bool(vm, options, "unadjustedMovement", false)?;
        let p = page(vm);
        let doc = p.dom.node(n).doc;
        // Who has it already may pass it on, and who gave it back of its own
        // accord may take it again.
        let has = holder(p) == Some(doc);
        let had = p.part::<Lock>().gave_back == Some(doc);
        let is_touched = has || had || in_realm_of(vm, n, |vm| crate::ui::activation(page(vm)).1);
        if is_touched && refusal(vm, n, unadjusted).is_none() {
            crate::ui::end_capture_of_mouse(vm);
        }
        let promise = vm.new_promise();
        vm.root(promise.into());
        let (thing, from) = (wrap(vm, n), wrap(vm, doc));
        let job = vm.new_array(vec![
            promise.into(),
            thing,
            from,
            Value::bool(is_touched),
            Value::bool(unadjusted),
        ]);
        crate::task::queue_in(vm, crate::windows::MAIN, take, job.into());
        Ok(promise.into())
    })
}
fn take(vm: &mut Vm, job: Value) -> Res<()> {
    let job = vm.list_from(job)?;
    let [promise, n, doc, is_touched, unadjusted] = job[..] else {
        return Ok(());
    };
    let (Some(promise), Some(n), Some(doc)) = (
        promise.as_object(),
        conv::as_node(vm, n),
        conv::as_node(vm, doc),
    ) else {
        return Ok(());
    };
    let why = match is_touched == Value::TRUE {
        true => refusal(vm, n, unadjusted == Value::TRUE),
        false => Some(("NotAllowedError", "Nobody has touched the page just now.")),
    };
    if let Some((name, message)) = why {
        tell(vm, doc, "pointerlockerror")?;
        let r = vm.realm_of(promise);
        vm.in_realm(r, |vm| {
            let e = dom_error(vm, name, message);
            vm.reject_promise(promise, e.value());
        });
        return Ok(());
    }
    let had = holder(page(vm));
    let lock = page(vm).part::<Lock>();
    lock.gave_back = None;
    if lock.on.replace(n).is_none() {
        lock.real = None;
        crate::shell::shell(vm).lock(true);
    }
    crate::ui::end_capture_of_mouse(vm);
    let doc = page(vm).dom.node(n).doc;
    if let Some(had) = had.filter(|&d| d != doc) {
        tell(vm, had, "pointerlockchange")?;
    }
    tell(vm, doc, "pointerlockchange")?;
    vm.resolve_promise(promise, Value::UNDEFINED);
    Ok(())
}
fn tell(vm: &mut Vm, doc: NodeId, kind: &str) -> Res<()> {
    if !crate::legacy::is_seen(page(vm), doc) {
        return Ok(());
    }
    in_realm_of(vm, doc, |vm| fire(vm, Target::Node(doc), kind, QUIET)).map(|_| ())
}
fn tell_later(vm: &mut Vm, doc: NodeId) {
    let doc = wrap(vm, doc);
    let say = |vm: &mut Vm, doc: Value| match conv::as_node(vm, doc) {
        Some(doc) => tell(vm, doc, "pointerlockchange"),
        None => Ok(()),
    };
    crate::task::queue_in(vm, crate::windows::MAIN, say, doc);
}
/// Nothing has the mouse to itself any more.
fn free(vm: &mut Vm) {
    let lock = page(vm).part::<Lock>();
    lock.on = None;
    let at = lock.real.take();
    crate::ui::mouse_is_free(vm, at);
    crate::shell::shell(vm).lock(false);
}
/// The person wants the mouse back, whatever the page thinks, or the page is no
/// longer looked at. False when nothing has it.
pub fn leave(vm: &mut Vm) -> bool {
    let Some(doc) = holder(page(vm)) else {
        return false;
    };
    free(vm);
    tell_later(vm, doc);
    true
}
/// Part of the page was taken out, if only to be put in somewhere else.
pub(crate) fn removed(vm: &mut Vm, top: NodeId) {
    let p = page(vm);
    let mut at = target(p);
    // It may be in a frame that is gone.
    for _ in 0..100 {
        let Some(n) = at else { return };
        if p.dom.holds(top, n) {
            leave(vm);
            return;
        }
        at = crate::frame::around(p, p.dom.node(n).doc);
    }
}
/// The page in a frame makes room for another one.
pub(crate) fn page_left(vm: &mut Vm, doc: NodeId) {
    if holder(page(vm)) == Some(doc) {
        free(vm);
    }
}

// ---- What scripts see ----

/// `exitPointerLock`
fn give_back(vm: &mut Vm, c: &Call) -> Res<Value> {
    let doc = conv::this_document(vm, c)?;
    let doc = wrap(vm, doc);
    // What was asked for before this comes first.
    let end = |vm: &mut Vm, doc: Value| {
        let doc = conv::as_node(vm, doc);
        match doc.filter(|&d| holder(page(vm)) == Some(d)) {
            Some(doc) => {
                free(vm);
                page(vm).part::<Lock>().gave_back = Some(doc);
                tell(vm, doc, "pointerlockchange")
            }
            None => Ok(()),
        }
    };
    crate::task::queue_in(vm, crate::windows::MAIN, end, doc);
    Ok(Value::UNDEFINED)
}
/// The element as a document or shadow tree sees it: what is deeper in is its
/// host to whoever looks from outside.
fn of_root(vm: &mut Vm, c: &Call) -> Res<Value> {
    let Some(root) = conv::as_node(vm, c.this) else {
        return crate::idl::illegal_this(vm);
    };
    let p = page(vm);
    let seen = target(p).and_then(|n| {
        let mut all = std::iter::once(n).chain(crate::whole::hosts(p, n));
        all.find(|&n| p.dom.root(n) == root)
    });
    Ok(wrap_or_null(vm, seen))
}
fn of_document(vm: &mut Vm, c: &Call) -> Res<Value> {
    conv::this_document(vm, c)?;
    of_root(vm, c)
}

pub fn install(vm: &mut Vm) {
    let proto = crate::idl::install(vm, &crate::element::ELEMENT);
    members(vm, proto, &[], &[op("requestPointerLock", 0, ask)]);
    let proto = crate::idl::install(vm, &crate::document::DOCUMENT);
    let own = [
        ro("pointerLockElement", of_document),
        on("onpointerlockchange"),
        on("onpointerlockerror"),
    ];
    members(vm, proto, &own, &[op("exitPointerLock", 0, give_back)]);
    let proto = crate::idl::install(vm, &crate::document::SHADOW_ROOT);
    members(vm, proto, &[ro("pointerLockElement", of_root)], &[]);
}

#[cfg(test)]
mod tests {
    use crate::frame_tests::shown_with;
    use crate::shell::{set_shell, Shell};
    use crate::typing::{key_down, Key};
    use crate::ui::{self, PointerKind};
    use crate::{LivePage, Options};
    use std::time::Duration;

    struct WithAWayOut;
    impl Shell for WithAWayOut {
        fn may_lock(&mut self, _unadjusted: bool) -> bool {
            true
        }
    }
    fn page_with(allowed: bool, script: &str) -> LivePage {
        let html = "<div id=a>one</div><div id=b>two</div>";
        let mut p = shown_with(Options::default(), html, "").0;
        if allowed {
            set_shell(&mut p.vm, Box::new(WithAWayOut));
        }
        let all = format!(
            "const said = []; const say = (...a) => said.push(...a); \
             for (const kind of ['pointerlockchange', 'pointerlockerror']) \
               document.addEventListener(kind, e => say(kind.slice(11))); \
             {script}"
        );
        p.eval(&all).expect("the script runs");
        p
    }
    /// Clicks on the first element and then moves the mouse over the second.
    fn click_and_move(p: &mut LivePage) {
        let doc = p.page().doc();
        let of = |p: &mut LivePage, id: &str| p.page().dom.by_id(doc, &id.into());
        let (a, b) = (of(p, "a"), of(p, "b"));
        p.act(|vm| {
            let id = ui::new_pointer(vm, PointerKind::Mouse);
            ui::pointer_move(vm, id, a, (10.0, 10.0))?;
            ui::pointer_down(vm, id, 0)?;
            ui::pointer_up(vm, id, 0)
        });
        p.run(Duration::from_millis(50));
        p.act(|vm| {
            ui::pointer_move(vm, 1, b, (15.0, 40.0))?;
            ui::pointer_move(vm, 1, b, (18.0, 50.0))
        });
        p.run(Duration::from_millis(50));
    }
    fn said(p: &mut LivePage) -> String {
        p.eval("said.join(' ')").expect("what was said")
    }

    #[test]
    fn an_element_has_the_mouse_to_itself_after_a_click() {
        let mut p = page_with(
            true,
            "a.onclick = () => a.requestPointerLock().then(() => say('granted')); \
             b.onmousemove = b.onmouseover = a.onmouseout = e => say('wrong'); \
             a.onmousemove = e => document.pointerLockElement && \
               say(e.clientX + ',' + e.clientY + ':' + e.movementX + ',' + e.movementY)",
        );
        click_and_move(&mut p);
        assert_eq!(said(&mut p), "change granted 10,10:5,30 10,10:3,10");
        p.act(|vm| key_down(vm, &Key::named("Escape"), false));
        p.run(Duration::from_millis(50));
        let ends = p.eval("said.pop() + document.pointerLockElement");
        assert_eq!(ends.expect("the end"), "changenull");
    }
    #[test]
    fn nobody_gets_the_mouse_without_a_touch_or_a_program_that_allows_it() {
        let ask = "a.requestPointerLock().catch(e => say(e.name))";
        let mut p = page_with(true, ask);
        p.run(Duration::from_millis(50));
        assert_eq!(said(&mut p), "error NotAllowedError");
        let mut p = page_with(false, &format!("a.onclick = () => {ask}"));
        click_and_move(&mut p);
        assert_eq!(said(&mut p), "error NotSupportedError");
    }
    #[test]
    fn the_mouse_is_free_as_soon_as_the_element_is_gone() {
        let mut p = page_with(
            true,
            "a.onclick = () => a.requestPointerLock().then(() => { a.remove(); \
             say(String(document.pointerLockElement)) }); b.onmousemove = () => say('b')",
        );
        click_and_move(&mut p);
        assert_eq!(said(&mut p), "change null change b b");
    }
}
