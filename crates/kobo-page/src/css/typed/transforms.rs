//! `CSSTransformValue` and the steps it is made of.

use super::amount::{arguments, Num, ANGLE, LENGTH};
use super::lists::{self, List};
use super::numbers::{kind, num, numberish, object as number, unit_object};
use super::{keyword_text, STYLE_VALUE};
use crate::conv;
use crate::css::matrix::{self, about, times, M, ONE};
use crate::css::value::{self, Cur};
use crate::idl::{
    construct, illegal_this, new_object, op, ro, rw, Attr, Interface, Method, INTERFACE,
};
use crate::matrix::{from_dict, object as matrix_object, plane, DOM_MATRIX_READ_ONLY};
use kobo_js::data::HostData;
use kobo_js::{Call, Marker, Res, Value, Vm};
use std::any::Any;

pub static TRANSFORM: Interface = Interface {
    name: "CSSTransformValue",
    parent: Some(&STYLE_VALUE),
    make: Some((1, |vm, c| {
        let v = c.arg(vm, 0);
        let mut all = Vec::new();
        conv::each(vm, v, |vm, v| {
            all.push(step(vm, v)?);
            Ok(())
        })?;
        if all.is_empty() {
            return Err(vm.type_error("There has to be at least one step."));
        }
        lists::construct(vm, c, &TRANSFORM, List::Steps, all)
    })),
    attrs: &[
        ro("length", |vm, c| lists::length(vm, c, List::Steps)),
        ro("is2D", |vm, c| {
            let Some(all) = lists::items(vm, c.this, List::Steps) else {
                return illegal_this(vm);
            };
            let flat = |v: &Value| vm.host_data::<Step>(*v).is_some_and(|s| s.flat);
            Ok(Value::bool(all.iter().all(flat)))
        }),
    ],
    methods: &[op("toMatrix", 0, |vm, c| {
        let Some(all) = lists::items(vm, c.this, List::Steps) else {
            return illegal_this(vm);
        };
        let mut m = ONE;
        for v in all {
            m = times(&m, &matrix_of(vm, v)?);
        }
        Ok(matrix_object(vm, m, Value::UNDEFINED))
    })],
    setup: Some(crate::lists::iterable),
    ..INTERFACE
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum What {
    Translate,
    Rotate,
    Scale,
    Skew,
    SkewX,
    SkewY,
    Perspective,
    Matrix,
}
struct Step {
    what: What,
    /// The numbers in the order [`What`]'s interface names them, or the one
    /// object of a matrix.
    parts: Vec<Value>,
    flat: bool,
}
impl HostData for Step {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        m.values(&self.parts);
    }
}

static STEP: Interface = Interface {
    name: "CSSTransformComponent",
    attrs: &[rw(
        "is2D",
        |vm, c| match vm.host_data::<Step>(c.this) {
            Some(s) => Ok(Value::bool(s.flat)),
            None => illegal_this(vm),
        },
        |vm, c| {
            let v = c.arg(vm, 0);
            let flat = vm.truthy(v);
            match vm.host_data_mut::<Step>(c.this) {
                // The others are always in the plane, or never.
                Some(s) => {
                    if matches!(
                        s.what,
                        What::Translate | What::Rotate | What::Scale | What::Matrix
                    ) {
                        s.flat = flat;
                    }
                }
                None => return illegal_this(vm),
            }
            Ok(Value::UNDEFINED)
        },
    )],
    methods: &[
        TO_STRING,
        op("toMatrix", 0, |vm, c| {
            if vm.host_data::<Step>(c.this).is_none() {
                return illegal_this(vm);
            }
            let m = matrix_of(vm, c.this)?;
            Ok(matrix_object(vm, m, Value::UNDEFINED))
        }),
    ],
    ..INTERFACE
};
const TO_STRING: Method = op("toString", 0, |vm, c| {
    let Some(s) = text(vm, c.this) else {
        return illegal_this(vm);
    };
    Ok(vm.new_str(&s))
});
/// An attribute that is one of the parts of a step.
const fn part(name: &'static str, of: What, i: u32) -> Attr {
    rw(name, get_part, set_part).with((of as u32) << 4 | i)
}
macro_rules! steps {
    ($($id:ident $name:literal $what:expr, $needs:literal, [$($part:literal)*];)*) => {
        $(static $id: Interface = Interface {
            name: $name,
            parent: Some(&STEP),
            make: Some(($needs, |vm, c| {
                if c.argc < $needs {
                    return Err(vm.type_error(concat!($name, " needs more arguments.")));
                }
                let step = given(vm, c, $what)?;
                construct(vm, c, &$id, step)
            })),
            attrs: {
                const NAMES: &[&str] = &[$($part),*];
                const PARTS: [Attr; NAMES.len()] = {
                    let mut out = [part("", $what, 0); NAMES.len()];
                    let mut i = 0;
                    while i < NAMES.len() {
                        out[i] = part(NAMES[i], $what, i as u32);
                        i += 1;
                    }
                    out
                };
                &PARTS
            },
            ..INTERFACE
        };)*
    };
}
steps! {
    TRANSLATE "CSSTranslate" What::Translate, 2, ["x" "y" "z"];
    ROTATE "CSSRotate" What::Rotate, 1, ["x" "y" "z" "angle"];
    SCALE "CSSScale" What::Scale, 2, ["x" "y" "z"];
    SKEW "CSSSkew" What::Skew, 2, ["ax" "ay"];
    SKEW_X "CSSSkewX" What::SkewX, 1, ["ax"];
    SKEW_Y "CSSSkewY" What::SkewY, 1, ["ay"];
    PERSPECTIVE "CSSPerspective" What::Perspective, 1, ["length"];
    MATRIX "CSSMatrixComponent" What::Matrix, 1, ["matrix"];
}
pub static ALL: [&Interface; 8] = [
    &TRANSLATE,
    &ROTATE,
    &SCALE,
    &SKEW,
    &SKEW_X,
    &SKEW_Y,
    &PERSPECTIVE,
    &MATRIX,
];
fn interface(what: What) -> &'static Interface {
    ALL[what as usize]
}

/// What goes into a `CSSTransformValue`.
pub fn step(vm: &mut Vm, v: Value) -> Res<Value> {
    if vm.host_data::<Step>(v).is_some() {
        return Ok(v);
    }
    Err(vm.type_error("The value is not of type 'CSSTransformComponent'."))
}

fn get_part(vm: &mut Vm, c: &Call) -> Res<Value> {
    match vm.host_data::<Step>(c.this) {
        Some(s) if s.what as u32 == c.data >> 4 => Ok(s.parts[(c.data & 15) as usize]),
        _ => illegal_this(vm),
    }
}
fn set_part(vm: &mut Vm, c: &Call) -> Res<Value> {
    let what = match vm.host_data::<Step>(c.this) {
        Some(s) if s.what as u32 == c.data >> 4 => s.what,
        _ => return illegal_this(vm),
    };
    let i = (c.data & 15) as usize;
    let v = c.arg(vm, 0);
    let v = fit(vm, what, i, v)?;
    if let Some(s) = vm.host_data_mut::<Step>(c.this) {
        s.parts[i] = v;
    }
    Ok(Value::UNDEFINED)
}
/// A value for one of the parts, if it measures what belongs there.
fn fit(vm: &mut Vm, what: What, i: usize, v: Value) -> Res<Value> {
    let plain = match what {
        What::Scale => true,
        What::Rotate => i < 3,
        _ => false,
    };
    if plain {
        let v = numberish(vm, v)?;
        if kind(vm, v).is_some_and(|k| k.is(None)) {
            return Ok(v);
        }
        return Err(vm.type_error("The value has to be a plain number."));
    }
    if what == What::Matrix {
        if conv::is_a(vm, v, DOM_MATRIX_READ_ONLY.name) {
            return Ok(v);
        }
        return Err(vm.type_error("The value is not of type 'DOMMatrixReadOnly'."));
    }
    let Some(k) = kind(vm, v) else {
        if what == What::Perspective && !v.is_nullish() {
            let word = keyword_text(vm, v)?;
            if word.eq_ignore_ascii_case("none") {
                return Ok(super::keyword(vm, "none"));
            }
        }
        return Err(vm.type_error("The value is not of type 'CSSNumericValue'."));
    };
    let fits = match what {
        What::Translate if i < 2 => k.is_or_share(LENGTH),
        What::Translate | What::Perspective => k.is(Some(LENGTH)),
        _ => k.is(Some(ANGLE)),
    };
    if fits {
        return Ok(v);
    }
    Err(vm.type_error("The value does not measure what is needed here."))
}
/// A step from the arguments of its constructor.
fn given(vm: &mut Vm, c: &Call, what: What) -> Res<Step> {
    let args: Vec<Value> = (0..c.argc.min(4)).map(|i| c.arg(vm, i)).collect();
    let mut flat = what != What::Perspective;
    let mut parts = Vec::new();
    match (what, &args[..]) {
        (What::Rotate, [angle]) => {
            for n in [0.0, 0.0, 1.0] {
                parts.push(unit_object(vm, n, "number"));
            }
            parts.push(fit(vm, what, 3, *angle)?);
        }
        (What::Rotate, [_, _, _, _]) | (What::Matrix, _) => {
            let n = if what == What::Matrix { 1 } else { 4 };
            for (i, v) in args.iter().take(n).enumerate() {
                parts.push(fit(vm, what, i, *v)?);
            }
            flat = false;
        }
        (What::Rotate, _) => {
            return Err(vm.type_error("A turn needs an angle, or an axis and an angle."));
        }
        (What::Translate | What::Scale, [x, y, rest @ ..]) => {
            for (i, v) in [x, y].into_iter().enumerate() {
                parts.push(fit(vm, what, i, *v)?);
            }
            match rest.first().filter(|z| !z.is_undefined()) {
                Some(z) => {
                    parts.push(fit(vm, what, 2, *z)?);
                    flat = false;
                }
                None => parts.push(still(vm, what)),
            }
        }
        _ => {
            let n = if what == What::Skew { 2 } else { 1 };
            for (i, v) in args.iter().take(n).enumerate() {
                parts.push(fit(vm, what, i, *v)?);
            }
        }
    }
    if what == What::Matrix {
        let (m, plain) = from_dict(vm, args[0])?;
        let options = c.arg(vm, 1);
        flat = conv::member_bool(vm, options, "is2D", plain)?;
        parts = vec![matrix_object(vm, m, Value::UNDEFINED)];
    }
    Ok(Step { what, parts, flat })
}
/// The third number of what stays in the plane.
fn still(vm: &mut Vm, what: What) -> Value {
    match what {
        What::Translate => unit_object(vm, 0.0, "px"),
        _ => unit_object(vm, 1.0, "number"),
    }
}

/// The step as style sheets write it.
pub fn text(vm: &mut Vm, v: Value) -> Option<String> {
    let s = vm.host_data::<Step>(v)?;
    let (what, flat, parts) = (s.what, s.flat, s.parts.clone());
    if what == What::Matrix {
        let (m, _) = from_dict(vm, parts[0]).ok()?;
        return Some(matrix::write(&m, flat));
    }
    let numbers: Vec<Option<Num>> = parts.iter().map(|&p| num(vm, p)).collect();
    let part = |i: usize| match numbers.get(i) {
        Some(Some(n)) => n.write(),
        _ => "none".into(),
    };
    let list = |of: std::ops::Range<usize>| {
        let all: Vec<String> = of.map(part).collect();
        all.join(", ")
    };
    Some(match what {
        What::Translate if flat => format!("translate({})", list(0..2)),
        What::Translate => format!("translate3d({})", list(0..3)),
        What::Rotate if flat => format!("rotate({})", list(3..4)),
        What::Rotate => format!("rotate3d({})", list(0..4)),
        What::Scale if flat && numbers[0] == numbers[1] => format!("scale({})", list(0..1)),
        What::Scale if flat => format!("scale({})", list(0..2)),
        What::Scale => format!("scale3d({})", list(0..3)),
        What::Skew => match numbers[1] {
            Some(Num::Unit(0.0, _)) => format!("skew({})", list(0..1)),
            _ => format!("skew({})", list(0..2)),
        },
        What::SkewX => format!("skewX({})", list(0..1)),
        What::SkewY => format!("skewY({})", list(0..1)),
        _ => match numbers[0] {
            // Only a sum may come to less than nothing here.
            Some(Num::Unit(n, _)) if n < 0.0 => format!("perspective(calc({}))", list(0..1)),
            _ => format!("perspective({})", list(0..1)),
        },
    })
}

fn matrix_of(vm: &mut Vm, v: Value) -> Res<M> {
    let Some(s) = vm.host_data::<Step>(v) else {
        return illegal_this(vm);
    };
    let (what, flat, parts) = (s.what, s.flat, s.parts.clone());
    if what == What::Matrix {
        let (m, _) = from_dict(vm, parts[0])?;
        return Ok(match flat {
            true => plane([m[0], m[1], m[4], m[5], m[12], m[13]]),
            false => m,
        });
    }
    let mut n = [0.0; 4];
    for (i, &p) in parts.iter().enumerate().take(4) {
        let unit = match what {
            What::Translate | What::Perspective => "px",
            What::Scale => "number",
            What::Rotate if i < 3 => "number",
            _ => "deg",
        };
        n[i] = match num(vm, p) {
            // No distance at all.
            None => return Ok(ONE),
            Some(x) => match x.to(unit) {
                Some(x) => x,
                None => return Err(vm.type_error("The value hangs on a font or a box.")),
            },
        };
    }
    let tan = |angle: f64| angle.to_radians().tan();
    let mut m = ONE;
    match what {
        What::Translate => (m[12], m[13], m[14]) = (n[0], n[1], if flat { 0.0 } else { n[2] }),
        What::Scale => (m[0], m[5], m[10]) = (n[0], n[1], if flat { 1.0 } else { n[2] }),
        What::Rotate if flat => m = about(0.0, 0.0, 1.0, n[3]),
        What::Rotate => m = about(n[0], n[1], n[2], n[3]),
        What::Skew => (m[4], m[1]) = (tan(n[0]), tan(n[1])),
        What::SkewX => m[4] = tan(n[0]),
        What::SkewY => m[1] = tan(n[0]),
        _ => m[11] = -1.0 / n[0].max(1.0),
    }
    Ok(m)
}

// ---- From a style ----

#[derive(Clone, PartialEq, Debug)]
enum Arg {
    Num(Num),
    None,
    Matrix(M),
}
/// A step of a transformation before any script has it.
#[derive(Clone, PartialEq, Debug)]
pub struct Read {
    what: What,
    parts: Vec<Arg>,
    flat: bool,
}
/// Takes a list of functions apart. `None` when there is something in it that
/// no object stands for.
pub fn read(text: &str) -> Option<Vec<Read>> {
    let toks = value::tokens(text);
    let mut cur = Cur::new(&toks);
    let mut out = Vec::new();
    while !cur.done() {
        let name = cur.function()?;
        let inner = cur.enter()?.toks;
        let (from, to) = (inner.first()?.from, inner.last()?.to);
        out.push(read_one(&name, &text[from..to])?);
    }
    (!out.is_empty()).then_some(out)
}
fn read_one(name: &str, inside: &str) -> Option<Read> {
    let n = |n: f64, u: &'static str| Num::Unit(n, u);
    let (px, one) = (n(0.0, "px"), n(1.0, "number"));
    if name == "perspective" && inside.eq_ignore_ascii_case("none") {
        return Some(Read {
            what: What::Perspective,
            parts: vec![Arg::None],
            flat: false,
        });
    }
    let mut args = arguments(inside)?;
    if name.starts_with("matrix") {
        let all: Option<Vec<f64>> = args.iter().map(|a| a.to("number")).collect();
        let all = all?;
        let m = match name {
            "matrix" => plane(all.try_into().ok()?),
            _ => all.try_into().ok()?,
        };
        return Some(Read {
            what: What::Matrix,
            parts: vec![Arg::Matrix(m)],
            flat: name == "matrix",
        });
    }
    let unit = match name {
        _ if name.starts_with("scale") => "number",
        _ if name.starts_with("rotate") || name.starts_with("skew") => "deg",
        _ => "px",
    };
    for a in &mut args {
        match a {
            // The object for a scale has no shares.
            Num::Unit(x, "percent") if unit == "number" => *a = n(*x / 100.0, "number"),
            Num::Unit(0.0, "number") if name != "rotate3d" => *a = n(0.0, unit),
            _ => {}
        }
    }
    let at = |i: usize, missing: &Num| args.get(i).unwrap_or(missing).clone();
    let first = at(0, &px);
    let (what, parts, flat) = match name {
        "translate" => (What::Translate, vec![first, at(1, &px), px], true),
        "translatex" => (What::Translate, vec![first, px.clone(), px], true),
        "translatey" => (What::Translate, vec![px.clone(), first, px], true),
        "translatez" => (What::Translate, vec![px.clone(), px, first], false),
        "translate3d" => (What::Translate, vec![first, at(1, &px), at(2, &px)], false),
        "scale" => (What::Scale, vec![first.clone(), at(1, &first), one], true),
        "scalex" => (What::Scale, vec![first, one.clone(), one], true),
        "scaley" => (What::Scale, vec![one.clone(), first, one], true),
        "scalez" => (What::Scale, vec![one.clone(), one, first], false),
        "scale3d" => (What::Scale, vec![first, at(1, &one), at(2, &one)], false),
        "rotate" | "rotatex" | "rotatey" | "rotatez" => {
            let axis = |of: &str| n(f64::from(u8::from(name.ends_with(of))), "number");
            let mut axis = vec![axis("x"), axis("y"), axis("z")];
            if name == "rotate" {
                axis[2] = one;
            }
            axis.push(first);
            (What::Rotate, axis, name == "rotate")
        }
        "rotate3d" if args.len() == 4 => (What::Rotate, args, false),
        "skew" => (What::Skew, vec![first, at(1, &n(0.0, "deg"))], true),
        "skewx" => (What::SkewX, vec![first], true),
        "skewy" => (What::SkewY, vec![first], true),
        "perspective" => (What::Perspective, vec![first], false),
        _ => return None,
    };
    let parts = parts.into_iter().map(Arg::Num).collect();
    Some(Read { what, parts, flat })
}
/// The objects for the steps.
pub fn object(vm: &mut Vm, steps: Vec<Read>) -> Res<Value> {
    let mut all = Vec::new();
    for s in steps {
        let mut parts = Vec::new();
        for p in s.parts {
            parts.push(match p {
                Arg::Num(n) => number(vm, &n)?,
                Arg::None => super::keyword(vm, "none"),
                Arg::Matrix(m) => matrix_object(vm, m, Value::UNDEFINED),
            });
        }
        let (what, flat) = (s.what, s.flat);
        let step = Step { what, parts, flat };
        all.push(new_object(vm, interface(what), step).into());
    }
    Ok(lists::make(vm, &TRANSFORM, List::Steps, all).into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_transform_needs_all_its_required_parts() {
        use crate::live::{LivePage, Options};
        use crate::net::Offline;
        let mut p = LivePage::new(
            "https://a.test/",
            Options::default(),
            Box::new(Offline::new()),
        );
        p.read("<!DOCTYPE html><body>");
        p.end();
        let code = r#"[
            () => new CSSMatrixComponent(), () => new CSSRotate(),
            () => new CSSTranslate(CSS.px(1)), () => new CSSScale(2),
            () => new CSSSkew(CSS.deg(1)), () => new CSSSkewX(),
            () => new CSSSkewY(), () => new CSSPerspective()
        ].every(make => {
            try { make(); return false } catch (e) { return e instanceof TypeError }
        }) && new CSSMatrixComponent(new DOMMatrix()).is2D
           && new CSSScale(1, 2).is2D"#;
        assert_eq!(p.eval(code).as_deref(), Ok("true"));
    }

    #[test]
    fn functions_for_one_axis_are_steps_with_the_others_at_rest() {
        let one = |s: &str| read(s).and_then(|mut all| all.pop());
        assert_eq!(one("translateX(1px)"), one("translate(1px)"));
        assert_eq!(one("rotateX(9deg)"), one("rotate3d(1, 0, 0, 9deg)"));
        assert_eq!(one("scale(2)"), one("scale(2, 2)"));
        assert_ne!(one("rotate(9deg)"), one("rotateZ(9deg)"));
        assert_eq!(read("none"), None);
        assert_eq!(read("matrix(1, 2)"), None);
        assert_eq!(read("translate(1px) spin(2deg)"), None);
    }
}
