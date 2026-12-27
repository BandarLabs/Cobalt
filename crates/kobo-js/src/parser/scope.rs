//! Which name belongs to which declaration, worked out while parsing.
//!
//! A `var` or a function can be used before it is declared, so nothing can be
//! decided at the point of use. Instead every scope gathers the names used in
//! it, and when it ends they are matched against what it declared; those left
//! over are the enclosing scope's business.
//!
//! Three stacks hold this: the declarations of the open scopes, the uses of
//! the open scopes, and the scopes themselves with the place in the other two
//! where each begins. A table with one slot for each atom points at a name's
//! newest entry in both, so neither a use nor a declaration ever searches.

use super::{Parser, NO};
use crate::ast::{Decl, DeclKind, FuncId, FuncKind, Node, NodeId, Scope, ScopeId, ScopeKind};
use crate::atom::Atom;
use crate::lexer::R;

/// Assigned to, other than by its declaration.
pub(super) const ASSIGNED: u8 = 1;
/// Used from a function inside the one that owns the scope.
pub(super) const CAPTURED: u8 = 2;
/// A `var` on its way through a block to the function around it.
const PASSING: u8 = 4;
/// A function that is neither async nor a generator.
pub(super) const PLAIN: u8 = 16;
pub(super) const GETTER: u8 = 32;
pub(super) const SETTER: u8 = 64;
pub(super) const STATIC: u8 = 128;

/// One slot for each atom: where its newest declaration and use stand.
#[derive(Clone, Copy)]
pub(super) struct Name {
    pub decl: u32,
    pub used: u32,
}

impl Name {
    pub const UNKNOWN: Name = Name { decl: NO, used: NO };
}

#[derive(Clone, Copy)]
pub(super) struct PDecl {
    pub atom: Atom,
    /// The declaration this one hides.
    prev: u32,
    pub ready: u32,
    pos: u32,
    pub kind: DeclKind,
    pub flags: u8,
}

#[derive(Clone, Copy)]
pub(super) struct Use {
    pub atom: Atom,
    /// The entry before this one with the same atom, which is always in an
    /// outer scope's part of the stack (or left of an arrow function's head).
    pub prev: u32,
    pub pos: u32,
    pub flags: u8,
}

/// A function in a block that may also become a `var` (Annex B.3.2).
#[derive(Clone, Copy)]
pub(super) struct Hoist {
    atom: Atom,
    node: NodeId,
    pos: u32,
    /// Still in the block that declares it.
    fresh: bool,
}

pub(super) struct PScope {
    pub kind: ScopeKind,
    pub id: ScopeId,
    pub decls: u32,
    uses: u32,
    hoists: u32,
    functions: u32,
    floor: u32,
    has_eval: bool,
    pub eval_vars: bool,
}

impl PScope {
    /// An arrow function's scope opens after its head was read, so it takes
    /// over what the head did.
    pub fn inherit_eval(&mut self, any: bool, vars: bool) {
        self.has_eval |= any;
        self.eval_vars |= vars;
    }
}

pub(super) const SPECIAL: [Atom; 4] = [Atom::THIS, Atom::NEW_TARGET, Atom::HOME, Atom::ARGUMENTS];

fn is_lexical(kind: DeclKind) -> bool {
    matches!(
        kind,
        DeclKind::Let | DeclKind::Const | DeclKind::Class | DeclKind::Import
    )
}

impl Parser<'_> {
    #[inline]
    pub(super) fn slot(&mut self, atom: Atom) -> &mut Name {
        debug_assert!(
            !atom.is_none() && !atom.is_index(),
            "only names are declared or used"
        );
        let at = atom.0 as usize;
        if at >= self.s.names.len() {
            self.s
                .names
                .resize((at + 1).next_power_of_two(), Name::UNKNOWN);
        }
        &mut self.s.names[at]
    }

    /// Notes a use of a variable. One entry for each name and scope is enough.
    #[inline]
    pub(super) fn use_name(&mut self, atom: Atom, pos: u32) {
        let floor = self.floor;
        let new = self.s.uses.len() as u32;
        let slot = self.slot(atom);
        let prev = slot.used;
        if prev != NO && prev >= floor {
            return;
        }
        slot.used = new;
        self.s.uses.push(Use {
            atom,
            prev,
            pos,
            flags: 0,
        });
    }

    pub(super) fn flag_use(&mut self, atom: Atom, flags: u8) {
        let at = self.slot(atom).used;
        if let Some(entry) = self.s.uses.get_mut(at as usize) {
            entry.flags |= flags;
        }
    }

    /// Notes an assignment to the variable in `node`. In what may turn out to
    /// be an arrow function's parameters it is only written down, because
    /// `(a = 1) =>` assigns nothing.
    pub(super) fn note_write(&mut self, node: NodeId, atom: Atom) {
        if self.in_head {
            self.s.writes.push((node.0, atom));
        } else {
            self.flag_use(atom, ASSIGNED);
        }
    }

    pub(super) fn open_scope(&mut self, kind: ScopeKind) -> ScopeId {
        let id = if self.skip {
            ScopeId::NONE
        } else {
            let parent = self.s.scopes.last().map_or(ScopeId::NONE, |s| s.id);
            let id = ScopeId(self.ast.scopes.len() as u32);
            self.ast.scopes.push(Scope {
                kind,
                parent,
                decls: Vec::new(),
                functions: Vec::new(),
                has_eval: false,
                eval_vars: false,
            });
            id
        };
        self.s.scopes.push(PScope {
            kind,
            id,
            decls: self.s.decls.len() as u32,
            uses: self.s.uses.len() as u32,
            hoists: self.s.hoists.len() as u32,
            functions: self.s.functions.len() as u32,
            floor: self.floor,
            has_eval: false,
            eval_vars: false,
        });
        self.floor = self.s.uses.len() as u32;
        id
    }

    /// Opens an arrow function's scope around what was used since `uses`.
    pub(super) fn open_scope_from(&mut self, uses: u32) -> ScopeId {
        let id = self.open_scope(ScopeKind::Function);
        let scope = self.s.scopes.last_mut().expect("just opened");
        scope.uses = uses;
        self.floor = uses;
        id
    }

    pub(super) fn scope(&self) -> &PScope {
        self.s
            .scopes
            .last()
            .expect("a scope is always open while parsing")
    }

    /// Ends the innermost scope. With `seal`, what is left of its uses stays
    /// apart from the enclosing scope's, for [`Parser::finish_function`].
    pub(super) fn close_scope(&mut self, seal: bool) -> R<()> {
        let scope = self
            .s
            .scopes
            .pop()
            .expect("closed more scopes than were opened");
        let first = scope.decls as usize;
        let level = matches!(scope.kind, ScopeKind::Function | ScopeKind::Body);
        if self.s.hoists.len() > scope.hoists as usize {
            self.hoist_functions(&scope, level);
        }
        // An arrow function has no `this` or `arguments` of its own, and
        // `eval` code takes them from around it.
        let owns_special = scope.kind == ScopeKind::Function
            && !matches!(self.ctx.kind, FuncKind::Arrow | FuncKind::Eval);
        let mut wants_arguments = false;
        if level
            && !matches!(
                self.ctx.kind,
                FuncKind::Arrow | FuncKind::Eval | FuncKind::Script | FuncKind::Module
            )
        {
            // `var arguments` does not make a new variable: it is the special
            // one, and only a parameter, function or `let` takes its place.
            let at = self.slot(Atom::ARGUMENTS).decl;
            if at != NO && at >= scope.decls && self.s.decls[at as usize].kind == DeclKind::Var {
                if scope.kind == ScopeKind::Function {
                    self.s.decls[at as usize].kind = DeclKind::Special;
                    self.s.decls[at as usize].ready = 0;
                } else {
                    wants_arguments = true;
                }
            }
        }

        let floor = if seal { NO } else { scope.floor };
        let begin = scope.uses as usize;
        let end = self.s.uses.len();
        let mut kept = begin;
        for i in begin..end {
            let entry = self.s.uses[i];
            let name = self.s.names[entry.atom.0 as usize];
            let mut decl = name.decl;
            while decl != NO
                && decl >= scope.decls
                && self.s.decls[decl as usize].flags & PASSING != 0
            {
                decl = self.s.decls[decl as usize].prev;
            }
            if decl == NO || decl < scope.decls {
                decl = NO;
                if owns_special
                    && SPECIAL.contains(&entry.atom)
                    && !(entry.atom == Atom::ARGUMENTS
                        && matches!(self.ctx.kind, FuncKind::Script | FuncKind::Module))
                {
                    self.asks_home |= entry.atom == Atom::HOME;
                    decl = self.push_decl(entry.atom, DeclKind::Special, 0, 0, 0);
                }
            }
            if decl != NO {
                self.s.decls[decl as usize].flags |= entry.flags & (ASSIGNED | CAPTURED);
                if name.used != NO && name.used >= i as u32 {
                    self.s.names[entry.atom.0 as usize].used = entry.prev;
                }
                continue;
            }
            // Not ours. The slot points at this entry or a later one until
            // the name has been dealt with, and after that at an earlier one.
            if name.used < i as u32 {
                self.s.uses[name.used as usize].flags |= entry.flags;
                continue;
            }
            if entry.prev != NO && entry.prev >= floor {
                self.s.uses[entry.prev as usize].flags |= entry.flags;
                self.s.names[entry.atom.0 as usize].used = entry.prev;
                continue;
            }
            self.s.uses[kept] = entry;
            self.s.names[entry.atom.0 as usize].used = kept as u32;
            kept += 1;
        }
        self.s.uses.truncate(kept);
        self.floor = scope.floor;

        if scope.id != ScopeId::NONE {
            // What an `eval` will do to the names in its reach is not known.
            let all = if scope.has_eval {
                CAPTURED | ASSIGNED
            } else {
                0
            };
            let decls = self.s.decls[first..]
                .iter()
                .filter(|d| d.flags & PASSING == 0)
                .map(|d| Decl {
                    name: d.atom,
                    kind: d.kind,
                    captured: (d.flags | all) & CAPTURED != 0,
                    assigned: (d.flags | all) & ASSIGNED != 0,
                    ready: d.ready,
                })
                .collect();
            let out = &mut self.ast.scopes[scope.id.0 as usize];
            out.decls = decls;
            out.functions = self.s.functions[scope.functions as usize..].to_vec();
            out.has_eval = scope.has_eval;
            out.eval_vars = scope.eval_vars;
        }
        self.s.functions.truncate(scope.functions as usize);

        // Back to front, so that a name declared twice in one scope (a `var`
        // passing a `catch` parameter) uncovers what was there before both.
        debug_assert!(self.passing.is_empty());
        for i in (first..self.s.decls.len()).rev() {
            let d = self.s.decls[i];
            self.s.names[d.atom.0 as usize].decl = d.prev;
            if d.flags & PASSING != 0 {
                self.passing.push(d);
            }
        }
        self.s.decls.truncate(first);
        if !self.passing.is_empty() {
            let mut passing = std::mem::take(&mut self.passing);
            for d in passing.drain(..).rev() {
                self.declare_var(d.atom, d.pos, d.flags & ASSIGNED, d.ready)?;
            }
            self.passing = passing;
        }
        if wants_arguments {
            self.use_name(Atom::ARGUMENTS, 0);
        }
        Ok(())
    }

    /// Lets the functions declared in blocks move one scope outward, or makes
    /// them `var`s once they have reached the function. A name stops where a
    /// `var` in its place would have been an error.
    fn hoist_functions(&mut self, scope: &PScope, level: bool) {
        let first = scope.hoists as usize;
        let mut kept = first;
        for i in first..self.s.hoists.len() {
            let mut hoist = self.s.hoists[i];
            let at = self.slot(hoist.atom).decl;
            let here = if at != NO && at >= scope.decls {
                Some(self.s.decls[at as usize])
            } else {
                None
            };
            if hoist.fresh {
                hoist.fresh = false;
            } else if let Some(d) = here {
                let stops = match d.kind {
                    DeclKind::Var | DeclKind::CatchParam => false,
                    DeclKind::Function => !level,
                    _ => true,
                };
                if stops {
                    continue;
                }
            }
            if !level {
                self.s.hoists[kept] = hoist;
                kept += 1;
                continue;
            }
            if scope.kind == ScopeKind::Body {
                // The parameters stand one scope further out.
                let around = self.s.scopes.last().map_or(0, |s| s.decls);
                if here.is_none() && at != NO && at >= around {
                    continue;
                }
            }
            match here {
                None => {
                    self.push_decl(hoist.atom, DeclKind::Var, ASSIGNED, NO, hoist.pos);
                }
                Some(_) => self.s.decls[at as usize].flags |= ASSIGNED,
            }
            if !self.skip {
                if let Node::FunctionDecl { annex_b, .. } =
                    &mut self.ast.nodes[hoist.node.0 as usize]
                {
                    *annex_b = true;
                }
            }
        }
        self.s.hoists.truncate(kept);
    }

    pub(super) fn may_hoist(&mut self, atom: Atom, node: NodeId, pos: u32) {
        self.s.hoists.push(Hoist {
            atom,
            node,
            pos,
            fresh: true,
        });
    }

    pub(super) fn scope_function(&mut self, func: FuncId) {
        if !self.skip {
            self.s.functions.push(func);
        }
    }

    fn push_decl(&mut self, atom: Atom, kind: DeclKind, flags: u8, ready: u32, pos: u32) -> u32 {
        let at = self.s.decls.len() as u32;
        let slot = self.slot(atom);
        let prev = std::mem::replace(&mut slot.decl, at);
        self.s.decls.push(PDecl {
            atom,
            prev,
            ready,
            pos,
            kind,
            flags,
        });
        at
    }

    /// The innermost scope's own declaration of a name.
    pub(super) fn declared_here(&mut self, atom: Atom) -> Option<u32> {
        let first = self.scope().decls;
        let at = self.slot(atom).decl;
        (at != NO && at >= first).then_some(at)
    }

    #[cold]
    fn declared_twice(&mut self, atom: Atom, pos: u32) -> R<()> {
        let name = self.lex.atoms.text(atom);
        self.err(&format!("'{name}' has already been declared"), pos)
    }

    pub(super) fn declare_var(&mut self, atom: Atom, pos: u32, flags: u8, ready: u32) -> R<()> {
        let level = matches!(self.scope().kind, ScopeKind::Function | ScopeKind::Body);
        let mut flags = if level { flags } else { flags | PASSING };
        if self.ctx.loops > 0 {
            // Its initialiser runs again each time round, on the same variable.
            flags |= ASSIGNED;
        }
        let mut ready = ready;
        if let Some(at) = self.declared_here(atom) {
            let d = &mut self.s.decls[at as usize];
            let clash = match d.kind {
                // Annex B.3.4 lets a `var` repeat the parameter of a `catch`.
                DeclKind::Var | DeclKind::Param | DeclKind::CatchParam => false,
                DeclKind::Function => !level || self.ctx.kind == FuncKind::Module,
                _ => true,
            };
            if clash {
                return self.declared_twice(atom, pos);
            }
            if d.kind != DeclKind::CatchParam {
                d.flags |= flags | ASSIGNED;
                if d.ready == NO {
                    d.ready = 0;
                }
                return Ok(());
            }
            ready = 0;
        }
        self.push_decl(atom, DeclKind::Var, flags, ready, pos);
        Ok(())
    }

    /// Declares a name that belongs to the innermost scope and nowhere else.
    pub(super) fn declare(&mut self, atom: Atom, kind: DeclKind, flags: u8, pos: u32) -> R<()> {
        let level = matches!(self.scope().kind, ScopeKind::Function | ScopeKind::Body);
        if let Some(at) = self.declared_here(atom) {
            let strict = self.strict;
            let module = self.ctx.kind == FuncKind::Module;
            let d = &mut self.s.decls[at as usize];
            let allowed = kind == DeclKind::Function
                && if level {
                    !module
                        && matches!(d.kind, DeclKind::Var | DeclKind::Param | DeclKind::Function)
                } else {
                    // Annex B.3.3 lets a block hold two plain functions of one name.
                    !strict && d.kind == DeclKind::Function && flags & d.flags & PLAIN != 0
                };
            if !allowed {
                return self.declared_twice(atom, pos);
            }
            d.flags |= ASSIGNED;
            if d.kind == DeclKind::Var {
                d.kind = DeclKind::Function;
                d.ready = 0;
            }
            return Ok(());
        }
        // The scope just outside may forbid the name too: the body may not
        // declare a parameter again, nor a `catch` block its parameter.
        let n = self.s.scopes.len();
        if n >= 2 {
            let outer = &self.s.scopes[n - 2];
            let watched = match (outer.kind, self.scope().kind) {
                (ScopeKind::Function, ScopeKind::Body) => is_lexical(kind),
                (ScopeKind::Catch, ScopeKind::Block) => true,
                _ => false,
            };
            let first = outer.decls;
            let at = self.slot(atom).decl;
            if watched && at != NO && at >= first {
                return self.declared_twice(atom, pos);
            }
        }
        self.push_decl(
            atom,
            kind,
            flags,
            if kind == DeclKind::Import { NO } else { 0 },
            pos,
        );
        Ok(())
    }

    /// Declares `#name`. Only a getter and a setter may share one, and only if
    /// both or neither are static.
    pub(super) fn declare_private(&mut self, atom: Atom, flags: u8, pos: u32) -> R<()> {
        if let Some(at) = self.declared_here(atom) {
            let d = &mut self.s.decls[at as usize];
            let both = (d.flags | flags) & (GETTER | SETTER) == GETTER | SETTER;
            let one = |f: u8| f & (GETTER | SETTER) != GETTER | SETTER;
            let pair = both
                && one(d.flags)
                && one(flags)
                && (d.flags & flags) & (GETTER | SETTER) == 0
                && (d.flags ^ flags) & STATIC == 0;
            if !pair {
                return self.declared_twice(atom, pos);
            }
            d.flags |= flags;
            return Ok(());
        }
        self.push_decl(atom, DeclKind::Private, flags, 0, pos);
        Ok(())
    }

    /// Declarations made since there were `mark` of them count as initialised
    /// from here on.
    pub(super) fn set_ready(&mut self, mark: usize, at: u32) {
        for d in &mut self.s.decls[mark..] {
            if d.ready != NO {
                d.ready = at;
            }
        }
    }

    /// A direct `eval`: it may use any name in sight, so all of them have to
    /// be where it can find them.
    pub(super) fn direct_eval(&mut self, pos: u32) {
        self.fn_eval = true;
        self.eval_inside();
        self.use_name(Atom::THIS, pos);
        if self.ctx.new_target {
            self.use_name(Atom::ARGUMENTS, pos);
            self.use_name(Atom::NEW_TARGET, pos);
        }
        if self.ctx.super_prop {
            self.use_name(Atom::HOME, pos);
        }
        if !self.strict {
            let level = |s: &&mut PScope| matches!(s.kind, ScopeKind::Function | ScopeKind::Body);
            if let Some(scope) = self.s.scopes.iter_mut().rev().find(level) {
                scope.eval_vars = true;
            }
        }
    }

    /// The part of the above that also holds for an `eval` in a function
    /// nested in this one.
    pub(super) fn eval_inside(&mut self) {
        self.inner_eval = true;
        for scope in &mut self.s.scopes {
            scope.has_eval = true;
        }
    }
}
