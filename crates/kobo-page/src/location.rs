//! `location`, `history` and `navigator`.

pub mod passage;

use crate::as_owner;
use crate::ask::{ask, Ask, Navigation};
use crate::boxes::glide::Pace;
use crate::boxes::scroll::{Pane, Rest};
use crate::cloning::Message;
use crate::conv;
use crate::error::dom_error;
use crate::event::{Target, HASH_CHANGE_EVENT, POP_STATE_EVENT, QUIET};
use crate::frame::Stand;
use crate::idl::{self, need, op, ro, rw, Attr, Interface, Method, INTERFACE};
use crate::navigation::{self, Entry, Kind, Move};
use crate::page::{page, Part};
use crate::shell::shell;
use crate::url::Url;
use crate::windows::{caller, may_look, Origin, MAIN};
use kobo_dom::{local_name, NodeId, Text};
use kobo_js::atom::sym;
use kobo_js::heap::flag;
use kobo_js::shape::attr;
use kobo_js::vm::NativeFn;
use kobo_js::{Call, Marker, Obj, RealmId, Res, Value, Vm};
use std::any::Any;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

pub static LOCATION: Interface = Interface {
    name: "Location",
    ..INTERFACE
};
pub static HISTORY: Interface = Interface {
    name: "History",
    attrs: &[
        ro("length", as_owner!(length)),
        rw(
            "scrollRestoration",
            as_owner!(scroll_restoration),
            as_owner!(set_scroll_restoration),
        ),
        ro("state", as_owner!(state)),
    ],
    methods: &[
        op("go", 0, as_owner!(go)).with(0),
        op("back", 0, as_owner!(go)).with(1),
        op("forward", 0, as_owner!(go)).with(2),
        op("pushState", 2, as_owner!(change_state)).with(0),
        op("replaceState", 2, as_owner!(change_state)).with(1),
    ],
    ..INTERFACE
};
/// Whether the person has touched the page, which some things are only
/// allowed after.
pub static USER_ACTIVATION: Interface = Interface {
    name: "UserActivation",
    attrs: &[
        ro("hasBeenActive", |vm, c| {
            idl::this_single(vm, c, &USER_ACTIVATION)?;
            Ok(Value::bool(crate::ui::activation(page(vm)).0))
        }),
        ro("isActive", |vm, c| {
            idl::this_single(vm, c, &USER_ACTIVATION)?;
            Ok(Value::bool(crate::ui::activation(page(vm)).1))
        }),
    ],
    ..INTERFACE
};
pub static NAVIGATOR: Interface = Interface {
    name: "Navigator",
    attrs: &[
        ro("appCodeName", word).with(0),
        ro("appName", word).with(1),
        ro("appVersion", word).with(2),
        ro("platform", word).with(3),
        ro("product", word).with(4),
        ro("productSub", word).with(5),
        ro("userAgent", word).with(6),
        ro("vendor", word).with(7),
        ro("vendorSub", word).with(8),
        ro("language", word).with(9),
        ro("languages", languages),
        ro("onLine", |vm, c| {
            this_navigator(vm, c)?;
            Ok(Value::bool(page(vm).options.online))
        }),
        ro("userActivation", |vm, c| {
            idl::this_single(vm, c, &NAVIGATOR)?;
            let o = c.this.as_object().expect("just looked");
            let slot = page(vm).slots.slot_d;
            idl::same(vm, o, slot, |vm| {
                Ok(idl::single(vm, &USER_ACTIVATION).into())
            })
        }),
        ro("cookieEnabled", |vm, c| {
            idl::this_single(vm, c, &NAVIGATOR)?;
            Ok(Value::TRUE)
        }),
        ro("plugins", plugins).with(0),
        ro("mimeTypes", plugins).with(1),
        ro("pdfViewerEnabled", nothing),
        ro("webdriver", nothing),
        ro("hardwareConcurrency", |vm, c| {
            this_navigator(vm, c)?;
            Ok(Value::int(1))
        }),
        ro("maxTouchPoints", |vm, c| {
            idl::this_single(vm, c, &NAVIGATOR)?;
            Ok(Value::int(i32::from(!page(vm).options.desk)))
        }),
    ],
    methods: &[
        op("javaEnabled", 0, nothing),
        op("sendBeacon", 1, send_beacon),
    ],
    ..INTERFACE
};
/// There are no plug-ins; the lists of them are empty and always will be.
macro_rules! empty_lists {
    ($($id:ident $name:literal [$($method:literal $needs:literal),*])*) => {
        $(pub static $id: Interface = Interface {
            name: $name,
            attrs: &[ro("length", |vm, c| {
                idl::this_single(vm, c, &$id)?;
                Ok(Value::ZERO)
            })],
            methods: &[$(op($method, $needs, |vm, c| {
                idl::this_single(vm, c, &$id)?;
                need(vm, c, $needs)?;
                Ok(match $method {
                    "refresh" => Value::UNDEFINED,
                    _ => Value::NULL,
                })
            })),*],
            later: Some(crate::lists::iterable_values),
            ..INTERFACE
        };)*
    };
}
empty_lists! {
    PLUGIN_ARRAY "PluginArray" ["refresh" 0, "item" 1, "namedItem" 1]
    MIME_TYPE_ARRAY "MimeTypeArray" ["item" 1, "namedItem" 1]
}

/// Where a window is or was: what `pushState`, following a `#` and, in a frame,
/// going to another page add.
pub struct Place {
    url: String,
    state: Option<Message>,
    /// The number of the document it was shown by; see [`History::number`].
    by: u32,
    /// For an empty page in a frame.
    stand: Option<Stand>,
    /// How far the window was scrolled when it left this place.
    scroll: Option<(f64, f64)>,
    /// The page sees to that itself: `history.scrollRestoration`.
    is_manual: bool,
    /// How scripts know it, once one has asked.
    entry: Option<Rc<Entry>>,
}
pub type SharedPlace = Rc<RefCell<Place>>;
fn weigh_place(p: &SharedPlace) -> usize {
    let p = p.borrow();
    200 + p.url.len() + p.state.as_ref().map_or(0, Message::weigh)
}
/// `None` for the page itself, or the frame.
type Who = Option<NodeId>;
/// The history of the page and all its frames, which is one. Each step took
/// one of them from a place to another.
#[derive(Default)]
struct Steps {
    list: Vec<(Who, SharedPlace, SharedPlace)>,
    /// How many of them led to where everything is now.
    at: usize,
    /// How many there have been in all.
    pushed: u32,
    /// How many pages lie before and after this one.
    outside: (u32, u32),
}
/// The histories: `None` for that of the page itself, or the window of its own.
#[derive(Default)]
struct Histories {
    of: HashMap<Who, Steps>,
    now: HashMap<Who, SharedPlace>,
    /// How the document of a frame came there.
    came: HashMap<NodeId, Came>,
    /// Where a frame is going back to, or loading its page once more.
    coming: HashMap<NodeId, Kind>,
    /// The places that frames are going back to while their page is on its way.
    ways: HashMap<NodeId, Way>,
    documents: u32,
    /// Those documents that do not want others to know their address.
    secret: Vec<u32>,
}
/// How a document came into its window.
#[derive(Clone)]
pub struct Came {
    /// The place before it, as far as the page may know of that.
    pub from: Option<Rc<Entry>>,
    pub kind: Kind,
    /// The place that it was brought to.
    to: Option<SharedPlace>,
}
/// A step through the history that waits for a page.
struct Way {
    goal: SharedPlace,
    /// Where all of the history was before, and where it is with that page.
    was: usize,
    at: usize,
}
impl Part for Histories {
    fn weigh(&self) -> usize {
        let steps = self.of.values().flat_map(|s| &s.list);
        steps.map(|s| weigh_place(&s.1)).sum()
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}
/// What `history` of one window is told apart by.
#[derive(Default)]
pub struct History {
    /// Counts the documents that windows have shown; 0 until it is asked for.
    number: u32,
    /// `history.state`, made from the place when it is asked for.
    state: Option<Value>,
    /// Since when its changes of address are counted, and how many there were.
    changes: Option<(Instant, u32)>,
    /// `location.ancestorOrigins`, with whether the window was gone then.
    above: Option<(bool, Obj)>,
}
impl Part for History {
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
        if let Some(v) = self.state {
            m.value(v);
        }
        if let Some((_, o)) = self.above {
            m.object(o);
        }
    }
}
/// So many times in so long may a page change its address or go somewhere in
/// the history. More than that nobody can have asked for, and it would keep the
/// program busy with nothing else.
const MOST_CHANGES: u32 = 200;
const CHANGES_IN: Duration = Duration::from_secs(10);
/// More entries than this and the oldest is forgotten.
const MOST_ENTRIES: usize = 100;

fn histories(vm: &mut Vm) -> &mut Histories {
    page(vm).part()
}
/// The history that a window takes part in.
fn steps(vm: &mut Vm, who: Who) -> &mut Steps {
    let whose = crate::frame::popup::top_of(page(vm), who);
    histories(vm).of.entry(whose).or_default()
}
fn history(vm: &mut Vm) -> &mut History {
    page(vm).part()
}
fn who(vm: &mut Vm) -> Who {
    let p = page(vm);
    crate::frame::frame_at(p, p.realm)
}
/// The number of the document that the running window shows.
pub fn number(vm: &mut Vm) -> u32 {
    if history(vm).number == 0 {
        let s = histories(vm);
        s.documents += 1;
        let n = s.documents;
        history(vm).number = n;
    }
    history(vm).number
}
/// Where the running window is.
fn place(vm: &mut Vm) -> SharedPlace {
    let who = who(vm);
    if let Some(p) = histories(vm).now.get(&who) {
        return p.clone();
    }
    let place = Rc::new(RefCell::new(Place {
        url: crate::handler::page_url(vm),
        state: None,
        by: number(vm),
        stand: who.and_then(|n| crate::frame::stands(page(vm), n)),
        scroll: None,
        is_manual: false,
        entry: None,
    }));
    histories(vm).now.insert(who, place.clone());
    place
}
fn set_url(vm: &mut Vm, url: &str) {
    let doc = page(vm).doc();
    let old = crate::windows::address(vm);
    crate::cookie_store::moves(vm, &old);
    if let Some(d) = page(vm).dom.document_mut(doc) {
        d.url = url.into();
    }
    page(vm).dom.gone_to.remove(&doc);
    // Another element may be the `:target` now.
    page(vm).states += 1;
    if vm.realm() == MAIN {
        ask(vm, Ask::Address(url.into()));
    }
}

/// Tells how many pages lie around this one, for `history.length`.
pub fn set_outside(vm: &mut Vm, before: u32, after: u32) {
    steps(vm, None).outside = (before, after);
}
/// How many steps the page has made within itself that lie behind where it is
/// now, and how many there are in all.
pub fn inside(vm: &mut Vm) -> (usize, usize) {
    let s = steps(vm, None);
    (s.at, s.list.len())
}
/// The addresses that the page had after each of its steps from one on to
/// another, for whoever hears of them only once they have all been made.
pub fn passed(vm: &mut Vm, from: usize, to: usize) -> Vec<String> {
    let s = steps(vm, None);
    let own = s.list.iter().enumerate().filter(|x| x.1 .0.is_none());
    let own: Vec<_> = own.map(|(k, x)| (k + 1, &x.1, &x.2)).collect();
    let at = |k: usize| {
        // A step of a frame leaves the address of the page as it is.
        let last = own.iter().rev().find(|x| x.0 <= k).map(|x| x.2);
        last.or(own.first().map(|x| x.1))
    };
    (from..to)
        .filter_map(|k| at(k).map(|p| p.borrow().url.clone()))
        .collect()
}
/// How scripts know a place.
pub fn entry_of(p: &SharedPlace) -> Rc<Entry> {
    let mut p = p.borrow_mut();
    let p = &mut *p;
    let made = || Entry::new(None, &p.url, p.by);
    p.entry.get_or_insert_with(made).clone()
}
/// The places that the running window has in the history, as far as they are
/// next to each other and of the same origin, and which of them it is at.
/// `None` for one that has shown nothing yet, or that is like no other.
pub fn places(vm: &mut Vm) -> Option<(Vec<SharedPlace>, usize)> {
    let own = who(vm);
    let p = page(vm);
    if own.is_some_and(|n| crate::frame::is_first(p, n))
        || matches!(p.origin, Origin::Opaque(_))
        || !crate::frame::is_live(p, p.realm)
    {
        return None;
    }
    let now = place(vm);
    let s = steps(vm, own);
    let mut all: Vec<SharedPlace> = Vec::new();
    for x in s.list.iter().filter(|x| x.0 == own && !is_empty_step(x)) {
        if all.is_empty() {
            all.push(x.1.clone());
        }
        all.push(x.2.clone());
    }
    let Some(at) = all.iter().position(|p| Rc::ptr_eq(p, &now)) else {
        return Some((vec![now], 0));
    };
    let (by, here) = (now.borrow().by, page(vm).origin.text().to_string());
    let same = |p: &&SharedPlace| p.borrow().by == by || origin_of(&p.borrow()) == here;
    let before = all[..at].iter().rev().take_while(same).count();
    let after = all[at..].iter().take_while(same).count();
    Some((all[at - before..at + after].to_vec(), before))
}
/// The origin of the page at a place. An empty one has it from another page.
fn origin_of(p: &Place) -> String {
    match &p.stand {
        Some(s) if p.url.starts_with("about:") => s.origin().text().into(),
        _ => Url::parse(&p.url, None).map_or_else(String::new, |u| u.origin()),
    }
}
/// How the document of the running window came there: from which place, as far
/// as it may know, to which one, and how.
pub fn came_from(vm: &mut Vm) -> (Option<Rc<Entry>>, Option<Rc<Entry>>, Kind) {
    let came = who(vm).and_then(|n| histories(vm).came.get(&n).cloned());
    match came {
        Some(c) => (c.from, c.to.as_ref().map(entry_of), c.kind),
        None => (None, None, Kind::Push),
    }
}
/// Whether two places of a window are next to each other, with nothing but
/// pages of the same origin in between.
fn are_near(s: &Steps, own: Who, a: &SharedPlace, b: &SharedPlace) -> bool {
    let origin = origin_of(&a.borrow());
    let mut all: Vec<&SharedPlace> = Vec::new();
    for x in s.list.iter().filter(|x| x.0 == own) {
        if all.is_empty() {
            all.push(&x.1);
        }
        all.push(&x.2);
    }
    let at = |p: &SharedPlace| all.iter().position(|x| Rc::ptr_eq(x, p));
    let (Some(i), Some(j)) = (at(a), at(b)) else {
        return false;
    };
    let between = &all[i.min(j)..=i.max(j)];
    between.iter().all(|p| origin_of(&p.borrow()) == origin)
}
/// A step that leads nowhere any more: the frame that took it went with the
/// page it was in. It still counts, as the other pages behind it do not move.
fn is_empty_step(x: &(Who, SharedPlace, SharedPlace)) -> bool {
    Rc::ptr_eq(&x.1, &x.2)
}
/// How many steps through the history lead the running window to a place.
fn steps_to(vm: &mut Vm, to: &SharedPlace) -> Option<i32> {
    let own = who(vm);
    let now = place(vm);
    let s = steps(vm, own);
    let mut at = s
        .list
        .iter()
        .find(|x| x.0 == own)
        .map_or(now, |x| x.1.clone());
    let mut best: Option<i32> = None;
    for i in 0..=s.list.len() {
        if let Some(x) = i.checked_sub(1).map(|i| &s.list[i]).filter(|x| x.0 == own) {
            at = x.2.clone();
        }
        let by = i as i32 - s.at as i32;
        if Rc::ptr_eq(&at, to) && best.is_none_or(|b| by.abs() < b.abs()) {
            best = Some(by);
        }
    }
    best
}
/// Has the running window go to one of its places, as a script wants. False
/// when that is not for this window to say.
pub fn go_to_place(vm: &mut Vm, to: &SharedPlace) -> Res<bool> {
    match steps_to(vm, to) {
        Some(by) => Ok(travel_as(vm, by, Asked::Script)?.is_some()),
        None => Ok(true),
    }
}
/// The same when its scripts have been asked about it already.
pub fn go_back_to(vm: &mut Vm, to: &SharedPlace) -> Res<()> {
    match steps_to(vm, to) {
        Some(by) => travel_as(vm, by, Asked::Already).map(|_| ()),
        None => Ok(()),
    }
}
/// Who wants a step through the history.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Asked {
    Person,
    Script,
    /// The scripts have had their say.
    Already,
}
/// Goes back or forward within the page. What is left over of `by` leads out
/// of it; zero when it does not.
pub fn travel(vm: &mut Vm, by: i32) -> Res<i32> {
    Ok(travel_as(vm, by, Asked::Person)?.unwrap_or(0))
}
/// `None` when the window may not go there.
fn travel_as(vm: &mut Vm, by: i32, asked: Asked) -> Res<Option<i32>> {
    let from = vm.realm();
    let own = who(vm);
    let s = steps(vm, own);
    let last = s.list.len() as i64;
    let to = s.at as i64 + i64::from(by);
    if to < 0 || to > last {
        return Ok(Some((if to < 0 { to } else { to - last }) as i32));
    }
    let mut to = to as usize;
    if asked == Asked::Person {
        // Somebody who goes back wants to see something else.
        let is_empty = |a: usize, b: usize| a < b && s.list[a..b].iter().all(is_empty_step);
        while by < 0 && is_empty(to, s.at) {
            match to.checked_sub(1) {
                Some(next) => to = next,
                None => return Ok(Some(-1)),
            }
        }
        while by > 0 && is_empty(s.at, to) {
            if to == s.list.len() {
                return Ok(Some(1));
            }
            to += 1;
        }
    }
    let was = s.at;
    // Each window goes once, to where the last of its steps leads.
    let mut goals: Vec<(Who, SharedPlace)> = Vec::new();
    let mut note = |who: Who, p: &SharedPlace| {
        goals.retain(|g| g.0 != who);
        goals.push((who, p.clone()));
    };
    if to < s.at {
        let all = s.list[to..s.at].iter().rev();
        all.filter(|x| !is_empty_step(x))
            .for_each(|x| note(x.0, &x.1));
    } else {
        let all = s.list[s.at..to].iter();
        all.filter(|x| !is_empty_step(x))
            .for_each(|x| note(x.0, &x.2));
    }
    // A page in a sandbox does not get to move those around it.
    let p = page(vm);
    if goals.iter().any(|g| !crate::frame::may_step(p, from, g.0)) {
        return Ok(None);
    }
    // Only the page itself can refuse, so it is asked before its frames.
    goals.sort_by_key(|g| g.0.is_some());
    if asked != Asked::Already {
        let was = (steps(vm, own).at, last);
        // Whether a page may be left comes before where it is to go.
        for (who, goal) in &goals {
            let Some(n) = *who else { continue };
            let Some(r) = crate::frame::realm_in(page(vm), n) else {
                continue;
            };
            if vm.in_realm(r, number) != goal.borrow().by {
                crate::frame::ask_first(vm, n);
            }
        }
        for (who, goal) in &goals {
            if !may_leave(vm, *who, goal, asked == Asked::Person)? {
                return Ok(Some(0));
            }
        }
        // A script has gone somewhere else meanwhile.
        let s = steps(vm, own);
        if (s.at, s.list.len() as i64) != was {
            return Ok(Some(0));
        }
    }
    steps(vm, own).at = to;
    for (who, goal) in goals {
        let r = match who {
            None => MAIN,
            Some(n) => match crate::frame::ensure(vm, n) {
                Some(r) => r,
                None => continue,
            },
        };
        let now = histories(vm).now.get(&who).cloned();
        let by = goal.borrow().by;
        let is_there = by == 0 || vm.in_realm(r, number) == by;
        if is_there && now.is_some_and(|p| Rc::ptr_eq(&p, &goal)) {
            // It was on its way elsewhere, and stays after all.
            if let Some(n) = who {
                crate::frame::give_up(vm, n);
                give_up_way(vm, n, false);
            }
            continue;
        }
        if let (false, Some(n)) = (is_there && by != 0, who) {
            // The page that is there stays where it is until the other comes.
            vm.in_realm(r, leaves);
            crate::frame::give_up(vm, n);
            let (url, stand, by) = {
                let goal = goal.borrow();
                (goal.url.clone(), goal.stand.clone(), goal.by)
            };
            let s = histories(vm);
            let was = s.ways.get(&n).map_or(was, |w| w.was);
            s.ways.insert(n, Way { goal, was, at: to });
            s.coming.insert(n, Kind::Traverse);
            crate::frame::show_again(vm, n, &url, stand, Some(by));
            continue;
        }
        let left = histories(vm).now.insert(who, goal.clone());
        if let Some(n) = who {
            give_up_way(vm, n, false);
        }
        vm.in_realm(r, |vm| {
            let old = crate::handler::page_url(vm);
            let used = navigation::is_used(vm);
            let was = left.as_ref().filter(|_| used).map(entry_of);
            if let Some(p) = left.filter(|p| !Rc::ptr_eq(p, &goal)) {
                let at = scrolled(vm);
                p.borrow_mut().scroll = at;
            }
            let scroll = goal.borrow().scroll;
            let (new, by) = (goal.borrow().url.clone(), goal.borrow().by);
            // Whatever it was about to show is not wanted any more.
            if let Some(n) = who {
                crate::frame::give_up(vm, n);
            }
            if by != number(vm) {
                return Ok(());
            }
            set_url(vm, &new);
            let scroll = navigation::scroll_for(vm, scroll);
            navigation::changed(vm, Kind::Traverse, was)?;
            arrived(vm, &old, &new, scroll)
        })?;
    }
    Ok(Some(0))
}
/// Whether the scripts of a window let it go to another place.
fn may_leave(vm: &mut Vm, who: Who, goal: &SharedPlace, by_person: bool) -> Res<bool> {
    let r = match who {
        None => MAIN,
        Some(n) => match crate::frame::ensure(vm, n) {
            Some(r) => r,
            None => return Ok(true),
        },
    };
    vm.in_realm(r, |vm| {
        // One that shows a page of another origin there learns nothing of it.
        let is_own = |p: &(Vec<SharedPlace>, usize)| p.0.iter().any(|p| Rc::ptr_eq(p, goal));
        if !navigation::is_used(vm) || !places(vm).is_some_and(|p| is_own(&p)) {
            return Ok(true);
        }
        let stays = goal.borrow().by == number(vm);
        let url = goal.borrow().url.clone();
        let m = Move {
            stays,
            to: Some((goal.clone(), by_person)),
            ..Move::new(Kind::Traverse, &url)
        };
        Ok(navigation::announce(vm, m)?.is_some())
    })
}
/// How a frame goes to the page that is on its way, if that is known.
pub fn coming(p: &crate::page::Page, n: NodeId) -> Option<Kind> {
    p.part_ref::<Histories>()?.coming.get(&n).copied()
}
/// A frame goes somewhere else than it was going back to. What it goes to now
/// counts from there, as if it had arrived.
pub fn forget_coming(vm: &mut Vm, n: NodeId) {
    let s = histories(vm);
    s.coming.remove(&n);
    if let Some(way) = s.ways.remove(&n) {
        s.now.insert(Some(n), way.goal);
    }
}
/// The page that a frame was going back to does not come. The history is where
/// it was before, if nothing else has moved it since and `goes_back` says so.
pub fn give_up_way(vm: &mut Vm, n: NodeId, goes_back: bool) {
    histories(vm).coming.remove(&n);
    let Some(way) = histories(vm).ways.remove(&n) else {
        return;
    };
    let s = steps(vm, Some(n));
    if goes_back && s.at == way.at && way.was <= s.list.len() {
        s.at = way.was;
    }
}
/// The place that the running window is about to leave for, and how, when that
/// is known: for one that its page is gone back to.
pub fn goal_of(vm: &mut Vm) -> Option<SharedPlace> {
    let n = who(vm)?;
    histories(vm).ways.get(&n).map(|w| w.goal.clone())
}
/// Loads the page that a frame is going back to, as it was not kept after all.
pub fn read_goal(vm: &mut Vm, n: NodeId) {
    let goal = histories(vm).ways.get(&n).map(|w| w.goal.clone());
    let Some(goal) = goal else { return };
    let (url, stand) = {
        let goal = goal.borrow();
        (goal.url.clone(), goal.stand.clone())
    };
    crate::frame::show_again(vm, n, &url, stand, None);
}
/// Whether some place in the history is of the document with this number.
pub fn is_known(p: &crate::page::Page, number: u32) -> bool {
    let all = p.part_ref::<Histories>();
    let is_it = |p: &SharedPlace| p.borrow().by == number;
    all.is_some_and(|s| {
        let steps = s.of.values().flat_map(|s| &s.list);
        steps.flat_map(|x| [&x.1, &x.2]).any(is_it) || s.now.values().any(is_it)
    })
}
/// The page that a frame has gone back to is one that was kept.
pub fn page_came_back(vm: &mut Vm, n: NodeId) {
    let s = histories(vm);
    s.coming.remove(&n);
    let Some(way) = s.ways.remove(&n) else {
        return;
    };
    let before = s.now.insert(Some(n), way.goal.clone());
    let list = steps(vm, Some(n));
    let from = before.filter(|b| are_near(list, Some(n), b, &way.goal));
    let came = Came {
        from: from.as_ref().map(entry_of),
        kind: Kind::Traverse,
        to: Some(way.goal),
    };
    histories(vm).came.insert(n, came);
}
/// The document around a frame goes. The steps that the frame took stay in the
/// history, where they lead nowhere from now on.
pub fn fold_frame(vm: &mut Vm, inner: NodeId, n: NodeId) {
    let all = histories(vm);
    let Some(now) = all.now.get(&Some(n)).cloned() else {
        return;
    };
    for s in all.of.values_mut() {
        for x in s.list.iter_mut().filter(|x| x.0 == Some(inner)) {
            *x = (Some(n), now.clone(), now.clone());
        }
    }
}
/// A frame has a new document. It takes the place of the one before in the
/// history, or adds a step. `is_first` when it is the first one that somebody
/// has sent the frame to.
pub fn document_came(
    vm: &mut Vm,
    n: NodeId,
    r: Option<RealmId>,
    url: &str,
    step: bool,
    is_first: bool,
) {
    let by = match r {
        Some(r) => vm.in_realm(r, |vm| {
            *history(vm) = History::default();
            number(vm)
        }),
        None => 0,
    };
    let stand = crate::frame::stands(page(vm), n);
    let s = histories(vm);
    let kind = s.coming.remove(&n);
    let kind = kind.unwrap_or(Kind::of(!step));
    let way = s.ways.remove(&n);
    let before = s.now.get(&Some(n)).cloned();
    if let Some(way) = way {
        s.now.insert(Some(n), way.goal);
    }
    let new = Rc::new(RefCell::new(Place {
        url: url.into(),
        state: None,
        by,
        stand: stand.clone(),
        scroll: None,
        is_manual: false,
        entry: None,
    }));
    let old = s.now.get(&Some(n)).cloned();
    let own = origin_of(&new.borrow());
    let from = before.filter(|p| !is_first && origin_of(&p.borrow()) == own);
    let from = from.filter(|_| own != "null");
    let from = match (&old, kind) {
        (Some(to), Kind::Traverse) => {
            let list = steps(vm, Some(n));
            from.filter(|from| are_near(list, Some(n), from, to))
        }
        _ => from,
    };
    let came = Came {
        from: from.as_ref().map(entry_of),
        kind,
        to: Some(old.clone().filter(|_| !step).unwrap_or(new.clone())),
    };
    let s = histories(vm);
    s.came.insert(n, came);
    match old {
        Some(old) if step => add(vm, Some(n), old, new),
        Some(old) => {
            let comes_again = matches!(kind, Kind::Traverse | Kind::Reload);
            let before = old.borrow().by;
            // One without a window had no number of its own.
            if comes_again && before != 0 {
                renumber(s, n, before, by);
            }
            let mut old = old.borrow_mut();
            let stays_ours = origin_of(&old) == own;
            let is_manual = old.is_manual && comes_again;
            let scroll = old.scroll.filter(|_| comes_again && !is_manual);
            // One that is gone back to has what was kept for it.
            let state = old.state.take().filter(|_| comes_again);
            let entry = old.entry.take().filter(|_| stays_ours);
            let entry = entry.map(|e| e.for_document(url, by, comes_again));
            *old = Place {
                url: url.into(),
                state,
                by,
                stand,
                scroll,
                is_manual,
                entry,
            };
        }
        None => {
            s.now.insert(Some(n), new);
        }
    }
}
/// A document is read once more under another number. All places that were in
/// the old one are in this one now.
fn renumber(s: &mut Histories, n: NodeId, old: u32, new: u32) {
    let steps = s.of.values().flat_map(|s| &s.list);
    let own = steps.filter(|x| x.0 == Some(n));
    for p in own.flat_map(|x| [&x.1, &x.2]) {
        let mut p = p.borrow_mut();
        if p.by == old {
            p.by = new;
            if let Some(e) = &p.entry {
                e.is_in(new);
            }
        }
    }
}
/// A frame is gone, and its steps with it.
pub fn forget_frame(vm: &mut Vm, n: NodeId) {
    let all = histories(vm);
    all.now.remove(&Some(n));
    all.of.remove(&Some(n));
    all.came.remove(&n);
    all.coming.remove(&n);
    all.ways.remove(&n);
    let gone = |x: &(Who, SharedPlace, SharedPlace)| x.0 == Some(n);
    for s in all.of.values_mut() {
        s.at -= s.list[..s.at].iter().filter(|x| gone(x)).count();
        s.list.retain(|x| !gone(x));
    }
}
fn add(vm: &mut Vm, who: Who, old: SharedPlace, new: SharedPlace) {
    let size = weigh_place(&new);
    page(vm).charge(size);
    histories(vm).now.insert(who, new.clone());
    let s = steps(vm, who);
    // Other windows may have had places there that nobody can go to now.
    let mut others: Vec<Who> = Vec::new();
    for x in s.list.get(s.at..).unwrap_or_default() {
        if x.0 != who && !others.contains(&x.0) {
            others.push(x.0);
        }
    }
    s.list.truncate(s.at);
    s.list.push((who, old, new));
    s.pushed = s.pushed.wrapping_add(1);
    s.outside.1 = 0;
    if s.list.len() >= MOST_ENTRIES {
        s.list.remove(0);
    }
    s.at = s.list.len();
    for other in others {
        let r = match other {
            None => Some(MAIN),
            Some(n) => crate::frame::realm_in(page(vm), n),
        };
        if let Some(r) = r.filter(|&r| navigation::is_used_in(page(vm), r)) {
            let tell = |vm: &mut Vm, _| navigation::tell_lost(vm);
            crate::task::queue_in(vm, r, tell, Value::UNDEFINED);
        }
    }
}
/// Sends what a page is told when its address has changed under it, and takes
/// the reader to where they were, unless the page sees to that itself.
fn arrived(vm: &mut Vm, old: &str, new: &str, scroll: Option<(f64, f64)>) -> Res<()> {
    history(vm).state = None;
    let state = current_state(vm)?;
    let e = crate::event::trusted(
        vm,
        &POP_STATE_EVENT,
        "popstate",
        QUIET,
        &[("state", state), ("hasUAVisualTransition", Value::FALSE)],
    );
    crate::event::dispatch(vm, Target::Obj(vm.global), e)?;
    if let Some(to) = scroll.filter(|_| !place(vm).borrow().is_manual) {
        let pane = pane(vm);
        crate::boxes::scroll::go(vm, pane, to);
    }
    let fragment = |s: &str| s.split_once('#').map(|x| x.1.to_string());
    if fragment(old) != fragment(new) {
        let (old, new) = (vm.new_str(old), vm.new_str(new));
        vm.root(old);
        vm.root(new);
        let e = crate::event::trusted(
            vm,
            &HASH_CHANGE_EVENT,
            "hashchange",
            QUIET,
            &[("oldURL", old), ("newURL", new)],
        );
        crate::task::queue(
            vm,
            |vm, e| match e.as_object() {
                Some(e) => crate::event::dispatch(vm, Target::Obj(vm.global), e).map(|_| ()),
                None => Ok(()),
            },
            e.into(),
        );
    }
    Ok(())
}
/// The element that the page's address points to after the `#`.
pub fn pointed_at(p: &crate::page::Page) -> Option<NodeId> {
    let url = &p.dom.document(p.document?)?.url;
    place_in(p, url)
}
/// The element in the page that an address points to after the `#`.
pub(crate) fn place_in(p: &crate::page::Page, url: &str) -> Option<NodeId> {
    let doc = p.document?;
    let (_, name) = passage::plain(url).split_once('#')?;
    let find = |name: &Text| {
        let by_id = p.dom.by_id(doc, name);
        by_id.or_else(|| {
            let mut at = p.dom.following(doc, doc);
            while let Some(n) = at {
                let is_it = p.dom.is_html(n, &local_name!("a"))
                    && p.dom.attr(n, &local_name!("name")) == Some(name);
                if is_it {
                    return Some(n);
                }
                at = p.dom.following(n, doc);
            }
            None
        })
    };
    if name.is_empty() {
        return None;
    }
    find(&name.into()).or_else(|| {
        let plain = crate::url::percent_decode(name.as_bytes());
        find(&String::from_utf8_lossy(&plain).as_ref().into())
    })
}
/// Brings the reader to what the address of a page just read points to.
pub fn show_first(vm: &mut Vm) -> Res<()> {
    if comes_again(vm) {
        if place(vm).borrow().is_manual {
            // The page itself sees to where the reader is.
            return Ok(());
        }
        if place(vm).borrow().scroll.is_some() {
            show_where_left(vm);
            return Ok(());
        }
    }
    let url = crate::handler::page_url(vm);
    let doc = page(vm).doc();
    if passage::begins_at_top(page(vm), doc) || show_passage(vm)? {
        return Ok(());
    }
    if pointed_at(page(vm)).is_none() {
        return Ok(());
    }
    show_fragment(vm, &url)
}
/// Brings the reader to the passage that the running window was asked for.
/// False if there is none like that.
fn show_passage(vm: &mut Vm) -> Res<bool> {
    let doc = page(vm).doc();
    let Some((from, to)) = passage::find(vm, doc) else {
        return Ok(false);
    };
    let Some(n) = page(vm).dom.parent(from.0) else {
        return Ok(false);
    };
    crate::reveal::reveal(vm, n)?;
    if !page(vm).dom.node(from.0).connected {
        return Ok(true);
    }
    passage_into_view(vm, (from, to), Pace::Auto);
    if vm.realm() == MAIN {
        crate::keeping::aim_at_passage(page(vm), n, (from, to));
        crate::ui::want_shown(vm, n);
    }
    // Whoever reads there has not chosen the link that it may be in.
    crate::focus::set(vm, None, false)?;
    Ok(true)
}
/// Scrolls until a passage is in the middle of what is seen.
pub fn passage_into_view(vm: &mut Vm, (from, to): (passage::Place, passage::Place), pace: Pace) {
    let Some(n) = page(vm).dom.parent(from.0) else {
        return;
    };
    let rest = [Rest::Nearest, Rest::Center];
    let all = crate::geometry::range_rects(vm, (from, to), true);
    let Some(&first) = all.first() else {
        return crate::boxes::scroll::into_view(vm, n, rest, false, pace);
    };
    // One that is longer than the screen is read from where it begins.
    crate::boxes::scroll::rect_into_view(vm, n, first, rest, false, pace);
}
/// Whether the page of the running window is one that it had been at before.
fn comes_again(vm: &mut Vm) -> bool {
    let came = who(vm).and_then(|n| histories(vm).came.get(&n).map(|c| c.kind));
    matches!(came, Some(Kind::Traverse | Kind::Reload))
}
/// Takes a page that is gone back to, or loaded once more, to where the reader
/// had left it. It may not be long enough for that before all of it is there,
/// so this is asked again then.
pub fn show_where_left(vm: &mut Vm) {
    if !comes_again(vm) || place(vm).borrow().is_manual {
        return;
    }
    let Some(to) = place(vm).borrow().scroll else {
        return;
    };
    let pane = pane(vm);
    crate::boxes::scroll::go(vm, pane, to);
    let is_there = scrolled(vm).is_some_and(|at| (at.1 - to.1).abs() < 1.0);
    if is_there || page(vm).settled {
        place(vm).borrow_mut().scroll = None;
    }
}
/// Brings the reader to what the new address points to. A listener that hears
/// of the address may have given the page another by now.
fn show_fragment(vm: &mut Vm, url: &str) -> Res<()> {
    if show_passage(vm)? {
        return Ok(());
    }
    let place = |p: &crate::page::Page| place_in(p, url);
    let Some(n) = place(page(vm)) else {
        let name = passage::plain(url).split_once('#').map_or("", |x| x.1);
        if name.is_empty() || name.eq_ignore_ascii_case("top") {
            // A program that did not say where the reader is is asked as well.
            if vm.realm() == MAIN && crate::ui::is_at_top(vm) {
                ask(vm, Ask::Scroll(0, 0));
            }
            crate::ui::scroll_by_script(vm, (0.0, 0.0));
        }
        return Ok(());
    };
    crate::reveal::reveal(vm, n)?;
    // Scripts that heard of it may have put something else there.
    let Some(n) = place(page(vm)) else {
        return Ok(());
    };
    let rest = [Rest::Nearest, Rest::Start];
    crate::boxes::scroll::into_view(vm, n, rest, false, Pace::Auto);
    // The reader stays where they are for the sake of a frame.
    if vm.realm() == MAIN {
        crate::keeping::aim(page(vm), n);
        crate::ui::want_shown(vm, n);
    }
    let to = Some(n).filter(|&n| crate::focus::is_focusable(page(vm), n));
    crate::focus::set(vm, to, false)
}
/// Gives the running window another address without loading anything. With
/// `keeps_target` the element that the old one pointed to stays pointed to.
pub fn settle(
    vm: &mut Vm,
    url: String,
    state: Option<Message>,
    replace: bool,
    keeps_target: bool,
) -> Res<()> {
    let used = navigation::is_used(vm);
    let from = used.then(|| entry_of(&place(vm)));
    put_entry(vm, url.clone(), state, replace);
    let p = page(vm);
    let doc = p.doc();
    let old = p.dom.document(doc).map(|d| d.url.clone());
    let old = old.and_then(|u| Some(u.split_once('#')?.1.to_string()));
    let gone_to = p.dom.gone_to.get(&doc).cloned().or(old);
    set_url(vm, &url);
    if keeps_target {
        let gone_to = gone_to.unwrap_or_default();
        page(vm).dom.gone_to.insert(doc, gone_to);
    }
    navigation::changed(vm, Kind::of(replace), from)
}
/// Takes the running window to where it was scrolled to before.
pub fn scroll_to(vm: &mut Vm, to: (f64, f64)) {
    let pane = pane(vm);
    crate::boxes::scroll::go(vm, pane, to);
}
/// Takes the reader to what the address of the running window points to, or to
/// the top of the page.
pub fn show_own(vm: &mut Vm) -> Res<()> {
    let url = crate::handler::page_url(vm);
    let doc = page(vm).doc();
    if page(vm).dom.gone_to.remove(&doc).is_some() {
        page(vm).dom.version += 1;
    }
    if pointed_at(page(vm)).is_some() {
        return show_fragment(vm, &url);
    }
    if vm.realm() == MAIN {
        ask(vm, Ask::Scroll(0, 0));
    }
    crate::ui::scroll_by_script(vm, (0.0, 0.0));
    Ok(())
}
fn put_entry(vm: &mut Vm, url: String, state: Option<Message>, replace: bool) {
    if let (false, Some(n)) = (replace, who(vm)) {
        // What it was going back to is behind the new place.
        let s = histories(vm);
        if let Some(way) = s.ways.remove(&n) {
            s.now.insert(Some(n), way.goal);
        }
    }
    let old = place(vm);
    history(vm).state = None;
    let stand = old.borrow().stand.clone();
    let by = number(vm);
    let kept = old.borrow().entry.clone().filter(|_| replace);
    let is_manual = old.borrow().is_manual;
    let new = Place {
        is_manual,
        entry: kept.map(|e| Entry::new(Some(e.key().into()), &url, by)),
        url,
        state,
        by,
        stand,
        scroll: None,
    };
    if replace {
        *old.borrow_mut() = new;
        return;
    }
    let who = who(vm);
    old.borrow_mut().scroll = scrolled(vm);
    add(vm, who, old, Rc::new(RefCell::new(new)));
}
/// The page of the running window is left: remembers where the reader was.
pub fn leaves(vm: &mut Vm) {
    let at = scrolled(vm);
    place(vm).borrow_mut().scroll = at;
}
/// The page of the running window is left for another one, which may be told
/// where it was, unless the page says that nobody is to know.
pub fn note_policy(vm: &mut Vm) {
    let number = number(vm);
    let policy = crate::fetch::policy::of_page(vm);
    let secret = &mut histories(vm).secret;
    secret.retain(|&n| n != number);
    if matches!(policy, "no-referrer" | "origin") {
        secret.push(number);
        // Nobody can go back to a document that is as many pages away.
        if secret.len() > MOST_ENTRIES {
            secret.remove(0);
        }
    }
}
/// Whether the document with that number has said so.
pub fn is_secret(vm: &mut Vm, number: u32) -> bool {
    histories(vm).secret.contains(&number)
}
/// The window that is running, as something that scrolls, and how far it has.
fn pane(vm: &mut Vm) -> Pane {
    Pane::Window(page(vm).doc())
}
fn scrolled(vm: &mut Vm) -> Option<(f64, f64)> {
    let pane = pane(vm);
    Some(crate::boxes::scroll::position(page(vm), pane))
}

/// Goes where a script in the window of the realm `from` sends this one.
pub fn navigate(vm: &mut Vm, url: &str, replace: bool, from: RealmId) -> Res<()> {
    // Before all of it is there a page is not worth going back to, unless the
    // person has asked to leave it.
    let p = page(vm);
    let replace = replace || !p.settled && !crate::ui::activation(p).1;
    let to = Navigation {
        replace,
        from: crate::asker::origin(p, from),
        ..Navigation::get(url)
    };
    if vm.realm() == MAIN {
        let p = page(vm);
        if !crate::frame::may_send(p, from, None) {
            return vm.in_realm(from, |vm| Err(crate::across::refused(vm)));
        }
        if url.starts_with("javascript:") && !may_look(p, from, MAIN) {
            return Ok(());
        }
        return follow_by(vm, to, None, from);
    }
    // A window that is no longer shown goes nowhere.
    if let Some(n) = who(vm) {
        if !crate::frame::may_send(page(vm), from, Some(n)) {
            return vm.in_realm(from, |vm| Err(crate::across::refused(vm)));
        }
        crate::frame::sent(vm, n, to, from);
    }
    Ok(())
}
/// Sends the page to where a script, a link or a form says: within it when only
/// what follows the `#` is different, and out of it otherwise.
/// `source` is the link or form, where it was one.
pub fn follow(vm: &mut Vm, nav: Navigation, source: Option<NodeId>) -> Res<()> {
    let own = vm.realm();
    follow_by(vm, nav, source, own)
}
/// The same for the script of another window.
pub fn follow_by(vm: &mut Vm, mut nav: Navigation, source: Option<NodeId>, by: RealmId) -> Res<()> {
    crate::safe::lead(page(vm), by, source, &mut nav.url);
    let Some(to) = Url::parse(&nav.url, None) else {
        return Ok(());
    };
    let name = crate::window::name(vm).to_str();
    let own = nav.target == name
        || ["", "_self", "_top", "_parent"]
            .iter()
            .any(|n| nav.target.eq_ignore_ascii_case(n));
    if own {
        nav.target.clear();
    }
    if !own || nav.download.is_some() {
        ask(vm, Ask::Go(nav));
        return Ok(());
    }
    if to.scheme == "javascript" {
        let Some(address) = vm.in_realm(by, |vm| admit(vm, &to.href(), source))? else {
            return Ok(());
        };
        let address = vm.new_str(&address);
        let job = vm.new_array(vec![address, Value::from_u32(by.into())]);
        let run = |vm: &mut Vm, job: Value| {
            let v = vm.collect(job)?;
            let address = vm.to_text(v[0])?;
            let by = v[1].as_num().map_or(MAIN, |by| by as RealmId);
            run_address(vm, &address, by).map(|_| ())
        };
        crate::task::queue(vm, run, job.into());
        return Ok(());
    }
    let here = crate::handler::page_url(vm);
    let from = Url::parse(&here, None);
    if nav.method == "GET"
        && to.fragment.is_some()
        && from.is_some_and(|f| f.without_fragment() == to.without_fragment())
    {
        return to_fragment(vm, &to.href(), nav.replace, source);
    }
    nav.url = to.href();
    let replace = nav.replace || takes_place_of(vm, &nav, &here);
    let m = Move {
        source,
        ..Move::new(Kind::of(replace), &nav.url)
    };
    // A page of another origin does not get to look at what is sent where.
    let is_own = nav.from == crate::asker::origin(page(vm), MAIN);
    if is_own && navigation::announce(vm, m)?.is_none() {
        return Ok(());
    }
    nav.by_reader = crate::ui::activation(page(vm)).1;
    ask(vm, Ask::Go(nav));
    Ok(())
}
/// Whether a page takes the place of the one that is there in the history,
/// because it has the same address.
pub fn takes_place_of(vm: &mut Vm, nav: &Navigation, here: &str) -> bool {
    nav.method == "GET" && nav.url == here && !navigation::must_push(vm)
}
/// Goes where a script says that has already looked at the address.
pub fn go_from(vm: &mut Vm, url: &str, replace: bool) -> Res<()> {
    let from = vm.realm();
    let to = Navigation {
        replace,
        from: crate::asker::origin(page(vm), from),
        ..Navigation::get(url)
    };
    match who(vm) {
        Some(n) => crate::frame::sent(vm, n, to, from),
        None if from == MAIN => follow(vm, to, None)?,
        None => {}
    }
    Ok(())
}
/// Goes to another place in the document of the running window. The same place
/// is no new one.
pub fn to_fragment(vm: &mut Vm, new: &str, replace: bool, source: Option<NodeId>) -> Res<()> {
    let here = crate::handler::page_url(vm);
    let replace = replace || passage::plain(new) == here && !navigation::must_push(vm);
    to_part(vm, new, replace, source)
}
/// The same when it is known whether it takes the place of the one before.
pub fn to_part(vm: &mut Vm, new: &str, replace: bool, source: Option<NodeId>) -> Res<()> {
    let here = crate::handler::page_url(vm);
    if is_too_often(vm) {
        return Ok(());
    }
    let whole = new;
    let new = passage::plain(whole);
    let m = Move {
        stays: true,
        source,
        ..Move::new(Kind::of(replace), new)
    };
    if navigation::announce(vm, m)?.is_none() {
        return Ok(());
    }
    let doc = page(vm).doc();
    passage::take(page(vm), doc, whole);
    settle(vm, new.into(), None, replace, false)?;
    arrived(vm, &here, new, None)?;
    // A script can name text the parser has not reached. Leave the
    // directive for show_first instead of consuming it on a partial page.
    if whole.len() != new.len()
        && page(vm).ready_state == "loading"
        && passage::waits_for_text(page(vm), doc)
    {
        return Ok(());
    }
    show_fragment(vm, new)
}
/// A `javascript:` address that the running window wants to send somebody to,
/// if the rules of its page allow it. `link` is the element that does it.
pub fn admit(vm: &mut Vm, address: &str, link: Option<NodeId>) -> Res<Option<String>> {
    let Some(address) = crate::trusted::comply_address(vm, address)? else {
        return Ok(None);
    };
    let is_good = crate::csp::may_run(vm, link, crate::csp::What::Address, &address);
    Ok(is_good.then_some(address))
}
/// Runs the script in a `javascript:` address, which the window `by` has sent
/// this one to and asked about. When it gives a text, that is meant to be shown.
pub fn run_address(vm: &mut Vm, address: &str, by: RealmId) -> Res<Option<String>> {
    let (own, other) = (page(vm).document, page(vm).doc_of(by));
    // The rules here hold too, where they are others.
    let is_known = match (own, other) {
        (Some(own), Some(other)) => crate::csp::is_same(vm, own, other),
        _ => false,
    };
    if !is_known && !crate::csp::may_run(vm, None, crate::csp::What::Address, address) {
        return Ok(None);
    }
    let code = address.split_once(':').map_or("", |x| x.1);
    let code = crate::url::percent_decode(code.as_bytes());
    let code = String::from_utf8_lossy(&code).into_owned();
    let url = crate::handler::page_url(vm);
    let given = match vm.eval_script(&code, &url) {
        Err(t) if t.is_stopped() => return Err(t),
        Err(t) => {
            crate::script::report(vm, t.value())?;
            None
        }
        Ok(v) if v.is_string() => Some(vm.to_text(v)?.to_string()),
        Ok(_) => None,
    };
    crate::script::checkpoint(vm)?;
    Ok(given)
}

// ---- location ----

static LOCATION_ATTRS: &[Attr] = &[
    rw("href", as_owner!(get), as_owner!(set)).with(0),
    ro("origin", as_owner!(get)).with(1),
    rw("protocol", as_owner!(get), as_owner!(set)).with(2),
    rw("host", as_owner!(get), as_owner!(set)).with(5),
    rw("hostname", as_owner!(get), as_owner!(set)).with(6),
    rw("port", as_owner!(get), as_owner!(set)).with(7),
    rw("pathname", as_owner!(get), as_owner!(set)).with(8),
    rw("search", as_owner!(get), as_owner!(set)).with(9),
    rw("hash", as_owner!(get), as_owner!(set)).with(10),
    ro("ancestorOrigins", as_owner!(ancestor_origins)),
];
static LOCATION_METHODS: &[Method] = &[
    op("assign", 1, as_owner!(assign)).with(0),
    op("replace", 1, as_owner!(assign)).with(1),
    op(
        "reload",
        0,
        as_owner!(|vm, c| {
            idl::this_single(vm, c, &LOCATION)?;
            reload(vm)?;
            Ok(Value::UNDEFINED)
        }),
    ),
    op("toString", 0, as_owner!(get)).with(0),
];

fn ancestor_origins(vm: &mut Vm, c: &Call) -> Res<Value> {
    idl::this_single(vm, c, &LOCATION)?;
    let gone = is_gone(vm);
    // One that is no longer shown has another list, which is empty.
    match history(vm).above {
        Some((then, list)) if then == gone => return Ok(list.into()),
        _ => {}
    }
    let r = vm.realm();
    let all = crate::frame::above(page(vm), r);
    let list = crate::names::new_list(vm, all);
    history(vm).above = list.as_object().map(|o| (gone, o));
    Ok(list)
}
/// Loads the page of the running window once more.
pub fn reload(vm: &mut Vm) -> Res<()> {
    reload_from(vm, None)
}
pub(crate) fn reload_from(vm: &mut Vm, from: Option<RealmId>) -> Res<()> {
    let m = Move::new(Kind::Reload, &crate::handler::page_url(vm));
    if navigation::announce(vm, m)?.is_none() {
        return Ok(());
    }
    if vm.realm() == MAIN {
        ask(vm, Ask::Reload);
        return Ok(());
    }
    match who(vm) {
        Some(n) => {
            leaves(vm);
            histories(vm).coming.insert(n, Kind::Reload);
            crate::frame::reload_from(vm, n, from)
        }
        None => Ok(()),
    }
}
pub(crate) fn here(vm: &mut Vm) -> Url {
    let url = crate::handler::page_url(vm);
    Url::parse(&url, None)
        .or_else(|| Url::parse("about:blank", None))
        .expect("a fixed address")
}
fn get(vm: &mut Vm, c: &Call) -> Res<Value> {
    idl::this_single(vm, c, &LOCATION)?;
    let s = if c.data == 0 {
        crate::handler::page_url(vm)
    } else {
        crate::url_class::part(&here(vm), c.data)
    };
    Ok(vm.new_str(&s))
}
/// Whether the running window has shown nothing but the empty page that it
/// began with, which is no place to go back to.
fn is_first(vm: &mut Vm) -> bool {
    let own = who(vm);
    own.is_some_and(|n| crate::frame::is_first(page(vm), n))
}
/// Whether the running window is no longer shown, and so goes nowhere.
fn is_gone(vm: &mut Vm) -> bool {
    let p = page(vm);
    !crate::frame::is_live(p, p.realm)
}
/// An address as a script means it. It is relative to the page that everything
/// which runs now began with, as long as that may be looked into.
pub fn address_from(vm: &mut Vm, v: Value) -> Res<String> {
    let t = conv::usv(vm, v)?;
    let by = caller(vm);
    let first = crate::rest::entry(vm).filter(|&r| vm.has_realm(r));
    let first = first.filter(|&r| may_look(page(vm), by, r));
    let from = first.unwrap_or(by);
    match vm.in_realm(from, |vm| crate::url_class::found(vm, &t)) {
        Some(u) => Ok(u),
        None => crate::url_class::refuse(vm),
    }
}
fn go_to_text(vm: &mut Vm, v: Value, replace: bool) -> Res<()> {
    if is_gone(vm) {
        return conv::usv(vm, v).map(|_| ());
    }
    let url = address_from(vm, v)?;
    let from = caller(vm);
    navigate(vm, &url, replace, from)
}
fn assign(vm: &mut Vm, c: &Call) -> Res<Value> {
    idl::this_single(vm, c, &LOCATION)?;
    need(vm, c, 1)?;
    let v = c.arg(vm, 0);
    go_to_text(vm, v, c.data == 1)?;
    Ok(Value::UNDEFINED)
}
fn set(vm: &mut Vm, c: &Call) -> Res<Value> {
    if let (Some(of), 0) = (crate::across::place_of(vm, c.this), c.data) {
        let v = c.arg(vm, 0);
        return crate::across::send(vm, of, v, false);
    }
    idl::this_single(vm, c, &LOCATION)?;
    let v = c.arg(vm, 0);
    if c.data == 0 {
        go_to_text(vm, v, false)?;
        return Ok(Value::UNDEFINED);
    }
    let v = conv::usv(vm, v)?.to_str();
    if is_gone(vm) {
        return Ok(Value::UNDEFINED);
    }
    let mut url = here(vm);
    match c.data {
        2 => {
            let v = v.replace(['\t', '\n', '\r'], "");
            let scheme = v.split(':').next().unwrap_or("").to_ascii_lowercase();
            let good = scheme.starts_with(|c: char| c.is_ascii_alphabetic())
                && scheme
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'));
            if !good {
                return Err(dom_error(vm, "SyntaxError", "The protocol is not valid."));
            }
            url.set_protocol(&v);
            if !matches!(&*url.scheme, "http" | "https") {
                return Ok(Value::UNDEFINED);
            }
        }
        10 => {
            let old = url.fragment.clone();
            url.fragment = Some(String::new());
            url.set_hash(if v.is_empty() { "#" } else { &v });
            let empty = |f: &Option<String>| f.as_ref().is_none_or(String::is_empty);
            if url.fragment == old || (empty(&url.fragment) && empty(&old)) {
                return Ok(Value::UNDEFINED);
            }
        }
        // Setting search parses just the query in UTF-8. Assigning a whole
        // address above still uses the calling document's encoding.
        part => crate::url_class::set_part(&mut url, part, &v, encoding_rs::UTF_8),
    }
    let from = caller(vm);
    navigate(vm, &url.href(), false, from)?;
    Ok(Value::UNDEFINED)
}
/// The encoding a document's queries are sent in.
pub fn encoding_of(vm: &mut Vm, doc: kobo_dom::NodeId) -> &'static encoding_rs::Encoding {
    page(vm)
        .dom
        .document(doc)
        .and_then(|d| encoding_rs::Encoding::for_label(d.charset.as_bytes()))
        .unwrap_or(encoding_rs::UTF_8)
}
fn make_location(vm: &mut Vm) -> Obj {
    let o = idl::single(vm, &LOCATION);
    idl::fixed_members(vm, o, LOCATION_ATTRS, LOCATION_METHODS);
    // Nothing a page does may make the address look like another one.
    let key = vm.intern("valueOf");
    if let Ok(f) = vm.get(vm.intr.object_proto, key) {
        vm.put_new(o, key, f, 0);
    }
    vm.put_new(o, sym::TO_PRIMITIVE, Value::UNDEFINED, 0);
    vm.heap.obj_mut(o).flags |= flag::FIXED_PROTO | flag::OPEN_ENDED;
    o
}

// ---- history ----

/// Throws unless `this` is the history of a document that is shown.
fn this_history(vm: &mut Vm, c: &Call) -> Res<()> {
    idl::this_single(vm, c, &HISTORY)?;
    let own = page(vm).part::<Kept>().0.first().copied();
    if is_gone(vm) || c.this.as_object() != own {
        let why = "The document is not shown any more.";
        return Err(dom_error(vm, "SecurityError", why));
    }
    Ok(())
}
/// Whether the running window has changed its address so often that this is
/// not to happen now.
fn is_too_often(vm: &mut Vm) -> bool {
    let now = page(vm).tasks.now();
    let h = history(vm);
    let (since, count) = match h.changes {
        Some((since, n)) if now.saturating_duration_since(since) < CHANGES_IN => (since, n),
        _ => (now, 0),
    };
    h.changes = Some((since, count.saturating_add(1)));
    count >= MOST_CHANGES
}
fn length(vm: &mut Vm, c: &Call) -> Res<Value> {
    this_history(vm, c)?;
    let own = who(vm);
    let s = steps(vm, own);
    let n = s.list.len() as u32 + 1 + s.outside.0 + s.outside.1;
    Ok(Value::from_u32(n))
}
fn scroll_restoration(vm: &mut Vm, c: &Call) -> Res<Value> {
    this_history(vm, c)?;
    let is_manual = place(vm).borrow().is_manual;
    Ok(vm.new_str(if is_manual { "manual" } else { "auto" }))
}
fn set_scroll_restoration(vm: &mut Vm, c: &Call) -> Res<Value> {
    this_history(vm, c)?;
    let v = c.arg(vm, 0);
    let how = vm.to_text(v)?;
    if matches!(&*how, "auto" | "manual") {
        place(vm).borrow_mut().is_manual = &*how == "manual";
    }
    Ok(Value::UNDEFINED)
}
fn current_state(vm: &mut Vm) -> Res<Value> {
    if let Some(v) = history(vm).state {
        return Ok(v);
    }
    let place = place(vm);
    let kept = place.borrow_mut().state.take();
    let v = match kept {
        Some(mut m) => {
            let v = crate::cloning::read(vm, &mut m)?.0;
            place.borrow_mut().state = Some(m);
            v
        }
        None => Value::NULL,
    };
    history(vm).state = Some(v);
    Ok(v)
}
fn state(vm: &mut Vm, c: &Call) -> Res<Value> {
    this_history(vm, c)?;
    current_state(vm)
}
fn go(vm: &mut Vm, c: &Call) -> Res<Value> {
    this_history(vm, c)?;
    let by = match c.data {
        0 => {
            let v = c.arg(vm, 0);
            conv::long(vm, v)?
        }
        1 => -1,
        _ => 1,
    };
    if is_too_often(vm) {
        return Ok(Value::UNDEFINED);
    }
    if by == 0 {
        reload(vm)?;
        return Ok(Value::UNDEFINED);
    }
    let own = who(vm);
    let pushed = steps(vm, own).pushed;
    let caller = crate::windows::caller(vm);
    let job = [
        Value::int(by),
        Value::from_u32(pushed),
        Value::from_u32(caller.into()),
    ];
    let job = vm.new_array(job.to_vec());
    crate::task::queue(
        vm,
        |vm, job| {
            let job = vm.collect(job)?;
            let (by, pushed) = (vm.to_int32(job[0])?, vm.to_uint32(job[1])?);
            let own = who(vm);
            // What a page has asked for falls with it, once another one is on
            // its way because it has gone back or forward already.
            let is_own = job[2].as_num() == Some(f64::from(vm.realm()));
            if is_own && own.is_some_and(|n| histories(vm).ways.contains_key(&n)) {
                return Ok(());
            }
            // It counts from where the window was when the script said so,
            // whatever has been added since.
            let since = steps(vm, own).pushed.wrapping_sub(pushed);
            let by = by.saturating_sub(i32::try_from(since).unwrap_or(i32::MAX));
            if by == 0 {
                return Ok(());
            }
            let left = travel_as(vm, by, Asked::Script)?.unwrap_or(0);
            // What lies around the page is of no concern to other windows.
            if left != 0 && crate::frame::popup::top_of(page(vm), own).is_none() {
                ask(vm, Ask::Travel(left));
            }
            Ok(())
        },
        job.into(),
    );
    Ok(Value::UNDEFINED)
}
fn change_state(vm: &mut Vm, c: &Call) -> Res<Value> {
    this_history(vm, c)?;
    need(vm, c, 2)?;
    let title = c.arg(vm, 1);
    conv::text(vm, title)?;
    let address = c.arg(vm, 2);
    let address = conv::text_or_null(vm, address)?.map(|t: Text| t.well_formed());
    let v = c.arg(vm, 0);
    let state = crate::cloning::write_to_keep(vm, v)?;
    let here = here(vm);
    let mut url = here.href();
    if let Some(a) = address.filter(|a| !a.is_empty()) {
        let doc = page(vm).doc();
        let base = crate::document::base_url(vm, doc);
        let encoding = encoding_of(vm, doc);
        let new = crate::url::resolve_in(&base, &a.to_str(), encoding);
        let new = new.and_then(|u| Url::parse(&u, None));
        match new {
            Some(n) if may_become(&here, &n) => url = n.href(),
            _ => {
                return Err(dom_error(
                    vm,
                    "SecurityError",
                    "The page cannot take this address.",
                ))
            }
        }
    }
    if is_too_often(vm) {
        return Ok(Value::UNDEFINED);
    }
    let replace = c.data == 1 || is_first(vm);
    let m = Move {
        stays: true,
        state: Some(state),
        ..Move::new(Kind::of(replace), &url)
    };
    // The new address takes nobody anywhere.
    if let Some(m) = navigation::announce(vm, m)? {
        settle(vm, url, m.state, replace, true)?;
    }
    Ok(Value::UNDEFINED)
}
/// Whether a page may show this address as its own.
pub fn may_become(old: &Url, new: &Url) -> bool {
    let same_place = old.scheme == new.scheme
        && old.username == new.username
        && old.password == new.password
        && old.host == new.host
        && old.port == new.port;
    let same_path = old.path == new.path;
    same_place
        && match &*new.scheme {
            "http" | "https" => true,
            "file" => same_path,
            _ => same_path && old.query == new.query,
        }
}

/// `location` of a worker, which leads nowhere.
pub static WORKER_LOCATION: Interface = Interface {
    name: "WorkerLocation",
    attrs: &[
        ro("href", part_of_worker).with(0),
        ro("origin", part_of_worker).with(1),
        ro("protocol", part_of_worker).with(2),
        ro("host", part_of_worker).with(5),
        ro("hostname", part_of_worker).with(6),
        ro("port", part_of_worker).with(7),
        ro("pathname", part_of_worker).with(8),
        ro("search", part_of_worker).with(9),
        ro("hash", part_of_worker).with(10),
    ],
    methods: &[op("toString", 0, part_of_worker).with(0)],
    ..INTERFACE
};
fn part_of_worker(vm: &mut Vm, c: &Call) -> Res<Value> {
    idl::this_single(vm, c, &WORKER_LOCATION)?;
    let url = crate::handler::page_url(vm);
    let s = match Url::parse(&url, None) {
        Some(u) if c.data != 0 => crate::url_class::part(&u, c.data),
        _ => url,
    };
    Ok(vm.new_str(&s))
}

// ---- navigator ----

/// What a worker has in its place.
pub static WORKER_NAVIGATOR: Interface = Interface {
    name: "WorkerNavigator",
    attrs: &[
        ro("appCodeName", word).with(0),
        ro("appName", word).with(1),
        ro("appVersion", word).with(2),
        ro("platform", word).with(3),
        ro("product", word).with(4),
        ro("userAgent", word).with(6),
        ro("language", word).with(9),
        ro("languages", languages),
        ro("onLine", |vm, c| {
            this_navigator(vm, c)?;
            Ok(Value::bool(page(vm).options.online))
        }),
        ro("hardwareConcurrency", |vm, c| {
            this_navigator(vm, c)?;
            Ok(Value::int(1))
        }),
    ],
    ..INTERFACE
};
/// The kind of `navigator` that whoever runs now has.
pub fn navigator(vm: &mut Vm) -> &'static Interface {
    match crate::workers::is_worker(vm) {
        true => &WORKER_NAVIGATOR,
        false => &NAVIGATOR,
    }
}
pub fn this_navigator(vm: &mut Vm, c: &Call) -> Res<()> {
    let i = navigator(vm);
    idl::this_single(vm, c, i)
}

fn word(vm: &mut Vm, c: &Call) -> Res<Value> {
    this_navigator(vm, c)?;
    let o = &page(vm).options;
    let s = match c.data {
        // Four that the standard fixes, because pages compare with them.
        0 => "Mozilla".to_string(),
        1 => "Netscape".into(),
        4 => "Gecko".into(),
        5 => "20030107".into(),
        2 => o
            .user_agent
            .strip_prefix("Mozilla/")
            .unwrap_or(&o.user_agent)
            .into(),
        3 => o.platform.clone(),
        6 => o.user_agent.clone(),
        // It has to fit the name, as scripts for films look at both.
        7 if o.user_agent.contains(" Version/") && !o.user_agent.contains("Chrome/") => {
            "Apple Computer, Inc.".into()
        }
        9 => o.languages.first().cloned().unwrap_or_default(),
        _ => String::new(),
    };
    Ok(vm.new_str(&s))
}
fn nothing(vm: &mut Vm, c: &Call) -> Res<Value> {
    this_navigator(vm, c)?;
    Ok(Value::FALSE)
}
fn languages(vm: &mut Vm, c: &Call) -> Res<Value> {
    this_navigator(vm, c)?;
    let o = c.this.as_object().expect("just looked");
    let slot = page(vm).slots.slot_a;
    idl::same(vm, o, slot, |vm| {
        let list = page(vm).options.languages.clone();
        let list = list
            .iter()
            .map(|s| {
                let v = vm.new_str(s);
                vm.root(v)
            })
            .collect();
        conv::frozen(vm, list)
    })
}
fn plugins(vm: &mut Vm, c: &Call) -> Res<Value> {
    this_navigator(vm, c)?;
    let o = c.this.as_object().expect("just looked");
    let (slot, i) = if c.data == 0 {
        (page(vm).slots.slot_b, &PLUGIN_ARRAY)
    } else {
        (page(vm).slots.slot_c, &MIME_TYPE_ARRAY)
    };
    idl::same(vm, o, slot, |vm| Ok(idl::single(vm, i).into()))
}
/// Sends something without waiting for the answer, as pages do on leaving.
fn send_beacon(vm: &mut Vm, c: &Call) -> Res<Value> {
    use crate::fetch::{body, headers, load};
    this_navigator(vm, c)?;
    crate::idl::need(vm, c, 1)?;
    let (url, data) = (c.arg(vm, 0), c.arg(vm, 1));
    let url = conv::usv(vm, url)?;
    let doc = page(vm).doc();
    let base = Url::parse(&crate::document::base_url(vm, doc), None);
    let there = Url::parse(&url.to_str(), base.as_ref());
    let there = there.filter(|u| matches!(&*u.scheme, "http" | "https"));
    let Some(there) = there else {
        return Err(vm.type_error(&format!("'{url}' is not an address to send to.")));
    };
    let r = vm.realm();
    let p = page(vm);
    let is_refused =
        crate::safe::instead(p, r, &there, false).is_none() && crate::safe::refuses(p, r, &there);
    if is_refused {
        return Ok(Value::FALSE);
    }
    let mut ask = load::Ask::get(there);
    ask.method = "POST".into();
    ask.mode = load::Mode::NoCors;
    ask.credentials = load::Credentials::Include;
    ask.keepalive = true;
    ask.initiator = "beacon";
    if !data.is_nullish() {
        let (data, kind) = body::extract_data(vm, data)?;
        if data.len() > load::room_to_outlive(vm) {
            return Ok(Value::FALSE);
        }
        if let Some(kind) = kind {
            if !headers::is_safelisted("content-type", &kind) {
                ask.mode = load::Mode::Cors;
            }
            ask.headers.push(("Content-Type".into(), kind));
        }
        ask.body = Some(std::sync::Arc::new(data));
    }
    load::start(vm, ask, load::nobody, Value::UNDEFINED);
    Ok(Value::TRUE)
}
/// Only there when nobody can have changed the page on its way.
static CLIPBOARD: &[Attr] = &[ro("clipboard", |vm, c| {
    this_navigator(vm, c)?;
    let o = c.this.as_object().expect("just looked");
    let slot = page(vm).slots.slot_d;
    idl::same(vm, o, slot, |vm| {
        Ok(idl::single(vm, &crate::clipboard::CLIPBOARD).into())
    })
})];
/// An ancestor must still be within the original registrable domain.
/// An exact match also permits hosts without a registrable parent.
fn domain_fits(host: &str, wanted: &str) -> bool {
    !wanted.is_empty()
        && (host == wanted
            || host
                .strip_suffix(wanted)
                .is_some_and(|rest| rest.ends_with('.'))
                && crate::suffixes::owned(host).is_some_and(|owner| wanted.len() >= owner.len()))
}

#[test]
fn domains_stop_at_the_registered_name() {
    assert!(domain_fits("a.example.co.uk", "example.co.uk"));
    assert!(domain_fits("a.b.example.com", "b.example.com"));
    assert!(domain_fits("localhost", "localhost"));
    assert!(!domain_fits("a.example.co.uk", "co.uk"));
    assert!(!domain_fits("a.example.com", "ample.com"));
    assert!(!domain_fits("a.github.io", "github.io"));
    assert!(!domain_fits("127.0.0.1", "0.0.1"));
    assert!(!domain_fits("a.example.com", ""));
}

pub fn set_domain(vm: &mut Vm, c: &Call) -> Res<Value> {
    let doc = conv::this_document(vm, c)?;
    let v = c.arg(vm, 0);
    let wanted = conv::usv(vm, v)?.to_str();
    let of_window = page(vm).document == Some(doc);
    let host = page(vm).origin.host();
    let wanted = crate::url::Host::parse(&wanted, true).map_or_else(String::new, |h| h.text());
    if !domain_fits(&host, &wanted) {
        let why = "The page's host is not within this domain.";
        return Err(dom_error(vm, "SecurityError", why));
    }
    let r = vm.realm();
    if !of_window
        || r != MAIN && who(vm).is_none()
        || page(vm).origin.text() == "null"
        || !crate::frame::has_domain(page(vm), r)
    {
        let why = "The document has no domain to change.";
        return Err(dom_error(vm, "SecurityError", why));
    }
    page(vm).origin.set_domain(wanted);
    Ok(Value::UNDEFINED)
}
/// The connection came or went.
pub fn set_online(vm: &mut Vm, online: bool) -> Res<()> {
    if std::mem::replace(&mut page(vm).options.online, online) == online {
        return Ok(());
    }
    let kind = if online { "online" } else { "offline" };
    crate::event::fire(vm, Target::Obj(vm.global), kind, QUIET).map(|_| ())
}

// ---- Where they are found ----

static WINDOW_ATTRS: &[Attr] = &[
    ro("history", kept),
    ro("navigator", kept).with(1),
    ro("clientInformation", kept).with(1).replaceable(),
];
#[derive(Default)]
struct Kept(Vec<Obj>);
impl Part for Kept {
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
        for &o in &self.0 {
            m.object(o);
        }
    }
}
fn kept(vm: &mut Vm, c: &Call) -> Res<Value> {
    Ok(page(vm).part::<Kept>().0[c.data as usize].into())
}
/// `window.location` and `document.location`: writing to it goes there.
static LOCATION_HERE: &[Attr] = &[rw(
    "location",
    |vm, _| Ok(page(vm).part::<Kept>().0[2].into()),
    |vm, c| {
        need(vm, c, 1)?;
        let v = c.arg(vm, 0);
        go_to_text(vm, v, false)?;
        Ok(Value::UNDEFINED)
    },
)];
static DOCUMENT_ATTRS: &[Attr] = &[
    rw("cookie", as_owner!(cookie), as_owner!(set_cookie)),
    // The page's document has one of its own. The others are not anywhere.
    ro("location", |_, _| Ok(Value::NULL)),
];

/// Gives a document that a script has made the `location` that every document
/// has as its own. This one leads nowhere.
pub fn on_made(vm: &mut Vm, doc: Obj) {
    let get = kept_function(vm, 3, "get location", 0, |_, _| Ok(Value::NULL));
    let set = kept_function(vm, 4, "set location", 1, |vm, _| {
        Err(vm.type_error("The document is not in a window."))
    });
    let pair = vm.heap.pair(get.into(), set.into());
    let key = vm.intern("location");
    vm.put_new(doc, key, pair, attr::E | attr::ACCESSOR);
}
/// The same function for all who ask, made when somebody does.
fn kept_function(vm: &mut Vm, at: usize, name: &str, needs: u8, run: NativeFn) -> Obj {
    if let Some(&f) = page(vm).part::<Kept>().0.get(at) {
        return f;
    }
    let name = vm.intern(name);
    let f = vm.new_native_data(name, needs, run, 0);
    page(vm).part::<Kept>().0.push(f);
    f
}
fn cookie_address(vm: &mut Vm, c: &Call) -> Res<Option<String>> {
    let doc = conv::this_document(vm, c)?;
    cookies_at(vm, doc)
}
/// The address whose cookies a document sees. `None` if it has none.
pub(crate) fn cookies_at(vm: &mut Vm, doc: NodeId) -> Res<Option<String>> {
    if page(vm).document != Some(doc) {
        return Ok(None);
    }
    if matches!(page(vm).origin, Origin::Opaque(n) if n > 0) {
        return Err(dom_error(
            vm,
            "SecurityError",
            "A page in a sandbox has no cookies.",
        ));
    }
    let url = Url::parse(&crate::windows::address(vm), None).unwrap_or_else(|| here(vm));
    // Whoever is only a frame in the page of another site could tell from them
    // who reads it, on every page that it is in.
    let r = vm.realm();
    if crate::asker::is_stranger(page(vm), r) {
        return Ok(None);
    }
    if matches!(&*url.scheme, "http" | "https") {
        return Ok(Some(url.href()));
    }
    if url.origin() == "null" && url.scheme != "about" && url.scheme != "file" {
        return Err(dom_error(
            vm,
            "SecurityError",
            "A page without an origin has no cookies.",
        ));
    }
    Ok(None)
}
fn cookie(vm: &mut Vm, c: &Call) -> Res<Value> {
    let s = match cookie_address(vm, c)? {
        Some(url) => shell(vm).cookies(&url),
        None => String::new(),
    };
    Ok(vm.new_str(&s))
}
fn set_cookie(vm: &mut Vm, c: &Call) -> Res<Value> {
    let url = cookie_address(vm, c)?;
    let v = c.arg(vm, 0);
    let line = conv::usv(vm, v)?.to_str();
    if let Some(url) = url {
        crate::cookie_store::set(vm, &url, &line);
    }
    Ok(Value::UNDEFINED)
}

pub fn install(vm: &mut Vm) {
    for i in [&PLUGIN_ARRAY, &MIME_TYPE_ARRAY] {
        idl::install(vm, i);
    }
    let h = idl::single(vm, &HISTORY);
    if crate::window::is_secure(vm) {
        idl::install(vm, &crate::clipboard::CLIPBOARD);
        idl::install(vm, &crate::clipboard::CLIPBOARD_ITEM);
        let proto = idl::install(vm, &NAVIGATOR);
        idl::members(vm, proto, CLIPBOARD, &[]);
    }
    let n = idl::single(vm, &NAVIGATOR);
    let l = make_location(vm);
    page(vm).part::<Kept>().0 = vec![h, n, l];
    let g = vm.global;
    idl::members(vm, g, WINDOW_ATTRS, &[]);
    idl::fixed_members(vm, g, LOCATION_HERE, &[]);
    let doc = page(vm).doc();
    on_document(vm, doc);
    let proto = idl::install(vm, &crate::document::DOCUMENT);
    idl::members(vm, proto, DOCUMENT_ATTRS, &[]);
}
/// The running window shows another document, whose history is another one too.
pub fn new_document(vm: &mut Vm, doc: NodeId) {
    let h = idl::single(vm, &HISTORY);
    if let Some(old) = page(vm).part::<Kept>().0.first_mut() {
        *old = h;
    }
    on_document(vm, doc);
}
/// Gives the document of the running window its own `location`, which cannot
/// be taken from it.
pub fn on_document(vm: &mut Vm, doc: NodeId) {
    if let Some(doc) = crate::page::wrap(vm, doc).as_object() {
        idl::fixed_members(vm, doc, LOCATION_HERE, &[]);
    }
}
