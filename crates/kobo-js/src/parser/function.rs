//! Functions: parameters, bodies, arrow functions, putting off and reading
//! again.

use super::scope::{Name, ASSIGNED, CAPTURED};
use super::{eval_or_arguments, strict_word, Ctx, Parser, NO};
use crate::ast::{
    DeclKind, Func, FuncBody, FuncId, FuncInfo, FuncKind, List, Node, NodeId, ScopeId, ScopeKind,
};
use crate::atom::Atom;
use crate::lexer::{R, T};
use std::rc::Rc;

/// The record of a function that is being read again, and which of the
/// functions inside it comes next.
pub(super) struct Again {
    info: Rc<FuncInfo>,
    next: usize,
}

/// Lengths of the tree's arrays, to cut them back to.
#[derive(Clone, Copy)]
pub(super) struct Cut {
    nodes: usize,
    extra: usize,
    funcs: usize,
    classes: usize,
    scopes: usize,
}

/// What came before the `=>` of an arrow function, or may still turn out to.
pub(super) struct Head {
    pub start: u32,
    pub params_start: u32,
    pub is_async: bool,
    pub list: List,
    /// Right after a `(` or unary operator: likely to be called at once.
    eager: bool,
    uses: u32,
    kids: usize,
    writes: usize,
    cut: Cut,
    floor: u32,
    in_head: bool,
    fn_eval: bool,
    inner_eval: bool,
    pub cover_err: u32,
}

/// A function as far as it is known before its parameters.
pub(super) struct What {
    pub kind: FuncKind,
    pub is_async: bool,
    pub is_generator: bool,
    pub name: Atom,
    pub named_expr: bool,
    pub start: u32,
}

impl What {
    pub fn plain(kind: FuncKind, start: u32) -> What {
        What {
            kind,
            is_async: false,
            is_generator: false,
            name: Atom::NONE,
            named_expr: false,
            start,
        }
    }
}

/// The state of the enclosing function while one inside it is read.
struct Outer {
    ctx: Ctx,
    strict: bool,
    in_head: bool,
    fn_eval: bool,
    inner_eval: bool,
    param_exprs: bool,
    last_await: u32,
    last_yield: u32,
    await_name: u32,
    cover_err: u32,
    dup_param: u32,
    uses: u32,
    kids: usize,
    again: Option<Again>,
    next_arrow: u32,
    /// Set when the function is put off.
    cut: Option<Cut>,
}

/// What reading the parameters found out.
#[derive(Clone, Copy)]
pub(super) struct Params {
    list: List,
    start: u32,
    simple: bool,
    length: u32,
}

impl Parser<'_> {
    pub(super) fn cut(&self) -> Cut {
        Cut {
            nodes: self.ast.nodes.len(),
            extra: self.ast.extra.len(),
            funcs: self.ast.funcs.len(),
            classes: self.ast.classes.len(),
            scopes: self.ast.scopes.len(),
        }
    }

    pub(super) fn cut_back(&mut self, cut: Cut) {
        self.ast.nodes.truncate(cut.nodes);
        self.ast.pos.truncate(cut.nodes);
        self.ast.extra.truncate(cut.extra);
        self.ast.funcs.truncate(cut.funcs);
        self.ast.classes.truncate(cut.classes);
        self.ast.scopes.truncate(cut.scopes);
    }

    fn set_again(&mut self, again: Option<Again>) {
        self.next_arrow = again
            .as_ref()
            .and_then(|a| a.info.children.get(a.next))
            .filter(|c| c.kind == FuncKind::Arrow)
            .map_or(NO, |c| c.start);
        self.again = again;
    }

    /// The record of the function that starts here, while reading again.
    fn take_child(&mut self) -> Rc<FuncInfo> {
        let mut again = self.again.take().expect("only while reading again");
        let child = again.info.children[again.next].clone();
        again.next += 1;
        self.set_again(Some(again));
        child
    }

    /// Leaves a function unread, now that its record says where it ends.
    #[inline(never)]
    fn step_over(&mut self, child: Rc<FuncInfo>) -> R<FuncId> {
        self.lex.pos = child.end as usize;
        self.lex.tok.end = child.end;
        self.next()?;
        if child.inner_eval {
            self.eval_inside();
            self.fn_eval |= child.has_eval && child.kind == FuncKind::Arrow;
        }
        for (i, &atom) in child.free.iter().enumerate() {
            self.use_name(atom, child.start);
            let written = if (i as u32) < child.free_assigned {
                ASSIGNED
            } else {
                0
            };
            self.flag_use(atom, CAPTURED | written);
        }
        self.ast.funcs.push(Func {
            info: child,
            body: None,
        });
        Ok(FuncId(self.ast.funcs.len() as u32 - 1))
    }

    #[inline(never)]
    fn begin(&mut self, what: &What, uses: u32, kids: usize, cut: Cut, eager: bool) -> Outer {
        let child = self.again.is_some().then(|| self.take_child());
        let put_off = !self.skip && child.is_none() && !eager;
        #[cfg(test)]
        let put_off = put_off && !super::KEEP_ALL.get();
        let next_arrow = self.next_arrow;
        let outer = Outer {
            ctx: self.ctx,
            strict: self.strict,
            in_head: self.in_head,
            fn_eval: self.fn_eval,
            inner_eval: self.inner_eval,
            param_exprs: self.param_exprs,
            last_await: self.last_await,
            last_yield: self.last_yield,
            await_name: self.await_name,
            cover_err: self.cover_err,
            dup_param: self.dup_param,
            uses,
            kids,
            again: self.again.take(),
            next_arrow,
            cut: put_off.then_some(cut),
        };
        self.set_again(child.map(|info| Again { info, next: 0 }));
        if put_off {
            self.skip = true;
            self.lex.lazy = true;
        }
        self.ctx = self.inner_ctx(what);
        self.in_head = false;
        self.fn_eval = false;
        self.inner_eval = false;
        self.param_exprs = false;
        self.last_await = NO;
        self.last_yield = NO;
        self.await_name = NO;
        self.cover_err = NO;
        self.dup_param = NO;
        outer
    }

    fn inner_ctx(&self, what: &What) -> Ctx {
        let kind = what.kind;
        let arrow = kind == FuncKind::Arrow;
        let own = |inherited: bool, value: bool| if arrow { inherited } else { value };
        let in_class = matches!(kind, FuncKind::FieldInit | FuncKind::StaticBlock);
        Ctx {
            kind,
            is_async: what.is_async,
            is_generator: what.is_generator,
            await_word: what.is_async || !self.lex.html || kind == FuncKind::StaticBlock,
            in_params: false,
            new_target: own(self.ctx.new_target, true),
            super_prop: own(self.ctx.super_prop, kind != FuncKind::Normal),
            super_call: own(self.ctx.super_call, kind == FuncKind::DerivedConstructor),
            no_arguments: own(self.ctx.no_arguments, in_class),
            can_return: !in_class,
            loops: 0,
            breakable: 0,
            labels: self.s.labels.len() as u32,
        }
    }

    /// Ends a function whose scopes are closed: writes its record, gives the
    /// enclosing function its state back, and hands it the names left over.
    #[inline(never)]
    fn finish(
        &mut self,
        outer: Outer,
        what: &What,
        params: Params,
        end: u32,
        body: FuncBody,
    ) -> R<FuncId> {
        let mark = outer.uses as usize;
        let mut free = Vec::with_capacity(self.s.uses.len() - mark);
        free.extend(
            self.s.uses[mark..]
                .iter()
                .filter(|u| u.flags & ASSIGNED != 0)
                .map(|u| u.atom),
        );
        let free_assigned = free.len() as u32;
        free.extend(
            self.s.uses[mark..]
                .iter()
                .filter(|u| u.flags & ASSIGNED == 0)
                .map(|u| u.atom),
        );
        let info = if let Some(again) = self.again.take() {
            #[cfg(debug_assertions)]
            {
                debug_assert_eq!(
                    again.next,
                    again.info.children.len(),
                    "every inner function was met again"
                );
                let (mut a, mut b) = (free.clone(), again.info.free.to_vec());
                a[..free_assigned as usize].sort_unstable();
                a[free_assigned as usize..].sort_unstable();
                b[..again.info.free_assigned as usize].sort_unstable();
                b[again.info.free_assigned as usize..].sort_unstable();
                debug_assert_eq!(a, b, "the same names are free");
                debug_assert_eq!(
                    (
                        free_assigned,
                        end,
                        params.start,
                        params.length,
                        params.simple,
                        self.strict,
                        self.fn_eval
                    ),
                    (
                        again.info.free_assigned,
                        again.info.end,
                        again.info.params_start,
                        again.info.length,
                        again.info.simple_params,
                        again.info.strict,
                        again.info.has_eval
                    )
                );
            }
            again.info
        } else {
            Rc::new(FuncInfo {
                name: what.name,
                kind: what.kind,
                is_async: what.is_async,
                is_generator: what.is_generator,
                strict: self.strict,
                named_expr: what.named_expr,
                simple_params: params.simple,
                has_eval: self.fn_eval,
                inner_eval: self.inner_eval,
                asks_home: std::mem::take(&mut self.asks_home),
                in_module: !self.lex.html,
                length: params.length,
                start: what.start,
                end,
                params_start: params.start,
                free: free.into_boxed_slice(),
                free_assigned,
                children: self.s.kids.drain(outer.kids..).collect(),
            })
        };
        let (fn_eval, inner_eval) = (self.fn_eval, self.inner_eval);
        self.ctx = outer.ctx;
        self.strict = outer.strict;
        self.in_head = outer.in_head;
        self.fn_eval = outer.fn_eval | (fn_eval && what.kind == FuncKind::Arrow);
        self.inner_eval = outer.inner_eval | inner_eval;
        self.param_exprs = outer.param_exprs;
        self.last_await = outer.last_await;
        self.last_yield = outer.last_yield;
        self.await_name = outer.await_name;
        self.cover_err = outer.cover_err;
        self.dup_param = outer.dup_param;
        self.again = outer.again;
        self.next_arrow = outer.next_arrow;
        self.hand_over_uses(mark);
        if self.again.is_none() {
            self.s.kids.push(info.clone());
        }
        let mut body = Some(body);
        if let Some(cut) = outer.cut {
            self.cut_back(cut);
            self.skip = false;
            self.lex.lazy = false;
            // The token after the function was read under the old rule.
            self.lex.evaluate()?;
            body = None;
        }
        if self.skip {
            return Ok(FuncId(0));
        }
        self.ast.funcs.push(Func { info, body });
        Ok(FuncId(self.ast.funcs.len() as u32 - 1))
    }

    /// Gives the uses from `mark` on to the enclosing function's scope.
    fn hand_over_uses(&mut self, mark: usize) {
        let mut kept = mark;
        for i in mark..self.s.uses.len() {
            let mut entry = self.s.uses[i];
            entry.flags |= CAPTURED;
            let used = if entry.prev != NO && entry.prev >= self.floor {
                self.s.uses[entry.prev as usize].flags |= entry.flags;
                entry.prev
            } else {
                self.s.uses[kept] = entry;
                kept += 1;
                kept as u32 - 1
            };
            self.s.names[entry.atom.0 as usize].used = used;
        }
        self.s.uses.truncate(kept);
    }

    /// Empties the stack of uses at the end of a parse.
    fn forget_uses(&mut self) {
        while let Some(entry) = self.s.uses.pop() {
            self.s.names[entry.atom.0 as usize] = Name::UNKNOWN;
        }
    }

    /// Reads a function from its parameters on (from its body on, for a field
    /// initialiser or static block). `eager` functions keep their tree.
    #[inline(never)]
    pub(super) fn function(&mut self, what: &What, eager: bool) -> R<FuncId> {
        let in_class = matches!(what.kind, FuncKind::FieldInit | FuncKind::StaticBlock);
        let eager = eager || in_class;
        if self.again.is_some() && !eager {
            let child = self.take_child();
            debug_assert_eq!(child.params_start, self.start());
            return self.step_over(child);
        }
        self.enter()?;
        let cut = self.cut();
        let outer = self.begin(
            what,
            self.s.uses.len() as u32,
            self.s.kids.len(),
            cut,
            eager,
        );
        let mut name_scope = ScopeId::NONE;
        if what.named_expr {
            name_scope = self.open_scope(ScopeKind::FuncName);
            self.declare(what.name, DeclKind::FuncName, 0, what.start)?;
        }
        let scope = self.open_scope(ScopeKind::Function);
        let mut params = Params {
            list: List::EMPTY,
            start: self.start(),
            simple: true,
            length: 0,
        };
        if !in_class {
            params = self.params(T::RParen)?;
            let bad = match what.kind {
                FuncKind::Getter => self.ast.len(params.list) != 0,
                FuncKind::Setter => {
                    self.ast.len(params.list) != 1
                        || matches!(self.node(self.ast.item(params.list, 0)), Node::Rest(_))
                }
                _ => false,
            };
            if bad {
                return self.err(
                    "a getter takes no parameters and a setter exactly one",
                    params.start,
                );
            }
        }
        let (body, expr_body, body_scope, end) = if what.kind == FuncKind::FieldInit {
            let value = self.assign(true)?;
            (
                self.list_of(&[value]),
                true,
                ScopeId::NONE,
                self.lex.prev_end,
            )
        } else {
            let (body, body_scope, end) = self.body(what, params.simple)?;
            (body, false, body_scope, end)
        };
        if self.dup_param != NO && (self.strict || !params.simple || what.kind != FuncKind::Normal)
        {
            return self.err("two parameters have the same name", self.dup_param);
        }
        self.close_scope(!what.named_expr)?;
        if what.named_expr {
            self.close_scope(true)?;
        }
        let body = FuncBody {
            params: params.list,
            body,
            expr_body,
            scope,
            body_scope,
            name_scope,
        };
        self.leave();
        self.finish(outer, what, params, end, body)
    }

    /// Reads a parameter list. `close` is `)`, or the end of the source for
    /// the parameters given to `Function`.
    #[inline(never)]
    pub(super) fn params(&mut self, close: T) -> R<Params> {
        let start = self.start();
        if close == T::RParen {
            self.expect(T::LParen)?;
        }
        self.ctx.in_params = true;
        let mark = self.s.stack.len();
        let mut simple = true;
        let mut length = 0;
        let mut counting = true;
        while self.kind() != close {
            let first = self.s.decls.len();
            let at = self.start();
            let item = if self.eat(T::Ellipsis)? {
                let target = self.binding_target(super::stmt::Bind::Param)?;
                if self.kind() != close {
                    return self.err("a rest parameter has to be the last one", self.start());
                }
                counting = false;
                simple = false;
                self.add(Node::Rest(target), at)
            } else {
                let target = self.binding_target(super::stmt::Bind::Param)?;
                simple &= matches!(self.node(target), Node::Ident(_));
                if self.eat(T::Assign)? {
                    simple = false;
                    counting = false;
                    self.param_exprs = true;
                    let default = self.assign(true)?;
                    self.add(Node::AssignPattern { target, default }, at)
                } else {
                    target
                }
            };
            length += u32::from(counting);
            self.set_ready(first, self.lex.prev_end);
            self.s.stack.push(item.0);
            if self.kind() != close {
                self.expect(T::Comma)?;
            }
        }
        let list = self.list(mark);
        if close == T::RParen {
            self.next()?;
        }
        self.ctx.in_params = false;
        Ok(Params {
            list,
            start,
            simple,
            length,
        })
    }

    /// Reads a body in braces, and the token after it.
    #[inline(never)]
    fn body(&mut self, what: &What, simple: bool) -> R<(List, ScopeId, u32)> {
        if self.kind() != T::LBrace {
            return self.unexpected();
        }
        let own_scope = self.param_exprs;
        let scope = if own_scope {
            self.open_scope(ScopeKind::Body)
        } else {
            ScopeId::NONE
        };
        self.next()?;
        let mark = self.s.stack.len();
        if what.kind != FuncKind::StaticBlock {
            self.directives(Some((what.name, simple)))?;
        }
        let list = self.statements(T::RBrace, mark)?;
        let end = self.lex.tok.end;
        if own_scope {
            self.close_scope(false)?;
        }
        self.next()?;
        Ok((list, scope, end))
    }

    /// Reads the strings at the start of a body onto the stack of statements,
    /// and turns strict on when one of them says so. `function` holds the
    /// function's name and whether its parameters are plain names.
    pub(super) fn directives(&mut self, function: Option<(Atom, bool)>) -> R<()> {
        let mut octal = NO;
        while self.kind() == T::Str {
            let tok = self.lex.tok;
            if tok.legacy && octal == NO {
                octal = tok.start;
            }
            let says_strict = self.lex.text(tok.start + 1, tok.end - 1) == b"use strict";
            let statement = self.statement(super::stmt::Place::List)?;
            if !self.skip {
                self.s.stack.push(statement.0);
            }
            let alone = matches!(self.node(statement), Node::ExprStmt(e)
                if self.pos(e) == tok.start && matches!(self.node(e), Node::Str(_)));
            if !alone {
                break;
            }
            if !says_strict {
                continue;
            }
            self.strict = true;
            if octal != NO {
                return self.err(
                    "octal in the old style is not allowed in strict code",
                    octal,
                );
            }
            let Some((name, simple)) = function else {
                continue;
            };
            if !simple {
                return self.err(
                    "a function with defaults or patterns may not say \"use strict\"",
                    tok.start,
                );
            }
            let bad = |atom: Atom| eval_or_arguments(atom) || strict_word(atom);
            let first = self.scope().decls as usize;
            let params = self.s.decls[first..]
                .iter()
                .filter(|d| d.kind == DeclKind::Param)
                .map(|d| d.atom);
            if let Some(atom) = params.chain([name]).find(|&atom| bad(atom)) {
                let word = self.lex.atoms.text(atom);
                return self.err(
                    &format!("'{word}' may not be bound in strict code"),
                    tok.start,
                );
            }
        }
        Ok(())
    }

    // ---- Arrow functions ----

    /// Starts reading parentheses that may be the head of an arrow function.
    pub(super) fn open_head(&mut self, start: u32, is_async: bool) -> Head {
        let head = Head {
            start,
            params_start: self.start(),
            is_async,
            list: List::EMPTY,
            eager: self.eager_at == start,
            uses: self.s.uses.len() as u32,
            kids: self.s.kids.len(),
            writes: self.s.writes.len(),
            cut: self.cut(),
            floor: self.floor,
            in_head: std::mem::replace(&mut self.in_head, true),
            fn_eval: std::mem::replace(&mut self.fn_eval, false),
            inner_eval: std::mem::replace(&mut self.inner_eval, false),
            cover_err: std::mem::replace(&mut self.cover_err, NO),
        };
        // Names used in the head must be found there if it becomes a function
        // of its own, so they may not merge with earlier uses.
        self.floor = head.uses;
        head
    }

    /// Ends one that was only a pair of parentheses or a call.
    pub(super) fn close_head(&mut self, head: &Head) {
        self.floor = head.floor;
        self.in_head = head.in_head;
        self.fn_eval |= head.fn_eval;
        self.inner_eval |= head.inner_eval;
        self.cover_err = head.cover_err;
        if !self.in_head {
            while self.s.writes.len() > head.writes {
                let (_, atom) = self.s.writes.pop().expect("just counted");
                self.flag_use(atom, ASSIGNED);
            }
        }
    }

    /// `x => ...`, from `x`.
    #[inline(never)]
    pub(super) fn arrow_of_name(&mut self, start: u32, is_async: bool, in_ok: bool) -> R<NodeId> {
        let tok = self.lex.tok;
        self.check_binding(tok.atom, tok.start)?;
        let mut head = self.open_head(start, is_async);
        if is_async && tok.atom == Atom::AWAIT {
            return self.err("'await' is a reserved word here", tok.start);
        }
        let name = self.add(Node::Ident(tok.atom), tok.start);
        head.list = self.list_of(&[name]);
        self.next()?;
        self.arrow(head, in_ok)
    }

    /// Reads an arrow function from its `=>` on.
    #[inline(never)]
    pub(super) fn arrow(&mut self, head: Head, in_ok: bool) -> R<NodeId> {
        let arrow_at = self.start();
        if self.kind() != T::Arrow || self.lex.tok.nl {
            return self.unexpected();
        }
        let inside = |at: u32| at != NO && at >= head.start;
        if inside(self.last_yield)
            || inside(self.last_await)
            || (head.is_async && inside(self.await_name))
        {
            return self.err(
                "'yield' and 'await' may not stand in an arrow function's parameters",
                head.start,
            );
        }
        self.enter()?;
        let (fn_eval, inner_eval) = (self.fn_eval, self.inner_eval);
        self.floor = head.floor;
        self.in_head = head.in_head;
        self.fn_eval |= head.fn_eval;
        self.inner_eval |= head.inner_eval;
        self.cover_err = head.cover_err;

        let what = What {
            is_async: head.is_async,
            ..What::plain(FuncKind::Arrow, head.start)
        };
        let around = self.scope().id;
        let outer = self.begin(&what, head.uses, head.kids, head.cut, head.eager);
        let scope = self.open_scope_from(head.uses);
        self.fn_eval = fn_eval;
        self.inner_eval = inner_eval;
        let strict = self.strict;
        self.s
            .scopes
            .last_mut()
            .expect("just opened")
            .inherit_eval(inner_eval, fn_eval && !strict);
        if scope != ScopeId::NONE {
            // Scopes of functions and classes found in the head.
            for inner in &mut self.ast.scopes[head.cut.scopes..scope.0 as usize] {
                if inner.parent == around {
                    inner.parent = scope;
                }
            }
        }

        let count = self.ast.len(head.list);
        let mut params = Params {
            list: head.list,
            start: head.params_start,
            simple: true,
            length: 0,
        };
        let mut counting = true;
        self.s.bound.clear();
        for i in 0..count {
            let item = self.ast.item(head.list, i);
            let first = self.s.decls.len();
            self.convert_element(item, true)?;
            params.simple &= matches!(self.node(item), Node::Ident(_));
            counting &= !matches!(self.node(item), Node::AssignPattern { .. } | Node::Rest(_));
            params.length += u32::from(counting);
            let ready = if i + 1 < count {
                self.pos(self.ast.item(head.list, i + 1))
            } else {
                arrow_at
            };
            self.set_ready(first, ready);
        }
        if self.dup_param != NO {
            return self.err("two parameters have the same name", self.dup_param);
        }
        // Of the assignments written down, those that only gave a default are
        // none; the others are real.
        self.s.bound.sort_unstable();
        while self.s.writes.len() > head.writes {
            let (node, atom) = self.s.writes.pop().expect("just counted");
            if self.s.bound.binary_search(&node).is_err() {
                self.flag_use(atom, ASSIGNED);
            }
        }
        self.arrow_body(outer, &what, params, scope, in_ok)
    }

    /// Reads from `=>` on, with the parameters' scope open.
    #[inline(never)]
    fn arrow_body(
        &mut self,
        outer: Outer,
        what: &What,
        params: Params,
        scope: ScopeId,
        in_ok: bool,
    ) -> R<NodeId> {
        self.expect(T::Arrow)?;
        let expr_body = self.kind() != T::LBrace;
        let (body, body_scope, end) = if expr_body {
            let own_scope = self.param_exprs;
            let body_scope = if own_scope {
                self.open_scope(ScopeKind::Body)
            } else {
                ScopeId::NONE
            };
            let value = self.assign(in_ok)?;
            if own_scope {
                self.close_scope(false)?;
            }
            (self.list_of(&[value]), body_scope, self.lex.prev_end)
        } else {
            self.body(what, params.simple)?
        };
        self.close_scope(true)?;
        self.leave();
        let body = FuncBody {
            params: params.list,
            body,
            expr_body,
            scope,
            body_scope,
            name_scope: ScopeId::NONE,
        };
        let func = self.finish(outer, what, params, end, body)?;
        Ok(self.add(Node::Function(func), what.start))
    }

    /// The arrow function that is known to start here from the first reading.
    #[inline(never)]
    pub(super) fn known_arrow(&mut self, in_ok: bool) -> R<NodeId> {
        let start = self.start();
        if self.eager_at != start {
            let child = self.take_child();
            let func = self.step_over(child)?;
            return Ok(self.add(Node::Function(func), start));
        }
        self.enter()?;
        let again = self.again.as_ref().expect("only while reading again");
        let is_async = again.info.children[again.next].is_async;
        let what = What {
            is_async,
            ..What::plain(FuncKind::Arrow, start)
        };
        let cut = self.cut();
        let outer = self.begin(
            &what,
            self.s.uses.len() as u32,
            self.s.kids.len(),
            cut,
            true,
        );
        if is_async {
            self.next()?;
        }
        let scope = self.open_scope(ScopeKind::Function);
        let params = if self.kind() == T::LParen {
            self.params(T::RParen)?
        } else {
            let start = self.start();
            let name = self.binding_target(super::stmt::Bind::Param)?;
            Params {
                list: self.list_of(&[name]),
                start,
                simple: true,
                length: 1,
            }
        };
        self.arrow_body(outer, &what, params, scope, in_ok)
    }

    // ---- Whole sources ----

    pub(super) fn finish_program(&mut self, scope: ScopeId, body: List) {
        let mut free: Vec<Atom> = Vec::with_capacity(self.s.uses.len());
        free.extend(
            self.s
                .uses
                .iter()
                .filter(|u| u.flags & ASSIGNED != 0)
                .map(|u| u.atom),
        );
        let free_assigned = free.len() as u32;
        free.extend(
            self.s
                .uses
                .iter()
                .filter(|u| u.flags & ASSIGNED == 0)
                .map(|u| u.atom),
        );
        self.forget_uses();
        let info = FuncInfo {
            name: Atom::NONE,
            kind: self.ctx.kind,
            is_async: self.ast.module.has_top_level_await,
            is_generator: false,
            strict: self.strict,
            named_expr: false,
            simple_params: true,
            has_eval: self.fn_eval,
            inner_eval: self.inner_eval,
            asks_home: std::mem::take(&mut self.asks_home),
            in_module: !self.lex.html,
            length: 0,
            start: 0,
            end: self.lex.src.len() as u32,
            params_start: 0,
            free: free.into_boxed_slice(),
            free_assigned,
            children: self.s.kids.drain(..).collect(),
        };
        let body = FuncBody {
            params: List::EMPTY,
            body,
            expr_body: false,
            scope,
            body_scope: ScopeId::NONE,
            name_scope: ScopeId::NONE,
        };
        self.ast.root = self.ast.funcs.len() as u32;
        self.ast.funcs.push(Func {
            info: Rc::new(info),
            body: Some(body),
        });
    }

    pub(super) fn read_again(&mut self, info: &Rc<FuncInfo>) -> R<()> {
        self.lex.html = !info.in_module;
        self.strict = info.strict;
        // An arrow function may use what the function around it has. The
        // first reading wrote down which of it that was.
        self.ctx.new_target = info.free.contains(&Atom::NEW_TARGET);
        self.ctx.super_prop = info.free.contains(&Atom::HOME);
        self.ctx.super_call = self.ctx.new_target && self.ctx.super_prop;
        // One node for every three bytes is about what dense code comes to, so
        // the arrays seldom have to move while they fill.
        let inside: u32 = info.children.iter().map(|c| c.end - c.start).sum();
        let own = (info.end - info.start).saturating_sub(inside) as usize;
        self.ast.nodes.reserve(own / 3 + 8);
        self.ast.pos.reserve(own / 3 + 8);
        self.ast.extra.reserve(own / 6 + 8);
        let around = FuncInfo {
            children: vec![info.clone()],
            ..FuncInfo::blank()
        };
        self.set_again(Some(Again {
            info: Rc::new(around),
            next: 0,
        }));
        if info.kind == FuncKind::Arrow {
            self.lex.pos = info.start as usize;
            self.next()?;
            self.eager_at = info.start;
            self.known_arrow(true)?;
        } else {
            self.lex.pos = info.params_start as usize;
            self.next()?;
            let what = What {
                kind: info.kind,
                is_async: info.is_async,
                is_generator: info.is_generator,
                name: info.name,
                named_expr: info.named_expr,
                start: info.start,
            };
            self.function(&what, true)?;
        }
        self.forget_uses();
        self.ast.root = self.ast.funcs.len() as u32 - 1;
        Ok(())
    }

    /// Checks the parameters or the body given to `Function` by itself.
    pub(super) fn dynamic_part(
        &mut self,
        params: bool,
        is_async: bool,
        is_generator: bool,
    ) -> R<()> {
        let what = What {
            is_async,
            is_generator,
            ..What::plain(FuncKind::Normal, 0)
        };
        self.ctx = self.inner_ctx(&what);
        self.next()?;
        self.open_scope(ScopeKind::Function);
        if params {
            self.params(T::Eof)?;
        } else {
            let mark = self.s.stack.len();
            self.directives(None)?;
            self.statements(T::Eof, mark)?;
        }
        self.close_scope(true)?;
        self.forget_uses();
        self.s.kids.clear();
        Ok(())
    }

    pub(super) fn dynamic_function(&mut self) -> R<()> {
        self.next()?;
        let is_async = self.eat(T::Name)?;
        self.expect(T::Function)?;
        let is_generator = self.eat(T::Star)?;
        self.expect(T::Name)?;
        let what = What {
            is_async,
            is_generator,
            name: Atom::ANONYMOUS,
            ..What::plain(FuncKind::Normal, 0)
        };
        self.function(&what, true)?;
        if self.kind() != T::Eof {
            return self.unexpected();
        }
        self.check_private(&[])?;
        self.forget_uses();
        self.s.kids.clear();
        self.ast.root = self.ast.funcs.len() as u32 - 1;
        Ok(())
    }
}
