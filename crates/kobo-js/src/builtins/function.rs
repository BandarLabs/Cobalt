//! `Function`, its hidden relatives, and `instanceof`.

use crate::ast::FuncKind;
use crate::atom::{sym, Atom};
use crate::code::ArgsObject;
use crate::data::{Bound, Kind};
use crate::heap::{flag, Object};
use crate::program::Making;
use crate::shape::{attr, ShapeId};
use crate::value::{Env, Obj, Res, Value};
use crate::vm::{Call, Desc, NativeFn, Vm};
use std::rc::Rc;

/// Makes `Function.prototype`, itself a function, before any other function
/// can be made.
pub(crate) fn init_proto(vm: &mut Vm) {
    let id = vm.register(Atom::EMPTY, 0, nothing);
    let shape = vm.shape_of(vm.intr.object_proto);
    let mut o = Object::new(shape, Kind::Native { id, data: 0 });
    o.flags = flag::CALLABLE | flag::LAZY | flag::PROTOTYPE;
    let proto = vm.heap.object(o);
    vm.intr.function_proto = proto;
    vm.write_lazy(proto);
}

pub(crate) fn init(vm: &mut Vm) {
    let proto = vm.intr.function_proto;
    let function = vm.def_class("Function", 1, construct, proto);
    vm.intr.function = function;
    vm.intr.function_apply = vm.def_fn(proto, "apply", 2, apply);
    vm.def_fn(proto, "bind", 1, bind);
    vm.intr.function_call = vm.def_fn(proto, "call", 1, call);
    vm.def_fn(proto, "toString", 0, to_string);
    let name = vm.intern("[Symbol.hasInstance]");
    let f = vm.new_native(name, 1, has_instance);
    vm.put_new(proto, sym::HAS_INSTANCE, f.into(), 0);
    vm.intr.has_instance = f;

    let thrower = vm.new_native(Atom::EMPTY, 0, throw_always);
    vm.write_lazy(thrower);
    let frozen = vm.set_integrity(thrower, true);
    debug_assert!(matches!(frozen, Ok(true)));
    vm.intr.thrower = thrower;
    for key in [Atom::CALLER, Atom::ARGUMENTS] {
        let pair = vm.heap.pair(thrower.into(), thrower.into());
        vm.put_new(proto, key, pair, attr::C | attr::ACCESSOR);
    }

    vm.intr.async_function_proto = hidden(vm, "AsyncFunction", ASYNC);
    vm.intr.generator_function_proto = hidden(vm, "GeneratorFunction", GENERATOR);
    vm.intr.async_generator_function_proto =
        hidden(vm, "AsyncGeneratorFunction", ASYNC | GENERATOR);
}

/// Bits of [`Call::data`] for the constructors below.
const ASYNC: u32 = 1;
const GENERATOR: u32 = 2;

/// A constructor no global name leads to. Returns its prototype object.
fn hidden(vm: &mut Vm, name: &str, data: u32) -> Obj {
    let proto = vm.new_with(vm.intr.function_proto, Kind::PLAIN);
    let key = vm.intern(name);
    let run: NativeFn = construct;
    let f = vm.new_native_data(key, 1, run, data);
    vm.heap.obj_mut(f).flags |= flag::CONSTRUCTOR;
    vm.write_lazy(f);
    vm.put_new(f, Atom::PROTOTYPE, proto.into(), 0);
    let linked = vm.set_proto(f, Some(vm.intr.function));
    debug_assert!(matches!(linked, Ok(true)));
    vm.put_new(proto, Atom::CONSTRUCTOR, f.into(), attr::C);
    vm.def_tag(proto, name);
    proto
}

fn nothing(_: &mut Vm, _: &Call) -> Res<Value> {
    Ok(Value::UNDEFINED)
}

fn throw_always(vm: &mut Vm, c: &Call) -> Res<Value> {
    // Setting them does nothing; reading them does not come here.
    if c.this.as_object().is_some_and(|f| tells(vm, f)) {
        return Ok(Value::UNDEFINED);
    }
    Err(vm.type_error("'caller', 'callee', and 'arguments' may not be read or set here"))
}

/// Whether a function says who called it. The language forbids it to all but
/// the oldest kind, and to strict code.
fn tells(vm: &Vm, f: Obj) -> bool {
    let Kind::Closure { func, .. } = vm.heap.obj(f).kind else {
        return false;
    };
    let info = &vm.funcs[func as usize].info;
    !info.strict && info.kind == FuncKind::Normal && !info.is_async && !info.is_generator
}

impl Vm {
    /// `f.caller` and `f.arguments`, which no standard has and old scripts
    /// use. Both properties share one accessor, which every script can get
    /// hold of, so it is the reading of the property that is caught. `None`
    /// when the property found is another one.
    #[cold]
    #[inline(never)]
    pub(crate) fn of_running(&mut self, pair: Value, key: Atom, f: Value) -> Option<Value> {
        let o = f.as_object()?;
        if self.pair_of(pair).0 != self.intr.thrower.into() || !tells(self, o) {
            return None;
        }
        let of_frame = |vm: &Vm, i: usize| {
            let frame = vm.frames.list[i];
            let v = vm.stack.get((frame.base as usize).checked_sub(2)?);
            let o = v.as_object()?;
            let own =
                matches!(vm.heap.obj(o).kind, Kind::Closure { func, .. } if func == frame.func);
            own.then_some(o)
        };
        let count = self.frames.len();
        let Some(at) = (0..count).rev().find(|&i| of_frame(self, i) == Some(o)) else {
            return Some(Value::NULL);
        };
        if key == Atom::ARGUMENTS {
            return Some(self.arguments_of(at, f));
        }
        let is_eval = |i: &usize| {
            let func = self.frames.list[*i].func;
            self.is_native_loop(func) || self.funcs[func as usize].info.kind == FuncKind::Eval
        };
        let caller = (0..at).rev().find(|i| !is_eval(i));
        let caller = caller.and_then(|i| of_frame(self, i));
        // A function of another page is nobody's business.
        let seen = |c: &Obj| tells(self, *c) && self.realm_of(*c) == self.realm_of(o);
        Some(caller.filter(seen).map_or(Value::NULL, Value::object))
    }

    /// The arguments object of a running function, or one made of what its
    /// parameters hold: how many arguments there were is not kept for every
    /// call.
    fn arguments_of(&mut self, frame: usize, f: Value) -> Value {
        let frame = self.frames.list[frame];
        let base = frame.base as usize;
        let Some(code) = self.funcs[frame.func as usize].code.clone() else {
            return Value::NULL;
        };
        let mut places = Vec::new();
        if let ArgsObject::Kept(r) = code.args_object {
            let at = base + usize::from(r);
            if self.stack.get(at).is_empty() {
                let argc = frame.rec as usize;
                let o = self.arguments_object(&code, base - 2 - argc, argc, false);
                self.stack.set(at, o.into());
            }
            return self.stack.get(at);
        }
        if let ArgsObject::Plain(r) | ArgsObject::Mapped(r) = code.args_object {
            places.push(self.stack.get(base + usize::from(r)));
            // The register serves another purpose when an inner function or
            // `eval` can see the object.
            let mut env = frame.env;
            for _ in 0..8 {
                if env == Env::NONE {
                    break;
                }
                let scope = self.heap.env(env);
                places.extend((0..scope.capacity() as u32).map(|i| scope.get(i)));
                env = scope.parent;
            }
        }
        let found = places.into_iter().find(|v| {
            v.as_object().is_some_and(|o| {
                matches!(
                    self.heap.obj(o).kind,
                    Kind::Arguments | Kind::MappedArguments(_)
                ) && self.own_data(o, Atom::CALLEE) == Some(f)
            })
        });
        if let Some(v) = found {
            return v;
        }
        let n = usize::from(code.params);
        let list: Vec<Value> = self.stack.part(base, n).iter().map(|v| v.get()).collect();
        let o = self.new_with(self.intr.object_proto, Kind::Arguments);
        self.root(o.into());
        for v in list {
            self.heap
                .push_elem(o, if v.is_empty() { Value::UNDEFINED } else { v });
        }
        self.put_new(o, Atom::LENGTH, Value::from_usize(n), attr::HIDDEN);
        let values = self.intr.array_values.into();
        self.put_new(o, sym::ITERATOR, values, attr::HIDDEN);
        self.put_new(o, Atom::CALLEE, f, attr::HIDDEN);
        o.into()
    }
}

/// `Function(...)`, `GeneratorFunction(...)` and so on: all arguments but the
/// last are parameters.
fn construct(vm: &mut Vm, c: &Call) -> Res<Value> {
    let last = c.argc.saturating_sub(1);
    let mut params = vm.heap.name(Atom::EMPTY);
    let mut is_vouched = true;
    let mut text = |vm: &mut Vm, v: Value| match vm.script_text(v) {
        Some((t, vouched)) => {
            is_vouched &= vouched;
            Ok(t)
        }
        None => {
            is_vouched = false;
            vm.to_string(v)
        }
    };
    let comma = vm.heap.char(b',');
    for i in 0..last {
        let p = c.arg(vm, i);
        let p = text(vm, p)?;
        if i > 0 {
            params = vm.concat(params, comma)?;
        }
        params = vm.concat(params, p)?;
    }
    let body = if c.argc == 0 {
        vm.heap.name(Atom::EMPTY)
    } else {
        let b = c.arg(vm, last);
        text(vm, b)?
    };
    let new_target = if c.is_construct() {
        c.new_target
    } else {
        c.func.into()
    };
    let making = Making {
        params: Some(params),
        text: body,
        is_async: c.data & ASYNC != 0,
        is_generator: c.data & GENERATOR != 0,
        is_vouched: is_vouched && c.argc > 0,
    };
    vm.compile_dynamic(&making, new_target)
}

fn this_callable(vm: &mut Vm, c: &Call, method: &str) -> Res<Value> {
    if vm.is_callable(c.this) {
        return Ok(c.this);
    }
    Err(vm.type_error(&format!(
        "Function.prototype.{method} was called on something that is not a function"
    )))
}

fn call(vm: &mut Vm, c: &Call) -> Res<Value> {
    let f = this_callable(vm, c, "call")?;
    let this = c.arg(vm, 0);
    // The usual few arguments need no list on the heap.
    match c.argc {
        0 | 1 => vm.call(f, this, &[]),
        2 => {
            let a = [c.arg(vm, 1)];
            vm.call(f, this, &a)
        }
        3 => {
            let a = [c.arg(vm, 1), c.arg(vm, 2)];
            vm.call(f, this, &a)
        }
        _ => {
            let args = c.args_from(vm, 1);
            vm.call(f, this, &args)
        }
    }
}

fn apply(vm: &mut Vm, c: &Call) -> Res<Value> {
    let f = this_callable(vm, c, "apply")?;
    let this = c.arg(vm, 0);
    let list = c.arg(vm, 1);
    if list.is_nullish() {
        return vm.call(f, this, &[]);
    }
    let args = applied(vm, list)?;
    vm.call(f, this, &args)
}
/// The arguments that `apply` is given as a list.
pub(crate) fn applied(vm: &mut Vm, list: Value) -> Res<Vec<Value>> {
    match forwarded(vm, list) {
        Some(args) => Ok(args),
        None => vm.list_from(list),
    }
}

/// The values of an arguments object nobody has tampered with, for
/// `f.apply(this, arguments)`.
fn forwarded(vm: &mut Vm, v: Value) -> Option<Vec<Value>> {
    let o = v.as_object()?;
    if !matches!(
        vm.heap.obj(o).kind,
        Kind::Arguments | Kind::MappedArguments(_)
    ) {
        return None;
    }
    let len = vm.own_data(o, Atom::LENGTH)?.as_index()? as usize;
    let ob = vm.heap.obj(o);
    if ob.sparse.is_some() || ob.elems().len() != len {
        return None;
    }
    let mut list = ob.elems().to_vec();
    if let Kind::MappedArguments(map) = &ob.kind {
        for (at, slot) in list.iter_mut().zip(&map.slots) {
            if let Some(slot) = slot {
                *at = vm.heap.env(map.env).get(*slot);
            }
        }
    }
    if list.iter().any(|v| v.is_empty()) {
        return None;
    }
    Some(list)
}

fn bind(vm: &mut Vm, c: &Call) -> Res<Value> {
    let target = this_callable(vm, c, "bind")?;
    let Some(target) = target.as_object() else {
        return Ok(Value::UNDEFINED);
    };
    let proto = vm.proto_of(target)?.unwrap_or(Obj::NONE);
    let args = c.args_from(vm, 1);
    let given = args.len() as f64;
    vm.heap.note(48 + args.len() * 8);
    let constructor = vm.heap.obj(target).flags & flag::CONSTRUCTOR;
    let this = c.arg(vm, 0);
    let bound = Bound {
        target,
        this,
        args: args.into(),
        length: 0,
        name: vm.heap.name(Atom::EMPTY),
    };
    let f = vm.new_with(proto, Kind::Bound(Box::new(bound)));
    vm.heap.obj_mut(f).flags |= flag::CALLABLE | constructor;

    let mut length = 0.0;
    if vm.has_own(target, Atom::LENGTH)? {
        if let Some(n) = vm.get(target, Atom::LENGTH)?.as_num() {
            // Infinity stays, minus infinity and not-a-number end at zero.
            if !n.is_nan() {
                length = (n.trunc() - given).max(0.0) + 0.0;
            }
        }
    }
    let name = vm.get(target, Atom::NAME)?;
    let name = name
        .as_string()
        .unwrap_or_else(|| vm.heap.name(Atom::EMPTY));
    if length <= f64::from(u32::MAX) && vm.heap.str_len(name) < 1 << 16 {
        let ob = vm.heap.obj_mut(f);
        if let Kind::Bound(b) = &mut ob.kind {
            (b.length, b.name) = (length as u32, name);
            ob.flags |= flag::LAZY;
            return Ok(f.into());
        }
    }
    vm.put_new(f, Atom::LENGTH, Value::num(length), attr::C);
    let name = vm.bound_name(name)?;
    vm.put_new(f, Atom::NAME, name.into(), attr::C);
    Ok(f.into())
}

/// Text in UTF-8 that may also hold lone surrogates, as UTF-16.
fn units_of(text: &[u8]) -> Vec<u16> {
    let mut out = Vec::with_capacity(text.len());
    let mut at = 0;
    let next = |i: usize| u32::from(text.get(i).copied().unwrap_or(0x80) & 0x3F);
    while let Some(&b) = text.get(at) {
        let b = u32::from(b);
        let (c, n) = if b < 0x80 {
            (b, 1)
        } else if b < 0xE0 {
            ((b & 0x1F) << 6 | next(at + 1), 2)
        } else if b < 0xF0 {
            ((b & 0x0F) << 12 | next(at + 1) << 6 | next(at + 2), 3)
        } else {
            (
                (b & 0x07) << 18 | next(at + 1) << 12 | next(at + 2) << 6 | next(at + 3),
                4,
            )
        };
        if c < 0x10000 {
            out.push(c as u16);
        } else {
            let c = c - 0x10000;
            out.push(0xD800 + (c >> 10 & 0x3FF) as u16);
            out.push(0xDC00 + (c & 0x3FF) as u16);
        }
        at += n;
    }
    out
}

fn to_string(vm: &mut Vm, c: &Call) -> Res<Value> {
    let name = match c.this.as_object().map(|o| &vm.heap.head(o).kind) {
        Some(Kind::Closure { func, .. }) => {
            let f = &vm.funcs[*func as usize];
            let whole = f.shown.clone();
            let (from, to) = (f.text_start as usize, f.text_end as usize);
            let source = Rc::clone(&f.source);
            let part = source.text.part(from, to);
            let text = whole
                .as_deref()
                .or_else(|| part.get(from..to))
                .unwrap_or(b"");
            vm.reserve(text.len() * 2)?;
            return Ok(if text.is_ascii() {
                vm.new_latin1(text.to_vec())
            } else {
                vm.new_units(units_of(text))
            });
        }
        Some(Kind::Native { id, .. }) => vm.natives[*id as usize].name,
        Some(Kind::NativeWith(b)) => vm.natives[b.0 as usize].name,
        _ => {
            this_callable(vm, c, "toString")?;
            Atom::EMPTY
        }
    };
    let mut name = vm.heap.atoms.text(name);
    // Only a proper name may stand there, not that of the getter of `$&`.
    let word = name
        .strip_prefix("get ")
        .or(name.strip_prefix("set "))
        .unwrap_or(&name);
    if !word.starts_with('[')
        && !word
            .chars()
            .all(|c| c.is_alphanumeric() || c == '_' || c == '$')
    {
        name.clear();
    }
    Ok(vm.new_str(&format!("function {name}() {{ [native code] }}")))
}

fn has_instance(vm: &mut Vm, c: &Call) -> Res<Value> {
    let v = c.arg(vm, 0);
    Ok(ordinary_has_instance(vm, c.this, v)?.into())
}

/// `OrdinaryHasInstance`: whether `f.prototype` is among the prototypes of
/// `v`.
pub(crate) fn ordinary_has_instance(vm: &mut Vm, f: Value, v: Value) -> Res<bool> {
    let mut f = f;
    let f = loop {
        if !vm.is_callable(f) {
            return Ok(false);
        }
        let Some(o) = f.as_object() else {
            return Ok(false);
        };
        let Kind::Bound(b) = &vm.heap.head(o).kind else {
            break o;
        };
        // A bound function asks its target, which may be bound as well. The
        // chain can be long, so the usual answer is found without recursion.
        let target = b.target;
        let m = vm.method(target.into(), sym::HAS_INSTANCE)?;
        match m {
            Some(m) if m == Value::object(vm.intr.has_instance) => {}
            Some(m) => {
                let r = vm.call(m, target.into(), &[v])?;
                return Ok(vm.truthy(r));
            }
            None => {}
        }
        f = target.into();
        vm.tick()?;
    };
    let Some(mut at) = v.as_object() else {
        return Ok(false);
    };
    let Some(proto) = vm.get(f, Atom::PROTOTYPE)?.as_object() else {
        return Err(vm.type_error("Function has non-object prototype in instanceof check"));
    };
    let mark = vm.mark();
    loop {
        let ob = vm.heap.obj(at);
        let next = if ob.has(flag::EXOTIC) {
            vm.tick()?;
            vm.release(mark);
            vm.root(at.into());
            match vm.proto_of(at)? {
                Some(p) => p,
                None => return Ok(false),
            }
        } else {
            vm.heap.shapes.proto(ob.shape)
        };
        if next == proto {
            return Ok(true);
        }
        if next.is_none() {
            return Ok(false);
        }
        at = next;
    }
}

/// `v instanceof target`
pub(crate) fn instance_of(vm: &mut Vm, v: Value, target: Value) -> Res<bool> {
    if !target.is_object() {
        return Err(vm.type_error("Right-hand side of 'instanceof' is not an object"));
    }
    match vm.method(target, sym::HAS_INSTANCE)? {
        Some(m) if m == Value::object(vm.intr.has_instance) => ordinary_has_instance(vm, target, v),
        Some(m) => {
            let r = vm.call(m, target, &[v])?;
            Ok(vm.truthy(r))
        }
        None => {
            if !vm.is_callable(target) {
                return Err(vm.type_error("Right-hand side of 'instanceof' is not callable"));
            }
            ordinary_has_instance(vm, target, v)
        }
    }
}

/// What `x instanceof F` found out about functions of one shape: that they do
/// it the ordinary way, and where their `prototype` is. True for as long as
/// the epoch lasts.
#[derive(Clone, Copy)]
pub(crate) struct Ordinary {
    shape: ShapeId,
    epoch: u32,
    slot: u32,
}
impl Ordinary {
    pub const NOTHING: Ordinary = Ordinary {
        shape: ShapeId::NONE,
        epoch: 0,
        slot: 0,
    };
}

/// `v instanceof target` for functions and objects of the ordinary kinds, or
/// nothing when it has to be done by the book.
pub(crate) fn quick_instance(vm: &mut Vm, v: Value, target: Value) -> Option<bool> {
    let f = target.as_object()?;
    let ob = vm.heap.obj(f);
    if ob.flags & (flag::LAZY | flag::EXOTIC) != 0 || !matches!(ob.kind, Kind::Closure { .. }) {
        return None;
    }
    let known = vm.ordinary;
    let slot = if known.shape == ob.shape && known.epoch == vm.heap.shapes.epoch {
        known.slot
    } else {
        learn_ordinary(vm, f)?
    };
    let proto = vm.heap.obj(f).slot(slot).as_object()?;
    let Some(mut o) = v.as_object() else {
        return Some(false);
    };
    loop {
        let ob = vm.heap.obj(o);
        if ob.flags & flag::EXOTIC != 0 && matches!(ob.kind, Kind::Proxy(_)) {
            return None;
        }
        o = vm.heap.shapes.get(ob.shape).proto;
        if o.is_none() || o == proto {
            return Some(!o.is_none());
        }
    }
}
#[inline(never)]
fn learn_ordinary(vm: &mut Vm, f: Obj) -> Option<u32> {
    let shape = vm.heap.obj(f).shape;
    let mut at = f;
    loop {
        let ob = vm.heap.obj(at);
        if ob.flags & (flag::LAZY | flag::EXOTIC) != 0 {
            return None;
        }
        if let Some((slot, attrs)) = vm.heap.shapes.find(ob.shape, sym::HAS_INSTANCE) {
            if attrs & attr::ACCESSOR != 0 || ob.slot(slot) != vm.intr.has_instance.into() {
                return None;
            }
            break;
        }
        at = vm.heap.shapes.get(ob.shape).proto;
        if at.is_none() {
            return None;
        }
    }
    let (slot, attrs) = vm.heap.shapes.find(shape, Atom::PROTOTYPE)?;
    if attrs & attr::ACCESSOR != 0 {
        return None;
    }
    vm.ordinary = Ordinary {
        shape,
        epoch: vm.heap.shapes.epoch,
        slot,
    };
    Some(slot)
}

/// Ties the generator functions' prototypes to the generators', which are
/// made later. Does nothing where that has been done.
pub(crate) fn link_generators(vm: &mut Vm) {
    let i = &vm.intr;
    let pairs = [
        (i.generator_function_proto, i.generator_proto),
        (i.async_generator_function_proto, i.async_generator_proto),
    ];
    for (functions, objects) in pairs {
        if functions.is_none() || objects.is_none() {
            continue;
        }
        for (from, key, to) in [
            (functions, Atom::PROTOTYPE, objects),
            (objects, Atom::CONSTRUCTOR, functions),
        ] {
            let done = vm.define_or_throw(from, key, &Desc::data(to.into(), attr::C));
            debug_assert!(done.is_ok());
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::{Limits, Vm};

    fn run(source: &str) -> String {
        let mut vm = Vm::new(Limits::default());
        match vm.eval_script(source, "test") {
            Ok(v) => vm.describe(v),
            Err(t) => vm.describe(t.value()),
        }
    }

    #[test]
    fn an_old_function_knows_who_called_it_and_with_what() {
        for (text, expected) in [
            (
                "function f() { return f.caller === g } function g() { return f() } g()",
                "true",
            ),
            ("function f() { return f.caller } f()", "null"),
            (
                "function f() { return f.caller } (function () { 'use strict'; return f() })()",
                "null",
            ),
            (
                "function f() { return f.caller } (function* () { yield f() })().next().value",
                "null",
            ),
            (
                "function f() { return f.caller === g } function g() { return eval('f()') } g()",
                "true",
            ),
            (
                "function f() { return f.caller === g } function g() { return [1].map(f)[0] } g()",
                "true",
            ),
            (
                "function f(a) { return f.arguments.length + f.arguments[1] } f(1, 2, 3)",
                "5",
            ),
            (
                "function f(a) { return (() => f.arguments[2])() } f(1, 2, 3)",
                "3",
            ),
            (
                "function f(a) { return g() } function g() { return f.arguments[0] } f(4)",
                "4",
            ),
            (
                "function f(n) { return n ? f(n - 1) : f.arguments[0] + 1 } f(3)",
                "1",
            ),
            (
                "function f() {} [f.caller, f.arguments, f.hasOwnProperty('caller')].join()",
                ",,false",
            ),
            (
                "function f(o) { return o.arguments } f({ arguments: 6 })",
                "6",
            ),
            ("(function () { 'use strict' }).caller", "TypeError"),
            ("(() => 1).arguments", "TypeError"),
        ] {
            assert!(run(text).starts_with(expected), "{text}: {}", run(text));
        }
    }
}
