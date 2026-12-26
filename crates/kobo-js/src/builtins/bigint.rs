//! `BigInt`.

use crate::bigint::BigInt;
use crate::data::Kind;
use crate::value::{Big, Res, Value};
use crate::vm::{Call, Hint, Vm};

pub(crate) fn init(vm: &mut Vm) {
    let proto = vm.new_object();
    vm.intr.bigint_proto = proto;
    let ctor = vm.def_class("BigInt", 1, construct, proto);
    vm.def_fn(ctor, "asUintN", 2, as_uint_n);
    vm.def_fn(ctor, "asIntN", 2, as_int_n);
    vm.def_fn(proto, "toLocaleString", 0, to_locale_string);
    vm.def_fn(proto, "toString", 0, to_string);
    vm.def_fn(proto, "valueOf", 0, value_of);
    vm.def_tag(proto, "BigInt");
}

fn construct(vm: &mut Vm, c: &Call) -> Res<Value> {
    if c.is_construct() {
        return Err(vm.type_error("BigInt is not a constructor"));
    }
    let v = vm.to_primitive(c.arg(vm, 0), Hint::Number)?;
    if let Some(n) = v.as_int() {
        return Ok(vm.new_big(BigInt::from_i64(i64::from(n))));
    }
    if let Some(x) = v.as_num() {
        return match BigInt::from_f64(x) {
            Some(n) => Ok(vm.new_big(n)),
            None => {
                let t = vm.show(v);
                Err(vm.range_error(&format!(
                    "{t} cannot be converted to a BigInt because it is not an integer"
                )))
            }
        };
    }
    Ok(vm.to_bigint(v)?.into())
}

fn as_uint_n(vm: &mut Vm, c: &Call) -> Res<Value> {
    let bits = vm.to_index(c.arg(vm, 0))?;
    let n = vm.to_bigint(c.arg(vm, 1))?;
    match vm.big(n).as_uint_n(bits as u64) {
        Ok(n) => Ok(vm.new_big(n)),
        Err(_) => Err(vm.range_error("Maximum BigInt size exceeded")),
    }
}

fn as_int_n(vm: &mut Vm, c: &Call) -> Res<Value> {
    let bits = vm.to_index(c.arg(vm, 0))?;
    let n = vm.to_bigint(c.arg(vm, 1))?;
    let n = vm.big(n).as_int_n(bits as u64);
    Ok(vm.new_big(n))
}

/// ThisBigIntValue.
fn this_big(vm: &mut Vm, c: &Call, method: &str) -> Res<Big> {
    if let Some(b) = c.this.as_bigint() {
        return Ok(b);
    }
    if let Some(o) = c.this.as_object() {
        if let Kind::BigIntObject(b) = vm.heap.obj(o).kind {
            return Ok(b);
        }
    }
    Err(vm.type_error(&format!(
        "BigInt.prototype.{method} was called on something that is not a BigInt"
    )))
}

fn to_string(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_big(vm, c, "toString")?;
    let radix = c.arg(vm, 0);
    let radix = if radix.is_undefined() {
        10.0
    } else {
        vm.to_integer(radix)?
    };
    if !(2.0..=36.0).contains(&radix) {
        return Err(vm.range_error("toString() radix must be between 2 and 36"));
    }
    vm.heap.work(vm.big(n).bit_length() as usize * 32);
    let text = vm.big(n).to_string_radix(radix as u32);
    Ok(vm.new_latin1(text.into_bytes()))
}

fn to_locale_string(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_big(vm, c, "toLocaleString")?;
    let (locales, options) = (c.arg(vm, 0), c.arg(vm, 1));
    super::intl::number_to_locale_string(vm, n.into(), locales, options)
}

fn value_of(vm: &mut Vm, c: &Call) -> Res<Value> {
    Ok(this_big(vm, c, "valueOf")?.into())
}
