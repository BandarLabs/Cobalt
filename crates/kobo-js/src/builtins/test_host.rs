//! What the conformance tests expect of the program around the engine:
//! `print` and the `$262` object. Never installed for a page.
//!
//! The part of `agent` that starts others is the host's: see [`crate::agents`].

use crate::data::Kind;
use crate::heap::flag;
use crate::shape::attr;
use crate::value::{Obj, Res, Value};
use crate::vm::{Call, Vm};
use std::time::{Duration, Instant};

impl Vm {
    pub fn install_test_host(&mut self) {
        self.make_test_host();
        self.release(0);
    }
    fn make_test_host(&mut self) -> Obj {
        let global = self.global;
        self.def_fn(global, "print", 1, print);
        let host = self.new_object();
        self.def_value(global, "$262", host.into(), attr::HIDDEN);
        self.def_value(host, "global", global.into(), attr::HIDDEN);
        self.def_fn(host, "detachArrayBuffer", 1, detach);
        self.def_fn(host, "evalScript", 1, eval_script);
        self.def_fn(host, "createRealm", 0, create_realm);
        let source = self.module_source_class();
        self.def_value(host, "AbstractModuleSource", source.into(), attr::HIDDEN);
        self.def_fn(host, "gc", 0, collect);
        let all = self.def_fn(host, "IsHTMLDDA", 0, nothing);
        self.heap.obj_mut(all).flags |= flag::MASQUERADES;
        self.install_shadow_realm();
        let agent = self.new_object();
        self.def_value(host, "agent", agent.into(), attr::HIDDEN);
        self.def_fn(agent, "sleep", 1, sleep);
        self.def_fn(agent, "monotonicNow", 0, now);
        host
    }
}

fn print(vm: &mut Vm, c: &Call) -> Res<Value> {
    let v = c.arg(vm, 0);
    let line = vm.to_text(v)?;
    vm.print(line);
    Ok(Value::UNDEFINED)
}
fn detach(vm: &mut Vm, c: &Call) -> Res<Value> {
    let buffer: Option<Obj> = c.arg(vm, 0).as_object().filter(
        |&o| matches!(&vm.heap.head(o).kind, Kind::Buffer(b) if !b.shared && !b.non_transferable),
    );
    let Some(o) = buffer else {
        return Err(vm.type_error("detachArrayBuffer needs an ArrayBuffer"));
    };
    super::typed::detach_buffer(vm, o);
    Ok(Value::NULL)
}
fn eval_script(vm: &mut Vm, c: &Call) -> Res<Value> {
    let v = c.arg(vm, 0);
    let text = vm.to_text(v)?;
    vm.eval_script(&text, "evalScript")
}
fn create_realm(vm: &mut Vm, _: &Call) -> Res<Value> {
    let (_, host) = vm.new_realm(Vm::make_test_host);
    Ok(vm.root(host.into()))
}
fn collect(vm: &mut Vm, _: &Call) -> Res<Value> {
    vm.collect_garbage();
    Ok(Value::UNDEFINED)
}
fn nothing(_: &mut Vm, _: &Call) -> Res<Value> {
    Ok(Value::NULL)
}
fn sleep(vm: &mut Vm, c: &Call) -> Res<Value> {
    let v = c.arg(vm, 0);
    let ms = vm.to_number(v)?.clamp(0.0, 10_000.0);
    let end = Instant::now() + Duration::from_micros((ms * 1000.0) as u64);
    loop {
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Ok(Value::UNDEFINED);
        }
        if vm.has_others() {
            vm.take_turns(Some(end))?;
        } else {
            std::thread::sleep(left);
        }
    }
}
fn now(vm: &mut Vm, _: &Call) -> Res<Value> {
    Ok(Value::num((vm.clock)()))
}
