//! The window: the global object of a page's scripts.

use crate::ask::{ask, Ask, Navigation};
use crate::conv;
use crate::event::EVENT_TARGET;
use crate::frame::popup::{self, Features};
use crate::frame::{self, Goal};
use crate::idl::{op, ro, rw, single, this_single, Attr, Interface, Method, INTERFACE};
use crate::lists::Query;
use crate::page::{page, wrap, Page, Part};
use crate::shell::shell;
use crate::url::Url;
use crate::windows::{self, realm_around, MAIN};
use kobo_dom::{local_name, NodeId, Text};
use kobo_js::atom::Atom;
use kobo_js::data::Kind;
use kobo_js::heap::flag;
use kobo_js::shape::attr;
use kobo_js::{Call, HostClass, Marker, Obj, Places, Prop, Res, Value, Vm};
use std::any::Any;
use std::rc::Rc;

pub static WINDOW: Interface = Interface {
    name: "Window",
    parent: Some(&EVENT_TARGET),
    consts: &[("TEMPORARY", 0), ("PERSISTENT", 1)],
    ..INTERFACE
};

/// Workers have it too.
pub const REPORT_ERROR: Method = op("reportError", 1, |vm, c| {
    crate::idl::need(vm, c, 1)?;
    let v = c.arg(vm, 0);
    vm.throw_here();
    crate::script::report(vm, v)?;
    Ok(Value::UNDEFINED)
});
static ATTRS: &[Attr] = &[
    ro("window", this_window),
    ro("top", above).with(1),
    ro("self", this_window).replaceable(),
    ro("frames", this_window).replaceable(),
    ro("parent", above).with(0).replaceable(),
    ro("document", |vm, _| {
        let doc = page(vm).doc();
        Ok(wrap(vm, doc))
    }),
    ro("event", |vm, _| Ok(page(vm).events.now)).replaceable(),
    ro("origin", |vm, _| {
        let o = crate::handler::page_origin(vm);
        Ok(vm.new_str(&o))
    })
    .replaceable(),
    ro("isSecureContext", |vm, _| Ok(Value::bool(is_secure(vm)))),
    ro("crossOriginIsolated", |vm, _| {
        Ok(Value::bool(crate::isolation::is_apart(vm)))
    }),
    ro("originAgentCluster", |vm, _| {
        Ok(Value::bool(page(vm).origin.is_apart()))
    }),
    ro("closed", |vm, _| {
        let r = vm.realm();
        let p = page(vm);
        Ok(Value::bool(
            !frame::is_live(p, r) || popup::is_closing(p, r),
        ))
    }),
    ro("length", |vm, _| {
        let r = vm.realm();
        Ok(Value::from_usize(frame::count(page(vm), r)))
    })
    .replaceable(),
    ro("frameElement", |vm, _| {
        let p = page(vm);
        let seen = frame::frame_at(p, p.realm).filter(|&n| {
            let around = p.origin_of(realm_around(p, n));
            popup::of(p, n).is_none() && around.is_some_and(|o| o.may_look(&p.origin))
        });
        Ok(crate::page::wrap_or_null(vm, seen))
    }),
    ro("innerWidth", size).with(0).replaceable(),
    ro("innerHeight", size).with(1).replaceable(),
    ro("outerWidth", size).with(0).replaceable(),
    ro("outerHeight", size).with(1).replaceable(),
    ro("devicePixelRatio", size).with(2).replaceable(),
    ro("screenX", corner).with(0).replaceable(),
    ro("screenY", corner).with(1).replaceable(),
    ro("screenLeft", corner).with(0).replaceable(),
    ro("screenTop", corner).with(1).replaceable(),
    ro("locationbar", bar).with(0).replaceable(),
    ro("menubar", bar).with(1).replaceable(),
    ro("personalbar", bar).with(2).replaceable(),
    ro("scrollbars", bar).with(3).replaceable(),
    ro("statusbar", bar).with(4).replaceable(),
    ro("toolbar", bar).with(5).replaceable(),
    ro("external", bar).with(6).replaceable(),
    rw("name", label, set_label).with(0),
    rw("status", label, set_label).with(1),
    rw("opener", |vm, _| Ok(popup::opener(vm)), set_opener),
];
/// Asks a person for something, for which the script that runs is not to blame.
fn paused<T>(vm: &mut Vm, ask: impl FnOnce(&mut Vm) -> T) -> T {
    let from = kobo_js::clock::now();
    let out = ask(vm);
    crate::performance::waited(page(vm), kobo_js::clock::now() - from);
    out
}
static METHODS: &[Method] = &[
    op("alert", 0, |vm, c| {
        let v = c.arg(vm, 0);
        let s = if c.argc == 0 {
            String::new()
        } else {
            vm.to_text(v)?.to_string()
        };
        crate::console::line(vm, &s);
        paused(vm, |vm| shell(vm).alert(&s));
        Ok(Value::UNDEFINED)
    }),
    op("confirm", 0, |vm, c| {
        let s = message(vm, c, 0)?;
        Ok(Value::bool(paused(vm, |vm| shell(vm).confirm(&s))))
    }),
    op("prompt", 0, |vm, c| {
        let s = message(vm, c, 0)?;
        let preset = message(vm, c, 1)?;
        Ok(match paused(vm, |vm| shell(vm).prompt(&s, &preset)) {
            Some(s) => vm.new_str(&s),
            None => Value::NULL,
        })
    }),
    op("print", 0, |vm, _| {
        ask(vm, Ask::Print);
        Ok(Value::UNDEFINED)
    }),
    op("open", 0, open),
    REPORT_ERROR,
    op("close", 0, |vm, _| {
        // What is in a frame cannot be closed.
        if vm.realm() == MAIN {
            ask(vm, Ask::Close);
        } else {
            popup::close_this(vm);
        }
        Ok(Value::UNDEFINED)
    }),
    op("requestResize", 0, |vm, _| {
        crate::frame::sizing::ask(vm).map(|()| Value::UNDEFINED)
    }),
    op("stop", 0, |vm, _| {
        crate::fetch::load::stop_all(vm);
        crate::navigation::stop(vm)?;
        frame::stop_loading(vm)?;
        Ok(Value::UNDEFINED)
    }),
    op("focus", 0, crate::focus::windows::focus_window),
    op("blur", 0, nothing),
    op("moveTo", 0, set_place).with(0),
    op("moveBy", 0, set_place).with(1),
    op("resizeTo", 0, set_place).with(2),
    op("resizeBy", 0, set_place).with(3),
    op("captureEvents", 0, nothing),
    op("releaseEvents", 0, nothing),
];

/// `moveTo` and the like, which small windows of their own have to themselves.
fn set_place(vm: &mut Vm, c: &Call) -> Res<Value> {
    let mut to = [0; 2];
    for (i, to) in to.iter_mut().enumerate().take(c.argc) {
        let v = c.arg(vm, i);
        *to = conv::long(vm, v)?;
    }
    let r = vm.realm();
    if c.argc < 2 || popup::at(page(vm), r).is_none_or(|w| w.place.bars) {
        return Ok(Value::UNDEFINED);
    }
    popup::set_place(vm, |p| match c.data {
        0 => (p.left, p.top) = (to[0].max(0), to[1].max(0)),
        1 => {
            p.left = p.left.saturating_add(to[0]).max(0);
            p.top = p.top.saturating_add(to[1]).max(0);
        }
        2 => (p.width, p.height) = (to[0], to[1]),
        _ => {
            p.width = p.width.saturating_add(to[0]);
            p.height = p.height.saturating_add(to[1]);
        }
    });
    Ok(Value::UNDEFINED)
}
/// Where the window is on the screen, which the page itself has all of.
fn corner(vm: &mut Vm, c: &Call) -> Res<Value> {
    let r = vm.realm();
    let at = popup::at(page(vm), r).map_or([0; 2], |w| [w.place.left, w.place.top]);
    Ok(Value::int(at[c.data as usize]))
}
fn set_opener(vm: &mut Vm, c: &Call) -> Res<Value> {
    let v = c.arg(vm, 0);
    if v.is_null() {
        popup::forget_opener(vm);
        return Ok(Value::UNDEFINED);
    }
    let (g, key) = (vm.global, vm.intern("opener"));
    vm.create_data_or_throw(g, key, v)?;
    Ok(Value::UNDEFINED)
}
fn nothing(_: &mut Vm, _: &Call) -> Res<Value> {
    Ok(Value::UNDEFINED)
}
fn this_window(vm: &mut Vm, _: &Call) -> Res<Value> {
    Ok(windows::this(vm))
}
/// `parent` and `top`. A window that is no longer shown has neither.
fn above(vm: &mut Vm, c: &Call) -> Res<Value> {
    let p = page(vm);
    if p.realm == MAIN {
        return Ok(windows::this(vm));
    }
    let Some(n) = frame::frame_at(p, p.realm) else {
        return Ok(Value::NULL);
    };
    let own = p.realm;
    let r = if popup::of(p, n).is_some() {
        own
    } else if c.data == 0 {
        realm_around(p, n)
    } else {
        match popup::top_of(p, Some(n)) {
            Some(top) => frame::ensure(vm, top).unwrap_or(own),
            None => MAIN,
        }
    };
    Ok(windows::seen_from(vm, r, own))
}
/// What one of the members that other sites may use does, with this window as
/// the running one.
pub fn open_member(vm: &mut Vm, name: &str, args: &[Value]) -> Res<Value> {
    let key = vm.intern(name);
    let global = vm.global;
    // What the scripts of the window have put in its place is not for others.
    let kept = page(vm).part::<Around>().open.iter().find(|x| x.0 == key);
    let Some(&(_, f)) = kept else {
        return vm.get(global, key);
    };
    vm.call(f.into(), global.into(), args)
}
fn size(vm: &mut Vm, c: &Call) -> Res<Value> {
    let p = page(vm);
    if let Some(doc) = p.document.filter(|_| p.realm != MAIN && c.data < 2) {
        // How large the frame is hangs on the page around it.
        crate::layout::wait_for(vm, crate::layout::What::Boxes)?;
        crate::layout::refresh_for_script(vm);
        let s = crate::css::watch::screen_of(vm, doc);
        let side = if c.data == 0 { s.width } else { s.height };
        return Ok(Value::num(side.round()));
    }
    let o = &page(vm).options;
    Ok(match c.data {
        0 => Value::from_u32(o.width),
        1 => Value::from_u32(o.height),
        _ => Value::num(o.scale),
    })
}
fn message(vm: &mut Vm, c: &Call, i: usize) -> Res<String> {
    let v = c.arg(vm, i);
    if v.is_undefined() {
        return Ok(String::new());
    }
    Ok(vm.to_text(v)?.to_string())
}
/// Whether nobody between here and the page's server can have changed it, or a
/// page that it is in.
pub fn is_secure(vm: &mut Vm) -> bool {
    if let Some(secure) = crate::workers::is_secure(vm) {
        return secure;
    }
    let p = page(vm);
    let mut doc = p.document;
    while let Some(d) = doc {
        if !comes_safely(&windows::address_of(p, d)) || crate::frame::popup::is_unsafe(p, d) {
            return false;
        }
        doc = crate::frame::around(p, d).map(|n| p.dom.node(n).doc);
    }
    p.document.is_some()
}
pub fn comes_safely(url: &str) -> bool {
    // What a page has made itself is as safe as that page.
    let url = url.strip_prefix("blob:").unwrap_or(url);
    let Some(u) = Url::parse(url, None) else {
        return false;
    };
    let host = u.hostname();
    matches!(&*u.scheme, "https" | "wss" | "file" | "data")
        || host == "localhost"
        || host.ends_with(".localhost")
        || host == "[::1]"
        || host.starts_with("127.") && matches!(u.host, Some(crate::url::Host::V4(_)))
}

fn open(vm: &mut Vm, c: &Call) -> Res<Value> {
    let url = message(vm, c, 0)?;
    let target = c.arg(vm, 1);
    let target = if target.is_undefined() {
        Text::from("_blank")
    } else {
        conv::text(vm, target)?
    };
    let features = Features::read(&message(vm, c, 2)?);
    let url = if url.is_empty() {
        "about:blank".into()
    } else {
        let v = c.arg(vm, 0);
        crate::location::address_from(vm, v)?
    };
    let empty = c.arg(vm, 0);
    let empty = empty.is_undefined() || message(vm, c, 0)?.is_empty();
    let from = vm.realm();
    let goal = if target.is_empty() {
        Goal::Other
    } else {
        frame::goal(page(vm), from, &target)
    };
    let mut nav = Navigation {
        referrer: !features.has("noreferrer"),
        from: crate::asker::origin(page(vm), from),
        ..Navigation::get(url)
    };
    crate::safe::lead(page(vm), from, None, &mut nav.url);
    // The page that all of this began with is the one that leads there, and is
    // named to where it leads, whichever window it borrows the function from.
    let first = crate::rest::entry(vm).filter(|&r| vm.has_realm(r));
    let by = first.filter(|&r| crate::windows::may_look(page(vm), from, r));
    let by = by.unwrap_or(from);
    let own_window = matches!(goal, Goal::Other);
    let p = page(vm);
    let alone = features.is_alone()
        || own_window
            && (frame::contact::is_alone(p, from)
                || crate::blob::is_from_elsewhere(p, from, &nav.url));
    // A program that shows windows has nothing but the reader's own wish to go
    // by: a page that opens one by itself wants to show something nobody asked
    // for.
    let own_idea = page(vm).options.shows_windows && !crate::ui::activation(page(vm)).1;
    if matches!(goal, Goal::Other) && own_idea {
        return Ok(Value::NULL);
    }
    let apart = alone && page(vm).options.shows_windows;
    if matches!(goal, Goal::Other) && page(vm).options.popups && !apart {
        let to = Some(nav).filter(|_| !empty);
        let n = popup::open(vm, (from, by), to, &target, &features, alone);
        let window = n.filter(|_| !alone).and_then(|n| frame::window_of(vm, n));
        return Ok(window.unwrap_or(Value::NULL));
    }
    let window = match goal {
        Goal::Page => Some(vm.global_this_of(MAIN)),
        Goal::Frame(n) => frame::window_of(vm, n),
        Goal::Other => None,
    };
    match goal {
        // The window is only looked for.
        Goal::Page | Goal::Frame(_) if empty => {}
        Goal::Page if !frame::may_send(page(vm), from, None) => {}
        Goal::Other if !frame::may_open(page(vm), from) => {}
        Goal::Page => vm.in_realm(MAIN, |vm| crate::location::follow_by(vm, nav, None, from))?,
        Goal::Frame(n) => {
            let named = !is_known(&target);
            if !alone && named {
                popup::used_by(vm, n, from);
            }
            frame::sent(vm, n, nav, by);
        }
        // Where another window opens, if at all, is not for this page to know.
        Goal::Other => {
            nav.target = if target.is_empty() {
                "_blank".into()
            } else {
                target.to_str()
            };
            vm.in_realm(MAIN, |vm| crate::location::follow(vm, nav, None))?;
        }
    }
    // What the words of the standard lead to is there already.
    let known = is_known(&target);
    Ok(window.filter(|_| !alone || known).unwrap_or(Value::NULL))
}
/// Whether a target is one that every page has, whatever its frames are called.
fn is_known(target: &Text) -> bool {
    let known = ["_self", "_parent", "_top"];
    known.iter().any(|k| target.eq_ignore_case(k))
}

// ---- What a window has around it ----

pub static BAR_PROP: Interface = Interface {
    name: "BarProp",
    attrs: &[ro("visible", |vm, c| {
        this_single(vm, c, &BAR_PROP)?;
        // A frame has those of the window that it is in.
        let p = page(vm);
        let own = frame::frame_at(p, p.realm);
        let top = popup::top_of(p, own).and_then(|n| popup::of(p, n));
        let there = frame::is_live(p, p.realm);
        Ok(Value::bool(there && top.is_none_or(|w| w.place.bars)))
    })],
    ..INTERFACE
};
pub static EXTERNAL: Interface = Interface {
    name: "External",
    methods: &[
        op("AddSearchProvider", 0, nothing),
        op("IsSearchProviderInstalled", 0, nothing),
    ],
    ..INTERFACE
};
#[derive(Default)]
pub struct Around {
    bars: Vec<Obj>,
    /// `visualViewport`, which is told of a new size too.
    pub view: Option<Obj>,
    /// `name` and `status`.
    labels: [Text; 2],
    /// The functions that windows of other sites may call.
    open: Vec<(Atom, Obj)>,
}
impl Around {
    pub fn name(&self) -> &Text {
        &self.labels[0]
    }
}
impl Part for Around {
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
        self.bars
            .iter()
            .chain(&self.view)
            .for_each(|&o| m.object(o));
        self.open.iter().for_each(|x| m.object(x.1));
    }
}
fn bar(vm: &mut Vm, c: &Call) -> Res<Value> {
    Ok(page(vm).part::<Around>().bars[c.data as usize].into())
}
fn label(vm: &mut Vm, c: &Call) -> Res<Value> {
    let p = page(vm);
    if c.data == 0 && p.realm != MAIN {
        let name = frame::frame_at(p, p.realm).map(|n| frame::name_of(p, n));
        return Ok(conv::value(vm, &name.unwrap_or_default()));
    }
    let t = page(vm).part::<Around>().labels[c.data as usize].clone();
    Ok(conv::value(vm, &t))
}
fn set_label(vm: &mut Vm, c: &Call) -> Res<Value> {
    let v = c.arg(vm, 0);
    let t = conv::text(vm, v)?;
    let p = page(vm);
    if c.data == 0 && p.realm != MAIN {
        if let Some(n) = frame::frame_at(p, p.realm) {
            frame::set_name(vm, n, t);
        }
        return Ok(Value::UNDEFINED);
    }
    page(vm).part::<Around>().labels[c.data as usize] = t;
    Ok(Value::UNDEFINED)
}
/// `window.name`, which stays with a tab when it goes to another page.
pub fn name(vm: &mut Vm) -> Text {
    page(vm).part::<Around>().labels[0].clone()
}
pub fn set_name(vm: &mut Vm, name: Text) {
    page(vm).part::<Around>().labels[0] = name;
}

// ---- Elements by their names ----

/// The elements that a window has under a name. A frame is among them for its
/// `id` alone: under its name there is the window in it, which may have
/// another name by now.
fn known_as(p: &Page, doc: NodeId, name: &Text) -> Vec<NodeId> {
    let mut all = p.dom.known_as(doc, name);
    all.retain(|&n| !frame::is_frame(&p.dom, n) || p.dom.attr(n, &local_name!("id")) == Some(name));
    all
}
/// `window[0]` and the like: the windows in the frames of a page.
const PLACES: Places = Places {
    at: |vm, global, i| {
        let r = vm.realm_of(global);
        frame::window_at(vm, r, i)
    },
    count: |vm, global| {
        let r = vm.realm_of(global);
        frame::count(page(vm), r)
    },
};

/// `WindowProperties`: the object behind `Window.prototype` by which a script
/// finds elements under their `id` or `name`, as if they were variables.
fn named_properties(vm: &mut Vm) -> Obj {
    let class = page(vm).claim_class("named");
    crate::lists::set_class(
        vm,
        class,
        HostClass {
            behind: false,
            item: None,
            get: |vm, o, _, key| {
                if key.is_symbol() {
                    return Ok(None);
                }
                let r = vm.realm_of(o);
                let name = crate::lists::atom_text(vm, key);
                let p = page(vm);
                // A function of a page that was left still finds what that
                // page had.
                let Some(doc) = p.doc_of(r) else {
                    return Ok(None);
                };
                let found = known_as(p, doc, &name);
                let child = frame::child_named(vm, r, &name);
                if (found.is_empty() && child.is_none()) || vm.hidden_by_plain(o, key)? {
                    return Ok(None);
                }
                if let Some(w) = child {
                    return Ok(Some(Prop::data(w, attr::W | attr::C)));
                }
                let v = match found[..] {
                    [one] => wrap(vm, one),
                    _ => {
                        let pick = move |p: &Page, n| known_as(p, n, &name);
                        let all = Query::Other(doc, Rc::new(pick));
                        crate::lists::collection(vm, all)
                    }
                };
                Ok(Some(Prop::data(v, attr::W | attr::C)))
            },
            set: Some(|_, _, _, _, _| Ok(Some(false))),
            delete: Some(|_, _, _, _| Ok(Some(false))),
            keys: None,
        },
    );
    let parent = crate::idl::install(vm, &EVENT_TARGET);
    let o = vm.new_with(parent, Kind::Page { class, id: 0 });
    vm.def_tag(o, "WindowProperties");
    o
}

/// Notes the functions that windows of other sites may call, and the one that a
/// document calls, before a script can put something else in their place.
pub fn note_open(vm: &mut Vm) {
    let g = vm.global;
    let mut open = Vec::new();
    for name in ["close", "focus", "blur", "postMessage", "open"] {
        let key = vm.intern(name);
        if let Some(f) = vm.own_data(g, key).and_then(Value::as_object) {
            open.push((key, f));
        }
    }
    page(vm).part::<Around>().open = open;
}
/// Turns the engine's global object into the window.
pub fn install(vm: &mut Vm) {
    let proto = crate::idl::install(vm, &WINDOW);
    let g = vm.global;
    let named = named_properties(vm);
    let _ = vm.set_proto(proto, Some(named));
    let _ = vm.set_proto(g, Some(proto));
    crate::idl::install(vm, &BAR_PROP);
    let mut bars: Vec<Obj> = (0..6).map(|_| single(vm, &BAR_PROP)).collect();
    bars.push(single(vm, &EXTERNAL));
    page(vm).part::<Around>().bars = bars;
    crate::idl::members(vm, g, ATTRS, METHODS);
    crate::idl::members(vm, g, &[], crate::task::METHODS);
    crate::idl::members(vm, g, &[], crate::task::OF_WINDOW);
    crate::idl::members(vm, g, crate::ui::WINDOW_ATTRS, crate::ui::WINDOW_METHODS);
    crate::handler::install(vm, g, crate::handler::GLOBAL);
    crate::handler::install(vm, g, crate::handler::WINDOW);
    // [LegacyUnforgeable]: these cannot be taken away.
    for name in ["window", "document", "top"] {
        let key = vm.intern(name);
        if let Ok(Some(p)) = vm.get_own(g, key) {
            let fixed = vm.heap.pair(p.get, p.set);
            let _ = vm.delete(g, key);
            vm.put_new(g, key, fixed, attr::E | attr::ACCESSOR);
        }
    }
    // Its numbers are its frames, and it stays open for whatever else comes.
    vm.places = Some(PLACES);
    vm.heap.obj_mut(g).flags |= flag::OPEN_ENDED | flag::FROZEN_ELEMS;
    // The chain behind the global object can never be changed.
    let mut at = Some(g);
    while let Some(o) = at {
        vm.heap.obj_mut(o).flags |= kobo_js::heap::flag::FIXED_PROTO;
        at = vm.proto_of(o).ok().flatten();
    }
}
