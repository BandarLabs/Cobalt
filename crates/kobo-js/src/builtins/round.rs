//! Native loops that call a function of the script each time round, as
//! instructions of the interpreter.
//!
//! `forEach` and its kind could call the function themselves. But then a loop
//! of the interpreter would run inside a native function, and a script cannot
//! be put aside there. So when a script calls one of them directly, it gets a
//! frame of its own with a few instructions: one finds the next element, the
//! next calls the function, and round again. That is quicker as well, since
//! such calls are plain ones.

use super::array::{self, Out};
use super::collections::{map_step, Cursor};
use crate::ast::FuncInfo;
use crate::code::{ArgsObject, Code, FuncTemplate, Handler, Lines, Made, Op, Rare, R};
use crate::interp::Frame;
use crate::value::{Obj, Res, Throw, Value};
use crate::vm::{Call, Script, Vm, STACK};
use std::cell::Cell;
use std::rc::Rc;

/// What is done with each result, and what comes out in the end.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Kind {
    Each,
    Map,
    Filter,
    /// Stops at the first true one, which is the answer.
    Some,
    /// Stops at the first that is not.
    Every,
    Find,
    FindIndex,
    FindLast,
    FindLastIndex,
    Reduce,
    ReduceRight,
    MapEach,
    SetEach,
}
const KINDS: [Kind; 13] = [
    Kind::Each,
    Kind::Map,
    Kind::Filter,
    Kind::Some,
    Kind::Every,
    Kind::Find,
    Kind::FindIndex,
    Kind::FindLast,
    Kind::FindLastIndex,
    Kind::Reduce,
    Kind::ReduceRight,
    Kind::MapEach,
    Kind::SetEach,
];

// The registers.
pub(crate) const KIND: usize = 0;
pub(crate) const OVER: usize = 1;
/// How far it is. For a map, the two numbers of the place in it.
pub(crate) const AT: usize = 2;
pub(crate) const LEN: usize = 3;
pub(crate) const CALLED: usize = 4;
pub(crate) const THIS: usize = 5;
/// The array that is made, or the value that is handed on.
pub(crate) const OUT: usize = 6;
/// How many have been put there.
const COUNT: usize = 7;
pub(crate) const ITEM: usize = 8;
pub(crate) const RESULT: usize = 9;
/// The function, its `this` and up to four arguments.
pub(crate) const CALL: usize = 10;
const REGS: usize = CALL + 6;

/// The bits of the first register that name a loop with a short way, and the
/// loops: zero for all others.
pub(crate) const QUICK: i32 = 0xf << 16;
pub(crate) const EACH: i32 = 1 << 16;
pub(crate) const SOME: i32 = 2 << 16;
pub(crate) const EVERY: i32 = 3 << 16;
pub(crate) const FILTER: i32 = 4 << 16;
pub(crate) const REDUCE: i32 = 5 << 16;
pub(crate) const MAP: i32 = 6 << 16;
/// Through a map or a set.
pub(crate) const WALK: i32 = 7 << 16;

/// The functions that are the loops: with three arguments and with four, and
/// the one that is not a loop at all but `new Promise`.
#[derive(Clone, Copy)]
pub(crate) struct Loops {
    three: u32,
    four: u32,
    promise: u32,
}

/// The start of a loop over an array.
pub(crate) struct Start {
    pub kind: Kind,
    pub over: Obj,
    pub at: u64,
    pub len: u64,
    pub called: Value,
    pub this: Value,
    pub out: Value,
    /// Whether `out` is an array that only the engine has seen.
    pub ours: bool,
}

fn number(n: u64) -> Value {
    i32::try_from(n).map_or_else(|_| Value::double(n as f64), Value::int)
}
fn whole(v: Value) -> u64 {
    match v.as_int() {
        Some(n) => n as u64,
        None => v.as_num().map_or(0, |n| n as u64),
    }
}

fn write(vm: &mut Vm, ops: &[Op], handlers: Vec<Handler>) -> u32 {
    let func = vm.funcs.len() as u32;
    let mut code = Code {
        head: crate::fast::Head::new(ops, REGS as u16),
        ops: ops.into(),
        sites: Box::default(),
        consts: Box::default(),
        literals: Box::default(),
        lines: Lines::new(&[]),
        rare: None,
        regs: REGS as u16,
        params: 0,
        args_object: ArgsObject::None,
        rest: None,
        strict: true,
        is_async: false,
        is_generator: false,
        func,
        simple: true,
        is_class: false,
        made: Cell::new(Made::NOTHING),
        args_shape: Cell::new(crate::shape::ShapeId::NONE),
        inner: Box::default(),
        again: false,
    };
    code.set_rare(Rare {
        handlers,
        ..Rare::default()
    });
    vm.funcs.push(FuncTemplate {
        info: Rc::new(FuncInfo::blank()),
        source: Rc::new(Script::new("", "").source(None)),
        name: crate::atom::Atom::NONE,
        outer: None,
        code: None,
        text_start: 0,
        text_end: 0,
        has_fields: false,
        eval_flags: Default::default(),
        shown: None,
        realm: FuncTemplate::OWN,
    });
    vm.set_code(func, code);
    func
}
fn loops(vm: &mut Vm) -> Loops {
    if let Some(l) = vm.loops {
        return l;
    }
    let (at, dst) = (CALL as R, RESULT as R);
    let mut ring = |argc| {
        let ops = [
            Op::Round,
            Op::Call { dst, at, argc },
            Op::Round,
            Op::Return { src: dst },
        ];
        write(vm, &ops, Vec::new())
    };
    let (three, four) = (ring(3), ring(4));
    let ops = [
        Op::Call { dst, at, argc: 2 },
        Op::Return { src: OUT as R },
        Op::Round,
        Op::Return { src: OUT as R },
    ];
    // What the function throws is put where the results go.
    let caught = Handler {
        from: 0,
        to: 1,
        target: 2,
        reg: dst,
    };
    let promise = write(vm, &ops, vec![caught]);
    let l = Loops {
        three,
        four,
        promise,
    };
    vm.loops = Some(l);
    l
}

impl Vm {
    /// Whether a function is one of these loops, which no script has written.
    pub(crate) fn is_native_loop(&self, func: u32) -> bool {
        self.loops
            .is_some_and(|l| (l.three..=l.promise).contains(&func))
    }
}

/// Puts the frame of a loop where the arguments of the native function `c`
/// were, which have to have been read. `Err` with [`Value::EMPTY`] tells the
/// interpreter that a function runs now that will give the result; anything
/// else is an error of the script.
fn begin(vm: &mut Vm, c: &Call, func: u32, regs: [Value; REGS]) -> Throw {
    let base = c.at;
    if base + REGS + 64 > STACK || vm.frames.len() > 60_000 {
        return vm.too_deep();
    }
    for (i, v) in regs.into_iter().enumerate() {
        vm.stack.set(base + i, v);
    }
    vm.frames.push(Frame {
        func,
        base: base as u32,
        dst: c.dst,
        regs: REGS as R,
        ..Frame::EMPTY
    });
    Throw(Value::EMPTY)
}
/// Has a loop over an array run in place of the native function `c`. `None`
/// when that was not called by a script directly.
pub(crate) fn start(vm: &mut Vm, c: &Call, s: &Start) -> Option<Throw> {
    if !c.by_script {
        return None;
    }
    let l = loops(vm);
    let four = matches!(s.kind, Kind::Reduce | Kind::ReduceRight);
    let mut regs = [Value::UNDEFINED; REGS];
    let quick = match s.kind {
        Kind::Each => EACH,
        Kind::Some => SOME,
        Kind::Every => EVERY,
        Kind::Filter => FILTER,
        Kind::Reduce => REDUCE,
        Kind::Map if s.ours => MAP,
        Kind::MapEach | Kind::SetEach => WALK,
        _ => 0,
    };
    regs[KIND] = Value::int(s.kind as i32 | i32::from(s.ours) << 8 | quick);
    regs[OVER] = s.over.into();
    regs[AT] = number(s.at);
    regs[LEN] = number(s.len);
    regs[CALLED] = s.called;
    regs[THIS] = s.this;
    regs[OUT] = s.out;
    regs[COUNT] = Value::int(0);
    regs[RESULT] = Value::EMPTY;
    Some(begin(vm, c, if four { l.four } else { l.three }, regs))
}
/// The same for a map or a set; `this` is what was walked, for the function.
pub(crate) fn start_map(vm: &mut Vm, c: &Call, set: bool, o: Obj) -> Option<Throw> {
    let s = Start {
        kind: if set { Kind::SetEach } else { Kind::MapEach },
        over: o,
        at: 0,
        len: 0,
        called: c.arg(vm, 0),
        this: c.arg(vm, 1),
        out: Value::UNDEFINED,
        ours: false,
    };
    start(vm, c, &s)
}
/// Calls what `new Promise` was given, and then gives the promise.
pub(crate) fn start_promise(vm: &mut Vm, c: &Call, p: Obj, settle: [Obj; 2]) -> Option<Throw> {
    if !c.by_script {
        return None;
    }
    let l = loops(vm);
    let mut regs = [Value::UNDEFINED; REGS];
    regs[KIND] = Value::int(-1);
    regs[OUT] = p.into();
    regs[ITEM] = settle[1].into();
    regs[CALL] = c.arg(vm, 0);
    regs[CALL + 2] = settle[0].into();
    regs[CALL + 3] = settle[1].into();
    Some(begin(vm, c, l.promise, regs))
}

/// Puts a result at the end of an array nobody else has seen. False when it
/// does not belong there.
#[inline(never)]
pub(crate) fn add(vm: &mut Vm, out: Value, k: i32, v: Value) -> bool {
    let Some(a) = out.as_object() else {
        return false;
    };
    let ob = vm.heap.obj(a);
    if ob.sparse.is_some() || ob.elems().len() != k as usize {
        return false;
    }
    vm.heap.push_elem(a, v);
    if let crate::data::Kind::Array(len) = &mut vm.heap.obj_mut(a).kind {
        *len = (*len).max(k as u32 + 1);
    }
    true
}

/// Takes the last result in and gets the next call ready. False when it is
/// through and the outcome is in the register for results.
#[inline(never)]
pub(crate) fn go_round(vm: &mut Vm, base: usize) -> Res<bool> {
    let g = |vm: &Vm, i: usize| vm.stack.get(base + i);
    let bits = g(vm, KIND).as_int().unwrap_or(0);
    let last = g(vm, RESULT);
    let Some(&kind) = KINDS.get((bits & 0xff) as usize).filter(|_| bits >= 0) else {
        // `new Promise`, whose function has thrown.
        super::promise::reject_with(vm, g(vm, ITEM), last);
        return Ok(true);
    };
    let Some(o) = g(vm, OVER).as_object() else {
        return Ok(false);
    };
    if matches!(kind, Kind::MapEach | Kind::SetEach) {
        return Ok(walk(vm, base));
    }
    let (mut k, len) = (whole(g(vm, AT)), whole(g(vm, LEN)));
    let out = || Out {
        a: g(vm, OUT).as_object().unwrap_or(o),
        ours: bits & 0x100 != 0,
    };
    let back = matches!(kind, Kind::FindLast | Kind::FindLastIndex);
    if !last.is_empty() {
        let mut found = None;
        match kind {
            Kind::Map => out().put(vm, k, last)?,
            Kind::Filter => {
                if vm.truthy(last) {
                    let n = whole(g(vm, COUNT));
                    let (out, item) = (out(), g(vm, ITEM));
                    out.put(vm, n, item)?;
                    vm.stack.set(base + COUNT, number(n + 1));
                }
            }
            Kind::Some => found = vm.truthy(last).then_some(Value::TRUE),
            Kind::Every => found = (!vm.truthy(last)).then_some(Value::FALSE),
            Kind::Find | Kind::FindLast => found = vm.truthy(last).then(|| g(vm, ITEM)),
            Kind::FindIndex | Kind::FindLastIndex => {
                let i = if back { len - 1 - k } else { k };
                found = vm.truthy(last).then(|| number(i));
            }
            Kind::Reduce | Kind::ReduceRight => vm.stack.set(base + OUT, last),
            Kind::Each | Kind::MapEach | Kind::SetEach => {}
        }
        if let Some(v) = found {
            vm.stack.set(base + RESULT, v);
            return Ok(false);
        }
        // Backwards, `k` is the one before which to look.
        if kind != Kind::ReduceRight {
            k += 1;
        }
    }
    let next = match kind {
        Kind::Find | Kind::FindIndex | Kind::FindLast | Kind::FindLastIndex => {
            let i = if back { len.wrapping_sub(1 + k) } else { k };
            match k < len {
                true => Some((i, array::fetch(vm, o, i)?)),
                false => None,
            }
        }
        Kind::ReduceRight => {
            let v = array::present_before(vm, o, &mut k)?;
            v.map(|v| (k, v))
        }
        _ => array::next_present(vm, o, &mut k, len)?.map(|v| (k, v)),
    };
    vm.stack.set(base + AT, number(k));
    let Some((i, v)) = next else {
        let v = match kind {
            Kind::Some => Value::FALSE,
            Kind::Every => Value::TRUE,
            Kind::Map | Kind::Filter | Kind::Reduce | Kind::ReduceRight => g(vm, OUT),
            Kind::FindIndex | Kind::FindLastIndex => Value::int(-1),
            _ => Value::UNDEFINED,
        };
        vm.stack.set(base + RESULT, v);
        return Ok(false);
    };
    vm.stack.set(base + ITEM, v);
    if matches!(kind, Kind::Reduce | Kind::ReduceRight) {
        let so_far = g(vm, OUT);
        lay_out(vm, base, &[so_far, v, number(i), o.into()]);
    } else {
        lay_out(vm, base, &[v, number(i), o.into()]);
    }
    Ok(true)
}
/// Gets the call for the next entry of a map or a set ready. False when there
/// is none any more.
#[inline(never)]
pub(crate) fn walk(vm: &mut Vm, base: usize) -> bool {
    let (over, kind) = (vm.stack.get(base + OVER), vm.stack.get(base + KIND));
    let mut at = Cursor {
        serial: whole(vm.stack.get(base + AT)),
        hint: whole(vm.stack.get(base + LEN)) as usize,
    };
    let entry = over.as_object().and_then(|o| map_step(vm, o, &mut at));
    let Some((k, v)) = entry else {
        vm.stack.set(base + RESULT, Value::UNDEFINED);
        return false;
    };
    vm.stack.set(base + AT, number(at.serial));
    vm.stack.set(base + LEN, number(at.hint as u64));
    let of_set = kind.as_int().unwrap_or(0) & 0xff == Kind::SetEach as i32;
    lay_out(vm, base, &[if of_set { k } else { v }, k, over]);
    true
}
fn lay_out(vm: &mut Vm, base: usize, args: &[Value]) {
    vm.stack.set(base + CALL, vm.stack.get(base + CALLED));
    vm.stack.set(base + CALL + 1, vm.stack.get(base + THIS));
    for (i, &v) in args.iter().enumerate() {
        vm.stack.set(base + CALL + 2 + i, v);
    }
}
