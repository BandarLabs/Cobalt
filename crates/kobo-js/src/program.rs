//! Running source text: scripts, `eval`, `Function(...)`, and functions whose
//! code was put off until the first call.

use crate::ast::{Ast, DeclKind, FuncKind};
use crate::atom::{Atom, View};
use crate::code::{Code, EvalSite, Source, StaticEnv, StaticKind};
use crate::compiler::{Compiler, EvalFlags};
use crate::data::{Kind, Place};
use crate::lexer::SyntaxError;
use crate::parser::{self, Goal};
use crate::shape::attr;
use crate::text::{Text, LARGE};
use crate::value::{Env, Obj, Res, Str, Throw, Value};
use crate::vm::{Desc, Intrinsics, Script, Vm};
use std::collections::hash_map::Entry;
use std::rc::Rc;

/// A string as the parser reads it: UTF-8, with lone surrogates written the
/// same way.
fn bytes_of(s: View<'_>) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len() + s.len() / 8);
    let mut i = 0;
    while i < s.len() {
        let (c, n) = s.code_point(i);
        i += n;
        match c {
            0..=0x7F => out.push(c as u8),
            0x80..=0x7FF => out.extend([0xC0 | (c >> 6) as u8, 0x80 | (c & 63) as u8]),
            0x800..=0xFFFF => out.extend([
                0xE0 | (c >> 12) as u8,
                0x80 | (c >> 6 & 63) as u8,
                0x80 | (c & 63) as u8,
            ]),
            _ => out.extend([
                0xF0 | (c >> 18) as u8,
                0x80 | (c >> 12 & 63) as u8,
                0x80 | (c >> 6 & 63) as u8,
                0x80 | (c & 63) as u8,
            ]),
        }
    }
    out
}

/// The names a program declares outside every function.
#[derive(Clone, Default)]
struct Names {
    /// Name and whether it is constant.
    lexical: Vec<(Atom, bool)>,
    vars: Vec<Atom>,
    functions: Vec<Atom>,
    /// Names only functions in blocks bring about: they give way.
    weak: Vec<Atom>,
}

/// Where the `var`s of an `eval` go.
enum VarHome {
    Global,
    Local(Env),
}

impl Vm {
    #[cold]
    pub(crate) fn syntax_throw(&mut self, e: &SyntaxError, source: &Source) -> Throw {
        let (line, column) = source.line(e.at);
        let throw = if e.reference_error {
            self.reference_error(&e.message)
        } else {
            self.syntax_error(&e.message)
        };
        let error = throw.0.as_object().map(|o| &mut self.heap.obj_mut(o).kind);
        if let Some(Kind::Error(data)) = error {
            data.place = Some(Box::new(Place {
                name: source.name.clone(),
                line: line as u32,
                column: column as u32,
            }));
        }
        throw
    }
    #[cold]
    pub(crate) fn too_big(&mut self) -> Throw {
        self.range_error("The function is too large")
    }

    /// The code of a function that is called for the first time.
    #[cold]
    pub(crate) fn compile_later(&mut self, func: u32) -> Res<Rc<Code>> {
        let t = &self.funcs[func as usize];
        let (info, source) = (Rc::clone(&t.info), Rc::clone(&t.source));
        source.text.read_at.set(self.heap.collections);
        let text = source.text.part(info.start as usize, info.end as usize);
        let ast = match parser::parse_function(&text, &info, &mut self.heap.atoms) {
            Ok(ast) => ast,
            Err(e) => return Err(self.syntax_throw(&e, &source)),
        };
        drop(text);
        if Compiler::later(self, &ast, func).is_err() {
            return Err(self.too_big());
        }
        match &self.funcs[func as usize].code {
            Some(code) => Ok(Rc::clone(code)),
            None => Err(self.too_big()),
        }
    }

    /// Lets go of the code of functions that nobody has called since the last
    /// time, unless a script is running. Most of what a page brings runs once
    /// or for a moment, and compiled it takes several times as much room as
    /// its text. Who is called after all is compiled again, and then kept.
    pub(crate) fn let_code_go(&mut self) {
        let Some(codes) = Rc::get_mut(&mut self.codes) else {
            return;
        };
        for (i, t) in self.funcs.iter_mut().enumerate() {
            let Some(code) = &t.code else { continue };
            // Nothing leads to a script that has run.
            let is_over = t.info.kind == FuncKind::Script;
            let stays = code.head.take_used() || !code.can_go();
            if stays && !is_over {
                continue;
            }
            let func = i as u32;
            if let Entry::Vacant(place) = self.dropped.entry(func) {
                place.insert(code.inner.clone());
                self.heap.code = self.heap.code.saturating_sub(code.bytes());
                codes.clear(func);
                t.code = None;
            }
        }
        crate::fast::Target::forget_functions(&mut self.targets);
        self.code_left = self.heap.code;
    }

    /// Remembers a script whose text is worth packing once nobody reads it.
    pub(crate) fn will_pack(&mut self, source: &Rc<Source>) {
        if source.text.len() >= LARGE {
            source.text.read_at.set(self.heap.collections);
            self.unpacked.push_back(Rc::downgrade(source));
        }
    }
    /// Whether scripts and their code take a good part of the room there is for
    /// them, so that making them smaller cannot wait.
    pub fn is_code_heavy(&self) -> bool {
        self.heap.code > self.heap.most_code / 8
    }
    /// For a host whose page rests: makes what is kept of its scripts a little
    /// smaller, and tells whether it did. It is over in a moment, so that the
    /// host can look after every call whether something else is due.
    pub fn pack_scripts(&mut self) -> bool {
        if self.watch.is_wanted() {
            return false;
        }
        // Each is looked at once. Those read a short while ago are likely to
        // be read again.
        for _ in 0..self.unpacked.len() {
            let Some(next) = self.unpacked.pop_front() else {
                break;
            };
            let Some(source) = next.upgrade() else {
                continue;
            };
            let text = &source.text;
            if text.read_at.get() == self.heap.collections {
                self.unpacked.push_back(next);
                continue;
            }
            let before = text.weight();
            if text.pack(1) {
                let less = before.saturating_sub(text.weight());
                self.heap.code = self.heap.code.saturating_sub(less);
                self.code_left = self.code_left.saturating_sub(less);
            } else {
                self.unpacked.push_front(next);
            }
            return true;
        }
        false
    }

    /// What the script that is running has its imports resolved against, which
    /// also holds for text it makes up.
    pub fn running_script(&self) -> Option<Rc<str>> {
        let f = self.frames.last()?;
        Some(self.funcs[f.func as usize].source.referrer().into())
    }
    /// What the host has said of that script in [`Script::by`].
    pub fn running_by(&self) -> u32 {
        let f = self.frames.last();
        f.map_or(0, |f| self.funcs[f.func as usize].source.by)
    }

    /// The realm of the script that is running, or called what is running.
    pub fn script_realm(&self) -> Option<crate::RealmId> {
        let f = self.frames.last()?;
        Some(self.funcs[f.func as usize].realm)
    }
    /// How many functions and scripts are running, one inside the other.
    pub fn depth(&self) -> usize {
        self.frames.len()
    }
    /// The realm of the one that runs at a depth, which is where whatever was
    /// begun there comes from.
    pub fn realm_at(&self, depth: usize) -> Option<crate::RealmId> {
        let f = self.frames.list[..self.frames.len()].get(depth)?;
        Some(self.funcs[f.func as usize].realm)
    }

    /// Runs a script and gives the value of its last expression.
    pub fn eval_script(&mut self, text: &str, name: &str) -> Result<Value, Throw> {
        self.eval_part(Script::new(text, name))
    }
    /// The same for a text that is part of a file.
    pub fn eval_part(&mut self, script: Script) -> Result<Value, Throw> {
        let f = self.ready_part(script)?;
        self.call(f.into(), self.global_this, &[])
    }
    /// Reads a script and declares its names, which is all that can fail before
    /// it runs. What it does is done by calling the function this gives, with
    /// the global object as `this`.
    pub fn ready_part(&mut self, script: Script) -> Res<Obj> {
        let source = Rc::new(script.source(None));
        self.will_pack(&source);
        let ast = match parser::parse(&source.text.whole(), Goal::Script, &mut self.heap.atoms) {
            Ok(ast) => ast,
            Err(e) => return Err(self.syntax_throw(&e, &source)),
        };
        let Ok(func) = Compiler::program(self, &ast, source, None, EvalFlags::default()) else {
            return Err(self.too_big());
        };
        let names = names_of(&ast);
        drop(ast);
        self.declare_script(&names)?;
        let f = self.make_closure(func, Env::NONE);
        self.root(f.into());
        Ok(f)
    }

    #[cold]
    fn declared_twice(&mut self, name: Atom) -> Throw {
        let name = self.key_text(name);
        self.syntax_error(&format!("Identifier '{name}' has already been declared"))
    }
    #[cold]
    fn cannot_declare(&mut self, name: Atom) -> Throw {
        let name = self.key_text(name);
        self.type_error(&format!("Cannot declare global '{name}'"))
    }

    /// `GlobalDeclarationInstantiation`. The functions themselves are made
    /// by the script's first instructions.
    fn declare_script(&mut self, names: &Names) -> Res<()> {
        let g = self.global;
        for &(name, _) in &names.lexical {
            let taken = self.lexicals.contains_key(&name)
                || self.get_own(g, name)?.is_some_and(|p| !p.configurable());
            if taken {
                return Err(self.declared_twice(name));
            }
        }
        self.declare_vars(names, false)?;
        if !names.lexical.is_empty() {
            let from = self.lexicals.len() as u32;
            let env = self.heap.env_mut(self.lexical_env);
            env.grow(from as usize + names.lexical.len());
            for (i, &(name, constant)) in names.lexical.iter().enumerate() {
                let slot = from + i as u32;
                self.heap.env_mut(self.lexical_env).set(slot, Value::EMPTY);
                self.lexicals.insert(name, (slot, constant));
            }
            // Places that remember a global property may now mean one of
            // these names.
            let shape = self.heap.obj(g).shape;
            self.heap.obj_mut(g).shape = self.heap.shapes.renumber(shape);
        }
        Ok(())
    }
    /// Checks and makes the global properties for `var`s and functions.
    fn declare_vars(&mut self, names: &Names, deletable: bool) -> Res<()> {
        let g = self.global;
        for &name in names.functions.iter().chain(&names.vars) {
            if self.lexicals.contains_key(&name) {
                return Err(self.declared_twice(name));
            }
        }
        for &name in &names.functions {
            if !self.may_declare_func(name)? {
                return Err(self.cannot_declare(name));
            }
        }
        for &name in &names.vars {
            if !self.has_own_global(name)? && !self.is_extensible(g)? {
                return Err(self.cannot_declare(name));
            }
        }
        let attrs = if deletable {
            attr::ALL
        } else {
            attr::W | attr::E
        };
        if deletable {
            for &name in &names.functions {
                self.declare_global_func(name, Value::UNDEFINED, true)?;
            }
        }
        for &name in &names.vars {
            if !self.has_own_global(name)? {
                self.define_or_throw(g, name, &Desc::data(Value::UNDEFINED, attrs))?;
            }
        }
        for &name in &names.weak {
            if !self.lexicals.contains_key(&name)
                && !self.has_own_global(name)?
                && self.may_declare_func(name)?
            {
                self.define_or_throw(g, name, &Desc::data(Value::UNDEFINED, attrs))?;
            }
        }
        Ok(())
    }

    /// `eval(v)` where the callee is written as the name `eval`.
    pub(crate) fn direct_eval(
        &mut self,
        site: &EvalSite,
        v: Value,
        env: Env,
        this: Value,
    ) -> Res<Value> {
        let Some((text, is_vouched)) = self.script_text(v) else {
            return Ok(v);
        };
        self.ask_for_text(&Making::plain(text, is_vouched))?;
        let mut private_names = Vec::new();
        let mut scope = Some(&site.scope);
        while let Some(s) = scope {
            if let StaticKind::Slots(slots) = &s.kind {
                private_names.extend(
                    slots
                        .names
                        .iter()
                        .filter(|v| v.kind == DeclKind::Private)
                        .map(|v| v.name),
                );
            }
            scope = s.parent.as_ref();
        }
        let goal = Goal::Eval {
            strict: site.strict,
            in_function: site.in_function,
            in_method: site.in_method,
            in_derived_constructor: site.in_derived_constructor,
            in_class_field: site.in_class_field,
            private_names,
        };
        let flags = EvalFlags {
            in_function: site.in_function,
            in_method: site.in_method,
            in_derived_constructor: site.in_derived_constructor,
            in_class_field: site.in_class_field,
        };
        let outer = (!site.bare).then(|| Rc::clone(&site.scope));
        self.eval_text(text, goal, flags, outer, env, this)
    }
    /// `eval` called in any other way: the text stands at the top level.
    pub(crate) fn indirect_eval(&mut self, v: Value) -> Res<Value> {
        let Some((text, is_vouched)) = self.script_text(v) else {
            return Ok(v);
        };
        self.ask_for_text(&Making::plain(text, is_vouched))?;
        let goal = at_the_top();
        let this = self.global_this;
        self.eval_text(text, goal, EvalFlags::default(), None, Env::NONE, this)
    }
    /// The text that `eval` and the like read for a value, and whether an
    /// object of the page has vouched for it. `None` for what is no text.
    pub(crate) fn script_text(&mut self, v: Value) -> Option<(Str, bool)> {
        if let Some(text) = v.as_string() {
            return Some((text, false));
        }
        let text = self.vouched.filter(|_| v.is_object())?(self, v)?;
        self.root(text);
        Some((text.as_string()?, true))
    }
    /// The page may have said that no text becomes a script in it.
    fn ask_for_text(&mut self, what: &Making) -> Res<()> {
        let Some(may) = self.on_text else {
            return Ok(());
        };
        if may(self, what)? {
            return Ok(());
        }
        let why = "The page does not allow texts to be made into scripts";
        let proto = self.intr.eval_error_proto;
        Err(Throw(self.new_error(proto, why).into()))
    }
    /// Whether a text can be read as [`Vm::indirect_eval`] would. The error is
    /// one of the running realm.
    pub(crate) fn check_eval(&mut self, v: Value) -> Res<()> {
        let Some(text) = v.as_string() else {
            return Ok(());
        };
        let source = Source {
            name: "eval".into(),
            text: Text::new(bytes_of(self.heap.view(text))),
            module: None,
            from: None,
            start: (0, 0),
            by: 0,
            lines: Default::default(),
        };
        match parser::parse(&source.text.whole(), at_the_top(), &mut self.heap.atoms) {
            Ok(_) => Ok(()),
            Err(e) => Err(self.syntax_throw(&e, &source)),
        }
    }
    fn eval_text(
        &mut self,
        text: Str,
        goal: Goal,
        flags: EvalFlags,
        outer: Option<Rc<StaticEnv>>,
        env: Env,
        this: Value,
    ) -> Res<Value> {
        // There are two copies of it for a while, and the tree of it.
        let len = self.heap.str_len(text);
        self.reserve(len * 3)?;
        let text = bytes_of(self.heap.view(text));
        let (from, by) = (self.running_script(), self.running_by());
        let (place, realm) = (place_of(&text), self.realm());
        let known = self.evaluated[place].as_ref().filter(|k| {
            *k.source.text.whole() == *text
                && k.goal == goal
                && k.realm == realm
                && k.source.from == from
                && k.source.by == by
                && k.scope.as_ref().map(Rc::as_ptr) == outer.as_ref().map(Rc::as_ptr)
        });
        if let Some(k) = known {
            let (func, mut names) = (k.func, k.names.clone());
            if let Some(names) = &mut names {
                self.declare_for_eval(names, outer.as_ref(), env)?;
            }
            let f = self.make_closure(func, env);
            return self.call(f.into(), this, &[]);
        }
        let source = Rc::new(Source {
            name: "eval".into(),
            text: Text::new(text),
            module: None,
            from,
            start: (0, 0),
            by,
            lines: Default::default(),
        });
        let ast = match parser::parse(&source.text.whole(), goal.clone(), &mut self.heap.atoms) {
            Ok(ast) => ast,
            Err(e) => return Err(self.syntax_throw(&e, &source)),
        };
        let strict = ast.funcs[ast.root as usize].info.strict;
        let names = (!strict).then(|| names_of(&ast));
        if let Some(mut names) = names.clone() {
            self.declare_for_eval(&mut names, outer.as_ref(), env)?;
        }
        let scope = outer.clone();
        let Ok(func) = Compiler::program(self, &ast, Rc::clone(&source), outer, flags) else {
            return Err(self.too_big());
        };
        drop(ast);
        // The strings of a tagged template are a new array for each text.
        if source.text.len() <= KEPT && !source.text.whole().contains(&b'`') {
            self.evaluated[place] = Some(Evaluated {
                source,
                goal,
                realm,
                scope,
                names,
                func,
            });
        }
        let f = self.make_closure(func, env);
        self.call(f.into(), this, &[])
    }

    fn declare_for_eval(
        &mut self,
        names: &mut Names,
        outer: Option<&Rc<StaticEnv>>,
        env: Env,
    ) -> Res<()> {
        match self.home_for(names, outer, env)? {
            VarHome::Global => self.declare_vars(names, true),
            VarHome::Local(at) => self.declare_local(names, at),
        }
    }

    /// Finds the scope an `eval`'s `var`s belong to, and refuses names that a
    /// `let` on the way there has. Names the function itself declares need no
    /// variable of their own and are taken out.
    fn home_for(
        &mut self,
        names: &mut Names,
        outer: Option<&Rc<StaticEnv>>,
        env: Env,
    ) -> Res<VarHome> {
        let lexical =
            |kind: DeclKind| matches!(kind, DeclKind::Let | DeclKind::Const | DeclKind::Class);
        let mut scope = outer;
        let mut at = env;
        while let Some(s) = scope {
            let mut own = None;
            match &s.kind {
                StaticKind::With => {}
                StaticKind::Slots(slots) => own = Some((slots, true)),
                StaticKind::EvalVars { params } => {
                    if *params
                        && names
                            .vars
                            .iter()
                            .chain(&names.functions)
                            .any(|&n| n == Atom::ARGUMENTS)
                    {
                        return Err(self.declared_twice(Atom::ARGUMENTS));
                    }
                    if let Some(StaticKind::Slots(slots)) = s.parent.as_ref().map(|p| &p.kind) {
                        own = Some((slots, false));
                    }
                }
            }
            if let Some((slots, block)) = own {
                let clash = |n: Atom| {
                    slots
                        .find(n)
                        .is_some_and(|v| lexical(v.kind) || block && v.kind == DeclKind::Function)
                };
                if let Some(&n) = names
                    .vars
                    .iter()
                    .chain(&names.functions)
                    .find(|n| clash(**n))
                {
                    return Err(self.declared_twice(n));
                }
                names.weak.retain(|n| !clash(*n));
                if !block {
                    for list in [&mut names.vars, &mut names.functions, &mut names.weak] {
                        list.retain(|n| slots.find(*n).is_none());
                    }
                }
            }
            if matches!(s.kind, StaticKind::EvalVars { .. }) {
                return Ok(VarHome::Local(at));
            }
            at = self.heap.env(at).parent;
            scope = s.parent.as_ref();
        }
        Ok(VarHome::Global)
    }
    fn declare_local(&mut self, names: &Names, at: Env) -> Res<()> {
        if names.vars.is_empty() && names.functions.is_empty() && names.weak.is_empty() {
            return Ok(());
        }
        let o = match self.heap.env(at).get(0).as_object() {
            Some(o) => o,
            None => {
                let o = self.new_with(Obj::NONE, Kind::PLAIN);
                self.heap.env_mut(at).set(0, o.into());
                o
            }
        };
        for &name in names.vars.iter().chain(&names.functions).chain(&names.weak) {
            if !self.has_own(o, name)? {
                self.put_new(o, name, Value::UNDEFINED, attr::ALL);
            }
        }
        Ok(())
    }

    /// `new Function(params, body)` and its relatives.
    pub(crate) fn compile_dynamic(&mut self, what: &Making, new_target: Value) -> Res<Value> {
        self.ask_for_text(what)?;
        let (is_async, is_generator) = (what.is_async, what.is_generator);
        let params = what.params.unwrap_or(what.text);
        let params = bytes_of(self.heap.view(params));
        let body = bytes_of(self.heap.view(what.text));
        let read = parser::parse_dynamic_function(
            &params,
            &body,
            is_async,
            is_generator,
            &mut self.heap.atoms,
        );
        let (text, ast) = match read {
            Ok(r) => r,
            Err(e) => {
                let source = Source {
                    name: "Function".into(),
                    text: Text::new([]),
                    module: None,
                    from: None,
                    start: (0, 0),
                    by: 0,
                    lines: Default::default(),
                };
                return Err(self.syntax_throw(&e, &source));
            }
        };
        let default: fn(&Intrinsics) -> Obj = match (is_async, is_generator) {
            (false, false) => |i| i.function_proto,
            (true, false) => |i| i.async_function_proto,
            (false, true) => |i| i.generator_function_proto,
            (true, true) => |i| i.async_generator_function_proto,
        };
        let proto = self.proto_from(new_target, default)?;
        let source = Rc::new(Source {
            name: "Function".into(),
            text: Text::new(text),
            module: None,
            from: self.running_script(),
            start: (0, 0),
            by: self.running_by(),
            lines: Default::default(),
        });
        let Ok(func) = Compiler::program(self, &ast, source, None, EvalFlags::default()) else {
            return Err(self.too_big());
        };
        let f = self.make_closure(func, Env::NONE);
        self.root(f.into());
        if proto != default(&self.intr) {
            self.set_proto(f, Some(proto))?;
        }
        Ok(f.into())
    }
}

/// A text that is about to become a script.
pub struct Making {
    /// Those of a function; `None` for `eval`.
    pub params: Option<Str>,
    /// The text itself, or the body of a function.
    pub text: Str,
    pub is_async: bool,
    pub is_generator: bool,
    /// Objects of the page have vouched for all of it.
    pub is_vouched: bool,
}
impl Making {
    fn plain(text: Str, is_vouched: bool) -> Making {
        Making {
            params: None,
            text,
            is_async: false,
            is_generator: false,
            is_vouched,
        }
    }
    /// All of the script, as the function that is made of it shows it.
    pub fn whole(&self, vm: &mut Vm) -> String {
        let mut of = |s: Str| String::from_utf8_lossy(&bytes_of(vm.heap.view(s))).into_owned();
        let Some(params) = self.params else {
            return of(self.text);
        };
        let word = if self.is_async {
            "async function"
        } else {
            "function"
        };
        let star = if self.is_generator { "*" } else { "" };
        let (params, body) = (of(params), of(self.text));
        format!("{word}{star} anonymous({params}\n) {{\n{body}\n}}")
    }
}

/// A text that `eval` was given, compiled. Scripts that use it tend to use it
/// again and again with the same few words.
pub(crate) struct Evaluated {
    source: Rc<Source>,
    goal: Goal,
    realm: crate::RealmId,
    /// What was around it, which is part of what its names mean.
    scope: Option<Rc<StaticEnv>>,
    /// What it declares outside itself, unless it is strict.
    names: Option<Names>,
    func: u32,
}
/// How many of them are kept, and how long they may be.
pub(crate) const EVALUATED: usize = 32;
const KEPT: usize = 512;
fn place_of(text: &[u8]) -> usize {
    let mix = |h: u32, &b: &u8| (h ^ u32::from(b)).wrapping_mul(0x0100_0193);
    let h = text.iter().take(KEPT).fold(0x811C_9DC5, mix);
    (h ^ h >> 15) as usize % EVALUATED
}

fn at_the_top() -> Goal {
    Goal::Eval {
        strict: false,
        in_function: false,
        in_method: false,
        in_derived_constructor: false,
        in_class_field: false,
        private_names: Vec::new(),
    }
}
fn names_of(ast: &Ast) -> Names {
    let mut names = Names::default();
    let root = &ast.funcs[ast.root as usize];
    debug_assert!(matches!(root.info.kind, FuncKind::Script | FuncKind::Eval));
    let Some(body) = root.body else { return names };
    let scope = ast.scope(body.scope);
    for d in &scope.decls {
        match d.kind {
            DeclKind::Let | DeclKind::Class => names.lexical.push((d.name, false)),
            DeclKind::Const => names.lexical.push((d.name, true)),
            DeclKind::Function => names.functions.push(d.name),
            DeclKind::Var
                if scope
                    .functions
                    .iter()
                    .any(|&f| ast.func(f).info.name == d.name) =>
            {
                names.functions.push(d.name)
            }
            DeclKind::Var if d.ready == u32::MAX => names.weak.push(d.name),
            DeclKind::Var => names.vars.push(d.name),
            _ => {}
        }
    }
    names
}
