//! `Error` and its relatives.

use crate::atom::{Atom, View};
use crate::data::{ErrorData, Kind};
use crate::shape::attr;
use crate::value::{Obj, Res, Value};
use crate::vm::{Call, Desc, Intrinsics, Vm};

/// The kinds that differ only in name: the constructor's [`Call::data`] is a
/// place in this list.
const SIMPLE: [(&str, fn(&Intrinsics) -> Obj); 7] = [
    ("Error", |i| i.error_proto),
    ("TypeError", |i| i.type_error_proto),
    ("RangeError", |i| i.range_error_proto),
    ("ReferenceError", |i| i.reference_error_proto),
    ("SyntaxError", |i| i.syntax_error_proto),
    ("EvalError", |i| i.eval_error_proto),
    ("URIError", |i| i.uri_error_proto),
];

/// Places remembered for a new error unless the script asks for another
/// number.
const TRACE: i32 = 10;

pub(crate) fn init(vm: &mut Vm) {
    let base = vm.new_object();
    vm.intr.error_proto = base;
    let error = vm.def_class("Error", 1, construct, base);
    vm.intr.error = error;
    name_proto(vm, base, "Error");
    vm.def_fn(base, "toString", 0, to_string);
    vm.def_accessor(base, Atom::STACK, Some(stack), Some(set_stack));
    vm.def_fn(error, "isError", 1, is_error);
    vm.def_fn(error, "captureStackTrace", 2, capture);
    vm.def_value(error, "stackTraceLimit", Value::int(TRACE), attr::ALL);

    for (i, (name, _)) in SIMPLE.iter().enumerate().skip(1) {
        let proto = vm.new_with(base, Kind::PLAIN);
        match i {
            1 => vm.intr.type_error_proto = proto,
            2 => vm.intr.range_error_proto = proto,
            3 => vm.intr.reference_error_proto = proto,
            4 => vm.intr.syntax_error_proto = proto,
            5 => vm.intr.eval_error_proto = proto,
            _ => vm.intr.uri_error_proto = proto,
        }
        let f = vm.def_class(name, 1, construct, proto);
        if let Kind::Native { data, .. } = &mut vm.heap.obj_mut(f).kind {
            *data = i as u32;
        }
        derive(vm, f, error);
        name_proto(vm, proto, name);
    }

    let proto = vm.new_with(base, Kind::PLAIN);
    vm.intr.aggregate_error_proto = proto;
    let f = vm.def_class("AggregateError", 2, construct_aggregate, proto);
    derive(vm, f, error);
    name_proto(vm, proto, "AggregateError");

    let proto = vm.new_with(base, Kind::PLAIN);
    vm.intr.suppressed_error_proto = proto;
    let f = vm.def_class("SuppressedError", 3, construct_suppressed, proto);
    derive(vm, f, error);
    name_proto(vm, proto, "SuppressedError");
}

fn name_proto(vm: &mut Vm, proto: Obj, name: &str) {
    let v = vm.new_str(name);
    vm.put_new(proto, Atom::NAME, v, attr::HIDDEN);
    let empty = vm.atom_str(Atom::EMPTY);
    vm.put_new(proto, Atom::MESSAGE, empty, attr::HIDDEN);
}

/// Makes one constructor inherit from another.
fn derive(vm: &mut Vm, f: Obj, parent: Obj) {
    let done = vm.set_proto(f, Some(parent));
    debug_assert!(matches!(done, Ok(true)));
}

/// The place the script is at, as long as `Error.stackTraceLimit` allows.
/// Only a plain number counts there, so that making an error never runs a
/// getter.
fn trace(vm: &mut Vm) -> Vec<(u32, u32)> {
    let key = vm.intern("stackTraceLimit");
    let error = vm.intr.error;
    let limit = vm
        .own_data(error, key)
        .and_then(Value::as_num)
        .unwrap_or(0.0)
        .clamp(0.0, 200.0) as usize;
    if limit == 0 {
        return Vec::new();
    }
    let mut trace = vm.trace_here();
    if trace.len() > limit {
        trace.truncate(limit);
        trace.shrink_to_fit();
    }
    trace
}

/// The steps every constructor starts with: the object and its message.
fn start(vm: &mut Vm, c: &Call, default: fn(&Intrinsics) -> Obj, message: Value) -> Res<Obj> {
    let nt = if c.is_construct() {
        c.new_target
    } else {
        c.func.into()
    };
    let proto = vm.proto_from(nt, default)?;
    let trace = trace(vm);
    vm.heap.note(trace.capacity() * 8);
    let e = vm.new_with(
        proto,
        Kind::Error(Box::new(ErrorData {
            trace,
            ..ErrorData::default()
        })),
    );
    if !message.is_undefined() {
        let m = vm.to_string(message)?;
        vm.put_new(e, Atom::MESSAGE, m.into(), attr::HIDDEN);
    }
    Ok(e)
}

/// `InstallErrorCause`
fn install_cause(vm: &mut Vm, e: Obj, options: Value) -> Res<()> {
    if let Some(o) = options.as_object() {
        if vm.has(o, Atom::CAUSE)? {
            let cause = vm.get(o, Atom::CAUSE)?;
            vm.put_new(e, Atom::CAUSE, cause, attr::HIDDEN);
        }
    }
    Ok(())
}

fn construct(vm: &mut Vm, c: &Call) -> Res<Value> {
    let default = SIMPLE.get(c.data as usize).map_or(SIMPLE[0].1, |s| s.1);
    let message = c.arg(vm, 0);
    let e = start(vm, c, default, message)?;
    let options = c.arg(vm, 1);
    install_cause(vm, e, options)?;
    Ok(e.into())
}

fn construct_aggregate(vm: &mut Vm, c: &Call) -> Res<Value> {
    let message = c.arg(vm, 1);
    let e = start(vm, c, |i| i.aggregate_error_proto, message)?;
    let options = c.arg(vm, 2);
    install_cause(vm, e, options)?;
    let errors = c.arg(vm, 0);
    let list = vm.collect(errors)?;
    let list = vm.new_array(list);
    vm.put_new(e, Atom::ERRORS, list.into(), attr::HIDDEN);
    Ok(e.into())
}

fn construct_suppressed(vm: &mut Vm, c: &Call) -> Res<Value> {
    let message = c.arg(vm, 2);
    let e = start(vm, c, |i| i.suppressed_error_proto, message)?;
    let error = c.arg(vm, 0);
    vm.put_new(e, Atom::ERROR, error, attr::HIDDEN);
    let suppressed = c.arg(vm, 1);
    vm.put_new(e, Atom::SUPPRESSED, suppressed, attr::HIDDEN);
    Ok(e.into())
}

fn to_string(vm: &mut Vm, c: &Call) -> Res<Value> {
    let Some(o) = c.this.as_object() else {
        return Err(
            vm.type_error("Error.prototype.toString was called on something that is not an object")
        );
    };
    let name = vm.get(o, Atom::NAME)?;
    let name = if name.is_undefined() {
        vm.heap.name(Atom::ERROR_CTOR)
    } else {
        vm.to_string(name)?
    };
    let message = vm.get(o, Atom::MESSAGE)?;
    let message = if message.is_undefined() {
        vm.heap.name(Atom::EMPTY)
    } else {
        vm.to_string(message)?
    };
    if vm.heap.str_len(name) == 0 {
        return Ok(message.into());
    }
    if vm.heap.str_len(message) == 0 {
        return Ok(name.into());
    }
    let colon = vm.heap.string(View::Latin1(b": "));
    let text = vm.concat(name, colon)?;
    Ok(vm.concat(text, message)?.into())
}

fn is_error(vm: &mut Vm, c: &Call) -> Res<Value> {
    let v = c.arg(vm, 0);
    Ok(v.as_object()
        .is_some_and(|o| matches!(vm.heap.obj(o).kind, Kind::Error(_)))
        .into())
}

/// A property's value along the prototypes, as long as it is plain data all
/// the way: reading a stack must not run anybody's getter.
fn quiet(vm: &mut Vm, o: Obj, key: Atom) -> Option<Value> {
    let mut at = o;
    for _ in 0..1000 {
        if matches!(vm.heap.obj(at).kind, Kind::Proxy(_)) {
            return None;
        }
        let shape = vm.heap.obj(at).shape;
        if vm.heap.shapes.find(shape, key).is_some() {
            return vm.own_data(at, key);
        }
        at = vm.heap.shapes.proto(shape);
        if at.is_none() {
            return None;
        }
    }
    None
}

/// What the first line says: the error's name and message.
fn headline(vm: &mut Vm, o: Obj) -> String {
    if let Kind::Error(e) = &vm.heap.head(o).kind {
        if let Some(line) = e.host.as_ref().and_then(|h| h.headline()) {
            return line;
        }
    }
    let name = quiet(vm, o, Atom::NAME).and_then(Value::as_string);
    let name = name.map_or_else(|| "Error".to_string(), |s| vm.heap.text(s));
    let message = quiet(vm, o, Atom::MESSAGE).and_then(Value::as_string);
    let message = message.map(|s| vm.heap.text(s)).unwrap_or_default();
    match (name.is_empty(), message.is_empty()) {
        (_, true) => name,
        (true, false) => message,
        _ => format!("{name}: {message}"),
    }
}

fn render(vm: &mut Vm, o: Obj, trace: &[(u32, u32)]) -> Value {
    let mut text = headline(vm, o);
    if let Kind::Error(data) = &vm.heap.head(o).kind {
        if let Some(p) = &data.place {
            text.push_str(&format!("\n    at {}:{}:{}", p.name, p.line, p.column));
        }
    }
    if !trace.is_empty() {
        let places = vm.trace_text(trace);
        let places = places.trim_end_matches('\n');
        if !places.is_empty() {
            text.push('\n');
            text.push_str(places);
        }
    }
    vm.new_str(&text)
}

fn stack(vm: &mut Vm, c: &Call) -> Res<Value> {
    let Some(o) = c.this.as_object() else {
        return Err(vm.type_error("stack was read from something that is not an object"));
    };
    let Kind::Error(data) = &vm.heap.head(o).kind else {
        return Ok(Value::UNDEFINED);
    };
    let trace = data.trace.clone();
    Ok(render(vm, o, &trace))
}

impl Vm {
    /// An error with where it came from, as `error.stack` gives it, without
    /// running any script. `None` for anything that is not an error.
    pub fn stack_text(&mut self, error: Value) -> Option<String> {
        let o = error.as_object()?;
        let Kind::Error(data) = &self.heap.head(o).kind else {
            return None;
        };
        let trace = data.trace.clone();
        let own = self.own_data(o, Atom::STACK).filter(|v| v.is_string());
        let text = own.unwrap_or_else(|| render(self, o, &trace));
        Some(self.describe(text))
    }
}

fn set_stack(vm: &mut Vm, c: &Call) -> Res<Value> {
    let v = c.arg(vm, 0);
    if !c.this.is_object() {
        return Err(vm.type_error("stack was set on something that is not an object"));
    }
    if !v.is_string() {
        return Err(vm.type_error("stack must be a string"));
    }
    let home = vm.intr.error_proto;
    set_beside_prototype(vm, c.this, home, Atom::STACK, v)?;
    Ok(Value::UNDEFINED)
}

/// `SetterThatIgnoresPrototypeProperties`: assignment that behaves as if
/// `home[key]` were a read-only data property, except that objects further
/// down may still get their own.
pub(crate) fn set_beside_prototype(
    vm: &mut Vm,
    this: Value,
    home: Obj,
    key: Atom,
    v: Value,
) -> Res<()> {
    let Some(o) = this.as_object() else {
        return Err(vm.type_error("The property was set on something that is not an object"));
    };
    if o == home {
        let name = vm.heap.atoms.text(key);
        return Err(vm.type_error(&format!("Cannot assign to read only property '{name}'")));
    }
    if vm.get_own(o, key)?.is_none() {
        vm.create_data_or_throw(o, key, v)
    } else {
        vm.set(o, key, v)
    }
}

fn capture(vm: &mut Vm, c: &Call) -> Res<Value> {
    let Some(o) = c.arg(vm, 0).as_object() else {
        return Err(vm.type_error("Error.captureStackTrace needs an object"));
    };
    let mut places = trace(vm);
    // A second argument hides that function and everything it called.
    if let Some(f) = c.arg(vm, 1).as_object() {
        if let Kind::Closure { func, .. } = vm.heap.obj(f).kind {
            if let Some(at) = places.iter().position(|p| p.0 == func) {
                places.drain(..=at);
            }
        }
    }
    let text = render(vm, o, &places);
    vm.define_or_throw(o, Atom::STACK, &Desc::data(text, attr::HIDDEN))?;
    Ok(Value::UNDEFINED)
}
