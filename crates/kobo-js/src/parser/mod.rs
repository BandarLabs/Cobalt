//! Tokens into the tree of [`crate::ast`].
//!
//! The whole source is read once and every early error is found then, but a
//! page's bundle is mostly functions that never run, so a tree is kept only
//! for code that is about to. A function that is put off leaves behind a
//! [`FuncInfo`]: where it is, what it is, and which outer names it uses. That
//! is enough to compile the code around it, and to read it again on its own
//! when it is called ([`parse_function`]), stepping over the functions inside
//! it in the same way.
//!
//! Arrow functions and destructuring assignments look like ordinary
//! expressions until their `=>` or `=` turns up. They are parsed as
//! expressions and rewritten in place, so no text is read ahead.

mod class;
mod expr;
mod function;
mod module;
mod scope;
mod stmt;
#[cfg(test)]
mod tests;

use crate::ast::{Ast, FuncInfo, FuncKind, List, Node, NodeId, ScopeKind};
use crate::atom::{Atom, Atoms};
pub use crate::lexer::SyntaxError;
use crate::lexer::{failure, Lexer, LexerParts, R, T};
use function::Again;
use scope::{Hoist, Name, PDecl, PScope, Use};
use std::cell::RefCell;
use std::rc::Rc;

const NO: u32 = u32::MAX;

/// How deep expressions, statements and functions may nest. Each level costs
/// stack here and again in whatever walks the tree: up to a kilobyte in a
/// release build, so half a megabyte in all. Real code stays far below; long
/// chains of operators, `else if` and the like do not nest at all.
const MAX_DEPTH: u32 = 500;

const _: () = assert!(std::mem::size_of::<Node>() == 16);

/// What a text is to be read as.
#[derive(Clone, PartialEq, Debug)]
pub enum Goal {
    Script,
    Module,
    /// Direct or indirect `eval`. What the text may refer to depends on where
    /// the call stands.
    Eval {
        strict: bool,
        /// `new.target` has a meaning.
        in_function: bool,
        /// `super.x` has a meaning.
        in_method: bool,
        /// `super()` is allowed.
        in_derived_constructor: bool,
        /// `arguments` is an error.
        in_class_field: bool,
        /// The private names of the classes around it, with their `#`.
        private_names: Vec<Atom>,
    },
}

/// What the grammar allows at this point of the current function.
#[derive(Clone, Copy)]
struct Ctx {
    kind: FuncKind,
    /// `await` is an operator.
    is_async: bool,
    /// `yield` is an operator.
    is_generator: bool,
    /// `await` may not be a name.
    await_word: bool,
    in_params: bool,
    new_target: bool,
    super_prop: bool,
    super_call: bool,
    /// `arguments` may not be used: in field initialisers and static blocks.
    no_arguments: bool,
    can_return: bool,
    /// Loops around this point.
    loops: u32,
    /// Loops and `switch`es around this point.
    breakable: u32,
    /// Where this function's labels start.
    labels: u32,
}

impl Ctx {
    const TOP: Ctx = Ctx {
        kind: FuncKind::Script,
        is_async: false,
        is_generator: false,
        await_word: false,
        in_params: false,
        new_target: false,
        super_prop: false,
        super_call: false,
        no_arguments: false,
        can_return: false,
        loops: 0,
        breakable: 0,
        labels: 0,
    };
}

/// The working stacks. They are kept between parses: reading a small function
/// again must not start with allocating a table for every name of the page.
#[derive(Default)]
struct Scratch {
    names: Vec<Name>,
    uses: Vec<Use>,
    decls: Vec<PDecl>,
    hoists: Vec<Hoist>,
    scopes: Vec<PScope>,
    functions: Vec<crate::ast::FuncId>,
    /// Assignments in what may be an arrow function's head: node and name.
    writes: Vec<(u32, Atom)>,
    /// The names bound by the head that is being converted, as nodes.
    bound: Vec<u32>,
    /// Node numbers of lists being read.
    stack: Vec<u32>,
    ops: Vec<expr::Op>,
    kids: Vec<Rc<FuncInfo>>,
    labels: Vec<(Atom, bool)>,
    lexer: LexerParts,
}

thread_local! {
    static SCRATCH: RefCell<Option<Box<Scratch>>> = const { RefCell::new(None) };
}

#[cfg(test)]
thread_local! {
    /// Makes every parse keep every tree, for tests that compare the two ways
    /// of reading a function.
    static KEEP_ALL: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

struct Parser<'a> {
    lex: Lexer<'a>,
    ast: Ast,
    s: Box<Scratch>,
    passing: Vec<PDecl>,
    /// Names a module exports.
    exported: std::collections::HashSet<Atom>,
    ctx: Ctx,
    strict: bool,
    /// Inside a function that is put off: nothing built here will be kept.
    skip: bool,
    /// Uses before this entry belong to an outer scope and are not merged with.
    floor: u32,
    depth: u32,
    /// Inside the parentheses of what may be an arrow function.
    in_head: bool,
    /// Decorators in front of the `export` of a class, until the class is read.
    early_decorators: List,
    head: Option<function::Head>,
    /// The first `{a = 1}` or repeated `__proto__` that is an error unless the
    /// object around it turns out to be a pattern.
    cover_err: u32,
    /// A function that starts here is likely to be called at once.
    eager_at: u32,
    /// The latest `await` and `yield` expressions, and `await` as a name, in
    /// the current function. An arrow function may not have them in its head.
    last_await: u32,
    last_yield: u32,
    await_name: u32,
    fn_eval: bool,
    /// The function that ends next has its home object among its names.
    asks_home: bool,
    inner_eval: bool,
    /// While reading a function again: its record, and the next of the
    /// functions inside it.
    again: Option<Again>,
    /// Where the next function inside starts, if that is an arrow function.
    next_arrow: u32,
    /// The parameters of the current function hold expressions.
    param_exprs: bool,
    /// A parameter whose name another one has already.
    dup_param: u32,
}

/// Reads a whole program.
pub fn parse(source: &[u8], goal: Goal, atoms: &mut Atoms) -> Result<Ast, SyntaxError> {
    run(source, atoms, |p| p.program(goal))
}

/// Reads one put-off function again. The functions inside it come back
/// without a tree too, unless they are likely to run at once.
pub fn parse_function(
    source: &[u8],
    info: &Rc<FuncInfo>,
    atoms: &mut Atoms,
) -> Result<Ast, SyntaxError> {
    run(source, atoms, |p| p.read_again(info))
}

/// For `Function(...)` and its relatives. The parameters and the body must
/// each be valid alone, so that `*/){` cannot pass from one into the other.
/// Returns the text of the function as well, which is what `toString` gives.
pub fn parse_dynamic_function(
    params: &[u8],
    body: &[u8],
    is_async: bool,
    is_generator: bool,
    atoms: &mut Atoms,
) -> Result<(Vec<u8>, Ast), SyntaxError> {
    run(params, atoms, |p| {
        p.dynamic_part(true, is_async, is_generator)
    })?;
    run(body, atoms, |p| {
        p.dynamic_part(false, is_async, is_generator)
    })?;
    let mut source = Vec::with_capacity(params.len() + body.len() + 48);
    if is_async {
        source.extend_from_slice(b"async ");
    }
    source.extend_from_slice(b"function");
    if is_generator {
        source.push(b'*');
    }
    source.extend_from_slice(b" anonymous(");
    source.extend_from_slice(params);
    source.extend_from_slice(b"\n) {\n");
    source.extend_from_slice(body);
    source.extend_from_slice(b"\n}");
    let ast = run(&source, atoms, |p| p.dynamic_function())?;
    Ok((source, ast))
}

fn run(
    source: &[u8],
    atoms: &mut Atoms,
    read: impl FnOnce(&mut Parser<'_>) -> R<()>,
) -> Result<Ast, SyntaxError> {
    if source.len() >= NO as usize {
        return Err(*failure("the source is too long", 0));
    }
    let mut s = SCRATCH
        .with(|slot| slot.borrow_mut().take())
        .unwrap_or_default();
    let parts = std::mem::take(&mut s.lexer);
    let mut parser = Parser {
        lex: Lexer::new(source, atoms, parts),
        ast: Ast::default(),
        s,
        passing: Vec::new(),
        exported: std::collections::HashSet::new(),
        ctx: Ctx::TOP,
        strict: false,
        skip: false,
        floor: 0,
        depth: 0,
        in_head: false,
        early_decorators: List::EMPTY,
        head: None,
        cover_err: NO,
        eager_at: NO,
        last_await: NO,
        last_yield: NO,
        await_name: NO,
        fn_eval: false,
        asks_home: false,
        inner_eval: false,
        again: None,
        next_arrow: NO,
        param_exprs: false,
        dup_param: NO,
    };
    let result = read(&mut parser);
    let Parser {
        lex, ast, mut s, ..
    } = parser;
    s.lexer = lex.parts;
    if result.is_err() {
        // Left in the middle: the slots still point into the stacks.
        s.names.fill(Name::UNKNOWN);
        s.uses.clear();
        s.decls.clear();
        s.hoists.clear();
        s.scopes.clear();
        s.functions.clear();
        s.writes.clear();
        s.stack.clear();
        s.ops.clear();
        s.kids.clear();
        s.labels.clear();
    }
    SCRATCH.with(|slot| *slot.borrow_mut() = Some(s));
    result.map(|()| ast).map_err(|e| *e)
}

/// The words that may be a name in sloppy code only.
fn strict_word(atom: Atom) -> bool {
    (Atom::IMPLEMENTS.0..=Atom::YIELD.0).contains(&atom.0)
}

fn eval_or_arguments(atom: Atom) -> bool {
    atom == Atom::EVAL || atom == Atom::ARGUMENTS
}

impl Parser<'_> {
    #[cold]
    #[inline(never)]
    fn err<X>(&self, message: &str, at: u32) -> R<X> {
        Err(failure(message, at))
    }

    /// Complains about the current token.
    #[cold]
    #[inline(never)]
    fn unexpected<X>(&self) -> R<X> {
        let tok = self.lex.tok;
        let message = match tok.kind {
            T::Eof => "unexpected end of the source".to_owned(),
            T::Num | T::BigInt => "unexpected number".to_owned(),
            T::Str => "unexpected string".to_owned(),
            T::Backtick => "unexpected template".to_owned(),
            T::EscapedWord => "a reserved word may not be written with an escape".to_owned(),
            _ => {
                let text = self.lex.text(tok.start, tok.end.min(tok.start + 60));
                format!("unexpected '{}'", String::from_utf8_lossy(text))
            }
        };
        self.err(&message, tok.start)
    }

    #[inline]
    fn next(&mut self) -> R<()> {
        if self.ast.nodes.len() > self.lex.atoms.most_nodes {
            return self.err("the script is too large", self.start());
        }
        self.lex.next()
    }

    #[inline]
    fn kind(&self) -> T {
        self.lex.tok.kind
    }

    #[inline]
    fn start(&self) -> u32 {
        self.lex.tok.start
    }

    #[inline]
    fn expect(&mut self, kind: T) -> R<()> {
        if self.lex.tok.kind != kind {
            return self.unexpected();
        }
        self.next()
    }

    #[inline]
    fn eat(&mut self, kind: T) -> R<bool> {
        if self.lex.tok.kind != kind {
            return Ok(false);
        }
        self.next()?;
        Ok(true)
    }

    /// A contextual keyword: the plain word, without escapes.
    fn is_word(&self, atom: Atom) -> bool {
        let tok = &self.lex.tok;
        tok.kind == T::Name && tok.atom == atom && !tok.escaped
    }

    /// The end of a statement, written or implied.
    fn semicolon(&mut self) -> R<()> {
        match self.kind() {
            T::Semi => self.next(),
            T::RBrace | T::Eof => Ok(()),
            _ if self.lex.tok.nl => Ok(()),
            _ => self.unexpected(),
        }
    }

    #[inline]
    fn enter(&mut self) -> R<()> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return self.err("too much nesting", self.start());
        }
        Ok(())
    }

    #[inline]
    fn leave(&mut self) {
        self.depth -= 1;
    }

    #[inline]
    fn add(&mut self, node: Node, pos: u32) -> NodeId {
        let id = NodeId(self.ast.nodes.len() as u32);
        self.ast.nodes.push(node);
        self.ast.pos.push(pos);
        id
    }

    #[inline]
    fn node(&self, id: NodeId) -> Node {
        self.ast.nodes[id.0 as usize]
    }

    fn set(&mut self, id: NodeId, node: Node) {
        self.ast.nodes[id.0 as usize] = node;
    }

    #[inline]
    fn pos(&self, id: NodeId) -> u32 {
        self.ast.pos[id.0 as usize]
    }

    /// Turns what was put on the stack since `mark` into a list.
    fn list(&mut self, mark: usize) -> List {
        let len = self.s.stack.len() - mark;
        if len == 0 {
            return List::EMPTY;
        }
        let at = self.ast.extra.len() as u32;
        self.ast.extra.push(len as u32);
        self.ast.extra.extend_from_slice(&self.s.stack[mark..]);
        self.s.stack.truncate(mark);
        List(at)
    }

    fn list_of(&mut self, nodes: &[NodeId]) -> List {
        let mark = self.s.stack.len();
        self.s.stack.extend(nodes.iter().map(|n| n.0));
        self.list(mark)
    }

    /// Refuses a word that is reserved where it stands as a variable's or
    /// label's name.
    #[inline]
    fn check_name(&mut self, atom: Atom, at: u32) -> R<()> {
        if atom.0 > Atom::YIELD.0 && atom != Atom::ARGUMENTS {
            return Ok(());
        }
        self.check_word(atom, at)
    }

    #[inline(never)]
    fn check_word(&mut self, atom: Atom, at: u32) -> R<()> {
        if atom == Atom::ARGUMENTS {
            if self.ctx.no_arguments {
                return self.err(
                    "'arguments' may not be used in a class field or static block",
                    at,
                );
            }
            return Ok(());
        }
        let refused = if atom == Atom::AWAIT {
            self.await_name = at;
            self.ctx.await_word
        } else if atom == Atom::YIELD {
            self.strict || self.ctx.is_generator
        } else {
            self.strict && strict_word(atom)
        };
        if refused {
            let word = self.lex.atoms.text(atom);
            return self.err(&format!("'{word}' is a reserved word here"), at);
        }
        Ok(())
    }

    /// The same for a name that is being bound, which has two more that strict
    /// code refuses.
    fn check_binding(&mut self, atom: Atom, at: u32) -> R<()> {
        if self.strict && eval_or_arguments(atom) {
            let word = self.lex.atoms.text(atom);
            return self.err(&format!("'{word}' may not be bound in strict code"), at);
        }
        if atom == Atom::ARGUMENTS {
            return Ok(());
        }
        self.check_name(atom, at)
    }

    /// Reads a name that is being bound.
    fn binding_name(&mut self) -> R<(Atom, u32)> {
        let tok = self.lex.tok;
        if tok.kind != T::Name {
            return self.unexpected();
        }
        self.check_binding(tok.atom, tok.start)?;
        self.next()?;
        Ok((tok.atom, tok.start))
    }

    /// Legacy octal in the current token is an error in strict code.
    #[inline]
    fn check_octal(&self) -> R<()> {
        if self.lex.tok.legacy && self.strict {
            return self.err(
                "octal in the old style is not allowed in strict code",
                self.start(),
            );
        }
        Ok(())
    }

    fn program(&mut self, goal: Goal) -> R<()> {
        let mut private = Vec::new();
        self.ctx.kind = match goal {
            Goal::Script => FuncKind::Script,
            Goal::Module => {
                self.strict = true;
                self.lex.html = false;
                // An `await` at the top makes the module wait.
                self.ctx.is_async = true;
                self.ctx.await_word = true;
                FuncKind::Module
            }
            Goal::Eval {
                strict,
                in_function,
                in_method,
                in_derived_constructor,
                in_class_field,
                private_names,
            } => {
                self.strict = strict;
                self.ctx.new_target = in_function;
                self.ctx.super_prop = in_method;
                self.ctx.super_call = in_derived_constructor;
                self.ctx.no_arguments = in_class_field;
                private = private_names;
                FuncKind::Eval
            }
        };
        self.lex.hashbang();
        self.next()?;
        let scope = self.open_scope(ScopeKind::Function);
        let body = if self.ctx.kind == FuncKind::Module {
            self.module_body()?
        } else {
            let mark = self.s.stack.len();
            self.directives(None)?;
            self.statements(T::Eof, mark)?
        };
        self.close_scope(true)?;
        self.check_private(&private)?;
        self.finish_program(scope, body);
        Ok(())
    }
    /// Every private name used has to belong to a class around it.
    fn check_private(&mut self, private: &[Atom]) -> R<()> {
        if let Some(name) = self.s.uses.iter().find(|u| {
            !u.atom.is_index()
                && matches!(self.lex.atoms.string(u.atom).view(), v if !v.is_empty() && v.at(0) == u16::from(b'#'))
                && !private.contains(&u.atom)
        }) {
            let text = self.lex.atoms.text(name.atom);
            return self.err(&format!("no class around this declares '{text}'"), name.pos);
        }
        Ok(())
    }
}
