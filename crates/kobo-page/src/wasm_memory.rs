//! Standalone wasm32 linear memory for testing buffer consumers. This opt-in
//! interface provides no module compilation, instantiation or execution.

use crate::conv;
use crate::idl::{construct, illegal_this, Interface, INTERFACE};
use crate::page::page;
use kobo_js::data::{BufferData, HostData, Kind};
use kobo_js::shape::attr;
use kobo_js::{Call, Marker, Obj, Res, Value, Vm};
use std::any::Any;

const PAGE: usize = 65536;
const MAX_PAGES: u32 = 65536;

static MEMORY: Interface = Interface {
    name: "WebAssembly.Memory",
    ..INTERFACE
};

/// The ArrayBuffer owns the one allocation. A view surviving the Memory
/// therefore still sees its bytes, with no separate lifetime or raw pointer.
#[derive(Clone, Copy)]
struct Memory {
    buffer: Obj,
    maximum: Option<u32>,
}
impl HostData for Memory {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        m.object(self.buffer);
    }
}

pub fn install(vm: &mut Vm) {
    let space = vm.new_object();
    vm.root(space.into());
    vm.def_tag(space, "WebAssembly");
    let proto = vm.new_object();
    vm.root(proto.into());
    let ctor = vm.new_class("Memory", 1, make, proto);
    page(vm).add_interface(&MEMORY, proto, ctor);
    vm.def_tag(proto, MEMORY.name);
    let key = vm.intern("buffer");
    vm.def_getter(proto, key, buffer);
    vm.def_fn(proto, "grow", 1, grow);
    vm.def_fn(proto, "type", 0, memory_type);
    vm.def_fn(proto, "toFixedLengthBuffer", 0, fixed);
    vm.def_fn(proto, "toResizableBuffer", 0, resizable);
    vm.def_value(space, "Memory", ctor.into(), attr::HIDDEN);
    vm.def_value(vm.global, "WebAssembly", space.into(), attr::HIDDEN);
}

fn pages(vm: &mut Vm, value: Value) -> Res<u32> {
    Ok(conv::enforce(vm, value, 0.0, f64::from(u32::MAX))? as u32)
}

fn make(vm: &mut Vm, c: &Call) -> Res<Value> {
    if !c.is_construct() {
        return Err(vm.type_error("Constructor Memory requires 'new'"));
    }
    let desc = c.arg(vm, 0);
    if !desc.is_object() {
        return Err(vm.type_error("Memory requires a descriptor"));
    }
    if let Some(address) = conv::member(vm, desc, "address")? {
        if !conv::text(vm, address)?.eq_str("i32") {
            return Err(vm.type_error("Only wasm32 memory is available"));
        }
    }
    let mut size = |name: &str| -> Res<Option<u32>> {
        conv::member(vm, desc, name)?
            .map(|v| pages(vm, v))
            .transpose()
    };
    let initial = size("initial")?;
    let maximum = size("maximum")?;
    let minimum = size("minimum")?;
    let initial = match (initial, minimum) {
        (Some(n), None) | (None, Some(n)) => n,
        _ => return Err(vm.type_error("Specify one initial memory size")),
    };
    if conv::member_bool(vm, desc, "shared", false)? {
        return Err(vm.type_error("Shared WebAssembly memory is not available"));
    }
    let limit = maximum.unwrap_or(MAX_PAGES);
    if initial > limit || limit > MAX_PAGES {
        return Err(vm.range_error("Invalid wasm32 memory limits"));
    }
    let buffer = allocate(vm, None, initial, None)?;
    construct(vm, c, &MEMORY, Memory { buffer, maximum })
}

fn buffer(vm: &mut Vm, c: &Call) -> Res<Value> {
    match vm.host_data::<Memory>(c.this) {
        Some(m) => Ok(m.buffer.into()),
        None => illegal_this(vm),
    }
}

fn memory_type(vm: &mut Vm, c: &Call) -> Res<Value> {
    let Some(&m) = vm.host_data::<Memory>(c.this) else {
        return illegal_this(vm);
    };
    let pages = vm.buffer_bytes(m.buffer).expect("memory buffer").len() / PAGE;
    let desc = vm.new_object();
    vm.root(desc.into());
    vm.def_value(desc, "minimum", Value::from_usize(pages), attr::ALL);
    if let Some(max) = m.maximum {
        vm.def_value(desc, "maximum", Value::from_u32(max), attr::ALL);
    }
    vm.def_value(desc, "shared", false.into(), attr::ALL);
    let address = vm.new_str("i32");
    vm.def_value(desc, "address", address, attr::ALL);
    Ok(desc.into())
}

fn fixed(vm: &mut Vm, c: &Call) -> Res<Value> {
    convert(vm, c.this, false)
}

fn resizable(vm: &mut Vm, c: &Call) -> Res<Value> {
    convert(vm, c.this, true)
}

fn convert(vm: &mut Vm, this: Value, resizable: bool) -> Res<Value> {
    let Some(&m) = vm.host_data::<Memory>(this) else {
        return illegal_this(vm);
    };
    let Kind::Buffer(data) = &vm.heap.head(m.buffer).kind else {
        unreachable!("memory buffer")
    };
    if data.max.is_some() == resizable {
        return Ok(m.buffer.into());
    }
    let count = data.bytes.len() / PAGE;
    let max = if resizable {
        let Some(limit) = m.maximum else {
            return Err(vm.type_error("Resizable memory requires a maximum"));
        };
        let Some(bytes) = (limit as usize).checked_mul(PAGE) else {
            return Err(vm.range_error("The memory maximum exceeds the address space"));
        };
        Some(bytes)
    } else {
        None
    };
    let buffer = allocate(vm, Some(m.buffer), count as u32, max)?;
    vm.host_data_mut::<Memory>(this).expect("checked").buffer = buffer;
    Ok(buffer.into())
}

fn grow(vm: &mut Vm, c: &Call) -> Res<Value> {
    if vm.host_data::<Memory>(c.this).is_none() {
        return illegal_this(vm);
    }
    let by = c.arg(vm, 0);
    let delta = pages(vm, by)?;
    // Conversion can run a script which grows the very same memory.
    let Some(&m) = vm.host_data::<Memory>(c.this) else {
        return illegal_this(vm);
    };
    let old = vm.buffer_bytes(m.buffer).expect("memory buffer").len() / PAGE;
    let Some(next) = (old as u32)
        .checked_add(delta)
        .filter(|&n| n <= m.maximum.unwrap_or(MAX_PAGES))
    else {
        return Err(vm.range_error("The memory cannot grow that far"));
    };
    let Kind::Buffer(data) = &vm.heap.head(m.buffer).kind else {
        unreachable!("memory buffer")
    };
    let buffer = allocate(vm, Some(m.buffer), next, data.max)?;
    vm.host_data_mut::<Memory>(c.this).expect("checked").buffer = buffer;
    Ok(Value::from_usize(old))
}

/// Check limits and reserve the extra bytes *before* detaching a buffer. On
/// failure its identity, views and contents are unchanged. A resizable
/// buffer grows in place. Fixed buffers detach even on zero growth.
fn allocate(vm: &mut Vm, old: Option<Obj>, count: u32, max: Option<usize>) -> Res<Obj> {
    let Some(length) = (count as usize)
        .checked_mul(PAGE)
        .filter(|&n| n <= isize::MAX as usize)
    else {
        return Err(vm.range_error("This memory does not fit in the address space"));
    };
    let capacity = old.map_or(0, |o| match &vm.heap.head(o).kind {
        Kind::Buffer(b) => b.bytes.capacity(),
        _ => unreachable!("memory buffer"),
    });
    vm.reserve(length.saturating_sub(capacity))?;
    let mut fresh = Vec::new();
    let mut in_place = false;
    let bytes = if let Some(o) = old {
        let Kind::Buffer(b) = &mut vm.heap.obj_mut(o).kind else {
            unreachable!("memory buffer")
        };
        in_place = max.is_some() && b.max == max;
        b.bytes.own()
    } else {
        &mut fresh
    };
    if bytes.try_reserve_exact(length - bytes.len()).is_err() {
        return Err(vm.range_error("Could not allocate linear memory"));
    }
    bytes.resize(length, 0);
    let added = bytes.capacity() - capacity;
    if let Some(o) = old.filter(|_| in_place) {
        vm.heap.note(added);
        return Ok(o);
    }
    let bytes = std::mem::take(bytes);
    if let Some(o) = old {
        kobo_js::builtins::typed::detach_buffer(vm, o);
    }
    // The VM already charged the old capacity. Account for the increase in
    // full, just as for a growing ArrayBuffer. GC weighs the actual capacity.
    vm.heap.note(added);
    let data = BufferData {
        bytes: bytes.into(),
        non_transferable: true,
        max,
        growth_unit: PAGE as u32,
        ..BufferData::default()
    };
    let o = vm.new_with(vm.intr.buffer_proto, Kind::Buffer(Box::new(data)));
    vm.root(o.into());
    Ok(o)
}

#[cfg(test)]
mod tests {
    use crate::{net::Offline, LivePage, Options};

    fn test_page() -> LivePage {
        let options = Options {
            heap: 16 << 20,
            ..Options::default()
        };
        let mut p = LivePage::new("https://example.com/", options, Box::new(Offline::new()));
        p.read("<!doctype html><body>");
        p.end();
        p
    }

    #[test]
    fn memory_is_mutable_and_grows_in_zeroed_pages() {
        let mut p = test_page();
        let script = "(() => {
            class M extends WebAssembly.Memory {}
            const m = new M({ initial: 1, maximum: 2 }), b = m.buffer;
            const first = new Uint8Array(b);
            first[0] = 7;
            first[65535] = 8;
            const stable = b === m.buffer && new DataView(m.buffer).getUint8(0) === 7;
            const was = m.grow(1), second = new Uint8Array(m.buffer);
            const after = [m instanceof M, stable, was, first.length, b.byteLength,
                second.length, second[0], second[65535], second[65536], second[131071]];
            const last = m.buffer;
            after.push(m.grow(0), last.byteLength, last !== m.buffer, new Uint8Array(m.buffer)[0]);
            return after.join();
        })()";
        assert_eq!(
            p.eval(script).unwrap(),
            "true,true,1,0,0,131072,7,8,0,0,2,0,true,7"
        );
    }

    #[test]
    fn switching_buffer_kinds_preserves_bytes_and_only_detaches_on_switch() {
        let mut p = test_page();
        let script = "(() => {
            const m = new WebAssembly.Memory({initial:1, maximum:3});
            const initial = m.buffer;
            new Uint8Array(initial)[0] = 42;
            const r = m.toResizableBuffer(), bytes = new Uint8Array(r);
            const rejected = n => { try { r.resize(n) } catch(e) { return e.name } };
            const before = [initial.detached, r === m.toResizableBuffer(),
                rejected(65537), rejected(0), rejected(262144), m.grow(1),
                r === m.buffer, bytes.length, bytes[0], bytes[65536]];
            r.resize(196608);
            const fixed = m.toFixedLengthBuffer();
            return before.concat(m.type().minimum, m.type().maximum, r.detached,
                fixed === m.toFixedLengthBuffer(), new Uint8Array(fixed)[0]).join();
        })()";
        assert_eq!(
            p.eval(script).unwrap(),
            "true,true,RangeError,RangeError,RangeError,1,true,131072,42,0,3,3,true,true,42"
        );
    }

    #[test]
    fn growing_rechecks_the_size_after_argument_conversion() {
        let mut p = test_page();
        let script = "(() => {
            const m = new WebAssembly.Memory({minimum:0, maximum:2});
            const previous = m.grow({valueOf() { m.grow(1); return 1; }});
            return [previous, m.buffer.byteLength].join();
        })()";
        assert_eq!(p.eval(script).unwrap(), "1,131072");
    }

    #[test]
    fn invalid_descriptors_and_budget_failures_do_not_change_memory() {
        let mut p = test_page();
        let script = "(() => {
            const m = new WebAssembly.Memory({initial:1, maximum:2048});
            const b = m.buffer, v = new Uint8Array(b);
            v[0] = 41;
            const error = f => { try { f(); } catch(e) { return e.name; } };
            return [
                error(() => new WebAssembly.Memory({initial:-1})),
                error(() => new WebAssembly.Memory({initial:2,maximum:1})),
                error(() => new WebAssembly.Memory({initial:1,shared:true})),
                error(() => new WebAssembly.Memory({initial:0,address:'i64'})),
                error(() => m.grow(2048)), error(() => m.grow(1024)),
                b === m.buffer, v[0], m.grow(1), typeof WebAssembly.instantiate
            ].join();
        })()";
        assert_eq!(
            p.eval(script).unwrap(),
            "TypeError,RangeError,TypeError,TypeError,RangeError,RangeError,true,41,1,undefined"
        );
    }

    #[test]
    fn buffers_cannot_be_transferred_but_a_copy_can() {
        let mut p = test_page();
        let script = "(() => {
            const b = new WebAssembly.Memory({initial:1}).buffer;
            const errors = [];
            for (const op of ['transfer', 'transferToFixedLength', 'transferToImmutable']) {
                try { b[op](); } catch(e) { errors.push(e.name); }
            }
            try { structuredClone(b, {transfer:[b]}); } catch(e) { errors.push(e.name); }
            new Uint8Array(b)[5] = 91;
            const copy = structuredClone(b);
            return [...errors, b.byteLength, new Uint8Array(copy.transfer())[5]].join();
        })()";
        assert_eq!(
            p.eval(script).unwrap(),
            "TypeError,TypeError,TypeError,DataCloneError,65536,91"
        );
    }

    #[test]
    fn the_buffer_lives_with_its_memory_or_a_view() {
        let mut p = test_page();
        p.eval("var m = new WebAssembly.Memory({initial:1}); new Uint8Array(m.buffer)[0] = 33;")
            .unwrap();
        p.vm.collect_garbage();
        assert_eq!(
            p.eval("var view = new Uint8Array(m.buffer); m = null; view[0]")
                .unwrap(),
            "33"
        );
        p.vm.collect_garbage();
        assert_eq!(p.eval("view[0]").unwrap(), "33");
        let start = p.vm.heap_bytes();
        p.eval("for (let i=0; i<24; ++i) new WebAssembly.Memory({initial:2}); 1")
            .unwrap();
        p.vm.collect_garbage();
        assert!(p.vm.heap_bytes() < start + (1 << 20));
    }
}
