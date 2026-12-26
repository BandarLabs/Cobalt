//! `navigator.clipboard`. Text can be put there while the reader is tapping
//! something, as with `execCommand`. No page may read what is on it.

use crate::ask::{ask, Ask};
use crate::conv;
use crate::error::dom_error;
use crate::event::EVENT_TARGET;
use crate::idl::{need, op, this_single, Interface, INTERFACE};
use crate::page::page;
use crate::streams::{as_promise, illegal_promise};
use kobo_js::{Call, Res, Value, Vm};

pub static CLIPBOARD: Interface = Interface {
    name: "Clipboard",
    parent: Some(&EVENT_TARGET),
    methods: &[
        op("read", 0, refuse),
        op("readText", 0, refuse),
        op("write", 1, refuse),
        op("writeText", 1, write_text),
    ],
    ..INTERFACE
};

fn not_allowed(vm: &mut Vm) -> Res<Value> {
    let why = "This page may not use the clipboard now.";
    Err(dom_error(vm, "NotAllowedError", why))
}
fn refuse(vm: &mut Vm, c: &Call) -> Res<Value> {
    if this_single(vm, c, &CLIPBOARD).is_err() {
        return illegal_promise(vm);
    }
    let r = not_allowed(vm);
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
    if !crate::ui::activation(page(vm)).0 {
        return not_allowed(vm);
    }
    ask(vm, Ask::Copy(text.to_str()));
    Ok(Value::UNDEFINED)
}
