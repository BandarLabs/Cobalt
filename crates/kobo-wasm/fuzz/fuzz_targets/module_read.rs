//! A module is changed before it is compiled, so that its memory can be lent
//! to scripts. Whatever the interpreter takes as it came, it has to take after
//! that too, with the same things to give: otherwise a page would be told that
//! a good module is broken, or reach another function than it asked for.
#![no_main]

use kobo_wasm::wasmi::{Config, Engine, Module as Compiled};
use kobo_wasm::{Module, OWN, START};
use libfuzzer_sys::arbitrary::{Arbitrary, Unstructured};
use libfuzzer_sys::fuzz_target;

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
});

fn check(bytes: &[u8]) {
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
