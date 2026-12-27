//! The syntax tree, as the parser leaves it and the compiler reads it.
//!
//! Nodes live in one flat array and refer to each other by number, so a tree
//! costs one allocation that grows, and dropping the body of a function that
//! nobody has called yet is a matter of cutting that array back.

use crate::atom::Atom;
use std::rc::Rc;

/// A node's place in [`Ast::nodes`]. [`NodeId::NONE`] stands for an absent
/// optional child.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub struct NodeId(pub u32);

impl NodeId {
    pub const NONE: NodeId = NodeId(u32::MAX);
    pub fn get(self) -> Option<NodeId> {
        (self != Self::NONE).then_some(self)
    }
    pub fn is_none(self) -> bool {
        self == Self::NONE
    }
}

/// A list of nodes: a place in [`Ast::extra`] holding the length, followed by
/// that many node numbers. [`List::EMPTY`] is a list with nothing in it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct List(pub u32);

impl List {
    pub const EMPTY: List = List(u32::MAX);
}

/// A place in [`Ast::funcs`].
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct FuncId(pub u32);
/// A place in [`Ast::classes`].
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct ClassId(pub u32);
/// A place in [`Ast::scopes`].
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct ScopeId(pub u32);

impl ScopeId {
    pub const NONE: ScopeId = ScopeId(u32::MAX);
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum UnaryOp {
    Neg,
    Plus,
    Not,
    BitNot,
    Typeof,
    Void,
    Delete,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Exp,
    BitAnd,
    BitOr,
    BitXor,
    Shl,
    Shr,
    UShr,
    Eq,
    Ne,
    StrictEq,
    StrictNe,
    Lt,
    Le,
    Gt,
    Ge,
    In,
    Instanceof,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LogicalOp {
    And,
    Or,
    Nullish,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AssignOp {
    /// `=`
    Set,
    /// `+=`, `**=`, `>>>=` and so on.
    Bin(BinOp),
    /// `&&=`, `||=`, `??=`
    Logical(LogicalOp),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum VarKind {
    Var,
    Let,
    Const,
    Using,
    AwaitUsing,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PropKind {
    /// `key: value`. Also shorthand `a`, where value is `Ident(a)`.
    Init,
    /// `__proto__: value`, not computed and not shorthand: sets the prototype.
    Proto,
    /// `key() {}`, generators and async included; value is `Function`.
    Method,
    Get,
    Set,
}

/// One syntax node. Sixteen bytes; keep it that way.
///
/// Children that may be missing are [`NodeId::NONE`].
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Node {
    // ---- Expressions ----
    /// A reference to a variable, or a bound name inside a pattern.
    /// `undefined`, `NaN` and `arguments` are ordinary identifiers.
    Ident(Atom),
    This,
    Null,
    True,
    False,
    Num(f64),
    Str(Atom),
    /// The literal's digits without the `n` and without `_`, keeping any
    /// `0x`/`0o`/`0b` prefix in lower case.
    BigInt(Atom),
    Regex {
        pattern: Atom,
        flags: Atom,
    },
    /// Alternating [`Node::TemplateStr`] and expressions; starts and ends
    /// with a `TemplateStr`.
    Template(List),
    TaggedTemplate {
        tag: NodeId,
        parts: List,
    },
    /// `cooked` is [`Atom::NONE`] when a tagged template holds an invalid escape.
    TemplateStr {
        cooked: Atom,
        raw: Atom,
    },
    /// Elements are expressions, [`Node::Hole`] or [`Node::Spread`].
    Array(List),
    /// Elements are [`Node::Prop`] or [`Node::Spread`].
    Object(List),
    /// `key` is `Str`, `Num` or `Computed`. A numeric key is already turned
    /// into its string form (`Str`) when it is in a class or an object.
    Prop {
        kind: PropKind,
        key: NodeId,
        value: NodeId,
    },
    Computed(NodeId),
    Hole,
    Spread(NodeId),
    /// A function, arrow or method body used as a value.
    Function(FuncId),
    Class(ClassId),
    Unary {
        op: UnaryOp,
        expr: NodeId,
    },
    /// `++x`, `x++`, `--x`, `x--`.
    Update {
        inc: bool,
        prefix: bool,
        expr: NodeId,
    },
    Binary {
        op: BinOp,
        l: NodeId,
        r: NodeId,
    },
    Logical {
        op: LogicalOp,
        l: NodeId,
        r: NodeId,
    },
    /// The target is `Ident`, `Member`, `Index`, `PrivateMember`,
    /// `SuperMember`, `SuperIndex`, `Paren` around one of those, or (with
    /// [`AssignOp::Set`] only) `ArrayPattern` or `ObjectPattern`.
    /// Sloppy `f() = 1` (Annex B) leaves a `Call` here: a ReferenceError
    /// when it runs.
    Assign {
        op: AssignOp,
        target: NodeId,
        value: NodeId,
    },
    Cond {
        test: NodeId,
        yes: NodeId,
        no: NodeId,
    },
    /// `opt` is the `?.` in front of this very link.
    Member {
        opt: bool,
        obj: NodeId,
        prop: Atom,
    },
    Index {
        opt: bool,
        obj: NodeId,
        key: NodeId,
    },
    PrivateMember {
        opt: bool,
        obj: NodeId,
        name: Atom,
    },
    /// Arguments are expressions or `Spread`. A direct `eval` call is a
    /// `Call` whose callee is `Ident(eval)` and whose `opt` is false or true.
    Call {
        opt: bool,
        callee: NodeId,
        args: List,
    },
    /// Wraps a whole chain that has at least one `opt` link inside: a missing
    /// link makes this node's value undefined.
    OptChain(NodeId),
    New {
        callee: NodeId,
        args: List,
    },
    SuperMember(Atom),
    SuperIndex(NodeId),
    SuperCall(List),
    NewTarget,
    ImportMeta,
    ImportCall {
        phase: Phase,
        spec: NodeId,
        options: NodeId,
    },
    /// `#name in obj`
    PrivateIn {
        name: Atom,
        obj: NodeId,
    },
    Seq(List),
    Yield(NodeId),
    YieldStar(NodeId),
    Await(NodeId),
    /// Parentheses, kept only around an `Ident`, `Member`-like node, or a
    /// function or class without a name, where they change meaning.
    Paren(NodeId),

    // ---- Patterns (binding and assignment) ----
    /// Elements are targets, `AssignPattern`, `Hole` or `Rest`.
    ArrayPattern(List),
    /// Elements are `PatProp` or `Rest`.
    ObjectPattern(List),
    /// `key` as in `Prop`; `value` is a target or an `AssignPattern`.
    PatProp {
        key: NodeId,
        value: NodeId,
    },
    AssignPattern {
        target: NodeId,
        default: NodeId,
    },
    Rest(NodeId),

    // ---- Statements ----
    Empty,
    Debugger,
    ExprStmt(NodeId),
    /// Elements are `Declarator`.
    VarDecl {
        kind: VarKind,
        decls: List,
    },
    Declarator {
        target: NodeId,
        init: NodeId,
    },
    /// Hoisted to the start of its block or function: see [`Scope::functions`].
    /// Where the statement stands it does nothing, except that with `annex_b`
    /// it copies the block's binding to the function-level `var`.
    FunctionDecl {
        annex_b: bool,
        func: FuncId,
    },
    ClassDecl(ClassId),
    Block {
        scope: ScopeId,
        body: List,
    },
    If {
        test: NodeId,
        yes: NodeId,
        no: NodeId,
    },
    /// Parts: init (`VarDecl`, expression or NONE), test, update, body. The
    /// scope holds what `let`/`const` in init declares.
    For {
        scope: ScopeId,
        parts: List,
    },
    /// Parts: left (`VarDecl` with one `Declarator`, or an assignment
    /// target), right, body. The scope holds the per-iteration names.
    ForIn {
        scope: ScopeId,
        parts: List,
    },
    ForOf {
        is_await: bool,
        scope: ScopeId,
        parts: List,
    },
    While {
        test: NodeId,
        body: NodeId,
    },
    DoWhile {
        body: NodeId,
        test: NodeId,
    },
    Return(NodeId),
    /// The label, or [`Atom::NONE`].
    Break(Atom),
    Continue(Atom),
    Throw(NodeId),
    /// `handler` is a `Catch`.
    Try {
        block: NodeId,
        handler: NodeId,
        finalizer: NodeId,
    },
    /// `param` is a pattern or NONE; `body` is a `Block`. The scope holds
    /// the parameter's names.
    Catch {
        scope: ScopeId,
        param: NodeId,
        body: NodeId,
    },
    /// `cases` holds `Case` nodes; the scope covers all of them.
    Switch {
        scope: ScopeId,
        disc: NodeId,
        cases: List,
    },
    /// `test` is NONE for `default`.
    Case {
        test: NodeId,
        body: List,
    },
    Labeled {
        label: Atom,
        body: NodeId,
    },
    With {
        obj: NodeId,
        body: NodeId,
    },
    /// `export default expr;` The value goes to the binding `*default*`
    /// ([`Atom::STAR_DEFAULT`]) declared in the module scope. A default-exported function
    /// or class declaration is an ordinary `FunctionDecl`/`ClassDecl`, bound
    /// to `*default*` when it has no name.
    ExportDefault(NodeId),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FuncKind {
    Normal,
    Arrow,
    Method,
    Getter,
    Setter,
    ClassConstructor,
    DerivedConstructor,
    /// The value of one class field, run as a method of the instance. The
    /// body is a single expression (`expr_body`).
    FieldInit,
    /// `static { }`
    StaticBlock,
    Script,
    Module,
    /// The top level of `eval` code.
    Eval,
}

/// What is known about a function without its tree. This is all that is kept
/// for a function that has not been called yet, and it lets a second reading
/// of an outer function step over the inner ones.
#[derive(Clone, Debug)]
pub struct FuncInfo {
    /// The function's own name, [`Atom::NONE`] when it has none. The name a
    /// function takes from `x = function () {}` is given by the compiler.
    pub name: Atom,
    pub kind: FuncKind,
    pub is_async: bool,
    pub is_generator: bool,
    pub strict: bool,
    /// True for a function expression with a name, which binds that name in
    /// a scope of its own around the function ([`Func::name_scope`]).
    pub named_expr: bool,
    /// All parameters are plain names: no defaults, patterns or rest.
    pub simple_params: bool,
    /// Contains a direct `eval` call, itself or in an arrow inside it.
    pub has_eval: bool,
    /// Contains a direct `eval` call anywhere inside, nested functions of
    /// every kind included.
    pub inner_eval: bool,
    /// Asks for its home object, itself or in an arrow inside it: it uses
    /// `super`, or an `eval` that might.
    pub asks_home: bool,
    /// Written in a module, where `<!--` is not a comment. Reading again has
    /// to know.
    pub in_module: bool,
    /// The function's `length`.
    pub length: u32,
    /// Byte range of the whole function in the source, for `toString` and
    /// for reading it again. For a method it starts at the first token of the
    /// member (`async`, `get`, `*`, the key), not at `static`.
    pub start: u32,
    pub end: u32,
    /// Where the parameter list starts: the `(`, or the name of a
    /// one-parameter arrow. Reading again starts here.
    pub params_start: u32,
    /// Names used inside (nested functions included) that it does not
    /// declare. Special names (see [`Scope`]) are among them, and so are
    /// private names, spelled with their `#`.
    pub free: Box<[Atom]>,
    /// How many of `free`, counted from its start, are assigned to in here.
    /// The rest are only read.
    pub free_assigned: u32,
    /// The functions directly inside, classes' members included, in the
    /// order of `params_start`: a function in a method's computed key comes
    /// before the method.
    pub children: Vec<Rc<FuncInfo>>,
}

impl FuncInfo {
    /// Something to start from for functions the source does not spell out.
    pub fn blank() -> FuncInfo {
        FuncInfo {
            name: Atom::NONE,
            kind: FuncKind::Normal,
            is_async: false,
            is_generator: false,
            strict: false,
            named_expr: false,
            simple_params: true,
            has_eval: false,
            inner_eval: false,
            asks_home: true,
            in_module: false,
            length: 0,
            start: 0,
            end: 0,
            params_start: 0,
            free: Box::default(),
            free_assigned: 0,
            children: Vec::new(),
        }
    }
}

/// A function with its tree, or without one when it was put off.
#[derive(Clone, Debug)]
pub struct Func {
    pub info: Rc<FuncInfo>,
    /// `Some` when the tree is present.
    pub body: Option<FuncBody>,
}

#[derive(Clone, Copy, Debug)]
pub struct FuncBody {
    /// Patterns, `AssignPattern` and at the end perhaps `Rest`.
    pub params: List,
    /// Statements. With `expr_body`, a single expression whose value is returned.
    pub body: List,
    pub expr_body: bool,
    /// Holds the parameters, the special names, and, when `body_scope` is
    /// NONE, the body's `var`s, top-level functions and lexical names too.
    pub scope: ScopeId,
    /// A separate scope for the body's declarations; present only when the
    /// parameters contain expressions (defaults or computed keys), as the
    /// language requires. A `var` with a parameter's name starts with the
    /// parameter's value.
    pub body_scope: ScopeId,
    /// The scope around a named function expression, holding just its name.
    pub name_scope: ScopeId,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DeclKind {
    /// A `var`, or a function hoisted to function level.
    Var,
    Param,
    Let,
    Const,
    /// A class name: `let` as a declaration, constant inside the class.
    Class,
    /// A function declared in a block or at the top level of a function.
    Function,
    /// The simple parameter of a `catch`, which a `var` may share its name with.
    CatchParam,
    /// The name of a named function expression: assigning is ignored in
    /// sloppy code and an error in strict code.
    FuncName,
    /// A name bound by `import`.
    Import,
    /// `this`, `arguments`, `new.target` or the home object.
    Special,
    /// `#name` in a class scope.
    Private,
}

#[derive(Clone, Copy, Debug)]
pub struct Decl {
    pub name: Atom,
    pub kind: DeclKind,
    /// Used by a function nested inside the one that owns this scope, or
    /// reachable by a direct `eval`: it has to live on the heap.
    pub captured: bool,
    /// Assigned after its declaration, or declared more than once.
    pub assigned: bool,
    /// Offset in the source where the name counts as initialised (the end of
    /// its declarator or class). A use after this, in the same function and
    /// not in a `switch` scope, needs no check.
    ///
    /// `u32::MAX` on a `Var` says that only a function in a block brought it
    /// about (Annex B): at the top level of a script or an `eval`, such a name
    /// gives way to what is there already instead of being an error. `u32::MAX`
    /// on an `Import` says that every use needs the check.
    pub ready: u32,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ScopeKind {
    /// Parameters, and the body unless that has its own scope. A function
    /// that is not an arrow (and a script, module, eval body, field
    /// initialiser and static block) has the special names
    /// [`Atom::THIS`], [`Atom::ARGUMENTS`], [`Atom::NEW_TARGET`] and
    /// [`Atom::HOME`] in this scope, but only those that are used, by itself
    /// or by an arrow or `eval` inside. `super.x` uses HOME and THIS;
    /// `super()` uses HOME, NEW_TARGET and THIS. ARGUMENTS is not special in a
    /// script or module, where it is an ordinary free name, nor when a
    /// parameter, or a lexical name or function of the body, takes the name.
    /// Eval bodies get none of them: they resolve in the code around.
    Function,
    /// The body of a function whose parameters have expressions.
    Body,
    Block,
    /// `for` heads, with one copy of the names for each time round.
    Loop,
    Switch,
    Catch,
    /// The inner scope of a class: its own name and its private names.
    Class,
    /// The name of a named function expression.
    FuncName,
    /// The inside of `with (obj) body`. Has no names.
    With,
}

#[derive(Clone, Debug)]
pub struct Scope {
    pub kind: ScopeKind,
    pub parent: ScopeId,
    pub decls: Vec<Decl>,
    /// `FunctionDecl` functions to create on entering this scope, in order.
    /// When a name repeats, the last one wins.
    pub functions: Vec<FuncId>,
    /// A direct `eval` may look names up here (it is in this scope or in one
    /// nested inside it, in any function). All names are then `captured`.
    pub has_eval: bool,
    /// A sloppy direct `eval` whose `var`s would land in this function-level
    /// scope. Names that are looked up through it must be found by name
    /// first.
    pub eval_vars: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MemberKind {
    Method,
    Get,
    Set,
    /// `value` is a `Function` of kind `FieldInit`, or NONE.
    Field,
    /// `accessor x = value`; `value` as for a field.
    Accessor,
    /// `static { }`, whose
    /// `value` is a `Function` of kind `StaticBlock` and `key` NONE.
    StaticBlock,
}

#[derive(Clone, Copy, Debug)]
pub struct ClassMember {
    pub kind: MemberKind,
    pub is_static: bool,
    /// `Str`, `Num`, `Computed`, or `Ident` holding a private name.
    pub key: NodeId,
    pub is_private: bool,
    pub value: NodeId,
    /// Expressions that give functions, in the order they are written.
    pub decorators: List,
}

#[derive(Clone, Debug)]
pub struct Class {
    /// [`Atom::NONE`] without a name.
    pub name: Atom,
    pub heritage: NodeId,
    /// They stand outside the class and its scope.
    pub decorators: List,
    /// The function given as `constructor`, if there is one. It is not among
    /// `members`.
    pub constructor: Option<FuncId>,
    pub members: Vec<ClassMember>,
    /// The scope with the inner name and private names. `heritage` and
    /// computed keys are inside it.
    pub scope: ScopeId,
    pub start: u32,
    pub end: u32,
}

/// `import { name as local } from "request"`
#[derive(Clone, Copy, Debug)]
pub struct ImportEntry {
    pub request: u32,
    /// The imported name; [`Atom::NONE`] for `* as local`.
    pub name: Atom,
    pub local: Atom,
}

#[derive(Clone, Copy, Debug)]
pub enum ExportEntry {
    /// `export { local as name }`, and exported declarations.
    Local { name: Atom, local: Atom },
    /// `export { from as name } from "request"`; `from` is NONE for
    /// `export * as name from`.
    Indirect {
        name: Atom,
        request: u32,
        from: Atom,
    },
    /// `export * from "request"`
    Star { request: u32 },
}

/// How much of a module an import asks for.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Phase {
    /// All of it, run and ready.
    #[default]
    Whole,
    /// `import defer`: it runs when somebody first looks into it.
    Defer,
    /// `import source`: only the thing it is made from.
    Source,
    /// `export defer`: not even found before one of the names is imported.
    WhenNamed,
}

#[derive(Clone, Debug)]
pub struct ModuleRequest {
    pub phase: Phase,
    pub specifier: Atom,
    /// Import attributes in order: `with { type: "json" }`.
    pub attributes: Vec<(Atom, Atom)>,
}

#[derive(Clone, Debug, Default)]
pub struct ModuleInfo {
    /// Each different request once, in source order.
    pub requests: Vec<ModuleRequest>,
    pub imports: Vec<ImportEntry>,
    pub exports: Vec<ExportEntry>,
    pub has_top_level_await: bool,
}

#[derive(Default)]
pub struct Ast {
    pub nodes: Vec<Node>,
    /// Where each node starts in the source; as long as `nodes`. For a
    /// `Call`, `Member` or `Index` it is the place an error should point at.
    pub pos: Vec<u32>,
    pub extra: Vec<u32>,
    pub funcs: Vec<Func>,
    pub classes: Vec<Class>,
    pub scopes: Vec<Scope>,
    pub module: ModuleInfo,
    /// The function the source as a whole stands for, or the one that was
    /// read again.
    pub root: u32,
}

impl Ast {
    pub fn node(&self, id: NodeId) -> Node {
        self.nodes[id.0 as usize]
    }
    pub fn position(&self, id: NodeId) -> u32 {
        self.pos[id.0 as usize]
    }
    pub fn len(&self, list: List) -> usize {
        if list == List::EMPTY {
            0
        } else {
            self.extra[list.0 as usize] as usize
        }
    }
    pub fn item(&self, list: List, at: usize) -> NodeId {
        NodeId(self.extra[list.0 as usize + 1 + at])
    }
    pub fn items(
        &self,
        list: List,
    ) -> impl DoubleEndedIterator<Item = NodeId> + ExactSizeIterator + '_ {
        let slice = if list == List::EMPTY {
            &[][..]
        } else {
            let at = list.0 as usize;
            &self.extra[at + 1..at + 1 + self.extra[at] as usize]
        };
        slice.iter().map(|&n| NodeId(n))
    }
    pub fn func(&self, id: FuncId) -> &Func {
        &self.funcs[id.0 as usize]
    }
    pub fn class(&self, id: ClassId) -> &Class {
        &self.classes[id.0 as usize]
    }
    pub fn scope(&self, id: ScopeId) -> &Scope {
        &self.scopes[id.0 as usize]
    }
}
