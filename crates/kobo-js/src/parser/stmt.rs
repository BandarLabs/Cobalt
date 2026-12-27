//! Statements and declarations.

use super::function::What;
use super::scope::{ASSIGNED, PLAIN};
use super::{Parser, NO};
use crate::ast::{DeclKind, FuncKind, List, Node, NodeId, ScopeKind, VarKind};
use crate::atom::Atom;
use crate::lexer::{R, T};

/// Where a statement stands, which decides what may be declared there.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Place {
    /// Among the statements of a block, function or program.
    List,
    /// Directly in a `case`: everything but `using`.
    Case,
    /// The body of a loop or `with`: no declarations.
    Body,
    /// The body of an `if`, where sloppy code may put a function.
    IfBody,
    /// After a label that itself stands among statements.
    Label,
}

/// What a name in a pattern becomes.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Bind {
    Var,
    Let,
    Const,
    Param,
    /// The parameter of a `catch` when it is a plain name.
    Catch,
}

/// What the head of a `for` needs to know about its declaration.
struct Declared {
    node: NodeId,
    kind: VarKind,
    count: usize,
    has_init: bool,
    /// The last target is a pattern.
    pattern: bool,
    /// A `const` or pattern without a value, which only `in` and `of` excuse.
    missing: u32,
}

impl Parser<'_> {
    /// Reads statements up to `end`, which stays the current token. `mark` is
    /// where the list starts on the stack, directives included.
    pub(super) fn statements(&mut self, end: T, mark: usize) -> R<List> {
        self.statements_in(Place::List, |kind| kind == end)?;
        Ok(self.list(mark))
    }

    fn statements_in(&mut self, place: Place, ends: impl Fn(T) -> bool) -> R<()> {
        while !ends(self.kind()) {
            if self.kind() == T::Eof {
                return self.unexpected();
            }
            if self.skip {
                // Nothing refers to a finished statement when the tree is not
                // kept, and a short array stays in the cache.
                let cut = self.cut();
                self.statement(place)?;
                self.cut_back(cut);
            } else {
                let statement = self.statement(place)?;
                self.s.stack.push(statement.0);
            }
        }
        Ok(())
    }

    pub(super) fn statement(&mut self, place: Place) -> R<NodeId> {
        self.enter()?;
        let node = self.statement_inner(place)?;
        self.leave();
        Ok(node)
    }

    fn statement_inner(&mut self, place: Place) -> R<NodeId> {
        let tok = self.lex.tok;
        let start = tok.start;
        let declares = matches!(place, Place::List | Place::Case);
        match tok.kind {
            T::LBrace => self.block(),
            T::Semi => {
                self.next()?;
                Ok(self.add(Node::Empty, start))
            }
            T::Var => {
                self.next()?;
                let node = self.declaration(VarKind::Var, start)?;
                self.semicolon()?;
                Ok(node)
            }
            T::Const => {
                if !declares {
                    return self.err("a declaration is not allowed here", start);
                }
                self.next()?;
                let node = self.declaration(VarKind::Const, start)?;
                self.semicolon()?;
                Ok(node)
            }
            T::If => self.if_statement(),
            T::Return => {
                if !self.ctx.can_return {
                    return self.err("'return' is only allowed in a function", start);
                }
                self.next()?;
                let mut value = NodeId::NONE;
                if !matches!(self.kind(), T::Semi | T::RBrace | T::Eof) && !self.lex.tok.nl {
                    value = self.expression(true)?;
                }
                self.semicolon()?;
                Ok(self.add(Node::Return(value), start))
            }
            T::Function => {
                let by_annex_b = matches!(place, Place::Label | Place::IfBody) && !self.strict;
                if !declares && !by_annex_b {
                    return self.err("a function may not be declared here", start);
                }
                if place == Place::IfBody {
                    return self.function_in_block();
                }
                self.function_declaration(place == Place::Label, false)
            }
            T::Class | T::At => {
                if !declares {
                    return self.err("a class may not be declared here", start);
                }
                self.class_declaration(false)
            }
            T::For => self.for_statement(),
            T::While => {
                self.next()?;
                self.expect(T::LParen)?;
                let test = self.expression(true)?;
                self.expect(T::RParen)?;
                let body = self.loop_body()?;
                Ok(self.add(Node::While { test, body }, start))
            }
            T::Do => {
                self.next()?;
                let body = self.loop_body()?;
                self.expect(T::While)?;
                self.expect(T::LParen)?;
                let test = self.expression(true)?;
                self.expect(T::RParen)?;
                // Here a semicolon is implied even on the same line.
                self.eat(T::Semi)?;
                Ok(self.add(Node::DoWhile { body, test }, start))
            }
            T::Break | T::Continue => self.jump(),
            T::Throw => {
                self.next()?;
                if self.lex.tok.nl {
                    return self.err("a line may not end between 'throw' and its value", start);
                }
                let value = self.expression(true)?;
                self.semicolon()?;
                Ok(self.add(Node::Throw(value), start))
            }
            T::Try => self.try_statement(),
            T::Switch => self.switch_statement(),
            T::With => {
                if self.strict {
                    return self.err("'with' is not allowed in strict code", start);
                }
                self.next()?;
                self.expect(T::LParen)?;
                let obj = self.expression(true)?;
                self.expect(T::RParen)?;
                self.open_scope(ScopeKind::With);
                let body = self.statement(Place::Body)?;
                self.close_scope(false)?;
                Ok(self.add(Node::With { obj, body }, start))
            }
            T::Debugger => {
                self.next()?;
                self.semicolon()?;
                Ok(self.add(Node::Debugger, start))
            }
            T::Import => {
                let next = self.lex.peek()?.kind;
                if !matches!(next, T::LParen | T::Dot) {
                    return self.err(
                        "'import' is only allowed at the top level of a module",
                        start,
                    );
                }
                self.expression_statement()
            }
            T::Export => self.err(
                "'export' is only allowed at the top level of a module",
                start,
            ),
            T::Name => {
                if self.lex.next_is(b":", T::Colon)? {
                    return self.labeled(place);
                }
                if let Some(node) = self.contextual(place)? {
                    return Ok(node);
                }
                self.expression_statement()
            }
            _ => self.expression_statement(),
        }
    }

    fn expression_statement(&mut self) -> R<NodeId> {
        let start = self.start();
        let value = self.expression(true)?;
        self.semicolon()?;
        Ok(self.add(Node::ExprStmt(value), start))
    }

    /// Declarations that begin with a word which is a name elsewhere.
    #[inline(never)]
    fn contextual(&mut self, place: Place) -> R<Option<NodeId>> {
        let tok = self.lex.tok;
        if tok.escaped
            || !matches!(
                tok.atom,
                Atom::LET | Atom::ASYNC | Atom::USING | Atom::AWAIT
            )
        {
            return Ok(None);
        }
        let declares = matches!(place, Place::List | Place::Case);
        let next = self.lex.peek()?;
        match tok.atom {
            Atom::LET => {
                if !matches!(next.kind, T::Name | T::LBrack | T::LBrace | T::EscapedWord) {
                    return Ok(None);
                }
                if !declares {
                    // `if (a) let \n b` is two statements in sloppy code.
                    if next.nl && next.kind != T::LBrack && !self.strict {
                        return Ok(None);
                    }
                    return self.err("a declaration is not allowed here", tok.start);
                }
                self.next()?;
                let node = self.declaration(VarKind::Let, tok.start)?;
                self.semicolon()?;
                Ok(Some(node))
            }
            Atom::ASYNC => {
                if next.kind != T::Function || next.nl {
                    return Ok(None);
                }
                if !declares {
                    return self.err("an async function may not be declared here", tok.start);
                }
                self.function_declaration(false, false).map(Some)
            }
            _ => {
                let Some(kind) = self.using_ahead(false)? else {
                    return Ok(None);
                };
                if !declares {
                    return self.err("a declaration is not allowed here", tok.start);
                }
                self.check_using_place(place, tok.start)?;
                self.next()?;
                if kind == VarKind::AwaitUsing {
                    self.next()?;
                }
                let node = self.declaration(kind, tok.start)?;
                self.semicolon()?;
                Ok(Some(node))
            }
        }
    }

    /// Whether `using x` or `await using x` starts here. In the head of a
    /// `for`, `using of` is a name and the keyword `of`, unless `=` follows.
    fn using_ahead(&mut self, in_for: bool) -> R<Option<VarKind>> {
        let saved = (self.lex.tok, self.lex.pos, self.lex.prev_end);
        let awaits = self.is_word(Atom::AWAIT) && self.ctx.is_async;
        if awaits {
            self.next()?;
        }
        let mut found = None;
        if self.is_word(Atom::USING) && !(awaits && self.lex.tok.nl) {
            self.next()?;
            if self.kind() == T::Name && !self.lex.tok.nl {
                found = Some(if awaits {
                    VarKind::AwaitUsing
                } else {
                    VarKind::Using
                });
                if in_for && !awaits && self.is_word(Atom::OF) && self.lex.peek()?.kind != T::Assign
                {
                    found = None;
                }
            }
        }
        (self.lex.tok, self.lex.pos, self.lex.prev_end) = saved;
        Ok(found)
    }

    fn check_using_place(&mut self, place: Place, at: u32) -> R<()> {
        let top =
            self.s.scopes.len() == 1 && matches!(self.ctx.kind, FuncKind::Script | FuncKind::Eval);
        if top || place == Place::Case {
            return self.err(
                "'using' is not allowed here: it needs a block, a function or a module",
                at,
            );
        }
        Ok(())
    }

    #[inline(never)]
    pub(super) fn block(&mut self) -> R<NodeId> {
        let start = self.start();
        self.expect(T::LBrace)?;
        let scope = self.open_scope(ScopeKind::Block);
        let mark = self.s.stack.len();
        let body = self.statements(T::RBrace, mark)?;
        self.close_scope(false)?;
        self.next()?;
        Ok(self.add(Node::Block { scope, body }, start))
    }

    /// `if (a) function f() {}`, which means `if (a) { function f() {} }`.
    fn function_in_block(&mut self) -> R<NodeId> {
        let start = self.start();
        let scope = self.open_scope(ScopeKind::Block);
        let func = self.function_declaration(true, false)?;
        self.close_scope(false)?;
        let body = self.list_of(&[func]);
        Ok(self.add(Node::Block { scope, body }, start))
    }

    /// `only_plain` refuses generators. `default` is for `export default`,
    /// where the name may be missing.
    #[inline(never)]
    pub(super) fn function_declaration(&mut self, only_plain: bool, default: bool) -> R<NodeId> {
        let start = self.start();
        let mut what = What::plain(FuncKind::Normal, start);
        if self.kind() == T::Name {
            what.is_async = true;
            self.next()?;
        }
        self.next()?;
        what.is_generator = self.eat(T::Star)?;
        if only_plain && what.is_generator {
            return self.err("a generator may not be declared here", start);
        }
        let mut pos = start;
        if !(default && self.kind() == T::LParen) {
            (what.name, pos) = self.binding_name()?;
        }
        let plain = !what.is_async && !what.is_generator;
        let bound = if what.name.is_none() {
            Atom::STAR_DEFAULT
        } else {
            what.name
        };
        self.declare(
            bound,
            DeclKind::Function,
            if plain { PLAIN } else { 0 },
            pos,
        )?;
        if self.kind() != T::LParen {
            return self.unexpected();
        }
        let func = self.function(&what, false)?;
        self.scope_function(func);
        let node = self.add(
            Node::FunctionDecl {
                annex_b: false,
                func,
            },
            start,
        );
        let level = matches!(self.scope().kind, ScopeKind::Function | ScopeKind::Body);
        if plain && !level && !self.strict {
            self.may_hoist(bound, node, pos);
        }
        Ok(node)
    }

    /// An `if` with all its `else if`s, in a loop: there may be thousands.
    #[inline(never)]
    fn if_statement(&mut self) -> R<NodeId> {
        let mark = self.s.stack.len();
        let mut last = NodeId::NONE;
        loop {
            let start = self.start();
            self.next()?;
            self.expect(T::LParen)?;
            let test = self.expression(true)?;
            self.expect(T::RParen)?;
            let yes = self.statement(Place::IfBody)?;
            self.s.stack.extend([test.0, yes.0, start]);
            if !self.eat(T::Else)? {
                break;
            }
            if self.kind() != T::If {
                last = self.statement(Place::IfBody)?;
                break;
            }
        }
        while self.s.stack.len() > mark {
            let at = self.s.stack.len() - 3;
            let (test, yes, pos) = (
                NodeId(self.s.stack[at]),
                NodeId(self.s.stack[at + 1]),
                self.s.stack[at + 2],
            );
            self.s.stack.truncate(at);
            last = self.add(
                Node::If {
                    test,
                    yes,
                    no: last,
                },
                pos,
            );
        }
        Ok(last)
    }

    fn loop_body(&mut self) -> R<NodeId> {
        self.ctx.loops += 1;
        self.ctx.breakable += 1;
        let body = self.statement(Place::Body)?;
        self.ctx.loops -= 1;
        self.ctx.breakable -= 1;
        Ok(body)
    }

    #[inline(never)]
    fn jump(&mut self) -> R<NodeId> {
        let start = self.start();
        let is_break = self.kind() == T::Break;
        self.next()?;
        let mut label = Atom::NONE;
        if self.kind() == T::Name && !self.lex.tok.nl {
            label = self.lex.tok.atom;
            let known = self.s.labels[self.ctx.labels as usize..]
                .iter()
                .rev()
                .find(|l| l.0 == label);
            match known {
                Some((_, is_loop)) if is_break || *is_loop => {}
                Some(_) => return self.err("'continue' needs the label of a loop", self.start()),
                None => return self.err("there is no such label around this", self.start()),
            }
            self.next()?;
        } else if is_break && self.ctx.breakable == 0 {
            return self.err("'break' is only allowed in a loop or 'switch'", start);
        } else if !is_break && self.ctx.loops == 0 {
            return self.err("'continue' is only allowed in a loop", start);
        }
        self.semicolon()?;
        Ok(self.add(
            if is_break {
                Node::Break(label)
            } else {
                Node::Continue(label)
            },
            start,
        ))
    }

    /// One label or several in a row, and what they stand before.
    #[inline(never)]
    fn labeled(&mut self, place: Place) -> R<NodeId> {
        let first = self.s.labels.len();
        let mark = self.s.stack.len();
        loop {
            let tok = self.lex.tok;
            if tok.atom != Atom::ARGUMENTS {
                self.check_name(tok.atom, tok.start)?;
            }
            if self.s.labels[self.ctx.labels as usize..]
                .iter()
                .any(|l| l.0 == tok.atom)
            {
                return self.err("this label is already used around here", tok.start);
            }
            if self.s.labels.len() >= super::MAX_DEPTH as usize {
                return self.err("too much nesting", tok.start);
            }
            self.s.labels.push((tok.atom, false));
            self.s.stack.push(tok.start);
            self.next()?;
            self.next()?;
            if self.kind() != T::Name || !self.lex.next_is(b":", T::Colon)? {
                break;
            }
        }
        let is_loop = matches!(self.kind(), T::For | T::While | T::Do);
        for label in &mut self.s.labels[first..] {
            label.1 = is_loop;
        }
        // A function may stand behind a label only where it might have stood
        // without one.
        let place = if matches!(place, Place::Body | Place::IfBody) {
            Place::Body
        } else {
            Place::Label
        };
        let mut body = self.statement(place)?;
        while self.s.stack.len() > mark {
            let pos = self.s.stack.pop().expect("one for each label");
            let (label, _) = self.s.labels.pop().expect("one for each label");
            body = self.add(Node::Labeled { label, body }, pos);
        }
        Ok(body)
    }

    #[inline(never)]
    fn try_statement(&mut self) -> R<NodeId> {
        let start = self.start();
        self.next()?;
        let block = self.block()?;
        let mut handler = NodeId::NONE;
        let mut finalizer = NodeId::NONE;
        if self.kind() == T::Catch {
            let at = self.start();
            self.next()?;
            let scope = self.open_scope(ScopeKind::Catch);
            let mut param = NodeId::NONE;
            if self.eat(T::LParen)? {
                let bind = if self.kind() == T::Name {
                    Bind::Catch
                } else {
                    Bind::Let
                };
                let first = self.s.decls.len();
                param = self.binding_target(bind)?;
                self.set_ready(first, self.lex.prev_end);
                self.expect(T::RParen)?;
            }
            let body = self.block()?;
            self.close_scope(false)?;
            handler = self.add(Node::Catch { scope, param, body }, at);
        }
        if self.eat(T::Finally)? {
            finalizer = self.block()?;
        } else if handler.is_none() {
            return self.unexpected();
        }
        Ok(self.add(
            Node::Try {
                block,
                handler,
                finalizer,
            },
            start,
        ))
    }

    #[inline(never)]
    fn switch_statement(&mut self) -> R<NodeId> {
        let start = self.start();
        self.next()?;
        self.expect(T::LParen)?;
        let disc = self.expression(true)?;
        self.expect(T::RParen)?;
        self.expect(T::LBrace)?;
        let scope = self.open_scope(ScopeKind::Switch);
        self.ctx.breakable += 1;
        let mark = self.s.stack.len();
        let mut has_default = false;
        while self.kind() != T::RBrace {
            let at = self.start();
            let mut test = NodeId::NONE;
            if self.eat(T::Case)? {
                test = self.expression(true)?;
            } else if self.kind() == T::Default && !has_default {
                has_default = true;
                self.next()?;
            } else {
                return self.unexpected();
            }
            self.expect(T::Colon)?;
            let first = self.s.stack.len();
            self.statements_in(Place::Case, |kind| {
                matches!(kind, T::Case | T::Default | T::RBrace)
            })?;
            let body = self.list(first);
            let case = self.add(Node::Case { test, body }, at);
            self.s.stack.push(case.0);
        }
        self.ctx.breakable -= 1;
        let cases = self.list(mark);
        self.close_scope(false)?;
        self.next()?;
        Ok(self.add(Node::Switch { scope, disc, cases }, start))
    }

    // ---- Declarations ----

    /// The declarators after `var`, `let` and so on.
    pub(super) fn declaration(&mut self, kind: VarKind, start: u32) -> R<NodeId> {
        let declared = self.declarators(kind, start, true)?;
        if declared.missing != NO {
            return self.err("this declaration needs a value", declared.missing);
        }
        Ok(declared.node)
    }

    #[inline(never)]
    fn declarators(&mut self, kind: VarKind, start: u32, in_ok: bool) -> R<Declared> {
        let bind = match kind {
            VarKind::Var => Bind::Var,
            VarKind::Let => Bind::Let,
            _ => Bind::Const,
        };
        if kind == VarKind::AwaitUsing {
            self.ast.module.has_top_level_await |= self.ctx.kind == FuncKind::Module;
        }
        let mark = self.s.stack.len();
        let mut out = Declared {
            node: NodeId::NONE,
            kind,
            count: 0,
            has_init: false,
            pattern: false,
            missing: NO,
        };
        loop {
            let at = self.start();
            let first = self.s.decls.len();
            if matches!(kind, VarKind::Using | VarKind::AwaitUsing) && self.kind() != T::Name {
                return self.err("'using' declares plain names only", at);
            }
            let target = self.binding_target(bind)?;
            out.pattern = !matches!(self.node(target), Node::Ident(_));
            out.count += 1;
            let mut init = NodeId::NONE;
            if self.eat(T::Assign)? {
                init = self.assign(in_ok)?;
                out.has_init = true;
            } else if out.missing == NO
                && (out.pattern || !matches!(kind, VarKind::Var | VarKind::Let))
            {
                out.missing = self.start();
            }
            self.set_ready(first, self.lex.prev_end);
            let node = self.add(Node::Declarator { target, init }, at);
            self.s.stack.push(node.0);
            if !self.eat(T::Comma)? {
                break;
            }
        }
        let decls = self.list(mark);
        out.node = self.add(Node::VarDecl { kind, decls }, start);
        Ok(out)
    }

    /// A name or pattern whose names are being declared.
    #[inline(never)]
    pub(super) fn binding_target(&mut self, bind: Bind) -> R<NodeId> {
        let start = self.start();
        match self.kind() {
            T::Name => {
                let (atom, _) = self.binding_name()?;
                self.bind(bind, atom, start)?;
                Ok(self.add(Node::Ident(atom), start))
            }
            T::LBrack => {
                self.enter()?;
                self.next()?;
                let mark = self.s.stack.len();
                while self.kind() != T::RBrack {
                    let at = self.start();
                    if self.eat(T::Ellipsis)? {
                        let target = self.binding_target(bind)?;
                        if self.kind() != T::RBrack {
                            return self.err("a rest element has to be the last one", self.start());
                        }
                        let rest = self.add(Node::Rest(target), at);
                        self.s.stack.push(rest.0);
                        break;
                    }
                    let item = if self.kind() == T::Comma {
                        self.add(Node::Hole, at)
                    } else {
                        self.binding_element(bind)?
                    };
                    self.s.stack.push(item.0);
                    if self.kind() != T::RBrack {
                        self.expect(T::Comma)?;
                    }
                }
                let list = self.list(mark);
                self.next()?;
                self.leave();
                Ok(self.add(Node::ArrayPattern(list), start))
            }
            T::LBrace => {
                self.enter()?;
                self.next()?;
                let mark = self.s.stack.len();
                while self.kind() != T::RBrace {
                    let at = self.start();
                    if self.eat(T::Ellipsis)? {
                        if self.kind() != T::Name {
                            return self.unexpected();
                        }
                        let target = self.binding_target(bind)?;
                        if self.kind() != T::RBrace {
                            return self.err("a rest element has to be the last one", self.start());
                        }
                        let rest = self.add(Node::Rest(target), at);
                        self.s.stack.push(rest.0);
                        break;
                    }
                    let item = self.binding_property(bind)?;
                    self.s.stack.push(item.0);
                    if self.kind() != T::RBrace {
                        self.expect(T::Comma)?;
                    }
                }
                let list = self.list(mark);
                self.next()?;
                self.leave();
                Ok(self.add(Node::ObjectPattern(list), start))
            }
            _ => self.unexpected(),
        }
    }

    fn binding_element(&mut self, bind: Bind) -> R<NodeId> {
        let start = self.start();
        let target = self.binding_target(bind)?;
        self.binding_default(target, bind, start)
    }

    fn binding_default(&mut self, target: NodeId, bind: Bind, start: u32) -> R<NodeId> {
        if !self.eat(T::Assign)? {
            return Ok(target);
        }
        self.param_exprs |= bind == Bind::Param;
        let default = self.assign(true)?;
        Ok(self.add(Node::AssignPattern { target, default }, start))
    }

    fn binding_property(&mut self, bind: Bind) -> R<NodeId> {
        let start = self.start();
        let key = self.property_key(false)?;
        self.param_exprs |= bind == Bind::Param && key.token.kind == T::LBrack;
        let value = if self.eat(T::Colon)? {
            self.binding_element(bind)?
        } else {
            if key.token.kind != T::Name {
                return self.unexpected();
            }
            self.check_binding(key.token.atom, start)?;
            self.bind(bind, key.token.atom, start)?;
            let target = self.add(Node::Ident(key.token.atom), start);
            self.binding_default(target, bind, start)?
        };
        Ok(self.add(
            Node::PatProp {
                key: key.node,
                value,
            },
            start,
        ))
    }

    /// Declares one name of a pattern.
    pub(super) fn bind(&mut self, bind: Bind, atom: Atom, pos: u32) -> R<()> {
        match bind {
            Bind::Var => self.declare_var(atom, pos, 0, 0),
            Bind::Let | Bind::Const => {
                if atom == Atom::LET {
                    return self.err("'let' may not be declared with 'let' or 'const'", pos);
                }
                let kind = if bind == Bind::Let {
                    DeclKind::Let
                } else {
                    DeclKind::Const
                };
                self.declare(atom, kind, 0, pos)
            }
            Bind::Catch => self.declare(atom, DeclKind::CatchParam, 0, pos),
            Bind::Param => {
                if self.strict && super::eval_or_arguments(atom) {
                    let word = self.lex.atoms.text(atom);
                    return self.err(&format!("'{word}' may not be bound in strict code"), pos);
                }
                if let Some(at) = self.declared_here(atom) {
                    // Old sloppy functions may repeat a parameter; the last
                    // one counts. Whether this is one is not known yet.
                    self.s.decls[at as usize].flags |= ASSIGNED;
                    if self.dup_param == NO {
                        self.dup_param = pos;
                    }
                    return Ok(());
                }
                self.declare(atom, DeclKind::Param, 0, pos)
            }
        }
    }

    // ---- for ----

    #[inline(never)]
    fn for_statement(&mut self) -> R<NodeId> {
        let start = self.start();
        self.next()?;
        let mut is_await = false;
        if self.is_word(Atom::AWAIT) && self.ctx.is_async {
            is_await = true;
            self.ast.module.has_top_level_await |= self.ctx.kind == FuncKind::Module;
            self.next()?;
        }
        self.expect(T::LParen)?;
        let scope = self.open_scope(ScopeKind::Loop);
        let first = self.s.decls.len();
        let head = self.lex.tok;
        let mut declared = None;
        let mut init = NodeId::NONE;
        // `for (let of ...)`, `for (let.x of ...)` and `for (async of ...)`
        // are refused because a declaration or arrow function could follow.
        let mut no_of = false;
        match self.declaration_in_for()? {
            Some(kind) => {
                self.next()?;
                if kind == VarKind::AwaitUsing {
                    self.next()?;
                }
                let d = self.declarators(kind, head.start, false)?;
                init = d.node;
                declared = Some(d);
            }
            None if self.kind() == T::Semi => {}
            None => {
                no_of = self.is_word(Atom::LET)
                    || !is_await
                        && self.is_word(Atom::ASYNC)
                        && matches!(self.lex.peek()?, t if t.kind == T::Name && t.atom == Atom::OF && !t.escaped);
                let outer = std::mem::replace(&mut self.cover_err, NO);
                init = self.assign_or_pattern(false)?;
                if self.kind() == T::In || self.is_word(Atom::OF) {
                    // A target. The object may be a pattern after all.
                    if matches!(self.node(init), Node::Array(_) | Node::Object(_)) {
                        self.convert(init, false)?;
                    } else {
                        self.simple_target(init, true)?;
                    }
                    self.cover_err = outer;
                } else {
                    self.finish_expression(&mut init, outer)?;
                }
            }
        }
        let is_of = self.is_word(Atom::OF);
        if is_of || self.kind() == T::In {
            if let Some(d) = &declared {
                self.check_for_declaration(d, is_of, head.start)?;
                for d in &mut self.s.decls[first..] {
                    if d.kind == DeclKind::Var {
                        d.flags |= ASSIGNED;
                    }
                }
            }
            if is_of && no_of {
                return self.err("this may not stand before 'of'", head.start);
            }
            if is_await && !is_of {
                return self.unexpected();
            }
            self.next()?;
            let right = if is_of {
                self.assign(true)?
            } else {
                self.expression(true)?
            };
            self.expect(T::RParen)?;
            self.set_ready(first, self.lex.prev_end);
            let body = self.loop_body()?;
            self.close_scope(false)?;
            let parts = self.list_of(&[init, right, body]);
            let node = if is_of {
                Node::ForOf {
                    is_await,
                    scope,
                    parts,
                }
            } else {
                Node::ForIn { scope, parts }
            };
            return Ok(self.add(node, start));
        }
        if is_await {
            return self.unexpected();
        }
        if let Some(d) = declared.filter(|d| d.missing != NO) {
            return self.err("this declaration needs a value", d.missing);
        }
        self.expect(T::Semi)?;
        let test = if self.kind() == T::Semi {
            NodeId::NONE
        } else {
            self.expression(true)?
        };
        self.expect(T::Semi)?;
        let update = if self.kind() == T::RParen {
            NodeId::NONE
        } else {
            self.expression(true)?
        };
        self.expect(T::RParen)?;
        let body = self.loop_body()?;
        self.close_scope(false)?;
        let parts = self.list_of(&[init, test, update, body]);
        Ok(self.add(Node::For { scope, parts }, start))
    }

    /// Goes on with an expression whose first part turned out not to be the
    /// target of a `for`-`in` or `for`-`of`.
    fn finish_expression(&mut self, first: &mut NodeId, outer: u32) -> R<()> {
        self.settle_cover_error(outer)?;
        if self.kind() != T::Comma {
            return Ok(());
        }
        let start = self.pos(*first);
        let mark = self.s.stack.len();
        self.s.stack.push(first.0);
        while self.eat(T::Comma)? {
            let item = self.assign(false)?;
            self.s.stack.push(item.0);
        }
        let list = self.list(mark);
        *first = self.add(Node::Seq(list), start);
        Ok(())
    }

    fn declaration_in_for(&mut self) -> R<Option<VarKind>> {
        Ok(match self.kind() {
            T::Var => Some(VarKind::Var),
            T::Const => Some(VarKind::Const),
            T::Name if self.is_word(Atom::LET) => {
                let next = self.lex.peek()?.kind;
                matches!(next, T::Name | T::LBrack | T::LBrace).then_some(VarKind::Let)
            }
            T::Name if self.is_word(Atom::USING) || self.is_word(Atom::AWAIT) => {
                self.using_ahead(true)?
            }
            _ => None,
        })
    }

    fn check_for_declaration(&mut self, d: &Declared, is_of: bool, at: u32) -> R<()> {
        if d.count != 1 {
            return self.err("only one name or pattern may stand before 'in' or 'of'", at);
        }
        if !is_of && matches!(d.kind, VarKind::Using | VarKind::AwaitUsing) {
            return self.err("'using' may not be used with 'in'", at);
        }
        // Annex B.3.5: `for (var a = 1 in b)`.
        let old = !is_of && !self.strict && d.kind == VarKind::Var && !d.pattern;
        if d.has_init && !old {
            return self.err("a loop with 'in' or 'of' sets the variable itself", at);
        }
        Ok(())
    }
}
