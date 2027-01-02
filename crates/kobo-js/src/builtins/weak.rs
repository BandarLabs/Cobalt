//! `WeakMap`, `WeakSet`, `WeakRef` and `FinalizationRegistry`.
//!
//! The tables are keyed by the place of an object in the heap, or by the
//! number of a symbol. The collector removes what belongs to a dead key
//! before the place can be used again, so a stale number is never found.

use super::collections::construct_from;
use crate::atom::Atom;
use crate::data::{FinalizationData, Kind, WeakData, WeakKey};
use crate::value::{Obj, Res, Throw, Value};
use crate::vm::{Call, Vm};

fn value_of(key: WeakKey) -> Value {
    match key {
        WeakKey::Object(n) => Value::object(Obj(n)),
        WeakKey::Symbol(n) => Value::symbol(Atom(n)),
    }
}

#[cold]
fn wrong_this(vm: &mut Vm, what: &str, v: Value) -> Throw {
    let t = vm.show(v);
    vm.type_error(&format!("This method needs a {what}, not {t}"))
}
#[cold]
fn wrong_key(vm: &mut Vm, v: Value) -> Throw {
    let t = vm.show(v);
    vm.type_error(&format!(
        "{t} cannot be held weakly: only objects and symbols of their own can"
    ))
}

fn this_map(vm: &mut Vm, c: &Call) -> Res<Obj> {
    if let Some(o) = c.this.as_object() {
        if matches!(vm.heap.obj(o).kind, Kind::WeakMap(_)) {
            return Ok(o);
        }
    }
    Err(wrong_this(vm, "WeakMap", c.this))
}
fn this_set(vm: &mut Vm, c: &Call) -> Res<Obj> {
    if let Some(o) = c.this.as_object() {
        if matches!(vm.heap.obj(o).kind, Kind::WeakSet(_)) {
            return Ok(o);
        }
    }
    Err(wrong_this(vm, "WeakSet", c.this))
}

fn get(vm: &Vm, o: Obj, key: WeakKey) -> Option<Value> {
    match &vm.heap.head(o).kind {
        Kind::WeakMap(d) | Kind::WeakSet(d) => d.entries.get(&key).copied(),
        _ => None,
    }
}
fn put(vm: &mut Vm, o: Obj, key: WeakKey, v: Value) -> Res<()> {
    let (len, room) = match &vm.heap.head(o).kind {
        Kind::WeakMap(d) | Kind::WeakSet(d) => (d.entries.len(), d.entries.capacity()),
        _ => return Ok(()),
    };
    if len == room {
        let more = len.max(3).saturating_mul(48);
        if more > 1 << 20 {
            // Asking for memory may collect.
            vm.root(o.into());
            vm.root(value_of(key));
            vm.root(v);
            vm.reserve(more)?;
        }
        vm.heap.note(more / 2);
    }
    if let Kind::WeakMap(d) | Kind::WeakSet(d) = &mut vm.heap.obj_mut(o).kind {
        d.entries.insert(key, v);
    }
    Ok(())
}
fn remove(vm: &mut Vm, o: Obj, key: Value) -> bool {
    let Some(key) = vm.weak_key(key) else {
        return false;
    };
    match &mut vm.heap.obj_mut(o).kind {
        Kind::WeakMap(d) | Kind::WeakSet(d) => d.entries.remove(&key).is_some(),
        _ => false,
    }
}

// ---- WeakMap ----

fn map_constructor(vm: &mut Vm, c: &Call) -> Res<Value> {
    if !c.is_construct() {
        return Err(vm.type_error("Constructor WeakMap requires 'new'"));
    }
    let proto = vm.proto_from(c.new_target, |i| i.weak_map_proto)?;
    let o = vm.new_with(proto, Kind::WeakMap(Box::<WeakData>::default()));
    let iterable = c.arg(vm, 0);
    construct_from(vm, o, iterable, true)
}
fn map_get(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = this_map(vm, c)?;
    let key = vm.weak_key(c.arg(vm, 0));
    Ok(key.and_then(|k| get(vm, o, k)).unwrap_or_default())
}
fn map_set(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = this_map(vm, c)?;
    let (k, v) = (c.arg(vm, 0), c.arg(vm, 1));
    let Some(key) = vm.weak_key(k) else {
        return Err(wrong_key(vm, k));
    };
    put(vm, o, key, v)?;
    Ok(c.this)
}
fn map_has(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = this_map(vm, c)?;
    let key = vm.weak_key(c.arg(vm, 0));
    Ok(key.is_some_and(|k| get(vm, o, k).is_some()).into())
}
fn map_delete(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = this_map(vm, c)?;
    let k = c.arg(vm, 0);
    Ok(remove(vm, o, k).into())
}
fn map_get_or_insert(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = this_map(vm, c)?;
    let (k, v) = (c.arg(vm, 0), c.arg(vm, 1));
    let Some(key) = vm.weak_key(k) else {
        return Err(wrong_key(vm, k));
    };
    if let Some(old) = get(vm, o, key) {
        return Ok(old);
    }
    put(vm, o, key, v)?;
    Ok(v)
}
fn map_get_or_insert_computed(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = this_map(vm, c)?;
    let (k, callback) = (c.arg(vm, 0), c.arg(vm, 1));
    let Some(key) = vm.weak_key(k) else {
        return Err(wrong_key(vm, k));
    };
    vm.callable(callback)?;
    if let Some(old) = get(vm, o, key) {
        return Ok(old);
    }
    let v = vm.call(callback, Value::UNDEFINED, &[k])?;
    // The function may have added the key itself; its answer wins.
    put(vm, o, key, v)?;
    Ok(v)
}

// ---- WeakSet ----

fn set_constructor(vm: &mut Vm, c: &Call) -> Res<Value> {
    if !c.is_construct() {
        return Err(vm.type_error("Constructor WeakSet requires 'new'"));
    }
    let proto = vm.proto_from(c.new_target, |i| i.weak_set_proto)?;
    let o = vm.new_with(proto, Kind::WeakSet(Box::<WeakData>::default()));
    let iterable = c.arg(vm, 0);
    construct_from(vm, o, iterable, false)
}
fn set_add(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = this_set(vm, c)?;
    let k = c.arg(vm, 0);
    let Some(key) = vm.weak_key(k) else {
        return Err(wrong_key(vm, k));
    };
    put(vm, o, key, Value::UNDEFINED)?;
    Ok(c.this)
}
fn set_has(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = this_set(vm, c)?;
    let key = vm.weak_key(c.arg(vm, 0));
    Ok(key.is_some_and(|k| get(vm, o, k).is_some()).into())
}
fn set_delete(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = this_set(vm, c)?;
    let k = c.arg(vm, 0);
    Ok(remove(vm, o, k).into())
}

// ---- WeakRef ----

/// `AddToKeptObjects`: what a script has been handed stays alive until the
/// job ends, so that asking twice gives the same answer.
fn keep(vm: &mut Vm, v: Value) {
    if vm.kept.last() == Some(&v) {
        return;
    }
    vm.kept.push(v);
    let len = vm.kept.len();
    if len >= 1024 && len.is_power_of_two() {
        // A loop over a few references must not grow the list for ever.
        let mut seen = std::collections::HashSet::new();
        vm.kept.retain(|v| seen.insert(*v));
    }
}

impl Vm {
    /// Something for the host to hold in place of an object, which may go all
    /// the same. `None` for what is no object.
    pub fn hold_weakly(&mut self, v: Value) -> Option<Obj> {
        let key = self.weak_key(v)?;
        let proto = self.intr.weak_ref_proto;
        Some(self.new_with(proto, Kind::WeakRef(Some(key))))
    }
    /// The object that is [held so](Vm::hold_weakly), if it is still there.
    pub fn held_weakly(&mut self, o: Obj) -> Option<Value> {
        let Kind::WeakRef(target) = &self.heap.head(o).kind else {
            return None;
        };
        let v = target.map(value_of)?;
        keep(self, v);
        Some(v)
    }
}

fn ref_constructor(vm: &mut Vm, c: &Call) -> Res<Value> {
    if !c.is_construct() {
        return Err(vm.type_error("Constructor WeakRef requires 'new'"));
    }
    let target = c.arg(vm, 0);
    let Some(key) = vm.weak_key(target) else {
        return Err(wrong_key(vm, target));
    };
    let proto = vm.proto_from(c.new_target, |i| i.weak_ref_proto)?;
    let o = vm.new_with(proto, Kind::WeakRef(Some(key)));
    keep(vm, target);
    Ok(o.into())
}
fn ref_deref(vm: &mut Vm, c: &Call) -> Res<Value> {
    let kind = c.this.as_object().map(|o| &vm.heap.head(o).kind);
    let Some(Kind::WeakRef(target)) = kind else {
        return Err(wrong_this(vm, "WeakRef", c.this));
    };
    let Some(v) = target.map(value_of) else {
        return Ok(Value::UNDEFINED);
    };
    keep(vm, v);
    Ok(v)
}

// ---- FinalizationRegistry ----

fn registry_constructor(vm: &mut Vm, c: &Call) -> Res<Value> {
    if !c.is_construct() {
        return Err(vm.type_error("Constructor FinalizationRegistry requires 'new'"));
    }
    let cleanup = c.arg(vm, 0);
    vm.callable(cleanup)?;
    let proto = vm.proto_from(c.new_target, |i| i.finalization_proto)?;
    let data = FinalizationData {
        cleanup,
        cells: Vec::new(),
    };
    Ok(vm
        .new_with(proto, Kind::Finalization(Box::new(data)))
        .into())
}
fn this_registry(vm: &mut Vm, c: &Call) -> Res<Obj> {
    if let Some(o) = c.this.as_object() {
        if matches!(vm.heap.obj(o).kind, Kind::Finalization(_)) {
            return Ok(o);
        }
    }
    Err(wrong_this(vm, "FinalizationRegistry", c.this))
}
fn registry_register(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = this_registry(vm, c)?;
    let (target, held, token) = (c.arg(vm, 0), c.arg(vm, 1), c.arg(vm, 2));
    let Some(key) = vm.weak_key(target) else {
        return Err(wrong_key(vm, target));
    };
    if target == held {
        return Err(vm.type_error("The target and the held value must not be the same"));
    }
    let token_key = vm.weak_key(token);
    if token_key.is_none() && !token.is_undefined() {
        return Err(wrong_key(vm, token));
    }
    if let Kind::Finalization(d) = &mut vm.heap.obj_mut(o).kind {
        d.cells.push((key, held, token_key));
    }
    vm.heap.note(32);
    Ok(Value::UNDEFINED)
}
fn registry_unregister(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = this_registry(vm, c)?;
    let token = c.arg(vm, 0);
    let Some(key) = vm.weak_key(token) else {
        return Err(wrong_key(vm, token));
    };
    let mut removed = false;
    if let Kind::Finalization(d) = &mut vm.heap.obj_mut(o).kind {
        let before = d.cells.len();
        d.cells.retain(|cell| cell.2 != Some(key));
        removed = d.cells.len() != before;
    }
    Ok(removed.into())
}

pub(crate) fn init(vm: &mut Vm) {
    let object_proto = vm.intr.object_proto;

    let proto = vm.new_with(object_proto, Kind::PLAIN);
    vm.intr.weak_map_proto = proto;
    vm.def_class("WeakMap", 0, map_constructor, proto);
    vm.def_fn(proto, "delete", 1, map_delete);
    vm.def_fn(proto, "get", 1, map_get);
    vm.def_fn(proto, "set", 2, map_set);
    vm.def_fn(proto, "has", 1, map_has);
    vm.def_fn(proto, "getOrInsert", 2, map_get_or_insert);
    vm.def_fn(proto, "getOrInsertComputed", 2, map_get_or_insert_computed);
    vm.def_tag(proto, "WeakMap");

    let proto = vm.new_with(object_proto, Kind::PLAIN);
    vm.intr.weak_set_proto = proto;
    vm.def_class("WeakSet", 0, set_constructor, proto);
    vm.def_fn(proto, "delete", 1, set_delete);
    vm.def_fn(proto, "has", 1, set_has);
    vm.def_fn(proto, "add", 1, set_add);
    vm.def_tag(proto, "WeakSet");

    let proto = vm.new_with(object_proto, Kind::PLAIN);
    vm.intr.weak_ref_proto = proto;
    vm.def_class("WeakRef", 1, ref_constructor, proto);
    vm.def_fn(proto, "deref", 0, ref_deref);
    vm.def_tag(proto, "WeakRef");

    let proto = vm.new_with(object_proto, Kind::PLAIN);
    vm.intr.finalization_proto = proto;
    vm.def_class("FinalizationRegistry", 1, registry_constructor, proto);
    vm.def_fn(proto, "register", 2, registry_register);
    vm.def_fn(proto, "unregister", 1, registry_unregister);
    vm.def_tag(proto, "FinalizationRegistry");
}

#[cfg(test)]
mod tests {
    use crate::{Limits, Vm};

    #[test]
    fn a_long_chain_through_weak_maps_is_followed_in_one_go() {
        let text = "
            const m = new WeakMap, maps = new WeakMap, seen = new WeakRef({});
            const head = {}, first = {};
            let key = head, map = maps;
            for (let i = 0; i < 100000; i++) {
                const next = {}, inner = new WeakMap;
                m.set(key, next);
                map.set(first, inner);
                [key, map] = [next, inner];
            }
            key = map = null;
            globalThis.length = () => {
                let n = 0, k = 0;
                for (let at = head; at = m.get(at);) n++;
                for (let at = maps; at = at.get(first);) k++;
                return [n, k, seen.deref()].join();
            }";
        let mut vm = Vm::new(Limits::default());
        assert!(vm.eval_script(text, "test").is_ok());
        assert!(vm.run_jobs().is_ok());
        vm.collect_garbage();
        let got = vm.eval_script("length()", "test").ok();
        assert_eq!(
            got.map(|v| vm.describe(v)).as_deref(),
            Some("100000,100000,")
        );
    }

    #[test]
    fn a_value_in_a_weak_map_goes_with_its_key_even_when_it_leads_back_to_it() {
        let text = "
            const m = new WeakMap, refs = [];
            for (let i = 0; i < 3; i++) {
                const key = {}, value = { key };
                m.set(key, value);
                refs.push(new WeakRef(value));
                if (i === 1) globalThis.kept = key;
            }";
        let mut vm = Vm::new(Limits::default());
        assert!(vm.eval_script(text, "test").is_ok());
        assert!(vm.run_jobs().is_ok());
        vm.collect_garbage();
        let read = "refs.map(r => r.deref() === undefined).join()";
        let got = vm.eval_script(read, "test").ok();
        assert_eq!(
            got.map(|v| vm.describe(v)).as_deref(),
            Some("true,false,true")
        );
    }
}
