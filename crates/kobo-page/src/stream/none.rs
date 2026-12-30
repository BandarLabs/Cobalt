//! Films that a script puts together, in a program that shows none. A page can
//! tell that nobody here knows of them, and there is nothing more to it.

use kobo_dom::NodeId;
use kobo_js::{Obj, Value, Vm};

pub fn install(_: &mut Vm) {}
pub fn address(_: &mut Vm, _: Value) -> Option<String> {
    None
}
pub fn behind(_: &mut Vm, _: &str) -> Option<Obj> {
    None
}
pub fn forget(_: &mut Vm, _: &str) {}
pub fn is(_: &Vm, _: Value) -> Option<Obj> {
    None
}
pub fn attach(_: &mut Vm, _: Obj, _: NodeId) -> bool {
    false
}
pub fn detach(_: &mut Vm, _: Obj) {}
pub fn have(_: &mut Vm, _: Obj) -> Have {
    Have::default()
}
#[derive(Default)]
pub struct Have {
    pub known: bool,
    pub size: [u32; 2],
    pub length: f64,
    pub ended: bool,
    pub there: Vec<(f64, f64)>,
    pub seekable: Vec<(f64, f64)>,
}
