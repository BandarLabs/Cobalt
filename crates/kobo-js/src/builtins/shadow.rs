//! `ShadowRealm`: a realm to run text in, from which only primitive values and
//! functions come out. A function that comes out is wrapped in one of this
//! side, which wraps what goes in and what comes back in the same way.
//!
//! The proposal is not finished and no page can count on it, so a host has to
//! ask for it with [`Vm::install_shadow_realm`].

use crate::atom::Atom;
use crate::data::{HostData, Kind};
use crate::heap::{flag, Marker};
use crate::realm::RealmId;
use crate::shape::attr;
use crate::value::{Obj, Res, Throw, Value};
use crate::vm::{Call, Vm};
use std::any::Any;

/// What an object of the class holds. The realm stays as long as its global
/// object does.
struct Shadow {
    realm: RealmId,
    global: Obj,
}
impl HostData for Shadow {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        m.object(self.global);
    }
}

impl Vm {
    /// Adds `ShadowRealm` to the running realm, and to those made with it.
    pub fn install_shadow_realm(&mut self) {
        let proto = self.new_object();
        self.intr.shadow_realm_proto = proto;
        self.def_class("ShadowRealm", 0, construct, proto);
        self.def_fn(proto, "evaluate", 1, evaluate);
        self.def_fn(proto, "importValue", 2, import_value);
        self.def_tag(proto, "ShadowRealm");
    }
}

fn construct(vm: &mut Vm, c: &Call) -> Res<Value> {
    if !c.is_construct() {
        return Err(vm.type_error("Constructor ShadowRealm requires 'new'"));
    }
    let proto = vm.proto_from(c.new_target, |i| i.shadow_realm_proto)?;
    vm.root(proto.into());
    let (realm, global) = vm.new_realm(|vm| {
        vm.install_shadow_realm();
        vm.global
    });
    let kind = Kind::host(Shadow { realm, global });
    Ok(vm.new_with(proto, kind).into())
}
fn this_realm(vm: &mut Vm, c: &Call) -> Res<RealmId> {
    match vm.host_data::<Shadow>(c.this) {
        Some(s) => Ok(s.realm),
        None => Err(vm.type_error("this is not a ShadowRealm")),
    }
}

/// Turns whatever was thrown on the other side into an error of this one.
fn from_outside<T>(vm: &mut Vm, got: Res<T>) -> Res<T> {
    got.map_err(|t| {
        if t.is_stopped() {
            return t;
        }
        // Asking the error itself what it is could run a script.
        let what = vm.show(t.value());
        vm.type_error(&format!("The other realm threw: {what}"))
    })
}

/// `PerformShadowRealmEval`
fn evaluate(vm: &mut Vm, c: &Call) -> Res<Value> {
    let realm = this_realm(vm, c)?;
    let text = c.arg(vm, 0);
    if !text.is_string() {
        return Err(vm.type_error("ShadowRealm.prototype.evaluate takes a string"));
    }
    // What cannot be read is an error of this side, all else is wrapped.
    vm.check_eval(text)?;
    let got = vm.in_realm(realm, |vm| vm.indirect_eval(text));
    let v = from_outside(vm, got)?;
    vm.root(v);
    wrap(vm, v)
}

/// `GetWrappedValue` for the running realm.
fn wrap(vm: &mut Vm, v: Value) -> Res<Value> {
    if !v.is_object() {
        return Ok(v);
    }
    if !vm.is_callable(v) {
        return Err(vm.type_error("Objects cannot pass from one realm to another"));
    }
    let name = Atom::EMPTY;
    let id = vm.register(name, 0, call_wrapped);
    let f = vm.new_closure(id, vec![v]);
    vm.root(f.into());
    // Its name and length are those of the target.
    vm.heap.obj_mut(f).flags &= !flag::LAZY;
    let target = v.as_object().unwrap_or(Obj::NONE);
    let told = name_and_length(vm, target);
    let (length, name) = from_outside(vm, told)?;
    vm.put_new(f, Atom::LENGTH, Value::num(length), attr::C);
    vm.put_new(f, Atom::NAME, name, attr::C);
    Ok(f.into())
}
/// `CopyNameAndLength`
fn name_and_length(vm: &mut Vm, target: Obj) -> Res<(f64, Value)> {
    let mut length = 0.0;
    if vm.has_own(target, Atom::LENGTH)? {
        if let Some(n) = vm.get(target, Atom::LENGTH)?.as_num() {
            if !n.is_nan() {
                length = n.trunc().max(0.0) + 0.0;
            }
        }
    }
    let name = vm.get(target, Atom::NAME)?;
    if name.is_string() {
        vm.root(name);
        return Ok((length, name));
    }
    Ok((length, vm.new_str("")))
}

/// `OrdinaryWrappedFunctionCall`. It runs in the realm the wrapper is of.
fn call_wrapped(vm: &mut Vm, c: &Call) -> Res<Value> {
    let target = vm.captured(c, 0);
    let f = target.as_object().unwrap_or(Obj::NONE);
    let there = vm.function_realm(f)?;
    let mut args = c.args_from(vm, 0);
    args.push(c.this);
    for a in &mut args {
        let v = *a;
        let got = vm.in_realm(there, |vm| wrap(vm, v));
        *a = from_outside(vm, got)?;
        vm.root(*a);
    }
    let this = args.pop().unwrap_or(Value::UNDEFINED);
    let got = vm.call(target, this, &args);
    let v = from_outside(vm, got)?;
    vm.root(v);
    wrap(vm, v)
}

fn import_value(vm: &mut Vm, c: &Call) -> Res<Value> {
    let realm = this_realm(vm, c)?;
    let v = c.arg(vm, 0);
    let specifier = vm.to_string(v)?.into();
    vm.root(specifier);
    let name = c.arg(vm, 1);
    if !name.is_string() {
        return Err(vm.type_error("The name of an export is a string"));
    }
    let out = vm.new_promise();
    vm.root(out.into());
    // The text has the running script as its own, and so the import too.
    let got = vm.in_realm(realm, |vm| {
        let text = vm.new_str("(from => import(from))");
        let f = vm.indirect_eval(text)?;
        vm.root(f);
        vm.call(f, Value::UNDEFINED, &[specifier])
    });
    let there = from_outside(vm, got)?;
    vm.root(there);
    let done = vm.register(Atom::EMPTY, 1, export_getter);
    let done = vm.new_closure(done, vec![out.into(), name]);
    vm.root(done.into());
    let failed = vm.register(Atom::EMPTY, 1, import_failed);
    let failed = vm.new_closure(failed, vec![out.into()]);
    vm.root(failed.into());
    if let Some(p) = there.as_object() {
        vm.perform_then(p, done.into(), failed.into(), Value::UNDEFINED);
    }
    Ok(out.into())
}
fn export_getter(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (out, name) = (vm.captured(c, 0), vm.captured(c, 1));
    let Some(out) = out.as_object() else {
        return Ok(Value::UNDEFINED);
    };
    let module = c.arg(vm, 0);
    match exported(vm, module, name) {
        Ok(v) => vm.resolve_promise(out, v),
        Err(t) if t.is_stopped() => return Err(t),
        Err(t) => vm.reject_promise(out, t.0),
    }
    Ok(Value::UNDEFINED)
}
fn exported(vm: &mut Vm, module: Value, name: Value) -> Res<Value> {
    let key = vm.to_key(name)?;
    let got = match module.as_object() {
        Some(o) => match vm.has_own(o, key) {
            Ok(true) => vm.get(o, key).map(Some),
            Ok(false) => Ok(None),
            Err(t) => Err(t),
        },
        None => Ok(None),
    };
    match from_outside(vm, got)? {
        Some(v) => {
            vm.root(v);
            wrap(vm, v)
        }
        None => Err(vm.type_error("The module has no export of this name")),
    }
}
fn import_failed(vm: &mut Vm, c: &Call) -> Res<Value> {
    let why = c.arg(vm, 0);
    if let Some(out) = vm.captured(c, 0).as_object() {
        match from_outside::<()>(vm, Err(Throw(why))) {
            Err(t) if t.is_stopped() => return Err(t),
            Err(t) => vm.reject_promise(out, t.0),
            Ok(()) => {}
        }
    }
    Ok(Value::UNDEFINED)
}

#[cfg(test)]
mod tests {
    use crate::{Limits, Vm};

    #[test]
    fn functions_come_out_of_a_shadow_realm_wrapped_and_objects_do_not() {
        let mut vm = Vm::new(Limits::default());
        vm.install_shadow_realm();
        let text = "
            const r = new ShadowRealm(), log = [];
            const add = r.evaluate('var n = 1; (function add(f) { return n += f(n) })');
            log.push(add.name, add(x => x * 10), add(() => 1), typeof n);
            log.push(add instanceof Function);
            for (const text of ['({})', 'throw 1', '(']) {
                try { r.evaluate(text) } catch (e) { log.push(e.name) }
            }
            log.join()";
        let Ok(v) = vm.eval_script(text, "test") else {
            panic!("it does not run");
        };
        let want = "add,11,12,undefined,true,TypeError,TypeError,SyntaxError";
        assert_eq!(vm.describe(v), want);
    }
    #[test]
    fn a_shadow_realm_goes_with_the_last_function_out_of_it() {
        let mut vm = Vm::new(Limits::default());
        vm.install_shadow_realm();
        let text = "var f = new ShadowRealm().evaluate('() => 5'); 0";
        assert!(vm.eval_script(text, "test").is_ok());
        vm.collect_garbage();
        assert!(vm.has_realm(1));
        let v = vm.eval_script("const n = f(); f = null; n", "test");
        assert_eq!(v.ok().and_then(|v| v.as_num()), Some(5.0));
        vm.collect_garbage();
        assert!(!vm.has_realm(1));
    }
}
