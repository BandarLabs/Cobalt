//! `WebAssembly.Memory`: bytes that a module and scripts both work on.

use super::wasm;
use crate::conv;
use crate::idl::{construct, illegal_this, new_object, op, plain_data, ro, Interface, INTERFACE};
use kobo_js::data::Lender;
use kobo_js::{Marker, Obj, Res, Value, Vm};
use kobo_wasm::wasmi::{Memory, MemoryType};
use kobo_wasm::Room;
use std::rc::Rc;

/// The most that one memory may become. More than that is refused as if the
/// system had none left, which modules are ready for.
const MOST: usize = 1 << 30;
const PAGES: f64 = 65_536.0;

/// A memory, and the buffer that scripts have of it.
pub struct Lent {
    memory: Memory,
    room: Rc<Room>,
    buffer: Option<Obj>,
}
impl Lent {
    pub fn trace(&self, m: &mut Marker) {
        self.buffer.iter().for_each(|b| m.object(*b));
    }
}
struct Bytes(Rc<Room>);
impl Lender for Bytes {
    fn bytes(&self) -> &[u8] {
        self.0.bytes()
    }
    fn bytes_mut(&mut self) -> &mut [u8] {
        self.0.bytes_mut()
    }
}
/// Its place among all memories.
struct Place(usize);
plain_data!(Place);

pub fn make(vm: &mut Vm, ty: MemoryType) -> Option<Memory> {
    let w = wasm(vm);
    let (memory, room) = Room::memory(w.store(), ty, MOST)?;
    w.memories.push(Lent {
        memory,
        room,
        buffer: None,
    });
    Some(memory)
}
/// Sees whether a module has made its memory larger. Then the buffer that
/// scripts had of it is empty, and they are to ask for another one.
pub fn look(vm: &mut Vm) {
    let w = wasm(vm);
    let Some((_, store)) = &w.world else { return };
    let mut gone = Vec::new();
    for l in &mut w.memories {
        if l.room.is_now(l.memory.data_size(store)) {
            gone.extend(l.buffer.take());
        }
    }
    for b in gone {
        kobo_js::builtins::typed::detach_buffer(vm, b);
    }
}
pub fn of(vm: &mut Vm, v: Value) -> Option<Memory> {
    let n = vm.host_data::<Place>(v)?.0;
    wasm(vm).memories.get(n).map(|l| l.memory)
}
/// The object for a memory, the same each time.
pub fn object(vm: &mut Vm, memory: Memory) -> Obj {
    let key = format!("{memory:?}");
    let w = wasm(vm);
    if let Some(&o) = w.objects.get(&key) {
        return o;
    }
    let of = |l: &Lent| format!("{:?}", l.memory) == key;
    let n = w.memories.iter().position(of).unwrap_or(usize::MAX);
    let o = new_object(vm, &MEMORY, Place(n));
    wasm(vm).objects.insert(key, o);
    o
}
/// The size that a dictionary asks for, and the most.
pub fn sizes(vm: &mut Vm, v: Value, most: f64) -> Res<(u32, Option<u32>)> {
    if !v.is_object() {
        return Err(vm.type_error("The argument is to be an object with the size"));
    }
    let mut size = |name: &str| -> Res<Option<u32>> {
        let v = conv::member(vm, v, name)?;
        v.map(|v| conv::enforce(vm, v, 0.0, most).map(|n| n as u32))
            .transpose()
    };
    let (first, least) = (size("initial")?, size("minimum")?);
    let max = size("maximum")?;
    let Some(first) = first.or(least) else {
        return Err(vm.type_error("Property 'initial' is required"));
    };
    if max.is_some_and(|m| m < first) {
        return Err(vm.range_error("The maximum is less than the initial size"));
    }
    Ok((first, max))
}

pub static MEMORY: Interface = Interface {
    name: "WebAssembly.Memory",
    make: Some((1, |vm, c| {
        if !c.is_construct() {
            return Err(vm.type_error("Constructor Memory requires 'new'"));
        }
        let v = c.arg(vm, 0);
        let (first, most) = sizes(vm, v, PAGES)?;
        if conv::member_bool(vm, v, "shared", false)? {
            return Err(vm.type_error("Memory that threads share is not there"));
        }
        let made = make(vm, MemoryType::new(first, most));
        let Some(memory) = made else {
            return Err(vm.range_error("There is not enough memory"));
        };
        let n = wasm(vm).memories.len() - 1;
        let o = construct(vm, c, &MEMORY, Place(n))?;
        if let Some(o) = o.as_object() {
            wasm(vm).objects.insert(format!("{memory:?}"), o);
        }
        Ok(o)
    })),
    attrs: &[ro("buffer", |vm, c| {
        let Some(n) = vm.host_data::<Place>(c.this).map(|p| p.0) else {
            return illegal_this(vm);
        };
        let Some(l) = wasm(vm).memories.get(n) else {
            return illegal_this(vm);
        };
        if let Some(b) = l.buffer {
            return Ok(b.into());
        }
        let bytes = Bytes(l.room.clone());
        let b = vm.new_lent_buffer(Box::new(bytes));
        vm.root(b.into());
        wasm(vm).memories[n].buffer = Some(b);
        Ok(b.into())
    })],
    methods: &[op("grow", 1, |vm, c| {
        let Some(memory) = of(vm, c.this) else {
            return illegal_this(vm);
        };
        let by = c.arg(vm, 0);
        let by = conv::enforce(vm, by, 0.0, f64::from(u32::MAX))?;
        let store = wasm(vm).store();
        let _ = store.set_fuel(u64::MAX / 2);
        let Ok(was) = memory.grow(&mut *store, by as u64) else {
            return Err(vm.range_error("The memory cannot become that large"));
        };
        if by == 0.0 {
            // It is another buffer afterwards even if nothing was added.
            let key = |l: &Lent| format!("{:?}", l.memory) == format!("{memory:?}");
            let l = wasm(vm).memories.iter_mut().find(|l| key(l));
            if let Some(b) = l.and_then(|l| l.buffer.take()) {
                kobo_js::builtins::typed::detach_buffer(vm, b);
            }
        }
        look(vm);
        Ok(Value::num(was as f64))
    })],
    ..INTERFACE
};
