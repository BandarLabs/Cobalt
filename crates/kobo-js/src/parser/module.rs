//! `import` and `export`.

use super::scope::CAPTURED;
use super::stmt::Place;
use super::Parser;
use crate::ast::{
    DeclKind, ExportEntry, ImportEntry, List, ModuleRequest, Node, NodeId, Phase, VarKind,
};
use crate::atom::{Atom, View};
use crate::lexer::{Token, R, T};

impl Parser<'_> {
    pub(super) fn module_body(&mut self) -> R<List> {
        let mark = self.s.stack.len();
        // Exported local names and where they were exported.
        let mut locals = Vec::new();
        self.directives(None)?;
        while self.kind() != T::Eof {
            let node = match self.kind() {
                T::Import if !matches!(self.lex.peek()?.kind, T::LParen | T::Dot) => {
                    self.import()?;
                    None
                }
                T::Export => self.export(&mut locals)?,
                T::At => {
                    self.early_decorators = self.decorators()?;
                    match self.kind() {
                        T::Export => self.export(&mut locals)?,
                        T::Class => Some(self.statement(Place::List)?),
                        _ => return self.unexpected(),
                    }
                }
                _ => Some(self.statement(Place::List)?),
            };
            if let Some(node) = node {
                self.s.stack.push(node.0);
            }
        }
        self.settle_exports(&locals)?;
        Ok(self.list(mark))
    }

    /// Checks the exports as a whole, now that everything is declared.
    fn settle_exports(&mut self, locals: &[(Atom, u32)]) -> R<()> {
        for &(local, at) in locals {
            let Some(decl) = self.declared_here(local) else {
                let name = self.lex.atoms.text(local);
                return self.err(&format!("'{name}' is exported but not declared"), at);
            };
            // Another module sees the variable itself, not its value.
            self.s.decls[decl as usize].flags |= CAPTURED;
        }
        let module = &mut self.ast.module;
        for entry in &mut module.exports {
            // Exporting what was imported means passing it through.
            if let ExportEntry::Local { name, local } = *entry {
                if let Some(import) = module
                    .imports
                    .iter()
                    .find(|i| i.local == local && !i.name.is_none())
                {
                    *entry = ExportEntry::Indirect {
                        name,
                        request: import.request,
                        from: import.name,
                    };
                }
            }
        }
        Ok(())
    }

    fn import(&mut self) -> R<()> {
        self.next()?;
        if self.kind() == T::Str {
            self.request(Phase::Whole)?;
            return self.semicolon();
        }
        let first = self.ast.module.imports.len();
        let mut more = true;
        let mut phase = Phase::Whole;
        if self.is_word(Atom::DEFER) && self.lex.peek()?.kind == T::Star {
            phase = Phase::Defer;
            self.next()?;
        }
        if self.is_word(Atom::SOURCE) && self.lex.peek()?.kind == T::Name {
            // `source` is a name of its own in `import source from "x"`, and
            // in `import source from from "x"` it is not.
            let word = self.lex.tok;
            self.next()?;
            let named = self.is_word(Atom::FROM) && self.lex.peek()?.kind != T::Name;
            let local = if named {
                self.check_binding(word.atom, word.start)?;
                self.declare(word.atom, DeclKind::Import, 0, word.start)?;
                word.atom
            } else {
                phase = Phase::Source;
                self.import_binding()?
            };
            self.ast.module.imports.push(ImportEntry {
                request: 0,
                name: if named { Atom::DEFAULT } else { Atom::NONE },
                local,
            });
            more = false;
        } else if self.kind() == T::Name {
            let local = self.import_binding()?;
            self.ast.module.imports.push(ImportEntry {
                request: 0,
                name: Atom::DEFAULT,
                local,
            });
            more = self.eat(T::Comma)?;
        }
        if more && self.eat(T::Star)? {
            self.word(Atom::AS)?;
            let local = self.import_binding()?;
            self.ast.module.imports.push(ImportEntry {
                request: 0,
                name: Atom::NONE,
                local,
            });
        } else if more {
            self.expect(T::LBrace)?;
            while self.kind() != T::RBrace {
                let token = self.lex.tok;
                let name = self.module_name()?;
                let local = if self.is_word(Atom::AS) {
                    self.next()?;
                    self.import_binding()?
                } else {
                    if token.kind != T::Name {
                        return self.unexpected();
                    }
                    self.check_binding(token.atom, token.start)?;
                    self.declare(token.atom, DeclKind::Import, 0, token.start)?;
                    token.atom
                };
                self.ast.module.imports.push(ImportEntry {
                    request: 0,
                    name,
                    local,
                });
                if self.kind() != T::RBrace {
                    self.expect(T::Comma)?;
                }
            }
            self.next()?;
        }
        self.word(Atom::FROM)?;
        let request = self.request(phase)?;
        for entry in &mut self.ast.module.imports[first..] {
            entry.request = request;
        }
        self.semicolon()
    }

    fn import_binding(&mut self) -> R<Atom> {
        let (atom, at) = self.binding_name()?;
        self.declare(atom, DeclKind::Import, 0, at)?;
        Ok(atom)
    }

    fn word(&mut self, atom: Atom) -> R<()> {
        if !self.is_word(atom) {
            return self.unexpected();
        }
        self.next()
    }

    /// A name as another module sees it: any word, or a string that is whole
    /// Unicode text.
    fn module_name(&mut self) -> R<Atom> {
        let tok = self.lex.tok;
        if tok.kind == T::Str {
            if let Some(View::Wide(units)) =
                (!tok.atom.is_index()).then(|| self.lex.atoms.string(tok.atom).view())
            {
                if char::decode_utf16(units.iter().copied()).any(|c| c.is_err()) {
                    return self.err("this name is not well-formed Unicode", tok.start);
                }
            }
        } else if !super::expr::is_name_like(tok.kind) {
            return self.unexpected();
        }
        self.next()?;
        Ok(tok.atom)
    }

    /// `"specifier" with { key: "value" }`. Returns the number of the request.
    fn request(&mut self, phase: Phase) -> R<u32> {
        let specifier = self.lex.tok.atom;
        self.expect(T::Str)?;
        let mut attributes: Vec<(Atom, Atom)> = Vec::new();
        if self.eat(T::With)? {
            self.expect(T::LBrace)?;
            while self.kind() != T::RBrace {
                let key = self.lex.tok;
                if key.kind != T::Str && !super::expr::is_name_like(key.kind) {
                    return self.unexpected();
                }
                if attributes.iter().any(|a| a.0 == key.atom) {
                    return self.err("this attribute is given twice", key.start);
                }
                self.next()?;
                self.expect(T::Colon)?;
                let value = self.lex.tok.atom;
                self.expect(T::Str)?;
                attributes.push((key.atom, value));
                if self.kind() != T::RBrace {
                    self.expect(T::Comma)?;
                }
            }
            self.next()?;
        }
        let requests = &mut self.ast.module.requests;
        let same = |r: &ModuleRequest| {
            r.specifier == specifier
                && r.phase == phase
                && r.attributes.len() == attributes.len()
                && attributes.iter().all(|a| r.attributes.contains(a))
        };
        if let Some(at) = requests.iter().position(same) {
            return Ok(at as u32);
        }
        requests.push(ModuleRequest {
            phase,
            specifier,
            attributes,
        });
        Ok(requests.len() as u32 - 1)
    }

    fn add_export(&mut self, entry: ExportEntry, at: u32) -> R<()> {
        let name_of = |e: &ExportEntry| match *e {
            ExportEntry::Local { name, .. } | ExportEntry::Indirect { name, .. } => Some(name),
            ExportEntry::Star { .. } => None,
        };
        if let Some(name) = name_of(&entry) {
            // Bundles may export thousands of names; a list to search would
            // take the square of that.
            if !self.exported.insert(name) {
                let name = self.lex.atoms.text(name);
                return self.err(&format!("'{name}' is exported twice"), at);
            }
        }
        self.ast.module.exports.push(entry);
        Ok(())
    }

    fn export(&mut self, locals: &mut Vec<(Atom, u32)>) -> R<Option<NodeId>> {
        let start = self.start();
        self.next()?;
        let first = self.s.decls.len();
        let is_early = self.early_decorators != List::EMPTY;
        if is_early && !matches!(self.kind(), T::Class | T::Default) {
            return self.unexpected();
        }
        let node = match self.kind() {
            T::Star => {
                self.next()?;
                let mut name = None;
                if self.is_word(Atom::AS) {
                    self.next()?;
                    name = Some(self.module_name()?);
                }
                self.word(Atom::FROM)?;
                let request = self.request(Phase::Whole)?;
                self.semicolon()?;
                let entry = match name {
                    Some(name) => ExportEntry::Indirect {
                        name,
                        request,
                        from: Atom::NONE,
                    },
                    None => ExportEntry::Star { request },
                };
                self.add_export(entry, start)?;
                return Ok(None);
            }
            T::LBrace => {
                self.export_list(locals, Phase::Whole)?;
                return Ok(None);
            }
            T::Name if self.is_word(Atom::DEFER) => {
                self.next()?;
                if self.kind() != T::LBrace {
                    return self.unexpected();
                }
                self.export_list(locals, Phase::WhenNamed)?;
                return Ok(None);
            }
            T::Default => {
                self.next()?;
                return self.export_default(start, locals).map(Some);
            }
            T::Var => {
                self.next()?;
                // The declared names are read off the tree: a repeated `var`
                // declares nothing new.
                let node = self.declaration(VarKind::Var, start)?;
                self.semicolon()?;
                node
            }
            T::Const => {
                self.next()?;
                let node = self.declaration(VarKind::Const, start)?;
                self.semicolon()?;
                node
            }
            T::Function => self.function_declaration(false, false)?,
            T::Class | T::At => self.class_declaration(false)?,
            T::Name if self.is_word(Atom::LET) => {
                self.next()?;
                let node = self.declaration(VarKind::Let, start)?;
                self.semicolon()?;
                node
            }
            T::Name if self.is_word(Atom::ASYNC) => {
                let next = self.lex.peek()?;
                if next.kind != T::Function || next.nl {
                    return self.unexpected();
                }
                self.function_declaration(false, false)?
            }
            _ => return self.unexpected(),
        };
        let mut names = Vec::new();
        if let Node::VarDecl { decls, .. } = self.node(node) {
            for at in 0..self.ast.len(decls) {
                if let Node::Declarator { target, .. } = self.node(self.ast.item(decls, at)) {
                    self.names_in(target, &mut names);
                }
            }
        } else {
            names.extend(self.s.decls[first..].iter().map(|d| d.atom));
        }
        for name in names {
            self.add_export(ExportEntry::Local { name, local: name }, start)?;
            locals.push((name, start));
        }
        Ok(Some(node))
    }

    /// The names a pattern binds.
    fn names_in(&self, target: NodeId, out: &mut Vec<Atom>) {
        match self.node(target) {
            Node::Ident(atom) => out.push(atom),
            Node::ArrayPattern(list) | Node::ObjectPattern(list) => {
                for item in self.ast.items(list) {
                    self.names_in(item, out);
                }
            }
            Node::PatProp { value: inner, .. }
            | Node::AssignPattern { target: inner, .. }
            | Node::Rest(inner) => {
                self.names_in(inner, out);
            }
            _ => {}
        }
    }

    fn export_default(&mut self, start: u32, locals: &mut Vec<(Atom, u32)>) -> R<NodeId> {
        let is_async = self.is_word(Atom::ASYNC)
            && matches!(self.lex.peek()?, t if t.kind == T::Function && !t.nl);
        let first = self.s.decls.len();
        if self.early_decorators != List::EMPTY && self.kind() != T::Class {
            return self.unexpected();
        }
        let node = if is_async || self.kind() == T::Function {
            self.function_declaration(false, true)?
        } else if matches!(self.kind(), T::Class | T::At) {
            self.class_declaration(true)?
        } else {
            let value = self.assign(true)?;
            self.semicolon()?;
            self.declare(Atom::STAR_DEFAULT, DeclKind::Const, 0, start)?;
            self.set_ready(first, self.lex.prev_end);
            self.add(Node::ExportDefault(value), start)
        };
        let local = self.s.decls[first].atom;
        self.add_export(
            ExportEntry::Local {
                name: Atom::DEFAULT,
                local,
            },
            start,
        )?;
        locals.push((local, start));
        Ok(node)
    }

    fn export_list(&mut self, locals: &mut Vec<(Atom, u32)>, phase: Phase) -> R<()> {
        self.next()?;
        let mut items: Vec<(Token, Atom)> = Vec::new();
        while self.kind() != T::RBrace {
            let local = self.lex.tok;
            let mut name = self.module_name()?;
            if self.is_word(Atom::AS) {
                self.next()?;
                name = self.module_name()?;
            }
            items.push((local, name));
            if self.kind() != T::RBrace {
                self.expect(T::Comma)?;
            }
        }
        self.next()?;
        if self.is_word(Atom::FROM) {
            self.next()?;
            let request = self.request(phase)?;
            for (from, name) in items {
                self.add_export(
                    ExportEntry::Indirect {
                        name,
                        request,
                        from: from.atom,
                    },
                    from.start,
                )?;
            }
        } else if phase != Phase::Whole {
            return self.unexpected();
        } else {
            for (local, name) in items {
                if local.kind != T::Name {
                    return self.err(
                        "only a variable of this module can be exported here",
                        local.start,
                    );
                }
                self.check_name(local.atom, local.start)?;
                self.add_export(
                    ExportEntry::Local {
                        name,
                        local: local.atom,
                    },
                    local.start,
                )?;
                locals.push((local.atom, local.start));
            }
        }
        self.semicolon()
    }
}
