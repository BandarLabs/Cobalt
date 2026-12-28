//! Proxies: every internal method, asking the handler's trap and then holding
//! its answer against what the target promises.
//!
//! The checks after a trap are what lets the rest of the engine trust an
//! object it knows nothing about: a property reported as fixed is fixed, and
//! an object reported as closed stays closed.

use crate::atom::Atom;
use crate::data::{Ahead, Kind, ProxyData};
use crate::shape::QuickHasher;
use crate::value::{Obj, Res, Throw, Value};
use crate::vm::{Desc, Prop, Vm};
use std::collections::HashSet;
use std::hash::BuildHasherDefault;

struct Trap {
    target: Obj,
    handler: Value,
    /// `None` when the handler leaves this to the target.
    run: Option<Value>,
}

impl Vm {
    /// Looks up a trap. Target and handler are kept alive for the operation,
    /// because the proxy may be revoked in the middle of it.
    fn trap(&mut self, o: Obj, name: Atom) -> Res<Trap> {
        // A chain of prototypes that leads through a proxy need not end.
        self.tick()?;
        let (target, handler, ahead) = match &self.heap.head(o).kind {
            Kind::Proxy(p) => (p.target, p.handler, p.ahead),
            _ => (Obj::NONE, Obj::NONE, None),
        };
        if let Some(ahead) = ahead {
            let target = ahead(self, o)?;
            self.root(target.into());
            return Ok(Trap {
                target,
                handler: Value::UNDEFINED,
                run: None,
            });
        }
        if handler.is_none() || target.is_none() {
            let name = self.heap.atoms.text(name);
            return Err(self.type_error(&format!(
                "Cannot perform '{name}' on a proxy that has been revoked"
            )));
        }
        self.root(target.into());
        self.root(handler.into());
        let run = self.method(handler.into(), name)?;
        Ok(Trap {
            target,
            handler: handler.into(),
            run,
        })
    }

    /// An object that passes on everything done to it to another one, which
    /// `ahead` names each time. The first of them is `target`, and it stays
    /// alive with the object.
    pub fn new_stand_in(&mut self, target: Obj, ahead: Ahead) -> Obj {
        self.new_with(
            Obj::NONE,
            Kind::Proxy(Box::new(ProxyData {
                target,
                handler: Obj::NONE,
                ahead: Some(ahead),
            })),
        )
    }
    /// The object a stand-in keeps; `None` for every other object.
    pub fn stand_in_target(&self, o: Obj) -> Option<Obj> {
        match &self.heap.head(o).kind {
            Kind::Proxy(p) if p.ahead.is_some() => Some(p.target),
            _ => None,
        }
    }
    pub fn set_stand_in_target(&mut self, o: Obj, target: Obj) {
        if let Kind::Proxy(p) = &mut self.heap.obj_mut(o).kind {
            p.target = target;
        }
    }

    #[cold]
    fn broken(&mut self, trap: &str, key: Atom, why: &str) -> Throw {
        let key = self.key_text(key);
        self.type_error(&format!("'{trap}' on proxy: {why} (property '{key}')"))
    }
    #[cold]
    fn broken_plainly(&mut self, trap: &str, why: &str) -> Throw {
        self.type_error(&format!("'{trap}' on proxy: {why}"))
    }

    pub(crate) fn proxy_get(&mut self, o: Obj, key: Atom, receiver: Value) -> Res<Value> {
        self.nested(|vm| {
            let t = vm.trap(o, Atom::GET)?;
            let Some(run) = t.run else { return vm.lookup(t.target, key, receiver) };
            let name = vm.atom_value(key);
            let v = vm.call(run, t.handler, &[t.target.into(), name, receiver])?;
            if let Some(p) = vm.get_own(t.target, key)? {
                if !p.configurable() {
                    if p.is_accessor() {
                        if p.get.is_undefined() && !v.is_undefined() {
                            return Err(vm.broken("get", key, "the target has an accessor without a getter here, so the trap must report undefined"));
                        }
                    } else if !p.writable() && !vm.same_value(v, p.value) {
                        return Err(vm.broken("get", key, "the target's value is read-only and fixed, and the trap reported another one"));
                    }
                }
            }
            Ok(v)
        })
    }

    pub(crate) fn proxy_set(&mut self, o: Obj, key: Atom, v: Value, receiver: Value) -> Res<bool> {
        self.nested(|vm| {
            let t = vm.trap(o, Atom::SET)?;
            let Some(run) = t.run else {
                return vm.set_with(t.target, key, v, receiver);
            };
            let name = vm.atom_value(key);
            let r = vm.call(run, t.handler, &[t.target.into(), name, v, receiver])?;
            if !vm.truthy(r) {
                return Ok(false);
            }
            if let Some(p) = vm.get_own(t.target, key)? {
                if !p.configurable() {
                    if p.is_accessor() {
                        if p.set.is_undefined() {
                            return Err(vm.broken(
                                "set",
                                key,
                                "the target has an accessor without a setter here",
                            ));
                        }
                    } else if !p.writable() && !vm.same_value(v, p.value) {
                        return Err(vm.broken(
                            "set",
                            key,
                            "the target's value is read-only and fixed",
                        ));
                    }
                }
            }
            Ok(true)
        })
    }

    pub(crate) fn proxy_has(&mut self, o: Obj, key: Atom) -> Res<bool> {
        self.nested(|vm| {
            let t = vm.trap(o, Atom::HAS)?;
            let Some(run) = t.run else {
                return vm.has(t.target, key);
            };
            let name = vm.atom_value(key);
            let r = vm.call(run, t.handler, &[t.target.into(), name])?;
            if vm.truthy(r) {
                return Ok(true);
            }
            if let Some(p) = vm.get_own(t.target, key)? {
                if !p.configurable() {
                    return Err(vm.broken(
                        "has",
                        key,
                        "the target's property is fixed and cannot be denied",
                    ));
                }
                if !vm.is_extensible(t.target)? {
                    return Err(vm.broken(
                        "has",
                        key,
                        "the target is not extensible, so its property cannot be denied",
                    ));
                }
            }
            Ok(false)
        })
    }

    pub(crate) fn proxy_delete(&mut self, o: Obj, key: Atom) -> Res<bool> {
        self.nested(|vm| {
            let t = vm.trap(o, Atom::DELETE_PROPERTY)?;
            let Some(run) = t.run else {
                return vm.delete(t.target, key);
            };
            let name = vm.atom_value(key);
            let r = vm.call(run, t.handler, &[t.target.into(), name])?;
            if !vm.truthy(r) {
                return Ok(false);
            }
            if let Some(p) = vm.get_own(t.target, key)? {
                if !p.configurable() {
                    return Err(vm.broken("deleteProperty", key, "the target's property is fixed"));
                }
                if !vm.is_extensible(t.target)? {
                    return Err(vm.broken(
                        "deleteProperty",
                        key,
                        "the target is not extensible and still has it",
                    ));
                }
            }
            Ok(true)
        })
    }

    pub(crate) fn proxy_get_own(&mut self, o: Obj, key: Atom) -> Res<Option<Prop>> {
        const TRAP: &str = "getOwnPropertyDescriptor";
        self.nested(|vm| {
            let t = vm.trap(o, Atom::GET_OWN_PROPERTY_DESCRIPTOR)?;
            let Some(run) = t.run else {
                return vm.get_own(t.target, key);
            };
            let name = vm.atom_value(key);
            let r = vm.call(run, t.handler, &[t.target.into(), name])?;
            if !r.is_object() && !r.is_undefined() {
                return Err(vm.broken(
                    TRAP,
                    key,
                    "the trap returned neither an object nor undefined",
                ));
            }
            let there = vm.get_own(t.target, key)?;
            if r.is_undefined() {
                let Some(there) = there else { return Ok(None) };
                if !there.configurable() {
                    return Err(vm.broken(
                        TRAP,
                        key,
                        "the target's property is fixed and cannot be denied",
                    ));
                }
                if !vm.is_extensible(t.target)? {
                    return Err(vm.broken(
                        TRAP,
                        key,
                        "the target is not extensible, so its property cannot be denied",
                    ));
                }
                return Ok(None);
            }
            let extensible = vm.is_extensible(t.target)?;
            let given = vm.to_desc(r)?;
            let p = complete(&given);
            if !vm.compatible(extensible, &p.to_desc(), there.as_ref()) {
                return Err(vm.broken(
                    TRAP,
                    key,
                    "the descriptor does not fit the target's property",
                ));
            }
            if !p.configurable() {
                match there {
                    Some(there) if !there.configurable() => {
                        if !p.is_accessor() && !p.writable() && there.writable() {
                            return Err(vm.broken(
                                TRAP,
                                key,
                                "the trap reported a writable property as read-only and fixed",
                            ));
                        }
                    }
                    _ => {
                        return Err(vm.broken(
                            TRAP,
                            key,
                            "the trap reported as fixed what the target does not have fixed",
                        ))
                    }
                }
            }
            for v in [p.value, p.get, p.set] {
                vm.root(v);
            }
            Ok(Some(p))
        })
    }

    pub(crate) fn proxy_define(&mut self, o: Obj, key: Atom, d: &Desc) -> Res<bool> {
        const TRAP: &str = "defineProperty";
        self.nested(|vm| {
            let t = vm.trap(o, Atom::DEFINE_PROPERTY)?;
            let Some(run) = t.run else {
                return vm.define_own(t.target, key, d);
            };
            let desc = vm.partial_desc(d);
            let name = vm.atom_value(key);
            let r = vm.call(run, t.handler, &[t.target.into(), name, desc])?;
            if !vm.truthy(r) {
                return Ok(false);
            }
            let there = vm.get_own(t.target, key)?;
            let extensible = vm.is_extensible(t.target)?;
            let fixing = d.configurable == Some(false);
            let Some(there) = there else {
                if !extensible {
                    return Err(vm.broken(
                        TRAP,
                        key,
                        "the target is not extensible and does not have it",
                    ));
                }
                if fixing {
                    return Err(vm.broken(
                        TRAP,
                        key,
                        "a fixed property was reported as defined and the target does not have it",
                    ));
                }
                return Ok(true);
            };
            if !vm.compatible(extensible, d, Some(&there)) {
                return Err(vm.broken(
                    TRAP,
                    key,
                    "the descriptor does not fit the target's property",
                ));
            }
            if fixing && there.configurable() {
                return Err(vm.broken(
                    TRAP,
                    key,
                    "a fixed property was reported as defined and the target's can change",
                ));
            }
            if !there.is_accessor()
                && !there.configurable()
                && there.writable()
                && d.writable == Some(false)
            {
                return Err(vm.broken(
                    TRAP,
                    key,
                    "a read-only property was reported as defined and the target's is writable",
                ));
            }
            Ok(true)
        })
    }

    pub(crate) fn proxy_own_keys(&mut self, o: Obj) -> Res<Vec<Atom>> {
        const TRAP: &str = "ownKeys";
        self.nested(|vm| {
            let t = vm.trap(o, Atom::OWN_KEYS)?;
            let Some(run) = t.run else {
                return vm.own_keys(t.target);
            };
            let r = vm.call(run, t.handler, &[t.target.into()])?;
            let Some(list) = r.as_object() else {
                return Err(vm.broken_plainly(TRAP, "the trap did not return an object"));
            };
            let len = vm.length_of(list)?;
            let mut keys = Vec::new();
            let mut left: HashSet<Atom, BuildHasherDefault<QuickHasher>> = HashSet::default();
            let mut i = 0.0;
            while i < len {
                let mark = vm.mark();
                let v = vm.get_index(list, i)?;
                let key = match (v.as_string(), v.as_symbol()) {
                    (Some(s), _) => vm.heap.str_atom(s),
                    (_, Some(a)) => a,
                    _ => {
                        let t = vm.show(v);
                        return Err(
                            vm.broken_plainly(TRAP, &format!("{t} is not a valid property name"))
                        );
                    }
                };
                // A repeated key is reported only after the whole list has
                // been read; until then it is enough to stop collecting.
                if left.insert(key) || keys.len() < left.len() + 1 {
                    keys.push(key);
                }
                vm.release(mark);
                vm.tick()?;
                i += 1.0;
            }
            if keys.len() != left.len() {
                return Err(vm.broken_plainly(TRAP, "the trap returned duplicate entries"));
            }
            let extensible = vm.is_extensible(t.target)?;
            let mut fixed = Vec::new();
            let mut loose = Vec::new();
            for key in vm.own_keys(t.target)? {
                let mark = vm.mark();
                match vm.get_own(t.target, key)? {
                    Some(p) if !p.configurable() => fixed.push(key),
                    _ => loose.push(key),
                }
                vm.release(mark);
            }
            for key in fixed {
                if !left.remove(&key) {
                    return Err(vm.broken(
                        TRAP,
                        key,
                        "the result leaves out a fixed property of the target",
                    ));
                }
            }
            if extensible {
                return Ok(keys);
            }
            for key in loose {
                if !left.remove(&key) {
                    return Err(vm.broken(
                        TRAP,
                        key,
                        "the result leaves out a property of a target that is not extensible",
                    ));
                }
            }
            if !left.is_empty() {
                return Err(vm.broken_plainly(
                    TRAP,
                    "the result has extra keys and the target is not extensible",
                ));
            }
            Ok(keys)
        })
    }

    pub(crate) fn proxy_get_proto(&mut self, o: Obj) -> Res<Option<Obj>> {
        const TRAP: &str = "getPrototypeOf";
        self.nested(|vm| {
            let t = vm.trap(o, Atom::GET_PROTOTYPE_OF)?;
            let Some(run) = t.run else {
                return vm.proto_of(t.target);
            };
            let r = vm.call(run, t.handler, &[t.target.into()])?;
            if !r.is_object() && !r.is_null() {
                return Err(vm.broken_plainly(TRAP, "the trap returned neither an object nor null"));
            }
            let proto = r.as_object();
            if !vm.is_extensible(t.target)? && vm.proto_of(t.target)? != proto {
                return Err(vm.broken_plainly(
                    TRAP,
                    "the target is not extensible and has another prototype",
                ));
            }
            Ok(proto)
        })
    }

    pub(crate) fn proxy_set_proto(&mut self, o: Obj, proto: Option<Obj>) -> Res<bool> {
        self.nested(|vm| {
            let t = vm.trap(o, Atom::SET_PROTOTYPE_OF)?;
            let Some(run) = t.run else {
                return vm.set_proto(t.target, proto);
            };
            let p = proto.map_or(Value::NULL, Value::object);
            let r = vm.call(run, t.handler, &[t.target.into(), p])?;
            if !vm.truthy(r) {
                return Ok(false);
            }
            if !vm.is_extensible(t.target)? && vm.proto_of(t.target)? != proto {
                return Err(vm.broken_plainly(
                    "setPrototypeOf",
                    "the target is not extensible and has another prototype",
                ));
            }
            Ok(true)
        })
    }

    pub(crate) fn proxy_is_extensible(&mut self, o: Obj) -> Res<bool> {
        self.nested(|vm| {
            let t = vm.trap(o, Atom::IS_EXTENSIBLE)?;
            if vm.stand_in_target(o).is_some() {
                return Ok(true);
            }
            let Some(run) = t.run else {
                return vm.is_extensible(t.target);
            };
            let r = vm.call(run, t.handler, &[t.target.into()])?;
            let said = vm.truthy(r);
            if vm.is_extensible(t.target)? != said {
                return Err(
                    vm.broken_plainly("isExtensible", "the trap's result is not the target's")
                );
            }
            Ok(said)
        })
    }

    pub(crate) fn proxy_prevent_extensions(&mut self, o: Obj) -> Res<bool> {
        self.nested(|vm| {
            let t = vm.trap(o, Atom::PREVENT_EXTENSIONS)?;
            if vm.stand_in_target(o).is_some() {
                // What it stands for may be another object tomorrow.
                return Ok(false);
            }
            let Some(run) = t.run else {
                return vm.prevent_extensions(t.target);
            };
            let r = vm.call(run, t.handler, &[t.target.into()])?;
            let said = vm.truthy(r);
            if said && vm.is_extensible(t.target)? {
                return Err(vm.broken_plainly(
                    "preventExtensions",
                    "the trap returned true and the target is still extensible",
                ));
            }
            Ok(said)
        })
    }
}

/// `CompletePropertyDescriptor`: what is missing becomes false or undefined.
fn complete(d: &Desc) -> Prop {
    use crate::shape::attr;
    let mut attrs = 0;
    if d.enumerable == Some(true) {
        attrs |= attr::E;
    }
    if d.configurable == Some(true) {
        attrs |= attr::C;
    }
    if d.is_accessor() {
        attrs |= attr::ACCESSOR;
    } else if d.writable == Some(true) {
        attrs |= attr::W;
    }
    Prop {
        value: d.value.unwrap_or_default(),
        get: d.get.unwrap_or_default(),
        set: d.set.unwrap_or_default(),
        attrs,
    }
}

/// `[[Call]]`
pub(crate) fn proxy_call(vm: &mut Vm, o: Obj, this: Value, args: &[Value]) -> Res<Value> {
    vm.nested(|vm| {
        let t = vm.trap(o, Atom::APPLY)?;
        let Some(run) = t.run else {
            return vm.call(t.target.into(), this, args);
        };
        let list = vm.new_array(args.to_vec());
        vm.call(run, t.handler, &[t.target.into(), this, list.into()])
    })
}

/// `[[Construct]]`
pub(crate) fn proxy_construct(vm: &mut Vm, o: Obj, args: &[Value], new_target: Obj) -> Res<Value> {
    vm.nested(|vm| {
        let t = vm.trap(o, Atom::CONSTRUCT)?;
        let Some(run) = t.run else {
            return vm.construct(t.target, args, new_target);
        };
        let list = vm.new_array(args.to_vec());
        let r = vm.call(
            run,
            t.handler,
            &[t.target.into(), list.into(), new_target.into()],
        )?;
        if !r.is_object() {
            return Err(vm.broken_plainly("construct", "the trap did not return an object"));
        }
        Ok(r)
    })
}
