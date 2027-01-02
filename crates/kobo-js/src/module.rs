//! Modules: finding them, tying imports to exports, and running them in
//! order, with `await` at the top level.
//!
//! A module's variables live in one scope. An import takes two slots there:
//! the exporting module's scope and the slot in it. Reading an import looks
//! through to that slot, so both sides see the same variable. A whole
//! namespace imported under a name is stored in the first slot directly.

mod late;

use crate::ast::{DeclKind, ExportEntry, ModuleInfo, Phase};
use crate::atom::{sym, Atom};
use crate::code::{FuncTemplate, StaticKind};
use crate::compiler::{Compiler, ModuleCode};
use crate::data::{Kind, NamespaceData};
use crate::heap::{flag, Marker};
use crate::parser::{self, Goal};
use crate::realm::RealmId;
use crate::value::{Env, Obj, Res, Throw, Value};
use crate::vm::{Call, Import, Job, Loaded, ModuleKind, Script, Vm};
use std::rc::Rc;

#[derive(Clone, Copy, PartialEq, Eq, Debug, PartialOrd)]
enum Status {
    New,
    Linked,
    Evaluating,
    /// Its own code or something it needs is waiting.
    EvaluatingAsync,
    Evaluated,
}

/// A module the engine knows, for hosts that put graphs together themselves.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct ModuleId(u32);

pub(crate) struct Module {
    name: String,
    kind: ModuleKind,
    status: Status,
    info: Rc<ModuleInfo>,
    code: Option<Rc<ModuleCode>>,
    /// The modules `info.requests` stand for, once found.
    requests: Vec<Option<u32>>,
    env: Env,
    namespace: Obj,
    /// What `import defer * as` gives.
    deferred: Obj,
    meta: Obj,
    error: Option<Value>,
    /// Marks of the walk that runs a graph, as the language describes it.
    index: u32,
    lowest: u32,
    root: u32,
    /// Its place in the order in which waiting modules may go on.
    turn: Option<u32>,
    pending: u32,
    parents: Vec<u32>,
    /// What `Evaluate` gave for this module.
    promise: Obj,
    pub(crate) realm: RealmId,
}
impl Module {
    /// Lets go of a module whose realm is gone. Its number is not used again.
    pub(crate) fn forget(&mut self) {
        *self = Module::new(String::new(), ModuleKind::Text, FuncTemplate::GONE);
    }
    fn new(name: String, kind: ModuleKind, realm: RealmId) -> Module {
        Module {
            name,
            kind,
            status: Status::New,
            info: Rc::default(),
            code: None,
            requests: Vec::new(),
            env: Env::NONE,
            namespace: Obj::NONE,
            deferred: Obj::NONE,
            meta: Obj::NONE,
            error: None,
            index: 0,
            lowest: 0,
            root: 0,
            turn: None,
            pending: 0,
            parents: Vec::new(),
            promise: Obj::NONE,
            realm,
        }
    }
    pub(crate) fn trace(&self, m: &mut Marker) {
        m.env(self.env);
        m.object(self.namespace);
        m.object(self.deferred);
        m.object(self.meta);
        m.object(self.promise);
        if let Some(v) = self.error {
            m.value(v);
        }
    }
    fn slot(&self, name: Atom) -> Option<(u32, DeclKind)> {
        match &self.code.as_ref()?.names.kind {
            StaticKind::Slots(s) => s.find(name).map(|v| (v.slot, v.kind)),
            _ => None,
        }
    }
}

/// What an exported name leads to.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Found {
    /// A module and the slot in its scope.
    Slot(u32, u32),
    /// Another module as a whole, in the phase it was imported in.
    Whole(u32, Phase),
}
/// A module and a phase in one number, and back.
fn pack(m: u32, phase: Phase) -> u32 {
    m << 2 | phase as u32
}
fn unpack(n: u32) -> (u32, Phase) {
    let phase = match n & 3 {
        0 => Phase::Whole,
        1 => Phase::Defer,
        _ => Phase::Source,
    };
    (n >> 2, phase)
}
enum Search {
    Found(Found),
    Missing,
    Ambiguous,
}

struct Walk {
    index: u32,
    stack: Vec<u32>,
    /// The way from the first module to the one that is looked at.
    path: Vec<Step>,
}
/// A module on that way, what it needs first and how much of that is done.
struct Step {
    m: u32,
    needed: Vec<u32>,
    next: usize,
    /// Whether the next one was begun.
    begun: bool,
}
/// A module that was put aside in the body of one that it needs or in its own,
/// see [`Vm::take_module_run`].
pub struct ModuleRun {
    m: u32,
    walk: Walk,
    import: Option<(Obj, Phase)>,
}
impl ModuleRun {
    /// What whoever keeps it has to show the collector.
    pub fn kept(&self) -> Value {
        self.import.map_or(Value::UNDEFINED, |i| i.0.into())
    }
}

impl Vm {
    /// Runs a module with everything it imports. Gives a promise for the end
    /// of it; fails at once when some text cannot be read or an import cannot
    /// be found.
    pub fn eval_module(&mut self, text: &str, name: &str) -> Result<Value, Throw> {
        let m = self.parse_module(Script::new(text, name))?.0;
        self.load_graph(m, false)?;
        self.link(m, false)?;
        let p = self.evaluate(m)?;
        Ok(self.root(p.into()))
    }

    fn module(&mut self, m: u32) -> &mut Module {
        &mut self.modules[m as usize]
    }

    // ---- For a host that fetches modules itself ----

    /// Reads a module's text. Nothing is looked for and nothing runs.
    pub fn parse_module(&mut self, script: Script) -> Res<ModuleId> {
        let id = self.modules.len() as u32;
        let name = script.base.unwrap_or(script.name);
        let mut module = Module::new(name.into(), ModuleKind::JavaScript, self.realm());
        let source = Rc::new(script.source(Some(id)));
        self.will_pack(&source);
        let mut ast = match parser::parse(&source.text.whole(), Goal::Module, &mut self.heap.atoms)
        {
            Ok(ast) => ast,
            Err(e) => return Err(self.syntax_throw(&e, &source)),
        };
        let Ok(code) = Compiler::module(self, &ast, source) else {
            return Err(self.too_big());
        };
        module.code = Some(Rc::new(code));
        module.requests = vec![None; ast.module.requests.len()];
        module.info = Rc::new(std::mem::take(&mut ast.module));
        let mut requests = module.info.requests.iter();
        self.late_exports |= requests.any(|r| r.phase == Phase::WhenNamed);
        self.modules.push(module);
        Ok(ModuleId(id))
    }
    /// A module that is nothing but a value, exported as `default`.
    pub fn value_module(&mut self, name: &str, v: Value) -> ModuleId {
        let mut module = Module::new(name.into(), ModuleKind::Json, self.realm());
        self.root(v);
        module.env = self.heap.scope(Env::NONE, 1);
        self.heap.env_mut(module.env).set(0, v);
        module.status = Status::Linked;
        self.modules.push(module);
        ModuleId(self.modules.len() as u32 - 1)
    }
    /// The value of a JSON text, for [`Vm::value_module`].
    pub fn parse_json(&mut self, text: &str) -> Res<Value> {
        let text = self.new_str(text);
        self.root(text);
        match text.as_string() {
            Some(s) => crate::builtins::json::parse(self, s),
            None => Ok(Value::UNDEFINED),
        }
    }
    /// What a module imports: specifiers and import attributes.
    pub fn module_requests(&self, m: ModuleId) -> Vec<(String, Vec<(String, String)>)> {
        let text = |a: Atom| self.heap.atoms.text(a);
        self.modules[m.0 as usize]
            .info
            .requests
            .iter()
            .map(|r| {
                let attributes = r.attributes.iter().map(|&(k, v)| (text(k), text(v)));
                (text(r.specifier), attributes.collect())
            })
            .collect()
    }
    /// Says which module the `i`th request of `m` is for.
    pub fn set_request(&mut self, m: ModuleId, i: usize, to: ModuleId) {
        self.module(m.0).requests[i] = Some(to.0);
    }
    /// Ties imports to exports. Every request below `m` must have been
    /// answered with [`Vm::set_request`].
    pub fn link_module(&mut self, m: ModuleId) -> Res<()> {
        self.in_realm(self.modules[m.0 as usize].realm, |vm| vm.link(m.0, true))
    }
    /// Runs a linked module with what it needs. The promise is the same every
    /// time.
    pub fn run_module(&mut self, m: ModuleId) -> Res<Obj> {
        let p = self.in_realm(self.modules[m.0 as usize].realm, |vm| vm.evaluate(m.0))?;
        self.root(p.into());
        Ok(p)
    }
    /// What is left to do for the module whose script was put aside just now,
    /// if [`Vm::run_module`] or [`Vm::finish_import`] was at it.
    pub fn take_module_run(&mut self) -> Option<ModuleRun> {
        self.module_run.take()
    }
    /// Goes on with it when that script is over, with what it gave. Gives the
    /// promise as [`Vm::run_module`] does, and may be put aside once more.
    pub fn go_on_module(&mut self, run: ModuleRun, done: Res<Value>) -> Res<Obj> {
        let realm = self.modules[run.m as usize].realm;
        let p = self.in_realm(realm, |vm| {
            let r = vm.walk_on(run.m, run.walk, Some(done));
            if let Some(again) = &mut vm.module_run {
                again.import = run.import;
            }
            r
        })?;
        self.root(p.into());
        if let Some((to, phase)) = run.import {
            self.in_realm(self.realm_of(to), |vm| {
                vm.follow(vec![to.into(), packed(run.m, phase), p.into()]);
            });
        }
        Ok(p)
    }
    /// Answers an [`Import`]: links the module, runs it and settles the
    /// promise with its namespace, or rejects it.
    pub fn finish_import(&mut self, promise: Obj, phase: Phase, found: Res<ModuleId>) -> Res<()> {
        self.root(promise.into());
        self.in_realm(self.realm_of(promise), |vm| {
            let found = found.map(|m| m.0);
            vm.settle_import(promise, phase, found)
        })
    }

    // ---- Finding ----

    fn add_module(&mut self, loaded: Loaded) -> Res<u32> {
        let m = match loaded.kind {
            ModuleKind::JavaScript => {
                self.parse_module(Script::new(loaded.source, &loaded.name))?
            }
            ModuleKind::Json => {
                let v = self.parse_json(&loaded.source)?;
                self.value_module(&loaded.name, v)
            }
            ModuleKind::Text => {
                let v = self.new_str(&loaded.source);
                self.value_module(&loaded.name, v)
            }
            ModuleKind::Bytes => {
                let v = self.new_fixed_bytes(loaded.bytes);
                self.value_module(&loaded.name, v.into())
            }
            ModuleKind::Source => {
                let v = self.new_module_source();
                let m = self.value_module(&loaded.name, v.into());
                let class = self.new_str(&loaded.source);
                let env = self.heap.scope(Env::NONE, 2);
                self.heap.env_mut(env).set(0, v.into());
                self.heap.env_mut(env).set(1, class);
                self.module(m.0).env = env;
                m
            }
        };
        self.module(m.0).kind = loaded.kind;
        Ok(m.0)
    }
    fn load(&mut self, referrer: &str, specifier: Atom, attributes: &[(Atom, Atom)]) -> Res<u32> {
        let mut kind = None;
        for &(key, value) in attributes {
            let (key, value) = (self.heap.atoms.text(key), self.heap.atoms.text(value));
            if key != "type" {
                return Err(
                    self.syntax_error(&format!("Import attribute '{key}' is not supported"))
                );
            }
            kind = Some(value);
        }
        let specifier = self.heap.atoms.text(specifier);
        let Some(mut loader) = self.loader.take() else {
            return Err(self.type_error(&format!(
                "Cannot load module '{specifier}': this program has no way to"
            )));
        };
        let answer = loader(referrer, &specifier, kind.as_deref());
        self.loader = Some(loader);
        let loaded = match answer {
            Ok(l) => l,
            Err(why) => {
                return Err(self.type_error(&format!("Cannot load module '{specifier}': {why}")))
            }
        };
        let realm = self.realm();
        if let Some(at) = self
            .modules
            .iter()
            .position(|m| m.name == loaded.name && m.kind == loaded.kind && m.realm == realm)
        {
            return Ok(at as u32);
        }
        self.add_module(loaded)
    }
    /// Finds the module behind a request.
    fn look_for(&mut self, m: u32, request: usize) -> Res<u32> {
        let (info, name) = (Rc::clone(&self.module(m).info), self.module(m).name.clone());
        let r = &info.requests[request];
        let to = self.load(&name, r.specifier, &r.attributes)?;
        self.module(m).requests[request] = Some(to);
        Ok(to)
    }
    /// Finds everything a module needs. `all` when who asks takes all of its
    /// names.
    fn load_graph(&mut self, from: u32, all: bool) -> Res<()> {
        let mut seen = vec![from];
        let mut at = 0;
        while at < seen.len() {
            let m = seen[at];
            at += 1;
            let info = Rc::clone(&self.module(m).info);
            for (i, r) in info.requests.iter().enumerate() {
                if r.phase == Phase::WhenNamed {
                    continue;
                }
                let to = match self.module(m).requests[i] {
                    Some(to) => to,
                    None => self.look_for(m, i)?,
                };
                if r.phase != Phase::Source && !seen.contains(&to) {
                    seen.push(to);
                }
            }
        }
        if self.late_exports {
            self.late_graph(from, all, true)?;
        }
        Ok(())
    }
    fn request(&mut self, m: u32, i: u32) -> u32 {
        self.module(m).requests[i as usize].unwrap_or(m)
    }
    /// What an import of a whole module stands for.
    fn whole(&mut self, m: u32, i: u32) -> Found {
        let phase = self.module(m).info.requests[i as usize].phase;
        Found::Whole(self.request(m, i), phase)
    }

    // ---- Linking ----

    /// `ResolveExport`
    fn find_export(&mut self, m: u32, name: Atom, seen: &mut Vec<(u32, Atom)>) -> Search {
        if seen.contains(&(m, name)) {
            return Search::Missing;
        }
        seen.push((m, name));
        if self.module(m).kind != ModuleKind::JavaScript {
            let empty = self.module(m).kind == ModuleKind::Source;
            return if name == Atom::DEFAULT && !empty {
                Search::Found(Found::Slot(m, 0))
            } else {
                Search::Missing
            };
        }
        let info = Rc::clone(&self.module(m).info);
        for e in &info.exports {
            match *e {
                ExportEntry::Local { name: n, local } if n == name => {
                    let Some((slot, kind)) = self.module(m).slot(local) else {
                        return Search::Missing;
                    };
                    if kind == DeclKind::Import {
                        if let Some(i) = info.imports.iter().find(|i| i.local == local) {
                            let to = self.request(m, i.request);
                            if i.name.is_none() {
                                return Search::Found(self.whole(m, i.request));
                            }
                            return self.find_export(to, i.name, seen);
                        }
                    }
                    return Search::Found(Found::Slot(m, slot));
                }
                ExportEntry::Indirect {
                    name: n,
                    request,
                    from,
                } if n == name => {
                    let Some(to) = self.answered(m, request) else {
                        return Search::Missing;
                    };
                    if from.is_none() {
                        return Search::Found(self.whole(m, request));
                    }
                    return self.find_export(to, from, seen);
                }
                _ => {}
            }
        }
        if name == Atom::DEFAULT {
            return Search::Missing;
        }
        let mut found = None;
        for e in &info.exports {
            let ExportEntry::Star { request } = *e else {
                continue;
            };
            let to = self.request(m, request);
            match self.find_export(to, name, seen) {
                Search::Ambiguous => return Search::Ambiguous,
                Search::Missing => {}
                Search::Found(f) => match found {
                    None => found = Some(f),
                    Some(g) if g != f => return Search::Ambiguous,
                    Some(_) => {}
                },
            }
        }
        found.map_or(Search::Missing, Search::Found)
    }
    fn must_find(&mut self, m: u32, name: Atom) -> Res<Found> {
        let why = match self.find_export(m, name, &mut Vec::new()) {
            Search::Found(f) => return Ok(f),
            Search::Missing => "does not provide",
            Search::Ambiguous => "provides more than one",
        };
        let name = self.key_text(name);
        let from = self.module(m).name.clone();
        Err(self.syntax_error(&format!("The module '{from}' {why} export named '{name}'")))
    }

    fn link(&mut self, from: u32, all: bool) -> Res<()> {
        // Every module not linked yet, those imported before the importer.
        let mut order = Vec::new();
        let mut seen = vec![from];
        let mut walk = vec![(from, 0)];
        if self.late_exports {
            // Modules that are linked already may have led to others by now.
            seen = self.late_graph(from, all, false)?;
            walk = seen.iter().rev().map(|&m| (m, 0)).collect();
        }
        while let Some((m, i)) = walk.pop() {
            if self.module(m).status != Status::New {
                continue;
            }
            if i < self.module(m).requests.len() {
                walk.push((m, i + 1));
                let phase = self.module(m).info.requests[i].phase;
                if matches!(phase, Phase::Source | Phase::WhenNamed) {
                    continue;
                }
                let to = self.request(m, i as u32);
                if !seen.contains(&to) {
                    seen.push(to);
                    walk.push((to, 0));
                }
            } else {
                order.push(m);
            }
        }
        let mut bound = Vec::with_capacity(order.len());
        for &m in &order {
            let info = Rc::clone(&self.module(m).info);
            for e in &info.exports {
                if let ExportEntry::Indirect { request, from, .. } = *e {
                    let late = info.requests[request as usize].phase == Phase::WhenNamed;
                    if !from.is_none() && !late {
                        let to = self.request(m, request);
                        self.must_find(to, from)?;
                    }
                }
            }
            let mut found = Vec::with_capacity(info.imports.len());
            for i in &info.imports {
                let to = self.request(m, i.request);
                found.push(if i.name.is_none() {
                    self.whole(m, i.request)
                } else {
                    self.must_find(to, i.name)?
                });
            }
            bound.push(found);
        }
        for &m in &order {
            let size = self.module(m).code.as_ref().map_or(0, |c| c.size);
            let env = self.heap.scope(Env::NONE, size as usize);
            self.module(m).env = env;
        }
        for (&m, found) in order.iter().zip(bound) {
            let info = Rc::clone(&self.module(m).info);
            let env = self.module(m).env;
            for (i, f) in info.imports.iter().zip(found) {
                let Some((slot, _)) = self.module(m).slot(i.local) else {
                    continue;
                };
                match f {
                    Found::Whole(to, phase) => {
                        let v = self.module_as(pack(to, phase))?;
                        self.heap.env_mut(env).set(slot, v);
                    }
                    Found::Slot(to, at) => {
                        let target = self.module(to).env;
                        self.heap.env_mut(env).set(slot, Value::env(target));
                        self.heap.env_mut(env).set(slot + 1, Value::int(at as i32));
                    }
                }
            }
            let Some(code) = self.module(m).code.clone() else {
                continue;
            };
            for &slot in &code.vars {
                self.heap.env_mut(env).set(slot, Value::UNDEFINED);
            }
            for &(func, slot) in &code.functions {
                let f = self.make_closure(func, env);
                self.heap.env_mut(env).set(slot, f.into());
            }
            self.module(m).status = Status::Linked;
        }
        Ok(())
    }

    fn export_names(&mut self, m: u32, names: &mut Vec<Atom>, seen: &mut Vec<u32>) {
        if seen.contains(&m) {
            return;
        }
        seen.push(m);
        if self.module(m).kind != ModuleKind::JavaScript {
            if self.module(m).kind != ModuleKind::Source {
                names.push(Atom::DEFAULT);
            }
            return;
        }
        let info = Rc::clone(&self.module(m).info);
        for e in &info.exports {
            match *e {
                ExportEntry::Local { name, .. } | ExportEntry::Indirect { name, .. } => {
                    names.push(name)
                }
                ExportEntry::Star { request } => {
                    let to = self.request(m, request);
                    let mut more = Vec::new();
                    self.export_names(to, &mut more, seen);
                    names.extend(more.into_iter().filter(|&n| n != Atom::DEFAULT));
                }
            }
        }
    }
    /// What importing a whole module gives, by its number and phase.
    pub(crate) fn module_as(&mut self, packed: u32) -> Res<Value> {
        let (m, phase) = unpack(packed);
        match phase {
            Phase::Source => self.source_of(m),
            _ => self
                .module_namespace(m, phase == Phase::Defer)
                .map(Value::object),
        }
    }
    /// The object `import * as` gives, or `import defer * as`.
    fn module_namespace(&mut self, m: u32, deferred: bool) -> Res<Obj> {
        let known = self.module(m);
        let known = if deferred {
            known.deferred
        } else {
            known.namespace
        };
        if !known.is_none() {
            return Ok(known);
        }
        let mut names = Vec::new();
        self.export_names(m, &mut names, &mut Vec::new());
        // A deferred namespace may be what a promise gives, and must not be
        // taken for one itself.
        names.retain(|&n| !deferred || n != Atom::THEN);
        let mut keyed: Vec<(Vec<u16>, Atom)> = names
            .into_iter()
            .map(|n| {
                let s = self.heap.name(n);
                (self.heap.view(s).to_units(), n)
            })
            .collect();
        keyed.sort();
        keyed.dedup();
        let mut exports = Vec::with_capacity(keyed.len());
        let mut late = Vec::new();
        for (_, name) in keyed {
            if self.late_exports && !self.late_behind(m, name).is_empty() {
                late.push(name);
            }
            if let Search::Found(f) = self.find_export(m, name, &mut Vec::new()) {
                exports.push(match f {
                    Found::Slot(to, slot) => (name, self.module(to).env, slot),
                    Found::Whole(to, phase) => (name, Env::NONE, pack(to, phase)),
                });
            }
        }
        let o = self.new_with(
            Obj::NONE,
            Kind::Namespace(Box::new(NamespaceData {
                module: m,
                exports,
                deferred,
                late,
            })),
        );
        let tag = self.new_str(if deferred {
            "Deferred Module"
        } else {
            "Module"
        });
        self.put_new(o, sym::TO_STRING_TAG, tag, 0);
        self.heap.obj_mut(o).flags |= flag::NOT_EXTENSIBLE;
        let module = self.module(m);
        if deferred {
            module.deferred = o;
        } else {
            module.namespace = o;
        }
        Ok(o)
    }

    // ---- Modules for later ----

    /// Runs the module behind a deferred namespace before somebody looks at a
    /// key of it. Says no if this key is none a module can answer.
    pub(crate) fn run_deferred(&mut self, o: Obj, key: Atom) -> Res<bool> {
        let Kind::Namespace(ns) = &self.heap.head(o).kind else {
            return Ok(false);
        };
        if key == Atom::THEN || key.is_symbol() {
            return Ok(false);
        }
        let m = ns.module;
        self.run_now(m).map(|()| true)
    }
    /// Runs a module at once, or says that this cannot be.
    fn run_now(&mut self, m: u32) -> Res<()> {
        if self.all_done(m) {
            return self.failed(m);
        }
        if !self.can_run_now(m) {
            return Err(self.type_error("This module cannot run yet: something waits for it"));
        }
        let realm = self.module(m).realm;
        let p = self.in_realm(realm, |vm| vm.evaluate(m))?;
        // Whoever looks is told of the error, so nobody else needs to be.
        crate::builtins::promise::mark_handled(self, p);
        self.failed(m)
    }
    /// Whether nothing of a module is left to run, nor of the others in its
    /// circle of imports.
    fn all_done(&mut self, m: u32) -> bool {
        let module = self.module(m);
        if module.code.is_none() {
            return true;
        }
        let (status, root) = (module.status, module.root);
        status == Status::Evaluated && self.module(root).status == Status::Evaluated
    }
    /// `ReadyForSyncExecution`
    fn can_run_now(&mut self, m: u32) -> bool {
        let mut seen = vec![m];
        let mut at = 0;
        while at < seen.len() {
            let m = seen[at];
            at += 1;
            if self.all_done(m) {
                continue;
            }
            let module = self.module(m);
            if module.status >= Status::Evaluating || module.info.has_top_level_await {
                return false;
            }
            self.each_needed(m, |to| {
                if !seen.contains(&to) {
                    seen.push(to);
                }
            });
        }
        true
    }
    fn each_needed(&mut self, m: u32, mut visit: impl FnMut(u32)) {
        let info = Rc::clone(&self.module(m).info);
        for (i, r) in info.requests.iter().enumerate() {
            let i = i as u32;
            if matches!(r.phase, Phase::Source | Phase::WhenNamed) {
                continue;
            }
            visit(self.request(m, i));
            if self.late_exports {
                self.late_needed(m, i).into_iter().for_each(&mut visit);
            }
        }
    }
    /// `GatherAsynchronousTransitiveDependencies`: what has to be run ahead
    /// of a deferred module because it cannot be run at once.
    fn that_wait(&mut self, m: u32) -> Vec<u32> {
        let (mut found, mut seen, mut look) = (Vec::new(), Vec::new(), vec![m]);
        while let Some(m) = look.pop() {
            if seen.contains(&m) {
                continue;
            }
            seen.push(m);
            if self.all_done(m) || self.module(m).status == Status::Evaluating {
                continue;
            }
            let module = self.module(m);
            if module.info.has_top_level_await {
                found.push(m);
                continue;
            }
            let first = look.len();
            self.each_needed(m, |to| look.push(to));
            look[first..].reverse();
        }
        found
    }

    /// What `import source` gives.
    fn source_of(&mut self, m: u32) -> Res<Value> {
        if self.module(m).kind == ModuleKind::Source {
            let env = self.module(m).env;
            return Ok(self.heap.env(env).get(0));
        }
        let name = self.module(m).name.clone();
        Err(self.syntax_error(&format!("The module '{name}' has no source to import")))
    }
    fn new_module_source(&mut self) -> Obj {
        self.module_source_class();
        // The host has a class of its own for its sources, below the abstract
        // one.
        if self.intr.host_source_proto.is_none() {
            let proto = self.new_with(self.intr.module_source_proto, Kind::PLAIN);
            self.intr.host_source_proto = proto;
        }
        self.new_with(self.intr.host_source_proto, Kind::PLAIN)
    }
    /// `%AbstractModuleSource%`, which no script can reach by a name.
    pub fn module_source_class(&mut self) -> Obj {
        if self.intr.module_source.is_none() {
            let proto = self.new_object();
            let class = self.new_class("AbstractModuleSource", 0, abstract_source, proto);
            self.intr.module_source_proto = proto;
            self.intr.module_source = class;
            self.def_getter(proto, sym::TO_STRING_TAG, source_tag);
        }
        self.intr.module_source
    }

    // ---- Running ----

    /// `Evaluate`: the promise of a module's end.
    fn evaluate(&mut self, m: u32) -> Res<Obj> {
        let mut m = m;
        if self.module(m).status >= Status::EvaluatingAsync {
            m = self.module(m).root;
        }
        if !self.module(m).promise.is_none() {
            return Ok(self.module(m).promise);
        }
        let p = self.new_promise();
        self.module(m).promise = p;
        let walk = Walk {
            index: 0,
            stack: Vec::new(),
            path: Vec::new(),
        };
        self.walk_on(m, walk, None)
    }
    /// Runs what is still to be run for `m`, which began or was put aside with
    /// one of them over: `done` is what that gave.
    fn walk_on(&mut self, m: u32, mut walk: Walk, done: Option<Res<Value>>) -> Res<Obj> {
        let p = self.module(m).promise;
        self.root(p.into());
        let all = match done {
            None => self.enter(m, &mut walk).map(|_| ()),
            Some(done) => self.body_ran(done, &mut walk),
        };
        match all.and_then(|()| self.run_all(&mut walk)) {
            Err(t) if t.is_stopped() && self.is_parked() => {
                let import = None;
                self.module_run = Some(ModuleRun { m, walk, import });
                return Err(t);
            }
            Ok(()) => {
                if self.module(m).turn.is_none() || self.module(m).status == Status::Evaluated {
                    self.fulfill_promise(p, Value::UNDEFINED);
                }
            }
            Err(t) => {
                // Whoever imports one that was cut off finds it broken.
                let why = if t.is_stopped() { self.cut_off() } else { t.0 };
                for at in walk.stack {
                    let module = self.module(at);
                    module.status = Status::Evaluated;
                    module.error = Some(why);
                    module.root = at;
                }
                if t.is_stopped() {
                    // That a script was ended is told by whoever ended it.
                    let nothing = Value::UNDEFINED;
                    self.perform_then(p, nothing, nothing, nothing);
                    self.reject_promise(p, why);
                    return Err(t);
                }
                self.reject_promise(p, why);
            }
        }
        Ok(p)
    }
    fn cut_off(&mut self) -> Value {
        let e = self.range_error("The module took too long to run").0;
        self.root(e)
    }
    fn failed(&mut self, m: u32) -> Res<()> {
        match self.module(m).error {
            Some(v) => Err(Throw(v)),
            None => Ok(()),
        }
    }
    /// `InnerModuleEvaluation` of a module that comes up. False when there is
    /// nothing to do for it now.
    fn enter(&mut self, m: u32, walk: &mut Walk) -> Res<bool> {
        if self.module(m).kind != ModuleKind::JavaScript {
            self.module(m).status = Status::Evaluated;
            self.module(m).root = m;
            return Ok(false);
        }
        if self.module(m).status >= Status::EvaluatingAsync {
            return self.failed(m).map(|()| false);
        }
        if self.module(m).status == Status::Evaluating {
            return Ok(false);
        }
        let index = walk.index;
        walk.index += 1;
        walk.stack.push(m);
        let module = self.module(m);
        module.status = Status::Evaluating;
        module.index = index;
        module.lowest = index;
        module.pending = 0;
        let info = Rc::clone(&self.module(m).info);
        let mut needed = Vec::with_capacity(info.requests.len());
        for (i, r) in info.requests.iter().enumerate() {
            let to = self.request(m, i as u32);
            let mut more = match r.phase {
                Phase::Whole => vec![to],
                Phase::Defer => self.that_wait(to),
                Phase::Source | Phase::WhenNamed => continue,
            };
            if self.late_exports {
                more.extend(self.late_needed(m, i as u32));
                if self.takes_all(m, i as u32) {
                    more.extend(self.late_waiting(to));
                }
            }
            for to in more {
                // One module may be asked for in two phases, or with other
                // attributes.
                if !needed.contains(&to) {
                    needed.push(to);
                }
            }
        }
        walk.path.push(Step {
            m,
            needed,
            next: 0,
            begun: false,
        });
        Ok(true)
    }
    /// Does all that is left on the way, the innermost first. A list and not
    /// calls inside of calls, so that it can stop in any body and go on later.
    fn run_all(&mut self, walk: &mut Walk) -> Res<()> {
        while let Some(at) = walk.path.last_mut() {
            let m = at.m;
            let Some(&to) = at.needed.get(at.next) else {
                let done = self.run_own(m);
                self.body_ran(done, walk)?;
                continue;
            };
            if !std::mem::replace(&mut at.begun, true) && self.enter(to, walk)? {
                continue;
            }
            if let Some(at) = walk.path.last_mut() {
                (at.next, at.begun) = (at.next + 1, false);
            }
            self.needed_ran(m, to)?;
        }
        Ok(())
    }
    /// What the end of a module means for one that needs it.
    fn needed_ran(&mut self, m: u32, mut to: u32) -> Res<()> {
        if self.module(to).kind != ModuleKind::JavaScript {
            return Ok(());
        }
        if self.module(to).status == Status::Evaluating {
            let lowest = self.module(to).lowest;
            let module = self.module(m);
            module.lowest = module.lowest.min(lowest);
        } else {
            to = self.module(to).root;
            self.failed(to)?;
        }
        if self.module(to).turn.is_some() && self.module(to).status != Status::Evaluated {
            self.module(m).pending += 1;
            self.module(to).parents.push(m);
        }
        Ok(())
    }
    /// Runs the body, unless something that it needs is not done yet.
    fn run_own(&mut self, m: u32) -> Res<Value> {
        let has_await = self.module(m).info.has_top_level_await;
        if self.module(m).pending > 0 || has_await {
            let turn = self
                .modules
                .iter()
                .filter_map(|m| m.turn)
                .max()
                .map_or(0, |t| t + 1);
            self.module(m).turn = Some(turn);
            if self.module(m).pending > 0 {
                return Ok(Value::UNDEFINED);
            }
        }
        self.run_body(m)
    }
    /// The body of the last one on the way is over, or did not have to run.
    fn body_ran(&mut self, done: Res<Value>, walk: &mut Walk) -> Res<()> {
        let done = done?;
        let Some(Step { m, .. }) = walk.path.pop() else {
            return Ok(());
        };
        if self.module(m).turn.is_some() && self.module(m).pending == 0 {
            self.wait_for(m, done);
        }
        if self.module(m).lowest == self.module(m).index {
            while let Some(at) = walk.stack.pop() {
                let module = self.module(at);
                module.status = if module.turn.is_none() {
                    Status::Evaluated
                } else {
                    Status::EvaluatingAsync
                };
                module.root = m;
                if at == m {
                    break;
                }
            }
        }
        Ok(())
    }
    fn run_body(&mut self, m: u32) -> Res<Value> {
        let env = self.module(m).env;
        let Some(func) = self.module(m).code.as_ref().map(|c| c.func) else {
            return Ok(Value::UNDEFINED);
        };
        let f = self.make_closure(func, env);
        self.call(f.into(), Value::UNDEFINED, &[])
    }
    fn start_async(&mut self, m: u32) -> Res<()> {
        let p = self.run_body(m)?;
        self.wait_for(m, p);
        Ok(())
    }
    /// Has the module go on when the promise of its body is settled.
    fn wait_for(&mut self, m: u32, p: Value) {
        self.root(p);
        let yes = self.new_native_data(Atom::EMPTY, 0, went_well, m);
        let no = self.new_native_data(Atom::EMPTY, 1, went_wrong, m);
        if let Some(p) = p.as_object() {
            self.perform_then(p, yes.into(), no.into(), Value::UNDEFINED);
        }
    }
    /// `GatherAvailableAncestors`
    fn gather(&mut self, m: u32, ready: &mut Vec<u32>) {
        let mut look = vec![m];
        while let Some(m) = look.pop() {
            for p in self.module(m).parents.clone() {
                let root = self.module(p).root;
                if ready.contains(&p) || self.module(root).error.is_some() {
                    continue;
                }
                let module = self.module(p);
                module.pending = module.pending.saturating_sub(1);
                if module.pending == 0 {
                    ready.push(p);
                    if !module.info.has_top_level_await {
                        look.push(p);
                    }
                }
            }
        }
    }
    fn module_done(&mut self, m: u32) {
        self.module(m).status = Status::Evaluated;
        let p = self.module(m).promise;
        if !p.is_none() {
            self.fulfill_promise(p, Value::UNDEFINED);
        }
    }
    fn module_failed(&mut self, m: u32, v: Value) {
        let mut look = vec![m];
        while let Some(m) = look.pop() {
            let module = self.module(m);
            if module.status == Status::Evaluated {
                continue;
            }
            module.status = Status::Evaluated;
            module.error = Some(v);
            let p = module.promise;
            look.extend(module.parents.iter().rev());
            if !p.is_none() {
                self.reject_promise(p, v);
            }
        }
    }

    // ---- `import()` and `import.meta` ----

    fn referrer(&self, func: u32) -> String {
        self.funcs[func as usize].source.referrer().into()
    }
    pub(crate) fn import_call(
        &mut self,
        func: u32,
        phase: Phase,
        spec: Value,
        options: Value,
    ) -> Res<Value> {
        let p = self.new_promise();
        self.root(p.into());
        match self.import_wish(func, spec, options) {
            Ok(args) if self.on_import.is_some() => {
                let mut texts = args.iter().map(|&v| self.to_text(v));
                let mut next = || texts.next().unwrap_or_else(|| Ok(String::new()));
                let (referrer, specifier) = (next()?, next()?);
                let mut attributes = Vec::new();
                for _ in (2..args.len()).step_by(2) {
                    attributes.push((next()?, next()?));
                }
                let import = Import {
                    referrer,
                    by: self.funcs[func as usize].source.by,
                    specifier,
                    attributes,
                    phase,
                    promise: p,
                };
                if let Some(hand_over) = self.on_import {
                    hand_over(self, import)?;
                }
            }
            Ok(args) => {
                let mut all = vec![Value::object(p)];
                all.extend(args);
                // Not before the running script is done.
                let f = self.new_native_data(Atom::EMPTY, 0, do_import, phase as u32);
                self.jobs.push_back(Job::Call {
                    func: f.into(),
                    args: all,
                    by_script: true,
                });
            }
            Err(t) if t.is_stopped() => return Err(t),
            Err(t) => self.reject_promise(p, t.0),
        }
        Ok(p.into())
    }
    /// The referrer's name, the specifier, and the attributes one after the
    /// other.
    fn import_wish(&mut self, func: u32, spec: Value, options: Value) -> Res<Vec<Value>> {
        let spec = self.to_string(spec)?;
        let from = self.referrer(func);
        let mut args = vec![self.new_str(&from), spec.into()];
        if options.is_undefined() {
            return Ok(args);
        }
        let Some(o) = options.as_object() else {
            return Err(self.type_error("The second argument of import() must be an object"));
        };
        let with = self.get(o, Atom::WITH)?;
        if with.is_undefined() {
            return Ok(args);
        }
        let Some(with) = with.as_object() else {
            return Err(self.type_error("The 'with' option of import() must be an object"));
        };
        for key in self.own_enumerable_keys(with)? {
            if key.is_symbol() {
                continue;
            }
            let v = self.get(with, key)?;
            if !v.is_string() {
                return Err(self.type_error("Import attribute values must be strings"));
            }
            args.push(self.atom_str(key));
            args.push(v);
        }
        Ok(args)
    }
    /// Links and runs what an `import()` found, as far as its phase asks, and
    /// lets its promise follow.
    fn settle_import(&mut self, p: Obj, phase: Phase, found: Res<u32>) -> Res<()> {
        let done = found.and_then(|m| {
            if phase == Phase::Source {
                let v = self.source_of(m)?;
                self.resolve_promise(p, v);
                return Ok(());
            }
            self.link(m, true)?;
            let mut run = match phase {
                Phase::Defer => self.that_wait(m),
                _ => vec![m],
            };
            if self.late_exports {
                run.extend(self.late_waiting(m));
            }
            // All start now, and are waited for one after the other.
            let mut kept = vec![p.into(), packed(m, phase)];
            // Of several only the last could stop in the middle.
            let one = run.len() == 1;
            for m in run {
                let old = self.may_park;
                self.may_park &= one;
                let done = self.evaluate(m);
                self.may_park = old;
                if let Some(run) = &mut self.module_run {
                    run.import = Some((p, phase));
                }
                let p = done?;
                self.root(p.into());
                kept.push(p.into());
            }
            self.follow(kept);
            Ok(())
        });
        match done {
            Err(t) if !t.is_stopped() => self.reject_promise(p, t.0),
            done => done?,
        }
        Ok(())
    }
    /// Waits for the first of the promises behind the promise to settle and
    /// the module it gets.
    fn follow(&mut self, mut kept: Vec<Value>) {
        let p = kept[0];
        let first = if kept.len() > 2 {
            kept.remove(2).as_object()
        } else {
            let done = self.new_promise();
            self.fulfill_promise(done, Value::UNDEFINED);
            Some(done)
        };
        let yes = self.register(Atom::EMPTY, 0, import_done);
        let no = self.register(Atom::EMPTY, 1, import_failed);
        let yes = self.new_closure(yes, kept);
        self.root(yes.into());
        let no = self.new_closure(no, vec![p]);
        if let Some(first) = first {
            self.perform_then(first, yes.into(), no.into(), Value::UNDEFINED);
        }
    }
    pub(crate) fn import_meta(&mut self, func: u32) -> Res<Value> {
        let Some(m) = self.funcs[func as usize].source.module else {
            return Ok(Value::UNDEFINED);
        };
        if self.module(m).meta.is_none() {
            let o = self.new_with(Obj::NONE, Kind::PLAIN);
            self.module(m).meta = o;
            let name = self.module(m).name.clone();
            let url = self.new_str(&name);
            self.put_new(o, Atom::URL, url, crate::shape::attr::ALL);
            if let Some(more) = self.on_meta {
                more(self, o, &name)?;
            }
        }
        Ok(self.module(m).meta.into())
    }
}

fn packed(m: u32, phase: Phase) -> Value {
    Value::int(pack(m, phase) as i32)
}
fn do_import(vm: &mut Vm, c: &Call) -> Res<Value> {
    let args = c.args(vm);
    let Some(p) = args[0].as_object() else {
        return Ok(Value::UNDEFINED);
    };
    let phase = unpack(c.data).1;
    let found = import_now(vm, phase, &args[1..]);
    vm.settle_import(p, phase, found)?;
    Ok(Value::UNDEFINED)
}
fn import_done(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (p, m) = (vm.captured(c, 0), vm.captured(c, 1));
    let rest = vm.captured_all(c);
    if rest.len() > 2 {
        vm.follow(rest);
    } else if let (Some(p), Some(m)) = (p.as_object(), m.as_int()) {
        let v = vm.module_as(m as u32)?;
        vm.resolve_promise(p, v);
    }
    Ok(Value::UNDEFINED)
}
fn import_failed(vm: &mut Vm, c: &Call) -> Res<Value> {
    let v = c.arg(vm, 0);
    if let Some(p) = vm.captured(c, 0).as_object() {
        vm.reject_promise(p, v);
    }
    Ok(Value::UNDEFINED)
}
fn import_now(vm: &mut Vm, phase: Phase, args: &[Value]) -> Res<u32> {
    let from = vm.to_text(args[0])?;
    let spec = vm.to_key(args[1])?;
    let mut attributes = Vec::new();
    for pair in args[2..].chunks_exact(2) {
        attributes.push((vm.to_key(pair[0])?, vm.to_key(pair[1])?));
    }
    let m = vm.load(&from, spec, &attributes)?;
    if phase != Phase::Source {
        vm.load_graph(m, true)?;
    }
    Ok(m)
}

fn abstract_source(vm: &mut Vm, _: &Call) -> Res<Value> {
    Err(vm.type_error("Sources of modules cannot be made by a script"))
}
fn source_tag(vm: &mut Vm, c: &Call) -> Res<Value> {
    let env = vm.modules.iter().find_map(|m| {
        let own = m.kind == ModuleKind::Source && vm.heap.env(m.env).get(0) == c.this;
        own.then_some(m.env)
    });
    Ok(env.map_or(Value::UNDEFINED, |env| vm.heap.env(env).get(1)))
}

/// `AsyncModuleExecutionFulfilled`
fn went_well(vm: &mut Vm, c: &Call) -> Res<Value> {
    let m = c.data;
    if vm.module(m).status == Status::Evaluated {
        return Ok(Value::UNDEFINED);
    }
    vm.module_done(m);
    let mut ready = Vec::new();
    vm.gather(m, &mut ready);
    ready.sort_by_key(|&p| vm.modules[p as usize].turn);
    let mut done = Ok(Value::UNDEFINED);
    for p in ready {
        if vm.module(p).status == Status::Evaluated {
            continue;
        }
        if vm.module(p).info.has_top_level_await {
            if let Err(t) = vm.start_async(p) {
                let why = vm.cut_off();
                vm.module_failed(p, why);
                done = Err(t);
            }
            continue;
        }
        match vm.run_body(p) {
            Ok(_) => vm.module_done(p),
            Err(t) if t.is_stopped() => {
                let why = vm.cut_off();
                vm.module_failed(p, why);
                done = Err(t);
            }
            Err(t) => vm.module_failed(p, t.0),
        }
    }
    done
}
fn went_wrong(vm: &mut Vm, c: &Call) -> Res<Value> {
    let v = c.arg(vm, 0);
    vm.module_failed(c.data, v);
    Ok(Value::UNDEFINED)
}
