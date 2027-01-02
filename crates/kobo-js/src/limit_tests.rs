//! Scripts that would take all memory or time: each has to be over soon,
//! without a panic, and with no more than its share.

use crate::vm::Limits;
use crate::watch::Ended;
use crate::Vm;
use std::time::{Duration, Instant};

const HEAP: usize = 24 << 20;

/// Runs a script for at most 300 ms and says how it ended.
fn run(script: &str) -> Result<String, Option<Ended>> {
    let mut vm = Vm::new(Limits {
        heap: HEAP,
        ..Limits::default()
    });
    let start = Instant::now();
    vm.set_deadline(Some(start + Duration::from_millis(300)));
    let out = vm.eval_script(script, "a").and_then(|v| {
        vm.run_jobs()?;
        Ok(v)
    });
    let took = start.elapsed();
    assert!(took < Duration::from_secs(3), "{script} took {took:?}");
    assert!(
        vm.heap.bytes < HEAP * 2,
        "{script}: {} bytes",
        vm.heap.bytes
    );
    match out {
        Ok(v) => Ok(vm.describe(v)),
        Err(t) if t.is_stopped() => Err(vm.ended()),
        Err(t) => Ok(vm.describe(t.value())),
    }
}

#[test]
fn integer_suffixes_match_string_conversion_across_inline_boundaries() {
    let mut vm = Vm::new(Limits::default());
    let result = vm
        .eval_script(
            r#"
            for (const prefix of ["", "k", "é", "漢", "12345678901234", "123456789012345"]) {
                for (const n of [0, -0, 9, 10, -15, -2147483648, 2147483647, 1.25]) {
                    if (prefix + n !== prefix.concat(String(n))) throw "wrong suffix";
                }
            }
            "key" + {valueOf() {return -30}}
            "#,
            "keys.js",
        )
        .unwrap();
    assert_eq!(vm.describe(result), "key-30");
}

#[test]
fn discarded_wide_objects_release_their_private_tables() {
    let mut vm = Vm::new(Limits {
        heap: HEAP,
        ..Limits::default()
    });
    vm.eval_script(
        "let src={}; for(let i=0;i<5000;i++)src['k'+i]=i; let result;",
        "setup.js",
    )
    .unwrap();
    for _ in 0..10 {
        let result = vm
            .eval_script(
                "for(let j=0;j<30;j++)result=Object.assign({},src); result.k999",
                "copy.js",
            )
            .unwrap();
        assert_eq!(vm.describe(result), "999");
        vm.collect_garbage();
        assert!(vm.heap_bytes() < HEAP / 2, "{} bytes", vm.heap_bytes());
    }
}

#[test]
fn a_loop_in_native_code_that_never_ends_is_stopped() {
    for script in [
        "Array.from(Array(4294967295))",
        "Array.fromAsync({ length: 2 ** 32 - 1 })",
        "new Set([1]).union({ size: 1, has() {}, keys: () => ({ next: () => ({ value: 1 }) }) })",
        "const o = {}; o.__proto__ = new Proxy({}, { getPrototypeOf: () => o }); o instanceof Object",
        "const p = () => { Promise.resolve().then(p); }; p()",
        "for (const s = 'x'.repeat(4e6);;) s.indexOf('yz')",
        "for (const a = Array(1e6).fill(1);;) a.indexOf(2)",
        "for (const a = new Uint8Array(1e7);;) a.fill(1)",
        "for (const a = 2n ** 500000n - 1n;;) a * a",
        "[].findIndex.call({ length: 2 ** 32 }, Function.prototype)",
        "[].findLast.call({ length: 2 ** 53 - 1 }, Object.is.bind(null, 1))",
        "[].findLast.call({ length: 2 ** 53 - 1 }, () => {})",
        "[].findIndex.call({ length: 2 ** 53 - 1 }, function () {})",
        "new Map([[1]]).forEach((v, k, m) => { m.delete(k); m.set({}, 1) })",
        "Iterator.from({ next() { return { done: false } } }).forEach(() => {})",
        "for (const s = '1'.repeat(2e6);;) Number(s)",
        "for (const s = '1'.repeat(2e6);;) parseFloat(s)",
        "for (const s = 'x'.repeat(2e7);;) /y/.test(s)",
        "const o = {}; for (let i = 0; i < 1e5; i++) o['k' + i] = 1; for (;;) Object.keys(o)",
        "const o = {}; for (let i = 0; i < 1e5; i++) o['k' + i] = 1; \
         for (;;) for (const k in o) break",
        "const a = Array(2 ** 32 - 1); for (let i = 0; i < 2e4; i++) a[2 ** 31 + i] = i; \
         for (;;) a.sort()",
    ] {
        let out = run(script);
        // Some of them keep what they make, and which of the two limits they
        // meet first depends on the machine.
        let full = matches!(&out, Ok(text) if text.contains("Out of memory"))
            || out == Err(Some(Ended::Memory));
        assert!(full || out == Err(Some(Ended::Time)), "{script}: {out:?}");
    }
}

#[test]
fn promises_that_each_wait_for_the_next_one_are_stopped_when_they_fill_the_memory() {
    // What `p` gives is waited for by the promise before it, so none of them
    // may ever go.
    let out = run("const p = () => Promise.resolve().then(p); p()");
    assert!(
        matches!(out, Err(Some(Ended::Memory | Ended::Time))),
        "{out:?}"
    );
}

#[test]
fn a_long_function_is_made_when_there_is_room_and_else_an_error() {
    // One name of many letters is a good body.
    let script = "typeof new Function('a'.repeat(1e6))";
    assert_eq!(run(script), Ok("function".into()));
    let out = run("new Function('a'.repeat(5e7))");
    assert_eq!(out, Ok("RangeError: Out of memory".into()));
}

#[test]
fn a_regular_expression_that_tries_everything_is_stopped() {
    let script = "new RegExp('a?'.repeat(3e4) + 'a'.repeat(3e4)).test('a'.repeat(3e4))";
    assert_eq!(run(script), Err(Some(Ended::Time)));
}

#[test]
fn what_takes_too_much_memory_in_one_call_throws() {
    for script in [
        "[].concat(...Array(1e5).fill(Array(4e4).fill(1)))",
        "'x'.repeat(5e8).split('')",
        "new Intl.ListFormat('en').format(Array(2e6).fill('a'))",
        "eval('1+'.repeat(5e6) + '1')",
        "JSON.parse('[' + '1,'.repeat(2e6) + '1]', (k, v) => v)",
        "const a = []; a[0] = a; for (;;) a.push([...a])",
        "Object.entries(Array(2e6).fill())",
        "Object.assign({}, Array(2e6).fill(1))",
        "Uint8Array.from(Array(2e6).fill({}))",
        "JSON.stringify(null, Array)",
        "Math.max(...Array(2e6).fill(1))",
    ] {
        let out = run(script);
        let good = match &out {
            Ok(text) => text.contains("RangeError") || text.contains("too large"),
            Err(why) => why.is_some(),
        };
        assert!(good, "{script}: {out:?}");
    }
}

#[test]
fn what_a_short_callback_of_a_native_loop_leaves_behind_is_collected() {
    for script in [
        "Array.from({ length: 2e4 }, (x, i) => i * 7919 % 20011) \
         .sort((x, y) => { const p = { v: x }, q = { v: y }; return p.v - q.v }).length",
        "let n = 0; Array(1e5).fill(1).forEach((x, i) => { n += [i, {}, {}].length }); n",
        "let n = 1e5; Iterator.from({ next: () => ({ done: !n-- }) }).forEach(() => {}); n",
        "Array(1e5).fill(1).reduce(([a, b], x) => [a + x, b], [0, 0])[0]",
        "Array(1e5).fill({ a: 1, b: 2 }).forEach(Object.entries); 1",
    ] {
        let mut vm = Vm::new(Limits {
            heap: 8 << 20,
            ..Limits::default()
        });
        let out = vm.eval_script(script, "t");
        assert!(out.is_ok_and(|v| v.is_number()), "{script}");
        assert!(vm.heap.bytes < 12 << 20, "{script}: {}", vm.heap.bytes);
    }
}

#[test]
fn names_that_a_native_loop_makes_count_as_memory() {
    let out = run("Array.prototype.unshift.call({ length: 2 ** 32 - 1 }, 1)");
    let full = matches!(&out, Ok(text) if text.contains("Out of memory"));
    assert!(full || out == Err(Some(Ended::Time)), "{out:?}");
}

#[test]
fn names_and_symbols_are_counted_with_all_their_characters() {
    // The last one is only looked for, and is a name from then on all the same.
    for (script, each) in [
        ("Symbol('x'.repeat(1e5) + n)", 100_000),
        ("Symbol('\\u4e00'.repeat(1e5) + n)", 200_000),
        ("Symbol.for('x'.repeat(1e5) + n)", 100_000),
        ("delete o['\\u4e00'.repeat(1e5) + n]", 200_000),
    ] {
        let mut vm = Vm::new(Limits {
            heap: HEAP,
            ..Limits::default()
        });
        vm.set_deadline(Some(Instant::now() + Duration::from_secs(20)));
        let script = format!("var n = 0, o = {{}}; for (;; n++) {script}");
        assert!(vm.eval_script(&script, "a").is_err());
        assert_eq!(vm.ended(), Some(Ended::Memory), "{script}");
        let n = vm.heap.atoms.bytes / each;
        assert!(
            (HEAP / each / 2..HEAP * 5 / 4 / each).contains(&n),
            "{script}: {n}"
        );
    }
}

#[test]
fn ever_new_functions_end_where_the_room_for_code_does() {
    for script in [
        "for (let i = 0;; i++) new Function(`return ${i}`)()",
        "for (let i = 0;; i++) eval(`${i}, '${'x'.repeat(1000)}'`)",
    ] {
        let mut vm = Vm::new(Limits::default());
        vm.heap.most_code = 4 << 20;
        assert!(vm.eval_script(script, "a").is_err());
        assert_eq!(vm.ended(), Some(Ended::Memory), "{script}");
        // The compiled functions are what has filled it.
        assert!(vm.heap.code < 5 << 20, "{}", vm.heap.code);
    }
}

#[test]
fn many_groups_of_one_name_are_read_in_a_moment() {
    let script = "new RegExp('(?<n>a)|'.repeat(3e4)).test('a')";
    assert_eq!(run(script), Ok("true".into()));
    let script = "try { new RegExp('(?<n>a)|'.repeat(3e4) + '\\\\k<n>'.repeat(3e4)) } \
                  catch (e) { e.name }";
    assert_eq!(run(script), Ok("SyntaxError".into()));
}

#[test]
fn letters_outside_of_ascii_in_a_duration_are_an_error() {
    for text in ["P1é", "é", "P1Y2é", "PT1é", "PTé", "P1Yé", "+é", "PT1.1é"] {
        let script = format!("try {{ Temporal.Duration.from('{text}') }} catch (e) {{ e.name }}");
        assert_eq!(run(&script), Ok("RangeError".into()), "{text}");
    }
}

#[test]
fn a_text_larger_than_a_number_may_be_is_no_big_integer() {
    let script = "try { BigInt('9'.repeat(5e6)) } catch (e) { 'no' }";
    assert_eq!(run(script), Ok("no".into()));
}

#[test]
fn a_script_that_has_filled_its_heap_cannot_catch_that_and_go_on() {
    let full = "var kept = []; for (let i = 0; i < 90000; i++) kept.push({ a: i, b: [i, i] });";
    let more = "try { for (;;) kept.push('x'.repeat(5000).split('')) } catch { 'caught' }";
    let limits = Limits {
        heap: 16 << 20,
        ..Limits::default()
    };
    let mut vm = Vm::new(limits);
    assert!(vm.eval_script(full, "t").is_ok());
    let end = vm.eval_script(more, "t");
    assert!(end.is_err_and(|t| t.is_stopped()));
    assert_eq!(vm.ended(), Some(Ended::Memory));
}

#[test]
fn garbage_that_is_collected_at_random_moments_is_not_missed() {
    let script = "
        const parts = [];
        const list = Array.from({ length: 40 }, (_, i) => ({ n: (i * 7) % 40, s: 'a' + i }));
        parts.push([...list].sort((a, b) => ({ d: a.n - b.n }).d).map(x => x.s).join(''));
        parts.push('a1b2c3'.replace(/([a-z])(\\d)/g, (_, a, b) => [b, a].join('')));
        parts.push(JSON.stringify(JSON.parse('{\"a\":[1,{\"b\":2}]}', (k, v) => v && { v })));
        const map = new Map(list.map(x => [{ k: x.n }, [x.s]]));
        for (const [k, v] of map) if (k.k % 2) map.delete(k); else v.push(`${k.k}`);
        parts.push([...map.values()].flat().join(''));
        parts.push(Object.entries(Object.groupBy(list, x => 'g' + (x.n % 3))).map(e => e[1].length));
        function* g() { for (const x of list) yield* [x.s + 'x', { x }]; }
        parts.push([...g()].length, String(Reflect.construct(Date, [0]).getTime()));
        parts.join('|')";
    let mut plain = Vm::new(Limits::default());
    let v = plain.eval_script(script, "a").expect("it runs");
    let wanted = plain.describe(v);
    for seed in 1..200 {
        let mut vm = Vm::new(Limits::default());
        vm.collect_at_random = Some((seed, 400));
        vm.heap.poll = 0;
        let v = vm.eval_script(script, "a").expect("it runs");
        assert_eq!(vm.describe(v), wanted, "{seed}");
    }
}

#[test]
fn uri_encoding_keeps_pairs_across_a_work_boundary() {
    let result = run("let x = 'a'.repeat(32767) + '😀 /';
        [encodeURIComponent(x).slice(32767), encodeURI(x).slice(32767)].join()");
    assert_eq!(result, Ok("%F0%9F%98%80%20%2F,%F0%9F%98%80%20/".into()));
    assert_eq!(
        run("try { encodeURIComponent('a'.repeat(32767) + '\\uD800!') } catch (e) {e.name}"),
        Ok("URIError".into())
    );
}

#[test]
fn a_long_uri_scan_heeds_a_request_to_stop() {
    let mut vm = Vm::new(Limits::default());
    vm.eval_script("let text = 'a'.repeat(262144)", "make.js")
        .unwrap();
    vm.set_pulse(Some(std::rc::Rc::new(|| true)));
    vm.set_pulse_always(true);
    let result = vm.eval_script("encodeURIComponent(text)", "scan.js");
    assert!(result.is_err_and(|e| e.is_stopped()));
    assert_eq!(vm.ended(), Some(Ended::Asked));
}

#[test]
fn a_function_bound_very_many_times_is_called_in_one_go() {
    let script = "
        let f = function (...a) { return [a.length, a[0], a.at(-1), new.target === g].join() };
        const g = f;
        for (let i = 0; i < 100000; i++) f = f.bind(null, i);
        const says = [f('x'), new f('x') + '', Reflect.construct(f, ['x'], g) + ''];
        says.push([1].map(f)[0].split(',')[0]);
        for (let i = 0; i < 100000; i++) f = f.bind(null, i);
        try { f() } catch (e) { says.push(e.name) }
        says.join(' ')";
    let mut vm = Vm::new(Limits::default());
    let start = std::time::Instant::now();
    let v = vm.eval_script(script, "t").expect("it runs");
    let shown = vm.describe(v);
    assert!(shown.contains("100001,0,x,false"), "{shown}");
    assert!(shown.contains("100003 RangeError"), "{shown}");
    assert!(start.elapsed().as_secs() < 5);
}

#[test]
fn missing_string_reads_do_not_fill_the_name_table() {
    for op in ["o[key]", "key in o", "Object.hasOwn(o, key)"] {
        let mut vm = Vm::new(Limits::default());
        let src = format!(
            "let o = {{}}; for (let i=0;i<4096;i++) {{
            let key = 'absent-' + i; if ({op}) throw i
        }}"
        );
        vm.eval_script(&src, "missing.js").unwrap();
        vm.collect_garbage();
        assert!(
            vm.heap
                .atoms
                .find(crate::atom::View::Latin1(b"absent-4000"))
                .is_none(),
            "{op}"
        );
    }
}

#[test]
fn a_missing_read_still_observes_traps_getters_indices_and_later_writes() {
    let mut vm = Vm::new(Limits::default());
    let result = vm
        .eval_script(
            r#"
        let key = "some-" + 102, a = {}, log = [a[key], key in a, Object.hasOwn(a,key)];
        a[key] = 17;
        let b = Object.create(a);
        log.push(b[key], key in b, Object.hasOwn(b,key), [12]["0"]);
        let p = new Proxy({}, {
            get(t,k) { return k },
            has(t,k) { return k.length > 0 },
            getOwnPropertyDescriptor(t,k) { return {configurable:true,value:9} }
        });
        let q = Object.create(p);
        log.push(q["get-"+1], "has-"+2 in q, Object.hasOwn(p,"own-"+3));
        let tag = Symbol(); a[tag] = 7;
        log.push(a[tag], a[{toString(){return key}}]);
        Object.defineProperty(a, "x", { get(){return 4} });
        log.push(b["x"]);
        log.join()
    "#,
            "keys.js",
        )
        .unwrap();
    assert_eq!(
        vm.describe(result),
        ",false,false,17,true,false,12,get-1,true,true,7,17,4"
    );
}

#[test]
fn numbers_too_large_for_the_keys_of_elements_are_written_in_their_order() {
    let script = "JSON.stringify({ b: 1, 4294967290: 2, 2147483648: 3, 5: 4 })
        + JSON.stringify({ b: 1, 4294967290: 2, 2147483648: 3 })";
    let written = "{\"5\":4,\"2147483648\":3,\"4294967290\":2,\"b\":1}\
        {\"2147483648\":3,\"4294967290\":2,\"b\":1}";
    assert_eq!(run(script), Ok(written.into()));
}

#[test]
fn a_single_code_unit_does_not_materialize_all_the_repeated_text() {
    let mut vm = Vm::new(Limits {
        heap: HEAP,
        ..Limits::default()
    });
    let before = vm.heap_bytes();
    let result = vm
        .eval_script(
            "let s = 'ab'; for (let i=0; i<20; ++i) s += s;
         [s[1],s.at(-2),s.charAt(16385),s.charCodeAt(32768)].join()",
            "piece.js",
        )
        .unwrap();
    assert_eq!(vm.describe(result), "b,a,b,97");
    assert!(vm.heap_bytes() - before < 256 * 1024);
}

#[test]
fn pieces_preserve_utf16_units_and_order_when_joined() {
    assert_eq!(
        run("let s = 'aλ😀'; for (let i=0; i<12; ++i) s += s;
         [s.at(-3),s.charAt(2).charCodeAt(0),s.charCodeAt(3),s.slice(-4),s.length].join()"),
        Ok("λ,55357,56832,aλ😀,16384".into())
    );
}

#[test]
fn joining_repeated_pieces_only_charges_the_result() {
    for wide in [false, true] {
        let mut vm = Vm::new(Limits::default());
        let heap = &mut vm.heap;
        let a = heap.raw_latin1(vec![b'a'; 4096]);
        let b = if wide {
            heap.raw_units(vec![0x3bb; 4096])
        } else {
            heap.raw_latin1(vec![b'b'; 4096])
        };
        let pair = heap.raw_concat(a, b);
        let twice = heap.raw_concat(pair, pair);
        let four = heap.raw_concat(twice, twice);
        let before = heap.bytes;
        let text = heap.view(four);
        for n in 0..4 {
            assert_eq!(text.at(n * 8192), 97);
            assert_eq!(text.at(n * 8192 + 8191), if wide { 0x3bb } else { 98 });
        }
        assert_eq!(heap.bytes - before, if wide { 65536 } else { 32768 });
    }
}
