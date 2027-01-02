//! Realms: the global objects that share one engine, each with a library of
//! its own.
//!
//! What the running code needs of its realm lies in the fields of [`Vm`]
//! itself, so that looking up `Array.prototype` costs no more than it does
//! with a single realm. The other realms' share is put aside in a table, and
//! entering a realm swaps the two. That happens only where a function of
//! another realm is called, and such a call always goes through native code,
//! so that everything between two entries runs in one realm.
//!
//! Every object carries the number of the realm it was made in. Functions
//! run there, and a realm stays as long as one of its objects does.

use crate::atom::Atom;
use crate::data::Kind;
use crate::heap::{Marker, Object};
use crate::shape::QuickMap;
use crate::value::{Env, Obj, Res, Value};
use crate::vm::{Intrinsics, Script, Vm};
use std::rc::Rc;

/// The number of a realm. The first one is 0.
pub type RealmId = u16;

/// What belongs to a realm, while another one is running.
pub(crate) struct Aside {
    intr: Intrinsics,
    typed_protos: Vec<Obj>,
    typed_ctors: Vec<Obj>,
    global: Obj,
    global_this: Value,
    lexicals: QuickMap<Atom, (u32, bool)>,
    lexical_env: Env,
    thrower_pair: Value,
    roots: Vec<Value>,
}
impl Aside {
    fn nothing() -> Aside {
        Aside {
            intr: Intrinsics::none(),
            typed_protos: Vec::new(),
            typed_ctors: Vec::new(),
            global: Obj::NONE,
            global_this: Value::UNDEFINED,
            lexicals: QuickMap::default(),
            lexical_env: Env::NONE,
            thrower_pair: Value::UNDEFINED,
            roots: Vec::new(),
        }
    }
    fn trace(&self, m: &mut Marker) {
        for o in self.intr.all() {
            m.object(o);
        }
        for &o in self.typed_protos.iter().chain(&self.typed_ctors) {
            m.object(o);
        }
        m.object(self.global);
        m.value(self.global_this);
        m.env(self.lexical_env);
        m.value(self.thrower_pair);
        m.values(&self.roots);
    }
}

pub(crate) enum Realm {
    /// A number to give out again.
    Free,
    /// The running one, whose things are in the fields of [`Vm`].
    Running,
    Waiting(Box<Aside>),
}

impl Vm {
    /// The realm of the running code.
    #[inline]
    pub fn realm(&self) -> RealmId {
        self.heap.realm
    }
    /// The realm an object was made in, which for a function is the one it
    /// runs in.
    #[inline]
    pub fn realm_of(&self, o: Obj) -> RealmId {
        self.heap.obj(o).realm
    }
    /// Whether there is a realm with this number.
    pub fn has_realm(&self, r: RealmId) -> bool {
        !matches!(self.realms.get(r as usize), None | Some(Realm::Free))
    }
    /// The global object of a realm.
    pub fn global_of(&self, r: RealmId) -> Obj {
        match self.realms.get(r as usize) {
            Some(Realm::Waiting(a)) => a.global,
            _ => self.global,
        }
    }
    /// What `this` is at the top of a script of the realm.
    pub fn global_this_of(&self, r: RealmId) -> Value {
        match self.realms.get(r as usize) {
            Some(Realm::Waiting(a)) => a.global_this,
            _ => self.global_this,
        }
    }
    /// Puts something in front of the running realm's global object: scripts
    /// get hold of it instead.
    pub fn set_global_this(&mut self, v: Value) {
        self.global_this = v;
        let global = self.global;
        let _ = self.set_with(global, Atom::GLOBAL_THIS, v, global.into());
    }
    /// The library's own objects of a realm.
    pub fn intrinsics_of(&self, r: RealmId) -> &Intrinsics {
        match self.realms.get(r as usize) {
            Some(Realm::Waiting(a)) => &a.intr,
            _ => &self.intr,
        }
    }

    /// Makes `r` the running realm. Whoever calls this goes back later.
    fn switch(&mut self, r: RealmId) {
        let from = self.heap.realm;
        if from == r {
            return;
        }
        let slot = &mut self.realms[r as usize];
        let Realm::Waiting(mut a) = std::mem::replace(slot, Realm::Running) else {
            debug_assert!(false, "a realm that is not there cannot be entered");
            return;
        };
        std::mem::swap(&mut self.intr, &mut a.intr);
        std::mem::swap(&mut self.typed_protos, &mut a.typed_protos);
        std::mem::swap(&mut self.typed_ctors, &mut a.typed_ctors);
        std::mem::swap(&mut self.global, &mut a.global);
        std::mem::swap(&mut self.global_this, &mut a.global_this);
        std::mem::swap(&mut self.lexicals, &mut a.lexicals);
        std::mem::swap(&mut self.lexical_env, &mut a.lexical_env);
        std::mem::swap(&mut self.thrower_pair, &mut a.thrower_pair);
        std::mem::swap(&mut self.roots, &mut a.roots);
        self.realms[from as usize] = Realm::Waiting(a);
        self.heap.realm = r;
        if let Some(tell) = self.on_realm {
            tell(self, from, r);
        }
    }

    /// Does something with another realm as the running one.
    pub fn in_realm<T>(&mut self, r: RealmId, run: impl FnOnce(&mut Vm) -> T) -> T {
        let from = self.heap.realm;
        if from == r || !self.has_realm(r) {
            return run(self);
        }
        // The collector keeps the realms that are gone back to.
        self.entered.push(from);
        self.switch(r);
        let out = run(self);
        self.switch(from);
        self.entered.pop();
        out
    }

    /// Makes a realm with a library of its own, and runs `set_up` in it. The
    /// native functions `set_up` makes should be those it made for the last
    /// realm, in the same order: they are then not written down twice.
    pub fn new_realm<T>(&mut self, set_up: impl FnOnce(&mut Vm) -> T) -> (RealmId, T) {
        let free = self.realms.iter().position(|r| matches!(r, Realm::Free));
        let at = free.unwrap_or(self.realms.len());
        let new = Realm::Waiting(Box::new(Aside::nothing()));
        if free.is_some() {
            self.realms[at] = new;
        } else {
            self.realms.push(new);
        }
        let r = at as RealmId;
        let waiters = self.intr.atomics_waiters;
        let before = self.native_next.replace(0);
        let mark = self.mark();
        let out = self.in_realm(r, |vm| {
            vm.fill_realm();
            // Who waits for shared memory is one list for everyone.
            vm.intr.atomics_waiters = waiters;
            set_up(vm)
        });
        self.release(mark);
        self.native_next = before;
        (r, out)
    }

    /// Builds the library of the running realm, which is empty so far.
    pub(crate) fn fill_realm(&mut self) {
        let shape = self.heap.shapes.root(Obj::NONE);
        self.intr.object_proto = self.heap.object(Object::new(shape, Kind::PLAIN));
        self.lexical_env = self.heap.raw_scope(Env::NONE, 64);
        crate::builtins::init(self);
        let thrower = self.intr.thrower.into();
        self.thrower_pair = self.heap.pair(thrower, thrower);
        // The global object gains and loses names all the time; with a shape
        // of its own that does not disturb what the program remembers.
        let shape = self.heap.obj(self.global).shape;
        if !self.heap.shapes.get(shape).own {
            self.heap.obj_mut(self.global).shape = self.heap.shapes.make_own(shape);
        }
    }

    /// Whether a function has to be called by way of [`Vm::across`].
    #[inline(always)]
    pub(crate) fn is_foreign(&self, f: Obj) -> bool {
        self.heap.obj(f).realm != self.heap.realm
    }
    /// Whether calling this object enters its realm. Bound functions and
    /// proxies only pass the call on.
    pub(crate) fn runs_in_a_realm(&self, f: Obj) -> bool {
        matches!(
            self.heap.obj(f).kind,
            Kind::Closure { .. } | Kind::Native { .. } | Kind::NativeWith(_)
        )
    }
    /// Calls or constructs in the realm of `f`.
    #[cold]
    #[inline(never)]
    pub(crate) fn across(&mut self, f: Obj, run: impl FnOnce(&mut Vm) -> Res<Value>) -> Res<Value> {
        // A script is put aside in the realm that runs. In there it would go on
        // in the wrong one, so whoever reads by this has to do without.
        self.reads = false;
        self.in_realm(self.realm_of(f), run)
    }

    /// `GetFunctionRealm`
    pub fn function_realm(&mut self, f: Obj) -> Res<RealmId> {
        let mut at = f;
        loop {
            match &self.heap.head(at).kind {
                Kind::Bound(b) => at = b.target,
                Kind::Proxy(p) => {
                    if p.target.is_none() {
                        return Err(self.type_error("The proxy has been revoked"));
                    }
                    at = p.target;
                }
                _ => return Ok(self.realm_of(at)),
            }
        }
    }

    /// Marks what the running realm keeps, and those that wait to go on.
    pub(crate) fn trace_realms(&self, m: &mut Marker) {
        m.reach_realm(self.heap.realm);
        for &r in &self.entered {
            m.reach_realm(r);
        }
        self.trace_reached(m);
    }
    /// Marks what realms keep that something has led to since the last time.
    /// False when there were none.
    pub(crate) fn trace_reached(&self, m: &mut Marker) -> bool {
        let mut any = false;
        while let Some(r) = m.next_realm() {
            any = true;
            if let Some(Realm::Waiting(a)) = self.realms.get(r as usize) {
                a.trace(m);
            } else {
                for o in self.intr.all() {
                    m.object(o);
                }
                for &o in self.typed_protos.iter().chain(&self.typed_ctors) {
                    m.object(o);
                }
                m.object(self.global);
                m.value(self.global_this);
                m.env(self.lexical_env);
                m.value(self.thrower_pair);
                m.values(&self.roots);
            }
            for f in self.funcs.iter().filter(|f| f.realm == r) {
                f.trace(m);
            }
            for module in self.modules.iter().filter(|x| x.realm == r) {
                module.trace(m);
            }
        }
        any
    }
    /// Roughly how many bytes these realms keep with their code. To be asked
    /// when no script runs.
    pub fn weigh_realms(&mut self, realms: &[RealmId]) -> usize {
        let mut m = self.heap.blank_marker();
        m.keep_to(realms, self.realms.len());
        let mut host = self.host.take();
        let mut round = 0;
        loop {
            self.heap.mark(&mut m);
            if self.trace_reached(&mut m) {
                continue;
            }
            let more = |h: &mut Box<dyn crate::Host>| h.trace_apart(realms, round, &mut m);
            if !host.as_mut().is_some_and(more) {
                break;
            }
            round += 1;
        }
        self.host = host;
        let code = self.funcs.iter().filter(|f| realms.contains(&f.realm));
        self.heap.weigh(&m) + code.map(|f| f.bytes()).sum::<usize>()
    }
    /// Lets go of realms nothing leads to any more, with their code.
    pub(crate) fn sweep_realms(&mut self, m: &Marker) {
        let nothing = Rc::new(Script::new("", "").source(None));
        let mut gone = !self.old_funcs.is_empty();
        for r in 0..self.realms.len() {
            if matches!(self.realms[r], Realm::Free) || m.has_realm(r as RealmId) {
                continue;
            }
            self.realms[r] = Realm::Free;
            gone = true;
            for (i, f) in self.funcs.iter_mut().enumerate() {
                if f.realm == r as RealmId {
                    f.forget(&nothing);
                    self.old_funcs.push(i as u32);
                }
            }
            for module in &mut self.modules {
                if module.realm == r as RealmId {
                    module.forget();
                }
            }
        }
        if gone {
            self.heap.code = self.funcs.iter().map(|f| f.bytes()).sum();
        }
        // Their places can be given away once nothing runs that might look.
        if gone {
            self.evaluated.iter_mut().for_each(|e| *e = None);
            if let Some(codes) = Rc::get_mut(&mut self.codes) {
                for func in self.old_funcs.drain(..) {
                    codes.clear(func);
                    self.dropped.remove(&func);
                    self.free_funcs.push(func);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::{Limits, Vm};

    fn two() -> (Vm, u16) {
        let mut vm = Vm::new(Limits::default());
        let (r, ()) = vm.new_realm(|_| ());
        let other = vm.global_of(r);
        let global = vm.global;
        vm.def_value(global, "other", other.into(), 7);
        (vm, r)
    }
    fn run(vm: &mut Vm, text: &str) -> String {
        match vm.eval_script(text, "test") {
            Ok(v) => vm.describe(v),
            Err(t) => vm.describe(t.value()),
        }
    }

    #[test]
    fn each_realm_has_a_library_and_names_of_its_own() {
        let (mut vm, r) = two();
        assert_eq!(run(&mut vm, "other.Array !== Array"), "true");
        assert_eq!(
            run(&mut vm, "let a = 1; other.eval('typeof a')"),
            "undefined"
        );
        assert_eq!(run(&mut vm, "other.eval('this') === other"), "true");
        assert_eq!(
            run(&mut vm, "other.eval('[]') instanceof other.Array"),
            "true"
        );
        vm.in_realm(r, |vm| {
            assert_eq!(run(vm, "let a = 2; typeof other + a"), "undefined2");
        });
        assert_eq!(run(&mut vm, "a"), "1");
    }
    #[test]
    fn an_error_belongs_to_the_function_that_made_it() {
        let (mut vm, _) = two();
        let text = "
            const kinds = [];
            const f = other.eval('(function (g) { g(); null.x })');
            try { f(() => { try { null.x } catch (e) { kinds.push(e instanceof TypeError) } }) }
            catch (e) { kinds.push(e instanceof other.TypeError) }
            kinds.join()";
        assert_eq!(run(&mut vm, text), "true,true");
    }
    #[test]
    fn generators_and_promises_work_across_realms() {
        let (mut vm, _) = two();
        let text = "
            const g = other.eval('(function* () { yield* [1, 2]; return 3 })');
            const log = [...g()];
            const wait = other.eval('(async function (p) { return (await p) + 1 })');
            (async () => log.push(await wait(Promise.resolve(6)), await wait(7)))();
            log.join()";
        assert_eq!(run(&mut vm, text), "1,2");
        vm.run_jobs().map_err(|_| ()).expect("nothing stops them");
        assert_eq!(run(&mut vm, "log.join()"), "1,2,7,8");
    }
    #[test]
    fn a_realm_goes_when_the_last_of_its_objects_does() {
        let (mut vm, r) = two();
        run(
            &mut vm,
            "var f = other.eval('(function f() { return [] })'); f(); other = null",
        );
        vm.collect_garbage();
        assert!(vm.has_realm(r));
        assert_eq!(run(&mut vm, "f() instanceof Array"), "false");
        let funcs = vm.funcs.len();
        run(&mut vm, "f = null");
        vm.collect_garbage();
        assert!(!vm.has_realm(r));
        assert_eq!(run(&mut vm, "typeof f"), "object");
        assert_eq!(vm.new_realm(|_| ()).0, r);
        assert!(vm.funcs.len() <= funcs + 1, "the places are used again");
    }
    #[test]
    fn the_native_functions_of_a_second_realm_are_not_written_down_again() {
        let mut vm = Vm::new(Limits::default());
        let before = vm.natives.len();
        vm.new_realm(|_| ());
        assert_eq!(vm.natives.len(), before);
    }
    #[test]
    fn what_stands_before_a_global_object_is_what_scripts_see() {
        let (mut vm, r) = two();
        let front = vm.in_realm(r, |vm| {
            let front = vm.new_stand_in(vm.global, |vm, o| Ok(vm.stand_in_target(o).unwrap_or(o)));
            vm.set_global_this(front.into());
            front
        });
        let global = vm.global;
        vm.def_value(global, "front", front.into(), 7);
        assert_eq!(run(&mut vm, "front.eval('this') === front"), "true");
        assert_eq!(run(&mut vm, "front.eval('globalThis') === front"), "true");
        assert_eq!(run(&mut vm, "front.eval('var x = 5'); front.x"), "5");
        assert_eq!(run(&mut vm, "front.y = 6; front.eval('y')"), "6");
        assert_eq!(
            run(
                &mut vm,
                "front.eval('(function () { return this })()') === front"
            ),
            "true"
        );
        assert_eq!(run(&mut vm, "Reflect.preventExtensions(front)"), "false");
    }
}
