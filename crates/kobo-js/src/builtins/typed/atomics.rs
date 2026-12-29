//! `Atomics`. Engines that share memory take turns (see [`crate::agents`]), so
//! every operation is atomic already; what is left is the order of checks, and
//! waiting. Each operation on shared memory gives the others a turn, since a
//! script that asks again and again waits for one of them.
//!
//! In an engine that is alone `Atomics.wait` can only time out, because the
//! one that could wake it is asleep. `Atomics.waitAsync` is woken by `notify`,
//! and learns of it there, or from [`Vm::expire_waits`] when that was in
//! another engine.

use super::array::validate;
use super::codec::{self, shift};
use crate::agents::{lock, Place as At, Ticket};
use crate::data::{ElemKind, TypedData};
use crate::shape::attr;
use crate::value::{Obj, Res, Value};
use crate::vm::{Call, NativeFn, Vm};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

pub(super) fn init(vm: &mut Vm) {
    let a = vm.new_object();
    let list: [(&str, u8, NativeFn, u32); 14] = [
        ("add", 3, modify, ADD),
        ("and", 3, modify, AND),
        ("compareExchange", 4, compare_exchange, 0),
        ("exchange", 3, modify, EXCHANGE),
        ("isLockFree", 1, is_lock_free, 0),
        ("load", 2, load, 0),
        ("notify", 3, notify, 0),
        ("or", 3, modify, OR),
        ("pause", 0, pause, 0),
        ("store", 3, store, 0),
        ("sub", 3, modify, SUB),
        ("wait", 4, wait, 0),
        ("waitAsync", 4, wait_async, 0),
        ("xor", 3, modify, XOR),
    ];
    for (name, n, run, data) in list {
        vm.def_fn_data(a, name, n, run, data);
    }
    vm.def_tag(a, "Atomics");
    vm.def_value(vm.global, "Atomics", a.into(), attr::HIDDEN);
    vm.intr.atomics_waiters = vm.new_array(Vec::new());
}

const ADD: u32 = 0;
const SUB: u32 = 1;
const AND: u32 = 2;
const OR: u32 = 3;
const XOR: u32 = 4;
const EXCHANGE: u32 = 5;

/// An element that was there when its index was checked.
struct Place {
    t: TypedData,
    index: usize,
}

/// `ValidateIntegerTypedArray`, giving the length for the index check.
fn integers(vm: &mut Vm, v: Value, waitable: bool, write: bool) -> Res<(TypedData, usize)> {
    let ta = validate(vm, v, write)?;
    let fits = match ta.t.kind {
        ElemKind::I32 | ElemKind::I64 => true,
        ElemKind::U8Clamped | ElemKind::F16 | ElemKind::F32 | ElemKind::F64 => false,
        _ => !waitable,
    };
    if !fits {
        return Err(vm.type_error(if waitable {
            "The typed array must be an Int32Array or a BigInt64Array"
        } else {
            "The typed array must hold integers"
        }));
    }
    Ok((ta.t, ta.len))
}
fn index(vm: &mut Vm, v: Value, len: usize) -> Res<usize> {
    let i = vm.to_index(v)?;
    if i >= len {
        return Err(vm.range_error("Invalid atomic access index"));
    }
    Ok(i)
}
fn place(vm: &mut Vm, c: &Call, write: bool) -> Res<Place> {
    if vm.has_others() {
        vm.take_turns(None)?;
    }
    let (t, len) = integers(vm, c.arg(vm, 0), false, write)?;
    let index = index(vm, c.arg(vm, 1), len)?;
    Ok(Place { t, index })
}
/// `RevalidateAtomicAccess`, then the element's bytes as a number.
fn read(vm: &mut Vm, p: &Place) -> Res<u64> {
    let Some(len) = vm.view_len(&p.t) else {
        return Err(vm.type_error("The typed array is detached or out of bounds"));
    };
    if p.index >= len {
        return Err(vm.range_error("Invalid atomic access index"));
    }
    let size = p.t.kind.size();
    let mut raw = [0; 8];
    raw[..size].copy_from_slice(&vm.view_bytes(&p.t)[p.index << shift(p.t.kind)..][..size]);
    Ok(u64::from_le_bytes(raw))
}
fn write(vm: &mut Vm, p: &Place, n: u64) {
    let size = p.t.kind.size();
    if let Some(d) = vm.elem_mut(&p.t, p.index) {
        d[..size].copy_from_slice(&n.to_le_bytes()[..size]);
    }
}
/// The operand as the element's bytes, and as the value `store` returns.
fn operand(vm: &mut Vm, kind: ElemKind, v: Value) -> Res<(u64, Value)> {
    if kind.is_big() {
        let n = vm.to_bigint(v)?;
        return Ok((vm.big(n).to_u64_wrapping(), n.into()));
    }
    let x = vm.to_integer(v)?;
    Ok((u64::from_le_bytes(codec::encode(kind, x)), Value::num(x)))
}

fn modify(vm: &mut Vm, c: &Call) -> Res<Value> {
    let p = place(vm, c, true)?;
    let (v, _) = operand(vm, p.t.kind, c.arg(vm, 2))?;
    let old = read(vm, &p)?;
    let new = match c.data {
        ADD => old.wrapping_add(v),
        SUB => old.wrapping_sub(v),
        AND => old & v,
        OR => old | v,
        XOR => old ^ v,
        _ => v,
    };
    write(vm, &p, new);
    Ok(vm.elem_value(p.t.kind, old.to_le_bytes()))
}
fn compare_exchange(vm: &mut Vm, c: &Call) -> Res<Value> {
    let p = place(vm, c, true)?;
    let (expected, _) = operand(vm, p.t.kind, c.arg(vm, 2))?;
    let (new, _) = operand(vm, p.t.kind, c.arg(vm, 3))?;
    let old = read(vm, &p)?;
    if old == expected {
        write(vm, &p, new);
    }
    Ok(vm.elem_value(p.t.kind, old.to_le_bytes()))
}
fn load(vm: &mut Vm, c: &Call) -> Res<Value> {
    let p = place(vm, c, false)?;
    let n = read(vm, &p)?;
    Ok(vm.elem_value(p.t.kind, n.to_le_bytes()))
}
fn store(vm: &mut Vm, c: &Call) -> Res<Value> {
    let p = place(vm, c, true)?;
    let (n, v) = operand(vm, p.t.kind, c.arg(vm, 2))?;
    read(vm, &p)?;
    write(vm, &p, n);
    Ok(v)
}
fn is_lock_free(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = vm.to_integer(c.arg(vm, 0))?;
    Ok([1.0, 2.0, 4.0, 8.0].contains(&n).into())
}
fn pause(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = c.arg(vm, 0);
    if n.is_undefined() || n.as_num().is_some_and(|x| x.is_finite() && x.trunc() == x) {
        return Ok(Value::UNDEFINED);
    }
    Err(vm.type_error("Atomics.pause takes a whole number"))
}

// ---- Waiting ----

/// Milliseconds on a clock that never goes back.
fn now() -> f64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_secs_f64() * 1000.0
}

/// How the promises of `waitAsync` are kept: a hidden array with this many
/// entries for each, oldest first (ticket, promise, time to give up), so that
/// the collector needs to know nothing about them.
const ENTRY: usize = 3;

fn resolve(vm: &mut Vm, promise: Value, how: &str) {
    if let Some(p) = promise.as_object() {
        let how = vm.new_str(how);
        vm.resolve_promise(p, how);
    }
}
/// Resolves the promises of those who were woken or, with a time, have waited
/// long enough.
fn settle(vm: &mut Vm, time: Option<f64>) {
    let o = vm.intr.atomics_waiters;
    if vm.heap.obj(o).elems().is_empty() {
        return;
    }
    let list = vm.heap.take_elems(o);
    let mut done = Vec::new();
    let mut rest = Vec::with_capacity(list.len());
    let line = vm.agents.line.clone();
    for w in list.chunks_exact(ENTRY) {
        let ticket = w[0].as_num().unwrap_or(0.0) as u64;
        let mut line = lock(&line);
        if line.was_woken(ticket) {
            done.push((vm.root(w[1]), "ok"));
        } else if time.is_some_and(|t| until(w) <= t) {
            line.leave(ticket);
            done.push((vm.root(w[1]), "timed-out"));
        } else {
            rest.extend_from_slice(w);
        }
    }
    vm.heap.give_elems(o, rest);
    for (p, how) in done {
        resolve(vm, p, how);
    }
}
fn until(w: &[Value]) -> f64 {
    w[2].as_num().unwrap_or(f64::INFINITY)
}

impl Vm {
    /// Resolves every `Atomics.waitAsync` that was woken or whose time is up,
    /// and says how long the host may sleep before the next one. `None` means
    /// that nobody waits for a time. The host then runs the jobs this has made.
    pub fn expire_waits(&mut self) -> Option<Duration> {
        if !self.has_waits() {
            return None;
        }
        let time = now();
        let mark = self.mark();
        settle(self, Some(time));
        self.release(mark);
        let list = self.intr.atomics_waiters;
        let all = self.heap.obj(list).elems().chunks_exact(ENTRY);
        let next = all.map(until).fold(f64::INFINITY, f64::min);
        next.is_finite()
            .then(|| Duration::try_from_secs_f64((next - time) / 1000.0).unwrap_or(Duration::MAX))
    }
    /// Whether an `Atomics.waitAsync` is waiting, be it for ever.
    pub fn has_waits(&self) -> bool {
        !self.heap.obj(self.intr.atomics_waiters).elems().is_empty()
    }
}

fn notify(vm: &mut Vm, c: &Call) -> Res<Value> {
    if vm.has_others() {
        vm.take_turns(None)?;
    }
    let (t, len) = integers(vm, c.arg(vm, 0), true, false)?;
    let i = index(vm, c.arg(vm, 1), len)?;
    let count = c.arg(vm, 2);
    let most = if count.is_undefined() {
        f64::INFINITY
    } else {
        vm.to_integer(count)?.max(0.0)
    };
    if !vm.buf(t.buffer).shared {
        return Ok(Value::ZERO);
    }
    let at = key(vm, &t, i);
    let woken = lock(&vm.agents.line).wake(at, most);
    if woken > 0 {
        settle(vm, None);
        if let Some(w) = vm.waits {
            (w.woke)(vm);
        }
    }
    Ok(Value::from_usize(woken))
}
fn key(vm: &mut Vm, t: &TypedData, i: usize) -> At {
    (vm.buffer_id(t.buffer), t.offset + (i << shift(t.kind)))
}

enum Verdict {
    NotEqual,
    /// How long to wait, in milliseconds, and where.
    Wait(f64, At),
}
/// The part both kinds of waiting share: every check, in order.
fn prepare(vm: &mut Vm, c: &Call, blocking: bool) -> Res<Verdict> {
    let (t, len) = integers(vm, c.arg(vm, 0), true, false)?;
    if !vm.buf(t.buffer).shared {
        return Err(vm.type_error("The typed array must be on a SharedArrayBuffer"));
    }
    let i = index(vm, c.arg(vm, 1), len)?;
    let v = c.arg(vm, 2);
    let expected = if t.kind.is_big() {
        let n = vm.to_bigint(v)?;
        vm.big(n).to_u64_wrapping()
    } else {
        u64::from(vm.to_uint32(v)?)
    };
    let q = vm.to_number(c.arg(vm, 3))?;
    let timeout = if q.is_nan() {
        f64::INFINITY
    } else {
        q.max(0.0)
    };
    let may = |vm: &mut Vm| vm.waits.is_some_and(|w| (w.may)(vm));
    if blocking && !vm.agent_can_suspend && !may(vm) {
        return Err(vm.type_error("Atomics.wait cannot be called here"));
    }
    if read(vm, &Place { t, index: i })? != expected {
        return Ok(Verdict::NotEqual);
    }
    Ok(Verdict::Wait(timeout, key(vm, &t, i)))
}
fn wait(vm: &mut Vm, c: &Call) -> Res<Value> {
    match prepare(vm, c, true)? {
        Verdict::NotEqual => Ok(vm.new_str("not-equal")),
        Verdict::Wait(timeout, at) if timeout > 0.0 && vm.waits.is_some() => {
            let ticket = Ticket::new(vm.agents.line.clone(), at);
            let limit = Duration::try_from_secs_f64(timeout / 1000.0).ok();
            if vm.waits.is_some_and(|w| (w.park)(vm, ticket, limit)) {
                return Err(vm.park_here());
            }
            Err(vm.type_error("Atomics.wait cannot stand still within a native function"))
        }
        Verdict::Wait(timeout, _) if !vm.has_others() => {
            sleep(vm, timeout)?;
            Ok(vm.new_str("timed-out"))
        }
        Verdict::Wait(timeout, at) => {
            let how = wait_for_others(vm, timeout, at)?;
            Ok(vm.new_str(how))
        }
    }
}
/// Waits until another engine wakes this one or the time is up.
fn wait_for_others(vm: &mut Vm, timeout: f64, at: At) -> Res<&'static str> {
    let end = now() + timeout;
    let line = vm.agents.line.clone();
    let ticket = lock(&line).join(at);
    loop {
        if lock(&line).was_woken(ticket) {
            return Ok("ok");
        }
        let left = end - now();
        let late = vm.look();
        if left <= 0.0 || late.is_err() {
            lock(&line).leave(ticket);
        }
        if left <= 0.0 {
            return Ok("timed-out");
        }
        late?;
        let moment = Duration::from_secs_f64(left.min(1000.0) / 1000.0);
        let turn = vm.take_turns(Some(Instant::now() + moment));
        if turn.is_err() {
            lock(&line).leave(ticket);
            turn?;
        }
    }
}
/// Sleeps for the time given or until the script's own time is up.
fn sleep(vm: &mut Vm, timeout: f64) -> Res<()> {
    let start = Instant::now();
    let until = Duration::try_from_secs_f64(timeout / 1000.0)
        .ok()
        .and_then(|d| start.checked_add(d));
    if until.is_none() && vm.watch.deadline.is_none() {
        // The language would sleep for ever; an error is more useful.
        return Err(
            vm.type_error("Atomics.wait would never return: nothing else runs that could wake it")
        );
    }
    loop {
        let now = Instant::now();
        let left = until.map_or(MOMENT, |t| t.saturating_duration_since(now));
        if left.is_zero() {
            return Ok(());
        }
        vm.look()?;
        std::thread::sleep(left.min(MOMENT));
    }
}
/// How long it sleeps before it looks whether the script is to end.
const MOMENT: Duration = Duration::from_millis(20);
fn wait_async(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (is_async, value) = match prepare(vm, c, false)? {
        Verdict::NotEqual => (false, vm.new_str("not-equal")),
        Verdict::Wait(0.0, _) => (false, vm.new_str("timed-out")),
        Verdict::Wait(timeout, at) => {
            let promise: Obj = vm.new_promise();
            let list = vm.intr.atomics_waiters;
            let ticket = lock(&vm.agents.line).join(at);
            let ticket = Value::num(ticket as f64);
            for v in [ticket, promise.into(), Value::double(now() + timeout)] {
                vm.heap.push_elem(list, v);
            }
            if let Some(w) = vm.waits {
                vm.root(promise.into());
                let limit = Duration::try_from_secs_f64(timeout / 1000.0).ok();
                (w.later)(vm, limit);
            }
            (true, promise.into())
        }
    };
    let o = vm.new_object();
    let key = vm.intern("async");
    vm.put_new(o, key, is_async.into(), attr::ALL);
    let key = vm.intern("value");
    vm.put_new(o, key, value, attr::ALL);
    Ok(o.into())
}
