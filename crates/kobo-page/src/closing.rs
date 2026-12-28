//! What Escape and the Back button close: dialogs, popovers, and whatever a
//! script draws itself and gives a `CloseWatcher`.
//!
//! All that is open stands in groups, the latest last, and one press closes
//! the last group. As a rule each thing has a group of its own. A page could
//! open them without end, though, and never let anybody out, so it may only
//! have one group more than the person has touched it since. What is opened
//! beyond that joins the last group and goes with it. For the same reason a
//! page is not always asked before something closes.

use crate::event::{fire, Target, CANCELABLE, EVENT_TARGET, QUIET};
use crate::handler::on;
use crate::idl::{construct, illegal_this, op, Interface, INTERFACE};
use crate::page::{page, Page, Part};
use crate::{abort, conv, dialog, popover};
use kobo_dom::NodeId;
use kobo_js::{Call, Marker, Obj, Res, Value, Vm};
use std::any::Any;

/// Something that can be closed this way.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Open {
    /// A dialog or a popover.
    Node(NodeId),
    Watcher(Obj),
}
struct Closing {
    groups: Vec<Vec<Open>>,
    /// How many groups there may be before others are joined.
    allowed: usize,
    /// Whether the next touch allows one more.
    grows: bool,
    /// Whose page is being asked whether it may close.
    asking: Vec<Open>,
}
impl Default for Closing {
    fn default() -> Closing {
        Closing {
            groups: Vec::new(),
            allowed: 1,
            grows: true,
            asking: Vec::new(),
        }
    }
}
impl Part for Closing {
    fn per_window() -> bool {
        true
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        for x in self.groups.iter().flatten().chain(&self.asking) {
            if let Open::Watcher(o) = x {
                m.object(*o);
            }
        }
    }
    fn freed(&mut self, gone: &dyn Fn(NodeId) -> bool) {
        self.keep(|x| !matches!(x, Open::Node(n) if gone(*n)));
    }
}
impl Closing {
    fn keep(&mut self, wanted: impl Fn(&Open) -> bool) {
        for g in &mut self.groups {
            g.retain(&wanted);
        }
        self.groups.retain(|g| !g.is_empty());
    }
}
fn state(vm: &mut Vm) -> &mut Closing {
    page(vm).part()
}
/// Runs in the window that something is open in, which has its own groups.
fn within<T>(vm: &mut Vm, x: Open, run: impl FnOnce(&mut Vm) -> T) -> T {
    let r = match x {
        Open::Node(n) => page(vm).realm_of_node(n),
        Open::Watcher(o) => vm.realm_of(o),
    };
    vm.in_realm(r, run)
}

/// Something has opened, above all the others.
pub fn opened(vm: &mut Vm, x: Open) {
    within(vm, x, |vm| add(state(vm), x));
}
fn add(s: &mut Closing, x: Open) {
    s.keep(|&o| o != x);
    let is_full = s.groups.len() >= s.allowed;
    match s.groups.last_mut() {
        Some(last) if is_full => last.push(x),
        _ => s.groups.push(vec![x]),
    }
    s.grows = true;
}
pub fn closed(vm: &mut Vm, x: Open) {
    within(vm, x, |vm| {
        let p: &Page = page(vm);
        let some = p
            .part_ref::<Closing>()
            .is_some_and(|s| !s.groups.is_empty());
        if some {
            state(vm).keep(|&o| o != x);
        }
    });
}
fn is_open(vm: &mut Vm, x: Open) -> bool {
    within(vm, x, |vm| {
        state(vm).groups.iter().flatten().any(|&o| o == x)
    })
}
/// The person has touched the page, or pressed a key other than Escape.
pub fn touched(vm: &mut Vm) {
    let s = state(vm);
    if std::mem::replace(&mut s.grows, false) {
        s.allowed += 1;
    }
}

/// Escape or the Back button. False when nothing takes any notice.
pub fn close_last(vm: &mut Vm) -> Res<bool> {
    let mut any = false;
    // What was closed by the page's own hand without a word is passed over.
    while let Some(last) = state(vm).groups.last().cloned() {
        let mut stale = true;
        for x in last.into_iter().rev() {
            let Open::Node(n) = x else {
                (any, stale) = (true, false);
                if !request(vm, x, true)? {
                    break;
                }
                continue;
            };
            let p = page(vm);
            if popover::closes_by_itself(p, n) {
                (any, stale) = (true, false);
                popover::close_quietly(vm, n)?;
                closed(vm, x);
            } else if !dialog::is_shown(p, n) {
                closed(vm, x);
            } else {
                stale = false;
                // One that nothing closes stands above the others.
                if !dialog::may_be_dismissed(p, n) {
                    continue;
                }
                any = true;
                if !dialog::dismiss(vm, n)? {
                    break;
                }
            }
        }
        if !stale {
            break;
        }
    }
    let s = state(vm);
    s.allowed = (s.allowed - 1).max(1);
    Ok(any)
}
/// Asks the page whether something may close. `by_person` is for Escape and
/// the like, where the answer only counts if the person has done something in
/// the page since it was last asked. True when it may.
pub fn ask(vm: &mut Vm, x: Open, target: Target, by_person: bool) -> Res<bool> {
    within(vm, x, |vm| ask_here(vm, x, target, by_person))
}
fn ask_here(vm: &mut Vm, x: Open, target: Target, by_person: bool) -> Res<bool> {
    if state(vm).asking.contains(&x) {
        return Ok(false);
    }
    let s = state(vm);
    let has_room = s.groups.len() < s.allowed;
    let counts = !by_person || has_room && crate::ui::is_unasked(page(vm));
    mark_asking(vm, x, true);
    let how = if counts { CANCELABLE } else { QUIET };
    let may = fire(vm, target, "cancel", how);
    mark_asking(vm, x, false);
    let may = may? || !counts;
    if !may {
        crate::ui::asked(page(vm));
    }
    Ok(may)
}
fn mark_asking(vm: &mut Vm, x: Open, begins: bool) {
    let asking = &mut state(vm).asking;
    match begins {
        true => asking.push(x),
        false => asking.retain(|&o| o != x),
    }
}

// ---- CloseWatcher ----

struct Watcher;
crate::idl::plain_data!(Watcher);

pub static CLOSE_WATCHER: Interface = Interface {
    name: "CloseWatcher",
    parent: Some(&EVENT_TARGET),
    make: Some((0, make)),
    attrs: &[on("oncancel"), on("onclose")],
    methods: &[
        op("requestClose", 0, |vm, c| {
            let x = this(vm, c)?;
            request(vm, x, false)?;
            Ok(Value::UNDEFINED)
        }),
        op("close", 0, |vm, c| {
            let x = this(vm, c)?;
            close(vm, x)?;
            Ok(Value::UNDEFINED)
        }),
        op("destroy", 0, |vm, c| {
            let x = this(vm, c)?;
            closed(vm, x);
            Ok(Value::UNDEFINED)
        }),
    ],
    ..INTERFACE
};
pub fn install(vm: &mut Vm) {
    crate::idl::install(vm, &CLOSE_WATCHER);
}
fn this(vm: &mut Vm, c: &Call) -> Res<Open> {
    match c.this.as_object() {
        Some(o) if vm.host_data::<Watcher>(c.this).is_some() => Ok(Open::Watcher(o)),
        _ => illegal_this(vm),
    }
}
fn make(vm: &mut Vm, c: &Call) -> Res<Value> {
    let options = c.arg(vm, 0);
    let signal = conv::member(vm, options, "signal")?;
    let is_over = match signal {
        Some(s) => abort::is_aborted(vm, s)?,
        None => false,
    };
    let doc = page(vm).doc();
    if !crate::legacy::is_seen(page(vm), doc) {
        let why = "The page is not shown any more.";
        return Err(crate::error::dom_error(vm, "InvalidStateError", why));
    }
    let v = construct(vm, c, &CLOSE_WATCHER, Watcher)?;
    let o = v.as_object().expect("it was just made");
    if is_over {
        return Ok(v);
    }
    opened(vm, Open::Watcher(o));
    if let Some(s) = signal {
        let end = |vm: &mut Vm, v: Value, _| {
            if let Some(o) = v.as_object() {
                closed(vm, Open::Watcher(o));
            }
            Ok(())
        };
        abort::on_abort(vm, s, abort::Then::Run(end, v));
    }
    Ok(v)
}
/// Whether its page is still the one that is shown.
fn is_live(vm: &mut Vm, o: Obj) -> bool {
    let r = vm.realm_of(o);
    vm.in_realm(r, |vm| {
        let doc = page(vm).doc();
        crate::legacy::is_seen(page(vm), doc)
    })
}
/// False when the page said no.
fn request(vm: &mut Vm, x: Open, by_person: bool) -> Res<bool> {
    let Open::Watcher(o) = x else {
        return Ok(true);
    };
    if !is_open(vm, x) || state(vm).asking.contains(&x) || !is_live(vm, o) {
        return Ok(true);
    }
    if !ask(vm, x, Target::Obj(o), by_person)? {
        return Ok(false);
    }
    close(vm, x)?;
    Ok(true)
}
fn close(vm: &mut Vm, x: Open) -> Res<()> {
    let Open::Watcher(o) = x else {
        return Ok(());
    };
    if is_open(vm, x) && is_live(vm, o) {
        closed(vm, x);
        fire(vm, Target::Obj(o), "close", QUIET)?;
    }
    Ok(())
}
