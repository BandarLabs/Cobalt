//! What every object can do: the language's internal methods, over shapes,
//! elements and the few kinds of object that have rules of their own.
//!
//! Named keys live in the shape. Index keys below 2^31 live in `elems`, or in
//! `sparse` once an object has a wide gap or an element with attributes of its
//! own. An array's `length` is in neither: it is part of the kind.
//!
//! Every operation first tries the answer for ordinary objects, which needs no
//! descriptor and no allocation, and only then the wording of the
//! specification. A proxy anywhere hands the whole operation to
//! [`crate::proxy`].

use crate::ast::FuncKind;
use crate::atom::{array_index, Atom, View};
use crate::data::{Elem, ForInData, Kind, NamespaceData, Sparse};
use crate::heap::{flag, Object};
use crate::number;
use crate::shape::{attr, ShapeId};
use crate::value::{Env, Obj, Res, Str, Throw, Value, V};
use crate::vm::{Desc, HostClass, Prop, Vm, DEPTH};

/// Where an own property was found, so that it can be written without
/// looking again.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Place {
    /// A slot named by the shape.
    Slot(u32),
    /// The dense elements.
    Elem(u32),
    /// The sparse elements.
    Sparse(u32),
    /// An array's `length`.
    Length,
    /// Part of the object's nature: a string's characters and length, a
    /// typed array's elements, a module's export.
    Fixed,
}

/// An own property as it is stored: an accessor's value is its pair.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Found {
    pub value: Value,
    pub attrs: u8,
    pub place: Place,
}

pub(crate) enum Own {
    Here(Found),
    Absent,
    /// Absent, and the prototype is not asked either: a typed array's word on
    /// a numeric key is final.
    Never,
    Proxy,
}

/// How far past the end an index may lie and still be stored densely.
const GAP: usize = 4096;
/// Plain objects keyed by numbers are often maps from ids, one entry each.
const PLAIN_GAP: usize = 64;
/// An array made with this length or less gets all its places at once.
const PRESIZED: u32 = 1 << 17;
/// Longest list of keys worth building.
const MAX_KEYS: usize = 1 << 28;

/// Attributes all dense elements of an object with these flags have.
#[inline(always)]
fn dense_attrs(flags: u16) -> u8 {
    if flags & (flag::SEALED_ELEMS | flag::FROZEN_ELEMS) == 0 {
        attr::ALL
    } else if flags & flag::FROZEN_ELEMS != 0 {
        attr::E
    } else {
        attr::E | attr::W
    }
}

#[inline(always)]
fn is_lazy_key(key: Atom) -> bool {
    key == Atom::LENGTH || key == Atom::NAME || key == Atom::PROTOTYPE
}

/// The attributes a new property gets from a descriptor.
fn fresh_attrs(d: &Desc) -> u8 {
    let mut a = 0;
    if d.enumerable == Some(true) {
        a |= attr::E;
    }
    if d.configurable == Some(true) {
        a |= attr::C;
    }
    if d.is_accessor() {
        a |= attr::ACCESSOR;
    } else if d.writable == Some(true) {
        a |= attr::W;
    }
    a
}

impl Vm {
    // ---- Finding ----

    /// The own property under a key, without running any script. Fails only
    /// for a module's export that has no value yet.
    #[inline]
    pub(crate) fn own(&mut self, o: Obj, key: Atom) -> Res<Own> {
        let ob = self.heap.obj(o);
        if ob.flags & flag::EXOTIC != 0 {
            return self.own_exotic(o, key);
        }
        Ok(self.own_plain(o, key))
    }

    #[inline]
    fn own_plain(&mut self, o: Obj, key: Atom) -> Own {
        if let Some(i) = key.index() {
            let own = self.own_elem(o, i);
            if matches!(own, Own::Absent) && self.has_places(o) {
                return self.own_place(o, i);
            }
            return own;
        }
        if is_lazy_key(key) {
            let ob = self.heap.obj(o);
            if key == Atom::LENGTH {
                if let Kind::Array(n) = ob.kind {
                    let attrs = if ob.has(flag::FIXED_LENGTH) {
                        0
                    } else {
                        attr::W
                    };
                    return Own::Here(Found {
                        value: Value::from_u32(n),
                        attrs,
                        place: Place::Length,
                    });
                }
            }
            if ob.has(flag::LAZY) {
                self.write_lazy(o);
            }
        }
        let shape = self.heap.obj(o).shape;
        match self.heap.shapes.find_quick(shape, key) {
            Some((slot, attrs)) => Own::Here(Found {
                value: self.heap.obj(o).slot(slot),
                attrs,
                place: Place::Slot(slot),
            }),
            None => Own::Absent,
        }
    }

    /// Whether an object is a global one whose numbers are the host's.
    #[inline]
    pub(crate) fn has_places(&self, o: Obj) -> bool {
        let ob = self.heap.obj(o);
        ob.flags & (flag::OPEN_ENDED | flag::CALLABLE) == flag::OPEN_ENDED
            && self.global_of(ob.realm) == o
    }
    #[inline(never)]
    fn own_place(&mut self, o: Obj, i: u32) -> Own {
        let Some(places) = self.places else {
            return Own::Absent;
        };
        self.asks_host();
        match (places.at)(self, o, i) {
            Some(value) => Own::Here(Found {
                value,
                attrs: attr::E | attr::C,
                place: Place::Fixed,
            }),
            None => Own::Absent,
        }
    }

    #[inline]
    fn own_elem(&self, o: Obj, i: u32) -> Own {
        let ob = self.heap.obj(o);
        if let Some(&value) = ob.elems().get(i as usize) {
            if value.is_empty() {
                return Own::Absent;
            }
            return Own::Here(Found {
                value,
                attrs: dense_attrs(ob.flags),
                place: Place::Elem(i),
            });
        }
        if let Some(sparse) = &ob.sparse {
            if let Some(e) = sparse.get(&i) {
                return Own::Here(Found {
                    value: e.value,
                    attrs: e.attrs,
                    place: Place::Sparse(i),
                });
            }
        }
        Own::Absent
    }

    fn own_exotic(&mut self, o: Obj, key: Atom) -> Res<Own> {
        if self.is_unfilled(o) {
            if key.index().is_none() {
                self.write_lazy(o);
            }
            return Ok(self.own_plain(o, key));
        }
        match &self.heap.head(o).kind {
            Kind::Proxy(_) => return Ok(Own::Proxy),
            Kind::StringObject(s) => {
                let s = *s;
                let len = self.heap.str_len(s);
                if key == Atom::LENGTH {
                    return Ok(Own::Here(Found {
                        value: Value::from_usize(len),
                        attrs: 0,
                        place: Place::Fixed,
                    }));
                }
                if let Some(i) = key.index() {
                    let i = i as usize;
                    if i < len {
                        let c = self.heap.raw_substring(s, i, i + 1);
                        return Ok(Own::Here(Found {
                            value: c.into(),
                            attrs: attr::E,
                            place: Place::Fixed,
                        }));
                    }
                }
            }
            Kind::Typed(_) => {
                if let Some(i) = self.typed_key(key) {
                    let value = match self.valid_place(o, i) {
                        Some(at) => self.typed_get(o, at),
                        None => None,
                    };
                    return Ok(match value {
                        Some(value) => Own::Here(Found {
                            value,
                            attrs: if self.typed_immutable(o) {
                                attr::E
                            } else {
                                attr::ALL
                            },
                            place: Place::Fixed,
                        }),
                        None => Own::Never,
                    });
                }
            }
            Kind::MappedArguments(m) => {
                if let Some(i) = key.index() {
                    let link = m
                        .slots
                        .get(i as usize)
                        .copied()
                        .flatten()
                        .map(|slot| (m.env, slot));
                    let mut own = self.own_elem(o, i);
                    if let (Own::Here(f), Some((env, slot))) = (&mut own, link) {
                        f.value = self.heap.env(env).get(slot);
                    }
                    return Ok(own);
                }
            }
            Kind::Namespace(ns) => {
                if key.is_symbol() {
                    return Ok(self.own_plain(o, key));
                }
                if ns.deferred && !self.run_deferred(o, key)? {
                    return Ok(Own::Absent);
                }
                let is_late = |ns: &NamespaceData| ns.late.contains(&key);
                if matches!(&self.heap.head(o).kind, Kind::Namespace(ns) if is_late(ns)) {
                    self.run_late(o, key)?;
                }
                let Kind::Namespace(ns) = &self.heap.head(o).kind else {
                    return Ok(Own::Absent);
                };
                let Some(&(_, env, slot)) = ns.exports.iter().find(|e| e.0 == key) else {
                    return Ok(Own::Absent);
                };
                let value = self.export_value(key, env, slot)?;
                return Ok(Own::Here(Found {
                    value,
                    attrs: attr::W | attr::E,
                    place: Place::Fixed,
                }));
            }
            &Kind::Page { class, id } => {
                if let Some(host) = self.host_class(class) {
                    if let (Some(item), Some(i)) = (host.item, key.index()) {
                        if let Some(value) = item(self, id, i) {
                            return Ok(Own::Here(Found {
                                value,
                                attrs: attr::E | attr::C,
                                place: Place::Fixed,
                            }));
                        }
                        return Ok(self.own_plain(o, key));
                    }
                    let get = host.get;
                    self.asks_host();
                    if let Some(p) = get(self, o, id, key)? {
                        let value = if p.is_accessor() {
                            self.heap.pair(p.get, p.set)
                        } else {
                            p.value
                        };
                        return Ok(Own::Here(Found {
                            value,
                            attrs: p.attrs,
                            place: Place::Fixed,
                        }));
                    }
                }
            }
            _ => {}
        }
        Ok(self.own_plain(o, key))
    }

    /// Whether an object or its prototypes already have a name, so that a
    /// host's name for something of its own stays behind it.
    pub fn hidden_by_plain(&mut self, o: Obj, key: Atom) -> Res<bool> {
        if !matches!(self.own_plain(o, key), Own::Absent) {
            return Ok(true);
        }
        let proto = self.proto_quick(o);
        if proto.is_none() {
            return Ok(false);
        }
        self.has(proto, key)
    }

    /// The number an array would take a key for. Large ones are kept as text.
    pub fn array_index(&self, key: Atom) -> Option<u32> {
        if let Some(i) = key.index() {
            return Some(i);
        }
        if key.is_symbol() || key.is_none() {
            return None;
        }
        array_index(self.heap.atoms.string(key).view())
    }
    fn is_array_index(&self, key: Atom) -> bool {
        self.array_index(key).is_some()
    }

    /// The value behind a module's export.
    fn export_value(&mut self, name: Atom, env: Env, slot: u32) -> Res<Value> {
        if env == Env::NONE {
            return self.module_as(slot);
        }
        let v = self.heap.env(env).get(slot);
        if v.is_empty() {
            let name = self.heap.atoms.text(name);
            return Err(
                self.reference_error(&format!("Cannot access '{name}' before initialization"))
            );
        }
        Ok(v)
    }

    /// The number a key spells in its canonical form, which a typed array
    /// answers for itself: "7", "-0", "1.5", "Infinity", "NaN".
    pub(crate) fn typed_key(&self, key: Atom) -> Option<f64> {
        if let Some(i) = key.index() {
            return Some(f64::from(i));
        }
        if key.is_symbol() || key.is_none() {
            return None;
        }
        let text = self.heap.atoms.string(key).view();
        let View::Latin1(bytes) = text else {
            return None;
        };
        let numeric = match bytes {
            b"-0" => return Some(-0.0),
            b"NaN" => return Some(f64::NAN),
            b"Infinity" => return Some(f64::INFINITY),
            b"-Infinity" => return Some(f64::NEG_INFINITY),
            [b'0'..=b'9', ..] | [b'-', b'0'..=b'9', ..] => bytes.len() <= 32,
            _ => false,
        };
        if !numeric {
            return None;
        }
        let x = number::string_to_number(text);
        (number::to_string(x).as_bytes() == bytes).then_some(x)
    }
    /// `IsValidIntegerIndex`
    pub(crate) fn valid_place(&self, o: Obj, i: f64) -> Option<usize> {
        let len = self.typed_len(o)?;
        (i >= 0.0 && i < len as f64 && i.fract() == 0.0 && !(i == 0.0 && i.is_sign_negative()))
            .then_some(i as usize)
    }

    /// The array index from 2^31 up that a key spells. Such keys are ordinary
    /// names to the shapes, but still indices to `length` and to the order of
    /// keys.
    fn high_index(&self, key: Atom) -> Option<u32> {
        if key.is_index() || key.is_symbol() || key.is_none() {
            return None;
        }
        let s = self.heap.atoms.string(key).view();
        if s.len() != 10 {
            return None;
        }
        array_index(s)
    }

    #[inline]
    fn is_private(&self, key: Atom) -> bool {
        key.is_symbol() && self.heap.atoms.symbol(key).private
    }

    /// A key for an error message.
    pub(crate) fn key_text(&self, key: Atom) -> String {
        let t = self.heap.atoms.text(key);
        if key.is_symbol() && !self.is_private(key) {
            format!("Symbol({t})")
        } else {
            t
        }
    }

    fn prop_of(&self, f: &Found) -> Prop {
        if f.attrs & attr::ACCESSOR == 0 {
            return Prop::data(f.value, f.attrs);
        }
        let (get, set) = self.pair_of(f.value);
        Prop {
            value: Value::UNDEFINED,
            get,
            set,
            attrs: f.attrs,
        }
    }
    pub(crate) fn pair_of(&self, pair: Value) -> (Value, Value) {
        match pair.as_env() {
            Some(e) => {
                let e = self.heap.env(e);
                (e.get(0), e.get(1))
            }
            None => (Value::UNDEFINED, Value::UNDEFINED),
        }
    }

    // ---- Nesting ----

    /// Runs an operation that may lead to itself through a chain of proxies,
    /// which would otherwise be as deep as the script likes.
    pub(crate) fn nested<T>(&mut self, run: impl FnOnce(&mut Vm) -> Res<T>) -> Res<T> {
        if self.depth >= DEPTH {
            return Err(self.range_error("Maximum call stack size exceeded"));
        }
        self.depth += 1;
        let r = run(self);
        self.depth -= 1;
        r
    }

    // ---- Reading ----

    /// The value under `key`, looking through the prototypes. The answer is
    /// not protected from the collector; [`Vm::get_with`] does that.
    pub(crate) fn lookup(&mut self, o: Obj, key: Atom, receiver: Value) -> Res<Value> {
        let mut at = o;
        if let Some(i) = key.index() {
            loop {
                let ob = self.heap.obj(at);
                let shape = ob.shape;
                if ob.flags & flag::EXOTIC != 0 {
                    match self.own_exotic(at, key)? {
                        Own::Here(f) => return self.read(f.value, f.attrs, receiver),
                        Own::Never => return Ok(Value::UNDEFINED),
                        Own::Proxy => return self.proxy_get(at, key, receiver),
                        Own::Absent => {}
                    }
                } else if let Some(&v) = ob.elems().get(i as usize) {
                    if !v.is_empty() {
                        return Ok(v);
                    }
                } else if let Some(sparse) = &ob.sparse {
                    if let Some(&e) = sparse.get(&i) {
                        return self.read(e.value, e.attrs, receiver);
                    }
                } else if self.has_places(at) {
                    if let Own::Here(f) = self.own_place(at, i) {
                        return Ok(f.value);
                    }
                }
                at = self.heap.shapes.proto(shape);
                if at.is_none() {
                    return Ok(Value::UNDEFINED);
                }
            }
        }
        let odd = if is_lazy_key(key) {
            flag::EXOTIC | flag::LAZY
        } else {
            flag::EXOTIC
        };
        loop {
            let ob = self.heap.obj(at);
            let shape = ob.shape;
            if ob.flags & odd != 0 {
                match self.own(at, key)? {
                    Own::Here(f) => return self.read(f.value, f.attrs, receiver),
                    Own::Never => return Ok(Value::UNDEFINED),
                    Own::Proxy => return self.proxy_get(at, key, receiver),
                    Own::Absent => {}
                }
            } else {
                if key == Atom::LENGTH {
                    if let Kind::Array(n) = ob.kind {
                        return Ok(Value::from_u32(n));
                    }
                }
                if let Some((slot, attrs)) = self.heap.shapes.find_quick(shape, key) {
                    let v = self.heap.obj(at).slot(slot);
                    if attrs & attr::ACCESSOR == 0 {
                        return Ok(v);
                    }
                    if key == Atom::CALLER || key == Atom::ARGUMENTS {
                        if let Some(v) = self.of_running(v, key, receiver) {
                            return Ok(v);
                        }
                    }
                    return self.read(v, attrs, receiver);
                }
            }
            at = self.heap.shapes.proto(shape);
            if at.is_none() {
                return Ok(Value::UNDEFINED);
            }
        }
    }

    /// What reading a stored property gives: the value, or what its getter
    /// says.
    #[inline]
    fn read(&mut self, value: Value, attrs: u8, receiver: Value) -> Res<Value> {
        if attrs & attr::ACCESSOR == 0 {
            return Ok(value);
        }
        let (get, _) = self.pair_of(value);
        if get.is_undefined() {
            return match self.unread {
                Some(ask) => ask(self, receiver),
                None => Ok(Value::UNDEFINED),
            };
        }
        self.call(get, receiver, &[])
    }

    #[inline]
    pub fn get(&mut self, o: Obj, key: Atom) -> Res<Value> {
        let v = self.lookup(o, key, o.into())?;
        Ok(self.root(v))
    }
    #[inline]
    pub fn get_with(&mut self, o: Obj, key: Atom, receiver: Value) -> Res<Value> {
        let v = self.lookup(o, key, receiver)?;
        Ok(self.root(v))
    }
    /// `v[key]` for any value: a primitive uses its prototype and stays the
    /// receiver.
    pub fn get_v(&mut self, v: Value, key: Atom) -> Res<Value> {
        if let Some(o) = v.as_object() {
            return self.get(o, key);
        }
        let proto = match v.unpack() {
            V::String(s) => {
                let len = self.heap.str_len(s);
                if key == Atom::LENGTH {
                    return Ok(Value::from_usize(len));
                }
                if let Some(i) = key.index() {
                    let i = i as usize;
                    if i < len {
                        let c = self.heap.raw_substring(s, i, i + 1);
                        return Ok(self.root(c.into()));
                    }
                }
                self.intr.string_proto
            }
            V::Undefined | V::Null | V::Internal => {
                let what = if v.is_null() { "null" } else { "undefined" };
                let key = self.key_text(key);
                return Err(self.type_error(&format!(
                    "Cannot read properties of {what} (reading '{key}')"
                )));
            }
            _ => self.primitive_proto(v),
        };
        self.get_with(proto, key, v)
    }
    pub(crate) fn primitive_proto(&self, v: Value) -> Obj {
        match v.unpack() {
            V::Int(_) | V::Double(_) => self.intr.number_proto,
            V::Bool(_) => self.intr.boolean_proto,
            V::Symbol(_) => self.intr.symbol_proto,
            V::BigInt(_) => self.intr.bigint_proto,
            V::Object(o) => o,
            _ => self.intr.string_proto,
        }
    }
    /// `o[i]` for a whole number from 0.
    #[inline]
    pub fn get_index(&mut self, o: Obj, i: f64) -> Res<Value> {
        let ob = self.heap.obj(o);
        if ob.flags & flag::EXOTIC == 0 {
            if let Some(&v) = ob.elems().get(i as usize) {
                if !v.is_empty() {
                    return Ok(self.root(v));
                }
            }
        }
        let key = self.index_key(i);
        self.get(o, key)
    }

    /// `HasProperty` and `Get` in one walk; `None` when it is not there. A
    /// proxy sees both questions.
    pub(crate) fn probe(&mut self, o: Obj, key: Atom) -> Res<Option<Value>> {
        let mut at = o;
        loop {
            match self.own(at, key)? {
                Own::Here(f) => {
                    let v = self.read(f.value, f.attrs, o.into())?;
                    return Ok(Some(self.root(v)));
                }
                Own::Never => return Ok(None),
                Own::Proxy => {
                    if !self.has(o, key)? {
                        return Ok(None);
                    }
                    return self.get(o, key).map(Some);
                }
                Own::Absent => {}
            }
            at = self.proto_quick(at);
            if at.is_none() {
                return Ok(None);
            }
        }
    }

    /// The prototype of an object that is not a proxy.
    #[inline(always)]
    pub(crate) fn proto_quick(&self, o: Obj) -> Obj {
        self.heap.shapes.proto(self.heap.obj(o).shape)
    }

    // ---- Asking ----

    /// `key in o`
    pub fn has(&mut self, o: Obj, key: Atom) -> Res<bool> {
        let mut at = o;
        loop {
            if let Kind::Namespace(ns) = &self.heap.head(at).kind {
                // Here an export counts before it has a value.
                if !key.is_symbol() {
                    let found = ns.exports.iter().any(|e| e.0 == key);
                    let look = !ns.deferred || self.run_deferred(at, key)?;
                    return Ok(look && found);
                }
            }
            match self.own(at, key)? {
                Own::Here(_) => return Ok(true),
                Own::Never => return Ok(false),
                Own::Proxy => return self.proxy_has(at, key),
                Own::Absent => {}
            }
            at = self.proto_quick(at);
            if at.is_none() {
                return Ok(false);
            }
        }
    }
    pub fn has_own(&mut self, o: Obj, key: Atom) -> Res<bool> {
        match self.own(o, key)? {
            Own::Here(_) => Ok(true),
            Own::Proxy => Ok(self.proxy_get_own(o, key)?.is_some()),
            _ => Ok(false),
        }
    }
    pub fn get_own(&mut self, o: Obj, key: Atom) -> Res<Option<Prop>> {
        match self.own(o, key)? {
            Own::Here(f) => {
                self.root(f.value);
                Ok(Some(self.prop_of(&f)))
            }
            Own::Proxy => self.proxy_get_own(o, key),
            _ => Ok(None),
        }
    }

    // ---- Writing ----

    /// `o[key] = v`, a TypeError when refused.
    #[inline]
    pub fn set(&mut self, o: Obj, key: Atom, v: Value) -> Res<()> {
        if self.set_with(o, key, v, o.into())? {
            Ok(())
        } else {
            Err(self.refused(o, key))
        }
    }

    /// What `v` has under the name `k`, a string that was a name before, when
    /// it is a plain property of the object or of one it inherits from. The
    /// empty value when it takes more than looking, which [`Vm::lookup`] does.
    #[inline(never)]
    pub(crate) fn by_name(&mut self, v: Value, k: Value) -> Value {
        let Some(s) = k.as_string() else {
            return Value::EMPTY;
        };
        let Some(key) = self.heap.quick_name(s) else {
            return Value::EMPTY;
        };
        if key.is_none() {
            return if v.as_object().is_some_and(|o| self.ordinary_keys(o, false)) {
                Value::UNDEFINED
            } else {
                Value::EMPTY
            };
        }
        if key.index().is_some() {
            return Value::EMPTY;
        }
        let mut at = match (v.as_object(), v.as_string()) {
            (Some(o), _) => o,
            (_, Some(s)) if key == Atom::LENGTH => {
                return Value::from_usize(self.heap.str_len(s));
            }
            (_, Some(_)) => self.intr.string_proto,
            _ => return Value::EMPTY,
        };
        let lazy = if is_lazy_key(key) { flag::LAZY } else { 0 };
        for _ in 0..8 {
            let ob = self.heap.obj(at);
            let shape = ob.shape;
            match ob.kind {
                // It is odd for its characters and its length, no more.
                Kind::StringObject(_) if lazy == 0 => {}
                Kind::Array(n) if key == Atom::LENGTH => return Value::from_u32(n),
                _ if ob.flags & (flag::EXOTIC | lazy) != 0 => return Value::EMPTY,
                _ => {}
            }
            if let Some((slot, attrs)) = self.heap.shapes.find_quick(shape, key) {
                if attrs & attr::ACCESSOR != 0 {
                    return Value::EMPTY;
                }
                return self.heap.obj(at).slot(slot);
            }
            at = self.heap.shapes.proto(shape);
            if at.is_none() {
                return Value::UNDEFINED;
            }
        }
        Value::EMPTY
    }
    /// What an object has at a place that its list of elements does not hold:
    /// what it keeps apart, as tables with large numbers for names do, what
    /// it inherits, or nothing. The empty value when it takes more than
    /// looking.
    #[inline(never)]
    pub(crate) fn by_number(&self, v: Value, k: Value) -> Value {
        let (Some(mut at), Some(i)) = (v.as_object(), k.as_index()) else {
            return Value::EMPTY;
        };
        if k.as_int().is_none() {
            return Value::EMPTY;
        }
        for _ in 0..8 {
            if self.heap.obj(at).flags & flag::EXOTIC != 0 {
                return Value::EMPTY;
            }
            match self.own_elem(at, i) {
                Own::Here(f) if f.attrs & attr::ACCESSOR != 0 => return Value::EMPTY,
                Own::Here(f) => return f.value,
                _ => {}
            }
            at = self.heap.shapes.proto(self.heap.obj(at).shape);
            if at.is_none() {
                return Value::UNDEFINED;
            }
        }
        Value::EMPTY
    }
    /// Whether an object or one it inherits from has a property of this name.
    /// Nothing when it takes more than looking.
    pub(crate) fn has_quick(&mut self, o: Obj, key: Atom) -> Option<bool> {
        if key.index().is_some() {
            return None;
        }
        let odd = if is_lazy_key(key) {
            flag::EXOTIC | flag::LAZY
        } else {
            flag::EXOTIC
        };
        let mut at = o;
        for _ in 0..8 {
            let ob = self.heap.obj(at);
            let shape = ob.shape;
            if ob.flags & odd != 0 {
                return None;
            }
            // Which is in no shape.
            if key == Atom::LENGTH && matches!(ob.kind, Kind::Array(_)) {
                return Some(true);
            }
            if self.heap.shapes.find_quick(shape, key).is_some() {
                return Some(true);
            }
            at = self.heap.shapes.proto(shape);
            if at.is_none() {
                return Some(false);
            }
        }
        None
    }
    /// Gives an object a property under a name that neither it nor what it
    /// inherits from has, as when a table is filled. False when that is not all
    /// there is to do.
    #[inline(never)]
    pub(crate) fn add_by_name(&mut self, o: Value, k: Value, v: Value) -> bool {
        let key = k.as_string().and_then(|s| self.heap.known_atom(s));
        let (Some(o), Some(key)) = (o.as_object(), key) else {
            return false;
        };
        let odd = flag::EXOTIC | flag::LAZY | flag::PROTOTYPE | flag::NOT_EXTENSIBLE;
        self.heap.obj(o).flags & odd == 0
            && self.has_quick(o, key) == Some(false)
            && self.add(o, key, v, attr::ALL)
    }
    /// Writes a property that the object itself has under such a name. False
    /// when that is not all there is to do.
    #[inline(never)]
    pub(crate) fn overwrite_by_name(&mut self, o: Value, k: Value, v: Value) -> bool {
        let key = k.as_string().and_then(|s| self.heap.known_atom(s));
        let (Some(o), Some(key)) = (o.as_object(), key) else {
            return false;
        };
        let ob = self.heap.obj(o);
        let odd = flag::EXOTIC | flag::LAZY | flag::PROTOTYPE;
        if ob.flags & odd != 0 {
            return false;
        }
        match self.heap.shapes.find_quick(ob.shape, key) {
            Some((slot, attrs)) if attrs & (attr::W | attr::ACCESSOR) == attr::W => {
                self.heap.set_slot(o, slot, v);
                true
            }
            _ => false,
        }
    }
    /// `[[Set]]`: false when the object refuses.
    pub fn set_with(&mut self, o: Obj, key: Atom, v: Value, receiver: Value) -> Res<bool> {
        let mut at = o;
        loop {
            if matches!(self.heap.obj(at).kind, Kind::Namespace(_)) {
                return Ok(false);
            }
            let mut own = self.own(at, key)?;
            if self.heap.obj(at).flags & flag::EXOTIC != 0 {
                if let Some(done) = self.set_exotic(at, key, v, receiver)? {
                    return Ok(done);
                }
                // A host's names do not stand in the way of objects that
                // inherit from it, as its numbers do, nor in that of the
                // host itself when its own `set` leaves the matter open.
                let named = matches!(self.heap.obj(at).kind, Kind::Page { .. })
                    && matches!(&own, Own::Here(f) if f.place == Place::Fixed)
                    && !self.is_array_index(key);
                if named {
                    own = self.own_plain(at, key);
                }
            }
            if let Own::Here(f) = own {
                if f.attrs & attr::ACCESSOR != 0 {
                    let (_, set) = self.pair_of(f.value);
                    if set.is_undefined() {
                        return Ok(false);
                    }
                    self.call(set, receiver, &[v])?;
                    return Ok(true);
                }
                if f.attrs & attr::W == 0 {
                    return Ok(false);
                }
                if receiver == Value::object(at) {
                    return self.overwrite(at, f.place, v);
                }
                break;
            }
            at = self.proto_quick(at);
            if at.is_none() {
                break;
            }
        }
        if receiver == Value::object(o) {
            // No script has run since the object itself was found without it.
            return Ok(self.add(o, key, v, attr::ALL));
        }
        let Some(r) = receiver.as_object() else {
            return Ok(false);
        };
        match self.get_own(r, key)? {
            Some(p) if p.is_accessor() || !p.writable() => Ok(false),
            Some(_) => self.define_own(
                r,
                key,
                &Desc {
                    value: Some(v),
                    ..Desc::default()
                },
            ),
            None => self.create_data(r, key, v),
        }
    }

    /// The kinds with a `[[Set]]` of their own; `None` to go on as usual.
    fn set_exotic(&mut self, at: Obj, key: Atom, v: Value, receiver: Value) -> Res<Option<bool>> {
        match &self.heap.head(at).kind {
            Kind::Proxy(_) => self.proxy_set(at, key, v, receiver).map(Some),
            Kind::Namespace(_) => Ok(Some(false)),
            Kind::Typed(_) => {
                let Some(i) = self.typed_key(key) else {
                    return Ok(None);
                };
                if self.typed_immutable(at) {
                    return Ok(Some(false));
                }
                if receiver == Value::object(at) {
                    self.typed_write(at, i, v)?;
                    return Ok(Some(true));
                }
                Ok(if self.valid_place(at, i).is_none() {
                    Some(true)
                } else {
                    None
                })
            }
            &Kind::Page { class, id } if receiver == Value::object(at) => {
                match self.host_class(class) {
                    Some(&HostClass { set: Some(set), .. }) => {
                        self.asks_host();
                        set(self, at, id, key, v)
                    }
                    _ => Ok(None),
                }
            }
            _ => Ok(None),
        }
    }
    /// `TypedArraySetElement`: the conversion happens even when there is no
    /// such place.
    fn typed_write(&mut self, o: Obj, i: f64, v: Value) -> Res<()> {
        let whole = i >= 0.0 && i.fract() == 0.0 && !(i == 0.0 && i.is_sign_negative());
        self.typed_set(o, if whole { i } else { -1.0 }, v)
    }

    /// Gives a writable data property that was just found another value.
    fn overwrite(&mut self, o: Obj, place: Place, v: Value) -> Res<bool> {
        let i = match place {
            Place::Slot(slot) => {
                self.heap.set_slot(o, slot, v);
                return Ok(true);
            }
            Place::Elem(i) => {
                if let Some(e) = self.heap.elem_mut(o, i as usize) {
                    *e = v;
                }
                i
            }
            Place::Sparse(i) => {
                let sparse = self.heap.obj_mut(o).sparse_mut();
                if let Some(e) = sparse.and_then(|s| s.get_mut(&i)) {
                    e.value = v;
                }
                i
            }
            Place::Length => {
                return self.define_length(
                    o,
                    &Desc {
                        value: Some(v),
                        ..Desc::default()
                    },
                )
            }
            Place::Fixed => return Ok(false),
        };
        if let Some((env, slot)) = self.link_of(o, i) {
            self.heap.env_mut(env).set(slot, v);
        }
        Ok(true)
    }

    /// The variable a sloppy function's argument shares.
    #[inline]
    fn link_of(&self, o: Obj, i: u32) -> Option<(Env, u32)> {
        match &self.heap.head(o).kind {
            Kind::MappedArguments(m) => m
                .slots
                .get(i as usize)
                .copied()
                .flatten()
                .map(|slot| (m.env, slot)),
            _ => None,
        }
    }
    fn unlink(&mut self, o: Obj, key: Atom) {
        if let Kind::MappedArguments(m) = &mut self.heap.obj_mut(o).kind {
            if let Some(link) = key.index().and_then(|i| m.slots.get_mut(i as usize)) {
                *link = None;
            }
        }
    }

    /// `base[key] = v` for any value.
    pub fn set_v(&mut self, base: Value, key: Atom, v: Value, strict: bool) -> Res<()> {
        if let Some(o) = base.as_object() {
            if !self.set_with(o, key, v, base)? && strict {
                return Err(self.refused(o, key));
            }
            return Ok(());
        }
        if base.is_nullish() || matches!(base.unpack(), V::Internal) {
            let what = if base.is_null() { "null" } else { "undefined" };
            let key = self.key_text(key);
            return Err(self.type_error(&format!(
                "Cannot set properties of {what} (setting '{key}')"
            )));
        }
        let mut read_only = false;
        if let Some(s) = base.as_string() {
            let len = self.heap.str_len(s);
            read_only = key == Atom::LENGTH || key.index().is_some_and(|i| (i as usize) < len);
        }
        if !read_only {
            let proto = self.primitive_proto(base);
            if self.set_with(proto, key, v, base)? {
                return Ok(());
            }
        }
        if strict {
            let name = self.key_text(key);
            let kind = self.type_of(base);
            let kind = self.heap.atoms.text(kind);
            let shown = if base.is_symbol() {
                "Symbol()".into()
            } else {
                self.show(base)
            };
            return Err(self.type_error(&if read_only {
                format!("Cannot assign to read only property '{name}' of {kind} {shown}")
            } else {
                format!("Cannot create property '{name}' on {kind} {shown}")
            }));
        }
        Ok(())
    }

    /// `o[i] = v` for a whole number from 0, a TypeError when refused.
    #[inline]
    pub fn set_index(&mut self, o: Obj, i: f64, v: Value) -> Res<()> {
        if self.heap.head(o).flags & (flag::EXOTIC | flag::FROZEN_ELEMS) == 0 {
            if let Some(e) = self.heap.elem_mut(o, i as usize) {
                if !e.is_empty() {
                    *e = v;
                    return Ok(());
                }
            }
        }
        let key = self.index_key(i);
        self.set(o, key, v)
    }

    /// Why an assignment did not happen.
    #[cold]
    pub(crate) fn refused(&mut self, o: Obj, key: Atom) -> Throw {
        let name = self.key_text(key);
        let mut at = o;
        loop {
            if matches!(self.heap.obj(at).kind, Kind::Namespace(_)) {
                return self.type_error(&format!("Cannot assign to '{name}' of a module"));
            }
            match self.own(at, key) {
                Ok(Own::Proxy) => {
                    return self.type_error(&format!(
                        "'set' on proxy: trap returned falsish for property '{name}'"
                    ));
                }
                Ok(Own::Here(f)) => {
                    return self.type_error(&if f.attrs & attr::ACCESSOR != 0 {
                        format!("Cannot set property {name} of an object which has only a getter")
                    } else {
                        format!("Cannot assign to read only property '{name}' of object")
                    });
                }
                _ => {}
            }
            at = self.proto_quick(at);
            if at.is_none() {
                return self.type_error(&format!(
                    "Cannot add property {name}, object is not extensible"
                ));
            }
        }
    }

    // ---- Adding ----

    /// Adds a property known to be absent, if the object takes new ones.
    fn add(&mut self, o: Obj, key: Atom, v: Value, attrs: u8) -> bool {
        let ob = self.heap.obj(o);
        if ob.flags & (flag::NOT_EXTENSIBLE | flag::OPEN_ENDED) != 0
            && (ob.has(flag::NOT_EXTENSIBLE) || self.has_places(o) && self.is_array_index(key))
        {
            return false;
        }
        if let Some(i) = key.index() {
            return self.add_elem(o, i, v, attrs);
        }
        if let Kind::Array(len) = ob.kind {
            if let Some(i) = self.high_index(key) {
                if i >= len {
                    let ob = self.heap.obj_mut(o);
                    if ob.has(flag::FIXED_LENGTH) {
                        return false;
                    }
                    ob.kind = Kind::Array(i + 1);
                }
            }
        }
        self.put_named(o, key, v, attrs);
        true
    }

    #[inline]
    fn put_named(&mut self, o: Obj, key: Atom, v: Value, attrs: u8) {
        if self.heap.obj(o).has(flag::LAZY) {
            self.write_lazy(o);
        }
        let ob = &mut self.heap.objects[o.0 as usize];
        let slot = self.heap.shapes.get(ob.shape).count;
        ob.shape = self.heap.shapes.add(ob.shape, key, attrs);
        if ob.has(flag::PROTOTYPE) {
            self.heap.shapes.epoch = self.heap.shapes.epoch.wrapping_add(1);
        }
        self.heap.add_slot(o, slot, v);
    }

    /// Adds an element known to be absent. False when an array's `length`
    /// would have to grow and cannot.
    fn add_elem(&mut self, o: Obj, i: u32, v: Value, attrs: u8) -> bool {
        self.heap.first_elem(o);
        let ob = self.heap.obj_mut(o);
        let at = i as usize;
        let mut gap = PLAIN_GAP;
        if let Kind::Array(len) = &mut ob.kind {
            gap = GAP;
            if i < *len {
                if *len <= PRESIZED {
                    gap = PRESIZED as usize;
                }
            } else {
                if ob.flags & flag::FIXED_LENGTH != 0 {
                    return false;
                }
                *len = i + 1;
            }
        }
        let ob = self.heap.obj(o);
        if ob.sparse.is_none() && attrs == dense_attrs(ob.flags) {
            let used = ob.elems().len();
            if at < used {
                if let Some(place) = self.heap.elem_mut(o, at) {
                    *place = v;
                }
                return true;
            }
            // The elements are counted before a long jump. Without that, each
            // step twice as far as the last would pass and ask for gigabytes.
            let real = if at > used + GAP {
                ob.elems().iter().filter(|v| !v.is_empty()).count()
            } else {
                used
            };
            if at < real.saturating_mul(4) + gap {
                if at > used {
                    self.heap.pad_elems(o, at);
                }
                self.heap.push_elem(o, v);
                return true;
            }
        }
        self.make_sparse(o);
        let ob = self.heap.obj_mut(o);
        if let Some(sparse) = ob.sparse_mut() {
            sparse.insert(i, Elem { value: v, attrs });
            // An array filled from the far end becomes dense in the end.
            // Looking only at powers of two keeps the search cheap.
            let count = sparse.len();
            if count >= 1024
                && count.is_power_of_two()
                && sparse
                    .last_key_value()
                    .is_some_and(|(&last, _)| (last as usize) < count * 4)
                && sparse.values().all(|e| e.attrs == attr::ALL)
            {
                let mut elems = Vec::new();
                for (&k, e) in sparse.iter() {
                    elems.resize(k as usize, Value::EMPTY);
                    elems.push(e.value);
                }
                ob.set_sparse(None);
                self.heap.give_elems(o, elems);
            }
        }
        self.heap.note(32);
        true
    }

    /// Moves the elements to where each has attributes of its own.
    fn make_sparse(&mut self, o: Obj) {
        let ob = self.heap.head(o);
        if ob.sparse.is_some() {
            return;
        }
        let attrs = dense_attrs(ob.flags);
        let elems = self.heap.take_elems(o);
        let count = elems.len();
        let sparse: Sparse = elems
            .into_iter()
            .enumerate()
            .filter(|(_, v)| !v.is_empty())
            .map(|(i, value)| (i as u32, Elem { value, attrs }))
            .collect();
        let ob = self.heap.obj_mut(o);
        ob.set_sparse(Some(Box::new(sparse)));
        ob.flags &= !(flag::SEALED_ELEMS | flag::FROZEN_ELEMS);
        self.heap.note(count * 24);
    }

    /// Adds a property known to be absent on an ordinary object. Nothing is
    /// checked and no script runs. With [`attr::ACCESSOR`], `v` comes from
    /// `heap.pair()`.
    pub fn put_new(&mut self, o: Obj, key: Atom, v: Value, attrs: u8) {
        if let Some(i) = key.index() {
            self.add_elem(o, i, v, attrs);
        } else {
            self.put_named(o, key, v, attrs);
        }
    }

    /// `CreateDataProperty`
    pub fn create_data(&mut self, o: Obj, key: Atom, v: Value) -> Res<bool> {
        if self.heap.obj(o).flags & flag::EXOTIC == 0 {
            match self.own_plain(o, key) {
                Own::Absent => return Ok(self.add(o, key, v, attr::ALL)),
                Own::Here(f) if f.attrs == attr::ALL => return self.overwrite(o, f.place, v),
                _ => {}
            }
        }
        self.define_own(o, key, &Desc::data(v, attr::ALL))
    }
    pub fn create_data_or_throw(&mut self, o: Obj, key: Atom, v: Value) -> Res<()> {
        if self.create_data(o, key, v)? {
            return Ok(());
        }
        Err(self.not_defined(o, key))
    }
    /// `CreateDataPropertyOrThrow` for a whole number from 0.
    #[inline]
    pub fn create_index(&mut self, o: Obj, i: f64, v: Value) -> Res<()> {
        let ob = self.heap.obj(o);
        if let Kind::Array(len) = ob.kind {
            if ob.flags & (flag::EXOTIC | flag::NOT_EXTENSIBLE | flag::FIXED_LENGTH) == 0
                && ob.sparse.is_none()
                && ob.elems().len() == len as usize
                && f64::from(len) == i
                && len < i32::MAX as u32
            {
                self.heap.obj_mut(o).kind = Kind::Array(len + 1);
                self.heap.push_elem(o, v);
                return Ok(());
            }
        }
        let key = self.index_key(i);
        self.create_data_or_throw(o, key, v)
    }

    // ---- Defining ----

    /// `[[DefineOwnProperty]]`
    pub fn define_own(&mut self, o: Obj, key: Atom, d: &Desc) -> Res<bool> {
        if self.has_places(o) && self.is_array_index(key) {
            return Ok(false);
        }
        match &self.heap.head(o).kind {
            Kind::Array(_) if key == Atom::LENGTH => return self.define_length(o, d),
            Kind::Proxy(_) => return self.proxy_define(o, key, d),
            &Kind::Page { class, id } => {
                if let Some(HostClass { set: Some(set), .. }) = self.host_class(class) {
                    if !d.is_accessor() {
                        let v = d.value.unwrap_or(Value::UNDEFINED);
                        if let Some(done) = set(self, o, id, key, v)? {
                            return Ok(done);
                        }
                    } else if self.is_array_index(key)
                        || matches!(self.own(o, key)?, Own::Here(f) if f.place == Place::Fixed)
                    {
                        return Ok(false);
                    }
                }
            }
            Kind::Typed(_) => {
                if let Some(i) = self.typed_key(key) {
                    if self.typed_immutable(o) {
                        return Ok(match self.own(o, key)? {
                            Own::Here(f) => {
                                d.configurable != Some(true)
                                    && d.enumerable != Some(false)
                                    && !d.is_accessor()
                                    && d.writable != Some(true)
                                    && d.value.is_none_or(|v| self.same_value(v, f.value))
                            }
                            _ => false,
                        });
                    }
                    if self.valid_place(o, i).is_none()
                        || d.configurable == Some(false)
                        || d.enumerable == Some(false)
                        || d.is_accessor()
                        || d.writable == Some(false)
                    {
                        return Ok(false);
                    }
                    if let Some(v) = d.value {
                        self.typed_write(o, i, v)?;
                    }
                    return Ok(true);
                }
            }
            Kind::Namespace(_) if !key.is_symbol() => {
                let Own::Here(f) = self.own(o, key)? else {
                    return Ok(false);
                };
                if d.configurable == Some(true)
                    || d.enumerable == Some(false)
                    || d.is_accessor()
                    || d.writable == Some(false)
                {
                    return Ok(false);
                }
                return Ok(match d.value {
                    Some(v) => self.same_value(v, f.value),
                    None => true,
                });
            }
            _ => {}
        }
        let Own::Here(f) = self.own(o, key)? else {
            if self.is_closed(o) {
                return Ok(false);
            }
            let attrs = fresh_attrs(d);
            let v = if d.is_accessor() {
                self.heap
                    .pair(d.get.unwrap_or_default(), d.set.unwrap_or_default())
            } else {
                d.value.unwrap_or_default()
            };
            return Ok(self.add(o, key, v, attrs));
        };
        let old = self.prop_of(&f);
        if !self.compatible(true, d, Some(&old)) {
            return Ok(false);
        }
        let mut attrs = old.attrs;
        let mut put = |bit: u8, on: Option<bool>| match on {
            Some(true) => attrs |= bit,
            Some(false) => attrs &= !bit,
            None => {}
        };
        put(attr::E, d.enumerable);
        put(attr::C, d.configurable);
        let v = if d.is_accessor() {
            attrs = attrs & !attr::W | attr::ACCESSOR;
            self.heap
                .pair(d.get.unwrap_or(old.get), d.set.unwrap_or(old.set))
        } else if d.is_data() && old.is_accessor() {
            attrs &= !(attr::ACCESSOR | attr::W);
            if d.writable == Some(true) {
                attrs |= attr::W;
            }
            d.value.unwrap_or_default()
        } else {
            put(attr::W, d.writable);
            d.value.unwrap_or(f.value)
        };
        self.rewrite(o, &f, v, attrs);
        if let Some(i) = key.index() {
            if let Some((env, slot)) = self.link_of(o, i) {
                if let Some(v) = d.value {
                    self.heap.env_mut(env).set(slot, v);
                }
                if d.is_accessor() || d.writable == Some(false) {
                    self.unlink(o, key);
                }
            }
        }
        Ok(true)
    }

    /// Stores a found property's new value and attributes.
    fn rewrite(&mut self, o: Obj, f: &Found, v: Value, attrs: u8) {
        match f.place {
            Place::Slot(slot) => {
                if attrs != f.attrs {
                    let shape = self.heap.obj(o).shape;
                    let to = self.heap.shapes.set_attrs(shape, slot, attrs);
                    self.reshape(o, to);
                }
                self.heap.set_slot(o, slot, v);
            }
            Place::Elem(i) if attrs == f.attrs => {
                if let Some(e) = self.heap.elem_mut(o, i as usize) {
                    *e = v;
                }
            }
            Place::Elem(i) | Place::Sparse(i) => {
                self.make_sparse(o);
                if let Some(sparse) = self.heap.obj_mut(o).sparse_mut() {
                    sparse.insert(i, Elem { value: v, attrs });
                }
            }
            // Nothing about these can change, so what was allowed was no
            // change.
            Place::Length | Place::Fixed => {}
        }
    }

    /// Gives an object another shape with the same slots.
    #[inline]
    fn reshape(&mut self, o: Obj, shape: ShapeId) {
        let ob = &mut self.heap.objects[o.0 as usize];
        ob.shape = shape;
        if ob.has(flag::PROTOTYPE) {
            self.heap.shapes.epoch = self.heap.shapes.epoch.wrapping_add(1);
        }
    }

    /// `IsCompatiblePropertyDescriptor`: whether a property may become what
    /// the descriptor says.
    pub(crate) fn compatible(&mut self, extensible: bool, d: &Desc, old: Option<&Prop>) -> bool {
        let Some(old) = old else { return extensible };
        if old.configurable() {
            return true;
        }
        if d.configurable == Some(true) || d.enumerable.is_some_and(|e| e != old.enumerable()) {
            return false;
        }
        if !d.is_accessor() && !d.is_data() {
            return true;
        }
        if d.is_accessor() != old.is_accessor() {
            return false;
        }
        if old.is_accessor() {
            return d.get.is_none_or(|g| g == old.get) && d.set.is_none_or(|s| s == old.set);
        }
        if old.writable() {
            return true;
        }
        d.writable != Some(true) && d.value.is_none_or(|v| self.same_value(v, old.value))
    }

    pub fn define_or_throw(&mut self, o: Obj, key: Atom, d: &Desc) -> Res<()> {
        if self.define_own(o, key, d)? {
            Ok(())
        } else {
            Err(self.not_defined(o, key))
        }
    }
    #[cold]
    fn not_defined(&mut self, o: Obj, key: Atom) -> Throw {
        let name = self.key_text(key);
        let text = match self.own(o, key) {
            Ok(Own::Proxy) => {
                format!("'defineProperty' on proxy: trap returned falsish for property '{name}'")
            }
            Ok(Own::Here(_)) => format!("Cannot redefine property: {name}"),
            Ok(Own::Never) => format!("Invalid typed array index: {name}"),
            _ => format!("Cannot define property {name}, object is not extensible"),
        };
        self.type_error(&text)
    }

    // ---- An array's length ----

    /// `ArraySetLength`
    fn define_length(&mut self, o: Obj, d: &Desc) -> Res<bool> {
        let len = match d.value {
            Some(v) => Some(match v.as_index() {
                Some(n) => n,
                None => {
                    // Converted twice, as the specification spells it out.
                    let n = self.to_uint32(v)?;
                    let x = self.to_number(v)?;
                    if f64::from(n) != x {
                        return Err(self.range_error("Invalid array length"));
                    }
                    n
                }
            }),
            None => None,
        };
        let ob = self.heap.obj(o);
        let Kind::Array(old) = ob.kind else {
            return Ok(false);
        };
        let fixed = ob.has(flag::FIXED_LENGTH);
        if d.configurable == Some(true) || d.enumerable == Some(true) || d.is_accessor() {
            return Ok(false);
        }
        if fixed && (d.writable == Some(true) || len.is_some_and(|n| n != old)) {
            return Ok(false);
        }
        let done = match len {
            Some(n) => self.set_array_length(o, n)?,
            None => true,
        };
        if d.writable == Some(false) {
            self.heap.obj_mut(o).flags |= flag::FIXED_LENGTH;
        }
        Ok(done)
    }

    /// Changes an array's `length`, deleting what lies beyond. False when
    /// `length` is read-only, or an element could not be deleted (the length
    /// then ends just after it).
    pub fn set_array_length(&mut self, o: Obj, len: u32) -> Res<bool> {
        let ob = self.heap.obj_mut(o);
        let Kind::Array(old) = ob.kind else {
            return Ok(false);
        };
        if old == len {
            return Ok(true);
        }
        if ob.has(flag::FIXED_LENGTH) {
            return Ok(false);
        }
        let mut end = len;
        if len < old {
            if old > 1 << 31 {
                end = self.cut_high(o, len);
            }
            let ob = self.heap.obj(o);
            if end == len && ob.elems().len() > len as usize {
                if ob.flags & (flag::SEALED_ELEMS | flag::FROZEN_ELEMS) != 0 {
                    if let Some(last) = ob.elems().iter().rposition(|v| !v.is_empty()) {
                        end = end.max(last as u32 + 1);
                    }
                }
                self.heap.cut_elems(o, end as usize);
            }
            if end == len {
                let ob = self.heap.obj_mut(o);
                if let Some(sparse) = ob.sparse_mut() {
                    while let Some((&k, e)) = sparse.last_key_value() {
                        if k < len {
                            break;
                        }
                        if e.attrs & attr::C == 0 {
                            end = k + 1;
                            break;
                        }
                        sparse.pop_last();
                    }
                    if sparse.is_empty() {
                        ob.set_sparse(None);
                    }
                }
            }
        }
        self.heap.obj_mut(o).kind = Kind::Array(end);
        Ok(end == len)
    }

    /// Deletes the elements from 2^31 up that lie past `len`, from the top.
    /// Returns the length that is left.
    fn cut_high(&mut self, o: Obj, len: u32) -> u32 {
        let shape = self.heap.obj(o).shape;
        let mut keys: Vec<(u32, Atom)> = self
            .heap
            .shapes
            .props(shape)
            .filter_map(|(_, p)| self.high_index(p.key).map(|i| (i, p.key)))
            .filter(|&(i, _)| i >= len)
            .collect();
        keys.sort_unstable_by(|a, b| b.cmp(a));
        for (i, key) in keys {
            if !self.remove_plain(o, key) {
                return i + 1;
            }
        }
        len
    }

    // ---- Deleting ----

    /// `delete o[key]`: false when the property stays.
    pub fn delete(&mut self, o: Obj, key: Atom) -> Res<bool> {
        match &self.heap.head(o).kind {
            Kind::Proxy(_) => return self.proxy_delete(o, key),
            &Kind::Page { class, id } => {
                if let Some(HostClass {
                    delete: Some(delete),
                    ..
                }) = self.host_class(class)
                {
                    if let Some(gone) = delete(self, o, id, key)? {
                        return Ok(gone);
                    }
                }
            }
            Kind::Namespace(ns) if !key.is_symbol() => {
                let found = ns.exports.iter().any(|e| e.0 == key);
                let look = !ns.deferred || self.run_deferred(o, key)?;
                return Ok(!(look && found));
            }
            Kind::Typed(_) => {
                if let Some(i) = self.typed_key(key) {
                    return Ok(self.valid_place(o, i).is_none());
                }
            }
            Kind::StringObject(s) => {
                let len = self.heap.str_len(*s);
                if key == Atom::LENGTH || key.index().is_some_and(|i| (i as usize) < len) {
                    return Ok(false);
                }
            }
            Kind::MappedArguments(_) => {
                let gone = self.remove_plain(o, key);
                if gone {
                    self.unlink(o, key);
                }
                return Ok(gone);
            }
            _ => {}
        }
        Ok(self.remove_plain(o, key))
    }

    fn remove_plain(&mut self, o: Obj, key: Atom) -> bool {
        if self.heap.obj(o).has(flag::LAZY) {
            self.write_lazy(o);
        }
        let Own::Here(f) = self.own_plain(o, key) else {
            return true;
        };
        if f.attrs & attr::C == 0 {
            return false;
        }
        match f.place {
            Place::Slot(slot) => {
                let shape = self.heap.obj(o).shape;
                let to = self.heap.shapes.remove(shape, slot);
                self.reshape(o, to);
                self.heap.set_slot(o, slot, Value::UNDEFINED);
                if self.heap.shapes.wasteful(to) {
                    // The shape is new, so nobody remembers the old slots.
                    let keep = self.heap.shapes.compact(to);
                    self.heap.keep_slots(o, &keep);
                }
            }
            Place::Elem(i) => {
                if let Some(e) = self.heap.elem_mut(o, i as usize) {
                    *e = Value::EMPTY;
                }
                let elems = self.heap.obj(o).elems();
                let left = elems.iter().rposition(|v| !v.is_empty());
                self.heap.cut_elems(o, left.map_or(0, |last| last + 1));
            }
            Place::Sparse(i) => {
                let ob = self.heap.obj_mut(o);
                if let Some(sparse) = ob.sparse_mut() {
                    sparse.remove(&i);
                    if sparse.is_empty() {
                        ob.set_sparse(None);
                    }
                }
            }
            Place::Length | Place::Fixed => return false,
        }
        true
    }

    pub fn delete_or_throw(&mut self, o: Obj, key: Atom) -> Res<()> {
        if self.delete(o, key)? {
            return Ok(());
        }
        let name = self.key_text(key);
        let text = if matches!(self.heap.obj(o).kind, Kind::Proxy(_)) {
            format!("'deleteProperty' on proxy: trap returned falsish for property '{name}'")
        } else {
            format!("Cannot delete property '{name}' of object")
        };
        Err(self.type_error(&text))
    }

    // ---- Keys ----

    /// `[[OwnPropertyKeys]]`: indices in ascending order, then strings and
    /// then symbols, each in the order they were added.
    pub fn own_keys(&mut self, o: Obj) -> Res<Vec<Atom>> {
        match &self.heap.head(o).kind {
            Kind::Proxy(_) => return self.proxy_own_keys(o),
            Kind::Namespace(ns) if ns.deferred => {
                self.run_deferred(o, Atom::DEFAULT)?;
            }
            _ => {}
        }
        if let Some(mut keys) = self.host_keys(o) {
            for key in self.list_keys(o, false)? {
                if !keys.contains(&key) {
                    keys.push(key);
                }
            }
            return Ok(keys);
        }
        self.list_keys(o, false)
    }
    fn host_keys(&mut self, o: Obj) -> Option<Vec<Atom>> {
        if let Kind::Page { class, id } = self.heap.obj(o).kind {
            if let Some(HostClass {
                keys: Some(keys), ..
            }) = self.host_class(class)
            {
                return Some(keys(self, o, id));
            }
        }
        None
    }
    /// The enumerable own string keys (`EnumerableOwnProperties` with keys).
    /// Only a proxy can see that it is asked.
    pub fn own_enumerable_keys(&mut self, o: Obj) -> Res<Vec<Atom>> {
        if matches!(
            self.heap.obj(o).kind,
            Kind::Proxy(_) | Kind::Namespace(_) | Kind::Page { .. }
        ) {
            let mut keys = Vec::new();
            for key in self.own_keys(o)? {
                if !key.is_symbol() && self.get_own(o, key)?.is_some_and(|p| p.enumerable()) {
                    keys.push(key);
                }
            }
            return Ok(keys);
        }
        self.list_keys(o, true)
    }

    /// The keys of an object that is not a proxy: all of them, or only the
    /// strings that can be enumerated.
    fn list_keys(&mut self, o: Obj, enumerable: bool) -> Res<Vec<Atom>> {
        if self.heap.obj(o).has(flag::LAZY) {
            self.write_lazy(o);
        }
        let places = self.places.filter(|_| self.has_places(o));
        let places = places.map_or(0, |p| (p.count)(self, o));
        let ob = self.heap.obj(o);
        // Characters or typed elements come first and are all enumerable.
        let first = match &ob.kind {
            Kind::StringObject(s) => self.heap.str_len(*s),
            Kind::Typed(_) => self.typed_len(o).unwrap_or(0),
            _ => places,
        };
        let count = first.saturating_add(ob.elems().len());
        if count > MAX_KEYS {
            return Err(self.range_error("Too many properties to enumerate"));
        }
        self.reserve(count * 4)?;
        let ob = self.heap.obj(o);
        let shape = ob.shape;
        let mut keys = Vec::with_capacity(count + self.heap.shapes.get(shape).count as usize + 1);
        keys.extend((0..first as u32).map(Atom::from_index));
        for (i, v) in ob.elems().iter().enumerate() {
            if !v.is_empty() {
                keys.push(Atom::from_index(i as u32));
            }
        }
        if let Some(sparse) = &ob.sparse {
            keys.extend(
                sparse
                    .iter()
                    .filter(|(_, e)| !enumerable || e.attrs & attr::E != 0)
                    .map(|(&i, _)| Atom::from_index(i)),
            );
        }
        let at = keys.len();
        if !enumerable && matches!(ob.kind, Kind::Array(_) | Kind::StringObject(_)) {
            keys.push(Atom::LENGTH);
        }
        if let Kind::Namespace(ns) = &ob.kind {
            keys.extend(ns.exports.iter().map(|e| e.0));
        }
        let mut high = Vec::new();
        let mut symbols = Vec::new();
        for (_, p) in self.heap.shapes.props(shape) {
            if enumerable && (p.attrs & attr::E == 0 || p.key.is_symbol()) {
                continue;
            }
            if p.key.is_symbol() {
                if !self.is_private(p.key) {
                    symbols.push(p.key);
                }
            } else if let Some(i) = self.high_index(p.key) {
                high.push((i, p.key));
            } else {
                keys.push(p.key);
            }
        }
        if !high.is_empty() {
            high.sort_unstable();
            keys.splice(at..at, high.into_iter().map(|(_, k)| k));
        }
        keys.extend_from_slice(&symbols);
        self.heap.work(keys.len() * 16);
        Ok(keys)
    }

    // ---- Prototype and extensibility ----

    pub fn proto_of(&mut self, o: Obj) -> Res<Option<Obj>> {
        if matches!(self.heap.obj(o).kind, Kind::Proxy(_)) {
            return self.proxy_get_proto(o);
        }
        let p = self.proto_quick(o);
        Ok((!p.is_none()).then_some(p))
    }

    /// `[[SetPrototypeOf]]`: false when refused.
    pub fn set_proto(&mut self, o: Obj, proto: Option<Obj>) -> Res<bool> {
        if matches!(self.heap.obj(o).kind, Kind::Proxy(_)) {
            return self.proxy_set_proto(o, proto);
        }
        let to = proto.unwrap_or(Obj::NONE);
        if self.proto_quick(o) == to {
            return Ok(true);
        }
        // Object.prototype's prototype never changes, so that every chain
        // has an end the engine can count on.
        if self.is_closed(o)
            || o == self.intr.object_proto
            || self.heap.obj(o).has(flag::FIXED_PROTO)
        {
            return Ok(false);
        }
        let mut at = to;
        while !at.is_none() {
            if at == o {
                return Ok(false);
            }
            let ob = self.heap.obj(at);
            if matches!(ob.kind, Kind::Proxy(_)) {
                break;
            }
            at = self.heap.shapes.proto(ob.shape);
        }
        if !to.is_none() {
            self.heap.obj_mut(to).flags |= flag::PROTOTYPE;
        }
        let shape = self.heap.obj(o).shape;
        let shape = self.heap.shapes.with_proto(shape, to);
        self.reshape(o, shape);
        Ok(true)
    }

    /// Takes no new properties. Not for proxies.
    #[inline]
    fn is_closed(&self, o: Obj) -> bool {
        let ob = self.heap.obj(o);
        ob.has(flag::NOT_EXTENSIBLE) || matches!(ob.kind, Kind::Namespace(_))
    }
    pub fn is_extensible(&mut self, o: Obj) -> Res<bool> {
        if matches!(self.heap.obj(o).kind, Kind::Proxy(_)) {
            return self.proxy_is_extensible(o);
        }
        Ok(!self.is_closed(o))
    }
    pub fn prevent_extensions(&mut self, o: Obj) -> Res<bool> {
        match &self.heap.head(o).kind {
            Kind::Proxy(_) => return self.proxy_prevent_extensions(o),
            Kind::Typed(t) => {
                // A view that can still grow would gain elements.
                let tracks = t.len.is_none();
                if let Kind::Buffer(b) = &self.heap.head(t.buffer).kind {
                    if tracks || (b.max.is_some() && !b.shared) {
                        return Ok(false);
                    }
                }
            }
            _ => {}
        }
        if self.heap.obj(o).flags & (flag::OPEN_ENDED | flag::CALLABLE) == flag::OPEN_ENDED {
            return Ok(false);
        }
        if !self.is_closed(o) {
            // A shape of its own, so that a place in the program that has
            // learned to add a key to objects shaped like this one does not
            // do so here.
            let shape = self.heap.obj(o).shape;
            if !self.heap.shapes.get(shape).own {
                let own = self.heap.shapes.make_own(shape);
                self.reshape(o, own);
            }
            self.heap.obj_mut(o).flags |= flag::NOT_EXTENSIBLE;
        }
        Ok(true)
    }

    /// `SetIntegrityLevel`: seals, or freezes.
    pub fn set_integrity(&mut self, o: Obj, freeze: bool) -> Res<bool> {
        let ob = self.heap.obj(o);
        if ob.has(flag::EXOTIC) && !matches!(ob.kind, Kind::StringObject(_)) {
            return self.set_integrity_slowly(o, freeze);
        }
        if ob.has(flag::LAZY) {
            self.write_lazy(o);
        }
        let ob = self.heap.obj(o);
        let shape = ob.shape;
        // Freezing the same object again and again must not go on making
        // shapes.
        let done = ob.has(flag::NOT_EXTENSIBLE)
            && !self.heap.shapes.props(shape).any(|(_, p)| {
                p.attrs & attr::C != 0
                    || (freeze && p.attrs & (attr::W | attr::ACCESSOR) == attr::W)
            });
        if !done {
            let shape = self.heap.shapes.harden(shape, freeze);
            self.reshape(o, shape);
        }
        let ob = self.heap.obj_mut(o);
        ob.flags |= flag::NOT_EXTENSIBLE;
        if freeze && matches!(ob.kind, Kind::Array(_)) {
            ob.flags |= flag::FIXED_LENGTH;
        }
        if let Some(sparse) = ob.sparse_mut() {
            for e in sparse.values_mut() {
                e.attrs &= !attr::C;
                if freeze && e.attrs & attr::ACCESSOR == 0 {
                    e.attrs &= !attr::W;
                }
            }
        } else {
            ob.flags |= flag::SEALED_ELEMS;
            if freeze {
                ob.flags |= flag::FROZEN_ELEMS;
            }
        }
        Ok(true)
    }
    fn set_integrity_slowly(&mut self, o: Obj, freeze: bool) -> Res<bool> {
        if !self.prevent_extensions(o)? {
            return Ok(false);
        }
        let fixed = Desc {
            configurable: Some(false),
            ..Desc::default()
        };
        let frozen = Desc {
            configurable: Some(false),
            writable: Some(false),
            ..Desc::default()
        };
        for key in self.own_keys(o)? {
            let mut d = fixed;
            if freeze {
                match self.get_own(o, key)? {
                    None => continue,
                    Some(p) if !p.is_accessor() => d = frozen,
                    Some(_) => {}
                }
            }
            self.define_or_throw(o, key, &d)?;
        }
        Ok(true)
    }

    /// `TestIntegrityLevel`: whether it is sealed, or frozen.
    pub fn test_integrity(&mut self, o: Obj, frozen: bool) -> Res<bool> {
        if self.is_extensible(o)? {
            return Ok(false);
        }
        let bad = |attrs: u8| {
            attrs & attr::C != 0 || (frozen && attrs & (attr::W | attr::ACCESSOR) == attr::W)
        };
        let ob = self.heap.obj(o);
        if ob.has(flag::EXOTIC) && !matches!(ob.kind, Kind::StringObject(_)) {
            for key in self.own_keys(o)? {
                if self.get_own(o, key)?.is_some_and(|p| bad(p.attrs)) {
                    return Ok(false);
                }
            }
            return Ok(true);
        }
        if ob.has(flag::LAZY) {
            self.write_lazy(o);
        }
        let ob = self.heap.obj(o);
        if frozen && matches!(ob.kind, Kind::Array(_)) && !ob.has(flag::FIXED_LENGTH) {
            return Ok(false);
        }
        if bad(dense_attrs(ob.flags)) && ob.elems().iter().any(|v| !v.is_empty()) {
            return Ok(false);
        }
        if ob
            .sparse
            .as_ref()
            .is_some_and(|s| s.values().any(|e| bad(e.attrs)))
        {
            return Ok(false);
        }
        let open = self
            .heap
            .shapes
            .props(ob.shape)
            .any(|(_, p)| bad(p.attrs) && !self.is_private(p.key));
        Ok(!open)
    }

    // ---- Descriptors ----

    /// `ToPropertyDescriptor`
    pub fn to_desc(&mut self, v: Value) -> Res<Desc> {
        let Some(o) = v.as_object() else {
            let t = self.show(v);
            return Err(self.type_error(&format!("Property description must be an object: {t}")));
        };
        let mut d = Desc::default();
        if let Some(v) = self.probe(o, Atom::ENUMERABLE)? {
            d.enumerable = Some(self.truthy(v));
        }
        if let Some(v) = self.probe(o, Atom::CONFIGURABLE)? {
            d.configurable = Some(self.truthy(v));
        }
        d.value = self.probe(o, Atom::VALUE)?;
        if let Some(v) = self.probe(o, Atom::WRITABLE)? {
            d.writable = Some(self.truthy(v));
        }
        d.get = self.probe(o, Atom::GET)?;
        if let Some(f) = d.get {
            if !f.is_undefined() && !self.is_callable(f) {
                let t = self.show(f);
                return Err(self.type_error(&format!("Getter must be a function: {t}")));
            }
        }
        d.set = self.probe(o, Atom::SET)?;
        if let Some(f) = d.set {
            if !f.is_undefined() && !self.is_callable(f) {
                let t = self.show(f);
                return Err(self.type_error(&format!("Setter must be a function: {t}")));
            }
        }
        if d.is_accessor() && d.is_data() {
            return Err(self.type_error(
                "Invalid property descriptor. Cannot both specify accessors and a value or writable attribute",
            ));
        }
        Ok(d)
    }
    /// `FromPropertyDescriptor`: undefined, or an object.
    pub fn from_desc(&mut self, p: Option<Prop>) -> Value {
        match p {
            Some(p) => self.partial_desc(&p.to_desc()),
            None => Value::UNDEFINED,
        }
    }
    /// The same for a descriptor with fields missing, as a proxy's handler
    /// gets to see it.
    pub(crate) fn partial_desc(&mut self, d: &Desc) -> Value {
        let o = self.new_object();
        let fields = [
            (Atom::VALUE, d.value),
            (Atom::WRITABLE, d.writable.map(Value::bool)),
            (Atom::GET, d.get),
            (Atom::SET, d.set),
            (Atom::ENUMERABLE, d.enumerable.map(Value::bool)),
            (Atom::CONFIGURABLE, d.configurable.map(Value::bool)),
        ];
        for (key, v) in fields {
            if let Some(v) = v {
                self.put_named(o, key, v, attr::ALL);
            }
        }
        o.into()
    }

    // ---- Functions ----

    /// Writes a function's `length` and `name`, and the `prototype` of one
    /// that has it. Most functions are called and never asked for any of
    /// these, so they are made at the first question.
    pub fn write_lazy(&mut self, f: Obj) {
        let ob = self.heap.obj_mut(f);
        if !ob.has(flag::LAZY) {
            return;
        }
        if ob.realm != self.realm() {
            let realm = self.realm_of(f);
            return self.in_realm(realm, |vm| vm.write_lazy(f));
        }
        let ob = self.heap.obj_mut(f);
        ob.flags &= !flag::LAZY;
        if matches!(ob.kind, Kind::Plain) {
            ob.flags &= !flag::EXOTIC;
            if let Some(fill) = self.on_fill {
                let mark = self.mark();
                fill(self, f);
                self.release(mark);
            }
            return;
        }
        enum Proto {
            None,
            Ordinary,
            Generator(Obj),
        }
        let (length, name, proto) = match &ob.kind {
            Kind::Closure { func, .. } => {
                let t = &self.funcs[*func as usize];
                let info = &t.info;
                let proto = if info.is_generator {
                    Proto::Generator(if info.is_async {
                        self.intr.async_generator_proto
                    } else {
                        self.intr.generator_proto
                    })
                } else if info.kind == FuncKind::Normal && !info.is_async {
                    Proto::Ordinary
                } else {
                    Proto::None
                };
                (info.length, t.name, proto)
            }
            Kind::Native { id, .. } => {
                let n = &self.natives[*id as usize];
                (u32::from(n.length), n.name, Proto::None)
            }
            Kind::NativeWith(b) => {
                let n = &self.natives[b.0 as usize];
                (u32::from(n.length), n.name, Proto::None)
            }
            Kind::Bound(b) => {
                let (length, name) = (b.length, b.name);
                // It has been looked at that the name is not too long.
                let name = self.bound_name(name).unwrap_or(name);
                self.put_if_absent(f, Atom::LENGTH, Value::from_u32(length), attr::C);
                self.put_if_absent(f, Atom::NAME, name.into(), attr::C);
                return;
            }
            _ => return,
        };
        let name = self
            .heap
            .name(if name.is_none() { Atom::EMPTY } else { name });
        self.put_if_absent(f, Atom::LENGTH, Value::from_u32(length), attr::C);
        self.put_if_absent(f, Atom::NAME, name.into(), attr::C);
        let p = match proto {
            Proto::None => return,
            Proto::Ordinary => {
                let shape = self.shape_of(self.intr.object_proto);
                let p = self.heap.raw_object(Object::new(shape, Kind::PLAIN));
                self.put_named(p, Atom::CONSTRUCTOR, f.into(), attr::HIDDEN);
                p
            }
            Proto::Generator(from) => {
                let shape = self.shape_of(from);
                self.heap.raw_object(Object::new(shape, Kind::PLAIN))
            }
        };
        self.put_if_absent(f, Atom::PROTOTYPE, p.into(), attr::W);
    }
    /// What a function made with `bind` is called.
    pub(crate) fn bound_name(&mut self, name: Str) -> Res<Str> {
        let bound = self.intern("bound ");
        let bound = self.heap.name(bound);
        self.concat(bound, name)
    }
    fn put_if_absent(&mut self, o: Obj, key: Atom, v: Value, attrs: u8) {
        let shape = self.heap.obj(o).shape;
        if self.heap.shapes.find(shape, key).is_none() {
            self.put_named(o, key, v, attrs);
        }
    }

    /// `SetFunctionName`, for names only known while running.
    pub fn set_fn_name(&mut self, f: Obj, name: Atom, prefix: Option<&str>) {
        let mark = self.mark();
        let mut text = if name.is_symbol() {
            let symbol = self.heap.atoms.symbol(name);
            let private = symbol.private;
            match symbol.description.clone() {
                None => self.heap.name(Atom::EMPTY),
                Some(d) if private => self.heap.string(d.view()),
                Some(d) => {
                    let inner = self.heap.string(d.view());
                    let open = self.heap.char(b'[');
                    let close = self.heap.char(b']');
                    let s = self.heap.raw_concat(open, inner);
                    self.heap.raw_concat(s, close)
                }
            }
        } else {
            self.heap.name(name)
        };
        if let Some(prefix) = prefix {
            let before = self
                .heap
                .string(View::Latin1(format!("{prefix} ").as_bytes()));
            text = self.heap.raw_concat(before, text);
        }
        self.write_lazy(f);
        let shape = self.heap.obj(f).shape;
        match self.heap.shapes.find(shape, Atom::NAME) {
            Some((slot, attrs)) if attrs & attr::ACCESSOR == 0 => {
                self.heap.set_slot(f, slot, text.into())
            }
            Some(_) => {}
            None => self.put_named(f, Atom::NAME, text.into(), attr::C),
        }
        self.release(mark);
    }

    // ---- Private names ----
    //
    // A private name is a symbol only the class body knows. It sits in the
    // shape like any key, on a proxy too, and takes no part in freezing: the
    // enumerable bit, meaningless here, marks what may be assigned, because
    // hardening a shape leaves it alone.

    fn private_text(&self, name: Atom) -> String {
        let t = self.heap.atoms.text(name);
        if t.starts_with('#') {
            t
        } else {
            format!("#{t}")
        }
    }
    #[inline]
    fn private_find(&mut self, base: Value, name: Atom) -> Option<(Obj, u32, u8)> {
        let o = base.as_object()?;
        let shape = self.heap.obj(o).shape;
        let (slot, attrs) = self.heap.shapes.find_quick(shape, name)?;
        Some((o, slot, attrs))
    }
    /// `base.#name`
    pub fn private_get(&mut self, base: Value, name: Atom) -> Res<Value> {
        let Some((o, slot, attrs)) = self.private_find(base, name) else {
            let t = self.private_text(name);
            return Err(self.type_error(&format!(
                "Cannot read private member {t} from an object whose class did not declare it"
            )));
        };
        let v = self.heap.obj(o).slot(slot);
        if attrs & attr::ACCESSOR == 0 {
            return Ok(self.root(v));
        }
        let (get, _) = self.pair_of(v);
        if get.is_undefined() {
            let t = self.private_text(name);
            return Err(self.type_error(&format!("'{t}' was defined without a getter")));
        }
        self.call(get, base, &[])
    }
    /// `base.#name = v`
    pub fn private_set(&mut self, base: Value, name: Atom, v: Value) -> Res<()> {
        let Some((o, slot, attrs)) = self.private_find(base, name) else {
            let t = self.private_text(name);
            return Err(self.type_error(&format!(
                "Cannot write private member {t} to an object whose class did not declare it"
            )));
        };
        if attrs & attr::ACCESSOR != 0 {
            let pair = self.heap.obj(o).slot(slot);
            let (_, set) = self.pair_of(pair);
            if set.is_undefined() {
                let t = self.private_text(name);
                return Err(self.type_error(&format!("'{t}' was defined without a setter")));
            }
            self.call(set, base, &[v])?;
            return Ok(());
        }
        if attrs & attr::E == 0 {
            let t = self.private_text(name);
            return Err(self.type_error(&format!("Private method '{t}' is not writable")));
        }
        self.heap.set_slot(o, slot, v);
        Ok(())
    }
    /// Gives an object a private field (`attrs` with [`attr::W`]), method
    /// (without) or accessor (a pair, with [`attr::ACCESSOR`]).
    pub fn private_add(&mut self, o: Obj, name: Atom, v: Value, attrs: u8) -> Res<()> {
        if self.private_has(o, name) {
            let t = self.private_text(name);
            return Err(self.type_error(&format!("Cannot initialize {t} twice on the same object")));
        }
        if self.heap.obj(o).flags & flag::NOT_EXTENSIBLE != 0 {
            let t = self.private_text(name);
            return Err(self.type_error(&format!("Cannot add {t} to an object that is closed")));
        }
        let attrs = if attrs & attr::ACCESSOR != 0 {
            attr::ACCESSOR
        } else if attrs & attr::W != 0 {
            attr::ALL
        } else {
            0
        };
        self.put_named(o, name, v, attrs);
        Ok(())
    }
    /// `#name in o`
    pub fn private_has(&mut self, o: Obj, name: Atom) -> bool {
        self.private_find(o.into(), name).is_some()
    }

    // ---- for (key in object) ----

    /// Starts a walk over the enumerable string keys of a value and its
    /// prototypes. Undefined and null have none.
    pub fn for_in_open(&mut self, v: Value) -> Res<Obj> {
        let object = if v.is_nullish() {
            Obj::NONE
        } else {
            self.to_object(v)?
        };
        let mut d = ForInData {
            object,
            keys: Vec::new(),
            at: 0,
            visited: std::collections::HashSet::default(),
            shape: ShapeId::NONE,
            fast: false,
        };
        if !object.is_none() {
            self.for_in_load(&mut d)?;
            self.heap.note(d.keys.capacity() * 4);
        }
        Ok(self.new_with(Obj::NONE, Kind::ForIn(Box::new(d))))
    }

    /// Lists the keys of the object the walk has come to. For a proxy these
    /// are all keys, each looked at when its turn comes.
    fn for_in_load(&mut self, d: &mut ForInData) -> Res<()> {
        let o = d.object;
        d.at = 0;
        d.fast = !matches!(
            self.heap.obj(o).kind,
            Kind::Proxy(_) | Kind::Namespace(_) | Kind::Page { .. }
        );
        if d.fast {
            d.keys = self.list_keys(o, true)?;
        } else {
            d.keys = self.own_keys(o)?;
            d.keys.retain(|k| !k.is_symbol());
        }
        d.shape = self.heap.obj(o).shape;
        Ok(())
    }

    /// The next key as a string, or `None` at the end.
    pub fn for_in_next(&mut self, it: Obj) -> Res<Option<Value>> {
        let Kind::ForIn(mut d) = std::mem::replace(&mut self.heap.obj_mut(it).kind, Kind::PLAIN)
        else {
            return Ok(None);
        };
        let r = self.for_in_step(&mut d);
        self.heap.obj_mut(it).kind = Kind::ForIn(d);
        Ok(r?.map(|key| self.atom_str(key)))
    }

    /// The next name of a plain object that still looks as it did when the
    /// loop began. The empty value when it takes more than that to tell.
    #[inline(never)]
    pub(crate) fn for_in_quick(&mut self, it: Value) -> Value {
        let Some(it) = it.as_object() else {
            return Value::EMPTY;
        };
        let Kind::ForIn(d) = &self.heap.obj(it).kind else {
            return Value::EMPTY;
        };
        let Some(&key) = d.keys.get(d.at) else {
            return Value::EMPTY;
        };
        let is_sure = d.fast && !d.object.is_none() && d.visited.is_empty() && !key.is_symbol();
        if !is_sure || key.index().is_some() || self.heap.obj(d.object).shape != d.shape {
            return Value::EMPTY;
        }
        if let Kind::ForIn(d) = &mut self.heap.obj_mut(it).kind {
            d.at += 1;
        }
        self.heap.name(key).into()
    }

    fn for_in_step(&mut self, d: &mut ForInData) -> Res<Option<Atom>> {
        let mut levels = 0;
        while !d.object.is_none() {
            let o = d.object;
            while let Some(&key) = d.keys.get(d.at) {
                d.at += 1;
                if d.fast {
                    let ob = self.heap.obj(o);
                    let sure = match key.index() {
                        Some(i) => ob.elems().get(i as usize).is_some_and(|v| !v.is_empty()),
                        None => ob.shape == d.shape,
                    };
                    if !sure && !self.get_own(o, key)?.is_some_and(|p| p.enumerable()) {
                        continue;
                    }
                    if d.visited.is_empty() || !d.visited.contains(&key) {
                        return Ok(Some(key));
                    }
                } else {
                    // The walk is out of its object while a trap runs.
                    self.root(o.into());
                    let Some(p) = self.get_own(o, key)? else {
                        continue;
                    };
                    if d.visited.insert(key) && p.enumerable() {
                        return Ok(Some(key));
                    }
                }
            }
            self.root(o.into());
            let Some(next) = self.proto_of(o)? else {
                d.object = Obj::NONE;
                break;
            };
            if d.fast {
                if d.visited.is_empty() && self.nothing_enumerable(next) {
                    d.object = Obj::NONE;
                    break;
                }
                // Keys met here hide the same ones further on, even when
                // they were not enumerable themselves.
                d.visited.extend(d.keys.iter().copied());
                let all = self.list_keys(o, false)?;
                d.visited.extend(all.into_iter().filter(|k| !k.is_symbol()));
            }
            d.object = next;
            self.root(next.into());
            self.for_in_load(d)?;
            // Through a proxy an object can be its own prototype.
            levels += 1;
            if levels > 100_000 {
                return Err(self.range_error("The prototype chain is too long"));
            }
            self.tick()?;
        }
        d.keys = Vec::new();
        d.at = 0;
        Ok(None)
    }

    /// Nothing from here up the chain would be found by a `for in` loop. This
    /// is the usual case, and saves remembering the keys already seen.
    fn nothing_enumerable(&self, from: Obj) -> bool {
        let mut at = from;
        while !at.is_none() {
            let ob = self.heap.obj(at);
            if ob.has(flag::EXOTIC)
                || !ob.elems().is_empty()
                || ob.sparse.is_some()
                || self
                    .heap
                    .shapes
                    .props(ob.shape)
                    .any(|(_, p)| p.attrs & attr::E != 0 && !p.key.is_symbol())
            {
                return false;
            }
            at = self.heap.shapes.proto(ob.shape);
        }
        true
    }

    // ---- Spreading ----

    /// `CopyDataProperties`: `{ ...from }`, and the rest of a pattern, which
    /// leaves out the keys in `excluded`.
    pub fn copy_data_properties(&mut self, to: Obj, from: Value, excluded: &[Atom]) -> Res<()> {
        if from.is_nullish() {
            return Ok(());
        }
        if !from.is_object() && !from.is_string() {
            return Ok(());
        }
        let from = self.to_object(from)?;
        if self.heap.obj(from).has(flag::LAZY) {
            self.write_lazy(from);
        }
        if self.copy_plain(to, from, excluded) {
            return Ok(());
        }
        for key in self.own_keys(from)? {
            if excluded.contains(&key) {
                continue;
            }
            let mark = self.mark();
            if self.get_own(from, key)?.is_some_and(|p| p.enumerable()) {
                let v = self.get(from, key)?;
                self.create_data(to, key, v)?;
            }
            self.release(mark);
        }
        Ok(())
    }

    /// The same when no script can notice: only data, on ordinary objects.
    /// False when nothing was done.
    fn copy_plain(&mut self, to: Obj, from: Obj, excluded: &[Atom]) -> bool {
        let (a, b) = (self.heap.obj(from), self.heap.obj(to));
        if to == from
            || a.has(flag::EXOTIC)
            || a.sparse.is_some()
            || b.flags & (flag::EXOTIC | flag::NOT_EXTENSIBLE | flag::LAZY | flag::PROTOTYPE) != 0
            || !matches!(b.kind, Kind::Plain)
        {
            return false;
        }
        let (shape, empty) = (a.shape, self.heap.shapes.get(b.shape).count == 0);
        // One look over the keys says what is possible.
        let mut same = excluded.is_empty() && empty && !self.heap.shapes.get(shape).own;
        for (_, p) in self.heap.shapes.props(shape) {
            if p.attrs & (attr::E | attr::ACCESSOR) == attr::E | attr::ACCESSOR {
                return false;
            }
            same = same && p.attrs == attr::ALL && !self.is_private(p.key);
        }
        same = same && self.heap.shapes.proto(shape) == self.heap.shapes.proto(b.shape);

        if !a.elems().is_empty() {
            if b.elems().is_empty() && b.sparse.is_none() && excluded.is_empty() {
                let elems = a.elems().to_vec();
                self.heap.note(elems.len() * 8);
                self.heap.give_elems(to, elems);
            } else {
                for i in 0..a.elems().len() {
                    let v = self.heap.obj(from).elems()[i];
                    let key = Atom::from_index(i as u32);
                    if !v.is_empty() && !excluded.contains(&key) {
                        self.copy_one(to, key, v);
                    }
                }
            }
        }
        let count = self.heap.shapes.get(shape).count;
        if same {
            // The copy starts out with the very shape of the original.
            self.heap.copy_slots(to, from, count);
            return true;
        }
        let props: Vec<(u32, Atom)> = self
            .heap
            .shapes
            .props(shape)
            .filter(|(_, p)| {
                p.attrs & attr::E != 0 && !excluded.contains(&p.key) && !self.is_private(p.key)
            })
            .map(|(slot, p)| (slot, p.key))
            .collect();
        for (slot, key) in props {
            let v = self.heap.obj(from).slot(slot);
            self.copy_one(to, key, v);
        }
        true
    }
    /// `CreateDataProperty` on a plain extensible object: always succeeds
    /// unless a property there is fixed, which spreading ignores as well.
    fn copy_one(&mut self, to: Obj, key: Atom, v: Value) {
        match self.own_plain(to, key) {
            Own::Here(f) => {
                if f.attrs & attr::C != 0 {
                    self.rewrite(to, &f, v, attr::ALL);
                }
            }
            _ => {
                self.add(to, key, v, attr::ALL);
            }
        }
    }
}
