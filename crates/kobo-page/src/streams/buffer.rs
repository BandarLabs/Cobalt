//! Work on array buffers and the views of them.

use kobo_js::data::{BufferData, ElemKind, Kind, TypedData};
use kobo_js::{Obj, Res, Value, Vm};

/// A typed array or `DataView` as it was when asked.
#[derive(Clone, Copy)]
pub struct View {
    pub buffer: Obj,
    /// `None` for a `DataView`.
    pub kind: Option<ElemKind>,
    pub offset: usize,
    /// In bytes.
    pub len: usize,
}
impl View {
    pub fn elem(&self) -> usize {
        self.kind.map_or(1, ElemKind::size)
    }
}

pub fn data(vm: &Vm, o: Obj) -> Option<&BufferData> {
    match &vm.heap.head(o).kind {
        Kind::Buffer(b) => Some(b),
        _ => None,
    }
}
pub fn len(vm: &Vm, buffer: Obj) -> usize {
    data(vm, buffer).map_or(0, |b| b.bytes.len())
}
pub fn is_detached(vm: &Vm, buffer: Obj) -> bool {
    data(vm, buffer).is_none_or(|b| b.detached)
}

/// The view behind a value; `None` when it is not one.
pub fn view(vm: &Vm, v: Value) -> Option<View> {
    let o = v.as_object()?;
    let (t, kind) = match &vm.heap.head(o).kind {
        Kind::Typed(t) => (**t, Some(t.kind)),
        Kind::DataView(t) => (**t, None),
        _ => return None,
    };
    let all = len(vm, t.buffer);
    let size = kind.map_or(1, ElemKind::size);
    let len = match t.len {
        Some(n) if t.offset + n * size <= all => n * size,
        Some(_) => 0,
        None => all.saturating_sub(t.offset) / size * size,
    };
    Some(View {
        buffer: t.buffer,
        kind,
        offset: t.offset,
        len,
    })
}
/// `ArrayBufferView` as an argument: neither shared nor resizable.
pub fn plain_view(vm: &mut Vm, v: Value) -> Res<View> {
    let Some(found) = view(vm, v) else {
        return Err(vm.type_error("The value is not of type 'ArrayBufferView'."));
    };
    let b = data(vm, found.buffer);
    if b.is_some_and(|b| b.shared) {
        return Err(vm.type_error("The view is of a shared buffer."));
    }
    if b.is_some_and(|b| b.max.is_some()) {
        return Err(vm.type_error("The view is of a resizable buffer."));
    }
    Ok(found)
}
/// The bytes of a `BufferSource`; `None` when the value is not one.
pub fn source(vm: &mut Vm, v: Value) -> Res<Option<Vec<u8>>> {
    let Some(o) = v.as_object() else {
        return Ok(None);
    };
    let buffer = match view(vm, v) {
        Some(w) => w.buffer,
        None => o,
    };
    let Some(b) = data(vm, buffer) else {
        return Ok(None);
    };
    if b.shared || b.max.is_some() {
        return Err(vm.type_error("The buffer is shared or resizable."));
    }
    Ok(vm.buffer_bytes(o).map(<[u8]>::to_vec))
}

/// Moves the bytes to a new buffer and leaves the old one detached.
pub fn transfer(vm: &mut Vm, buffer: Obj) -> Res<Obj> {
    let b = match &mut vm.heap.obj_mut(buffer).kind {
        Kind::Buffer(b)
            if !b.detached
                && !b.shared
                && !b.immutable
                && !b.non_transferable
                && !b.bytes.is_lent() =>
        {
            b
        }
        _ => return Err(vm.type_error("The buffer cannot be transferred.")),
    };
    b.detached = true;
    let bytes = b.bytes.take();
    let o = vm.new_buffer(bytes);
    vm.root(o.into());
    Ok(o)
}
/// A view of part of a buffer; `len` counts elements.
pub fn make_view(
    vm: &mut Vm,
    kind: Option<ElemKind>,
    buffer: Obj,
    offset: usize,
    len: usize,
) -> Obj {
    let t = Box::new(TypedData {
        buffer,
        kind: kind.unwrap_or(ElemKind::U8),
        offset,
        len: Some(len),
    });
    let o = match kind {
        Some(k) => {
            let proto = vm.typed_protos[k as usize];
            vm.new_with(proto, Kind::Typed(t))
        }
        None => {
            let proto = vm.intr.data_view_proto;
            vm.new_with(proto, Kind::DataView(t))
        }
    };
    vm.root(o.into());
    o
}
pub fn bytes_view(vm: &mut Vm, buffer: Obj, offset: usize, len: usize) -> Obj {
    make_view(vm, Some(ElemKind::U8), buffer, offset, len)
}
pub fn slice(vm: &Vm, buffer: Obj, offset: usize, len: usize) -> Vec<u8> {
    data(vm, buffer).map_or(Vec::new(), |b| b.bytes[offset..offset + len].to_vec())
}
/// Copies between two different buffers.
pub fn copy(vm: &mut Vm, to: Obj, at: usize, from: Obj, offset: usize, len: usize) {
    // The source is taken out for a moment, as both live in one heap.
    let taken = match &mut vm.heap.obj_mut(from).kind {
        Kind::Buffer(b) => std::mem::take(&mut b.bytes),
        _ => return,
    };
    if let Kind::Buffer(b) = &mut vm.heap.obj_mut(to).kind {
        b.bytes[at..at + len].copy_from_slice(&taken[offset..offset + len]);
    }
    if let Kind::Buffer(b) = &mut vm.heap.obj_mut(from).kind {
        b.bytes = taken;
    }
}
