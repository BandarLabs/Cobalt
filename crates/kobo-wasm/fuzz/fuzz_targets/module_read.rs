//! A module is changed before it is compiled, so that its memory can be lent
//! to scripts. Whatever the interpreter takes as it came, it has to take after
//! that too, with the same things to give: otherwise a page would be told that
//! a good module is broken, or reach another function than it asked for.
#![no_main]

use kobo_wasm::wasmi::{Config, Engine, Module as Compiled};
use kobo_wasm::{carried, Module, OWN, START};
use libfuzzer_sys::arbitrary::{Arbitrary, Unstructured};
use libfuzzer_sys::fuzz_target;
use wasmparser::{Parser, Payload, TypeRef};

/// As pages have it.
fn engine() -> Engine {
    let mut config = Config::default();
    config
        .consume_fuel(true)
        .wasm_memory64(false)
        .wasm_custom_page_sizes(false);
    Engine::new(&config)
}

fuzz_target!(|data: &[u8]| {
    // Bytes from anywhere, and then a module made of them.
    check(data);
    if let Ok(made) = wasm_smith::Module::arbitrary(&mut Unstructured::new(data)) {
        check(&made.to_bytes());
    }
    // And one that may have references under names the interpreter lacks.
    let wide = wasm_smith::Config {
        gc_enabled: true,
        reference_types_enabled: true,
        max_tables: 0,
        max_globals: 0,
        max_tags: 0,
        ..wasm_smith::Config::default()
    };
    if let Ok(made) = wasm_smith::Module::new(wide, &mut Unstructured::new(data)) {
        renames(&made.to_bytes());
    }
});

/// What goes by other names is as long as it was, and is a good module.
fn renames(bytes: &[u8]) {
    let Some(c) = carried(bytes) else {
        return;
    };
    assert_eq!(c.bytes.len(), bytes.len(), "only names change");
    // It may still refuse what is done with them, but has to say so.
    let _ = Compiled::new(&engine(), &c.bytes);
    if Compiled::new(&engine(), bytes).is_ok() {
        assert_eq!(c.bytes, bytes, "there was nothing to rename");
    }
    // One function may be let out under more than one name.
    let mut functions = 0;
    for part in Parser::new(0).parse_all(bytes) {
        match part.expect("it was read before") {
            Payload::ImportSection(s) => {
                let all = s.into_iter().filter_map(Result::ok);
                functions += all.filter(|i| matches!(i.ty, TypeRef::Func(_))).count();
            }
            Payload::FunctionSection(s) => functions += s.count() as usize,
            _ => {}
        }
    }
    assert_eq!(c.signs.len(), functions, "each function has its sign");
}

fn check(bytes: &[u8]) {
    renames(bytes);
    let changed = Module::read(bytes);
    let engine = engine();
    let Ok(before) = Compiled::new(&engine, bytes) else {
        return;
    };
    let names = |m: &Compiled| {
        let mut all: Vec<String> = m
            .exports()
            .map(|e| format!("{:?} {:?}", e.name(), e.ty()))
            .filter(|e| !e.starts_with(&format!("{START:?} ")))
            .collect();
        all.sort();
        all
    };
    // Names that only this crate gives away. A module that has them already
    // is refused, which hurts nobody.
    let is_ours = before.exports().any(|e| e.name() == START);
    if is_ours || before.imports().any(|i| i.module() == OWN) {
        return;
    }
    let changed = changed.expect("the interpreter reads it");
    let after = match Compiled::new(&engine, &changed.bytes) {
        Ok(after) => after,
        Err(why) => panic!("refused once it was changed: {why}"),
    };
    assert_eq!(names(&before), names(&after), "it gives something else");
    let mut told = changed.exports.clone();
    let mut real: Vec<String> = before.exports().map(|e| e.name().to_owned()).collect();
    told.sort();
    real.sort();
    assert_eq!(told, real, "scripts are told other names");
    assert_eq!(
        changed.starts,
        after.exports().any(|e| e.name() == START),
        "what runs first is lost"
    );
}
