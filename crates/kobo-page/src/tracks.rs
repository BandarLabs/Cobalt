//! The tracks of a recording: subtitles, captions, chapters. They hold cues and
//! are loaded when a page turns them on, though nothing is ever shown of them.

use crate::conv;
use crate::cues::{Cue, TEXT_TRACK_CUE, VTT_CUE, VTT_REGION};
use crate::error::dom_error;
use crate::event::{dispatch, fire, trusted, Target, EVENT, EVENT_TARGET, QUIET, TRACK_EVENT};
use crate::fetch::load::{self, Ask, Mode, News};
use crate::global::this_is;
use crate::handler::on;
use crate::html::{MEDIA, TRACK};
use crate::idl::{
    illegal_this, need, new_object, op, ro, rw, same, Attr, Interface, Method, INTERFACE,
};
use crate::net::Rank;
use crate::page::{page, wrap, Part};
use crate::streams::{host_data, is, of};
use crate::url::Url;
use kobo_dom::{local_name, LocalName, NodeId, Text};
use kobo_js::atom::Atom;
use kobo_js::data::Kind;
use kobo_js::shape::attr;
use kobo_js::{Call, HostClass, Marker, Obj, Prop, Res, Value, Vm};
use std::any::Any;
use std::collections::{HashMap, HashSet};

const MODES: [&str; 3] = ["disabled", "hidden", "showing"];

struct Track {
    kind: String,
    label: Text,
    language: Text,
    /// An index into [`MODES`].
    mode: usize,
    /// The object of the `track` element this belongs to.
    element: Option<Obj>,
    /// The object of the player it is part of.
    media: Option<Obj>,
    cues: Obj,
    active: Obj,
}
host_data!(Track, |s, m| {
    for o in [s.element, s.media].into_iter().flatten() {
        m.object(o);
    }
    m.object(s.cues);
    m.object(s.active);
});

/// Lists that scripts read by number, and what is on its way.
#[derive(Default)]
struct Tracks {
    class: u16,
    last: u32,
    lists: HashMap<u32, (Obj, Vec<Obj>)>,
    /// How far each `track` element has come: the state, and a count of the
    /// attempts.
    states: HashMap<NodeId, (u8, u32)>,
    /// Players whose usual tracks are soon to be turned on.
    asked: HashSet<Obj>,
    coming: HashMap<(NodeId, u32), Vec<u8>>,
}
impl Part for Tracks {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        for (_, all) in self.lists.values() {
            all.iter().for_each(|&o| m.object(o));
        }
    }
    fn swept(&mut self, m: &Marker) {
        self.lists.retain(|_, l| m.has_object(l.0));
    }
    fn nodes(&self) -> Vec<NodeId> {
        self.coming.keys().map(|c| c.0).collect()
    }
    fn freed(&mut self, gone: &dyn Fn(NodeId) -> bool) {
        self.states.retain(|&n, _| !gone(n));
    }
}
fn state(vm: &mut Vm) -> &mut Tracks {
    page(vm).part()
}

fn new_list(vm: &mut Vm, i: &'static Interface) -> Obj {
    let proto = crate::idl::install(vm, i);
    let s = state(vm);
    s.last += 1;
    let (class, id) = (s.class, s.last);
    let o = vm.new_with(proto, Kind::Page { class, id });
    vm.root(o.into());
    state(vm).lists.insert(id, (o, Vec::new()));
    o
}
fn id_of(vm: &mut Vm, v: Value) -> Option<u32> {
    let class = state(vm).class;
    match vm.heap.obj(v.as_object()?).kind {
        Kind::Page { class: c, id } if c == class => Some(id),
        _ => None,
    }
}
fn items(vm: &mut Vm, o: Obj) -> &mut Vec<Obj> {
    let id = id_of(vm, o.into()).expect("one of our lists");
    &mut state(vm).lists.entry(id).or_insert((o, Vec::new())).1
}
fn listed(vm: &mut Vm, c: &Call) -> Res<Vec<Obj>> {
    let Some(id) = id_of(vm, c.this) else {
        return illegal_this(vm);
    };
    Ok(state(vm).lists.get(&id).map_or(Vec::new(), |l| l.1.clone()))
}
fn length(vm: &mut Vm, c: &Call) -> Res<Value> {
    let Some(id) = id_of(vm, c.this) else {
        return illegal_this(vm);
    };
    let count = state(vm).lists.get(&id).map_or(0, |l| l.1.len());
    Ok(Value::from_usize(count))
}
fn at_index(vm: &mut Vm, _: Obj, id: u32, key: Atom) -> Res<Option<Prop>> {
    let Some(i) = vm.array_index(key) else {
        return Ok(None);
    };
    let list = state(vm).lists.get(&id);
    let o = list.and_then(|l| l.1.get(i as usize)).copied();
    Ok(o.map(|o| Prop::data(o.into(), attr::E | attr::C)))
}
/// `getCueById` and `getTrackById`.
fn by_id(vm: &mut Vm, c: &Call) -> Res<Value> {
    let all = listed(vm, c)?;
    need(vm, c, 1)?;
    let v = c.arg(vm, 0);
    let id = conv::text(vm, v)?;
    for o in all {
        let own = if is::<Cue>(vm, o.into()).is_some() {
            // A cue without a name is not found by having none.
            if id.is_empty() {
                return Ok(Value::NULL);
            }
            of::<Cue>(vm, o).id.clone()
        } else {
            track_id(vm, o)
        };
        if own == id {
            return Ok(o.into());
        }
    }
    Ok(Value::NULL)
}
static TEXT_TRACK_LIST: Interface = Interface {
    name: "TextTrackList",
    parent: Some(&EVENT_TARGET),
    attrs: &[
        ro("length", length),
        on("onchange"),
        on("onaddtrack"),
        on("onremovetrack"),
    ],
    methods: &[op("getTrackById", 1, by_id)],
    later: Some(crate::lists::iterable_values),
    ..INTERFACE
};
static TEXT_TRACK_CUE_LIST: Interface = Interface {
    name: "TextTrackCueList",
    attrs: &[ro("length", length)],
    methods: &[op("getCueById", 1, by_id)],
    later: Some(crate::lists::iterable_values),
    ..INTERFACE
};
static TEXT_TRACK: Interface = Interface {
    name: "TextTrack",
    parent: Some(&EVENT_TARGET),
    attrs: &[
        ro("kind", |vm, c| {
            let t = this(vm, c)?;
            let kind = match element_of(vm, t) {
                Some(n) => crate::reflect::track_kind(&page(vm).dom, n).to_string(),
                None => of::<Track>(vm, t).kind.clone(),
            };
            Ok(vm.new_str(&kind))
        }),
        ro("label", said).with(0),
        ro("language", said).with(1),
        ro("id", |vm, c| {
            let t = this(vm, c)?;
            let id = track_id(vm, t);
            Ok(conv::value(vm, &id))
        }),
        ro("inBandMetadataTrackDispatchType", |vm, c| {
            this(vm, c)?;
            Ok(vm.new_str(""))
        }),
        rw(
            "mode",
            |vm, c| {
                let t = this(vm, c)?;
                let mode = of::<Track>(vm, t).mode;
                Ok(vm.new_str(MODES[mode]))
            },
            |vm, c| {
                let t = this(vm, c)?;
                let v = c.arg(vm, 0);
                let word = conv::text(vm, v)?.to_str();
                if let Some(mode) = MODES.iter().position(|m| *m == word) {
                    set_mode(vm, t, mode);
                }
                Ok(Value::UNDEFINED)
            },
        ),
        ro("cues", |vm, c| {
            let t = this(vm, c)?;
            let t = of::<Track>(vm, t);
            Ok(if t.mode == 0 {
                Value::NULL
            } else {
                t.cues.into()
            })
        }),
        ro("activeCues", |vm, c| {
            let t = this(vm, c)?;
            let t = of::<Track>(vm, t);
            Ok(if t.mode == 0 {
                Value::NULL
            } else {
                t.active.into()
            })
        }),
        on("oncuechange"),
    ],
    methods: &[
        op("addCue", 1, |vm, c| {
            let t = this(vm, c)?;
            let cue = cue_argument(vm, c)?;
            if let Some(before) = of::<Cue>(vm, cue).track {
                remove_cue(vm, before, cue);
            }
            of::<Cue>(vm, cue).track = Some(t);
            let list = of::<Track>(vm, t).cues;
            items(vm, list).push(cue);
            sort(vm, t);
            Ok(Value::UNDEFINED)
        }),
        op("removeCue", 1, |vm, c| {
            let t = this(vm, c)?;
            let cue = cue_argument(vm, c)?;
            if of::<Cue>(vm, cue).track != Some(t) {
                let why = "The cue is not in this track.";
                return Err(dom_error(vm, "NotFoundError", why));
            }
            remove_cue(vm, t, cue);
            Ok(Value::UNDEFINED)
        }),
    ],
    ..INTERFACE
};

fn this(vm: &mut Vm, c: &Call) -> Res<Obj> {
    match is::<Track>(vm, c.this) {
        Some(t) => Ok(t),
        None => illegal_this(vm),
    }
}
fn element_of(vm: &mut Vm, t: Obj) -> Option<NodeId> {
    let e = of::<Track>(vm, t).element?;
    conv::as_node(vm, e.into())
}
fn said(vm: &mut Vm, c: &Call) -> Res<Value> {
    let t = this(vm, c)?;
    let name = if c.data == 0 { "label" } else { "srclang" };
    let text = match element_of(vm, t) {
        Some(n) => {
            let own = page(vm).dom.attr(n, &LocalName::from(name));
            own.cloned().unwrap_or_default()
        }
        None if c.data == 0 => of::<Track>(vm, t).label.clone(),
        None => of::<Track>(vm, t).language.clone(),
    };
    Ok(conv::value(vm, &text))
}
fn track_id(vm: &mut Vm, t: Obj) -> Text {
    let n = element_of(vm, t);
    let id = n.and_then(|n| page(vm).dom.attr(n, &local_name!("id")).cloned());
    id.unwrap_or_default()
}
fn cue_argument(vm: &mut Vm, c: &Call) -> Res<Obj> {
    need(vm, c, 1)?;
    let v = c.arg(vm, 0);
    match is::<Cue>(vm, v) {
        Some(o) => Ok(o),
        None => Err(vm.type_error("The value is not of type 'TextTrackCue'.")),
    }
}
fn remove_cue(vm: &mut Vm, t: Obj, cue: Obj) {
    let list = of::<Track>(vm, t).cues;
    items(vm, list).retain(|&o| o != cue);
    of::<Cue>(vm, cue).track = None;
}
/// Puts the cues of a track into the order of their times.
pub fn sort(vm: &mut Vm, t: Obj) {
    let list = of::<Track>(vm, t).cues;
    let mut all: Vec<(f64, f64, Obj)> = Vec::new();
    for o in items(vm, list).clone() {
        let cue = of::<Cue>(vm, o);
        all.push((cue.start, cue.end, o));
    }
    all.sort_by(|a, b| a.0.total_cmp(&b.0).then(b.1.total_cmp(&a.1)));
    *items(vm, list) = all.into_iter().map(|x| x.2).collect();
}

fn new_track(vm: &mut Vm) -> Obj {
    let cues = new_list(vm, &TEXT_TRACK_CUE_LIST);
    let active = new_list(vm, &TEXT_TRACK_CUE_LIST);
    let data = Track {
        kind: String::new(),
        label: Text::new(),
        language: Text::new(),
        mode: 0,
        element: None,
        media: None,
        cues,
        active,
    };
    new_object(vm, &TEXT_TRACK, data)
}
/// The track of a `track` element.
fn track_of(vm: &mut Vm, n: NodeId) -> Obj {
    let e = wrap(vm, n).as_object().expect("an element");
    let slot = page(vm).slots.track;
    let made = same(vm, e, slot, |vm| {
        let t = new_track(vm);
        of::<Track>(vm, t).element = Some(e);
        Ok(t.into())
    });
    made.ok()
        .and_then(Value::as_object)
        .expect("making it cannot fail")
}
fn list_of(vm: &mut Vm, media: Obj) -> Obj {
    let slot = page(vm).slots.tracks;
    let made = same(vm, media, slot, |vm| {
        Ok(new_list(vm, &TEXT_TRACK_LIST).into())
    });
    made.ok()
        .and_then(Value::as_object)
        .expect("making it cannot fail")
}

/// Says on a list that a track came or went, once the script is done.
fn tell(vm: &mut Vm, list: Obj, kind: &str, track: Option<Obj>) {
    let kind = vm.new_str(kind);
    vm.root(kind);
    let track = track.map_or(Value::NULL, Value::from);
    let job = vm.new_array(vec![list.into(), kind, track]);
    crate::task::queue(
        vm,
        |vm, job| {
            let v = vm.collect(job)?;
            let Some(list) = v[0].as_object() else {
                return Ok(());
            };
            let kind = vm.to_text(v[1])?;
            let e = if v[2].is_null() {
                trusted(vm, &EVENT, &kind, QUIET, &[])
            } else {
                trusted(vm, &TRACK_EVENT, &kind, QUIET, &[("track", v[2])])
            };
            dispatch(vm, Target::Obj(list), e).map(|_| ())
        },
        job.into(),
    );
}
fn set_mode(vm: &mut Vm, t: Obj, mode: usize) {
    if std::mem::replace(&mut of::<Track>(vm, t).mode, mode) == mode {
        return;
    }
    if let Some(m) = of::<Track>(vm, t).media {
        let list = list_of(vm, m);
        tell(vm, list, "change", None);
    }
    if let Some(n) = element_of(vm, t) {
        load(vm, n, false);
    }
}

/// A `track` came into a player.
pub fn added(vm: &mut Vm, media: NodeId, n: NodeId) {
    let m = wrap(vm, media).as_object().expect("an element");
    let t = track_of(vm, n);
    if of::<Track>(vm, t).media == Some(m) {
        return;
    }
    of::<Track>(vm, t).media = Some(m);
    let list = list_of(vm, m);
    // Those of elements stand in their order, before those that scripts made.
    let mut at = 0;
    let mut before = page(vm).dom.prev(n);
    while let Some(b) = before {
        if page(vm).dom.is_html(b, &local_name!("track")) {
            let b = track_of(vm, b);
            // Those that come together come one after the other.
            if let Some(i) = items(vm, list).iter().rposition(|&o| o == b) {
                at = i + 1;
                break;
            }
        }
        before = page(vm).dom.prev(b);
    }
    items(vm, list).insert(at, t);
    tell(vm, list, "addtrack", Some(t));
    load(vm, n, false);
    if page(vm).dom.has_attr(n, &local_name!("default")) && state(vm).asked.insert(m) {
        crate::task::queue(vm, by_default, m.into());
    }
}
/// Turns on the tracks that the page marks as the usual ones, unless a script
/// or an earlier one was first.
fn by_default(vm: &mut Vm, media: Value) -> Res<()> {
    let Some(m) = media.as_object() else {
        return Ok(());
    };
    state(vm).asked.remove(&m);
    let list = list_of(vm, m);
    let all = items(vm, list).clone();
    let mut seen = Vec::new();
    for t in all {
        let Some(n) = element_of(vm, t) else {
            continue;
        };
        let kind = crate::reflect::track_kind(&page(vm).dom, n);
        // Subtitles and captions are alternatives of each other.
        let group = if kind == "captions" {
            "subtitles"
        } else {
            kind
        };
        // What is only there for scripts does not stand in the way of another.
        let first = kind == "metadata" || !seen.contains(&group);
        let mode = of::<Track>(vm, t).mode;
        if mode != 0 {
            seen.push(group);
            continue;
        }
        if first && page(vm).dom.has_attr(n, &local_name!("default")) {
            seen.push(group);
            set_mode(vm, t, if kind == "metadata" { 1 } else { 2 });
        }
    }
    Ok(())
}
pub fn removed(vm: &mut Vm, media: NodeId, all: &[NodeId]) {
    let mut gone = HashSet::new();
    let mut order = Vec::new();
    let mut player = None;
    for &n in all {
        if !page(vm).dom.is_html(n, &local_name!("track")) {
            continue;
        }
        let m = wrap(vm, media).as_object().expect("an element");
        let t = track_of(vm, n);
        if of::<Track>(vm, t).media == Some(m) {
            of::<Track>(vm, t).media = None;
            gone.insert(t);
            order.push(t);
            player = Some(m);
        }
    }
    let Some(m) = player else { return };
    let list = list_of(vm, m);
    items(vm, list).retain(|o| !gone.contains(o));
    for t in order {
        tell(vm, list, "removetrack", Some(t));
    }
}
fn leave(vm: &mut Vm, media: Obj, t: Obj) {
    of::<Track>(vm, t).media = None;
    let list = list_of(vm, media);
    items(vm, list).retain(|&o| o != t);
    tell(vm, list, "removetrack", Some(t));
}
/// `src` was set.
pub fn source_changed(vm: &mut Vm, n: NodeId) {
    load(vm, n, true);
}

// ---- Loading ----

const LOADING: u8 = 1;
const LOADED: u8 = 2;
const FAILED: u8 = 3;
/// The script that asked for it is not done yet, which looks like nothing.
const WAITING: u8 = 4;

/// Fetches the file of a track that is turned on and in a player.
fn load(vm: &mut Vm, n: NodeId, anew: bool) {
    let (now, turn) = state(vm).states.get(&n).copied().unwrap_or_default();
    if now != 0 && !anew {
        return;
    }
    let t = track_of(vm, n);
    if anew {
        state(vm).states.insert(n, (0, turn + 1));
        if now == LOADING {
            // What was on its way will never come.
            lost(vm, n);
        }
        let list = of::<Track>(vm, t).cues;
        for cue in std::mem::take(items(vm, list)) {
            of::<Cue>(vm, cue).track = None;
        }
    }
    let track = of::<Track>(vm, t);
    if track.mode == 0 || track.media.is_none() {
        return;
    }
    let turn = turn + 1;
    state(vm).states.insert(n, (WAITING, turn));
    let node = wrap(vm, n);
    let job = vm.new_array(vec![node, Value::from_u32(turn)]);
    crate::task::microtask(vm, fetch, job.into());
}
/// Tells a `track` once the script is done that a file of its did not come.
fn lost(vm: &mut Vm, n: NodeId) {
    let node = wrap(vm, n);
    crate::task::queue(
        vm,
        |vm, node| {
            let n = conv::node(vm, node)?;
            fire(vm, Target::Node(n), "error", QUIET).map(|_| ())
        },
        node,
    );
}
fn is_current(vm: &mut Vm, n: NodeId, turn: u32) -> bool {
    state(vm).states.get(&n) == Some(&(LOADING, turn))
}
fn fetch(vm: &mut Vm, job: Value) -> Res<()> {
    let v = vm.collect(job)?;
    let n = conv::node(vm, v[0])?;
    let turn = vm.to_uint32(v[1])?;
    if state(vm).states.get(&n) != Some(&(WAITING, turn)) {
        return Ok(());
    }
    state(vm).states.insert(n, (LOADING, turn));
    let src = page(vm).dom.attr(n, &local_name!("src")).cloned();
    let address = src
        .filter(|s| !s.is_empty())
        .and_then(|s| crate::html::address(vm, n, &s))
        .filter(|u| crate::csp::may_show(vm, n, crate::csp::What::Media, u));
    let Some(url) = address else {
        finish(vm, n, turn, None);
        return Ok(());
    };
    let Some(mut url) = Url::parse(&url, None) else {
        finish(vm, n, turn, None);
        return Ok(());
    };
    crate::blob::hold(vm, &mut url);
    // Its text can be read by the page, so another site has to agree, which it
    // is only asked when the player says so.
    let p = page(vm);
    let player = p.dom.parent(n);
    let across = player.and_then(|m| p.dom.attr(m, &local_name!("crossorigin")));
    let mut ask = Ask::of_element(url, across, Mode::SameOrigin);
    ask.initiator = "track";
    ask.rank = Rank::Later;
    load::start(vm, ask, hear, job);
    Ok(())
}
fn hear(vm: &mut Vm, job: Value, news: News) -> Res<()> {
    let v = vm.collect(job)?;
    let whose = (conv::node(vm, v[0])?, vm.to_uint32(v[1])?);
    let good = match news {
        News::Sent(_) => return Ok(()),
        News::Head(answer, _) => {
            if (200..300).contains(&answer.status) {
                state(vm).coming.insert(whose, Vec::new());
            }
            return Ok(());
        }
        News::Data(d) => {
            if let Some(body) = state(vm).coming.get_mut(&whose) {
                body.extend_from_slice(d);
            }
            return Ok(());
        }
        News::Done => true,
        News::Failed(_) | News::Stopped => false,
    };
    let body = state(vm).coming.remove(&whose).filter(|_| good);
    finish(vm, whose.0, whose.1, body);
    Ok(())
}
fn finish(vm: &mut Vm, n: NodeId, turn: u32, body: Option<Vec<u8>>) {
    if !is_current(vm, n, turn) {
        return;
    }
    let cues = body.and_then(|b| crate::cues::read(&b));
    let good = cues.is_some();
    let t = track_of(vm, n);
    let list = of::<Track>(vm, t).cues;
    for mut cue in cues.unwrap_or_default() {
        cue.track = Some(t);
        let o = new_object(vm, &VTT_CUE, cue);
        items(vm, list).push(o);
    }
    sort(vm, t);
    let node = wrap(vm, n);
    let job = vm.new_array(vec![node, Value::from_u32(turn), Value::bool(good)]);
    crate::task::queue(
        vm,
        |vm, job| {
            let v = vm.collect(job)?;
            let n = conv::node(vm, v[0])?;
            let turn = vm.to_uint32(v[1])?;
            if !is_current(vm, n, turn) {
                return Ok(());
            }
            let good = v[2] == Value::TRUE;
            let now = if good { LOADED } else { FAILED };
            state(vm).states.insert(n, (now, turn));
            let kind = if good { "load" } else { "error" };
            fire(vm, Target::Node(n), kind, QUIET).map(|_| ())
        },
        job.into(),
    );
}

pub static STATES: &[(&str, u32)] = &[("NONE", 0), ("LOADING", 1), ("LOADED", 2), ("ERROR", 3)];

pub fn install(vm: &mut Vm) {
    for i in [
        &TEXT_TRACK_LIST,
        &TEXT_TRACK,
        &TEXT_TRACK_CUE_LIST,
        &TEXT_TRACK_CUE,
        &VTT_CUE,
        &VTT_REGION,
    ] {
        crate::idl::install(vm, i);
    }
    let class = page(vm).claim_class("cues");
    state(vm).class = class;
    crate::lists::set_class(
        vm,
        class,
        HostClass {
            behind: true,
            item: None,
            get: at_index,
            set: Some(|vm, _, _, key, _| Ok(vm.array_index(key).map(|_| false))),
            delete: Some(|vm, o, id, key| Ok(at_index(vm, o, id, key)?.map(|_| false))),
            keys: Some(|vm, _, id| {
                let n = state(vm).lists.get(&id).map_or(0, |l| l.1.len() as u32);
                (0..n).map(Atom::from_index).collect()
            }),
        },
    );
    let media = crate::idl::install(vm, &MEDIA);
    crate::idl::more_members(vm, media, MEDIA_ATTRS, MEDIA_METHODS);
    let track = crate::idl::install(vm, &TRACK);
    crate::idl::more_members(vm, track, TRACK_ATTRS, &[]);
}
static MEDIA_ATTRS: &[Attr] = &[ro("textTracks", |vm, c| {
    this_is(vm, c, &MEDIA)?;
    let m = c.this.as_object().expect("an element");
    Ok(list_of(vm, m).into())
})];
static MEDIA_METHODS: &[Method] = &[
    op("addTextTrack", 1, add),
    op("removeTextTrack", 1, |vm, c| {
        this_is(vm, c, &MEDIA)?;
        need(vm, c, 1)?;
        let v = c.arg(vm, 0);
        let Some(t) = is::<Track>(vm, v) else {
            return Err(vm.type_error("The value is not of type 'TextTrack'."));
        };
        let media = c.this.as_object().expect("an element");
        let track = of::<Track>(vm, t);
        if track.media != Some(media) || track.element.is_some() {
            let why = "The track was not added to this by addTextTrack.";
            return Err(dom_error(vm, "NotFoundError", why));
        }
        leave(vm, media, t);
        Ok(Value::UNDEFINED)
    }),
];
static TRACK_ATTRS: &[Attr] = &[
    ro("track", |vm, c| {
        let n = this_is(vm, c, &TRACK)?;
        Ok(track_of(vm, n).into())
    }),
    ro("readyState", |vm, c| {
        let n = this_is(vm, c, &TRACK)?;
        let s = state(vm).states.get(&n).map_or(0, |s| s.0 % WAITING);
        Ok(Value::int(s.into()))
    }),
];
fn add(vm: &mut Vm, c: &Call) -> Res<Value> {
    this_is(vm, c, &MEDIA)?;
    need(vm, c, 1)?;
    let v = c.arg(vm, 0);
    let kind = conv::text(vm, v)?.to_str();
    if !crate::reflect::is_track_kind(&kind) {
        return Err(vm.type_error("There is no such kind of track."));
    }
    let mut words = [Text::new(), Text::new()];
    for (i, w) in words.iter_mut().enumerate() {
        let v = c.arg(vm, i + 1);
        if !v.is_undefined() {
            *w = conv::text(vm, v)?;
        }
    }
    let t = new_track(vm);
    let media = c.this.as_object().expect("an element");
    let [label, language] = words;
    let data = of::<Track>(vm, t);
    (data.kind, data.label, data.language) = (kind, label, language);
    (data.mode, data.media) = (1, Some(media));
    let list = list_of(vm, media);
    items(vm, list).push(t);
    tell(vm, list, "addtrack", Some(t));
    Ok(t.into())
}
