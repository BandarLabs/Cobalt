//! `DOMPoint`, `DOMQuad` and `DOMMatrix`: the arithmetic of places and
//! transformations that scripts do with objects.

use crate::cloning::{Cloner, Packed};
use crate::conv;
use crate::css::matrix::{self, about, times, M, ONE};
use crate::css::props;
use crate::error::dom_error;
use crate::idl::{construct, illegal_this, new_object, op, ro, rw, Attr, Interface, INTERFACE};
use crate::rect::{self, Rect};
use kobo_js::data::HostData;
use kobo_js::{Call, Marker, Res, Value, Vm};
use std::any::Any;
use std::rc::Rc;

pub fn install(vm: &mut Vm) {
    for i in [&DOM_POINT, &DOM_QUAD, &DOM_MATRIX] {
        crate::idl::install(vm, i);
    }
    if crate::workers::is_worker(vm) {
        return;
    }
    // The names they had before there was one for all.
    let global = vm.global;
    for (name, of) in [
        ("SVGMatrix", &DOM_MATRIX),
        ("WebKitCSSMatrix", &DOM_MATRIX),
        ("SVGPoint", &DOM_POINT),
        ("SVGRect", &rect::DOM_RECT),
    ] {
        crate::idl::install(vm, of);
        let ctor = crate::page::page(vm).ctor(of);
        vm.def_value(global, name, ctor.into(), kobo_js::shape::attr::HIDDEN);
    }
}

// ---- Copies ----

/// The numbers of a point, rectangle, matrix or quad, and which it is.
pub struct Shape(pub u8, pub Vec<f64>);
static SHAPES: [&Interface; 7] = [
    &DOM_POINT_READ_ONLY,
    &DOM_POINT,
    &rect::DOM_RECT_READ_ONLY,
    &rect::DOM_RECT,
    &DOM_MATRIX_READ_ONLY,
    &DOM_MATRIX,
    &DOM_QUAD,
];
pub static CLONER: Cloner = Cloner {
    pack: |vm, o| {
        let v = Value::from(o);
        let shape = if let Some(p) = vm.host_data::<Point>(v) {
            Some((p.is, p.p.to_vec()))
        } else if let Some(r) = rect::numbers(vm, v) {
            Some(r)
        } else if let Some(x) = vm.host_data::<Matrix>(v) {
            let mut all = x.m.to_vec();
            if x.flat {
                // What is not in the plane is not copied, not even which side
                // of nothing it is on.
                [2, 3, 6, 7, 8, 9, 11, 14].map(|i| all[i] = 0.0);
            }
            all.push(f64::from(u8::from(x.flat)));
            Some((x.is, all))
        } else {
            vm.host_data::<Quad>(v).map(|q| {
                let all = q.0.iter().filter_map(|&p| point_in(vm, p));
                (&DOM_QUAD, all.flatten().collect())
            })
        };
        let Some((is, numbers)) = shape else {
            return Ok(None);
        };
        let at = SHAPES.iter().position(|i| std::ptr::eq(*i, is));
        let p: Packed = Rc::new(Shape(at.unwrap_or(0) as u8, numbers));
        Ok(Some(p))
    },
    unpack: |vm, p| {
        let Some(Shape(at, n)) = p.downcast_ref::<Shape>() else {
            return Ok(None);
        };
        let is = SHAPES[(*at as usize).min(SHAPES.len() - 1)];
        let four = |i: usize| std::array::from_fn(|k| n.get(i + k).copied().unwrap_or(0.0));
        Ok(Some(match at {
            0 | 1 => new_object(vm, is, alone(four(0), is)).into(),
            2 | 3 => {
                let [x, y, width, height] = four(0);
                let r = Rect::new(x, y, width, height);
                match at {
                    2 => rect::read_only(vm, r),
                    _ => rect::object(vm, r),
                }
            }
            4 | 5 => {
                let m = std::array::from_fn(|k| n.get(k).copied().unwrap_or(0.0));
                let flat = n.get(16).is_none_or(|&f| f != 0.0);
                new_object(vm, is, free(m, flat, is)).into()
            }
            _ => {
                let corners = [0, 4, 8, 12].map(|i| point(vm, four(i)));
                new_object(vm, is, Quad(corners)).into()
            }
        }))
    },
};

// ---- Points ----

struct Point {
    p: [f64; 4],
    is: &'static Interface,
    /// The list of a drawing's points that this is in.
    of: Value,
    /// It is one of a drawing, whose numbers are never without end.
    is_drawn: bool,
}
impl HostData for Point {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        m.value(self.of);
    }
}
fn alone(p: [f64; 4], is: &'static Interface) -> Point {
    let of = Value::UNDEFINED;
    Point {
        p,
        is,
        of,
        is_drawn: false,
    }
}

pub static DOM_POINT_READ_ONLY: Interface = Interface {
    name: "DOMPointReadOnly",
    make: Some((0, |vm, c| make_point(vm, c, &DOM_POINT_READ_ONLY))),
    attrs: &[
        ro("x", point_get).with(0),
        ro("y", point_get).with(1),
        ro("z", point_get).with(2),
        ro("w", point_get).with(3),
    ],
    methods: &[
        op("matrixTransform", 0, |vm, c| {
            let p = this_point(vm, c)?;
            let v = c.arg(vm, 0);
            let (m, _) = from_dict(vm, v)?;
            Ok(point(vm, moved(&m, p)))
        }),
        op("toJSON", 0, |vm, c| {
            let p = this_point(vm, c)?;
            let names = ["x", "y", "z", "w"].into_iter();
            let all: Vec<_> = names.zip(p.map(Value::num)).collect();
            Ok(conv::dict(vm, &all).into())
        }),
    ],
    statics: &[op("fromPoint", 0, |vm, c| {
        from_point(vm, c, &DOM_POINT_READ_ONLY)
    })],
    ..INTERFACE
};
pub static DOM_POINT: Interface = Interface {
    name: "DOMPoint",
    parent: Some(&DOM_POINT_READ_ONLY),
    make: Some((0, |vm, c| make_point(vm, c, &DOM_POINT))),
    attrs: &[
        rw("x", point_get, point_set).with(0),
        rw("y", point_get, point_set).with(1),
        rw("z", point_get, point_set).with(2),
        rw("w", point_get, point_set).with(3),
    ],
    statics: &[op("fromPoint", 0, |vm, c| from_point(vm, c, &DOM_POINT))],
    ..INTERFACE
};

/// A point a script may change.
pub fn point(vm: &mut Vm, p: [f64; 4]) -> Value {
    new_object(vm, &DOM_POINT, alone(p, &DOM_POINT)).into()
}
/// The same for one that drawings are asked for.
pub fn drawn_point(vm: &mut Vm, p: [f64; 4]) -> Value {
    let one = Point {
        is_drawn: true,
        ..alone(p, &DOM_POINT)
    };
    new_object(vm, &DOM_POINT, one).into()
}
/// The same for one in a list, which is told when it is changed.
pub fn point_of(vm: &mut Vm, p: [f64; 4], of: Value) -> Value {
    new_object(
        vm,
        &DOM_POINT,
        Point {
            p,
            is: &DOM_POINT,
            of,
            is_drawn: true,
        },
    )
    .into()
}
/// Gives a point other numbers and another list, without anybody being told.
/// `false` if it is none that can be changed.
pub fn renew_point(vm: &mut Vm, v: Value, p: [f64; 4], of: Value) -> bool {
    let Some(old) = vm.host_data_mut::<Point>(v) else {
        return false;
    };
    (old.p, old.of) = (p, of);
    true
}
/// Whether a point is in a list.
pub fn list_of(vm: &Vm, v: Value) -> Option<Value> {
    vm.host_data::<Point>(v).map(|p| p.of)
}
/// Gives a matrix other numbers without anybody being told.
pub fn renew(vm: &mut Vm, v: Value, m: M) {
    if let Some(old) = vm.host_data_mut::<Matrix>(v) {
        (old.m, old.flat) = (m, in_plane(&m));
    }
}
pub fn point_in(vm: &Vm, v: Value) -> Option<[f64; 4]> {
    vm.host_data::<Point>(v).map(|p| p.p)
}
fn make_point(vm: &mut Vm, c: &Call, i: &'static Interface) -> Res<Value> {
    let mut p = [0.0, 0.0, 0.0, 1.0];
    for (at, n) in p.iter_mut().enumerate() {
        let v = c.arg(vm, at);
        if !v.is_undefined() {
            *n = vm.to_number(v)?;
        }
    }
    construct(vm, c, i, alone(p, i))
}
fn from_point(vm: &mut Vm, c: &Call, i: &'static Interface) -> Res<Value> {
    let v = c.arg(vm, 0);
    let p = point_from_dict(vm, v)?;
    Ok(new_object(vm, i, alone(p, i)).into())
}
/// A `DOMPointInit`.
pub fn point_from_dict(vm: &mut Vm, v: Value) -> Res<[f64; 4]> {
    let mut p = [0.0, 0.0, 0.0, 1.0];
    for (i, name) in [(3, "w"), (0, "x"), (1, "y"), (2, "z")] {
        if let Some(v) = conv::member(vm, v, name)? {
            p[i] = vm.to_number(v)?;
        }
    }
    Ok(p)
}
fn this_point(vm: &mut Vm, c: &Call) -> Res<[f64; 4]> {
    let of = list_of(vm, c.this).filter(|of| !of.is_undefined());
    if let Some(of) = of {
        crate::svg::before_read(vm, of);
    }
    match vm.host_data::<Point>(c.this) {
        Some(p) => Ok(p.p),
        None => illegal_this(vm),
    }
}
fn point_get(vm: &mut Vm, c: &Call) -> Res<Value> {
    Ok(Value::num(this_point(vm, c)?[c.data as usize]))
}
fn point_set(vm: &mut Vm, c: &Call) -> Res<Value> {
    this_point(vm, c)?;
    let v = c.arg(vm, 0);
    let is_drawn = vm.host_data::<Point>(c.this).is_some_and(|p| p.is_drawn);
    let n = match is_drawn {
        true => conv::double(vm, v)?,
        false => vm.to_number(v)?,
    };
    let of = list_of(vm, c.this).filter(|of| !of.is_undefined());
    if let Some(of) = of {
        crate::svg::may_change(vm, of)?;
    }
    if let Some(p) = vm.host_data_mut::<Point>(c.this) {
        p.p[c.data as usize] = n;
    }
    if let Some(of) = of {
        crate::svg::matrix_changed(vm, of, ONE)?;
    }
    Ok(Value::UNDEFINED)
}
/// Where a matrix takes a point.
pub fn moved(m: &M, p: [f64; 4]) -> [f64; 4] {
    std::array::from_fn(|row| (0..4).map(|col| m[col * 4 + row] * p[col]).sum())
}

// ---- Four corners ----

struct Quad([Value; 4]);
impl HostData for Quad {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        self.0.iter().for_each(|&p| m.value(p));
    }
}
const CORNERS: [&str; 4] = ["p1", "p2", "p3", "p4"];
pub static DOM_QUAD: Interface = Interface {
    name: "DOMQuad",
    make: Some((0, |vm, c| {
        let mut corners = [Value::UNDEFINED; 4];
        for (i, corner) in corners.iter_mut().enumerate() {
            let v = c.arg(vm, i);
            let p = point_from_dict(vm, v)?;
            *corner = point(vm, p);
        }
        construct(vm, c, &DOM_QUAD, Quad(corners))
    })),
    attrs: &[
        ro("p1", corner).with(0),
        ro("p2", corner).with(1),
        ro("p3", corner).with(2),
        ro("p4", corner).with(3),
    ],
    methods: &[
        op("getBounds", 0, |vm, c| {
            let p = corners(vm, c)?;
            let side = |i: usize| {
                let all = p.map(|p| p[i]);
                if all.iter().any(|n| n.is_nan()) {
                    return (f64::NAN, f64::NAN);
                }
                let low = all.into_iter().fold(f64::INFINITY, f64::min);
                (low, all.into_iter().fold(f64::NEG_INFINITY, f64::max))
            };
            let ((left, right), (top, bottom)) = (side(0), side(1));
            let r = Rect::new(left, top, right - left, bottom - top);
            Ok(rect::object(vm, r))
        }),
        op("toJSON", 0, |vm, c| {
            corners(vm, c)?;
            let all = vm.host_data::<Quad>(c.this).expect("checked").0;
            let all: Vec<_> = CORNERS.into_iter().zip(all).collect();
            Ok(conv::dict(vm, &all).into())
        }),
    ],
    statics: &[
        op("fromRect", 0, |vm, c| {
            let v = c.arg(vm, 0);
            let r = rect::from_dict(vm, v)?;
            Ok(quad(vm, r))
        }),
        op("fromQuad", 0, |vm, c| {
            let v = c.arg(vm, 0);
            let mut corners = [Value::UNDEFINED; 4];
            for (corner, name) in corners.iter_mut().zip(CORNERS) {
                let v = conv::member(vm, v, name)?.unwrap_or(Value::UNDEFINED);
                let p = point_from_dict(vm, v)?;
                *corner = point(vm, p);
            }
            Ok(new_object(vm, &DOM_QUAD, Quad(corners)).into())
        }),
    ],
    ..INTERFACE
};
/// The corners of a rectangle, clockwise from the top left.
pub fn quad(vm: &mut Vm, r: Rect) -> Value {
    let (right, bottom) = (r.x + r.width, r.y + r.height);
    let corners = [(r.x, r.y), (right, r.y), (right, bottom), (r.x, bottom)];
    let corners = corners.map(|(x, y)| point(vm, [x, y, 0.0, 1.0]));
    new_object(vm, &DOM_QUAD, Quad(corners)).into()
}
/// The same for any four points of the plane.
pub fn quad_of(vm: &mut Vm, all: [(f64, f64); 4]) -> Value {
    let corners = all.map(|(x, y)| point(vm, [x, y, 0.0, 1.0]));
    new_object(vm, &DOM_QUAD, Quad(corners)).into()
}
/// The four points of a `DOMQuad`, or of what is written like one.
pub fn quad_from_dict(vm: &mut Vm, v: Value) -> Res<[[f64; 4]; 4]> {
    let mut out = [[0.0; 4]; 4];
    for (corner, name) in out.iter_mut().zip(CORNERS) {
        let v = conv::member(vm, v, name)?.unwrap_or(Value::UNDEFINED);
        *corner = point_from_dict(vm, v)?;
    }
    Ok(out)
}
fn corners(vm: &mut Vm, c: &Call) -> Res<[[f64; 4]; 4]> {
    let Some(q) = vm.host_data::<Quad>(c.this) else {
        return illegal_this(vm);
    };
    let all = q.0;
    Ok(all.map(|p| vm.host_data::<Point>(p).map_or([0.0; 4], |p| p.p)))
}
fn corner(vm: &mut Vm, c: &Call) -> Res<Value> {
    match vm.host_data::<Quad>(c.this) {
        Some(q) => Ok(q.0[c.data as usize]),
        None => illegal_this(vm),
    }
}

// ---- Matrices ----

struct Matrix {
    m: M,
    flat: bool,
    is: &'static Interface,
    /// The transformation of a drawing that this is the matrix of. It changes
    /// along.
    of: Value,
}
impl HostData for Matrix {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        m.value(self.of);
    }
}

/// The names of the numbers and where each is. The first six are what is left
/// of the matrix in the plane.
macro_rules! numbers {
    ($kind:ident $(, $set:ident)?) => {
        &[
            $kind("a", number $(, $set)?).with(0),
            $kind("b", number $(, $set)?).with(1),
            $kind("c", number $(, $set)?).with(4),
            $kind("d", number $(, $set)?).with(5),
            $kind("e", number $(, $set)?).with(12),
            $kind("f", number $(, $set)?).with(13),
            $kind("m11", number $(, $set)?).with(0),
            $kind("m12", number $(, $set)?).with(1),
            $kind("m13", number $(, $set)?).with(2),
            $kind("m14", number $(, $set)?).with(3),
            $kind("m21", number $(, $set)?).with(4),
            $kind("m22", number $(, $set)?).with(5),
            $kind("m23", number $(, $set)?).with(6),
            $kind("m24", number $(, $set)?).with(7),
            $kind("m31", number $(, $set)?).with(8),
            $kind("m32", number $(, $set)?).with(9),
            $kind("m33", number $(, $set)?).with(10),
            $kind("m34", number $(, $set)?).with(11),
            $kind("m41", number $(, $set)?).with(12),
            $kind("m42", number $(, $set)?).with(13),
            $kind("m43", number $(, $set)?).with(14),
            $kind("m44", number $(, $set)?).with(15),
        ]
    };
}
static READ: &[Attr] = numbers!(ro);

pub static DOM_MATRIX_READ_ONLY: Interface = Interface {
    name: "DOMMatrixReadOnly",
    make: Some((0, |vm, c| make(vm, c, &DOM_MATRIX_READ_ONLY))),
    attrs: numbers!(ro),
    methods: &[
        op("translate", 0, change).with(TRANSLATE),
        op("scale", 0, change).with(SCALE),
        op("scaleNonUniform", 0, change).with(SCALE_SIDES),
        op("scale3d", 0, change).with(SCALE_3D),
        op("rotate", 0, change).with(ROTATE),
        op("rotateFromVector", 0, change).with(ROTATE_VECTOR),
        op("rotateAxisAngle", 0, change).with(ROTATE_AXIS),
        op("skewX", 0, change).with(SKEW_X),
        op("skewY", 0, change).with(SKEW_Y),
        op("multiply", 0, change).with(MULTIPLY),
        op("flipX", 0, change).with(FLIP_X),
        op("flipY", 0, change).with(FLIP_Y),
        op("inverse", 0, change).with(INVERT),
        op("transformPoint", 0, |vm, c| {
            let (m, _) = this(vm, c)?;
            let v = c.arg(vm, 0);
            let p = point_from_dict(vm, v)?;
            Ok(point(vm, moved(&m, p)))
        }),
        op("toFloat32Array", 0, |vm, c| to_array(vm, c, "Float32Array")),
        op("toFloat64Array", 0, |vm, c| to_array(vm, c, "Float64Array")),
        op("toJSON", 0, |vm, c| {
            let (m, flat) = this(vm, c)?;
            let number = |a: &Attr| (a.name, Value::num(m[a.data as usize]));
            let mut all: Vec<_> = READ.iter().map(number).collect();
            all.push(("is2D", Value::bool(flat)));
            all.push(("isIdentity", Value::bool(m == ONE)));
            Ok(conv::dict(vm, &all).into())
        }),
    ],
    statics: &[
        op("fromMatrix", 0, |vm, c| {
            from_matrix(vm, c, &DOM_MATRIX_READ_ONLY)
        }),
        op("fromFloat32Array", 1, |vm, c| {
            from_array(vm, c, &DOM_MATRIX_READ_ONLY)
        }),
        op("fromFloat64Array", 1, |vm, c| {
            from_array(vm, c, &DOM_MATRIX_READ_ONLY)
        }),
    ],
    later: Some(|vm, _, proto| {
        let more = [
            ro("is2D", |vm, c| Ok(Value::bool(this(vm, c)?.1))),
            ro("isIdentity", |vm, c| Ok(Value::bool(this(vm, c)?.0 == ONE))),
        ];
        crate::idl::members(vm, proto, &more, &[]);
        // There is nothing in a worker that reads or writes styles.
        if !crate::workers::is_worker(vm) {
            crate::idl::members(vm, proto, &[], &[op("toString", 0, to_string)]);
        }
    }),
    ..INTERFACE
};
pub static DOM_MATRIX: Interface = Interface {
    name: "DOMMatrix",
    parent: Some(&DOM_MATRIX_READ_ONLY),
    make: Some((0, |vm, c| make(vm, c, &DOM_MATRIX))),
    attrs: numbers!(rw, set_number),
    methods: &[
        op("multiplySelf", 0, change).with(MULTIPLY | ITSELF),
        op("preMultiplySelf", 0, change).with(PRE_MULTIPLY | ITSELF),
        op("translateSelf", 0, change).with(TRANSLATE | ITSELF),
        op("scaleSelf", 0, change).with(SCALE | ITSELF),
        op("scale3dSelf", 0, change).with(SCALE_3D | ITSELF),
        op("rotateSelf", 0, change).with(ROTATE | ITSELF),
        op("rotateFromVectorSelf", 0, change).with(ROTATE_VECTOR | ITSELF),
        op("rotateAxisAngleSelf", 0, change).with(ROTATE_AXIS | ITSELF),
        op("skewXSelf", 0, change).with(SKEW_X | ITSELF),
        op("skewYSelf", 0, change).with(SKEW_Y | ITSELF),
        op("invertSelf", 0, change).with(INVERT | ITSELF),
    ],
    later: Some(|vm, _, proto| {
        if crate::workers::is_worker(vm) {
            return;
        }
        let set = op("setMatrixValue", 1, |vm, c| {
            this(vm, c)?;
            let v = c.arg(vm, 0);
            let text = vm.to_text(v)?;
            let (m, flat) = read(vm, &text)?;
            put(vm, c.this, m, flat)
        });
        crate::idl::members(vm, proto, &[], &[set]);
    }),
    statics: &[
        op("fromMatrix", 0, |vm, c| from_matrix(vm, c, &DOM_MATRIX)),
        op("fromFloat32Array", 1, |vm, c| {
            from_array(vm, c, &DOM_MATRIX)
        }),
        op("fromFloat64Array", 1, |vm, c| {
            from_array(vm, c, &DOM_MATRIX)
        }),
    ],
    ..INTERFACE
};

/// A matrix for a script to have. `of` is the transformation it belongs to, if
/// any.
pub fn object(vm: &mut Vm, m: M, of: Value) -> Value {
    let flat = in_plane(&m);
    new_object(
        vm,
        &DOM_MATRIX,
        Matrix {
            m,
            flat,
            is: &DOM_MATRIX,
            of,
        },
    )
    .into()
}
/// The matrix of the plane with these six numbers.
pub fn plane(n: [f64; 6]) -> M {
    let mut m = ONE;
    (m[0], m[1], m[4], m[5], m[12], m[13]) = (n[0], n[1], n[2], n[3], n[4], n[5]);
    m
}
fn in_plane(m: &M) -> bool {
    let rest = [2, 3, 6, 7, 8, 9, 11, 14];
    rest.iter().all(|&i| m[i] == 0.0) && m[10] == 1.0 && m[15] == 1.0
}
pub fn invert(m: &M) -> Option<M> {
    if in_plane(m) {
        // Done with its six numbers alone, it stays there.
        let [a, b, c, d, e, f] = [m[0], m[1], m[4], m[5], m[12], m[13]];
        let much = a * d - b * c;
        if much == 0.0 || !much.is_finite() {
            return None;
        }
        let all = [d, -b, -c, a, c * f - d * e, b * e - a * f];
        return Some(plane(all.map(|n| n / much + 0.0)));
    }
    // Each column of the identity is solved for, taking the largest number
    // left as the pivot.
    let mut a: [[f64; 8]; 4] = std::array::from_fn(|row| {
        std::array::from_fn(|col| match col {
            0..=3 => m[col * 4 + row],
            _ => f64::from(u8::from(col - 4 == row)),
        })
    });
    for i in 0..4 {
        let best = (i..4).max_by(|&x, &y| a[x][i].abs().total_cmp(&a[y][i].abs()))?;
        a.swap(i, best);
        let pivot = a[i][i];
        if pivot == 0.0 || !pivot.is_finite() {
            return None;
        }
        a[i].iter_mut().for_each(|n| *n /= pivot);
        let line = a[i];
        for (j, other) in a.iter_mut().enumerate() {
            let by = other[i];
            if j != i && by != 0.0 {
                other.iter_mut().zip(line).for_each(|(n, l)| *n -= by * l);
            }
        }
    }
    // Adding nothing turns a negative zero into a plain one.
    Some(std::array::from_fn(|i| a[i % 4][4 + i / 4] + 0.0))
}

fn this(vm: &mut Vm, c: &Call) -> Res<(M, bool)> {
    let of = vm.host_data::<Matrix>(c.this).map(|x| x.of);
    if let Some(of) = of.filter(|of| !of.is_undefined()) {
        crate::svg::before_read(vm, of);
    }
    match vm.host_data::<Matrix>(c.this) {
        Some(x) => Ok((x.m, x.flat)),
        None => illegal_this(vm),
    }
}
fn number(vm: &mut Vm, c: &Call) -> Res<Value> {
    Ok(Value::num(this(vm, c)?.0[c.data as usize]))
}
fn set_number(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (mut m, flat) = this(vm, c)?;
    let v = c.arg(vm, 0);
    let at = c.data as usize;
    m[at] = vm.to_number(v)?;
    let stays = match at {
        0 | 1 | 4 | 5 | 12 | 13 => true,
        10 | 15 => m[at] == 1.0,
        _ => m[at] == 0.0,
    };
    put(vm, c.this, m, flat && stays)?;
    Ok(Value::UNDEFINED)
}
fn put(vm: &mut Vm, on: Value, m: M, flat: bool) -> Res<Value> {
    let of = vm.host_data::<Matrix>(on).map(|x| x.of);
    if let Some(of) = of.filter(|of| !of.is_undefined()) {
        crate::svg::matrix_changed(vm, of, m)?;
    }
    if let Some(x) = vm.host_data_mut::<Matrix>(on) {
        (x.m, x.flat) = (m, flat);
    }
    Ok(on)
}

fn read(vm: &mut Vm, text: &str) -> Res<(M, bool)> {
    told(text).ok_or_else(|| dom_error(vm, "SyntaxError", "This is not a transformation."))
}
/// The matrix of a list of functions as styles have it, with no length in it
/// that hangs on anything else.
fn told(text: &str) -> Option<(M, bool)> {
    use crate::css::value::{self, Env, Letters};
    use kobo_dom::token::Token;
    if text.is_empty() {
        return Some((ONE, true));
    }
    let all = value::tokens(text);
    let mut is_plain = true;
    for t in &all {
        match &t.t {
            Token::Dimension(_, u) => {
                let unit = value::unit(u)?.0;
                if !matches!(value::canonical(unit).0, "px" | "deg") {
                    return None;
                }
                is_plain &= matches!(unit, "px" | "deg");
            }
            Token::Function(f) => is_plain &= !value::is_math(&f.to_ascii_lowercase()),
            _ => {}
        }
    }
    let p = props::Prop::Long(props::id("transform"));
    crate::css::decl::parse(p, text)?;
    if let [t] = &all[..] {
        let is_none = matches!(&t.t, Token::Ident(w) if w.eq_ignore_ascii_case("none"));
        return is_none.then_some((ONE, true));
    }
    if is_plain {
        // The numbers keep all of their digits.
        return matrix::read(text);
    }
    let nothing = Env {
        em: 0.0,
        rem: 0.0,
        lh: 0.0,
        rlh: 0.0,
        width: 0.0,
        height: 0.0,
        letters: Letters::default(),
        root_letters: Letters::default(),
        around: [0.0; 2],
        vertical: false,
    };
    matrix::read(&crate::css::grammar::resolve_math(text, &nothing))
}
/// The matrix as text, with all digits of its numbers.
fn to_string(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (m, flat) = this(vm, c)?;
    if m.iter().any(|n| !n.is_finite()) {
        let why = "A matrix with numbers that are not finite has no text.";
        return Err(dom_error(vm, "InvalidStateError", why));
    }
    let (name, all) = match flat {
        true => ("matrix", vec![m[0], m[1], m[4], m[5], m[12], m[13]]),
        false => ("matrix3d", m.to_vec()),
    };
    let mut out = Vec::with_capacity(all.len());
    for n in all {
        out.push(vm.to_text(Value::num(n))?);
    }
    Ok(vm.new_str(&format!("{name}({})", out.join(", "))))
}
fn free(m: M, flat: bool, is: &'static Interface) -> Matrix {
    let of = Value::UNDEFINED;
    Matrix { m, flat, is, of }
}
fn make(vm: &mut Vm, c: &Call, i: &'static Interface) -> Res<Value> {
    let v = c.arg(vm, 0);
    let (m, flat) = if v.is_undefined() {
        (ONE, true)
    } else if v.is_object() && vm.host_data::<Matrix>(v).is_none() {
        let all = conv::sequence(vm, v)?;
        of_numbers(vm, &all)?
    } else {
        let text = vm.to_text(v)?;
        if crate::workers::is_worker(vm) {
            return Err(vm.type_error("There is no text of a matrix in a worker."));
        }
        read(vm, &text)?
    };
    construct(vm, c, i, free(m, flat, i))
}
fn of_numbers(vm: &mut Vm, all: &[Value]) -> Res<(M, bool)> {
    let mut n = Vec::new();
    for &v in all.iter().take(17) {
        n.push(vm.to_number(v)?);
    }
    match n[..] {
        [a, b, c, d, e, f] => Ok((plane([a, b, c, d, e, f]), true)),
        _ => match M::try_from(&n[..]) {
            Ok(m) => Ok((m, false)),
            Err(_) => Err(vm.type_error("A matrix is made of 6 or 16 numbers.")),
        },
    }
}
fn from_array(vm: &mut Vm, c: &Call, i: &'static Interface) -> Res<Value> {
    let v = c.arg(vm, 0);
    let all = vm.list_from(v)?;
    let (m, flat) = of_numbers(vm, &all)?;
    Ok(new_object(vm, i, free(m, flat, i)).into())
}
fn to_array(vm: &mut Vm, c: &Call, kind: &str) -> Res<Value> {
    let (m, _) = this(vm, c)?;
    let list = vm.new_array(m.iter().map(|&n| Value::num(n)).collect());
    vm.root(list.into());
    let (global, key) = (vm.global, vm.intern(kind));
    let ctor = vm.get(global, key)?;
    let Some(ctor) = ctor.as_object() else {
        return Err(vm.type_error("There are no such arrays."));
    };
    vm.construct(ctor, &[list.into()], ctor)
}
fn from_matrix(vm: &mut Vm, c: &Call, i: &'static Interface) -> Res<Value> {
    let v = c.arg(vm, 0);
    let (m, flat) = from_dict(vm, v)?;
    Ok(new_object(vm, i, free(m, flat, i)).into())
}
/// A `DOMMatrixInit`, whose numbers go by two names.
pub fn from_dict(vm: &mut Vm, v: Value) -> Res<(M, bool)> {
    if let Some(x) = vm.host_data::<Matrix>(v) {
        return Ok((x.m, x.flat));
    }
    let mut m = ONE;
    let mut given = [None; 16];
    for a in READ {
        let Some(v) = conv::member(vm, v, a.name)? else {
            continue;
        };
        let n = vm.to_number(v)?;
        let i = a.data as usize;
        let other = |x: f64| x != n && !(x.is_nan() && n.is_nan());
        if given[i].is_some_and(other) {
            return Err(vm.type_error("The two names of a number in the matrix disagree."));
        }
        given[i] = Some(n);
        m[i] = n;
    }
    let flat = in_plane(&m);
    match conv::member(vm, v, "is2D")? {
        Some(v) if vm.truthy(v) && !flat => Err(vm.type_error("The matrix leaves the plane.")),
        Some(v) => Ok((m, vm.truthy(v))),
        None => Ok((m, flat)),
    }
}

const TRANSLATE: u32 = 0;
const SCALE: u32 = 1;
const SCALE_3D: u32 = 2;
const ROTATE: u32 = 3;
const ROTATE_VECTOR: u32 = 4;
const ROTATE_AXIS: u32 = 5;
const SKEW_X: u32 = 6;
const SKEW_Y: u32 = 7;
const MULTIPLY: u32 = 8;
const PRE_MULTIPLY: u32 = 9;
const FLIP_X: u32 = 10;
const FLIP_Y: u32 = 11;
const INVERT: u32 = 12;
/// Along x and y alone, where what is not said of one leaves it as it is.
const SCALE_SIDES: u32 = 13;
/// The matrix changes itself, where the others give a new one.
const ITSELF: u32 = 32;

fn shift(x: f64, y: f64, z: f64) -> M {
    let mut m = ONE;
    (m[12], m[13], m[14]) = (x, y, z);
    m
}
fn change(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (m, flat) = this(vm, c)?;
    let step = c.data & !ITSELF;
    let (m, flat) = match step {
        MULTIPLY | PRE_MULTIPLY => {
            let v = c.arg(vm, 0);
            let (other, plain) = from_dict(vm, v)?;
            let (a, b) = if step == MULTIPLY {
                (m, other)
            } else {
                (other, m)
            };
            (times(&a, &b), flat && plain)
        }
        INVERT => match invert(&m) {
            Some(m) => (m, flat),
            None => ([f64::NAN; 16], false),
        },
        _ => {
            let mut n = [None; 6];
            for (i, n) in n.iter_mut().enumerate() {
                let v = c.arg(vm, i);
                if !v.is_undefined() {
                    *n = Some(vm.to_number(v)?);
                }
            }
            let (by, plain) = made(step, n);
            (times(&m, &by), flat && plain)
        }
    };
    if c.data & ITSELF != 0 {
        return put(vm, c.this, m, flat);
    }
    Ok(new_object(vm, &DOM_MATRIX, free(m, flat, &DOM_MATRIX)).into())
}
/// The matrix a step multiplies by, and whether it stays in the plane. What a
/// missing number means differs from step to step.
fn made(step: u32, n: [Option<f64>; 6]) -> (M, bool) {
    let at = |i: usize| n[i].unwrap_or(0.0);
    let around = |by: M, [x, y, z]: [f64; 3]| {
        let there = times(&shift(x, y, z), &by);
        times(&there, &shift(-x, -y, -z))
    };
    let mut by = ONE;
    let mut flat = true;
    match step {
        TRANSLATE => {
            by = shift(at(0), at(1), at(2));
            flat = at(2) == 0.0;
        }
        SCALE => {
            let (x, z) = (n[0].unwrap_or(1.0), n[2].unwrap_or(1.0));
            (by[0], by[5], by[10]) = (x, n[1].unwrap_or(x), z);
            by = around(by, [at(3), at(4), at(5)]);
            flat = z == 1.0 && at(5) == 0.0;
        }
        SCALE_SIDES => (by[0], by[5]) = (n[0].unwrap_or(1.0), n[1].unwrap_or(1.0)),
        SCALE_3D => {
            let x = n[0].unwrap_or(1.0);
            (by[0], by[5], by[10]) = (x, x, x);
            by = around(by, [at(1), at(2), at(3)]);
            flat = x == 1.0;
        }
        ROTATE => {
            let (x, y, z) = match (n[1], n[2]) {
                (None, None) => (0.0, 0.0, at(0)),
                _ => (at(0), at(1), at(2)),
            };
            flat = x == 0.0 && y == 0.0;
            by = times(&about(0.0, 0.0, 1.0, z), &about(0.0, 1.0, 0.0, y));
            by = times(&by, &about(1.0, 0.0, 0.0, x));
        }
        ROTATE_VECTOR => by = about(0.0, 0.0, 1.0, at(1).atan2(at(0)).to_degrees()),
        ROTATE_AXIS => {
            flat = at(0) == 0.0 && at(1) == 0.0;
            by = about(at(0), at(1), at(2), at(3));
        }
        SKEW_X => by[4] = at(0).to_radians().tan(),
        SKEW_Y => by[1] = at(0).to_radians().tan(),
        FLIP_X => by[0] = -1.0,
        _ => by[5] = -1.0,
    }
    (by, flat)
}

#[cfg(test)]
mod tests {
    use super::{invert, plane, told, ONE};

    #[test]
    fn text_of_a_matrix_holds_only_lengths_that_hang_on_nothing() {
        let at = |t: &str| told(t).map(|(m, flat)| (m[12], m[13], flat));
        assert_eq!(at(""), Some((0.0, 0.0, true)));
        assert_eq!(at(" NONE "), Some((0.0, 0.0, true)));
        assert_eq!(at("translate(1in, 2px)"), Some((96.0, 2.0, true)));
        assert_eq!(at("translate(calc(1px + 2px))"), Some((3.0, 0.0, true)));
        for wrong in [
            " ",
            "inherit",
            "translate(1em)",
            "translate(10%)",
            "none none",
        ] {
            assert_eq!(at(wrong), None, "{wrong}");
        }
    }
    #[test]
    fn a_matrix_of_the_plane_is_turned_back_within_it() {
        let m = plane([2.0, 0.0, 0.0, 4.0, 10.0, 20.0]);
        assert_eq!(invert(&m), Some(plane([0.5, 0.0, 0.0, 0.25, -5.0, -5.0])));
        assert_eq!(invert(&ONE), Some(ONE));
        assert_eq!(invert(&plane([0.0; 6])), None);
    }
}
