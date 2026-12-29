//! `navigator.clipboard`. Text can be put there while the reader is tapping
//! something, as with `execCommand`. No page may read what is on it, unless the
//! program around it lets pages do that: see
//! [`Shell::may_read_clipboard`](crate::shell::Shell::may_read_clipboard).

mod board;

pub(crate) use board::put;

use crate::conv;
use crate::error::dom_error;
use crate::event::EVENT_TARGET;
use crate::fetch::mime::Mime;
use crate::idl::{need, op, ro, this_single, Interface, INTERFACE};
use crate::shell::Leave;
use crate::streams::{as_promise, host_data, illegal_promise, react_then};
use kobo_js::{Call, Obj, Res, Value, Vm};

pub static CLIPBOARD: Interface = Interface {
    name: "Clipboard",
    parent: Some(&EVENT_TARGET),
    methods: &[
        op("read", 0, take).with(0),
        op("readText", 0, take).with(1),
        op("write", 1, write),
        op("writeText", 1, write_text),
    ],
    ..INTERFACE
};

fn not_allowed(vm: &mut Vm) -> Res<Value> {
    let why = "This page may not use the clipboard now.";
    Err(dom_error(vm, "NotAllowedError", why))
}
fn take(vm: &mut Vm, c: &Call) -> Res<Value> {
    if this_single(vm, c, &CLIPBOARD).is_err() {
        return illegal_promise(vm);
    }
    let r = match c.data {
        0 => board::read(vm, c),
        _ => board::read_text(vm),
    };
    as_promise(vm, r).map(Value::from)
}
fn write_text(vm: &mut Vm, c: &Call) -> Res<Value> {
    if this_single(vm, c, &CLIPBOARD).is_err() {
        return illegal_promise(vm);
    }
    let r = copy(vm, c);
    as_promise(vm, r).map(Value::from)
}
fn copy(vm: &mut Vm, c: &Call) -> Res<Value> {
    need(vm, c, 1)?;
    let text = c.arg(vm, 0);
    let text = conv::text(vm, text)?;
    if !board::may_write(vm) {
        return not_allowed(vm);
    }
    put(vm, Some(text), None, Vec::new());
    Ok(Value::UNDEFINED)
}

// ---- Things to put there ----

/// What a page gives for each type, as a promise that may be kept later.
struct Item {
    all: Vec<Shape>,
    style: &'static str,
    /// What the clipboard held when this was read from it. It is of no use any
    /// more once something else is there.
    of: Option<u64>,
}
struct Shape {
    /// The type without "web " before it, which marks those that only pages
    /// know what to do with.
    kind: Mime,
    web: bool,
    data: Obj,
}
host_data!(Item, |i, m| {
    for s in &i.all {
        m.value(s.data.into());
    }
});
impl Shape {
    fn name(&self) -> String {
        let web = if self.web { "web " } else { "" };
        format!("{web}{}", self.kind.write())
    }
}

pub static CLIPBOARD_ITEM: Interface = Interface {
    name: "ClipboardItem",
    make: Some((1, make_item)),
    attrs: &[
        ro("presentationStyle", |vm, c| {
            let s = item(vm, c)?.style;
            Ok(vm.new_str(s))
        }),
        ro("types", |vm, c| {
            let all: Vec<String> = item(vm, c)?.all.iter().map(Shape::name).collect();
            let all = all.iter().map(|t| vm.new_str(t)).collect();
            conv::frozen(vm, all)
        }),
    ],
    methods: &[op("getType", 1, |vm, c| {
        crate::idl::promised(vm, |vm| get_type(vm, c))
    })],
    statics: &[op("supports", 1, |vm, c| {
        need(vm, c, 1)?;
        let t = c.arg(vm, 0);
        let t = conv::text(vm, t)?.to_str();
        const KNOWN: [&str; 5] = [
            "text/plain",
            "text/html",
            "image/png",
            "text/uri-list",
            "image/svg+xml",
        ];
        let own = t.strip_prefix("web ").and_then(Mime::parse);
        let is_own = own.is_some_and(|m| m.params.is_empty() && !t.contains(';'));
        Ok(Value::bool(KNOWN.contains(&&*t) || is_own))
    })],
    ..INTERFACE
};
fn item<'a>(vm: &'a mut Vm, c: &Call) -> Res<&'a Item> {
    if vm.host_data::<Item>(c.this).is_none() {
        return crate::idl::illegal_this(vm);
    }
    Ok(vm.host_data::<Item>(c.this).expect("just looked"))
}
/// A type as a page writes it, and whether it is one of its own.
fn read_type(vm: &mut Vm, t: &str) -> Res<(Mime, bool)> {
    let own = t.strip_prefix("web ");
    match Mime::parse(own.unwrap_or(t)) {
        Some(m) => Ok((m, own.is_some())),
        None => Err(vm.type_error("That is not a type.")),
    }
}
fn make_item(vm: &mut Vm, c: &Call) -> Res<Value> {
    let given = c.arg(vm, 0);
    let Some(o) = given.as_object().filter(|_| given.is_object()) else {
        return Err(vm.type_error("There is nothing to put there."));
    };
    let mut all: Vec<Shape> = Vec::new();
    conv::record(vm, o, |vm, name, v| {
        let (kind, web) = read_type(vm, &name.to_str())?;
        if all.iter().any(|s| s.kind == kind && s.web == web) {
            return Err(vm.type_error("Every type can only be there once."));
        }
        let data = vm.promise_resolve(v)?;
        vm.root(data.into());
        all.push(Shape { kind, web, data });
        Ok(())
    })?;
    if all.is_empty() {
        return Err(vm.type_error("There is nothing to put there."));
    }
    let options = c.arg(vm, 1);
    let style = match conv::member(vm, options, "presentationStyle")? {
        None => "unspecified",
        Some(v) => {
            let v = conv::text(vm, v)?.to_str();
            let known = ["unspecified", "inline", "attachment"];
            match known.into_iter().find(|&k| k == v) {
                Some(k) => k,
                None => return Err(vm.type_error("There is no such style.")),
            }
        }
    };
    crate::idl::construct(
        vm,
        c,
        &CLIPBOARD_ITEM,
        Item {
            all,
            style,
            of: None,
        },
    )
}
fn get_type(vm: &mut Vm, c: &Call) -> Res<Value> {
    item(vm, c)?;
    need(vm, c, 1)?;
    let t = c.arg(vm, 0);
    let t = conv::text(vm, t)?.to_str();
    let (kind, web) = read_type(vm, &t)?;
    let found = item(vm, c)?
        .all
        .iter()
        .find(|s| s.kind == kind && s.web == web)
        .map(|s| (s.data, s.name()));
    let Some((data, name)) = found else {
        return Err(dom_error(vm, "NotFoundError", "It is not there as that."));
    };
    let of = item(vm, c)?.of;
    if of.is_some_and(|of| of != board::times(vm)) {
        let why = "Something else is on the clipboard by now.";
        return Err(dom_error(vm, "InvalidStateError", why));
    }
    let name = vm.new_str(&name);
    let as_blob = |vm: &mut Vm, c: &Call| {
        let v = c.arg(vm, 0);
        if crate::blob::contents(vm, v).is_some() {
            return Ok(v);
        }
        let text = conv::text(vm, v)?.to_str();
        let kind = vm.captured(c, 0);
        let kind = conv::text(vm, kind)?.to_str();
        Ok(crate::blob::new_blob(vm, text.into_bytes(), kind).into())
    };
    Ok(react_then(vm, data, Some(as_blob), None, name).into())
}
/// Puts the text of something there. What else a page has for it, nobody
/// outside the page could take.
fn write(vm: &mut Vm, c: &Call) -> Res<Value> {
    if this_single(vm, c, &CLIPBOARD).is_err() {
        return illegal_promise(vm);
    }
    crate::idl::promised(vm, |vm| {
        need(vm, c, 1)?;
        let all = c.arg(vm, 0);
        let all = conv::sequence(vm, all)?;
        let mut text = None;
        for v in &all {
            let Some(i) = vm.host_data::<Item>(*v) else {
                return Err(vm.type_error("That is not a ClipboardItem."));
            };
            let is_text = |s: &&Shape| !s.web && s.kind.essence() == "text/plain";
            text = text.or(i.all.iter().find(is_text).map(|s| s.data));
        }
        // Where pages can read, all that they put there is of use.
        if crate::shell::shell(vm).may_read_clipboard() != Leave::Never {
            return board::write(vm, &all);
        }
        let Some(text) = text.filter(|_| all.len() == 1) else {
            return not_allowed(vm);
        };
        if !board::may_write(vm) {
            return not_allowed(vm);
        }
        let put = |vm: &mut Vm, c: &Call| {
            let v = c.arg(vm, 0);
            let text = match crate::blob::contents(vm, v) {
                Some(b) => String::from_utf8_lossy(b.data.get()).into_owned(),
                None => conv::text(vm, v)?.to_str(),
            };
            put(vm, Some(text.into()), None, Vec::new());
            Ok(Value::UNDEFINED)
        };
        let failed = |vm: &mut Vm, _: &Call| not_allowed(vm);
        Ok(react_then(vm, text, Some(put), Some(failed), Value::UNDEFINED).into())
    })
}
