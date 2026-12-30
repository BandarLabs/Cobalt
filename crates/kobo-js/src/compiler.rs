//! From a function's tree to register code.
//!
//! One function is compiled at a time, in one walk over its tree. A variable
//! that only its own function uses is a register, and reading it costs
//! nothing; one that an inner function (or a direct `eval`) can reach lives
//! in a slot of a scope on the heap. The parser has already worked out which
//! is which.
//!
//! An expression is compiled either into a register the caller names, or
//! "anywhere", which for a local variable is the variable's own register.

use crate::ast::*;
use crate::atom::Atom;
use crate::code::*;
use crate::decorators::{element_word, ElementKind, Step};
use crate::room::Room;
use crate::shape::{QuickMap, ShapeId};
use crate::value::Value;
use crate::vm::Vm;
use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;

/// A function that needs more than the instruction format allows.
pub struct TooBig;
type Done<T> = Result<T, TooBig>;

type Label = u32;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Loc {
    Reg(R),
    Slot(u32),
}
#[derive(Clone, Copy, Debug)]
struct Var {
    loc: Loc,
    kind: DeclKind,
    ready: u32,
}
struct Ctx {
    kind: ScopeKind,
    vars: Vec<(Atom, Var)>,
    index: QuickMap<Atom, u32>,
    /// A scope on the heap goes with it.
    env: bool,
    /// The heap scopes from here outwards.
    chain: Option<Rc<StaticEnv>>,
    /// The names exist but none has a value (the right side of `for ... of`).
    dead: bool,
}
impl Ctx {
    fn find(&self, name: Atom) -> Option<Var> {
        if self.vars.len() > 8 {
            return self.index.get(&name).map(|&i| self.vars[i as usize].1);
        }
        self.vars.iter().rev().find(|v| v.0 == name).map(|v| v.1)
    }
    /// The variable has its value from here on, whatever its place says.
    fn make_ready(&mut self, name: Atom) {
        if let Some(&i) = self.index.get(&name) {
            self.vars[i as usize].1.ready = 0;
        }
    }
    fn push(&mut self, name: Atom, var: Var) {
        self.index.insert(name, self.vars.len() as u32);
        self.vars.push((name, var));
    }
}

#[derive(Clone, Copy, Debug)]
enum Found {
    Reg {
        r: R,
        kind: DeclKind,
    },
    Slot {
        depth: u16,
        slot: u16,
        kind: DeclKind,
        check: bool,
    },
    /// Looked at before it has a value, for certain.
    TooEarly,
    Global,
}

/// Something that can be assigned to, its parts already worked out.
#[derive(Clone, Copy)]
enum Ref {
    /// `found` holds the `with` object that has the name, or undefined.
    Name {
        name: Atom,
        dynamic: Option<R>,
        global: Option<R>,
    },
    Member {
        obj: R,
        prop: Atom,
    },
    Index {
        obj: R,
        key: R,
    },
    Private {
        obj: R,
        name: R,
    },
    Super {
        base: R,
    },
    Pattern(NodeId),
    Bad,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Mode {
    /// First value of a `let`, `const`, parameter or class.
    Init,
    /// Assignment, or a `var` with a value.
    Assign,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Exit {
    To(Label),
    /// The value is in the register.
    Return(R),
}

enum Ctl {
    /// Somewhere `break` or `continue` can go.
    Target {
        names: Vec<Atom>,
        label: Label,
        is_continue: bool,
        plain: bool,
    },
    /// A heap scope to leave.
    Scope,
    /// Code protected by a handler.
    Region(u32),
    /// An iterator to close.
    Iter { rec: R, is_async: bool },
    /// A `finally` to go through.
    Finally {
        entry: Label,
        kind: R,
        value: R,
        exits: Vec<Exit>,
    },
}

struct State {
    ops: Vec<Op>,
    /// Whether this is the constructor of a class that gives its objects
    /// nothing by itself, so that `super()` has nothing to do after it.
    bare: bool,
    /// See [`Code::inner`], and the same from the last time it was compiled.
    inner: Vec<u32>,
    known: Option<Box<[u32]>>,
    lines: Vec<(u32, u32)>,
    last_pos: u32,
    sites: Vec<Site>,
    consts: Vec<Value>,
    literals: Vec<Literal>,
    arrays: Vec<Vec<Value>>,
    regexes: Vec<(Atom, Atom)>,
    bigs: Vec<(Atom, Cell<Value>)>,
    templates: Vec<(Vec<(Atom, Atom)>, Cell<Value>)>,
    tables: Vec<(i32, Vec<u32>, u32)>,
    handlers: Vec<Handler>,
    evals: Vec<EvalSite>,
    labels: Vec<u32>,
    next: u32,
    most: u32,
    scopes: Vec<Ctx>,
    ctl: Vec<Ctl>,
    opt_ends: Vec<Label>,
    outer: Option<Rc<StaticEnv>>,
    kind: FuncKind,
    strict: bool,
    is_async: bool,
    is_generator: bool,
    /// Where the value of a script or eval gathers.
    completion: Option<R>,
    /// The register of an arguments object that is only made when needed.
    kept: Option<R>,
    /// Registers of the disposal stacks of open `using` blocks.
    using: Vec<R>,
    /// Instructions of classes in code that is not strict itself.
    strict_parts: Vec<(u32, u32)>,
    /// Stretches of code on the way out of a protected region, which its
    /// handler must not cover: region, from, to.
    holes: Vec<(u32, u32, u32)>,
    regions: u32,
    /// Code outside any function with its own `new.target` and the like.
    eval_flags: (bool, bool, bool, bool),
    shared_sites: HashMap<Atom, R>,
}

impl State {
    fn new(info: &FuncInfo, outer: Option<Rc<StaticEnv>>) -> State {
        State {
            ops: Vec::new(),
            bare: false,
            inner: Vec::new(),
            known: None,
            lines: Vec::new(),
            last_pos: u32::MAX,
            sites: Vec::new(),
            consts: Vec::new(),
            literals: Vec::new(),
            arrays: Vec::new(),
            regexes: Vec::new(),
            bigs: Vec::new(),
            templates: Vec::new(),
            tables: Vec::new(),
            handlers: Vec::new(),
            evals: Vec::new(),
            labels: Vec::new(),
            next: 0,
            most: 0,
            scopes: Vec::new(),
            ctl: Vec::new(),
            opt_ends: Vec::new(),
            outer,
            kind: info.kind,
            strict: info.strict,
            is_async: info.is_async,
            is_generator: info.is_generator,
            completion: None,
            kept: None,
            using: Vec::new(),
            strict_parts: Vec::new(),
            holes: Vec::new(),
            regions: 0,
            eval_flags: (false, false, false, false),
            shared_sites: HashMap::new(),
        }
    }
}

pub struct Compiler<'a> {
    vm: &'a mut Vm,
    ast: &'a Ast,
    source: Rc<Source>,
    f: State,
    /// How deep in an expression this is.
    depth: u32,
    room: Room,
}

/// What the linker needs to know about a compiled module.
pub struct ModuleCode {
    pub func: u32,
    pub names: Rc<StaticEnv>,
    /// Slots the module's scope needs.
    pub size: u32,
    /// Functions to create before anything runs: template and slot.
    pub functions: Vec<(u32, u32)>,
    /// Slots that start as undefined.
    pub vars: Vec<u32>,
}

/// Where eval code stands.
#[derive(Clone, Copy, Default)]
pub struct EvalFlags {
    pub in_function: bool,
    pub in_method: bool,
    pub in_derived_constructor: bool,
    pub in_class_field: bool,
}

/// How many names of a function get a site for each use.
const OWN_SITES: usize = 40_000;
/// How deep expressions may nest.
const DEEPEST: u32 = 2500;
/// How much of the stack they may take, whatever is in them.
const ROOM: usize = 400 << 10;
const NO_NAME: Option<Name> = None;

/// Where a member of a class keeps what its initialiser needs: slots after
/// the class's own names.
#[derive(Clone, Copy, Default)]
struct Kept {
    /// A computed key of a field.
    key: Option<u32>,
    /// A private method or getter.
    func: Option<u32>,
    setter: Option<u32>,
    /// The private name under which an `accessor` field keeps its value.
    storage: Option<u32>,
    /// Its number among the elements with decorators.
    element: Option<R>,
}
/// What the initialisers of a class need to know about all members.
struct ClassPlan {
    kept: Vec<Kept>,
    /// Where the record of the decorators is, if there are any.
    record: Option<u32>,
}
impl ClassPlan {
    /// Slots are given out from zero; gives how many there are too.
    fn new(ast: &Ast, class: &Class) -> (ClassPlan, u32) {
        let mut slots = 0;
        let mut elements = 0;
        let mut slot = |wanted: bool| {
            slots += u32::from(wanted);
            wanted.then(|| slots - 1)
        };
        let mut kept = Vec::with_capacity(class.members.len());
        for m in &class.members {
            let valued = matches!(m.kind, MemberKind::Field | MemberKind::Accessor);
            let private = m.is_private && !matches!(m.kind, MemberKind::Field);
            let decorated = m.decorators != List::EMPTY;
            kept.push(Kept {
                key: slot(valued && matches!(ast.node(m.key), Node::Computed(_))),
                func: slot(private),
                setter: slot(private && m.kind == MemberKind::Accessor),
                storage: slot(m.kind == MemberKind::Accessor),
                element: decorated.then_some(elements),
            });
            elements += R::from(decorated);
        }
        let record = slot(elements > 0 || class.decorators != List::EMPTY);
        (ClassPlan { kept, record }, slots)
    }
    fn move_by(&mut self, by: u32) {
        let all = self.kept.iter_mut();
        let slots = all.flat_map(|k| [&mut k.key, &mut k.func, &mut k.setter, &mut k.storage]);
        for slot in slots.chain([&mut self.record]).flatten() {
            *slot += by;
        }
    }
}
/// Whether the function that initialises instances, or the class, has
/// anything to do for a member.
fn has_work(m: &ClassMember) -> bool {
    m.is_private
        || m.decorators != List::EMPTY
        || matches!(
            m.kind,
            MemberKind::Field | MemberKind::Accessor | MemberKind::StaticBlock
        )
}
#[derive(Clone, Copy)]
enum Name {
    Known(Atom),
    /// In a register, as a property key; `what` as in [`Op::NameFunc`].
    Key(R, u16),
}

impl<'a> Compiler<'a> {
    /// Compiles a whole script, module or eval text. The new function's place
    /// in `vm.funcs`.
    pub fn program(
        vm: &'a mut Vm,
        ast: &'a Ast,
        source: Rc<Source>,
        outer: Option<Rc<StaticEnv>>,
        flags: EvalFlags,
    ) -> Done<u32> {
        let info = Rc::clone(&ast.funcs[ast.root as usize].info);
        let state = State::new(&info, None);
        let mut c = Compiler {
            vm,
            ast,
            source,
            f: state,
            depth: 0,
            room: Room::new(ROOM),
        };
        c.f.eval_flags = (
            flags.in_function,
            flags.in_method,
            flags.in_derived_constructor,
            flags.in_class_field,
        );
        let keep = c.f.eval_flags;
        let id = c.new_template(&info, info.name, outer.clone(), info.start, info.end);
        let body = ast.funcs[ast.root as usize].body.ok_or(TooBig)?;
        let code = c.function(id, &info, body, outer, keep)?;
        c.vm.set_code(id, code);
        Ok(id)
    }

    pub fn module(vm: &'a mut Vm, ast: &'a Ast, source: Rc<Source>) -> Done<ModuleCode> {
        let info = Rc::clone(&ast.funcs[ast.root as usize].info);
        let mut c = Compiler {
            vm,
            ast,
            source,
            f: State::new(&info, None),
            depth: 0,
            room: Room::new(ROOM),
        };
        let id = c.new_template(&info, info.name, None, info.start, info.end);
        let body = ast.funcs[ast.root as usize].body.ok_or(TooBig)?;
        let mut slots = StaticSlots::default();
        let mut vars = Vec::new();
        let mut next = 0;
        let scope = ast.scope(body.scope);
        let mut ctx = Ctx {
            kind: ScopeKind::Function,
            vars: Vec::new(),
            index: QuickMap::default(),
            env: true,
            chain: None,
            dead: false,
        };
        for d in &scope.decls {
            slots.push(StaticVar {
                name: d.name,
                slot: next,
                kind: d.kind,
            });
            ctx.push(
                d.name,
                Var {
                    loc: Loc::Slot(next),
                    kind: d.kind,
                    ready: d.ready,
                },
            );
            if matches!(d.kind, DeclKind::Var | DeclKind::Special) {
                vars.push(next);
            }
            next += if d.kind == DeclKind::Import { 2 } else { 1 };
        }
        let names = Rc::new(StaticEnv {
            parent: None,
            kind: StaticKind::Slots(slots),
        });
        ctx.chain = Some(Rc::clone(&names));
        c.f = State::new(&info, None);
        c.f.is_async = ast.module.has_top_level_await;
        c.f.scopes.push(ctx);
        let mut functions = Vec::new();
        for &func in &scope.functions {
            let name = ast.func(func).info.name;
            let bound = if name.is_none() {
                Atom::STAR_DEFAULT
            } else {
                name
            };
            let shown = if name.is_none() { Atom::DEFAULT } else { name };
            let t = c.nested(func, shown)?;
            if let Some(Var {
                loc: Loc::Slot(slot),
                ..
            }) = c.f.scopes[0].find(bound)
            {
                functions.push((t, slot));
            }
        }
        c.with_using(body.scope, body.body)?;
        c.emit(Op::ReturnUndef);
        let mut code = c.finish(id, Vec::new())?;
        code.is_async = ast.module.has_top_level_await;
        c.vm.set_code(id, code);
        Ok(ModuleCode {
            func: id,
            names,
            size: next,
            functions,
            vars,
        })
    }

    /// Compiles a function that was put off.
    pub fn later(vm: &'a mut Vm, ast: &'a Ast, id: u32) -> Done<()> {
        let t = &vm.funcs[id as usize];
        let (info, source, outer, flags) = (
            Rc::clone(&t.info),
            Rc::clone(&t.source),
            t.outer.clone(),
            t.eval_flags,
        );
        let mut c = Compiler {
            vm,
            ast,
            source,
            f: State::new(&info, None),
            depth: 0,
            room: Room::new(ROOM),
        };
        let body = ast.funcs[ast.root as usize].body.ok_or(TooBig)?;
        let mut code = c.function(id, &info, body, outer, flags)?;
        code.again = true;
        c.vm.set_code(id, code);
        Ok(())
    }

    /// The number of a function inside this one, and whether it is new. When
    /// this one is compiled once more, those inside stay who they were: there
    /// may be closures of them.
    fn template(
        &mut self,
        info: &Rc<FuncInfo>,
        name: Atom,
        outer: Option<Rc<StaticEnv>>,
        start: u32,
        end: u32,
    ) -> (u32, bool) {
        let known = self.f.known.as_ref();
        let known = known.and_then(|k| k.get(self.f.inner.len()).copied());
        debug_assert_eq!(known.is_some(), self.f.known.is_some());
        let func = known.unwrap_or_else(|| self.new_template(info, name, outer, start, end));
        self.f.inner.push(func);
        (func, known.is_none())
    }
    fn new_template(
        &mut self,
        info: &Rc<FuncInfo>,
        name: Atom,
        outer: Option<Rc<StaticEnv>>,
        start: u32,
        end: u32,
    ) -> u32 {
        let template = FuncTemplate {
            info: Rc::clone(info),
            source: Rc::clone(&self.source),
            name,
            outer,
            code: None,
            text_start: start,
            text_end: end,
            has_fields: false,
            eval_flags: self.f.eval_flags,
            shown: None,
            realm: self.vm.realm(),
        };
        self.vm.heap.charge_code(template.bytes());
        if let Some(at) = self.vm.free_funcs.pop() {
            self.vm.funcs[at as usize] = template;
            return at;
        }
        self.vm.funcs.push(template);
        self.vm.funcs.len() as u32 - 1
    }

    /// A template for a function inside the one being compiled, compiled now
    /// if its tree is at hand.
    fn nested(&mut self, id: FuncId, name: Atom) -> Done<u32> {
        self.nested_with(id, name, false)
    }
    /// The same for what may be the constructor of a class with fields.
    fn nested_with(&mut self, id: FuncId, name: Atom, has_fields: bool) -> Done<u32> {
        let func = self.ast.func(id);
        let info = Rc::clone(&func.info);
        let outer = self.chain();
        let (t, is_new) = self.template(&info, name, outer.clone(), info.start, info.end);
        self.vm.funcs[t as usize].has_fields = has_fields;
        if let (Some(body), true) = (func.body, is_new) {
            let flags = self.f.eval_flags;
            let mut code = self.function(t, &info, body, outer, flags)?;
            code.again = true;
            self.vm.set_code(t, code);
        }
        Ok(t)
    }

    // ---- Emitting ----

    fn emit(&mut self, op: Op) -> usize {
        self.f.ops.push(op);
        self.f.ops.len() - 1
    }
    fn pos(&mut self, node: NodeId) {
        let p = self.ast.position(node);
        if p != self.f.last_pos {
            self.f.last_pos = p;
            let pc = self.f.ops.len() as u32;
            self.f.lines.push((pc, p));
        }
    }
    fn label(&mut self) -> Label {
        self.f.labels.push(u32::MAX);
        self.f.labels.len() as u32 - 1
    }
    fn place(&mut self, l: Label) {
        self.f.labels[l as usize] = self.f.ops.len() as u32;
    }
    fn jump(&mut self, to: Label) {
        self.emit(Op::Jump { to });
    }
    fn site(&mut self, key: Atom) -> Done<R> {
        // Every use of a name has a memory of its own, until a function is so
        // large that they run out. From there on a name's uses share one.
        if self.f.sites.len() >= OWN_SITES {
            if let Some(&at) = self.f.shared_sites.get(&key) {
                return Ok(at);
            }
        }
        self.f.sites.push(Site {
            key,
            cache: Cell::new(Cache::EMPTY),
            targets: Cell::new(u32::MAX),
        });
        let at = R::try_from(self.f.sites.len() - 1).map_err(|_| TooBig)?;
        if self.f.sites.len() > OWN_SITES {
            self.f.shared_sites.insert(key, at);
        }
        Ok(at)
    }

    fn temp(&mut self) -> Done<R> {
        self.temps(1)
    }
    /// `n` registers side by side.
    fn temps(&mut self, n: usize) -> Done<R> {
        let r = self.f.next;
        self.f.next += n as u32;
        self.f.most = self.f.most.max(self.f.next);
        if self.f.next > 60_000 {
            return Err(TooBig);
        }
        Ok(r as R)
    }
    fn level(&self) -> u32 {
        self.f.next
    }
    fn free_to(&mut self, level: u32) {
        self.f.next = level;
    }

    fn open_region(&mut self) -> u32 {
        self.f.regions += 1;
        let id = self.f.regions;
        self.f.ctl.push(Ctl::Region(id));
        id
    }
    /// Sends errors from a stretch of code to `target`. What leaves the
    /// region by `break` or `return` is out of it from there on.
    fn handler(&mut self, id: u32, from: usize, to: usize, target: Label, reg: R) {
        let (mut from, to) = (from as u32, to as u32);
        let holes: Vec<(u32, u32, u32)> =
            self.f.holes.iter().copied().filter(|h| h.0 == id).collect();
        for (_, start, end) in holes {
            if from < start {
                self.f.handlers.push(Handler {
                    from,
                    to: start,
                    target,
                    reg,
                });
            }
            from = from.max(end);
        }
        if from < to {
            self.f.handlers.push(Handler {
                from,
                to,
                target,
                reg,
            });
        }
    }
    fn here(&self) -> usize {
        self.f.ops.len()
    }

    /// Fills in what is left open and hands the code over.
    fn finish(&mut self, func: u32, mapped: Vec<Option<u32>>) -> Done<Code> {
        let mut labels = std::mem::take(&mut self.f.labels);
        self.turn_loops(&mut labels);
        let fix = |to: &mut u32| *to = labels[*to as usize];
        for op in &mut self.f.ops {
            match op {
                Op::Jump { to }
                | Op::Loop { to }
                | Op::JumpIf { to, .. }
                | Op::JumpNullish { to, .. }
                | Op::JumpUndef { to, .. } => fix(to),
                _ => {}
            }
        }
        for h in &mut self.f.handlers {
            fix(&mut h.target);
        }
        for t in &mut self.f.tables {
            t.1.iter_mut().for_each(fix);
            fix(&mut t.2);
        }
        self.find_tail_calls();
        let f = &mut self.f;
        let ops: Box<[Op]> = std::mem::take(&mut f.ops).into();
        let rare = Rare {
            arrays: std::mem::take(&mut f.arrays),
            regexes: std::mem::take(&mut f.regexes),
            bigs: std::mem::take(&mut f.bigs),
            templates: std::mem::take(&mut f.templates),
            tables: std::mem::take(&mut f.tables),
            handlers: std::mem::take(&mut f.handlers),
            evals: std::mem::take(&mut f.evals),
            mapped,
            strict: std::mem::take(&mut f.strict_parts),
        };
        let mut code = Code {
            head: crate::fast::Head::new(&ops, (f.most + 1) as u16),
            ops,
            sites: std::mem::take(&mut f.sites).into(),
            consts: std::mem::take(&mut f.consts).into(),
            literals: std::mem::take(&mut f.literals).into(),
            lines: Lines::new(&f.lines),
            rare: None,
            regs: (f.most + 1) as u16,
            params: 0,
            args_object: ArgsObject::None,
            rest: None,
            strict: f.strict,
            is_async: f.is_async,
            is_generator: f.is_generator,
            func,
            simple: !f.is_async || f.is_generator,
            is_class: matches!(
                f.kind,
                FuncKind::ClassConstructor | FuncKind::DerivedConstructor
            ),
            made: Cell::new(Made::NOTHING),
            args_shape: Cell::new(crate::shape::ShapeId::NONE),
            inner: std::mem::take(&mut f.inner).into(),
            again: false,
        };
        code.set_rare(rare);
        Ok(code)
    }

    /// A loop ends in a test, a jump out, and the instruction that goes round
    /// again. The other way about, the test itself goes round.
    fn turn_loops(&mut self, labels: &mut [u32]) {
        let mut moved = Vec::new();
        for i in 2..self.f.ops.len() {
            if let (Op::Jump { .. }, Op::Loop { .. }) = (self.f.ops[i - 1], self.f.ops[i]) {
                let to_jump = i as u32 - 1;
                let want = match &mut self.f.ops[i - 2] {
                    Op::TestLt { want, .. }
                    | Op::TestLe { want, .. }
                    | Op::TestGt { want, .. }
                    | Op::TestGe { want, .. }
                    | Op::TestEq { want, .. }
                    | Op::TestStrictEq { want, .. }
                    | Op::TestLtI { want, .. }
                    | Op::TestLeI { want, .. }
                    | Op::TestGtI { want, .. }
                    | Op::TestGeI { want, .. }
                    | Op::TestStrictEqI { want, .. } => want,
                    _ => continue,
                };
                if labels.contains(&to_jump) {
                    continue;
                }
                *want = !*want;
                self.f.ops.swap(i - 1, i);
                moved.push(i as u32);
            }
        }
        for l in labels {
            if moved.binary_search(l).is_ok() {
                *l -= 1;
            }
        }
    }

    /// Marks the calls whose result goes straight out of a strict function.
    /// The language promises that such calls do not pile up.
    fn find_tail_calls(&mut self) {
        let f = &mut self.f;
        let plain = matches!(
            f.kind,
            FuncKind::Normal
                | FuncKind::Arrow
                | FuncKind::Method
                | FuncKind::Getter
                | FuncKind::Setter
        );
        if !f.strict || !plain || f.is_async || f.is_generator {
            return;
        }
        for i in 0..f.ops.len() {
            let (Op::Call { dst, .. } | Op::CallEval { dst, .. }) = f.ops[i] else {
                continue;
            };
            let (mut result, mut j) = (dst, i + 1);
            let tail = loop {
                match f.ops.get(j) {
                    Some(&Op::Jump { to }) if to as usize > j => j = to as usize,
                    Some(&Op::Move { dst, src }) if src == result => {
                        result = dst;
                        j += 1;
                    }
                    Some(&Op::Return { src }) => break src == result,
                    _ => break false,
                }
            };
            let at_pc = i as u32;
            if tail && !f.handlers.iter().any(|h| h.from <= at_pc && at_pc < h.to) {
                match f.ops[i] {
                    Op::Call { dst, at, argc } => f.ops[i] = Op::TailCall { dst, at, argc },
                    // `eval` may turn out to be a function of the script's own.
                    Op::CallEval { scope, .. } => f.evals[scope as usize].tail = true,
                    _ => {}
                }
            }
        }
    }

    // ---- Functions ----

    fn function(
        &mut self,
        id: u32,
        info: &Rc<FuncInfo>,
        body: FuncBody,
        outer: Option<Rc<StaticEnv>>,
        flags: (bool, bool, bool, bool),
    ) -> Done<Code> {
        let mut state = State::new(info, outer);
        state.eval_flags = match info.kind {
            // An arrow sees what the code around it sees.
            FuncKind::Arrow | FuncKind::Eval | FuncKind::Script | FuncKind::Module => flags,
            FuncKind::Normal => (true, false, false, false),
            FuncKind::DerivedConstructor => (true, true, true, false),
            FuncKind::FieldInit => (true, true, false, true),
            _ => (true, true, false, false),
        };
        state.bare =
            info.kind == FuncKind::DerivedConstructor && !self.vm.funcs[id as usize].has_fields;
        let saved = std::mem::replace(&mut self.f, state);
        self.f.known = self.vm.dropped.get(&id).cloned();
        let code = self.function_inner(id, info, body);
        self.f = saved;
        code
    }

    fn function_inner(&mut self, id: u32, info: &Rc<FuncInfo>, body: FuncBody) -> Done<Code> {
        let ast = self.ast;
        let scope = ast.scope(body.scope);
        let top = matches!(info.kind, FuncKind::Script | FuncKind::Eval);
        let mut rest = None;
        let mut params = 0_u16;
        for (i, p) in ast.items(body.params).enumerate() {
            // Each has a register, and there are fewer of those.
            if i > 60_000 {
                return Err(TooBig);
            }
            if let Node::Rest(_) = ast.node(p) {
                rest = Some(i as u16);
            } else {
                params += 1;
            }
        }
        self.temps(params as usize)?;
        if top {
            let r = self.temp()?;
            self.f.completion = Some(r);
            self.emit(Op::Undef { dst: r });
        }
        if body.name_scope != ScopeId::NONE {
            self.enter(body.name_scope, 0)?;
            self.f.ctl.clear();
            if self.ctx().find(info.name).is_some() {
                let r = self.temp()?;
                self.emit(Op::Callee { dst: r });
                self.init_name(info.name, r)?;
            }
        }

        // Which parameter, if any, each name is: the last of that name wins.
        let mut mapped = Vec::new();
        let uses_arguments = scope
            .decls
            .iter()
            .any(|d| d.name == Atom::ARGUMENTS && d.kind == DeclKind::Special);
        let link = uses_arguments && !info.strict && info.simple_params && params > 0;
        let keep = uses_arguments && self.keeps_arguments(info, body, link);
        let link = link && !keep;
        // Both register assignment and a mapped arguments object use only
        // the last parameter of each name. Avoid walking a long list once
        // per parameter. Short lists need no extra allocation.
        let mut last = QuickMap::default();
        if info.simple_params && params > 8 {
            for (i, p) in ast.items(body.params).enumerate() {
                if let Node::Ident(name) = ast.node(p) {
                    last.insert(name, i);
                }
            }
        }
        let last_param = |name: Atom| {
            if last.is_empty() {
                ast.items(body.params)
                    .rposition(|p| ast.node(p) == Node::Ident(name))
            } else {
                last.get(&name).copied()
            }
        };
        self.enter_function(body.scope, info, body, link, &last_param)?;

        for d in &scope.decls {
            if d.kind != DeclKind::Special {
                continue;
            }
            let r = match self.ctx().find(d.name).map(|v| v.loc) {
                Some(Loc::Reg(r)) => r,
                _ => self.temp()?,
            };
            match d.name {
                Atom::THIS => {
                    if info.kind == FuncKind::DerivedConstructor {
                        self.emit(Op::Empty { dst: r });
                    } else {
                        self.emit(Op::This { dst: r });
                    }
                }
                Atom::NEW_TARGET => {
                    self.emit(Op::NewTarget { dst: r });
                }
                Atom::HOME => {
                    self.emit(Op::Home { dst: r });
                }
                _ => continue,
            }
            if let Some(Loc::Slot(_)) = self.ctx().find(d.name).map(|v| v.loc) {
                self.init_name(d.name, r)?;
            }
        }

        let mut args_object = ArgsObject::None;
        if uses_arguments {
            let r = match self.ctx().find(Atom::ARGUMENTS).map(|v| v.loc) {
                Some(Loc::Reg(r)) => r,
                _ => self.temp()?,
            };
            args_object = if keep {
                self.f.kept = Some(r);
                ArgsObject::Kept(r)
            } else if link {
                ArgsObject::Mapped(r)
            } else {
                ArgsObject::Plain(r)
            };
            if link {
                for (i, p) in ast.items(body.params).enumerate() {
                    let slot = match ast.node(p) {
                        Node::Ident(name) if last_param(name) == Some(i) => {
                            match self.ctx().find(name).map(|v| v.loc) {
                                Some(Loc::Slot(s)) => Some(s),
                                _ => None,
                            }
                        }
                        _ => None,
                    };
                    mapped.push(slot);
                }
            }
        }
        let mut rest_reg = None;
        if let Some(from) = rest {
            rest_reg = Some((self.temp()?, from));
        }
        // Slots are filled from the registers the arguments arrived in.
        if info.simple_params {
            for (i, p) in ast.items(body.params).enumerate() {
                if let Node::Ident(name) = ast.node(p) {
                    if let Some(Var {
                        loc: Loc::Slot(_), ..
                    }) = self.ctx().find(name)
                    {
                        self.init_name(name, i as R)?;
                    }
                }
            }
        }
        if let ArgsObject::Mapped(r) = args_object {
            let depth = u16::from(
                self.f
                    .scopes
                    .last()
                    .is_some_and(|c| c.kind == ScopeKind::With),
            );
            self.emit(Op::LinkArgs { obj: r, depth });
        }
        if uses_arguments {
            if let (ArgsObject::Mapped(r) | ArgsObject::Plain(r), Some(Loc::Slot(_))) =
                (args_object, self.ctx().find(Atom::ARGUMENTS).map(|v| v.loc))
            {
                self.init_name(Atom::ARGUMENTS, r)?;
            }
        }
        if !info.simple_params {
            for (i, p) in ast.items(body.params).enumerate() {
                let level = self.level();
                match ast.node(p) {
                    Node::Rest(target) => {
                        let (r, _) = rest_reg.unwrap_or((0, 0));
                        self.bind(target, r, Mode::Init)?;
                    }
                    _ => self.bind(p, i as R, Mode::Init)?,
                }
                self.free_to(level);
            }
        }
        if body.body_scope != ScopeId::NONE {
            self.enter(body.body_scope, 0)?;
            self.f.ctl.clear();
            // A `var` that shares a parameter's name starts with its value.
            for d in &ast.scope(body.body_scope).decls {
                if d.kind == DeclKind::Var {
                    let n = self.f.scopes.len();
                    let outer = self.f.scopes[..n - 1]
                        .iter()
                        .rev()
                        .take_while(|c| c.kind != ScopeKind::FuncName)
                        .find_map(|c| c.find(d.name));
                    if outer.is_some() {
                        let level = self.level();
                        let r = self.temp()?;
                        let own = self.f.scopes.pop();
                        // The scope is already pushed at run time.
                        let depth = u16::from(own.as_ref().is_some_and(|c| c.env));
                        let found = self.find_plain(d.name);
                        if let Some(own) = own {
                            self.f.scopes.push(own);
                        }
                        match found {
                            Found::Reg { r: from, .. } => {
                                self.emit(Op::Move { dst: r, src: from });
                            }
                            Found::Slot {
                                depth: at, slot, ..
                            } => {
                                self.emit(Op::GetVar {
                                    dst: r,
                                    depth: at + depth,
                                    slot,
                                });
                            }
                            _ => {}
                        }
                        self.init_name(d.name, r)?;
                        self.free_to(level);
                    }
                }
            }
        }
        if info.is_generator {
            self.emit(Op::Start);
        }
        if body.body_scope != ScopeId::NONE {
            self.hoist(body.body_scope)?;
        }
        self.hoist(body.scope)?;
        if body.expr_body {
            let e = ast.item(body.body, 0);
            let level = self.level();
            let r = self.any(e)?;
            self.emit(Op::Return { src: r });
            self.free_to(level);
        } else {
            self.with_using(body.scope, body.body)?;
            if let Some(c) = self.f.completion {
                self.emit(Op::Return { src: c });
            } else if info.kind == FuncKind::DerivedConstructor {
                let r = self.temp()?;
                self.emit(Op::Undef { dst: r });
                self.exit(Exit::Return(r), self.f.ctl.len())?;
            } else {
                self.emit(Op::ReturnUndef);
            }
        }
        let mut code = self.finish(id, mapped)?;
        code.params = params;
        code.args_object = args_object;
        code.rest = rest_reg;
        code.simple &= rest_reg.is_none() && args_object == ArgsObject::None;
        Ok(code)
    }

    /// Whether a function's arguments object can wait until something is done
    /// with it that the plain instructions for arguments do not know. When it
    /// is `linked` to the parameters, nothing of the kind may happen at all:
    /// the parameters must not change, nor the object get to where it could.
    fn keeps_arguments(&self, info: &FuncInfo, body: FuncBody, linked: bool) -> bool {
        let ast = self.ast;
        if info.is_async || info.is_generator || info.has_eval || body.expr_body {
            return false;
        }
        let decls = &ast.scope(body.scope).decls;
        let rest = ast
            .items(body.params)
            .any(|p| matches!(ast.node(p), Node::Rest(_)));
        let own = decls
            .iter()
            .any(|d| d.name == Atom::ARGUMENTS && !d.captured && !d.assigned);
        if rest || !own {
            return false;
        }
        if !linked {
            return true;
        }
        // Looking through a whole program for every function in it would
        // take too long, and what is worth it is read by itself.
        let changed = |d: &Decl| d.kind == DeclKind::Param && d.assigned;
        if ast.nodes.len() > 20_000 || decls.iter().any(changed) {
            return false;
        }
        let list = |n: NodeId| matches!(ast.node(n), Node::Ident(Atom::ARGUMENTS));
        // A place of the list, which can be written to in these ways only.
        let place = |n: NodeId| {
            !n.is_none()
                && match self.unwrap(n) {
                    Node::Member { obj, .. } | Node::Index { obj, .. } => list(obj),
                    _ => false,
                }
        };
        let (mut uses, mut reads) = (0, 0);
        for node in &ast.nodes {
            let written = match *node {
                Node::Ident(Atom::ARGUMENTS) => {
                    uses += 1;
                    false
                }
                Node::Member {
                    opt: false,
                    obj,
                    prop: Atom::LENGTH,
                } if list(obj) => {
                    reads += 1;
                    false
                }
                Node::Index {
                    opt: false,
                    obj,
                    key,
                } if list(obj) && !matches!(ast.node(key), Node::Str(_)) => {
                    reads += 1;
                    false
                }
                Node::Assign { target, .. }
                | Node::AssignPattern { target, .. }
                | Node::Declarator { target, .. } => place(target),
                Node::Update { expr, .. }
                | Node::Unary {
                    op: UnaryOp::Delete,
                    expr,
                } => place(expr),
                Node::Call { callee, .. } => place(callee),
                Node::TaggedTemplate { tag, .. } => place(tag),
                Node::PatProp { value, .. } => place(value),
                Node::Rest(n) | Node::OptChain(n) => place(n),
                Node::ArrayPattern(items) => ast.items(items).any(place),
                Node::ForIn { parts, .. } | Node::ForOf { parts, .. } => place(ast.item(parts, 0)),
                Node::With { .. } => true,
                _ => false,
            };
            if written {
                return false;
            }
        }
        uses == reads
    }
    /// The register of the arguments object, when `node` names one that may
    /// not have been made.
    fn kept_arguments(&self, node: NodeId) -> Option<R> {
        let list = self.f.kept?;
        let named = matches!(self.ast.node(node), Node::Ident(Atom::ARGUMENTS))
            && matches!(self.find_plain(Atom::ARGUMENTS), Found::Reg { r, .. } if r == list)
            && self.objects_on_the_way(Atom::ARGUMENTS).is_empty();
        named.then_some(list)
    }

    /// Opens a function's own scope: parameters are where they arrived
    /// unless an inner function wants them.
    fn enter_function(
        &mut self,
        id: ScopeId,
        info: &FuncInfo,
        body: FuncBody,
        link: bool,
        last_param: &impl Fn(Atom) -> Option<usize>,
    ) -> Done<()> {
        let ast = self.ast;
        let scope = ast.scope(id);
        let mut ctx = Ctx {
            kind: ScopeKind::Function,
            vars: Vec::new(),
            index: QuickMap::default(),
            env: false,
            chain: self.chain(),
            dead: false,
        };
        let global = info.kind == FuncKind::Script;
        let loose_eval = info.kind == FuncKind::Eval && !info.strict;
        let mut slot = 0;
        let mut undefs_reg = Vec::new();
        let mut undef_slots = 0;
        let mut slots = StaticSlots::default();
        let skip = |d: &Decl| {
            (global && d.kind != DeclKind::Special)
                || (loose_eval && matches!(d.kind, DeclKind::Var | DeclKind::Function))
        };
        let in_slot = |d: &Decl| d.captured || (link && d.kind == DeclKind::Param);
        // Variables that start as undefined come first, to be filled at once.
        let undefined = |d: &Decl| matches!(d.kind, DeclKind::Var | DeclKind::Function);
        // With elaborate parameters one can look at another too early, as a
        // `let` can.
        let kind_of = |d: &Decl| {
            if d.kind == DeclKind::Param && !info.simple_params {
                DeclKind::Let
            } else {
                d.kind
            }
        };
        for pass in 0..2 {
            for d in &scope.decls {
                if skip(d) || !in_slot(d) || undefined(d) != (pass == 0) {
                    continue;
                }
                slots.push(StaticVar {
                    name: d.name,
                    slot,
                    kind: kind_of(d),
                });
                ctx.push(
                    d.name,
                    Var {
                        loc: Loc::Slot(slot),
                        kind: kind_of(d),
                        ready: d.ready,
                    },
                );
                slot += 1;
                undef_slots += u32::from(pass == 0);
            }
        }
        for d in &scope.decls {
            if skip(d) || in_slot(d) {
                continue;
            }
            let r = if d.kind == DeclKind::Param && info.simple_params {
                match last_param(d.name) {
                    Some(at) => at as R,
                    None => self.temp()?,
                }
            } else {
                let r = self.temp()?;
                if undefined(d) {
                    undefs_reg.push(r);
                }
                r
            };
            ctx.push(
                d.name,
                Var {
                    loc: Loc::Reg(r),
                    kind: kind_of(d),
                    ready: d.ready,
                },
            );
        }
        if slot > 0 {
            if slot > 60_000 {
                return Err(TooBig);
            }
            self.emit(Op::PushScope { size: slot });
            ctx.env = true;
            ctx.chain = Some(Rc::new(StaticEnv {
                parent: ctx.chain.take(),
                kind: StaticKind::Slots(slots),
            }));
            if undef_slots > 0 {
                self.emit(Op::UndefSlots {
                    from: 0,
                    n: undef_slots as u16,
                });
            }
        }
        self.undefs(&undefs_reg);
        self.f.scopes.push(ctx);
        if scope.eval_vars && !global && !loose_eval {
            self.push_eval_vars(body.body_scope != ScopeId::NONE && info.kind != FuncKind::Arrow)?;
        }
        Ok(())
    }
    fn undefs(&mut self, regs: &[R]) {
        let mut i = 0;
        while i < regs.len() {
            let mut n = 1;
            while i + n < regs.len() && regs[i + n] == regs[i] + n as R {
                n += 1;
            }
            self.emit(if n == 1 {
                Op::Undef { dst: regs[i] }
            } else {
                Op::Undefs {
                    dst: regs[i],
                    n: n as R,
                }
            });
            i += n;
        }
    }
    fn push_eval_vars(&mut self, params: bool) -> Done<()> {
        let r = self.temp()?;
        self.emit(Op::Undef { dst: r });
        self.emit(Op::PushWith { obj: r });
        let chain = Rc::new(StaticEnv {
            parent: self.chain(),
            kind: StaticKind::EvalVars { params },
        });
        self.f.scopes.push(Ctx {
            kind: ScopeKind::With,
            vars: Vec::new(),
            index: QuickMap::default(),
            env: true,
            chain: Some(chain),
            dead: false,
        });
        Ok(())
    }

    fn ctx(&self) -> &Ctx {
        // A home for eval's variables may sit in front of the function's scope.
        let n = self.f.scopes.len() - 1;
        let c = &self.f.scopes[n];
        if c.kind == ScopeKind::With
            && n > 0
            && c.vars.is_empty()
            && matches!(
                c.chain.as_ref().map(|c| &c.kind),
                Some(StaticKind::EvalVars { .. })
            )
        {
            &self.f.scopes[n - 1]
        } else {
            c
        }
    }
    /// The heap scopes in force here.
    fn chain(&self) -> Option<Rc<StaticEnv>> {
        match self.f.scopes.last() {
            Some(c) => c.chain.clone(),
            None => self.f.outer.clone(),
        }
    }

    /// Opens a block's scope. `extra` more slots are kept for the caller;
    /// the first one's number is returned.
    fn enter(&mut self, id: ScopeId, extra: u32) -> Done<u32> {
        let ast = self.ast;
        let scope = ast.scope(id);
        let mut ctx = Ctx {
            kind: scope.kind,
            vars: Vec::new(),
            index: QuickMap::default(),
            env: false,
            chain: self.chain(),
            dead: false,
        };
        let mut slots = StaticSlots::default();
        let mut slot = 0;
        let mut undefined = Vec::new();
        let mut blank = Vec::new();
        for d in &scope.decls {
            // Inside the class its name is constant, and the function that
            // initialises instances uses every private name.
            let class = scope.kind == ScopeKind::Class;
            let kind = if class && d.kind == DeclKind::Class {
                DeclKind::Const
            } else {
                d.kind
            };
            let loc = if d.captured || class && d.kind == DeclKind::Private {
                slots.push(StaticVar {
                    name: d.name,
                    slot,
                    kind,
                });
                slot += 1;
                Loc::Slot(slot - 1)
            } else {
                let r = self.temp()?;
                if matches!(d.kind, DeclKind::Var | DeclKind::Function) {
                    undefined.push(r);
                } else if scope.kind == ScopeKind::Switch {
                    blank.push(r);
                }
                Loc::Reg(r)
            };
            ctx.push(
                d.name,
                Var {
                    loc,
                    kind,
                    ready: d.ready,
                },
            );
        }
        if slot + extra > 0 {
            if slot + extra > 60_000 {
                return Err(TooBig);
            }
            self.emit(Op::PushScope { size: slot + extra });
            ctx.env = true;
            ctx.chain = Some(Rc::new(StaticEnv {
                parent: ctx.chain.take(),
                kind: StaticKind::Slots(slots),
            }));
            for (_, v) in &ctx.vars {
                if let (Loc::Slot(s), DeclKind::Var | DeclKind::Function) = (v.loc, v.kind) {
                    self.f.ops.push(Op::UndefSlots {
                        from: s as u16,
                        n: 1,
                    });
                }
            }
            self.f.ctl.push(Ctl::Scope);
        }
        self.undefs(&undefined);
        for r in blank {
            self.emit(Op::Empty { dst: r });
        }
        self.f.scopes.push(ctx);
        if scope.eval_vars {
            self.push_eval_vars(false)?;
            self.f.ctl.push(Ctl::Scope);
        }
        Ok(slot)
    }
    /// Closes the scope opened last, taking the program out of it too.
    fn leave(&mut self) {
        loop {
            let Some(c) = self.f.scopes.pop() else { return };
            if c.env {
                self.f.ctl.pop();
                self.emit(Op::PopScope);
            }
            if !matches!(
                c.chain.as_ref().map(|c| &c.kind),
                Some(StaticKind::EvalVars { .. })
            ) || c.kind != ScopeKind::With
            {
                return;
            }
        }
    }
    /// Creates the functions declared in a scope.
    fn hoist(&mut self, id: ScopeId) -> Done<()> {
        let ast = self.ast;
        let functions = &ast.scope(id).functions;
        for (i, &func) in functions.iter().enumerate() {
            let name = ast.func(func).info.name;
            if functions[i + 1..]
                .iter()
                .take(200)
                .any(|&f| ast.func(f).info.name == name)
            {
                continue;
            }
            let level = self.level();
            let at = self.nested(func, name)?;
            let r = self.temp()?;
            self.emit(Op::Closure { dst: r, func: at });
            if self.f.kind == FuncKind::Script && ast.scope(id).kind == ScopeKind::Function {
                let site = self.site(name)?;
                self.emit(Op::GlobalFunc { src: r, site });
            } else if self.f.kind == FuncKind::Eval
                && !self.f.strict
                && ast.scope(id).kind == ScopeKind::Function
            {
                // It goes to the function around, past the object of a `with`.
                let dynamic = self.dynamic_in(name, None, false)?;
                let global = None;
                let target = Ref::Name {
                    name,
                    dynamic,
                    global,
                };
                self.store(target, r, Mode::Assign)?;
            } else {
                self.init_name(name, r)?;
            }
            self.free_to(level);
        }
        Ok(())
    }

    // ---- Names ----

    fn find_plain(&self, name: Atom) -> Found {
        self.find_name(name, u32::MAX)
    }
    /// Where a name lives, leaving objects out of account.
    fn find_name(&self, name: Atom, pos: u32) -> Found {
        let mut depth = 0_u16;
        for c in self.f.scopes.iter().rev() {
            if let Some(v) = c.find(name) {
                let lexical = matches!(v.kind, DeclKind::Let | DeclKind::Const | DeclKind::Class);
                if c.dead && !matches!(v.loc, Loc::Slot(_)) {
                    return Found::TooEarly;
                }
                let switch = c.kind == ScopeKind::Switch;
                return match v.loc {
                    Loc::Reg(r) => {
                        if lexical && !switch && pos < v.ready {
                            Found::TooEarly
                        } else {
                            Found::Reg { r, kind: v.kind }
                        }
                    }
                    Loc::Slot(slot) => Found::Slot {
                        depth,
                        slot: slot as u16,
                        kind: v.kind,
                        check: c.dead
                            || (lexical && (switch || pos < v.ready))
                            || name == Atom::THIS,
                    },
                };
            }
            depth += u16::from(c.env);
        }
        let mut at = self.f.outer.as_deref();
        while let Some(env) = at {
            if let StaticKind::Slots(s) = &env.kind {
                if let Some(v) = s.find(name) {
                    return Found::Slot {
                        depth,
                        slot: v.slot as u16,
                        kind: v.kind,
                        check: matches!(v.kind, DeclKind::Let | DeclKind::Const | DeclKind::Class)
                            || name == Atom::THIS,
                    };
                }
            }
            depth += 1;
            at = env.parent.as_deref();
        }
        Found::Global
    }
    /// The scopes with an object behind them that a name passes on its way
    /// out, innermost first.
    /// Each comes with whether it is that of a `with`.
    fn objects_on_the_way(&self, name: Atom) -> Vec<(u16, bool)> {
        let mut depth = 0_u16;
        let mut out = Vec::new();
        if matches!(name, Atom::THIS | Atom::NEW_TARGET | Atom::HOME) {
            return out;
        }
        for c in self.f.scopes.iter().rev() {
            if c.find(name).is_some() {
                return out;
            }
            if c.env {
                match c.chain.as_ref().map(|c| &c.kind) {
                    Some(StaticKind::With) => out.push((depth, true)),
                    Some(StaticKind::EvalVars { .. }) => out.push((depth, false)),
                    _ => {}
                }
                depth += 1;
            }
        }
        let mut at = self.f.outer.as_deref();
        while let Some(env) = at {
            match &env.kind {
                StaticKind::Slots(s) => {
                    if s.find(name).is_some() {
                        return out;
                    }
                }
                kind => out.push((depth, matches!(kind, StaticKind::With))),
            }
            depth += 1;
            at = env.parent.as_deref();
        }
        out
    }

    /// Register that will hold the object a name is found in, or undefined.
    fn dynamic(&mut self, name: Atom) -> Done<Option<R>> {
        self.dynamic_in(name, None, true)
    }
    /// The same for a call, whose `this` is the object of a `with` and never
    /// the home of eval's variables; or leaving `with` out.
    fn dynamic_in(&mut self, name: Atom, this: Option<R>, with: bool) -> Done<Option<R>> {
        let mut objects = self.objects_on_the_way(name);
        objects.retain(|o| with || !o.1);
        if objects.is_empty() {
            return Ok(None);
        }
        let r = self.temp()?;
        let done = self.label();
        for (depth, lends) in objects {
            let next = self.label();
            let site = self.site(name)?;
            self.emit(Op::FindIn {
                dst: r,
                depth,
                site,
            });
            self.jump(next);
            if let Some(this) = this {
                self.emit(if lends {
                    Op::Move { dst: this, src: r }
                } else {
                    Op::Undef { dst: this }
                });
            }
            self.jump(done);
            self.place(next);
        }
        self.emit(Op::Undef { dst: r });
        self.place(done);
        Ok(Some(r))
    }

    /// Reads a variable into `dst`.
    fn load(&mut self, name: Atom, pos: u32, dst: R, for_typeof: bool) -> Done<()> {
        let level = self.level();
        if let Some(obj) = self.dynamic(name)? {
            let plain = self.label();
            let done = self.label();
            self.emit(Op::JumpUndef {
                want: true,
                a: obj,
                to: plain,
            });
            let site = self.site(name)?;
            self.emit(Op::GetWith { dst, obj, site });
            self.jump(done);
            self.place(plain);
            self.load_plain(name, pos, dst, for_typeof)?;
            self.place(done);
        } else {
            self.load_plain(name, pos, dst, for_typeof)?;
        }
        self.free_to(level);
        Ok(())
    }
    fn load_plain(&mut self, name: Atom, pos: u32, dst: R, for_typeof: bool) -> Done<()> {
        match self.find_name(name, pos) {
            Found::Reg { r, kind } => {
                if name == Atom::ARGUMENTS && self.f.kept == Some(r) {
                    self.emit(Op::ListArgs { list: r });
                }
                if self.needs_look(name, kind) {
                    let site = self.site(name)?;
                    self.emit(Op::Check { a: r, site });
                }
                if r != dst {
                    self.emit(Op::Move { dst, src: r });
                }
            }
            Found::Slot {
                depth,
                slot,
                kind,
                check,
            } => {
                if kind == DeclKind::Import {
                    self.emit(Op::GetImport { dst, depth, slot });
                } else if check && name == Atom::THIS {
                    self.emit(Op::GetVar { dst, depth, slot });
                    self.emit(Op::CheckThis { a: dst });
                } else if check {
                    self.emit(Op::GetVarCheck { dst, depth, slot });
                } else {
                    self.emit(Op::GetVar { dst, depth, slot });
                }
            }
            Found::TooEarly => {
                let site = self.site(name)?;
                self.emit(Op::Fail { why: 0, site });
            }
            Found::Global => {
                let site = self.site(name)?;
                self.emit(if for_typeof {
                    Op::TypeofGlobal { dst, site }
                } else {
                    Op::GetGlobal { dst, site }
                });
            }
        }
        Ok(())
    }
    /// A register variable of a `switch` may be read without its declaration
    /// having run.
    fn needs_look(&self, name: Atom, kind: DeclKind) -> bool {
        matches!(kind, DeclKind::Let | DeclKind::Const | DeclKind::Class)
            && self
                .f
                .scopes
                .iter()
                .rev()
                .find(|c| c.find(name).is_some())
                .is_some_and(|c| c.kind == ScopeKind::Switch)
    }

    fn init_name(&mut self, name: Atom, src: R) -> Done<()> {
        match self.find_name(name, u32::MAX) {
            Found::Reg { r, .. } => {
                if r != src {
                    self.emit(Op::Move { dst: r, src });
                }
            }
            Found::Slot { depth, slot, .. } => {
                self.emit(Op::PutVar { src, depth, slot });
            }
            Found::TooEarly => {}
            Found::Global => {
                let site = self.site(name)?;
                self.emit(Op::InitGlobal { src, site });
            }
        }
        Ok(())
    }

    /// Prepares an assignment to a name. `early` when the value is worked out
    /// by code that might create or remove a global of that name.
    fn name_ref(&mut self, name: Atom, early: bool) -> Done<Ref> {
        let dynamic = self.dynamic(name)?;
        let mut global = None;
        if early && self.f.strict && matches!(self.find_plain(name), Found::Global) {
            let r = self.temp()?;
            let site = self.site(name)?;
            self.emit(Op::HasGlobal { dst: r, site });
            global = Some(r);
        }
        Ok(Ref::Name {
            name,
            dynamic,
            global,
        })
    }

    fn store(&mut self, target: Ref, src: R, mode: Mode) -> Done<()> {
        match target {
            Ref::Name {
                name,
                dynamic,
                global,
            } => {
                if mode == Mode::Init {
                    return self.init_name(name, src);
                }
                let done = self.label();
                if let Some(obj) = dynamic {
                    let plain = self.label();
                    self.emit(Op::JumpUndef {
                        want: true,
                        a: obj,
                        to: plain,
                    });
                    let site = self.site(name)?;
                    self.emit(Op::PutWith { obj, src, site });
                    self.jump(done);
                    self.place(plain);
                }
                self.store_plain(name, src, global)?;
                self.place(done);
            }
            Ref::Member { obj, prop } => {
                let site = self.site(prop)?;
                self.emit(Op::PutField { obj, src, site });
            }
            Ref::Index { obj, key } => {
                self.emit(Op::PutElem { obj, key, src });
            }
            Ref::Private { obj, name } => {
                self.emit(Op::PutPrivate { obj, name, src });
            }
            Ref::Super { base } => {
                self.emit(Op::PutSuper { base, src });
            }
            Ref::Pattern(p) => self.bind(p, src, mode)?,
            Ref::Bad => {
                self.emit(Op::Fail { why: 3, site: 0 });
            }
        }
        Ok(())
    }
    fn store_plain(&mut self, name: Atom, src: R, global: Option<R>) -> Done<()> {
        // A name declared later in the same function has no value yet, and
        // the offset of the last thing compiled tells which that is.
        let pos = self.f.last_pos;
        match self.find_name(name, pos) {
            Found::TooEarly => {
                let site = self.site(name)?;
                self.emit(Op::Fail { why: 0, site });
            }
            Found::Reg { kind, r } => {
                if self.needs_look(name, kind) {
                    let site = self.site(name)?;
                    self.emit(Op::Check { a: r, site });
                }
                if self.may_assign(name, kind)? && r != src {
                    self.emit(Op::Move { dst: r, src });
                }
            }
            Found::Slot {
                depth,
                slot,
                kind,
                check,
            } => {
                if check && name != Atom::THIS && matches!(kind, DeclKind::Const | DeclKind::Class)
                {
                    let level = self.level();
                    let r = self.temp()?;
                    self.emit(Op::GetVarCheck {
                        dst: r,
                        depth,
                        slot,
                    });
                    self.free_to(level);
                }
                if self.may_assign(name, kind)? {
                    self.emit(if check {
                        Op::PutVarCheck { src, depth, slot }
                    } else {
                        Op::PutVar { src, depth, slot }
                    });
                }
            }
            Found::Global => {
                let site = self.site(name)?;
                match global {
                    Some(found) => self.emit(Op::PutGlobalIf { src, site, found }),
                    None => self.emit(Op::PutGlobal { src, site }),
                };
            }
        }
        Ok(())
    }
    /// Emits the failure for constants. False when nothing is to be stored.
    fn may_assign(&mut self, name: Atom, kind: DeclKind) -> Done<bool> {
        match kind {
            DeclKind::Const | DeclKind::Import => {
                let site = self.site(name)?;
                self.emit(Op::Fail { why: 1, site });
                Ok(false)
            }
            DeclKind::FuncName => {
                if self.f.strict {
                    let site = self.site(name)?;
                    self.emit(Op::Fail { why: 1, site });
                }
                Ok(false)
            }
            _ => Ok(true),
        }
    }

    // ---- Expressions ----

    /// The value in some register, a variable's own if that is safe.
    fn any(&mut self, node: NodeId) -> Done<R> {
        if let Node::Ident(name) = self.ast.node(node) {
            if let Some(r) = self.local(name, self.ast.position(node)) {
                return Ok(r);
            }
        }
        if let Node::This = self.ast.node(node) {
            if self.f.kind != FuncKind::DerivedConstructor {
                if let Some(r) = self.local(Atom::THIS, u32::MAX) {
                    return Ok(r);
                }
            }
        }
        if let Node::Paren(inner) = self.ast.node(node) {
            return self.any(inner);
        }
        let r = self.temp()?;
        self.to(node, r)?;
        Ok(r)
    }
    /// The same for a value that is used before any other code runs. What an
    /// assignment leaves in a variable can then be taken from there.
    fn last(&mut self, node: NodeId) -> Done<R> {
        let target = match self.unwrap(node) {
            Node::Update {
                prefix: true, expr, ..
            } => expr,
            Node::Assign { target, .. } => target,
            _ => return self.any(node),
        };
        if let Node::Ident(name) = self.unwrap(target) {
            let pos = self.ast.position(target);
            if let (Some(r), Found::Reg { kind, .. }) =
                (self.local(name, pos), self.find_name(name, pos))
            {
                if Self::assignable(kind) {
                    self.effect(node)?;
                    return Ok(r);
                }
            }
        }
        self.any(node)
    }
    /// Whether assigning to a variable of this kind changes it, without a
    /// word about it.
    fn assignable(kind: DeclKind) -> bool {
        matches!(
            kind,
            DeclKind::Var
                | DeclKind::Let
                | DeclKind::Param
                | DeclKind::Function
                | DeclKind::CatchParam
        )
    }
    fn local(&self, name: Atom, pos: u32) -> Option<R> {
        if name == Atom::ARGUMENTS && self.f.kept.is_some() {
            return None;
        }
        match self.find_name(name, pos) {
            Found::Reg { r, kind }
                if !self.needs_look(name, kind) && self.objects_on_the_way(name).is_empty() =>
            {
                Some(r)
            }
            _ => None,
        }
    }
    /// The value in some register, which `later` cannot change under it.
    fn held(&mut self, node: NodeId, later: &[NodeId]) -> Done<R> {
        let r = self.any(node)?;
        if let Node::Ident(name) = self.unwrap(node) {
            if self.local(name, u32::MAX) == Some(r)
                && self.assigned(name)
                && later.iter().any(|&n| self.writes(n, name))
            {
                let t = self.temp()?;
                self.emit(Op::Move { dst: t, src: r });
                return Ok(t);
            }
        }
        Ok(r)
    }
    /// The value a pattern takes apart. In `({ a: x, b: y } = x)` the first
    /// part goes where the whole still is, so the rest has to be read from a
    /// copy.
    fn apart(&mut self, value: NodeId, pattern: NodeId) -> Done<R> {
        let r = self.any(value)?;
        if let Node::Ident(name) = self.unwrap(value) {
            if self.local(name, u32::MAX) == Some(r) && self.fills(pattern, name, &mut 200) {
                let t = self.temp()?;
                self.emit(Op::Move { dst: t, src: r });
                return Ok(t);
            }
        }
        Ok(r)
    }
    /// Whether taking a value apart into a pattern can assign to a register
    /// variable: as one of its targets, or in a key or a default.
    fn fills(&self, pattern: NodeId, name: Atom, budget: &mut u32) -> bool {
        if *budget == 0 {
            return true;
        }
        *budget -= 1;
        let ast = self.ast;
        match ast.node(pattern) {
            Node::Ident(n) => n == name,
            Node::Hole => false,
            Node::Paren(e) | Node::Rest(e) => self.fills(e, name, budget),
            Node::AssignPattern { target, default } => {
                self.fills(target, name, budget) || self.writes_within(default, name, budget)
            }
            Node::PatProp { key, value } => {
                self.writes_within(key, name, budget) || self.fills(value, name, budget)
            }
            Node::ArrayPattern(l) | Node::ObjectPattern(l) => {
                ast.items(l).any(|n| self.fills(n, name, budget))
            }
            _ => self.writes_within(pattern, name, budget),
        }
    }
    fn unwrap(&self, mut node: NodeId) -> Node {
        while let Node::Paren(inner) = self.ast.node(node) {
            node = inner;
        }
        self.ast.node(node)
    }
    fn assigned(&self, _name: Atom) -> bool {
        true
    }
    /// Whether evaluating a node can assign to a register variable. Only code
    /// of this very function can, so the tree tells.
    fn writes(&self, node: NodeId, name: Atom) -> bool {
        let mut budget = 200;
        self.writes_within(node, name, &mut budget)
    }
    fn writes_within(&self, node: NodeId, name: Atom, budget: &mut u32) -> bool {
        if node.is_none() {
            return false;
        }
        if *budget == 0 {
            return true;
        }
        *budget -= 1;
        let ast = self.ast;
        let mut any = |ns: &[NodeId]| ns.iter().any(|&n| self.writes_within(n, name, budget));
        match ast.node(node) {
            Node::Ident(_)
            | Node::This
            | Node::Null
            | Node::True
            | Node::False
            | Node::Num(_)
            | Node::Str(_)
            | Node::BigInt(_)
            | Node::Regex { .. }
            | Node::TemplateStr { .. }
            | Node::Hole
            | Node::Function(_)
            | Node::SuperMember(_)
            | Node::NewTarget
            | Node::ImportMeta => false,
            Node::Template(l)
            | Node::Array(l)
            | Node::Object(l)
            | Node::Seq(l)
            | Node::SuperCall(l) => ast.items(l).any(|n| self.writes_within(n, name, budget)),
            Node::TaggedTemplate { tag, parts } => {
                any(&[tag])
                    || ast
                        .items(parts)
                        .any(|n| self.writes_within(n, name, budget))
            }
            Node::Prop { key, value, .. } => any(&[key, value]),
            Node::Computed(e)
            | Node::Spread(e)
            | Node::OptChain(e)
            | Node::SuperIndex(e)
            | Node::Await(e)
            | Node::Paren(e)
            | Node::Yield(e)
            | Node::YieldStar(e) => any(&[e]),
            Node::Unary { expr, .. } => any(&[expr]),
            Node::Binary { l, r, .. } | Node::Logical { l, r, .. } => any(&[r, l]),
            Node::Cond { test, yes, no } => any(&[test, yes, no]),
            Node::Member { obj, .. }
            | Node::PrivateMember { obj, .. }
            | Node::PrivateIn { obj, .. } => any(&[obj]),
            Node::Index { obj, key, .. } => any(&[obj, key]),
            Node::Call { callee, args, .. } | Node::New { callee, args } => {
                any(&[callee]) || ast.items(args).any(|n| self.writes_within(n, name, budget))
            }
            Node::ImportCall { spec, options, .. } => any(&[spec, options]),
            Node::Update { expr, .. } => match self.unwrap(expr) {
                Node::Ident(n) => n == name,
                _ => any(&[expr]),
            },
            Node::Assign { target, value, .. } => match self.unwrap(target) {
                Node::Ident(n) => n == name || any(&[value]),
                Node::ArrayPattern(_) | Node::ObjectPattern(_) => true,
                _ => any(&[target, value]),
            },
            _ => true,
        }
    }
    /// Whether the code for a node touches its destination only at the very
    /// end, so that the destination may be a variable the node reads.
    fn last_write(&self, node: NodeId) -> bool {
        matches!(
            self.unwrap(node),
            Node::Null
                | Node::True
                | Node::False
                | Node::Num(_)
                | Node::Str(_)
                | Node::Ident(_)
                | Node::This
                | Node::Regex { .. }
                | Node::Binary { .. }
                | Node::Member { opt: false, .. }
                | Node::Index { opt: false, .. }
                | Node::Call { opt: false, .. }
                | Node::New { .. }
                | Node::Await(_)
        )
    }

    /// The value into `dst`.
    fn to(&mut self, node: NodeId, dst: R) -> Done<()> {
        let level = self.deeper()?;
        self.to_inner(node, dst)?;
        self.free_to(level);
        self.depth -= 1;
        Ok(())
    }
    /// One step further into an expression. `a.b.c` and `f()()()` nest as
    /// deep as they are long, and a page must not be able to use up the
    /// stack with them. After a failure nothing more is compiled, so only
    /// success has to count back.
    fn deeper(&mut self) -> Done<u32> {
        self.depth += 1;
        if self.depth > DEEPEST || self.room.is_used_up() {
            return Err(TooBig);
        }
        Ok(self.level())
    }

    fn small_int(&self, node: NodeId) -> Option<i16> {
        match self.unwrap(node) {
            Node::Num(x) => {
                let n = x as i16;
                (f64::from(n) == x && (n != 0 || x.is_sign_positive())).then_some(n)
            }
            Node::Unary {
                op: UnaryOp::Neg,
                expr,
            } => match self.unwrap(expr) {
                Node::Num(x) => {
                    let n = -x;
                    (n != 0.0 && f64::from(n as i16) == n).then_some(n as i16)
                }
                _ => None,
            },
            _ => None,
        }
    }

    fn number(&mut self, x: f64, dst: R) {
        let v = Value::num(x);
        if let Some(n) = v.as_int() {
            self.emit(Op::Int { dst, n });
        } else {
            self.f.consts.push(v);
            let at = self.f.consts.len() as u32 - 1;
            self.emit(Op::Const { dst, at });
        }
    }

    #[allow(clippy::too_many_lines)]
    fn to_inner(&mut self, node: NodeId, dst: R) -> Done<()> {
        let ast = self.ast;
        match ast.node(node) {
            Node::Ident(name) => {
                if name == Atom::UNDEFINED
                    && matches!(self.find_plain(name), Found::Global)
                    && self.objects_on_the_way(name).is_empty()
                {
                    self.emit(Op::Undef { dst });
                    return Ok(());
                }
                self.pos(node);
                self.load(name, ast.position(node), dst, false)?;
            }
            Node::This => self.this(dst)?,
            Node::Null => {
                self.emit(Op::Null { dst });
            }
            Node::True => {
                self.emit(Op::Bool { dst, b: true });
            }
            Node::False => {
                self.emit(Op::Bool { dst, b: false });
            }
            Node::Num(x) => self.number(x, dst),
            Node::Str(atom) => {
                self.emit(Op::Str { dst, atom });
            }
            Node::BigInt(atom) => {
                self.f.bigs.push((atom, Cell::new(Value::UNDEFINED)));
                let at = R::try_from(self.f.bigs.len() - 1).map_err(|_| TooBig)?;
                self.emit(Op::BigInt { dst, at });
            }
            Node::Regex { pattern, flags } => {
                self.pos(node);
                self.f.regexes.push((pattern, flags));
                let at = R::try_from(self.f.regexes.len() - 1).map_err(|_| TooBig)?;
                self.emit(Op::Regex { dst, at });
            }
            Node::Template(parts) => self.template_literal(parts, dst)?,
            Node::TaggedTemplate { tag, parts } => {
                self.pos(node);
                let values: Vec<NodeId> = ast
                    .items(parts)
                    .filter(|&p| !matches!(ast.node(p), Node::TemplateStr { .. }))
                    .collect();
                let at = self.temps(values.len() + 3)?;
                self.callee(tag, at)?;
                let strings = ast
                    .items(parts)
                    .filter_map(|p| match ast.node(p) {
                        Node::TemplateStr { cooked, raw } => Some((cooked, raw)),
                        _ => None,
                    })
                    .collect();
                self.f
                    .templates
                    .push((strings, Cell::new(Value::UNDEFINED)));
                let t = R::try_from(self.f.templates.len() - 1).map_err(|_| TooBig)?;
                self.emit(Op::TemplateObject { dst: at + 2, at: t });
                for (i, &v) in values.iter().enumerate() {
                    self.to(v, at + 3 + i as R)?;
                }
                self.pos(node);
                self.emit(Op::Call {
                    dst,
                    at,
                    argc: values.len() as R + 1,
                });
            }
            Node::Array(items) => self.array(items, dst)?,
            Node::Object(props) => self.object(props, dst)?,
            Node::Function(id) => self.closure(id, dst, NO_NAME)?,
            Node::Class(id) => self.class(id, dst, NO_NAME)?,
            Node::Unary { op, expr } => self.unary(node, op, expr, dst)?,
            Node::Update { inc, prefix, expr } => {
                self.update(node, inc, prefix, expr, Some(dst))?
            }
            Node::Binary { .. } => self.binary(node, dst)?,
            Node::Logical { op, l, r } => {
                self.to(l, dst)?;
                let done = self.label();
                self.emit(match op {
                    LogicalOp::And => Op::JumpIf {
                        want: false,
                        a: dst,
                        to: done,
                    },
                    LogicalOp::Or => Op::JumpIf {
                        want: true,
                        a: dst,
                        to: done,
                    },
                    LogicalOp::Nullish => Op::JumpNullish {
                        want: false,
                        a: dst,
                        to: done,
                    },
                });
                self.to(r, dst)?;
                self.place(done);
            }
            Node::Assign { op, target, value } => self
                .assign(node, op, target, value, Some(dst))
                .map(|_| ())?,
            Node::Cond { test, yes, no } => {
                let (other, done) = (self.label(), self.label());
                self.condition(test, false, other)?;
                self.to(yes, dst)?;
                self.jump(done);
                self.place(other);
                self.to(no, dst)?;
                self.place(done);
            }
            Node::Member { opt, obj, prop } => {
                if let (Some(list), false, Atom::LENGTH) = (self.kept_arguments(obj), opt, prop) {
                    self.pos(node);
                    self.emit(Op::ArgsLength { dst, list });
                    return Ok(());
                }
                let o = self.any(obj)?;
                self.short(opt, o);
                self.pos(node);
                self.field(dst, o, prop)?;
            }
            Node::Index { opt, obj, key } => {
                if let (Some(list), false) = (self.kept_arguments(obj), opt) {
                    if !matches!(ast.node(key), Node::Str(_)) {
                        let key = self.any(key)?;
                        self.pos(node);
                        self.emit(Op::ArgsElem { dst, list, key });
                        return Ok(());
                    }
                }
                let o = self.held(obj, &[key])?;
                self.short(opt, o);
                if let Node::Str(prop) = ast.node(key) {
                    self.pos(node);
                    self.field(dst, o, prop)?;
                } else {
                    let k = self.last(key)?;
                    self.pos(node);
                    self.emit(Op::GetElem {
                        dst,
                        obj: o,
                        key: k,
                    });
                }
            }
            Node::PrivateMember { opt, obj, name } => {
                let o = self.any(obj)?;
                self.short(opt, o);
                let n = self.temp()?;
                self.load(name, u32::MAX, n, false)?;
                self.pos(node);
                self.emit(Op::GetPrivate {
                    dst,
                    obj: o,
                    name: n,
                });
            }
            Node::Call { .. } => self.call(node, dst)?,
            Node::OptChain(inner) => {
                let end = self.label();
                let done = self.label();
                self.f.opt_ends.push(end);
                let t = self.temp()?;
                self.to(inner, t)?;
                self.f.opt_ends.pop();
                self.emit(Op::Move { dst, src: t });
                self.jump(done);
                self.place(end);
                self.emit(Op::Undef { dst });
                self.place(done);
            }
            Node::New { callee, args } => {
                if self.has_spread(args) {
                    let at = self.temps(3)?;
                    self.to(callee, at)?;
                    self.array(args, at + 2)?;
                    self.pos(node);
                    self.emit(Op::NewArray { dst, at });
                } else {
                    let n = ast.len(args);
                    let at = self.temps(2 + n)?;
                    self.to(callee, at)?;
                    for (i, a) in ast.items(args).enumerate() {
                        self.to(a, at + 2 + i as R)?;
                    }
                    self.pos(node);
                    self.emit(Op::New {
                        dst,
                        at,
                        argc: n as R,
                    });
                }
            }
            Node::SuperMember(prop) => {
                let base = self.super_base()?;
                self.emit(Op::Str {
                    dst: base + 2,
                    atom: prop,
                });
                self.emit(Op::SuperBase { base });
                self.pos(node);
                self.emit(Op::GetSuper { dst, base });
            }
            Node::SuperIndex(key) => {
                let base = self.super_base()?;
                self.to(key, base + 2)?;
                self.emit(Op::SuperBase { base });
                self.pos(node);
                self.emit(Op::GetSuper { dst, base });
            }
            Node::SuperCall(args) => {
                let n = ast.len(args);
                let listed = n > 200 || self.has_spread(args);
                let home = self.temp()?;
                let at = self.temps(if listed { 3 } else { 2 + n })?;
                self.load(Atom::HOME, u32::MAX, home, false)?;
                self.load(Atom::NEW_TARGET, u32::MAX, at + 1, false)?;
                // Found before the arguments are worked out, which may change
                // it, and looked at after that.
                self.emit(Op::SuperParent { dst: at, home });
                let r = self.temp()?;
                if listed {
                    self.array(args, at + 2)?;
                    self.pos(node);
                    self.emit(Op::SuperCall { dst: r, at });
                } else {
                    for (i, a) in ast.items(args).enumerate() {
                        self.to(a, at + 2 + i as R)?;
                    }
                    self.pos(node);
                    let argc = n as R;
                    self.emit(Op::SuperNew { dst: r, at, argc });
                }
                self.bind_this(r)?;
                if !self.f.bare {
                    self.emit(Op::InitFields { this: r, home });
                }
                self.emit(Op::Move { dst, src: r });
            }
            Node::NewTarget => {
                if matches!(self.find_plain(Atom::NEW_TARGET), Found::Global) {
                    self.emit(Op::NewTarget { dst });
                } else {
                    self.load(Atom::NEW_TARGET, u32::MAX, dst, false)?;
                }
            }
            Node::ImportMeta => {
                self.emit(Op::ImportMeta { dst });
            }
            Node::ImportCall {
                phase,
                spec,
                options,
            } => {
                let s = self.temp()?;
                self.to(spec, s)?;
                let o = self.temp()?;
                if options.is_none() {
                    self.emit(Op::Undef { dst: o });
                } else {
                    self.to(options, o)?;
                }
                self.pos(node);
                self.emit(Op::ImportCall {
                    phase,
                    dst,
                    spec: s,
                    options: o,
                });
            }
            Node::PrivateIn { name, obj } => {
                let o = self.any(obj)?;
                let n = self.temp()?;
                self.load(name, u32::MAX, n, false)?;
                self.pos(node);
                self.emit(Op::HasPrivate {
                    dst,
                    obj: o,
                    name: n,
                });
            }
            Node::Seq(list) => {
                let n = ast.len(list);
                for (i, e) in ast.items(list).enumerate() {
                    if i + 1 == n {
                        self.to(e, dst)?;
                    } else {
                        self.effect(e)?;
                    }
                }
            }
            Node::Yield(arg) => {
                let r = self.temp()?;
                if arg.is_none() {
                    self.emit(Op::Undef { dst: r });
                } else {
                    self.to(arg, r)?;
                }
                self.pos(node);
                self.yield_value(r)?;
                self.emit(Op::Move { dst, src: r });
            }
            Node::YieldStar(arg) => self.delegate(node, arg, dst)?,
            Node::Await(arg) => {
                let r = self.any(arg)?;
                self.pos(node);
                self.emit(Op::Await { dst, src: r });
            }
            Node::Paren(inner) => self.to_inner(inner, dst)?,
            _ => {
                self.emit(Op::Fail { why: 3, site: 0 });
            }
        }
        Ok(())
    }

    /// `?.`: leaves the chain when there is nothing to go on with.
    fn short(&mut self, opt: bool, r: R) {
        if opt {
            if let Some(&end) = self.f.opt_ends.last() {
                self.emit(Op::JumpNullish {
                    want: true,
                    a: r,
                    to: end,
                });
            }
        }
    }
    fn field(&mut self, dst: R, obj: R, prop: Atom) -> Done<()> {
        if prop.is_index() {
            let key = self.temp()?;
            self.emit(Op::Int {
                dst: key,
                n: prop.index().unwrap_or(0) as i32,
            });
            self.emit(Op::GetElem { dst, obj, key });
            return Ok(());
        }
        let site = self.site(prop)?;
        self.emit(if prop == Atom::LENGTH {
            Op::GetLength { dst, obj, site }
        } else {
            Op::GetField { dst, obj, site }
        });
        Ok(())
    }

    fn this(&mut self, dst: R) -> Done<()> {
        match self.find_plain(Atom::THIS) {
            Found::Global => {
                self.emit(Op::This { dst });
            }
            Found::Reg { r, .. } => {
                if self.f.kind == FuncKind::DerivedConstructor {
                    self.emit(Op::CheckThis { a: r });
                }
                if r != dst {
                    self.emit(Op::Move { dst, src: r });
                }
            }
            _ => self.load(Atom::THIS, u32::MAX, dst, false)?,
        }
        Ok(())
    }
    /// `this` after `super()`; twice is an error.
    fn bind_this(&mut self, r: R) -> Done<()> {
        let t = self.temp()?;
        match self.find_plain(Atom::THIS) {
            Found::Reg { r: this, .. } => {
                self.emit(Op::Move { dst: t, src: this });
            }
            Found::Slot { depth, slot, .. } => {
                self.emit(Op::GetVar {
                    dst: t,
                    depth,
                    slot,
                });
            }
            _ => return Ok(()),
        }
        self.emit(Op::RequireObject { a: t, why: 100 });
        self.init_name(Atom::THIS, r)
    }
    /// Three registers: this, home object, and one for the key.
    fn super_base(&mut self) -> Done<R> {
        let base = self.temps(3)?;
        self.this(base)?;
        self.load(Atom::HOME, u32::MAX, base + 1, false)?;
        Ok(base)
    }

    fn has_spread(&self, list: List) -> bool {
        self.ast
            .items(list)
            .any(|a| matches!(self.ast.node(a), Node::Spread(_)))
    }

    fn template_literal(&mut self, parts: List, dst: R) -> Done<()> {
        let ast = self.ast;
        let mut regs = Vec::new();
        let first = self.level() as R;
        for p in ast.items(parts) {
            match ast.node(p) {
                Node::TemplateStr { cooked, .. } => {
                    if cooked != Atom::EMPTY {
                        let r = self.temp()?;
                        self.emit(Op::Str {
                            dst: r,
                            atom: cooked,
                        });
                        regs.push(r);
                    }
                }
                _ => {
                    let r = self.temp()?;
                    self.to(p, r)?;
                    self.pos(p);
                    self.emit(Op::ToStr { dst: r, a: r });
                    regs.push(r);
                }
            }
        }
        match regs.len() {
            0 => self.emit(Op::Str {
                dst,
                atom: Atom::EMPTY,
            }),
            1 => self.emit(Op::Move { dst, src: first }),
            n => self.emit(Op::Concat {
                dst,
                first,
                n: n as R,
            }),
        };
        Ok(())
    }

    /// The constant a node stands for, if it is one that can be prepared.
    fn constant(&mut self, node: NodeId) -> Option<Value> {
        Some(match self.ast.node(node) {
            Node::Num(x) => Value::num(x),
            Node::Str(a) => Value::string(self.vm.heap.name(a)),
            Node::True => Value::TRUE,
            Node::False => Value::FALSE,
            Node::Null => Value::NULL,
            Node::Unary {
                op: UnaryOp::Neg,
                expr,
            } => match self.ast.node(expr) {
                Node::Num(x) => Value::num(-x),
                _ => return None,
            },
            _ => return None,
        })
    }

    fn array(&mut self, items: List, dst: R) -> Done<()> {
        let ast = self.ast;
        let n = ast.len(items);
        let plain = ast
            .items(items)
            .all(|i| !matches!(ast.node(i), Node::Hole | Node::Spread(_)));
        if plain && n >= 4 {
            let mut values = Vec::with_capacity(n);
            for i in ast.items(items) {
                // An index string has no constant string of its own to keep.
                if matches!(ast.node(i), Node::Str(a) if a.is_index()) {
                    break;
                }
                let Some(v) = self.constant(i) else { break };
                values.push(v);
            }
            if values.len() == n {
                self.f.arrays.push(values);
                let at = self.f.arrays.len() as u32 - 1;
                self.emit(Op::ArrayConst { dst, at });
                return Ok(());
            }
        }
        let level = self.level();
        if plain && n <= 64 {
            let first = self.temps(n)?;
            for (i, item) in ast.items(items).enumerate() {
                self.to(item, first + i as R)?;
            }
            self.emit(Op::ArrayOf {
                dst,
                first,
                n: n as R,
            });
            self.free_to(level);
            return Ok(());
        }
        let arr = self.temp()?;
        self.emit(Op::ArrayOf {
            dst: arr,
            first: 0,
            n: 0,
        });
        for item in ast.items(items) {
            let level = self.level();
            match ast.node(item) {
                Node::Hole => {
                    self.emit(Op::ArrayHole { arr });
                }
                Node::Spread(e) => {
                    let r = self.any(e)?;
                    self.pos(e);
                    self.emit(Op::ArraySpread { arr, src: r });
                }
                _ => {
                    let r = self.any(item)?;
                    self.emit(Op::ArrayPush { arr, src: r });
                }
            }
            self.free_to(level);
        }
        self.emit(Op::Move { dst, src: arr });
        self.free_to(level);
        Ok(())
    }

    fn object(&mut self, props: List, dst: R) -> Done<()> {
        let ast = self.ast;
        let all: Vec<Node> = ast.items(props).map(|p| ast.node(p)).collect();
        // Different plain names with plain values: worked out side by side and
        // made into an object in one step.
        let mut keys = Vec::with_capacity(all.len());
        for p in &all {
            let Node::Prop {
                kind: PropKind::Init,
                key,
                ..
            } = p
            else {
                break;
            };
            let Node::Str(k) = ast.node(*key) else { break };
            if k.is_index() || (keys.len() < 40 && keys.contains(&k)) {
                break;
            }
            keys.push(k);
        }
        if !all.is_empty() && keys.len() == all.len() && all.len() <= 40 {
            let first = self.temps(all.len())?;
            for (i, p) in all.iter().enumerate() {
                if let Node::Prop { value, .. } = p {
                    self.named(*value, first + i as R, Name::Known(keys[i]))?;
                }
            }
            self.f.literals.push(Literal {
                keys,
                shape: Cell::new(ShapeId::NONE),
            });
            let at = R::try_from(self.f.literals.len() - 1).map_err(|_| TooBig)?;
            self.emit(Op::ObjectOf { dst, first, at });
            return Ok(());
        }
        let obj = self.temp()?;
        self.emit(Op::NewObject { dst: obj });
        for p in all {
            let level = self.level();
            match p {
                Node::Spread(e) => {
                    let r = self.any(e)?;
                    self.emit(Op::CopyProps { obj, src: r, n: 0 });
                }
                Node::Prop {
                    kind: PropKind::Proto,
                    value,
                    ..
                } => {
                    let r = self.any(value)?;
                    self.emit(Op::SetProto { obj, src: r });
                }
                Node::Prop {
                    kind: PropKind::Init,
                    key,
                    value,
                } => {
                    if let Node::Str(k) = ast.node(key) {
                        let r = self.temp()?;
                        self.named(value, r, Name::Known(k))?;
                        if k.is_index() {
                            let key = self.temp()?;
                            // The number leads to the same place as its text,
                            // which would have to be made and read again.
                            match k.index().and_then(|i| i32::try_from(i).ok()) {
                                Some(n) => self.emit(Op::Int { dst: key, n }),
                                None => self.emit(Op::Str { dst: key, atom: k }),
                            };
                            self.emit(Op::InitElem { obj, key, src: r });
                        } else {
                            let site = self.site(k)?;
                            self.emit(Op::InitField { obj, src: r, site });
                        }
                    } else {
                        let k = self.key(key)?;
                        let r = self.temp()?;
                        self.named(value, r, Name::Key(k, 0))?;
                        self.emit(Op::InitElem {
                            obj,
                            key: k,
                            src: r,
                        });
                    }
                }
                Node::Prop { kind, key, value } => {
                    let what = match kind {
                        PropKind::Get => 1,
                        PropKind::Set => 2,
                        _ => 0,
                    };
                    self.method(obj, key, value, what, true)?;
                }
                _ => {}
            }
            self.free_to(level);
        }
        self.emit(Op::Move { dst, src: obj });
        Ok(())
    }

    /// A property key as a register holding a string, number or symbol.
    fn key(&mut self, key: NodeId) -> Done<R> {
        let r = self.temp()?;
        match self.ast.node(key) {
            Node::Computed(e) => {
                self.to(e, r)?;
                self.pos(e);
                self.emit(Op::ToKey { dst: r, a: r });
            }
            Node::Str(atom) => {
                self.emit(Op::Str { dst: r, atom });
            }
            _ => self.to(key, r)?,
        }
        Ok(r)
    }

    /// A method or accessor of an object literal or class.
    fn method(
        &mut self,
        obj: R,
        key: NodeId,
        value: NodeId,
        what: u8,
        enumerable: bool,
    ) -> Done<()> {
        let k = self.key(key)?;
        let func = self.temp()?;
        if let Node::Function(id) = self.ast.node(value) {
            let name = match (self.ast.node(key), what) {
                (Node::Str(a), 0) => Name::Known(a),
                _ => Name::Key(k, u16::from(what)),
            };
            self.closure(id, func, Some(name))?;
        }
        self.emit(Op::InitMethod {
            what: what | if enumerable { 4 } else { 0 },
            obj,
            key: k,
            func,
        });
        Ok(())
    }

    fn closure(&mut self, id: FuncId, dst: R, name: Option<Name>) -> Done<()> {
        let own = self.ast.func(id).info.name;
        let known = match name {
            _ if !own.is_none() => own,
            Some(Name::Known(a)) => a,
            _ => Atom::NONE,
        };
        let func = self.nested(id, known)?;
        self.emit(Op::Closure { dst, func });
        if let (Some(Name::Key(key, what)), true) = (name, own.is_none()) {
            self.emit(Op::NameFunc {
                func: dst,
                key,
                what,
            });
        }
        Ok(())
    }

    /// Compiles a value that takes a name if it is a function without one.
    fn named(&mut self, node: NodeId, dst: R, name: Name) -> Done<()> {
        match self.ast.node(node) {
            Node::Function(id) => self.closure(id, dst, Some(name)),
            Node::Class(id) => self.class(id, dst, Some(name)),
            Node::Paren(inner)
                if matches!(self.ast.node(inner), Node::Function(_) | Node::Class(_)) =>
            {
                self.named(inner, dst, name)
            }
            _ => self.to(node, dst),
        }
    }

    fn unary(&mut self, node: NodeId, op: UnaryOp, expr: NodeId, dst: R) -> Done<()> {
        match op {
            UnaryOp::Neg => {
                if let Node::Num(x) = self.unwrap(expr) {
                    self.number(-x, dst);
                    return Ok(());
                }
                let a = self.any(expr)?;
                self.pos(node);
                self.emit(Op::Neg { dst, a });
            }
            UnaryOp::Plus => {
                let a = self.any(expr)?;
                self.pos(node);
                self.emit(Op::Plus { dst, a });
            }
            UnaryOp::BitNot => {
                let a = self.any(expr)?;
                self.pos(node);
                self.emit(Op::BitNot { dst, a });
            }
            UnaryOp::Not => match self.unwrap(expr) {
                Node::Num(x) => {
                    self.emit(Op::Bool {
                        dst,
                        b: x == 0.0 || x.is_nan(),
                    });
                }
                _ => {
                    let a = self.any(expr)?;
                    self.emit(Op::Not { dst, a });
                }
            },
            UnaryOp::Typeof => {
                if let Node::Ident(name) = self.unwrap(expr) {
                    if self.local(name, self.ast.position(expr)).is_none() {
                        self.pos(expr);
                        let r = self.temp()?;
                        self.load(name, self.ast.position(expr), r, true)?;
                        self.emit(Op::Typeof { dst, a: r });
                        return Ok(());
                    }
                }
                let a = self.any(expr)?;
                self.emit(Op::Typeof { dst, a });
            }
            UnaryOp::Void => {
                self.effect(expr)?;
                self.emit(Op::Undef { dst });
            }
            UnaryOp::Delete => self.delete(expr, dst)?,
        }
        Ok(())
    }

    fn delete(&mut self, expr: NodeId, dst: R) -> Done<()> {
        self.pos(expr);
        match self.ast.node(expr) {
            Node::Paren(e) => self.delete(e, dst)?,
            Node::OptChain(inner) => {
                let (end, done) = (self.label(), self.label());
                self.f.opt_ends.push(end);
                self.delete(inner, dst)?;
                self.f.opt_ends.pop();
                self.jump(done);
                self.place(end);
                self.emit(Op::Bool { dst, b: true });
                self.place(done);
            }
            Node::Member { opt, obj, prop } => {
                let o = self.any(obj)?;
                self.short(opt, o);
                let site = self.site(prop)?;
                self.emit(Op::DeleteField { dst, obj: o, site });
            }
            Node::Index { opt, obj, key } => {
                let o = self.held(obj, &[key])?;
                self.short(opt, o);
                let k = self.any(key)?;
                self.emit(Op::DeleteElem {
                    dst,
                    obj: o,
                    key: k,
                });
            }
            Node::SuperMember(_) | Node::SuperIndex(_) => {
                let t = self.temp()?;
                self.this(t)?;
                if let Node::SuperIndex(k) = self.ast.node(expr) {
                    self.effect(k)?;
                }
                self.emit(Op::Fail { why: 4, site: 0 });
            }
            Node::Ident(name) => {
                let end = self.label();
                if let Some(obj) = self.dynamic(name)? {
                    let plain = self.label();
                    self.emit(Op::JumpUndef {
                        want: true,
                        a: obj,
                        to: plain,
                    });
                    let site = self.site(name)?;
                    self.emit(Op::DeleteField { dst, obj, site });
                    self.jump(end);
                    self.place(plain);
                }
                if matches!(self.find_plain(name), Found::Global) {
                    let site = self.site(name)?;
                    self.emit(Op::DeleteName { dst, site });
                } else {
                    self.emit(Op::Bool { dst, b: false });
                }
                self.place(end);
            }
            _ => {
                self.effect(expr)?;
                self.emit(Op::Bool { dst, b: true });
            }
        }
        Ok(())
    }

    /// A chain of operators that leans to the left is walked, not recursed
    /// into: programs that build a text out of thousands of pieces exist.
    fn binary(&mut self, node: NodeId, dst: R) -> Done<()> {
        let mut spine = Vec::new();
        let mut at = node;
        while let Node::Binary { op, l, r } = self.ast.node(at) {
            spine.push((at, op, r));
            at = l;
        }
        spine.reverse();
        let later: Vec<NodeId> = spine.iter().take(4).map(|s| s.2).collect();
        let mut acc = self.held(at, &later)?;
        let work = self.temp()?;
        let n = spine.len();
        for (i, (node, op, r)) in spine.into_iter().enumerate() {
            let out = if i + 1 == n { dst } else { work };
            let level = self.level();
            self.operate(node, op, out, acc, r)?;
            self.free_to(level);
            acc = out;
        }
        Ok(())
    }
    /// `out = a op b`
    fn operate(&mut self, node: NodeId, op: BinOp, dst: R, a: R, b: NodeId) -> Done<()> {
        if let Some(n) = self.small_int(b) {
            let quick = match op {
                BinOp::Add => Some(Op::AddI { dst, a, n }),
                BinOp::Sub => Some(Op::SubI { dst, a, n }),
                BinOp::Mul => Some(Op::MulI { dst, a, n }),
                BinOp::BitAnd => Some(Op::BitAndI { dst, a, n }),
                BinOp::BitOr => Some(Op::BitOrI { dst, a, n }),
                BinOp::Shl => Some(Op::ShlI { dst, a, n }),
                BinOp::Shr => Some(Op::ShrI { dst, a, n }),
                BinOp::UShr => Some(Op::UShrI { dst, a, n }),
                _ => None,
            };
            if let Some(op) = quick {
                self.pos(node);
                self.emit(op);
                return Ok(());
            }
        }
        let b = self.last(b)?;
        self.pos(node);
        self.plain_op(op, dst, a, b);
        Ok(())
    }
    fn plain_op(&mut self, op: BinOp, dst: R, a: R, b: R) {
        self.emit(match op {
            BinOp::Add => Op::Add { dst, a, b },
            BinOp::Sub => Op::Sub { dst, a, b },
            BinOp::Mul => Op::Mul { dst, a, b },
            BinOp::Div => Op::Div { dst, a, b },
            BinOp::Mod => Op::Mod { dst, a, b },
            BinOp::Exp => Op::Exp { dst, a, b },
            BinOp::BitAnd => Op::BitAnd { dst, a, b },
            BinOp::BitOr => Op::BitOr { dst, a, b },
            BinOp::BitXor => Op::BitXor { dst, a, b },
            BinOp::Shl => Op::Shl { dst, a, b },
            BinOp::Shr => Op::Shr { dst, a, b },
            BinOp::UShr => Op::UShr { dst, a, b },
            BinOp::Eq => Op::Eq { dst, a, b },
            BinOp::Ne => Op::Ne { dst, a, b },
            BinOp::StrictEq => Op::StrictEq { dst, a, b },
            BinOp::StrictNe => Op::StrictNe { dst, a, b },
            BinOp::Lt => Op::Lt { dst, a, b },
            BinOp::Le => Op::Le { dst, a, b },
            BinOp::Gt => Op::Gt { dst, a, b },
            BinOp::Ge => Op::Ge { dst, a, b },
            BinOp::In => Op::In { dst, a, b },
            BinOp::Instanceof => Op::InstanceOf { dst, a, b },
        });
    }

    /// Jumps to `to` when the truth of a node is `want`, else goes on.
    fn condition(&mut self, node: NodeId, want: bool, to: Label) -> Done<()> {
        self.deeper()?;
        self.condition_inner(node, want, to)?;
        self.depth -= 1;
        Ok(())
    }
    fn condition_inner(&mut self, node: NodeId, want: bool, to: Label) -> Done<()> {
        let level = self.level();
        match self.ast.node(node) {
            Node::Paren(e) => self.condition(e, want, to)?,
            Node::True => {
                if want {
                    self.jump(to);
                }
            }
            Node::False | Node::Null => {
                if !want {
                    self.jump(to);
                }
            }
            Node::Num(x) => {
                if (x != 0.0 && !x.is_nan()) == want {
                    self.jump(to);
                }
            }
            Node::Unary {
                op: UnaryOp::Not,
                expr,
            } => self.condition(expr, !want, to)?,
            Node::Logical {
                op: LogicalOp::And,
                l,
                r,
            } => {
                if want {
                    let skip = self.label();
                    self.condition(l, false, skip)?;
                    self.condition(r, true, to)?;
                    self.place(skip);
                } else {
                    self.condition(l, false, to)?;
                    self.condition(r, false, to)?;
                }
            }
            Node::Logical {
                op: LogicalOp::Or,
                l,
                r,
            } => {
                if want {
                    self.condition(l, true, to)?;
                    self.condition(r, true, to)?;
                } else {
                    let skip = self.label();
                    self.condition(l, true, skip)?;
                    self.condition(r, false, to)?;
                    self.place(skip);
                }
            }
            Node::Binary { op, l, r }
                if matches!(
                    op,
                    BinOp::Lt
                        | BinOp::Le
                        | BinOp::Gt
                        | BinOp::Ge
                        | BinOp::Eq
                        | BinOp::Ne
                        | BinOp::StrictEq
                        | BinOp::StrictNe
                ) =>
            {
                let nullish = |s: &Self, n: NodeId| s.ast.node(n) == Node::Null;
                if matches!(op, BinOp::Eq | BinOp::Ne) && (nullish(self, r) || nullish(self, l)) {
                    let a = self.any(if nullish(self, r) { l } else { r })?;
                    self.emit(Op::JumpNullish {
                        want: (op == BinOp::Eq) == want,
                        a,
                        to,
                    });
                    self.free_to(level);
                    return Ok(());
                }
                let a = self.held(l, &[r])?;
                let small = self.small_int(r);
                let test = match (op, small) {
                    (BinOp::Lt, Some(n)) => Op::TestLtI { want, a, n },
                    (BinOp::Le, Some(n)) => Op::TestLeI { want, a, n },
                    (BinOp::Gt, Some(n)) => Op::TestGtI { want, a, n },
                    (BinOp::Ge, Some(n)) => Op::TestGeI { want, a, n },
                    (BinOp::StrictEq, Some(n)) => Op::TestStrictEqI { want, a, n },
                    (BinOp::StrictNe, Some(n)) => Op::TestStrictEqI { want: !want, a, n },
                    _ => {
                        let b = self.last(r)?;
                        match op {
                            BinOp::Lt => Op::TestLt { want, a, b },
                            BinOp::Le => Op::TestLe { want, a, b },
                            BinOp::Gt => Op::TestGt { want, a, b },
                            BinOp::Ge => Op::TestGe { want, a, b },
                            BinOp::Eq => Op::TestEq { want, a, b },
                            BinOp::Ne => Op::TestEq { want: !want, a, b },
                            BinOp::StrictEq => Op::TestStrictEq { want, a, b },
                            _ => Op::TestStrictEq { want: !want, a, b },
                        }
                    }
                };
                self.pos(node);
                self.emit(test);
                self.jump(to);
            }
            _ => {
                let a = self.any(node)?;
                self.emit(Op::JumpIf { want, a, to });
            }
        }
        self.free_to(level);
        Ok(())
    }

    /// Evaluates for what it does, not for its value.
    fn effect(&mut self, node: NodeId) -> Done<()> {
        self.deeper()?;
        self.effect_inner(node)?;
        self.depth -= 1;
        Ok(())
    }
    fn effect_inner(&mut self, node: NodeId) -> Done<()> {
        let level = self.level();
        match self.ast.node(node) {
            Node::Paren(e) => self.effect(e)?,
            Node::Update { inc, expr, .. } => self.update(node, inc, true, expr, None)?,
            Node::Assign { op, target, value } => {
                self.assign(node, op, target, value, None)?;
            }
            Node::Seq(list) => {
                for e in self.ast.items(list) {
                    self.effect(e)?;
                }
            }
            Node::Logical { op, l, r } => {
                let done = self.label();
                match op {
                    LogicalOp::And => self.condition(l, false, done)?,
                    LogicalOp::Or => self.condition(l, true, done)?,
                    LogicalOp::Nullish => {
                        let a = self.any(l)?;
                        self.emit(Op::JumpNullish {
                            want: false,
                            a,
                            to: done,
                        });
                    }
                }
                self.effect(r)?;
                self.place(done);
            }
            Node::Cond { test, yes, no } => {
                let (other, done) = (self.label(), self.label());
                self.condition(test, false, other)?;
                self.effect(yes)?;
                self.jump(done);
                self.place(other);
                self.effect(no)?;
                self.place(done);
            }
            Node::Unary {
                op: UnaryOp::Not | UnaryOp::Void,
                expr,
            } => self.effect(expr)?,
            Node::Num(_)
            | Node::Str(_)
            | Node::True
            | Node::False
            | Node::Null
            | Node::Function(_) => {}
            _ => {
                let t = self.temp()?;
                self.to(node, t)?;
            }
        }
        self.free_to(level);
        Ok(())
    }

    // ---- Assigning ----

    fn make_ref(&mut self, target: NodeId, early: bool) -> Done<Ref> {
        self.make_ref_before(target, early, &[])
    }
    /// Works out the parts of an assignment target, holding them against
    /// what `later` might change.
    fn make_ref_before(&mut self, target: NodeId, early: bool, later: &[NodeId]) -> Done<Ref> {
        Ok(match self.ast.node(target) {
            Node::Paren(e) => self.make_ref_before(e, early, later)?,
            Node::Ident(name) => self.name_ref(name, early)?,
            Node::Member { obj, prop, .. } => {
                let obj = self.held(obj, later)?;
                if prop.is_index() {
                    let key = self.temp()?;
                    self.emit(Op::Str {
                        dst: key,
                        atom: prop,
                    });
                    Ref::Index { obj, key }
                } else {
                    Ref::Member { obj, prop }
                }
            }
            Node::Index { obj, key, .. } => {
                let mut all = vec![key];
                all.extend_from_slice(later);
                let obj = self.held(obj, &all)?;
                match self.ast.node(key) {
                    Node::Str(prop) if !prop.is_index() => Ref::Member { obj, prop },
                    _ => Ref::Index {
                        obj,
                        key: self.held(key, later)?,
                    },
                }
            }
            Node::PrivateMember { obj, name, .. } => {
                let obj = self.held(obj, later)?;
                let r = self.temp()?;
                self.load(name, u32::MAX, r, false)?;
                Ref::Private { obj, name: r }
            }
            Node::SuperMember(prop) => {
                let base = self.super_base()?;
                self.emit(Op::Str {
                    dst: base + 2,
                    atom: prop,
                });
                self.emit(Op::SuperBase { base });
                Ref::Super { base }
            }
            Node::SuperIndex(key) => {
                let base = self.super_base()?;
                self.to(key, base + 2)?;
                self.emit(Op::SuperBase { base });
                Ref::Super { base }
            }
            Node::ArrayPattern(_) | Node::ObjectPattern(_) => Ref::Pattern(target),
            _ => {
                self.effect(target)?;
                self.emit(Op::Fail { why: 3, site: 0 });
                Ref::Bad
            }
        })
    }
    /// Reads what a reference stands for.
    fn read_ref(&mut self, r: Ref, dst: R, pos: u32) -> Done<()> {
        match r {
            Ref::Name { name, dynamic, .. } => {
                if let Some(obj) = dynamic {
                    let (plain, done) = (self.label(), self.label());
                    self.emit(Op::JumpUndef {
                        want: true,
                        a: obj,
                        to: plain,
                    });
                    let site = self.site(name)?;
                    self.emit(Op::GetWith { dst, obj, site });
                    self.jump(done);
                    self.place(plain);
                    self.load_plain(name, pos, dst, false)?;
                    self.place(done);
                } else {
                    self.load_plain(name, pos, dst, false)?;
                }
            }
            Ref::Member { obj, prop } => self.field(dst, obj, prop)?,
            Ref::Index { obj, key } => {
                self.emit(Op::GetElem { dst, obj, key });
            }
            Ref::Private { obj, name } => {
                self.emit(Op::GetPrivate { dst, obj, name });
            }
            Ref::Super { base } => {
                self.emit(Op::GetSuper { dst, base });
            }
            _ => {}
        }
        Ok(())
    }

    /// Returns the register holding the assigned value, if one was wanted.
    fn assign(
        &mut self,
        node: NodeId,
        op: AssignOp,
        target: NodeId,
        value: NodeId,
        dst: Option<R>,
    ) -> Done<()> {
        let name = match self.ast.node(target) {
            Node::Ident(n) => Some(n),
            _ => None,
        };
        let tpos = self.ast.position(target);
        // A register variable: often the value can be worked out in place.
        if let Some(n) = name.or(match self.unwrap(target) {
            Node::Ident(n) => Some(n),
            _ => None,
        }) {
            if let Found::Reg { r, kind } = self.find_name(n, tpos) {
                let free = Self::assignable(kind);
                if free && !self.needs_look(n, kind) && self.objects_on_the_way(n).is_empty() {
                    match op {
                        AssignOp::Set => {
                            if self.last_write(value) {
                                self.to(value, r)?;
                            } else {
                                let t = self.temp()?;
                                match name {
                                    Some(n) => self.named(value, t, Name::Known(n))?,
                                    None => self.to(value, t)?,
                                }
                                self.emit(Op::Move { dst: r, src: t });
                            }
                        }
                        AssignOp::Bin(op) => {
                            let a = self.held(target, &[value])?;
                            self.operate(node, op, r, a, value)?;
                        }
                        AssignOp::Logical(op) => {
                            let done = self.label();
                            self.emit(Self::skip(op, r, done));
                            let t = self.temp()?;
                            match name {
                                Some(n) => self.named(value, t, Name::Known(n))?,
                                None => self.to(value, t)?,
                            }
                            self.emit(Op::Move { dst: r, src: t });
                            self.place(done);
                        }
                    }
                    if let Some(dst) = dst {
                        if dst != r {
                            self.emit(Op::Move { dst, src: r });
                        }
                    }
                    return Ok(());
                }
            }
        }
        let simple = matches!(
            self.ast.node(value),
            Node::Num(_) | Node::Str(_) | Node::Function(_) | Node::True | Node::False | Node::Null
        );
        let later = [value];
        let target_ref = self.make_ref_before(target, !simple, &later)?;
        match op {
            AssignOp::Set => {
                let v = match name {
                    Some(n) => {
                        let v = self.temp()?;
                        self.named(value, v, Name::Known(n))?;
                        v
                    }
                    None if matches!(target_ref, Ref::Pattern(_)) => self.apart(value, target)?,
                    None => self.last(value)?,
                };
                self.f.last_pos = u32::MAX;
                self.pos(node);
                if name.is_some() {
                    self.f.last_pos = tpos;
                }
                self.store(target_ref, v, Mode::Assign)?;
                self.f.last_pos = u32::MAX;
                if let Some(dst) = dst {
                    self.emit(Op::Move { dst, src: v });
                }
            }
            AssignOp::Bin(op) => {
                let old = self.temps(2)?;
                if let Ref::Index { key, obj } = target_ref {
                    let r = Ref::Index { obj, key: old + 1 };
                    self.pos(node);
                    self.emit(Op::GetElemOnce { dst: old, obj, key });
                    self.operate(node, op, old, old, value)?;
                    self.store(r, old, Mode::Assign)?;
                } else {
                    self.pos(node);
                    self.read_ref(target_ref, old, tpos)?;
                    self.operate(node, op, old, old, value)?;
                    self.f.last_pos = tpos;
                    self.store(target_ref, old, Mode::Assign)?;
                    self.f.last_pos = u32::MAX;
                }
                if let Some(dst) = dst {
                    self.emit(Op::Move { dst, src: old });
                }
            }
            AssignOp::Logical(op) => {
                let v = self.temps(2)?;
                self.pos(node);
                let mut target_ref = target_ref;
                if let Ref::Index { key, obj } = target_ref {
                    self.emit(Op::GetElemOnce { dst: v, obj, key });
                    target_ref = Ref::Index { obj, key: v + 1 };
                } else {
                    self.read_ref(target_ref, v, tpos)?;
                }
                let done = self.label();
                self.emit(Self::skip(op, v, done));
                match name {
                    Some(n) => self.named(value, v, Name::Known(n))?,
                    None => self.to(value, v)?,
                }
                self.f.last_pos = if name.is_some() { tpos } else { u32::MAX };
                self.store(target_ref, v, Mode::Assign)?;
                self.f.last_pos = u32::MAX;
                self.place(done);
                if let Some(dst) = dst {
                    self.emit(Op::Move { dst, src: v });
                }
            }
        }
        Ok(())
    }
    fn skip(op: LogicalOp, a: R, to: Label) -> Op {
        match op {
            LogicalOp::And => Op::JumpIf { want: false, a, to },
            LogicalOp::Or => Op::JumpIf { want: true, a, to },
            LogicalOp::Nullish => Op::JumpNullish { want: false, a, to },
        }
    }

    fn update(
        &mut self,
        node: NodeId,
        inc: bool,
        prefix: bool,
        expr: NodeId,
        dst: Option<R>,
    ) -> Done<()> {
        let n = if inc { 1 } else { -1 };
        self.pos(node);
        if let Node::Ident(name) = self.unwrap(expr) {
            if let Found::Reg { r, kind } = self.find_name(name, self.ast.position(expr)) {
                let free = Self::assignable(kind);
                if free && !self.needs_look(name, kind) && self.objects_on_the_way(name).is_empty()
                {
                    match dst {
                        Some(dst) if !prefix && dst != r => {
                            self.emit(Op::ToNumeric { dst, a: r });
                            self.emit(Op::Inc { dst: r, a: dst, n });
                        }
                        Some(dst) if !prefix => {
                            // `x = x++` leaves x as a number.
                            self.emit(Op::ToNumeric { dst, a: r });
                        }
                        _ => {
                            self.emit(Op::Inc { dst: r, a: r, n });
                            if let Some(dst) = dst {
                                if dst != r {
                                    self.emit(Op::Move { dst, src: r });
                                }
                            }
                        }
                    }
                    return Ok(());
                }
            }
        }
        let mut target = self.make_ref(expr, true)?;
        // The old value, the key if there is one, and the new value.
        let old = self.temps(3)?;
        let new = old + 2;
        if let Ref::Index { obj, key } = target {
            self.emit(Op::GetElemOnce { dst: old, obj, key });
            target = Ref::Index { obj, key: old + 1 };
        } else {
            self.read_ref(target, old, self.ast.position(expr))?;
        }
        if !prefix {
            self.emit(Op::ToNumeric { dst: old, a: old });
        }
        self.emit(Op::Inc {
            dst: new,
            a: old,
            n,
        });
        self.f.last_pos = self.ast.position(expr);
        self.store(target, new, Mode::Assign)?;
        self.f.last_pos = u32::MAX;
        if let Some(dst) = dst {
            self.emit(Op::Move {
                dst,
                src: if prefix { new } else { old },
            });
        }
        Ok(())
    }

    /// Takes a value apart into a pattern, or stores it in a plain target.
    fn bind(&mut self, target: NodeId, src: R, mode: Mode) -> Done<()> {
        let level = self.level();
        match self.ast.node(target) {
            Node::Ident(name) if mode == Mode::Init => {
                self.init_name(name, src)?;
                // The defaults further on in the same pattern may use it.
                if let Some(c) = self
                    .f
                    .scopes
                    .iter_mut()
                    .rev()
                    .find(|c| c.find(name).is_some())
                {
                    c.make_ready(name);
                }
            }
            Node::AssignPattern {
                target: inner,
                default,
            } => {
                let r = self.temp()?;
                self.emit(Op::Move { dst: r, src });
                self.or_default(r, inner, default)?;
                self.bind(inner, r, mode)?;
            }
            Node::ArrayPattern(items) => self.bind_array(target, items, src, mode)?,
            Node::ObjectPattern(props) => self.bind_object(target, props, src, mode)?,
            _ => {
                let r = self.make_ref(target, false)?;
                self.f.last_pos = self.ast.position(target);
                self.store(r, src, mode)?;
                self.f.last_pos = u32::MAX;
            }
        }
        self.free_to(level);
        Ok(())
    }
    fn or_default(&mut self, r: R, target: NodeId, default: NodeId) -> Done<()> {
        let have = self.label();
        self.emit(Op::JumpUndef {
            want: false,
            a: r,
            to: have,
        });
        match self.ast.node(target) {
            Node::Ident(n) => self.named(default, r, Name::Known(n))?,
            _ => self.to(default, r)?,
        }
        self.place(have);
        Ok(())
    }
    /// One element: target and default taken apart, the target's own parts
    /// worked out before the value is fetched, as the language wants.
    fn bind_element(
        &mut self,
        target: NodeId,
        mode: Mode,
        fetch: impl FnOnce(&mut Self, R) -> Done<()>,
    ) -> Done<()> {
        let (inner, default) = match self.ast.node(target) {
            Node::AssignPattern { target, default } => (target, default),
            _ => (target, NodeId::NONE),
        };
        let pattern = matches!(
            self.ast.node(inner),
            Node::ArrayPattern(_) | Node::ObjectPattern(_)
        );
        let prepared = if mode == Mode::Assign && !pattern {
            // The default runs between this and the store.
            Some(self.make_ref_before(inner, true, &[default])?)
        } else {
            None
        };
        let r = self.temp()?;
        fetch(self, r)?;
        if !default.is_none() {
            self.or_default(r, inner, default)?;
        }
        match prepared {
            Some(p) => {
                self.f.last_pos = self.ast.position(inner);
                self.store(p, r, mode)?;
                self.f.last_pos = u32::MAX;
            }
            None => self.bind(inner, r, mode)?,
        }
        Ok(())
    }

    fn bind_array(&mut self, node: NodeId, items: List, src: R, mode: Mode) -> Done<()> {
        self.pos(node);
        let rec = self.temps(2)?;
        self.emit(Op::IterOpen {
            is_async: false,
            rec,
            src,
        });
        let scope = self.temp()?;
        self.emit(Op::SaveScope { dst: scope });
        let from = self.here();
        self.f.ctl.push(Ctl::Iter {
            rec,
            is_async: false,
        });
        let id = self.open_region();
        for item in self.ast.items(items) {
            let level = self.level();
            match self.ast.node(item) {
                Node::Hole => {
                    let r = self.temp()?;
                    self.next_or_undefined(r, rec);
                }
                Node::Rest(target) => self.bind_element(target, mode, |c, r| {
                    c.emit(Op::IterRest { dst: r, rec });
                    Ok(())
                })?,
                _ => self.bind_element(item, mode, |c, r| {
                    c.next_or_undefined(r, rec);
                    Ok(())
                })?,
            }
            self.free_to(level);
        }
        self.f.ctl.pop();
        self.f.ctl.pop();
        let to = self.here();
        self.emit(Op::IterClose { rec });
        let done = self.label();
        self.jump(done);
        let caught = self.label();
        let e = self.temp()?;
        self.handler(id, from, to, caught, e);
        self.place(caught);
        self.emit(Op::LoadScope { src: scope });
        self.emit(Op::IterAbort { rec });
        self.emit(Op::Throw { src: e });
        self.place(done);
        Ok(())
    }
    fn next_or_undefined(&mut self, dst: R, rec: R) {
        let (end, done) = (self.label(), self.label());
        self.emit(Op::IterNext { dst, rec });
        self.jump(end);
        self.jump(done);
        self.place(end);
        self.emit(Op::Undef { dst });
        self.place(done);
    }

    fn bind_object(&mut self, node: NodeId, props: List, src: R, mode: Mode) -> Done<()> {
        let ast = self.ast;
        self.pos(node);
        self.emit(Op::RequireCoercible { a: src });
        let n = ast.len(props);
        let has_rest = n > 0 && matches!(ast.node(ast.item(props, n - 1)), Node::Rest(_));
        // The rest needs the source and the keys seen, side by side.
        let keep = if has_rest { self.temps(n)? } else { 0 };
        if has_rest {
            self.emit(Op::Move { dst: keep, src });
        }
        for (i, p) in ast.items(props).enumerate() {
            let level = self.level();
            match ast.node(p) {
                Node::PatProp { key, value } => {
                    let name = match ast.node(key) {
                        Node::Str(k) => Some(k),
                        _ => None,
                    };
                    let k = if name.is_none_or(Atom::is_index) || has_rest {
                        Some(self.key(key)?)
                    } else {
                        None
                    };
                    if has_rest {
                        self.emit(Op::Move {
                            dst: keep + 1 + i as R,
                            src: k.unwrap_or(0),
                        });
                    }
                    self.bind_element(value, mode, |c, r| {
                        c.pos(p);
                        match (name, k) {
                            (Some(name), _) if !name.is_index() => c.field(r, src, name)?,
                            (_, Some(key)) => {
                                c.emit(Op::GetElem {
                                    dst: r,
                                    obj: src,
                                    key,
                                });
                            }
                            _ => {}
                        }
                        Ok(())
                    })?;
                }
                Node::Rest(target) => self.bind_element(target, mode, |c, r| {
                    c.emit(Op::NewObject { dst: r });
                    c.emit(Op::CopyProps {
                        obj: r,
                        src: keep,
                        n: n as R - 1,
                    });
                    Ok(())
                })?,
                _ => {}
            }
            self.free_to(level);
        }
        Ok(())
    }

    // ---- Calls ----

    /// The function into `at` and its `this` into `at + 1`.
    fn callee(&mut self, node: NodeId, at: R) -> Done<()> {
        self.deeper()?;
        self.callee_inner(node, at)?;
        self.depth -= 1;
        Ok(())
    }
    fn callee_inner(&mut self, node: NodeId, at: R) -> Done<()> {
        let level = self.level();
        match self.ast.node(node) {
            Node::Paren(e) if !matches!(self.ast.node(e), Node::Ident(_)) => self.callee(e, at)?,
            Node::Member { opt, obj, prop } => {
                let o = self.any(obj)?;
                self.short(opt, o);
                self.pos(node);
                if prop.is_index() {
                    let key = self.temp()?;
                    self.emit(Op::Str {
                        dst: key,
                        atom: prop,
                    });
                    self.emit(Op::GetElemMethod {
                        dst: at,
                        obj: o,
                        key,
                    });
                } else {
                    let site = self.site(prop)?;
                    self.emit(Op::GetMethod {
                        dst: at,
                        obj: o,
                        site,
                    });
                }
            }
            Node::Index { opt, obj, key } => {
                let o = self.held(obj, &[key])?;
                self.short(opt, o);
                let k = self.last(key)?;
                self.pos(node);
                self.emit(Op::GetElemMethod {
                    dst: at,
                    obj: o,
                    key: k,
                });
            }
            Node::PrivateMember { opt, obj, name } => {
                let o = self.any(obj)?;
                self.short(opt, o);
                let n = self.temp()?;
                self.load(name, u32::MAX, n, false)?;
                self.pos(node);
                self.emit(Op::Move {
                    dst: at + 1,
                    src: o,
                });
                self.emit(Op::GetPrivate {
                    dst: at,
                    obj: at + 1,
                    name: n,
                });
            }
            Node::SuperMember(_) | Node::SuperIndex(_) => {
                let base = self.super_base()?;
                match self.ast.node(node) {
                    Node::SuperMember(prop) => {
                        self.emit(Op::Str {
                            dst: base + 2,
                            atom: prop,
                        });
                    }
                    Node::SuperIndex(key) => self.to(key, base + 2)?,
                    _ => {}
                }
                self.emit(Op::SuperBase { base });
                self.pos(node);
                self.emit(Op::GetSuper { dst: at, base });
                self.emit(Op::Move {
                    dst: at + 1,
                    src: base,
                });
            }
            Node::OptChain(inner) => {
                let (end, done) = (self.label(), self.label());
                self.f.opt_ends.push(end);
                self.callee(inner, at)?;
                self.f.opt_ends.pop();
                self.jump(done);
                self.place(end);
                self.emit(Op::Undefs { dst: at, n: 2 });
                self.place(done);
            }
            Node::Ident(name) => {
                self.pos(node);
                if let Some(obj) = self.dynamic_in(name, Some(at + 1), true)? {
                    let (plain, done) = (self.label(), self.label());
                    self.emit(Op::JumpUndef {
                        want: true,
                        a: obj,
                        to: plain,
                    });
                    let site = self.site(name)?;
                    self.emit(Op::GetWith { dst: at, obj, site });
                    self.jump(done);
                    self.place(plain);
                    self.load_plain(name, self.ast.position(node), at, false)?;
                    self.emit(Op::Undef { dst: at + 1 });
                    self.place(done);
                } else {
                    self.load_plain(name, self.ast.position(node), at, false)?;
                    self.emit(Op::Undef { dst: at + 1 });
                }
            }
            _ => {
                self.to(node, at)?;
                self.emit(Op::Undef { dst: at + 1 });
            }
        }
        self.free_to(level);
        Ok(())
    }
    fn call(&mut self, node: NodeId, dst: R) -> Done<()> {
        let ast = self.ast;
        let Node::Call { opt, callee, args } = ast.node(node) else {
            return Ok(());
        };
        let spread = self.has_spread(args);
        let n = ast.len(args);
        let direct = matches!(ast.node(callee), Node::Ident(Atom::EVAL));
        let at = self.temps(if spread { 3 } else { 2 + n })?;
        self.callee(callee, at)?;
        self.short(opt, at);
        if spread {
            self.array(args, at + 2)?;
            self.pos(node);
            if direct {
                let scope = self.eval_site(R::MAX)?;
                self.emit(Op::CallEval { dst, at, scope });
            } else {
                self.emit(Op::CallArray { dst, at });
            }
            return Ok(());
        }
        if let (
            Node::Member {
                prop: Atom::APPLY, ..
            },
            2,
        ) = (ast.node(callee), n)
        {
            if let Some(list) = self.kept_arguments(ast.item(args, 1)) {
                self.to(ast.item(args, 0), at + 2)?;
                self.f.last_pos = u32::MAX;
                self.pos(node);
                self.emit(Op::CallForward { dst, at, list });
                return Ok(());
            }
        }
        for (i, a) in ast.items(args).enumerate() {
            self.to(a, at + 2 + i as R)?;
        }
        self.f.last_pos = u32::MAX;
        self.pos(node);
        if direct {
            let scope = self.eval_site(n as R)?;
            self.emit(Op::CallEval { dst, at, scope });
        } else {
            self.emit(Op::Call {
                dst,
                at,
                argc: n as R,
            });
        }
        Ok(())
    }
    fn eval_site(&mut self, argc: R) -> Done<R> {
        let scope = match self.chain() {
            Some(c) => c,
            None => Rc::new(StaticEnv {
                parent: None,
                kind: StaticKind::Slots(StaticSlots::default()),
            }),
        };
        let bare = self.chain().is_none();
        let f = self.f.eval_flags;
        self.f.evals.push(EvalSite {
            scope,
            argc,
            strict: self.f.strict,
            in_function: f.0,
            in_method: f.1,
            in_derived_constructor: f.2,
            in_class_field: f.3,
            bare,
            tail: false,
        });
        R::try_from(self.f.evals.len() - 1).map_err(|_| TooBig)
    }

    // ---- Generators ----

    /// Yields what is in `r` and leaves what is sent back there.
    fn yield_value(&mut self, r: R) -> Done<()> {
        if self.f.is_async {
            self.emit(Op::Await { dst: r, src: r });
        }
        let (leave, go_on) = (self.label(), self.label());
        self.emit(Op::Yield { dst: r, src: r });
        self.jump(leave);
        self.jump(go_on);
        self.place(leave);
        if self.f.is_async {
            self.emit(Op::Await { dst: r, src: r });
        }
        self.exit(Exit::Return(r), self.f.ctl.len())?;
        self.place(go_on);
        Ok(())
    }
    fn delegate(&mut self, node: NodeId, arg: NodeId, dst: R) -> Done<()> {
        let rec = self.temps(5)?;
        let src = self.any(arg)?;
        self.pos(node);
        let is_async = self.f.is_async;
        self.emit(Op::IterOpen { is_async, rec, src });
        self.emit(Op::Undef { dst: rec + 2 });
        self.emit(Op::Int { dst: rec + 3, n: 0 });
        let (again, done, over) = (self.label(), self.label(), self.label());
        self.place(again);
        self.emit(Op::Delegate { rec });
        if is_async {
            self.emit(Op::Await {
                dst: rec + 4,
                src: rec + 4,
            });
        }
        self.emit(Op::DelegateDone { rec });
        self.jump(done);
        self.emit(Op::YieldFrom { rec });
        if is_async {
            // What a `return` brings is waited for before it is passed on,
            // and becomes a `throw` when it turns out to be an error.
            self.emit(Op::TestStrictEqI {
                want: false,
                a: rec + 3,
                n: 2,
            });
            self.jump(again);
            let from = self.here() as u32;
            self.emit(Op::Await {
                dst: rec + 2,
                src: rec + 2,
            });
            let to = self.here() as u32;
            self.emit(Op::Loop { to: again });
            let failed = self.label();
            self.place(failed);
            self.f.handlers.push(Handler {
                from,
                to,
                target: failed,
                reg: rec + 2,
            });
            self.emit(Op::Int { dst: rec + 3, n: 1 });
        }
        self.emit(Op::Loop { to: again });
        self.place(done);
        self.emit(Op::TestStrictEqI {
            want: false,
            a: rec + 3,
            n: 2,
        });
        self.jump(over);
        self.exit(Exit::Return(rec + 2), self.f.ctl.len())?;
        self.place(over);
        self.emit(Op::Move { dst, src: rec + 2 });
        Ok(())
    }

    // ---- Classes ----

    fn class(&mut self, id: ClassId, dst: R, name: Option<Name>) -> Done<()> {
        let ast = self.ast;
        let class = ast.class(id);
        let level = self.level();
        let was_strict = std::mem::replace(&mut self.f.strict, true);
        let start = self.here() as u32;
        let (mut plan, extra) = ClassPlan::new(ast, class);
        let shown = match name {
            _ if !class.name.is_none() => class.name,
            Some(Name::Known(a)) => a,
            _ => Atom::NONE,
        };
        // Decorators of the class are worked out before anything of it is.
        let mut record = 0;
        if plan.record.is_some() {
            record = self.temp()?;
            let at = self.temps(3)?;
            match name {
                Some(Name::Key(key, _)) if class.name.is_none() => {
                    self.emit(Op::Move { dst: at, src: key });
                }
                _ if shown.is_none() => {
                    self.emit(Op::Undef { dst: at });
                }
                _ => {
                    self.emit(Op::Str {
                        dst: at,
                        atom: shown,
                    });
                }
            }
            self.decorate(Step::Start, record, at, 0);
            self.free_to(u32::from(at));
            self.decorators(class.decorators, Step::OfClass, record)?;
        }
        let first = self.enter(class.scope, extra)?;
        plan.move_by(first);
        if let Some(slot) = plan.record {
            self.keep(record, slot);
        }
        let mut seen: Vec<Atom> = Vec::new();
        for d in &ast.scope(class.scope).decls {
            if d.kind == DeclKind::Private && !seen.contains(&d.name) {
                seen.push(d.name);
                let r = self.temp()?;
                let site = self.site(d.name)?;
                self.emit(Op::PrivateName { dst: r, site });
                self.init_name(d.name, r)?;
            }
        }
        // The class, its prototype, and what decorators make of the class.
        let c = self.temps(3)?;
        let heritage = !class.heritage.is_none();
        if heritage {
            self.to(class.heritage, c)?;
        }
        let has_fields = class.members.iter().any(|m| !m.is_static && has_work(m));
        let func = match class.constructor {
            Some(f) => self.nested_with(f, shown, has_fields)?,
            None => self.default_constructor(heritage, shown, class, has_fields)?,
        };
        {
            let t = &mut self.vm.funcs[func as usize];
            t.text_start = class.start;
            t.text_end = class.end;
            t.has_fields = has_fields;
        }
        self.pos_at(class.start);
        self.emit(Op::Class {
            heritage,
            dst: c,
            func,
        });
        if let (Some(Name::Key(key, what)), true) = (name, class.name.is_none()) {
            self.emit(Op::NameFunc { func: c, key, what });
        }
        for (m, kept) in class.members.iter().zip(&plan.kept) {
            let level = self.level();
            self.decorators(m.decorators, Step::OfElement, record)?;
            let at = self.member(m, kept, if m.is_static { c } else { c + 1 })?;
            if kept.element.is_some() {
                let kind = match m.kind {
                    MemberKind::Get => ElementKind::Getter,
                    MemberKind::Set => ElementKind::Setter,
                    MemberKind::Field => ElementKind::Field,
                    MemberKind::Accessor => ElementKind::Accessor,
                    _ => ElementKind::Method,
                };
                let word = element_word(kind, m.is_static, m.is_private);
                self.decorate(Step::Element, record, at, word);
            }
            self.free_to(level);
        }
        let mut finished = c;
        if plan.record.is_some() {
            self.decorate(Step::Elements, record, c, heritage.into());
            for kept in &plan.kept {
                let Some(i) = kept.element else { continue };
                let level = self.level();
                for (slot, half) in [(kept.func, 0), (kept.setter, 1)] {
                    if let Some(slot) = slot {
                        let at = self.temps(3)?;
                        self.decorate(Step::Replacement, record, at, i * 2 + half);
                        self.keep(at, slot);
                    }
                }
                self.free_to(level);
            }
            finished = c + 2;
        } else if !class.name.is_none() {
            self.init_name(class.name, c)?;
        }
        for is_static in [false, true] {
            if is_static && plan.record.is_some() {
                self.decorate(Step::Class, record, c, finished);
                if !class.name.is_none() {
                    self.init_name(class.name, finished)?;
                }
            }
            let wanted = |m: &ClassMember| m.is_static == is_static && has_work(m);
            if !class.members.iter().any(wanted) {
                continue;
            }
            let func = self.initialiser(class, &plan, is_static)?;
            let level = self.level();
            let at = self.temps(2)?;
            self.emit(Op::Closure { dst: at, func });
            if is_static {
                self.emit(Op::SetHome { func: at, home: c });
                self.emit(Op::Move {
                    dst: at + 1,
                    src: finished,
                });
                let r = self.temp()?;
                self.emit(Op::Call {
                    dst: r,
                    at,
                    argc: 0,
                });
            } else {
                self.emit(Op::SetHome {
                    func: at,
                    home: c + 1,
                });
                self.emit(Op::ClassFields { class: c, func: at });
            }
            self.free_to(level);
        }
        if class.decorators != List::EMPTY {
            let at = self.temps(3)?;
            self.emit(Op::Move {
                dst: at,
                src: finished,
            });
            self.decorate(Step::End, record, at, 0);
        }
        self.leave();
        self.emit(Op::Move { dst, src: finished });
        self.free_to(level);
        self.f.strict = was_strict;
        if !was_strict {
            let end = self.here() as u32;
            self.f.strict_parts.push((start, end));
        }
        Ok(())
    }

    fn decorate(&mut self, step: Step, rec: R, at: R, n: R) {
        self.emit(Op::Decorate { step, rec, at, n });
    }
    fn decorators(&mut self, list: List, step: Step, record: R) -> Done<()> {
        for d in self.ast.items(list) {
            let level = self.level();
            let at = self.temps(3)?;
            self.emit(Op::Undef { dst: at + 1 });
            self.callee(d, at)?;
            self.pos(d);
            self.decorate(step, record, at, 0);
            self.free_to(level);
        }
        Ok(())
    }
    /// Puts something where the initialisers of the class find it.
    fn keep(&mut self, src: R, slot: u32) {
        self.emit(Op::PutVar {
            src,
            depth: 0,
            slot: slot as u16,
        });
    }
    fn kept(&mut self, dst: R, slot: u32) {
        self.emit(Op::GetVar {
            dst,
            depth: 0,
            slot: slot as u16,
        });
    }

    /// Makes a member of a class. Gives the first of three registers: its key,
    /// its function or getter, and its setter.
    fn member(&mut self, m: &ClassMember, kept: &Kept, obj: R) -> Done<R> {
        let ast = self.ast;
        if m.kind == MemberKind::StaticBlock {
            return Ok(obj);
        }
        // Most fields have nothing to be done for them here.
        let plain = m.kind == MemberKind::Field && kept.element.is_none();
        if plain && kept.key.is_none() {
            return Ok(obj);
        }
        let k = match (m.is_private, ast.node(m.key)) {
            (true, Node::Ident(private)) => {
                let k = self.temp()?;
                self.load(private, u32::MAX, k, false)?;
                k
            }
            _ => self.key(m.key)?,
        };
        self.free_to(u32::from(k) + 1);
        self.temps(2)?;
        if let Some(slot) = kept.key {
            self.keep(k, slot);
        }
        let what: u8 = match m.kind {
            MemberKind::Get => 1,
            MemberKind::Set => 2,
            _ => 0,
        };
        let value = if m.value.is_none() {
            Node::Empty
        } else {
            ast.node(m.value)
        };
        match (m.kind, value) {
            (MemberKind::Field, _) => {
                self.emit(Op::Undef { dst: k + 1 });
                return Ok(k);
            }
            (MemberKind::Accessor, _) => {
                let name = match ast.node(m.key) {
                    Node::Str(a) | Node::Ident(a) => a,
                    _ => Atom::ACCESSOR,
                };
                let site = self.site(name)?;
                self.emit(Op::PrivateName { dst: k + 1, site });
                if let Some(slot) = kept.storage {
                    self.keep(k + 1, slot);
                }
                // The step works on three registers from `k + 1` on.
                self.temp()?;
                self.decorate(Step::Accessor, k, k + 1, 0);
                for what in [1, 2] {
                    self.emit(Op::NameFunc {
                        func: k + what,
                        key: k,
                        what,
                    });
                }
            }
            (_, Node::Function(f)) => {
                let name = match (ast.node(m.key), what) {
                    (Node::Str(a), 0) => Name::Known(a),
                    _ => Name::Key(k, u16::from(what)),
                };
                self.closure(f, k + 1, Some(name))?;
            }
            _ => {}
        }
        let both = m.kind == MemberKind::Accessor;
        if m.is_private {
            for (func, slot) in [(k + 1, kept.func), (k + 2, kept.setter)] {
                if let Some(slot) = slot {
                    if !both {
                        self.emit(Op::SetHome { func, home: obj });
                    }
                    self.keep(func, slot);
                }
            }
            return Ok(k);
        }
        self.emit(Op::InitMethod {
            what: if both { 1 } else { what },
            obj,
            key: k,
            func: k + 1,
        });
        if both {
            self.emit(Op::InitMethod {
                what: 2,
                obj,
                key: k,
                func: k + 2,
            });
        }
        Ok(k)
    }
    fn pos_at(&mut self, p: u32) {
        self.f.last_pos = p;
        let pc = self.f.ops.len() as u32;
        self.f.lines.push((pc, p));
    }

    fn made_up_info(&self, kind: FuncKind, class: &Class) -> Rc<FuncInfo> {
        Rc::new(FuncInfo {
            name: Atom::NONE,
            kind,
            strict: true,
            simple_params: true,
            start: class.start,
            end: class.end,
            params_start: class.start,
            ..FuncInfo::blank()
        })
    }

    fn default_constructor(
        &mut self,
        derived: bool,
        name: Atom,
        class: &Class,
        has_fields: bool,
    ) -> Done<u32> {
        let kind = if derived {
            FuncKind::DerivedConstructor
        } else {
            FuncKind::ClassConstructor
        };
        let info = self.made_up_info(kind, class);
        let outer = self.chain();
        let (id, is_new) = self.template(&info, name, outer.clone(), class.start, class.end);
        if !is_new {
            return Ok(id);
        }
        let saved = std::mem::replace(&mut self.f, State::new(&info, outer));
        let mut args_object = ArgsObject::None;
        if derived {
            let home = self.temp()?;
            let list = self.temp()?;
            let r = self.temp()?;
            let at = self.temps(3)?;
            args_object = ArgsObject::Kept(list);
            self.emit(Op::Home { dst: home });
            self.emit(Op::SuperParent { dst: at, home });
            self.emit(Op::NewTarget { dst: at + 1 });
            self.emit(Op::SuperForward { dst: r, at, list });
            if has_fields {
                self.emit(Op::InitFields { this: r, home });
            }
            self.emit(Op::Return { src: r });
        } else {
            self.emit(Op::ReturnUndef);
        }
        let code = self.finish(id, Vec::new());
        self.f = saved;
        let mut code = code?;
        code.args_object = args_object;
        code.simple &= !derived;
        self.vm.set_code(id, code);
        Ok(id)
    }

    /// One function that gives a new instance (or the class itself) its
    /// private methods and fields, and runs static blocks, in order.
    fn initialiser(&mut self, class: &Class, plan: &ClassPlan, is_static: bool) -> Done<u32> {
        let ast = self.ast;
        let info = self.made_up_info(FuncKind::Method, class);
        let outer = self.chain();
        let (id, is_new) =
            self.template(&info, Atom::FIELDS, outer.clone(), class.start, class.end);
        if !is_new {
            return Ok(id);
        }
        let mut state = State::new(&info, outer);
        state.eval_flags = (true, true, false, true);
        let saved = std::mem::replace(&mut self.f, state);
        let done = self.initialiser_body(class, plan, is_static);
        let code = done.and_then(|()| self.finish(id, Vec::new()));
        self.f = saved;
        self.vm.set_code(id, code?);
        let _ = ast;
        Ok(id)
    }
    fn initialiser_body(&mut self, class: &Class, plan: &ClassPlan, is_static: bool) -> Done<()> {
        let ast = self.ast;
        let this = self.temp()?;
        self.emit(Op::This { dst: this });
        let record = self.temps(4)?;
        if let Some(slot) = plan.record {
            self.kept(record, slot);
        }
        // Private methods are there before any field is worked out.
        for (m, kept) in class.members.iter().zip(&plan.kept) {
            if m.is_static != is_static || kept.func.is_none() {
                continue;
            }
            let first = match m.kind {
                MemberKind::Method => 0,
                MemberKind::Set => 2,
                _ => 1,
            };
            let level = self.level();
            if let Node::Ident(private) = ast.node(m.key) {
                let n = self.temp()?;
                self.load(private, u32::MAX, n, false)?;
                let f = self.temp()?;
                for (slot, kind) in [(kept.func, first), (kept.setter, 2)] {
                    if let Some(slot) = slot {
                        self.kept(f, slot);
                        self.emit(Op::AddPrivate {
                            kind,
                            obj: this,
                            name: n,
                            src: f,
                        });
                    }
                }
            }
            self.free_to(level);
        }
        // Three registers after the record: the object, a value, and one that
        // is not used.
        let near = record + 1;
        if plan.record.is_some() {
            self.emit(Op::Move {
                dst: near,
                src: this,
            });
            self.decorate(Step::Methods, record, near, is_static.into());
        }
        for (m, kept) in class.members.iter().zip(&plan.kept) {
            let valued = matches!(m.kind, MemberKind::Field | MemberKind::Accessor);
            if m.is_static != is_static || !valued && m.kind != MemberKind::StaticBlock {
                continue;
            }
            let level = self.level();
            let mut key = 0;
            let mut name = Name::Known(Atom::EMPTY);
            if valued {
                key = self.temp()?;
                match (ast.node(m.key), kept.key) {
                    (_, Some(slot)) => {
                        self.kept(key, slot);
                        name = Name::Key(key, 0);
                    }
                    (Node::Ident(private), _) => {
                        self.load(private, u32::MAX, key, false)?;
                        name = Name::Known(private);
                    }
                    (Node::Str(atom), _) => {
                        self.emit(Op::Str { dst: key, atom });
                        name = Name::Known(atom);
                    }
                    _ => {
                        self.to(m.key, key)?;
                        name = Name::Key(key, 0);
                    }
                }
            }
            let value = self.temp()?;
            let body = match (!m.value.is_none()).then(|| ast.node(m.value)) {
                Some(Node::Function(f)) => ast.func(f).body,
                _ => None,
            };
            if m.value.is_none() {
                self.emit(Op::Undef { dst: value });
            } else if let Some(body) = body {
                let first = self.f.scopes.len();
                self.enter(body.scope, 0)?;
                for d in &ast.scope(body.scope).decls {
                    if d.kind != DeclKind::Special {
                        continue;
                    }
                    let r = self.temp()?;
                    match d.name {
                        Atom::THIS => self.emit(Op::Move { dst: r, src: this }),
                        Atom::HOME => self.emit(Op::Home { dst: r }),
                        _ => self.emit(Op::Undef { dst: r }),
                    };
                    self.init_name(d.name, r)?;
                }
                if body.expr_body {
                    self.named(ast.item(body.body, 0), value, name)?;
                } else {
                    self.hoist(body.scope)?;
                    self.with_using(body.scope, body.body)?;
                }
                while self.f.scopes.len() > first {
                    self.leave();
                }
            }
            if let Some(n) = kept.element {
                self.emit(Op::Move {
                    dst: near + 1,
                    src: value,
                });
                self.decorate(Step::Value, record, near, n);
                self.emit(Op::Move {
                    dst: value,
                    src: near + 1,
                });
            }
            if let Some(slot) = kept.storage {
                self.kept(key, slot);
            }
            if valued && (m.is_private || kept.storage.is_some()) {
                self.emit(Op::AddPrivate {
                    kind: 3,
                    obj: this,
                    name: key,
                    src: value,
                });
            } else if valued {
                self.emit(Op::DefineField {
                    obj: this,
                    key,
                    src: value,
                });
            }
            if let Some(n) = kept.element {
                self.decorate(Step::AfterValue, record, near, n);
            }
            self.free_to(level);
        }
        self.emit(Op::ReturnUndef);
        Ok(())
    }

    // ---- Statements ----

    fn statements(&mut self, list: List) -> Done<()> {
        for s in self.ast.items(list) {
            self.statement(s, &mut Vec::new())?;
        }
        Ok(())
    }

    /// `labels` are the names standing right in front of the statement.
    #[allow(clippy::too_many_lines)]
    fn statement(&mut self, node: NodeId, labels: &mut Vec<Atom>) -> Done<()> {
        let ast = self.ast;
        let level = self.level();
        match ast.node(node) {
            Node::Empty | Node::Debugger => {}
            Node::ExprStmt(e) => match self.f.completion {
                Some(c) => {
                    let t = self.temp()?;
                    self.to(e, t)?;
                    self.emit(Op::Move { dst: c, src: t });
                }
                None => self.effect(e)?,
            },
            Node::VarDecl { kind, decls } => self.declare(kind, decls)?,
            Node::FunctionDecl { annex_b, func } => {
                if annex_b {
                    self.copy_to_var(ast.func(func).info.name)?;
                }
            }
            Node::ClassDecl(id) => {
                let r = self.temp()?;
                let name = ast.class(id).name;
                if name.is_none() {
                    self.class(id, r, Some(Name::Known(Atom::DEFAULT)))?;
                    self.init_name(Atom::STAR_DEFAULT, r)?;
                } else {
                    self.class(id, r, NO_NAME)?;
                    self.init_name(name, r)?;
                }
            }
            Node::Block { scope, body } => {
                let label = self.break_label(labels);
                if scope == ScopeId::NONE {
                    self.statements(body)?;
                } else {
                    self.enter(scope, 0)?;
                    self.hoist(scope)?;
                    self.with_using(scope, body)?;
                    self.leave();
                }
                self.end_label(label);
            }
            Node::If { .. } => self.if_chain(node, labels)?,
            Node::For { scope, parts } => self.for_loop(scope, parts, labels)?,
            Node::ForIn { scope, parts } => self.for_in(node, scope, parts, labels)?,
            Node::ForOf {
                is_await,
                scope,
                parts,
            } => self.for_of(node, is_await, scope, parts, labels)?,
            Node::While { test, body } => {
                self.clear_completion();
                let (brk, cont, top) = (self.label(), self.label(), self.label());
                // The test is at the bottom, so each turn takes one jump.
                self.condition(test, false, brk)?;
                self.place(top);
                self.loop_body(body, labels, brk, cont)?;
                self.place(cont);
                self.condition_loop(test, top)?;
                self.place(brk);
            }
            Node::DoWhile { body, test } => {
                self.clear_completion();
                let (brk, cont, top) = (self.label(), self.label(), self.label());
                self.place(top);
                self.loop_body(body, labels, brk, cont)?;
                self.place(cont);
                self.condition_loop(test, top)?;
                self.place(brk);
            }
            Node::Return(e) => {
                let r = self.temp()?;
                if e.is_none() {
                    self.emit(Op::Undef { dst: r });
                } else {
                    self.to(e, r)?;
                    if self.f.is_async && self.f.is_generator {
                        self.pos(node);
                        self.emit(Op::Await { dst: r, src: r });
                    }
                }
                self.exit(Exit::Return(r), self.f.ctl.len())?;
            }
            Node::Break(name) => {
                let found = self.f.ctl.iter().rev().find_map(|c| match c {
                    Ctl::Target {
                        names,
                        label,
                        is_continue: false,
                        plain,
                    } if (name.is_none() && *plain)
                        || (!name.is_none() && names.contains(&name)) =>
                    {
                        Some(*label)
                    }
                    _ => None,
                });
                if let Some(l) = found {
                    self.exit(Exit::To(l), self.f.ctl.len())?;
                }
            }
            Node::Continue(name) => {
                let found = self.f.ctl.iter().rev().find_map(|c| match c {
                    Ctl::Target {
                        names,
                        label,
                        is_continue: true,
                        ..
                    } if name.is_none() || names.contains(&name) => Some(*label),
                    _ => None,
                });
                if let Some(l) = found {
                    self.exit(Exit::To(l), self.f.ctl.len())?;
                }
            }
            Node::Throw(e) => {
                let r = self.any(e)?;
                self.pos(node);
                self.emit(Op::Throw { src: r });
            }
            Node::Try {
                block,
                handler,
                finalizer,
            } => {
                self.clear_completion();
                let label = self.break_label(labels);
                self.try_statement(block, handler, finalizer)?;
                self.end_label(label);
            }
            Node::Switch { scope, disc, cases } => self.switch(scope, disc, cases, labels)?,
            Node::Labeled { label, body } => {
                labels.push(label);
                self.statement(body, labels)?;
            }
            Node::With { obj, body } => {
                self.clear_completion();
                let label = self.break_label(labels);
                let o = self.any(obj)?;
                self.pos(node);
                self.emit(Op::RequireCoercible { a: o });
                self.emit(Op::PushWith { obj: o });
                let chain = Rc::new(StaticEnv {
                    parent: self.chain(),
                    kind: StaticKind::With,
                });
                self.f.scopes.push(Ctx {
                    kind: ScopeKind::With,
                    vars: Vec::new(),
                    index: QuickMap::default(),
                    env: true,
                    chain: Some(chain),
                    dead: false,
                });
                self.f.ctl.push(Ctl::Scope);
                self.statement(body, &mut Vec::new())?;
                self.f.scopes.pop();
                self.f.ctl.pop();
                self.emit(Op::PopScope);
                self.end_label(label);
            }
            Node::ExportDefault(e) => {
                let r = self.temp()?;
                self.named(e, r, Name::Known(Atom::DEFAULT))?;
                self.init_name(Atom::STAR_DEFAULT, r)?;
            }
            _ => self.effect(node)?,
        }
        self.free_to(level);
        Ok(())
    }

    fn clear_completion(&mut self) {
        if let Some(c) = self.f.completion {
            self.emit(Op::Undef { dst: c });
        }
    }
    /// A place for `break name` out of something that is not a loop.
    fn break_label(&mut self, labels: &mut Vec<Atom>) -> Option<Label> {
        if labels.is_empty() {
            return None;
        }
        let label = self.label();
        self.f.ctl.push(Ctl::Target {
            names: std::mem::take(labels),
            label,
            is_continue: false,
            plain: false,
        });
        Some(label)
    }
    fn end_label(&mut self, label: Option<Label>) {
        if let Some(l) = label {
            self.f.ctl.pop();
            self.place(l);
        }
    }

    fn copy_to_var(&mut self, name: Atom) -> Done<()> {
        // The function-level variable is what the name means once the
        // blocks in between are out of the way.
        let r = self.temp()?;
        self.load_plain(name, u32::MAX, r, false)?;
        let mut hidden = Vec::new();
        let mut depth = 0_u16;
        while let Some(c) = self.f.scopes.last() {
            if matches!(c.kind, ScopeKind::Function | ScopeKind::Body) || c.kind == ScopeKind::With
            {
                break;
            }
            depth += u16::from(c.env);
            hidden.push(self.f.scopes.pop());
        }
        let through_with = self
            .f
            .scopes
            .last()
            .is_some_and(|c| c.kind == ScopeKind::With);
        let found = self.find_plain(name);
        let objects = if through_with {
            self.objects_on_the_way(name)
        } else {
            Vec::new()
        };
        while let Some(Some(c)) = hidden.pop() {
            self.f.scopes.push(c);
        }
        if through_with && !objects.is_empty() {
            // Only the home of eval's variables counts here, not `with`.
        }
        match found {
            Found::Reg { r: to, .. } => {
                self.emit(Op::Move { dst: to, src: r });
            }
            Found::Slot { depth: d, slot, .. } => {
                self.emit(Op::PutVar {
                    src: r,
                    depth: d + depth,
                    slot,
                });
            }
            _ => {
                if self.f.kind == FuncKind::Eval && !self.f.strict {
                    let scopes = std::mem::take(&mut self.f.scopes);
                    let inner = scopes.iter().skip(1).filter(|c| c.env).count() as u16;
                    let keep = scopes.into_iter().collect::<Vec<_>>();
                    let first = keep.first().is_some_and(|c| c.env);
                    let objects = self.objects_on_the_way(name);
                    let found = self.find_plain(name);
                    self.f.scopes = keep;
                    let shift = inner + u16::from(first);
                    if let Some(&(at, _)) = objects.iter().find(|o| !o.1) {
                        let o = self.temp()?;
                        self.emit(Op::GetVar {
                            dst: o,
                            depth: at + shift,
                            slot: 0,
                        });
                        let site = self.site(name)?;
                        self.emit(Op::PutField {
                            obj: o,
                            src: r,
                            site,
                        });
                        return Ok(());
                    }
                    if let Found::Slot { depth, slot, .. } = found {
                        self.emit(Op::PutVar {
                            src: r,
                            depth: depth + shift,
                            slot,
                        });
                        return Ok(());
                    }
                }
                let site = self.site(name)?;
                self.emit(Op::PutGlobal { src: r, site });
            }
        }
        Ok(())
    }

    fn declare(&mut self, kind: VarKind, decls: List) -> Done<()> {
        let ast = self.ast;
        let mode = if kind == VarKind::Var {
            Mode::Assign
        } else {
            Mode::Init
        };
        for d in ast.items(decls) {
            let Node::Declarator { target, init } = ast.node(d) else {
                continue;
            };
            let level = self.level();
            if init.is_none() {
                if mode == Mode::Init {
                    if let Node::Ident(name) = ast.node(target) {
                        let r = match self.find_plain(name) {
                            Found::Reg { r, .. } => r,
                            _ => self.temp()?,
                        };
                        self.emit(Op::Undef { dst: r });
                        self.init_name(name, r)?;
                    }
                }
                self.free_to(level);
                continue;
            }
            if let Node::Ident(name) = ast.node(target) {
                let direct = match self.find_plain(name) {
                    Found::Reg { r, .. } if self.objects_on_the_way(name).is_empty() => Some(r),
                    _ => None,
                };
                match direct {
                    // A fresh variable cannot be read by its own initialiser,
                    // but an error half way must not leave a `let` of a
                    // switch looking ready.
                    Some(r)
                        if (mode == Mode::Init && !self.needs_look(name, DeclKind::Let))
                            || self.last_write(init) =>
                    {
                        self.named(init, r, Name::Known(name))?;
                        self.using(kind, r)?;
                    }
                    Some(r) => {
                        let t = self.temp()?;
                        self.named(init, t, Name::Known(name))?;
                        self.using(kind, t)?;
                        self.emit(Op::Move { dst: r, src: t });
                    }
                    None => {
                        let to = if mode == Mode::Assign {
                            self.name_ref(name, false)?
                        } else {
                            Ref::Name {
                                name,
                                dynamic: None,
                                global: None,
                            }
                        };
                        let t = self.temp()?;
                        self.named(init, t, Name::Known(name))?;
                        self.using(kind, t)?;
                        self.f.last_pos = u32::MAX;
                        self.store(to, t, mode)?;
                    }
                }
            } else {
                let r = self.apart(init, target)?;
                self.bind(target, r, mode)?;
            }
            self.free_to(level);
        }
        Ok(())
    }

    fn if_chain(&mut self, mut node: NodeId, labels: &mut Vec<Atom>) -> Done<()> {
        let label = self.break_label(labels);
        let done = self.label();
        self.clear_completion();
        while let Node::If { test, yes, no } = self.ast.node(node) {
            let other = self.label();
            self.condition(test, false, other)?;
            self.statement(yes, &mut Vec::new())?;
            if no.is_none() {
                self.place(other);
                node = NodeId::NONE;
                break;
            }
            self.jump(done);
            self.place(other);
            node = no;
            self.clear_completion();
        }
        if !node.is_none() {
            self.statement(node, &mut Vec::new())?;
        }
        self.place(done);
        self.end_label(label);
        Ok(())
    }

    fn loop_body(
        &mut self,
        body: NodeId,
        labels: &mut Vec<Atom>,
        brk: Label,
        cont: Label,
    ) -> Done<()> {
        let names = std::mem::take(labels);
        self.f.ctl.push(Ctl::Target {
            names: names.clone(),
            label: brk,
            is_continue: false,
            plain: true,
        });
        self.f.ctl.push(Ctl::Target {
            names,
            label: cont,
            is_continue: true,
            plain: true,
        });
        self.statement(body, &mut Vec::new())?;
        self.f.ctl.pop();
        self.f.ctl.pop();
        Ok(())
    }
    /// The bottom of a loop: back to the top while the test holds.
    fn condition_loop(&mut self, test: NodeId, top: Label) -> Done<()> {
        match self.unwrap(test) {
            Node::True => {
                self.emit(Op::Loop { to: top });
            }
            Node::Num(x) if x != 0.0 => {
                self.emit(Op::Loop { to: top });
            }
            _ => {
                let out = self.label();
                self.condition(test, false, out)?;
                self.emit(Op::Loop { to: top });
                self.place(out);
            }
        }
        Ok(())
    }

    fn for_loop(&mut self, scope: ScopeId, parts: List, labels: &mut Vec<Atom>) -> Done<()> {
        let ast = self.ast;
        self.clear_completion();
        let (init, test, update, body) = (
            ast.item(parts, 0),
            ast.item(parts, 1),
            ast.item(parts, 2),
            ast.item(parts, 3),
        );
        let scoped = scope != ScopeId::NONE;
        if scoped {
            self.enter(scope, 0)?;
        }
        let env = scoped && self.f.scopes.last().is_some_and(|c| c.env);
        let level = self.level();
        let mut guard = None;
        match (init.get(), init.get().map(|i| ast.node(i))) {
            (Some(_), Some(Node::VarDecl { kind, decls })) => {
                if matches!(kind, VarKind::Using | VarKind::AwaitUsing) {
                    guard = Some(self.open_using(kind == VarKind::AwaitUsing)?);
                }
                self.declare(kind, decls)?;
            }
            (Some(i), _) => self.effect(i)?,
            _ => {}
        }
        if guard.is_none() {
            self.free_to(level);
        }
        let (brk, cont, top) = (self.label(), self.label(), self.label());
        if env {
            self.emit(Op::CopyScope);
        }
        if !test.is_none() {
            self.condition(test, false, brk)?;
        }
        self.place(top);
        self.loop_body(body, labels, brk, cont)?;
        self.place(cont);
        if env {
            self.emit(Op::CopyScope);
        }
        if !update.is_none() {
            self.effect(update)?;
        }
        if test.is_none() {
            self.emit(Op::Loop { to: top });
        } else {
            self.condition_loop(test, top)?;
        }
        self.place(brk);
        if let Some(g) = guard {
            self.close_using(g)?;
        }
        if scoped {
            self.leave();
        }
        Ok(())
    }

    /// The right side of `for in` and `for of`, evaluated where the loop's
    /// names exist without a value.
    fn head(&mut self, scope: ScopeId, right: NodeId, dst: R) -> Done<()> {
        let names = scope != ScopeId::NONE && !self.ast.scope(scope).decls.is_empty();
        if names {
            self.enter(scope, 0)?;
            if let Some(c) = self.f.scopes.last_mut() {
                c.dead = true;
            }
        }
        self.to(right, dst)?;
        if names {
            self.leave();
        }
        Ok(())
    }
    /// Stores the item of one turn into the loop's left side.
    fn bind_left(&mut self, left: NodeId, src: R) -> Done<()> {
        match self.ast.node(left) {
            Node::VarDecl { kind, decls } => {
                if let Node::Declarator { target, .. } = self.ast.node(self.ast.item(decls, 0)) {
                    self.using(kind, src)?;
                    self.bind(
                        target,
                        src,
                        if kind == VarKind::Var {
                            Mode::Assign
                        } else {
                            Mode::Init
                        },
                    )?;
                }
                Ok(())
            }
            _ => self.bind(left, src, Mode::Assign),
        }
    }

    fn for_in(
        &mut self,
        node: NodeId,
        scope: ScopeId,
        parts: List,
        labels: &mut Vec<Atom>,
    ) -> Done<()> {
        let ast = self.ast;
        self.clear_completion();
        let (left, right, body) = (ast.item(parts, 0), ast.item(parts, 1), ast.item(parts, 2));
        if let Node::VarDecl {
            decls,
            kind: VarKind::Var,
        } = ast.node(left)
        {
            if let Node::Declarator { init, .. } = ast.node(ast.item(decls, 0)) {
                if !init.is_none() {
                    self.declare(VarKind::Var, decls)?;
                }
            }
        }
        let it = self.temps(2)?;
        self.head(scope, right, it)?;
        self.pos(node);
        self.emit(Op::ForInOpen { dst: it, src: it });
        let (brk, cont, top) = (self.label(), self.label(), self.label());
        self.jump(cont);
        self.place(top);
        let scoped = scope != ScopeId::NONE;
        let names = std::mem::take(labels);
        self.f.ctl.push(Ctl::Target {
            names: names.clone(),
            label: brk,
            is_continue: false,
            plain: true,
        });
        self.f.ctl.push(Ctl::Target {
            names,
            label: cont,
            is_continue: true,
            plain: true,
        });
        if scoped {
            self.enter(scope, 0)?;
        }
        self.bind_left(left, it + 1)?;
        self.statement(body, &mut Vec::new())?;
        if scoped {
            self.leave();
        }
        self.f.ctl.pop();
        self.f.ctl.pop();
        self.place(cont);
        self.emit(Op::ForInNext { dst: it + 1, it });
        self.jump(brk);
        self.emit(Op::Loop { to: top });
        self.place(brk);
        Ok(())
    }

    fn for_of(
        &mut self,
        node: NodeId,
        is_await: bool,
        scope: ScopeId,
        parts: List,
        labels: &mut Vec<Atom>,
    ) -> Done<()> {
        let ast = self.ast;
        self.clear_completion();
        let (left, right, body) = (ast.item(parts, 0), ast.item(parts, 1), ast.item(parts, 2));
        let rec = self.temps(4)?;
        let (item, saved) = (rec + 2, rec + 3);
        self.head(scope, right, item)?;
        self.pos(node);
        self.emit(Op::IterOpen {
            is_async: is_await,
            rec,
            src: item,
        });
        self.emit(Op::SaveScope { dst: saved });
        let (brk, cont, top, end) = (self.label(), self.label(), self.label(), self.label());
        self.jump(cont);
        self.place(top);
        let scoped = scope != ScopeId::NONE;
        let names = std::mem::take(labels);
        let from = self.here();
        self.f.ctl.push(Ctl::Target {
            names: names.clone(),
            label: brk,
            is_continue: false,
            plain: true,
        });
        self.f.ctl.push(Ctl::Iter {
            rec,
            is_async: is_await,
        });
        let id = self.open_region();
        self.f.ctl.push(Ctl::Target {
            names,
            label: cont,
            is_continue: true,
            plain: true,
        });
        if scoped {
            self.enter(scope, 0)?;
        }
        let guard = match ast.node(left) {
            Node::VarDecl {
                kind: k @ (VarKind::Using | VarKind::AwaitUsing),
                ..
            } => Some(self.open_using(k == VarKind::AwaitUsing)?),
            _ => None,
        };
        self.bind_left(left, item)?;
        self.statement(body, &mut Vec::new())?;
        if let Some(g) = guard {
            self.close_using(g)?;
        }
        if scoped {
            self.leave();
        }
        self.f.ctl.truncate(self.f.ctl.len() - 4);
        let to = self.here();
        self.place(cont);
        self.pos(node);
        if is_await {
            let r = self.temp()?;
            self.emit(Op::IterCall { dst: r, rec });
            self.emit(Op::Await { dst: r, src: r });
            self.emit(Op::IterValue {
                dst: item,
                rec,
                res: r,
            });
            self.jump(end);
        } else {
            self.emit(Op::IterNext { dst: item, rec });
            self.jump(end);
        }
        self.emit(Op::Loop { to: top });
        let caught = self.label();
        let e = self.temp()?;
        self.handler(id, from, to, caught, e);
        self.place(caught);
        self.emit(Op::LoadScope { src: saved });
        if is_await {
            self.close_async(rec, true)?;
        } else {
            self.emit(Op::IterAbort { rec });
        }
        self.emit(Op::Throw { src: e });
        self.place(end);
        self.place(brk);
        Ok(())
    }
    /// Calls an asynchronous iterator's `return` and waits for it.
    fn close_async(&mut self, rec: R, quiet: bool) -> Done<()> {
        let r = self.temps(2)?;
        let skip = self.label();
        self.emit(Op::IterReturn { quiet, dst: r, rec });
        self.emit(Op::JumpIf {
            want: false,
            a: r + 1,
            to: skip,
        });
        let from = self.here();
        self.emit(Op::Await { dst: r, src: r });
        if quiet {
            let to = self.here();
            self.jump(skip);
            let dropped = self.label();
            self.handler(0, from, to, dropped, r);
            self.place(dropped);
        } else {
            self.emit(Op::RequireObject { a: r, why: 1 });
        }
        self.place(skip);
        Ok(())
    }

    fn switch(
        &mut self,
        scope: ScopeId,
        disc: NodeId,
        cases: List,
        labels: &mut Vec<Atom>,
    ) -> Done<()> {
        let ast = self.ast;
        self.clear_completion();
        let d = self.temp()?;
        self.to(disc, d)?;
        let brk = self.label();
        self.f.ctl.push(Ctl::Target {
            names: std::mem::take(labels),
            label: brk,
            is_continue: false,
            plain: true,
        });
        let scoped = scope != ScopeId::NONE;
        if scoped {
            self.enter(scope, 0)?;
            self.hoist(scope)?;
        }
        let all: Vec<(NodeId, List, Label)> = ast
            .items(cases)
            .map(|c| match ast.node(c) {
                Node::Case { test, body } => (test, body),
                _ => (NodeId::NONE, List::EMPTY),
            })
            .map(|(t, b)| (t, b, self.label()))
            .collect();
        let after = self.label();
        let default = all.iter().find(|c| c.0.is_none()).map_or(after, |c| c.2);
        let ints: Vec<Option<i32>> = all
            .iter()
            .filter(|c| !c.0.is_none())
            .map(|c| self.small_int(c.0).map(i32::from))
            .collect();
        let (low, high) = ints
            .iter()
            .flatten()
            .fold((i32::MAX, i32::MIN), |(l, h), &n| (l.min(n), h.max(n)));
        if ints.len() >= 5
            && ints.iter().all(Option::is_some)
            && ((high - low) as usize) < ints.len() * 4 + 16
        {
            let mut table = vec![default; (high - low) as usize + 1];
            for c in all.iter().rev() {
                if let Some(n) = c.0.get().and_then(|t| self.small_int(t)) {
                    table[(i32::from(n) - low) as usize] = c.2;
                }
            }
            self.f.tables.push((low, table, default));
            let at = R::try_from(self.f.tables.len() - 1).map_err(|_| TooBig)?;
            self.emit(Op::Switch { a: d, at });
        } else {
            for c in &all {
                if c.0.is_none() {
                    continue;
                }
                let level = self.level();
                if let Some(n) = self.small_int(c.0) {
                    self.emit(Op::TestStrictEqI {
                        want: true,
                        a: d,
                        n,
                    });
                } else {
                    let r = self.any(c.0)?;
                    self.emit(Op::TestStrictEq {
                        want: true,
                        a: d,
                        b: r,
                    });
                }
                self.jump(c.2);
                self.free_to(level);
            }
            self.jump(default);
        }
        for c in &all {
            self.place(c.2);
            self.statements(c.1)?;
        }
        self.place(after);
        if scoped {
            self.leave();
        }
        self.f.ctl.pop();
        self.place(brk);
        Ok(())
    }

    fn try_statement(&mut self, block: NodeId, handler: NodeId, finalizer: NodeId) -> Done<()> {
        if finalizer.is_none() {
            return self.try_catch(block, handler);
        }
        let g = self.open_finally()?;
        if handler.is_none() {
            self.statement(block, &mut Vec::new())?;
        } else {
            self.try_catch(block, handler)?;
        }
        self.close_finally(g, |c| {
            let keep = match c.f.completion {
                Some(v) => {
                    let r = c.temp()?;
                    c.emit(Op::Move { dst: r, src: v });
                    Some((r, v))
                }
                None => None,
            };
            c.clear_completion();
            c.statement(finalizer, &mut Vec::new())?;
            if let Some((r, v)) = keep {
                c.emit(Op::Move { dst: v, src: r });
            }
            Ok(())
        })
    }

    fn try_catch(&mut self, block: NodeId, handler: NodeId) -> Done<()> {
        let ast = self.ast;
        let level = self.level();
        let regs = self.temps(2)?;
        let (saved, e) = (regs, regs + 1);
        self.emit(Op::SaveScope { dst: saved });
        let from = self.here();
        let id = self.open_region();
        self.statement(block, &mut Vec::new())?;
        self.f.ctl.pop();
        let to = self.here();
        let done = self.label();
        self.jump(done);
        let caught = self.label();
        self.handler(id, from, to, caught, e);
        self.place(caught);
        self.emit(Op::LoadScope { src: saved });
        self.clear_completion();
        if let Node::Catch { scope, param, body } = ast.node(handler) {
            let scoped = scope != ScopeId::NONE;
            if scoped {
                self.enter(scope, 0)?;
            }
            if !param.is_none() {
                self.bind(param, e, Mode::Init)?;
            }
            self.statement(body, &mut Vec::new())?;
            if scoped {
                self.leave();
            }
        }
        self.place(done);
        self.free_to(level);
        Ok(())
    }

    /// Starts a stretch of code whose every way out goes through a common
    /// ending.
    fn open_finally(&mut self) -> Done<Guard> {
        let regs = self.temps(3)?;
        let entry = self.label();
        self.emit(Op::SaveScope { dst: regs + 2 });
        self.f.ctl.push(Ctl::Finally {
            entry,
            kind: regs,
            value: regs + 1,
            exits: Vec::new(),
        });
        Ok(Guard {
            regs,
            entry,
            from: self.here(),
            is_async: false,
        })
    }
    fn close_finally(&mut self, g: Guard, ending: impl FnOnce(&mut Self) -> Done<()>) -> Done<()> {
        let (kind, value, saved) = (g.regs, g.regs + 1, g.regs + 2);
        let to = self.here();
        self.emit(Op::Int { dst: kind, n: 0 });
        self.jump(g.entry);
        let caught = self.label();
        self.handler(0, g.from, to, caught, value);
        self.place(caught);
        self.emit(Op::LoadScope { src: saved });
        self.emit(Op::Int { dst: kind, n: 1 });
        self.place(g.entry);
        let exits = match self.f.ctl.pop() {
            Some(Ctl::Finally { exits, .. }) => exits,
            _ => Vec::new(),
        };
        ending(self)?;
        let next = self.label();
        self.emit(Op::TestStrictEqI {
            want: false,
            a: kind,
            n: 1,
        });
        self.jump(next);
        self.emit(Op::Throw { src: value });
        self.place(next);
        for (i, exit) in exits.iter().enumerate() {
            let next = self.label();
            self.emit(Op::TestStrictEqI {
                want: false,
                a: kind,
                n: i as i16 + 2,
            });
            self.jump(next);
            let exit = match exit {
                Exit::Return(_) => Exit::Return(value),
                e => *e,
            };
            self.exit(exit, self.f.ctl.len())?;
            self.place(next);
        }
        Ok(())
    }

    /// Leaves for somewhere else, tidying up on the way: scopes are popped,
    /// iterators closed, and a `finally` in between is entered with a note
    /// of where to go on from there.
    fn exit(&mut self, exit: Exit, from: usize) -> Done<()> {
        let mut passed = Vec::new();
        let done = self.exit_through(exit, from, &mut passed);
        let end = self.here() as u32;
        for (id, start) in passed {
            self.f.holes.push((id, start, end));
        }
        done
    }
    fn exit_through(&mut self, exit: Exit, from: usize, passed: &mut Vec<(u32, u32)>) -> Done<()> {
        let mut i = from;
        while i > 0 {
            i -= 1;
            enum Step {
                Go,
                Pop,
                Close(R, bool),
                Through(Label, R, R, i16),
                Nothing,
            }
            let step = match &mut self.f.ctl[i] {
                Ctl::Target { label, .. } if exit == Exit::To(*label) => Step::Go,
                Ctl::Target { .. } => Step::Nothing,
                Ctl::Region(id) => {
                    passed.push((*id, self.f.ops.len() as u32));
                    Step::Nothing
                }
                Ctl::Scope => Step::Pop,
                Ctl::Iter { rec, is_async } => Step::Close(*rec, *is_async),
                Ctl::Finally {
                    entry,
                    kind,
                    value,
                    exits,
                } => {
                    let same = |e: &Exit| {
                        *e == exit || matches!((e, exit), (Exit::Return(_), Exit::Return(_)))
                    };
                    let n = exits.iter().position(same).unwrap_or_else(|| {
                        exits.push(exit);
                        exits.len() - 1
                    });
                    Step::Through(*entry, *kind, *value, n as i16 + 2)
                }
            };
            match step {
                Step::Go => {
                    if let Exit::To(l) = exit {
                        self.jump(l);
                    }
                    return Ok(());
                }
                Step::Pop => {
                    self.emit(Op::PopScope);
                }
                Step::Close(rec, false) => {
                    self.emit(Op::IterClose { rec });
                }
                Step::Close(rec, true) => {
                    let level = self.level();
                    self.close_async(rec, false)?;
                    self.free_to(level);
                }
                Step::Through(entry, kind, value, n) => {
                    if let Exit::Return(r) = exit {
                        if r != value {
                            self.emit(Op::Move { dst: value, src: r });
                        }
                    }
                    self.emit(Op::Int {
                        dst: kind,
                        n: i32::from(n),
                    });
                    self.jump(entry);
                    return Ok(());
                }
                Step::Nothing => {}
            }
        }
        if let Exit::Return(r) = exit {
            if self.f.kind == FuncKind::DerivedConstructor {
                let this = self.temp()?;
                match self.find_plain(Atom::THIS) {
                    Found::Reg { r, .. } => {
                        self.emit(Op::Move { dst: this, src: r });
                    }
                    Found::Slot { slot, .. } => {
                        // All inner scopes have been popped by now.
                        let mut depth = 0;
                        for c in self.f.scopes.iter().rev() {
                            if c.find(Atom::THIS).is_some() {
                                break;
                            }
                            if c.env && matches!(c.kind, ScopeKind::Body)
                                || matches!(
                                    c.chain.as_ref().map(|c| &c.kind),
                                    Some(StaticKind::EvalVars { .. })
                                ) && c.kind == ScopeKind::With
                            {
                                depth += 1;
                            }
                        }
                        self.emit(Op::GetVar {
                            dst: this,
                            depth,
                            slot,
                        });
                    }
                    _ => {
                        self.emit(Op::Empty { dst: this });
                    }
                }
                let v = self.temp()?;
                self.emit(Op::Move { dst: v, src: r });
                self.emit(Op::DerivedReturn { src: v, this });
                self.emit(Op::Return { src: v });
            } else {
                self.emit(Op::Return { src: r });
            }
        }
        Ok(())
    }

    // ---- `using` ----

    fn with_using(&mut self, scope: ScopeId, body: List) -> Done<()> {
        let _ = scope;
        let ast = self.ast;
        let mut is_async = false;
        let mut any = false;
        for s in ast.items(body) {
            if let Node::VarDecl {
                kind: k @ (VarKind::Using | VarKind::AwaitUsing),
                ..
            } = ast.node(s)
            {
                any = true;
                is_async |= k == VarKind::AwaitUsing;
            }
        }
        if !any {
            return self.statements(body);
        }
        let g = self.open_using(is_async)?;
        self.statements(body)?;
        self.close_using(g)
    }
    fn open_using(&mut self, is_async: bool) -> Done<Guard> {
        let stack = self.temp()?;
        self.emit(Op::NewDispose {
            dst: stack,
            is_async,
        });
        self.f.using.push(stack);
        let mut g = self.open_finally()?;
        g.is_async = is_async;
        Ok(g)
    }
    fn close_using(&mut self, g: Guard) -> Done<()> {
        let stack = self.f.using.pop().unwrap_or(0);
        self.close_finally(
            Guard {
                regs: g.regs,
                entry: g.entry,
                from: g.from,
                is_async: g.is_async,
            },
            |c| {
                let (state, err) = (g.regs, g.regs + 1);
                if g.is_async {
                    let (again, done) = (c.label(), c.label());
                    c.place(again);
                    let r = c.temp()?;
                    c.emit(Op::DisposeNext {
                        dst: r,
                        stack,
                        state,
                    });
                    c.jump(done);
                    let from = c.here();
                    c.emit(Op::Await { dst: r, src: r });
                    let to = c.here();
                    c.emit(Op::Loop { to: again });
                    let failed = c.label();
                    c.handler(0, from, to, failed, r);
                    c.place(failed);
                    c.emit(Op::Suppress { state, err, src: r });
                    c.emit(Op::Loop { to: again });
                    c.place(done);
                } else {
                    c.emit(Op::Dispose { stack, state, err });
                }
                Ok(())
            },
        )
    }
    /// Notes the value of a `using` declaration for disposal.
    fn using(&mut self, kind: VarKind, src: R) -> Done<()> {
        if matches!(kind, VarKind::Using | VarKind::AwaitUsing) {
            if let Some(&stack) = self.f.using.last() {
                self.emit(Op::AddDispose {
                    is_async: kind == VarKind::AwaitUsing,
                    stack,
                    src,
                });
            }
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
struct Guard {
    regs: R,
    entry: Label,
    from: usize,
    is_async: bool,
}

#[cfg(test)]
mod tests {
    use crate::{Limits, Vm};

    fn run(source: &str) -> String {
        let mut vm = Vm::new(Limits::default());
        match vm.eval_script(source, "test") {
            Ok(v) => vm.describe(v),
            Err(t) => vm.describe(t.value()),
        }
    }

    #[test]
    fn the_last_parameter_of_a_name_wins_even_in_a_long_list() {
        for params in ["a,b,a", "a,b,c,d,e,f,g,h,a"] {
            let end = params.split(',').count() - 1;
            let args = "1,2,3,4,5,6,7,8,9";
            assert_eq!(
                run(&format!("(function({params}) {{ return a }})({args})")),
                (end + 1).to_string()
            );
            assert_eq!(
                run(&format!(
                    "(function({params}) {{
                    arguments[0] = 10;
                    const old = a;
                    a = 11;
                    return [old, arguments[0], arguments[{end}]].join()
                }})({args})"
                )),
                format!("{},10,11", end + 1)
            );
        }
    }

    #[test]
    fn a_default_can_read_an_earlier_name_in_a_long_pattern() {
        assert_eq!(
            run("(() => { const {a=1,b,c,d,e,f,g,h,i=a} = {}; return i })()"),
            "1"
        );
    }

    #[test]
    fn a_default_in_a_pattern_may_use_the_names_before_it() {
        assert_eq!(
            run("(() => { let { n = 1, m = n } = {}; return m })()"),
            "1"
        );
        assert_eq!(
            run("(() => { const [n = 2, m = n] = []; return m })()"),
            "2"
        );
        assert_eq!(run("(({ n = 3, m = n ? n : 0 }) => m)({})"), "3");
        assert_eq!(
            run("(() => { for (let { n = 4, m = n } of [{}]) return m })()"),
            "4"
        );
    }

    #[test]
    fn a_name_in_a_pattern_has_no_value_before_its_turn() {
        let early = "ReferenceError: Cannot access 'n' before initialization";
        assert_eq!(
            run("(() => { let { m = n, n = 1 } = {}; return m })()"),
            early
        );
        assert_eq!(run("(() => { let { n } = n; return n })()"), early);
        assert_eq!(run("(() => { for (let [n] of [n]) return n })()"), early);
    }

    #[test]
    fn a_value_may_be_taken_apart_into_the_variable_that_holds_it() {
        for (body, wanted) in [
            ("var x = { a: 1, b: 2 }, y; ({ a: x, b: y } = x); return x + ',' + y", "1,2"),
            ("let x = { a: null, b: 2 }, y; ({ a: x, b: y } = x); return x + ',' + y", "null,2"),
            ("var x = { a: 1, b: 2 }; var { a: x, b: y } = x; return x + ',' + y", "1,2"),
            ("let x = { a: 1, b: 2 }, y; ({ a: [x], b: y } = (x.a = [3], x)); return x + ',' + y", "3,2"),
            ("let x = { b: 2 }, y; ({ [x = 'b']: y } = x); return x + ',' + y", "b,2"),
            ("let x = { b: 2 }, y, z; ({ a: z = x = 5, b: y } = x); return x + ',' + y", "5,2"),
            ("let x, y; ({ a: x, b: y } = x = { a: 1, b: 2 }); return x + ',' + y", "1,2"),
            ("let x = { a: 1, b: 2 }, o = x; return ({ a: x } = x) === o", "true"),
        ] {
            assert_eq!(run(&format!("(() => {{ {body} }})()")), wanted, "{body}");
        }
    }

    #[test]
    fn a_default_in_a_pattern_does_not_move_where_the_value_goes() {
        for (body, wanted) in [
            (
                "let x = { b: 1 }, y = x; ({ a: x.b = (x = 5) } = {}); return y.b + ',' + x",
                "5,5",
            ),
            (
                "let x = [0, 0], k = 0; [x[k] = ++k] = []; return x + ',' + k",
                "1,0,1",
            ),
        ] {
            assert_eq!(run(&format!("(() => {{ {body} }})()")), wanted, "{body}");
        }
    }

    /// Each text gives one string, the same every time it runs: by the book at
    /// first, then by the steps, and by what those have noted.
    fn runs_the_same(texts: &[(&str, &str)]) {
        let mut vm = Vm::new(Limits::default());
        for (text, wanted) in texts {
            let again = format!(
                "(function () {{
                   function once() {{ {text} }}
                   var all = new Set();
                   for (var turn = 0; turn < 12; turn++) all.add(once());
                   return [...all].join(' and ');
                 }})()"
            );
            let v = vm
                .eval_script(&again, "test")
                .unwrap_or_else(|_| panic!("{text}"));
            assert_eq!(&vm.describe(v), wanted, "{text}");
        }
    }

    #[test]
    fn fields_are_there_before_the_constructor_starts() {
        runs_the_same(&[
            (
                "var order = '';
                 class A {
                   #p = (order += 'p', 2);
                   f = (order += 'f', this.#p + 1);
                   constructor(x = (order += 'x', 4)) { order += 'c'; this.x = x + this.#p; }
                 }
                 var a = new A(), b = new A(7);
                 return [order, a.f, a.x, b.x, Object.keys(b)].join()",
                "pfxcpfc,3,6,9,f,x",
            ),
            // Its own handlers do not see what goes wrong with them.
            (
                "class B {
                   f = missing;
                   constructor() { try { this.g = 1; } catch { return {}; } }
                 }
                 try { new B(); return 'made'; } catch (e) { return e.name; }",
                "ReferenceError",
            ),
            (
                "class C { static #n = 1; #m = 1; static of(o) { return o.#m + C.#n; } }
                 class D { #m = 1; }
                 try { return C.of(new C()) + C.of(new D()); } catch (e) { return e.name; }",
                "TypeError",
            ),
            (
                "class E { v = 1; constructor() { return arguments[0]; } }
                 class F extends E { w = this.v; }
                 return [new F().w, new F({ v: 3 }).w, new E(5).v].join()",
                "1,3,1",
            ),
        ]);
    }

    #[test]
    fn a_text_evaluated_again_means_what_its_place_gives_it() {
        let mut vm = Vm::new(Limits::default());
        let text = "
            function add(x) { eval('var y = x + 1'); return y; }
            function lone(x) { 'use strict'; eval('var y = x + 1'); return typeof y; }
            function near(x) { { let x = 5; var p = eval('x'); } return p + eval('x'); }
            function tag(s) { return s; }
            var all = [];
            for (var i = 0; i < 3; i++) {
                var f = eval('(function () {})');
                all.push(add(i), lone(i), near(i), f === eval('(function () {})'),
                    eval('tag`a`') === eval('tag`a`'), (0, eval)('typeof all.push'));
            }
            all.join(' ')";
        let v = vm.eval_script(text, "test").expect("runs");
        assert_eq!(
            vm.describe(v),
            "1 undefined 5 false false function \
             2 undefined 6 false false function \
             3 undefined 7 false false function"
        );
    }

    #[test]
    fn code_that_was_let_go_is_made_again_and_does_the_same() {
        let mut vm = Vm::new(crate::Limits::default());
        let mut run = |code: &str| match vm.eval_script(code, "t") {
            Ok(v) => vm.describe(v),
            Err(t) => vm.describe(t.value()),
        };
        run("var n = 0, kept = [], tags = [];
            function tag(t) { tags.push(t); return t; }
            function outer(a, b = () => a) {
              class C { #p = a; x = () => this.#p; static s = 5; get q() { return this.#p; } }
              class D extends C {}
              function inner(z) { return a + b() + z + new D().x() + C.s; }
              const early = (function () { return function () { return ++n; }; })();
              kept.push(inner, early);
              return { inner, early, m() { return `${a}`; }, q: new D().q, 'a b'() { return 1; } };
            }
            function* steps() { for (var i = 0; ; i++) yield i; }
            function tagged() { return tag`a${1}b`; }
            function direct(x) { return eval('() => x + 1'); }
            function fails() { null.x; }
            var o = outer(1), g = steps(), t1 = tagged(), d = direct(4);
            g.next(); o.inner(2); o.early(); o.m(); d();");
        let look = "[o.inner(2), o.early(), o.m(), o.q, o['a b'](), g.next().value,
              tagged() === t1, d(), kept[0] === o.inner, outer(3).inner(1), String(o.inner).length,
              o.inner.name, o.early.name, kept.length, outer.length,
              (() => { try { fails() } catch (e) { return e.stack.includes('fails (t:') } })()].join()";
        let first = run(look);
        let numbers = vm.funcs.len();
        for turn in 1..5 {
            // Nobody has called anything between these two.
            vm.let_code_go();
            vm.let_code_go();
            let gone = |f: &crate::code::FuncTemplate| f.code.is_none();
            let out = vm.funcs[..numbers].iter().filter(|f| gone(f)).count();
            assert!(turn > 1 || out > 9, "{out} are gone");
            vm.collect_garbage();
            let mut run = |code: &str| match vm.eval_script(code, "t") {
                Ok(v) => vm.describe(v),
                Err(t) => vm.describe(t.value()),
            };
            let again = run(look);
            let count = |s: &str, at: usize| s.split(',').nth(at).unwrap_or("").to_string();
            for at in (0..16).filter(|&at| ![1, 5, 13].contains(&at)) {
                assert_eq!(count(&first, at), count(&again, at), "{at} of {again}");
            }
            assert_eq!(count(&again, 1), (turn + 2).to_string(), "{again}");
            assert_eq!(count(&again, 5), (turn + 1).to_string(), "{again}");
        }
    }
    #[test]
    fn a_method_whose_code_was_let_go_is_not_called_by_the_quick_way() {
        let mut vm = Vm::new(crate::Limits::default());
        let long = "k = (k * 3 + 1) % 1000; ".repeat(40);
        let first = format!(
            "class A {{ constructor(n) {{ this.n = n; }} size() {{ let k = this.n; {long} return k; }} }}
            const list = [new A(1), new A(2), new A(3)];
            function total(n) {{ let s = 0; for (let i = 0; i < n; i++) s += list[i % 3].size(); return s; }}
            total(60)"
        );
        let run = |vm: &mut Vm, code: &str| match vm.eval_script(code, "t") {
            Ok(v) => vm.describe(v),
            Err(t) => vm.describe(t.value()),
        };
        let sum = run(&mut vm, &first);
        for _ in 0..4 {
            vm.let_code_go();
            assert_eq!(run(&mut vm, "total(60)"), sum);
        }
    }
    #[test]
    fn the_property_behind_the_near_ones_is_kept_whatever_follows() {
        runs_the_same(&[
            (
                "var o = { a: 1, b: 2, c: 3, d: 4, e: 5 }, all = Object.values(o);
                 o.e = 6; all.push(o.e); o.f = 7; all.push(o.e, o.f); o.e++;
                 return all + ' ' + JSON.stringify(o)",
                "1,2,3,4,5,6,6,7 {\"a\":1,\"b\":2,\"c\":3,\"d\":4,\"e\":7,\"f\":7}",
            ),
            (
                "function Five() { this.a = 1; this.b = 2; this.c = 3; this.d = 4; this.e = 5 }
                 var o = new Five(), p = new Five(); p.f = 6; p[0] = 'x'; o[1] = 'y';
                 delete o.e; o.g = 8; delete p.a;
                 return JSON.stringify([o, p, { ...p }, Object.assign({}, new Five())])",
                "[{\"1\":\"y\",\"a\":1,\"b\":2,\"c\":3,\"d\":4,\"g\":8},\
                  {\"0\":\"x\",\"b\":2,\"c\":3,\"d\":4,\"e\":5,\"f\":6},\
                  {\"0\":\"x\",\"b\":2,\"c\":3,\"d\":4,\"e\":5,\"f\":6},\
                  {\"a\":1,\"b\":2,\"c\":3,\"d\":4,\"e\":5}]",
            ),
            (
                "var o = {}, said = 0; for (var i = 0; i < 40; i++) o['n' + i] = i;
                 for (var k in o) said += o[k]; for (i = 39; i > 3; i--) delete o['n' + i];
                 o.x = 1; o.y = 2; return said + JSON.stringify(o)",
                "780{\"n0\":0,\"n1\":1,\"n2\":2,\"n3\":3,\"x\":1,\"y\":2}",
            ),
        ]);
    }

    #[test]
    fn the_property_behind_the_near_ones_outlives_a_collection_and_a_new_kind() {
        let mut vm = Vm::new(Limits::default());
        let made = "globalThis.o = { a: 1, b: 2, c: 3, d: 4, e: ['kept'] }; o";
        let o = vm.eval_script(made, "test").expect("runs");
        vm.collect_garbage();
        let kept = "o.e[0] + new Array(100).fill('z').length";
        let v = vm.eval_script(kept, "test").expect("runs");
        assert_eq!(vm.describe(v), "kept100");
        let o = o.as_object().expect("an object");
        vm.heap.obj_mut(o).kind = crate::data::Kind::date(0.0);
        let v = vm
            .eval_script("o.f = 1; o.e[0] + o.f", "test")
            .expect("runs");
        assert_eq!(vm.describe(v), "kept1");
    }

    #[test]
    fn short_lists_are_like_long_ones() {
        runs_the_same(&[
            (
                "var a = [1, 2, 3]; a.name = 'x'; a.push(4); a[4] = 5;
                 return a + a.name + a.length + Object.keys(a)",
                "1,2,3,4,5x50,1,2,3,4,name",
            ),
            (
                "var a = []; for (var i = 0; i < 6; i++) a[i] = i; a.length = 3; a.more = 9;
                 return a + '|' + a.pop() + a.shift() + '|' + a + a.more",
                "0,1,2|20|19",
            ),
            (
                "var a = new Array(3); a[2] = 1; var b = [, 5, ,]; delete a[2];
                 return (0 in a) + ' ' + (1 in b) + (2 in b) + a.length + b.length + (2 in a)",
                "false truefalse33false",
            ),
            (
                "'use strict'; var a = Object.freeze([1, 2]), said = 0;
                 try { a[0] = 3 } catch (e) { said++ } try { a.push(3) } catch (e) { said++ }
                 return a + ' ' + said",
                "1,2 2",
            ),
            (
                "var a = [3, 1, 2]; a.sort().reverse(); a.splice(1, 1, 7, 8, 9); a.unshift(0);
                 a.copyWithin(0, 1, 3); a.fill(6, 4); return a + '|' + a.slice(1, 3) + a.concat([4])",
                "3,7,7,8,6,6|7,73,7,7,8,6,6,4",
            ),
            (
                "class List extends Array { sum() { return this.reduce((x, y) => x + y, this.start) } }
                 var a = new List(); a.start = 1; a.push(2, 3); return a.sum() + ' ' + a.length",
                "6 2",
            ),
            (
                "var a = [1, 2]; a[70000] = 3; delete a[70000]; a.length = 2; a.push(4);
                 return a.join() + a.length",
                "1,2,43",
            ),
            (
                "function put(a, i, v) { a[i] = v; return a }
                 var a = put(put([], 0, 1), 1, 2), said = 0;
                 Object.defineProperty(Array.prototype, 2, { set() { said++ }, configurable: true });
                 put(a, 2, 3); a.push(4); delete Array.prototype[2]; put(a, 2, 5);
                 return a.length + ' ' + a + ' ' + said",
                "3 1,2,5 2",
            ),
            (
                "function put(a, i, v) { a[i] = v; return a }
                 var above = [], said = [];
                 function under() { var a = new Array(6); a.__proto__ = above; return a }
                 for (var i = 0; i < 3; i++) put(under(), 0, 1);
                 var a = under(); said.push(a[1]); put(above, 0, 'x'); put(above, 1, 'y');
                 said.push(a[0], a[1], a.indexOf('y')); above.length = 0;
                 put(a, 2, 1); above.length = 4; above[3] = 'z'; said.push(a[3], a.join(''));
                 above.length = 0; put(a, 1, 1);
                 Object.defineProperty(above, 4, { value: 'fixed', configurable: true });
                 put(a, 4, 2); said.push(a[4]); return said.join()",
                ",x,y,1,z,1z,fixed",
            ),
        ]);
    }

    #[test]
    fn strings_give_their_letters_whole() {
        runs_the_same(&[
            (
                "var sizes = [];
                 for (var c of 'a\\u{1F600}b\\uD800') sizes.push(c.length);
                 var [x, y, ...z] = '\\u{1F600}hey';
                 return [sizes, [...'xy'].reverse(), x.length, y, z].join()",
                "1,2,1,1,y,x,2,h,e,y",
            ),
            (
                "var proto = Object.getPrototypeOf(''[Symbol.iterator]());
                 var next = proto.next, closed = 0;
                 proto.return = function () { closed++; return {}; };
                 for (var c of 'ab') break;
                 proto.next = function () { return { done: true }; };
                 var none = [...'ab'].length;
                 proto.next = next;
                 delete proto.return;
                 return [closed, none, [...'ab'].length].join()",
                "1,0,2",
            ),
        ]);
    }

    #[test]
    fn arguments_that_wait_for_an_object_cannot_be_told_from_one() {
        let mut vm = Vm::new(Limits::default());
        for (text, wanted) in [
            // Passed on, and only looked at.
            (
                "function sum() { return arguments.length + ':' + arguments[0] + arguments[3]; }
                 function on() { return sum.apply(this, arguments); }
                 on(1, 2) + on(1, 2, 3, 4)",
                "2:1undefined4:14",
            ),
            // Written to in every way there is.
            (
                "function a(p) { arguments[0] = 2; return p; }
                 function b(p) { arguments[0]++; return p; }
                 function c(p) { [arguments[0]] = [2]; return p; }
                 function d(p) { for (arguments[0] of [2]); return p; }
                 function e(p) { var q = arguments; q[0] = 2; return p; }
                 function f(p) { p = 2; return arguments[0]; }
                 function g(p) { return arguments[0](), p; }
                 [a(1), b(1), c(1), d(1), e(1), f(1),
                  g(function () { this[0] = 2; })].join()",
                "2,2,2,2,2,2,2",
            ),
            // The same object each time, with all that belongs to it.
            (
                "function h() {
                   var list = arguments;
                   return [list === arguments, list.callee === h, arguments.length,
                           typeof arguments[Symbol.iterator], arguments[-1]].join();
                 }
                 h(1, 2)",
                "true,true,2,function,",
            ),
            // `apply` need not be what it mostly is.
            (
                "var o = { apply: function (x, list) { return list.length + x; } };
                 (function () { return o.apply('x', arguments); })(1, 2, 3)",
                "3x",
            ),
        ] {
            // Once by the book, then by the steps.
            for _ in 0..3 {
                let v = vm
                    .eval_script(text, "test")
                    .unwrap_or_else(|_| panic!("{text}"));
                assert_eq!(vm.describe(v), wanted, "{text}");
            }
        }
    }

    #[test]
    fn every_kind_of_class_member_may_have_a_number_for_a_name() {
        let members = [
            ("5() { return 7 }", "f(5)()"),
            ("*5() { yield 7 }", "f(5)().next().value"),
            ("async 5() {}", "f(5)() instanceof Promise && 7"),
            ("async *5() {}", "typeof f(5)().next === 'function' && 7"),
            ("get 5() { return 7 }", "f(5)"),
            ("set 5(v) { this.x = v }", "(o[5] = 7, o.x)"),
            ("5 = 7", "f(5)"),
            ("5", "f(5) === undefined && 7"),
            ("accessor 5 = 7", "f(5)"),
            ("accessor 5", "(o[5] = 7, f(5))"),
            ("accessor '5' = 7", "f(5)"),
            ("accessor 5n = 7", "f(5)"),
            ("accessor 0.5 = 7", "f(0.5)"),
            ("accessor 4294967295 = 7", "f(4294967295)"),
            ("accessor 3000000000 = 7", "f(3000000000)"),
            ("accessor [5] = 7", "f(5)"),
            ("@d 5() { return 7 }", "f(5)()"),
            ("@d get 5() { return 7 }", "f(5)"),
            ("@d set 5(v) { this.x = v }", "(o[5] = 7, o.x)"),
            ("@d 5 = 7", "f(5)"),
            ("@d accessor 5 = 7", "f(5)"),
            ("5 = () => {}; 6 = this[5].name", "f(6) + 2"),
        ];
        for (member, read) in members {
            for (word, object) in [("", "new C"), ("static ", "C")] {
                let at = member.rfind("@d ").map_or(0, |i| i + 3);
                let (before, after) = member.split_at(at);
                let after = after.replace("; ", &format!("; {word}"));
                let text = format!(
                    "'use strict'; const d = (v, c) => {{ if (c.name !== '5') throw c.name }};
                     class C {{ {before}{word}{after} }}
                     const o = {object}, f = k => o[k];
                     {read}"
                );
                let expected = if read.contains("+ 2") { "52" } else { "7" };
                assert_eq!(run(&text), expected, "{word}{member}");
            }
        }
    }

    #[test]
    fn what_super_means_is_settled_before_the_arguments_are_worked_out() {
        let text = "
            function A() { this.a = 1 }
            class B extends A { constructor() { super(Object.setPrototypeOf(B, null)) } }
            const out = [new B().a];
            try { new B } catch (e) { out.push(e.name) }
            class P { m() { return 'P' } }
            class Q extends P {
                m() { return super.m(cut()) }
                n() { return super[cut()] }
                o() { super.x = cut(); return this.x }
            }
            const cut = () => (Object.setPrototypeOf(Q.prototype, null), 'm');
            const again = () => Object.setPrototypeOf(Q.prototype, P.prototype);
            const q = new Q;
            out.push(q.m());
            again();
            try { q.n() } catch (e) { out.push(e.name) }
            again();
            out.push(q.o());
            out.join()";
        assert_eq!(run(text), "1,TypeError,P,TypeError,m");
    }

    #[test]
    fn short_functions_of_the_language_give_the_same_in_a_step_as_in_a_call() {
        let text = r#"
            const odd = [0, -0, 1, -1, 5, 0.5, -0.5, 0.4999999999999999, 1.5, 2.5, -1.5, -2.5, 3.7,
                -3.2, 255, 256, 65535, 65536, 2147483647, -2147483648, 2147483647.5, -2147483648.5,
                4294967295, 4294967296.5, 9007199254740993, 1e300, Infinity, -Infinity, NaN, '3', '',
                'x', null, undefined, true, { valueOf: () => 2.5 }, [7]];
            const rope = 'ab' + String(Math.max(1, 2)) + 'c\u0100'.repeat(20);
            const texts = ['', 'abc', '\u00ff\u0100z', rope];
            const same = (a, b) => Object.is(a, b);
            const wrong = [];
            // The step is chosen at the first call, and then sees everything.
            const one = (f, g) => { for (const x of odd)
                if (!same(g(x), Reflect.apply(f, Math, [x]))) wrong.push(f.name + ' ' + String(x)); };
            const two = (f, g) => { for (const x of odd) for (const y of odd)
                if (!same(g(x, y), Reflect.apply(f, Math, [x, y]))) wrong.push(f.name + ' ' + String(x) + ' ' + String(y)); };
            for (let round = 0; round < 3; round++) {
                one(Math.floor, x => Math.floor(x)); one(Math.ceil, x => Math.ceil(x));
                one(Math.trunc, x => Math.trunc(x)); one(Math.round, x => Math.round(x));
                one(Math.abs, x => Math.abs(x)); one(Math.sqrt, x => Math.sqrt(x));
                one(String.fromCharCode, x => String.fromCharCode(x));
                two(Math.min, (x, y) => Math.min(x, y)); two(Math.max, (x, y) => Math.max(x, y));
                two(Math.imul, (x, y) => Math.imul(x, y));
                for (const t of texts) {
                    one(function code(x) { return Reflect.apply(''.charCodeAt, t, [x]) },
                        x => t.charCodeAt(x));
                    one(function char(x) { return Reflect.apply(''.charAt, t, [x]) }, x => t.charAt(x));
                }
            }
            // One place that calls first one function and then another.
            const M = { f: Math.floor };
            const by = x => M.f(x);
            by(1.5); by(1.5); M.f = Math.ceil; const up = by(1.5); M.f = x => x * 2;
            // Lists that are not plain, and what comes back.
            const got = [], add = (l, x) => l.push(x);
            for (const l of [[], [1], Object.assign([1, 2], { length: 5 }), { length: 3, push: [].push }])
                got.push(add(l, 9), add(l, 8), l.length);
            for (const l of [Object.freeze([1]), Object.defineProperty([1], 'length', { writable: false })])
                try { add(l, 1); got.push('no') } catch (e) { got.push(e.name, l.length) }
            // Methods and elements by names in registers.
            const names = ['charCodeAt', 'length', 'at', 'missing', 0], o = { at() { return this === o }, length: 4 };
            const call = (x, i, ...a) => { try { return x[names[i]](...a) } catch (e) { return e.name } };
            const m = (x, i, a) => { try { return x[names[i]](a) } catch (e) { return e.name } };
            for (let i = 0; i < 3; i++)
                got.push(m('abc', 0, 1), m('abc', 2, -1), m('abc', 3), m('abc', 1), m(o, 2), m(o, 3), m([x => x], 4, 6), m(null, 0), m(5, 2));
            wrong.join() + ';' + up + ';' + by(3) + ';' + got.join()"#;
        let nine = "98,c,TypeError,TypeError,true,TypeError,6,TypeError,TypeError";
        assert_eq!(
            run(text),
            format!(";2;6;1,2,2,2,3,3,6,7,7,4,5,5,TypeError,1,TypeError,1,{nine},{nine},{nine}")
        );
    }

    #[test]
    fn a_number_names_what_a_table_has_wherever_it_keeps_it() {
        let text = "
            'use strict';
            const read = (x, i) => x[i], call = (x, i) => { try { return x[i](2) } catch (e) { return e.name } };
            const above = { 7: 'far', get 8() { return this === t }, 70000: y => y + 1 };
            const t = Object.create(above), out = [];
            t[90000] = 'own'; t[80000] = function () { return this === t };
            const list = [1, , 3], odd = new Proxy({}, { get: (o, k) => typeof k + k });
            Array.prototype[1] = 'under';
            for (let i = 0; i < 3; i++)
                out.push(read(t, 90000), read(t, 7), read(t, 8), read(t, 9), read(t, -1), read(t, 1.5),
                    call(t, 80000), call(t, 70000), call(t, 9), read(list, 1), read(list, 5),
                    read(odd, 3), read('ab', 1), read('ab', 2), read(new String('xy'), 1), read(5, 0));
            delete Array.prototype[1]; out.push(read(list, 1));
            delete t[90000]; out.push(read(t, 90000)); above[90000] = 'late'; out.push(read(t, 90000));
            Object.defineProperty(t, 90001, { get: () => 'asked' }); out.push(read(t, 90001));
            const o = { 5: 'five', '6': 'six', 2147483648: 'large', '07': 'text', [4]: 'four' };
            out.push(Object.keys(o), o[5] + o['6'] + o[2147483648] + o['07']);
            out.join()";
        let one = "own,far,true,,,,true,3,TypeError,under,,string3,b,,y,";
        let end = "4,5,6,2147483648,07,fivesixlargetext";
        assert_eq!(run(text), format!("{one},{one},{one},,,late,asked,{end}"));
    }

    #[test]
    fn a_table_is_given_new_names_unless_something_is_in_the_way() {
        let text = "
            const put = (o, k, v) => { 'use strict'; try { o[k] = v; return o[k] } catch (e) { return e.name } };
            const names = Object.keys({ a: 0, set: 0, fixed: 0, name: 0, length: 0, below: 0 }), out = [];
            const above = { set set(v) { out.push('set' + v) } };
            Object.defineProperty(above, 'fixed', { value: 1 });
            for (const make of [() => ({}), () => Object.create(above), () => Object.freeze({}),
                    () => function f() {}, () => [], () => Object.preventExtensions({ a: 1 }), () => 'text'])
                for (const n of names) out.push(put(make(), n, 7));
            const p = {}, o = Object.create(p); o.x; put(p, 'below', 1); out.push(o.below);
            const t = {}; for (const n of names) put(t, n, n); out.push(Object.keys(t).join('+'));
            out.join()";
        assert_eq!(
            run(text),
            "7,7,7,7,7,7,7,set7,,TypeError,7,7,7,\
             TypeError,TypeError,TypeError,TypeError,TypeError,TypeError,\
             7,7,7,TypeError,TypeError,7,7,7,7,7,7,7,\
             7,TypeError,TypeError,TypeError,TypeError,TypeError,\
             TypeError,TypeError,TypeError,TypeError,TypeError,TypeError,\
             1,a+set+fixed+name+length+below"
        );
    }

    #[test]
    fn a_function_that_ends_in_a_call_makes_way_for_it() {
        let text = "
            'use strict';
            const out = [];
            const odd = n => n ? even(n - 1) : 'odd', even = n => n ? odd(n - 1) : 'even';
            out.push(odd(100001), even(100001));
            function told() { return [this && this.n, arguments.length, ...arguments].join('+') }
            const by = { n: 1, told, tell(a) { return this.told(a, 2) }, pass() { return told(...arguments) } };
            function fewer(a, b, c) { return [a, b, c, this].join('+') }
            function more(a, b, c) { let d = a; { let e = b; return fewer(e) } }
            function* some() { return told(1) } async function later() { return told(2) }
            class A { constructor() { return made(this) } static of() { return new this() } }
            function made(x) { x.is = new.target === undefined; return x }
            function native(a, b) { return Math.max(a, b) } function bound(f) { return f(3) }
            function fails() { return null_() } const null_ = undefined;
            function caught() { try { return fails() } catch (e) { return e.name } finally { out.push('last') } }
            function keeps() { const all = arguments; return (() => told(all[1], all.length))() }
            function calls(f) { return f.call(by, 4) } function spread(f, l) { return f.apply(null, l) }
            for (let i = 0; i < 3; i++)
                out.push(by.tell(5), by.pass(6, 7), more(1, 2, 3), some().next().value, A.of().is, native(3, 9),
                    bound(told.bind({ n: 8 })), caught(), keeps(1, 2), calls(told), spread(told, [1, 2]),
                    [3, 1, 2].map(x => native(x, 2)).join('-'), bound(x => class { static y = x }.y));
            let said; later().then(x => said = x);
            out.join()";
        let one =
            "last,1+2+5+2,+2+6+7,2+++,+1+1,true,9,8+1+3,TypeError,+2+2+2,1+1+4,+2+1+2,3-2-2,3";
        assert_eq!(run(text), format!("even,odd,{one},{one},{one}"));
    }

    #[test]
    fn names_are_looked_for_where_a_program_says() {
        let text = "
            const has = (k, o) => { try { return k in o } catch (e) { return e.name } }, s = Symbol(), out = [];
            const o = Object.create({ up: 1, get got() { return out.push('no') } }, { own: { value: 1 } });
            o[s] = 1; o[3] = 1; function f() {}
            for (let i = 0; i < 3; i++)
                out.push(has('up', o), has('own', o), has('got', o), has('none', o), has(s, o), has(3, o), has('3', o),
                    has('name', f), has('length', []), has('x', 'x'), has('p', new Proxy({}, { has: (o, k) => k == 'p' })));
            var free = 'free', x = 'outer', hidden = 'outer';
            const box = { x: 'inner', hidden: 'inner', [Symbol.unscopables]: { hidden: true } };
            const look = new Function('box', 'with (box) { return () => x + hidden + free + typeof none }')(box);
            this.x = x; this.hidden = hidden; this.free = free;
            out.push(look(), look()); delete box.x; out.push(look()); box.free = 'mine'; out.push(look());
            out.join()";
        let one = "true,true,true,false,true,true,true,true,true,TypeError,true";
        assert_eq!(
            run(text),
            format!(
                "{one},{one},{one},innerouterfreeundefined,innerouterfreeundefined,\
                 outerouterfreeundefined,outeroutermineundefined"
            )
        );
    }

    #[test]
    fn a_walk_over_names_sees_what_becomes_of_them() {
        let text = "
            const out = [];
            const walk = (o, f) => { let all = ''; for (const k in o) { all += k; f && f(o, k) } return all };
            const o = () => Object.create({ up: 1, b: 2 }, Object.getOwnPropertyDescriptors({ a: 1, b: 2, c: 3, 4: 5 }));
            for (let i = 0; i < 3; i++)
                out.push(walk(o()), walk(o(), (o, k) => { delete o.c }), walk(o(), (o, k) => { o.d = 1 }),
                    walk(o(), o => Object.defineProperty(o, 'c', { enumerable: false })),
                    walk('ab'), walk(null), walk([7, 8]), walk({}));
            out.join()";
        let one = "4abcup,4abup,4abcup,4abup,01,,01,";
        assert_eq!(run(text), format!("{one},{one},{one}"));
    }

    #[test]
    fn a_choice_is_made_by_the_value_and_not_by_its_kind() {
        let text = "
            const pick = x => { switch (x) { case 1: return 'a'; case 2: return 'b'; case 3: return 'c';
                case 5: return 'e'; case 6: return 'f'; default: return '-' } };
            const all = [1, 2, 3, 4, 5, 6, 0, -1, 7, 2.5, 3 + 0.0, -0, NaN, '1', null, 2147483647, -2147483648, 1e300];
            const once = () => all.map(pick).join('');
            const { a } = { a: 1 }, open = x => { try { const { a } = x; return a } catch (e) { return e.name } };
            const text = (x, y) => `${x}${y}` + (x + y), out = [];
            for (let i = 0; i < 3; i++)
                out.push(once(), open({ a: 2 }), open(null), open('x'), open(undefined), text('p', 'q'), text('p', 1), text(1, 2));
            out.join()";
        let one = "abc-ef----c-------,2,TypeError,,TypeError,pqpq,p1p1,123";
        assert_eq!(run(text), format!("{one},{one},{one}"));
    }

    #[test]
    fn a_text_that_gets_too_long_is_refused_and_the_rest_goes_on() {
        let text = "
            const twice = s => s + s; let s = 'ab', n = 0;
            try { for (;;) { s = twice(s); n++ } } catch (e) { s = e.name }
            s + n + twice('x')";
        assert_eq!(run(text), "RangeError27xx");
    }

    #[test]
    fn a_name_that_an_object_did_not_have_is_found_once_it_has_it() {
        let text = "
            const names = ['a', 'b', 'c'], p = {}, o = Object.create(p), out = [];
            const read = (x, i) => x[names[i]];
            for (let i = 0; i < 40; i++) p['x' + i] = i;
            for (let i = 0; i < 3; i++) out.push(read(o, i), read(p, i));
            p.a = 1; out.push(read(o, 0), read(p, 0));
            o.b = 2; out.push(read(o, 1), read(p, 1));
            delete p.a; out.push(read(o, 0)); p.a = 3; out.push(read(o, 0));
            Object.prototype.c = 4; out.push(read(o, 2)); delete Object.prototype.c; out.push(read(o, 2));
            Object.defineProperty(p, 'c', { get: () => 5, configurable: true }); out.push(read(o, 2));
            Object.setPrototypeOf(o, null); out.push(read(o, 0), read(o, 1));
            out.join()";
        assert_eq!(run(text), ",,,,,,1,1,2,,,3,4,,5,,2");
    }

    #[test]
    fn a_class_hands_on_its_arguments_and_what_it_makes_follows_its_prototype() {
        let text = "
            class A { constructor(...a) { this.n = a.length; this.a = a[a.length - 1] } }
            class B extends A {}
            class C extends B { f = this.n + 1 }
            class D extends C { constructor(a, b) { super(a, b, 3); this.b = b } }
            class E extends A { constructor(a) { const go = () => super(a, 2); go(); this.e = a } }
            const out = [], many = Array(70000).fill(5);
            for (let i = 0; i < 3; i++) {
                for (const o of [new B, new B(1), new C(1, 2), new D(1, 2), new E(1)])
                    out.push(Object.values(o).join(':'));
                out.push(new B(...many).n, new C(...many).f);
            }
            function F() {}
            const made = p => Object.getPrototypeOf(Reflect.construct(A, [], F)) === p;
            const old = F.prototype;
            out.push(made(old), made(old), made(F.prototype = {}), made(F.prototype));
            F.prototype = 1;
            out.push(made(Object.prototype));
            out.push(new B instanceof B, new D instanceof D, new D().constructor === D);
            // One that is made by way of another class is not an object of it.
            out.push(Object.getPrototypeOf(Reflect.construct(C, [], D)) === D.prototype);
            out.push(Object.getPrototypeOf(new C) === C.prototype);
            out.join()";
        let one = "0:,1:1,2:2:3,3:3:4:2,2:2:1,70000,70001";
        assert_eq!(
            run(text),
            format!("{one},{one},{one}{}", ",true".repeat(10))
        );
    }

    #[test]
    fn all_of_a_class_is_strict_and_what_follows_it_is_not() {
        let text = "
            const o = Object.freeze({ x: 1 }), out = [];
            const what = f => { try { f(); out.push('-') } catch (e) { out.push(e.name) } };
            what(() => { class A { [o.x = 2]() {} } });
            what(() => { class A extends (o.x = Object) {} });
            what(() => { (class { static [delete o.x] = 1 }) });
            what(() => { (class { [(nobody = 1)]() {} }) });
            what(() => { class A { [1]() {} } o.x = 2; delete o.x; somebody = 1 });
            out.push(somebody, typeof nobody);
            out.join()";
        assert_eq!(
            run(text),
            "TypeError,TypeError,TypeError,ReferenceError,-,1,undefined"
        );
    }

    #[test]
    fn a_function_declared_by_eval_gets_no_object_of_a_with_around_the_call() {
        let text = "
            const f = `function g() { 'use strict'; return this } `;
            const o = { h() { 'use strict'; return this }, g: 1 }, out = [];
            (function () { eval(f); with (o) out.push(h() === o); with ({}) out.push(g()) })();
            (function () { with ({}) { eval(f); out.push(g()) } })();
            (function () { with (o) { eval(f); out.push(typeof g) } out.push(typeof g) })();
            out.map(String).join()";
        assert_eq!(run(text), "true,undefined,undefined,number,function");
    }

    #[test]
    fn using_in_a_static_block_is_disposed_of_at_its_end() {
        let text = "
            const out = [];
            const of = name => ({ [Symbol.dispose]() { out.push(name) } });
            class C {
                static { using a = of('a'), b = of('b'); out.push('body') }
                static x = out.push('x');
            }
            out.join()";
        assert_eq!(run(text), "body,b,a,x");
    }
}
