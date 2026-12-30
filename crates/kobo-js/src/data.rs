//! What the built-in objects carry besides their properties.
//!
//! Each structure says for itself what the collector must follow
//! ([`Trace::trace`]) and roughly how much memory it holds ([`Trace::bytes`]).

mod bytes;
pub use bytes::Bytes;
#[cfg(feature = "lent")]
pub use bytes::Lender;

use crate::atom::Atom;
use crate::heap::Marker;
use crate::value::{Big, Env, Obj, Str, Value};
use std::collections::BTreeMap;
use std::rc::Rc;

pub trait Trace {
    fn trace(&self, m: &mut Marker);
    fn bytes(&self) -> usize {
        std::mem::size_of_val(self)
    }
}

/// An index property outside the dense array of elements: beyond a gap, or
/// with attributes of its own.
#[derive(Clone, Copy, Debug)]
pub struct Elem {
    /// The value, or the getter and setter pair of an accessor.
    pub value: Value,
    pub attrs: u8,
}
pub type Sparse = BTreeMap<u32, Elem>;

pub struct Bound {
    pub target: Obj,
    pub this: Value,
    pub args: Box<[Value]>,
    /// What its `length` is and the name of the function it stands for, until
    /// somebody asks for either. Pages bind functions by the ten thousand.
    pub length: u32,
    pub name: Str,
}
impl Trace for Bound {
    fn trace(&self, m: &mut Marker) {
        m.object(self.target);
        m.value(self.name.into());
        m.value(self.this);
        m.values(&self.args);
    }
    fn bytes(&self) -> usize {
        40 + self.args.len() * 8
    }
}

/// The arguments object of a sloppy function: `names[i]` is the variable
/// slot argument `i` shares, until that link is cut.
pub struct Mapped {
    pub env: Env,
    pub slots: Vec<Option<u32>>,
}
impl Trace for Mapped {
    fn trace(&self, m: &mut Marker) {
        m.env(self.env);
    }
    fn bytes(&self) -> usize {
        40 + self.slots.len() * 8
    }
}

/// Where an error was made, innermost first: a function and a place in it.
#[derive(Default)]
pub struct ErrorData {
    pub trace: Vec<(u32, u32)>,
    /// Where the text is wrong, for text that could not be read at all.
    pub place: Option<Box<Place>>,
    /// What the host keeps with an error of its own kind.
    pub host: Option<Box<dyn HostData>>,
}
/// A place in a text: the text's name, and line and column from 1.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    pub name: String,
    pub line: u32,
    pub column: u32,
}

/// Where a function was written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FunctionPlace {
    pub place: Place,
    /// How far from the beginning of its text, as scripts count.
    pub at: u32,
    pub function: String,
}

pub struct RegExpData {
    pub source: Str,
    pub flags: crate::regexp::Flags,
    pub flags_text: Str,
    pub program: Rc<crate::regexp::Program>,
    /// Made by `RegExp` itself or from `/x/`, not by a class extending it.
    pub legacy: bool,
}
impl Trace for RegExpData {
    fn trace(&self, m: &mut Marker) {
        m.value(self.source.into());
        m.value(self.flags_text.into());
    }
    fn bytes(&self) -> usize {
        // Objects made from one literal share what was compiled for it.
        std::mem::size_of::<RegExpData>() + self.program.bytes() / Rc::strong_count(&self.program)
    }
}

/// The table of a `Map` or a `Set`: entries in the order they were added,
/// found through a hash index. The work on it is in `builtins::collections`.
#[derive(Default)]
pub struct MapData {
    /// Key and value; the key is [`Value::EMPTY`] once deleted. Keys are in
    /// one form only: whole numbers as integers, and no minus zero.
    pub entries: Vec<(Value, Value)>,
    /// Open addressing. Empty while there are few entries.
    pub index: Box<[MapSlot]>,
    pub live: u32,
    /// Every entry before this place is deleted, so that taking entries from
    /// the front again and again does not walk over the gap each time.
    pub first: u32,
    /// Only for a table that has been squeezed or emptied: pages have tens of
    /// thousands of them, nearly all small and only ever added to.
    pub past: Option<Box<MapPast>>,
}
/// Every entry has a serial number that is never used twice, and a walk in
/// progress remembers the number it wants next: that survives the table being
/// squeezed, emptied and filled again. In a table without this it is the place
/// of the entry.
#[derive(Default, Clone)]
pub struct MapPast {
    /// An entry's number is `base` plus its place while `serials` is empty.
    pub base: u64,
    /// The number the next entry gets.
    pub next: u64,
    pub serials: Vec<u64>,
}
/// One place of a [`MapData`] index. The hash is kept beside the entry's
/// place so that a miss rarely has to look at the entry.
#[derive(Clone, Copy, Default)]
pub struct MapSlot {
    pub hash: u32,
    /// Place in `entries` plus one, zero when nothing is here.
    pub at: u32,
}
impl Trace for MapData {
    fn trace(&self, m: &mut Marker) {
        for &(k, v) in &self.entries {
            m.value(k);
            m.value(v);
        }
    }
    fn bytes(&self) -> usize {
        std::mem::size_of::<MapData>()
            + self.entries.capacity() * 16
            + self.index.len() * 8
            + self
                .past
                .as_ref()
                .map_or(0, |p| 40 + p.serials.capacity() * 8)
    }
}

/// `WeakMap` and `WeakSet`: keyed by the object's number or symbol's atom.
/// Entries whose key dies are removed by the collector, and a value is only
/// followed while its key is alive.
#[derive(Default)]
pub struct WeakData {
    pub entries: crate::shape::QuickMap<Value2, Value>,
}
/// A weakly held object or symbol.
pub type Value2 = WeakKey;
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum WeakKey {
    Object(u32),
    Symbol(u32),
}

pub struct FinalizationData {
    pub cleanup: Value,
    /// Target, held value, unregister token.
    pub cells: Vec<(WeakKey, Value, Option<WeakKey>)>,
}

/// Bytes of an `ArrayBuffer` or `SharedArrayBuffer`.
#[derive(Default)]
pub struct BufferData {
    pub bytes: Bytes,
    /// Set for a resizable (or growable) buffer.
    pub max: Option<usize>,
    pub detached: bool,
    pub shared: bool,
    pub immutable: bool,
    /// Owned by a host object. Views may write it, but only its owner may
    /// detach it. This is independent of whether its contents can change.
    pub non_transferable: bool,
    /// A nonzero unit restricts a resizable host buffer to whole-page growth.
    pub growth_unit: u32,
    /// What it is known by to those that wait at a place in it, or 0.
    pub id: u64,
    /// The buffer whose memory this one shows. It has no bytes of its own then,
    /// and only its marks and its limit are looked at. That one never shows
    /// another's.
    pub of: Option<Obj>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum ElemKind {
    I8,
    U8,
    U8Clamped,
    I16,
    U16,
    I32,
    U32,
    F16,
    F32,
    F64,
    I64,
    U64,
}
impl ElemKind {
    pub const ALL: [ElemKind; 12] = [
        ElemKind::I8,
        ElemKind::U8,
        ElemKind::U8Clamped,
        ElemKind::I16,
        ElemKind::U16,
        ElemKind::I32,
        ElemKind::U32,
        ElemKind::F16,
        ElemKind::F32,
        ElemKind::F64,
        ElemKind::I64,
        ElemKind::U64,
    ];
    #[inline]
    pub fn size(self) -> usize {
        match self {
            ElemKind::I8 | ElemKind::U8 | ElemKind::U8Clamped => 1,
            ElemKind::I16 | ElemKind::U16 | ElemKind::F16 => 2,
            ElemKind::I32 | ElemKind::U32 | ElemKind::F32 => 4,
            ElemKind::F64 | ElemKind::I64 | ElemKind::U64 => 8,
        }
    }
    pub fn is_big(self) -> bool {
        matches!(self, ElemKind::I64 | ElemKind::U64)
    }
    pub fn name(self) -> &'static str {
        match self {
            ElemKind::I8 => "Int8Array",
            ElemKind::U8 => "Uint8Array",
            ElemKind::U8Clamped => "Uint8ClampedArray",
            ElemKind::I16 => "Int16Array",
            ElemKind::U16 => "Uint16Array",
            ElemKind::I32 => "Int32Array",
            ElemKind::U32 => "Uint32Array",
            ElemKind::F16 => "Float16Array",
            ElemKind::F32 => "Float32Array",
            ElemKind::F64 => "Float64Array",
            ElemKind::I64 => "BigInt64Array",
            ElemKind::U64 => "BigUint64Array",
        }
    }
}

/// A typed array, or a `DataView` (whose `kind` is then `U8`).
#[derive(Clone, Copy)]
pub struct TypedData {
    pub buffer: Obj,
    pub kind: ElemKind,
    /// In bytes.
    pub offset: usize,
    /// In elements; `None` follows the end of a resizable buffer.
    pub len: Option<usize>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PromiseStatus {
    Pending,
    Fulfilled,
    Rejected,
}

/// What to do when a promise settles.
#[derive(Clone, Copy)]
pub struct Reaction {
    /// Handlers, or undefined.
    pub on_fulfilled: Value,
    pub on_rejected: Value,
    /// The promise made by `then` with the engine's own constructor, or the
    /// capability `resolve`/`reject` functions held in a scope; undefined
    /// when nobody gets the result. For [`Value::env`], slots are
    /// promise, resolve, reject.
    pub derived: Value,
    /// Set for an `await`: the suspended function to continue. The handlers
    /// are not used then.
    pub resume: Obj,
}
pub struct PromiseData {
    pub status: PromiseStatus,
    pub result: Value,
    pub reactions: Vec<Reaction>,
    pub handled: bool,
}
impl Trace for PromiseData {
    fn trace(&self, m: &mut Marker) {
        m.value(self.result);
        for r in &self.reactions {
            m.value(r.on_fulfilled);
            m.value(r.on_rejected);
            m.value(r.derived);
            m.object(r.resume);
        }
    }
    fn bytes(&self) -> usize {
        48 + self.reactions.capacity() * 32
    }
}

pub struct ProxyData {
    /// Both [`Obj::NONE`] once revoked.
    pub target: Obj,
    pub handler: Obj,
    /// Set by a host for an object that has nothing of its own; see
    /// [`crate::vm::Vm::new_stand_in`].
    pub ahead: Option<Ahead>,
}
/// Says which object is meant by one that stands in for others. It may refuse.
pub type Ahead = fn(&mut crate::vm::Vm, Obj) -> crate::value::Res<Obj>;

/// Iterators the library makes. `state` and `at` mean what the kind says.
pub struct IterData {
    pub kind: IterKind,
    /// The thing walked over; undefined when finished.
    pub target: Value,
    pub at: u64,
    pub extra: [Value; 3],
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum IterKind {
    /// Arrays and typed arrays. `at` is the next index.
    ArrayKeys,
    ArrayValues,
    ArrayEntries,
    /// `Map` and `Set`. `at` is the serial number wanted next; `extra[0]` is
    /// the place where it probably is.
    MapKeys,
    MapValues,
    MapEntries,
    SetValues,
    SetEntries,
    /// `at` is the next unit.
    String,
    /// `target` is the regular expression, `extra[0]` the string, `extra[1]`
    /// whether global, `extra[2]` whether unicode.
    RegExpString,
    /// Iterator helpers: `target` is the iterator below, `extra[0]` its `next`
    /// method, `extra[1]` the function given, `extra[2]` more state.
    Map,
    Filter,
    Take,
    Drop,
    FlatMap,
    Concat,
    Zip,
    ZipKeyed,
    /// `Iterator.from` around something that is not an `Iterator`.
    Wrap,
    /// A synchronous iterator used by `for await`.
    AsyncFromSync,
}
impl Trace for IterData {
    fn trace(&self, m: &mut Marker) {
        m.value(self.target);
        m.values(&self.extra);
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum GenState {
    /// Created and not started.
    Start,
    Suspended,
    Running,
    Done,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum GenKind {
    Generator,
    Async,
    AsyncGenerator,
}
/// A function put aside in the middle: a generator, or an async function
/// waiting for a promise.
pub struct GenData {
    pub kind: GenKind,
    pub state: GenState,
    pub code: Rc<crate::code::Code>,
    pub pc: u32,
    pub func: Obj,
    pub this: Value,
    pub env: Env,
    pub new_target: Value,
    pub argc: u32,
    pub regs: Vec<Value>,
    /// Register that receives the value sent in.
    pub resume_reg: u16,
    /// The promise an async function returned, or undefined.
    pub promise: Value,
    /// An async generator's waiting requests: how, value, promise.
    pub queue: std::collections::VecDeque<(ResumeKind, Value, Value)>,
    /// An async generator is waiting on the promise of a `return` made while
    /// it was not running.
    pub draining: bool,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ResumeKind {
    Next,
    Throw,
    Return,
}
impl Trace for GenData {
    fn trace(&self, m: &mut Marker) {
        m.object(self.func);
        m.value(self.this);
        m.env(self.env);
        m.value(self.new_target);
        m.values(&self.regs);
        m.value(self.promise);
        for &(_, a, b) in &self.queue {
            m.value(a);
            m.value(b);
        }
    }
    fn bytes(&self) -> usize {
        160 + self.regs.capacity() * 8
    }
}

/// `for (key in object)`: the names found so far.
pub struct ForInData {
    pub object: Obj,
    pub keys: Vec<Atom>,
    pub at: usize,
    pub visited:
        std::collections::HashSet<Atom, std::hash::BuildHasherDefault<crate::shape::QuickHasher>>,
    /// The object's shape while its own keys are being given out: as long as
    /// it stays the same no key can have been deleted.
    pub shape: crate::shape::ShapeId,
    pub fast: bool,
}

/// A module's exports as an object.
pub struct NamespaceData {
    pub module: u32,
    /// Sorted by name: the name, the scope and slot that hold the binding.
    /// A scope of [`Env::NONE`] stands for another module as a whole.
    pub exports: Vec<(Atom, Env, u32)>,
    /// Whether looking into it runs the module.
    pub deferred: bool,
    /// The names in modules that may not have run yet.
    pub late: Vec<Atom>,
}
impl Trace for NamespaceData {
    fn trace(&self, m: &mut Marker) {
        for e in &self.exports {
            m.env(e.1);
        }
    }
    fn bytes(&self) -> usize {
        40 + self.exports.len() * 12
    }
}

/// `DisposableStack` and `AsyncDisposableStack`, and the resources a `using`
/// declaration keeps.
#[derive(Default)]
pub struct DisposeData {
    pub is_async: bool,
    pub disposed: bool,
    pub items: Vec<DisposeItem>,
    /// While disposing: a null resource still owes one turn of waiting.
    pub needs_await: bool,
    /// While disposing: something has been waited for already.
    pub has_awaited: bool,
}
#[derive(Clone, Copy)]
pub struct DisposeItem {
    /// `this` for the method, or the argument with `as_argument`.
    pub value: Value,
    /// Undefined when there is nothing to call (an awaited null).
    pub method: Value,
    pub as_argument: bool,
    pub is_async: bool,
    /// The method is a synchronous one used by an asynchronous disposal.
    pub from_sync: bool,
}
impl Trace for DisposeData {
    fn trace(&self, m: &mut Marker) {
        for i in &self.items {
            m.value(i.value);
            m.value(i.method);
        }
    }
    fn bytes(&self) -> usize {
        40 + self.items.capacity() * 24
    }
}

/// Something the host attached to an object.
pub trait HostData: std::any::Any {
    fn as_any(&self) -> &dyn std::any::Any;
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any;
    /// Marks every value this holds. One left out is freed under its owner.
    fn trace(&self, _m: &mut crate::heap::Marker) {}
    /// Roughly how many bytes this takes.
    fn weigh(&self) -> usize {
        100
    }
    /// The first line of the stack, for data that belongs to an error.
    fn headline(&self) -> Option<String> {
        None
    }
}

/// What an object is. The common ones fit beside the tag; the others are
/// behind one pointer.
pub enum Kind {
    /// An unused place in the table. Never seen outside the heap.
    Free,
    /// Nothing but properties.
    Plain,
    /// The array's `length`. Elements past the end of `elems` are holes.
    Array(u32),
    /// A function written in JavaScript.
    Closure {
        func: u32,
        env: Env,
    },
    /// A function of the engine or the host: its place in the table of
    /// native functions and a number of its own.
    Native {
        id: u32,
        data: u32,
    },
    /// A native function that carries values.
    NativeWith(Box<(u32, Vec<Value>)>),
    Bound(Box<Bound>),
    Error(Box<ErrorData>),
    Arguments,
    MappedArguments(Box<Mapped>),
    Boolean(bool),
    Number(Num),
    StringObject(Str),
    SymbolObject(Atom),
    BigIntObject(Big),
    Date(Num),
    RegExp(Box<RegExpData>),
    Map(Box<MapData>),
    Set(Box<MapData>),
    WeakMap(Box<WeakData>),
    WeakSet(Box<WeakData>),
    WeakRef(Option<WeakKey>),
    Finalization(Box<FinalizationData>),
    Buffer(Box<BufferData>),
    Typed(Box<TypedData>),
    DataView(Box<TypedData>),
    Promise(Box<PromiseData>),
    Proxy(Box<ProxyData>),
    Iter(Box<IterData>),
    Generator(Box<GenData>),
    ForIn(Box<ForInData>),
    Namespace(Box<NamespaceData>),
    Dispose(Box<DisposeData>),
    /// `JSON.rawJSON` results.
    RawJson,
    /// Twice boxed, so that no kind takes more than sixteen bytes.
    Host(Box<Box<dyn HostData>>),
    /// One of the host's own things by its number, such as an element of a
    /// page. `class` says which of [`crate::vm::Vm::host_classes`] answers for
    /// it when a key is not found the ordinary way.
    Page {
        class: u16,
        id: u32,
    },
}
/// A number that may lie on any four bytes. With whole ones every object on a
/// 32 bit machine would have to begin on eight, and be four bytes longer.
#[derive(Clone, Copy, Debug)]
#[repr(C, packed(4))]
pub struct Num(pub f64);

impl Kind {
    pub fn number(x: f64) -> Kind {
        Kind::Number(Num(x))
    }
    pub fn date(time: f64) -> Kind {
        Kind::Date(Num(time))
    }
    pub const PLAIN: Kind = Kind::Plain;
    /// The kind of an object that holds something of the host's.
    pub fn host(data: impl HostData) -> Kind {
        Kind::Host(Box::new(Box::new(data)))
    }
}
