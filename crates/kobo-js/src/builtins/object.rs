//! `Object` and `Object.prototype`.

use crate::atom::{array_index, sym, Atom, View};
use crate::data::Kind;
use crate::heap::flag;
use crate::shape::{attr, QuickMap};
use crate::value::{Obj, Res, Value, V};
use crate::vm::{Call, Desc, Vm};

pub(crate) fn init(vm: &mut Vm) {
    let proto = vm.intr.object_proto;
    let f = vm.def_class("Object", 1, construct, proto);
    vm.intr.object = f;
    vm.def_fn(f, "assign", 2, assign);
    vm.def_fn(f, "create", 2, create);
    vm.def_fn(f, "defineProperties", 2, define_properties);
    vm.def_fn(f, "defineProperty", 3, define_property);
    vm.def_fn(f, "entries", 1, entries);
    vm.def_fn(f, "freeze", 1, freeze);
    vm.def_fn(f, "fromEntries", 1, from_entries);
    vm.def_fn(
        f,
        "getOwnPropertyDescriptor",
        2,
        get_own_property_descriptor,
    );
    vm.def_fn(
        f,
        "getOwnPropertyDescriptors",
        1,
        get_own_property_descriptors,
    );
    vm.def_fn(f, "getOwnPropertyNames", 1, get_own_property_names);
    vm.def_fn(f, "getOwnPropertySymbols", 1, get_own_property_symbols);
    vm.def_fn(f, "getPrototypeOf", 1, get_prototype_of);
    vm.def_fn(f, "groupBy", 2, group_by);
    vm.def_fn(f, "hasOwn", 2, has_own);
    vm.def_fn(f, "is", 2, is);
    vm.def_fn(f, "isExtensible", 1, is_extensible);
    vm.def_fn(f, "isFrozen", 1, is_frozen);
    vm.def_fn(f, "isSealed", 1, is_sealed);
    vm.def_fn(f, "keys", 1, keys);
    vm.def_fn(f, "preventExtensions", 1, prevent_extensions);
    vm.def_fn(f, "seal", 1, seal);
    vm.def_fn(f, "setPrototypeOf", 2, set_prototype_of);
    vm.def_fn(f, "values", 1, values);

    vm.def_fn(proto, "__defineGetter__", 2, define_getter);
    vm.def_fn(proto, "__defineSetter__", 2, define_setter);
    vm.def_fn(proto, "hasOwnProperty", 1, has_own_property);
    vm.def_fn(proto, "__lookupGetter__", 1, lookup_getter);
    vm.def_fn(proto, "__lookupSetter__", 1, lookup_setter);
    vm.def_fn(proto, "isPrototypeOf", 1, is_prototype_of);
    vm.def_fn(proto, "propertyIsEnumerable", 1, property_is_enumerable);
    let to_string = vm.def_fn(proto, "toString", 0, to_string);
    vm.intr.object_to_string = to_string;
    vm.def_fn(proto, "valueOf", 0, value_of);
    vm.def_accessor(proto, Atom::PROTO, Some(get_proto), Some(set_proto));
    vm.def_fn(proto, "toLocaleString", 0, to_locale_string);
}

fn construct(vm: &mut Vm, c: &Call) -> Res<Value> {
    if c.is_construct() && c.new_target != Value::object(c.func) {
        let proto = vm.proto_from(c.new_target, |i| i.object_proto)?;
        return Ok(vm.new_with(proto, Kind::PLAIN).into());
    }
    let v = c.arg(vm, 0);
    if v.is_nullish() {
        return Ok(vm.new_object().into());
    }
    Ok(vm.to_object(v)?.into())
}

/// `RequireObjectCoercible`
fn coercible(vm: &mut Vm, v: Value) -> Res<()> {
    if v.is_nullish() {
        return Err(vm.type_error("Cannot convert undefined or null to object"));
    }
    Ok(())
}

/// The object given to a method that takes nothing else.
fn object_arg(vm: &mut Vm, v: Value, method: &str) -> Res<Obj> {
    match v.as_object() {
        Some(o) => Ok(o),
        None => {
            let t = vm.show(v);
            Err(vm.type_error(&format!(
                "Object.{method} called on {t}, which is not an object"
            )))
        }
    }
}

// ---- Looking at all properties at once ----

/// An array index that is too large to be written into an [`Atom`]. It comes
/// before the names in an object's order, which is not where shapes keep it.
pub(super) fn is_large_index(vm: &Vm, key: Atom) -> bool {
    match vm.heap.atoms.string(key).view() {
        v @ View::Latin1(s) => s.len() == 10 && s[0].is_ascii_digit() && array_index(v).is_some(),
        View::Wide(_) => false,
    }
}

/// Asks for the room that a snapshot of a long list takes.
fn room_for_snapshot(vm: &mut Vm, o: Obj) -> Res<()> {
    match vm.heap.obj(o).elems().len() {
        len if len > crate::vm::MANY => vm.reserve(len * size_of::<(Atom, Value)>()),
        _ => Ok(()),
    }
}

/// An ordinary object's enumerable properties in order, read all at once.
/// `None` when looking at them one by one might tell a difference: something
/// may run a script (a proxy, or a getter unless `getters` allows them) or
/// the order needs care.
fn snapshot(vm: &Vm, o: Obj, symbols: bool, getters: bool) -> Option<Vec<(Atom, Value)>> {
    let ob = vm.heap.obj(o);
    if ob.has(flag::EXOTIC | flag::LAZY) || vm.has_places(o) {
        return None;
    }
    let shape = ob.shape;
    let named = vm.heap.shapes.get(shape).count as usize;
    let mut list = Vec::with_capacity(ob.elems().len() + named);
    if let Some(sparse) = &ob.sparse {
        for (&i, e) in sparse.iter() {
            if e.attrs & attr::E == 0 {
                continue;
            }
            if i >= 1 << 31 || (e.attrs & attr::ACCESSOR != 0 && !getters) {
                return None;
            }
            list.push((Atom::from_index(i), e.value));
        }
    }
    for (i, &v) in ob.elems().iter().enumerate() {
        if !v.is_empty() {
            list.push((
                Atom::from_index(u32::try_from(i).ok().filter(|&i| i < 1 << 31)?),
                v,
            ));
        }
    }
    let mut found_symbol = false;
    for (slot, p) in vm.heap.shapes.props(shape) {
        if p.key.is_symbol() {
            found_symbol |= symbols && p.attrs & attr::E != 0;
            continue;
        }
        if is_large_index(vm, p.key) {
            return None;
        }
        if p.attrs & attr::E == 0 {
            continue;
        }
        if p.attrs & attr::ACCESSOR != 0 && !getters {
            return None;
        }
        list.push((p.key, ob.slot(slot)));
    }
    if found_symbol {
        for (slot, p) in vm.heap.shapes.props(shape) {
            if !p.key.is_symbol() || p.attrs & attr::E == 0 || vm.heap.atoms.symbol(p.key).private {
                continue;
            }
            if p.attrs & attr::ACCESSOR != 0 && !getters {
                return None;
            }
            list.push((p.key, ob.slot(slot)));
        }
    }
    Some(list)
}

/// What `keys`, `values` and `entries` give.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Want {
    Keys,
    Values,
    Entries,
}

fn listing(vm: &mut Vm, c: &Call, want: Want) -> Res<Value> {
    let v = c.arg(vm, 0);
    let o = vm.to_object(v)?;
    let mut out = Vec::new();
    room_for_snapshot(vm, o)?;
    if let Some(list) = snapshot(vm, o, false, want == Want::Keys) {
        vm.heap.work(list.len() * 32);
        vm.reserve(list.len() * if want == Want::Entries { 200 } else { 48 })?;
        out.reserve_exact(list.len());
        for (key, value) in list {
            out.push(match want {
                // Nothing collects before the array below holds these.
                Want::Keys => vm.heap.name(key).into(),
                Want::Values => value,
                Want::Entries => {
                    let k = vm.heap.name(key).into();
                    vm.new_array(vec![k, value]).into()
                }
            });
        }
        return Ok(vm.new_array(out).into());
    }
    let result = vm.new_array(Vec::new());
    for key in vm.own_keys(o)? {
        if key.is_symbol() {
            continue;
        }
        let mark = vm.mark();
        if vm.get_own(o, key)?.is_some_and(|p| p.enumerable()) {
            let item = match want {
                Want::Keys => vm.atom_str(key),
                Want::Values => vm.get(o, key)?,
                Want::Entries => {
                    let value = vm.get(o, key)?;
                    let k = vm.atom_str(key);
                    vm.new_array(vec![k, value]).into()
                }
            };
            append(vm, result, item);
        }
        vm.release(mark);
        vm.tick()?;
    }
    Ok(result.into())
}

/// Adds an element to an array only the engine knows yet.
fn append(vm: &mut Vm, array: Obj, v: Value) {
    vm.heap.push_elem(array, v);
    let len = vm.heap.obj(array).elems().len() as u32;
    vm.heap.obj_mut(array).kind = Kind::Array(len);
}

fn keys(vm: &mut Vm, c: &Call) -> Res<Value> {
    listing(vm, c, Want::Keys)
}
fn values(vm: &mut Vm, c: &Call) -> Res<Value> {
    listing(vm, c, Want::Values)
}
fn entries(vm: &mut Vm, c: &Call) -> Res<Value> {
    listing(vm, c, Want::Entries)
}

// ---- Object.assign ----

/// Whether assigning to `key` finds nothing on the prototypes that would
/// have a say in it.
fn unclaimed(vm: &Vm, proto: Obj, key: Atom) -> bool {
    let mut at = proto;
    for _ in 0..64 {
        if at.is_none() {
            return true;
        }
        let ob = vm.heap.obj(at);
        if ob.has(flag::EXOTIC | flag::LAZY)
            || (matches!(ob.kind, Kind::Array(_)) && key == Atom::LENGTH)
        {
            return false;
        }
        if vm.heap.shapes.find(ob.shape, key).is_some() {
            return false;
        }
        at = vm.heap.shapes.proto(ob.shape);
    }
    false
}

/// `to[key] = v` for a named key when that is a plain store. Says whether it
/// was done.
fn quick_put(vm: &mut Vm, to: Obj, key: Atom, v: Value) -> bool {
    if key.is_index() {
        return false;
    }
    let ob = vm.heap.obj(to);
    if ob.has(flag::EXOTIC | flag::LAZY) || !matches!(ob.kind, Kind::Plain) {
        return false;
    }
    let (shape, open) = (ob.shape, !ob.has(flag::NOT_EXTENSIBLE));
    if let Some((slot, attrs)) = vm.heap.shapes.find_quick(shape, key) {
        let plain = attrs & (attr::W | attr::ACCESSOR) == attr::W;
        if plain {
            vm.heap.set_slot(to, slot, v);
        }
        return plain;
    }
    if !open || !unclaimed(vm, vm.heap.shapes.proto(shape), key) {
        return false;
    }
    vm.put_new(to, key, v, attr::ALL);
    true
}

/// Fills an empty object with a copy of another that is laid out the same
/// way: `Object.assign({}, options)`. Says whether it was done.
fn quick_copy(vm: &mut Vm, to: Obj, from: Obj) -> bool {
    let (t, f) = (vm.heap.obj(to), vm.heap.obj(from));
    let refuse = flag::EXOTIC | flag::LAZY | flag::NOT_EXTENSIBLE | flag::PROTOTYPE;
    if t.has(refuse)
        || !matches!(t.kind, Kind::Plain)
        || f.has(flag::EXOTIC | flag::LAZY)
        || !f.elems().is_empty()
        || f.sparse.is_some()
        || to == from
    {
        return false;
    }
    let shapes = &vm.heap.shapes;
    let (ts, fs) = (shapes.get(t.shape), shapes.get(f.shape));
    if ts.count != 0 || ts.own || fs.own || ts.proto != fs.proto {
        return false;
    }
    let (proto, count, shape) = (fs.proto, fs.count, f.shape);
    let mut next = 0;
    for (slot, p) in shapes.props(shape) {
        // A shape that is shared has no gaps, so slots are counted from zero.
        let odd = slot != next
            || p.attrs != attr::ALL
            || (p.key.is_symbol() && vm.heap.atoms.symbol(p.key).private)
            || !unclaimed(vm, proto, p.key);
        if odd {
            return false;
        }
        next += 1;
    }
    if next != count {
        return false;
    }
    vm.heap.copy_slots(to, from, count);
    true
}

fn assign(vm: &mut Vm, c: &Call) -> Res<Value> {
    let to = c.arg(vm, 0);
    let to = vm.to_object(to)?;
    for i in 1..c.argc {
        let source = c.arg(vm, i);
        if source.is_nullish() {
            continue;
        }
        let from = vm.to_object(source)?;
        if !quick_copy(vm, to, from) {
            assign_from(vm, to, from)?;
        }
    }
    Ok(to.into())
}

fn assign_from(vm: &mut Vm, to: Obj, from: Obj) -> Res<()> {
    let mut next = None;
    room_for_snapshot(vm, from)?;
    if let Some(list) = snapshot(vm, from, true, false) {
        for (key, v) in list {
            if !quick_put(vm, to, key, v) {
                next = Some(key);
                break;
            }
        }
        if next.is_none() {
            return Ok(());
        }
    }
    // Nothing so far could run a script, so the keys are still what they were
    // at the start. From `next` on, everything is done step by step.
    let mut keys = vm.own_keys(from)?;
    if let Some(at) = next.and_then(|key| keys.iter().position(|&k| k == key)) {
        keys.drain(..at);
    }
    for key in keys {
        let mark = vm.mark();
        if vm.get_own(from, key)?.is_some_and(|p| p.enumerable()) {
            let v = vm.get(from, key)?;
            vm.set(to, key, v)?;
        }
        vm.release(mark);
        vm.tick()?;
    }
    Ok(())
}

// ---- Defining properties ----

fn create(vm: &mut Vm, c: &Call) -> Res<Value> {
    let proto = match c.arg(vm, 0).unpack() {
        V::Object(o) => o,
        V::Null => Obj::NONE,
        _ => return Err(vm.type_error("Object prototype may only be an Object or null")),
    };
    let o = vm.new_with(proto, Kind::PLAIN);
    let props = c.arg(vm, 1);
    if !props.is_undefined() {
        define_all(vm, o, props)?;
    }
    Ok(o.into())
}

/// `ObjectDefineProperties`: every descriptor is read before the first
/// property is defined.
fn define_all(vm: &mut Vm, o: Obj, props: Value) -> Res<()> {
    let props = vm.to_object(props)?;
    let mut list: Vec<(Atom, Desc)> = Vec::new();
    for key in vm.own_keys(props)? {
        if vm.get_own(props, key)?.is_some_and(|p| p.enumerable()) {
            let d = vm.get(props, key)?;
            list.push((key, vm.to_desc(d)?));
        }
    }
    for (key, d) in &list {
        vm.define_or_throw(o, *key, d)?;
    }
    Ok(())
}

fn define_properties(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = c.arg(vm, 0);
    let o = object_arg(vm, o, "defineProperties")?;
    let props = c.arg(vm, 1);
    define_all(vm, o, props)?;
    Ok(o.into())
}

fn define_property(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = c.arg(vm, 0);
    let o = object_arg(vm, o, "defineProperty")?;
    let key = c.arg(vm, 1);
    let key = vm.to_key(key)?;
    let d = c.arg(vm, 2);
    let d = vm.to_desc(d)?;
    vm.define_or_throw(o, key, &d)?;
    Ok(o.into())
}

fn get_own_property_descriptor(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = c.arg(vm, 0);
    let o = vm.to_object(o)?;
    let key = c.arg(vm, 1);
    let key = vm.to_key(key)?;
    let p = vm.get_own(o, key)?;
    Ok(vm.from_desc(p))
}

fn get_own_property_descriptors(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = c.arg(vm, 0);
    let o = vm.to_object(o)?;
    let keys = vm.own_keys(o)?;
    let result = vm.new_object();
    for key in keys {
        let mark = vm.mark();
        if let Some(p) = vm.get_own(o, key)? {
            let d = vm.from_desc(Some(p));
            vm.create_data_or_throw(result, key, d)?;
        }
        vm.release(mark);
        vm.tick()?;
    }
    Ok(result.into())
}

fn own_names(vm: &mut Vm, c: &Call, symbols: bool) -> Res<Value> {
    let o = c.arg(vm, 0);
    let o = vm.to_object(o)?;
    let keys = vm.own_keys(o)?;
    vm.reserve(keys.len() * 48)?;
    let mut out = Vec::with_capacity(if symbols { 0 } else { keys.len() });
    for key in keys {
        if key.is_symbol() == symbols {
            out.push(vm.atom_value(key));
        }
    }
    Ok(vm.new_array(out).into())
}

fn get_own_property_names(vm: &mut Vm, c: &Call) -> Res<Value> {
    own_names(vm, c, false)
}
fn get_own_property_symbols(vm: &mut Vm, c: &Call) -> Res<Value> {
    own_names(vm, c, true)
}

// ---- Prototypes and integrity ----

fn get_prototype_of(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = c.arg(vm, 0);
    let o = vm.to_object(o)?;
    Ok(vm.proto_of(o)?.map_or(Value::NULL, Value::object))
}

fn set_prototype_of(vm: &mut Vm, c: &Call) -> Res<Value> {
    let v = c.arg(vm, 0);
    coercible(vm, v)?;
    let proto = c.arg(vm, 1);
    if !proto.is_object() && !proto.is_null() {
        return Err(vm.type_error("Object prototype may only be an Object or null"));
    }
    if let Some(o) = v.as_object() {
        change_proto(vm, o, proto.as_object())?;
    }
    Ok(v)
}

fn change_proto(vm: &mut Vm, o: Obj, proto: Option<Obj>) -> Res<()> {
    if vm.set_proto(o, proto)? {
        return Ok(());
    }
    // Asking a proxy again would be seen.
    if vm.heap.obj(o).has(flag::NOT_EXTENSIBLE) {
        return Err(vm.type_error("The object is not extensible, so its prototype cannot change"));
    }
    Err(vm.type_error("The object's prototype cannot be set to this value"))
}

fn is_extensible(vm: &mut Vm, c: &Call) -> Res<Value> {
    match c.arg(vm, 0).as_object() {
        Some(o) => Ok(vm.is_extensible(o)?.into()),
        None => Ok(Value::FALSE),
    }
}

fn prevent_extensions(vm: &mut Vm, c: &Call) -> Res<Value> {
    let v = c.arg(vm, 0);
    if let Some(o) = v.as_object() {
        if !vm.prevent_extensions(o)? {
            return Err(vm.type_error("Cannot prevent extensions of this object"));
        }
    }
    Ok(v)
}

fn harden(vm: &mut Vm, c: &Call, freeze: bool) -> Res<Value> {
    let v = c.arg(vm, 0);
    if let Some(o) = v.as_object() {
        if !vm.set_integrity(o, freeze)? {
            let word = if freeze { "freeze" } else { "seal" };
            return Err(vm.type_error(&format!("Cannot {word} this object")));
        }
    }
    Ok(v)
}
fn freeze(vm: &mut Vm, c: &Call) -> Res<Value> {
    harden(vm, c, true)
}
fn seal(vm: &mut Vm, c: &Call) -> Res<Value> {
    harden(vm, c, false)
}
fn is_frozen(vm: &mut Vm, c: &Call) -> Res<Value> {
    match c.arg(vm, 0).as_object() {
        Some(o) => Ok(vm.test_integrity(o, true)?.into()),
        None => Ok(Value::TRUE),
    }
}
fn is_sealed(vm: &mut Vm, c: &Call) -> Res<Value> {
    match c.arg(vm, 0).as_object() {
        Some(o) => Ok(vm.test_integrity(o, false)?.into()),
        None => Ok(Value::TRUE),
    }
}

// ---- The rest of the constructor's methods ----

fn is(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (a, b) = (c.arg(vm, 0), c.arg(vm, 1));
    Ok(vm.same_value(a, b).into())
}

fn has_own(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = c.arg(vm, 0);
    let o = vm.to_object(o)?;
    let key = c.arg(vm, 1);
    let key = vm.read_key(o, key, true)?;
    if key.is_none() {
        return Ok(Value::FALSE);
    }
    Ok(vm.has_own(o, key)?.into())
}

/// The first two elements of a pair, when reading them is a plain look into
/// an array.
fn quick_pair(vm: &Vm, o: Obj) -> Option<(Value, Value)> {
    let ob = vm.heap.obj(o);
    if !matches!(ob.kind, Kind::Array(_)) || ob.sparse.is_some() {
        return None;
    }
    let (a, b) = (*ob.elems().first()?, *ob.elems().get(1)?);
    (!a.is_empty() && !b.is_empty()).then_some((a, b))
}

fn from_entries(vm: &mut Vm, c: &Call) -> Res<Value> {
    let entries = c.arg(vm, 0);
    coercible(vm, entries)?;
    let result = vm.new_object();
    vm.iterate(entries, |vm, item| {
        let Some(o) = item.as_object() else {
            let t = vm.show(item);
            return Err(vm.type_error(&format!("Iterator value {t} is not an entry object")));
        };
        let (key, value) = match quick_pair(vm, o) {
            // The key's conversion may change the array these came from.
            Some((k, v)) => (vm.root(k), vm.root(v)),
            None => (
                vm.get(o, Atom::from_index(0))?,
                vm.get(o, Atom::from_index(1))?,
            ),
        };
        let key = vm.to_key(key)?;
        vm.create_data_or_throw(result, key, value)
    })?;
    Ok(result.into())
}

fn group_by(vm: &mut Vm, c: &Call) -> Res<Value> {
    let items = c.arg(vm, 0);
    coercible(vm, items)?;
    let f = c.arg(vm, 1);
    let f = vm.callable(f)?;
    // The groups live in an array of the engine's own while scripts run.
    let groups = vm.new_array(Vec::new());
    let mut found: QuickMap<Atom, Obj> = QuickMap::default();
    let mut order: Vec<Atom> = Vec::new();
    let mut at = 0_usize;
    vm.iterate(items, |vm, item| {
        let key = vm.call(f, Value::UNDEFINED, &[item, Value::from_usize(at)])?;
        let key = vm.to_key(key)?;
        at += 1;
        let group = match found.get(&key) {
            Some(&g) => g,
            None => {
                let g = vm.new_array(Vec::new());
                append(vm, groups, g.into());
                found.insert(key, g);
                order.push(key);
                g
            }
        };
        append(vm, group, item);
        Ok(())
    })?;
    let result = vm.new_with(Obj::NONE, Kind::PLAIN);
    for key in order {
        if let Some(&g) = found.get(&key) {
            vm.create_data_or_throw(result, key, g.into())?;
        }
    }
    Ok(result.into())
}

// ---- Object.prototype ----

fn has_own_property(vm: &mut Vm, c: &Call) -> Res<Value> {
    let key = c.arg(vm, 0);
    let key = vm.to_key(key)?;
    let o = vm.to_object(c.this)?;
    Ok(vm.has_own(o, key)?.into())
}

fn property_is_enumerable(vm: &mut Vm, c: &Call) -> Res<Value> {
    let key = c.arg(vm, 0);
    let key = vm.to_key(key)?;
    let o = vm.to_object(c.this)?;
    Ok(vm.get_own(o, key)?.is_some_and(|p| p.enumerable()).into())
}

fn is_prototype_of(vm: &mut Vm, c: &Call) -> Res<Value> {
    let Some(mut at) = c.arg(vm, 0).as_object() else {
        return Ok(Value::FALSE);
    };
    let o = vm.to_object(c.this)?;
    let mark = vm.mark();
    while let Some(p) = vm.proto_of(at)? {
        if p == o {
            return Ok(Value::TRUE);
        }
        vm.release(mark);
        vm.root(p.into());
        at = p;
        vm.tick()?;
    }
    Ok(Value::FALSE)
}

fn to_string(vm: &mut Vm, c: &Call) -> Res<Value> {
    if c.this.is_undefined() {
        return Ok(vm.new_str("[object Undefined]"));
    }
    if c.this.is_null() {
        return Ok(vm.new_str("[object Null]"));
    }
    let o = vm.to_object(c.this)?;
    let builtin = if vm.is_array(o.into())? {
        "[object Array]"
    } else {
        let ob = vm.heap.obj(o);
        match &ob.kind {
            _ if ob.has(flag::CALLABLE) => "[object Function]",
            Kind::Arguments | Kind::MappedArguments(_) => "[object Arguments]",
            Kind::Error(_) => "[object Error]",
            Kind::Boolean(_) => "[object Boolean]",
            Kind::Number(_) => "[object Number]",
            Kind::StringObject(_) => "[object String]",
            Kind::Date(_) => "[object Date]",
            Kind::RegExp(_) => "[object RegExp]",
            _ => "[object Object]",
        }
    };
    let tag = vm.get(o, sym::TO_STRING_TAG)?;
    let Some(tag) = tag.as_string() else {
        let text = vm.intern(builtin);
        return Ok(vm.atom_str(text));
    };
    let open = vm.heap.string(View::Latin1(b"[object "));
    let close = vm.heap.char(b']');
    let text = vm.concat(open, tag)?;
    Ok(vm.concat(text, close)?.into())
}

fn to_locale_string(vm: &mut Vm, c: &Call) -> Res<Value> {
    vm.invoke(c.this, Atom::TO_STRING, &[])
}

fn value_of(vm: &mut Vm, c: &Call) -> Res<Value> {
    Ok(vm.to_object(c.this)?.into())
}

fn get_proto(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = vm.to_object(c.this)?;
    Ok(vm.proto_of(o)?.map_or(Value::NULL, Value::object))
}

fn set_proto(vm: &mut Vm, c: &Call) -> Res<Value> {
    coercible(vm, c.this)?;
    let proto = c.arg(vm, 0);
    if proto.is_object() || proto.is_null() {
        if let Some(o) = c.this.as_object() {
            change_proto(vm, o, proto.as_object())?;
        }
    }
    Ok(Value::UNDEFINED)
}

fn define_half(vm: &mut Vm, c: &Call, getter: bool) -> Res<Value> {
    let o = vm.to_object(c.this)?;
    let f = c.arg(vm, 1);
    let f = Some(vm.callable(f)?);
    let (get, set) = if getter { (f, None) } else { (None, f) };
    let d = Desc {
        get,
        set,
        enumerable: Some(true),
        configurable: Some(true),
        ..Desc::default()
    };
    let key = c.arg(vm, 0);
    let key = vm.to_key(key)?;
    vm.define_or_throw(o, key, &d)?;
    Ok(Value::UNDEFINED)
}
fn define_getter(vm: &mut Vm, c: &Call) -> Res<Value> {
    define_half(vm, c, true)
}
fn define_setter(vm: &mut Vm, c: &Call) -> Res<Value> {
    define_half(vm, c, false)
}

fn lookup_half(vm: &mut Vm, c: &Call, getter: bool) -> Res<Value> {
    let mut at = vm.to_object(c.this)?;
    let key = c.arg(vm, 0);
    let key = vm.to_key(key)?;
    let mark = vm.mark();
    loop {
        if let Some(p) = vm.get_own(at, key)? {
            return Ok(match (p.is_accessor(), getter) {
                (true, true) => p.get,
                (true, false) => p.set,
                _ => Value::UNDEFINED,
            });
        }
        match vm.proto_of(at)? {
            Some(p) => at = p,
            None => return Ok(Value::UNDEFINED),
        }
        vm.release(mark);
        vm.root(at.into());
        vm.tick()?;
    }
}
fn lookup_getter(vm: &mut Vm, c: &Call) -> Res<Value> {
    lookup_half(vm, c, true)
}
fn lookup_setter(vm: &mut Vm, c: &Call) -> Res<Value> {
    lookup_half(vm, c, false)
}
