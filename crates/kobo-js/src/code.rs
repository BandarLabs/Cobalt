//! Register code: what the compiler writes and the interpreter runs.
//!
//! Every function has a window of numbered registers holding its parameters,
//! those of its variables no inner function uses, and intermediate results.
//! One instruction names up to three of them, which takes far fewer steps
//! than pushing and popping. Comparisons that decide a jump are one step with
//! it: the instruction after a `Test...` is always a [`Op::Jump`] that is
//! read together with it.

use crate::ast::{DeclKind, FuncInfo};
use crate::atom::Atom;
use crate::heap::Marker;
use crate::realm::RealmId;
use crate::shape::ShapeId;
use crate::value::{Obj, Value};
use std::cell::Cell;
use std::rc::Rc;

/// A register, counted from the function's base.
pub type R = u16;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Op {
    Nop,
    Move {
        dst: R,
        src: R,
    },
    Int {
        dst: R,
        n: i32,
    },
    Const {
        dst: R,
        at: u32,
    },
    Str {
        dst: R,
        atom: Atom,
    },
    BigInt {
        dst: R,
        at: R,
    },
    Undef {
        dst: R,
    },
    Null {
        dst: R,
    },
    Bool {
        dst: R,
        b: bool,
    },
    Empty {
        dst: R,
    },
    /// `undefined` into `n` registers.
    Undefs {
        dst: R,
        n: R,
    },

    // Arithmetic.
    Add {
        dst: R,
        a: R,
        b: R,
    },
    Sub {
        dst: R,
        a: R,
        b: R,
    },
    Mul {
        dst: R,
        a: R,
        b: R,
    },
    Div {
        dst: R,
        a: R,
        b: R,
    },
    Mod {
        dst: R,
        a: R,
        b: R,
    },
    Exp {
        dst: R,
        a: R,
        b: R,
    },
    BitAnd {
        dst: R,
        a: R,
        b: R,
    },
    BitOr {
        dst: R,
        a: R,
        b: R,
    },
    BitXor {
        dst: R,
        a: R,
        b: R,
    },
    Shl {
        dst: R,
        a: R,
        b: R,
    },
    Shr {
        dst: R,
        a: R,
        b: R,
    },
    UShr {
        dst: R,
        a: R,
        b: R,
    },
    AddI {
        dst: R,
        a: R,
        n: i16,
    },
    SubI {
        dst: R,
        a: R,
        n: i16,
    },
    MulI {
        dst: R,
        a: R,
        n: i16,
    },
    BitAndI {
        dst: R,
        a: R,
        n: i16,
    },
    BitOrI {
        dst: R,
        a: R,
        n: i16,
    },
    ShlI {
        dst: R,
        a: R,
        n: i16,
    },
    ShrI {
        dst: R,
        a: R,
        n: i16,
    },
    UShrI {
        dst: R,
        a: R,
        n: i16,
    },
    /// `++` and `--` on a register: `ToNumeric`, then plus `n`.
    Inc {
        dst: R,
        a: R,
        n: i16,
    },
    Neg {
        dst: R,
        a: R,
    },
    Plus {
        dst: R,
        a: R,
    },
    ToNumeric {
        dst: R,
        a: R,
    },
    BitNot {
        dst: R,
        a: R,
    },
    Not {
        dst: R,
        a: R,
    },
    Typeof {
        dst: R,
        a: R,
    },
    ToStr {
        dst: R,
        a: R,
    },
    ToKey {
        dst: R,
        a: R,
    },

    // Comparisons giving a value.
    Eq {
        dst: R,
        a: R,
        b: R,
    },
    Ne {
        dst: R,
        a: R,
        b: R,
    },
    StrictEq {
        dst: R,
        a: R,
        b: R,
    },
    StrictNe {
        dst: R,
        a: R,
        b: R,
    },
    Lt {
        dst: R,
        a: R,
        b: R,
    },
    Le {
        dst: R,
        a: R,
        b: R,
    },
    Gt {
        dst: R,
        a: R,
        b: R,
    },
    Ge {
        dst: R,
        a: R,
        b: R,
    },
    In {
        dst: R,
        a: R,
        b: R,
    },
    InstanceOf {
        dst: R,
        a: R,
        b: R,
    },

    // Jumps. Until the function is finished, `to` is a label.
    Jump {
        to: u32,
    },
    /// Goes when the value's truth is `want`.
    JumpIf {
        want: bool,
        a: R,
        to: u32,
    },
    /// Goes when the value is (or is not) undefined or null.
    JumpNullish {
        want: bool,
        a: R,
        to: u32,
    },
    JumpUndef {
        want: bool,
        a: R,
        to: u32,
    },
    /// The jump after this is taken when the comparison comes out as `want`.
    TestLt {
        want: bool,
        a: R,
        b: R,
    },
    TestLe {
        want: bool,
        a: R,
        b: R,
    },
    TestGt {
        want: bool,
        a: R,
        b: R,
    },
    TestGe {
        want: bool,
        a: R,
        b: R,
    },
    TestEq {
        want: bool,
        a: R,
        b: R,
    },
    TestStrictEq {
        want: bool,
        a: R,
        b: R,
    },
    TestLtI {
        want: bool,
        a: R,
        n: i16,
    },
    TestLeI {
        want: bool,
        a: R,
        n: i16,
    },
    TestGtI {
        want: bool,
        a: R,
        n: i16,
    },
    TestGeI {
        want: bool,
        a: R,
        n: i16,
    },
    TestStrictEqI {
        want: bool,
        a: R,
        n: i16,
    },
    /// The turn of a loop: goes back, and gives the engine a chance to
    /// collect or stop.
    Loop {
        to: u32,
    },
    /// `a` is a whole number: goes to `tables[at]`'s entry for it.
    Switch {
        a: R,
        at: R,
    },

    // Variables kept in scopes: `depth` scopes out.
    GetVar {
        dst: R,
        depth: R,
        slot: R,
    },
    /// Fails when the variable has no value yet.
    GetVarCheck {
        dst: R,
        depth: R,
        slot: R,
    },
    PutVar {
        src: R,
        depth: R,
        slot: R,
    },
    PutVarCheck {
        src: R,
        depth: R,
        slot: R,
    },
    GetImport {
        dst: R,
        depth: R,
        slot: R,
    },
    /// Fails when the register is empty. `site` names the variable.
    Check {
        a: R,
        site: R,
    },
    CheckThis {
        a: R,
    },
    /// Always fails: `why` is 0 for use before declaration, 1 for assigning
    /// to a constant, 2 for `super()` called twice, 3 for a bad assignment target.
    Fail {
        why: R,
        site: R,
    },
    /// A new scope with `size` slots becomes the current one.
    PushScope {
        size: u32,
    },
    PopScope,
    /// `undefined` into `n` slots of the current scope.
    UndefSlots {
        from: R,
        n: R,
    },
    /// Makes the arguments object of a function that has them only kept.
    ListArgs {
        list: R,
    },
    /// `arguments.length`
    ArgsLength {
        dst: R,
        list: R,
    },
    /// `arguments[key]`
    ArgsElem {
        dst: R,
        list: R,
        key: R,
    },
    /// `f.apply(x, arguments)`: what `apply` turns out to be, `f` and `x` are
    /// from `at`, with a place for the list after them.
    CallForward {
        dst: R,
        at: R,
        list: R,
    },
    /// Ties a sloppy function's arguments object to the scope `depth` out,
    /// which holds the parameters by now.
    LinkArgs {
        obj: R,
        depth: R,
    },
    /// Replaces the current scope by a copy: a new turn of a loop.
    CopyScope,
    SaveScope {
        dst: R,
    },
    LoadScope {
        src: R,
    },
    /// Scope with an object behind it (`with`, or a home for `eval`'s variables).
    PushWith {
        obj: R,
    },
    /// When the object behind the scope `depth` out has the name, puts that
    /// object in `dst`; otherwise takes the jump after this.
    FindIn {
        dst: R,
        depth: R,
        site: R,
    },

    GetGlobal {
        dst: R,
        site: R,
    },
    /// Undefined when there is no such name.
    TypeofGlobal {
        dst: R,
        site: R,
    },
    PutGlobal {
        src: R,
        site: R,
    },
    /// First value of a global `let`, `const` or `class`.
    InitGlobal {
        src: R,
        site: R,
    },
    /// Value of a function declared at the top of a script.
    GlobalFunc {
        src: R,
        site: R,
    },
    /// Notes in `dst` whether the global name exists, for strict assignment.
    HasGlobal {
        dst: R,
        site: R,
    },
    /// Assignment to a name that `HasGlobal` looked for before the value was
    /// worked out.
    PutGlobalIf {
        src: R,
        site: R,
        found: R,
    },

    // Properties.
    GetField {
        dst: R,
        obj: R,
        site: R,
    },
    PutField {
        obj: R,
        src: R,
        site: R,
    },
    GetLength {
        dst: R,
        obj: R,
        site: R,
    },
    GetElem {
        dst: R,
        obj: R,
        key: R,
    },
    /// Reads `obj[key]` into `dst` for `obj[key] += x`, and leaves the key in
    /// `dst + 1` in a form that writing need not work out again.
    GetElemOnce {
        dst: R,
        obj: R,
        key: R,
    },
    /// Reads a name from an object `FindIn` found it in, and writes it.
    GetWith {
        dst: R,
        obj: R,
        site: R,
    },
    PutWith {
        obj: R,
        src: R,
        site: R,
    },
    PutElem {
        obj: R,
        key: R,
        src: R,
    },
    /// Method and `this` into `dst` and `dst + 1`.
    GetMethod {
        dst: R,
        obj: R,
        site: R,
    },
    GetElemMethod {
        dst: R,
        obj: R,
        key: R,
    },
    DeleteField {
        dst: R,
        obj: R,
        site: R,
    },
    DeleteElem {
        dst: R,
        obj: R,
        key: R,
    },
    DeleteName {
        dst: R,
        site: R,
    },
    /// Puts the prototype of the home object after `base` in its place.
    SuperBase {
        base: R,
    },
    /// The class above the one whose prototype object `home` is.
    SuperParent {
        dst: R,
        home: R,
    },
    /// `base` holds this, what [`Op::SuperBase`] found, key.
    GetSuper {
        dst: R,
        base: R,
    },
    PutSuper {
        base: R,
        src: R,
    },
    GetPrivate {
        dst: R,
        obj: R,
        name: R,
    },
    PutPrivate {
        obj: R,
        name: R,
        src: R,
    },
    HasPrivate {
        dst: R,
        obj: R,
        name: R,
    },

    // Making things.
    NewObject {
        dst: R,
    },
    /// Values in registers from `first`, keys in `literals[at]`.
    ObjectOf {
        dst: R,
        first: R,
        at: R,
    },
    InitField {
        obj: R,
        src: R,
        site: R,
    },
    InitElem {
        obj: R,
        key: R,
        src: R,
    },
    /// A method or accessor: `what` is 0 method, 1 getter, 2 setter, plus 4
    /// when it is enumerable (object literals).
    InitMethod {
        what: u8,
        obj: R,
        key: R,
        func: R,
    },
    SetProto {
        obj: R,
        src: R,
    },
    /// Copies enumerable properties. The keys to leave out are the `n`
    /// registers after `src`.
    CopyProps {
        obj: R,
        src: R,
        n: R,
    },
    ArrayOf {
        dst: R,
        first: R,
        n: R,
    },
    ArrayConst {
        dst: R,
        at: u32,
    },
    ArrayPush {
        arr: R,
        src: R,
    },
    ArrayHole {
        arr: R,
    },
    ArraySpread {
        arr: R,
        src: R,
    },
    Regex {
        dst: R,
        at: R,
    },
    TemplateObject {
        dst: R,
        at: R,
    },
    /// Joins `n` registers, which are strings or become strings.
    Concat {
        dst: R,
        first: R,
        n: R,
    },
    Closure {
        dst: R,
        func: u32,
    },
    /// Gives a function without a name the name in a register. `what`: 0
    /// plain, 1 `get `, 2 `set `.
    NameFunc {
        func: R,
        key: R,
        what: R,
    },
    /// Heritage in `dst` (when the class has one): leaves the constructor in
    /// `dst` and the prototype in `dst + 1`.
    Class {
        heritage: bool,
        dst: R,
        func: u32,
    },
    /// The object `super` is looked up from, for a function that is not made
    /// a method by `InitMethod`.
    SetHome {
        func: R,
        home: R,
    },
    /// Gives the class the function that initialises instances.
    ClassFields {
        class: R,
        func: R,
    },
    /// A new private name with the text of the site.
    PrivateName {
        dst: R,
        site: R,
    },
    /// `kind` as in `InitMethod`. Adds to an instance or class.
    AddPrivate {
        kind: u8,
        obj: R,
        name: R,
        src: R,
    },
    /// See [`Step`](crate::decorators::Step).
    Decorate {
        step: crate::decorators::Step,
        rec: R,
        at: R,
        n: R,
    },
    /// Field with a computed or plain key, defined rather than assigned.
    DefineField {
        obj: R,
        key: R,
        src: R,
    },

    // Calls. The function, `this` and the arguments sit side by side from `at`.
    Call {
        dst: R,
        at: R,
        argc: R,
    },
    /// A call whose result is returned as it is, in strict code: the callee
    /// takes the place of the function.
    TailCall {
        dst: R,
        at: R,
        argc: R,
    },
    /// The arguments are in the array in `at + 2`.
    CallArray {
        dst: R,
        at: R,
    },
    /// Perhaps a direct `eval`: `scopes[scope]` tells what it sees. Followed
    /// by nothing; `argc` is in the register count of the scope entry.
    CallEval {
        dst: R,
        at: R,
        scope: R,
    },
    New {
        dst: R,
        at: R,
        argc: R,
    },
    NewArray {
        dst: R,
        at: R,
    },
    /// `at` holds the class above, new.target, then an array of arguments.
    SuperCall {
        dst: R,
        at: R,
    },
    /// The same with `argc` arguments, side by side after `new.target`.
    SuperNew {
        dst: R,
        at: R,
        argc: R,
    },
    /// The same with the arguments this function was called with, which are
    /// still where they were unless `list` holds them.
    SuperForward {
        dst: R,
        at: R,
        list: R,
    },
    /// Runs the instance's field initialisers after `super()`.
    InitFields {
        this: R,
        home: R,
    },
    Return {
        src: R,
    },
    /// What a derived constructor gives back: `src` when it is an object, its
    /// `this` when `src` is undefined; an error otherwise. Left in `src`.
    DerivedReturn {
        src: R,
        this: R,
    },
    ReturnUndef,
    ImportCall {
        phase: crate::ast::Phase,
        dst: R,
        spec: R,
        options: R,
    },
    ImportMeta {
        dst: R,
    },

    // The function's own things.
    This {
        dst: R,
    },
    Callee {
        dst: R,
    },
    Home {
        dst: R,
    },
    NewTarget {
        dst: R,
    },

    // Exceptions.
    Throw {
        src: R,
    },
    /// Puts an instance check in front of `throw`: fails with "not iterable"
    /// or the like. `why` selects the message.
    RequireObject {
        a: R,
        why: R,
    },
    /// Destructuring undefined or null fails.
    RequireCoercible {
        a: R,
    },

    // Iterating: `rec` and `rec + 1` hold the iterator and its `next`.
    IterOpen {
        is_async: bool,
        rec: R,
        src: R,
    },
    /// Part of a native loop, see `builtins::round`: gets the next call ready,
    /// which is the second instruction, or goes to the fourth at the end.
    Round,
    /// Next value into `dst`, or the jump after this at the end.
    IterNext {
        dst: R,
        rec: R,
    },
    /// For asynchronous iterators: calls `next`; the result is awaited.
    IterCall {
        dst: R,
        rec: R,
    },
    /// Takes apart an awaited result, or the jump after this at the end.
    IterValue {
        dst: R,
        rec: R,
        res: R,
    },
    /// Everything left, as an array.
    IterRest {
        dst: R,
        rec: R,
    },
    /// Leaving early without an error.
    IterClose {
        rec: R,
    },
    /// Leaving early because of an error: what closing throws is dropped.
    IterAbort {
        rec: R,
    },
    /// For asynchronous iterators: calls `return` and leaves in `dst` what to
    /// await (undefined when there is no such method: `dst + 1` is false then).
    IterReturn {
        quiet: bool,
        dst: R,
        rec: R,
    },
    ForInOpen {
        dst: R,
        src: R,
    },
    ForInNext {
        dst: R,
        it: R,
    },

    // Generators and asynchronous functions.
    /// Creates the generator object and returns it to the caller.
    Start,
    /// Gives `src` to the caller. When resumed with a value it lands in `dst`;
    /// a `return` lands there too and takes the jump after this.
    Yield {
        dst: R,
        src: R,
    },
    Await {
        dst: R,
        src: R,
    },
    /// One step of `yield*`: calls the inner iterator the way the outer one
    /// was resumed. `rec`: iterator, next, received value, how, result.
    Delegate {
        rec: R,
    },
    /// Looks at the inner result in `rec + 4`. Done: its value goes to
    /// `rec + 2` and the jump after this is taken.
    DelegateDone {
        rec: R,
    },
    /// Yields the inner result as it is; afterwards value and manner are in
    /// `rec + 2` and `rec + 3`.
    YieldFrom {
        rec: R,
    },

    // `using`.
    NewDispose {
        dst: R,
        is_async: bool,
    },
    AddDispose {
        is_async: bool,
        stack: R,
        src: R,
    },
    /// Runs disposers. `state`: 0 normal, 1 with an error in `err`.
    Dispose {
        stack: R,
        state: R,
        err: R,
    },
    /// Another error while disposing: it becomes the error, wrapped around
    /// the one there was.
    Suppress {
        state: R,
        err: R,
        src: R,
    },
    /// For asynchronous stacks: the next thing to await into `dst`, or the
    /// jump after this when all is done.
    DisposeNext {
        dst: R,
        stack: R,
        state: R,
    },

    /// `debugger`: nothing.
    Debugger,
}

/// What a place in the program remembers about the last object it saw.
#[derive(Clone, Copy)]
pub struct Cache {
    pub shape: ShapeId,
    /// Whose slot it is: [`u32::MAX`] for the object itself, else a
    /// prototype's number. For an assignment that adds a key, the new shape.
    pub holder: u32,
    pub slot: u32,
    pub epoch: u32,
}
pub const OWN: u32 = u32::MAX;
/// In `slot`: the slot holds an accessor.
pub const GETTER: u32 = 1 << 31;
/// In `slot`: the assignment adds the key; `holder` is the new shape.
pub const ADDS: u32 = 1 << 30;
/// In `slot`: the key is nowhere to be found.
pub const MISSING: u32 = 1 << 29;
/// In `holder`: the name is a global `let`, `const` or class in `slot`.
pub const LEXICAL: u32 = u32::MAX - 1;
/// In `holder`: the object itself has an accessor in `slot`.
pub const SELF: u32 = u32::MAX - 2;
impl Cache {
    pub const EMPTY: Cache = Cache {
        shape: ShapeId::NONE,
        holder: OWN,
        slot: 0,
        epoch: 0,
    };
}

/// A place that uses a name: the name, and what it remembers.
pub struct Site {
    pub key: Atom,
    pub cache: Cell<Cache>,
    /// Where in `Vm::targets` the quick form keeps what it has found.
    pub(crate) targets: Cell<u32>,
}

pub struct Literal {
    pub keys: Vec<Atom>,
    pub shape: Cell<ShapeId>,
}

/// An error between `from` and `to` goes to `target` with the value in `reg`.
#[derive(Clone, Copy, Debug)]
pub struct Handler {
    pub from: u32,
    pub to: u32,
    pub target: u32,
    pub reg: R,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArgsObject {
    None,
    /// An ordinary list, in strict code or with elaborate parameters.
    Plain(R),
    /// Linked to the parameters, which are in slots of the function's scope.
    Mapped(R),
    /// As `Plain`, but most such functions only pass their arguments on or
    /// look at some of them, so it is not made before something else is done
    /// with it. Until then the register is empty, and the arguments stay
    /// where the caller put them, with the function's registers after them.
    Kept(R),
}

pub struct EvalSite {
    pub scope: Rc<StaticEnv>,
    pub argc: R,
    pub strict: bool,
    pub in_function: bool,
    pub in_method: bool,
    pub in_derived_constructor: bool,
    pub in_class_field: bool,
    /// There is no heap scope around the call at all.
    pub bare: bool,
    /// The function returns what this gives, so a function of the script's own
    /// that goes by the name `eval` takes over its frame.
    pub tail: bool,
}

/// What few functions have.
#[derive(Default)]
pub struct Rare {
    pub arrays: Vec<Vec<Value>>,
    pub regexes: Vec<(Atom, Atom)>,
    /// The digits of each big integer, and its value once it has been needed.
    pub bigs: Vec<(Atom, Cell<Value>)>,
    /// Cooked and raw strings of each tagged template, and the array made of
    /// them once it has been needed.
    pub templates: Vec<(Vec<(Atom, Atom)>, Cell<Value>)>,
    /// Jump tables: lowest case, targets, default.
    pub tables: Vec<(i32, Vec<u32>, u32)>,
    pub handlers: Vec<Handler>,
    pub evals: Vec<EvalSite>,
    /// The parameter slots `ArgsObject::Mapped` links to, by argument.
    pub mapped: Vec<Option<u32>>,
    /// Classes in code that is not strict: from the instruction before the
    /// first of each to its last.
    pub strict: Vec<(u32, u32)>,
}
impl Rare {
    fn is_empty(&self) -> bool {
        self.arrays.is_empty()
            && self.regexes.is_empty()
            && self.bigs.is_empty()
            && self.templates.is_empty()
            && self.tables.is_empty()
            && self.handlers.is_empty()
            && self.evals.is_empty()
            && self.mapped.is_empty()
            && self.strict.is_empty()
    }
}

/// Which instruction comes from where in the source: pairs of both, each as
/// the distance from the pair before, in as few bytes as those take. Only
/// errors ask, and they can afford to read from the start.
pub struct Lines(Box<[u8]>);
impl Lines {
    pub fn new(all: &[(u32, u32)]) -> Lines {
        let mut out = Vec::with_capacity(all.len() * 3);
        let mut put = |mut n: u32| {
            while n > 0x7f {
                out.push(n as u8 | 0x80);
                n >>= 7;
            }
            out.push(n as u8);
        };
        let mut last = (0, 0);
        for &(pc, at) in all {
            put(pc.wrapping_sub(last.0));
            // The sign goes to the low end, so that short ways back are short.
            let by = at.wrapping_sub(last.1) as i32;
            put((by << 1 ^ by >> 31) as u32);
            last = (pc, at);
        }
        Lines(out.into())
    }
    /// The source offset of an instruction.
    pub fn find(&self, pc: u32) -> u32 {
        let mut bytes = self.0.iter();
        let mut next = || {
            let (mut n, mut shift) = (0, 0);
            loop {
                let b = u32::from(*bytes.next()?);
                n |= (b & 0x7f) << shift;
                shift += 7;
                if b & 0x80 == 0 {
                    return Some(n);
                }
            }
        };
        let (mut at_pc, mut at) = (0u32, 0u32);
        while let (Some(by), Some(way)) = (next(), next()) {
            at_pc = at_pc.wrapping_add(by);
            if at_pc > pc {
                break;
            }
            at = at.wrapping_add(way >> 1 ^ (way & 1).wrapping_neg());
        }
        at
    }
}

pub struct Code {
    pub ops: Box<[Op]>,
    pub(crate) head: crate::fast::Head,
    pub sites: Box<[Site]>,
    pub consts: Box<[Value]>,
    pub literals: Box<[Literal]>,
    pub lines: Lines,
    pub(crate) rare: Option<Box<Rare>>,
    pub regs: u16,
    /// Parameters that arrive in registers 0 and up.
    pub params: u16,
    pub args_object: ArgsObject,
    /// Register for the rest parameter's array, and the first argument in it.
    pub rest: Option<(R, u16)>,
    pub strict: bool,
    pub is_async: bool,
    pub is_generator: bool,
    pub func: u32,
    /// Neither a rest parameter, an arguments object nor a promise: a call
    /// has nothing to do besides making the frame.
    pub simple: bool,
    /// Only `new` may call it.
    pub is_class: bool,
    /// For `new`: what the last object it made looked like.
    pub made: Cell<Made>,
    /// The shape of its arguments objects, once it has made one.
    pub args_shape: Cell<ShapeId>,
    /// The functions right inside, in the order they were met.
    pub inner: Box<[u32]>,
    /// Can be compiled once more from its text.
    pub again: bool,
}

/// The shape of a constructor, the slot of its `prototype`, what was there,
/// and the shape objects made from it start with.
#[derive(Clone, Copy)]
pub struct Made {
    pub shape: ShapeId,
    pub slot: u32,
    pub proto: Obj,
    pub start: ShapeId,
    /// Which slot of the constructor has the function that gives a new object
    /// its fields, or [`NO_FIELDS`].
    pub fields: u32,
}
pub const NO_FIELDS: u32 = u32::MAX;
impl Made {
    pub const NOTHING: Made = Made {
        shape: ShapeId::NONE,
        slot: 0,
        proto: Obj::NONE,
        start: ShapeId::NONE,
        fields: NO_FIELDS,
    };
}

impl Code {
    /// Roughly how many bytes it takes.
    pub fn bytes(&self) -> usize {
        std::mem::size_of::<Code>()
            + std::mem::size_of_val(&*self.ops)
            + std::mem::size_of_val(&*self.sites)
            + std::mem::size_of_val(&*self.consts)
            + std::mem::size_of_val(&*self.literals)
    }
    pub fn trace(&self, m: &mut Marker) {
        m.values(&self.consts);
        let Some(rare) = &self.rare else {
            return;
        };
        for a in &rare.arrays {
            m.values(a);
        }
        for t in &rare.templates {
            m.value(t.1.get());
        }
        for b in &rare.bigs {
            m.value(b.1.get());
        }
    }
    pub fn set_rare(&mut self, rare: Rare) {
        self.rare = (!rare.is_empty()).then(|| Box::new(rare));
    }
    /// Whether nobody would notice if it were compiled anew for the next call.
    pub(crate) fn can_go(&self) -> bool {
        // A tagged template gives the same object each time, and what waits in
        // the middle of a function goes on in the same code.
        let is_kept = |r: &Rare| !r.templates.is_empty() || !r.evals.is_empty();
        self.again
            && !self.is_generator
            && !self.is_async
            && !self.head.is_inlined()
            && !self.rare.as_deref().is_some_and(is_kept)
    }
    /// For instructions that name something in there.
    #[inline]
    pub fn rare(&self) -> &Rare {
        match &self.rare {
            Some(rare) => rare,
            None => unreachable!("nothing names what is not there"),
        }
    }
    pub fn handlers(&self) -> &[Handler] {
        self.rare.as_ref().map_or(&[], |r| &r.handlers)
    }
    pub fn mapped(&self) -> &[Option<u32>] {
        self.rare.as_ref().map_or(&[], |r| &r.mapped)
    }
    /// Whether the instruction before `pc` is strict code. All of a class is,
    /// its `extends` and the names of its members too.
    #[inline]
    pub fn strict_at(&self, pc: usize) -> bool {
        self.strict
            || self.rare.as_ref().is_some_and(|r| {
                let at = pc as u32;
                r.strict.iter().any(|&(from, to)| from < at && at <= to)
            })
    }
    pub fn position(&self, pc: u32) -> u32 {
        self.lines.find(pc)
    }
}

/// Where the names of the code around a function are at run time: one entry
/// for each scope the running program has pushed, innermost first.
pub struct StaticEnv {
    pub parent: Option<Rc<StaticEnv>>,
    pub kind: StaticKind,
}
pub enum StaticKind {
    Slots(StaticSlots),
    /// The object is in slot 0. Every name may be in it.
    With,
    /// Like `With`, for the variables a direct `eval` adds to a function.
    EvalVars {
        /// The scope is that of a function's parameters, where `arguments`
        /// is taken already.
        params: bool,
    },
}
#[derive(Default)]
pub struct StaticSlots {
    pub names: Vec<StaticVar>,
    pub index: crate::shape::QuickMap<Atom, u32>,
}
#[derive(Clone, Copy, Debug)]
pub struct StaticVar {
    pub name: Atom,
    pub slot: u32,
    pub kind: DeclKind,
}
impl StaticSlots {
    pub fn push(&mut self, v: StaticVar) {
        self.index.insert(v.name, self.names.len() as u32);
        self.names.push(v);
    }
    pub fn find(&self, name: Atom) -> Option<StaticVar> {
        self.index.get(&name).map(|&i| self.names[i as usize])
    }
}

/// A source text and its name, kept as long as any of its functions.
pub struct Source {
    pub name: String,
    /// UTF-8, or with lone surrogates written the same way.
    pub text: Box<[u8]>,
    /// The module it is, for `import.meta` and relative imports.
    pub module: Option<u32>,
    /// For text a script made up: the name of the script, which its imports
    /// are resolved against.
    pub from: Option<Rc<str>>,
    /// Lines and columns before its start, for text that is part of a file.
    pub start: (u32, u32),
    /// Where the lines after the first one begin, once somebody asked. Scripts
    /// that make many errors ask for each.
    pub lines: std::cell::OnceCell<Vec<u32>>,
}
impl Source {
    /// The name imports are resolved against.
    pub fn referrer(&self) -> &str {
        self.from.as_deref().unwrap_or(&self.name)
    }
    /// Line and column of an offset, both from 1.
    pub fn line(&self, at: u32) -> (usize, usize) {
        let (line, column) = self.line_within(at);
        let shift = if line == 1 { self.start.1 as usize } else { 0 };
        (line + self.start.0 as usize, column + shift)
    }
    fn line_within(&self, at: u32) -> (usize, usize) {
        let at = (at as usize).min(self.text.len());
        let lines = self.lines.get_or_init(|| {
            let ends = self.text.iter().enumerate().filter(|t| *t.1 == b'\n');
            ends.map(|(i, _)| i as u32 + 1).collect()
        });
        let line = lines.partition_point(|&start| start as usize <= at);
        let start = line.checked_sub(1).map_or(0, |i| lines[i] as usize);
        (line + 1, at - start + 1)
    }
}

/// A function as written, before and after it is compiled. Closures refer to
/// it by its place in `Vm::funcs`.
pub struct FuncTemplate {
    pub info: Rc<FuncInfo>,
    pub source: Rc<Source>,
    /// Its own name, or the one it got from where it stands.
    pub name: Atom,
    pub outer: Option<Rc<StaticEnv>>,
    pub code: Option<Rc<Code>>,
    /// What `toString` shows: the function, or the whole class.
    pub text_start: u32,
    pub text_end: u32,
    /// A class constructor whose instances have fields or private methods.
    pub has_fields: bool,
    /// What an `eval` in the code around it may use, for an arrow function,
    /// which sees the same when it is compiled later.
    pub eval_flags: (bool, bool, bool, bool),
    /// Text for `toString` when it is not part of the source.
    pub shown: Option<Rc<[u8]>>,
    /// The realm whose code it is; [`FuncTemplate::GONE`] for a free place.
    pub realm: RealmId,
}
impl FuncTemplate {
    pub const GONE: RealmId = RealmId::MAX;
    /// For what belongs to the engine and not to a realm.
    pub const OWN: RealmId = RealmId::MAX - 1;
    /// Lets go of the code of a realm that is gone.
    pub fn forget(&mut self, nothing: &Rc<Source>) {
        self.source = Rc::clone(nothing);
        self.outer = None;
        self.code = None;
        self.shown = None;
        self.realm = FuncTemplate::GONE;
    }
    /// Roughly how many bytes it takes. The text of a script counts for the
    /// function that is all of it.
    pub fn bytes(&self) -> usize {
        if self.realm == FuncTemplate::GONE {
            return 0;
        }
        let all = self.source.text.len();
        let text = if self.text_end as usize - self.text_start as usize == all {
            all
        } else {
            0
        };
        let code = self.code.as_ref().map_or(0, |c| c.bytes());
        std::mem::size_of::<FuncTemplate>() + 200 + text + code
    }
    pub fn trace(&self, m: &mut Marker) {
        if let Some(code) = &self.code {
            code.trace(m);
        }
    }
    /// Forgets shape numbers, which the collector is about to give away again.
    pub fn forget_shapes(&self) {
        if let Some(code) = &self.code {
            code.made.set(Made::NOTHING);
            code.args_shape.set(ShapeId::NONE);
            for s in &code.sites {
                s.cache.set(Cache::EMPTY);
                s.targets.set(u32::MAX);
            }
            for l in &code.literals {
                l.shape.set(ShapeId::NONE);
            }
            crate::fast::forget(code);
        }
    }
}
