//! Expressions, and their conversion into patterns.

use super::function::What;
use super::scope::PScope;
use super::{eval_or_arguments, Parser, NO};
use crate::ast::Phase;
use crate::ast::{
    AssignOp, BinOp, FuncKind, List, LogicalOp, Node, NodeId, PropKind, ScopeKind, UnaryOp,
};
use crate::atom::{Atom, View};
use crate::lexer::{Token, R, T};

/// A binary operator that waits for its right side.
#[derive(Clone, Copy)]
pub(super) struct Op {
    left: NodeId,
    kind: T,
    prec: u8,
    /// Where the left side starts.
    start: u32,
}

/// Precedence of the binary operators from [`T::Nullish`] on. `??` counts
/// with `||`: the two may not be mixed anyway.
const PREC: [u8; 25] = [
    1, 1, 2, 3, 4, 5, // ?? || && | ^ &
    6, 6, 6, 6, // == != === !==
    RELATIONAL, RELATIONAL, RELATIONAL, RELATIONAL, RELATIONAL,
    RELATIONAL, // < <= > >= in instanceof
    8, 8, 8, // << >> >>>
    9, 9, // + -
    10, 10, 10,    // * / %
    POWER, // **
];
const RELATIONAL: u8 = 7;
const POWER: u8 = 11;

#[inline]
fn precedence(kind: T) -> u8 {
    if kind < T::Nullish || kind > T::StarStar {
        0
    } else {
        PREC[kind as usize - T::Nullish as usize]
    }
}

fn is_assignment(kind: T) -> bool {
    (T::Assign..=T::NullishAssign).contains(&kind)
}

fn binary_op(kind: T) -> BinOp {
    match kind {
        T::Or => BinOp::BitOr,
        T::Xor => BinOp::BitXor,
        T::And => BinOp::BitAnd,
        T::EqEq => BinOp::Eq,
        T::NotEq => BinOp::Ne,
        T::EqEqEq => BinOp::StrictEq,
        T::NotEqEq => BinOp::StrictNe,
        T::Lt => BinOp::Lt,
        T::LtEq => BinOp::Le,
        T::Gt => BinOp::Gt,
        T::GtEq => BinOp::Ge,
        T::In => BinOp::In,
        T::Instanceof => BinOp::Instanceof,
        T::Shl => BinOp::Shl,
        T::Shr => BinOp::Shr,
        T::UShr => BinOp::UShr,
        T::Plus => BinOp::Add,
        T::Minus => BinOp::Sub,
        T::Star => BinOp::Mul,
        T::Slash => BinOp::Div,
        T::Percent => BinOp::Mod,
        _ => BinOp::Exp,
    }
}

fn assign_op(kind: T) -> AssignOp {
    match kind {
        T::PlusAssign => AssignOp::Bin(BinOp::Add),
        T::MinusAssign => AssignOp::Bin(BinOp::Sub),
        T::StarAssign => AssignOp::Bin(BinOp::Mul),
        T::SlashAssign => AssignOp::Bin(BinOp::Div),
        T::PercentAssign => AssignOp::Bin(BinOp::Mod),
        T::StarStarAssign => AssignOp::Bin(BinOp::Exp),
        T::ShlAssign => AssignOp::Bin(BinOp::Shl),
        T::ShrAssign => AssignOp::Bin(BinOp::Shr),
        T::UShrAssign => AssignOp::Bin(BinOp::UShr),
        T::AndAssign => AssignOp::Bin(BinOp::BitAnd),
        T::OrAssign => AssignOp::Bin(BinOp::BitOr),
        T::XorAssign => AssignOp::Bin(BinOp::BitXor),
        T::AndAndAssign => AssignOp::Logical(LogicalOp::And),
        T::OrOrAssign => AssignOp::Logical(LogicalOp::Or),
        T::NullishAssign => AssignOp::Logical(LogicalOp::Nullish),
        _ => AssignOp::Set,
    }
}

/// A property's or member's key, and enough of it to spot the special ones.
pub(super) struct Key {
    pub node: NodeId,
    /// The name or string; [`Atom::NONE`] for a computed key, and a number.
    pub atom: Atom,
    pub token: Token,
}

impl Parser<'_> {
    pub(super) fn expression(&mut self, in_ok: bool) -> R<NodeId> {
        let first = self.assign(in_ok)?;
        if self.kind() != T::Comma {
            return Ok(first);
        }
        let start = self.pos(first);
        let mark = self.s.stack.len();
        self.s.stack.push(first.0);
        while self.eat(T::Comma)? {
            let item = self.assign(in_ok)?;
            self.s.stack.push(item.0);
        }
        let list = self.list(mark);
        Ok(self.add(Node::Seq(list), start))
    }

    /// An assignment expression, or anything that binds tighter.
    pub(super) fn assign(&mut self, in_ok: bool) -> R<NodeId> {
        let outer = std::mem::replace(&mut self.cover_err, NO);
        let node = self.assign_or_pattern(in_ok)?;
        self.no_cover_error()?;
        self.cover_err = outer;
        Ok(node)
    }

    fn no_cover_error(&self) -> R<()> {
        if self.cover_err != NO {
            let message = if self.lex.byte(self.cover_err as usize) == b'=' {
                "a property with a default is only allowed in a pattern"
            } else {
                "'__proto__' is given twice"
            };
            return self.err(message, self.cover_err);
        }
        Ok(())
    }

    /// Ends the wait for a pattern: an error if there was need for one.
    pub(super) fn settle_cover_error(&mut self, outer: u32) -> R<()> {
        self.no_cover_error()?;
        self.cover_err = outer;
        Ok(())
    }

    /// The same, but an object that can only be a pattern is let through with
    /// `cover_err` set: whoever called decides.
    pub(super) fn assign_or_pattern(&mut self, in_ok: bool) -> R<NodeId> {
        self.enter()?;
        let outer = std::mem::replace(&mut self.cover_err, NO);
        let mut node = self.conditional(in_ok)?;
        if is_assignment(self.kind()) {
            node = self.assignments(node, in_ok)?;
        } else if self.cover_err != NO
            && !matches!(self.node(node), Node::Array(_) | Node::Object(_))
        {
            self.no_cover_error()?;
        }
        if outer != NO {
            self.cover_err = outer;
        }
        self.leave();
        Ok(node)
    }

    /// `left = b = c...`: a loop, because generated code chains hundreds.
    #[inline(never)]
    fn assignments(&mut self, mut left: NodeId, in_ok: bool) -> R<NodeId> {
        let mark = self.s.stack.len();
        while is_assignment(self.kind()) {
            let (kind, at) = (self.kind(), self.start());
            if kind == T::Assign && matches!(self.node(left), Node::Array(_) | Node::Object(_)) {
                self.convert(left, false)?;
                self.cover_err = NO;
            } else {
                self.no_cover_error()?;
                self.simple_target(left, kind < T::AndAndAssign)?;
            }
            self.s.stack.extend([left.0, kind as u32, at]);
            self.next()?;
            left = self.conditional(in_ok)?;
        }
        self.no_cover_error()?;
        while self.s.stack.len() > mark {
            let at = self.s.stack.len() - 3;
            let [target, kind, pos] =
                [self.s.stack[at], self.s.stack[at + 1], self.s.stack[at + 2]];
            self.s.stack.truncate(at);
            let op = assign_op(ASSIGN_KINDS[kind as usize - T::Assign as usize]);
            // At the operator, not at the start: `convert` tells `(a) = 1`
            // from `(a = 1)` by it.
            left = self.add(
                Node::Assign {
                    op,
                    target: NodeId(target),
                    value: left,
                },
                pos,
            );
        }
        Ok(left)
    }

    /// Arrow functions, `yield`, and everything up to `?:`.
    fn conditional(&mut self, in_ok: bool) -> R<NodeId> {
        let start = self.start();
        let (mut test, mut whole) = self.operand(in_ok)?;
        if whole || self.kind() != T::Question {
            return Ok(test);
        }
        let mark = self.s.stack.len();
        // Minified code strings hundreds of these together, each in the
        // `else` of the one before.
        while !whole && self.kind() == T::Question {
            self.no_cover_error()?;
            self.next()?;
            let yes = self.assign(true)?;
            self.expect(T::Colon)?;
            self.s.stack.extend([test.0, yes.0]);
            (test, whole) = self.operand(in_ok)?;
        }
        if is_assignment(self.kind()) {
            test = self.assignments(test, in_ok)?;
        }
        while self.s.stack.len() > mark {
            let yes = NodeId(self.s.stack.pop().expect("pushed in pairs"));
            let before = NodeId(self.s.stack.pop().expect("pushed in pairs"));
            let pos = if self.s.stack.len() == mark {
                start
            } else {
                self.pos(before)
            };
            test = self.add(
                Node::Cond {
                    test: before,
                    yes,
                    no: test,
                },
                pos,
            );
        }
        Ok(test)
    }

    /// One arm of the above. The flag says that it was an arrow function or a
    /// `yield`, which nothing may follow.
    #[inline]
    fn operand(&mut self, in_ok: bool) -> R<(NodeId, bool)> {
        let start = self.start();
        if start == self.next_arrow {
            return Ok((self.known_arrow(in_ok)?, true));
        }
        if self.kind() == T::Name {
            if let Some(node) = self.name_first(in_ok)? {
                return Ok((node, true));
            }
        }
        let node = self.binary(in_ok)?;
        if self.kind() == T::Arrow {
            return match self.head.take() {
                Some(head) if head.start == start => Ok((self.arrow(head, in_ok)?, true)),
                _ => self.unexpected(),
            };
        }
        Ok((node, false))
    }

    /// `yield`, `x => ...` and `async x => ...`.
    #[inline]
    fn name_first(&mut self, in_ok: bool) -> R<Option<NodeId>> {
        let tok = self.lex.tok;
        if tok.atom == Atom::YIELD && self.ctx.is_generator {
            return self.yield_expression(in_ok).map(Some);
        }
        if self.lex.next_is(b"=>", T::Arrow)? {
            return self.arrow_of_name(tok.start, false, in_ok).map(Some);
        }
        if tok.atom == Atom::ASYNC && !tok.escaped {
            let next = self.lex.peek()?;
            if next.kind == T::Name && !next.nl {
                let (pos, prev) = (self.lex.pos, self.lex.prev_end);
                self.next()?;
                if self.lex.next_is(b"=>", T::Arrow)? {
                    return self.arrow_of_name(tok.start, true, in_ok).map(Some);
                }
                (self.lex.tok, self.lex.pos, self.lex.prev_end) = (tok, pos, prev);
            }
        }
        Ok(None)
    }

    #[inline(never)]
    fn yield_expression(&mut self, in_ok: bool) -> R<NodeId> {
        let tok = self.lex.tok;
        if tok.escaped {
            return self.err("'yield' may not be written with an escape here", tok.start);
        }
        if self.ctx.in_params {
            return self.err(
                "'yield' may not stand in a generator's parameters",
                tok.start,
            );
        }
        self.last_yield = tok.start;
        self.next()?;
        if !self.lex.tok.nl {
            if self.eat(T::Star)? {
                let value = self.assign(in_ok)?;
                return Ok(self.add(Node::YieldStar(value), tok.start));
            }
            let ends = matches!(
                self.kind(),
                T::Eof | T::RParen | T::RBrack | T::RBrace | T::Comma | T::Semi | T::Colon | T::In
            );
            if !ends {
                let value = self.assign(in_ok)?;
                return Ok(self.add(Node::Yield(value), tok.start));
            }
        }
        Ok(self.add(Node::Yield(NodeId::NONE), tok.start))
    }

    /// Binary operators, with a stack of our own in place of one function for
    /// each level of precedence.
    fn binary(&mut self, in_ok: bool) -> R<NodeId> {
        let base = self.s.ops.len();
        let mut nullish = false;
        let mut and_or = false;
        loop {
            let start = self.start();
            if self.kind() == T::Private {
                self.private_in(base, in_ok)?;
                continue;
            }
            let first = self.kind();
            let mut left = self.unary()?;
            if self.kind() == T::StarStar {
                let unary = matches!(
                    first,
                    T::Not | T::Tilde | T::Plus | T::Minus | T::Typeof | T::Void | T::Delete
                ) || matches!(self.node(left), Node::Await(_))
                    && self.lex.byte(start as usize) != b'(';
                if unary {
                    return self.err("parentheses are needed around the left side of '**'", start);
                }
            }
            let kind = self.kind();
            let prec = if kind == T::In && !in_ok {
                0
            } else {
                precedence(kind)
            };
            let mut left_start = start;
            while self.s.ops.len() > base {
                let op = self.s.ops[self.s.ops.len() - 1];
                if op.prec < prec || op.prec == prec && prec == POWER {
                    break;
                }
                self.s.ops.pop();
                left = self.combine(op, left);
                left_start = op.start;
            }
            if prec == 0 {
                return Ok(left);
            }
            if prec <= 2 {
                nullish |= kind == T::Nullish;
                and_or |= kind != T::Nullish;
                if nullish && and_or {
                    return self.err(
                        "'??' may not be mixed with '||' or '&&' without parentheses",
                        self.start(),
                    );
                }
            }
            self.s.ops.push(Op {
                left,
                kind,
                prec,
                start: left_start,
            });
            self.next()?;
        }
    }

    fn combine(&mut self, op: Op, r: NodeId) -> NodeId {
        let l = op.left;
        let node = match op.kind {
            T::Nullish => Node::Logical {
                op: LogicalOp::Nullish,
                l,
                r,
            },
            T::OrOr => Node::Logical {
                op: LogicalOp::Or,
                l,
                r,
            },
            T::AndAnd => Node::Logical {
                op: LogicalOp::And,
                l,
                r,
            },
            // Marks `#name in obj`; `left` is the name.
            T::Private => Node::PrivateIn {
                name: Atom(l.0),
                obj: r,
            },
            kind => Node::Binary {
                op: binary_op(kind),
                l,
                r,
            },
        };
        self.add(node, op.start)
    }

    #[inline(never)]
    fn private_in(&mut self, base: usize, in_ok: bool) -> R<()> {
        let tok = self.lex.tok;
        self.next()?;
        let tighter =
            self.s.ops.len() > base && self.s.ops[self.s.ops.len() - 1].prec >= RELATIONAL;
        if self.kind() != T::In || !in_ok || tighter {
            return self.err("a private name can only stand before 'in' here", tok.start);
        }
        self.use_name(tok.atom, tok.start);
        self.s.ops.push(Op {
            left: NodeId(tok.atom.0),
            kind: T::Private,
            prec: RELATIONAL,
            start: tok.start,
        });
        self.next()
    }

    fn unary(&mut self) -> R<NodeId> {
        let start = self.start();
        let op = match self.kind() {
            T::Not => UnaryOp::Not,
            T::Tilde => UnaryOp::BitNot,
            T::Plus => UnaryOp::Plus,
            T::Minus => UnaryOp::Neg,
            T::Typeof => UnaryOp::Typeof,
            T::Void => UnaryOp::Void,
            T::Delete => UnaryOp::Delete,
            T::Inc | T::Dec => {
                let inc = self.kind() == T::Inc;
                self.enter()?;
                self.next()?;
                let expr = self.unary()?;
                self.simple_target(expr, true)?;
                self.leave();
                return Ok(self.add(
                    Node::Update {
                        inc,
                        prefix: true,
                        expr,
                    },
                    start,
                ));
            }
            T::Name if self.lex.tok.atom == Atom::AWAIT && self.ctx.is_async => {
                return self.await_expression()
            }
            _ => return self.postfix(),
        };
        self.enter()?;
        self.next()?;
        self.eager_at = self.start();
        let expr = self.unary()?;
        if op == UnaryOp::Delete {
            self.check_delete(expr, start)?;
        }
        self.leave();
        Ok(self.add(Node::Unary { op, expr }, start))
    }

    fn check_delete(&self, expr: NodeId, at: u32) -> R<()> {
        let mut inner = expr;
        while let Node::Paren(n) | Node::OptChain(n) = self.node(inner) {
            inner = n;
        }
        match self.node(inner) {
            Node::Ident(_) if self.strict => {
                self.err("a variable may not be deleted in strict code", at)
            }
            Node::PrivateMember { .. } => self.err("a private name may not be deleted", at),
            _ => Ok(()),
        }
    }

    #[inline(never)]
    fn await_expression(&mut self) -> R<NodeId> {
        let tok = self.lex.tok;
        if tok.escaped {
            return self.err("'await' may not be written with an escape here", tok.start);
        }
        if self.ctx.in_params {
            return self.err(
                "'await' may not stand in an async function's parameters",
                tok.start,
            );
        }
        self.enter()?;
        self.last_await = tok.start;
        self.ast.module.has_top_level_await |= self.ctx.kind == FuncKind::Module;
        self.next()?;
        let expr = self.unary()?;
        self.leave();
        Ok(self.add(Node::Await(expr), tok.start))
    }

    fn postfix(&mut self) -> R<NodeId> {
        let start = self.start();
        let expr = self.left_hand_side()?;
        if matches!(self.kind(), T::Inc | T::Dec) && !self.lex.tok.nl {
            let inc = self.kind() == T::Inc;
            self.simple_target(expr, true)?;
            self.next()?;
            return Ok(self.add(
                Node::Update {
                    inc,
                    prefix: false,
                    expr,
                },
                start,
            ));
        }
        Ok(expr)
    }

    /// `a.b[c](d)` and the like: anything that may be called or assigned to.
    pub(super) fn left_hand_side(&mut self) -> R<NodeId> {
        let first = match self.kind() {
            T::New => self.new_expression()?,
            T::Super => self.super_expression(true)?,
            T::Import => self.import_expression()?,
            _ => self.primary(true)?,
        };
        self.links(first, true)
    }

    fn links(&mut self, mut node: NodeId, calls: bool) -> R<NodeId> {
        let mut chain = false;
        loop {
            match self.kind() {
                T::Dot => {
                    self.lex.next_member()?;
                    node = self.member_name(node, false)?;
                }
                T::LParen if calls => node = self.call(node, false)?,
                T::LBrack => node = self.index(node, false)?,
                T::QuestionDot => {
                    if !calls {
                        return self
                            .err("'?.' may not be used in what 'new' creates", self.start());
                    }
                    chain = true;
                    self.next()?;
                    node = match self.kind() {
                        T::LParen => self.call(node, true)?,
                        T::LBrack => self.index(node, true)?,
                        _ => self.member_name(node, true)?,
                    };
                }
                T::Backtick => {
                    if chain {
                        return self.err("a template may not follow '?.'", self.start());
                    }
                    let pos = self.pos(node);
                    let parts = self.template(true)?;
                    node = self.add(Node::TaggedTemplate { tag: node, parts }, pos);
                }
                _ => break,
            }
        }
        if chain {
            let pos = self.pos(node);
            node = self.add(Node::OptChain(node), pos);
        }
        Ok(node)
    }

    pub(super) fn member_name(&mut self, obj: NodeId, opt: bool) -> R<NodeId> {
        let tok = self.lex.tok;
        let node = match tok.kind {
            T::Private => {
                self.use_name(tok.atom, tok.start);
                Node::PrivateMember {
                    opt,
                    obj,
                    name: tok.atom,
                }
            }
            kind if is_name_like(kind) => Node::Member {
                opt,
                obj,
                prop: tok.atom,
            },
            _ => return self.unexpected(),
        };
        if tok.atom == Atom::ARGUMENTS && !self.strict {
            self.arguments_of(obj, tok.start);
        }
        self.next()?;
        Ok(self.add(node, tok.start))
    }

    /// Old scripts read `f.arguments` inside `f`. A function that may be doing
    /// so keeps its arguments, as if it had said `arguments`. One that asks a
    /// variable of its own is after something else.
    fn arguments_of(&mut self, obj: NodeId, pos: u32) {
        let mut at = obj;
        let root = loop {
            match self.node(at) {
                Node::Ident(name) => break name,
                Node::Member { obj, .. } => at = obj,
                _ => return,
            }
        };
        let decl = self.slot(root).decl;
        let around = |s: &&PScope| s.kind == ScopeKind::Function;
        let own = self.s.scopes.iter().rev().find(around).map(|s| s.decls);
        if decl == NO || own.is_some_and(|first| decl < first) {
            self.use_name(Atom::ARGUMENTS, pos);
        }
    }

    #[inline(never)]
    fn index(&mut self, obj: NodeId, opt: bool) -> R<NodeId> {
        let start = self.start();
        self.next()?;
        let key = self.expression(true)?;
        self.expect(T::RBrack)?;
        Ok(self.add(Node::Index { opt, obj, key }, start))
    }

    pub(super) fn call(&mut self, callee: NodeId, opt: bool) -> R<NodeId> {
        let pos = self.pos(callee);
        let args = self.arguments()?;
        Ok(self.add_call(callee, opt, args, pos))
    }

    fn add_call(&mut self, mut callee: NodeId, opt: bool, args: List, pos: u32) -> NodeId {
        let bare = if let Node::Paren(inner) = self.node(callee) {
            inner
        } else {
            callee
        };
        if self.node(bare) == Node::Ident(Atom::EVAL) {
            if opt {
                // `eval?.()` is an ordinary call. The parentheses say so.
                callee = self.add(Node::Paren(bare), pos);
            } else {
                callee = bare;
                self.direct_eval(pos);
            }
        }
        self.add(Node::Call { opt, callee, args }, pos)
    }

    /// Arguments in parentheses, and the token after them.
    #[inline(never)]
    fn arguments(&mut self) -> R<List> {
        self.next()?;
        let mark = self.s.stack.len();
        while self.kind() != T::RParen {
            let start = self.start();
            let item = if self.eat(T::Ellipsis)? {
                let inner = self.assign(true)?;
                self.add(Node::Spread(inner), start)
            } else {
                self.assign(true)?
            };
            self.s.stack.push(item.0);
            if self.kind() != T::RParen {
                self.expect(T::Comma)?;
            }
        }
        let list = self.list(mark);
        self.next()?;
        Ok(list)
    }

    #[inline(never)]
    fn new_expression(&mut self) -> R<NodeId> {
        let start = self.start();
        self.enter()?;
        self.next()?;
        if self.eat(T::Dot)? {
            if !self.is_word(Atom::TARGET) {
                return self.unexpected();
            }
            if !self.ctx.new_target {
                return self.err("'new.target' is only allowed in a function", start);
            }
            self.next()?;
            self.leave();
            self.use_name(Atom::NEW_TARGET, start);
            return Ok(self.add(Node::NewTarget, start));
        }
        self.eager_at = self.start();
        let callee = match self.kind() {
            T::New => self.new_expression()?,
            T::Super => self.super_expression(false)?,
            T::Import => {
                let node = self.import_expression()?;
                if matches!(self.node(node), Node::ImportCall { .. }) {
                    return self.err("'import()' may not follow 'new'", start);
                }
                node
            }
            _ => self.primary(false)?,
        };
        let callee = self.links(callee, false)?;
        let args = if self.kind() == T::LParen {
            self.arguments()?
        } else {
            List::EMPTY
        };
        self.leave();
        Ok(self.add(Node::New { callee, args }, start))
    }

    #[inline(never)]
    fn super_expression(&mut self, calls: bool) -> R<NodeId> {
        let start = self.start();
        self.next()?;
        if self.kind() == T::LParen && calls {
            if !self.ctx.super_call {
                return self.err(
                    "'super()' is only allowed in the constructor of a class that extends another",
                    start,
                );
            }
            let args = self.arguments()?;
            self.use_name(Atom::HOME, start);
            self.use_name(Atom::NEW_TARGET, start);
            self.use_name(Atom::THIS, start);
            self.flag_use(Atom::THIS, super::scope::ASSIGNED);
            return Ok(self.add(Node::SuperCall(args), start));
        }
        if !matches!(self.kind(), T::Dot | T::LBrack) {
            return self.unexpected();
        }
        if !self.ctx.super_prop {
            return self.err("'super' is only allowed in a method", start);
        }
        self.use_name(Atom::HOME, start);
        self.use_name(Atom::THIS, start);
        if self.eat(T::LBrack)? {
            let key = self.expression(true)?;
            self.expect(T::RBrack)?;
            return Ok(self.add(Node::SuperIndex(key), start));
        }
        self.lex.next_member()?;
        let tok = self.lex.tok;
        if !is_name_like(tok.kind) {
            return self.unexpected();
        }
        self.next()?;
        Ok(self.add(Node::SuperMember(tok.atom), start))
    }

    #[inline(never)]
    fn import_expression(&mut self) -> R<NodeId> {
        let start = self.start();
        self.next()?;
        let mut phase = Phase::Whole;
        if self.eat(T::Dot)? {
            if self.is_word(Atom::DEFER) {
                phase = Phase::Defer;
            } else if self.is_word(Atom::SOURCE) {
                phase = Phase::Source;
            } else if !self.is_word(Atom::META) {
                return self.unexpected();
            } else if self.lex.html {
                return self.err("'import.meta' is only allowed in a module", start);
            }
            self.next()?;
            if phase == Phase::Whole {
                return Ok(self.add(Node::ImportMeta, start));
            }
        }
        self.expect(T::LParen)?;
        let spec = self.assign(true)?;
        let mut options = NodeId::NONE;
        if self.eat(T::Comma)? && self.kind() != T::RParen {
            options = self.assign(true)?;
            self.eat(T::Comma)?;
        }
        self.expect(T::RParen)?;
        let call = Node::ImportCall {
            phase,
            spec,
            options,
        };
        Ok(self.add(call, start))
    }

    /// The smallest expressions. `calls` is false for what follows `new`,
    /// where a `(` belongs to the `new`.
    fn primary(&mut self, calls: bool) -> R<NodeId> {
        let tok = self.lex.tok;
        let start = tok.start;
        let node = match tok.kind {
            T::Name => {
                if tok.atom == Atom::ASYNC && !tok.escaped {
                    let next = self.lex.peek()?;
                    if next.kind == T::Function && !next.nl {
                        return self.function_expression();
                    }
                    if next.kind == T::LParen && calls && !next.nl {
                        return self.async_call();
                    }
                }
                self.check_name(tok.atom, start)?;
                self.use_name(tok.atom, start);
                Node::Ident(tok.atom)
            }
            T::This => {
                self.use_name(Atom::THIS, start);
                Node::This
            }
            T::Num => {
                self.check_octal()?;
                Node::Num(tok.num)
            }
            T::Str => {
                self.check_octal()?;
                Node::Str(tok.atom)
            }
            T::Null => Node::Null,
            T::True => Node::True,
            T::False => Node::False,
            T::BigInt => Node::BigInt(tok.atom),
            T::LParen => return self.parentheses(),
            T::LBrack => return self.array(),
            T::LBrace => return self.object(),
            T::Function => return self.function_expression(),
            T::Class | T::At => return self.class_expression(),
            T::Backtick => {
                let parts = self.template(false)?;
                return Ok(self.add(Node::Template(parts), start));
            }
            T::Slash | T::SlashAssign => return self.regex(),
            _ => return self.unexpected(),
        };
        self.next()?;
        Ok(self.add(node, start))
    }

    #[inline(never)]
    fn regex(&mut self) -> R<NodeId> {
        let start = self.start();
        let (from, to, end) = self.lex.regex()?;
        let src = self.lex.src;
        let (pattern, flags) = (&src[from..to], &src[to + 1..end]);
        let checked = if pattern.is_ascii() && flags.is_ascii() {
            crate::regexp::check(View::Latin1(pattern), View::Latin1(flags))
        } else {
            let units = self.lex.units_of(from, to);
            let pattern = crate::atom::JsStr::from_units(&units);
            self.lex.parts.give_back(units);
            crate::regexp::check(pattern.view(), View::Latin1(flags))
        };
        if let Err(message) = checked {
            return self.err(&message, start);
        }
        let node = if self.skip {
            Node::Null
        } else {
            let flags = self.lex.atoms.intern(View::Latin1(flags));
            let pattern = if pattern.is_ascii() {
                self.lex.atoms.intern(View::Latin1(pattern))
            } else {
                let units = self.lex.units_of(from, to);
                let atom = self.lex.atoms.intern(View::Wide(&units));
                self.lex.parts.give_back(units);
                atom
            };
            Node::Regex { pattern, flags }
        };
        self.next()?;
        Ok(self.add(node, start))
    }

    /// Reads a template whose backtick is the current token.
    #[inline(never)]
    fn template(&mut self, tagged: bool) -> R<List> {
        let mark = self.s.stack.len();
        loop {
            let at = self.lex.pos as u32;
            let (cooked, raw, last, bad) = self.lex.template()?;
            if let Some(bad) = bad.filter(|_| !tagged) {
                return self.err("this escape is not allowed in a template", bad);
            }
            let piece = self.add(Node::TemplateStr { cooked, raw }, at);
            self.s.stack.push(piece.0);
            self.next()?;
            if last {
                return Ok(self.list(mark));
            }
            let value = self.expression(true)?;
            self.s.stack.push(value.0);
            if self.kind() != T::RBrace {
                return self.unexpected();
            }
            // The rest of the template starts right after the brace.
            self.lex.pos = self.lex.tok.end as usize;
        }
    }

    /// `( ... )`: an expression in parentheses, or an arrow function's
    /// parameters. In the second case the head is left for
    /// [`Parser::operand`], which knows whether a function may stand here.
    #[inline(never)]
    fn parentheses(&mut self) -> R<NodeId> {
        let start = self.start();
        let mut head = self.open_head(start, false);
        self.next()?;
        self.eager_at = self.start();
        let mark = self.s.stack.len();
        // Set once only an arrow function can explain what was read.
        let mut only_arrow = self.kind() == T::RParen;
        while self.kind() != T::RParen {
            let at = self.start();
            if self.eat(T::Ellipsis)? {
                let inner = self.assign_or_pattern(true)?;
                let rest = self.add(Node::Spread(inner), at);
                self.s.stack.push(rest.0);
                only_arrow = true;
                break;
            }
            let item = self.assign_or_pattern(true)?;
            self.s.stack.push(item.0);
            if self.kind() != T::Comma {
                break;
            }
            self.next()?;
            only_arrow = self.kind() == T::RParen;
        }
        self.expect(T::RParen)?;
        if self.kind() == T::Arrow && !self.lex.tok.nl {
            head.list = self.list(mark);
            self.cover_err = head.cover_err;
            self.head = Some(head);
            // Stands in for the function until it is known to be allowed.
            return Ok(self.add(Node::Empty, start));
        }
        if only_arrow {
            return self.unexpected();
        }
        self.no_cover_error()?;
        self.close_head(&head);
        if self.s.stack.len() > mark + 1 {
            let list = self.list(mark);
            return Ok(self.add(Node::Seq(list), start));
        }
        let inner = NodeId(self.s.stack.pop().expect("one expression was read"));
        Ok(match self.node(inner) {
            Node::Ident(_)
            | Node::Member { .. }
            | Node::Index { .. }
            | Node::PrivateMember { .. }
            | Node::SuperMember(_)
            | Node::SuperIndex(_) => self.add(Node::Paren(inner), start),
            Node::Array(_) | Node::Object(_) | Node::Assign { .. } => {
                // These may not become patterns any more. `convert` tells by
                // the character their position points at.
                self.ast.pos[inner.0 as usize] = start;
                inner
            }
            _ => inner,
        })
    }

    /// `async ( ... )`: a call of something named `async`, or the parameters
    /// of an async arrow function.
    #[inline(never)]
    fn async_call(&mut self) -> R<NodeId> {
        let start = self.start();
        self.next()?;
        let mut head = self.open_head(start, true);
        self.next()?;
        let mark = self.s.stack.len();
        while self.kind() != T::RParen {
            let at = self.start();
            let spread = self.eat(T::Ellipsis)?;
            let mut item = self.assign_or_pattern(true)?;
            if spread {
                let at = if self.kind() == T::Comma {
                    self.start()
                } else {
                    at
                };
                item = self.add(Node::Spread(item), at);
            }
            self.s.stack.push(item.0);
            if self.kind() != T::RParen {
                self.expect(T::Comma)?;
            }
        }
        let args = self.list(mark);
        self.next()?;
        if self.kind() == T::Arrow && !self.lex.tok.nl {
            head.list = args;
            self.cover_err = head.cover_err;
            self.head = Some(head);
            return Ok(self.add(Node::Empty, start));
        }
        self.no_cover_error()?;
        self.close_head(&head);
        self.use_name(Atom::ASYNC, start);
        let callee = self.add(Node::Ident(Atom::ASYNC), start);
        Ok(self.add_call(callee, false, args, start))
    }

    #[inline(never)]
    fn array(&mut self) -> R<NodeId> {
        let start = self.start();
        self.next()?;
        let mark = self.s.stack.len();
        while self.kind() != T::RBrack {
            let at = self.start();
            let item = if self.kind() == T::Comma {
                self.add(Node::Hole, at)
            } else {
                let spread = self.eat(T::Ellipsis)?;
                let mut item = self.assign_or_pattern(true)?;
                if spread {
                    // A comma after it is fine here, but not in a pattern:
                    // `convert` looks at the position to find out.
                    let at = if self.kind() == T::Comma {
                        self.start()
                    } else {
                        at
                    };
                    item = self.add(Node::Spread(item), at);
                }
                item
            };
            self.s.stack.push(item.0);
            if self.kind() != T::RBrack {
                self.expect(T::Comma)?;
            }
        }
        let list = self.list(mark);
        self.next()?;
        Ok(self.add(Node::Array(list), start))
    }

    #[inline(never)]
    fn object(&mut self) -> R<NodeId> {
        let start = self.start();
        self.next()?;
        let mark = self.s.stack.len();
        let mut has_proto = false;
        while self.kind() != T::RBrace {
            let at = self.start();
            let item = if self.eat(T::Ellipsis)? {
                let inner = self.assign_or_pattern(true)?;
                let at = if self.kind() == T::Comma {
                    self.start()
                } else {
                    at
                };
                self.add(Node::Spread(inner), at)
            } else {
                self.property(&mut has_proto)?
            };
            self.s.stack.push(item.0);
            if self.kind() != T::RBrace {
                self.expect(T::Comma)?;
            }
        }
        let list = self.list(mark);
        self.next()?;
        Ok(self.add(Node::Object(list), start))
    }

    /// Whether the current word (`get`, `async`, `static`...) stands before a
    /// member's name, and is not the name itself.
    pub(super) fn is_modifier(&mut self) -> R<bool> {
        let word = self.lex.tok.atom;
        let next = self.lex.peek()?;
        Ok(match next.kind {
            T::LParen | T::Comma | T::Colon | T::RBrace | T::Assign | T::Semi | T::Eof => false,
            T::Star if word == Atom::GET || word == Atom::SET => false,
            _ => word != Atom::ASYNC || !next.nl,
        })
    }

    #[inline(never)]
    fn property(&mut self, has_proto: &mut bool) -> R<NodeId> {
        let first = self.lex.tok;
        let start = first.start;
        let mut what = What::plain(FuncKind::Method, start);
        let mut modified = false;
        if first.kind == T::Name
            && !first.escaped
            && matches!(first.atom, Atom::ASYNC | Atom::GET | Atom::SET)
            && self.is_modifier()?
        {
            modified = true;
            self.next()?;
            match first.atom {
                Atom::GET => what.kind = FuncKind::Getter,
                Atom::SET => what.kind = FuncKind::Setter,
                _ => what.is_async = true,
            }
        }
        if what.kind == FuncKind::Method && self.kind() == T::Star {
            what.is_generator = true;
            modified = true;
            self.next()?;
        }
        let key = self.property_key(false)?;
        if modified || self.kind() == T::LParen {
            if self.kind() != T::LParen {
                return self.unexpected();
            }
            let kind = match what.kind {
                FuncKind::Getter => PropKind::Get,
                FuncKind::Setter => PropKind::Set,
                _ => PropKind::Method,
            };
            let func = self.function(&what, false)?;
            let value = self.add(Node::Function(func), start);
            return Ok(self.add(
                Node::Prop {
                    kind,
                    key: key.node,
                    value,
                },
                start,
            ));
        }
        if self.eat(T::Colon)? {
            let mut kind = PropKind::Init;
            if key.atom == Atom::PROTO {
                kind = PropKind::Proto;
                if std::mem::replace(has_proto, true) && self.cover_err == NO {
                    self.cover_err = start;
                }
            }
            let value = self.assign_or_pattern(true)?;
            return Ok(self.add(
                Node::Prop {
                    kind,
                    key: key.node,
                    value,
                },
                start,
            ));
        }
        // `{a}`, or `{a = 1}` in what has to be a pattern.
        if key.token.kind != T::Name {
            return self.unexpected();
        }
        self.check_name(key.token.atom, start)?;
        self.use_name(key.token.atom, start);
        let mut value = self.add(Node::Ident(key.token.atom), start);
        if self.kind() == T::Assign {
            let at = self.start();
            if self.cover_err == NO {
                self.cover_err = at;
            }
            self.next()?;
            let default = self.assign(true)?;
            value = self.add(
                Node::Assign {
                    op: AssignOp::Set,
                    target: value,
                    value: default,
                },
                at,
            );
        }
        Ok(self.add(
            Node::Prop {
                kind: PropKind::Init,
                key: key.node,
                value,
            },
            start,
        ))
    }

    /// Reads the name of a property or of a class member.
    pub(super) fn property_key(&mut self, in_class: bool) -> R<Key> {
        let mut token = self.lex.tok;
        let start = token.start;
        if token.lazy && token.kind == T::Str {
            // Most keys do not matter while reading ahead; these do.
            let raw = self.lex.text(start + 1, token.end - 1);
            if in_class || raw == b"__proto__" || raw.contains(&b'\\') {
                self.lex.evaluate()?;
                token.atom = self.lex.tok.atom;
            }
        }
        let (node, atom) = match token.kind {
            T::Str => {
                self.check_octal()?;
                (Node::Str(token.atom), token.atom)
            }
            T::Num | T::BigInt => {
                self.check_octal()?;
                let atom = if self.skip {
                    Atom::EMPTY
                } else {
                    self.number_key(&token)
                };
                (Node::Str(atom), Atom::NONE)
            }
            T::LBrack => {
                self.next()?;
                let inner = self.assign(true)?;
                self.expect(T::RBrack)?;
                let node = self.add(Node::Computed(inner), start);
                return Ok(Key {
                    node,
                    atom: Atom::NONE,
                    token,
                });
            }
            T::Private if in_class => (Node::Ident(token.atom), Atom::NONE),
            kind if is_name_like(kind) => (Node::Str(token.atom), token.atom),
            _ => return self.unexpected(),
        };
        self.next()?;
        Ok(Key {
            node: self.add(node, start),
            atom,
            token,
        })
    }

    /// The string a number stands for as a property name.
    fn number_key(&mut self, token: &Token) -> Atom {
        if token.kind == T::Num {
            if token.num >= 0.0 && token.num < 2_147_483_648.0 && token.num.fract() == 0.0 {
                return Atom::from_index(token.num as u32);
            }
            return self
                .lex
                .atoms
                .intern_str(&crate::number::to_string(token.num));
        }
        let text = self.lex.atoms.text(token.atom);
        let decimal = big_to_decimal(&text);
        self.lex.atoms.intern_str(&decimal)
    }

    #[inline(never)]
    fn function_expression(&mut self) -> R<NodeId> {
        let start = self.start();
        let eager = self.eager_at == start;
        let mut what = What::plain(FuncKind::Normal, start);
        if self.kind() == T::Name {
            what.is_async = true;
            self.next()?;
        }
        self.next()?;
        what.is_generator = self.eat(T::Star)?;
        if self.kind() == T::Name {
            let tok = self.lex.tok;
            // The name belongs to the function: its own kind decides.
            let word = tok.atom == Atom::AWAIT && (what.is_async || !self.lex.html)
                || tok.atom == Atom::YIELD && what.is_generator;
            if word || self.strict && (eval_or_arguments(tok.atom) || super::strict_word(tok.atom))
            {
                return self.err(
                    "this word is reserved and cannot name the function",
                    tok.start,
                );
            }
            what.name = tok.atom;
            what.named_expr = true;
            self.next()?;
        }
        if self.kind() != T::LParen {
            return self.unexpected();
        }
        let func = self.function(&what, eager)?;
        Ok(self.add(Node::Function(func), start))
    }

    // ---- Targets and patterns ----

    /// Checks something that is assigned to but is no pattern. `may_call`
    /// lets sloppy `f() = 1` pass, which old pages contain (Annex B): it fails
    /// when it runs.
    pub(super) fn simple_target(&mut self, node: NodeId, may_call: bool) -> R<()> {
        let bare = if let Node::Paren(inner) = self.node(node) {
            inner
        } else {
            node
        };
        match self.node(bare) {
            Node::Ident(atom) => {
                if self.strict && eval_or_arguments(atom) {
                    let word = self.lex.atoms.text(atom);
                    return self.err(
                        &format!("'{word}' may not be assigned to in strict code"),
                        self.pos(bare),
                    );
                }
                self.note_write(bare, atom);
                Ok(())
            }
            Node::Member { .. }
            | Node::Index { .. }
            | Node::PrivateMember { .. }
            | Node::SuperMember(_)
            | Node::SuperIndex(_) => Ok(()),
            Node::Call { .. } if may_call && !self.strict => Ok(()),
            _ => self.err("this cannot be assigned to", self.pos(node)),
        }
    }

    /// Turns an expression into a target in place: of an assignment, or, with
    /// `binding`, of a parameter, which declares its names.
    pub(super) fn convert(&mut self, node: NodeId, binding: bool) -> R<()> {
        let at = self.pos(node);
        match self.node(node) {
            Node::Ident(atom) if binding => {
                self.s.bound.push(node.0);
                self.bind(super::stmt::Bind::Param, atom, at)
            }
            Node::Array(list) if self.lex.byte(at as usize) == b'[' => {
                let count = self.ast.len(list);
                for i in 0..count {
                    let item = self.ast.item(list, i);
                    if matches!(self.node(item), Node::Spread(_)) && i + 1 != count {
                        return self.err("a rest element has to be the last one", self.pos(item));
                    }
                    self.convert_element(item, binding)?;
                }
                self.set(node, Node::ArrayPattern(list));
                Ok(())
            }
            Node::Object(list) if self.lex.byte(at as usize) == b'{' => {
                let count = self.ast.len(list);
                for i in 0..count {
                    let item = self.ast.item(list, i);
                    let pos = self.pos(item);
                    match self.node(item) {
                        Node::Prop {
                            kind: PropKind::Init | PropKind::Proto,
                            key,
                            value,
                        } => {
                            self.param_exprs |= matches!(self.node(key), Node::Computed(_));
                            self.convert_element(value, binding)?;
                            self.set(item, Node::PatProp { key, value });
                        }
                        Node::Spread(inner) if i + 1 == count => {
                            self.convert_element(item, binding)?;
                            if matches!(
                                self.node(inner),
                                Node::ArrayPattern(_) | Node::ObjectPattern(_)
                            ) {
                                return self
                                    .err("the rest of an object goes to a plain target", pos);
                            }
                        }
                        _ => return self.err("this is not allowed in a pattern", pos),
                    }
                }
                self.set(node, Node::ObjectPattern(list));
                Ok(())
            }
            // Read as an assignment before it turned out to be a parameter.
            Node::ArrayPattern(list) | Node::ObjectPattern(list) if binding => {
                for i in 0..self.ast.len(list) {
                    let item = self.ast.item(list, i);
                    let value = if let Node::PatProp { key, value } = self.node(item) {
                        self.param_exprs |= matches!(self.node(key), Node::Computed(_));
                        value
                    } else {
                        item
                    };
                    self.convert_element(value, true)?;
                }
                Ok(())
            }
            Node::ArrayPattern(_) | Node::ObjectPattern(_) => Ok(()),
            _ if binding => self.err("this cannot be a parameter", at),
            _ => self.simple_target(node, false),
        }
    }

    /// The same for an element of a pattern or a parameter, which may have a
    /// default or be a rest.
    pub(super) fn convert_element(&mut self, node: NodeId, binding: bool) -> R<()> {
        let at = self.pos(node);
        match self.node(node) {
            Node::Hole => Ok(()),
            Node::Spread(inner) => {
                if self.lex.byte(at as usize) == b',' {
                    return self.err("a rest element has to be the last one", at);
                }
                self.convert(inner, binding)?;
                self.set(node, Node::Rest(inner));
                Ok(())
            }
            Node::Rest(inner) => self.convert(inner, binding),
            Node::Assign {
                op: AssignOp::Set,
                target,
                value,
            } if self.lex.byte(at as usize) == b'=' => {
                self.convert(target, binding)?;
                self.param_exprs |= binding;
                self.set(
                    node,
                    Node::AssignPattern {
                        target,
                        default: value,
                    },
                );
                self.ast.pos[node.0 as usize] = self.pos(target);
                Ok(())
            }
            Node::AssignPattern { target, .. } => {
                self.param_exprs |= binding;
                self.convert(target, binding)
            }
            _ => self.convert(node, binding),
        }
    }
}

/// Whether a token can stand where only a name is expected: any word at all.
#[inline]
pub(super) fn is_name_like(kind: T) -> bool {
    matches!(kind, T::Name | T::EscapedWord | T::In | T::Instanceof) || kind >= T::Break
}

/// The assignments in the order of their tokens.
const ASSIGN_KINDS: [T; 16] = [
    T::Assign,
    T::PlusAssign,
    T::MinusAssign,
    T::StarAssign,
    T::SlashAssign,
    T::PercentAssign,
    T::StarStarAssign,
    T::ShlAssign,
    T::ShrAssign,
    T::UShrAssign,
    T::AndAssign,
    T::OrAssign,
    T::XorAssign,
    T::AndAndAssign,
    T::OrOrAssign,
    T::NullishAssign,
];
const _: () = assert!(ASSIGN_KINDS.len() == T::NullishAssign as usize - T::Assign as usize + 1);

/// The digits of a BigInt literal in decimal, for `{0x10n: 1}`. Nobody writes
/// long ones, so the plain schoolbook way will do.
fn big_to_decimal(text: &str) -> String {
    let (radix, digits) = match text.get(..2) {
        Some("0x") => (16, &text[2..]),
        Some("0o") => (8, &text[2..]),
        Some("0b") => (2, &text[2..]),
        _ => return text.to_owned(),
    };
    let mut parts = vec![0_u32]; // Base 10^9, lowest first.
    for digit in digits.chars().filter_map(|c| c.to_digit(radix)) {
        let mut carry = u64::from(digit);
        for part in &mut parts {
            let n = u64::from(*part) * u64::from(radix) + carry;
            *part = (n % 1_000_000_000) as u32;
            carry = n / 1_000_000_000;
        }
        if carry != 0 {
            parts.push(carry as u32);
        }
    }
    let mut out = parts.last().map(u32::to_string).unwrap_or_default();
    for part in parts.iter().rev().skip(1) {
        out.push_str(&format!("{part:09}"));
    }
    out
}
