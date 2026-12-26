//! `export defer { name } from "x"`: a module that is only looked for, linked
//! and run when somebody imports one of the names. Who imports all names at
//! once has the modules behind them found and linked, and run when a name is
//! looked up.

use super::{ExportEntry, Module, ModuleKind, Phase, Search, Vm};
use crate::ast::ModuleInfo;
use crate::atom::Atom;
use crate::data::Kind;
use crate::value::{Obj, Res};
use std::collections::HashSet;
use std::rc::Rc;

/// Something in the graph to follow.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Want {
    Module(u32),
    /// A name of a module, or all of them.
    Name(u32, Option<Atom>),
}

/// Which names a module takes through one of its requests, and whether it
/// takes the module as a whole somewhere.
fn taken(info: &ModuleInfo, request: u32) -> (Vec<Atom>, bool) {
    let imports = info.imports.iter().map(|i| (i.request, i.name));
    let exports = info.exports.iter().filter_map(|e| match *e {
        ExportEntry::Indirect { request, from, .. } => Some((request, from)),
        _ => None,
    });
    let (mut names, mut whole) = (Vec::new(), false);
    for (_, name) in imports.chain(exports).filter(|t| t.0 == request) {
        if name.is_none() {
            whole = true;
        } else {
            names.push(name);
        }
    }
    (names, whole)
}

impl Module {
    fn is_late(&self, request: u32) -> bool {
        self.info.requests[request as usize].phase == Phase::WhenNamed
    }
}

impl Vm {
    /// The module behind a request, unless it is of the late kind and nobody
    /// has asked for it.
    pub(super) fn answered(&self, m: u32, request: u32) -> Option<u32> {
        let module = &self.modules[m as usize];
        match module.requests[request as usize] {
            None if module.is_late(request) => None,
            to => Some(to.unwrap_or(m)),
        }
    }

    /// All modules that a module needs, late ones included where a name of
    /// theirs is imported. `all` when every name of `from` itself is wanted.
    /// With `load`, those not known yet are looked for.
    pub(super) fn late_graph(&mut self, from: u32, all: bool, load: bool) -> Res<Vec<u32>> {
        let mut order = Vec::new();
        let mut look = vec![Want::Module(from)];
        if all {
            look.push(Want::Name(from, None));
        }
        let mut seen: HashSet<Want> = look.iter().copied().collect();
        let mut at = 0;
        while at < look.len() {
            let want = look[at];
            at += 1;
            let mut more = Vec::new();
            match want {
                Want::Module(m) => {
                    order.push(m);
                    let info = Rc::clone(&self.module(m).info);
                    for (i, r) in info.requests.iter().enumerate() {
                        let i = i as u32;
                        if r.phase == Phase::WhenNamed {
                            continue;
                        }
                        let Some(to) = self.answer(m, i, load)? else {
                            continue;
                        };
                        if r.phase == Phase::Source {
                            continue;
                        }
                        more.push(Want::Module(to));
                        let (names, whole) = taken(&info, i);
                        more.extend(names.into_iter().map(|n| Want::Name(to, Some(n))));
                        if whole {
                            more.push(Want::Name(to, None));
                        }
                    }
                }
                Want::Name(m, name) => {
                    let info = Rc::clone(&self.module(m).info);
                    for e in &info.exports {
                        match *e {
                            ExportEntry::Indirect {
                                name: n,
                                request,
                                from,
                            } if name.map_or(true, |name| name == n)
                                && self.module(m).is_late(request) =>
                            {
                                if let Some(to) = self.answer(m, request, load)? {
                                    more.push(Want::Module(to));
                                    more.push(Want::Name(to, Some(from)));
                                }
                            }
                            ExportEntry::Star { request } if name != Some(Atom::DEFAULT) => {
                                if let Some(to) = self.answer(m, request, load)? {
                                    more.push(Want::Name(to, name));
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }
            look.extend(more.into_iter().filter(|w| seen.insert(*w)));
        }
        Ok(order)
    }
    fn answer(&mut self, m: u32, request: u32, load: bool) -> Res<Option<u32>> {
        let known = self.module(m).requests[request as usize];
        if known.is_some() || !load {
            return Ok(known);
        }
        self.look_for(m, request as usize).map(Some)
    }

    /// The late modules on the way from a name to what it stands for.
    pub(super) fn late_behind(&mut self, m: u32, name: Atom) -> Vec<u32> {
        let mut found = Vec::new();
        let mut look = vec![(m, name)];
        let mut at = 0;
        while at < look.len() {
            let (m, name) = look[at];
            at += 1;
            if self.module(m).kind != ModuleKind::JavaScript {
                continue;
            }
            let info = Rc::clone(&self.module(m).info);
            let own = info.exports.iter().find(|e| match **e {
                ExportEntry::Local { name: n, .. } | ExportEntry::Indirect { name: n, .. } => {
                    n == name
                }
                ExportEntry::Star { .. } => false,
            });
            let mut more = Vec::new();
            match own {
                Some(&ExportEntry::Indirect { request, from, .. }) => {
                    if self.module(m).is_late(request) {
                        if let Some(to) = self.answered(m, request) {
                            found.push(to);
                            more.push((to, from));
                        }
                    }
                }
                Some(_) => {}
                None if name == Atom::DEFAULT => {}
                None => {
                    for e in &info.exports {
                        if let ExportEntry::Star { request } = *e {
                            let to = self.request(m, request);
                            let leads = self.find_export(to, name, &mut Vec::new());
                            if matches!(leads, Search::Found(_)) {
                                more.push((to, name));
                            }
                        }
                    }
                }
            }
            for w in more {
                if !look.contains(&w) {
                    look.push(w);
                }
            }
        }
        found
    }
    /// The late modules that have to run with `m` because it imports a name
    /// of theirs through a request.
    pub(super) fn late_needed(&mut self, m: u32, request: u32) -> Vec<u32> {
        let info = Rc::clone(&self.module(m).info);
        let to = self.request(m, request);
        let names = taken(&info, request).0;
        names
            .into_iter()
            .flat_map(|n| self.late_behind(to, n))
            .collect()
    }
    /// What has to run ahead for a module whose names are all taken at once:
    /// whatever cannot run at the moment somebody looks.
    pub(super) fn late_waiting(&mut self, m: u32) -> Vec<u32> {
        let mut names = Vec::new();
        self.export_names(m, &mut names, &mut Vec::new());
        let mut found = Vec::new();
        for n in names {
            for to in self.late_behind(m, n) {
                found.extend(self.that_wait(to));
            }
        }
        found
    }
    pub(super) fn takes_all(&mut self, m: u32, request: u32) -> bool {
        taken(&self.module(m).info, request).1
    }

    /// Runs what is behind a name of a namespace before its value is read.
    pub(crate) fn run_late(&mut self, o: Obj, key: Atom) -> Res<()> {
        let Kind::Namespace(ns) = &self.heap.obj(o).kind else {
            return Ok(());
        };
        let m = ns.module;
        for to in self.late_behind(m, key) {
            self.run_now(to)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use crate::vm::{Loaded, ModuleKind};
    use crate::{Limits, Value, Vm};
    use std::cell::RefCell;
    use std::rc::Rc;

    /// Runs `main` and gives what the modules logged, and which were read.
    fn run(files: &'static [(&str, &str)], main: &str) -> (String, String) {
        let mut vm = Vm::new(Limits::default());
        let asked = Rc::new(RefCell::new(Vec::new()));
        let log = Rc::clone(&asked);
        vm.loader = Some(Box::new(move |_, name, _| {
            log.borrow_mut().push(name.to_string());
            let found = files.iter().find(|f| f.0 == name);
            let source = found.ok_or("there is none")?.1.to_string();
            Ok(Loaded {
                name: name.into(),
                source,
                bytes: Vec::new(),
                kind: ModuleKind::JavaScript,
            })
        }));
        let set = vm.eval_script("var log = []", "test");
        assert!(set.is_ok());
        let failed = match vm.eval_module(main, "main") {
            Ok(_) => vm.run_jobs().err(),
            Err(t) => Some(t),
        };
        let said = match failed {
            Some(t) => vm.describe(t.value()),
            None => {
                let v = vm.eval_script("log.join()", "test");
                vm.describe(v.unwrap_or(Value::UNDEFINED))
            }
        };
        let asked = asked.borrow().join(",");
        (said, asked)
    }

    const FILES: &[(&str, &str)] = &[
        (
            "all",
            "log.push('all'); export defer { a, b as c } from 'ab'; \
             export defer { d } from 'd'; export * from 'more'; export let own = 1",
        ),
        ("ab", "log.push('ab'); export let a = 'A', b = 'B'"),
        ("d", "log.push('d'); export let d = 'D'"),
        ("more", "log.push('more'); export defer { e } from 'far'"),
        ("far", "log.push('far'); export defer { e } from 'e'"),
        ("e", "log.push('e'); export let e = 'E'"),
        (
            "gone",
            "export defer { x } from 'nowhere'; export let y = 1",
        ),
        ("slow", "export defer { z } from 'waits'"),
        ("waits", "log.push('waits'); await 0; export let z = 'Z'"),
        ("again", "import { d } from 'all'; log.push(d)"),
    ];

    #[test]
    fn a_deferred_export_is_neither_read_nor_run_until_it_is_imported() {
        let got = run(FILES, "import { own } from 'all'; log.push(own)");
        assert_eq!(got, ("more,all,1".into(), "all,more".into()));
        let got = run(FILES, "import { c } from 'all'; log.push(c)");
        assert_eq!(got, ("more,all,ab,B".into(), "all,more,ab".into()));
        let got = run(FILES, "import { y } from 'gone'; log.push(y)");
        assert_eq!(got.0, "1");
        let got = run(FILES, "import { x } from 'gone'");
        assert_eq!(
            got.0,
            "TypeError: Cannot load module 'nowhere': there is none"
        );
    }
    #[test]
    fn deferred_exports_are_found_through_other_modules() {
        let got = run(FILES, "import { e } from 'all'; log.push(e)");
        assert_eq!(got, ("more,all,far,e,E".into(), "all,more,far,e".into()));
    }
    #[test]
    fn a_later_importer_brings_in_what_the_first_left_out() {
        let got = run(FILES, "import { own } from 'all'; await import('again')");
        assert_eq!(got, ("more,all,d,D".into(), "all,more,again,all,d".into()));
    }
    #[test]
    fn a_namespace_runs_deferred_exports_when_they_are_looked_up() {
        let text = "
            import * as all from 'all';
            log.push(Object.getOwnPropertyNames(all), 'a' in all);
            log.push(all.d); log.push(all.d); log.push(all.e);
            const late = await import('slow');
            log.push('slow', late.z)";
        let (said, asked) = run(FILES, text);
        assert_eq!(said, "more,all,a,c,d,e,own,true,d,D,D,far,e,E,waits,slow,Z");
        assert_eq!(asked, "all,more,ab,d,far,e,slow,waits");
    }
    #[test]
    fn deferred_exports_need_names_and_a_module() {
        for text in [
            "export defer * from 'all'",
            "export defer * as x from 'all'",
            "let a; export defer { a }",
            "export defer let a",
        ] {
            assert!(run(FILES, text).0.starts_with("SyntaxError"), "{text}");
        }
        let text = "import { nope } from 'x'";
        let files = &[("x", "export defer { nope } from 'y'"), ("y", "")];
        assert!(run(files, text).0.starts_with("SyntaxError"));
    }
}
