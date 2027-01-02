//! The long way round for each instruction: what [`crate::interp`] calls when
//! an operand is not of the simple kind, and what makes functions, classes
//! and literals.

use crate::ast::FuncKind;
use crate::atom::{sym, Atom, JsStr};
use crate::bigint::{BigInt, TooBig};
use crate::builtins;
use crate::code::{Cache, Code, Literal, Site, ADDS, GETTER, LEXICAL, MISSING, OWN, SELF};
use crate::data::{IterKind, Kind};
use crate::heap::{flag, Object};
use crate::number;
use crate::object::Own;
use crate::shape::{attr, ShapeId};
use crate::value::{Env, Obj, Res, Throw, Value};
use crate::vm::{Desc, Hint, IterRec, Vm, MAX_STRING};
use std::cell::Cell;
use std::cmp::Ordering;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Arith {
    Sub,
    Mul,
    Div,
    Mod,
    Exp,
    And,
    Or,
    Xor,
    Shl,
    Shr,
    UShr,
}

/// What reading a property came to: a value, or an accessor's function that
/// has yet to run.
pub(crate) enum Got {
    Value(Value),
    Getter(Value),
}

fn remainder(a: f64, b: f64) -> f64 {
    if b.is_infinite() && a.is_finite() {
        return a;
    }
    a % b
}

impl Vm {
    // ---- Arithmetic ----

    /// `a + b` when at least one is not a number.
    #[inline(never)]
    pub(crate) fn add_values(&mut self, a: Value, b: Value) -> Res<Value> {
        if let (Some(x), Some(y)) = (a.as_string(), b.as_string()) {
            return self.join_two(x, y);
        }
        if let (Some(x), Some(n)) = (a.as_string(), b.as_int()) {
            if let Some(key) = self.heap.short_with_int(x, n) {
                return Ok(key.into());
            }
            if (0..10).contains(&n) {
                let y = self.heap.char(b'0' + n as u8);
                return self.join_two(x, y);
            }
        }
        let mark = self.mark();
        let a = self.to_primitive(a, Hint::Default)?;
        self.root(a);
        let b = self.to_primitive(b, Hint::Default)?;
        self.root(b);
        let r = if a.is_string() || b.is_string() {
            let x = self.to_string(a)?;
            let y = self.to_string(b)?;
            self.join_two(x, y)?
        } else {
            let a = self.to_numeric(a)?;
            let b = self.to_numeric(b)?;
            match (a.as_num(), b.as_num(), a.as_bigint(), b.as_bigint()) {
                (Some(x), Some(y), ..) => Value::num(x + y),
                (.., Some(x), Some(y)) => {
                    let n = self.big(x).add(self.big(y));
                    self.big_result(n)?
                }
                _ => return Err(self.mixed()),
            }
        };
        self.release(mark);
        Ok(r)
    }
    fn join_two(&mut self, a: crate::value::Str, b: crate::value::Str) -> Res<Value> {
        if self.heap.str_len(a) + self.heap.str_len(b) > MAX_STRING {
            return Err(self.range_error("Invalid string length"));
        }
        Ok(self.heap.raw_concat(a, b).into())
    }
    #[cold]
    fn mixed(&mut self) -> Throw {
        self.type_error("Cannot mix BigInt and other types, use explicit conversions")
    }
    fn big_result(&mut self, n: Result<BigInt, TooBig>) -> Res<Value> {
        match n {
            Ok(n) => Ok(self.new_big(n)),
            Err(TooBig) => Err(self.range_error("Maximum BigInt size exceeded")),
        }
    }

    #[inline(never)]
    pub(crate) fn arith(&mut self, op: Arith, a: Value, b: Value) -> Res<Value> {
        if let (Some(x), Some(y)) = (a.as_num(), b.as_num()) {
            return Ok(arith_numbers(op, x, y));
        }
        let mark = self.mark();
        let a = self.to_numeric(a)?;
        self.root(a);
        let b = self.to_numeric(b)?;
        let r = match (a.as_num(), b.as_num(), a.as_bigint(), b.as_bigint()) {
            (Some(x), Some(y), ..) => arith_numbers(op, x, y),
            (.., Some(x), Some(y)) => {
                let (x, y) = (self.big(x), self.big(y));
                let n = match op {
                    Arith::Sub => x.sub(y),
                    Arith::Mul => x.mul(y),
                    Arith::And => Ok(x.and(y)),
                    Arith::Or => Ok(x.or(y)),
                    Arith::Xor => Ok(x.xor(y)),
                    Arith::Shl => x.shl_big(y),
                    Arith::Shr => x.shr_big(y),
                    Arith::Exp => {
                        if y.is_negative() {
                            return Err(self.range_error("Exponent must be non-negative"));
                        }
                        x.pow_big(y)
                    }
                    Arith::Div | Arith::Mod => match if op == Arith::Div {
                        x.div_rem(y).map(|d| d.0)
                    } else {
                        x.rem(y)
                    } {
                        Some(n) => Ok(n),
                        None => return Err(self.range_error("Division by zero")),
                    },
                    Arith::UShr => {
                        return Err(
                            self.type_error("BigInts have no unsigned right shift, use >> instead")
                        );
                    }
                };
                self.big_result(n)?
            }
            _ => return Err(self.mixed()),
        };
        self.release(mark);
        Ok(r)
    }

    /// `v + n` for `++` and `--`.
    #[inline(never)]
    pub(crate) fn step_value(&mut self, v: Value, n: i32) -> Res<Value> {
        let v = self.to_numeric(v)?;
        if let Some(x) = v.as_num() {
            return Ok(Value::num(x + f64::from(n)));
        }
        let Some(b) = v.as_bigint() else { return Ok(v) };
        let sum = self.big(b).add(&BigInt::from_i64(n.into()));
        self.big_result(sum)
    }
    #[inline(never)]
    pub(crate) fn negate(&mut self, v: Value) -> Res<Value> {
        let v = self.to_numeric(v)?;
        if let Some(x) = v.as_num() {
            return Ok(Value::num(-x));
        }
        let Some(b) = v.as_bigint() else { return Ok(v) };
        let n = self.big(b).neg();
        Ok(self.new_big(n))
    }
    #[inline(never)]
    pub(crate) fn bit_not(&mut self, v: Value) -> Res<Value> {
        let v = self.to_numeric(v)?;
        if let Some(x) = v.as_num() {
            return Ok(Value::int(!number::to_int32(x)));
        }
        let Some(b) = v.as_bigint() else { return Ok(v) };
        let n = self.big(b).not();
        Ok(self.new_big(n))
    }
    pub(crate) fn big_literal(&mut self, atom: Atom) -> Value {
        // Digits alone may have become an index atom, which has no text.
        let s = self.heap.name(atom);
        let n = BigInt::from_literal(self.heap.view(s)).unwrap_or_else(|| BigInt::from_i64(0));
        let v = Value::bigint(self.heap.big(n));
        self.heap.temps.pop();
        v
    }

    // ---- Comparing ----

    fn order(&mut self, a: Value, b: Value) -> Res<Option<Ordering>> {
        let mark = self.mark();
        let a = self.to_primitive(a, Hint::Number)?;
        self.root(a);
        let b = self.to_primitive(b, Hint::Number)?;
        self.root(b);
        let r = self.order_primitives(a, b);
        self.release(mark);
        r
    }
    fn order_primitives(&mut self, a: Value, b: Value) -> Res<Option<Ordering>> {
        match (a.as_string(), b.as_string()) {
            (Some(x), Some(y)) => {
                self.heap.flatten(x);
                self.heap.flatten(y);
                let (x, y) = (self.heap.peek(x), self.heap.peek(y));
                return Ok(Some(match (x, y) {
                    (crate::atom::View::Latin1(x), crate::atom::View::Latin1(y)) => x.cmp(y),
                    _ => x.units().cmp(y.units()),
                }));
            }
            (Some(x), None) if b.is_bigint() => {
                let n = BigInt::string_to_bigint(self.heap.view(x));
                return Ok(n.zip(b.as_bigint()).map(|(n, b)| n.cmp(self.big(b))));
            }
            (None, Some(y)) if a.is_bigint() => {
                let n = BigInt::string_to_bigint(self.heap.view(y));
                return Ok(n.zip(a.as_bigint()).map(|(n, a)| self.big(a).cmp(&n)));
            }
            _ => {}
        }
        let a = self.to_numeric(a)?;
        let b = self.to_numeric(b)?;
        Ok(
            match (a.as_num(), b.as_num(), a.as_bigint(), b.as_bigint()) {
                (Some(x), Some(y), ..) => x.partial_cmp(&y),
                (.., Some(x), Some(y)) => Some(self.big(x).cmp(self.big(y))),
                (None, Some(y), Some(x), _) => self.big(x).cmp_f64(y),
                (Some(x), None, _, Some(y)) => self.big(y).cmp_f64(x).map(Ordering::reverse),
                _ => None,
            },
        )
    }
    #[inline(never)]
    pub(crate) fn less(&mut self, a: Value, b: Value) -> Res<bool> {
        Ok(self.order(a, b)? == Some(Ordering::Less))
    }
    #[inline(never)]
    pub(crate) fn less_equal(&mut self, a: Value, b: Value) -> Res<bool> {
        Ok(matches!(
            self.order(a, b)?,
            Some(Ordering::Less | Ordering::Equal)
        ))
    }
    #[inline(never)]
    pub(crate) fn greater(&mut self, a: Value, b: Value) -> Res<bool> {
        Ok(self.order(a, b)? == Some(Ordering::Greater))
    }
    #[inline(never)]
    pub(crate) fn greater_equal(&mut self, a: Value, b: Value) -> Res<bool> {
        Ok(matches!(
            self.order(a, b)?,
            Some(Ordering::Greater | Ordering::Equal)
        ))
    }
    /// Ordinary objects can only have keys the heap already knows. A proxy,
    /// host object or lazy prototype can observe even a previously unseen key.
    #[inline(always)]
    pub(crate) fn read_key(&mut self, o: Obj, key: Value, own: bool) -> Res<Atom> {
        if let Some(s) = key.as_string() {
            let name = self.heap.known_key(s);
            if !name.is_none() || self.ordinary_keys(o, own) {
                return Ok(name);
            }
            return Ok(self.heap.str_atom(s));
        }
        self.to_key(key)
    }

    #[inline(never)]
    pub(crate) fn ordinary_keys(&self, mut o: Obj, own: bool) -> bool {
        // Bound this extra walk on unusual prototype chains.
        for _ in 0..8 {
            let ob = self.heap.obj(o);
            if ob.has(flag::EXOTIC | flag::LAZY) || !matches!(ob.kind, Kind::Plain | Kind::Array(_))
            {
                return false;
            }
            o = self.heap.shapes.proto(ob.shape);
            if own || o.is_none() {
                return true;
            }
        }
        false
    }

    pub(crate) fn is_in(&mut self, key: Value, o: Value) -> Res<bool> {
        let Some(o) = o.as_object() else {
            let (k, t) = (self.show(key), self.show(o));
            return Err(self.type_error(&format!(
                "Cannot use 'in' operator to search for {k} in {t}"
            )));
        };
        let key = self.read_key(o, key, false)?;
        if key.is_none() {
            return Ok(false);
        }
        self.has(o, key)
    }

    // ---- Failing ----

    #[cold]
    pub(crate) fn too_early(&mut self, name: Atom) -> Throw {
        let name = self.key_text(name);
        self.reference_error(&format!("Cannot access '{name}' before initialization"))
    }
    /// The same for a variable in a scope, named from the scopes around the
    /// function when it is one of theirs.
    #[cold]
    pub(crate) fn too_early_slot(&mut self, code: &Code, pc: u32, _depth: u16, slot: u16) -> Throw {
        let t = &self.funcs[code.func as usize];
        let at = code.position(pc) as usize;
        // Longer names are not worth reading the rest of the script for.
        let text = t.source.text.part(at, at.saturating_add(1000));
        let text = text.get(at..).unwrap_or(&[]);
        let end = text
            .iter()
            .position(|b| !(b.is_ascii_alphanumeric() || *b == b'_' || *b == b'$'))
            .unwrap_or(text.len());
        let word = String::from_utf8_lossy(&text[..end]).into_owned();
        // The place noted is often that of the variable itself; it is only
        // worth naming when some scope has it in this very slot.
        let mut scope = t.outer.as_deref();
        while let Some(s) = scope {
            if let crate::code::StaticKind::Slots(names) = &s.kind {
                if names
                    .names
                    .iter()
                    .any(|v| v.slot == u32::from(slot) && self.heap.atoms.text(v.name) == word)
                {
                    return self
                        .reference_error(&format!("Cannot access '{word}' before initialization"));
                }
            }
            scope = s.parent.as_deref();
        }
        self.reference_error("Cannot access a variable before initialization")
    }
    #[cold]
    pub(crate) fn no_this(&mut self) -> Throw {
        self.reference_error("Must call super constructor in derived class before accessing 'this' or returning from it")
    }
    #[cold]
    pub(crate) fn not_defined_name(&mut self, name: Atom) -> Throw {
        let name = self.key_text(name);
        self.reference_error(&format!("{name} is not defined"))
    }
    #[cold]
    pub(crate) fn certain_failure(&mut self, why: u16, name: Atom) -> Throw {
        match why {
            0 => self.too_early(name),
            1 => self.type_error("Assignment to constant variable."),
            2 => self.reference_error("super() was called twice"),
            3 => self.reference_error("Invalid assignment target"),
            _ => self.reference_error("Unsupported reference to 'super'"),
        }
    }

    // ---- Named properties ----

    /// Reads a property and remembers for `site` where it was.
    #[inline(never)]
    pub(crate) fn get_cached(&mut self, v: Value, site: &Site) -> Res<Got> {
        let key = site.key;
        let start = match v.as_object() {
            Some(o) => o,
            None => {
                if v.is_nullish()
                    || v.is_string() && key == Atom::LENGTH
                    || key.is_index()
                    || v.is_empty()
                {
                    return self.get_v(v, key).map(Got::Value);
                }
                self.primitive_proto(v)
            }
        };
        let c = site.cache.get();
        let mut shape = self.heap.obj(start).shape;
        if c.shape == shape {
            if c.holder == OWN {
                return Ok(Got::Value(self.heap.obj(start).slot(c.slot)));
            }
            if c.holder == SELF {
                let pair = self.heap.obj(start).slot(c.slot);
                return Ok(self.getter_of(pair));
            }
            if c.epoch == self.heap.shapes.epoch {
                if c.slot & MISSING != 0 {
                    return Ok(Got::Value(Value::UNDEFINED));
                }
                let x = self.heap.obj(Obj(c.holder)).slot(c.slot & !GETTER);
                return Ok(if c.slot & GETTER != 0 {
                    self.getter_of(x)
                } else {
                    Got::Value(x)
                });
            }
        }
        let lazy = key == Atom::LENGTH || key == Atom::NAME || key == Atom::PROTOTYPE;
        if key.is_index() {
            return self.lookup(start, key, v).map(Got::Value);
        }
        if lazy {
            self.write_lazy(start);
            shape = self.heap.obj(start).shape;
        }
        let mut at = start;
        // Whether the host has yet to be asked for the name.
        let mut asks = false;
        loop {
            let ob = self.heap.obj(at);
            if ob.flags & flag::EXOTIC != 0 {
                let plain = match &ob.kind {
                    Kind::Page { class, .. }
                        if self.host_class(*class).is_some_and(|c| c.behind)
                            && self.array_index(key).is_none() =>
                    {
                        asks = true;
                        true
                    }
                    Kind::Proxy(_) | Kind::Namespace(_) | Kind::Page { .. } => false,
                    // Not filled in yet; see `Vm::new_unfilled`.
                    Kind::Plain => false,
                    Kind::StringObject(_) => key != Atom::LENGTH,
                    Kind::Typed(_) => self.typed_key(key).is_none(),
                    _ => true,
                };
                if !plain {
                    self.reads = true;
                    let r = self.lookup(start, key, v);
                    self.reads = false;
                    return r.map(Got::Value);
                }
            }
            if lazy {
                if let (Kind::Array(n), Atom::LENGTH) = (&ob.kind, key) {
                    return Ok(Got::Value(Value::from_u32(*n)));
                }
                self.write_lazy(at);
            }
            let here = self.heap.obj(at).shape;
            if let Some((slot, attrs)) = self.heap.shapes.find_quick(here, key) {
                let x = self.heap.obj(at).slot(slot);
                let getter = attrs & attr::ACCESSOR != 0;
                if getter && (key == Atom::CALLER || key == Atom::ARGUMENTS) {
                    if let Some(v) = self.of_running(x, key, v) {
                        return Ok(Got::Value(v));
                    }
                }
                if at == start {
                    let holder = if getter { SELF } else { OWN };
                    site.cache.set(Cache {
                        shape,
                        holder,
                        slot,
                        epoch: 0,
                    });
                } else if !lazy && !self.heap.shapes.get(shape).own {
                    let slot = if getter { slot | GETTER } else { slot };
                    site.cache.set(Cache {
                        shape,
                        holder: at.0,
                        slot,
                        epoch: self.heap.shapes.epoch,
                    });
                }
                return Ok(if getter {
                    self.getter_of(x)
                } else {
                    Got::Value(x)
                });
            }
            at = self.heap.shapes.proto(here);
            if at.is_none() {
                if asks {
                    return self.lookup(start, key, v).map(Got::Value);
                }
                if !lazy && !self.heap.shapes.get(shape).own {
                    site.cache.set(Cache {
                        shape,
                        holder: 0,
                        slot: MISSING,
                        epoch: self.heap.shapes.epoch,
                    });
                }
                return Ok(Got::Value(Value::UNDEFINED));
            }
        }
    }
    fn getter_of(&self, pair: Value) -> Got {
        let get = self.pair_of(pair).0;
        if get.is_undefined() {
            Got::Value(Value::UNDEFINED)
        } else {
            Got::Getter(get)
        }
    }

    /// Assigns by calling the setter of a pair.
    fn assign_by(
        &mut self,
        pair: Value,
        target: Value,
        v: Value,
        site: &Site,
        strict: bool,
    ) -> Res<()> {
        let set = self.pair_of(pair).1;
        if set.is_undefined() {
            return self.set_v(target, site.key, v, strict);
        }
        self.call(set, target, &[v]).map(|_| ())
    }

    /// Assigns to a property and remembers for `site` how.
    #[inline(never)]
    pub(crate) fn put_cached(
        &mut self,
        target: Value,
        v: Value,
        site: &Site,
        strict: bool,
    ) -> Res<()> {
        let key = site.key;
        let Some(o) = target.as_object() else {
            return self.set_v(target, key, v, strict);
        };
        let ob = self.heap.obj(o);
        let array = matches!(ob.kind, Kind::Array(_));
        let lazy = key == Atom::LENGTH || key == Atom::NAME || key == Atom::PROTOTYPE;
        if ob.flags & (flag::EXOTIC | flag::LAZY) != 0 && (ob.flags & flag::EXOTIC != 0 || lazy)
            || key.is_index()
            || array && (key == Atom::LENGTH || self.typed_key(key).is_some())
        {
            return self.set_v(target, key, v, strict);
        }
        let shape = ob.shape;
        let c = site.cache.get();
        if c.shape == shape
            && c.slot & (GETTER | ADDS) == GETTER
            && c.epoch == self.heap.shapes.epoch
        {
            // A prototype has an accessor for it.
            let pair = self.heap.obj(Obj(c.holder)).slot(c.slot & !GETTER);
            return self.assign_by(pair, target, v, site, strict);
        }
        if let Some((slot, attrs)) = self.heap.shapes.find_quick(shape, key) {
            if attrs & (attr::ACCESSOR | attr::W) == attr::W {
                self.heap.set_slot(o, slot, v);
                site.cache.set(Cache {
                    shape,
                    holder: OWN,
                    slot,
                    epoch: 0,
                });
                return Ok(());
            }
            return self.set_v(target, key, v, strict);
        }
        if self.heap.obj(o).flags & (flag::PROTOTYPE | flag::LAZY | flag::NOT_EXTENSIBLE) != 0
            || self.heap.shapes.get(shape).own
        {
            return self.set_v(target, key, v, strict);
        }
        let mut at = self.heap.shapes.proto(shape);
        while !at.is_none() {
            let ob = self.heap.obj(at);
            if ob.flags & flag::EXOTIC != 0 || lazy && ob.flags & flag::LAZY != 0 {
                return self.set_v(target, key, v, strict);
            }
            let here = ob.shape;
            match self.heap.shapes.find_quick(here, key) {
                Some((slot, a)) if a & attr::ACCESSOR != 0 && !lazy => {
                    site.cache.set(Cache {
                        shape,
                        holder: at.0,
                        slot: slot | GETTER,
                        epoch: self.heap.shapes.epoch,
                    });
                    let pair = self.heap.obj(at).slot(slot);
                    return self.assign_by(pair, target, v, site, strict);
                }
                Some((_, a)) if a & (attr::ACCESSOR | attr::W) != attr::W => {
                    return self.set_v(target, key, v, strict);
                }
                _ => {}
            }
            at = self.heap.shapes.proto(here);
        }
        let slot = self.heap.shapes.get(shape).count;
        let to = self.heap.shapes.add(shape, key, attr::ALL);
        self.heap.obj_mut(o).shape = to;
        self.heap.add_slot(o, slot, v);
        if !self.heap.shapes.get(to).own && !lazy {
            site.cache.set(Cache {
                shape,
                holder: to.0,
                slot: ADDS | slot,
                epoch: self.heap.shapes.epoch,
            });
        }
        Ok(())
    }

    /// Defines a property of a literal.
    pub(crate) fn init_field(&mut self, o: Obj, site: &Site, v: Value) -> Res<()> {
        self.create_data_or_throw(o, site.key, v)
    }

    #[inline(never)]
    /// The same for an instruction that does nothing but this.
    pub(crate) fn read_elem(&mut self, v: Value, key: Value) -> Res<Value> {
        // An object would be made a string twice.
        self.reads = !key.is_object();
        let r = self.get_elem(v, key);
        self.reads = false;
        r
    }
    pub(crate) fn get_elem(&mut self, v: Value, key: Value) -> Res<Value> {
        if let Some(i) = key.as_index() {
            if let Some(o) = v.as_object() {
                let key = self.index_key(i.into());
                return self.lookup(o, key, v);
            }
            if let Some(s) = v.as_string() {
                let at = i as usize;
                if at < self.heap.str_len(s) {
                    return Ok(self.heap.raw_substring(s, at, at + 1).into());
                }
            }
        }
        if v.is_nullish() {
            let what = if v.is_null() { "null" } else { "undefined" };
            let shown = if key.is_object() {
                "an object".into()
            } else {
                self.show(key)
            };
            return Err(self.type_error(&format!(
                "Cannot read properties of {what} (reading {shown})"
            )));
        }
        if let Some(o) = v.as_object() {
            let key = self.read_key(o, key, false)?;
            if key.is_none() {
                return Ok(Value::UNDEFINED);
            }
            return self.lookup(o, key, v);
        }
        let key = self.to_key(key)?;
        self.get_v(v, key)
    }
    #[inline(never)]
    pub(crate) fn put_elem(
        &mut self,
        target: Value,
        key: Value,
        v: Value,
        strict: bool,
    ) -> Res<()> {
        if let (Some(o), Some(i)) = (target.as_object(), key.as_index()) {
            if let Kind::Array(n) = self.heap.obj(o).kind {
                let done = if i == n {
                    builtins::array::fast_push(self, o, v).is_some()
                } else {
                    builtins::array::fast_fill(self, o, i, v)
                };
                if done {
                    return Ok(());
                }
            }
        }
        if target.is_nullish() {
            let what = if target.is_null() {
                "null"
            } else {
                "undefined"
            };
            let shown = if key.is_object() {
                "an object".into()
            } else {
                self.show(key)
            };
            return Err(self.type_error(&format!(
                "Cannot set properties of {what} (setting {shown})"
            )));
        }
        let key = self.to_key(key)?;
        self.set_v(target, key, v, strict)
    }
    pub(crate) fn delete_key(&mut self, v: Value, key: Atom, strict: bool) -> Res<bool> {
        let o = self.to_object(v)?;
        if strict {
            self.delete_or_throw(o, key)?;
            return Ok(true);
        }
        self.delete(o, key)
    }
    pub(crate) fn delete_elem(&mut self, v: Value, key: Value, strict: bool) -> Res<bool> {
        if v.is_nullish() {
            self.to_object(v)?;
        }
        let key = self.to_key(key)?;
        self.delete_key(v, key, strict)
    }
    pub(crate) fn delete_name(&mut self, key: Atom) -> Res<bool> {
        if self.lexicals.contains_key(&key) {
            return Ok(false);
        }
        self.delete(self.global, key)
    }
    pub(crate) fn with_has(&mut self, o: Obj, key: Atom) -> Res<bool> {
        if !self.has(o, key)? {
            return Ok(false);
        }
        let hidden = self.get(o, sym::UNSCOPABLES)?;
        if let Some(h) = hidden.as_object() {
            let v = self.get(h, key)?;
            return Ok(!self.truthy(v));
        }
        Ok(true)
    }

    /// Reads a name from the object behind a `with`. Asking for `@@unscopables`
    /// may have removed it since it was found.
    pub(crate) fn read_with(&mut self, from: Value, key: Atom, strict: bool) -> Res<Value> {
        let Some(o) = from.as_object() else {
            return Ok(Value::UNDEFINED);
        };
        if !self.has(o, key)? {
            return if strict {
                Err(self.not_defined_name(key))
            } else {
                Ok(Value::UNDEFINED)
            };
        }
        self.get(o, key)
    }
    pub(crate) fn write_with(&mut self, to: Value, key: Atom, v: Value, strict: bool) -> Res<()> {
        let Some(o) = to.as_object() else {
            return Ok(());
        };
        if !self.has(o, key)? && strict {
            return Err(self.not_defined_name(key));
        }
        self.set_v(to, key, v, strict)
    }

    // ---- `super` ----

    /// Where `super` looks things up in a method of `home`.
    pub(crate) fn super_base(&mut self, home: Value) -> Res<Value> {
        let base = match home.as_object() {
            Some(h) => self.proto_of(h)?,
            None => None,
        };
        Ok(base.map_or(Value::NULL, Value::object))
    }
    pub(crate) fn get_super(&mut self, this: Value, base: Value, key: Value) -> Res<Value> {
        let Some(base) = base.as_object() else {
            return Err(self.type_error("Cannot read properties of null (reading from 'super')"));
        };
        let key = self.to_key(key)?;
        self.get_with(base, key, this)
    }
    pub(crate) fn put_super(
        &mut self,
        this: Value,
        base: Value,
        key: Value,
        v: Value,
        strict: bool,
    ) -> Res<()> {
        let Some(base) = base.as_object() else {
            return Err(self.type_error("Cannot set properties of null (setting on 'super')"));
        };
        let key = self.to_key(key)?;
        if !self.set_with(base, key, v, this)? && strict {
            return Err(self.refused(this.as_object().unwrap_or(base), key));
        }
        Ok(())
    }
    /// The class whose prototype object `home` is.
    fn class_of(&mut self, home: Value) -> Option<Obj> {
        self.own_data(home.as_object()?, self.ctor_link)?
            .as_object()
    }
    /// What `super()` in a class calls, whether it can be called or not.
    pub(crate) fn super_constructor(&mut self, home: Value) -> Res<Value> {
        let parent = match self.class_of(home) {
            Some(c) => self.proto_of(c)?,
            None => None,
        };
        Ok(parent.map_or(Value::NULL, Value::object))
    }
    pub(crate) fn expect_constructor(&mut self, v: Value) -> Res<()> {
        if self.is_constructor(v) {
            return Ok(());
        }
        let t = self.show(v);
        Err(self.type_error(&format!("Super constructor {t} is not a constructor")))
    }
    /// Gives a new instance what its class `ctor` says it has.
    pub(crate) fn run_fields(&mut self, this: Obj, ctor: Obj) -> Res<()> {
        if let Some(f) = self.own_data(ctor, self.fields_link) {
            self.call(f, this.into(), &[])?;
        }
        Ok(())
    }
    pub(crate) fn init_fields(&mut self, this: Value, home: Value) -> Res<()> {
        match (this.as_object(), self.class_of(home)) {
            (Some(this), Some(c)) => self.run_fields(this, c),
            _ => Ok(()),
        }
    }

    // ---- Global names ----

    #[inline(never)]
    pub(crate) fn get_global(&mut self, site: &Site, must: bool) -> Res<Value> {
        let key = site.key;
        if let Some(&(slot, _)) = self.lexicals.get(&key) {
            let v = self.heap.env(self.lexical_env).get(slot);
            if v.is_empty() {
                return Err(self.too_early(key));
            }
            site.cache.set(Cache {
                shape: ShapeId::NONE,
                holder: LEXICAL,
                slot,
                epoch: 0,
            });
            return Ok(v);
        }
        let g = self.global;
        let shape = self.heap.obj(g).shape;
        if let Some((slot, attrs)) = self.heap.shapes.find_quick(shape, key) {
            let v = self.heap.obj(g).slot(slot);
            if attrs & attr::ACCESSOR == 0 {
                site.cache.set(Cache {
                    shape,
                    holder: OWN,
                    slot,
                    epoch: 0,
                });
                return Ok(v);
            }
        } else if !self.has(g, key)? {
            if must {
                return Err(self.not_defined_name(key));
            }
            return Ok(Value::UNDEFINED);
        }
        self.lookup(g, key, g.into())
    }
    #[inline(never)]
    pub(crate) fn put_global(&mut self, site: &Site, v: Value, strict: bool) -> Res<()> {
        let key = site.key;
        if let Some(&(slot, constant)) = self.lexicals.get(&key) {
            if self.heap.env(self.lexical_env).get(slot).is_empty() {
                return Err(self.too_early(key));
            }
            if constant {
                return Err(self.type_error("Assignment to constant variable."));
            }
            self.heap.env_mut(self.lexical_env).set(slot, v);
            site.cache.set(Cache {
                shape: ShapeId::NONE,
                holder: LEXICAL,
                slot,
                epoch: 0,
            });
            return Ok(());
        }
        let g = self.global;
        let shape = self.heap.obj(g).shape;
        if let Some((slot, attrs)) = self.heap.shapes.find_quick(shape, key) {
            if attrs & (attr::ACCESSOR | attr::W) == attr::W {
                self.heap.set_slot(g, slot, v);
                site.cache.set(Cache {
                    shape,
                    holder: OWN,
                    slot,
                    epoch: 0,
                });
                return Ok(());
            }
        } else if strict && !self.has(g, key)? {
            return Err(self.not_defined_name(key));
        }
        self.set_v(g.into(), key, v, strict)
    }
    pub(crate) fn init_global(&mut self, key: Atom, v: Value) {
        if let Some(&(slot, _)) = self.lexicals.get(&key) {
            self.heap.env_mut(self.lexical_env).set(slot, v);
        }
    }
    /// `CreateGlobalFunctionBinding`
    pub(crate) fn global_func(&mut self, key: Atom, v: Value) -> Res<()> {
        self.declare_global_func(key, v, false)
    }
    pub(crate) fn declare_global_func(&mut self, key: Atom, v: Value, deletable: bool) -> Res<()> {
        let g = self.global;
        let d = match self.get_own(g, key)? {
            Some(p) if !p.configurable() => Desc {
                value: Some(v),
                ..Desc::default()
            },
            _ => Desc::data(
                v,
                if deletable {
                    attr::ALL
                } else {
                    attr::W | attr::E
                },
            ),
        };
        self.define_or_throw(g, key, &d)?;
        self.set(g, key, v)
    }

    // ---- Literals ----

    pub(crate) fn object_of(&mut self, literal: &Literal, first: usize) -> Obj {
        let mut shape = literal.shape.get();
        if shape == ShapeId::NONE {
            shape = self.shape_of(self.intr.object_proto);
            for &key in &literal.keys {
                shape = self.heap.shapes.add(shape, key, attr::ALL);
            }
            literal.shape.set(shape);
        }
        let mut o = Object::new(shape, Kind::PLAIN);
        let values = self.stack.part(first, literal.keys.len());
        self.heap.make_slots(&mut o, values.iter().map(Cell::get));
        self.heap.raw_object(o)
    }
    pub(crate) fn raw_array(&mut self, at: usize, n: usize) -> Obj {
        let shape = self.shape_of(self.intr.array_proto);
        let mut o = Object::list(shape, n as u32);
        self.heap
            .fill(&mut o, self.stack.part(at, n).iter().map(Cell::get));
        self.heap.raw_object(o)
    }
    pub(crate) fn plain_object(&mut self) -> Obj {
        let shape = self.shape_of(self.intr.object_proto);
        self.heap.plain(shape)
    }
    pub(crate) fn raw_array_like(&mut self, elems: &[Value]) -> Obj {
        let shape = self.shape_of(self.intr.array_proto);
        let mut o = Object::list(shape, elems.len() as u32);
        self.heap.fill(&mut o, elems.iter().copied());
        self.heap.raw_object(o)
    }
    #[inline]
    pub(crate) fn raw_array_of(&mut self, elems: Vec<Value>) -> Obj {
        let shape = self.shape_of(self.intr.array_proto);
        let mut o = Object::list(shape, elems.len() as u32);
        self.heap.hold(&mut o, elems);
        self.heap.raw_object(o)
    }
    /// Adds to an array a literal is still making. [`Value::EMPTY`] is a hole.
    pub(crate) fn append(&mut self, o: Obj, v: Value) {
        self.heap.push_elem(o, v);
        if let Kind::Array(n) = &mut self.heap.obj_mut(o).kind {
            *n += 1;
        }
    }
    pub(crate) fn spread(&mut self, to: Obj, v: Value) -> Res<()> {
        if let Some(o) = v.as_object() {
            if self.iterates_plainly(o) {
                if let Some(elems) = self.plain_copy(o)? {
                    for v in elems {
                        self.append(to, v);
                    }
                    return Ok(());
                }
            }
        }
        let mark = self.mark();
        self.iterate(v, |vm, x| {
            vm.append(to, x);
            Ok(())
        })?;
        self.release(mark);
        Ok(())
    }
    pub(crate) fn copy_props(&mut self, to: Value, from: Value, skip: usize, n: usize) -> Res<()> {
        let Some(to) = to.as_object() else {
            return Ok(());
        };
        let mark = self.mark();
        let mut excluded = Vec::with_capacity(n);
        for i in skip..skip + n {
            excluded.push(self.to_key(self.stack.get(i))?);
        }
        self.copy_data_properties(to, from, &excluded)?;
        self.release(mark);
        Ok(())
    }
    pub(crate) fn template_object(&mut self, code: &Code, at: usize) -> Res<Value> {
        let (parts, made) = &code.rare().templates[at];
        if made.get().is_object() {
            return Ok(made.get());
        }
        let mut cooked = Vec::with_capacity(parts.len());
        let mut raw = Vec::with_capacity(parts.len());
        for &(c, r) in parts {
            cooked.push(if c.is_none() {
                Value::UNDEFINED
            } else {
                self.atom_str(c)
            });
            raw.push(self.atom_str(r));
        }
        let cooked = self.new_array(cooked);
        let raw = self.new_array(raw);
        self.set_integrity(raw, true)?;
        self.put_new(cooked, Atom::RAW, raw.into(), 0);
        self.set_integrity(cooked, true)?;
        made.set(cooked.into());
        Ok(cooked.into())
    }
    pub(crate) fn join_strings(&mut self, at: usize, n: usize) -> Res<Value> {
        let mark = self.mark();
        let mut all = self.heap.name(Atom::EMPTY);
        for i in at..at + n {
            let v = self.stack.get(i);
            let s = match v.as_string() {
                Some(s) => s,
                None => self.to_string(v)?,
            };
            all = if i == at {
                s
            } else {
                if self.heap.str_len(all) + self.heap.str_len(s) > MAX_STRING {
                    return Err(self.range_error("Invalid string length"));
                }
                self.heap.raw_concat(all, s)
            };
            self.root(all.into());
        }
        self.release(mark);
        Ok(all.into())
    }

    // ---- Functions and classes ----

    #[inline]
    pub(crate) fn make_closure(&mut self, func: u32, env: Env) -> Obj {
        let info = &self.funcs[func as usize].info;
        let (proto, more) = match (info.is_async, info.is_generator) {
            (false, false) => (
                self.intr.function_proto,
                if info.kind == FuncKind::Normal {
                    flag::CONSTRUCTOR
                } else {
                    0
                },
            ),
            (true, false) => (self.intr.async_function_proto, 0),
            (false, true) => (self.intr.generator_function_proto, 0),
            (true, true) => (self.intr.async_generator_function_proto, 0),
        };
        let shape = self.shape_of(proto);
        let mut o = Object::new(shape, Kind::Closure { func, env });
        o.flags = flag::CALLABLE | flag::LAZY | more;
        self.heap.raw_object(o)
    }
    pub(crate) fn name_func(&mut self, f: Value, key: Value, what: u16) -> Res<()> {
        let key = self.to_key(key)?;
        if let Some(f) = f.as_object() {
            let prefix = match what {
                1 => Some("get"),
                2 => Some("set"),
                _ => None,
            };
            self.set_fn_name(f, key, prefix);
        }
        Ok(())
    }
    pub(crate) fn set_home(&mut self, f: Obj, to: Obj) {
        if let Kind::Closure { func, .. } = self.heap.head(f).kind {
            if self.funcs[func as usize].info.asks_home {
                self.heap.set_home(f, to);
            }
        }
    }
    pub(crate) fn make_class(
        &mut self,
        func: u32,
        env: Env,
        parent: Option<Value>,
    ) -> Res<(Obj, Obj)> {
        let (proto_parent, ctor_parent) = match parent {
            None => (self.intr.object_proto, self.intr.function_proto),
            Some(p) if p.is_null() => (Obj::NONE, self.intr.function_proto),
            Some(p) => {
                let (Some(o), true) = (p.as_object(), self.is_constructor(p)) else {
                    let t = self.show(p);
                    return Err(self.type_error(&format!(
                        "Class extends value {t} is not a constructor or null"
                    )));
                };
                let from = self.get(o, Atom::PROTOTYPE)?;
                match from.as_object() {
                    Some(q) => (q, o),
                    None if from.is_null() => (Obj::NONE, o),
                    None => {
                        let t = self.show(from);
                        return Err(self.type_error(&format!(
                            "Class extends value does not have valid prototype property {t}"
                        )));
                    }
                }
            }
        };
        let proto = self.new_with(proto_parent, Kind::PLAIN);
        let shape = self.shape_of(ctor_parent);
        let mut c = Object::new(shape, Kind::Closure { func, env });
        c.flags = flag::CALLABLE | flag::CONSTRUCTOR | flag::CLASS | flag::LAZY;
        let c = self.heap.object(c);
        self.set_home(c, proto);
        self.write_lazy(c);
        self.put_new(c, Atom::PROTOTYPE, proto.into(), 0);
        self.put_new(proto, Atom::CONSTRUCTOR, c.into(), attr::HIDDEN);
        self.put_new(proto, self.ctor_link, c.into(), 0);
        Ok((c, proto))
    }
    /// `what`: 0 method, 1 getter, 2 setter, plus 4 when enumerable.
    pub(crate) fn init_method(&mut self, what: u8, o: Value, key: Value, f: Value) -> Res<()> {
        let key = self.to_key(key)?;
        let (Some(o), Some(func)) = (o.as_object(), f.as_object()) else {
            return Ok(());
        };
        self.set_home(func, o);
        let mut d = Desc {
            enumerable: Some(what & 4 != 0),
            configurable: Some(true),
            ..Desc::default()
        };
        match what & 3 {
            1 => d.get = Some(f),
            2 => d.set = Some(f),
            _ => {
                d.value = Some(f);
                d.writable = Some(true);
            }
        }
        self.define_or_throw(o, key, &d)
    }
    pub(crate) fn private_name(&mut self, name: Atom) -> Value {
        // What an `accessor` keeps its value under goes by the member's name,
        // which can be a number.
        let text = match name.index() {
            Some(i) => JsStr::Latin1(i.to_string().into_bytes().into()),
            None => self.heap.atoms.string(name).clone(),
        };
        Value::symbol(self.heap.atoms.new_symbol(Some(text), false, true))
    }
    pub(crate) fn add_private(&mut self, kind: u8, o: Value, name: Atom, v: Value) -> Res<()> {
        let Some(o) = o.as_object() else {
            return Ok(());
        };
        if kind == 3 {
            return self.private_add(o, name, v, attr::W);
        }
        if kind == 0 {
            return self.private_add(o, name, v, 0);
        }
        // The two halves of an accessor arrive one after the other.
        let half = u32::from(kind == 2);
        let shape = self.heap.obj(o).shape;
        if let Some((slot, attrs)) = self.heap.shapes.find(shape, name) {
            if let (true, Some(e)) = (
                attrs & attr::ACCESSOR != 0,
                self.heap.obj(o).slot(slot).as_env(),
            ) {
                if self.heap.env(e).get(half).is_undefined() {
                    self.heap.env_mut(e).set(half, v);
                    return Ok(());
                }
            }
        }
        let pair = if kind == 1 {
            self.heap.pair(v, Value::UNDEFINED)
        } else {
            self.heap.pair(Value::UNDEFINED, v)
        };
        self.private_add(o, name, pair, attr::ACCESSOR)
    }

    // ---- Iterating ----

    /// The two values a loop keeps: an iterator and its `next`, or an
    /// ordinary array and the place in it.
    pub(crate) fn open_iterator(&mut self, is_async: bool, v: Value) -> Res<(Value, Value)> {
        let r = if is_async {
            match self.method(v, sym::ASYNC_ITERATOR)? {
                Some(f) => self.iter_from_method(v, f)?,
                None => {
                    let r = self.iter_open(v)?;
                    builtins::iterator::async_from_sync(self, r)?
                }
            }
        } else {
            if let Some(o) = v.as_object() {
                if self.iterates_plainly(o) {
                    return Ok((v, Value::int(0)));
                }
            } else if v.is_string() && self.strings_iterate_plainly() {
                return Ok((v, Value::int(0)));
            }
            self.iter_open(v)?
        };
        // A whole number in the second place means an array or a string; a `next` that is
        // one cannot be called, and neither can this.
        Ok((r.iter, if r.next.is_int() { Value::TRUE } else { r.next }))
    }
    /// One step on; nothing at the end.
    pub(crate) fn next_value(&mut self, it: Value, next: Value) -> Res<Option<Value>> {
        if let (Some(i), Some(s)) = (next.as_int(), it.as_string()) {
            return Ok(self.letter(s, i as usize).map(|(v, _)| self.root(v)));
        }
        let (Some(i), Some(o)) = (next.as_int(), it.as_object()) else {
            return self.iter_step(&IterRec { iter: it, next });
        };
        match self.heap.obj(o).kind {
            Kind::Array(n) if (i as u32) < n => self.get_index(o, i.into()).map(Some),
            _ => Ok(None),
        }
    }
    pub(crate) fn result_value(&mut self, r: Value) -> Res<Option<Value>> {
        let Some(o) = r.as_object() else {
            let t = self.show(r);
            return Err(self.type_error(&format!("Iterator result {t} is not an object")));
        };
        let done = self.get(o, Atom::DONE)?;
        if self.truthy(done) {
            return Ok(None);
        }
        self.get(o, Atom::VALUE).map(Some)
    }
    pub(crate) fn take_rest(&mut self, to: Obj, it: Value, next: Value) -> Res<()> {
        let mut next = next;
        let mark = self.mark();
        while let Some(v) = self.next_value(it, next)? {
            self.append(to, v);
            self.release(mark);
            self.tick()?;
            if let Some(i) = next.as_int() {
                next = Value::int(i + self.units_of(it, v));
            }
        }
        Ok(())
    }
    /// An iterator object for a walk that did without one so far.
    /// How far a step of a plain iteration goes: a string's by the length of
    /// what it gave.
    pub(crate) fn units_of(&self, it: Value, given: Value) -> i32 {
        match given.as_string() {
            Some(s) if it.is_string() => self.heap.str_len(s) as i32,
            _ => 1,
        }
    }
    fn real_iterator(&mut self, target: Value, at: i32) -> Value {
        let it = if target.is_string() {
            builtins::string::new_string_iterator(self, target)
        } else {
            builtins::array::new_array_iterator(self, target, IterKind::ArrayValues)
        };
        if let Some(Kind::Iter(d)) = it.as_object().map(|o| &mut self.heap.obj_mut(o).kind) {
            d.at = at as u64;
        }
        it
    }
    pub(crate) fn close_iterator(&mut self, it: Value, next: Value) -> Res<()> {
        let mut it = it;
        if let Some(i) = next.as_int() {
            let proto = if it.is_string() {
                self.intr.string_iterator_proto
            } else {
                self.intr.array_iterator_proto
            };
            if self.lookup(proto, Atom::RETURN, proto.into())?.is_nullish() {
                return Ok(());
            }
            it = self.real_iterator(it, i);
        }
        if let Some(f) = self.method(it, Atom::RETURN)? {
            let r = self.call(f, it, &[])?;
            if !r.is_object() {
                let t = self.show(r);
                return Err(self.type_error(&format!("Iterator result {t} is not an object")));
            }
        }
        Ok(())
    }

    /// One step of `yield*`. The registers from `rec`: iterator, `next`, what
    /// was received, how, and the result.
    pub(crate) fn delegate(&mut self, rec: usize) -> Res<Value> {
        let mut it = self.stack.get(rec);
        if let Some(i) = self.stack.get(rec + 1).as_int() {
            let next = if it.is_string() {
                self.intr.string_iterator_next
            } else {
                self.intr.array_iterator_next
            };
            it = self.real_iterator(it, i);
            self.stack.set(rec, it);
            self.stack.set(rec + 1, next.into());
        }
        let received = self.stack.get(rec + 2);
        match self.stack.get(rec + 3).as_int() {
            Some(1) => {
                if let Some(f) = self.method(it, Atom::THROW)? {
                    return self.call(f, it, &[received]);
                }
                let is_async = self
                    .frames
                    .last()
                    .is_some_and(|f| self.funcs[f.func as usize].info.is_async);
                if is_async {
                    if let Some(f) = self.method(it, Atom::RETURN)? {
                        self.stack.set(rec + 3, Value::int(3));
                        return self.call(f, it, &[]);
                    }
                } else {
                    self.close_iterator(it, Value::UNDEFINED)?;
                }
                Err(self.type_error("The iterator does not provide a 'throw' method"))
            }
            Some(2) => match self.method(it, Atom::RETURN)? {
                Some(f) => self.call(f, it, &[received]),
                None => {
                    self.stack.set(rec + 3, Value::int(4));
                    Ok(received)
                }
            },
            _ => self.call(self.stack.get(rec + 1), it, &[received]),
        }
    }
    /// Whether the inner iterator has finished; its value is then in
    /// `rec + 2`.
    pub(crate) fn delegate_done(&mut self, rec: usize) -> Res<bool> {
        let r = self.stack.get(rec + 4);
        match self.stack.get(rec + 3).as_int() {
            Some(3) => {
                return Err(self.type_error("The iterator does not provide a 'throw' method"))
            }
            Some(4) => {
                self.stack.set(rec + 2, r);
                self.stack.set(rec + 3, Value::int(2));
                return Ok(true);
            }
            _ => {}
        }
        let Some(o) = r.as_object() else {
            let t = self.show(r);
            return Err(self.type_error(&format!("Iterator result {t} is not an object")));
        };
        let done = self.get(o, Atom::DONE)?;
        if !self.truthy(done) {
            return Ok(false);
        }
        let v = self.get(o, Atom::VALUE)?;
        self.stack.set(rec + 2, v);
        Ok(true)
    }

    /// Whether an own property would stop a script from declaring a global
    /// function with this name.
    pub(crate) fn may_declare_func(&mut self, key: Atom) -> Res<bool> {
        let g = self.global;
        match self.get_own(g, key)? {
            None => self.is_extensible(g),
            Some(p) => Ok(p.configurable() || !p.is_accessor() && p.writable() && p.enumerable()),
        }
    }
    pub(crate) fn has_own_global(&mut self, key: Atom) -> Res<bool> {
        Ok(matches!(self.own(self.global, key)?, Own::Here(_)))
    }
}

fn arith_numbers(op: Arith, x: f64, y: f64) -> Value {
    let (i, j) = match op {
        Arith::Sub => return Value::num(x - y),
        Arith::Mul => return Value::num(x * y),
        Arith::Div => return Value::num(x / y),
        Arith::Mod => return Value::num(remainder(x, y)),
        Arith::Exp => return Value::num(number::pow(x, y)),
        _ => (number::to_int32(x), number::to_int32(y)),
    };
    match op {
        Arith::And => Value::int(i & j),
        Arith::Or => Value::int(i | j),
        Arith::Xor => Value::int(i ^ j),
        Arith::Shl => Value::int(i.wrapping_shl(j as u32)),
        Arith::Shr => Value::int(i.wrapping_shr(j as u32)),
        _ => Value::from_u32((i as u32).wrapping_shr(j as u32)),
    }
}
