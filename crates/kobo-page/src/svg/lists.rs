//! The values of a drawing's attributes as objects, and lists of them.
//!
//! The attribute's text is what counts. An object reads it anew whenever it is
//! asked, and writes it when it is changed.

use super::{shape, write, written, What};
use crate::conv;
use crate::css::matrix::{M, ONE};
use crate::css::value::number;
use crate::error::dom_error;
use crate::idl::{illegal_this, need, new_object, op, ro, rw, Interface, INTERFACE};
use crate::matrix;
use crate::page::{page, Part};
use kobo_dom::NodeId;
use kobo_js::atom::Atom;
use kobo_js::data::{HostData, Kind};
use kobo_js::shape::attr;
use kobo_js::{Call, HostClass, Marker, Obj, Prop, Res, Value, Vm};
use std::any::Any;
use std::cmp::Ordering;
use std::collections::HashMap;

/// The first eleven have numbers that scripts know.
const LENGTHS: [&str; 34] = [
    "?", "", "%", "em", "ex", "px", "cm", "mm", "in", "pt", "pc", "q", "rem", "ch", "cap", "ic",
    "lh", "rlh", "rex", "rch", "rcap", "ric", "vw", "vh", "vi", "vb", "vmin", "vmax", "svw", "svh",
    "lvw", "lvh", "dvw", "dvh",
];
const NUMBERED: usize = 11;
const ANGLES: [&str; 6] = ["?", "", "deg", "rad", "grad", "turn"];
/// As with lengths, scripts have no number for the last one.
const TURNS: usize = 5;
const KINDS: [&str; 7] = [
    "?",
    "matrix",
    "translate",
    "scale",
    "rotate",
    "skewX",
    "skewY",
];
const ALIGNS: [&str; 11] = [
    "?", "none", "xMinYMin", "xMidYMin", "xMaxYMin", "xMinYMid", "xMidYMid", "xMaxYMid",
    "xMinYMax", "xMidYMax", "xMaxYMax",
];

/// Where a value is written down.
#[derive(Clone, Copy)]
enum Home {
    Nowhere,
    Attr(Value, NodeId, &'static str),
    List(Value),
}
#[derive(Clone, Copy)]
enum Held {
    /// How much, and the place of the unit in its table.
    Length(f64, usize, Whose),
    Angle(f64, usize),
    Number(f64),
    Transform {
        kind: usize,
        angle: f64,
        m: M,
        /// The object scripts have been given for the matrix.
        object: Value,
    },
    Aspect(usize, bool),
}
/// Whose size a length in percent is part of.
type Whose = Option<(NodeId, &'static str)>;
struct Item {
    home: Home,
    held: Held,
    /// It says what an attribute is while it moves, and scripts leave it alone.
    still: bool,
}
impl HostData for Item {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        if let Held::Transform { object, .. } = self.held {
            m.value(object);
        }
        if let Home::Attr(v, ..) | Home::List(v) = self.home {
            m.value(v);
        }
    }
}

fn read_unit(s: &str, units: &[&str]) -> Option<(f64, usize)> {
    // One number stands alone here, and its unit right behind it.
    let (n, unit) = shape::number(s).filter(|_| !s.trim_start().starts_with(','))?;
    let unit = unit.trim_end();
    let at = units.iter().position(|u| u.eq_ignore_ascii_case(unit))?;
    Some((n, at))
}
fn read_aspect(s: &str) -> (usize, bool) {
    let mut words = s.split_ascii_whitespace().filter(|w| *w != "defer");
    let first = words.next();
    let at = first.and_then(|w| ALIGNS.iter().position(|a| *a == w));
    (at.unwrap_or(6), words.next() == Some("slice"))
}
impl Held {
    fn write(&self) -> String {
        match self {
            Held::Length(n, unit, _) => format!("{}{}", number(*n), LENGTHS[*unit]),
            Held::Angle(n, unit) => format!("{}{}", number(*n), ANGLES[*unit]),
            Held::Number(n) => number(*n),
            Held::Transform { kind, angle, m, .. } => {
                let given = match kind {
                    2 => vec![m[12], m[13]],
                    3 => vec![m[0], m[5]],
                    4 => {
                        // The point it is about is the one that stays.
                        let (s, c) = (m[1], 1.0 - m[0]);
                        let by = 2.0 * c;
                        if by.abs() < 1e-12 || (m[12] == 0.0 && m[13] == 0.0) {
                            vec![*angle]
                        } else {
                            let x = (m[12] * c - m[13] * s) / by;
                            let y = (m[13] * c + m[12] * s) / by;
                            vec![*angle, x, y]
                        }
                    }
                    5 | 6 => vec![*angle],
                    _ => vec![m[0], m[1], m[4], m[5], m[12], m[13]],
                };
                let given: Vec<String> = given.into_iter().map(number).collect();
                format!("{}({})", KINDS[*kind], given.join(" "))
            }
            Held::Aspect(align, slice) => {
                let how = if *slice { "slice" } else { "meet" };
                format!("{} {how}", ALIGNS[*align])
            }
        }
    }
}

/// The value of an item as it stands in its attribute now.
fn held(vm: &mut Vm, v: Value) -> Option<Held> {
    let item = vm.host_data::<Item>(v)?;
    if let Home::List(list) = item.home {
        before_read(vm, list);
    }
    let item = vm.host_data::<Item>(v)?;
    let (home, old, still) = (item.home, item.held, item.still);
    let Home::Attr(_, n, name) = home else {
        return Some(old);
    };
    let text = if still {
        shape::shown(vm, n, name)
    } else {
        written(&page(vm).dom, n, name)
    };
    let new = match (old, text) {
        (_, None) => return Some(old),
        (Held::Length(.., of), Some(t)) => match read_unit(&t, &LENGTHS) {
            // No size is below nothing.
            Some((n, unit)) if n >= 0.0 || !shape::is_size(name) => Held::Length(n, unit, of),
            // What it is without a word on it is what it was made with.
            _ => old,
        },
        (Held::Angle(..), Some(t)) => {
            let (n, unit) = read_unit(&t, &ANGLES).unwrap_or((0.0, 1));
            Held::Angle(n, unit)
        }
        (Held::Aspect(..), Some(t)) => {
            let (align, slice) = read_aspect(&t);
            Held::Aspect(align, slice)
        }
        (old, _) => old,
    };
    Some(new)
}
pub fn read_only<T>(vm: &mut Vm) -> Res<T> {
    Err(dom_error(
        vm,
        "NoModificationAllowedError",
        "This tells how things are shown and cannot be changed.",
    ))
}
fn put(vm: &mut Vm, v: Value, new: Held) -> Res<Value> {
    let Some(item) = vm.host_data::<Item>(v) else {
        return Ok(Value::UNDEFINED);
    };
    let (home, still) = (item.home, item.still);
    if still {
        return read_only(vm);
    }
    // What is written is the truth for one that belongs to an attribute.
    if !matches!(home, Home::Attr(..)) {
        hold(vm, v, new);
    }
    match home {
        Home::Nowhere => {}
        Home::Attr(_, n, name) => write(vm, n, name, &new.write())?,
        Home::List(list) => changed(vm, list)?,
    }
    Ok(Value::UNDEFINED)
}

/// Gives an item another value. Its matrix stays the same object.
fn hold(vm: &mut Vm, v: Value, mut new: Held) {
    let Some(item) = vm.host_data_mut::<Item>(v) else {
        return;
    };
    let mut matrix = None;
    if let (Held::Transform { object: old, .. }, Held::Transform { object, m, .. }) =
        (item.held, &mut new)
    {
        *object = old;
        matrix = Some((old, *m));
    }
    item.held = new;
    if let Some((object, m)) = matrix.filter(|m| !m.0.is_undefined()) {
        matrix::renew(vm, object, m);
    }
}
fn new_item(vm: &mut Vm, home: Home, held: Held, still: bool) -> Value {
    let i = match held {
        Held::Length(..) => &LENGTH,
        Held::Angle(..) => &ANGLE,
        Held::Number(_) => &NUMBER,
        Held::Transform { .. } => &TRANSFORM,
        Held::Aspect(..) => &ASPECT,
    };
    new_object(vm, i, Item { home, held, still }).into()
}
pub fn new_number(vm: &mut Vm, n: f64) -> Value {
    new_item(vm, Home::Nowhere, Held::Number(n), false)
}
pub fn new_length(vm: &mut Vm, text: &str) -> Value {
    let (n, unit) = read_unit(text, &LENGTHS).unwrap_or((0.0, 1));
    new_item(vm, Home::Nowhere, Held::Length(n, unit, None), false)
}
pub fn new_angle(vm: &mut Vm) -> Value {
    new_item(vm, Home::Nowhere, Held::Angle(0.0, 1), false)
}
fn of_matrix(m: M) -> Held {
    let object = Value::UNDEFINED;
    Held::Transform {
        kind: 1,
        angle: 0.0,
        m,
        object,
    }
}
/// An angle of a script as an attribute says it.
pub fn angle(vm: &mut Vm, v: Value) -> Res<String> {
    match vm.host_data::<Item>(v).map(|i| i.held.write()) {
        Some(t) => Ok(t),
        None => Err(vm.type_error("This is no angle.")),
    }
}
pub fn new_transform(vm: &mut Vm, m: M) -> Value {
    new_item(vm, Home::Nowhere, of_matrix(m), false)
}
/// The base value of an attribute that is an object, or with `still` the value
/// it is shown with.
pub fn object(
    vm: &mut Vm,
    owner: Value,
    n: NodeId,
    name: &'static str,
    what: What,
    still: bool,
) -> Value {
    let home = Home::Attr(owner, n, name);
    let list = |of: Of| List::of_attr(owner, n, name, of, still);
    match what {
        What::Length(missing) => {
            let (x, unit) = read_unit(missing, &LENGTHS).unwrap_or((0.0, 1));
            new_item(vm, home, Held::Length(x, unit, Some((n, name))), still)
        }
        What::Angle => new_item(vm, home, Held::Angle(0.0, 1), still),
        What::Aspect => new_item(vm, home, Held::Aspect(6, false), still),
        What::Transforms => new_list(vm, list(Of::Transforms)),
        What::Lengths => new_list(vm, list(Of::Lengths)),
        _ => new_list(vm, list(Of::Numbers)),
    }
}
pub fn points(vm: &mut Vm, owner: Value, n: NodeId, still: bool) -> Value {
    new_list(vm, List::of_attr(owner, n, "points", Of::Points, still))
}
pub fn strings(vm: &mut Vm, owner: Value, n: NodeId, name: &'static str) -> Value {
    new_list(vm, List::of_attr(owner, n, name, Of::Strings, false))
}
/// Whoever holds an item of a list, or its matrix, is about to read it. The
/// attribute may be another by now.
pub fn before_read(vm: &mut Vm, of: Value) {
    let home = vm.host_data::<Item>(of).map(|i| i.home);
    let list = match home {
        Some(Home::List(list)) => list,
        Some(_) => return,
        None => of,
    };
    if let Some(id) = number_of(vm, list) {
        fresh(vm, id);
    }
}
/// The same before it is changed.
pub fn may_change(vm: &mut Vm, of: Value) -> Res<()> {
    let still = match vm.host_data::<Item>(of) {
        Some(i) => i.still,
        // The place of a drawing within another belongs to nobody.
        None if of.is_null() => true,
        None => number_of(vm, of).is_some_and(|id| page(vm).part::<Lists>().all[&id].still),
    };
    if still {
        return read_only(vm);
    }
    Ok(())
}

// ---- Single values ----

fn this(vm: &mut Vm, c: &Call) -> Res<Held> {
    match held(vm, c.this) {
        Some(h) => Ok(h),
        None => illegal_this(vm),
    }
}
macro_rules! want {
    ($vm:ident, $c:ident, $p:pat => $e:expr) => {
        match this($vm, $c)? {
            $p => $e,
            _ => return illegal_this($vm),
        }
    };
}
/// How many dots one of a length's unit is.
fn dots(vm: &mut Vm, unit: usize, of: Whose) -> f64 {
    let whole = match of {
        Some((n, name)) if unit == 2 => {
            crate::layout::refresh_for_script(vm);
            shape::whole_of(vm, n, name)
        }
        _ => 100.0,
    };
    if unit > 2 && of.is_some() {
        // The font may be another one since the last look.
        crate::css::matching::fresh(vm);
    }
    let each = shape::dots(vm, of.map(|o| o.0), LENGTHS[unit], whole);
    // Nobody knows the font of one that is nowhere.
    each.unwrap_or(match LENGTHS[unit] {
        "em" | "rem" => 16.0,
        "ex" | "ch" => 8.0,
        _ => 1.0,
    })
}
fn unit(vm: &mut Vm, v: Value, units: &[&str]) -> Res<usize> {
    let unit = conv::unsigned_short(vm, v)? as usize;
    if unit == 0 || unit >= units.len() {
        return Err(dom_error(vm, "NotSupportedError", "There is no such unit."));
    }
    Ok(unit)
}

static NUMBER: Interface = Interface {
    name: "SVGNumber",
    attrs: &[rw(
        "value",
        |vm, c| want!(vm, c, Held::Number(n) => Ok(Value::num(n))),
        |vm, c| {
            want!(vm, c, Held::Number(_) => ());
            let v = c.arg(vm, 0);
            // They are kept with less room than a script's own numbers.
            let n = conv::float(vm, v)?;
            put(vm, c.this, Held::Number(n))
        },
    )],
    ..INTERFACE
};
static LENGTH: Interface = Interface {
    name: "SVGLength",
    consts: &[
        ("SVG_LENGTHTYPE_UNKNOWN", 0),
        ("SVG_LENGTHTYPE_NUMBER", 1),
        ("SVG_LENGTHTYPE_PERCENTAGE", 2),
        ("SVG_LENGTHTYPE_EMS", 3),
        ("SVG_LENGTHTYPE_EXS", 4),
        ("SVG_LENGTHTYPE_PX", 5),
        ("SVG_LENGTHTYPE_CM", 6),
        ("SVG_LENGTHTYPE_MM", 7),
        ("SVG_LENGTHTYPE_IN", 8),
        ("SVG_LENGTHTYPE_PT", 9),
        ("SVG_LENGTHTYPE_PC", 10),
    ],
    attrs: &[
        ro("unitType", |vm, c| {
            want!(vm, c, Held::Length(_, unit, _) => {
                let unit = if unit < NUMBERED { unit as u32 } else { 0 };
                Ok(Value::from_u32(unit))
            })
        }),
        rw(
            "value",
            |vm, c| {
                want!(vm, c, Held::Length(n, unit, of) => {
                    let each = dots(vm, unit, of);
                    Ok(Value::num(n * each))
                })
            },
            |vm, c| {
                let v = c.arg(vm, 0);
                want!(vm, c, Held::Length(_, unit, of) => {
                    let n = conv::double(vm, v)?;
                    let each = dots(vm, unit, of);
                    put(vm, c.this, Held::Length(n / each, unit, of))
                })
            },
        ),
        rw(
            "valueInSpecifiedUnits",
            |vm, c| want!(vm, c, Held::Length(n, ..) => Ok(Value::num(n))),
            |vm, c| {
                let v = c.arg(vm, 0);
                want!(vm, c, Held::Length(_, unit, of) => {
                    let n = conv::double(vm, v)?;
                    put(vm, c.this, Held::Length(n, unit, of))
                })
            },
        ),
        rw("valueAsString", as_text, |vm, c| {
            let v = c.arg(vm, 0);
            want!(vm, c, Held::Length(_, _, of) => {
                let text = vm.to_text(v)?;
                match read_unit(&text, &LENGTHS) {
                    Some((n, unit)) => put(vm, c.this, Held::Length(n, unit, of)),
                    None => Err(dom_error(vm, "SyntaxError", "This is not a length.")),
                }
            })
        }),
    ],
    methods: &[
        op("newValueSpecifiedUnits", 2, |vm, c| {
            need(vm, c, 2)?;
            let (u, v) = (c.arg(vm, 0), c.arg(vm, 1));
            want!(vm, c, Held::Length(_, _, of) => {
                let n = conv::float(vm, v)?;
                let unit = unit(vm, u, &LENGTHS[..NUMBERED])?;
                put(vm, c.this, Held::Length(n, unit, of))
            })
        }),
        op("convertToSpecifiedUnits", 1, |vm, c| {
            need(vm, c, 1)?;
            let u = c.arg(vm, 0);
            want!(vm, c, Held::Length(n, old, of) => {
                let unit = unit(vm, u, &LENGTHS[..NUMBERED])?;
                let (from, to) = (dots(vm, old, of), dots(vm, unit, of));
                put(vm, c.this, Held::Length(n * from / to, unit, of))
            })
        }),
    ],
    ..INTERFACE
};
fn as_text(vm: &mut Vm, c: &Call) -> Res<Value> {
    let text = this(vm, c)?.write();
    Ok(vm.new_str(&text))
}
const DEGREES: [f64; 6] = [1.0, 1.0, 1.0, 180.0 / std::f64::consts::PI, 0.9, 360.0];
/// An angle in another unit, or the largest there is where it would be more.
fn turned(n: f64, from: usize, to: usize) -> f64 {
    let most = f64::from(f32::MAX);
    (n * DEGREES[from] / DEGREES[to]).clamp(-most, most)
}
static ANGLE: Interface = Interface {
    name: "SVGAngle",
    consts: &[
        ("SVG_ANGLETYPE_UNKNOWN", 0),
        ("SVG_ANGLETYPE_UNSPECIFIED", 1),
        ("SVG_ANGLETYPE_DEG", 2),
        ("SVG_ANGLETYPE_RAD", 3),
        ("SVG_ANGLETYPE_GRAD", 4),
    ],
    attrs: &[
        ro("unitType", |vm, c| {
            want!(vm, c, Held::Angle(_, unit) => {
                let unit = if unit < TURNS { unit as u32 } else { 0 };
                Ok(Value::from_u32(unit))
            })
        }),
        rw(
            "value",
            |vm, c| want!(vm, c, Held::Angle(n, unit) => Ok(Value::num(turned(n, unit, 1)))),
            |vm, c| {
                let v = c.arg(vm, 0);
                want!(vm, c, Held::Angle(_, unit) => {
                    let n = conv::double(vm, v)?;
                    put(vm, c.this, Held::Angle(turned(n, 1, unit), unit))
                })
            },
        ),
        rw(
            "valueInSpecifiedUnits",
            |vm, c| want!(vm, c, Held::Angle(n, _) => Ok(Value::num(n))),
            |vm, c| {
                let v = c.arg(vm, 0);
                want!(vm, c, Held::Angle(_, unit) => {
                    let n = conv::double(vm, v)?;
                    put(vm, c.this, Held::Angle(n, unit))
                })
            },
        ),
        rw("valueAsString", as_text, |vm, c| {
            let v = c.arg(vm, 0);
            want!(vm, c, Held::Angle(..) => {
                let text = vm.to_text(v)?;
                match read_unit(&text, &ANGLES) {
                    Some((n, unit)) => put(vm, c.this, Held::Angle(n, unit)),
                    None => Err(dom_error(vm, "SyntaxError", "This is not an angle.")),
                }
            })
        }),
    ],
    methods: &[
        op("newValueSpecifiedUnits", 2, |vm, c| {
            need(vm, c, 2)?;
            let (u, v) = (c.arg(vm, 0), c.arg(vm, 1));
            want!(vm, c, Held::Angle(..) => {
                let n = conv::float(vm, v)?;
                let unit = unit(vm, u, &ANGLES[..TURNS])?;
                put(vm, c.this, Held::Angle(n, unit))
            })
        }),
        op("convertToSpecifiedUnits", 1, |vm, c| {
            need(vm, c, 1)?;
            let u = c.arg(vm, 0);
            want!(vm, c, Held::Angle(n, old) => {
                let unit = unit(vm, u, &ANGLES[..TURNS])?;
                put(vm, c.this, Held::Angle(turned(n, old, unit), unit))
            })
        }),
    ],
    ..INTERFACE
};
static ASPECT: Interface = Interface {
    name: "SVGPreserveAspectRatio",
    consts: &[
        ("SVG_PRESERVEASPECTRATIO_UNKNOWN", 0),
        ("SVG_PRESERVEASPECTRATIO_NONE", 1),
        ("SVG_PRESERVEASPECTRATIO_XMINYMIN", 2),
        ("SVG_PRESERVEASPECTRATIO_XMIDYMIN", 3),
        ("SVG_PRESERVEASPECTRATIO_XMAXYMIN", 4),
        ("SVG_PRESERVEASPECTRATIO_XMINYMID", 5),
        ("SVG_PRESERVEASPECTRATIO_XMIDYMID", 6),
        ("SVG_PRESERVEASPECTRATIO_XMAXYMID", 7),
        ("SVG_PRESERVEASPECTRATIO_XMINYMAX", 8),
        ("SVG_PRESERVEASPECTRATIO_XMIDYMAX", 9),
        ("SVG_PRESERVEASPECTRATIO_XMAXYMAX", 10),
        ("SVG_MEETORSLICE_UNKNOWN", 0),
        ("SVG_MEETORSLICE_MEET", 1),
        ("SVG_MEETORSLICE_SLICE", 2),
    ],
    attrs: &[
        rw(
            "align",
            |vm, c| want!(vm, c, Held::Aspect(align, _) => Ok(Value::from_u32(align as u32))),
            |vm, c| {
                let v = c.arg(vm, 0);
                want!(vm, c, Held::Aspect(_, slice) => {
                    let align = unit(vm, v, &ALIGNS)?;
                    put(vm, c.this, Held::Aspect(align, slice))
                })
            },
        ),
        rw(
            "meetOrSlice",
            |vm, c| want!(vm, c, Held::Aspect(_, slice) => Ok(Value::int(1 + i32::from(slice)))),
            |vm, c| {
                let v = c.arg(vm, 0);
                want!(vm, c, Held::Aspect(align, _) => {
                    let how = unit(vm, v, &["?", "meet", "slice"])?;
                    put(vm, c.this, Held::Aspect(align, how == 2))
                })
            },
        ),
    ],
    ..INTERFACE
};

static TRANSFORM: Interface = Interface {
    name: "SVGTransform",
    consts: &[
        ("SVG_TRANSFORM_UNKNOWN", 0),
        ("SVG_TRANSFORM_MATRIX", 1),
        ("SVG_TRANSFORM_TRANSLATE", 2),
        ("SVG_TRANSFORM_SCALE", 3),
        ("SVG_TRANSFORM_ROTATE", 4),
        ("SVG_TRANSFORM_SKEWX", 5),
        ("SVG_TRANSFORM_SKEWY", 6),
    ],
    attrs: &[
        ro(
            "type",
            |vm, c| want!(vm, c, Held::Transform { kind, .. } => Ok(Value::from_u32(kind as u32))),
        ),
        ro(
            "angle",
            |vm, c| want!(vm, c, Held::Transform { angle, .. } => Ok(Value::num(angle))),
        ),
        ro("matrix", |vm, c| {
            let (m, old) = want!(vm, c, Held::Transform { m, object, .. } => (m, object));
            if !old.is_undefined() {
                return Ok(old);
            }
            let made = matrix::object(vm, m, c.this);
            vm.root(made);
            if let Some(Item {
                held: Held::Transform { object, .. },
                ..
            }) = vm.host_data_mut::<Item>(c.this)
            {
                *object = made;
            }
            Ok(made)
        }),
    ],
    methods: &[
        op("setMatrix", 0, |vm, c| {
            want!(vm, c, Held::Transform { .. } => ());
            let v = c.arg(vm, 0);
            let (m, _) = matrix::from_dict(vm, v)?;
            put(vm, c.this, of_matrix(m))
        }),
        op("setTranslate", 2, |vm, c| set(vm, c, 2)),
        op("setScale", 2, |vm, c| set(vm, c, 3)),
        op("setRotate", 3, |vm, c| set(vm, c, 4)),
        op("setSkewX", 1, |vm, c| set(vm, c, 5)),
        op("setSkewY", 1, |vm, c| set(vm, c, 6)),
    ],
    ..INTERFACE
};
fn set(vm: &mut Vm, c: &Call, kind: usize) -> Res<Value> {
    want!(vm, c, Held::Transform { .. } => ());
    let mut given = Vec::new();
    for i in 0..[0, 0, 2, 2, 3, 1, 1][kind] {
        let v = c.arg(vm, i);
        given.push(conv::double(vm, v)?);
    }
    let name = KINDS[kind].into();
    let new = of_function(&shape::Function { name, given });
    put(vm, c.this, new)
}
fn of_function(f: &shape::Function) -> Held {
    let kind = KINDS.iter().position(|k| *k == f.name).unwrap_or(1);
    let turned = matches!(kind, 4..=6);
    Held::Transform {
        kind,
        angle: if turned { f.given[0] } else { 0.0 },
        m: f.matrix(),
        object: Value::UNDEFINED,
    }
}
/// A script changed the matrix it got from a transformation, or a point it got
/// from a list.
pub fn matrix_changed(vm: &mut Vm, of: Value, m: M) -> Res<()> {
    may_change(vm, of)?;
    let Some(item) = vm.host_data_mut::<Item>(of) else {
        return changed(vm, of);
    };
    let home = item.home;
    if let Held::Transform { object, .. } = item.held {
        // It is no longer the turn or the shift it was.
        item.held = Held::Transform {
            kind: 1,
            angle: 0.0,
            m,
            object,
        };
    }
    match home {
        Home::List(list) => changed(vm, list),
        _ => Ok(()),
    }
}

// ---- Lists ----

#[derive(Clone, Copy, PartialEq, Debug)]
enum Of {
    Transforms,
    Lengths,
    Numbers,
    Points,
    Strings,
}
struct List {
    object: Obj,
    owner: Value,
    node: NodeId,
    attr: &'static str,
    of: Of,
    /// See [`Item::still`].
    still: bool,
    /// The text the items are right for.
    text: Option<String>,
    items: Vec<Value>,
}
impl List {
    fn of_attr(owner: Value, node: NodeId, attr: &'static str, of: Of, still: bool) -> List {
        List {
            object: Obj::NONE,
            owner,
            node,
            attr,
            of,
            still,
            text: None,
            items: Vec::new(),
        }
    }
}
struct Lists {
    all: HashMap<u32, List>,
    last: u32,
    class: u16,
}
impl Default for Lists {
    fn default() -> Self {
        Lists {
            all: HashMap::new(),
            last: 0,
            class: u16::MAX,
        }
    }
}
impl Part for Lists {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    /// A list lives as long as its object, and keeps its element and items.
    fn trace_more(&self, m: &mut Marker) -> bool {
        let mut more = false;
        for l in self.all.values() {
            if !m.has_object(l.object) {
                continue;
            }
            for v in l.items.iter().chain([&l.owner]) {
                if v.as_object().is_some_and(|o| !m.has_object(o)) {
                    more = true;
                }
                m.value(*v);
            }
        }
        more
    }
    fn swept(&mut self, m: &Marker) {
        self.all.retain(|_, l| m.has_object(l.object));
    }
}

macro_rules! lists {
    ($($id:ident $name:literal)*) => {
        $(static $id: Interface = Interface {
            name: $name,
            attrs: &[ro("length", length), ro("numberOfItems", length)],
            methods: &[
                op("clear", 0, |vm, c| {
                    let id = open(vm, c.this)?;
                    let old = std::mem::take(items(vm, id));
                    let_go(vm, &old);
                    changed(vm, c.this)?;
                    Ok(Value::UNDEFINED)
                }),
                op("initialize", 1, |vm, c| {
                    let id = open(vm, c.this)?;
                    let v = taken(vm, c, 0, id)?;
                    let old = std::mem::replace(items(vm, id), vec![v]);
                    let_go(vm, &old);
                    changed(vm, c.this)?;
                    Ok(v)
                }),
                op("getItem", 1, |vm, c| {
                    let id = list(vm, c.this)?;
                    let i = place(vm, c, 0, id)?;
                    Ok(items(vm, id)[i])
                }),
                op("insertItemBefore", 2, |vm, c| {
                    let id = open(vm, c.this)?;
                    let v = taken(vm, c, 0, id)?;
                    let at = c.arg(vm, 1);
                    let at = conv::unsigned_long(vm, at)? as usize;
                    let all = items(vm, id);
                    all.insert(at.min(all.len()), v);
                    changed(vm, c.this)?;
                    Ok(v)
                }),
                op("replaceItem", 2, |vm, c| {
                    let id = open(vm, c.this)?;
                    let v = taken(vm, c, 0, id)?;
                    let i = place(vm, c, 1, id)?;
                    let old = std::mem::replace(&mut items(vm, id)[i], v);
                    let_go(vm, &[old]);
                    changed(vm, c.this)?;
                    Ok(v)
                }),
                op("removeItem", 1, |vm, c| {
                    let id = open(vm, c.this)?;
                    let i = place(vm, c, 0, id)?;
                    let v = items(vm, id).remove(i);
                    vm.root(v);
                    let_go(vm, &[v]);
                    changed(vm, c.this)?;
                    Ok(v)
                }),
                op("appendItem", 1, |vm, c| {
                    let id = open(vm, c.this)?;
                    let v = taken(vm, c, 0, id)?;
                    items(vm, id).push(v);
                    changed(vm, c.this)?;
                    Ok(v)
                }),
            ],
            later: Some(crate::lists::iterable_values),
            ..INTERFACE
        };)*
    };
}
lists! {
    TRANSFORM_LIST "SVGTransformList"
    LENGTH_LIST "SVGLengthList"
    NUMBER_LIST "SVGNumberList"
    POINT_LIST "SVGPointList"
    STRING_LIST "SVGStringList"
}
impl Of {
    fn interface(self) -> &'static Interface {
        match self {
            Of::Transforms => &TRANSFORM_LIST,
            Of::Lengths => &LENGTH_LIST,
            Of::Numbers => &NUMBER_LIST,
            Of::Points => &POINT_LIST,
            Of::Strings => &STRING_LIST,
        }
    }
}

pub fn install(vm: &mut Vm) {
    for i in [&NUMBER, &LENGTH, &ANGLE, &ASPECT, &TRANSFORM] {
        crate::idl::install(vm, i);
    }
    for of in [
        Of::Transforms,
        Of::Lengths,
        Of::Numbers,
        Of::Points,
        Of::Strings,
    ] {
        crate::idl::install(vm, of.interface());
    }
    let proto = crate::idl::install(vm, &TRANSFORM_LIST);
    let more = [
        op("consolidate", 0, |vm, c| {
            let id = open(vm, c.this)?;
            let all = items(vm, id).clone();
            if all.is_empty() {
                return Ok(Value::NULL);
            }
            let m = all.iter().fold(ONE, |m, &v| match held(vm, v) {
                Some(Held::Transform { m: by, .. }) => crate::css::matrix::times(&m, &by),
                _ => m,
            });
            let v = new_item(vm, Home::List(c.this), of_matrix(m), false);
            let old = std::mem::replace(items(vm, id), vec![v]);
            let_go(vm, &old);
            changed(vm, c.this)?;
            Ok(v)
        }),
        op("createSVGTransformFromMatrix", 0, |vm, c| {
            list(vm, c.this)?;
            let v = c.arg(vm, 0);
            let (m, _) = matrix::from_dict(vm, v)?;
            Ok(new_transform(vm, m))
        }),
    ];
    crate::idl::members(vm, proto, &[], &more);
    if page(vm).part::<Lists>().class != u16::MAX {
        return;
    }
    let class = page(vm).claim_class("list of a drawing");
    page(vm).part::<Lists>().class = class;
    let class_of = HostClass {
        behind: true,
        item: None,
        get: |vm, _, id, key| {
            let Some(i) = vm.array_index(key) else {
                return Ok(None);
            };
            fresh(vm, id);
            let v = items(vm, id).get(i as usize).copied();
            Ok(v.map(|v| Prop::data(v, attr::ALL)))
        },
        set: Some(|vm, o, id, key, v| {
            let Some(i) = vm.array_index(key) else {
                return Ok(None);
            };
            may_change(vm, o.into())?;
            fresh(vm, id);
            let v = fitting(vm, v, id)?;
            let all = items(vm, id);
            match (i as usize).cmp(&all.len()) {
                Ordering::Less => all[i as usize] = v,
                Ordering::Equal => all.push(v),
                Ordering::Greater => return Ok(Some(false)),
            }
            changed(vm, o.into())?;
            Ok(Some(true))
        }),
        delete: Some(|vm, _, id, key| {
            let i = vm.array_index(key).map(|i| i as usize);
            fresh(vm, id);
            Ok(i.filter(|&i| i < items(vm, id).len()).map(|_| false))
        }),
        keys: Some(|vm, _, id| {
            fresh(vm, id);
            let n = items(vm, id).len() as u32;
            (0..n).map(Atom::from_index).collect()
        }),
    };
    crate::lists::set_class(vm, class, class_of);
}

fn new_list(vm: &mut Vm, mut list: List) -> Value {
    let proto = crate::idl::install(vm, list.of.interface());
    let part = page(vm).part::<Lists>();
    part.last += 1;
    let (class, id) = (part.class, part.last);
    let object = vm.new_with(proto, Kind::Page { class, id });
    vm.root(object.into());
    list.object = object;
    page(vm).part::<Lists>().all.insert(id, list);
    object.into()
}
fn number_of(vm: &mut Vm, v: Value) -> Option<u32> {
    let &Kind::Page { class, id } = &vm.heap.head(v.as_object()?).kind else {
        return None;
    };
    (page(vm).part::<Lists>().class == class).then_some(id)
}
/// The number of a list, whose items are made right for the text of now.
fn list(vm: &mut Vm, v: Value) -> Res<u32> {
    match number_of(vm, v) {
        Some(id) => {
            fresh(vm, id);
            Ok(id)
        }
        None => illegal_this(vm),
    }
}
/// The same for one that is about to be changed.
fn open(vm: &mut Vm, v: Value) -> Res<u32> {
    let id = list(vm, v)?;
    may_change(vm, v)?;
    Ok(id)
}
/// Items that are in no list any more keep what they are and tell nobody.
fn let_go(vm: &mut Vm, all: &[Value]) {
    for &v in all {
        if let Some(p) = matrix::point_in(vm, v) {
            matrix::renew_point(vm, v, p, Value::UNDEFINED);
        } else if let Some(i) = vm.host_data_mut::<Item>(v) {
            i.home = Home::Nowhere;
        }
    }
}
fn items(vm: &mut Vm, id: u32) -> &mut Vec<Value> {
    let all = &mut page(vm).part::<Lists>().all;
    &mut all.get_mut(&id).expect("its object lives").items
}
/// The parts of a list with blanks or commas between them.
fn parts(s: &str) -> impl Iterator<Item = &str> {
    let parts = s.split(|c: char| c.is_ascii_whitespace() || c == ',');
    parts.filter(|p| !p.is_empty())
}
fn fresh(vm: &mut Vm, id: u32) {
    let l = &page(vm).part::<Lists>().all[&id];
    let (node, attr, of, object, still) = (l.node, l.attr, l.of, l.object, l.still);
    let text = if still {
        shape::shown(vm, node, attr)
    } else {
        written(&page(vm).dom, node, attr)
    };
    if page(vm).part::<Lists>().all[&id].text == text {
        return;
    }
    let s = text.as_deref().unwrap_or("");
    let object = Value::from(object);
    let old = std::mem::take(items(vm, id));
    let mark = vm.mark();
    old.iter().for_each(|v| _ = vm.root(*v));
    let made: Vec<Value> = match of {
        Of::Points => {
            let all = shape::points(s);
            let mut made = Vec::with_capacity(all.len());
            for (i, (x, y)) in all.into_iter().enumerate() {
                let p = [x, y, 0.0, 1.0];
                // Items stay the same objects, for those who hold them.
                made.push(match old.get(i) {
                    Some(&v) if matrix::renew_point(vm, v, p, object) => v,
                    _ => {
                        let v = matrix::point_of(vm, p, object);
                        vm.root(v)
                    }
                });
            }
            made
        }
        Of::Strings => {
            let all: Vec<&str> = match attr {
                "systemLanguage" if text.is_none() => Vec::new(),
                "systemLanguage" => s.split(',').map(str::trim).collect(),
                _ => s.split_ascii_whitespace().collect(),
            };
            let all = all.into_iter().map(|p| {
                let v = vm.new_str(p);
                vm.root(v)
            });
            all.collect()
        }
        _ => {
            let all: Option<Vec<Held>> = match of {
                Of::Transforms => Some(shape::functions(s).iter().map(of_function).collect()),
                Of::Lengths => parts(s)
                    .map(|p| read_unit(p, &LENGTHS))
                    .map(|p| p.map(|(n, unit)| Held::Length(n, unit, Some((node, attr)))))
                    .collect(),
                _ => {
                    let all = shape::whole_list(s);
                    all.map(|all| all.into_iter().map(Held::Number).collect())
                }
            };
            // One that is wrong spoils all of them.
            let all = all.unwrap_or_default();
            let mut made = Vec::with_capacity(all.len());
            for (i, held) in all.into_iter().enumerate() {
                made.push(match old.get(i) {
                    Some(&v) => {
                        hold(vm, v, held);
                        v
                    }
                    None => {
                        let v = new_item(vm, Home::List(object), held, still);
                        vm.root(v)
                    }
                });
            }
            made
        }
    };
    let_go(vm, old.get(made.len()..).unwrap_or(&[]));
    let l = page(vm).part::<Lists>().all.get_mut(&id).expect("it lives");
    (l.text, l.items) = (text, made);
    vm.release(mark);
}
/// Writes a list down after one of its items was changed.
fn changed(vm: &mut Vm, list: Value) -> Res<()> {
    let Some(Kind::Page { id, .. }) = list.as_object().map(|o| &vm.heap.head(o).kind) else {
        return Ok(());
    };
    let id = *id;
    let Some(l) = page(vm).part::<Lists>().all.get(&id) else {
        return Ok(());
    };
    let (node, attr, all) = (l.node, l.attr, l.items.clone());
    let mut text = Vec::new();
    for v in all {
        text.push(match matrix::point_in(vm, v) {
            Some([x, y, ..]) => format!("{} {}", number(x), number(y)),
            None => match held(vm, v) {
                Some(h) => h.write(),
                None => vm.describe(v),
            },
        });
    }
    let text = text.join(if attr == "systemLanguage" { ", " } else { " " });
    if let Some(l) = page(vm).part::<Lists>().all.get_mut(&id) {
        l.text = Some(text.clone());
    }
    write(vm, node, attr, &text)
}
/// An argument as an item of a list.
fn taken(vm: &mut Vm, c: &Call, at: usize, id: u32) -> Res<Value> {
    let v = c.arg(vm, at);
    fitting(vm, v, id)
}
/// One that is in a list already is copied.
fn fitting(vm: &mut Vm, v: Value, id: u32) -> Res<Value> {
    let l = &page(vm).part::<Lists>().all[&id];
    let (of, object) = (l.of, Value::from(l.object));
    if of == Of::Strings {
        let text = vm.to_text(v)?;
        let v = vm.new_str(&text);
        return Ok(vm.root(v));
    }
    if of == Of::Points {
        let Some(p) = matrix::point_in(vm, v) else {
            return Err(vm.type_error("This does not belong into such a list."));
        };
        if matrix::list_of(vm, v).is_some_and(|l| l.is_undefined()) {
            matrix::renew_point(vm, v, p, object);
            return Ok(v);
        }
        return Ok(matrix::point_of(vm, p, object));
    }
    let right = match (held(vm, v), of) {
        (Some(h @ Held::Transform { .. }), Of::Transforms) => Some(h),
        (Some(h @ Held::Length(..)), Of::Lengths) => Some(h),
        (Some(h @ Held::Number(_)), Of::Numbers) => Some(h),
        _ => None,
    };
    let Some(mut new) = right else {
        return Err(vm.type_error("This does not belong into such a list."));
    };
    if let Some(item) = vm.host_data_mut::<Item>(v) {
        if matches!(item.home, Home::Nowhere) {
            item.home = Home::List(object);
            return Ok(v);
        }
    }
    if let Held::Transform { object, .. } = &mut new {
        *object = Value::UNDEFINED;
    }
    Ok(new_item(vm, Home::List(object), new, false))
}
fn place(vm: &mut Vm, c: &Call, at: usize, id: u32) -> Res<usize> {
    let v = c.arg(vm, at);
    let i = conv::unsigned_long(vm, v)? as usize;
    if i < items(vm, id).len() {
        return Ok(i);
    }
    Err(dom_error(
        vm,
        "IndexSizeError",
        "The list is shorter than that.",
    ))
}
fn length(vm: &mut Vm, c: &Call) -> Res<Value> {
    let id = list(vm, c.this)?;
    Ok(Value::num(items(vm, id).len() as f64))
}
