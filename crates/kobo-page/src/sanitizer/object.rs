//! `Sanitizer`: a config that a script keeps, reads back and changes.

use super::{flag_of, listed, name, target, Allowed, Config, Elements, Given, List, Name, Names};
use super::{Value, HTML};
use crate::conv;
use crate::idl::{illegal_this, need, op, Interface, INTERFACE};
use kobo_dom::LocalName;
use kobo_js::{Call, Res, Vm};
use std::collections::HashSet;

struct Sanitizer(Config);
crate::idl::plain_data!(Sanitizer);

pub static SANITIZER: Interface = Interface {
    name: "Sanitizer",
    make: Some((0, |vm, c| {
        let given = match c.arg(vm, 0) {
            v if v.is_undefined() => Given::Usual,
            v => Given::plain(vm, v)?,
        };
        let config = given.config(vm, true)?;
        crate::idl::construct(vm, c, &SANITIZER, Sanitizer(config))
    })),
    methods: &[
        op("get", 0, get),
        op("allowElement", 1, |vm, c| {
            let e = first(vm, c, listed)?;
            change(vm, c, |s| s.allow_element(e))
        }),
        op("removeElement", 1, |vm, c| {
            let n = first(vm, c, element)?;
            change(vm, c, |s| s.remove_element(n))
        }),
        op("replaceElementWithChildren", 1, |vm, c| {
            let n = first(vm, c, element)?;
            change(vm, c, |s| s.unwrap_element(n))
        }),
        op("allowProcessingInstruction", 1, |vm, c| {
            let t = first(vm, c, target)?;
            change(vm, c, |s| s.instructions.set(t, true))
        }),
        op("removeProcessingInstruction", 1, |vm, c| {
            let t = first(vm, c, target)?;
            change(vm, c, |s| s.instructions.set(t, false))
        }),
        op("allowAttribute", 1, |vm, c| {
            let n = first(vm, c, attribute)?;
            change(vm, c, |s| s.allow_attribute(n))
        }),
        op("removeAttribute", 1, |vm, c| {
            let n = first(vm, c, attribute)?;
            change(vm, c, |s| s.remove_attributes(&[n]))
        }),
        op("setComments", 1, |vm, c| {
            let allow = first(vm, c, flag_of)?;
            change(vm, c, |s| {
                std::mem::replace(&mut s.comments, allow) != allow
            })
        }),
        op("setDataAttributes", 1, |vm, c| {
            let allow = first(vm, c, flag_of)?;
            change(vm, c, |s| s.set_data(allow))
        }),
        op("setJavascriptURLs", 1, |vm, c| {
            let allow = first(vm, c, flag_of)?;
            change(vm, c, |s| {
                std::mem::replace(&mut s.script_urls, allow) != allow
            })
        }),
        op("removeUnsafe", 0, |vm, c| {
            change(vm, c, Config::remove_unsafe)
        }),
    ],
    ..INTERFACE
};
pub fn install(vm: &mut Vm) {
    crate::idl::install(vm, &SANITIZER);
}

/// What a `Sanitizer` holds now, if this is one.
pub(super) fn config_of(vm: &mut Vm, v: Value) -> Option<Config> {
    vm.host_data::<Sanitizer>(v).map(|s| s.0.clone())
}
/// A new `Sanitizer`, for a function of the page that is asked about options.
pub fn new_sanitizer(vm: &mut Vm, config: Config) -> Value {
    crate::idl::new_object(vm, &SANITIZER, Sanitizer(config)).into()
}

fn element(vm: &mut Vm, v: Value) -> Res<Name> {
    name(vm, v, HTML)
}
fn attribute(vm: &mut Vm, v: Value) -> Res<Name> {
    name(vm, v, "")
}
/// The first argument, of a method that is called on what it belongs to.
fn first<T>(vm: &mut Vm, c: &Call, read: fn(&mut Vm, Value) -> Res<T>) -> Res<T> {
    if vm.host_data::<Sanitizer>(c.this).is_none() {
        return illegal_this(vm);
    }
    need(vm, c, 1)?;
    let v = c.arg(vm, 0);
    read(vm, v)
}
fn change(vm: &mut Vm, c: &Call, run: impl FnOnce(&mut Config) -> bool) -> Res<Value> {
    match vm.host_data_mut::<Sanitizer>(c.this) {
        Some(s) => Ok(Value::bool(run(&mut s.0))),
        None => illegal_this(vm),
    }
}

// ---- Reading back ----

/// In which order they were given does not show, for they come back sorted.
fn sorted(all: &Names) -> Vec<&Name> {
    let mut all: Vec<&Name> = all.iter().collect();
    all.sort_by(|a, b| by_units(&a.0, &b.0).then_with(|| by_units(&a.1, &b.1)));
    all
}
/// Scripts compare texts by their units, which puts the letters written with
/// two of them before some that need one.
fn by_units(a: &str, b: &str) -> std::cmp::Ordering {
    a.encode_utf16().cmp(b.encode_utf16())
}
fn members(vm: &mut Vm, n: &Name) -> Vec<(&'static str, Value)> {
    let ns = match n.0.is_empty() {
        true => Value::NULL,
        false => vm.new_str(&n.0),
    };
    vec![("name", vm.new_str(&n.1)), ("namespace", ns)]
}
fn of_names(vm: &mut Vm, all: &Names) -> Value {
    let all = sorted(all).into_iter().map(|n| {
        let members = members(vm, n);
        conv::dict(vm, &members).into()
    });
    let all = all.collect();
    vm.new_array(all).into()
}
fn of_targets(vm: &mut Vm, all: &HashSet<LocalName>) -> Value {
    let mut all: Vec<&LocalName> = all.iter().collect();
    all.sort_by(|a, b| by_units(a, b));
    let all = all.into_iter().map(|t| {
        let t = vm.new_str(t);
        conv::dict(vm, &[("target", t)]).into()
    });
    let all = all.collect();
    vm.new_array(all).into()
}
fn of_element(vm: &mut Vm, n: &Name, e: &Allowed) -> Value {
    let mut members = members(vm, n);
    let lists = [("attributes", &e.only), ("removeAttributes", &e.without)];
    for (key, list) in lists {
        if let Some(list) = list {
            members.push((key, of_names(vm, list)));
        }
    }
    conv::dict(vm, &members).into()
}
fn get(vm: &mut Vm, c: &Call) -> Res<Value> {
    let Some(s) = config_of(vm, c.this) else {
        return illegal_this(vm);
    };
    let mut all: Vec<(&str, Value)> = Vec::new();
    match &s.attributes {
        List::Only(l) => all.push(("attributes", of_names(vm, l))),
        List::Without(l) => all.push(("removeAttributes", of_names(vm, l))),
    }
    all.push(("comments", Value::bool(s.comments)));
    if let Some(data) = s.data {
        all.push(("dataAttributes", Value::bool(data)));
    }
    match &s.elements {
        Elements::Only(map) => {
            let names = map.keys().cloned().collect();
            let list = sorted(&names).into_iter();
            let list = list.map(|n| of_element(vm, n, &map[n])).collect();
            all.push(("elements", vm.new_array(list).into()));
        }
        Elements::Without(l) => all.push(("removeElements", of_names(vm, l))),
    }
    all.push(("javascriptURLs", Value::bool(s.script_urls)));
    match &s.instructions {
        List::Only(l) => all.push(("processingInstructions", of_targets(vm, l))),
        List::Without(l) => all.push(("removeProcessingInstructions", of_targets(vm, l))),
    }
    if let Some(l) = &s.unwrap {
        all.push(("replaceWithChildrenElements", of_names(vm, l)));
    }
    all.sort_by_key(|(key, _)| *key);
    Ok(conv::dict(vm, &all).into())
}
