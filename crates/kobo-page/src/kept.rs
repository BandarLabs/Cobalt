//! Objects that a window has one of, made when a script first asks for one.

use crate::idl::{single, Interface};
use crate::page::{page, Part};
use kobo_js::{Marker, Obj, Vm};
use std::any::Any;

#[derive(Default)]
struct Kept(Vec<(&'static str, Obj)>);
impl Part for Kept {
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
        self.0.iter().for_each(|k| m.object(k.1));
    }
}
/// The one object of an interface, if somebody has asked for it.
pub fn asked_for(vm: &mut Vm, i: &'static Interface) -> Option<Obj> {
    let all = &page(vm).part::<Kept>().0;
    all.iter().find(|k| k.0 == i.name).map(|k| k.1)
}
pub fn the_one(vm: &mut Vm, i: &'static Interface) -> Obj {
    if let Some(o) = asked_for(vm, i) {
        return o;
    }
    let o = single(vm, i);
    page(vm).part::<Kept>().0.push((i.name, o));
    o
}
