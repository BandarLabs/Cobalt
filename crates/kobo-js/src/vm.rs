//! The engine's state, and the helpers native code is written with.
//!
//! # Rules for native functions
//!
//! A native function is `fn(&mut Vm, &Call) -> Res<Value>`. The collector only
//! runs while JavaScript code runs, never inside `vm.new_*`, so values held in
//! Rust variables are safe until the function calls back into a script (which
//! any property read, conversion or call may do). Everything made by the
//! `new_*` and `heap.string/object/...` helpers, and everything returned by
//! `call`, `construct` and the `get` family, is remembered in `heap.temps`
//! until the native function returns, and arguments stay on the stack. What
//! is left to do by hand:
//!
//! * a value taken straight out of an object's insides (popped from `elems`,
//!   read from a `Map` entry) and used after a call back needs `vm.root(v)`;
//! * a long loop should let go of each round's leftovers:
//!   `let mark = vm.mark(); ... vm.release(mark);`;
//! * a loop that can run long without calling a script should call
//!   `vm.tick()?` now and then, and anything about to take a lot of memory
//!   calls `vm.reserve(bytes)?` first.
//!
//! `heap.raw_*` makes things without remembering them.

pub use crate::ast::Phase;
use crate::atom::{sym, Atom, View};
use crate::bigint::BigInt;
use crate::code::{Code, FuncTemplate};
use crate::data::{ErrorData, HostData, Kind, PromiseStatus, WeakKey};
use crate::heap::{flag, Heap, Object};
use crate::module::Module;
use crate::number;
use crate::program::Making;
use crate::realm::{Realm, RealmId};
use crate::room::Room;
use crate::shape::{attr, QuickMap, ShapeId};
use crate::value::{Big, Env, Obj, Res, Str, Throw, Value, V};
use crate::watch::Ended;
use std::borrow::Cow;
use std::collections::VecDeque;
use std::rc::Rc;
use std::time::Instant;

/// How a native function sees its call.
#[derive(Clone, Copy)]
pub struct Call {
    pub this: Value,
    /// Undefined for a plain call.
    pub new_target: Value,
    /// The function object itself.
    pub func: Obj,
    /// The number given when the function was made ([`Kind::Native`]'s `data`).
    pub data: u32,
    pub argc: usize,
    pub(crate) at: usize,
    /// Whether a script calls it directly, and the register for its result.
    pub(crate) by_script: bool,
    pub(crate) dst: crate::code::R,
}
impl Call {
    /// Argument `i`, undefined when it was not given.
    #[inline]
    pub fn arg(&self, vm: &Vm, i: usize) -> Value {
        if i < self.argc {
            vm.stack.get(self.at + i)
        } else {
            Value::UNDEFINED
        }
    }
    pub fn args(&self, vm: &Vm) -> Vec<Value> {
        self.args_from(vm, 0)
    }
    pub fn args_from(&self, vm: &Vm, from: usize) -> Vec<Value> {
        let from = from.min(self.argc);
        vm.stack.list(self.at + from, self.argc - from)
    }
    pub fn is_construct(&self) -> bool {
        !self.new_target.is_undefined()
    }
}

pub type NativeFn = fn(&mut Vm, &Call) -> Res<Value>;

/// What the host keeps beside the engine: a page and all that belongs to it.
pub trait Host: std::any::Any {
    fn as_any(&self) -> &dyn std::any::Any;
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any;
    /// The existing object at a supported own index, only when reading the
    /// index runs no code and allocates nothing. A miss means to use the full
    /// property lookup, including any index supplied by a prototype.
    fn cached_item(&self, _class: u16, _id: u32, _index: u32) -> Option<Obj> {
        None
    }
    /// Search an unchanged, dense range of own indices without invoking
    /// script. Return the absolute index or -1. None requests normal lookup.
    fn cached_index(
        &self,
        _list: (u16, u32),
        _range: std::ops::Range<usize>,
        _target: (u16, u32, Obj),
        _back: bool,
    ) -> Option<i32> {
        None
    }
    /// The result of a native length getter when the host recognizes that
    /// exact getter and can answer without running code or allocating.
    fn cached_length(&self, _class: u16, _id: u32, _getter: NativeFn) -> Option<usize> {
        None
    }
    /// Marks what lives whether or not a script can still reach it.
    fn trace(&mut self, m: &mut crate::heap::Marker);
    /// Asked again and again until it marks nothing new: things that live
    /// because something else turned out to, as a node does with its tree.
    fn trace_more(&mut self, _m: &mut crate::heap::Marker) -> bool {
        false
    }
    /// For [`Vm::weigh_realms`]: marks what the host keeps for these realms, in
    /// the first round and in those after it what hangs on things that were
    /// reached since. False when there was nothing new.
    fn trace_apart(
        &mut self,
        _realms: &[RealmId],
        _round: usize,
        _m: &mut crate::heap::Marker,
    ) -> bool {
        false
    }
    /// Told what is about to be freed, to forget it.
    fn swept(&mut self, _m: &crate::heap::Marker) {}
    /// Roughly how many bytes the host keeps for things that scripts can make
    /// more of. Asked after every collection.
    fn weigh(&mut self) -> usize {
        0
    }
    /// The heap is full of things that are in use. True when the host has let
    /// go of something that the running script can do without.
    fn make_room(&mut self) -> bool {
        false
    }
}

/// Answers for keys that are not ordinary properties, such as `list[0]` or
/// `form.email`. Everything takes the object and the number it was made with.
#[derive(Clone, Copy)]
pub struct HostClass {
    /// The own property under a key, or `None` to look among the ordinary
    /// ones. [`Vm::hidden_by_plain`] tells whether a name is taken already.
    pub get: fn(&mut Vm, Obj, u32, Atom) -> Res<Option<Prop>>,
    /// Whether ordinary properties, own or of a prototype, come before any
    /// name `get` answers for. Where they are is then remembered as with any
    /// other object, and `get` is only asked for what is not among them.
    pub behind: bool,
    /// For lists: what is in a place, as `get` would give it for the number.
    pub item: Option<fn(&mut Vm, u32, u32) -> Option<Value>>,
    /// `Some(done)` when the write was dealt with.
    pub set: Option<fn(&mut Vm, Obj, u32, Atom, Value) -> Res<Option<bool>>>,
    /// `Some(gone)` when the removal was dealt with.
    pub delete: Option<fn(&mut Vm, Obj, u32, Atom) -> Res<Option<bool>>>,
    /// The keys `get` answers for, in order; those of ordinary properties
    /// follow them.
    pub keys: Option<fn(&mut Vm, Obj, u32) -> Vec<Atom>>,
}

/// See [`Vm::places`].
#[derive(Clone, Copy)]
pub struct Places {
    pub at: fn(&mut Vm, Obj, u32) -> Option<Value>,
    pub count: fn(&mut Vm, Obj) -> usize,
}

pub struct NativeInfo {
    pub run: NativeFn,
    pub name: Atom,
    pub length: u8,
}

/// How many short turns of native loops go by before [`Vm::tick`] looks at the
/// time.
const TICKS: u32 = 4096;

/// What [`Vm::lend`] has changed.
pub struct Lent {
    heap: usize,
    threshold: usize,
    bytes: usize,
    collections: u32,
}

/// What a script may use.
pub struct Limits {
    /// Bytes of heap, as the engine estimates them.
    pub heap: usize,
    pub deadline: Option<Instant>,
}
impl Default for Limits {
    fn default() -> Self {
        Limits {
            heap: 512 << 20,
            deadline: None,
        }
    }
}

/// A property as `getOwnPropertyDescriptor` tells it.
#[derive(Clone, Copy, Debug)]
pub struct Prop {
    pub value: Value,
    pub get: Value,
    pub set: Value,
    pub attrs: u8,
}
impl Prop {
    pub fn data(value: Value, attrs: u8) -> Prop {
        Prop {
            value,
            get: Value::UNDEFINED,
            set: Value::UNDEFINED,
            attrs,
        }
    }
    pub fn is_accessor(&self) -> bool {
        self.attrs & attr::ACCESSOR != 0
    }
    pub fn enumerable(&self) -> bool {
        self.attrs & attr::E != 0
    }
    pub fn configurable(&self) -> bool {
        self.attrs & attr::C != 0
    }
    pub fn writable(&self) -> bool {
        self.attrs & attr::W != 0
    }
    pub fn to_desc(self) -> Desc {
        let accessor = self.is_accessor();
        Desc {
            value: (!accessor).then_some(self.value),
            writable: (!accessor).then_some(self.writable()),
            get: accessor.then_some(self.get),
            set: accessor.then_some(self.set),
            enumerable: Some(self.enumerable()),
            configurable: Some(self.configurable()),
        }
    }
}

/// A property descriptor with absent fields.
#[derive(Clone, Copy, Default, Debug)]
pub struct Desc {
    pub value: Option<Value>,
    pub writable: Option<bool>,
    pub get: Option<Value>,
    pub set: Option<Value>,
    pub enumerable: Option<bool>,
    pub configurable: Option<bool>,
}
impl Desc {
    pub fn data(value: Value, attrs: u8) -> Desc {
        Desc {
            value: Some(value),
            writable: Some(attrs & attr::W != 0),
            enumerable: Some(attrs & attr::E != 0),
            configurable: Some(attrs & attr::C != 0),
            get: None,
            set: None,
        }
    }
    pub fn is_accessor(&self) -> bool {
        self.get.is_some() || self.set.is_some()
    }
    pub fn is_data(&self) -> bool {
        self.value.is_some() || self.writable.is_some()
    }
}

macro_rules! intrinsics {
    ($($(#[$doc:meta])* $name:ident),* $(,)?) => {
        /// Objects the engine needs to find whatever scripts do to the
        /// global names. Filled in by the `builtins` modules.
        #[derive(Clone)]
        pub struct Intrinsics { $($(#[$doc])* pub $name: Obj),* }
        impl Intrinsics {
            pub(crate) fn none() -> Intrinsics { Intrinsics { $($name: Obj::NONE),* } }
            pub(crate) fn all(&self) -> Vec<Obj> { vec![$(self.$name),*] }
        }
    };
}
intrinsics! {
    object_proto, function_proto, array_proto, string_proto, number_proto, boolean_proto,
    symbol_proto, bigint_proto, regexp_proto, date_proto, promise_proto, map_proto, set_proto,
    weak_map_proto, weak_set_proto, weak_ref_proto, finalization_proto, buffer_proto,
    shared_buffer_proto, data_view_proto,
    iterator_proto, async_iterator_proto, array_iterator_proto, map_iterator_proto,
    set_iterator_proto, string_iterator_proto, regexp_string_iterator_proto,
    iterator_helper_proto, wrap_iterator_proto, async_from_sync_proto,
    generator_proto, async_generator_proto, generator_function_proto,
    async_generator_function_proto, async_function_proto,
    error_proto, type_error_proto, range_error_proto, reference_error_proto, syntax_error_proto,
    eval_error_proto, uri_error_proto, aggregate_error_proto, suppressed_error_proto,
    dispose_proto, async_dispose_proto,
    /// Constructors.
    object, function, array, promise, regexp, map, set, buffer, shared_buffer,
    typed_array, typed_array_proto,
    /// `eval`, compared with to know a direct call.
    eval,
    /// The function that throws, for `arguments.callee`.
    thrower,
    /// Methods whose replacement by a script turns shortcuts off.
    array_values, array_iterator_next, string_values, string_iterator_next, array_to_string, object_to_string, regexp_exec, promise_then,
    promise_resolve, generator_next, function_call, function_apply,
    /// The getter of `Array[Symbol.species]`.
    array_species,
    /// The original getter of `%TypedArray%.prototype.length`.
    typed_array_length,
    /// `Error`, for its `stackTraceLimit`.
    error,
    /// `Iterator`.
    iterator,
    /// `next` of the iterator helpers, which can be stepped without result
    /// objects.
    iterator_helper_next,
    /// `Function.prototype[Symbol.hasInstance]`, which `instanceof` skips.
    has_instance,
    /// Methods of the collections and promises that have a shortcut.
    promise_species, map_set, map_entries, map_iterator_next, set_add, set_has, set_values,
    set_iterator_next,
    /// Not seen by scripts: who waits in `Atomics.waitAsync`.
    atomics_waiters,
    /// What all sources of modules inherit from, once there is one.
    module_source, module_source_proto, host_source_proto,
    /// `Temporal`, and the prototypes of its objects once it is filled.
    temporal, temporal_duration, temporal_instant, temporal_date, temporal_date_time,
    temporal_time, temporal_year_month, temporal_month_day, temporal_zoned,
    /// Where there is a `ShadowRealm`.
    shadow_realm_proto,
    /// `Intl`, and the prototypes inside it once somebody has looked.
    intl, intl_duration_proto, intl_collator_proto, intl_date_proto, intl_names_proto, intl_list_proto, intl_locale_proto,
    intl_number_proto, intl_plural_proto, intl_relative_proto, intl_segmenter_proto,
    intl_segments_proto, intl_segment_iterator_proto,
}

/// A job for when the running script is done.
pub enum Job {
    /// Run a promise reaction with a value.
    Reaction {
        reaction: crate::data::Reaction,
        value: Value,
        rejected: bool,
    },
    /// Call `then` of a foreign promise-like object.
    Thenable {
        promise: Obj,
        thenable: Value,
        then: Value,
    },
    /// Call a function with arguments.
    Call {
        func: Value,
        args: Vec<Value>,
        /// Whether a script asked for it, and not the host.
        by_script: bool,
    },
    /// The same for a function of the host that is not called as one of a
    /// script: what it calls can be put aside, if the host allows that.
    Host {
        run: HostJob,
        args: Vec<Value>,
        realm: RealmId,
        by_script: bool,
    },
}
pub type HostJob = fn(&mut Vm, &[Value]) -> Res<()>;
impl Job {
    /// The object whose realm the job runs in.
    pub(crate) fn object(&self) -> Option<Obj> {
        match self {
            Job::Reaction { reaction: r, .. } => {
                let handler = r.on_fulfilled.as_object().or(r.on_rejected.as_object());
                let resume = Some(r.resume).filter(|o| !o.is_none());
                handler.or(resume).or(r.derived.as_object())
            }
            Job::Thenable { then, .. } => then.as_object(),
            Job::Call { func, .. } => func.as_object(),
            Job::Host { .. } => None,
        }
    }
    pub(crate) fn trace(&self, m: &mut crate::heap::Marker) {
        match self {
            Job::Reaction {
                reaction: r, value, ..
            } => {
                m.values(&[r.on_fulfilled, r.on_rejected, r.derived, *value]);
                m.object(r.resume);
            }
            Job::Thenable {
                promise,
                thenable,
                then,
            } => {
                m.object(*promise);
                m.values(&[*thenable, *then]);
            }
            Job::Call { func, args, .. } => {
                m.value(*func);
                m.values(args);
            }
            Job::Host { args, .. } => m.values(args),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ModuleKind {
    JavaScript,
    Json,
    Text,
    /// A `Uint8Array` that cannot be changed.
    Bytes,
    /// Something that cannot run by itself and is only there to be imported
    /// with `import source`. `source` names its class.
    Source,
}
/// A module's source as the host found it.
pub struct Loaded {
    /// The full name, which its own imports are resolved against. Asking for
    /// the same name again gives the same module.
    pub name: String,
    pub source: String,
    /// What is in the file, for [`ModuleKind::Bytes`]; `source` is not used
    /// then.
    pub bytes: Vec<u8>,
    pub kind: ModuleKind,
}
/// A text to run, and where it comes from.
pub struct Script<'a> {
    /// Handed over where the caller has no more use for it: it is kept for as
    /// long as any function of the script, and need not be there twice.
    pub text: Cow<'a, str>,
    /// What errors call it.
    pub name: &'a str,
    /// What its imports are resolved against, when that is not its name.
    pub base: Option<&'a str>,
    /// Lines and columns before it, when it is part of a file.
    pub start: (u32, u32),
    /// Whatever the host wants to know when the script calls `import()`; see
    /// [`Import::by`].
    pub by: u32,
}
impl<'a> Script<'a> {
    pub fn new(text: impl Into<Cow<'a, str>>, name: &'a str) -> Script<'a> {
        Script {
            text: text.into(),
            name,
            base: None,
            start: (0, 0),
            by: 0,
        }
    }
    pub(crate) fn source(self, module: Option<u32>) -> crate::code::Source {
        crate::code::Source {
            name: self.name.into(),
            text: crate::text::Text::new(self.text.into_owned().into_bytes()),
            module,
            from: self.base.map(Rc::from),
            start: self.start,
            by: self.by,
            lines: Default::default(),
        }
    }
}

/// An `import()` on its way to the host, which answers with
/// [`Vm::finish_import`] whenever it has the module.
pub struct Import {
    /// What the specifier is resolved against.
    pub referrer: String,
    /// What the host has said of the script in [`Script::by`]. Text that a
    /// script makes up goes by what was said of that one.
    pub by: u32,
    pub specifier: String,
    pub attributes: Vec<(String, String)>,
    /// To be handed back to [`Vm::finish_import`].
    pub phase: Phase,
    /// What the script waits for. The host keeps it alive.
    pub promise: Obj,
}

pub type Loader = Box<dyn FnMut(&str, &str, Option<&str>) -> Result<Loaded, String>>;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum PromiseState {
    Pending,
    Fulfilled(Value),
    Rejected(Value),
}

/// Registers of every running function, one after the other. The size is a
/// power of two so that a register number can be masked instead of checked.
pub(crate) const STACK: usize = 1 << 17;
/// How many registers an instruction in its quick form can name. There are as
/// many past the end, so that the last function's are all there.
pub(crate) const WINDOW: usize = 1024;

/// How deep native code and scripts may call each other in turn.
pub(crate) const DEPTH: u32 = 220;
/// How much of the stack they may take. As much again has to be left for what
/// the last of them does.
pub(crate) const ROOM: usize = 400 << 10;

/// How many bytes of code are made before that which is not in use goes. Where
/// there is a lot of room it is a share of that: what goes too early is only
/// compiled again.
const MORE_CODE: usize = 1 << 20;

pub struct Vm {
    pub heap: Heap,
    pub(crate) stack: Rc<crate::fast::Stack>,
    /// First register nobody uses.
    pub(crate) sp: usize,
    pub(crate) frames: crate::interp::Frames,
    /// Where the running function's registers start, and its innermost scope.
    /// Its frame has them too.
    pub(crate) base: u32,
    pub(crate) env: Env,
    /// How many temporary values there were when the running loop started.
    pub(crate) run_mark: usize,
    /// What the running function has thrown.
    pub(crate) pending: Option<Throw>,
    /// What native code gets for the call it made.
    pub(crate) result: Res<Value>,
    pub(crate) depth: u32,
    pub(crate) room: Room,
    pub(crate) codes: Rc<crate::fast::Codes>,
    /// Places in `funcs` whose realm is gone, before they can be used again.
    pub(crate) old_funcs: Vec<u32>,
    /// What places in the program have found on prototypes.
    pub(crate) targets: Vec<crate::fast::Target>,
    /// Functions whose code was let go, with those inside them.
    pub(crate) dropped: crate::shape::QuickMap<u32, Box<[u32]>>,
    /// How much code there was after some was let go last.
    pub(crate) code_left: usize,
    /// Large scripts whose text is not packed yet.
    pub(crate) unpacked: VecDeque<std::rc::Weak<crate::code::Source>>,
    /// Texts that `eval` has compiled, each in the place its letters give.
    pub(crate) evaluated: Vec<Option<crate::program::Evaluated>>,
    pub(crate) ordinary: crate::builtins::function::Ordinary,
    pub(crate) funcs: Vec<FuncTemplate>,
    /// Places in `funcs` whose realm is gone.
    pub(crate) free_funcs: Vec<u32>,
    pub(crate) natives: Vec<NativeInfo>,
    /// How many of them are the engine's own. The others are of the host.
    pub(crate) own_natives: u32,
    /// While a further realm is set up: which native function comes next, if
    /// it is made in the same order as for the realms before it.
    pub(crate) native_next: Option<usize>,
    pub(crate) realms: Vec<Realm>,
    /// Realms to go back to once a call into another one is done.
    pub(crate) entered: Vec<RealmId>,
    pub intr: Intrinsics,
    /// The initial shapes of typed arrays, by [`crate::data::ElemKind`], and
    /// their constructors.
    pub typed_protos: Vec<Obj>,
    pub typed_ctors: Vec<Obj>,
    pub global: Obj,
    /// What scripts see as `this` outside of every function: the global
    /// object, unless the host puts something in front of it.
    pub global_this: Value,
    /// Global `let`, `const` and `class` names: slot and whether constant.
    pub(crate) lexicals: QuickMap<Atom2, (u32, bool)>,
    pub(crate) lexical_env: Env,
    pub(crate) jobs: VecDeque<Job>,
    pub(crate) limits: Limits,
    pub(crate) modules: Vec<Module>,
    pub(crate) loader: Option<Loader>,
    /// Takes every `import()` in place of the loader, for a host that cannot
    /// wait for the text.
    /// Whether any module has an `export defer`, which makes a module need
    /// more than it asks for itself.
    pub(crate) late_exports: bool,
    pub on_import: Option<fn(&mut Vm, Import) -> Res<()>>,
    /// Asked before `eval`, `Function` and the like make a script of a text.
    /// Without one they always may.
    pub on_text: Option<fn(&mut Vm, &Making) -> Res<bool>>,
    /// The text of an object that vouches for it, which such a function takes
    /// as it would take the text.
    pub vouched: Option<fn(&mut Vm, Value) -> Option<Value>>,
    /// What an object gives for a property that can only be written.
    pub unread: Option<fn(&mut Vm, Value) -> Res<Value>>,
    /// Given a module's `import.meta` when it is first asked for, with what
    /// the module's imports are resolved against.
    pub on_meta: Option<fn(&mut Vm, Obj, &str) -> Res<()>>,
    /// Where the last `throw` stood, for values that cannot say so themselves.
    pub thrown: Option<(u32, u32)>,
    /// `Symbol.for`.
    pub registry: std::collections::HashMap<crate::atom::JsStr, Atom>,
    pub regexp_scratch: crate::regexp::Scratch,
    /// Values native modules want kept alive, by realm.
    pub roots: Vec<Value>,
    /// Where the host keeps its own state; see [`Host`].
    pub host: Option<Box<dyn Host>>,
    pub host_classes: Vec<Option<HostClass>>,
    /// What is in the numbered places of a window, such as its frames, and how
    /// many there are. They are asked for a global object that is marked with
    /// [`crate::heap::flag::OPEN_ENDED`], which nobody else can give numbers to.
    pub places: Option<Places>,
    /// Called when a promise is rejected with nobody listening (`false`) and
    /// when somebody listens after all (`true`).
    pub on_rejection: Option<fn(&mut Vm, Obj, bool)>,
    /// Told that another realm runs now, so that the host can bring out what
    /// it keeps for that one. It may not call back into scripts.
    pub on_realm: Option<fn(&mut Vm, RealmId, RealmId)>,
    /// Puts in the properties of an object of [`Vm::new_unfilled`].
    pub on_fill: Option<fn(&mut Vm, Obj)>,
    /// `(promise, reason)` of rejections nobody has handled yet.
    pub unhandled: Vec<(Obj, Value)>,
    /// Minutes and the rest: the zone `Date` uses.
    pub zone: Rc<crate::date::Zone>,
    /// Gives the file about a time zone from the zone database, for a host that
    /// has one. Without it a zone goes by the rule it follows this year.
    pub zone_data: fn(&str) -> Option<Vec<u8>>,
    /// Zones other than the host's that dates were shown in lately.
    pub(crate) zones: Vec<Rc<crate::date::Zone>>,
    /// The reader's language, which text is formatted in when a script does
    /// not name one.
    pub locale: Rc<str>,
    /// Where an object made by calling an old constructor of `Intl` without
    /// `new` keeps the real one, by realm.
    pub(crate) intl_fallback: Vec<(crate::realm::RealmId, Atom)>,
    /// Milliseconds since 1970, for `Date.now`; the host may replace it.
    pub clock: fn() -> f64,
    pub random: u64,
    pub(crate) output: Vec<String>,
    pub(crate) watch: crate::watch::Watch,
    /// See [`Vm::let_park`].
    pub(crate) may_park: bool,
    pub(crate) asker: crate::park::Asker,
    /// The instruction that runs reads something by a key, and whatever is
    /// called next is what that comes down to.
    pub(crate) reads: bool,
    pub(crate) parked: Option<crate::park::Parked>,
    /// Until the host takes it, which it does with the one above.
    pub(crate) module_run: Option<crate::module::ModuleRun>,
    /// Bytes the host may keep beside the heap.
    pub beside_limit: usize,
    /// For tests: garbage is collected at random moments, so many times. What
    /// nobody holds on to then shows as a wrong result, and not once in a
    /// thousand days on somebody's page.
    pub collect_at_random: Option<(u64, u32)>,
    ticks: u32,
    /// Objects a finished `WeakRef.deref` keeps alive until the job ends.
    pub kept: Vec<Value>,
    /// Compiled regular expression literals and constructor calls, by source and flags.
    pub regexp_cache: std::collections::HashMap<
        (crate::atom::JsStr, crate::atom::JsStr),
        Rc<crate::regexp::Program>,
    >,
    pub agent_can_suspend: bool,
    /// How scripts wait for each other where they take turns.
    pub waits: Option<crate::agents::Waits>,
    pub(crate) agents: crate::agents::Agents,
    /// Arrays `join` is busy with, so that one inside itself ends.
    pub joining: Vec<Obj>,
    /// How the function that just handed control back did so.
    pub(crate) signal: crate::interp::Signal,
    /// Private names linking a class's prototype to its constructor, and the
    /// constructor to what initialises instances.
    pub(crate) ctor_link: Atom,
    pub(crate) fields_link: Atom,
    /// Native functions an asynchronous generator waits with.
    pub(crate) gen_natives: [u32; 2],
    pub(crate) loops: Option<crate::builtins::round::Loops>,
    /// The accessor that throws, for `arguments.callee` in strict code.
    pub(crate) thrower_pair: Value,
}
/// Key type of the lexical table.
pub(crate) type Atom2 = Atom;

/// A list of so many values is worth a look at how much room is left.
pub(crate) const MANY: usize = 1 << 16;

impl Vm {
    pub fn new(limits: Limits) -> Vm {
        let mut heap = Heap::new();
        // With their places the nodes may take two thirds of what the heap may.
        heap.atoms.most_nodes = (limits.heap / 32).clamp(1 << 16, 1 << 26);
        heap.most_code = limits.heap / 4 * 3;
        let mut vm = Vm {
            heap,
            stack: Rc::new(crate::fast::Stack::new()),
            sp: crate::park::BOTTOM,
            frames: crate::interp::Frames::new(),
            base: 0,
            env: Env::NONE,
            run_mark: 0,
            pending: None,
            result: Ok(Value::UNDEFINED),
            depth: 0,
            room: Room::new(ROOM),
            codes: Rc::new(crate::fast::Codes::new()),
            old_funcs: Vec::new(),
            targets: Vec::new(),
            dropped: Default::default(),
            code_left: 0,
            unpacked: VecDeque::new(),
            evaluated: (0..crate::program::EVALUATED).map(|_| None).collect(),
            ordinary: crate::builtins::function::Ordinary::NOTHING,
            funcs: Vec::new(),
            free_funcs: Vec::new(),
            native_next: None,
            realms: vec![Realm::Running],
            entered: Vec::new(),
            natives: Vec::with_capacity(1200),
            own_natives: u32::MAX,
            intr: Intrinsics::none(),
            typed_protos: Vec::new(),
            typed_ctors: Vec::new(),
            global: Obj::NONE,
            global_this: Value::UNDEFINED,
            lexicals: QuickMap::default(),
            lexical_env: Env::NONE,
            jobs: VecDeque::new(),
            watch: crate::watch::Watch::until(limits.deadline),
            may_park: false,
            asker: crate::park::Asker::default(),
            reads: false,
            parked: None,
            module_run: None,
            limits,
            modules: Vec::new(),
            loader: None,
            late_exports: false,
            on_import: None,
            on_text: None,
            vouched: None,
            on_meta: None,
            thrown: None,
            registry: std::collections::HashMap::new(),
            regexp_scratch: crate::regexp::Scratch::default(),
            roots: Vec::new(),
            on_rejection: None,
            on_realm: None,
            on_fill: None,
            unhandled: Vec::new(),
            host: None,
            host_classes: Vec::new(),
            places: None,
            unread: None,
            zone: Rc::new(crate::date::Zone::utc()),
            zone_data: |_| None,
            zones: Vec::new(),
            locale: "en-US".into(),
            intl_fallback: Vec::new(),
            clock: crate::clock::date,
            random: seed(),
            output: Vec::new(),
            beside_limit: usize::MAX,
            collect_at_random: None,
            ticks: 0,
            kept: Vec::new(),
            regexp_cache: std::collections::HashMap::new(),
            agent_can_suspend: true,
            waits: None,
            agents: Default::default(),
            joining: Vec::new(),
            signal: crate::interp::Signal::Return,
            ctor_link: Atom::NONE,
            fields_link: Atom::NONE,
            gen_natives: [0; 2],
            loops: None,
            thrower_pair: Value::UNDEFINED,
        };
        vm.ctor_link = vm.heap.atoms.new_symbol(None, false, true);
        vm.fields_link = vm.heap.atoms.new_symbol(None, false, true);
        vm.fill_realm();
        vm.own_natives = vm.natives.len() as u32;
        vm.heap.temps.clear();
        vm
    }

    // ---- Keeping values alive ----

    /// Protects a value until the running native function returns.
    #[inline]
    pub fn root(&mut self, v: Value) -> Value {
        if v.is_heap() {
            self.heap.temps.push(v);
        }
        v
    }
    #[inline]
    pub fn mark(&self) -> usize {
        self.heap.temps.len()
    }
    #[inline]
    pub fn release(&mut self, mark: usize) {
        self.heap.temps.truncate(mark);
    }

    // ---- Limits ----

    /// Gives the next script its time. One that was ended is over with that,
    /// see [`Vm::ended`].
    pub fn set_deadline(&mut self, at: Option<Instant>) {
        self.watch.begin(at);
    }
    /// Has this asked about every 50 milliseconds while a script runs. True
    /// ends the script.
    pub fn set_pulse(&mut self, pulse: Option<crate::watch::Pulse>) {
        self.watch.pulse = pulse;
    }
    /// Asks the pulse at every occasion instead, see [`Watch::always`].
    ///
    /// [`Watch::always`]: crate::watch::Watch::always
    pub fn set_pulse_always(&mut self, always: bool) {
        self.watch.always = always;
    }
    /// Why the script that ran last was ended, if it was. Until the next
    /// [`Vm::set_deadline`] no script runs, though native code still does.
    pub fn ended(&self) -> Option<Ended> {
        self.watch.ended
    }
    pub fn heap_bytes(&self) -> usize {
        self.heap.bytes
    }
    /// How much the scripts may still take, for work of the host that can do
    /// with less.
    pub fn heap_left(&self) -> usize {
        self.limits.heap.saturating_sub(self.heap.bytes)
    }
    /// For long work of the host while a script waits for it: tells whether
    /// the script is to be ended. `None` when no script runs, or nothing could
    /// end it.
    pub fn watcher(&self) -> Option<crate::watch::Watcher> {
        let can_end = self.watch.deadline.is_some() || self.watch.pulse.is_some();
        let asks = self.is_running() && (can_end || self.watch.ended.is_some());
        asks.then(|| crate::watch::Watcher::new(&self.watch))
    }
    /// The same for work that can go on where it was: says yes when the script
    /// is to rest, and only the time that is up ends it then, see
    /// [`Vm::heed`]. Otherwise the host gives back [`Vm::repeat_later`]. `None`
    /// when that cannot be, see [`Vm::can_repeat_here`].
    pub fn rest_watcher(&self) -> Option<crate::watch::Watcher> {
        self.can_repeat_here()
            .then(|| crate::watch::Watcher::of_pieces(&self.watch))
    }
    /// The same for work that no script waits for: tells whether whoever set
    /// the pulse wants something else. There is nothing to end then.
    pub fn watcher_of_host(&self) -> Option<crate::watch::Watcher> {
        self.watch.pulse.as_ref()?;
        Some(crate::watch::Watcher::of_host(&self.watch))
    }
    /// Ends the script if that one said so. Nothing of it runs any more then,
    /// whatever the host gives back.
    pub fn heed(&mut self, w: &crate::watch::Watcher) {
        if let Some(why) = w.ended.get() {
            self.end(why);
        }
    }
    /// Whether the time is up, for a host that waits.
    pub fn is_over_time(&self) -> bool {
        self.watch
            .deadline
            .is_some_and(|d| crate::clock::now() >= d)
    }
    /// The one place where a running script is ended from.
    #[cold]
    #[inline(never)]
    pub(crate) fn look(&mut self) -> Res<()> {
        if self.watch.is_over() {
            return Err(self.end(Ended::Time));
        }
        if self.heap.is_shut {
            return Err(self.end(Ended::Memory));
        }
        let names = self.new_names();
        // Values that native code holds on to are not in the heap's own count.
        let roots = self.heap.temps.len() * 8;
        let most = self.limits.heap.saturating_add(self.limits.heap >> 4);
        if self.heap.bytes.saturating_add(names + roots) > most {
            return Err(self.out_of_memory());
        }
        Ok(())
    }
    /// The bytes of names made since the last collection, which is when they
    /// are counted.
    fn new_names(&self) -> usize {
        let counted = self.heap.names_counted;
        self.heap.atoms.bytes.saturating_sub(counted)
    }
    /// Ends the running script, unless something else has already.
    pub(crate) fn end(&mut self, why: Ended) -> Throw {
        self.watch.ended.get_or_insert(why);
        // Whatever runs next looks at once.
        self.heap.poll = 0;
        Throw(Value::STOP)
    }
    /// For long loops in native code: fails once the script is to end, and when
    /// what the loop makes goes clearly over the heap's limit. Such code cannot
    /// let the collector run, so part of that may be garbage. That is why it
    /// gets an error of the ordinary sort and the script is not ended.
    #[inline]
    pub fn tick(&mut self) -> Res<()> {
        self.tick_by(1)
    }
    /// The same for a turn that takes as long as `n` short ones.
    #[inline]
    pub fn tick_by(&mut self, n: usize) -> Res<()> {
        if self.heap.bytes > self.limits.heap.saturating_add(self.limits.heap >> 4) {
            return Err(self.out_of_memory());
        }
        // Not `heap.poll`: that stays at zero while a collection is due, and
        // native code cannot always allow one.
        self.ticks += n.min(TICKS as usize) as u32;
        if self.ticks < TICKS {
            return Ok(());
        }
        self.ticks = 0;
        self.look()
    }
    /// For a call from native code to native code. It looks at the time and not
    /// at the memory: whoever makes much does that, and an error about too much
    /// has to be put into words by such calls before anything is given back.
    #[inline]
    pub(crate) fn tick_call(&mut self) -> Res<()> {
        self.ticks += 1;
        if self.ticks < TICKS {
            return Ok(());
        }
        self.ticks = 0;
        if self.watch.is_over() {
            return Err(self.end(Ended::Time));
        }
        Ok(())
    }
    /// Notes that a turn was as long as `n` ordinary ones, where the next
    /// [`Vm::tick`] is soon enough.
    pub(crate) fn took(&mut self, n: usize) {
        self.ticks += n.min(TICKS as usize) as u32;
    }
    #[cold]
    #[inline(never)]
    fn out_of_memory(&mut self) -> Throw {
        // A page that catches the error often throws away what it has shown so
        // far. One that has filled its heap is to end here instead, and what
        // is there can still be read.
        if self.heap.live > self.limits.heap / 2 {
            return self.end(Ended::Memory);
        }
        self.heap.poll = 0;
        self.range_error("Out of memory")
    }
    /// Asks for memory before taking it, so that one call cannot take more
    /// than the script is allowed.
    pub fn reserve(&mut self, bytes: usize) -> Res<()> {
        let most = self.limits.heap;
        // Small amounts are let through as far as a full heap may go before it
        // is collected again.
        let limit = if bytes > 1 << 20 {
            most
        } else {
            most + (most >> 4)
        };
        if self.heap.bytes.saturating_add(bytes) > limit {
            if bytes > self.limits.heap {
                return Err(self.range_error("Out of memory"));
            }
            self.collect_garbage();
            if self.heap.bytes.saturating_add(bytes) > self.limits.heap {
                return Err(self.out_of_memory());
            }
        }
        Ok(())
    }
    /// Called by the interpreter when `heap.poll` runs out.
    #[cold]
    #[inline(never)]
    pub(crate) fn poll(&mut self) -> Res<()> {
        self.heap.poll = 10_000;
        if self.collect_at_random.is_some() {
            self.collect_now_and_then();
        }
        self.take_turns(None)?;
        // What is over the limit may all be garbage, so that goes first.
        self.tidy()?;
        self.look()
    }
    fn collect_now_and_then(&mut self) {
        let Some((seed, left)) = self.collect_at_random else {
            return;
        };
        let x = seed ^ (seed << 13);
        let x = x ^ (x >> 7);
        let x = x ^ (x << 17);
        self.collect_garbage();
        self.collect_at_random = (left > 1).then_some((x, left - 1));
        if left > 1 {
            // Often the next call from native code already.
            let r = (x >> 32) as i32 & 0x3ff;
            self.heap.poll = if r < 300 { 0 } else { r - 300 };
        }
    }
    /// Collects what is garbage when enough has come since the last time, and
    /// ends the script when what is left is over a limit. Also for a host that
    /// has made much without a script.
    pub fn tidy(&mut self) -> Res<()> {
        let names = self.new_names();
        let heap = &self.heap;
        if heap.bytes.saturating_add(names) <= heap.threshold
            && heap.beside <= heap.beside_threshold
            && heap.code <= heap.most_code
        {
            return Ok(());
        }
        self.collect_garbage();
        if self.is_full() && self.host.as_mut().is_some_and(|h| h.make_room()) {
            self.collect_garbage();
        }
        if self.is_full() {
            return Err(self.end(Ended::Memory));
        }
        Ok(())
    }
    fn is_full(&self) -> bool {
        let heap = &self.heap;
        heap.bytes > self.limits.heap
            || heap.beside > self.beside_limit
            || heap.code > heap.most_code
    }
    /// Lets the heap grow by so much and no more until [`Vm::take_back`]: for
    /// scripts that may not have all the room that is left.
    pub fn lend(&mut self, room: usize) -> Lent {
        let heap = &mut self.heap;
        let lent = Lent {
            heap: self.limits.heap,
            threshold: heap.threshold,
            bytes: heap.bytes + heap.code,
            collections: heap.collections,
        };
        self.limits.heap = lent.heap.min(heap.bytes.saturating_add(room));
        heap.threshold = lent.threshold.min(self.limits.heap);
        lent
    }
    /// How many bytes there are more than before, if that is still known: not
    /// once garbage was collected.
    pub fn take_back(&mut self, lent: Lent) -> Option<usize> {
        self.limits.heap = lent.heap;
        let heap = &mut self.heap;
        if heap.collections != lent.collections {
            heap.threshold = Self::next_due(heap.live, 2 << 20, lent.heap);
            return None;
        }
        heap.threshold = lent.threshold;
        Some((heap.bytes + heap.code).saturating_sub(lent.bytes))
    }
    /// Lets scripts run again after [`crate::heap::Heap::shut`], if what filled
    /// the heap is gone. To be asked after a collection.
    pub fn reopen(&mut self) -> bool {
        self.heap.is_shut &= self.is_full();
        !self.heap.is_shut && !self.is_full()
    }
    /// How many bytes may be there before the next collection, which takes as
    /// long as there are things to keep: with few of them it would come round
    /// too often for what it gives back.
    fn next_due(now: usize, least: usize, limit: usize) -> usize {
        // Where there is a lot of room more of it may lie about. Without a limit
        // nothing is known about that.
        let least = match limit {
            usize::MAX => least,
            _ => least.max(limit >> 5),
        };
        let twice = now.saturating_add(now.max(least));
        // A heap that is nearly full may go a little over its limit, as a page
        // would do nothing but collect otherwise.
        let over = limit.saturating_add(limit >> 5);
        let room = now.saturating_add((limit >> 3).clamp(1 << 20, 8 << 20));
        let last = room.min(over).max(limit).max(now.saturating_add(1 << 20));
        twice.min(last)
    }
    /// Says when to collect again.
    fn set_due(&mut self) {
        let heap = &mut self.heap;
        heap.beside_threshold = Self::next_due(heap.beside, 4 << 20, self.beside_limit);
        heap.threshold = Self::next_due(heap.bytes, 2 << 20, self.limits.heap);
        heap.live = heap.bytes;
    }

    pub fn collect_garbage(&mut self) {
        let mut m = self.heap.marker();
        for v in self.stack.part(0, self.sp.min(STACK)) {
            self.heap.follow(std::slice::from_ref(&v.get()), &mut m);
        }
        for f in self.frames.iter() {
            f.trace(&mut m);
        }
        self.trace_realms(&mut m);
        self.agents.trace(&mut m);
        for j in &self.jobs {
            j.trace(&mut m);
        }
        self.heap.follow(&self.kept, &mut m);
        self.parked.iter().for_each(|p| p.trace(&mut m));
        for &(p, v) in &self.unhandled {
            m.object(p);
            m.value(v);
        }
        let mut host = self.host.take();
        if let Some(h) = &mut host {
            h.trace(&mut m);
        }
        loop {
            self.heap.mark(&mut m);
            if self.trace_reached(&mut m) {
                continue;
            }
            if !host.as_mut().is_some_and(|h| h.trace_more(&mut m)) {
                break;
            }
        }
        if let Some(h) = &mut host {
            h.swept(&m);
            self.heap.beside = h.weigh();
        }
        self.host = host;
        self.sweep_realms(&m);
        // Shape numbers are written into compiled code; clearing them costs
        // every remembered place in the program, so it waits until enough
        // shapes have been made to be worth it.
        let shape_bytes = self.heap.shapes.retained_bytes(&m.shapes, self.limits.heap);
        // Most pages never come so far, and need not be slower for it.
        self.heap.is_short = self.heap.live > self.limits.heap / 2;
        let finished = self.heap.sweep_counted(&m, shape_bytes);
        if shape_bytes.is_none() {
            self.targets.clear();
            self.ordinary = crate::builtins::function::Ordinary::NOTHING;
            for f in &self.funcs {
                f.forget_shapes();
            }
        }
        for (registry, held) in finished {
            let cleanup = match &self.heap.head(registry).kind {
                Kind::Finalization(f) => f.cleanup,
                _ => continue,
            };
            self.jobs.push_back(Job::Call {
                func: cleanup,
                args: vec![held],
                by_script: false,
            });
        }
        // What waits for its turn is memory a script has asked for as well.
        self.heap.bytes += self.jobs.len() * (std::mem::size_of::<Job>() + 32);
        self.heap.bytes += self.parked.as_ref().map_or(0, crate::Parked::weigh);
        self.set_due();
    }

    /// Forgets what functions that are done have left in their registers. The
    /// next one has its own in the same place and does not clear them, and a
    /// collection that comes while it runs takes all of them for in use. To be
    /// called when no script runs, by a host that is done with whoever ran.
    pub fn clear_registers(&mut self) {
        if !self.frames.is_empty() {
            return;
        }
        // Those of a call follow on the last one's. So many that nobody has
        // used mean that there are no more.
        let mut unused = 0;
        for v in self.stack.part(self.sp, STACK.saturating_sub(self.sp)) {
            unused = if v.get() == Value::ZERO {
                unused + 1
            } else {
                0
            };
            if unused > 1024 {
                break;
            }
            v.set(Value::ZERO);
        }
    }

    // ---- Making things ----

    /// The shape of an empty object with this prototype.
    #[inline]
    pub fn shape_of(&mut self, proto: Obj) -> ShapeId {
        if !proto.is_none() {
            self.heap.obj_mut(proto).flags |= flag::PROTOTYPE;
        }
        self.heap.shapes.root(proto)
    }
    /// Who answers for the keys of [`Kind::Page`] objects of a class.
    pub(crate) fn host_class(&self, class: u16) -> Option<&HostClass> {
        if class == crate::builtins::intl::EMPTY {
            return Some(&crate::builtins::intl::FILL);
        }
        self.host_classes.get(usize::from(class))?.as_ref()
    }
    /// `{}`
    pub fn new_object(&mut self) -> Obj {
        self.new_with(self.intr.object_proto, Kind::PLAIN)
    }
    /// An object of some kind. `proto` may be [`Obj::NONE`].
    pub fn new_with(&mut self, proto: Obj, kind: Kind) -> Obj {
        let mut shape = self.shape_of(proto);
        if matches!(kind, Kind::Proxy(_) | Kind::Namespace(_)) {
            // These answer for themselves, so they must never look like an
            // ordinary object to a place that remembers shapes.
            shape = self.heap.shapes.make_own(shape);
        }
        let mut o = Object::new(shape, kind);
        o.flags = match &o.kind {
            Kind::Array(_) => flag::INSIDE,
            Kind::StringObject(_)
            | Kind::Typed(_)
            | Kind::MappedArguments(_)
            | Kind::Proxy(_)
            | Kind::Namespace(_) => flag::EXOTIC,
            Kind::Page { class, .. } if self.host_class(*class).is_some() => flag::EXOTIC,
            _ => 0,
        };
        self.heap.object(o)
    }
    /// An ordinary object whose properties the host puts in when they are
    /// first asked for, by way of [`Vm::on_fill`]. Most of a host's
    /// prototypes are never looked at by a program.
    pub fn new_unfilled(&mut self, proto: Obj) -> Obj {
        let shape = self.shape_of(proto);
        // Nothing remembered about other empty objects may count for it.
        let shape = self.heap.shapes.make_own(shape);
        let mut o = Object::new(shape, Kind::PLAIN);
        o.flags = flag::EXOTIC | flag::LAZY;
        self.heap.object(o)
    }
    /// How many native functions have been written down.
    pub fn count_natives(&self) -> usize {
        self.natives.len()
    }
    /// Whether nothing has asked for the properties of such an object yet.
    pub fn is_unfilled(&self, o: Obj) -> bool {
        let ob = self.heap.obj(o);
        ob.has(flag::LAZY) && matches!(ob.kind, Kind::Plain)
    }
    /// Runs what makes native functions that were made before, from the
    /// `from`th on and in the same order, so that they are not written down
    /// twice. Gives the place of the first one.
    pub fn natives_again(&mut self, from: Option<usize>, run: impl FnOnce(&mut Vm)) -> usize {
        let start = from.unwrap_or(self.natives.len());
        let before = std::mem::replace(&mut self.native_next, from);
        run(self);
        self.native_next = before;
        start
    }
    pub fn new_array(&mut self, elems: Vec<Value>) -> Obj {
        let shape = self.shape_of(self.intr.array_proto);
        let mut o = Object::list(shape, elems.len() as u32);
        self.heap.hold(&mut o, elems);
        self.heap.object(o)
    }
    pub fn new_str(&mut self, s: &str) -> Value {
        if s.is_ascii() {
            self.heap.string(View::Latin1(s.as_bytes())).into()
        } else {
            let units: Vec<u16> = s.encode_utf16().collect();
            self.heap.string(View::Wide(&units)).into()
        }
    }
    pub fn new_units(&mut self, s: Vec<u16>) -> Value {
        let s = self.heap.raw_units(s);
        self.root(s.into())
    }
    pub fn new_latin1(&mut self, s: Vec<u8>) -> Value {
        let s = self.heap.raw_latin1(s);
        self.root(s.into())
    }
    /// The string for a key. A symbol gives an empty string.
    pub fn atom_str(&mut self, a: Atom) -> Value {
        let s = self.heap.name(a);
        self.root(s.into())
    }
    /// A key as a value: a symbol stays one, everything else is a string.
    pub fn atom_value(&mut self, a: Atom) -> Value {
        if a.is_symbol() {
            Value::symbol(a)
        } else {
            self.atom_str(a)
        }
    }
    pub fn new_big(&mut self, n: BigInt) -> Value {
        self.heap.big(n).into()
    }
    pub fn big(&self, b: Big) -> &BigInt {
        self.heap.bigint(b)
    }
    pub fn concat(&mut self, a: Str, b: Str) -> Res<Str> {
        if self.heap.str_len(a) + self.heap.str_len(b) > MAX_STRING {
            return Err(self.range_error("Invalid string length"));
        }
        let s = self.heap.raw_concat(a, b);
        self.root(s.into());
        Ok(s)
    }
    pub fn intern(&mut self, s: &str) -> Atom {
        self.heap.atoms.intern_str(s)
    }

    // ---- Setting up the library ----

    /// A native function object that is not a constructor.
    pub fn new_native(&mut self, name: Atom, length: u8, run: NativeFn) -> Obj {
        self.new_native_data(name, length, run, 0)
    }
    /// The same, with a number the function finds in [`Call::data`].
    pub fn new_native_data(&mut self, name: Atom, length: u8, run: NativeFn, data: u32) -> Obj {
        let id = self.register(name, length, run);
        let shape = self.shape_of(self.intr.function_proto);
        let mut o = Object::new(shape, Kind::Native { id, data });
        o.flags = flag::CALLABLE | flag::LAZY;
        self.heap.object(o)
    }
    /// Registers a native function to be used by many short-lived objects
    /// (promise resolvers and the like); see [`Vm::new_closure`].
    pub fn register(&mut self, name: Atom, length: u8, run: NativeFn) -> u32 {
        if let Some(at) = self.native_next {
            // The first time some may have been written down in between that
            // are not asked for again.
            const AHEAD: usize = 200;
            let rest = self.natives.get(at..).unwrap_or_default();
            let found = rest.iter().take(AHEAD).position(|n| {
                n.name == name && n.length == length && std::ptr::fn_addr_eq(n.run, run)
            });
            if let Some(i) = found {
                self.native_next = Some(at + i + 1);
                return (at + i) as u32;
            }
        }
        self.natives.push(NativeInfo { run, name, length });
        self.natives.len() as u32 - 1
    }
    /// A function object around a registered native function, carrying values
    /// it reads with [`Vm::captured`] and [`Vm::set_captured`].
    pub fn new_closure(&mut self, id: u32, values: Vec<Value>) -> Obj {
        let shape = self.shape_of(self.intr.function_proto);
        let mut o = Object::new(shape, Kind::NativeWith(Box::new((id, values))));
        o.flags = flag::CALLABLE | flag::LAZY;
        self.heap.object(o)
    }
    pub fn captured(&self, c: &Call, i: usize) -> Value {
        match &self.heap.head(c.func).kind {
            Kind::NativeWith(b) => b.1[i],
            _ => Value::UNDEFINED,
        }
    }
    /// All that a native closure keeps.
    pub fn captured_all(&self, c: &Call) -> Vec<Value> {
        match &self.heap.head(c.func).kind {
            Kind::NativeWith(b) => b.1.to_vec(),
            _ => Vec::new(),
        }
    }
    pub fn set_captured(&mut self, c: &Call, i: usize, v: Value) {
        if let Kind::NativeWith(b) = &mut self.heap.obj_mut(c.func).kind {
            b.1[i] = v;
        }
    }
    /// Adds a method: writable, configurable, not enumerable.
    pub fn def_fn(&mut self, target: Obj, name: &str, length: u8, run: NativeFn) -> Obj {
        let key = self.intern(name);
        let f = self.new_native(key, length, run);
        self.put_new(target, key, f.into(), attr::HIDDEN);
        f
    }
    /// The same with a number for [`Call::data`], for functions that share code.
    pub fn def_fn_data(
        &mut self,
        target: Obj,
        name: &str,
        length: u8,
        run: NativeFn,
        data: u32,
    ) -> Obj {
        let key = self.intern(name);
        let f = self.new_native_data(key, length, run, data);
        self.put_new(target, key, f.into(), attr::HIDDEN);
        f
    }
    /// A method under a symbol, whose `name` is given.
    pub fn def_symbol_fn(
        &mut self,
        target: Obj,
        key: Atom,
        name: &str,
        length: u8,
        run: NativeFn,
    ) -> Obj {
        let name = self.intern(name);
        let f = self.new_native(name, length, run);
        self.put_new(target, key, f.into(), attr::HIDDEN);
        f
    }
    /// An accessor without a setter; the function's name is `get <name>`.
    pub fn def_getter(&mut self, target: Obj, key: Atom, run: NativeFn) -> Obj {
        self.def_accessor(target, key, Some(run), None)
    }
    pub fn def_accessor(
        &mut self,
        target: Obj,
        key: Atom,
        get: Option<NativeFn>,
        set: Option<NativeFn>,
    ) -> Obj {
        let text = if key.is_symbol() {
            format!("[{}]", self.heap.atoms.text(key))
        } else {
            self.heap.atoms.text(key)
        };
        let make = |vm: &mut Vm, run: Option<NativeFn>, word: &str, n| match run {
            Some(run) => {
                let name = vm.intern(&format!("{word} {text}"));
                Value::object(vm.new_native(name, n, run))
            }
            None => Value::UNDEFINED,
        };
        let g = make(self, get, "get", 0);
        let s = make(self, set, "set", 1);
        let pair = self.heap.pair(g, s);
        self.put_new(target, key, pair, attr::C | attr::ACCESSOR);
        g.as_object().or(s.as_object()).unwrap_or(Obj::NONE)
    }
    pub fn def_value(&mut self, target: Obj, name: &str, v: Value, attrs: u8) {
        let key = self.intern(name);
        self.put_new(target, key, v, attrs);
    }
    /// `target[Symbol.toStringTag]`, configurable only.
    pub fn def_tag(&mut self, target: Obj, tag: &str) {
        let v = self.new_str(tag);
        self.put_new(target, sym::TO_STRING_TAG, v, attr::C);
    }
    /// A constructor `name` with `prototype`, put on the global object. The
    /// two are linked both ways.
    pub fn def_class(&mut self, name: &str, length: u8, run: NativeFn, proto: Obj) -> Obj {
        let f = self.new_class(name, length, run, proto);
        self.def_value(self.global, name, f.into(), attr::HIDDEN);
        f
    }
    /// The same without the global name.
    pub fn new_class(&mut self, name: &str, length: u8, run: NativeFn, proto: Obj) -> Obj {
        let key = self.intern(name);
        let f = self.new_native(key, length, run);
        self.heap.obj_mut(f).flags |= flag::CONSTRUCTOR;
        if !proto.is_none() {
            self.write_lazy(f);
            self.put_new(f, Atom::PROTOTYPE, proto.into(), 0);
            self.put_new(proto, Atom::CONSTRUCTOR, f.into(), attr::HIDDEN);
        }
        f
    }

    // ---- Errors ----

    /// An error object with a message and the place it was made.
    pub fn new_error(&mut self, proto: Obj, message: &str) -> Obj {
        let e = self.new_error_with(proto, None);
        let m = self.new_str(message);
        self.put_new(e, Atom::MESSAGE, m, attr::HIDDEN);
        e
    }
    /// An error object without properties, for a host's own kinds of error.
    /// [`Vm::host_data`] finds what it was given.
    pub fn new_error_with(&mut self, proto: Obj, host: Option<Box<dyn HostData>>) -> Obj {
        let trace = self.trace_here();
        self.new_with(
            proto,
            Kind::Error(Box::new(ErrorData {
                trace,
                host,
                place: None,
            })),
        )
    }
    #[cold]
    pub fn type_error(&mut self, message: &str) -> Throw {
        let p = self.intr.type_error_proto;
        Throw(self.new_error(p, message).into())
    }
    #[cold]
    pub fn range_error(&mut self, message: &str) -> Throw {
        let p = self.intr.range_error_proto;
        Throw(self.new_error(p, message).into())
    }
    #[cold]
    pub fn reference_error(&mut self, message: &str) -> Throw {
        let p = self.intr.reference_error_proto;
        Throw(self.new_error(p, message).into())
    }
    #[cold]
    pub fn syntax_error(&mut self, message: &str) -> Throw {
        let p = self.intr.syntax_error_proto;
        Throw(self.new_error(p, message).into())
    }

    /// A short rendering of a value for error messages.
    pub fn show(&mut self, v: Value) -> String {
        match v.unpack() {
            V::String(s) => {
                let t = self.heap.text(s);
                if t.chars().count() > 60 {
                    format!("\"{}...\"", t.chars().take(60).collect::<String>())
                } else {
                    format!("\"{t}\"")
                }
            }
            V::Object(o) => {
                if self.is_callable(v) {
                    let name = match self.heap.obj(o).kind {
                        Kind::Closure { func, .. } => self.funcs[func as usize].name,
                        _ => Atom::NONE,
                    };
                    let name = if name.is_none() {
                        String::new()
                    } else {
                        format!(" {}", self.heap.atoms.text(name))
                    };
                    format!("function{name}")
                } else if matches!(self.heap.obj(o).kind, Kind::Array(_)) {
                    "an array".into()
                } else {
                    "an object".into()
                }
            }
            V::Symbol(a) => format!("Symbol({})", self.heap.atoms.text(a)),
            V::BigInt(b) => format!("{}n", self.big(b).to_string_radix(10)),
            V::Double(x) => number::to_string(x),
            V::Int(n) => n.to_string(),
            V::Bool(b) => b.to_string(),
            V::Null => "null".into(),
            V::Undefined | V::Internal => "undefined".into(),
        }
    }

    // ---- Questions about values ----

    pub fn is_callable(&self, v: Value) -> bool {
        v.as_object()
            .is_some_and(|o| self.heap.obj(o).has(flag::CALLABLE))
    }
    pub fn is_constructor(&self, v: Value) -> bool {
        v.as_object()
            .is_some_and(|o| self.heap.obj(o).has(flag::CONSTRUCTOR))
    }
    /// `Array.isArray`: looks through proxies.
    pub fn is_array(&mut self, v: Value) -> Res<bool> {
        let mut at = match v.as_object() {
            Some(o) => o,
            None => return Ok(false),
        };
        loop {
            match &self.heap.head(at).kind {
                Kind::Array(_) => return Ok(true),
                Kind::Proxy(p) => {
                    if p.target.is_none() {
                        return Err(self.type_error("The proxy has been revoked"));
                    }
                    at = p.target;
                }
                _ => return Ok(false),
            }
        }
    }
    #[inline]
    pub fn truthy(&self, v: Value) -> bool {
        match v.unpack() {
            V::Undefined | V::Null | V::Internal => false,
            V::Bool(b) => b,
            V::Int(n) => n != 0,
            V::Double(x) => x != 0.0 && !x.is_nan(),
            V::String(s) => self.heap.str_len(s) != 0,
            V::Symbol(_) => true,
            V::BigInt(b) => !self.big(b).is_zero(),
            V::Object(o) => !self.heap.obj(o).has(flag::MASQUERADES),
        }
    }
    pub fn type_of(&self, v: Value) -> Atom {
        match v.unpack() {
            V::Undefined | V::Internal => Atom::UNDEFINED,
            V::Null => Atom::OBJECT,
            V::Bool(_) => Atom::BOOLEAN,
            V::Int(_) | V::Double(_) => Atom::NUMBER,
            V::String(_) => Atom::STRING,
            V::Symbol(_) => Atom::SYMBOL,
            V::BigInt(_) => Atom::BIGINT,
            V::Object(o) => {
                let f = self.heap.obj(o).flags;
                if f & flag::MASQUERADES != 0 {
                    Atom::UNDEFINED
                } else if f & flag::CALLABLE != 0 {
                    Atom::FUNCTION
                } else {
                    Atom::OBJECT
                }
            }
        }
    }

    pub fn strict_equals(&mut self, a: Value, b: Value) -> bool {
        if let (Some(x), Some(y)) = (a.as_num(), b.as_num()) {
            return x == y;
        }
        match (a.unpack(), b.unpack()) {
            (V::String(x), V::String(y)) => self.heap.str_eq(x, y),
            (V::BigInt(x), V::BigInt(y)) => self.big(x) == self.big(y),
            _ => a == b,
        }
    }
    pub fn same_value_zero(&mut self, a: Value, b: Value) -> bool {
        if let (Some(x), Some(y)) = (a.as_num(), b.as_num()) {
            return x == y || (x.is_nan() && y.is_nan());
        }
        self.strict_equals(a, b)
    }
    pub fn same_value(&mut self, a: Value, b: Value) -> bool {
        if let (Some(x), Some(y)) = (a.as_num(), b.as_num()) {
            return if x.is_nan() {
                y.is_nan()
            } else {
                x == y && x.is_sign_negative() == y.is_sign_negative()
            };
        }
        self.strict_equals(a, b)
    }
    pub fn loose_equals(&mut self, a: Value, b: Value) -> Res<bool> {
        if a.is_nullish() || b.is_nullish() {
            let odd = |vm: &Vm, v: Value| {
                v.as_object()
                    .is_some_and(|o| vm.heap.obj(o).has(flag::MASQUERADES))
            };
            return Ok((a.is_nullish() || odd(self, a)) && (b.is_nullish() || odd(self, b)));
        }
        match (a.unpack(), b.unpack()) {
            (V::Object(_), V::Object(_)) => Ok(a == b),
            (V::Object(_), _) => {
                let p = self.to_primitive(a, Hint::Default)?;
                self.loose_equals(p, b)
            }
            (_, V::Object(_)) => {
                let p = self.to_primitive(b, Hint::Default)?;
                self.loose_equals(a, p)
            }
            (V::Bool(x), _) if !b.is_bool() => self.loose_equals(Value::int(i32::from(x)), b),
            (_, V::Bool(y)) if !a.is_bool() => self.loose_equals(a, Value::int(i32::from(y))),
            (V::String(s), V::Int(_) | V::Double(_)) => {
                Ok(number::string_to_number(self.heap.view(s)) == b.as_num().unwrap_or(f64::NAN))
            }
            (V::Int(_) | V::Double(_), V::String(s)) => {
                Ok(number::string_to_number(self.heap.view(s)) == a.as_num().unwrap_or(f64::NAN))
            }
            (V::BigInt(x), V::Int(_) | V::Double(_)) => {
                Ok(self.big(x).cmp_f64(b.as_num().unwrap_or(f64::NAN))
                    == Some(std::cmp::Ordering::Equal))
            }
            (V::Int(_) | V::Double(_), V::BigInt(y)) => {
                Ok(self.big(y).cmp_f64(a.as_num().unwrap_or(f64::NAN))
                    == Some(std::cmp::Ordering::Equal))
            }
            (V::BigInt(x), V::String(s)) | (V::String(s), V::BigInt(x)) => {
                let n = BigInt::string_to_bigint(self.heap.view(s));
                Ok(n.is_some_and(|n| n == *self.big(x)))
            }
            _ => Ok(self.strict_equals(a, b)),
        }
    }

    // ---- Conversions ----

    pub fn to_primitive(&mut self, v: Value, hint: Hint) -> Res<Value> {
        let Some(o) = v.as_object() else { return Ok(v) };
        let exotic = self.get(o, sym::TO_PRIMITIVE)?;
        if !exotic.is_nullish() {
            if !self.is_callable(exotic) {
                return Err(self.type_error("Symbol.toPrimitive is not a function"));
            }
            let word = match hint {
                Hint::Default => Atom::DEFAULT,
                Hint::Number => Atom::NUMBER,
                Hint::String => Atom::STRING,
            };
            let word = self.atom_str(word);
            let r = self.call(exotic, v, &[word])?;
            if r.is_object() {
                return Err(self.type_error("Cannot convert object to primitive value"));
            }
            return Ok(r);
        }
        let order = if hint == Hint::String {
            [Atom::TO_STRING, Atom::VALUE_OF]
        } else {
            [Atom::VALUE_OF, Atom::TO_STRING]
        };
        for name in order {
            let f = self.get(o, name)?;
            if self.is_callable(f) {
                let r = self.call(f, v, &[])?;
                if !r.is_object() {
                    return Ok(r);
                }
            }
        }
        Err(self.type_error("Cannot convert object to primitive value"))
    }
    /// `ToNumber`. A BigInt is an error.
    #[inline]
    pub fn to_number(&mut self, v: Value) -> Res<f64> {
        if let Some(x) = v.as_num() {
            return Ok(x);
        }
        self.to_number_slow(v)
    }
    fn to_number_slow(&mut self, v: Value) -> Res<f64> {
        match v.unpack() {
            V::Undefined | V::Internal => Ok(f64::NAN),
            V::Null => Ok(0.0),
            V::Bool(b) => Ok(f64::from(u8::from(b))),
            V::String(s) => {
                self.heap.work(self.heap.str_len(s));
                Ok(number::string_to_number(self.heap.view(s)))
            }
            V::Symbol(_) => Err(self.type_error("Cannot convert a Symbol value to a number")),
            V::BigInt(_) => Err(self.type_error("Cannot convert a BigInt value to a number")),
            V::Object(_) => {
                let p = self.to_primitive(v, Hint::Number)?;
                self.to_number(p)
            }
            V::Int(n) => Ok(f64::from(n)),
            V::Double(x) => Ok(x),
        }
    }
    /// `ToNumeric`: a number value or a BigInt value.
    pub fn to_numeric(&mut self, v: Value) -> Res<Value> {
        if v.is_number() || v.is_bigint() {
            return Ok(v);
        }
        let p = self.to_primitive(v, Hint::Number)?;
        if p.is_bigint() {
            return Ok(p);
        }
        Ok(Value::num(self.to_number(p)?))
    }
    pub fn to_int32(&mut self, v: Value) -> Res<i32> {
        match v.as_int() {
            Some(n) => Ok(n),
            None => Ok(number::to_int32(self.to_number(v)?)),
        }
    }
    pub fn to_uint32(&mut self, v: Value) -> Res<u32> {
        Ok(self.to_int32(v)? as u32)
    }
    /// `ToIntegerOrInfinity`; never gives -0.
    pub fn to_integer(&mut self, v: Value) -> Res<f64> {
        if let Some(n) = v.as_int() {
            return Ok(f64::from(n));
        }
        let x = self.to_number(v)?;
        Ok(if x.is_nan() { 0.0 } else { x.trunc() + 0.0 })
    }
    /// `ToLength`
    pub fn to_length(&mut self, v: Value) -> Res<f64> {
        Ok(self.to_integer(v)?.clamp(0.0, MAX_SAFE))
    }
    /// `ToIndex`
    pub fn to_index(&mut self, v: Value) -> Res<usize> {
        let x = self.to_integer(v)?;
        if !(0.0..=MAX_SAFE).contains(&x) {
            return Err(self.range_error("Index out of range"));
        }
        Ok(if x > usize::MAX as f64 {
            usize::MAX
        } else {
            x as usize
        })
    }
    /// A relative start or end, as `slice` takes it, within `0..=len`.
    pub fn to_relative(&mut self, v: Value, len: f64, missing: f64) -> Res<f64> {
        if v.is_undefined() {
            return Ok(missing);
        }
        let x = self.to_integer(v)?;
        Ok(if x < 0.0 {
            (len + x).max(0.0)
        } else {
            x.min(len)
        })
    }
    #[inline]
    pub fn to_string(&mut self, v: Value) -> Res<Str> {
        if let Some(s) = v.as_string() {
            return Ok(s);
        }
        self.to_string_slow(v)
    }
    fn to_string_slow(&mut self, v: Value) -> Res<Str> {
        let s = match v.unpack() {
            V::String(s) => return Ok(s),
            V::Int(n) => {
                if (0..10).contains(&n) {
                    return Ok(self.heap.char(b'0' + n as u8));
                }
                let mut buf = [0; 12];
                let text = number::write_int(n, &mut buf);
                self.heap.raw_string(View::Latin1(text.as_bytes()))
            }
            V::Double(x) => {
                let text = number::to_string(x);
                self.heap.raw_string(View::Latin1(text.as_bytes()))
            }
            V::Undefined | V::Internal => self.heap.name(Atom::UNDEFINED),
            V::Null => self.heap.name(Atom::NULL),
            V::Bool(true) => self.heap.name(Atom::TRUE),
            V::Bool(false) => self.heap.name(Atom::FALSE),
            V::Symbol(_) => {
                return Err(self.type_error("Cannot convert a Symbol value to a string"))
            }
            V::BigInt(b) => {
                // Dividing it again and again takes longer than its length says.
                self.heap.work(self.big(b).bit_length() as usize * 32);
                let text = self.big(b).to_string_radix(10);
                self.heap.raw_string(View::Latin1(text.as_bytes()))
            }
            V::Object(_) => {
                let p = self.to_primitive(v, Hint::String)?;
                return self.to_string(p);
            }
        };
        self.root(s.into());
        Ok(s)
    }
    /// `ToString` for the host's use, lone surrogates replaced.
    pub fn to_text(&mut self, v: Value) -> Res<String> {
        let s = self.to_string(v)?;
        Ok(self.heap.text(s))
    }
    /// `ToPropertyKey`
    #[inline]
    pub fn to_key(&mut self, v: Value) -> Res<Atom> {
        if let Some(i) = v.as_index() {
            // Minus zero has the key "0" as well.
            return Ok(Atom::from_index(i));
        }
        if let Some(s) = v.as_string() {
            return Ok(self.heap.str_atom(s));
        }
        self.to_key_slow(v)
    }
    fn to_key_slow(&mut self, v: Value) -> Res<Atom> {
        if let Some(a) = v.as_symbol() {
            return Ok(a);
        }
        let p = self.to_primitive(v, Hint::String)?;
        if let Some(a) = p.as_symbol() {
            return Ok(a);
        }
        let s = self.to_string(p)?;
        Ok(self.heap.str_atom(s))
    }
    /// The key for a whole number that may be past the largest array index.
    pub fn index_key(&mut self, i: f64) -> Atom {
        if i < 2_147_483_648.0 {
            Atom::from_index(i as u32)
        } else {
            let text = number::to_string(i);
            self.heap.atoms.intern(View::Latin1(text.as_bytes()))
        }
    }
    pub fn to_object(&mut self, v: Value) -> Res<Obj> {
        let (proto, kind) = match v.unpack() {
            V::Object(o) => return Ok(o),
            V::Undefined | V::Null | V::Internal => {
                return Err(self.type_error("Cannot convert undefined or null to object"));
            }
            V::Bool(b) => (self.intr.boolean_proto, Kind::Boolean(b)),
            V::Int(n) => (self.intr.number_proto, Kind::number(f64::from(n))),
            V::Double(x) => (self.intr.number_proto, Kind::number(x)),
            V::String(s) => (self.intr.string_proto, Kind::StringObject(s)),
            V::Symbol(a) => (self.intr.symbol_proto, Kind::SymbolObject(a)),
            V::BigInt(b) => (self.intr.bigint_proto, Kind::BigIntObject(b)),
        };
        Ok(self.new_with(proto, kind))
    }
    /// `ToBigInt`
    pub fn to_bigint(&mut self, v: Value) -> Res<Big> {
        let p = self.to_primitive(v, Hint::Number)?;
        match p.unpack() {
            V::BigInt(b) => Ok(b),
            V::Bool(b) => Ok(self.heap.big(BigInt::from_i64(i64::from(b)))),
            V::String(s) => match BigInt::string_to_bigint(self.heap.view(s)) {
                Some(n) => Ok(self.heap.big(n)),
                None => Err(self.syntax_error("Cannot convert string to a BigInt")),
            },
            _ => {
                let t = self.show(p);
                Err(self.type_error(&format!("Cannot convert {t} to a BigInt")))
            }
        }
    }
    /// The value weak collections use for a key, if it can be one.
    pub fn weak_key(&self, v: Value) -> Option<WeakKey> {
        match v.unpack() {
            V::Object(o) => Some(WeakKey::Object(o.0)),
            V::Symbol(a) if !self.heap.atoms.symbol(a).registered => Some(WeakKey::Symbol(a.0)),
            _ => None,
        }
    }

    // ---- Calling ----

    /// `func` as something to call, or the usual complaint.
    pub fn callable(&mut self, v: Value) -> Res<Value> {
        if self.is_callable(v) {
            Ok(v)
        } else {
            let t = self.show(v);
            Err(self.type_error(&format!("{t} is not a function")))
        }
    }
    /// `GetMethod`: `None` for undefined and null, an error for anything
    /// else that cannot be called.
    /// The number and class of one of the host's own things.
    #[inline]
    pub fn page_thing(&self, v: Value) -> Option<(u16, u32)> {
        match self.heap.obj(v.as_object()?).kind {
            Kind::Page { class, id } => Some((class, id)),
            _ => None,
        }
    }
    /// What the host attached to an object, when it is of this type.
    #[inline]
    pub fn host_data<T: 'static>(&self, v: Value) -> Option<&T> {
        match &self.heap.head(v.as_object()?).kind {
            Kind::Host(b) => b.as_any().downcast_ref(),
            Kind::Error(e) => e.host.as_ref()?.as_any().downcast_ref(),
            _ => None,
        }
    }
    #[inline]
    pub fn host_data_mut<T: 'static>(&mut self, v: Value) -> Option<&mut T> {
        match &mut self.heap.obj_mut(v.as_object()?).kind {
            Kind::Host(b) => b.as_any_mut().downcast_mut(),
            Kind::Error(e) => e.host.as_mut()?.as_any_mut().downcast_mut(),
            _ => None,
        }
    }

    pub fn method(&mut self, v: Value, key: Atom) -> Res<Option<Value>> {
        let f = self.get_v(v, key)?;
        if f.is_nullish() {
            return Ok(None);
        }
        if !self.is_callable(f) {
            let name = self.heap.atoms.text(key);
            return Err(self.type_error(&format!("{name} is not a function")));
        }
        Ok(Some(f))
    }
    /// `v[key](...args)`
    pub fn invoke(&mut self, v: Value, key: Atom, args: &[Value]) -> Res<Value> {
        let f = self.get_v(v, key)?;
        if !self.is_callable(f) {
            let name = self.heap.atoms.text(key);
            return Err(self.type_error(&format!("{name} is not a function")));
        }
        self.call(f, v, args)
    }
    /// `SpeciesConstructor`
    pub fn species(&mut self, o: Obj, default: Obj) -> Res<Obj> {
        let c = self.get(o, Atom::CONSTRUCTOR)?;
        if c.is_undefined() {
            return Ok(default);
        }
        let Some(c) = c.as_object() else {
            return Err(self.type_error("constructor is not an object"));
        };
        let s = self.get(c, sym::SPECIES)?;
        if s.is_nullish() {
            return Ok(default);
        }
        if self.is_constructor(s) {
            return Ok(s.as_object().unwrap_or(default));
        }
        Err(self.type_error("Symbol.species is not a constructor"))
    }
    /// The prototype for an object made by `new_target`, or the default when
    /// that has none (or there was no `new`).
    pub fn proto_from(&mut self, new_target: Value, default: fn(&Intrinsics) -> Obj) -> Res<Obj> {
        if let Some(nt) = new_target.as_object() {
            let p = self.get(nt, Atom::PROTOTYPE)?;
            if let Some(p) = p.as_object() {
                return Ok(p);
            }
            let realm = self.function_realm(nt)?;
            return Ok(default(self.intrinsics_of(realm)));
        }
        Ok(default(&self.intr))
    }
    /// `CreateListFromArrayLike`
    pub fn list_from(&mut self, v: Value) -> Res<Vec<Value>> {
        let Some(o) = v.as_object() else {
            return Err(self.type_error("The arguments must be given as an object like an array"));
        };
        if let Some(list) = self.plain_copy(o)? {
            return Ok(list);
        }
        let len = self.length_of(o)?;
        if len > 65_536.0 {
            return Err(self.range_error("Too many arguments"));
        }
        let mut list = Vec::with_capacity(len as usize);
        for i in 0..len as u32 {
            list.push(self.get(o, Atom::from_index(i))?);
        }
        Ok(list)
    }
    /// A copy of an array's elements when reading them one by one could not
    /// be told apart: dense, with holes giving undefined only if nothing on
    /// the prototypes has an index.
    pub fn plain_elems(&self, o: Obj) -> Option<Vec<Value>> {
        let ob = self.heap.obj(o);
        let Kind::Array(len) = ob.kind else {
            return None;
        };
        if ob.sparse.is_some()
            || ob.elems().len() != len as usize
            || ob.elems().iter().any(|v| v.is_empty())
        {
            return None;
        }
        Some(ob.elems().to_vec())
    }
    /// The same for a list that may be very long. A copy takes as much again as
    /// the array has, so there has to be room for it.
    pub fn plain_copy(&mut self, o: Obj) -> Res<Option<Vec<Value>>> {
        let all = self.heap.obj(o).elems();
        if all.len() > MANY {
            self.reserve(size_of_val(all))?;
        }
        Ok(self.plain_elems(o))
    }
    /// `ToLength(o.length)`
    pub fn length_of(&mut self, o: Obj) -> Res<f64> {
        if let Kind::Array(len) = self.heap.obj(o).kind {
            return Ok(f64::from(len));
        }
        let v = self.get(o, Atom::LENGTH)?;
        self.to_length(v)
    }

    // ---- Iterating ----

    pub fn iter_open(&mut self, v: Value) -> Res<IterRec> {
        match self.method(v, sym::ITERATOR)? {
            Some(f) => self.iter_from_method(v, f),
            None => {
                let t = self.show(v);
                Err(self.type_error(&format!("{t} is not iterable")))
            }
        }
    }
    pub fn iter_from_method(&mut self, v: Value, f: Value) -> Res<IterRec> {
        let iter = self.call(f, v, &[])?;
        if !iter.is_object() {
            return Err(self.type_error("The iterator is not an object"));
        }
        let next = self.get_v(iter, Atom::NEXT)?;
        Ok(IterRec { iter, next })
    }
    /// The iterator `for await` would use: a synchronous one is wrapped.
    pub fn iter_open_async(&mut self, v: Value) -> Res<IterRec> {
        match self.method(v, sym::ASYNC_ITERATOR)? {
            Some(f) => self.iter_from_method(v, f),
            None => self.iter_open_wrapped(v),
        }
    }
    /// The same for what is known to have no asynchronous iterator.
    pub fn iter_open_wrapped(&mut self, v: Value) -> Res<IterRec> {
        let r = self.iter_open(v)?;
        crate::builtins::iterator::async_from_sync(self, r)
    }
    /// The next value, or `None` at the end.
    pub fn iter_step(&mut self, r: &IterRec) -> Res<Option<Value>> {
        // Iterators need not end, and those of the library run no script that
        // would notice the time.
        self.tick()?;
        // The library's own array iterator needs no result objects.
        if r.next == Value::object(self.intr.array_iterator_next) {
            if let Some(o) = r.iter.as_object() {
                if let Some(answer) = crate::builtins::array::fast_next(self, o) {
                    return answer;
                }
            }
        }
        if r.next == Value::object(self.intr.iterator_helper_next) {
            if let Some(answer) = r
                .iter
                .as_object()
                .and_then(|o| crate::builtins::iterator::fast_step(self, o))
            {
                return answer;
            }
        }
        if r.next == Value::object(self.intr.map_iterator_next)
            || r.next == Value::object(self.intr.set_iterator_next)
        {
            if let Some(answer) = r
                .iter
                .as_object()
                .and_then(|o| crate::builtins::collections::fast_next(self, o))
            {
                return Ok(answer.map(|v| self.root(v)));
            }
        }
        let res = self.call(r.next, r.iter, &[])?;
        let Some(res) = res.as_object() else {
            return Err(self.type_error("The iterator result is not an object"));
        };
        let done = self.get(res, Atom::DONE)?;
        if self.truthy(done) {
            return Ok(None);
        }
        Ok(Some(self.get(res, Atom::VALUE)?))
    }
    /// Closes an iterator that is left early because of `result`: an error
    /// there wins over one from closing.
    pub fn iter_close<T>(&mut self, r: &IterRec, result: Res<T>) -> Res<T> {
        if let Err(t) = &result {
            if t.is_stopped() {
                return result;
            }
            self.root(t.0);
        }
        let closed = match self.method(r.iter, Atom::RETURN) {
            Ok(None) => return result,
            Ok(Some(f)) => self.call(f, r.iter, &[]),
            Err(e) => Err(e),
        };
        let value = result?;
        if !closed?.is_object() {
            return Err(self.type_error("The iterator's return method did not give an object"));
        }
        Ok(value)
    }
    /// Calls `each` for every value; closes the iterator when `each` fails.
    pub fn iterate(
        &mut self,
        v: Value,
        mut each: impl FnMut(&mut Vm, Value) -> Res<()>,
    ) -> Res<()> {
        if let Some(s) = v.as_string().filter(|_| self.strings_iterate_plainly()) {
            let mut at = 0;
            while let Some((letter, size)) = self.letter(s, at) {
                let mark = self.mark();
                self.root(letter);
                let done = each(self, letter);
                if done.is_err() {
                    let iter = crate::builtins::string::new_string_iterator(self, v);
                    let next = Value::UNDEFINED;
                    return self.iter_close(&IterRec { iter, next }, done);
                }
                self.release(mark);
                self.tick()?;
                at += size;
            }
            return Ok(());
        }
        let r = self.iter_open(v)?;
        loop {
            let mark = self.mark();
            let Some(item) = self.iter_step(&r)? else {
                return Ok(());
            };
            let done = each(self, item);
            if done.is_err() {
                return self.iter_close(&r, done);
            }
            self.release(mark);
        }
    }
    /// All values of an iterable. They are protected until the native
    /// function returns.
    pub fn collect(&mut self, v: Value) -> Res<Vec<Value>> {
        if let Some(o) = v.as_object() {
            if self.iterates_plainly(o) {
                if let Some(list) = self.plain_copy(o)? {
                    return Ok(list);
                }
            }
        }
        let keep = self.new_array(Vec::new());
        self.iterate(v, |vm, item| {
            vm.heap.push_elem(keep, item);
            Ok(())
        })?;
        Ok(self.heap.take_elems(keep))
            .inspect(|list: &Vec<Value>| self.heap.temps.extend_from_slice(list))
    }
    /// Whether iterating this array gives just its elements: nobody has
    /// changed the array iterator or put one on the array.
    pub fn iterates_plainly(&mut self, o: Obj) -> bool {
        let ob = self.heap.obj(o);
        if !matches!(ob.kind, Kind::Array(_))
            || self.heap.shapes.proto(ob.shape) != self.intr.array_proto
        {
            return false;
        }
        let shape = ob.shape;
        if self.heap.shapes.get(shape).count > 0
            && self.heap.shapes.find(shape, sym::ITERATOR).is_some()
        {
            return false;
        }
        let ap = self.intr.array_proto;
        let ip = self.intr.array_iterator_proto;
        self.own_data(ap, sym::ITERATOR) == Some(self.intr.array_values.into())
            && self.own_data(ip, Atom::NEXT) == Some(self.intr.array_iterator_next.into())
    }
    /// The same for strings, which give their letters.
    pub fn strings_iterate_plainly(&mut self) -> bool {
        let (sp, ip) = (self.intr.string_proto, self.intr.string_iterator_proto);
        self.own_data(sp, sym::ITERATOR) == Some(self.intr.string_values.into())
            && self.own_data(ip, Atom::NEXT) == Some(self.intr.string_iterator_next.into())
    }
    /// What iterating a string gives at a place in it, and how many units it
    /// takes up. The value is not protected yet.
    pub(crate) fn letter(&mut self, s: crate::value::Str, at: usize) -> Option<(Value, usize)> {
        let view = self.heap.view(s);
        if at >= view.len() {
            return None;
        }
        let size = view.code_point(at).1;
        Some((self.heap.raw_substring(s, at, at + size).into(), size))
    }
    /// An own property's value when it is plain data under a named key.
    pub fn own_data(&mut self, o: Obj, key: Atom) -> Option<Value> {
        if self.is_unfilled(o) {
            self.write_lazy(o);
        }
        let shape = self.heap.obj(o).shape;
        let (slot, attrs) = self.heap.shapes.find_quick(shape, key)?;
        (attrs & attr::ACCESSOR == 0).then(|| self.heap.obj(o).slot(slot))
    }
    /// Whether an object has a property of its own under a named key, which
    /// no script and no host is asked about.
    pub fn has_plain(&mut self, o: Obj, key: Atom) -> bool {
        if self.is_unfilled(o) {
            self.write_lazy(o);
        }
        let shape = self.heap.obj(o).shape;
        self.heap.shapes.find_quick(shape, key).is_some()
    }
    /// `{ value, done }`
    pub fn iter_result(&mut self, value: Value, done: bool) -> Value {
        let o = self.new_object();
        self.put_new(o, Atom::VALUE, value, attr::ALL);
        self.put_new(o, Atom::DONE, done.into(), attr::ALL);
        o.into()
    }

    // ---- For the host ----

    pub fn set_module_loader(&mut self, loader: Loader) {
        self.loader = Some(loader);
    }
    pub fn take_output(&mut self) -> Vec<String> {
        std::mem::take(&mut self.output)
    }
    pub fn print(&mut self, line: String) {
        self.output.push(line);
    }
    /// Runs waiting jobs until there are none. Fails only when a limit ends
    /// the script; what a job throws is dropped, as the language says.
    pub fn run_jobs(&mut self) -> Result<(), Throw> {
        while !self.jobs.is_empty() {
            // Jobs made by native code can go on for long without a script
            // that would see to this.
            self.tick()?;
            if self.heap.poll <= 0 {
                self.poll()?;
            }
            let Some(job) = self.jobs.pop_front() else {
                break;
            };
            let mark = self.mark();
            let realm = self.realm_of_job(&job).unwrap_or(0);
            let done = self.in_realm(realm, |vm| crate::builtins::promise::run_job(vm, job));
            self.release(mark);
            self.kept.clear();
            // A job that keeps making jobs must not hold back a wait that is over.
            self.expire_waits();
            if let Err(t) = done {
                if t.is_stopped() {
                    return Err(t);
                }
            }
        }
        // Most tasks of a page leave no job behind and end here all the same.
        self.kept.clear();
        // Seeing who is called makes the next call of each function slower.
        let more = MORE_CODE.max(self.limits.heap >> 6);
        if self.heap.code > self.code_left + more {
            self.let_code_go();
        }
        Ok(())
    }
    pub(crate) fn realm_of_job(&self, job: &Job) -> Option<RealmId> {
        match job {
            Job::Host { realm, .. } => Some(*realm),
            job => job.object().map(|o| self.realm_of(o)),
        }
    }
    /// Calls a function once the running script is done, as a promise would.
    pub fn enqueue(&mut self, func: Value, args: Vec<Value>) {
        self.jobs.push_back(Job::Call {
            func,
            args,
            by_script: false,
        });
    }
    /// The same for a script that asked for it, whose end is the end of it.
    pub fn enqueue_for_script(&mut self, func: Value, args: Vec<Value>) {
        self.jobs.push_back(Job::Call {
            func,
            args,
            by_script: true,
        });
    }
    /// The same for a function of the host, see [`Job::Host`].
    pub fn enqueue_host(&mut self, run: HostJob, args: Vec<Value>, by_script: bool) {
        let realm = self.realm();
        self.jobs.push_back(Job::Host {
            run,
            args,
            realm,
            by_script,
        });
    }
    /// Drops the jobs of a script that was ended, and keeps those of the host.
    pub fn drop_script_jobs(&mut self) {
        self.jobs.retain(|j| {
            matches!(
                j,
                Job::Call {
                    by_script: false,
                    ..
                } | Job::Host {
                    by_script: false,
                    ..
                }
            )
        });
        self.unhandled.clear();
    }
    /// Whether a script is in the middle of something.
    pub fn is_running(&self) -> bool {
        !self.frames.is_empty()
    }
    pub fn has_jobs(&self) -> bool {
        !self.jobs.is_empty()
    }
    pub fn promise_state(&mut self, v: Value) -> PromiseState {
        if let Some(o) = v.as_object() {
            if let Kind::Promise(p) = &self.heap.head(o).kind {
                return match p.status {
                    PromiseStatus::Pending => PromiseState::Pending,
                    PromiseStatus::Fulfilled => PromiseState::Fulfilled(p.result),
                    PromiseStatus::Rejected => PromiseState::Rejected(p.result),
                };
            }
        }
        PromiseState::Fulfilled(v)
    }
    /// Where an error came from: the place it was made, or else the place of
    /// the last `throw`.
    pub fn place_of(&self, error: Value) -> Option<crate::data::Place> {
        let own = match error.as_object().map(|o| &self.heap.head(o).kind) {
            Some(Kind::Error(e)) => match &e.place {
                Some(p) => return Some((**p).clone()),
                None => e.trace.first().copied(),
            },
            _ => self.thrown,
        };
        let (func, at) = own?;
        let source = &self.funcs[func as usize].source;
        let (line, column) = source.line(at);
        Some(crate::data::Place {
            name: source.name.clone(),
            line: line as u32,
            column: column as u32,
        })
    }
    /// Says that an error is about the text with this name, for code that the
    /// host puts together from parts of it.
    pub fn set_place(&mut self, error: Obj, name: &str) {
        if let Kind::Error(e) = &mut self.heap.obj_mut(error).kind {
            let old = e.place.take();
            let (line, column) = old.map_or((1, 1), |p| (p.line, p.column));
            e.place = Some(Box::new(crate::data::Place {
                name: name.into(),
                line,
                column,
            }));
        }
    }
    /// Where the script stands that runs now, if one does.
    pub fn place_now(&self) -> Option<crate::data::Place> {
        let f = self.frames.last()?;
        let func = &self.funcs[f.func as usize];
        let code = func.code.as_ref();
        let at = code.map_or(0, |c| c.position(f.pc.saturating_sub(1)));
        let (line, column) = func.source.line(at);
        Some(crate::data::Place {
            name: func.source.name.clone(),
            line: line as u32,
            column: column as u32,
        })
    }
    /// Where a function was written that a script has given to the host.
    pub fn function_place(&self, f: Value) -> Option<crate::data::FunctionPlace> {
        let mut at = f.as_object()?;
        // A function can be bound again and again.
        for _ in 0..100 {
            match &self.heap.head(at).kind {
                Kind::Bound(b) => at = b.target,
                Kind::Closure { func, .. } => {
                    let f = self.funcs.get(*func as usize)?;
                    let start = f.text_start;
                    let (line, column) = f.source.line(start);
                    let before = f.source.text.part(0, start as usize);
                    // Scripts count the units of UTF-16.
                    let units = before.iter().map(|b| match b {
                        0x80..=0xBF => 0,
                        0xF0.. => 2,
                        _ => 1,
                    });
                    return Some(crate::data::FunctionPlace {
                        place: crate::data::Place {
                            name: f.source.name.clone(),
                            line: line as u32,
                            column: column as u32,
                        },
                        at: units.sum(),
                        function: self.heap.atoms.text(f.name),
                    });
                }
                _ => return None,
            }
        }
        None
    }
    /// Remembers this place for [`Vm::place_of`], as `throw` does.
    pub fn throw_here(&mut self) {
        self.thrown = self.frames.last().map(|f| {
            let code = self.funcs[f.func as usize].code.as_ref();
            let at = code.map_or(0, |c| c.position(f.pc.saturating_sub(1)));
            (f.func, at)
        });
    }
    /// "TypeError: x is not a function", or any other value as text.
    pub fn describe(&mut self, v: Value) -> String {
        if v == Value::STOP {
            return "stopped by a limit".into();
        }
        let mark = self.mark();
        // An error is often held by nothing but whoever asks.
        self.root(v);
        let text = match self.to_text(v) {
            Ok(t) => t,
            Err(t) => {
                let plain = t.is_stopped().then(|| self.plain_words(v)).flatten();
                plain.unwrap_or_else(|| self.show(v))
            }
        };
        self.release(mark);
        text
    }
    /// The words of an error without asking a script, for when none may run any
    /// more. That is often so because of this very error.
    fn plain_words(&mut self, v: Value) -> Option<String> {
        let o = v.as_object()?;
        if !matches!(self.heap.obj(o).kind, Kind::Error(_)) {
            return None;
        }
        let proto = Some(self.proto_quick(o)).filter(|p| !p.is_none());
        let own = self.own_data(o, Atom::NAME);
        let name = own.or_else(|| self.own_data(proto?, Atom::NAME));
        let name = self.heap.text(name?.as_string()?);
        let message = self.own_data(o, Atom::MESSAGE)?.as_string()?;
        Some(format!("{name}: {}", self.heap.text(message)))
    }
    /// The constructor's name of a thrown error object, or "".
    pub fn error_name(&mut self, t: &Throw) -> String {
        let Some(o) = t.0.as_object() else {
            return String::new();
        };
        let mark = self.mark();
        self.root(t.0);
        let name = (|| {
            let c = self.get(o, Atom::CONSTRUCTOR)?;
            let n = self.get_v(c, Atom::NAME)?;
            self.to_text(n)
        })();
        self.release(mark);
        name.unwrap_or_default()
    }
    pub(crate) fn set_code(&mut self, func: u32, mut code: Code) {
        code.head.params = code.params as u8;
        code.head.able = code.simple
            && !code.is_class
            && code.params < 250
            && code.regs <= crate::fast::QUICK_REGS;
        // A class that extends another makes nothing itself.
        let derived = crate::ast::FuncKind::DerivedConstructor;
        code.head.maker = code.is_class
            && self.funcs[func as usize].info.kind != derived
            && code.simple
            && code.params < 250
            && code.regs <= crate::fast::QUICK_REGS;
        self.heap.charge_code(code.bytes());
        let code = Rc::new(code);
        self.codes.set(func, &code);
        self.funcs[func as usize].code = Some(code);
    }
    pub(crate) fn code_of(&self, func: u32) -> Option<&Rc<Code>> {
        self.funcs[func as usize].code.as_ref()
    }
}

/// An iterator and its `next` method.
#[derive(Clone, Copy, Debug)]
pub struct IterRec {
    pub iter: Value,
    pub next: Value,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Hint {
    Default,
    Number,
    String,
}

pub const MAX_SAFE: f64 = 9_007_199_254_740_991.0;
/// The longest string, in units.
pub const MAX_STRING: usize = (1 << 29) - 24;

fn seed() -> u64 {
    use std::hash::{BuildHasher, Hasher};
    // The standard library's hasher is keyed from the system's randomness.
    std::collections::hash_map::RandomState::new()
        .build_hasher()
        .finish()
        | 1
}
