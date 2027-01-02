//! `WebAssembly`: modules that were compiled elsewhere, beside the scripts.
//!
//! The interpreter is not entered again while it runs. A module that calls a
//! script stops there, as if something had gone wrong, and goes on with the
//! answer once the script is done. That way nobody holds the store while a
//! script runs, which may well call the module again. It also stops when it has
//! done so much, for the page to see whether its time is up.

mod groups;
mod memory;
mod objects;
#[cfg(test)]
mod tests;

use crate::conv;
use crate::idl::{construct, illegal_this, new_object, op, ro, Interface, INTERFACE};
use crate::page::{page, Part};
use crate::streams::{as_promise, react_then};
use groups::{Group, Groups};
use kobo_js::atom::Atom;
use kobo_js::bigint::BigInt;
use kobo_js::data::{HostData, Kind};
use kobo_js::shape::attr;
use kobo_js::vm::NativeFn;
use kobo_js::{Call, Marker, Obj, Res, Throw, Value, Vm};
use kobo_wasm::wasmi::core::{TrapCode, ValType};
use kobo_wasm::wasmi::errors::{ErrorKind, InstantiationError};
use kobo_wasm::wasmi::{
    self, CompilationMode, Config, Engine, Error, Extern, ExternRef, ExternType, Func, FuncRef,
    FuncType, ResumableCall, StackLimits, Store, Val,
};
use kobo_wasm::{Limit, Ref, Room, Sign, OWN, START};
use memory::Lent;
use std::any::Any;
use std::collections::HashMap;
use std::fmt;
use std::rc::Rc;

/// How much a module does before the page looks at the time: some thousandths of
/// a second.
const SLICE: u64 = 2_000_000;
/// Calls within calls of one module, and what they may keep.
const DEEP: usize = 20_000;
const STACK: usize = 1 << 20;

struct Kept(Vec<Rc<Room>>, Limit);
impl AsMut<Vec<Rc<Room>>> for Kept {
    fn as_mut(&mut self) -> &mut Vec<Rc<Room>> {
        &mut self.0
    }
}
/// What all modules of a page have in common. It is made for the first of them.
///
/// The interpreter gives nothing back that was made in a store before all of it
/// goes. What takes room is the memory of modules, and that is given back here
/// once no script can come to it any more; see [`groups`].
#[derive(Default)]
struct Wasm {
    world: Option<(Engine, Store<Kept>)>,
    groups: Groups,
    /// Functions of modules that scripts have seen, and what they are there.
    /// The numbers of these are in the functions, so that a place stays empty
    /// when its function is gone. It is the same with the lists below.
    funcs: Vec<Option<(Func, Obj, Group, Signed)>>,
    func_of: HashMap<Obj, usize>,
    /// The objects for what is in the store, by what that calls itself.
    objects: HashMap<String, (Obj, Group)>,
    /// The native code behind functions that take so many arguments.
    natives: HashMap<u8, u32>,
    /// Functions of scripts that modules call.
    asked: Vec<Option<(Value, FuncType, Group, Signed)>>,
    /// Values of scripts that modules hold.
    refs: Vec<Option<(Value, Group)>>,
    ref_of: HashMap<(Value, Group), u32>,
    memories: Vec<Option<Lent>>,
    /// See [`memory::charge`].
    most_counted: usize,
}
impl Part for Wasm {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        self.groups.begin();
        if self.groups.is_busy() {
            self.trace_more(m);
        }
    }
    fn trace_more(&self, m: &mut Marker) -> bool {
        // What scripts can come to it by. All of a group has these in common.
        let seen = { self.objects.values().copied() }
            .chain(self.memories.iter().flatten().filter_map(Lent::seen));
        for (o, group) in seen {
            if m.has_object(o) {
                self.groups.lives(group);
            }
        }
        if !self.groups.has_more() {
            return false;
        }
        let lives = |group: Group| self.groups.is_live(group);
        let objects = self.objects.values().filter(|o| lives(o.1));
        objects.for_each(|o| m.object(o.0));
        let memories = self.memories.iter().flatten().filter_map(Lent::seen);
        { memories.filter(|b| lives(b.1)) }.for_each(|b| m.object(b.0));
        let asked = self.asked.iter().flatten().filter(|a| lives(a.2));
        asked.for_each(|a| m.value(a.0));
        let refs = self.refs.iter().flatten().filter(|r| lives(r.1));
        refs.for_each(|r| m.value(r.0));
        true
    }
    fn weigh(&self) -> usize {
        let memories = self.memories.iter().flatten().map(Lent::len).sum::<usize>();
        memories.min(self.most_counted)
            + (self.objects.len() + self.refs.len() + self.asked.len()) * 100
    }
    fn swept(&mut self, _m: &Marker) {
        let groups = &self.groups;
        let stays = |group: Group| groups.is_live(group);
        self.objects.retain(|_, o| stays(o.1));
        for f in &mut self.funcs {
            if let Some((_, o, ..)) = f.take_if(|f| !stays(f.2)) {
                self.func_of.remove(&o);
            }
        }
        for a in &mut self.asked {
            a.take_if(|a| !stays(a.2));
        }
        for r in &mut self.refs {
            r.take_if(|r| !stays(r.1));
        }
        self.ref_of.retain(|of, _| stays(of.1));
        for l in &mut self.memories {
            if let Some(l) = l.take_if(|l| !stays(l.group)) {
                l.release();
            }
        }
    }
}
fn wasm(vm: &mut Vm) -> &mut Wasm {
    page(vm).part::<Wasm>()
}
impl Wasm {
    fn world(&mut self) -> &mut (Engine, Store<Kept>) {
        self.world.get_or_insert_with(|| {
            let mut c = Config::default();
            c.consume_fuel(true)
                .compilation_mode(CompilationMode::LazyTranslation)
                .wasm_memory64(false)
                .wasm_custom_page_sizes(false);
            if let Ok(l) = StackLimits::new(1 << 10, STACK, DEEP) {
                c.set_stack_limits(l);
            }
            let engine = Engine::new(&c);
            let mut store = Store::new(&engine, Kept(Vec::new(), Limit(memory::MOST)));
            store.limiter(|kept| &mut kept.1);
            (engine, store)
        })
    }
    fn store(&mut self) -> &mut Store<Kept> {
        &mut self.world().1
    }
}

// ---- Errors ----

/// The prototypes of the errors of a window.
#[derive(Default)]
struct Errors(Vec<Obj>);
impl Part for Errors {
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
        self.0.iter().for_each(|o| m.object(*o));
    }
}
const COMPILE: usize = 0;
const LINK: usize = 1;
const RUNTIME: usize = 2;
const NAMES: [&str; 3] = ["CompileError", "LinkError", "RuntimeError"];

fn make_error<const WHICH: usize>(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (message, options) = (c.arg(vm, 0), c.arg(vm, 1));
    let proto = page(vm).part::<Errors>().0.get(WHICH).copied();
    let proto = proto.unwrap_or(vm.intr.error_proto);
    let e = vm.new_error_with(proto, None);
    vm.root(e.into());
    if !message.is_undefined() {
        let m = vm.to_string(message)?;
        vm.put_new(e, Atom::MESSAGE, Value::string(m), attr::HIDDEN);
    }
    if options.is_object() {
        if let Some(cause) = conv::member(vm, options, "cause")? {
            vm.def_value(e, "cause", cause, attr::HIDDEN);
        }
    }
    Ok(e.into())
}
fn error(vm: &mut Vm, which: usize, message: &str) -> Throw {
    let proto = page(vm).part::<Errors>().0.get(which).copied();
    let proto = proto.unwrap_or(vm.intr.error_proto);
    let e = vm.new_error(proto, message);
    vm.root(e.into());
    Throw(e.into())
}
/// What went wrong while a module ran, or was put together.
fn wrong(vm: &mut Vm, e: &Error) -> Throw {
    let says = match e.as_trap_code() {
        Some(TrapCode::StackOverflow) => {
            return vm.range_error("Maximum call stack size exceeded");
        }
        Some(TrapCode::UnreachableCodeReached) => "unreachable",
        Some(TrapCode::MemoryOutOfBounds) => "memory access out of bounds",
        Some(TrapCode::TableOutOfBounds) => "table index is out of bounds",
        Some(TrapCode::IndirectCallToNull | TrapCode::BadSignature) => {
            "null function or function signature mismatch"
        }
        Some(TrapCode::IntegerDivisionByZero) => "divide by zero",
        Some(TrapCode::IntegerOverflow) => "integer overflow",
        Some(TrapCode::BadConversionToInteger) => "invalid conversion to integer",
        _ => {
            let is_run = !matches!(e.kind(), ErrorKind::Instantiation(why)
                if !matches!(why, InstantiationError::ElementSegmentDoesNotFit { .. }));
            return error(vm, if is_run { RUNTIME } else { LINK }, &e.to_string());
        }
    };
    error(vm, RUNTIME, says)
}

// ---- Values on their way ----

/// What a module holds in the place of a value of a script.
struct Held(u32);
/// What a function really takes and gives, where the interpreter has another
/// name for it. See [`kobo_wasm::carried`].
type Signed = Option<Rc<Sign>>;

/// The same for a reference that the interpreter has under another name.
fn to_ref(vm: &mut Vm, v: Value, ty: ValType, group: Group, of: Option<Ref>) -> Res<Val> {
    let Some(of) = of else {
        return to_wasm(vm, v, ty, group);
    };
    // Numbers that fit are those of modules, which have no -0.
    const MOST: f64 = (1 << 30) as f64;
    let small = v
        .as_num()
        .filter(|n| n.trunc() == *n && (-MOST..MOST).contains(n));
    let v = match (small, of) {
        (Some(n), _) => Value::int(n as i32),
        (None, Ref::Eq) if !v.is_null() => {
            return Err(vm.type_error("Only null and whole numbers of 31 bits can be held there"))
        }
        _ => v,
    };
    to_wasm(vm, v, ty, group)
}

/// `ToWebAssemblyValue`.
///
/// `group` is that of who gets it.
fn to_wasm(vm: &mut Vm, v: Value, ty: ValType, group: Group) -> Res<Val> {
    Ok(match ty {
        ValType::I32 => Val::I32(vm.to_int32(v)?),
        ValType::I64 => {
            let n = vm.to_bigint(v)?;
            Val::I64(vm.big(n).to_i64_wrapping())
        }
        ValType::F32 => Val::F32((vm.to_number(v)? as f32).into()),
        ValType::F64 => Val::F64(vm.to_number(v)?.into()),
        ValType::V128 => return Err(vm.type_error("A script has no value of the type v128")),
        ValType::FuncRef if v.is_null() => Val::FuncRef(FuncRef::null()),
        ValType::FuncRef => match func_of(vm, v) {
            Some((f, own)) => {
                wasm(vm).groups.join(own, group);
                Val::FuncRef(FuncRef::new(f))
            }
            None => return Err(vm.type_error("Only a function of a module can be held there")),
        },
        ValType::ExternRef if v.is_null() => Val::ExternRef(ExternRef::null()),
        ValType::ExternRef => {
            let w = wasm(vm);
            let n = *w.ref_of.entry((v, group)).or_insert_with(|| {
                w.refs.push(Some((v, group)));
                w.refs.len() as u32 - 1
            });
            Val::ExternRef(ExternRef::new::<Held>(w.store(), Held(n)))
        }
    })
}
/// `ToJSValue`. `group` is that of who had it.
fn from_wasm(vm: &mut Vm, v: &Val, group: Group) -> Res<Value> {
    Ok(match v {
        Val::I32(n) => Value::int(*n),
        Val::I64(n) => vm.new_big(BigInt::from_i64(*n)),
        Val::F32(n) => Value::num(f64::from(f32::from(*n))),
        Val::F64(n) => Value::num(f64::from(*n)),
        Val::V128(_) => return Err(vm.type_error("A script has no value of the type v128")),
        Val::FuncRef(f) => match f.func().copied() {
            Some(f) => function(vm, f, group, None, None).into(),
            None => Value::NULL,
        },
        Val::ExternRef(r) => {
            let w = wasm(vm);
            let held = r.data(&*w.store()).and_then(|d| d.downcast_ref::<Held>());
            let n = held.map(|h| h.0 as usize);
            let v = n.and_then(|n| *w.refs.get(n)?);
            v.map_or(Value::NULL, |v| v.0)
        }
    })
}

// ---- Functions ----

/// The function of a module behind one of a script.
fn func_of(vm: &mut Vm, v: Value) -> Option<(Func, Group)> {
    let w = wasm(vm);
    let n = *w.func_of.get(&v.as_object()?)?;
    w.funcs[n].as_ref().map(|f| (f.0, f.2))
}
/// What it really takes and gives, if the interpreter does not know that.
fn sign_of(vm: &mut Vm, v: Value) -> Signed {
    let w = wasm(vm);
    let n = *w.func_of.get(&v.as_object()?)?;
    w.funcs[n].as_ref()?.3.clone()
}
/// The object that there is already for something in the store, by its name.
fn known(vm: &mut Vm, key: &str, group: Group) -> Option<Obj> {
    let w = wasm(vm);
    let &(o, own) = w.objects.get(key)?;
    w.groups.join(own, group);
    Some(o)
}
/// What scripts see of a function of a module, the same each time.
fn function(vm: &mut Vm, f: Func, group: Group, index: Option<u32>, sign: Signed) -> Obj {
    let key = format!("{f:?}");
    if let Some(o) = known(vm, &key, group) {
        return o;
    }
    let w = wasm(vm);
    let n = w.funcs.len();
    let long = f.ty(&*w.store()).params().len().min(255) as u8;
    let native = match w.natives.get(&long) {
        Some(id) => *id,
        None => {
            let name = vm.intern("wasm-function");
            let id = vm.register(name, long, call);
            wasm(vm).natives.insert(long, id);
            id
        }
    };
    let o = vm.new_closure(native, vec![Value::from_usize(n)]);
    vm.root(o.into());
    // An exported function is named for its module index, including imports.
    // Aliases and re-exports keep the object first returned above.
    if let Some(index) = index {
        let name = vm.index_key(f64::from(index));
        vm.set_fn_name(o, name, None);
    }
    let w = wasm(vm);
    w.funcs.push(Some((f, o, group, sign)));
    w.func_of.insert(o, n);
    w.objects.insert(key, (o, group));
    o
}
fn call(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = vm.captured(c, 0).as_index().unwrap_or(0) as usize;
    let w = wasm(vm);
    let Some(Some((f, _, group, sign))) = w.funcs.get(n) else {
        return Ok(Value::UNDEFINED);
    };
    let (f, group, sign) = (*f, *group, sign.clone());
    let ty = f.ty(&*w.store());
    let mut args = Vec::with_capacity(ty.params().len());
    for (n, ty) in ty.params().iter().enumerate() {
        let v = c.arg(vm, n);
        let of = sign.as_ref().and_then(|s| s.params[n]);
        args.push(to_ref(vm, v, *ty, group, of)?);
    }
    let got = run(vm, f, &ty, &args)?;
    match &got[..] {
        [] => Ok(Value::UNDEFINED),
        [one] => from_wasm(vm, one, group),
        all => {
            let mut out = Vec::with_capacity(all.len());
            for v in all {
                let v = from_wasm(vm, v, group)?;
                out.push(vm.root(v));
            }
            Ok(vm.new_array(out).into())
        }
    }
}

/// Why a module stops: it calls a script, by its number, with these.
#[derive(Debug)]
struct Asks(usize, Vec<Val>);
impl fmt::Display for Asks {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a script is called")
    }
}
impl wasmi::core::HostError for Asks {}

/// A function of a script as modules see it.
fn asked_for(vm: &mut Vm, run: Value, ty: FuncType, group: Group, sign: Signed) -> Func {
    let w = wasm(vm);
    let n = w.asked.len();
    w.asked.push(Some((run, ty.clone(), group, sign)));
    Func::new(w.store(), ty, move |_, args, _| {
        Err(Error::host(Asks(n, args.to_vec())))
    })
}
/// Has a script do what a module asks for.
fn ask(vm: &mut Vm, asks: &Asks) -> Res<Vec<Val>> {
    let Some(Some((run, ty, group, sign))) = wasm(vm).asked.get(asks.0).cloned() else {
        return Ok(Vec::new());
    };
    let mark = vm.mark();
    let mut args = Vec::with_capacity(asks.1.len());
    for v in &asks.1 {
        let v = from_wasm(vm, v, group)?;
        args.push(vm.root(v));
    }
    let v = vm.call(run, Value::UNDEFINED, &args)?;
    let of = |n: usize| sign.as_ref().and_then(|s| s.results[n]);
    let out = match ty.results() {
        [] => Vec::new(),
        [one] => vec![to_ref(vm, v, *one, group, of(0))?],
        all => {
            vm.root(v);
            let got = conv::sequence(vm, v)?;
            if got.len() != all.len() {
                return Err(vm.type_error("The module expects another number of results"));
            }
            let mut out = Vec::with_capacity(got.len());
            for (n, (v, ty)) in got.into_iter().zip(all).enumerate() {
                out.push(to_ref(vm, v, *ty, group, of(n))?);
            }
            out
        }
    };
    vm.release(mark);
    Ok(out)
}
/// Does something with parts of the store that no script has seen yet, or that
/// a module works on. Nothing of it all is given back until that is done.
fn busy<T>(vm: &mut Vm, act: impl FnOnce(&mut Vm) -> T) -> T {
    wasm(vm).groups.busy += 1;
    let done = act(vm);
    wasm(vm).groups.busy -= 1;
    done
}
/// Runs a function of a module to its end, with all that it calls.
fn run(vm: &mut Vm, f: Func, ty: &FuncType, args: &[Val]) -> Res<Vec<Val>> {
    busy(vm, |vm| run_on(vm, f, ty, args))
}
fn run_on(vm: &mut Vm, f: Func, ty: &FuncType, args: &[Val]) -> Res<Vec<Val>> {
    let mut out: Vec<Val> = ty.results().iter().map(|t| Val::default(*t)).collect();
    let store = wasm(vm).store();
    // There is always some, as the store was made for it.
    let _ = store.set_fuel(SLICE);
    let mut state = f.call_resumable(&mut *store, args, &mut out);
    loop {
        memory::look(vm);
        state = match state {
            Ok(ResumableCall::Finished) => return Ok(out),
            Ok(ResumableCall::HostTrap(stop)) => {
                let got = match stop.host_error().downcast_ref::<Asks>() {
                    Some(asks) => ask(vm, asks)?,
                    None => return Err(wrong(vm, stop.host_error())),
                };
                let store = wasm(vm).store();
                let _ = store.set_fuel(SLICE);
                stop.resume(&mut *store, &got, &mut out)
            }
            Ok(ResumableCall::OutOfFuel(stop)) => {
                vm.tick_by(usize::MAX)?;
                let store = wasm(vm).store();
                let _ = store.set_fuel(SLICE.max(stop.required_fuel()));
                stop.resume(&mut *store, &mut out)
            }
            // A function that a module only hands on from one script to another.
            Err(e) => match e.downcast_ref::<Asks>() {
                Some(asks) => return ask(vm, asks),
                None => return Err(wrong(vm, &e)),
            },
        };
    }
}

// ---- Modules ----

/// The interpreter links functions, tables, memories and globals in groups.
/// Script getters and Module.imports observe the original declaration order.
/// Only modules with mixed, out-of-order imports need a permanent permutation.
fn import_order(bytes: &[u8]) -> Option<Rc<[u32]>> {
    use wasmparser::{Parser, Payload, TypeRef};
    for payload in Parser::new(0).parse_all(bytes) {
        let section = match payload.ok()? {
            Payload::Version { .. } | Payload::CustomSection(_) | Payload::TypeSection(_) => {
                continue
            }
            Payload::ImportSection(section) => section,
            _ => return None,
        };
        let mut counts = [0u32; 4];
        let mut kinds = Vec::new();
        for entry in section {
            let kind: u8 = match entry.ok()?.ty {
                TypeRef::Func(_) => 0,
                TypeRef::Table(_) => 1,
                TypeRef::Memory(_) => 2,
                TypeRef::Global(_) => 3,
                TypeRef::Tag(_) => return None,
            };
            counts[kind as usize] += 1;
            kinds.push(kind);
        }
        if kinds.is_sorted() {
            return None;
        }
        let [f, t, m, _] = counts;
        let mut offset = [0, f, f + t, f + t + m];
        return Some(
            kinds
                .into_iter()
                .map(|kind| {
                    let slot = &mut offset[kind as usize];
                    let index = *slot;
                    *slot += 1;
                    index
                })
                .collect(),
        );
    }
    None
}

#[derive(Clone)]
struct Module {
    order: Option<Rc<[u32]>>,
    module: wasmi::Module,
    exports: Rc<Vec<String>>,
    function_indices: Rc<[u32]>,
    /// By the numbers of its functions, where there is any.
    signs: Rc<[Signed]>,
    starts: bool,
    bytes: usize,
}
impl Module {
    fn imports(&self) -> impl Iterator<Item = wasmi::ImportType<'_>> {
        let mut direct = self.module.imports();
        let mut grouped = Vec::new();
        if self.order.is_some() {
            grouped.extend(direct.by_ref().map(Some));
        }
        self.order
            .iter()
            .flat_map(|order| order.iter())
            .map(move |&slot| grouped[slot as usize].take().expect("one entry per import"))
            .chain(direct)
    }
}
impl HostData for Module {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn weigh(&self) -> usize {
        self.bytes * 2
            + self.function_indices.len() * 4
            + self.signs.len() * size_of::<Signed>()
            + self.order.as_ref().map_or(0, |o| o.len() * 4)
    }
}
fn bytes_of(vm: &mut Vm, v: Value) -> Res<Vec<u8>> {
    let all = v.as_object().and_then(|o| vm.buffer_bytes(o));
    match all.map(<[u8]>::to_vec) {
        Some(b) => Ok(b),
        None => Err(vm.type_error("A module is made from an ArrayBuffer or a view of one")),
    }
}
fn compile(vm: &mut Vm, bytes: &[u8]) -> Res<Module> {
    if !crate::csp::may_compile(vm) {
        return Err(error(vm, COMPILE, "The page does not allow WebAssembly"));
    }
    vm.tick_by(bytes.len() / 64)?;
    let engine = wasm(vm).world().0.clone();
    let made = match built(&engine, bytes) {
        Ok(m) => Ok((m, Vec::new())),
        // What is wrong with it is said of the module as it came.
        Err(e) => match kobo_wasm::carried(bytes) {
            Some(c) => match built(&engine, &c.bytes) {
                Ok(m) => Ok((m, c.signs)),
                Err(_) => Err(e),
            },
            None => Err(e),
        },
    };
    match made {
        Ok((m, signs)) => Ok(Module {
            signs: signs.into(),
            bytes: bytes.len(),
            ..m
        }),
        Err(e) => Err(error(vm, COMPILE, &e.to_string())),
    }
}
/// A module of bytes that the interpreter knows all of.
fn built(engine: &Engine, bytes: &[u8]) -> Result<Module, Error> {
    let read = kobo_wasm::Module::read(bytes);
    let own = read.as_ref().map_or(bytes, |r| &r.bytes);
    let module = wasmi::Module::new(engine, own)?;
    let order = if module.imports().len() > 1 {
        import_order(own)
    } else {
        None
    };
    let read = read.unwrap_or_default();
    Ok(Module {
        order,
        module,
        exports: Rc::new(read.exports),
        function_indices: read.function_indices.into(),
        signs: [].into(),
        starts: read.starts,
        bytes: bytes.len(),
    })
}
fn kind_of(ty: &ExternType) -> &'static str {
    match ty {
        ExternType::Func(_) => "function",
        ExternType::Table(_) => "table",
        ExternType::Memory(_) => "memory",
        ExternType::Global(_) => "global",
    }
}
fn module_of(vm: &mut Vm, v: Value) -> Res<Module> {
    match vm.host_data::<Module>(v) {
        Some(m) => Ok(m.clone()),
        None => Err(vm.type_error("This is no WebAssembly.Module")),
    }
}

static MODULE: Interface = Interface {
    name: "WebAssembly.Module",
    make: Some((1, |vm, c| {
        if !c.is_construct() {
            return Err(vm.type_error("Constructor Module requires 'new'"));
        }
        let v = c.arg(vm, 0);
        let bytes = bytes_of(vm, v)?;
        let m = compile(vm, &bytes)?;
        construct(vm, c, &MODULE, m)
    })),
    statics: &[
        op("exports", 1, |vm, c| {
            let v = c.arg(vm, 0);
            let Module {
                module,
                exports: names,
                ..
            } = module_of(vm, v)?;
            let mut out = Vec::new();
            for name in names.iter() {
                let kind = module.get_export(name).map_or("", |t| kind_of(&t));
                let (name, kind) = (vm.new_str(name), vm.new_str(kind));
                vm.root(name);
                let o = conv::dict(vm, &[("name", name), ("kind", kind)]);
                out.push(vm.root(o.into()));
            }
            Ok(vm.new_array(out).into())
        }),
        op("imports", 1, |vm, c| {
            let v = c.arg(vm, 0);
            let module = module_of(vm, v)?;
            let mut out = Vec::new();
            for i in module.imports().filter(|i| i.module() != OWN) {
                let all = [i.module(), i.name(), kind_of(i.ty())].map(|s| {
                    let s = vm.new_str(s);
                    vm.root(s)
                });
                let all = [("module", all[0]), ("name", all[1]), ("kind", all[2])];
                let o = conv::dict(vm, &all);
                out.push(vm.root(o.into()));
            }
            Ok(vm.new_array(out).into())
        }),
        op("customSections", 2, |vm, c| {
            let (v, name) = (c.arg(vm, 0), c.arg(vm, 1));
            let module = module_of(vm, v)?;
            let name = vm.to_text(name)?;
            let mut out = Vec::new();
            for s in module.module.custom_sections().filter(|s| s.name() == name) {
                let o = vm.new_buffer(s.data().to_vec());
                out.push(vm.root(o.into()));
            }
            Ok(vm.new_array(out).into())
        }),
    ],
    ..INTERFACE
};

// ---- Instances ----

struct Instance(Obj);
impl HostData for Instance {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        m.object(self.0);
    }
}
static INSTANCE: Interface = Interface {
    name: "WebAssembly.Instance",
    make: Some((1, |vm, c| {
        if !c.is_construct() {
            return Err(vm.type_error("Constructor Instance requires 'new'"));
        }
        let (module, imports) = (c.arg(vm, 0), c.arg(vm, 1));
        let exports = put_together(vm, module, imports)?;
        construct(vm, c, &INSTANCE, Instance(exports))
    })),
    attrs: &[ro("exports", |vm, c| {
        match vm.host_data::<Instance>(c.this) {
            Some(i) => Ok(i.0.into()),
            None => illegal_this(vm),
        }
    })],
    ..INTERFACE
};
/// What a script gives a module for one of the things that it asks for.
fn import(
    vm: &mut Vm,
    v: Value,
    ty: &ExternType,
    group: Group,
    sign: Signed,
) -> Res<Result<Extern, &'static str>> {
    let joined = |vm: &mut Vm, own| wasm(vm).groups.join(own, group);
    Ok(Ok(match ty {
        ExternType::Func(ty) => {
            if !vm.is_callable(v) {
                return Ok(Err("function import requires a callable"));
            }
            Extern::Func(match func_of(vm, v) {
                Some((f, own)) => {
                    // The interpreter compares all but this.
                    if sign_of(vm, v) != sign {
                        return Ok(Err("imported function does not match the expected type"));
                    }
                    joined(vm, own);
                    f
                }
                None => asked_for(vm, v, ty.clone(), group, sign),
            })
        }
        ExternType::Memory(_) => match memory::of(vm, v) {
            Some((m, own)) => {
                joined(vm, own);
                Extern::Memory(m)
            }
            None => return Ok(Err("memory import must be a WebAssembly.Memory object")),
        },
        ExternType::Table(_) => match objects::table_of(vm, v) {
            Some((t, own)) => {
                joined(vm, own);
                Extern::Table(t)
            }
            None => return Ok(Err("table import requires a WebAssembly.Table")),
        },
        ExternType::Global(ty) => match objects::global_of(vm, v) {
            Some((g, own)) => {
                joined(vm, own);
                Extern::Global(g)
            }
            None => {
                let fits = match ty.content() {
                    ValType::I64 => v.is_bigint(),
                    ValType::I32 | ValType::F32 | ValType::F64 => v.is_number(),
                    ValType::V128 => false,
                    _ => true,
                };
                if ty.mutability().is_mut() || !fits {
                    return Ok(Err(
                        "global import must be a number, valid Wasm reference, or WebAssembly.Global object",
                    ));
                }
                let v = to_wasm(vm, v, ty.content(), group)?;
                let store = wasm(vm).store();
                Extern::Global(wasmi::Global::new(store, v, wasmi::Mutability::Const))
            }
        },
    }))
}
/// Makes an instance, runs what it begins with, and gives its exports.
fn put_together(vm: &mut Vm, module: Value, imports: Value) -> Res<Obj> {
    busy(vm, |vm| instance(vm, module, imports))
}
fn instance(vm: &mut Vm, module: Value, imports: Value) -> Res<Obj> {
    let module = module_of(vm, module)?;
    let is_asking = module.module.imports().any(|i| i.module() != OWN);
    if (is_asking || !imports.is_undefined()) && !imports.is_object() {
        return Err(vm.type_error("The imports of a module are to be in an object"));
    }
    let group = wasm(vm).groups.another();
    let mut all = Vec::new();
    let sign = |n: usize| module.signs.get(n).cloned().flatten();
    let mut functions = 0;
    for (n, i) in module.imports().enumerate() {
        if i.module() == OWN {
            let ty = i.ty().memory().copied();
            let Some(m) = ty.and_then(|ty| memory::make(vm, ty, group)) else {
                return Err(vm.range_error("There is not enough memory for the module"));
            };
            all.push(Extern::Memory(m));
            continue;
        }
        let (from, name) = (vm.intern(i.module()), vm.intern(i.name()));
        let from = vm.get_v(imports, from)?;
        if !from.is_object() {
            let m = format!(
                "Import #{n} \"{}\": module is not an object or function",
                i.module()
            );
            return Err(vm.type_error(&m));
        }
        vm.root(from);
        let v = vm.get_v(from, name)?;
        vm.root(v);
        let own = match i.ty() {
            ExternType::Func(_) => {
                functions += 1;
                sign(functions - 1)
            }
            _ => None,
        };
        match import(vm, v, i.ty(), group, own)? {
            Ok(x) => all.push(x),
            Err(why) => {
                let m = format!("Import #{n} \"{}\" \"{}\": {why}", i.module(), i.name());
                return Err(error(vm, LINK, &m));
            }
        }
    }
    // Link in interpreter order only after all script-visible reads.
    if let Some(order) = &module.order {
        let mut linked = all.clone();
        for (&slot, item) in order.iter().zip(all) {
            linked[slot as usize] = item;
        }
        all = linked;
    }
    let Module {
        module,
        exports: names,
        function_indices,
        signs,
        starts,
        ..
    } = module;
    let store = wasm(vm).store();
    let _ = store.set_fuel(u64::MAX / 2);
    let made = wasmi::Instance::new(&mut *store, &module, &all);
    memory::look(vm);
    let made = match made {
        Ok(i) => i,
        Err(e) => return Err(wrong(vm, &e)),
    };
    let exports = vm.new_with(Obj::NONE, Kind::PLAIN);
    vm.root(exports.into());
    let mut indices = function_indices.iter().copied();
    for name in names.iter() {
        let store = wasm(vm).store();
        let Some(x) = made.get_export(&*store, name) else {
            continue;
        };
        let o = match x {
            Extern::Func(f) => {
                let n = indices.next();
                let sign = n.and_then(|n| signs.get(n as usize)?.clone());
                function(vm, f, group, n, sign)
            }
            Extern::Memory(m) => memory::object(vm, m, group),
            Extern::Table(t) => objects::table(vm, t, group),
            Extern::Global(g) => objects::global(vm, g, group),
        };
        vm.def_value(exports, name, o.into(), attr::E);
    }
    vm.set_integrity(exports, true)?;
    if starts {
        let first = made.get_func(&*wasm(vm).store(), START);
        if let Some(f) = first {
            let ty = FuncType::new([], []);
            run(vm, f, &ty, &[])?;
        }
    }
    Ok(exports)
}

// ---- The functions of `WebAssembly` ----

/// What is made of the bytes of a module: that alone, or an instance with it.
fn from_bytes(vm: &mut Vm, bytes: &[u8], imports: Option<Value>) -> Res<Value> {
    let m = compile(vm, bytes)?;
    let module: Value = new_object(vm, &MODULE, m).into();
    match imports {
        None => Ok(module),
        Some(imports) => instantiated_source(vm, module, imports),
    }
}
fn instantiated_source(vm: &mut Vm, module: Value, imports: Value) -> Res<Value> {
    let exports = put_together(vm, module, imports)?;
    let instance = new_object(vm, &INSTANCE, Instance(exports)).into();
    Ok(conv::dict(vm, &[("module", module), ("instance", instance)]).into())
}
fn validate(vm: &mut Vm, c: &Call) -> Res<Value> {
    let v = c.arg(vm, 0);
    let bytes = bytes_of(vm, v)?;
    let engine = &wasm(vm).world().0;
    let is_known = |b: &[u8]| wasmi::Module::validate(engine, b).is_ok();
    let is_one = is_known(&bytes) || kobo_wasm::carried(&bytes).is_some_and(|c| is_known(&c.bytes));
    Ok(is_one.into())
}
fn compile_later(vm: &mut Vm, c: &Call) -> Res<Value> {
    let v = c.arg(vm, 0);
    let r = bytes_of(vm, v).and_then(|b| from_bytes(vm, &b, None));
    as_promise(vm, r).map(Value::from)
}
fn instantiate(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (v, imports) = (c.arg(vm, 0), c.arg(vm, 1));
    if vm.host_data::<Module>(v).is_some() {
        let r = put_together(vm, v, imports).map(|e| new_object(vm, &INSTANCE, Instance(e)).into());
        return as_promise(vm, r).map(Value::from);
    }
    // Capture the bytes now, before the caller can change or detach them.
    // Only the buffer overload waits until a later task to read the imports.
    crate::idl::promised(vm, |vm| {
        let bytes = bytes_of(vm, v)?;
        let module = from_bytes(vm, &bytes, None)?;
        let promise = vm.new_promise();
        vm.root(promise.into());
        let job = vm.new_array(vec![module, imports, promise.into()]);
        crate::task::queue(vm, instantiate_compiled, job.into());
        Ok(promise.into())
    })
}
fn instantiate_compiled(vm: &mut Vm, job: Value) -> Res<()> {
    let args = vm.list_from(job)?;
    let promise = args[2].as_object().expect("the instantiation promise");
    match crate::streams::caught(instantiated_source(vm, args[0], args[1]))? {
        Ok(result) => vm.resolve_promise(promise, result),
        Err(reason) => vm.reject_promise(promise, reason),
    }
    Ok(())
}
/// `compileStreaming` and `instantiateStreaming`. The whole module is there
/// before any of it is compiled.
fn from_answer<const WITH: bool>(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (source, imports) = (c.arg(vm, 0), c.arg(vm, 1));
    let state = match WITH {
        true => vec![imports],
        false => Vec::new(),
    };
    let state = vm.new_array(state).into();
    vm.root(state);
    let p = vm.promise_resolve(source)?;
    vm.root(p.into());
    Ok(react_then(vm, p, Some(has_answer), None, state).into())
}
fn has_answer(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (state, v) = (vm.captured(c, 0), c.arg(vm, 0));
    if vm
        .host_data::<crate::fetch::response::Response>(v)
        .is_none()
    {
        return Err(vm.type_error("Only a Response, or a promise for one, can be compiled"));
    }
    let [headers, get, ok, whole] = ["headers", "get", "ok", "arrayBuffer"].map(|n| vm.intern(n));
    let headers = vm.get_v(v, headers)?;
    vm.root(headers);
    let name = vm.new_str("content-type");
    let kind = vm.invoke(headers, get, &[name])?;
    let kind = vm.to_text(kind)?.to_ascii_lowercase();
    if kind.split(';').next().map(str::trim) != Some("application/wasm") {
        let m = format!("The type of the answer is '{kind}' and not 'application/wasm'");
        return Err(vm.type_error(&m));
    }
    let ok = vm.get_v(v, ok)?;
    if !vm.truthy(ok) {
        return Err(vm.type_error("The module could not be loaded"));
    }
    let p = vm.invoke(v, whole, &[])?;
    let p = vm.promise_resolve(p)?;
    vm.root(p.into());
    Ok(react_then(vm, p, Some(has_bytes), None, state).into())
}
fn has_bytes(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (state, v) = (vm.captured(c, 0), c.arg(vm, 0));
    let bytes = bytes_of(vm, v)?;
    let imports = vm.list_from(state)?.first().copied();
    from_bytes(vm, &bytes, imports)
}

pub fn install(vm: &mut Vm) {
    let space = vm.new_object();
    vm.root(space.into());
    let global = vm.global;
    vm.def_value(global, "WebAssembly", space.into(), attr::HIDDEN);
    vm.def_tag(space, "WebAssembly");
    for i in [
        &MODULE,
        &INSTANCE,
        &memory::MEMORY,
        &objects::TABLE,
        &objects::GLOBAL,
    ] {
        crate::idl::install(vm, i);
        let ctor = page(vm).ctor(i);
        let name = i.name.trim_start_matches("WebAssembly.");
        vm.def_value(space, name, ctor.into(), attr::HIDDEN);
    }
    let makers: [NativeFn; 3] = [
        make_error::<COMPILE>,
        make_error::<LINK>,
        make_error::<RUNTIME>,
    ];
    let (error, base) = (vm.intr.error, vm.intr.error_proto);
    for (name, make) in NAMES.into_iter().zip(makers) {
        let proto = vm.new_with(base, Kind::PLAIN);
        vm.root(proto.into());
        let ctor = vm.new_class(name, 1, make, proto);
        let _ = vm.set_proto(ctor, Some(error));
        let (said, none) = (vm.new_str(name), vm.new_str(""));
        vm.put_new(proto, Atom::NAME, said, attr::HIDDEN);
        vm.put_new(proto, Atom::MESSAGE, none, attr::HIDDEN);
        vm.def_value(space, name, ctor.into(), attr::HIDDEN);
        page(vm).part::<Errors>().0.push(proto);
    }
    let all: [(&str, u8, NativeFn); 5] = [
        ("compile", 1, compile_later),
        ("compileStreaming", 1, from_answer::<false>),
        ("instantiate", 1, instantiate),
        ("instantiateStreaming", 1, from_answer::<true>),
        ("validate", 1, validate),
    ];
    for (name, needs, run) in all {
        let key = vm.intern(name);
        let f = vm.new_native(key, needs, run);
        vm.put_new(space, key, f.into(), attr::ALL);
    }
}
