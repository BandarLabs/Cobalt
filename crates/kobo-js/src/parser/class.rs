//! Classes.

use super::function::What;
use super::scope::{GETTER, SETTER, STATIC};
use super::Parser;
use crate::ast::{
    Class, ClassId, ClassMember, DeclKind, FuncId, FuncKind, List, MemberKind, Node, NodeId,
    ScopeKind,
};
use crate::atom::Atom;
use crate::lexer::{R, T};

/// What a class is made of while it is being read.
#[derive(Default)]
struct Body {
    members: Vec<ClassMember>,
    constructor: Option<FuncId>,
}

impl Parser<'_> {
    pub(super) fn class_declaration(&mut self, default: bool) -> R<NodeId> {
        let start = self.start();
        let decorators = self.decorators_of_class()?;
        let strict = std::mem::replace(&mut self.strict, true);
        self.next()?;
        let mut name = Atom::NONE;
        let mut pos = start;
        if !(default && matches!(self.kind(), T::LBrace | T::Extends)) {
            (name, pos) = self.binding_name()?;
        }
        let bound = if name.is_none() {
            Atom::STAR_DEFAULT
        } else {
            name
        };
        self.declare(bound, DeclKind::Class, 0, pos)?;
        let at = self.s.decls.len() - 1;
        let class = self.class_tail(start, name, strict, decorators)?;
        let ready = self.lex.prev_end;
        self.s.decls[at].ready = ready;
        Ok(self.add(Node::ClassDecl(class), start))
    }

    #[inline(never)]
    pub(super) fn class_expression(&mut self) -> R<NodeId> {
        let start = self.start();
        let decorators = self.decorators_of_class()?;
        let strict = std::mem::replace(&mut self.strict, true);
        self.next()?;
        let mut name = Atom::NONE;
        if self.kind() == T::Name {
            (name, _) = self.binding_name()?;
        }
        let class = self.class_tail(start, name, strict, decorators)?;
        Ok(self.add(Node::Class(class), start))
    }

    /// Decorators in front of a class, or those that stood before `export`.
    /// Leaves the word `class` as the next token.
    fn decorators_of_class(&mut self) -> R<List> {
        let early = std::mem::replace(&mut self.early_decorators, List::EMPTY);
        let list = if early == List::EMPTY {
            self.decorators()?
        } else {
            early
        };
        if self.kind() == T::Class {
            Ok(list)
        } else {
            self.unexpected()
        }
    }
    /// `@a @b.c @d(e) @(f)`
    pub(super) fn decorators(&mut self) -> R<List> {
        if self.kind() != T::At {
            return Ok(List::EMPTY);
        }
        // As in a class: nothing in here is a default of a parameter.
        let in_head = std::mem::replace(&mut self.in_head, false);
        let mark = self.s.stack.len();
        while self.eat(T::At)? {
            let tok = self.lex.tok;
            let node = if self.eat(T::LParen)? {
                let inner = self.expression(true)?;
                self.expect(T::RParen)?;
                self.add(Node::Paren(inner), tok.start)
            } else {
                if tok.kind != T::Name {
                    return self.unexpected();
                }
                self.check_name(tok.atom, tok.start)?;
                self.use_name(tok.atom, tok.start);
                self.next()?;
                let mut node = self.add(Node::Ident(tok.atom), tok.start);
                while self.kind() == T::Dot {
                    self.lex.next_member()?;
                    node = self.member_name(node, false)?;
                }
                if self.kind() == T::LParen {
                    node = self.call(node, false)?;
                }
                node
            };
            self.s.stack.push(node.0);
        }
        self.in_head = in_head;
        Ok(self.list(mark))
    }

    /// Reads from `extends` or `{` on. `strict` is what to go back to after:
    /// all of a class is strict.
    #[inline(never)]
    fn class_tail(&mut self, start: u32, name: Atom, strict: bool, decorators: List) -> R<ClassId> {
        self.enter()?;
        // An assignment in a computed key is not a default of a parameter,
        // even when the class stands in an arrow function's head.
        let in_head = std::mem::replace(&mut self.in_head, false);
        let scope = self.open_scope(ScopeKind::Class);
        if !name.is_none() {
            self.declare(name, DeclKind::Class, 0, start)?;
        }
        let mut heritage = NodeId::NONE;
        let mut outer_private = Vec::new();
        if self.eat(T::Extends)? {
            let first = self.s.uses.len();
            heritage = self.left_hand_side()?;
            self.take_private_uses(first, &mut outer_private);
        }
        self.expect(T::LBrace)?;
        let mut body = Body::default();
        let mut has_constructor = false;
        while self.kind() != T::RBrace {
            if self.eat(T::Semi)? {
                continue;
            }
            self.member(!heritage.is_none(), &mut has_constructor, &mut body)?;
        }
        let end = self.lex.tok.end;
        if !name.is_none() {
            // Private names never hide it: they start with `#`.
            if let Some(at) = self.declared_here(name) {
                self.s.decls[at as usize].ready = end;
            }
        }
        self.close_scope(false)?;
        for (atom, pos, flags) in outer_private {
            self.use_name(atom, pos);
            self.flag_use(atom, flags);
        }
        self.strict = strict;
        self.in_head = in_head;
        self.leave();
        self.next()?;
        if self.skip {
            return Ok(ClassId(0));
        }
        self.ast.classes.push(Class {
            name,
            heritage,
            decorators,
            constructor: body.constructor,
            members: body.members,
            scope,
            start,
            end,
        });
        Ok(ClassId(self.ast.classes.len() as u32 - 1))
    }

    /// `class A extends (x.#y) { #y }`: the heritage does not see the private
    /// names of the class itself, though it stands in the same scope as far as
    /// other names go. Sets them aside until the class is over.
    fn take_private_uses(&mut self, first: usize, out: &mut Vec<(Atom, u32, u8)>) {
        let mut kept = first;
        for i in first..self.s.uses.len() {
            let entry = self.s.uses[i];
            let slot = entry.atom.0 as usize;
            if self.lex.atoms.string(entry.atom).view().units().next() == Some(u16::from(b'#')) {
                out.push((entry.atom, entry.pos, entry.flags));
                self.s.names[slot].used = entry.prev;
            } else {
                self.s.uses[kept] = entry;
                self.s.names[slot].used = kept as u32;
                kept += 1;
            }
        }
        self.s.uses.truncate(kept);
    }

    #[inline(never)]
    fn member(&mut self, derived: bool, has_constructor: &mut bool, body: &mut Body) -> R<()> {
        let decorated = self.start();
        let decorators = self.decorators()?;
        let mut is_static = false;
        if self.is_word(Atom::STATIC) {
            let next = self.lex.peek()?.kind;
            if next == T::LBrace {
                if decorators != List::EMPTY {
                    return self.err("a static block may not have decorators", decorated);
                }
                self.next()?;
                return self.static_block(body);
            }
            if !matches!(next, T::LParen | T::Assign | T::Semi | T::RBrace) {
                is_static = true;
                self.next()?;
            }
        }
        let start = self.start();
        let mut what = What::plain(FuncKind::Method, start);
        let mut modified = false;
        if (self.is_word(Atom::GET) || self.is_word(Atom::SET) || self.is_word(Atom::ASYNC))
            && self.is_modifier()?
        {
            modified = true;
            match self.lex.tok.atom {
                Atom::GET => what.kind = FuncKind::Getter,
                Atom::SET => what.kind = FuncKind::Setter,
                _ => what.is_async = true,
            }
            self.next()?;
        }
        if what.kind == FuncKind::Method && self.eat(T::Star)? {
            what.is_generator = true;
            modified = true;
        }
        let mut accessor = false;
        if !modified && self.is_word(Atom::ACCESSOR) && self.is_modifier()? {
            // On a line of its own it is a field called that.
            accessor = !self.lex.peek()?.nl;
            if accessor {
                self.next()?;
            }
        }
        let key = self.property_key(true)?;
        let is_private = key.token.kind == T::Private;
        let kind = match what.kind {
            FuncKind::Getter => MemberKind::Get,
            FuncKind::Setter => MemberKind::Set,
            _ => MemberKind::Method,
        };
        if is_private {
            let text = self.lex.atoms.string(key.token.atom).view();
            if text.is_str("#constructor") {
                return self.err("a private name may not be '#constructor'", start);
            }
            let sort = match kind {
                MemberKind::Get => GETTER,
                MemberKind::Set => SETTER,
                _ if accessor => GETTER | SETTER,
                _ => 0,
            };
            let flags = sort | if is_static { STATIC } else { 0 };
            self.declare_private(key.token.atom, flags, key.token.start)?;
        }
        if modified || !accessor && self.kind() == T::LParen {
            if self.kind() != T::LParen {
                return self.unexpected();
            }
            let is_constructor = !is_static && key.atom == Atom::CONSTRUCTOR;
            if is_static && key.atom == Atom::PROTOTYPE {
                return self.err("a static method may not be called 'prototype'", start);
            }
            if is_constructor {
                if decorators != List::EMPTY {
                    return self.err("a constructor may not have decorators", decorated);
                }
                if modified {
                    return self.err("the constructor has to be an ordinary method", start);
                }
                if std::mem::replace(has_constructor, true) {
                    return self.err("a class may only have one constructor", start);
                }
                what.kind = if derived {
                    FuncKind::DerivedConstructor
                } else {
                    FuncKind::ClassConstructor
                };
            }
            let func = self.function(&what, false)?;
            if self.skip {
                return Ok(());
            }
            if is_constructor {
                body.constructor = Some(func);
            } else {
                let value = self.add(Node::Function(func), start);
                body.members.push(ClassMember {
                    kind,
                    is_static,
                    key: key.node,
                    is_private,
                    value,
                    decorators,
                });
            }
            return Ok(());
        }

        if key.atom == Atom::CONSTRUCTOR || is_static && key.atom == Atom::PROTOTYPE {
            return self.err("a field may not have this name", start);
        }
        let mut value = NodeId::NONE;
        if self.eat(T::Assign)? {
            let at = self.start();
            let func = self.function(&What::plain(FuncKind::FieldInit, at), true)?;
            value = self.add(Node::Function(func), at);
        }
        self.semicolon()?;
        if !self.skip {
            let kind = if accessor {
                MemberKind::Accessor
            } else {
                MemberKind::Field
            };
            body.members.push(ClassMember {
                kind,
                is_static,
                key: key.node,
                is_private,
                value,
                decorators,
            });
        }
        Ok(())
    }

    #[inline(never)]
    fn static_block(&mut self, body: &mut Body) -> R<()> {
        let start = self.start();
        let func = self.function(&What::plain(FuncKind::StaticBlock, start), true)?;
        if !self.skip {
            let value = self.add(Node::Function(func), start);
            body.members.push(ClassMember {
                kind: MemberKind::StaticBlock,
                is_static: true,
                key: NodeId::NONE,
                is_private: false,
                value,
                decorators: List::EMPTY,
            });
        }
        Ok(())
    }
}
