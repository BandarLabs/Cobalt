//! A module in a page, with all that it asks for made by the page's scripts:
//! each of its functions is called, and what it gives is looked at. It may
//! fail in any way a script can see. It may not take the page down, run on
//! after its time, or leave a script with memory that is gone.
#![no_main]

use kobo_page::live::{LivePage, Options};
use kobo_page::net::Offline;
use libfuzzer_sys::arbitrary::{Arbitrary, Result, Unstructured};
use libfuzzer_sys::fuzz_target;
use std::fmt::Write;
use std::time::{Duration, Instant};
use wasm_smith::Config;

/// What the scripts and the module of a page may take together, in seconds.
const PATIENCE: Duration = Duration::from_secs(2);
/// A build that checks every access is slow to notice.
const LATE: Duration = Duration::from_secs(15);

#[derive(Debug)]
struct Made(Vec<u8>);
impl<'a> Arbitrary<'a> for Made {
    fn arbitrary(u: &mut Unstructured<'a>) -> Result<Made> {
        // One that asks for something mostly gets what does not fit it, which
        // ends it before any of it runs. So only every fourth one asks.
        let max_imports = if u.ratio(1, 4)? { 3 } else { 0 };
        let config = Config {
            max_imports,
            min_imports: 0,
            min_funcs: 3,
            max_funcs: 40,
            // Started by the page alone, as most that start themselves end at
            // once and are never called.
            allow_start_export: false,
            // Everything it has can be reached from the page.
            export_everything: true,
            max_memories: 2,
            max_memory32_bytes: 64 << 16,
            memory64_enabled: false,
            custom_page_sizes_enabled: false,
            exceptions_enabled: false,
            gc_enabled: false,
            threads_enabled: false,
            shared_everything_threads_enabled: false,
            ..Config::arbitrary(u)?
        };
        Ok(Made(wasm_smith::Module::new(config, u)?.to_bytes()))
    }
}

const USE: &str = "
    const kinds = {
        function: () => (...a) => { seen.push(a.length); return a[0] },
        global: g => { for (const [value, zero] of [['i32', 0], ['i64', 0n], ['f32', 0], ['f64', 0],
            ['externref', null], ['anyfunc', null]]) for (const mutable of [false, true])
            made.push(tried(() => new WebAssembly.Global({ value, mutable }, zero))); return made.pop() },
        memory: () => new WebAssembly.Memory({ initial: 1, maximum: 64 }),
        table: () => new WebAssembly.Table({ element: 'anyfunc', initial: 1 }),
    };
    const seen = [], made = [];
    const tried = f => { try { return f() } catch (e) { return String(e) } };
    const module = new WebAssembly.Module(bytes);
    const env = {};
    for (const { module: m, name, kind } of WebAssembly.Module.imports(module))
        (env[m] ??= {})[name] = tried(kinds[kind]);
    const x = tried(() => new WebAssembly.Instance(module, env)).exports ?? {};
    for (let round = 0; round < 2; round++) for (const [name, it] of Object.entries(x)) {
        if (typeof it === 'function')
            for (const n of [0, 1, -1, 2 ** 31, NaN]) {
                tried(() => it(...Array(it.length).fill(n)));
                tried(() => it(...Array(it.length).fill(BigInt.asIntN(64, BigInt(n || 0)))));
            }
        else if (it instanceof WebAssembly.Memory) {
            const old = new Uint8Array(it.buffer);
            tried(() => it.grow(1));
            tried(() => { old[0] = 1; new Uint8Array(it.buffer).fill(7, 0, 64) });
        } else if (it instanceof WebAssembly.Table)
            tried(() => { it.grow(1); it.set(0, it.get(it.length - 1)) });
        else tried(() => { it.value = it.value });
    }
    seen.length";

fuzz_target!(|made: Made| {
    let start = Instant::now();
    let options = Options {
        heap: 32 << 20,
        patience: PATIENCE,
        ..Options::default()
    };
    let mut page = LivePage::new("https://example.org/", options, Box::new(Offline::new()));
    page.read("<!DOCTYPE html><p>words</p>");
    page.end();
    let mut code = String::from("const bytes = new Uint8Array([");
    for b in &made.0 {
        let _ = write!(code, "{b},");
    }
    code.push_str("]);");
    code.push_str(USE);
    // Whatever it says, it has to be there to say it.
    let _ = page.eval(&code);
    page.run(Duration::from_millis(20));
    let _ = page.eval("document.body.textContent");
    drop(page);
    let took = start.elapsed();
    assert!(took < PATIENCE * 4 + LATE, "it ran for {took:?}");
});
