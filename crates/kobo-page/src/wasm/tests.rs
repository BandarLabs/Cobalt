//! Modules in a page.

use crate::live::{LivePage, Options};
use crate::net::Offline;
use std::time::Duration;

/// A module with one of everything. Its source is in `tests.wat`.
const MODULE: &str = include_str!("tests.hex");

fn page() -> LivePage {
    // A busy computer is no reason to end what the page has asked for.
    page_with(Duration::from_secs(600))
}
fn page_with(patience: Duration) -> LivePage {
    let net = Box::new(Offline::new());
    let options = Options {
        patience,
        ..Options::default()
    };
    let mut p = LivePage::new("https://example.org/", options, net);
    p.read("<!DOCTYPE html><p>words</p>");
    p.end();
    p.run(Duration::from_millis(200));
    let bytes = format!(
        "var bytes = Uint8Array.from('{}'.match(/../g), h => parseInt(h, 16));",
        MODULE.trim()
    );
    let code = "var log = [], twice = n => n * 2;
        var env = { base: 9, twice: n => twice(n), pair: (a, b) => [b * 2, Number(a) + 1],
            first: () => log.push('first') };
        var module = new WebAssembly.Module(bytes);
        var x = new WebAssembly.Instance(module, { env }).exports;
        var tried = f => { try { return f() } catch (e) { return e.name + ': ' + e.message } }; 0";
    said(&mut p, &(bytes + code));
    p
}
fn said(p: &mut LivePage, code: &str) -> String {
    p.eval(code).expect("the page answers")
}

#[test]
fn exported_functions_have_the_module_index_as_their_name() {
    let mut p = page();
    // Three imported functions and an unexported start precede add1.
    // Its table entry must keep both the name and the object identity.
    let r = said(
        &mut p,
        "let d = Object.getOwnPropertyDescriptor(x.add1, 'name');
         [d.value,d.writable,d.enumerable,d.configurable,x.add1.length,
          x.add1===x.table.get(0),x.both.name,x.again.name].join()",
    );
    assert_eq!(r, "4,false,false,true,1,true,5,0");
}

#[test]
fn a_module_and_a_script_call_each_other() {
    let mut p = page();
    let r = said(
        &mut p,
        "[x.add1(4), x.both(5), x.through(0, 6), x.through(1, 7), x.again(8)].join()",
    );
    assert_eq!(r, "5,11,7,14,16");
    assert_eq!(
        said(&mut p, "log.join() + x.pairs(41n, 1.5).join()"),
        "first3,42"
    );
    assert_eq!(
        said(&mut p, "x.long(2n ** 63n - 1n) === -(2n ** 63n)"),
        "true"
    );
    // A script that is called may call the module, and so on.
    let r = "twice = n => n ? x.both(n - 1) : 100; x.both(5)";
    assert_eq!(said(&mut p, r), "106");
    // What a script throws goes through the module.
    let r = "twice = () => { throw new RangeError('no') }; tried(() => x.both(1))";
    assert_eq!(said(&mut p, r), "RangeError: no");
    assert_eq!(
        said(
            &mut p,
            "x.add1.length + typeof x.add1 + (x.table.get(0) === x.add1)"
        ),
        "1functiontrue"
    );
}
#[test]
fn both_see_the_same_memory() {
    let mut p = page();
    let r = "var b = x.memory.buffer, u = new Uint8Array(b);
        u[100] = 7; [u[0], String.fromCharCode(...u.subarray(16, 21)), x.peek(100), b === x.memory.buffer].join()";
    assert_eq!(said(&mut p, r), "9,hello,7,true");
    // Once it has grown the old buffer is empty, and what was in it is there.
    let r = "[x.grow(1), b.byteLength, u.length, x.memory.buffer.byteLength,
        new Uint8Array(x.memory.buffer)[100], x.memory.grow(1), x.memory.buffer.byteLength, x.grow(5)].join()";
    assert_eq!(said(&mut p, r), "1,0,0,131072,7,2,196608,-1");
    // It cannot be taken away from the module.
    assert!(said(
        &mut p,
        "tried(() => structuredClone(0, { transfer: [x.memory.buffer] }))"
    )
    .contains("DataCloneError"));
    assert!(said(&mut p, "tried(() => x.memory.buffer.transfer())").starts_with("TypeError"));
    let r = "var m = new WebAssembly.Memory({ initial: 1, maximum: 2 });
        new Uint8Array(m.buffer)[3] = 4; [m.grow(1), new Uint8Array(m.buffer)[3], tried(() => m.grow(1)).slice(0, 10)].join()";
    assert_eq!(said(&mut p, r), "1,4,RangeError");
}
#[test]
fn a_module_that_asks_for_too_much_memory_is_told_so() {
    let mut p = page();
    // `(memory 1)`, which names no most, and a function that lets it grow.
    let r = "var g = new WebAssembly.Instance(new WebAssembly.Module(new Uint8Array([
        0, 97, 115, 109, 1, 0, 0, 0, 1, 6, 1, 96, 1, 127, 1, 127, 3, 2, 1, 0, 5, 3, 1, 0, 1,
        7, 5, 1, 1, 103, 0, 0, 10, 8, 1, 6, 0, 32, 0, 64, 0, 11]))).exports.g;
        [g(16384), g(65535), g(-1), g(1), g(16383), g(0)].join()";
    assert_eq!(said(&mut p, r), "-1,-1,-1,1,-1,2");
}
#[test]
fn tables_globals_and_values_of_scripts_are_held() {
    let mut p = page();
    let r = "x.count.value = 6; x.table.set(2, x.add1);
        [x.count.value, +x.count, x.table.length, x.through(2, 1), x.table.get(1) === x.again,
         tried(() => x.table.set(0, () => 1)).slice(0, 9), tried(() => x.table.get(3)).slice(0, 10)].join()";
    assert_eq!(said(&mut p, r), "6,6,3,2,true,TypeError,RangeError");
    let r = "var o = { a: 1 }; x.keep(o);
        [x.same(o) === o, x.same('text'), x.same(null), x.same(undefined), x.refs.get(0) === o, x.refs.get(1)].join()";
    assert_eq!(said(&mut p, r), "true,text,,,true,");
    let r = "var g = new WebAssembly.Global({ value: 'i64', mutable: true }, 5n); g.value++; String(g.value)";
    assert_eq!(said(&mut p, r), "6");
}
#[test]
fn what_goes_wrong_has_a_name() {
    let mut p = page();
    for (code, says) in [
        ("x.fail()", "RuntimeError: unreachable"),
        (
            "x.peek(1 << 20)",
            "RuntimeError: memory access out of bounds",
        ),
        (
            "x.through(2, 1)",
            "RuntimeError: null function or function signature mismatch",
        ),
        ("x.deep()", "RangeError: Maximum call stack size exceeded"),
        ("new WebAssembly.Module(new Uint8Array(3))", "CompileError"),
        ("new WebAssembly.Module(7)", "TypeError"),
        ("new WebAssembly.Instance(module)", "TypeError"),
        (
            "new WebAssembly.Instance(module, { env: { ...env, twice: 1 } })",
            "LinkError: Import #0",
        ),
        (
            "new WebAssembly.Instance(module, { env: { ...env, base: 1n } })",
            "LinkError",
        ),
    ] {
        let r = said(&mut p, &format!("tried(() => {code})"));
        assert!(r.starts_with(says), "{code}: {r}");
    }
    let r = "var e = tried(() => 0) || new WebAssembly.RuntimeError('a');
        [e instanceof Error, e instanceof WebAssembly.RuntimeError, WebAssembly.validate(bytes),
         WebAssembly.validate(new Uint8Array(9)), Object.isFrozen(x), String(WebAssembly), String(module),
         WebAssembly.Module.name, 'Module' in window, 'WebAssembly.Module' in window].join()";
    let r = said(&mut p, r);
    assert_eq!(r, "true,true,true,false,true,[object WebAssembly],[object WebAssembly.Module],Module,false,false");
}
#[test]
fn imports_are_read_in_declaration_order_and_linked_by_kind() {
    let mut p = page();
    // (import "a" "g" (global i32)) (import "a" "f" (func (result i32)))
    // Re-export both to check the link order as well as the getter order.
    let code = r#"
        var mixed = new WebAssembly.Module(new Uint8Array([
            0,97,115,109,1,0,0,0, 1,5,1,96,0,1,127,
            2,14,2, 1,97,1,103,3,127,0, 1,97,1,102,0,0,
            7,9,2, 1,103,3,0, 1,102,0,0
        ]));
        var reads = [];
        var got = new WebAssembly.Instance(mixed, {get a() {
            reads.push('a');
            return {get g() { reads.push('g'); return 7 },
                    get f() { reads.push('f'); return () => 42 }};
        }}).exports;
        [WebAssembly.Module.imports(mixed).map(i => i.name).join(''),
         reads.join(''), got.g.value, got.f()].join()
    "#;
    assert_eq!(said(&mut p, code), "gf,agaf,7,42");
}

#[test]
fn only_instantiation_from_bytes_waits_to_read_imports() {
    let mut p = page();
    let r = said(
        &mut p,
        "var order = [], answer = 0, failed = false;
         const imports = label => ({ get env() { order.push(label); return env; } });
         WebAssembly.instantiate(bytes, imports('bytes')).then(r => answer = r.instance.exports.add1(3));
         WebAssembly.instantiate(module, imports('module'));
         WebAssembly.instantiate(bytes, { get env() { throw 42; } }).catch(e => failed = e === 42);
         Promise.resolve().then(() => order.push('tick'));
         bytes.fill(0);
         order.join()",
    );
    assert_eq!(r, "module,module,module,module");
    p.vm.collect_garbage();
    p.run(Duration::from_millis(200));
    assert_eq!(
        said(&mut p, "[...order,answer,failed].join()"),
        "module,module,module,module,tick,bytes,bytes,bytes,bytes,4,true"
    );
}

#[test]
fn a_module_tells_what_is_in_it_and_promises_give_the_same() {
    let mut p = page();
    let r = "WebAssembly.Module.imports(module).map(i => i.module + i.name + i.kind).join()";
    let r = said(&mut p, r);
    assert_eq!(
        r,
        "envtwicefunction,envpairfunction,envfirstfunction,envbaseglobal"
    );
    let r = "WebAssembly.Module.exports(module).slice(0, 5).map(i => i.name + ':' + i.kind).join() + Object.keys(x).length";
    let r = said(&mut p, r);
    assert_eq!(
        r,
        "memory:memory,table:table,refs:table,count:global,add1:function18"
    );
    let r = "var got = [], as = type => new Response(bytes, { headers: { 'content-type': type } });
        WebAssembly.instantiate(bytes, { env }).then(r => got.push(r.instance.exports.add1(1), r.module instanceof WebAssembly.Module));
        WebAssembly.instantiate(module, { env }).then(i => got.push(i.exports.add1(2)));
        WebAssembly.compile(new Uint8Array(1)).catch(e => got.push(e.name));
        WebAssembly.instantiateStreaming(as('application/wasm'), { env }).then(r => got.push(r.instance.exports.add1(3)));
        WebAssembly.compileStreaming(Promise.resolve(as('text/plain'))).catch(e => got.push(e.name)); 0";
    said(&mut p, r);
    p.run(Duration::from_millis(200));
    assert_eq!(
        said(&mut p, "got.sort().join()"),
        "2,3,4,CompileError,TypeError,true"
    );
}
#[test]
fn a_module_that_never_ends_is_stopped_and_a_long_one_is_not() {
    let mut p = page_with(Options::default().patience);
    // As many turns as take more than one slice.
    assert_eq!(said(&mut p, "x.sum(2000000)"), "-1453759936");
    let start = std::time::Instant::now();
    let r = p.eval("x.forever()");
    assert!(r.is_err(), "{r:?}");
    assert!(start.elapsed() < Duration::from_secs(60));
}
#[test]
fn memory_with_nobody_left_to_see_it_is_cleaned_up_without_harm() {
    let mut p = page();
    let r = "for (var i = 0; i < 40; i++) {
            var y = new WebAssembly.Instance(module, { env }).exports;
            new Uint8Array(y.memory.buffer)[50] = i; y.grow(1);
            var z = Array.from({ length: 2000 }, () => [i]);
        }
        [y.peek(50), x.peek(50), x.add1(1)].join()";
    assert_eq!(said(&mut p, r), "39,0,2");
}
/// How many memories there are, and how large they are together.
fn memories(p: &mut LivePage) -> (usize, usize) {
    p.vm.collect_garbage();
    let all = &super::wasm(&mut p.vm).memories;
    let all = all.iter().flatten().map(super::Lent::len);
    (all.clone().count(), all.sum())
}
#[test]
fn memory_that_no_script_can_come_to_is_given_back_while_the_page_is_open() {
    let mut p = page();
    assert_eq!(memories(&mut p), (1, 65_536));
    let r = "for (var i = 0; i < 50; i++) {
            let y = new WebAssembly.Instance(module, { env: { ...env, twice: () => y } }).exports;
            y.keep({ y }); y.table.set(0, y.add1); y.grow(1);
            let m = new WebAssembly.Memory({ initial: 1 });
            new Uint8Array(m.buffer)[9] = 7;
        } 0";
    said(&mut p, r);
    assert_eq!(memories(&mut p), (1, 65_536));
    // Not only when somebody asks: what comes of it is seen, and looked for.
    let r = "for (var i = 0; i < 40; i++) new WebAssembly.Memory({ initial: 64 }); 0";
    said(&mut p, r);
    let all = &super::wasm(&mut p.vm).memories;
    let left = all.iter().flatten().count();
    assert!(left < 20, "{left} of 40 are still there");
    assert_eq!(said(&mut p, "[x.add1(1), x.peek(16)].join()"), "2,104");
}
#[test]
fn whatever_a_script_has_left_of_a_module_keeps_all_that_goes_with_it() {
    let another = "var y = new WebAssembly.Instance(module, { env }).exports;
        new Uint8Array(y.memory.buffer)[100] = 7;";
    for (keeps, then, is) in [
        ("y.peek", "kept(100)", "7"),
        ("y.memory", "new Uint8Array(kept.buffer)[100]", "7"),
        ("y.memory.buffer", "new Uint8Array(kept)[100]", "7"),
        ("new Uint8Array(y.memory.buffer, 100, 1)", "kept[0]", "7"),
        ("(y.table.set(1, y.peek), y.table)", "kept.get(1)(100)", "7"),
        // Another module has it, or a table that is no module's own.
        (
            "(x.table.set(2, y.peek), 0)",
            "x.table.get(2)(100) + x.through(2, 99)",
            "7",
        ),
        (
            "(() => { var t = new WebAssembly.Table({ element: 'anyfunc', initial: 1 });
                t.set(0, y.peek); return t })()",
            "kept.get(0)(100)",
            "7",
        ),
        (
            "(y.keep({ deep: y.peek }), y.refs)",
            "kept.get(0).deep(100)",
            "7",
        ),
    ] {
        let mut p = page();
        said(
            &mut p,
            &format!("{another} var kept = {keeps}; y = null; 0"),
        );
        assert_eq!(memories(&mut p).0, 2, "{keeps}");
        assert_eq!(said(&mut p, then), is, "{keeps}");
        said(&mut p, "kept = null; x.table.set(2, null); 0");
        // What was handed to a module that is still there stays with it.
        let left = if keeps.starts_with("(x.") { 2 } else { 1 };
        assert_eq!(memories(&mut p).0, left, "{keeps}");
    }
}
#[test]
fn a_collection_at_any_moment_takes_nothing_that_is_at_work() {
    let mut is = String::new();
    for seed in 0..40 {
        let mut p = page();
        p.vm.collect_at_random = (seed > 0).then_some((seed * 0x9e37_79b9, 400));
        let r = "var all = [];
            twice = n => n > 0 ? new WebAssembly.Instance(module, { env }).exports.both(n - 1) : 3;
            for (let i = 0; i < 6; i++) {
                let y = new WebAssembly.Instance(module, { env }).exports;
                new Uint8Array(y.memory.buffer)[60] = i + 1; y.grow(1);
                let t = [y.both(2), y.peek(60)];
                let m = new WebAssembly.Memory({ initial: 1 }), u = new Uint8Array(m.buffer); u[5] = i;
                y.keep({ t }); all.push(t.join() + u[5] + y.same(t).length);
            } all.join(' ')";
        let r = said(&mut p, r);
        if seed == 0 {
            is.clone_from(&r);
        }
        assert_eq!(r, is, "seed {seed}");
        assert!(r.starts_with("6,102 6,212 "), "{r}");
    }
}
#[test]
fn a_worker_has_it_too() {
    let mut p = page();
    let r = "var got = '', code = `onmessage = e => {
            var env = { base: 1, twice: n => n * 2, pair: () => [1, 1], first: () => {} };
            WebAssembly.instantiate(e.data, { env }).then(r => postMessage(r.instance.exports.both(4)),
                e => postMessage(String(e)));
        }`;
        var w = new Worker(URL.createObjectURL(new Blob([code])));
        w.onmessage = e => got = e.data; w.onerror = e => got = e.message; w.postMessage(bytes); 0";
    said(&mut p, r);
    for _ in 0..50 {
        p.run(Duration::from_millis(50));
    }
    assert_eq!(said(&mut p, "got"), "9");
}

#[test]
fn a_table_that_may_not_grow_that_far_stays_as_it_was() {
    let mut p = page();
    let r = "var t = new WebAssembly.Table({ element: 'externref', initial: 2 }, 'a');
        [tried(() => t.grow(10000000)).slice(0, 10), t.length, t.get(1), t.grow(3, 'b'), t.length, t.get(4)].join()";
    assert_eq!(said(&mut p, r), "RangeError,2,a,2,5,b");
}

#[test]
fn table_indices_follow_the_address_type() {
    let mut p = page();
    let r = "var wide = new WebAssembly.Table({element:'externref', address:'i64', initial:1n, maximum:3n}, 'a');
        var small = new WebAssembly.Table({element:'anyfunc', initial:1});
        wide.set(0n,'b');
        [typeof wide.length, wide.get(0n), wide.grow(2n,'c') === 1n, wide.length === 3n,
         wide.get('2'), typeof small.length, small.grow(0) === 1,
         wide.get({valueOf(){return 0n}})].join()";
    assert_eq!(said(&mut p, r), "bigint,b,true,true,c,number,true,b");
}

#[test]
fn wide_table_indices_cannot_wrap_or_bypass_the_limit() {
    let mut p = page();
    let r = "var wide = new WebAssembly.Table({element:'externref', address:'i64', initial:1n}, 'safe');
        function error(f){try{f();return 'none'}catch(e){return e.name}}
        [error(()=>wide.set(4294967296n,'bad')), wide.get(0n),
         error(()=>wide.grow(18446744073709551615n)), wide.length === 1n,
         error(()=>wide.get(-1n)), error(()=>wide.get(18446744073709551616n)),
         error(()=>wide.get(0)), error(()=>wide.grow(1)),
         error(()=>new WebAssembly.Table({element:'anyfunc',address:'i32',initial:1n})),
         error(()=>new WebAssembly.Table({element:'anyfunc',address:'x',initial:1})),
         error(()=>new WebAssembly.Table({element:'anyfunc',address:'i64',initial:3n,maximum:2n})),
         error(()=>new WebAssembly.Table({element:'anyfunc',address:'i64',initial:10000001n}))].join()";
    assert_eq!(said(&mut p,r), "RangeError,safe,RangeError,true,TypeError,TypeError,TypeError,TypeError,TypeError,TypeError,RangeError,RangeError");
}

/// `(module (import "env" "any" (func (param anyref) (result anyref)))
///   (import "env" "eq" (func (param eqref) (result eqref)))
///   (func (export "any") (param anyref) (result anyref) (call 0 (local.get 0)))
///   (func (export "eq") (param eqref) (result eqref) (call 1 (local.get 0)))
///   (func (export "none") (result anyref) (ref.null any))
///   (export "same" (func 1)))`
const CARRIER: &str = "0061736d01000000010f0360016e016e60016d016d6000016e02140203656e7603616e79000003656e760265710001030403000102071a0403616e7900020265710003046e6f6e6500040473616d6500010a14030600200010000b0600200010010b0400d06e0b";

/// A module that hands one value of a type on to `env.f`.
fn taker(ty: u8) -> String {
    format!("0061736d010000000106016001{ty:02x}01{ty:02x}02090103656e760166000003020100070501016700010a08010600200010000b", ty = ty)
}
const WITH: &str = "var made = h => Uint8Array.from(h.match(/../g), b => parseInt(b, 16));
    var with_env = (h, env) => new WebAssembly.Instance(new WebAssembly.Module(made(h)), { env }).exports;";

#[test]
fn a_module_hands_on_references_to_anything_and_to_what_can_be_compared() {
    let mut p = page();
    let r = format!(
        "{WITH} var seen = [], o = {{}}, back = v => v;
        var y = with_env('{CARRIER}', {{ any: v => (seen.push(v), back(v)), eq: v => back(v) }});
        [WebAssembly.validate(made('{CARRIER}')), y.any(o) === o, y.any('a'), y.any(undefined),
         y.any(1.5), 1 / y.any(-0), y.any(null), y.none(), seen[0] === o].join()"
    );
    assert_eq!(said(&mut p, &r), "true,true,a,,1.5,Infinity,,,true");
    // Both ways, only what can be compared is let in.
    let r = "var no = f => { try { return String(f()) } catch (e) { return e.name } };
        var tries = [() => y.eq(7), () => y.eq(null), () => y.eq(-(2 ** 30)), () => y.eq(2 ** 30),
            () => y.eq(1.5), () => y.eq(o), () => y.eq(), () => y.eq('1')];
        var given = tries.map(no);
        back = () => o;
        [...given, no(() => y.eq(1)), y.any(1) === o].join()";
    assert_eq!(
        said(&mut p, r),
        "7,null,-1073741824,TypeError,TypeError,TypeError,TypeError,TypeError,TypeError,true"
    );
}
#[test]
fn a_function_is_only_given_to_a_module_that_has_the_same_references_in_mind() {
    let mut p = page();
    let [any, eq, other] = [0x6e, 0x6d, 0x6f].map(taker);
    let r = format!(
        "{WITH} var y = with_env('{CARRIER}', {{ any: v => v, eq: v => v }});
        var fits = (h, f) => {{ try {{ return with_env(h, {{ f }}).g(3) }} catch (e) {{ return e.name }} }};
        [['{any}', y.any], ['{eq}', y.eq], ['{eq}', y.same], ['{other}', x.same],
         ['{eq}', y.any], ['{any}', y.eq], ['{other}', y.any], ['{any}', x.same]].map(a => fits(...a)).join()"
    );
    assert_eq!(
        said(&mut p, &r),
        "3,3,3,3,LinkError,LinkError,LinkError,LinkError"
    );
}
