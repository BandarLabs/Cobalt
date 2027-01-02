//! `WebAssembly.Table` and `WebAssembly.Global`.

use super::groups::Group;
use super::memory::sizes;
use super::{busy, from_wasm, known, to_wasm, wasm};
use crate::conv;
use crate::idl::{
    construct, illegal_this, new_object, op, plain_data, ro, rw, Interface, INTERFACE,
};
use kobo_js::bigint::BigInt;
use kobo_js::{Call, Obj, Res, Value, Vm};
use kobo_wasm::wasmi::core::ValType;
use kobo_wasm::wasmi::{self, Mutability, TableType, Val};

// The element type and address width never change, even when a table grows.
// Keep them on the wrapper so indexing needs only one visit to the store.
#[derive(Clone, Copy)]
struct Table {
    handle: wasmi::Table,
    group: Group,
    element: ValType,
    wide: bool,
}
impl Table {
    fn new(handle: wasmi::Table, group: Group, ty: TableType) -> Self {
        Self {
            handle,
            group,
            element: ty.element(),
            wide: ty.is_64(),
        }
    }
}
struct Global(wasmi::Global, Group);
plain_data!(Table, Global);

pub fn table_of(vm: &mut Vm, v: Value) -> Option<(wasmi::Table, Group)> {
    vm.host_data::<Table>(v).map(|t| (t.handle, t.group))
}
pub fn global_of(vm: &mut Vm, v: Value) -> Option<(wasmi::Global, Group)> {
    vm.host_data::<Global>(v).map(|g| (g.0, g.1))
}
/// The object for a table, the same each time.
pub fn table(vm: &mut Vm, t: wasmi::Table, group: Group) -> Obj {
    let key = format!("{t:?}");
    if let Some(o) = known(vm, &key, group) {
        return o;
    }
    let ty = t.ty(&*wasm(vm).store());
    let o = new_object(vm, &TABLE, Table::new(t, group, ty));
    wasm(vm).objects.insert(key, (o, group));
    o
}
pub fn global(vm: &mut Vm, g: wasmi::Global, group: Group) -> Obj {
    let key = format!("{g:?}");
    if let Some(o) = known(vm, &key, group) {
        return o;
    }
    let o = new_object(vm, &GLOBAL, Global(g, group));
    wasm(vm).objects.insert(key, (o, group));
    o
}
fn keep(vm: &mut Vm, key: String, o: Value, group: Group) -> Value {
    if let Some(o) = o.as_object() {
        wasm(vm).objects.insert(key, (o, group));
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
fn or_none(vm: &mut Vm, v: Option<Value>, ty: ValType, group: Group) -> Res<Val> {
    match v {
        Some(v) => to_wasm(vm, v, ty, group),
        None if ty == ValType::ExternRef => to_wasm(vm, Value::UNDEFINED, ty, group),
        None => Ok(Val::default(ty)),
    }
}

fn this_table(vm: &mut Vm, c: &Call) -> Res<Table> {
    match vm.host_data::<Table>(c.this) {
        Some(t) => Ok(*t),
        None => illegal_this(vm),
    }
}
#[inline]
fn index32(vm: &mut Vm, v: Value) -> Res<u32> {
    if let Some(i) = v.as_int().filter(|&i| i >= 0) {
        return Ok(i as u32);
    }
    Ok(conv::enforce(vm, v, 0.0, u32::MAX as f64)? as u32)
}

fn index64(vm: &mut Vm, v: Value) -> Res<u64> {
    let n = vm.to_bigint(v)?;
    vm.big(n)
        .to_u64()
        .ok_or_else(|| vm.type_error("The index is outside the unsigned 64-bit range"))
}

#[inline]
fn index(vm: &mut Vm, wide: bool, v: Value) -> Res<u64> {
    if wide {
        index64(vm, v)
    } else {
        index32(vm, v).map(u64::from)
    }
}

fn length(vm: &mut Vm, wide: bool, n: u64) -> Value {
    if wide {
        vm.new_big(BigInt::from_u64(n))
    } else {
        Value::num(n as f64)
    }
}

/// More places than this are refused, as each takes some memory.
const PLACES: u64 = 10_000_000;

pub static TABLE: Interface = Interface {
    name: "WebAssembly.Table",
    make: Some((1, |vm, c| {
        if !c.is_construct() {
            return Err(vm.type_error("Constructor Table requires 'new'"));
        }
        let v = c.arg(vm, 0);
        let wide = match conv::member(vm, v, "address")? {
            None => false,
            Some(a) => match &*vm.to_text(a)? {
                "i32" => false,
                "i64" => true,
                _ => return Err(vm.type_error("The table address must be i32 or i64")),
            },
        };
        let element = conv::member(vm, v, "element")?;
        let ty = type_of(vm, element)?;
        if !ty.is_ref() {
            return Err(vm.type_error("A table holds only references"));
        }
        let table_type = if wide {
            let (first, most) = sizes(vm, v, index64)?;
            TableType::new64(ty, first, most)
        } else {
            let (first, most) = sizes(vm, v, index32)?;
            TableType::new(ty, first, most)
        };
        let first_value = (c.argc > 1).then(|| c.arg(vm, 1));
        let first_value = first_value.filter(|v| !v.is_undefined());
        if table_type.minimum() > PLACES {
            return Err(vm.range_error("The table is too large"));
        }
        busy(vm, |vm| {
            let group = wasm(vm).groups.another();
            let init = or_none(vm, first_value, ty, group)?;
            let made = wasmi::Table::new(wasm(vm).store(), table_type, init);
            match made {
                Ok(t) => {
                    let o = construct(vm, c, &TABLE, Table::new(t, group, table_type))?;
                    Ok(keep(vm, format!("{t:?}"), o, group))
                }
                Err(e) => Err(vm.range_error(&e.to_string())),
            }
        })
    })),
    attrs: &[ro("length", |vm, c| {
        let table = this_table(vm, c)?;
        let n = table.handle.size(&*wasm(vm).store());
        Ok(length(vm, table.wide, n))
    })],
    methods: &[
        op("get", 1, |vm, c| {
            let table = this_table(vm, c)?;
            let at = c.arg(vm, 0);
            let at = index(vm, table.wide, at)?;
            match table.handle.get(&*wasm(vm).store(), at) {
                Some(v) => from_wasm(vm, &v, table.group),
                None => Err(vm.range_error("There is no such place in the table")),
            }
        }),
        op("set", 1, |vm, c| {
            let table = this_table(vm, c)?;
            let at = c.arg(vm, 0);
            let at = index(vm, table.wide, at)?;
            let v = (c.argc > 1).then(|| c.arg(vm, 1));
            let v = or_none(vm, v, table.element, table.group)?;
            let store = wasm(vm).store();
            // Check before the interpreter converts the index to a host usize.
            if usize::try_from(at).is_err() {
                return Err(vm.range_error("There is no such place in the table"));
            }
            match table.handle.set(store, at, v) {
                Ok(()) => Ok(Value::UNDEFINED),
                Err(_) => Err(vm.range_error("There is no such place in the table")),
            }
        }),
        op("grow", 1, |vm, c| {
            let table = this_table(vm, c)?;
            let by = c.arg(vm, 0);
            let by = index(vm, table.wide, by)?;
            let v = (c.argc > 1).then(|| c.arg(vm, 1));
            let v = or_none(vm, v, table.element, table.group)?;
            let store = wasm(vm).store();
            let _ = store.set_fuel(u64::MAX / 2);
            let is_much = table.handle.size(&*store).saturating_add(by) > PLACES;
            // Asked first, as a table that has grown stays as it is then.
            let was = (!is_much).then(|| table.handle.grow(&mut *store, by, v).ok());
            match was.flatten() {
                Some(n) => Ok(length(vm, table.wide, n)),
                None => Err(vm.range_error("The table cannot become that large")),
            }
        }),
    ],
    ..INTERFACE
};

fn value(vm: &mut Vm, c: &Call) -> Res<Value> {
    let Some((g, group)) = global_of(vm, c.this) else {
        return illegal_this(vm);
    };
    let v = g.get(&*wasm(vm).store());
    from_wasm(vm, &v, group)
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
        let how = match may_change {
            true => Mutability::Var,
            false => Mutability::Const,
        };
        busy(vm, |vm| {
            let group = wasm(vm).groups.another();
            let v = or_none(vm, is_given.then_some(v), ty, group)?;
            let g = wasmi::Global::new(wasm(vm).store(), v, how);
            let o = construct(vm, c, &GLOBAL, Global(g, group))?;
            Ok(keep(vm, format!("{g:?}"), o, group))
        })
    })),
    attrs: &[rw("value", value, |vm, c| {
        let Some((g, group)) = global_of(vm, c.this) else {
            return illegal_this(vm);
        };
        let ty = g.ty(&*wasm(vm).store());
        if !ty.mutability().is_mut() {
            return Err(vm.type_error("The global cannot be changed"));
        }
        let v = c.arg(vm, 0);
        let v = to_wasm(vm, v, ty.content(), group)?;
        let _ = g.set(wasm(vm).store(), v);
        Ok(Value::UNDEFINED)
    })],
    methods: &[op("valueOf", 0, value)],
    ..INTERFACE
};
