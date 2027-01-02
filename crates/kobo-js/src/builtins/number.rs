//! `Number`, and the function objects of `parseInt` and `parseFloat` that the
//! global object shares.

use crate::atom::View;
use crate::data::Kind;
use crate::number;
use crate::value::{Res, Value};
use crate::vm::{Call, Vm, MAX_SAFE};

pub(crate) fn init(vm: &mut Vm) {
    let object_proto = vm.intr.object_proto;
    let proto = vm.new_with(object_proto, Kind::number(0.0));
    vm.intr.number_proto = proto;
    let ctor = vm.def_class("Number", 1, construct, proto);

    let constants = [
        ("MAX_VALUE", f64::MAX),
        // The smallest double above zero, not the smallest normal one.
        ("MIN_VALUE", f64::from_bits(1)),
        ("NaN", f64::NAN),
        ("NEGATIVE_INFINITY", f64::NEG_INFINITY),
        ("POSITIVE_INFINITY", f64::INFINITY),
        ("MAX_SAFE_INTEGER", MAX_SAFE),
        ("MIN_SAFE_INTEGER", -MAX_SAFE),
        ("EPSILON", f64::EPSILON),
    ];
    for (name, x) in constants {
        vm.def_value(ctor, name, Value::double(x), 0);
    }
    vm.def_fn(ctor, "isFinite", 1, is_finite);
    vm.def_fn(ctor, "isInteger", 1, is_integer);
    vm.def_fn(ctor, "isNaN", 1, is_nan);
    vm.def_fn(ctor, "isSafeInteger", 1, is_safe_integer);
    vm.def_fn(ctor, "parseFloat", 1, parse_float);
    vm.def_fn(ctor, "parseInt", 2, parse_int);

    vm.def_fn(proto, "toExponential", 1, to_exponential);
    vm.def_fn(proto, "toFixed", 1, to_fixed);
    vm.def_fn(proto, "toLocaleString", 0, to_locale_string);
    vm.def_fn(proto, "toPrecision", 1, to_precision);
    vm.def_fn(proto, "toString", 1, to_string);
    vm.def_fn(proto, "valueOf", 0, value_of);
}

fn construct(vm: &mut Vm, c: &Call) -> Res<Value> {
    let x = if c.argc == 0 {
        0.0
    } else {
        let n = vm.to_numeric(c.arg(vm, 0))?;
        match n.as_bigint() {
            Some(b) => vm.big(b).to_f64(),
            None => n.as_num().unwrap_or(f64::NAN),
        }
    };
    if !c.is_construct() {
        return Ok(Value::num(x));
    }
    let proto = vm.proto_from(c.new_target, |i| i.number_proto)?;
    Ok(vm.new_with(proto, Kind::number(x)).into())
}

/// ThisNumberValue.
fn this_number(vm: &mut Vm, c: &Call, method: &str) -> Res<f64> {
    if let Some(x) = c.this.as_num() {
        return Ok(x);
    }
    if let Some(o) = c.this.as_object() {
        if let Kind::Number(x) = vm.heap.obj(o).kind {
            return Ok(x.0);
        }
    }
    Err(vm.type_error(&format!(
        "Number.prototype.{method} was called on something that is not a number"
    )))
}

fn text(vm: &mut Vm, s: String) -> Res<Value> {
    Ok(vm.new_latin1(s.into_bytes()))
}

fn to_string(vm: &mut Vm, c: &Call) -> Res<Value> {
    let x = this_number(vm, c, "toString")?;
    let radix = c.arg(vm, 0);
    let radix = if radix.is_undefined() {
        10.0
    } else {
        vm.to_integer(radix)?
    };
    if !(2.0..=36.0).contains(&radix) {
        return Err(vm.range_error("toString() radix must be between 2 and 36"));
    }
    if radix == 10.0 {
        return Ok(vm.to_string(Value::num(x))?.into());
    }
    text(vm, number::to_radix(x, radix as u32))
}

fn to_fixed(vm: &mut Vm, c: &Call) -> Res<Value> {
    let x = this_number(vm, c, "toFixed")?;
    let digits = vm.to_integer(c.arg(vm, 0))?;
    if !(0.0..=100.0).contains(&digits) {
        return Err(vm.range_error("toFixed() digits argument must be between 0 and 100"));
    }
    text(vm, number::to_fixed(x, digits as usize))
}

fn to_exponential(vm: &mut Vm, c: &Call) -> Res<Value> {
    let x = this_number(vm, c, "toExponential")?;
    let given = c.arg(vm, 0);
    let digits = vm.to_integer(given)?;
    if !x.is_finite() {
        return text(vm, number::to_string(x));
    }
    if !(0.0..=100.0).contains(&digits) {
        return Err(vm.range_error("toExponential() argument must be between 0 and 100"));
    }
    text(
        vm,
        number::to_exponential(x, (!given.is_undefined()).then_some(digits as usize)),
    )
}

fn to_precision(vm: &mut Vm, c: &Call) -> Res<Value> {
    let x = this_number(vm, c, "toPrecision")?;
    let given = c.arg(vm, 0);
    if given.is_undefined() {
        return Ok(vm.to_string(Value::num(x))?.into());
    }
    let precision = vm.to_integer(given)?;
    if !x.is_finite() {
        return text(vm, number::to_string(x));
    }
    if !(1.0..=100.0).contains(&precision) {
        return Err(vm.range_error("toPrecision() argument must be between 1 and 100"));
    }
    text(vm, number::to_precision(x, precision as usize))
}

fn value_of(vm: &mut Vm, c: &Call) -> Res<Value> {
    if c.this.is_number() {
        return Ok(c.this);
    }
    Ok(Value::num(this_number(vm, c, "valueOf")?))
}

fn to_locale_string(vm: &mut Vm, c: &Call) -> Res<Value> {
    let x = this_number(vm, c, "toLocaleString")?;
    let (locales, options) = (c.arg(vm, 0), c.arg(vm, 1));
    super::intl::number_to_locale_string(vm, Value::num(x), locales, options)
}

pub(crate) fn step_for(run: crate::vm::NativeFn) -> Option<crate::fast::Own> {
    if std::ptr::fn_addr_eq(run, is_finite as crate::vm::NativeFn) {
        return Some(crate::fast::Own::IsFinite);
    }
    std::ptr::fn_addr_eq(run, is_nan as crate::vm::NativeFn).then_some(crate::fast::Own::IsNaN)
}

fn is_finite(vm: &mut Vm, c: &Call) -> Res<Value> {
    Ok(c.arg(vm, 0).as_num().is_some_and(f64::is_finite).into())
}

fn is_nan(vm: &mut Vm, c: &Call) -> Res<Value> {
    Ok(c.arg(vm, 0).as_num().is_some_and(f64::is_nan).into())
}

fn is_integer(vm: &mut Vm, c: &Call) -> Res<Value> {
    let v = c.arg(vm, 0);
    Ok((v.is_int() || v.as_num().is_some_and(|x| x.is_finite() && x.trunc() == x)).into())
}

fn is_safe_integer(vm: &mut Vm, c: &Call) -> Res<Value> {
    let v = c.arg(vm, 0);
    Ok((v.is_int()
        || v.as_num()
            .is_some_and(|x| x.abs() <= MAX_SAFE && x.trunc() == x))
    .into())
}

fn parse_float(vm: &mut Vm, c: &Call) -> Res<Value> {
    let v = c.arg(vm, 0);
    if v.is_int() {
        return Ok(v);
    }
    let s = vm.to_string(v)?;
    vm.heap.work(vm.heap.str_len(s));
    Ok(Value::num(number::parse_float(vm.heap.view(s))))
}

fn parse_int(vm: &mut Vm, c: &Call) -> Res<Value> {
    let v = c.arg(vm, 0);
    let radix = c.arg(vm, 1);
    let decimal = radix.is_undefined() || radix == Value::int(10);
    if decimal && v.is_int() {
        return Ok(v);
    }
    if decimal && v.is_double() {
        // Between these bounds a number prints without an exponent, and its
        // text up to the point is its whole part.
        let x = v.as_num().unwrap_or(f64::NAN);
        if x.abs() >= 1e-6 && x.abs() < 1e21 {
            return Ok(Value::num(x.trunc()));
        }
    }
    let s = vm.to_string(v)?;
    let radix = vm.to_int32(radix)?;
    if decimal {
        // Text that is a short run of digits, as attributes and form fields
        // hold.
        if let View::Latin1(b) = vm.heap.view(s) {
            if (1..=9).contains(&b.len()) && b.iter().all(u8::is_ascii_digit) {
                return Ok(Value::int(
                    b.iter().fold(0, |n, &d| n * 10 + i32::from(d - b'0')),
                ));
            }
        }
    }
    vm.heap.work(vm.heap.str_len(s));
    Ok(Value::num(number::parse_int(vm.heap.view(s), radix)))
}
