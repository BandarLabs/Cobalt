//! `CountQueuingStrategy` and `ByteLengthQueuingStrategy`, and queues measured
//! by what a strategy says.

use super::{hold, is, of};
use crate::conv;
use crate::idl::{need, ro, Interface, INTERFACE};
use crate::page::{page, Part};
use kobo_js::data::Kind;
use kobo_js::{Call, Marker, Obj, Res, Value, Vm};
use std::any::Any;
use std::collections::VecDeque;

struct Strategy<const BYTES: bool>(f64);
super::host_data!(Strategy<true>, |_s, _m| {});
super::host_data!(Strategy<false>, |_s, _m| {});

/// The two `size` functions, of which there is one each for a window.
#[derive(Default)]
struct Sizes([Option<Obj>; 2]);
impl Part for Sizes {
    fn per_window() -> bool {
        true
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        self.0.iter().flatten().for_each(|&o| m.object(o));
    }
}

static COUNT: Interface = Interface {
    name: "CountQueuingStrategy",
    make: Some((1, |vm, c| make(vm, c, false))),
    attrs: &[
        ro("highWaterMark", high_water_mark::<false>),
        ro("size", size::<false>),
    ],
    ..INTERFACE
};
static BYTE_LENGTH: Interface = Interface {
    name: "ByteLengthQueuingStrategy",
    make: Some((1, |vm, c| make(vm, c, true))),
    attrs: &[
        ro("highWaterMark", high_water_mark::<true>),
        ro("size", size::<true>),
    ],
    ..INTERFACE
};

pub fn install(vm: &mut Vm) {
    crate::idl::install(vm, &COUNT);
    crate::idl::install(vm, &BYTE_LENGTH);
}

fn make(vm: &mut Vm, c: &Call, bytes: bool) -> Res<Value> {
    if !c.is_construct() {
        return Err(vm.type_error("This constructor requires 'new'"));
    }
    need(vm, c, 1)?;
    let init = c.arg(vm, 0);
    let Some(mark) = conv::member(vm, init, "highWaterMark")? else {
        return Err(vm.type_error("'highWaterMark' is required."));
    };
    let mark = vm.to_number(mark)?;
    let interface = if bytes { &BYTE_LENGTH } else { &COUNT };
    let proto = page(vm).proto_for(c, interface).resolve(vm)?;
    let kind = if bytes {
        Kind::host(Strategy::<true>(mark))
    } else {
        Kind::host(Strategy::<false>(mark))
    };
    Ok(vm.new_with(proto, kind).into())
}
fn high_water_mark<const BYTES: bool>(vm: &mut Vm, c: &Call) -> Res<Value>
where
    Strategy<BYTES>: 'static,
{
    match is::<Strategy<BYTES>>(vm, c.this) {
        Some(o) => Ok(Value::num(of::<Strategy<BYTES>>(vm, o).0)),
        None => crate::idl::illegal_this(vm),
    }
}
fn size<const BYTES: bool>(vm: &mut Vm, c: &Call) -> Res<Value>
where
    Strategy<BYTES>: 'static,
{
    if is::<Strategy<BYTES>>(vm, c.this).is_none() {
        return crate::idl::illegal_this(vm);
    }
    if let Some(f) = page(vm).part::<Sizes>().0[usize::from(BYTES)] {
        return Ok(f.into());
    }
    let name = vm.intern("size");
    let f = if BYTES {
        vm.new_native(name, 1, |vm, c| {
            let v = c.arg(vm, 0);
            let key = vm.intern("byteLength");
            vm.get_v(v, key)
        })
    } else {
        vm.new_native(name, 0, |_, _| Ok(Value::int(1)))
    };
    page(vm).part::<Sizes>().0[usize::from(BYTES)] = Some(f);
    Ok(f.into())
}

/// `QueuingStrategy` as a constructor's argument.
#[derive(Clone, Copy)]
pub struct Given {
    mark: Option<f64>,
    /// A function, or undefined to count every chunk as one.
    pub size: Value,
}
impl Given {
    pub fn read(vm: &mut Vm, v: Value) -> Res<Given> {
        let mark = match conv::member(vm, v, "highWaterMark")? {
            Some(n) => Some(vm.to_number(n)?),
            None => None,
        };
        let size = super::function_member(vm, v, "size")?;
        Ok(Given { mark, size })
    }
    pub fn mark(&self, vm: &mut Vm, missing: f64) -> Res<f64> {
        match self.mark {
            None => Ok(missing),
            Some(n) if n.is_nan() || n < 0.0 => {
                Err(vm.range_error("'highWaterMark' must be zero or more."))
            }
            Some(n) => Ok(n),
        }
    }
}

/// A queue of chunks that knows how much is in it.
#[derive(Default)]
pub struct Queue {
    items: VecDeque<(Value, f64)>,
    pub total: f64,
}
impl Queue {
    pub fn trace(&self, m: &mut Marker) {
        self.items.iter().for_each(|x| m.value(x.0));
    }
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
    pub fn peek(&self) -> Option<Value> {
        self.items.front().map(|x| x.0)
    }
    pub fn push(&mut self, v: Value, size: f64) {
        self.items.push_back((v, size));
        self.total += size;
    }
    pub fn pop(&mut self) -> Option<Value> {
        let (v, size) = self.items.pop_front()?;
        // Sums of fractions can come out a little below nothing.
        self.total = (self.total - size).max(0.0);
        Some(v)
    }
    pub fn clear(&mut self) {
        self.items.clear();
        self.total = 0.0;
    }
}
/// How large a strategy says a chunk is. `Err` in the inner result carries
/// what was thrown.
pub fn measure(vm: &mut Vm, size: Value, chunk: Value) -> Res<Result<f64, Value>> {
    if size.is_undefined() {
        return Ok(Ok(1.0));
    }
    let r = vm
        .call(size, Value::UNDEFINED, &[chunk])
        .and_then(|v| vm.to_number(v));
    super::caught(r)
}
/// Checks a size before a chunk is put in a queue with it.
pub fn check_size(vm: &mut Vm, n: f64) -> Result<f64, Value> {
    if n.is_finite() && n >= 0.0 {
        return Ok(n);
    }
    let kobo_js::Throw(e) = vm.range_error("The size of a chunk must be a finite number.");
    vm.root(e);
    Err(e)
}

/// Used where a value must stand for "nothing more comes" in a [`Queue`].
struct End;
super::host_data!(End, |_s, _m| {});
pub fn end_mark(vm: &mut Vm) -> Value {
    hold(vm, End).into()
}
pub fn is_end_mark(vm: &Vm, v: Value) -> bool {
    is::<End>(vm, v).is_some()
}
