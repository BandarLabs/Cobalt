//! Generators and asynchronous generators, and the continuing of functions
//! that waited for a promise.
//!
//! A synchronous generator is stepped by [`Vm::resume`], or without native
//! code in between by the interpreter itself. An asynchronous one works
//! through a queue: every `next`, `throw` and `return` gets a promise at once
//! and is answered in turn.

use crate::atom::Atom;
use crate::data::{GenKind, GenState, Kind, ResumeKind};
use crate::interp::Signal;
use crate::value::{Obj, Res, Value};
use crate::vm::{Call, Vm};

pub(crate) fn init(vm: &mut Vm) {
    let proto = vm.new_with(vm.intr.iterator_proto, Kind::PLAIN);
    vm.intr.generator_proto = proto;
    vm.intr.generator_next = vm.def_fn(proto, "next", 1, next);
    vm.def_fn_data(proto, "return", 1, finish, RETURN);
    vm.def_fn_data(proto, "throw", 1, finish, THROW);
    vm.def_tag(proto, "Generator");

    let proto = vm.new_with(vm.intr.async_iterator_proto, Kind::PLAIN);
    vm.intr.async_generator_proto = proto;
    vm.def_fn_data(proto, "next", 1, enqueue, NEXT);
    vm.def_fn_data(proto, "return", 1, enqueue, RETURN);
    vm.def_fn_data(proto, "throw", 1, enqueue, THROW);
    vm.def_tag(proto, "AsyncGenerator");
    vm.gen_natives = [
        vm.register(Atom::EMPTY, 1, returned),
        vm.register(Atom::EMPTY, 1, return_failed),
    ];
}

const NEXT: u32 = 0;
const RETURN: u32 = 1;
const THROW: u32 = 2;

fn state_of(vm: &Vm, o: Obj) -> GenState {
    match &vm.heap.head(o).kind {
        Kind::Generator(g) => g.state,
        _ => GenState::Done,
    }
}

fn next(vm: &mut Vm, c: &Call) -> Res<Value> {
    step(vm, c, ResumeKind::Next)
}
fn finish(vm: &mut Vm, c: &Call) -> Res<Value> {
    step(
        vm,
        c,
        if c.data == RETURN {
            ResumeKind::Return
        } else {
            ResumeKind::Throw
        },
    )
}
fn step(vm: &mut Vm, c: &Call, how: ResumeKind) -> Res<Value> {
    let v = c.arg(vm, 0);
    let g = c.this.as_object().filter(
        |&o| matches!(&vm.heap.head(o).kind, Kind::Generator(g) if g.kind == GenKind::Generator),
    );
    let Some(g) = g else {
        return Err(
            vm.type_error("A generator method was called on something that is not a generator")
        );
    };
    match state_of(vm, g) {
        GenState::Running => return Err(vm.type_error("Generator is already running")),
        GenState::Start if how != ResumeKind::Next => vm.finish_generator(g),
        _ => {}
    }
    if state_of(vm, g) == GenState::Done {
        return match how {
            ResumeKind::Next => Ok(vm.iter_result(Value::UNDEFINED, true)),
            ResumeKind::Return => Ok(vm.iter_result(v, true)),
            ResumeKind::Throw => Err(crate::value::Throw(v)),
        };
    }
    let v = vm.resume(g, how, v)?;
    Ok(match vm.signal {
        Signal::YieldRaw => v,
        Signal::Yield => vm.iter_result(v, false),
        Signal::Return | Signal::Await => vm.iter_result(v, true),
    })
}

/// `next`, `return` and `throw` of an asynchronous generator.
fn enqueue(vm: &mut Vm, c: &Call) -> Res<Value> {
    let p = vm.new_promise();
    let v = c.arg(vm, 0);
    let how = match c.data {
        NEXT => ResumeKind::Next,
        RETURN => ResumeKind::Return,
        _ => ResumeKind::Throw,
    };
    let mut found = None;
    if let Some(o) = c.this.as_object() {
        if let Kind::Generator(g) = &mut vm.heap.obj_mut(o).kind {
            if g.kind == GenKind::AsyncGenerator {
                g.queue.push_back((how, v, p.into()));
                found = Some((o, g.state == GenState::Running || g.draining));
            }
        }
    }
    match found {
        Some((_, true)) => {}
        Some((g, false)) => drain(vm, g)?,
        None => {
            let t =
                vm.type_error("An async generator method was called on something that is not one");
            vm.reject_promise(p, t.0);
        }
    }
    Ok(p.into())
}

/// Takes the promise of the request being answered off the queue.
fn answer(vm: &mut Vm, g: Obj) -> Option<Obj> {
    match &mut vm.heap.obj_mut(g).kind {
        Kind::Generator(d) => d.queue.pop_front()?.2.as_object(),
        _ => None,
    }
}
fn answer_with(vm: &mut Vm, g: Obj, v: Value, done: bool) {
    vm.root(v);
    let r = vm.iter_result(v, done);
    if let Some(p) = answer(vm, g) {
        vm.root(p.into());
        vm.resolve_promise(p, r);
    }
}
fn answer_error(vm: &mut Vm, g: Obj, v: Value) {
    if let Some(p) = answer(vm, g) {
        vm.reject_promise(p, v);
    }
}

/// Works on waiting requests until the generator has to wait itself.
fn drain(vm: &mut Vm, g: Obj) -> Res<()> {
    loop {
        let (how, v, state) = match &vm.heap.head(g).kind {
            Kind::Generator(d) => match d.queue.front() {
                Some(&(how, v, _)) if !d.draining => (how, v, d.state),
                _ => return Ok(()),
            },
            _ => return Ok(()),
        };
        match state {
            GenState::Running => return Ok(()),
            GenState::Start if how != ResumeKind::Next => vm.finish_generator(g),
            GenState::Done => match how {
                ResumeKind::Next => answer_with(vm, g, Value::UNDEFINED, true),
                ResumeKind::Throw => answer_error(vm, g, v),
                ResumeKind::Return => match vm.promise_resolve(v) {
                    Ok(p) => {
                        if let Kind::Generator(d) = &mut vm.heap.obj_mut(g).kind {
                            d.draining = true;
                        }
                        let [yes, no] = vm.gen_natives;
                        let yes = vm.new_closure(yes, vec![g.into()]);
                        let no = vm.new_closure(no, vec![g.into()]);
                        vm.perform_then(p, yes.into(), no.into(), Value::UNDEFINED);
                        return Ok(());
                    }
                    Err(t) if t.is_stopped() => return Err(t),
                    Err(t) => answer_error(vm, g, t.0),
                },
            },
            GenState::Start | GenState::Suspended => {
                let r = vm.resume(g, how, v);
                if !settle(vm, g, r)? {
                    return Ok(());
                }
            }
        }
    }
}
/// Answers a request with what running came to. False when the generator is
/// waiting for a promise.
fn settle(vm: &mut Vm, g: Obj, r: Res<Value>) -> Res<bool> {
    match r {
        Err(t) if t.is_stopped() => return Err(t),
        Err(t) => answer_error(vm, g, t.0),
        Ok(v) => match vm.signal {
            Signal::Await => return Ok(false),
            Signal::Return => answer_with(vm, g, v, true),
            Signal::Yield | Signal::YieldRaw => answer_with(vm, g, v, false),
        },
    }
    Ok(true)
}

fn waited(vm: &mut Vm, c: &Call) -> Option<Obj> {
    let g = vm.captured(c, 0).as_object()?;
    if let Kind::Generator(d) = &mut vm.heap.obj_mut(g).kind {
        d.draining = false;
    }
    Some(g)
}
fn returned(vm: &mut Vm, c: &Call) -> Res<Value> {
    if let Some(g) = waited(vm, c) {
        let v = c.arg(vm, 0);
        answer_with(vm, g, v, true);
        drain(vm, g)?;
    }
    Ok(Value::UNDEFINED)
}
fn return_failed(vm: &mut Vm, c: &Call) -> Res<Value> {
    if let Some(g) = waited(vm, c) {
        let v = c.arg(vm, 0);
        answer_error(vm, g, v);
        drain(vm, g)?;
    }
    Ok(Value::UNDEFINED)
}

impl Vm {
    /// Continues a function whose `await` has its answer.
    pub(crate) fn resume_async(&mut self, g: Obj, rejected: bool, v: Value) -> Res<()> {
        let how = if rejected {
            ResumeKind::Throw
        } else {
            ResumeKind::Next
        };
        let is_generator = matches!(&self.heap.head(g).kind, Kind::Generator(d) if d.kind == GenKind::AsyncGenerator);
        let r = self.resume(g, how, v);
        if !is_generator {
            return r.map(|_| ());
        }
        if settle(self, g, r)? {
            drain(self, g)?;
        }
        Ok(())
    }
}
