//! `ArrayBuffer`, `SharedArrayBuffer`, typed arrays, `DataView`, `Atomics`,
//! and the base64 and hex methods of `Uint8Array`.
//!
//! A view never remembers how long it is: a resizable buffer can shrink
//! during any conversion a script takes part in, so every access works out
//! the view's bytes afresh from the buffer as it is ([`span`]). That is two
//! comparisons, and it makes a stale length impossible.

mod array;
mod atomics;
mod base64;
mod buffer;
mod codec;
mod view;

use crate::bigint::BigInt;
use crate::data::{BufferData, ElemKind, Kind, TypedData};
use crate::heap::{Heap, Object};
use crate::value::{Obj, Res, Value};
use crate::vm::{Call, NativeFn, Vm};
use codec::shift;

pub use buffer::detach_buffer;

/// The largest buffer: sizes and offsets then always fit in a machine word,
/// with room to add two of them.
const MAX_BYTES: usize = (i32::MAX as usize) << if usize::BITS > 32 { 2 } else { 0 };

pub(crate) fn init(vm: &mut Vm) {
    buffer::init(vm);
    array::init(vm);
    view::init(vm);
    atomics::init(vm);
    base64::init(vm);
}

/// Gives a constructor the number it finds in [`Call::data`].
fn set_data(vm: &mut Vm, f: Obj, n: u32) {
    if let Kind::Native { data, .. } = &mut vm.heap.obj_mut(f).kind {
        *data = n;
    }
}
/// A constructor on the global object that shares its code with others.
fn class(vm: &mut Vm, name: &str, length: u8, run: NativeFn, proto: Obj, data: u32) -> Obj {
    let f = vm.def_class(name, length, run, proto);
    set_data(vm, f, data);
    f
}
/// The getter behind every `Symbol.species` here.
fn species_this(_: &mut Vm, c: &Call) -> Res<Value> {
    Ok(c.this)
}

/// The bytes a view covers now, whole elements only: from, to. `None` when
/// the buffer is detached or no longer reaches that far.
#[inline(always)]
fn span(b: &BufferData, t: &TypedData) -> Option<(usize, usize)> {
    let all = b.bytes.len();
    let end = match t.len {
        // The sum was in range when the view was made, so it cannot wrap.
        Some(n) => t.offset + (n << shift(t.kind)),
        None => {
            let rest = all.checked_sub(t.offset)?;
            t.offset + (rest >> shift(t.kind) << shift(t.kind))
        }
    };
    (end <= all && !b.detached).then_some((t.offset, end))
}

/// Where element `i` of a view is, for a place that expects this kind of
/// view. Nothing when it is another one, or anything is out of the ordinary.
#[inline(always)]
fn place<const KIND: u8>(ob: &Object, i: usize) -> Option<(Obj, usize)> {
    let Kind::Typed(t) = &ob.kind else {
        return None;
    };
    let kind = const { ElemKind::ALL[KIND as usize] };
    if t.kind as u8 != KIND || i >= t.len? {
        return None;
    }
    Some((t.buffer, t.offset + (i << shift(kind))))
}
#[inline(always)]
pub(crate) fn quick_get<const KIND: u8>(heap: &Heap, ob: &Object, i: usize) -> Option<Value> {
    let kind = const { ElemKind::ALL[KIND as usize] };
    let (buffer, at) = place::<KIND>(ob, i)?;
    let Kind::Buffer(b) = &heap.head(buffer).kind else {
        return None;
    };
    // A buffer that has shrunk takes a view away as a whole.
    if b.max.is_some() {
        return None;
    }
    let d = b.bytes.get(at..at + (1 << shift(kind)))?;
    Some(codec::read_value(kind, d))
}
/// Writes a number to element `i`. False when that has to be done another way.
#[inline(always)]
pub(crate) fn quick_put<const KIND: u8>(heap: &mut Heap, o: Value, i: usize, v: Value) -> bool {
    let kind = const { ElemKind::ALL[KIND as usize] };
    let Some((buffer, at)) = heap
        .at(o.object_place())
        .and_then(|ob| place::<KIND>(ob.head, i))
    else {
        return false;
    };
    let Kind::Buffer(b) = &mut heap.obj_mut(buffer).kind else {
        return false;
    };
    if b.max.is_some() || b.immutable {
        return false;
    }
    let Some(d) = b.bytes.get_mut(at..at + (1 << shift(kind))) else {
        return false;
    };
    if let Some(n) = v.as_int() {
        codec::write_int(kind, d, n);
    } else if let Some(n) = v.as_num() {
        codec::write_num(kind, d, n);
    } else {
        return false;
    }
    true
}

impl Vm {
    /// Views always point at a buffer; nothing else is ever put there.
    #[inline(always)]
    fn buf(&self, o: Obj) -> &BufferData {
        match &self.heap.head(o).kind {
            Kind::Buffer(b) => match b.of {
                None => b,
                Some(of) => self.memory_behind(of),
            },
            _ => unreachable!("a view without a buffer"),
        }
    }
    #[cold]
    fn memory_behind(&self, of: Obj) -> &BufferData {
        match &self.heap.head(of).kind {
            Kind::Buffer(b) => b,
            _ => unreachable!("memory that is no buffer"),
        }
    }
    /// The buffer that has the bytes of this one: itself, but for one that shows
    /// the memory of another.
    #[inline(always)]
    pub fn memory_of(&self, o: Obj) -> Obj {
        match &self.heap.head(o).kind {
            Kind::Buffer(b) => b.of.unwrap_or(o),
            _ => o,
        }
    }
    /// What there is to know of a buffer, with the bytes that it shows.
    pub fn buffer_data(&self, o: Obj) -> Option<&BufferData> {
        matches!(&self.heap.head(o).kind, Kind::Buffer(_)).then(|| self.buf(o))
    }
    /// Another `SharedArrayBuffer` over the same memory, for the running realm:
    /// what a message leads to that carries one.
    pub fn show_shared(&mut self, o: Obj) -> Option<Obj> {
        let of = self.memory_of(o);
        let max = match &self.heap.head(of).kind {
            Kind::Buffer(b) if b.shared => b.max,
            _ => return None,
        };
        let data = BufferData {
            max,
            shared: true,
            of: Some(of),
            ..BufferData::default()
        };
        self.root(of.into());
        Some(self.make_buffer(self.intr.shared_buffer_proto, data))
    }
    #[inline(always)]
    fn buf_mut(&mut self, o: Obj) -> &mut BufferData {
        let o = self.memory_of(o);
        match &mut self.heap.obj_mut(o).kind {
            Kind::Buffer(b) => b,
            _ => unreachable!("a view without a buffer"),
        }
    }
    /// How many elements a view has now.
    #[inline]
    fn view_len(&self, t: &TypedData) -> Option<usize> {
        span(self.buf(t.buffer), t).map(|(from, to)| (to - from) >> shift(t.kind))
    }
    /// The bytes a view covers; none when it is out of bounds.
    #[inline]
    fn view_bytes(&self, t: &TypedData) -> &[u8] {
        let b = self.buf(t.buffer);
        span(b, t).map_or(&[], |(from, to)| &b.bytes[from..to])
    }
    /// The same for writing; none for an immutable buffer either.
    #[inline]
    fn view_bytes_mut(&mut self, t: &TypedData) -> &mut [u8] {
        let b = self.buf_mut(t.buffer);
        if b.immutable {
            return &mut [];
        }
        match span(b, t) {
            Some((from, to)) => &mut b.bytes[from..to],
            None => &mut [],
        }
    }

    #[inline]
    pub fn is_typed(&self, o: Obj) -> bool {
        matches!(self.heap.obj(o).kind, Kind::Typed(_))
    }
    /// What a typed array looks at and how, if `o` is one.
    #[inline]
    pub fn typed_data(&self, o: Obj) -> Option<TypedData> {
        match &self.heap.head(o).kind {
            Kind::Typed(t) => Some(**t),
            _ => None,
        }
    }
    /// A typed array's length; `None` when it is detached or out of bounds
    /// (or no typed array).
    #[inline]
    pub fn typed_len(&self, o: Obj) -> Option<usize> {
        match &self.heap.head(o).kind {
            Kind::Typed(t) => self.view_len(t),
            _ => None,
        }
    }
    /// Whether the elements can never change: assignments then fail, and
    /// `getOwnPropertyDescriptor` says so.
    #[inline]
    pub fn typed_immutable(&self, o: Obj) -> bool {
        match &self.heap.head(o).kind {
            Kind::Typed(t) => self.buf(t.buffer).immutable,
            _ => false,
        }
    }
    /// Element `i`, or `None` outside the array.
    #[inline]
    pub fn typed_get(&mut self, o: Obj, i: usize) -> Option<Value> {
        let Kind::Typed(t) = &self.heap.head(o).kind else {
            return None;
        };
        let kind = t.kind;
        let b = self.buf(t.buffer);
        let (from, to) = span(b, t)?;
        // Compared before shifting, which could wrap for a huge index.
        if i >= (to - from) >> shift(kind) {
            return None;
        }
        let d = &b.bytes[from + (i << shift(kind))..];
        if kind.is_big() {
            let raw = codec::take(d);
            return Some(self.big_value(kind, raw));
        }
        Some(codec::read_value(kind, d))
    }
    #[inline(never)]
    fn big_value(&mut self, kind: ElemKind, raw: [u8; 8]) -> Value {
        let n = if kind == ElemKind::I64 {
            BigInt::from_i64(i64::from_le_bytes(raw))
        } else {
            BigInt::from_u64(u64::from_le_bytes(raw))
        };
        self.new_big(n)
    }
    /// The value of one element's bytes, of any kind.
    fn elem_value(&mut self, kind: ElemKind, raw: [u8; 8]) -> Value {
        if kind.is_big() {
            self.big_value(kind, raw)
        } else {
            codec::read_value(kind, &raw)
        }
    }

    /// Where element `i` is written, unless there is no such element or it
    /// can not be written.
    #[inline(always)]
    fn elem_mut(&mut self, t: &TypedData, i: usize) -> Option<&mut [u8]> {
        let b = self.buf_mut(t.buffer);
        let (from, to) = span(b, t)?;
        if i >= (to - from) >> shift(t.kind) || b.immutable {
            return None;
        }
        Some(&mut b.bytes[from + (i << shift(t.kind))..])
    }
    /// `[[Set]]` for an index known to be a whole number. The value is
    /// converted first, and then an index outside the array, or one that the
    /// conversion put there, is ignored. The answer is false, and nothing is
    /// converted, only when the buffer is immutable: strict code then throws.
    #[inline]
    pub fn typed_put(&mut self, o: Obj, i: usize, v: Value) -> Res<bool> {
        let Kind::Typed(t) = &self.heap.head(o).kind else {
            return Ok(true);
        };
        let t = **t;
        if t.kind.is_big() || !v.is_number() {
            return self.typed_put_slow(&t, i, v);
        }
        match self.elem_mut(&t, i) {
            Some(d) => {
                match v.as_int() {
                    Some(n) => codec::write_int(t.kind, d, n),
                    None => codec::write_num(t.kind, d, v.as_num().unwrap_or(f64::NAN)),
                }
                Ok(true)
            }
            None => Ok(!self.buf(t.buffer).immutable),
        }
    }
    #[inline(never)]
    fn typed_put_slow(&mut self, t: &TypedData, i: usize, v: Value) -> Res<bool> {
        if self.buf(t.buffer).immutable {
            return Ok(false);
        }
        let raw = self.elem_bytes(t.kind, v)?;
        if let Some(d) = self.elem_mut(t, i) {
            let size = t.kind.size();
            d[..size].copy_from_slice(&raw[..size]);
        }
        Ok(true)
    }
    /// The same where an immutable array is not an error, or is known not to
    /// be one.
    #[inline]
    pub fn typed_set_at(&mut self, o: Obj, i: usize, v: Value) -> Res<()> {
        self.typed_put(o, i, v).map(|_| ())
    }
    /// The same for any number a key can spell: fractions, negative numbers
    /// and minus zero are never elements, but the value is still converted.
    #[inline]
    pub fn typed_set(&mut self, o: Obj, i: f64, v: Value) -> Res<()> {
        let n = i as usize;
        let whole = n as f64 == i && (n != 0 || i.is_sign_positive());
        self.typed_set_at(o, if whole { n } else { usize::MAX }, v)
    }
    /// A value as the bytes of an element, in the low end of eight.
    fn elem_bytes(&mut self, kind: ElemKind, v: Value) -> Res<[u8; 8]> {
        if kind.is_big() {
            let n = self.to_bigint(v)?;
            Ok(self.big(n).to_u64_wrapping().to_le_bytes())
        } else {
            Ok(codec::encode(kind, self.to_number(v)?))
        }
    }

    /// Zeroed memory for a buffer, or a `RangeError`.
    fn alloc_bytes(&mut self, n: usize) -> Res<Vec<u8>> {
        if n > MAX_BYTES {
            return Err(self.range_error("Array buffer allocation failed"));
        }
        self.reserve(n)?;
        // Asking first keeps a crowded 32-bit address space from ending the
        // process. Elsewhere it would only do harm: some allocators hand the
        // same block out again and clear it by hand, which touches every page.
        if cfg!(target_pointer_width = "32")
            && n > 1 << 24
            && Vec::<u8>::new().try_reserve_exact(n).is_err()
        {
            return Err(self.range_error("Array buffer allocation failed"));
        }
        Ok(vec![0; n])
    }
    fn make_buffer(&mut self, proto: Obj, data: BufferData) -> Obj {
        self.heap.note(data.bytes.capacity());
        self.new_with(proto, Kind::Buffer(Box::new(data)))
    }
    /// A `SharedArrayBuffer` whose bytes are put in later.
    pub(crate) fn new_shared_buffer(&mut self, id: u64, max: Option<usize>) -> Obj {
        let data = BufferData {
            max,
            id,
            shared: true,
            ..BufferData::default()
        };
        self.make_buffer(self.intr.shared_buffer_proto, data)
    }
    /// An `ArrayBuffer` holding these bytes.
    pub fn new_buffer(&mut self, bytes: Vec<u8>) -> Obj {
        self.make_buffer(
            self.intr.buffer_proto,
            BufferData {
                bytes: bytes.into(),
                ..BufferData::default()
            },
        )
    }
    /// An `ArrayBuffer` over memory of the host. The host detaches it when that
    /// memory is another one.
    #[cfg(feature = "lent")]
    pub fn new_lent_buffer(&mut self, lender: Box<dyn crate::data::Lender>) -> Obj {
        let data = BufferData {
            bytes: crate::data::Bytes::Lent(lender),
            ..BufferData::default()
        };
        self.make_buffer(self.intr.buffer_proto, data)
    }
    /// The bytes of an `ArrayBuffer` or `SharedArrayBuffer`, or those a view
    /// covers.
    pub fn buffer_bytes(&self, o: Obj) -> Option<&[u8]> {
        match &self.heap.head(o).kind {
            Kind::Buffer(_) => Some(&self.buf(o).bytes),
            Kind::Typed(t) | Kind::DataView(t) => Some(self.view_bytes(t)),
            _ => None,
        }
    }
    /// Writes to the start of a buffer or a view of one, as much as fits.
    pub fn write_bytes(&mut self, o: Obj, bytes: &[u8]) {
        let o = self.memory_of(o);
        let to = match &mut self.heap.obj_mut(o).kind {
            Kind::Buffer(b) if !b.immutable => &mut b.bytes[..],
            Kind::Typed(t) | Kind::DataView(t) => {
                let t = TypedData { ..**t };
                self.view_bytes_mut(&t)
            }
            _ => return,
        };
        let n = bytes.len().min(to.len());
        to[..n].copy_from_slice(&bytes[..n]);
    }
    fn typed_over(&mut self, kind: ElemKind, bytes: Vec<u8>) -> Obj {
        let len = bytes.len() >> shift(kind);
        let buffer = self.new_buffer(bytes);
        let proto = self.typed_protos[kind as usize];
        self.new_with(
            proto,
            Kind::Typed(Box::new(TypedData {
                buffer,
                kind,
                offset: 0,
                len: Some(len),
            })),
        )
    }
    /// A typed array of zeros with a buffer of its own.
    pub fn new_typed(&mut self, kind: ElemKind, len: usize) -> Res<Obj> {
        let bytes = self.alloc_bytes(len.checked_mul(kind.size()).unwrap_or(usize::MAX))?;
        Ok(self.typed_over(kind, bytes))
    }
    /// The same, with bytes that nobody can change.
    pub fn new_fixed_bytes(&mut self, bytes: Vec<u8>) -> Obj {
        let o = self.new_bytes(bytes);
        if let Some(t) = self.typed_data(o) {
            self.buf_mut(t.buffer).immutable = true;
        }
        o
    }
    /// A `Uint8Array` holding these bytes.
    pub fn new_bytes(&mut self, bytes: Vec<u8>) -> Obj {
        self.typed_over(ElemKind::U8, bytes)
    }
}
