//! Turns that are put aside in the middle, and what is left to do in them.
//!
//! The engine can take a script that runs for long out of its loop and put it
//! back later, see [`kobo_js::Vm::let_park`]. The page has work of its own
//! around each script though: the listeners after this one, the microtasks,
//! the `load` event of a script element. All of that is native code, which
//! cannot stop in the middle. So whoever calls a script in such a turn says
//! what comes after it as a function, and when the script is put aside that
//! function goes on a list, the innermost first. Once the script is over, the
//! list is worked off with what it gave.
//!
//! That is only right when nobody on the way out does anything else. Each one
//! who calls a script for a turn therefore has to have the word of its caller:
//! [`takes`] asks for it and [`opened`] hands it on. Whoever does not know of
//! this neither asks nor hands on, and the scripts it calls run to their end.

use crate::page::page;
use kobo_dom::NodeId;
use kobo_js::{Marker, Parked, RealmId, Res, Throw, Value, Vm};

type Next = Box<dyn FnOnce(&mut Vm, Res<Value>, &[Value]) -> Res<Value>>;

/// Something that is to be done after a script.
pub struct Later {
    realm: RealmId,
    /// The values it needs. Those inside of the function would not be found.
    kept: Vec<Value>,
    run: Next,
}

/// What the page knows of the turn that is running.
#[derive(Default)]
pub struct Rest {
    list: Vec<Later>,
    /// The next one who asks may leave what comes after it for later.
    open: bool,
    /// The same for a task, if it is one that knows of this.
    offered: bool,
    /// How many functions were running when the script that runs now began.
    entry: usize,
    /// The windows for which native code calls something back, each with how
    /// many functions were running then; see [`crate::windows::called_for`].
    pub(crate) callers: Vec<(usize, kobo_js::RealmId)>,
}

/// A turn that was put aside.
pub struct Aside {
    parked: Parked,
    list: Vec<Later>,
    /// What the turn had set for all of the page.
    held: Vec<NodeId>,
    no_checkpoint: bool,
    nesting: u32,
}
impl Aside {
    pub fn trace(&self, m: &mut Marker) {
        self.parked.trace(m);
        self.list.iter().for_each(|l| m.values(&l.kept));
    }
    /// The nodes that must live though no script holds them.
    pub fn nodes(&self) -> &[NodeId] {
        &self.held
    }
    /// Has the jobs that wait now go on with it, if they are of its realm.
    pub fn keep_jobs(&mut self, vm: &mut Vm) {
        vm.keep_jobs(&mut self.parked);
    }
    pub fn weigh(&self) -> usize {
        self.parked.weigh() + self.list.len() * 200 + self.held.len() * 4
    }
}

/// Whether whoever has called this has nothing to do afterwards, or has said
/// what. It is asked once, before anything else is done.
pub fn takes(vm: &mut Vm) -> bool {
    std::mem::take(&mut page(vm).rest.open)
}
/// The same for a task of the page.
pub fn takes_turn(vm: &mut Vm) -> bool {
    let rest = &mut page(vm).rest;
    std::mem::take(&mut rest.open) | std::mem::take(&mut rest.offered)
}
/// Hands on what [`takes`] gave to the one thing that is called here, after
/// which nothing is left to do.
pub fn opened<T>(vm: &mut Vm, ours: bool, run: impl FnOnce(&mut Vm) -> T) -> T {
    page(vm).rest.open = ours;
    let out = run(vm);
    page(vm).rest.open = false;
    out
}
/// Keeps what is called here from asking, as there is more to do after it.
pub fn closed<T>(vm: &mut Vm, run: impl FnOnce(&mut Vm) -> T) -> T {
    opened(vm, false, run)
}
/// The same as [`opened`] for a task that may not know of this.
pub fn offered<T>(vm: &mut Vm, ours: bool, run: impl FnOnce(&mut Vm) -> T) -> T {
    page(vm).rest.offered = ours;
    let out = run(vm);
    page(vm).rest.offered = false;
    out
}
/// Runs a script, which is put aside when it takes long and `ours` allows it.
pub fn script<T>(vm: &mut Vm, ours: bool, run: impl FnOnce(&mut Vm) -> Res<T>) -> Res<T> {
    let before = vm.let_park(ours);
    let depth = vm.depth();
    let outer = std::mem::replace(&mut page(vm).rest.entry, depth);
    let out = run(vm);
    page(vm).rest.entry = outer;
    vm.let_park(before);
    out
}
/// The window of the script that everything which runs now began with. A script
/// that another one puts into a page is a beginning of its own.
pub fn entry(vm: &mut Vm) -> Option<kobo_js::RealmId> {
    let depth = page(vm).rest.entry;
    vm.realm_at(depth)
}
/// Runs a module and what it needs, or goes on with them: each body may be put
/// aside. Gives what the last of them does, a promise or nothing.
pub fn module(vm: &mut Vm, ours: bool, run: impl FnOnce(&mut Vm) -> Res<Value>) -> Res<Value> {
    let done = script(vm, ours, run);
    keep_module(vm);
    done
}
/// Leaves the rest of a module's run for later, if a body was put aside.
fn keep_module(vm: &mut Vm) {
    let Some(left) = vm.take_module_run() else {
        return;
    };
    later(vm, &[left.kept()], |vm, done, _| {
        let ours = takes(vm);
        let done = script(vm, ours, |vm| vm.go_on_module(left, done).map(Value::from));
        keep_module(vm);
        done
    });
}
/// Leaves something for when the script that was put aside just now is over.
pub fn later(
    vm: &mut Vm,
    kept: &[Value],
    run: impl FnOnce(&mut Vm, Res<Value>, &[Value]) -> Res<Value> + 'static,
) {
    let realm = vm.realm();
    page(vm).rest.list.push(Later {
        realm,
        kept: kept.to_vec(),
        run: Box::new(run),
    });
}
/// Does one thing and then the other, now or later. Both have the word of the
/// caller. The second is told how the first went.
pub fn then(
    vm: &mut Vm,
    ours: bool,
    kept: &[Value],
    run: impl FnOnce(&mut Vm) -> Res<Value>,
    next: impl FnOnce(&mut Vm, Res<Value>, &[Value]) -> Res<Value> + 'static,
) -> Res<Value> {
    let done = opened(vm, ours, run);
    if vm.is_parked() {
        later(vm, kept, next);
        return done;
    }
    opened(vm, ours, |vm| next(vm, done, kept))
}
/// For those who have nothing to give.
pub fn nothing(done: Res<()>) -> Res<Value> {
    done.map(|()| Value::UNDEFINED)
}

/// Takes the turn away when a script of it was put aside. `alone` says that
/// nothing else runs until it goes on.
pub fn set_aside(vm: &mut Vm, alone: bool) -> Option<Aside> {
    let parked = if alone {
        vm.take_parked_with_all()
    } else {
        vm.take_parked()
    }?;
    let p = page(vm);
    p.rest.callers.clear();
    Some(Aside {
        parked,
        list: std::mem::take(&mut p.rest.list),
        held: std::mem::take(&mut p.held),
        no_checkpoint: std::mem::take(&mut p.no_checkpoint),
        nesting: std::mem::take(&mut p.tasks.nesting),
    })
}
/// Goes on with it. With `answer`, that is what the script gets that waited
/// for something. Gives what the first thing of the turn would have given.
pub fn go_on(vm: &mut Vm, a: Aside, answer: Option<Res<Value>>) -> Res<Value> {
    let p = page(vm);
    p.held = a.held;
    p.no_checkpoint = a.no_checkpoint;
    p.tasks.nesting = a.nesting;
    let list = a.list;
    for l in &list {
        l.kept.iter().for_each(|&v| {
            vm.root(v);
        });
    }
    let realm = a.parked.realm();
    let mut done = script(vm, true, |vm| {
        vm.in_realm(realm, |vm| vm.go_on(a.parked, answer))
    });
    let mut list = list.into_iter();
    while !vm.is_parked() {
        let Some(l) = list.next() else { break };
        match &done {
            Ok(v) | Err(Throw(v)) => vm.root(*v),
        };
        let next = |vm: &mut Vm| (l.run)(vm, done, &l.kept);
        done = opened(vm, true, |vm| vm.in_realm(l.realm, next));
    }
    page(vm).rest.list.extend(list);
    done
}
/// Ends a turn that was put aside. What comes after its script is told that it
/// was ended, and leaves everything as it should be.
pub fn give_up(vm: &mut Vm, a: Aside) {
    page(vm).held = a.held;
    for l in a.list {
        let end = Err(Throw(Value::STOP));
        // It has no one to tell of that either.
        let _ = vm.in_realm(l.realm, |vm| (l.run)(vm, end, &l.kept));
    }
}
