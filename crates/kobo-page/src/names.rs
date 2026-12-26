//! `DOMStringList`: names in a list that does not change.

use crate::conv;
use crate::idl::{illegal_this, need, op, ro, Interface, INTERFACE};
use crate::page::{page, Part};
use kobo_dom::Text;
use kobo_js::atom::Atom;
use kobo_js::data::Kind;
use kobo_js::shape::attr;
use kobo_js::vm::{HostClass, Prop};
use kobo_js::{Marker, Obj, Res, Value, Vm};
use std::any::Any;
use std::collections::HashMap;
use std::rc::Rc;

static DOM_STRING_LIST: Interface = Interface {
    name: "DOMStringList",
    attrs: &[ro("length", |vm, c| {
        Ok(Value::from_usize(names(vm, c.this)?.len()))
    })],
    methods: &[
        op("item", 1, |vm, c| {
            let all = names(vm, c.this)?;
            need(vm, c, 1)?;
            let i = c.arg(vm, 0);
            let i = conv::unsigned_long(vm, i)?;
            Ok(conv::value_or_null(vm, all.get(i as usize)))
        }),
        op("contains", 1, |vm, c| {
            let all = names(vm, c.this)?;
            need(vm, c, 1)?;
            let name = c.arg(vm, 0);
            let name = conv::text(vm, name)?;
            Ok(Value::bool(all.contains(&name)))
        }),
    ],
    later: Some(crate::lists::iterable_values),
    ..INTERFACE
};

struct Lists {
    all: HashMap<u32, (Obj, Rc<[Text]>)>,
    last: u32,
    class: u16,
}
impl Default for Lists {
    fn default() -> Self {
        Lists {
            all: HashMap::new(),
            last: 0,
            class: u16::MAX,
        }
    }
}
impl Part for Lists {
    fn weigh(&self) -> usize {
        let of = |l: &(Obj, Rc<[Text]>)| 100 + l.1.iter().map(|t| 32 + t.bytes()).sum::<usize>();
        self.all.values().map(of).sum()
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn swept(&mut self, m: &Marker) {
        self.all.retain(|_, l| m.has_object(l.0));
    }
}
fn names(vm: &mut Vm, v: Value) -> Res<Rc<[Text]>> {
    let kind = v.as_object().map(|o| &vm.heap.head(o).kind);
    if let Some(&Kind::Page { class, id }) = kind {
        let part = page(vm).part::<Lists>();
        if let (true, Some(l)) = (part.class == class, part.all.get(&id)) {
            return Ok(l.1.clone());
        }
    }
    illegal_this(vm)
}
fn name_at(vm: &mut Vm, _: Obj, id: u32, key: Atom) -> Res<Option<Prop>> {
    let Some(i) = vm.array_index(key) else {
        return Ok(None);
    };
    let list = page(vm).part::<Lists>().all.get(&id);
    let Some(t) = list.and_then(|l| l.1.get(i as usize)).cloned() else {
        return Ok(None);
    };
    let v = conv::value(vm, &t);
    Ok(Some(Prop::data(v, attr::E | attr::C)))
}
pub fn new_list(vm: &mut Vm, names: Vec<Text>) -> Value {
    let proto = crate::idl::install(vm, &DOM_STRING_LIST);
    let part = page(vm).part::<Lists>();
    part.last += 1;
    let (class, id) = (part.class, part.last);
    let o = vm.new_with(proto, Kind::Page { class, id });
    vm.root(o.into());
    page(vm).part::<Lists>().all.insert(id, (o, names.into()));
    o.into()
}

pub fn install(vm: &mut Vm) {
    crate::idl::install(vm, &DOM_STRING_LIST);
    let class = page(vm).claim_class("names");
    page(vm).part::<Lists>().class = class;
    crate::lists::set_class(
        vm,
        class,
        HostClass {
            behind: false,
            item: None,
            get: name_at,
            set: Some(|vm, _, _, key, _| Ok(vm.array_index(key).map(|_| false))),
            delete: Some(|vm, o, id, key| Ok(name_at(vm, o, id, key)?.map(|_| false))),
            keys: Some(|vm, _, id| {
                let list = page(vm).part::<Lists>().all.get(&id);
                let n = list.map_or(0, |l| l.1.len() as u32);
                (0..n).map(Atom::from_index).collect()
            }),
        },
    );
}
