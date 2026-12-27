//! `Symbol`.

use crate::atom::{sym, Atom, JsStr, View, WELL_KNOWN};
use crate::data::Kind;
use crate::shape::attr;
use crate::value::{Res, Str, Value};
use crate::vm::{Call, Vm};

pub(crate) fn init(vm: &mut Vm) {
    let proto = vm.new_object();
    vm.intr.symbol_proto = proto;
    let f = vm.def_class("Symbol", 0, construct, proto);
    vm.def_fn(f, "for", 1, symbol_for);
    vm.def_fn(f, "keyFor", 1, key_for);
    for (i, name) in WELL_KNOWN.iter().enumerate() {
        let symbol = Atom::from_symbol_number(i as u32);
        vm.def_value(f, name, Value::symbol(symbol), 0);
    }
    vm.def_fn(proto, "toString", 0, to_string);
    vm.def_fn(proto, "valueOf", 0, value_of);
    let key = vm.intern("description");
    vm.def_getter(proto, key, description);
    let name = vm.intern("[Symbol.toPrimitive]");
    let convert = vm.new_native(name, 1, value_of);
    vm.put_new(proto, sym::TO_PRIMITIVE, convert.into(), attr::C);
    vm.def_tag(proto, "Symbol");
}

/// The characters of a string, on their own.
fn owned(vm: &mut Vm, s: Str) -> JsStr {
    match vm.heap.view(s) {
        View::Latin1(v) => JsStr::Latin1(v.into()),
        View::Wide(v) => JsStr::from_units(v),
    }
}

fn construct(vm: &mut Vm, c: &Call) -> Res<Value> {
    if c.is_construct() {
        return Err(vm.type_error("Symbol is not a constructor"));
    }
    let v = c.arg(vm, 0);
    let description = if v.is_undefined() {
        None
    } else {
        let s = vm.to_string(v)?;
        Some(owned(vm, s))
    };
    vm.heap.note(40);
    Ok(Value::symbol(vm.heap.atoms.new_symbol(
        description,
        false,
        false,
    )))
}

fn symbol_for(vm: &mut Vm, c: &Call) -> Res<Value> {
    let key = c.arg(vm, 0);
    let key = vm.to_string(key)?;
    let key = owned(vm, key);
    if let Some(&a) = vm.registry.get(&key) {
        return Ok(Value::symbol(a));
    }
    vm.heap.note(80 + key.view().len());
    let a = vm.heap.atoms.new_symbol(Some(key.clone()), true, false);
    vm.registry.insert(key, a);
    Ok(Value::symbol(a))
}

fn key_for(vm: &mut Vm, c: &Call) -> Res<Value> {
    let v = c.arg(vm, 0);
    let Some(a) = v.as_symbol() else {
        let t = vm.show(v);
        return Err(vm.type_error(&format!("{t} is not a symbol")));
    };
    if !vm.heap.atoms.symbol(a).registered {
        return Ok(Value::UNDEFINED);
    }
    Ok(describe(vm, a))
}

fn this_symbol(vm: &mut Vm, v: Value) -> Res<Atom> {
    if let Some(a) = v.as_symbol() {
        return Ok(a);
    }
    if let Some(o) = v.as_object() {
        if let Kind::SymbolObject(a) = vm.heap.obj(o).kind {
            return Ok(a);
        }
    }
    Err(vm.type_error("The value is not a Symbol"))
}

fn describe(vm: &mut Vm, a: Atom) -> Value {
    match vm.heap.atoms.symbol(a).description.clone() {
        Some(text) => vm.heap.string(text.view()).into(),
        None => Value::UNDEFINED,
    }
}

fn to_string(vm: &mut Vm, c: &Call) -> Res<Value> {
    let a = this_symbol(vm, c.this)?;
    let open = vm.heap.string(View::Latin1(b"Symbol("));
    let close = vm.heap.string(View::Latin1(b")"));
    let text = match describe(vm, a).as_string() {
        Some(d) => vm.concat(open, d)?,
        None => open,
    };
    Ok(vm.concat(text, close)?.into())
}

fn value_of(vm: &mut Vm, c: &Call) -> Res<Value> {
    Ok(Value::symbol(this_symbol(vm, c.this)?))
}

fn description(vm: &mut Vm, c: &Call) -> Res<Value> {
    let a = this_symbol(vm, c.this)?;
    Ok(describe(vm, a))
}
