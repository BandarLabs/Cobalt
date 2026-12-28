//! Decorators: functions that see the parts of a class while it is made and
//! may replace them.
//!
//! The compiler evaluates the decorators where they stand and hands them, with
//! the elements they belong to, to a record. The record calls them once the
//! class is complete, and keeps what they gave back for when fields are
//! initialised.

use crate::atom::{sym, Atom};
use crate::data::{HostData, Kind};
use crate::heap::Marker;
use crate::shape::attr;
use crate::value::{Obj, Res, Value};
use crate::vm::{Call, Desc, Vm};
use std::any::Any;

/// What an instruction asks of the record.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum Step {
    /// Starts a record, with the name of the class in `at`.
    Start,
    /// A decorator of the class: the function in `at`, its `this` after it.
    OfClass,
    /// A decorator of the element that comes next.
    OfElement,
    /// The element: its key in `at`, then its function or getter, then its
    /// setter. `n` says what it is; see [`element_word`].
    Element,
    /// Calls the decorators of all elements. The class is in `at`, its
    /// prototype after it; `n` tells whether it extends something.
    Elements,
    /// The function (`n` even) or setter (`n` odd) of element `n / 2`.
    Replacement,
    /// Calls the decorators of the class in `at` and puts what is the class
    /// from now on into register `n`.
    Class,
    /// Runs what decorators of methods want done with a new instance (`n` is
    /// 0) or the class (`n` is 1), which is in `at`.
    Methods,
    /// Lets decorators change the first value of field `n`. `at` has the
    /// object, the value comes after it.
    Value,
    /// Runs what the decorators of field `n` want done after it is there.
    AfterValue,
    /// Runs what the decorators of the class want done with it in the end.
    End,
    /// Turns the private name in `at` into a getter and, after it, a setter
    /// for what an object has under that name. Needs no record.
    Accessor,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum ElementKind {
    Method,
    Getter,
    Setter,
    Field,
    Accessor,
}
/// The `n` of [`Step::Element`].
pub fn element_word(kind: ElementKind, is_static: bool, is_private: bool) -> u16 {
    kind as u16 | u16::from(is_static) << 3 | u16::from(is_private) << 4
}

struct Element {
    kind: ElementKind,
    is_static: bool,
    is_private: bool,
    key: Value,
    /// The function or getter, and the setter.
    parts: [Value; 2],
    decorators: Vec<Decorator>,
    /// What changes the first value, in the order to run.
    first: Vec<Value>,
    /// What runs once a field is there.
    after: Vec<Value>,
}
#[derive(Clone, Copy)]
struct Decorator {
    run: Value,
    this: Value,
}

struct Record {
    name: Value,
    class: Vec<Decorator>,
    waiting: Vec<Decorator>,
    elements: Vec<Element>,
    /// What methods want done with an instance, and with the class.
    methods: [Vec<Value>; 2],
    /// What `addInitializer` was given by the decorator that runs now.
    added: Vec<Value>,
    /// Counts decorators, so that `addInitializer` knows when its own is over.
    turn: u32,
    at_end: Vec<Value>,
    metadata: Value,
}
impl HostData for Record {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        let all = |m: &mut Marker, list: &[Decorator]| {
            for d in list {
                m.values(&[d.run, d.this]);
            }
        };
        m.values(&[self.name, self.metadata]);
        all(m, &self.class);
        all(m, &self.waiting);
        for e in &self.elements {
            m.value(e.key);
            m.values(&e.parts);
            all(m, &e.decorators);
            m.values(&e.first);
            m.values(&e.after);
        }
        m.values(&self.methods[0]);
        m.values(&self.methods[1]);
        m.values(&self.added);
        m.values(&self.at_end);
    }
}

/// What a decorator is told about.
#[derive(Clone, Copy)]
enum Subject {
    Class,
    Element(usize),
}

impl Vm {
    /// Does one step. `r` has the registers from `at` on, as many as the step
    /// reads, and takes what it gives back.
    #[cold]
    #[inline(never)]
    pub(crate) fn decorate(
        &mut self,
        step: Step,
        rec: &mut Value,
        r: &mut [Value; 3],
        n: u16,
    ) -> Res<()> {
        let n = usize::from(n);
        match step {
            Step::Start => {
                let record = Record {
                    name: if r[0].is_string() {
                        r[0]
                    } else {
                        self.new_str("")
                    },
                    class: Vec::new(),
                    waiting: Vec::new(),
                    elements: Vec::new(),
                    methods: [Vec::new(), Vec::new()],
                    added: Vec::new(),
                    turn: 0,
                    at_end: Vec::new(),
                    metadata: Value::UNDEFINED,
                };
                self.root(record.name);
                *rec = self.new_with(Obj::NONE, Kind::host(record)).into();
            }
            Step::OfClass | Step::OfElement => {
                let d = Decorator {
                    run: r[0],
                    this: r[1],
                };
                if !self.is_callable(d.run) {
                    let t = self.show(d.run);
                    return Err(self.type_error(&format!("The decorator {t} is not a function")));
                }
                self.heap.note(16);
                if let Some(record) = self.host_data_mut::<Record>(*rec) {
                    if step == Step::OfClass {
                        record.class.push(d);
                    } else {
                        record.waiting.push(d);
                    }
                }
            }
            Step::Element => {
                self.heap.note(100);
                if let Some(record) = self.host_data_mut::<Record>(*rec) {
                    let kind = match n & 7 {
                        0 => ElementKind::Method,
                        1 => ElementKind::Getter,
                        2 => ElementKind::Setter,
                        3 => ElementKind::Field,
                        _ => ElementKind::Accessor,
                    };
                    let decorators = std::mem::take(&mut record.waiting);
                    record.elements.push(Element {
                        kind,
                        is_static: n & 8 != 0,
                        is_private: n & 16 != 0,
                        key: r[0],
                        parts: [r[1], r[2]],
                        decorators,
                        first: Vec::new(),
                        after: Vec::new(),
                    });
                }
            }
            Step::Elements => self.decorate_elements(*rec, r[0], r[1], n != 0)?,
            Step::Replacement => {
                if let Some(e) = self.element(*rec, n / 2) {
                    r[0] = e.parts[n % 2];
                }
            }
            Step::Class => r[0] = self.decorate_class(*rec, r[0])?,
            Step::Methods => {
                let list = self.host_data::<Record>(*rec).map(|r| r.methods[n].clone());
                self.run_each(&list.unwrap_or_default(), r[0])?;
            }
            Step::Value => {
                let list = self.element(*rec, n).map(|e| e.first.clone());
                for f in list.unwrap_or_default() {
                    r[1] = self.call(f, r[0], &[r[1]])?;
                    self.root(r[1]);
                }
            }
            Step::AfterValue => {
                let list = self.element(*rec, n).map(|e| e.after.clone());
                self.run_each(&list.unwrap_or_default(), r[0])?;
            }
            Step::End => {
                let list = self.host_data::<Record>(*rec).map(|r| r.at_end.clone());
                self.run_each(&list.unwrap_or_default(), r[0])?;
            }
            Step::Accessor => {
                let get = self.register(Atom::EMPTY, 0, stored_get);
                let get = self.new_closure(get, vec![r[0]]);
                self.root(get.into());
                let set = self.register(Atom::EMPTY, 1, stored_set);
                let set = self.new_closure(set, vec![r[0]]);
                (r[0], r[1]) = (get.into(), set.into());
            }
        }
        Ok(())
    }
    fn element(&self, rec: Value, i: usize) -> Option<&Element> {
        self.host_data::<Record>(rec)?.elements.get(i)
    }
    fn run_each(&mut self, list: &[Value], this: Value) -> Res<()> {
        for &f in list {
            self.call(f, this, &[])?;
        }
        Ok(())
    }

    fn decorate_elements(
        &mut self,
        rec: Value,
        class: Value,
        proto: Value,
        extends: bool,
    ) -> Res<()> {
        let (Some(class), Some(proto)) = (class.as_object(), proto.as_object()) else {
            return Ok(());
        };
        // Every class has metadata of its own that inherits its parent's.
        let mut above = Obj::NONE;
        if extends {
            if let Some(parent) = self.proto_of(class)? {
                above = self
                    .get(parent, sym::METADATA)?
                    .as_object()
                    .unwrap_or(Obj::NONE);
            }
        }
        let metadata = self.new_with(above, Kind::PLAIN);
        let Some(record) = self.host_data_mut::<Record>(rec) else {
            return Ok(());
        };
        record.metadata = metadata.into();
        let elements = record.elements.iter().enumerate();
        let mut order: Vec<(bool, bool, usize)> = elements
            .map(|(i, e)| (e.kind == ElementKind::Field, !e.is_static, i))
            .collect();
        order.sort_unstable();
        for (_, instance, i) in order {
            let home = if instance { proto } else { class };
            self.decorate_element(rec, i, home)?;
        }
        Ok(())
    }

    fn decorate_element(&mut self, rec: Value, i: usize, home: Obj) -> Res<()> {
        let Some(e) = self.element(rec, i) else {
            return Ok(());
        };
        let (kind, is_static, is_private, key) = (e.kind, e.is_static, e.is_private, e.key);
        let before = e.parts;
        let decorators = e.decorators.clone();
        // The one that stands closest is the first.
        for d in decorators.iter().rev() {
            let mark = self.mark();
            let parts = self.element(rec, i).map_or(before, |e| e.parts);
            let value = match kind {
                ElementKind::Field => Value::UNDEFINED,
                ElementKind::Accessor => {
                    let o = self.new_object();
                    self.root(o.into());
                    self.put_new(o, Atom::GET, parts[0], attr::ALL);
                    self.put_new(o, Atom::SET, parts[1], attr::ALL);
                    o.into()
                }
                _ => parts[0],
            };
            let (got, added) = self.call_decorator(rec, *d, value, Subject::Element(i))?;
            let (mut parts, mut first) = (parts, Value::UNDEFINED);
            match kind {
                _ if got.is_undefined() => {}
                ElementKind::Accessor => {
                    let Some(o) = got.as_object() else {
                        return Err(self.type_error(
                            "A decorator of an accessor has to give an object or undefined",
                        ));
                    };
                    let init = self.intern("init");
                    let [get, set] = &mut parts;
                    for (key, to) in [(Atom::GET, get), (Atom::SET, set), (init, &mut first)] {
                        let f = self.get(o, key)?;
                        self.root(f);
                        if !f.is_undefined() {
                            *to = self.expect_function(f)?;
                        }
                    }
                }
                ElementKind::Field => first = self.expect_function(got)?,
                _ => parts[0] = self.expect_function(got)?,
            }
            if let Some(record) = self.host_data_mut::<Record>(rec) {
                let e = &mut record.elements[i];
                e.parts = parts;
                if !first.is_undefined() {
                    // The outermost decorator changes the value first.
                    e.first.insert(0, first);
                }
                if matches!(kind, ElementKind::Field | ElementKind::Accessor) {
                    e.after.extend(added);
                } else {
                    record.methods[usize::from(is_static)].extend(added);
                }
            }
            self.release(mark);
        }
        let parts = self.element(rec, i).map_or(before, |e| e.parts);
        if is_private || kind == ElementKind::Field || parts == before {
            return Ok(());
        }
        let mut desc = Desc {
            enumerable: Some(false),
            configurable: Some(true),
            ..Desc::default()
        };
        match kind {
            ElementKind::Getter => desc.get = Some(parts[0]),
            ElementKind::Setter => desc.set = Some(parts[0]),
            ElementKind::Accessor => (desc.get, desc.set) = (Some(parts[0]), Some(parts[1])),
            _ => {
                desc.value = Some(parts[0]);
                desc.writable = Some(true);
            }
        }
        let key = self.to_key(key)?;
        self.define_or_throw(home, key, &desc)
    }

    fn decorate_class(&mut self, rec: Value, class: Value) -> Res<Value> {
        let mut now = class;
        let Some(record) = self.host_data::<Record>(rec) else {
            return Ok(now);
        };
        let metadata = record.metadata;
        for d in record.class.clone().iter().rev() {
            let (got, added) = self.call_decorator(rec, *d, now, Subject::Class)?;
            if !got.is_undefined() {
                now = self.expect_function(got)?;
                self.root(now);
            }
            if let Some(record) = self.host_data_mut::<Record>(rec) {
                record.at_end.extend(added);
            }
        }
        if let Some(o) = now.as_object() {
            let desc = Desc::data(metadata, attr::HIDDEN);
            self.define_or_throw(o, sym::METADATA, &desc)?;
        }
        Ok(now)
    }

    fn expect_function(&mut self, v: Value) -> Res<Value> {
        if self.is_callable(v) {
            return Ok(v);
        }
        let t = self.show(v);
        Err(self.type_error(&format!("A decorator gave {t}, which is not a function")))
    }

    /// Gives what the decorator returned and what it added to be run later.
    fn call_decorator(
        &mut self,
        rec: Value,
        d: Decorator,
        value: Value,
        what: Subject,
    ) -> Res<(Value, Vec<Value>)> {
        let context = self.new_object();
        self.root(context.into());
        let Some(record) = self.host_data::<Record>(rec) else {
            return Ok((Value::UNDEFINED, Vec::new()));
        };
        let (turn, metadata) = (record.turn, record.metadata);
        let mut name = record.name;
        let mut kind = "class";
        if let Subject::Element(i) = what {
            let e = &record.elements[i];
            let (is_static, is_private, key) = (e.is_static, e.is_private, e.key);
            kind = match e.kind {
                ElementKind::Method => "method",
                ElementKind::Getter => "getter",
                ElementKind::Setter => "setter",
                ElementKind::Field => "field",
                ElementKind::Accessor => "accessor",
            };
            let reads = e.kind != ElementKind::Setter;
            let writes = !matches!(e.kind, ElementKind::Method | ElementKind::Getter);
            let key = self.to_key(key)?;
            name = match key {
                _ if is_private => {
                    let text = self.heap.atoms.text(key);
                    self.new_str(&text)
                }
                _ if key.is_symbol() => Value::symbol(key),
                _ => self.heap.name(key).into(),
            };
            self.root(name);
            let looked_up = if is_private { Value::symbol(key) } else { name };
            let access = self.new_object();
            self.root(access.into());
            for (key_of, length, run, wanted) in [
                (Atom::GET, 1, access_get as crate::vm::NativeFn, reads),
                (Atom::SET, 2, access_set, writes),
                (Atom::HAS, 1, access_has, true),
            ] {
                if wanted {
                    let id = self.register(key_of, length, run);
                    let f = self.new_closure(id, vec![looked_up, is_private.into()]);
                    self.put_new(access, key_of, f.into(), attr::ALL);
                }
            }
            let of_class = self.intern("static");
            self.put_new(context, of_class, is_static.into(), attr::ALL);
            let private = self.intern("private");
            self.put_new(context, private, is_private.into(), attr::ALL);
            let key = self.intern("access");
            self.put_new(context, key, access.into(), attr::ALL);
        }
        let kind = self.new_str(kind);
        let key = self.intern("kind");
        self.put_new(context, key, kind, attr::ALL);
        self.put_new(context, Atom::NAME, name, attr::ALL);
        let key = self.intern("addInitializer");
        let add = self.register(key, 1, add_initializer);
        let add = self.new_closure(add, vec![rec, Value::from_usize(turn as usize)]);
        self.put_new(context, key, add.into(), attr::ALL);
        let key = self.intern("metadata");
        self.put_new(context, key, metadata, attr::ALL);

        let got = self.call(d.run, d.this, &[value, context.into()]);
        let mut added = Vec::new();
        if let Some(record) = self.host_data_mut::<Record>(rec) {
            record.turn += 1;
            added = std::mem::take(&mut record.added);
        }
        let got = got?;
        self.root(got);
        for &f in &added {
            self.root(f);
        }
        Ok((got, added))
    }
}

fn add_initializer(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (rec, turn) = (vm.captured(c, 0), vm.captured(c, 1));
    let f = c.arg(vm, 0);
    let now = vm.host_data::<Record>(rec).map(|r| r.turn);
    if now.map(f64::from) != turn.as_num() {
        return Err(vm.type_error("addInitializer is only for while the decorator runs"));
    }
    if !vm.is_callable(f) {
        return Err(vm.type_error("addInitializer takes a function"));
    }
    if let Some(r) = vm.host_data_mut::<Record>(rec) {
        r.added.push(f);
    }
    Ok(Value::UNDEFINED)
}

/// The object, key, and whether the key is private.
fn access(vm: &mut Vm, c: &Call) -> Res<(Obj, Atom, bool)> {
    let (key, private) = (vm.captured(c, 0), vm.captured(c, 1));
    let Some(o) = c.arg(vm, 0).as_object() else {
        return Err(vm.type_error("Only an object has the elements of a class"));
    };
    let key = vm.to_key(key)?;
    Ok((o, key, private == Value::TRUE))
}
fn access_get(vm: &mut Vm, c: &Call) -> Res<Value> {
    match access(vm, c)? {
        (o, key, true) => vm.private_get(o.into(), key),
        (o, key, false) => vm.get(o, key),
    }
}
fn access_set(vm: &mut Vm, c: &Call) -> Res<Value> {
    let v = c.arg(vm, 1);
    match access(vm, c)? {
        (o, key, true) => vm.private_set(o.into(), key, v)?,
        (o, key, false) => vm.set(o, key, v)?,
    }
    Ok(Value::UNDEFINED)
}
fn access_has(vm: &mut Vm, c: &Call) -> Res<Value> {
    Ok(match access(vm, c)? {
        (o, key, true) => vm.private_has(o, key).into(),
        (o, key, false) => vm.has(o, key)?.into(),
    })
}

fn stored_get(vm: &mut Vm, c: &Call) -> Res<Value> {
    let name = vm.captured(c, 0).as_symbol().unwrap_or(Atom::NONE);
    vm.private_get(c.this, name)
}
fn stored_set(vm: &mut Vm, c: &Call) -> Res<Value> {
    let name = vm.captured(c, 0).as_symbol().unwrap_or(Atom::NONE);
    let v = c.arg(vm, 0);
    vm.private_set(c.this, name, v)?;
    Ok(Value::UNDEFINED)
}

#[cfg(test)]
mod tests {
    use crate::{Limits, Vm};

    fn run(text: &str) -> String {
        let mut vm = Vm::new(Limits::default());
        let got = vm.eval_script(text, "test");
        vm.collect_garbage();
        match got {
            Ok(v) => vm.describe(v),
            Err(t) => vm.describe(t.value()),
        }
    }

    #[test]
    fn decorators_are_evaluated_in_order_and_called_from_the_inside_out() {
        let text = "
            const log = [];
            const d = name => (log.push('eval ' + name), (value, context) => {
                log.push(`${name} ${context.kind} ${String(context.name)}`);
            });
            @d('a') @d('b') class C extends (log.push('extends'), Object) {
                @d('c') x;
                @d('d') @d('e') [(log.push('key'), 'm')]() {}
                @d('f') static #p() {}
                @d('g') static y;
            }
            log.join('; ')";
        assert_eq!(
            run(text),
            "eval a; eval b; extends; eval c; eval d; eval e; key; eval f; eval g; \
             f method #p; e method m; d method m; g field y; c field x; b class C; a class C"
        );
    }
    #[test]
    fn decorators_replace_methods_getters_setters_and_private_methods() {
        let text = "
            const twice = f => function (...a) { return 2 * f.apply(this, a) };
            const half = f => function (v) { f.call(this, v / 2) };
            class C {
                v = 1;
                @twice m(n) { return n + this.v }
                @twice get g() { return this.v }
                @half set g(v) { this.v = v }
                @twice static s() { return 4 }
                @twice #p() { return 5 }
                @twice static #q() { return 6 }
                p() { return this.#p() }
                static q() { return C.#q() }
            }
            const c = new C, d = Object.getOwnPropertyDescriptor(C.prototype, 'm');
            const out = [c.m(2), c.g, C.s(), c.p(), C.q(), d.enumerable, d.writable];
            c.g = 10;
            out.push(c.v);
            out.join()";
        assert_eq!(run(text), "6,2,8,10,12,false,true,5");
    }
    #[test]
    fn decorators_of_fields_change_the_first_value_from_the_outside_in() {
        let text = "
            const add = s => (value, context) => v => v + s + typeof value;
            class C {
                @add('a') @add('b') x = 'x';
                @add('c') static ['y'] = 'y';
                @add('d') #z = 'z';
                @add('e') u;
                z() { return this.#z }
            }
            const c = new C;
            [c.x, C.y, c.z(), c.u].join()";
        assert_eq!(
            run(text),
            "xaundefinedbundefined,ycundefined,zdundefined,undefinedeundefined"
        );
    }
    #[test]
    fn accessor_fields_are_getters_and_setters_over_a_hidden_value() {
        let text = "
            const spy = ({ get, set }, { name }) => ({
                get() { return name + get.call(this) },
                set(v) { set.call(this, v * 2) },
                init(v) { return v + 1 },
            });
            class C {
                accessor a = 1;
                static accessor b = 2;
                accessor #c = 3;
                @spy accessor d = 4;
                @spy accessor #e = 5;
                accessor ['f'] = () => {};
                accessor;
                c() { this.#c++; this.#e = 7; return this.#c + this.#e }
            }
            const c = new C, out = [c.a, C.b, c.c(), c.d, c.f.name, Object.keys(c)];
            c.a = 9; c.d = 8;
            const { get, set } = Object.getOwnPropertyDescriptor(C.prototype, 'a');
            out.push(c.a, c.d, get.name, set.name, 'd' in C.prototype);
            try { get.call({}) } catch (e) { out.push(e.name) }
            out.join()";
        assert_eq!(
            run(text),
            "1,2,4#e14,d5,f,accessor,9,d16,get a,set a,true,TypeError"
        );
    }
    #[test]
    fn a_class_decorator_can_put_another_class_in_its_place() {
        let text = "
            const log = [];
            const wrap = (C, { name, addInitializer }) => {
                addInitializer(function () { log.push(this === C, this.own) });
                return class extends C { more = name };
            };
            @wrap class D {
                static own = D.name;
                static self() { return D }
                x = 1;
            }
            const d = new D;
            log.push(d.x, d.more, D.self() === D, Object.keys(D));
            log.join()";
        // The name is what the text gives the new class, which has none.
        assert_eq!(run(text), "false,,1,D,true,own");
    }
    #[test]
    fn initializers_run_when_their_element_is_ready_and_not_later() {
        let text = "
            const log = [];
            let kept;
            const note = (v, { kind, name, addInitializer }) => {
                kept = addInitializer;
                addInitializer(function () { log.push(kind, 'x' in this) });
            };
            class C {
                @note x = log.push('x is worked out');
                @note m() {}
                @note static s() {}
                static { log.push('static') }
            }
            new C;
            try { kept(() => {}) } catch (e) { log.push(e.name) }
            log.join()";
        assert_eq!(
            run(text),
            "method,false,static,method,false,x is worked out,field,true,TypeError"
        );
    }
    #[test]
    fn a_decorator_is_told_how_to_reach_an_element_and_shares_metadata() {
        let text = "
            const reach = {};
            const keep = (v, c) => {
                reach[c.name] = c.access;
                c.metadata[c.name] = [c.static, c.private].join('/');
            };
            class A { @keep a = 1; @keep #b = 2; @keep static c() { return 3 } }
            class B extends A { @keep d = 4 }
            const a = new A, out = [];
            out.push(reach.a.get(a), reach['#b'].get(a), reach.c.get(A)());
            reach.a.set(a, 5); reach['#b'].set(a, 6);
            out.push(a.a, reach['#b'].get(a), reach['#b'].has({}), reach.a.has(a), reach.c.set);
            const m = B[Symbol.metadata];
            out.push(m.d, m.a, Object.keys(m), A[Symbol.metadata]['#b']);
            out.join()";
        assert_eq!(
            run(text),
            "1,2,3,5,6,false,true,,false/false,false/false,d,false/true"
        );
    }
    #[test]
    fn decorators_are_refused_where_they_make_no_sense() {
        for text in [
            "class C { @d constructor() {} }",
            "class C { @d static {} }",
            "@d function f() {}",
            "@d().e class C {}",
            "@d[0] class C {}",
            "if (1) @d class C {}",
            "class C { accessor m() {} }",
            "class C { accessor #a; #a }",
            "class C { #a() {} accessor #a }",
            "function d() {} @d; 1",
        ] {
            assert!(
                run(text).starts_with("SyntaxError"),
                "{text}: {}",
                run(text)
            );
        }
        for text in [
            "@1 class C {}".replace('1', "(1)"),
            "@(() => 1) class C {}".into(),
            "class C { @(() => ({ get: 1 })) accessor x }".into(),
            "class C { @(() => null) x }".into(),
        ] {
            assert!(
                run(&text).starts_with("TypeError"),
                "{text}: {}",
                run(&text)
            );
        }
    }
    #[test]
    fn a_decorator_is_called_on_the_object_it_was_taken_from() {
        let text = "
            const log = [];
            const o = { name: 'o', d() { log.push(this && this.name) } };
            (function () {
                'use strict';
                const free = function () { log.push(this) };
                @o.d @(o.d) @free class C {}
                (@o.d class {});
            })();
            log.join()";
        assert_eq!(run(text), ",o,o,o");
    }
}
