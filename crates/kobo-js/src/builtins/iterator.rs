//! `Iterator`, the lazy helpers on it, and the bridge that lets `for await`
//! walk an ordinary iterator.
//!
//! The language describes a helper such as `map` as a small generator. Here
//! each is a little machine instead: an [`IterData`] that says which helper it
//! is, how far it has come and what it needs, so that taking a step makes no
//! stack to put aside. One helper reading from another skips the
//! `{ value, done }` object between them, which nobody could have seen.

use super::error::set_beside_prototype;
use super::function::ordinary_has_instance;
use crate::atom::{sym, Atom, View};
use crate::data::{IterData, IterKind, Kind};
use crate::value::{Obj, Res, Str, Throw, Value};
use crate::vm::{Call, IterRec, Vm, DEPTH, MAX_SAFE, MAX_STRING};

pub(crate) fn init(vm: &mut Vm) {
    let proto = vm.new_object();
    vm.intr.iterator_proto = proto;
    let f = vm.def_class("Iterator", 0, construct, Obj::NONE);
    vm.intr.iterator = f;
    vm.write_lazy(f);
    vm.put_new(f, Atom::PROTOTYPE, proto.into(), 0);
    vm.def_fn(f, "concat", 0, concat);
    vm.def_fn(f, "from", 1, from);
    vm.def_fn(f, "zip", 1, zip);
    vm.def_fn(f, "zipKeyed", 1, zip_keyed);

    vm.def_accessor(
        proto,
        Atom::CONSTRUCTOR,
        Some(get_constructor),
        Some(set_constructor),
    );
    for (name, op, length) in [
        ("map", Op::Map, 1),
        ("filter", Op::Filter, 1),
        ("take", Op::Take, 1),
        ("drop", Op::Drop, 1),
        ("flatMap", Op::FlatMap, 1),
        ("chunks", Op::Chunks, 1),
        ("windows", Op::Windows, 1),
    ] {
        let run = match op {
            Op::Take | Op::Drop => limited,
            Op::Chunks | Op::Windows => grouped,
            _ => mapped,
        };
        vm.def_fn_data(proto, name, length, run, op as u32);
    }
    vm.def_fn(proto, "reduce", 1, reduce);
    vm.def_fn(proto, "toArray", 0, to_array);
    vm.def_fn(proto, "forEach", 1, for_each);
    vm.def_fn(proto, "some", 1, some);
    vm.def_fn(proto, "every", 1, every);
    vm.def_fn(proto, "find", 1, find);
    vm.def_fn(proto, "includes", 1, includes);
    vm.def_fn(proto, "join", 1, join);
    vm.def_symbol_fn(proto, sym::ITERATOR, "[Symbol.iterator]", 0, this_value);
    vm.def_symbol_fn(proto, sym::DISPOSE, "[Symbol.dispose]", 0, dispose);
    vm.def_accessor(proto, sym::TO_STRING_TAG, Some(get_tag), Some(set_tag));

    let helper = vm.new_with(proto, Kind::PLAIN);
    vm.intr.iterator_helper_proto = helper;
    let next = vm.def_fn(helper, "next", 0, helper_next);
    vm.intr.iterator_helper_next = next;
    vm.def_fn(helper, "return", 0, helper_return);
    vm.def_tag(helper, "Iterator Helper");

    let wrap = vm.new_with(proto, Kind::PLAIN);
    vm.intr.wrap_iterator_proto = wrap;
    vm.def_fn(wrap, "next", 0, wrap_next);
    vm.def_fn(wrap, "return", 0, wrap_return);

    let asynchronous = vm.new_object();
    vm.intr.async_iterator_proto = asynchronous;
    vm.def_symbol_fn(
        asynchronous,
        sym::ASYNC_ITERATOR,
        "[Symbol.asyncIterator]",
        0,
        this_value,
    );
    vm.def_symbol_fn(
        asynchronous,
        sym::ASYNC_DISPOSE,
        "[Symbol.asyncDispose]",
        0,
        async_dispose,
    );

    let bridge = vm.new_with(asynchronous, Kind::PLAIN);
    vm.intr.async_from_sync_proto = bridge;
    let close = vm.register(Atom::EMPTY, 1, reject_and_close);
    vm.def_fn_data(bridge, "next", 1, bridge_next, close);
    vm.def_fn_data(bridge, "return", 1, bridge_return, close);
    vm.def_fn_data(bridge, "throw", 1, bridge_throw, close);
    // No script can reach this object, so its elements are a safe place for
    // the functions that are the same at every step.
    let steps = [
        vm.new_native_data(Atom::EMPTY, 1, wrap_result, 0),
        vm.new_native_data(Atom::EMPTY, 1, wrap_result, 1),
        vm.new_native(Atom::EMPTY, 1, forget_result),
    ];
    let steps = steps.iter().map(|&f| f.into()).collect();
    vm.heap.obj_mut(bridge).set_elems(steps);
}

// ---- The constructor and the odd accessors ----

fn construct(vm: &mut Vm, c: &Call) -> Res<Value> {
    if !c.is_construct() {
        return Err(vm.type_error("Constructor Iterator requires 'new'"));
    }
    if c.new_target == Value::object(c.func) {
        return Err(vm.type_error("Iterator is meant to be extended, not constructed"));
    }
    let proto = vm.proto_from(c.new_target, |i| i.iterator_proto)?;
    Ok(vm.new_with(proto, Kind::PLAIN).into())
}

fn get_constructor(vm: &mut Vm, _: &Call) -> Res<Value> {
    Ok(vm.intr.iterator.into())
}
fn set_constructor(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (home, v) = (vm.intr.iterator_proto, c.arg(vm, 0));
    set_beside_prototype(vm, c.this, home, Atom::CONSTRUCTOR, v)?;
    Ok(Value::UNDEFINED)
}
fn get_tag(vm: &mut Vm, _: &Call) -> Res<Value> {
    Ok(vm.new_str("Iterator"))
}
fn set_tag(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (home, v) = (vm.intr.iterator_proto, c.arg(vm, 0));
    set_beside_prototype(vm, c.this, home, sym::TO_STRING_TAG, v)?;
    Ok(Value::UNDEFINED)
}

fn this_value(_: &mut Vm, c: &Call) -> Res<Value> {
    Ok(c.this)
}

fn dispose(vm: &mut Vm, c: &Call) -> Res<Value> {
    if let Some(f) = vm.method(c.this, Atom::RETURN)? {
        vm.call(f, c.this, &[])?;
    }
    Ok(Value::UNDEFINED)
}

// ---- The helpers' state ----

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
enum Op {
    /// `extra` holds the function in place 1. The count is the index.
    Map,
    Filter,
    /// The count is what is left, [`ENDLESS`] for no limit.
    Take,
    Drop,
    /// As `Map`; place 2 holds a scope with the inner iterator and its `next`.
    FlatMap,
    /// `target` is an array of methods and what to call them on, in turn. The
    /// count is the next pair; places 1 and 2 hold the current iterator and
    /// its `next`.
    Concat,
    /// `target` is an array of iterators and their `next` methods in turn, an
    /// iterator that is no longer open being undefined. Place 0 holds the keys
    /// or undefined, place 1 the padding, and the count is the [`Mode`].
    Zip,
    /// The count is the size.
    Chunks,
    /// The same; place 1 says whether a short window at the end counts, place
    /// 2 is an array with the last values.
    Windows,
}
const OPS: [Op; 9] = [
    Op::Map,
    Op::Filter,
    Op::Take,
    Op::Drop,
    Op::FlatMap,
    Op::Concat,
    Op::Zip,
    Op::Chunks,
    Op::Windows,
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
enum State {
    Start,
    /// Has given a value and waits to be asked again.
    Waiting,
    Running,
    Done,
}
const STATES: [State; 4] = [State::Start, State::Waiting, State::Running, State::Done];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Mode {
    Shortest,
    Longest,
    Strict,
}
const MODES: [Mode; 3] = [Mode::Shortest, Mode::Longest, Mode::Strict];

/// [`IterData::at`] of a helper: the state in the lowest byte, the operation
/// in the next, and a count above them.
const COUNT: u32 = 16;
/// The count that means infinity. Larger than any limit in use, all of which
/// are cut down to stay below it.
const ENDLESS: u64 = (1 << 48) - 1;

#[derive(Clone, Copy)]
struct Helper {
    op: Op,
    state: State,
    count: u64,
    target: Value,
    extra: [Value; 3],
}
impl Helper {
    fn below(&self) -> IterRec {
        IterRec {
            iter: self.target,
            next: self.extra[0],
        }
    }
}

fn new_helper(vm: &mut Vm, op: Op, target: Value, count: u64, extra: [Value; 3]) -> Value {
    let kind = match op {
        Op::Map | Op::Chunks | Op::Windows => IterKind::Map,
        Op::Filter => IterKind::Filter,
        Op::Take => IterKind::Take,
        Op::Drop => IterKind::Drop,
        Op::FlatMap => IterKind::FlatMap,
        Op::Concat => IterKind::Concat,
        Op::Zip if extra[0].is_undefined() => IterKind::Zip,
        Op::Zip => IterKind::ZipKeyed,
    };
    let at = count << COUNT | (op as u64) << 8;
    vm.heap.note(48);
    let proto = vm.intr.iterator_helper_proto;
    vm.new_with(
        proto,
        Kind::Iter(Box::new(IterData {
            kind,
            target,
            at,
            extra,
        })),
    )
    .into()
}

fn load(vm: &Vm, o: Obj) -> Option<Helper> {
    let Kind::Iter(d) = &vm.heap.obj(o).kind else {
        return None;
    };
    if !matches!(
        d.kind,
        IterKind::Map
            | IterKind::Filter
            | IterKind::Take
            | IterKind::Drop
            | IterKind::FlatMap
            | IterKind::Concat
            | IterKind::Zip
            | IterKind::ZipKeyed
    ) {
        return None;
    }
    Some(Helper {
        op: *OPS.get((d.at >> 8 & 0xFF) as usize)?,
        state: *STATES.get((d.at & 0xFF) as usize)?,
        count: d.at >> COUNT,
        target: d.target,
        extra: d.extra,
    })
}

fn data(vm: &mut Vm, o: Obj) -> Option<&mut IterData> {
    match &mut vm.heap.obj_mut(o).kind {
        Kind::Iter(d) => Some(d),
        _ => None,
    }
}
fn set_state(vm: &mut Vm, o: Obj, state: State) {
    if let Some(d) = data(vm, o) {
        d.at = d.at & !0xFF | state as u64;
    }
}
fn set_count(vm: &mut Vm, o: Obj, count: u64) {
    if let Some(d) = data(vm, o) {
        d.at = d.at & ((1 << COUNT) - 1) | count << COUNT;
    }
}
/// Ends a helper and lets go of everything it held.
fn finish(vm: &mut Vm, o: Obj) {
    if let Some(d) = data(vm, o) {
        d.at = d.at & 0xFF00 | State::Done as u64;
        d.target = Value::UNDEFINED;
        d.extra = [Value::UNDEFINED; 3];
    }
}

// ---- Stepping ----

/// The next value of an iterator, without a result object where the iterator
/// is one of the helpers here.
fn step(vm: &mut Vm, r: &IterRec) -> Res<Option<Value>> {
    if r.next == Value::object(vm.intr.iterator_helper_next) {
        if let Some(answer) = r.iter.as_object().and_then(|o| fast_step(vm, o)) {
            return answer;
        }
    }
    vm.iter_step(r)
}

/// Takes a step of a helper object whose `next` is known to be the library's.
/// `None` when this is not a helper, or so many are stacked up that the usual
/// way has to be taken, which knows how to complain.
pub(crate) fn fast_step(vm: &mut Vm, o: Obj) -> Option<Res<Option<Value>>> {
    if vm.depth + 4 >= DEPTH {
        return None;
    }
    load(vm, o)?;
    vm.depth += 1;
    let answer = resume(vm, o);
    vm.depth -= 1;
    Some(answer)
}

/// Whether there was another value, without looking at it.
fn skip(vm: &mut Vm, r: &IterRec) -> Res<bool> {
    let plain = [vm.intr.array_iterator_next, vm.intr.iterator_helper_next];
    if plain.iter().any(|&f| r.next == Value::object(f)) {
        return Ok(step(vm, r)?.is_some());
    }
    let res = vm.call(r.next, r.iter, &[])?;
    let Some(res) = res.as_object() else {
        return Err(vm.type_error("The iterator result is not an object"));
    };
    let done = vm.get(res, Atom::DONE)?;
    Ok(!vm.truthy(done))
}

/// What one step of a helper came to.
enum Step {
    Value(Value),
    /// A value after which there will be nothing to do and nothing to close.
    Last(Value),
    End,
}

/// Runs a helper to its next value.
fn resume(vm: &mut Vm, o: Obj) -> Res<Option<Value>> {
    let Some(h) = load(vm, o) else {
        return Err(vm.type_error("next was called on something that is not an Iterator Helper"));
    };
    match h.state {
        State::Running => return Err(running(vm)),
        State::Done => return Ok(None),
        State::Start | State::Waiting => {}
    }
    vm.root(o.into());
    set_state(vm, o, State::Running);
    match advance(vm, o, &h) {
        Ok(Step::Value(v)) => {
            set_state(vm, o, State::Waiting);
            Ok(Some(v))
        }
        Ok(Step::Last(v)) => {
            finish(vm, o);
            Ok(Some(v))
        }
        Ok(Step::End) => {
            finish(vm, o);
            Ok(None)
        }
        Err(e) => {
            finish(vm, o);
            Err(e)
        }
    }
}

fn running(vm: &mut Vm) -> Throw {
    vm.type_error("The iterator helper is already running")
}

/// While this runs the helper's state says so, which keeps scripts from
/// changing it: what was read from it at the start stays true and alive.
fn advance(vm: &mut Vm, o: Obj, h: &Helper) -> Res<Step> {
    let below = h.below();
    match h.op {
        Op::Map => {
            let Some(v) = step(vm, &below)? else {
                return Ok(Step::End);
            };
            set_count(vm, o, h.count + 1);
            let r = vm.call(
                h.extra[1],
                Value::UNDEFINED,
                &[v, Value::num(h.count as f64)],
            );
            close_if_failed(vm, &below, r).map(Step::Value)
        }
        Op::Filter => {
            let mut count = h.count;
            loop {
                let mark = vm.mark();
                let Some(v) = step(vm, &below)? else {
                    return Ok(Step::End);
                };
                let r = vm.call(h.extra[1], Value::UNDEFINED, &[v, Value::num(count as f64)]);
                let r = close_if_failed(vm, &below, r)?;
                count += 1;
                if vm.truthy(r) {
                    set_count(vm, o, count);
                    return Ok(Step::Value(v));
                }
                vm.release(mark);
                vm.tick()?;
            }
        }
        Op::Take => {
            if h.count == 0 {
                return vm.iter_close(&below, Ok(Step::End));
            }
            if h.count != ENDLESS {
                set_count(vm, o, h.count - 1);
            }
            Ok(step(vm, &below)?.map_or(Step::End, Step::Value))
        }
        Op::Drop => {
            let mut left = h.count;
            while left > 0 {
                let mark = vm.mark();
                if !skip(vm, &below)? {
                    return Ok(Step::End);
                }
                if left != ENDLESS {
                    left -= 1;
                }
                vm.release(mark);
                vm.tick()?;
            }
            if h.count != 0 {
                set_count(vm, o, 0);
            }
            Ok(step(vm, &below)?.map_or(Step::End, Step::Value))
        }
        Op::FlatMap => flat_map(vm, o, h),
        Op::Concat => next_of_all(vm, o, h),
        Op::Zip => next_of_each(vm, h),
        Op::Chunks => {
            let chunk = vm.new_array(Vec::new());
            while (vm.heap.obj(chunk).elems().len() as u64) < h.count {
                let mark = vm.mark();
                let Some(v) = step(vm, &below)? else {
                    let empty = vm.heap.obj(chunk).elems().is_empty();
                    return Ok(if empty {
                        Step::End
                    } else {
                        Step::Last(chunk.into())
                    });
                };
                push(vm, chunk, v)?;
                vm.release(mark);
            }
            Ok(Step::Value(chunk.into()))
        }
        Op::Windows => {
            let Some(last) = h.extra[2].as_object() else {
                return Ok(Step::End);
            };
            loop {
                let mark = vm.mark();
                let Some(v) = step(vm, &below)? else {
                    let n = vm.heap.obj(last).elems().len() as u64;
                    // Only a window that was never full has not been seen.
                    if h.extra[1] == Value::TRUE && n > 0 && n < h.count {
                        return Ok(Step::Last(last.into()));
                    }
                    return Ok(Step::End);
                };
                if vm.heap.obj(last).elems().len() as u64 == h.count {
                    vm.heap.obj_mut(last).shift_elem();
                }
                push(vm, last, v)?;
                let elems = vm.heap.obj(last).elems();
                if elems.len() as u64 == h.count {
                    let bytes = elems.len() * 8;
                    vm.reserve(bytes)?;
                    let window = vm.heap.obj(last).elems().to_vec();
                    return Ok(Step::Value(vm.new_array(window).into()));
                }
                vm.release(mark);
            }
        }
    }
}

/// `IfAbruptCloseIterator`
fn close_if_failed<T>(vm: &mut Vm, below: &IterRec, r: Res<T>) -> Res<T> {
    if r.is_err() {
        return vm.iter_close(below, r);
    }
    r
}

/// Adds an element to an array only the engine knows yet, minding the limits
/// when nothing else does.
fn push(vm: &mut Vm, array: Obj, v: Value) -> Res<()> {
    let len = vm.heap.obj(array).elems().len();
    if len >= 1 << 16 && len.is_power_of_two() {
        vm.reserve(len * 8)?;
    }
    vm.tick()?;
    vm.heap.push_elem(array, v);
    vm.heap.obj_mut(array).kind = Kind::Array(len as u32 + 1);
    Ok(())
}

fn flat_map(vm: &mut Vm, o: Obj, h: &Helper) -> Res<Step> {
    let below = h.below();
    let mut inner = inner_of(vm, h);
    let mut count = h.count;
    loop {
        let mark = vm.mark();
        if let Some(r) = inner {
            let v = step(vm, &r);
            if let Some(v) = close_if_failed(vm, &below, v)? {
                return Ok(Step::Value(v));
            }
        }
        let Some(v) = step(vm, &below)? else {
            return Ok(Step::End);
        };
        let r = vm.call(h.extra[1], Value::UNDEFINED, &[v, Value::num(count as f64)]);
        let r = r.and_then(|v| flattenable(vm, v, false));
        let r = close_if_failed(vm, &below, r)?;
        count += 1;
        set_count(vm, o, count);
        let scope = vm.heap.pair(r.iter, r.next);
        if let Some(d) = data(vm, o) {
            d.extra[2] = scope;
        }
        inner = Some(r);
        vm.release(mark);
        vm.tick()?;
    }
}

/// The iterator a `flatMap` is in the middle of.
fn inner_of(vm: &Vm, h: &Helper) -> Option<IterRec> {
    let scope = vm.heap.env(h.extra[2].as_env()?);
    Some(IterRec {
        iter: scope.get(0),
        next: scope.get(1),
    })
}

fn next_of_all(vm: &mut Vm, o: Obj, h: &Helper) -> Res<Step> {
    let Some(list) = h.target.as_object() else {
        return Ok(Step::End);
    };
    let mut current = IterRec {
        iter: h.extra[1],
        next: h.extra[2],
    };
    let mut at = h.count as usize;
    loop {
        let mark = vm.mark();
        if current.iter.is_object() {
            if let Some(v) = step(vm, &current)? {
                return Ok(Step::Value(v));
            }
        }
        let elems = vm.heap.obj(list).elems();
        let (Some(&method), Some(&item)) = (elems.get(at * 2), elems.get(at * 2 + 1)) else {
            return Ok(Step::End);
        };
        at += 1;
        set_count(vm, o, at as u64);
        current = vm.iter_from_method(item, method)?;
        if let Some(d) = data(vm, o) {
            d.extra[1] = current.iter;
            d.extra[2] = current.next;
        }
        vm.release(mark);
        vm.tick()?;
    }
}

// ---- next and return ----

fn helper_next(vm: &mut Vm, c: &Call) -> Res<Value> {
    let Some(o) = c.this.as_object() else {
        return Err(vm.type_error("next was called on something that is not an Iterator Helper"));
    };
    Ok(match resume(vm, o)? {
        Some(v) => vm.iter_result(v, false),
        None => vm.iter_result(Value::UNDEFINED, true),
    })
}

fn helper_return(vm: &mut Vm, c: &Call) -> Res<Value> {
    let Some((o, h)) = c.this.as_object().and_then(|o| Some((o, load(vm, o)?))) else {
        return Err(vm.type_error("return was called on something that is not an Iterator Helper"));
    };
    if h.state == State::Running {
        return Err(running(vm));
    }
    if h.state != State::Done {
        for v in [c.this, h.target, h.extra[0], h.extra[1], h.extra[2]] {
            vm.root(v);
        }
        let started = h.state == State::Waiting;
        // A helper that never ran is over before anything is closed; one that
        // was in the middle is running until it is.
        if started {
            set_state(vm, o, State::Running);
        } else {
            finish(vm, o);
        }
        let done = leave(vm, &h, started);
        if started {
            finish(vm, o);
        }
        done?;
    }
    Ok(vm.iter_result(Value::UNDEFINED, true))
}

/// Closes what a helper has open.
fn leave(vm: &mut Vm, h: &Helper, started: bool) -> Res<()> {
    match h.op {
        Op::Concat => {
            let current = IterRec {
                iter: h.extra[1],
                next: h.extra[2],
            };
            if started && current.iter.is_object() {
                return vm.iter_close(&current, Ok(()));
            }
            Ok(())
        }
        Op::Zip => match h.target.as_object() {
            Some(open) => close_all(vm, open, Ok(())),
            None => Ok(()),
        },
        Op::FlatMap => {
            let mut done = Ok(());
            if let Some(inner) = inner_of(vm, h).filter(|_| started) {
                done = vm.iter_close(&inner, done);
            }
            vm.iter_close(&h.below(), done)
        }
        _ => vm.iter_close(&h.below(), Ok(())),
    }
}

// ---- Making helpers ----

/// The object a method was called on. Its `next` is not read yet: that waits
/// until the arguments have been looked at.
fn this_iterator(vm: &mut Vm, c: &Call) -> Res<IterRec> {
    if !c.this.is_object() {
        return Err(vm.type_error("Iterator method called on something that is not an object"));
    }
    Ok(IterRec {
        iter: c.this,
        next: Value::UNDEFINED,
    })
}

/// `GetIteratorDirect`
fn read_next(vm: &mut Vm, r: &mut IterRec) -> Res<()> {
    r.next = vm.get_v(r.iter, Atom::NEXT)?;
    Ok(())
}

/// The receiver and the function argument of a method, checked in order.
fn with_function(vm: &mut Vm, c: &Call) -> Res<(IterRec, Value)> {
    let mut r = this_iterator(vm, c)?;
    let f = c.arg(vm, 0);
    let checked = vm.callable(f);
    close_if_failed(vm, &r, checked)?;
    read_next(vm, &mut r)?;
    Ok((r, f))
}

fn op_of(c: &Call) -> Op {
    OPS.get(c.data as usize).copied().unwrap_or(Op::Map)
}

/// `map`, `filter` and `flatMap`
fn mapped(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (r, f) = with_function(vm, c)?;
    Ok(new_helper(
        vm,
        op_of(c),
        r.iter,
        0,
        [r.next, f, Value::UNDEFINED],
    ))
}

/// `take` and `drop`
fn limited(vm: &mut Vm, c: &Call) -> Res<Value> {
    let mut r = this_iterator(vm, c)?;
    let limit = c.arg(vm, 0);
    let limit = vm.to_number(limit).and_then(|x| {
        let whole = x.trunc();
        if x.is_nan() || whole < 0.0 || (whole.is_finite() && whole > MAX_SAFE) {
            return Err(vm.range_error("The limit must be a whole number that is not negative"));
        }
        Ok(whole)
    });
    let limit = close_if_failed(vm, &r, limit)?;
    read_next(vm, &mut r)?;
    // Nobody lives to count to 2^48, so everything from there on is endless.
    let count = if limit >= ENDLESS as f64 {
        ENDLESS
    } else {
        limit as u64
    };
    Ok(new_helper(
        vm,
        op_of(c),
        r.iter,
        count,
        [r.next, Value::UNDEFINED, Value::UNDEFINED],
    ))
}

/// `chunks` and `windows`
fn grouped(vm: &mut Vm, c: &Call) -> Res<Value> {
    let mut r = this_iterator(vm, c)?;
    let size = c
        .arg(vm, 0)
        .as_num()
        .filter(|x| x.is_finite() && x.trunc() == *x);
    let size = match size {
        None => Err(vm.type_error("The size must be a whole number")),
        Some(x) if (1.0..=4_294_967_295.0).contains(&x) => Ok(x as u64),
        Some(_) => Err(vm.range_error("The size must be from 1 to 4294967295")),
    };
    let size = close_if_failed(vm, &r, size)?;
    let op = op_of(c);
    let mut extra = [Value::UNDEFINED; 3];
    if op == Op::Windows {
        let short = c.arg(vm, 1);
        let short = if short.is_undefined() || is_word(vm, short, "only-full") {
            Ok(false)
        } else if is_word(vm, short, "allow-partial") {
            Ok(true)
        } else {
            Err(vm.type_error("The second argument must be \"only-full\" or \"allow-partial\""))
        };
        extra[1] = close_if_failed(vm, &r, short)?.into();
        extra[2] = vm.new_array(Vec::new()).into();
    }
    read_next(vm, &mut r)?;
    extra[0] = r.next;
    Ok(new_helper(vm, op, r.iter, size, extra))
}

fn is_word(vm: &mut Vm, v: Value, word: &str) -> bool {
    v.as_string().is_some_and(|s| vm.heap.view(s).is_str(word))
}

// ---- Methods that run to the end ----

fn reduce(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (r, f) = with_function(vm, c)?;
    let mark = vm.mark();
    let (mut total, mut at) = if c.argc >= 2 {
        (c.arg(vm, 1), 0_u64)
    } else {
        match step(vm, &r)? {
            Some(v) => (v, 1),
            None => return Err(vm.type_error("Reduce of an empty iterator with no initial value")),
        }
    };
    loop {
        vm.release(mark);
        vm.root(total);
        let Some(v) = step(vm, &r)? else {
            return Ok(total);
        };
        let next = vm.call(f, Value::UNDEFINED, &[total, v, Value::num(at as f64)]);
        total = close_if_failed(vm, &r, next)?;
        at += 1;
        vm.tick()?;
    }
}

fn to_array(vm: &mut Vm, c: &Call) -> Res<Value> {
    let mut r = this_iterator(vm, c)?;
    read_next(vm, &mut r)?;
    let out = vm.new_array(Vec::new());
    loop {
        let mark = vm.mark();
        let Some(v) = step(vm, &r)? else {
            return Ok(out.into());
        };
        push(vm, out, v)?;
        vm.release(mark);
    }
}

/// Calls a function for every value until `stop` finds an answer in what it
/// returned; the iterator is then closed. `otherwise` is the answer at the
/// end.
fn search(
    vm: &mut Vm,
    c: &Call,
    otherwise: Value,
    stop: fn(bool, Value) -> Option<Value>,
) -> Res<Value> {
    let (r, f) = with_function(vm, c)?;
    let mut at = 0_u64;
    loop {
        let mark = vm.mark();
        let Some(v) = step(vm, &r)? else {
            return Ok(otherwise);
        };
        let answer = vm.call(f, Value::UNDEFINED, &[v, Value::num(at as f64)]);
        let answer = close_if_failed(vm, &r, answer)?;
        if let Some(found) = stop(vm.truthy(answer), v) {
            return vm.iter_close(&r, Ok(found));
        }
        at += 1;
        vm.release(mark);
        vm.tick()?;
    }
}

fn for_each(vm: &mut Vm, c: &Call) -> Res<Value> {
    search(vm, c, Value::UNDEFINED, |_, _| None)
}
fn some(vm: &mut Vm, c: &Call) -> Res<Value> {
    search(vm, c, Value::FALSE, |yes, _| yes.then_some(Value::TRUE))
}
fn every(vm: &mut Vm, c: &Call) -> Res<Value> {
    search(vm, c, Value::TRUE, |yes, _| (!yes).then_some(Value::FALSE))
}
fn find(vm: &mut Vm, c: &Call) -> Res<Value> {
    search(vm, c, Value::UNDEFINED, |yes, v| yes.then_some(v))
}

fn includes(vm: &mut Vm, c: &Call) -> Res<Value> {
    let mut r = this_iterator(vm, c)?;
    let skipped = c.arg(vm, 1);
    let left = if skipped.is_undefined() {
        Ok(0.0)
    } else {
        match skipped
            .as_num()
            .filter(|x| x.is_infinite() || x.trunc() == *x)
        {
            None => Err(vm.type_error("The number of elements to skip must be a whole number")),
            Some(x) if x < 0.0 || (x.is_finite() && x > MAX_SAFE) => {
                Err(vm.range_error("The number of elements to skip is out of range"))
            }
            Some(x) => Ok(x),
        }
    };
    let mut left = close_if_failed(vm, &r, left)?;
    read_next(vm, &mut r)?;
    let wanted = c.arg(vm, 0);
    loop {
        let mark = vm.mark();
        let Some(v) = step(vm, &r)? else {
            return Ok(Value::FALSE);
        };
        if left > 0.0 {
            left -= 1.0;
        } else if vm.same_value_zero(v, wanted) {
            return vm.iter_close(&r, Ok(Value::TRUE));
        }
        vm.release(mark);
        vm.tick()?;
    }
}

/// A string being put together, one byte per character while that is enough.
enum Text {
    Narrow(Vec<u8>),
    Wide(Vec<u16>),
}

fn add_text(vm: &mut Vm, text: &mut Text, s: Str) -> Res<()> {
    let (len, room) = match text {
        Text::Narrow(t) => (t.len(), t.capacity()),
        Text::Wide(t) => (t.len(), t.capacity()),
    };
    let more = vm.heap.str_len(s);
    if len + more > MAX_STRING {
        return Err(vm.range_error("Invalid string length"));
    }
    if len + more > room {
        vm.reserve((len + more) * 2)?;
    }
    match (&mut *text, vm.heap.view(s)) {
        (Text::Narrow(t), View::Latin1(s)) => t.extend_from_slice(s),
        (Text::Narrow(t), View::Wide(s)) => {
            let mut wide: Vec<u16> = Vec::with_capacity((t.len() + s.len()) * 2);
            wide.extend(t.iter().map(|&b| u16::from(b)));
            wide.extend_from_slice(s);
            *text = Text::Wide(wide);
        }
        (Text::Wide(t), s) => t.extend(s.units()),
    }
    Ok(())
}

fn join(vm: &mut Vm, c: &Call) -> Res<Value> {
    let mut r = this_iterator(vm, c)?;
    let between = c.arg(vm, 0);
    let between = if between.is_undefined() {
        Ok(vm.heap.char(b','))
    } else {
        vm.to_string(between)
    };
    let between = close_if_failed(vm, &r, between)?;
    read_next(vm, &mut r)?;
    let mut text = Text::Narrow(Vec::new());
    let mut first = true;
    loop {
        let mark = vm.mark();
        let Some(v) = step(vm, &r)? else { break };
        if !first {
            let added = add_text(vm, &mut text, between);
            close_if_failed(vm, &r, added)?;
        }
        first = false;
        if !v.is_nullish() {
            let added = vm.to_string(v).and_then(|s| add_text(vm, &mut text, s));
            close_if_failed(vm, &r, added)?;
        }
        vm.release(mark);
        vm.tick()?;
    }
    Ok(match text {
        Text::Narrow(t) => vm.new_latin1(t),
        Text::Wide(t) => vm.new_units(t),
    })
}

// ---- Iterator.from and Iterator.concat ----

/// `GetIteratorFlattenable`: an iterable's iterator, or the object itself as
/// one.
fn flattenable(vm: &mut Vm, v: Value, strings: bool) -> Res<IterRec> {
    if !(v.is_object() || strings && v.is_string()) {
        let t = vm.show(v);
        return Err(vm.type_error(&format!("{t} is not an object")));
    }
    let iter = match vm.method(v, sym::ITERATOR)? {
        None => v,
        Some(f) => vm.call(f, v, &[])?,
    };
    if !iter.is_object() {
        return Err(vm.type_error("The iterator is not an object"));
    }
    let next = vm.get_v(iter, Atom::NEXT)?;
    Ok(IterRec { iter, next })
}

fn from(vm: &mut Vm, c: &Call) -> Res<Value> {
    let v = c.arg(vm, 0);
    let r = flattenable(vm, v, true)?;
    let ctor = vm.intr.iterator;
    if ordinary_has_instance(vm, ctor.into(), r.iter)? {
        return Ok(r.iter);
    }
    let extra = [r.next, Value::UNDEFINED, Value::UNDEFINED];
    let data = IterData {
        kind: IterKind::Wrap,
        target: r.iter,
        at: 0,
        extra,
    };
    let proto = vm.intr.wrap_iterator_proto;
    Ok(vm.new_with(proto, Kind::Iter(Box::new(data))).into())
}

/// What an object of the given kind stands for.
fn underlying(vm: &mut Vm, v: Value, kind: IterKind) -> Res<IterRec> {
    if let Some(o) = v.as_object() {
        if let Kind::Iter(d) = &vm.heap.obj(o).kind {
            if d.kind == kind {
                return Ok(IterRec {
                    iter: d.target,
                    next: d.extra[0],
                });
            }
        }
    }
    Err(vm.type_error("The method was called on an iterator of another kind"))
}

fn wrap_next(vm: &mut Vm, c: &Call) -> Res<Value> {
    let r = underlying(vm, c.this, IterKind::Wrap)?;
    vm.call(r.next, r.iter, &[])
}

fn wrap_return(vm: &mut Vm, c: &Call) -> Res<Value> {
    let r = underlying(vm, c.this, IterKind::Wrap)?;
    match vm.method(r.iter, Atom::RETURN)? {
        Some(f) => vm.call(f, r.iter, &[]),
        None => Ok(vm.iter_result(Value::UNDEFINED, true)),
    }
}

fn concat(vm: &mut Vm, c: &Call) -> Res<Value> {
    let list = vm.new_array(Vec::new());
    for i in 0..c.argc {
        let item = c.arg(vm, i);
        if !item.is_object() {
            let t = vm.show(item);
            return Err(vm.type_error(&format!("{t} is not an object")));
        }
        let Some(method) = vm.method(item, sym::ITERATOR)? else {
            return Err(vm.type_error("The object is not iterable"));
        };
        push(vm, list, method)?;
        push(vm, list, item)?;
    }
    Ok(new_helper(
        vm,
        Op::Concat,
        list.into(),
        0,
        [Value::UNDEFINED; 3],
    ))
}

// ---- Iterator.zip and Iterator.zipKeyed ----

/// Closes the iterators in a list like [`Op::Zip`]'s, last one first
/// (`IteratorCloseAll`).
fn close_all<T>(vm: &mut Vm, open: Obj, result: Res<T>) -> Res<T> {
    let mut result = result;
    for i in (0..vm.heap.obj(open).elems().len() / 2).rev() {
        let r = rec_at(vm, open, i);
        if r.iter.is_object() {
            result = vm.iter_close(&r, result);
        }
    }
    result
}

/// `IfAbruptCloseIterators`
fn close_all_if_failed<T>(vm: &mut Vm, open: Obj, r: Res<T>) -> Res<T> {
    if r.is_err() {
        return close_all(vm, open, r);
    }
    r
}

fn rec_at(vm: &Vm, open: Obj, i: usize) -> IterRec {
    let elems = vm.heap.obj(open).elems();
    let at = |i: usize| elems.get(i).copied().unwrap_or(Value::UNDEFINED);
    IterRec {
        iter: at(i * 2),
        next: at(i * 2 + 1),
    }
}

/// Marks an iterator as no longer open. Its `next` may be running, so the
/// object stays protected.
fn shut(vm: &mut Vm, open: Obj, i: usize) {
    if let Some(v) = vm.heap.obj_mut(open).elem_mut(i * 2) {
        let old = std::mem::replace(v, Value::UNDEFINED);
        vm.root(old);
    }
}

fn next_of_each(vm: &mut Vm, h: &Helper) -> Res<Step> {
    let Some(open) = h.target.as_object() else {
        return Ok(Step::End);
    };
    let mode = MODES
        .get(h.count as usize)
        .copied()
        .unwrap_or(Mode::Shortest);
    let n = vm.heap.obj(open).elems().len() / 2;
    if n == 0 {
        return Ok(Step::End);
    }
    let results = vm.new_array(Vec::new());
    for i in 0..n {
        let mark = vm.mark();
        let r = rec_at(vm, open, i);
        let mut value = None;
        if r.iter.is_object() {
            match step(vm, &r) {
                Err(e) => {
                    shut(vm, open, i);
                    return close_all(vm, open, Err(e));
                }
                Ok(Some(v)) => value = Some(v),
                Ok(None) => {
                    shut(vm, open, i);
                    match mode {
                        Mode::Shortest => return close_all(vm, open, Ok(Step::End)),
                        Mode::Strict => return all_ended(vm, open, i, n),
                        Mode::Longest => {
                            if (0..n).all(|k| !rec_at(vm, open, k).iter.is_object()) {
                                return Ok(Step::End);
                            }
                        }
                    }
                }
            }
        }
        let value = value.unwrap_or_else(|| {
            let padding = h.extra[1].as_object();
            padding
                .and_then(|p| vm.heap.obj(p).elems().get(i).copied())
                .unwrap_or(Value::UNDEFINED)
        });
        push(vm, results, value)?;
        vm.release(mark);
    }
    let Some(keys) = h.extra[0].as_object() else {
        return Ok(Step::Value(results.into()));
    };
    let o = vm.new_with(Obj::NONE, Kind::PLAIN);
    for i in 0..n {
        let key = vm
            .heap
            .obj(keys)
            .elems()
            .get(i)
            .copied()
            .unwrap_or(Value::UNDEFINED);
        let key = vm.to_key(key)?;
        let v = vm.heap.obj(results).elems()[i];
        vm.create_data_or_throw(o, key, v)?;
    }
    Ok(Step::Value(o.into()))
}

/// In strict mode iterator `i` has ended. It must have been the first, and
/// all the others must end now too.
fn all_ended(vm: &mut Vm, open: Obj, i: usize, n: usize) -> Res<Step> {
    let mut even = i == 0;
    for k in 1..n {
        if !even {
            break;
        }
        let r = rec_at(vm, open, k);
        match skip(vm, &r) {
            Ok(false) => shut(vm, open, k),
            Ok(true) => even = false,
            Err(e) => {
                shut(vm, open, k);
                return close_all(vm, open, Err(e));
            }
        }
    }
    if even {
        return Ok(Step::End);
    }
    let e = vm.type_error("The iterators did not end at the same time");
    close_all(vm, open, Err(e))
}

/// The options of `zip` and `zipKeyed`: the mode and the padding option.
fn zip_options(vm: &mut Vm, options: Value) -> Res<(Mode, Value)> {
    if options.is_undefined() {
        return Ok((Mode::Shortest, Value::UNDEFINED));
    }
    let Some(options) = options.as_object() else {
        return Err(vm.type_error("The options must be an object"));
    };
    let word = vm.get(options, Atom::MODE)?;
    let mode = if word.is_undefined() || is_word(vm, word, "shortest") {
        Mode::Shortest
    } else if is_word(vm, word, "longest") {
        Mode::Longest
    } else if is_word(vm, word, "strict") {
        Mode::Strict
    } else {
        return Err(vm.type_error("The mode must be \"shortest\", \"longest\" or \"strict\""));
    };
    let mut padding = Value::UNDEFINED;
    if mode == Mode::Longest {
        padding = vm.get(options, Atom::PADDING)?;
        if !padding.is_undefined() && !padding.is_object() {
            return Err(vm.type_error("The padding must be an object"));
        }
    }
    Ok((mode, padding))
}

fn add_open(vm: &mut Vm, open: Obj, r: &IterRec) -> Res<()> {
    push(vm, open, r.iter)?;
    push(vm, open, r.next)
}

fn zip(vm: &mut Vm, c: &Call) -> Res<Value> {
    let iterables = c.arg(vm, 0);
    if !iterables.is_object() {
        return Err(vm.type_error("Iterator.zip needs an iterable object"));
    }
    let options = c.arg(vm, 1);
    let (mode, padding) = zip_options(vm, options)?;
    let open = vm.new_array(Vec::new());
    let input = vm.iter_open(iterables)?;
    loop {
        let mark = vm.mark();
        let item = step(vm, &input);
        let Some(item) = close_all_if_failed(vm, open, item)? else {
            break;
        };
        let r = flattenable(vm, item, false);
        if r.is_err() {
            let r = close_all(vm, open, r);
            return vm.iter_close(&input, r).map(|_| Value::UNDEFINED);
        }
        add_open(vm, open, &r?)?;
        vm.release(mark);
    }
    let n = vm.heap.obj(open).elems().len() / 2;
    let fill = vm.new_array(Vec::new());
    if mode == Mode::Longest && !padding.is_undefined() {
        let r = vm.iter_open(padding);
        let r = close_all_if_failed(vm, open, r)?;
        let mut ended = false;
        for _ in 0..n {
            let mark = vm.mark();
            let v = step(vm, &r);
            let Some(v) = close_all_if_failed(vm, open, v)? else {
                ended = true;
                break;
            };
            push(vm, fill, v)?;
            vm.release(mark);
        }
        if !ended {
            let closed = vm.iter_close(&r, Ok(()));
            close_all_if_failed(vm, open, closed)?;
        }
    }
    Ok(new_helper(
        vm,
        Op::Zip,
        open.into(),
        mode as u64,
        [Value::UNDEFINED, fill.into(), Value::UNDEFINED],
    ))
}

fn zip_keyed(vm: &mut Vm, c: &Call) -> Res<Value> {
    let Some(iterables) = c.arg(vm, 0).as_object() else {
        return Err(vm.type_error("Iterator.zipKeyed needs an object"));
    };
    let options = c.arg(vm, 1);
    let (mode, padding) = zip_options(vm, options)?;
    let open = vm.new_array(Vec::new());
    let keys = vm.new_array(Vec::new());
    let mut names = Vec::new();
    for key in vm.own_keys(iterables)? {
        let mark = vm.mark();
        let found = keyed_iterator(vm, iterables, key);
        if let Some(r) = close_all_if_failed(vm, open, found)? {
            let name = vm.atom_value(key);
            push(vm, keys, name)?;
            names.push(key);
            add_open(vm, open, &r)?;
        }
        vm.release(mark);
    }
    let fill = vm.new_array(Vec::new());
    if let Some(padding) = padding.as_object() {
        for key in names {
            let v = vm.get(padding, key);
            let v = close_all_if_failed(vm, open, v)?;
            push(vm, fill, v)?;
        }
    }
    Ok(new_helper(
        vm,
        Op::Zip,
        open.into(),
        mode as u64,
        [keys.into(), fill.into(), Value::UNDEFINED],
    ))
}

fn keyed_iterator(vm: &mut Vm, o: Obj, key: Atom) -> Res<Option<IterRec>> {
    if !vm.get_own(o, key)?.is_some_and(|p| p.enumerable()) {
        return Ok(None);
    }
    let v = vm.get(o, key)?;
    if v.is_undefined() {
        return Ok(None);
    }
    flattenable(vm, v, false).map(Some)
}

// ---- Asynchronous iterators ----

/// Turns a failure into a rejected promise, except when a limit ended the
/// script.
fn rejected(vm: &mut Vm, promise: Obj, t: Throw) -> Res<Value> {
    if t.is_stopped() {
        return Err(t);
    }
    vm.reject_promise(promise, t.0);
    Ok(promise.into())
}

/// One of the functions kept in the bridge's prototype.
fn shared_step(vm: &Vm, i: usize) -> Value {
    vm.heap.obj(vm.intr.async_from_sync_proto).elems()[i]
}

fn async_dispose(vm: &mut Vm, c: &Call) -> Res<Value> {
    let promise = vm.new_promise();
    let settled = (|| {
        let Some(f) = vm.method(c.this, Atom::RETURN)? else {
            return Ok(None);
        };
        let r = vm.call(f, c.this, &[])?;
        vm.promise_resolve(r).map(Some)
    })();
    match settled {
        Err(t) => return rejected(vm, promise, t),
        Ok(None) => vm.resolve_promise(promise, Value::UNDEFINED),
        Ok(Some(p)) => {
            let then = shared_step(vm, 2);
            vm.perform_then(p, then, Value::UNDEFINED, promise.into());
        }
    }
    Ok(promise.into())
}

fn forget_result(_: &mut Vm, _: &Call) -> Res<Value> {
    Ok(Value::UNDEFINED)
}

/// `CreateAsyncFromSyncIterator`
pub(crate) fn async_from_sync(vm: &mut Vm, sync: IterRec) -> Res<IterRec> {
    let extra = [sync.next, Value::UNDEFINED, Value::UNDEFINED];
    let data = IterData {
        kind: IterKind::AsyncFromSync,
        target: sync.iter,
        at: 0,
        extra,
    };
    let proto = vm.intr.async_from_sync_proto;
    let iter = vm.new_with(proto, Kind::Iter(Box::new(data)));
    let next = vm.get(iter, Atom::NEXT)?;
    Ok(IterRec {
        iter: iter.into(),
        next,
    })
}

fn bridge_next(vm: &mut Vm, c: &Call) -> Res<Value> {
    let r = underlying(vm, c.this, IterKind::AsyncFromSync)?;
    let promise = vm.new_promise();
    let args = c.args(vm);
    let result = vm.call(r.next, r.iter, &args[..args.len().min(1)]);
    carry_on(vm, c, promise, &r, result, true)
}

fn bridge_return(vm: &mut Vm, c: &Call) -> Res<Value> {
    let r = underlying(vm, c.this, IterKind::AsyncFromSync)?;
    let promise = vm.new_promise();
    let args = c.args(vm);
    let result = match vm.method(r.iter, Atom::RETURN) {
        Err(t) => Err(t),
        Ok(None) => {
            let done = vm.iter_result(c.arg(vm, 0), true);
            vm.resolve_promise(promise, done);
            return Ok(promise.into());
        }
        Ok(Some(f)) => vm.call(f, r.iter, &args[..args.len().min(1)]),
    };
    carry_on(vm, c, promise, &r, result, false)
}

fn bridge_throw(vm: &mut Vm, c: &Call) -> Res<Value> {
    let r = underlying(vm, c.this, IterKind::AsyncFromSync)?;
    let promise = vm.new_promise();
    let args = c.args(vm);
    let result = match vm.method(r.iter, Atom::THROW) {
        Err(t) => Err(t),
        Ok(None) => {
            // There is no way to tell the iterator, so it is closed instead.
            let closed = vm.iter_close(&r, Ok(()));
            let t = match closed {
                Err(t) => t,
                Ok(()) => vm.type_error("The iterator does not have a throw method"),
            };
            return rejected(vm, promise, t);
        }
        Ok(Some(f)) => vm.call(f, r.iter, &args[..args.len().min(1)]),
    };
    carry_on(vm, c, promise, &r, result, true)
}

/// `AsyncFromSyncIteratorContinuation`: waits for the value inside a
/// synchronous result and settles `promise` with a result around it.
fn carry_on(
    vm: &mut Vm,
    c: &Call,
    promise: Obj,
    r: &IterRec,
    result: Res<Value>,
    close: bool,
) -> Res<Value> {
    let parts = result.and_then(|v| {
        let Some(o) = v.as_object() else {
            return Err(vm.type_error("The iterator result is not an object"));
        };
        let done = vm.get(o, Atom::DONE)?;
        let done = vm.truthy(done);
        Ok((done, vm.get(o, Atom::VALUE)?))
    });
    let (done, value) = match parts {
        Ok(parts) => parts,
        Err(t) => return rejected(vm, promise, t),
    };
    let mut wrapped = vm.promise_resolve(value);
    if !done && close {
        wrapped = close_if_failed(vm, r, wrapped);
    }
    let wrapped = match wrapped {
        Ok(p) => p,
        Err(t) => return rejected(vm, promise, t),
    };
    let on_rejected = if done || !close {
        Value::UNDEFINED
    } else {
        vm.new_closure(c.data, vec![r.iter, r.next]).into()
    };
    let on_fulfilled = shared_step(vm, usize::from(done));
    vm.perform_then(wrapped, on_fulfilled, on_rejected, promise.into());
    Ok(promise.into())
}

fn wrap_result(vm: &mut Vm, c: &Call) -> Res<Value> {
    let v = c.arg(vm, 0);
    Ok(vm.iter_result(v, c.data == 1))
}

fn reject_and_close(vm: &mut Vm, c: &Call) -> Res<Value> {
    let r = IterRec {
        iter: vm.captured(c, 0),
        next: vm.captured(c, 1),
    };
    let reason = c.arg(vm, 0);
    vm.iter_close(&r, Err(Throw(reason)))
}
