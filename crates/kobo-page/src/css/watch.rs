//! `matchMedia`, and telling its listeners when an answer changes.

use super::media::{self, Named, Screen};
use super::objects::{living, make, this, Thing, Watch};
use crate::conv;
use crate::event::{Target, QUIET};
use crate::idl::{illegal_this, op, ro, Interface, INTERFACE};
use crate::page::page;
use kobo_dom::NodeId;
use kobo_js::{Call, Obj, Res, Value, Vm};
use std::cell::Cell;
use std::rc::Rc;

static MEDIA_QUERY_LIST: Interface = Interface {
    name: "MediaQueryList",
    parent: Some(&crate::event::EVENT_TARGET),
    attrs: &[ro("media", text), ro("matches", matches)],
    methods: &[
        op("addListener", 1, listen),
        op("removeListener", 1, listen).with(1),
    ],
    later: Some(|vm, _, proto| crate::handler::install(vm, proto, &["onchange"])),
    ..INTERFACE
};

pub fn install(vm: &mut Vm) {
    crate::idl::install(vm, &MEDIA_QUERY_LIST);
    let global = vm.global;
    crate::idl::members(vm, global, &[], &[op("matchMedia", 1, match_media)]);
}

/// What queries are asked against.
pub fn screen(vm: &mut Vm) -> Screen {
    let whole = crate::whole::is_on(page(vm));
    let moves = super::motion::is_on(page(vm));
    let letters = super::cascade::first_letters(vm);
    let o = &page(vm).options;
    Screen {
        whole,
        device: (f64::from(o.width), f64::from(o.height)),
        width: f64::from(o.width),
        height: f64::from(o.height),
        scale: o.scale,
        dark: false,
        scripts: o.scripting,
        grey: o.grey,
        desk: o.desk,
        moves,
        glides: o.glides,
        letters,
    }
}
/// The same for a document, which may be in a frame.
pub fn screen_of(vm: &mut Vm, doc: NodeId) -> Screen {
    let whole = screen(vm);
    let Some(n) = crate::frame::frame_of(page(vm), doc) else {
        return whole;
    };
    if let Some(w) = crate::frame::popup::of(page(vm), n) {
        return Screen {
            width: w.place.width.into(),
            height: w.place.height.into(),
            ..whole
        };
    }
    if let Some([width, height]) = crate::boxes::view_of(page(vm), doc) {
        return Screen {
            width,
            height,
            ..whole
        };
    }
    let has_boxes = crate::boxes::is_on(page(vm));
    if has_boxes && !super::cascade::is_shown(vm, n) && !super::cascade::would_show(vm, n) {
        // Nothing of it is seen, however large it says it is.
        return Screen {
            width: 0.0,
            height: 0.0,
            ..whole
        };
    }
    // The sizes a frame has when nothing is said of them.
    let mut size = |name: &str, usual: f64, outer: f64| {
        let v = super::cascade::named(vm, (n, 0), name);
        match super::value::single(&v) {
            Some((n, u)) if u == "px" => n,
            Some((n, u)) if u == "%" => n / 100.0 * outer,
            _ => usual,
        }
    };
    let width = size("width", 300.0, whole.width);
    let height = size("height", 150.0, whole.height);
    if has_boxes {
        crate::boxes::guess_view(page(vm), doc, [width, height]);
    }
    Screen {
        width,
        height,
        ..whole
    }
}
fn named(_: &str) -> Option<Named> {
    None
}

fn is_framed(vm: &mut Vm, doc: NodeId) -> bool {
    crate::frame::frame_of(page(vm), doc).is_some()
}
fn match_media(vm: &mut Vm, c: &Call) -> Res<Value> {
    crate::idl::need(vm, c, 1)?;
    let v = c.arg(vm, 0);
    let text = conv::text(vm, v)?.to_str();
    let list = media::parse(&text);
    let doc = page(vm).doc();
    if is_framed(vm, doc) {
        crate::boxes::watch_views(page(vm));
    }
    let told = media::matches(&list, &screen_of(vm, doc), &named);
    let w = Watch {
        doc,
        realm: page(vm).realm,
        list,
        told: Cell::new(told),
    };
    let t = Thing::Watch(Rc::new(w));
    Ok(make(vm, &MEDIA_QUERY_LIST, t, Value::UNDEFINED).into())
}
fn watch(vm: &mut Vm, c: &Call) -> Res<Rc<Watch>> {
    match this(vm, c)? {
        Thing::Watch(w) => Ok(w),
        _ => illegal_this(vm),
    }
}
fn text(vm: &mut Vm, c: &Call) -> Res<Value> {
    let s = media::text(&watch(vm, c)?.list);
    Ok(vm.new_str(&s))
}
fn matches(vm: &mut Vm, c: &Call) -> Res<Value> {
    let w = watch(vm, c)?;
    if is_framed(vm, w.doc) {
        // How large the frame is hangs on the page around it.
        crate::layout::refresh_for_script(vm);
    }
    let s = screen_of(vm, w.doc);
    Ok(media::matches(&w.list, &s, &named).into())
}
/// The old way to listen, which leads to the usual one.
fn listen(vm: &mut Vm, c: &Call) -> Res<Value> {
    watch(vm, c)?;
    crate::idl::need(vm, c, 1)?;
    let f = c.arg(vm, 0);
    if f.is_nullish() {
        return Ok(Value::UNDEFINED);
    }
    let name = if c.data == 0 {
        "addEventListener"
    } else {
        "removeEventListener"
    };
    let key = vm.intern(name);
    let kind = vm.new_str("change");
    vm.root(kind);
    vm.invoke(c.this, key, &[kind, f])
}

/// Tells listeners what is different now that the window is.
pub fn look(vm: &mut Vm) -> Res<()> {
    for (t, o) in living(vm) {
        let Thing::Watch(w) = t else { continue };
        let s = screen_of(vm, w.doc);
        let now = media::matches(&w.list, &s, &named);
        if w.told.replace(now) == now {
            continue;
        }
        vm.root(o.into());
        let Some(r) = crate::frame::showing(page(vm), w.doc) else {
            continue;
        };
        vm.in_realm(r, |vm| tell(vm, &w, o, now))?;
    }
    Ok(())
}
fn tell(vm: &mut Vm, w: &Watch, o: Obj, now: bool) -> Res<()> {
    let text = vm.new_str(&media::text(&w.list));
    vm.root(text);
    let fields = [("media", text), ("matches", now.into())];
    let kind = &crate::kinds::MEDIA_QUERY_LIST_EVENT;
    let e = crate::event::trusted(vm, kind, "change", QUIET, &fields);
    crate::event::dispatch(vm, Target::Obj(o), e).map(|_| ())
}
