//! The quick form of register code.
//!
//! Beside its instructions every function keeps one [`Word`] for each of
//! them: the function that carries it out, and its operands in the fewest
//! bits. A step ends by calling the next one's function, which the compiler
//! turns into a jump, so there is no loop to go back to and no table to look
//! in, and everything a step needs is in the processor's registers already.
//!
//! These steps know only the usual cases: small operands, numbers, objects
//! that look as they did the last time. Whatever else comes up is left to
//! [`Vm::step`], which does one instruction by the book. Both forms count
//! places the same way, so either can go on where the other stopped, and a
//! word may also do the work of the instructions after it, as long as those
//! keep words of their own for whoever jumps between them.

use crate::atom::{Atom, View};
use crate::builtins::typed::{quick_get, quick_put};
use crate::builtins::{self, round};
use crate::code::{
    ArgsObject, Code, Op, Site, ADDS, GETTER, LEXICAL, MISSING, NO_FIELDS, OWN, R, SELF,
};
use crate::data::{ElemKind, Kind};
use crate::heap::{flag, Object};
use crate::shape::{attr, ShapeId};
use crate::value::{Env, Obj, Value};
use crate::vm::{Vm, STACK, WINDOW};
use std::cell::{Cell, OnceCell};
use std::rc::Rc;

/// Why the steps ended.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Exit {
    /// Another function is on top now, or the same one goes on elsewhere.
    Switch,
    /// What to throw is in `Vm::pending`.
    Throw,
    /// Native code gets `Vm::result`.
    Done,
}

/// What the steps share while functions run. It lives in the frame of
/// [`Vm::run`], which is what lets the parts be borrowed for as long as the
/// steps go on, without counting.
pub(crate) struct Run<'a> {
    pub vm: &'a mut Vm,
    pub codes: &'a [Place; CODES],
    pub stack: &'a Cells,
    pub code: &'a Code,
    words: &'a [Cell<Word>],
    /// While a small function runs in place of its call: which, and the words
    /// to go on with after it. Else there are none.
    inner: Option<&'a Block>,
    back: &'a [Cell<Word>],
    // The next instruction when calls cannot be chained. Keep the running
    // code and register window instead of looking up the frame on each step.
    #[cfg(debug_assertions)]
    resume: Option<(Regs<'a>, &'a [Cell<Word>])>,
}
impl<'a> Run<'a> {
    /// The place of the instruction whose word comes first in `t`.
    #[inline(always)]
    fn pc(&self, t: &[Cell<Word>]) -> u32 {
        (self.words.len() - t.len()) as u32
    }
    #[inline(always)]
    fn step(&mut self, t: &[Cell<Word>]) -> After {
        let pc = self.pc(t);
        self.vm.step(self.code, pc)
    }
    /// Notes how far the running function's registers go, for whoever works
    /// above them. Calls leave that out.
    #[inline(always)]
    fn settle(&mut self) {
        self.vm.sp = self.vm.base as usize + self.code.head.regs as usize;
    }
    /// The rest of the code from a place on.
    #[inline(always)]
    fn at(&self, pc: u32) -> &'a [Cell<Word>] {
        self.words.get(pc as usize..).unwrap_or(&[])
    }
}

/// What a word can name: the function that runs, its `this`, and then its
/// registers.
type Regs<'a> = &'a [Cell<Value>; WINDOW];

/// Carries out the first of these words, and those after it. As many
/// arguments as the reader's processor takes in registers, and all that a
/// simple step needs.
type Step = for<'a> fn(&mut Run<'a>, Regs<'a>, &'a [Cell<Word>]) -> Exit;

/// The values of all running functions, one after the other. Behind cells, so
/// that a function's own part can be at hand while the engine is changed.
pub(crate) struct Stack(Box<Cells>);
type Cells = [Cell<Value>; STACK + WINDOW];
impl Stack {
    pub fn new() -> Stack {
        let all: Box<[Cell<Value>]> = vec![Cell::new(Value::ZERO); STACK + WINDOW].into();
        match all.try_into() {
            Ok(all) => Stack(all),
            Err(_) => unreachable!("it was made with this length"),
        }
    }
    #[inline(always)]
    pub fn get(&self, i: usize) -> Value {
        self.0[i & (STACK - 1)].get()
    }
    #[inline(always)]
    pub fn set(&self, i: usize, v: Value) {
        self.0[i & (STACK - 1)].set(v);
    }
    /// `n` values from a place on.
    pub fn part(&self, from: usize, n: usize) -> &[Cell<Value>] {
        &self.0[from..from + n]
    }
    pub fn list(&self, from: usize, n: usize) -> Vec<Value> {
        self.part(from, n).iter().map(Cell::get).collect()
    }
    /// Copies `n` values to another place, which the two may share in part.
    pub fn shift(&self, from: usize, n: usize, to: usize) {
        if to <= from {
            for i in 0..n {
                self.set(to + i, self.get(from + i));
            }
        } else {
            for i in (0..n).rev() {
                self.set(to + i, self.get(from + i));
            }
        }
    }
}
#[inline(always)]
fn window(all: &Cells, at: u32) -> Regs<'_> {
    let at = at as usize & (STACK - 1);
    match all[at..at + WINDOW].try_into() {
        Ok(regs) => regs,
        Err(_) => unreachable!("the slice has this length"),
    }
}
/// How many values come before a function's first register.
const FRONT: u32 = 2;
const AHEAD: usize = FRONT as usize;
/// Where in the window `this` is.
const THIS: u8 = 1;
/// Where in the window a register is, unless it is too far for a word.
pub(crate) fn place(r: R) -> Option<u8> {
    u8::try_from(u32::from(r) + FRONT).ok()
}
#[inline(always)]
fn get(regs: Regs, r: impl Into<usize>) -> Value {
    regs[r.into() & (WINDOW - 1)].get()
}
#[inline(always)]
fn put(regs: Regs, r: impl Into<usize>, v: Value) {
    regs[r.into() & (WINDOW - 1)].set(v);
}

/// Where to go on after a thorough step: a place in the same function, or one
/// of the ways to end. One word, because a larger answer would be handed over
/// in memory, and then the call of the next step could not become a jump.
#[derive(Clone, Copy)]
pub(crate) struct After(u32);
impl After {
    pub const SWITCH: After = After(u32::MAX);
    pub const THROW: After = After(u32::MAX - 1);
    pub const DONE: After = After(u32::MAX - 2);
    #[inline(always)]
    pub fn place(pc: u32) -> After {
        After(pc)
    }
    #[inline(always)]
    fn split(self) -> Result<u32, Exit> {
        match self {
            After(u32::MAX) => Err(Exit::Switch),
            After(n) if n == Self::THROW.0 => Err(Exit::Throw),
            After(n) if n == Self::DONE.0 => Err(Exit::Done),
            After(pc) => Ok(pc),
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Word {
    run: Step,
    a: u8,
    b: u8,
    c: u8,
    d: u8,
    n: u32,
}
impl Word {
    /// Two of the small operands as one number.
    #[inline(always)]
    fn cd(self) -> u16 {
        u16::from_le_bytes([self.c, self.d])
    }
    #[inline(always)]
    fn small(self) -> i32 {
        i32::from(self.cd() as i16)
    }
    /// The operands of a word that may be of the wide kind, for functions
    /// with more registers than fit in a byte. Those take two bytes each, and
    /// what else there is moves to `n`.
    #[inline(always)]
    fn one<const WIDE: bool>(self) -> u16 {
        if WIDE {
            u16::from_le_bytes([self.a, self.b])
        } else {
            self.a.into()
        }
    }
    #[inline(always)]
    fn two<const WIDE: bool>(self) -> u16 {
        if WIDE {
            self.cd()
        } else {
            self.b.into()
        }
    }
    #[inline(always)]
    fn three<const WIDE: bool>(self) -> u16 {
        if WIDE {
            self.n as u16
        } else {
            self.c.into()
        }
    }
    #[inline(always)]
    fn number<const WIDE: bool>(self) -> i32 {
        if WIDE {
            self.n as i32
        } else {
            self.small()
        }
    }
}

/// What a call and a step look at, kept side by side.
pub(crate) struct Head {
    /// The instructions in their quick form, and one more at the end. Made
    /// when the function runs again or turns a loop: most functions of a page
    /// do neither, and words take more room than anything else of a function.
    words: OnceCell<Box<[Cell<Word>]>>,
    /// Whether it has run.
    ran: Cell<bool>,
    pub regs: u16,
    pub params: u8,
    /// When the first instruction only puts `this` in a register: where in the
    /// window. The call does it, and starts at the second instruction.
    pub this_reg: Option<u8>,
    /// Calling it takes no more than making a frame, once it has words.
    pub able: bool,
    /// The same for `new` with a class, which cannot be called without.
    pub maker: bool,
    /// Able and with words.
    quick: Cell<bool>,
    /// The same for `new`.
    builds: Cell<bool>,
    /// Small functions that it calls.
    blocks: OnceCell<Box<Blocks>>,
    /// Whether it is in a block of another function, which then runs it
    /// without anybody seeing it.
    inlined: Cell<bool>,
    /// An unsupported instruction cannot become movable on another call.
    cannot_inline: Cell<bool>,
    /// Whether it has been called since somebody asked last.
    used: Cell<bool>,
}
type Blocks = [OnceCell<Block>; BLOCKS];
/// How many calls in one function have a block.
const BLOCKS: usize = 24;
/// The most instructions a function in a block has, and registers.
const SMALL: usize = 32;
const SMALL_REGS: u16 = 40;

/// The words of a small function that calls nothing, with their registers
/// moved to where they are in the window of a function that calls it. There
/// they run without a frame, as if they were its own. Whatever they cannot do
/// is left to [`bail`], which makes the frame after all and goes on by the
/// function's own words.
pub(crate) struct Block {
    func: u32,
    /// Where in the window the function is, and where its result goes.
    at: u8,
    dst: u8,
    /// How many instructions make up the call.
    skip: u8,
    /// Whether it is called with `new`.
    new: bool,
    /// Which arguments the call leaves out.
    missing: (u8, u8),
    /// How often it could not go on.
    fails: Cell<u8>,
    words: Box<[Cell<Word>]>,
}
/// After as many fails a call is made in the usual way.
const FAILS: u8 = 6;

impl Head {
    #[inline(always)]
    fn block(&self, i: u32) -> Option<&Block> {
        self.blocks.get()?.get(i as usize)?.get()
    }
    pub fn new(ops: &[Op], regs: u16) -> Head {
        Head {
            words: OnceCell::new(),
            ran: Cell::new(false),
            regs,
            params: 0,
            this_reg: match ops.first() {
                Some(&Op::This { dst }) => place(dst),
                _ => None,
            },
            able: false,
            maker: false,
            quick: Cell::new(false),
            builds: Cell::new(false),
            blocks: OnceCell::new(),
            inlined: Cell::new(false),
            cannot_inline: Cell::new(false),
            used: Cell::new(false),
        }
    }
    pub fn is_inlined(&self) -> bool {
        self.inlined.get()
    }
    /// Whether it has been called since the last time this was asked. The next
    /// call goes the long way, which is how it is seen.
    pub fn take_used(&self) -> bool {
        self.quick.set(false);
        self.builds.set(false);
        self.used.replace(false)
    }
    /// The words, for a function that is about to go on at `pc`. None the
    /// first time.
    #[inline]
    pub fn warm(&self, ops: &[Op], pc: u32) -> Option<&[Cell<Word>]> {
        self.used.set(true);
        if let Some(words) = self.words.get() {
            self.quick.set(self.able);
            self.builds.set(self.able || self.maker);
            return Some(words);
        }
        // The first instruction may have been done by the call.
        if pc > 1 || !self.ran.replace(true) {
            return None;
        }
        Some(self.heat(ops))
    }
    #[inline(never)]
    fn heat(&self, ops: &[Op]) -> &[Cell<Word>] {
        self.quick.set(self.able);
        self.builds.set(self.able || self.maker);
        self.words.get_or_init(|| words(ops))
    }
}

/// The code of every function that has run, by its number. A place is filled
/// once and stays while anything runs, which is why running code can hold on
/// to it without counting. Functions with a higher number run too, but every
/// call of one goes the long way round.
pub(crate) struct Codes(Box<[Place; CODES]>);
type Place = OnceCell<Rc<Code>>;
#[inline(always)]
fn code_of(codes: &[Place; CODES], func: u32) -> Option<&Code> {
    Some(codes.get(func as usize)?.get()?)
}
const CODES: usize = 1 << 16;

impl Codes {
    pub fn new() -> Codes {
        let all: Box<[OnceCell<Rc<Code>>]> = (0..CODES).map(|_| OnceCell::new()).collect();
        match all.try_into() {
            Ok(all) => Codes(all),
            Err(_) => unreachable!("it was made with this length"),
        }
    }
    #[inline(always)]
    pub fn get(&self, func: u32) -> Option<&Code> {
        code_of(&self.0, func)
    }
    pub fn set(&self, func: u32, code: &Rc<Code>) {
        if let Some(place) = self.0.get(func as usize) {
            let _ = place.set(Rc::clone(code));
        }
    }
    /// Makes a place free for another function.
    pub fn clear(&mut self, func: u32) {
        if let Some(place) = self.0.get_mut(func as usize) {
            place.take();
        }
    }
}

/// What a method was found to be on the prototypes of objects of one shape.
/// While the epoch lasts it is still that, so neither the prototype nor the
/// function has to be looked at.
#[derive(Clone, Copy)]
pub(crate) struct Target {
    shape: ShapeId,
    epoch: u32,
    /// An object from a prototype, or undefined for an absent property.
    value: Value,
    /// If it is a script function that can be called without ado: which code,
    /// and the scope around it. Else [`NOT_QUICK`].
    func: u32,
    env: Env,
    /// Which of the caller's blocks does what it does, if one can.
    block: u32,
}
impl Target {
    /// Has every function looked up again before it is called without ado,
    /// for when some of them have lost their code.
    pub fn forget_functions(all: &mut [Target]) {
        for t in all {
            if !t.is_own() && t.func != NOT_QUICK {
                *t = NOTHING;
            }
        }
    }
    /// A property of the objects themselves, which is in slot `func`.
    fn is_own(&self) -> bool {
        self.epoch == OWN_READ || self.epoch == OWN_WRITE
    }
}
/// In place of an epoch, which hardly gets that far.
const OWN_READ: u32 = u32::MAX;
const OWN_WRITE: u32 = u32::MAX - 1;
/// A place's `targets` when it has none.
const NO_TARGETS: u32 = u32::MAX;
/// There is a list of them, of [`SHAPES`] or some doublings more.
const MANY: u32 = 1 << 31;
/// And some are for the objects' own properties.
const MIXED: u32 = 1 << 30;
/// There are none, as the word itself knows the one shape there was. The slot
/// is here.
const SEEN_OWN: u32 = 1 << 29;
/// Where the number of doublings is, and the most there are.
const SIZE: u32 = 26;
const MOST: u32 = 4;
/// Where the list starts.
const BASE: u32 = (1 << SIZE) - 1;
const NOT_QUICK: u32 = u32::MAX;
const NOTHING: Target = Target {
    shape: ShapeId::NONE,
    epoch: 0,
    value: Value::UNDEFINED,
    func: NOT_QUICK,
    env: Env::NONE,
    block: u32::MAX,
};
/// How many shapes a place can know targets for at first, once it has met a
/// second.
const SHAPES: usize = 8;

/// With checks on, the compiler does not promise to turn the call of the next
/// step into a jump. Each step then goes back to where it was called from.
const CHAINED: bool = !cfg!(debug_assertions);

/// Runs a function from one of its instructions on.
#[inline(always)]
pub(crate) fn enter<'a>(
    vm: &'a mut Vm,
    code: &'a Code,
    words: Option<&'a [Cell<Word>]>,
    pc: u32,
    codes: &'a Codes,
    stack: &'a Stack,
) -> Exit {
    let Some(words) = words else {
        return once(vm, code, pc);
    };
    let regs = window(&stack.0, vm.base - FRONT);
    let mut m = Run {
        vm,
        codes: &codes.0,
        stack: &stack.0,
        code,
        words,
        inner: None,
        back: &[],
        #[cfg(debug_assertions)]
        resume: None,
    };
    let t = m.at(pc);
    #[cfg(debug_assertions)]
    {
        let mut next = (regs, t);
        while let (regs, [word, ..]) = next {
            let exit = (word.get().run)(&mut m, regs, next.1);
            let Some(to) = m.resume.take() else {
                return exit;
            };
            next = to;
        }
        Exit::Done
    }
    #[cfg(not(debug_assertions))]
    match t.first() {
        Some(w) => (w.get().run)(&mut m, regs, t),
        None => Exit::Done,
    }
}

/// Runs a function that may never run again, by the book. When it goes back to
/// where it was it is no longer one of those.
fn once(vm: &mut Vm, code: &Code, mut pc: u32) -> Exit {
    loop {
        match vm.step(code, pc).split() {
            Ok(to) if to <= pc => {
                code.head.heat(&code.ops);
                if let Some(f) = vm.frames.last_mut() {
                    f.pc = to;
                }
                return Exit::Switch;
            }
            Ok(to) => pc = to,
            Err(exit) => return exit,
        }
    }
}

/// Goes on with the first of some words.
macro_rules! go {
    ($m:ident, $regs:expr, $t:expr) => {{
        let t: &'a [Cell<Word>] = $t;
        if CHAINED {
            let Some(w) = t.first() else {
                return Exit::Done;
            };
            return (w.get().run)($m, $regs, t);
        }
        #[cfg(debug_assertions)]
        {
            $m.resume = Some(($regs, t));
        }
        return Exit::Switch;
    }};
}

/// One kind of step. The body sees its own word and says how to go on:
/// `next!()` for the instruction after it, `next!(n)` to leave some out,
/// `jump!(to)` for another place, or `rest!()` to have it done thoroughly.
macro_rules! step {
    ($(#[$a:meta])* fn $name:ident $(<$(const $g:ident: $ty:ty),*>)? ($m:ident, $regs:ident, $w:ident, $t:ident, $d:tt) $body:block) => {
        $(#[$a])*
        fn $name<'a $($(, const $g: $ty)*)?>(
            $m: &mut Run<'a>,
            $regs: Regs<'a>,
            $t: &'a [Cell<Word>],
        ) -> Exit {
            let [word, after, ..] = $t else {
                return Exit::Done;
            };
            let $w = word.get();
            let after = after.get().run;
            let _ = (&$w, after);
            #[allow(unused_macros)]
            macro_rules! next {
                () => {{
                    if CHAINED {
                        return after($m, $regs, &$t[1..]);
                    }
                    go!($m, $regs, &$t[1..])
                }};
                ($d skip:expr) => {
                    go!($m, $regs, $t.get($d skip as usize..).unwrap_or(&[]))
                };
            }
            #[allow(unused_macros)]
            macro_rules! jump {
                ($d to:expr) => {
                    go!($m, $regs, $m.at($d to))
                };
            }
            #[allow(unused_macros)]
            macro_rules! rest {
                () => {
                    return thorough($m, $regs, $t)
                };
            }
            $body
        }
    };
}

/// Does an instruction the thorough way and goes on after it.
#[inline(never)]
fn thorough<'a>(m: &mut Run<'a>, regs: Regs<'a>, t: &'a [Cell<Word>]) -> Exit {
    if m.inner.is_some() {
        return bail(m, regs, t);
    }
    match m.step(t).split() {
        Ok(to) => go!(m, regs, m.at(to)),
        Err(Exit::Switch) => land(m),
        Err(exit) => exit,
    }
}
/// Goes on in the function that is on top now. What [`Vm::run`] would do,
/// without going back to it.
#[inline(never)]
fn land<'a>(m: &mut Run<'a>) -> Exit {
    let vm = &mut *m.vm;
    let Some(f) = vm.frames.last() else {
        return Exit::Switch;
    };
    let pc = f.pc;
    let Some((code, words)) = code_of(m.codes, f.func).and_then(|c| Some((c, c.head.words.get()?)))
    else {
        return Exit::Switch;
    };
    (vm.base, vm.env) = (f.base, f.env);
    let mark = vm.run_mark;
    vm.heap.temps.truncate(mark);
    let regs = window(m.stack, vm.base - FRONT);
    m.code = code;
    m.words = words;
    go!(m, regs, m.at(pc))
}

/// Makes a script function the running one and starts it. Its number, its code
/// and the scope around it are known, and it is one of the quick ones. It is
/// at `at` in the window, with `argc` arguments after `this`; `skip` is how
/// many instructions of the caller this takes. Does nothing when there is no
/// room.
macro_rules! begin {
    ($m:ident, $t:ident, $callee:expr, $func:expr, $env:expr, $at:expr, $argc:expr, $dst:expr, $skip:expr $(, new $made:expr)?) => {{
        let (callee, func, env): (&'a Code, u32, Env) = ($callee, $func, $env);
        let head = &callee.head;
        let words = head.words.get().map_or(&[][..], |w| &w[..]);
        let pc = $m.pc($t) + $skip;
        let vm = &mut *$m.vm;
        // Where the callee's registers start, just after itself and `this`.
        let to = vm.base + u32::from($at);
        let count = vm.frames.count;
        if (to as usize) < STACK - ROOM {
            if let Some([caller, frame, ..]) = vm.frames.list.get_mut(count.wrapping_sub(1)..) {
                caller.pc = pc;
                // Without flags, nobody looks at what is left as it was.
                frame.func = func;
                frame.pc = 0;
                frame.base = to;
                frame.env = env;
                frame.dst = ($dst - FRONT as u8).into();
                frame.regs = head.regs;
                frame.flags = 0;
                $(
                    frame.flags = crate::interp::mode::CONSTRUCT;
                    frame.new_target = $made;
                    frame.gen = Obj::NONE;
                )?
                vm.frames.count = count + 1;
                (vm.base, vm.env) = (to, env);
                let regs = window($m.stack, to - FRONT);
                for i in $argc..head.params {
                    put(regs, i + FRONT as u8, Value::UNDEFINED);
                }
                $m.code = callee;
                $m.words = words;
                if let Some(r) = head.this_reg {
                    let this = get(regs, THIS);
                    if this.is_object() {
                        put(regs, r, this);
                        go!($m, regs, words.get(1..).unwrap_or(&[]))
                    }
                }
                go!($m, regs, words)
            }
        }
    }};
}
/// The most registers a function that is called the quick way has, and some
/// more for whatever works above them.
const ROOM: usize = 1024 + 64;
pub(crate) const QUICK_REGS: u16 = 1024;

// ---- Small functions in place of their calls ----

/// A word of a function that calls nothing, for a block whose registers start
/// `by` places further on. Only what works without a frame can be in one.
fn moved(code: &Code, i: usize, by: u8, dst: u8, new: bool) -> Option<Word> {
    use Op::*;
    let w = code.head.words.get()?.get(i)?.get();
    let one = Word { a: w.a + by, ..w };
    let two = Word {
        b: w.b.wrapping_add(by),
        ..one
    };
    let three = Word {
        c: w.c.wrapping_add(by),
        ..two
    };
    let ahead = |to: u32| to as usize > i;
    let tests = matches!(code.ops.get(i + 1), Some(&Jump { to }) if to as usize > i + 1);
    Some(match code.ops[i] {
        This { .. } => Word {
            run: this_object,
            b: by + THIS,
            ..one
        },
        Move { .. } => match code.ops.get(i + 1) {
            Some(Move { .. }) => Word {
                d: w.d + by,
                ..three
            },
            _ => two,
        },
        Int { .. } | Str { .. } | Undef { .. } | Null { .. } | Bool { .. } | Undefs { .. } => one,
        Add { .. } | Sub { .. } | Mul { .. } | Div { .. } | Mod { .. } => three,
        BitAnd { .. } | BitOr { .. } | BitXor { .. } | Shl { .. } | Shr { .. } | UShr { .. } => {
            three
        }
        Eq { .. } | Ne { .. } | StrictEq { .. } | StrictNe { .. } => three,
        Lt { .. } | Le { .. } | Gt { .. } | Ge { .. } => three,
        AddI { .. } | SubI { .. } | MulI { .. } | Inc { .. } => two,
        BitAndI { .. } | BitOrI { .. } | ShlI { .. } | ShrI { .. } | UShrI { .. } => two,
        Neg { .. } | Plus { .. } | ToNumeric { .. } | BitNot { .. } | Not { .. } => two,
        Jump { to } if ahead(to) => w,
        JumpIf { to, .. } | JumpNullish { to, .. } | JumpUndef { to, .. } if ahead(to) => one,
        TestLt { .. } | TestLe { .. } | TestGt { .. } | TestGe { .. } if tests => two,
        TestEq { .. } | TestStrictEq { .. } if tests => two,
        TestLtI { .. } | TestLeI { .. } | TestGtI { .. } | TestGeI { .. } if tests => one,
        TestStrictEqI { .. } if tests => one,
        GetGlobal { .. } => one,
        // Without a shape the word goes by its site, which the running code
        // does not have.
        GetField { .. } if w.n == ShapeId::NONE.0 => Word {
            run: find_field::<false>,
            ..two
        },
        GetField { .. } => two,
        PutField { .. } | GetLength { .. } => two,
        GetElem { .. } | PutElem { .. } => three,
        GetPrivate { .. } | PutPrivate { .. } | DefineField { .. } => three,
        AddPrivate { kind: 3, .. } => three,
        InstanceOf { .. } => three,
        Typeof { .. } => two,
        // The scope around a function is known by the function only.
        GetVar { depth, .. }
        | GetVarCheck { depth, .. }
        | PutVar { depth, .. }
        | PutVarCheck { depth, .. } => {
            let run: Step = match code.ops[i] {
                GetVar { .. } | GetVarCheck { .. } => get_inner_var,
                _ => put_inner_var,
            };
            Word {
                run,
                b: by,
                c: u8::try_from(depth).ok()?,
                ..one
            }
        }
        Return { .. } if new => Word {
            run: give_made,
            b: dst,
            c: by + THIS,
            ..one
        },
        ReturnUndef if new => Word {
            run: give_made,
            a: by + THIS,
            b: dst,
            c: by + THIS,
            ..w
        },
        Return { .. } => Word {
            run: give_inner,
            b: dst,
            ..one
        },
        ReturnUndef => Word {
            run: give_inner_nothing,
            b: dst,
            ..w
        },
        _ => return None,
    })
}
/// Finds or makes the block for a call of a function that is a quick one.
fn block_for(m: &Run, func: u32, at: u8, argc: u8, dst: u8, skip: u8, new: bool) -> Option<u32> {
    let code = code_of(m.codes, func)?;
    // Without the jumps between steps each one starts from a frame.
    let small = CHAINED
        && !code.head.cannot_inline.get()
        && code.ops.len() <= SMALL
        && code.regs <= SMALL_REGS
        && code.head.builds.get()
        && u16::from(at) + FRONT as u16 + code.regs < 250;
    if !small {
        return None;
    }
    let word = |i| moved(code, i, at, dst, new);
    let blocks = m
        .code
        .head
        .blocks
        .get_or_init(|| Box::new([const { OnceCell::new() }; BLOCKS]));
    for (n, place) in blocks.iter().enumerate() {
        if let Some(b) = place.get() {
            if (b.func, b.at, b.dst, b.skip, b.new, b.missing.0) != (func, at, dst, skip, new, argc)
            {
                continue;
            }
            if b.fails.get() >= FAILS {
                return None;
            }
            // The function's own words have learned something meanwhile.
            for (i, cell) in b.words.iter().enumerate().take(code.ops.len()) {
                cell.set(word(i)?);
            }
            return Some(n as u32);
        }
        let words: Option<Box<[_]>> = (0..code.ops.len())
            .map(word)
            .chain([Some(END)])
            .map(|w| w.map(Cell::new))
            .collect();
        let Some(words) = words else {
            // moved rejects unsupported opcodes, backward jumps and scope
            // depths that do not fit. None depends on the caller.
            code.head.cannot_inline.set(true);
            return None;
        };
        code.head.inlined.set(true);
        let _ = place.set(Block {
            func,
            at,
            dst,
            skip,
            new,
            missing: (argc, code.head.params),
            fails: Cell::new(0),
            words,
        });
        return Some(n as u32);
    }
    None
}
/// Runs a block in place of a call.
macro_rules! enter_block {
    ($m:ident, $regs:ident, $t:ident, $block:expr) => {{
        let block: &'a Block = $block;
        for i in block.missing.0..block.missing.1 {
            put($regs, block.at + FRONT as u8 + i, Value::UNDEFINED);
        }
        $m.inner = Some(block);
        $m.back = $t.get(block.skip as usize..).unwrap_or(&[]);
        go!($m, $regs, &block.words)
    }};
}
/// The scope around a function that is a closure.
#[inline(always)]
fn around(vm: &Vm, f: Value) -> Env {
    match vm.heap.at(f.object_place()).map(|ob| &ob.head.kind) {
        Some(Kind::Closure { env, .. }) => *env,
        _ => Env::NONE,
    }
}
step! {
    fn get_inner_var(m, regs, w, t, $) {
        let mut e = around(m.vm, get(regs, w.b));
        for _ in 0..w.c {
            e = m.vm.heap.env(e).parent;
        }
        let v = m.vm.heap.env(e).get(w.n);
        if v.is_empty() {
            rest!()
        }
        put(regs, w.a, v);
        next!()
    }
}
step! {
    fn put_inner_var(m, regs, w, t, $) {
        let v = get(regs, w.a);
        let mut e = around(m.vm, get(regs, w.b));
        for _ in 0..w.c {
            e = m.vm.heap.env(e).parent;
        }
        let scope = m.vm.heap.env_mut(e);
        if scope.get(w.n).is_empty() {
            rest!()
        }
        scope.set(w.n, v);
        next!()
    }
}
/// Goes on in a function's own words where its block cannot.
#[cold]
#[inline(never)]
fn bail<'a>(m: &mut Run<'a>, regs: Regs<'a>, t: &'a [Cell<Word>]) -> Exit {
    let back = std::mem::take(&mut m.back);
    let Some((block, code)) = m
        .inner
        .take()
        .and_then(|b| Some((b, code_of(m.codes, b.func)?)))
    else {
        unreachable!("something runs in a block that is none");
    };
    let pc = (block.words.len() - t.len()) as u32;
    let after = m.pc(back);
    // The call finds out again what it calls, and what that has learned.
    block.fails.set(block.fails.get().saturating_add(1));
    if let Some(call) = m.words.get((after - u32::from(block.skip)) as usize) {
        let run = match (block.skip, block.new) {
            (1, false) => find_call,
            (1, true) => find_make,
            _ => find_field::<true>,
        };
        call.set(Word { run, ..call.get() });
    }
    let f = get(regs, block.at);
    let env = around(m.vm, f);
    let vm = &mut *m.vm;
    if let Some(f) = vm.frames.last_mut() {
        f.pc = after;
    }
    let base = vm.base + u32::from(block.at);
    vm.frames.push(crate::interp::Frame {
        func: block.func,
        pc,
        base,
        env,
        dst: R::from(block.dst) - FRONT as R,
        regs: code.regs,
        flags: if block.new {
            crate::interp::mode::CONSTRUCT
        } else {
            0
        },
        new_target: Obj(f.object_place() as u32),
        ..crate::interp::Frame::EMPTY
    });
    (vm.base, vm.env) = (base, env);
    m.code = code;
    m.words = code.head.words.get().map_or(&[], |w| &w[..]);
    let regs = window(m.stack, base - FRONT);
    go!(m, regs, m.at(pc))
}

// ---- Values ----

step! {
    fn mov<const WIDE: bool>(m, regs, w, t, $) {
        put(regs, w.one::<WIDE>(), get(regs, w.two::<WIDE>()));
        next!()
    }
}
// Two moves in a row, as in front of a call.
step! {
    fn mov2(m, regs, w, t, $) {
        put(regs, w.a, get(regs, w.b));
        put(regs, w.c, get(regs, w.d));
        next!(2)
    }
}
step! {
    fn int<const WIDE: bool>(m, regs, w, t, $) {
        put(regs, w.one::<WIDE>(), Value::int(w.n as i32));
        next!()
    }
}
// A value without a payload worth mentioning: undefined, null, a boolean.
step! {
    fn special<const WIDE: bool>(m, regs, w, t, $) {
        put(regs, w.one::<WIDE>(), Value::special(w.n));
        next!()
    }
}
step! {
    fn constant<const WIDE: bool>(m, regs, w, t, $) {
        let Some(&v) = m.code.consts.get(w.n as usize) else { rest!() };
        put(regs, w.one::<WIDE>(), v);
        next!()
    }
}
step! {
    fn name<const WIDE: bool>(m, regs, w, t, $) {
        let Some(s) = m.vm.heap.known_name(w.n) else { rest!() };
        put(regs, w.one::<WIDE>(), Value::string(s));
        next!()
    }
}
step! {
    fn undefs(m, regs, w, t, $) {
        let (from, n) = (w.a as usize, w.b as usize);
        let Some(all) = regs.get(from..from + n) else { rest!() };
        for v in all {
            v.set(Value::UNDEFINED);
        }
        next!()
    }
}
step! {
    fn check(m, regs, w, t, $) {
        if get(regs, w.a).is_empty() {
            rest!()
        }
        next!()
    }
}
// `this` where it is an object already.
step! {
    fn this(m, regs, w, t, $) {
        let v = get(regs, THIS);
        if !v.is_object() && !m.code.strict {
            rest!()
        }
        put(regs, w.a, v);
        next!()
    }
}

// The function that runs.
step! {
    fn callee(m, regs, w, t, $) {
        put(regs, w.a, get(regs, 0u8));
        next!()
    }
}
step! {
    fn save_scope(m, regs, w, t, $) {
        put(regs, w.a, Value::env(m.vm.env));
        next!()
    }
}
// Before something is taken out of a value.
step! {
    fn coercible(m, regs, w, t, $) {
        if get(regs, w.a).is_nullish() {
            rest!()
        }
        next!()
    }
}
// What is a text already.
step! {
    fn text(m, regs, w, t, $) {
        let v = get(regs, w.b);
        if !v.is_string() {
            rest!()
        }
        put(regs, w.a, v);
        next!()
    }
}
step! {
    fn choose(m, regs, w, t, $) {
        let (Some(n), Some((low, targets, default))) =
            (get(regs, w.a).as_int(), m.code.rare().tables.get(w.n as usize))
        else {
            rest!()
        };
        // Below the first one it is no small number either.
        let to = n.checked_sub(*low).and_then(|i| targets.get(i as u32 as usize));
        jump!(*to.unwrap_or(default))
    }
}
/// Whether an object has what another value names. The empty value when it
/// takes more than looking.
#[inline(never)]
fn has(vm: &mut Vm, k: Value, o: Value) -> Value {
    let key = match (k.as_string(), k.as_symbol()) {
        (Some(s), _) => vm.heap.known_atom(s),
        (_, key) => key,
    };
    let (Some(o), Some(key)) = (o.as_object(), key) else {
        return Value::EMPTY;
    };
    vm.has_quick(o, key).map_or(Value::EMPTY, Value::bool)
}
step! {
    fn is_in(m, regs, w, t, $) {
        let v = has(m.vm, get(regs, w.b), get(regs, w.c));
        if v.is_empty() {
            rest!()
        }
        put(regs, w.a, v);
        next!()
    }
}
/// The object behind a `with` if a name is one of its properties, else
/// nothing. The empty value when it takes more than looking.
#[inline(never)]
fn behind(vm: &mut Vm, holder: Value, key: Atom) -> Value {
    let Some(o) = holder.as_object() else {
        return Value::UNDEFINED;
    };
    match vm.has_quick(o, key) {
        Some(false) => Value::UNDEFINED,
        // It may say that the name is not meant.
        Some(true) if vm.has_quick(o, crate::atom::sym::UNSCOPABLES) == Some(false) => holder,
        _ => Value::EMPTY,
    }
}
step! {
    fn find_in(m, regs, w, t, $) {
        let Some(site) = m.code.sites.get(w.n as usize) else { rest!() };
        let mut e = m.vm.env;
        for _ in 0..w.b {
            e = m.vm.heap.env(e).parent;
        }
        let v = behind(m.vm, m.vm.heap.env(e).get(0), site.key);
        if v.is_empty() {
            rest!()
        }
        if v.is_undefined() {
            next!()
        }
        put(regs, w.a, v);
        next!(2)
    }
}
step! {
    fn for_in_next(m, regs, w, t, $) {
        let v = m.vm.for_in_quick(get(regs, w.b));
        if v.is_empty() {
            rest!()
        }
        put(regs, w.a, v);
        next!(2)
    }
}

// The same in a block, for the function's own `this`.
step! {
    fn this_object(m, regs, w, t, $) {
        let v = get(regs, w.b);
        if !v.is_object() {
            rest!()
        }
        put(regs, w.a, v);
        next!()
    }
}

// ---- Arithmetic ----

const ADD: u8 = 0;
const SUB: u8 = 1;
const MUL: u8 = 2;

/// `+`, `-` and `*` of two numbers. Nothing when one is no number.
#[inline(always)]
fn sum<const OP: u8>(x: Value, y: Value) -> Option<Value> {
    if let Some((i, j)) = Value::both_int(x, y) {
        let n = match OP {
            ADD => i.checked_add(j),
            SUB => i.checked_sub(j),
            // Nothing times a negative number is minus zero.
            _ => i.checked_mul(j).filter(|&n| n != 0 || (i | j) >= 0),
        };
        if let Some(n) = n {
            return Some(Value::int(n));
        }
        return Some(floats::<OP>(f64::from(i), f64::from(j)));
    }
    let (p, q) = Value::both_num(x, y)?;
    Some(floats::<OP>(p, q))
}
#[inline(always)]
fn floats<const OP: u8>(p: f64, q: f64) -> Value {
    Value::sum(match OP {
        ADD => p + q,
        SUB => p - q,
        _ => p * q,
    })
}

step! {
    fn arith<const OP: u8, const WIDE: bool>(m, regs, w, t, $) {
        let (x, y) = (get(regs, w.two::<WIDE>()), get(regs, w.three::<WIDE>()));
        if x.is_double() && y.is_double() {
            // What was a fraction once mostly stays one.
            t[0].set(Word { run: arith_floats::<OP, WIDE>, ..w });
        }
        let Some(v) = sum::<OP>(x, y) else {
            if OP == ADD && x.is_string() && y.is_string() {
                return join::<WIDE>(m, regs, t);
            }
            rest!()
        };
        put(regs, w.one::<WIDE>(), v);
        next!()
    }
}
// Two texts, one after the other.
step! {
    #[inline(never)]
    fn join<const WIDE: bool>(m, regs, w, t, $) {
        let v = joined(m.vm, get(regs, w.two::<WIDE>()), get(regs, w.three::<WIDE>()));
        if v.is_empty() {
            rest!()
        }
        put(regs, w.one::<WIDE>(), v);
        next!()
    }
}
/// The empty value when they are no texts, or too long together.
#[inline(never)]
fn joined(vm: &mut Vm, x: Value, y: Value) -> Value {
    let (Some(x), Some(y)) = (x.as_string(), y.as_string()) else {
        return Value::EMPTY;
    };
    if vm.heap.str_len(x) + vm.heap.str_len(y) > crate::vm::MAX_STRING {
        return Value::EMPTY;
    }
    vm.heap.raw_concat(x, y).into()
}
// The same where both numbers have been fractions, which are looked for first.
step! {
    fn arith_floats<const OP: u8, const WIDE: bool>(m, regs, w, t, $) {
        let (x, y) = (get(regs, w.two::<WIDE>()), get(regs, w.three::<WIDE>()));
        if let Some((p, q)) = Value::both_double(x, y) {
            put(regs, w.one::<WIDE>(), floats::<OP>(p, q));
            next!()
        }
        arith::<OP, WIDE>(m, regs, t)
    }
}
step! {
    fn arith_small<const OP: u8, const WIDE: bool>(m, regs, w, t, $) {
        let Some(v) = sum::<OP>(get(regs, w.two::<WIDE>()), Value::int(w.number::<WIDE>())) else { rest!() };
        put(regs, w.one::<WIDE>(), v);
        next!()
    }
}
step! {
    fn div<const WIDE: bool>(m, regs, w, t, $) {
        let Some((p, q)) = Value::both_num(get(regs, w.two::<WIDE>()), get(regs, w.three::<WIDE>())) else { rest!() };
        put(regs, w.one::<WIDE>(), Value::num(p / q));
        next!()
    }
}
step! {
    fn modulo(m, regs, w, t, $) {
        match Value::both_int(get(regs, w.b), get(regs, w.c)) {
            Some((i, j)) if i >= 0 && j > 0 => put(regs, w.a, Value::int(i % j)),
            _ => rest!(),
        }
        next!()
    }
}
step! {
    fn neg<const WIDE: bool>(m, regs, w, t, $) {
        let x = get(regs, w.two::<WIDE>());
        put(regs, w.one::<WIDE>(), match x.as_int() {
            Some(i) if i != 0 && i != i32::MIN => Value::int(-i),
            _ => match x.as_num() {
                Some(p) => Value::num(-p),
                None => rest!(),
            },
        });
        next!()
    }
}
// What `+x` and the start of `x++` do to a number: nothing.
step! {
    fn numeric<const WIDE: bool>(m, regs, w, t, $) {
        let x = get(regs, w.two::<WIDE>());
        if !x.is_number() {
            rest!()
        }
        put(regs, w.one::<WIDE>(), x);
        next!()
    }
}

const AND: u8 = 0;
const OR: u8 = 1;
const XOR: u8 = 2;
const SHL: u8 = 3;
const SHR: u8 = 4;
const USHR: u8 = 5;

/// The low bits of a number that is a whole one, or small enough.
#[inline(always)]
fn bits_of(v: Value) -> Option<i32> {
    if let Some(i) = v.as_int() {
        return Some(i);
    }
    crate::number::quick_int32(v.as_num()?)
}
#[inline(always)]
fn bitwise<const OP: u8>(i: i32, j: i32) -> Value {
    Value::int(match OP {
        AND => i & j,
        OR => i | j,
        XOR => i ^ j,
        SHL => i.wrapping_shl(j as u32),
        SHR => i.wrapping_shr(j as u32),
        _ => return Value::from_u32((i as u32).wrapping_shr(j as u32)),
    })
}
step! {
    fn bits<const OP: u8, const WIDE: bool>(m, regs, w, t, $) {
        let (Some(i), Some(j)) = (bits_of(get(regs, w.two::<WIDE>())), bits_of(get(regs, w.three::<WIDE>()))) else {
            rest!()
        };
        put(regs, w.one::<WIDE>(), bitwise::<OP>(i, j));
        next!()
    }
}
step! {
    fn bits_small<const OP: u8, const WIDE: bool>(m, regs, w, t, $) {
        let Some(i) = bits_of(get(regs, w.two::<WIDE>())) else { rest!() };
        put(regs, w.one::<WIDE>(), bitwise::<OP>(i, w.number::<WIDE>()));
        next!()
    }
}
step! {
    fn bit_not(m, regs, w, t, $) {
        let Some(i) = bits_of(get(regs, w.b)) else { rest!() };
        put(regs, w.a, Value::int(!i));
        next!()
    }
}

// ---- Comparing ----

const LT: u8 = 0;
const LE: u8 = 1;
const GT: u8 = 2;
const GE: u8 = 3;
/// `==`, with everything that has to be converted left out.
const EQ: u8 = 4;
const SAME: u8 = 5;

#[inline(always)]
fn compare<const OP: u8>(x: Value, y: Value) -> Option<bool> {
    if let Some((i, j)) = Value::both_int(x, y) {
        return Some(match OP {
            LT => i < j,
            LE => i <= j,
            GT => i > j,
            GE => i >= j,
            _ => i == j,
        });
    }
    if let Some((p, q)) = Value::both_num(x, y) {
        return Some(match OP {
            LT => p < q,
            LE => p <= q,
            GT => p > q,
            GE => p >= q,
            _ => p == q,
        });
    }
    if OP < EQ {
        return None;
    }
    if x == y {
        return Some(true);
    }
    // Two different objects are never equal, nor is an object to undefined
    // unless it pretends to be that.
    if OP == EQ {
        return (x.is_object() && y.is_object()).then_some(false);
    }
    (x.stands_for_itself() || y.stands_for_itself()).then_some(false)
}

/// Whether two values that are not both numbers are equal, where telling
/// takes a look at the heap but no code of the page.
#[inline(never)]
fn alike(vm: &mut Vm, strict: bool, x: Value, y: Value) -> Option<bool> {
    if x.is_string() && y.is_string() {
        return Some(vm.strict_equals(x, y));
    }
    if strict {
        return Some(vm.strict_equals(x, y));
    }
    if x.is_nullish() || y.is_nullish() {
        let other = if x.is_nullish() { y } else { x };
        return Some(match other.as_object() {
            Some(o) => vm.heap.obj(o).flags & flag::MASQUERADES != 0,
            None => other.is_nullish(),
        });
    }
    // Truth counts as a number.
    let number = |v: Value| {
        if v.is_bool() {
            Some(f64::from(v == Value::TRUE))
        } else {
            v.as_num()
        }
    };
    Some(number(x)? == number(y)?)
}
macro_rules! compared {
    ($m:ident, $op:ident, $x:expr, $y:expr) => {{
        let (x, y) = ($x, $y);
        match compare::<$op>(x, y) {
            Some(b) => b,
            None if $op < EQ => rest!(),
            None => match alike($m.vm, $op == SAME, x, y) {
                Some(b) => b,
                None => rest!(),
            },
        }
    }};
}
step! {
    fn relate<const OP: u8, const WANT: bool, const WIDE: bool>(m, regs, w, t, $) {
        let b = compared!(m, OP, get(regs, w.two::<WIDE>()), get(regs, w.three::<WIDE>()));
        put(regs, w.one::<WIDE>(), Value::bool(b == WANT));
        next!()
    }
}
/// The truth of a value that needs no looking at the heap.
#[inline(always)]
fn truth(v: Value) -> Option<bool> {
    if v.is_bool() {
        return Some(v == Value::TRUE);
    }
    if let Some(n) = v.as_int() {
        return Some(n != 0);
    }
    if v.is_nullish() {
        return Some(false);
    }
    None
}
step! {
    fn not(m, regs, w, t, $) {
        let v = get(regs, w.b);
        let b = match truth(v) {
            Some(b) => b,
            None => m.vm.truthy(v),
        };
        put(regs, w.a, Value::bool(!b));
        next!()
    }
}

// ---- Jumps ----

/// The turn of a loop, now and then a chance to collect or stop.
macro_rules! turn {
    ($m:ident, $t:ident) => {
        $m.vm.heap.poll -= 1;
        if $m.vm.heap.poll <= 0 {
            return pause($m, $t);
        }
    };
}
/// Collects or stops when that is due, and starts the same instruction again.
/// Going all the way back for it also bounds how deep the steps could ever
/// call each other if some target did not turn their calls into jumps.
#[cold]
#[inline(never)]
fn pause(m: &mut Run, t: &[Cell<Word>]) -> Exit {
    let pc = m.pc(t);
    m.settle();
    if let Some(f) = m.vm.frames.last_mut() {
        f.pc = pc;
    }
    match m.vm.poll() {
        Ok(()) if m.vm.wants_rest() => {
            m.vm.put_by(None);
            Exit::Done
        }
        Ok(()) => Exit::Switch,
        Err(thrown) => {
            // An error belongs to the instruction before the noted place.
            if let Some(f) = m.vm.frames.last_mut() {
                f.pc = pc + 1;
            }
            m.vm.pending = Some(thrown);
            Exit::Throw
        }
    }
}

// Forwards, by how far. Only loops go back.
step! {
    fn jump(m, regs, w, t, $) {
        next!(w.n)
    }
}
step! {
    fn jump_back(m, regs, w, t, $) {
        jump!(w.n)
    }
}
step! {
    fn turn(m, regs, w, t, $) {
        turn!(m, t);
        jump!(w.n)
    }
}
step! {
    fn jump_if<const WANT: bool, const WIDE: bool>(m, regs, w, t, $) {
        let v = get(regs, w.one::<WIDE>());
        let b = match truth(v) {
            Some(b) => b,
            None => m.vm.truthy(v),
        };
        if b == WANT {
            next!(w.n)
        }
        next!()
    }
}
step! {
    fn jump_nullish<const WANT: bool>(m, regs, w, t, $) {
        if get(regs, w.a).is_nullish() == WANT {
            next!(w.n)
        }
        next!()
    }
}
step! {
    fn jump_undef<const WANT: bool>(m, regs, w, t, $) {
        if get(regs, w.a).is_undefined() == WANT {
            next!(w.n)
        }
        next!()
    }
}
// A comparison and the jump after it. `LOOP` when that jump closes a loop.
step! {
    fn test<const OP: u8, const WANT: bool, const LOOP: bool, const WIDE: bool>(m, regs, w, t, $) {
        let b = compared!(m, OP, get(regs, w.one::<WIDE>()), get(regs, w.two::<WIDE>()));
        if b == WANT {
            if LOOP {
                turn!(m, t);
                jump!(w.n)
            }
            next!(w.n)
        }
        next!(2)
    }
}
step! {
    fn test_small<const OP: u8, const WANT: bool, const LOOP: bool, const WIDE: bool>(m, regs, w, t, $) {
        let x = get(regs, w.one::<WIDE>());
        let b = if let Some(i) = x.as_int() {
            let j = w.small();
            match OP {
                LT => i < j,
                LE => i <= j,
                GT => i > j,
                GE => i >= j,
                _ => i == j,
            }
        } else {
            match compare::<OP>(x, Value::int(w.small())) {
                Some(b) => b,
                None => rest!(),
            }
        };
        if b == WANT {
            if LOOP {
                turn!(m, t);
                jump!(w.n)
            }
            next!(w.n)
        }
        next!(2)
    }
}

// ---- Two instructions in one step ----
//
// Each does what the word says it stands at, then the one after it. That one
// keeps its own word, which is also what says what it works on: whatever the
// second half does not know is left to it, and so is a jump to it. The first
// half leaves what it does not know to its step alone.

// `x * y + z` and its like.
step! {
    fn arith2<const ONE: u8, const TWO: u8>(m, regs, w, t, $) {
        let v = t[1].get();
        let (x, y) = (get(regs, w.b), get(regs, w.c));
        if x.is_double() && y.is_double() {
            t[0].set(Word { run: arith2_floats::<ONE, TWO>, ..w });
        }
        let Some(r) = sum::<ONE>(x, y) else { rest!() };
        put(regs, w.a, r);
        let Some(r) = sum::<TWO>(get(regs, v.b), get(regs, v.c)) else { next!() };
        put(regs, v.a, r);
        next!(2)
    }
}
step! {
    fn arith2_floats<const ONE: u8, const TWO: u8>(m, regs, w, t, $) {
        let v = t[1].get();
        if let Some((p, q)) = Value::both_double(get(regs, w.b), get(regs, w.c)) {
            put(regs, w.a, floats::<ONE>(p, q));
            if let Some((p, q)) = Value::both_double(get(regs, v.b), get(regs, v.c)) {
                put(regs, v.a, floats::<TWO>(p, q));
                next!(2)
            }
            next!()
        }
        arith2::<ONE, TWO>(m, regs, t)
    }
}
// An element, and what is worked out with it.
step! {
    fn elem_arith<const OP: u8>(m, regs, w, t, $) {
        let v = t[1].get();
        let (o, k) = (get(regs, w.b), get(regs, w.c));
        if let (Some(ob), Some(i)) = (m.vm.heap.at(o.object_place()), k.as_int()) {
            if ob.flags & flag::EXOTIC == 0 {
                if let Some(x) = ob.elem(i as usize) {
                    put(regs, w.a, x);
                    let (x, y) = (get(regs, v.b), get(regs, v.c));
                    let r = match Value::both_double(x, y) {
                        Some((p, q)) => floats::<OP>(p, q),
                        None => match sum::<OP>(x, y) {
                            Some(r) => r,
                            None => next!(),
                        },
                    };
                    put(regs, v.a, r);
                    next!(2)
                }
            }
        }
        find_elem::<false, false>(m, regs, t)
    }
}
// `x ^ y >>> n` and its like.
step! {
    fn shift_bits<const SHIFT: u8, const OP: u8>(m, regs, w, t, $) {
        let v = t[1].get();
        let Some(i) = bits_of(get(regs, w.b)) else { rest!() };
        put(regs, w.a, bitwise::<SHIFT>(i, w.small()));
        let (Some(i), Some(j)) = (bits_of(get(regs, v.b)), bits_of(get(regs, v.c))) else { next!() };
        put(regs, v.a, bitwise::<OP>(i, j));
        next!(2)
    }
}
// `x++` where its value is wanted.
step! {
    fn step_after(m, regs, w, t, $) {
        let v = t[1].get();
        let x = get(regs, w.b);
        let Some(i) = x.as_int() else { return numeric::<false>(m, regs, t) };
        put(regs, w.a, x);
        let Some(i) = i.checked_add(v.small()) else { next!() };
        put(regs, w.b, Value::int(i));
        next!(2)
    }
}
// The end of most loops: `i++`, a comparison, and back.
step! {
    fn step_test<const OP: u8>(m, regs, w, t, $) {
        let (v, second) = (t[1].get(), &t[1..]);
        let Some(i) = get(regs, w.a).as_int().and_then(|i| i.checked_add(w.small())) else {
            return arith_small::<ADD, false>(m, regs, t);
        };
        put(regs, w.a, Value::int(i));
        let Some(j) = get(regs, v.b).as_int() else { next!() };
        if relation::<OP>(i, j) {
            turn!(m, second);
            jump!(v.n)
        }
        next!(3)
    }
}
step! {
    fn step_test_small<const OP: u8>(m, regs, w, t, $) {
        let (v, second) = (t[1].get(), &t[1..]);
        let Some(i) = get(regs, w.a).as_int().and_then(|i| i.checked_add(w.small())) else {
            return arith_small::<ADD, false>(m, regs, t);
        };
        put(regs, w.a, Value::int(i));
        if relation::<OP>(i, v.small()) {
            turn!(m, second);
            jump!(v.n)
        }
        next!(3)
    }
}
#[inline(always)]
fn relation<const OP: u8>(i: i32, j: i32) -> bool {
    match OP {
        LT => i < j,
        LE => i <= j,
        GT => i > j,
        _ => i >= j,
    }
}
// `i < list.length` at the end of a loop.
step! {
    fn length_test(m, regs, w, t, $) {
        let (v, second) = (t[1].get(), &t[1..]);
        let Some(n) = length(m, get(regs, w.b)) else { rest!() };
        put(regs, w.a, n);
        let (Some(i), Some(n)) = (get(regs, v.a).as_int(), n.as_int()) else { next!() };
        if i < n {
            turn!(m, second);
            jump!(v.n)
        }
        next!(3)
    }
}

/// An element of a plain list.
#[inline(always)]
fn element(m: &Run, o: Value, k: Value) -> Option<Value> {
    let (ob, i) = (m.vm.heap.at(o.object_place())?, k.as_int()?);
    if ob.flags & flag::EXOTIC != 0 {
        return None;
    }
    ob.elem(i as usize)
}
/// Writes to a place of a plain list. One without anything in it yet, as in a
/// list made with its length, asks more of the list and what is above it.
#[inline(always)]
fn put_element(m: &mut Run, o: Value, k: Value, v: Value) -> Option<()> {
    let heap = &mut m.vm.heap;
    let (ob, i) = (heap.at(o.object_place())?, k.as_int()?);
    let (flags, shape) = (ob.flags, ob.shape);
    if flags & (flag::EXOTIC | flag::FROZEN_ELEMS) != 0 {
        return None;
    }
    let o = Obj(o.object_place() as u32);
    let Some(place) = heap.elem_mut(o, i as usize) else {
        // Lists are filled in loops, so one more is as usual as another value.
        let bars = flag::EXOTIC | flag::FROZEN_ELEMS | NO_NEW;
        return heap
            .add_behind(o.0 as usize, i as usize, v, bars)
            .then_some(());
    };
    if !place.is_empty() {
        *place = v;
        return Some(());
    }
    if flags & NO_NEW != 0 || heap.known_bare() != Some(shape) {
        return None;
    }
    *heap.elem_mut(o, i as usize)? = v;
    Some(())
}
/// What keeps an element from simply being added.
const NO_NEW: u16 = crate::builtins::array::BARS | flag::PROTOTYPE;
// `list[x][y]`
step! {
    fn elem_elem(m, regs, w, t, $) {
        let v = t[1].get();
        let Some(x) = element(m, get(regs, w.b), get(regs, w.c)) else {
            return find_elem::<false, false>(m, regs, t);
        };
        put(regs, w.a, x);
        let Some(x) = element(m, x, get(regs, v.c)) else { next!() };
        put(regs, v.a, x);
        next!(2)
    }
}
// `list[x] = other[y]`
step! {
    fn elem_put(m, regs, w, t, $) {
        let v = t[1].get();
        let Some(x) = element(m, get(regs, w.b), get(regs, w.c)) else {
            return find_elem::<false, false>(m, regs, t);
        };
        put(regs, w.a, x);
        let (o, k) = (get(regs, v.a), get(regs, v.b));
        if put_element(m, o, k, x).is_none() {
            next!()
        }
        next!(2)
    }
}
// `list[2]`
step! {
    fn int_elem(m, regs, w, t, $) {
        let v = t[1].get();
        let k = Value::int(w.n as i32);
        put(regs, w.a, k);
        let Some(x) = element(m, get(regs, v.b), k) else { next!() };
        put(regs, v.a, x);
        next!(2)
    }
}
// `list[x] = true`
step! {
    fn fixed_put<const INT: bool>(m, regs, w, t, $) {
        let v = t[1].get();
        let x = if INT { Value::int(w.n as i32) } else { Value::special(w.n) };
        put(regs, w.a, x);
        let (o, k) = (get(regs, v.a), get(regs, v.b));
        if put_element(m, o, k, x).is_none() {
            next!()
        }
        next!(2)
    }
}
// `i += step` at the end of a loop, and `i < 100000`.
step! {
    fn add_test<const OP: u8>(m, regs, w, t, $) {
        let (v, second) = (t[1].get(), &t[1..]);
        let (Some(i), Some(j)) = (get(regs, w.b).as_int(), get(regs, w.c).as_int()) else {
            return arith::<ADD, false>(m, regs, t);
        };
        let Some(i) = i.checked_add(j) else {
            return arith::<ADD, false>(m, regs, t);
        };
        put(regs, w.a, Value::int(i));
        let Some(j) = get(regs, v.b).as_int() else { next!() };
        if relation::<OP>(i, j) {
            turn!(m, second);
            jump!(v.n)
        }
        next!(3)
    }
}
step! {
    fn int_test<const OP: u8>(m, regs, w, t, $) {
        let (v, second) = (t[1].get(), &t[1..]);
        put(regs, w.a, Value::int(w.n as i32));
        let Some(i) = get(regs, v.a).as_int() else { next!() };
        if relation::<OP>(i, w.n as i32) {
            turn!(m, second);
            jump!(v.n)
        }
        next!(3)
    }
}

/// The step for two instructions that one after the other can be done in one.
fn pair(ops: &[Op], at: usize) -> Option<Step> {
    use Op::*;
    let (one, two) = (*ops.get(at)?, *ops.get(at + 1)?);
    let looped = matches!(ops.get(at + 2), Some(Loop { .. }));
    macro_rules! by_second {
        ($step:ident, $two:expr, $t:expr $(, $one:ident)?) => {
            match $two {
                Add { a, b, .. } if a == $t || b == $t => Some($step::<$($one,)? ADD>),
                Sub { a, b, .. } if a == $t || b == $t => Some($step::<$($one,)? SUB>),
                Mul { a, b, .. } if a == $t || b == $t => Some($step::<$($one,)? MUL>),
                _ => None,
            }
        };
    }
    macro_rules! shifted {
        ($two:expr, $t:expr, $one:ident) => {
            match $two {
                BitXor { a, b, .. } if a == $t || b == $t => Some(shift_bits::<$one, XOR>),
                BitOr { a, b, .. } if a == $t || b == $t => Some(shift_bits::<$one, OR>),
                BitAnd { a, b, .. } if a == $t || b == $t => Some(shift_bits::<$one, AND>),
                _ => None,
            }
        };
    }
    match (one, two) {
        (Add { dst, .. }, TestLt { want: true, a, b }) if looped && a == dst && b != dst => {
            Some(add_test::<LT>)
        }
        (Add { dst, .. }, TestLe { want: true, a, b }) if looped && a == dst && b != dst => {
            Some(add_test::<LE>)
        }
        (Int { dst, .. }, TestLt { want: true, a, b }) if looped && b == dst && a != dst => {
            Some(int_test::<LT>)
        }
        (Int { dst, .. }, TestLe { want: true, a, b }) if looped && b == dst && a != dst => {
            Some(int_test::<LE>)
        }
        (Int { dst, .. }, GetElem { obj, key, .. }) if key == dst && obj != dst => Some(int_elem),
        (Int { dst, .. }, PutElem { obj, key, src }) if src == dst && obj != dst && key != dst => {
            Some(fixed_put::<true>)
        }
        (Bool { dst, .. } | Null { dst } | Undef { dst }, PutElem { obj, key, src })
            if src == dst && obj != dst && key != dst =>
        {
            Some(fixed_put::<false>)
        }
        (GetElem { dst, .. }, GetElem { obj, key, .. }) if obj == dst && key != dst => {
            Some(elem_elem)
        }
        (GetElem { dst, .. }, PutElem { obj, key, src })
            if src == dst && obj != dst && key != dst =>
        {
            Some(elem_put)
        }
        (Add { dst, .. }, _) => by_second!(arith2, two, dst, ADD),
        (Sub { dst, .. }, _) => by_second!(arith2, two, dst, SUB),
        (Mul { dst, .. }, _) => by_second!(arith2, two, dst, MUL),
        (GetElem { dst, .. }, _) => by_second!(elem_arith, two, dst),
        (ShlI { dst, .. }, _) => shifted!(two, dst, SHL),
        (ShrI { dst, .. }, _) => shifted!(two, dst, SHR),
        (UShrI { dst, .. }, _) => shifted!(two, dst, USHR),
        (ToNumeric { dst, a }, Inc { dst: c, a: b, .. }) if a == c && b == dst && a != dst => {
            Some(step_after)
        }
        (
            Inc { dst, a, .. },
            TestLt {
                want: true,
                a: x,
                b,
            },
        ) if looped && dst == a && x == a && b != a => Some(step_test::<LT>),
        (
            Inc { dst, a, .. },
            TestLe {
                want: true,
                a: x,
                b,
            },
        ) if looped && dst == a && x == a && b != a => Some(step_test::<LE>),
        (
            Inc { dst, a, .. },
            TestGt {
                want: true,
                a: x,
                b,
            },
        ) if looped && dst == a && x == a && b != a => Some(step_test::<GT>),
        (
            Inc { dst, a, .. },
            TestGe {
                want: true,
                a: x,
                b,
            },
        ) if looped && dst == a && x == a && b != a => Some(step_test::<GE>),
        (
            Inc { dst, a, .. },
            TestLtI {
                want: true, a: x, ..
            },
        ) if looped && dst == a && x == a => Some(step_test_small::<LT>),
        (
            Inc { dst, a, .. },
            TestLeI {
                want: true, a: x, ..
            },
        ) if looped && dst == a && x == a => Some(step_test_small::<LE>),
        (
            Inc { dst, a, .. },
            TestGtI {
                want: true, a: x, ..
            },
        ) if looped && dst == a && x == a => Some(step_test_small::<GT>),
        (
            Inc { dst, a, .. },
            TestGeI {
                want: true, a: x, ..
            },
        ) if looped && dst == a && x == a => Some(step_test_small::<GE>),
        (
            GetVar { depth: a, .. } | GetVarCheck { depth: a, .. },
            GetVar { depth: b, .. } | GetVarCheck { depth: b, .. },
        ) if a == b => {
            let check = matches!(one, GetVarCheck { .. }) || matches!(two, GetVarCheck { .. });
            match (a, check) {
                (0, false) => Some(get_vars::<0, false>),
                (0, true) => Some(get_vars::<0, true>),
                (1, false) => Some(get_vars::<1, false>),
                (1, true) => Some(get_vars::<1, true>),
                (2, false) => Some(get_vars::<2, false>),
                (2, true) => Some(get_vars::<2, true>),
                _ => None,
            }
        }
        (GetLength { dst, .. }, TestLt { want: true, a, b }) if looped && b == dst && a != dst => {
            Some(length_test)
        }
        _ => None,
    }
}

// ---- Variables in scopes ----

step! {
    fn get_var<const DEPTH: u32, const CHECK: bool, const WIDE: bool>(m, regs, w, t, $) {
        let mut e = m.vm.env;
        for _ in 0..DEPTH {
            e = m.vm.heap.env(e).parent;
        }
        let v = m.vm.heap.env(e).get(w.n);
        if CHECK && v.is_empty() {
            rest!()
        }
        put(regs, w.one::<WIDE>(), v);
        next!()
    }
}
// Two reads from the same scope can share the walk to it. If either needs
// a check, leave an empty slot to its own instruction. The first value must
// already be in its register when the second instruction gets its turn.
step! {
    fn get_vars<const DEPTH: u32, const CHECK: bool>(m, regs, w, t, $) {
        let mut e = m.vm.env;
        for _ in 0..DEPTH {
            e = m.vm.heap.env(e).parent;
        }
        let scope = m.vm.heap.env(e);
        let first = scope.get(w.n);
        if CHECK && first.is_empty() {
            rest!()
        }
        put(regs, w.a, first);
        let other = t[1].get();
        let second = scope.get(other.n);
        if CHECK && second.is_empty() {
            next!()
        }
        put(regs, other.a, second);
        next!(2)
    }
}
// The same from any distance.
step! {
    fn get_far<const CHECK: bool>(m, regs, w, t, $) {
        let mut e = m.vm.env;
        for _ in 0..w.cd() {
            e = m.vm.heap.env(e).parent;
        }
        let v = m.vm.heap.env(e).get(w.n);
        if CHECK && v.is_empty() {
            rest!()
        }
        put(regs, w.a, v);
        next!()
    }
}
step! {
    fn put_far<const CHECK: bool>(m, regs, w, t, $) {
        let v = get(regs, w.a);
        let mut e = m.vm.env;
        for _ in 0..w.cd() {
            e = m.vm.heap.env(e).parent;
        }
        let scope = m.vm.heap.env_mut(e);
        if CHECK && scope.get(w.n).is_empty() {
            rest!()
        }
        scope.set(w.n, v);
        next!()
    }
}

// ---- Globals ----

// Finds out where a global is, and from then on goes there at once.
step! {
    #[inline(never)]
    fn find_global(m, regs, w, t, $) {
        if m.inner.is_some() {
            return bail(m, regs, t);
        }
        let done = m.step(t).split();
        t[0].set(Word { run: find_global, ..w });
        let Op::GetGlobal { site, .. } = m.code.ops[m.pc(t) as usize] else { rest!() };
        let c = m.code.sites[site as usize].cache.get();
        if c.holder == LEXICAL {
            t[0].set(Word { run: get_lexical, n: c.slot, ..w });
        } else if c.holder == OWN && c.shape != ShapeId::NONE {
            if let Ok(slot) = u16::try_from(c.slot) {
                let [c_, d] = slot.to_le_bytes();
                t[0].set(Word { run: get_global, c: c_, d, n: c.shape.0, ..w });
            }
        }
        match done {
            Ok(to) => jump!(to),
            Err(exit) => exit,
        }
    }
}
step! {
    fn get_lexical(m, regs, w, t, $) {
        let v = m.vm.heap.env(m.vm.lexical_env).get(w.n);
        if v.is_empty() {
            rest!()
        }
        put(regs, w.a, v);
        next!()
    }
}
step! {
    fn get_global(m, regs, w, t, $) {
        let g = m.vm.heap.obj(m.vm.global);
        if g.shape.0 != w.n {
            return find_global(m, regs, t);
        }
        put(regs, w.a, g.slot(w.cd().into()));
        next!()
    }
}
step! {
    #[inline(never)]
    fn find_put_global(m, regs, w, t, $) {
        if m.inner.is_some() {
            return bail(m, regs, t);
        }
        let done = m.step(t).split();
        let c = m.code.sites[w.cd() as usize].cache.get();
        t[0].set(Word { run: find_put_global, ..w });
        if c.holder == LEXICAL {
            t[0].set(Word { run: put_lexical, n: c.slot, ..w });
        } else if c.holder == OWN && c.shape != ShapeId::NONE {
            t[0].set(Word { run: put_global, n: c.shape.0, ..w });
        }
        match done {
            Ok(to) => jump!(to),
            Err(exit) => exit,
        }
    }
}
step! {
    fn put_lexical(m, regs, w, t, $) {
        let v = get(regs, w.a);
        let e = m.vm.lexical_env;
        m.vm.heap.env_mut(e).set(w.n, v);
        next!()
    }
}
step! {
    fn put_global(m, regs, w, t, $) {
        let v = get(regs, w.a);
        let g = m.vm.global;
        if m.vm.heap.obj(g).shape.0 != w.n {
            return find_put_global(m, regs, t);
        }
        let Some(s) = m.code.sites.get(w.cd() as usize) else { rest!() };
        m.vm.heap.set_slot(g, s.cache.get().slot, v);
        next!()
    }
}

// ---- Properties ----

/// Keeps one more thing a place has found, and tells which word finds it
/// again: where in the list of targets, and how much of a shape's number says
/// which of them. The first gets a place to itself. What is `known` already
/// and of another shape moves to where there is room for several.
fn keep(vm: &mut Vm, place: &Site, known: Option<Target>, new: Target) -> (u32, u8) {
    let all = &mut vm.targets;
    let old = place.targets.get();
    let several = old != NO_TARGETS && old & MANY != 0;
    let known = known.or_else(|| all.get(old as usize).copied());
    let other = known.filter(|k| k.shape != new.shape && k.epoch == new.epoch || k.is_own());
    if !several && other.is_none() {
        let at = if old == NO_TARGETS || old & SEEN_OWN != 0 {
            all.push(NOTHING);
            all.len() - 1
        } else {
            old as usize
        };
        all[at] = new;
        place.targets.set(at as u32);
        return (at as u32, 0);
    }
    // Two shapes that want the same place get a list of twice the length.
    let live = |t: &Target| t.is_own() || t.epoch == vm.heap.shapes.epoch;
    let at = (old & BASE) as usize;
    let mut size = if several { old >> SIZE & 7 } else { 0 };
    // A larger table uses more low bits of the shape number. Only the
    // occupant of the new shape's current slot can ever collide with it.
    let index = |shape: ShapeId, size: u32| shape.0 as usize % (SHAPES << size);
    let old_size = size;
    let collision = if several {
        Some(all[at + index(new.shape, size)]).filter(live)
    } else {
        other
    };
    if let Some(t) = collision.filter(|t| t.shape != new.shape) {
        while size < MOST && index(t.shape, size) == index(new.shape, size) {
            size += 1;
        }
    }
    let len = SHAPES << size;
    let at = if several && old_size == size {
        at
    } else {
        let to = all.len();
        all.resize(to + len, NOTHING);
        if several {
            // The original range remains in place for already compiled words.
            for i in at..at + (SHAPES << old_size) {
                let t = all[i];
                if live(&t) {
                    all[to + index(t.shape, size)] = t;
                }
            }
        } else if let Some(t) = other {
            all[to + index(t.shape, size)] = t;
        }
        to
    };
    all[at + index(new.shape, size)] = new;
    let mixed = several && old & MIXED != 0 || new.is_own() || other.is_some_and(|k| k.is_own());
    let flags = MANY | if mixed { MIXED } else { 0 };
    place.targets.set(at as u32 | size << SIZE | flags);
    (at as u32, (len - 1) as u8)
}
/// What a place knows that has met objects of one shape only, whose own
/// property it is: the word itself says that.
fn known_own(place: &Site, old: Word, kind: u32) -> Option<Target> {
    let seen = place.targets.get();
    if seen == NO_TARGETS || seen & (MANY | SEEN_OWN) != SEEN_OWN {
        return None;
    }
    Some(Target {
        shape: ShapeId(old.n),
        epoch: kind,
        func: seen & !SEEN_OWN,
        ..NOTHING
    })
    .filter(|t| t.shape != ShapeId::NONE)
}

/// Whether the word should go by one shape only, and how often it has been
/// wrong about that. An object that is still being built may pass by with
/// another shape than all those after it.
fn one_shape(seen: u32, known: Option<Target>, old: Word, shape: ShapeId) -> (bool, u8) {
    match known {
        _ if seen == NO_TARGETS => (true, 0),
        Some(k) if k.shape == shape => (true, old.d),
        Some(_) => (old.d < 2, old.d + 1),
        None => (false, 0),
    }
}

/// What the object of a property access was found to be like: writes down in
/// the word how to do it the next time.
fn remember<const METHOD: bool>(m: &mut Run, t: &[Cell<Word>]) {
    let cell = &t[0];
    let old = cell.get();
    // What was known before does not hold for the place any more.
    let w = Word {
        run: find_field::<METHOD>,
        n: ShapeId::NONE.0,
        ..old
    };
    cell.set(w);
    let pc = m.pc(t) as usize;
    let (Op::GetField { site, .. } | Op::GetMethod { site, .. }) = m.code.ops[pc] else {
        return;
    };
    let place = &m.code.sites[site as usize];
    let cache = place.cache.get();
    if cache.shape == ShapeId::NONE || cache.slot > MISSING {
        return;
    }
    let known = known_own(place, old, OWN_READ);
    if cache.holder == OWN {
        let n = cache.shape.0;
        let seen = place.targets.get();
        let (first, tries) = one_shape(seen, known, old, cache.shape);
        if let (Ok(c), true) = (u8::try_from(cache.slot), first) {
            place.targets.set(SEEN_OWN | cache.slot);
            cell.set(Word {
                run: get_own::<METHOD>,
                c,
                d: tries,
                n,
                ..w
            });
            return;
        }
        let new = Target {
            shape: cache.shape,
            epoch: OWN_READ,
            func: cache.slot,
            ..NOTHING
        };
        let (n, c) = keep(m.vm, place, known, new);
        let run = get_many::<METHOD>;
        cell.set(Word { run, c, n, ..w });
        return;
    }
    // What was read just now may be of a kind that the place notes nothing of.
    // Then this is an older note, and the prototype in it may be gone.
    if cache.holder >= SELF || cache.epoch != m.vm.heap.shapes.epoch {
        return;
    }
    // Optional fields can be present on one shape and absent on another.
    // Keep the misses alongside the hits so neither displaces the other.
    // As for a method, changing the prototype chain invalidates the result.
    if cache.slot == MISSING && cache.epoch < OWN_WRITE {
        let missing = Target {
            shape: cache.shape,
            epoch: cache.epoch,
            ..NOTHING
        };
        let (n, c) = keep(m.vm, place, known, missing);
        let run: Step = if place.targets.get() & MIXED != 0 {
            get_many::<METHOD>
        } else {
            get_target::<METHOD>
        };
        cell.set(Word { run, c, n, ..w });
        return;
    }
    let value = if cache.slot == MISSING {
        Value::UNDEFINED
    } else {
        m.vm.heap.obj(Obj(cache.holder)).slot(cache.slot)
    };
    let Some(o) = value.as_object() else {
        let [c, d] = site.to_le_bytes();
        cell.set(Word {
            run: get_proto::<METHOD>,
            c,
            d,
            ..w
        });
        return;
    };
    let mut target = Target {
        shape: cache.shape,
        epoch: cache.epoch,
        value,
        ..NOTHING
    };
    let ob = m.vm.heap.obj(o);
    if let (Kind::Closure { func, env, .. }, true) = (&ob.kind, ob.realm == m.vm.heap.realm) {
        if let Some(code) = code_of(m.codes, *func).filter(|code| code.head.able) {
            // It will be quick when it has run once more. Until then the
            // place is looked at again each time.
            if !code.head.quick.get() {
                return;
            }
            (target.func, target.env) = (*func, *env);
            if let (true, Some(&Op::Call { dst, at, argc: 0 })) = (METHOD, m.code.ops.get(pc + 1)) {
                if let (Some(at), Some(dst)) = (self::place(at), self::place(dst)) {
                    if at == w.a {
                        if let Some(n) = block_for(m, *func, at, 0, dst, 2, false) {
                            (target.func, target.block) = (NOT_QUICK, n);
                        }
                    }
                }
            }
        }
    }
    let (n, c) = keep(m.vm, place, known, target);
    let mut run: Step = get_target::<METHOD>;
    let mut d = 0;
    if place.targets.get() & (MANY | MIXED) == MANY | MIXED {
        run = get_many::<METHOD>;
    } else if let (true, Some(&Op::Call { dst, at, argc: 0 })) = (METHOD, m.code.ops.get(pc + 1)) {
        if let (Some(at), Some(dst)) = (self::place(at), self::place(dst)) {
            if at == w.a {
                (run, d) = (call_target, dst);
            }
        }
    }
    cell.set(Word { run, c, d, n, ..w });
}
step! {
    #[inline(never)]
    fn find_field<const METHOD: bool>(m, regs, w, t, $) {
        if m.inner.is_some() {
            return bail(m, regs, t);
        }
        let text = METHOD && get(regs, w.b).is_string();
        let done = m.step(t).split();
        if !(text && remember_text(m, t)) {
            remember::<METHOD>(m, t);
        }
        match done {
            Ok(to) => jump!(to),
            Err(exit) => exit,
        }
    }
}
/// Notes where a string's method was found, if that was on the object that all
/// strings have for a prototype.
fn remember_text(m: &mut Run, t: &[Cell<Word>]) -> bool {
    let Op::GetMethod { site, .. } = m.code.ops[m.pc(t) as usize] else {
        return false;
    };
    let cache = m.code.sites[site as usize].cache.get();
    let shape = m.vm.heap.obj(m.vm.intr.string_proto).shape;
    match u8::try_from(cache.slot) {
        Ok(c) if cache.holder == OWN && cache.shape == shape => {
            t[0].set(Word {
                run: get_text_method,
                c,
                d: 0,
                n: shape.0,
                ..t[0].get()
            });
            true
        }
        _ => false,
    }
}
step! {
    fn get_text_method(m, regs, w, t, $) {
        let v = get(regs, w.b);
        if v.is_string() {
            if let Some(ob) = m.vm.heap.at(m.vm.intr.string_proto.0 as usize) {
                if ob.shape.0 == w.n {
                    put(regs, w.a + 1, v);
                    put(regs, w.a, ob.slot(w.c.into()));
                    next!()
                }
            }
        }
        find_field::<true>(m, regs, t)
    }
}
// A property of the object itself.
step! {
    fn get_own<const METHOD: bool>(m, regs, w, t, $) {
        let v = get(regs, w.b);
        if let Some(ob) = m.vm.heap.at(v.object_place()) {
            if ob.shape.0 == w.n {
                if ob.is_thin() {
                    return get_thin::<METHOD>(m, regs, t);
                }
                let x = ob.wide_slot(w.c.into());
                if METHOD {
                    put(regs, w.a + 1, v);
                }
                put(regs, w.a, x);
                next!()
            }
        }
        find_field::<METHOD>(m, regs, t)
    }
}
// The same for an object that has its values two to a place.
step! {
    #[inline(never)]
    fn get_thin<const METHOD: bool>(m, regs, w, t, $) {
        let v = get(regs, w.b);
        let Some(ob) = m.vm.heap.at(v.object_place()) else { rest!() };
        let x = ob.thin_slot(w.c.into());
        if METHOD {
            put(regs, w.a + 1, v);
        }
        put(regs, w.a, x);
        next!()
    }
}
// A place that meets objects of several shapes, some with the property as
// their own.
step! {
    fn get_many<const METHOD: bool>(m, regs, w, t, $) {
        let vm = &*m.vm;
        let v = get(regs, w.b);
        if let Some(ob) = vm.heap.at(v.object_place()) {
            if let Some(x) = vm.targets.get((w.n + (ob.shape.0 & u32::from(w.c))) as usize) {
                if ob.shape == x.shape {
                    let own = x.epoch == OWN_READ;
                    if own || x.epoch == vm.heap.shapes.epoch {
                        let value = if own { ob.slot(x.func) } else { x.value };
                        if METHOD {
                            put(regs, w.a + 1, v);
                        }
                        put(regs, w.a, value);
                        next!()
                    }
                }
            }
        }
        find_field::<METHOD>(m, regs, t)
    }
}
// An object found on a prototype, mostly a method.
step! {
    fn get_target<const METHOD: bool>(m, regs, w, t, $) {
        let vm = &*m.vm;
        let v = get(regs, w.b);
        if let Some(ob) = vm.heap.at(v.object_place()) {
            if let Some(x) = vm.targets.get((w.n + (ob.shape.0 & u32::from(w.c))) as usize) {
                if ob.shape == x.shape && x.epoch == vm.heap.shapes.epoch {
                    if METHOD {
                        put(regs, w.a + 1, v);
                    }
                    put(regs, w.a, x.value);
                    next!()
                }
            }
        }
        find_field::<METHOD>(m, regs, t)
    }
}
// The same with the call after it, when that has no arguments.
step! {
    fn call_target(m, regs, w, t, $) {
        turn!(m, t);
        let vm = &*m.vm;
        let v = get(regs, w.b);
        if let Some(ob) = vm.heap.at(v.object_place()) {
            if let Some(&x) = vm.targets.get((w.n + (ob.shape.0 & u32::from(w.c))) as usize) {
                if ob.shape == x.shape && x.epoch == vm.heap.shapes.epoch {
                    put(regs, w.a + 1, v);
                    put(regs, w.a, x.value);
                    if let Some(callee) = code_of(m.codes, x.func) {
                        begin!(m, t, callee, x.func, x.env, w.a, 0, w.d, 2)
                    } else if let Some(block) = m.code.head.block(x.block) {
                        enter_block!(m, regs, t, block)
                    }
                    next!()
                }
            }
        }
        find_field::<true>(m, regs, t)
    }
}
// Any other value on a prototype.
step! {
    fn get_proto<const METHOD: bool>(m, regs, w, t, $) {
        let v = get(regs, w.b);
        if let (Some(ob), Some(s)) =
            (m.vm.heap.at(v.object_place()), m.code.sites.get(w.cd() as usize))
        {
            let c = s.cache.get();
            if ob.shape == c.shape
                && c.epoch == m.vm.heap.shapes.epoch
                && c.holder < SELF
                && c.slot <= MISSING
            {
                let x = if c.slot == MISSING {
                    Value::UNDEFINED
                } else {
                    m.vm.heap.obj(Obj(c.holder)).slot(c.slot)
                };
                if METHOD {
                    put(regs, w.a + 1, v);
                }
                put(regs, w.a, x);
                next!()
            }
        }
        find_field::<METHOD>(m, regs, t)
    }
}
#[inline(always)]
fn length(m: &mut Run, value: Value) -> Option<Value> {
    if let Some(ob) = m.vm.heap.at(value.object_place()) {
        if let Kind::Array(n) = ob.kind {
            return Some(Value::from_u32(n));
        }
        return property_length(m, value.as_object()?);
    }
    Some(Value::from_usize(m.vm.heap.str_len(value.as_string()?)))
}

/// Array-like objects often have an ordinary length or a native getter on
/// their immediate prototype. Look up both shapes and read the current slot
/// each time, since replacing a getter need not change the shape.
fn property_length(m: &mut Run, start: Obj) -> Option<Value> {
    let vm = &mut *m.vm;
    let ob = vm.heap.obj(start);
    let list = match ob.kind {
        Kind::Typed(ref view) if ob.realm == vm.heap.realm => {
            // Only skip the getter on the unshadowed, standard prototype chain.
            // Even a fixed view may go out of bounds between two loop tests.
            let shape = ob.shape;
            let proto = vm.typed_protos[view.kind as usize];
            let middle = vm.heap.obj(proto).shape;
            let base = vm.intr.typed_array_proto;
            let root = vm.heap.obj(base).shape;
            let shapes = &mut vm.heap.shapes;
            if shapes.proto(shape) != proto
                || shapes.proto(middle) != base
                || shapes.find_quick(shape, Atom::LENGTH).is_some()
                || shapes.find_quick(middle, Atom::LENGTH).is_some()
            {
                return None;
            }
            let (slot, attrs) = shapes.find_quick(root, Atom::LENGTH)?;
            if attrs & attr::ACCESSOR == 0
                || vm.pair_of(vm.heap.obj(base).slot(slot)).0.as_object()?
                    != vm.intr.typed_array_length
            {
                return None;
            }
            return Some(Value::from_usize(vm.typed_len(start).unwrap_or(0)));
        }
        Kind::Page { class, id } if ob.realm == vm.heap.realm && vm.host_class(class)?.behind => {
            Some((class, id))
        }
        Kind::Plain if ob.flags & (flag::EXOTIC | flag::LAZY) == 0 => None,
        _ => return None,
    };
    let shape = ob.shape;
    let (holder, (slot, attrs)) = match vm.heap.shapes.find_quick(shape, Atom::LENGTH) {
        Some(prop) => (start, prop),
        None => {
            let proto = vm.heap.shapes.proto(shape);
            if proto.is_none() {
                return None;
            }
            let parent = vm.heap.obj(proto);
            if parent.flags & (flag::EXOTIC | flag::LAZY) != 0
                || !matches!(parent.kind, Kind::Plain)
            {
                return None;
            }
            let shape = parent.shape;
            (proto, vm.heap.shapes.find_quick(shape, Atom::LENGTH)?)
        }
    };
    let x = vm.heap.obj(holder).slot(slot);
    if attrs & attr::ACCESSOR == 0 {
        return Some(x);
    }
    let getter = vm.heap.obj(vm.pair_of(x).0.as_object()?);
    if getter.realm != vm.heap.realm {
        return None;
    }
    match getter.kind {
        Kind::Native { id: run, .. } => {
            let (class, id) = list?;
            let f = vm.natives.get(run as usize)?.run;
            Some(Value::from_usize(
                vm.host.as_ref()?.cached_length(class, id, f)?,
            ))
        }
        Kind::Closure { func, .. } => {
            let code = code_of(m.codes, func)?;
            if !code.head.quick.get() {
                return None;
            }
            match &*code.ops {
                [Op::Int { dst, n }, Op::Return { src }, Op::ReturnUndef] if dst == src => {
                    Some(Value::int(*n))
                }
                _ => None,
            }
        }
        _ => None,
    }
}

step! {
    fn get_length(m, regs, w, t, $) {
        let Some(n) = length(m, get(regs, w.b)) else { rest!() };
        put(regs, w.a, n);
        next!()
    }
}
/// The same for assignments.
fn remember_put(m: &mut Run, t: &[Cell<Word>]) {
    let old = t[0].get();
    let w = Word {
        run: find_put,
        n: ShapeId::NONE.0,
        ..old
    };
    t[0].set(w);
    let Op::PutField { site, .. } = m.code.ops[m.pc(t) as usize] else {
        return;
    };
    let place = &m.code.sites[site as usize];
    let c = place.cache.get();
    if c.shape == ShapeId::NONE || c.slot & GETTER != 0 {
        return;
    }
    let adds = c.slot & ADDS != 0;
    // In a very large function uses of a name share what they remember, and
    // the last of them may only have read it.
    let writes = |a: (u32, u8)| a.1 & (attr::ACCESSOR | attr::W) == attr::W;
    let mut own = || m.vm.heap.shapes.find_quick(c.shape, place.key);
    let may_write = adds || (c.holder == OWN && own().is_some_and(writes));
    if !may_write {
        return;
    }
    let known = known_own(place, old, OWN_WRITE);
    let (first, tries) = one_shape(place.targets.get(), known, old, c.shape);
    if let (Ok(slot), true, false) = (u8::try_from(c.slot), first, adds) {
        place.targets.set(SEEN_OWN | c.slot);
        t[0].set(Word {
            run: put_own,
            c: slot,
            d: tries,
            n: c.shape.0,
            ..w
        });
        return;
    }
    let new = if adds {
        Target {
            shape: c.shape,
            epoch: c.epoch,
            value: Value::TRUE,
            func: c.slot & !ADDS,
            env: Env(c.holder),
            ..NOTHING
        }
    } else {
        Target {
            shape: c.shape,
            epoch: OWN_WRITE,
            func: c.slot,
            ..NOTHING
        }
    };
    let (n, mask) = keep(m.vm, place, known, new);
    let run: Step = if adds && mask == 0 { put_new } else { put_many };
    t[0].set(Word {
        run,
        c: mask,
        n,
        ..w
    });
}
step! {
    #[inline(never)]
    fn find_put(m, regs, w, t, $) {
        if m.inner.is_some() {
            return bail(m, regs, t);
        }
        let done = m.step(t).split();
        remember_put(m, t);
        match done {
            Ok(to) => jump!(to),
            Err(exit) => exit,
        }
    }
}
// ---- Going through a list ----

// A turn of `for (x of list)`, for arrays and strings with nothing special
// about them: the word after this one is the way out.
step! {
    fn iter_next(m, regs, w, t, $) {
        let (it, next) = (get(regs, w.b), get(regs, w.b + 1));
        if let Some(i) = next.as_int() {
            if let Some(ob) = m.vm.heap.at(it.object_place()) {
                if let (Some(&v), Kind::Array(n)) = (ob.elems().get(i as usize), &ob.kind) {
                    if !v.is_empty() && (i as u32) < *n {
                        put(regs, w.a, v);
                        put(regs, w.b + 1, Value::int(i + 1));
                        next!(2)
                    }
                }
            }
            return next_letter(m, regs, t);
        }
        rest!()
    }
}
// A turn of a native loop, for a list that has its elements where they belong.
// The function is called next, or the loop is over.
step! {
    fn round(m, regs, w, t, $) {
        let last = get(regs, AHEAD + round::RESULT);
        let (kind, at) = (get(regs, AHEAD), get(regs, AHEAD + round::AT));
        let Some(mut k) = at.as_int() else {
            rest!()
        };
        let kind = kind.as_int().unwrap_or(0) & round::QUICK;
        if kind == round::WALK {
            if round::walk(m.vm, m.vm.base as usize) {
                jump!(1)
            }
            jump!(3)
        }
        if !last.is_empty() {
            // Results that end nothing and leave nothing behind.
            let passes = match kind {
                round::EACH => true,
                round::SOME | round::FILTER => truth(last) == Some(false),
                round::EVERY => truth(last) == Some(true),
                round::REDUCE => {
                    put(regs, AHEAD + round::OUT, last);
                    true
                }
                round::MAP => {
                    let out = get(regs, AHEAD + round::OUT);
                    round::add(m.vm, out, k, last)
                }
                _ => false,
            };
            if !passes {
                rest!();
            }
            k += 1;
            put(regs, AHEAD + round::AT, Value::int(k));
            put(regs, AHEAD + round::RESULT, Value::EMPTY);
        }
        let len = get(regs, AHEAD + round::LEN).as_int().unwrap_or(0);
        if k >= len && len > 0 && kind != 0 {
            let v = match kind {
                round::EACH => Value::UNDEFINED,
                round::SOME => Value::FALSE,
                round::EVERY => Value::TRUE,
                _ => get(regs, AHEAD + round::OUT),
            };
            put(regs, AHEAD + round::RESULT, v);
            jump!(3)
        }
        let over = get(regs, AHEAD + round::OVER);
        let Some(v) = element(m, over, Value::int(k)) else {
            rest!();
        };
        if kind == 0 || len == 0 {
            rest!();
        }
        put(regs, AHEAD + round::ITEM, v);
        let mut to = AHEAD + round::CALL;
        put(regs, to, get(regs, AHEAD + round::CALLED));
        put(regs, to + 1, get(regs, AHEAD + round::THIS));
        if kind == round::REDUCE {
            put(regs, to + 2, get(regs, AHEAD + round::OUT));
            to += 1;
        }
        put(regs, to + 2, v);
        put(regs, to + 3, Value::int(k));
        put(regs, to + 4, over);
        jump!(1)
    }
}
step! {
    #[inline(never)]
    fn next_letter(m, regs, w, t, $) {
        let (it, next) = (get(regs, w.b), get(regs, w.b + 1));
        if let (Some(s), Some(i)) = (it.as_string(), next.as_int()) {
            if let Some((v, size)) = m.vm.letter(s, i as usize) {
                put(regs, w.a, v);
                put(regs, w.b + 1, Value::int(i + size as i32));
                next!(2)
            }
        }
        rest!()
    }
}

// ---- Private names ----
//
// The name is a value of its own, made anew each time the class is, so a word
// goes by both the shape of the object and the name.

/// Where an object of this shape has the name, if it is a plain value there.
fn private_place(m: &mut Run, o: Value, name: Value) -> Option<Target> {
    let shape = m.vm.heap.at(o.object_place())?.shape;
    let (slot, attrs) = m.vm.heap.shapes.find_quick(shape, name.as_symbol()?)?;
    let plain = attrs & (attr::ACCESSOR | attr::E) == attr::E;
    plain.then_some(Target {
        shape,
        value: name,
        func: slot,
        ..NOTHING
    })
}
/// How often a word changes its mind about what it goes by.
const MINDS: u8 = 200;
fn note(m: &mut Run, t: &[Cell<Word>], run: Step, new: Target) {
    let w = t[0].get();
    if w.d >= MINDS {
        return;
    }
    let all = &mut m.vm.targets;
    let n = match all.get_mut(w.n as usize) {
        Some(old) => {
            *old = new;
            w.n
        }
        None => {
            all.push(new);
            all.len() as u32 - 1
        }
    };
    t[0].set(Word {
        run,
        d: w.d + 1,
        n,
        ..w
    });
}
step! {
    #[inline(never)]
    fn find_private(m, regs, w, t, $) {
        let Some(x) = private_place(m, get(regs, w.b), get(regs, w.c)) else { rest!() };
        if m.inner.is_none() {
            note(m, t, get_private, x);
        }
        let Some(ob) = m.vm.heap.at(get(regs, w.b).object_place()) else { rest!() };
        put(regs, w.a, ob.slot(x.func));
        next!()
    }
}
step! {
    fn get_private(m, regs, w, t, $) {
        let vm = &*m.vm;
        if let (Some(ob), Some(x)) =
            (vm.heap.at(get(regs, w.b).object_place()), vm.targets.get(w.n as usize))
        {
            if ob.shape == x.shape && x.value == get(regs, w.c) {
                put(regs, w.a, ob.slot(x.func));
                next!()
            }
        }
        find_private(m, regs, t)
    }
}
step! {
    #[inline(never)]
    fn find_put_private(m, regs, w, t, $) {
        let Some(x) = private_place(m, get(regs, w.b), get(regs, w.c)) else { rest!() };
        if m.inner.is_none() {
            note(m, t, put_private, x);
        }
        m.vm.heap.set_slot(Obj(get(regs, w.b).object_place() as u32), x.func, get(regs, w.a));
        next!()
    }
}
step! {
    fn put_private(m, regs, w, t, $) {
        let vm = &mut *m.vm;
        if let (Some(ob), Some(x)) =
            (vm.heap.at(get(regs, w.b).object_place()), vm.targets.get(w.n as usize))
        {
            if ob.shape == x.shape
                && x.value == get(regs, w.c)
                && ob.flags & flag::PROTOTYPE == 0
            {
                vm.heap.write_slot(get(regs, w.b).object_place(), x.func, get(regs, w.a));
                next!()
            }
        }
        find_put_private(m, regs, t)
    }
}
// A field that a new object is given: what shape that makes of it.
step! {
    #[inline(never)]
    fn find_new_field(m, regs, w, t, $) {
        if m.inner.is_some() {
            return bail(m, regs, t);
        }
        let (o, name) = (get(regs, w.b), get(regs, w.c));
        let look = |m: &Run| {
            let ob = m.vm.heap.at(o.object_place())?;
            let shape = m.vm.heap.shapes.get(ob.shape);
            (ob.flags & (BARS | flag::EXOTIC) == 0 && !shape.own).then_some((ob.shape, shape.count))
        };
        let before = look(m);
        match m.step(t).split() {
            Ok(to) => {
                if let (Some((from, n)), Some((to, more))) = (before, look(m)) {
                    // Another text may be where this one was by then, unless it
                    // is the name's own.
                    let lasts = name.as_string().is_none_or(|s| m.vm.heap.is_name(s));
                    if more == n + 1 && lasts {
                        let new = Target {
                            shape: from,
                            value: name,
                            func: n,
                            env: Env(to.0),
                            ..NOTHING
                        };
                        note(m, t, new_field, new);
                    }
                }
                jump!(to)
            }
            Err(exit) => exit,
        }
    }
}
step! {
    fn new_field(m, regs, w, t, $) {
        let o = get(regs, w.b);
        let vm = &mut *m.vm;
        if let (Some(ob), Some(x)) =
            (vm.heap.objects.get_mut(o.object_place()), vm.targets.get(w.n as usize))
        {
            if ob.shape == x.shape
                && x.value == get(regs, w.c)
                && ob.flags & (BARS | flag::EXOTIC) == 0
            {
                ob.shape = ShapeId(x.env.0);
                let (slot, v) = (x.func, get(regs, w.a));
                if !vm.heap.blocks.put_with_room(ob.block, slot as usize, v) {
                    vm.heap.add_far_slot(Obj(o.object_place() as u32), slot, v);
                }
                next!()
            }
        }
        find_new_field(m, regs, t)
    }
}

/// Objects that a property cannot simply be added to.
const BARS: u16 = flag::PROTOTYPE | flag::LAZY | flag::NOT_EXTENSIBLE | flag::INSIDE;
// A property the object does not have yet, as when it is being built.
step! {
    fn put_new(m, regs, w, t, $) {
        let (o, v) = (get(regs, w.a), get(regs, w.b));
        let vm = &mut *m.vm;
        if let (Some(ob), Some(x)) =
            (vm.heap.objects.get_mut(o.object_place()), vm.targets.get(w.n as usize))
        {
            if ob.shape == x.shape && x.epoch == vm.heap.shapes.epoch && ob.flags & BARS == 0 {
                ob.shape = ShapeId(x.env.0);
                let slot = x.func;
                if !vm.heap.blocks.put_with_room(ob.block, slot as usize, v) {
                    vm.heap.add_far_slot(Obj(o.object_place() as u32), slot, v);
                }
                next!()
            }
        }
        find_put(m, regs, t)
    }
}
// Objects of several shapes.
step! {
    fn put_many(m, regs, w, t, $) {
        let (o, v) = (get(regs, w.a), get(regs, w.b));
        let vm = &mut *m.vm;
        if let Some(ob) = vm.heap.objects.get_mut(o.object_place()) {
            if let Some(x) = vm.targets.get((w.n + (ob.shape.0 & u32::from(w.c))) as usize) {
                if ob.shape == x.shape {
                    if x.epoch == OWN_WRITE && ob.flags & flag::PROTOTYPE == 0 {
                        vm.heap.write_slot(o.object_place(), x.func, v);
                        next!()
                    }
                    if x.value == Value::TRUE
                        && x.epoch == vm.heap.shapes.epoch
                        && ob.flags & BARS == 0
                    {
                        ob.shape = ShapeId(x.env.0);
                        let slot = x.func;
                        if !vm.heap.blocks.put_with_room(ob.block, slot as usize, v) {
                            vm.heap.add_far_slot(Obj(o.object_place() as u32), slot, v);
                        }
                        next!()
                    }
                }
            }
        }
        find_put(m, regs, t)
    }
}
step! {
    fn put_own(m, regs, w, t, $) {
        let (o, v) = (get(regs, w.a), get(regs, w.b));
        if let Some(ob) = m.vm.heap.at(o.object_place()) {
            if ob.shape.0 == w.n && ob.flags & flag::PROTOTYPE == 0 {
                if ob.is_thin() {
                    return put_thin(m, regs, t);
                }
                let at = ob.place(w.c.into());
                m.vm.heap.write_at(at, v);
                next!()
            }
        }
        find_put(m, regs, t)
    }
}
step! {
    #[inline(never)]
    fn put_thin(m, regs, w, t, $) {
        m.vm.heap.write_slot(get(regs, w.a).object_place(), w.c.into(), get(regs, w.b));
        next!()
    }
}
// An element of an ordinary list by a small integer. With `ONCE` the key is
// kept after the value, for whoever writes to the same place next.
step! {
    fn get_elem<const ONCE: bool, const WIDE: bool>(m, regs, w, t, $) {
        let (v, k) = (get(regs, w.two::<WIDE>()), get(regs, w.three::<WIDE>()));
        if let (Some(ob), Some(i)) = (m.vm.heap.at(v.object_place()), k.as_int()) {
            if ob.flags & flag::EXOTIC == 0 {
                if let Some(x) = ob.elem(i as usize) {
                    if ONCE {
                    put(regs, w.one::<WIDE>() + 1, k);
                }
                put(regs, w.one::<WIDE>(), x);
                    next!()
                }
            }
        }
        find_elem::<ONCE, WIDE>(m, regs, t)
    }
}
// Finds out what else it is, and does typed arrays in a step for their kind
// from then on.
step! {
    #[inline(never)]
    fn find_elem<const ONCE: bool, const WIDE: bool>(m, regs, w, t, $) {
        let (v, k) = (get(regs, w.two::<WIDE>()), get(regs, w.three::<WIDE>()));
        if let (Some((class, id)), Some(i), Some(host)) =
            (m.vm.page_thing(v), k.as_index(), m.vm.host.as_ref())
        {
            if let Some(obj) = host.cached_item(class, id, i) {
                if ONCE {
                    put(regs, w.one::<WIDE>() + 1, k);
                }
                put(regs, w.one::<WIDE>(), obj.into());
                next!()
            }
        }
        if m.inner.is_some() {
            return bail(m, regs, t);
        }
        if let Some(ob) = m.vm.heap.at(v.object_place()) {
            let run = match &ob.kind {
                Kind::Typed(view) => typed_step::<ONCE, WIDE>(view.kind).0,
                _ => get_elem::<ONCE, WIDE>,
            };
            t[0].set(Word { run, ..w });
            if let (true, Some(i)) = (ob.flags & flag::EXOTIC == 0, k.as_index()) {
                if let Some(x) = ob.elem(i as usize) {
                    if ONCE {
                    put(regs, w.one::<WIDE>() + 1, k);
                }
                put(regs, w.one::<WIDE>(), x);
                    next!()
                }
            }
        } else if let (Some(s), Some(i)) = (v.as_string(), k.as_int()) {
            if let Some(c) = m.vm.heap.char_at(s, i as usize) {
                if ONCE {
                    put(regs, w.one::<WIDE>() + 1, k);
                }
                put(regs, w.one::<WIDE>(), c.into());
                next!()
            }
        }
        if k.is_string() {
            t[0].set(Word { run: elem_by_name::<ONCE, WIDE>, ..w });
            return elem_by_name::<ONCE, WIDE>(m, regs, t);
        }
        let x = m.vm.by_number(v, k);
        if x.is_empty() {
            rest!()
        }
        if ONCE {
            put(regs, w.one::<WIDE>() + 1, k);
        }
        put(regs, w.one::<WIDE>(), x);
        next!()
    }
}
// A property whose name is in a register, as tables of names have it.
step! {
    #[inline(never)]
    fn elem_by_name<const ONCE: bool, const WIDE: bool>(m, regs, w, t, $) {
        let (v, k) = (get(regs, w.two::<WIDE>()), get(regs, w.three::<WIDE>()));
        if !k.is_string() {
            return find_elem::<ONCE, WIDE>(m, regs, t);
        }
        let x = m.vm.by_name(v, k);
        if x.is_empty() {
            rest!()
        }
        if ONCE {
            put(regs, w.one::<WIDE>() + 1, k);
        }
        put(regs, w.one::<WIDE>(), x);
        next!()
    }
}
// A method that is called by a name in a register, or an element that is.
step! {
    fn elem_method<const WIDE: bool>(m, regs, w, t, $) {
        let (v, k) = (get(regs, w.two::<WIDE>()), get(regs, w.three::<WIDE>()));
        let x = if k.is_string() {
            m.vm.by_name(v, k)
        } else if let Some(x) = element(m, v, k) {
            x
        } else {
            m.vm.by_number(v, k)
        };
        if x.is_empty() {
            rest!()
        }
        put(regs, w.one::<WIDE>(), x);
        put(regs, w.one::<WIDE>() + 1, v);
        next!()
    }
}
step! {
    #[inline(never)]
    fn put_by_name<const WIDE: bool>(m, regs, w, t, $) {
        let (o, k, v) = (get(regs, w.one::<WIDE>()), get(regs, w.two::<WIDE>()), get(regs, w.three::<WIDE>()));
        if !k.is_string() {
            return find_put_elem::<WIDE>(m, regs, t);
        }
        if m.vm.overwrite_by_name(o, k, v) || m.vm.add_by_name(o, k, v) {
            next!()
        }
        rest!()
    }
}
step! {
    fn get_typed<const KIND: u8, const ONCE: bool, const WIDE: bool>(m, regs, w, t, $) {
        let (v, k) = (get(regs, w.two::<WIDE>()), get(regs, w.three::<WIDE>()));
        if let (Some(ob), Some(i)) = (m.vm.heap.at(v.object_place()), k.as_int()) {
            if let Some(x) = quick_get::<KIND>(&m.vm.heap, ob.head, i as usize) {
                if ONCE {
                    put(regs, w.one::<WIDE>() + 1, k);
                }
                put(regs, w.one::<WIDE>(), x);
                next!()
            }
        }
        find_elem::<ONCE, WIDE>(m, regs, t)
    }
}
step! {
    fn put_elem<const WIDE: bool>(m, regs, w, t, $) {
        let (o, k, v) = (get(regs, w.one::<WIDE>()), get(regs, w.two::<WIDE>()), get(regs, w.three::<WIDE>()));
        if put_element(m, o, k, v).is_some() {
            next!()
        }
        if let (Some(ob), Some(i)) = (m.vm.heap.at(o.object_place()), k.as_int()) {
            let kept = ob.flags & (flag::EXOTIC | flag::FROZEN_ELEMS) != 0;
            if !kept && matches!(ob.kind, Kind::Array(n) if i as u32 <= n) {
                return append::<WIDE>(m, regs, t);
            }
        }
        find_put_elem::<WIDE>(m, regs, t)
    }
}
// One more at the end of a list, or in a place of it that is still free.
step! {
    #[inline(never)]
    fn append<const WIDE: bool>(m, regs, w, t, $) {
        use crate::builtins::array::{fast_fill, fast_push};
        let (o, k, v) = (get(regs, w.one::<WIDE>()), get(regs, w.two::<WIDE>()), get(regs, w.three::<WIDE>()));
        let Some(i) = k.as_index() else { rest!() };
        if let Some(ob) = m.vm.heap.at(o.object_place()) {
            let (shape, bars) = (ob.shape, ob.flags & NO_NEW);
            if bars == 0 && i < i32::MAX as u32 && m.vm.heap.bare(shape) {
                let o = Obj(o.object_place() as u32);
                if let Kind::Array(n) = m.vm.heap.head(o).kind {
                    if i <= n && m.vm.heap.append_elem(o, i as usize, v) {
                        m.vm.heap.obj_mut(o).kind = Kind::Array(n.max(i + 1));
                        next!()
                    }
                }
            }
        }
        let o = Obj(o.object_place() as u32);
        if fast_fill(m.vm, o, i, v) {
            next!()
        }
        if !matches!(m.vm.heap.obj(o).kind, Kind::Array(n) if n == i) || fast_push(m.vm, o, v).is_none() {
            rest!()
        }
        next!()
    }
}
step! {
    #[inline(never)]
    fn find_put_elem<const WIDE: bool>(m, regs, w, t, $) {
        if m.inner.is_some() {
            return bail(m, regs, t);
        }
        if let Some(ob) = m.vm.heap.at(get(regs, w.one::<WIDE>()).object_place()) {
            let run = match &ob.kind {
                Kind::Typed(view) => typed_step::<false, WIDE>(view.kind).1,
                _ => put_elem::<WIDE>,
            };
            t[0].set(Word { run, ..w });
        }
        if get(regs, w.two::<WIDE>()).is_string() {
            t[0].set(Word { run: put_by_name::<WIDE>, ..w });
            return put_by_name::<WIDE>(m, regs, t);
        }
        rest!()
    }
}
step! {
    fn put_typed<const KIND: u8, const WIDE: bool>(m, regs, w, t, $) {
        let (o, k, v) = (get(regs, w.one::<WIDE>()), get(regs, w.two::<WIDE>()), get(regs, w.three::<WIDE>()));
        if let Some(i) = k.as_int() {
            if quick_put::<KIND>(&mut m.vm.heap, o, i as usize, v) {
                next!()
            }
        }
        find_put_elem::<WIDE>(m, regs, t)
    }
}
/// The steps that read and write elements of one kind.
fn typed_step<const ONCE: bool, const WIDE: bool>(kind: ElemKind) -> (Step, Step) {
    macro_rules! steps {
        ($($kind:ident),*) => {
            match kind {
                $(ElemKind::$kind => (
                    get_typed::<{ ElemKind::$kind as u8 }, ONCE, WIDE>,
                    put_typed::<{ ElemKind::$kind as u8 }, WIDE>,
                ),)*
                _ => (get_elem::<ONCE, WIDE>, put_elem::<WIDE>),
            }
        };
    }
    steps!(I8, U8, U8Clamped, I16, U16, I32, U32, F32, F64)
}

// ---- Calls ----

/// Calls a native function and puts what it gives in a register. On its own,
/// so that nothing in the step itself has an address, which would keep the
/// call of the next one from becoming a jump.
#[inline(never)]
fn native(vm: &mut Vm, id: u32, data: u32, f: Obj, at: usize, argc: usize, dst: usize) -> bool {
    let to = (dst - vm.base as usize) as R;
    match vm.native(id, data, f, at, argc, Value::UNDEFINED, Some(to)) {
        Ok(v) => {
            vm.stack.set(dst, v);
            let mark = vm.run_mark;
            vm.heap.temps.truncate(mark);
            true
        }
        Err(t) => {
            vm.pending = Some(t);
            false
        }
    }
}
/// A native function has failed, or has left what it is to do to a function
/// that is on top now.
#[inline(never)]
fn after_native(m: &mut Run) -> Exit {
    if m.vm.pending.is_some_and(|t| t.value().is_empty()) {
        m.vm.pending = None;
        return land(m);
    }
    Exit::Throw
}
/// Makes `f.call(..)` and `f.apply(..)` the call they stand for, where they
/// do nothing else: the function goes where `call` was, and its arguments
/// after it. Gives how many those are.
#[inline(never)]
fn unwrap_call(vm: &mut Vm, spread: bool, at: usize, argc: usize) -> Option<usize> {
    let f = vm.stack.get(at + 1);
    if !vm.is_callable(f) || argc == 0 {
        return None;
    }
    if !spread {
        vm.stack.shift(at + 1, argc + 1, at);
        return Some(argc - 1);
    }
    let list = vm.stack.get(at + 3).as_object().filter(|_| argc == 2)?;
    let ob = vm.heap.obj(list);
    let len = match ob.kind {
        Kind::Array(len) => len as usize,
        Kind::Arguments => {
            let (slot, attrs) = vm.heap.shapes.find_quick(ob.shape, Atom::LENGTH)?;
            if attrs & attr::ACCESSOR != 0 {
                return None;
            }
            vm.heap.obj(list).slot(slot).as_index()? as usize
        }
        _ => return None,
    };
    let ob = vm.heap.obj(list);
    if len > 250 || at + len + ROOM > STACK || ob.sparse.is_some() || ob.elems().len() != len {
        return None;
    }
    if ob.elems().iter().any(|v| v.is_empty()) {
        return None;
    }
    let this = vm.stack.get(at + 2);
    vm.stack.set(at, f);
    vm.stack.set(at + 1, this);
    for (i, &v) in ob.elems().iter().enumerate() {
        vm.stack.set(at + 2 + i, v);
    }
    Some(len)
}
/// Starts a call or `new` by the book. The answer is one of [`After`]'s, where
/// `DONE` means that a native function has given its result already.
#[inline(never)]
fn start(vm: &mut Vm, new: bool, at: usize, argc: usize, dst: R) -> After {
    let begun = if new {
        let f = vm.stack.get(at);
        vm.start_new(at, argc, dst, f, false)
    } else {
        vm.start(at, argc, dst)
    };
    match begun {
        Ok(true) => After::SWITCH,
        Ok(false) => {
            let mark = vm.run_mark;
            vm.heap.temps.truncate(mark);
            After::DONE
        }
        Err(t) => {
            vm.pending = Some(t);
            After::THROW
        }
    }
}
macro_rules! start {
    ($m:ident, $t:ident, $new:expr, $w:ident, $argc:expr) => {{
        let pc = $m.pc($t);
        if let Some(f) = $m.vm.frames.last_mut() {
            f.pc = pc + 1;
        }
        $m.settle();
        let at = (($m.vm.base - FRONT) as usize) + $w.b as usize;
        let dst = R::from($w.a) - FRONT as R;
        match start($m.vm, $new, at, $argc, dst).split() {
            Err(Exit::Switch) => return land($m),
            Err(Exit::Throw) => return Exit::Throw,
            _ => next!(),
        }
    }};
}
step! {
    #[inline(never)]
    fn call_through(m, regs, w, t, $) {
        let f = Obj(get(regs, w.b).object_place() as u32);
        let spread = f == m.vm.intr.function_apply;
        let at = (m.vm.base - FRONT) as usize + w.b as usize;
        let Some(n) = unwrap_call(m.vm, spread, at, w.c as usize) else { rest!() };
        let vm = &*m.vm;
        if let Some(ob) = vm.heap.at(get(regs, w.b).object_place()) {
            if let Kind::Closure { func, env, .. } = ob.kind {
                if let Some(callee) = code_of(m.codes, func) {
                    if callee.head.quick.get() && ob.realm == vm.heap.realm {
                        begin!(m, t, callee, func, env, w.b, n as u8, w.a, 1)
                    }
                }
            }
        }
        start!(m, t, false, w, n)
    }
}
// Arguments that have stayed where the caller put them: how many there are is
// in the frame, and they come before the function and its `this`.
step! {
    fn args_length(m, regs, w, t, $) {
        let Some(f) = m.vm.frames.last() else { rest!() };
        let n = Value::int(i32::from(f.rec));
        if !get(regs, w.b).is_empty() {
            rest!()
        }
        put(regs, w.a, n);
        next!()
    }
}
step! {
    fn args_elem(m, regs, w, t, $) {
        let Some(f) = m.vm.frames.last() else { rest!() };
        let n = u32::from(f.rec);
        match get(regs, w.c).as_int() {
            Some(i) if (i as u32) < n && get(regs, w.b).is_empty() => {
                let at = f.base - FRONT - n + i as u32;
                put(regs, w.a, m.stack[at as usize & (STACK - 1)].get());
                next!()
            }
            _ => rest!(),
        }
    }
}
step! {
    fn call_forward(m, regs, w, t, $) {
        turn!(m, t);
        let vm = &mut *m.vm;
        let at = (vm.base - FRONT) as usize + w.b as usize;
        let n = vm.frames.last().map_or(0, |f| f.rec);
        let list = get(regs, w.c);
        if n > 250 || !vm.forwards(at, n.into(), list) {
            rest!()
        }
        if let Some(ob) = vm.heap.at(get(regs, w.b).object_place()) {
            if let Kind::Closure { func, env, .. } = ob.kind {
                if let Some(callee) = code_of(m.codes, func) {
                    if callee.head.quick.get() && ob.realm == vm.heap.realm {
                        begin!(m, t, callee, func, env, w.b, n as u8, w.a, 1)
                    }
                }
            }
        }
        start!(m, t, false, w, n as usize)
    }
}
step! {
    #[inline(never)]
    fn call_native(m, regs, w, t, $) {
        let f = get(regs, w.b);
        let Some(ob) = m.vm.heap.at(f.object_place()) else { rest!() };
        let Kind::Native { id, data } = ob.kind else { rest!() };
        let o = Obj(f.object_place() as u32);
        if ob.realm != m.vm.heap.realm || o == m.vm.intr.generator_next {
            rest!()
        }
        if o == m.vm.intr.function_call || o == m.vm.intr.function_apply {
            return call_through(m, regs, t);
        }
        let pc = m.pc(t);
        if let Some(f) = m.vm.frames.last_mut() {
            f.pc = pc + 1;
        }
        m.settle();
        let front = (m.vm.base - FRONT) as usize;
        if !native(m.vm, id, data, o, front + w.b as usize, w.c as usize, front + w.a as usize) {
            return after_native(m);
        }
        next!()
    }
}
/// Functions of the language that are so short, and called so often, that a
/// step does them in place of the call wherever their arguments are plain.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Own {
    CharCodeAt,
    CharAt,
    FromCharCode,
    Floor,
    Ceil,
    Trunc,
    Round,
    Abs,
    Sqrt,
    Min,
    Max,
    Imul,
    Push,
    IsArray,
    IsFinite,
    IsNaN,
}
/// The step for a native function, and the number it has to have for that.
fn own_step(vm: &Vm, f: Value, args: u8) -> Option<(Step, u32)> {
    let Kind::Native { id, .. } = vm.heap.at(f.object_place())?.kind else {
        return None;
    };
    let run = vm.natives.get(id as usize)?.run;
    let own = builtins::string::step_for(run)
        .or_else(|| builtins::math::step_for(run))
        .or_else(|| builtins::array::step_for(run))
        .or_else(|| builtins::number::step_for(run))?;
    let run: Step = match (own, args) {
        (Own::CharCodeAt, 1) => text_unit::<true>,
        (Own::CharAt, 1) => text_unit::<false>,
        (Own::FromCharCode, 1) => from_unit,
        (Own::Floor, 1) => whole::<FLOOR>,
        (Own::Ceil, 1) => whole::<CEIL>,
        (Own::Trunc, 1) => whole::<TRUNC>,
        (Own::Round, 1) => whole::<ROUND>,
        (Own::Abs, 1) => size::<false>,
        (Own::Sqrt, 1) => size::<true>,
        (Own::Min, 2) => better::<false>,
        (Own::Max, 2) => better::<true>,
        (Own::Imul, 2) => multiply,
        (Own::Push, 1) => push_one,
        (Own::IsArray, 1) => is_array,
        (Own::IsFinite, 1) => number_test::<true>,
        (Own::IsNaN, 1) => number_test::<false>,
        _ => return None,
    };
    Some((run, id))
}
/// Whether a register still has the function that the step was made for. If
/// not, the call is an ordinary one from now on.
macro_rules! still_own {
    ($m:ident, $regs:ident, $w:ident, $t:ident) => {
        let f = get($regs, $w.b);
        let kind = $m.vm.heap.at(f.object_place()).map(|ob| &ob.head.kind);
        if !matches!(kind, Some(Kind::Native { id, .. }) if *id == $w.n) {
            $t[0].set(Word { run: call, ..$w });
            return call($m, $regs, $t);
        }
    };
}
step! {
    fn is_array(m, regs, w, t, $) {
        still_own!(m, regs, w, t);
        let v = get(regs, w.b + 2);
        let yes = match m.vm.heap.at(v.object_place()).map(|o| &o.head.kind) {
            Some(Kind::Array(_)) => true,
            // Proxies may have been revoked. Only the ordinary call follows them.
            Some(Kind::Proxy(_)) => return call(m, regs, t),
            _ => false,
        };
        put(regs, w.a, yes.into());
        next!()
    }
}
step! {
    fn number_test<const FINITE: bool>(m, regs, w, t, $) {
        still_own!(m, regs, w, t);
        let number = get(regs, w.b + 2).as_num();
        let yes = if FINITE {
            number.is_some_and(f64::is_finite)
        } else {
            number.is_some_and(f64::is_nan)
        };
        put(regs, w.a, yes.into());
        next!()
    }
}
step! {
    fn text_unit<const CODE: bool>(m, regs, w, t, $) {
        still_own!(m, regs, w, t);
        let (s, i) = (get(regs, w.b + 1), get(regs, w.b + 2));
        if let (Some(s), Some(i)) = (s.as_string(), i.as_int()) {
            let heap = &m.vm.heap;
            if CODE {
                let unit = match heap.peek(s) {
                    View::Latin1(all) => all.get(i as usize).map(|&c| u16::from(c)),
                    View::Wide(all) => all.get(i as usize).copied(),
                };
                if let Some(unit) = unit {
                    put(regs, w.a, Value::int(unit.into()));
                    next!()
                }
            } else if let Some(c) = heap.char_at(s, i as usize) {
                put(regs, w.a, c.into());
                next!()
            }
        }
        call_native(m, regs, t)
    }
}
step! {
    fn from_unit(m, regs, w, t, $) {
        still_own!(m, regs, w, t);
        match get(regs, w.b + 2).as_int() {
            Some(c @ 0..=255) => {
                put(regs, w.a, m.vm.heap.char(c as u8).into());
                next!()
            }
            _ => call_native(m, regs, t),
        }
    }
}
const FLOOR: u8 = 0;
const CEIL: u8 = 1;
const TRUNC: u8 = 2;
const ROUND: u8 = 3;
step! {
    fn whole<const OP: u8>(m, regs, w, t, $) {
        still_own!(m, regs, w, t);
        let v = get(regs, w.b + 2);
        if v.is_int() {
            put(regs, w.a, v);
            next!()
        }
        if let Some((x, i)) = v.as_num().and_then(|x| Some((x, builtins::math::small(x)?))) {
            let rest = x - f64::from(i);
            let by = match OP {
                FLOOR => -i32::from(rest < 0.0),
                CEIL => i32::from(rest > 0.0),
                ROUND => i32::from(rest >= 0.5) - i32::from(rest < -0.5),
                _ => 0,
            };
            put(regs, w.a, Value::int(i + by));
            next!()
        }
        call_native(m, regs, t)
    }
}
step! {
    fn size<const ROOT: bool>(m, regs, w, t, $) {
        still_own!(m, regs, w, t);
        let v = get(regs, w.b + 2);
        if let (false, Some(i)) = (ROOT, v.as_int().and_then(i32::checked_abs)) {
            put(regs, w.a, Value::int(i));
            next!()
        }
        if let Some(x) = v.as_num() {
            put(regs, w.a, Value::num(if ROOT { x.sqrt() } else { x.abs() }));
            next!()
        }
        call_native(m, regs, t)
    }
}
step! {
    fn better<const MORE: bool>(m, regs, w, t, $) {
        still_own!(m, regs, w, t);
        let (a, b) = (get(regs, w.b + 2), get(regs, w.b + 3));
        if let Some((i, j)) = Value::both_int(a, b) {
            put(regs, w.a, Value::int(if MORE { i.max(j) } else { i.min(j) }));
            next!()
        }
        // Zeros of both signs and what is not a number are left to the call.
        if let Some((x, y)) = Value::both_num(a, b) {
            // Not the same as `x != y`, which holds where one is no number.
            #[allow(clippy::double_comparisons)]
            if x < y || x > y {
                put(regs, w.a, if (x > y) == MORE { a } else { b });
                next!()
            }
        }
        call_native(m, regs, t)
    }
}
step! {
    fn multiply(m, regs, w, t, $) {
        still_own!(m, regs, w, t);
        let (a, b) = (bits_of(get(regs, w.b + 2)), bits_of(get(regs, w.b + 3)));
        if let (Some(i), Some(j)) = (a, b) {
            put(regs, w.a, Value::int(i.wrapping_mul(j)));
            next!()
        }
        call_native(m, regs, t)
    }
}
step! {
    fn push_one(m, regs, w, t, $) {
        still_own!(m, regs, w, t);
        if let Some(o) = get(regs, w.b + 1).as_object() {
            if let Some(n) = builtins::array::fast_push(m.vm, o, get(regs, w.b + 2)) {
                put(regs, w.a, Value::from_u32(n));
                next!()
            }
        }
        call_native(m, regs, t)
    }
}
// Finds out whether what is called here can run in place of the call.
step! {
    #[inline(never)]
    fn find_call(m, regs, w, t, $) {
        let mut run: Step = call;
        let mut n = 0;
        if w.b < 250 {
            if let Some((own, id)) = own_step(m.vm, get(regs, w.b), w.c) {
                t[0].set(Word {
                    run: own,
                    n: id,
                    ..w
                });
                return own(m, regs, t);
            }
        }
        if let Some(ob) = m.vm.heap.at(get(regs, w.b).object_place()) {
            if let (&Kind::Closure { func, .. }, true) = (&ob.kind, ob.realm == m.vm.heap.realm) {
                if let Some(code) = code_of(m.codes, func).filter(|c| c.head.able) {
                    if !code.head.quick.get() {
                        run = find_call;
                    } else if let Some(at) = block_for(m, func, w.b, w.c, w.a, 1, false) {
                        (run, n) = (call_block, at);
                    }
                }
            }
        }
        t[0].set(Word { run, n, ..w });
        call(m, regs, t)
    }
}
step! {
    fn call_block(m, regs, w, t, $) {
        turn!(m, t);
        let f = get(regs, w.b);
        if let Some(ob) = m.vm.heap.at(f.object_place()) {
            if let (Kind::Closure { func, .. }, Some(block)) = (&ob.kind, m.code.head.block(w.n)) {
                if *func == block.func {
                    enter_block!(m, regs, t, block)
                }
            }
        }
        t[0].set(Word { run: call, ..w });
        call(m, regs, t)
    }
}
// The ends of a function that runs in place of its call.
step! {
    fn give_inner(m, regs, w, t, $) {
        let back = std::mem::take(&mut m.back);
        m.inner = None;
        put(regs, w.b, get(regs, w.a));
        go!(m, regs, back)
    }
}
step! {
    fn give_inner_nothing(m, regs, w, t, $) {
        let back = std::mem::take(&mut m.back);
        m.inner = None;
        put(regs, w.b, Value::UNDEFINED);
        go!(m, regs, back)
    }
}
step! {
    fn call(m, regs, w, t, $) {
        turn!(m, t);
        let vm = &*m.vm;
        let f = get(regs, w.b);
        let Some(ob) = vm.heap.at(f.object_place()) else { rest!() };
        let Kind::Closure { func, env, .. } = ob.kind else {
            return call_native(m, regs, t);
        };
        if let Some(callee) = code_of(m.codes, func) {
            if callee.head.quick.get() && ob.realm == vm.heap.realm {
                begin!(m, t, callee, func, env, w.b, w.c, w.a, 1)
            }
        }
        call_by_book(m, regs, t)
    }
}
step! {
    #[inline(never)]
    fn call_by_book(m, regs, w, t, $) {
        start!(m, t, false, w, w.c as usize)
    }
}
// A call that nothing comes after but the return: what is called takes the
// place of the function that runs.
step! {
    fn tail_call(m, regs, w, t, $) {
        turn!(m, t);
        let vm = &mut *m.vm;
        let f = get(regs, w.b);
        let Some(ob) = vm.heap.at(f.object_place()) else { rest!() };
        let Kind::Closure { func, env, .. } = ob.kind else {
            return call_native(m, regs, t);
        };
        let is_near = ob.realm == vm.heap.realm;
        let (Some(callee), Some(frame)) = (code_of(m.codes, func), vm.frames.last_mut()) else {
            rest!()
        };
        let head = &callee.head;
        // Arguments that were left where the caller put them are in the way.
        let is_plain = frame.flags & !crate::interp::mode::ENTRY == 0
            && !matches!(m.code.args_object, ArgsObject::Kept(_))
            && (frame.base as usize) < STACK - ROOM;
        if !(is_plain && is_near && head.quick.get()) {
            rest!()
        }
        frame.func = func;
        frame.pc = 0;
        frame.env = env;
        frame.regs = head.regs;
        vm.env = env;
        for i in 0..AHEAD + w.c as usize {
            put(regs, i, get(regs, w.b as usize + i));
        }
        for i in w.c..head.params {
            put(regs, i + FRONT as u8, Value::UNDEFINED);
        }
        let words = head.words.get().map_or(&[][..], |w| &w[..]);
        m.code = callee;
        m.words = words;
        if let Some(r) = head.this_reg {
            let this = get(regs, THIS);
            if this.is_object() {
                put(regs, r, this);
                go!(m, regs, words.get(1..).unwrap_or(&[]))
            }
        }
        go!(m, regs, words)
    }
}
/// An object for a constructor to fill, when it has made some before and is
/// unchanged since.
macro_rules! made_by {
    ($m:ident, $ob:expr, $code:expr) => {{
        let (ob, made) = ($ob, $code.made.get());
        (ob.shape == made.shape && ob.slot(made.slot) == made.proto.into())
            .then(|| $m.vm.heap.plain_to_fill(made.start))
    }};
}
step! {
    fn make(m, regs, w, t, $) {
        turn!(m, t);
        let vm = &*m.vm;
        let f = get(regs, w.b);
        let Some(ob) = vm.heap.at(f.object_place()) else { rest!() };
        let Kind::Closure { func, env, .. } = ob.kind else { rest!() };
        if let Some(callee) = code_of(m.codes, func) {
            if callee.head.builds.get() && ob.realm == vm.heap.realm {
                if callee.made.get().fields != NO_FIELDS {
                    return make_with_fields(m, regs, t);
                }
                if let Some(this) = made_by!(m, ob, callee) {
                    put(regs, w.b + 1, this.into());
                    let o = Obj(f.object_place() as u32);
                    begin!(m, t, callee, func, env, w.b, w.c, w.a, 1, new o)
                }
            }
        }
        start!(m, t, true, w, w.c as usize)
    }
}
// A class with fields: the function that gives them their values goes on top
// of the constructor, which starts when that is done.
step! {
    #[inline(never)]
    fn make_with_fields(m, regs, w, t, $) {
        let pc = m.pc(t) + 1;
        let vm = &mut *m.vm;
        let f = get(regs, w.b);
        let Some(ob) = vm.heap.at(f.object_place()) else { rest!() };
        let Kind::Closure { func, env, .. } = ob.kind else { rest!() };
        let Some(callee) = code_of(m.codes, func) else { rest!() };
        let made = callee.made.get();
        let known = ob.shape == made.shape && ob.slot(made.slot) == made.proto.into();
        let filler = ob.slot(made.fields);
        let Some(&Kind::Closure { func: second, env: around, .. }) =
            vm.heap.at(filler.object_place()).map(|ob| &ob.head.kind)
        else {
            rest!()
        };
        let Some(fill) = code_of(m.codes, second).filter(|c| c.head.quick.get()) else {
            start!(m, t, true, w, w.c as usize)
        };
        let to = vm.base + u32::from(w.b);
        let above = to + u32::from(callee.head.regs) + FRONT;
        if !known || above as usize >= STACK - 2 * ROOM {
            start!(m, t, true, w, w.c as usize)
        }
        let count = vm.frames.count;
        let Some([caller, one, two, ..]) = vm.frames.list.get_mut(count.wrapping_sub(1)..) else {
            start!(m, t, true, w, w.c as usize)
        };
        caller.pc = pc;
        *one = crate::interp::Frame {
            func,
            // Nothing of it has run, not even what takes `this`: what goes wrong
            // with the fields is not for its own handlers.
            pc: 0,
            base: to,
            env,
            dst: (w.a - FRONT as u8).into(),
            regs: callee.head.regs,
            flags: crate::interp::mode::CONSTRUCT,
            new_target: Obj(f.object_place() as u32),
            ..crate::interp::Frame::EMPTY
        };
        *two = crate::interp::Frame {
            func: second,
            base: above,
            env: around,
            dst: callee.head.regs,
            regs: fill.head.regs,
            ..crate::interp::Frame::EMPTY
        };
        vm.frames.count = count + 2;
        (vm.base, vm.env) = (above, around);
        let this: Value = vm.heap.plain_to_fill(made.start).into();
        let front = window(m.stack, to - FRONT);
        put(front, THIS, this);
        for i in w.c..callee.head.params {
            put(front, i + FRONT as u8, Value::UNDEFINED);
        }
        let regs = window(m.stack, above - FRONT);
        put(regs, 0_u8, filler);
        put(regs, THIS, this);
        m.code = fill;
        m.words = fill.head.words.get().map_or(&[], |w| &w[..]);
        if let Some(r) = fill.head.this_reg {
            put(regs, r, this);
            go!(m, regs, m.at(1))
        }
        go!(m, regs, m.at(0))
    }
}
// Finds out whether the constructor can run in place of the call.
step! {
    #[inline(never)]
    fn find_make(m, regs, w, t, $) {
        let mut run: Step = make;
        let mut n = 0;
        if let Some(ob) = m.vm.heap.at(get(regs, w.b).object_place()) {
            if let (&Kind::Closure { func, .. }, true) = (&ob.kind, ob.realm == m.vm.heap.realm) {
                match code_of(m.codes, func) {
                    // It is not known yet, or has not made anything.
                    None => run = find_make,
                    Some(c) if !c.head.able && !c.head.maker => (),
                    Some(c) if !c.head.builds.get() || c.made.get().shape != ob.shape => run = find_make,
                    Some(c) if c.made.get().fields != NO_FIELDS => (),
                    Some(_) => {
                        if let Some(at) = block_for(m, func, w.b, w.c, w.a, 1, true) {
                            (run, n) = (make_block, at);
                        }
                    }
                }
            }
        }
        t[0].set(Word { run, n, ..w });
        make(m, regs, t)
    }
}
step! {
    fn make_block(m, regs, w, t, $) {
        turn!(m, t);
        let f = get(regs, w.b);
        if let Some(ob) = m.vm.heap.at(f.object_place()) {
            if let (Kind::Closure { func, .. }, Some(block)) = (&ob.kind, m.code.head.block(w.n)) {
                if let (true, Some(callee)) = (*func == block.func, code_of(m.codes, *func)) {
                    if let Some(this) = made_by!(m, ob, callee) {
                        put(regs, w.b + 1, this.into());
                        enter_block!(m, regs, t, block)
                    }
                }
            }
        }
        t[0].set(Word { run: make, ..w });
        make(m, regs, t)
    }
}
step! {
    fn give_made(m, regs, w, t, $) {
        let back = std::mem::take(&mut m.back);
        m.inner = None;
        let v = get(regs, w.a);
        put(regs, w.b, if v.is_object() { v } else { get(regs, w.c) });
        go!(m, regs, back)
    }
}
/// Gives a value to the native code that waits for this function.
#[inline(always)]
fn give_out(m: &mut Run, base: u32, v: Value) -> Exit {
    m.vm.frames.count -= 1;
    m.vm.sp = (base - FRONT) as usize;
    m.vm.signal = crate::interp::Signal::Return;
    m.vm.result = Ok(v);
    Exit::Done
}
// Gives a value to the script function that called this one.
macro_rules! give_back {
    ($m:ident, $v:expr, $dst:expr, $caller:ident) => {{
        let (func, pc, base, env) = ($caller.func, $caller.pc, $caller.base, $caller.env);
        let dst = $dst;
        let vm = &mut *$m.vm;
        vm.frames.count -= 1;
        (vm.base, vm.env) = (base, env);
        let regs = window($m.stack, base - FRONT);
        // Not through the window: the place may be far.
        $m.stack[(base as usize + dst as usize) & (STACK - 1)].set($v);
        let Some((code, words)) =
            code_of($m.codes, func).and_then(|c| Some((c, c.head.words.get()?)))
        else {
            return Exit::Switch;
        };
        $m.code = code;
        $m.words = words;
        go!($m, regs, words.get(pc as usize..).unwrap_or(&[]))
    }};
}
step! {
    fn give(m, regs, w, t, $) {
        let v = get(regs, w.a);
        let Some([caller, f, ..]) = m.vm.frames.list.get(m.vm.frames.count.wrapping_sub(2)..)
        else {
            rest!()
        };
        if f.flags == crate::interp::mode::ENTRY {
            return give_out(m, f.base, v);
        }
        if f.flags != 0 {
            rest!()
        }
        give_back!(m, v, f.dst, caller)
    }
}
step! {
    fn give_nothing(m, regs, w, t, $) {
        let Some([caller, f, ..]) = m.vm.frames.list.get(m.vm.frames.count.wrapping_sub(2)..)
        else {
            rest!()
        };
        let v = match f.flags {
            0 => Value::UNDEFINED,
            crate::interp::mode::CONSTRUCT => get(regs, THIS),
            crate::interp::mode::ENTRY => return give_out(m, f.base, Value::UNDEFINED),
            _ => rest!(),
        };
        give_back!(m, v, f.dst, caller)
    }
}

// ---- Making things ----

step! {
    fn new_object(m, regs, w, t, $) {
        let o = m.vm.plain_object();
        put(regs, w.a, o.into());
        next!()
    }
}
step! {
    fn object_of(m, regs, w, t, $) {
        let Some(literal) = m.code.literals.get(w.n as usize) else { rest!() };
        let vm = &mut *m.vm;
        let shape = literal.shape.get();
        let from = (vm.base - FRONT) as usize + w.b as usize;
        let o = if shape != ShapeId::NONE && literal.keys.len() <= 8 {
            let mut o = Object::new(shape, Kind::PLAIN);
            let all = (0..literal.keys.len()).map(|i| m.stack[(from + i) & (STACK - 1)].get());
            vm.heap.make_slots(&mut o, all);
            vm.heap.raw_object(o)
        } else {
            vm.object_of(literal, from)
        };
        put(regs, w.a, o.into());
        next!()
    }
}
step! {
    fn array_of(m, regs, w, t, $) {
        let from = (m.vm.base - FRONT) as usize + w.b as usize;
        let o = m.vm.raw_array(from, w.n as usize);
        put(regs, w.a, o.into());
        next!()
    }
}
step! {
    fn array_const(m, regs, w, t, $) {
        let Some(elems) = m.code.rare().arrays.get(w.n as usize) else { rest!() };
        let o = m.vm.raw_array_like(elems);
        put(regs, w.a, o.into());
        next!()
    }
}
step! {
    fn closure(m, regs, w, t, $) {
        let env = m.vm.env;
        let o = m.vm.make_closure(w.n, env);
        put(regs, w.a, o.into());
        next!()
    }
}
step! {
    fn kind_of(m, regs, w, t, $) {
        let name = m.vm.type_of(get(regs, w.b));
        let s = m.vm.heap.name(name);
        put(regs, w.a, Value::string(s));
        next!()
    }
}
step! {
    fn instance_of(m, regs, w, t, $) {
        let (v, target) = (get(regs, w.b), get(regs, w.c));
        let Some(b) = crate::builtins::function::quick_instance(m.vm, v, target) else {
            rest!()
        };
        put(regs, w.a, Value::bool(b));
        next!()
    }
}
step! {
    fn push_scope(m, regs, w, t, $) {
        let vm = &mut *m.vm;
        let e = vm.heap.raw_scope(vm.env, w.n as usize);
        vm.env = e;
        if let Some(f) = vm.frames.last_mut() {
            f.env = e;
        }
        next!()
    }
}
step! {
    fn undef_slots(m, regs, w, t, $) {
        let env = m.vm.env;
        let scope = m.vm.heap.env_mut(env);
        for i in w.n..w.n + u32::from(w.b) {
            scope.set(i, Value::UNDEFINED);
        }
        next!()
    }
}

// ---- From instructions to words ----

/// What comes after the last instruction, as every step looks at the word
/// after its own as well.
const END: Word = Word {
    run: thorough,
    a: 0,
    b: 0,
    c: 0,
    d: 0,
    n: 0,
};
/// Writes the words for a function's instructions.
pub(crate) fn words(ops: &[Op]) -> Box<[Cell<Word>]> {
    (0..ops.len())
        .map(|i| word(ops, i))
        .chain([END])
        .map(Cell::new)
        .collect()
}

/// Forgets what the words have found out about shapes, whose numbers are
/// about to be given to others.
pub(crate) fn forget(code: &Code) {
    let Some(words) = code.head.words.get() else {
        return;
    };
    // Blocks find out about shapes by failing, which is not their fault now.
    for b in code.head.blocks.get().iter().flat_map(|b| b.iter()) {
        let Some(b) = b.get() else {
            continue;
        };
        b.fails.set(0);
        for w in &b.words {
            w.set(Word {
                run: thorough,
                ..w.get()
            });
        }
    }
    for (i, op) in code.ops.iter().enumerate() {
        if matches!(
            op,
            Op::GetField { .. }
                | Op::GetMethod { .. }
                | Op::PutField { .. }
                | Op::GetGlobal { .. }
                | Op::PutGlobal { .. }
                | Op::GetPrivate { .. }
                | Op::PutPrivate { .. }
                | Op::AddPrivate { .. }
                | Op::DefineField { .. }
        ) {
            if let Some(w) = words.get(i) {
                w.set(word(&code.ops, i));
            }
        }
    }
}

fn word(ops: &[Op], at: usize) -> Word {
    let narrow = quick::<false>(ops, at).map(|w| match pair(ops, at) {
        Some(run) if quick::<false>(ops, at + 1).is_some() => Word { run, ..w },
        _ => w,
    });
    narrow.or_else(|| quick::<true>(ops, at)).unwrap_or(Word {
        run: thorough,
        a: 0,
        b: 0,
        c: 0,
        d: 0,
        n: 0,
    })
}

/// A place in the window of a register that is too far for a byte.
fn far_place(r: R) -> Option<u16> {
    r.checked_add(FRONT as u16)
        .filter(|&r| usize::from(r) < WINDOW)
}
fn wide(run: Step, a: R, b: R, n: u32) -> Option<Word> {
    let [a, b, c, d] = {
        let (one, two) = (far_place(a)?.to_le_bytes(), far_place(b)?.to_le_bytes());
        [one[0], one[1], two[0], two[1]]
    };
    Some(Word { run, a, b, c, d, n })
}

/// The word for an instruction, if it is of the quick kind and its operands
/// are small enough.
#[allow(clippy::too_many_lines)]
fn quick<const WIDE: bool>(ops: &[Op], at: usize) -> Option<Word> {
    // Most steps have no wide form.
    let s = |r: R| if WIDE { None } else { place(r) };
    let three = |run: Step, a: R, b: R, c: R| {
        Some(Word {
            run,
            a: s(a)?,
            b: s(b)?,
            c: s(c)?,
            d: 0,
            n: 0,
        })
    };
    let small = |run: Step, a: R, b: R, n: i16| {
        let [c, d] = n.to_le_bytes();
        Some(Word {
            run,
            a: s(a)?,
            b: s(b)?,
            c,
            d,
            n: 0,
        })
    };
    let num = |run: Step, a: R, n: u32| {
        Some(Word {
            run,
            a: s(a)?,
            b: 0,
            c: 0,
            d: 0,
            n,
        })
    };
    // The same three for steps that have one.
    let three_any = |run: Step, a: R, b: R, c: R| {
        if WIDE {
            wide(run, a, b, far_place(c)?.into())
        } else {
            three(run, a, b, c)
        }
    };
    let small_any = |run: Step, a: R, b: R, n: i16| {
        if WIDE {
            wide(run, a, b, i32::from(n) as u32)
        } else {
            small(run, a, b, n)
        }
    };
    let num_any = |run: Step, a: R, n: u32| {
        if WIDE {
            wide(run, a, 0, n)
        } else {
            num(run, a, n)
        }
    };
    // For places that have no shape to go by yet.
    let blank = |run: Step, a: R, b: R| {
        Some(Word {
            run,
            a: s(a)?,
            b: s(b)?,
            c: 0,
            d: 0,
            n: ShapeId::NONE.0,
        })
    };
    let named = |run: Step, a: R, b: R, c: R| {
        let n = u32::MAX;
        Some(Word {
            n,
            ..three(run, a, b, c)?
        })
    };
    let far = |run: Step, a: R, cd: u16, n: u32| {
        let [c, d] = cd.to_le_bytes();
        Some(Word {
            run,
            a: s(a)?,
            b: 0,
            c,
            d,
            n,
        })
    };
    // How far ahead a place is.
    let ahead = |to: u32| to.checked_sub(at as u32).filter(|&by| by > 0);
    // Where the jump after a test leads, and whether it closes a loop.
    let after = match ops.get(at + 1) {
        Some(&Op::Jump { to }) => ahead(to).map(|by| (by, false)),
        Some(&Op::Loop { to }) => Some((to, true)),
        _ => None,
    };
    macro_rules! test {
        ($op:ident, $want:expr, $a:expr, $b:expr) => {{
            let (to, turns) = after?;
            let run: Step = match ($want, turns) {
                (false, false) => test::<$op, false, false, WIDE>,
                (false, true) => test::<$op, false, true, WIDE>,
                (true, false) => test::<$op, true, false, WIDE>,
                (true, true) => test::<$op, true, true, WIDE>,
            };
            if WIDE {
                return wide(run, $a, $b, to);
            }
            Some(Word {
                run,
                a: s($a)?,
                b: s($b)?,
                c: 0,
                d: 0,
                n: to,
            })
        }};
    }
    macro_rules! test_small {
        ($op:ident, $want:expr, $a:expr, $n:expr) => {{
            let (to, turns) = after?;
            let run: Step = match ($want, turns) {
                (false, false) => test_small::<$op, false, false, WIDE>,
                (false, true) => test_small::<$op, false, true, WIDE>,
                (true, false) => test_small::<$op, true, false, WIDE>,
                (true, true) => test_small::<$op, true, true, WIDE>,
            };
            let [c, d] = $n.to_le_bytes();
            let [a, b] = if WIDE {
                far_place($a)?.to_le_bytes()
            } else {
                [s($a)?, 0]
            };
            Some(Word {
                run,
                a,
                b,
                c,
                d,
                n: to,
            })
        }};
    }
    match ops[at] {
        Op::Move { dst, src } => {
            if let Some(&Op::Move { dst: c, src: d }) = ops.get(at + 1) {
                if let (Some(c), Some(d)) = (s(c), s(d)) {
                    return Some(Word {
                        run: mov2,
                        a: s(dst)?,
                        b: s(src)?,
                        c,
                        d,
                        n: 0,
                    });
                }
            }
            three_any(mov::<WIDE>, dst, src, 0)
        }
        Op::Int { dst, n } => num_any(int::<WIDE>, dst, n as u32),
        Op::Const { dst, at } => num_any(constant::<WIDE>, dst, at),
        Op::Str { dst, atom } => num_any(name::<WIDE>, dst, atom.0),
        Op::Undef { dst } => num_any(special::<WIDE>, dst, Value::UNDEFINED.low()),
        Op::Null { dst } => num_any(special::<WIDE>, dst, Value::NULL.low()),
        Op::Bool { dst, b } => num_any(special::<WIDE>, dst, Value::bool(b).low()),
        Op::Empty { dst } => num_any(special::<WIDE>, dst, Value::EMPTY.low()),
        Op::Undefs { dst, n } if n > 0 => Some(Word {
            run: undefs,
            a: s(dst)?,
            b: u8::try_from(n).ok()?,
            c: 0,
            d: 0,
            n: 0,
        }),
        Op::Check { a, .. } | Op::CheckThis { a } => three(check, a, 0, 0),
        Op::This { dst } => three(this, dst, 0, 0),
        Op::Callee { dst } => three(callee, dst, 0, 0),
        Op::SaveScope { dst } => three(save_scope, dst, 0, 0),
        Op::RequireCoercible { a } => three(coercible, a, 0, 0),
        Op::ToStr { dst, a } => three(text, dst, a, 0),
        Op::Switch { a, at } => num(choose, a, at.into()),
        Op::In { dst, a, b } => three(is_in, dst, a, b),
        Op::FindIn { dst, depth, site } => Some(Word {
            run: find_in,
            a: s(dst)?,
            b: u8::try_from(depth).ok()?,
            c: 0,
            d: 0,
            n: site.into(),
        }),
        Op::ForInNext { dst, it } => three(for_in_next, dst, it, 0),

        Op::Add { dst, a, b } => three_any(arith::<ADD, WIDE>, dst, a, b),
        Op::Sub { dst, a, b } => three_any(arith::<SUB, WIDE>, dst, a, b),
        Op::Mul { dst, a, b } => three_any(arith::<MUL, WIDE>, dst, a, b),
        Op::Div { dst, a, b } => three_any(div::<WIDE>, dst, a, b),
        Op::Mod { dst, a, b } => three(modulo, dst, a, b),
        Op::AddI { dst, a, n } | Op::Inc { dst, a, n } => {
            small_any(arith_small::<ADD, WIDE>, dst, a, n)
        }
        Op::SubI { dst, a, n } => small_any(arith_small::<SUB, WIDE>, dst, a, n),
        Op::MulI { dst, a, n } => small_any(arith_small::<MUL, WIDE>, dst, a, n),
        Op::Neg { dst, a } => three_any(neg::<WIDE>, dst, a, 0),
        Op::Plus { dst, a } | Op::ToNumeric { dst, a } => three_any(numeric::<WIDE>, dst, a, 0),
        Op::BitAnd { dst, a, b } => three_any(bits::<AND, WIDE>, dst, a, b),
        Op::BitOr { dst, a, b } => three_any(bits::<OR, WIDE>, dst, a, b),
        Op::BitXor { dst, a, b } => three_any(bits::<XOR, WIDE>, dst, a, b),
        Op::Shl { dst, a, b } => three_any(bits::<SHL, WIDE>, dst, a, b),
        Op::Shr { dst, a, b } => three_any(bits::<SHR, WIDE>, dst, a, b),
        Op::UShr { dst, a, b } => three_any(bits::<USHR, WIDE>, dst, a, b),
        Op::BitAndI { dst, a, n } => small_any(bits_small::<AND, WIDE>, dst, a, n),
        Op::BitOrI { dst, a, n } => small_any(bits_small::<OR, WIDE>, dst, a, n),
        Op::ShlI { dst, a, n } => small_any(bits_small::<SHL, WIDE>, dst, a, n),
        Op::ShrI { dst, a, n } => small_any(bits_small::<SHR, WIDE>, dst, a, n),
        Op::UShrI { dst, a, n } => small_any(bits_small::<USHR, WIDE>, dst, a, n),
        Op::BitNot { dst, a } => three(bit_not, dst, a, 0),
        Op::Not { dst, a } => three(not, dst, a, 0),

        Op::Eq { dst, a, b } => three_any(relate::<EQ, true, WIDE>, dst, a, b),
        Op::Ne { dst, a, b } => three_any(relate::<EQ, false, WIDE>, dst, a, b),
        Op::StrictEq { dst, a, b } => three_any(relate::<SAME, true, WIDE>, dst, a, b),
        Op::StrictNe { dst, a, b } => three_any(relate::<SAME, false, WIDE>, dst, a, b),
        Op::Lt { dst, a, b } => three_any(relate::<LT, true, WIDE>, dst, a, b),
        Op::Le { dst, a, b } => three_any(relate::<LE, true, WIDE>, dst, a, b),
        Op::Gt { dst, a, b } => three_any(relate::<GT, true, WIDE>, dst, a, b),
        Op::Ge { dst, a, b } => three_any(relate::<GE, true, WIDE>, dst, a, b),

        Op::Jump { to } => match ahead(to) {
            Some(by) => num(jump, 0, by),
            None => num(jump_back, 0, to),
        },
        Op::Loop { to } => num(turn, 0, to),
        Op::JumpIf { want: true, a, to } => num_any(jump_if::<true, WIDE>, a, ahead(to)?),
        Op::JumpIf { want: false, a, to } => num_any(jump_if::<false, WIDE>, a, ahead(to)?),
        Op::JumpNullish { want: true, a, to } => num(jump_nullish::<true>, a, ahead(to)?),
        Op::JumpNullish { want: false, a, to } => num(jump_nullish::<false>, a, ahead(to)?),
        Op::JumpUndef { want: true, a, to } => num(jump_undef::<true>, a, ahead(to)?),
        Op::JumpUndef { want: false, a, to } => num(jump_undef::<false>, a, ahead(to)?),
        Op::TestLt { want, a, b } => test!(LT, want, a, b),
        Op::TestLe { want, a, b } => test!(LE, want, a, b),
        Op::TestGt { want, a, b } => test!(GT, want, a, b),
        Op::TestGe { want, a, b } => test!(GE, want, a, b),
        Op::TestEq { want, a, b } => test!(EQ, want, a, b),
        Op::TestStrictEq { want, a, b } => test!(SAME, want, a, b),
        Op::TestLtI { want, a, n } => test_small!(LT, want, a, n),
        Op::TestLeI { want, a, n } => test_small!(LE, want, a, n),
        Op::TestGtI { want, a, n } => test_small!(GT, want, a, n),
        Op::TestGeI { want, a, n } => test_small!(GE, want, a, n),
        Op::TestStrictEqI { want, a, n } => test_small!(SAME, want, a, n),

        Op::GetVar {
            dst,
            depth: 0,
            slot,
        } => num_any(get_var::<0, false, WIDE>, dst, slot.into()),
        Op::GetVar {
            dst,
            depth: 1,
            slot,
        } => num_any(get_var::<1, false, WIDE>, dst, slot.into()),
        Op::GetVar {
            dst,
            depth: 2,
            slot,
        } => num_any(get_var::<2, false, WIDE>, dst, slot.into()),
        Op::GetVar { dst, depth, slot } => far(get_far::<false>, dst, depth, slot.into()),
        Op::GetVarCheck {
            dst,
            depth: 0,
            slot,
        } => num_any(get_var::<0, true, WIDE>, dst, slot.into()),
        Op::GetVarCheck {
            dst,
            depth: 1,
            slot,
        } => num_any(get_var::<1, true, WIDE>, dst, slot.into()),
        Op::GetVarCheck { dst, depth, slot } => far(get_far::<true>, dst, depth, slot.into()),
        Op::PutVar { src, depth, slot } => far(put_far::<false>, src, depth, slot.into()),
        Op::PutVarCheck { src, depth, slot } => far(put_far::<true>, src, depth, slot.into()),
        Op::GetGlobal { dst, site } => far(find_global, dst, site, ShapeId::NONE.0),
        Op::PutGlobal { src, site } => far(find_put_global, src, site, ShapeId::NONE.0),

        Op::GetField { dst, obj, .. } => blank(find_field::<false>, dst, obj),
        Op::GetMethod { dst, obj, .. } if dst < 253 => blank(find_field::<true>, dst, obj),
        Op::PutField { obj, src, .. } => blank(find_put, obj, src),
        Op::GetPrivate { dst, obj, name } => named(find_private, dst, obj, name),
        Op::PutPrivate { obj, name, src } => named(find_put_private, src, obj, name),
        Op::AddPrivate {
            kind: 3,
            obj,
            name,
            src,
        } => named(find_new_field, src, obj, name),
        Op::DefineField { obj, key, src } => named(find_new_field, src, obj, key),
        Op::GetLength { dst, obj, .. } => three(get_length, dst, obj, 0),
        Op::IterNext { dst, rec } if rec < 253 => three(iter_next, dst, rec, 0),
        Op::Round => three(round, 0, 0, 0),
        Op::ArgsLength { dst, list } => three(args_length, dst, list, 0),
        Op::ArgsElem { dst, list, key } => three(args_elem, dst, list, key),
        Op::CallForward { dst, at, list } => three(call_forward, dst, at, list),
        Op::GetElem { dst, obj, key } => three_any(get_elem::<false, WIDE>, dst, obj, key),
        Op::GetElemOnce { dst, obj, key } if dst < if WIDE { 1000 } else { 253 } => {
            three_any(get_elem::<true, WIDE>, dst, obj, key)
        }
        Op::GetElemMethod { dst, obj, key } if dst < if WIDE { 1000 } else { 253 } => {
            three_any(elem_method::<WIDE>, dst, obj, key)
        }
        Op::PutElem { obj, key, src } => three_any(put_elem::<WIDE>, obj, key, src),

        Op::Call { dst, at, argc } => Some(Word {
            run: find_call,
            a: s(dst)?,
            b: s(at)?,
            c: u8::try_from(argc).ok()?,
            d: 0,
            n: 0,
        }),
        Op::TailCall { dst, at, argc } => Some(Word {
            run: tail_call,
            a: s(dst)?,
            b: s(at)?,
            c: u8::try_from(argc).ok()?,
            d: 0,
            n: 0,
        }),
        Op::New { dst, at, argc } if at < 253 => Some(Word {
            run: find_make,
            a: s(dst)?,
            b: s(at)?,
            c: u8::try_from(argc).ok()?,
            d: 0,
            n: 0,
        }),
        Op::NewObject { dst } => three(new_object, dst, 0, 0),
        Op::ObjectOf { dst, first, at } => Some(Word {
            run: object_of,
            a: s(dst)?,
            b: s(first)?,
            c: 0,
            d: 0,
            n: u32::from(at),
        }),
        Op::ArrayOf { dst, first, n } => Some(Word {
            run: array_of,
            a: s(dst)?,
            b: s(first)?,
            c: 0,
            d: 0,
            n: u32::from(n),
        }),
        Op::ArrayConst { dst, at } => num(array_const, dst, at),
        Op::Closure { dst, func } => num(closure, dst, func),
        Op::Typeof { dst, a } => three(kind_of, dst, a, 0),
        Op::InstanceOf { dst, a, b } => three(instance_of, dst, a, b),
        Op::PushScope { size } => num(push_scope, 0, size),
        Op::UndefSlots { from, n } => Some(Word {
            run: undef_slots,
            a: 0,
            b: u8::try_from(n).ok()?,
            c: 0,
            d: 0,
            n: from.into(),
        }),
        Op::Return { src } => three(give, src, 0, 0),
        Op::ReturnUndef => three(give_nothing, 0, 0, 0),
        _ => None,
    }
}

#[cfg(test)]
mod cache_tests {
    use crate::{vm::Limits, Vm};

    fn check(script: &str) {
        let mut vm = Vm::new(Limits::default());
        let result = vm.eval_script(script, "cache").expect("script");
        assert_eq!(vm.describe(result), "true");
    }

    #[test]
    fn adding_two_fields_keeps_coercions_and_accessors() {
        check(
            r#"
            function add(x) { return x.a + x.b; }
            function run() {
                const x = {a:2, b:4};
                for (let i=0; i<300; ++i) {
                    x.a = i;
                    if (add(x)!==i+4) return false;
                }
                x.a = 1;
                x.b = "a";
                if (add(x) !== "1a") return false;
                let calls=0;
                x.b = {valueOf(){++calls; return 7;}};
                if (add(x)!==8 || calls!==1) return false;
                delete x.b;
                if (!Number.isNaN(add(x))) return false;
                Object.defineProperty(x, "b", {get(){++calls; return 9;}});
                return add(x)===10 && calls===2 && add(Object.create({a:2,b:3}))===5;
            }
            run()
            "#,
        );
    }

    #[test]
    fn paired_captures_check_each_read_and_see_changed_slots() {
        check(
            r#"
            function outer(a, b) {
                function sum() {
                    let n = 0;
                    for (let i = 0; i < 5; ++i) n += (a + b) + (x + y);
                    return n;
                }
                function early() {
                    for (let i = 0; i < 4; ++i) {
                        try { sum(); return false }
                        catch (e) { if (!(e instanceof ReferenceError)) throw e }
                    }
                    return true;
                }
                if (!early()) return false;
                let x = a;
                if (!early()) return false;
                let y = b;
                const first = 10 * (a + b);
                if (sum() !== first) return false;
                ++a;
                y += 2;
                return sum() === first + 15;
            }
            outer(1, 4) && outer(8, 3)
        "#,
        );
    }

    #[test]
    fn typed_length_tracks_overrides_and_buffer_changes() {
        check(
            r#"
            function size(x) { return x.length; }
            function sum(x) {
                let s = 0;
                for (let i = 0; i < x.length; i++) s += x[i];
                return s;
            }
            const b = new ArrayBuffer(8, {maxByteLength:16});
            const x = new Uint16Array(b, 0, 4), live = new Uint16Array(b);
            x.set([1, 2, 3, 4]);
            for (let i = 0; i < 500; i++) if (size(x) !== 4 || sum(x) !== 10) throw 1;
            Object.defineProperty(x, 'length', {value:2, configurable:true});
            if (size(x) !== 2 || sum(x) !== 3) throw 2;
            delete x.length;
            const proto = Uint16Array.prototype, base = Object.getPrototypeOf(proto);
            Object.defineProperty(proto, 'length', {value:1, configurable:true});
            if (size(x) !== 1 || sum(x) !== 1) throw 3;
            delete proto.length;
            const desc = Object.getOwnPropertyDescriptor(base, 'length');
            let calls = 0;
            Object.defineProperty(base, 'length', {get(){ calls++; return 3; }});
            if (size(x) !== 3 || sum(x) !== 6 || calls !== 5) throw 4;
            Object.defineProperty(base, 'length', desc);
            b.resize(2);
            if (size(x) !== 0 || size(live) !== 1 || sum(live) !== 1) throw 5;
            b.resize(12);
            if (size(x) !== 4 || size(live) !== 6 || sum(x) !== 1) throw 6;
            b.transfer();
            size(x) === 0 && size(live) === 0 && sum(x) === 0
        "#,
        );
    }

    #[test]
    fn length_reads_follow_changed_descriptors() {
        check(
            r#"
            function find(list, value) {
                for (var j = 0; j < list.length; j++) {
                    if (list[j] === value) return j;
                }
                return -1;
            }
            let proto = {length: 2}, x = Object.create(proto);
            x[0] = 3;
            x[1] = 10;
            for (let n=0; n<500; n++) if (find(x, 10) !== 1) throw 1;
            let calls = 0;
            Object.defineProperty(proto, "length", { get(){ calls++; return 1; } });
            if (find(x, 10) !== -1 || calls !== 2) throw 2;
            Object.defineProperty(x, "length", { get(){ return 2; }, configurable: true });
            if (find(x, 10) !== 1 || calls !== 2) throw 3;
            delete x.length;
            Object.setPrototypeOf(x, {get length(){ return 1; }});
            find(x, 10) === -1 && calls === 2
        "#,
        );
    }

    #[test]
    fn misses_follow_changes_of_the_object_and_its_prototype() {
        check(
            r#"
            function read(x) { return x.optional }
            let proto = {}, a = Object.create(proto), calls = 0;
            for (let i=0; i<1000; i++) if (read(a) !== undefined) throw 1;
            proto.optional = 17;
            if (read(a) !== 17) throw 2;
            delete proto.optional;
            if (read(a) !== undefined) throw 3;
            Object.defineProperty(proto, "optional", {get(){calls++; return this.n}});
            a.n = 41;
            if (read(a) !== 41 || read(a) !== 41 || calls !== 2) throw 4;
            Object.setPrototypeOf(a, null);
            if (read(a) !== undefined) throw 5;
            a.optional = 26;
            let p = new Proxy({}, {get(){ calls++; return 7 }});
            read(a) === 26 && read(p) === 7 && read(p) === 7 && calls === 4
        "#,
        );
    }

    #[test]
    fn optional_fields_follow_shape_and_prototype_changes() {
        check(
            r#"
            function read(x) { return x.optional }
            const proto = {}, a = Object.create(proto), b = Object.create(proto);
            a.id = 3;
            b.tag = 4;
            const own = {optional: 5};
            for (let i = 0; i < 500; i++) {
                if (read(a) !== undefined || read(own) !== 5 || read(b) !== undefined) throw 1;
            }
            proto.optional = 6;
            if (read(a) !== 6 || read(b) !== 6 || read(own) !== 5) throw 2;
            delete proto.optional;
            delete own.optional;
            b.optional = 7;
            if (read(a) !== undefined || read(own) !== undefined || read(b) !== 7) throw 3;
            let calls = 0;
            Object.defineProperty(proto, 'optional', {get() { calls++; return this.id }});
            const p = new Proxy(a, { get() { calls++; return 8 } });
            for (let i = 0; i < 100; i++) {
                if (read(a) !== 3 || read(b) !== 7 || read(p) !== 8 || read(own) !== undefined) throw 4;
            }
            calls === 200
        "#,
        );
    }

    #[test]
    fn missing_methods_preserve_receivers_and_errors() {
        check(
            r#"
            function run(x) { return x.action() }
            const proto = {action() {return this.id}}, a = Object.create(proto), b = {id: 2};
            a.id = 1;
            for (let i = 0; i < 50; i++) {
                if (run(a) !== 1) throw 1;
                try { run(b); throw 2; } catch (e) { if (!(e instanceof TypeError)) throw e; }
            }
            b.action = proto.action;
            run(a) === 1 && run(b) === 2
        "#,
        );
    }

    #[test]
    fn many_shapes_keep_their_own_slots_and_methods() {
        check(
            r#"
            function read(x) { return x.n + x.f() }
            function write(x, n) { x.n = n }
            let proto = { f() { return this.n } }, objects = [];
            for (let i=0; i<300; i++) {
                let a = Object.create(proto);
                for (let j=0; j<i%8; j++) a['prefix'+j] = j;
                a['id'+i] = i;
                a.n = i;
                objects.push(a);
            }
            for (let k=0; k<10; k++) {
                proto.f = function() { return this.n + k };
                for (let i=0; i<objects.length; i++) {
                    write(objects[i], k+i);
                    if (read(objects[i]) !== 3*k+2*i) throw 1;
                }
            }
            true
        "#,
        );
    }

    #[test]
    fn predicates_preserve_revocation_non_numbers_and_replacement() {
        check(
            r#"
            function array(v) { return Array.isArray(v) }
            function finite(v) { return Number.isFinite(v) }
            function nan(v) { return Number.isNaN(v) }
            for (let i=0; i<1000; i++)
                if (!array([]) || array(i) || !finite(i) || !nan(NaN)) throw 1;
            const p = Proxy.revocable([], {});
            if (!array(p.proxy)) throw 2;
            p.revoke();
            let revoked = false;
            try { array(p.proxy) } catch (e) { revoked = e instanceof TypeError }
            const o = { valueOf() { throw 3 } };
            if (finite(o) || nan(o) || finite("1") || finite(Infinity) || nan(1n)) throw 4;
            Array.isArray = () => 2; Number.isFinite = () => 3; Number.isNaN = () => 4;
            revoked && array([]) === 2 && finite(0) === 3 && nan(0) === 4
        "#,
        );
    }
}
