//! `CSSNumericValue` and all below it: numbers with units and arithmetic with
//! them, as objects.

use super::amount::{unit, Num, Op, Type, BASES};
use super::lists::{self, List};
use super::STYLE_VALUE;
use crate::conv;
use crate::error::dom_error;
use crate::idl::{
    construct, illegal_this, need, new_object, op, plain_data, ro, rw, Attr, Interface, INTERFACE,
};
use kobo_js::data::HostData;
use kobo_js::{Call, Marker, Obj, Res, Value, Vm};
use std::any::Any;

/// How deep arithmetic may go, and how many numbers may be in it. The same
/// object may stand in many places of another, so that a few lines of a script
/// would otherwise make something without an end.
const DEEPEST: u32 = 128;
const LARGEST: u32 = 1 << 16;

struct Unit {
    n: f64,
    unit: &'static str,
}
plain_data!(Unit);
struct Math {
    op: Op,
    parts: Vec<Value>,
    kind: Type,
    depth: u32,
    size: u32,
    /// What `values` gives, once a script has asked for it.
    list: Value,
}
impl HostData for Math {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        m.values(&self.parts);
        m.value(self.list);
    }
    fn weigh(&self) -> usize {
        120 + self.parts.len() * 8
    }
}

static NUMERIC: Interface = Interface {
    name: "CSSNumericValue",
    parent: Some(&STYLE_VALUE),
    methods: &[
        op("add", 0, |vm, c| {
            let all = operands(vm, c, Op::Sum)?;
            put_together(vm, Op::Sum, all)
        }),
        op("sub", 0, |vm, c| {
            let mut all = operands(vm, c, Op::Sum)?;
            let own = all.len() - c.argc;
            for v in &mut all[own..] {
                *v = negated(vm, *v)?;
            }
            put_together(vm, Op::Sum, all)
        }),
        op("mul", 0, |vm, c| {
            let all = operands(vm, c, Op::Product)?;
            put_together(vm, Op::Product, all)
        }),
        op("div", 0, |vm, c| {
            let mut all = operands(vm, c, Op::Product)?;
            let own = all.len() - c.argc;
            for v in &mut all[own..] {
                *v = inverted(vm, *v)?;
            }
            put_together(vm, Op::Product, all)
        }),
        op("min", 0, |vm, c| {
            let all = operands(vm, c, Op::Min)?;
            put_together(vm, Op::Min, all)
        }),
        op("max", 0, |vm, c| {
            let all = operands(vm, c, Op::Max)?;
            put_together(vm, Op::Max, all)
        }),
        op("equals", 0, |vm, c| {
            let own = this(vm, c)?;
            let mut same = true;
            for i in 0..c.argc {
                let v = c.arg(vm, i);
                let v = numberish(vm, v)?;
                same &= num(vm, v).is_some_and(|n| n == own);
            }
            Ok(Value::bool(same))
        }),
        op("to", 1, to),
        op("toSum", 0, to_sum),
        op("type", 0, |vm, c| {
            let Some(t) = kind(vm, c.this) else {
                return illegal_this(vm);
            };
            let powers = BASES.iter().zip(t.powers).filter(|x| x.1 != 0);
            let mut all: Vec<(&str, Value)> = powers.map(|(b, n)| (*b, Value::int(n))).collect();
            if let Some(h) = t.hint {
                all.push(("percentHint", vm.new_str(BASES[h])));
            }
            Ok(conv::dict(vm, &all).into())
        }),
    ],
    statics: &[op("parse", 1, |vm, c| {
        crate::idl::need(vm, c, 1)?;
        let v = c.arg(vm, 0);
        let text = conv::usv(vm, v)?.to_str();
        match Num::read(&kobo_dom::token::preprocess(&text)) {
            Some(n) => object(vm, &n),
            None => Err(dom_error(vm, "SyntaxError", "This is not a number.")),
        }
    })],
    ..INTERFACE
};
static UNIT: Interface = Interface {
    name: "CSSUnitValue",
    parent: Some(&NUMERIC),
    make: Some((2, |vm, c| {
        let n = c.arg(vm, 0);
        let n = conv::double(vm, n)?;
        let u = c.arg(vm, 1);
        let u = conv::usv(vm, u)?.to_str();
        match unit(&u) {
            Some(unit) => construct(vm, c, &UNIT, Unit { n, unit }),
            None => Err(vm.type_error(&format!("There is no unit '{u}'."))),
        }
    })),
    attrs: &[
        rw(
            "value",
            |vm, c| match vm.host_data::<Unit>(c.this) {
                Some(u) => Ok(Value::num(u.n)),
                None => illegal_this(vm),
            },
            |vm, c| {
                let v = c.arg(vm, 0);
                let n = conv::double(vm, v)?;
                match vm.host_data_mut::<Unit>(c.this) {
                    Some(u) => u.n = n,
                    None => return illegal_this(vm),
                }
                Ok(Value::UNDEFINED)
            },
        ),
        ro("unit", |vm, c| match vm.host_data::<Unit>(c.this) {
            Some(u) => {
                let unit = u.unit;
                Ok(vm.new_str(unit))
            }
            None => illegal_this(vm),
        }),
    ],
    ..INTERFACE
};
static MATH: Interface = Interface {
    name: "CSSMathValue",
    parent: Some(&NUMERIC),
    attrs: &[ro("operator", |vm, c| match vm.host_data::<Math>(c.this) {
        Some(m) => {
            let name = m.op.name();
            Ok(vm.new_str(name))
        }
        None => illegal_this(vm),
    })],
    ..INTERFACE
};
/// The arithmetic there is: how many numbers each needs, and by which names
/// they are found.
macro_rules! math {
    ($($id:ident $name:literal $op:expr, $needs:literal, [$($attr:expr),*];)*) => {
        $(static $id: Interface = Interface {
            name: $name,
            parent: Some(&MATH),
            make: Some(($needs, |vm, c| made(vm, c, $op))),
            attrs: &[$($attr),*],
            ..INTERFACE
        };)*
    };
}
math! {
    SUM "CSSMathSum" Op::Sum, 0, [VALUES.with(Op::Sum as u32)];
    PRODUCT "CSSMathProduct" Op::Product, 0, [VALUES.with(Op::Product as u32)];
    NEGATE "CSSMathNegate" Op::Negate, 1, [ro("value", part).with(part_of(Op::Negate, 0))];
    INVERT "CSSMathInvert" Op::Invert, 1, [ro("value", part).with(part_of(Op::Invert, 0))];
    MIN "CSSMathMin" Op::Min, 0, [VALUES.with(Op::Min as u32)];
    MAX "CSSMathMax" Op::Max, 0, [VALUES.with(Op::Max as u32)];
    CLAMP "CSSMathClamp" Op::Clamp, 3, [
        ro("lower", part).with(part_of(Op::Clamp, 0)),
        ro("value", part).with(part_of(Op::Clamp, 1)),
        ro("upper", part).with(part_of(Op::Clamp, 2))
    ];
}
pub static NUMBERS: Interface = Interface {
    name: "CSSNumericArray",
    attrs: &[ro("length", |vm, c| lists::length(vm, c, List::Numbers))],
    setup: Some(crate::lists::iterable),
    ..INTERFACE
};
pub static ALL: [&Interface; 8] = [&UNIT, &SUM, &PRODUCT, &NEGATE, &INVERT, &MIN, &MAX, &CLAMP];
fn interface(op: Op) -> &'static Interface {
    match op {
        Op::Sum => &SUM,
        Op::Product => &PRODUCT,
        Op::Negate => &NEGATE,
        Op::Invert => &INVERT,
        Op::Min => &MIN,
        Op::Max => &MAX,
        Op::Clamp => &CLAMP,
    }
}

const fn part_of(op: Op, i: u32) -> u32 {
    (op as u32) << 4 | i
}
fn math_of(vm: &mut Vm, c: &Call, op: u32) -> Res<Vec<Value>> {
    match vm.host_data::<Math>(c.this) {
        Some(m) if m.op as u32 == op => Ok(m.parts.clone()),
        _ => illegal_this(vm),
    }
}
fn part(vm: &mut Vm, c: &Call) -> Res<Value> {
    let parts = math_of(vm, c, c.data >> 4)?;
    Ok(parts[(c.data & 15) as usize])
}
const VALUES: Attr = ro("values", |vm, c| {
    let parts = math_of(vm, c, c.data)?;
    if let Some(m) = vm.host_data::<Math>(c.this) {
        if !m.list.is_undefined() {
            return Ok(m.list);
        }
    }
    let list: Value = lists::make(vm, &NUMBERS, List::Numbers, parts).into();
    if let Some(m) = vm.host_data_mut::<Math>(c.this) {
        m.list = list;
    }
    Ok(list)
});

// ---- Making them ----

fn made(vm: &mut Vm, c: &Call, op: Op) -> Res<Value> {
    let several = matches!(op, Op::Sum | Op::Product | Op::Min | Op::Max);
    let n = match op {
        Op::Clamp => 3,
        _ if several => c.argc,
        _ => 1,
    };
    let mut parts = Vec::new();
    for i in 0..n {
        let v = c.arg(vm, i);
        parts.push(numberish(vm, v)?);
    }
    if parts.is_empty() {
        let m = "There has to be at least one number.";
        return Err(dom_error(vm, "SyntaxError", m));
    }
    let math = math(vm, op, parts)?;
    construct(vm, c, interface(op), math)
}
fn math(vm: &mut Vm, op: Op, parts: Vec<Value>) -> Res<Math> {
    let (mut kinds, mut depth, mut size) = (Vec::new(), 0, 1u32);
    for &v in &parts {
        kinds.extend(kind(vm, v));
        let (d, s) = vm
            .host_data::<Math>(v)
            .map_or((0, 1), |m| (m.depth, m.size));
        depth = depth.max(d + 1);
        size = size.saturating_add(s);
    }
    if depth > DEEPEST || size > LARGEST {
        return Err(vm.range_error("There is too much arithmetic in the value."));
    }
    let Some(kind) = op.kind(kinds) else {
        return Err(vm.type_error("The numbers measure different things."));
    };
    Ok(Math {
        op,
        parts,
        kind,
        depth,
        size,
        list: Value::UNDEFINED,
    })
}
fn math_object(vm: &mut Vm, op: Op, parts: Vec<Value>) -> Res<Value> {
    let m = math(vm, op, parts)?;
    Ok(new_object(vm, interface(op), m).into())
}
pub fn unit_object(vm: &mut Vm, n: f64, unit: &'static str) -> Value {
    new_object(vm, &UNIT, Unit { n, unit }).into()
}
/// The objects for a number that was read from a style.
pub fn object(vm: &mut Vm, n: &Num) -> Res<Value> {
    match n {
        Num::Unit(n, u) => Ok(unit_object(vm, *n, u)),
        Num::Math(op, parts) => {
            let mut all = Vec::with_capacity(parts.len());
            for p in parts {
                all.push(object(vm, p)?);
            }
            math_object(vm, *op, all)
        }
    }
}
/// What an object says, `None` for anything that is no `CSSNumericValue`.
pub fn num(vm: &mut Vm, v: Value) -> Option<Num> {
    if let Some(u) = vm.host_data::<Unit>(v) {
        return Some(Num::Unit(u.n, u.unit));
    }
    let m = vm.host_data::<Math>(v)?;
    let (op, parts) = (m.op, m.parts.clone());
    let parts: Option<Vec<Num>> = parts.into_iter().map(|p| num(vm, p)).collect();
    Some(Num::Math(op, parts?))
}
pub fn kind(vm: &Vm, v: Value) -> Option<Type> {
    if let Some(u) = vm.host_data::<Unit>(v) {
        return Some(Type::of_unit(u.unit));
    }
    vm.host_data::<Math>(v).map(|m| m.kind)
}
/// `CSSNumberish`: one of these objects as it is, and anything else as a plain
/// number.
pub fn numberish(vm: &mut Vm, v: Value) -> Res<Value> {
    if kind(vm, v).is_some() {
        return Ok(v);
    }
    let n = conv::double(vm, v)?;
    Ok(unit_object(vm, n, "number"))
}
fn this(vm: &mut Vm, c: &Call) -> Res<Num> {
    match num(vm, c.this) {
        Some(n) => Ok(n),
        None => illegal_this(vm),
    }
}

// ---- Arithmetic ----

/// The object a method was called on and its arguments. Where the object is
/// itself of the kind the method makes, its parts stand in its place.
fn operands(vm: &mut Vm, c: &Call, op: Op) -> Res<Vec<Value>> {
    if kind(vm, c.this).is_none() {
        return illegal_this(vm);
    }
    let own = vm.host_data::<Math>(c.this).filter(|m| m.op == op);
    let mut all = own.map_or_else(|| vec![c.this], |m| m.parts.clone());
    for i in 0..c.argc {
        let v = c.arg(vm, i);
        all.push(numberish(vm, v)?);
    }
    Ok(all)
}
fn unit_of(vm: &Vm, v: Value) -> Option<(f64, &'static str)> {
    vm.host_data::<Unit>(v).map(|u| (u.n, u.unit))
}
fn negated(vm: &mut Vm, v: Value) -> Res<Value> {
    if let Some((n, unit)) = unit_of(vm, v) {
        return Ok(unit_object(vm, -n, unit));
    }
    match vm.host_data::<Math>(v).filter(|m| m.op == Op::Negate) {
        Some(m) => Ok(m.parts[0]),
        None => math_object(vm, Op::Negate, vec![v]),
    }
}
fn inverted(vm: &mut Vm, v: Value) -> Res<Value> {
    if let Some((n, "number")) = unit_of(vm, v) {
        if n == 0.0 {
            return Err(vm.range_error("Nothing can be divided by zero."));
        }
        return Ok(unit_object(vm, 1.0 / n, "number"));
    }
    match vm.host_data::<Math>(v).filter(|m| m.op == Op::Invert) {
        Some(m) => Ok(m.parts[0]),
        None => math_object(vm, Op::Invert, vec![v]),
    }
}
/// The numbers in one, or arithmetic with them where they do not come to one.
fn put_together(vm: &mut Vm, op: Op, all: Vec<Value>) -> Res<Value> {
    let units: Option<Vec<_>> = all.iter().map(|&v| unit_of(vm, v)).collect();
    if let Some(units) = units {
        let mut numbers = units.iter().map(|u| u.0);
        let first = units[0].1;
        let same = units.iter().all(|u| u.1 == first);
        let known = match op {
            Op::Product => {
                let mut with = units.iter().map(|u| u.1).filter(|u| *u != "number");
                let unit = with.next().unwrap_or("number");
                let one = with.next().is_none();
                one.then(|| (numbers.product(), unit))
            }
            _ if !same => None,
            Op::Min => Some((numbers.fold(f64::INFINITY, f64::min), first)),
            Op::Max => Some((numbers.fold(f64::NEG_INFINITY, f64::max), first)),
            // Nothing added to a number leaves it as it was, sign and all.
            _ => numbers
                .next()
                .map(|n| (numbers.fold(n, |a, b| a + b), first)),
        };
        if let Some((n, unit)) = known {
            return Ok(unit_object(vm, n, unit));
        }
    }
    math_object(vm, op, all)
}

fn wanted_unit(vm: &mut Vm, c: &Call, i: usize) -> Res<&'static str> {
    let v = c.arg(vm, i);
    let name = conv::usv(vm, v)?.to_str();
    match unit(&name) {
        Some(u) => Ok(u),
        None => {
            let m = format!("There is no unit '{name}'.");
            Err(dom_error(vm, "SyntaxError", &m))
        }
    }
}
fn no_unit(vm: &mut Vm) -> kobo_js::Throw {
    vm.type_error("The number cannot be told in this unit.")
}
fn to(vm: &mut Vm, c: &Call) -> Res<Value> {
    let own = this(vm, c)?;
    need(vm, c, 1)?;
    let unit = wanted_unit(vm, c, 0)?;
    match own.to(unit) {
        Some(n) => Ok(unit_object(vm, n, unit)),
        None => Err(no_unit(vm)),
    }
}
fn to_sum(vm: &mut Vm, c: &Call) -> Res<Value> {
    let own = this(vm, c)?;
    let mut wanted = Vec::new();
    for i in 0..c.argc {
        wanted.push(wanted_unit(vm, c, i)?);
    }
    let Some(mut left) = own.units() else {
        return Err(no_unit(vm));
    };
    let mut out = Vec::new();
    if wanted.is_empty() {
        left.sort_by_key(|x| x.1);
        out = left;
    } else {
        for unit in wanted {
            let mut all = 0.0;
            left.retain(|&(n, u)| match Num::Unit(n, u).to(unit) {
                Some(n) => {
                    all += n;
                    false
                }
                None => true,
            });
            out.push((all, unit));
        }
        if !left.is_empty() {
            return Err(no_unit(vm));
        }
    }
    let parts = out.into_iter().map(|(n, u)| unit_object(vm, n, u));
    let parts = parts.collect();
    math_object(vm, Op::Sum, parts)
}

// ---- CSS.px() and the others ----

/// The functions of the `CSS` object that make a number with a unit, by the
/// names scripts have for them.
const FACTORIES: &[&str] = &[
    "number", "percent", "cap", "ch", "em", "ex", "ic", "lh", "rcap", "rch", "rem", "rex", "ric",
    "rlh", "vw", "vh", "vi", "vb", "vmin", "vmax", "svw", "svh", "svi", "svb", "svmin", "svmax",
    "lvw", "lvh", "lvi", "lvb", "lvmin", "lvmax", "dvw", "dvh", "dvi", "dvb", "dvmin", "dvmax",
    "cqw", "cqh", "cqi", "cqb", "cqmin", "cqmax", "cm", "mm", "Q", "in", "pt", "pc", "px", "deg",
    "grad", "rad", "turn", "s", "ms", "Hz", "kHz", "dpi", "dpcm", "dppx", "fr",
];
pub fn factories(vm: &mut Vm, css: Obj) {
    for (i, name) in FACTORIES.iter().enumerate() {
        let make = op(name, 1, |vm, c| {
            let v = c.arg(vm, 0);
            let n = conv::double(vm, v)?;
            let unit = unit(FACTORIES[c.data as usize]).unwrap_or("number");
            Ok(unit_object(vm, n, unit))
        });
        crate::idl::members(vm, css, &[], &[make.with(i as u32)]);
    }
}
