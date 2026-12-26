//! Interfaces that are a list of names with values, such as `Headers`,
//! `FormData` and `URLSearchParams`: Web IDL's `iterable<K, V>`.

use crate::idl::{need, Interface};
use crate::page::{page, Part};
use kobo_js::atom::sym;
use kobo_js::data::{HostData, Kind};
use kobo_js::shape::attr;
use kobo_js::{Call, Marker, Obj, Res, Value, Vm};
use std::any::Any;

/// Gives the pair at a place, `None` past the end, and throws for an object of
/// another kind. It is asked again at every step because the list may change
/// while a script walks over it.
pub type At = fn(&mut Vm, Value, usize) -> Res<Option<(Value, Value)>>;

#[derive(Default)]
struct Kinds {
    all: Vec<(At, Obj)>,
}
impl Part for Kinds {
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
        for k in &self.all {
            m.object(k.1);
        }
    }
}
struct Walk {
    over: Value,
    at: usize,
    what: u32,
    pair: At,
    /// Which of the kinds this goes over.
    kind: u32,
}
impl HostData for Walk {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        m.value(self.over);
    }
}

/// For the `setup` of an interface: `entries`, `keys`, `values`, `forEach` and
/// what `for ... of` uses.
pub fn install(vm: &mut Vm, i: &'static Interface, proto: Obj, pair: At) {
    let walker = vm.new_with(vm.intr.iterator_proto, Kind::PLAIN);
    vm.root(walker.into());
    let kind = page(vm).part::<Kinds>().all.len() as u32;
    let key = vm.intern("next");
    let f = vm.new_native_data(key, 0, next, kind);
    vm.put_new(walker, key, f.into(), attr::ALL);
    vm.def_tag(walker, &format!("{} Iterator", i.name));
    let kinds = page(vm).part::<Kinds>();
    kinds.all.push((pair, walker));
    let n = kinds.all.len() as u32 - 1;
    for (what, name) in ["entries", "keys", "values"].into_iter().enumerate() {
        let key = vm.intern(name);
        let f = vm.new_native_data(key, 0, walk, n * 4 + what as u32);
        vm.put_new(proto, key, f.into(), attr::ALL);
        if what == 0 {
            vm.put_new(proto, sym::ITERATOR, f.into(), attr::HIDDEN);
        }
    }
    let key = vm.intern("forEach");
    let f = vm.new_native_data(key, 1, for_each, n);
    vm.put_new(proto, key, f.into(), attr::ALL);
}
fn walk(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (pair, proto) = page(vm).part::<Kinds>().all[(c.data / 4) as usize];
    pair(vm, c.this, usize::MAX)?;
    let data = Walk {
        over: c.this,
        at: 0,
        what: c.data % 4,
        pair,
        kind: c.data / 4,
    };
    Ok(vm.new_with(proto, Kind::host(data)).into())
}
fn next(vm: &mut Vm, c: &Call) -> Res<Value> {
    let Some(w) = vm
        .host_data_mut::<Walk>(c.this)
        .filter(|w| w.kind == c.data)
    else {
        return crate::idl::illegal_this(vm);
    };
    let (over, at, what, pair) = (w.over, w.at, w.what, w.pair);
    w.at += 1;
    let Some((k, v)) = pair(vm, over, at)? else {
        if let Some(w) = vm.host_data_mut::<Walk>(c.this) {
            w.at = at;
        }
        return Ok(vm.iter_result(Value::UNDEFINED, true));
    };
    vm.root(k);
    vm.root(v);
    let out = match what {
        0 => vm.new_array(vec![k, v]).into(),
        1 => k,
        _ => v,
    };
    vm.root(out);
    Ok(vm.iter_result(out, false))
}
fn for_each(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (pair, _) = page(vm).part::<Kinds>().all[c.data as usize];
    pair(vm, c.this, usize::MAX)?;
    need(vm, c, 1)?;
    let f = c.arg(vm, 0);
    let f = crate::conv::callback(vm, f)?;
    let this = c.arg(vm, 1);
    let mut i = 0;
    while let Some((k, v)) = pair(vm, c.this, i)? {
        let mark = vm.mark();
        vm.root(k);
        vm.root(v);
        vm.call(f, this, &[v, k, c.this])?;
        vm.release(mark);
        i += 1;
    }
    Ok(Value::UNDEFINED)
}
