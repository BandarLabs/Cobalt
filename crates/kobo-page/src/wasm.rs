//! `WebAssembly`: modules that were compiled elsewhere, beside the scripts.
//!
//! The interpreter is not entered again while it runs. A module that calls a
//! script stops there, as if something had gone wrong, and goes on with the
//! answer once the script is done. That way nobody holds the store while a
//! script runs, which may well call the module again. It also stops when it has
//! done so much, for the page to see whether its time is up.

mod memory;
mod objects;
#[cfg(test)]
mod tests;

use crate::conv;
use crate::idl::{construct, illegal_this, new_object, op, ro, Interface, INTERFACE};
use crate::page::{page, Part};
use crate::streams::{as_promise, react_then};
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
use kobo_wasm::{Room, OWN, START};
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

#[derive(Default)]
struct Kept(Vec<Rc<Room>>);
impl AsMut<Vec<Rc<Room>>> for Kept {
    fn as_mut(&mut self) -> &mut Vec<Rc<Room>> {
        &mut self.0
    }
}
/// What all modules of a page have in common. It is made for the first of them,
/// and what they make stays as long as the page does.
#[derive(Default)]
struct Wasm {
    world: Option<(Engine, Store<Kept>)>,
    /// Functions of modules that scripts have seen, and what they are there.
    funcs: Vec<(Func, Obj)>,
    func_of: HashMap<Obj, usize>,
    /// The objects for what is in the store, by what that calls itself.
    objects: HashMap<String, Obj>,
    /// The native code behind functions that take so many arguments.
    natives: HashMap<u8, u32>,
    /// Functions of scripts that modules call.
    asked: Vec<(Value, FuncType)>,
    /// Values of scripts that modules hold.
    refs: Vec<Value>,
    ref_of: HashMap<Value, u32>,
    memories: Vec<Lent>,
}
impl Part for Wasm {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        self.funcs.iter().for_each(|f| m.object(f.1));
        self.objects.values().for_each(|o| m.object(*o));
        self.asked.iter().for_each(|a| m.value(a.0));
        self.refs.iter().for_each(|v| m.value(*v));
        self.memories.iter().for_each(|l| l.trace(m));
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
            let store = Store::new(&engine, Kept::default());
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

/// `ToWebAssemblyValue`.
fn to_wasm(vm: &mut Vm, v: Value, ty: ValType) -> Res<Val> {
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
            Some(f) => Val::FuncRef(FuncRef::new(f)),
            None => return Err(vm.type_error("Only a function of a module can be held there")),
        },
        ValType::ExternRef if v.is_null() => Val::ExternRef(ExternRef::null()),
        ValType::ExternRef => {
            let w = wasm(vm);
            let n = *w.ref_of.entry(v).or_insert_with(|| {
                w.refs.push(v);
                w.refs.len() as u32 - 1
            });
            Val::ExternRef(ExternRef::new::<Held>(w.store(), Held(n)))
        }
    })
}
/// `ToJSValue`.
fn from_wasm(vm: &mut Vm, v: &Val) -> Res<Value> {
    Ok(match v {
        Val::I32(n) => Value::int(*n),
        Val::I64(n) => vm.new_big(BigInt::from_i64(*n)),
        Val::F32(n) => Value::num(f64::from(f32::from(*n))),
        Val::F64(n) => Value::num(f64::from(*n)),
        Val::V128(_) => return Err(vm.type_error("A script has no value of the type v128")),
        Val::FuncRef(f) => match f.func().copied() {
            Some(f) => function(vm, f).into(),
            None => Value::NULL,
        },
        Val::ExternRef(r) => {
            let w = wasm(vm);
            let held = r.data(&*w.store()).and_then(|d| d.downcast_ref::<Held>());
            let n = held.map(|h| h.0 as usize);
            let v = n.and_then(|n| w.refs.get(n)).copied();
            v.unwrap_or(Value::NULL)
        }
    })
}

// ---- Functions ----

/// The function of a module behind one of a script.
fn func_of(vm: &mut Vm, v: Value) -> Option<Func> {
    let w = wasm(vm);
    let n = *w.func_of.get(&v.as_object()?)?;
    Some(w.funcs[n].0)
}
/// What scripts see of a function of a module, the same each time.
fn function(vm: &mut Vm, f: Func) -> Obj {
    let key = format!("{f:?}");
    let w = wasm(vm);
    if let Some(&o) = w.objects.get(&key) {
        return o;
    }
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
    let w = wasm(vm);
    w.funcs.push((f, o));
    w.func_of.insert(o, n);
    w.objects.insert(key, o);
    o
}
fn call(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = vm.captured(c, 0).as_index().unwrap_or(0) as usize;
    let w = wasm(vm);
    let Some(&(f, _)) = w.funcs.get(n) else {
        return Ok(Value::UNDEFINED);
    };
    let ty = f.ty(&*w.store());
    let mut args = Vec::with_capacity(ty.params().len());
    for (n, ty) in ty.params().iter().enumerate() {
        let v = c.arg(vm, n);
        args.push(to_wasm(vm, v, *ty)?);
    }
    let got = run(vm, f, &ty, &args)?;
    match &got[..] {
        [] => Ok(Value::UNDEFINED),
        [one] => from_wasm(vm, one),
        all => {
            let mut out = Vec::with_capacity(all.len());
            for v in all {
                let v = from_wasm(vm, v)?;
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
fn asked_for(vm: &mut Vm, run: Value, ty: FuncType) -> Func {
    let w = wasm(vm);
    let n = w.asked.len();
    w.asked.push((run, ty.clone()));
    Func::new(w.store(), ty, move |_, args, _| {
        Err(Error::host(Asks(n, args.to_vec())))
    })
}
/// Has a script do what a module asks for.
fn ask(vm: &mut Vm, asks: &Asks) -> Res<Vec<Val>> {
    let Some((run, ty)) = wasm(vm).asked.get(asks.0).cloned() else {
        return Ok(Vec::new());
    };
    let mark = vm.mark();
    let mut args = Vec::with_capacity(asks.1.len());
    for v in &asks.1 {
        let v = from_wasm(vm, v)?;
        args.push(vm.root(v));
    }
    let v = vm.call(run, Value::UNDEFINED, &args)?;
    let out = match ty.results() {
        [] => Vec::new(),
        [one] => vec![to_wasm(vm, v, *one)?],
        all => {
            vm.root(v);
            let got = conv::sequence(vm, v)?;
            if got.len() != all.len() {
                return Err(vm.type_error("The module expects another number of results"));
            }
            let mut out = Vec::with_capacity(got.len());
            for (v, ty) in got.into_iter().zip(all) {
                out.push(to_wasm(vm, v, *ty)?);
            }
            out
        }
    };
    vm.release(mark);
    Ok(out)
}
/// Runs a function of a module to its end, with all that it calls.
fn run(vm: &mut Vm, f: Func, ty: &FuncType, args: &[Val]) -> Res<Vec<Val>> {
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

struct Module {
    module: wasmi::Module,
    exports: Rc<Vec<String>>,
    starts: bool,
    bytes: usize,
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
    let read = kobo_wasm::Module::read(bytes);
    let own = read.as_ref().map_or(bytes, |r| &r.bytes);
    let engine = wasm(vm).world().0.clone();
    match wasmi::Module::new(&engine, own) {
        Ok(module) => {
            let read = read.unwrap_or_default();
            Ok(Module {
                module,
                exports: Rc::new(read.exports),
                starts: read.starts,
                bytes: bytes.len(),
            })
        }
        Err(e) => Err(error(vm, COMPILE, &e.to_string())),
    }
}
fn kind_of(ty: &ExternType) -> &'static str {
    match ty {
        ExternType::Func(_) => "function",
        ExternType::Table(_) => "table",
        ExternType::Memory(_) => "memory",
        ExternType::Global(_) => "global",
    }
}
fn module_of(vm: &mut Vm, v: Value) -> Res<(wasmi::Module, Rc<Vec<String>>, bool)> {
    match vm.host_data::<Module>(v) {
        Some(m) => Ok((m.module.clone(), m.exports.clone(), m.starts)),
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
            let (module, names, _) = module_of(vm, v)?;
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
            let (module, ..) = module_of(vm, v)?;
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
            let (module, ..) = module_of(vm, v)?;
            let name = vm.to_text(name)?;
            let mut out = Vec::new();
            for s in module.custom_sections().filter(|s| s.name() == name) {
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
fn import(vm: &mut Vm, v: Value, ty: &ExternType) -> Res<Result<Extern, &'static str>> {
    Ok(Ok(match ty {
        ExternType::Func(ty) => {
            if !vm.is_callable(v) {
                return Ok(Err("function import requires a callable"));
            }
            Extern::Func(match func_of(vm, v) {
                Some(f) => f,
                None => asked_for(vm, v, ty.clone()),
            })
        }
        ExternType::Memory(_) => match memory::of(vm, v) {
            Some(m) => Extern::Memory(m),
            None => return Ok(Err("memory import must be a WebAssembly.Memory object")),
        },
        ExternType::Table(_) => match objects::table_of(vm, v) {
            Some(t) => Extern::Table(t),
            None => return Ok(Err("table import requires a WebAssembly.Table")),
        },
        ExternType::Global(ty) => match objects::global_of(vm, v) {
            Some(g) => Extern::Global(g),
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
                let v = to_wasm(vm, v, ty.content())?;
                let store = wasm(vm).store();
                Extern::Global(wasmi::Global::new(store, v, wasmi::Mutability::Const))
            }
        },
    }))
}
/// Makes an instance, runs what it begins with, and gives its exports.
fn put_together(vm: &mut Vm, module: Value, imports: Value) -> Res<Obj> {
    let (module, names, starts) = module_of(vm, module)?;
    let is_asking = module.imports().any(|i| i.module() != OWN);
    if (is_asking || !imports.is_undefined()) && !imports.is_object() {
        return Err(vm.type_error("The imports of a module are to be in an object"));
    }
    let mut all = Vec::new();
    for (n, i) in module.imports().enumerate() {
        if i.module() == OWN {
            let ty = i.ty().memory().copied();
            let Some(m) = ty.and_then(|ty| memory::make(vm, ty)) else {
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
        match import(vm, v, i.ty())? {
            Ok(x) => all.push(x),
            Err(why) => {
                let m = format!("Import #{n} \"{}\" \"{}\": {why}", i.module(), i.name());
                return Err(error(vm, LINK, &m));
            }
        }
    }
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
    for name in names.iter() {
        let store = wasm(vm).store();
        let Some(x) = made.get_export(&*store, name) else {
            continue;
        };
        let o = match x {
            Extern::Func(f) => function(vm, f),
            Extern::Memory(m) => memory::object(vm, m),
            Extern::Table(t) => objects::table(vm, t),
            Extern::Global(g) => objects::global(vm, g),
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
    let Some(imports) = imports else {
        return Ok(module);
    };
    let exports = put_together(vm, module, imports)?;
    let instance = new_object(vm, &INSTANCE, Instance(exports)).into();
    Ok(conv::dict(vm, &[("module", module), ("instance", instance)]).into())
}
fn validate(vm: &mut Vm, c: &Call) -> Res<Value> {
    let v = c.arg(vm, 0);
    let bytes = bytes_of(vm, v)?;
    let engine = &wasm(vm).world().0;
    Ok(wasmi::Module::validate(engine, &bytes).is_ok().into())
}
fn compile_later(vm: &mut Vm, c: &Call) -> Res<Value> {
    let v = c.arg(vm, 0);
    let r = bytes_of(vm, v).and_then(|b| from_bytes(vm, &b, None));
    as_promise(vm, r).map(Value::from)
}
fn instantiate(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (v, imports) = (c.arg(vm, 0), c.arg(vm, 1));
    let r = if vm.host_data::<Module>(v).is_some() {
        put_together(vm, v, imports).map(|e| new_object(vm, &INSTANCE, Instance(e)).into())
    } else {
        bytes_of(vm, v).and_then(|b| from_bytes(vm, &b, Some(imports)))
    };
    as_promise(vm, r).map(Value::from)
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
