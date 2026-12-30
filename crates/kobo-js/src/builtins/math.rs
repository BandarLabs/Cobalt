//! `Math`.
//!
//! Scripts mostly round numbers that already are, or soon will be, small
//! integers, so those paths never leave 32-bit arithmetic: on the readers this
//! runs on, the library's `floor` is a function call.

use crate::number;
use crate::shape::attr;
use crate::value::{Res, Value};
use crate::vm::{Call, Vm};

pub(crate) fn init(vm: &mut Vm) {
    let math = vm.new_object();
    let constants = [
        ("E", std::f64::consts::E),
        ("LN10", std::f64::consts::LN_10),
        ("LN2", std::f64::consts::LN_2),
        ("LOG10E", std::f64::consts::LOG10_E),
        ("LOG2E", std::f64::consts::LOG2_E),
        ("PI", std::f64::consts::PI),
        ("SQRT1_2", std::f64::consts::FRAC_1_SQRT_2),
        ("SQRT2", std::f64::consts::SQRT_2),
    ];
    for (name, x) in constants {
        vm.def_value(math, name, Value::double(x), 0);
    }
    vm.def_tag(math, "Math");
    vm.def_fn(math, "abs", 1, abs);
    vm.def_fn(math, "ceil", 1, ceil);
    vm.def_fn(math, "floor", 1, floor);
    vm.def_fn(math, "round", 1, round);
    vm.def_fn(math, "trunc", 1, trunc);
    vm.def_fn(math, "sign", 1, sign);
    vm.def_fn(math, "sqrt", 1, sqrt);
    vm.def_fn(math, "max", 2, max);
    vm.def_fn(math, "min", 2, min);
    vm.def_fn(math, "pow", 2, pow);
    vm.def_fn(math, "atan2", 2, atan2);
    vm.def_fn(math, "hypot", 2, hypot);
    vm.def_fn(math, "imul", 2, imul);
    vm.def_fn(math, "clz32", 1, clz32);
    vm.def_fn(math, "random", 0, random);
    vm.def_fn(math, "sumPrecise", 1, sum_precise);
    for (i, (name, _)) in UNARY.iter().enumerate() {
        vm.def_fn_data(math, name, 1, unary, i as u32);
    }
    vm.def_value(vm.global, "Math", math.into(), attr::HIDDEN);
}

type Unary = fn(f64) -> f64;

/// The functions that are nothing but arithmetic on one double.
///
/// The curves come from one library on every computer instead of from the
/// system's own, which rounds the last digit its own way. A server writes such
/// numbers into its pages, and the page's script expects to find the same ones.
const UNARY: &[(&str, Unary)] = &[
    ("acos", libm::acos),
    ("acosh", libm::acosh),
    ("asin", libm::asin),
    ("asinh", libm::asinh),
    ("atan", libm::atan),
    ("atanh", libm::atanh),
    ("cbrt", libm::cbrt),
    ("cos", libm::cos),
    ("cosh", libm::cosh),
    // libm rounds exp(1) one unit above the nearest double. Use the
    // same correctly rounded constant we expose as Math.E.
    ("exp", |x| {
        if x == 1.0 {
            std::f64::consts::E
        } else {
            libm::exp(x)
        }
    }),
    ("expm1", libm::expm1),
    ("fround", number::fround),
    ("f16round", |x| {
        number::f16_bits_to_f64(number::f64_to_f16_bits(x))
    }),
    ("log", libm::log),
    ("log1p", libm::log1p),
    ("log10", libm::log10),
    ("log2", f64::log2),
    ("sin", libm::sin),
    ("sinh", libm::sinh),
    ("tan", libm::tan),
    ("tanh", libm::tanh),
];

fn unary(vm: &mut Vm, c: &Call) -> Res<Value> {
    let x = vm.to_number(c.arg(vm, 0))?;
    Ok(Value::num(UNARY[c.data as usize].1(x)))
}

/// `x` cut to an integer, when that fits with room to go one up or down and
/// the answer cannot be a minus zero.
#[inline(always)]
pub(crate) fn small(x: f64) -> Option<i32> {
    if x.abs() < 2_147_483_647.0 {
        let i = x as i32;
        if i != 0 || x > 0.0 {
            return Some(i);
        }
    }
    None
}

/// The functions that a step of a script can do in place of a call.
pub(crate) fn step_for(run: crate::vm::NativeFn) -> Option<crate::fast::Own> {
    use crate::fast::Own;
    let all: [(crate::vm::NativeFn, Own); 9] = [
        (floor, Own::Floor),
        (ceil, Own::Ceil),
        (trunc, Own::Trunc),
        (round, Own::Round),
        (abs, Own::Abs),
        (sqrt, Own::Sqrt),
        (min, Own::Min),
        (max, Own::Max),
        (imul, Own::Imul),
    ];
    let same = |f: crate::vm::NativeFn| std::ptr::fn_addr_eq(f, run);
    all.into_iter().find(|&(f, _)| same(f)).map(|(_, own)| own)
}

fn floor(vm: &mut Vm, c: &Call) -> Res<Value> {
    let v = c.arg(vm, 0);
    if v.is_int() {
        return Ok(v);
    }
    let x = vm.to_number(v)?;
    Ok(match small(x) {
        Some(i) => Value::int(if f64::from(i) > x { i - 1 } else { i }),
        None => Value::num(x.floor()),
    })
}

fn ceil(vm: &mut Vm, c: &Call) -> Res<Value> {
    let v = c.arg(vm, 0);
    if v.is_int() {
        return Ok(v);
    }
    let x = vm.to_number(v)?;
    Ok(match small(x) {
        Some(i) => Value::int(if f64::from(i) < x { i + 1 } else { i }),
        None => Value::num(x.ceil()),
    })
}

fn trunc(vm: &mut Vm, c: &Call) -> Res<Value> {
    let v = c.arg(vm, 0);
    if v.is_int() {
        return Ok(v);
    }
    let x = vm.to_number(v)?;
    Ok(match small(x) {
        Some(i) => Value::int(i),
        None => Value::num(x.trunc()),
    })
}

fn round(vm: &mut Vm, c: &Call) -> Res<Value> {
    let v = c.arg(vm, 0);
    if v.is_int() {
        return Ok(v);
    }
    let x = vm.to_number(v)?;
    Ok(match small(x) {
        Some(i) => {
            // Exact, because both lie within one of each other.
            let rest = x - f64::from(i);
            if rest >= 0.5 {
                Value::int(i + 1)
            } else if rest < -0.5 {
                Value::int(i - 1)
            } else {
                Value::int(i)
            }
        }
        None => Value::num(number::round(x)),
    })
}

fn abs(vm: &mut Vm, c: &Call) -> Res<Value> {
    let v = c.arg(vm, 0);
    if let Some(n) = v.as_int().and_then(i32::checked_abs) {
        return Ok(Value::int(n));
    }
    Ok(Value::num(vm.to_number(v)?.abs()))
}

fn sign(vm: &mut Vm, c: &Call) -> Res<Value> {
    let v = c.arg(vm, 0);
    if let Some(n) = v.as_int() {
        return Ok(Value::int(n.signum()));
    }
    let x = vm.to_number(v)?;
    // Not a number and both zeros are their own answer.
    Ok(Value::num(if x.is_nan() || x == 0.0 {
        x
    } else {
        x.signum()
    }))
}

fn sqrt(vm: &mut Vm, c: &Call) -> Res<Value> {
    Ok(Value::num(vm.to_number(c.arg(vm, 0))?.sqrt()))
}

fn max(vm: &mut Vm, c: &Call) -> Res<Value> {
    if c.argc == 2 {
        if let Some((a, b)) = Value::both_int(c.arg(vm, 0), c.arg(vm, 1)) {
            return Ok(Value::int(a.max(b)));
        }
    }
    let mut best = f64::NEG_INFINITY;
    for i in 0..c.argc {
        let x = vm.to_number(c.arg(vm, i))?;
        // Every argument is converted, even once the answer is known. `best`
        // stays not a number because nothing compares above it.
        if x > best || x.is_nan() || (x == 0.0 && best == 0.0 && x.is_sign_positive()) {
            best = x;
        }
        if best.is_nan() {
            return rest_then_nan(vm, c, i + 1);
        }
    }
    Ok(Value::num(best))
}

fn min(vm: &mut Vm, c: &Call) -> Res<Value> {
    if c.argc == 2 {
        if let Some((a, b)) = Value::both_int(c.arg(vm, 0), c.arg(vm, 1)) {
            return Ok(Value::int(a.min(b)));
        }
    }
    let mut best = f64::INFINITY;
    for i in 0..c.argc {
        let x = vm.to_number(c.arg(vm, i))?;
        if x < best || x.is_nan() || (x == 0.0 && best == 0.0 && x.is_sign_negative()) {
            best = x;
        }
        if best.is_nan() {
            return rest_then_nan(vm, c, i + 1);
        }
    }
    Ok(Value::num(best))
}

fn rest_then_nan(vm: &mut Vm, c: &Call, from: usize) -> Res<Value> {
    for i in from..c.argc {
        vm.to_number(c.arg(vm, i))?;
    }
    Ok(Value::NAN)
}

fn pow(vm: &mut Vm, c: &Call) -> Res<Value> {
    let x = vm.to_number(c.arg(vm, 0))?;
    let y = vm.to_number(c.arg(vm, 1))?;
    Ok(Value::num(number::pow(x, y)))
}

fn atan2(vm: &mut Vm, c: &Call) -> Res<Value> {
    let y = vm.to_number(c.arg(vm, 0))?;
    let x = vm.to_number(c.arg(vm, 1))?;
    Ok(Value::num(libm::atan2(y, x)))
}

fn hypot(vm: &mut Vm, c: &Call) -> Res<Value> {
    if c.argc == 2 {
        let pair = [vm.to_number(c.arg(vm, 0))?, vm.to_number(c.arg(vm, 1))?];
        return Ok(Value::num(number::hypot(&pair)));
    }
    let mut all = Vec::with_capacity(c.argc);
    for i in 0..c.argc {
        all.push(vm.to_number(c.arg(vm, i))?);
    }
    Ok(Value::num(number::hypot(&all)))
}

fn imul(vm: &mut Vm, c: &Call) -> Res<Value> {
    let a = vm.to_int32(c.arg(vm, 0))?;
    let b = vm.to_int32(c.arg(vm, 1))?;
    Ok(Value::int(a.wrapping_mul(b)))
}

fn clz32(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = vm.to_uint32(c.arg(vm, 0))?;
    Ok(Value::int(n.leading_zeros() as i32))
}

fn random(vm: &mut Vm, _: &Call) -> Res<Value> {
    let mut x = vm.random;
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    // Zero is the one state the generator cannot leave.
    vm.random = if x == 0 { 0x9E37_79B9_7F4A_7C15 } else { x };
    // The multiplication hides the weak low bits; taking the 53 bits in two
    // halves keeps the conversion to a double within the hardware.
    let bits = x.wrapping_mul(0x2545_F491_4F6C_DD1D);
    let high = f64::from((bits >> 37) as u32);
    let low = f64::from((bits >> 11) as u32 & 0x3FF_FFFF);
    Ok(Value::double(
        (high * 67_108_864.0 + low) / 9_007_199_254_740_992.0,
    ))
}

fn sum_precise(vm: &mut Vm, c: &Call) -> Res<Value> {
    let items = c.arg(vm, 0);
    if items.is_nullish() {
        return Err(vm.type_error("Math.sumPrecise needs an iterable of numbers"));
    }
    let mut sum = number::ExactSum::new();
    vm.iterate(items, |vm, item| match item.as_num() {
        Some(x) => {
            sum.add(x);
            vm.tick()
        }
        None => Err(vm.type_error("Math.sumPrecise can only add numbers")),
    })?;
    Ok(Value::num(sum.finish()))
}

#[cfg(test)]
mod tests {
    use crate::{Limits, Vm};

    #[test]
    fn a_curve_ends_in_the_digits_that_a_server_writes() {
        let mut vm = Vm::new(Limits::default());
        for (call, wanted) in [
            ("atan(10)", "1.4711276743037347"),
            ("sinh(2)", "3.626860407847019"),
            ("exp(1)", "2.718281828459045"),
            ("exp(-1)", "0.36787944117144233"),
            ("exp(1.0000000000000002) > Math.E", "true"),
            ("expm1(1)", "1.718281828459045"),
            ("atan2(1, 10)", "0.09966865249116204"),
            ("log1p(2)", "1.0986122886681096"),
            ("expm1(-0) === 0 && 1 / Math.expm1(-0)", "-Infinity"),
            ("asinh(-0) === 0 && 1 / Math.asinh(-0)", "-Infinity"),
            ("acosh(0.5)", "NaN"),
            ("atanh(1)", "Infinity"),
        ] {
            let value = match vm.eval_script(&format!("Math.{call}"), "test") {
                Ok(v) => vm.describe(v),
                Err(t) => vm.describe(t.value()),
            };
            assert_eq!(value, wanted, "{call}");
        }
    }
}
