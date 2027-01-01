//! `WebAssembly.Memory`: bytes that a module and scripts both work on.

use super::groups::Group;
use super::{busy, known, wasm};
use crate::conv;
use crate::idl::{construct, illegal_this, new_object, op, plain_data, ro, Interface, INTERFACE};
use crate::page::page;
use kobo_js::data::Lender;
use kobo_js::{Obj, Res, Value, Vm};
use kobo_wasm::wasmi::{Memory, MemoryType};
use kobo_wasm::Room;
use std::rc::Rc;

/// The most that one memory may become. More than that is refused as if the
/// system had none left, which modules are ready for.
pub const MOST: usize = 1 << 30;
const PAGES: f64 = 65_536.0;
/// Counts so much more memory as something that the page keeps, so that it is
/// looked for soon when it is garbage. A module may well have more than a page
/// may keep otherwise, and that alone is not to end it. So it is never counted
/// for more than an eighth of that.
fn charge(vm: &mut Vm, bytes: usize) {
    let p = page(vm);
    let most = p.beside / 8;
    p.charge(bytes.min(most));
    p.part::<super::Wasm>().most_counted = most;
}

/// A memory, and the buffer that scripts have of it.
pub struct Lent {
    memory: Memory,
    room: Rc<Room>,
    buffer: Option<Obj>,
    pub group: Group,
}
impl Lent {
    /// The buffer, by which a script can come to it without its object.
    pub fn seen(&self) -> Option<(Obj, Group)> {
        self.buffer.map(|b| (b, self.group))
    }
    pub fn len(&self) -> usize {
        self.room.len()
    }
    pub fn release(self) {
        self.room.release();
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

pub fn make(vm: &mut Vm, ty: MemoryType, group: Group) -> Option<Memory> {
    let w = wasm(vm);
    let (memory, room) = Room::memory(w.store(), ty, MOST)?;
    let len = room.len();
    w.memories.push(Some(Lent {
        memory,
        room,
        buffer: None,
        group,
    }));
    charge(vm, len);
    Some(memory)
}
/// Sees whether a module has made its memory larger. Then the buffer that
/// scripts had of it is empty, and they are to ask for another one.
pub fn look(vm: &mut Vm) {
    let w = wasm(vm);
    let Some((_, store)) = &w.world else { return };
    let mut gone = Vec::new();
    let mut more = 0;
    for l in w.memories.iter_mut().flatten() {
        let was = l.len();
        if l.room.is_now(l.memory.data_size(store)) {
            gone.extend(l.buffer.take());
            more += l.len().saturating_sub(was);
        }
    }
    if more > 0 {
        charge(vm, more);
    }
    for b in gone {
        kobo_js::builtins::typed::detach_buffer(vm, b);
    }
}
pub fn of(vm: &mut Vm, v: Value) -> Option<(Memory, Group)> {
    let n = vm.host_data::<Place>(v)?.0;
    let l = wasm(vm).memories.get(n)?.as_ref()?;
    Some((l.memory, l.group))
}
/// The object for a memory, the same each time.
pub fn object(vm: &mut Vm, memory: Memory, group: Group) -> Obj {
    let key = format!("{memory:?}");
    if let Some(o) = known(vm, &key, group) {
        return o;
    }
    let of = |l: &Option<Lent>| l.as_ref().is_some_and(|l| format!("{:?}", l.memory) == key);
    let n = wasm(vm).memories.iter().position(of);
    let n = n.unwrap_or(usize::MAX);
    let o = new_object(vm, &MEMORY, Place(n));
    wasm(vm).objects.insert(key, (o, group));
    o
}
/// The size that a dictionary asks for, and the most.
pub fn sizes<T: Copy + Ord>(
    vm: &mut Vm,
    v: Value,
    convert: impl Fn(&mut Vm, Value) -> Res<T>,
) -> Res<(T, Option<T>)> {
    if !v.is_object() {
        return Err(vm.type_error("The argument is to be an object with the size"));
    }
    let mut size = |name: &str| -> Res<Option<T>> {
        let v = conv::member(vm, v, name)?;
        v.map(|v| convert(vm, v)).transpose()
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
        let (first, most) = sizes(vm, v, |vm, n| {
            conv::enforce(vm, n, 0.0, PAGES).map(|n| n as u32)
        })?;
        if conv::member_bool(vm, v, "shared", false)? {
            return Err(vm.type_error("Memory that threads share is not there"));
        }
        busy(vm, |vm| {
            let group = wasm(vm).groups.another();
            let made = make(vm, MemoryType::new(first, most), group);
            let Some(memory) = made else {
                return Err(vm.range_error("There is not enough memory"));
            };
            let n = wasm(vm).memories.len() - 1;
            let o = construct(vm, c, &MEMORY, Place(n))?;
            if let Some(o) = o.as_object() {
                let key = format!("{memory:?}");
                wasm(vm).objects.insert(key, (o, group));
            }
            Ok(o)
        })
    })),
    attrs: &[ro("buffer", |vm, c| {
        let Some(n) = vm.host_data::<Place>(c.this).map(|p| p.0) else {
            return illegal_this(vm);
        };
        let Some(Some(l)) = wasm(vm).memories.get(n) else {
            return illegal_this(vm);
        };
        if let Some(b) = l.buffer {
            return Ok(b.into());
        }
        let bytes = Bytes(l.room.clone());
        let b = vm.new_lent_buffer(Box::new(bytes));
        vm.root(b.into());
        if let Some(l) = &mut wasm(vm).memories[n] {
            l.buffer = Some(b);
        }
        Ok(b.into())
    })],
    methods: &[op("grow", 1, |vm, c| {
        let Some((memory, _)) = of(vm, c.this) else {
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
            let mut all = wasm(vm).memories.iter_mut().flatten();
            let l = all.find(|l| key(l));
            if let Some(b) = l.and_then(|l| l.buffer.take()) {
                kobo_js::builtins::typed::detach_buffer(vm, b);
            }
        }
        look(vm);
        Ok(Value::num(was as f64))
    })],
    ..INTERFACE
};
