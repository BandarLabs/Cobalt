//! `WebAssembly.Table` and `WebAssembly.Global`.

use super::memory::sizes;
use super::{from_wasm, to_wasm, wasm};
use crate::conv;
use crate::idl::{
    construct, illegal_this, new_object, op, plain_data, ro, rw, Interface, INTERFACE,
};
use kobo_js::{Call, Obj, Res, Value, Vm};
use kobo_wasm::wasmi::core::ValType;
use kobo_wasm::wasmi::{self, Mutability, TableType, Val};

struct Table(wasmi::Table);
struct Global(wasmi::Global);
plain_data!(Table, Global);

pub fn table_of(vm: &mut Vm, v: Value) -> Option<wasmi::Table> {
    vm.host_data::<Table>(v).map(|t| t.0)
}
pub fn global_of(vm: &mut Vm, v: Value) -> Option<wasmi::Global> {
    vm.host_data::<Global>(v).map(|g| g.0)
}
/// The object for a table, the same each time.
pub fn table(vm: &mut Vm, t: wasmi::Table) -> Obj {
    let key = format!("{t:?}");
    if let Some(&o) = wasm(vm).objects.get(&key) {
        return o;
    }
    let o = new_object(vm, &TABLE, Table(t));
    wasm(vm).objects.insert(key, o);
    o
}
pub fn global(vm: &mut Vm, g: wasmi::Global) -> Obj {
    let key = format!("{g:?}");
    if let Some(&o) = wasm(vm).objects.get(&key) {
        return o;
    }
    let o = new_object(vm, &GLOBAL, Global(g));
    wasm(vm).objects.insert(key, o);
    o
}
fn keep(vm: &mut Vm, key: String, o: Value) -> Value {
    if let Some(o) = o.as_object() {
        wasm(vm).objects.insert(key, o);
    }
    o
}
fn type_of(vm: &mut Vm, name: Option<Value>) -> Res<ValType> {
    let name = name.unwrap_or(Value::UNDEFINED);
    Ok(match &*vm.to_text(name)? {
        "i32" => ValType::I32,
        "i64" => ValType::I64,
        "f32" => ValType::F32,
        "f64" => ValType::F64,
        "v128" => ValType::V128,
        "anyfunc" | "funcref" => ValType::FuncRef,
        "externref" => ValType::ExternRef,
        _ => return Err(vm.type_error("There is no such type of a value")),
    })
}
/// What is there when a script says nothing of it: `undefined` where a module
/// holds values of scripts, and otherwise nothing.
fn or_none(vm: &mut Vm, v: Option<Value>, ty: ValType) -> Res<Val> {
    match v {
        Some(v) => to_wasm(vm, v, ty),
        None if ty == ValType::ExternRef => to_wasm(vm, Value::UNDEFINED, ty),
        None => Ok(Val::default(ty)),
    }
}

fn this_table(vm: &mut Vm, c: &Call) -> Res<wasmi::Table> {
    match table_of(vm, c.this) {
        Some(t) => Ok(t),
        None => illegal_this(vm),
    }
}
const MOST: f64 = u32::MAX as f64;
/// More places than this are refused, as each takes some memory.
const PLACES: f64 = 10_000_000.0;

pub static TABLE: Interface = Interface {
    name: "WebAssembly.Table",
    make: Some((1, |vm, c| {
        if !c.is_construct() {
            return Err(vm.type_error("Constructor Table requires 'new'"));
        }
        let v = c.arg(vm, 0);
        let (first, most) = sizes(vm, v, MOST)?;
        let element = conv::member(vm, v, "element")?;
        let ty = type_of(vm, element)?;
        if !ty.is_ref() {
            return Err(vm.type_error("A table holds only references"));
        }
        let first_value = (c.argc > 1).then(|| c.arg(vm, 1));
        let first_value = first_value.filter(|v| !v.is_undefined());
        let init = or_none(vm, first_value, ty)?;
        if f64::from(first) > PLACES {
            return Err(vm.range_error("The table is too large"));
        }
        let made = wasmi::Table::new(wasm(vm).store(), TableType::new(ty, first, most), init);
        match made {
            Ok(t) => {
                let o = construct(vm, c, &TABLE, Table(t))?;
                Ok(keep(vm, format!("{t:?}"), o))
            }
            Err(e) => Err(vm.range_error(&e.to_string())),
        }
    })),
    attrs: &[ro("length", |vm, c| {
        let t = this_table(vm, c)?;
        Ok(Value::num(t.size(&*wasm(vm).store()) as f64))
    })],
    methods: &[
        op("get", 1, |vm, c| {
            let t = this_table(vm, c)?;
            let at = c.arg(vm, 0);
            let at = conv::enforce(vm, at, 0.0, MOST)?;
            match t.get(&*wasm(vm).store(), at as u64) {
                Some(v) => from_wasm(vm, &v),
                None => Err(vm.range_error("There is no such place in the table")),
            }
        }),
        op("set", 1, |vm, c| {
            let t = this_table(vm, c)?;
            let at = c.arg(vm, 0);
            let at = conv::enforce(vm, at, 0.0, MOST)?;
            let ty = t.ty(&*wasm(vm).store()).element();
            let v = (c.argc > 1).then(|| c.arg(vm, 1));
            let v = or_none(vm, v, ty)?;
            match t.set(wasm(vm).store(), at as u64, v) {
                Ok(()) => Ok(Value::UNDEFINED),
                Err(_) => Err(vm.range_error("There is no such place in the table")),
            }
        }),
        op("grow", 1, |vm, c| {
            let t = this_table(vm, c)?;
            let by = c.arg(vm, 0);
            let by = conv::enforce(vm, by, 0.0, MOST)?;
            let ty = t.ty(&*wasm(vm).store()).element();
            let v = (c.argc > 1).then(|| c.arg(vm, 1));
            let v = or_none(vm, v, ty)?;
            let store = wasm(vm).store();
            let _ = store.set_fuel(u64::MAX / 2);
            let is_much = t.size(&*store) as f64 + by > PLACES;
            // Asked first, as a table that has grown stays as it is then.
            let was = (!is_much).then(|| t.grow(&mut *store, by as u64, v).ok());
            match was.flatten() {
                Some(n) => Ok(Value::num(n as f64)),
                None => Err(vm.range_error("The table cannot become that large")),
            }
        }),
    ],
    ..INTERFACE
};

fn value(vm: &mut Vm, c: &Call) -> Res<Value> {
    let Some(g) = global_of(vm, c.this) else {
        return illegal_this(vm);
    };
    let v = g.get(&*wasm(vm).store());
    from_wasm(vm, &v)
}
pub static GLOBAL: Interface = Interface {
    name: "WebAssembly.Global",
    make: Some((1, |vm, c| {
        if !c.is_construct() {
            return Err(vm.type_error("Constructor Global requires 'new'"));
        }
        let v = c.arg(vm, 0);
        if !v.is_object() {
            return Err(vm.type_error("The first argument is to be an object with the type"));
        }
        let may_change = conv::member_bool(vm, v, "mutable", false)?;
        let ty = conv::member(vm, v, "value")?;
        let ty = type_of(vm, ty)?;
        if ty == ValType::V128 {
            return Err(vm.type_error("A script has no value of the type v128"));
        }
        let v = c.arg(vm, 1);
        let is_given = !v.is_undefined() || (c.argc > 1 && ty == ValType::ExternRef);
        let v = or_none(vm, is_given.then_some(v), ty)?;
        let how = match may_change {
            true => Mutability::Var,
            false => Mutability::Const,
        };
        let g = wasmi::Global::new(wasm(vm).store(), v, how);
        let o = construct(vm, c, &GLOBAL, Global(g))?;
        Ok(keep(vm, format!("{g:?}"), o))
    })),
    attrs: &[rw("value", value, |vm, c| {
        let Some(g) = global_of(vm, c.this) else {
            return illegal_this(vm);
        };
        let ty = g.ty(&*wasm(vm).store());
        if !ty.mutability().is_mut() {
            return Err(vm.type_error("The global cannot be changed"));
        }
        let v = c.arg(vm, 0);
        let v = to_wasm(vm, v, ty.content())?;
        let _ = g.set(wasm(vm).store(), v);
        Ok(Value::UNDEFINED)
    })],
    methods: &[op("valueOf", 0, value)],
    ..INTERFACE
};
