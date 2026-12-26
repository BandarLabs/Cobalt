//! Runs register code.
//!
//! One loop runs every script function, whoever called it: a call from one
//! script function to another only pushes a [`Frame`], so recursion in a
//! script does not use the machine's stack. The loop is entered anew only
//! when native code calls back into a script.
//!
//! Registers of all running functions share one array. A caller puts the
//! function, `this` and the arguments side by side at the top of its own
//! registers, and the callee's registers start right at the first argument.

use crate::atom::Atom;
use crate::builtins;
use crate::code::{ArgsObject, Code, Op, ADDS, GETTER, LEXICAL, MISSING, NO_FIELDS, OWN, R, SELF};
use crate::data::{GenData, GenKind, GenState, Kind, Mapped, ResumeKind};
use crate::decorators::Step;
use crate::fast::{self, After, Exit};
use crate::heap::{flag, Marker, Object};
use crate::ops::{Arith, Got};
use crate::room::Room;
use crate::shape::{attr, ShapeId};
use crate::value::{Env, Obj, Res, Throw, Value};
use crate::vm::{Call, Vm, DEPTH, ROOM, STACK};
use std::cell::Cell;
use std::rc::Rc;

/// How a frame gives control back, besides plainly returning to a script.
pub(crate) mod mode {
    /// Called with `new`: a result that is no object is replaced by `this`.
    pub const CONSTRUCT: u8 = 1;
    /// Native code is waiting: leaving the frame leaves the loop.
    pub const ENTRY: u8 = 2;
    /// A generator stepped by a script's `next()`: results get wrapped.
    pub const RESULT: u8 = 4;
    /// A generator stepped by a `for ... of`: no result objects.
    pub const STEP: u8 = 8;
    pub const ASYNC: u8 = 16;
    pub const GEN: u8 = 32;
    /// Continued after a wait: the caller has the promise already.
    pub const RESUMED: u8 = 64;
    /// Called with `new` from another realm, the last of those in
    /// `Vm::entered`.
    pub const FOREIGN: u8 = 128;
}

/// One running function. Thirty-two bytes, so that finding one is a shift.
#[derive(Clone, Copy)]
pub(crate) struct Frame {
    /// The function's number, whose code stays in `Vm::funcs`.
    pub func: u32,
    pub pc: u32,
    pub base: u32,
    pub env: Env,
    pub gen: Obj,
    /// [`Obj::NONE`] when it was called without `new`.
    pub new_target: Obj,
    /// The caller's register for the result.
    pub dst: R,
    /// With [`mode::STEP`], the caller's iterator registers.
    pub rec: R,
    /// How many registers it has.
    pub regs: R,
    pub flags: u8,
}
impl Frame {
    pub const EMPTY: Frame = Frame {
        func: 0,
        pc: 0,
        base: 0,
        env: Env::NONE,
        gen: Obj::NONE,
        new_target: Obj::NONE,
        dst: 0,
        rec: 0,
        regs: 0,
        flags: 0,
    };
    pub fn new_target(&self) -> Value {
        if self.flags == 0 || self.new_target.is_none() {
            Value::UNDEFINED
        } else {
            self.new_target.into()
        }
    }
    pub fn trace(&self, m: &mut Marker) {
        m.env(self.env);
        if self.flags != 0 {
            m.object(self.gen);
            m.object(self.new_target);
        }
    }
}

/// The running functions, innermost last. Places for more are ready in front
/// of them, so that a call only fills one in.
pub(crate) struct Frames {
    pub list: Vec<Frame>,
    pub count: usize,
}
impl Frames {
    pub fn new() -> Frames {
        Frames {
            list: vec![Frame::EMPTY; 64],
            count: 0,
        }
    }
    pub fn len(&self) -> usize {
        self.count
    }
    pub fn is_empty(&self) -> bool {
        self.count == 0
    }
    #[inline(always)]
    pub fn last(&self) -> Option<&Frame> {
        self.list.get(self.count.wrapping_sub(1))
    }
    #[inline(always)]
    pub fn last_mut(&mut self) -> Option<&mut Frame> {
        self.list.get_mut(self.count.wrapping_sub(1))
    }
    pub fn push(&mut self, f: Frame) {
        if self.count == self.list.len() {
            let more = self.list.len();
            self.list.resize(more * 2, Frame::EMPTY);
        }
        self.list[self.count] = f;
        self.count += 1;
    }
    pub fn pop(&mut self) -> Option<Frame> {
        let f = self.last().copied()?;
        self.count -= 1;
        Some(f)
    }
    pub fn iter(&self) -> std::slice::Iter<'_, Frame> {
        self.list[..self.count].iter()
    }
}

/// How a function that native code ran handed control back.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Signal {
    Return,
    Yield,
    /// Yielded a finished result object, which is passed on as it is.
    YieldRaw,
    Await,
}

enum Unwound {
    Caught,
    Out(Res<Value>),
}

/// A function that is not bound, `this`, its arguments and what `new` asks for.
type Unbound = (Obj, Value, Vec<Value>, Option<Obj>);

impl Vm {
    /// Runs the newest frame until it is left. With `thrown`, it starts by
    /// throwing there.
    pub(crate) fn run(&mut self, thrown: Option<Throw>) -> Res<Value> {
        let codes = Rc::clone(&self.codes);
        let stack = Rc::clone(&self.stack);
        let mark = self.mark();
        let outer = (self.run_mark, self.base, self.env);
        self.run_mark = mark;
        let mut thrown = thrown;
        let result = loop {
            if let Some(t) = thrown.take() {
                if let Unwound::Out(r) = self.unwind(t) {
                    break r;
                }
            }
            self.release(mark);
            let Some(frame) = self.frames.last() else {
                break Ok(Value::UNDEFINED);
            };
            let (func, pc) = (frame.func, frame.pc);
            (self.base, self.env) = (frame.base, frame.env);
            // Code beyond what the table holds is kept alive from here.
            let own;
            let code: &Code = match codes.get(func) {
                Some(code) => code,
                None => match &self.funcs[func as usize].code {
                    Some(code) => {
                        own = Rc::clone(code);
                        &own
                    }
                    None => break Ok(Value::UNDEFINED),
                },
            };
            let words = code.head.warm(&code.ops, pc);
            match fast::enter(self, code, words, pc, &codes, &stack) {
                Exit::Switch => {}
                Exit::Throw => thrown = self.pending.take(),
                Exit::Done => break self.result,
            }
        };
        (self.run_mark, self.base, self.env) = outer;
        result
    }

    /// Does one step the thorough way, whatever its operands are. Gives the
    /// place of the next one, unless another function runs now.
    #[allow(clippy::too_many_lines, clippy::cognitive_complexity)]
    #[inline(never)]
    pub(crate) fn step(&mut self, code: &Code, at: u32) -> After {
        let mark = self.run_mark;
        let fp = self.frames.len() - 1;
        let ops = &code.ops[..];
        let base = self.base as usize;
        // The quick steps leave this alone.
        self.sp = base + code.regs as usize;
        let mut env = self.env;
        let mut pc = at as usize;
        {
            macro_rules! r {
                ($r:expr) => {
                    self.stack.get(base + $r as usize)
                };
            }
            macro_rules! w {
                ($r:expr, $v:expr) => {{
                    let v = $v;
                    self.stack.set(base + $r as usize, v);
                }};
            }
            macro_rules! save {
                () => {
                    self.frames.list[fp].pc = pc as u32
                };
            }
            macro_rules! fail {
                ($e:expr) => {{
                    save!();
                    self.pending = Some($e);
                    return After::THROW;
                }};
            }
            // Something that may run a script or fail: the place is noted
            // first, for traces and for finding the handler.
            macro_rules! slow {
                ($e:expr) => {{
                    save!();
                    match $e {
                        Ok(v) => v,
                        Err(t) => {
                            self.pending = Some(t);
                            return After::THROW;
                        }
                    }
                }};
            }
            macro_rules! poll {
                () => {
                    self.heap.poll -= 1;
                    if self.heap.poll <= 0 {
                        slow!(self.poll());
                        if self.wants_rest() {
                            // This instruction has done nothing so far.
                            self.frames.list[fp].pc = pc as u32 - 1;
                            self.put_by(None);
                            return After::DONE;
                        }
                    }
                };
            }
            macro_rules! take_jump {
                () => {
                    match ops[pc] {
                        Op::Jump { to } => pc = to as usize,
                        // Round a loop once more, as `Op::Loop` itself does.
                        Op::Loop { to } => {
                            pc += 1;
                            poll!();
                            self.heap.temps.truncate(mark);
                            pc = to as usize;
                        }
                        _ => {}
                    }
                };
            }
            // Takes the jump after a test when it came out as wanted.
            macro_rules! branch {
                ($cond:expr, $want:expr) => {
                    if $cond == $want {
                        take_jump!();
                    } else {
                        pc += 1;
                    }
                };
            }
            macro_rules! arith {
                ($dst:expr, $a:expr, $b:expr, $int:ident, $f:tt, $op:expr) => {{
                    let (x, y) = (r!($a), r!($b));
                    if let Some((i, j)) = Value::both_int(x, y) {
                        w!($dst, match i.$int(j) {
                            Some(n) => Value::int(n),
                            None => Value::double(f64::from(i) $f f64::from(j)),
                        });
                    } else if let Some((p, q)) = Value::both_num(x, y) {
                        w!($dst, Value::double(p $f q));
                    } else {
                        let v = slow!(self.arith($op, x, y));
                        w!($dst, v);
                    }
                }};
            }
            macro_rules! arith_i {
                ($dst:expr, $a:expr, $n:expr, $int:ident, $f:tt, $op:expr) => {{
                    let x = r!($a);
                    let j = i32::from($n);
                    if let Some(i) = x.as_int() {
                        w!($dst, match i.$int(j) {
                            Some(n) => Value::int(n),
                            None => Value::double(f64::from(i) $f f64::from(j)),
                        });
                    } else if let Some(p) = x.as_num() {
                        w!($dst, Value::double(p $f f64::from(j)));
                    } else {
                        let v = slow!(self.arith($op, x, Value::int(j)));
                        w!($dst, v);
                    }
                }};
            }
            macro_rules! bits {
                ($dst:expr, $x:expr, $y:expr, |$i:ident, $j:ident| $e:expr, $op:expr) => {{
                    let (x, y) = ($x, $y);
                    if let Some(($i, $j)) = Value::both_int(x, y) {
                        w!($dst, $e);
                    } else if let Some((p, q)) = Value::both_num(x, y) {
                        let ($i, $j) = (crate::number::to_int32(p), crate::number::to_int32(q));
                        w!($dst, $e);
                    } else {
                        let v = slow!(self.arith($op, x, y));
                        w!($dst, v);
                    }
                }};
            }
            macro_rules! compare {
                ($a:expr, $b:expr, $f:tt, $slow:ident) => {{
                    let (x, y) = ($a, $b);
                    if let Some((i, j)) = Value::both_int(x, y) {
                        i $f j
                    } else if let Some((p, q)) = Value::both_num(x, y) {
                        p $f q
                    } else {
                        slow!(self.$slow(x, y))
                    }
                }};
            }
            macro_rules! strict_eq {
                ($a:expr, $b:expr) => {{
                    let (x, y) = ($a, $b);
                    if let Some((i, j)) = Value::both_int(x, y) {
                        i == j
                    } else {
                        self.strict_equals(x, y)
                    }
                }};
            }
            // The callee takes the place of the frame that calls it, which has
            // nothing left to do but return. Goes on where the callee is not
            // a function of the script's own.
            macro_rules! tail_call {
                ($a:expr, $argc:expr) => {{
                    let flags = self.frames.list[fp].flags;
                    let callee = self.stack.get($a).as_object();
                    if let Some(o) = callee.filter(|&o| !self.is_foreign(o)) {
                        if let (Kind::Closure { func, env, .. }, 0) =
                            (&self.heap.obj(o).kind, flags & !mode::ENTRY)
                        {
                            let (func, env, argc) = (*func, *env, $argc);
                            let to = match code.args_object {
                                ArgsObject::Kept(_) => base - 4 - self.frames.list[fp].rec as usize,
                                _ => base - 2,
                            };
                            self.stack.shift($a, 2 + argc, to);
                            let back = self.frames.pop().map_or(0, |f| f.dst);
                            if let Err(t) = self.push_frame(
                                o,
                                func,
                                env,
                                to,
                                argc,
                                back,
                                Value::UNDEFINED,
                                flags,
                            ) {
                                if flags & mode::ENTRY != 0 {
                                    self.sp = to;
                                    self.result = Err(t);
                                    return After::DONE;
                                }
                                self.pending = Some(t);
                                return After::THROW;
                            }
                            return After::SWITCH;
                        }
                    }
                }};
            }
            macro_rules! scope {
                ($depth:expr) => {{
                    let mut e = env;
                    for _ in 0..$depth {
                        e = self.heap.env(e).parent;
                    }
                    e
                }};
            }
            macro_rules! set_env {
                ($e:expr) => {{
                    env = $e;
                    self.env = env;
                    self.frames.list[fp].env = env;
                }};
            }
            // Reads a named property, by what the place remembers if it can.
            // An accessor written in script is run in this very loop.
            macro_rules! field {
                ($dst:expr, $v:expr, $site:expr) => {{
                    let v = $v;
                    let site = &code.sites[$site as usize];
                    'found: {
                        if let Some(o) = v.as_object() {
                            let c = site.cache.get();
                            let ob = self.heap.obj(o);
                            if ob.shape == c.shape {
                                if c.holder == OWN {
                                    let x = ob.slot(c.slot);
                                    w!($dst, x);
                                    break 'found;
                                }
                                if c.slot < MISSING
                                    && c.holder < SELF
                                    && c.epoch == self.heap.shapes.epoch
                                {
                                    let x = self.heap.obj(Obj(c.holder)).slot(c.slot);
                                    w!($dst, x);
                                    break 'found;
                                }
                            }
                        }
                        match slow!(self.get_cached(v, site)) {
                            Got::Value(x) => w!($dst, x),
                            Got::Getter(f) => {
                                let at = self.sp;
                                if at + 8 > STACK {
                                    fail!(self.too_deep());
                                }
                                self.stack.set(at, f);
                                self.stack.set(at + 1, v);
                                if slow!(self.start(at, 0, $dst)) {
                                    return After::SWITCH;
                                }
                            }
                        }
                    }
                }};
            }

            let op = ops[pc];
            pc += 1;
            'one: {
                match op {
                    Op::Nop | Op::Debugger => {}
                    Op::Move { dst, src } => w!(dst, r!(src)),
                    Op::Int { dst, n } => w!(dst, Value::int(n)),
                    Op::Const { dst, at } => w!(dst, code.consts[at as usize]),
                    Op::Str { dst, atom } => w!(dst, Value::string(self.heap.name(atom))),
                    Op::BigInt { dst, at } => {
                        let (atom, made) = &code.rare().bigs[at as usize];
                        if made.get().is_undefined() {
                            made.set(self.big_literal(*atom));
                        }
                        w!(dst, made.get());
                    }
                    Op::Undef { dst } => w!(dst, Value::UNDEFINED),
                    Op::Null { dst } => w!(dst, Value::NULL),
                    Op::Bool { dst, b } => w!(dst, Value::bool(b)),
                    Op::Empty { dst } => w!(dst, Value::EMPTY),
                    Op::Undefs { dst, n } => {
                        let at = base + dst as usize;
                        for i in 0..n as usize {
                            self.stack.set(at + i, Value::UNDEFINED);
                        }
                    }

                    Op::Add { dst, a, b } => {
                        let (x, y) = (r!(a), r!(b));
                        if let Some((i, j)) = Value::both_int(x, y) {
                            w!(
                                dst,
                                match i.checked_add(j) {
                                    Some(n) => Value::int(n),
                                    None => Value::double(f64::from(i) + f64::from(j)),
                                }
                            );
                        } else if let Some((p, q)) = Value::both_num(x, y) {
                            w!(dst, Value::double(p + q));
                        } else {
                            let v = slow!(self.add_values(x, y));
                            w!(dst, v);
                        }
                    }
                    Op::Sub { dst, a, b } => arith!(dst, a, b, checked_sub, -, Arith::Sub),
                    Op::Mul { dst, a, b } => {
                        let (x, y) = (r!(a), r!(b));
                        if let Some((i, j)) = Value::both_int(x, y) {
                            w!(
                                dst,
                                match i.checked_mul(j) {
                                    Some(n) if n != 0 || (i | j) >= 0 => Value::int(n),
                                    _ => Value::double(f64::from(i) * f64::from(j)),
                                }
                            );
                        } else if let Some((p, q)) = Value::both_num(x, y) {
                            w!(dst, Value::double(p * q));
                        } else {
                            let v = slow!(self.arith(Arith::Mul, x, y));
                            w!(dst, v);
                        }
                    }
                    Op::Div { dst, a, b } => {
                        let (x, y) = (r!(a), r!(b));
                        if let Some((p, q)) = Value::both_num(x, y) {
                            w!(dst, Value::num(p / q));
                        } else {
                            let v = slow!(self.arith(Arith::Div, x, y));
                            w!(dst, v);
                        }
                    }
                    Op::Mod { dst, a, b } => {
                        let (x, y) = (r!(a), r!(b));
                        match Value::both_int(x, y) {
                            Some((i, j)) if i >= 0 && j > 0 => w!(dst, Value::int(i % j)),
                            _ => {
                                let v = slow!(self.arith(Arith::Mod, x, y));
                                w!(dst, v);
                            }
                        }
                    }
                    Op::Exp { dst, a, b } => {
                        let v = slow!(self.arith(Arith::Exp, r!(a), r!(b)));
                        w!(dst, v);
                    }
                    Op::BitAnd { dst, a, b } => {
                        bits!(dst, r!(a), r!(b), |i, j| Value::int(i & j), Arith::And)
                    }
                    Op::BitOr { dst, a, b } => {
                        bits!(dst, r!(a), r!(b), |i, j| Value::int(i | j), Arith::Or)
                    }
                    Op::BitXor { dst, a, b } => {
                        bits!(dst, r!(a), r!(b), |i, j| Value::int(i ^ j), Arith::Xor)
                    }
                    Op::Shl { dst, a, b } => bits!(
                        dst,
                        r!(a),
                        r!(b),
                        |i, j| Value::int(i.wrapping_shl(j as u32)),
                        Arith::Shl
                    ),
                    Op::Shr { dst, a, b } => bits!(
                        dst,
                        r!(a),
                        r!(b),
                        |i, j| Value::int(i.wrapping_shr(j as u32)),
                        Arith::Shr
                    ),
                    Op::UShr { dst, a, b } => {
                        bits!(
                            dst,
                            r!(a),
                            r!(b),
                            |i, j| Value::from_u32((i as u32).wrapping_shr(j as u32)),
                            Arith::UShr
                        );
                    }
                    Op::AddI { dst, a, n } => {
                        let x = r!(a);
                        let j = i32::from(n);
                        if let Some(i) = x.as_int() {
                            w!(
                                dst,
                                match i.checked_add(j) {
                                    Some(n) => Value::int(n),
                                    None => Value::double(f64::from(i) + f64::from(j)),
                                }
                            );
                        } else if let Some(p) = x.as_num() {
                            w!(dst, Value::double(p + f64::from(j)));
                        } else {
                            let v = slow!(self.add_values(x, Value::int(j)));
                            w!(dst, v);
                        }
                    }
                    Op::SubI { dst, a, n } => arith_i!(dst, a, n, checked_sub, -, Arith::Sub),
                    Op::MulI { dst, a, n } => {
                        let x = r!(a);
                        let j = i32::from(n);
                        match (x.as_int(), x.as_num()) {
                            (Some(i), _) => w!(
                                dst,
                                match i.checked_mul(j) {
                                    Some(n) if n != 0 || (i | j) >= 0 => Value::int(n),
                                    _ => Value::double(f64::from(i) * f64::from(j)),
                                }
                            ),
                            (_, Some(p)) => w!(dst, Value::double(p * f64::from(j))),
                            _ => {
                                let v = slow!(self.arith(Arith::Mul, x, Value::int(j)));
                                w!(dst, v);
                            }
                        }
                    }
                    Op::BitAndI { dst, a, n } => bits!(
                        dst,
                        r!(a),
                        Value::int(n.into()),
                        |i, j| Value::int(i & j),
                        Arith::And
                    ),
                    Op::BitOrI { dst, a, n } => bits!(
                        dst,
                        r!(a),
                        Value::int(n.into()),
                        |i, j| Value::int(i | j),
                        Arith::Or
                    ),
                    Op::ShlI { dst, a, n } => {
                        bits!(
                            dst,
                            r!(a),
                            Value::int(n.into()),
                            |i, j| Value::int(i.wrapping_shl(j as u32)),
                            Arith::Shl
                        );
                    }
                    Op::ShrI { dst, a, n } => {
                        bits!(
                            dst,
                            r!(a),
                            Value::int(n.into()),
                            |i, j| Value::int(i.wrapping_shr(j as u32)),
                            Arith::Shr
                        );
                    }
                    Op::UShrI { dst, a, n } => {
                        bits!(
                            dst,
                            r!(a),
                            Value::int(n.into()),
                            |i, j| Value::from_u32((i as u32).wrapping_shr(j as u32)),
                            Arith::UShr
                        );
                    }
                    Op::Inc { dst, a, n } => {
                        let x = r!(a);
                        let j = i32::from(n);
                        if let Some(i) = x.as_int() {
                            w!(
                                dst,
                                match i.checked_add(j) {
                                    Some(n) => Value::int(n),
                                    None => Value::double(f64::from(i) + f64::from(j)),
                                }
                            );
                        } else if let Some(p) = x.as_num() {
                            w!(dst, Value::double(p + f64::from(j)));
                        } else {
                            let v = slow!(self.step_value(x, j));
                            w!(dst, v);
                        }
                    }
                    Op::Neg { dst, a } => {
                        let x = r!(a);
                        match x.as_int() {
                            Some(i) if i != 0 && i != i32::MIN => w!(dst, Value::int(-i)),
                            _ => {
                                if let Some(p) = x.as_num() {
                                    w!(dst, Value::num(-p));
                                } else {
                                    let v = slow!(self.negate(x));
                                    w!(dst, v);
                                }
                            }
                        }
                    }
                    Op::Plus { dst, a } => {
                        let x = r!(a);
                        if x.is_number() {
                            w!(dst, x);
                        } else {
                            let v = slow!(self.to_number(x));
                            w!(dst, Value::num(v));
                        }
                    }
                    Op::ToNumeric { dst, a } => {
                        let x = r!(a);
                        if x.is_number() {
                            w!(dst, x);
                        } else {
                            let v = slow!(self.to_numeric(x));
                            w!(dst, v);
                        }
                    }
                    Op::BitNot { dst, a } => {
                        let x = r!(a);
                        if let Some(i) = x.as_int() {
                            w!(dst, Value::int(!i));
                        } else {
                            let v = slow!(self.bit_not(x));
                            w!(dst, v);
                        }
                    }
                    Op::Not { dst, a } => {
                        let x = r!(a);
                        let b = if x.is_bool() {
                            x == Value::TRUE
                        } else {
                            self.truthy(x)
                        };
                        w!(dst, Value::bool(!b));
                    }
                    Op::Typeof { dst, a } => {
                        let name = self.type_of(r!(a));
                        w!(dst, Value::string(self.heap.name(name)));
                    }
                    Op::ToStr { dst, a } => {
                        let x = r!(a);
                        if x.is_string() {
                            w!(dst, x);
                        } else {
                            let s = slow!(self.to_string(x));
                            w!(dst, s.into());
                        }
                    }
                    Op::ToKey { dst, a } => {
                        let x = r!(a);
                        if x.is_object() {
                            let v = slow!(self.to_primitive(x, crate::vm::Hint::String));
                            w!(dst, v);
                        } else {
                            w!(dst, x);
                        }
                    }

                    Op::Eq { dst, a, b } => {
                        let (x, y) = (r!(a), r!(b));
                        let v = match Value::both_int(x, y) {
                            Some((i, j)) => i == j,
                            None => slow!(self.loose_equals(x, y)),
                        };
                        w!(dst, Value::bool(v));
                    }
                    Op::Ne { dst, a, b } => {
                        let (x, y) = (r!(a), r!(b));
                        let v = match Value::both_int(x, y) {
                            Some((i, j)) => i == j,
                            None => slow!(self.loose_equals(x, y)),
                        };
                        w!(dst, Value::bool(!v));
                    }
                    Op::StrictEq { dst, a, b } => {
                        let v = strict_eq!(r!(a), r!(b));
                        w!(dst, Value::bool(v));
                    }
                    Op::StrictNe { dst, a, b } => {
                        let v = strict_eq!(r!(a), r!(b));
                        w!(dst, Value::bool(!v));
                    }
                    Op::Lt { dst, a, b } => {
                        let v = compare!(r!(a), r!(b), <, less);
                        w!(dst, Value::bool(v));
                    }
                    Op::Le { dst, a, b } => {
                        let v = compare!(r!(a), r!(b), <=, less_equal);
                        w!(dst, Value::bool(v));
                    }
                    Op::Gt { dst, a, b } => {
                        let v = compare!(r!(a), r!(b), >, greater);
                        w!(dst, Value::bool(v));
                    }
                    Op::Ge { dst, a, b } => {
                        let v = compare!(r!(a), r!(b), >=, greater_equal);
                        w!(dst, Value::bool(v));
                    }
                    Op::In { dst, a, b } => {
                        let v = slow!(self.is_in(r!(a), r!(b)));
                        w!(dst, Value::bool(v));
                    }
                    Op::InstanceOf { dst, a, b } => {
                        let v = slow!(builtins::function::instance_of(self, r!(a), r!(b)));
                        w!(dst, Value::bool(v));
                    }

                    Op::Jump { to } => pc = to as usize,
                    Op::JumpIf { want, a, to } => {
                        let x = r!(a);
                        let b = if x.is_bool() {
                            x == Value::TRUE
                        } else {
                            self.truthy(x)
                        };
                        if b == want {
                            pc = to as usize;
                        }
                    }
                    Op::JumpNullish { want, a, to } => {
                        let x = r!(a);
                        // `== null` also holds for the one object that
                        // pretends to be undefined; `?.` and `??` never see
                        // that, and it is made by hosts only.
                        if x.is_nullish() == want {
                            pc = to as usize;
                        }
                    }
                    Op::JumpUndef { want, a, to } => {
                        if r!(a).is_undefined() == want {
                            pc = to as usize;
                        }
                    }
                    Op::TestLt { want, a, b } => {
                        let v = compare!(r!(a), r!(b), <, less);
                        branch!(v, want);
                    }
                    Op::TestLe { want, a, b } => {
                        let v = compare!(r!(a), r!(b), <=, less_equal);
                        branch!(v, want);
                    }
                    Op::TestGt { want, a, b } => {
                        let v = compare!(r!(a), r!(b), >, greater);
                        branch!(v, want);
                    }
                    Op::TestGe { want, a, b } => {
                        let v = compare!(r!(a), r!(b), >=, greater_equal);
                        branch!(v, want);
                    }
                    Op::TestEq { want, a, b } => {
                        let (x, y) = (r!(a), r!(b));
                        let v = match Value::both_int(x, y) {
                            Some((i, j)) => i == j,
                            None => slow!(self.loose_equals(x, y)),
                        };
                        branch!(v, want);
                    }
                    Op::TestStrictEq { want, a, b } => {
                        let v = strict_eq!(r!(a), r!(b));
                        branch!(v, want);
                    }
                    Op::TestLtI { want, a, n } => {
                        let v = compare!(r!(a), Value::int(n.into()), <, less);
                        branch!(v, want);
                    }
                    Op::TestLeI { want, a, n } => {
                        let v = compare!(r!(a), Value::int(n.into()), <=, less_equal);
                        branch!(v, want);
                    }
                    Op::TestGtI { want, a, n } => {
                        let v = compare!(r!(a), Value::int(n.into()), >, greater);
                        branch!(v, want);
                    }
                    Op::TestGeI { want, a, n } => {
                        let v = compare!(r!(a), Value::int(n.into()), >=, greater_equal);
                        branch!(v, want);
                    }
                    Op::TestStrictEqI { want, a, n } => {
                        let x = r!(a);
                        let v = match x.as_int() {
                            Some(i) => i == i32::from(n),
                            None => x.as_num() == Some(f64::from(n)),
                        };
                        branch!(v, want);
                    }
                    Op::Loop { to } => {
                        poll!();
                        self.heap.temps.truncate(mark);
                        pc = to as usize;
                    }
                    Op::Switch { a, at } => {
                        let (low, targets, default) = &code.rare().tables[at as usize];
                        let x = r!(a);
                        let n = x.as_int().or_else(|| {
                            let p = x.as_num()?;
                            (f64::from(p as i32) == p).then_some(p as i32)
                        });
                        let to = n
                            .and_then(|n| usize::try_from(i64::from(n) - i64::from(*low)).ok())
                            .and_then(|i| targets.get(i))
                            .unwrap_or(default);
                        pc = *to as usize;
                    }

                    Op::GetVar { dst, depth, slot } => {
                        let e = scope!(depth);
                        w!(dst, self.heap.env(e).get(slot.into()));
                    }
                    Op::GetVarCheck { dst, depth, slot } => {
                        let e = scope!(depth);
                        let v = self.heap.env(e).get(slot.into());
                        if v.is_empty() {
                            fail!(self.too_early_slot(code, pc as u32 - 1, depth, slot));
                        }
                        w!(dst, v);
                    }
                    Op::PutVar { src, depth, slot } => {
                        let e = scope!(depth);
                        let v = r!(src);
                        self.heap.env_mut(e).set(slot.into(), v);
                    }
                    Op::PutVarCheck { src, depth, slot } => {
                        let e = scope!(depth);
                        if self.heap.env(e).get(slot.into()).is_empty() {
                            fail!(self.too_early_slot(code, pc as u32 - 1, depth, slot));
                        }
                        let v = r!(src);
                        self.heap.env_mut(e).set(slot.into(), v);
                    }
                    Op::GetImport { dst, depth, slot } => {
                        let e = scope!(depth);
                        let scope = self.heap.env(e);
                        let at = scope.get(slot.into());
                        let v = match at.as_env() {
                            Some(target) => {
                                let slot =
                                    scope.get(u32::from(slot) + 1).as_int().unwrap_or(0) as u32;
                                self.heap.env(target).get(slot)
                            }
                            None => at,
                        };
                        if v.is_empty() {
                            fail!(self.too_early_slot(code, pc as u32 - 1, depth, slot));
                        }
                        w!(dst, v);
                    }
                    Op::Check { a, site } => {
                        if r!(a).is_empty() {
                            fail!(self.too_early(code.sites[site as usize].key));
                        }
                    }
                    Op::CheckThis { a } => {
                        if r!(a).is_empty() {
                            fail!(self.no_this());
                        }
                    }
                    Op::Fail { why, site } => {
                        let key = code.sites.get(site as usize).map_or(Atom::NONE, |s| s.key);
                        fail!(self.certain_failure(why, key));
                    }
                    Op::PushScope { size } => set_env!(self.heap.raw_scope(env, size as usize)),
                    Op::PopScope => set_env!(self.heap.env(env).parent),
                    Op::UndefSlots { from, n } => {
                        let scope = self.heap.env_mut(env);
                        for i in from..from + n {
                            scope.set(i.into(), Value::UNDEFINED);
                        }
                    }
                    Op::ListArgs { list } => {
                        if r!(list).is_empty() {
                            let argc = self.frames.list[fp].rec as usize;
                            let o = self.arguments_object(code, base - 2 - argc, argc, false);
                            w!(list, o.into());
                        }
                    }
                    Op::ArgsLength { dst, list } => {
                        let v = r!(list);
                        let n = if v.is_empty() {
                            Value::from_usize(self.frames.list[fp].rec as usize)
                        } else {
                            slow!(self.get_v(v, Atom::LENGTH))
                        };
                        w!(dst, n);
                    }
                    Op::ArgsElem { dst, list, key } => {
                        let (v, k) = (r!(list), r!(key));
                        let argc = self.frames.list[fp].rec as usize;
                        let from = base - 2 - argc;
                        if v.is_empty() {
                            if let Some(i) = k.as_index().filter(|&i| (i as usize) < argc) {
                                w!(dst, self.stack.get(from + i as usize));
                                break 'one;
                            }
                            let o = self.arguments_object(code, from, argc, false);
                            w!(list, o.into());
                        }
                        let x = slow!(self.get_elem(r!(list), k));
                        w!(dst, x);
                    }
                    Op::CallForward { dst, at, list } => {
                        poll!();
                        let a = base + at as usize;
                        let n = self.frames.list[fp].rec as usize;
                        save!();
                        let argc = if self.forwards(a, n, r!(list)) {
                            n
                        } else {
                            if r!(list).is_empty() {
                                let o = self.arguments_object(code, base - 2 - n, n, false);
                                w!(list, o.into());
                            }
                            w!(at + 3, r!(list));
                            2
                        };
                        if slow!(self.start(a, argc, dst)) {
                            return After::SWITCH;
                        }
                        self.heap.temps.truncate(mark);
                    }
                    Op::LinkArgs { obj, depth } => {
                        let e = scope!(depth);
                        if let Some(o) = r!(obj).as_object() {
                            if let Kind::MappedArguments(m) = &mut self.heap.obj_mut(o).kind {
                                m.env = e;
                            }
                        }
                    }
                    Op::CopyScope => set_env!(self.heap.copy_scope(env)),
                    Op::SaveScope { dst } => w!(dst, Value::env(env)),
                    Op::LoadScope { src } => {
                        if let Some(e) = r!(src).as_env() {
                            set_env!(e);
                        }
                    }
                    Op::PushWith { obj } => {
                        let mut v = r!(obj);
                        if !v.is_undefined() {
                            v = slow!(self.to_object(v)).into();
                        }
                        let e = self.heap.raw_scope(env, 1);
                        self.heap.env_mut(e).set(0, v);
                        set_env!(e);
                    }
                    Op::FindIn { dst, depth, site } => {
                        let e = scope!(depth);
                        let holder = self.heap.env(e).get(0);
                        let found = match holder.as_object() {
                            Some(o) => slow!(self.with_has(o, code.sites[site as usize].key)),
                            None => false,
                        };
                        if found {
                            w!(dst, holder);
                            pc += 1;
                        }
                    }

                    Op::GetGlobal { dst, site } => {
                        let s = &code.sites[site as usize];
                        let c = s.cache.get();
                        if c.holder == LEXICAL {
                            let v = self.heap.env(self.lexical_env).get(c.slot);
                            if !v.is_empty() {
                                w!(dst, v);
                                break 'one;
                            }
                        } else {
                            let g = self.heap.obj(self.global);
                            if g.shape == c.shape && c.holder == OWN {
                                let v = g.slot(c.slot);
                                w!(dst, v);
                                break 'one;
                            }
                        }
                        let v = slow!(self.get_global(s, true));
                        w!(dst, v);
                    }
                    Op::TypeofGlobal { dst, site } => {
                        let v = slow!(self.get_global(&code.sites[site as usize], false));
                        w!(dst, v);
                    }
                    Op::PutGlobal { src, site } => {
                        let s = &code.sites[site as usize];
                        let c = s.cache.get();
                        let v = r!(src);
                        let g = self.global;
                        if self.heap.obj(g).shape == c.shape && c.holder == OWN {
                            self.heap.set_slot(g, c.slot, v);
                        } else if c.holder == LEXICAL {
                            // Remembered only for a `let` that has its value.
                            self.heap.env_mut(self.lexical_env).set(c.slot, v);
                        } else {
                            slow!(self.put_global(s, v, code.strict_at(pc)));
                        }
                    }
                    Op::InitGlobal { src, site } => {
                        let v = r!(src);
                        self.init_global(code.sites[site as usize].key, v);
                    }
                    Op::GlobalFunc { src, site } => {
                        slow!(self.global_func(code.sites[site as usize].key, r!(src)))
                    }
                    Op::HasGlobal { dst, site } => {
                        let key = code.sites[site as usize].key;
                        let b =
                            self.lexicals.contains_key(&key) || slow!(self.has(self.global, key));
                        w!(dst, Value::bool(b));
                    }
                    Op::PutGlobalIf { src, site, found } => {
                        let s = &code.sites[site as usize];
                        if r!(found) == Value::FALSE {
                            fail!(self.not_defined_name(s.key));
                        }
                        slow!(self.put_global(s, r!(src), true));
                    }

                    Op::GetField { dst, obj, site } => {
                        field!(dst, r!(obj), site);
                    }
                    Op::GetMethod { dst, obj, site } => {
                        let v = r!(obj);
                        w!(dst + 1, v);
                        field!(dst, v, site);
                    }
                    Op::GetLength { dst, obj, site } => {
                        let v = r!(obj);
                        if let Some(o) = v.as_object() {
                            if let Kind::Array(n) = self.heap.obj(o).kind {
                                w!(dst, Value::from_u32(n));
                                break 'one;
                            }
                        } else if let Some(s) = v.as_string() {
                            let n = self.heap.str_len(s);
                            w!(dst, Value::from_usize(n));
                            break 'one;
                        }
                        field!(dst, v, site);
                    }
                    Op::PutField { obj, src, site } => {
                        let (target, v) = (r!(obj), r!(src));
                        let s = &code.sites[site as usize];
                        if let Some(o) = target.as_object() {
                            let c = s.cache.get();
                            let ob = self.heap.obj(o);
                            if ob.shape == c.shape {
                                if c.holder == OWN {
                                    self.heap.set_slot(o, c.slot, v);
                                    break 'one;
                                }
                                if c.slot & (ADDS | GETTER) == ADDS
                                    && ob.flags
                                        & (flag::PROTOTYPE | flag::LAZY | flag::NOT_EXTENSIBLE)
                                        == 0
                                {
                                    let slot = c.slot & !ADDS;
                                    if c.epoch == self.heap.shapes.epoch {
                                        let shape = crate::shape::ShapeId(c.holder);
                                        self.heap.obj_mut(o).shape = shape;
                                        self.heap.add_slot(o, slot, v);
                                        break 'one;
                                    }
                                }
                            }
                        }
                        slow!(self.put_cached(target, v, s, code.strict_at(pc)));
                    }
                    Op::GetWith { dst, obj, site } => {
                        let v = slow!(self.read_with(
                            r!(obj),
                            code.sites[site as usize].key,
                            code.strict_at(pc)
                        ));
                        w!(dst, v);
                    }
                    Op::PutWith { obj, src, site } => {
                        slow!(self.write_with(
                            r!(obj),
                            code.sites[site as usize].key,
                            r!(src),
                            code.strict_at(pc)
                        ));
                    }
                    Op::GetElem { dst, obj, key } => {
                        let (v, k) = (r!(obj), r!(key));
                        if let (Some(o), Some(i)) = (v.as_object(), k.as_index()) {
                            let ob = self.heap.obj(o);
                            if ob.flags & flag::EXOTIC == 0 {
                                if let Some(&x) = ob.elems().get(i as usize) {
                                    if !x.is_empty() {
                                        w!(dst, x);
                                        break 'one;
                                    }
                                }
                            } else if let Some(x) = self.typed_get(o, i as usize) {
                                w!(dst, x);
                                break 'one;
                            }
                        }
                        let x = slow!(self.read_elem(v, k));
                        w!(dst, x);
                    }
                    Op::GetElemOnce { dst, obj, key } => {
                        let (v, k) = (r!(obj), r!(key));
                        w!(dst + 1, k);
                        if let (Some(o), Some(i)) = (v.as_object(), k.as_index()) {
                            let ob = self.heap.obj(o);
                            if ob.flags & flag::EXOTIC == 0 {
                                if let Some(&x) = ob.elems().get(i as usize) {
                                    if !x.is_empty() {
                                        w!(dst, x);
                                        break 'one;
                                    }
                                }
                            } else if let Some(x) = self.typed_get(o, i as usize) {
                                w!(dst, x);
                                break 'one;
                            }
                        }
                        if v.is_nullish() {
                            let t = self.show(v);
                            fail!(self.type_error(&format!("Cannot read properties of {t}")));
                        }
                        if k.is_object() {
                            let k = slow!(self.to_primitive(k, crate::vm::Hint::String));
                            w!(dst + 1, k);
                        }
                        let x = slow!(self.get_elem(v, r!(dst + 1)));
                        w!(dst, x);
                    }
                    Op::GetElemMethod { dst, obj, key } => {
                        let (v, k) = (r!(obj), r!(key));
                        let x = slow!(self.read_elem(v, k));
                        w!(dst, x);
                        w!(dst + 1, v);
                    }
                    Op::PutElem { obj, key, src } => {
                        let (target, k, v) = (r!(obj), r!(key), r!(src));
                        if let (Some(o), Some(i)) = (target.as_object(), k.as_index()) {
                            let ob = self.heap.obj_mut(o);
                            if ob.flags & (flag::EXOTIC | flag::FROZEN_ELEMS) == 0 {
                                if let Some(place) = ob.elem_mut(i as usize) {
                                    if !place.is_empty() {
                                        *place = v;
                                        break 'one;
                                    }
                                }
                            } else if v.is_number()
                                && matches!(ob.kind, Kind::Typed(_))
                                && slow!(self.typed_put(o, i as usize, v))
                            {
                                break 'one;
                            }
                        }
                        slow!(self.put_elem(target, k, v, code.strict_at(pc)));
                    }
                    Op::DeleteField { dst, obj, site } => {
                        let b = slow!(self.delete_key(
                            r!(obj),
                            code.sites[site as usize].key,
                            code.strict_at(pc)
                        ));
                        w!(dst, Value::bool(b));
                    }
                    Op::DeleteElem { dst, obj, key } => {
                        let b = slow!(self.delete_elem(r!(obj), r!(key), code.strict_at(pc)));
                        w!(dst, Value::bool(b));
                    }
                    Op::DeleteName { dst, site } => {
                        let b = slow!(self.delete_name(code.sites[site as usize].key));
                        w!(dst, Value::bool(b));
                    }
                    Op::SuperBase { base: at } => {
                        let v = slow!(self.super_base(r!(at + 1)));
                        w!(at + 1, v);
                    }
                    Op::SuperParent { dst, home } => {
                        let v = slow!(self.super_constructor(r!(home)));
                        w!(dst, v);
                    }
                    Op::GetSuper { dst, base: at } => {
                        let v = slow!(self.get_super(r!(at), r!(at + 1), r!(at + 2)));
                        w!(dst, v);
                    }
                    Op::PutSuper { base: at, src } => {
                        slow!(self.put_super(
                            r!(at),
                            r!(at + 1),
                            r!(at + 2),
                            r!(src),
                            code.strict_at(pc)
                        ));
                    }
                    Op::GetPrivate { dst, obj, name } => {
                        let name = r!(name).as_symbol().unwrap_or(Atom::NONE);
                        let v = slow!(self.private_get(r!(obj), name));
                        w!(dst, v);
                    }
                    Op::PutPrivate { obj, name, src } => {
                        let name = r!(name).as_symbol().unwrap_or(Atom::NONE);
                        slow!(self.private_set(r!(obj), name, r!(src)));
                    }
                    Op::HasPrivate { dst, obj, name } => {
                        let name = r!(name).as_symbol().unwrap_or(Atom::NONE);
                        let Some(o) = r!(obj).as_object() else {
                            fail!(self.type_error("Cannot use 'in' to look for a private name in something that is not an object"));
                        };
                        let b = self.private_has(o, name);
                        w!(dst, Value::bool(b));
                    }

                    Op::NewObject { dst } => {
                        let shape = self.shape_of(self.intr.object_proto);
                        let o = self.heap.raw_object(Object::new(shape, Kind::PLAIN));
                        w!(dst, o.into());
                    }
                    Op::ObjectOf { dst, first, at } => {
                        let o = self.object_of(&code.literals[at as usize], base + first as usize);
                        w!(dst, o.into());
                    }
                    Op::InitField { obj, src, site } => {
                        if let Some(o) = r!(obj).as_object() {
                            slow!(self.init_field(o, &code.sites[site as usize], r!(src)));
                        }
                    }
                    Op::InitElem { obj, key, src } | Op::DefineField { obj, key, src } => {
                        if let Some(o) = r!(obj).as_object() {
                            slow!({
                                match self.to_key(r!(key)) {
                                    Ok(key) => self.create_data_or_throw(o, key, r!(src)),
                                    Err(t) => Err(t),
                                }
                            });
                        }
                    }
                    Op::InitMethod {
                        what,
                        obj,
                        key,
                        func,
                    } => {
                        slow!(self.init_method(what, r!(obj), r!(key), r!(func)));
                    }
                    Op::SetProto { obj, src } => {
                        let v = r!(src);
                        if let (Some(o), true) = (r!(obj).as_object(), v.is_object() || v.is_null())
                        {
                            slow!(self.set_proto(o, v.as_object()));
                        }
                    }
                    Op::CopyProps { obj, src, n } => {
                        let skip = base + src as usize + 1;
                        slow!(self.copy_props(r!(obj), r!(src), skip, n as usize));
                    }
                    Op::ArrayOf { dst, first, n } => {
                        let at = base + first as usize;
                        let o = self.raw_array(at, n as usize);
                        w!(dst, o.into());
                    }
                    Op::ArrayConst { dst, at } => {
                        let o = self.raw_array_like(&code.rare().arrays[at as usize]);
                        w!(dst, o.into());
                    }
                    Op::ArrayPush { arr, src } => {
                        let v = r!(src);
                        if let Some(o) = r!(arr).as_object() {
                            self.append(o, v);
                        }
                    }
                    Op::ArrayHole { arr } => {
                        if let Some(o) = r!(arr).as_object() {
                            self.append(o, Value::EMPTY);
                        }
                    }
                    Op::ArraySpread { arr, src } => {
                        if let Some(o) = r!(arr).as_object() {
                            slow!(self.spread(o, r!(src)));
                        }
                    }
                    Op::Regex { dst, at } => {
                        let (source, flags) = code.rare().regexes[at as usize];
                        let v = slow!(builtins::regexp::new_regexp(self, source, flags));
                        w!(dst, v);
                    }
                    Op::TemplateObject { dst, at } => {
                        let v = slow!(self.template_object(code, at as usize));
                        w!(dst, v);
                    }
                    Op::Concat { dst, first, n } => {
                        let at = base + first as usize;
                        let v = slow!(self.join_strings(at, n as usize));
                        w!(dst, v);
                    }
                    Op::Closure { dst, func } => {
                        let o = self.make_closure(func, env);
                        w!(dst, o.into());
                    }
                    Op::NameFunc { func, key, what } => {
                        slow!(self.name_func(r!(func), r!(key), what))
                    }
                    Op::Class {
                        heritage,
                        dst,
                        func,
                    } => {
                        let parent = if heritage { Some(r!(dst)) } else { None };
                        let (c, p) = slow!(self.make_class(func, env, parent));
                        w!(dst, c.into());
                        w!(dst + 1, p.into());
                    }
                    Op::SetHome { func, home } => {
                        if let (Some(f), Some(h)) = (r!(func).as_object(), r!(home).as_object()) {
                            self.set_home(f, h);
                        }
                    }
                    Op::ClassFields { class, func } => {
                        if let Some(c) = r!(class).as_object() {
                            let (key, f) = (self.fields_link, r!(func));
                            self.put_new(c, key, f, 0);
                        }
                    }
                    Op::PrivateName { dst, site } => {
                        let v = self.private_name(code.sites[site as usize].key);
                        w!(dst, v);
                    }
                    Op::AddPrivate {
                        kind,
                        obj,
                        name,
                        src,
                    } => {
                        let name = r!(name).as_symbol().unwrap_or(Atom::NONE);
                        slow!(self.add_private(kind, r!(obj), name, r!(src)));
                    }

                    Op::Decorate { step, rec, at, n } => {
                        let mut record = r!(rec);
                        let mut near = [r!(at), r!(at + 1), r!(at + 2)];
                        slow!(self.decorate(step, &mut record, &mut near, n));
                        if step == Step::Class {
                            w!(n, near[0]);
                        } else {
                            w!(rec, record);
                            w!(at, near[0]);
                            w!(at + 1, near[1]);
                        }
                    }

                    Op::Call { dst, at, argc } => {
                        poll!();
                        let a = base + at as usize;
                        save!();
                        if let Some(o) = self.stack.get(a).as_object() {
                            let ob = self.heap.obj(o);
                            if let (Kind::Closure { func, env, .. }, true) =
                                (&ob.kind, ob.realm == self.heap.realm)
                            {
                                let (func, env) = (*func, *env);
                                slow!(self.push_frame(
                                    o,
                                    func,
                                    env,
                                    a,
                                    argc as usize,
                                    dst,
                                    Value::UNDEFINED,
                                    0
                                ));
                                return After::SWITCH;
                            }
                        }
                        if slow!(self.start(a, argc as usize, dst)) {
                            return After::SWITCH;
                        }
                        self.heap.temps.truncate(mark);
                    }
                    Op::TailCall { dst, at, argc } => {
                        poll!();
                        let a = base + at as usize;
                        save!();
                        tail_call!(a, argc as usize);
                        if slow!(self.start(a, argc as usize, dst)) {
                            return After::SWITCH;
                        }
                        self.heap.temps.truncate(mark);
                    }
                    Op::CallArray { dst, at } => {
                        poll!();
                        let (a, n) = slow!(self.spread_out(base + at as usize));
                        if slow!(self.start(a, n, dst)) {
                            return After::SWITCH;
                        }
                        self.heap.temps.truncate(mark);
                    }
                    Op::CallEval { dst, at, scope } => {
                        poll!();
                        let site = &code.rare().evals[scope as usize];
                        let a = base + at as usize;
                        let (a, n) = if site.argc == R::MAX {
                            slow!(self.spread_out(a))
                        } else {
                            (a, site.argc as usize)
                        };
                        if self.stack.get(a) == Value::object(self.intr.eval) {
                            let text = if n > 0 {
                                self.stack.get(a + 2)
                            } else {
                                Value::UNDEFINED
                            };
                            let this = if site.bare {
                                self.stack.get(base - 1)
                            } else {
                                Value::UNDEFINED
                            };
                            let v = slow!(self.direct_eval(site, text, env, this));
                            w!(dst, v);
                        } else {
                            if site.tail {
                                save!();
                                tail_call!(a, n);
                            }
                            if slow!(self.start(a, n, dst)) {
                                return After::SWITCH;
                            }
                        }
                        self.heap.temps.truncate(mark);
                    }
                    Op::New { dst, at, argc } => {
                        poll!();
                        let a = base + at as usize;
                        if slow!(self.start_new(a, argc as usize, dst, self.stack.get(a), false)) {
                            return After::SWITCH;
                        }
                        self.heap.temps.truncate(mark);
                    }
                    Op::NewArray { dst, at } => {
                        poll!();
                        let (a, n) = slow!(self.spread_out(base + at as usize));
                        if slow!(self.start_new(a, n, dst, self.stack.get(a), false)) {
                            return After::SWITCH;
                        }
                        self.heap.temps.truncate(mark);
                    }
                    Op::SuperCall { dst, at } => {
                        poll!();
                        let new_target = r!(at + 1);
                        slow!(self.expect_constructor(r!(at)));
                        let (a, n) = slow!(self.spread_out(base + at as usize));
                        if slow!(self.start_new(a, n, dst, new_target, false)) {
                            return After::SWITCH;
                        }
                        self.heap.temps.truncate(mark);
                    }
                    Op::SuperNew { dst, at, argc } => {
                        poll!();
                        let a = base + at as usize;
                        slow!(self.expect_constructor(self.stack.get(a)));
                        let new_target = self.stack.get(a + 1);
                        if slow!(self.start_new(a, argc as usize, dst, new_target, false)) {
                            return After::SWITCH;
                        }
                        self.heap.temps.truncate(mark);
                    }
                    Op::SuperForward { dst, at, list } => {
                        poll!();
                        let new_target = r!(at + 1);
                        slow!(self.expect_constructor(r!(at)));
                        let mut a = base + at as usize;
                        let n;
                        if r!(list).is_empty() {
                            n = self.frames.list[fp].rec as usize;
                            if a + n + 64 > STACK {
                                fail!(self.too_deep());
                            }
                            self.stack.shift(base - 2 - n, n, a + 2);
                        } else {
                            w!(at + 2, r!(list));
                            (a, n) = slow!(self.spread_out(a));
                        }
                        if slow!(self.start_new(a, n, dst, new_target, false)) {
                            return After::SWITCH;
                        }
                        self.heap.temps.truncate(mark);
                    }
                    Op::InitFields { this, home } => slow!(self.init_fields(r!(this), r!(home))),
                    Op::Return { src } => {
                        let v = r!(src);
                        let f = &self.frames.list[fp];
                        if f.flags == 0 {
                            let dst = f.dst as usize;
                            self.frames.pop();
                            let caller = &self.frames.list[fp - 1];
                            let at = caller.base as usize;
                            self.sp = at + caller.regs as usize;
                            self.stack.set(at + dst, v);
                            return After::SWITCH;
                        }
                        save!();
                        if let Some(v) = self.leave(v) {
                            {
                                self.result = Ok(v);
                                return After::DONE;
                            }
                        }
                        return After::SWITCH;
                    }
                    Op::ReturnUndef => {
                        let f = &self.frames.list[fp];
                        if f.flags & !mode::CONSTRUCT == 0 {
                            let v = if f.flags == 0 {
                                Value::UNDEFINED
                            } else {
                                self.stack.get(base - 1)
                            };
                            let dst = f.dst as usize;
                            self.frames.pop();
                            let caller = &self.frames.list[fp - 1];
                            let at = caller.base as usize;
                            self.sp = at + caller.regs as usize;
                            self.stack.set(at + dst, v);
                            return After::SWITCH;
                        }
                        save!();
                        if let Some(v) = self.leave(Value::UNDEFINED) {
                            {
                                self.result = Ok(v);
                                return After::DONE;
                            }
                        }
                        return After::SWITCH;
                    }
                    Op::DerivedReturn { src, this } => {
                        let v = r!(src);
                        if !v.is_object() {
                            let this = r!(this);
                            if !v.is_undefined() || this.is_empty() {
                                fail!(self.nothing_made(v));
                            }
                            w!(src, this);
                        }
                    }
                    Op::ImportCall {
                        dst,
                        phase,
                        spec,
                        options,
                    } => {
                        let v = slow!(self.import_call(code.func, phase, r!(spec), r!(options)));
                        w!(dst, v);
                    }
                    Op::ImportMeta { dst } => {
                        let v = slow!(self.import_meta(code.func));
                        w!(dst, v);
                    }

                    Op::This { dst } => {
                        let mut t = self.stack.get(base - 1);
                        if !t.is_object() && !code.strict {
                            t = if t.is_nullish() {
                                self.global_this
                            } else {
                                slow!(self.to_object(t)).into()
                            };
                            self.stack.set(base - 1, t);
                        }
                        w!(dst, t);
                    }
                    Op::Callee { dst } => w!(dst, self.stack.get(base - 2)),
                    Op::Home { dst } => {
                        let home = match self
                            .stack
                            .get(base - 2)
                            .as_object()
                            .map(|o| &self.heap.obj(o).kind)
                        {
                            Some(Kind::Closure { home, .. }) if !home.is_none() => {
                                Value::object(*home)
                            }
                            _ => Value::UNDEFINED,
                        };
                        w!(dst, home);
                    }
                    Op::NewTarget { dst } => w!(dst, self.frames.list[fp].new_target()),

                    Op::Throw { src } => {
                        let v = r!(src);
                        save!();
                        self.throw_here();
                        fail!(Throw(v))
                    }
                    Op::RequireObject { a, why } => {
                        let v = r!(a);
                        if why == 100 {
                            if !v.is_empty() {
                                fail!(self.reference_error("super() was called twice"));
                            }
                        } else if !v.is_object() {
                            fail!(self
                                .type_error("The iterator's return method did not give an object"));
                        }
                    }
                    Op::RequireCoercible { a } => {
                        let v = r!(a);
                        if v.is_nullish() {
                            let t = self.show(v);
                            fail!(self.type_error(&format!("Cannot read properties of {t}")));
                        }
                    }

                    Op::IterOpen { is_async, rec, src } => {
                        let (a, b) = slow!(self.open_iterator(is_async, r!(src)));
                        w!(rec, a);
                        w!(rec + 1, b);
                    }
                    Op::Round => {
                        let again = slow!(crate::builtins::round::go_round(self, base));
                        pc = if again { 1 } else { 3 };
                        self.heap.temps.truncate(mark);
                    }
                    Op::IterNext { dst, rec } => {
                        let (it, next) = (r!(rec), r!(rec + 1));
                        if let (Some(i), Some(o)) = (next.as_int(), it.as_object()) {
                            // An ordinary array and the place in it.
                            let ob = self.heap.obj(o);
                            if let Some(&v) = ob.elems().get(i as usize) {
                                if !v.is_empty()
                                    && matches!(ob.kind, Kind::Array(n) if (i as u32) < n)
                                {
                                    w!(dst, v);
                                    w!(rec + 1, Value::int(i + 1));
                                    pc += 1;
                                    break 'one;
                                }
                            }
                        }
                        if next.is_empty() {
                            break 'one;
                        }
                        // It counts as finished while it is asked, so that
                        // an error from it does not close it.
                        w!(rec + 1, Value::EMPTY);
                        if next == Value::object(self.intr.generator_next) {
                            if let Some(g) = self.ready_generator(it) {
                                slow!(self.push_generator(
                                    g,
                                    ResumeKind::Next,
                                    Value::UNDEFINED,
                                    mode::STEP,
                                    dst,
                                    rec
                                ));
                                return After::SWITCH;
                            }
                        }
                        if let Some(v) = slow!(self.next_value(it, next)) {
                            w!(dst, v);
                            w!(
                                rec + 1,
                                match next.as_int() {
                                    Some(i) => Value::int(i + self.units_of(it, v)),
                                    None => next,
                                }
                            );
                            pc += 1;
                        }
                        self.heap.temps.truncate(mark);
                    }
                    Op::IterCall { dst, rec } => {
                        let next = r!(rec + 1);
                        w!(rec + 1, Value::EMPTY);
                        let v = slow!(self.call(next, r!(rec), &[]));
                        w!(rec + 1, next);
                        w!(dst, v);
                    }
                    Op::IterValue { dst, rec, res } => {
                        let next = r!(rec + 1);
                        w!(rec + 1, Value::EMPTY);
                        if let Some(v) = slow!(self.result_value(r!(res))) {
                            w!(dst, v);
                            w!(rec + 1, next);
                            pc += 1;
                        }
                    }
                    Op::IterRest { dst, rec } => {
                        let (it, next) = (r!(rec), r!(rec + 1));
                        let arr = self.raw_array_of(Vec::new());
                        w!(dst, arr.into());
                        if !next.is_empty() {
                            w!(rec + 1, Value::EMPTY);
                            slow!(self.take_rest(arr, it, next));
                        }
                    }
                    Op::IterClose { rec } => {
                        let (it, next) = (r!(rec), r!(rec + 1));
                        if !next.is_empty() {
                            w!(rec + 1, Value::EMPTY);
                            slow!(self.close_iterator(it, next));
                        }
                    }
                    Op::IterAbort { rec } => {
                        let (it, next) = (r!(rec), r!(rec + 1));
                        if !next.is_empty() {
                            w!(rec + 1, Value::EMPTY);
                            save!();
                            if let Err(t) = self.close_iterator(it, next) {
                                if t.is_stopped() {
                                    fail!(t);
                                }
                            }
                        }
                    }
                    Op::IterReturn { quiet, dst, rec } => {
                        let (it, next) = (r!(rec), r!(rec + 1));
                        w!(dst, Value::UNDEFINED);
                        w!(dst + 1, Value::FALSE);
                        if !next.is_empty() {
                            w!(rec + 1, Value::EMPTY);
                            save!();
                            let done = match self.method(it, Atom::RETURN) {
                                Ok(Some(f)) => self.call(f, it, &[]).map(Some),
                                Ok(None) => Ok(None),
                                Err(t) => Err(t),
                            };
                            match done {
                                Ok(Some(v)) => {
                                    w!(dst, v);
                                    w!(dst + 1, Value::TRUE);
                                }
                                Ok(None) => {}
                                Err(t) if quiet && !t.is_stopped() => {}
                                Err(t) => fail!(t),
                            }
                        }
                    }
                    Op::ForInOpen { dst, src } => {
                        let o = slow!(self.for_in_open(r!(src)));
                        w!(dst, o.into());
                        self.heap.temps.truncate(mark);
                    }
                    Op::ForInNext { dst, it } => {
                        if let Some(o) = r!(it).as_object() {
                            if let Some(v) = slow!(self.for_in_next(o)) {
                                w!(dst, v);
                                pc += 1;
                            }
                            self.heap.temps.truncate(mark);
                        }
                    }

                    Op::Start => {
                        let g = slow!(self.new_generator());
                        self.frames.list[fp].flags &= !mode::GEN;
                        if let Some(v) = self.leave(g.into()) {
                            {
                                self.result = Ok(v);
                                return After::DONE;
                            }
                        }
                        return After::SWITCH;
                    }
                    Op::Yield { dst, src } => {
                        let v = r!(src);
                        save!();
                        self.put_aside(dst, GenState::Suspended);
                        if let Some(v) = self.hand_over(v, false) {
                            self.result = v;
                            return After::DONE;
                        }
                        return After::SWITCH;
                    }
                    Op::YieldFrom { rec } => {
                        let mut v = r!(rec + 4);
                        let is_async = code.is_async;
                        if is_async {
                            v = slow!(self.get_v(v, Atom::VALUE));
                        }
                        save!();
                        self.put_aside(rec, GenState::Suspended);
                        match self.hand_over(v, !is_async) {
                            Some(v) => {
                                self.result = v;
                                return After::DONE;
                            }
                            None => return After::SWITCH,
                        }
                    }
                    Op::Await { dst, src } => {
                        if let Some(v) = slow!(self.begin_await(r!(src), dst)) {
                            {
                                self.result = Ok(v);
                                return After::DONE;
                            }
                        }
                        return After::SWITCH;
                    }
                    Op::Delegate { rec } => {
                        let v = slow!(self.delegate(base + rec as usize));
                        w!(rec + 4, v);
                    }
                    Op::DelegateDone { rec } => {
                        if !slow!(self.delegate_done(base + rec as usize)) {
                            pc += 1;
                        }
                    }

                    Op::NewDispose { dst, is_async } => {
                        let o = builtins::dispose::new_dispose(self, is_async);
                        w!(dst, o.into());
                    }
                    Op::AddDispose {
                        is_async,
                        stack,
                        src,
                    } => {
                        if let Some(d) = r!(stack).as_object() {
                            slow!(builtins::dispose::add_resource(self, d, r!(src), is_async));
                        }
                    }
                    Op::Dispose { stack, state, err } => {
                        if let Some(d) = r!(stack).as_object() {
                            save!();
                            let so_far = if r!(state) == Value::int(1) {
                                Err(Throw(r!(err)))
                            } else {
                                Ok(Value::UNDEFINED)
                            };
                            if let Err(t) = builtins::dispose::dispose_sync(self, d, so_far) {
                                if t.is_stopped() {
                                    fail!(t);
                                }
                                w!(state, Value::int(1));
                                w!(err, t.0);
                            }
                        }
                    }
                    Op::DisposeNext { dst, stack, state } => {
                        if let Some(d) = r!(stack).as_object() {
                            let mut pending =
                                (r!(state) == Value::int(1)).then(|| Throw(r!(state + 1)));
                            let next =
                                slow!(builtins::dispose::dispose_next(self, d, &mut pending));
                            if let Some(t) = pending {
                                w!(state, Value::int(1));
                                w!(state + 1, t.0);
                            }
                            if let Some(v) = next {
                                w!(dst, v);
                                pc += 1;
                            }
                        }
                    }
                    Op::Suppress { state, err, src } => {
                        let mut pending = (r!(state) == Value::int(1)).then(|| Throw(r!(err)));
                        save!();
                        builtins::dispose::add_error(self, &mut pending, Throw(r!(src)));
                        if let Some(t) = pending {
                            w!(state, Value::int(1));
                            w!(err, t.0);
                        }
                    }
                }
            }
        }
        self.heap.temps.truncate(mark);
        After::place(pc as u32)
    }

    // ---- Entering functions ----

    /// Whether native code may not call a script any more, or the other way
    /// round.
    #[inline]
    fn is_deep(&mut self) -> bool {
        if self.depth == 0 {
            self.room = Room::new(ROOM);
        }
        self.depth >= DEPTH || self.room.is_used_up()
    }
    #[cold]
    pub(crate) fn too_deep(&mut self) -> Throw {
        self.range_error("Maximum call stack size exceeded")
    }

    /// Makes a script function the running one. Its arguments are at `at + 2`.
    #[allow(clippy::too_many_arguments)]
    #[inline(always)]
    fn push_frame(
        &mut self,
        o: Obj,
        func: u32,
        env: Env,
        at: usize,
        argc: usize,
        dst: R,
        new_target: Value,
        flags: u8,
    ) -> Res<()> {
        let Some(code) = &self.funcs[func as usize].code else {
            return self.push_first(o, func, env, at, argc, dst, new_target, flags);
        };
        if self.heap.obj(o).flags & flag::CLASS != 0 && flags & mode::CONSTRUCT == 0 {
            let name = self.function_label(func);
            return Err(self.type_error(&format!(
                "Class constructor {name} cannot be invoked without 'new'"
            )));
        }
        let mut base = at + 2;
        let mut kept = 0;
        if let ArgsObject::Kept(list) = code.args_object {
            if let Ok(n) = R::try_from(argc) {
                base += argc + 2;
                if base + code.regs as usize + 64 > STACK {
                    return Err(self.too_deep());
                }
                let n_params = argc.min(code.params as usize);
                self.stack.shift(at, 2 + n_params, base - 2);
                self.stack.set(base + list as usize, Value::EMPTY);
                kept = n;
            }
        }
        let top = base + code.regs as usize;
        if top + 64 > STACK || self.frames.len() > 60_000 {
            return Err(self.too_deep());
        }
        for i in argc..code.params as usize {
            self.stack.set(base + i, Value::UNDEFINED);
        }
        let mut flags = flags;
        let regs = code.regs;
        let mut pc = 0;
        if let (Some(r), true) = (code.head.this_reg, code.simple) {
            let this = self.stack.get(at + 1);
            if this.is_object() {
                self.stack.set(at + r as usize, this);
                pc = 1;
            }
        }
        if !code.simple {
            let code = Rc::clone(code);
            let listed = match code.args_object {
                ArgsObject::None => code.rest.is_some(),
                ArgsObject::Kept(_) => base == at + 2,
                _ => true,
            };
            if listed {
                self.list_arguments(&code, base, argc);
            }
            if code.is_async && !code.is_generator {
                flags |= mode::ASYNC;
            }
        }
        self.sp = top;
        self.frames.push(Frame {
            func,
            pc,
            base: base as u32,
            env,
            gen: Obj::NONE,
            new_target: new_target.as_object().unwrap_or(Obj::NONE),
            dst,
            rec: kept,
            regs,
            flags,
        });
        Ok(())
    }
    #[cold]
    #[inline(never)]
    fn push_first(
        &mut self,
        o: Obj,
        func: u32,
        env: Env,
        at: usize,
        argc: usize,
        dst: R,
        new_target: Value,
        flags: u8,
    ) -> Res<()> {
        self.compile_later(func)?;
        self.push_frame(o, func, env, at, argc, dst, new_target, flags)
    }

    /// Makes `f.apply(x, arguments)` at `at` the call it stands for, with the
    /// `n` arguments that the running function was called with. False when
    /// `apply` is something else, or there is a `list` that may have changed.
    #[inline(always)]
    pub(crate) fn forwards(&mut self, at: usize, n: usize, list: Value) -> bool {
        let f = self.stack.get(at + 1);
        let apply = self.stack.get(at).as_object() == Some(self.intr.function_apply);
        let base = self.frames.last().map_or(0, |f| f.base as usize);
        if !apply || !list.is_empty() || at + n + 64 > STACK || !self.is_callable(f) {
            return false;
        }
        self.stack.set(at, f);
        self.stack.set(at + 1, self.stack.get(at + 2));
        self.stack.shift(base - 2 - n, n, at + 2);
        true
    }

    /// The rest parameter and the arguments object, made while all the
    /// arguments are still there.
    #[inline(never)]
    fn list_arguments(&mut self, code: &Code, base: usize, argc: usize) {
        let rest = code.rest.map(|(r, from)| {
            let from = (from as usize).min(argc);
            (r, self.raw_array(base + from, argc - from))
        });
        let (at, mapped) = match code.args_object {
            ArgsObject::None => (None, false),
            ArgsObject::Plain(r) | ArgsObject::Kept(r) => (Some(r), false),
            ArgsObject::Mapped(r) => (Some(r), true),
        };
        let object = at.map(|r| (r, self.arguments_object(code, base, argc, mapped)));
        for (r, o) in rest.into_iter().chain(object) {
            self.stack.set(base + r as usize, o.into());
        }
    }
    /// The arguments object for `argc` arguments that are at `base`, after
    /// the function and its `this`.
    pub(crate) fn arguments_object(
        &mut self,
        code: &Code,
        base: usize,
        argc: usize,
        mapped: bool,
    ) -> Obj {
        let known = code.args_shape.get();
        let shape = if known == ShapeId::NONE {
            self.shape_of(self.intr.object_proto)
        } else {
            known
        };
        let mut o = if mapped {
            let slots = code.mapped().iter().copied().take(argc).collect();
            let mut o = Object::new(
                shape,
                Kind::MappedArguments(Box::new(Mapped {
                    env: Env::NONE,
                    slots,
                })),
            );
            o.flags = flag::EXOTIC;
            o
        } else {
            Object::new(shape, Kind::Arguments)
        };
        self.heap
            .fill(&mut o, self.stack.part(base, argc).iter().map(Cell::get));
        let throws = code.strict
            || code.mapped().is_empty()
                && !mapped
                && code.args_object != ArgsObject::None
                && !self.sloppy_simple(code);
        let props = [
            (Atom::LENGTH, Value::from_usize(argc), attr::HIDDEN),
            (
                crate::atom::sym::ITERATOR,
                self.intr.array_values.into(),
                attr::HIDDEN,
            ),
            if throws {
                (Atom::CALLEE, self.thrower_pair, attr::ACCESSOR)
            } else {
                (Atom::CALLEE, self.stack.get(base - 2), attr::HIDDEN)
            },
        ];
        if known != ShapeId::NONE {
            for (slot, (_, v, _)) in props.into_iter().enumerate() {
                o.add_slot(slot as u32, v);
            }
            return self.heap.raw_object(o);
        }
        let o = self.heap.raw_object(o);
        for (key, v, attrs) in props {
            self.put_new(o, key, v, attrs);
        }
        code.args_shape.set(self.heap.obj(o).shape);
        o
    }
    fn sloppy_simple(&self, code: &Code) -> bool {
        !code.strict && self.funcs[code.func as usize].info.simple_params
    }

    /// Calls what is at `at`, with `argc` arguments from `at + 2`. True when
    /// a script function now runs; otherwise the result is in `dst`.
    pub(crate) fn start(&mut self, at: usize, argc: usize, dst: R) -> Res<bool> {
        let mut argc = argc;
        let result = loop {
            let f = self.stack.get(at);
            let Some(o) = f.as_object() else {
                return Err(self.not_callable(f, at));
            };
            let ob = self.heap.obj(o);
            let home = ob.realm == self.heap.realm;
            match &ob.kind {
                &Kind::Closure { func, env, .. } if home => {
                    self.push_frame(o, func, env, at, argc, dst, Value::UNDEFINED, 0)?;
                    return Ok(true);
                }
                &Kind::Native { id, data } if home => {
                    let this = self.stack.get(at + 1);
                    if o == self.intr.function_call && self.is_callable(this) {
                        // `f.call(this, ...)` is the call it stands for.
                        self.stack.set(at, this);
                        if argc == 0 {
                            self.stack.set(at + 1, Value::UNDEFINED);
                        } else {
                            argc -= 1;
                            self.stack.shift(at + 2, argc + 1, at + 1);
                        }
                        continue;
                    }
                    if o == self.intr.function_apply && self.is_callable(this) {
                        argc = self.spread_apply(at, argc)?;
                        continue;
                    }
                    if o == self.intr.generator_next {
                        if let Some(g) = self.ready_generator(this) {
                            let v = if argc > 0 {
                                self.stack.get(at + 2)
                            } else {
                                Value::UNDEFINED
                            };
                            self.push_generator(g, ResumeKind::Next, v, mode::RESULT, dst, 0)?;
                            return Ok(true);
                        }
                    }
                    let nothing = Value::UNDEFINED;
                    match self.native(id, data, o, at, argc, nothing, Some(dst)) {
                        Err(t) if t.0.is_empty() => return Ok(true),
                        r => break r?,
                    }
                }
                Kind::NativeWith(b) if home => {
                    let id = b.0;
                    break self.native(id, 0, o, at, argc, Value::UNDEFINED, None)?;
                }
                // It is the call of its target, with more arguments.
                Kind::Bound(b) if self.is_bound(b.target) => {
                    let args = self.stack.list(at + 2, argc);
                    let (target, this, args, _) = self.unbound(o, &args, None)?;
                    if at + args.len() + 64 > STACK {
                        return Err(self.too_deep());
                    }
                    self.stack.set(at, target.into());
                    self.stack.set(at + 1, this);
                    for (i, &v) in args.iter().enumerate() {
                        self.stack.set(at + 2 + i, v);
                    }
                    argc = args.len();
                }
                Kind::Bound(b) => {
                    let more = b.args.len();
                    if at + argc + more + 64 > STACK {
                        return Err(self.too_deep());
                    }
                    self.stack.shift(at + 2, argc, at + 2 + more);
                    self.stack.set(at, b.target.into());
                    self.stack.set(at + 1, b.this);
                    for (i, &v) in b.args.iter().enumerate() {
                        self.stack.set(at + 2 + i, v);
                    }
                    argc += more;
                }
                _ => {
                    if !self.is_callable(f) {
                        return Err(self.not_callable(f, at));
                    }
                    let args = self.stack.list(at + 2, argc);
                    let this = self.stack.get(at + 1);
                    break self.above(at + 2 + argc, |vm| vm.call(f, this, &args))?;
                }
            }
        };
        self.store(dst, result);
        Ok(false)
    }
    /// Makes `f.apply(this, list)` at `at` the call it stands for, and says how
    /// many arguments that has.
    fn spread_apply(&mut self, at: usize, argc: usize) -> Res<usize> {
        let arg = |vm: &Vm, i: usize| match i < argc {
            true => vm.stack.get(at + 2 + i),
            false => Value::UNDEFINED,
        };
        let (f, this, list) = (self.stack.get(at + 1), arg(self, 0), arg(self, 1));
        let args = match list.is_nullish() {
            true => Vec::new(),
            // Reading them may call functions of the script.
            false => self.above(at + 2 + argc, |vm| {
                crate::builtins::function::applied(vm, list)
            })?,
        };
        if at + args.len() + 64 > STACK {
            return Err(self.too_deep());
        }
        self.stack.set(at, f);
        self.stack.set(at + 1, this);
        for (i, &v) in args.iter().enumerate() {
            self.stack.set(at + 2 + i, v);
        }
        Ok(args.len())
    }
    #[inline(always)]
    fn store(&mut self, dst: R, v: Value) {
        if let Some(f) = self.frames.last() {
            let at = f.base as usize + dst as usize;
            self.stack.set(at, v);
        }
    }
    /// Runs something with the registers below `top` left alone.
    #[inline(always)]
    fn above<T>(&mut self, top: usize, run: impl FnOnce(&mut Vm) -> T) -> T {
        let sp = self.sp;
        self.sp = sp.max(top);
        let r = run(self);
        self.sp = sp;
        r
    }
    /// With a register for the result a script calls it directly. Then the
    /// answer can be `Err` with [`Value::EMPTY`]: a function runs now that will
    /// put the result there.
    #[inline(always)]
    pub(crate) fn native(
        &mut self,
        id: u32,
        data: u32,
        func: Obj,
        at: usize,
        argc: usize,
        new_target: Value,
        dst: Option<R>,
    ) -> Res<Value> {
        let run = self.natives[id as usize].run;
        if id >= self.own_natives {
            // What the host does for a script may go through a whole page. The
            // time is looked at after about a hundred such calls.
            self.heap.poll = self.heap.poll.saturating_sub(100);
        }
        let this = if new_target.is_undefined() {
            self.stack.get(at + 1)
        } else {
            Value::UNDEFINED
        };
        let c = Call {
            this,
            new_target,
            func,
            data,
            argc,
            at: at + 2,
            by_script: dst.is_some(),
            dst: dst.unwrap_or(0),
        };
        let sp = self.sp;
        self.sp = sp.max(at + 2 + argc);
        if id < self.own_natives {
            let r = run(self, &c);
            self.sp = sp;
            return r;
        }
        let asker = crate::park::Asker {
            at,
            argc,
            by_script: dst.is_some(),
            reads: std::mem::take(&mut self.reads),
        };
        let before = std::mem::replace(&mut self.asker, asker);
        let r = run(self, &c);
        self.asker = before;
        self.sp = sp;
        if self.watch.ended.is_some() {
            // The host gave its work up, so what it gives back means nothing.
            return Err(Throw(Value::STOP));
        }
        r
    }

    /// The same for `new`: the constructor is at `at`, the place for `this`
    /// after it.
    pub(crate) fn start_new(
        &mut self,
        at: usize,
        argc: usize,
        dst: R,
        new_target: Value,
        waits: bool,
    ) -> Res<bool> {
        let f = self.stack.get(at);
        let (Some(o), true) = (f.as_object(), self.is_constructor(f)) else {
            return Err(self.not_a_constructor(f, at));
        };
        let ob = self.heap.obj(o);
        let home = ob.realm == self.heap.realm;
        let result = match ob.kind {
            Kind::Closure { func, env, .. } if home => {
                let t = &self.funcs[func as usize];
                let derived = t.info.kind == crate::ast::FuncKind::DerivedConstructor;
                if let (Some(code), true) = (&t.code, new_target == f && !derived) {
                    let (m, ob) = (code.made.get(), self.heap.obj(o));
                    let known = m.shape == ob.shape && ob.slot(m.slot) == m.proto.into();
                    if known && (!waits || m.fields == NO_FIELDS) {
                        let this = self.heap.raw_object(Object::new(m.start, Kind::PLAIN));
                        self.stack.set(at + 1, this.into());
                        self.push_frame(o, func, env, at, argc, dst, new_target, mode::CONSTRUCT)?;
                        if m.fields != NO_FIELDS {
                            self.start_fields(o, this)?;
                        }
                        return Ok(true);
                    }
                }
                self.stack.set(at + 1, Value::UNDEFINED);
                let has_fields = t.has_fields;
                if !derived {
                    let this = self.above(at + 2 + argc, |vm| -> Res<Obj> {
                        let shape = match vm.known_start(new_target) {
                            Some(shape) => shape,
                            None => vm.find_start(new_target)?,
                        };
                        let this = vm.heap.raw_object(Object::new(shape, Kind::PLAIN));
                        vm.stack.set(at + 1, this.into());
                        if has_fields && waits {
                            vm.run_fields(this, o)?;
                        }
                        Ok(this)
                    })?;
                    self.stack.set(at + 1, this.into());
                    if has_fields && !waits {
                        self.push_frame(o, func, env, at, argc, dst, new_target, mode::CONSTRUCT)?;
                        self.start_fields(o, this)?;
                        return Ok(true);
                    }
                }
                self.push_frame(o, func, env, at, argc, dst, new_target, mode::CONSTRUCT)?;
                return Ok(true);
            }
            Kind::Native { id, data } if home => {
                match self.native(id, data, o, at, argc, new_target, Some(dst)) {
                    Err(t) if t.0.is_empty() => return Ok(true),
                    r => r?,
                }
            }
            _ => {
                let args = self.stack.list(at + 2, argc);
                let nt = new_target.as_object().unwrap_or(o);
                self.above(at + 2 + argc, |vm| vm.construct(o, &args, nt))?
            }
        };
        self.store(dst, result);
        Ok(false)
    }

    /// Has a new object's fields filled in before its constructor starts: the
    /// constructor is on top already, and what fills them in is put above it.
    /// That gives back nothing, to a place just behind the registers.
    pub(crate) fn start_fields(&mut self, class: Obj, this: Obj) -> Res<()> {
        let Some(f) = self.own_data(class, self.fields_link) else {
            return Ok(());
        };
        let (Some(o), Some(regs)) = (f.as_object(), self.frames.last().map(|f| f.regs)) else {
            return Ok(());
        };
        let Kind::Closure { func, env, .. } = self.heap.obj(o).kind else {
            return Ok(());
        };
        // The constructor starts from its very first instruction, so that its
        // own handlers do not see what goes wrong here.
        if let Some(f) = self.frames.last_mut() {
            f.pc = 0;
        }
        let at = self.sp;
        self.stack.set(at, f);
        self.stack.set(at + 1, this.into());
        self.push_frame(o, func, env, at, 0, regs, Value::UNDEFINED, 0)
    }

    /// The shape of a new object of `new_target`, when that made one before and
    /// nothing about it has changed.
    #[inline(always)]
    fn known_start(&self, new_target: Value) -> Option<crate::shape::ShapeId> {
        let ob = self.heap.obj(new_target.as_object()?);
        let Kind::Closure { func, .. } = ob.kind else {
            return None;
        };
        let m = self.funcs[func as usize].code.as_ref()?.made.get();
        (m.shape == ob.shape && ob.slot(m.slot) == m.proto.into()).then_some(m.start)
    }
    #[inline(never)]
    fn find_start(&mut self, new_target: Value) -> Res<crate::shape::ShapeId> {
        let proto = self.proto_from(new_target, |i| i.object_proto)?;
        let shape = self.shape_of(proto);
        if let Some(o) = new_target.as_object() {
            if let Kind::Closure { func, .. } = self.heap.obj(o).kind {
                self.note_made(o, func, proto, shape);
            }
        }
        Ok(shape)
    }
    /// Notes what `new f` makes, so that the next one need not look at
    /// `f.prototype` again. Only when that is a plain property of `f` itself.
    fn note_made(&mut self, f: Obj, func: u32, proto: Obj, start: crate::shape::ShapeId) {
        let ob = self.heap.obj(f);
        if ob.flags & (flag::LAZY | flag::EXOTIC) != 0 {
            return;
        }
        let shape = ob.shape;
        let Some((slot, attrs)) = self.heap.shapes.find(shape, Atom::PROTOTYPE) else {
            return;
        };
        if attrs & attr::ACCESSOR == 0 && self.heap.obj(f).slot(slot) == proto.into() {
            let fields = self.heap.shapes.find(shape, self.fields_link);
            if let Some(code) = &self.funcs[func as usize].code {
                code.made.set(crate::code::Made {
                    shape,
                    slot,
                    proto,
                    start,
                    fields: fields.map_or(NO_FIELDS, |f| f.0),
                });
            }
        }
    }

    fn is_bound(&self, o: Obj) -> bool {
        matches!(self.heap.obj(o).kind, Kind::Bound(_))
    }
    /// The function that a bound one ends up calling, with `this`, all
    /// arguments and what `new` was asked for.
    ///
    /// Each may be bound to another one with more arguments, a hundred
    /// thousand times, so they are not moved along at every step.
    fn unbound(&mut self, f: Obj, args: &[Value], new: Option<Obj>) -> Res<Unbound> {
        let mut all: Vec<Value> = args.iter().rev().copied().collect();
        let (mut at, mut this, mut new) = (f, Value::UNDEFINED, new);
        while let Kind::Bound(b) = &self.heap.obj(at).kind {
            if all.len() + b.args.len() > STACK {
                return Err(self.too_deep());
            }
            all.extend(b.args.iter().rev());
            if new == Some(at) {
                new = Some(b.target);
            }
            (at, this) = (b.target, b.this);
        }
        all.reverse();
        Ok((at, this, all, new))
    }

    /// Calls any function from native code. The result is protected until
    /// the native function returns.
    pub fn call(&mut self, f: Value, this: Value, args: &[Value]) -> Res<Value> {
        let Some(o) = f.as_object() else {
            let t = self.show(f);
            return Err(self.type_error(&format!("{t} is not a function")));
        };
        if self.is_deep() || self.sp + args.len() + 64 > STACK {
            return Err(self.too_deep());
        }
        if self.is_foreign(o) && self.runs_in_a_realm(o) {
            return self.across(o, |vm| vm.call(f, this, args));
        }
        if self.is_bound(o) {
            // Nothing is left to do after the function it stands for, so that
            // one is no deeper, and can be put aside if this could.
            let (target, bound_this, all, _) = self.unbound(o, args, None)?;
            self.tick_call()?;
            return self.call(target.into(), bound_this, &all);
        }
        let at = self.sp;
        let mark = self.mark();
        self.depth += 1;
        let reads = std::mem::take(&mut self.reads);
        let r = match &self.heap.obj(o).kind {
            Kind::Closure { .. } if self.is_stopped() => Err(Throw(Value::STOP)),
            // Native code calls others in loops that may have no end. A native
            // one never looks at the time, and a short script does not either.
            &Kind::Closure { func, env, .. } => self.tick_call().and_then(|()| {
                self.lay_out(f, this, args);
                self.collect_if_due()?;
                self.push_frame(
                    o,
                    func,
                    env,
                    at,
                    args.len(),
                    0,
                    Value::UNDEFINED,
                    mode::ENTRY,
                )?;
                self.run(None)
            }),
            &Kind::Native { id, data } => self.tick_call().and_then(|()| {
                self.lay_out(f, this, args);
                self.collect_if_due()?;
                self.reads = reads && id >= self.own_natives;
                self.native(id, data, o, at, args.len(), Value::UNDEFINED, None)
            }),
            Kind::NativeWith(b) => {
                let id = b.0;
                self.tick_call().and_then(|()| {
                    self.lay_out(f, this, args);
                    self.collect_if_due()?;
                    self.native(id, 0, o, at, args.len(), Value::UNDEFINED, None)
                })
            }
            Kind::Proxy(_) if self.is_callable(f) => crate::proxy::proxy_call(self, o, this, args),
            _ => {
                let t = self.show(f);
                Err(self.type_error(&format!("{t} is not a function")))
            }
        };
        self.depth -= 1;
        self.sp = at;
        self.release(mark);
        match r {
            Ok(v) => Ok(self.root(v)),
            Err(t) => {
                self.root(t.0);
                Err(t)
            }
        }
    }
    /// A script that is called may collect garbage, so native code that calls
    /// one is ready for that. One that is too short to come to it would let a
    /// native loop over it, such as sorting, go far beyond what the page may
    /// have, and so would a native function in its place.
    #[inline]
    fn collect_if_due(&mut self) -> Res<()> {
        if self.heap.poll <= 0 {
            return self.poll();
        }
        Ok(())
    }
    fn lay_out(&mut self, f: Value, this: Value, args: &[Value]) {
        let at = self.sp;
        self.stack.set(at, f);
        self.stack.set(at + 1, this);
        for (i, &v) in args.iter().enumerate() {
            self.stack.set(at + 2 + i, v);
        }
        // The arguments count as in use from here on.
        self.sp = at + 2 + args.len();
    }

    /// `new f(...args)` from native code, with any `new.target`.
    pub fn construct(&mut self, f: Obj, args: &[Value], new_target: Obj) -> Res<Value> {
        self.construct_from(f, args, new_target, mode::ENTRY)
    }
    fn construct_from(&mut self, f: Obj, args: &[Value], new_target: Obj, how: u8) -> Res<Value> {
        if !self.heap.obj(f).has(flag::CONSTRUCTOR) {
            let t = self.show(f.into());
            return Err(self.type_error(&format!("{t} is not a constructor")));
        }
        if self.is_deep() || self.sp + args.len() + 64 > STACK {
            return Err(self.too_deep());
        }
        if self.is_foreign(f) && self.runs_in_a_realm(f) {
            let how = mode::ENTRY | mode::FOREIGN;
            return self.across(f, |vm| vm.construct_from(f, args, new_target, how));
        }
        let at = self.sp;
        let mark = self.mark();
        self.depth += 1;
        let r = match &self.heap.obj(f).kind {
            Kind::Closure { .. } if self.is_stopped() => Err(Throw(Value::STOP)),
            Kind::Closure { .. } => self.tick_call().and_then(|()| {
                self.lay_out(f.into(), Value::UNDEFINED, args);
                self.root(new_target.into());
                self.collect_if_due()?;
                self.start_new(at, args.len(), 0, new_target.into(), true)?;
                if let Some(frame) = self.frames.last_mut() {
                    frame.flags |= how;
                }
                self.run(None)
            }),
            &Kind::Native { id, data } => self.tick_call().and_then(|()| {
                self.lay_out(f.into(), Value::UNDEFINED, args);
                self.root(new_target.into());
                self.collect_if_due()?;
                self.native(id, data, f, at, args.len(), new_target.into(), None)
            }),
            Kind::Bound(_) => self
                .unbound(f, args, Some(new_target))
                .and_then(|(target, _, all, nt)| self.construct(target, &all, nt.unwrap_or(f))),
            _ => crate::proxy::proxy_construct(self, f, args, new_target),
        };
        self.depth -= 1;
        self.sp = at;
        self.release(mark);
        match r {
            Ok(v) => Ok(self.root(v)),
            Err(t) => {
                self.root(t.0);
                Err(t)
            }
        }
    }

    /// The arguments of `f(...array)`: the array at `at + 2` taken apart at
    /// the top of the registers, behind the function and `this`.
    fn spread_out(&mut self, at: usize) -> Res<(usize, usize)> {
        let to = self.sp;
        let list = self.stack.get(at + 2).as_object();
        let n = list.map_or(0, |o| self.heap.obj(o).elems().len());
        if to + n + 64 > STACK {
            return Err(self.too_deep());
        }
        self.stack.set(to, self.stack.get(at));
        self.stack.set(to + 1, self.stack.get(at + 1));
        if let Some(o) = list {
            for (i, &v) in self.heap.objects[o.0 as usize].elems().iter().enumerate() {
                self.stack
                    .set(to + 2 + i, if v.is_empty() { Value::UNDEFINED } else { v });
            }
        }
        Ok((to, n))
    }

    // ---- Leaving functions ----

    /// Ends the running function with a result. `Some` when native code was
    /// waiting for it.
    fn leave(&mut self, v: Value) -> Option<Value> {
        let f = self.frames.last()?;
        let (flags, base, gen) = (f.flags, f.base as usize, f.gen);
        let mut v = v;
        if flags & mode::CONSTRUCT != 0 && !v.is_object() {
            v = self.stack.get(base - 1);
        }
        self.signal = Signal::Return;
        if flags & mode::ASYNC != 0 {
            let p = self.promise_of(gen);
            self.resolve_promise(p, v);
            self.signal = Signal::Return;
            self.finish_generator(gen);
            v = if flags & mode::RESUMED != 0 {
                Value::UNDEFINED
            } else {
                p.into()
            };
        }
        if flags & mode::GEN != 0 {
            self.finish_generator(gen);
            if flags & mode::STEP != 0 {
                // The jump after `IterNext` is the way out of the loop.
                self.drop_frame();
                return None;
            }
            if flags & mode::RESULT != 0 {
                v = self.iter_result(v, true);
            }
        }
        self.deliver(v)
    }
    /// The promise an asynchronous function gives its caller.
    fn promise_of(&mut self, gen: Obj) -> Obj {
        if !gen.is_none() {
            if let Kind::Generator(g) = &self.heap.obj(gen).kind {
                if let Some(p) = g.promise.as_object() {
                    return p;
                }
            }
        }
        self.new_promise()
    }
    pub(crate) fn finish_generator(&mut self, gen: Obj) {
        if gen.is_none() {
            return;
        }
        if let Kind::Generator(g) = &mut self.heap.obj_mut(gen).kind {
            g.state = GenState::Done;
            g.regs = Vec::new();
            g.env = Env::NONE;
        }
    }
    /// The error of a derived constructor that ends with `v` and without an
    /// object. It belongs to whoever wrote `new`.
    #[cold]
    fn nothing_made(&mut self, v: Value) -> Throw {
        let foreign = self
            .frames
            .last()
            .is_some_and(|f| f.flags & mode::FOREIGN != 0);
        let caller = self.entered.last().filter(|_| foreign);
        self.in_realm(caller.copied().unwrap_or(self.realm()), |vm| {
            if v.is_undefined() {
                vm.no_this()
            } else {
                vm.type_error("A derived constructor may only return an object or undefined")
            }
        })
    }
    fn drop_frame(&mut self) -> Option<Frame> {
        let f = self.frames.pop()?;
        self.sp = if f.flags & mode::ENTRY != 0 {
            f.base as usize - 2
        } else {
            self.frames
                .last()
                .map_or(8, |c| c.base as usize + c.regs as usize)
        };
        Some(f)
    }
    fn deliver(&mut self, v: Value) -> Option<Value> {
        let f = self.drop_frame()?;
        if f.flags & mode::ENTRY != 0 {
            return Some(v);
        }
        self.store(f.dst, v);
        None
    }

    /// Finds who handles an error, leaving functions that do not.
    #[inline(never)]
    fn unwind(&mut self, t: Throw) -> Unwound {
        loop {
            let Some(f) = self.frames.last_mut() else {
                return Unwound::Out(Err(t));
            };
            // One that has not begun waits for the fields of its object.
            if !t.is_stopped() && f.pc > 0 {
                let at = f.pc - 1;
                if let Some(h) = self.funcs[f.func as usize]
                    .code
                    .as_ref()
                    .and_then(|c| c.handlers().iter().find(|h| h.from <= at && at < h.to))
                {
                    f.pc = h.target;
                    let base = f.base as usize;
                    self.sp = base + f.regs as usize;
                    self.stack.set(base + h.reg as usize, t.0);
                    return Unwound::Caught;
                }
            }
            let (flags, gen) = (f.flags, f.gen);
            if flags & mode::ASYNC != 0 && !t.is_stopped() {
                self.root(t.0);
                let p = self.promise_of(gen);
                self.reject_promise(p, t.0);
                self.finish_generator(gen);
                self.signal = Signal::Return;
                let v = if flags & mode::RESUMED != 0 {
                    Value::UNDEFINED
                } else {
                    p.into()
                };
                return match self.deliver(v) {
                    Some(v) => Unwound::Out(Ok(v)),
                    None => Unwound::Caught,
                };
            }
            if flags & mode::GEN != 0 {
                self.finish_generator(gen);
            }
            self.drop_frame();
            if flags & mode::ENTRY != 0 {
                self.signal = Signal::Return;
                return Unwound::Out(Err(t));
            }
        }
    }

    // ---- Generators and waiting ----

    /// The generator object for the function that has just taken its
    /// arguments.
    fn new_generator(&mut self) -> Res<Obj> {
        let Some(f) = self.frames.last() else {
            return Ok(Obj::NONE);
        };
        let Some(code) = self.funcs[f.func as usize].code.clone() else {
            return Ok(Obj::NONE);
        };
        let base = f.base as usize;
        let (env, pc) = (f.env, f.pc);
        let func = self.stack.get(base - 2).as_object().unwrap_or(Obj::NONE);
        let proto = self.get(func, Atom::PROTOTYPE)?.as_object();
        let proto = proto.unwrap_or(if code.is_async {
            self.intr.async_generator_proto
        } else {
            self.intr.generator_proto
        });
        let data = GenData {
            kind: if code.is_async {
                GenKind::AsyncGenerator
            } else {
                GenKind::Generator
            },
            state: GenState::Start,
            pc,
            func,
            this: self.stack.get(base - 1),
            env,
            new_target: Value::UNDEFINED,
            argc: 0,
            regs: self.stack.list(base, code.regs as usize),
            code,
            resume_reg: 0,
            promise: Value::UNDEFINED,
            queue: std::collections::VecDeque::new(),
            draining: false,
        };
        self.heap.note(160 + data.regs.len() * 8);
        Ok(self.new_with(proto, Kind::Generator(Box::new(data))))
    }

    /// A generator that can be stepped right here.
    fn ready_generator(&self, v: Value) -> Option<Obj> {
        let o = v.as_object().filter(|&o| !self.is_foreign(o))?;
        match &self.heap.obj(o).kind {
            Kind::Generator(g)
                if g.kind == GenKind::Generator
                    && matches!(g.state, GenState::Start | GenState::Suspended) =>
            {
                Some(o)
            }
            _ => None,
        }
    }

    /// Continues a function that was put aside. An error here is either one
    /// to throw inside it, with its frame in place, or a lack of room.
    fn push_generator(
        &mut self,
        o: Obj,
        how: ResumeKind,
        v: Value,
        flags: u8,
        dst: R,
        rec: R,
    ) -> Res<()> {
        let at = self.sp;
        let Kind::Generator(g) = &mut self.heap.objects[o.0 as usize].kind else {
            return Ok(());
        };
        let regs = g.code.regs as usize;
        if at + regs + 64 > STACK || self.frames.len() > 60_000 {
            return Err(self.too_deep());
        }
        let base = at + 2;
        self.stack.set(at, g.func.into());
        self.stack.set(at + 1, g.this);
        for (i, &v) in g.regs.iter().enumerate() {
            self.stack.set(base + i, v);
        }
        let started = g.state != GenState::Start;
        g.state = GenState::Running;
        let own = if g.kind == GenKind::Async {
            mode::ASYNC | mode::RESUMED
        } else {
            mode::GEN
        };
        let mut pc = g.pc;
        let mut fault = None;
        if started {
            let reg = base + g.resume_reg as usize;
            let last = g.code.ops[pc as usize - 1];
            match (last, how) {
                (Op::YieldFrom { .. }, how) => {
                    self.stack.set(reg + 2, v);
                    self.stack.set(
                        reg + 3,
                        Value::int(match how {
                            ResumeKind::Next => 0,
                            ResumeKind::Throw => 1,
                            ResumeKind::Return => 2,
                        }),
                    );
                }
                (_, ResumeKind::Throw) => fault = Some(Throw(v)),
                (Op::Yield { .. }, ResumeKind::Next) => {
                    self.stack.set(reg, v);
                    pc += 1;
                }
                _ => self.stack.set(reg, v),
            }
        }
        let frame = Frame {
            func: g.code.func,
            pc,
            base: base as u32,
            env: g.env,
            gen: o,
            new_target: g.new_target.as_object().unwrap_or(Obj::NONE),
            dst,
            rec,
            regs: g.code.regs,
            flags: flags | own,
        };
        self.frames.push(frame);
        self.sp = base + regs;
        match fault {
            Some(t) => Err(t),
            None => Ok(()),
        }
    }
    /// The same from native code, running it until it stops again;
    /// [`Vm::signal`] tells why it did.
    pub(crate) fn resume(&mut self, g: Obj, how: ResumeKind, v: Value) -> Res<Value> {
        if self.is_stopped() {
            return Err(Throw(Value::STOP));
        }
        if self.is_deep() {
            return Err(self.too_deep());
        }
        self.root(g.into());
        self.root(v);
        if self.is_foreign(g) {
            return self.across(g, |vm| vm.resume(g, how, v));
        }
        self.depth += 1;
        let frames = self.frames.len();
        let r = match self.push_generator(g, how, v, mode::ENTRY, 0, 0) {
            Err(t) if self.frames.len() == frames => Err(t),
            Err(t) => self.run(Some(t)),
            Ok(()) => self.run(None),
        };
        self.depth -= 1;
        if self.parked.is_some() {
            // Its frames went away without giving back their room.
            self.sp = crate::park::BOTTOM;
        }
        match r {
            Ok(v) => Ok(self.root(v)),
            Err(t) => {
                self.root(t.0);
                Err(t)
            }
        }
    }

    /// Copies the running function's registers into its generator object.
    fn put_aside(&mut self, reg: R, state: GenState) {
        let Some(f) = self.frames.last() else { return };
        let (base, regs) = (f.base as usize, f.regs as usize);
        if let Kind::Generator(g) = &mut self.heap.objects[f.gen.0 as usize].kind {
            g.pc = f.pc;
            g.env = f.env;
            g.state = state;
            g.resume_reg = reg;
            g.this = self.stack.get(base - 1);
            g.regs.clear();
            g.regs
                .extend(self.stack.part(base, regs).iter().map(std::cell::Cell::get));
        }
    }

    /// Gives a yielded value to whoever stepped the generator. `raw` is a
    /// result object from an inner iterator, passed on untouched.
    fn hand_over(&mut self, v: Value, raw: bool) -> Option<Res<Value>> {
        self.signal = if raw { Signal::YieldRaw } else { Signal::Yield };
        let f = self.drop_frame()?;
        if f.flags & mode::ENTRY != 0 {
            return Some(Ok(v));
        }
        if f.flags & mode::STEP != 0 {
            let mut v = v;
            if raw {
                match self.result_value(v) {
                    Ok(Some(x)) => v = x,
                    // The loop ends by the jump after `IterNext`.
                    Ok(None) => return None,
                    Err(t) => return Some(Err(t)),
                }
            }
            let next = self.intr.generator_next.into();
            self.store(f.rec + 1, next);
            self.store(f.dst, v);
            if let Some(c) = self.frames.last_mut() {
                c.pc += 1;
            }
            return None;
        }
        let v = if raw { v } else { self.iter_result(v, false) };
        self.store(f.dst, v);
        None
    }

    /// `await v`: puts the function aside until `v` settles. `Some` when
    /// native code gets control back.
    fn begin_await(&mut self, v: Value, dst: R) -> Res<Option<Value>> {
        let Some(f) = self.frames.last() else {
            return Ok(None);
        };
        let (base, flags) = (f.base as usize, f.flags);
        let mut gen = f.gen;
        if gen.is_none() {
            let (env, new_target) = (f.env, f.new_target());
            let Some(code) = self.funcs[f.func as usize].code.clone() else {
                return Ok(None);
            };
            let promise = self.new_promise();
            let data = GenData {
                kind: GenKind::Async,
                state: GenState::Running,
                pc: 0,
                func: self.stack.get(base - 2).as_object().unwrap_or(Obj::NONE),
                this: self.stack.get(base - 1),
                env,
                new_target,
                argc: 0,
                regs: Vec::with_capacity(code.regs as usize),
                code,
                resume_reg: 0,
                promise: promise.into(),
                queue: std::collections::VecDeque::new(),
                draining: false,
            };
            self.heap.note(160 + data.regs.capacity() * 8);
            gen = self.new_with(Obj::NONE, Kind::Generator(Box::new(data)));
            if let Some(f) = self.frames.last_mut() {
                f.gen = gen;
            }
        }
        self.await_value(v, gen)?;
        // An asynchronous generator counts as running while it waits.
        let state = if flags & mode::GEN != 0 {
            GenState::Running
        } else {
            GenState::Suspended
        };
        self.put_aside(dst, state);
        self.signal = Signal::Await;
        let v = if flags & (mode::GEN | mode::RESUMED) != 0 {
            Value::UNDEFINED
        } else {
            self.promise_of(gen).into()
        };
        let out = self.deliver(v);
        self.signal = Signal::Await;
        Ok(out)
    }

    // ---- Where the program is ----

    /// The running functions and places in them, innermost first.
    pub fn trace_here(&self) -> Vec<(u32, u32)> {
        self.frames
            .iter()
            .rev()
            .filter(|f| !self.is_native_loop(f.func))
            .take(200)
            .map(|f| {
                (
                    f.func,
                    self.funcs[f.func as usize]
                        .code
                        .as_ref()
                        .map_or(0, |c| c.position(f.pc.saturating_sub(1))),
                )
            })
            .collect()
    }
    /// One line for each place.
    pub fn trace_text(&self, trace: &[(u32, u32)]) -> String {
        let mut out = String::new();
        for &(func, at) in trace {
            let t = &self.funcs[func as usize];
            let (line, column) = t.source.line(at);
            let name = self.function_label(func);
            let place = format!("{}:{line}:{column}", t.source.name);
            if name.is_empty() {
                out.push_str(&format!("    at {place}\n"));
            } else {
                out.push_str(&format!("    at {name} ({place})\n"));
            }
        }
        out
    }
    pub(crate) fn function_label(&self, func: u32) -> String {
        let name = self.funcs[func as usize].name;
        if name.is_none() {
            String::new()
        } else {
            self.heap.atoms.text(name)
        }
    }
    /// Looks back for what the thing at `at` was read from, so that the
    /// message can name it.
    fn callee_name(&self, at: usize) -> Option<String> {
        let f = self.frames.last()?;
        let reg = R::try_from(at.checked_sub(f.base as usize)?).ok()?;
        let end = f.pc as usize - 1;
        let code = self.funcs[f.func as usize].code.as_ref()?;
        for op in code.ops[end.saturating_sub(40)..end].iter().rev() {
            let site = match *op {
                Op::GetMethod { dst, site, .. }
                | Op::GetField { dst, site, .. }
                | Op::GetGlobal { dst, site }
                    if dst == reg =>
                {
                    site
                }
                _ => continue,
            };
            return Some(self.key_text(code.sites[site as usize].key));
        }
        None
    }
    #[cold]
    fn not_callable(&mut self, f: Value, at: usize) -> Throw {
        let t = match self.callee_name(at) {
            Some(name) => name,
            None => self.show(f),
        };
        self.type_error(&format!("{t} is not a function"))
    }
    #[cold]
    fn not_a_constructor(&mut self, f: Value, at: usize) -> Throw {
        let t = match self.callee_name(at) {
            Some(name) => name,
            None => self.show(f),
        };
        self.type_error(&format!("{t} is not a constructor"))
    }
}
