//! What a page says a passing is about, as a set of words that scripts may
//! still change while it goes on.

use crate::conv;
use crate::idl::{illegal_this, need, new_object, op, ro, Interface, INTERFACE};
use crate::internals::on_set;
use kobo_js::atom::sym;
use kobo_js::data::HostData;
use kobo_js::shape::attr;
use kobo_js::{Call, Marker, Obj, Res, Value, Vm};
use std::any::Any;

/// The script's own kind of set stands behind it, so that going through it
/// follows every change as the language has it.
struct Types(Obj);
impl HostData for Types {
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
pub static TYPE_SET: Interface = Interface {
    name: "ViewTransitionTypeSet",
    attrs: &[ro("size", |vm, c| {
        let set = this(vm, c)?;
        let size = vm.intern("size");
        vm.get(set, size)
    })],
    methods: &[
        op("add", 1, |vm, c| {
            with_word(vm, c, "add")?;
            Ok(c.this)
        }),
        op("delete", 1, |vm, c| with_word(vm, c, "delete")),
        op("has", 1, |vm, c| with_word(vm, c, "has")),
        op("clear", 0, |vm, c| whole(vm, c, "clear")),
        op("entries", 0, |vm, c| whole(vm, c, "entries")),
        op("values", 0, |vm, c| whole(vm, c, "values")),
        op("forEach", 1, for_each),
    ],
    later: Some(|vm, _, proto| {
        // `keys` and the iterator are the very function `values` is.
        let key = vm.intern("values");
        if let Ok(f) = vm.get(proto, key) {
            let keys = vm.intern("keys");
            vm.put_new(proto, keys, f, attr::ALL);
            vm.put_new(proto, sym::ITERATOR, f, attr::HIDDEN);
        }
    }),
    ..INTERFACE
};
fn this(vm: &mut Vm, c: &Call) -> Res<Obj> {
    match vm.host_data::<Types>(c.this) {
        Some(t) => Ok(t.0),
        None => illegal_this(vm),
    }
}
fn whole(vm: &mut Vm, c: &Call, what: &str) -> Res<Value> {
    let set = this(vm, c)?;
    on_set(vm, set, what, &[])
}
fn with_word(vm: &mut Vm, c: &Call, what: &str) -> Res<Value> {
    let set = this(vm, c)?;
    need(vm, c, 1)?;
    let v = c.arg(vm, 0);
    let word = conv::text(vm, v)?;
    let word = conv::value(vm, &word);
    on_set(vm, set, what, &[word])
}
fn for_each(vm: &mut Vm, c: &Call) -> Res<Value> {
    let set = this(vm, c)?;
    need(vm, c, 1)?;
    let (f, with) = (c.arg(vm, 0), c.arg(vm, 1));
    let f = conv::callback(vm, f)?;
    for v in vm.collect(set.into())? {
        vm.root(v);
        vm.call(f, with, &[v, v, c.this])?;
    }
    Ok(Value::UNDEFINED)
}
/// A set of these words, each of them turned into text.
pub fn make(vm: &mut Vm, words: &[Value]) -> Res<Obj> {
    let set = vm.construct(vm.intr.set, &[], vm.intr.set)?;
    vm.root(set);
    let set = set.as_object().expect("a set");
    for &v in words {
        let word = conv::text(vm, v)?;
        let word = conv::value(vm, &word);
        vm.root(word);
        on_set(vm, set, "add", &[word])?;
    }
    let o = new_object(vm, &TYPE_SET, Types(set));
    vm.root(o.into());
    Ok(o)
}
