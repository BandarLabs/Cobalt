//! `DOMRectReadOnly` and `DOMRect`: plain numbers that scripts pass around.

use crate::conv;
use crate::idl::{illegal_this, op, ro, rw, Interface, INTERFACE};
use crate::page::page;
use kobo_js::data::{HostData, Kind};
use kobo_js::{Call, Marker, Res, Value, Vm};
use std::any::Any;

/// A rectangle in CSS pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}
impl Rect {
    pub fn new(x: f64, y: f64, width: f64, height: f64) -> Rect {
        Rect {
            x,
            y,
            width,
            height,
        }
    }
    pub fn area(&self) -> f64 {
        self.width * self.height
    }
    /// What two rectangles share. When they only touch, that is a line or a
    /// point.
    pub fn shared(&self, other: &Rect) -> Option<Rect> {
        let (left, top) = (self.x.max(other.x), self.y.max(other.y));
        let right = (self.x + self.width).min(other.x + other.width);
        let bottom = (self.y + self.height).min(other.y + other.height);
        (left <= right && top <= bottom).then(|| Rect::new(left, top, right - left, bottom - top))
    }
    pub fn moved(&self, x: f64, y: f64) -> Rect {
        Rect::new(self.x + x, self.y + y, self.width, self.height)
    }
    /// Moved out by so much at the top, the right, the bottom and the left.
    pub fn grown(&self, by: [f64; 4]) -> Rect {
        Rect {
            x: self.x - by[3],
            y: self.y - by[0],
            // Shares that take away all of it may come to a little more than
            // that.
            width: dusted(self.width + by[1] + by[3]),
            height: dusted(self.height + by[0] + by[2]),
        }
    }
}

/// A length that is less than nothing by no more than what is lost in sums.
fn dusted(x: f64) -> f64 {
    if (-0.01..0.0).contains(&x) {
        0.0
    } else {
        x
    }
}
/// The rectangle, which of the two it is, and the attribute of a drawing that
/// it stands for, which changes along. That is `false` for one that drawings are
/// asked for and that stands for nothing.
struct RectObject(Rect, &'static Interface, Value);
impl HostData for RectObject {
    fn trace(&self, m: &mut Marker) {
        m.value(self.2);
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

pub static DOM_RECT_READ_ONLY: Interface = Interface {
    name: "DOMRectReadOnly",
    make: Some((0, make_read_only)),
    attrs: &[
        ro("x", get).with(0),
        ro("y", get).with(1),
        ro("width", get).with(2),
        ro("height", get).with(3),
        ro("top", get).with(4),
        ro("right", get).with(5),
        ro("bottom", get).with(6),
        ro("left", get).with(7),
    ],
    methods: &[op("toJSON", 0, to_json)],
    statics: &[op("fromRect", 0, from_rect).with(0)],
    ..INTERFACE
};
pub static DOM_RECT: Interface = Interface {
    name: "DOMRect",
    parent: Some(&DOM_RECT_READ_ONLY),
    make: Some((0, make)),
    attrs: &[
        rw("x", get, set).with(0),
        rw("y", get, set).with(1),
        rw("width", get, set).with(2),
        rw("height", get, set).with(3),
    ],
    statics: &[op("fromRect", 0, from_rect).with(1)],
    ..INTERFACE
};

pub fn install(vm: &mut Vm) {
    crate::idl::install(vm, &DOM_RECT);
}

/// An object for a rectangle that scripts cannot change.
pub fn read_only(vm: &mut Vm, r: Rect) -> Value {
    let proto = crate::idl::install(vm, &DOM_RECT_READ_ONLY);
    vm.new_with(
        proto,
        Kind::host(RectObject(r, &DOM_RECT_READ_ONLY, Value::UNDEFINED)),
    )
    .into()
}
/// An object for a rectangle that is the script's own.
pub fn object(vm: &mut Vm, r: Rect) -> Value {
    let proto = crate::idl::install(vm, &DOM_RECT);
    vm.new_with(
        proto,
        Kind::host(RectObject(r, &DOM_RECT, Value::UNDEFINED)),
    )
    .into()
}
/// The same for one that an attribute of a drawing holds.
pub fn object_of(vm: &mut Vm, r: Rect, of: Value) -> Value {
    let proto = crate::idl::install(vm, &DOM_RECT);
    vm.new_with(proto, Kind::host(RectObject(r, &DOM_RECT, of)))
        .into()
}
/// The same for one that a script asks a drawing for. Its numbers are never
/// without end.
pub fn drawn(vm: &mut Vm, r: Rect) -> Value {
    object_of(vm, r, Value::FALSE)
}
/// Gives it other numbers without anybody being told.
pub fn renew(vm: &mut Vm, v: Value, r: Rect) {
    if let Some(o) = vm.host_data_mut::<RectObject>(v) {
        o.0 = r;
    }
}
/// Which of the two it is, and its place and size.
pub fn numbers(vm: &Vm, v: Value) -> Option<(&'static Interface, Vec<f64>)> {
    let RectObject(r, is, _) = vm.host_data::<RectObject>(v)?;
    Some((is, vec![r.x, r.y, r.width, r.height]))
}
/// A `DOMRectInit`.
pub fn from_dict(vm: &mut Vm, v: Value) -> Res<Rect> {
    let mut n = [0.0; 4];
    // The members of a dictionary are read in the order of their names.
    for (i, name) in [(3, "height"), (2, "width"), (0, "x"), (1, "y")] {
        if let Some(v) = conv::member(vm, v, name)? {
            n[i] = vm.to_number(v)?;
        }
    }
    Ok(Rect::new(n[0], n[1], n[2], n[3]))
}

fn make_read_only(vm: &mut Vm, c: &Call) -> Res<Value> {
    construct(vm, c, &DOM_RECT_READ_ONLY)
}
fn make(vm: &mut Vm, c: &Call) -> Res<Value> {
    construct(vm, c, &DOM_RECT)
}
fn construct(vm: &mut Vm, c: &Call, i: &'static Interface) -> Res<Value> {
    if !c.is_construct() {
        return Err(vm.type_error(&format!("Constructor {} requires 'new'", i.name)));
    }
    let mut n = [0.0; 4];
    for (at, n) in n.iter_mut().enumerate() {
        let v = c.arg(vm, at);
        if !v.is_undefined() {
            *n = vm.to_number(v)?;
        }
    }
    let r = Rect::new(n[0], n[1], n[2], n[3]);
    let proto = page(vm).proto_for(c, i).resolve(vm)?;
    let o = vm.new_with(proto, Kind::host(RectObject(r, i, Value::UNDEFINED)));
    Ok(o.into())
}
fn from_rect(vm: &mut Vm, c: &Call) -> Res<Value> {
    let v = c.arg(vm, 0);
    let r = from_dict(vm, v)?;
    if c.data == 0 {
        return Ok(read_only(vm, r));
    }
    let proto = crate::idl::install(vm, &DOM_RECT);
    let o = vm.new_with(
        proto,
        Kind::host(RectObject(r, &DOM_RECT, Value::UNDEFINED)),
    );
    Ok(o.into())
}

fn this(vm: &mut Vm, c: &Call) -> Res<Rect> {
    match vm.host_data::<RectObject>(c.this) {
        Some(r) => Ok(r.0),
        None => illegal_this(vm),
    }
}
/// The lesser of two, or no number if either is none.
fn low(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        return f64::NAN;
    }
    a.min(b)
}
fn side(r: &Rect, what: u32) -> f64 {
    match what {
        0 => r.x,
        1 => r.y,
        2 => r.width,
        3 => r.height,
        4 => low(r.y, r.y + r.height),
        5 => -low(-r.x, -(r.x + r.width)),
        6 => -low(-r.y, -(r.y + r.height)),
        _ => low(r.x, r.x + r.width),
    }
}
fn get(vm: &mut Vm, c: &Call) -> Res<Value> {
    let r = this(vm, c)?;
    Ok(Value::num(side(&r, c.data)))
}
fn set(vm: &mut Vm, c: &Call) -> Res<Value> {
    this(vm, c)?;
    let v = c.arg(vm, 0);
    let of = vm.host_data::<RectObject>(c.this).map(|r| r.2);
    let n = match of.is_some_and(|of| !of.is_undefined()) {
        true => conv::double(vm, v)?,
        false => vm.to_number(v)?,
    };
    if let Some(&RectObject(mut r, _, of)) = vm.host_data::<RectObject>(c.this) {
        match c.data {
            0 => r.x = n,
            1 => r.y = n,
            2 => r.width = n,
            _ => r.height = n,
        }
        if !of.is_undefined() && of != Value::FALSE {
            crate::svg::frame_changed(vm, of, r)?;
        }
        renew(vm, c.this, r);
    }
    Ok(Value::UNDEFINED)
}
fn to_json(vm: &mut Vm, c: &Call) -> Res<Value> {
    let r = this(vm, c)?;
    let names = [
        "x", "y", "width", "height", "top", "right", "bottom", "left",
    ];
    let mut members = [("", Value::UNDEFINED); 8];
    for (i, name) in names.into_iter().enumerate() {
        members[i] = (name, Value::num(side(&r, i as u32)));
    }
    Ok(conv::dict(vm, &members).into())
}
