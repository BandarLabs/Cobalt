//! `navigation`: the places a window has been to, and the chance for its
//! scripts to take a move into their own hands.
//!
//! Every move is announced with a `navigate` event before anything happens. A
//! script can refuse it, or take it over with `intercept()`: then the address
//! changes as if the page had been left, but the document stays, and the script
//! puts the new contents into it. What it promises on the way decides when the
//! move counts as finished.
//!
//! The history itself is kept in [`crate::location`]. A page that never looks
//! at `navigation` pays nothing for any of this: until then nothing is sent
//! and no place has a name.
//!
//! In the page itself only the places within its own document are known. The
//! pages before and after it are the program's.

use crate::abort;
use crate::cloning::{self, Message};
use crate::conv::{self, member};
use crate::error::dom_error;
use crate::event::{self, Target, EVENT_TARGET, QUIET};
use crate::fetch::form_data::{self, Entries};
use crate::handler::on;
use crate::idl::{illegal_this, new_object, op, ro, Attr, Interface, INTERFACE};
use crate::location::{self, SharedPlace};
use crate::page::{page, Page, Part};
use crate::streams::{self, caught, mark_handled, rejected, resolved};
use crate::url::Url;
use crate::windows::{for_owner, MAIN};
use kobo_dom::NodeId;
use kobo_js::data::{HostData, Kind as KindOf};
use kobo_js::{Call, Marker, Obj, RealmId, Res, Throw, Value, Vm};
use std::any::Any;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

/// What a script keeps with a place, apart from `history.state`.
type Kept = Option<Rc<RefCell<Message>>>;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Push,
    Replace,
    Reload,
    Traverse,
}
impl Kind {
    pub fn of(replace: bool) -> Kind {
        match replace {
            true => Kind::Replace,
            false => Kind::Push,
        }
    }
    fn word(self) -> &'static str {
        match self {
            Kind::Push => "push",
            Kind::Replace => "replace",
            Kind::Reload => "reload",
            Kind::Traverse => "traverse",
        }
    }
}
/// How scripts know a place in the history.
pub struct Entry {
    /// Stays the same when another address takes the place.
    key: String,
    id: String,
    url: String,
    /// The number of its document.
    by: Cell<u32>,
    state: RefCell<Kept>,
}
impl Entry {
    /// The same for another document in its place. `is_same` when the page is
    /// only loaded once more, and it stays what it was.
    pub fn for_document(&self, url: &str, by: u32, is_same: bool) -> Rc<Entry> {
        Rc::new(Entry {
            key: self.key.clone(),
            id: match is_same {
                true => self.id.clone(),
                false => crate::misc::random_uuid(),
            },
            url: url.into(),
            by: Cell::new(by),
            state: RefCell::new(self.state.borrow().clone().filter(|_| is_same)),
        })
    }
    pub fn new(key: Option<String>, url: &str, by: u32) -> Rc<Entry> {
        Rc::new(Entry {
            key: key.unwrap_or_else(crate::misc::random_uuid),
            id: crate::misc::random_uuid(),
            url: url.into(),
            by: Cell::new(by),
            state: RefCell::default(),
        })
    }
    /// Its document was read once more and has another number now.
    pub fn is_in(&self, by: u32) {
        self.by.set(by);
    }
    pub fn key(&self) -> &str {
        &self.key
    }
}
/// A move that is about to be made.
pub struct Move {
    pub kind: Kind,
    pub url: String,
    /// The document stays the one that is there.
    pub stays: bool,
    /// What `pushState` and `replaceState` were given.
    pub state: Option<Message>,
    /// The link or form that leads there.
    pub source: Option<NodeId>,
    pub download: Option<String>,
    /// For a step through the history: the place, and whether the person takes
    /// it and not a script.
    pub to: Option<(SharedPlace, bool)>,
}
impl Move {
    pub fn new(kind: Kind, url: &str) -> Move {
        Move {
            kind,
            url: url.into(),
            stays: false,
            state: None,
            source: None,
            download: None,
            to: None,
        }
    }
}
/// What a script that called `navigate()` or the like has been promised.
struct Promised {
    /// Of the place it goes to, for a step through the history.
    key: String,
    /// The address goes behind the others even when it is the one that is
    /// there.
    push: bool,
    info: Value,
    state: Kept,
    committed: Obj,
    finished: Obj,
    entry: Option<Obj>,
}
impl Promised {
    fn trace(&self, m: &mut Marker) {
        m.value(self.info);
        m.object(self.committed);
        m.object(self.finished);
        if let Some(o) = self.entry {
            m.object(o);
        }
    }
}
/// How far a script has taken a move over.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Phase {
    /// Not at all.
    None,
    Taken,
    /// The address is the new one.
    Made,
    Scrolled,
}
/// The move that is being made.
struct Going {
    event: Obj,
    signal: Obj,
    destination: Obj,
    phase: Phase,
    kind: Kind,
    url: String,
    stays: bool,
    state: Option<Message>,
    to: Option<SharedPlace>,
    /// What runs before the address changes, and what runs after.
    before: Vec<Value>,
    after: Vec<Value>,
    /// How many of those are still at work.
    waits: usize,
    keeps_focus: bool,
    keeps_scroll: bool,
    /// How often the focus had moved when it began.
    moves: u32,
    /// Where the window was scrolled to in the place gone back to.
    scroll: Option<(f64, f64)>,
    promised: Option<Promised>,
    /// What the new place keeps for scripts.
    kept: Kept,
}
/// What decides where the focus and the view are when a move is done.
#[derive(Clone, Copy)]
struct View {
    kind: Kind,
    phase: Phase,
    keeps_focus: bool,
    keeps_scroll: bool,
    moves: u32,
    scroll: Option<(f64, f64)>,
}
impl Going {
    fn view(&self) -> View {
        View {
            kind: self.kind,
            phase: self.phase,
            keeps_focus: self.keeps_focus,
            keeps_scroll: self.keeps_scroll,
            moves: self.moves,
            scroll: self.scroll,
        }
    }
}
struct Transition {
    kind: Kind,
    from: Obj,
    to: Obj,
    committed: Obj,
    finished: Obj,
}
struct Activation {
    from: Option<Obj>,
    entry: Obj,
    kind: Kind,
}
#[derive(Default)]
struct Nav {
    /// Only there once a script has looked at it.
    object: Option<Obj>,
    activation: Option<Obj>,
    entries: Vec<(Rc<Entry>, Obj)>,
    going: Option<Going>,
    transition: Option<Obj>,
    /// For the move that `navigate()` or `reload()` is just beginning.
    next: Option<Promised>,
    /// For the steps through the history that are still to be taken.
    coming: Vec<Promised>,
}
impl Part for Nav {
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
        let own = [self.object, self.activation, self.transition];
        for o in own.into_iter().flatten() {
            m.object(o);
        }
        for e in &self.entries {
            m.object(e.1);
        }
        if let Some(g) = &self.going {
            m.object(g.event);
            m.object(g.signal);
            m.object(g.destination);
            g.before.iter().chain(&g.after).for_each(|&v| m.value(v));
        }
        let going = self.going.iter().filter_map(|g| g.promised.as_ref());
        for p in going.chain(&self.next).chain(&self.coming) {
            p.trace(m);
        }
    }
}
/// What is known of links and forms that lead somewhere, by their element. A
/// frame may follow them a little later.
#[derive(Default)]
struct Causes {
    /// Some window has a script that looks at `navigation`.
    used: bool,
    /// A person has just pressed what sends a form.
    pressed: bool,
    of: HashMap<NodeId, Cause>,
}
struct Cause {
    by_person: bool,
    /// The button a form was sent with.
    button: Option<NodeId>,
    /// What it sends, when that is more than an address.
    form: Option<Entries>,
}
impl Part for Causes {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        let all = self.of.values().filter_map(|c| c.form.as_ref()).flatten();
        for (_, e) in all {
            if let form_data::Entry::File(v) = e {
                m.value(*v);
            }
        }
    }
    fn freed(&mut self, gone: &dyn Fn(NodeId) -> bool) {
        self.of.retain(|n, _| !gone(*n));
    }
}

fn nav(vm: &mut Vm) -> &mut Nav {
    page(vm).part()
}
/// The `navigation` of the running window, once a script has looked at it.
fn own(vm: &mut Vm) -> Option<Obj> {
    page(vm).part_ref::<Nav>()?.object
}
pub fn is_used(vm: &mut Vm) -> bool {
    own(vm).is_some()
}
/// The same for a window that may not be the running one.
pub fn is_used_in(p: &Page, r: RealmId) -> bool {
    p.part_of::<Nav>(r).is_some_and(|n| n.object.is_some())
}
/// Remembers what is known of a link or form that is about to lead somewhere.
pub fn note(
    vm: &mut Vm,
    source: NodeId,
    by_person: bool,
    button: Option<NodeId>,
    form: Option<&Entries>,
) {
    let all = page(vm).part::<Causes>();
    if all.used {
        let cause = Cause {
            by_person,
            button,
            form: form.cloned(),
        };
        all.of.insert(source, cause);
    }
}
/// Remembers whether a person has pressed what is about to send a form.
pub fn pressed(vm: &mut Vm, by_person: bool) {
    page(vm).part::<Causes>().pressed = by_person;
}
pub fn was_pressed(vm: &mut Vm) -> bool {
    std::mem::take(&mut page(vm).part::<Causes>().pressed)
}
/// The address is to go behind the others though it is the one that is there.
pub fn must_push(vm: &mut Vm) -> bool {
    own(vm).is_some() && nav(vm).next.as_ref().is_some_and(|p| p.push)
}

// ---- The places ----

/// The places of the running window that it may know of, and which is the one
/// it is at. `None` for a window that has no history yet.
fn places(vm: &mut Vm) -> Option<(Vec<Rc<Entry>>, usize)> {
    let (all, at) = location::places(vm)?;
    let all = all.iter().map(location::entry_of).collect();
    Some((all, at))
}
fn current(vm: &mut Vm) -> Option<Rc<Entry>> {
    let (all, at) = places(vm)?;
    all.into_iter().nth(at)
}
/// The object for a place, which is always the same one.
fn shown(vm: &mut Vm, e: &Rc<Entry>) -> Obj {
    if let Some(x) = nav(vm).entries.iter().find(|x| x.0.id == e.id) {
        return x.1;
    }
    let o = new_object(vm, &NAVIGATION_HISTORY_ENTRY, Shown(e.clone()));
    nav(vm).entries.push((e.clone(), o));
    o
}
fn index_of(vm: &mut Vm, e: &Entry) -> i32 {
    let all = places(vm).map(|p| p.0).unwrap_or_default();
    let at = all.iter().position(|x| x.id == e.id);
    at.map_or(-1, |i| i as i32)
}
fn write_state(vm: &mut Vm, v: Option<Value>) -> Res<Kept> {
    let Some(v) = v else {
        return Ok(None);
    };
    let m = cloning::write_to_keep(vm, v)?;
    page(vm).charge(m.weigh());
    Ok(Some(Rc::new(RefCell::new(m))))
}
fn read_state(vm: &mut Vm, state: &Kept) -> Res<Value> {
    match state {
        Some(m) => Ok(cloning::read(vm, &mut m.borrow_mut())?.0),
        None => Ok(Value::UNDEFINED),
    }
}

// ---- Moves ----

/// Asks the scripts of the running window about a move. It is given back when
/// whoever wants it is to go on with it, and `None` when a script has refused
/// it or taken it over.
pub fn announce(vm: &mut Vm, m: Move) -> Res<Option<Move>> {
    let cause = m.source.and_then(|n| {
        let all = page(vm).part::<Causes>();
        all.of.remove(&n)
    });
    let Some(object) = own(vm) else {
        return Ok(Some(m));
    };
    if current(vm).is_none() {
        return Ok(Some(m));
    }
    let promised = match &m.to {
        Some((p, _)) => {
            let key = location::entry_of(p).key.clone();
            let coming = &mut nav(vm).coming;
            let i = coming.iter().position(|p| p.key == key);
            i.map(|i| coming.remove(i))
        }
        None => nav(vm).next.take(),
    };
    if let Some(p) = &promised {
        for v in [p.info, p.committed.into(), p.finished.into()] {
            vm.root(v);
        }
    }
    stop(vm)?;
    let (event, going) = begin(vm, m, cause, promised);
    let kind = going.kind;
    nav(vm).going = Some(going);
    let fine = event::dispatch(vm, Target::Obj(object), event);
    if fine.is_err() {
        nav(vm).going = None;
    }
    if !fine? {
        if kind == Kind::Traverse {
            crate::ui::asked(page(vm));
        }
        abort(vm, event, None)?;
        return Ok(None);
    }
    let Some(g) = going_for(vm, event) else {
        return Ok(None);
    };
    if g.phase == Phase::None {
        // The one who promised it learns no more of a page that is left.
        if !g.stays {
            g.promised = None;
        }
        return Ok(Some(handed_back(g)));
    }
    let (to, before) = (g.destination, std::mem::take(&mut g.before));
    begin_transition(vm, kind, to);
    if !before.is_empty() {
        let c = new_object(vm, &NAVIGATION_PRECOMMIT_CONTROLLER, Controller(event));
        run(vm, event, before, &[c.into()])?;
        return Ok(None);
    }
    if kind == Kind::Traverse {
        // Whoever takes the step goes on with it.
        tell_made(vm);
        return Ok(going_for(vm, event).map(|g| {
            g.phase = Phase::Made;
            handed_back(g)
        }));
    }
    make(vm, event)?;
    Ok(None)
}
fn handed_back(g: &mut Going) -> Move {
    Move {
        stays: g.stays,
        state: g.state.take(),
        ..Move::new(g.kind, &g.url)
    }
}
/// The event for a move and what is kept of it.
fn begin(vm: &mut Vm, m: Move, cause: Option<Cause>, promised: Option<Promised>) -> (Obj, Going) {
    let here = crate::handler::page_url(vm);
    let (from, to) = (Url::parse(&here, None), Url::parse(&m.url, None));
    let may = match (&from, &to) {
        (Some(a), Some(b)) => location::may_become(a, b),
        _ => false,
    };
    let only_hash = match (&from, &to) {
        (Some(a), Some(b)) => {
            a.without_fragment() == b.without_fragment() && a.fragment != b.fragment
        }
        _ => false,
    };
    let is_step = m.kind == Kind::Traverse;
    let by_hand = m.to.as_ref().is_some_and(|t| t.1);
    // Nobody can be kept on a page by refusing one step back after another.
    let may_refuse =
        !is_step || vm.realm() == MAIN && m.stays && (!by_hand || crate::ui::is_unasked(page(vm)));
    let to = m.to.map(|t| t.0);
    let entry = to.as_ref().map(location::entry_of);
    let state = match (&entry, &promised) {
        (Some(e), _) => e.state.borrow().clone(),
        (None, Some(p)) => p.state.clone(),
        // Another place on the same page has it from the last one.
        _ if m.kind == Kind::Reload || m.stays && m.state.is_none() => {
            current(vm).and_then(|e| e.state.borrow().clone())
        }
        _ => None,
    };
    let kept = state.clone();
    let destination = Destination {
        url: m.url.clone(),
        entry,
        stays: m.stays,
        state,
    };
    let destination = new_object(vm, &NAVIGATION_DESTINATION, destination);
    let signal = abort::new_signal(vm);
    let by_person = by_hand || cause.as_ref().is_some_and(|c| c.by_person);
    let (form, button) = cause.map_or((None, None), |c| (c.form, c.button));
    let form = match form {
        Some(list) => form_data::new(vm, list),
        None => Value::NULL,
    };
    vm.root(form);
    let source = button.or(m.source).filter(|&n| {
        let p = page(vm);
        crate::windows::may_look(p, p.realm, p.realm_of_node(n))
    });
    let source = crate::page::wrap_or_null(vm, source);
    vm.root(source);
    let download = match &m.download {
        Some(name) => vm.new_str(name),
        None => Value::NULL,
    };
    vm.root(download);
    let word = vm.new_str(m.kind.word());
    vm.root(word);
    let info = promised.as_ref().map_or(Value::UNDEFINED, |p| p.info);
    let hash =
        m.stays && !is_step && m.state.is_none() && only_hash || is_step && m.stays && only_hash;
    let how = event::How {
        cancelable: may_refuse,
        ..QUIET
    };
    let e = event::trusted(
        vm,
        &event::NAVIGATE_EVENT,
        "navigate",
        how,
        &[
            ("navigationType", word),
            ("destination", destination.into()),
            ("canIntercept", Value::bool(may && (m.stays || !is_step))),
            ("userInitiated", Value::bool(by_person)),
            ("hashChange", Value::bool(hash)),
            ("signal", signal.into()),
            ("formData", form),
            ("downloadRequest", download),
            ("info", info),
            ("sourceElement", source),
        ],
    );
    vm.root(e.into());
    let going = Going {
        event: e,
        signal,
        destination,
        phase: Phase::None,
        kind: m.kind,
        url: m.url,
        stays: m.stays,
        state: m.state,
        to,
        before: Vec::new(),
        after: Vec::new(),
        waits: 0,
        keeps_focus: false,
        keeps_scroll: false,
        moves: crate::focus::moves(vm),
        scroll: None,
        promised,
        kept,
    };
    (e, going)
}
/// The move that an event is about, while it is being made.
fn going_for(vm: &mut Vm, event: Obj) -> Option<&mut Going> {
    nav(vm).going.as_mut().filter(|g| g.event == event)
}
fn begin_transition(vm: &mut Vm, kind: Kind, to: Obj) {
    let Some(from) = current(vm) else {
        return;
    };
    let from = shown(vm, &from);
    let mut promise = || {
        let p = vm.new_promise();
        vm.root(p.into());
        mark_handled(vm, p);
        p
    };
    let (committed, finished) = (promise(), promise());
    let t = Transition {
        kind,
        from,
        to,
        committed,
        finished,
    };
    let t = new_object(vm, &NAVIGATION_TRANSITION, t);
    nav(vm).transition = Some(t);
}
/// Tells those who wait for the move to be made.
fn tell_made(vm: &mut Vm) {
    if let Some(t) = nav(vm).transition {
        let p = streams::of::<Transition>(vm, t).committed;
        vm.resolve_promise(p, Value::UNDEFINED);
    }
}
/// Gives the window its new address, now that a script has taken the rest over.
fn make(vm: &mut Vm, event: Obj) -> Res<()> {
    let Some(g) = going_for(vm, event) else {
        return Ok(());
    };
    g.phase = Phase::Made;
    let (kind, url, state, to) = (g.kind, g.url.clone(), g.state.take(), g.to.clone());
    match (kind, to) {
        (Kind::Traverse, Some(to)) => location::go_back_to(vm, &to)?,
        (Kind::Reload, _) => {
            let old = current(vm);
            changed(vm, kind, old)?;
        }
        _ => location::settle(vm, url, state, kind == Kind::Replace, true)?,
    }
    if going_for(vm, event).is_some() {
        tell_made(vm);
    }
    Ok(())
}
/// The window is at another place now, or at another address in the same one.
/// `from` is where it was.
///
/// No microtask runs in between, so that a script that has taken the move over
/// is always asked for the new contents before anybody hears that it is made.
pub fn changed(vm: &mut Vm, kind: Kind, from: Option<Rc<Entry>>) -> Res<()> {
    let old = std::mem::replace(&mut page(vm).no_checkpoint, true);
    let done = tell_changed(vm, kind, from);
    page(vm).no_checkpoint = old;
    done
}
fn tell_changed(vm: &mut Vm, kind: Kind, from: Option<Rc<Entry>>) -> Res<()> {
    let (Some(object), Some(from), Some(now)) = (own(vm), from, current(vm)) else {
        return Ok(());
    };
    let (from, entry) = (shown(vm, &from), shown(vm, &now));
    let event = nav(vm).going.as_ref().map(|g| g.event);
    if let Some(g) = nav(vm).going.as_mut() {
        if kind != Kind::Traverse {
            now.state.borrow_mut().clone_from(&g.kept);
        }
        if let Some(p) = &mut g.promised {
            p.entry = Some(entry);
            let committed = p.committed;
            vm.resolve_promise(committed, entry.into());
        }
    }
    let word = vm.new_str(kind.word());
    vm.root(word);
    tell_change(vm, object, word, from)?;
    tell_lost(vm)?;
    let Some(g) = event.and_then(|e| going_for(vm, e)) else {
        return Ok(());
    };
    let (event, after) = (g.event, std::mem::take(&mut g.after));
    run(vm, event, after, &[])
}
/// Tells the places that nobody can go to any more.
pub fn tell_lost(vm: &mut Vm) -> Res<()> {
    if current(vm).is_none() {
        return Ok(());
    }
    let all = places(vm).map(|p| p.0).unwrap_or_default();
    let gone = |e: &Rc<Entry>| !all.iter().any(|x| x.id == e.id);
    let entries = &mut nav(vm).entries;
    let left: Vec<Obj> = entries.iter().filter(|e| gone(&e.0)).map(|e| e.1).collect();
    entries.retain(|e| !gone(&e.0));
    for &o in &left {
        vm.root(o.into());
    }
    for o in left {
        event::fire(vm, Target::Obj(o), "dispose", QUIET)?;
    }
    Ok(())
}
fn tell_change(vm: &mut Vm, object: Obj, kind: Value, from: Obj) -> Res<()> {
    let e = event::trusted(
        vm,
        &event::NAVIGATION_CURRENT_ENTRY_CHANGE_EVENT,
        "currententrychange",
        QUIET,
        &[("navigationType", kind), ("from", from.into())],
    );
    event::dispatch(vm, Target::Obj(object), e).map(|_| ())
}
fn is_promise(vm: &Vm, v: Value) -> bool {
    v.as_object()
        .is_some_and(|o| matches!(vm.heap.obj(o).kind, KindOf::Promise(_)))
}
/// Calls what a script has given and goes on when all of it is done.
fn run(vm: &mut Vm, event: Obj, all: Vec<Value>, args: &[Value]) -> Res<()> {
    for &f in &all {
        vm.root(f);
    }
    let mut promises = Vec::new();
    for f in all {
        // A promise is taken as it is. One around it would come later.
        let r = vm.call(f, Value::UNDEFINED, args);
        promises.push(match &r {
            Ok(v) if is_promise(vm, *v) => vm.root(*v).as_object().expect("just looked"),
            _ => streams::as_promise(vm, r)?,
        });
    }
    if promises.is_empty() {
        promises.push(resolved(vm, Value::UNDEFINED));
    }
    let Some(g) = going_for(vm, event) else {
        promises.into_iter().for_each(|p| mark_handled(vm, p));
        return Ok(());
    };
    g.waits = promises.len();
    let ok = |vm: &mut Vm, c: &Call| {
        let event = vm.captured(c, 0).as_object();
        let Some(event) = event else {
            return Ok(Value::UNDEFINED);
        };
        let Some(g) = going_for(vm, event) else {
            return Ok(Value::UNDEFINED);
        };
        g.waits -= 1;
        match (g.waits, g.phase) {
            (0, Phase::Taken) => make(vm, event)?,
            (0, _) => done(vm)?,
            _ => {}
        }
        Ok(Value::UNDEFINED)
    };
    let bad = |vm: &mut Vm, c: &Call| {
        let reason = c.arg(vm, 0);
        let event = vm.captured(c, 0).as_object();
        let Some(g) = event.and_then(|e| going_for(vm, e)) else {
            return Ok(Value::UNDEFINED);
        };
        let (event, view) = (g.event, g.view());
        settle_view(vm, view, false)?;
        abort(vm, event, Some(reason))?;
        Ok(Value::UNDEFINED)
    };
    for p in promises {
        streams::react(vm, p, Some(ok), Some(bad), event.into());
    }
    Ok(())
}
/// All that a script has promised for a move is there.
fn done(vm: &mut Vm) -> Res<()> {
    let Some(g) = nav(vm).going.take() else {
        return Ok(());
    };
    let kept = g.promised.iter().flat_map(|p| [p.committed, p.finished]);
    for o in kept.chain(g.promised.iter().filter_map(|p| p.entry)) {
        vm.root(o.into());
    }
    let transition = nav(vm).transition;
    settle_view(vm, g.view(), true)?;
    if let Some(p) = g.promised {
        let entry = p.entry.map_or(Value::UNDEFINED, Value::from);
        vm.resolve_promise(p.finished, entry);
    }
    if let Some(object) = own(vm) {
        event::fire(vm, Target::Obj(object), "navigatesuccess", QUIET)?;
    }
    if let Some(t) = transition {
        let p = streams::of::<Transition>(vm, t).finished;
        vm.resolve_promise(p, Value::UNDEFINED);
        nav(vm).transition.take_if(|o| *o == t);
    }
    Ok(())
}
/// Puts the focus and the view where they would be on a new page.
fn settle_view(vm: &mut Vm, v: View, fine: bool) -> Res<()> {
    if !matches!(v.phase, Phase::Made | Phase::Scrolled) {
        return Ok(());
    }
    if !v.keeps_focus && crate::focus::moves(vm) == v.moves {
        crate::focus::begin_anew(vm)?;
    }
    match fine && v.phase == Phase::Made && !v.keeps_scroll {
        true => scroll_now(vm, v),
        false => Ok(()),
    }
}
fn scroll_now(vm: &mut Vm, v: View) -> Res<()> {
    match (v.kind, v.scroll) {
        (Kind::Traverse, Some(to)) => location::scroll_to(vm, to),
        (Kind::Traverse, None) => {}
        _ => location::show_own(vm)?,
    }
    Ok(())
}
/// Where the window was scrolled to in a place that is gone back to, if it is
/// to be taken there now. A script that has taken the step over says when.
pub fn scroll_for(vm: &mut Vm, to: Option<(f64, f64)>) -> Option<(f64, f64)> {
    let taken = own(vm).is_some()
        && match &mut nav(vm).going {
            Some(g) if g.phase == Phase::Made => {
                g.scroll = to;
                true
            }
            _ => false,
        };
    to.filter(|_| !taken)
}
/// Gives up the move that is being made, because of another or because the
/// page is told to stop.
pub fn stop(vm: &mut Vm) -> Res<()> {
    // Hearing of it, a script may begin another one.
    while let Some(e) = page(vm)
        .part_ref::<Nav>()
        .and_then(|n| n.going.as_ref())
        .map(|g| g.event)
    {
        abort(vm, e, None)?;
    }
    Ok(())
}
/// The window is no longer shown, so nothing that was begun in it is finished.
pub fn window_gone(vm: &mut Vm) -> Res<()> {
    if own(vm).is_none() {
        return Ok(());
    }
    stop(vm)?;
    for p in std::mem::take(&mut nav(vm).coming) {
        let both = [p.committed, p.finished];
        both.into_iter().for_each(|p| {
            vm.root(p.into());
        });
        let why = dom_error(vm, "AbortError", "The window is not there any more.");
        let why = why.value();
        vm.root(why);
        both.into_iter().for_each(|p| reject(vm, p, why));
    }
    Ok(())
}
fn abort(vm: &mut Vm, event: Obj, reason: Option<Value>) -> Res<()> {
    let Some(g) = nav(vm).going.take_if(|g| g.event == event) else {
        return Ok(());
    };
    for o in [g.event, g.signal] {
        vm.root(o.into());
    }
    event::refuse_if_sent(vm, event);
    let reason = match reason {
        Some(v) => v,
        None => dom_error(vm, "AbortError", "The navigation was given up.").value(),
    };
    vm.root(reason);
    let transition = nav(vm).transition;
    let promised = g.promised.map(|p| [p.committed, p.finished]);
    for p in promised.into_iter().flatten() {
        vm.root(p.into());
    }
    abort::signal_abort(vm, g.signal, reason)?;
    for p in promised.into_iter().flatten() {
        reject(vm, p, reason);
    }
    if let Some(object) = own(vm) {
        let place = vm.place_of(reason);
        let place = place.map(|p| (p.name, p.line, p.column));
        // The program itself has refused it, on behalf of this page.
        let here = (crate::handler::page_url(vm), 0, 0);
        let (file, line, column) = place.unwrap_or(here);
        let text = vm.describe(reason);
        let (text, file) = (vm.new_str(&text), vm.new_str(&file));
        vm.root(text);
        vm.root(file);
        let fields = [
            ("message", text),
            ("filename", file),
            ("lineno", Value::from_u32(line)),
            ("colno", Value::from_u32(column)),
            ("error", reason),
        ];
        let e = event::trusted(vm, &event::ERROR_EVENT, "navigateerror", QUIET, &fields);
        event::dispatch(vm, Target::Obj(object), e)?;
    }
    if let Some(t) = transition {
        let t_data = streams::of::<Transition>(vm, t);
        for p in [t_data.committed, t_data.finished] {
            reject(vm, p, reason);
        }
        nav(vm).transition.take_if(|o| *o == t);
    }
    Ok(())
}
fn reject(vm: &mut Vm, p: Obj, reason: Value) {
    if streams::is_pending(vm, p) {
        vm.reject_promise(p, reason);
    }
}

// ---- `navigation` ----

struct Navigation;
struct Shown(Rc<Entry>);
struct Controller(Obj);
struct Destination {
    url: String,
    entry: Option<Rc<Entry>>,
    stays: bool,
    state: Kept,
}
crate::idl::plain_data!(Navigation, Shown, Destination);
macro_rules! traced {
    ($($t:ty: $this:ident $m:ident $trace:expr;)*) => {$(
        impl HostData for $t {
            fn as_any(&self) -> &dyn Any {
                self
            }
            fn as_any_mut(&mut self) -> &mut dyn Any {
                self
            }
            fn trace(&$this, $m: &mut Marker) {
                $trace
            }
        }
    )*};
}
traced! {
    Controller: self m m.object(self.0);
    Activation: self m {
        m.object(self.entry);
        if let Some(o) = self.from {
            m.object(o);
        }
    };
    Transition: self m {
        for o in [self.from, self.to, self.committed, self.finished] {
            m.object(o);
        }
    };
}

fn as_its_window<T>(vm: &mut Vm, c: &Call, run: impl FnOnce(&mut Vm) -> T) -> T {
    let r = c.this.as_object().map_or(vm.realm(), |o| vm.realm_of(o));
    vm.in_realm(r, run)
}
/// A member of `navigation`, run as the window it belongs to.
macro_rules! of_window {
    ($run:expr) => {
        |vm, c| {
            if vm.host_data::<Navigation>(c.this).is_none() {
                return illegal_this(vm);
            }
            for_owner(vm, c, $run)
        }
    };
}
pub static NAVIGATION: Interface = Interface {
    name: "Navigation",
    parent: Some(&EVENT_TARGET),
    attrs: &[
        ro(
            "currentEntry",
            of_window!(|vm, _| Ok(match current(vm) {
                Some(e) => shown(vm, &e).into(),
                None => Value::NULL,
            })),
        ),
        ro(
            "transition",
            of_window!(|vm, _| Ok(nav(vm).transition.map_or(Value::NULL, Value::from))),
        ),
        ro(
            "activation",
            of_window!(|vm, _| Ok(activation(vm).map_or(Value::NULL, Value::from))),
        ),
        ro(
            "canGoBack",
            of_window!(|vm, _| Ok(Value::bool(places(vm).is_some_and(|p| p.1 > 0)))),
        ),
        ro(
            "canGoForward",
            of_window!(|vm, _| {
                let more = places(vm).is_some_and(|p| p.1 + 1 < p.0.len());
                Ok(Value::bool(more))
            }),
        ),
        on("onnavigate"),
        on("onnavigatesuccess"),
        on("onnavigateerror"),
        on("oncurrententrychange"),
    ],
    methods: &[
        op(
            "entries",
            0,
            of_window!(|vm, _| {
                let all = places(vm).map(|p| p.0).unwrap_or_default();
                let all = all.iter().map(|e| shown(vm, e).into()).collect();
                Ok(vm.new_array(all).into())
            }),
        ),
        op("updateCurrentEntry", 1, of_window!(update)),
        op("navigate", 1, of_window!(navigate)),
        op("reload", 0, of_window!(reload)),
        op("traverseTo", 1, of_window!(traverse)).with(0),
        op("back", 0, of_window!(traverse)).with(1),
        op("forward", 0, of_window!(traverse)).with(2),
    ],
    ..INTERFACE
};
fn update(vm: &mut Vm, c: &Call) -> Res<Value> {
    let options = c.arg(vm, 0);
    let Some(state) = member(vm, options, "state")? else {
        return Err(vm.type_error("The member 'state' is missing."));
    };
    let Some(now) = current(vm) else {
        return Err(not_shown(vm));
    };
    let state = write_state(vm, Some(state))?;
    *now.state.borrow_mut() = state;
    let from = shown(vm, &now);
    let object = own(vm).expect("a script has it");
    tell_change(vm, object, Value::NULL, from)?;
    Ok(Value::UNDEFINED)
}
fn not_shown(vm: &mut Vm) -> Throw {
    dom_error(vm, "InvalidStateError", "The page is not shown any more.")
}
/// What the methods that go somewhere give.
fn result(vm: &mut Vm, committed: Obj, finished: Obj) -> Value {
    let o = vm.new_object();
    vm.root(o.into());
    for (name, p) in [("committed", committed), ("finished", finished)] {
        let key = vm.intern(name);
        vm.put_new(o, key, p.into(), kobo_js::shape::attr::ALL);
    }
    o.into()
}
/// Runs what may find that it cannot go anywhere. Both promises say so then.
fn attempt(vm: &mut Vm, run: impl FnOnce(&mut Vm) -> Res<(Obj, Obj)>) -> Res<Value> {
    let r = run(vm);
    let (a, b) = match caught(r)? {
        Ok(both) => both,
        Err(why) => {
            vm.root(why);
            (rejected(vm, why), rejected(vm, why))
        }
    };
    Ok(result(vm, a, b))
}
fn promise(vm: &mut Vm, info: Option<Value>, state: Kept) -> Promised {
    let (committed, finished) = (vm.new_promise(), vm.new_promise());
    vm.root(committed.into());
    vm.root(finished.into());
    mark_handled(vm, finished);
    Promised {
        key: String::new(),
        push: false,
        info: info.unwrap_or(Value::UNDEFINED),
        state,
        committed,
        finished,
        entry: None,
    }
}
fn is_shown(vm: &mut Vm) -> bool {
    let p = page(vm);
    crate::frame::is_live(p, p.realm)
}
/// Whether the page may still go somewhere: it is shown, and not just hearing
/// that it is being left.
fn may_begin(vm: &mut Vm) -> bool {
    let is_shown = is_shown(vm);
    let p = page(vm);
    is_shown && !crate::frame::is_leaving(p, p.realm)
}
/// Begins what `navigate()` and `reload()` ask for.
fn begin_with(vm: &mut Vm, p: Promised, go: impl FnOnce(&mut Vm) -> Res<()>) -> Res<(Obj, Obj)> {
    let both = (p.committed, p.finished);
    let known = current(vm).is_some();
    nav(vm).next = Some(p);
    let r = go(vm);
    let left = nav(vm).next.take();
    r?;
    if left.is_some() && known {
        return Err(dom_error(vm, "AbortError", "The page cannot go there."));
    }
    Ok(both)
}
fn navigate(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (v, options) = (c.arg(vm, 0), c.arg(vm, 1));
    let address = conv::usv(vm, v)?;
    let info = member(vm, options, "info")?;
    let history = member(vm, options, "history")?;
    let history = way(vm, history)?;
    let state = member(vm, options, "state")?;
    attempt(vm, |vm| {
        let Some(url) = crate::url_class::found(vm, &address) else {
            return Err(dom_error(vm, "SyntaxError", "That is not an address."));
        };
        let is_script = url.starts_with("javascript:");
        if is_script || history == Some(false) && current(vm).is_none() {
            let why = "Nothing can be put behind this page.";
            return Err(dom_error(vm, "NotSupportedError", why));
        }
        let state = write_state(vm, state)?;
        if !may_begin(vm) {
            return Err(not_shown(vm));
        }
        let mut p = promise(vm, info, state);
        p.push = history == Some(false);
        begin_with(vm, p, |vm| {
            location::go_from(vm, &url, history == Some(true))
        })
    })
}
/// `history` of the options: whether the address takes the place of the one
/// that is there. `None` leaves that open.
fn way(vm: &mut Vm, v: Option<Value>) -> Res<Option<bool>> {
    let Some(v) = v else {
        return Ok(None);
    };
    match &*vm.to_text(v)? {
        "auto" => Ok(None),
        "push" => Ok(Some(false)),
        "replace" => Ok(Some(true)),
        _ => Err(vm.type_error("The value of 'history' is none of those there are.")),
    }
}
fn reload(vm: &mut Vm, c: &Call) -> Res<Value> {
    let options = c.arg(vm, 0);
    let info = member(vm, options, "info")?;
    let state = member(vm, options, "state")?;
    attempt(vm, |vm| {
        let state = match state {
            Some(_) => write_state(vm, state)?,
            None => current(vm).and_then(|e| e.state.borrow().clone()),
        };
        if !may_begin(vm) {
            return Err(not_shown(vm));
        }
        let p = promise(vm, info, state);
        begin_with(vm, p, location::reload)
    })
}
fn traverse(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (key, options) = match c.data {
        0 => {
            let v = c.arg(vm, 0);
            (Some(vm.to_text(v)?.to_string()), c.arg(vm, 1))
        }
        _ => (None, c.arg(vm, 0)),
    };
    let info = member(vm, options, "info")?;
    attempt(vm, |vm| {
        let places = places(vm).filter(|_| may_begin(vm));
        let Some((all, at)) = places else {
            return Err(not_shown(vm));
        };
        let to = match (c.data, &key) {
            (1, _) => at.checked_sub(1),
            (2, _) => Some(at + 1),
            (_, key) => all.iter().position(|e| Some(&e.key) == key.as_ref()),
        };
        let Some(e) = to.and_then(|i| all.get(i)) else {
            let why = "There is no such place in the history.";
            return Err(dom_error(vm, "InvalidStateError", why));
        };
        if to == Some(at) {
            let o = shown(vm, e).into();
            return Ok((resolved(vm, o), resolved(vm, o)));
        }
        if let Some(p) = nav(vm).coming.iter().find(|p| p.key == e.key) {
            return Ok((p.committed, p.finished));
        }
        let mut p = promise(vm, info, None);
        p.key.clone_from(&e.key);
        let both = (p.committed, p.finished);
        nav(vm).coming.push(p);
        // One that is asked for while the page hears of another move comes after
        // everybody has heard how that one went.
        let waits = nav(vm).going.is_some();
        let key = vm.new_str(&e.key);
        let mut run: fn(&mut Vm, Value) -> Res<()> = step;
        if waits {
            run = |vm, key| {
                crate::task::queue(vm, step, key);
                Ok(())
            };
        }
        crate::task::queue(vm, run, key);
        Ok(both)
    })
}
/// Takes a step that a script has asked for.
fn step(vm: &mut Vm, key: Value) -> Res<()> {
    let key = vm.to_text(key)?.to_string();
    let to = location::places(vm).and_then(|(all, _)| {
        let mut all = all.into_iter();
        all.find(|p| location::entry_of(p).key == key)
    });
    let allowed = match to {
        Some(to) => location::go_to_place(vm, &to)?,
        None => true,
    };
    // It was never taken: the place is gone, a window around this one did not
    // want to go, or it is not for this one to say.
    let coming = &mut nav(vm).coming;
    if let Some(i) = coming.iter().position(|p| p.key == key) {
        let p = coming.remove(i);
        vm.root(p.committed.into());
        vm.root(p.finished.into());
        let why = match allowed {
            true => dom_error(vm, "AbortError", "The step was given up."),
            false => crate::across::refused(vm),
        };
        let why = why.value();
        vm.root(why);
        reject(vm, p.committed, why);
        reject(vm, p.finished, why);
    }
    Ok(())
}

// ---- What it gives ----

fn entry_in(vm: &mut Vm, c: &Call) -> Res<Rc<Entry>> {
    match vm.host_data::<Shown>(c.this) {
        Some(e) => Ok(e.0.clone()),
        None => illegal_this(vm),
    }
}
pub static NAVIGATION_HISTORY_ENTRY: Interface = Interface {
    name: "NavigationHistoryEntry",
    parent: Some(&EVENT_TARGET),
    attrs: &[
        ro("url", entry_word).with(0),
        ro("key", entry_word).with(1),
        ro("id", entry_word).with(2),
        ro("index", |vm, c| {
            let e = entry_in(vm, c)?;
            as_its_window(vm, c, |vm| {
                let i = if is_shown(vm) { index_of(vm, &e) } else { -1 };
                Ok(Value::int(i))
            })
        }),
        ro("sameDocument", |vm, c| {
            let e = entry_in(vm, c)?;
            as_its_window(vm, c, |vm| {
                let same = is_shown(vm) && location::number(vm) == e.by.get();
                Ok(Value::bool(same))
            })
        }),
        on("ondispose"),
    ],
    methods: &[op("getState", 0, |vm, c| {
        let e = entry_in(vm, c)?;
        let state = e.state.borrow().clone();
        read_state(vm, &state)
    })],
    ..INTERFACE
};
fn entry_word(vm: &mut Vm, c: &Call) -> Res<Value> {
    let e = entry_in(vm, c)?;
    let which = c.data;
    as_its_window(vm, c, |vm| {
        let is_shown = is_shown(vm);
        Ok(match which {
            _ if !is_shown => vm.new_str(""),
            0 if is_secret(vm, &e) => Value::NULL,
            0 => vm.new_str(&e.url),
            1 => vm.new_str(&e.key),
            _ => vm.new_str(&e.id),
        })
    })
}
/// Whether the document at a place does not want its address to be told, which
/// goes for the pages that follow it in the window as well.
fn is_secret(vm: &mut Vm, e: &Entry) -> bool {
    let by = e.by.get();
    location::number(vm) != by && location::is_secret(vm, by)
}
fn destination_word(vm: &mut Vm, c: &Call) -> Res<Value> {
    let Some(d) = vm.host_data::<Destination>(c.this) else {
        return illegal_this(vm);
    };
    let s = match (c.data, &d.entry) {
        (0, _) => &d.url,
        (1, Some(e)) => &e.key,
        (2, Some(e)) => &e.id,
        _ => "",
    };
    let s = s.to_string();
    let which = c.data;
    as_its_window(vm, c, |vm| {
        // Where it leads is still known when the window has gone, but it is no
        // place in any history then.
        let is_known = which == 0 || is_shown(vm);
        Ok(vm.new_str(if is_known { &s } else { "" }))
    })
}
pub static NAVIGATION_DESTINATION: Interface = Interface {
    name: "NavigationDestination",
    attrs: &[
        ro("url", destination_word).with(0),
        ro("key", destination_word).with(1),
        ro("id", destination_word).with(2),
        ro("index", |vm, c| {
            let Some(d) = vm.host_data::<Destination>(c.this) else {
                return illegal_this(vm);
            };
            let entry = d.entry.clone();
            as_its_window(vm, c, |vm| {
                Ok(Value::int(entry.map_or(-1, |e| index_of(vm, &e))))
            })
        }),
        ro("sameDocument", |vm, c| {
            match vm.host_data::<Destination>(c.this) {
                Some(d) => Ok(Value::bool(d.stays)),
                None => illegal_this(vm),
            }
        }),
    ],
    methods: &[op("getState", 0, |vm, c| {
        let Some(d) = vm.host_data::<Destination>(c.this) else {
            return illegal_this(vm);
        };
        let state = d.state.clone();
        read_state(vm, &state)
    })],
    ..INTERFACE
};
fn transition_part(vm: &mut Vm, c: &Call) -> Res<Value> {
    let Some(t) = vm.host_data::<Transition>(c.this) else {
        return illegal_this(vm);
    };
    let kind = t.kind;
    Ok(match c.data {
        1 => t.from.into(),
        2 => t.to.into(),
        3 => t.committed.into(),
        4 => t.finished.into(),
        _ => vm.new_str(kind.word()),
    })
}
pub static NAVIGATION_TRANSITION: Interface = Interface {
    name: "NavigationTransition",
    attrs: &[
        ro("navigationType", transition_part).with(0),
        ro("from", transition_part).with(1),
        ro("to", transition_part).with(2),
        ro("committed", transition_part).with(3),
        ro("finished", transition_part).with(4),
    ],
    ..INTERFACE
};
/// How the document came to be shown. What lay before the page itself only the
/// program knows, so that always counts as gone to from somewhere unknown.
pub static NAVIGATION_ACTIVATION: Interface = Interface {
    name: "NavigationActivation",
    attrs: &[
        ro("from", activation_part).with(0),
        ro("entry", activation_part).with(1),
        ro("navigationType", activation_part).with(2),
    ],
    ..INTERFACE
};
fn activation_part(vm: &mut Vm, c: &Call) -> Res<Value> {
    let Some(a) = vm.host_data::<Activation>(c.this) else {
        return illegal_this(vm);
    };
    let kind = a.kind;
    Ok(match c.data {
        0 => a.from.map_or(Value::NULL, Value::from),
        1 => a.entry.into(),
        _ => vm.new_str(kind.word()),
    })
}

// ---- `NavigateEvent` ----

/// What `NavigateEvent` can do besides telling of a move.
pub static EVENT_METHODS: &[crate::idl::Method] = &[
    op("intercept", 0, intercept),
    op("scroll", 0, |vm, c| {
        let e = checked(vm, c.this)?;
        let view = going_for(vm, e).filter(|g| g.phase == Phase::Made);
        let Some(view) = view.map(|g| {
            g.phase = Phase::Scrolled;
            g.view()
        }) else {
            return Err(too_late(vm));
        };
        scroll_now(vm, view)?;
        Ok(Value::UNDEFINED)
    }),
];
fn too_late(vm: &mut Vm) -> Throw {
    let why = "The move has come too far, or not far enough, for that.";
    dom_error(vm, "InvalidStateError", why)
}
/// The event itself, if a script may still do something about it.
fn checked(vm: &mut Vm, v: Value) -> Res<Obj> {
    if !conv::is_a(vm, v, "NavigateEvent") {
        return illegal_this(vm);
    }
    let e = v.as_object().expect("just looked");
    if !is_shown(vm) {
        return Err(not_shown(vm));
    }
    if !event::data(vm, e).trusted {
        let why = "A script has made this event itself.";
        return Err(dom_error(vm, "SecurityError", why));
    }
    if event::data(vm, e).canceled {
        return Err(too_late(vm));
    }
    Ok(e)
}
fn choice(vm: &mut Vm, options: Value, name: &str) -> Res<Option<bool>> {
    let Some(v) = member(vm, options, name)? else {
        return Ok(None);
    };
    match &*vm.to_text(v)? {
        "manual" => Ok(Some(true)),
        "after-transition" => Ok(Some(false)),
        _ => Err(vm.type_error(&format!(
            "The value of '{name}' is none of those there are."
        ))),
    }
}
fn function(vm: &mut Vm, options: Value, name: &str) -> Res<Option<Value>> {
    match member(vm, options, name)? {
        Some(f) => conv::callback(vm, f).map(Some),
        None => Ok(None),
    }
}
fn intercept(vm: &mut Vm, c: &Call) -> Res<Value> {
    if !conv::is_a(vm, c.this, "NavigateEvent") {
        return illegal_this(vm);
    }
    let options = c.arg(vm, 0);
    let focus = choice(vm, options, "focusReset")?;
    let after = function(vm, options, "handler")?;
    let before = function(vm, options, "precommitHandler")?;
    let scroll = choice(vm, options, "scroll")?;
    let e = checked(vm, c.this)?;
    if crate::kinds::field_of(vm, e, "canIntercept") != Some(Value::TRUE) {
        let why = "The page cannot take this address over.";
        return Err(dom_error(vm, "SecurityError", why));
    }
    let cancelable = event::data(vm, e).cancelable;
    if !event::is_sent(vm, e) || before.is_some() && !cancelable {
        return Err(too_late(vm));
    }
    let Some(g) = going_for(vm, e) else {
        return Err(too_late(vm));
    };
    g.phase = Phase::Taken;
    g.before.extend(before);
    g.after.extend(after);
    g.keeps_focus = focus.unwrap_or(g.keeps_focus);
    g.keeps_scroll = scroll.unwrap_or(g.keeps_scroll);
    Ok(Value::UNDEFINED)
}
pub static NAVIGATION_PRECOMMIT_CONTROLLER: Interface = Interface {
    name: "NavigationPrecommitController",
    methods: &[
        op("redirect", 1, redirect),
        op("addHandler", 1, |vm, c| {
            let e = controlled(vm, c)?;
            let f = c.arg(vm, 0);
            let f = conv::callback(vm, f)?;
            taken(vm, e)?.after.push(f);
            Ok(Value::UNDEFINED)
        }),
    ],
    ..INTERFACE
};
fn controlled(vm: &mut Vm, c: &Call) -> Res<Obj> {
    match vm.host_data::<Controller>(c.this) {
        Some(e) => Ok(e.0),
        None => illegal_this(vm),
    }
}
/// The move of an event that is taken over, but not yet made.
fn taken(vm: &mut Vm, e: Obj) -> Res<&mut Going> {
    checked(vm, e.into())?;
    if going_for(vm, e).is_none_or(|g| g.phase != Phase::Taken) {
        return Err(too_late(vm));
    }
    Ok(going_for(vm, e).expect("just looked"))
}
fn redirect(vm: &mut Vm, c: &Call) -> Res<Value> {
    let e = controlled(vm, c)?;
    let (v, options) = (c.arg(vm, 0), c.arg(vm, 1));
    let address = conv::usv(vm, v)?;
    let info = member(vm, options, "info")?;
    let history = member(vm, options, "history")?;
    let history = way(vm, history)?;
    let state = member(vm, options, "state")?;
    let kind = taken(vm, e)?.kind;
    if !matches!(kind, Kind::Push | Kind::Replace) {
        return Err(too_late(vm));
    }
    let Some(url) = crate::url_class::found(vm, &address) else {
        return Err(dom_error(vm, "SyntaxError", "That is not an address."));
    };
    let here = Url::parse(&crate::handler::page_url(vm), None);
    let there = Url::parse(&url, None);
    let may = here
        .zip(there)
        .is_some_and(|(a, b)| location::may_become(&a, &b));
    if !may {
        let why = "The page cannot take this address.";
        return Err(dom_error(vm, "SecurityError", why));
    }
    let kind = history.map_or(kind, Kind::of);
    let gives_state = state.is_some();
    let state = write_state(vm, state)?;
    let word = vm.new_str(kind.word());
    event::set_field(vm, e, "navigationType", word);
    if let Some(info) = info {
        event::set_field(vm, e, "info", info);
    }
    let g = taken(vm, e)?;
    g.kind = kind;
    g.url.clone_from(&url);
    let destination = g.destination;
    // It is kept for a move that `navigate()` has begun and for no other.
    if gives_state && g.promised.is_some() {
        g.kept.clone_from(&state);
    }
    let d = streams::of::<Destination>(vm, destination);
    d.url = url;
    if gives_state {
        d.state = state;
    }
    Ok(Value::UNDEFINED)
}

// ---- Where it is found ----

static WINDOW_ATTRS: &[Attr] = &[ro("navigation", |vm, c| for_owner(vm, c, the_one)).replaceable()];
fn the_one(vm: &mut Vm, _: &Call) -> Res<Value> {
    if let Some(o) = own(vm) {
        return Ok(o.into());
    }
    let o = new_object(vm, &NAVIGATION, Navigation);
    nav(vm).object = Some(o);
    page(vm).part::<Causes>().used = true;
    activation(vm);
    Ok(o.into())
}
/// `navigation.activation` of the running window. The empty page that a frame
/// begins with has none, though the window may go on to serve another page.
fn activation(vm: &mut Vm) -> Option<Obj> {
    if let Some(a) = nav(vm).activation {
        return Some(a);
    }
    let now = current(vm)?;
    let (from, to, kind) = location::came_from(vm);
    let entry = shown(vm, &to.unwrap_or(now));
    let from = from.map(|e| shown(vm, &e));
    let a = new_object(vm, &NAVIGATION_ACTIVATION, Activation { from, entry, kind });
    nav(vm).activation = Some(a);
    Some(a)
}
/// The running window shows its page again, which was kept when another one
/// came. It has come from somewhere else this time, and what has been gone to
/// since may have taken the place of what it knew.
pub fn came_back(vm: &mut Vm) -> Res<()> {
    if own(vm).is_none() {
        return Ok(());
    }
    let is_inside = page(vm).realm != MAIN && {
        let p = page(vm);
        crate::frame::frame_at(p, p.realm).is_some_and(|n| crate::frame::is_inside(p, n))
    };
    if !is_inside {
        nav(vm).activation = None;
        activation(vm);
    }
    tell_lost(vm)
}
/// What the running window hears of the page that is about to take its place:
/// how it comes and which place in the history it gets.
pub fn next_page(vm: &mut Vm, kind: Kind, url: &str) -> Option<Obj> {
    let now = current(vm)?;
    let entry = match kind {
        Kind::Reload => now.clone(),
        Kind::Traverse => location::entry_of(&location::goal_of(vm)?),
        Kind::Replace => Entry::new(Some(now.key.clone()), url, 0),
        Kind::Push => Entry::new(None, url, 0),
    };
    let from = shown(vm, &now);
    vm.root(from.into());
    let entry = match kind {
        // It is no place of this window yet, and never one that it can go to.
        Kind::Push | Kind::Replace => new_object(vm, &NAVIGATION_HISTORY_ENTRY, Shown(entry)),
        _ => shown(vm, &entry),
    };
    vm.root(entry.into());
    let a = Activation {
        from: Some(from),
        entry,
        kind,
    };
    Some(new_object(vm, &NAVIGATION_ACTIVATION, a))
}
pub fn install(vm: &mut Vm) {
    for i in [
        &NAVIGATION,
        &NAVIGATION_HISTORY_ENTRY,
        &NAVIGATION_DESTINATION,
        &NAVIGATION_TRANSITION,
        &NAVIGATION_ACTIVATION,
        &NAVIGATION_PRECOMMIT_CONTROLLER,
    ] {
        crate::idl::install(vm, i);
    }
    let g = vm.global;
    crate::idl::members(vm, g, WINDOW_ATTRS, &[]);
}

#[cfg(test)]
mod tests;
